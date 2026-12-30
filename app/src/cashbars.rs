//! The bars under the cash list, top left: every team's cashout as it runs, how
//! far it is, and whether somebody is stealing it at this moment.
//!
//! A team's bar begins with its cash in the team's colour. A cashout it has
//! running stands behind that in yellow, filling up what is left of an outline.
//! While anybody of another team is at the station, the yellow turns red and
//! back once a second, whoever has the cashout and whoever steals it. The red is
//! always the same: who steals isn't told until the cashout is theirs.
//!
//! Colours only, no text: looked at in frames the reader has decoded anyway.

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::align::FrameView;
use crate::layout::Geometry;

/// How often the list is looked at. The red is up for half of each second.
pub const EVERY_MS: i64 = 95;

/// Where to look, at 1920 x 1080: the bars begin at 134 and sway with the HUD.
const X: (f32, f32) = (84.0, 330.0);
const Y: (f32, f32) = (24.0, 306.0);
/// Where a bar can begin: at 134, swaying.
const START: (f32, f32) = (114.0, 164.0);
/// A bar's height, and that of the badge beside it.
const BAR_H: f32 = 10.0;
const BADGE_W: f32 = 38.0;
const BADGE_H: f32 = 40.0;

pub const TEAMS: [&str; 4] = ["blue", "orange", "pink", "purple"];

/// What a cashout's bar looks like at one moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    Yellow,
    /// On its way from one to the other.
    Between,
    Red,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bar {
    /// `TEAMS`.
    pub team: u8,
    pub tone: Tone,
    /// How much of the cashout is done, in thousandths; None: its end wasn't seen.
    pub done: Option<u16>,
}

/// One look at the list.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Look {
    /// Teams whose row is plainly there, one bit each (`TEAMS`).
    pub seen: u8,
    pub bars: Vec<Bar>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ink {
    Team(u8),
    /// The badge of a team that is wiped out.
    DimTeam(u8),
    /// A light runs along a team's cash now and then.
    White,
    Yellow,
    /// A team's colour, yellow, red and what is between the two, in the light
    /// that runs along some bars.
    PaleTeam(u8),
    Pale,
    PaleBetween,
    PaleRed,
    Between,
    Red,
    /// The part of a cashout still to come: the scene seen through dim yellow,
    /// or through dim red.
    ToCome,
    RedToCome,
    Other,
}

/// A pixel as the video has it is a brightness and two colour values. What the
/// two alone say, worked out once for each pair: the hue in degrees, and how far
/// the most and the least of red, green and blue are from the brightness.
#[derive(Clone, Copy)]
struct Hue {
    hue: i32,
    hi: f32,
    lo: f32,
}

fn hues() -> &'static [Hue] {
    static S: OnceLock<Vec<Hue>> = OnceLock::new();
    S.get_or_init(|| {
        (0..=u16::MAX)
            .map(|i| {
                let (r, g, b) = crate::align::yuv_rgb(0, (i >> 8) as u8, i as u8);
                let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
                let d = (hi - lo).max(1.0);
                let hue = if hi == r { 60.0 * ((g - b) / d).rem_euclid(6.0) } else if hi == g { 60.0 * ((b - r) / d + 2.0) } else { 60.0 * ((r - g) / d + 4.0) };
                Hue { hue: hue as i32, hi, lo }
            })
            .collect()
    })
}

fn team_of(hue: i32) -> Option<u8> {
    match hue {
        186..=205 => Some(0),
        258..=280 => Some(3),
        306..=328 => Some(2),
        _ => None,
    }
}

fn ink(y: u8, h: Hue) -> Ink {
    let (hi, lo) = (y as f32 + h.hi, y as f32 + h.lo);
    if hi < 60.0 {
        return Ink::Other;
    }
    // At least so much colour.
    let sat = |s: f32| hi - lo >= s * hi;
    if hi >= 140.0 && sat(0.55) {
        match h.hue {
            186..=205 => return Ink::Team(0),
            258..=280 => return Ink::Team(3),
            306..=328 => return Ink::Team(2),
            20..=37 if sat(0.72) => return Ink::Team(1),
            44..=72 if hi >= 170.0 => return Ink::Yellow,
            0..=43 => return Ink::Between,
            333..=360 => return if sat(0.68) { Ink::Red } else { Ink::Between },
            _ => {}
        }
    }
    if hi >= 185.0 && lo >= 130.0 {
        return match h.hue {
            44..=75 if sat(0.22) => Ink::Pale,
            16..=43 if sat(0.22) => Ink::PaleBetween,
            0..=15 | 345..=360 if sat(0.22) => Ink::PaleRed,
            _ => team_of(h.hue).filter(|_| sat(0.3)).map_or(Ink::White, Ink::PaleTeam),
        };
    }
    if hi >= 185.0 && lo >= 100.0 && let Some(t) = team_of(h.hue).filter(|_| sat(0.3)) {
        return Ink::PaleTeam(t);
    }
    if hi < 140.0 && sat(0.45) && let Some(t) = team_of(h.hue).or((206..=215).contains(&h.hue).then_some(0)).or((h.hue >= 14 && h.hue <= 37 && sat(0.6)).then_some(1)) {
        return Ink::DimTeam(t);
    }
    match h.hue {
        40..=80 if sat(0.18) => Ink::ToCome,
        0..=12 | 330..=360 if sat(0.45) => Ink::RedToCome,
        _ => Ink::Other,
    }
}

/// The list as one frame shows it.
pub(crate) fn look(f: &FrameView) -> Look {
    let hues = hues();
    look_at(&f.layout, f.w, f.h, |x, y| f.corner_yuv(x, y).map_or(Ink::Other, |(y, u, v)| ink(y, hues[(u as usize) << 8 | v as usize])))
}

