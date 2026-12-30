//! The show the game makes of a team, for the moving banner of the Highlights
//! page: before a round your team on stage, its run through the tunnel and the
//! logo that flashes white; after a round you passed, QUALIFIED up to the logo on
//! the red doors; after a game you won, the winners' celebration.
//! Only when each was is kept in the report: the page plays it from the game's
//! own video. Looked for once a game, after it was read and never while one is
//! played, and in games made smaller too.
//!
//! Every team is shown on stage, yours last and in your light blue. The game is
//! black for a moment at each cut, so the cuts are exact, and all of the
//! sequence has to be there: something else in blue isn't your team, and with
//! the scoreboard over any of it there is nothing to show.

use std::ops::ControlFlow::{self, Break, Continue};
use std::path::PathBuf;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::align::{Decoder, FrameView, KEYFRAME_MS};
use crate::session::{ChunkRef, Session};
use crate::store::Store;
use crate::types::EndKind;

/// Bump when more of them can be found: every game is looked at again.
pub const STAGE_VERSION: u32 = 3;

/// Your team before a round, all in one go (absolute ms).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Intro {
    /// Your team comes on.
    pub from_ms: i64,
    /// The run through the tunnel starts.
    pub tunnel_ms: i64,
    /// The logo at its whitest.
    pub flash_ms: i64,
}

/// QUALIFIED after a round you passed (absolute ms).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Qualified {
    /// The word comes on, as large as the picture.
    pub from_ms: i64,
    /// The red doors start to close.
    pub red_ms: i64,
    /// The logo is lit on them, and stands still for a last moment.
    pub to_ms: i64,
    /// The scoreboard was over what the montage shows of it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub board: bool,
}

/// What a game's video has of it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Stage {
    pub version: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub intros: Vec<Intro>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub qualified: Vec<Qualified>,
    /// The celebration, between the two pink wipes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub winners: Option<(i64, i64)>,
}

/// A round's start as read can be the map's card, a minute before.
const ROUND_BEFORE_MS: i64 = 20_000;
const ROUND_AFTER_MS: i64 = 95_000;
/// The celebration comes about when the game's end was read.
const END_AROUND_MS: i64 = 20_000;
/// The end of a round you passed is read up to 10 s after its red doors, 3 s mostly.
const PASSED_BEFORE_MS: i64 = 18_000;
const PASSED_AFTER_MS: i64 = 3_000;
/// Footage between two frames that isn't there: what is around it is no sequence.
const HOLE_MS: i64 = 500;

type Clock = std::ops::RangeInclusive<i64>;
/// How long each part takes: 2.9 s, 2.15 s and 1.3 s in every game measured.
const TEAM_MS: Clock = 2_500..=3_300;
const TUNNEL_MS: Clock = 1_800..=2_500;
const LOGO_MS: Clock = 900..=1_700;
/// The celebration takes 7.3 s.
const WINNERS_MS: Clock = 6_300..=8_300;
/// So much of it has to be free of the scoreboard to be shown.
const WINNERS_LEAST_MS: i64 = 4_000;
/// From QUALIFIED coming on until the doors are shut: 4.27 to 4.43 s in 22 of
/// them. They are all red for 0.53 to 0.6 s, the logo in them lit after 0.35 s.
const WORD_MS: Clock = 4_150..=4_550;
const RED_MS: Clock = 450..=750;
/// They close in 0.17 to 0.23 s.
const CLOSE_MS: i64 = 270;
/// What the montage shows of it (ui/film.js): so much from when it comes on, and
/// again from so long before the doors.
const SLAM_MS: i64 = 1_200;
const BEFORE_RED_MS: i64 = 100;
/// The large white word is taken for the scoreboard's white row, for a few frames.
const BOARD_MS: i64 = 250;
/// How much more of the middle is white in the frame the word comes on: 0.21 or more.
const WORD_WHITE: f32 = 0.17;

/// Shut doors before the celebration (`SHUT` in ui/moments.js).
const SHUT_MS: i64 = 1_350;
/// So much more on either side: the page takes a piece as there only with its ends.
const SPARE_MS: i64 = 500;

