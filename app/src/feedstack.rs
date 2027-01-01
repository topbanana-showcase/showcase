//! The kill feed as a stack: tells a row read again from a new event.
//!
//! The newest row is on top and the oldest at the bottom; a new row pushes
//! the others down, and rows leave from the bottom. So each picture's rows
//! are lined up with the rows already known, by their place in the stack
//! (not by how long ago a name was seen):
//!
//! * a row that stayed in place or moved down with the rest is the same event;
//! * a row above every row matched is new;
//! * two identical rows on screen at once are two events;
//! * a row stays up about 7 s (`STAY_MS`): shown again later it is a new event;
//! * one row read twice in one picture, at the same place, is one event.
//!
//! A read in a line's place is that line, whatever was made of its letters.
//! How many lines came in since the last picture is what fits its reads best:
//! their names, colours, icons, and their widths, which a line keeps while
//! it's up (`widths`).
//! The whole feed sways with the camera, up to most of a row up or down, all
//! its rows together: a picture's rows are placed by what they have in common.

use crate::feedicon::FeedIcon;
use crate::text::{norm_alnum, same_team_colour};
use std::cell::RefCell;
use std::collections::HashMap;

/// Rows sit this far apart (a fraction of the frame's height, in the 1080p
/// reference frame), until the feed shows otherwise.
const ROW_PITCH: f32 = 0.0345;
/// Where the top row rests (its centre), until the feed shows otherwise.
const ROW_TOP: f32 = 0.032;
/// A line stays up this long, then leaves, whatever is read meanwhile: of 904
/// lines read four times or more in 20 games' pictures (one a second) none
/// was up longer than 7.2 s but one (8.1 s, with the TAB board opened over it:
/// Fortune 2026-12-05 13:09, R1 4:34, "HotGerere > Mpvnu").
const STAY_MS: i64 = 7_600;
/// It can be up longer while the feed is covered (death screen, replay):
/// "Solet > HotGerere" fading in at 5:06 and out at 5:15 (Skyway 2026-12-04
/// 20:57, R1). Covered, it's that line for this long; read without a break, for
/// as long as it's read: a second line of the same names comes in over it.
/// (Where the pictures stop for some seconds the video's clock is off, and the
/// same lines show 15 s: Fortune 2026-12-05 19:09, R1 2:06.)
const STAY_MAX_MS: i64 = 10_000;
/// Pictures come a second apart: no break is up to one missed.
const NO_BREAK_MS: i64 = 2_500;
/// The feed shows four lines: a fifth pushes the lowest out.
const PLACES: i32 = 4;
/// A bare name whose end moves this far isn't the feed's (`FeedTrack::name_plate`).
const PLATE_MOVES: f32 = 0.004;
/// One read of one kill-feed row.
#[derive(Debug, Clone, Default)]
pub struct FeedRead {
    pub t: i64,
    /// Empty when nothing was read before the arrow.
    pub killer: String,
    /// Empty when nothing was read after the icon.
    pub victim: String,
    pub killer_rgb: Option<[u8; 3]>,
    pub victim_rgb: Option<[u8; 3]>,
    /// How clearly each name stands out from what's behind it (contrast,
    /// `crate::ocr::name_grade`): clear from `CLEAR_CONTRAST`. None: not
    /// measured, taken as clear.
    pub killer_clear: Option<f32>,
    pub victim_clear: Option<f32>,
    /// The killer's, the victim's name was read on the second look
    /// (`OcrWord::again`): it says which line this is and who is on it, but
    /// never spells a name the first look read.
    pub again: (bool, bool),
    /// A killer's name shows but won't read ("?"): its colour.
    pub unknown: Option<[u8; 3]>,
    /// The place left of the icon is seen empty: nobody took them down.
    pub nobody: bool,
    /// The icon between the names (`crate::feedicon`); None: not judged.
    pub icon: Option<FeedIcon>,
    /// The row's centre (fraction of the frame's height).
    pub cy: f32,
    /// How wide the killer's name is, and how far the victim's name ends from
    /// the end of it (icon, arrow and name), in fractions of the frame's width.
    /// Last, where the killer's name ends.
    pub wide: Option<(f32, f32, f32)>,
    /// What the row means for the player, if it's theirs.
    pub mine: Option<Mine>,
    /// A name at the feed's right edge and nothing else of a row: no icon, no
    /// arrow. A player's name plate held at the screen's edge looks the same.
    /// Where the name ends (fraction of the frame's width).
    pub bare: Option<f32>,
    /// Read from the video, not a sharp picture (`Observation::video`).
    pub video: bool,
}

impl FeedRead {
    /// The names the first look read (empty: none).
    pub fn first_names(&self) -> [&str; 2] {
        [if self.again.0 { "" } else { &self.killer }, if self.again.1 { "" } else { &self.victim }]
    }
}

/// The player's own row.
#[derive(Debug, Clone, PartialEq)]
pub enum Mine {
    /// You eliminated them (name upper-case).
    Elim(String),
    /// They eliminated you.
    Death(String),
    /// A teammate picked you up.
    RevivedBy(String),
    /// You picked a teammate up.
    Revived,
}

impl Mine {
    /// The other player's name.
    pub fn name(&self) -> &str {
        match self {
            Mine::Elim(n) | Mine::Death(n) | Mine::RevivedBy(n) => n,
            Mine::Revived => "",
        }
    }

    pub fn is_revive(&self) -> bool {
        matches!(self, Mine::RevivedBy(_) | Mine::Revived)
    }
}

/// One row followed from picture to picture: one event.
#[derive(Debug, Clone)]
pub struct FeedTrack {
    pub reads: Vec<FeedRead>,
    /// First seen.
    pub first: i64,
    pub last: i64,
    /// Its place in the stack: 0 is the top, counted on a fixed grid.
    slot: i32,
    /// Its place when last read: lower now means rows came in over it since.
    read_slot: i32,
    /// The highest and the lowest place it was read in.
    span: (i32, i32),
    /// The feed's blind time (`FeedStack::blind`) when first read.
    blind_at: i64,
    /// The player's event made from this row, with the name it carries.
    pub mine_done: Option<Mine>,
}

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
enum Alike {
    No,
    Loose,
    Strong,
}

fn alnum(s: &str) -> usize {
    s.chars().filter(|c| c.is_alphanumeric()).count()
}

/// A name this clear (contrast against what's behind it) is read in its
/// true colour. Less clear, it's faded or blended with the background (a
/// pink name over dark reads purple): set by eye on 16,000 kill-feed names,
/// 2026-12-08.
pub const CLEAR_CONTRAST: f32 = 130.0;

fn is_clear(c: Option<f32>) -> bool {
    c.is_none_or(|c| c >= CLEAR_CONTRAST)
}

/// Answers kept, at most: a round's worth. Then it starts again.
const KEPT: usize = 20_000;

/// `crate::text::name_similarity`, each pair worked out once: a line's reads are
/// held against each other with every picture of it, and most say the same (a
/// close look reads one line in 150 pictures).
fn name_similarity(a: &str, b: &str) -> f32 {
    type Kept = HashMap<String, HashMap<String, f32>>;
    thread_local!(static WAS: RefCell<(usize, Kept)> = RefCell::default());
    WAS.with_borrow_mut(|(n, was)| {
        if let Some(s) = was.get(a).and_then(|m| m.get(b)) {
            return *s;
        }
        if *n >= KEPT {
            (*n, *was) = Default::default();
        }
        *n += 1;
        let s = crate::text::name_similarity(a, b);
        was.entry(a.to_string()).or_default().insert(b.to_string(), s);
        s
    })
}

