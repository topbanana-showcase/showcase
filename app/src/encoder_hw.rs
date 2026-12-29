//! Experimental "Hardware" capture engine: an `IMFSinkWriter` writing H.264 +
//! AAC to MP4, sharing the capture's D3D11 device through an
//! `IMFDXGIDeviceManager`.
//!
//! Frames stay on the GPU end to end: capture copies each frame into one of
//! its ring textures and this encoder wraps that texture in a DXGI surface
//! buffer (`MFCreateDXGISurfaceBuffer`). The sink writer's video processor
//! converts BGRA→NV12 and scales on the GPU before the hardware encoder. All
//! of that runs on the same D3D11 immediate context as the capture copy, so
//! the GPU executes the copy before the conversion reads it and capture does
//! not need to block on an event query (the Standard engine has to, because
//! the transcoder reads the texture on its own device schedule).
//!
//! Ring slots are released through `IMFTrackedSample`: when Media Foundation
//! drops its last reference to a sample, its allocator callback marks the slot
//! free. Nothing relies on a timed grace period.
//!
//! Anything that fails here makes capture fall back to the Standard engine.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded, unbounded};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Multithread, ID3D11Texture2D};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Variant::VARIANT;
use windows::core::{GUID, HSTRING, Interface, implement};

use crate::encoder::{AUDIO_BLOCK, AUDIO_CHANNELS, AUDIO_RATE, EncoderConfig, SlotFlag};
use crate::sink_tap::{Ending, Tap};
use crate::video_file::ENDS_IN;

/// A file that takes longer than `ENDS_IN`, and may be at its end already, is
/// waited for this much longer: its drive may just be slow. In all it's less
/// than the app waits before it leaves (`lifecycle::CHUNK_WAIT_MS`).
const GIVEN_UP_AFTER: Duration = Duration::from_secs(30);

/// The file was never ended, so it doesn't play. It says nothing against the
/// encoder of the next one.
#[derive(Debug)]
pub struct NeverEnded;

impl std::fmt::Display for NeverEnded {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("the file was never ended, so it can't be played")
    }
}

impl std::error::Error for NeverEnded {}

/// D3D11 objects handed between threads. The device is created by
/// windows-capture and made multithread-protected before use here.
pub struct SendDevice(pub ID3D11Device);
unsafe impl Send for SendDevice {}
unsafe impl Sync for SendDevice {}

struct SendTex(ID3D11Texture2D);
unsafe impl Send for SendTex {}

enum Msg {
    Video(SendTex, i64, i64, SlotFlag),
    Audio(Vec<u8>, i64, i64),
}

struct Writer {
    w: IMFSinkWriter,
    video: u32,
    audio: Option<u32>,
    _mgr: IMFDXGIDeviceManager,
    /// What the encoder sent into the file (`Tuning::watch`).
    tap: Option<Arc<Tap>>,
    /// None: Windows doesn't say what it writes the file with.
    ending: Option<Arc<Ending>>,
}
unsafe impl Send for Writer {}

pub struct HwEncoder {
    tx: Option<Sender<Msg>>,
    thread: Option<JoinHandle<Result<()>>>,
    /// Closed once the thread is done.
    over: Receiver<()>,
    path: PathBuf,
    tap: Option<Arc<Tap>>,
    ending: Option<Arc<Ending>>,
    failed: Arc<AtomicBool>,
    fail_reason: Arc<parking_lot::Mutex<Option<String>>>,
    consumed: Arc<AtomicU64>,
    pub cfg: EncoderConfig,
    audio_samples_sent: u64,
    pub frames_sent: u64,
    frame_dur: i64,
}

/// Allocator callback of an `IMFTrackedSample`: MF has released the sample,
/// so the ring texture inside it may be overwritten.
#[implement(IMFAsyncCallback)]
struct Release(SlotFlag);

impl IMFAsyncCallback_Impl for Release_Impl {
    fn GetParameters(&self, _flags: *mut u32, _queue: *mut u32) -> windows::core::Result<()> {
        Err(windows::Win32::Foundation::E_NOTIMPL.into())
    }
    fn Invoke(&self, _r: windows::core::Ref<IMFAsyncResult>) -> windows::core::Result<()> {
        self.0.store(0, Ordering::Release);
        Ok(())
    }
}

fn mf_start() -> Result<()> {
    use std::sync::OnceLock;
    static STARTED: OnceLock<bool> = OnceLock::new();
    let ok = *STARTED.get_or_init(|| unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).is_ok()
    });
    if ok { Ok(()) } else { Err(anyhow!("Media Foundation unavailable")) }
}

/// Encoder settings that depend on the graphics card's maker.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Tuning {
    low_latency: bool,
    /// Constrained Baseline instead of Main.
    baseline: bool,
    /// See what the encoder sends into the file, and put the file's decoder
    /// setup right by it (`sink_tap`, `avcc`).
    watch: bool,
    /// The same bits for every second, as asked for since the first version.
    constant: bool,
}

