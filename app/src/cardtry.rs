//! A graphics driver that falls over takes the whole program with it, and no
//! error comes back (AMD's 31.0.24002 did, at every clip). So a card and driver
//! this version hasn't met are tried in a program of their own first: this exe
//! once more, which records some made-up pictures, makes a clip and a smaller
//! copy of others, and ends. What falls over there is left to the processor
//! (`capture::CardStart`), and the app stays open. Never on NVIDIA's cards, and
//! never while THE FINALS runs.
//!
//! One bad moment is no verdict. Only a crash of that program, or a video of its
//! that doesn't play, counts at once; one that never ends has to do that twice in
//! a row, and the time the PC sleeps isn't counted. What the app itself was gone in the
//! middle of (a crash, or the power) is tried here once more before it's believed.
//!
//! That program ends with the app (`Together`), and by itself after a while.

use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::JobObjects::*;
use windows::core::{HSTRING, Interface};

use crate::capture::{CLIP, CardStart, RECORDING, SMALLER, SMALLER_CARD, STANDARD, remember_unplayable};
use crate::encoder::{AUDIO_CHANNELS, AUDIO_RATE, ChunkEncoder, EncoderConfig, SlotFlag};
use crate::encoder_hw::HwEncoder;
use crate::settings::config_dir;

/// What the exe is started with to try one thing and end.
pub const ARG: &str = "--try-card";
/// It takes a few seconds. By the time the PC is awake.
const AT_MOST: Duration = Duration::from_secs(60);
/// It ends itself then, should the app not have.
const BY_ITSELF: Duration = Duration::from_secs(75);
/// After one that didn't end, the next try. Clips are made without the card meanwhile.
const LATER: Duration = Duration::from_secs(10 * 60);
/// The card that was tried, and what of it got a second chance (`Tries`).
const TRIED: &str = "card_tried.txt";
const KINDS: [&str; 5] = [RECORDING, STANDARD, CLIP, SMALLER, SMALLER_CARD];

/// Whether THE FINALS runs. Only the app sets it: nothing else tries anything.
static GAME_ON: OnceLock<Arc<AtomicBool>> = OnceLock::new();

/// Tries the card as soon as the app is open and no game runs.
pub fn watch(game_on: Arc<AtomicBool>) {
    let _ = GAME_ON.set(game_on);
    let _ = std::thread::Builder::new().name("try-card".into()).spawn(|| {
        clear_left(&std::env::temp_dir(), Duration::from_secs(3600), a_try);
        clear_left(&std::env::temp_dir(), Duration::from_secs(24 * 3600), an_installer);
        while !ready() {
            std::thread::sleep(Duration::from_secs(5));
        }
    });
}

/// What the folder of a try is called, before the app's process id.
const FOLDER: &str = "showcase-card-";

/// The folder of a try in the middle of which the app was closed.
fn a_try(name: &str) -> bool {
    name.strip_prefix(FOLDER).and_then(|n| n.split('-').next()?.parse::<u32>().ok()).is_some()
}

