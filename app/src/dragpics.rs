//! Small pictures of a whole game, one every two seconds, so the replay's
//! timeline shows what is where and follows the mouse at once: the video itself
//! needs a moment for every jump. Made once a game has been read, never while
//! it's played; about 26 MB for a long ranked game, and gone with its footage.
//!
//! In `drag` in the recordings folder, three files a game: `.mp4`, a film of
//! only whole pictures, ten a second, so picture n is at n/10 s; `.jpg`, all of
//! them as tiles on one sheet; and `.json`, when each was. That one is written
//! last: with it, the game is done.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::{HSTRING, Interface};

use crate::clip::{ALL, VIDEO, attributes, gpu, halves, open, picture_size, read, seek};
use crate::session::Session;
use crate::store::{Store, sanitize_id};

/// Between two pictures: the recordings have a whole picture this often.
const EVERY_MS: i64 = 2_000;
/// Width of the film's pictures, and of the sheet's tiles.
const FILM_W: u32 = 640;
const TILE_W: u32 = 160;
const COLS: u32 = 40;
/// One picture of the film, in 100 ns units.
const FRAME: i64 = 1_000_000;
const FILM_BITS: u32 = 1_400_000;
/// So many of the game's files are gone through side by side: nearly all of it is
/// waiting for the video card, a jump at a time.
const FILES_AT_ONCE: usize = 4;

/// When each picture was, and how the sheet is laid out.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Index {
    pub cols: u32,
    /// A tile's size.
    pub w: u32,
    pub h: u32,
    pub times: Vec<i64>,
    /// Those that show next to nothing: a flash, a black screen.
    #[serde(default)]
    pub plain: Vec<u32>,
    /// The footage they're of: two reports joined into one have more.
    pub files: Vec<String>,
}

/// What the page gets.
#[derive(Debug, Clone, Serialize)]
pub struct Pictures {
    pub film: PathBuf,
    pub sheet: PathBuf,
    #[serde(flatten)]
    pub index: Index,
}

fn dir(store: &Store) -> PathBuf {
    store.root.join("drag")
}

fn path(store: &Store, id: &str, ext: &str) -> PathBuf {
    dir(store).join(format!("{}.{ext}", sanitize_id(id)))
}

fn index(store: &Store, id: &str) -> Option<Index> {
    serde_json::from_slice(&std::fs::read(path(store, id, "json")).ok()?).ok()
}

/// A game's pictures, if they're made and there is footage to go with them.
pub fn of(store: &Store, s: &Session) -> Option<Pictures> {
    let index = index(store, &s.id).filter(|i| !i.times.is_empty() && !s.footage_deleted)?;
    let [film, sheet] = ["mp4", "jpg"].map(|e| path(store, &s.id, e));
    (film.exists() && sheet.exists()).then_some(Pictures { film, sheet, index })
}

fn files(s: &Session) -> Vec<String> {
    s.chunks.iter().map(|c| c.file.clone()).collect()
}

/// Is this a finished, read game whose pictures are still to be made?
pub fn wanted(store: &Store, s: &Session) -> bool {
    s.ended_ms.is_some() && !s.footage_deleted && !s.chunks.is_empty() && !crate::postmatch::pending(s) && index(store, &s.id).is_none_or(|i| i.files != files(s))
}

pub fn remove(store: &Store, id: &str) {
    for ext in ["json", "jpg", "mp4", "jpg.part", "mp4.part"] {
        let _ = std::fs::remove_file(path(store, id, ext));
    }
}

