//! Work done on a game's footage after it ends, never mid-game: read the
//! rounds, cross-check their deaths with the red death banner (see `align`
//! and `check_banners`), keep the map's loading-screen art
//! for the games list, and read a ranked game's results screens again when
//! the live reads missed them. Runs once per report (versioned), in the background
//! while you're in menus, or when you open a game page that hasn't had it.

use crate::align::{BannerNotes, Decoder, FrameView, Kept, Reader, Saw, SharedNotes, Unread, add_unread, frame_at};
use crate::session::Session;
use crate::types::{EndKind, Signal};
use crate::store::Store;
use anyhow::Result;
use std::path::PathBuf;

/// Bump when the loading-screen grab changes, so older reports are re-checked.
pub const ART_VERSION: u32 = 3;
/// Loading-screen stills kept per map (different times of day and weather).
const MAX_PER_MAP: usize = 6;
/// The loading screen shows for a while before the match timer appears.
const ART_LOOK_BACK_MS: i64 = 110_000;
const ART_STEP_MS: i64 = 2_000;

/// The loading screen: a solid block of the map's colour across the top
/// third (red for Fangwai City, lilac for Nozomi Citadel...), the map name on
/// its left, and the map's promo picture below. Returns the block colour.
pub(crate) fn loading_screen_colour(f: &FrameView) -> Option<[u8; 3]> {
    loading_colour_by(&f.layout, f.w, f.h, |x, y| f.rgb(x, y))
}

/// The same check on a live screen picture (BGRA).
pub fn loading_colour_bgra(bgra: &[u8], w: usize, h: usize) -> Option<[u8; 3]> {
    loading_colour_by(&crate::layout::current(), w, h, |x, y| {
        let o = (y * w + x) * 4;
        let p = bgra.get(o..o + 3)?;
        Some((p[2] as f32, p[1] as f32, p[0] as f32))
    })
}

fn loading_colour_by(layout: &crate::layout::HudLayout, w: usize, h: usize, rgb: impl Fn(usize, usize) -> Option<(f32, f32, f32)>) -> Option<[u8; 3]> {
    // A menu: places are of the 16:9 reference, in the game's menu box.
    let g = menu_geometry(layout, w, h);
    let row = |fy: f32, x0: f32, x1: f32| -> Vec<(f32, f32, f32)> {
        let (p, q) = (g.point([x0, fy], None), g.point([x1, fy], None));
        let y = ((h as f32 * p[1]) as usize).min(h.saturating_sub(1));
        let (a, b) = ((w as f32 * p[0]).max(0.0) as usize, ((w as f32 * q[0]) as usize).min(w));
        (a..b).step_by(6).filter_map(|x| rgb(x, y)).collect()
    };
    // Above and below the map's title (long names like LAS VEGAS STADIUM
    // run across most of the block), clear of the logo and the info line.
    let mut block = row(0.04, 0.30, 0.85);
    block.extend(row(0.315, 0.45, 0.90));
    let below = row(0.50, 0.35, 0.90);
    if block.is_empty() || below.is_empty() {
        return None;
    }
    let n = block.len() as f32;
    let mean = block.iter().fold((0.0, 0.0, 0.0), |a, p| (a.0 + p.0 / n, a.1 + p.1 / n, a.2 + p.2 / n));
    let dist = |p: &(f32, f32, f32)| ((p.0 - mean.0).powi(2) + (p.1 - mean.1).powi(2) + (p.2 - mean.2).powi(2)).sqrt();
    let uniform = block.iter().filter(|p| dist(p) < 28.0).count() as f32 / n;
    let (mx, mn) = (mean.0.max(mean.1).max(mean.2), mean.0.min(mean.1).min(mean.2));
    let saturated = mx > 90.0 && (mx - mn) / mx > 0.3;
    let differs = below.iter().filter(|p| dist(p) > 60.0).count() as f32 / below.len() as f32;
    if std::env::var("FR_ART_DEBUG").is_ok() {
        eprintln!("ART uniform={uniform:.2} differs={differs:.2} mean={:.0},{:.0},{:.0}", mean.0, mean.1, mean.2);
    }
    (uniform > 0.92 && saturated && differs > 0.5).then(|| [mean.0.clamp(0.0, 255.0) as u8, mean.1.clamp(0.0, 255.0) as u8, mean.2.clamp(0.0, 255.0) as u8])
}

fn menu_geometry(layout: &crate::layout::HudLayout, w: usize, h: usize) -> crate::layout::Geometry {
    crate::layout::Geometry::new(&crate::layout::for_frame(*layout, w as u32, h as u32), w as u32, h as u32)
}

/// The menu box of a frame (the loading screen's art fills it), as BGRA.
fn menu_box(layout: &crate::layout::HudLayout, px: Vec<u8>, w: usize, h: usize) -> (Vec<u8>, usize, usize) {
    let r = menu_geometry(layout, w, h).rect([0.0, 0.0, 1.0, 1.0], None);
    let x0 = ((r[0] * w as f32).round().max(0.0) as usize).min(w - 1);
    let y0 = ((r[1] * h as f32).round().max(0.0) as usize).min(h - 1);
    let x1 = (((r[0] + r[2]) * w as f32).round() as usize).clamp(x0 + 1, w);
    let y1 = (((r[1] + r[3]) * h as f32).round() as usize).clamp(y0 + 1, h);
    if (x0, y0, x1, y1) == (0, 0, w, h) {
        return (px, w, h);
    }
    let mut out = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
    for y in y0..y1 {
        out.extend_from_slice(&px[(y * w + x0) * 4..(y * w + x1) * 4]);
    }
    (out, x1 - x0, y1 - y0)
}

/// Folder name for a map ("SYS$HORIZON" keeps its $; path separators go).
pub fn map_dir_name(map: &str) -> String {
    map.chars().map(|c| if r#"<>:"/\|?*"#.contains(c) { '_' } else { c }).collect::<String>().trim().to_string()
}

/// One loading-screen still per round with a known map: (map, BGRA, w, h,
/// block colour).
fn grab_art(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf, stop: &dyn Fn() -> bool) -> Result<Vec<(String, Vec<u8>, usize, usize, [u8; 3])>> {
    let chunks: Vec<_> = s.chunks.iter().map(|c| (c.clone(), chunk_path(&c.file))).filter(|(_, p)| p.exists()).collect();
    let mut out: Vec<(String, Vec<u8>, usize, usize, [u8; 3])> = Vec::new();
    let decoder = Decoder::of(s);
    let mut prev_end = i64::MIN;
    for m in &s.matches {
        let Some(map) = m.map.clone().or_else(|| s.map.clone()) else { continue };
        let (from, to) = ((m.started_ms - ART_LOOK_BACK_MS).max(prev_end), m.started_ms);
        prev_end = m.ended_ms.unwrap_or(m.started_ms);
        if out.iter().any(|(mm, ..)| *mm == map) {
            continue; // one per map per game
        }
        // Sample every couple of seconds for the red block.
        let mut hits: Vec<i64> = Vec::new();
        let mut t = from;
        while t < to {
            if stop() {
                anyhow::bail!("stopped: a game started");
            }
            if let Some((c, p)) = chunks.iter().find(|(c, _)| c.start_ms <= t && c.end_ms > t) {
                if let Ok(r) = decoder.open(p) {
                    // One reader per chunk visit: walk this chunk's part of the window.
                    let mut tt = t;
                    while tt < to.min(c.end_ms) {
                        if stop() {
                            anyhow::bail!("stopped: a game started");
                        }
                        if let Some(Some(_)) = frame_at(&r, tt - c.start_ms, |f| loading_screen_colour(f)) {
                            hits.push(tt);
                        }
                        tt += ART_STEP_MS;
                    }
                    t = tt;
                    continue;
                }
            }
            t += ART_STEP_MS;
        }
        let (Some(&first), Some(&last)) = (hits.first(), hits.last()) else { continue };
        // A couple of seconds in, once it has faded in fully.
        let at = (first + 2_500).min(last);
        let Some((c, p)) = chunks.iter().find(|(c, _)| c.start_ms <= at && c.end_ms > at) else { continue };
        let Ok(r) = decoder.open(p) else { continue };
        if let Some(Some((px, w, h, rgb))) = frame_at(&r, at - c.start_ms, |f| loading_screen_colour(f).map(|rgb| (f.to_bgra(), f.w, f.h, rgb))) {
            log::info!("map art: {map} from {} (colour {rgb:?})", s.id);
            let (px, w, h) = menu_box(&s.hud_layout(), px, w, h);
            out.push((map, px, w, h, rgb));
        }
    }
    Ok(out)
}

fn save_art(store: &Store, session_id: &str, map: &str, bgra: &[u8], w: usize, h: usize, rgb: [u8; 3]) -> Result<PathBuf> {
    use windows_capture::encoder::{ImageEncoder, ImageEncoderPixelFormat, ImageFormat};
    let dir = store.maps_dir().join(map_dir_name(map));
    std::fs::create_dir_all(&dir)?;
    let enc = ImageEncoder::new(ImageFormat::Jpeg, ImageEncoderPixelFormat::Bgra8)?;
    let bytes = enc.encode(bgra, w as u32, h as u32)?;
    let path = dir.join(format!("{session_id}.jpg"));
    std::fs::write(&path, bytes)?;
    // The map's own colour (the loading screen's block), for the games list.
    let _ = std::fs::write(dir.join("colour.json"), serde_json::to_vec(&rgb)?);
    // Keep the newest few.
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "jpg")).collect();
    files.sort();
    while files.len() > MAX_PER_MAP {
        let _ = std::fs::remove_file(files.remove(0));
    }
    Ok(path)
}

/// A video file is still open (recording, or its last file being written):
/// set by the engine; never, for a tool reading saved games.
static FOOTAGE_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_footage_open(open: bool) {
    FOOTAGE_OPEN.store(open, std::sync::atomic::Ordering::Relaxed);
}

/// Is the game's footage all on disk?
pub fn footage_ready(store: &Store, s: &Session) -> bool {
    let footage_end = s.chunks.iter().filter(|c| store.chunk_path(&c.file).exists()).map(|c| c.end_ms).max().unwrap_or(0);
    footage_ready_at(s, footage_end, FOOTAGE_OPEN.load(std::sync::atomic::Ordering::Relaxed), crate::clock::now_ms())
}

/// Ready once no video file is open: after the game no more of it is
/// coming, so whatever the video holds is read. Still recording, the file
/// with the game's end in it (or ten minutes) is waited for.
fn footage_ready_at(s: &Session, footage_end: i64, open: bool, now: i64) -> bool {
    let Some(end) = s.ended_ms else { return false };
    !open || footage_end >= end || now - end > 10 * 60_000
}

/// Some of its footage was made smaller (`shrink`) and shows less than it did:
/// the read made from the original stands, whatever a later version reads.
pub(crate) fn shrunk(s: &Session) -> bool {
    s.chunks.iter().any(|c| c.shrunk.is_some())
}

/// Does this report still need post-match work?
pub fn pending(s: &Session) -> bool {
    !s.footage_deleted && !shrunk(s) && s.read_problem.is_none() && !s.chunks.is_empty() && s.ended_ms.is_some() && (s.art < ART_VERSION || (s.results < RESULTS_VERSION && results_missing(s)) || rounds_wanted(s) || looks_wanted(s) || banners_wanted(s) || crate::madewith::wanted(s) || s.read_again)
}

/// A finished game the player asked to have read again, while that is still to
/// come or going on.
pub fn reading_again(s: &Session) -> bool {
    s.read_again && pending(s)
}

/// Whether reading a finished game again can make its report better: all of
/// its video is there as it was recorded, and so are its sharp pictures.
/// Without those it comes out worse (the 720p games of 2026-12-03). One that
/// couldn't be read has nothing to lose: whatever video it has will do. Nor does one
/// whose health bar was never seen, and how its HUD was drawn not known yet: it never
/// had its pictures (2026-12-27, a slanted HUD), and keeps its report unless the new
/// one is better (`read_worse`).
pub fn can_read_again(store: &Store, s: &Session) -> bool {
    let there = |c: &crate::session::ChunkRef| store.chunk_path(&c.file).exists();
    if s.ended_ms.is_none() || s.matches.is_empty() || s.chunks.is_empty() || s.footage_deleted || shrunk(s) || pending(s) || s.no_stats {
        return false;
    }
    if s.read_problem.is_some() { s.chunks.iter().any(there) } else { s.chunks.iter().all(there) && (bar_unknown(s) || has_pictures(store, s)) }
}

fn bar_unknown(s: &Session) -> bool {
    s.hud_problem.is_some() && s.layout.is_none_or(|l| l.slant.is_none())
}

/// Whether a read from the video alone knows less than the report there is: fewer
/// rows of the kill feed with both their names, fewer of your own elims, deaths,
/// assists or revives than it had (what the scoreboard didn't confirm may go), or a
/// score lost or lower: those only go up.
fn read_worse(new: &Session, old: &Session) -> bool {
    let known = |s: &Session| s.matches.iter().flat_map(|m| &m.kills).filter(|k| !k.duplicate && k.killer.is_some() && k.victim.is_some()).count();
    let own = |m: &crate::session::Match| [("elims", m.stats.elims), ("deaths", m.stats.deaths), ("assists", m.stats.assists), ("revives", m.stats.revives)];
    let board = |m: &crate::session::Match, stat: &str| m.scoreboards.iter().filter(|b| !b.rejected).filter_map(|b| b.row.get(stat)).max();
    // Per kind over the whole game: a round's start can move from one read to the other.
    let sum = |s: &Session, i: usize| s.matches.iter().map(|m| own(m)[i].1).sum::<i64>();
    let sure = |i: usize| old.matches.iter().map(|m| (own(m)[i], m)).map(|((stat, n), m)| board(m, stat).map_or(n, |b| n.min(b))).sum::<i64>();
    let scores = |s: &Session| [s.totals.combat, s.totals.support, s.totals.objective];
    known(new) < known(old) || (0..4).any(|i| sum(new, i) < sure(i)) || scores(new).iter().zip(scores(old)).any(|(n, o)| *n < o)
}

fn set_slant(s: &mut Session, slant: bool) {
    s.layout.get_or_insert_with(crate::layout::current).slant = Some(slant);
    if slant {
        // Looked for where a flat one is, nothing was found.
        s.loadouts = None;
    }
}

/// Every round has its sharp kill-feed and pop-up pictures: one a second, but
/// for the moments none is taken (9 in 10 seconds have one).
fn has_pictures(store: &Store, s: &Session) -> bool {
    let (from, to) = feed_span(s);
    let feed = store.feed_in(from, to);
    s.matches.iter().all(|m| {
        let round = m.started_ms..=m.ended_ms.or(s.ended_ms).unwrap_or(m.started_ms);
        let seconds = (round.end() - round.start()) / 1000;
        crate::feedpics::KINDS.iter().all(|(kind, _)| feed.iter().filter(|(t, k, _)| k == kind && round.contains(t)).count() as i64 * 2 > seconds)
    })
}

/// The player asks to have a finished game read again. Only noted here: it
/// waits its turn with the others (`pending`).
pub fn read_again(store: &Store, id: &str) -> Result<()> {
    store.edit(id, |s| {
        anyhow::ensure!(can_read_again(store, s), "This game can't be read again.");
        // From the start, whatever an earlier read left behind.
        remove_progress(store, id);
        s.read_problem = None;
        // One that never was read is simply still to be read.
        s.read_again = !rounds_wanted(s);
        Ok(())
    })?;
    Ok(())
}

/// A game about to be read is looked through for the name set now, which may
/// have been put right since it was played. One read before keeps the name it
/// has, unless your row on its boards is nearer to the one set now: a name
/// really changed in the game leaves older games alone. Nor does a name change
/// halfway through a read.
pub fn read_under(store: &Store, id: &str, name: &str) -> Result<()> {
    let s = store.load_session(id)?;
    if (rounds_wanted(&s) || s.read_again) && !progress_path(store, id).exists() && better_name(&s, name) {
        log::info!("post-match {id}: read for the name set now");
        store.edit(id, |s| {
            s.player_name = name.to_string();
            Ok(())
        })?;
    }
    Ok(())
}

fn better_name(s: &Session, name: &str) -> bool {
    if name.trim().is_empty() || name == s.player_name {
        return false;
    }
    let rows: Vec<&str> = s.matches.iter().flat_map(|m| &m.roster_reads).flat_map(|r| &r.rows).filter(|r| r.own).map(|r| r.name.as_str()).collect();
    if rows.is_empty() {
        return s.rounds == 0 || s.player_name.trim().is_empty();
    }
    let near = |n: &str| rows.iter().map(|r| crate::text::name_similarity(r, n)).fold(0.0, f32::max);
    near(name) > near(&s.player_name)
}

/// When a game's sharp pictures were taken: its rounds and a margin.
pub fn feed_span(s: &Session) -> (i64, i64) {
    let margin = crate::session::ROUND_MARGIN_MS;
    (s.started_ms - margin, s.ended_ms.map_or(i64::MAX, |e| e + margin))
}

/// Which footage read of the rounds a report had, for the record: a new one
/// doesn't read a game again. 2: it replaces what
/// the rounds had instead of only filling gaps.
pub const ROUNDS_VERSION: u32 = 2;

/// A game recorded without live text in rounds (its rounds' kills, deaths
/// and scoreboards are in the footage, health bar seen or not), or an older
/// game with no mode read. Never read yet: once read, no new version reads a
/// game again by itself.
fn rounds_wanted(s: &Session) -> bool {
    s.rounds == 0 && !shrunk(s) && (s.round_reading_off || s.mode.is_none())
}

/// Bump when the close looks after the round read change.
pub const LOOKS_VERSION: u32 = 1;

/// A game whose rounds the footage read, with the close looks for assists
/// and names still to run on them. They go with the read they belong to, as
/// the death-banner check does.
fn looks_wanted(s: &Session) -> bool {
    s.round_reading_off && s.rounds > 0 && s.looks == 0 && s.reads == READS_VERSION
}

/// Which death-banner check a report had, for the record.
pub const BANNERS_VERSION: u32 = 1;

/// A game whose rounds the footage read, with the death-banner check still
/// to run on them (it needs the round read's deaths first). It works the
/// rounds out again, so it goes with the read it belongs to: not on rounds
/// read another way (`read_another_way`).
fn banners_wanted(s: &Session) -> bool {
    s.round_reading_off && s.rounds > 0 && s.banners == 0 && s.reads == READS_VERSION
}

/// A game whose read stopped before the death-banner check, and which the app
/// now reads another way: it stays as it is, without the check, until the
/// owner has it read again.
pub fn read_another_way(s: &Session) -> bool {
    s.round_reading_off && s.rounds > 0 && s.banners == 0 && s.reads != READS_VERSION && !s.footage_deleted && !s.chunks.is_empty() && !shrunk(s)
}

/// A finished game whose kills, deaths and scoreboards are still to come
/// from its recording (the "Reading recording" tag).
pub fn reading_rounds(s: &Session) -> bool {
    s.round_reading_off && s.ended_ms.is_some() && !s.footage_deleted && s.read_problem.is_none() && !s.chunks.is_empty() && rounds_wanted(s)
}