/// How alike two names read on the feed are (None: one wasn't read). Junk
/// read into a name ("jLEIBU)7ÆtTUIS41U HotGerere", a name read twice
/// "GilgoZxussirz GilgoZxussirz") still holds the name.
fn sim(x: &str, y: &str) -> Option<f32> {
    if x.is_empty() || y.is_empty() {
        return None;
    }
    let (nx, ny) = (norm_alnum(x).to_uppercase(), norm_alnum(y).to_uppercase());
    let (short, long) = if nx.len() <= ny.len() { (&nx, &ny) } else { (&ny, &nx) };
    // A "#" read inside a name ("Si#1umDufz") is no Embark tag here.
    let mut s = name_similarity(x, y);
    if x.contains('#') || y.contains('#') {
        s = s.max(name_similarity(&x.replace('#', ""), &y.replace('#', "")));
    }
    Some(if short.chars().count() >= 5 && long.contains(short.as_str()) { s.max(0.9) } else { s })
}

/// Two names read clearly enough to tell (four letters or more) that are not
/// one name. A name found whole in the other is no other name: a row caught
/// sliding reads cut short ("HotGerere > nder" for XuumXihduc, Monaco
/// 2026-12-04 18:54, R1 8:15).
fn other_name(x: &str, y: &str) -> bool {
    alnum(x) >= 4 && alnum(y) >= 4 && unlike(x, y)
}

fn unlike(x: &str, y: &str) -> bool {
    let (nx, ny) = (norm_alnum(x).to_uppercase(), norm_alnum(y).to_uppercase());
    let inside = !nx.is_empty() && !ny.is_empty() && (nx.contains(ny.as_str()) || ny.contains(nx.as_str()));
    sim(x, y).is_some_and(|s| s < 0.4) && !inside
}

/// How alike two reads are: both names close (strong), one close and the
/// other no clearly different name (loose: "Cku" for a faded "Cepucm"), or
/// not the same row.
fn alike(a: &FeedRead, b: &FeedRead) -> Alike {
    let (k, v) = (sim(&a.killer, &b.killer), sim(&a.victim, &b.victim));
    let close = |s: Option<f32>| s.is_some_and(|s| s >= 0.6);
    if close(k) && close(v) {
        return Alike::Strong;
    }
    if (close(k) && !other_name(&a.victim, &b.victim)) || (close(v) && !other_name(&a.killer, &b.killer)) {
        return Alike::Loose;
    }
    Alike::No
}

/// How well the widths of two reads go together: a line keeps them while it's
/// up, whatever is made of its letters. Of 5,508 reads of one line in two
/// pictures / of two lines (20 games, 2026-12-22): both the same (within
/// `SAME_WIDE`) 97% / 4%, both others (`OTHER_WIDE`) 0.1% / 75%, the same
/// killer's and another victim's 0.7% / 12%. A killer's name partly read (its
/// box inside the other's) tells nothing.
fn widths(x: &FeedRead, y: &FeedRead) -> Option<i32> {
    let ((a, b, e), (c, d, f)) = (x.wide?, y.wide?);
    // Every victim's name ends at the feed's right edge, so what ends where the
    // other's killer does is that killer's name, read as two ("The > Rares" of
    // "The Ultra-Rares > The Mighty" fading: Monaco 2026-12-04 18:54, R2 6:19).
    if (e + b - f).abs() <= SAME_WIDE || (f + d - e).abs() <= SAME_WIDE {
        return Some(4);
    }
    let (k, v) = ((a - c).abs(), (b - d).abs());
    let inside = |(a, b): (f32, f32), (c, d): (f32, f32)| b >= d - SAME_WIDE && a + b <= c + d + SAME_WIDE;
    Some(match (k <= SAME_WIDE, k > OTHER_WIDE, v <= SAME_WIDE, v > OTHER_WIDE) {
        (true, _, true, _) => 4,
        (true, _, _, true) => -2,
        (_, true, _, true) if !inside((a, b), (c, d)) && !inside((c, d), (a, b)) => -4,
        _ => 0,
    })
}
const SAME_WIDE: f32 = 0.0015;
const OTHER_WIDE: f32 = 0.004;

/// Reads that can be one line's: names alike or the same width, and no revive
/// against a kill.
fn one_line(x: &FeedRead, y: &FeedRead) -> bool {
    (alike(x, y) >= Alike::Loose || widths(x, y) == Some(4)) && (x.icon.is_none() || y.icon.is_none() || x.icon == y.icon)
}

/// The names read so far, and how often (upper-case letters and digits).
#[derive(Debug, Clone, Default)]
struct Names(HashMap<String, u32>);

impl Names {
    fn times(&self, name: &str) -> u32 {
        self.0.get(name).copied().unwrap_or(0)
    }

    /// Read before, so no garble.
    fn known(&self, name: &str) -> bool {
        self.times(&norm_alnum(name).to_uppercase()) >= if alnum(name) < 4 { 5 } else { 2 }
    }

    /// The player a read names: itself if known, else the known name it is a
    /// garble of ("SmordVumroc" of SmurdVummiom).
    fn who(&self, name: &str) -> Option<String> {
        if self.known(name) {
            return Some(norm_alnum(name).to_uppercase());
        }
        let near = self.0.iter().filter(|(k, n)| **n >= 2 && k.chars().count() >= 4).map(|(k, &n)| (name_similarity(k, name), n, k));
        near.filter(|x| x.0 >= 0.55).max_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(b.2.cmp(a.2))).map(|x| x.2.clone())
    }

    /// The two halves of one known name, each read without the other
    /// ("SIZZAN" and "SOOC" of SIZZAN_SOOC: Skyway 2026-12-05 17:29, R2 9:03).
    fn halves(&self, x: &str, y: &str) -> bool {
        let (x, y) = (norm_alnum(x).to_uppercase(), norm_alnum(y).to_uppercase());
        x.len() >= 3 && y.len() >= 3 && (self.times(&format!("{x}{y}")) >= 2 || self.times(&format!("{y}{x}")) >= 2)
    }

    /// Reads that can be one line's (`one_line`), halves of a name included.
    /// Never two players both known by name, as wide as each other or not
    /// ("HotGerere > DutmrLutd" then "HotGerere > Dm.Caccam", one width to the
    /// pixel: Fortune 2026-12-23 22:29, R1 8:25, two kills read as one), nor the
    /// garble of one and the other (1Sellohoyham, then "SmordVumroc" as wide:
    /// Kyoto 2026-12-30 21:32, R2, two elims read as one and a third made of it).
    fn one_line(&self, x: &FeedRead, y: &FeedRead) -> bool {
        let same = |a: &str, b: &str| sim(a, b).is_some_and(|s| s >= 0.6);
        let others = |a: &str, b: &str| unlike(a, b) && !self.halves(a, b) && matches!((self.who(a), self.who(b)), (Some(p), Some(q)) if unlike(&p, &q) && !self.halves(&p, &q));
        if others(&x.killer, &y.killer) || others(&x.victim, &y.victim) {
            return false;
        }
        one_line(x, y) || (self.halves(&x.killer, &y.killer) && same(&x.victim, &y.victim)) || (self.halves(&x.victim, &y.victim) && same(&x.killer, &y.killer))
    }
}

