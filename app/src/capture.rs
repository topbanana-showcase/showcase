//! Window capture (Windows Graphics Capture) feeding the chunked recorder and
//! the OCR thread.
//!
//! Each captured frame is copied into a small ring of GPU textures (so the
//! capture pool can recycle its buffers safely) and handed to the hardware
//! encoder. Footage is split into short chunks so a crash loses at most one
//! chunk and detection mistakes never lose footage.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, TrySendError};
use parking_lot::Mutex;
use windows::Graphics::DirectX::Direct3D11::IDirect3DSurface;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_QUERY_DESC, D3D11_QUERY_EVENT, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, ID3D11Device, ID3D11DeviceContext, ID3D11Query, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1, IDXGIOutput, IDXGIOutput6, IDXGISurface};
use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11SurfaceFromDXGISurface;
use windows::core::Interface;
use windows_capture::capture::{Context, GraphicsCaptureApiHandler};
use windows_capture::frame::Frame;
use windows_capture::graphics_capture_api::InternalCaptureControl;

use crate::audio::AudioPacket;
use crate::clock;
use crate::encoder::{AUDIO_BLOCK, AUDIO_RATE, ChunkEncoder, EncoderConfig};
use crate::encoder_hw::{HwEncoder, SendDevice};
use crate::ocr::Image;
use crate::session::ChunkRef;
use crate::settings::{CaptureEngine, EncodePreset};
use crate::track_writer::TrackWriter;
use crate::tracks::{Lineup, Mixer, SIDE, Track, side_file};

const RING: usize = 16;
const OCR_GRAB_INTERVAL_100NS: i64 = 3_300_000; // ~3 Hz

#[derive(Debug, Clone)]
pub struct RecordConfig {
    pub preset: EncodePreset,
    pub audio: bool,
    pub chunk_seconds: u32,
    pub chunks_dir: PathBuf,
    pub engine: CaptureEngine,
    /// Separate sound tracks (game, comms, mic) beside each chunk.
    pub split: bool,
    /// Comms is only voice chat, and the MP4's track is put together from the
    /// separate ones (with `split`).
    pub voice_only: bool,
    /// The mic is recorded (with `split`): its own track, and mixed into the MP4's.
    pub mic: bool,
    /// They were wanted, but Windows doesn't give the game's sound by itself
    /// (see `ChunkRef::whole_sound`).
    pub whole_sound: bool,
}

/// How a chunk's sound is made; another needs another chunk.
#[derive(Debug, Clone, Copy, PartialEq)]
struct SoundOf {
    split: bool,
    voice_only: bool,
    mic: bool,
    /// See `ChunkRef::whole_sound`.
    whole: bool,
}

impl SoundOf {
    fn new(cfg: &RecordConfig) -> Self {
        let split = cfg.audio && cfg.split;
        Self { split, voice_only: split && cfg.voice_only, mic: split && cfg.mic, whole: cfg.audio && !split && cfg.whole_sound }
    }

    fn sides(self) -> impl Iterator<Item = Track> {
        SIDE.into_iter().filter(move |t| self.split && (self.mic || *t != Track::Mic))
    }

    /// What the MP4's track is mixed from: with only voice chat exactly the separate
    /// tracks, so nothing else is in it. Else the whole PC, and the mic.
    fn mixed(self) -> Vec<Track> {
        if self.voice_only { self.sides().collect() } else { std::iter::once(Track::Mix).chain(self.mic.then_some(Track::Mic)).collect() }
    }
}

/// A chunk's sound: the MP4's one track, so exports have all of it, and the
/// separate tracks' files.
struct ChunkSound {
    of: SoundOf,
    /// The whole PC's.
    mix: Lineup,
    mixer: Mixer,
    sides: Vec<(Lineup, TrackWriter)>,
    /// How long Windows didn't give the game's sound (100 ns).
    missing: i64,
}

impl ChunkSound {
    fn new(t0: i64, cfg: &RecordConfig, file: &str) -> Self {
        let of = SoundOf::new(cfg);
        let sides = of.sides().map(|t| (Lineup::new(t0), TrackWriter::new(&cfg.chunks_dir.join(side_file(file, t)), t))).collect();
        Self { of, mix: Lineup::new(t0), mixer: Mixer::new(of.mixed()), sides, missing: 0 }
    }

    /// Not for the second it takes when Windows changes to other headphones.
    fn sound_missing(&self) -> bool {
        self.missing >= 30_000_000
    }

    /// Hands one packet to its track.
    fn take(&mut self, p: AudioPacket) {
        if p.missing && p.track == Track::Game {
            self.missing += p.duration_100ns();
        }
        if p.track == Track::Mix {
            let out = self.mix.place(p.qpc_100ns, p.pcm);
            self.mixer.push(p.track, &out);
        } else if let Some((l, w)) = self.sides.iter_mut().find(|(_, w)| w.track == p.track) {
            let out = l.place(p.qpc_100ns, p.pcm);
            self.mixer.push(p.track, &out);
            w.send(out);
        }
    }

    /// Fills silent sources up to near `rel` (time from the chunk start), so
    /// the muxer never stalls. What the MP4 gets by then.
    fn settle(&mut self, rel: i64) -> Vec<u8> {
        self.mixer.push(Track::Mix, &self.mix.catch_up(rel));
        for (l, w) in self.sides.iter_mut() {
            let pad = l.catch_up(rel);
            if !pad.is_empty() {
                self.mixer.push(w.track, &pad);
                w.send(pad);
            }
        }
        self.mixer.take()
    }

    /// Whether every source has got to `end` (time from the chunk start).
    fn reached(&self, end: i64) -> bool {
        let there = |l: &Lineup| l.position_100ns() >= end - 1_000;
        self.sides.iter().all(|(l, _)| there(l)) && (self.of.voice_only || there(&self.mix))
    }

    /// The end of a file at `end`: what is still to come of it, for the moment that
    /// takes, and silence where nothing came. What the MP4 gets then.
    fn close(&mut self, end: i64, rx: &Receiver<AudioPacket>, wait: Duration) -> Vec<u8> {
        let until = Instant::now() + wait;
        while !self.reached(end) {
            let Ok(mut p) = rx.recv_deadline(until) else { break };
            let frames = (self.mix.t0() + end - p.qpc_100ns).max(0) as i128 * AUDIO_RATE as i128 / 10_000_000;
            p.pcm.truncate(p.pcm.len().min(frames as usize * AUDIO_BLOCK as usize));
            self.take(p);
        }
        self.mixer.push(Track::Mix, &self.mix.fill_to(end));
        for (l, w) in self.sides.iter_mut() {
            let pad = l.fill_to(end);
            self.mixer.push(w.track, &pad);
            w.send(pad);
        }
        self.mixer.take()
    }
}

/// The next sound there is. The file that ended a moment ago gets it too.
fn next_sound(rx: &Receiver<AudioPacket>, ending: &mut Option<Sender<AudioPacket>>) -> Option<AudioPacket> {
    let p = rx.try_recv().ok()?;
    if ending.as_ref().is_some_and(|tx| tx.send(p.clone()).is_err()) {
        *ending = None;
    }
    Some(p)
}

/// So long a file that ends waits for its last sound: longer than any source stays
/// behind (`audio::behind`).
const LAST_SOUND: Duration = Duration::from_millis(600);

/// Per-frame cost counters for the recording path, reset at each chunk.
#[derive(Default)]
pub struct CaptureStats {
    frames: AtomicU64,
    cb_us_sum: AtomicU64,
    cb_us_max: AtomicU64,
    wait_us_sum: AtomicU64,
    wait_us_max: AtomicU64,
    queue_sum: AtomicU64,
    queue_max: AtomicU64,
    duplicated: AtomicU64,
    dropped: AtomicU64,
}

/// Summary of `CaptureStats` (shown in the dashboard and logged per chunk).
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct PerfSummary {
    pub engine: String,
    pub frames: u64,
    /// CPU time of the capture callback's recording path, per frame.
    pub cb_avg_us: u64,
    pub cb_max_us: u64,
    /// Time blocked waiting for the GPU frame copy (Standard engine only).
    pub wait_avg_us: u64,
    pub wait_max_us: u64,
    /// Frames handed to the encoder but not yet consumed.
    pub queue_avg: f32,
    pub queue_max: u64,
    /// Frames sent twice because the next one couldn't be captured in time.
    pub duplicated: u64,
    /// Captured frames that were dropped (ring full or copy too slow).
    pub dropped: u64,
}

impl CaptureStats {
    fn frame(&self, cb_us: u64, wait_us: u64, queue: u64) {
        self.frames.fetch_add(1, Ordering::Relaxed);
        self.cb_us_sum.fetch_add(cb_us, Ordering::Relaxed);
        self.cb_us_max.fetch_max(cb_us, Ordering::Relaxed);
        self.wait_us_sum.fetch_add(wait_us, Ordering::Relaxed);
        self.wait_us_max.fetch_max(wait_us, Ordering::Relaxed);
        self.queue_sum.fetch_add(queue, Ordering::Relaxed);
        self.queue_max.fetch_max(queue, Ordering::Relaxed);
    }
    pub fn summary(&self, engine: &str) -> PerfSummary {
        let n = self.frames.load(Ordering::Relaxed);
        let d = n.max(1);
        PerfSummary {
            engine: engine.to_string(),
            frames: n,
            cb_avg_us: self.cb_us_sum.load(Ordering::Relaxed) / d,
            cb_max_us: self.cb_us_max.load(Ordering::Relaxed),
            wait_avg_us: self.wait_us_sum.load(Ordering::Relaxed) / d,
            wait_max_us: self.wait_us_max.load(Ordering::Relaxed),
            queue_avg: self.queue_sum.load(Ordering::Relaxed) as f32 / d as f32,
            queue_max: self.queue_max.load(Ordering::Relaxed),
            duplicated: self.duplicated.load(Ordering::Relaxed),
            dropped: self.dropped.load(Ordering::Relaxed),
        }
    }
    fn reset(&self) {
        for a in [&self.frames, &self.cb_us_sum, &self.cb_us_max, &self.wait_us_sum, &self.wait_us_max, &self.queue_sum, &self.queue_max, &self.duplicated, &self.dropped] {
            a.store(0, Ordering::Relaxed);
        }
    }
}

impl PerfSummary {
    pub fn line(&self) -> String {
        format!(
            "{}: {} frames, callback {} us avg / {} max, copy wait {} us avg / {} max, queue {:.1} avg / {} max, {} duplicated, {} dropped",
            self.engine, self.frames, self.cb_avg_us, self.cb_max_us, self.wait_avg_us, self.wait_max_us, self.queue_avg, self.queue_max, self.duplicated, self.dropped
        )
    }
}

type Slot = (ID3D11Texture2D, IDirect3DSurface, crate::encoder::SlotFlag);

/// The encoder behind the active chunk.
pub enum Enc {
    Std(ChunkEncoder),
    Hw(HwEncoder),
}

impl Enc {
    pub fn cfg(&self) -> &EncoderConfig {
        match self {
            Enc::Std(e) => &e.cfg,
            Enc::Hw(e) => &e.cfg,
        }
    }
    pub fn is_hw(&self) -> bool {
        matches!(self, Enc::Hw(_))
    }
    pub fn name(&self) -> &'static str {
        if self.is_hw() { "hardware" } else { "standard" }
    }
    fn failed(&self) -> bool {
        match self {
            Enc::Std(e) => e.failed(),
            Enc::Hw(e) => e.failed(),
        }
    }
    fn frames_sent(&self) -> u64 {
        match self {
            Enc::Std(e) => e.frames_sent,
            Enc::Hw(e) => e.frames_sent,
        }
    }
    fn queued(&self) -> u64 {
        match self {
            Enc::Std(e) => e.queued(),
            Enc::Hw(e) => e.queued(),
        }
    }
    fn send_audio(&mut self, pcm: Vec<u8>) -> anyhow::Result<()> {
        match self {
            Enc::Std(e) => e.send_audio(pcm),
            Enc::Hw(e) => e.send_audio(pcm),
        }
    }
    fn send_slot(&mut self, slot: &Slot, rel: i64) -> anyhow::Result<()> {
        match self {
            Enc::Std(e) => e.send_frame(slot.1.clone(), rel, slot.2.clone()),
            Enc::Hw(e) => e.send_frame(&slot.0, rel, slot.2.clone()),
        }
    }
    fn finish(self) -> anyhow::Result<()> {
        match self {
            Enc::Std(e) => e.finish(),
            Enc::Hw(e) => e.finish(),
        }
    }
}