/// The folder the updater put a new version's installer in: "Showcase-0.5.0-updater-"
/// and six letters or digits. It closes the app for the installer, and never
/// comes back to it.
fn an_installer(name: &str) -> bool {
    let rest = name.strip_prefix(crate::identity::APP_NAME).and_then(|n| n.strip_prefix('-'));
    rest.and_then(|n| n.split_once("-updater-")).is_some_and(|(version, end)| {
        let parts: Vec<_> = version.split('.').collect();
        parts.len() == 3 && parts.iter().all(|p| p.parse::<u16>().is_ok()) && end.len() == 6 && end.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

/// The app's own folders that were left there: they stayed forever, with all
/// that is in them. `old`: longer than any is of use, so not one that is still
/// needed.
fn clear_left(temp: &Path, old: Duration, ours: fn(&str) -> bool) {
    for f in std::fs::read_dir(temp).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        if !ours(&name) {
            continue;
        }
        let left = |m: std::fs::Metadata| m.modified().ok().and_then(|at| at.elapsed().ok()).is_some_and(|age| age >= old);
        // Of a link `is_dir` is false, so nothing is deleted through one.
        if f.file_type().is_ok_and(|t| t.is_dir()) && f.metadata().is_ok_and(left) {
            if let Err(e) = std::fs::remove_dir_all(f.path()) {
                log::warn!("{name}: {e}");
            }
        }
    }
}

/// The card was tried, now or before, or needs no trying. False while a game
/// runs, and after a try that didn't end until the next one.
pub fn ready() -> bool {
    static ONE: parking_lot::Mutex<Option<Tries>> = parking_lot::Mutex::new(None);
    let Some(game_on) = GAME_ON.get() else { return true };
    let mut tries = ONE.lock();
    let tries = tries.get_or_insert_default();
    if tries.over {
        return true;
    }
    let (Some(card), Ok(exe)) = (crate::capture::first_card().filter(|c| !c.contains("[10de:")), std::env::current_exe()) else {
        tries.over = true;
        return true;
    };
    let one = &mut |what: &str| {
        let mut c = Command::new(&exe);
        c.args([ARG, what]);
        run(c, what, AT_MOST, game_on)
    };
    tries.go(&config_dir(), &card, awake(), one)
}

/// How one try went.
#[derive(Debug, Clone, PartialEq)]
enum Went {
    Well,
    /// It fell over, or what it made doesn't play: the card as in its own note, and why.
    Bad(String, String),
    /// It never ended, or something else ended it. The card if it got to a note.
    Unclear(Option<String>, String),
    /// It didn't even start: no fault of the card's.
    NotTried,
    /// A game began, and it was stopped at once.
    Game,
}

/// How far the tries of this run of the app are.
#[derive(Default)]
struct Tries {
    over: bool,
    done: Vec<&'static str>,
    /// The last one was unclear: which, and no other try before this.
    unclear: Option<(&'static str, Duration)>,
    not_all: bool,
}

impl Tries {
    /// Goes on with them, `one` at a time. True once all are through.
    fn go(&mut self, dir: &Path, card: &str, now: Duration, one: &mut dyn FnMut(&str) -> Went) -> bool {
        if self.unclear.is_some_and(|(_, next)| now < next) {
            return false;
        }
        let (t, tried) = (Instant::now(), dir.join(TRIED));
        let known = crate::capture::known_unplayable(&tried, card);
        // Had it before, was tried again and went well: once.
        let mut again: Vec<String> = if known { std::fs::read_to_string(&tried).unwrap_or_default().lines().skip(3).map(String::from).collect() } else { vec![] };
        let note = |what: &str| dir.join(CardStart::file(what));
        for what in KINDS {
            // The app was gone in the middle of it, the last time.
            let left = crate::capture::left_over(dir, what, card);
            if self.done.contains(&what) || known && left.is_none() {
                continue;
            }
            if let Some(noted) = left.as_ref().filter(|_| again.iter().any(|a| a == what)) {
                remember_unplayable(&note(what), noted, "the app was gone twice in the middle of it");
                self.done.push(what);
                continue;
            }
            let was = self.unclear.take();
            let was_unclear = was.is_some_and(|(w, _)| w == what);
            match one(what) {
                Went::Game => {
                    self.unclear = was;
                    return false;
                }
                Went::NotTried => self.not_all = true,
                Went::Well => {
                    if left.is_some() {
                        again.push(what.into());
                        // Said first: gone in between, it's believed rather than tried for ever.
                        save_tried(&tried, card, &again);
                        let _ = std::fs::remove_file(note(what));
                        log::info!("{what} on the graphics card went well by itself: used again");
                    }
                }
                Went::Bad(noted, why) => remember_unplayable(&note(what), &noted, &why),
                Went::Unclear(noted, why) if was_unclear => {
                    // Without a note it wasn't at the encoder yet.
                    if let Some(noted) = noted.or(left) {
                        remember_unplayable(&note(what), &noted, &format!("{why}, twice in a row"));
                    }
                }
                Went::Unclear(_, why) => {
                    log::warn!("{what} on the graphics card: {why}. Once more in {LATER:?}");
                    self.unclear = Some((what, now + LATER));
                    return false;
                }
            }
            self.done.push(what);
        }
        if !known && !self.not_all {
            save_tried(&tried, card, &again);
        }
        if !self.done.is_empty() {
            log::info!("{card} was tried in {:.1?}; not used for: {:?}", t.elapsed(), crate::capture::gave_up(dir));
        }
        self.over = true;
        true
    }
}

fn save_tried(file: &Path, card: &str, again: &[String]) {
    remember_unplayable(file, card, &std::iter::once("tried").chain(again.iter().map(String::as_str)).collect::<Vec<_>>().join("\n"));
}

unsafe extern "system" {
    fn SetErrorMode(mode: u32) -> u32;
    fn QueryUnbiasedInterruptTime(t: *mut u64) -> i32;
}

/// How long the PC has been awake: it doesn't go on while it sleeps.
fn awake() -> Duration {
    let mut t = 0;
    unsafe { QueryUnbiasedInterruptTime(&mut t) };
    Duration::from_nanos(t * 100)
}

/// What is put in here ends as this app does, however that comes: Windows closes
/// its handles then, and this one takes everything in it along. Only ever for
/// the app's own copy of itself.
struct Together(HANDLE);

impl Together {
    fn new() -> Result<Self> {
        unsafe {
            let job = Self(CreateJobObjectW(None, windows::core::PCWSTR::null())?);
            let mut end = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            end.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(job.0, JobObjectExtendedLimitInformation, &end as *const _ as *const _, std::mem::size_of_val(&end) as u32)?;
            Ok(job)
        }
    }

    fn take(&self, p: &std::process::Child) -> Result<()> {
        use std::os::windows::io::AsRawHandle;
        Ok(unsafe { AssignProcessToJobObject(self.0, HANDLE(p.as_raw_handle())) }?)
    }
}

impl Drop for Together {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Runs one try, with a settings folder of its own, where it notes down what it
/// starts and takes that back.
fn run(mut c: Command, what: &str, at_most: Duration, game_on: &AtomicBool) -> Went {
    use std::os::windows::process::CommandExt;
    const BELOW_NORMAL: u32 = 0x4000;
    const NO_WINDOW: u32 = 0x0800_0000;
    if game_on.load(Ordering::Relaxed) {
        return Went::Game;
    }
    let own = std::env::temp_dir().join(format!("{FOLDER}{}-{what}", std::process::id()));
    let _ = std::fs::remove_dir_all(&own);
    let res = (|| -> Result<Went> {
        let notes = own.join(crate::identity::CONFIG_DIR);
        std::fs::create_dir_all(&notes)?;
        let (nul, together) = (std::process::Stdio::null, Together::new()?);
        let mut p = c.env("APPDATA", &own).stdin(nul()).stdout(nul()).stderr(nul()).creation_flags(BELOW_NORMAL | NO_WINDOW).spawn()?;
        if let Err(e) = together.take(&p)
            && p.try_wait()?.is_none()
        {
            let _ = p.kill();
            return Err(e.context("it wouldn't end with the app"));
        }
        let (t, since) = (Instant::now(), awake());
        let ended = loop {
            if let Some(s) = p.try_wait()? {
                break s.code();
            }
            let game = game_on.load(Ordering::Relaxed);
            if game || awake() - since > at_most {
                let _ = p.kill();
                let _ = p.wait();
                if game {
                    return Ok(Went::Game);
                }
                break None;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let note = std::fs::read_to_string(notes.join(CardStart::file(what))).ok();
        let went = judge(note.as_deref(), ended);
        if went != Went::Well {
            log::warn!("the graphics card, tried for {what}: {went:?} after {:.1?}", t.elapsed());
        }
        Ok(went)
    })();
    let _ = std::fs::remove_dir_all(&own);
    res.unwrap_or_else(|e| {
        log::warn!("the graphics card couldn't be tried for {what}: {e:#}");
        Went::NotTried
    })
}

/// `note`: what it left there, `ended`: how (None: it was still at it).
fn judge(note: Option<&str>, ended: Option<i32>) -> Went {
    let card = note.and_then(|n| n.lines().next()).map(String::from);
    if let (Some(card), Some(why)) = (&card, note.and_then(crate::capture::verdict)) {
        return Went::Bad(card.clone(), why.into());
    }
    match (card, ended) {
        (Some(card), Some(code)) if fell_over(code) => Went::Bad(card, format!("it fell over when it was tried by itself ({code:#010x})")),
        (Some(card), Some(code)) => Went::Unclear(Some(card), format!("it was gone in the middle of it ({code:#x})")),
        (card, None) => Went::Unclear(card, "it never ended".into()),
        // An error isn't noted down: the app copes with those as they come.
        (None, Some(_)) => Went::Well,
    }
}

/// How a program ends that went wrong itself. Not one that Windows closes as the
/// PC shuts down (it says so), and not one that was stopped (whatever number that gave).
fn fell_over(code: i32) -> bool {
    const CLOSED: [u32; 2] = [0xC000_013A, 0xC000_0142];
    code as u32 >= 0xC000_0000 && !CLOSED.contains(&(code as u32))
}

/// The other side of it: this program was started to try one thing.
pub fn asked(args: impl IntoIterator<Item = String>) -> bool {
    let Some(what) = thing(args, by_itself) else { return false };
    end_after(BY_ITSELF);
    // Falling over is what it's for: no window about it.
    unsafe { SetErrorMode(0x0001 | 0x0002) };
    let _ = try_one(&what, &config_dir());
    true
}

/// `--try-card <what>` and nothing else, and only from the app itself.
fn thing(args: impl IntoIterator<Item = String>, ours: impl Fn() -> bool) -> Option<String> {
    let args: Vec<String> = args.into_iter().skip(1).collect();
    match &args[..] {
        [arg, what] if arg == ARG && KINDS.contains(&what.as_str()) && ours() => Some(what.clone()),
        _ => None,
    }
}

/// This program was started by another copy of itself.
fn by_itself() -> bool {
    let me = std::env::current_exe().ok().and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned()));
    me.zip(crate::game::started_by()).is_some_and(|(me, by)| me.eq_ignore_ascii_case(&by))
}

/// Ends this program then, whatever it's doing: a driver that hangs would keep an
/// ordinary end waiting too.
fn end_after(at_most: Duration) {
    let since = awake();
    std::thread::spawn(move || {
        while awake() - since < at_most {
            std::thread::sleep(Duration::from_millis(100));
        }
        use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        let _ = unsafe { TerminateProcess(GetCurrentProcess(), 1) };
    });
}

fn try_one(what: &str, dir: &Path) -> Result<()> {
    crate::health::mf_start()?;
    let (_, dev) = crate::clip::video_card()?;
    let card = crate::capture::adapter_key(&dev);
    let what = *KINDS.iter().find(|k| **k == what).context("what?")?;
    // Stays there if the driver falls over anywhere from here on.
    let _start = CardStart::noted(dir, what, &card)?;
    let (src, out) = (dir.join("plain.mp4"), dir.join("made.mp4"));
    if what == CLIP || what == SMALLER || what == SMALLER_CARD {
        let (w, h) = (1920, 1080);
        let px: Vec<u8> = (0..w * h * 3 / 2).map(|i| if i < w * h { (40 + (i % w + i / w) / 16) as u8 } else { 128 }).collect();
        plain_video(&src, w, h, &px, 4)?;
    }
    match what {
        CLIP => {
            let part = crate::clip::Part { path: src, from_ms: 200, to_ms: 3_700, tracks: vec![], joined: (false, false) };
            crate::clip::make(&[part], &out, false, &mut |_| {}, &|| false)?;
        }
        SMALLER | SMALLER_CARD => {
            let to = crate::shrink::told(&["720".into(), "4".into(), "3".into()]).context("no target")?;
            crate::shrink::try_piece(&src, &out, &to, (0, 3_500), what == SMALLER)?;
        }
        _ => {
            let cfg = EncoderConfig { src_width: 2560, src_height: 1440, out_width: 1920, out_height: 1080, fps: 30, bitrate: 16_000_000, audio: true };
            record(&out, &dev, cfg, 105, what == STANDARD)?;
        }
    }
    if let crate::health::Plays::No(why) = crate::health::plays(&out, 3_500, None) {
        // As if it had fallen over.
        std::mem::forget(_start);
        remember_unplayable(&dir.join(CardStart::file(what)), &card, why);
    }
    Ok(())
}

/// Records made-up pictures and sound the way the app hands them over, a ring of
/// textures in turn, with one engine or the other.
pub(crate) fn record(path: &Path, device: &ID3D11Device, cfg: EncoderConfig, frames: u32, standard: bool) -> Result<()> {
    let context = unsafe { device.GetImmediateContext()? };
    let (w, h, fps) = (cfg.src_width as usize, cfg.src_height as usize, cfg.fps);
    let mut hw = if standard { None } else { Some(HwEncoder::new(path, cfg, device)?) };
    let mut std = if standard { Some(ChunkEncoder::new(path, cfg)?) } else { None };
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w as u32,
        Height: h as u32,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut ring: Vec<(ID3D11Texture2D, SlotFlag)> = Vec::new();
    for _ in 0..8 {
        let mut t = None;
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut t))? };
        ring.push((t.context("no texture")?, SlotFlag::default()));
    }
    let mut px = vec![255u8; w * h * 4];
    for i in 0..frames as usize {
        for y in 0..h {
            for x in 0..w {
                let o = (y * w + x) * 4;
                px[o] = ((x + i * 9) / 5) as u8;
                px[o + 1] = ((y * 2 + i * 5) / 7) as u8;
                px[o + 2] = (((x ^ y) + i * 3) & 0xe0) as u8;
            }
        }
        let (tex, slot) = &ring[i % ring.len()];
        let t = Instant::now();
        while !crate::encoder::slot_free(slot.load(Ordering::Acquire), crate::clock::qpc_100ns()) {
            if t.elapsed() > Duration::from_secs(20) {
                bail!("the encoder takes no more pictures");
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        slot.store(crate::clock::qpc_100ns().max(1), Ordering::Release);
        unsafe { context.UpdateSubresource(tex, 0, None, px.as_ptr() as *const _, (w * 4) as u32, 0) };
        let ts = i as i64 * 10_000_000 / fps as i64;
        let pcm: Vec<u8> = (0..AUDIO_RATE / fps * AUDIO_CHANNELS).flat_map(|k| (((k * 37 + i as u32 * 11) % 4000) as i16).to_le_bytes()).collect();
        if let Some(e) = &mut hw {
            e.send_frame(tex, ts, slot.clone())?;
            e.send_audio(pcm)?;
        } else if let Some(e) = &mut std {
            let dxgi: windows::Win32::Graphics::Dxgi::IDXGISurface = tex.cast()?;
            let surface = unsafe { windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11SurfaceFromDXGISurface(&dxgi) }?.cast()?;
            e.send_frame(surface, ts, slot.clone())?;
            e.send_audio(pcm)?;
        }
    }
    hw.map_or(Ok(()), |e| e.finish())?;
    std.map_or(Ok(()), |e| e.finish())
}

/// A video of one still picture (NV12) by Windows' own encoder, without the card.
pub(crate) fn plain_video(path: &Path, w: usize, h: usize, px: &[u8], secs: i64) -> Result<()> {
    let fps = 30i64;
    crate::health::mf_start()?;
    unsafe {
        let wr = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, None)?;
        let kind = |sub: &windows::core::GUID| -> Result<IMFMediaType> {
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(&MF_MT_SUBTYPE, sub)?;
            t.SetUINT64(&MF_MT_FRAME_SIZE, (w as u64) << 32 | h as u64)?;
            t.SetUINT64(&MF_MT_FRAME_RATE, (fps as u64) << 32 | 1)?;
            t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, 1 << 32 | 1)?;
            t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            Ok(t)
        };
        let out = kind(&MFVideoFormat_H264)?;
        out.SetUINT32(&MF_MT_AVG_BITRATE, 1_000_000)?;
        let s = wr.AddStream(&out)?;
        wr.SetInputMediaType(s, &kind(&MFVideoFormat_NV12)?, None)?;
        wr.BeginWriting()?;
        for i in 0..fps * secs {
            let buf = MFCreateMemoryBuffer(px.len() as u32)?;
            let mut p = std::ptr::null_mut();
            buf.Lock(&mut p, None, None)?;
            std::ptr::copy_nonoverlapping(px.as_ptr(), p, px.len());
            buf.Unlock()?;
            buf.SetCurrentLength(px.len() as u32)?;
            let smp = MFCreateSample()?;
            smp.AddBuffer(&buf)?;
            smp.SetSampleTime(i * 10_000_000 / fps)?;
            smp.SetSampleDuration(10_000_000 / fps)?;
            wr.WriteSample(s, &smp)?;
        }
        wr.Finalize()?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) use tests::this_test_alone;

#[cfg(test)]
mod tests {
    use super::*;

    /// One test in a program of its own, for what takes the whole program down.
    /// Whether it went well.
    pub(crate) fn this_test_alone(name: &str, key: &str, value: &Path) -> bool {
        use std::process::Stdio;
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args(["--exact", name, "--ignored"]).env(key, value);
        c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().unwrap().success()
    }

    const CARD: &str = "AMD Radeon RX 7800 XT [1002:747e] driver 1";
    const NOTED: &str = "AMD Radeon RX 7800 XT [1002:747e] driver 1, video support";
    const MINUTE: Duration = Duration::from_secs(60);

    /// A stand-in that notes something down as a try does, and falls over, goes
    /// well, is stopped, or never ends.
    #[test]
    fn a_crash_in_its_own_program_is_told_from_everything_else() {
        let note = CardStart::file(CLIP);
        let stand_in = |end: &str| {
            use std::os::windows::process::CommandExt;
            let mut c = Command::new("cmd");
            c.raw_arg(format!("/c cd /d \"%APPDATA%\\{}\" & (echo card)>{note} & {end}", crate::identity::CONFIG_DIR));
            c
        };
        let game = AtomicBool::new(false);
        let went = |end: &str| run(stand_in(end), CLIP, MINUTE, &game);
        assert_eq!(went(&format!("del {note}")), Went::Well);
        assert_eq!(went("exit -1073741676"), Went::Bad("card".into(), "it fell over when it was tried by itself (0xc0000094)".into()));
        assert_eq!(went("exit 1"), Went::Unclear(Some("card".into()), "it was gone in the middle of it (0x1)".into()), "stopped by something else");
        let t = Instant::now();
        assert_eq!(run(stand_in("ping -n 60 127.0.0.1"), CLIP, Duration::from_secs(5), &game), Went::Unclear(Some("card".into()), "it never ended".into()));
        assert!(t.elapsed() < Duration::from_secs(30), "{:?}", t.elapsed());
        assert_eq!(run(Command::new("no-such-program.exe"), CLIP, MINUTE, &game), Went::NotTried);
        // A game begins: it's gone at once, and nothing is held against the card.
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(400));
                game.store(true, Ordering::Relaxed);
            });
            let t = Instant::now();
            assert_eq!(run(stand_in("ping -n 20 127.0.0.1"), CLIP, MINUTE, &game), Went::Game);
            assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
        });
        assert_eq!(went("exit 0"), Went::Game, "not even started");
        // Its own verdict on a video counts, whatever came after.
        assert_eq!(judge(Some("card\n1\nits picture is solid green\n"), None), Went::Bad("card".into(), "its picture is solid green".into()));
        // Closed as the PC shuts down.
        assert!([0x4001_0004u32, 0xC000_013A, 0xC000_0142, 0, 1].iter().all(|c| !fell_over(*c as i32)));
        assert!([0xC000_0005u32, 0xC000_0094, 0xC000_0409, 0xE06D_7363].iter().all(|c| fell_over(*c as i32)));
    }

    struct Pc {
        dir: std::path::PathBuf,
        now: Duration,
        tries: Tries,
        /// What was tried, and how that goes for some.
        tried: Vec<String>,
        goes: Vec<(&'static str, Went)>,
    }

    impl Pc {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("ft-card-tries-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Self { dir, now: MINUTE, tries: Tries::default(), tried: vec![], goes: vec![] }
        }

        /// What was tried just now; the app is asked for the card `after` the last time.
        fn go(&mut self, after: Duration) -> (bool, String) {
            self.now += after;
            let (tried, goes) = (&mut self.tried, &mut self.goes);
            tried.clear();
            let over = self.tries.go(&self.dir, CARD, self.now, &mut |what| {
                tried.push(what.into());
                goes.iter().position(|g| g.0 == what).map_or(Went::Well, |i| goes.remove(i).1)
            });
            (over, self.tried.join(" "))
        }

        fn app_starts_again(&mut self) {
            self.tries = Tries::default();
        }

        fn used(&self, what: &str) -> bool {
            !crate::capture::known_unplayable(&self.dir.join(CardStart::file(what)), NOTED)
        }

        /// What the app leaves behind if it is gone as `what` starts.
        fn gone_during(&self, what: &str) {
            std::mem::forget(CardStart::noted(&self.dir, what, NOTED).unwrap());
            CardStart::forget_this_run();
        }
    }

    impl Drop for Pc {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    const ALL: &str = "recording standard clip smaller smaller-card";

    #[test]
    fn a_card_is_tried_once_and_a_crash_counts_at_once() {
        let mut pc = Pc::new("once");
        pc.goes = vec![(STANDARD, Went::Bad(NOTED.into(), "it fell over".into()))];
        assert_eq!(pc.go(MINUTE), (true, ALL.into()));
        assert!(!pc.used(STANDARD) && pc.used(RECORDING) && pc.used(CLIP));
        pc.app_starts_again();
        assert_eq!(pc.go(MINUTE), (true, "".into()));
        assert!(!pc.used(STANDARD));
        // Nothing could be started: next time, then.
        let mut pc = Pc::new("not-started");
        pc.goes = vec![(CLIP, Went::NotTried)];
        assert_eq!(pc.go(MINUTE), (true, ALL.into()));
        assert!(pc.used(CLIP));
        pc.app_starts_again();
        assert_eq!(pc.go(MINUTE), (true, ALL.into()));
    }

    /// The PC was busy, or slept: that is no verdict on the card.
    #[test]
    fn one_that_does_not_end_has_to_do_it_twice_in_a_row() {
        let hung = || (CLIP, Went::Unclear(Some(NOTED.into()), "it never ended".into()));
        let mut pc = Pc::new("unclear");
        pc.goes = vec![hung()];
        assert_eq!(pc.go(MINUTE), (false, "recording standard clip".into()));
        assert!(pc.used(CLIP));
        assert_eq!(pc.go(MINUTE), (false, "".into()), "not at once");
        assert_eq!(pc.go(LATER), (true, "clip smaller smaller-card".into()), "well this time");
        assert!(pc.used(CLIP));
        // Twice in a row.
        let mut pc = Pc::new("unclear-twice");
        pc.goes = vec![hung(), hung()];
        assert!(!pc.go(MINUTE).0);
        assert_eq!(pc.go(LATER), (true, "clip smaller smaller-card".into()));
        assert!(!pc.used(CLIP) && pc.used(SMALLER));
        // A new start of the app begins again; a game in between says nothing either way.
        let mut pc = Pc::new("unclear-start");
        pc.goes = vec![hung(), hung(), (CLIP, Went::Game), hung()];
        assert!(!pc.go(MINUTE).0);
        pc.app_starts_again();
        assert!(!pc.go(MINUTE).0 && pc.used(CLIP));
        assert_eq!(pc.go(LATER), (false, "clip".into()));
        assert!(pc.used(CLIP));
        assert!(pc.go(MINUTE).0 && !pc.used(CLIP));
    }

    /// The power went while a clip started, or the driver really took the app with
    /// it: that one is tried once more, by itself.
    #[test]
    fn what_the_app_was_gone_in_the_middle_of_gets_one_more_chance() {
        let mut pc = Pc::new("left");
        assert!(pc.go(MINUTE).0);
        pc.gone_during(CLIP);
        assert!(!pc.used(CLIP), "not before it was tried");
        pc.app_starts_again();
        assert_eq!(pc.go(MINUTE), (true, "clip".into()));
        assert!(pc.used(CLIP));
        // Again: now it's believed, and nothing is tried.
        pc.gone_during(CLIP);
        pc.app_starts_again();
        assert_eq!(pc.go(MINUTE), (true, "".into()));
        assert!(!pc.used(CLIP) && pc.used(RECORDING));
        pc.app_starts_again();
        assert_eq!(pc.go(MINUTE), (true, "".into()));
        assert!(!pc.used(CLIP));
        // It falls over there too: believed at once.
        pc.gone_during(RECORDING);
        pc.goes = vec![(RECORDING, Went::Bad(NOTED.into(), "it fell over".into()))];
        pc.app_starts_again();
        assert_eq!(pc.go(MINUTE), (true, "recording".into()));
        assert!(!pc.used(RECORDING));
        pc.app_starts_again();
        assert_eq!(pc.go(MINUTE), (true, "".into()));
        // A video that didn't play is a verdict, not a bad moment.
        remember_unplayable(&pc.dir.join(CardStart::file(SMALLER)), NOTED, "its picture is solid green");
        pc.app_starts_again();
        assert_eq!(pc.go(MINUTE), (true, "".into()));
        assert!(!pc.used(SMALLER));
    }

    #[test]
    fn only_the_app_itself_can_ask_for_it() {
        let of = |args: &[&str], ours: bool| thing(std::iter::once("app.exe").chain(args.iter().copied()).map(String::from), || ours);
        assert_eq!(of(&[ARG, CLIP], true).as_deref(), Some(CLIP));
        assert_eq!(of(&[ARG, CLIP], false), None);
        for args in [&["--with-game"][..], &[ARG], &["--with-game", ARG, CLIP], &[ARG, "format"], &[ARG, CLIP, "more"], &[]] {
            assert_eq!(of(args, true), None, "{args:?}");
        }
        assert_eq!(thing([ARG.to_string(), CLIP.into()], || true), None, "that's the program's own name");
        assert!(ready(), "without the app nothing is tried");
        // This test wasn't started by a copy of itself; what it starts was.
        assert!(!by_itself());
        assert_eq!(stand_in("started_by_a_copy_of_itself").status().unwrap().code(), Some(77));
    }

    /// This program once more, doing one of the parts below.
    fn stand_in(part: &str) -> Command {
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args(["--exact", &format!("cardtry::tests::{part}"), "--ignored", "--nocapture"]).env("FT_STAND_IN", part);
        c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        c
    }

    fn is_stand_in(part: &str) -> bool {
        std::env::var("FT_STAND_IN").is_ok_and(|p| p == part)
    }

    #[test]
    #[ignore = "a part of the test above"]
    fn started_by_a_copy_of_itself() {
        if is_stand_in("started_by_a_copy_of_itself") {
            std::process::exit(if by_itself() { 77 } else { 78 });
        }
    }

    #[test]
    #[ignore = "a part of the test below"]
    fn hangs_for_ever() {
        if is_stand_in("hangs_for_ever") {
            end_after(Duration::from_millis(500));
            std::thread::sleep(Duration::from_secs(120));
        }
    }

    #[test]
    fn it_ends_itself_after_a_while() {
        let t = Instant::now();
        assert_eq!(stand_in("hangs_for_ever").status().unwrap().code(), Some(1));
        assert!(t.elapsed() < Duration::from_secs(30), "{:?}", t.elapsed());
        assert!(BY_ITSELF > AT_MOST, "the app is first, and says what happened");
    }

    #[test]
    #[ignore = "a part of the test below"]
    fn an_app_that_tries_its_card() {
        if is_stand_in("an_app_that_tries_its_card") {
            use std::os::windows::process::CommandExt;
            let mut c = Command::new("cmd");
            c.raw_arg(format!("/c ping -n 120 127.0.0.1 > \"{}\"", std::env::var("FT_HELD").unwrap()));
            run(c, CLIP, Duration::from_secs(120), &AtomicBool::new(false));
        }
    }

    /// The app is ended in the middle of a try, the hard way: what it had
    /// started is gone with it. That holds a file open for as long as it runs.
    #[test]
    fn what_it_started_ends_with_the_app() {
        let held = std::env::temp_dir().join(format!("ft-card-held-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&held);
        let mut app = stand_in("an_app_that_tries_its_card").env("FT_HELD", &held).spawn().unwrap();
        let t = Instant::now();
        while !std::fs::metadata(&held).is_ok_and(|m| m.len() > 0) {
            assert!(t.elapsed() < Duration::from_secs(60), "it never started");
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(std::fs::remove_file(&held).is_err(), "still held open");
        app.kill().unwrap();
        app.wait().unwrap();
        let t = Instant::now();
        while std::fs::remove_file(&held).is_err() {
            assert!(t.elapsed() < Duration::from_secs(10), "it outlived the app");
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = std::fs::remove_dir_all(std::env::temp_dir().join(format!("{FOLDER}{}-{CLIP}", app.id())));
    }

    /// Closed in the middle of a try, the app left what was made there forever.
    #[test]
    fn what_a_closed_app_left_of_a_try_is_cleared_at_the_next_start() {
        let temp = std::env::temp_dir().join(format!("ft-card-left-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp);
        let folder = |name: String| {
            let d = temp.join(name);
            std::fs::create_dir_all(d.join("in")).unwrap();
            std::fs::write(d.join("in").join("a.mp4"), "video").unwrap();
            d
        };
        let tries = [CLIP, SMALLER_CARD].map(|what| folder(format!("{FOLDER}4711-{what}")));
        let others = [folder(format!("{FOLDER}of-mine")), folder("something-else".into())];
        let there = |d: &std::path::PathBuf| d.join("in").join("a.mp4").exists();
        clear_left(&temp, Duration::from_secs(3600), a_try);
        assert!(tries.iter().all(there), "one of just now may still go on");
        std::thread::sleep(Duration::from_millis(50));
        clear_left(&temp, Duration::from_millis(20), a_try);
        assert!(!tries.iter().any(|d| d.exists()) && others.iter().all(there));
        let _ = std::fs::remove_dir_all(&temp);
    }

    /// Each update left 8 MB there for good.
    #[test]
    fn the_installers_of_past_updates_go() {
        let temp = std::env::temp_dir().join(format!("ft-installers-left-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp);
        let (app, inside) = (crate::identity::APP_NAME, |d: &std::path::PathBuf| d.join("installer.exe"));
        let folder = |name: String| {
            let d = temp.join(name);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(inside(&d), "installer").unwrap();
            d
        };
        let ours = ["0.5.0-updater-9T19eg", "0.10.2-updater-tudFtm"].map(|n| folder(format!("{app}-{n}")));
        let others = [format!("{app}-0.5.0-updater-9T19eg-mine"), format!("{app}-new-updater-9T19eg"), format!("My {app}-0.5.0-updater-9T19eg"), "Another App-0.5.0-updater-9T19eg".into(), format!("{app}-0.5.0")].map(folder);
        // One with the right name that is a link to somebody's folder.
        let link = temp.join(format!("{app}-0.4.1-updater-aaaaaa"));
        let made = Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&others[0]).output().unwrap();
        assert!(made.status.success() && inside(&link).exists());
        clear_left(&temp, Duration::from_secs(24 * 3600), an_installer);
        assert!(ours.iter().all(|d| inside(d).exists()), "the one of today may still run");
        std::thread::sleep(Duration::from_millis(50));
        clear_left(&temp, Duration::from_millis(20), an_installer);
        assert!(!ours.iter().any(|d| d.exists()) && others.iter().all(|d| inside(d).exists()) && inside(&link).exists());
        std::fs::remove_dir(&link).unwrap();
        let _ = std::fs::remove_dir_all(&temp);
    }

    #[test]
    fn the_clock_goes_on_while_the_pc_is_awake() {
        let t = awake();
        std::thread::sleep(Duration::from_millis(300));
        let d = awake() - t;
        assert!(d >= Duration::from_millis(250) && d < Duration::from_secs(20), "{d:?}");
    }
}