impl FeedTrack {
    /// Only ever read as a bare name, and one that moves: a player's name plate
    /// drifting past the feed's edge. The names of lines read so end within
    /// 0.0004 in 40 games, those of plates 0.0165 and 0.0194 apart.
    pub fn name_plate(&self) -> bool {
        let ends = || self.reads.iter().map(|r| r.bare);
        ends().all(|e| e.is_some()) && ends().flatten().fold(0.0f32, f32::max) - ends().flatten().fold(1.0f32, f32::min) > PLATE_MOVES
    }

    /// How well a read in this line's place fits it: 2 for each name that is
    /// the same, 0 for one that can't be told, -1 for one unlike the line's
    /// (garbled in one of them, maybe), -5 for another player's, both known by
    /// name; up to 4 for the same widths, -4 for others (`widths`). A revive's
    /// icon against a kill's: -7, or -3 while only one of the line's reads says so.
    /// Reads at the end like none before them may be a new line's (`tail`):
    /// a read may fit those alone. `over`: up longer than lines are, 3 less.
    fn fits(&self, r: &FeedRead, names: &Names, over: bool) -> i32 {
        let tail = self.tail(names);
        let whole = Self::fits_reads(&self.reads, r, names) - if over { 3 } else { 0 };
        if tail == 0 { whole } else { whole.max(Self::fits_reads(&self.reads[tail..], r, names) - 1) }
    }

    fn fits_reads(all: &[FeedRead], r: &FeedRead, names: &Names) -> i32 {
        let n = |same: bool| r.icon.map_or(0, |i| all.iter().filter(|x| x.icon.is_some_and(|j| (i == j) == same)).count());
        let icon = match (n(true), n(false)) {
            (a, b) if a >= b => 0,
            (0, b) if b >= 2 => -7,
            _ => -3,
        };
        // A self-elimination, its killer's place seen empty: a player there is
        // another line's, a teammate's name the revive after it, and so is a
        // name with someone else (the end screen's text). With the same victim,
        // other letters that name nobody are the scene behind it.
        let teammate = matches!((r.killer_rgb, r.victim_rgb), (Some(k), Some(v)) if same_team_colour(k, v));
        let same_victim = || all.iter().any(|x| sim(&x.victim, &r.victim).is_some_and(|s| s >= 0.6));
        if all.iter().any(|x| x.nobody) && alnum(&r.killer) > 0 && (names.known(&r.killer) || teammate || !same_victim()) {
            return -7;
        }
        // The names two reads agree on, once there are any: a read of another
        // line may have been taken in.
        let settled: Vec<&FeedRead> = Self::agreeing(all).collect();
        let reads: Vec<&FeedRead> = if settled.is_empty() { all.iter().collect() } else { settled };
        let side = |of: fn(&FeedRead) -> (&String, Option<f32>)| {
            let (name, clear) = of(r);
            let mine = || reads.iter().map(|x| of(x));
            if mine().any(|(n, _)| sim(n, name).is_some_and(|s| s >= 0.6) || names.halves(n, name)) {
                return 2;
            }
            if alnum(name) == 0 && mine().any(|(n, _)| alnum(n) == 0) {
                return 1;
            }
            if names.known(name) && mine().any(|(n, _)| names.known(n) && unlike(n, name)) {
                return -5;
            }
            -(mine().any(|(n, k)| is_clear(k) && is_clear(clear) && other_name(n, name)) as i32)
        };
        // The widths tell more than the names. (Letters no name comes of may
        // be a line's half covered: its widths go too.)
        let wide = match all.iter().filter(|x| !names.halves(&x.killer, &r.killer)).filter_map(|x| widths(x, r)).max() {
            Some(-4) if !names.known(&r.killer) && !names.known(&r.victim) => -2,
            w => w.unwrap_or(0),
        };
        icon + wide + side(|x| (&x.killer, x.killer_clear)) + side(|x| (&x.victim, x.victim_clear))
    }

    /// The reads another of them agrees with (both names close).
    fn agreeing(reads: &[FeedRead]) -> impl Iterator<Item = &FeedRead> {
        reads.iter().enumerate().filter(|&(a, x)| reads.iter().enumerate().any(|(b, y)| a != b && alike(x, y) == Alike::Strong)).map(|(_, x)| x)
    }

    /// Where the line's last reads begin that are like none before them (none
    /// that two of those agree on, if any do). 0: nowhere.
    fn tail(&self, names: &Names) -> usize {
        // From how many reads on each one has another that agrees with it: asked
        // once, not again for every place the line could turn (a close look
        // reads one line in 150 pictures).
        let agrees_from: Vec<usize> = (0..self.reads.len())
            .map(|a| (0..self.reads.len()).find(|&b| a != b && alike(&self.reads[a], &self.reads[b]) == Alike::Strong).map_or(usize::MAX, |b| a.max(b) + 1))
            .collect();
        let unlike_all = |k: usize| {
            let (before, new) = self.reads.split_at(k);
            let any_sure = agrees_from[..k].iter().any(|&n| n <= k);
            new.iter().all(|x| !before.iter().zip(&agrees_from).any(|(y, &n)| (!any_sure || n <= k) && names.one_line(x, y)))
        };
        (1..self.reads.len()).find(|&k| unlike_all(k)).unwrap_or(0)
    }

    /// Where this line's reads turn into another line's: the same new names
    /// twice, like none that two reads agreed on before them. The old
    /// line left and a new one took its place between two pictures (Monaco
    /// 2026-12-04 17:16, R1 3:23, "HotGerere > Ivar" then "HotGerere >
    /// Gunhilda", both pink, in the top place).
    fn two_lines(&self, names: &Names) -> Option<usize> {
        let k = self.tail(names);
        // (One side read in one of them and not in the other says little.)
        let sides = |x: &FeedRead| (alnum(&x.killer) == 0, alnum(&x.victim) == 0);
        let twice = |reads: &[FeedRead]| reads.iter().enumerate().any(|(a, x)| reads[a + 1..].iter().any(|y| sides(x) == sides(y) && names.one_line(x, y)));
        if k == 0 || !twice(&self.reads[k..]) {
            return None;
        }
        // The new name is read alike twice. Two reads of nobody's name, each its
        // own garble, are the old line covered for a while ("bicge" over bright
        // windows, "airt" then "kitt": Galaxy 2026-12-24 22:06, R1 4:23).
        let (before, new) = self.reads.split_at(k);
        // (Of the old line's reads those that two agree on, if any do: the new line's
        // first read, garbled, may lie among them.)
        let sure: Vec<&FeedRead> = Self::agreeing(before).collect();
        let old: Vec<&FeedRead> = if sure.is_empty() { before.iter().collect() } else { sure };
        let sides: [fn(&FeedRead) -> &String; 2] = [|r| &r.killer, |r| &r.victim];
        let new_name = |of: fn(&FeedRead) -> &String| {
            let alike = |a: &str, b: &str| sim(a, b).is_some_and(|s| s >= 0.6) || names.halves(a, b);
            new.iter().enumerate().any(|(i, x)| old.iter().all(|o| alnum(of(o)) == 0 || unlike(of(o), of(x))) && new[i + 1..].iter().any(|y| alike(of(x), of(y))))
        };
        if !sides.into_iter().any(new_name) {
            return None;
        }
        // The old line was read twice, or once by a player's name.
        let named = |of: fn(&FeedRead) -> &String| before.iter().map(of).any(|n| alnum(n) >= 4 && names.known(n) && new.iter().map(of).all(|m| unlike(n, m) && !names.halves(n, m)));
        (twice(before) || named(|x| &x.killer) || named(|x| &x.victim)).then_some(k)
    }