pub struct OcrFrame {
    pub t_ms: i64,
    pub image: Image,
    /// A crop of the game's performance overlay (benchmark), not a frame.
    pub perf: bool,
}

/// The game's performance overlay strip, top right (fractions of the frame).
pub const PERF_STRIP: [f32; 4] = [0.66, 0.0, 1.0, 0.014];

pub enum CaptureEvent {
    ChunkStarted { file: String, start_ms: i64 },
    ChunkFinished(ChunkRef),
    Error(String),
    /// Nothing can be recorded: the videos folder isn't there.
    FolderGone,
    Closed,
}

/// State shared between the engine and the capture callback.
pub struct Shared {
    pub want_record: AtomicBool,
    /// The benchmark's turn (0 = no benchmark); see `overhead::Stage`.
    pub test_stage: std::sync::atomic::AtomicU8,
    pub cut_request: AtomicBool,
    pub recording: AtomicBool,
    pub last_frame_ms: AtomicI64,
    pub frames_encoded: AtomicU64,
    pub frames_dropped: AtomicU64,
    pub config: Mutex<RecordConfig>,
    pub ocr_tx: Sender<OcrFrame>,
    pub audio_rx: Receiver<AudioPacket>,
    pub events: Sender<CaptureEvent>,
    pub stats: CaptureStats,
    /// Summary of the last finished chunk.
    pub last_perf: Mutex<Option<PerfSummary>>,
    /// Engine of the active chunk ("standard" / "hardware").
    pub active_engine: Mutex<String>,
    /// Set when the Hardware engine failed; Standard is used until the next
    /// capture run (or the setting changes).
    pub hw_disabled: AtomicBool,
    /// Only because the card was noted down (`hw_as_noted`).
    hw_noted: AtomicBool,
    /// A Hardware file of this run was looked at and plays (or doesn't).
    pub hw_checked: AtomicBool,
    /// The graphics card and driver, as `adapter_key` has them.
    pub hw_card: Mutex<String>,
    /// Remembers a card and driver whose Hardware files don't play.
    pub hw_marker: PathBuf,
    /// For the player: why Standard is used instead of Hardware.
    pub hw_note: Mutex<Option<&'static str>>,
    /// Chunks still being written on their own threads (see `finish_active`).
    pub finishing: Arc<std::sync::atomic::AtomicUsize>,
    /// The round clues, once a second from two small crops: the health bar
    /// and the summary bar (`cash_panel` and `clock_plate` aren't read live).
    pub hud_tx: Sender<(i64, crate::pixelcheck::Clues)>,
    pub hud_rx: Receiver<(i64, crate::pixelcheck::Clues)>,
    /// The latest reading saw the health bar: a round is on screen, so no
    /// full frames go to the text reader (the FPS cost of Stage 2).
    pub hud_visible: AtomicBool,
    /// A round is on (from the health bar until the summary bar), set by the
    /// engine: no text reading for all of it, dead or spectating included.
    pub round_on: AtomicBool,
    /// A round is on though the game's health bar was never seen, by its clock: only
    /// for the sharp pictures (the text reader goes on), set by the engine.
    pub round_by_clock: AtomicBool,
    /// When a map's loading screen (its title card) was last seen in the menus:
    /// the engine starts recording again at once (its colour is what the game
    /// list shows for the map), and no game is read any more.
    pub loading_seen_ms: AtomicI64,
    /// `Engine::lobby_since`: it can be recording there too.
    pub in_lobby: AtomicBool,
    /// When the main menu's top bar was last seen (pixel check).
    pub menu_seen_ms: AtomicI64,
    /// When something that may lie over the main menu was last seen (`pixelcheck::may_cover_menu`).
    pub over_menu_ms: AtomicI64,
    /// How the game draws its HUD and menus now: set by the engine,
    /// from Showcase's own settings.
    pub layout: Mutex<crate::layout::HudLayout>,
    /// The last sure look at whether the HUD is slanted.
    pub drawn: Mutex<Option<crate::layout::Drawn>>,
    /// Sharp kill-feed / pop-up pictures to write.
    pub feed_tx: Sender<FeedPicture>,
}

/// A sharp picture to write: `bgra` is the box `cut` of a frame of `size`, to be
/// the picture of the box `of` (`feedpics::cut`).
pub struct FeedPicture {
    path: std::path::PathBuf,
    bgra: Vec<u8>,
    cut: (u32, u32, u32, u32),
    of: (u32, u32, u32, u32),
    size: (u32, u32),
}

impl Shared {
    pub fn new(config: RecordConfig, ocr_tx: Sender<OcrFrame>, audio_rx: Receiver<AudioPacket>, events: Sender<CaptureEvent>) -> Self {
        let (hud_tx, hud_rx) = crossbeam_channel::bounded(64);
        let feed_tx = spawn_feed_writer();
        Self {
            feed_tx,
            layout: Mutex::new(crate::layout::current()),
            drawn: Mutex::default(),
            hud_tx,
            hud_rx,
            hud_visible: AtomicBool::new(false),
            round_on: AtomicBool::new(false),
            round_by_clock: AtomicBool::new(false),
            loading_seen_ms: AtomicI64::new(0),
            in_lobby: AtomicBool::new(false),
            menu_seen_ms: AtomicI64::new(0),
            over_menu_ms: AtomicI64::new(0),
            want_record: AtomicBool::new(false),
            test_stage: std::sync::atomic::AtomicU8::new(0),
            cut_request: AtomicBool::new(false),
            recording: AtomicBool::new(false),
            last_frame_ms: AtomicI64::new(0),
            frames_encoded: AtomicU64::new(0),
            frames_dropped: AtomicU64::new(0),
            config: Mutex::new(config),
            ocr_tx,
            audio_rx,
            events,
            stats: CaptureStats::default(),
            last_perf: Mutex::new(None),
            active_engine: Mutex::new(String::new()),
            hw_disabled: AtomicBool::new(false),
            hw_noted: AtomicBool::new(false),
            hw_checked: AtomicBool::new(false),
            hw_card: Mutex::new(String::new()),
            hw_marker: crate::settings::config_dir().join(HW_MARKER),
            hw_note: Mutex::new(None),
            finishing: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        }
    }

    /// No recording file is open: nothing records, and none is still being
    /// written. In this order: `finish_active` counts a file as being written
    /// before `recording` goes off.
    pub fn files_done(&self) -> bool {
        !self.recording.load(Ordering::SeqCst) && self.finishing.load(Ordering::SeqCst) == 0
    }

    /// A game is being recorded, or is about to be: between two files, and
    /// before the first, the encoder can take most of a minute to start, and
    /// nothing records then (`recording` is off).
    /// The benchmark's turns of just watching are play too: whatever waits for
    /// the game to be over would count as the game's own speed.
    pub fn in_play(&self) -> bool {
        self.want_record.load(Ordering::Relaxed) || self.recording.load(Ordering::Relaxed) || self.test_stage.load(Ordering::Relaxed) != 0
    }

    /// Live numbers for the current chunk, or the last chunk's when idle.
    pub fn perf(&self) -> Option<PerfSummary> {
        if self.recording.load(Ordering::Relaxed) {
            let s = self.stats.summary(&self.active_engine.lock());
            if s.frames >= 30 {
                return Some(s);
            }
        }
        self.last_perf.lock().clone()
    }
}

struct Active {
    enc: Enc,
    path: PathBuf,
    t0: i64,
    last_ts: i64,
    sound: ChunkSound,
    /// When the health bar was last seen on the game's picture (ms into the file).
    bar_ms: Option<i64>,
}

pub struct Capture {
    shared: Arc<Shared>,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    ring: Vec<Slot>,
    ring_size: (u32, u32),
    ring_idx: usize,
    /// GPU event used to wait for each frame copy to land before encoding.
    copy_done: Option<ID3D11Query>,
    /// Ring slot of the last frame successfully handed to the encoder.
    last_slot: Option<usize>,
    active: Option<Active>,
    /// To the file that just ended, until it has its last sound.
    ending: Option<Sender<AudioPacket>>,
    /// The encoder of the next file, being made on its own thread.
    starting: Starting<anyhow::Result<(Enc, PathBuf)>>,
    /// Microseconds the last `wait_copy` blocked.
    last_wait_us: u64,
    next_due: i64,
    last_ocr: i64,
    last_perf: i64,
    last_hud: i64,
    slant: crate::pixelcheck::SlantWatch,
    last_feed: i64,
    fail_backoff_until: i64,
}

pub(crate) fn out_size(src_w: u32, src_h: u32, target_h: u32) -> (u32, u32) {
    let h = target_h.min(src_h).max(2);
    let w = ((src_w as f64 * h as f64 / src_h.max(1) as f64) / 2.0).round() as u32 * 2;
    (w.max(2), h & !1)
}

/// The bits a second for a picture of this size.
fn bits(p: &crate::settings::EncodePreset, size: (u32, u32)) -> u32 {
    p.widened(crate::settings::widening(size)).bitrate
}

/// A start slower than this isn't coming back (the slowest seen took 46 s).
const START_STUCK: Duration = Duration::from_secs(90);

/// A graphics card and its driver.
fn card_name(adapter: &IDXGIAdapter) -> String {
    unsafe {
        let desc = adapter.GetDesc().unwrap_or_default();
        let name = String::from_utf16_lossy(&desc.Description);
        let driver = adapter.CheckInterfaceSupport(&IDXGIDevice::IID).map(|v| driver_version(v as u64)).unwrap_or_default();
        format!("{} [{:04x}:{:04x}] driver {driver}", name.trim_end_matches('\0').trim(), desc.VendorId, desc.DeviceId)
    }
}

/// The card pictures are taken with, and whether it does video.
pub(crate) fn adapter_key(device: &ID3D11Device) -> String {
    let Ok(adapter) = (unsafe { device.cast::<IDXGIDevice>().and_then(|d| d.GetAdapter()) }) else { return "unknown card".into() };
    format!("{}, {}", card_name(&adapter), if video_support(device) { "video support" } else { "no video support" })
}

/// Every graphics card in this PC, the one Windows puts first in front. Without
/// the one Windows draws with itself where there is none.
pub fn cards() -> Vec<String> {
    let Ok(all) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else { return Vec::new() };
    let real = |a: &IDXGIAdapter1| unsafe { a.GetDesc1() }.is_ok_and(|d| d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0);
    (0..).map_while(|i| unsafe { all.EnumAdapters1(i) }.ok()).filter(real).filter_map(|a| a.cast().ok()).map(|a| card_name(&a)).collect()
}

/// A screen, as Windows has it.
struct Screen {
    at: windows::Win32::Foundation::RECT,
    hdr: bool,
    card: String,
}

fn all_screens() -> Vec<Screen> {
    let Ok(all) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else { return Vec::new() };
    let one = |a: &IDXGIAdapter1, o: IDXGIOutput| unsafe {
        let d = o.cast::<IDXGIOutput6>()?.GetDesc1()?;
        let card = String::from_utf16_lossy(&a.GetDesc1()?.Description).trim_end_matches('\0').trim().to_string();
        windows::core::Result::Ok(Screen { at: d.DesktopCoordinates, hdr: d.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, card })
    };
    let of = |a: IDXGIAdapter1| (0..).map_while(|i| unsafe { a.EnumOutputs(i) }.ok()).filter_map(|o| one(&a, o).ok()).collect::<Vec<_>>();
    (0..).map_while(|i| unsafe { all.EnumAdapters1(i) }.ok()).flat_map(of).collect()
}