fn look_at(layout: &crate::layout::HudLayout, w: usize, h: usize, ink: impl Fn(usize, usize) -> Ink) -> Look {
    let g = Geometry::new(&crate::layout::for_frame(*layout, w as u32, h as u32), w as u32, h as u32);
    let at = |x: f32, y: f32| {
        let p = g.point([x / 1920.0, y / 1080.0], Some([0.0, 0.0]));
        (p[0] * w as f32, p[1] * h as f32)
    };
    // Every second pixel of a 1080p frame, and no finer on a larger one.
    let n = ((X.1 - X.0) / 2.0) as usize;
    let cols: Vec<usize> = (0..n).map(|i| at(X.0 + 2.0 * i as f32, 0.0).0.round() as usize).collect();
    let mut line = vec![Ink::Other; n];
    let mut badges = [0u8; 4];
    let mut last_badge = None::<(u8, usize, f32)>;
    let mut open: Vec<Group> = Vec::new();
    let mut bars: Vec<Group> = Vec::new();
    let mut y = Y.0;
    while y <= Y.1 {
        let py = at(0.0, y).1.round() as usize;
        for (i, &x) in cols.iter().enumerate() {
            line[i] = ink(x, py);
        }
        if let Some((t, end)) = badge(&line) {
            badges[t as usize] += 1;
            last_badge = Some((t, end, y));
        } else if let Some((t, end)) = dim_badge(&line) {
            last_badge = Some((t, end, y));
        }
        // Without cash of its own the badge beside it tells whose it is.
        let found = match running(&line) {
            Some(r) => r.team.map(|t| (t, r)),
            None => last_badge.filter(|b| y - b.2 <= BADGE_H).and_then(|(t, end, _)| Some((t, nameless(&line, end)?))),
        };
        // Goes on with the line above, or is the first of another.
        match (found, open.last_mut()) {
            (Some((team, r)), Some(o)) if o.team == team && o.from.abs_diff(r.from) <= 2 => o.add(&r),
            (Some((team, r)), _) => {
                bars.append(&mut open);
                open.push(Group::of(team, &r));
            }
            (None, _) => bars.append(&mut open),
        }
        y += 2.0;
    }
    bars.append(&mut open);
    let mut out = Look::default();
    for (t, n) in badges.iter().enumerate() {
        out.seen |= ((*n >= 3) as u8) << t;
    }
    let high = (BAR_H / 2.0) as usize;
    for b in bars.iter().filter(|b| (high - 2..=high + 2).contains(&b.lines) && b.sure > 0) {
        out.seen |= 1 << b.team;
        out.bars.push(b.bar());
    }
    // Two of one team: something else is among them. A tone on its way is the
    // likelier one to be scenery.
    let all = out.bars.clone();
    let sure = |b: &Bar| b.tone != Tone::Between;
    out.bars.retain(|b| all.iter().filter(|o| o.team == b.team && (sure(o) || !sure(b))).count() == 1);
    out
}

/// The cashout's part of a bar on one line of the picture.
struct Running {
    /// None: there is nothing of the team's own cash (`nameless`).
    team: Option<u8>,
    from: usize,
    long: usize,
    to_come: usize,
    tone: Tone,
    /// Not only a few pixels.
    sure: bool,
}

/// A team's badge ends in this line, or its whole edge lies in it.
fn badge(line: &[Ink]) -> Option<(u8, usize)> {
    let last = ((160.0 - X.0) / 2.0) as usize;
    let (mut from, mut team) = (0, None);
    for (i, &k) in line[..last].iter().enumerate() {
        let now = if let Ink::Team(t) = k { Some(t) } else { None };
        if now != team {
            (from, team) = (i, now);
        }
        // The own one is twice as wide.
        if team.is_some() && i + 1 - from >= (BADGE_W * 0.36) as usize {
            let end = line[i..].iter().take_while(|&&x| x == k).count() + i;
            return ((108.0 - X.0) as usize / 2..last).contains(&end).then_some((team?, end));
        }
    }
    None
}

/// The same for a team that is wiped out: its badge is dark, with a number on it.
fn dim_badge(line: &[Ink]) -> Option<(u8, usize)> {
    let last = ((132.0 - X.0) / 2.0) as usize;
    let team = |i: usize| if let Ink::DimTeam(t) = line[i] { Some(t) } else { None };
    let end = (last - 4..=last).rev().find(|&i| team(i).is_some())? + 1;
    let t = team(end - 1)?;
    let wide = (BADGE_W / 2.0) as usize;
    let of_it = (end - wide..end).filter(|&i| team(i) == Some(t)).count();
    (of_it * 10 >= wide * 7 && line[end..end + 3].iter().all(|k| !matches!(k, Ink::DimTeam(_)))).then_some((t, end))
}

/// An outline is at least this long, in every second pixel.
const OUTLINE: usize = 8;

/// How far an outline of this colour goes from here on, a pixel of the scene
/// showing through now and then.
fn outline(line: &[Ink], colour: Ink) -> usize {
    let (mut long, mut other) = (0, 0);
    for (i, &k) in line.iter().enumerate() {
        other = if k == colour { 0 } else { other + 1 };
        if other > 2 {
            break;
        }
        if other == 0 {
            long = i + 1;
        }
    }
    let of_it = line[..long].iter().filter(|&&k| k == colour).count();
    if of_it * 4 >= long * 3 { long } else { 0 }
}

