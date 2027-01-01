//! What happened to the money in a round: vaults opened, cashouts started,
//! stolen and completed.
//!
//! Two things on screen say so, both in text the after-game read already
//! reads. The centre pop-up names your team's ("TEAM STARTED CASHOUT BONUS
//! $3,000"; without "TEAM" it was you). The money list top left has every
//! team's cash and, in yellow beside it, the cashout it is waiting for
//! ("$10,500 + $12,000"): when that lands in a team's cash, that team cashed
//! out. No message ever names what another team opens, starts or steals, so
//! only their completed cashouts are known.
//!
//! The clock beside it tells how late each was, and the list at the round's
//! end what the money changed. Overtime has no fixed length: a cashout that
//! won't be done in time puts "+0:43" beside the clock, and at 0:00 the
//! clock starts again from there.
//!
//! Team Deathmatch has none of this (its money sits top centre).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::cashpanel::CashPanel;
use crate::lobby::{OWN_SLOT, slot_for};
use crate::text::{levenshtein, norm_alnum};
use crate::types::{EndKind, OcrLine, OcrWord, Signal};

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ObjectiveKind {
    #[default]
    VaultOpened,
    CashoutStarted,
    CashoutStolen,
    CashoutComplete,
    /// Another team was stealing your cashout and didn't get it. Who stopped
    /// them isn't on screen.
    CashoutDefended,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Who {
    You,
    Teammate,
    /// Your team (a completed cashout is the whole team's).
    Team,
    /// Another team; which one is in `team` when its colour was seen.
    Enemy,
    /// Some team, maybe yours.
    #[default]
    Unknown,
}

/// What became of a cashout your team started or stole.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Then {
    Paid,
    Lost,
}

/// What a payout changed at the round's end: the same standings without it.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Decided {
    /// Your team won, and would not have.
    Won,
    /// Your team went through, and would not have.
    Through,
    /// Only a better place.
    Place,
    Nothing,
}

/// One thing that happened to the money, however many pictures showed it.
/// What isn't known stays out.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Objective {
    pub t_ms: i64,
    pub kind: ObjectiveKind,
    pub who: Who,
    /// The team's colour slot (`crate::lobby`), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// What a completed cashout paid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cash: Option<i64>,
    /// Seen more than once: in several reads, or by the pop-up and the money
    /// list alike. Or its money came, or fits what was waited for to the dollar.
    pub sure: bool,
    /// What the clock on screen said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_ms: Option<i64>,
    /// That clock was the overtime's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub overtime: bool,
    /// The overtime that came up beside the clock with this start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added_ms: Option<i64>,
    /// Your team's start or steal: whether your team got the money, and when.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub then: Option<Then>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paid_ms: Option<i64>,
    /// A defence: how long the longest try lasted. A steal takes about 7.5 s.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub red_ms: Option<i64>,
    /// Your team's payout, and the start or steal it came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided: Option<Decided>,
}

/// A row of the money list: (cash, waiting for, team slot), each as far as it
/// read, and its place on the list, 1 to 4. A short tuple: a round has some
/// 2,000.
pub type MoneyRow = (Option<i64>, Option<i64>, Option<String>, u8);

// ------------------------------------------------------------ one picture

/// The pop-up's wordings. Its score line below ("CASHOUT STARTED + 1000")
/// has the same words, so either line is enough.
const WORDINGS: [(&str, ObjectiveKind, Who); 7] = [
    ("TEAMOPENEDVAULT", ObjectiveKind::VaultOpened, Who::Teammate),
    ("VAULTOPENED", ObjectiveKind::VaultOpened, Who::You),
    ("TEAMSTARTEDCASHOUT", ObjectiveKind::CashoutStarted, Who::Teammate),
    ("CASHOUTSTARTED", ObjectiveKind::CashoutStarted, Who::You),
    ("TEAMSTOLEACASHOUT", ObjectiveKind::CashoutStolen, Who::Teammate),
    ("CASHOUTSTOLEN", ObjectiveKind::CashoutStolen, Who::You),
    ("CASHOUTCOMPLETE", ObjectiveKind::CashoutComplete, Who::Team),
];
/// Where the pop-up shows: its lines start in x here, and sit in y here (a
/// little higher on the death screen). The "BEING STOLEN" and "STEAL"
/// prompts, about something not done yet, sit above it.
const POPUP_X: std::ops::RangeInclusive<f32> = 0.28..=0.62;
const POPUP_Y: std::ops::RangeInclusive<f32> = 0.62..=0.80;
/// The share of a wording's letters that may be misread.
const MISREAD: f32 = 0.25;

/// The objective pop-up lines in a picture: what, who, and the amount.
pub fn popups(lines: &[OcrLine]) -> Vec<(ObjectiveKind, Who, Option<i64>)> {
    lines
        .iter()
        .filter(|l| {
            let (x, y, ..) = l.bbox();
            POPUP_X.contains(&x) && POPUP_Y.contains(&y)
        })
        .filter_map(|l| wording(l).map(|(k, w)| (k, w, l.words.iter().rev().find_map(|w| amount(&w.text)).filter(|&v| v >= CASHOUT_MIN))))
        .collect()
}

/// The wording a line has, read anywhere in it: junk from the world behind
/// can stand around it.
fn wording(l: &OcrLine) -> Option<(ObjectiveKind, Who)> {
    let words: Vec<String> = l.words.iter().map(|w| norm_alnum(&w.text).to_uppercase().replace('0', "O").replace('1', "I").replace('5', "S")).collect();
    let mut best: Option<(f32, usize, ObjectiveKind, Who)> = None;
    for i in 0..words.len() {
        let mut run = String::new();
        for w in words[i..].iter().take(6) {
            run.push_str(w);
            for &(p, kind, who) in &WORDINGS {
                if run.chars().count().abs_diff(p.len()) as f32 > p.len() as f32 * MISREAD {
                    continue;
                }
                let off = levenshtein(&run, p) as f32 / p.len() as f32;
                if off <= MISREAD && best.is_none_or(|(b, n, ..)| off < b || (off == b && p.len() > n)) {
                    best = Some((off, p.len(), kind, who));
                }
            }
        }
    }
    best.map(|(.., kind, who)| (kind, who))
}

const SEPARATORS: [char; 4] = [',', '.', '\'', ';'];

/// "$12,000", its separator or digits read as letters ("SI'OOO"), or with
/// what stood before it read as one word ("4$34,000").
fn amount(word: &str) -> Option<i64> {
    let word = &word[word.rfind('$').unwrap_or(0)..];
    let t = word.trim_matches(|c: char| !c.is_alphanumeric() && c != '$');
    // The "$" of a "$0" too: "SO".
    let short = matches!(t, "SO" | "so" | "So" | "S0" | "s0");
    let t = t.strip_prefix('$').or_else(|| t.strip_prefix(['S', 's']).filter(|r| short || r.contains(SEPARATORS))).unwrap_or(t);
    let digits: String = t
        .chars()
        .filter(|c| !SEPARATORS.contains(c))
        .map(|c| match c {
            'O' | 'o' | 'Q' | 'Ö' | 'ö' => '0',
            'I' | 'l' | 'L' | '|' => '1',
            'S' | 's' => '5',
            c => c,
        })
        .collect();
    let sep = t.contains(SEPARATORS);
    // Thousands with their separator, or a lone "$500".
    let whole = match t.find(SEPARATORS) {
        Some(i) => (1..=3).contains(&t[..i].chars().count()) && t[i..].chars().count() == 4,
        None => digits.len() == 3 || digits == "0",
    };
    (whole && (sep || word.contains('$') || short) && digits.chars().all(|c| c.is_ascii_digit())).then(|| digits.parse().ok()).flatten()
}

/// The money list's place, and its columns' starts: your row's rank (it
/// sticks out left), the team's badge, its cash, the cashout it waits for.
const LIST_Y: std::ops::Range<f32> = 0.03..0.26;
const OWN_RANK_X: std::ops::Range<f32> = 0.028..0.0365;
const BADGE_X: std::ops::Range<f32> = 0.043..0.0655;
const COUNTER_X: std::ops::Range<f32> = 0.046..0.0655;
const CASH_X: std::ops::Range<f32> = 0.058..0.078;
const WAITING_X: std::ops::Range<f32> = 0.088..0.15;
/// Words this close in height are one row (rows are 0.044 apart).
const ROW_Y: f32 = 0.013;
/// Where the 2nd, 3rd and 4th row begin: the list stands 0.019 lower once
/// the round is over, and leaves room for "KNOCKOUT ZONE" above the 3rd.
const PLACES_Y: [f32; 3] = [0.09, 0.145, 0.215];
/// The least a cashout pays.
const CASHOUT_MIN: i64 = 5_000;

/// The colour of an amount still waited for.
fn yellow(w: &OcrWord) -> bool {
    w.rgb.is_some_and(|[r, g, b]| r > 150 && g > 150 && b < 90)
}

/// White letters over a yellow room take on its colour, which is darker and
/// more orange than the list's own yellow.
fn amber(w: &OcrWord) -> bool {
    w.rgb.is_some_and(|[r, g, _]| r < 190 && r > g + 12)
}

/// A badge's colour, not the scenery showing through plain text.
fn vivid([r, g, b]: [u8; 3]) -> bool {
    let (max, min) = (r.max(g).max(b) as f32, r.min(g).min(b) as f32);
    max - min >= max * 0.45
}

/// The square with a team's logo beside its cash, and the start of the bar
/// under the cash: from where to where in x, and from the cash's middle in y.
type Patch = (std::ops::Range<f32>, std::ops::Range<f32>);
const LOGO: Patch = (0.048..0.0655, -0.011..0.015);
const CASH_BAR: Patch = (0.07..0.078, 0.013..0.021);
/// The least share of the patch in the team's colour. A logo leaves 56% and
/// more, 44% while the team is down; the bar is all colour.
const LOGO_SHARE: f32 = 0.35;
const CASH_BAR_SHARE: f32 = 0.6;
/// The word a row's colour is put among the words read as.
const LOGO_WORD: &str = "\u{25A0}";

/// The team colour a patch of the money list beside an amount at `y` has. Two
/// rows changing places as the picture was taken have none.
fn patch_colour(img: &crate::ocr::Image, y: f32, (xs, ys): &Patch, share: f32) -> Option<[u8; 3]> {
    let (w, h) = (img.width as f32, img.height as f32);
    let mut by: BTreeMap<&str, (u32, [u32; 3])> = BTreeMap::new();
    let mut all = 0;
    for py in ((y + ys.start) * h) as u32..((y + ys.end) * h) as u32 {
        for px in (xs.start * w) as u32..(xs.end * w) as u32 {
            let Some(&[b, g, r, _]) = img.bgra.get(((py * img.width + px) * 4) as usize..).and_then(|p| p.first_chunk()) else { continue };
            all += 1;
            // The yellow of a cashout that runs is no team's.
            if let Some(slot) = Some([r, g, b]).filter(|&c| vivid(c) && !(r > 150 && g > 140)).and_then(slot_for) {
                let (n, sum) = by.entry(slot).or_default();
                *n += 1;
                sum.iter_mut().zip([r, g, b]).for_each(|(s, c)| *s += c as u32);
            }
        }
    }
    let of = by.values().map(|x| x.0).sum::<u32>();
    by.into_values().find(|(n, _)| *n as f32 > all as f32 * share && n * 5 > of * 4).map(|(n, sum)| sum.map(|s| (s / n) as u8))
}

/// How much of its height a logo's square has, at least and at most: tilted
/// it is taller. And how far under the cash's middle its own is.
const LOGO_TALL: std::ops::RangeInclusive<f32> = 0.028..=0.052;
const LOGO_UNDER: f32 = 0.004;
/// Once the round is over the list stands lower, its first logo below this,
/// and its rows go down to the right this much.
const OVER_Y: f32 = 0.071;
const TILT: f32 = 0.09;

/// Where the logos' squares are, top to bottom, by their colour alone.
fn squares(img: &crate::ocr::Image) -> Vec<f32> {
    let h = img.height as f32;
    // A line of pixels is a square's when a third of it has one team's colour.
    let line = |y: u32| patch_colour(img, y as f32 / h, &(LOGO.0, 0.0..1.5 / h), LOGO_SHARE).and_then(slot_for);
    let mut out: Vec<(&str, u32, u32)> = Vec::new();
    for y in (LIST_Y.start * h) as u32..(LIST_Y.end * h) as u32 {
        let Some(slot) = line(y) else { continue };
        match out.last_mut() {
            Some(l) if l.0 == slot && y - l.2 <= 6 => l.2 = y,
            _ => out.push((slot, y, y)),
        }
    }
    out.into_iter().filter(|(_, a, b)| LOGO_TALL.contains(&((b + 1 - a) as f32 / h))).map(|(_, a, b)| (a + b) as f32 / 2.0 / h).collect()
}

/// The cash of the rows whose logo shows and whose cash didn't read: the
/// list alone, larger and level, its letters dark on light. Over clouds, or
/// tilted at the round's end, the whole picture's read leaves it out.
fn missed_cash(ocr: &crate::ocr::Ocr, img: &crate::ocr::Image, lines: &[OcrLine]) -> anyhow::Result<Vec<OcrLine>> {
    let near = |y: f32, w: &OcrWord| (w.cy() + LOGO_UNDER - y).abs() < ROW_Y;
    let read = |y: f32| lines.iter().flat_map(|l| &l.words).any(|w| CASH_X.contains(&w.x) && near(y, w) && amount(&w.text).is_some());
    let rows = squares(img);
    if rows.len() < 2 || rows.iter().all(|&y| read(y)) {
        return Ok(Vec::new());
    }
    let (rect, scale) = ([CASH_X.start + 0.009, LIST_Y.start, 0.09, LIST_Y.end - LIST_Y.start + 0.01], 2.0);
    let tilt = if rows[0] > OVER_Y { TILT } else { 0.0 };
    let ink = crate::ocr::money_ink(&img.crop_scaled(rect, scale), tilt);
    let mut again = ocr.recognize(&ink, rect, scale, img.width, img.height)?;
    let (w, h) = (img.width as f32, img.height as f32);
    again.retain_mut(|l| {
        l.words.iter_mut().for_each(|x| x.y += (x.x - rect[0]) * w * tilt / h);
        l.words.retain(|x| rows.iter().any(|&y| near(y, x) && !read(y)));
        l.words.iter_mut().for_each(|x| x.rgb = crate::ocr::word_colour(img, x.x * w, x.y * h, x.w * w, x.h * h));
        !l.words.is_empty()
    });
    Ok(again)
}

/// What else the money list says in a full picture, as words beside those
/// read: the cash that didn't read, and every row's team.
pub fn read_list(ocr: &crate::ocr::Ocr, img: &crate::ocr::Image, lines: &[OcrLine]) -> anyhow::Result<Vec<OcrLine>> {
    let mut more = missed_cash(ocr, img, lines)?;
    more.extend(logos(img, &[lines, &more].concat()));
    Ok(more)
}

/// The colour of the team beside every amount in the money list, as words.
/// The logos hardly ever read as text, so whose row it is was mostly unknown.
fn logos(img: &crate::ocr::Image, lines: &[OcrLine]) -> Vec<OcrLine> {
    let mut out: Vec<OcrLine> = Vec::new();
    for word in lines.iter().flat_map(|l| &l.words) {
        // ("$0" reads as "SO" too: Quick Cash 2026-12-23 22:29.)
        let money = CASH_X.contains(&word.x) && (word.text.contains(|c: char| c == '$' || c.is_ascii_digit()) || amount(&word.text).is_some()) || WAITING_X.contains(&word.x) && yellow(word);
        let y = word.cy();
        if !money || !LIST_Y.contains(&y) || out.iter().any(|l| (l.words[0].cy() - y).abs() < ROW_Y) {
            continue;
        }
        // The square of a team that is down is all but grey, its bar isn't.
        let rgb = patch_colour(img, y, &LOGO, LOGO_SHARE).or_else(|| patch_colour(img, y, &CASH_BAR, CASH_BAR_SHARE));
        if rgb.is_some() {
            out.push(OcrLine::from_words(vec![OcrWord { text: LOGO_WORD.into(), x: LOGO.0.start, y: y - 0.01, w: LOGO.0.end - LOGO.0.start, h: 0.02, rgb, letters: None, clear: None, icon: None, again: false }]));
        }
    }
    out
}