/// Every screen: its size, the card it hangs on (two in many laptops), and
/// whether Windows' HDR is on there.
pub fn screens() -> Vec<String> {
    all_screens().iter().map(|s| format!("{}x{} on {}, {}", s.at.right - s.at.left, s.at.bottom - s.at.top, s.card, if s.hdr { "HDR" } else { "no HDR" })).collect()
}

/// Windows' HDR is on on the main screen, which is the one that begins at 0, 0.
pub fn hdr() -> bool {
    all_screens().iter().any(|s| s.hdr && (s.at.left, s.at.top) == (0, 0))
}

/// What the graphics card isn't used for anymore, and why (the notes below).
pub fn gave_up(dir: &std::path::Path) -> Vec<String> {
    let notes = [("recording", CardStart::file(RECORDING)), ("recording the other way", CardStart::file(STANDARD)), ("clips", CardStart::file(CLIP)), ("shrinking", CardStart::file(SMALLER)), ("shrinking the card's way", CardStart::file(SMALLER_CARD))];
    let of = |(what, file): (&str, String)| std::fs::read_to_string(dir.join(file)).ok().map(|t| format!("{what} ({})", t.trim().replace(['\r', '\n'], ", ").replace(", , ", ", ")));
    notes.into_iter().filter_map(of).collect()
}

/// The device can convert and encode video (it was made with
/// D3D11_CREATE_DEVICE_VIDEO_SUPPORT). AMD cards recorded black or green
/// pictures from one without it, in both engines.
fn video_support(device: &ID3D11Device) -> bool {
    device.cast::<windows::Win32::Graphics::Direct3D11::ID3D11VideoDevice>().is_ok()
}

fn driver_version(v: u64) -> String {
    format!("{}.{}.{}.{}", v >> 48, (v >> 32) & 0xffff, (v >> 16) & 0xffff, v & 0xffff)
}

/// What an encoder is made for. One made for anything else is of no use.
#[derive(Debug, Clone, PartialEq)]
struct MadeFor {
    size: (u32, u32),
    preset: EncodePreset,
    audio: bool,
    engine: CaptureEngine,
    chunks_dir: PathBuf,
}

impl MadeFor {
    fn new(cfg: &RecordConfig, w: u32, h: u32) -> Self {
        Self { size: (w, h), preset: cfg.preset, audio: cfg.audio, engine: cfg.engine, chunks_dir: cfg.chunks_dir.clone() }
    }
}

/// How far the next file's encoder is.
#[derive(Debug, Clone, Copy)]
enum Start {
    Idle,
    /// Still starting, for this long.
    Making(Duration),
    Made { hw: bool, failed: bool },
    /// It couldn't be made.
    Error,
}

/// What to do about it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Next {
    Begin,
    Wait,
    /// Only this ends a file at 2 minutes: whatever else happens to the next
    /// encoder, the open file keeps recording.
    Use,
    /// No longer wanted: closed, and a fresh one started.
    Drop,
    /// Try again in a few seconds.
    Failed,
    /// The Hardware engine never finished starting: use Standard.
    GiveUpHardware,
    /// Standard never finished starting and there's nothing else to try:
    /// say so, and keep waiting (more starts would only get stuck too).
    Stuck,
}

/// `wanted`: it's made for the window size, settings and folder of now.
fn next_step(start: Start, wanted: bool, want_hw: bool) -> Next {
    match start {
        Start::Idle => Next::Begin,
        _ if !wanted => Next::Drop,
        Start::Making(t) if t < START_STUCK => Next::Wait,
        Start::Making(_) if want_hw => Next::GiveUpHardware,
        Start::Making(_) => Next::Stuck,
        Start::Made { failed: true, .. } | Start::Error => Next::Failed,
        // The Hardware engine was turned off (or on) while it started.
        Start::Made { hw, .. } if hw != want_hw => Next::Drop,
        Start::Made { .. } => Next::Use,
    }
}

/// Something (an encoder) being made on its own thread, so the recording
/// thread never waits for it: starting a hardware encoder has taken 8-46 s,
/// and recording froze for all of it when it was made on this thread.
struct Starting<T> {
    rx: Option<std::sync::mpsc::Receiver<T>>,
    made_for: Option<MadeFor>,
    since: Instant,
    told_stuck: bool,
}

impl<T> Default for Starting<T> {
    fn default() -> Self {
        Self { rx: None, made_for: None, since: Instant::now(), told_stuck: false }
    }
}

impl<T: Send + 'static> Starting<T> {
    fn idle(&self) -> bool {
        self.rx.is_none()
    }

    /// Starts `make` on its own thread, unless something is being made.
    fn begin(&mut self, made_for: MadeFor, make: impl FnOnce() -> T + Send + 'static) {
        if !self.idle() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(make());
        });
        *self = Self { rx: Some(rx), made_for: Some(made_for), since: Instant::now(), told_stuck: false };
    }

    /// What was made, once it's ready. Until then None at once.
    fn take(&mut self) -> Option<T> {
        match self.rx.as_ref()?.try_recv() {
            Ok(v) => {
                self.rx = None;
                Some(v)
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            // Its thread died: idle, so it's started again.
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.rx = None;
                None
            }
        }
    }

    /// No longer wanted: whatever is being made goes to `clean_up` on its
    /// own thread when it's ready (nothing here waits for it).
    fn discard(&mut self, clean_up: impl FnOnce(T) + Send + 'static) {
        if let Some(rx) = self.rx.take() {
            std::thread::spawn(move || {
                if let Ok(v) = rx.recv() {
                    clean_up(v);
                }
            });
        }
    }
}

/// An encoder that recorded nothing: closed, and its empty file removed.
fn throw_away(enc: Enc, path: &std::path::Path) {
    let _ = enc.finish();
    let _ = std::fs::remove_file(path);
}

fn file_name(path: &std::path::Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn chunk_name() -> String {
    chrono::Local::now().format("%Y-%m-%d_%H-%M-%S%.3f").to_string().replace('.', "-") + ".mp4"
}

fn wants_hw(shared: &Shared, cfg: &RecordConfig) -> bool {
    cfg.engine == CaptureEngine::Hardware && !shared.hw_disabled.load(Ordering::Relaxed)
}

/// Turn the Hardware engine off for this run, telling the user why.
pub fn disable_hw(shared: &Shared, why: &str) {
    if !shared.hw_disabled.swap(true, Ordering::Relaxed) {
        log::warn!("hardware capture engine disabled, using standard: {why}");
        *shared.hw_note.lock() = Some("Showcase can't record the usual way on this graphics card right now, so it's using its backup.");
        let _ = shared.events.send(CaptureEvent::Error(format!("Hardware capture engine unavailable, using Standard: {why}")));
    }
}

/// No picture for so long, from one to the next (100 ns): the game was minimized
/// or the PC slept, and the file ends with the last one, instead of standing
/// still for hours. A game that runs always gives some: the longest wait in 322
/// files of real games was 1.1 s, the most a file can have had 17 s, as the game
/// itself started. The sound waits for a picture too, and about so much of it can.
fn paused(last: i64, now: i64) -> bool {
    now - last >= 30 * 10_000_000
}

/// The Hardware engine went wrong with the file at `path`: Standard takes over.
/// Not where its folder has gone (the drive was unplugged) or its drive is full:
/// no engine can write there, and Hardware is still good once it can.
fn hw_failed(shared: &Shared, path: &std::path::Path, why: &str) {
    if path.parent().is_some_and(|d| d.is_dir() && !drive_full(why, crate::store::free_in(d).ok())) {
        disable_hw(shared, why);
    }
}

/// Free space a file being written needs to be ended.
const TO_END_BYTES: u64 = 100_000_000;

/// Whether a file went wrong because its drive is full: Windows says so, or
/// there is next to nothing free.
fn drive_full(why: &str, free: Option<u64>) -> bool {
    // ERROR_DISK_FULL, ERROR_HANDLE_DISK_FULL
    ["0x80070070", "0x80070027"].iter().any(|code| why.contains(code)) || free.is_some_and(|b| b < TO_END_BYTES)
}

/// No file is begun that can't be ended: one cut off by a full drive can't be
/// played at all. `bitrate`: of its picture; the sound is little beside it.
fn room_for_a_file(free: u64, bitrate: u32, seconds: u32) -> anyhow::Result<()> {
    let needs = bitrate as u64 / 8 * seconds as u64 * 5 / 4 + TO_END_BYTES;
    anyhow::ensure!(free >= needs, "the drive is full: {} MB free, a file needs {} MB", free / 1_000_000, needs / 1_000_000);
    Ok(())
}

// ---------------------------------------------------------------- does it play?
// Some graphics cards' encoders write files that never play, without reporting
// any error. The first Hardware file of each run is decoded and looked at. If
// it doesn't play, Standard takes over at once, and that card and driver are
// remembered, until the driver or the app is updated (the settings page has no
// choice of engine to try again with).

/// This card and driver wrote Hardware files that didn't play, with this
/// version of the app.
pub(crate) fn known_unplayable(marker: &std::path::Path, card: &str) -> bool {
    std::fs::read_to_string(marker).is_ok_and(|t| t.lines().take(2).eq([card, env!("CARGO_PKG_VERSION")]))
}

pub(crate) fn remember_unplayable(marker: &std::path::Path, card: &str, why: &str) {
    if let Some(d) = marker.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Err(e) = std::fs::write(marker, format!("{card}\n{}\n{why}\n", env!("CARGO_PKG_VERSION"))) {
        log::warn!("{}: {e}", marker.display());
    }
}

const HW_MARKER: &str = "hardware_unplayable.txt";
const STARTING: &str = "it fell over while its encoder started";

/// Starts a Hardware encoder with the card noted down as one that can't, until
/// it has started: a graphics driver that fails here takes the whole app with
/// it (AMD's 31.0.24002 did, see `encoder_hw::set_rate`), and without the note
/// it would again at every recording. `cardtry` finds that out beforehand, but not
/// when the app was opened by a game. The PC may as well have lost its power just
/// then, so `cardtry` tries it once more before the note is believed. Not on
/// NVIDIA, where this never happened.
fn start_noted<T>(shared: &Shared, start: impl FnOnce() -> T) -> T {
    let (marker, card) = (&shared.hw_marker, shared.hw_card.lock().clone());
    if card.contains("[10de:") || known_unplayable(marker, &card) {
        return start();
    }
    remember_unplayable(marker, &card, STARTING);
    let made = start();
    if std::fs::read_to_string(marker).is_ok_and(|t| t.contains(STARTING)) {
        let _ = std::fs::remove_file(marker);
    }
    made
}

/// The card Windows puts first, which records and makes the clips. Test hook:
/// FR_CARD, see `clip::video_card`.
pub(crate) fn first_card() -> Option<String> {
    let n = std::env::var("FR_CARD").ok().and_then(|n| n.parse().ok()).unwrap_or(0);
    cards().into_iter().nth(n)
}

/// Tried on this card (`cardtry`), the Standard engine took its program with it:
/// from then on it records on the processor.
pub(crate) fn standard_falls_over() -> bool {
    let note = std::fs::read_to_string(crate::settings::config_dir().join(CardStart::file(STANDARD))).unwrap_or_default();
    let mut lines = note.lines();
    let (card, version) = (lines.next().unwrap_or_default(), lines.next().unwrap_or_default());
    version == env!("CARGO_PKG_VERSION") && first_card().is_some_and(|c| card.starts_with(&c))
}

/// The card a note is about that was left there as `what` started: the app was gone
/// in the middle of it, for whatever reason. Not one of this run.
pub(crate) fn left_over(dir: &std::path::Path, what: &str, card: &str) -> Option<String> {
    let marker = dir.join(CardStart::file(what));
    let note = std::fs::read_to_string(&marker).ok().filter(|n| n.contains(STARTING))?;
    let noted = note.lines().next().filter(|c| c.starts_with(card) && known_unplayable(&marker, c))?;
    (!CardStart::going().contains(&marker)).then(|| noted.to_string())
}

/// What a note says is wrong, but for the one written as something starts.
pub(crate) fn verdict(note: &str) -> Option<&str> {
    note.lines().nth(2).filter(|why| *why != STARTING)
}

/// Frames after which a video being written counts as started.
pub(crate) const STARTED: usize = 30;

/// What can start on the card, for `CardStart`.
pub(crate) const RECORDING: &str = "recording";
pub(crate) const STANDARD: &str = "standard";
pub(crate) const CLIP: &str = "clip";
pub(crate) const SMALLER: &str = "smaller";
pub(crate) const SMALLER_CARD: &str = "smaller-card";

/// The same note while a clip or a smaller copy starts on the graphics card,
/// `what` each has its own. It goes with this. `cardtry` comes first; this is for
/// what only falls over in the app.
#[derive(Default)]
pub(crate) struct CardStart(Option<std::path::PathBuf>);

impl CardStart {
    /// The notes of this run of the app, one for each start under way.
    fn going() -> parking_lot::MutexGuard<'static, Vec<std::path::PathBuf>> {
        static GOING: parking_lot::Mutex<Vec<std::path::PathBuf>> = parking_lot::Mutex::new(Vec::new());
        GOING.lock()
    }

    pub fn file(what: &str) -> String {
        if what == RECORDING { HW_MARKER.into() } else { format!("card_{what}.txt") }
    }

    #[cfg(test)]
    pub fn forget_this_run() {
        Self::going().retain(|p| !p.to_string_lossy().contains("ft-card-tries-left"));
    }

    /// An error where the app closed in the middle of the last one.
    pub fn noted(dir: &std::path::Path, what: &str, card: &str) -> anyhow::Result<Self> {
        if card.contains("[10de:") {
            return Ok(Self(None));
        }
        let (marker, mut going) = (dir.join(Self::file(what)), Self::going());
        if !going.contains(&marker) {
            anyhow::ensure!(!known_unplayable(&marker, card), "{STARTING}, the last time");
            remember_unplayable(&marker, card, STARTING);
        }
        going.push(marker.clone());
        Ok(Self(Some(marker)))
    }

    pub fn over(&mut self) {
        let Some(marker) = self.0.take() else { return };
        let mut going = Self::going();
        if let Some(i) = going.iter().position(|m| *m == marker) {
            going.swap_remove(i);
        }
        if !going.contains(&marker) {
            let _ = std::fs::remove_file(marker);
        }
    }
}