fn running(line: &[Ink]) -> Option<Running> {
    let tone = |k: Ink, lit: bool| match k {
        Ink::Pale if lit => Some(Tone::Yellow),
        Ink::PaleBetween if lit => Some(Tone::Between),
        Ink::PaleRed if lit => Some(Tone::Red),
        Ink::Yellow => Some(Tone::Yellow),
        Ink::Red => Some(Tone::Red),
        Ink::Between => Some(Tone::Between),
        // Orange on its way to red, behind another team's cash.
        Ink::Team(1) => Some(Tone::Between),
        _ => None,
    };
    let first = ((108.0 - X.0) / 2.0) as usize;
    let mut i = first;
    let mut weak = None;
    while i < line.len() {
        // The team's cash, some of it maybe lit.
        let Some(start) = (i..line.len()).find(|&i| matches!(line[i], Ink::Team(_) | Ink::PaleTeam(_) | Ink::White)) else { break };
        let mut end = start;
        let (mut team, mut pale, mut lit) = (None, None, false);
        while end < line.len() {
            match line[end] {
                Ink::Team(t) if team.is_none_or(|x| x == t) => team = Some(t),
                Ink::White => lit = true,
                Ink::PaleTeam(t) if pale.is_none_or(|x| x == t) => (pale, lit) = (Some(t), true),
                // Where a team's colour turns into white.
                Ink::Other if pale.is_some() && line.get(end + 1) == Some(&Ink::White) => {}
                _ => break,
            }
            end += 1;
        }
        // The badge, or something of the scene.
        if !(START.0..=START.1).contains(&(X.0 + 2.0 * start as f32)) {
            i = end.max(start + 1);
            continue;
        }
        // Where the two meet the colours run into each other.
        let Some(from) = (end..(end + 3).min(line.len())).find(|&k| tone(line[k], lit).is_some() || line[k] == Ink::RedToCome && outline(&line[k..], Ink::RedToCome) >= OUTLINE) else {
            i = end.max(start + 1);
            continue;
        };
        let mut count = [0usize; 3];
        let mut k = from;
        while k < line.len() && let Some(t) = tone(line[k], lit) {
            count[t as usize] += 1;
            k += 1;
        }
        let long = k - from;
        // Lit all along, or a team with no cash yet: the badge tells whose it is.
        let team = team.or(pale).or_else(|| line[..start].iter().rev().skip_while(|k| **k == Ink::Other).find_map(|k| if let Ink::Team(t) = k { Some(*t) } else { None }));
        // It begins right beside the badge, wherever the list sways to.
        let [olive, red] = [Ink::ToCome, Ink::RedToCome].map(|i| outline(&line[k..], i));
        // One that has just begun is hardly there itself: its outline is, plainest
        // in the bar's first and last line.
        if team.is_some() {
            let sure = long >= 3 || olive >= OUTLINE || red >= OUTLINE;
            let most = (0..3).max_by_key(|&t| count[t]).unwrap_or(0);
            let tone = match [Tone::Yellow, Tone::Between, Tone::Red][most] {
                // Of a few pixels, half are blurred into what is beside them.
                _ if long == 0 => Tone::Red,
                _ if long < 6 && olive.max(red) >= OUTLINE => if red > olive { Tone::Red } else { Tone::Yellow },
                Tone::Between if long < 6 && count[2] > 0 => Tone::Red,
                Tone::Between if long < 6 && count[0] > 0 => Tone::Yellow,
                t => t,
            };
            let found = Some(Running { team, from, long, to_come: olive.max(red), tone, sure });
            if sure {
                return found;
            }
            // As short is the blurred edge of a badge, with the bar beside it.
            weak = weak.or(found);
        }
        i = k.max(start + 1);
    }
    weak
}

/// A team without any cash yet has only the cashout's bar, right beside the badge
/// that ends at `badge`.
fn nameless(line: &[Ink], badge: usize) -> Option<Running> {
    let tone = |k: Ink| match k {
        Ink::Yellow => Some(Tone::Yellow),
        Ink::Between | Ink::Team(1) => Some(Tone::Between),
        Ink::Red => Some(Tone::Red),
        _ => None,
    };
    let still = |k: Ink| matches!(k, Ink::ToCome | Ink::RedToCome);
    let from = (badge + 1..=badge + 4).find(|&i| tone(line[i]).is_some() || still(line[i]))?;
    if line[from - 1] != Ink::Other {
        return None;
    }
    // Its first pixels are blurred.
    let plain = |i: &usize| tone(line[*i]).is_some_and(|t| t != Tone::Between);
    let done = (from..from + 4).find(plain).unwrap_or(from);
    let first = tone(line[done]);
    let long = line[done..].iter().take_while(|&&k| first.is_some() && tone(k) == first).count();
    let [olive, red] = [Ink::ToCome, Ink::RedToCome].map(|i| outline(&line[done + long..], i));
    let tone = match first {
        Some(t) if long >= 3 && t != Tone::Between => t,
        _ if olive.max(red) < OUTLINE => return None,
        _ if red > olive => Tone::Red,
        _ => Tone::Yellow,
    };
    Some(Running { team: None, from, long, to_come: olive.max(red), tone, sure: true })
}

/// Lines of one bar, right under each other.
struct Group {
    team: u8,
    from: usize,
    lines: usize,
    sure: usize,
    tones: [usize; 3],
    parts: Vec<(usize, usize)>,
}

impl Group {
    fn of(team: u8, r: &Running) -> Self {
        let mut g = Self { team, from: r.from, lines: 0, sure: 0, tones: [0; 3], parts: Vec::new() };
        g.add(r);
        g
    }
    fn add(&mut self, r: &Running) {
        self.lines += 1;
        self.sure += r.sure as usize;
        self.tones[r.tone as usize] += 1;
        self.parts.push((r.long, r.to_come));
    }
    fn bar(&self) -> Bar {
        let most = (0..3).max_by_key(|&t| self.tones[t]).unwrap_or(0);
        let mut parts = self.parts.clone();
        parts.sort_by_key(|p| p.0);
        let (long, _) = parts[parts.len() / 2];
        parts.sort_by_key(|p| p.1);
        let (_, rest) = parts[parts.len() / 2];
        Bar { team: self.team, tone: [Tone::Yellow, Tone::Between, Tone::Red][most], done: (rest > 0 && long >= 3).then(|| (long * 1000 / (long + rest)) as u16) }
    }
}

impl Look {
    /// The same in 12 bits, without how far each is: 4 for the rows, 2 for each bar.
    fn code(&self) -> u16 {
        self.bars.iter().fold(self.seen as u16 & 15, |c, b| c | (b.tone as u16 + 1) << (4 + 2 * b.team))
    }