/// How an encoder on the card is to spend its bits. AMD's driver 31.0.24002
/// divides by zero as soon as it's to be constant, or isn't told, and takes the
/// whole app with it; its two variable ways work. So there: this many on
/// average, and up to twice that where the picture is busy. Test hook:
/// FR_CONSTANT asks for constant after all, to see that driver fall over.
pub(crate) fn set_rate(a: &IMFAttributes, bits: u32, constant: bool) -> Result<()> {
    let constant = constant || std::env::var_os("FR_CONSTANT").is_some();
    let mode = if constant { eAVEncCommonRateControlMode_CBR } else { eAVEncCommonRateControlMode_PeakConstrainedVBR };
    unsafe {
        a.SetUINT32(&CODECAPI_AVEncCommonRateControlMode, mode.0 as u32)?;
        if !constant {
            a.SetUINT32(&CODECAPI_AVEncCommonMeanBitRate, bits)?;
            a.SetUINT32(&CODECAPI_AVEncCommonMaxBitRate, bits.saturating_mul(2))?;
        }
    }
    Ok(())
}

/// AMD's encoder wrote files nothing could decode with low latency on and
/// Main profile, while the Standard engine (neither of them) played on the
/// same card. Every other card records as it always has.
fn tuning(vendor: u32) -> Tuning {
    let amd = vendor == 0x1002;
    Tuning { low_latency: !amd, baseline: amd, watch: amd, constant: !amd }
}

/// The maker of the device's graphics card (PCI vendor number). Test hook:
/// FR_HW_AS_AMD records any card's way for AMD.
pub(crate) fn vendor_of(device: &ID3D11Device) -> u32 {
    use windows::Win32::Graphics::Dxgi::IDXGIDevice;
    if std::env::var_os("FR_HW_AS_AMD").is_some() {
        return 0x1002;
    }
    unsafe { device.cast::<IDXGIDevice>().and_then(|d| d.GetAdapter()).and_then(|a| a.GetDesc()).map_or(0, |d| d.VendorId) }
}

fn pack(a: u32, b: u32) -> u64 {
    ((a as u64) << 32) | b as u64
}

unsafe fn video_type(subtype: &GUID, w: u32, h: u32, fps: u32) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, pack(w, h))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pack(fps, 1))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
        Ok(t)
    }
}

pub(crate) unsafe fn audio_type(subtype: &GUID, bytes_per_sec: u32) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        t.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, AUDIO_RATE)?;
        t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, AUDIO_CHANNELS)?;
        t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bytes_per_sec)?;
        Ok(t)
    }
}

