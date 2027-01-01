//! Cut a clip out of a game's footage: the frames and sound between two
//! moments, written as one new MP4. Unlike `export` this re-encodes, so a clip
//! starts on the exact frame picked and can be made to fit Discord's limit.
//!
//! The clip's own clock starts at 0 and gaps between chunks are closed up,
//! as in an exported game.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};

use anyhow::{Context, Result, anyhow, bail};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory1};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::core::{GUID, HSTRING, Interface};

use crate::clipshow::{Seams, Show, again, colour};
use crate::encoder::{AUDIO_BLOCK, AUDIO_RATE};
use crate::encoder_hw::{audio_type, write_audio};
use crate::film::Plan;
use crate::session::Session;
use crate::tracks::soft_limit;

/// Discord takes 20 MB from a free account (since August 2026).
pub const DISCORD_LIMIT: u64 = 20_000_000;
/// What a Discord clip is made to: a little under, for the file's own index.
const DISCORD_AIM: u64 = 19_500_000;
/// Longest clip made for Discord.
pub const DISCORD_MAX_MS: i64 = 60_000;
pub const MIN_MS: i64 = 500;
const INDEX_FIRST_MAX: u64 = 500_000_000;
/// Below this a 1080p picture at 30 frames a second breaks up in fast fights;
/// other sizes and rates need it in proportion to their pixels.
const FULL_HD_MIN_BITRATE: f64 = 5_000_000.0;
/// AAC rates Windows' encoder takes, in bytes per second.
const DISCORD_AAC: u32 = 16_000;
pub(crate) const FULL_AAC: u32 = 20_000;

/// 100 ns units per millisecond.
const MS: i64 = 10_000;

/// A stretch of one footage file, in ms from the file's start.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub path: PathBuf,
    pub from_ms: i64,
    pub to_ms: i64,
    /// Separate tracks to mix in place of the file's own sound: (file, level).
    pub tracks: Vec<(PathBuf, f32)>,
    /// It goes on from the end of the file before it, and into the next one.
    pub joined: (bool, bool),
}

impl Part {
    pub(crate) fn len_ms(&self) -> i64 {
        self.to_ms - self.from_ms
    }
}

/// The stretches of footage between two moments, from (file, start, end) chunks.
pub fn parts(chunks: &[(PathBuf, i64, i64)], from_ms: i64, to_ms: i64) -> Vec<Part> {
    let mut c: Vec<_> = chunks.iter().filter(|(_, s, e)| *e > from_ms && *s < to_ms).collect();
    c.sort_by_key(|(_, s, _)| *s);
    // The recorder starts the next file at once; after a longer time it's a jump.
    let joined = |a: Option<&&(PathBuf, i64, i64)>, b: Option<&&(PathBuf, i64, i64)>| a.zip(b).is_some_and(|(a, b)| b.1 - a.2 < 500);
    let part = |(i, (p, s, e)): (usize, &&(PathBuf, i64, i64))| Part {
        path: p.clone(),
        from_ms: from_ms.max(*s) - s,
        to_ms: to_ms.min(*e) - s,
        tracks: vec![],
        joined: (i > 0 && joined(c.get(i - 1), c.get(i)), joined(c.get(i), c.get(i + 1))),
    };
    c.iter().enumerate().map(part).collect()
}

/// A file's separate tracks to mix, and how loud each goes in. One that is to
/// stay out is named too, also where its file is missing: `sound` then knows
/// that the video's own sound, which has it, can't stand in. None of them were
/// recorded: empty, and the video's own sound goes in.
pub fn tracks(store: &crate::store::Store, file: &str, levels: &std::collections::HashMap<&'static str, f32>) -> Vec<(PathBuf, f32)> {
    if store.chunk_tracks(file).is_empty() {
        return Vec::new();
    }
    let of = |t: &crate::tracks::Track| (store.chunk_path(&crate::tracks::side_file(file, *t)), levels.get(t.key()).copied().unwrap_or(1.0));
    crate::tracks::SIDE.iter().map(of).filter(|(p, level)| *level == 0.0 || p.exists()).collect()
}

/// A game's footage from `from_ms` to `to_ms`, with the tracks to mix. `levels`:
/// the sliders of the separate ones, unless they're all in the middle.
/// `everything`: the player asked for all that was heard. Without that a file
/// whose one sound is all of the PC's is silent: friends and music are in it.
pub fn footage(store: &crate::store::Store, s: &crate::session::Session, (from_ms, to_ms): (i64, i64), levels: Option<&std::collections::HashMap<String, f32>>, same_level: bool, everything: bool) -> Vec<Part> {
    let chunks: Vec<_> = s.chunks.iter().map(|c| (store.chunk_path(&c.file), c.start_ms, c.end_ms)).filter(|c| c.0.exists()).collect();
    let mut parts = parts(&chunks, from_ms, to_ms);
    let levels = crate::loudness::levels(s, same_level, levels);
    for p in &mut parts {
        let file = p.path.file_name().unwrap_or_default().to_string_lossy();
        if !everything && s.chunks.iter().any(|c| c.whole_sound && c.file == file) {
            p.tracks = vec![(p.path.clone(), 0.0)];
        } else if let Some(levels) = &levels {
            p.tracks = tracks(store, &file, levels);
        }
    }
    parts
}

/// Video bits per second that make a clip this long come out at Discord's size.
pub fn discord_bitrate(len_ms: i64, source: u32) -> u32 {
    let secs = len_ms.max(1) as f64 / 1000.0;
    let total = DISCORD_AIM as f64 * 8.0 / secs;
    ((total - DISCORD_AAC as f64 * 8.0) * 0.99).clamp(500_000.0, source as f64) as u32
}

/// Picture size for a bitrate: the largest of the recording's own, 1080 and
/// 720 lines that the bits are enough for.
pub fn picture(w: u32, h: u32, fps: f64, bitrate: u32) -> (u32, u32) {
    let sized = |lines: u32| if h <= lines { (w, h) } else { ((w * lines / h) & !1, lines) };
    let enough = |(w, h): (u32, u32)| bitrate as f64 >= FULL_HD_MIN_BITRATE * (w * h) as f64 * fps / (1920.0 * 1080.0 * 30.0);
    [(w, h), sized(1080)].into_iter().find(|s| enough(*s)).unwrap_or_else(|| sized(720))
}

/// File name for a clip: the map, and when the moment happened.
pub fn clip_name(s: &Session, from_ms: i64) -> String {
    let mut at = s.clone();
    at.started_ms = from_ms;
    at.mode = Some("Clip".into());
    crate::export::export_name(&at)
}