impl Drop for CardStart {
    fn drop(&mut self) {
        self.over();
    }
}

/// Hardware is left alone on a card that is noted down, and used again once the
/// note is gone (`cardtry`).
fn hw_as_noted(shared: &Shared, card: &str) {
    if known_unplayable(&shared.hw_marker, card) {
        if !shared.hw_disabled.swap(true, Ordering::Relaxed) {
            shared.hw_noted.store(true, Ordering::Relaxed);
            log::warn!("hardware capture engine not used: it went wrong on this card and driver before");
        }
    } else if shared.hw_noted.swap(false, Ordering::Relaxed) {
        shared.hw_disabled.store(false, Ordering::Relaxed);
    }
}

/// Hardware was chosen (again): it gets a fresh try.
pub fn retry_hw(shared: &Shared) {
    shared.hw_disabled.store(false, Ordering::Relaxed);
    shared.hw_checked.store(false, Ordering::Relaxed);
    *shared.hw_note.lock() = None;
    let _ = std::fs::remove_file(&shared.hw_marker);
}

/// Looks at a finished Hardware file, until one of this run was judged. Never
/// while a round is played, as it takes some of the processor: the next file
/// is asked. NVIDIA's are the only ones that wait: AMD's are known to do this,
/// no other was ever seen recording, and most of a game would be lost.
fn check_hw_file(shared: &Shared, path: &std::path::Path, len_ms: i64, bar_ms: Option<i64>) {
    let round = shared.hud_visible.load(Ordering::Relaxed) || shared.round_on.load(Ordering::Relaxed);
    if shared.hw_checked.load(Ordering::Relaxed) || (round && shared.hw_card.lock().contains("[10de:")) {
        return;
    }
    // Only when nothing else needs the processor.
    unsafe {
        use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
    }
    let t = Instant::now();
    let plays = crate::health::plays(path, len_ms, bar_ms);
    log::info!("does {} play: {plays:?} ({} ms)", file_name(path), t.elapsed().as_millis());
    // Gone while it was looked at: that says nothing about the card.
    if !path.exists() {
        return;
    }
    if plays != crate::health::Plays::Unsure {
        shared.hw_checked.store(true, Ordering::Relaxed);
    }
    if let crate::health::Plays::No(why) = plays {
        let card = shared.hw_card.lock().clone();
        remember_unplayable(&shared.hw_marker, &card, why);
        disable_hw(shared, &format!("{} doesn't play on this graphics card: {why}", file_name(path)));
        *shared.hw_note.lock() = Some("The video from your graphics card didn't play, so Showcase now uses its backup way to record. Anything recorded before that can't be played.");
        // The file being written now is from the same encoder: cut it.
        shared.cut_request.store(true, Ordering::Relaxed);
    }
}

/// Test hook: FR_ENC_START says how each encoder start goes, in order, as
/// "ms to wait first" or "fail" ("0,20000,fail"); later ones are normal.
fn test_start() -> anyhow::Result<()> {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let Ok(plan) = std::env::var("FR_ENC_START") else { return Ok(()) };
    match plan.split(',').nth(N.fetch_add(1, Ordering::Relaxed)).map(str::trim) {
        Some("fail") => anyhow::bail!("forced failure (FR_ENC_START)"),
        Some(ms) => std::thread::sleep(Duration::from_millis(ms.parse().unwrap_or(0))),
        None => {}
    }
    Ok(())
}

/// Makes an encoder and its file. Slow: never on the recording thread.
fn make_encoder(shared: &Shared, device: &SendDevice, cfg: &RecordConfig, w: u32, h: u32) -> anyhow::Result<(Enc, PathBuf)> {
    let t = Instant::now();
    let made = try_make_encoder(shared, device, cfg, w, h);
    match &made {
        Ok((enc, path)) => log::info!("{} encoder for {} started in {} ms", enc.name(), path.display(), t.elapsed().as_millis()),
        Err(e) => log::warn!("encoder start failed after {} ms: {e:#}", t.elapsed().as_millis()),
    }
    made
}

fn try_make_encoder(shared: &Shared, device: &SendDevice, cfg: &RecordConfig, w: u32, h: u32) -> anyhow::Result<(Enc, PathBuf)> {
    test_start()?;
    anyhow::ensure!(cfg.chunks_dir.is_dir(), "{} isn't there", cfg.chunks_dir.display());
    let (ow, oh) = out_size(w, h, cfg.preset.height);
    let ecfg = EncoderConfig { src_width: w, src_height: h, out_width: ow, out_height: oh, fps: cfg.preset.fps, bitrate: bits(&cfg.preset, (ow, oh)), audio: cfg.audio };
    if let Ok(free) = crate::store::free_in(&cfg.chunks_dir) {
        room_for_a_file(free, ecfg.bitrate, cfg.chunk_seconds)?;
    }
    if wants_hw(shared, cfg) {
        let path = cfg.chunks_dir.join(chunk_name());
        match start_noted(shared, || HwEncoder::new(&path, ecfg, &device.0)) {
            Ok(enc) => return Ok((Enc::Hw(enc), path)),
            Err(e) => {
                let _ = std::fs::remove_file(&path);
                hw_failed(shared, &path, &format!("{e:#}"));
            }
        }
    }
    let path = cfg.chunks_dir.join(chunk_name());
    match ChunkEncoder::new(&path, ecfg) {
        Ok(enc) => Ok((Enc::Std(enc), path)),
        Err(e) => {
            let _ = std::fs::remove_file(&path);
            Err(e)
        }
    }
}

impl Capture {
    /// An encoder still starting is no longer wanted: it's closed and its
    /// file removed once it's ready, on its own thread.
    fn drop_starting(&mut self) {
        self.starting.discard(|made| {
            if let Ok((enc, path)) = made {
                throw_away(enc, &path);
            }
        });
    }

    /// Starts making the next file's encoder on its own thread, unless one
    /// is already being made or the last one failed moments ago.
    fn begin_next(&mut self, cfg: &RecordConfig, w: u32, h: u32) {
        if self.starting.idle() && clock::qpc_100ns() >= self.fail_backoff_until {
            let (sh, dev, c2) = (self.shared.clone(), SendDevice(self.device.clone()), cfg.clone());
            self.starting.begin(MadeFor::new(cfg, w, h), move || make_encoder(&sh, &dev, &c2, w, h));
        }
    }

    /// The next file's encoder once it's ready and still right for it (see
    /// `next_step`). Until then None, and nothing waits.
    fn next_encoder(&mut self, cfg: &RecordConfig, w: u32, h: u32) -> Option<(Enc, PathBuf)> {
        let made = self.starting.take();
        let start = match &made {
            Some(Ok((enc, _))) => Start::Made { hw: enc.is_hw(), failed: enc.failed() },
            Some(Err(_)) => Start::Error,
            None if self.starting.idle() => Start::Idle,
            None => Start::Making(self.starting.since.elapsed()),
        };
        let wanted = self.starting.made_for.as_ref() == Some(&MadeFor::new(cfg, w, h));
        let step = next_step(start, wanted, wants_hw(&self.shared, cfg));
        match step {
            Next::Use => return made.and_then(Result::ok),
            Next::Begin => self.begin_next(cfg, w, h),
            Next::Wait => {}
            Next::Drop => self.drop_starting(),
            Next::Failed => {
                self.fail_backoff_until = clock::qpc_100ns() + 50_000_000;
                let why = made.as_ref().and_then(|m| m.as_ref().err()).map(|e| format!("{e:#}")).unwrap_or_else(|| "it failed at once".into());
                let _ = self.shared.events.send(CaptureEvent::Error(format!("could not start encoder: {why}")));
                if !cfg.chunks_dir.is_dir() {
                    let _ = self.shared.events.send(CaptureEvent::FolderGone);
                }
            }
            Next::GiveUpHardware => {
                disable_hw(&self.shared, &format!("still starting after {} s", START_STUCK.as_secs()));
                self.drop_starting();
            }
            Next::Stuck => {
                if !std::mem::replace(&mut self.starting.told_stuck, true) {
                    let _ = self.shared.events.send(CaptureEvent::Error(format!("the next recording file's encoder is still starting after {} s", START_STUCK.as_secs())));
                }
            }
        }
        if let Some(Ok((enc, path))) = made {
            std::thread::spawn(move || throw_away(enc, &path));
        }
        None
    }

    /// A frame had to be dropped: send the previous frame again in its place.
    /// The MP4 is written at a constant frame rate, so skipping a frame would
    /// shorten the chunk and drift the footage against the timeline.
    fn repeat_last(&mut self, rel: i64) {
        let Some(s) = self.last_slot else { return };
        self.ring[s].2.store(clock::qpc_100ns().max(1), Ordering::Release);
        if let Some(a) = self.active.as_mut() {
            if a.enc.send_slot(&self.ring[s], rel).is_ok() {
                self.shared.stats.duplicated.fetch_add(1, Ordering::Relaxed);
            }
            a.last_ts = a.t0 + rel;
        }
    }

