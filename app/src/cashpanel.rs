//! The cash panel top left, over a whole round: every team's cash as it went
//! up and down, and every cashout from its start to who was paid.
//!
//! The full pictures of the after-game read show it once a second already, so
//! this costs no reading. One picture's number may be misread; the rules say
//! which can't be. Cash goes up by $500 an elim, $1,000 a vault or a steal,
//! $2,000 / $3,000 / $4,000 at once for a start, and the cashout itself, and
//! down only by a wipe in ranked (15%, half at a round's very end). So of a
//! team's reads the longest row that can follow each other is kept, and what
//! doesn't fit in was never on screen (checked on 23 games, 2026-12-23).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::objectives::{MoneyRow, wiped_to};

/// From here on a team had this much, and this cashout running.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CashAt {
    pub t_ms: i64,
    pub cash: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct TeamCash {
    /// The team's colour slot (`crate::lobby`).
    pub team: String,
    /// Its cash each time it changed ...
    pub at: Vec<CashAt>,
    /// ... and when it was last read.
    #[serde(default)]
    pub seen_ms: i64,
    /// Each time it was wiped, by the seconds counted down in its logo's place.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub down: Vec<Down>,
}

/// A wiped team: when that was seen first, and when it was back.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Down {
    pub t_ms: i64,
    pub back_ms: i64,
}

/// A team that had a cashout running, first and last seen so.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Holder {
    pub team: String,
    pub t_ms: i64,
    pub to_ms: i64,
}

/// One cashout: whoever started it first, then each team that stole it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Cashout {
    pub cash: i64,
    pub holders: Vec<Holder>,
    /// When the last holder was paid; None: not seen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paid_ms: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CashPanel {
    pub teams: Vec<TeamCash>,
    pub cashouts: Vec<Cashout>,
}

impl CashPanel {
    pub fn is_empty(&self) -> bool {
        self.teams.is_empty()
    }

    /// When a team's cash was last read, and what it was.
    pub fn last(&self, team: &str) -> Option<(i64, i64)> {
        self.teams.iter().find(|t| t.team == team).and_then(|t| Some((t.seen_ms, t.at.last()?.cash)))
    }

    /// Whether a team can have had `cash` at `t`, by its last read before.
    pub fn leads_to(&self, team: &str, t: i64, cash: i64) -> bool {
        let Some((seen, last)) = self.last(team) else { return true };
        let ran = |c: &&Cashout| c.holders.last().is_some_and(|h| h.to_ms >= seen - RAN_MS) && c.holders[0].t_ms <= t;
        let running: Vec<(i64, i64)> = self.cashouts.iter().filter(ran).map(|c| (seen, c.cash)).collect();
        let read = |t: i64, cash: i64| Read { t, cash, running: None };
        t <= seen || step(&read(seen, last), &read(t, cash), &running).is_some()
    }

    /// The rest of the same round, from a report that goes on after this one.
    pub fn extend(&mut self, rest: CashPanel) {
        for t in rest.teams {
            match self.teams.iter_mut().find(|x| x.team == t.team) {
                Some(x) => {
                    x.at.extend(t.at);
                    x.seen_ms = x.seen_ms.max(t.seen_ms);
                    x.down.extend(t.down);
                }
                None => self.teams.push(t),
            }
        }
        self.cashouts.extend(rest.cashouts);
    }
}

/// A payout: the team's cash before and after.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Paid {
    pub t: i64,
    pub team: String,
    pub cash: i64,
    pub from: i64,
    pub to: i64,
    /// The new cash was read more than once.
    pub twice: bool,
}

/// A round's panel, with what the report's own lists are made from.
pub(crate) struct Round {
    pub panel: CashPanel,
    pub paid: Vec<Paid>,
    /// Every read kept, by team: (when, cash, cashout running).
    pub reads: BTreeMap<String, Vec<(i64, i64, Option<i64>)>>,
}

const ELIM: i64 = 500;
/// What stealing a cashout pays at once.
const STEAL: i64 = 1_000;
/// A waiting amount shows for minutes: one hardly ever read is a misread.
const AMOUNT_READS: u32 = 5;
/// How long before a team's new cash the cashout may have been seen last, by
/// whoever had it then.
const RAN_MS: i64 = 6_000;
/// How many of a team's reads back the one before is looked for.
const BACK: usize = 90;
/// The cashout a start's money is for may be read this much later than it.
const START_READ_MS: i64 = 2_000;
/// A cashout unseen for this many reads of its team isn't running there.
const GONE_READS: usize = 3;
/// How long the same team's may go unseen and be the same one still, and how
/// many of its reads may lack it then: the yellow over a bright picture.
const UNSEEN_MS: i64 = 60_000;
const UNSEEN_READS: usize = 10;
/// A payout's new cash, read wrong or without its colour at first, is this
/// much earlier at most than it is known.
const FIRST_MS: i64 = 3_000;
/// A steal: the last holder's last read and the new one's first are no
/// further apart, either way.
const HANDED_MS: std::ops::RangeInclusive<i64> = -2_500..=25_000;
/// Between a holder's last read and a payout to another team that stole it
/// at the last moment.
const LATE_MS: i64 = 20_000;

