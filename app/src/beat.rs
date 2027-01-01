//! When an elim, a save or a steal of yours really was. The game is read about once a
//! second, so its time in the report is up to a second and more after it. For the few
//! the montage shows (`crate::action`) the video is read closely, only around that
//! time: the marks round the crosshair turn red with the elim, and right after that the
//! name of who it was comes up. The defibrillator's number goes down as it brings
//! somebody back, and "STEAL" goes away as the cashout is yours. Kept in the report.

use std::ops::ControlFlow::Continue;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::action::{Deed, What};
use crate::detector::{TITLE_PLACE, title_word};
use crate::madewith::DEFIB;
use crate::ocr::{Image, Ocr, Prepared, recognize_plain, recognize_popup_layers};
use crate::session::Session;
use crate::slots::{CORNER, COUNT, Row};
use crate::stage::Film;
use crate::store::Store;
use crate::text::name_similarity;

/// It is at most this long before the time it was first read; read this often.
const EARLY_MS: i64 = 1_700;
/// Saves and steals are known by lines that can wait longer.
const EARLIER_MS: i64 = 2_600;
const STEP_MS: i64 = 300;
/// Its pop-up may wait behind another one, up to this long after that time.
const LATE_MS: i64 = 1_600;
/// Pictures are kept this much longer: when a pop-up went.
const AFTER_MS: i64 = 600;
/// Stretches this close together are looked at in one go.
const JOIN_MS: i64 = 2_500;
/// How much of a name has to be read right.
const LIKE: f32 = 0.6;
/// The row of the pop-ups' titles, where the frames are compared.
const TITLE_BOX: [f32; 4] = [0.3, 0.645, 0.7, 0.69];

/// Where the prompt for a steal stands, right of its key.
const PROMPT_BOX: [f32; 4] = [0.46, 0.578, 0.56, 0.608];

/// From when on it is looked for.
fn early(d: &Deed) -> i64 {
    d.seen_ms - if d.what.is_elim() { EARLY_MS } else { EARLIER_MS }
}

/// From when on the pictures are looked at for them: the name of an elim can be the
/// first thing found and have waited itself, so its marks can be that much earlier.
fn start(part: &[Deed]) -> i64 {
    part.iter().map(|d| early(d) - if d.what.is_elim() { EARLY_MS } else { 0 }).min().unwrap_or(0)
}

/// Bump when more of it can be found: those of the montage whose moment wasn't are
/// looked at again. What was found stays, as the video may have been made smaller since.
const LOOK: u32 = 2;
/// Since this one what was found is right.
const RIGHT: u32 = 1;
/// The same moment, found twice: two frames.
const SAME_MS: i64 = 70;

/// An elim, save or steal of yours as the video shows it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Beat {
    #[serde(default)]
    look: u32,
    #[serde(default, skip_serializing_if = "What::is_elim")]
    what: What,
    /// The time it has in the report.
    pub read_ms: i64,
    /// The marks turn red, the number goes down, or "STEAL" goes away. None: not found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit_ms: Option<i64>,
    /// Of an elim: from when to when its pop-up shows its title. None: not found; still
    /// there where the look ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gone_ms: Option<i64>,
}

impl Beat {
    pub fn new(read_ms: i64, hit_ms: Option<i64>, up_ms: Option<i64>, gone_ms: Option<i64>) -> Self {
        Beat { look: LOOK, what: What::Elim, read_ms, hit_ms, up_ms, gone_ms }
    }

    /// Of a save or a steal.
    pub(crate) fn at(d: &Deed, hit_ms: Option<i64>) -> Self {
        Beat { what: d.what, ..Beat::new(d.t_ms, hit_ms, None, None) }
    }

    pub(crate) fn is_of(&self, d: &Deed) -> bool {
        (self.what, self.read_ms) == (d.what, d.t_ms)
    }

    /// Of the elim read at `t`.
    pub(crate) fn elim_at(&self, t: i64) -> bool {
        self.what.is_elim() && self.read_ms == t
    }

    /// Nothing more of it can be found.
    pub(crate) fn now(&self) -> bool {
        self.look == LOOK || self.right() && self.hit_ms.is_some()
    }

    /// What it says can be used, until it is looked at again too.
    pub(crate) fn right(&self) -> bool {
        self.look >= RIGHT
    }

    /// Looked at again: what was known stays, what was missing is filled in.
    fn over(self, was: Option<&Beat>) -> Self {
        let Some(o) = was.filter(|o| o.right()) else { return self };
        Beat { hit_ms: o.hit_ms.or(self.hit_ms), up_ms: o.up_ms.or(self.up_ms), gone_ms: o.gone_ms.or(self.gone_ms), ..self }
    }
}

/// A pop-up's title as the video shows it: from the first picture to the last
/// (None: it still stands at the end).
#[derive(Debug, Clone, PartialEq)]
struct Title {
    /// "TEAM WIPE" comes in place of your elim's when it was the last of a team; it
    /// can be for a teammate's too.
    wipe: bool,
    names: Vec<String>,
    up_ms: i64,
    gone_ms: Option<i64>,
    /// It stood there from the first picture on: it came up earlier.
    before: bool,
}

/// The brightness of the title's row in one frame.
struct Band {
    ms: i64,
    light: Vec<u8>,
}

/// Where a title's word was read: which band, and from which column to which.
struct Read {
    ms: i64,
    wipe: bool,
    name: String,
    across: (f32, f32),
}