/// Removes from the clips folder what a clip leaves that the app was killed in
/// the middle of. Only the app's own: "Clip - ..." and "Montage - ...".
pub fn remove_unfinished(dir: &Path) {
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        // The second by `index_first`.
        let part = name.ends_with(".part.mp4") || name.ends_with(".part.front.mp4");
        if part && (name.starts_with("Clip - ") || name.starts_with("Montage - ")) {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

/// Waits while a game is in play, telling `paused` when the wait starts and
/// ends. True if the clip was stopped.
pub fn hold(in_play: &dyn Fn() -> bool, stop: &dyn Fn() -> bool, paused: &dyn Fn(bool)) -> bool {
    if in_play() && !stop() {
        let _still = crate::waits::still();
        paused(true);
        while in_play() && !stop() {
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        paused(false);
    }
    stop()
}

/// Footage made smaller (`shrink`) is encoded a third time here: with twice its
/// bits, so the clip looks as it does, but no more than a recording at 1080p has.
/// `clipBits` in ui/clip.js says the same, to tell how big a clip gets.
fn own_bits(bits: u32, smaller: bool) -> u32 {
    if smaller { bits.max(2 * bits.min(8_000_000)) } else { bits }
}

/// What a video of these files is made as: the largest picture, the smoothest
/// and the most bits that one of them has. A game can be of two sizes (see
/// `shrink`), and the small one may come first.
///
/// It has the shape of the first one, as in Watch: a wide one among others goes
/// into it whole, with black over and under it.
fn largest(files: Vec<Source>) -> Option<Source> {
    files.into_iter().reduce(|a, b| {
        let alike = (b.w as f64 * a.h as f64 / (b.h as f64 * a.w as f64) - 1.0).abs() < 0.02;
        let (big, fast) = (if alike && b.w * b.h > a.w * a.h { &b } else { &a }, if b.fps.0 as u64 * a.fps.1 as u64 > a.fps.0 as u64 * b.fps.1 as u64 { &b } else { &a });
        Source { w: big.w, h: big.h, fps: fast.fps, bitrate: a.bitrate.max(b.bitrate) }
    })
}

/// Writes the clip. `cancel` is asked before anything is opened and before
/// every frame, and may take its time to answer (`hold`). For Discord the finished file is measured, and made again
/// a little smaller if the encoder spent more than it was given.
pub fn make(parts: &[Part], out: &Path, discord: bool, progress: &mut dyn FnMut(f32), cancel: &dyn Fn() -> bool) -> Result<()> {
    make_with(&Show::only(parts), out, discord, progress, cancel)
}

/// The same with the game's own show around the play. It takes its share of
/// Discord's size; how much of it there is room for, ui/clip.js knows.
pub fn make_with(show: &Show, out: &Path, discord: bool, progress: &mut dyn FnMut(f32), cancel: &dyn Fn() -> bool) -> Result<()> {
    let play = &show.play;
    let main = play.iter().map(Part::len_ms).sum::<i64>();
    if play.is_empty() || main < MIN_MS {
        bail!("there's no footage in that part of the game");
    }
    if discord && main > DISCORD_MAX_MS + 50 {
        bail!("a Discord clip can be at most a minute long");
    }
    let parts = [&show.before[..], play, &show.after].concat();
    make_of(&parts, play, show.cover.as_ref(), || Seams::read(show), out, discord, progress, cancel)
}

/// The montage of the Highlights page (ui/film.js), made the same way.
pub fn make_film(film: &Plan, out: &Path, discord: bool, progress: &mut dyn FnMut(f32), cancel: &dyn Fn() -> bool) -> Result<()> {
    let parts = film.parts();
    make_of(&parts, &parts, film.cover().as_ref(), || film.seams(), out, discord, progress, cancel)
}

/// Whether there is room for it beside `out`, asked before it's begun.
pub fn film_room(film: &Plan, out: &Path) -> Result<()> {
    crate::health::mf_start()?;
    crate::export::room_for(out, room(about_bytes(&film.parts())?))
}

/// Whether a finished montage of so many bytes has to be made once more: too big for Discord,
/// or without the picture Discord shows of it, which would be black.
fn made_again(discord: bool, bytes: u64, cover: bool) -> bool {
    discord && (cover || bytes > DISCORD_LIMIT)
}

/// A finished montage once more: as it is, or for Discord, where one that is small enough
/// stays as it is too unless it gets a picture to show. `cover`: the ms of it that Discord is
/// to show. A small one keeps its size and all its bits then, as far as they fit.
pub fn film_again(film: &Path, cover: Option<i64>, out: &Path, discord: bool, progress: &mut dyn FnMut(f32), cancel: &dyn Fn() -> bool) -> Result<()> {
    if cancel() {
        bail!("cancelled");
    }
    let bytes = std::fs::metadata(film)?.len();
    let to_ms = if discord { length_ms(film) } else { None };
    let cover = cover.filter(|ms| to_ms.is_some_and(|to| (0..to).contains(ms)));
    if made_again(discord, bytes, cover.is_some()) {
        let to_ms = to_ms.context("this video can't be read")?;
        let all = [Part { path: film.into(), from_ms: 0, to_ms, tracks: vec![], joined: (false, false) }];
        let cover = cover.map(|from_ms| Part { from_ms, ..all[0].clone() });
        return make_of(&all, &all, cover.as_ref(), || Seams::read(&Show::only(&all)), out, true, progress, cancel);
    }
    crate::export::room_for(out, bytes)?;
    let tmp = out.with_extension("part.mp4");
    let res = std::fs::copy(film, &tmp).and_then(|_| std::fs::rename(&tmp, out));
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    progress(1.0);
    res.with_context(|| format!("save {}", out.display()))
}

/// Putting the index in front takes a second copy for a moment.
fn room(bytes: u64) -> u64 {
    if bytes < INDEX_FIRST_MAX { bytes * 2 } else { bytes }
}

/// What a video of these parts is made as.
fn made_as(like: &[Part]) -> Result<Source> {
    let own = |p: &Part| source(&p.path).map(|s| Source { bitrate: own_bits(s.bitrate, crate::shrink::saved_before(&p.path)), ..s });
    largest(like.iter().map(own).collect::<Result<_>>()?).context("no footage")
}

/// How big `len` ms of it get in full quality.
fn full_bytes(src: &Source, len: i64) -> u64 {
    (src.bitrate as u64 / 8 + FULL_AAC as u64) * len as u64 / 1000
}

/// About how big `make` gets a video of these parts, for whoever asks before it's made.
pub(crate) fn about_bytes(parts: &[Part]) -> Result<u64> {
    Ok(full_bytes(&made_as(parts)?, parts.iter().map(Part::len_ms).sum()))
}

/// `like`: the parts whose picture it is made as. `cover`: see `Job`, only for
/// Discord. `seams` is only asked for when it may start.
#[allow(clippy::too_many_arguments)]
fn make_of(parts: &[Part], like: &[Part], cover: Option<&Part>, seams: impl FnOnce() -> Result<Seams>, out: &Path, discord: bool, progress: &mut dyn FnMut(f32), cancel: &dyn Fn() -> bool) -> Result<()> {
    let len = parts.iter().map(Part::len_ms).sum::<i64>();
    // Before the first encoder too: one started now would compete with the
    // recorder's own.
    if cancel() {
        bail!("cancelled");
    }
    let _waits = crate::waits::short();
    crate::health::mf_start()?;
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    let seams = seams()?;
    let src = made_as(like)?;
    let bytes = if discord { DISCORD_LIMIT } else { full_bytes(&src, len) };
    crate::export::room_for(out, room(bytes))?;
    let tmp = out.with_extension("part.mp4");
    let res = (|| -> Result<()> {
        let fps = src.fps.0 as f64 / src.fps.1 as f64;
        let own = src.bitrate;
        let mut bitrate = if discord { discord_bitrate(len, own) } else { own };
        // With all the bits of the recording there is nothing to save by shrinking.
        let size = if discord && bitrate < own { picture(src.w, src.h, fps, bitrate) } else { (src.w, src.h) };
        let aac = if discord { DISCORD_AAC } else { FULL_AAC };
        for _ in 0..3 {
            let job = Job { size, fps: src.fps, bitrate, aac, seams: &seams, cover: cover.filter(|_| discord) };
            card_or_processor(&tmp, len, &CARD, cancel, &mut |on_gpu| write(parts, &tmp, &job, len, on_gpu, progress, cancel))?;
            let bytes = std::fs::metadata(&tmp)?.len();
            log::info!("clip: {len} ms, {}x{}, {bitrate} bps, {bytes} bytes", size.0, size.1);
            if !discord || bytes <= DISCORD_LIMIT {
                return Ok(());
            }
            bitrate = (bitrate as f64 * DISCORD_AIM as f64 / bytes as f64 * 0.98) as u32;
        }
        bail!("couldn't get the clip under Discord's limit")
    })();
    let res = res.and_then(|()| {
        // A clip plays without it too.
        index_first(&tmp).unwrap_or_else(|e| log::warn!("clip: its index stays at the end: {e:#}"));
        std::fs::rename(&tmp, out).with_context(|| format!("save {}", out.display()))
    });
    match res {
        Ok(()) => {
            progress(1.0);
            Ok(())
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// Windows writes a video's index after the picture and sound, once it's known.
/// Whoever plays it over the internet, as Discord does, then has to go to the
/// end first: it's put in front, and nothing else changes.
fn index_first(path: &Path) -> Result<()> {
    // A whole game isn't sent to anyone like this, and is too much to hold.
    if std::fs::metadata(path)?.len() > INDEX_FIRST_MAX {
        return Ok(());
    }
    let file = std::fs::read(path)?;
    let boxes = boxes(&file)?;
    let at = |name: &[u8; 4]| boxes.iter().position(|b| &b.0 == name);
    let (Some(index), Some(data)) = (at(b"moov"), at(b"mdat")) else { bail!("no index or no video in the file") };
    if index < data {
        return Ok(());
    }
    let mut moov = file[boxes[index].1.clone()].to_vec();
    // What comes after the index's new place moves by its length.
    let by = moov.len() as u64;
    move_places(&mut moov, by)?;
    let first = boxes[data].1.start;
    let new = path.with_extension("front.mp4");
    let res = std::fs::write(&new, [&file[..first], &moov, &file[first..boxes[index].1.start], &file[boxes[index].1.end..]].concat());
    let res = res.and_then(|()| std::fs::rename(&new, path));
    if res.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    Ok(res?)
}

pub(crate) type Box4 = ([u8; 4], std::ops::Range<usize>);

/// The boxes of an MP4, one after the other: the name, and where it is.
pub(crate) fn boxes(b: &[u8]) -> Result<Vec<Box4>> {
    let (mut out, mut at) = (Vec::new(), 0usize);
    while at < b.len() {
        let head = b.get(at..at + 8).context("a broken file")?;
        let mut size = u32::from_be_bytes(head[..4].try_into()?) as u64;
        if size == 1 {
            size = u64::from_be_bytes(b.get(at + 8..at + 16).context("a broken file")?.try_into()?);
        } else if size == 0 {
            size = (b.len() - at) as u64;
        }
        let end = usize::try_from(size).ok().and_then(|s| at.checked_add(s)).filter(|&e| size >= 8 && e <= b.len()).context("a broken file")?;
        out.push((head[4..8].try_into()?, at..end));
        at = end;
    }
    Ok(out)
}

/// Whether this is a whole MP4: its boxes end with the file, and one is the
/// index, which is written last.
pub(crate) fn finished(p: &Path) -> bool {
    index_of(p).is_some()
}

/// How long a whole MP4 is, as its index says.
pub(crate) fn length_ms(p: &Path) -> Option<i64> {
    let index = index_of(p)?;
    let head = boxes(&index).ok()?.into_iter().find(|(name, _)| name == b"mvhd")?.1;
    let b = index.get(head)?;
    // Version 1 has long times.
    let (scale, length) = match b.get(8)? {
        0 => (b.get(20..24)?, u32::from_be_bytes(b.get(24..28)?.try_into().ok()?) as u64),
        _ => (b.get(28..32)?, u64::from_be_bytes(b.get(32..40)?.try_into().ok()?)),
    };
    let scale = u32::from_be_bytes(scale.try_into().ok()?) as u64;
    i64::try_from(length.checked_mul(1_000)?.checked_div(scale)?).ok()
}

/// The index of a whole MP4.
fn index_of(p: &Path) -> Option<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let look = || -> std::io::Result<Option<Vec<u8>>> {
        let mut f = std::fs::File::open(p)?;
        let (len, mut at, mut index) = (f.metadata()?.len(), 0u64, None);
        while at < len {
            let mut head = [0u8; 16];
            f.seek(SeekFrom::Start(at))?;
            f.read_exact(&mut head[..8])?;
            let size = match u32::from_be_bytes([head[0], head[1], head[2], head[3]]) {
                0 => len - at,
                1 => {
                    f.read_exact(&mut head[8..])?;
                    u64::from_be_bytes(head[8..].try_into().unwrap())
                }
                n => n as u64,
            };
            if size < 8 {
                return Ok(None);
            }
            if &head[4..8] == b"moov" {
                index = Some((at + 8, size - 8));
            }
            at = at.saturating_add(size);
        }
        let Some((from, size)) = index.filter(|_| at == len) else { return Ok(None) };
        let mut b = Vec::new();
        f.seek(SeekFrom::Start(from))?;
        f.take(size).read_to_end(&mut b)?;
        Ok(Some(b))
    };
    look().ok().flatten()
}

/// Where the pieces of picture and sound lie, all this many bytes further on.
fn move_places(b: &mut [u8], by: u64) -> Result<()> {
    for (name, at) in boxes(b)? {
        let inside = &mut b[at.start + 8..at.end];
        match &name {
            b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" => move_places(inside, by)?,
            // 4 bytes of its own, how many, then the places.
            b"stco" => {
                for p in inside.get_mut(8..).context("a broken index")?.chunks_exact_mut(4) {
                    let to = u32::from_be_bytes((&*p).try_into()?) as u64 + by;
                    p.copy_from_slice(&u32::try_from(to).context("too long a file")?.to_be_bytes());
                }
            }
            b"co64" => {
                for p in inside.get_mut(8..).context("a broken index")?.chunks_exact_mut(8) {
                    let to = u64::from_be_bytes((&*p).try_into()?) + by;
                    p.copy_from_slice(&to.to_be_bytes());
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// What this PC's graphics card makes: not known yet, played (1), or didn't (2),
/// until the app's next start.
static CARD: AtomicU8 = AtomicU8::new(0);

/// Has `make` write the video at `out` on the graphics card, or on the processor
/// where the card can't, or where what it made doesn't play: some cards write
/// such files without any error (see `health`). The first one is looked at.
fn card_or_processor(out: &Path, len_ms: i64, card: &AtomicU8, cancel: &dyn Fn() -> bool, make: &mut dyn FnMut(bool) -> Result<()>) -> Result<()> {
    if card.load(Ordering::Relaxed) != 2 {
        let made = make(true).and_then(|()| {
            if card.load(Ordering::Relaxed) == 0 {
                match crate::health::plays(out, len_ms.max(3_000), None) {
                    crate::health::Plays::Yes => card.store(1, Ordering::Relaxed),
                    crate::health::Plays::Unsure => {}
                    crate::health::Plays::No(why) => {
                        card.store(2, Ordering::Relaxed);
                        bail!("what it made doesn't play: {why}");
                    }
                }
            }
            Ok(())
        });
        match made {
            Ok(()) => return Ok(()),
            Err(e) if cancel() || is_file_trouble(&e) => return Err(e),
            Err(e) => log::warn!("clip on the graphics card failed, using the processor: {e:#}"),
        }
    }
    make(false)
}

/// The disk is full or a file is gone: trying again another way can't help.
fn is_file_trouble(e: &anyhow::Error) -> bool {
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND};
    let codes = [ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND].map(|c| c.to_hresult());
    crate::export::drive_full(e) || e.is::<MixedOnly>() || e.chain().filter_map(|x| x.downcast_ref::<windows::core::Error>()).any(|x| codes.contains(&x.code()))
}

pub(crate) const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
pub(crate) const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
pub(crate) const ALL: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;

struct Source {
    w: u32,
    h: u32,
    fps: (u32, u32),
    bitrate: u32,
}

#[derive(Clone, Copy)]
struct Job<'a> {
    size: (u32, u32),
    fps: (u32, u32),
    bitrate: u32,
    aac: u32,
    seams: &'a Seams,
    /// Discord shows a video's first picture until it's played, and one that comes
    /// out of black has nothing to show: the picture at the start of this part
    /// stands there instead, for that one frame, and then it is black.
    cover: Option<&'a Part>,
}

pub(crate) fn attributes() -> Result<IMFAttributes> {
    let mut a: Option<IMFAttributes> = None;
    unsafe { MFCreateAttributes(&mut a, 4)? };
    a.ok_or_else(|| anyhow!("no attributes"))
}

pub(crate) fn open(path: &Path, attrs: &IMFAttributes) -> Result<IMFSourceReader> {
    unsafe { MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), attrs).with_context(|| format!("open {}", path.display())) }
}

pub(crate) fn halves(v: u64) -> (u32, u32) {
    ((v >> 32) as u32, v as u32)
}

fn pack(v: (u32, u32)) -> u64 {
    ((v.0 as u64) << 32) | v.1 as u64
}

/// The picture a decoder puts out, without the lines that only fill up its
/// last blocks (1080 lines come in 1088). Known once a frame was read.
pub(crate) fn shown(r: &IMFSourceReader) -> Result<(u32, u32)> {
    unsafe {
        let t = r.GetCurrentMediaType(VIDEO)?;
        let mut area = [0u8; 16];
        let at = |i: usize, a: &[u8; 16]| u32::from_le_bytes([a[i], a[i + 1], a[i + 2], a[i + 3]]);
        match t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut area, None) {
            Ok(()) if at(8, &area) > 0 && at(12, &area) > 0 => Ok((at(8, &area), at(12, &area))),
            _ => Ok(halves(t.GetUINT64(&MF_MT_FRAME_SIZE)?)),
        }
    }
}

pub(crate) fn is_av1(t: &IMFMediaType) -> bool {
    unsafe { t.GetGUID(&MF_MT_SUBTYPE) }.is_ok_and(|g| g == MFVideoFormat_AV1)
}

/// The size of a file's picture. For AV1 Windows gives it with the filled-up
/// lines, so the file is asked.
pub(crate) fn picture_size(path: &Path, t: &IMFMediaType) -> Result<(u32, u32)> {
    if !is_av1(t) {
        return Ok(halves(unsafe { t.GetUINT64(&MF_MT_FRAME_SIZE)? }));
    }
    crate::shrink::said_size(path)
}

/// Has the video given as `t`. Not every PC can take AV1 apart: a game saved on
/// another one, say, or before a new video card.
pub(crate) fn show_as(r: &IMFSourceReader, t: &IMFMediaType) -> Result<()> {
    unsafe {
        r.SetCurrentMediaType(VIDEO, None, t).with_context(|| match r.GetNativeMediaType(VIDEO, 0) {
            Ok(t) if is_av1(&t) => "this game is saved as AV1, and Windows can't open that here. The free AV1 Video Extension from the Microsoft Store fixes it",
            _ => "read the footage at the clip's size",
        })
    }
}

fn source(path: &Path) -> Result<Source> {
    unsafe {
        let t = open(path, &attributes()?)?.GetNativeMediaType(VIDEO, 0).context("no video in the footage")?;
        let (w, h) = picture_size(path, &t)?;
        let fps = t.GetUINT64(&MF_MT_FRAME_RATE).map(halves).ok().filter(|f| f.0 > 0 && f.1 > 0).unwrap_or((30, 1));
        let bitrate = t.GetUINT32(&MF_MT_AVG_BITRATE).ok().filter(|b| *b > 500_000).unwrap_or(16_000_000);
        Ok(Source { w, h, fps, bitrate })
    }
}

/// The graphics device shared by decoding, scaling and encoding.
pub(crate) fn gpu() -> Result<IMFDXGIDeviceManager> {
    Ok(video_card()?.0)
}

/// The card Windows puts first, for video. Test hook: FR_CARD is the number of
/// another one, "warp" (Windows' own drawing, no card at all) or "none".
pub(crate) fn video_card() -> Result<(IMFDXGIDeviceManager, ID3D11Device)> {
    unsafe {
        let (mut adapter, mut kind) = (None::<IDXGIAdapter>, D3D_DRIVER_TYPE_HARDWARE);
        match std::env::var("FR_CARD").as_deref() {
            Ok("none") => bail!("no card (FR_CARD)"),
            Ok("warp") => kind = D3D_DRIVER_TYPE_WARP,
            Ok(n) => (adapter, kind) = (Some(CreateDXGIFactory1::<IDXGIFactory1>()?.EnumAdapters(n.parse()?)?), D3D_DRIVER_TYPE_UNKNOWN),
            Err(_) => {}
        }
        let mut dev: Option<ID3D11Device> = None;
        D3D11CreateDevice(
            adapter.as_ref(),
            kind,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            None,
        )?;
        let dev = dev.ok_or_else(|| anyhow!("no graphics device"))?;
        let _ = dev.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
        let (mut token, mut mgr) = (0u32, None);
        MFCreateDXGIDeviceManager(&mut token, &mut mgr)?;
        let mgr = mgr.ok_or_else(|| anyhow!("no device manager"))?;
        mgr.ResetDevice(&dev, token)?;
        Ok((mgr, dev))
    }
}

fn video_type(sub: &GUID, job: &Job) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, sub)?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, pack(job.size))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pack(job.fps))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack((1, 1)))?;
        Ok(t)
    }
}