/// Reads of one countdown end within this of each other.
const SAME_BACK_MS: i64 = 1_600;

/// A cashout's amount read differently for this many reads at most, within this
/// long, and then as before was misread: none runs, or is stolen, that fast.
/// Of the two it is the one read less often around then.
const FLICKER_READS: usize = 3;
const FLICKER_MS: i64 = 10_000;

/// The amounts misread for a moment, by when and whose, and what they were:
/// "+ $58,000" between "+ $18,000" and "+ $18,000" (Kyoto 2026-12-23 21:32, R2;
/// read often enough in that round to pass for a cashout of its own).
fn flickers<'a>(money: &[(i64, &'a MoneyRow)]) -> BTreeMap<(i64, &'a str), i64> {
    let mut by: BTreeMap<&str, Vec<(i64, i64)>> = BTreeMap::new();
    for (t, r) in money {
        if let (Some(a), Some(team)) = (r.1, r.2.as_deref()) {
            by.entry(team).or_default().push((*t, a));
        }
    }
    let mut out = BTreeMap::new();
    for (team, reads) in by {
        let runs: Vec<&[(i64, i64)]> = reads.chunk_by(|x, y| x.1 == y.1).collect();
        for w in runs.windows(3) {
            let (was, is, then) = (w[0][w[0].len() - 1], w[1], w[2][0]);
            let near = |a: i64| reads.iter().filter(|x| x.1 == a && x.0 >= was.0 - FLICKER_MS && x.0 <= then.0 + FLICKER_MS).count();
            if near(is[0].1) < near(was.1) && was.1 == then.1 && is.len() <= FLICKER_READS && then.0 - was.0 <= FLICKER_MS && each(was.1).0 != each(is[0].1).0 {
                out.extend(is.iter().map(|x| ((x.0, team), was.1)));
            }
        }
    }
    out
}

/// What starting a cashout pays at once: a quarter of the rest.
fn start_bonus(cash: i64) -> Option<i64> {
    matches!(cash, 8_000 | 12_000 | 18_000).then_some(match cash {
        8_000 => 2_000,
        12_000 => 3_000,
        _ => 4_000,
    })
}

/// A team with two of as much running shows them as one ("+ $36,000", Las
/// Vegas 2026-12-05 13:50, 11:02): one's cash, and how many.
fn each(running: i64) -> (i64, usize) {
    match running {
        16_000 | 24_000 | 36_000 => (running / 2, 2),
        _ => (running, 1),
    }
}

#[derive(Clone, Copy)]
struct Read {
    t: i64,
    cash: i64,
    running: Option<i64>,
}

/// How a team can get from one read to the next: what that costs against
/// leaving a read out, and the cashout paid in between. None: it can't.
fn step(a: &Read, b: &Read, running: &[(i64, i64)]) -> Option<(f32, Option<i64>)> {
    let up = b.cash - a.cash;
    if up == 0 {
        return Some((0.0, None));
    }
    let secs = (b.t - a.t) / 1_000;
    let few = (2 + secs / 3).min(6);
    let mut near: Vec<i64> = running[running.partition_point(|x| x.0 < a.t - RAN_MS)..running.partition_point(|x| x.0 <= b.t)].iter().map(|x| x.1).collect();
    near.sort_unstable();
    near.dedup();
    if up > 0 && up % ELIM == 0 {
        if up <= 2 * ELIM {
            return Some((0.9, None));
        }
        let elims = |rest: i64| (0..=few * ELIM).contains(&rest);
        if let Some(&w) = near.iter().find(|&&w| elims(up - w)) {
            return Some((0.5, Some(w)));
        }
        let soon = &running[running.partition_point(|x| x.0 < b.t)..running.partition_point(|x| x.0 <= b.t + START_READ_MS)];
        if b.running.into_iter().chain(soon.iter().map(|x| x.1)).filter_map(|w| start_bonus(each(w).0)).any(|s| elims(up - s)) {
            return Some((0.5, None));
        }
        if let Some(&w) = near.iter().find(|&&w| [2_000, 3_000, 4_000].iter().any(|s| elims(up - w - s))) {
            return Some((0.8, Some(w)));
        }
        return (up <= (4 + secs).min(8) * ELIM).then_some((1.6, None));
    }
    // Wiped, with elims before it and after.
    let mut best: Option<(f32, Option<i64>)> = None;
    for paid in std::iter::once(None).chain(near.into_iter().map(Some)) {
        for before in 0..=few + if paid.is_some() { 2 } else { 0 } {
            let left = wiped_to(a.cash + paid.unwrap_or(0) + before * ELIM);
            let after = b.cash - left;
            let elims = (after + 1).div_euclid(ELIM);
            if (0..=few).contains(&elims) && (after - elims * ELIM).abs() <= 1 {
                let cost = if paid.is_some() { 1.1 } else { 0.9 } + 0.15 * (before + elims) as f32;
                if best.is_none_or(|x| cost < x.0) {
                    best = Some((cost, paid));
                }
            }
        }
    }
    best.or(((b.cash - a.cash / 2).abs() <= 1).then_some((1.2, None)))
}