/// The money list's words, row by row.
fn list_rows(lines: &[OcrLine]) -> Vec<Vec<&OcrWord>> {
    let mut words: Vec<&OcrWord> = lines.iter().flat_map(|l| &l.words).filter(|w| LIST_Y.contains(&w.cy()) && (OWN_RANK_X.start..WAITING_X.end).contains(&w.x)).collect();
    words.sort_by(|a, b| a.cy().total_cmp(&b.cy()));
    let mut rows: Vec<Vec<&OcrWord>> = Vec::new();
    for w in words {
        match rows.last_mut() {
            Some(r) if w.cy() - r[0].cy() < ROW_Y => r.push(w),
            _ => rows.push(vec![w]),
        }
    }
    rows
}

/// A wiped team has the seconds until it is back where its logo was, for up
/// to 30 s: each such team's slot, and the seconds.
pub fn teams_down(lines: &[OcrLine]) -> Vec<(String, u8)> {
    list_rows(lines)
        .iter()
        .filter_map(|r| {
            let team = r.iter().find(|w| w.text == LOGO_WORD).and_then(|w| w.rgb).and_then(slot_for)?;
            let secs = r.iter().filter(|w| COUNTER_X.contains(&w.x)).find_map(|w| w.text.parse::<u8>().ok()).filter(|s| *s <= 30)?;
            Some((team.to_string(), secs))
        })
        .collect()
}

/// The money list's rows in a full picture, top to bottom.
pub fn money_rows(lines: &[OcrLine]) -> Vec<MoneyRow> {
    list_rows(lines)
        .iter()
        .filter_map(|r| {
            let at = |x: &std::ops::Range<f32>| r.iter().filter(move |w| x.contains(&w.x)).copied().collect::<Vec<_>>();
            // Where the amount in a word begins.
            let begins = |w: &OcrWord| w.x + w.w * (w.text.rfind('$').map_or(0, |i| w.text[..i].chars().count()) as f32 / w.text.chars().count().max(1) as f32);
            // The list slides and tilts as you move, so colour goes first, but
            // of two yellow ones the left is the cash.
            let gold: Vec<&OcrWord> = r.iter().filter(|w| yellow(w) && amount(&w.text).is_some()).copied().collect();
            let both = gold.iter().any(|w| WAITING_X.contains(&begins(w)));
            let is_cash = |w: &OcrWord| CASH_X.contains(&begins(w)) && (both || !yellow(w) || amber(w));
            let cash = r.iter().filter(|w| is_cash(w)).find_map(|w| amount(&w.text));
            let waiting = r.iter().filter(|w| !is_cash(w) && (yellow(w) || WAITING_X.contains(&begins(w)))).find_map(|w| amount(&w.text)).filter(|&v| v >= CASHOUT_MIN);
            // The badge has the team's colour (none while that team is down);
            // your rank number stands further left than the others'.
            let logo = r.iter().find(|w| w.text == LOGO_WORD).and_then(|w| w.rgb).and_then(slot_for);
            let badge = || at(&BADGE_X).iter().filter(|w| !w.text.contains('$') && amount(&w.text).is_none()).find_map(|w| w.rgb.filter(|&c| vivid(c)).and_then(slot_for));
            let own = || at(&OWN_RANK_X).iter().any(|w| matches!(w.text.as_str(), "1" | "2" | "3" | "4")).then_some(OWN_SLOT);
            let place = 1 + PLACES_Y.iter().filter(|&&y| r[0].cy() >= y).count() as u8;
            (cash.is_some() || waiting.is_some()).then(|| (cash, waiting, logo.or_else(badge).or_else(own).map(str::to_string), place))
        })
        .collect()
}

/// The round's clock, top centre, and the overtime to come beside it. The
/// events' timer sits below it ("ACTIVE EVENTS"), and pushes nothing.
const CLOCK_X: std::ops::Range<f32> = 0.46..0.497;
const EXTRA_X: std::ops::Range<f32> = 0.495..0.52;
const CLOCK_Y: std::ops::Range<f32> = 0.04..0.075;
/// Read without its plus (or with that as a word of its own), the overtime
/// starts here, where the clock never does.
const EXTRA_ALONE_X: std::ops::Range<f32> = 0.507..0.52;

/// (clock, overtime to come), in seconds.
pub fn round_clock(lines: &[OcrLine]) -> (Option<i32>, Option<i32>) {
    let words = || lines.iter().flat_map(|l| &l.words).filter(|w| CLOCK_Y.contains(&w.cy()));
    let extra = words().filter(|w| EXTRA_X.contains(&w.x)).find_map(|w| {
        // Its colon reads as anything or nothing; the plus makes it sure.
        let d: Vec<i32> = w.text.strip_prefix('+')?.chars().map(|c| if matches!(c, 'O' | 'o' | 'Q') { '0' } else { c }).filter_map(|c| c.to_digit(10)).map(|d| d as i32).collect();
        let [m, t, s] = d[..] else { return None };
        (t < 6).then_some(m * 60 + t * 10 + s)
    });
    let extra = extra.or_else(|| words().filter(|w| EXTRA_ALONE_X.contains(&w.x)).find_map(|w| minutes(&w.text)));
    let clock = words().filter(|w| CLOCK_X.contains(&w.x)).find_map(|w| minutes(&w.text));
    (clock, extra)
}

/// "9:28" in seconds; the colon may read as a point.
fn minutes(word: &str) -> Option<i32> {
    let (m, s) = word.trim_matches(|c: char| !c.is_alphanumeric()).split_once([':', '.', ';', '\u{2022}'])?;
    let num = |x: &str| x.chars().map(|c| if matches!(c, 'O' | 'o' | 'Q') { '0' } else { c }).collect::<String>().parse::<i32>().ok();
    let (m, s) = (num(m)?, (s.chars().count() == 2).then(|| num(s))??);
    ((0..60).contains(&m) && (0..60).contains(&s)).then_some(m * 60 + s)
}

/// Where the bars under the money list's cash are, at 1920 x 1080. The list is
/// pinned to the HUD's top left.
const BAR_X: std::ops::Range<usize> = 126..246;
const BAR_Y: std::ops::Range<usize> = 66..296;

/// Your cashout's bar in a frame: None when it isn't up, Some(true) when it is
/// red. It follows your cash's bar, which is always blue (a white shine runs
/// along it once your team is ahead): yellow while the cashout runs, and red
/// once a second while another team is stealing it.
pub fn own_bar(layout: &crate::layout::HudLayout, w: usize, h: usize, rgb: impl Fn(usize, usize) -> Option<(f32, f32, f32)>) -> Option<bool> {
    let g = crate::layout::Geometry::new(&crate::layout::for_frame(*layout, w as u32, h as u32), w as u32, h as u32);
    let at = |x: usize, y: usize| g.point([x as f32 / 1920.0, y as f32 / 1080.0], Some([0.0, 0.0]));
    let xs: Vec<usize> = BAR_X.step_by(2).map(|x| (at(x, 0)[0] * w as f32).round() as usize).collect();
    let (mut yellow, mut red) = (0, 0);
    for y in BAR_Y.step_by(2) {
        let y = (at(0, y)[1] * h as f32).round() as usize;
        let (mut blue, mut gap, mut is_yellow, mut is_red) = (0, 0, 0, 0);
        for &x in &xs {
            let (r, g, b) = rgb(x, y)?;
            let cash = is_yellow + is_red == 0;
            if cash && r < 90.0 && (110.0..200.0).contains(&g) && (140.0..235.0).contains(&b) && b > g {
                (blue, gap) = (blue + 2, 0);
            } else if cash && g > 130.0 && b > 150.0 && b - r >= 60.0 && b >= g - 10.0 {
                (blue, gap) = (blue + 1, 0);
            } else if cash && blue > 0 && r > 120.0 && g > 190.0 && b > 190.0 && b >= r - 15.0 {
                gap = 0;
            } else if blue < 4 {
                (blue, gap) = (0, 0);
            } else if r > 185.0 && g > 150.0 && b < 140.0 && r - b > 90.0 && is_red == 0 {
                is_yellow += 1;
            } else if r > 150.0 && g < 110.0 && b < 135.0 && b >= g && r - g > 90.0 && is_yellow == 0 {
                is_red += 1;
            } else if is_yellow + is_red == 0 && gap < 2 {
                gap += 1;
            } else {
                break;
            }
        }
        yellow += (is_yellow >= 3) as u32;
        red += (is_red >= 3) as u32;
    }
    if yellow.max(red) < 3 { None } else { Some(red > yellow) }
}

// ------------------------------------------------------------- the round

/// A pop-up stays up about 3 s, read about once a second: a read this long
/// after the last of the same kind is a new one.
const SAME_POPUP_MS: i64 = 4_000;
/// How close a completed cashout's pop-up and money are.
const POPUP_TO_MONEY_MS: i64 = 9_000;
const SAME_MOMENT_MS: i64 = 3_000;
/// Kill rewards that may land together with a cashout.
const EXTRA_CASH: i64 = 1_500;
/// What an elim is worth to the team in a knockout round, and how many the
/// team stolen from may have got by the round's end to be known there still.
const ELIM_CASH: i64 = 500;
/// What each cashout of the final pays; the first team with two wins
/// (thefinals.wiki, 2026-12-22).
const FINAL_CASH: i64 = 25_000;
/// The share of its cash, in percent, a wiped team loses in ranked.
const WIPE_COSTS: i64 = 15;
const HOLDER_ELIMS: i64 = 6;
/// How long before a payout the team must be seen waiting for it, and how
/// long after it the new cash must be seen again.
const WAITED_MS: i64 = 20_000;
const HOLDS_MS: i64 = 15_000;
/// How long before a payout other teams near the new cash are looked for.
const LEVEL_MS: i64 = 10_000;
/// How long before the first read of a start's or steal's pop-up the list may
/// show it first, and how long after.
const HELD_BEFORE_MS: i64 = 8_000;
const HELD_AFTER_MS: i64 = 15_000;
/// Fewer pictures than this after a payout: the round ended with it, and one
/// read of the new cash has to do.
const ROUND_ENDS: usize = 5;
/// How far before and after a payout the teams' colours are looked for.
const COLOUR_BEFORE_MS: i64 = 120_000;
const COLOUR_AFTER_MS: i64 = 60_000;

/// A cashout runs 2 minutes to 2:10 from its start, whoever holds it.
const RUNS_MS: std::ops::RangeInclusive<i64> = 112_000..=138_000;
/// How near a picture your team's cash must have been told to know its row.
const OWN_NEAR_MS: i64 = 25_000;
/// This many reads of the clock before (or after) an event say how late it is.
const CLOCKS_NEAR: usize = 8;
/// The clock starts again for the overtime at least this much later.
const OVERTIME_MS: i64 = 5_000;
/// How long after a start its overtime comes up beside the clock.
const EXTRA_WITHIN_MS: i64 = 5_000;
/// The last payout of a round is this close to the last picture of the list,
/// or the list's last stretch is looked at.
const LAST_LIST_MS: i64 = 25_000;

/// The red comes once a second: tries at stealing with no more than this
/// between them are one, and tries this close are one defence.
const RED_AGAIN_MS: i64 = 1_700;
const TRIES_MS: i64 = 10_000;
/// A shorter red is somebody passing by the station.
const TRY_MS: i64 = 1_000;
/// Around a try the bar is yellow for this long at least, this near to it:
/// red scenery behind the list has none.
const YELLOW_MS: i64 = 1_000;
const YELLOW_NEAR_MS: i64 = 5_000;
/// How far a steal's pop-up and the bars changing hands may be apart.
const SAME_STEAL_MS: i64 = 6_000;
/// How long before a red bar the list has your cashout: it goes unread in
/// a bright view.
const RAN_MS: i64 = 30_000;
/// Stolen, the bar is gone at once and stays away this long at least.
const BAR_GONE_MS: i64 = 5_000;

struct Popup {
    t: i64,
    last: i64,
    kind: ObjectiveKind,
    reads: u32,
    who: BTreeMap<Who, u32>,
    cash: BTreeMap<i64, u32>,
}

struct Payout {
    t: i64,
    cash: i64,
    /// The team's cash before and after.
    from: i64,
    to: i64,
    /// Rows that had about the new cash already.
    had: usize,
    team: Option<String>,
    /// Your team was seen on another row just then.
    not_yours: bool,
    /// The new cash was read more than once.
    sure: bool,
}

/// The value with the most votes, if it has more than the rest together.
fn winner<K: Clone + Ord>(votes: &BTreeMap<K, u32>) -> Option<K> {
    let (k, n) = votes.iter().max_by_key(|(_, n)| **n)?;
    (n * 2 > votes.values().sum::<u32>()).then(|| k.clone())
}

/// What the money of a round comes to.
#[derive(Debug, Default)]
pub struct Settled {
    pub objectives: Vec<Objective>,
    /// `Match::through_by`.
    pub through_by: Option<i64>,
    /// Empty when the rows' teams weren't read.
    pub cash: CashPanel,
}