/// At the start: pictures whose game or footage is gone (deleted by a version
/// that doesn't know them), and those left half made. Nothing while a report
/// can't be read.
pub fn prune(store: &Store) {
    let Ok(rd) = std::fs::read_dir(dir(store)) else { return };
    let Ok(ids) = store.whole_reports() else { return };
    let have: std::collections::HashSet<String> = ids.iter().filter(|s| !s.footage_deleted).map(|s| sanitize_id(&s.id)).collect();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some((id, ext)) = name.split_once('.') else { continue };
        if ext.ends_with("part") || (matches!(ext, "json" | "jpg" | "mp4") && !have.contains(id)) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Makes a game's pictures. False: there was nothing to make. An error when
/// `stop` says so; nothing half made stays.
pub fn run(store: &Store, id: &str, stop: &(dyn Fn() -> bool + Sync)) -> Result<bool> {
    if !store.session_path(id).exists() {
        return Ok(false);
    }
    let s = store.load_session(id)?;
    if !wanted(store, &s) {
        return Ok(false);
    }
    let mut chunks: Vec<_> = s.chunks.iter().map(|c| (store.chunk_path(&c.file), c.start_ms, c.end_ms)).filter(|c| c.0.exists()).collect();
    chunks.sort_by_key(|c| c.1);
    if chunks.is_empty() {
        return Ok(false);
    }
    std::fs::create_dir_all(dir(store))?;
    let [film, sheet] = ["mp4.part", "jpg.part"].map(|e| path(store, id, e));
    let t = std::time::Instant::now();
    let res = make(&chunks, &film, &sheet, stop).and_then(|mut index| {
        index.files = files(&s);
        ensure!(!stop(), "stopped");
        // Deleted meanwhile: its pictures don't come back.
        let _lock = store.hold();
        ensure!(store.load_session(id).is_ok_and(|s| !s.footage_deleted), "the game is gone");
        std::fs::rename(&film, path(store, id, "mp4"))?;
        std::fs::rename(&sheet, path(store, id, "jpg"))?;
        std::fs::write(path(store, id, "json"), serde_json::to_vec(&index)?)?;
        let bytes: u64 = ["mp4", "jpg"].iter().filter_map(|e| std::fs::metadata(path(store, id, e)).ok()).map(|m| m.len()).sum();
        log::info!("drag pictures {id}: {} in {:.1} s, {:.1} MB", index.times.len(), t.elapsed().as_secs_f32(), bytes as f64 / 1e6);
        Ok(true)
    });
    if res.is_err() {
        let _ = (std::fs::remove_file(&film), std::fs::remove_file(&sheet));
    }
    res
}

fn make(chunks: &[(PathBuf, i64, i64)], film: &Path, sheet: &Path, stop: &(dyn Fn() -> bool + Sync)) -> Result<Index> {
    crate::health::mf_start()?;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let (w, h) = chunks.iter().find_map(|c| size(&c.0).ok()).context("no video in the footage")?;
    let lines = |width: u32, even: u32| (width * h / w.max(1)).max(2) / even * even;
    let (fw, fh, tw) = (FILM_W, lines(FILM_W, 2), TILE_W);
    let th = lines(tw, 1).min(fh / 4);
    let writer = Film::new(film, fw, fh)?;
    let (mut times, mut tiles) = (Vec::new(), Vec::<Vec<u8>>::new());
    for some in chunks.chunks(FILES_AT_ONCE) {
        let got: Vec<Result<Vec<Small>>> = std::thread::scope(|scope| {
            let each: Vec<_> = some.iter().map(|c| scope.spawn(move || of_file(c, (fw, fh), (tw, th), stop))).collect();
            each.into_iter().map(|t| t.join().unwrap_or_else(|_| bail!("a file's pictures broke off"))).collect()
        });
        for small in got {
            for (ms, nv12, t) in small? {
                writer.add(&nv12, times.len() as i64)?;
                tiles.push(t);
                times.push(ms);
            }
        }
    }
    ensure!(!times.is_empty(), "no picture could be read");
    ensure!(!stop(), "stopped");
    writer.finish()?;
    std::fs::write(sheet, laid_out(&tiles, tw as usize, th as usize)?)?;
    let plain = tiles.iter().enumerate().filter(|(_, t)| even(t)).map(|(n, _)| n as u32).collect();
    Ok(Index { cols: COLS, w: tw, h: th, times, plain, files: vec![] })
}

/// A picture: when it was, small for the film, and as a tile.
type Small = (i64, Vec<u8>, Vec<u8>);

/// One file's pictures. An error only when `stop` says so.
fn of_file((path, start, end): &(PathBuf, i64, i64), (fw, fh): (u32, u32), (tw, th): (u32, u32), stop: &dyn Fn() -> bool) -> Result<Vec<Small>> {
    crate::readahead::low_priority();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let on = |card: Option<&IMFDXGIDeviceManager>, out: &mut Vec<Small>| -> Result<()> {
        let r = scaled(path, (fw, fh), card)?;
        let mut last = -1;
        for k in 0.. {
            ensure!(!stop(), "stopped");
            // A little after it, so rounding never lands on the one before.
            let at = k * EVERY_MS;
            if start + at >= *end || !seek(&r, at + 100)? {
                return Ok(());
            }
            // Footage with fewer whole pictures starts at the one before.
            let (eof, ts, s) = loop {
                let got = read(&r, VIDEO)?;
                if got.0 || got.1 / 10_000 >= at - 500 {
                    break got;
                }
                ensure!(!stop(), "stopped");
            };
            if let Some(s) = s.filter(|_| ts > last) {
                last = ts;
                let nv12 = bytes(&s, fw as usize, fh as usize)?;
                let t = tile(&nv12, fw as usize, fh as usize, tw as usize, th as usize);
                out.push((start + ts / 10_000, nv12, t));
            }
            if eof {
                return Ok(());
            }
        }
        Ok(())
    };
    // On the video card where that works, else on the processor.
    let card = gpu().inspect_err(|e| log::info!("drag pictures without the video card: {e:#}")).ok();
    let mut out = Vec::new();
    if let Err(e) = on(card.as_ref(), &mut out) {
        ensure!(!stop(), "stopped");
        // One file that can't be read leaves a hole, not a game without any.
        log::warn!("drag pictures: {}: {e:#}", path.display());
        if out.is_empty() && card.is_some() {
            let _ = on(None, &mut out).inspect_err(|e| log::warn!("drag pictures, on the processor: {e:#}"));
            ensure!(!stop(), "stopped");
        }
    }
    Ok(out)
}

fn size(path: &Path) -> Result<(u32, u32)> {
    let t = unsafe { open(path, &attributes()?)?.GetNativeMediaType(VIDEO, 0)? };
    picture_size(path, &t)
}

/// A file's pictures, already small.
fn scaled(path: &Path, (w, h): (u32, u32), card: Option<&IMFDXGIDeviceManager>) -> Result<IMFSourceReader> {
    unsafe {
        let a = attributes()?;
        a.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        // Each picture is wanted by itself, right after a jump.
        a.SetUINT32(&MF_LOW_LATENCY, 1)?;
        if let Some(card) = card {
            a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            a.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, card)?;
        }
        let r = open(path, &a)?;
        r.SetStreamSelection(ALL, false)?;
        r.SetStreamSelection(VIDEO, true)?;
        let rate = r.GetNativeMediaType(VIDEO, 0).context("no video in the footage")?.GetUINT64(&MF_MT_FRAME_RATE)?;
        r.SetCurrentMediaType(VIDEO, None, &nv12(w, h, halves(rate))?).context("read the footage small")?;
        Ok(r)
    }
}