pub(crate) fn read(r: &IMFSourceReader, stream: u32) -> Result<(bool, i64, Option<IMFSample>)> {
    let (mut flags, mut ts, mut s) = (0u32, 0i64, None);
    unsafe { r.ReadSample(stream, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut s))? };
    Ok((flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0, ts, s))
}

/// False if the file ends before that point.
pub(crate) fn seek(r: &IMFSourceReader, ms: i64) -> Result<bool> {
    match unsafe { r.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(ms.max(0) * MS)) } {
        Ok(()) => Ok(true),
        Err(e) if e.code() == MF_E_INVALID_POSITION => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// Frames of sound in a ms.
const MS_FRAMES: i64 = AUDIO_RATE as i64 / 1000;

pub(crate) fn frames(ms: i64) -> usize {
    (ms.max(0) * AUDIO_RATE as i64 / 1000) as usize
}

/// Hands out all of a file's sound (16-bit stereo) as it is decoded, until
/// `take` has had enough.
pub(crate) fn each_sound(path: &Path, take: &mut dyn FnMut(&[u8]) -> bool) -> Result<()> {
    // Called on any thread: one that never played anything has no decoder yet.
    crate::health::mf_start()?;
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    let r = open(path, &attributes()?)?;
    unsafe {
        r.SetStreamSelection(ALL, false)?;
        r.SetStreamSelection(AUDIO, true)?;
        r.SetCurrentMediaType(AUDIO, None, &audio_type(&MFAudioFormat_PCM, AUDIO_RATE * AUDIO_BLOCK)?)?;
    }
    loop {
        let (end, _, s) = read(&r, AUDIO)?;
        if let Some(s) = s {
            let more = unsafe {
                let b = s.ConvertToContiguousBuffer()?;
                let (mut p, mut n) = (std::ptr::null_mut(), 0u32);
                b.Lock(&mut p, None, Some(&mut n))?;
                let more = take(std::slice::from_raw_parts(p, n as usize));
                b.Unlock()?;
                more
            };
            if !more {
                return Ok(());
            }
        }
        if end {
            return Ok(());
        }
    }
}

/// How loud a stretch of a sound file is on the whole (RMS, in dB of the loudest
/// there can be). None: nothing is heard in it.
pub fn loud(path: &Path, from_ms: i64, to_ms: i64) -> Result<Option<f32>> {
    crate::health::mf_start()?;
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    let mut mix = vec![0f32; frames(to_ms - from_ms) * 2];
    add_sound(path, from_ms, to_ms, 1.0, &mut mix)?;
    Ok(rms(&mix))
}

fn rms(mix: &[f32]) -> Option<f32> {
    let all = mix.iter().map(|v| (*v as f64 / 32768.0).powi(2)).sum::<f64>() / mix.len().max(1) as f64;
    (all > 1e-9).then(|| 10.0 * all.log10() as f32)
}

/// Adds one file's sound between two moments onto `mix` (stereo, one value
/// per channel). Silence stays where the file has none. Where in `mix` the file
/// ended (in frames), if it did.
fn add_sound(path: &Path, from_ms: i64, to_ms: i64, level: f32, mix: &mut [f32]) -> Result<Option<i64>> {
    let r = open(path, &attributes()?)?;
    unsafe {
        r.SetStreamSelection(ALL, false)?;
        if r.SetStreamSelection(AUDIO, true).is_err() {
            return Ok(None); // recorded without sound
        }
        r.SetCurrentMediaType(AUDIO, None, &audio_type(&MFAudioFormat_PCM, AUDIO_RATE * AUDIO_BLOCK)?)?;
    }
    // A decoder's first packet after a jump is incomplete, so start early.
    if !seek(&r, from_ms - 200)? {
        return Ok(None);
    }
    let mut pos: Option<i64> = None;
    loop {
        let (end, ts, s) = read(&r, AUDIO)?;
        if let Some(s) = s {
            // Packets run on from one another: only the first is placed by its time.
            let mut at = pos.unwrap_or_else(|| (ts - from_ms * MS) * AUDIO_RATE as i64 / 10_000_000);
            unsafe {
                let b = s.ConvertToContiguousBuffer()?;
                let (mut p, mut n) = (std::ptr::null_mut(), 0u32);
                b.Lock(&mut p, None, Some(&mut n))?;
                for f in std::slice::from_raw_parts(p, n as usize).chunks_exact(AUDIO_BLOCK as usize) {
                    if at >= 0 && (at as usize) * 2 + 1 < mix.len() {
                        let i = at as usize * 2;
                        mix[i] += i16::from_le_bytes([f[0], f[1]]) as f32 * level;
                        mix[i + 1] += i16::from_le_bytes([f[2], f[3]]) as f32 * level;
                    }
                    at += 1;
                }
                b.Unlock()?;
            }
            pos = Some(at);
            if at >= frames(to_ms - from_ms) as i64 {
                return Ok(None);
            }
        }
        if end {
            return Ok(pos);
        }
    }
}

/// A file's first and last bit of sound is lost in packing it: 10 ms of nothing
/// and a short rise at its start, and up to 20 ms going to nothing at its end.
/// No longer than this; what is silent for longer is silent.
const EDGE_MS: i64 = 30;
/// How much of the file is read around a part to see its edges, and how far its
/// sound can go on past its end: the picture may be a little longer.
const AROUND_MS: i64 = 100;
const PAST_MS: i64 = 50;

/// Adds one track of a part. Where the part goes on from one file to the next, the
/// bit that is lost there is the sound beside it, played back from there.
fn add_track(path: &Path, p: &Part, level: f32, mix: &mut [f32]) -> Result<()> {
    if p.joined == (false, false) {
        return add_sound(path, p.from_ms, p.to_ms, level, mix).map(|_| ());
    }
    let around = frames(AROUND_MS);
    let mut own = vec![0f32; mix.len() + around * 4];
    let end = add_sound(path, p.from_ms - AROUND_MS, p.to_ms + AROUND_MS, 1.0, &mut own)?;
    if p.joined.0 && p.from_ms == 0 {
        mend(&mut own, |k| around as i64 + k, 0);
    }
    if let Some(end) = end.filter(|_| p.joined.1) {
        mend(&mut own, |k| end - 1 - k, frames(PAST_MS) as i64);
    }
    mix.iter_mut().zip(&own[around * 2..]).for_each(|(m, v)| *m += v * level);
    Ok(())
}

/// Fills a file's edge that has no sound with what is beside it, mirrored, and
/// `past` frames beyond it. `at`: the frame so many away from the edge, inwards.
fn mend(own: &mut [f32], at: impl Fn(i64) -> i64, past: i64) {
    let place = |k: i64, own: &[f32]| usize::try_from(at(k) * 2).ok().filter(|i| i + 1 < own.len());
    let loud = |from: i64, to: i64| {
        let of = |k| place(k, own).map_or(0.0, |i| own[i] * own[i] + own[i + 1] * own[i + 1]);
        ((from * MS_FRAMES..to * MS_FRAMES).map(of).sum::<f32>() / ((to - from) * MS_FRAMES) as f32).sqrt()
    };
    let beside = loud(EDGE_MS, EDGE_MS + 25);
    // It is silent there, or has been for longer than an edge is.
    let Some(dead) = (0..EDGE_MS).find(|ms| loud(*ms, ms + 1) > beside / 5.0).filter(|_| beside > 0.0) else { return };
    if dead == 0 && past == 0 {
        return;
    }
    // One more: that one is only partly there.
    let good = (dead + 1) * MS_FRAMES;
    for i in 0..good + past {
        if let (Some(from), Some(to)) = (place(good + i, own), place(good - 1 - i, own)) {
            own.copy_within(from..from + 2, to);
        }
    }
}

/// What is heard next goes on from the `last` frame before it: the step between
/// the two, a click, goes over into it in 3 ms.
pub(crate) fn go_on(last: &[u8], pcm: &mut [u8]) {
    let of = |v: &[u8]| i16::from_le_bytes([v[0], v[1]]) as f32;
    let (long, side) = (frames(3), AUDIO_BLOCK as usize / 2);
    if last.len() < side * 2 || pcm.len() < side * 2 {
        return;
    }
    let step = [0, side].map(|s| of(&last[last.len() - side * 2 + s..]) - of(&pcm[s..]));
    for (i, f) in pcm.chunks_exact_mut(side * 2).take(long).enumerate() {
        for (v, step) in f.chunks_exact_mut(side).zip(step) {
            let left = (1.0 - i as f32 / long as f32).powi(2);
            v.copy_from_slice(&((of(v) + step * left).round().clamp(-32768.0, 32767.0) as i16).to_le_bytes());
        }
    }
}

/// The sound of parts one after the other.
pub(crate) fn sounds(parts: &[Part]) -> Result<Vec<u8>> {
    let mut all = Vec::new();
    for p in parts {
        let mut pcm = sound(p)?;
        if p.joined.0 {
            go_on(&all, &mut pcm);
        }
        all.append(&mut pcm);
    }
    Ok(all)
}

/// A track that was asked for can't be read, and the video's own sound has
/// what was to stay out: better no clip than one with a voice nobody expects.
#[derive(Debug)]
pub(crate) struct MixedOnly;

impl std::fmt::Display for MixedOnly {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("part of the separate sound can't be read. Pick Everything as the sound, and it can still be saved")
    }
}