    fn of_code(c: u16) -> Self {
        let tone = |t: u8| [None, Some(Tone::Yellow), Some(Tone::Between), Some(Tone::Red)][(c >> (4 + 2 * t) & 3) as usize];
        Self { seen: (c & 15) as u8, bars: (0..4).filter_map(|t| Some(Bar { team: t, tone: tone(t)?, done: None })).collect() }
    }
}

/// Looks in a row that were all the same: the first's time, the last's, how many,
/// and what they showed (`Look::code`).
pub type Same = (i64, i64, u16, u16);

/// Looks this far apart follow each other.
const NEXT_MS: std::ops::RangeInclusive<i64> = 60..=160;

/// Notes a look at time `t`.
pub fn note(notes: &mut Vec<Same>, t: i64, look: &Look) {
    let code = look.code();
    match notes.last_mut() {
        Some(l) if l.3 == code && l.2 < u16::MAX && NEXT_MS.contains(&(t - l.1)) => (l.1, l.2) = (t, l.2 + 1),
        _ => notes.push((t, t, 1, code)),
    }
}

/// Every try at stealing a cashout in a game's notes. A read that was stopped and went
/// on looked at some of the footage twice: that counts once.
pub fn of_notes(notes: &[Same]) -> Vec<Try> {
    let mut looks: Vec<(i64, Look)> = Vec::new();
    for &(from, to, n, code) in notes {
        let apart = |k: u16| if n > 1 { (to - from) * k as i64 / (n as i64 - 1) } else { 0 };
        looks.extend((0..n).map(|k| (from + apart(k), Look::of_code(code))));
    }
    looks.sort_by_key(|l| l.0);
    let mut last = i64::MIN / 2;
    looks.retain(|l| {
        let new = l.0 - last >= *NEXT_MS.start();
        if new {
            last = l.0;
        }
        new
    });
    tries(&looks)
}

/// How a try at stealing a cashout ended.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum End {
    /// Another team has the cashout now (`Try::by`).
    Stolen,
    /// They let go, or were made to: the team still has it.
    Stopped,
    /// The cashout ended in the middle of it and was paid to its team.
    Paid,
    #[default]
    Unknown,
}

/// Somebody at a team's running cashout, stealing it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Try {
    /// Whose cashout it is (the colour slot, `crate::lobby`).
    pub team: String,
    /// Who got it; while they try it isn't on screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    pub from_ms: i64,
    pub to_ms: i64,
    pub end: End,
    /// How often the bar was seen turning red.
    pub reds: u16,
}

/// The first red comes this long after they began, the last goes this long
/// before the bar is all yellow again.
const RED_AFTER_MS: i64 = 650;
const RED_FADES_MS: i64 = 250;
/// Yellow for so long: nobody is at it any more. Between two reds it is 0.6 s.
const CALM_MS: i64 = 1_050;
/// The yellow in between can be missed once.
const UNSEEN_YELLOW_MS: i64 = 1_600;
/// Longer between two looks and something was in front of it.
const SEEN_AGAIN_MS: i64 = 300;
/// Nothing seen of the bar for so long: what comes then is another try.
const HIDDEN_MS: i64 = 3_000;
/// One red is a flash of something else, or somebody walking by.
const REDS: u16 = 2;
/// They come a second apart, each for a third of one: in a red or orange scene
/// the bar may look red too, but not in time.
const BEAT_MS: std::ops::RangeInclusive<i64> = 850..=1_150;
const RED_MS: i64 = 650;
/// A stolen cashout is in the other team's row within this of the last red.
const HANDED_MS: i64 = 2_300;
/// A steal takes 7 s, in the final and in Quick Cash 6 (thefinals.wiki): after
/// so much of it the other team's new bar is this cashout, not one it started.
const NEARLY_MS: i64 = 4_800;

const SHORTEST_MS: i64 = 2_500;

/// One team's bar through a round.
struct Row<'a> {
    looks: &'a [(i64, Look)],
    team: u8,
    /// How long one look stands for.
    each_ms: i64,
}

impl Row<'_> {
    fn bar(&self, i: usize) -> Option<Bar> {
        self.looks[i].1.bars.iter().find(|b| b.team == self.team).copied()
    }
    fn tone(&self, i: usize) -> Option<Tone> {
        self.bar(i).map(|b| b.tone)
    }
    /// For so long, in ms, it was seen yellow between two times.
    fn yellow(&self, from: i64, to: i64) -> i64 {
        let i = self.looks.partition_point(|l| l.0 < from);
        self.looks[i..].iter().take_while(|l| l.0 <= to).filter(|l| l.1.bars.iter().any(|b| b.team == self.team && b.tone == Tone::Yellow)).count() as i64 * self.each_ms
    }
}

/// Whether two of the reds came in time: one seen as long as it is up and one
/// more, or both for a while; with one or two not seen between them, both as long
/// as they are up. `reds`: when each was first and last seen.
fn in_time(reds: &[(i64, i64)], each_ms: i64) -> bool {
    let long = |r: &(i64, i64)| (r.1 - r.0) / each_ms + 1;
    let fits = |r: &(i64, i64)| r.1 - r.0 <= RED_MS;
    let beat = |a: &(i64, i64), b: &(i64, i64)| {
        let apart = b.0 - a.0;
        let unseen = (1..=2).any(|n| BEAT_MS.contains(&(apart - n * 1_000)));
        BEAT_MS.contains(&apart) && (long(a) >= 3 || long(a) >= 2 && long(b) >= 2) || unseen && long(a) >= 3 && long(b) >= 3
    };
    reds.iter().enumerate().any(|(i, a)| fits(a) && reds[i + 1..].iter().any(|b| fits(b) && beat(a, b)))
}