/// What of the game's own show goes around its saved highlights, from when to when: your
/// team's intro before each, and the celebration of a game you won, with what is heard of
/// them under the play. It stays with them when the rest of the video goes: "I want to save
/// the intro and outro" (the owner, 2026-12-30).
pub fn around_saved(s: &Session) -> Vec<(i64, i64)> {
    let Some(st) = &s.stage else { return vec![] };
    let mut out = Vec::new();
    for k in s.marks.iter().filter(|k| k.saved) {
        // As `intro` in ui/moments.js: that of its round, or another one.
        if let Some(i) = st.intros.iter().rfind(|i| i.flash_ms <= k.start_ms).or(st.intros.first()) {
            out.push((i.from_ms - SPARE_MS, i.flash_ms + crate::clipshow::TAIL_MS + SPARE_MS));
        }
        if let Some((from, to)) = st.winners {
            out.push((from - SHUT_MS - crate::clipshow::LEAD_MS - SPARE_MS, to + SPARE_MS));
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// Whether this piece stays for a game's saved highlights when the rest of its video goes.
pub fn stays(s: &Session, c: &crate::session::ChunkRef) -> bool {
    s.marks.iter().any(|k| k.needs(c.start_ms, c.end_ms)) || around_saved(s).iter().any(|&(a, b)| c.start_ms < b && c.end_ms > a)
}

/// Whether a finished, read game is still to be looked at.
pub fn wanted(s: &Session) -> bool {
    s.ended_ms.is_some() && !s.footage_deleted && !s.chunks.is_empty() && !crate::postmatch::pending(s) && s.stage.as_ref().is_none_or(|x| x.version < STAGE_VERSION)
}

/// Looks at a game and keeps what there is in its report. False: nothing was
/// to be done, or no video could be read. An error when `stop` says so.
pub fn run(store: &Store, id: &str, stop: &dyn Fn() -> bool) -> Result<bool> {
    if !store.session_path(id).exists() {
        return Ok(false);
    }
    let s = store.load_session(id)?;
    if !wanted(&s) {
        return Ok(false);
    }
    let t = std::time::Instant::now();
    let Some(stage) = look(&s, &|f| store.chunk_path(f), stop)? else { return Ok(false) };
    log::info!("on stage {id}: {} of {} rounds, qualified: {}, winners: {}, in {:.1} s", stage.intros.len(), s.matches.len(), stage.qualified.len(), stage.winners.is_some(), t.elapsed().as_secs_f32());
    store.edit(id, |s| Ok(s.stage = Some(stage)))?;
    Ok(true)
}

/// What the video of a game has. None: none of it could be read.
pub fn look(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf, stop: &dyn Fn() -> bool) -> Result<Option<Stage>> {
    let film = Film::of(s, chunk_path, stop);
    let mut stage = Stage { version: STAGE_VERSION, ..Default::default() };
    for m in &s.matches {
        let to = (m.started_ms + ROUND_AFTER_MS).min(m.ended_ms.unwrap_or(i64::MAX));
        if let Some(x) = film.find(m.started_ms - ROUND_BEFORE_MS, to, |f| Seen::of(f).own, |t| film.intro(t))? {
            stage.intros.push(x);
        }
        if let (Some(EndKind::Advance), Some(end)) = (&m.end_kind, m.ended_ms) {
            stage.qualified.extend(film.qualified(end)?);
        }
    }
    if let (Some(EndKind::Victory), Some(end)) = (&s.result, s.matches.last().and_then(|m| m.ended_ms).or(s.ended_ms)) {
        stage.winners = film.winners(end)?;
    }
    Ok(film.read.get().then_some(stage))
}

/// A game's video files, in order.
pub(crate) struct Film<'a> {
    decoder: Decoder,
    chunks: Vec<(ChunkRef, PathBuf)>,
    stop: &'a dyn Fn() -> bool,
    /// Some of it could be read.
    read: std::cell::Cell<bool>,
    /// A file that is there couldn't be opened for its `frames`.
    pub(crate) shut: std::cell::Cell<bool>,
}

impl<'a> Film<'a> {
    pub(crate) fn of(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf, stop: &'a dyn Fn() -> bool) -> Self {
        let mut chunks: Vec<_> = s.chunks.iter().map(|c| (c.clone(), chunk_path(&c.file))).filter(|c| c.1.exists()).collect();
        chunks.sort_by_key(|c| c.0.start_ms);
        Film { decoder: Decoder::of(s), chunks, stop, read: Default::default(), shut: Default::default() }
    }

    /// Of the whole pictures of a stretch (one every two seconds, and nothing
    /// between them has to be decoded) those that show `it`, until `whole` finds
    /// all of it around one.
    fn find<T>(&self, from: i64, to: i64, it: impl Fn(&FrameView) -> bool, whole: impl Fn(i64) -> Result<Option<T>>) -> Result<Option<T>> {
        for (c, path) in self.chunks.iter().filter(|c| c.0.end_ms > from && c.0.start_ms < to) {
            let r = match self.decoder.open_single(path) {
                Ok(r) => r,
                Err(e) => {
                    log::warn!("on stage: {}: {e:#}", c.file);
                    continue;
                }
            };
            let mut at = (from - c.start_ms).max(0);
            while at < to.min(c.end_ms) - c.start_ms {
                if (self.stop)() {
                    bail!("stopped: a game started");
                }
                // Past where the file breaks off there is nothing more.
                let Ok(Some((ms, seen))) = r.seek(at).and_then(|_| r.next_with(&it)) else { break };
                self.read.set(true);
                if seen == Some(true) && c.start_ms + ms >= from {
                    if let Some(x) = whole(c.start_ms + ms)? {
                        return Ok(Some(x));
                    }
                }
                at += KEYFRAME_MS;
            }
        }
        Ok(None)
    }

    /// Every frame of a stretch, over the border of two files too, until `f` has
    /// enough.
    pub(crate) fn frames(&self, from: i64, to: i64, mut f: impl FnMut(i64, &FrameView) -> ControlFlow<()>) -> Result<()> {
        for (c, path) in self.chunks.iter().filter(|c| c.0.end_ms > from && c.0.start_ms < to) {
            let Ok(r) = self.decoder.open(path).and_then(|r| r.seek(from - c.start_ms).map(|_| r)) else {
                self.shut.set(true);
                continue;
            };
            loop {
                if (self.stop)() {
                    bail!("stopped: a game started");
                }
                let look = |v: &FrameView| {
                    let ms = c.start_ms + v.ms;
                    if ms > to { Break(()) } else if ms >= from { f(ms, v) } else { Continue(()) }
                };
                match r.next_with(look) {
                    Ok(Some((_, Some(Break(()))))) => return Ok(()),
                    Ok(Some(_)) => {}
                    _ => break,
                }
            }
        }
        Ok(())
    }

    /// The whole of an intro whose team is on stage at `t`.
    fn intro(&self, t: i64) -> Result<Option<Intro>> {
        let (mut seen, mut cuts) = (Vec::<(i64, Seen)>::new(), 0);
        let long = [TEAM_MS, TUNNEL_MS, LOGO_MS].map(|c| *c.end()).iter().sum::<i64>() + 1_000;
        self.frames(t - TEAM_MS.end() - 200, t + long, |ms, f| {
            let s = Seen::of(f);
            cuts += (ms > t && s.black && !seen.last().is_some_and(|l| l.1.black)) as u32;
            seen.push((ms, s));
            // The scoreboard comes up, or black after the logo: that was it.
            if (ms >= t && s.board) || cuts == 3 { Break(()) } else { Continue(()) }
        })?;
        Ok(intro_in(&seen, t))
    }

    /// QUALIFIED of a round whose end was read at `end`.
    fn qualified(&self, end: i64) -> Result<Option<Qualified>> {
        let (mut seen, mut found) = (Vec::new(), None);
        self.frames(end - PASSED_BEFORE_MS, end + PASSED_AFTER_MS, |ms, f| {
            self.read.set(true);
            seen.push((ms, Wipe::of(f), white(f.w, f.h, &|x, y| f.rgb(x, y))));
            found = qualified_in(&seen);
            if found.is_some() { Break(()) } else { Continue(()) }
        })?;
        Ok(found)
    }

    fn winners(&self, end: i64) -> Result<Option<(i64, i64)>> {
        let mut seen = Vec::new();
        self.frames(end - END_AROUND_MS, end + END_AROUND_MS, |ms, f| {
            seen.push((ms, Wipe::of(f), says_winners(f.w, f.h, &|x, y| f.rgb(x, y))));
            Continue(())
        })?;
        Ok(winners_in(&seen))
    }
}

/// Points across a frame, enough to tell its colours.
const COLS: usize = 48;
const ROWS: usize = 27;

/// Left, top, width and height of a part of a frame.
type Part = (usize, usize, usize, usize);

/// The parts of a frame to look at: all of it, and on a screen that isn't 16:9
/// its middle as well. What stands at the edges at 16:9 (the stage's fires, the
/// pink of the wipe) is further in there if the picture only goes on to the
/// sides, or if the game shows it with bars.
fn parts_of(w: usize, h: usize) -> impl Iterator<Item = Part> {
    let (mw, mh) = (w.min(h * 16 / 9), h.min(w * 9 / 16));
    [Some((0, 0, w, h)), (mw * 51 < w * 50 || mh * 51 < h * 50).then_some(((w - mw) / 2, (h - mh) / 2, mw, mh))].into_iter().flatten()
}

/// A frame's pixels: r, g, b as a video has them (black is 16).
type Rgb<'a> = &'a dyn Fn(usize, usize) -> Option<(f32, f32, f32)>;

/// The colours at those points of a part of a frame, by row: r, g, b.
fn points(rgb: Rgb, (left, top, w, h): Part) -> Vec<[f32; 3]> {
    let at = |i: usize, n: usize, len: usize| (2 * i + 1) * len / (2 * n);
    let point = |k: usize| rgb(left + at(k % COLS, COLS, w), top + at(k / COLS, ROWS, h)).unwrap_or_default();
    (0..COLS * ROWS).map(point).map(|(r, g, b)| [r, g, b].map(|c| (c - 16.0).max(0.0))).collect()
}

/// The share of the points in `place` (x, y; of the frame) that are `like`.
fn share(p: &[[f32; 3]], place: impl Fn(f32, f32) -> bool, like: impl Fn(&[f32; 3]) -> bool) -> f32 {
    let at = |i: usize, n: usize| (i as f32 + 0.5) / n as f32;
    let here = |k: &usize| place(at(k % COLS, COLS), at(k / COLS, ROWS));
    let all: Vec<_> = (0..p.len()).filter(here).collect();
    all.iter().filter(|&&k| like(&p[k])).count() as f32 / all.len().max(1) as f32
}

/// Hue (degrees), saturation (0 to 1) and brightness (to 255).
fn hsv([r, g, b]: [f32; 3]) -> (f32, f32, f32) {
    let (most, least) = (r.max(g).max(b), r.min(g).min(b));
    let d = most - least;
    if d <= 0.0 {
        return (0.0, 0.0, most);
    }
    let h = if most == r { (g - b) / d + 6.0 } else if most == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
    (h * 60.0 % 360.0, d / most, most)
}

/// A colour of this hue, at least this strong and bright.
fn hue(h: std::ops::RangeInclusive<f32>, strong: f32, bright: f32) -> impl Fn(&[f32; 3]) -> bool {
    move |p| {
        let x = hsv(*p);
        h.contains(&x.0) && x.1 > strong && x.2 > bright
    }
}

const ANY: std::ops::RangeInclusive<f32> = 0.0..=360.0;
/// How large a share of the coloured points has these hues, and how much of the
/// frame is coloured.
fn of_colour(p: &[[f32; 3]], h: std::ops::RangeInclusive<f32>, strong: f32, bright: f32) -> (f32, f32) {
    let all = share(p, |_, _| true, hue(ANY, strong, bright));
    (share(p, |_, _| true, hue(h, strong, bright)) / all.max(f32::EPSILON), all)
}

/// What a frame shows of an intro.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Seen {
    black: bool,
    /// The stage in your light blue, fires left and right.
    own: bool,
    /// The blue of the tunnel, and of the logo at its end.
    tunnel: bool,
    /// The TAB scoreboard is over it.
    board: bool,
    light: f32,
}

impl Seen {
    fn of(f: &FrameView) -> Self {
        Self { board: crate::align::shows_board(&f.layout, f.w, f.h, |x, y| f.rgb(x, y)), ..Self::on(f.w, f.h, &|x, y| f.rgb(x, y)) }
    }

    fn on(w: usize, h: usize, rgb: Rgb) -> Self {
        let all = parts_of(w, h).map(|x| Self::by(&points(rgb, x))).reduce(|a, b| Self { black: a.black || b.black, own: a.own || b.own, tunnel: a.tunnel || b.tunnel, ..a });
        all.unwrap_or_default()
    }

    fn by(p: &[[f32; 3]]) -> Self {
        let light = p.iter().map(|c| hsv(*c).2).sum::<f32>() / p.len() as f32;
        // Five in a team stand in front of some of it.
        let fires = share(p, |x, y| !(0.13..0.87).contains(&x) && (0.25..0.8).contains(&y), hue(180.0..=207.0, 0.35, 90.0));
        let (stage, tunnel) = (of_colour(p, 183.0..=212.0, 0.35, 40.0), of_colour(p, 195.0..=232.0, 0.2, 25.0));
        Self {
            black: light < 4.0,
            own: stage.0 > 0.65 && stage.1 > 0.3 && fires > 0.25,
            tunnel: tunnel.0 > 0.65 && tunnel.1 > 0.2,
            board: false,
            light,
        }
    }
}

/// The stretches between the black ones: (from, to), `to` the first black frame
/// or the last frame there is.
fn parts(seen: &[(i64, Seen)]) -> Vec<(i64, i64)> {
    let mut out: Vec<(i64, i64)> = Vec::new();
    let mut open = false;
    for &(ms, s) in seen {
        if open {
            out.last_mut().unwrap().1 = ms;
        } else if !s.black {
            out.push((ms, ms));
        }
        open = !s.black;
    }
    out
}

/// The intro whose team is on stage at `t`: your team, black, the tunnel, black,
/// the tunnel up to the logo, each as long as the game shows it. After it comes
/// black, or the scoreboard of somebody who can't wait: up to there nothing was
/// over it.
fn intro_in(seen: &[(i64, Seen)], t: i64) -> Option<Intro> {
    let parts = parts(seen);
    let k = parts.iter().position(|p| (p.0..p.1).contains(&t))?;
    let [team, tunnel, logo] = *parts.get(k..k + 3)? else { return None };
    let long = |p: (i64, i64), c: Clock| c.contains(&(p.1 - p.0));
    let within = |a: i64, b: i64| seen.iter().filter(move |x| (a..b).contains(&x.0));
    // Not every frame: it fades in and out, and a flash of somebody's gun is in between.
    let mostly = |p: (i64, i64), is: fn(&Seen) -> bool| within(p.0, p.1).filter(|x| is(&x.1)).count() * 5 >= within(p.0, p.1).count() * 3;
    let last = seen.last()?.1;
    let whole = !within(team.0, logo.1).any(|x| x.1.board) && within(team.0, logo.1 + 1).zip(within(team.0, logo.1 + 1).skip(1)).all(|(a, b)| b.0 - a.0 < HOLE_MS);
    if !((last.black || last.board) && whole && long(team, TEAM_MS) && long(tunnel, TUNNEL_MS) && long(logo, LOGO_MS) && mostly(team, |s| s.own) && mostly(tunnel, |s| s.tunnel)) {
        return None;
    }
    // The scoreboard takes a moment to come up.
    let to = logo.1 - if last.board { 70 } else { 0 };
    let flash = within(to - 500, to).max_by(|a, b| a.1.light.total_cmp(&b.1.light))?;
    Some(Intro { from_ms: team.0, tunnel_ms: tunnel.0, flash_ms: flash.0 })
}

/// The large WINNERS in your light blue across the picture.
fn says_winners(w: usize, h: usize, rgb: Rgb) -> bool {
    parts_of(w, h).any(|x| share(&points(rgb, x), |_, y| (0.2..0.5).contains(&y), hue(170.0..=200.0, 0.2, 150.0)) > 0.3)
}

/// What a frame shows of the pink wipe with the logo.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Wipe {
    /// All around the edge.
    full: bool,
    /// Somewhere at the edge.
    some: bool,
    board: bool,
}