/// A round's objectives from everything read in it (any order), and by how
/// much your team went through. `end`: how the round ended for your team.
pub fn settle<'a>(sigs: impl IntoIterator<Item = &'a Signal>, end: Option<EndKind>) -> Settled {
    let mut reads: Vec<&Signal> = sigs.into_iter().filter(|s| matches!(s, Signal::Objective { .. } | Signal::Money { .. } | Signal::TeamsDown { .. } | Signal::OwnBar { .. } | Signal::Steal { .. })).collect();
    reads.sort_by_key(|s| s.t());
    let mut popups: Vec<Popup> = Vec::new();
    let mut money: Vec<(i64, &MoneyRow)> = Vec::new();
    let mut bar: Vec<(i64, i64, bool)> = Vec::new();
    let mut clocks: Vec<(i64, i64)> = Vec::new();
    let mut extras: Vec<(i64, i64)> = Vec::new();
    let mut downs: Vec<(i64, &str, u8)> = Vec::new();
    let mut stole: Vec<i64> = Vec::new();
    for s in reads {
        match s {
            Signal::TeamsDown { t, teams } => downs.extend(teams.iter().map(|(team, secs)| (*t, team.as_str(), *secs))),
            Signal::Objective { t, kind, who, cash } => {
                let i = popups.iter().rposition(|p| p.kind == *kind && t - p.last <= SAME_POPUP_MS).unwrap_or_else(|| {
                    popups.push(Popup { t: *t, last: *t, kind: *kind, reads: 0, who: BTreeMap::new(), cash: BTreeMap::new() });
                    popups.len() - 1
                });
                let p = &mut popups[i];
                p.last = *t;
                p.reads += 1;
                *p.who.entry(*who).or_default() += 1;
                if let Some(c) = cash {
                    *p.cash.entry(*c).or_default() += 1;
                }
            }
            Signal::Money { t, rows, clock, extra } => {
                money.extend(rows.iter().map(|r| (*t, r)));
                clocks.extend(clock.map(|c| (*t, c as i64 * 1_000)));
                extras.extend(extra.map(|c| (*t, c as i64 * 1_000)));
            }
            // Another team's cashout went and yours came up: your team's steal.
            Signal::Steal { t, one } if one.end == crate::cashbars::End::Stolen && one.by.as_deref() == Some(OWN_SLOT) => stole.push(*t),
            // One frame alone may be the scenery's.
            Signal::OwnBar { t, to, red } if to > t => bar.push((*t, *to, *red)),
            _ => {}
        }
    }
    let panel = crate::cashpanel::read(&money, &downs);
    let mut paid = match &panel {
        Some(p) => p.paid.iter().map(|x| Payout { t: x.t, cash: x.cash, from: x.from, to: x.to, had: 0, team: Some(x.team.clone()), not_yours: x.team != OWN_SLOT, sure: x.twice || x.to - x.from == x.cash }).collect(),
        None => payouts(&money),
    };
    let landed: Vec<(i64, i64, i64)> = paid.iter().map(|p| (p.t, p.cash, p.to)).collect();
    let mut own_cash: Vec<(i64, i64)> = Vec::new();
    let mut out: Vec<Objective> = Vec::new();
    for p in popups {
        let who = winner(&p.who).unwrap_or(Who::Team);
        let done = p.kind == ObjectiveKind::CashoutComplete;
        let read = winner(&p.cash);
        // Its money: the payout nearest it, one in your colour first. A
        // colour is taken by the row's cash, which two teams may share: the
        // pop-up overrules it for a payout at the same moment.
        let fits = |x: &Payout| {
            let apart = (x.t - p.t).abs();
            let rank = match x.team.as_deref() {
                Some(OWN_SLOT) => 0,
                None => 1,
                Some(_) => 2,
            };
            let near = match rank {
                2 => SAME_MOMENT_MS,
                // Yours, the list unreadable for a while after the pop-up, or the
                // pop-up waiting for the ones before it, each up for 3 s.
                0 if x.t > p.t || read.is_some() => WAITED_MS,
                _ => POPUP_TO_MONEY_MS,
            };
            (done && apart < near && read.is_none_or(|c| c == x.cash)).then_some((rank, apart))
        };
        let mine = (0..paid.len()).filter_map(|i| fits(&paid[i]).map(|k| (k, i))).min().map(|(_, i)| paid.remove(i));
        own_cash.extend(mine.as_ref().map(|m| (m.t, m.to)));
        out.push(Objective {
            // One that waited is late: it was paid when the money came.
            t_ms: mine.as_ref().map(|m| m.t).filter(|t| p.t - t > SAME_MOMENT_MS).unwrap_or(p.t),
            kind: p.kind,
            who,
            team: Some(OWN_SLOT.into()),
            cash: if done { read.or(mine.as_ref().map(|m| m.cash)) } else { None },
            sure: p.reads > 1 || mine.is_some(),
            ..Default::default()
        });
    }
    // A steal of your team that no pop-up told: read past, or behind another one, or
    // you were down.
    let mut told: Vec<i64> = out.iter().filter(|o| o.kind == ObjectiveKind::CashoutStolen).map(|o| o.t_ms).collect();
    for t in stole {
        match told.iter().position(|u| (t - u).abs() <= SAME_STEAL_MS) {
            Some(i) => drop(told.remove(i)),
            None => out.push(Objective { t_ms: t, kind: ObjectiveKind::CashoutStolen, who: Who::Team, team: Some(OWN_SLOT.into()), sure: true, ..Default::default() }),
        }
    }
    out.sort_by_key(|o| o.t_ms);
    // Money with no pop-up of yours: another team's, or yours while your
    // whole team was down (no pop-up shows then).
    let last_reads = panel.as_ref().map(|p| last_reads(p, &money));
    let ends = match &last_reads {
        Some(l) => l.as_ref().map(|l| l.iter().map(|x| x.1).collect()),
        None => standings(&money, &landed),
    };
    // Whoever has the most at the end of a round won is your team.
    let won = ends.as_ref().filter(|e| end == Some(EndKind::Victory) && e[0] > e[1]).map(|e| e[0]);
    for mut x in paid {
        if x.team.is_none() && Some(x.to) == won {
            x.team = Some(OWN_SLOT.into());
        }
        // Yours, too, when it is what your team had just stolen.
        let steal = out.iter_mut().rfind(|o| o.kind == ObjectiveKind::CashoutStolen && o.t_ms <= x.t);
        if let (None, false, Some(o)) = (&x.team, x.not_yours, steal)
            && x.t - o.t_ms <= *RUNS_MS.end()
            && taken(&money, o.t_ms, x.cash, x.from)
        {
            o.sure = true;
            x.team = Some(OWN_SLOT.into());
        }
        if x.team.as_deref() == Some(OWN_SLOT) {
            own_cash.push((x.t, x.to));
        }
        let who = match x.team.as_deref() {
            Some(OWN_SLOT) => Who::Team,
            Some(_) => Who::Enemy,
            None if x.not_yours => Who::Enemy,
            None => Who::Unknown,
        };
        out.push(Objective { t_ms: x.t, kind: ObjectiveKind::CashoutComplete, who, team: x.team, cash: Some(x.cash), sure: x.sure, ..Default::default() });
    }
    let list: Vec<i64> = money.iter().map(|x| x.0).collect();
    let own = panel.as_ref().and_then(|p| p.reads.get(OWN_SLOT));
    let ran = |a: i64, b: i64| own.is_none_or(|r| r.iter().any(|x| x.2.is_some() && (a..=b).contains(&x.0)));
    let (held, stolen) = tries(&bar, &list, &out, ran);
    out.extend(held);
    out.sort_by_key(|o| o.t_ms);
    how_late(&mut out, &clocks, &extras);
    let mine = match &panel {
        Some(p) => p.reads.get(OWN_SLOT).map(|r| r.iter().map(|x| (x.0, x.1, x.2.is_some())).collect()).unwrap_or_default(),
        None => own_rows(&money, own_cash),
    };
    let last_paid = landed.iter().map(|x| x.0).max();
    // Seen last with a few elims less than the list ends with: they came after,
    // unless another team was as near to it.
    let own_end = mine.last().and_then(|&(t, c, _)| match &ends {
        Some(e) if !e.contains(&c) => {
            let near = |x: i64| (c..=c + 2 * EXTRA_CASH).contains(&x);
            let alone = money.iter().filter(|m| m.0 == t).filter_map(|m| m.1.0).filter(|&x| near(x)).count() == 1;
            grown(e.iter().copied(), c, 3).filter(|_| alone)
        }
        _ => Some(c),
    });
    match &panel {
        Some(p) => fates(&mut out, p),
        None => what_became(&mut out, &mine, &stolen),
    }
    for i in 0..out.len() {
        let (o, Some(ends), Some(own)) = (&out[i], &ends, own_end) else { continue };
        let (true, Some(cash)) = (own_payout(o), o.cash) else { continue };
        // Your team wiped after it: some of this money went again.
        if !mine[mine.partition_point(|x| x.0 <= o.t_ms)..].is_sorted_by_key(|x| x.1) {
            continue;
        }
        let list_end = money.last().map_or(0, |x| x.0);
        let last = last_paid.is_some_and(|t| (t - o.t_ms).abs() <= POPUP_TO_MONEY_MS && list_end - t <= LAST_LIST_MS);
        // Stolen: the list just before says who would have had it.
        let stolen = out.iter().find(|x| x.kind == ObjectiveKind::CashoutStolen && x.paid_ms == Some(o.t_ms));
        let back = stolen.and_then(|x| match (&panel, &last_reads) {
            (Some(p), Some(Some(last))) => {
                let (c, i) = held_from(&p.panel, x.t_ms)?;
                let had = &c.holders[i.checked_sub(1)?].team;
                last.iter().find(|l| l.0 == *had).map(|l| l.1)
            }
            _ => holder(&money, x.t_ms, cash).and_then(|had| grown(ends.iter().copied().filter(|&c| c != own), had, HOLDER_ELIMS)),
        });
        let d = decided(ends, own, cash, back, end, last && !o.overtime && o.left_ms.is_some_and(|l| l > LAST_LIST_MS));
        let paid_at = o.t_ms;
        out.iter_mut().filter(|x| x.t_ms == paid_at && own_payout(x) || x.paid_ms == Some(paid_at)).for_each(|x| x.decided = d);
    }
    // Two cashouts win the final there and then, whatever else the list showed.
    let won = landed.iter().find(|x| end == Some(EndKind::Victory) && x.1 == FINAL_CASH && x.2 >= 2 * FINAL_CASH).map(|x| x.0);
    let at = out.iter().find(|o| own_payout(o) && o.cash == Some(FINAL_CASH) && won.is_some_and(|t| (t - o.t_ms).abs() <= POPUP_TO_MONEY_MS)).map(|o| o.t_ms);
    out.iter_mut().filter(|x| at.is_some() && (x.t_ms == at.unwrap_or(0) && own_payout(x) || x.paid_ms == at)).for_each(|x| x.decided = Some(Decided::Won));
    let by = ends.zip(own_end).and_then(|(ends, own)| through_by(&ends, own, end));
    Settled { objectives: out, through_by: by, cash: panel.map(|p| p.panel).unwrap_or_default() }
}

/// Every team's last cash, the most first; None when one wasn't read again
/// after the round's last payout.
fn last_reads(p: &crate::cashpanel::Round, money: &[(i64, &MoneyRow)]) -> Option<Vec<(String, i64)>> {
    let last = money.last()?.0;
    let from = p.paid.last().map(|x| x.t).filter(|t| last - t <= LAST_LIST_MS).unwrap_or(last - LAST_LIST_MS / 2);
    let mut all = p.reads.iter().map(|(team, r)| r.last().filter(|x| x.0 >= from).map(|x| (team.clone(), x.1))).collect::<Option<Vec<_>>>()?;
    all.sort_by_key(|x| -x.1);
    (all.len() >= 2).then_some(all)
}

/// The cashout your team held from about `t` on, and which of its holders
/// your team was then. The list shows it a moment after the pop-up, or only
/// once it is paid.
fn held_from(panel: &CashPanel, t: i64) -> Option<(&crate::cashpanel::Cashout, usize)> {
    let mine = |c: &'_ crate::cashpanel::Cashout| c.holders.iter().enumerate().filter(|(_, h)| h.team == OWN_SLOT).map(|(i, h)| (i, h.t_ms - t)).filter(|x| (-HELD_BEFORE_MS..=HELD_AFTER_MS).contains(&x.1)).min_by_key(|x| x.1.abs());
    panel.cashouts.iter().filter_map(|c| mine(c).map(|(i, off)| (off.abs(), c, i))).min_by_key(|x| x.0).map(|x| (x.1, x.2))
}

/// Whether your team got the money of each cashout it started or stole, by
/// who held it next and who was paid.
fn fates(out: &mut [Objective], p: &crate::cashpanel::Round) {
    let own_paid: Vec<(i64, bool)> = out.iter().filter(|o| own_payout(o)).map(|o| (o.t_ms, o.sure)).collect();
    let own = p.reads.get(OWN_SLOT).map(Vec::as_slice).unwrap_or_default();
    for o in out.iter_mut().filter(|o| o.team.as_deref() == Some(OWN_SLOT) && matches!(o.kind, ObjectiveKind::CashoutStarted | ObjectiveKind::CashoutStolen)) {
        let Some((c, i)) = held_from(&p.panel, o.t_ms) else { continue };
        // The list has it just so.
        o.sure = true;
        let h = &c.holders[i];
        if i + 1 < c.holders.len() {
            o.then = Some(Then::Lost);
        } else if let Some(at) = c.paid_ms {
            o.then = Some(Then::Paid);
            o.paid_ms = own_paid.iter().map(|x| x.0).filter(|t| (t - at).abs() <= WAITED_MS).min_by_key(|t| (t - at).abs());
        } else if own.iter().filter(|x| x.0 > h.to_ms).count() >= 4 {
            o.then = Some(Then::Lost);
        }
    }
}

/// Your team's cash at the round's end less the best that didn't go through
/// (out: less the last that did). An elim in a knockout round is worth $500
/// to the team at once, with nothing to pick up (seen for every late one
/// looked at in 11 games, 2026-12-22); in Quick Cash nothing.
fn through_by(ends: &[i64], own: i64, end: Option<EndKind>) -> Option<i64> {
    let place = ends.iter().position(|&c| c == own)?;
    match (end?, ends) {
        (EndKind::Advance, [_, _, third, _]) if place < 2 => Some(own - third),
        (EndKind::Out, [_, second, _, _]) if place >= 2 => Some(own - second),
        _ => None,
    }
}

fn own_payout(o: &Objective) -> bool {
    o.kind == ObjectiveKind::CashoutComplete && o.team.as_deref() == Some(OWN_SLOT)
}

/// Where the clock runs out: the moment most reads of it agree on.
fn runs_out(clocks: &[(i64, i64)], least: usize) -> Option<i64> {
    let ends: Vec<i64> = clocks.iter().map(|(t, c)| t + c).collect();
    let near = |z: i64| ends.iter().filter(|&&x| (x - z).abs() <= 1_500).count();
    let best = ends.iter().copied().max_by_key(|&z| near(z)).filter(|&z| near(z) >= least)?;
    let mut of: Vec<i64> = ends.into_iter().filter(|x| (x - best).abs() <= 1_500).collect();
    of.sort_unstable();
    Some(of[of.len() / 2])
}

/// "ROUND 2 MATCH POINT" under the clock: which one.
pub fn round_no(lines: &[OcrLine]) -> Option<u8> {
    let mut words = lines.iter().flat_map(|l| &l.words).filter(|w| (0.07..0.12).contains(&w.y) && (0.43..0.56).contains(&w.x));
    let n = words.find_map(|w| w.text.to_uppercase().strip_prefix("ROUND").map(String::from))?;
    if n.is_empty() { words.next()?.text.parse().ok() } else { n.parse().ok() }
}

/// What the round's clock stood at as the round began (`start`), in seconds,
/// worked out from its first two minutes: it says whether the round was
/// already under way. None too when a Team Deathmatch was past its first.
pub fn opening_clock<'a>(sigs: impl IntoIterator<Item = &'a Signal>, start: i64) -> Option<i64> {
    let (mut clocks, mut later) = (Vec::new(), 0);
    for s in sigs.into_iter().filter(|s| (start..=start + 120_000).contains(&s.t())) {
        match s {
            Signal::Money { t, clock: Some(c), .. } => clocks.push((*t, *c as i64 * 1_000)),
            Signal::RoundNo { n: 2.., .. } => later += 1,
            _ => {}
        }
    }
    runs_out(&clocks, 5).filter(|_| later < 5).map(|z| (z - start) / 1_000)
}

/// What the clock said at each: the round's own, and once that has run out,
/// the overtime's.
fn how_late(out: &mut [Objective], clocks: &[(i64, i64)], extras: &[(i64, i64)]) {
    let Some(own) = runs_out(clocks, 5) else { return };
    for o in out {
        // By the reads around it: a recording that skipped some seconds has
        // the clock jump (Bernal 2026-12-03 20:30, 11 s at 7:13).
        let i = clocks.partition_point(|x| x.0 <= o.t_ms + 1_000);
        let end = runs_out(&clocks[i.saturating_sub(CLOCKS_NEAR)..i], 3).unwrap_or(own);
        let over = runs_out(&clocks[i..clocks.len().min(i + CLOCKS_NEAR)], 2).filter(|z| o.t_ms > end && *z > end + 2_000);
        let end = over.unwrap_or(end);
        // Past the last clock seen: paid as it ran out.
        o.left_ms = (end - o.t_ms >= -3_000).then_some((end - o.t_ms).max(0));
        o.overtime = o.left_ms.is_some() && (over.is_some() || end > own + OVERTIME_MS);
        if o.kind == ObjectiveKind::CashoutStarted {
            let seen = |from: i64, to: i64, v: i64| extras.iter().filter(|(t, x)| (from..=to).contains(t) && *x == v).count();
            // Read only later, it is this start's when the two make a
            // cashout's run.
            let fits = |t: i64, v: i64| t <= o.t_ms + EXTRA_WITHIN_MS || !o.overtime && o.left_ms.is_some_and(|l| RUNS_MS.contains(&(l + v)));
            let new = extras.iter().filter(|&&(t, v)| (o.t_ms - 1_000..=o.t_ms + 30_000).contains(&t) && fits(t, v)).map(|x| x.1).max_by_key(|&v| seen(o.t_ms, o.t_ms + 30_000, v));
            o.added_ms = new.filter(|&v| seen(o.t_ms, o.t_ms + 30_000, v) >= 2 && seen(i64::MIN, o.t_ms - 2_000, v) == 0);
        }
    }
}