/// The titles, from where their word was read and the frames around that: its
/// letters are lighter than what is right beside them, from the frame it fades in.
fn titles(bands: &[Band], width: usize, reads: &[Read]) -> Vec<Title> {
    let mut out: Vec<Title> = Vec::new();
    for r in reads {
        if let Some(t) = out.last_mut().filter(|t| t.wipe == r.wipe && t.up_ms <= r.ms && t.gone_ms.is_none_or(|g| r.ms < g)) {
            t.names.push(r.name.clone());
            continue;
        }
        let Some(k) = bands.iter().position(|b| b.ms >= r.ms) else { continue };
        let (a, z) = ((r.across.0 * width as f32) as usize, ((r.across.1 * width as f32) as usize).min(width));
        let mask = letters(&bands[k].light, width, (a, z));
        let much = |b: &Band| shows(&b.light, &mask);
        let full = much(&bands[k]);
        // Hardly to be told from the wall behind it: as it was read, then.
        let (first, last) = if full < SURE {
            (k, reads.iter().filter(|o| o.ms >= r.ms && o.wipe == r.wipe).last().and_then(|o| bands.iter().position(|b| b.ms >= o.ms)))
        } else {
            let there = |b: &Band| much(b) > full * 0.75;
            // A flash over it for a moment isn't its end.
            let ends = |i: usize, step: i64| (1..=GAP).all(|n| usize::try_from(i as i64 + step * n).ok().and_then(|j| bands.get(j)).is_none_or(|b| !there(b)));
            let mut first = k;
            while first > 0 && !ends(first, -1) {
                first -= 1;
            }
            let mut last = k;
            while last + 1 < bands.len() && !ends(last, 1) {
                last += 1;
            }
            while !there(&bands[first]) {
                first += 1;
            }
            (first, Some(last))
        };
        let gone_ms = last.filter(|&l| l + 1 < bands.len()).map(|l| bands[l + 1].ms);
        out.push(Title { wipe: r.wipe, names: vec![r.name.clone()], up_ms: bands[first].ms, gone_ms, before: first == 0 });
    }
    out
}

/// So many frames in a row without it: it's gone.
const GAP: i64 = 4;
/// So much of the letters' edges has to be there.
const SURE: f32 = 0.65;

/// Which points of the row are its letters.
fn letters(light: &[u8], width: usize, (a, z): (usize, usize)) -> Vec<Option<bool>> {
    let inside = |i: usize| (a..z).contains(&(i % width));
    let of = || light.iter().enumerate().filter(|(i, _)| inside(*i)).map(|(_, v)| *v as f32);
    let (mean, most) = (of().sum::<f32>() / of().count().max(1) as f32, of().fold(0.0, f32::max));
    let line = (mean + most) / 2.0;
    light.iter().enumerate().map(|(i, v)| inside(i).then_some(*v as f32 > line)).collect()
}

/// How much of the letters' edges is there: the letter lighter than what is right
/// beside it, whatever that is.
fn shows(light: &[u8], mask: &[Option<bool>]) -> f32 {
    let (mut all, mut there) = (0u32, 0u32);
    for i in 1..mask.len() {
        if let (Some(a), Some(b)) = (mask[i - 1], mask[i]) && a != b {
            let (on, off) = if a { (light[i - 1], light[i]) } else { (light[i], light[i - 1]) };
            all += 1;
            there += (on as i32 - off as i32 > 5) as u32;
        }
    }
    there as f32 / all.max(1) as f32
}

fn like(name: &str, raw: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let bare = crate::text::strip_tag_fuzzy(raw);
    name_similarity(name, raw).max(name_similarity(name, &bare)) >= LIKE
}

/// Which title is whose, each for one: by its name, else the last one that was up
/// when it was read, else the first after that (it waited behind another).
fn own(elims: &[Deed], titles: &[Title], red: &[i64]) -> Vec<Beat> {
    let mut left: Vec<&Title> = titles.iter().filter(|t| !t.before).collect();
    let mut out: Vec<Option<&Title>> = vec![None; elims.len()];
    for by_name in [true, false] {
        for (i, a) in elims.iter().enumerate() {
            if out[i].is_some() {
                continue;
            }
            let can = |t: &&&Title| (early(a)..=a.t_ms + LATE_MS).contains(&t.up_ms);
            let found = if by_name {
                left.iter().filter(can).find(|t| t.names.iter().any(|n| like(a.name.as_deref().unwrap_or(""), n)))
            } else {
                left.iter().filter(can).min_by_key(|t| (t.wipe, t.up_ms > a.t_ms, (t.up_ms - a.t_ms).abs()))
            };
            out[i] = found.copied();
            left.retain(|t| out[i].is_none_or(|o| !std::ptr::eq(*t, o)));
        }
    }
    let ups: Vec<Option<i64>> = out.iter().map(|t| t.map(|t| t.up_ms)).collect();
    elims.iter().zip(out).zip(hits(elims, &ups, red)).map(|((e, t), hit)| Beat::new(e.t_ms, hit, t.map(|t| t.up_ms), t.and_then(|t| t.gone_ms))).collect()
}

/// Which red is whose, each for one: the one right before its name, else the last
/// before the elim was known at all (its name waited, or wasn't found). That can be
/// long before its name, and the report's time later still.
fn hits(elims: &[Deed], ups: &[Option<i64>], red: &[i64]) -> Vec<Option<i64>> {
    let mut left = red.to_vec();
    let mut out = vec![None; elims.len()];
    for right_before in [true, false] {
        for (i, e) in elims.iter().enumerate().filter(|(i, _)| ups[*i].is_some() || !right_before) {
            if out[i].is_some() {
                continue;
            }
            let end = ups[i].map_or(e.t_ms, |up| up.min(e.t_ms)) + 50;
            let from = if right_before { end - 50 - NAMED_IN_MS } else { ups[i].map_or(e.seen_ms, |up| up.min(e.seen_ms)) - EARLY_MS };
            out[i] = left.iter().copied().filter(|r| (from..=end).contains(r)).max();
            left.retain(|r| Some(*r) != out[i]);
        }
    }
    out
}

/// Of saves or of steals: which of these times is whose, each for one, the last before
/// it was known.
fn before(deeds: &[Deed], times: &[i64]) -> Vec<Beat> {
    let mut left = times.to_vec();
    let mut one = |d: &Deed| {
        let at = left.iter().copied().filter(|t| (early(d)..=d.t_ms + 50).contains(t)).max();
        left.retain(|t| Some(*t) != at);
        Beat::at(d, at)
    };
    let mut out: Vec<Beat> = deeds.iter().rev().map(&mut one).collect();
    out.reverse();
    out
}