impl HwEncoder {
    pub fn new(path: &Path, cfg: EncoderConfig, device: &ID3D11Device) -> Result<Self> {
        mf_start()?;
        // Test hook for the fallback path: FR_HW_FORCE_FAIL=create|write|unplayable|hang.
        let force = std::env::var("FR_HW_FORCE_FAIL").unwrap_or_default();
        if force == "create" {
            return Err(anyhow!("forced failure (FR_HW_FORCE_FAIL=create)"));
        }
        let fail_after = if force == "write" { Some(90u64) } else { None };
        let spoil = (force == "unplayable").then(|| path.to_path_buf());
        let hang = force == "hang";
        let gop = (cfg.fps * 2).max(1);
        let tuning = tuning(vendor_of(device));
        let writer = unsafe {
            // MF's workers use the device's immediate context alongside capture.
            if let Ok(mt) = device.GetImmediateContext().and_then(|c| c.cast::<ID3D11Multithread>()) {
                let _ = mt.SetMultithreadProtected(true);
            }
            let mut token = 0u32;
            let mut mgr = None;
            MFCreateDXGIDeviceManager(&mut token, &mut mgr).context("MFCreateDXGIDeviceManager")?;
            let mgr = mgr.ok_or_else(|| anyhow!("no device manager"))?;
            mgr.ResetDevice(device, token).context("device manager ResetDevice (device lacks video support?)")?;

            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 6)?;
            let attrs = attrs.unwrap();
            attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            attrs.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, &mgr)?;
            if tuning.low_latency {
                attrs.SetUINT32(&MF_LOW_LATENCY, 1)?;
            }
            attrs.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;

            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let abs = std::path::absolute(path)?;
            let name = HSTRING::from(abs.as_os_str());
            let out = video_type(&MFVideoFormat_H264, cfg.out_width, cfg.out_height, cfg.fps)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, cfg.bitrate)?;
            let profile = if tuning.baseline { eAVEncH264VProfile_Base } else { eAVEncH264VProfile_Main };
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, profile.0 as u32)?;
            out.SetUINT32(&MF_MT_MAX_KEYFRAME_SPACING, gop)?;
            let aout = if cfg.audio {
                let t = audio_type(&MFAudioFormat_AAC, 20_000)?;
                t.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)?;
                Some(t)
            } else {
                None
            };
            let (w, tap, video) = if tuning.watch {
                // The MP4 writer made here (video is its stream 0, sound 1),
                // to see the encoder's frames on their way into it.
                let file = MFCreateFile(MF_ACCESSMODE_READWRITE, MF_OPENMODE_DELETE_IF_EXIST, MF_FILEFLAGS_NONE, &name).context("MFCreateFile")?;
                let mp4 = MFCreateMPEG4MediaSink(&file, &out, aout.as_ref()).context("MFCreateMPEG4MediaSink")?;
                let (sink, tap) = crate::sink_tap::tap(mp4, file).context("sink tap")?;
                (MFCreateSinkWriterFromMediaSink(&sink, &attrs).context("MFCreateSinkWriterFromMediaSink")?, Some(tap), 0)
            } else {
                let w = MFCreateSinkWriterFromURL(&name, None, &attrs).context("MFCreateSinkWriterFromURL")?;
                let video = w.AddStream(&out).context("AddStream(h264)")?;
                (w, None, video)
            };
            let vin = video_type(&MFVideoFormat_ARGB32, cfg.src_width, cfg.src_height, cfg.fps)?;
            // Hand the encoder its settings before the input type locks it in.
            let enc_attrs = {
                let mut a = None;
                MFCreateAttributes(&mut a, 4)?;
                let a = a.unwrap();
                set_rate(&a, cfg.bitrate, tuning.constant)?;
                a.SetUINT32(&CODECAPI_AVEncMPVGOPSize, gop)?;
                a.SetUINT32(&CODECAPI_AVEncMPVDefaultBPictureCount, 0)?;
                if tuning.low_latency {
                    a.SetUINT32(&CODECAPI_AVEncCommonLowLatency, 1)?;
                }
                a
            };
            w.SetInputMediaType(video, &vin, &enc_attrs).context("SetInputMediaType(video BGRA)")?;
            // Belt and braces: B-frames caused WebView2 playback jitter.
            let mut codec: Option<ICodecAPI> = None;
            if w.GetServiceForStream(video, &GUID::zeroed(), &ICodecAPI::IID, &mut codec as *mut _ as *mut *mut core::ffi::c_void).is_ok() {
                if let Some(c) = codec {
                    let _ = c.SetValue(&CODECAPI_AVEncMPVDefaultBPictureCount, &VARIANT::from(0u32));
                    let _ = c.SetValue(&CODECAPI_AVEncMPVGOPSize, &VARIANT::from(gop));
                    if tuning.constant {
                        let _ = c.SetValue(&CODECAPI_AVEncCommonRateControlMode, &VARIANT::from(eAVEncCommonRateControlMode_CBR.0 as u32));
                    }
                    if tuning.low_latency {
                        let _ = c.SetValue(&CODECAPI_AVEncCommonLowLatency, &VARIANT::from(true));
                    }
                }
            }

            let audio = if let Some(aout) = &aout {
                let s = if tuning.watch { 1 } else { w.AddStream(aout).context("AddStream(aac)")? };
                let ain = audio_type(&MFAudioFormat_PCM, AUDIO_RATE * AUDIO_BLOCK)?;
                ain.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, AUDIO_BLOCK)?;
                w.SetInputMediaType(s, &ain, None).context("SetInputMediaType(pcm)")?;
                Some(s)
            } else {
                None
            };
            w.BeginWriting().context("BeginWriting")?;
            let ending = match &tap {
                Some(t) => Some(t.ending.clone()),
                None => Ending::of(&w).ok().map(Arc::new),
            };
            Writer { w, video, audio, _mgr: mgr, tap, ending }
        };

        let (tx, rx) = unbounded::<Msg>();
        let failed = Arc::new(AtomicBool::new(false));
        let fail_reason = Arc::new(parking_lot::Mutex::new(None));
        let consumed = Arc::new(AtomicU64::new(0));
        let (f2, r2, c2) = (failed.clone(), fail_reason.clone(), consumed.clone());
        let (tap, ending, file) = (writer.tap.clone(), writer.ending.clone(), path.to_path_buf());
        let (done, over) = bounded::<()>(0);
        let thread = std::thread::Builder::new().name("hw-encode".into()).spawn(move || -> Result<()> {
            let _done = done;
            let r = run_writer(writer, &file, rx, &c2, fail_after, hang, &f2, &r2);
            if let Some(p) = spoil {
                // A finished file without its decoder setup.
                let mut b = std::fs::read(&p)?;
                if let Some(at) = b.windows(4).rposition(|w| w == b"avcC") {
                    b[at..at + 4].copy_from_slice(b"free");
                }
                std::fs::write(&p, b)?;
            }
            if let Err(e) = &r {
                f2.store(true, Ordering::Relaxed);
                *r2.lock() = Some(format!("{e:#}"));
                log::error!("hardware encoder failed: {e:#}");
            }
            r
        })?;
        Ok(Self {
            tx: Some(tx),
            thread: Some(thread),
            over,
            path: path.to_path_buf(),
            tap,
            ending,
            failed,
            fail_reason,
            consumed,
            cfg,
            audio_samples_sent: 0,
            frames_sent: 0,
            frame_dur: 10_000_000 / cfg.fps.max(1) as i64,
        })
    }

    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    pub fn fail_reason(&self) -> Option<String> {
        self.fail_reason.lock().clone()
    }

    /// Frames handed over but not yet written.
    pub fn queued(&self) -> u64 {
        self.frames_sent.saturating_sub(self.consumed.load(Ordering::Relaxed))
    }

    /// `ts_100ns` is relative to the chunk start. `slot` must be > 0 (queued);
    /// it's cleared once Media Foundation lets go of the texture.
    pub fn send_frame(&mut self, tex: &ID3D11Texture2D, ts_100ns: i64, slot: SlotFlag) -> Result<()> {
        if self.failed() {
            return Err(anyhow!("hardware encoder failed"));
        }
        let tx = self.tx.as_ref().ok_or_else(|| anyhow!("encoder closed"))?;
        tx.send(Msg::Video(SendTex(tex.clone()), ts_100ns.max(0), self.frame_dur, slot)).map_err(|_| anyhow!("encoder closed"))?;
        self.frames_sent += 1;
        Ok(())
    }

    pub fn send_audio(&mut self, pcm: Vec<u8>) -> Result<()> {
        if !self.cfg.audio || pcm.is_empty() {
            return Ok(());
        }
        let ts = self.audio_position_100ns();
        let n = (pcm.len() / AUDIO_BLOCK as usize) as u64;
        self.audio_samples_sent += n;
        let dur = (n as i128 * 10_000_000 / AUDIO_RATE as i128) as i64;
        let tx = self.tx.as_ref().ok_or_else(|| anyhow!("encoder closed"))?;
        tx.send(Msg::Audio(pcm, ts, dur)).map_err(|_| anyhow!("encoder closed"))?;
        Ok(())
    }

    pub fn audio_position_100ns(&self) -> i64 {
        (self.audio_samples_sent as i128 * 10_000_000 / AUDIO_RATE as i128) as i64
    }

    /// Ends the file. That takes about 20 ms, but a card's encoder can stay away
    /// for ever (most likely what cost a friend with an RX 7800 XT two minutes on
    /// 2026-12-27, once in 75 files): then the file is ended without it, and what
    /// hangs is left to itself.
    pub fn finish(mut self) -> Result<()> {
        drop(self.tx.take());
        let Some(t) = self.thread.take() else { return Ok(()) };
        if !self.over_in(ENDS_IN) {
            let file = self.path.display();
            let reached = self.tap.as_ref().map(|t| format!(", {} of them in the file", t.reached.load(Ordering::Relaxed))).unwrap_or_default();
            log::warn!("{file}: still not ended after {} s; {} frames recorded, {} handed over{reached}", ENDS_IN.as_secs(), self.frames_sent, self.consumed.load(Ordering::Relaxed));
            let end = || self.ending.as_ref().map_or(Ok(false), |e| e.end(ENDS_IN)).context(NeverEnded);
            // Only behind the tap is it certain that the file isn't being ended.
            let mut ended = self.tap.is_some() && end()?;
            if !ended && !self.over_in(GIVEN_UP_AFTER) {
                ended = self.tap.is_none() && end()?;
                if !ended {
                    return Err(NeverEnded.into());
                }
            }
            if ended {
                if let Some(tap) = &self.tap {
                    put_right(&self.path, tap);
                }
                log::warn!("{file}: ended without its encoder");
                return Ok(());
            }
        }
        t.join().map_err(|_| anyhow!("hw-encode thread panicked"))?
    }

    /// Waits for the thread to be done, as long as it gets on: whether it was
    /// before nothing happened for `most`.
    fn over_in(&self, most: Duration) -> bool {
        loop {
            let at = self.consumed.load(Ordering::Relaxed);
            if self.over.recv_timeout(most) != Err(RecvTimeoutError::Timeout) {
                return true;
            }
            if self.consumed.load(Ordering::Relaxed) == at {
                return false;
            }
        }
    }
}

