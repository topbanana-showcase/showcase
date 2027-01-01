//! Sound capture through Windows' own audio engine (WASAPI). The sources:
//!
//! - **Game** / **Other**: *process loopback*. Windows' audio engine hands us
//!   the sound of one process tree: the game's, and each open voice app's
//!   (`voice`), which together are Other. They are named only by their process
//!   ID (a number from the process list); no handle to the game is ever opened,
//!   and nothing touches its memory or its audio. See `activate_process_loopback`.
//! - **Mic**: the chosen (or default) input device.
//! - Only if the player wants all he hears, or Windows can't do the above:
//!   **Mix**, loopback of the default output device (everything the PC plays),
//!   and Other is everything except the game.
//!
//! Loopback delivers nothing while nothing is playing, so each thread pads
//! its stream with silence to keep it continuous and in step with the QPC
//! clock. A thread reinitialises if its default device changes.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use crossbeam_channel::Sender;
use windows::Win32::Foundation::{CloseHandle, HANDLE, PROPERTYKEY};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
    AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0, AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
    AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS, ActivateAudioInterfaceAsync, DEVICE_STATE_ACTIVE, IActivateAudioInterfaceAsyncOperation,
    IActivateAudioInterfaceCompletionHandler, IActivateAudioInterfaceCompletionHandler_Impl, IAudioCaptureClient, IAudioClient,
    IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
    PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE, VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, WAVE_FORMAT_PCM, WAVEFORMATEX,
    eCapture, eConsole, eRender,
};
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantToStringAlloc};
use windows::Win32::System::Com::{BLOB, CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, STGM_READ};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::System::Variant::VT_BLOB;
use windows::core::{HRESULT, HSTRING, Interface, implement};

use crate::clock;
use crate::encoder::{AUDIO_BLOCK, AUDIO_CHANNELS, AUDIO_RATE};
use crate::tracks::{Blend, SLEPT, Track};

/// Continuous PCM (s16 stereo 48k) of one track starting at `qpc_100ns`.
#[derive(Clone)]
pub struct AudioPacket {
    /// Silence because Windows didn't give this sound, not because nothing played.
    pub missing: bool,
    pub track: Track,
    pub qpc_100ns: i64,
    pub pcm: Vec<u8>,
}

impl AudioPacket {
    pub fn frames(&self) -> i64 {
        self.pcm.len() as i64 / AUDIO_BLOCK as i64
    }
    pub fn duration_100ns(&self) -> i64 {
        self.frames() * 10_000_000 / AUDIO_RATE as i64
    }
}

/// Where a capture thread gets its sound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// Default output device loopback (the whole PC).
    Output,
    /// Process loopback of this process ID and its children.
    Game(u32),
    /// Process loopback of everything except this process ID and its children.
    NotGame(u32),
    /// Process loopback of a voice app: this process ID and its children.
    Voice(u32),
    /// An input device by its Windows ID, or the default one.
    Mic(Option<String>),
}

impl Source {
    pub fn track(&self) -> Track {
        match self {
            Source::Output => Track::Mix,
            Source::Game(_) => Track::Game,
            Source::NotGame(_) | Source::Voice(_) => Track::Other,
            Source::Mic(_) => Track::Mic,
        }
    }
}

/// What is recorded.
#[derive(Clone, PartialEq, Eq)]
pub struct Wanted {
    /// Separate tracks; else only the whole PC as one.
    pub split: bool,
    /// Comms is only voice chat, and nothing takes in the whole PC (with `split`).
    pub voice_only: bool,
    /// No voice chat either (`AudioRun::start`).
    pub game_only: bool,
    /// As in `Source::Mic`; None: not recorded.
    pub mic: Option<Option<String>>,
}

/// For the log, which goes into the feedback file: never which mic it is.
impl std::fmt::Debug for Wanted {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let mic = match &self.mic {
            None => "off",
            Some(None) => "Windows' own",
            Some(Some(_)) => "picked",
        };
        write!(f, "separate tracks: {}, only voice chat: {}, only the game: {}, mic: {mic}", self.split, self.voice_only, self.game_only)
    }
}

/// The sources to run for one capture, but for the voice apps (`spawn_voice`).
pub fn sources(w: &Wanted, game_pid: u32) -> Vec<Source> {
    match w {
        Wanted { split: false, .. } => vec![Source::Output],
        Wanted { voice_only: true, .. } => vec![Source::Game(game_pid)],
        _ => vec![Source::Output, Source::Game(game_pid), Source::NotGame(game_pid)],
    }
    .into_iter()
    .chain(w.mic.clone().filter(|_| w.split).map(Source::Mic))
    .collect()
}

/// The processes to listen to for voice chat, kept up to date by the engine.
pub type Voices = Arc<parking_lot::Mutex<Vec<u32>>>;

