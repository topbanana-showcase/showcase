//! Your own tries at stealing a cashout. While you hold the key, the ring round it at
//! "E STEAL" in the middle of your screen fills up from the top, all of it in 6 to 7 s. The
//! money list only says that somebody is at it (`crate::cashbars`); this one shows on your
//! own screen alone, never for a teammate's try or for anything else the key does: those
//! have another word, or none. Another key, a controller or another language is not known,
//! and nothing is said there.

use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use crate::layout::{Geometry, HudLayout};

/// "E STEAL" as the game draws it: the mean of 45 frames, key and word each from dark to light.
const PROMPT: &[u8] = include_bytes!("../assets/steal_prompt.pgm");
const WIDE: usize = 106;
const HIGH: usize = 31;
/// Where that piece stands on a screen of 1920x1080.
const AT: (f32, f32) = (907.0, 624.0);
/// The key and the word in it: x, y, wide, high.
const KEY: [usize; 4] = [0, 0, 31, 31];
const WORD: [usize; 4] = [48, 5, 58, 24];
/// So much alike they have to be, of 1.
const KEY_LIKE: f32 = 0.85;
const WORD_LIKE: f32 = 0.75;
/// The ring, on that screen: left, right, top, bottom, and the middle it starts from.
const RING: [f32; 5] = [904.6, 940.6, 620.6, 658.0, 924.0];
/// So light it is where it's full, and so many steps may be missing.
const LIGHT: f32 = 184.0;
const GAP: usize = 3;

pub const EVERY_MS: i64 = 100;
/// Not seen for longer than this, or back by more: the key was let go.
const LET_GO_MS: i64 = 450;
const BACK: u8 = 6;
/// Hidden for less than this it may go on, where the ring is as far as it would be.
const HIDDEN_MS: i64 = 4_000;
/// All of it takes about this long, and never less than `FASTEST_MS`.
const FULL_MS: i64 = 6_300;
const FASTEST_MS: i64 = 4_500;
/// From here on it is all of it.
const DONE: u8 = 97;
/// Less than this is a touch of the key.
const LEAST: u8 = 4;
/// A try can end this long after the round.
const AFTER_MS: i64 = 3_000;

/// A try of your own at a cashout of another team that didn't go through: the key was let go,
/// or you went down. `full` is how far the ring got, in hundredths.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnTry {
    pub from_ms: i64,
    pub to_ms: i64,
    pub full: u8,
}

/// The key held once, as the frames showed it (absolute ms): `from` when the ring began to
/// fill, `first` how far it was when it was first seen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hold {
    pub from: i64,
    pub to: i64,
    pub first: u8,
    pub last: u8,
    pub full: u8,
}

/// A box of the piece above, its mean taken off and all of it 1 long.
fn even(mut v: Vec<f32>) -> Vec<f32> {
    let mean = v.iter().sum::<f32>() / v.len().max(1) as f32;
    v.iter_mut().for_each(|x| *x -= mean);
    let long = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-3);
    v.iter_mut().for_each(|x| *x /= long);
    v
}

fn part([x0, y0, w, h]: [usize; 4], at: impl Fn(usize, usize) -> f32) -> Vec<f32> {
    let at = &at;
    even((0..h).flat_map(|y| (0..w).map(move |x| at(x0 + x, y0 + y))).collect())
}

static SHAPES: LazyLock<[Vec<f32>; 2]> = LazyLock::new(|| {
    let pixels = &PROMPT[PROMPT.len() - WIDE * HIGH..];
    [KEY, WORD].map(|b| part(b, |x, y| pixels[y * WIDE + x] as f32))
});

/// The ring's way round, clockwise from the middle of the top, a step for each pixel.
static WAY: LazyLock<Vec<(f32, f32)>> = LazyLock::new(|| {
    let [l, r, t, b, m] = RING;
    let corners = [(m, t), (r, t), (r, b), (l, b), (l, t), (m, t)];
    corners.windows(2).flat_map(|c| {
        let ((x1, y1), (x2, y2)) = (c[0], c[1]);
        let n = (x2 - x1).hypot(y2 - y1).round() as usize;
        (0..n).map(move |i| (x1 + (x2 - x1) * i as f32 / n as f32, y1 + (y2 - y1) * i as f32 / n as f32))
    }).collect()
});