/// Whether a red is where the steal's next ones come, going by those before it.
fn on_beat(before: &[(i64, i64)], red: (i64, i64), each_ms: i64) -> bool {
    before.iter().filter(|a| a.1 - a.0 <= RED_MS && a.1 - a.0 >= each_ms / 2).any(|a| (1..=4).any(|n| red.0 - a.0 >= n * 1_000 - 150 && red.1 - a.0 <= n * 1_000 + 500))
}

/// Every try at stealing a cashout in the looks of a round, in order of time.
pub fn tries(looks: &[(i64, Look)]) -> Vec<Try> {
    // With each: when it ended for a team that still has a bar.
    let mut out: Vec<(Try, Option<i64>)> = Vec::new();
    let mut gaps: Vec<i64> = looks.windows(2).map(|w| w[1].0 - w[0].0).collect();
    gaps.sort_unstable();
    let each_ms = gaps.get(gaps.len() / 2).copied().unwrap_or(EVERY_MS);
    for team in 0..4u8 {
        let row = Row { looks, team, each_ms };
        // Reds in a row, with how many there were: (first, last, count).
        let mut runs: Vec<(i64, i64, u16)> = Vec::new();
        // Each red alone: (first seen, last).
        let mut each: Vec<(i64, i64)> = Vec::new();
        // Yellow for so long, as far as the bar was on screen.
        let (mut calm, mut last_seen, mut was_red) = (0, i64::MIN / 2, false);
        let mut last_yellow = i64::MIN / 2;
        for i in 0..looks.len() {
            let t = looks[i].0;
            match row.tone(i) {
                // Between two reds it is yellow. With none, the row has no cashout
                // (any more), and the red is the scene's.
                Some(Tone::Red) if t - last_yellow > UNSEEN_YELLOW_MS => {}
                Some(Tone::Red) => {
                    match each.last_mut() {
                        Some(e) if t - e.1 <= SEEN_AGAIN_MS => e.1 = t,
                        _ => each.push((t, t)),
                    }
                    let goes_on = runs.last().is_some_and(|r| t - last_seen <= HIDDEN_MS && calm <= CALM_MS && t - r.1 <= HIDDEN_MS + CALM_MS);
                    if goes_on {
                        let r = runs.last_mut().expect("just asked");
                        r.2 += (t - r.1 > 350) as u16;
                        r.1 = t;
                    } else {
                        runs.push((t, t, 1));
                    }
                    (calm, was_red) = (0, true);
                    last_seen = t;
                }
                Some(Tone::Yellow) => {
                    if !was_red {
                        calm += (t - last_seen).min(SEEN_AGAIN_MS);
                    }
                    was_red = false;
                    (last_seen, last_yellow) = (t, t);
                }
                _ => {}
            }
        }
        for (first, mut last, mut reds) in runs {
            let mut of: Vec<_> = each.iter().copied().filter(|e| (first..=last).contains(&e.0)).collect();
            if reds < REDS || !in_time(&of, each_ms) {
                continue;
            }
            // Red once more, but not when it was due: they had let go, that is the scene.
            while of.len() > 2 && !on_beat(&of[..of.len() - 1], of[of.len() - 1], each_ms) {
                of.pop();
                (last, reds) = (of[of.len() - 1].1, reds - 1);
            }
            // Between the reds the cashout is yellow. If not, it is something else red,
            // like the edge of the screen as you're nearly down.
            // Two or three could be chance, so there the yellow has to be plain.
            if row.yellow(first - 6_000, last + 3_000) < 380.max(190 * reds as i64) || reds <= 3 && row.yellow(first - 1_000, last) < 200 * reds as i64 {
                continue;
            }
            let from_ms = first - RED_AFTER_MS;
            // When its bar was there for the last time. A red long after the last
            // yellow is the scene's: it went between two reds, or at the last one.
            let i = looks.partition_point(|l| l.0 <= last + HANDED_MS);
            let there = (0..i).rev().find(|&i| row.tone(i) == Some(Tone::Yellow) && row.yellow(looks[i].0 - 700, looks[i].0) >= 280).map_or(last, |i| looks[i].0);
            let gone_ms = if there < last { last.min(there + 1_000) } else { there };
            let last = last.min(gone_ms);
            let stays = row.yellow(last + HANDED_MS - 500, last + HANDED_MS + 1_600) >= 380;
            // A team whose bar comes up now, and wasn't there before. It begins yellow:
            // a red behind a team's cash is the scene's.
            let by = (0..4u8).filter(|&o| o != team).filter_map(|o| {
                let other = Row { looks, team: o, each_ms };
                let i = looks.partition_point(|l| l.0 <= last - 300 - UNSEEN_YELLOW_MS);
                let came = looks[i..].iter().take_while(|l| l.0 <= last + HANDED_MS).find(|l| l.1.bars.iter().any(|b| b.team == o && b.tone == Tone::Yellow))?.0;
                let there = other.yellow(came, came + 2_500);
                (other.yellow(came - 2_500, came - 1) <= each_ms && there >= 280).then_some((there, o, came))
            });
            let by = if stays {
                // It may have had two, and still has one: then the other is plain.
                by.filter(|(there, _, came)| *there >= 1_400 && last - from_ms >= NEARLY_MS && came.abs_diff(last) <= 1_000).min_by_key(|b| b.2)
            } else {
                // One that stays, before one that was there for a moment (a cashout
                // paid out right after it was stolen); then the one that came as
                // the other went.
                by.min_by_key(|(there, _, came)| (*there < 750, came.abs_diff(gone_ms)))
            };
            let by = by.map(|(_, o, came)| (o, came));
            // Plain yellow right before it, so its start was seen: then it takes its time.
            let least_ms = if row.yellow(from_ms - 1_500, from_ms) >= 1_000 { NEARLY_MS } else { SHORTEST_MS };
            let (end, by, to_ms) = match by {
                // Too short for a whole one, even with its start hidden.
                Some((_, came)) if came - from_ms < least_ms => (End::Unknown, None, last + RED_FADES_MS),
                Some((o, came)) => (End::Stolen, Some(TEAMS[o as usize].to_string()), came),
                _ if stays => (End::Stopped, None, last + RED_FADES_MS),
                // The list is there and the bar isn't.
                _ if gone(looks, team, last, each_ms) => (End::Paid, None, last + RED_FADES_MS),
                _ => (End::Unknown, None, last + RED_FADES_MS),
            };
            out.push((Try { team: TEAMS[team as usize].into(), by, from_ms, to_ms, end, reds }, stays.then_some(last + RED_FADES_MS)));
        }
    }
    // Two were being stolen at once: the team that lost its bar lost the cashout.
    let lost: Vec<_> = out.iter().filter(|(t, stays)| t.end == End::Stolen && stays.is_none()).map(|(t, _)| (t.by.clone(), t.to_ms)).collect();
    for (t, stays) in &mut out {
        if t.end == End::Stolen && let Some(to) = *stays && lost.iter().any(|l| l.0 == t.by && l.1.abs_diff(t.to_ms) <= 1_000) {
            (t.end, t.by, t.to_ms) = (End::Stopped, None, to);
        }
    }
    let mut out: Vec<_> = out.into_iter().map(|(t, _)| t).collect();
    // One new bar is one stolen cashout: the one that flashed the most.
    let taken: Vec<_> = out.iter().filter(|t| t.end == End::Stolen).map(|t| (t.team.clone(), t.by.clone(), t.to_ms, t.reds)).collect();
    for t in out.iter_mut().filter(|t| t.end == End::Stolen) {
        if taken.iter().any(|o| o.0 != t.team && o.1 == t.by && o.2.abs_diff(t.to_ms) <= 1_000 && o.3 >= t.reds) {
            (t.end, t.by) = (End::Unknown, None);
        }
    }
    out.sort_by_key(|t| t.from_ms);
    out
}

