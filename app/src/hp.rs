//! Health, off the bars at the HUD's bottom left: your own wide one, and your
//! teammates' small ones above it. Measured by their length, not read: a bar
//! is filled from the left, and what is lost is dark.
//!
//! While you're down and watching a teammate, his bar takes yours' place, but
//! smaller and higher (the red banner is under it): it isn't found here, and
//! `Watch` in `align` doesn't look while the banner is up.
//!
//! What isn't plainly there (a white wall behind it, the scoreboard over it,
//! a menu) gives None, never a guess.

use serde::{Deserialize, Serialize};

use crate::layout::{Geometry, HudLayout};

/// Places at 1920 x 1080, with the HUD at rest. It shakes as you're hit.
const OWN_X: f32 = 68.0;
const OWN_Y: f32 = 979.0;
const OWN_W: f32 = 380.0;
const OWN_H: f32 = 20.0;
const SHAKE_X: f32 = 30.0;
const SHAKE_UP: f32 = 32.0;
const SHAKE_DOWN: f32 = 38.0;
const MATE_X: f32 = 104.0;
const MATE_W: f32 = 166.0;
const MATE_H: f32 = 10.0;
/// The mates' bars, from the one just above yours upwards.
const MATE_YS: [f32; 4] = [871.0, 807.0, 743.0, 679.0];
/// The lines between a bar's parts are up to this wide.
const LINE: f32 = 3.0;
/// Yours is red below about 0.3 of the full bar.
const WHITE_FROM: f32 = 0.2;
/// The health of a class, and how many parts its bar has (25 each).
const CLASSES: [(u16, usize); 3] = [(175, 7), (250, 10), (325, 13)];

/// What one frame shows.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Look {
    /// Your health, as a share of the full bar.
    pub own: f32,
    /// Your full health, by the bar's parts: None when too little of it is
    /// left to tell.
    pub max: Option<u16>,
    /// Your teammates', from the plate just above yours upwards: None where no
    /// bar is seen (down, gone, or there is no such teammate).
    pub mates: [Option<f32>; 4],
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tone {
    White,
    /// Yours when it is low.
    Red,
    /// The last few points.
    Amber,
}

fn tone(p: Option<(f32, f32, f32)>) -> Option<Tone> {
    let (r, g, b) = p?;
    if r.min(g).min(b) >= 195.0 {
        Some(Tone::White)
    } else if r >= 140.0 && g <= 48.0 && b - g >= 28.0 && b <= 95.0 {
        Some(Tone::Red)
    } else if r >= 200.0 && (120.0..225.0).contains(&g) && b <= 110.0 && r - b >= 110.0 {
        Some(Tone::Amber)
    } else {
        None
    }
}

/// A bar found: its left end, top, length and height in the frame's pixels.
#[derive(Clone, Copy, Debug)]
struct Strip {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    tone: Tone,
}

struct Place {
    /// Where its left end may be, and its top.
    x: (i32, i32),
    y: (i32, i32),
    w: i32,
    h: i32,
    line: i32,
    /// Anything white and shorter is none.
    white: i32,
}

/// The one bar in this place: rows of one colour, right on top of each other,
/// that begin and end alike, as many as a bar is high.
fn strip(at: &dyn Fn(i32, i32) -> Option<(f32, f32, f32)>, p: &Place) -> Option<Strip> {
    // The row's longest run beginning in the place: (x, length, colour).
    let run = |y: i32| {
        let mut best: Option<(i32, i32, Tone)> = None;
        let mut x = p.x.0;
        while x <= p.x.1 {
            let Some(t) = tone(at(x, y)) else {
                x += 1;
                continue;
            };
            let starts = tone(at(x - 2, y)) != Some(t);
            let (mut last, mut z) = (x, x + 1);
            while z <= x + p.w + p.line && z - last <= p.line + 1 {
                if tone(at(z, y)) == Some(t) {
                    last = z;
                }
                z += 1;
            }
            let len = last - x + 1;
            if starts && (t != Tone::White || len >= p.white) && best.is_none_or(|b| len > b.1) {
                best = Some((x, len, t));
            }
            x = last + 1;
        }
        best
    };
    let slack = (p.h / 5).max(2);
    let (mut found, mut open): (Option<Strip>, Vec<(i32, i32, Tone)>) = (None, Vec::new());
    for y in p.y.0 - slack..=p.y.1 + p.h + slack + 1 {
        let r = run(y);
        let goes_on = matches!((r, open.last()), (Some(a), Some(b)) if a.2 == b.2 && (a.0 - b.0).abs() <= 2 && (a.1 - b.1).abs() <= 3);
        if !goes_on {
            let n = open.len() as i32;
            if (p.h - slack..=p.h + 2).contains(&n) {
                // Two of them: which one is yours isn't known.
                if found.is_some() {
                    return None;
                }
                let mid = &open[(n as usize / 5).max(1)..n as usize - (n as usize / 5).max(1)];
                let middle = |f: &dyn Fn(&(i32, i32, Tone)) -> i32| {
                    let mut v: Vec<i32> = mid.iter().map(f).collect();
                    v.sort_unstable();
                    v[v.len() / 2]
                };
                let (x, end) = (middle(&|r| r.0), middle(&|r| r.0 + r.1));
                found = Some(Strip { x, y: y - n, w: end - x, h: n, tone: open[0].2 });
            }
            open.clear();
        }
        open.extend(r);
    }
    found
}