/// How far the ring at "E STEAL" is, in hundredths. None: that isn't there. `light`: how light
/// a pixel is.
pub fn look(layout: &HudLayout, w: usize, h: usize, light: impl Fn(usize, usize) -> Option<u8>) -> Option<u8> {
    let g = Geometry::new(&crate::layout::for_frame(*layout, w as u32, h as u32), w as u32, h as u32);
    let place = |x: f32, y: f32| {
        let p = g.point([x / 1920.0, y / 1080.0], Some([0.5, 0.5]));
        (p[0] * w as f32, p[1] * h as f32)
    };
    let (ox, oy) = place(0.0, 0.0);
    let scale = (place(0.0, 1080.0).1 - oy) / 1080.0;
    let same = (scale - 1.0).abs() < 1e-3;
    let px = |x: usize, y: usize| light(x, y).unwrap_or(0) as f32;
    // A pixel of the 1920x1080 screen, on this one between four of its own.
    let at = |x: f32, y: f32| {
        let (x, y) = ((ox + x * scale).max(0.0), (oy + y * scale).max(0.0));
        if same {
            return px(x.round() as usize, y.round() as usize);
        }
        let (ix, iy) = (x as usize, y as usize);
        let (u, v) = (x - ix as f32, y - iy as f32);
        (px(ix, iy) * (1.0 - u) + px(ix + 1, iy) * u) * (1.0 - v) + (px(ix, iy + 1) * (1.0 - u) + px(ix + 1, iy + 1) * u) * v
    };
    let like = |shape: usize, b: [usize; 4], (dx, dy): (f32, f32)| {
        let seen = part(b, |x, y| at(AT.0 + dx + x as f32, AT.1 + dy + y as f32));
        seen.iter().zip(&SHAPES[shape]).map(|(a, b)| a * b).sum::<f32>()
    };
    // It always stands at the same place (1977 frames of 20 games); on a screen of another
    // size it can be a pixel off.
    let mut best = (like(0, KEY, (0.0, 0.0)), (0.0, 0.0));
    if !same && best.0 >= 0.5 {
        for d in (-4..=4).flat_map(|y| (-4..=4).map(move |x| (x as f32 * 0.5, y as f32 * 0.5))) {
            let l = like(0, KEY, d);
            if l > best.0 {
                best = (l, d);
            }
        }
    }
    let (dx, dy) = best.1;
    // The ring is so thin that between two pixels it is half gone: the lightest of the four.
    let ring = |x: f32, y: f32| {
        if same {
            return at(x, y);
        }
        let (x, y) = ((ox + x * scale).max(0.0) as usize, (oy + y * scale).max(0.0) as usize);
        [(0, 0), (1, 0), (0, 1), (1, 1)].iter().map(|d| px(x + d.0, y + d.1)).fold(0.0, f32::max)
    };
    if best.0 < KEY_LIKE || like(1, WORD, best.1) < WORD_LIKE {
        return None;
    }
    let (mut end, mut missing) = (0, 0);
    for (i, &(x, y)) in WAY.iter().enumerate() {
        if ring((x + dx).round(), (y + dy).round()) > LIGHT {
            (end, missing) = (i + 1, 0);
        } else {
            missing += 1;
            if missing > GAP {
                break;
            }
        }
    }
    Some((end * 100 / WAY.len()) as u8)
}

/// Adds a look to those before it. An earlier one than the last: a stopped read goes on a
/// little before where it was, and looks at all from there again.
pub fn note(all: &mut Vec<Hold>, t: i64, full: u8) {
    while all.last().is_some_and(|h| h.from >= t) {
        all.pop();
    }
    if let Some(h) = all.last_mut() {
        if h.to >= t {
            (h.to, h.last) = (t, full);
            h.full = h.full.min(full);
            return;
        }
        if t - h.to <= LET_GO_MS && full + BACK >= h.last {
            // The prompt was up, the key not held yet.
            if h.full < LEAST {
                h.from = t;
            }
            (h.to, h.last, h.full) = (t, full, h.full.max(full));
            return;
        }
        if h.full < LEAST {
            all.pop();
        }
    }
    all.push(Hold { from: t, to: t, first: full, last: full, full });
}