impl Wipe {
    fn of(f: &FrameView) -> Self {
        Self { board: crate::align::shows_board(&f.layout, f.w, f.h, |x, y| f.rgb(x, y)), ..Self::on(f.w, f.h, &|x, y| f.rgb(x, y)) }
    }

    fn on(w: usize, h: usize, rgb: Rgb) -> Self {
        let all = parts_of(w, h).map(|x| Self::by(&points(rgb, x))).reduce(|a, b| Self { full: a.full || b.full, some: a.some || b.some, board: false });
        all.unwrap_or_default()
    }

    fn by(p: &[[f32; 3]]) -> Self {
        let edge = |x: f32, y: f32| !(0.03..0.97).contains(&x) || !(0.05..0.95).contains(&y);
        let pink = share(p, edge, hue(332.0..=352.0, 0.8, 130.0));
        Self { full: pink > 0.95, some: pink > 0.0, board: false }
    }
}

/// The celebration: from where the wipe before it has left the picture to where the one
/// after it comes in, with the large WINNERS on any frame between. All are looked at: it
/// can be there only for a moment, with the chat open over the rest (Fortune Stadium
/// 2026-12-23, 22:41). With the scoreboard over it, it is over there.
fn winners_in(seen: &[(i64, Wipe, bool)]) -> Option<(i64, i64)> {
    seen.chunk_by(|a, b| a.1.full == b.1.full).filter(|c| !c[0].1.full).find_map(|c| {
        // Something at the edge can be pink by itself: only what touches the wipes goes.
        let from = c.iter().position(|x| !x.1.some)?;
        let last = c.iter().rposition(|x| !x.1.some)?;
        let k = seen.iter().position(|x| x.0 == c[0].0)?;
        let between = k > 0 && k + c.len() < seen.len();
        let part = &c[from..=last];
        let whole = part.windows(2).all(|w| w[1].0 - w[0].0 < HOLE_MS) && WINNERS_MS.contains(&(c[last].0 - c[from].0));
        let to = part.iter().position(|x| x.1.board).map_or(c[last].0, |k| part[k.saturating_sub(1)].0);
        (between && whole && part.iter().any(|x| x.2) && to - c[from].0 >= WINNERS_LEAST_MS).then_some((c[from].0, to))
    })
}