impl std::error::Error for MixedOnly {}

/// A part's sound as 16-bit stereo, exactly as long as the part.
pub(crate) fn sound(p: &Part) -> Result<Vec<u8>> {
    let mut mix = vec![0f32; frames(p.len_ms()) * 2];
    if p.tracks.is_empty() {
        add_track(&p.path, p, 1.0, &mut mix)?;
    }
    for (f, level) in p.tracks.iter().filter(|t| t.1 > 0.0) {
        if let Err(e) = add_track(f, p, *level, &mut mix) {
            // As in the replay: without all its tracks, the video's own sound,
            // where that holds nothing that is to stay out.
            log::warn!("clip: {}: {e:#}", f.display());
            if p.tracks.iter().any(|t| t.1 == 0.0) {
                return Err(e.context(MixedOnly));
            }
            mix.fill(0.0);
            add_track(&p.path, p, 1.0, &mut mix)?;
            break;
        }
    }
    // Tracks turned up can add up to more than fits.
    if p.tracks.iter().any(|t| t.1 > 1.0) {
        mix.iter_mut().for_each(|v| *v = soft_limit(*v / 32768.0) * 32768.0);
    }
    Ok(mix.into_iter().flat_map(|v| (v.round().clamp(-32768.0, 32767.0) as i16).to_le_bytes()).collect())
}