    /// Block until the GPU has executed everything queued so far (the frame
    /// copy). False if it takes over 25 ms.
    fn wait_copy(&mut self) -> bool {
        unsafe {
            if self.copy_done.is_none() {
                let desc = D3D11_QUERY_DESC { Query: D3D11_QUERY_EVENT, MiscFlags: 0 };
                let mut q = None;
                if self.device.CreateQuery(&desc, Some(&mut q)).is_err() {
                    self.context.Flush();
                    return true;
                }
                self.copy_done = q;
            }
            let Some(q) = self.copy_done.as_ref() else {
                self.context.Flush();
                return true;
            };
            self.context.End(q);
            self.context.Flush();
            let start = std::time::Instant::now();
            loop {
                let mut done = windows::core::BOOL(0);
                let ok = self.context.GetData(q, Some(&mut done as *mut _ as *mut core::ffi::c_void), std::mem::size_of::<windows::core::BOOL>() as u32, 0).is_ok();
                self.last_wait_us = start.elapsed().as_micros() as u64;
                if ok && done.as_bool() {
                    return true;
                }
                if start.elapsed() > std::time::Duration::from_millis(25) {
                    return false;
                }
                std::thread::yield_now();
            }
        }
    }

    fn ensure_ring(&mut self, w: u32, h: u32, format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT) -> windows::core::Result<()> {
        if self.ring_size == (w, h) && !self.ring.is_empty() {
            return Ok(());
        }
        self.ring.clear();
        for _ in 0..RING {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut tex = None;
            unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut tex))? };
            let tex = tex.unwrap();
            let dxgi: IDXGISurface = tex.cast()?;
            let surf: IDirect3DSurface = unsafe { CreateDirect3D11SurfaceFromDXGISurface(&dxgi)? }.cast()?;
            self.ring.push((tex, surf, Arc::new(AtomicI64::new(0))));
        }
        self.ring_size = (w, h);
        Ok(())
    }

    fn finish_active(&mut self) {
        if let Some(a) = self.active.take() {
            let events = self.shared.events.clone();
            let start_ms = clock::qpc_to_epoch_ms(a.t0);
            let end_ms = clock::qpc_to_epoch_ms(a.last_ts);
            let path = a.path;
            let bar_ms = a.bar_ms;
            let file = file_name(&path);
            let frames = a.enc.frames_sent();
            let perf = self.shared.stats.summary(a.enc.name());
            self.shared.stats.reset();
            log::info!("chunk {file}: {} frames encoded, {} dropped so far this run; perf {}", frames, self.shared.frames_dropped.load(Ordering::Relaxed), perf.line());
            *self.shared.last_perf.lock() = Some(perf);
            // Counted until its thread is done: see `files_done`.
            let finishing = crate::lifecycle::FinishingGuard::new(self.shared.finishing.clone());
            self.shared.recording.store(false, Ordering::SeqCst);
            let was_hw = a.enc.is_hw();
            let shared = self.shared.clone();
            let (mut enc, mut sound) = (a.enc, a.sound);
            let (tx, late) = crossbeam_channel::unbounded();
            self.ending = Some(tx);
            // Up to where its last picture ends.
            let end = a.last_ts - a.t0 + 10_000_000 / enc.cfg().fps.max(1) as i64;
            std::thread::spawn(move || {
                let _finishing = finishing;
                if enc.cfg().audio && !enc.failed() {
                    let pcm = sound.close(end, &late, LAST_SOUND);
                    if !pcm.is_empty() {
                        let _ = enc.send_audio(pcm);
                    }
                }
                drop(late);
                let side_paths: Vec<_> = sound.sides.iter().map(|(_, w)| w.path.clone()).collect();
                let done = ChunkRef { whole_sound: sound.of.whole, voice_only: sound.of.voice_only, sound_missing: sound.sound_missing(), ..ChunkRef::new(file.clone(), start_ms, end_ms) };
                let r = enc.finish();
                // The separate tracks are done before the chunk is announced,
                // so the replay finds them with it.
                for (_, w) in sound.sides {
                    w.finish();
                }
                let remove_all = || {
                    let _ = std::fs::remove_file(&path);
                    for p in &side_paths {
                        let _ = std::fs::remove_file(p);
                    }
                };
                let never_ended = r.as_ref().is_err_and(|e| e.is::<crate::encoder_hw::NeverEnded>());
                if was_hw && !never_ended && let Err(e) = &r {
                    hw_failed(&shared, &path, &format!("finalising chunk: {e:#}"));
                }
                // Before it's announced: from then on the file may be moved or deleted.
                if was_hw && r.is_ok() && frames > 1 {
                    check_hw_file(&shared, &path, end_ms - start_ms, bar_ms);
                }
                match r {
                    Ok(()) if frames > 1 => {
                        let _ = events.send(CaptureEvent::ChunkFinished(done));
                    }
                    Ok(()) => remove_all(),
                    Err(e) => {
                        let _ = events.send(CaptureEvent::Error(format!("finalising {file}: {e:#}")));
                        // It can't be played, and may still be open: it goes
                        // with the next clean-up (`Store::prune`).
                        if never_ended {
                            return;
                        }
                        // Keep partial files only if they have content.
                        if std::fs::metadata(&path).map(|m| m.len() < 4096).unwrap_or(true) {
                            remove_all();
                        } else {
                            let _ = events.send(CaptureEvent::ChunkFinished(done));
                        }
                    }
                }
            });
        }
    }

    fn skip_sound(&mut self) {
        while next_sound(&self.shared.audio_rx, &mut self.ending).is_some() {}
    }

    fn feed_audio(&mut self, frame_rel_ts: i64) {
        let Some(a) = self.active.as_mut().filter(|a| a.enc.cfg().audio) else {
            self.skip_sound();
            return;
        };
        while let Some(p) = next_sound(&self.shared.audio_rx, &mut self.ending) {
            a.sound.take(p);
        }
        // Starvation guard: never let audio fall far behind video, or the muxer stalls.
        let pcm = a.sound.settle(frame_rel_ts);
        if !pcm.is_empty() {
            let _ = a.enc.send_audio(pcm);
        }
    }
}

impl GraphicsCaptureApiHandler for Capture {
    type Flags = Arc<Shared>;
    type Error = anyhow::Error;

    fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
        let card = adapter_key(&ctx.device);
        log::info!("graphics card for capture: {card}");
        hw_as_noted(&ctx.flags, &card);
        *ctx.flags.hw_card.lock() = card;
        Ok(Self {
            shared: ctx.flags,
            device: ctx.device,
            context: ctx.device_context,
            ring: Vec::new(),
            copy_done: None,
            last_slot: None,
            ring_size: (0, 0),
            ring_idx: 0,
            active: None,
            ending: None,
            starting: Starting::default(),
            last_wait_us: 0,
            next_due: 0,
            last_ocr: 0,
            last_perf: 0,
            last_hud: 0,
            slant: Default::default(),
            last_feed: 0,
            fail_backoff_until: 0,
        })
    }

    fn on_frame_arrived(&mut self, frame: &mut Frame, _ctl: InternalCaptureControl) -> Result<(), Self::Error> {
        let ts = frame.timestamp()?.Duration;
        let (w, h) = (frame.width(), frame.height());
        self.shared.last_frame_ms.store(clock::qpc_to_epoch_ms(ts), Ordering::Relaxed);

        // ---- benchmark: the game's own overlay, once a second, from a
        // small crop (the same in every turn, so it doesn't skew the result)
        let stage = crate::overhead::Stage::from_u8(self.shared.test_stage.load(Ordering::Relaxed));
        // Off only in the benchmark's turns of just watching.
        let works = stage.is_none_or(|s| s.works());
        if stage.is_some() && ts - self.last_perf >= 10_000_000 && !self.shared.ocr_tx.is_full() {
            self.last_perf = ts;
            let px = |f: f32, n: u32| ((f * n as f32) as u32).min(n);
            let [x0, y0, x1, y1] = PERF_STRIP;
            if let Ok(buf) = frame.buffer_crop(px(x0, w), px(y0, h), px(x1, w), px(y1, h).max(1)) {
                let mut tmp = Vec::new();
                let bytes = buf.as_nopadding_buffer(&mut tmp).to_vec();
                let img = Image { width: buf.width(), height: buf.height(), bgra: bytes };
                let _ = self.shared.ocr_tx.try_send(OcrFrame { t_ms: clock::qpc_to_epoch_ms(ts), image: img, perf: true });
            }
        }

        // ---- health bar, once a second: a copy of a small box only.
        if ts - self.last_hud >= 10_000_000 {
            self.last_hud = ts;
            let l = *self.shared.layout.lock();
            let mut read = |(x0, y0, x1, y1): (u32, u32, u32, u32), f: &dyn Fn(&[u8], u32, u32) -> bool| -> Option<bool> {
                let buf = frame.buffer_crop(x0, y0, x1, y1).ok()?;
                let mut tmp = Vec::new();
                let (bw, bh) = (buf.width(), buf.height());
                Some(f(buf.as_nopadding_buffer(&mut tmp), bw, bh))
            };
            let (hud, slanted) = crate::pixelcheck::find_bar(&l, w, h, &mut read);
            if let Some(d) = self.slant.feed(clock::qpc_to_epoch_ms(ts), slanted.filter(|_| hud == Some(true)), l.slant) {
                self.shared.layout.lock().slant = Some(d.slant);
                *self.shared.drawn.lock() = Some(d);
            }
            let bar = read(crate::pixelcheck::summary_crop(&l, w, h), &crate::pixelcheck::summary_in_crop);
            // The main menu or a page behind it: back at the menu within a second,
            // not when its words are read (a quick requeue merged two games).
            if hud != Some(true) {
                let now = clock::qpc_to_epoch_ms(ts);
                if crate::pixelcheck::on_menu(&l, w, h, &mut read) {
                    self.shared.menu_seen_ms.store(now, Ordering::Relaxed);
                } else if !self.shared.round_on.load(Ordering::Relaxed) && crate::pixelcheck::may_cover_menu(&l, w, h, &mut read) {
                    self.shared.over_menu_ms.store(now, Ordering::Relaxed);
                }
            }
            if let (Some(hud), Some(summary)) = (hud, bar) {
                self.shared.hud_visible.store(hud, Ordering::Relaxed);
                if hud && let Some(a) = self.active.as_mut() {
                    a.bar_ms = Some((ts - a.t0) / 10_000);
                }
                // The tab row only on a summary screen (when the recording
                // may end): a third small copy only then.
                let (standout, final_tabs) = if summary {
                    let crop = crate::pixelcheck::tabs_crop(&l, w, h);
                    frame.buffer_crop(crop.0, crop.1, crop.2, crop.3).ok().map(|buf| {
                        let mut tmp = Vec::new();
                        let (bw, bh) = (buf.width(), buf.height());
                        crate::pixelcheck::tabs_in_crop(buf.as_nopadding_buffer(&mut tmp), bw, bh)
                    }).unwrap_or((false, false))
                } else {
                    (false, false)
                };
                let c = crate::pixelcheck::Clues { hud, summary, standout, final_tabs, cash_panel: false, clock_plate: false };
                let _ = self.shared.hud_tx.try_send((clock::qpc_to_epoch_ms(ts), c));
            } else {
                // Can't look: the text reader keeps reading the screen (for
                // menus, round starts and ends); what it reads of play in a
                // round isn't used (Engine::apply_signal).
                self.shared.hud_visible.store(false, Ordering::Relaxed);
            }
        }

        // ---- during a recorded round, once a second: sharp pictures of the
        // kill feed and the pop-up (two small copies, no reading), read after
        // the game instead of the compressed video. Skipped while the writer
        // is behind.
        let round = self.shared.hud_visible.load(Ordering::Relaxed) || self.shared.round_on.load(Ordering::Relaxed);
        if (round || self.shared.round_by_clock.load(Ordering::Relaxed)) && works && self.shared.recording.load(Ordering::Relaxed) && ts - self.last_feed >= 10_000_000 && self.shared.feed_tx.is_empty() {
            self.last_feed = ts;
            let t = clock::qpc_to_epoch_ms(ts);
            let dir = self.shared.config.lock().chunks_dir.parent().map(|p| p.join("feed"));
            if let Some(dir) = dir {
                let l = *self.shared.layout.lock();
                for (kind, _) in crate::feedpics::KINDS {
                    let [cut, of] = crate::feedpics::cut(kind, &l, w, h);
                    if let Ok(buf) = frame.buffer_crop(cut.0, cut.1, cut.2, cut.3) {
                        let mut tmp = Vec::new();
                        let bgra = buf.as_nopadding_buffer(&mut tmp).to_vec();
                        let _ = self.shared.feed_tx.try_send(FeedPicture { path: dir.join(crate::feedpics::file_name(t, kind)), bgra, cut, of, size: (w, h) });
                    }
                }
            }
        }

        // ---- OCR grab (independent of recording), never while a round is on
        // screen: those are read from the recording after the game.
        if works && !round && ts - self.last_ocr >= OCR_GRAB_INTERVAL_100NS && !self.shared.ocr_tx.is_full() {
            self.last_ocr = ts;
            if let Ok(buf) = frame.buffer() {
                let mut tmp = Vec::new();
                let bytes = buf.as_nopadding_buffer(&mut tmp).to_vec();
                let img = Image { width: buf.width(), height: buf.height(), bgra: bytes };
                // In the menus: a cheap look (three rows of pixels) for the
                // map's loading screen, so it gets recorded and reading stops.
                if (!self.shared.recording.load(Ordering::Relaxed) || self.shared.in_lobby.load(Ordering::Relaxed)) && crate::postmatch::loading_colour_bgra(&img.bgra, img.width as usize, img.height as usize).is_some() {
                    self.shared.loading_seen_ms.store(clock::qpc_to_epoch_ms(ts), Ordering::Relaxed);
                }
                match self.shared.ocr_tx.try_send(OcrFrame { t_ms: clock::qpc_to_epoch_ms(ts), image: img, perf: false }) {
                    Ok(()) | Err(TrySendError::Full(_)) => {}
                    Err(TrySendError::Disconnected(_)) => {}
                }
            }
        }

        // ---- recording
        let t_cb = std::time::Instant::now();
        let recorded = self.record(frame, ts, w, h);
        if let Ok(true) = recorded {
            // Queue depth excluding the frame just handed over.
            let q = self.active.as_ref().map(|a| a.enc.queued().saturating_sub(1)).unwrap_or(0);
            let wait = std::mem::take(&mut self.last_wait_us);
            self.shared.stats.frame(t_cb.elapsed().as_micros() as u64, wait, q);
        }
        recorded.map(|_| ())
    }

    fn on_closed(&mut self) -> Result<(), Self::Error> {
        self.finish_active();
        self.drop_starting();
        self.shared.hud_visible.store(false, Ordering::Relaxed);
        let _ = self.shared.events.send(CaptureEvent::Closed);
        Ok(())
    }
}