impl Drop for HwEncoder {
    fn drop(&mut self) {
        drop(self.tx.take());
    }
}

/// Makes an ended file's decoder setup the one its encoder used.
fn put_right(path: &Path, tap: &Tap) {
    let seen = tap.seen.lock().clone();
    // Not worth failing the file for: the first one is played back, and
    // Standard takes over if it can't be (`capture::check_hw_file`).
    let done = crate::avcc::correct(path, &seen.sent);
    let hex = |u: &Vec<u8>| u.iter().map(|b| format!("{b:02x}")).collect::<String>();
    log::info!("{}: first frame {:?}, encoder's setup {:?}, the file's put right: {done:?}", path.display(), seen.first, seen.sent.iter().map(hex).collect::<Vec<_>>());
}

#[allow(clippy::too_many_arguments)]
fn run_writer(
    wr: Writer,
    path: &Path,
    rx: Receiver<Msg>,
    consumed: &AtomicU64,
    fail_after: Option<u64>,
    hang: bool,
    failed: &AtomicBool,
    reason: &parking_lot::Mutex<Option<String>>,
) -> Result<()> {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    let encoder = crate::video_file::card_encoder(&wr.w);
    let (mut err, mut empty) = (None, true);
    while let Ok(m) = rx.recv() {
        empty = false;
        if err.is_some() {
            // Keep draining so capture never blocks; free slots straight away.
            if let Msg::Video(_, _, _, slot) = m {
                slot.store(0, Ordering::Release);
                consumed.fetch_add(1, Ordering::Relaxed);
            }
            continue;
        }
        let r = match m {
            Msg::Video(tex, ts, dur, slot) => {
                let r = if fail_after.is_some_and(|n| consumed.load(Ordering::Relaxed) >= n) {
                    Err(anyhow!("forced failure (FR_HW_FORCE_FAIL=write)"))
                } else {
                    unsafe { write_video(&wr, &tex.0, ts, dur, &slot) }
                };
                if r.is_err() {
                    slot.store(0, Ordering::Release);
                }
                consumed.fetch_add(1, Ordering::Relaxed);
                r
            }
            Msg::Audio(pcm, ts, dur) => match wr.audio {
                Some(s) => unsafe { write_audio(&wr.w, s, &pcm, ts, dur) },
                None => Ok(()),
            },
        };
        if let Err(e) = r {
            // Tell capture straight away so it cuts the chunk and falls back.
            *reason.lock() = Some(format!("{e:#}"));
            failed.store(true, Ordering::Relaxed);
            log::error!("hardware encoder failed mid-chunk: {e:#}");
            err = Some(e);
        }
    }
    if let Some(e) = err {
        unsafe {
            let _ = wr.w.Finalize();
        }
        return Err(e);
    }
    if hang {
        std::thread::sleep(Duration::from_secs(60));
    }
    let ended = unsafe { wr.w.Finalize() };
    // Made ahead and then not needed: Windows calls ending an empty file an
    // error, and whoever didn't need it takes it away.
    if empty {
        return Ok(());
    }
    if wr.ending.as_ref().is_some_and(|e| e.writers().is_err()) {
        // `finish` didn't wait any more, and the file is somebody else's by now.
        // The encoder may still be at work: never taken apart (see `VideoFile`).
        std::mem::forget((encoder, wr));
        log::info!("{}: its encoder came back after all", path.display());
        return Ok(());
    }
    ended.context("Finalize")?;
    if let Some(tap) = &wr.tap {
        put_right(path, tap);
    }
    Ok(())
}

