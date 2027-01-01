//! Where the fight of a highlight began: your first hit in it, or the gadget you went in
//! with. The report knows it only from the first elim on, so the video before that is
//! read closely once: every hit shows four strokes on the diagonals round the crosshair
//! (white, yellow for the head), and a white square shows what is in hand. With it goes what
//! the report does know: when you were hurt, your assists and revives. Kept in the report.
//!
//! Everybody's crosshair looks different, a hit's strokes never do, and they lie outside
//! of it. What is there most of the time is a crosshair or a sight: no hit is seen there.

use std::ops::ControlFlow::Continue;
use std::path::PathBuf;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::session::{EventKind, Session};
use crate::slots::{CORNER, Row};
use crate::stage::Film;
use crate::store::Store;

/// Looked at so long before the first elim, and a little after ...
const BACK_MS: i64 = 7_100;
const ON_MS: i64 = 300;
/// ... then so much more at a time, only for as long as the fight goes on further back, and
/// never further than `FAR_MS`: what is before that can't change anything.
const STEP_MS: i64 = 4_000;
const FAR_MS: i64 = MOST_MS + LEAD_MS;
/// What is in hand is looked at this often.
const HAND_MS: i64 = 100;
/// Where on the diagonals a stroke is looked for, in thousandths of the picture's height.
const STROKE: std::ops::Range<i32> = 12..60;
/// So much of that is one.
const LONG: std::ops::RangeInclusive<usize> = 8..=34;

/// Hits, and gadgets in hand, this close together are one fight. The owner's own cuts
/// (10 marked clips, 25 December) are 0.7 s from what comes of it, 2.3 s from a fixed lead-in.
const LINK_MS: i64 = 3_000;
/// Shown before the first hit, and before a gadget comes into the hand.
const LEAD_MS: i64 = 1_100;
const LEAD_HAND_MS: i64 = 300;
/// Before an assist, to see what it was for.
const LEAD_HELP_MS: i64 = 2_000;
/// Before somebody was back up, by you or you yourself.
const LEAD_UP_MS: i64 = 1_300;
/// One you got back up is where the fight began when nothing is missing for longer than this
/// from there to the first elim. Before that there is only walking.
const SAVE_LINK_MS: i64 = 5_000;
/// The same for you being got back up, so long before that elim.
const RAISED_MS: i64 = 10_000;
/// An assist on the team of the first elim is the same fight, so long before it.
const SAME_TEAM_MS: i64 = 15_000;
/// Smaller losses are the health bar's own unrest.
pub(crate) const HURT: i16 = 3;
/// The bar can be hidden for less than this in the middle of holding one.
const SAME_HOLD_MS: i64 = 1_000;
/// Held longer than this it was only carried: no more of it is shown.
const HOLD_MS: i64 = 2_500;
/// Never further back than this, and never closer: without it you don't see where you are.
/// The owner starts 3.9 s before an elim nothing leads up to (29 clips, 26 December).
const MOST_MS: i64 = 20_000;
const LEAST_MS: i64 = 3_800;
/// Bump when it is looked for in another way: all are looked at again.
pub(crate) const LOOK: u32 = 4;
/// So many highlights are looked at side by side.
const AT_ONCE: usize = 3;
/// The slot of the weapon.
const WEAPON: usize = 1;

/// Where the video shows the fight of a highlight began.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Opening {
    look: u32,
    /// Its first elim, by its time in the report.
    pub at_ms: i64,
    /// From here on it is shown. None: a version before kept it so where its video
    /// couldn't be opened just then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_ms: Option<i64>,
    /// Some of the video couldn't be opened: looked at again at the next start.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    again: bool,
}

/// The opening found for the highlight with this first elim.
pub fn of(s: &Session, at_ms: i64) -> Option<&Opening> {
    s.openings.iter().find(|o| o.look == LOOK && o.at_ms == at_ms)
}

/// You got the one who had just taken a teammate down: whether you began on them only then.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Payback {
    look: u32,
    /// Both by their lines in the feed.
    pub down_ms: i64,
    pub got_ms: i64,
    pub after: bool,
}

impl Payback {
    pub(crate) fn is_of(&self, (down, got): (i64, i64)) -> bool {
        self.look == LOOK && self.down_ms == down && self.got_ms == got
    }
    #[cfg(test)]
    pub(crate) fn new((down_ms, got_ms): (i64, i64), after: bool) -> Payback {
        Payback { look: LOOK, down_ms, got_ms, after }
    }
}