/// When the big number of what is in hand (`Row::count`) went to another one, out of the
/// frames that show it in hand: the first that shows what the last one does.
fn counted(counts: &[(i64, Vec<u8>)]) -> Vec<i64> {
    let turn = |l: &[(i64, Vec<u8>)]| {
        let (_, last) = l.last().filter(|l| NUMBER.contains(&inked(&l.1)))?;
        let first = l.iter().position(|b| alike(&b.1, last))?;
        (first > 0).then_some(l[first].0)
    };
    counts.chunk_by(|a, b| b.0 - a.0 <= AWAY_MS).filter_map(turn).collect()
}

/// Not in hand for this long: it was put away.
const AWAY_MS: i64 = 200;
/// White as the number is, and how many points of its box a number has.
const INK: u8 = 195;
const NUMBER: std::ops::Range<usize> = 80..700;

fn inked(l: &[u8]) -> usize {
    l.iter().filter(|v| **v > INK).count()
}

/// The same number: it sways in its box by a few points. The same one is at least 0.89
/// alike, 0 and 1 are 0.62 (14 saves, December 22 to 24).
fn alike(a: &[u8], b: &[u8]) -> bool {
    const BY: i32 = 4;
    let (w, h) = (COUNT.0 as i32, COUNT.1 as i32);
    let on = |l: &[u8], x: i32, y: i32| (0..w).contains(&x) && (0..h).contains(&y) && l[(y * w + x) as usize] > INK;
    let both = |dx: i32, dy: i32| (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|&(x, y)| on(a, x, y) && on(b, x + dx, y + dy)).count();
    let most = (-BY..=BY).flat_map(|dy| (-BY..=BY).map(move |dx| (dx, dy))).map(|(dx, dy)| both(dx, dy)).max().unwrap_or(0);
    8 * most > 3 * (inked(a) + inked(b))
}

/// Its name comes up this soon after the elim when nothing else is there.
const NAMED_IN_MS: i64 = 250;
/// The marks are red for this long.
const RED_MS: std::ops::RangeInclusive<i64> = 60..=300;
/// How far out from the crosshair each of the four marks is looked for, and how
/// much of that is red in one, in thousandths of the picture's height.
const MARK: std::ops::Range<i32> = 14..72;
const LONG: usize = 8;

/// The marks round the crosshair are red: four thin strokes on the diagonals, of
/// which one may be lost in the picture. An ordinary hit's are white, and in a picture
/// that is red all over nothing is red only there. In the picture's middle, whatever its shape.
fn marked(w: usize, h: usize, yuv: impl Fn(usize, usize) -> Option<(u8, u8, u8)>) -> bool {
    let at = |x: i32, y: i32| {
        let on = |mid: usize, v: i32| (mid as i32 / 2 + v * h as i32 / 1_000).max(0) as usize;
        yuv(on(w, x), on(h, y)).is_some_and(|(y, u, v)| {
            let (r, g, b) = crate::align::yuv_rgb(y, u, v);
            r > 105.0 && r > 1.9 * g && r > 1.7 * b
        })
    };
    let marks = [(1, 1), (1, -1), (-1, 1), (-1, -1)].into_iter().filter(|&(sx, sy)| {
        let (mut run, mut most, mut gap) = (0, 0, true);
        for d in MARK {
            // Across the stroke, and beside it on both sides.
            let red = |k: i32| at(sx * (d + k), sy * (d - k));
            // One point of it can be lost: the video keeps colours only half as fine.
            (run, gap) = match (-3..=3).any(red) && ![-9, 9].into_iter().any(red) {
                true => (run + 1, false),
                false => (if gap { 0 } else { run }, true),
            };
            most = most.max(run);
        }
        most >= LONG
    });
    marks.count() >= 3
}

/// When the marks turned red, out of the times of the frames in which they are.
fn turned(red: &[i64], frame: i64) -> Vec<i64> {
    let runs = red.chunk_by(|a, b| b - a <= frame * 5 / 2);
    runs.filter(|r| RED_MS.contains(&(r[r.len() - 1] - r[0]))).map(|r| r[0]).collect()
}

/// Stretches to look at: which of `wants` are in each.
fn stretches(wants: &[Deed]) -> Vec<Vec<Deed>> {
    let mut l = wants.to_vec();
    l.sort_by_key(|d| d.t_ms);
    let mut out: Vec<Vec<Deed>> = Vec::new();
    for d in l {
        match out.last_mut() {
            Some(s) if early(&d) - s[s.len() - 1].t_ms - LATE_MS <= JOIN_MS => s.push(d),
            _ => out.push(vec![d]),
        }
    }
    out
}

/// What it takes to look closely at the video of a game, opened once for all of its
/// highlights.
struct Eyes<'a> {
    film: Film<'a>,
    ocr: Ocr,
    prof: crate::hud::HudProfile,
    /// When what was found before happened, and when its names came up: no other's.
    taken: (Vec<i64>, Vec<i64>),
}

/// Is `ms` none of these?
fn free(taken: &[i64], ms: i64) -> bool {
    taken.iter().all(|t| (t - ms).abs() > SAME_MS)
}

impl<'a> Eyes<'a> {
    fn of(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf, stop: &'a dyn Fn() -> bool) -> Result<Self> {
        let done = || s.beats.iter().filter(|b| b.now());
        let taken = (done().filter_map(|b| b.hit_ms).collect(), done().filter_map(|b| b.up_ms).collect());
        Ok(Eyes { film: Film::of(s, chunk_path, stop), ocr: Ocr::new()?, prof: crate::hud::HudProfile::default_profile(), taken })
    }
}