fn nv12(w: u32, h: u32, (n, d): (u32, u32)) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64)?;
        t.SetUINT64(&MF_MT_FRAME_RATE, ((n as u64) << 32) | d as u64)?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1 << 32) | 1)?;
        Ok(t)
    }
}

/// A picture's bytes without gaps: all brightness lines, then the colour lines.
fn bytes(s: &IMFSample, w: usize, h: usize) -> Result<Vec<u8>> {
    unsafe {
        let b = s.GetBufferByIndex(0)?;
        let mut out = vec![0; w * h * 3 / 2];
        if let Ok(two) = b.cast::<IMF2DBuffer>() {
            two.ContiguousCopyTo(&mut out).context("copy a picture")?;
            return Ok(out);
        }
        let (mut p, mut n) = (std::ptr::null_mut(), 0u32);
        b.Lock(&mut p, None, Some(&mut n))?;
        let k = (n as usize).min(out.len());
        out[..k].copy_from_slice(std::slice::from_raw_parts(p, k));
        b.Unlock()?;
        Ok(out)
    }
}

/// The film: made on the processor, where every picture can be a whole one on
/// any PC, and which is nothing at this size.
struct Film {
    w: IMFSinkWriter,
    stream: u32,
}

impl Film {
    fn new(out: &Path, w: u32, h: u32) -> Result<Film> {
        unsafe {
            let a = attributes()?;
            // The name says .part, so the kind is said here.
            a.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
            let sink = MFCreateSinkWriterFromURL(&HSTRING::from(out.as_os_str()), None, &a).with_context(|| format!("create {}", out.display()))?;
            let t = nv12(w, h, (10, 1))?;
            t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            t.SetUINT32(&MF_MT_AVG_BITRATE, FILM_BITS)?;
            t.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
            t.SetUINT32(&MF_MT_MAX_KEYFRAME_SPACING, 1)?;
            let stream = sink.AddStream(&t).context("AddStream(film)")?;
            let enc = attributes()?;
            enc.SetUINT32(&CODECAPI_AVEncCommonRateControlMode, eAVEncCommonRateControlMode_UnconstrainedVBR.0 as u32)?;
            enc.SetUINT32(&CODECAPI_AVEncCommonMeanBitRate, FILM_BITS)?;
            enc.SetUINT32(&CODECAPI_AVEncMPVGOPSize, 1)?;
            enc.SetUINT32(&CODECAPI_AVEncMPVDefaultBPictureCount, 0)?;
            sink.SetInputMediaType(stream, &nv12(w, h, (10, 1))?, &enc).context("SetInputMediaType(film)")?;
            sink.BeginWriting()?;
            Ok(Film { w: sink, stream })
        }
    }