/// When a frame `at` in a part of `len` is shown: the cuts don't fall on the
/// frames, so one just after the start is the first, and one just before the end
/// is left out. Else two frames come in no time, and that is a jerk.
fn shown_at(at: i64, len: i64, half: i64) -> Option<i64> {
    if at < half { Some(0) } else { (len - at >= half).then_some(at) }
}

fn write(parts: &[Part], out: &Path, job: &Job, len_ms: i64, on_gpu: bool, progress: &mut dyn FnMut(f32), cancel: &dyn Fn() -> bool) -> Result<()> {
    unsafe {
        let t0 = std::time::Instant::now();
        let mut constant = true;
        let (mgr, mut start) = if on_gpu {
            anyhow::ensure!(crate::cardtry::ready(), "the card wasn't tried yet");
            let (mgr, dev) = video_card()?;
            let card = crate::capture::adapter_key(&dev);
            constant = crate::encoder_hw::vendor_of(&dev) != 0x1002;
            (Some(mgr), crate::capture::CardStart::noted(&crate::settings::config_dir(), crate::capture::CLIP, &card)?)
        } else {
            (None, Default::default())
        };
        let t_gpu = t0.elapsed();
        let attrs = attributes()?;
        attrs.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
        if let Some(m) = &mgr {
            attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            attrs.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, m)?;
        }
        let w = crate::video_file::VideoFile::create(out, &attrs)?;
        let gop = (job.fps.0 / job.fps.1).max(1) * 2;
        let vout = video_type(&MFVideoFormat_H264, job)?;
        vout.SetUINT32(&MF_MT_AVG_BITRATE, job.bitrate)?;
        vout.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        vout.SetUINT32(&MF_MT_MAX_KEYFRAME_SPACING, gop)?;
        let vs = w.AddStream(&vout).context("AddStream(h264)")?;
        let enc = attributes()?;
        enc.SetUINT32(&CODECAPI_AVEncCommonMeanBitRate, job.bitrate)?;
        crate::encoder_hw::set_rate(&enc, job.bitrate, constant)?;
        enc.SetUINT32(&CODECAPI_AVEncMPVGOPSize, gop)?;
        // Reordered frames played back jittery in the app (see encoder_hw).
        enc.SetUINT32(&CODECAPI_AVEncMPVDefaultBPictureCount, 0)?;
        let raw = video_type(&MFVideoFormat_NV12, job)?;
        w.SetInputMediaType(vs, &raw, &enc).context("SetInputMediaType(video)")?;
        let aout = audio_type(&MFAudioFormat_AAC, job.aac)?;
        aout.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)?;
        let au = w.AddStream(&aout).context("AddStream(aac)")?;
        let ain = audio_type(&MFAudioFormat_PCM, AUDIO_RATE * AUDIO_BLOCK)?;
        ain.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, AUDIO_BLOCK)?;
        w.SetInputMediaType(au, &ain, None).context("SetInputMediaType(pcm)")?;
        w.begin().context("BeginWriting")?;
        let t_enc = t0.elapsed();

        let frame = 10_000_000i64 * job.fps.1 as i64 / job.fps.0 as i64;
        let total = (len_ms * MS) as f32;
        // A part's pictures from its start on, at the clip's size, and how many a
        // second there are. None: its file ends before that.
        let film = |p: &Part| -> Result<Option<(IMFSourceReader, (u32, u32))>> {
            let attrs = attributes()?;
            attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
            if let Some(m) = &mgr {
                attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
                attrs.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, m)?;
            }
            let r = open(&p.path, &attrs)?;
            r.SetStreamSelection(ALL, false)?;
            r.SetStreamSelection(VIDEO, true)?;
            // At the file's own frame rate, or the reader drops and repeats frames.
            let fps = source(&p.path)?.fps;
            show_as(&r, &video_type(&MFVideoFormat_NV12, &Job { fps, ..*job })?)?;
            Ok(seek(&r, p.from_ms)?.then_some((r, fps)))
        };
        // The first picture from the start of a part on.
        let one = |p: &Part| -> Result<Option<IMFSample>> {
            let Some((r, _)) = film(p)? else { return Ok(None) };
            while let (false, ts, s) = read(&r, VIDEO)? {
                if let Some(s) = s.filter(|_| ts >= p.from_ms * MS) {
                    return Ok(Some(s));
                }
            }
            Ok(None)
        };
        // A clip without it is as good.
        let found = |p| one(p).and_then(|s| s.map(|s| again(&s, job.size)).transpose()).inspect_err(|e| log::warn!("clip: no cover: {e:#}")).ok().flatten();
        let mut cover = job.cover.and_then(found);
        // The doors close in the red that the footage shows them shut in.
        let mut red = None;
        let mut starts = parts.iter().scan(0, |at, p| Some((std::mem::replace(at, *at + p.len_ms()), p)));
        if let Some((_, p)) = starts.find(|x| Some(x.0) == job.seams.shut())
            && let Some(s) = one(p)?
        {
            red = Some(colour(&s, job.size)?);
        }

        let mut sent = 0i64; // audio frames written
        let mut offset = 0i64; // where this part starts in the clip, 100 ns
        let mut last = Vec::new(); // the last of the sound before this part
        let mut shown = None; // the last picture, for as long as it stays
        let mut written = 0;
        for p in parts {
            let Some((r, fps)) = film(p)? else { continue };

            let t_open = t0.elapsed();
            let mut pcm = sound(p)?;
            if p.joined.0 {
                go_on(&last, &mut pcm);
            }
            last = pcm[pcm.len().saturating_sub(AUDIO_BLOCK as usize)..].to_vec();
            job.seams.sound(&mut pcm, sent as usize);
            log::info!("clip start: graphics {t_gpu:?}, encoder {t_enc:?}, footage {t_open:?}, sound {:?}", t0.elapsed());
            let mut pcm = pcm.chunks(AUDIO_RATE as usize / 50 * AUDIO_BLOCK as usize).peekable();
            // Sound goes in alongside the frames, so neither waits for the other.
            let mut sound_to = |until: i64| -> Result<()> {
                while (sent as i128 * 10_000_000 / AUDIO_RATE as i128) < until as i128 {
                    let Some(c) = pcm.next() else { break };
                    let n = c.len() as i64 / AUDIO_BLOCK as i64;
                    write_audio(&w, au, c, sent * 10_000_000 / AUDIO_RATE as i64, n * 10_000_000 / AUDIO_RATE as i64)?;
                    sent += n;
                }
                Ok(())
            };

            let (from, len) = (p.from_ms * MS, p.len_ms() * MS);
            // Half of one of its frames. Only the play: nothing is left out, it stays the file it was.
            let half = if job.seams.plain() { 0 } else { 5_000_000 * fps.1 as i64 / fps.0 as i64 };
            let mut put = |s: IMFSample, at: i64| -> Result<()> {
                let t = offset + at;
                let s = match &shown {
                    Some(l) if job.seams.stays(t as f64 / MS as f64) => again(l, job.size)?,
                    _ => s,
                };
                shown = job.seams.stays(f64::INFINITY).then(|| s.clone());
                let s = match cover.take() {
                    Some(c) => c,
                    None => job.seams.picture(s, t as f64 / MS as f64, job.size, red)?,
                };
                s.SetSampleTime(t)?;
                s.SetSampleDuration(frame.min(len - at))?;
                sound_to(t)?;
                w.WriteSample(vs, &s).context("write a frame")?;
                written += 1;
                if written == crate::capture::STARTED {
                    start.over();
                }
                progress((t as f32 / total).min(0.99));
                Ok(())
            };
            // The frame on screen at the start point: the last one from before it.
            let mut first: Option<IMFSample> = None;
            loop {
                if cancel() {
                    bail!("cancelled");
                }
                let (end, ts, s) = read(&r, VIDEO)?;
                if s.is_some() && ts <= from {
                    first = s;
                } else {
                    let at = s.as_ref().and_then(|_| shown_at(ts - from, len, half));
                    // One that comes right after the start is the start.
                    if let Some(f) = first.take().filter(|_| at != Some(0)) {
                        put(f, 0)?;
                    }
                    if ts - from >= len {
                        break;
                    }
                    if let (Some(s), Some(at)) = (s, at) {
                        put(s, at)?;
                    }
                }
                if end {
                    if let Some(f) = first.take() {
                        put(f, 0)?;
                    }
                    break;
                }
            }
            offset += len;
            sound_to(i64::MAX)?;
        }
        w.finish().context("finish the clip")?;
    }
    Ok(())
}