unsafe fn write_video(wr: &Writer, tex: &ID3D11Texture2D, ts: i64, dur: i64, slot: &SlotFlag) -> Result<()> {
    unsafe {
        let buf = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, tex, 0, false).context("MFCreateDXGISurfaceBuffer")?;
        if let Ok(b2) = buf.cast::<IMF2DBuffer>() {
            let len = b2.GetContiguousLength()?;
            buf.SetCurrentLength(len)?;
        }
        let tracked = MFCreateTrackedSample().context("MFCreateTrackedSample")?;
        let cb: IMFAsyncCallback = Release(slot.clone()).into();
        tracked.SetAllocator(&cb, None)?;
        let sample: IMFSample = tracked.cast()?;
        drop(tracked);
        sample.AddBuffer(&buf)?;
        sample.SetSampleTime(ts)?;
        sample.SetSampleDuration(dur)?;
        wr.w.WriteSample(wr.video, &sample).context("WriteSample(video)")?;
        Ok(())
        // `sample` drops here; MF's own references keep it until it's done,
        // then the allocator callback frees the ring slot.
    }
}

pub(crate) unsafe fn write_audio(w: &IMFSinkWriter, stream: u32, pcm: &[u8], ts: i64, dur: i64) -> Result<()> {
    unsafe {
        let buf = MFCreateMemoryBuffer(pcm.len() as u32)?;
        let mut p = std::ptr::null_mut();
        buf.Lock(&mut p, None, None)?;
        std::ptr::copy_nonoverlapping(pcm.as_ptr(), p, pcm.len());
        buf.Unlock()?;
        buf.SetCurrentLength(pcm.len() as u32)?;
        let s = MFCreateSample()?;
        s.AddBuffer(&buf)?;
        s.SetSampleTime(ts)?;
        s.SetSampleDuration(dur)?;
        w.WriteSample(stream, &s).context("WriteSample(audio)")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::avcc::{kind, setup_of, units};

    #[test]
    fn only_amd_records_differently() {
        assert_eq!(tuning(0x1002), Tuning { low_latency: false, baseline: true, watch: true, constant: false });
        for other in [0x10de, 0x8086, 0] {
            assert_eq!(tuning(other), Tuning { low_latency: true, baseline: false, watch: false, constant: true }, "{other:x}");
        }
    }

    unsafe fn sample(bytes: &[u8], i: usize) -> IMFSample {
        unsafe {
            let buf = MFCreateMemoryBuffer(bytes.len() as u32).unwrap();
            let mut p = std::ptr::null_mut();
            buf.Lock(&mut p, None, None).unwrap();
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
            buf.Unlock().unwrap();
            buf.SetCurrentLength(bytes.len() as u32).unwrap();
            let s = MFCreateSample().unwrap();
            s.AddBuffer(&buf).unwrap();
            s.SetSampleTime(i as i64 * 333_333).unwrap();
            s.SetSampleDuration(333_333).unwrap();
            s
        }
    }

    const FRAMES: usize = 120;

    /// 4 s of a moving pattern, by Windows' own encoder.
    fn write_plain(path: &Path) {
        let (w, h) = (320u32, 240u32);
        unsafe {
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 1).unwrap();
            let attrs = attrs.unwrap();
            attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 0).unwrap();
            let wr = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, &attrs).unwrap();
            let out = video_type(&MFVideoFormat_H264, w, h, 30).unwrap();
            out.SetUINT32(&MF_MT_AVG_BITRATE, 1_000_000).unwrap();
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Base.0 as u32).unwrap();
            let s = wr.AddStream(&out).unwrap();
            wr.SetInputMediaType(s, &video_type(&MFVideoFormat_NV12, w, h, 30).unwrap(), None).unwrap();
            wr.BeginWriting().unwrap();
            for i in 0..FRAMES {
                let px: Vec<u8> = (0..(w * h * 3 / 2) as usize).map(|k| ((k * 7 + i * 13) % 200) as u8 + 20).collect();
                wr.WriteSample(s, &sample(&px, i)).unwrap();
            }
            wr.Finalize().unwrap();
        }
    }

    /// A file's encoded frames, as an encoder would hand them over: the setup
    /// sent along with each key frame.
    fn frames_of(path: &Path, setup: &[Vec<u8>]) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        unsafe {
            let r = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), None).unwrap();
            loop {
                let (mut flags, mut s) = (0u32, None::<IMFSample>);
                r.ReadSample(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, 0, None, Some(&mut flags), None, Some(&mut s)).unwrap();
                if let Some(s) = s {
                    let b = s.ConvertToContiguousBuffer().unwrap();
                    let (mut p, mut n) = (std::ptr::null_mut(), 0u32);
                    b.Lock(&mut p, None, Some(&mut n)).unwrap();
                    let frame = std::slice::from_raw_parts(p, n as usize).to_vec();
                    b.Unlock().unwrap();
                    let mut parts: Vec<&[u8]> = units(&frame).into_iter().filter(|u| !matches!(kind(u), 7 | 8)).collect();
                    if let Some(at) = parts.iter().position(|u| kind(u) == 5) {
                        parts.splice(at..at, setup.iter().map(Vec::as_slice));
                    }
                    out.push(parts.iter().flat_map(|u| [&[0u8, 0, 0, 1][..], u].concat()).collect());
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    return out;
                }
            }
        }
    }

    /// Hands `frames` to an MP4 of Windows' through `sink_tap`, as on an AMD
    /// card, the file not ended yet. `reported`: the setup the encoder says.
    fn through_tap(file: &Path, reported: &[Vec<u8>], frames: &[Vec<u8>]) -> (IMFSinkWriter, Arc<Tap>) {
        unsafe {
            let t = video_type(&MFVideoFormat_H264, 320, 240, 30).unwrap();
            let header: Vec<u8> = reported.iter().flat_map(|u| [&[0u8, 0, 0, 1][..], u].concat()).collect();
            t.SetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &header).unwrap();
            let bytes = MFCreateFile(MF_ACCESSMODE_READWRITE, MF_OPENMODE_DELETE_IF_EXIST, MF_FILEFLAGS_NONE, &HSTRING::from(file.as_os_str())).unwrap();
            let (sink, tap) = crate::sink_tap::tap(MFCreateMPEG4MediaSink(&bytes, &t, None).unwrap(), bytes).unwrap();
            let wr = MFCreateSinkWriterFromMediaSink(&sink, None).unwrap();
            wr.SetInputMediaType(0, &t, None).unwrap();
            wr.BeginWriting().unwrap();
            for (i, f) in frames.iter().enumerate() {
                let s = sample(f, i);
                s.SetUINT32(&MFSampleExtension_CleanPoint, units(f).iter().any(|u| kind(u) == 5) as u32).unwrap();
                wr.WriteSample(0, &s).unwrap();
            }
            (wr, tap)
        }
    }

    /// The encoder stays away for ever, so the sink writer never ends the file
    /// (here: it's never asked to). Ended without it, all that reached the file
    /// plays, nobody holds it, and the writer coming back changes nothing.
    #[test]
    fn a_file_whose_encoder_never_comes_back_is_ended_without_it() {
        mf_start().unwrap();
        let dir = std::env::temp_dir().join(format!("ft-never-back-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (real, file) = (dir.join("real.mp4"), dir.join("cut.mp4"));
        write_plain(&real);
        let used = setup_of(&real);
        let (wr, tap) = through_tap(&file, &used, &frames_of(&real, &used));
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while tap.reached.load(Ordering::Relaxed) < FRAMES as u64 && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(tap.reached.load(Ordering::Relaxed), FRAMES as u64);
        assert!(!crate::clip::finished(&file));
        assert!(!tap.ending.ended_here() && tap.ending.end(ENDS_IN).unwrap() && tap.ending.ended_here());
        assert!(crate::clip::finished(&file));
        assert!((3_900..=4_100).contains(&crate::clip::length_ms(&file).unwrap()));
        assert_eq!(crate::health::plays(&file, 4_000, None), crate::health::Plays::Yes);
        assert_eq!(frames_of(&file, &used).len(), FRAMES);
        let before = std::fs::read(&file).unwrap();
        let _ = unsafe { wr.Finalize() };
        assert_eq!(std::fs::read(&file).unwrap(), before);
        // While the writer is still there, as one that hangs is.
        std::fs::remove_file(&file).unwrap();
        drop(wr);

        // One that ends as always is left to it.
        let (wr, tap) = through_tap(&file, &used, &frames_of(&real, &used));
        unsafe { wr.Finalize() }.unwrap();
        assert!(!tap.ending.end(ENDS_IN).unwrap() && !tap.ending.ended_here());
        assert!(crate::clip::finished(&file));
        drop(wr);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_never_ended_is_told_apart() {
        let r: Result<()> = Err(anyhow!("the file doesn't answer"));
        assert!(r.context(NeverEnded).unwrap_err().is::<NeverEnded>());
        assert!(anyhow::Error::from(NeverEnded).is::<NeverEnded>());
        assert!(!anyhow!("Finalize").is::<NeverEnded>());
    }

    /// The AMD fault without an AMD card: an encoder reports one setup and
    /// encodes with another (here: the other way of packing the frames' bits).
    /// Windows puts the reported one in the file, and nothing decodes; with
    /// what the encoder sent put in, it plays.
    #[test]
    fn a_wrong_reported_setup_is_put_right() {
        mf_start().unwrap();
        let dir = std::env::temp_dir().join(format!("ft-setup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (real, file) = (dir.join("real.mp4"), dir.join("amd.mp4"));
        write_plain(&real);
        let used = setup_of(&real);
        let mut reported = used.clone();
        let pps = reported.iter_mut().find(|u| kind(u) == 8).unwrap();
        // Its two numbers, both 0 (a bit each), then: CABAC (1) or CAVLC (0).
        assert_eq!(pps[1] & 0xc0, 0xc0);
        pps[1] ^= 0x20;
        let frames = frames_of(&real, &used);
        assert_eq!(frames.len(), FRAMES);

        let seen = {
            let (wr, tap) = through_tap(&file, &reported, &frames);
            unsafe { wr.Finalize() }.unwrap();
            tap.seen.lock().clone()
        };
        let plays = || crate::health::plays(&file, 4_000, None);
        assert_eq!(setup_of(&file), reported);
        assert!(matches!(plays(), crate::health::Plays::No(_)), "{:?}", plays());
        assert_eq!(seen.sent, used);
        assert!(crate::avcc::correct(&file, &seen.sent).unwrap());
        assert_eq!(setup_of(&file), used);
        assert_eq!(plays(), crate::health::Plays::Yes);
        // Right already: not a byte is touched.
        let before = std::fs::read(&file).unwrap();
        assert!(!crate::avcc::correct(&file, &seen.sent).unwrap());
        assert_eq!(std::fs::read(&file).unwrap(), before);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod same_file {
    use super::*;
    use windows::Win32::Graphics::Direct3D11::*;
    use crate::cardtry::record;

    /// Records the same made-up 20 seconds every time, into FT_SAME_FILE: the
    /// files of two versions on one PC are compared byte by byte, to show
    /// that nothing changed for its graphics card.
    #[test]
    #[ignore]
    fn writes_the_same_frames() {
        let Some(path) = std::env::var_os("FT_SAME_FILE") else { return };
        let (device, _) = windows_capture::d3d11::create_d3d_device().unwrap();
        let cfg = EncoderConfig { src_width: 2560, src_height: 1440, out_width: 1920, out_height: 1080, fps: 30, bitrate: 16_000_000, audio: true };
        record(Path::new(&path), &device, cfg, 600, false).unwrap();
    }

    /// The real way: the card's encoder at work, and its thread hanging at the
    /// end. Needs FR_HW_FORCE_FAIL=hang, so it runs alone; FR_HW_AS_AMD=1 for
    /// the way it goes there, FR_CARD for another card in this PC.
    #[test]
    #[ignore]
    fn a_recording_that_hangs_at_its_end_still_plays() {
        assert_eq!(std::env::var("FR_HW_FORCE_FAIL").as_deref(), Ok("hang"));
        crate::logging::init(None);
        let path = std::env::temp_dir().join(format!("ft-hangs-{}.mp4", std::process::id()));
        mf_start().unwrap();
        let (_, device) = crate::clip::video_card().unwrap();
        let cfg = EncoderConfig { src_width: 2560, src_height: 1440, out_width: 1920, out_height: 1080, fps: 30, bitrate: 16_000_000, audio: true };
        let t = std::time::Instant::now();
        record(&path, &device, cfg, 600, false).unwrap();
        let length = crate::clip::length_ms(&path).unwrap();
        println!("20 s recorded and ended in {:.1} s: {length} ms", t.elapsed().as_secs_f32());
        assert!(length > 19_000);
        assert_eq!(crate::health::plays(&path, 20_000, None), crate::health::Plays::Yes);
        // Its encoder comes back after a minute: that changes nothing.
        let before = std::fs::read(&path).unwrap();
        std::thread::sleep(Duration::from_secs(60));
        assert!(std::fs::read(&path).unwrap() == before);
        std::fs::remove_file(&path).unwrap();
    }

    /// Both engines on every graphics card in this PC, whatever screen hangs on
    /// it (the AMD chip inside a processor too): do the files play, and show
    /// what was handed over? They stay in FT_CARDS_DIR. FT_CARDS is part of the
    /// name of the one to try ("Basic" is Windows without any card).
    #[test]
    #[ignore]
    fn every_card_here_records_what_plays() {
        use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
        use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter, IDXGIFactory1};
        let Some(dir) = std::env::var_os("FT_CARDS_DIR").map(std::path::PathBuf::from) else { return };
        let all: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.unwrap();
        let mut bad = Vec::new();
        let only = std::env::var("FT_CARDS").unwrap_or_default();
        for (n, adapter) in (0..).map_while(|i| unsafe { all.EnumAdapters1(i) }.ok()).enumerate() {
            let d = unsafe { adapter.GetDesc1() }.unwrap();
            let soft = d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
            if !String::from_utf16_lossy(&d.Description).contains(&only) || (soft && only.is_empty()) {
                continue;
            }
            // Without video support where there is none, as the capture does.
            let mut device = None;
            let mut make = |flags| unsafe { D3D11CreateDevice(&adapter.cast::<IDXGIAdapter>().unwrap(), D3D_DRIVER_TYPE_UNKNOWN, Default::default(), flags, None, D3D11_SDK_VERSION, Some(&mut device), None, None) };
            make(D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT).or_else(|_| make(D3D11_CREATE_DEVICE_BGRA_SUPPORT)).unwrap();
            let device: ID3D11Device = device.unwrap();
            for (w, h) in [(2560, 1440), (3440, 1440), (2560, 1600), (2560, 1080), (1920, 1200), (1366, 768), (5120, 1440)] {
                let (out_width, out_height) = crate::capture::out_size(w, h, 1080);
                for standard in [false, true] {
                    // Standard picks its card itself: the first.
                    // Windows makes it on the first card, and with pictures from
                    // another it never ends (2026-12-26).
                    if standard && n > 0 {
                        continue;
                    }
                    let name = format!("{:04x}-{w}x{h}-{}.mp4", d.VendorId, if standard { "standard" } else { "hardware" });
                    let path = dir.join(&name);
                    let cfg = EncoderConfig { src_width: w, src_height: h, out_width, out_height, fps: 30, bitrate: 16_000_000, audio: true };
                    let t = std::time::Instant::now();
                    let made = record(&path, &device, cfg, 180, standard);
                    let took = t.elapsed();
                    if let Err(e) = made {
                        println!("{name}: {e:#}");
                        bad.push(name);
                        continue;
                    }
                    let plays = crate::health::plays(&path, 6_000, Some(2_000));
                    // The colours handed over, at places far from an edge between two.
                    let r = crate::align::Decoder::on_processor().open(&path).unwrap();
                    let seen = crate::align::frame_at(&r, 2_000, |f| {
                        let same = |fx: f32, fy: f32| {
                            let (x, y, i) = ((fx * w as f32) as usize, (fy * h as f32) as usize, 60);
                            let want = [(((x ^ y) + i * 3) & 0xe0) as u8, ((y * 2 + i * 5) / 7) as u8, ((x + i * 9) / 5) as u8];
                            let got = f.rgb((fx * f.w as f32) as usize, (fy * f.h as f32) as usize).unwrap();
                            (got.1 - want[1] as f32).abs() < 30.0 && (got.2 - want[2] as f32).abs() < 45.0
                        };
                        let all = (1..10).flat_map(|x| (1..10).map(move |y| (x as f32 / 10.0 + 0.013, y as f32 / 10.0 + 0.013)));
                        (f.w, f.h, all.filter(|p| same(p.0, p.1)).count())
                    });
                    println!("{name}: {plays:?}, picture and right places of 81: {seen:?}, {:.1} s", took.as_secs_f32());
                    if plays != crate::health::Plays::Yes || !seen.is_some_and(|s| (s.0, s.1) == (out_width as usize, out_height as usize) && s.2 > 60) {
                        bad.push(name);
                    }
                }
            }
        }
        assert!(bad.is_empty(), "{bad:?}");
    }
}