/// The holds, one that was hidden for a moment in one piece again.
pub fn whole(seen: &[Hold]) -> Vec<Hold> {
    let mut out: Vec<Hold> = Vec::new();
    for h in seen.iter().filter(|h| h.full >= LEAST) {
        if let Some(p) = out.last_mut() {
            let gone = h.from - p.to;
            let due = p.last as i64 + gone * 100 / FULL_MS;
            if (0..HIDDEN_MS).contains(&gone) && h.first > 10 && (h.first as i64 - due).abs() <= 12 {
                (p.to, p.last, p.full) = (h.to, h.last, p.full.max(h.full));
                continue;
            }
        }
        out.push(h.clone());
    }
    // The ring fills at its own pace: faster is something light behind it.
    out.retain(|h| h.to - h.from >= FASTEST_MS * (h.full.saturating_sub(h.first.max(LEAST)) as i64) / 100 - 2 * EVERY_MS);
    out
}

/// Into the report: the tries in a round that didn't go through. Where the video wasn't
/// `looked` at (it is gone) what was known stays.
pub fn put(s: &mut crate::session::Session, seen: &[Hold], looked: &[(i64, i64)]) {
    let rounds: Vec<(i64, i64)> = s.matches.iter().map(|m| (m.started_ms, m.ended_ms.or(s.ended_ms).unwrap_or(i64::MAX - AFTER_MS) + AFTER_MS)).collect();
    let in_round = |h: &Hold| rounds.iter().any(|r| r.0 <= h.to && h.to <= r.1);
    let new = whole(seen).into_iter().filter(|h| h.full < DONE && in_round(h)).map(|h| OwnTry { from_ms: h.from, to_ms: h.to, full: h.full });
    s.own_tries.retain(|t| !looked.iter().any(|l| l.0 <= t.to_ms && t.to_ms <= l.1));
    s.own_tries.extend(new);
    s.own_tries.sort_by_key(|t| t.from_ms);
    s.own_tries.dedup();
}