/// Comms: the voice apps in `who` as one sound, in step also while none is open.
/// Each has a thread of its own, so one that Windows is slow with holds up nothing.
pub fn spawn_voice(tx: Sender<AudioPacket>, stop: Arc<AtomicBool>, who: Voices) -> std::thread::JoinHandle<()> {
    struct App {
        pid: u32,
        rx: crossbeam_channel::Receiver<AudioPacket>,
        stop: Arc<AtomicBool>,
    }
    impl Drop for App {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
        }
    }
    std::thread::Builder::new()
        .name("audio-comms".into())
        .spawn(move || {
            let mut blend = Blend::new(clock::qpc_100ns());
            let mut apps: Vec<App> = Vec::new();
            while !stop.load(Ordering::Relaxed) {
                let who = who.lock().clone();
                apps.retain(|a| {
                    let stays = who.contains(&a.pid);
                    if !stays {
                        blend.leave(a.pid);
                    }
                    stays
                });
                for pid in who {
                    if !apps.iter().any(|a| a.pid == pid) {
                        let (tx, rx) = crossbeam_channel::bounded(1_000);
                        let stop = Arc::new(AtomicBool::new(false));
                        spawn_source(tx, stop.clone(), Source::Voice(pid), Default::default());
                        apps.push(App { pid, rx, stop });
                    }
                }
                for a in &apps {
                    a.rx.try_iter().for_each(|p| blend.place(a.pid, p.qpc_100ns, p.pcm));
                }
                while let Some((qpc_100ns, pcm)) = blend.take(clock::qpc_100ns()) {
                    let _ = tx.try_send(AudioPacket { track: Track::Other, qpc_100ns, pcm, missing: false });
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        })
        .expect("spawn audio thread")
}

/// Today's behaviour: the whole PC only.
pub fn spawn(tx: Sender<AudioPacket>, stop: Arc<AtomicBool>) -> std::thread::JoinHandle<()> {
    spawn_source(tx, stop, Source::Output, Default::default())
}

/// `loudest` is raised to a mic's loudest sample (see `heard`).
pub fn spawn_source(tx: Sender<AudioPacket>, stop: Arc<AtomicBool>, source: Source, loudest: Arc<AtomicU32>) -> std::thread::JoinHandle<()> {
    std::thread::Builder::new()
        .name(format!("audio-{}", source.track().key()))
        .spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            let track = source.track();
            let mut cursor: Option<i64> = None;
            let mut warned = false;
            while !stop.load(Ordering::Relaxed) {
                if let Err(e) = run(&tx, &stop, &mut cursor, &source, &loudest) {
                    if !warned {
                        log::warn!("audio {}: {e:#}; retrying", track.key());
                        warned = true;
                    }
                }
                // While the source is unavailable keep emitting silence.
                let until = std::time::Instant::now() + Duration::from_millis(1000);
                while std::time::Instant::now() < until && !stop.load(Ordering::Relaxed) {
                    pad_silence_to(&tx, track, &mut cursor, clock::qpc_100ns() - behind(track), true);
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        })
        .expect("spawn audio thread")
}

fn samples_for(d100ns: i64) -> i64 {
    d100ns * AUDIO_RATE as i64 / 10_000_000
}

/// How far a source's silence stays behind the clock (100 ns): filled in up to
/// there, real sound that comes later finds its place taken and is dropped. A
/// mic's can come in pieces and a few tenths late (wireless ones); a voice app's a
/// bit, with `Blend` waiting 0.3 s for it. More than 0.5 s and the files go on
/// without it (`Lineup::catch_up`). A file that ends waits for it (`Capture::ending`).
fn behind(track: Track) -> i64 {
    match track {
        Track::Mic => 4_000_000,
        Track::Other => 2_000_000,
        _ => 300_000,
    }
}

fn pad_silence_to(tx: &Sender<AudioPacket>, track: Track, cursor: &mut Option<i64>, target: i64, missing: bool) {
    let Some(c) = cursor.filter(|c| target - c <= SLEPT) else {
        *cursor = Some(target);
        return;
    };
    let n = samples_for(target - c);
    if n >= (AUDIO_RATE as i64 / 100) {
        let n = n.min(AUDIO_RATE as i64 * 2);
        let pkt = AudioPacket { track, qpc_100ns: c, pcm: vec![0u8; (n * AUDIO_BLOCK as i64) as usize], missing };
        *cursor = Some(c + pkt.duration_100ns());
        let _ = tx.try_send(pkt);
    }
}

const MIC_STOPPED: Duration = Duration::from_secs(5);

fn pcm_format() -> WAVEFORMATEX {
    WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: AUDIO_CHANNELS as u16,
        nSamplesPerSec: AUDIO_RATE,
        nAvgBytesPerSec: AUDIO_RATE * AUDIO_BLOCK,
        nBlockAlign: AUDIO_BLOCK as u16,
        wBitsPerSample: 16,
        cbSize: 0,
    }
}

/// Calls back when Windows has made the process-loopback client.
#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Activated(std::sync::Mutex<Option<std::sync::mpsc::Sender<()>>>);

impl IActivateAudioInterfaceCompletionHandler_Impl for Activated_Impl {
    fn ActivateCompleted(&self, _op: windows::core::Ref<IActivateAudioInterfaceAsyncOperation>) -> windows::core::Result<()> {
        if let Some(tx) = self.0.lock().ok().and_then(|mut g| g.take()) {
            let _ = tx.send(());
        }
        Ok(())
    }
}