/// Whether your fight with somebody began only once your teammate was down. A hit doesn't show
/// whom it was on, so this is the careful way: none of yours at all in the time before that
/// would belong to it, and one was seen after. None seen isn't proof of none.
fn began_after(hits: &[i64], down: i64, got: i64) -> bool {
    !hits.iter().any(|&h| h > down - LINK_MS && h <= down) && hits.iter().any(|&h| h > down && h <= got + ON_MS)
}

/// One frame: where on each of the diagonals something thin and light lies (a bit for each
/// step of `STROKE`), and the slot in hand (0 is Q, 1 the weapon).
#[derive(Debug, Clone, Default)]
pub struct Seen {
    pub ms: i64,
    pub strokes: [u64; 4],
    pub hand: Option<usize>,
}

/// The light on the diagonals from the picture's middle, whatever its shape.
fn strokes(w: usize, h: usize, yuv: impl Fn(usize, usize) -> Option<(u8, u8, u8)>) -> [u64; 4] {
    let at = |x: i32, y: i32| {
        let on = |mid: usize, v: i32| (mid as f32 / 2.0 + v as f32 * h as f32 / 1_000.0).max(0.0) as usize;
        yuv(on(w, x), on(h, y)).map_or((0, 0), |(l, u, _)| (l as i32, u as i32))
    };
    [(1, 1), (1, -1), (-1, 1), (-1, -1)].map(|(sx, sy)| {
        STROKE.enumerate().fold(0, |bits, (n, d)| {
            let p = |k: i32| at(sx * (d + k), sy * (d - k));
            let (light, blue) = (-3..=3).map(p).max().unwrap_or((0, 0));
            let beside = p(-8).0.max(p(8).0);
            // White or yellow, never blue.
            bits | u64::from(light >= 140 && light - beside >= 32 && blue <= 140) << n
        })
    })
}

/// The longest stretch of `bits`, of which one step may be lost.
fn longest(bits: u64) -> usize {
    let (mut run, mut most, mut gap) = (0, 0, true);
    for n in 0..STROKE.len() {
        (run, gap) = match bits >> n & 1 {
            1 => (run + 1, false),
            _ => (if gap { 0 } else { run }, true),
        };
        most = most.max(run);
    }
    most
}

/// The frames in which the strokes of a hit are up: at least three of the four.
pub fn hits(seen: &[Seen]) -> Vec<i64> {
    // There in half of all frames: not a hit's.
    let always: [u64; 4] = std::array::from_fn(|k| (0..STROKE.len()).filter(|n| seen.iter().filter(|s| s.strokes[k] >> n & 1 == 1).count() * 2 > seen.len()).fold(0, |b, n| b | 1 << n));
    seen.iter().filter(|s| (0..4).filter(|&k| LONG.contains(&longest(s.strokes[k] & !always[k]))).count() >= 3).map(|s| s.ms).collect()
}

/// The frames before `first`, as far back as they are needed, and whether a file
/// with some of them couldn't be opened.
pub fn look(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf, first: i64, known: &Known, stop: &dyn Fn() -> bool) -> Result<(Vec<Seen>, bool)> {
    let film = Film::of(s, chunk_path, stop);
    let part = |from: i64, to: i64| {
        let (mut out, mut due, mut hand) = (Vec::new(), i64::MIN, None);
        film.frames(from, to, |ms, f| {
            if ms >= due {
                (due, hand) = (ms + HAND_MS - 15, Row::of(f, CORNER).map(|r| r.hand));
            }
            out.push(Seen { ms, strokes: strokes(f.w, f.h, |x, y| f.yuv(x, y)), hand });
            Continue(())
        })?;
        anyhow::Ok(out)
    };
    let mut from = first - BACK_MS;
    let mut seen = part(from, first + ON_MS)?;
    while !seen.is_empty() && from > first - FAR_MS && goes_on(&seen, known, first, from) {
        let before = part((from - STEP_MS).max(first - FAR_MS), from - 1)?;
        if before.is_empty() {
            break;
        }
        (from, seen) = (from - STEP_MS, [before, seen].concat());
    }
    Ok((seen, film.shut.get()))
}