    /// The colour of the row's clearest read among `reads` (the first, of
    /// equally clear ones; unmeasured counts as clearest).
    fn clearest_rgb<'a>(reads: impl Iterator<Item = (&'a Option<[u8; 3]>, &'a Option<f32>)>) -> Option<[u8; 3]> {
        let mut best: Option<([u8; 3], f32)> = None;
        for (rgb, c) in reads {
            let (Some(rgb), c) = (rgb, c.unwrap_or(f32::MAX)) else { continue };
            if best.is_none_or(|(_, b)| c > b) {
                best = Some((*rgb, c));
            }
        }
        best.map(|(rgb, _)| rgb)
    }

    /// The read most like all the others (ties: the longer): a faded or
    /// half-read name loses to the name read most often.
    fn best(names: &[&str]) -> Option<String> {
        names
            .iter()
            .map(|n| (n, names.iter().map(|m| name_similarity(n, m)).sum::<f32>()))
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal).then(alnum(a.0).cmp(&alnum(b.0))))
            .map(|(n, _)| n.to_string())
    }

    /// One side's name, and whether only the second look says it. Every read says
    /// who it is, a second look's (`FeedRead::again`) if `known` is true for it;
    /// where the first look read that name too, its reads alone spell it.
    fn said<'a>(names: impl Iterator<Item = (&'a str, bool)>, known: &dyn Fn(&str) -> bool) -> (String, bool) {
        let names: Vec<(&str, bool)> = names.filter(|&(n, again)| !n.is_empty() && (!again || known(n))).collect();
        let first: Vec<&str> = names.iter().filter(|n| !n.1).map(|n| n.0).collect();
        if first.len() == names.len() {
            return (Self::best(&first).unwrap_or_default(), false);
        }
        let who = Self::best(&names.iter().map(|n| n.0).collect::<Vec<_>>()).unwrap_or_default();
        let same: Vec<&str> = first.into_iter().filter(|n| name_similarity(n, &who) >= 0.6).collect();
        Self::best(&same).map_or((who, true), |n| (n, false))
    }

    /// The killer as read best (empty: none read), whether only the second look
    /// read it, and its colour.
    pub fn killer(&self, known: &dyn Fn(&str) -> bool) -> (String, bool, Option<[u8; 3]>) {
        let (k, again) = Self::said(self.reads.iter().map(|r| (r.killer.as_str(), r.again.0)), known);
        // The clearest picture decides the colour.
        let rgb = Self::clearest_rgb(self.reads.iter().filter(|r| r.killer == k).map(|r| (&r.killer_rgb, &r.killer_clear))).or_else(|| Self::clearest_rgb(self.reads.iter().map(|r| (&r.killer_rgb, &r.killer_clear))));
        (k, again, rgb)
    }

    pub fn victim(&self, known: &dyn Fn(&str) -> bool) -> (String, bool, Option<[u8; 3]>) {
        let (v, again) = Self::said(self.reads.iter().map(|r| (r.victim.as_str(), r.again.1)), known);
        let rgb = Self::clearest_rgb(self.reads.iter().filter(|r| r.victim == v).map(|r| (&r.victim_rgb, &r.victim_clear))).or_else(|| Self::clearest_rgb(self.reads.iter().map(|r| (&r.victim_rgb, &r.victim_clear))));
        (v, again, rgb)
    }

    /// The other player's name on your row, as read best.
    pub fn mine_name(&self, known: &dyn Fn(&str) -> bool) -> Option<String> {
        let names = self.reads.iter().filter_map(|r| match &r.mine {
            Some(Mine::Elim(n)) => Some((n.as_str(), r.again.1)),
            Some(Mine::Death(n) | Mine::RevivedBy(n)) => Some((n.as_str(), r.again.0)),
            _ => None,
        });
        Some(Self::said(names, known).0).filter(|n| !n.is_empty())
    }

    /// What the row's icon shows, by most of the pictures it could be judged
    /// in (one may be another row's, read into this one). None: judged in
    /// none, or as often the one as the other.
    pub fn icon(&self) -> Option<FeedIcon> {
        let n = |i: FeedIcon| self.reads.iter().filter(|r| r.icon == Some(i)).count();
        match n(FeedIcon::Revive).cmp(&n(FeedIcon::Kill)) {
            std::cmp::Ordering::Greater => Some(FeedIcon::Revive),
            std::cmp::Ordering::Less => Some(FeedIcon::Kill),
            std::cmp::Ordering::Equal => None,
        }
    }

    /// The first read that's your row, of those that saw its icon right.
    pub fn mine(&self) -> Option<&Mine> {
        let icon = self.icon();
        let first = |judged: bool| self.reads.iter().filter(|r| !judged || r.icon == icon).find_map(|r| r.mine.as_ref());
        first(true).or_else(|| first(false))
    }
}

/// The rows known on screen, and the grid they rest on.
#[derive(Debug, Clone)]
pub struct FeedStack {
    pub tracks: Vec<FeedTrack>,
    pitch: f32,
    /// Running sums placing the resting rows on the grid (a circular mean).
    phase: (f32, f32),
    /// The last picture's time.
    last_pic: i64,
    /// All the time so far the feed showed no row (death screen, TAB).
    blind: i64,
    /// The last picture showed the lines this many places lower, with nothing
    /// read above them (see `picture`).
    lower: i32,
    /// Names read (letters only, upper case) and how often.
    names_read: Names,
}

impl Default for FeedStack {
    fn default() -> Self {
        let a = std::f32::consts::TAU * ROW_TOP / ROW_PITCH;
        Self { tracks: Vec::new(), pitch: ROW_PITCH, phase: (20.0 * a.cos(), 20.0 * a.sin()), last_pic: 0, blind: 0, lower: 0, names_read: Default::default() }
    }
}

/// What one picture did to the stack.
#[derive(Debug, Default)]
pub struct Step {
    /// Rows that left the feed (each one event), oldest first.
    pub done: Vec<FeedTrack>,
    /// Indexes into `tracks` read in this picture (new rows too).
    pub read: Vec<usize>,
    /// Your elims (row's time, name) made from a read that was the next line's:
    /// that line makes its own.
    pub taken_back: Vec<(i64, String)>,
}

impl FeedStack {
    /// The top resting place.
    fn top(&self) -> f32 {
        let a = self.phase.1.atan2(self.phase.0);
        (a / std::f32::consts::TAU * self.pitch).rem_euclid(self.pitch)
    }