/// An audio client for the sound of process `pid` and its children
/// (`include`), or of everything else. Microsoft's process-loopback API: the
/// target is given as a process ID number inside the activation parameters
/// (`AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS::TargetProcessId`). Windows' audio
/// engine does the work; this app never opens the game's process.
unsafe fn activate_process_loopback(pid: u32, include: bool) -> Result<IAudioClient> {
    unsafe {
        let params = AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                    TargetProcessId: pid,
                    ProcessLoopbackMode: if include {
                        PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE
                    } else {
                        PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE
                    },
                },
            },
        };
        let mut pv = PROPVARIANT::default();
        {
            let inner = &mut *pv.Anonymous.Anonymous;
            inner.vt = VT_BLOB;
            inner.Anonymous.blob = BLOB {
                cbSize: std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                pBlobData: &params as *const _ as *mut u8,
            };
        }
        // `pv` points at `params` on this stack: it must never be cleared
        // (PROPVARIANT clears itself on drop, which would free our stack).
        let pv = std::mem::ManuallyDrop::new(pv);
        let (tx, rx) = std::sync::mpsc::channel();
        let handler: IActivateAudioInterfaceCompletionHandler = Activated(std::sync::Mutex::new(Some(tx))).into();
        let op = ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, &IAudioClient::IID, Some(&*pv), &handler)
            .context("process loopback (needs Windows 10 build 20348 or later)")?;
        rx.recv_timeout(Duration::from_secs(5)).map_err(|_| anyhow!("process loopback activation timed out"))?;
        let mut hr = HRESULT(0);
        let mut unk = None;
        op.GetActivateResult(&mut hr, &mut unk)?;
        hr.ok().context("process loopback activation")?;
        Ok(unk.ok_or_else(|| anyhow!("no audio client"))?.cast()?)
    }
}

/// Whether this Windows gives the sound of one program by itself. Where it can't
/// (an older Windows 10) there are no separate tracks: their files would be
/// silent, and those are what the replay and clips play.
///
/// It is asked on a thread of its own, and nothing ever waits for the answer:
/// until there is one it's a yes, as on nearly every PC. Only a yes is kept. A no
/// can be a bad moment (Windows still starting, its sound restarting), so it is
/// asked again with the next game, often at first and then every `AGAIN`, and the
/// engine follows.
///
/// With "music isn't recorded" picked a bad moment must not bring the whole PC in:
/// a PC that gave the sound once, ever, goes on with separate tracks. They are
/// silent until Windows gives it again (`spawn_source` asks every second itself).
/// One that never did is taken for one that can't once it was refused for `SURE`.
pub struct Separate {
    ask: Box<dyn Fn() -> Result<()> + Send + Sync>,
    /// Between the two tries of one asking.
    pause: Duration,
    /// There if this PC gave it once.
    once: Option<std::path::PathBuf>,
    said: std::sync::Mutex<Said>,
}

#[derive(Default)]
struct Said {
    yes: Option<bool>,
    asking: bool,
    at: Option<std::time::Instant>,
    /// It has been a no since then.
    no_since: Option<std::time::Instant>,
    /// It was a yes once, also in an earlier run of the app.
    once: bool,
}

impl Said {
    fn sure(&self) -> bool {
        self.no_since.is_some_and(|t| t.elapsed() >= SURE)
    }
}

const AGAIN: Duration = Duration::from_secs(60);
const AT_FIRST: Duration = Duration::from_secs(3);
const SURE: Duration = Duration::from_secs(30);