/// How long the bar really is: a part just lost jumps off it, white too, and
/// taller than the bar.
fn without_flying(at: &dyn Fn(i32, i32) -> Option<(f32, f32, f32)>, s: Strip, out: i32) -> i32 {
    let over = |x: i32| tone(at(x, s.y - out)) == Some(s.tone) && tone(at(x, s.y + s.h - 1 + out)) == Some(s.tone);
    // A wall as white as the bar behind all of it says nothing.
    let head = (0..s.w.min(20)).filter(|&i| over(s.x + i)).count() as i32;
    if head * 2 > s.w.min(20) {
        return s.w;
    }
    let mut w = s.w;
    let mut miss = 0;
    for i in (0..s.w).rev() {
        if over(s.x + i) {
            (w, miss) = (i, 0);
        } else {
            miss += 1;
            if miss > 3 {
                break;
            }
        }
    }
    w
}

/// Whether a bar's lost part is there, darker than what is behind it: a
/// white thing where no bar is has none.
fn rest_is_dark(at: &dyn Fn(i32, i32) -> Option<(f32, f32, f32)>, s: Strip, full: f32, out: i32) -> bool {
    let (from, to) = (s.x + s.w + out, s.x + full as i32 - 2);
    if to - from < 6 {
        return true;
    }
    let middle = |y: i32| {
        let mut v: Vec<f32> = (from..to).step_by(3).filter_map(|x| at(x, y)).map(|(r, g, b)| 0.3 * r + 0.59 * g + 0.11 * b).collect();
        v.sort_by(f32::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(255.0)
    };
    let rest = middle(s.y + s.h / 2);
    rest < 90.0 || rest < 0.8 * middle(s.y - out)
}

/// What was lost a moment ago is still pink.
fn just_lost(at: &dyn Fn(i32, i32) -> Option<(f32, f32, f32)>, s: Strip, full: f32, out: i32) -> bool {
    let y = s.y + s.h / 2;
    let part = (full / 13.0) as i32;
    let pink = (0..part).step_by(2).filter(|i| at(s.x + s.w + out + i, y).is_some_and(|(r, g, b)| (140.0..215.0).contains(&r) && r - g >= 45.0 && b - g >= 8.0)).count() as i32;
    pink * 4 >= part / 2
}

/// The full health by where the lines between the parts are.
fn class_of(at: &dyn Fn(i32, i32) -> Option<(f32, f32, f32)>, s: Strip, full: f32) -> Option<u16> {
    let light = |x: i32| {
        let sum: f32 = [0.3f32, 0.5, 0.7].iter().filter_map(|f| at(x, s.y + (s.h as f32 * f) as i32)).map(|(r, g, b)| 0.3 * r + 0.59 * g + 0.11 * b).sum();
        sum / 3.0
    };
    let row: Vec<f32> = (0..s.w).map(|i| light(s.x + i)).collect();
    let reach = (full / 95.0).round().max(2.0) as usize;
    // A line: darker than the bar a few pixels to both sides of it.
    let need = if s.tone == Tone::White { 14.0 } else { 5.0 };
    let mut lines: Vec<f32> = Vec::new();
    let mut i = reach;
    while i + reach < row.len() {
        let near = row[i - reach].min(row[i + reach]);
        if near - row[i] >= need && row[i] <= row[i - 1] && row[i] <= row[i + 1] {
            lines.push(i as f32);
            i += reach;
        }
        i += 1;
    }
    let near = |a: f32, b: f32| (a - b).abs() <= (full / 150.0).max(1.6);
    let fits = |n: usize| {
        let part = full / n as f32;
        let want: Vec<f32> = (1..n).map(|k| k as f32 * part).filter(|x| *x < s.w as f32 - reach as f32 - 1.0).collect();
        !want.is_empty() && want.iter().all(|w| lines.iter().any(|l| near(*l, *w))) && lines.iter().all(|l| want.iter().any(|w| near(*l, *w)))
    };
    let mut all = CLASSES.iter().filter(|c| fits(c.1));
    all.next().filter(|_| all.next().is_none()).map(|c| c.0)
}

/// The bars in a frame, or None when yours isn't plainly there.
pub fn look(layout: &HudLayout, w: usize, h: usize, rgb: &dyn Fn(usize, usize) -> Option<(f32, f32, f32)>) -> Option<Look> {
    let g = Geometry::new(&crate::layout::for_frame(*layout, w as u32, h as u32), w as u32, h as u32);
    let place = |x: f32, y: f32| {
        let p = g.point([x / 1920.0, y / 1080.0], Some([0.0, 1.0]));
        (p[0] * w as f32, p[1] * h as f32)
    };
    let scale = (place(0.0, 1080.0).1 - place(0.0, 0.0).1) / 1080.0;
    let px = |v: f32| (v * scale).round() as i32;
    let at = |x: i32, y: i32| (x >= 0 && y >= 0 && x < w as i32 && y < h as i32).then(|| rgb(x as usize, y as usize)).flatten();
    let line = px(LINE).max(3);
    let (ox, oy) = place(OWN_X, OWN_Y);
    let full = OWN_W * scale;
    let (ox, oy) = (ox.round() as i32, oy.round() as i32);
    let own = Place { x: (ox - px(SHAKE_X), ox + px(SHAKE_X)), y: (oy - px(SHAKE_UP), oy + px(SHAKE_DOWN)), w: px(OWN_W), h: px(OWN_H), line, white: (full * WHITE_FROM) as i32 };
    let s = strip(&at, &own)?;
    let (dx, dy) = (s.x - ox, s.y - oy);
    // So short a bar could be anything while the HUD shakes.
    if (s.w as f32) < full / 40.0 && (dx.abs() > 2 || dy.abs() > 2) || s.tone == Tone::Amber && s.w as f32 > full / 20.0 {
        return None;
    }
    let len = without_flying(&at, s, px(3.0).max(2));
    // Low health is red: so little of white is something else.
    if s.tone == Tone::White && (len as f32) < full * WHITE_FROM {
        return None;
    }
    if len < 1 || !(rest_is_dark(&at, Strip { w: len, ..s }, full, px(4.0)) || just_lost(&at, Strip { w: len, ..s }, full, px(4.0))) {
        return None;
    }
    let share = |w: i32, full: f32| ((w as f32 + 1.0) / full).min(1.0);
    let mut out = Look { own: share(len, full), max: class_of(&at, Strip { w: len, ..s }, full), mates: [None; 4] };
    for (m, y) in out.mates.iter_mut().zip(MATE_YS) {
        let (mx, my) = place(MATE_X, y);
        let (mx, my) = (mx.round() as i32 + dx, my.round() as i32 + dy);
        let near = px(4.0).max(2);
        let p = Place { x: (mx - near, mx + near), y: (my - near, my + near), w: px(MATE_W), h: px(MATE_H), line, white: 0 };
        let full = MATE_W * scale;
        *m = strip(&at, &p)
            .filter(|s| s.tone == Tone::White)
            .map(|s| Strip { w: without_flying(&at, s, px(3.0).max(2)), ..s })
            .filter(|s| s.w >= px(5.0) && rest_is_dark(&at, *s, full, px(5.0).max(3)))
            .map(|s| share(s.w, full));
    }
    Some(out)
}

/// How far the HUD's corner is from its place, in pixels of 1920 x 1080: it
/// sways as you move and shakes as you're hit. None when your bar isn't seen. The
/// lines between its parts may be softer than for `look`: a game made smaller.
pub(crate) fn sway(layout: &HudLayout, w: usize, h: usize, rgb: &dyn Fn(usize, usize) -> Option<(f32, f32, f32)>) -> Option<(f32, f32)> {
    let g = Geometry::new(&crate::layout::for_frame(*layout, w as u32, h as u32), w as u32, h as u32);
    let place = |x: f32, y: f32| {
        let p = g.point([x / 1920.0, y / 1080.0], Some([0.0, 1.0]));
        (p[0] * w as f32, p[1] * h as f32)
    };
    let scale = (place(0.0, 1080.0).1 - place(0.0, 0.0).1) / 1080.0;
    let px = |v: f32| (v * scale).round() as i32;
    let at = |x: i32, y: i32| (x >= 0 && y >= 0 && x < w as i32 && y < h as i32).then(|| rgb(x as usize, y as usize)).flatten();
    let (ox, oy) = place(OWN_X, OWN_Y);
    let (ox, oy) = (ox.round() as i32, oy.round() as i32);
    let own = Place { x: (ox - px(SHAKE_X), ox + px(SHAKE_X)), y: (oy - px(SHAKE_UP), oy + px(SHAKE_DOWN)), w: px(OWN_W), h: px(OWN_H), line: px(LINE).max(3) + 2, white: (OWN_W * scale * WHITE_FROM) as i32 };
    let s = strip(&at, &own)?;
    Some(((s.x - ox) as f32 / scale, (s.y - oy) as f32 / scale))
}

/// The bars in a corner of a frame cut out as NV12: `frame` is the whole
/// frame's size, `cut` the piece's place and size in it. For the tools.
pub fn look_in_cut(layout: &HudLayout, frame: (usize, usize), cut: (usize, usize, usize, usize), nv12: &[u8]) -> Option<Look> {
    let (x0, y0, cw, ch) = cut;
    look(layout, frame.0, frame.1, &|x, y| {
        let (x, y) = (x.checked_sub(x0)?, y.checked_sub(y0)?);
        let c = cw * ch + (y / 2) * cw + (x / 2) * 2;
        (x < cw && y < ch).then(|| crate::align::yuv_rgb(nv12[y * cw + x], nv12[c], nv12[c + 1]))
    })
}

/// The bars in a video file, about every `every_ms`: (ms into the file, the
/// red banner is up, what is seen).
pub fn scan(layout: Option<HudLayout>, path: &std::path::Path, every_ms: i64) -> anyhow::Result<Vec<(i64, bool, Option<Look>)>> {
    crate::align::looks(layout, path, every_ms)
}

/// How often the bars are looked at as the footage goes by: a look is a tenth
/// of a millisecond, and what a hit takes off is gone from one to the next.
pub const EVERY_MS: i64 = 100;
/// Nothing seen for so long isn't noted: a shake, or a flash behind the bar.
const BLINK_MS: i64 = 700;
/// Class and full health can change only while you're down.
const SAME_LIFE_MS: i64 = 3_000;

/// The same bars for a while (absolute ms), in thousandths of the full bar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Seen {
    pub t: i64,
    pub to: i64,
    pub own: i16,
    /// 0: not known.
    pub max: u16,
    /// -1: no bar there.
    pub mates: [i16; 4],
}