    /// The places of a picture's rows, top to bottom: the feed sways as a
    /// whole, so what the rows are off by together is taken out first. More
    /// than a fifth of a row off, it may be a place the other way too (measured
    /// on 20 games: up to 0.8 of a row, "HotGerere > Juzr.LE" alone at 8:10,
    /// Seoul 2026-12-04 20:32, R1).
    fn places(&self, reads: &[FeedRead]) -> Vec<Vec<i32>> {
        let xs: Vec<f32> = reads.iter().map(|r| (r.cy - self.top()) / self.pitch).collect();
        let (s, c) = xs.iter().map(|x| (x * std::f32::consts::TAU).sin_cos()).fold((0.0, 0.0), |a, b| (a.0 + b.0, a.1 + b.1));
        let off = s.atan2(c) / std::f32::consts::TAU;
        let at = |off: f32| xs.iter().map(|x| (x - off).round() as i32).collect::<Vec<i32>>();
        let mut all = vec![at(off)];
        if off.abs() > 0.2 {
            all.push(at(off - off.signum()));
        }
        all.retain(|p| p.iter().all(|s| *s >= 0));
        if all.is_empty() {
            all.push(at(off).into_iter().map(|s| s.max(0)).collect());
        }
        all
    }

    fn learn(&mut self, reads: &[FeedRead]) {
        let mut ys: Vec<f32> = reads.iter().map(|r| r.cy).collect();
        ys.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        for w in ys.windows(2) {
            let g = w[1] - w[0];
            if g > 0.7 * self.pitch && g < 1.3 * self.pitch {
                self.pitch += 0.05 * (g - self.pitch);
            }
        }
        // The feed at rest outnumbers the feed swaying.
        for y in ys {
            let x = (y - self.top()) / self.pitch;
            let w = if (x - x.round()).abs() <= 0.3 { 1.0 } else { 0.25 };
            let a = std::f32::consts::TAU * y / self.pitch;
            self.phase = (self.phase.0 * 0.995 + w * a.cos(), self.phase.1 * 0.995 + w * a.sin());
        }
    }

    fn create(&mut self, r: FeedRead, slot: i32, now: i64) -> usize {
        // A line under others came in before them, read late or not (first read
        // with them: a millisecond before, so the order stands).
        let first = self.tracks.iter().filter(|tr| tr.slot < slot && tr.last == now).map(|tr| tr.first - 1).min().unwrap_or(now);
        self.tracks.push(FeedTrack { reads: vec![r], first, last: now, slot, read_slot: slot, span: (slot, slot), blind_at: self.blind, mine_done: None });
        self.tracks.len() - 1
    }

    /// Lines whose time is up, or pushed out by newer ones (all, at `i64::MAX`).
    fn retire(&mut self, now: i64, step: &mut Step) {
        let blind = self.blind;
        let up = |tr: &FeedTrack| {
            let age = now.saturating_sub(tr.first);
            let read = now - tr.last <= NO_BREAK_MS;
            now != i64::MAX && tr.slot < PLACES && (read || (age <= STAY_MAX_MS && age - (blind - tr.blind_at) <= STAY_MS))
        };
        let (keep, done) = std::mem::take(&mut self.tracks).into_iter().partition(up);
        self.tracks = keep;
        step.done.extend::<Vec<FeedTrack>>(done);
        step.done.sort_by_key(|tr| tr.first);
    }

    /// Everything still open: the read is over.
    pub fn finish(&mut self) -> Step {
        let mut step = Step::default();
        self.retire(i64::MAX, &mut step);
        step
    }