/// Red again it would have been by this long after a try's end, had they gone on.
const DUE_MS: i64 = 450;
/// A try can't have ended before its last red.
const LAST_RED_MS: i64 = 700;
/// An elim is read this long after it was, mostly (198 of them: 0.2 to 1.2 s).
const READ_LATE_MS: i64 = 600;
/// The game's own word for it, "DEFENSE", comes in a pop-up this long after the elim's.
const DEFENSE_MS: i64 = 4_000;
/// Down no longer than this: a pop-up can't tell then, there are none.
const DOWN_MS: i64 = 45_000;

/// A steal of your team's cashout that you broke off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stop {
    pub round: usize,
    /// Your elim that did it (`crate::session::Event`), and when it was read.
    pub event: u32,
    pub t_ms: i64,
}

/// The steals you broke off yourself: your elim just as the red ended, and the
/// cashout stayed your team's until it paid. That alone can be chance (you got
/// someone out in the open as another one let go), so the game has to say so
/// too, unless you were down and it shows you nothing.
pub fn stopped(s: &crate::session::Session) -> Vec<Stop> {
    use crate::objectives::ObjectiveKind::CashoutComplete;
    use crate::session::EventKind;
    let own = |t: &Option<String>| t.as_deref() == Some(crate::lobby::OWN_SLOT);
    let mut out: Vec<Stop> = Vec::new();
    for (round, m) in s.matches.iter().enumerate() {
        let mine: Vec<&Try> = m.steals.iter().filter(|t| t.team == crate::lobby::OWN_SLOT).collect();
        for t in mine.iter().filter(|t| t.end == End::Stopped) {
            let Some(paid) = m.objectives.iter().filter(|o| o.kind == CashoutComplete && own(&o.team)).map(|o| o.t_ms).filter(|&p| p > t.to_ms).min() else { continue };
            if mine.iter().any(|x| x.end == End::Stolen && x.to_ms > t.to_ms && x.to_ms < paid) {
                continue;
            }
            let (from, to) = (t.to_ms - LAST_RED_MS, t.to_ms + DUE_MS);
            let did_it = |e: &&crate::session::Event| {
                let hit = s.beats.iter().find(|b| b.elim_at(e.t_ms)).and_then(|b| b.hit_ms);
                (from..=to).contains(&hit.unwrap_or(e.t_ms - READ_LATE_MS))
            };
            let told = |e: &&crate::session::Event| {
                let mut after = m.awards.iter().filter(|a| (0..=DEFENSE_MS).contains(&(a.t_ms - e.t_ms))).peekable();
                let died = m.events.iter().filter(|d| d.kind == EventKind::Death && d.t_ms <= e.t_ms).map(|d| d.t_ms).max();
                match after.peek() {
                    None => died.is_some_and(|d| e.t_ms - d <= DOWN_MS),
                    Some(_) => after.any(|a| a.line == "DEFENSE"),
                }
            };
            let elims = m.events.iter().filter(|e| e.kind == EventKind::Elim && crate::moments::counted(e) && !own(&e.team));
            if let Some(e) = elims.filter(did_it).filter(told).min_by_key(|e| (e.t_ms - t.to_ms).abs())
                && out.iter().all(|x| x.event != e.id || x.round != round)
            {
                out.push(Stop { round, event: e.id, t_ms: e.t_ms });
            }
        }
    }
    out
}