/// Your team's row in the pictures that tell it: (when, cash, waiting). It is
/// marked by its colour or its place out left now and then; the row with just
/// that cash, the only one, is yours a while before and after too. Not while
/// another team has as much: one of the two may not have read.
fn own_rows(money: &[(i64, &MoneyRow)], paid: Vec<(i64, i64)>) -> Vec<(i64, i64, bool)> {
    let mut known: Vec<(i64, i64)> = money.iter().filter(|(_, r)| r.2.as_deref() == Some(OWN_SLOT)).filter_map(|(t, r)| r.0.map(|c| (*t, c))).collect();
    // A cash marked once may be another team's, its colour misread.
    let marks = known.clone();
    known.retain(|(t, c)| marks.iter().filter(|(u, d)| c == d && (t - u).abs() <= 2 * OWN_NEAR_MS).count() >= 2);
    known.extend(paid);
    let level: Vec<(i64, i64)> = money
        .chunk_by(|x, y| x.0 == y.0)
        .flat_map(|p| p.iter().enumerate().filter(|(i, (_, r))| r.0.is_some() && p[..*i].iter().any(|(_, q)| q.0 == r.0)).filter_map(|(_, (t, r))| r.0.map(|c| (*t, c))))
        .collect();
    money
        .chunk_by(|x, y| x.0 == y.0)
        .filter_map(|picture| {
            let t = picture[0].0;
            // Your colour on one row: no matter who else has as much.
            let mut marked = picture.iter().filter(|(_, r)| r.2.as_deref() == Some(OWN_SLOT));
            if let (Some((_, r)), None) = (marked.next(), marked.next())
                && let Some(c) = r.0.filter(|c| known.contains(&(t, *c)))
            {
                return Some((t, c, r.1.is_some()));
            }
            let cash = known.iter().filter(|(u, _)| (t - u).abs() <= OWN_NEAR_MS).filter(|(_, c)| picture.iter().any(|(_, r)| r.0 == Some(*c))).min_by_key(|(u, _)| (t - u).abs())?.1;
            let mut rows = picture.iter().filter(|(_, r)| r.0 == Some(cash));
            let (row, None) = (rows.next()?, rows.next()) else { return None };
            if level.iter().any(|(u, c)| *c == cash && (t - u).abs() <= OWN_NEAR_MS) {
                return None;
            }
            Some((t, cash, row.1.1.is_some()))
        })
        .collect()
}

/// Other teams' tries at stealing your cashout, by its bar: the ones held off,
/// and when one was stolen. `list`: when the money list was read. `ran`: whether
/// the list had a cashout of yours in that time.
fn tries(bar: &[(i64, i64, bool)], list: &[i64], out: &[Objective], ran: impl Fn(i64, i64) -> bool) -> (Vec<Objective>, Vec<i64>) {
    let mut reds: Vec<(i64, i64)> = Vec::new();
    for &(a, b, _) in bar.iter().filter(|x| x.2) {
        match reds.last_mut() {
            Some(l) if a - l.1 <= RED_AGAIN_MS => l.1 = l.1.max(b),
            _ => reds.push((a, b)),
        }
    }
    let up = |a: i64, b: i64| bar.iter().any(|x| x.0 < b && x.1 > a);
    let paid = |a: i64| out.iter().any(|o| own_payout(o) && (a - 1_000..=a + 3_000).contains(&o.t_ms));
    let mut stolen = Vec::new();
    let mut held: Vec<Objective> = Vec::new();
    let yellow = |a: i64, b: i64| bar.iter().filter(|x| !x.2).map(|x| (x.1.min(b) - x.0.max(a)).max(0)).sum::<i64>();
    for (a, b) in reds {
        // Yours ran before: a wiped team's row is red all along, and the steal
        // may be your team's (Skyway 2026-12-05 17:29, R2, 7:00). The yellow
        // doesn't say it: there is next to none at first.
        if yellow(a - YELLOW_NEAR_MS, b + YELLOW_NEAR_MS) < YELLOW_MS || !ran(a - RAN_MS, b) {
            continue;
        }
        // Yellow again a moment on (between two reds it is so too), or paid.
        if bar.iter().any(|x| !x.2 && x.1 >= b + 1_200 && x.0 <= b + 4_000) || paid(b) {
            if b - a < TRY_MS {
                continue;
            }
            let red_ms = Some(b - a);
            match held.last_mut() {
                Some(h) if a - h.t_ms <= TRIES_MS => (h.t_ms, h.red_ms) = (b, h.red_ms.max(red_ms)),
                _ => held.push(Objective { t_ms: b, kind: ObjectiveKind::CashoutDefended, who: Who::Team, team: Some(OWN_SLOT.into()), sure: true, red_ms, ..Default::default() }),
            }
        } else if b - a >= TRY_MS && !up(b + 1, b + BAR_GONE_MS) && list.iter().filter(|t| (b + 1..b + BAR_GONE_MS).contains(*t)).count() >= 2 {
            stolen.push(b);
        }
    }
    (held, stolen)
}

/// Whether your team got the money of each cashout it started or stole.
fn what_became(out: &mut [Objective], mine: &[(i64, i64, bool)], stolen: &[i64]) {
    let own = |o: &Objective| o.team.as_deref() == Some(OWN_SLOT) && matches!(o.kind, ObjectiveKind::CashoutStarted | ObjectiveKind::CashoutStolen);
    let deeds: Vec<usize> = (0..out.len()).filter(|&i| own(&out[i])).collect();
    // Your row, seen again and again with nothing to wait for, and no more
    // cash at first than a few kills brought: it was lost.
    let lost = |from: i64, to: i64| {
        if stolen.iter().any(|t| (from..to).contains(t)) {
            return true;
        }
        let span: Vec<&(i64, i64, bool)> = mine.iter().filter(|x| (from + 2_000..to - SAME_MOMENT_MS).contains(&x.0)).collect();
        let Some(had) = mine.iter().filter(|x| (x.0 - from).abs() <= OWN_NEAR_MS).min_by_key(|x| (x.0 - from).abs()).map(|x| x.1) else { return false };
        let tail = span.iter().rev().take_while(|x| !x.2).collect::<Vec<_>>();
        let had = span.iter().rfind(|x| x.2).map_or(had, |x| x.1);
        tail.len() >= 4 && tail.last().is_some_and(|x| x.1 < had + CASHOUT_MIN)
    };
    let next = |i: usize| deeds.iter().map(|&j| out[j].t_ms).find(|&t| t > out[i].t_ms).unwrap_or(i64::MAX);
    let gone: Vec<bool> = deeds.iter().map(|&i| {
        let paid = out.iter().filter(|o| own_payout(o)).map(|o| o.t_ms).find(|&t| t > out[i].t_ms).unwrap_or(i64::MAX);
        lost(out[i].t_ms, next(i).min(paid))
    }).collect();
    let mut then: Vec<Option<(Then, Option<i64>)>> = gone.iter().map(|&g| g.then_some((Then::Lost, None))).collect();
    let mut open: Vec<usize> = Vec::new();
    let mut k = 0;
    // Each payout, and whether it came as the overtime ran out: that pays
    // whatever is running then, however short.
    let paid: Vec<(i64, bool)> = out.iter().filter(|o| own_payout(o)).map(|o| (o.t_ms, o.overtime && o.left_ms.is_some_and(|l| l <= 3_000))).collect();
    for (t, at_end) in paid {
        while k < deeds.len() && out[deeds[k]].t_ms <= t {
            if !gone[k] {
                open.push(k);
            }
            k += 1;
        }
        let fits = |k: usize| {
            let (o, ran) = (&out[deeds[k]], t - out[deeds[k]].t_ms);
            ran <= *RUNS_MS.end() && (o.kind == ObjectiveKind::CashoutStolen || at_end || ran >= *RUNS_MS.start())
        };
        let which: Vec<usize> = open.iter().copied().filter(|&k| fits(k)).collect();
        if let [one] = which[..] {
            then[one] = Some((Then::Paid, Some(t)));
            open.retain(|&k| k != one);
        } else {
            // One of these: nobody can say which, and what is left of them
            // can't be told from the next payout either.
            open.retain(|k| !which.contains(k));
        }
    }
    for (&i, then) in deeds.iter().zip(then) {
        (out[i].then, out[i].paid_ms) = (then.map(|x| x.0), then.and_then(|x| x.1));
        // Its money came: the pop-up, read once, was right.
        let paid = out[i].paid_ms;
        out[i].sure |= paid.is_some() && out.iter().any(|o| own_payout(o) && o.sure && Some(o.t_ms) == paid);
    }
}

/// What a wipe in ranked leaves of a team's cash.
pub(crate) fn wiped_to(had: i64) -> i64 {
    had - had * WIPE_COSTS / 100
}

/// Whether `cash` is what `had` leaves a team that is wiped: 15% goes, half
/// at the round's very end (Skyway 2026-12-04 20:57: 22,077 to 18,765).
fn wiped(had: i64, cash: i64) -> bool {
    [wiped_to(had), had / 2].iter().any(|x| (x - cash).abs() <= 1)
}

/// Every team's cash when the round was over, first place first: the list as
/// it stood after the last payout. It is gone 3 s later, so a place read once
/// will do when its cash was on the list before, was just paid, or is what a
/// wipe left. `landed`: each payout's (when, cash, new cash).
fn standings(money: &[(i64, &MoneyRow)], landed: &[(i64, i64, i64)]) -> Option<Vec<i64>> {
    let last = money.last()?.0;
    let from = landed.iter().map(|x| x.0).max().filter(|t| last - t <= LAST_LIST_MS).unwrap_or(last - LAST_LIST_MS / 2);
    let pictures = money.chunk_by(|x, y| x.0 == y.0).count();
    // The places the list ever has (one read alone may be of another list).
    let places = (1..=4).filter(|&p| money.iter().filter(|(_, r)| r.3 == p).count() * 10 > pictures).max()?;
    let end = &money[money.partition_point(|m| m.0 < from)..];
    let late: Vec<(i64, i64)> = money[money.partition_point(|m| m.0 < from - LAST_LIST_MS)..].iter().filter_map(|(t, r)| r.0.map(|c| (*t, c))).collect();
    let known = |t: i64, c: i64| {
        late.iter().any(|&(u, d)| u != t && (d == c || (u < t && wiped(d, c)))) || landed.iter().any(|x| x.2 == c || wiped(x.2, c))
    };
    let of = |p: u8| {
        let seen: Vec<(i64, i64)> = end.iter().filter(|(_, r)| r.3 == p && r.1.is_none()).filter_map(|(t, r)| r.0.map(|c| (*t, c))).collect();
        let at = seen.iter().rposition(|&(t, c)| known(t, c))?;
        // Read once more after it, with an elim or two on top: which it was
        // at the end isn't known.
        let more = seen[at + 1..].iter().any(|x| x.1 > seen[at].1 && x.1 - seen[at].1 <= EXTRA_CASH && (x.1 - seen[at].1) % 500 == 0);
        (!more).then_some(seen[at].1)
    };
    let all: Option<Vec<i64>> = (1..=places).map(of).collect();
    all.filter(|v| v.len() >= 2 && v.is_sorted_by(|a, b| a >= b))
}

/// What `had` is among the last cash of the teams: the only one just that much
/// or up to `elims` elims more.
fn grown(last: impl Iterator<Item = i64>, had: i64, elims: i64) -> Option<i64> {
    let mut of = last.filter(|c| (0..=elims * ELIM_CASH).contains(&(c - had)) && (c - had) % ELIM_CASH == 0);
    of.next().filter(|_| of.next().is_none())
}

/// The cash of the team your team stole `cash` from at `t`: the row last
/// seen waiting for it before, and not after. Another cashout may bring as
/// much, but that row still waits. A steal takes 7 s, so the row was there
/// well before it, when yours didn't wait yet.
fn holder(money: &[(i64, &MoneyRow)], t: i64, cash: i64) -> Option<i64> {
    let between = |a: i64, b: i64| &money[money.partition_point(|m| m.0 < a)..money.partition_point(|m| m.0 < b)];
    let after = between(t + 1_000, t + LEVEL_MS);
    let still = |c: i64| after.iter().filter(|(_, r)| r.1 == Some(cash) && r.0.is_some_and(|x| (0..=EXTRA_CASH).contains(&(x - c)))).count() >= 2;
    let had = |picture: &[(i64, &MoneyRow)]| picture.iter().filter(|(_, r)| r.1 == Some(cash)).filter_map(|(_, r)| r.0).filter(|&c| !still(c)).collect::<Vec<_>>();
    match between(t - LEVEL_MS, t - SAME_MOMENT_MS).chunk_by(|x, y| x.0 == y.0).map(had).rfind(|h| !h.is_empty())?[..] {
        [one] => Some(one),
        _ => None,
    }
}

/// What `cash` changed for the team that ended with `own`. Stolen money goes
/// back to the team that held it (`back`: what that one ended with). Else it
/// may have gone to any other team, so what depends on that is not known. In
/// a knockout round the best two go through.
fn decided(ends: &[i64], own: i64, cash: i64, back: Option<i64>, end: Option<EndKind>, ended_it: bool) -> Option<Decided> {
    let mine = ends.iter().position(|&c| c == own)?;
    if own < cash || ends.iter().filter(|&&c| c == own).count() > 1 {
        return None;
    }
    let others: Vec<i64> = ends.iter().enumerate().filter(|(i, _)| *i != mine).map(|(_, &c)| c).collect();
    // Your place without it: the money gone, or with one of the others.
    let gone_to: Vec<Option<usize>> = match back {
        Some(c) => vec![others.iter().position(|&x| x == c)],
        None => std::iter::once(None).chain((0..others.len()).map(Some)).collect(),
    };
    let without: Vec<(usize, bool)> = gone_to
        .into_iter()
        .map(|to| {
            let had = |i: usize| others[i] + if to == Some(i) { cash } else { 0 };
            let above = (0..others.len()).filter(|&i| had(i) > own - cash).count();
            (above + 1, (0..others.len()).any(|i| had(i) == own - cash))
        })
        .collect();
    let through = match end? {
        EndKind::Victory => 1,
        EndKind::Advance if ends.len() == 4 => 2,
        // Out: it can only have been worth a place.
        EndKind::Out => 0,
        _ => return None,
    };
    if mine + 1 > through && through > 0 || (through == 0 && ends.len() == 4 && mine < 2) {
        return None; // the list and the result don't agree
    }
    if through > 0 {
        let what = if through == 1 { Decided::Won } else { Decided::Through };
        // The money that reached the goal ends the round there and then.
        if through == 1 && ended_it || without.iter().all(|&(p, _)| p > through) {
            return Some(what);
        }
        if without.iter().any(|&(p, level)| p > through || (level && p + 1 > through)) {
            return None;
        }
    }
    if without.iter().all(|&(p, _)| p > mine + 1) {
        Some(Decided::Place)
    } else if without.iter().all(|&(p, level)| p == mine + 1 && !level) {
        Some(Decided::Nothing)
    } else {
        None
    }
}