/// Puts files on the clipboard, as copying them in Explorer does, so Ctrl+V in
/// Discord attaches them. `owner` is a window of this app.
pub fn copy_files(paths: &[PathBuf], owner: isize) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HWND};
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::Win32::UI::Shell::DROPFILES;
    const CF_HDROP: u32 = 15;
    let head = std::mem::size_of::<DROPFILES>();
    // Each path and its end, and the end of the list.
    let mut name: Vec<u16> = Vec::new();
    for p in paths {
        name.extend(std::path::absolute(p)?.as_os_str().encode_wide().chain([0]));
    }
    name.push(0);
    unsafe {
        let hwnd = HWND(owner as *mut _);
        // Another program may be holding the clipboard for a moment.
        let mut tries = 0;
        while let Err(e) = OpenClipboard(Some(hwnd)) {
            tries += 1;
            if tries == 20 {
                return Err(e).context("the clipboard is busy");
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let res = (|| -> Result<()> {
            EmptyClipboard()?;
            let mem = GlobalAlloc(GMEM_MOVEABLE, head + name.len() * 2)?;
            let p = GlobalLock(mem) as *mut u8;
            if p.is_null() {
                let _ = GlobalFree(Some(mem));
                bail!("no memory for the clipboard");
            }
            let d = DROPFILES { pFiles: head as u32, fWide: true.into(), ..Default::default() };
            std::ptr::write_unaligned(p as *mut DROPFILES, d);
            std::ptr::copy_nonoverlapping(name.as_ptr() as *const u8, p.add(head), name.len() * 2);
            let _ = GlobalUnlock(mem);
            // The clipboard owns the memory from here, unless it refuses it.
            if let Err(e) = SetClipboardData(CF_HDROP, Some(HANDLE(mem.0))) {
                let _ = GlobalFree(Some(mem));
                return Err(e.into());
            }
            Ok(())
        })();
        let _ = CloseClipboard();
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As a card that can't would write it, without any error.
    #[test]
    fn a_clip_from_the_card_that_does_not_play_is_made_on_the_processor() {
        let dir = std::env::temp_dir().join(format!("ft-clip-card-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (good, out) = (dir.join("good.mp4"), dir.join("clip.mp4"));
        let mut px = vec![200u8; 320 * 240];
        px.resize(320 * 240 * 3 / 2, 128);
        crate::health::tests::write_picture(&good, 320, 240, &px, 1);
        let whole = std::fs::read(&good).unwrap();
        let at = whole.windows(4).position(|w| w == b"avcC").unwrap();
        let bare = [&whole[..at], b"free", &whole[at + 4..]].concat();
        let card = AtomicU8::new(0);
        let make = |card: &AtomicU8, broken: bool| {
            let mut ways = Vec::new();
            card_or_processor(&out, 1_000, card, &|| false, &mut |on_card| {
                ways.push(on_card);
                Ok(std::fs::write(&out, if on_card && broken { &bare } else { &whole })?)
            })
            .unwrap();
            assert!(std::fs::read(&out).unwrap() == whole, "what plays stays");
            ways
        };
        assert_eq!(make(&card, true), [true, false]);
        assert_eq!(make(&card, true), [false], "not tried again in this run");
        let card = AtomicU8::new(0);
        assert_eq!(make(&card, false), [true]);
        assert_eq!(card.load(Ordering::Relaxed), 1, "looked at once");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Killed while it was written, or while its index was put in front.
    #[test]
    fn what_a_killed_clip_left_goes_and_nothing_else() {
        let dir = std::env::temp_dir().join(format!("finals_clip_left_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Session::new(0, "Me");
        s.map = Some("Seoul".into());
        let (clip, film) = (dir.join(clip_name(&s, 0)), dir.join(crate::film::name()));
        let own = [&clip, &film].map(|f| f.with_extension("part.mp4"));
        let left: Vec<_> = own.iter().flat_map(|p| [p.clone(), p.with_extension("front.mp4")]).collect();
        let stay = [clip, film, dir.join("Holiday.part.mp4"), dir.join("Holiday.part.front.mp4"), dir.join("Clip - my own front.mp4"), dir.join("Clip - notes.txt")];
        left.iter().chain(&stay).for_each(|f| std::fs::write(f, "x").unwrap());
        remove_unfinished(&dir);
        assert_eq!(left.iter().filter(|f| f.exists()).collect::<Vec<_>>(), Vec::<&PathBuf>::new());
        assert!(stay.iter().all(|f| f.exists()));
        remove_unfinished(&dir.join("not there"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn how_loud_a_stretch_is() {
        assert_eq!(rms(&[]), None);
        assert_eq!(rms(&[0.0; 960]), None);
        assert!(rms(&[32768.0, -32768.0]).unwrap().abs() < 0.01);
        // Half as high is 6 dB less, and with as much silence after it 3 less again.
        assert!((rms(&[16384.0, -16384.0]).unwrap() + 6.02).abs() < 0.01);
        assert!((rms(&[16384.0, -16384.0, 0.0, 0.0]).unwrap() + 9.03).abs() < 0.01);
    }

    #[test]
    fn a_clip_waits_for_the_game_before_it_opens_anything() {
        use std::cell::{Cell, RefCell};
        let part = Part { path: "gone.mp4".into(), from_ms: 0, to_ms: 5_000, tracks: vec![], joined: (false, false) };
        let (game, said) = (Cell::new(3), RefCell::new(Vec::new()));
        // Three looks with a game in play, then it's over.
        let in_play = || {
            game.set(game.get() - 1);
            game.get() > 0
        };
        let e = make(&[part.clone()], Path::new("x.mp4"), true, &mut |_| {}, &|| hold(&in_play, &|| false, &|p| said.borrow_mut().push(p))).unwrap_err();
        assert_eq!(*said.borrow(), [true, false]);
        assert!(!e.to_string().contains("cancelled"), "{e:#}");
        // Stopped while it waits: nothing was opened.
        let looks = Cell::new(0);
        let stop = || {
            looks.set(looks.get() + 1);
            looks.get() > 2
        };
        let e = make(&[part], Path::new("x.mp4"), true, &mut |_| {}, &|| hold(&|| true, &stop, &|_| {})).unwrap_err();
        assert_eq!(e.to_string(), "cancelled");
    }

    /// Game only, and the game's track can't be read: the video's own sound has
    /// the voices in it, so it never stands in.
    #[test]
    fn a_track_that_is_off_never_comes_in_with_the_mixed_sound() {
        let dir = std::env::temp_dir().join(format!("fr-clip-voices-{}", std::process::id()));
        let st = crate::store::Store::new(&dir).unwrap();
        let game = st.chunk_path("a.game.m4a");
        std::fs::write(&game, b"broken").unwrap();
        let of = |other: f32, mic: f32| tracks(&st, "a.mp4", &[("game", 1.0), ("other", other), ("mic", mic)].into());
        // The files of the others are gone: still named, as they are to stay out.
        assert_eq!(of(0.0, 0.0), [(game.clone(), 1.0), (st.chunk_path("a.other.m4a"), 0.0), (st.chunk_path("a.mic.m4a"), 0.0)]);
        assert_eq!(of(1.0, 1.0), [(game, 1.0)]);
        assert!(tracks(&st, "b.mp4", &[("game", 1.0), ("other", 0.0)].into()).is_empty(), "nothing was recorded apart");
        let said = |other, mic| sound(&Part { path: "own-sound.mp4".into(), from_ms: 0, to_ms: 1_000, tracks: of(other, mic), joined: (false, false) }).unwrap_err();
        for (other, mic) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)] {
            let e = said(other, mic);
            assert!(!format!("{e:#}").contains("own-sound") && e.to_string().contains("can't be read") && is_file_trouble(&e), "{e:#}");
        }
        assert!(format!("{:#}", said(1.0, 1.0)).contains("own-sound"), "with everything in it, it may");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Friends' voices are in it: a clip is silent there until the player picks
    /// everything they hear. What was recorded apart, or as one by choice, is as ever.
    #[test]
    fn a_recording_of_the_whole_pcs_sound_is_silent_in_a_clip_until_asked_for() {
        use crate::session::ChunkRef;
        let dir = std::env::temp_dir().join(format!("fr-clip-whole-{}", std::process::id()));
        let st = crate::store::Store::new(&dir).unwrap();
        for f in ["a.mp4", "b.mp4", "b.game.m4a", "c.mp4"] {
            std::fs::write(st.chunk_path(f), "").unwrap();
        }
        let mut s = crate::session::Session::new(0, "");
        s.chunks = vec![ChunkRef { whole_sound: true, ..ChunkRef::new("a.mp4", 0, 1_000) }, ChunkRef::new("b.mp4", 1_000, 2_000), ChunkRef::new("c.mp4", 2_000, 3_000)];
        let s: crate::session::Session = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(s.chunks.iter().map(|c| c.whole_sound).collect::<Vec<_>>(), [true, false, false], "kept in the report");
        let game: std::collections::HashMap<String, f32> = [("game".to_string(), 1.0), ("other".into(), 0.0), ("mic".into(), 0.0)].into();
        for levels in [None, Some(&game)] {
            let of = |everything| footage(&st, &s, (0, 3_000), levels, true, everything);
            let (quiet, all) = (of(false), of(true));
            assert_eq!(quiet[0].tracks, [(st.chunk_path("a.mp4"), 0.0)]);
            assert_eq!(sound(&quiet[0]).unwrap(), vec![0; frames(1_000) * 4], "nothing of it is even opened");
            assert!(all[0].tracks.is_empty(), "all of it, as the video has it");
            assert_eq!(quiet[1..], all[1..]);
            assert!(quiet[2].tracks.is_empty());
        }
        // What goes around a highlight is silent there too, asked for or not.
        for everything in [false, true] {
            let show = crate::clipshow::Show::new(|a, b| footage(&st, &s, (a, b), Some(&game), true, everything), Some((0, 400)), (500, 900), None);
            assert!(show.before.iter().all(|p| p.tracks.iter().all(|t| t.1 == 0.0) && !p.tracks.is_empty()));
            assert_eq!(show.play[0].tracks.is_empty(), everything);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 25 December: 20 ms without sound wherever a clip goes from one recorded file
    /// to the next.
    #[test]
    fn the_sound_goes_on_from_one_file_to_the_next() {
        use crate::tracks::{Track, side_file};
        let dir = std::env::temp_dir().join(format!("fr-clip-joined-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        crate::health::mf_start().unwrap();
        // Two files of 2 s, as the recorder writes them: a tone, and one that is silent.
        for (k, name) in ["a.mp4", "b.mp4"].iter().enumerate() {
            for (t, loud) in [(Track::Game, 8_000.0), (Track::Mic, 0.0)] {
                let w = crate::track_writer::TrackWriter::new(&dir.join(side_file(name, t)), t);
                let tone = |i: usize| ((i as f64 * 440.0 * std::f64::consts::TAU / AUDIO_RATE as f64).sin() * loud) as i16;
                for part in 0..100 {
                    w.send((0..960).flat_map(|i| [tone((k * 100 + part) * 960 + i); 2]).flat_map(i16::to_le_bytes).collect());
                }
                w.finish();
            }
        }
        let files = [(dir.join("a.mp4"), 0, 2_000), (dir.join("b.mp4"), 2_030, 4_030)];
        let of = |t: Track, from: i64, to: i64, joined: bool| {
            let mut p = parts(&files, from, to);
            for p in &mut p {
                p.tracks = vec![(p.path.with_file_name(side_file(&p.path.file_name().unwrap().to_string_lossy(), t)), 1.0)];
                p.joined = if joined { p.joined } else { (false, false) };
            }
            sounds(&p).unwrap()
        };
        // How loud each 5 ms are, against the tone.
        let quietest = |pcm: &[u8]| {
            let v: Vec<f64> = pcm.chunks_exact(2).map(|v| i16::from_le_bytes([v[0], v[1]]) as f64).collect();
            let db = v.chunks_exact(480).map(|c| 20.0 * ((c.iter().map(|v| v * v).sum::<f64>() / 480.0).sqrt().max(1.0) / 5_657.0).log10());
            db.fold(0.0, f64::min)
        };
        assert!(quietest(&of(Track::Game, 1_000, 3_000, false)) < -40.0, "the files do have that hole");
        // From well before it, and from just before it.
        for from in [1_000, 1_985] {
            let pcm = of(Track::Game, from, 3_000, true);
            assert_eq!(pcm.len(), of(Track::Game, from, 3_000, false).len(), "nothing gets longer");
            assert!(quietest(&pcm) > -6.0, "from {from}: {} dB", quietest(&pcm));
            let step = pcm.chunks_exact(4).map(|v| i16::from_le_bytes([v[0], v[1]]) as i32).collect::<Vec<_>>().windows(2).map(|w| (w[1] - w[0]).abs()).max();
            assert!(step < Some(1_500), "no click: {step:?}");
        }
        assert!(of(Track::Mic, 1_000, 3_000, true).iter().all(|b| *b == 0), "what is silent stays silent");
        for (from, to) in [(500, 1_990), (2_030, 3_500)] {
            assert_eq!(parts(&files, from, to)[0].joined, (false, false), "in one file: as it is");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_clip_is_as_large_as_the_largest_file_it_takes_from() {
        let s = |w, h, fps, bitrate| Source { w, h, fps: (fps, 1), bitrate };
        let of = |l: Vec<Source>| largest(l).map(|s| (s.w, s.h, s.fps, s.bitrate));
        let (small, full) = (|| s(1280, 720, 30, 11_200_000), || s(1920, 1080, 30, 16_000_000));
        let big = Some((1920, 1080, (30, 1), 16_000_000));
        assert_eq!((of(vec![small(), full()]), of(vec![full(), small()]), of(vec![small(), full(), small()])), (big, big, big));
        assert_eq!(of(vec![small(), small()]), Some((1280, 720, (30, 1), 11_200_000)), "never more than one of them has");
        assert_eq!(of(vec![s(1280, 720, 60, 5), s(1920, 1080, 30, 4)]), Some((1920, 1080, (60, 1), 5)));
        // A montage with a wide one in it has the shape it starts with.
        let wide = || s(2560, 1072, 30, 16_000_000);
        assert_eq!((of(vec![small(), wide(), full()]), of(vec![wide(), full(), small()])), (big, Some((2560, 1072, (30, 1), 16_000_000))));
        assert!(of(vec![]).is_none());
    }

    #[test]
    fn no_two_frames_at_a_cut_come_in_no_time() {
        let shown = |ats: [i64; 4]| ats.map(|at| shown_at(at, 1_000, 16));
        assert_eq!(shown([1, 15, 16, 34]), [Some(0), Some(0), Some(16), Some(34)]);
        assert_eq!(shown([950, 984, 985, 999]), [Some(950), Some(984), None, None]);
        assert_eq!([1, 999].map(|at| shown_at(at, 1_000, 0)), [Some(1), Some(999)], "only the play");
    }

    #[test]
    fn a_clip_takes_only_its_stretch_of_each_file() {
        let c = |n: &str, a, b| (PathBuf::from(n), a, b);
        let all = [c("b", 120_000, 240_000), c("a", 0, 120_000), c("c", 300_000, 400_000)];
        let got: Vec<_> = parts(&all, 110_000, 130_000).into_iter().map(|p| (p.path, p.from_ms, p.to_ms)).collect();
        assert_eq!(got, vec![(PathBuf::from("a"), 110_000, 120_000), (PathBuf::from("b"), 0, 10_000)]);
        assert_eq!(parts(&all, 110_000, 310_000).iter().map(|p| p.joined).collect::<Vec<_>>(), [(false, true), (true, false), (false, false)], "a jump is no join");
        // Over a gap in the recording: the gap isn't part of the clip.
        let got: i64 = parts(&all, 230_000, 310_000).iter().map(Part::len_ms).sum();
        assert_eq!(got, 20_000);
        assert!(parts(&all, 250_000, 290_000).is_empty());
    }

    #[test]
    fn a_clip_of_a_smaller_game_is_not_bigger_than_one_of_the_recording() {
        let bits = [16_200_000, 10_900_000, 8_200_000, 5_600_000, 4_200_000].map(|b| own_bits(b, true));
        assert_eq!(bits, [16_200_000, 16_000_000, 16_000_000, 11_200_000, 8_400_000]);
        assert_eq!(own_bits(8_200_000, false), 8_200_000);
    }

    #[test]
    fn discord_clips_spend_the_whole_limit_but_no_more() {
        for s in 1..=60i64 {
            let b = discord_bitrate(s * 1000, 16_000_000);
            assert!(b <= 16_000_000);
            assert!((b as u64 + DISCORD_AAC as u64 * 8) * s as u64 / 8 <= DISCORD_AIM);
        }
        assert_eq!(discord_bitrate(5_000, 16_000_000), 16_000_000);
        // Half a minute keeps the full picture; a minute drops to 720p.
        assert_eq!(picture(1920, 1080, 30.0, discord_bitrate(30_000, 16_000_000)), (1920, 1080));
        assert_eq!(picture(1920, 1080, 30.0, discord_bitrate(60_000, 16_000_000)), (1280, 720));
        assert_eq!(picture(3440, 1440, 30.0, 2_000_000), (1720, 720));
        // Bigger and smoother recordings need more bits to stay that way.
        assert_eq!(picture(2560, 1440, 30.0, 5_000_000), (1920, 1080));
        assert_eq!(picture(2560, 1440, 60.0, 5_000_000), (1280, 720));
        assert_eq!(picture(1280, 720, 60.0, 1_000_000), (1280, 720));
    }

    /// Replaces what is on the clipboard: `CLIP_COPY=<file> cargo test --lib -- --ignored copies_a_file`,
    /// then paste, or `Get-Clipboard -Format FileDropList`.
    #[test]
    #[ignore]
    fn copies_a_file() {
        copy_files(&[std::env::var("CLIP_COPY").unwrap().into()], 0).unwrap();
    }

    /// Cuts real footage. `CLIP_IN=<file>[;<file>...] CLIP_AT=<from>,<to> CLIP_OUT=<file>
    /// [CLIP_FULL=1] cargo test --lib -- --ignored cuts_real_footage`. Files run on
    /// from one another, 2 minutes each; times are ms from the first one's start.
    #[test]
    #[ignore]
    fn cuts_real_footage() {
        let files: Vec<_> = std::env::var("CLIP_IN").unwrap().split(';').enumerate().map(|(i, f)| (PathBuf::from(f), i as i64 * 120_000, (i as i64 + 1) * 120_000)).collect();
        let at: Vec<i64> = std::env::var("CLIP_AT").unwrap().split(',').map(|x| x.parse().unwrap()).collect();
        let mut p = parts(&files, at[0], at[1]);
        if let Ok(k) = std::env::var("CLIP_TRACK") {
            for x in &mut p {
                x.tracks = vec![(x.path.with_extension(format!("{k}.m4a")), 1.0)];
            }
        }
        let out = PathBuf::from(std::env::var("CLIP_OUT").unwrap());
        crate::logging::init(None);
        let t = std::time::Instant::now();
        make(&p, &out, std::env::var("CLIP_FULL").is_err(), &mut |_| {}, &|| false).unwrap();
        println!("{} bytes in {:?}", std::fs::metadata(&out).unwrap().len(), t.elapsed());
    }

    /// One that was small enough was copied as it is, and Discord showed it black.
    #[test]
    fn a_small_montage_gets_its_picture_for_discord_too() {
        let (small, big) = (DISCORD_LIMIT / 2, DISCORD_LIMIT + 1);
        assert!(made_again(true, small, true) && made_again(true, big, true) && made_again(true, big, false));
        assert!(!made_again(true, small, false), "nothing to change");
        assert!(!made_again(false, small, true) && !made_again(false, big, true), "a file of your own stays what it is");
        // 15 s of 9 MB: all its bits fit, so its picture keeps its size too.
        let own = 4_600_000;
        assert_eq!(discord_bitrate(15_000, own), own);
    }

    /// A finished montage copied again: CLIP_FILM=montage.mp4 CLIP_OUT=folder.
    #[test]
    #[ignore]
    fn a_finished_film_once_more() {
        let [film, out] = ["CLIP_FILM", "CLIP_OUT"].map(|k| PathBuf::from(std::env::var(k).unwrap()));
        for (name, discord) in [("full.mp4", false), ("small.mp4", true)] {
            let t = std::time::Instant::now();
            film_again(&film, None, &out.join(name), discord, &mut |_| {}, &|| false).unwrap();
            println!("{name}: {} bytes in {:?}", std::fs::metadata(out.join(name)).unwrap().len(), t.elapsed());
        }
        assert_eq!(std::fs::read(&film).unwrap(), std::fs::read(out.join("full.mp4")).unwrap());
        // Small enough for Discord already: as it is, and nothing is left of it.
        film_again(&out.join("small.mp4"), None, &out.join("again.mp4"), true, &mut |_| {}, &|| false).unwrap();
        assert_eq!(std::fs::read(out.join("small.mp4")).unwrap(), std::fs::read(out.join("again.mp4")).unwrap());
        assert!(!out.join("again.part.mp4").exists());
        // With a picture for Discord: made again, as long and as large as it was.
        film_again(&out.join("small.mp4"), Some(2_000), &out.join("cover.mp4"), true, &mut |_| {}, &|| false).unwrap();
        let of = |f: &str| (source(&out.join(f)).map(|s| (s.w, s.h, s.fps)).unwrap(), length_ms(&out.join(f)).unwrap() / 100);
        assert_eq!(of("cover.mp4"), of("small.mp4"));
        let bytes = |f: &str| std::fs::metadata(out.join(f)).unwrap().len();
        println!("cover.mp4: {} bytes of {}", bytes("cover.mp4"), bytes("small.mp4"));
        assert!(bytes("cover.mp4") <= DISCORD_LIMIT);
    }
}