/// Whether the fight can have begun before `from`, up to where it was `seen`: something
/// there could be linked to it, or lead to somebody who got back up.
fn goes_on(seen: &[Seen], known: &Known, first: i64, from: i64) -> bool {
    let link = if known.saved.iter().any(|&t| t < from) { SAVE_LINK_MS } else { LINK_MS };
    back(seen, known, first).0 - link < from
}

/// What the report knows of the time before a first elim.
#[derive(Debug, Clone, Default)]
pub struct Known {
    hurt: Vec<i64>,
    /// Your assists.
    helped: Vec<i64>,
    /// When you got a teammate back up, or somebody you.
    saved: Vec<i64>,
    /// The first time somebody got you back up shortly before: all since then is one fight.
    raised: Option<i64>,
    /// The first of those assists on the team of that elim: all since then is one fight.
    team: Option<i64>,
}

pub fn known(s: &Session, first: i64) -> Known {
    let back = first - SAME_TEAM_MS..first;
    let events = || s.matches.iter().flat_map(|m| &m.events).filter(|e| crate::moments::counted(e));
    let team = events().find(|e| e.kind == EventKind::Elim && e.t_ms == first).and_then(|e| e.team.as_ref());
    let assists = || events().filter(|e| e.kind == EventKind::Assist && back.contains(&e.t_ms));
    // Without a teammate's name it was you who got revived.
    let revives = events().filter(|e| e.kind == EventKind::Revive && e.detail.is_some() && back.contains(&e.t_ms));
    let raised = || s.matches.iter().flat_map(|m| m.kills.iter().filter(|k| k.revive && !k.duplicate && k.victim.is_some() && k.victim.as_ref() == m.lobby.players.iter().find(|p| p.is_player).map(|p| &p.name))).map(|k| k.t_ms).filter(|t| back.contains(t));
    Known {
        hurt: s.matches.iter().flat_map(|m| m.health.losses()).filter(|&(t, lost)| (first - FAR_MS..first).contains(&t) && lost >= HURT).map(|l| l.0).collect(),
        helped: assists().map(|e| e.t_ms).collect(),
        saved: revives.map(|e| e.t_ms).chain(raised()).collect(),
        raised: raised().filter(|t| first - t <= RAISED_MS).min(),
        team: assists().filter(|e| team.is_some() && e.team.as_ref() == team).map(|e| e.t_ms).min(),
    }
}

/// Back from the first elim, by all you did and every time you were hit, to where it began.
/// and from when on that is shown. None: there was no video.
pub fn began(seen: &[Seen], known: &Known, first: i64) -> Option<i64> {
    (!seen.is_empty()).then(|| back(seen, known, first).1.clamp(first - MOST_MS, first - LEAST_MS))
}

/// Where it began, as far as `seen`, and from when on it is shown.
fn back(seen: &[Seen], known: &Known, first: i64) -> (i64, i64) {
    // The last moment of each, its first, and from when on it is shown.
    let hit = hits(seen).into_iter().filter(|&h| h <= first).chain(known.hurt.iter().copied()).map(|h| (h, h, h - LEAD_MS));
    let helped = known.helped.iter().map(|&h| (h, h, h - LEAD_HELP_MS));
    let mut acts: Vec<(i64, i64, i64)> = hit.chain(helped).chain(known.saved.iter().map(|&h| (h, h, h - LEAD_UP_MS))).collect();
    // One hold, also where the bar can't be read for a moment.
    let held = seen.iter().filter(|x| x.hand.is_some()).collect::<Vec<_>>();
    for c in held.chunk_by(|a, b| a.hand == b.hand && b.ms - a.ms < SAME_HOLD_MS).filter(|c| c[0].hand != Some(WEAPON) && c[0].ms < first) {
        let to = c[c.len() - 1].ms.min(first);
        let from = c[0].ms.max(to - HOLD_MS);
        acts.push((to, from, from - LEAD_HAND_MS));
    }
    acts.sort_by_key(|a| std::cmp::Reverse(a.0));
    // As far as nothing is missing for longer than this, but at least to `whole`.
    let walk = |link: i64, whole: Option<i64>| {
        let (mut back, mut shown, mut saved) = (first, first, None);
        for &(to, from, show) in &acts {
            if back - to > link && whole.is_none_or(|t| to < t) {
                break;
            }
            (back, shown) = (back.min(from), shown.min(show));
            saved = known.saved.contains(&to).then_some(to).or(saved);
        }
        (back, shown, saved)
    };
    // All since one of these is this fight.
    let whole = [walk(SAVE_LINK_MS, None).2, known.raised, known.team].into_iter().flatten().min();
    let (back, shown, _) = walk(LINK_MS, whole);
    (back, shown)
}