    /// One picture's rows, top to bottom.
    pub fn picture(&mut self, now: i64, mut reads: Vec<FeedRead>) -> Step {
        let mut step = Step::default();
        // A picture with no row read: the feed may be hidden (death screen,
        // TAB board), so the time since the last picture doesn't say a row
        // has gone.
        if reads.is_empty() && self.last_pic > 0 && now > self.last_pic {
            self.blind += now - self.last_pic;
        }
        self.last_pic = self.last_pic.max(now);
        self.retire(now, &mut step);
        if reads.is_empty() {
            return step;
        }
        reads.sort_by(|a, b| a.cy.partial_cmp(&b.cy).unwrap_or(std::cmp::Ordering::Equal));
        // One row read twice at the same place in one picture is one read.
        let mut i = 1;
        while i < reads.len() {
            let same_place = reads[i].cy - reads[i - 1].cy < 0.5 * self.pitch;
            if same_place && alike(&reads[i], &reads[i - 1]) >= Alike::Loose {
                let r = reads.remove(i);
                let a = &mut reads[i - 1];
                let fuller = |x: &FeedRead| alnum(&x.killer) + alnum(&x.victim);
                if fuller(&r) > fuller(a) {
                    *a = r;
                }
            } else {
                i += 1;
            }
        }
        self.learn(&reads);
        let places = self.places(&reads);
        // New lines come in on top and push the others down a place each: how
        // many came in since the last picture is what fits its reads best. A
        // read in a line's place is that line, whatever was made out of it.
        let n = self.tracks.len();
        let old = |tr: &FeedTrack| now - tr.first > STAY_MS - 1_000;
        let blind = self.blind;
        // Up longer than lines are (in view).
        let over = |tr: &FeedTrack| now - tr.first - (blind - tr.blind_at) > STAY_MS;
        for name in reads.iter().flat_map(|r| r.first_names()).filter(|n| alnum(n) >= 2) {
            *self.names_read.0.entry(norm_alnum(name).to_uppercase()).or_default() += 1;
        }
        let names = std::mem::take(&mut self.names_read);
        // The last picture may have shown some of them already.
        let lower = std::mem::take(&mut self.lower);
        let fit = |placed: &[i32], k: i32| {
            let mut score = if k > 0 && k == lower { 1 } else { -(k - lower).abs() };
            let mut seen = vec![false; n];
            let mut pairs: Vec<(usize, usize)> = Vec::new();
            for (i, r) in reads.iter().enumerate() {
                let slot = placed[i];
                if slot < k {
                    continue;
                }
                match (0..n).filter(|&j| !seen[j] && self.tracks[j].slot + k == slot).map(|j| (j, self.tracks[j].fits(r, &names, over(&self.tracks[j])))).max_by_key(|&(_, f)| f) {
                    Some((j, f)) if f > -4 => {
                        score += f;
                        seen[j] = true;
                        pairs.push((i, j));
                    }
                    // Under every known line, or between them: one never read before.
                    // (Or read as no line that is in its place.) The feed has no
                    // gaps, so over a known line one was there, only not read yet
                    // ("KuurakZazzuh > Dorhoocz" over "HotGerere > yacLoth", taken
                    // for new, moved yacLoth and counted twice: Galaxy 2026-12-05
                    // 19:09, R1 0:17).
                    None if self.tracks.iter().any(|t| t.slot + k > slot) => score -= 1,
                    None => score -= 2,
                    Some(_) => score -= 4,
                }
            }
            // Lines that this picture doesn't show: any over the ones it does, and
            // known ones still up.
            let lowest = placed.iter().copied().max().unwrap_or(0);
            score -= (lower..lowest).filter(|&s| !placed.contains(&s) && !(0..n).any(|j| self.tracks[j].slot + k == s)).count() as i32;
            score -= (0..n).filter(|&j| !seen[j] && self.tracks[j].slot + k < PLACES && !old(&self.tracks[j])).count() as i32;
            (score, pairs)
        };
        let mut best: Option<(i32, i32, Vec<(usize, usize)>, &Vec<i32>)> = None;
        for placed in &places {
            for k in std::iter::once(lower).chain(0..=PLACES) {
                let (score, pairs) = fit(placed, k);
                if best.as_ref().is_none_or(|b| score > b.0) {
                    best = Some((score, k, pairs, placed));
                }
            }
        }
        let Some((score, shift, pairs, placed)) = best else {
            self.names_read = names;
            return step;
        };
        let mut row_track: Vec<Option<usize>> = vec![None; reads.len()];
        for &(i, j) in &pairs {
            row_track[i] = Some(j);
        }
        // A move with no line read above the ones that moved is a picture
        // caught off its place (one blurry read two places too low, Quick Cash
        // 2026-12-04 17:16, 7:41): the same lines, still where they were. A new
        // line on top shows in a later picture, and moves them then.
        let top_paired = pairs.iter().map(|&(i, _)| reads[i].cy).fold(f32::MAX, f32::min);
        let lone = shift > 0 && !reads.iter().enumerate().any(|(i, r)| row_track[i].is_none() && r.cy < top_paired);
        if lone {
            self.lower = shift;
        } else {
            for tr in &mut self.tracks {
                tr.slot += shift;
            }
        }
        // Where the reads are among the lines as they are kept: a move that
        // waits has moved none of them yet, and moves a new one with the rest.
        let kept: Vec<i32> = placed.iter().map(|p| p - if lone { shift } else { 0 }).collect();
        // A read no line is known in the place of (or clearly another's): a line
        // whose place was only worked out while it wasn't read, known by name.
        for i in 0..reads.len() {
            // (Nor is it a line read once and unlike it, if one it is alike was
            // last read here: a line can't move up, so that one read was this
            // line garbled, and moved nothing. `was_it` folds it in.)
            let garble = |j: usize| self.tracks[j].reads.len() == 1 && self.tracks[j].fits(&reads[i], &names, false) < 0;
            if row_track[i].is_some_and(|j| !garble(j)) {
                continue;
            }
            let slot = kept[i];
            let by_name = |j: &usize| {
                let tr = &self.tracks[*j];
                // Never above the place it was last read in: a line can't move up.
                // Unless that was one picture, the feed swaying.
                let low = tr.read_slot <= slot || (tr.reads.len() == 1 && tr.read_slot == slot + 1 && now - tr.last <= NO_BREAK_MS);
                // A name not read says nothing against the line.
                let blank = alnum(&reads[i].killer) == 0 || alnum(&reads[i].victim) == 0;
                low && !row_track.contains(&Some(*j)) && tr.fits(&reads[i], &names, false) >= if blank && tr.slot <= slot { 2 } else { 4 }
            };
            if let Some(j) = (0..n).filter(by_name).min_by_key(|&j| (self.tracks[j].slot - slot).abs()) {
                row_track[i] = Some(j);
                self.tracks[j].slot = slot;
            }
        }
        let read: Vec<usize> = row_track.iter().flatten().copied().collect();
        for (i, j) in row_track.iter().enumerate().filter_map(|(i, j)| Some((i, (*j)?))) {
            self.was_it(j, kept[i], &read);
        }
        if std::env::var_os("FR_FEED_DEBUG").is_some() {
            eprintln!("   moved {shift}{} ({score}) places {placed:?} lines {}", if lone { " (alone)" } else { "" }, self.tracks.iter().map(|t| format!("{}:{}>{}", t.slot, t.reads.last().map_or("", |r| &r.killer), t.reads.last().map_or("", |r| &r.victim))).collect::<Vec<_>>().join(" | "));
        }
        let mut splits = Vec::new();
        for (i, r) in reads.into_iter().enumerate() {
            match row_track[i] {
                Some(j) => {
                    let tr = &mut self.tracks[j];
                    tr.last = now;
                    tr.read_slot = tr.slot;
                    tr.span = (tr.span.0.min(tr.slot), tr.span.1.max(tr.slot));
                    tr.reads.push(r);
                    if tr.two_lines(&names).is_some() {
                        splits.push(j);
                    }
                    step.read.push(j);
                }
                // Below the last place: a line on its way out.
                None if placed[i] >= PLACES => {}
                // The feed has no gaps: a name alone with nothing in a place
                // over it is a name plate, not a line whose icon wasn't read.
                None if r.bare.is_some() && (0..kept[i]).any(|p| !kept.contains(&p)) => {}
                None => {
                    let j = self.create(r, kept[i], now);
                    step.read.push(j);
                }
            }
        }
        // The new line takes the old one's index (this picture read it).
        for j in splits {
            if self.tracks[j].two_lines(&names).is_some_and(|k| self.held_from_above(j, k)) {
                continue;
            }
            let tr = &mut self.tracks[j];
            let Some(k) = tr.two_lines(&names) else { continue };
            let reads = tr.reads.split_off(k);
            tr.last = tr.reads.last().map_or(tr.first, |r| r.t);
            let first = reads.first().map_or(now, |r| r.t);
            let new = FeedTrack { reads, first, last: now, slot: tr.slot, read_slot: tr.slot, span: (tr.slot, tr.slot), blind_at: self.blind, mine_done: None };
            let mut old = std::mem::replace(&mut self.tracks[j], new);
            if old.mine().is_none() {
                if let Some(Mine::Elim(n)) = old.mine_done.take() {
                    step.taken_back.push((old.first, n));
                }
            }
            // Pushed down by it, unless another line is there.
            old.slot += 1;
            if old.slot < PLACES && !self.tracks.iter().any(|t| t.slot == old.slot) {
                self.tracks.push(old);
            } else {
                step.done.push(old);
            }
        }
        self.names_read = names;
        // Folded into the line they were a misread of (`was_it`).
        let gone: Vec<usize> = (0..self.tracks.len()).filter(|&j| self.tracks[j].reads.is_empty()).collect();
        for &g in gone.iter().rev() {
            self.tracks.remove(g);
            step.read.retain(|x| *x != g);
            for x in step.read.iter_mut().filter(|x| **x > g) {
                *x -= 1;
            }
        }
        step.done.sort_by_key(|tr| tr.first);
        step
    }

    /// Whether a line over line `j` was read both before and after its read
    /// `k`. Then no new line took its place there: one comes in on top, over
    /// both ("Scueedfecd > TidkibrnMrebblap" in the lowest place, read "Scue*cd
    /// > äiiB Tidn" twice on a bright view with the three over it the same as
    /// before: Quick Cash 2026-12-23 22:09, 2:18, one kill counted twice).
    fn held_from_above(&self, j: usize, k: usize) -> bool {
        let (before, after) = (self.tracks[j].reads[k - 1].t, self.tracks[j].reads[k].t);
        let above = |tr: &&FeedTrack| tr.slot < self.tracks[j].slot;
        after > before && self.tracks.iter().filter(above).any(|tr| tr.reads.iter().any(|r| r.t <= before) && tr.reads.iter().any(|r| r.t >= after))
    }