/// The most rows fitting `fits` that at least `pictures` of these reads show
/// at once.
fn at_once(reads: &[(i64, &MoneyRow)], pictures: usize, fits: impl Fn(&MoneyRow) -> bool) -> usize {
    let mut n: Vec<usize> = reads.chunk_by(|x, y| x.0 == y.0).map(|p| p.iter().filter(|(_, r)| fits(r)).count()).collect();
    n.sort_unstable_by(|a, b| b.cmp(a));
    n.get(pictures - 1).copied().unwrap_or(0)
}

/// Every payout in a money list whose rows' teams aren't known (else
/// `crate::cashpanel` tells): a team seen waiting for an amount, then
/// seen with that much more cash. A kill's reward can bring another team to
/// just that sum, and two teams can be level, so the rows are counted too:
/// one more with about the new cash, one fewer waiting.
fn payouts(money: &[(i64, &MoneyRow)]) -> Vec<Payout> {
    let mut amounts: BTreeMap<i64, u32> = BTreeMap::new();
    for a in money.iter().filter_map(|(_, r)| r.1) {
        *amounts.entry(a).or_default() += 1;
    }
    // A waiting amount shows for minutes: one hardly ever read is a misread.
    amounts.retain(|_, n| *n >= 5);
    let between = |a: i64, b: i64| &money[money.partition_point(|m| m.0 < a)..money.partition_point(|m| m.0 < b)];
    let about = |x: Option<i64>, y: i64| x.is_some_and(|x| (x - y).abs() <= EXTRA_CASH);
    let mut out: Vec<Payout> = Vec::new();
    for picture in money.chunk_by(|x, y| x.0 == y.0) {
        let t = picture[0].0;
        for &a in amounts.keys() {
            let before = between(t - WAITED_MS, t);
            // Rows with just that much more than one seen waiting, the one
            // seen waiting latest first: (when, reward on top, from, to).
            let mut paid: Vec<(i64, i64, i64, i64)> = Vec::new();
            for to in picture.iter().filter(|(_, r)| r.1 != Some(a)).filter_map(|(_, r)| r.0) {
                let waited: Vec<(i64, i64)> = before.iter().filter(|(_, r)| r.1 == Some(a)).filter_map(|(mt, r)| r.0.map(|from| (*mt, from))).filter(|(_, from)| (0..=EXTRA_CASH).contains(&(to - from - a))).collect();
                // Seen waiting once: only for just that much.
                if let Some(&(at, from)) = waited.iter().max().filter(|x| waited.len() >= 2 || to - x.1 == a) {
                    paid.push((-at, to - from - a, from, to));
                }
            }
            paid.sort_unstable();
            for (_, _, from, to) in paid {
                let recent = |x: &&Payout| x.cash == a && t - x.t < WAITED_MS;
                let after = between(t, t + HOLDS_MS);
                // The rows near the new cash before, those just paid included.
                let level = |x: &&Payout| recent(x) && (x.to - to).abs() <= EXTRA_CASH;
                let had = at_once(between(t - LEVEL_MS, t), 2, |r| about(r.0, to)).max(out.iter().find(level).map_or(0, |x| x.had + out.iter().filter(level).count()));
                let pictures = if between(t + 1, t + HOLDS_MS).chunk_by(|x, y| x.0 == y.0).count() < ROUND_ENDS { 1 } else { 2 };
                let now = at_once(picture, 1, |r| about(r.0, to)).min(at_once(after, pictures, |r| about(r.0, to)));
                let waits = |r: &MoneyRow| r.1 == Some(a) && about(r.0, from);
                let gone = at_once(before, 1, waits).saturating_sub(at_once(between(t, t + WAITED_MS), 1, waits));
                if now <= had || gone <= out.iter().filter(|x| recent(x) && (x.from - from).abs() <= EXTRA_CASH).count() {
                    continue;
                }
                let sure = to - from == a || at_once(after, 2, |r| about(r.0, to)) > had;
                let (team, not_yours) = whose(money, t, a, from, to);
                out.push(Payout { t, cash: a, from, to, had, team, not_yours, sure });
            }
        }
    }
    out
}

/// Whether the row with about `from` is the one that began to wait for `a` as
/// your team stole it at `t`: the only new one just then.
fn taken(money: &[(i64, &MoneyRow)], t: i64, a: i64, from: i64) -> bool {
    let between = |a: i64, b: i64| &money[money.partition_point(|m| m.0 < a)..money.partition_point(|m| m.0 < b)];
    let waiting = |rows: &[(i64, &MoneyRow)]| -> Vec<i64> { rows.iter().filter(|(_, r)| r.1 == Some(a)).filter_map(|(_, r)| r.0).collect() };
    let near = |x: i64, y: i64| (x - y).abs() <= EXTRA_CASH;
    // The pop-up may be read a few seconds after the list has changed.
    let before = waiting(between(t - WAITED_MS, t - POPUP_TO_MONEY_MS));
    let new: Vec<i64> = waiting(between(t - POPUP_TO_MONEY_MS, t + SAME_MOMENT_MS)).into_iter().filter(|&c| !before.iter().any(|&b| near(b, c))).collect();
    before.len() >= 2 && !new.is_empty() && new.iter().all(|&c| near(c, from))
}