/// How much of the middle of a picture is white, as the large QUALIFIED is.
fn white(w: usize, h: usize, rgb: Rgb) -> f32 {
    share(&points(rgb, (0, 0, w, h)), |_, y| (0.25..0.7).contains(&y), |p| p.iter().all(|c| *c > 180.0))
}

/// QUALIFIED, when the red doors after it have just gone: from the frame before the
/// word is there, so nothing of its coming is missing, to where the logo in them
/// starts to grow. With the scoreboard over its start it starts when it always does.
fn qualified_in(seen: &[(i64, Wipe, f32)]) -> Option<Qualified> {
    let last = seen.len().checked_sub(2)?;
    if seen[last + 1].1.full || !seen[last].1.full {
        return None;
    }
    let shut = seen[..last].iter().rposition(|x| !x.1.full)? + 1;
    let red = seen[shut].0;
    let on = (1..shut).filter(|k| WORD_MS.contains(&(red - seen[*k].0))).find(|k| seen[*k].2 - seen[k - 1].2 > WORD_WHITE);
    let from = on.map(|k| k - 1).or_else(|| (0..shut).find(|k| WORD_MS.contains(&(red - seen[*k].0 + 100)) && seen[*k].1.board))?;
    // Something at the edge can be red by itself.
    let close = (from..shut).rev().take_while(|k| seen[*k].1.some && red - seen[*k].0 <= CLOSE_MS).last().unwrap_or(shut);
    let (on, close) = (seen[from].0, seen[close].0);
    let shown = |ms: i64| ms < on + SLAM_MS || ms >= close - BEFORE_RED_MS;
    let board = seen[from..=last].chunk_by(|a, b| a.1.board == b.1.board).any(|c| c[0].1.board && c[c.len() - 1].0 - c[0].0 >= BOARD_MS && c.iter().any(|x| shown(x.0)));
    // Two frames before it's all over: it may grow already in the last one.
    let whole = seen[from..=last].windows(2).all(|w| w[1].0 - w[0].0 < HOLE_MS);
    (whole && RED_MS.contains(&(seen[last].0 - red))).then(|| Qualified { from_ms: on, red_ms: close, to_ms: seen[last - 1].0, board })
}