    /// Line `j` is read again, in `slot`: what was read only in this very place
    /// since its last read, and isn't up now, was `j` misread. A line can't
    /// move up, so `j` wasn't under it, and one it was over would be under it
    /// now ("DolrcihOhYcuulz > tiliij" two places down, then "DolrcihOhYcuulz >
    /// ErroatcetcHimuv" there: Monaco 2026-12-04 18:54, R1 7:15).
    fn was_it(&mut self, j: usize, slot: i32, read: &[usize]) {
        let last = self.tracks[j].last;
        for a in 0..self.tracks.len() {
            let ta = &self.tracks[a];
            if !read.contains(&a) && ta.first > last && !ta.reads.is_empty() && ta.span == (slot, slot) && (ta.reads.len() == 1 || ta.reads.iter().all(|r| self.tracks[j].fits(r, &Names::default(), false) >= 0)) {
                let reads = std::mem::take(&mut self.tracks[a].reads);
                self.tracks[j].reads.extend(reads);
                self.tracks[j].reads.sort_by_key(|x| x.t);
            }
        }
    }

    /// Whether `name` is a team's, or one the first look has read before, more
    /// than once.
    pub fn knows(&self, name: &str) -> bool {
        name.to_uppercase().starts_with("THE ") || self.names_read.0.iter().any(|(k, &n)| n >= 2 && name_similarity(k, name) >= 0.6)
    }

    /// A player of the round, known from elsewhere: as if read often before.
    pub fn meet(&mut self, name: &str) {
        self.names_read.0.insert(norm_alnum(name).to_uppercase(), 5);
    }