impl Capture {
    /// The recording path of a frame. Ok(true) if the frame was handled by an
    /// active chunk (encoded, duplicated over or dropped), for the stats.
    fn record(&mut self, frame: &mut Frame, ts: i64, w: u32, h: u32) -> anyhow::Result<bool> {
        if !self.shared.want_record.load(Ordering::Relaxed) {
            if self.active.is_some() {
                self.finish_active();
            }
            self.drop_starting();
            self.skip_sound();
            return Ok(false);
        }

        let cfg = self.shared.config.lock().clone();
        let interval = 10_000_000 / cfg.preset.fps.max(1) as i64;
        if ts < self.next_due - interval / 4 {
            self.feed_audio(self.active.as_ref().map(|a| ts - a.t0).unwrap_or(0));
            return Ok(false);
        }
        self.next_due = if self.next_due + interval < ts - interval { ts + interval } else { self.next_due + interval };

        // Rotate / restart conditions
        let cut = self.shared.cut_request.swap(false, Ordering::Relaxed);
        // The next file's encoder, if it was ready at the 2-minute mark.
        let mut next = None;
        if let Some(a) = &self.active {
            let age = ts - a.t0;
            let ec = a.enc.cfg();
            let resized = ec.src_width != w || ec.src_height != h;
            let settings_changed = ec.fps != cfg.preset.fps
                || ec.bitrate != bits(&cfg.preset, (ec.out_width, ec.out_height))
                || ec.audio != cfg.audio
                || a.sound.of != SoundOf::new(&cfg);
            let failed = a.enc.failed();
            if failed {
                if let Enc::Hw(e) = &a.enc {
                    hw_failed(&self.shared, &a.path, &format!("failed mid-chunk: {}", e.fail_reason().unwrap_or_default()));
                }
                let _ = self.shared.events.send(CaptureEvent::Error("encoder failed; restarting chunk".into()));
            }
            if resized || settings_changed || failed {
                self.finish_active();
                self.drop_starting();
            } else if cut || paused(a.last_ts, ts) {
                self.finish_active();
            } else if age >= cfg.chunk_seconds as i64 * 10_000_000 {
                // 2 minutes: the file ends only once the next encoder is
                // ready and good, and keeps recording until then.
                next = self.next_encoder(&cfg, w, h);
                // Nor is it to go on until the drive is full.
                if next.is_some() || crate::store::free_in(&cfg.chunks_dir).is_ok_and(|free| free < TO_END_BYTES * 2) {
                    self.finish_active();
                }
            } else if age >= (cfg.chunk_seconds as i64 - 6) * 10_000_000 {
                self.begin_next(&cfg, w, h);
            }
        }

        if self.active.is_none() {
            // Until an encoder is ready this frame (and its sound) is
            // skipped, and nothing waits for it.
            let Some((enc, path)) = next.or_else(|| self.next_encoder(&cfg, w, h)) else {
                self.skip_sound();
                return Ok(false);
            };
            let file = file_name(&path);
            log::info!("chunk {file}: {} engine", enc.name());
            *self.shared.active_engine.lock() = enc.name().to_string();
            self.shared.stats.reset();
            let _ = self.shared.events.send(CaptureEvent::ChunkStarted { file: file.clone(), start_ms: clock::qpc_to_epoch_ms(ts) });
            let sound = ChunkSound::new(ts, &cfg, &file);
            self.active = Some(Active { enc, path, t0: ts, last_ts: ts, sound, bar_ms: None });
            self.shared.recording.store(true, Ordering::Relaxed);
        }

        self.ensure_ring(w, h, frame.desc().Format)?;
        // Find a slot the encoder has finished with. If it's fallen behind and
        // every slot is still queued, drop this frame: overwriting a queued one
        // would put later footage at an earlier timestamp.
        let now = clock::qpc_100ns();
        let free = (0..RING).map(|k| (self.ring_idx + k) % RING).find(|&i| crate::encoder::slot_free(self.ring[i].2.load(Ordering::Acquire), now));
        let a_rel = ts - self.active.as_ref().unwrap().t0;
        let Some(slot) = free else {
            self.shared.frames_dropped.fetch_add(1, Ordering::Relaxed);
            self.shared.stats.dropped.fetch_add(1, Ordering::Relaxed);
            self.repeat_last(a_rel);
            self.feed_audio(a_rel);
            return Ok(true);
        };
        self.ring_idx = slot + 1;
        self.ring[slot].2.store(now.max(1), Ordering::Release);
        unsafe {
            self.context.CopyResource(&self.ring[slot].0, frame.as_raw_texture());
        }
        // The encoder reads the texture on its own schedule. Under game load
        // the copy can still be queued on the GPU when it does, and it then
        // encodes whatever the slot held before (footage replaying a third of
        // a second). Wait for the copy to finish; drop the frame if it's slow.
        // The Hardware engine reads it on the same device context, after the
        // copy in GPU order, so it needs no wait.
        let hw = self.active.as_ref().is_some_and(|a| a.enc.is_hw());
        if !hw && !self.wait_copy() {
            self.ring[slot].2.store(0, Ordering::Release);
            self.shared.frames_dropped.fetch_add(1, Ordering::Relaxed);
            self.shared.stats.dropped.fetch_add(1, Ordering::Relaxed);
            self.repeat_last(a_rel);
            self.feed_audio(a_rel);
            return Ok(true);
        }
        self.last_slot = Some(slot);
        let a = self.active.as_mut().unwrap();
        let rel = ts - a.t0;
        a.last_ts = ts;
        if let Err(e) = a.enc.send_slot(&self.ring[slot], rel) {
            let _ = self.shared.events.send(CaptureEvent::Error(format!("send frame: {e:#}")));
            self.finish_active();
            self.drop_starting();
            return Ok(false);
        }
        self.shared.frames_encoded.fetch_add(1, Ordering::Relaxed);
        self.feed_audio(rel);
        Ok(true)
    }

}

// SAFETY: the handler is created on and only used from the capture thread; the
// D3D11 device/context and WinRT surfaces it holds are free-threaded.
unsafe impl Send for Capture {}

impl Drop for Capture {
    fn drop(&mut self) {
        self.finish_active();
        self.drop_starting();
    }
}