/// What a single picture shows of it, for `hud-replay screens`.
pub fn on_picture(w: usize, h: usize, rgb: Rgb) -> Vec<&'static str> {
    let (s, p) = (Seen::on(w, h, rgb), Wipe::on(w, h, rgb));
    [(s.black, "black"), (s.own, "your team on stage"), (s.tunnel, "the blue of the tunnel"), (says_winners(w, h, rgb), "the large WINNERS"), (p.full, "the pink wipe")].into_iter().filter_map(|(is, what)| is.then_some(what)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME_MS: i64 = 33;

    fn picture(colour: impl Fn(f32, f32) -> [f32; 3]) -> Vec<[f32; 3]> {
        (0..COLS * ROWS).map(|k| colour((k % COLS) as f32 / COLS as f32, (k / COLS) as f32 / ROWS as f32)).collect()
    }
    /// A team on stage: fires left and right, the room in the same colour.
    fn stage(fire: [f32; 3], room: [f32; 3]) -> Vec<[f32; 3]> {
        picture(|x, _| if (0.14..0.86).contains(&x) { room } else { fire })
    }
    fn own() -> Vec<[f32; 3]> {
        stage([75.0, 170.0, 198.0], [10.0, 70.0, 100.0])
    }
    fn tunnel() -> Vec<[f32; 3]> {
        picture(|x, _| if x < 0.4 { [18.0, 91.0, 167.0] } else { [0.0, 0.0, 3.0] })
    }

    #[test]
    fn only_your_light_blue_stage_is_your_team() {
        assert!(Seen::by(&own()).own);
        for (name, other) in [
            ("purple", stage([115.0, 114.0, 187.0], [20.0, 22.0, 93.0])),
            ("pink", stage([201.0, 114.0, 187.0], [65.0, 6.0, 54.0])),
            ("orange", stage([129.0, 89.0, 13.0], [33.0, 10.0, 1.0])),
            ("tunnel", tunnel()),
            ("a game under a blue sky", picture(|_, y| if y < 0.5 { [90.0, 160.0, 200.0] } else { [120.0, 90.0, 60.0] })),
        ] {
            assert!(!Seen::by(&other).own, "{name}");
        }
        assert!(Seen::by(&tunnel()).tunnel && !Seen::by(&tunnel()).black);
        assert!(Seen::by(&picture(|_, _| [1.0; 3])).black);
    }

    /// On a wider screen the picture goes on to the sides (or has bars there, or
    /// is cut off at the top and bottom): the fires aren't at its edges then.
    #[test]
    fn your_team_is_found_on_a_screen_of_any_shape() {
        let (fire, room) = ((75.0, 170.0, 198.0), (10.0, 70.0, 100.0));
        for (w, h) in [(1920, 1080), (1728, 1080), (2580, 1080), (3840, 1080)] {
            let middle = (h as f32 * 16.0 / 9.0).min(w as f32);
            let at = |x: usize, wide: f32| (x as f32 - (w as f32 - wide) / 2.0) / wide;
            for (name, wide, beside) in [("goes on", middle, (12.0, 30.0, 44.0)), ("bars", middle, (16.0, 16.0, 16.0)), ("cut off", w as f32, room)] {
                let rgb = move |x: usize, _: usize| Some(match at(x, wide) { x if !(0.0..1.0).contains(&x) => beside, x if (0.13..0.87).contains(&x) => room, _ => fire });
                assert!(on_picture(w, h, &rgb).contains(&"your team on stage"), "{name}, {w} x {h}");
            }
            // The pink wipe all over the game's own 16:9, bars beside or above it.
            let (mw, mh) = (w.min(h * 16 / 9), h.min(w * 9 / 16));
            let pink = move |x: usize, y: usize| Some(if x.abs_diff(w / 2) <= mw / 2 && y.abs_diff(h / 2) <= mh / 2 { (210.0, 30.0, 85.0) } else { (16.0, 16.0, 16.0) });
            assert!(on_picture(w, h, &pink).contains(&"the pink wipe"), "{w} x {h}");
            assert!(on_picture(w, h, &|_, _| Some(room)).iter().all(|x| *x != "your team on stage"), "no fires, {w} x {h}");
        }
    }

    /// Pictures for so many ms each, one after the other.
    fn film<T: Copy>(parts: &[(i64, T)]) -> Vec<(i64, T)> {
        let mut out = Vec::new();
        for &(ms, what) in parts {
            let from = out.len() as i64;
            out.extend((from..from + ms / FRAME_MS).map(|n| (n * FRAME_MS, what)));
        }
        out
    }

    #[test]
    fn an_intro_is_your_team_the_tunnel_and_the_logo_between_black() {
        let (black, team, run) = (Seen { black: true, ..Default::default() }, Seen::by(&own()), Seen::by(&tunnel()));
        let logo = Seen { light: 160.0, ..run };
        let board = Seen { board: true, ..Default::default() };
        let whole = [(990, black), (2_900, team), (99, black), (2_150, run), (132, black), (1_200, run), (99, logo), (400, black)];
        let with = |k: usize, x: (i64, Seen)| {
            let mut p = whole;
            p[k] = x;
            film(&p)
        };
        let seen = film(&whole);
        let is = intro_in(&seen, 2_000).unwrap();
        assert_eq!((is.from_ms, seen[(is.tunnel_ms / FRAME_MS) as usize].1, is.flash_ms > is.tunnel_ms + 3_000), (990, run, true));
        assert_eq!(seen[(is.flash_ms / FRAME_MS) as usize].1, logo);
        assert_eq!(intro_in(&seen, 500), None, "nobody is on stage there");
        let early = film(&[whole[0], whole[1], whole[2], whole[3], whole[4], whole[5], (99, board)]);
        let early = &early[..early.iter().position(|x| x.1.board).unwrap() + 1];
        let cut = intro_in(early, 2_000).unwrap();
        assert!(cut.from_ms == is.from_ms && cut.flash_ms < early.last().unwrap().0 - 60, "the scoreboard came up at the flash");
        for (what, film) in [
            ("another team after yours", with(3, (2_900, Seen::default()))),
            ("the scoreboard over the tunnel", with(3, (2_150, board))),
            ("too short", with(1, (1_500, team))),
            ("no black before the game", with(7, (400, Seen::default()))),
        ] {
            assert_eq!(intro_in(&film, 2_000), None, "{what}");
        }
        // The file ended in the middle of it and the next one began later.
        let mut torn = seen.clone();
        torn.iter_mut().filter(|x| x.0 > 3_000).for_each(|x| x.0 += 600);
        assert_eq!(intro_in(&torn, 2_000), None);
    }

    #[test]
    fn the_celebration_is_between_two_wipes() {
        let pink = |part: f32| Wipe::by(&picture(|x, _| if x < part { [189.0, 0.0, 47.0] } else { [40.0, 60.0, 90.0] }));
        assert!(pink(1.0).full && pink(0.1).some && !pink(0.1).full && !pink(0.0).some);
        let whole = [(660, pink(0.0)), (660, pink(1.0)), (99, pink(0.1)), (7_260, pink(0.0)), (66, pink(0.1)), (660, pink(1.0))];
        // The word is there for a moment only, near the end.
        let seen: Vec<_> = film(&whole).into_iter().map(|(ms, w)| (ms, w, (7_500..7_700).contains(&ms))).collect();
        let (from, to) = winners_in(&seen).unwrap();
        assert!(seen.iter().all(|x| x.1 == pink(0.0) || !(from..=to).contains(&x.0)) && to - from > 7_100);
        assert_eq!(winners_in(&seen[..200]), None, "the recording stopped before it was over");
        let mut covered = seen.clone();
        covered[120].1.board = true;
        assert_eq!(winners_in(&covered), None, "too little of it");
        let mut later = seen.clone();
        later[180].1.board = true;
        assert_eq!(winners_in(&later), Some((from, seen[179].0)));
        // Others celebrate: no WINNERS for you.
        assert_eq!(winners_in(&seen.iter().map(|x| (x.0, x.1, false)).collect::<Vec<_>>()), None);
    }

    #[test]
    fn qualified_is_from_the_word_to_the_lit_logo_on_the_red_doors() {
        let (none, red, board) = (Wipe::default(), Wipe { full: true, some: true, board: false }, Wipe { board: true, ..Default::default() });
        let whole = [(9_900, (none, 0.03)), (165, (none, 0.6)), (3_960, (none, 0.03)), (165, (Wipe { some: true, ..none }, 0.03)), (561, (red, 0.0)), (33, (Wipe { some: true, ..none }, 0.3))];
        let of = |p: &[(i64, (Wipe, f32))]| film(p).into_iter().map(|(ms, x)| (ms, x.0, x.1)).collect::<Vec<_>>();
        let with = |k: usize, x: (i64, (Wipe, f32))| {
            let mut p = whole;
            p[k] = x;
            of(&p)
        };
        let seen = of(&whole);
        let is = qualified_in(&seen).unwrap();
        let (word, shut) = (seen.iter().find(|x| x.2 > 0.5).unwrap().0, seen.iter().find(|x| x.1.full).unwrap().0);
        assert_eq!((is.from_ms, is.red_ms, is.board), (word - FRAME_MS, shut - 165, false));
        assert!((400..=530).contains(&(is.to_ms - shut)) && seen.iter().any(|x| x.0 > is.to_ms && x.1.full), "before the logo grows");
        assert!((1..seen.len()).all(|n| qualified_in(&seen[..n]).is_none()), "only when it is over");
        for (what, seen) in [
            ("no word before the doors", with(1, (165, (none, 0.03)))),
            ("the word at another time", with(2, (2_000, (none, 0.03)))),
            ("red for longer than the doors are", with(4, (2_000, (red, 0.0)))),
        ] {
            assert_eq!(qualified_in(&seen), None, "{what}");
        }
        // The scoreboard over the middle of it, which isn't shown, or over its start.
        let mut middle = seen.clone();
        middle.iter_mut().filter(|x| (is.from_ms + 1_300..is.red_ms - 200).contains(&x.0)).for_each(|x| x.1.board = true);
        assert_eq!(qualified_in(&middle), Some(is));
        middle.iter_mut().filter(|x| (is.from_ms + 1_100..is.red_ms).contains(&x.0)).for_each(|x| x.1.board = true);
        assert_eq!(qualified_in(&middle), Some(Qualified { board: true, ..is }));
        let mut word = seen.clone();
        word.iter_mut().filter(|x| x.2 > 0.5).for_each(|x| x.1.board = true);
        assert_eq!(qualified_in(&word), Some(is), "the word itself");
        // Red all along at the edge of the game: they start to close when they always do.
        let mut edge = seen.clone();
        edge.iter_mut().for_each(|x| x.1.some = true);
        assert!((is.red_ms - qualified_in(&edge).unwrap().red_ms).abs() <= 110);
        let mut hidden = seen.clone();
        hidden.iter_mut().filter(|x| (is.from_ms - 500..is.from_ms + 800).contains(&x.0)).for_each(|x| (x.1, x.2) = (board, 0.03));
        let hidden = qualified_in(&hidden).unwrap();
        assert!(hidden.board && (hidden.from_ms - is.from_ms).abs() < 200);
        let mut torn = seen.clone();
        torn.iter_mut().filter(|x| x.0 > 12_000).for_each(|x| x.0 += 600);
        assert_eq!(qualified_in(&torn), None);
    }

    #[test]
    fn a_game_is_looked_at_once_after_it_was_read() {
        let mut s = Session::new(1_000_000, "Me");
        assert!(!wanted(&s), "still on");
        s.ended_ms = Some(2_000_000);
        s.chunks.push(ChunkRef::new("a.mp4", 1_000_000, 2_000_000));
        s.art = 0;
        assert!(!wanted(&s), "not read yet");
        (s.art, s.results, s.mode) = (crate::postmatch::ART_VERSION, crate::postmatch::RESULTS_VERSION, Some("Quick Cash".into()));
        assert!(wanted(&s));
        s.chunks[0].shrunk = Some(720);
        assert!(wanted(&s), "made smaller: still");
        s.stage = Some(Stage { version: STAGE_VERSION, ..Default::default() });
        assert!(!wanted(&s));
        s.stage = None;
        s.footage_deleted = true;
        assert!(!wanted(&s));
    }
}