/// The team's row is seen without a cashout right after `t`.
fn gone(looks: &[(i64, Look)], team: u8, t: i64, each_ms: i64) -> bool {
    let i = looks.partition_point(|l| l.0 <= t + 700);
    let after: Vec<_> = looks[i..].iter().take_while(|l| l.0 <= t + 4_000).collect();
    let without = after.iter().filter(|l| l.1.seen & 1 << team != 0 && !l.1.bars.iter().any(|b| b.team == team)).count();
    without as i64 * each_ms >= 750 && without * 10 >= after.len() * 7
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One team's row as the game draws it: badge, cash, the running cashout
    /// and what is still to come.
    struct Drawn {
        y: usize,
        team: (f32, f32, f32),
        cash: usize,
        running: usize,
        tone: (f32, f32, f32),
        to_come: usize,
    }
    const BLUE: (f32, f32, f32) = (0.0, 160.0, 215.0);
    const PURPLE: (f32, f32, f32) = (135.0, 60.0, 225.0);
    const ORANGE: (f32, f32, f32) = (235.0, 120.0, 10.0);
    const YELLOW: (f32, f32, f32) = (250.0, 225.0, 30.0);
    const RED: (f32, f32, f32) = (225.0, 20.0, 60.0);
    const DIM: (f32, f32, f32) = (110.0, 105.0, 60.0);

    fn see(rows: &[Drawn], sway: usize) -> Look {
        look_at(&crate::layout::HudLayout::default(), 1920, 1080, |x, y| {
            let c = rows.iter().find_map(|r| {
                let y = (y + 100).checked_sub(r.y + sway + 100)?;
                let x = x.checked_sub(90 + sway)?;
                if y < 40 && x < 40 {
                    return Some(r.team);
                }
                let x = x.checked_sub(44)?;
                if !(31..41).contains(&y) {
                    return None;
                }
                [(r.cash, r.team), (r.running, r.tone), (r.to_come, DIM)].into_iter().scan(0, |end, (w, c)| { *end += w; Some((*end, c)) }).find(|(end, _)| x < *end).map(|p| p.1)
            });
            let (r, g, b) = c.unwrap_or((60.0, 62.0, 66.0));
            let y = 0.299 * r + 0.587 * g + 0.114 * b;
            let (u, v) = ((b - y) / 1.772 + 128.0, (r - y) / 1.402 + 128.0);
            let h = hues()[(u.round() as usize) << 8 | v.round() as usize];
            ink(y.round() as u8, h)
        })
    }

    #[test]
    fn yellow_red_and_how_far() {
        for sway in [0, 9] {
            let l = see(&[
                Drawn { y: 48, team: BLUE, cash: 30, running: 40, tone: RED, to_come: 40 },
                Drawn { y: 96, team: PURPLE, cash: 60, running: 20, tone: YELLOW, to_come: 60 },
                Drawn { y: 184, team: ORANGE, cash: 24, running: 0, tone: YELLOW, to_come: 0 },
            ], sway);
            assert_eq!(l.seen, 0b1011, "{l:?}");
            assert_eq!(l.bars.iter().map(|b| (b.team, b.tone)).collect::<Vec<_>>(), [(0, Tone::Red), (3, Tone::Yellow)], "{l:?}");
            assert!((l.bars[0].done.unwrap() as i32 - 500).abs() < 40 && (l.bars[1].done.unwrap() as i32 - 250).abs() < 40, "{l:?}");
        }
        assert_eq!(see(&[], 0), Look::default());
    }

    #[test]
    fn no_cash_yet() {
        // Real case (final on 2026-12-22, 20:48): $0 + $25,000, stolen for the win.
        for (team, slot) in [(BLUE, 0), (ORANGE, 1)] {
            let l = see(&[Drawn { y: 48, team, cash: 0, running: 12, tone: YELLOW, to_come: 60 }], 0);
            assert_eq!(l.bars.iter().map(|b| (b.team, b.tone)).collect::<Vec<_>>(), [(slot, Tone::Yellow)], "{l:?}");
        }
    }

    /// The list ten times a second: `bars(t)` are the running ones.
    fn looks(ms: i64, bars: impl Fn(i64) -> Vec<(u8, Tone)>) -> Vec<(i64, Look)> {
        (0..ms / 100).map(|i| i * 100).map(|t| (t, Look { seen: 0b1111, bars: bars(t).into_iter().map(|(team, tone)| Bar { team, tone, done: None }).collect() })).collect()
    }
    /// The colour while somebody is at it since `from`.
    fn pulse(t: i64) -> Tone {
        match t.rem_euclid(1_000) {
            600..950 => Tone::Red,
            500..600 | 950..1_000 => Tone::Between,
            _ => Tone::Yellow,
        }
    }

    /// Real case (Skyway 2026-12-24, 4:11 in): seven seconds of it, then the
    /// cashout is in the thief's row.
    #[test]
    fn stolen() {
        let t = tries(&looks(30_000, |t| if t < 10_000 { vec![(2, Tone::Yellow)] } else if t < 17_000 { vec![(2, pulse(t))] } else { vec![(0, Tone::Yellow)] }));
        assert_eq!(t.len(), 1, "{t:?}");
        assert_eq!((t[0].team.as_str(), t[0].by.as_deref(), t[0].end), ("pink", Some("blue"), End::Stolen));
        assert!((t[0].from_ms - 10_000).abs() <= 200 && t[0].to_ms == 17_000, "{t:?}");
    }

    /// They let go after three seconds, and come back later.
    #[test]
    fn stopped_twice() {
        let at = |t: i64, from: i64, to: i64| (from..to).contains(&t).then(|| pulse(t - from));
        let t = tries(&looks(40_000, |t| vec![(1, at(t, 5_000, 8_000).or(at(t, 14_000, 19_000)).unwrap_or(Tone::Yellow))]));
        assert_eq!(t.iter().map(|t| (t.from_ms, t.end)).collect::<Vec<_>>(), [(4_950, End::Stopped), (13_950, End::Stopped)], "{t:?}");
    }

    /// Real case (2026-12-04 21:43, match 2, 3:19 in): two being stolen at once,
    /// one is, and the other is out of sight in the same moment. One new bar is
    /// one steal.
    #[test]
    fn one_bar_is_one_steal() {
        let t = tries(&looks(30_000, |t| match t {
            ..10_000 => vec![(0, Tone::Yellow), (2, Tone::Yellow)],
            10_000..14_000 => vec![(0, Tone::Yellow), (2, pulse(t))],
            14_000..17_000 => vec![(0, pulse(t)), (2, pulse(t))],
            _ => vec![(3, Tone::Yellow)],
        }));
        let of = |team: &str| t.iter().filter(|t| t.team == team).map(|t| (t.end, t.by.as_deref())).collect::<Vec<_>>();
        assert_eq!((of("pink"), of("blue")), (vec![(End::Stolen, Some("purple"))], vec![(End::Unknown, None)]), "{t:?}");
    }

    /// Red now and then, as in front of a red wall: nobody is stealing.
    #[test]
    fn a_red_wall_is_no_steal() {
        let at = [9_000, 9_700, 11_200, 12_600, 13_100];
        let all = looks(30_000, |t| vec![(0, if at.contains(&t) || (14_000..15_200).contains(&t) { Tone::Red } else { Tone::Yellow })]);
        assert_eq!(tries(&all), []);
    }

    /// The bar is behind an effect every other red, and red once more half a second after
    /// they let go (Dec 4 21:43, Dec 23 21:32): it ended with the last red in time.
    #[test]
    fn reds_unseen_and_one_too_many() {
        let hidden = |t: i64| (11_400..12_100).contains(&t) || (13_400..14_100).contains(&t);
        let all = looks(30_000, |t| match t {
            t if hidden(t) => vec![],
            t if (10_000..15_500).contains(&t) => vec![(0, pulse(t))],
            t if (16_000..16_300).contains(&t) => vec![(0, Tone::Red)],
            _ => vec![(0, Tone::Yellow)],
        });
        let got = tries(&all);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].end, End::Stopped);
        assert!((15_000..15_800).contains(&got[0].to_ms), "{got:?}");
    }

    /// Kept as notes, and twice over where a stopped read went on: the same comes out.
    #[test]
    fn notes_say_the_same() {
        let all = looks(40_000, |t| if t < 10_000 { vec![(2, Tone::Yellow)] } else if t < 17_000 { vec![(2, pulse(t)), (1, Tone::Yellow)] } else { vec![(0, Tone::Yellow)] });
        let mut notes = Vec::new();
        all.iter().filter(|l| l.0 < 25_000).for_each(|l| note(&mut notes, l.0, &l.1));
        // It went on from 20 s before, its looks not at the same times.
        all.iter().filter(|l| l.0 >= 5_000).for_each(|l| note(&mut notes, l.0 + 40, &l.1));
        assert!(notes.len() < 80, "{}", notes.len());
        let (plain, kept) = (tries(&all), of_notes(&notes));
        assert_eq!((plain.len(), kept.len()), (1, 1), "{kept:?}");
        assert_eq!((&plain[0].team, &plain[0].by, plain[0].end, plain[0].reds), (&kept[0].team, &kept[0].by, kept[0].end, kept[0].reds));
        assert!((plain[0].from_ms - kept[0].from_ms).abs() <= 100 && (plain[0].to_ms - kept[0].to_ms).abs() <= 100, "{plain:?} {kept:?}");
    }

    /// Your elim just as the red ended, and it paid; not one a second later, nor when it
    /// was stolen after all.
    #[test]
    fn broken_off_by_you() {
        use crate::beat::Beat;
        use crate::session::*;
        let mut s = Session::new(0, "Me");
        let event = |id, t: i64| serde_json::from_value::<Event>(serde_json::json!({ "id": id, "t_ms": t, "kind": "elim", "detail": "Al", "team": "pink", "source": "merged", "confidence": 0.9, "status": "confirmed", "range_start_ms": null, "user_locked": false })).unwrap();
        let mut m: Match = serde_json::from_value(serde_json::json!({ "index": 1, "label": "Match 1", "started_ms": 0, "ended_ms": 100_000, "events": [], "scoreboards": [], "stats": Stats::default() })).unwrap();
        let a_try = |from_ms, to_ms, end| Try { team: "blue".into(), by: None, from_ms, to_ms, end, reds: 4 };
        m.steals = vec![a_try(10_000, 15_000, End::Stopped)];
        m.objectives = vec![serde_json::from_value(serde_json::json!({ "t_ms": 60_000, "kind": "cashout_complete", "who": "team", "team": "blue", "sure": true })).unwrap()];
        m.events = vec![event(1, 12_000), event(2, 16_000), event(3, 18_000)];
        s.matches = vec![m];
        // By the times alone it may have been anyone.
        assert_eq!(stopped(&s), []);
        // You were down, so the game shows no pop-ups.
        let death: Event = serde_json::from_value(serde_json::json!({ "id": 9, "t_ms": 10_500, "kind": "death", "detail": "Al", "source": "merged", "confidence": 0.9, "status": "confirmed" })).unwrap();
        s.matches[0].events.push(death);
        assert_eq!(stopped(&s).len(), 1);
        // A pop-up came, and it says nothing of a defence.
        let award = |line: &str, t_ms| crate::awards::Award { t_ms, line: line.into(), points: Some(100), fans: None, popup_ms: t_ms };
        s.matches[0].awards = vec![award("ELIMINATION", 16_300)];
        assert_eq!(stopped(&s), []);
        s.matches[0].awards.push(award("DEFENSE", 18_000));
        assert_eq!(stopped(&s), [Stop { round: 0, event: 2, t_ms: 16_000 }]);
        // Looked at closely: it was half a second too late.
        s.beats = vec![Beat::new(16_000, Some(15_600), None, None)];
        assert_eq!(stopped(&s), []);
        s.beats = vec![Beat::new(16_000, Some(15_100), None, None)];
        assert_eq!(stopped(&s).len(), 1);
        s.matches[0].steals.push(a_try(30_000, 37_000, End::Stolen));
        assert_eq!(stopped(&s), []);
    }

    /// The bar is gone with them still at it: it was paid out.
    #[test]
    fn paid_in_the_middle() {
        let t = tries(&looks(20_000, |t| if t < 6_000 { vec![(0, Tone::Yellow)] } else if t < 9_000 { vec![(0, pulse(t))] } else { vec![] }));
        assert_eq!((t.len(), t[0].end), (1, End::Paid), "{t:?}");
    }
}