/// The reads of a team that can follow each other, the most of them there
/// are, each with the cashout paid since the one before.
fn follow(reads: &[Read], running: &[(i64, i64)]) -> Vec<(Read, Option<i64>)> {
    let mut best: Vec<(f32, Option<(usize, Option<i64>)>)> = Vec::with_capacity(reads.len());
    for (i, r) in reads.iter().enumerate() {
        let mut b = (if i == 0 || r.cash == 0 { 1.0 } else { 0.5 }, None);
        for j in (i.saturating_sub(BACK)..i).rev() {
            let Some((cost, paid)) = step(&reads[j], r, running) else { continue };
            let v = best[j].0 + 1.0 - cost;
            if v > b.0 {
                b = (v, Some((j, paid)));
            }
            if cost == 0.0 {
                break;
            }
        }
        best.push(b);
    }
    let mut out = Vec::new();
    let mut at = (0..reads.len()).max_by(|&a, &b| best[a].0.total_cmp(&best[b].0));
    while let Some(i) = at {
        out.push((reads[i], best[i].1.and_then(|x| x.1)));
        at = best[i].1.map(|x| x.0);
    }
    out.reverse();
    // Elim money in the very last read alone: nothing says it was read right,
    // and the list stays up after the round ("$26,654" for $25,654 while the
    // picture broke up: Skyway 2026-12-24 22:22, R1).
    if let [.., (a, _), (b, None)] = out[..] {
        if b.running.is_none() && (1..=2 * ELIM).contains(&(b.cash - a.cash)) && (b.cash - a.cash) % ELIM == 0 {
            out.pop();
        }
    }
    out
}

/// A team's stretch with one cashout running.
struct Span {
    team: String,
    cash: i64,
    from: i64,
    to: i64,
    reads: u32,
    /// Its team's reads without any right before it.
    without: usize,
    /// What its team got since it was last read with one.
    got: i64,
    /// When its team was first read without it again.
    gone: Option<i64>,
    /// Its cash went up by a start's bonus with it.
    started: bool,
    paid: Option<i64>,
}