    fn add(&self, nv12: &[u8], n: i64) -> Result<()> {
        unsafe {
            let b = MFCreateMemoryBuffer(nv12.len() as u32)?;
            let mut p = std::ptr::null_mut();
            b.Lock(&mut p, None, None)?;
            std::ptr::copy_nonoverlapping(nv12.as_ptr(), p, nv12.len());
            b.Unlock()?;
            b.SetCurrentLength(nv12.len() as u32)?;
            let s = MFCreateSample()?;
            s.AddBuffer(&b)?;
            s.SetSampleTime(n * FRAME)?;
            s.SetSampleDuration(FRAME)?;
            self.w.WriteSample(self.stream, &s).context("write a picture")
        }
    }

    fn finish(self) -> Result<()> {
        unsafe { self.w.Finalize().context("finish the film") }
    }
}

/// A tile of the sheet, as BGRA: each point the average of the ones it stands for.
fn tile(nv12: &[u8], w: usize, h: usize, tw: usize, th: usize) -> Vec<u8> {
    let (kx, ky) = (w / tw, h / th);
    let (light, colour) = nv12.split_at(w * h);
    let mut out = Vec::with_capacity(tw * th * 4);
    for y in 0..th {
        for x in 0..tw {
            let sum: u32 = (0..ky).flat_map(|j| (0..kx).map(move |i| (i, j))).map(|(i, j)| light[(y * ky + j) * w + x * kx + i] as u32).sum();
            let at = (y * ky / 2) * w + (x * kx / 2) * 2;
            let (l, u, v) = (1.164 * (sum as f32 / (kx * ky) as f32 - 16.0), colour[at] as f32 - 128.0, colour[at + 1] as f32 - 128.0);
            out.extend([l + 2.112 * u, l - 0.213 * u - 0.533 * v, l + 1.793 * v].map(|c| c.round().clamp(0.0, 255.0) as u8));
            out.push(255);
        }
    }
    out
}