/// Looks for each of `wants` in the video. An error when it is to stop; one whose
/// video can't be read is left out.
fn find(Eyes { film, ocr, prof, taken }: &Eyes, wants: &[Deed]) -> Result<Vec<Beat>> {
    let Some(def) = prof.def.regions.get("center") else { bail!("no place for the pop-ups") };
    let mut out = Vec::new();
    for part in stretches(wants) {
        let near = |ms: i64| part.iter().any(|d| (early(d)..=d.t_ms + LATE_MS).contains(&ms));
        let (from, to) = (start(&part), part[part.len() - 1].t_ms + LATE_MS + AFTER_MS);
        let (mut bands, mut width, mut reads) = (Vec::<Band>::new(), 0, Vec::<Read>::new());
        let mut red = Vec::new();
        let has = |w: What| part.iter().any(|d| d.what == w);
        let (elims, saves, steals) = (has(What::Elim), has(What::Save), has(What::Steal));
        let (mut asks, mut asked, mut wide) = (Vec::<Band>::new(), Vec::<Read>::new(), 0);
        // What is in hand is only named again when it's another slot.
        let (mut counts, mut hand) = (Vec::new(), None);
        let (mut due, mut wrong) = (from, None);
        film.frames(from, to, |ms, f| {
            let band = |of: [f32; 4]| {
                let r = crate::layout::on_frame(&f.layout, f.w as u32, f.h as u32).edges(of, crate::ocr::hud_anchor("center"));
                let (x, y) = ([r[0], r[2]].map(|v| (v * f.w as f32) as usize), [r[1], r[3]].map(|v| (v * f.h as f32) as usize));
                // Every second point is enough.
                let light = (y[0]..y[1]).step_by(2).flat_map(|y| (x[0]..x[1]).step_by(2).map(move |x| (x, y))).map(|(x, y)| f.yuv(x, y).map_or(0, |p| p.0)).collect();
                ((x[0]..x[1]).step_by(2).count(), Band { ms, light })
            };
            let (w, b) = band(TITLE_BOX);
            width = w;
            bands.push(b);
            if steals {
                let (w, b) = band(PROMPT_BOX);
                wide = w;
                asks.push(b);
            }
            if saves {
                let row = Row::of(f, CORNER);
                hand = row.as_ref().map(|r| match hand {
                    Some((n, is)) if n == r.hand && is => (n, is),
                    _ => (r.hand, r.kinds(std::array::from_fn(|n| n == r.hand), crate::killicon::ANY)[r.hand] == [DEFIB]),
                });
                if let (Some(r), Some((_, true))) = (row, hand) {
                    counts.push((ms, r.count(f)));
                }
            }
            if marked(f.w, f.h, |x, y| f.yuv(x, y)) {
                red.push(ms);
            }
            // A save is found by its number alone: nothing to read.
            if ms < due || !near(ms) || !(elims || steals) {
                return Continue(());
            }
            due = ms + STEP_MS - 15;
            let raw = Arc::new(Image { width: f.w as u32, height: f.h as u32, bgra: f.to_bgra() });
            let ready = Prepared::new(&raw, &f.layout);
            let img = ready.install();
            // The titles come from the pop-ups' own colours.
            match recognize_popup_layers(ocr, img, def.scale) {
                Ok(lines) => reads.extend(lines.iter().filter_map(|l| title(ms, l))),
                Err(e) => wrong = Some(e),
            }
            // The prompt stands above the pop-ups.
            if steals {
                match recognize_plain(ocr, "center", def.rect, def.scale, img) {
                    Ok(lines) => asked.extend(lines.iter().filter_map(|l| prompt(ms, l))),
                    Err(e) => wrong = Some(e),
                }
            }
            Continue(())
        })?;
        if let Some(e) = wrong {
            log::warn!("beat: {e:#}");
        }
        if bands.is_empty() {
            continue;
        }
        let mut titles = titles(&bands, width, &reads);
        titles.retain(|t| free(&taken.1, t.up_ms));
        let mut red = turned(&red, (bands[bands.len() - 1].ms - bands[0].ms) / bands.len() as i64);
        red.retain(|t| free(&taken.0, *t));
        log::debug!("beat: {titles:?}, red {red:?}");
        let of = |w: What| part.iter().filter(|d| d.what == w).cloned().collect::<Vec<_>>();
        out.extend(own(&of(What::Elim), &titles, &red));
        if saves {
            let l = counted(&counts);
            log::debug!("beat: number went down {l:?}");
            out.extend(before(&of(What::Save), &l));
        }
        if steals {
            let l: Vec<i64> = self::titles(&asks, wide, &asked).iter().filter_map(|t| t.gone_ms).collect();
            log::debug!("beat: steal went away {l:?}");
            out.extend(before(&of(What::Steal), &l));
        }
    }
    Ok(out)
}

/// The title of the pop-up of an elim of yours, if the line is one.
fn title(ms: i64, l: &crate::types::OcrLine) -> Option<Read> {
    if !l.words.iter().any(|w| TITLE_PLACE.contains(&w.y)) {
        return None;
    }
    let (i, wipe) = l.words.iter().enumerate().find_map(|(i, w)| {
        let wipe = w.text.eq_ignore_ascii_case("WIPE");
        (wipe || title_word(&w.text) == Some("elim")).then_some((i, wipe))
    })?;
    let word = &l.words[i];
    let name = l.words[i + 1..].iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
    Some(Read { ms, wipe, name, across: across(word, TITLE_BOX) })
}

/// "STEAL" where the game asks for it.
fn prompt(ms: i64, l: &crate::types::OcrLine) -> Option<Read> {
    let word = l.words.iter().find(|w| (PROMPT_BOX[1]..PROMPT_BOX[3]).contains(&(w.y + w.h / 2.0)) && w.x > PROMPT_BOX[0] && w.x + w.w < PROMPT_BOX[2] && crate::text::levenshtein(&w.text.to_uppercase(), "STEAL") <= 1)?;
    Some(Read { ms, wipe: false, name: String::new(), across: across(word, PROMPT_BOX) })
}