/// The panel of a round, from the money list's rows in time order. None when
/// the rows' teams aren't known (read before their logos were).
/// `downs`: (when, team, seconds until it is back).
pub(crate) fn read(money: &[(i64, &MoneyRow)], downs: &[(i64, &str, u8)]) -> Option<Round> {
    let rows = money.iter().filter(|(_, r)| r.0.is_some()).count();
    if rows == 0 || money.iter().filter(|(_, r)| r.0.is_some() && r.2.is_some()).count() * 3 < rows * 2 {
        return None;
    }
    let right = flickers(money);
    let said = |t: i64, r: &MoneyRow| r.1.map(|a| r.2.as_deref().and_then(|team| right.get(&(t, team)).copied()).unwrap_or(a));
    let mut amounts: BTreeMap<i64, u32> = BTreeMap::new();
    for a in money.iter().filter_map(|(t, r)| said(*t, r)) {
        *amounts.entry(a).or_default() += 1;
    }
    amounts.retain(|_, n| *n >= AMOUNT_READS);
    let real = |t: i64, r: &MoneyRow| said(t, r).filter(|a| amounts.contains_key(a));
    let running: Vec<(i64, i64)> = money.iter().filter_map(|(t, r)| real(*t, r).map(|a| (*t, a))).collect();
    let mut by: BTreeMap<&str, Vec<Read>> = BTreeMap::new();
    // Only the cashout read of a row, or its cash too but wrong.
    let mut only: Vec<(i64, &str, i64)> = Vec::new();
    for picture in money.chunk_by(|x, y| x.0 == y.0) {
        for (t, r) in picture {
            // Two rows of one team: one's colour is wrong.
            let Some(team) = r.2.as_deref().filter(|_| picture.iter().filter(|(_, x)| x.2 == r.2).count() == 1) else { continue };
            only.extend(real(*t, r).map(|a| (*t, team, a)));
            if let Some(cash) = r.0 {
                by.entry(team).or_default().push(Read { t: *t, cash, running: real(*t, r) });
            }
        }
    }
    // A team is there all round; a colour seen now and then is misread.
    let most = by.values().map(Vec::len).max()?;
    by.retain(|_, r| r.len() * 5 >= most);

    let mut spans: Vec<Span> = Vec::new();
    let mut paid: Vec<Paid> = Vec::new();
    // Paid to a team that wasn't seen waiting: (cash, when, team).
    let mut unseen: Vec<(i64, i64, &str)> = Vec::new();
    let mut reads = BTreeMap::new();
    for (team, all) in by {
        let sound = follow(&all, &running);
        reads.insert(team.to_string(), sound.iter().map(|(r, _)| (r.t, r.cash, r.running)).collect::<Vec<_>>());
        let mut kept = sound.clone();
        for &(t, _, a) in only.iter().filter(|x| x.1 == team) {
            let i = sound.partition_point(|x| x.0.t < t);
            let Some(cash) = i.checked_sub(1).map(|i| sound[i].0.cash).filter(|_| sound.get(i).is_none_or(|x| x.0.t != t)) else { continue };
            // The list pushed aside has its cash where the cashout stands.
            if !(0..=2 * ELIM).contains(&(a - cash)) {
                kept.push((Read { t, cash, running: Some(a) }, None));
            }
        }
        kept.sort_by_key(|x| x.0.t);
        let mut open: Vec<(Span, usize)> = Vec::new();
        for (i, (r, got)) in kept.iter().enumerate() {
            let before = i.checked_sub(1).map(|i| kept[i].0.cash);
            if let Some(cash) = *got {
                let (one, n) = each(cash);
                let old = if i > 0 { kept[i - 1].0 } else { *r };
                let first = |(t, x): &&(i64, &MoneyRow)| *t > old.t && *t >= r.t - FIRST_MS && x.1.is_none() && (x.0 == Some(r.cash) && x.2.is_none() || x.2.as_deref() == Some(team) && x.0.is_some_and(|c| c >= old.cash + cash));
                let t = money[..money.partition_point(|x| x.0 < r.t)].iter().rev().take(20).filter(first).map(|x| x.0).min().unwrap_or(r.t);
                let had = open.extract_if(.., |(s, _)| s.cash == one).map(|(s, _)| spans.push(Span { paid: Some(t), ..s })).count();
                let twice = kept[i + 1..].iter().take(3).any(|x| x.0.cash >= r.cash || (wiped_to(r.cash) - x.0.cash).abs() <= 1);
                paid.push(Paid { t, team: team.into(), cash, from: old.cash, to: r.cash, twice });
                unseen.extend((had..n).map(|_| (one, t, team)));
            }
            let (cash, mut n) = r.running.map_or((0, 0), each);
            let started = start_bonus(cash).is_some_and(|b| before.is_some_and(|c| r.cash - c >= b));
            for (s, gone) in &mut open {
                if s.cash == cash && n > 0 {
                    s.started |= started && s.reads < GONE_READS as u32;
                    (s.to, s.gone, s.reads, *gone, n) = (r.t, None, s.reads + 1, 0, n - 1);
                } else {
                    s.gone = s.gone.or(Some(r.t));
                    *gone += if r.running.is_some() { GONE_READS } else { 1 };
                }
            }
            spans.extend(open.extract_if(.., |x| x.1 >= GONE_READS).map(|x| x.0));
            let without = kept[..i].iter().rev().take_while(|x| x.0.running.is_none()).count();
            let got = r.cash - kept[i.saturating_sub(without + 1)].0.cash;
            open.extend((0..n).map(|_| (Span { team: team.into(), cash, from: r.t, to: r.t, reads: 1, without, got, gone: None, started, paid: None }, 0)));
        }
        spans.extend(open.into_iter().map(|x| x.0));
    }
    spans.retain(|s| s.reads >= 2 || s.paid.is_some());
    spans.sort_by_key(|s| s.from);
    let cashouts = hand_over(spans, &unseen);
    let teams = reads.iter().map(|(team, r)| TeamCash { team: team.clone(), at: changes(team, r, &cashouts), seen_ms: r.last().map_or(0, |x| x.0), down: countdowns(team, downs) }).collect();
    paid.sort_by_key(|x| x.t);
    Some(Round { panel: CashPanel { teams, cashouts }, paid, reads })
}