/// Nearly one brightness all over. Of the 1089 pictures of a real game: nine,
/// seven of them at 7 or less, the two white ones of a flash at 10 and 11; the
/// next lies over 16.
fn even(tile: &[u8]) -> bool {
    let light = tile.chunks_exact(4).map(|p| p[0] as f64 * 0.11 + p[1] as f64 * 0.59 + p[2] as f64 * 0.3);
    let (sum, squares) = light.fold((0.0, 0.0), |(s, q), l| (s + l, q + l * l));
    let n = (tile.len() / 4) as f64;
    squares / n - (sum / n).powi(2) < 14.0 * 14.0
}

/// All tiles as one JPEG, `COLS` in a row.
fn laid_out(tiles: &[Vec<u8>], tw: usize, th: usize) -> Result<Vec<u8>> {
    use windows_capture::encoder::{ImageEncoder, ImageEncoderPixelFormat, ImageFormat};
    let (cols, rows) = (COLS as usize, tiles.len().div_ceil(COLS as usize));
    let line = cols * tw * 4;
    let mut all = vec![0; line * rows * th];
    for (n, t) in tiles.iter().enumerate() {
        for (y, row) in t.chunks_exact(tw * 4).enumerate() {
            let at = (n / cols * th + y) * line + n % cols * tw * 4;
            all[at..at + tw * 4].copy_from_slice(row);
        }
    }
    Ok(ImageEncoder::new(ImageFormat::Jpeg, ImageEncoderPixelFormat::Bgra8)?.encode(&all, (cols * tw) as u32, (rows * th) as u32)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::ChunkRef;
    use crate::shrink::tests::read_game;

    fn game(name: &str) -> (Store, Session) {
        let d = std::env::temp_dir().join(format!("finals_drag_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let st = Store::new(&d).unwrap();
        let mut s = read_game(0);
        // The second piece starts a little after the first ends, as they do.
        s.chunks = [(0, 0), (1, 10_035)].map(|(i, t)| ChunkRef::new(format!("{i}.mp4"), t, t + 10_000)).into();
        st.save_session(&s).unwrap();
        (st, s)
    }
    fn film_it(st: &Store) {
        for i in 0..2 {
            crate::postmatch::unread_tests::video(&st.chunk_path(&format!("{i}.mp4")), 10, 1_000_000, 20);
        }
    }

    #[test]
    fn a_picture_every_two_seconds_each_a_whole_one_and_all_gone_with_the_game() {
        let (st, s) = game("made");
        film_it(&st);
        assert!(wanted(&st, &s) && of(&st, &s).is_none());
        assert!(run(&st, &s.id, &|| false).unwrap());
        let p = of(&st, &s).unwrap();
        let t = &p.index.times;
        assert!((9..=11).contains(&t.len()) && t.windows(2).all(|w| (1_000..=3_000).contains(&(w[1] - w[0]))), "{t:?}");
        assert!(t.iter().any(|t| *t >= 10_035), "none of the second piece");
        // Every picture of the film stands on its own, at n/10 s.
        let r = open(&p.film, &attributes().unwrap()).unwrap();
        let (mut n, mut whole) = (0, 0);
        loop {
            let (end, ts, x) = read(&r, VIDEO).unwrap();
            if let Some(x) = x {
                assert_eq!(ts / 10_000, n * 100);
                whole += unsafe { x.GetUINT32(&MFSampleExtension_CleanPoint) }.unwrap_or(0) as i64;
                n += 1;
            }
            if end {
                break;
            }
        }
        assert_eq!((n, whole), (t.len() as i64, t.len() as i64));
        drop(r);
        // Once is enough, until the game gets more footage (two halves joined).
        assert!(!wanted(&st, &s) && !run(&st, &s.id, &|| false).unwrap());
        let mut more = s.clone();
        more.chunks.push(ChunkRef::new("2.mp4", 30_000, 40_000));
        assert!(wanted(&st, &more));
        st.delete_session(&s.id).unwrap();
        assert_eq!(std::fs::read_dir(dir(&st)).unwrap().count(), 0, "something of it stayed");
        let _ = std::fs::remove_dir_all(&st.root);
    }

    #[test]
    fn stopped_or_deleted_meanwhile_leaves_nothing() {
        let (st, s) = game("stopped");
        film_it(&st);
        let asked = std::sync::atomic::AtomicU32::new(0);
        let third = || asked.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 3;
        assert!(run(&st, &s.id, &third).is_err());
        assert_eq!(std::fs::read_dir(dir(&st)).unwrap().count(), 0);
        assert!(wanted(&st, &s), "it's made later");
        // The game goes while its pictures are made.
        let gone = || {
            let _ = std::fs::remove_file(st.session_path(&s.id));
            false
        };
        assert!(run(&st, &s.id, &gone).is_err());
        assert_eq!(std::fs::read_dir(dir(&st)).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&st.root);
    }

    #[test]
    fn pictures_without_a_game_are_cleared_at_the_start() {
        let (st, s) = game("orphans");
        std::fs::create_dir_all(dir(&st)).unwrap();
        for f in [format!("{}.mp4", s.id), format!("{}.mp4.part", s.id), "gone.jpg".into(), "gone.json".into(), "notes.txt".into()] {
            std::fs::write(dir(&st).join(f), b"x").unwrap();
        }
        prune(&st);
        let mut left: Vec<_> = std::fs::read_dir(dir(&st)).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, [format!("{}.mp4", s.id), "notes.txt".into()]);
        let _ = std::fs::remove_dir_all(&st.root);
    }

    #[test]
    fn the_sheet_shows_the_right_colours() {
        // Half red, half blue, as the recordings store them.
        let (w, h) = (640, 360);
        let mut p = vec![0u8; w * h * 3 / 2];
        for y in 0..h {
            for x in 0..w {
                p[y * w + x] = if x < w / 2 { 63 } else { 32 };
            }
        }
        for y in 0..h / 2 {
            for x in 0..w / 2 {
                let (u, v) = if x < w / 4 { (102, 240) } else { (240, 118) };
                (p[w * h + y * w + x * 2], p[w * h + y * w + x * 2 + 1]) = (u, v);
            }
        }
        let t = tile(&p, w, h, 160, 90);
        assert_eq!(t.len(), 160 * 90 * 4);
        let (red, blue) = (&t[..4], &t[159 * 4..160 * 4]);
        assert!(red[2] > 245 && red[0] < 10 && red[1] < 10, "{red:?}");
        assert!(blue[0] > 245 && blue[2] < 10 && blue[1] < 10, "{blue:?}");
        // A flash with the HUD still faintly on it says nothing; this does.
        let flash: Vec<u8> = (0..160 * 90).flat_map(|i| if i % 50 == 0 { [180, 180, 180, 255] } else { [254, 254, 254, 255] }).collect();
        assert!(even(&flash) && !even(&t));
    }

    /// Makes a real game's pictures in a folder of its own: `DRAG_IN=<recordings
    /// folder> DRAG_ID=<game> DRAG_OUT=<folder> cargo test --release --lib --
    /// --ignored a_real_game`. Only reads the first folder.
    #[test]
    #[ignore]
    fn a_real_game() {
        let [from, id, out] = ["DRAG_IN", "DRAG_ID", "DRAG_OUT"].map(|k| std::env::var(k).unwrap());
        crate::logging::init(None);
        let st = Store { root: from.into() };
        let s = st.load_session(&id).unwrap();
        let chunks: Vec<_> = s.chunks.iter().map(|c| (st.chunk_path(&c.file), c.start_ms, c.end_ms)).filter(|c| c.0.exists()).collect();
        let [film, sheet, json] = ["mp4", "jpg", "json"].map(|e| Path::new(&out).join(format!("{id}.{e}")));
        let t = std::time::Instant::now();
        let index = make(&chunks, &film, &sheet, &|| false).unwrap();
        println!("{} pictures in {:.1?}, {} + {} bytes", index.times.len(), t.elapsed(), std::fs::metadata(&film).unwrap().len(), std::fs::metadata(&sheet).unwrap().len());
        std::fs::write(json, serde_json::to_vec(&index).unwrap()).unwrap();
    }
}