/// Adds a look to those before it. An earlier one than the last: a stopped read goes on
/// a little before where it was, and looks at all from there again.
pub fn note(all: &mut Vec<Seen>, t: i64, l: &Look) {
    let part = |v: f32| (v * 1000.0).round() as i16;
    let s = Seen { t, to: t, own: part(l.own), max: l.max.unwrap_or(0), mates: l.mates.map(|m| m.map_or(-1, part)) };
    let same = |a: i16, b: i16| a == b || a >= 0 && b >= 0 && (a - b).abs() <= 4;
    while all.last().is_some_and(|p| p.t >= t) {
        all.pop();
    }
    if let Some(p) = all.last_mut() {
        p.to = p.to.min(t);
        if (0..=2 * EVERY_MS + 50).contains(&(t - p.to)) && p.max == s.max && same(p.own, s.own) && p.mates.iter().zip(s.mates).all(|(a, b)| same(*a, b)) {
            p.to = t;
            return;
        }
    }
    all.push(s);
}

/// Health as it went: (tenths of a second since `Health::from_ms`, the value
/// from then on). -1: not seen.
pub type Line = Vec<(i32, i16)>;

/// Yours and your teammates' through a round.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(into = "Short", from = "Short")]
pub struct Health {
    pub from_ms: i64,
    /// In points.
    pub own: Line,
    /// In percent, from the plate just above yours upwards.
    pub mates: Vec<Line>,
}