/// The first elims of the highlights whose opening isn't known yet, or not for sure.
fn left(store: &Store, s: &Session) -> Vec<i64> {
    if s.ended_ms.is_none() || crate::postmatch::pending(s) {
        return Vec::new();
    }
    store.moments(s).iter().filter(|m| m.watch && !m.missed && m.facts.elims > 0 && of(s, m.at_ms).is_none_or(|o| o.again || o.from_ms.is_none())).map(|m| m.at_ms).collect()
}

/// The paybacks in highlights that weren't looked at yet.
fn unproven(store: &Store, s: &Session) -> Vec<(i64, i64)> {
    if s.ended_ms.is_none() || crate::postmatch::pending(s) {
        return Vec::new();
    }
    let all = store.moments(s).into_iter().filter(|m| m.watch).flat_map(|m| crate::moments::paybacks(&s.matches[m.round], m.start_ms, m.end_ms)).map(|p| p.0);
    all.filter(|&p| !s.paybacks.iter().any(|k| k.is_of(p))).collect()
}

/// Your hits from a little before a teammate went down to when you got the one who did it.
/// None: not all of the video could be opened just then, or there was none.
fn hits_round(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf, (down, got): (i64, i64), stop: &dyn Fn() -> bool) -> Result<Option<Vec<i64>>> {
    let film = Film::of(s, chunk_path, stop);
    let mut seen = Vec::new();
    film.frames(down - BACK_MS - LINK_MS, got + ON_MS, |ms, f| {
        seen.push(Seen { ms, strokes: strokes(f.w, f.h, |x, y| f.yuv(x, y)), hand: None });
        Continue(())
    })?;
    Ok((!seen.is_empty() && !film.shut.get()).then(|| hits(&seen)))
}

pub fn wanted(store: &Store, s: &Session) -> bool {
    !left(store, s).is_empty() || !unproven(store, s).is_empty()
}

