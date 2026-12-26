//! Sound capture through Windows' own audio engine (WASAPI). Four sources:
//!
//! - **Mix**: loopback of the default output device (everything the PC
//!   plays), the chunk MP4's track, as before.
//! - **Game** / **Other**: *process loopback*. Windows' audio engine hands us
//!   the sound of one process tree (the game's), or of everything except it.
//!   The game is named only by its process ID (a number from the process
//!   list); no handle to the game is ever opened, and nothing touches its
//!   memory or its audio. See `activate_process_loopback`.
//! - **Mic**: the chosen (or default) input device.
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
use crate::tracks::Track;

/// Continuous PCM (s16 stereo 48k) of one track starting at `qpc_100ns`.
pub struct AudioPacket {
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
    /// An input device by its Windows ID, or the default one.
    Mic(Option<String>),
}

impl Source {
    pub fn track(&self) -> Track {
        match self {
            Source::Output => Track::Mix,
            Source::Game(_) => Track::Game,
            Source::NotGame(_) => Track::Other,
            Source::Mic(_) => Track::Mic,
        }
    }
}

/// The sources to run for one capture: the whole PC always; with separate
/// tracks also the game, the rest, and the mic unless it's off.
pub fn sources(split: bool, game_pid: Option<u32>, mic: Option<Option<String>>) -> Vec<Source> {
    let mut v = vec![Source::Output];
    if split {
        if let Some(pid) = game_pid {
            v.push(Source::Game(pid));
            v.push(Source::NotGame(pid));
        }
        if let Some(m) = mic {
            v.push(Source::Mic(m));
        }
    }
    v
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
                    pad_silence_to(&tx, track, &mut cursor, clock::qpc_100ns() - 300_000);
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        })
        .expect("spawn audio thread")
}

fn samples_for(d100ns: i64) -> i64 {
    d100ns * AUDIO_RATE as i64 / 10_000_000
}

fn pad_silence_to(tx: &Sender<AudioPacket>, track: Track, cursor: &mut Option<i64>, target: i64) {
    let Some(c) = *cursor else {
        *cursor = Some(target);
        return;
    };
    let n = samples_for(target - c);
    if n >= (AUDIO_RATE as i64 / 100) {
        let n = n.min(AUDIO_RATE as i64 * 2);
        let pkt = AudioPacket { track, qpc_100ns: c, pcm: vec![0u8; (n * AUDIO_BLOCK as i64) as usize] };
        *cursor = Some(c + pkt.duration_100ns());
        let _ = tx.try_send(pkt);
    }
}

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
                Ok(Opened { client, watch: Some((eRender, dev.GetId()?.to_string().unwrap_or_default())), event: None })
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
                let watch = if id.is_none() { Some((eCapture, dev.GetId()?.to_string().unwrap_or_default())) } else { None };
                Ok(Opened { client, watch, event: None })
            }
            Source::Game(pid) | Source::NotGame(pid) => {
                let client = activate_process_loopback(*pid, matches!(source, Source::Game(_)))?;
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
            if !got_any {
                // Nothing playing: keep the stream continuous, lagging real time a
                // little so late real packets are rarely trimmed.
                pad_silence_to(tx, track, cursor, clock::qpc_100ns() - 300_000);
            }
            if let Some((flow, id)) = &o.watch
                && last_device_check.elapsed() > Duration::from_secs(3)
            {
                last_device_check = std::time::Instant::now();
                let cur = en.GetDefaultAudioEndpoint(*flow, eConsole)?.GetId()?.to_string().unwrap_or_default();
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
        pad_silence_to(tx, track, cursor, qpc);
    } else if gap < 0 {
        let drop_frames = samples_for(-gap) as usize;
        let drop_bytes = (drop_frames * AUDIO_BLOCK as usize).min(pcm.len());
        pcm.drain(..drop_bytes);
    }
    if pcm.is_empty() {
        return;
    }
    let start = cursor.unwrap_or(qpc);
    let pkt = AudioPacket { track, qpc_100ns: start, pcm };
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
            let Ok(id) = dev.GetId() else { continue };
            let id_s = id.to_string().unwrap_or_default();
            CoTaskMemFree(Some(id.0 as _));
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

    #[test]
    fn separate_tracks_add_game_rest_and_mic() {
        assert_eq!(sources(false, Some(7), Some(None)), vec![Source::Output]);
        assert_eq!(sources(true, Some(7), None), vec![Source::Output, Source::Game(7), Source::NotGame(7)]);
        assert_eq!(
            sources(true, Some(7), Some(Some("mic-id".into()))),
            vec![Source::Output, Source::Game(7), Source::NotGame(7), Source::Mic(Some("mic-id".into()))]
        );
        // No game found: no game tracks, but the mic still records.
        assert_eq!(sources(true, None, Some(None)), vec![Source::Output, Source::Mic(None)]);
        let tracks: Vec<_> = sources(true, Some(7), Some(None)).iter().map(|s| s.track()).collect();
        assert_eq!(tracks, vec![Track::Mix, Track::Game, Track::Other, Track::Mic]);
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