/// The same in a report, some 8 kB a round: "0 250,20 100,34 -".
#[derive(Serialize, Deserialize)]
struct Short {
    from_ms: i64,
    own: String,
    #[serde(default)]
    mates: Vec<String>,
}

impl From<Health> for Short {
    fn from(h: Health) -> Short {
        let short = |l: &Line| l.iter().map(|&(t, v)| if v < 0 { format!("{t} -") } else { format!("{t} {v}") }).collect::<Vec<_>>().join(",");
        Short { from_ms: h.from_ms, own: short(&h.own), mates: h.mates.iter().map(short).collect() }
    }
}

impl From<Short> for Health {
    fn from(s: Short) -> Health {
        let long = |l: &String| l.split(',').filter_map(|p| p.split_once(' ')).filter_map(|(t, v)| Some((t.parse().ok()?, if v == "-" { -1 } else { v.parse().ok()? }))).collect();
        Health { from_ms: s.from_ms, own: long(&s.own), mates: s.mates.iter().map(long).collect() }
    }
}

impl Health {
    pub fn is_empty(&self) -> bool {
        self.own.is_empty()
    }

    /// What the frames showed of a round.
    pub fn of(seen: &[Seen], from: i64, to: i64) -> Health {
        let mut runs: Vec<Seen> = seen.iter().filter(|s| s.t >= from && s.t < to).cloned().collect();
        runs.sort_by_key(|s| s.t);
        // The same footage read twice, by a read that was stopped and went on.
        let mut last = i64::MIN;
        runs.retain(|s| {
            let new = s.t > last;
            last = last.max(s.to);
            new
        });
        // So little left that the bar doesn't say of how much.
        for i in 0..runs.len() {
            if runs[i].max == 0 {
                let before = i.checked_sub(1).map(|j| (runs[i].t - runs[j].to, runs[j].max));
                let after = runs[i..].iter().find(|r| r.max > 0).map(|r| r.max);
                runs[i].max = before.filter(|b| b.0 <= SAME_LIFE_MS && b.1 > 0).map(|b| b.1).or(after).or(before.map(|b| b.1)).unwrap_or(0);
            }
        }
        let own = line(runs.iter().filter(|r| r.max > 0).map(|r| (r.t, r.to, (r.own as i32 * r.max as i32 + 500) / 1000)), from, 2);
        let mut mates: Vec<Line> = (0..4).map(|i| line(runs.iter().filter(|r| r.mates[i] >= 0).map(|r| (r.t, r.to, (r.mates[i] as i32 + 5) / 10)), from, 2)).collect();
        while mates.last().is_some_and(|m| m.is_empty()) {
            mates.pop();
        }
        Health { from_ms: from, own, mates }
    }

    pub fn tenths(&self, t_ms: i64) -> i32 {
        ((t_ms - self.from_ms) / 100) as i32
    }

    /// The rest of the same round, from a report that goes on after this one.
    pub fn extend(&mut self, rest: Health) {
        if self.is_empty() {
            *self = rest;
            return;
        }
        let by = ((rest.from_ms - self.from_ms) / 100) as i32;
        let join = |a: &mut Line, b: Line| {
            let last = a.last().map_or(i32::MIN, |l| l.0);
            a.extend(b.into_iter().map(|(t, v)| (t + by, v)).filter(|l| l.0 >= last));
        };
        join(&mut self.own, rest.own);
        for (i, m) in rest.mates.into_iter().enumerate() {
            if i == self.mates.len() {
                self.mates.push(Line::new());
            }
            join(&mut self.mates[i], m);
        }
    }
}