/// Looks for all of them. True if anything was kept. An error when `stop` says so.
pub fn run(store: &Store, id: &str, stop: &(dyn Fn() -> bool + Sync)) -> Result<bool> {
    if !store.session_path(id).exists() {
        return Ok(false);
    }
    let s = store.load_session(id)?;
    let (all, t) = (left(store, &s), std::time::Instant::now());
    let found = crate::readahead::each(&all, AT_ONCE, stop, |&at_ms, stop| {
        let known = known(&s, at_ms);
        let (seen, again) = look(&s, &|f: &str| store.chunk_path(f), at_ms, &known, stop).inspect_err(|e| log::warn!("opening {id}: {e:#}")).ok()?;
        Some(Opening { look: LOOK, at_ms, from_ms: Some(began(&seen, &known, at_ms)?), again })
    });
    let back = unproven(store, &s);
    let proven = crate::readahead::each(&back, AT_ONCE, stop, |&p, stop| {
        let hits = hits_round(&s, &|f: &str| store.chunk_path(f), p, stop).inspect_err(|e| log::warn!("payback {id}: {e:#}")).ok()??;
        Some(Payback { look: LOOK, down_ms: p.0, got_ms: p.1, after: began_after(&hits, p.0, p.1) })
    });
    if stop() {
        bail!("stopped");
    }
    let proven: Vec<Payback> = proven.into_iter().flatten().collect();
    let found: Vec<Opening> = found.into_iter().flatten().collect();
    if !all.is_empty() {
        log::info!("opening {id}: {} of {} found in {:.1} s", found.len(), all.len(), t.elapsed().as_secs_f32());
    }
    // Nothing was seen: nothing is kept, and it is tried again at the next start.
    if found.iter().all(|o| s.openings.contains(o)) && proven.is_empty() {
        return Ok(false);
    }
    store.edit(id, |s| {
        s.openings.retain(|o| o.look == LOOK && !found.iter().any(|f| f.at_ms == o.at_ms));
        s.openings.extend(found);
        s.paybacks.retain(|p| p.look == LOOK);
        s.paybacks.extend(proven);
        Ok(())
    })?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 1920;
    const H: usize = 1080;

    /// A video that couldn't be opened just then was taken for one that shows nothing, for good.
    #[test]
    fn a_video_that_cant_be_opened_now_is_looked_at_the_next_time() {
        use std::os::windows::fs::OpenOptionsExt;
        let store = Store::new(&std::env::temp_dir().join(format!("ft-opening-{}", std::process::id()))).unwrap();
        let mut s = crate::moments::tests::fights(1);
        let first = 90_000;
        // The look goes back from the elim over the border of the two.
        s.chunks = vec![crate::session::ChunkRef::new("a.mp4", first - 12_000, first - 4_000), crate::session::ChunkRef::new("b.mp4", first - 4_000, first + 12_000)];
        (s.art, s.results, s.rounds) = (crate::postmatch::ART_VERSION, crate::postmatch::RESULTS_VERSION, crate::postmatch::ROUNDS_VERSION);
        (s.looks, s.banners) = (crate::postmatch::LOOKS_VERSION, crate::postmatch::BANNERS_VERSION);
        for c in &s.chunks {
            crate::cardtry::plain_video(&store.chunk_path(&c.file), 640, 360, &[128; 640 * 360 * 3 / 2], (c.end_ms - c.start_ms) / 1_000).unwrap();
        }
        store.save_session(&s).unwrap();
        let busy = |f: &str| std::fs::OpenOptions::new().read(true).share_mode(0).open(store.chunk_path(f)).unwrap();
        let look = || {
            let any = run(&store, "g", &|| false).unwrap();
            let s = store.load_session("g").unwrap();
            (any, of(&s, first).is_some(), wanted(&store, &s))
        };
        {
            let _both = [busy("a.mp4"), busy("b.mp4")];
            assert_eq!(look(), (false, false, true), "nothing was seen");
        }
        {
            // What the other one shows is used until then.
            let _one = busy("a.mp4");
            assert_eq!(look(), (true, true, true), "only a part was seen");
            assert_eq!(look(), (false, true, true), "nothing new");
        }
        assert_eq!(look(), (true, true, false), "all of it");
        // As the versions before kept it.
        store.edit("g", |s| Ok(s.openings = vec![serde_json::from_value(serde_json::json!({ "look": LOOK, "at_ms": first })).unwrap()])).unwrap();
        assert_eq!(look(), (true, true, false));
        let _ = std::fs::remove_dir_all(&store.root);
    }

    /// The owner, 29 December: "a lot of clips are team fights where my teammate could go down
    /// right as im killing the enemy". Only one they turned to after that is a payback.
    #[test]
    fn a_payback_begins_after_the_teammate_is_down() {
        // Monaco 2026-12-28, 10:21 PM: the last hits on another one 5.1 s before, the first on this one 5.4 s after.
        let on = |hits: &[i64], got: i64| began_after(&hits.iter().map(|h| 100_000 + h).collect::<Vec<_>>(), 100_000, 100_000 + got);
        assert!(on(&[-9_800, -5_100, 5_400, 6_500], 7_100));
        assert!(on(&[900, 1_600], 2_100));
        // Already shooting as the teammate fell (Galaxy Estates 2026-12-28, 10:50 PM), or right before.
        assert!(!on(&[-1_600, -200, 400], 1_000) && !on(&[-2_900, 600], 1_000) && !on(&[0, 600], 1_000));
        // No hit seen says nothing.
        assert!(!on(&[], 2_000) && !on(&[-6_000], 2_000) && !on(&[2_600], 2_000));
    }

    /// A grey picture with thin light lines, each from one point to another off the middle.
    fn drawn(lines: &[(i32, i32, i32, i32)]) -> [u64; 4] {
        let mut on = std::collections::HashSet::new();
        for &(x0, y0, x1, y1) in lines {
            let n = (x1 - x0).abs().max((y1 - y0).abs()).max(1);
            for i in 0..=n {
                let (x, y) = (W as i32 / 2 + x0 + (x1 - x0) * i / n, H as i32 / 2 + y0 + (y1 - y0) * i / n);
                on.extend((0..2).flat_map(|a| (0..2).map(move |b| (x + a, y + b))));
            }
        }
        strokes(W, H, |x, y| Some((if on.contains(&(x as i32, y as i32)) { 235 } else { 90 }, 128, 128)))
    }

    fn diagonals(from: i32, to: i32) -> Vec<(i32, i32, i32, i32)> {
        [(1, 1), (1, -1), (-1, 1), (-1, -1)].map(|(x, y)| (x * from, y * from, x * to, y * to)).into()
    }

    /// Crosshairs a player can make: none, a dot, a small and a big plus, a T, a square, a
    /// circle, and one that is a cross on the very diagonals of the strokes.
    fn crosshairs() -> Vec<(&'static str, Vec<(i32, i32, i32, i32)>)> {
        let plus = |a: i32, b: i32| vec![(a, 0, b, 0), (-a, 0, -b, 0), (0, a, 0, b), (0, -a, 0, -b)];
        let square = |r: i32| vec![(-r, -r, r, -r), (-r, r, r, r), (-r, -r, -r, r), (r, -r, r, r)];
        let circle = |r: f32| (0..60).map(|i| [i, i + 1].map(|k| (k as f32 / 60.0 * std::f32::consts::TAU).sin_cos()).map(|(s, c)| ((c * r) as i32, (s * r) as i32))).map(|[a, b]| (a.0, a.1, b.0, b.1)).collect();
        vec![("none", vec![]), ("dot", vec![(0, 0, 1, 1)]), ("small", plus(3, 9)), ("big", plus(10, 60)), ("T", plus(6, 30)[..3].to_vec()), ("square", square(28)), ("circle", circle(34.0)), ("diagonal", diagonals(4, 16))]
    }

    /// 10 s at 30 a second, a hit's strokes up in those `hit` says.
    fn film(crosshair: &[(i32, i32, i32, i32)], hit: impl Fn(i64) -> bool) -> Vec<Seen> {
        let (plain, up) = (drawn(crosshair), drawn(&[crosshair, &diagonals(21, 36)].concat()));
        (0..300).map(|i| i * 33).map(|ms| Seen { ms, strokes: if hit(ms) { up } else { plain }, hand: Some(WEAPON) }).collect()
    }

    #[test]
    fn a_hit_is_seen_with_any_crosshair_and_none_without_one() {
        for (name, c) in crosshairs() {
            assert_eq!(hits(&film(&c, |_| false)), Vec::<i64>::new(), "{name}");
            let seen = film(&c, |ms| (5_000..5_300).contains(&ms));
            let found = hits(&seen);
            assert!(found.len() == 9 && found.iter().all(|h| (5_000..5_300).contains(h)), "{name}: {found:?}");
        }
        // One that lies where the strokes do hides them: nothing is seen then, never a wrong hit.
        assert_eq!(hits(&film(&diagonals(10, 60), |ms| (5_000..5_300).contains(&ms))), Vec::<i64>::new());
    }

    #[test]
    fn it_begins_with_the_first_hit_or_the_gadget() {
        let hit = |ms: i64| [(1_000, 1_200), (5_000, 5_300), (7_000, 7_200)].iter().any(|r| (r.0..r.1).contains(&ms));
        let seen = film(&[], hit);
        let began = |seen: &[Seen], first| super::began(seen, &Known::default(), first);
        // The one at 1.0 is from another fight.
        assert_eq!(began(&seen, 8_500), Some(5_016 - LEAD_MS));
        // Nothing leads up to it, or a single shot: some of what was before it is shown all the same.
        assert_eq!(began(&film(&[], |_| false), 8_500), Some(4_700));
        assert_eq!(began(&film(&[], |ms| (7_000..7_200).contains(&ms)), 7_300), Some(3_500));
        assert_eq!(began(&[], 8_500), None);
        // A grenade in the hand before it.
        let one = |ms: i64| (5_000..5_300).contains(&ms);
        let hand = |from: i64, to: i64| film(&[], one).into_iter().map(|s| Seen { hand: Some(if (from..to).contains(&s.ms) { 2 } else { WEAPON }), ..s }).collect::<Vec<_>>();
        assert_eq!(began(&hand(3_000, 4_000), 8_000), Some(3_003 - LEAD_HAND_MS));
        // Carried for long: only the end of that.
        let l = began(&hand(1_500, 4_800), 8_000).unwrap();
        assert!((1_950..=2_050).contains(&l), "{l}");
    }

    #[test]
    fn the_report_knows_when_you_were_hurt_and_helped() {
        use crate::moments::tests::{event, game};
        let mut s = game();
        event(&mut s, 100_000, EventKind::Elim, "P1");
        for (t, kind, who) in [(80_000, EventKind::Assist, "P2"), (90_000, EventKind::Assist, "P2"), (92_000, EventKind::Assist, "O1"), (95_000, EventKind::Revive, "Ann"), (101_000, EventKind::Assist, "P3")] {
            event(&mut s, t, kind, who);
        }
        // Hit at 97.0, gone at 98.0, back with less: no hit. The two points at 99.5 are nothing.
        s.matches[0].health = crate::hp::Health { from_ms: 0, own: vec![(900, 250), (970, 200), (980, -1), (990, 150), (995, 148)], mates: vec![] };
        let k = known(&s, 100_000);
        assert_eq!((k.hurt, k.helped, k.saved, k.team), (vec![97_000], vec![90_000, 92_000], vec![95_000], Some(90_000)));
    }

    #[test]
    fn the_report_knows_when_somebody_got_you_back_up() {
        use crate::moments::tests::{game, revive};
        let raised = |t: i64| {
            let mut s = game();
            revive(&mut s, t, "Ann", "Me");
            revive(&mut s, 99_000, "Ann", "Bob");
            let k = known(&s, 100_000);
            (k.saved, k.raised)
        };
        assert_eq!(raised(92_000), (vec![92_000], Some(92_000)));
        assert_eq!(raised(88_000), (vec![88_000], None));
        assert_eq!(raised(80_000), (vec![], None));
    }

    #[test]
    fn what_the_report_knows_leads_further_back() {
        let seen = film(&[], |ms| [(1_000, 1_200), (8_000, 8_200)].iter().any(|r| (r.0..r.1).contains(&ms)));
        let from = |known: Known| began(&seen, &known, 9_000).unwrap();
        assert_eq!(from(Known::default()), 5_200);
        // Hurt in between, and a revive before that.
        assert_eq!(from(Known { hurt: vec![5_500], ..Known::default() }), 5_500 - LEAD_MS);
        assert_eq!(from(Known { hurt: vec![5_500], helped: vec![4_500], ..Known::default() }), 4_500 - LEAD_HELP_MS);
        // An assist long before: on another team it is another fight, on the same one all
        // since then is this one.
        assert_eq!(from(Known { helped: vec![3_500], ..Known::default() }), 5_200);
        assert_eq!(from(Known { helped: vec![3_500], team: Some(3_500), ..Known::default() }), 1_023 - LEAD_MS);
        // Somebody back up, by you or you yourself: a longer gap after it is no other fight.
        assert_eq!(from(Known { saved: vec![4_500], ..Known::default() }), 4_500 - LEAD_UP_MS);
        assert_eq!(from(Known { saved: vec![2_900], ..Known::default() }), 5_200);
        assert_eq!(from(Known { saved: vec![2_900], raised: Some(2_900), ..Known::default() }), 1_023 - LEAD_MS);
        // Never more than so much.
        assert_eq!(began(&seen, &Known { hurt: (0..15).map(|i| i * 2_000).collect(), ..Known::default() }, 29_000), Some(9_000));
    }

    #[test]
    fn it_looks_further_back_only_where_the_fight_goes_on_there() {
        let on = |hit: &dyn Fn(i64) -> bool, known: Known| goes_on(&film(&[], hit), &known, 9_000, 0);
        let quiet = |_: i64| false;
        assert!(!on(&quiet, Known::default()));
        assert!(!on(&|ms| (4_000..4_200).contains(&ms) || (6_500..6_700).contains(&ms), Known::default()));
        // Hit after hit from the start of what was seen.
        assert!(on(&|ms| ms % 2_000 < 200, Known::default()));
        // What the report knows from before that: linked to it, and not.
        let help = |t: i64| Known { helped: vec![t], team: Some(t), ..Known::default() };
        assert!(on(&quiet, help(-2_000)));
        // Somebody back up before that: a longer gap to there is no other fight.
        let hit = |ms: i64| (4_000..4_200).contains(&ms) || (6_500..6_700).contains(&ms);
        assert!(on(&hit, Known { saved: vec![-900], ..Known::default() }));
        assert!(!on(&quiet, help(4_000)));
        assert!(!on(&quiet, Known { helped: vec![-2_000], ..Known::default() }));
    }
}
