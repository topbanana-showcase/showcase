//! Once a game's video is gone, its saved highlights keep only themselves, a little on
//! either side (`EDGE_MS`) and the intro and outro around them (`stage::around_saved`), not the whole pieces of the recording they play in: a highlight
//! across two pieces took four minutes of video (the owner, 2026-12-30).
//!
//! Nothing is encoded again: the frames and sounds are copied as they are, from a key frame
//! on, and compared with the original's, each one, before they take its place. A highlight in
//! two pieces stays in two. The report and the files change together (`Store::shorten`), and
//! what goes wrong anywhere leaves the piece as it was.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result, bail, ensure};
use windows::Win32::Media::MediaFoundation::*;

use crate::clip::{ALL, AUDIO, VIDEO, attributes, open, read, seek};
use crate::session::{ChunkRef, Session};
use crate::shrink::{HALF_MADE, InUse};
use crate::store::Store;

/// So much stays before and after a saved highlight, to move its start and end in.
pub const EDGE_MS: i64 = 10_000;
/// Under this much less it isn't worth a new file: a cut starts up to 2 s early, at a key frame.
const GAIN_MS: i64 = 8_000;
/// A game is left alone for so long after its report last changed: taking a highlight off can be undone.
const SETTLED_S: u64 = 10 * 60;

/// What is left of a piece: each part is a file of its own, whole and checked, under the name
/// it has until it takes its place (its sounds beside it).
pub struct Shorter {
    pub old: String,
    pub parts: Vec<ChunkRef>,
}

/// The name a file has until it is in place. `Store::prune_empty_chunks` clears those left behind.
pub fn not_yet(file: &str) -> String {
    format!("{file}{HALF_MADE}")
}