/// Bars of a round that say a fight had not ended: nobody of yours was hit for
/// this long, and by then you were all well again.
const CALM: i32 = 80;
/// Nobody hit for so long is an end too, whoever is still healing.
const QUIET: i32 = 200;
/// "Well again" is so much of the full bar.
const WELL: i32 = 90;
/// Smaller losses are the bar's own unrest.
const HIT: i16 = 3;
/// A fight is looked for so far back.
const FIGHT_MAX: i32 = 600;
/// A feed line comes up to this long after the bar went, or a little before.
const LINE_LATE: i32 = 25;
const LINE_EARLY: i32 = 6;

/// The value at a time: None when it wasn't seen then.
pub fn at(l: &Line, t: i32) -> Option<i16> {
    let i = l.partition_point(|x| x.0 <= t);
    i.checked_sub(1).map(|i| l[i].1).filter(|v| *v >= 0)
}

/// The last value seen in the `back` before a time.
pub fn before(l: &Line, t: i32, back: i32) -> Option<i16> {
    let i = l.partition_point(|x| x.0 <= t);
    let seen = l[..i].iter().rposition(|x| x.1 >= 0)?;
    // It was still there until the next step.
    let to = l.get(seen + 1).map_or(t, |n| n.0);
    (to >= t - back).then_some(l[seen].1)
}

/// After you were gone from the screen for so long, down or behind the
/// scoreboard, the bar fills up first.
const GONE: i32 = 20;
const FILLS: i32 = 15;
/// As low as it was for so long: a hit still flashing over the bar makes it
/// look shorter for a moment.
const HELD: i32 = 5;

/// The lowest your health was in a while.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Low {
    /// The first time it was that low.
    pub t_ms: i64,
    pub points: i16,
    /// The same in percent of your full health.
    pub percent: i16,
    /// It was hardly more at the end.
    pub still: bool,
}

impl Health {
    /// Your full health about then: the most you had in the last minute (the
    /// class can change while you're down).
    fn full(&self, t: i32) -> i16 {
        let steps = self.own.iter().filter(|x| (t - FIGHT_MAX..=t).contains(&x.0)).map(|x| x.1);
        steps.chain(at(&self.own, t - FIGHT_MAX)).max().unwrap_or(0)
    }

    /// Every time you lost some, in the session's time: when, and how much.
    pub(crate) fn losses(&self) -> impl Iterator<Item = (i64, i16)> + '_ {
        self.own.windows(2).filter(|w| w[1].1 >= 0 && w[0].1 > w[1].1).map(|w| (self.from_ms + w[1].0 as i64 * 100, w[0].1 - w[1].1))
    }

    /// How much of all you have you lost in this time, 1 being all of it.
    pub(crate) fn lost(&self, from_ms: i64, to_ms: i64) -> f32 {
        let lost: i32 = self.losses().filter(|l| (from_ms..to_ms).contains(&l.0)).map(|l| l.1 as i32).sum();
        lost as f32 / (self.full(self.tenths(to_ms)) as f32).max(1.0)
    }

    /// You had less than half of it then.
    pub fn hurt(&self, t_ms: i64) -> bool {
        let t = self.tenths(t_ms);
        before(&self.own, t, 20).is_some_and(|v| v as i32 * 2 < self.full(t) as i32)
    }

    /// The lowest you were in this time.
    pub fn low(&self, from_ms: i64, to_ms: i64) -> Option<Low> {
        let (from, to) = (self.tenths(from_ms), self.tenths(to_ms));
        let full = Some(self.full(to)).filter(|f| *f > 0)?;
        // From when on a step counts: not while the bar fills after a gap.
        let since = |i: usize| match i.checked_sub(1).map(|j| self.own[j]) {
            Some((t, v)) if v >= 0 || self.own[i].0 - t < GONE => self.own[i].0,
            _ => self.own[i].0 + FILLS,
        };
        let mut fills = i32::MIN;
        let mut low: Option<(i32, i16)> = None;
        for (i, &(_, v)) in self.own.iter().enumerate() {
            let a = since(i).max(fills);
            if since(i) > self.own[i].0 {
                fills = since(i);
            }
            let b = self.own.get(i + 1).map_or(self.own[i].0 + 1, |n| n.0);
            let v = self.own[i..].iter().take_while(|n| n.0 < a.max(from) + HELD).map(|n| n.1).max().unwrap_or(v).max(v);
            if self.own[i].1 >= 0 && a.max(from) < b.min(to + 1) && low.is_none_or(|l| v < l.1) {
                low = Some((a.max(from), v));
            }
        }
        let (t, points) = low?;
        let still = before(&self.own, to, 20).is_some_and(|v| v - points <= full / 20);
        Some(Low { t_ms: self.from_ms + t as i64 * 100, points, percent: (points as i32 * 100 / full as i32) as i16, still })
    }
}

/// What a round's bars say about you going down.
pub struct Fall<'a> {
    h: &'a Health,
    /// Your bar was gone from here on (tenths since `Health::from_ms`).
    t: i32,
    /// Whose bar is which.
    plates: Vec<(&'a str, usize)>,
}