impl Separate {
    /// This Windows: one for the whole app.
    pub fn here() -> &'static Self {
        static HERE: std::sync::LazyLock<Separate> = std::sync::LazyLock::new(|| {
            let own = || unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                activate_process_loopback(std::process::id(), true).map(|_| ())
            };
            // A test leaves nothing with the app's own files.
            let once = (!cfg!(test)).then(|| crate::settings::config_dir().join("separate_sound.txt"));
            Separate::new(own, Duration::from_secs(1), once)
        });
        &HERE
    }

    pub fn new(ask: impl Fn() -> Result<()> + Send + Sync + 'static, pause: Duration, once: Option<std::path::PathBuf>) -> Self {
        let said = Said { once: once.as_ref().is_some_and(|p| p.exists()), ..Default::default() };
        Self { ask: Box::new(ask), pause, once, said: said.into() }
    }

    fn said(&self) -> std::sync::MutexGuard<'_, Said> {
        self.said.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The last answer; None: not known yet.
    pub fn answer(&self) -> Option<bool> {
        self.said().yes
    }

    /// Whether to record separate tracks. `voice_only`: music isn't to be recorded.
    pub fn can(&self, voice_only: bool) -> bool {
        let said = self.said();
        said.yes != Some(false) || voice_only && (said.once || !said.sure())
    }

    /// What the player is told: this Windows gives only the whole.
    pub fn whole(&self, voice_only: bool) -> bool {
        let said = self.said();
        said.yes == Some(false) && !(voice_only && said.once)
    }

    /// As if it had been a no for that long.
    #[cfg(test)]
    pub fn refused_for(&self, long: Duration) {
        self.said().no_since = std::time::Instant::now().checked_sub(long);
    }

    /// Asks unless it's known that it can, or was asked just now. `game`: one
    /// has started, so also if it was. Never waits.
    pub fn ask(&'static self, game: bool) {
        let mut said = self.said();
        if said.yes == Some(true) || said.asking || (!game && said.at.is_some_and(|t| t.elapsed() < if said.sure() { AGAIN } else { AT_FIRST })) {
            return;
        }
        said.asking = true;
        drop(said);
        let asking = std::thread::Builder::new().name("separate-sound".into()).spawn(|| {
            // Refused twice, or it crashed: no.
            let once = || std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (self.ask)())).unwrap_or_else(|_| Err(anyhow!("the check crashed")));
            let got = once().or_else(|_| {
                std::thread::sleep(self.pause);
                once()
            });
            let mut said = self.said();
            match &got {
                Err(e) if said.yes.is_none() => log::warn!("no separate sound tracks: {e:#}"),
                Ok(()) if said.yes == Some(false) => log::info!("separate sound tracks after all"),
                _ => {}
            }
            let (yes, now) = (got.is_ok(), std::time::Instant::now());
            let first = yes && !said.once;
            *said = Said { yes: Some(yes), asking: false, at: Some(now), no_since: (!yes).then(|| said.no_since.unwrap_or(now)), once: said.once || yes };
            drop(said);
            if let (true, Some(p)) = (first, &self.once)
                && let Err(e) = std::fs::create_dir_all(p.parent().unwrap_or(p)).and_then(|_| std::fs::write(p, "Windows gave the sound of one program by itself on this PC.\n"))
            {
                log::warn!("{}: {e}", p.display());
            }
        });
        if asking.is_err() {
            self.said().asking = false;
        }
    }
}

struct Opened {
    client: IAudioClient,
    /// Default device ID to watch (reopen when Windows' default changes).
    watch: Option<(windows::Win32::Media::Audio::EDataFlow, String)>,
    event: Option<HANDLE>,
}

unsafe fn open(source: &Source, en: &IMMDeviceEnumerator) -> Result<Opened> {
    unsafe {
        let fmt = pcm_format();
        match source {
            Source::Output => {
                let dev = en.GetDefaultAudioEndpoint(eRender, eConsole)?;
                let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
                client.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                    2_000_000, // 200 ms
                    0,
                    &fmt,
                    None,
                )?;
                Ok(Opened { client, watch: Some((eRender, id_of(&dev)?)), event: None })
            }
            Source::Mic(id) => {
                let dev: IMMDevice = match id {
                    Some(id) => en.GetDevice(&HSTRING::from(id.as_str())).context("the chosen mic isn't there")?,
                    None => en.GetDefaultAudioEndpoint(eCapture, eConsole).context("no default mic")?,
                };
                let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
                client.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                    2_000_000,
                    0,
                    &fmt,
                    None,
                )?;
                let watch = if id.is_none() { Some((eCapture, id_of(&dev)?)) } else { None };
                Ok(Opened { client, watch, event: None })
            }
            Source::Game(pid) | Source::NotGame(pid) | Source::Voice(pid) => {
                let client = activate_process_loopback(*pid, !matches!(source, Source::NotGame(_)))?;
                // As Microsoft's ApplicationLoopback sample: event driven.
                client.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
                    2_000_000,
                    0,
                    &fmt,
                    None,
                )?;
                let ev = CreateEventW(None, false, false, None)?;
                if let Err(e) = client.SetEventHandle(ev) {
                    let _ = CloseHandle(ev);
                    return Err(e.into());
                }
                Ok(Opened { client, watch: None, event: Some(ev) })
            }
        }
    }
}

fn run(tx: &Sender<AudioPacket>, stop: &AtomicBool, cursor: &mut Option<i64>, source: &Source, loudest: &AtomicU32) -> Result<()> {
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let o = open(source, &en)?;
        let r = pump(tx, stop, cursor, source.track(), &en, &o, loudest);
        let _ = o.client.Stop();
        if let Some(ev) = o.event {
            let _ = CloseHandle(ev);
        }
        r
    }
}