/// From where to where a word goes in one of the boxes.
fn across(w: &crate::types::OcrWord, of: [f32; 4]) -> (f32, f32) {
    let on = |x: f32| ((x - of[0]) / (of[2] - of[0])).clamp(0.0, 1.0);
    (on(w.x), on(w.x + w.w))
}

/// The highlights of a finished, read game in which something is still to be looked at.
fn left(store: &Store, s: &Session) -> Vec<i64> {
    if s.ended_ms.is_none() || s.footage_deleted || crate::postmatch::pending(s) {
        return Vec::new();
    }
    store.moments(s).iter().filter(|m| m.watch && m.rough).map(|m| m.at_ms).collect()
}

pub fn wanted(store: &Store, s: &Session) -> bool {
    !left(store, s).is_empty()
}

/// Looks at all of them, so the montage knows every play before it chooses. True if
/// anything was kept. An error when `stop` says so.
pub fn run(store: &Store, id: &str, stop: &(dyn Fn() -> bool + Sync)) -> Result<bool> {
    if !store.session_path(id).exists() {
        return Ok(false);
    }
    let any = first_looks(store, id, stop)?;
    // What those found can bring another one near.
    // What else is done after a read doesn't wait for it.
    keep(store, id, &left(store, &store.load_session(id)?), stop).map(|b| b | any).or_else(|e| {
        if stop() {
            return Err(e);
        }
        log::warn!("beat {id}: {e:#}");
        Ok(true)
    })
}

/// The highlights of a game looked at for the first time, some side by side.
fn first_looks(store: &Store, id: &str, stop: &(dyn Fn() -> bool + Sync)) -> Result<bool> {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let s = store.load_session(id)?;
    let mut all: Vec<Vec<Deed>> = Vec::new();
    for at_ms in left(store, &s) {
        // One that is in two highlights is looked at once.
        let new = wants(store, &s, at_ms).into_iter().filter(|d| !all.iter().flatten().any(|o| (o.what, o.t_ms) == (d.what, d.t_ms))).collect();
        all.push(new);
    }
    all.retain(|l| !l.is_empty());
    // Each has its share, and opens the video once for all of it.
    let shares: Vec<Vec<&Vec<Deed>>> = (0..AT_ONCE.min(all.len())).map(|n| all.iter().skip(n).step_by(AT_ONCE).collect()).collect();
    let found = crate::readahead::each(&shares, AT_ONCE, stop, |share, stop| {
        let mut found = Vec::new();
        let eyes = Eyes::of(&s, &|f| store.chunk_path(f), stop).inspect_err(|e| log::warn!("beat {id}: {e:#}"));
        for l in share.iter().filter(|_| eyes.is_ok()) {
            if stop() {
                break;
            }
            found.extend(eyes.as_ref().ok().and_then(|x| find_timed(x, id, l).inspect_err(|e| log::warn!("beat {id}: {e:#}")).ok()).into_iter().flatten());
        }
        found
    });
    // (Those that are done are kept when a game starts meanwhile.)
    let found: Vec<Beat> = found.into_iter().flatten().collect();
    let any = !found.is_empty();
    if any {
        put(store, id, found)?;
    }
    if stop() {
        bail!("stopped");
    }
    Ok(any)
}

/// So many highlights are looked at side by side.
const AT_ONCE: usize = 3;

/// One look at a game at a time.
static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Only those of what the report has now: another read has other times, and one left
/// over would keep its moment from the elim it is.
pub(crate) fn keep_known(s: &mut Session) {
    let all = crate::moments::all_deeds(s);
    s.beats.retain(|b| all.iter().any(|d| b.is_of(d)));
}

/// What is still to be looked at in the highlight at `at_ms`.
fn wants(store: &Store, s: &Session, at_ms: i64) -> Vec<Deed> {
    store.moments(s).iter().find(|x| x.at_ms == at_ms).map(|x| crate::moments::to_look_at(s, x)).unwrap_or_default()
}

fn find_timed(eyes: &Eyes, id: &str, wants: &[Deed]) -> Result<Vec<Beat>> {
    let t = std::time::Instant::now();
    let found = find(eyes, wants)?;
    log::info!("beat {id}: {} of {} found in {:.2} s", found.iter().filter(|b| b.hit_ms.is_some()).count(), wants.len(), t.elapsed().as_secs_f32());
    Ok(found)
}

/// Into the report.
fn put(store: &Store, id: &str, found: Vec<Beat>) -> Result<Session> {
    let edited = store.edit(id, |s| {
        add(&mut s.beats, found);
        Ok(())
    })?;
    Ok(edited.0)
}

fn add(beats: &mut Vec<Beat>, found: Vec<Beat>) {
    let same = |a: &Beat, b: &Beat| (a.what, a.read_ms) == (b.what, b.read_ms);
    let whole = |b: Beat| {
        let was = beats.iter().find(|o| same(o, &b));
        b.over(was)
    };
    let found: Vec<Beat> = found.into_iter().map(whole).collect();
    beats.retain(|o| o.right() && !found.iter().any(|b| same(o, b)));
    beats.extend(found);
}

/// Looks for what you did in the highlights at these times that isn't known yet, and
/// keeps it in the report. True if there was any.
pub fn keep(store: &Store, id: &str, highlights: &[i64], stop: &(dyn Fn() -> bool + Sync)) -> Result<bool> {
    if highlights.is_empty() {
        return Ok(false);
    }
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    // On a thread of its own, which stands back for everything else.
    std::thread::scope(|x| {
        let work = x.spawn(|| {
            crate::readahead::low_priority();
            let (eyes, mut any) = (Eyes::of(&store.load_session(id)?, &|f| store.chunk_path(f), stop)?, false);
            for &at_ms in highlights {
                if stop() {
                    bail!("stopped");
                }
                match look(store, id, at_ms, &eyes) {
                    Ok(b) => any |= b,
                    Err(e) if stop() => return Err(e),
                    Err(e) => log::warn!("beat {id}: {e:#}"),
                }
            }
            Ok(any)
        });
        work.join().unwrap_or_else(|_| bail!("it broke off"))
    })
}