    /// Every read of the rows still on screen.
    pub fn names(&self) -> impl Iterator<Item = &FeedRead> {
        self.tracks.iter().flat_map(|t| t.reads.iter())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Also once more answers were asked for than are kept.
    #[test]
    fn a_comparison_kept_is_the_comparison() {
        let names: Vec<String> = ["HotGerere", "[ATUFK] HotGerere", "T0pBanan4", "Si#1umDufz", "", "Solet"].map(String::from).into_iter().chain((0..200).map(|i| format!("Name{}", i * 7))).collect();
        for _ in 0..2 {
            for (a, b) in names.iter().flat_map(|a| names.iter().map(move |b| (a, b))) {
                assert_eq!(name_similarity(a, b), crate::text::name_similarity(a, b), "{a} {b}");
            }
        }
    }

    /// A line first read in the gap over a known one was there already: it moves
    /// nothing (Galaxy 2026-12-05 19:09, R1 0:17, "Dorhoocz" counted twice).
    #[test]
    fn a_line_in_the_gap_over_a_known_one_is_not_new() {
        let mut feed = FeedStack::default();
        let at = |cy: f32, k: &str, v: &str| FeedRead { killer: k.into(), victim: v.into(), cy, ..Default::default() };
        feed.picture(1_000, vec![at(0.087, "notderere", "yacLoth")]);
        feed.picture(2_000, vec![at(0.028, "Kuurakeazzuh", "Dorhoocz")]);
        feed.picture(3_000, vec![at(0.032, "Je60iMoeMte", "Iotderere"), at(0.067, "KuurakZatthh", "Dorhoocz"), at(0.102, "HotGerer", "yacLoth")]);
        let mut lines: Vec<(i32, usize)> = feed.tracks.iter().map(|t| (t.slot, t.reads.len())).collect();
        lines.sort();
        assert_eq!(lines, [(0, 1), (1, 2), (2, 2)]);
    }

    /// A name nobody was read by before says nothing in a second look; a player
    /// the round has already does ("miutmrLutd" in the close look at DutmrLutd's
    /// elim: Skyway 2026-12-24 22:22, R2 10:49).
    #[test]
    fn a_player_of_the_round_is_known_from_the_start() {
        let mut feed = FeedStack::default();
        assert!(!feed.knows("miutmrLutd"));
        feed.meet("DutmrLutd");
        assert!(feed.knows("miutmrLutd") && !feed.knows("7.7 met"));
    }

    /// A new line on top not read yet moves the ones under it a picture later:
    /// a line first read meanwhile moves with them and stays one (Quick Cash
    /// 2026-12-04 16:00, R1 5:12, "HotGerere > Ryo" counted twice).
    #[test]
    fn a_line_first_read_before_its_move_is_known_stays_one() {
        let mut feed = FeedStack::default();
        let at = |place: i32, k: &str, v: &str| FeedRead { killer: k.into(), victim: v.into(), cy: ROW_TOP + place as f32 * ROW_PITCH, ..Default::default() };
        feed.picture(1_000, vec![at(0, "Billy", "Rurbeuni")]);
        feed.picture(2_000, vec![at(1, "Billy", "Rurbeuni"), at(2, "HotGerere", "Ryo")]);
        feed.picture(3_000, vec![at(0, "Max", "Mpvnu"), at(1, "Billy", "Rurbeuni"), at(2, "seteha", "Ryo")]);
        let mut lines: Vec<(i32, usize)> = feed.tracks.iter().map(|t| (t.slot, t.reads.len())).collect();
        lines.sort();
        assert_eq!(lines, vec![(0, 1), (1, 3), (2, 2)]);
    }

    /// One garbled read of a line, taken for a new one on top of it: the next
    /// good read is the line again, in its place, and the garble is its too
    /// (Quick Cash 2026-12-04 00:53, R1 3:16, "fijéiJ > urbe*r" between two reads
    /// of "HotGerere > Rurbeuni", counted twice).
    #[test]
    fn a_garbled_read_does_not_move_the_line_it_is_of() {
        use crate::feedicon::FeedIcon::{Kill, Revive};
        let mut feed = FeedStack::default();
        let at = |k: &str, v: &str, icon| FeedRead { killer: k.into(), victim: v.into(), cy: ROW_TOP, icon, killer_clear: Some(1_000.0), victim_clear: Some(1_000.0), ..Default::default() };
        feed.picture(1_000, vec![at("HotGerere", "Rurbeuni", Some(Kill))]);
        feed.picture(2_000, vec![at("HotGerere", "Rurbeuni", Some(Kill))]);
        feed.picture(3_000, vec![at("fijeij", "Rovvuk", Some(Revive))]);
        assert_eq!(feed.tracks.len(), 2, "the garble is taken for a line of its own at first");
        feed.picture(4_000, vec![at("HotGerere", "Rurbeuni", None)]);
        let lines: Vec<(i32, usize)> = feed.tracks.iter().map(|t| (t.slot, t.reads.len())).collect();
        assert_eq!(lines, vec![(0, 4)]);
    }

    fn wide_read(t: i64, k: &str, v: &str, wide: (f32, f32, f32)) -> FeedRead {
        FeedRead { t, killer: k.into(), victim: v.into(), cy: ROW_TOP, wide: Some(wide), ..Default::default() }
    }

    /// The same, the second read a little wrong at first: the garble of a player of
    /// the round names them too (Kyoto 2026-12-30 21:32, R2, 21:55:03 and 21:55:10).
    #[test]
    fn a_garbled_new_victim_as_wide_as_the_last_is_a_new_line() {
        let mut feed = FeedStack::default();
        feed.meet("SmurdVummiom");
        feed.meet("1Sellohoyham");
        let wide = (0.042, 0.0935, 0.871);
        let said = ["ISellohoyham", "", "ISellohoyham", "hoyhamQ", "ISellohoyham", "ISellohoyham", "ISellohoyham", "SmüŮdV ciom", "SmordVumroc", "SmurdVummiop", "SmurdVummiop", "SmurdVummiom"];
        let mut done = Vec::new();
        for (t, v) in (1..).zip(said) {
            done.extend(feed.picture(t * 1_000, vec![wide_read(t * 1_000, "HotGerere", v, wide)]).done);
        }
        done.extend(feed.finish().done);
        let lines: Vec<(i64, String)> = done.iter().map(|t| (t.first, t.victim(&|_| true).0)).collect();
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].0 == 1_000 && lines[0].1 == "ISellohoyham" && (8_000..=9_000).contains(&lines[1].0) && lines[1].1.starts_with("SmurdVummio"), "{lines:?}");
    }

    /// Two victims as wide as each other, one after the other in one place.
    #[test]
    fn a_new_victim_as_wide_as_the_last_is_a_new_line() {
        let mut feed = FeedStack::default();
        let wide = (0.042, 0.0935, 0.871);
        for t in 0..2 {
            feed.names_read.0.insert("DMCACCAM".into(), 2 + t);
        }
        for t in 1..=7 {
            feed.picture(t * 1_000, vec![wide_read(t * 1_000, "HotGerere", "DutmrLutd", wide)]);
        }
        feed.picture(8_000, vec![]);
        feed.picture(9_000, vec![]);
        for t in 10..=13 {
            feed.picture(t * 1_000, vec![wide_read(t * 1_000, "HotGerere", "Dm.Caccam", wide)]);
        }
        let mut step = feed.finish();
        step.done.retain(|t| !t.reads.is_empty());
        assert!(step.done.iter().any(|t| t.reads.iter().all(|r| r.victim == "Dm.Caccam") && t.reads.len() == 4), "{:?}", step.done.iter().map(|t| t.reads.len()).collect::<Vec<_>>());
    }

    /// A name that reads as another garble in each picture for a while is one line.
    #[test]
    fn a_name_garbled_two_ways_is_no_new_line() {
        let mut feed = FeedStack::default();
        for (i, k) in ["Bicge", "Bicge", "airt", "kitt", "Bicge", "Bicge", "Bicge"].iter().enumerate() {
            let t = 1_000 + i as i64 * 1_000;
            assert!(feed.picture(t, vec![FeedRead { t, killer: k.to_string(), victim: "GilgoZxussirz".into(), cy: ROW_TOP, ..Default::default() }]).done.is_empty());
        }
        assert_eq!(feed.tracks.iter().map(|t| t.reads.len()).collect::<Vec<_>>(), vec![7]);
    }

    /// A line whose icon isn't read comes in under a new one, both in one picture
    /// ("The Shock & Awe" wiped over SadU's own grenade, white on a white wall:
    /// Monaco 2026-12-23 23:18, R3 8:23). A name plate has empty places over it.
    #[test]
    fn a_bare_name_is_a_line_only_where_the_feed_has_no_gap() {
        let bare = |t: i64, place: i32, v: &str| FeedRead { t, victim: v.into(), cy: ROW_TOP + place as f32 * ROW_PITCH, bare: Some(0.9645), ..Default::default() };
        let (mut feed, mut plate) = (FeedStack::default(), FeedStack::default());
        for t in [1_000, 2_000, 3_000] {
            feed.picture(t, vec![FeedRead { t, victim: "The Shock Awe".into(), cy: ROW_TOP, ..Default::default() }, bare(t, 1, "SadU")]);
            plate.picture(t, vec![bare(t, 3, "Dauynurkica")]);
        }
        assert_eq!(feed.tracks.iter().map(|t| t.reads.len()).collect::<Vec<_>>(), vec![3, 3]);
        assert!(plate.tracks.is_empty());
    }

    /// The lowest line read as other letters twice, the ones over it as before:
    /// no new line can have come in between (Quick Cash 2026-12-23 22:09, 2:18).
    #[test]
    fn no_new_line_comes_in_under_one_that_stays() {
        let mut feed = FeedStack::default();
        let at = |t: i64, place: i32, k: &str, v: &str| FeedRead { t, killer: k.into(), victim: v.into(), cy: ROW_TOP + place as f32 * ROW_PITCH, ..Default::default() };
        for (i, v) in ["TidkibrnMrebblap", "TidkibrnMrebblap", "TidkibrnMrebblap", "tiXB ITidkinr", "tiXB ITidkinr"].iter().enumerate() {
            let t = 1_000 + i as i64 * 1_000;
            feed.picture(t, vec![at(t, 0, "Dm.Caccam", "Scueedfecd"), at(t, 1, "Scueedfecd", v)]);
        }
        let mut lines: Vec<(i32, usize)> = feed.tracks.iter().map(|t| (t.slot, t.reads.len())).collect();
        lines.sort();
        assert_eq!(lines, vec![(0, 5), (1, 5)]);
    }

    /// `FeedTrack::tail` as its words say it, every pair compared anew.
    fn tail_in_words(tr: &FeedTrack, names: &Names) -> usize {
        let unlike_all = |k: usize| {
            let (before, new) = tr.reads.split_at(k);
            let sure: Vec<&FeedRead> = FeedTrack::agreeing(before).collect();
            let sure = if sure.is_empty() { before.iter().collect() } else { sure };
            new.iter().all(|x| !sure.iter().any(|y| names.one_line(x, y)))
        };
        (1..tr.reads.len()).find(|&k| unlike_all(k)).unwrap_or(0)
    }

    /// Lines of up to 12 reads, their names picked from good, garbled, halved
    /// and missing ones: the same turn is found, wherever it is.
    #[test]
    fn a_line_turns_where_every_pair_compared_says_it_does() {
        let killers = ["HotGerere", "H0tGerere", "Cku", "SIZZAN", "SOOC", "SIZZAN_SOOC", "", "Gunhilda"];
        let victims = ["Ivar", "Gunhilda", "Gunhi1da", "Mpvnu", "", "hduc", "XuumXihduc"];
        let names = Names([("SIZZANSOOC".to_string(), 3), ("HOTGERERE".to_string(), 9)].into());
        let mut seed = 7u32;
        let mut pick = |n: usize| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as usize % n
        };
        let mut turns = 0;
        for _ in 0..3_000 {
            // Half of them stay one line, half turn into another midway.
            let (n, few, turns_over) = (1 + pick(12), 1 + pick(3), pick(2) == 0);
            let from = (pick(killers.len()), pick(victims.len()));
            let reads: Vec<FeedRead> = (0..n)
                .map(|i| {
                    let turned = if turns_over && i * 2 >= n { 3 } else { 0 };
                    FeedRead { t: i as i64, killer: killers[(from.0 + turned + pick(few)) % killers.len()].into(), victim: victims[(from.1 + turned + pick(few)) % victims.len()].into(), ..Default::default() }
                })
                .collect();
            let tr = FeedTrack { reads, first: 0, last: n as i64, slot: 0, read_slot: 0, span: (0, 0), blind_at: 0, mine_done: None };
            let k = tail_in_words(&tr, &names);
            assert_eq!(tr.tail(&names), k, "{:?}", tr.reads.iter().map(|r| (&r.killer, &r.victim)).collect::<Vec<_>>());
            turns += (k > 0) as usize;
        }
        assert!((300..2_700).contains(&turns), "{turns} of 3000 turned: too few of one kind to tell");
    }
}