/// Whose payout, and whether your team is ruled out. Only pictures that show
/// the paid row count, told by its cash: a colour read on that row speaks for
/// a team, one on another row in the same picture against it. The reads
/// nearest the payout decide, as a cashout may have changed hands before.
fn whose(money: &[(i64, &MoneyRow)], t: i64, a: i64, from: i64, to: i64) -> (Option<String>, bool) {
    let near = &money[money.partition_point(|m| m.0 < t - COLOUR_BEFORE_MS)..money.partition_point(|m| m.0 < t + COLOUR_AFTER_MS)];
    let mut seen: Vec<(i64, &str, bool)> = Vec::new();
    for picture in near.chunk_by(|x, y| x.0 == y.0) {
        let at = picture[0].0;
        let paid = |r: &MoneyRow| if at < t { r.0 == Some(from) && r.1 == Some(a) } else { r.0 == Some(to) && r.1 != Some(a) };
        if picture.iter().filter(|(_, r)| paid(r)).count() == 1 {
            seen.extend(picture.iter().filter_map(|(_, r)| Some(((at - t).abs(), r.2.as_deref()?, paid(r)))));
        }
    }
    seen.sort_by_key(|x| x.0);
    // One read can be a misread: two of a team's nearest three say yes or no.
    let verdict = |slot: &str| {
        let of: Vec<bool> = seen.iter().filter(|x| x.1 == slot).take(3).map(|x| x.2).collect();
        let yes = of.iter().filter(|&&x| x).count();
        if yes >= 2 { Some(true) } else if of.len() - yes >= 2 { Some(false) } else { None }
    };
    let teams = [OWN_SLOT, "orange", "pink", "purple"].map(|s| (s, verdict(s)));
    let only = |v: Option<bool>| match teams.iter().filter(|x| x.1 == v).collect::<Vec<_>>()[..] {
        [one] => Some(one.0),
        _ => None,
    };
    let team = if teams.iter().any(|x| x.1 == Some(true)) { only(Some(true)) } else { only(None) };
    (team.map(str::to_string), team.map_or(teams[0].1 == Some(false), |s| s != OWN_SLOT))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ObjectiveKind::*;

    /// A line of words side by side from (x, y).
    fn line(x: f32, y: f32, text: &str) -> OcrLine {
        let mut at = x;
        OcrLine::from_words(
            text.split(' ')
                .map(|t| {
                    let w = OcrWord { text: t.into(), x: at, y, w: 0.01 * t.len() as f32, h: 0.02, rgb: None, letters: None, clear: None, icon: None, again: false };
                    at += w.w + 0.004;
                    w
                })
                .collect(),
        )
    }
    fn read(x: f32, y: f32, text: &str) -> Vec<(ObjectiveKind, Who, Option<i64>)> {
        popups(&[line(x, y, text)])
    }
    fn popup(t: i64, kind: ObjectiveKind, who: Who, cash: Option<i64>) -> Signal {
        Signal::Objective { t, kind, who, cash }
    }
    fn money(t: i64, rows: &[(i64, i64, &str)]) -> Signal {
        // 0: not read; "": no colour read.
        Signal::Money { t, rows: rows.iter().map(|&(c, w, s)| ((c > 0).then_some(c), (w > 0).then_some(w), (!s.is_empty()).then(|| s.to_string()))).zip(1..).map(|((c, w, s), p)| (c, w, s, p)).collect(), clock: None, extra: None }
    }

    /// Every wording as the reader gave it (night-root games, 2026-12-04..06).
    #[test]
    fn pop_ups_are_read_through_misread_letters_and_junk() {
        assert_eq!(read(0.40, 0.67, "TEAM OPENED VAULT BONUS $1,000"), [(VaultOpened, Who::Teammate, None)]);
        assert_eq!(read(0.43, 0.71, "VAUL PENED + 500"), [(VaultOpened, Who::You, None)]);
        assert_eq!(read(0.40, 0.67, "TEAM STARTED (ASHOUT BONUS $3,000"), [(CashoutStarted, Who::Teammate, None)]);
        assert_eq!(read(0.41, 0.71, "CASHOIJT STARTED 1000"), [(CashoutStarted, Who::You, None)]);
        assert_eq!(read(0.38, 0.71, "TEAM STOLEACASHOUT ) + 500"), [(CashoutStolen, Who::Teammate, None)]);
        assert_eq!(read(0.42, 0.67, "ASHOUTSTOLEN BONUS $1,000"), [(CashoutStolen, Who::You, None)]);
        assert_eq!(read(0.41, 0.67, "CA5HOUT COMPLETE BONUS $12,000"), [(CashoutComplete, Who::Team, Some(12_000))]);
        assert_eq!(read(0.38, 0.71, "WWWTCOWLETE CASHOUT COMPLETE NO 200 + 200"), [(CashoutComplete, Who::Team, None)]);
        // On the death screen it sits a little higher.
        assert_eq!(read(0.40, 0.69, "CASHOUT COMPLETE 200"), [(CashoutComplete, Who::Team, None)]);
    }

    /// The bars of the money list tell a steal of your team that no pop-up did; one
    /// with a pop-up stays that one, and another team's isn't yours.
    #[test]
    fn a_steal_told_by_the_bars_alone() {
        use crate::cashbars::{End, Try};
        let steal = |t: i64, by: Option<&str>, end| Signal::Steal { t, one: Try { team: "pink".into(), by: by.map(String::from), from_ms: t - 7_000, to_ms: t, end, reds: 6 } };
        let sigs = [popup(101_500, CashoutStolen, Who::You, None), popup(102_500, CashoutStolen, Who::You, None), steal(100_000, Some("blue"), End::Stolen), steal(200_000, Some("blue"), End::Stolen), steal(250_000, Some("orange"), End::Stolen), steal(300_000, None, End::Stopped)];
        let got: Vec<_> = settle(&sigs, None).objectives.into_iter().map(|o| (o.t_ms, o.kind, o.who, o.sure)).collect();
        assert_eq!(got, [(101_500, CashoutStolen, Who::You, true), (200_000, CashoutStolen, Who::Team, true)]);
    }

    /// Skyway 2026-12-04 20:57, 6:48, and Monaco 2026-12-05 18:26, 3:30 and
    /// 9:25, where the cash took the yellow of the amount beside it.
    #[test]
    fn cash_read_with_junk_or_in_yellow() {
        assert_eq!((amount("-4$34,000."), amount("$12;500"), amount("$36'500")), (Some(34_000), Some(12_500), Some(36_500)));
        let word = |text: &str, x: f32, w: f32, rgb| OcrWord { text: text.into(), x, y: 0.09, w, h: 0.02, rgb: Some(rgb), letters: None, clear: None, icon: None, again: false };
        let row = |words: Vec<OcrWord>| money_rows(&[OcrLine::from_words(words)]).into_iter().map(|r| (r.0, r.1)).collect::<Vec<_>>();
        assert_eq!(row(vec![word("-4$34,000.", 0.049, 0.055, [131, 60, 219])]), [(Some(34_000), None)]);
        assert_eq!(row(vec![word("$23,000'", 0.070, 0.036, [177, 184, 23]), word("$18,000", 0.116, 0.034, [201, 205, 15])]), [(Some(23_000), Some(18_000))]);
        assert_eq!(row(vec![word("$18,000", 0.070, 0.034, [201, 205, 15])]), [(None, Some(18_000))], "slid left");
    }

    #[test]
    fn other_text_there_is_no_objective() {
        for t in ["PRESS START", "TEAM WIPE BONUS", "TEAM RESTOCK 40 FANS", "CASHOUT", "VAULT", "DEFENSE BONUS", "ELIMINATED TWRCOKIMMUZT", "ELIMINATED 644-REBC-HOV", "CASHOUT $8000"] {
            assert!(read(0.41, 0.70, t).is_empty(), "{t}");
        }
        // Prompts at the station: not done yet.
        assert!(read(0.47, 0.586, "BEING STOLEN").is_empty());
        // The rules on the loading screen.
        assert!(read(0.029, 0.81, "EARN CASH: STARTING A CASHOUT").is_empty());
    }

    #[test]
    fn money_list_rows() {
        let w = |text: &str, x: f32, y: f32, rgb: Option<[u8; 3]>| OcrWord { text: text.into(), x, y, w: 0.02, h: 0.014, rgb, letters: None, clear: None, icon: None, again: false };
        let rows = money_rows(&[
            OcrLine::from_words(vec![w("1", 0.041, 0.05, None), w("VI", 0.049, 0.05, Some([140, 60, 220])), w("$5,500", 0.07, 0.05, None), w("$8,000", 0.11, 0.05, None)]),
            OcrLine::from_words(vec![w("SI'OOO", 0.07, 0.094, None)]),
            OcrLine::from_words(vec![w("KNOCKOUT", 0.036, 0.14, None), w("ZONE", 0.075, 0.14, None)]),
            OcrLine::from_words(vec![w("3", 0.033, 0.176, None), w("$14,875", 0.07, 0.176, None)]),
        ]);
        assert_eq!(rows, [(Some(5_500), Some(8_000), Some("purple".into()), 1), (Some(1_000), None, None, 2), (Some(14_875), None, Some("blue".into()), 3)]);
    }

    /// Monaco 2026-12-04 17:16, 2:46 ("$0 + $10,000" stands further left) and
    /// Bernal 2026-12-05 13:36, 6:18 and 8:15 (the list tilted: the amounts
    /// slide into the next column, and scenery tints them).
    #[test]
    fn money_list_rows_short_or_tilted() {
        let w = |text: &str, x: f32, y: f32, rgb: Option<[u8; 3]>| OcrWord { text: text.into(), x, y, w: 0.02, h: 0.014, rgb, letters: None, clear: None, icon: None, again: false };
        let rows = money_rows(&[
            OcrLine::from_words(vec![w("SO", 0.07, 0.05, None), w("+", 0.084, 0.056, Some([202, 210, 22])), w("$10,000", 0.092, 0.05, Some([202, 205, 19]))]),
            OcrLine::from_words(vec![w("$10,000", 0.073, 0.099, Some([201, 207, 18]))]),
            OcrLine::from_words(vec![w("$30,000", 0.061, 0.176, Some([154, 101, 123]))]),
        ]);
        assert_eq!(rows, [(Some(0), Some(10_000), None, 1), (None, Some(10_000), None, 2), (Some(30_000), None, None, 3)]);
    }

    /// Monaco 2026-12-04 18:54, R1, 9:47: the list over a yellow room.
    #[test]
    fn white_cash_over_a_yellow_room_is_cash() {
        let word = |x: f32, text: &str, rgb: [u8; 3]| OcrWord { text: text.into(), x, y: 0.094, w: 0.035, h: 0.02, rgb: Some(rgb), letters: None, clear: None, icon: None, again: false };
        let row = |w: Vec<OcrWord>| money_rows(&[OcrLine::from_words(w)]).into_iter().map(|r| (r.0, r.1)).collect::<Vec<_>>();
        assert_eq!(row(vec![word(0.070, "$31,000", [176, 155, 18])]), [(Some(31_000), None)]);
        assert_eq!(row(vec![word(0.070, "$32,000", [175, 155, 17]), word(0.116, "$18,000", [211, 210, 18])]), [(Some(32_000), Some(18_000))]);
        assert_eq!(row(vec![word(0.115, "$18,000", [186, 194, 29])]), [(None, Some(18_000))]);
    }

    /// The top left corner of a picture, on a black frame.
    fn shown(fixture: &str) -> crate::ocr::Image {
        let pic = crate::ocr::Image::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/money").join(fixture)).unwrap();
        let mut img = crate::ocr::Image { width: 1920, height: 1080, bgra: vec![0; 1920 * 1080 * 4] };
        for (to, from) in img.bgra.chunks_exact_mut(1920 * 4).zip(pic.bgra.chunks_exact(pic.width as usize * 4)) {
            to[..from.len()].copy_from_slice(from);
        }
        img
    }

    /// Galaxy Estates 2026-12-22 20:31, R2, 23:56: the list tilts as the round
    /// ends. Its words as they read, only one logo among them.
    #[test]
    fn every_row_has_its_logos_colour() {
        let img = shown("tilted.jpg");
        let w = |text: &str, x: f32, cy: f32, rgb: Option<[u8; 3]>| OcrLine::from_words(vec![OcrWord { text: text.into(), x, y: cy - 0.008, w: 0.035, h: 0.016, rgb, letters: None, clear: None, icon: None, again: false }]);
        let mut lines = vec![w("$42,985", 0.07, 0.078, None), w("$29,900", 0.07, 0.121, None), w("KNOCKOUT", 0.036, 0.158, None), w("VI", 0.049, 0.198, Some([138, 61, 227])), w("$22,769", 0.07, 0.199, None), w("$15,095", 0.07, 0.241, None)];
        lines.extend(logos(&img, &lines));
        let row = |cash: i64, team: &str, p: u8| (Some(cash), None, Some(team.to_string()), p);
        assert_eq!(money_rows(&lines), [row(42_985, "blue", 1), row(29_900, "pink", 2), row(22_769, "purple", 3), row(15_095, "orange", 4)]);
        // "$0" read as "SO" has a logo as well.
        let none = [w("SO", 0.07, 0.121, None)];
        assert_eq!(money_rows(&[&none[..], &logos(&img, &none)].concat()), [row(0, "pink", 2)]);
    }

    /// Seoul 2026-12-04 20:32, R1, 11:35, and Las Vegas 2026-12-04 21:43, the
    /// final, 11:12: the list as the round ends, all of it clear, and none of
    /// it read in the whole picture. Bernal 2026-12-22 21:22, R1, 5:02: clouds.
    #[test]
    fn cash_the_whole_picture_missed() {
        let read = |f: &str| {
            let img = shown(f);
            let lines = read_list(&crate::ocr::Ocr::new().unwrap(), &img, &[]).unwrap();
            money_rows(&lines).into_iter().map(|r| (r.0, r.2)).collect::<Vec<_>>()
        };
        let row = |cash: i64, team: &str| (Some(cash), Some(team.to_string()));
        assert_eq!(read("end_seoul.jpg"), [row(61_325, "blue"), row(44_484, "purple"), row(19_391, "orange"), row(3_283, "pink")]);
        assert_eq!(read("end_vegas.jpg"), [row(50_000, "purple"), row(25_000, "blue")]);
        // Your own row stands on the brightest cloud.
        assert_eq!(read("clouds.jpg")[..3], [row(15_775, "purple"), row(12_775, "pink"), row(7_000, "orange")]);
    }

    /// Seoul 2026-12-22 20:19, 8:57: "$26,000" read once as "$6,000", and
    /// 18,000 more than that is about what it has.
    #[test]
    fn a_cash_misread_once_is_no_payout() {
        let row = |cash: i64, waits: bool| [(cash, if waits { 18_000 } else { 0 }, "pink"), (27_000, 0, "blue")];
        let s: Vec<Signal> = (0..30).map(|i| money(i * 1_000, &row(if i == 20 { 6_000 } else { 26_000 }, i != 19 && i != 23))).collect();
        assert_eq!(paid(&s), []);
    }

    /// Monaco 2026-12-05 18:26, R1, 3:18: pink and purple waited with as much,
    /// and the row that was paid had no colour yet, changing places.
    #[test]
    fn the_one_of_two_that_waits_no_more() {
        let mut s: Vec<Signal> = (0..10).map(|i| money(i * 1_000, &[(if i < 8 { 4_000 } else { 0 }, 8_000, "pink"), (4_000, 8_000, "purple"), (8_500, 0, "blue")])).collect();
        s.push(money(10_000, &[(4_500, 8_000, ""), (8_500, 0, ""), (12_000, 0, "")]));
        s.extend((11..15).map(|i| money(i * 1_000, &[(4_500, 8_000, "purple"), (if i == 11 { 12_000 } else { 0 }, 0, "pink"), (8_500, 0, "blue")])));
        s.extend((20..26).map(|i| money(i * 1_000, &[(12_500, 0, "purple"), (12_000, 0, ""), (9_500, 0, "blue")])));
        assert_eq!(paid(&s), [(10, 8_000, Who::Enemy, Some("pink".into())), (20, 8_000, Who::Enemy, Some("purple".into()))]);
    }

    /// What was paid to whom, with every row's colour.
    fn paid(s: &[Signal]) -> Vec<(i64, i64, Who, Option<String>)> {
        settle(s, None).objectives.into_iter().map(|o| (o.t_ms / 1_000, o.cash.unwrap_or(0), o.who, o.team)).collect()
    }

    /// Galaxy Estates 2026-12-22 20:31, the final, 35:51: level with pink,
    /// your team stole the last cashout from it 2 s before it was paid. Your
    /// cash didn't read while it waited, and read wrong once after.
    #[test]
    fn a_steal_paid_two_seconds_later() {
        let mut s: Vec<Signal> = (0..12).map(|i| money(i * 1_000, &[(25_000, 25_000, "pink"), (25_000, 0, "blue")])).collect();
        s.push(money(12_000, &[(0, 0, ""), (0, 25_000, "blue")]));
        s.push(money(14_000, &[(50_600, 0, "blue")]));
        s.push(money(15_000, &[(50_000, 0, "blue")]));
        assert_eq!(paid(&s), [(14, 25_000, Who::Team, Some("blue".into()))]);
        // It won the final, though pink's cash was never seen again.
        s.extend([popup(11_000, CashoutStolen, Who::You, None), popup(12_000, CashoutStolen, Who::You, None)]);
        let decided = |end: EndKind| settle(&s, Some(end)).objectives.into_iter().map(|o| (o.kind, o.decided)).collect::<Vec<_>>();
        assert_eq!(decided(EndKind::Victory), [(CashoutStolen, Some(Decided::Won)), (CashoutComplete, Some(Decided::Won))]);
        assert_eq!(decided(EndKind::Out), [(CashoutStolen, None), (CashoutComplete, None)]);
    }

    /// Galaxy Estates 2026-12-22 20:31, R2, 16:47: purple is paid while
    /// orange, $1,500 to $2,000 behind it, waits for as much.
    #[test]
    fn a_payout_while_a_team_near_it_waits_on() {
        let mut s: Vec<Signal> = (0..10).map(|i| money(i * 1_000, &[(5_500, 8_000, "purple"), (3_500, 8_000, "orange"), (6_000, 0, "blue"), (0, 0, "pink")])).collect();
        s.extend((10..14).map(|i| money(i * 1_000, &[(13_500, 0, "purple"), (3_500, 8_000, "orange"), (6_000, 0, "blue")])));
        s.extend((14..18).map(|i| money(i * 1_000, &[(13_500, 0, "purple"), (4_000, 8_000, "orange"), (6_500, 0, "blue")])));
        // Orange was wiped a second after its payout.
        s.push(money(18_000, &[(13_500, 0, "purple"), (12_000, 0, "orange"), (6_500, 0, "blue")]));
        s.extend((19..30).map(|i| money(i * 1_000, &[(13_500, 0, "purple"), (10_200, 0, "orange"), (6_500, 0, "blue")])));
        assert_eq!(paid(&s), [(10, 8_000, Who::Enemy, Some("purple".into())), (18, 8_000, Who::Enemy, Some("orange".into()))]);
    }

    /// Galaxy Estates 2026-12-22 20:31, R2, 20:26: purple stole a cashout and
    /// was paid the same second, then wiped, all while the list was dark.
    #[test]
    fn paid_and_wiped_unseen() {
        let game = |to: i64| {
            let mut s: Vec<Signal> = (0..8).map(|i| money(i * 1_000, &[(19_200, 12_000, "orange"), (22_100, 0, "blue"), (16_325, 0, "purple"), (4_400, 0, "pink")])).collect();
            s.extend((20..30).map(|i| money(i * 1_000, &[(to, 0, "purple"), (22_100, 0, "blue"), (19_700, 0, "orange"), (4_400, 0, "pink")])));
            paid(&s)
        };
        assert_eq!(game(24_926), [(20, 12_000, Who::Enemy, Some("purple".into()))], "85% of 16,325 + 12,000 + 1,000");
        assert_eq!(game(24_326), [], "fits nothing");
        // Cash that never changed was never paid, though 85% of 51,000 + 8,000
        // + 1,000 is 51,000 again.
        let s: Vec<Signal> = (0..40).map(|i| money(i * 1_000, &[(51_000, 0, "purple"), (22_100, if i < 20 { 8_000 } else { 0 }, "blue")])).collect();
        assert_eq!(paid(&s), []);
        // Monaco 2026-12-05 18:26, R2, 10:44: purple's "18,000" read once as
        // 8,000, and an elim that takes pink to 85% of 42,000 + 8,000.
        let mut s: Vec<Signal> = (0..40).map(|i| money(i * 1_000, &[(42_000 + if i < 20 { 0 } else { 500 }, 18_000, "pink"), (14_000, if i == 8 { 8_000 } else { 18_000 }, "purple")])).collect();
        s.extend((0..6).map(|i| money(i * 1_000 - 100_000, &[(38_000, 8_000, "pink"), (14_000, 0, "purple")])));
        assert_eq!(paid(&s), []);
    }

    /// Galaxy Estates 2026-12-22 20:31, R2, 14:45 and the final, 26:39: lost
    /// to another team, with more than $5,000 from elims and a vault since;
    /// and lost with both teams on $0, until the next steal.
    #[test]
    fn a_lost_cashout_with_cash_since_or_a_team_level() {
        let mut s: Vec<Signal> = (0..60).map(|i| money(i * 1_000, &[(5_000, 8_000, "blue"), (4_000, 0, "orange")])).collect();
        s.extend((60..100).map(|i| money(i * 1_000, &[(5_000 + (i - 60) / 10 * 2_000, 0, "blue"), (4_000, 8_000, "orange")])));
        s.extend([popup(0, CashoutStarted, Who::Teammate, None), popup(1_000, CashoutStarted, Who::Teammate, None)]);
        assert_eq!(settle(&s, None).objectives[0].then, Some(Then::Lost));
        let level = |own: i64| [(Some(0), None, Some("pink".to_string()), 1), (Some(0), (own > 0).then_some(own), Some("blue".to_string()), 2)];
        let mut s: Vec<Signal> = (0..60).map(|i| Signal::Money { t: i * 1_000, rows: level(25_000).to_vec(), clock: None, extra: None }).collect();
        s.extend((60..90).map(|i| Signal::Money { t: i * 1_000, rows: level(0).to_vec(), clock: None, extra: None }));
        s.extend((90..99).map(|i| Signal::Money { t: i * 1_000, rows: level(25_000).to_vec(), clock: None, extra: None }));
        s.extend([popup(0, CashoutStarted, Who::Teammate, None), popup(1_000, CashoutStarted, Who::Teammate, None), popup(91_000, CashoutStolen, Who::You, None)]);
        let o = settle(&s, None).objectives;
        assert_eq!((o[0].then, o[1].then), (Some(Then::Lost), None));
    }

    /// Galaxy Estates 2026-12-22 20:31, R1, 11:44: stolen from purple, which
    /// was wiped after it. With the money purple would have been first.
    #[test]
    fn a_steal_from_a_team_wiped_since_won_a_place() {
        let mut s: Vec<Signal> = (0..10).map(|i| money(i * 1_000, &[(28_275, 18_000, "purple"), (37_400, 0, "blue"), (30_325, 0, "pink"), (1_194, 0, "orange")])).collect();
        s.extend((10..23).map(|i| money(i * 1_000, &[(39_400, 18_000, "blue"), (30_325, 0, "pink"), (28_775, 0, "purple"), (1_194, 0, "orange")])));
        s.extend((23..34).map(|i| money(i * 1_000, &[(33_915, 18_000, "blue"), (31_825, 0, "pink"), (24_459, 0, "purple"), (1_194, 0, "orange")])));
        s.extend((34..37).map(|i| money(i * 1_000, &[(51_915, 0, "blue"), (31_825, 0, "pink"), (24_459, 0, "purple"), (1_194, 0, "orange")])));
        s.extend([popup(10_000, CashoutStolen, Who::Teammate, None), popup(11_000, CashoutStolen, Who::Teammate, None), popup(34_000, CashoutComplete, Who::Team, Some(18_000))]);
        let o = settle(&s, Some(EndKind::Advance)).objectives;
        assert_eq!(o.iter().map(|x| (x.kind, x.decided)).collect::<Vec<_>>(), [(CashoutStolen, Some(Decided::Place)), (CashoutComplete, Some(Decided::Place))]);
    }

    /// Monaco 2026-12-04 18:54, Match 1, 0:54: one pop-up over four pictures.
    #[test]
    fn one_pop_up_is_one_event() {
        let s: Vec<Signal> = [0, 1_001, 2_009, 3_009].iter().map(|&t| popup(t, CashoutStarted, Who::Teammate, None)).collect();
        assert_eq!(settle(&s, None).objectives, [Objective { t_ms: 0, kind: CashoutStarted, who: Who::Teammate, team: Some("blue".into()), cash: None, sure: true, ..Default::default() }]);
        assert!(!settle(&s[..1], None).objectives[0].sure, "read once");
    }

    /// Monaco 2026-12-04 18:54, Match 2, 4:23: two teams have $4,000, yours
    /// waits for $8,000 and gets it. The money and the pop-up are one event.
    #[test]
    fn a_pop_up_and_its_money_are_one_cashout() {
        let mut s: Vec<Signal> = (0..10).map(|i| money(i * 1_000, &[(16_000, 0, ""), (4_000, 8_000, ""), (4_000, 0, ""), (2_500, 0, "purple")])).collect();
        s.extend((10..20).map(|i| money(i * 1_000, &[(16_000, 0, ""), (12_000, 0, ""), (4_500, 0, ""), (3_000, 0, "")])));
        s.push(popup(10_000, CashoutComplete, Who::Team, Some(8_000)));
        s.push(popup(11_000, CashoutComplete, Who::Team, None));
        assert_eq!(settle(&s, None).objectives, [Objective { t_ms: 10_000, kind: CashoutComplete, who: Who::Team, team: Some("blue".into()), cash: Some(8_000), sure: true, ..Default::default() }]);
    }

    /// Kyoto 2026-12-23 21:32, R1, 3:03: two elims, "Defense bonus" and "Team wipe
    /// bonus" came first, and "Cashout complete" was up 9 s after the money.
    #[test]
    fn a_pop_up_that_waited_for_others_is_still_its_money() {
        // Paid at 0:30; `again`: pink's stolen the next second and paid at 0:45, for as much.
        let game = |again: bool, told: &[i64]| {
            let rows = |i: i64| match i {
                0..30 => (6_000, 8_000, 8_000),
                30 => (14_000, 0, 8_000),
                _ if !again => (14_000, 0, 8_000),
                31..45 => (15_000, 8_000, 0),
                _ => (23_000, 0, 0),
            };
            let mut s: Vec<Signal> = (0..60).map(|i| (i, rows(i))).map(|(i, (cash, runs, pinks))| money(i * 1_000, &[(cash, runs, "blue"), (3_400, 0, "orange"), (3_000, pinks, "pink"), (4_125, 0, "purple")])).collect();
            s.extend(told.iter().flat_map(|t| [0, 1_000, 2_000].map(|i| popup(t + i, CashoutComplete, Who::Team, Some(8_000)))));
            paid(&s)
        };
        let is = |t: i64| (t, 8_000, Who::Team, Some("blue".to_string()));
        assert_eq!(game(false, &[39_145]), [is(30)]);
        // Two for as much stay two, also when one of them had no pop-up.
        for told in [&[30_000, 45_000][..], &[45_000], &[30_000], &[]] {
            assert_eq!(game(true, told), [is(30), is(45)], "{told:?}");
        }
        assert_eq!(game(true, &[39_145, 45_000]).len(), 2);
    }

    /// Bernal 2026-12-05 19:29, Match 1: your whole team is down (free
    /// camera, no pop-up) as its $12,000 comes in.
    #[test]
    fn a_cashout_while_all_down_comes_from_the_money() {
        let mut s: Vec<Signal> = (0..9).map(|i| money(i * 1_000, &[(33_000, 0, ""), (17_808, 12_000, "blue"), (5_526, 0, ""), (983, 0, "")])).collect();
        s.extend((9..20).map(|i| money(i * 1_000, &[(6_026, 0, ""), (1_261, 0, "orange")])));
        s.extend((20..26).map(|i| money(i * 1_000, &[(33_000, 0, ""), (29_808, 0, ""), (6_026, 0, ""), (1_261, 0, "")])));
        assert_eq!(settle(&s, None).objectives, [Objective { t_ms: 20_000, kind: CashoutComplete, who: Who::Team, team: Some("blue".into()), cash: Some(12_000), sure: true, ..Default::default() }]);
    }

    fn pink_cashes_out(own: &str, purple: &str) -> Vec<Objective> {
        let mut s: Vec<Signal> = (0..10).map(|i| money(i * 1_000, &[(6_000, 0, purple), (3_500, 8_000, ""), (6_500, 0, own), (4_500, 0, "orange")])).collect();
        s.extend((10..20).map(|i| money(i * 1_000, &[(6_000, 0, purple), (11_500, 0, ""), (6_500, 0, own), (4_500, 0, "")])));
        settle(&s, None).objectives
    }

    /// Monaco 2026-12-04 18:54, Match 1, 3:06: another team's, told by
    /// elimination; with fewer colours read it stays "another team", and
    /// with yours unread too, nobody's in particular.
    #[test]
    fn another_teams_cashout_is_named_only_as_far_as_seen() {
        let who = |o: Vec<Objective>| {
            assert_eq!(o.len(), 1, "{o:?}");
            assert_eq!((o[0].kind, o[0].cash, o[0].t_ms), (CashoutComplete, Some(8_000), 10_000));
            (o[0].who, o[0].team.clone())
        };
        assert_eq!(who(pink_cashes_out("blue", "purple")), (Who::Enemy, Some("pink".into())));
        assert_eq!(who(pink_cashes_out("blue", "")), (Who::Enemy, None));
        assert_eq!(who(pink_cashes_out("", "")), (Who::Unknown, None));
    }

    /// Skyway 2026-12-04 20:57, Match 1, 3:32 and 3:38: purple is paid, then
    /// orange, to nearly the same sum.
    #[test]
    fn two_payouts_close_together_are_two() {
        let mut s: Vec<Signal> = (0..10).map(|i| money(i * 1_000, &[(7_000, 8_000, "orange"), (6_000, 8_000, "purple"), (1_148, 0, "pink"), (361, 0, "blue")])).collect();
        s.extend((10..16).map(|i| money(i * 1_000, &[(7_500, 8_000, "orange"), (14_500, 0, "purple"), (1_148, 0, "pink"), (361, 0, "blue")])));
        s.extend((16..32).map(|i| money(i * 1_000, &[(15_500, 0, "orange"), (15_000, 0, "purple"), (1_148, 0, "pink"), (361, 0, "blue")])));
        let o: Vec<_> = settle(&s, None).objectives.into_iter().map(|o| (o.t_ms, o.team)).collect();
        assert_eq!(o, [(10_000, Some("purple".into())), (16_000, Some("orange".into()))]);
    }

    /// Galaxy Estates 2026-12-05 19:09, Match 2, 10:41: level with orange,
    /// your team stole the last cashout from it and is paid.
    #[test]
    fn a_stolen_cashout_is_not_its_first_holders() {
        let mut s: Vec<Signal> = (0..10).map(|i| money(i * 1_000, &[(25_000, 25_000, "orange"), (25_000, 0, "blue")])).collect();
        s.extend((10..20).map(|i| money(i * 1_000, &[(25_000, 25_000, "blue"), (25_000, 0, "orange")])));
        s.extend((20..23).map(|i| money(i * 1_000, &[(50_000, 0, "blue"), (25_000, 0, "orange")])));
        let o = settle(&s, None).objectives;
        assert_eq!(o.len(), 1, "{o:?}");
        assert_eq!((o[0].t_ms, o[0].who, o[0].cash), (20_000, Who::Team, Some(25_000)));
    }

    /// Las Vegas 2026-12-05 13:50, Match 1, 6:33: a kill takes purple to just
    /// what pink would have once paid, and pink goes on waiting.
    #[test]
    fn a_rewards_sum_that_fits_another_teams_wait_is_no_payout() {
        let mut s: Vec<Signal> = (0..10).map(|i| money(i * 1_000, &[(6_500, 12_000, "pink"), (18_000, 0, "purple")])).collect();
        s.extend((10..25).map(|i| money(i * 1_000, &[(7_000, 12_000, "pink"), (18_500, 0, "purple")])));
        assert_eq!(settle(&s, None).objectives, []);
    }

    /// Monaco 2026-12-05 18:26, Match 1, 3:18: pink and purple level, both
    /// waiting for $8,000; pink's comes in first.
    #[test]
    fn two_level_teams_waiting_and_one_is_paid() {
        let mut s: Vec<Signal> = (0..10).map(|i| money(i * 1_000, &[(4_000, 8_000, ""), (4_000, 8_000, ""), (8_500, 0, ""), (6_000, 0, "")])).collect();
        s.extend((10..25).map(|i| money(i * 1_000, &[(4_500, 8_000, "purple"), (12_000, 0, "pink"), (8_500, 0, "blue"), (6_000, 0, "orange")])));
        let o = settle(&s, None).objectives;
        assert_eq!(o.len(), 1, "{o:?}");
        assert_eq!((o[0].t_ms, o[0].who, o[0].team.as_deref()), (10_000, Who::Enemy, Some("pink")));
    }

    /// A stolen cashout just moves on: nobody was paid. Nor is a kill's
    /// reward that happens to reach the same sum as another team's wait.
    #[test]
    fn a_steal_or_a_reward_is_no_payout() {
        let mut s: Vec<Signal> = (0..10).map(|i| money(i * 1_000, &[(10_000, 8_000, "pink"), (17_500, 0, "purple")])).collect();
        s.extend((10..20).map(|i| money(i * 1_000, &[(10_000, 8_000, "pink"), (18_000, 0, "purple")])));
        s.extend((20..30).map(|i| money(i * 1_000, &[(10_000, 0, "pink"), (18_000, 8_000, "purple")])));
        assert_eq!(settle(&s, None).objectives, []);
    }

    /// The clock with overtime beside it (Skyway 2026-12-04 20:57, R1, 9:21);
    /// the events' timer below it is another clock.
    #[test]
    fn the_rounds_clock_and_the_overtime_beside_it() {
        assert_eq!(round_clock(&[line(0.472, 0.043, "0:12"), line(0.503, 0.043, "+1:00"), line(0.485, 0.078, "2:58")]), (Some(12), Some(60)));
        assert_eq!(round_clock(&[line(0.49, 0.045, "9.28")]), (Some(568), None));
        assert_eq!(round_clock(&[line(0.504, 0.045, "+0.\u{2022}43")]).1, Some(43));
        assert_eq!(round_clock(&[line(0.504, 0.045, "+043")]).1, Some(43));
        assert_eq!(round_clock(&[line(0.504, 0.045, "043")]).1, None);
        assert_eq!(round_clock(&[line(0.505, 0.049, "+"), line(0.512, 0.048, "1:00")]), (None, Some(60)));
        assert_eq!(round_clock(&[line(0.485, 0.078, "2:58"), line(0.2, 0.045, "9:28")]), (None, None));
    }

    /// A round's clock from 9:30, read every second with `extra` beside it
    /// from `from` on; at 0:00 it starts again from there.
    fn clocked(rows: impl Fn(i64) -> Vec<(i64, i64, &'static str)>, extra: Option<(i64, i32)>, to: i64) -> Vec<Signal> {
        (440..to)
            .map(|s| {
                let clock = if s <= 570 { 570 - s as i32 } else { 570 + extra.map_or(0, |e| e.1) - s as i32 };
                let Signal::Money { t, rows, .. } = money(s * 1_000, &rows(s)) else { unreachable!() };
                Signal::Money { t, rows, clock: (clock >= 0).then_some(clock), extra: extra.filter(|e| s >= e.0 && s < 570).map(|e| e.1) }
            })
            .collect()
    }

    /// After Skyway 2026-12-04 20:57, R1, 9:19: thrown in with seconds left,
    /// stolen 10 s later, out.
    #[test]
    fn a_last_second_start_that_was_lost() {
        let mut s = clocked(|s| match s {
            ..559 => vec![(39_000, 0, "orange"), (22_000, 0, "purple"), (14_000, 0, "pink"), (7_000, 0, "blue")],
            559..570 => vec![(39_000, 0, "orange"), (7_000, 18_000, "blue"), (22_000, 0, "purple"), (14_000, 0, "pink")],
            570..630 => vec![(39_000, 18_000, "orange"), (22_000, 0, "purple"), (14_000, 0, "pink"), (7_000, 0, "blue")],
            _ => vec![(57_000, 0, "orange"), (22_000, 0, "purple"), (14_000, 0, "pink"), (7_000, 0, "blue")],
        }, Some((560, 60)), 640);
        s.extend([popup(559_000, CashoutStarted, Who::You, None), popup(560_000, CashoutStarted, Who::You, None)]);
        let o = settle(&s, Some(EndKind::Out)).objectives;
        assert_eq!((o[0].kind, o[0].left_ms, o[0].overtime, o[0].added_ms), (CashoutStarted, Some(11_000), false, Some(60_000)));
        assert_eq!((o[0].then, o[0].decided), (Some(Then::Lost), None));
        assert_eq!((o[1].kind, o[1].who, o[1].left_ms, o[1].overtime), (CashoutComplete, Who::Enemy, Some(0), true));
    }

    fn late_steal(end: EndKind, own: i64, third: i64) -> Vec<Objective> {
        let mut s = clocked(|s| match s {
            ..600 => vec![(55_000, 0, "pink"), (third, 18_000, "purple"), (own, 0, "blue"), (1_000, 0, "orange")],
            600..615 => vec![(55_000, 0, "pink"), (own, 18_000, "blue"), (third, 0, "purple"), (1_000, 0, "orange")],
            _ => vec![(55_000, 0, "pink"), (own + 18_000, 0, "blue"), (third, 0, "purple"), (1_000, 0, "orange")],
        }, Some((500, 45)), 625);
        s.extend([popup(600_000, CashoutStolen, Who::Teammate, None), popup(601_000, CashoutStolen, Who::Teammate, None)]);
        settle(&s, Some(end)).objectives
    }

    /// After Bernal 2026-12-05 19:29, R1, 10:08: stolen in overtime, paid as
    /// it ran out, through as second.
    #[test]
    fn a_late_steal_that_put_the_team_through() {
        let o = late_steal(EndKind::Advance, 23_000, 26_000);
        assert_eq!(o.len(), 2, "{o:?}");
        assert_eq!((o[0].left_ms, o[0].overtime, o[0].then, o[0].paid_ms), (Some(15_000), true, Some(Then::Paid), Some(615_000)));
        assert_eq!((o[0].decided, o[1].decided), (Some(Decided::Through), Some(Decided::Through)));
    }

    /// Whose it was before decides. And a list that doesn't fit the result
    /// decides nothing.
    #[test]
    fn what_cannot_be_proven_stays_unknown() {
        assert_eq!(late_steal(EndKind::Advance, 30_000, 13_000)[1].decided, Some(Decided::Through), "purple had 13,000 and would have had 31,000");
        assert_eq!(late_steal(EndKind::Advance, 32_000, 13_000)[1].decided, Some(Decided::Nothing));
        assert_eq!(late_steal(EndKind::Out, 23_000, 26_000)[1].decided, None);
        assert_eq!(late_steal(EndKind::Generic, 23_000, 26_000)[1].decided, None);
    }

    /// Bernal 2026-12-03 20:30, R1, 9:22: the clock jumped 11 s back in the
    /// recording at 7:13, the pop-up was read once, the money seen waiting
    /// once, and no colour told whose it was.
    #[test]
    fn a_steal_two_seconds_before_the_end() {
        let row = |c: i64, w: i64, p: u8| ((c > 0).then_some(c), (w > 0).then_some(w), None, p);
        let mut s: Vec<Signal> = (300..566).map(|s| {
            let rows = match s {
                ..556 => vec![row(26_211, 18_000, 1), row(23_046, 18_000, 2), row(17_102, 0, 3), row(11_855, 0, 4)],
                556..562 => vec![row(44_211, 0, 1), row(23_046, 18_000, 2), row(17_102, 0, 3), row(12_355, 0, 4)],
                562 => vec![row(44_211, 0, 1), row(13_355, 18_000, 2), row(23_046, 0, 3), row(17_102, 0, 4)],
                _ => vec![row(44_211, 0, 1), row(31_355, 0, 2), row(23_046, 0, 3), row(17_102, 0, 4)],
            };
            let end = if s < 433 { 575 } else { 564 };
            Signal::Money { t: s * 1_000, rows, clock: (s < 564).then_some(end - s as i32), extra: None }
        }).collect();
        s.push(popup(562_000, CashoutStolen, Who::Teammate, None));
        let Settled { objectives: o, through_by: by, .. } = settle(&s, Some(EndKind::Advance));
        let steal = o.iter().find(|x| x.kind == CashoutStolen).unwrap();
        assert_eq!((steal.sure, steal.left_ms, steal.overtime), (true, Some(2_000), false));
        assert_eq!((steal.then, steal.paid_ms, steal.decided), (Some(Then::Paid), Some(563_000), Some(Decided::Through)));
        assert_eq!(by, Some(8_309));
        let others: Vec<_> = o.iter().filter(|x| x.kind == CashoutComplete && x.t_ms != 563_000).map(|x| x.who).collect();
        assert_eq!(others, [Who::Unknown], "purple's stays open");
    }

    fn list(rows: &[(i64, i64)]) -> Vec<MoneyRow> {
        rows.iter().zip(1..).map(|(&(c, w), p)| (Some(c), (w > 0).then_some(w), None, p)).collect()
    }
    fn seen(t: i64, rows: Vec<MoneyRow>) -> Signal {
        Signal::Money { t: t * 1_000, rows, clock: None, extra: None }
    }

    /// Galaxy Estates 2026-12-05 19:09, the final: the teams level, so no
    /// cash and no colour tells whose the last payout is. The round was won.
    #[test]
    fn the_payout_that_won_is_yours() {
        let s: Vec<Signal> = (600..645).map(|t| seen(t, list(if t < 640 { &[(25_000, 25_000), (25_000, 0)] } else { &[(50_000, 0), (25_000, 0)] }))).collect();
        let last = |end| settle(&s, Some(end)).objectives.pop().unwrap();
        assert_eq!((last(EndKind::Victory).who, last(EndKind::Victory).cash), (Who::Team, Some(25_000)));
        assert_eq!(last(EndKind::Out).who, Who::Unknown);
    }

    /// Monaco 2026-12-04 17:16, 6:34: the pop-up, and the list read again 12 s
    /// later, are one payout. And two teams level at $0 before it: a row read
    /// alone there is not known to be yours, so nothing was lost.
    #[test]
    fn one_payout_and_no_loss_while_level() {
        let own = |mut r: Vec<MoneyRow>, i: usize| {
            r[i].2 = Some(OWN_SLOT.into());
            r
        };
        let mut s: Vec<Signal> = Vec::new();
        s.extend((340..364).map(|t| seen(t, own(list(&[(10_000, 10_000), (0, 0), (0, 0)]), 1))));
        s.extend((364..386).map(|t| seen(t, own(list(&[(10_000, 0), (0, 10_000), (0, 0)]), 1))));
        s.extend((386..394).map(|t| seen(t, vec![(Some(0), None, None, 3)])));
        s.extend((406..420).map(|t| seen(t, own(list(&[(10_000, 0), (10_000, 0), (0, 0)]), 1))));
        s.extend([popup(364_000, CashoutStolen, Who::You, None), popup(365_000, CashoutStolen, Who::You, None)]);
        s.extend([popup(394_000, CashoutComplete, Who::Team, Some(10_000)), popup(395_000, CashoutComplete, Who::Team, Some(10_000))]);
        let o = settle(&s, Some(EndKind::Victory)).objectives;
        assert_eq!(o.iter().map(|x| (x.t_ms, x.kind, x.then)).collect::<Vec<_>>(), [(364_000, CashoutStolen, Some(Then::Paid)), (394_000, CashoutComplete, None)]);
    }

    /// Bernal 2026-12-05 19:29, R1, 10:08: stolen from purple, your team wiped
    /// just before it paid, and the new cash on the list for one picture. With
    /// the money back at purple your team had been third.
    #[test]
    fn a_steal_paid_as_the_list_went() {
        let mut s: Vec<Signal> = Vec::new();
        let blue = |mut r: Vec<MoneyRow>, i: usize| {
            r[i].2 = Some(OWN_SLOT.into());
            r
        };
        s.extend((580..609).map(|t| seen(t, list(&[(55_000, 0), (12_526, 18_000), (26_612, 0), (1_336, 0)]))));
        s.extend((609..622).map(|t| seen(t, blue(list(&[(55_000, 0), (28_112, 18_000), (13_026, 0), (1_336, 0)]), 1))));
        s.extend((622..624).map(|t| seen(t, blue(list(&[(55_000, 0), (23_895, 18_000), (14_026, 0), (1_836, 0)]), 1))));
        s.push(seen(624, list(&[(55_000, 0), (41_895, 0), (14_026, 0), (1_836, 0)])));
        s.extend([popup(608_500, CashoutStolen, Who::Teammate, None), popup(609_500, CashoutStolen, Who::Teammate, None)]);
        let Settled { objectives: o, through_by: by, .. } = settle(&s, Some(EndKind::Advance));
        assert_eq!(o.iter().map(|x| (x.kind, x.sure, x.decided)).collect::<Vec<_>>(), [(CashoutStolen, true, Some(Decided::Through)), (CashoutComplete, true, Some(Decided::Through))]);
        assert_eq!(by, Some(27_869));
        // The steal's pop-up read once: the money that came says it was so.
        let once = s.iter().filter(|x| !matches!(x, Signal::Objective { t: 609_500, .. }));
        assert!(settle(once, Some(EndKind::Advance)).objectives[0].sure);
        // Orange waits for as much, before and after: pink had held yours.
        let rows = [[(31_000, 18_000), (21_000, 18_000), (36_000, 0)], [(37_500, 18_000), (32_000, 18_000), (21_000, 0)]].map(|r| list(&r));
        let money: Vec<(i64, &MoneyRow)> = (577..596).filter(|t| !(580..586).contains(t)).flat_map(|t| rows[(t >= 586) as usize].iter().map(move |r| (t * 1_000, r))).collect();
        assert_eq!(holder(&money, 586_000, 18_000), Some(21_000));
        assert_eq!(holder(&money, 586_000, 12_000), None);
    }

    #[test]
    fn by_how_much_a_team_went_through() {
        // Skyway 2026-12-05 17:29, R1, and Skyway 2026-12-04 20:57, R1.
        assert_eq!(through_by(&[36_500, 33_500, 32_500, 29_500], 33_500, Some(EndKind::Advance)), Some(1_000));
        assert_eq!(through_by(&[58_000, 18_765, 12_121, 8_047], 8_047, Some(EndKind::Out)), Some(-10_718));
        // The list doesn't fit the result; a final has two teams.
        assert_eq!(through_by(&[58_000, 18_765, 12_121, 8_047], 8_047, Some(EndKind::Advance)), None);
        assert_eq!(through_by(&[50_000, 25_000], 50_000, Some(EndKind::Victory)), None);
    }

    #[test]
    fn what_a_payout_decided() {
        let d = |ends: &[i64], own, cash, end, ended| decided(ends, own, cash, None, Some(end), ended);
        use Decided::*;
        // Las Vegas 2026-12-05 13:50, R1.
        assert_eq!(d(&[49_000, 39_500, 38_000, 6_750], 49_000, 36_000, EndKind::Advance, false), Some(Through));
        // Skyway 2026-12-06 17:48, R1: with it 37,000 beats 19,500 whoever
        // but the third had got it.
        assert_eq!(d(&[55_000, 49_500, 19_500, 1_000], 55_000, 18_000, EndKind::Advance, false), None);
        assert_eq!(d(&[90_000, 49_500, 19_500, 1_000], 90_000, 8_000, EndKind::Advance, false), Some(Nothing));
        // Galaxy Estates 2026-12-05 19:09, the final: $50,000 ends it.
        assert_eq!(d(&[50_000, 25_000], 50_000, 25_000, EndKind::Victory, true), Some(Won));
        assert_eq!(d(&[43_000, 40_000, 20_000, 12_000], 20_000, 10_000, EndKind::Out, false), Some(Place));
        assert_eq!(d(&[43_000, 20_000, 20_000, 12_000], 20_000, 10_000, EndKind::Out, false), None, "level");
        // Monaco 2026-12-04 18:54, R1, 9:46: pink had held it, with 21,000.
        let ends = [56_000, 50_500, 21_000, 12_500];
        assert_eq!(grown(ends[1..].iter().copied(), 21_000, HOLDER_ELIMS), Some(21_000));
        assert_eq!(decided(&ends, 56_000, 18_000, Some(21_000), Some(EndKind::Advance), false), Some(Through));
        assert_eq!(decided(&ends, 56_000, 18_000, Some(12_500), Some(EndKind::Advance), false), Some(Place));
        assert_eq!(decided(&ends, 56_000, 18_000, None, Some(EndKind::Advance), false), None);
        assert_eq!(grown([12_500, 13_000].into_iter(), 12_500, HOLDER_ELIMS), None, "either");
    }

    /// Bernal 2026-12-05 19:29, R1, 7:03 to 7:29: tries at stealing, all held
    /// off; then one that isn't.
    #[test]
    fn tries_held_off_and_one_that_was_not() {
        let mut bar = vec![(400_000, 422_900, false)];
        for s in [423, 424, 426, 427, 428, 436, 437, 438] {
            bar.extend([(s * 1_000, s * 1_000 + 300, true), (s * 1_000 + 500, s * 1_000 + 900, false)]);
        }
        bar.push((439_000, 460_000, false));
        bar.extend((460..467).flat_map(|s| [(s * 1_000, s * 1_000 + 300, true), (s * 1_000 + 500, s * 1_000 + 900, false)]));
        let list: Vec<i64> = (400..480).map(|s| s * 1_000).collect();
        let (held, stolen) = tries(&bar[..bar.len() - 1], &list, &[], |_, _| true);
        assert_eq!(held.iter().map(|o| (o.t_ms, o.red_ms)).collect::<Vec<_>>(), [(438_300, Some(2_300))]);
        assert_eq!(stolen, [466_300]);
        // Red, then yellow: only a try if yours ran by then.
        let ran = |t: i64| tries(&[(400_000, 405_000, true), (406_600, 415_000, false)], &list, &[], move |a, b| (a..=b).contains(&t)).0.len();
        assert_eq!((ran(380_000), ran(406_600)), (1, 0));
    }

    /// The bar is told by its colours beside the blue of your cash's, and
    /// another team's or the scenery's are not yours.
    #[test]
    fn your_bar_yellow_or_red() {
        let (blue, yellow, red, pink, dark) = ((20.0, 160.0, 190.0), (230.0, 180.0, 45.0), (200.0, 35.0, 60.0), (233.0, 30.0, 160.0), (30.0, 25.0, 25.0));
        let seen = |own: (f32, f32, f32), next: (f32, f32, f32)| own_bar(&Default::default(), 1920, 1080, |x, y| Some(if !(126..136).contains(&y) { dark } else if (134..190).contains(&x) { own } else if (190..222).contains(&x) { next } else { dark }));
        assert_eq!(seen(blue, yellow), Some(false));
        assert_eq!(seen(blue, red), Some(true));
        assert_eq!(seen(blue, dark), None);
        assert_eq!(seen(pink, red), None);
        assert_eq!(seen(dark, yellow), None);
        // A smaller HUD on a wide screen: half the size, in the same corner.
        let small = crate::layout::HudLayout { hud_scale: 0.5, ..Default::default() };
        let wide = |l| own_bar(&l, 2580, 1080, |x, y| Some(if !(63..68).contains(&y) { dark } else if (67..95).contains(&x) { blue } else if (95..111).contains(&x) { yellow } else { dark }));
        assert_eq!((wide(small), wide(Default::default())), (Some(false), None));
        // The shine along it, and beside it (Bernal 2026-12-05 19:29, 10:12).
        let (shine, lit_red, lit_yellow) = ((150.0, 215.0, 238.0), (222.0, 88.0, 118.0), (238.0, 200.0, 95.0));
        assert_eq!(seen(shine, lit_red), Some(true));
        assert_eq!(seen(shine, lit_yellow), Some(false));
        assert_eq!(seen((236.0, 243.0, 240.0), lit_yellow), None, "white alone is nobody's");
    }

    /// The list is gone 3 s after the last payout.
    #[test]
    fn the_standings_of_a_list_soon_gone() {
        let ends = |pictures: &[(i64, &[(i64, i64, &str)])], landed: &[(i64, i64, i64)]| {
            let sigs: Vec<Signal> = pictures.iter().map(|(t, r)| money(t * 1_000, r)).collect();
            let rows: Vec<(i64, &MoneyRow)> = sigs.iter().flat_map(|s| if let Signal::Money { t, rows, .. } = s { rows.iter().map(|r| (*t, r)).collect() } else { vec![] }).collect();
            standings(&rows, landed)
        };
        // Bernal 2026-12-05 19:29, R1: one picture, each cash seen before or just paid.
        let before: &[(i64, i64, &str)] = &[(55_000, 0, ""), (23_895, 18_000, ""), (14_026, 0, ""), (1_836, 0, "")];
        let after: &[(i64, i64, &str)] = &[(55_000, 0, ""), (41_895, 0, ""), (14_026, 0, ""), (1_836, 0, "")];
        assert_eq!(ends(&[(622, before), (623, before), (624, after)], &[(624_000, 18_000, 41_895)]), Some(vec![55_000, 41_895, 14_026, 1_836]));
        // Las Vegas 2026-12-05 13:50, R1: the last team wiped at the end, and
        // its cash misread later on.
        let before: &[(i64, i64, &str)] = &[(13_000, 36_000, ""), (39_500, 0, ""), (38_000, 0, ""), (13_500, 0, "")];
        let after: &[(i64, i64, &str)] = &[(49_000, 0, ""), (39_500, 0, ""), (38_000, 0, ""), (6_750, 0, "")];
        let faded: &[(i64, i64, &str)] = &[(0, 0, ""), (0, 0, ""), (0, 0, ""), (6_160, 0, "")];
        let paid = [(677_000, 36_000, 49_000)];
        assert_eq!(ends(&[(676, before), (677, after), (681, faded)], &paid), Some(vec![49_000, 39_500, 38_000, 6_750]));
        // An elim on top, read once: which it was isn't known.
        let more: &[(i64, i64, &str)] = &[(49_000, 0, ""), (39_500, 0, ""), (38_500, 0, ""), (6_750, 0, "")];
        assert_eq!(ends(&[(676, before), (677, after), (678, more)], &paid), None);
        assert_eq!(ends(&[(676, before), (677, after), (678, more), (679, more)], &paid), Some(vec![49_000, 39_500, 38_500, 6_750]));
    }

    /// A report from before these were read, and one from a build without
    /// the newer fields.
    /// Ranked 2026-12-05 19:09: the recording began at 2:47. One read of
    /// "12:47" and the menu's clock before the round change nothing.
    #[test]
    fn the_opening_clock_says_a_round_was_already_under_way() {
        let read = |t: i64, clock: i32| Signal::Money { t, rows: vec![], clock: Some(clock), extra: None };
        let mut sigs: Vec<Signal> = (5..60).map(|s| read(100_000 + s * 1_000, 172 - s as i32)).collect();
        sigs.extend([read(90_000, 14), read(130_000, 767)]);
        assert_eq!(opening_clock(&sigs, 100_000), Some(172));
        // A round whose clock stands at 9:30 for its first 40 s.
        let sigs: Vec<Signal> = (0..100).map(|s| read(s * 1_000, 570 - (s as i32 - 40).max(0))).collect();
        assert!(opening_clock(&sigs, 0).is_some_and(|c| c >= 570));
        assert_eq!(opening_clock(&sigs[..4], 0), None);
    }

    /// Team Deathmatch 2026-12-04 18:31: every round's clock starts at 5:00.
    #[test]
    fn a_deathmatch_joined_in_its_second_round_has_no_opening_clock() {
        let line = |words: &[(&str, f32)]| crate::types::OcrLine::from_words(words.iter().map(|&(t, x)| serde_json::from_value(serde_json::json!({ "text": t, "x": x, "y": 0.09, "w": 0.03, "h": 0.02 })).unwrap()).collect());
        assert_eq!(round_no(&[line(&[("ROUND", 0.48), ("1", 0.52)])]), Some(1));
        assert_eq!(round_no(&[line(&[("ROUND2", 0.45), ("MATCH", 0.49), ("POINT", 0.52)])]), Some(2));
        assert_eq!(round_no(&[line(&[("ROUND", 0.92), ("2/3", 0.95)])]), None);
        let joined = |n: u8| opening_clock(&(0..60).flat_map(|s| [Signal::Money { t: s * 1_000, rows: vec![], clock: Some(300 - s as i32), extra: None }, Signal::RoundNo { t: s * 1_000, n }]).collect::<Vec<_>>(), 0);
        assert_eq!((joined(1), joined(2)), (Some(300), None));
    }

    #[test]
    fn older_reports_open() {
        let o: Objective = serde_json::from_str(r#"{"t_ms":5,"kind":"cashout_started","who":"you","team":"blue","sure":true}"#).unwrap();
        assert_eq!((o.left_ms, o.overtime, o.then, o.decided, o.red_ms), (None, false, None, None, None));
        assert!(!serde_json::to_string(&o).unwrap().contains("overtime"));
    }
}