/// Stretches of footage to read: each round in full and a margin either
/// side, always (the health bar seen or not). Overlaps are merged.
fn round_windows(s: &Session) -> Vec<(i64, i64)> {
    let mut w: Vec<(i64, i64)> = s
        .matches
        .iter()
        .map(|m| {
            let end = m.ended_ms.or(s.ended_ms).unwrap_or(m.started_ms);
            (m.started_ms - crate::session::ROUND_MARGIN_MS, end + crate::session::ROUND_MARGIN_MS)
        })
        .collect();
    w.sort();
    let mut out: Vec<(i64, i64)> = Vec::new();
    for (a, b) in w {
        match out.last_mut() {
            Some(l) if a <= l.1 => l.1 = l.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// Footage read again before a stopped read's mark: the reader warms up, and
/// anything it was still holding back at the stop is found again.
const RESUME_OVERLAP_MS: i64 = 20_000;
/// A round read keeps its place this often (footage time).
const PROGRESS_EVERY_MS: i64 = 5_000;

/// The way of reading a kept place was made with: bump when what is read, or
/// what a read means, changes, and a half-read game starts over (a finished
/// one keeps the read it has, see `read_another_way`). 3: a pop-up's title carries whether its score
/// line is there (`OcrLine::paid`); a read without it can't tell whose it is.
/// Vaults and cashouts (`crate::objectives`) and the steals by the bars
/// (`crate::cashbars`) came without a bump: nothing
/// read before them changed its meaning, a half-read game just has none in
/// its first part.
pub const READS_VERSION: u32 = 3;

/// How far a round read got, kept on disk so a stopped read (a game
/// started) carries on from there instead of starting over.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RoundProgress {
    /// The way of reading that made it (`READS_VERSION`).
    pub version: u32,
    /// Footage before this is read and settled.
    pub done_to_ms: i64,
    /// What it found there.
    pub sigs: Vec<Signal>,
    /// What its frames showed of the death banner.
    #[serde(default)]
    pub banners: BannerNotes,
    /// What of it couldn't be read.
    #[serde(default)]
    pub unread: Vec<(i64, i64)>,
}

impl RoundProgress {
    pub fn fresh() -> Self {
        Self { version: READS_VERSION, done_to_ms: i64::MIN, sigs: Vec::new(), banners: BannerNotes::default(), unread: Vec::new() }
    }

    /// The place to keep, read up to `t` after `prior`: the last
    /// `RESUME_OVERLAP_MS` may still be held back by the reader, so the mark
    /// is that much earlier (never earlier than before), with what was found
    /// before it. `found` is what this read found (all after `prior`'s mark).
    pub fn at(t: i64, prior: &RoundProgress, found: &[Signal]) -> Self {
        let done = t.saturating_sub(RESUME_OVERLAP_MS).max(prior.done_to_ms);
        let mut sigs = prior.sigs.clone();
        sigs.extend(found.iter().filter(|x| x.t() < done).cloned());
        Self { version: READS_VERSION, done_to_ms: done, sigs, banners: BannerNotes::default(), unread: Vec::new() }
    }
}

/// Time to keep the read's place: every `PROGRESS_EVERY_MS` of footage, and
/// at once when none is kept yet.
fn place_due(t: i64, last: Option<i64>) -> bool {
    last.is_none_or(|l| t - l >= PROGRESS_EVERY_MS)
}

/// The windows still to read after `done_to_ms`, each started the overlap
/// early.
fn windows_after(windows: &[(i64, i64)], done_to_ms: i64) -> Vec<(i64, i64)> {
    windows.iter().filter(|w| w.1 > done_to_ms).map(|&(a, b)| (a.max(done_to_ms.saturating_sub(RESUME_OVERLAP_MS)), b)).collect()
}

fn progress_path(store: &Store, id: &str) -> PathBuf {
    store.root.join("progress").join(format!("{}.json", crate::store::sanitize_id(id)))
}

/// A game's kept place, or a fresh start (none, unreadable, or kept by an
/// older way of reading).
pub fn load_progress(store: &Store, id: &str) -> RoundProgress {
    std::fs::read(progress_path(store, id))
        .ok()
        .and_then(|b| serde_json::from_slice::<RoundProgress>(&b).ok())
        .filter(|p| p.version == READS_VERSION)
        .unwrap_or_else(RoundProgress::fresh)
}

pub fn save_progress(store: &Store, id: &str, p: &RoundProgress) {
    let path = progress_path(store, id);
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(b) = serde_json::to_vec(p) {
        // Whole or not at all: a half-written place would lose it.
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, b).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

/// How much of a game's rounds a read that has reached `done_to_ms` has done.
pub fn round_percent(s: &Session, done_to_ms: i64) -> u8 {
    let w = round_windows(s);
    let total: i64 = w.iter().map(|(a, b)| b - a).sum();
    if total <= 0 {
        return 0;
    }
    let done: i64 = w.iter().map(|&(a, b)| done_to_ms.clamp(a, b) - a).sum();
    (done * 100 / total) as u8
}

/// The game being read now and how far along, for the "Reading recording"
/// tag.
static READING: std::sync::Mutex<Option<(String, u8)>> = std::sync::Mutex::new(None);

pub fn set_reading(now: Option<(&str, u8)>) {
    if let Ok(mut r) = READING.lock() {
        *r = now.map(|(id, p)| (id.to_string(), p));
    }
}

pub fn reading_now() -> Option<(String, u8)> {
    READING.lock().ok().and_then(|r| r.clone())
}

pub fn remove_progress(store: &Store, id: &str) {
    let _ = std::fs::remove_file(progress_path(store, id));
}

/// Read the rounds off the footage, every region a second as the live
/// reader does: what happened in them, and the mode. Carries on from
/// `from` and hands each new place to `keep_place`. Every frame goes by on
/// the way, so what they show of the death banner is noted in `banners`, and
/// what couldn't be read in `unread`. An error if that is all of it.
pub fn read_rounds(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf, feed: &[(i64, char, PathBuf)], from: &RoundProgress, banners: &SharedNotes, unread: &Unread, keep_place: &mut dyn FnMut(&RoundProgress), stop: &dyn Fn() -> bool) -> Result<Vec<Signal>> {
    if let Ok(mut n) = banners.lock() {
        *n = from.banners.clone();
    }
    if let Ok(mut u) = unread.lock() {
        *u = from.unread.clone();
    }
    let mut place = |t: i64, found: &[Signal]| {
        let banners = banners.lock().map(|n| n.clone()).unwrap_or_default();
        let at = RoundProgress::at(t, from, found);
        // The pictures are fetched ahead of the reading.
        let unread = within(&joined(unread), (i64::MIN, at.done_to_ms));
        keep_place(&RoundProgress { banners, unread, ..at })
    };
    let windows = round_windows(s);
    let found = read_windows(s, chunk_path, &windows, &[], feed, Some(banners), unread, None, RESULTS_STEP_MS, &|x| round_keep(s, x), from.done_to_ms, &mut place, stop)?;
    any_read(s, &windows, &joined(unread))?;
    let mut all = from.sigs.clone();
    all.extend(found);
    all.extend(read_first_card(s, chunk_path, &all, stop)?);
    if let Ok(n) = banners.lock() {
        all.extend(n.bar.iter().map(|&(t, to, red)| Signal::OwnBar { t, to, red }));
        all.extend(crate::cashbars::of_notes(&n.list).into_iter().map(|x| Signal::Steal { t: x.to_ms, one: x }));
    }
    Ok(all)
}

/// A ranked game's first card (your seed) can be gone before the footage read
/// of the round begins: with no seed on any other card, that stretch is looked
/// at too, the card's place alone. Nothing depends on it: what goes wrong is
/// left out, unless the read was stopped.
fn read_first_card(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf, read: &[Signal], stop: &dyn Fn() -> bool) -> Result<Vec<Signal>> {
    let ranked = s.ranked.is_some() || read.iter().any(|x| matches!(x, Signal::PlayerRs { .. } | Signal::RankedTable { .. }));
    let Some(first) = s.matches.first().filter(|_| ranked && crate::session::seed_read(s, read).is_none()) else { return Ok(Vec::new()) };
    let card = (first.started_ms - crate::session::CARD_BEFORE_MS, first.started_ms - crate::session::ROUND_MARGIN_MS);
    match read_windows(s, chunk_path, &[card], &[], &[], None, &Unread::default(), Some("killfeed"), CARD_STEP_MS, &|x| matches!(x, Signal::Seed { .. }), i64::MIN, &mut |_, _| {}, stop) {
        Err(e) if !stop() => {
            log::warn!("the card before the first round: {e:#}");
            Ok(Vec::new())
        }
        r => r,
    }
}

/// It stands for 18 s at least.
const CARD_STEP_MS: i64 = 2_000;

/// Debug: read one stretch of a game's footage as the round read does, every
/// signal kept (`hud-replay window`).
pub fn read_window(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf, feed: &[(i64, char, PathBuf)], from: i64, to: i64, step: i64) -> Result<Vec<Signal>> {
    read_windows(s, chunk_path, &[(from, to)], &[], feed, Some(&SharedNotes::default()), &Unread::default(), None, step, &|_| true, i64::MIN, &mut |_, _| {}, &|| false)
}

/// How often the stretches around teammates' kills are read for an ASSIST
/// pop-up, which shows only about a second.
const ASSIST_STEP_MS: i64 = 250;

/// The stretches of footage to read for ASSIST pop-ups around teammates'
/// kills (`crate::session::assist_moments`), overlapping ones joined.
fn assist_windows(moments: &[i64]) -> Vec<(i64, i64)> {
    let mut ts = moments.to_vec();
    ts.sort();
    let mut out: Vec<(i64, i64)> = Vec::new();
    for t in ts {
        let (a, b) = (t - crate::session::ASSIST_BEFORE_MS, t + crate::session::ASSIST_AFTER_MS);
        match out.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// Read the footage closely around teammates' kills with no assist on the
/// timeline: the ASSIST pop-ups found there. The video only: the sharp
/// pictures come a second apart and would cover the frames in between.
pub fn read_assists(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf, stop: &dyn Fn() -> bool) -> Result<Vec<Signal>> {
    let windows = assist_windows(&crate::session::assist_moments(s));
    if windows.is_empty() {
        return Ok(Vec::new());
    }
    read_windows(s, chunk_path, &windows, &[], &[], None, &Unread::default(), Some("center"), ASSIST_STEP_MS, &|x| matches!(x, Signal::Assist { .. }) || matches!(x, Signal::PopupHead { kind, .. } if kind == "assist"), i64::MIN, &mut |_, _| {}, stop)
}

/// The sharp pictures a pop-up can be in: it is first read this soon after it
/// came up, and shows this long.
const ASSIST_PICTURES_MS: std::ops::RangeInclusive<i64> = -1_000..=4_000;

/// The second look at an assist whose name no read gave, where teammates
/// killed more than one enemy at that moment (`crate::lobby::open_assists`):
/// its sharp pictures read once more, drawn another way
/// (`crate::ocr::read_title_again`). What it reads only chooses between those
/// enemies, and is thrown away unless it fits exactly one (`choose_assists`).
/// (round, time, letters) each.
fn read_open_assists(s: &Session, feed: &[(i64, char, PathBuf)]) -> Result<Vec<(usize, i64, Vec<String>)>> {
    let open: Vec<(usize, i64)> = s.matches.iter().enumerate().flat_map(|(i, m)| crate::lobby::open_assists(m).into_iter().map(move |t| (i, t))).collect();
    if open.is_empty() {
        return Ok(Vec::new());
    }
    let prof = crate::hud::HudProfile::default_profile();
    let Some((_, def)) = crate::ocr::region_order(&prof).into_iter().find(|(n, _)| n == "center") else { anyhow::bail!("no center region") };
    let ocr = crate::ocr::Ocr::new()?;
    let mut out = Vec::new();
    for (i, t) in open {
        let mut letters = Vec::new();
        for (_, _, p) in feed.iter().filter(|(pt, k, _)| *k == 'c' && ASSIST_PICTURES_MS.contains(&(pt - t))) {
            let Ok(pic) = crate::ocr::Image::load(p) else { continue };
            let frame = crate::ocr::prepare(&std::sync::Arc::new(crate::feedpics::pop_up_frame(&pic)), &Default::default());
            letters.extend(crate::detector::assist_letters(&crate::ocr::read_title_again(&ocr, &frame, def.scale)?));
        }
        out.push((i, t, letters));
    }
    Ok(out)
}

/// Names those assists by the letters read; how many got their name.
fn choose_assists(s: &mut Session, read: &[(usize, i64, Vec<String>)]) -> usize {
    let mut named = 0;
    for (i, t, letters) in read {
        let Some(m) = s.matches.get_mut(*i) else { continue };
        let name = crate::lobby::choose_assist(m, *t, letters);
        // No player's name in the log: it is part of the feedback.
        log::info!("the assist at {t} looked at again: {} reads, {}", letters.len(), if name.is_some() { "named" } else { "not named" });
        named += name.is_some() as usize;
    }
    named
}

#[cfg(test)]
pub fn name_assists(s: &mut Session, feed: &[(i64, char, PathBuf)]) -> Result<usize> {
    let read = read_open_assists(s, feed)?;
    Ok(choose_assists(s, &read))
}

/// What a round read keeps: the mode, everything that happened in the
/// rounds (the footage read owns them, whatever was read live), and your card
/// on the end screens: it is up for a second or two, right after the round.
fn round_keep(_s: &Session, x: &Signal) -> bool {
    matches!(x, Signal::Mode { .. } | Signal::TeamCard { .. }) || crate::session::round_content(x) || crate::session::rank_content(x)
}

/// Bump when the footage read of the results screens changes.
pub const RESULTS_VERSION: u32 = 4;
/// The results screens follow the last round's end; a frame a second.
const RESULTS_STEP_MS: i64 = 1_000;
pub const RESULTS_SPAN_MS: i64 = 3 * 60_000;
const RESULTS_LOOK_BACK_MS: i64 = 3 * 60_000;

/// A game with no map read, or a ranked game with no placement or new RS
/// read: they're on the results screens at the end of the footage (the map
/// also on the card at the start). The rank comes only from the RS the game
/// showed, so a missed one is always looked for. So is the end of a Team Deathmatch
/// that was left right after it.
fn results_missing(s: &Session) -> bool {
    no_winner(s) || s.map.is_none() || s.ranked.as_ref().is_some_and(|r| r.placement_read.is_none() || r.rs_after_read.is_none())
}

/// A Team Deathmatch nobody is known to have won. (Who has won a Quick Cash is on its
/// cash panel: `Session::settle_result`.)
fn no_winner(s: &Session) -> bool {
    s.mode.as_deref() == Some("Team Deathmatch") && matches!(s.result, None | Some(EndKind::Generic))
}

/// Stretches of footage to read: the results screens after the last round
/// (starting a while before its end, which is sometimes only caught on a
/// later summary screen, never before the last round began), and, with no
/// map read, the map card at the start of the game.
/// `seen_to`: how far there is anything to look at, video or stills.
fn results_windows(s: &Session, seen_to: i64) -> Vec<(i64, i64)> {
    let end = s.matches.last().and_then(|m| m.ended_ms).into_iter().chain(s.ended_ms).max().unwrap_or(s.started_ms);
    let from = (end - RESULTS_LOOK_BACK_MS).max(s.matches.last().map(|m| m.started_ms).unwrap_or(s.started_ms));
    let mut w = vec![(from, seen_to.min(end + RESULTS_SPAN_MS))];
    if s.map.is_none() {
        w.insert(0, (s.started_ms - MAP_CARD_SPAN_MS, (s.started_ms + MAP_CARD_SPAN_MS).min(from)));
    }
    w
}

/// The map card shows in the first minute or so of a game, and the loading
/// screen names the map about a minute before it. The game before ended longer
/// ago than this.
const MAP_CARD_SPAN_MS: i64 = 90_000;

/// The still taken nearest `t`, if one is within half a second or so (stills
/// come one a second; the video is read one frame a second too).
fn still_for(t: i64, stills: &[(i64, PathBuf)]) -> Option<&PathBuf> {
    stills.iter().filter(|(st, _)| (st - t).abs() <= 600).min_by_key(|(st, _)| (st - t).abs()).map(|(_, p)| p)
}

/// Which game's results screens to keep stills of, and until when: from the
/// moment a game's end is seen (`live` = the open game and when its end
/// showed) for `RESULTS_SPAN_MS`; never while a game is in play, nor once
/// none can come (`may_come`: THE FINALS is closed, or back in its lobby):
/// reading waits for them.
pub fn stills_wanted(current: Option<(String, i64)>, live: Option<(String, Option<i64>)>, may_come: bool, now: i64) -> Option<(String, i64)> {
    if !may_come {
        return None;
    }
    match live {
        Some((id, Some(end))) => Some((id, end + RESULTS_SPAN_MS)),
        Some((_, None)) => None,
        None => current.filter(|(_, until)| now <= *until),
    }
}

/// Read the results screens (and a missing map) off the footage, the full
/// frame as the live reader does. Full-size `stills` of the results screens
/// are read instead of the video where they cover. What neither gave goes to
/// `unread`.
pub fn read_results(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf, stills: &[(i64, PathBuf)], unread: &Unread, stop: &dyn Fn() -> bool) -> Result<Vec<Signal>> {
    // The video stops about 10 s after a game; the rank panel comes later,
    // on the stills only.
    let video_end = s.chunks.iter().map(|c| c.end_ms).max().unwrap_or(s.started_ms);
    let seen_to = stills.iter().map(|(t, _)| t + 1).max().unwrap_or(video_end).max(video_end);
    let keep = |s: &Signal| matches!(s, Signal::Placement { .. } | Signal::RsUpdate { .. } | Signal::FinalStats { .. } | Signal::TeamCard { .. } | Signal::Map { .. } | Signal::MatchEnd { kind: EndKind::Victory | EndKind::Out, .. });
    read_windows(s, chunk_path, &results_windows(s, seen_to), stills, &[], None, unread, Some("full"), RESULTS_STEP_MS, &keep, i64::MIN, &mut |_, _| {}, stop)
}

/// A moment of footage being read (`read_windows`).
struct Moment {
    window: usize,
    t: i64,
    sharp: Sharp,
    /// The kill feed's sharp picture lay dark under a menu.
    dimmed: bool,
    /// A TAB scoreboard that came and went between two reads
    /// (`Reader::boards_missed`).
    missed: bool,
}

/// What a scoreboard that came and went says: read by a detector of its own,
/// so the reads a second apart around it go on as if it wasn't there, and
/// the board is all that's taken from it.
#[derive(Default)]
struct MissedBoard(Option<(i64, crate::detector::Detector)>);

impl MissedBoard {
    fn feed(&mut self, prof: &crate::hud::HudProfile, player: &str, obs: &crate::types::Observation) -> Vec<Signal> {
        if self.0.as_ref().is_none_or(|(t, _)| *t != obs.t_ms) {
            self.0 = Some((obs.t_ms, crate::detector::Detector::new(prof.clone(), player)));
        }
        let Some((_, det)) = &mut self.0 else { return Vec::new() };
        det.feed(obs).into_iter().filter(|x| matches!(x, Signal::Scoreboard { .. } | Signal::Roster { .. } | Signal::BoardAt { .. })).collect()
    }
}

/// What of a moment's picture is sharp.
enum Sharp {
    /// Nothing to read there: the video gave no frame.
    NoPicture,
    /// All of it: a full-size still.
    Still,
    /// The video's frame, with sharp pictures of these boxes over it.
    Pasted(Vec<char>),
}

/// A moment as its file's thread hands it over (`fetch_run`).
struct Fetched {
    window: usize,
    t: i64,
    got: Got,
    /// `Moment::missed`.
    missed: bool,
    /// What the frames up to here showed of the banner.
    saw: Vec<Saw>,
}

enum Got {
    /// The full-size still that covers it (which needs no video).
    Still(crate::ocr::Image),
    /// The video's frame.
    Video(Kept),
    /// The video gave none.
    NoPicture,
    /// No moment: only what the frames after the last one showed.
    Rest,
}

impl Fetched {
    fn bytes(&self) -> usize {
        match &self.got {
            Got::Still(i) => i.bgra.len(),
            Got::Video(k) => k.bytes(),
            Got::NoPicture | Got::Rest => 0,
        }
    }
}

/// The picture of one moment, ready to read: the still, or the video's frame
/// with the sharp kill-feed and pop-up pictures taken then (`feed`) over the
/// video's blurrier copy of those boxes. And whether the kill feed's lay dark
/// under a menu.
fn moment_picture(layout: &crate::layout::HudLayout, got: Got, t: i64, feed: &[(i64, char, PathBuf)]) -> (Option<crate::ocr::Prepared>, Sharp, bool) {
    let mut dimmed = false;
    let mut layout = *layout;
    let (raw, sharp) = match got {
        Got::NoPicture | Got::Rest => return (None, Sharp::NoPicture, false),
        Got::Still(still) => (still, Sharp::Still),
        Got::Video(frame) => {
            let f = frame.view();
            let (w, h) = (f.w, f.h);
            let mut raw = crate::ocr::Image { width: w as u32, height: h as u32, bgra: f.to_bgra() };
            // The sharp pictures are straight already.
            layout = crate::ocr::straighten(&mut raw, &layout);
            let mut pasted = Vec::new();
            for (kind, p) in crate::feedpics::for_time(feed, t) {
                let Ok(pic) = crate::ocr::Image::load(&p) else { continue };
                dimmed |= kind == 'k' && crate::feedpics::dimmed(&pic);
                let b = crate::feedpics::place(kind, &layout, w as u32, h as u32);
                crate::feedpics::paste(&mut raw.bgra, w, h, &pic.bgra, pic.width as usize, pic.height as usize, b);
                pasted.push(kind);
            }
            (raw, Sharp::Pasted(pasted))
        }
    };
    // Read as the live reader does: the reference 16:9 1080p frame.
    (Some(crate::ocr::Prepared::new(&std::sync::Arc::new(raw), &layout)), sharp, dimmed)
}

/// Footage files decoded side by side: the video card does more of two at
/// once than of one. Without it, one: the processor has its hands full.
const FILES_AT_ONCE: usize = 2;
/// Threads turning frames into pictures to read.
const MAKERS: usize = 2;
/// Frames kept until their turn, at most: 40 seconds of them at 1080p, one a
/// second.
const AHEAD_BYTES: usize = 128 << 20;

/// One step of a read through a footage file.
enum Step {
    /// The picture at `t` (in the file listed there; None: only a still has it).
    Picture { window: usize, t: i64, chunk: Option<usize> },
    /// The frames from the last picture on, up to here, for the banner.
    Rest { window: usize, to: i64 },
}

/// The steps of a read, in order, cut where another file begins: each part can
/// be fetched by itself, since nothing is carried over from file to file.
fn runs_of(windows: &[(i64, i64)], times: impl Fn(i64, i64) -> Vec<i64>, chunk_at: impl Fn(i64) -> Option<usize>, has_still: impl Fn(i64) -> bool) -> Vec<Vec<Step>> {
    let mut runs: Vec<Vec<Step>> = Vec::new();
    let mut open = None;
    for (window, &(from, to)) in windows.iter().enumerate() {
        for t in times(from, to) {
            // A still needs no video: the rank panel comes after it stops.
            let chunk = chunk_at(t);
            if chunk.is_none() && !has_still(t) {
                continue;
            }
            if chunk.is_some() && chunk != open {
                if let Some(run) = runs.last_mut() {
                    run.push(Step::Rest { window, to });
                }
                runs.push(Vec::new());
                open = chunk;
            }
            if runs.is_empty() {
                runs.push(Vec::new());
            }
            if let Some(run) = runs.last_mut() {
                run.push(Step::Picture { window, t, chunk });
            }
        }
        if let Some(run) = runs.last_mut() {
            run.push(Step::Rest { window, to });
        }
    }
    runs
}

/// The room for frames fetched ahead of their turn. The file whose turn it is
/// always has room for one, so the read never stands still.
struct Room {
    held: std::sync::Mutex<Held>,
    changed: std::sync::Condvar,
}

#[derive(Default)]
struct Held {
    turn: usize,
    /// Bytes, of each file.
    of: Vec<usize>,
    closed: bool,
}

impl Room {
    fn new(files: usize) -> Self {
        Self { held: std::sync::Mutex::new(Held { of: vec![0; files], ..Held::default() }), changed: std::sync::Condvar::new() }
    }

    fn change(&self, f: impl FnOnce(&mut Held)) {
        f(&mut self.held.lock().unwrap_or_else(|e| e.into_inner()));
        self.changed.notify_all();
    }

    /// Waits for room. False: the read is over.
    fn take(&self, file: usize, bytes: usize) -> bool {
        let full = |h: &mut Held| !h.closed && h.of.iter().sum::<usize>() + bytes > AHEAD_BYTES && !(h.turn == file && h.of[file] == 0);
        let held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        let mut held = self.changed.wait_while(held, full).unwrap_or_else(|e| e.into_inner());
        held.of[file] += bytes;
        !held.closed
    }
}

/// Closes it on the way out, however that is: nobody waits on.
struct Closing<'a>(&'a Room);

impl Drop for Closing<'_> {
    fn drop(&mut self) {
        self.0.change(|h| h.closed = true);
    }
}

/// Does `runs` a few at once (`fetch`: one of them, handing over what it has;
/// it stops when the hand-over says false), and gives `take` all of it in
/// order, until that says false.
fn side_by_side(s: &Session, runs: &[Vec<Step>], fetch: impl Fn(&Decoder, &[Step], &mut dyn FnMut(Fetched) -> bool) + Sync, mut take: impl FnMut(Fetched) -> bool) {
    let room = Room::new(runs.len());
    std::thread::scope(|scope| {
        let _closing = Closing(&room);
        let (todo_tx, todo) = crossbeam_channel::unbounded();
        let mut files = Vec::new();
        for (i, run) in runs.iter().enumerate() {
            let (tx, rx) = crossbeam_channel::unbounded::<Option<Fetched>>();
            let _ = todo_tx.send((i, run, tx));
            files.push(rx);
        }
        drop(todo_tx);
        for n in 0..FILES_AT_ONCE.min(runs.len()) {
            let (todo, room, fetch) = (todo.clone(), &room, &fetch);
            scope.spawn(move || {
                crate::readahead::low_priority();
                let decoder = Decoder::of(s);
                if n > 0 && !decoder.on_card() {
                    return;
                }
                for (i, run, tx) in todo {
                    fetch(&decoder, run, &mut |f| room.take(i, f.bytes()) && tx.send(Some(f)).is_ok());
                    let _ = tx.send(None);
                }
            });
        }
        drop(todo);
        for (i, rx) in files.into_iter().enumerate() {
            room.change(|h| h.turn = i);
            loop {
                let f = match rx.recv() {
                    Ok(Some(f)) => f,
                    Ok(None) => break,
                    // Its thread crashed, which the scope passes on: nothing
                    // after the gap is read.
                    Err(_) => return,
                };
                let bytes = f.bytes();
                room.change(|h| h.of[i] -= bytes);
                if !take(f) {
                    return;
                }
            }
        }
    });
}

/// Another program can hold a file for a moment (a virus scan of a new one).
const OPEN_TRIES: usize = 3;
const OPEN_AGAIN: std::time::Duration = std::time::Duration::from_millis(300);
/// This many pictures missing in a row: the file is broken there. (A whole
/// one ends within 50 ms of its listed end.)
const NO_PICTURES: usize = 3;

/// Opens a footage file for the rounds or the results. None: gone, or it
/// won't open.
fn open_footage(decoder: &Decoder, path: &std::path::Path) -> Option<Reader> {
    for n in 1.. {
        match decoder.open(path) {
            Ok(r) => return Some(r),
            Err(e) if n >= OPEN_TRIES || !path.exists() => {
                log::warn!("footage can't be read: {e:#}");
                return None;
            }
            Err(_) => std::thread::sleep(OPEN_AGAIN),
        }
    }
    None
}

/// The stretches noted so far, in order and joined.
fn joined(unread: &Unread) -> Vec<(i64, i64)> {
    join(unread.lock().map(|u| u.clone()).unwrap_or_default())
}

fn join(mut spans: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    spans.sort();
    let mut out: Vec<(i64, i64)> = Vec::new();
    for (a, b) in spans {
        match out.last_mut() {
            Some(l) if a <= l.1 => l.1 = l.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// The parts of `spans` in [a, b].
fn within(spans: &[(i64, i64)], (a, b): (i64, i64)) -> Vec<(i64, i64)> {
    spans.iter().map(|&(x, y)| (x.max(a), y.min(b))).filter(|(x, y)| x < y).collect()
}

/// What `spans` leaves of `windows`, but for slivers (files don't join to
/// the millisecond).
fn left(windows: &[(i64, i64)], spans: &[(i64, i64)]) -> Vec<(i64, i64)> {
    const SLIVER_MS: i64 = 2_000;
    let mut out = Vec::new();
    for &w in windows {
        let mut at = w.0;
        for (a, b) in within(spans, w) {
            out.push((at, a));
            at = b;
        }
        out.push((at, w.1));
    }
    out.retain(|(a, b)| b - a >= SLIVER_MS);
    out
}

/// The game's recording as listed, whether it can be read or not.
fn listed(s: &Session) -> Vec<(i64, i64)> {
    join(s.chunks.iter().map(|c| (c.start_ms, c.end_ms)).collect())
}

/// Some of its recording couldn't be read. Time when nothing was recorded, as
/// after the last file, is in `unread` too, but no footage has more on that.
pub(crate) fn footage_unread(s: &Session) -> bool {
    !s.unread_parts.is_empty() || listed(s).into_iter().any(|c| !within(&s.unread, c).is_empty())
}

/// A stretch of a round without a picture.
#[derive(Debug, PartialEq)]
pub struct Hole {
    pub round: u32,
    pub from_ms: i64,
    pub to_ms: i64,
    /// The video file that should have it, where one is listed.
    pub file: Option<String>,
    pub why: &'static str,
}

/// Every hole in the recording of a game's rounds. No video is opened: what
/// couldn't be read is known from the read. None once its videos were deleted.
pub fn holes(store: &Store, s: &Session) -> Vec<Hole> {
    let mut out = Vec::new();
    for m in s.matches.iter().filter(|_| !s.footage_deleted) {
        let round = (m.started_ms, m.ended_ms.or(s.ended_ms).unwrap_or(m.started_ms));
        let mut add = |of: Vec<(i64, i64)>, file: Option<&String>, why| out.extend(left(&of, &[]).into_iter().map(|(from_ms, to_ms)| Hole { round: m.index, from_ms, to_ms, file: file.cloned(), why }));
        for c in &s.chunks {
            let there = within(&[(c.start_ms, c.end_ms)], round);
            if store.chunk_path(&c.file).exists() {
                add(there.iter().flat_map(|&t| within(&s.unread, t)).collect(), Some(&c.file), "couldn't be opened or read");
            } else {
                add(there, Some(&c.file), "the file is gone");
            }
        }
        add(left(&[round], &listed(s)), None, "no finished file");
    }
    out.sort_by_key(|h| h.from_ms);
    out
}

/// An error unless some of the recording of these stretches was read: a read
/// that saw nothing knows nothing about them.
fn any_read(s: &Session, windows: &[(i64, i64)], lost: &[(i64, i64)]) -> Result<()> {
    let there: Vec<_> = windows.iter().flat_map(|&w| within(&listed(s), w)).collect();
    if !windows.is_empty() && left(&there, lost).is_empty() {
        anyhow::bail!("none of the recording of its rounds could be read");
    }
    Ok(())
}

/// An error unless one of the game's video files opens: with none, nothing
/// can be read, and nothing about the report may change.
fn any_opens(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf) -> Result<()> {
    let decoder = Decoder::of(s);
    let mut why = None;
    for c in &s.chunks {
        let path = chunk_path(&c.file);
        if !path.exists() {
            why.get_or_insert_with(|| format!("{} is missing", c.file));
            continue;
        }
        match decoder.open(&path) {
            Ok(_) => return Ok(()),
            Err(e) => {
                log::warn!("footage can't be read: {e:#}");
                why.get_or_insert_with(|| format!("{} won't open", c.file));
            }
        }
    }
    anyhow::bail!("none of its video files could be opened ({})", why.unwrap_or_default())
}

/// What a results read can miss, in words.
const LOST_RESULTS: &str = "the results screens";
const LOST_START: &str = "the start of the game";

/// Notes what of the results screens (and the map card) couldn't be read.
fn note_unread_results(s: &mut Session, lost: &[(i64, i64)]) {
    s.unread_parts.retain(|p| p != LOST_RESULTS && p != LOST_START);
    let (Some(first), Some(last)) = (s.matches.first(), s.matches.last()) else { return };
    let (start, end) = (first.started_ms, last.ended_ms.or(s.ended_ms).unwrap_or(last.started_ms));
    if lost.iter().any(|l| l.0 < start) {
        s.unread_parts.push(LOST_START.into());
    }
    if lost.iter().any(|l| l.1 > end) {
        s.unread_parts.push(LOST_RESULTS.into());
    }
}

/// Stretches of the rounds in words: "2:10 to 3:05 of Match 1".
fn parts_said(s: &Session, lost: &[(i64, i64)]) -> Vec<String> {
    let clock = |ms: i64| format!("{}:{:02}", ms / 60_000, ms / 1000 % 60);
    let mut out = Vec::new();
    let mut rounds = Vec::new();
    for m in &s.matches {
        let round = (m.started_ms, m.ended_ms.or(s.ended_ms).unwrap_or(m.started_ms));
        rounds.push(round);
        for l in within(lost, round) {
            out.push(if l == round { format!("all of {}", m.label) } else { format!("{} to {} of {}", clock(l.0 - round.0), clock(l.1 - round.0), m.label) });
        }
    }
    if out.is_empty() && !left(&round_windows(s).into_iter().flat_map(|w| within(lost, w)).collect::<Vec<_>>(), &rounds).is_empty() {
        out.push("the seconds around a round".into());
    }
    out
}

/// Notes what a read of the rounds had no picture of: where it couldn't be
/// read (`lost`), and where nothing was recorded.
fn note_unread_rounds(s: &mut Session, lost: &[(i64, i64)]) {
    s.unread_parts.retain(|p| p == LOST_RESULTS || p == LOST_START);
    s.unread_parts.extend(parts_said(s, lost));
    let windows = round_windows(s);
    let mut unread: Vec<_> = windows.iter().flat_map(|&w| within(lost, w)).collect();
    unread.extend(left(&windows, &listed(s)));
    s.unread = join(unread);
}

/// Two read halves of one game become one (`merge_continuation`): what
/// couldn't be read in either. `note_unread_joined` words it once the rounds
/// are one.
pub(crate) fn join_unread(prev: &mut Session, cur: &Session) {
    let lost = |s: &Session| listed(s).into_iter().flat_map(|c| within(&s.unread, c)).collect::<Vec<_>>();
    prev.unread = join([lost(prev), lost(cur)].concat());
    prev.unread_parts.retain(|p| p == LOST_START);
    prev.unread_parts.extend(cur.unread_parts.iter().filter(|p| *p == LOST_RESULTS).cloned());
}

/// Those stretches in the joined game's own rounds and times, and the time
/// between the halves, when nothing was recorded.
pub(crate) fn note_unread_joined(s: &mut Session) {
    let lost = std::mem::take(&mut s.unread);
    note_unread_rounds(s, &lost);
}

/// Notes what of the rounds the banner check couldn't read, if the round read
/// could. The banners seen, with those an earlier check saw there.
fn banners_noted(s: &mut Session, lost: &[(i64, i64)], seen: &[crate::session::DeathBanner]) -> Vec<crate::session::DeathBanner> {
    let more = parts_said(s, &left(lost, &s.unread));
    s.unread_parts.extend(more);
    s.unread = join(s.unread.iter().chain(lost).copied().collect());
    let mut out = seen.to_vec();
    let kept = |b: &&crate::session::DeathBanner| s.unread.iter().any(|u| (u.0..=u.1).contains(&b.start_ms)) && !seen.iter().any(|x| x.start_ms <= b.end_ms && b.start_ms <= x.end_ms);
    out.extend(s.death_banners.iter().filter(kept).cloned());
    out.sort_by_key(|b| b.start_ms);
    out
}

/// Read stretches of footage a frame a second, through the live detector:
/// one region (`only`) or all of them. Full-size `stills` stand in for the
/// video where they cover. Stops with an error when `stop` says so. Only
/// what comes at or after `done_to_ms` is read (and kept); `place` hears
/// how far it got every `PROGRESS_EVERY_MS`, with what it found so far.
/// `banners`: note what every frame of the windows shows of the death banner.
/// `unread`: hears where the footage is listed and gave no picture.
#[allow(clippy::too_many_arguments)]
fn read_windows(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf, windows: &[(i64, i64)], stills: &[(i64, PathBuf)], feed: &[(i64, char, PathBuf)], banners: Option<&SharedNotes>, unread: &Unread, only: Option<&str>, step: i64, keep: &dyn Fn(&Signal) -> bool, done_to_ms: i64, place: &mut dyn FnMut(i64, &[Signal]), stop: &dyn Fn() -> bool) -> Result<Vec<Signal>> {
    let windows = &windows_after(windows, done_to_ms)[..];
    let keep = |x: &Signal| x.t() >= done_to_ms && keep(x);
    let mut last_place: Option<i64> = None;
    if stop() {
        anyhow::bail!("stopped: a game started");
    }
    let cache = read_cache_path(s, windows, feed, only, step);
    if let Some(path) = cache.as_ref().filter(|p| p.exists()) {
        // What the frames showed of the bar, kept beside the reads.
        if let (Some(n), Ok(b)) = (banners, std::fs::read(path.with_extension("bar"))) {
            if let Ok(mut n) = n.lock() {
                n.bar = serde_json::from_slice(&b)?;
                if let Ok(b) = std::fs::read(path.with_extension("hp")) {
                    n.hp = serde_json::from_slice(&b)?;
                }
                if let Ok(b) = std::fs::read(path.with_extension("list")) {
                    n.list = serde_json::from_slice(&b)?;
                }
                if let Ok(b) = std::fs::read(path.with_extension("ring")) {
                    n.holds = serde_json::from_slice(&b)?;
                }
                if let Ok(b) = std::fs::read(path.with_extension("dim")) {
                    n.dimmed = serde_json::from_slice(&b)?;
                }
            }
        }
        return replay_reads(s, path, windows, step, &keep, place, stop);
    }
    let mut record = match &cache {
        Some(path) => Some((std::io::BufWriter::new(std::fs::File::create(path.with_extension("part"))?), path.clone())),
        None => None,
    };
    let lost_before = joined(unread);
    // A file that's gone only stands where no other covers.
    let mut chunks: Vec<_> = s.chunks.iter().map(|c| (c.clone(), chunk_path(&c.file))).collect();
    chunks.sort_by_key(|(_, p)| !p.exists());
    let prof = crate::hud::HudProfile::default_profile();
    let regions: Vec<_> = crate::ocr::region_order(&prof).into_iter().filter(|(n, _)| only.is_none_or(|o| n == o)).collect();
    if regions.is_empty() {
        anyhow::bail!("no {only:?} region");
    }
    let mut out = Vec::new();
    let mut sharp_used = 0usize;
    let mut video_reads = 0usize;
    let mut pic_times: Vec<i64> = feed.iter().map(|(t, ..)| *t).collect();
    pic_times.dedup();
    // A TAB scoreboard that came and went between two reads: read on its own
    // frame, the board alone.
    let board_regions: Vec<usize> = (0..regions.len()).filter(|&i| regions[i].0 == "full" || regions[i].0.starts_with("sb_")).collect();
    let watched = banners.is_some();
    let chunks = &chunks;
    let runs = runs_of(windows, |from, to| read_times(from, to, step, &pic_times).into_iter().map(|(t, _)| t).collect(), |t| chunks.iter().position(|(c, _)| c.start_ms <= t && c.end_ms > t), |t| still_for(t, stills).is_some());
    let lost = |c: &crate::session::ChunkRef, from: i64, to: i64| add_unread(unread, (from - 2 * step).max(c.start_ms), (to + 2 * step).min(c.end_ms));
    let fetch_run = |decoder: &Decoder, run: &[Step], give: &mut dyn FnMut(Fetched) -> bool| {
        let file = run.iter().find_map(|x| if let Step::Picture { chunk, .. } = x { *chunk } else { None }).map(|i| &chunks[i]);
        // None: it wouldn't open.
        let open = file.and_then(|(_, p)| open_footage(decoder, p));
        if let (Some(r), Some((c, _)), true) = (&open, file, watched) {
            r.watch_banner(c);
        }
        let mut hand = |window: usize, t: i64, got: Got, missed: bool| give(Fetched { window, t, got, missed, saw: open.as_ref().map(|r| r.saw()).unwrap_or_default() });
        // The times in a row it had no picture for, up to now.
        let mut blank: Vec<i64> = Vec::new();
        for x in run {
            let (window, last) = match *x {
                Step::Rest { window, to } => {
                    if let (Some(r), Some((c, _)), true) = (&open, file, watched) {
                        r.watch_on_to(to - c.start_ms);
                    }
                    (window, (to, Got::Rest))
                }
                Step::Picture { window, t, chunk } => {
                    let c = chunk.and(file).map(|(c, _)| c);
                    let r = chunk.and(open.as_ref());
                    let got = match still_for(t, stills).and_then(|p| crate::ocr::Image::load(p).ok()) {
                        Some(still) => Got::Still(still),
                        None => r.zip(c).and_then(|(r, c)| frame_at(r, t - c.start_ms, |f| f.keep())).map_or(Got::NoPicture, Got::Video),
                    };
                    if let Some(r) = r {
                        r.board_read();
                    }
                    (window, (t, got))
                }
            };
            for (ms, frame) in open.as_ref().map(|r| r.boards_missed()).unwrap_or_default() {
                if !hand(window, file.map_or(0, |(c, _)| c.start_ms) + ms, Got::Video(frame), true) {
                    return;
                }
            }
            let (t, got) = last;
            if let Step::Picture { chunk, .. } = *x {
                let c = chunk.and(file).map(|(c, _)| c);
                let r = chunk.and(open.as_ref());
                match (&got, c) {
                    (Got::NoPicture, Some(c)) if r.is_none_or(|r| r.broke()) => lost(c, t, t),
                    (Got::NoPicture, Some(c)) => {
                        blank.push(t);
                        if blank.len() >= NO_PICTURES {
                            lost(c, blank[0], t);
                        }
                    }
                    _ => blank.clear(),
                }
                if r.is_none() && matches!(got, Got::NoPicture) {
                    continue;
                }
            }
            if !hand(window, t, got, false) {
                return;
            }
        }
    };
    let picture = |(window, t, got, missed): (usize, i64, Got, bool)| {
        let layout = s.hud_layout_at(t);
        let (img, sharp, dimmed, regions) = if missed {
            (moment_picture(&layout, got, t, &[]).0, Sharp::Pasted(Vec::new()), false, board_regions.clone())
        } else {
            let (img, sharp, dimmed) = moment_picture(&layout, got, t, feed);
            (img, sharp, dimmed, (0..regions.len()).collect())
        };
        crate::readahead::Picture { note: Moment { window, t, sharp, dimmed, missed }, img, regions }
    };
    // The files side by side, and their pictures made by a few threads, all in order.
    let fetch = |give: &mut dyn FnMut(crate::readahead::Picture<Moment>) -> bool| {
        std::thread::scope(|scope| {
            let (todo_tx, todo) = crossbeam_channel::unbounded();
            let (order_tx, order) = crossbeam_channel::bounded::<crossbeam_channel::Receiver<_>>(MAKERS);
            for _ in 0..MAKERS {
                let (todo, picture) = (todo.clone(), &picture);
                scope.spawn(move || {
                    crate::readahead::low_priority();
                    for (f, reply) in todo {
                        let reply: crossbeam_channel::Sender<_> = reply;
                        let _ = reply.send(picture(f));
                    }
                });
            }
            drop(todo);
            let (runs, fetch_run) = (&runs, &fetch_run);
            scope.spawn(move || {
                side_by_side(s, runs, fetch_run, |f| {
                    if let Some(Ok(mut n)) = banners.map(|n| n.lock()) {
                        f.saw.into_iter().for_each(|x| n.add(x));
                    }
                    if matches!(f.got, Got::Rest) {
                        return true;
                    }
                    let (reply, made) = crossbeam_channel::bounded(1);
                    todo_tx.send(((f.window, f.t, f.got, f.missed), reply)).is_ok() && order_tx.send(made).is_ok()
                });
            });
            for made in order {
                // One that crashed ends the read there (the scope passes it on).
                if !made.recv().is_ok_and(&mut *give) {
                    return;
                }
            }
        });
    };
    // One detector per window; the last window's rows are settled at the end.
    let mut det: Option<(usize, crate::detector::Detector)> = None;
    let mut board = MissedBoard::default();
    crate::readahead::read(&prof, &regions, only.is_none(), fetch, |m, reads| {
        let Moment { window, t, sharp, dimmed, missed } = m;
        if stop() {
            anyhow::bail!("stopped: a game started");
        }
        if det.as_ref().is_none_or(|(w, _)| *w != window) {
            if let Some((_, mut d)) = det.take() {
                out.extend(d.flush(i64::MAX).into_iter().filter(|x| keep(x)));
            }
        }
        let (_, det) = det.get_or_insert_with(|| (window, crate::detector::Detector::new(prof.clone(), &s.player_name)));
        if let Sharp::Pasted(kinds) = &sharp {
            sharp_used += kinds.len();
        }
        if let (true, Some(Ok(mut n))) = (dimmed, banners.map(|n| n.lock())) {
            n.dimmed.push(t);
        }
        for (i, (name, _)) in regions.iter().enumerate().filter(|(i, _)| reads.asked(*i)) {
            // This region came from the video: no full still, and no
            // sharp picture of its box pasted over it.
            let video = matches!(&sharp, Sharp::Pasted(kinds) if region_pic(name).is_none_or(|k| !kinds.contains(&k)));
            if video && region_pic(name).is_some() {
                video_reads += 1;
            }
            let (lines, close) = match reads.take(i)? {
                Ok(l) => l,
                Err(e) => {
                    // One unreadable frame: skip it, don't fail the read.
                    log::warn!("footage read at {t}: {e:#}");
                    continue;
                }
            };
            // What was read close up comes first.
            let close = close.map(|(name, l)| (name.to_string(), l));
            for (name, lines) in close.into_iter().chain(std::iter::once((name.clone(), lines))) {
                if let Some((w, _)) = record.as_mut() {
                    use std::io::Write;
                    serde_json::to_writer(&mut *w, &CachedRead { w: window, t, r: name.clone(), l: lines.clone(), v: video, m: missed })?;
                    w.write_all(b"\n")?;
                }
                let obs = crate::types::Observation { video, t_ms: t, region: name, lines };
                let sigs = if missed { board.feed(&prof, &s.player_name, &obs) } else { det.feed(&obs) };
                out.extend(sigs.into_iter().filter(|x| keep(x)));
            }
        }
        if place_due(t + step, last_place) {
            last_place = Some(t + step);
            place(t + step, &out);
        }
        Ok(())
    })?;
    if let Some((_, mut d)) = det {
        out.extend(d.flush(i64::MAX).into_iter().filter(|x| keep(x)));
    }
    if !feed.is_empty() {
        log::info!("footage read used {sharp_used} sharp kill-feed / pop-up pictures of {}; {video_reads} kill-feed / pop-up reads from the video", feed.len());
    }
    if let Some((w, path)) = record.filter(|_| joined(unread) == lost_before) {
        // Named only once whole: a part left by a stopped read is never replayed.
        w.into_inner().map_err(|e| anyhow::anyhow!("read cache: {e}"))?.sync_all()?;
        std::fs::rename(path.with_extension("part"), &path)?;
        if let Some(Ok(n)) = banners.map(|n| n.lock()) {
            std::fs::write(path.with_extension("bar"), serde_json::to_vec(&n.bar)?)?;
            std::fs::write(path.with_extension("hp"), serde_json::to_vec(&n.hp)?)?;
            std::fs::write(path.with_extension("list"), serde_json::to_vec(&n.list)?)?;
            std::fs::write(path.with_extension("ring"), serde_json::to_vec(&n.holds)?)?;
            std::fs::write(path.with_extension("dim"), serde_json::to_vec(&n.dimmed)?)?;
        }
    }
    Ok(out)
}

/// The times to read in [from, to): every sharp picture at the time it was
/// taken (`pics`, oldest first), and, a step apart, the video where none of
/// the window's pictures is within 3/4 of a step (the death screen, a
/// skipped picture, a game without pictures): (time, from the video).
fn read_times(from: i64, to: i64, step: i64, pics: &[i64]) -> Vec<(i64, bool)> {
    let mine: Vec<i64> = pics.iter().copied().filter(|t| (from..to).contains(t)).collect();
    let gap = step * 3 / 4;
    let mut out: Vec<(i64, bool)> = mine.iter().map(|&t| (t, false)).collect();
    let mut t = from;
    while t < to {
        if !mine.iter().any(|&p| (p - t).abs() <= gap) {
            out.push((t, true));
        }
        t += step;
    }
    out.sort();
    out.dedup_by_key(|x| x.0);
    out
}

/// The sharp picture kind (`crate::feedpics::KINDS`) that covers a reading
/// region, if one does: the kill feed, the centre pop-up band.
fn region_pic(region: &str) -> Option<char> {
    match region {
        "killfeed" => Some('k'),
        "center" => Some('c'),
        _ => None,
    }
}

/// One reader result saved by `read_windows`: window, time, region, lines.
#[derive(serde::Serialize, serde::Deserialize)]
struct CachedRead {
    w: usize,
    t: i64,
    r: String,
    l: Vec<crate::types::OcrLine>,
    /// Read from the video (`Observation::video`).
    #[serde(default)]
    v: bool,
    /// Of a scoreboard that came and went (`Moment::missed`).
    #[serde(default)]
    m: bool,
}

/// Dev testing only (`FR_READ_CACHE=<dir>`, never set by the app): where one
/// read pass of a game saves what the reader gave for every picture, and,
/// once that file is whole, replays it instead of reading again. A pass is
/// told apart by the game, the region read, the step and the windows. Only
/// for testing what comes after the reader (rows, timeline): a change to
/// the reader or its picture steps needs a new cache folder.
fn read_cache_path(s: &Session, windows: &[(i64, i64)], feed: &[(i64, char, PathBuf)], only: Option<&str>, step: i64) -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("FR_READ_CACHE")?);
    let _ = std::fs::create_dir_all(&dir);
    // FNV-1a over the windows and the sharp pictures' times. A pass of an
    // older way of reading never matches (`READS_VERSION`).
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for x in windows.iter().flat_map(|&(a, b)| [a, b]).chain(feed.iter().map(|(t, ..)| *t)) {
        for byte in x.to_le_bytes() {
            h = (h ^ byte as u64).wrapping_mul(0x0100_0000_01b3);
        }
    }
    Some(dir.join(format!("{}_{}_{}_v{READS_VERSION}_{h:016x}.jsonl", s.id, only.unwrap_or("all"), step)))
}

/// `read_windows` from a saved pass: the same reads fed to the detector in
/// the same order, no video opened and nothing read.
fn replay_reads(s: &Session, path: &std::path::Path, windows: &[(i64, i64)], step: i64, keep: &dyn Fn(&Signal) -> bool, place: &mut dyn FnMut(i64, &[Signal]), stop: &dyn Fn() -> bool) -> Result<Vec<Signal>> {
    let text = std::fs::read_to_string(path)?;
    let reads: Vec<CachedRead> = text.lines().filter(|l| !l.is_empty()).map(serde_json::from_str).collect::<Result<_, _>>()?;
    let prof = crate::hud::HudProfile::default_profile();
    let mut out = Vec::new();
    let mut last_place: Option<i64> = None;
    let mut board = MissedBoard::default();
    for wi in 0..windows.len() {
        let mut det = crate::detector::Detector::new(prof.clone(), &s.player_name);
        let mine: Vec<&CachedRead> = reads.iter().filter(|r| r.w == wi).collect();
        for (i, r) in mine.iter().enumerate() {
            if stop() {
                anyhow::bail!("stopped: a game started");
            }
            let obs = crate::types::Observation { video: r.v, t_ms: r.t, region: r.r.clone(), lines: r.l.clone() };
            let sigs = if r.m { board.feed(&prof, &s.player_name, &obs) } else { det.feed(&obs) };
            out.extend(sigs.into_iter().filter(|x| keep(x)));
            if mine.get(i + 1).is_none_or(|n| n.t != r.t) {
                let t = r.t + step;
                if place_due(t, last_place) {
                    last_place = Some(t);
                    place(t, &out);
                }
            }
        }
        out.extend(det.flush(i64::MAX).into_iter().filter(|x| keep(x)));
    }
    log::info!("read cache: replayed {} reads from {}", reads.len(), path.display());
    Ok(out)
}

/// The report to grab the map's loading-screen picture from, if one is due:
/// the banner step hasn't run yet, or the footage just named a map the game
/// didn't have when it ran.
fn art_source(s: &Session, results: Option<&[Signal]>) -> Option<Session> {
    let found = s.map.is_none().then(|| results?.iter().find_map(|x| match x {
        Signal::Map { name, .. } => Some(name.clone()),
        _ => None,
    })).flatten();
    if s.art >= ART_VERSION && found.is_none() {
        return None;
    }
    let mut src = s.clone();
    if src.map.is_none() {
        src.map = found;
    }
    Some(src)
}

/// What the results screens said, onto the report.
fn apply_results(s: &mut Session, sigs: &[Signal]) -> bool {
    let before = (s.ranked.clone(), s.map.clone(), s.result, s.cards.len());
    for sig in sigs {
        match sig {
            Signal::Map { name, .. } if s.map.is_none() => {
                s.map = Some(name.clone());
                for m in &mut s.matches {
                    m.map.get_or_insert_with(|| name.clone());
                }
            }
            Signal::MatchEnd { kind, text, .. } if no_winner(s) => {
                s.result = Some(*kind);
                if let Some(m) = s.matches.last_mut().filter(|m| matches!(m.end_kind, None | Some(EndKind::Generic))) {
                    (m.end_kind, m.end_text) = (Some(*kind), Some(text.clone()));
                }
            }
            Signal::Placement { place, .. } if s.ranked.as_ref().is_some_and(|r| r.placement_read.is_none()) => crate::session::apply_placement(s, *place),
            Signal::RsUpdate { .. } => {
                crate::session::apply_rs_update(s, sig);
            }
            Signal::FinalStats { .. } if s.overview.is_none() && !s.matches.iter().any(|m| m.scoreboards.iter().any(|x| x.final_screen)) => {
                crate::session::apply_final(s, sig);
            }
            Signal::TeamCard { .. } => {
                crate::session::apply_final(s, sig);
            }
            _ => {}
        }
    }
    (s.ranked.clone(), s.map.clone(), s.result, s.cards.len()) != before
}

/// When to read the bar after it comes up: "ELIMINATED BY: <killer>"
/// shows for about two seconds, then the respawn countdown.
const BANNER_TEXT_AT_MS: [i64; 4] = [150, 500, 1_000, 1_600];
/// A name is looked at once more this much later: as the bar slides in, the game
/// shows who eliminated you the time before, for a frame (SYS$HORIZON, 2026-12-30
/// 14:32, 5:33: "DPDIDDLAP", then "HNBEANJ").
const BANNER_NAME_AGAIN_MS: i64 = 200;
/// The close look for a missed death: every frame of the kill feed this far
/// either side of its banner.
const CLOSE_LOOK_BEFORE_MS: i64 = 4_000;
const CLOSE_LOOK_AFTER_MS: i64 = 4_000;
/// A row of this death shows from about when its banner comes up.
const CLOSE_LOOK_NEW_MS: i64 = 1_500;

/// What the bar says: (Some(true) "ELIMINATED BY", Some(false) only the
/// respawn countdown, None nothing read; the killer named after "BY").
fn banner_text(lines: &[crate::types::OcrLine]) -> (Option<bool>, Option<String>) {
    // The bar's lettering is stylised: "ELIMINATED BY" reads as
    // "fliMINATfDBV", "RESPAWN AVAILABLE IN" as "RfSPAWNAVAIUB1f1N".
    let alnum = |t: &str| t.to_uppercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>();
    let mut respawn = false;
    for (i, l) in lines.iter().enumerate() {
        if let Some(h) = l.words.iter().position(|w| crate::text::is_bar_heading(&w.text)) {
            // The name after it, on its line or the next (a clan tag box in
            // front of it dropped; one read on a line of its own stays, for
            // the lobby to tell apart).
            let rest: Vec<&str> = l.words[h + 1..].iter().map(|w| w.text.as_str()).chain(lines[i + 1..].iter().map(|l| l.text.as_str())).collect();
            let after = rest.join(" ");
            // "ELIMINATED SELF": no "BY" and no name.
            if after.split_whitespace().next().is_some_and(crate::text::is_bar_self) && !alnum(&l.words[h].text).ends_with("BY") {
                return (Some(true), Some(crate::session::BAR_SELF.to_string()));
            }
            // The "BY" can be a word of its own.
            let glued = alnum(&l.words[h].text).ends_with("BY");
            let by = after.get(..2).is_some_and(|b| b.eq_ignore_ascii_case("BY")) && !after[2..].starts_with(char::is_alphanumeric);
            let mut after = if by && !glued { &after[2..] } else { &after };
            // "ELIMINATED BY A HAZARD" has no colon: there is no name.
            if !after.starts_with(':') && !l.words[h].text.ends_with(':') && crate::text::name_similarity(after, "A HAZARD") >= 0.85 {
                return (Some(true), Some(crate::session::BAR_HAZARD.to_string()));
            }
            after = after.trim_start_matches([':', ';', '.', ' ', '\u{2022}']);
            let after = after.rsplit(']').next().unwrap_or(after).trim();
            let killer = (after.chars().filter(|c| c.is_alphanumeric()).count() >= 2).then(|| after.to_string());
            return (Some(true), killer);
        }
        let n = alnum(&l.text);
        respawn |= ["SPAWN", "AVAI", "AVAU", "REVIV", "RFVIV", "WAIT"].iter().any(|k| n.contains(k));
    }
    (respawn.then_some(false), None)
}

/// The bar of a prepared frame read, and what it says (`banner_text`). A name only
/// from its clean picture.
fn bar_says(ocr: &crate::ocr::Ocr, img: &crate::ocr::Image) -> Result<(Vec<crate::types::OcrLine>, (Option<bool>, Option<String>))> {
    let lines = crate::ocr::recognize_bar(ocr, img)?;
    let says = banner_text(&lines);
    if says.0.is_some() {
        return Ok((lines, says));
    }
    let lines = crate::ocr::recognize_bar_plain(ocr, img)?;
    let fresh = banner_text(&lines).0;
    Ok((lines, (fresh, None)))
}

/// What a bar said as it came up, from looks at it so long after.
fn bar_as_it_came(mut look: impl FnMut(i64) -> Option<(Option<bool>, Option<String>)>) -> (Option<bool>, Option<String>) {
    let mut seen = None;
    for dt in BANNER_TEXT_AT_MS {
        let Some((fresh, killer)) = look(dt) else { continue };
        if fresh == Some(true) {
            // The words come up a moment before the name: look again for it.
            seen = fresh;
            if killer.is_some() {
                let after = look(dt + BANNER_NAME_AGAIN_MS).and_then(|(_, k)| k);
                return (seen, after.or(killer));
            }
        }
        seen = seen.or(fresh);
    }
    (seen, None)
}

/// Each banner with what its bar said as it came up.
fn read_banner_bars(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf, spans: &[(i64, i64)], stop: &dyn Fn() -> bool) -> Result<Vec<crate::session::DeathBanner>> {
    let chunks: Vec<_> = s.chunks.iter().map(|c| (c.clone(), chunk_path(&c.file))).filter(|(_, p)| p.exists()).collect();
    let parts: Vec<_> = spans.chunks(spans.len().div_ceil(BANNERS_AT_ONCE).max(1)).collect();
    let read = crate::readahead::each(&parts, BANNERS_AT_ONCE, stop, |part, stop| banner_bars(s, &chunks, part, stop));
    if stop() {
        anyhow::bail!("stopped: a game started");
    }
    Ok(read.into_iter().collect::<Result<Vec<_>>>()?.concat())
}

/// What the bars of a saved game's deaths say, read again from its video.
pub fn read_bars_again(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf) -> Result<Vec<crate::session::DeathBanner>> {
    let spans: Vec<(i64, i64)> = s.death_banners.iter().map(|b| (b.start_ms, b.end_ms)).collect();
    read_banner_bars(s, chunk_path, &spans, &|| false)
}

/// So many of a game's banners are read side by side.
const BANNERS_AT_ONCE: usize = 4;

fn banner_bars(s: &Session, chunks: &[(crate::session::ChunkRef, PathBuf)], spans: &[(i64, i64)], stop: &dyn Fn() -> bool) -> Result<Vec<crate::session::DeathBanner>> {
    let ocr = crate::ocr::Ocr::new()?;
    let mut out = Vec::new();
    let decoder = Decoder::of(s);
    let mut open: Option<(usize, Reader)> = None;
    for &(a, b) in spans {
        if stop() {
            break;
        }
        let (fresh, killer) = bar_as_it_came(|dt| {
            let t = a + dt;
            let ci = chunks.iter().position(|(c, _)| c.start_ms <= t && c.end_ms > t)?;
            let (c, p) = &chunks[ci];
            if open.as_ref().is_none_or(|(i, _)| *i != ci) {
                // A few pictures each, far apart.
                open = decoder.open_single(p).ok().map(|r| (ci, r));
            }
            let (_, r) = open.as_ref()?;
            let (px, w, h) = frame_at(r, t - c.start_ms, |f| Some((f.to_bgra(), f.w, f.h))).flatten()?;
            let raw = std::sync::Arc::new(crate::ocr::Image { width: w as u32, height: h as u32, bgra: px });
            let img = crate::ocr::prepare(&raw, &s.hud_layout_at(t));
            let (lines, (fresh, killer)) = bar_says(&ocr, &img).ok()?;
            if std::env::var("FR_BANNER_DEBUG").is_ok() {
                eprintln!("bar at {t}: {:?} -> {fresh:?} {killer:?}", lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>());
            }
            Some((fresh, killer))
        });
        out.push(crate::session::DeathBanner { start_ms: a, end_ms: b, fresh, killer });
    }
    Ok(out)
}

/// The close look at a missed death: every frame of the kill feed around
/// its banner, and the sharp kill-feed pictures there. What it shows of you
/// dying (your rows and deaths).
fn close_look(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf, feed: &[(i64, char, PathBuf)], at: i64, stop: &dyn Fn() -> bool) -> Result<Vec<Signal>> {
    let out = look_closely(s, chunk_path, feed, (at - CLOSE_LOOK_BEFORE_MS, at + CLOSE_LOOK_AFTER_MS), &[('k', "killfeed")], stop)?;
    // A death off a row that is a teammate's with a name like yours is his.
    let his: Vec<i64> = out.iter().filter_map(|x| if let Signal::Kill { t, victim, .. } = x { (!s.reads_as_me(*t, victim)).then_some(*t) } else { None }).collect();
    let mine: Vec<i64> = out.iter().filter_map(|x| if let Signal::Kill { t, victim, .. } = x { s.reads_as_me(*t, victim).then_some(*t) } else { None }).collect();
    Ok(out
        .into_iter()
        .filter(|x| match x {
            Signal::Death { t, source: crate::types::Source::Killfeed, .. } => mine.contains(t) || !his.contains(t),
            Signal::Death { .. } => true,
            Signal::Kill { t, victim, .. } => s.reads_as_me(*t, victim),
            _ => false,
        })
        .collect())
}

/// A close look at the footage: every video frame from `from` to `to`, and
/// the sharp pictures taken then, read in the given regions (`'k'`: the
/// kill feed, `'c'`: the centre pop-ups). Everything the reader saw there.
fn look_closely(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf, feed: &[(i64, char, PathBuf)], (from, to): (i64, i64), regions: &[(char, &str)], stop: &dyn Fn() -> bool) -> Result<Vec<Signal>> {
    let at = from;
    let prof = crate::hud::HudProfile::default_profile();
    let (kinds, defs): (Vec<char>, Vec<(String, crate::hud::RegionDef)>) = regions
        .iter()
        .filter_map(|(k, name)| crate::ocr::region_order(&prof).into_iter().find(|(n, _)| n == name).map(|d| (*k, d)))
        .unzip();
    if defs.is_empty() {
        anyhow::bail!("no {regions:?} region");
    }
    // The round's players, read by now.
    let there = s.matches.iter().filter(|m| m.started_ms <= to && m.ended_ms.is_none_or(|e| e >= from)).flat_map(|m| &m.lobby.players);
    let mut det = crate::detector::Detector::among(prof.clone(), &s.player_name, there.map(|p| p.name.as_str()));
    let pics: Vec<(i64, char, PathBuf)> = feed.iter().filter(|(t, k, _)| kinds.contains(k) && *t >= from && *t <= to).cloned().collect();
    let chunks: Vec<_> = s.chunks.iter().filter(|c| c.end_ms >= from && c.start_ms <= to).map(|c| (c.clone(), chunk_path(&c.file))).filter(|(_, p)| p.exists()).collect();
    let mut out = Vec::new();
    // Each picture's note: its time, and whether it is the video's own.
    let fetch = |give: &mut dyn FnMut(crate::readahead::Picture<(i64, bool)>) -> bool| {
        let mut pic_used = vec![false; pics.len()];
        let decoder = Decoder::of(s);
        // Each frame is made straight before a sharp picture goes over it.
        let flat = s.hud_layout().flat();
        let mut give = |t: i64, video: bool, regions: Vec<usize>, px: Vec<u8>, w: usize, h: usize| {
            let raw = std::sync::Arc::new(crate::ocr::Image { width: w as u32, height: h as u32, bgra: px });
            give(crate::readahead::Picture { note: (t, video), img: Some(crate::ocr::Prepared::new(&raw, &flat)), regions })
        };
        for (c, p) in &chunks {
            let Ok(r) = decoder.open(p) else { continue };
            if from > c.start_ms && r.seek(from - c.start_ms - 1_000).is_err() {
                continue;
            }
            loop {
                let wanted = |f: &FrameView| (c.start_ms + f.ms >= from && c.start_ms + f.ms <= to).then(|| (f.to_bgra(), f.w, f.h));
                let Ok(Some((rel, f))) = r.next_with(wanted) else { break };
                let t = c.start_ms + rel;
                if t > to {
                    break;
                }
                let Some((px, w, h)) = f.flatten() else { continue };
                let mut raw = crate::ocr::Image { width: w as u32, height: h as u32, bgra: px };
                crate::ocr::straighten(&mut raw, &s.hud_layout_at(t));
                let px = raw.bgra;
                // A sharp picture of the feed taken about now: read it too.
                for (n, (pt, kind, path)) in pics.iter().enumerate() {
                    if !pic_used[n] && (pt - t).abs() <= crate::feedpics::MATCH_MS {
                        pic_used[n] = true;
                        let b = crate::feedpics::place(*kind, &flat, w as u32, h as u32);
                        if let Ok(pic) = crate::ocr::Image::load(path) {
                            let mut sharp = px.clone();
                            crate::feedpics::paste(&mut sharp, w, h, &pic.bgra, pic.width as usize, pic.height as usize, b);
                            let only = (0..kinds.len()).filter(|&i| kinds[i] == *kind).collect();
                            if !give(t, false, only, sharp, w, h) {
                                return;
                            }
                        }
                    }
                }
                if !give(t, true, (0..kinds.len()).collect(), px, w, h) {
                    return;
                }
            }
        }
    };
    let (mut frames, mut sharp) = (0usize, 0usize);
    crate::readahead::read(&prof, &defs, false, fetch, |(t, video), reads| {
        if stop() {
            anyhow::bail!("stopped: a game started");
        }
        *(if video { &mut frames } else { &mut sharp }) += 1;
        for (region, lines) in reads.all() {
            match lines? {
                Ok((lines, _)) => out.extend(det.feed(&crate::types::Observation { video, t_ms: t, region: defs[region].0.clone(), lines })),
                Err(e) => log::warn!("close look at {t}: {e:#}"),
            }
        }
        Ok(())
    })?;
    out.extend(det.flush(i64::MAX));
    log::info!("close look at {at}: {frames} frames, {sharp} sharp pictures");
    Ok(out)
}

/// The close look at your kills, revives and deaths still with no name after
/// the pairing: from this long before each to this long after.
const NAMELESS_BEFORE_MS: i64 = 2_000;
const NAMELESS_AFTER_MS: i64 = 3_000;

/// The close look at what still has no name (`crate::session::nameless_moments`):
/// every frame of the pop-up header and the kill feed around it (the read a
/// second can miss a header up for a moment, or catch it covered). What it
/// adds: the pop-up headers, and your kill-feed rows that came up then.
pub fn read_nameless(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf, feed: &[(i64, char, PathBuf)], stop: &dyn Fn() -> bool) -> Result<Vec<Signal>> {
    let mut windows: Vec<(i64, i64)> = Vec::new();
    for t in crate::session::nameless_moments(s) {
        let (a, b) = (t - NAMELESS_BEFORE_MS, t + NAMELESS_AFTER_MS);
        match windows.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => windows.push((a, b)),
        }
    }
    let mut out = Vec::new();
    for (a, b) in windows {
        let sigs = look_closely(s, chunk_path, feed, (a, b), &[('k', "killfeed"), ('c', "center")], stop)?;
        out.extend(sigs.into_iter().filter(|x| nameless_keeps(s, a, x)));
    }
    Ok(out)
}

/// The money of an elim shows this long after its line at most.
const UNLINED_BEFORE_MS: i64 = 2_000;

/// The close look where your team got an elim's $500 and no line was read
/// (`crate::story::unlined_elims`): every frame of the kill feed just before. A
/// round's end takes the feed away at once, and a line that came up in its last
/// second is in no picture taken once a second ("DutmrLutd > kjupak", there for
/// 0.6 s: Skyway 2026-12-24 22:22, R2).
fn read_unlined(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf, feed: &[(i64, char, PathBuf)], stop: &dyn Fn() -> bool) -> Result<Vec<Signal>> {
    let mut out = Vec::new();
    for (i, t) in crate::story::unlined_elims(s) {
        let sigs = look_closely(s, chunk_path, feed, (t - UNLINED_BEFORE_MS, t), &[('k', "killfeed")], stop)?;
        out.extend(unlined_keeps(s, i, sigs));
    }
    Ok(out)
}

/// What that look keeps: your team's elims the round lacks, and yours with
/// their event.
fn unlined_keeps(s: &Session, i: usize, sigs: Vec<Signal>) -> Vec<Signal> {
    let own = |rgb: &Option<[u8; 3]>| rgb.and_then(crate::lobby::slot_for).map(|x| x == crate::lobby::OWN_SLOT);
    let known = |t: i64, victim: &str| s.matches[i].kills.iter().any(|k| (k.t_ms - t).abs() <= ROW_LIFE_MS && crate::text::name_similarity(&k.victim_raw, victim) >= 0.6);
    let new = |x: &Signal| match x {
        Signal::Kill { t, victim, killer_rgb, victim_rgb, icon, .. } => (own(killer_rgb) == Some(true) && own(victim_rgb) == Some(false) && *icon != Some(crate::feedicon::FeedIcon::Revive) && !known(*t, victim)).then_some(*t),
        _ => None,
    };
    let rows: Vec<i64> = sigs.iter().filter_map(new).collect();
    sigs.into_iter().filter(|x| new(x).is_some() || matches!(x, Signal::Elim { t, .. } if rows.contains(t))).collect()
}

/// How long one kill-feed row stays up, about: the same victim read again
/// within it is the same row.
const ROW_LIFE_MS: i64 = 9_000;

/// What the close look at nameless moments keeps: pop-up headers, and rows
/// of yours that came up during the look (one already up when it began is
/// an earlier one, timed by when the look began) and that the round lacks
/// (Las Vegas 2026-12-04, Match 2, 6:29 met again at 6:35).
fn nameless_keeps(s: &Session, look_start: i64, sig: &Signal) -> bool {
    match sig {
        Signal::PopupHead { .. } => true,
        Signal::Kill { t, killer, victim, .. } => {
            let held = s.matches.iter().flat_map(|m| &m.kills).any(|k| k.t_ms <= *t && *t - k.t_ms <= ROW_LIFE_MS && crate::text::name_similarity(&k.victim_raw, victim) >= 0.75);
            *t > look_start + 500 && (s.reads_as_me(*t, killer) || s.reads_as_me(*t, victim)) && !held
        }
        _ => false,
    }
}

/// The death banners of a game (`align::scan_banners`). Dev testing only: kept
/// beside the saved read passes (`read_cache_path`), which don't hold what
/// the read's frames showed of the banner, so a replay doesn't search the
/// whole footage for it again.
fn banner_times(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf, notes: &BannerNotes, unread: &Unread, stop: &dyn Fn() -> bool) -> Result<Vec<(i64, i64)>> {
    let cache = read_cache_path(s, &round_times(s), &[], Some("banners"), 0);
    if let Some(path) = cache.as_ref().filter(|p| p.exists()) {
        return Ok(serde_json::from_str(&std::fs::read_to_string(path)?)?);
    }
    let spans = crate::align::scan_banners(s, chunk_path, notes, unread, stop)?;
    if let Some(path) = cache.filter(|_| joined(unread).is_empty()) {
        let part = path.with_extension("part");
        std::fs::write(&part, serde_json::to_string(&spans)?)?;
        std::fs::rename(part, path)?;
    }
    Ok(spans)
}

/// The death banners in the footage, and what they say. Takes nothing of the
/// report but when its rounds were (`round_times`): read beside the close looks.
struct SeenBanners {
    rounds: Vec<(i64, i64)>,
    lost: Vec<(i64, i64)>,
    banners: Vec<crate::session::DeathBanner>,
}

/// When each round began and ended.
fn round_times(s: &Session) -> Vec<(i64, i64)> {
    s.matches.iter().map(|m| (m.started_ms, m.ended_ms.or(s.ended_ms).unwrap_or(m.started_ms))).collect()
}

fn see_banners(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf, notes: &BannerNotes, stop: &dyn Fn() -> bool) -> Result<SeenBanners> {
    let unread = Unread::default();
    let spans = banner_times(s, chunk_path, notes, &unread, stop)?;
    // Footage that couldn't be read shows no banner, and proves nothing.
    let rounds = round_windows(s);
    let lost: Vec<_> = rounds.iter().flat_map(|&w| within(&joined(&unread), w)).collect();
    any_read(s, &rounds, &lost)?;
    Ok(SeenBanners { rounds: round_times(s), lost, banners: read_banner_bars(s, chunk_path, &spans, stop)? })
}

/// The death-banner check after the round read: every new banner is one
/// death. Deaths with none of their own are re-reads (worked out by the
/// report); a banner with no death is looked at closely in the kill feed,
/// and only if no row shows up there is the death added from the banner.
/// Worked out on a copy (it takes a while), to be put into the report as it
/// is by then (`take_checked`).
fn check_banners(s: &Session, id: &str, chunk_path: &dyn Fn(&str) -> PathBuf, feed: &[(i64, char, PathBuf)], seen: SeenBanners, stop: &dyn Fn() -> bool) -> Result<Checked> {
    let SeenBanners { lost, banners, .. } = seen;
    let fresh = banners.iter().filter(|b| b.fresh == Some(true)).count();
    log::info!("post-match {id}: {} death banners, {fresh} with ELIMINATED BY read", banners.len());
    let mut now = s.clone();
    let mut found: Vec<(crate::session::DeathBanner, Vec<Signal>)> = Vec::new();
    take_banners(&mut now, &lost, &banners, &found);
    for (i, b) in crate::session::unclaimed_banners(&now) {
        // Rows of an earlier death still up when the look starts are that
        // death's: only what came up with this banner counts.
        let sigs: Vec<Signal> = close_look(&now, chunk_path, feed, b.start_ms, stop)?.into_iter().filter(|x| x.t() >= b.start_ms - CLOSE_LOOK_NEW_MS).collect();
        let rel = b.start_ms - now.matches[i].started_ms;
        let clock = format!("{}:{:02}", rel / 60_000, rel / 1000 % 60);
        if settle_banner(&mut now, &b, &sigs) {
            log::info!("post-match {id}: death from the death banner in {} at {clock}: no kill-feed row on a close look", now.matches[i].label);
        } else {
            log::info!("post-match {id}: the death banner in {} at {clock} found in the kill feed on a close look", now.matches[i].label);
        }
        found.push((b, sigs));
    }
    Ok(Checked { lost, banners, found })
}

/// What the death-banner check found (`take_banners`).
struct Checked {
    lost: Vec<(i64, i64)>,
    banners: Vec<crate::session::DeathBanner>,
    found: Vec<(crate::session::DeathBanner, Vec<Signal>)>,
}

/// The death-banner check into a report. True when that changed it.
fn take_checked(s: &mut Session, c: &Checked) -> bool {
    let look = |s: &Session| -> Vec<(i64, crate::session::EventStatus, Option<String>)> { s.matches.iter().flat_map(|m| m.events.iter().map(|e| (e.t_ms, e.status, e.detail.clone()))).collect() };
    let before = look(s);
    take_banners(s, &c.lost, &c.banners, &c.found);
    before != look(s)
}

/// The death banners into a report, with what the close looks at the ones
/// no death explained found, and what of the rounds the check couldn't read.
fn take_banners(s: &mut Session, lost: &[(i64, i64)], banners: &[crate::session::DeathBanner], found: &[(crate::session::DeathBanner, Vec<Signal>)]) {
    s.death_banners = banners_noted(s, lost, banners);
    s.banners = BANNERS_VERSION;
    s.recompute();
    for (b, sigs) in found {
        settle_banner(s, b, sigs);
    }
}

/// One banner no death explained: what the close look found goes in, and if
/// it still stands alone, the death from the banner itself (true).
fn settle_banner(s: &mut Session, b: &crate::session::DeathBanner, sigs: &[Signal]) -> bool {
    if !sigs.is_empty() {
        crate::session::apply_round_signals(s, sigs);
    }
    let alone = crate::session::unclaimed_banners(s).into_iter().find(|(_, x)| x.start_ms == b.start_ms);
    alone.is_some_and(|(i, _)| crate::session::add_banner_death(s, i, b))
}

/// The round read into a report. It owns the rounds: what they had is
/// replaced, but where it couldn't be read (`lost`), and the close looks are
/// to be done on what it found. True when that changed the report.
fn take_rounds(s: &mut Session, sigs: &[Signal], lost: &[(i64, i64)]) -> bool {
    s.rounds = ROUNDS_VERSION;
    s.reads = READS_VERSION;
    note_unread_rounds(s, lost);
    s.looks = 0;
    crate::session::take_round_signals(s, sigs)
}

/// What the close looks after the round read found.
#[derive(Default)]
struct Looks {
    assists: Vec<Signal>,
    names: Vec<Signal>,
    /// Kill-feed rows with a side named by its letters: (round, row before,
    /// row after).
    rows: Vec<(usize, crate::lobby::KillRec, crate::lobby::KillRec)>,
    /// Your assists still with no name, read once more (`read_open_assists`).
    open: Vec<(usize, i64, Vec<String>)>,
}

/// The close looks into a report (true when that changed it).
fn take_looks(s: &mut Session, l: &Looks) -> bool {
    s.looks = LOOKS_VERSION;
    let mut changed = crate::session::apply_round_signals(s, &l.assists);
    changed |= crate::session::apply_round_signals(s, &l.names);
    let mut named = false;
    for (i, was, is) in &l.rows {
        let row = s.matches.get_mut(*i).and_then(|m| m.kills.iter_mut().find(|k| k.t_ms == was.t_ms && k.killer_raw == was.killer_raw && k.victim_raw == was.victim_raw));
        if let Some(k) = row {
            (k.killer_raw, k.killer, k.victim_raw, k.victim, k.matched) = (is.killer_raw.clone(), is.killer.clone(), is.victim_raw.clone(), is.victim.clone(), true);
            named = true;
        }
    }
    if named {
        s.recompute();
    }
    // Last, your assists still with no name.
    let chosen = choose_assists(s, &l.open) > 0;
    if chosen {
        s.recompute();
    }
    changed || named || chosen
}

/// The close looks at what the round read left open: around teammates'
/// kills for the ASSIST pop-ups a read a second missed; every frame at what
/// still has no name; sides still naming nobody, matched by their letters in
/// the sharp pictures; and your assists still with no name, read once more.
/// Stopped, they are done again from the start next time (an error); one that
/// goes wrong is left out. `beside`: called when what's left reads little
/// footage, to start something else.
fn look_after_rounds(s: &Session, id: &str, chunk_path: &dyn Fn(&str) -> PathBuf, feed: &[(i64, char, PathBuf)], dimmed: &[i64], took: &mut Took, beside: impl FnOnce(), stop: &dyn Fn() -> bool) -> Result<Looks> {
    let read = |what: &str, r: Result<Vec<Signal>>| match r {
        Err(e) if stop() => Err(e),
        Err(e) => {
            log::warn!("post-match {id}: {what}: {e:#}");
            Ok(Vec::new())
        }
        ok => ok,
    };
    let mut now = s.clone();
    let mut l = Looks::default();
    l.assists = read("assist look", read_assists(&now, chunk_path, stop))?;
    log::info!("post-match {id}: {} assists found around teammates' kills", l.assists.iter().filter(|x| matches!(x, Signal::Assist { .. })).count());
    took.lap("assists");
    beside();
    crate::session::apply_round_signals(&mut now, &l.assists);
    l.names = read("close look for names", read_nameless(&now, chunk_path, feed, stop))?;
    log::info!("post-match {id}: {} reads around events with no name", l.names.len());
    crate::session::apply_round_signals(&mut now, &l.names);
    let unlined = read("close look for elims", read_unlined(&now, chunk_path, feed, stop))?;
    log::info!("post-match {id}: {} elims found where there was money and no line", unlined.iter().filter(|x| matches!(x, Signal::Kill { .. })).count());
    took.lap("no names");
    crate::session::apply_round_signals(&mut now, &unlined);
    l.names.extend(unlined);
    let hidden = lines_under_a_menu(&now, feed, dimmed);
    log::info!("post-match {id}: {} kill-feed lines found under a menu, in {} dark pictures", hidden.len(), dimmed.len());
    crate::session::apply_round_signals(&mut now, &hidden);
    l.names.extend(hidden);
    let before: Vec<_> = now.matches.iter().map(|m| m.kills.clone()).collect();
    let (tried, named, ms) = rematch_rounds(&mut now, feed);
    log::info!("post-match {id}: rematch: {tried} rows tried, {named} named, {ms} ms");
    for (i, (m, was)) in now.matches.iter().zip(before).enumerate() {
        l.rows.extend(was.into_iter().zip(&m.kills).filter(|(a, b)| (&a.killer_raw, &a.victim_raw) != (&b.killer_raw, &b.victim_raw)).map(|(a, b)| (i, a, b.clone())));
    }
    if named > 0 {
        now.recompute();
    }
    l.open = read_open_assists(&now, feed).unwrap_or_else(|e| {
        log::warn!("post-match {id}: second look at assists: {e:#}");
        Vec::new()
    });
    Ok(l)
}

/// Do the post-match work for one report. Returns the updated report when
/// event times changed (so an open page can refresh), None otherwise.
pub fn run(store: &Store, id: &str, stop: &dyn Fn() -> bool) -> Result<Option<Session>> {
    // Deleted meanwhile: there's nothing to read for, and closing the app
    // would wait for it.
    let gone = || !store.session_path(id).exists();
    match read_game(store, id, &|| stop() || gone()) {
        Err(_) if gone() => {
            log::info!("post-match {id}: deleted while it was read");
            remove_progress(store, id);
            Ok(None)
        }
        r => r,
    }
}

/// Whether a game's HUD was slanted, by the health bar in its recording: for one
/// recorded before the live check looked at that (`pixelcheck::find_bar`), or in
/// which it never saw the bar. A few frames of its rounds, until enough agree.
fn slant_of(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf, stop: &dyn Fn() -> bool) -> Result<Option<bool>> {
    const EVERY_MS: i64 = 15_000;
    const AGREE: usize = 3;
    const MOST: usize = 40;
    let (l, windows) = (s.hud_layout(), round_windows(s));
    let (mut said, mut looks) = ([0usize; 2], 0);
    for c in &s.chunks {
        let times: Vec<i64> = (c.start_ms..c.end_ms).step_by(EVERY_MS as usize).filter(|t| windows.iter().any(|w| (w.0..w.1).contains(t))).map(|t| t - c.start_ms).collect();
        let path = chunk_path(&c.file);
        if times.is_empty() || !path.exists() {
            continue;
        }
        if stop() {
            anyhow::bail!("stopped: a game started");
        }
        let Ok(seen) = crate::align::key_stills(s, &path, &times, |f| crate::pixelcheck::bar_slant(&l, &f.bgra, f.w as u32, f.h as u32)) else { continue };
        seen.iter().filter_map(|x| x.1).for_each(|slanted| said[slanted as usize] += 1);
        looks += times.len();
        if said[0].abs_diff(said[1]) >= AGREE {
            return Ok(Some(said[1] > said[0]));
        }
        if looks >= MOST {
            break;
        }
    }
    Ok(None)
}

fn read_game(store: &Store, id: &str, stop: &dyn Fn() -> bool) -> Result<Option<Session>> {
    let mut s = store.load_session(id)?;
    // Its results screens are still being kept as stills: read once done.
    if store.stills_taking(id, crate::clock::now_ms()) {
        return Ok(None);
    }
    if !pending(&s) {
        // Nothing left to read (done already): the stills are no use.
        store.remove_stills(id);
        return Ok(None);
    }
    if !footage_ready(store, &s) {
        return Ok(None);
    }
    let chunk_path = |f: &str| store.chunk_path(f);
    any_opens(&s, &chunk_path)?;
    let found = if s.hud_layout().slant.is_none() { slant_of(&s, &chunk_path, stop)? } else { None };
    if let Some(slant) = found {
        log::info!("post-match {id}: the HUD is {}", if slant { "slanted" } else { "flat" });
        set_slant(&mut s, slant);
        // (Read again by hand, the report stays as it is until the end.)
        if !reading_again(&s) {
            store.edit(id, |s| Ok(set_slant(s, slant)))?;
        }
    }
    let _kept = crate::bigblocks::kept();
    let mut took = Took::start();
    let banners = SharedNotes::default();
    let lost_results = Unread::default();
    let mut results: Option<Vec<Signal>> = None;
    if s.results < RESULTS_VERSION && results_missing(&s) {
        let stills = store.stills_in(id, i64::MIN, i64::MAX);
        let sigs = read_results(&s, &chunk_path, &stills, &lost_results, stop)?;
        log::info!("post-match {id}: {} sharp stills of the results screens", stills.len());
        log::info!("post-match {id}: {} results-screen reads from the footage", sigs.len());
        took.lap("results screens");
        results = Some(sigs);
    }
    let mut art = s.art;
    if let Some(src) = art_source(&s, results.as_deref()) {
        for (map, px, w, h, rgb) in grab_art(&src, &chunk_path, stop)? {
            if let Err(e) = save_art(store, &s.id, &map, &px, w, h, rgb) {
                log::warn!("map art: {e:#}");
            }
        }
        art = ART_VERSION;
        took.lap("map picture");
    }
    // Apply to the report as it is now (it may have been edited meanwhile).
    let (mut cur, mut changed) = store.edit(id, |s| {
        s.art = art;
        let Some(sigs) = results else { return Ok(false) };
        s.results = RESULTS_VERSION;
        note_unread_results(s, &joined(&lost_results));
        let changed = apply_results(s, &sigs);
        if changed {
            s.sum_up();
        }
        Ok(changed)
    })?;
    // The stills only serve this read: done with them.
    store.remove_stills(id);
    // Each part from here is saved once done, and marked: a game starting
    // meanwhile stops the read, which carries on from there next time.
    let (from, to) = feed_span(&cur);
    let taken = store.feed_in(from, to);
    // The bar never seen while playing: a slanted feed was cut out as if it was
    // flat. The video has all of it.
    let crooked = s.hud_layout().slanted() && s.hud_problem.is_some();
    let feed: Vec<_> = taken.iter().filter(|(t, kind, _)| !(*kind == 'k' && (crooked || s.cut_the_old_way(*t)))).cloned().collect();
    // A game read again by hand keeps its old report until all of the new one
    // is there: each part goes into a copy, and all of them into the report
    // at the end.
    let again = reading_again(&cur);
    let mut parts: Vec<Part> = Vec::new();
    let mut voices = None;
    let mut take = |cur: &mut Session, part: Part| -> Result<bool> {
        if again {
            let changed = part(cur);
            parts.push(part);
            return Ok(changed);
        }
        let (now, changed) = store.edit(id, |s| Ok(part(s)))?;
        *cur = now;
        Ok(changed)
    };
    if again {
        take(&mut cur, Box::new(move |s| {
            if let Some(slant) = found {
                set_slant(s, slant);
            }
            (s.round_reading_off, s.rounds, s.looks, s.banners) = (true, 0, 0, 0);
            true
        }))?;
    }
    if rounds_wanted(&cur) {
        // Carries on where a stopped read left off, keeping its place as it
        // goes.
        let from = load_progress(store, id);
        if from.done_to_ms > i64::MIN {
            log::info!("post-match {id}: carrying on from {}", from.done_to_ms);
        }
        set_reading(Some((id, round_percent(&cur, from.done_to_ms))));
        let lost = Unread::default();
        // How loud the voices are is measured beside it, on one thread.
        let over = std::sync::atomic::AtomicBool::new(false);
        let read = std::thread::scope(|scope| {
            let beside = crate::loudness::wanted(store, &cur).then(|| scope.spawn(|| {
                crate::readahead::low_priority();
                crate::loudness::measure(store, &cur, &|| over.load(std::sync::atomic::Ordering::Relaxed))
            }));
            let read = read_rounds(&cur, &chunk_path, &feed, &from, &banners, &lost, &mut |p| {
                save_progress(store, id, p);
                set_reading(Some((id, round_percent(&cur, p.done_to_ms))));
            }, stop);
            // Not done yet: a game starting stops it too.
            while beside.as_ref().is_some_and(|t| !t.is_finished()) {
                over.store(read.is_err() || stop(), std::sync::atomic::Ordering::Relaxed);
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            // Crashed: measured again at the end, as if there was none.
            voices = beside.and_then(|t| t.join().ok());
            read
        });
        set_reading(None);
        let sigs = read?;
        log::info!("post-match {id}: {} round reads from the footage", sigs.len());
        took.lap("rounds");
        let (seen, holds, looked) = banners.lock().map(|n| (n.hp.clone(), n.holds.clone(), n.looked.clone())).unwrap_or_default();
        changed |= take(&mut cur, Box::new(move |s| {
            let changed = take_rounds(s, &sigs, &joined(&lost));
            crate::hp::put(s, &seen);
            crate::ownsteal::put(s, &holds, &looked);
            changed
        }))?;
        if !again {
            remove_progress(store, id);
        }
    }
    let notes = banners.lock().map(|n| n.clone()).unwrap_or_default();
    let mut seen: Option<Result<SeenBanners>> = None;
    if looks_wanted(&cur) {
        set_reading(Some((id, 99)));
        // The death banners are read beside them, but not beside a game, nor
        // beside the look for assists: that takes as much memory as the rounds.
        let along = banners_wanted(&cur) && !crate::readahead::GAME_ON.load(std::sync::atomic::Ordering::Relaxed);
        let over = std::sync::atomic::AtomicBool::new(false);
        let looks = std::thread::scope(|scope| {
            let mut beside = None;
            let begin = || {
                beside = along.then(|| scope.spawn(|| {
                    crate::readahead::low_priority();
                    see_banners(&cur, &|f| store.chunk_path(f), &notes, &|| over.load(std::sync::atomic::Ordering::Relaxed))
                }));
            };
            let looks = look_after_rounds(&cur, id, &chunk_path, &feed, &notes.dimmed, &mut took, begin, stop);
            while beside.as_ref().is_some_and(|t| !t.is_finished()) {
                over.store(looks.is_err() || stop(), std::sync::atomic::Ordering::Relaxed);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            // Crashed: read again below, as if there was none.
            seen = beside.and_then(|t| t.join().ok());
            looks
        });
        set_reading(None);
        let looks = looks?;
        changed |= take(&mut cur, Box::new(move |s| take_looks(s, &looks)))?;
    }
    // Then the death banners, a cross-check of the rounds' deaths. The
    // sharp kill-feed pictures serve its close looks: they go after it.
    if banners_wanted(&cur) {
        set_reading(Some((id, 99)));
        // Read already, unless the close looks moved a round's start or end.
        let there = seen.filter(|r| r.as_ref().map_or(true, |b| b.rounds == round_times(&cur)));
        let checked = there.unwrap_or_else(|| see_banners(&cur, &chunk_path, &notes, stop)).and_then(|b| check_banners(&cur, id, &chunk_path, &feed, b, stop));
        set_reading(None);
        let checked = checked?;
        changed |= take(&mut cur, Box::new(move |s| take_checked(s, &checked)))?;
        took.lap("death banners");
    }
    if !rounds_wanted(&cur) && !looks_wanted(&cur) && !banners_wanted(&cur) {
        // Last, what each kill was made with.
        if crate::madewith::wanted(&cur) {
            set_reading(Some((id, 99)));
            let named = crate::madewith::look(&cur, &chunk_path, &feed, stop);
            set_reading(None);
            let named = match named {
                Err(e) if !stop() => {
                    log::warn!("post-match {id}: made with: {e:#}");
                    Vec::new()
                }
                r => r?,
            };
            changed |= take(&mut cur, Box::new(move |s| crate::madewith::take(s, &named)))?;
            took.lap("made with");
        }
        if again {
            let all = |s: &mut Session| {
                let mut new = s.clone();
                take_again(&mut new, &parts);
                if bar_unknown(s) && read_worse(&new, s) {
                    log::warn!("post-match {id}: read again it knows less, so it keeps the report it had");
                    s.read_again = false;
                    // Known now: not offered a second time.
                    if let Some(slant) = found {
                        set_slant(s, slant);
                    }
                    return Ok(());
                }
                store.back_up(s)?;
                *s = new;
                Ok(())
            };
            (cur, changed) = (store.edit(id, all)?.0, true);
            remove_progress(store, id);
        }
        // Read: the pictures have served, but where they are all there is.
        let served: Vec<_> = taken.iter().filter(|(t, ..)| !cur.unread.iter().any(|&(a, b)| (a..=b).contains(t))).cloned().collect();
        store.remove_feed(&served);
    }
    if changed && cur.ranked.is_some() {
        store.heal_ranked();
        cur = store.load_session(id)?;
    }
    // How loud the voices are, for the replay and clips. Stopped or failed,
    // it is done when the game is opened.
    if crate::loudness::wanted(store, &cur) {
        let kept = match voices {
            Some(Ok(Some(v))) => crate::loudness::put(store, id, v),
            Some(Err(e)) => Err(e),
            _ => crate::loudness::keep(store, id, stop),
        };
        match kept {
            Ok(now) => cur = now,
            Err(e) => log::warn!("post-match {id}: loudness: {e:#}"),
        }
        took.lap("loudness");
    }
    log::info!("post-match {id}: read in {}", took.said());
    Ok(changed.then_some(cur))
}

/// All parts of a new read, asked for by hand, into the report it had.
fn take_again(s: &mut Session, parts: &[Part]) {
    let old = s.clone();
    for part in parts {
        part(s);
    }
    // The rank points come from the results screens, which weren't read
    // again, and from the games around it.
    s.ranked = rank_after_again(old.ranked.clone(), s.ranked.take());
    s.read_again = false;
    crate::after::follow(s, &old);
}

/// The rank points of a game read again by hand: what the report had, but the
/// seed, which does come from the rounds.
fn rank_after_again(had: Option<crate::ranked::Ranked>, now: Option<crate::ranked::Ranked>) -> Option<crate::ranked::Ranked> {
    let seed = now.as_ref().and_then(|r| r.seed);
    had.or(now).map(|r| crate::ranked::Ranked { seed: seed.or(r.seed), ..r })
}

/// One part of a read, put into a report. True when that changed it.
type Part = Box<dyn Fn(&mut Session) -> bool>;

/// How long each part of a read took, for the log: by the clock, and in
/// seconds of processor work (the whole program's).
struct Took {
    start: std::time::Instant,
    last: (std::time::Instant, f64),
    parts: Vec<String>,
    worked: f64,
}

/// Processor seconds this program has used so far.
pub fn processor_seconds() -> f64 {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let [mut made, mut ended, mut kernel, mut user] = [FILETIME::default(); 4];
    if unsafe { GetProcessTimes(GetCurrentProcess(), &mut made, &mut ended, &mut kernel, &mut user) }.is_err() {
        return 0.0;
    }
    let s = |t: FILETIME| ((t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64) as f64 / 1e7;
    s(kernel) + s(user)
}

impl Took {
    fn start() -> Self {
        let now = std::time::Instant::now();
        Self { start: now, last: (now, processor_seconds()), parts: Vec::new(), worked: 0.0 }
    }
    fn lap(&mut self, part: &str) {
        let now = (std::time::Instant::now(), processor_seconds());
        let worked = now.1 - self.last.1;
        self.parts.push(format!("{part} {:.1}/{worked:.1}", (now.0 - self.last.0).as_secs_f32()));
        self.worked += worked;
        self.last = now;
    }
    fn said(&self) -> String {
        format!("{:.1} s, {:.1} of processor ({})", self.start.elapsed().as_secs_f32(), self.worked, self.parts.join(", "))
    }
}

/// The most pictures one row is matched in.
const REMATCH_PICS: usize = 3;

/// Names for row sides the text read names no player for ("diliie" for
/// Seke, Nozomi 2026-12-04 18:31, 9:43): each side's letters matched against
/// the lobby's names in the row's sharp pictures (`namematch`). The row is
/// found in a picture by its other side, which must name a player; a side
/// the text read named is never changed. Taken when two pictures agree (or
/// the only one fits well), and only in the side's team colour. The name
/// goes in as the side's text, so the lobby works it out like any read.
/// Returns (rows tried, sides named).
pub fn rematch_unnamed(m: &mut crate::session::Match, feed: &[(i64, char, PathBuf)], lobby: &[String], glyphs: &crate::namematch::Glyphs) -> (usize, usize) {
    let teams: Vec<(String, Option<String>)> = m.lobby.players.iter().map(|p| (p.name.clone(), p.team.clone())).collect();
    let known = |n: &Option<String>| n.as_ref().is_some_and(|n| lobby.contains(n));
    let mut seen: std::collections::HashMap<i64, Vec<crate::namematch::MatchedRow>> = Default::default();
    // Each row's names and the time it was read over: a row still read when
    // a picture was taken is on screen in it.
    let spans: Vec<(Option<String>, Option<String>, i64, i64)> = m.kills.iter().map(|k| (k.killer.clone(), k.victim.clone(), k.t_ms, row_until(k))).collect();
    let (mut tried, mut named) = (0, 0);
    for (i, k) in m.kills.iter_mut().enumerate().filter(|(_, k)| !k.team_wipe && !k.duplicate && !k.self_kill) {
        // 1: the victim, found by the killer; 0: the killer, by the victim.
        let side = if known(&k.killer) && !known(&k.victim) && !k.victim_raw.trim().is_empty() {
            1
        } else if known(&k.victim) && !known(&k.killer) && (!k.killer_raw.trim().is_empty() || k.killer_rgb.is_some()) {
            0
        } else {
            continue;
        };
        tried += 1;
        let until = row_until(k);
        let all: Vec<&(i64, char, PathBuf)> = feed.iter().filter(|(t, kind, _)| *kind == 'k' && *t >= k.t_ms - 500 && *t <= until).collect();
        let pics: Vec<&(i64, char, PathBuf)> = if all.len() <= REMATCH_PICS { all } else { vec![all[0], all[all.len() / 2], all[all.len() - 1]] };
        let mut found: Vec<(String, f32)> = Vec::new();
        for (t, _, path) in &pics {
            let rows = seen.entry(*t).or_insert_with(|| crate::ocr::Image::load(path).map(|p| crate::namematch::match_rows(&crate::namematch::sharp_crop(&p), glyphs, lobby)).unwrap_or_default());
            let here: Vec<&crate::namematch::MatchedRow> = rows.iter().filter(|r| if side == 1 { r.killer == k.killer } else { Some(&r.victim) == k.victim.as_ref() }).collect();
            if let [r] = here[..] {
                let name = if side == 1 { Some(r.victim.clone()) } else { r.killer.clone() };
                // Another row with the same named side, still being read,
                // is the one found: a new kill whose name fits nobody
                // (Las Vegas 13:50: "HotGerere > bmavjrills" beside
                // "HotGerere > Gmisszv"). The same row read badly is the
                // one whose old reading stopped when this one began.
                let shown = |n: &str| {
                    spans.iter().enumerate().any(|(j, (kj, vj, a, b))| {
                        j != i && a <= t && t <= b && if side == 1 { *kj == k.killer && vj.as_deref() == Some(n) } else { *vj == k.victim && kj.as_deref() == Some(n) }
                    })
                };
                found.extend(name.filter(|n| !shown(n)).map(|n| (n, r.score)));
            }
        }
        let Some(name) = agreed_name(&found, pics.len()) else { continue };
        let rgb = if side == 1 { k.victim_rgb } else { k.killer_rgb };
        let team = teams.iter().find(|(n, _)| *n == name).and_then(|(_, t)| t.as_deref());
        let fits = match (rgb.and_then(crate::lobby::slot_for), team) {
            (Some(s), Some(t)) => s == t,
            _ => true,
        };
        let other = if side == 1 { &k.killer } else { &k.victim };
        if !fits || other.as_deref() == Some(name.as_str()) {
            continue;
        }
        if side == 1 {
            k.victim_raw = name.clone();
            k.victim = Some(name);
        } else {
            k.killer_raw = name.clone();
            k.killer = Some(name);
        }
        k.matched = true;
        named += 1;
    }
    (tried, named)
}

/// The kill feed's lines in the pictures that lay dark under a menu (at
/// `dimmed`), which the text read can't read: made bright again, their names
/// are matched by their letters with the round's players. A line counts when
/// two pictures show both its names, of two teams (a revive's icon can't be
/// told there), and the round has no line of that victim then.
pub fn lines_under_a_menu(s: &Session, feed: &[(i64, char, PathBuf)], dimmed: &[i64]) -> Vec<Signal> {
    let mut out = Vec::new();
    // (One picture alone never makes a line.)
    let dimmed: Vec<i64> = dimmed.iter().filter(|t| dimmed.iter().any(|o| o != *t && (o - *t).abs() <= ROW_LIFE_MS)).copied().collect();
    if dimmed.is_empty() {
        return out;
    }
    let glyphs = crate::namematch::load_glyphs();
    for m in &s.matches {
        let end = m.ended_ms.or(s.ended_ms).unwrap_or(i64::MAX);
        let team = |n: &str| m.lobby.players.iter().find(|p| p.name == n).and_then(|p| p.team.as_deref());
        let lobby: Vec<String> = m.lobby.players.iter().map(|p| p.name.clone()).collect();
        // The line's names, and its first and last picture and how many.
        let mut lines: Vec<(String, String, i64, i64, u16)> = Vec::new();
        let shown_at = |t: i64| {
            let mut shown = std::collections::BTreeSet::new();
            if let Some(pic) = crate::feedpics::for_time(feed, t).into_iter().find(|(k, _)| *k == 'k').and_then(|(_, p)| crate::ocr::Image::load(&p).ok()) {
                for by in crate::feedpics::BRIGHTER {
                    let crop = crate::namematch::sharp_crop(&crate::feedpics::brightened(&pic, by));
                    let rows = crate::namematch::match_rows_at(&crop, &glyphs, &lobby, crate::namematch::PART_SCORE);
                    shown.extend(rows.into_iter().filter(|r| r.score >= crate::namematch::MIN_SCORE).filter_map(|r| Some((r.killer?, r.victim))));
                }
            }
            (t, shown)
        };
        let at: Vec<i64> = dimmed.iter().filter(|t| (m.started_ms..=end).contains(t)).copied().collect();
        let pictures: Vec<_> = std::thread::scope(|s| {
            let parts: Vec<_> = at.chunks(at.len().div_ceil(4).max(1)).map(|part| s.spawn(|| part.iter().map(|&t| shown_at(t)).collect::<Vec<_>>())).collect();
            parts.into_iter().flat_map(|p| p.join().expect("a picture under a menu")).collect()
        });
        for (t, shown) in pictures {
            for (killer, victim) in shown {
                match lines.iter_mut().find(|l| l.0 == killer && l.1 == victim && t - l.3 <= ROW_LIFE_MS) {
                    Some(l) => (l.3, l.4) = (t, l.4 + 1),
                    None => lines.push((killer, victim, t, t, 1)),
                }
            }
        }
        // Two killers for one victim: the one more pictures show.
        lines.sort_by_key(|l| std::cmp::Reverse(l.4));
        let mut taken: Vec<(String, i64, i64)> = Vec::new();
        for (killer, victim, first, last, seen) in lines {
            let (Some(k), Some(v)) = (team(&killer), team(&victim)) else { continue };
            let held = m.kills.iter().any(|o| !o.revive && !o.team_wipe && o.victim.as_deref() == Some(victim.as_str()) && o.t_ms >= first - ROW_LIFE_MS && o.t_ms <= last + 2_000);
            let other = taken.iter().any(|x| x.0 == victim && first <= x.2 + 2_000 && x.1 <= last + 2_000);
            if seen < 2 || k == v || held || other {
                continue;
            }
            taken.push((victim.clone(), first, last));
            let rgb = |slot: &str| Some(crate::lobby::default_colour(slot));
            out.push(Signal::Kill { t: first, killer_rgb: rgb(k), victim_rgb: rgb(v), reads: vec![[killer.clone(), victim.clone()]], killer, victim, second: true, seen, video: 0, icon: None, at: Vec::new() });
        }
    }
    out
}

/// The last time a row was read, about: one picture a second.
fn row_until(k: &crate::lobby::KillRec) -> i64 {
    k.t_ms + i64::from(k.seen.max(1)) * 1000 + 500
}

/// The name two of the pictures agree on; with one picture, its name when it
/// fits well (`namematch::MIN_SCORE` + 0.1).
fn agreed_name(found: &[(String, f32)], pictures: usize) -> Option<String> {
    let mut votes: Vec<(&str, usize, f32)> = Vec::new();
    for (n, s) in found {
        match votes.iter_mut().find(|v| v.0 == n) {
            Some(v) => {
                v.1 += 1;
                v.2 = v.2.max(*s);
            }
            None => votes.push((n, 1, *s)),
        }
    }
    let agreed: Vec<&(&str, usize, f32)> = votes.iter().filter(|v| v.1 >= 2).collect();
    match (&agreed[..], pictures, &votes[..]) {
        ([v], _, _) => Some(v.0.to_string()),
        ([], 1, [v]) if v.2 >= crate::namematch::MIN_SCORE + 0.1 => Some(v.0.to_string()),
        _ => None,
    }
}

/// `rematch_unnamed` over every round: (rows tried, sides named, ms).
fn rematch_rounds(s: &mut Session, feed: &[(i64, char, PathBuf)]) -> (usize, usize, u128) {
    let start = std::time::Instant::now();
    let glyphs = crate::namematch::load_glyphs();
    let (mut tried, mut named) = (0, 0);
    for m in &mut s.matches {
        let lobby: Vec<String> = m.lobby.players.iter().map(|p| p.name.clone()).collect();
        let (a, b) = rematch_unnamed(m, feed, &lobby, &glyphs);
        tried += a;
        named += b;
    }
    (tried, named, start.elapsed().as_millis())
}

#[cfg(test)]
#[path = "unread_tests.rs"]
pub(crate) mod unread_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// Seoul 2026-12-22, 10:54: up for 0.4 s, between two reads. The board is
    /// taken, on its one read, and nothing else the picture shows: fed to the
    /// round's own detector, such pictures changed what a cashout said (8:17).
    #[test]
    fn a_missed_scoreboard_gives_its_board_and_nothing_else() {
        let word = |text: &str, x: f32, y: f32, w: f32, rgb: Option<[u8; 3]>| crate::types::OcrWord { letters: None, again: false, icon: None, clear: None, text: text.into(), x, y, w, h: 0.014, rgb };
        let row = |i: usize, rgb: [u8; 3], name: &str, stats: [&str; 7]| {
            let y = crate::ocr::SB_ROW_YS[i] - 0.007;
            let cells = stats.iter().zip([0.4635, 0.501, 0.538, 0.576, 0.683, 0.782, 0.882]).map(|(t, x)| word(t, x - 0.004, y, 0.008, Some(rgb)));
            crate::types::OcrLine::from_words(std::iter::once(word(name, 0.23, y, 0.05, Some(rgb))).chain(cells).collect())
        };
        let full = vec![
            crate::types::OcrLine::from_words(vec![word("SEOUL", 0.904, 0.026, 0.035, None), word("2026", 0.947, 0.026, 0.028, None)]),
            crate::types::OcrLine::from_words(vec![word("COMBAT", 0.668, 0.146, 0.030, None), word("SUPPORT", 0.766, 0.146, 0.034, None), word("OBJECTIVE", 0.865, 0.146, 0.036, None)]),
        ];
        let rows = vec![
            row(0, [255; 3], "HOTGERERE", ["6", "2", "5", "3", "4,849", "967", "1,900"]),
            row(1, [25, 108, 130], "SCUEEDFECD", ["3", "3", "7", "4", "2,590", "1,444", "1,400"]),
            row(2, [25, 108, 130], "DECKPZATB", ["1", "1", "8", "1", "1,855", "215", "1,900"]),
        ];
        let prof = crate::hud::HudProfile::default_profile();
        let mut board = MissedBoard::default();
        let mut read = |region: &str, lines: &[crate::types::OcrLine]| board.feed(&prof, "HotGerere", &crate::types::Observation { video: true, t_ms: 654_500, region: region.into(), lines: lines.to_vec() });
        let mut plain = crate::detector::Detector::new(prof.clone(), "HotGerere");
        assert!(plain.feed(&crate::types::Observation { video: true, t_ms: 654_500, region: "full".into(), lines: full.clone() }).iter().any(|x| matches!(x, Signal::Map { .. })));
        // How that board stood is kept with it.
        assert!(matches!(&read("full", &full)[..], [Signal::BoardAt { .. }]));
        let got = read("sb_rows", &rows);
        assert!(matches!(&got[..], [Signal::Scoreboard { row, .. }, Signal::Roster { rows, .. }] if (row.elims, row.assists, row.deaths, row.revives) == (Some(6), Some(2), Some(5), Some(3)) && rows.len() == 3), "{got:?}");
    }
    use crate::ranked::Ranked;

    // ---- names matched by their letters (`rematch_unnamed`)

    #[test]
    fn one_weak_picture_names_nobody() {
        let weak = crate::namematch::MIN_SCORE + 0.05;
        assert_eq!(agreed_name(&[("Seke".into(), weak)], 1), None);
        assert_eq!(agreed_name(&[("Seke".into(), crate::namematch::MIN_SCORE + 0.15)], 1).as_deref(), Some("Seke"));
        // Two pictures, one says nothing: not two that agree.
        assert_eq!(agreed_name(&[("Seke".into(), 0.9)], 2), None);
        assert_eq!(agreed_name(&[("Seke".into(), weak), ("Seke".into(), weak)], 2).as_deref(), Some("Seke"));
    }

    /// A Stage 3 game: one round, 0-100 s, read live without in-round text.
    fn stage3_game() -> Session {
        let mut m = crate::session::SessionManager::new("Ranger");
        for t in (0..=20_000).step_by(1000) {
            m.on_signal(&Signal::InMatch { t, clock: None });
        }
        let mut s = m.session.take().unwrap();
        s.matches[0].ended_ms = Some(100_000);
        s.ended_ms = Some(100_000);
        s.round_reading_off = true;
        s.chunks.push(crate::session::ChunkRef::new("none.mp4", -60_000, 200_000));
        s
    }

    /// The read goes picture by picture, each at the time it was taken;
    /// the video fills in only where no picture is within 3/4 of a step
    /// (death screen, a skipped picture), and says so.
    #[test]
    fn pictures_are_read_at_their_own_times_and_video_fills_the_gaps() {
        let pics = [200, 1_210, 2_230, 6_000, 7_010];
        let got = read_times(0, 10_000, 1_000, &pics);
        let want = vec![(200, false), (1_210, false), (2_230, false), (3_000, true), (4_000, true), (5_000, true), (6_000, false), (7_010, false), (8_000, true), (9_000, true)];
        assert_eq!(got, want);
        // Only the window's own pictures.
        assert_eq!(read_times(1_000, 3_000, 1_000, &pics), vec![(1_210, false), (2_230, false)]);
        // No pictures (the results pass, a game without them): a step at a time, as before.
        assert_eq!(read_times(0, 3_000, 1_000, &[]), vec![(0, true), (1_000, true), (2_000, true)]);
    }

    /// Las Vegas 2026-12-04, Match 2, 6:29: "HotGerere > hnegftlefun585" was
    /// read at 6:29; the close look at 6:33 met the same row at 6:35, half
    /// hidden at first. A row the round already holds is no new kill.
    #[test]
    fn the_close_look_keeps_only_rows_the_round_lacks() {
        let mut s = stage3_game();
        s.player_name = "HotGerere".into();
        s.matches[0].kills.push(crate::lobby::KillRec { t_ms: 50_000, killer_raw: "HotGerere".into(), victim_raw: "hnegftlefun585".into(), ..Default::default() });
        s.recompute();
        let kill = |t, v: &str| Signal::Kill { t, killer: "HOTGERERE".into(), victim: v.into(), killer_rgb: None, victim_rgb: None, second: true, reads: vec![], seen: 0, video: 0, icon: None, at: vec![] };
        assert!(!nameless_keeps(&s, 52_000, &kill(56_000, "HNEGFTLEFUN585")));
        assert!(nameless_keeps(&s, 52_000, &kill(56_000, "GBMBPISSS")));
        // The same victim again long after is a kill of its own.
        assert!(nameless_keeps(&s, 70_000, &kill(72_000, "HNEGFTLEFUN585")));
        // Up when the look began: not kept.
        assert!(!nameless_keeps(&s, 52_000, &kill(52_300, "GBMBPISSS")));
    }

    /// Of a look where money came without a line: your team's elims alone, and
    /// none the round has.
    #[test]
    fn the_look_for_an_elims_line_keeps_only_your_teams_new_ones() {
        let mut s = stage3_game();
        let (blue, orange) = (Some([37, 154, 186]), Some([219, 126, 38]));
        s.matches[0].kills.push(crate::lobby::KillRec { t_ms: 50_000, killer_raw: "DutmrLutd".into(), victim_raw: "Kupuhu".into(), ..Default::default() });
        let kill = |t, victim: &str, killer_rgb, victim_rgb| Signal::Kill { t, killer: "x".into(), victim: victim.into(), killer_rgb, victim_rgb, second: false, reads: vec![], seen: 6, video: 6, icon: None, at: vec![] };
        let elim = |t| Signal::Elim { t, victim: None, source: crate::types::Source::Killfeed, confidence: 0.9 };
        let sigs = vec![kill(55_000, "kupuhu", blue, orange), elim(55_000), kill(55_100, "kjupak", blue, orange), elim(55_100), kill(55_200, "GilgoZxussirz", orange, blue), kill(55_300, "GilgoZxussirz", blue, blue)];
        let kept = unlined_keeps(&s, 0, sigs);
        assert_eq!(kept.iter().map(|x| x.t()).collect::<Vec<_>>(), [55_100, 55_100]);
    }

    /// Nozomi 2026-12-04 21:11: the recording stopped at 21:33:27 and the
    /// board's last death was stamped 21:33:30. Once no video file is open
    /// the footage is all there is: read it, whatever came after.
    #[test]
    fn footage_is_ready_once_no_video_file_is_open() {
        let s = stage3_game();
        // Video up to 99 s, the game over at 100 s (a death stamped later
        // makes no difference).
        assert!(footage_ready_at(&s, 99_000, false, 101_000));
        // Still recording past the end: wait for the file with the end in it.
        assert!(!footage_ready_at(&s, 99_000, true, 101_000));
        assert!(footage_ready_at(&s, 100_000, true, 101_000));
        // Recording on and on: after ten minutes, read what there is.
        assert!(footage_ready_at(&s, 99_000, true, 100_000 + 10 * 60_000 + 1));
    }

    #[test]
    fn assist_looks_cover_each_teammate_kill_once() {
        // Billy's kills at 110 and 115 s overlap: one stretch, read once.
        assert_eq!(assist_windows(&[192_000, 110_000, 115_000]), vec![(106_000, 117_000), (188_000, 194_000)]);
        assert!(assist_windows(&[]).is_empty());
    }

    #[test]
    fn reading_percent_follows_the_kept_place() {
        let s = stage3_game();
        let (a, b) = round_windows(&s)[0];
        assert_eq!(round_percent(&s, i64::MIN), 0);
        assert_eq!(round_percent(&s, a + (b - a) / 4), 25);
        assert_eq!(round_percent(&s, b + 1), 100);
        // Shown while a read runs, gone once it ends.
        set_reading(Some(("g1", 40)));
        assert_eq!(reading_now(), Some(("g1".to_string(), 40)));
        set_reading(None);
        assert_eq!(reading_now(), None);
    }

    #[test]
    fn round_windows_cover_each_round_with_margin() {
        let mut s = stage3_game();
        let a = s.matches[0].started_ms;
        assert_eq!(round_windows(&s), vec![(a - 20_000, 120_000)]);
        // The health bar never seen: still every round in full.
        crate::session::close_live_reading(&mut s, false);
        assert_eq!(round_windows(&s), vec![(a - 20_000, 120_000)]);
        assert!(rounds_wanted(&s) && reading_rounds(&s));
        // An older game read live in rounds, no mode: read in full too.
        s.round_reading_off = false;
        assert_eq!(round_windows(&s), vec![(a - 20_000, 120_000)]);
        // Read live in rounds, mode known: nothing to read.
        s.mode = Some("Quick Cash".into());
        assert!(!rounds_wanted(&s));
    }

    #[test]
    fn the_round_read_keeps_everything_in_the_rounds() {
        let mut s = stage3_game();
        let elim = Signal::Elim { t: 5_000, victim: None, source: crate::types::Source::Merged, confidence: 0.9 };
        let mode = Signal::Mode { t: 5_000, name: "Quick Cash".into(), tournament: false };
        let names = Signal::Roster { t: 5_000, rows: vec![], teams: vec![] };
        let chat = Signal::Chat { t: 5_000, kind: crate::lobby::ChatKind::Joined, name: "Junjie".into() };
        for hud_seen in [true, false] {
            crate::session::close_live_reading(&mut s, hud_seen);
            assert!(round_keep(&s, &elim) && round_keep(&s, &mode));
            assert!(round_keep(&s, &names) && round_keep(&s, &chat), "scoreboard names and chat are kept");
        }
        // Even an older game's (read live in rounds): the footage owns them.
        s.round_reading_off = false;
        assert!(round_keep(&s, &elim) && round_keep(&s, &mode));
    }

    /// Read again from the video alone, a report is only replaced by one that knows as
    /// much. Without the bar's slant it is offered, once.
    #[test]
    fn a_worse_read_does_not_replace_a_report() {
        let old = crate::moments::tests::fights(1);
        let known = |s: &Session| s.matches.iter().flat_map(|m| &m.kills).filter(|k| k.killer.is_some() && k.victim.is_some()).count();
        assert!(known(&old) > 0 && !read_worse(&old, &old));
        let mut less = old.clone();
        less.matches.iter_mut().flat_map(|m| &mut m.kills).find(|k| k.killer.is_some() && k.victim.is_some()).unwrap().victim = None;
        assert!(read_worse(&less, &old) && !read_worse(&old, &less));
        // Your own numbers: one less is worse, but for what the scoreboard didn't have.
        let with = |elims: i64, board: Option<i64>, combat: Option<i64>| {
            let mut s = old.clone();
            s.matches[0].stats.elims = elims;
            s.matches[0].scoreboards = board.map(|n| crate::session::ScoreSnapshot { t_ms: 1, row: crate::types::ScoreRow { elims: Some(n), ..Default::default() }, rejected: false, final_screen: false }).into_iter().collect();
            s.totals.combat = combat;
            s
        };
        assert!(read_worse(&with(5, None, None), &with(6, None, None)) && read_worse(&with(5, None, None), &with(6, Some(6), None)));
        assert!(!read_worse(&with(5, None, None), &with(6, Some(5), None)) && !read_worse(&with(7, None, None), &with(6, Some(6), None)));
        for (new, worse) in [(None, true), (Some(2_000), true), (Some(2_360), false), (Some(5_379), false)] {
            assert_eq!(read_worse(&with(5, None, new), &with(5, None, Some(2_360))), worse, "{new:?}");
        }
        let mut s = old;
        (s.hud_problem, s.layout) = (Some("never seen".into()), Some(Default::default()));
        assert!(bar_unknown(&s));
        s.loadouts = Some(Default::default());
        set_slant(&mut s, false);
        assert!(!bar_unknown(&s) && !s.hud_layout().slanted() && s.loadouts.is_some());
        set_slant(&mut s, true);
        assert!(s.hud_layout().slanted() && s.loadouts.is_none());
    }

    #[test]
    fn a_game_read_again_gets_its_seed() {
        let r = |seed, rs| Some(Ranked { seed, rs_before: Some(rs), ..Default::default() });
        assert_eq!(rank_after_again(r(None, 28_000), r(Some(6), 1)), r(Some(6), 28_000));
        assert_eq!(rank_after_again(r(Some(6), 28_000), r(None, 1)), r(Some(6), 28_000));
        assert_eq!((rank_after_again(None, r(Some(6), 1)), rank_after_again(None, None)), (r(Some(6), 1), None));
    }

    /// December 5 18:50: 2 of 11 elims had their moment after it was read again, the times
    /// of the read before stood in their way.
    #[test]
    fn what_followed_the_old_read_stays_only_where_it_fits_the_new_one() {
        use crate::beat::Beat;
        let mut s = crate::moments::tests::fights(1);
        s.read_again = true;
        let elims: Vec<i64> = crate::moments::all_deeds(&s).iter().map(|d| d.t_ms).collect();
        s.beats = elims.iter().map(|t| Beat::new(*t, Some(t - 500), Some(t - 400), None)).collect();
        s.openings = vec![serde_json::from_value(serde_json::json!({ "look": crate::opening::LOOK, "at_ms": elims[0], "from_ms": elims[0] - 9_000 })).unwrap()];
        (s.stage, s.loadouts) = (Some(Default::default()), Some(Default::default()));
        let read = |parts: &[Part]| {
            let mut s = s.clone();
            take_again(&mut s, parts);
            s
        };
        // All the same: nothing found in the video is looked for again.
        let same = read(&[]);
        assert_eq!((&same.beats, same.read_again), (&s.beats, false));
        assert!(same.stage.is_some() && same.loadouts.is_some());
        // Its health and its assists can be others all the same.
        assert!(same.openings.is_empty());
        // The first elim read 400 ms later.
        let first = elims[0];
        let later: Part = Box::new(move |s| s.matches[0].events.iter_mut().filter(|e| e.t_ms == first).map(|e| e.t_ms += 400).count() > 0);
        assert_eq!(read(&[later]).beats, s.beats[1..]);
        // A round that ended otherwise.
        let ended: Part = Box::new(|s| s.matches[0].ended_ms.replace(1).is_some());
        let other = read(&[ended]);
        assert!(other.stage.is_none() && other.loadouts.is_none());
    }

    /// 27 December: where a highlight starts was only what the app found, and a new read finds it
    /// anew. One the player picked is theirs. Written as in a report, so it fails without that.
    #[test]
    fn a_start_the_player_picked_outlives_a_new_read() {
        let mut s = crate::moments::tests::fights(3);
        s.read_again = true;
        let film = [(i64::MIN, i64::MAX)];
        let all = crate::moments::find(&s, &film);
        let (at, mine) = (all[1].at_ms, all[1].at_ms - 7_300);
        assert_ne!(all[1].start_ms, mine);
        s.marks = vec![serde_json::from_value(serde_json::json!({ "at_ms": at, "start_ms": all[1].start_ms, "end_ms": all[1].end_ms, "round": all[1].round, "title": "", "detail": "", "from_ms": mine })).unwrap()];
        let starts = |s: &Session| crate::moments::find(s, &film).iter().map(|m| (m.at_ms, m.start_ms)).collect::<Vec<_>>();
        let want: Vec<_> = all.iter().map(|m| (m.at_ms, if m.at_ms == at { mine } else { m.start_ms })).collect();
        assert_eq!(starts(&s), want, "only that one");
        // Read again, and the app now finds where its fight began: the pick stays, also in the file.
        take_again(&mut s, &[]);
        s.openings = vec![serde_json::from_value(serde_json::json!({ "look": crate::opening::LOOK, "at_ms": at, "from_ms": at - 5_000 })).unwrap()];
        let back: Session = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(starts(&back), want, "after a new read");
        // Its first elim is read a moment later than before.
        let later: Part = Box::new(move |s| s.matches[0].events.iter_mut().filter(|e| e.t_ms == at).map(|e| e.t_ms += 400).count() > 0);
        take_again(&mut s, &[later]);
        assert_eq!(crate::moments::find(&s, &film).iter().find(|m| m.at_ms == at + 400).map(|m| m.start_ms), Some(mine));
    }

    /// A star the player took off the saved ones, and the game read again, its elims a little later.
    #[test]
    fn a_star_taken_off_the_saved_ones_stays_off_after_a_new_read() {
        let (mut s, film) = (crate::moments::tests::bernal(), [(i64::MIN, i64::MAX)]);
        let all = crate::moments::find(&s, &film);
        let at = all.iter().find(|m| m.star).unwrap().at_ms;
        crate::moments::save(&mut s, &all, at).unwrap();
        let all = crate::moments::find(&s, &film);
        assert!(all.iter().any(|m| m.at_ms == at && m.saved && m.by_app));
        crate::moments::mark(&mut s, &all, at, false, 0).unwrap();
        s.read_again = true;
        let later: Part = Box::new(move |s| s.matches[0].events.iter_mut().filter(|e| e.t_ms == at).map(|e| e.t_ms += 400).count() > 0);
        take_again(&mut s, &[later]);
        let now = crate::moments::find(&s, &film);
        assert!(now.iter().any(|m| m.star && !m.saved && (at..=at + 400).contains(&m.at_ms)));
        assert!(!crate::moments::stars_to_save(&s, &now).iter().any(|t| (at..=at + 400).contains(t)));
    }

    #[test]
    fn a_game_once_read_is_not_read_again_by_itself() {
        let mut s = stage3_game();
        s.map = Some("Monaco".into());
        s.art = ART_VERSION;
        assert!(rounds_wanted(&s) && !read_another_way(&s));
        // Any earlier read of the rounds stands.
        (s.rounds, s.reads) = (1, READS_VERSION);
        assert!(!rounds_wanted(&s) && !s.rounds_to_come());
        // Its banner check goes with that read...
        assert!(banners_wanted(&s) && !read_another_way(&s));
        // ...and not with one the app no longer makes: left, and marked.
        s.reads = READS_VERSION - 1;
        assert!(!banners_wanted(&s) && !pending(&s) && read_another_way(&s));
        s.banners = 1;
        assert!(!read_another_way(&s));
        // Nothing to read it again from.
        (s.banners, s.footage_deleted) = (0, true);
        assert!(!read_another_way(&s));
    }

    #[test]
    fn round_reading_resumes_after_a_stop() {
        let mut s = stage3_game();
        s.map = Some("Monaco".into());
        s.banners = BANNERS_VERSION;
        s.art = ART_VERSION;
        assert!(pending(&s));
        // A game starting stops the read: an error, and nothing is marked
        // done, so the next pass reads the rounds again.
        assert!(read_rounds(&s, &|f: &str| PathBuf::from(f), &[], &RoundProgress::fresh(), &Default::default(), &Default::default(), &mut |_| {}, &|| true).is_err());
        assert!(pending(&s));
        (s.rounds, s.reads) = (ROUNDS_VERSION, READS_VERSION);
        assert!(pending(&s), "the close looks are still to come");
        s.looks = LOOKS_VERSION;
        assert!(!pending(&s));
    }

    fn assist(t: i64) -> Signal {
        Signal::Assist { t, name: None }
    }

    #[test]
    fn progress_keeps_only_what_the_reader_is_done_with() {
        // Read up to 100 s: what came in the last 20 s may still be held
        // back by the reader, so the mark is 80 s and only earlier finds.
        let p = RoundProgress::at(100_000, &RoundProgress::fresh(), &[assist(70_000), assist(85_000)]);
        assert_eq!(p.done_to_ms, 80_000);
        assert_eq!(p.sigs, vec![assist(70_000)]);
        assert_eq!(p.version, READS_VERSION);
        // Never backwards; earlier finds kept.
        let q = RoundProgress::at(90_000, &p, &[assist(82_000)]);
        assert_eq!(q.done_to_ms, 80_000);
        assert_eq!(q.sigs, vec![assist(70_000)]);
        let r = RoundProgress::at(130_000, &p, &[assist(82_000), assist(115_000)]);
        assert_eq!(r.done_to_ms, 110_000);
        assert_eq!(r.sigs, vec![assist(70_000), assist(82_000)]);
    }

    #[test]
    fn resumed_read_starts_a_little_before_its_mark() {
        let w = [(0, 100_000), (200_000, 300_000)];
        assert_eq!(windows_after(&w, 50_000), vec![(30_000, 100_000), (200_000, 300_000)]);
        assert_eq!(windows_after(&w, 150_000), vec![(200_000, 300_000)]);
        assert_eq!(windows_after(&w, RoundProgress::fresh().done_to_ms), w.to_vec());
        assert!(windows_after(&w, 400_000).is_empty());
    }

    #[test]
    fn a_name_put_right_counts_for_games_still_to_be_read() {
        let dir = std::env::temp_dir().join(format!("finals_post_name_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let st = Store::new(&dir).unwrap();
        // The name a game is read under: what it had, your rows on its boards.
        let read = |had: &str, boards: &[&str], rounds: u32, again: bool, now: &str| {
            let mut s = crate::shrink::tests::read_game(0);
            (s.id, s.player_name, s.round_reading_off, s.rounds, s.read_again) = ("g".into(), had.into(), true, rounds, again);
            s.matches[0].roster_reads = boards.iter().map(|n| crate::lobby::RosterRead { t_ms: 0, teams: Vec::new(), rows: vec![crate::lobby::RosterRow { name: n.to_string(), rgb: None, own: true, stats: Default::default(), build: None, tag: None, rs: None, cells: true, drawn: None, y: None }] }).collect();
            s.matches.truncate(1);
            st.save_session(&s).unwrap();
            read_under(&st, "g", now).unwrap();
            st.load_session("g").unwrap().player_name
        };
        assert_eq!(read("Rangr", &[], 0, false, "Ranger"), "Ranger", "not read yet");
        assert_eq!(read("Ranger", &[], 0, false, " "), "Ranger");
        // Read before: a slip of the keys is put right, a real change isn't.
        assert_eq!(read("Rangr", &["RANGER"], 2, true, "Ranger"), "Ranger");
        assert_eq!(read("OldName", &["OLDNAME", "0LDNAM"], 2, true, "Ranger"), "OldName");
        assert_eq!(read("OldName", &[], 2, true, "Ranger"), "OldName", "nothing says it was wrong");
        assert_eq!(read("", &[], 2, true, "Ranger"), "Ranger");
        assert_eq!(read("Rangr", &["RANGER"], 2, false, "Ranger"), "Rangr", "not asked for");
        // Half read under the old one.
        save_progress(&st, "g", &RoundProgress::fresh());
        assert_eq!(read("Rangr", &[], 0, false, "Ranger"), "Rangr");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn round_progress_is_kept_on_disk_until_done() {
        let dir = std::env::temp_dir().join(format!("finals_post_progress_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::new(&dir).unwrap();
        assert_eq!(load_progress(&store, "g1"), RoundProgress::fresh());
        let p = RoundProgress::at(100_000, &RoundProgress::fresh(), &[assist(70_000)]);
        save_progress(&store, "g1", &p);
        assert_eq!(load_progress(&store, "g1"), p);
        // Another game's place is its own.
        assert_eq!(load_progress(&store, "g2"), RoundProgress::fresh());
        // A place kept by an older way of reading is not used.
        save_progress(&store, "g1", &RoundProgress { version: READS_VERSION - 1, ..p.clone() });
        assert_eq!(load_progress(&store, "g1"), RoundProgress::fresh());
        // The file as the version before 2026-12-22 left it, half way through
        // a game: its assist may be a watched teammate's. Read from the start.
        std::fs::write(progress_path(&store, "g1"), r#"{"version":2,"done_to_ms":80000,"sigs":[{"Assist":{"t":70000}}]}"#).unwrap();
        assert_eq!(load_progress(&store, "g1"), RoundProgress::fresh());
        save_progress(&store, "g1", &p);
        remove_progress(&store, "g1");
        assert_eq!(load_progress(&store, "g1"), RoundProgress::fresh());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reading_tag_only_while_a_games_rounds_wait_for_the_recording() {
        let mut s = stage3_game();
        assert!(reading_rounds(&s));
        // Given up on: the report says why instead, and it is no longer queued.
        s.read_problem = Some("the video is unreadable".into());
        assert!(!reading_rounds(&s) && !pending(&s));
        s.read_problem = None;
        s.rounds = ROUNDS_VERSION;
        assert!(!reading_rounds(&s));
        // An older game read live, only its mode missing: its stats are all
        // there already.
        let mut s = stage3_game();
        s.round_reading_off = false;
        assert!(!reading_rounds(&s));
        // No recording left to read.
        let mut s = stage3_game();
        s.footage_deleted = true;
        assert!(!reading_rounds(&s));
        // Still being played.
        let mut s = stage3_game();
        s.ended_ms = None;
        assert!(!reading_rounds(&s));
    }

    #[test]
    fn the_read_keeps_its_place_from_the_first_seconds() {
        // Nothing kept yet: due at once (an overflow here once meant never).
        assert!(place_due(-600_000, None));
        assert!(place_due(1_796_363_584_216, None));
        assert!(!place_due(4_000, Some(0)));
        assert!(place_due(5_000, Some(0)));
    }

    fn ranked_game(r: Ranked) -> Session {
        let mut s = Session::new(0, "Ranger");
        s.mode = Some("Ranked Tournament".into());
        s.ranked = Some(r);
        s
    }

    #[test]
    fn missing_new_rs_sends_the_recording_back_for_it() {
        // Bernal ranked, 2026-12-03: placement and the RS change were read
        // live, the new RS wasn't; it's on the results screen in the footage.
        let s = ranked_game(Ranked { placement_read: Some(1), base_read: Some(1_254), perf_read: Some(32), ..Default::default() });
        assert!(results_missing(&s));
        // Everything read live: nothing to look for.
        let mut s = ranked_game(Ranked { placement_read: Some(1), base_read: Some(1_254), rs_after_read: Some(28_499), ..Default::default() });
        s.map = Some("Bernal".into());
        assert!(!results_missing(&s));
    }

    #[test]
    fn reading_waits_for_stills_and_cleans_up_after() {
        let dir = std::env::temp_dir().join(format!("finals_post_stills_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let st = Store::new(&dir).unwrap();
        let now = crate::clock::now_ms();
        let mut s = Session::new(now - 600_000, "Ranger");
        s.ended_ms = Some(now - 10_000);
        s.chunks.push(crate::session::ChunkRef::new("c.mp4", now - 600_000, now));
        st.save_session(&s).unwrap();
        std::fs::write(st.chunk_path("c.mp4"), b"not a video").unwrap();
        // Stills still being taken: nothing is read yet, and they stay.
        std::fs::create_dir_all(st.stills_dir(&s.id)).unwrap();
        std::fs::write(st.stills_dir(&s.id).join(format!("{now}.jpg")), b"jpg").unwrap();
        st.set_stills_until(&s.id, now + 60_000);
        assert!(run(&st, &s.id, &|| false).unwrap().is_none());
        assert!(st.stills_dir(&s.id).exists());
        // The report needs nothing more (read elsewhere already): the
        // leftover stills go when it comes up.
        st.set_stills_until(&s.id, 0);
        s.footage_deleted = true;
        st.save_session(&s).unwrap();
        assert!(run(&st, &s.id, &|| false).unwrap().is_none());
        assert!(!st.stills_dir(&s.id).exists());
    }

    /// The looks after the round read take a while: what the player does to
    /// the report meanwhile stands.
    #[test]
    fn edits_and_deletes_during_a_read_stand() {
        let dir = std::env::temp_dir().join(format!("finals_post_edits_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let st = Store::new(&dir).unwrap();
        let mut s = stage3_game();
        s.player_name = "HotGerere".into();
        s.mode = Some("Ranked".into());
        st.save_session(&s).unwrap();
        let elim = |t| Signal::Elim { t, victim: Some("SEKE".into()), source: crate::types::Source::Popup, confidence: 0.8 };
        use crate::session::EventKind;
        let count = |s: &Session, kind| s.matches.iter().flat_map(|m| &m.events).filter(|e| e.kind == kind).count();
        let by_hand = |rs| st.edit(&s.id, |s| Ok(s.ranked.get_or_insert_with(Default::default).rs_after_manual = Some(rs))).unwrap();
        let (read, changed) = st.edit(&s.id, |s| Ok(take_rounds(s, &[elim(50_000)], &[]))).unwrap();
        assert!(changed);
        assert_eq!((count(&read, EventKind::Elim), read.rounds, read.looks), (1, ROUNDS_VERSION, 0));
        // Entered by hand during the close looks, then during the banner check.
        by_hand(26_000);
        let looks = Looks { assists: vec![Signal::Assist { t: 60_000, name: None }], names: vec![elim(80_000)], ..Looks::default() };
        st.edit(&s.id, |s| Ok(take_looks(s, &looks))).unwrap();
        by_hand(27_000);
        let banner = crate::session::DeathBanner { start_ms: 70_000, end_ms: 75_000, fresh: Some(true), killer: None };
        let check = |s: &mut Session| Ok(take_banners(s, &[], &[banner.clone()], &[(banner.clone(), vec![])]));
        let (read, ()) = st.edit(&s.id, check).unwrap();
        assert_eq!(read.ranked.as_ref().and_then(|r| r.rs_after_manual), Some(27_000));
        assert_eq!([EventKind::Elim, EventKind::Assist, EventKind::Death].map(|k| count(&read, k)), [2, 1, 1]);
        assert_eq!((read.looks, read.banners), (LOOKS_VERSION, BANNERS_VERSION));
        // Deleted while the read went on: it isn't written back.
        st.delete_session(&s.id).unwrap();
        assert!(st.edit(&s.id, check).is_err());
        assert!(!st.session_path(&s.id).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A game starting in the read's last minute: 2026-12-05_19-29-47 was
    /// saved as read with its assists and names never looked for.
    #[test]
    fn close_looks_a_game_stopped_run_the_next_time() {
        use crate::lobby::RosterRow;
        let dir = std::env::temp_dir().join(format!("finals_post_looks_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let st = Store::new(&dir).unwrap();
        let mut s = stage3_game();
        s.player_name = "HotGerere".into();
        (s.map, s.art, s.results, s.banners) = (Some("Monaco".into()), ART_VERSION, RESULTS_VERSION, BANNERS_VERSION);
        st.save_session(&s).unwrap();
        super::unread_tests::grey_video(&st.chunk_path("none.mp4"), 120);
        // The rounds are read, all but putting them in: a teammate's kill,
        // which gets a look for its ASSIST pop-up.
        let (blue, pink) = (Some([28, 121, 181]), Some([174, 20, 57]));
        let row = |n: &str, rgb, own| RosterRow { name: n.into(), rgb, own, stats: Default::default(), build: None, tag: None, rs: None, cells: false, drawn: None, y: None };
        let names = Signal::Roster { t: 10_000, rows: vec![row("HOTGERERE", None, true), row("KUURAKZAZZUH", blue, false), row("SEKE", pink, false)], teams: vec![] };
        let kill = Signal::Kill { t: 50_000, killer: "KUURAKZAZZUH".into(), victim: "SEKE".into(), killer_rgb: blue, victim_rgb: pink, second: false, reads: vec![], seen: 1, video: 0, icon: None, at: vec![] };
        save_progress(&st, &s.id, &RoundProgress { done_to_ms: 10_000_000, sigs: vec![names, kill], ..RoundProgress::fresh() });
        let pic = st.feed_dir().join(crate::feedpics::file_name(50_000, 'k'));
        std::fs::create_dir_all(st.feed_dir()).unwrap();
        std::fs::write(&pic, b"x").unwrap();
        // The game starts once the round read is in.
        assert!(run(&st, &s.id, &|| !progress_path(&st, &s.id).exists()).is_err());
        let now = st.load_session(&s.id).unwrap();
        assert_eq!((now.rounds, now.looks, now.matches[0].kills.len()), (ROUNDS_VERSION, 0, 1));
        assert!(pending(&now) && pic.exists());
        run(&st, &s.id, &|| false).unwrap();
        let now = st.load_session(&s.id).unwrap();
        assert_eq!((now.looks, now.matches[0].kills.len()), (LOOKS_VERSION, 1));
        assert!(!pending(&now) && !pic.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Deleting a game while it is read stops the read there, without a
    /// problem to report and without leaving its place behind.
    #[test]
    fn deleting_a_game_stops_its_read() {
        let dir = std::env::temp_dir().join(format!("finals_post_deleted_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let st = Store::new(&dir).unwrap();
        let s = stage3_game();
        st.save_session(&s).unwrap();
        super::unread_tests::grey_video(&st.chunk_path("none.mp4"), 2);
        save_progress(&st, &s.id, &RoundProgress::fresh());
        let asked = std::cell::Cell::new(0);
        let stop = || {
            asked.set(asked.get() + 1);
            st.delete_session(&s.id).unwrap();
            false
        };
        assert!(run(&st, &s.id, &stop).unwrap().is_none());
        assert_eq!(asked.get(), 1, "it went on");
        assert!(!st.session_path(&s.id).exists() && !progress_path(&st, &s.id).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stills_cover_the_results_screens_and_never_a_match() {
        let id = |s: &str| s.to_string();
        // The end was seen while the game is still open: stills from then.
        assert_eq!(stills_wanted(None, Some((id("g1"), Some(100_000))), true, 110_000), Some((id("g1"), 100_000 + RESULTS_SPAN_MS)));
        // Kept on when the report then closes, until their time is up.
        let cur = Some((id("g1"), 100_000 + RESULTS_SPAN_MS));
        assert_eq!(stills_wanted(cur.clone(), None, true, 200_000), cur);
        assert_eq!(stills_wanted(cur.clone(), None, true, 100_000 + RESULTS_SPAN_MS + 1), None);
        // THE FINALS closed: nothing to take them of.
        assert_eq!(stills_wanted(cur.clone(), None, false, 200_000), None);
        // A game in play (no end seen): never, whatever came before.
        assert_eq!(stills_wanted(cur.clone(), Some((id("g2"), None)), true, 200_000), None);
        assert_eq!(stills_wanted(None, Some((id("g2"), None)), true, 200_000), None);
    }

    /// Cut only where another file begins; a moment only a still has stays
    /// with the file before it.
    #[test]
    fn a_read_is_cut_where_another_file_begins() {
        let chunk = |t: i64| match t {
            0..120 => Some(0),
            120..240 => Some(1),
            _ => None,
        };
        let runs = runs_of(&[(100, 130), (130, 150), (230, 260)], |a, b| (a..b).step_by(10).collect(), chunk, |t| t == 250);
        let said: Vec<String> = runs
            .iter()
            .map(|r| r.iter().map(|x| match x {
                Step::Picture { window, t, chunk } => format!("{window}:{t}{}", if chunk.is_some() { "" } else { "s" }),
                Step::Rest { window, to } => format!("{window}>{to}"),
            }).collect::<Vec<_>>().join(" "))
            .collect();
        assert_eq!(said, ["0:100 0:110 0>130", "0:120 0>130 1:130 1:140 1>150 2:230 2:250s 2>260"]);
    }

    /// The file whose turn it is always gets on, whatever the later ones hold.
    #[test]
    fn frames_ahead_wait_for_room() {
        let room = Room::new(2);
        assert!(room.take(1, AHEAD_BYTES));
        assert!(room.take(0, 1_000));
        std::thread::scope(|sc| {
            let later = sc.spawn(|| room.take(1, 1_000));
            let first = sc.spawn(|| room.take(0, 1_000));
            room.change(|h| h.of[0] -= 1_000);
            assert!(first.join().unwrap());
            assert!(!later.is_finished());
            drop(Closing(&room));
            assert!(!later.join().unwrap());
        });
    }

    #[test]
    fn stills_are_used_before_video() {
        let stills: Vec<(i64, PathBuf)> = [10_000, 11_000, 12_050].iter().map(|t| (*t, PathBuf::from(format!("{t}.jpg")))).collect();
        // A still within the step of the moment wanted is used.
        assert_eq!(still_for(11_000, &stills), Some(&PathBuf::from("11000.jpg")));
        assert_eq!(still_for(12_000, &stills), Some(&PathBuf::from("12050.jpg")));
        assert_eq!(still_for(10_400, &stills), Some(&PathBuf::from("10000.jpg")));
        // None near it (before the stills began, or after): the video.
        assert_eq!(still_for(9_000, &stills), None);
        assert_eq!(still_for(14_000, &stills), None);
        assert_eq!(still_for(11_000, &[]), None);
    }

    #[test]
    fn missing_map_is_looked_for_in_the_recording() {
        // Fangwai ranked, 2026-12-03: the end banner showed the map name 3 s
        // after the rest; live reading stopped at "DEFEATED RANKED CASHOUT /".
        let mut s = ranked_game(Ranked { placement_read: Some(5), base_read: Some(-395), rs_after_read: Some(26_000), ..Default::default() });
        assert!(results_missing(&s), "ranked game with everything but the map");
        let mut q = Session::new(0, "Ranger");
        q.mode = Some("Quick Cash".into());
        assert!(results_missing(&q), "any mode");
        assert!(apply_results(&mut s, &[Signal::Map { t: 5_000, name: "Fangwai City".into() }]));
        assert_eq!(s.map.as_deref(), Some("Fangwai City"));
        assert!(!results_missing(&s));
        // A map already read stands.
        assert!(!apply_results(&mut s, &[Signal::Map { t: 6_000, name: "Seoul".into() }]));
        assert_eq!(s.map.as_deref(), Some("Fangwai City"));
    }

    #[test]
    fn a_team_deathmatch_left_at_its_end_has_its_result() {
        // Fortune Stadium 2026-12-05 13:09, as if left at the banner.
        let left = |mode: &str, had: Option<EndKind>| {
            let mut s = crate::moments::tests::game();
            (s.mode, s.map, s.ranked, s.result) = (Some(mode.into()), Some("Fortune Stadium".into()), None, had);
            s.matches[0].end_kind = None;
            let looked = results_missing(&s);
            apply_results(&mut s, &[Signal::MatchEnd { t: 9_000, kind: EndKind::Out, text: "ELIMINATED".into() }]);
            (looked, s.result, s.matches.last().unwrap().end_kind)
        };
        assert_eq!(left("Team Deathmatch", None), (true, Some(EndKind::Out), Some(EndKind::Out)));
        assert_eq!(left("Team Deathmatch", Some(EndKind::Generic)).1, Some(EndKind::Out), "only MATCH SUMMARY was seen");
        assert_eq!(left("Team Deathmatch", Some(EndKind::Victory)), (false, Some(EndKind::Victory), None), "what the game said stands");
        assert_eq!(left("Quick Cash", None), (false, None, None));
    }

    #[test]
    fn a_map_found_later_gets_its_banner_picture() {
        // Fangwai and Galaxy, 2026-12-03: found in the footage after the
        // banner step had run without a map, so their games stayed plain.
        let mut s = ranked_game(Ranked::default());
        s.art = ART_VERSION;
        let sigs = [Signal::Map { t: 0, name: "Galaxy Estates".into() }];
        let with = art_source(&s, Some(&sigs[..])).expect("needs the banner now");
        assert_eq!(with.map.as_deref(), Some("Galaxy Estates"));
        assert!(art_source(&s, Some(&[][..])).is_none(), "nothing found, banner step done");
        s.map = Some("Seoul".into());
        assert!(art_source(&s, Some(&sigs[..])).is_none(), "map was already known");
        s.art = 0;
        assert!(art_source(&s, None).is_some(), "banner step not done yet");
    }

    #[test]
    fn missing_map_also_reads_the_start_of_the_game() {
        // Galaxy ranked, 2026-12-03: the end screens' footage was gone; the
        // map card shows at the start.
        let mut s = ranked_game(Ranked::default());
        s.started_ms = 1_000_000;
        s.ended_ms = Some(1_600_000);
        let w = results_windows(&s, 2_000_000);
        assert!(w.iter().any(|&(a, b)| a <= 1_000_000 && b >= 1_000_000 + 60_000), "{w:?}");
        // Fangwai 2026-12-26 00:21: out, and back in the menu before the end screens.
        // The loading screen was on a minute before the game.
        assert!(w.iter().any(|&(a, b)| a <= 1_000_000 - 60_000 && b >= 1_000_000), "{w:?}");
        s.map = Some("Galaxy Estates".into());
        assert!(results_windows(&s, 2_000_000).iter().all(|&(a, _)| a > 1_000_000), "map known: end screens only");
    }

    /// The bar along the bottom as it comes up: Skyway 2026-12-04 at 5:06
    /// ("ELIMINATED BY: [ZOIU] SOLET", a new death), and at 5:14 after the
    /// replay ("TEAM RESPAWNING IN 22", the same death).
    #[test]
    fn the_banner_bar_says_new_death_or_same_one() {
        let line = |t: &str| crate::types::OcrLine::from_words(t.split_whitespace().map(|w| crate::types::OcrWord { letters: None, again: false, icon: None, clear: None, text: w.into(), x: 0.4, y: 0.95, w: 0.05, h: 0.02, rgb: None }).collect());
        assert_eq!(banner_text(&[line("ELIMINATED BY: [ZOIU] SOLET")]), (Some(true), Some("SOLET".into())));
        assert_eq!(banner_text(&[line("ELIMINATEDBY: Glipek")]), (Some(true), Some("Glipek".into())));
        // As read off the footage (Skyway 2026-12-04 at 9:22 and 5:06).
        assert_eq!(banner_text(&[line("fliMINATfDBY.•"), line("KUPOPUYx")]), (Some(true), Some("KUPOPUYx".into())));
        assert_eq!(banner_text(&[line("fliMlNATfDBV: CEPUCM")]), (Some(true), Some("CEPUCM".into())));
        assert_eq!(banner_text(&[line("RfSPAWNAVAIUB1f1N29 02")]), (Some(false), None));
        assert_eq!(banner_text(&[line("Scoreboard")]), (None, None));
        // Galaxy Estates 2026-12-28 22:46, 12:25: your own CL-40 got you too.
        for t in ["ELIMINATED SELF", "fillWINATfD SfLF", "ELIMINATED 5ELF"] {
            assert_eq!(banner_text(&[line(t)]), (Some(true), Some(crate::session::BAR_SELF.into())), "{t}");
        }
        // A player of that name; and one of two words, with the tag or without.
        assert_eq!(banner_text(&[line("ELIMINATED BY: SELF")]).1.as_deref(), Some("SELF"));
        assert_eq!(banner_text(&[line("ELIMINATED BY: LAKTWSLOGU")]).1.as_deref(), Some("LAKTWSLOGU"));
        assert_eq!(banner_text(&[line("ELIMINATED BY: ALISUGANP COBA")]).1.as_deref(), Some("ALISUGANP COBA"));
        // Skyway 2026-12-24 22:22, R2 3:33: nobody did it, and "A HAZARD" is no player.
        assert_eq!(banner_text(&[line("ELIMINATED BY A HAZARD")]), (Some(true), Some(crate::session::BAR_HAZARD.into())));
        assert_eq!(banner_text(&[line("ELIMINATED BY: HAZARD")]).1.as_deref(), Some("HAZARD"));
        // The name not up yet.
        assert_eq!(banner_text(&[line("ELIMINATED BY:")]), (Some(true), None));
        assert_eq!(banner_text(&[line("TEAM RESPAWNING IN 22")]), (Some(false), None));
        assert_eq!(banner_text(&[line("RESPAWN AVAILABLE IN 12")]), (Some(false), None));
        assert_eq!(banner_text(&[]), (None, None));
    }

    /// The bar off the owner's videos (`tests/fixtures/bars`), 2026-12-24 to 28: names
    /// letter for letter and never the clan tag, which was taken for the name; with
    /// the HUD slanted and flat, in 720 lines and more, and on a wide screen.
    #[test]
    fn the_killer_of_the_time_before_is_looked_at_again() {
        let by = |k: &str| Some((Some(true), Some(k.to_string())));
        // 2026-12-30 14:32, 5:33: nothing yet, the one before for a frame, then who it was.
        assert_eq!(bar_as_it_came(|dt| if dt < 500 { Some((None, None)) } else if dt < 530 { by("DPDIDDLAP") } else { by("HNBEANJ") }), (Some(true), Some("HNBEANJ".into())));
        // Gone by then, or not read: the name it had.
        assert_eq!(bar_as_it_came(|dt| if dt < 1_700 { by("XUCICE").filter(|_| dt == 1_600) } else { Some((Some(false), None)) }), (Some(true), Some("XUCICE".into())));
        assert_eq!(bar_as_it_came(|_| Some((Some(true), None))), (Some(true), None));
        assert_eq!(bar_as_it_came(|_| Some((Some(false), None))), (Some(false), None));
        assert_eq!(bar_as_it_came(|_| None), (None, None));
    }

    #[test]
    fn the_banner_check_follows_the_round_read() {
        let mut s = stage3_game();
        s.map = Some("Monaco".into());
        s.art = ART_VERSION;
        (s.rounds, s.reads) = (ROUNDS_VERSION, READS_VERSION);
        s.looks = LOOKS_VERSION;
        assert!(pending(&s), "rounds read, banners still to check");
        s.banners = BANNERS_VERSION;
        assert!(!pending(&s));
        // Older games read live in rounds aren't checked.
        s.banners = 0;
        s.round_reading_off = false;
        s.mode = Some("Cashout".into());
        assert!(!banners_wanted(&s));
    }

    /// Fangwai City ranked, 2026-12-03 18:56, the panel a second apart. The
    /// video stops about 10 s after a game, before the panel: only the stills
    /// have it, and they are read whether there is video then or not.
    #[test]
    fn the_rank_panel_is_read_from_stills_after_the_video() {
        assert_eq!(panel_read("fangwai", 6), (Some(-395), Some(0), Some(26_228)));
    }

    /// Skyway Stadium ranked, 2026-12-03 20:03: out in the second round, more
    /// teams in the table and the panel lower on the screen for it.
    #[test]
    fn a_rank_panel_lower_on_the_screen_is_read() {
        assert_eq!(panel_read("skyway", 7), (Some(396), Some(121), Some(27_214)));
    }

    /// The base, bonus and new RS from `n` stills after the video's end.
    fn panel_read(name: &str, n: i64) -> (Option<i32>, Option<i32>, Option<i32>) {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/results");
        let mut s = Session::new(0, "HotGerere");
        s.mode = Some("Ranked".into());
        s.tournament = true;
        s.map = Some("Fangwai City".into());
        s.ended_ms = Some(600_000);
        s.matches.push(crate::session::Match { index: 1, label: "Match 1".into(), started_ms: 0, ended_ms: Some(600_000), end_kind: None, end_text: None, events: vec![], scoreboards: vec![], stats: Default::default(), kills: vec![], roster_reads: vec![], chat: vec![], own_wipes: vec![], popup_heads: vec![], lobby: Default::default(), map: None, board_fills: vec![], objectives: vec![], through_by: None, cash: Default::default(), plates: vec![], opening_clock: None, health: Default::default(), awards: vec![], steals: vec![] });
        s.chunks = vec![crate::session::ChunkRef::new("gone.mp4", 0, 610_000)];
        let stills: Vec<(i64, PathBuf)> = (1..=n).map(|i| (615_000 + i * 1_013, dir.join(format!("panel_{name}_{i}.jpg")))).collect();
        let sigs = read_results(&s, &|f: &str| dir.join(f), &stills, &Unread::default(), &|| false).unwrap();
        apply_results(&mut s, &sigs);
        let r = s.ranked.as_ref().expect("a panel");
        (r.base_read, r.perf_read, r.rs_after_read)
    }
}

#[cfg(test)]
mod real {
    /// Read a real game's results screens from its footage (FT_SESSION =
    /// its json, FT_CHUNKS = the chunks folder) and print what was found.
    #[test]
    #[ignore]
    fn real_results_from_footage() {
        let p = std::env::var("FT_SESSION").expect("FT_SESSION");
        let dir = std::path::PathBuf::from(std::env::var("FT_CHUNKS").expect("FT_CHUNKS"));
        let s: crate::session::Session = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
        let sigs = super::read_results(&s, &|f: &str| dir.join(f), &[], &Default::default(), &|| false).unwrap();
        for sig in &sigs {
            println!("{sig:?}");
        }
    }
}