/// Every cashout from the teams' stretches with one: a stretch that begins as
/// another team's with as much ends, unpaid, took it over.
fn hand_over(spans: Vec<Span>, unseen: &[(i64, i64, &str)]) -> Vec<Cashout> {
    let mut out: Vec<Cashout> = Vec::new();
    // When each cashout's last holder was first read without it.
    let mut gone: Vec<Option<i64>> = Vec::new();
    // Those that may be one its team had before: no steal's money came with it.
    let back: Vec<(String, i64, i64)> = spans.iter().filter(|s| s.without <= UNSEEN_READS && s.got < STEAL).map(|s| (s.team.clone(), s.cash, s.from)).collect();
    for s in spans {
        let last = |c: &Cashout| c.holders.last().map(|h| (h.team == s.team, h.t_ms, h.to_ms)).unwrap_or_default();
        let open = |c: &Cashout| c.cash == s.cash && c.paid_ms.is_none();
        let again = (0..out.len()).filter(|&i| open(&out[i]) && s.without <= UNSEEN_READS && matches!(last(&out[i]), (true, _, to) if (0..=UNSEEN_MS).contains(&(s.from - to)))).max_by_key(|&i| last(&out[i]).2);
        if let Some(i) = again {
            let c = &mut out[i];
            gone[i] = s.gone;
            c.paid_ms = s.paid;
            c.holders.last_mut().unwrap().to_ms = s.to;
            continue;
        }
        let apart = |c: &Cashout| s.from - last(c).2;
        // Read with it again from then on: it kept it.
        let kept = |c: &Cashout| c.holders.last().is_some_and(|h| back.iter().any(|(team, cash, from)| *team == h.team && *cash == c.cash && *from >= s.from && *from - h.to_ms <= UNSEEN_MS));
        // The start's bonus says it is a new one. Of several it is that of a
        // team that doesn't have it any more, best one seen without it (Monaco
        // 2026-12-04 18:54, R1, 9:39 to 9:46: two stolen within 7 s; 2026-12-23
        // 23:18, R2, 3:49: blue's, as pink's was only unread for a while).
        let stolen = (0..out.len())
            .filter(|&i| open(&out[i]) && !last(&out[i]).0 && last(&out[i]).1 < s.from && HANDED_MS.contains(&apart(&out[i])) && !s.started)
            .min_by_key(|&i| (apart(&out[i]) < 0, kept(&out[i]), gone[i].is_none_or(|t| t > s.from), apart(&out[i]).abs()));
        let h = Holder { team: s.team.clone(), t_ms: s.from, to_ms: s.to };
        match stolen {
            Some(i) => {
                out[i].holders.push(h);
                out[i].paid_ms = s.paid;
                gone[i] = s.gone;
            }
            None => {
                out.push(Cashout { cash: s.cash, holders: vec![h], paid_ms: s.paid });
                gone.push(s.gone);
            }
        }
    }
    // Paid without ever being seen waiting: stolen at the last moment.
    for &(cash, t, team) in unseen {
        let to = |c: &Cashout| c.holders.last().map_or(0, |h| h.to_ms);
        let h = Holder { team: team.into(), t_ms: t, to_ms: t };
        let of = out.iter_mut().filter(|c| c.cash == cash && c.paid_ms.is_none() && (-1_000..=LATE_MS).contains(&(t - to(c)))).max_by_key(|c| to(c));
        match of {
            Some(c) => {
                if c.holders.last().is_none_or(|h| h.team != team) {
                    c.holders.push(h);
                }
                c.paid_ms = Some(t);
            }
            None => out.push(Cashout { cash, holders: vec![h], paid_ms: Some(t) }),
        }
    }
    out.sort_by_key(|c| c.holders[0].t_ms);
    out
}

/// A team's wipes: two different reads at least that count down to the same
/// moment.
fn countdowns(team: &str, downs: &[(i64, &str, u8)]) -> Vec<Down> {
    let mut all: Vec<(Down, Vec<u8>)> = Vec::new();
    for &(t, _, secs) in downs.iter().filter(|x| x.1 == team) {
        let back_ms = t + secs as i64 * 1_000;
        match all.iter_mut().find(|d| (d.0.back_ms - back_ms).abs() <= SAME_BACK_MS) {
            Some(d) => d.1.push(secs),
            None => all.push((Down { t_ms: t, back_ms }, vec![secs])),
        }
    }
    all.retain(|(_, secs)| secs.iter().any(|s| *s != secs[0]));
    // One at a time: of two at once, that with fewer reads is misread.
    all.sort_by_key(|x| std::cmp::Reverse(x.1.len()));
    let mut out: Vec<Down> = Vec::new();
    for (d, _) in all {
        if out.iter().all(|o| d.back_ms <= o.t_ms || d.t_ms >= o.back_ms) {
            out.push(d);
        }
    }
    out.sort_by_key(|d| d.t_ms);
    out
}