/// Of the highlight at `at_ms`.
fn look(store: &Store, id: &str, at_ms: i64, eyes: &Eyes) -> Result<bool> {
    let (mut s, mut any) = (store.load_session(id)?, false);
    // What it finds can bring another one near.
    for _ in 0..3 {
        let l = wants(store, &s, at_ms);
        if l.is_empty() {
            break;
        }
        let found = find_timed(eyes, id, &l)?;
        if found.is_empty() {
            break;
        }
        any = true;
        s = put(store, id, found)?;
    }
    Ok(any)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A game is looked at once after it was read, all its highlights, and never one
    /// without video.
    #[test]
    fn a_read_game_waits_until_each_of_its_highlights_was_looked_at() {
        let dir = std::env::temp_dir().join(format!("finals_beat_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let st = Store::new(&dir).unwrap();
        let (mut s, fights) = (crate::shrink::tests::read_game(1), crate::moments::tests::fights(2));
        (s.started_ms, s.ended_ms, s.matches, s.next_event_id) = (0, fights.ended_ms, fights.matches, fights.next_event_id);
        s.chunks = vec![crate::session::ChunkRef::new("a.mp4", 0, 900_000)];
        assert!(!wanted(&st, &s), "its video isn't there");
        std::fs::write(st.chunk_path("a.mp4"), "x").unwrap();
        assert_eq!(left(&st, &s).len(), 2);
        for n in [1, 0] {
            let m = st.moments(&s).into_iter().find(|m| m.rough).unwrap();
            s.beats.extend(crate::moments::to_look_at(&s, &m).iter().map(|d| Beat::at(d, Some(d.t_ms - 500))));
            assert_eq!(left(&st, &s).len(), n);
        }
        s.beats.clear();
        assert!(wanted(&st, &s));
        s.footage_deleted = true;
        assert!(!wanted(&st, &s));
        let _ = std::fs::remove_dir_all(&dir);
    }

    const W: usize = 60;
    /// The row of the titles in one frame: a wall this light, and over it "letters"
    /// as light as `ink`, narrower ones for another word.
    fn band(ms: i64, wall: u8, ink: Option<u8>, wide: usize) -> Band {
        let light = (0..W * 6).map(|i| (i % W, i / W)).map(|(x, y)| ink.filter(|_| (10..40).contains(&x) && y > 0 && y < 5 && (x / wide) % 2 == 0).unwrap_or(wall.saturating_add((x * 7 % 5) as u8))).collect();
        Band { ms, light }
    }
    fn read(ms: i64, name: &str) -> Read {
        Read { ms, wipe: false, name: name.into(), across: (8.0 / W as f32, 42.0 / W as f32) }
    }
    fn elim(t_ms: i64, name: &str) -> Deed {
        Deed { t_ms, seen_ms: t_ms, what: What::Elim, name: Some(name.into()), sure: true }
    }
    fn title(up_ms: i64, name: &str) -> Title {
        Title { wipe: false, names: vec![name.into()], up_ms, gone_ms: Some(up_ms + 3_000), before: false }
    }
    fn ups(l: &[Beat]) -> Vec<Option<i64>> {
        l.iter().map(|b| b.up_ms).collect()
    }

    #[test]
    fn a_title_is_found_from_its_first_picture_to_its_last() {
        // It comes up at 500 on a dark wall, which is nearly as light as it from 900 on.
        let l: Vec<Band> = (0..60).map(|i| i * 33).map(|ms| band(ms, if ms < 900 { 20 } else { 190 }, (500..1_500).contains(&ms).then_some(230), 3)).collect();
        let t = titles(&l, W, &[read(660, "P1"), read(990, "")]);
        assert_eq!(t.iter().map(|t| (t.up_ms, t.gone_ms, t.before)).collect::<Vec<_>>(), [(528, Some(1_518), false)]);
        // Something over it for a moment isn't its end.
        let mut l = l;
        for b in &mut l[25..28] {
            b.light.fill(255);
        }
        assert_eq!(titles(&l, W, &[read(660, "P1")])[0].gone_ms, Some(1_518));
        // There from the first picture on: when it came up isn't known.
        assert!(titles(&l[20..], W, &[read(700, "P1")])[0].before);
    }
    #[test]
    fn each_has_its_own_title() {
        let l = [elim(1_000, "LoedudDhevuhz"), elim(2_000, "SizRotap")];
        assert_eq!(ups(&own(&l, &[title(700, "SIZR0TAP"), title(1_800, "L0EDUDDHEVUHZ")], &[])), [Some(1_800), Some(700)], "by the name");
        assert_eq!(ups(&own(&l, &[title(700, ""), title(1_800, "")], &[])), [Some(700), Some(1_800)], "the one that was up when it was read");
        assert_eq!(ups(&own(&l, &[title(700, ""), title(3_100, "")], &[])), [Some(700), Some(3_100)], "the second waited");
        assert_eq!(ups(&own(&l, &[title(700, "")], &[])), [Some(700), None], "one title is for one");
        assert_eq!(ups(&own(&l, &[title(9_000, "SIZROTAP")], &[])), [None, None], "too long after");
        assert_eq!(ups(&own(&l[..1], &[Title { before: true, ..title(700, "") }], &[])), [None]);
    }
    #[test]
    fn team_wipe_stands_for_an_elim_only_when_nothing_else_does() {
        let wipe = |up| Title { wipe: true, ..title(up, "BONUS") };
        assert_eq!(ups(&own(&[elim(1_000, "P1")], &[title(300, ""), wipe(900)], &[])), [Some(300)]);
        assert_eq!(ups(&own(&[elim(1_000, "P1")], &[wipe(900)], &[])), [Some(900)]);
    }
    #[test]
    fn which_red_is_whose() {
        let l = [elim(1_000, "a"), elim(2_000, "b")];
        assert_eq!(hits(&l, &[Some(700), Some(1_800)], &[600, 1_700]), [Some(600), Some(1_700)]);
        assert_eq!(hits(&l, &[Some(700), Some(2_600)], &[600, 1_500]), [Some(600), Some(1_500)], "the second name waited");
        assert_eq!(hits(&l, &[None, Some(1_800)], &[600, 1_700]), [Some(600), Some(1_700)], "no name found");
        assert_eq!(hits(&l, &[Some(700), Some(1_800)], &[600]), [Some(600), None], "one red is for one");
        assert_eq!(hits(&l[..1], &[Some(700)], &[900]), [None], "after its name it's another one's");
    }
    /// Monaco, December 5, 18:29: the name waited 1.6 s behind the one of who was brought
    /// back, and the feed was read another 1.5 s after that. The cut went on for 1.5 s.
    #[test]
    fn a_name_that_waited_is_looked_back_from_not_the_time_in_the_report() {
        let l = [Deed { seen_ms: 31_560, ..elim(32_570, "toatey") }];
        assert_eq!(hits(&l, &[Some(31_030)], &[29_433]), [Some(29_433)]);
        assert!(start(&l) <= 29_433, "and there are pictures of it");
        assert_eq!(hits(&l, &[Some(31_030)], &[29_329]), [None], "longer ago it's another one's");
    }
    /// Las Vegas Stadium, December 6, 18:03: in the report 2.1 s after it was, as the feed
    /// was read late. Its pop-up was read a second before that.
    #[test]
    fn it_is_looked_for_from_the_first_time_any_of_it_was_read() {
        let (late, name, red) = (elim(29_480, "Frammivacl"), title(27_430, "FRAMMIVACL"), [27_367]);
        let b = own(&[Deed { seen_ms: 28_460, ..late.clone() }], &[name.clone()], &red);
        assert_eq!((b[0].hit_ms, b[0].up_ms, b[0].read_ms), (Some(27_367), Some(27_430), 29_480));
        assert_eq!(own(&[late], &[name], &red)[0].up_ms, None, "too long ago for one first read then");
    }

    const RED: (u8, u8, u8) = (95, 100, 230);
    const WHITE: (u8, u8, u8) = (235, 128, 128);
    const WALL: (u8, u8, u8) = (90, 120, 135);
    /// A picture of this shape with marks in these colours round its middle.
    fn hit(w: usize, h: usize, wall: (u8, u8, u8), marks: [(u8, u8, u8); 4]) -> bool {
        marked(w, h, |x, y| {
            let on = |v: usize, of: usize| (v as i32 - of as i32 / 2) * 1_000 / h as i32;
            let (x, y) = (on(x, w), on(y, h));
            let mark = (x.abs() - y.abs()).abs() <= 4 && (22..46).contains(&x.abs());
            Some(if mark { marks[(x < 0) as usize * 2 + (y < 0) as usize] } else { wall })
        })
    }
    #[test]
    fn only_red_marks_are_an_elim_not_an_ordinary_hit_and_not_a_red_picture() {
        assert!(hit(1_920, 1_080, WALL, [RED; 4]));
        assert!(!hit(1_920, 1_080, WALL, [WHITE; 4]), "a hit");
        assert!(!hit(1_920, 1_080, WALL, [WALL; 4]), "nothing");
        assert!(!hit(1_920, 1_080, RED, [RED; 4]), "all of it red: you're hurt");
        assert!(!hit(1_920, 1_080, RED, [WHITE; 4]), "a hit while you're hurt");
        assert!(hit(1_920, 1_080, WALL, [RED, RED, WALL, RED]), "one is lost in the picture");
        assert!(!hit(1_920, 1_080, WALL, [RED, WALL, WALL, RED]), "two red things");
    }
    #[test]
    fn the_marks_are_in_the_middle_of_every_shape() {
        for (w, h) in [(1_280, 720), (2_560, 1_440), (3_840, 2_160), (2_560, 1_080), (3_440, 1_440), (5_120, 1_440), (1_440, 1_080), (1_680, 1_050)] {
            assert!(hit(w, h, WALL, [RED; 4]), "{w}x{h}");
            assert!(!hit(w, h, WALL, [WHITE; 4]), "{w}x{h}");
        }
    }
    #[test]
    fn they_are_red_for_a_moment() {
        let frames = |from: i64, n: i64| (0..n).map(move |i| from + i * 33);
        let l: Vec<i64> = frames(1_000, 6).chain(frames(3_000, 1)).chain(frames(5_000, 40)).chain(frames(9_000, 3)).collect();
        assert_eq!(turned(&l, 33), [1_000, 9_000], "not one frame, and not something red that stays");
        assert_eq!(turned(&[1_000, 1_033, 1_099, 1_132], 33), [1_000], "one frame is missed");
    }
    #[test]
    fn what_a_line_is_the_title_of() {
        let line = |text: &str, y: f32| {
            let words: Vec<_> = text.split(' ').enumerate().map(|(i, w)| serde_json::json!({ "text": w, "x": 0.4 + i as f32 * 0.05, "y": y, "w": 0.04, "h": 0.02 })).collect();
            super::title(5, &serde_json::from_value(serde_json::json!({ "text": text, "words": words })).unwrap()).map(|r| (r.wipe, r.name))
        };
        assert_eq!(line("ELIMINATED SIZROTAP", 0.666), Some((false, "SIZROTAP".into())));
        assert_eq!(line("CASHOUT STOLEN BONUS", 0.666), None);
        assert_eq!(line("TEAM WIPE BONUS", 0.666), Some((true, "BONUS".into())));
        assert_eq!(line("ELIMINATED SIZROTAP", 0.5), None);
    }
    #[test]
    fn a_steal_is_asked_for_at_its_own_place() {
        let line = |text: &str, x: f32, y: f32| prompt(5, &serde_json::from_value(serde_json::json!({ "text": text, "words": [{ "text": text, "x": x, "y": y, "w": 0.026, "h": 0.014 }] })).unwrap()).map(|r| r.across);
        let (a, z) = line("STEAL", 0.499, 0.586).unwrap();
        assert!((a - 0.39).abs() < 0.001 && (z - 0.65).abs() < 0.001);
        assert!(line("STEAI", 0.499, 0.586).is_some());
        assert_eq!(line("REVIVE", 0.499, 0.586), None);
        assert_eq!(line("STEAL", 0.499, 0.4), None);
    }
    #[test]
    fn of_a_save_or_a_steal_its_the_last_time_before_it_was_known() {
        let save = |t_ms| Deed { t_ms, seen_ms: t_ms, what: What::Save, name: None, sure: true };
        let hits = |l: &[Deed], times: &[i64]| before(l, times).iter().map(|b| b.hit_ms).collect::<Vec<_>>();
        assert_eq!(hits(&[save(5_000)], &[2_500, 4_200, 5_100]), [Some(4_200)]);
        assert_eq!(hits(&[save(5_000), save(6_000)], &[4_200]), [None, Some(4_200)], "one is for one");
        assert_eq!(hits(&[save(5_000), save(6_000)], &[4_200, 5_500]), [Some(4_200), Some(5_500)]);
        assert_eq!(hits(&[save(5_000)], &[2_399]), [None], "too long before");
        assert_eq!(before(&[save(5_000)], &[])[0].what, What::Save);
    }
    /// The box of the number: 1 is a bar, 0 a ring, both a few points from their place.
    fn number(n: Option<u8>, by: i32, wall: u8) -> Vec<u8> {
        (0..COUNT.1 as i32).flat_map(|y| (0..COUNT.0 as i32).map(move |x| (x - by, y - by))).map(|(x, y)| {
            let on = (6..36).contains(&y) && match n {
                Some(1) => (18..26).contains(&x),
                Some(_) => (12..32).contains(&x) && !((17..27).contains(&x) && (11..31).contains(&y)),
                None => false,
            };
            if on { 240 } else { wall }
        }).collect()
    }
    #[test]
    fn the_number_goes_down_when_it_is_used() {
        let l = |shown: &[(i64, i64, u8)]| shown.iter().flat_map(|&(from, n, d)| (0..n).map(move |i| (from + i * 33, number(Some(d), (i % 5) as i32 - 2, 40 + (i % 7) as u8 * 20)))).collect::<Vec<_>>();
        assert_eq!(counted(&l(&[(0, 20, 1), (660, 10, 0)])), [660], "wherever it sways to");
        assert!(counted(&l(&[(0, 20, 1)])).is_empty(), "not used");
        assert!(counted(&l(&[(0, 20, 0)])).is_empty(), "there from the first picture on");
        assert_eq!(counted(&l(&[(0, 20, 1), (660, 10, 0), (3_000, 20, 0), (9_000, 20, 1), (9_660, 5, 0)])), [660, 9_660], "each time it's in hand");
        let mut none = l(&[(0, 20, 1)]);
        none.extend((20..30).map(|i| (i * 33, number(None, 0, 255))));
        assert!(counted(&none).is_empty(), "a white wall isn't a number");
    }
    #[test]
    fn one_kept_by_an_older_version_is_an_elim() {
        let old: Beat = serde_json::from_str(r#"{"look":1,"read_ms":5000,"hit_ms":4800,"up_ms":4900,"gone_ms":7000}"#).unwrap();
        assert!(old.now() && old.is_of(&elim(5_000, "a")));
        assert!(!old.is_of(&Deed { t_ms: 5_000, seen_ms: 5_000, what: What::Save, name: None, sure: true }));
        assert!(!serde_json::to_string(&old).unwrap().contains("what"));
        let save = serde_json::to_string(&Beat { what: What::Save, ..old }).unwrap();
        assert_eq!(serde_json::from_str::<Beat>(&save).unwrap().what, What::Save);
    }
    #[test]
    fn only_one_that_was_missed_is_looked_at_again_and_what_was_known_stays() {
        let old = |read_ms, hit_ms, up_ms| Beat { look: 1, ..Beat::new(read_ms, hit_ms, up_ms, None) };
        let (whole, missed) = (old(5_000, Some(4_800), None), old(9_000, None, Some(8_500)));
        assert!(whole.now() && !missed.now() && missed.right(), "until then it's as good as it was");
        assert!(Beat::new(9_000, None, None, None).now(), "found or not, once");
        assert!(!Beat { look: 0, ..whole.clone() }.now());
        let mut l = vec![whole.clone(), missed];
        add(&mut l, vec![Beat::new(9_000, Some(7_000), Some(8_533), Some(10_600))]);
        assert_eq!(l, [whole.clone(), Beat::new(9_000, Some(7_000), Some(8_500), Some(10_600))]);
        // The video was made smaller, and shows less.
        add(&mut l, vec![Beat::new(9_000, None, None, None)]);
        assert_eq!(l[1], Beat::new(9_000, Some(7_000), Some(8_500), Some(10_600)));
    }
    #[test]
    fn what_was_found_before_is_no_others() {
        assert!(!free(&[4_800], 4_833) && free(&[4_800], 4_900) && free(&[], 0));
    }
    #[test]
    fn those_close_together_are_looked_at_in_one_go() {
        let l = stretches(&[elim(20_000, "b"), elim(10_000, "a"), elim(15_000, "c")]);
        assert_eq!(l.iter().map(|p| p.iter().map(|a| a.t_ms).collect::<Vec<_>>()).collect::<Vec<_>>(), [vec![10_000, 15_000, 20_000]]);
        assert_eq!(stretches(&[elim(10_000, "a"), elim(30_000, "b")]).len(), 2);
    }
}