/// From when to when each saved highlight needs its video. None is certain only of a game
/// that is over and whose video went.
fn needed(store: &Store, s: &Session) -> Vec<(i64, i64)> {
    let found = store.moments(s);
    let mut all: Vec<(i64, i64)> = found.iter().filter(|m| m.saved).map(|m| (m.start_ms, m.end_ms)).collect();
    // As it was when it was saved, too: a later version may find it a little elsewhere.
    all.extend(s.marks.iter().filter(|k| k.saved).map(|k| (k.from_ms.unwrap_or(k.start_ms).min(k.start_ms).min(k.at_ms), k.end_ms.max(k.at_ms))));
    let mut all: Vec<_> = all.into_iter().map(|(a, b)| (a - EDGE_MS, b + EDGE_MS)).collect();
    all.extend(crate::stage::around_saved(s));
    all.sort_unstable();
    let mut out: Vec<(i64, i64)> = Vec::new();
    for (a, b) in all {
        match out.last_mut() {
            Some(l) if a <= l.1 + GAIN_MS => l.1 = l.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// The parts of this piece that stay; None: it stays whole.
fn parts(c: &ChunkRef, needed: &[(i64, i64)]) -> Option<Vec<(i64, i64)>> {
    let left: Vec<_> = needed.iter().map(|n| (n.0.max(c.start_ms), n.1.min(c.end_ms))).filter(|p| p.1 > p.0).collect();
    let kept: i64 = left.iter().map(|p| p.1 - p.0).sum();
    (kept + GAIN_MS <= c.end_ms - c.start_ms).then_some(left)
}

fn wanted(s: &Session) -> bool {
    s.footage_deleted && !s.kept && s.ended_ms.is_some() && !s.chunks.is_empty() && s.marks.iter().any(|k| k.saved)
}

/// Goes through all games once. The ones whose saved highlights take less room now, and
/// whether one has to wait for a later time.
pub fn run(store: &Store, uses: &InUse, stop: &dyn Fn() -> bool) -> Result<(Vec<String>, bool)> {
    let (all, mut changed, mut later) = (store.whole_reports()?, Vec::new(), false);
    for s in all.iter().filter(|s| wanted(s)) {
        if stop() {
            return Ok((changed, true));
        }
        let mine = |c: &&ChunkRef| !all.iter().any(|o| o.id != s.id && o.chunks.iter().any(|x| x.file == c.file)) && store.chunk_path(&c.file).exists();
        let needed = needed(store, s);
        let work: Vec<_> = s.chunks.iter().filter(mine).filter_map(|c| Some((c, parts(c, &needed)?))).collect();
        if work.is_empty() {
            continue;
        }
        let age = std::fs::metadata(store.session_path(&s.id)).and_then(|m| m.modified()).ok().and_then(|t| SystemTime::now().duration_since(t).ok());
        if age.is_none_or(|a| a.as_secs() < SETTLED_S) || uses.has(&s.id) {
            later = true;
            continue;
        }
        match of_game(store, s, &work, uses, stop) {
            Ok(true) => changed.push(s.id.clone()),
            Ok(false) => later = true,
            Err(_) if stop() => return Ok((changed, true)),
            Err(e) => log::warn!("saved highlights of {}: their video stays as it is: {e:#}", s.id),
        }
    }
    Ok((changed, later))
}

fn of_game(store: &Store, s: &Session, work: &[(&ChunkRef, Vec<(i64, i64)>)], uses: &InUse, stop: &dyn Fn() -> bool) -> Result<bool> {
    let (was, t) = (store.footage_bytes(), std::time::Instant::now());
    let mut made: Vec<Shorter> = Vec::new();
    let res = (|| {
        for (c, parts) in work {
            made.push(Shorter { old: c.file.clone(), parts: vec![] });
            for p in parts {
                let new = part(store, c, *p, stop).with_context(|| c.file.clone())?;
                made.last_mut().expect("just pushed").parts.push(new);
            }
        }
        uses.unless(&s.id, || store.shorten(s, &made)).unwrap_or(Ok(false))
    })();
    if !matches!(res, Ok(true)) {
        for f in work.iter().flat_map(|(c, parts)| parts.iter().map(|p| name(c, *p))) {
            forget(store, &f);
        }
        return res;
    }
    let now = store.footage_bytes();
    log::info!("saved highlights of {}: {} MB less video in {:.1} s", s.id, was.saturating_sub(now) / 1_000_000, t.elapsed().as_secs_f32());
    Ok(true)
}

/// A part's file: the piece's name, and how far into it the part begins.
fn name(c: &ChunkRef, (from, _): (i64, i64)) -> String {
    format!("{}-from{}.mp4", c.file.strip_suffix(".mp4").unwrap_or(&c.file), from - c.start_ms)
}

/// Its files and those beside it, not in place yet.
fn forget(store: &Store, file: &str) {
    let sides = crate::tracks::SIDE.iter().map(|&t| crate::tracks::side_file(file, t));
    for f in sides.chain([file.to_string()]) {
        let _ = std::fs::remove_file(store.chunk_path(&not_yet(&f)));
    }
}

/// Makes one part of a piece and its sounds, and compares them with the original.
fn part(store: &Store, c: &ChunkRef, p: (i64, i64), stop: &dyn Fn() -> bool) -> Result<ChunkRef> {
    let file = name(c, p);
    let (src, out) = (store.chunk_path(&c.file), store.chunk_path(&not_yet(&file)));
    ensure!(!store.chunk_path(&file).exists(), "{file} is there already");
    let to = (p.1 - c.start_ms) * MS;
    let base = key_before(&src, (p.0 - c.start_ms) * MS)?;
    copy(&src, &out, &[VIDEO, AUDIO], base, to, stop)?;
    if let Some(was) = crate::shrink::marked(&src) {
        crate::shrink::mark(&out, &was)?;
    }
    for (t, side) in store.chunk_tracks(&c.file) {
        copy(&side, &store.chunk_path(&not_yet(&crate::tracks::side_file(&file, t))), &[AUDIO], base, to, stop)?;
    }
    let start_ms = c.start_ms + (base + MS / 2) / MS;
    Ok(ChunkRef { file, start_ms, end_ms: p.1, ..c.clone() })
}

/// 100 ns in a ms.
const MS: i64 = 10_000;
/// Half of the 1024 samples that sound is stored in.
const HALF_SOUND: i64 = 512 * 1_000 * MS / crate::encoder::AUDIO_RATE as i64 + 1;

/// When the last key frame up to there is shown.
fn key_before(path: &Path, at: i64) -> Result<i64> {
    crate::health::mf_start()?;
    let r = open(path, &attributes()?)?;
    unsafe {
        r.SetStreamSelection(ALL, false)?;
        r.SetStreamSelection(VIDEO, true)?;
    }
    ensure!(seek(&r, at / MS)?, "no video there");
    let mut key = None;
    loop {
        let (end, ts, s) = read(&r, VIDEO)?;
        if let Some(s) = s {
            if ts > at && key.is_some() {
                break;
            }
            if unsafe { s.GetUINT32(&MFSampleExtension_CleanPoint) }.unwrap_or(0) != 0 {
                key = Some(ts);
            }
        }
        if end {
            break;
        }
    }
    key.filter(|k| *k <= at).context("no key frame before it")
}

/// The streams of `src` from `base` to `to` (100 ns), as they are, as a file that begins at 0.
/// An error unless every frame and every bit of sound is the original's, at the same time.
fn copy(src: &Path, out: &Path, streams: &[u32], base: i64, to: i64, stop: &dyn Fn() -> bool) -> Result<()> {
    crate::health::mf_start()?;
    let of = |n: u32| -> Result<Option<(IMFSourceReader, IMFMediaType)>> {
        let r = open(src, &attributes()?)?;
        unsafe {
            r.SetStreamSelection(ALL, false)?;
            // Without that stream: a recording has no sound where there was none to record.
            let Ok(t) = r.GetNativeMediaType(n, 0) else { return Ok(None) };
            r.SetStreamSelection(n, true)?;
            seek(&r, (base - 3 * HALF_SOUND) / MS)?;
            Ok(Some((r, t)))
        }
    };
    let mut from: Vec<(u32, IMFSourceReader, IMFMediaType)> = Vec::new();
    for &n in streams {
        if let Some((r, t)) = of(n)? {
            from.push((n, r, t));
        }
    }
    ensure!(from.first().is_some_and(|f| f.0 == streams[0]), "nothing in {}", src.display());
    let attrs = attributes()?;
    unsafe { attrs.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)? };
    let w = crate::video_file::VideoFile::create(out, &attrs)?;
    let mut lines = Vec::new();
    for (n, r, t) in &from {
        let i = unsafe {
            let i = w.AddStream(t).context("AddStream")?;
            w.SetInputMediaType(i, t, None).context("SetInputMediaType")?;
            i
        };
        // Sound comes 21 ms at a time, and the file has it begin at 0 whatever is asked: from
        // the bit nearest to the first frame on it is at most 11 ms off, which nobody hears.
        let first = next(r, if *n == AUDIO { base - HALF_SOUND } else { base }, to)?;
        let zero = first.as_ref().map(|x| x.0).filter(|z| (z - base).abs() <= HALF_SOUND).unwrap_or(base);
        lines.push((i, first, zero));
    }
    w.begin().context("BeginWriting")?;
    // The one that is behind goes on, so neither waits for the other.
    while let Some(k) = (0..lines.len()).filter(|&k| lines[k].1.is_some()).min_by_key(|&k| lines[k].1.as_ref().map(|x| x.0)) {
        if stop() {
            bail!("stopped");
        }
        let (ts, s) = lines[k].1.take().expect("it is there");
        unsafe {
            s.SetSampleTime(ts - lines[k].2)?;
            w.WriteSample(lines[k].0, &s).context("WriteSample")?;
        }
        lines[k].1 = next(&from[k].1, base, to)?;
    }
    w.finish().context("finish the file")?;
    let av1 = from[0].0 == VIDEO && unsafe { from[0].2.GetGUID(&MF_MT_SUBTYPE)? } == MFVideoFormat_AV1;
    if av1 {
        crate::shrink::say_size(out, crate::shrink::said_size(src)?)?;
    }
    for ((n, _, t), line) in from.iter().zip(&lines) {
        same(src, out, *n, t, line.2, to, stop)?;
    }
    Ok(())
}

/// The next sample in [base, to).
fn next(r: &IMFSourceReader, base: i64, to: i64) -> Result<Option<(i64, IMFSample)>> {
    loop {
        // Each reader has one stream only.
        let (end, ts, s) = read(r, MF_SOURCE_READER_ANY_STREAM.0 as u32)?;
        match s {
            Some(_) if ts >= to => return Ok(None),
            Some(s) if ts >= base => return Ok(Some((ts, s))),
            _ if end => return Ok(None),
            _ => {}
        }
    }
}

/// An error unless this stream of the copy is the original's from `base` to `to`.
fn same(src: &Path, out: &Path, n: u32, was: &IMFMediaType, base: i64, to: i64, stop: &dyn Fn() -> bool) -> Result<()> {
    let now = unsafe { open(out, &attributes()?)?.GetNativeMediaType(n, 0).context("a stream is missing")? };
    // What a decoder is set up with. Without it nothing plays (AMD, see `avcc`).
    let setup = |t: &IMFMediaType, key| unsafe {
        let len = t.GetBlobSize(key).unwrap_or(0);
        let mut b = vec![0u8; len as usize];
        if len > 0 {
            t.GetBlob(key, &mut b, None)?;
        }
        anyhow::Ok(b)
    };
    let key = if n == VIDEO { &MF_MT_MPEG_SEQUENCE_HEADER } else { &MF_MT_USER_DATA };
    ensure!(setup(was, key)? == setup(&now, key)?, "stream {n:#x} is set up in another way");
    let old: Vec<_> = crate::shrink::samples(src, n, true, stop)?.into_iter().filter(|x| x.0 >= base && x.0 < to).collect();
    let new = crate::shrink::samples(out, n, true, stop)?;
    ensure!(!old.is_empty() || n == AUDIO, "no frames there");
    ensure!(old.len() == new.len(), "stream {n:#x}: {} became {}", old.len(), new.len());
    // The file counts in its own small steps: under a ms off, never a frame.
    if let Some((a, b)) = old.iter().zip(&new).find(|(a, b)| a.2 != b.2 || (a.0 - base - b.0).abs() > MS) {
        bail!("stream {n:#x}: not the same at {:.3} s ({:.3} s in the copy)", (a.0 - base) as f64 / 1e7, b.0 as f64 / 1e7);
    }
    Ok(())
}

/// A part's files and the names they get once it stands: its video last.
pub fn places(store: &Store, file: &str) -> Vec<(PathBuf, PathBuf)> {
    let sides = crate::tracks::SIDE.iter().map(|&t| crate::tracks::side_file(file, t));
    sides.chain([file.to_string()]).map(|f| (store.chunk_path(&not_yet(&f)), store.chunk_path(&f))).filter(|(a, _)| a.exists()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::moments::Mark;

    fn mark(at_ms: i64, start_ms: i64, end_ms: i64) -> Mark {
        Mark { at_ms, start_ms, end_ms, round: 0, title: "Yoink".into(), detail: String::new(), saved: true, vote: 0, name: None, sorts: vec![], let_go: false, by_app: false, missed: false, no_star: false, from_ms: None }
    }

    fn piece(file: &str, start_ms: i64, end_ms: i64) -> ChunkRef {
        ChunkRef::new(file, start_ms, end_ms)
    }

    #[test]
    fn a_highlight_keeps_itself_and_a_little_on_either_side() {
        let (a, b) = (piece("1.mp4", 0, 120_000), piece("2.mp4", 120_000, 240_000));
        // Across two pieces: the end of one and the start of the next.
        let across = [(100_000, 150_000)];
        assert_eq!(parts(&a, &across), Some(vec![(100_000, 120_000)]));
        assert_eq!(parts(&b, &across), Some(vec![(120_000, 150_000)]));
        // Not in it: nothing of it stays.
        assert_eq!(parts(&b, &[(10_000, 50_000)]), Some(vec![]));
        // Two far apart: a part each. Most of it: as it is.
        assert_eq!(parts(&a, &[(0, 20_000), (90_000, 130_000)]), Some(vec![(0, 20_000), (90_000, 120_000)]));
        assert_eq!(parts(&a, &[(5_000, 118_000)]), None);
    }

    #[test]
    fn only_a_game_whose_video_went_is_touched() {
        let mut s = crate::edit::saved::game();
        s.ended_ms = Some(s.started_ms + 600_000);
        s.chunks = vec![piece("1.mp4", s.started_ms, s.started_ms + 120_000)];
        s.marks = vec![mark(s.started_ms + 50_000, s.started_ms + 40_000, s.started_ms + 60_000)];
        s.footage_deleted = true;
        assert!(wanted(&s));
        let but = |f: &dyn Fn(&mut Session)| {
            let mut s = s.clone();
            f(&mut s);
            wanted(&s)
        };
        assert!(!but(&|s| s.footage_deleted = false));
        assert!(!but(&|s| s.kept = true));
        assert!(!but(&|s| s.marks[0].saved = false));
        assert!(!but(&|s| s.ended_ms = None));
    }

    /// "The whole game is deleted, so I bet the intro and outro got deleted along with it"
    /// (the owner, 2026-12-30): they stay with its saved highlights, and go with the last one.
    #[test]
    fn the_intro_and_the_outro_stay_with_a_saved_highlight() {
        use crate::stage::{Intro, Stage};
        let dir = std::env::temp_dir().join(format!("finals_around_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let st = Store::new(&dir).unwrap();
        let mut s = crate::edit::saved::game();
        let t = 1_700_000_000_000;
        (s.id, s.started_ms, s.ended_ms, s.footage_deleted) = ("game1".into(), t, Some(t + 1_200_000), false);
        s.chunks = (0..10).map(|i| piece(&format!("{i}.mp4"), t + i * 120_000, t + (i + 1) * 120_000)).collect();
        for c in &s.chunks {
            std::fs::write(st.chunk_path(&c.file), [0u8; 1000]).unwrap();
            st.add_chunk(c.clone()).unwrap();
        }
        // Two rounds with an intro each, the highlight in the second, and the game was won.
        let intro = |at: i64| Intro { from_ms: t + at, tunnel_ms: t + at + 3_000, flash_ms: t + at + 6_400 };
        s.stage = Some(Stage { version: crate::stage::STAGE_VERSION, intros: vec![intro(10_000), intro(610_000)], qualified: vec![], winners: Some((t + 1_150_000, t + 1_157_300)) });
        s.marks = vec![mark(t + 900_000, t + 890_000, t + 910_000)];
        st.save_session(&s).unwrap();
        let files = |s: &Session| s.chunks.iter().map(|c| c.file.clone()).collect::<Vec<_>>();
        assert_eq!(st.video_frees("game1", false).unwrap(), 7_000);
        st.delete_video("game1", false, true).unwrap();
        let gone = st.load_session("game1").unwrap();
        assert_eq!(files(&gone), ["5.mp4", "7.mp4", "9.mp4"], "the intro of its own round, itself, the outro");
        // Then only their own seconds.
        let all = needed(&st, &gone);
        let of = |i: usize| parts(&gone.chunks[i], &all).unwrap().iter().map(|p| (p.0 - t, p.1 - t)).collect::<Vec<_>>();
        assert_eq!(of(0), [(609_500, 617_800)]);
        assert_eq!(of(2), [(1_145_000, 1_157_800)]);
        // Cut already: as it is.
        assert_eq!(parts(&piece("5-from9500.mp4", t + 608_000, t + 617_900), &all), None);
        // None saved: nothing is kept for them.
        let mut off = gone.clone();
        off.marks[0].saved = false;
        assert!(crate::stage::around_saved(&off).is_empty() && !off.chunks.iter().any(|c| crate::stage::stays(&off, c)));
        // In the first round it has the first one, and one before every intro has that too.
        for at in [100_000, 5_000] {
            let mut s = s.clone();
            s.marks = vec![mark(t + at + 1_000, t + at, t + at + 2_000)];
            assert_eq!(crate::stage::around_saved(&s)[0], (t + 9_500, t + 17_800));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The report and the files change together, and only if nothing else needs the piece.
    #[test]
    fn a_part_takes_its_pieces_place_or_nothing_changes() {
        let dir = std::env::temp_dir().join(format!("finals_shorter_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let st = Store::new(&dir).unwrap();
        let mut s = crate::edit::saved::game();
        (s.id, s.ended_ms, s.footage_deleted) = ("game1".into(), Some(s.started_ms + 240_000), true);
        let t = s.started_ms;
        s.chunks = vec![piece("1.mp4", t, t + 120_000), piece("2.mp4", t + 120_000, t + 240_000)];
        s.marks = vec![mark(t + 118_000, t + 110_000, t + 130_000)];
        let side = |f: &str| crate::tracks::side_file(f, crate::tracks::SIDE[0]);
        for c in &s.chunks {
            std::fs::write(st.chunk_path(&c.file), [0u8; 1000]).unwrap();
            std::fs::write(st.chunk_path(&side(&c.file)), [0u8; 100]).unwrap();
            st.add_chunk(c.clone()).unwrap();
        }
        st.save_session(&s).unwrap();
        let made = || {
            let parts = [piece("1-from100000.mp4", t + 100_000, t + 120_000), piece("2-from0.mp4", t + 120_000, t + 140_000)];
            for c in &parts {
                std::fs::write(st.chunk_path(&not_yet(&c.file)), [1u8; 200]).unwrap();
                std::fs::write(st.chunk_path(&not_yet(&side(&c.file))), [1u8; 20]).unwrap();
            }
            let [a, b] = parts;
            [Shorter { old: "1.mp4".into(), parts: vec![a] }, Shorter { old: "2.mp4".into(), parts: vec![b] }]
        };
        let there = |f: &str| st.chunk_path(f).exists();
        let files = |s: &Session| s.chunks.iter().map(|c| c.file.clone()).collect::<Vec<_>>();
        // The highlight was taken off meanwhile, or another game has the piece too.
        let mut other = s.clone();
        other.marks[0].saved = false;
        assert!(!st.shorten(&other, &made()).unwrap());
        other.id = "game2".into();
        st.save_session(&other).unwrap();
        assert!(!st.shorten(&s, &made()).unwrap());
        assert!(there("1.mp4") && there("2.mp4") && !there("1-from100000.mp4") && files(&st.load_session("game1").unwrap()) == ["1.mp4", "2.mp4"]);
        // A part, or one of its sounds, went missing.
        st.delete_session_file("game2").unwrap();
        for f in ["2-from0.mp4".to_string(), side("1-from100000.mp4")] {
            let new = made();
            std::fs::remove_file(st.chunk_path(&not_yet(&f))).unwrap();
            assert!(st.shorten(&s, &new).is_err());
            assert!(there("1.mp4") && there("2.mp4") && there(&side("1.mp4")) && files(&st.load_session("game1").unwrap()) == ["1.mp4", "2.mp4"]);
        }
        // Now nothing is in the way.
        assert!(st.shorten(&s, &made()).unwrap());
        let now = st.load_session("game1").unwrap();
        assert_eq!(files(&now), ["1-from100000.mp4", "2-from0.mp4"]);
        assert!(now.marks == s.marks && now.footage_deleted);
        for (f, is) in [("1.mp4", false), ("2.mp4", false), ("1-from100000.mp4", true), ("2-from0.mp4", true)] {
            assert!(there(f) == is && there(&side(f)) == is && !there(&not_yet(f)) && !there(&not_yet(&side(f))), "{f}");
        }
        // A clean-up leaves them, and the highlight still plays.
        st.prune_unreferenced(crate::clock::now_ms(), None, 0).unwrap();
        assert!(there("1-from100000.mp4") && there("2-from0.mp4"));
        assert!(st.moments(&now).iter().any(|m| m.saved && m.watch));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Real recordings: FT_SHORTER = a recordings folder that is a COPY, never the player's.
    #[test]
    #[ignore]
    fn shortens_a_copy_of_real_highlights() {
        let st = Store::new(Path::new(&std::env::var("FT_SHORTER").unwrap())).unwrap();
        assert!(st.root.join("THIS-IS-A-COPY").exists());
        let was = st.footage_bytes();
        let t = std::time::Instant::now();
        let (changed, later) = run(&st, &InUse::default(), &|| false).unwrap();
        println!("{} games, later {later}: {} to {} MB in {:.1} s", changed.len(), was / 1_000_000, st.footage_bytes() / 1_000_000, t.elapsed().as_secs_f32());
        for s in st.list_sessions().iter().filter(|s| wanted(s)) {
            let saved: Vec<_> = st.moments(s).into_iter().filter(|m| m.saved).map(|m| (m.title.clone(), m.watch, m.start_ms - s.started_ms, m.end_ms - s.started_ms)).collect();
            println!("{} {} {saved:?} {:?}", s.id, changed.contains(&s.id), s.chunks.iter().map(|c| (c.file.as_str(), c.start_ms - s.started_ms, c.end_ms - s.started_ms)).collect::<Vec<_>>());
        }
        // One that stays whole says why.
        let (all, mut whole) = (st.list_sessions(), 0);
        for s in all.iter().filter(|s| wanted(s)) {
            let needed = needed(&st, s);
            for c in &s.chunks {
                for p in parts(c, &needed).unwrap_or_default() {
                    println!("{} {p:?}: {:?}", c.file, part(&st, c, p, &|| false).map(|_| "fine now"));
                    forget(&st, &name(c, p));
                    whole += 1;
                }
            }
        }
        assert_eq!(whole, 0);
        // Once more: nothing is left to do.
        assert!(run(&st, &InUse::default(), &|| false).unwrap().0.is_empty());
    }
}