#[cfg(test)]
pub(crate) use tests::record_sound;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    /// Records what comes in for some seconds as a file of the app is, with a black
    /// picture. `each` is called every second, with how many are over.
    pub fn record_sound(rx: &crossbeam_channel::Receiver<AudioPacket>, cfg: &RecordConfig, file: &str, secs: u32, each: &mut dyn FnMut(u32)) {
        let (_, device) = crate::clip::video_card().unwrap();
        let ec = EncoderConfig { src_width: 640, src_height: 360, out_width: 640, out_height: 360, fps: 30, bitrate: 1_000_000, audio: true };
        let mut enc = HwEncoder::new(&cfg.chunks_dir.join(file), ec, &device).unwrap();
        let desc = D3D11_TEXTURE2D_DESC {
            Width: 640,
            Height: 360,
            MipLevels: 1,
            ArraySize: 1,
            Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut tex = None;
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut tex)).unwrap() };
        let tex = tex.unwrap();
        let t0 = clock::qpc_100ns();
        let mut sound = ChunkSound::new(t0, cfg, file);
        for i in 0..secs as i64 * 30 {
            let ts = i * 10_000_000 / 30;
            if i % 30 == 0 {
                each(i as u32 / 30);
            }
            while clock::qpc_100ns() - t0 < ts {
                std::thread::sleep(Duration::from_millis(2));
            }
            enc.send_frame(&tex, ts, Default::default()).unwrap();
            rx.try_iter().for_each(|p| sound.take(p));
            enc.send_audio(sound.settle(ts)).unwrap();
        }
        enc.finish().unwrap();
        sound.sides.into_iter().for_each(|(_, w)| w.finish());
    }

    const GOOD_STD: Start = Start::Made { hw: false, failed: false };
    const GOOD_HW: Start = Start::Made { hw: true, failed: false };

    #[test]
    fn only_a_good_wanted_encoder_ends_the_open_file() {
        assert_eq!(next_step(GOOD_HW, true, true), Next::Use);
        assert_eq!(next_step(GOOD_STD, true, false), Next::Use);
        // Not started, not ready, failed, or failed since.
        assert_eq!(next_step(Start::Idle, false, true), Next::Begin);
        assert_eq!(next_step(Start::Making(Duration::from_secs(46)), true, true), Next::Wait);
        assert_eq!(next_step(Start::Error, true, true), Next::Failed);
        assert_eq!(next_step(Start::Made { hw: true, failed: true }, true, true), Next::Failed);
        // Wrong engine: Hardware was turned off, or on, while it started.
        assert_eq!(next_step(GOOD_HW, true, false), Next::Drop);
        assert_eq!(next_step(GOOD_STD, true, true), Next::Drop);
    }

    #[test]
    fn a_start_for_something_else_is_dropped_without_waiting_for_it() {
        for s in [Start::Making(Duration::ZERO), Start::Making(START_STUCK), GOOD_HW, GOOD_STD, Start::Error] {
            assert_eq!(next_step(s, false, true), Next::Drop, "{s:?}");
        }
    }

    #[test]
    fn a_start_that_never_returns_falls_back_to_standard_once() {
        assert_eq!(next_step(Start::Making(START_STUCK), true, true), Next::GiveUpHardware);
        // Standard (or Hardware already given up on): no more starts pile up.
        assert_eq!(next_step(Start::Making(START_STUCK * 10), true, false), Next::Stuck);
    }

    fn config() -> RecordConfig {
        RecordConfig { preset: crate::settings::Quality::Hd30.preset(), audio: true, chunk_seconds: 120, chunks_dir: "a".into(), engine: CaptureEngine::Hardware, split: true, voice_only: true, mic: true, whole_sound: false }
    }

    #[test]
    fn what_makes_a_start_no_longer_wanted() {
        let was = MadeFor::new(&config(), 1920, 1080);
        assert_ne!(was, MadeFor::new(&config(), 1280, 720), "new window size");
        let changes: [(&str, fn(&mut RecordConfig)); 4] = [
            ("quality", |c| c.preset = crate::settings::Quality::Max.preset()),
            ("sound", |c| c.audio = false),
            ("engine", |c| c.engine = CaptureEngine::Standard),
            ("folder", |c| c.chunks_dir = "b".into()),
        ];
        for (what, change) in changes {
            let mut c = config();
            change(&mut c);
            assert_ne!(was, MadeFor::new(&c, 1920, 1080), "{what}");
        }
        // These don't touch the encoder.
        let c = RecordConfig { chunk_seconds: 60, split: false, mic: false, ..config() };
        assert_eq!(was, MadeFor::new(&c, 1920, 1080));
    }

    /// A file knows that its sound is everything the PC played, but only where
    /// that wasn't the player's own choice.
    #[test]
    fn a_file_says_when_windows_gave_only_the_whole_sound() {
        let of = |audio, split, whole_sound| SoundOf::new(&RecordConfig { audio, split, whole_sound, ..config() }).whole;
        assert!(of(true, false, true));
        assert!(!of(true, false, false) && !of(false, false, true));
    }

    /// The sound still under way when a file ends: a mic 0.3 s late lost the end of
    /// every file, and one that gave nothing took the game's sound there with it.
    #[test]
    fn a_file_that_ends_gets_its_last_sound_and_no_more() {
        let dir = std::env::temp_dir().join(format!("ft-last-sound-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ms = |ms: i64, v: i16| (0..ms * 96).flat_map(|_| v.to_le_bytes()).collect::<Vec<u8>>();
        let packet = |track, at: i64, long: i64, v| AudioPacket { track, qpc_100ns: 7_000_000 + at * 10_000, pcm: ms(long, v), missing: false };
        let ended = |mic: &[(i64, i64)], file: &str| {
            let mut s = ChunkSound::new(7_000_000, &RecordConfig { chunks_dir: dir.clone(), ..config() }, file);
            for p in [packet(Track::Game, 0, 990, 100), packet(Track::Other, 0, 800, 0), packet(Track::Mic, 0, 700, 7)] {
                s.take(p);
            }
            let mut all = s.settle(10_000_000);
            assert_eq!(all.len(), ms(700, 0).len(), "only what all of them have");
            // It comes to the open file, and to the one that ended too.
            let (tx, rx) = crossbeam_channel::unbounded();
            let (to_ended, late) = crossbeam_channel::unbounded();
            let mut ending = Some(to_ended);
            tx.send(packet(Track::Game, 990, 100, 100)).unwrap();
            tx.send(packet(Track::Other, 800, 300, 0)).unwrap();
            mic.iter().for_each(|&(at, long)| tx.send(packet(Track::Mic, at, long, 7)).unwrap());
            assert_eq!(std::iter::from_fn(|| next_sound(&rx, &mut ending)).count(), 2 + mic.len());
            let asked = Instant::now();
            all.extend(s.close(10_000_000, &late, Duration::from_millis(200)));
            let waited = asked.elapsed() >= Duration::from_millis(200);
            drop(late);
            tx.send(packet(Track::Game, 1_090, 10, 100)).unwrap();
            assert!(next_sound(&rx, &mut ending).is_some() && ending.is_none(), "it has all it wants");
            for (l, w) in s.sides {
                assert_eq!(l.position_100ns(), 10_000_000, "{:?}", w.track);
                w.finish();
            }
            (all, waited)
        };
        assert!(ended(&[(700, 100), (800, 250)], "a.mp4") == (ms(1_000, 107), false), "all of the mic, up to the end");
        assert!(ended(&[], "b.mp4") == ([ms(700, 107), ms(300, 100)].concat(), true), "the game's goes on without the mic");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// "Music isn't recorded": not hidden in the video's own track either.
    #[test]
    fn with_only_voice_chat_the_videos_own_track_is_the_separate_ones_together() {
        let of = |voice_only, mic, split| SoundOf::new(&RecordConfig { voice_only, mic, split, ..config() });
        assert_eq!(of(true, true, true).mixed(), SIDE);
        assert_eq!(of(true, false, true).mixed(), [Track::Game, Track::Other]);
        assert_eq!(of(false, true, true).mixed(), [Track::Mix, Track::Mic]);
        assert_eq!(of(false, false, true).mixed(), [Track::Mix]);
        assert_eq!(of(true, true, false).mixed(), [Track::Mix], "Windows gives only the whole");
        assert!(!of(true, true, false).voice_only && of(true, true, true) != of(false, true, true));
        // A last packet of the whole PC, as the choice was just changed, goes nowhere.
        let dir = std::env::temp_dir().join(format!("ft-voice-only-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = ChunkSound::new(0, &RecordConfig { chunks_dir: dir.clone(), mic: false, ..config() }, "a.mp4");
        let ms = |ms: i64, v: i16| (0..ms * 96).flat_map(|_| v.to_le_bytes()).collect::<Vec<u8>>();
        for (track, v) in [(Track::Mix, 9_000), (Track::Game, 100), (Track::Other, 20)] {
            s.take(AudioPacket { track, qpc_100ns: 0, pcm: ms(50, v), missing: false });
        }
        assert_eq!(s.settle(500_000), ms(50, 120));
        // No voice app, or Windows hangs over one: the game's sound goes on.
        s.take(AudioPacket { track: Track::Game, qpc_100ns: 500_000, pcm: ms(950, 100), missing: false });
        assert_eq!(s.settle(10_000_000), ms(850, 100));
        // Windows doesn't give the game's for a while: silence, noted if it's long.
        for (from, noted) in [(1_000, false), (2_000, false), (3_000, true)] {
            s.take(AudioPacket { track: Track::Game, qpc_100ns: from * 10_000, pcm: ms(1_000, 0), missing: true });
            assert_eq!(s.sound_missing(), noted);
        }
        for (_, w) in s.sides {
            w.finish();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_game_is_in_play_while_the_next_encoder_starts() {
        let (ocr, _o) = crossbeam_channel::bounded(1);
        let (_a, audio) = crossbeam_channel::bounded(1);
        let (ev, _e) = crossbeam_channel::unbounded();
        let s = Shared::new(config(), ocr, audio, ev);
        let set = |want: bool, recording: bool| {
            s.want_record.store(want, Ordering::Relaxed);
            s.recording.store(recording, Ordering::Relaxed);
            s.in_play()
        };
        assert!(!set(false, false));
        // A file has ended and the next encoder isn't ready: still playing.
        assert!(set(true, false));
        s.test_stage.store(crate::overhead::Stage::Watching as u8, Ordering::Relaxed);
        assert!(set(false, false), "the benchmark only watches");
        s.test_stage.store(0, Ordering::Relaxed);
        assert!(set(true, true));
        // Its last file is still open, then still being written.
        assert!(set(false, true));
        assert!(!s.files_done());
        s.recording.store(false, Ordering::Relaxed);
        let writing = crate::lifecycle::FinishingGuard::new(s.finishing.clone());
        assert!(!s.files_done());
        drop(writing);
        assert!(s.files_done());
    }

    fn begin<T: Send + 'static>(s: &mut Starting<T>, make: impl FnOnce() -> T + Send + 'static) {
        s.begin(MadeFor::new(&config(), 1920, 1080), make);
    }

    /// Asks until the start is done (at most 5 s).
    fn wait_for<T: Send + 'static>(s: &mut Starting<T>) -> Option<T> {
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            if let Some(v) = s.take() {
                return Some(v);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }

    #[test]
    fn the_recording_thread_never_waits_for_an_encoder_to_start() {
        // An encoder that takes as long as it likes to start (46 s was seen).
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        let mut s = Starting::default();
        let t = Instant::now();
        begin(&mut s, move || go_rx.recv_timeout(Duration::from_secs(10)).map(|_| 7).unwrap_or(0));
        assert!(s.take().is_none());
        assert!(!s.idle());
        assert!(t.elapsed() < Duration::from_secs(1), "waited {:?}", t.elapsed());
        go_tx.send(()).unwrap();
        assert_eq!(wait_for(&mut s), Some(7));
    }

    #[test]
    fn one_start_at_a_time_and_a_fresh_one_after_it_is_taken() {
        let made = Arc::new(AtomicUsize::new(0));
        let mut s = Starting::default();
        for _ in 0..3 {
            let m = made.clone();
            begin(&mut s, move || m.fetch_add(1, Ordering::SeqCst));
        }
        assert_eq!(wait_for(&mut s), Some(0));
        assert_eq!(made.load(Ordering::SeqCst), 1);
        assert!(s.idle());
        let m = made.clone();
        begin(&mut s, move || m.fetch_add(1, Ordering::SeqCst));
        assert_eq!(wait_for(&mut s), Some(1));
    }

    #[test]
    fn a_start_no_longer_wanted_is_handed_over_to_be_cleaned_up() {
        // Recording stopped while its encoder was still starting: the encoder
        // (and its empty file) still has to be closed and removed.
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        let (done_tx, done_rx) = std::sync::mpsc::channel::<u32>();
        let mut s = Starting::default();
        begin(&mut s, move || go_rx.recv_timeout(Duration::from_secs(10)).map(|_| 9).unwrap_or(0));
        let t = Instant::now();
        s.discard(move |v| done_tx.send(v).unwrap());
        assert!(t.elapsed() < Duration::from_secs(1), "waited {:?}", t.elapsed());
        // Nothing is left starting: the next one doesn't wait for it.
        assert!(s.idle());
        begin(&mut s, || 1);
        assert_eq!(wait_for(&mut s), Some(1));
        go_tx.send(()).unwrap();
        assert_eq!(done_rx.recv_timeout(Duration::from_secs(5)), Ok(9));
    }

    /// Of smaller copies, two are made at once.
    #[test]
    fn what_closed_the_app_as_it_started_on_the_card_is_not_tried_again() {
        let dir = std::env::temp_dir().join(format!("ft-card-start-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (amd, nvidia) = ("AMD Radeon RX 7800 XT [1002:747e] driver 1, video support", "NVIDIA GeForce RTX 5070 [10de:2f04] driver 1, video support");
        let notes = || gave_up(&dir).len();
        let (a, mut b) = (CardStart::noted(&dir, SMALLER, amd).unwrap(), CardStart::noted(&dir, SMALLER, amd).unwrap());
        assert_eq!(notes(), 1);
        b.over();
        assert_eq!(notes(), 1, "the first is still starting");
        drop(a);
        assert_eq!(notes(), 0, "both started, or said that they can't");
        drop(CardStart::noted(&dir, CLIP, nvidia).unwrap());
        // The app is gone in the middle of it: what the next run finds.
        remember_unplayable(&dir.join(CardStart::file(CLIP)), amd, STARTING);
        assert!(CardStart::noted(&dir, CLIP, amd).is_err());
        assert_eq!(left_over(&dir, CLIP, "AMD Radeon RX 7800 XT [1002:747e] driver 1").as_deref(), Some(amd));
        assert!(left_over(&dir, SMALLER, "AMD").is_none() && left_over(&dir, CLIP, "NVIDIA").is_none());
        {
            let _now = CardStart::noted(&dir, SMALLER, amd).unwrap();
            assert!(left_over(&dir, SMALLER, "AMD").is_none(), "it's starting now");
        }
        assert!(CardStart::noted(&dir, SMALLER, amd).is_ok(), "that one works");
        assert!(CardStart::noted(&dir, CLIP, &amd.replace("driver 1", "driver 2")).is_ok(), "another driver may");
        remember_unplayable(&dir.join(CardStart::file(CLIP)), amd, STARTING);
        assert_eq!(gave_up(&dir), [format!("clips ({amd}, {}, {STARTING})", env!("CARGO_PKG_VERSION"))]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The drive was unplugged: once there is a folder again, Hardware is still
    /// used. An engine that fails in a folder that is there isn't.
    #[test]
    fn a_missing_folder_is_not_the_hardware_engines_fault() {
        let dir = std::env::temp_dir().join(format!("ft-hw-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (ocr, _o) = crossbeam_channel::bounded(1);
        let (_a, audio) = crossbeam_channel::bounded(1);
        let (ev, _e) = crossbeam_channel::unbounded();
        let s = Shared::new(config(), ocr, audio, ev);
        hw_failed(&s, &dir.join("a.mp4"), "no such path");
        assert!(wants_hw(&s, &config()));
        std::fs::create_dir_all(&dir).unwrap();
        hw_failed(&s, &dir.join("a.mp4"), "no such encoder");
        assert!(!wants_hw(&s, &config()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// It was blamed on the card, and Standard, which costs more, recorded until
    /// the app was started again.
    #[test]
    fn a_full_drive_is_not_the_hardware_engines_fault() {
        let (ocr, _o) = crossbeam_channel::bounded(1);
        let (_a, audio) = crossbeam_channel::bounded(1);
        let (ev, events) = crossbeam_channel::unbounded();
        let s = Shared::new(config(), ocr, audio, ev);
        let here = std::env::temp_dir().join("a.mp4");
        // As the encoder's error comes, from a write and from the end of a file.
        let full = anyhow::Error::from(windows::core::Error::from(windows::Win32::Foundation::ERROR_DISK_FULL));
        for why in [format!("failed mid-chunk: {full:#}"), format!("finalising chunk: {:#}", full.context("Finalize"))] {
            hw_failed(&s, &here, &why);
            assert!(wants_hw(&s, &config()) && s.hw_note.lock().is_none() && events.try_recv().is_err(), "{why}");
        }
        // Another error, and nothing free. With room, or where that isn't known, it's the card.
        let other = "failed mid-chunk: 0x887A0005";
        assert!(drive_full(other, Some(0)) && drive_full(other, Some(TO_END_BYTES - 1)));
        assert!(!drive_full(other, Some(TO_END_BYTES)) && !drive_full(other, None));
    }

    /// The file before it is ended in time, and it goes on once there is room.
    #[test]
    fn no_file_is_begun_on_a_full_drive() {
        let p = crate::settings::Quality::Hd30.preset();
        let room = |free| room_for_a_file(free, p.bitrate, 120);
        for free in [0, TO_END_BYTES, 300_000_000] {
            assert!(format!("{:#}", room(free).unwrap_err()).starts_with("the drive is full"), "{free}");
        }
        assert!(room(400_000_000).is_ok());
        // The page says that the drive is full by then, at any quality.
        for q in [crate::settings::Quality::Hd30, crate::settings::Quality::High, crate::settings::Quality::Max] {
            assert!(room_for_a_file(crate::store::DRIVE_FULL_BYTES, q.preset().bitrate, 120).is_ok(), "{q:?}");
        }
    }

    /// Minimized for 48 s, a file stood still for as long (2026-12-27); asleep, for hours.
    #[test]
    fn a_long_pause_ends_the_file_and_a_loading_screen_does_not() {
        const S: i64 = 10_000_000;
        // At most this long without a picture in any real recording.
        for s in [0, 1, 17, 29] {
            assert!(!paused(5 * S, (5 + s) * S), "{s} s");
        }
        for s in [30, 48, 8 * 3_600] {
            assert!(paused(5 * S, (5 + s) * S), "{s} s");
        }
    }

    /// 2026-12-25: AMD's driver 31.0.24002 divides by zero while Hardware
    /// starts, and the app is gone: next time that card gets Standard.
    #[test]
    fn a_card_whose_driver_takes_the_app_with_it_is_left_alone_until_it_was_tried_by_itself() {
        let dir = std::env::temp_dir().join(format!("ft-hw-start-{}", std::process::id()));
        let (ocr, _o) = crossbeam_channel::bounded(1);
        let (_a, audio) = crossbeam_channel::bounded(1);
        let (ev, _events) = crossbeam_channel::unbounded();
        let mut s = Shared::new(config(), ocr, audio, ev);
        s.hw_marker = dir.join("settings").join("marker.txt");
        for (card, noted) in [("AMD Radeon RX 7800 XT [1002:747e] driver 1, video support", true), ("Intel(R) Arc(TM) Graphics [8086:7d55] driver 1, video support", true), ("NVIDIA GeForce RTX 5070 [10de:2f04] driver 1, video support", false)] {
            *s.hw_card.lock() = card.into();
            // What the next run finds if this is as far as it gets.
            assert_eq!(start_noted(&s, || known_unplayable(&s.hw_marker, card)), noted, "{card}");
            assert!(!s.hw_marker.exists(), "it started, or said that it can't");
            // Found not to play meanwhile: that stays.
            start_noted(&s, || remember_unplayable(&s.hw_marker, card, "its picture is solid green"));
            assert!(known_unplayable(&s.hw_marker, card));
            retry_hw(&s);
            // The next run finds the note: not used, until `cardtry` took it away.
            remember_unplayable(&s.hw_marker, card, STARTING);
            hw_as_noted(&s, card);
            assert!(!wants_hw(&s, &config()));
            std::fs::remove_file(&s.hw_marker).unwrap();
            hw_as_noted(&s, card);
            assert!(wants_hw(&s, &config()));
            // Not used for another reason of this run: that stays.
            disable_hw(&s, "no such encoder");
            hw_as_noted(&s, card);
            assert!(!wants_hw(&s, &config()));
            retry_hw(&s);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A file that doesn't play: Standard takes over, the player is told, the
    /// open file is cut, and the card is remembered with its driver.
    #[test]
    fn a_file_that_does_not_play_switches_to_standard() {
        let dir = std::env::temp_dir().join(format!("ft-hw-check-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (ocr, _o) = crossbeam_channel::bounded(1);
        let (_a, audio) = crossbeam_channel::bounded(1);
        let (ev, events) = crossbeam_channel::unbounded();
        let mut s = Shared::new(config(), ocr, audio, ev);
        s.hw_marker = dir.join("settings").join("marker.txt");
        let card = "AMD Radeon RX 7900 XTX [1002:744c] driver 32.0.12033.1030, video support";
        *s.hw_card.lock() = card.into();
        let file = dir.join("a.mp4");
        std::fs::write(&file, b"not a video").unwrap();
        // Too short to judge: nothing happens, the next file is looked at.
        check_hw_file(&s, &file, 1_000, None);
        assert!(!s.hw_disabled.load(Ordering::Relaxed) && !s.hw_checked.load(Ordering::Relaxed));
        assert!(!known_unplayable(&s.hw_marker, card));

        check_hw_file(&s, &file, 120_000, None);
        assert!(!wants_hw(&s, &config()));
        assert!(s.cut_request.load(Ordering::Relaxed));
        assert!(s.hw_note.lock().is_some());
        assert!(matches!(events.try_recv(), Ok(CaptureEvent::Error(m)) if m.contains("doesn't play")));
        assert!(known_unplayable(&s.hw_marker, card));
        // An update of the driver or the app tries Hardware again, and so
        // does choosing it.
        assert!(!known_unplayable(&s.hw_marker, &card.replace("12033", "13000")));
        let note = std::fs::read_to_string(&s.hw_marker).unwrap();
        std::fs::write(&s.hw_marker, note.replace(env!("CARGO_PKG_VERSION"), "0.0.1")).unwrap();
        assert!(!known_unplayable(&s.hw_marker, card));
        retry_hw(&s);
        assert!(wants_hw(&s, &config()) && !known_unplayable(&s.hw_marker, card));
        assert!(s.hw_note.lock().is_none());
        // Nor is it known what Intel's do.
        *s.hw_card.lock() = "Intel(R) Arc(TM) Graphics [8086:7d55] driver 32.0.101.6078, video support".into();
        s.round_on.store(true, Ordering::Relaxed);
        check_hw_file(&s, &file, 120_000, None);
        assert!(!wants_hw(&s, &config()));
        retry_hw(&s);
        // NVIDIA's isn't looked at while a round is played.
        *s.hw_card.lock() = "NVIDIA GeForce RTX 5070 [10de:2f04] driver 32.0.15.9000, video support".into();
        s.round_on.store(true, Ordering::Relaxed);
        check_hw_file(&s, &file, 120_000, None);
        assert!(wants_hw(&s, &config()) && !s.hw_checked.load(Ordering::Relaxed));
        s.round_on.store(false, Ordering::Relaxed);
        check_hw_file(&s, &file, 120_000, None);
        assert!(!wants_hw(&s, &config()));
        retry_hw(&s);
        // Once a file of this run was judged, no other is decoded.
        s.hw_checked.store(true, Ordering::Relaxed);
        check_hw_file(&s, &file, 120_000, None);
        assert!(wants_hw(&s, &config()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Without video support AMD cards record black or green.
    #[test]
    fn the_capture_device_can_encode_video() {
        let (device, _) = windows_capture::d3d11::create_d3d_device().expect("a D3D11 device");
        assert!(video_support(&device), "{}", adapter_key(&device));
        assert_eq!(driver_version(0x0020_0000_2F01_0406), "32.0.12033.1030");
        // The card of a device is one of the PC's.
        assert!(cards().iter().any(|c| adapter_key(&device).starts_with(c.as_str())), "{:?}", cards());
    }

    #[test]
    fn output_size_keeps_aspect() {
        assert_eq!(out_size(1920, 1080, 720), (1280, 720));
        assert_eq!(out_size(2560, 1080, 720), (1706, 720));
        assert_eq!(out_size(1280, 720, 1080), (1280, 720));
        assert_eq!([(3440, 1440), (2560, 1080), (5120, 1440), (2560, 1600)].map(|(w, h)| out_size(w, h, 1080)), [(2580, 1080), (2560, 1080), (3840, 1080), (1728, 1080)]);
    }

    /// An ultrawide recording has the bits its size takes: shrink, which goes by
    /// the pixels, has something to make smaller for every choice that says so.
    #[test]
    fn a_wider_picture_gets_more_bits() {
        let p = crate::settings::Quality::Hd30.preset();
        let of = |w, h| bits(&p, out_size(w, h, p.height));
        assert_eq!([(1920, 1080), (2560, 1440), (3840, 2160), (2560, 1600), (1280, 720)].map(|(w, h)| of(w, h)), [16_000_000; 5]);
        assert_eq!((of(3440, 1440), of(2560, 1080), of(5120, 1440)), (21_500_000, 21_333_333, 32_000_000));
    }
}

/// The writer of the sharp kill-feed / pop-up pictures: JPEG, on its own
/// lowest-priority thread, so the capture callback only copies two boxes.
fn spawn_feed_writer() -> Sender<FeedPicture> {
    let (tx, rx) = crossbeam_channel::bounded::<FeedPicture>(4);
    let _ = std::thread::Builder::new().name("feed-pictures".into()).spawn(move || {
        use windows_capture::encoder::{ImageEncoder, ImageEncoderPixelFormat, ImageFormat};
        unsafe {
            use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
        }
        let Ok(enc) = ImageEncoder::new(ImageFormat::Jpeg, ImageEncoderPixelFormat::Bgra8) else { return };
        while let Ok(FeedPicture { path, bgra, cut, of, size }) = rx.recv() {
            let px = if cut == of { bgra } else { crate::layout::straight(&bgra, cut, of, size) };
            let (w, h) = (of.2 - of.0, of.3 - of.1);
            let done = path.parent().map(std::fs::create_dir_all).transpose().map_err(anyhow::Error::from).and_then(|_| Ok(std::fs::write(&path, enc.encode(&px, w, h)?)?));
            if let Err(e) = done {
                log::warn!("feed picture {}: {e:#}", path.display());
            }
        }
    });
    tx
}