/// A team's reads without those that say the same again. While it holds a
/// cashout one is running, read or not.
fn changes(team: &str, reads: &[(i64, i64, Option<i64>)], cashouts: &[Cashout]) -> Vec<CashAt> {
    let running = |t: i64| Some(cashouts.iter().filter(|c| c.holders.iter().any(|h| h.team == team && (h.t_ms..=h.to_ms).contains(&t)) && c.paid_ms.is_none_or(|p| t < p)).map(|c| c.cash).sum::<i64>()).filter(|&c| c > 0);
    let mut out: Vec<CashAt> = Vec::new();
    for &(t_ms, cash, _) in reads {
        let running = running(t_ms);
        if out.last().is_none_or(|l| (l.cash, l.running) != (cash, running)) {
            out.push(CashAt { t_ms, cash, running });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Skyway 2026-12-24 22:22, R2: the board a second after the list's last
    /// read said "23,851" for 23,861. An elim, a cashout that ran or a wipe
    /// can come in between.
    #[test]
    fn a_later_board_has_to_follow_from_the_list() {
        let at = |cash: i64| TeamCash { team: "blue".into(), at: vec![CashAt { t_ms: 1_000, cash, running: None }], seen_ms: 60_000, down: vec![] };
        let ran = Cashout { cash: 18_000, holders: vec![Holder { team: "blue".into(), t_ms: 1_000, to_ms: 59_000 }], paid_ms: None };
        let p = CashPanel { teams: vec![at(23_861)], cashouts: vec![ran] };
        let to = |cash: i64| p.leads_to("blue", 61_000, cash);
        assert!(!to(23_851) && !to(73_861));
        assert!(to(23_861) && to(24_361) && to(41_861) && to(wiped_to(23_861)));
    }

    /// Rows a second apart from second `from` on: "blue 5000+8000", or
    /// "pink ?" for a cash that didn't read.
    fn rows(from: i64, to: i64, text: &str) -> Vec<(i64, MoneyRow)> {
        let row = |x: &str| {
            let (team, cash) = x.trim().split_once(' ').unwrap();
            let (cash, running) = cash.split_once('+').map_or((cash, None), |(c, r)| (c, r.parse().ok()));
            (cash.parse().ok(), running, Some(team.to_string()), 1)
        };
        (from..to).flat_map(|s| text.split(',').map(move |x| (s * 1_000, row(x)))).collect()
    }
    fn panel(parts: &[Vec<(i64, MoneyRow)>]) -> Round {
        let all = parts.concat();
        read(&all.iter().map(|(t, r)| (*t, r)).collect::<Vec<_>>(), &[]).unwrap()
    }
    fn cash(r: &Round, team: &str) -> Vec<(i64, i64, i64)> {
        r.panel.teams.iter().find(|t| t.team == team).unwrap().at.iter().map(|x| (x.t_ms / 1_000, x.cash, x.running.unwrap_or(0))).collect()
    }
    fn held(r: &Round) -> Vec<(i64, Vec<&str>, Option<i64>)> {
        r.panel.cashouts.iter().map(|c| (c.cash, c.holders.iter().map(|h| h.team.as_str()).collect(), c.paid_ms.map(|t| t / 1_000))).collect()
    }

    /// Monaco 2026-12-23 23:18, R2, 3:41 to 3:49: orange stole blue's while
    /// pink's own of as much didn't read.
    #[test]
    fn a_team_read_with_its_cashout_again_was_not_stolen_from() {
        let r = panel(&[
            rows(0, 20, "blue 4500+8000, orange 3000, pink 4500+8000"),
            rows(20, 24, "blue 4500, orange 3000, pink 4500+8000"),
            rows(24, 33, "blue 4500, orange 4000, pink 4500"),
            rows(33, 60, "blue 4500, orange 4000+8000, pink 4500+8000"),
        ]);
        assert_eq!(held(&r), [(8_000, vec!["blue", "orange"], None), (8_000, vec!["pink"], None)]);
    }

    /// Monaco 2026-12-04 18:54, R2, 9:36 to 9:44: "+ $8,000" now and then for
    /// $18,000, which stays what it is.
    #[test]
    fn an_amount_between_two_misread_is_right() {
        let r = panel(&[
            rows(0, 10, "purple 8000+18000,pink 35000"),
            rows(10, 11, "purple 8000+8000,pink 35000"),
            rows(11, 13, "purple 8000+18000,pink 35000"),
            rows(13, 14, "purple 8000+8000,pink 35000"),
            rows(14, 16, "purple 8000+18000,pink 35000"),
            rows(16, 17, "purple 8000+8000,pink 35000"),
            rows(17, 20, "purple 8000+18000,pink 35000"),
            rows(20, 25, "purple 26000,pink 35000"),
        ]);
        assert_eq!(held(&r), [(18_000, vec!["purple"], Some(20))]);
    }

    /// Skyway 2026-12-24 22:22, R1: the round's last picture, breaking up.
    #[test]
    fn elim_money_only_the_last_read_has_is_not_taken() {
        let r = panel(&[rows(0, 9, "blue 13822+18000,pink 25654"), rows(9, 10, "blue 31822,pink 26654")]);
        assert_eq!((r.panel.last("pink").map(|x| x.1), r.panel.last("blue").map(|x| x.1)), (Some(25_654), Some(31_822)));
        let r = panel(&[rows(0, 9, "blue 13822,pink 25654"), rows(9, 11, "blue 13822,pink 26154")]);
        assert_eq!(r.panel.last("pink").map(|x| x.1), Some(26_154));
    }

    /// Las Vegas 2026-12-05 13:50, R1, 5:37: "$3,500" read "$5,500" as pink got
    /// $3,000 for a start, the 12,000 read a second after it.
    #[test]
    fn a_starts_money_read_before_its_cashout() {
        let r = panel(&[rows(0, 9, "pink 3500, blue 2500"), rows(9, 10, "pink 5500, blue 2500"), rows(12, 13, "pink 6500, blue 2500"), rows(13, 30, "pink 6500+12000, blue 2500")]);
        assert_eq!(cash(&r, "pink")[..2], [(0, 3_500, 0), (12, 6_500, 0)]);
    }

    /// Kyoto 2026-12-23 21:32, R2: "+ $58,000" for 18,000, two pictures long, and
    /// eleven times in the round. Two running show as one of double that.
    #[test]
    fn an_amount_misread_for_a_moment_is_no_cashout() {
        let mut parts = vec![rows(0, 10, "blue 27850+18000, pink 500")];
        for i in 0..3 {
            parts.push(rows(10 + i * 12, 12 + i * 12, "blue 27850+58000, pink 500"));
            parts.push(rows(12 + i * 12, 22 + i * 12, "blue 27850+18000, pink 500"));
        }
        parts.push(rows(46, 60, "blue 45850, pink 500"));
        assert_eq!(held(&panel(&parts)), [(18_000, vec!["blue"], Some(46))]);
        let two = panel(&[rows(0, 10, "blue 0+18000, pink 500"), rows(10, 13, "blue 0+36000, pink 500"), rows(13, 60, "blue 18000+18000, pink 500"), rows(60, 70, "blue 36000, pink 500")]);
        assert_eq!(held(&two).len(), 2);
    }

    /// Bernal 2026-12-22 21:22, R1: "$91,734" and "$15,715" stood on no
    /// picture, only in what was read of it.
    #[test]
    fn a_number_that_cannot_be_was_misread() {
        let r = panel(&[
            rows(0, 10, "purple 15775,blue 4675"),
            rows(10, 11, "purple 15715,blue 4615"),
            rows(11, 20, "purple 15775,blue 4675"),
            rows(20, 22, "purple 91734,blue 194"),
            rows(22, 30, "purple 16275,blue 4675"),
        ]);
        assert_eq!(cash(&r, "purple"), [(0, 15_775, 0), (22, 16_275, 0)]);
        assert_eq!(cash(&r, "blue"), [(0, 4_675, 0)]);
    }

    /// Galaxy Estates 2026-12-22 20:31, R2, 18:16 to 20:32: orange starts, then
    /// purple and orange again steal it, and purple once more right before it
    /// is paid; purple is wiped before its cash shows again: 85% of 16,325 +
    /// 12,000 + 1,000 for the steal.
    #[test]
    fn who_held_a_cashout_and_who_was_paid() {
        let r = panel(&[
            rows(0, 10, "orange 11700,purple 12325"),
            rows(10, 40, "orange 14700+12000,purple 12825"),
            rows(43, 70, "orange 15700,purple 14325+12000"),
            rows(72, 120, "orange 17700+12000,purple 14825"),
            rows(120, 125, "orange 19200+12000,purple 16325"),
            rows(138, 150, "orange 19700,purple 24926"),
        ]);
        assert_eq!(held(&r), [(12_000, vec!["orange", "purple", "orange", "purple"], Some(138))]);
        assert_eq!(cash(&r, "purple"), [(0, 12_325, 0), (10, 12_825, 0), (43, 14_325, 12_000), (72, 14_825, 0), (120, 16_325, 0), (138, 24_926, 0)]);
        assert_eq!(r.paid, [Paid { t: 138_000, team: "purple".into(), cash: 12_000, from: 16_325, to: 24_926, twice: true }]);
    }

    /// Two cashouts of as much at once: one is stolen, the other isn't, and a
    /// new start is no steal (Bernal 2026-12-22 21:22, R1, 2:21 to 5:10).
    #[test]
    fn two_of_as_much_stay_apart() {
        let r = panel(&[
            rows(0, 10, "blue 1500,orange 1500,purple 2775,pink 1775"),
            rows(10, 40, "blue 3500+8000,orange 1500,purple 2775,pink 1775"),
            rows(40, 60, "blue 4000+8000,orange 3500+8000,purple 2775,pink 1775"),
            rows(62, 100, "blue 4000,orange 3500+8000,purple 2775,pink 2775+8000"),
            rows(101, 130, "blue 4000,orange 4000,purple 3775+8000,pink 2775+8000"),
            rows(130, 150, "blue 4000,orange 4000,purple 3775+8000,pink 10775"),
            rows(150, 160, "blue 4000,orange 4000,purple 11775,pink 10775"),
        ]);
        assert_eq!(held(&r), [(8_000, vec!["blue", "pink"], Some(130)), (8_000, vec!["orange", "purple"], Some(150))]);
    }

    /// When it was last read is not when it last changed.
    #[test]
    fn a_team_is_last_read_long_after_its_cash_changed() {
        let r = panel(&[rows(0, 5, "blue 5000,pink 6000"), rows(5, 40, "blue 5500,pink 6000"), rows(40, 60, "pink 6000")]);
        assert_eq!((r.panel.last("blue"), r.panel.last("pink"), r.panel.last("orange")), (Some((39_000, 5_500)), Some((59_000, 6_000)), None));
    }

    /// Monaco 2026-12-04 18:54, R1, 9:36 to 9:50: purple steals orange's, blue
    /// pink's, while hardly any picture reads.
    #[test]
    fn two_stolen_within_seconds_each_from_the_right_team() {
        let r = panel(&[
            rows(0, 10, "orange 31000+18000,pink 21000+18000,blue 36000,purple 11500"),
            rows(12, 13, "orange 31000"),
            rows(13, 14, "orange 31000,pink 21000+18000"),
            rows(17, 18, "purple 12500+18000"),
            rows(19, 21, "blue 37500+18000,orange 31000,pink 21000,purple 12500+18000"),
            rows(22, 24, "blue 37500+18000,orange 32000+18000,pink 21000,purple 12500"),
            rows(24, 30, "blue 55500,orange 32000+18000,pink 21000,purple 12500"),
            rows(30, 40, "blue 55500,orange 50000,pink 21000,purple 12500"),
        ]);
        assert_eq!(held(&r), [(18_000, vec!["orange", "purple", "orange"], Some(30)), (18_000, vec!["pink", "blue"], Some(24))]);
    }

    /// Las Vegas 2026-12-05 13:50, 11:02 to 11:17: both boxes in one station,
    /// and your team steals them 5 s before they are paid.
    #[test]
    fn two_at_once_are_one_amount() {
        let r = panel(&[
            rows(0, 5, "orange 35000,blue 11000"),
            rows(5, 20, "orange 39000+18000,blue 11000"),
            rows(20, 40, "orange 39000+36000,blue 11000"),
            rows(40, 45, "orange 39000,blue 13000+36000"),
            rows(45, 50, "orange 39500,blue 49000"),
        ]);
        assert_eq!(held(&r), [(18_000, vec!["orange", "blue"], Some(45)), (18_000, vec!["orange", "blue"], Some(45))]);
        assert_eq!(cash(&r, "blue"), [(0, 11_000, 0), (40, 13_000, 36_000), (45, 49_000, 0)]);
        assert_eq!(r.paid.iter().map(|p| (p.team.as_str(), p.cash)).collect::<Vec<_>>(), [("blue", 36_000)]);
    }

    /// Read before the logos were: nobody knows whose rows these are.
    #[test]
    fn without_colours_there_is_no_panel() {
        let all: Vec<(i64, MoneyRow)> = (0..20).map(|t| (t * 1_000, (Some(5_000), None, None, 1))).collect();
        assert!(read(&all.iter().map(|(t, r)| (*t, r)).collect::<Vec<_>>(), &[]).is_none());
    }

    /// A "4" once may be a logo misread; a countdown goes on.
    #[test]
    fn a_wiped_team_counts_down() {
        let downs = [(5_000, "pink", 4), (28_900, "pink", 22), (30_000, "pink", 21), (40_100, "blue", 11), (41_000, "pink", 10)];
        assert_eq!(countdowns("pink", &downs), [Down { t_ms: 28_900, back_ms: 50_900 }]);
        assert!(countdowns("blue", &downs).is_empty());
    }
}