/// The same from a game's saved video alone, as the read of its rounds sees it, with the time
/// the looks took. For the tools.
pub fn scan(videos: &std::path::Path, s: &crate::session::Session) -> anyhow::Result<(Vec<Hold>, std::time::Duration, usize)> {
    let path = |f: &str| videos.join(f);
    let film = crate::stage::Film::of(s, &path, &|| false);
    let (mut out, mut took, mut n) = (Vec::new(), std::time::Duration::ZERO, 0);
    for m in &s.matches {
        let mut due = i64::MIN;
        film.frames(m.started_ms, m.ended_ms.or(s.ended_ms).unwrap_or(m.started_ms) + AFTER_MS, |ms, f| {
            if ms >= due {
                due = ms + EVERY_MS - 5;
                let down = crate::align::shows_banner(f);
                let t = std::time::Instant::now();
                let full = look(&f.layout, f.w, f.h, |x, y| f.light(x, y));
                took += t.elapsed();
                n += 1;
                if let Some(full) = full.filter(|_| !down) {
                    note(&mut out, ms, full);
                }
            }
            std::ops::ControlFlow::Continue(())
        })?;
    }
    Ok((out, took, n))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The prompt on a screen so wide and high, the ring filled so far.
    fn screen(w: usize, h: usize, full: f32) -> Vec<u8> {
        let pixels = &PROMPT[PROMPT.len() - WIDE * HIGH..];
        let k = h as f32 / 1080.0;
        let mut out = vec![60u8; w * h];
        for (i, p) in out.iter_mut().enumerate() {
            let (x, y) = (((i % w) as f32 - (w as f32 - 1920.0 * k) / 2.0) / k, (i / w) as f32 / k);
            let (px, py) = ((x - AT.0).round(), (y - AT.1).round());
            if px >= 0.0 && py >= 0.0 && (px as usize) < WIDE && (py as usize) < HIGH {
                *p = pixels[py as usize * WIDE + px as usize];
            }
        }
        for &(x, y) in &WAY[..(WAY.len() as f32 * full) as usize] {
            let (cx, cy) = (((x - 960.0) * k + w as f32 / 2.0).round() as usize, (y * k).round() as usize);
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                out[(cy + dy) * w + cx + dx] = 250;
            }
        }
        out
    }
    fn seen(w: usize, h: usize, p: &[u8]) -> Option<u8> {
        look(&HudLayout::default(), w, h, |x, y| p.get(y * w + x).copied())
    }

    #[test]
    fn the_ring_is_read_only_at_that_word() {
        for full in [0.0, 0.25, 0.5, 0.9] {
            for (w, h) in [(1920, 1080), (1280, 720), (2560, 1440)] {
                let got = seen(w, h, &screen(w, h, full)).unwrap_or_else(|| panic!("{w}x{h} at {full}"));
                assert!((got as f32 - full * 100.0).abs() <= 4.0, "{got} at {full} on {w}x{h}");
            }
        }
        // The key with another word, or none, and an empty screen.
        let mut other = screen(1920, 1080, 0.5);
        for y in 624..655 {
            let row = &mut other[y * 1920 + 955..y * 1920 + 1013];
            row.reverse();
        }
        assert_eq!(seen(1920, 1080, &other), None);
        for y in 624..655 {
            other[y * 1920 + 945..y * 1920 + 1013].fill(60);
        }
        assert_eq!((seen(1920, 1080, &other), seen(1920, 1080, &vec![60; 1920 * 1080])), (None, None));
    }

    /// The ring as it goes, a look every tenth of a second, from `from` to `to` hundredths.
    fn go(all: &mut Vec<Hold>, at: i64, from: u8, to: u8) -> i64 {
        let n = (to - from) as i64 * FULL_MS / 100 / EVERY_MS;
        (0..=n).for_each(|i| note(all, at + i * EVERY_MS, from + (i * (to - from) as i64 / n.max(1)) as u8));
        at + n * EVERY_MS
    }

    #[test]
    fn a_hold_is_one_from_the_key_down_to_the_key_let_go() {
        let mut all = Vec::new();
        // Standing at the box first, then the key.
        (0..20).for_each(|i| note(&mut all, i * 100, 0));
        let end = go(&mut all, 2_000, 0, 60);
        let one = whole(&all);
        assert!(one.len() == 1 && one[0].to == end && one[0].full == 60 && (2_100..2_500).contains(&one[0].from), "{one:?}");
        // Let go and pressed again at once: two of them.
        go(&mut all, end + 100, 0, 40);
        assert_eq!(whole(&all).iter().map(|h| h.full).collect::<Vec<_>>(), [60, 40]);
        // Hidden for a second, and on from where it would be.
        let mut all = Vec::new();
        let end = go(&mut all, 0, 0, 30);
        go(&mut all, end + 1_000, 46, 80);
        assert_eq!(whole(&all).iter().map(|h| h.full).collect::<Vec<_>>(), [80]);
        // A light wall behind it is no ring: all there at once.
        let mut all = Vec::new();
        [0, 0, 70, 70, 70].iter().enumerate().for_each(|(i, &f)| note(&mut all, i as i64 * 100, f));
        assert_eq!(whole(&all), []);
        // A stopped read looks at the last of it again.
        let mut all = Vec::new();
        go(&mut all, 0, 0, 50);
        let was = whole(&all);
        go(&mut all, 0, 0, 50);
        assert_eq!(whole(&all), was);
    }

    #[test]
    fn only_tries_that_failed_in_a_round_are_kept() {
        let round = |a: i64, b: i64| serde_json::json!({ "index": 1, "label": "Match 1", "started_ms": a, "ended_ms": b, "events": [], "scoreboards": [], "stats": crate::session::Stats::default() });
        let mut s: crate::session::Session = serde_json::from_value(serde_json::json!({ "schema": 1, "id": "g", "player_name": "Me", "tournament": false, "chunks": [], "totals": crate::session::Stats::default(), "started_ms": 0, "ended_ms": 100_000, "matches": [round(10_000, 60_000)] })).unwrap();
        let mut seen = Vec::new();
        go(&mut seen, 2_000, 0, 50); // before the round
        let end = go(&mut seen, 20_000, 0, 60);
        go(&mut seen, 40_000, 0, 100); // that one went through
        put(&mut s, &seen, &[(0, 100_000)]);
        assert_eq!(s.own_tries.iter().map(|t| (t.to_ms, t.full)).collect::<Vec<_>>(), [(end, 60)]);
        // Read again without its video: it stays. With it: what the video shows.
        let was = s.own_tries.clone();
        put(&mut s, &[], &[]);
        assert_eq!(s.own_tries, was);
        put(&mut s, &[], &[(0, 100_000)]);
        assert!(s.own_tries.is_empty());
    }
}