impl<'a> Fall<'a> {
    /// The death with its feed line at `t_ms`. None: your bar wasn't seen then.
    pub fn of(m: &'a crate::session::Match, t_ms: i64) -> Option<Fall<'a>> {
        let h = &m.health;
        let line = h.tenths(t_ms);
        let t = h.own.iter().rev().find(|x| x.1 < 0 && (line - 40..=line + 15).contains(&x.0))?.0;
        Some(Fall { h, t, plates: plates(m) })
    }

    /// A teammate's health when you fell, in percent: None when it isn't known,
    /// 0 when he was down.
    pub fn mate(&self, name: &str) -> Option<i16> {
        let l = &self.h.mates[self.plates.iter().find(|p| p.0 == name)?.1];
        Some(before(l, self.t, 20).unwrap_or(0))
    }

    /// When the fight you fell in began (ms). It goes back from hit to hit and
    /// `lines` of your team in the feed, until your team had come to rest.
    pub fn began(&self, lines: impl Iterator<Item = i64>) -> i64 {
        let h = self.h;
        let back = self.t - FIGHT_MAX;
        let hits = |l: &Line| l.windows(2).filter(|w| w[1].1 >= 0 && w[0].1 - w[1].1 >= HIT).map(|w| w[1].0).collect::<Vec<_>>();
        let mut signs: Vec<i32> = h.mates.iter().chain([&h.own]).flat_map(hits).chain(lines.map(|t| h.tenths(t))).filter(|t| (back..=self.t).contains(t)).collect();
        signs.sort_unstable();
        let full = h.full(self.t) as i32;
        let well = |t: i32| at(&h.own, t).is_some_and(|v| v as i32 * 100 >= full * WELL) && h.mates.iter().all(|l| at(l, t).is_none_or(|v| v as i32 >= WELL));
        let mut from = self.t;
        for t in signs.into_iter().rev() {
            if from - t > QUIET || from - t > CALM && (t..from).any(well) {
                break;
            }
            from = t;
        }
        h.from_ms + from as i64 * 100
    }
}

/// Whose bar is which: a teammate's went dark, yours still there, as the feed
/// said they were down. In 51 rounds nearly every line agrees.
pub(crate) fn plates(m: &crate::session::Match) -> Vec<(&str, usize)> {
    let h = &m.health;
    let mates = m.lobby.mates().map(|p| p.name.as_str());
    let went = |l: &Line, t: i32| {
        l.iter().enumerate().any(|(i, x)| x.1 < 0 && (t - LINE_LATE..=t + LINE_EARLY).contains(&x.0) && at(&h.own, x.0 + 4).is_some() && l.get(i + 1).is_none_or(|n| n.0 >= t + 30))
    };
    mates
        .filter_map(|name| {
            let falls: Vec<i32> = m.kills.iter().filter(|k| crate::moments::real_kill(k) && k.victim.as_deref() == Some(name)).map(|k| h.tenths(k.t_ms)).collect();
            let votes: Vec<usize> = h.mates.iter().map(|l| falls.iter().filter(|t| went(l, **t)).count()).collect();
            let most = *votes.iter().max().filter(|v| **v > 0)?;
            let mut it = votes.iter().enumerate().filter(|v| *v.1 == most).map(|v| v.0);
            it.next().filter(|_| it.next().is_none()).map(|i| (name, i))
        })
        .collect()
}

/// Into the report, round by round. A read that saw no bar at all (the
/// footage is gone) leaves what was known.
pub fn put(s: &mut crate::session::Session, seen: &[Seen]) {
    if seen.is_empty() {
        return;
    }
    let starts: Vec<i64> = s.matches.iter().map(|m| m.started_ms).collect();
    let ended = s.ended_ms;
    for (i, m) in s.matches.iter_mut().enumerate() {
        let end = m.ended_ms.or(ended).unwrap_or(i64::MAX).min(starts.get(i + 1).copied().unwrap_or(i64::MAX));
        m.health = Health::of(seen, m.started_ms, end);
    }
}

/// The steps of what was seen: (from, to, value), in order.
fn line(seen: impl Iterator<Item = (i64, i64, i32)>, start: i64, step: i32) -> Line {
    let mut runs: Vec<(i64, i64, i32)> = Vec::new();
    for r in seen {
        match runs.last_mut() {
            Some(p) if (p.2 - r.2).abs() < step && r.0 - p.1 <= BLINK_MS => p.1 = r.1,
            _ => runs.push(r),
        }
    }
    // One look alone that both its neighbours say isn't so.
    let odd = |i: usize| {
        let (Some(a), Some(b)) = (i.checked_sub(1).map(|j| runs[j]), runs.get(i + 1)) else { return false };
        let r = runs[i];
        r.0 == r.1 && r.0 - a.1 <= BLINK_MS && b.0 - r.1 <= BLINK_MS && (a.2 - b.2).abs() <= 3 && (r.2 - a.2).abs() > 3
    };
    let odd: Vec<bool> = (0..runs.len()).map(odd).collect();
    let mut out: Line = Vec::new();
    let mut last = i64::MIN / 2;
    let at = |t: i64| ((t - start) / 100) as i32;
    for (r, _) in runs.iter().zip(odd).filter(|r| !r.1) {
        if r.0 - last > BLINK_MS && !out.is_empty() {
            out.push((at(last) + 1, -1));
        }
        if out.last().is_none_or(|l| (l.1 as i32 - r.2).abs() >= step) {
            out.push((at(r.0), r.2 as i16));
        }
        last = r.1;
    }
    if !out.is_empty() {
        out.push((at(last) + 1, -1));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const DARK: (f32, f32, f32) = (30.0, 30.0, 30.0);
    const WHITE: (f32, f32, f32) = (232.0, 232.0, 232.0);
    const RED: (f32, f32, f32) = (186.0, 20.0, 66.0);
    const PINK: (f32, f32, f32) = (172.0, 80.0, 106.0);

    /// A bar as the game draws it: `parts` parts, filled up to `share`.
    fn bar(x0: usize, y0: usize, w: usize, h: usize, parts: usize, share: f32, fill: (f32, f32, f32)) -> impl Fn(usize, usize) -> Option<(f32, f32, f32)> {
        move |x, y| {
            let inside = (x0..x0 + w).contains(&x) && (y0..y0 + h).contains(&y);
            let part = w as f32 / parts as f32;
            let gap = (1..parts).any(|k| (x as f32 - x0 as f32 - k as f32 * part).abs() < 1.0);
            inside.then(|| if gap || (x - x0) as f32 >= share * w as f32 { DARK } else { fill })
        }
    }
    type Px = Box<dyn Fn(usize, usize) -> Option<(f32, f32, f32)>>;
    fn see(size: (usize, usize), back: (f32, f32, f32), things: Vec<Px>) -> Option<Look> {
        look(&HudLayout::default(), size.0, size.1, &|x, y| Some(things.iter().find_map(|t| t(x, y)).unwrap_or(back)))
    }
    fn own(parts: usize, share: f32, fill: (f32, f32, f32)) -> Px {
        Box::new(bar(68, 979, 380, 20, parts, share, fill))
    }
    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.012
    }

    /// A read stopped at 60 s goes on from 40 s: the same as one read in one go.
    #[test]
    fn a_stopped_read_leaves_no_hole() {
        let at = |t: i64| Look { own: if t < 50_000 { 1.0 } else { 0.4 }, max: Some(250), mates: [Some(if t < 30_000 { 0.5 } else { 0.9 }), None, None, None] };
        let read = |all: &mut Vec<Seen>, from: i64, to: i64| (from..to).step_by(EVERY_MS as usize).for_each(|t| note(all, t, &at(t)));
        let (mut whole, mut parts) = (Vec::new(), Vec::new());
        read(&mut whole, 0, 90_000);
        read(&mut parts, 0, 60_000);
        read(&mut parts, 40_000, 90_000);
        assert_eq!(Health::of(&parts, 0, 90_000), Health::of(&whole, 0, 90_000));
    }

    #[test]
    fn your_bar_and_your_teammates() {
        let mate = |y, parts, share| Box::new(bar(104, y, 166, 10, parts, share, WHITE)) as Px;
        let l = see((1920, 1080), (90.0, 90.0, 90.0), vec![own(10, 0.808, WHITE), mate(871, 13, 1.0), mate(807, 7, 0.4)]).unwrap();
        assert!(near(l.own, 0.808) && l.max == Some(250), "{l:?}");
        assert!(near(l.mates[0].unwrap(), 1.0) && near(l.mates[1].unwrap(), 0.4) && l.mates[2..] == [None, None], "{l:?}");
        // Light and Heavy.
        assert_eq!([7, 13].map(|p| see((1920, 1080), DARK, vec![own(p, 0.6, WHITE)]).unwrap().max), [Some(175), Some(325)]);
    }

    /// Low it is red, and of so little left the full health can't be told.
    #[test]
    fn nearly_down() {
        let l = see((1920, 1080), (60.0, 40.0, 42.0), vec![own(10, 0.06, RED)]).unwrap();
        assert!(near(l.own, 0.06) && l.max.is_none(), "{l:?}");
    }

    /// What was just lost is pink, and a part of it jumps off white.
    #[test]
    fn a_hit() {
        let flying: Px = Box::new(|x, y| ((190..216).contains(&x) && (975..1003).contains(&y)).then_some(WHITE));
        let lost: Px = Box::new(|x, y| ((182..260).contains(&x) && (979..999).contains(&y)).then_some(PINK));
        let l = see((1920, 1080), DARK, vec![flying, lost, own(10, 0.3, WHITE)]).unwrap();
        assert!(near(l.own, 0.3), "{l:?}");
    }

    /// Watching a teammate: his bar is smaller, and higher up.
    #[test]
    fn not_a_teammates_you_watch() {
        assert_eq!(see((1920, 1080), DARK, vec![Box::new(bar(48, 917, 303, 20, 10, 0.8, WHITE))]), None);
    }

    /// Nothing there, or a wall as white as the bar.
    #[test]
    fn nothing_plainly_there() {
        assert_eq!(see((1920, 1080), DARK, vec![]), None);
        assert_eq!(see((1920, 1080), WHITE, vec![own(10, 0.5, WHITE)]), None);
        // White, as high as a bar, but nothing dark where the rest of it would be.
        assert_eq!(see((1920, 1080), (180.0, 180.0, 180.0), vec![Box::new(|x, y| ((68..200).contains(&x) && (979..999).contains(&y)).then_some(WHITE))]), None);
    }

    fn look_of(own: f32, max: Option<u16>, mate: Option<f32>) -> Look {
        Look { own, max, mates: [mate, None, None, None] }
    }

    /// Your bar with what a small video leaves of it: rows of two lengths
    /// (Galaxy Estates 2026-12-22, 61 of 250 at 1280 x 720).
    #[test]
    fn a_bar_with_worn_edges() {
        // (row, from, length), the line after the first part wide in the top ones.
        let bar: Px = Box::new(|x, y| {
            let (from, gap) = match y {
                652..=653 => (48, 68..72),
                654..=663 => (46, 0..0),
                664..=665 => (48, 0..0),
                _ => return None,
            };
            ((from..106).contains(&x) && !gap.contains(&x)).then_some(RED)
        });
        let l = see((1280, 720), DARK, vec![bar]).unwrap();
        assert!((l.own - 0.24).abs() < 0.012, "{l:?}");
    }

    /// The "1" of the number above a bar that can't be made out. Low health is
    /// red, never white.
    #[test]
    fn a_digit_is_no_health() {
        let digit = || Box::new(|x: usize, y: usize| ((90..103).contains(&x) && (950..970).contains(&y)).then_some(WHITE)) as Px;
        assert_eq!(see((1920, 1080), DARK, vec![digit()]), None);
        // And doesn't hide the bar (Kyoto 2026-12-23, 60 of 250).
        assert!(near(see((1920, 1080), DARK, vec![digit(), own(10, 0.24, RED)]).unwrap().own, 0.24));
    }

    /// The bar filling up after a revive is no low health.
    #[test]
    fn how_low_it_got() {
        let h = |own: &[(i32, i16)]| Health { from_ms: 1_000, own: own.into(), mates: vec![] };
        let hit = h(&[(0, 250), (50, 14), (120, 90), (200, 250)]);
        assert_eq!(hit.low(4_000, 11_000), Some(Low { t_ms: 6_000, points: 14, percent: 5, still: true }));
        assert_eq!(hit.low(4_000, 19_000).map(|l| (l.points, l.still)), Some((14, false)));
        assert_eq!(hit.low(15_000, 19_000).map(|l| l.points), Some(90));
        assert_eq!([3_000, 7_000, 14_000, 22_000].map(|t| hit.hurt(t)), [false, true, true, false]);
        let up = h(&[(0, 250), (50, 14), (60, -1), (160, 20), (163, 80), (168, 125), (400, 250)]);
        assert_eq!(up.low(15_000, 30_000).map(|l| l.points), Some(125));
        // A hit still flashing over it: 41 for a moment, then 47 (2026-12-03).
        let flash = h(&[(0, 107), (50, 41), (52, 47), (56, 45), (62, 47), (200, 60)]);
        assert_eq!(flash.low(4_000, 11_000).map(|l| l.points), Some(45));
        assert_eq!(h(&[]).low(0, 9_000), None);
    }

    #[test]
    fn through_a_round() {
        let mut seen = Vec::new();
        let mut t = 10_000;
        let mut put = |n: usize, l: Option<Look>| {
            for _ in 0..n {
                if let Some(l) = &l {
                    note(&mut seen, t, l);
                }
                t += 100;
            }
        };
        put(20, Some(look_of(1.0, Some(250), Some(1.0))));
        put(5, Some(look_of(0.4, Some(250), Some(1.0))));
        // One frame that says otherwise, and a shake.
        put(1, Some(look_of(0.9, Some(250), Some(1.0))));
        put(3, None);
        put(5, Some(look_of(0.4, Some(250), None)));
        put(5, Some(look_of(0.04, None, None)));
        // Down.
        put(50, None);
        put(3, Some(look_of(1.0, Some(175), Some(0.5))));
        assert_eq!(seen.len(), 6);
        let h = Health::of(&seen, 10_000, 100_000);
        assert_eq!(h.own, [(0, 250), (20, 100), (34, 10), (39, -1), (89, 175), (92, -1)]);
        assert_eq!(h.mates, vec![vec![(0, 100), (26, -1), (89, 50), (92, -1)]]);
        assert!(Health::of(&seen, 100_000, 200_000).is_empty());
        let json = serde_json::to_string(&h).unwrap();
        assert_eq!(json, r#"{"from_ms":10000,"own":"0 250,20 100,34 10,39 -,89 175,92 -","mates":["0 100,26 -,89 50,92 -"]}"#);
        assert_eq!(serde_json::from_str::<Health>(&json).unwrap(), h);
        // The report split in two, and joined again.
        let mut a = Health::of(&seen, 10_000, 15_000);
        a.extend(Health::of(&seen, 15_000, 100_000));
        assert_eq!(a, h);
        // A read that stopped, and went on from a little before.
        let again: Vec<Seen> = seen.iter().chain(&seen[2..]).cloned().collect();
        assert_eq!(Health::of(&again, 10_000, 100_000), h);
    }
}