unsafe fn pump(tx: &Sender<AudioPacket>, stop: &AtomicBool, cursor: &mut Option<i64>, track: Track, en: &IMMDeviceEnumerator, o: &Opened, loudest: &AtomicU32) -> Result<()> {
    unsafe {
        let cap: IAudioCaptureClient = o.client.GetService()?;
        o.client.Start()?;
        let mut last_device_check = std::time::Instant::now();
        let mut last_sound: Option<std::time::Instant> = None;

        while !stop.load(Ordering::Relaxed) {
            match o.event {
                Some(ev) => {
                    let _ = WaitForSingleObject(ev, 20);
                }
                None => std::thread::sleep(Duration::from_millis(10)),
            }
            let mut got_any = false;
            loop {
                let n = cap.GetNextPacketSize()?;
                if n == 0 {
                    break;
                }
                let mut data: *mut u8 = std::ptr::null_mut();
                let mut frames = 0u32;
                let mut flags = 0u32;
                let mut qpc = 0u64;
                cap.GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut qpc))?;
                let bytes = frames as usize * AUDIO_BLOCK as usize;
                let pcm = if flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data.is_null() {
                    vec![0u8; bytes]
                } else {
                    std::slice::from_raw_parts(data, bytes).to_vec()
                };
                cap.ReleaseBuffer(frames)?;
                got_any = true;
                if track == Track::Mic {
                    loudest.fetch_max(loudest_sample(&pcm), Ordering::Relaxed);
                }
                let dur = frames as i64 * 10_000_000 / AUDIO_RATE as i64;
                push(tx, track, cursor, packet_time(qpc as i64, clock::qpc_100ns(), dur), pcm);
            }
            if got_any {
                last_sound = Some(std::time::Instant::now());
            } else {
                // Nothing playing: keep the stream continuous, lagging real time a
                // little so late real packets are rarely trimmed.
                pad_silence_to(tx, track, cursor, clock::qpc_100ns() - behind(track), false);
            }
            // A mic that is there hands over silence too. Opened again it has to give
            // some first, so one that is gone for good isn't tried on and on.
            if track == Track::Mic && last_sound.is_some_and(|t| t.elapsed() > MIC_STOPPED) {
                log::warn!("audio mic: nothing came for {} s; opening it again", MIC_STOPPED.as_secs());
                return Err(anyhow!("the mic stopped"));
            }
            if let Some((flow, id)) = &o.watch
                && last_device_check.elapsed() > Duration::from_secs(3)
            {
                last_device_check = std::time::Instant::now();
                let cur = id_of(&en.GetDefaultAudioEndpoint(*flow, eConsole)?)?;
                if &cur != id {
                    return Err(anyhow!("default device changed"));
                }
            }
        }
        Ok(())
    }
}

/// A packet's start time: Windows' own stamp, unless it's missing or far
/// from now (then: now minus the packet's length).
pub fn packet_time(stamp: i64, now: i64, dur: i64) -> i64 {
    if stamp <= 0 || (stamp - now).abs() > 50_000_000 { now - dur } else { stamp }
}

/// Emit a real packet, trimming overlap or padding a gap against the cursor.
fn push(tx: &Sender<AudioPacket>, track: Track, cursor: &mut Option<i64>, qpc: i64, mut pcm: Vec<u8>) {
    let c = cursor.unwrap_or(qpc);
    let gap = qpc - c;
    if gap > 150_000 {
        pad_silence_to(tx, track, cursor, qpc, false);
    } else if gap < 0 {
        let drop_frames = samples_for(-gap) as usize;
        let drop_bytes = (drop_frames * AUDIO_BLOCK as usize).min(pcm.len());
        pcm.drain(..drop_bytes);
    }
    if pcm.is_empty() {
        return;
    }
    let start = cursor.unwrap_or(qpc);
    let pkt = AudioPacket { track, qpc_100ns: start, pcm, missing: false };
    *cursor = Some(start + pkt.duration_100ns());
    let _ = tx.try_send(pkt);
}

/// The loudest sample of some s16 sound, 0 to 32768.
fn loudest_sample(pcm: &[u8]) -> u32 {
    pcm.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs()).max().unwrap_or(0) as u32
}

/// Whether a mic with this loudest sample gives anything: over -60 dB, the
/// limit of the bar beside the mic picker too (ui/mic.js).
pub fn heard(loudest: u32) -> bool {
    loudest > 32
}

/// That sample in dB, to a tenth. None: there was only silence.
pub fn in_db(loudest: u32) -> Option<f32> {
    (loudest > 0).then(|| ((loudest as f32 / 32768.0).log10() * 200.0).round() / 10.0)
}

/// Listens to a mic to show how loud it is, until dropped. Keeps no sound.
pub struct MicMeter(Arc<AtomicBool>);

impl MicMeter {
    /// `mic` as in `Source::Mic`; `level` gets the loudest sample (0 to 1) ten
    /// times a second.
    pub fn start(mic: Option<String>, level: impl Fn(f32) + Send + 'static) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = crossbeam_channel::bounded::<AudioPacket>(500);
        let loudest = Arc::new(AtomicU32::new(0));
        spawn_source(tx, stop.clone(), Source::Mic(mic), loudest.clone());
        let s = stop.clone();
        std::thread::spawn(move || {
            while !s.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(100));
                rx.try_iter().for_each(drop);
                level(loudest.swap(0, Ordering::Relaxed) as f32 / 32768.0);
            }
        });
        Self(stop)
    }
}

impl Drop for MicMeter {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct MicDevice {
    pub id: String,
    pub name: String,
}

/// A device's name for Windows. It hands out a copy, that is ours to free: every
/// look at the default device, every 3 seconds, left one behind.
fn id_of(dev: &IMMDevice) -> Result<String> {
    unsafe {
        let id = dev.GetId()?;
        let name = id.to_string().unwrap_or_default();
        CoTaskMemFree(Some(id.0 as _));
        Ok(name)
    }
}

/// PKEY_Device_FriendlyName.
const FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };

/// The input devices Windows lists as working, for the mic picker.
pub fn list_mics() -> Result<Vec<MicDevice>> {
    // On its own thread so COM is set up the way this needs.
    std::thread::spawn(|| unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let col = en.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
        let mut out = Vec::new();
        for i in 0..col.GetCount()? {
            let Ok(dev) = col.Item(i) else { continue };
            let Ok(id_s) = id_of(&dev) else { continue };
            let mut name = String::new();
            if let Ok(store) = dev.OpenPropertyStore(STGM_READ)
                && let Ok(v) = store.GetValue(&FRIENDLY_NAME)
            {
                if let Ok(p) = PropVariantToStringAlloc(&v) {
                    name = p.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(p.0 as _));
                }
            }
            if name.is_empty() {
                name = format!("Input device {}", i + 1);
            }
            out.push(MicDevice { id: id_s, name });
        }
        Ok(out)
    })
    .join()
    .map_err(|_| anyhow!("listing mics panicked"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    /// It made up for hours of sleep two seconds at a time: for minutes the real
    /// sound had the wrong time, and none was recorded.
    #[test]
    fn the_sound_goes_on_from_now_after_the_pc_slept() {
        const S: i64 = 10_000_000;
        let (tx, rx) = crossbeam_channel::bounded(8_000);
        let real = || vec![1u8; (AUDIO_RATE * AUDIO_BLOCK) as usize / 100];
        let mut cursor = None;
        push(&tx, Track::Game, &mut cursor, S, real());
        let morning = 8 * 3600 * S;
        push(&tx, Track::Game, &mut cursor, morning, real());
        pad_silence_to(&tx, Track::Game, &mut cursor, morning + S, false);
        let all: Vec<_> = rx.try_iter().collect();
        assert_eq!(all.iter().map(|p| p.qpc_100ns).collect::<Vec<_>>(), [S, morning, morning + S / 100]);
        assert!(all[1].pcm == real());
        // Between two sounds of a game nothing is left out.
        push(&tx, Track::Game, &mut cursor, morning + 3 * S, real());
        assert_eq!(rx.try_iter().map(|p| p.frames()).sum::<i64>(), 2 * AUDIO_RATE as i64 + AUDIO_RATE as i64 / 100);
    }

    const MS: i64 = 10_000;

    /// `secs` of a source that hands its sound over in packets of 10 ms, `burst` ms
    /// at once and `late` ms after the last of it, looked at as `pump` does with
    /// silence filled in `back` behind the clock. When the track begins and what is
    /// in it, and the furthest it was behind.
    fn heard_late(track: Track, burst: i64, late: i64, secs: i64, back: i64) -> (i64, Vec<i16>, i64) {
        let (tx, rx) = crossbeam_channel::unbounded();
        let (begin, mut cursor, mut sent, mut worst) = (1_000_000 * MS, None, 0i64, 0);
        for now in (begin..begin + secs * 1_000 * MS).step_by(10 * MS as usize) {
            let mut any = false;
            while burst > 0 && begin + (sent + burst + late) * MS <= now {
                for _ in 0..burst / 10 {
                    let pcm = (0..960).flat_map(|_| ((sent / 10 % 1_000 + 1) as i16).to_le_bytes()).collect();
                    push(&tx, track, &mut cursor, packet_time(begin + sent * MS, now, 10 * MS), pcm);
                    sent += 10;
                }
                any = true;
            }
            if !any {
                pad_silence_to(&tx, track, &mut cursor, now - back, false);
            }
            worst = worst.max(now - cursor.unwrap());
        }
        let all: Vec<AudioPacket> = rx.try_iter().collect();
        assert!(all.windows(2).all(|w| w[0].qpc_100ns + w[0].duration_100ns() == w[1].qpc_100ns), "one after the other");
        (all[0].qpc_100ns - begin, all.iter().flat_map(|p| p.pcm.chunks_exact(4).map(|b| i16::from_le_bytes([b[0], b[1]]))).collect(), worst)
    }

    /// Asked for on 2026-12-27: a friend's mic moved the bar in the settings, and his
    /// games had no voice. Windows hands some mics' sound over in pieces, a bit late
    /// (wireless ones): silence was filled in over it by then, and it was dropped.
    #[test]
    fn a_mic_that_comes_late_and_in_pieces_is_kept_and_at_its_time() {
        for burst in [20, 100] {
            for late in [30, 60, 100, 200] {
                let (from, all, _) = heard_late(Track::Mic, burst, late, 20, behind(Track::Mic));
                let lost = all.iter().filter(|x| **x == 0).count() as i64 - (-from).max(0) * AUDIO_RATE as i64 / 10_000_000;
                assert!(lost <= 48, "{burst} ms at once, {late} ms late: {} of {} ms lost", lost / 48, all.len() / 48);
                // Each piece stands where it was said.
                for (i, x) in all.iter().enumerate().filter(|x| *x.1 != 0) {
                    let at = from / MS + i as i64 / 48;
                    assert_eq!(at / 10 % 1_000 + 1, *x as i64, "{burst} ms at once, {late} ms late, at {at} ms");
                }
            }
        }
    }

    /// Voice apps come through the same place, and wait less.
    #[test]
    fn a_voice_app_that_comes_a_bit_late_is_kept() {
        for (burst, late) in [(10, 30), (20, 60), (20, 100)] {
            let (from, all, _) = heard_late(Track::Other, burst, late, 20, behind(Track::Other));
            let lost = all.iter().filter(|x| **x == 0).count() as i64 / 48 - (-from).max(0) / MS;
            assert!(lost <= 1, "{burst} ms at once, {late} ms late: {lost} ms lost");
        }
    }

    /// One that is in time gives the same as before, and with none there it is
    /// silence, never far behind: no file waits for a mic (`Lineup::catch_up`).
    #[test]
    fn a_mic_in_time_is_the_same_as_before_and_one_that_is_gone_is_silence() {
        for burst in [10, 20] {
            let (from, all, _) = heard_late(Track::Mic, burst, 0, 20, behind(Track::Mic));
            let (was_from, was, _) = heard_late(Track::Mic, burst, 0, 20, 300_000);
            // It may begin with a little more or less silence.
            let sound = |from: i64, all: &[i16]| { let i = all.iter().position(|x| *x != 0).unwrap(); (from / MS + i as i64 / 48, all[i..].to_vec()) };
            assert!(sound(from, &all) == sound(was_from, &was) && sound(from, &all).0 == 0);
        }
        for track in [Track::Mic, Track::Other, Track::Game, Track::Mix] {
            let (_, all, worst) = heard_late(track, 0, 0, 20, behind(track));
            assert!(all.len() > 19 * 48_000 && all.iter().all(|x| *x == 0));
            assert!(worst <= behind(track) + 20 * MS && worst < 4_500_000, "{track:?} {} ms behind", worst / MS);
        }
    }

    #[test]
    fn only_what_is_wanted_is_opened() {
        let of = |split, voice_only, mic| sources(&Wanted { split, voice_only, game_only: false, mic }, 7);
        // Music has no way in: neither the whole PC nor "all but the game" is opened.
        assert_eq!(of(true, true, None), vec![Source::Game(7)]);
        assert_eq!(of(true, true, Some(Some("mic-id".into()))), vec![Source::Game(7), Source::Mic(Some("mic-id".into()))]);
        assert_eq!(Source::Voice(9).track(), Track::Other);
        assert_eq!(format!("{:?}", Wanted { split: true, voice_only: true, game_only: false, mic: Some(Some("mic-id".into())) }), "separate tracks: true, only voice chat: true, only the game: false, mic: picked");
        // Everything he hears, and a Windows that can't separate it.
        assert_eq!(of(true, false, None), vec![Source::Output, Source::Game(7), Source::NotGame(7)]);
        for voice_only in [true, false] {
            assert_eq!(of(false, voice_only, Some(None)), vec![Source::Output]);
        }
        let tracks: Vec<_> = of(true, false, Some(None)).iter().map(|s| s.track()).collect();
        assert_eq!(tracks, vec![Track::Mix, Track::Game, Track::Other, Track::Mic]);
    }

    /// Refused twice it's a no, but only a yes is kept; and nobody waits.
    #[test]
    fn only_a_yes_about_separate_sound_is_kept_and_nobody_waits_for_it() {
        use std::sync::atomic::AtomicUsize;
        let (n, refused) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(3)));
        let (count, times) = (n.clone(), refused.clone());
        let s: &'static Separate = Box::leak(Box::new(Separate::new(
            move || {
                std::thread::sleep(Duration::from_millis(250));
                if count.fetch_add(1, Ordering::Relaxed) < times.load(Ordering::Relaxed) { Err(anyhow!("busy")) } else { Ok(()) }
            },
            Duration::ZERO,
            None,
        )));
        let ask = |game: bool| {
            let t = std::time::Instant::now();
            s.ask(game);
            let _ = s.can(true);
            assert!(t.elapsed() < Duration::from_millis(100), "waited {:?}", t.elapsed());
        };
        let done = |tries: usize| {
            let t = std::time::Instant::now();
            while n.load(Ordering::Relaxed) < tries || s.said().asking {
                assert!(t.elapsed() < Duration::from_secs(20));
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(n.load(Ordering::Relaxed), tries);
        };
        assert!(s.can(false) && s.answer().is_none());
        ask(false);
        assert!(s.can(false), "not known yet");
        ask(true); // while it's being asked: not twice
        done(2);
        assert_eq!((s.answer(), s.can(false)), (Some(false), false));
        ask(false);
        std::thread::sleep(Duration::from_millis(50));
        done(2); // only just asked
        ask(true); // but a game has started: busy once more, then yes
        assert!(!s.can(false));
        done(4);
        assert!(s.can(false));
        refused.store(100, Ordering::Relaxed);
        ask(true);
        ask(false);
        std::thread::sleep(Duration::from_millis(50));
        done(4);
        assert!(s.can(false), "a yes stays");
    }

    /// A while after a no it's asked again without a new game: the same one can
    /// be open all evening.
    #[test]
    fn a_no_is_asked_about_again_in_the_same_game() {
        let s: &'static Separate = Box::leak(Box::new(Separate::new(|| Ok(()), Duration::ZERO, None)));
        let before = std::time::Instant::now().checked_sub(AGAIN).unwrap();
        *s.said() = Said { yes: Some(false), at: Some(before), no_since: Some(before), ..Default::default() };
        s.ask(false);
        while s.said().asking {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(s.can(false));
    }

    /// "Music isn't recorded" also holds while Windows says no for a moment.
    #[test]
    fn a_bad_moment_never_brings_the_whole_pc_in() {
        let dir = std::env::temp_dir().join(format!("ft-separate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("app").join("once.txt");
        let start = |yes: bool| -> &'static Separate {
            let s: &'static Separate = Box::leak(Box::new(Separate::new(move || if yes { Ok(()) } else { Err(anyhow!("busy")) }, Duration::ZERO, Some(file.clone()))));
            s.ask(true);
            while s.answer().is_none() {
                std::thread::sleep(Duration::from_millis(5));
            }
            s
        };
        // Never worked yet: only taken for one that can't after a while, and told
        // so at once. All he hears was picked: the whole at once, as it was.
        let s = start(false);
        assert_eq!((s.can(true), s.whole(true), s.can(false)), (true, true, false));
        s.said().at = std::time::Instant::now().checked_sub(AT_FIRST);
        s.ask(false);
        assert!(s.said().asking || s.said().at.unwrap().elapsed() < AT_FIRST, "asked again soon");
        s.refused_for(SURE);
        assert!(!s.can(true));
        // It worked: remembered in the app's next run, however long it's a no there.
        // (The answer is there a moment before it's written down.)
        start(true);
        let since = std::time::Instant::now();
        while !file.exists() && since.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let s = start(false);
        s.refused_for(SURE * 100);
        assert_eq!((s.can(true), s.whole(true)), (true, false));
        assert_eq!((s.can(false), s.whole(false)), (false, true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Silence for want of a source is told apart from a quiet game.
    #[test]
    fn a_source_that_isnt_there_is_silence_that_says_so() {
        let (tx, rx) = crossbeam_channel::unbounded();
        let mut at = Some(0);
        pad_silence_to(&tx, Track::Game, &mut at, 10_000_000, true);
        pad_silence_to(&tx, Track::Game, &mut at, 20_000_000, false);
        push(&tx, Track::Game, &mut at, 20_000_000, vec![1; 1_920]);
        assert_eq!(rx.try_iter().map(|p| (p.missing, p.duration_100ns())).collect::<Vec<_>>(), [(true, 10_000_000), (false, 10_000_000), (false, 100_000)]);
    }

    /// On a real PC: process loopback opens (here on this test's own process
    /// ID, and on everything except it) and the mic list reads.
    /// `cargo test --lib -- --ignored process_loopback_opens`
    #[test]
    #[ignore]
    fn process_loopback_opens() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
            for src in [Source::Game(std::process::id()), Source::NotGame(std::process::id())] {
                let o = open(&src, &en).unwrap_or_else(|e| panic!("{src:?}: {e:#}"));
                let cap: IAudioCaptureClient = o.client.GetService().unwrap();
                o.client.Start().unwrap();
                std::thread::sleep(Duration::from_millis(300));
                let _ = cap.GetNextPacketSize().unwrap();
                let _ = o.client.Stop();
                if let Some(ev) = o.event {
                    let _ = CloseHandle(ev);
                }
            }
        }
        let mics = list_mics().unwrap();
        println!("mics: {mics:?}");
    }

    #[test]
    fn the_loudest_sample_says_whether_a_mic_is_heard() {
        let pcm = |v: &[i16]| v.iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<u8>>();
        assert_eq!(loudest_sample(&pcm(&[0, 0])), 0);
        assert_eq!(loudest_sample(&pcm(&[100, -16384, 5])), 16384);
        assert_eq!(loudest_sample(&pcm(&[i16::MIN])), 32768);
        assert_eq!(loudest_sample(&[]), 0);
        assert_eq!([0, 1, 33, 16_384, 32_768].map(in_db), [None, Some(-90.3), Some(-59.9), Some(-6.0), Some(0.0)]);
        // Devices without sound still gave up to 19 on the owner's PC.
        assert!(!heard(loudest_sample(&pcm(&[0, 5, -32]))) && heard(loudest_sample(&pcm(&[-33]))));
    }

    #[test]
    fn packet_time_falls_back_when_the_stamp_is_missing() {
        let now = 1_000_000_000;
        assert_eq!(packet_time(now - 5_000, now, 100_000), now - 5_000);
        assert_eq!(packet_time(0, now, 100_000), now - 100_000);
        assert_eq!(packet_time(now - 600_000_000, now, 100_000), now - 100_000);
    }
}
