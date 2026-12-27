//! One story of a round: what the report's lists say, put together so that they
//! explain each other.
//!
//! The kill feed only has your own team's lines. The money list has everybody:
//! in a knockout round an elim is $500 at once, so every step of a team's cash
//! says what that team just did, also far away from you, and the scoreboard's
//! totals say whether the count is right. So: the feed names, the money counts,
//! the board checks. What two of them say differently goes on the list of
//! `clashes` and is told as unknown.
//!
//! No picture is read for this and nothing is kept: it is worked out from a
//! report (`Story::of`) when it is wanted, in a few milliseconds.
//!
//! What else gets read off the screen (a steal under way, a teammate's respawn
//! tokens, gadgets) goes in here as further facts, with a `Source` of its own.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::lobby::{KillRec, OWN_SLOT, TEAM_RESPAWN_MS, slot_for};
use crate::moments::{counted, is_own, read_twice, real_kill};
use crate::objectives::{ObjectiveKind, Who, wiped_to};
use crate::session::{EventKind, Match, Session};
use crate::stood::{Eyes, Stood};
use crate::types::EndKind;

/// Where something is known from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// A line of the kill feed.
    Feed,
    /// The pop-up in the middle.
    Popup,
    /// A team's cash went up or down by just that much.
    Cash,
    /// The yellow amount beside a team's cash.
    Running,
    /// The seconds counted down in a wiped team's logo.
    Countdown,
    /// The scoreboard.
    Board,
    /// It follows from the others: nothing else is left.
    Counted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    /// `team` (`by`) took down `on` of `on_team`.
    Elim,
    /// One of your team went down without an enemy: a fall, their own fire, a
    /// teammate's.
    Fell,
    Revive,
    /// All of `on_team` are down; `team` had the last elim.
    Wipe,
    Vault,
    /// $1,000 at once, and not known which: a vault, or two elims.
    VaultOrTwoElims,
    Start,
    /// `team` took it from `on_team`.
    Steal,
    Paid,
    /// Double Jeopardy: `team` put a second box into a cashout that was running
    /// and `on_team` got the money for both. Half of all its cash is gone.
    Halved,
    /// Another team tried to steal your cashout and didn't get it.
    Held,
}

/// What an event did to the round, as far as it can be shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "did")]
pub enum Did {
    /// Your team's place on the game's list, before and after.
    Place { from: usize, to: usize },
    /// Without this money the round's last standings did not have this team on
    /// top: it won by it (the payout that ended the match, and a steal without
    /// which the other team had won before) ...
    Won,
    /// ... or went through by it.
    Through,
    /// The team it was taken from was down then.
    WhileDown,
    /// The wiped team was still down when this cashout of the team that wiped
    /// it was paid.
    Covered { cashout: usize },
    /// What a wipe cost.
    Cost { cash: i64 },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Fact {
    pub t_ms: i64,
    pub what: What,
    /// Who did it: the team's colour slot, and who of them when that is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// Who it was done to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_team: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub with: Option<String>,
    /// The cashout it was about (`Story::cashouts`), and how much is in it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cashout: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cash: Option<i64>,
    /// A wipe: when they were back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub back_ms: Option<i64>,
    pub from: Vec<Source>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub did: Vec<Did>,
}

impl Fact {
    fn new(t_ms: i64, what: What, team: Option<&str>, from: Source) -> Fact {
        Fact { t_ms, what, team: team.map(Into::into), by: None, on_team: None, on: None, with: None, cashout: None, cash: None, back_ms: None, from: vec![from], did: vec![] }
    }
    fn also(&mut self, s: Source) {
        if !self.from.contains(&s) {
            self.from.push(s);
        }
    }
    fn team_is(&self, t: &str) -> bool {
        self.team.as_deref() == Some(t)
    }
    fn on_is(&self, t: &str) -> bool {
        self.on_team.as_deref() == Some(t)
    }
}

/// One cashout from its start to its money.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Cashout {
    pub cash: i64,
    /// Who had it running, from when to when.
    pub held: Vec<(String, i64, i64)>,
    /// Who got the money for starting it. Not always the first of `held`: a box
    /// put into a cashout another team has running is theirs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_by: Option<String>,
    /// None: that it was paid wasn't seen.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paid_ms: Option<i64>,
}

/// What became of a cashout your team had, however often it was stolen on the way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Had {
    /// The money was yours in the end; else it was stolen for good.
    pub kept: bool,
    /// How you stood while it was, when that is sure.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stood: Option<Stood>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Up,
    Down,
    Unknown,
}

/// A player through the round: from when on he was what.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Life {
    pub player: String,
    pub team: String,
    pub is: Vec<(i64, State)>,
}

impl Life {
    pub fn at(&self, t: i64) -> State {
        self.is.iter().rev().find(|x| x.0 <= t).map_or(State::Unknown, |x| x.1)
    }
}

/// Every team from a moment on, in the order of the game's list: by its cash and
/// what it has running together. (team, cash, running)
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Standing {
    pub t_ms: i64,
    pub teams: Vec<(String, i64, i64)>,
}

/// Two reads that can't both be right, or one that nothing explains.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Clash {
    pub t_ms: i64,
    pub why: String,
}

/// Why a round ended as it did, for the line over its recap.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Why {
    /// The team it was between: the first one behind you, or the last one that
    /// got through (or won) when you didn't.
    pub team: String,
    /// How much cash was between the two of you.
    pub cash: i64,
    /// The payout without which it had gone the other way: yours, or `team`'s.
    /// None: no single one did it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paid: Option<Paid>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Paid {
    pub cash: i64,
    /// When they stole it from `stolen_from`, or started it; else when it paid.
    pub t_ms: i64,
    /// They put it in themselves, for sure: the money for it came in.
    pub started: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stolen_from: Option<String>,
}

/// Of each round.
pub fn whys(s: &Session) -> Vec<Option<Why>> {
    s.matches.iter().map(|m| Story::of(s, m).why(m)).collect()
}

/// When your team got the $500 of an elim that no feed line shows, and its round.
pub fn unlined_elims(s: &Session) -> Vec<(usize, i64)> {
    let unlined = |f: &Fact| f.what == What::Elim && f.team_is(OWN_SLOT) && f.from == [Source::Cash];
    s.matches.iter().enumerate().flat_map(|(i, m)| Story::of(s, m).facts.into_iter().filter(unlined).map(move |f| (i, f.t_ms))).collect()
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Story {
    /// The first moment of play seen, and the round's end.
    pub from_ms: i64,
    pub to_ms: i64,
    /// An elim pays: every elim of every team is in here.
    pub every_elim: bool,
    pub facts: Vec<Fact>,
    pub cashouts: Vec<Cashout>,
    pub lives: Vec<Life>,
    pub standings: Vec<Standing>,
    /// How often the scoreboard's elims of a team were what was counted here by
    /// then, and how often it was looked at.
    pub board_ok: usize,
    pub board_looks: usize,
    pub clashes: Vec<Clash>,
}

const ELIM: i64 = 500;
const VAULT: i64 = 1_000;
const STEAL: i64 = 1_000;
/// With more than this at first sight, too much was missed to say what it was.
const FIRST: i64 = 1_500;
/// A team's new cash is read up to this long before its feed line and after it
/// (657 elims of your team: 98% from 2 s before to 5 s after).
const CASH_EARLY_MS: i64 = 3_000;
const CASH_LATE_MS: i64 = 9_000;
/// The least a cashout pays.
const CASHOUT: i64 = 8_000;
/// How long the list can go unread: a replay, a scoreboard kept open.
const HIDDEN_MS: i64 = 40_000;
/// You are down this long at least, without a revive.
const ALONE_MS: i64 = 16_000;
/// The feed is gone while a replay of your death plays.
const REPLAY_MS: i64 = 12_000;
/// The amount beside a team's cash and the cash itself can be read this far
/// apart.
const RUN_MS: i64 = 9_000;
const PAID_MS: i64 = 5_000;
/// The list before an event, and when all of it is on the list.
const SETTLED_MS: i64 = 3_500;
/// A wipe by its countdown, its feed line and its cash.
const WIPE_MS: i64 = 5_000;
/// The elim that ended a team, against its countdown.
const LAST_MS: std::ops::RangeInclusive<i64> = -2_500..=1_500;
/// A misread amount is gone again after so long.
const SHORT_MS: i64 = 12_000;
/// How long a cashout can go unseen before its next holder is.
const UNSEEN_MS: i64 = 60_000;
/// Lines read off one picture have one time.
const SAME_MS: i64 = 1_500;
/// So near to a look at the scoreboard the count may not be as far as it is.
const BOARD_MS: i64 = 3_000;
/// A bar that went dark belongs to the death whose line came this long after it
/// or before.
const BAR_BEFORE_MS: i64 = 4_500;
const BAR_AFTER_MS: i64 = 1_500;
/// A bar there again is one that stays so long.
const BAR_BACK_MS: i64 = 1_500;
/// A shot or a fire of somebody already down can still take somebody with him.
const TRADE_MS: i64 = 5_000;
/// Down and alone, a token brings you back after so long (62 of 63 times it was
/// seen all the while): in a knockout round with a cashout of yours running,
/// there without one and in a final, ...
const TOKEN_OWNER_MS: i64 = 15_000;
const TOKEN_MS: i64 = 30_000;
/// ... in Quick Cash with the whole team's clock, which leaves the last to go
/// down so much, and in Team Deathmatch.
const TOKEN_TEAM_MS: i64 = 7_000;
const TOKEN_TDM_MS: i64 = 5_000;
/// Where no bar says it: you go down this long before the line is read.
const LINE_MS: i64 = 800;

/// What starting a cashout pays at once.
fn start_pays(cash: i64) -> i64 {
    match cash {
        8_000 => 2_000,
        12_000 => 3_000,
        18_000 => 4_000,
        _ => 0,
    }
}

/// What a cashout pays a team: its money, that for starting it, that for the
/// steal by its `held` of that number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Paid(usize),
    Start(usize),
    Steal(usize, usize),
}

impl Part {
    fn cash(&self, boxes: &[Cashout]) -> i64 {
        match *self {
            Part::Paid(i) => boxes[i].cash,
            Part::Start(i) => start_pays(boxes[i].cash),
            Part::Steal(..) => STEAL,
        }
    }
}

/// How a team got from `had` to `has` with a loss in between (what `left` leaves
/// of its cash): the fewest elims that do it.
fn elims_and_loss(had: i64, sure: i64, has: i64, left: fn(i64) -> i64) -> Option<i64> {
    let ways = |n: i64| (0..=n).flat_map(move |before| [(sure, 0), (0, sure)].map(|(a, b)| (had + a + before * ELIM, b + (n - before) * ELIM)));
    (0..=6).find(|&n| ways(n).any(|(sum, after)| (left(sum) + after - has).abs() <= 1))
}

/// Which line of the feed is which $500: as many as can be, and of those ways
/// the one with the times nearest. Both in order of time.
fn pair(lines: &[i64], units: &[i64]) -> Vec<Option<usize>> {
    let (n, m) = (lines.len(), units.len());
    let mut best = vec![vec![(0i64, 0i64); m + 1]; n + 1];
    let fit = |i: usize, j: usize| Some(units[j] - lines[i]).filter(|d| (-CASH_EARLY_MS..=CASH_LATE_MS).contains(d));
    let with = |best: &[Vec<(i64, i64)>], i: usize, j: usize| fit(i, j).map(|d| (best[i + 1][j + 1].0 + 1, best[i + 1][j + 1].1 - (d - 1_000).abs()));
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            let b = best[i + 1][j].max(best[i][j + 1]);
            best[i][j] = with(&best, i, j).map_or(b, |w| w.max(b));
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = vec![None; n];
    while i < n && j < m {
        if with(&best, i, j) == Some(best[i][j]) {
            out[i] = Some(j);
            (i, j) = (i + 1, j + 1);
        } else if best[i][j] == best[i + 1][j] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// One team's wipe: when, when they were back, by whom, and what says so.
struct Wiped {
    t: i64,
    back: Option<i64>,
    team: String,
    by: Option<String>,
    from: Vec<Source>,
    cost: Option<i64>,
}

fn wipes(m: &Match) -> Vec<Wiped> {
    let mut out: Vec<Wiped> = Vec::new();
    // In a knockout round it counts from 26, now and then from 20: first seen in
    // between, it began some seconds before.
    let began = |d: &crate::cashpanel::Down| if m.cash.teams.len() == 4 && d.back_ms - d.t_ms > 20_500 { d.t_ms.min(d.back_ms - 26_000) } else { d.t_ms };
    for t in &m.cash.teams {
        out.extend(t.down.iter().map(|d| Wiped { t: began(d), back: Some(d.back_ms), team: t.team.clone(), by: None, from: vec![Source::Countdown], cost: None }));
    }
    let slot = |c: Option<[u8; 3]>, team: &Option<String>| c.and_then(slot_for).map(str::to_string).or(team.clone());
    let lines = m.kills.iter().filter(|k| k.team_wipe && !k.duplicate).filter_map(|k| Some((k.t_ms, slot(k.victim_rgb, &k.victim_team)?, slot(k.killer_rgb, &k.killer_team), Source::Feed)));
    let own = m.own_wipes.iter().map(|&t| (t, OWN_SLOT.to_string(), None, Source::Countdown));
    for (t, team, by, from) in lines.chain(own) {
        let by = by.filter(|b| *b != team);
        // The countdown is seen from its first seconds on, or later.
        match out.iter_mut().find(|w| w.team == team && ((t - w.t).abs() <= WIPE_MS || w.back.is_some_and(|b| t >= b - 27_000 && t < b))) {
            Some(w) => {
                w.t = w.t.min(t);
                w.by = w.by.take().or(by);
                if !w.from.contains(&from) {
                    w.from.push(from);
                }
            }
            None => out.push(Wiped { t, back: None, by, team, from: vec![from], cost: None }),
        }
    }
    out.sort_by_key(|w| w.t);
    out
}

/// What of a $1,000 that came at once is known.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Thousand {
    /// There is none in this step, or it was two elims.
    No,
    /// A vault, or two elims.
    Open,
    Vault,
}

/// A step of a team's cash: the $500 pieces that no cashout explains.
struct Step {
    t: i64,
    team: String,
    pieces: i64,
    thousand: Thousand,
}

/// A look at the scoreboard: when, and every team's elims and deaths.
type Look = (i64, BTreeMap<String, (i64, i64)>);

/// The looks where all three rows of a team were read.
fn board_totals(m: &Match) -> Vec<Look> {
    let mut out: Vec<Look> = Vec::new();
    for r in &m.roster_reads {
        let mut by: BTreeMap<String, Vec<(i64, i64)>> = BTreeMap::new();
        for row in &r.rows {
            let slot = if row.own { Some(OWN_SLOT) } else { row.rgb.and_then(slot_for) };
            if let (Some(slot), Some(e), Some(d)) = (slot, row.stats.elims, row.stats.deaths) {
                by.entry(slot.into()).or_default().push((e, d));
            }
        }
        by.retain(|_, v| v.len() == 3);
        out.push((r.t_ms, by.into_iter().map(|(s, v)| (s, (v.iter().map(|x| x.0).sum(), v.iter().map(|x| x.1).sum()))).collect()));
    }
    out.sort_by_key(|b| b.0);
    // Totals only go up: a look with less than one before it (somebody left) or
    // more than a later one is no measure.
    let all = out.clone();
    for (i, (_, by)) in out.iter_mut().enumerate() {
        by.retain(|slot, v| {
            let get = |b: &Look| b.1.get(slot).copied();
            !all[..i].iter().filter_map(get).any(|b| b.0 > v.0 || b.1 > v.1) && !all[i + 1..].iter().filter_map(get).any(|b| b.0 < v.0 || b.1 < v.1)
        });
    }
    out
}

fn own_vaults(m: &Match) -> impl Iterator<Item = i64> + '_ {
    m.objectives.iter().filter(|o| o.kind == ObjectiveKind::VaultOpened && matches!(o.who, Who::You | Who::Teammate | Who::Team)).map(|o| o.t_ms)
}

/// Whether a team's cash went up by this much or more about then, payouts not
/// counted.
fn got(m: &Match, team: &str, t: i64, cash: i64) -> bool {
    let paid = |at: i64| m.cash.cashouts.iter().filter(|c| c.holders.last().is_some_and(|h| h.team == team) && c.paid_ms.is_some_and(|p| (p - at).abs() <= SETTLED_MS)).map(|c| c.cash).sum::<i64>();
    m.cash.teams.iter().filter(|x| x.team == team).flat_map(|x| x.at.windows(2)).any(|w| (w[1].t_ms - t).abs() <= RUN_MS && w[1].cash - w[0].cash - paid(w[1].t_ms) >= cash)
}

/// Two boxes in one cashout: whoever has it has both.
fn together(a: &Cashout, b: &Cashout) -> bool {
    a.held.last().zip(b.held.last()).is_some_and(|(x, y)| x.0 == y.0 && (x.2 - y.2).abs() <= WIPE_MS)
}

/// The panel's cashouts, without two misreads that the cash gives away.
fn cashouts(m: &Match) -> Vec<Cashout> {
    let mut out: Vec<Cashout> = Vec::new();
    let four = m.cash.teams.len() == 4;
    for c in &m.cash.cashouts {
        let Some(first) = c.holders.first() else { continue };
        let held: Vec<(String, i64, i64)> = c.holders.iter().map(|h| (h.team.clone(), h.t_ms, h.to_ms)).collect();
        // "$18,000" with its first digit lost, for a few seconds.
        let same = |o: &crate::cashpanel::Cashout| o.cash == 18_000 && o.holders.iter().any(|h| h.team == first.team && h.t_ms <= first.to_ms + RUN_MS && first.t_ms <= h.to_ms + RUN_MS);
        if c.cash == 8_000 && c.holders.len() == 1 && c.paid_ms.is_none() && first.to_ms - first.t_ms <= SHORT_MS && m.cash.cashouts.iter().any(same) {
            continue;
        }
        if four && !got(m, &first.team, first.t_ms, start_pays(c.cash)) {
            // Stolen while the list wasn't seen: the one it was is gone unpaid.
            let lost: Vec<usize> = (0..out.len()).filter(|&i| out[i].cash == c.cash && out[i].paid_ms.is_none() && out[i].held.last().is_some_and(|h| h.0 != first.team && (-2_500..=UNSEEN_MS).contains(&(first.t_ms - h.2)))).collect();
            if lost.first().is_some_and(|&i| lost.iter().all(|&j| together(&out[i], &out[j]))) {
                out[lost[0]].held.extend(held);
                out[lost[0]].paid_ms = c.paid_ms;
                continue;
            }
        }
        out.push(Cashout { cash: c.cash, held, started_by: None, paid_ms: c.paid_ms });
    }
    out
}

impl Story {
    pub fn of(s: &Session, m: &Match) -> Story {
        let to = m.ended_ms.or(s.ended_ms).unwrap_or(i64::MAX);
        let mut st = Story { to_ms: to, every_elim: m.cash.teams.len() == 4, ..Default::default() };
        let seen = m.health.own.first().map(|x| m.health.from_ms + x.0 as i64 * 100);
        let cash = m.cash.teams.iter().filter_map(|t| t.at.first()).map(|a| a.t_ms).min();
        st.from_ms = [seen, cash].into_iter().flatten().min().unwrap_or(m.started_ms);
        let mut wiped = wipes(m);
        wiped.retain(|w| w.t <= to + SAME_MS);
        st.cashouts = cashouts(m);
        st.feed(m, to);
        let mut steps = st.money(m, &mut wiped, s.mode.as_deref().is_none_or(|x| x == "Ranked"));
        if st.every_elim {
            st.count(m, &mut steps, &wiped);
        }
        st.own_money(m);
        st.told_wipes(wiped);
        st.facts.sort_by_key(|f| f.t_ms);
        st.all_standings(m);
        // Ranked has everybody's letter on the scoreboard, also of the dead.
        st.lives(m, s.mode.as_deref().is_some_and(|x| x != "Ranked"));
        st.changed(m);
        st.clashes.sort_by_key(|c| c.t_ms);
        st
    }

    fn clash(&mut self, t_ms: i64, why: impl Into<String>) {
        self.clashes.push(Clash { t_ms, why: why.into() });
    }

    /// Whose bar is where, as (absolute ms, share). A teammate's row moves as
    /// somebody of yours comes or goes: then it isn't known whose is whose.
    fn bar(m: &Match, name: &str, me: bool) -> Option<Vec<(i64, i16)>> {
        let h = &m.health;
        let moved = || m.lobby.mates().any(|p| p.left_ms.is_some() || p.joined_ms.is_some());
        let line = if me { &h.own } else { crate::hp::plates(m).iter().find(|p| p.0 == name && !moved()).map(|p| &h.mates[p.1])? };
        Some(line.iter().map(|x| (h.from_ms + x.0 as i64 * 100, x.1)).collect())
    }

    /// Every elim, fall and revive with a line of its own.
    fn feed(&mut self, m: &Match, to: i64) {
        let mut rows: Vec<&KillRec> = m.kills.iter().filter(|k| !k.duplicate && !k.team_wipe && k.t_ms <= to + SAME_MS).collect();
        rows.sort_by_key(|k| k.t_ms);
        let bars: Vec<(&str, Vec<(i64, i16)>)> = m.lobby.players.iter().filter(|p| is_own(&p.team)).filter_map(|p| Some((p.name.as_str(), Self::bar(m, &p.name, p.is_player)?))).collect();
        for k in rows {
            // His bar was there all the while: a name on the screen that isn't a line.
            let (from, to) = (k.t_ms - BAR_BEFORE_MS, k.t_ms + BAR_AFTER_MS);
            let there = |bar: &[(i64, i16)]| bar.iter().rev().find(|x| x.0 <= from).is_some_and(|x| x.1 >= 0) && bar.iter().all(|x| x.1 >= 0 || !(from..=to).contains(&x.0));
            if let Some(b) = bars.iter().find(|b| !k.revive && k.victim.as_deref() == Some(b.0) && there(&b.1)) {
                self.clash(k.t_ms, format!("{} goes down in the feed and the health bar never does", b.0));
                continue;
            }
            let fell = real_kill(k) && (k.self_kill || k.team_kill());
            let what = if k.revive { What::Revive } else if fell { What::Fell } else { What::Elim };
            let mut f = Fact::new(k.t_ms, what, k.killer_team.as_deref(), Source::Feed);
            (f.by, f.on, f.on_team, f.with) = (k.killer.clone(), k.victim.clone(), k.victim_team.clone(), k.made.clone());
            if k.self_kill && what == What::Fell {
                (f.team, f.by) = (None, None);
            }
            if what != What::Revive && f.on.is_some() && self.facts.iter().any(|x| (x.what, &x.by, &x.on) == (what, &f.by, &f.on) && read_twice(x.t_ms, f.t_ms)) {
                continue;
            }
            self.facts.push(f);
        }
        // Yours show in the middle of the screen too, where the line was covered.
        let me = m.lobby.me().to_string();
        let mine = |f: &Fact, what: EventKind| match what {
            EventKind::Elim => f.what == What::Elim && f.by.as_ref() == Some(&me),
            _ => matches!(f.what, What::Elim | What::Fell) && f.on.as_ref() == Some(&me),
        };
        for e in m.events.iter().filter(|e| counted(e) && matches!(e.kind, EventKind::Elim | EventKind::Death) && e.t_ms <= to + SAME_MS) {
            if me.is_empty() || self.facts.iter().any(|f| mine(f, e.kind) && (f.t_ms - e.t_ms).abs() <= RUN_MS) {
                continue;
            }
            let own = (Some(OWN_SLOT.to_string()), Some(me.clone()));
            let ((team, by), (on_team, on)) = if e.kind == EventKind::Elim { (own, (e.team.clone(), e.detail.clone())) } else { ((e.team.clone(), e.detail.clone()), own) };
            self.facts.push(Fact { by, on, on_team, ..Fact::new(e.t_ms, What::Elim, team.as_deref(), Source::Popup) });
        }
        self.facts.sort_by_key(|f| f.t_ms);
    }

    fn about(t: i64, what: What, team: &str, from: Source, (i, c): (usize, &Cashout)) -> Fact {
        Fact { cashout: Some(i), cash: Some(c.cash), ..Fact::new(t, what, Some(team), from) }
    }

    /// What the cashouts can have paid a team about then: each once.
    fn parts(&self, m: &Match, boxes: &[Cashout], team: &str, t: i64, used: &[Part]) -> Vec<Part> {
        let near = |x: i64| Some((x - t).abs()).filter(|d| *d <= RUN_MS);
        let mut out: Vec<Part> = Vec::new();
        out.extend(boxes.iter().enumerate().filter(|(_, c)| c.held.last().is_some_and(|h| h.0 == team) && c.paid_ms.and_then(near).is_some()).map(|(i, _)| Part::Paid(i)));
        let starts = boxes.iter().enumerate().filter(|(_, c)| start_pays(c.cash) > 0).filter_map(|(i, c)| Some((near(c.held[0].1)?, i, c)));
        // Its own, or put into a cashout another team has running.
        let theirs = |c: &Cashout| c.held[0].0 != team && !got(m, &c.held[0].0, c.held[0].1, start_pays(c.cash));
        out.extend(starts.filter(|(_, i, c)| !used.contains(&Part::Start(*i)) && (c.held[0].0 == team || theirs(c) && got(m, team, c.held[0].1, start_pays(c.cash)))).min_by_key(|x| (x.2.held[0].0 != team, x.0)).map(|x| Part::Start(x.1)));
        let steals = boxes.iter().enumerate().flat_map(|(i, c)| c.held.iter().enumerate().skip(1).map(move |(j, h)| (i, j, h)));
        out.extend(steals.filter(|(i, j, h)| h.0 == team && !used.contains(&Part::Steal(*i, *j))).filter_map(|(i, j, h)| Some((near(h.1)?, i, j))).min().map(|(_, i, j)| Part::Steal(i, j)));
        out.retain(|p| !used.contains(p));
        out
    }

    fn told(&mut self, boxes: &[Cashout], team: &str, t: i64, parts: &[Part]) {
        for p in parts {
            let f = match *p {
                Part::Paid(i) => {
                    let paid = boxes[i].paid_ms.unwrap_or(t);
                    // Two boxes in one cashout come as one sum.
                    if let Some(x) = self.facts.iter_mut().find(|x| x.what == What::Paid && x.team_is(team) && (x.t_ms - paid).abs() <= SAME_MS && x.cashout.is_some_and(|k| together(&boxes[k], &boxes[i]))) {
                        x.cash = x.cash.map(|n| n + boxes[i].cash);
                        continue;
                    }
                    Self::about(paid, What::Paid, team, Source::Cash, (i, &boxes[i]))
                }
                Part::Start(i) => {
                    self.cashouts[i].started_by = Some(team.into());
                    let first = &boxes[i].held[0];
                    Fact { on_team: Some(first.0.clone()).filter(|x| x != team), ..Self::about(first.1.min(t), What::Start, team, Source::Cash, (i, &boxes[i])) }
                }
                Part::Steal(i, j) => Fact { on_team: Some(boxes[i].held[j - 1].0.clone()), ..Self::about(boxes[i].held[j].1.min(t), What::Steal, team, Source::Cash, (i, &boxes[i])) },
            };
            self.facts.push(f);
            if !matches!(p, Part::Paid(_)) {
                self.facts.last_mut().unwrap().also(Source::Running);
            }
        }
    }

    /// Every step of every team's cash, explained. The $500 pieces left over are
    /// elims and vaults.
    fn money(&mut self, m: &Match, wiped: &mut Vec<Wiped>, ranked: bool) -> Vec<Step> {
        let boxes = self.cashouts.clone();
        let mut steps: Vec<Step> = Vec::new();
        let mut used: Vec<Part> = Vec::new();
        let mut lone: Vec<Wiped> = Vec::new();
        for tc in &m.cash.teams {
            let team = tc.team.as_str();
            // The first they are seen with is from elims and vaults before that.
            if let Some(a) = tc.at.first().filter(|a| self.every_elim && a.running.is_none() && a.cash % ELIM == 0 && (ELIM..=FIRST).contains(&a.cash)) {
                steps.push(Step { t: a.t_ms, team: team.into(), pieces: a.cash / ELIM, thousand: if a.cash >= VAULT { Thousand::Open } else { Thousand::No } });
            }
            for w in tc.at.windows(2) {
                let (a, b) = (w[0], w[1]);
                let (t, up) = (b.t_ms, b.cash - a.cash);
                if up == 0 {
                    continue;
                }
                let parts = self.parts(m, &boxes, team, t, &used);
                if !self.every_elim {
                    // Quick Cash and a final pay whole cashouts only.
                    let paid: Vec<Part> = parts.into_iter().filter(|p| matches!(p, Part::Paid(_))).collect();
                    if paid.iter().map(|p| p.cash(&boxes)).sum::<i64>() == up {
                        self.told(&boxes, team, t, &paid);
                        used.extend(paid);
                    } else {
                        self.clash(t, format!("{team}: ${} to ${} and no cashout for it", a.cash, b.cash));
                    }
                    continue;
                }
                // As many of the parts as fit; what is left is in pieces of $500, or
                // is that and a wipe.
                let mut ways: Vec<Vec<Part>> = (0..1usize << parts.len()).map(|n| parts.iter().enumerate().filter(|(i, _)| n >> i & 1 == 1).map(|x| *x.1).collect()).collect();
                ways.sort_by_key(|w| std::cmp::Reverse(w.len()));
                let sum = |w: &[Part]| w.iter().map(|p| p.cash(&boxes)).sum::<i64>();
                let plain = ways.iter().find_map(|w| Some(up - sum(w)).filter(|r| *r >= 0 && r % ELIM == 0 && *r <= 8 * ELIM).map(|r| (w, r / ELIM)));
                let loss = |left: fn(i64) -> i64| ways.iter().filter_map(|w| elims_and_loss(a.cash, sum(w), b.cash, left).map(|n| (w, n))).min_by_key(|(w, n)| *n - 2 * w.len() as i64);
                // Half goes only as two boxes in one cashout pay another team, a wipe
                // costs only in Ranked.
                let twice = boxes.iter().enumerate().find(|(i, c)| {
                    let paid = c.paid_ms.is_some_and(|p| (p - t).abs() <= RUN_MS) && c.held.last().is_some_and(|h| h.0 != team);
                    paid && boxes.iter().enumerate().any(|(j, o)| j != *i && o.paid_ms.is_some() && together(c, o))
                });
                let halved = twice.filter(|_| plain.is_none()).and_then(|x| Some((x, loss(|cash| cash / 2)?)));
                if let Some(((i, c), (way, pieces))) = halved {
                    let cost = a.cash + sum(way) + pieces * ELIM - b.cash;
                    let f = Self::about(t, What::Halved, team, Source::Cash, (i, c));
                    self.facts.push(Fact { on_team: c.held.last().map(|h| h.0.clone()), cash: None, did: vec![Did::Cost { cash: cost }], ..f });
                }
                let Some((way, pieces)) = plain.or(halved.map(|h| h.1)).or_else(|| loss(wiped_to).filter(|_| ranked)) else {
                    self.clash(t, format!("{team}: ${} to ${} and nothing explains it", a.cash, b.cash));
                    continue;
                };
                if plain.is_none() && halved.is_none() {
                    let cost = a.cash + sum(way) + pieces * ELIM - b.cash;
                    // The wipe since the cash was last seen, or one before that: the
                    // cost can come as late as when they are back.
                    match wiped.iter_mut().filter(|w| w.team == team && w.cost.is_none() && ((a.t_ms - RUN_MS).min(t - HIDDEN_MS)..=t + RUN_MS).contains(&w.t)).min_by_key(|w| (w.t - t).abs()) {
                        Some(w) => {
                            w.cost = Some(cost);
                            w.from.push(Source::Cash);
                        }
                        None => lone.push(Wiped { t, back: None, team: team.into(), by: None, from: vec![Source::Cash], cost: Some(cost) }),
                    }
                }
                self.told(&boxes, team, t, way);
                used.extend(way);
                if pieces > 0 {
                    steps.push(Step { t, team: team.into(), pieces, thousand: if pieces >= 2 { Thousand::Open } else { Thousand::No } });
                }
            }
        }
        wiped.extend(lone);
        wiped.sort_by_key(|w| w.t);
        for (i, c) in boxes.iter().enumerate() {
            let first = &c.held[0];
            if !self.every_elim {
                self.facts.push(Self::about(first.1, What::Start, &first.0, Source::Running, (i, c)));
            } else if self.cashouts[i].started_by.is_none() && first.1 - self.from_ms > RUN_MS {
                self.clash(first.1, format!("{} has a cashout of ${} running and nobody got the money for starting one", first.0, c.cash));
            }
            for j in (1..c.held.len()).filter(|j| !used.contains(&Part::Steal(i, *j))) {
                let (had, h) = (&c.held[j - 1], &c.held[j]);
                let f = Fact { on_team: Some(had.0.clone()), ..Self::about(h.1, What::Steal, &h.0, Source::Running, (i, c)) };
                let since = had.2.min(h.1 - WIPE_MS);
                // Its money was there before the cashout was seen to be theirs.
                let money = |s: &Step| s.team == h.0 && s.pieces >= STEAL / ELIM && (since..=h.1).contains(&s.t);
                // Two boxes in one cashout are one steal.
                if let Some(x) = self.facts.iter_mut().find(|x| x.what == What::Steal && x.team == f.team && x.on_team == f.on_team && x.cashout != Some(i) && (since..=h.1 + WIPE_MS).contains(&x.t_ms)) {
                    x.cash = x.cash.map(|n| n + c.cash);
                } else if let Some(s) = steps.iter_mut().filter(|s| money(s)).max_by_key(|s| s.t) {
                    s.pieces -= STEAL / ELIM;
                    if s.pieces < 2 {
                        s.thousand = Thousand::No;
                    }
                    self.facts.push(Fact { t_ms: s.t, from: vec![Source::Cash, Source::Running], ..f });
                } else if self.every_elim {
                    self.clash(h.1, format!("{} has the cashout {} had and never got the money for stealing it", h.0, c.held[j - 1].0));
                } else {
                    self.facts.push(f);
                }
            }
        }
        steps.retain(|s| s.pieces > 0);
        steps.sort_by_key(|s| s.t);
        steps
    }

    /// Whose elims the pieces are: the feed's lines first, then the vaults; the
    /// rest is one enemy team against another.
    fn count(&mut self, m: &Match, steps: &mut [Step], wiped: &[Wiped]) {
        let boards = board_totals(m);
        // Your own vaults have a pop-up.
        for o in own_vaults(m) {
            if let Some(s) = steps.iter_mut().filter(|s| s.team == OWN_SLOT && s.thousand == Thousand::Open && (s.t - o).abs() <= RUN_MS).min_by_key(|s| (s.t - o).abs()) {
                s.pieces -= VAULT / ELIM;
                s.thousand = Thousand::Vault;
            }
        }
        let teams: Vec<String> = m.cash.teams.iter().map(|t| t.team.clone()).collect();
        let mut gone: Vec<usize> = Vec::new();
        for team in &teams {
            let units: Vec<(i64, usize)> = steps.iter().enumerate().filter(|(_, s)| s.team == *team).flat_map(|(i, s)| (0..s.pieces).map(move |_| (s.t, i))).collect();
            let lines: Vec<usize> = (0..self.facts.len()).filter(|&i| self.facts[i].what == What::Elim && self.facts[i].team_is(team)).collect();
            let got = pair(&lines.iter().map(|&i| self.facts[i].t_ms).collect::<Vec<_>>(), &units.iter().map(|u| u.0).collect::<Vec<_>>());
            // Taken down twice without being back in between: one line read twice.
            let twice = |i: usize| {
                let f = &self.facts[lines[i]];
                let on = |x: &Fact| x.on == f.on && x.t_ms > f.t_ms - ALONE_MS && x.t_ms <= f.t_ms;
                let mut last = self.facts.iter().enumerate().filter(|(j, x)| *j != lines[i] && on(x) && matches!(x.what, What::Elim | What::Revive));
                f.on.is_some() && last.next_back().is_some_and(|(_, x)| x.what == What::Elim && x.team == f.team)
            };
            let double: Vec<usize> = (0..lines.len()).filter(|&i| got[i].is_none() && twice(i)).collect();
            // The list or the feed hidden meanwhile (a replay, the scoreboard): the
            // money is in the team's next step then, or came some seconds before.
            let mut got = got;
            for i in (0..lines.len()).filter(|&i| got[i].is_none() && !double.contains(&i)).collect::<Vec<_>>() {
                let t = self.facts[lines[i]].t_ms;
                let next = steps.iter().filter(|s| s.team == *team && s.t > t).map(|s| s.t).min();
                let may = |u: &(i64, usize)| Some(u.0) == next && u.0 - t <= HIDDEN_MS || (0..=REPLAY_MS).contains(&(t - u.0));
                got[i] = (0..units.len()).find(|&u| may(&units[u]) && !got.contains(&Some(u)));
            }
            for (i, (&l, u)) in lines.iter().zip(got).enumerate() {
                if double.contains(&i) {
                    let (t, on) = (self.facts[l].t_ms, self.facts[l].on.clone().unwrap_or_default());
                    self.clash(t, format!("{on} goes down again while down, and {team} got no $500 for it: one line, read twice"));
                    gone.push(l);
                } else if let Some(u) = u {
                    self.facts[l].t_ms = self.facts[l].t_ms.min(units[u].0);
                    self.facts[l].also(Source::Cash);
                    steps[units[u].1].pieces -= 1;
                } else {
                    let (t, by) = (self.facts[l].t_ms, self.facts[l].by.clone().unwrap_or_default());
                    self.clash(t, format!("{by}'s elim is in the feed and {team} didn't get $500 for it"));
                }
            }
        }
        gone.sort_unstable();
        for l in gone.into_iter().rev() {
            self.facts.remove(l);
        }
        // $500 can't be part of a vault: with one of two in the feed the other is an elim too.
        steps.iter_mut().filter(|s| s.pieces < 2 && s.thousand == Thousand::Open).for_each(|s| s.thousand = Thousand::No);
        self.settle_vaults(m, steps, &boards);

        let mut left: Vec<Fact> = Vec::new();
        for s in steps.iter() {
            let what = match s.thousand {
                Thousand::Vault if s.team != OWN_SLOT => Some(What::Vault),
                Thousand::Open => Some(What::VaultOrTwoElims),
                _ => None,
            };
            left.extend(what.map(|w| Fact::new(s.t, w, Some(&s.team), Source::Cash)));
            let elims = s.pieces - if s.thousand == Thousand::Open { 2 } else { 0 };
            left.extend((0..elims).map(|_| Fact::new(s.t, What::Elim, Some(&s.team), Source::Cash)));
            if s.team == OWN_SLOT && elims > 0 {
                self.clash(s.t, "your team got $500 and no elim of it is in the feed");
            }
        }
        // Whom they were on. No line, so not on yours. The last elim of a wiped
        // team, where only one can be it:
        for w in wiped.iter().filter(|w| w.team != OWN_SLOT) {
            let then = |f: &Fact| f.what == What::Elim && LAST_MS.contains(&(f.t_ms - w.t));
            if self.facts.iter().any(|f| then(f) && f.on_is(&w.team)) {
                continue;
            }
            let mut may = left.iter_mut().filter(|f| then(f) && !f.team_is(&w.team) && !f.team_is(OWN_SLOT) && f.on_team.is_none());
            if let (Some(f), None) = (may.next(), may.next()) {
                f.on_team = Some(w.team.clone());
                f.also(Source::Countdown);
            }
        }
        self.by_deaths(&boards, &mut left);
        self.facts.extend(left);
        self.check_boards(&boards);
    }

    /// $1,000 at once: a vault, or two elims? The scoreboard's elims say how many
    /// of a team's were elims; and no cashout starts without a vault opened before.
    fn settle_vaults(&mut self, m: &Match, steps: &mut [Step], boards: &[Look]) {
        for tc in &m.cash.teams {
            let team = &tc.team;
            let told: Vec<i64> = self.facts.iter().filter(|f| f.what == What::Elim && f.team_is(team)).map(|f| f.t_ms).collect();
            let open: Vec<usize> = (0..steps.len()).filter(|&i| steps[i].team == *team && steps[i].thousand == Thousand::Open).collect();
            // (when, how many pairs of elims the open ones before it are)
            let mut looks: Vec<(i64, i64)> = Vec::new();
            for (t, by) in boards {
                let mine = || steps.iter().filter(|s| s.team == *team);
                let near = |x: i64| (x - t).abs() <= BOARD_MS;
                if let Some((elims, _)) = by.get(team).filter(|_| !mine().any(|s| near(s.t)) && !told.iter().any(|x| near(*x))) {
                    let sure = told.iter().filter(|x| *x < t).count() as i64 + mine().filter(|s| s.t < *t).map(|s| s.pieces - if s.thousand == Thousand::Open { 2 } else { 0 }).sum::<i64>();
                    looks.push((*t, elims - sure));
                }
            }
            // Of all ways, those most looks agree with; what they all say is known.
            if open.is_empty() || open.len() > 12 {
                continue;
            }
            let fits = |way: usize| looks.iter().filter(|(t, two)| 2 * open.iter().enumerate().filter(|(k, i)| way >> k & 1 == 1 && steps[**i].t < *t).count() as i64 == *two).count();
            let all: Vec<usize> = (0..1usize << open.len()).map(fits).collect();
            let best = *all.iter().max().unwrap_or(&0);
            let ways: Vec<usize> = (0..all.len()).filter(|w| all[*w] == best).collect();
            for (k, i) in open.into_iter().enumerate() {
                let s = &mut steps[i];
                match ways.iter().filter(|w| **w >> k & 1 == 1).count() {
                    0 => (s.pieces, s.thousand) = (s.pieces - 2, Thousand::Vault),
                    n if n == ways.len() => s.thousand = Thousand::No,
                    _ => {}
                }
            }
        }
        // Counted from the round's first dollar on, and with every start seen.
        if m.cash.teams.iter().any(|t| t.at.first().is_none_or(|a| a.cash > FIRST)) || self.cashouts.iter().any(|c| c.started_by.is_none()) {
            return;
        }
        let mut starts: Vec<i64> = self.cashouts.iter().map(|c| c.held[0].1).collect();
        starts.sort_unstable();
        for (k, &t) in starts.iter().enumerate() {
            let sure = own_vaults(m).filter(|&o| o < t).count() + steps.iter().filter(|s| s.thousand == Thousand::Vault && s.team != OWN_SLOT && s.t < t).count();
            let open: Vec<&mut Step> = steps.iter_mut().filter(|s| s.thousand == Thousand::Open && s.t < t).collect();
            if sure + open.len() == k + 1 {
                open.into_iter().for_each(|s| (s.pieces, s.thousand) = (s.pieces - 2, Thousand::Vault));
            }
        }
    }

    /// Whom the elims between enemies were on, by the scoreboard's deaths: a team
    /// that lost nobody more than is told already between two looks wasn't it.
    fn by_deaths(&self, boards: &[Look], left: &mut [Fact]) {
        let enemies = ["orange", "pink", "purple"];
        for i in 0..left.len() {
            let f = &left[i];
            if f.what != What::Elim || f.on_team.is_some() || f.team_is(OWN_SLOT) {
                continue;
            }
            let all = || self.facts.iter().chain(left.iter()).filter(|x| x.what == What::Elim);
            let could = |y: &str| {
                // Not looked at just when somebody of theirs may have gone down.
                let quiet = |b: i64| !all().any(|x| (x.on_team.is_none() || x.on_is(y)) && (x.t_ms - b).abs() <= BOARD_MS);
                let deaths = |b: &Look| b.1.get(y).filter(|_| quiet(b.0)).map(|x| (b.0, x.1));
                let before = boards.iter().rev().filter(|b| b.0 < f.t_ms).find_map(deaths).unwrap_or((self.from_ms, 0));
                let Some(after) = boards.iter().filter(|b| b.0 > f.t_ms).find_map(deaths) else { return true };
                let told = all().filter(|x| x.on_is(y) && x.t_ms > before.0 && x.t_ms < after.0).count() as i64;
                after.1 - before.1 > told
            };
            let mut may = enemies.into_iter().filter(|y| !f.team_is(y) && could(y));
            if let (Some(one), None) = (may.next(), may.next()) {
                left[i].on_team = Some(one.into());
                left[i].also(Source::Board);
            }
        }
    }

    /// Every team's elims so far against the scoreboard's.
    fn check_boards(&mut self, boards: &[Look]) {
        for (t, by) in boards {
            for (team, (elims, _)) in by {
                let mine = |f: &&Fact| f.team_is(team) && matches!(f.what, What::Elim | What::VaultOrTwoElims);
                if self.facts.iter().filter(mine).any(|f| (f.t_ms - t).abs() <= BOARD_MS) {
                    continue;
                }
                let before = |w: What| self.facts.iter().filter(mine).filter(|f| f.what == w && f.t_ms < *t).count() as i64;
                let (sure, open) = (before(What::Elim), before(What::VaultOrTwoElims));
                self.board_looks += 1;
                if (sure..=sure + 2 * open).contains(elims) {
                    self.board_ok += 1;
                } else {
                    self.clash(*t, format!("the scoreboard has {elims} elims for {team}, counted here {sure}"));
                }
            }
        }
    }

    /// Your own team's vaults, starts, steals and payouts have pop-ups too: who of
    /// you it was.
    fn own_money(&mut self, m: &Match) {
        let me = Some(m.lobby.me().to_string()).filter(|n| !n.is_empty());
        for o in m.objectives.iter().filter(|o| matches!(o.who, Who::You | Who::Teammate | Who::Team)) {
            let what = match o.kind {
                ObjectiveKind::VaultOpened => What::Vault,
                ObjectiveKind::CashoutStarted => What::Start,
                ObjectiveKind::CashoutStolen => What::Steal,
                ObjectiveKind::CashoutComplete => What::Paid,
                ObjectiveKind::CashoutDefended => What::Held,
            };
            let by = me.clone().filter(|_| o.who == Who::You);
            let same = |f: &&mut Fact| f.what == what && f.team_is(OWN_SLOT) && !f.from.contains(&Source::Popup) && (f.t_ms - o.t_ms).abs() <= RUN_MS;
            if let Some(f) = self.facts.iter_mut().filter(same).min_by_key(|f| (f.t_ms - o.t_ms).abs()) {
                f.also(Source::Popup);
                f.t_ms = f.t_ms.min(o.t_ms);
                f.by = f.by.take().or(by);
                continue;
            }
            if !o.sure {
                continue;
            }
            let mut f = Fact::new(o.t_ms, what, Some(OWN_SLOT), if what == What::Held { Source::Running } else { Source::Popup });
            (f.by, f.cash) = (by, o.cash);
            if what != What::Vault {
                // Yours until the next one has it. What is kept was there before.
                let early = if what == What::Held { 0 } else { RUN_MS };
                let had = |c: &Cashout| {
                    let next = c.held.iter().skip(1).map(|h| Some(h.1)).chain([c.paid_ms]);
                    c.held.iter().zip(next).any(|(h, next)| h.0 == OWN_SLOT && (h.1 - early..=next.unwrap_or(h.2).max(h.2 + PAID_MS)).contains(&o.t_ms))
                };
                let of: Vec<(usize, &Cashout)> = self.cashouts.iter().enumerate().filter(|(_, c)| had(c)).collect();
                // Two boxes in one cashout are one.
                if let Some((i, _)) = of.first().filter(|(_, c)| of[1..].iter().all(|(_, o)| together(c, o))) {
                    (f.cashout, f.cash) = (Some(*i), Some(of.iter().map(|(_, c)| c.cash).sum()));
                }
                if of.is_empty() && what == What::Held && !m.cash.teams.is_empty() {
                    self.clash(o.t_ms, "your team is said to keep a cashout, and the money list has none of yours");
                    continue;
                }
            }
            self.facts.push(f);
        }
    }

    fn told_wipes(&mut self, wiped: Vec<Wiped>) {
        for w in wiped {
            let mut f = Fact::new(w.t, What::Wipe, w.by.as_deref(), w.from[0]);
            w.from.iter().for_each(|s| f.also(*s));
            (f.on_team, f.back_ms) = (Some(w.team.clone()), w.back);
            f.did.extend(w.cost.filter(|c| *c > 0).map(|cash| Did::Cost { cash }));
            if f.team.is_none() {
                let mut last = self.facts.iter().filter(|x| x.what == What::Elim && x.on_is(&w.team) && LAST_MS.contains(&(x.t_ms - w.t)));
                f.team = last.next().filter(|a| last.all(|b| b.team == a.team)).and_then(|a| a.team.clone());
            }
            self.facts.push(f);
        }
    }

    /// The list is only read where it stands still, seconds after it changed: what
    /// changed it tells when.
    fn all_standings(&mut self, m: &Match) {
        let of = |f: &Fact, team: &str| match f.what {
            What::Elim | What::Vault | What::VaultOrTwoElims | What::Start | What::Paid => f.team_is(team),
            What::Steal => f.team_is(team) || f.on_is(team),
            What::Wipe => f.on_is(team),
            _ => false,
        };
        let when = |x: &crate::cashpanel::TeamCash, i: usize| {
            let since = i.checked_sub(1).map_or(i64::MIN, |p| x.at[p].t_ms).max(x.at[i].t_ms - RUN_MS);
            self.facts.iter().filter(|f| of(f, &x.team) && f.t_ms > since && f.t_ms <= x.at[i].t_ms).map(|f| f.t_ms).max().unwrap_or(x.at[i].t_ms)
        };
        let lists: Vec<(&str, Vec<(i64, i64, i64)>)> = m.cash.teams.iter().map(|x| (x.team.as_str(), x.at.iter().enumerate().map(|(i, a)| (when(x, i), a.cash, a.running.unwrap_or(0))).collect())).collect();
        let mut times: Vec<i64> = lists.iter().flat_map(|x| x.1.iter().map(|a| a.0)).collect();
        times.sort_unstable();
        times.dedup();
        for t in times {
            let now = |x: &(&str, Vec<(i64, i64, i64)>)| x.1.iter().rev().find(|a| a.0 <= t).map(|a| (x.0.to_string(), a.1, a.2));
            if let Some(mut teams) = lists.iter().map(now).collect::<Option<Vec<_>>>() {
                teams.sort_by_key(|x| -(x.1 + x.2));
                self.standings.push(Standing { t_ms: t, teams });
            }
        }
    }

    /// How an event moved your team on the list: the list before it with nothing
    /// but that changed, and the game's own list after it says the same.
    fn moved(&self, f: &Fact) -> Option<Did> {
        // Before a steal the other one still had it.
        let had = |s: &Standing| f.what != What::Steal || s.teams.iter().any(|x| Some(&x.0) == f.on_team.as_ref() && Some(x.2) >= f.cash);
        let i = self.standings.iter().rposition(|s| s.t_ms <= f.t_ms - SETTLED_MS && had(s))?;
        if self.standings.get(i + 1).is_some_and(|s| s.t_ms < f.t_ms - RUN_MS) {
            return None;
        }
        let before = &self.standings[i].teams;
        let mut after = before.clone();
        let mut add = |team: &Option<String>, cash: i64, running: i64| {
            after.iter_mut().filter(|x| Some(&x.0) == team.as_ref()).for_each(|x| (x.1, x.2) = (x.1 + cash, x.2 + running));
        };
        match f.what {
            What::Start if f.on_team.is_none() => add(&f.team, start_pays(self.cashouts[f.cashout?].cash), f.cash?),
            What::Steal => {
                add(&f.team, STEAL, f.cash?);
                add(&f.on_team, 0, -f.cash?);
            }
            What::Wipe => add(&f.on_team, -f.did.iter().find_map(|d| if let Did::Cost { cash } = d { Some(*cash) } else { None })?, 0),
            _ => return None,
        }
        let (from, to) = (place_in(before)?, place_in(&after)?);
        let list = &self.standings.iter().rev().find(|s| s.t_ms <= f.t_ms + SETTLED_MS)?.teams;
        // Money of yours read in one with it was there before, or came with it: you
        // stood in the same place either way.
        let own = |x: &[(String, i64, i64)]| x.iter().find(|x| x.0 == OWN_SLOT).map(|x| (x.1, x.2));
        let (was, had, now) = (own(before)?, own(&after)?, own(list)?);
        let mut richer = before.clone();
        richer.iter_mut().filter(|x| x.0 == OWN_SLOT).for_each(|x| (x.1, x.2) = (was.0 + now.0 - had.0, was.1 + now.1 - had.1));
        (from != to && place_in(list) == Some(to) && place_in(&richer) == Some(from)).then_some(Did::Place { from, to })
    }

    /// How many of a team were up: at least, at most.
    pub fn up(&self, team: &str, t: i64) -> (usize, usize) {
        let all: Vec<State> = self.lives.iter().filter(|l| l.team == team).map(|l| l.at(t)).collect();
        (all.iter().filter(|s| **s == State::Up).count(), all.iter().filter(|s| **s != State::Down).count())
    }

    /// The cashouts your team had, in that order. Two boxes in one are one: they
    /// are stolen and paid together. One whose end wasn't seen is left out.
    pub fn had(&self, eyes: &Eyes) -> Vec<Had> {
        let own = |c: &Cashout| c.held.iter().position(|h| h.0 == OWN_SLOT);
        let mut one: Vec<(i64, Vec<usize>)> = Vec::new();
        for (i, c) in self.cashouts.iter().enumerate() {
            let Some(j) = own(c) else { continue };
            match one.iter_mut().find(|x| together(&self.cashouts[x.1[0]], c)) {
                Some(x) => *x = (x.0.min(c.held[j].1), [&x.1[..], &[i]].concat()),
                None => one.push((c.held[j].1, vec![i])),
            }
        }
        one.sort_by_key(|x| x.0);
        let end = |of: &Vec<usize>| {
            let c = &self.cashouts[of[0]];
            let last = c.held.iter().rposition(|h| h.0 == OWN_SLOT)?;
            let Some(next) = c.held.get(last + 1) else { return c.paid_ms.map(|_| Had { kept: true, stood: None }) };
            let steal = self.facts.iter().rfind(|f| f.what == What::Steal && f.on_is(OWN_SLOT) && f.cashout.is_some_and(|i| of.contains(&i)));
            Some(Had { kept: false, stood: eyes.stood(self, steal.map_or(next.1, |f| f.t_ms)) })
        };
        one.iter().filter_map(|x| end(&x.1)).collect()
    }

    fn lives(&mut self, m: &Match, letters: bool) {
        // An elim of one enemy team on another shows nowhere.
        let hidden = m.lobby.teams.len() > 2 && !self.every_elim;
        let mut out = Vec::new();
        for p in m.lobby.players.iter().filter(|p| (p.confirmed || p.is_player) && p.left_ms.is_none() && p.joined_ms.is_none()) {
            let Some(team) = p.team.clone() else { continue };
            if is_own(&p.team) && !p.is_player && !m.lobby.mates().any(|x| x.name == p.name) {
                continue;
            }
            let is = if is_own(&p.team) { self.own_life(m, &p.name, p.is_player) } else { self.enemy_life(m, &p.name, &team, hidden, letters) };
            out.push(Life { player: p.name.clone(), team, is });
        }
        self.lives = out;
    }

    /// How long whoever went down then was away at least, without a revive or a
    /// wipe.
    fn token_ms(&self, m: &Match, t: i64) -> i64 {
        let running = |c: &Cashout| {
            let to = |j: usize| c.held.get(j + 1).map_or(c.paid_ms.unwrap_or(c.held[j].2), |n| n.1);
            c.held.iter().enumerate().any(|(j, h)| h.0 == OWN_SLOT && h.1 - WIPE_MS <= t && t < to(j) + WIPE_MS)
        };
        match m.lobby.teams.len() {
            2 if self.cashouts.is_empty() => TOKEN_TDM_MS,
            3 => TOKEN_TEAM_MS,
            4 if self.cashouts.iter().any(running) => TOKEN_OWNER_MS,
            _ => TOKEN_MS,
        }
    }

    /// You and your teammates: every death has its line, and the bars say when
    /// it was and when they were back. A teammate's isn't there while yours
    /// isn't: from when a token can have brought him back it's not known then.
    fn own_life(&mut self, m: &Match, name: &str, me: bool) -> Vec<(i64, State)> {
        let h = &m.health;
        let of = Self::bar(m, name, me);
        let bar = of.clone().unwrap_or_default();
        let is = |w: &Option<String>| w.as_deref() == Some(name);
        let deaths: Vec<i64> = self.facts.iter().filter(|f| matches!(f.what, What::Elim | What::Fell) && is(&f.on)).map(|f| f.t_ms).collect();
        let mut out = vec![(self.from_ms, State::Up)];
        for (i, &d) in deaths.iter().enumerate() {
            let next = deaths.get(i + 1).copied().unwrap_or(self.to_ms);
            let dark = bar.iter().filter(|x| x.1 < 0 && (d - BAR_BEFORE_MS..=d + BAR_AFTER_MS).contains(&x.0)).min_by_key(|x| (x.0 - (d - LINE_MS)).abs());
            let from = dark.map_or(d - LINE_MS, |x| x.0).max(out.last().map_or(i64::MIN, |x| x.0 + 1));
            let revived = self.facts.iter().find(|f| f.what == What::Revive && is(&f.on) && f.t_ms >= d && f.t_ms < next).map(|f| f.t_ms);
            let wipe = self.facts.iter().find(|f| f.what == What::Wipe && f.on_is(OWN_SLOT) && f.t_ms >= d - WIPE_MS && f.t_ms < revived.unwrap_or(next));
            let all_down = wipe.map(|f| f.t_ms);
            // Without a countdown read: as long as it lasts at most.
            let respawn = wipe.map(|f| f.back_ms.unwrap_or(f.t_ms + TEAM_RESPAWN_MS)).filter(|b| *b < next);
            let wipe = wipe.and_then(|f| f.back_ms);
            // The bar is there again, and stays.
            let stays = |j: usize, t: i64| bar[j + 1..].iter().find(|y| y.1 < 0).is_none_or(|y| y.0 - t >= BAR_BACK_MS);
            let again = bar.iter().enumerate().find(|(j, x)| x.1 >= 0 && x.0 > from + BAR_BACK_MS && x.0 < next && stays(*j, x.0)).map(|x| x.1.0);
            // Somebody who revives is up.
            let does = self.facts.iter().find(|f| f.what == What::Revive && is(&f.by) && f.t_ms > d + TRADE_MS && f.t_ms < next).map(|f| f.t_ms);
            if let (Some(b), Some(w)) = (again, wipe) {
                if b < w - 3_000 {
                    self.clash(b, format!("{name}'s health bar is there while the whole team was down"));
                }
            }
            out.push((from, State::Down));
            // The revive's line comes up a second or more after it, and he can do
            // something long after he is back: only his bar tells it better than a wipe.
            let back = [again, revived, does, respawn.filter(|_| again.is_none())].into_iter().flatten().min().or(respawn);
            if !me {
                let sure = d + self.token_ms(m, d);
                let unseen = |t: i64| of.is_none() || h.own.iter().rev().find(|x| h.from_ms + x.0 as i64 * 100 <= t).is_none_or(|x| x.1 < 0);
                let dark = std::iter::once(sure).chain(h.own.iter().map(|x| h.from_ms + x.0 as i64 * 100).filter(|t| *t > sure)).find(|t| unseen(*t));
                // Back by a token, he can have gone down with the rest much later: a
                // wipe tells of him from then on, not before.
                let all_down = all_down.filter(|w| back.is_none_or(|b| *w < b));
                if let Some(t) = dark.filter(|t| *t < all_down.or(back).unwrap_or(next)) {
                    out.push((t.max(from + 1), State::Unknown));
                    out.extend(all_down.map(|w| (w, State::Down)));
                }
            }
            match back {
                Some(b) if b < self.to_ms => out.push((b.max(out.last().map_or(b, |x| x.0 + 1)), State::Up)),
                // He went down again, so he was up in between: since when isn't known.
                None if i + 1 < deaths.len() => {
                    if let Some(&(t, State::Down)) = out.last() {
                        out.push((t + 1_000, State::Unknown));
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// An enemy: down as he is taken down and while his whole team is, up when he
    /// takes somebody down or has his letter on the scoreboard (the dead have a
    /// skull), and as long as nobody of his can have gone down since. Their
    /// revives show nowhere, so soon after an elim it isn't known any more.
    fn enemy_life(&mut self, m: &Match, name: &str, team: &str, hidden: bool, letters: bool) -> Vec<(i64, State)> {
        let is = |w: &Option<String>| w.as_deref() == Some(name);
        // An elim that may have been on him.
        let maybe = |f: &Fact| !f.team_is(team) && (f.what == What::VaultOrTwoElims || f.what == What::Elim && (f.on_team.is_none() || f.on_is(team) && f.on.is_none()));
        let alias = m.lobby.players.iter().find(|p| p.name == name);
        let his = |row: &str| alias.is_some_and(|p| std::iter::once(&p.name).chain(&p.aliases).any(|a| a.eq_ignore_ascii_case(row)));
        let mut looks: Vec<i64> = m.roster_reads.iter().filter(|r| letters && r.rows.iter().any(|x| x.build.is_some() && !x.own && his(&x.name))).map(|r| r.t_ms).collect();
        looks.sort_unstable_by_key(|t| -t);
        let up = |out: &mut Vec<(i64, State)>, t: i64| {
            push(out, t, State::Up);
            if hidden {
                push(out, t + 1_000, State::Unknown);
            }
        };
        let mut out = Vec::new();
        up(&mut out, self.from_ms);
        // All of them down until then.
        let mut held = i64::MIN;
        let mut fell = i64::MIN;
        let mut clashes = Vec::new();
        for (i, f) in self.facts.iter().enumerate() {
            let t = f.t_ms;
            while let Some(l) = looks.pop_if(|l| *l < t) {
                if l > held {
                    up(&mut out, l);
                }
            }
            if f.what == What::Wipe && f.on_is(team) {
                push(&mut out, t, State::Down);
                held = f.back_ms.unwrap_or(t + 1_000);
                match f.back_ms {
                    Some(b) => up(&mut out, b),
                    None => push(&mut out, held, State::Unknown),
                }
            } else if f.what == What::Elim && is(&f.on) && f.on_is(team) {
                if t <= held {
                    // The last seconds of the countdown are a second or two off.
                    if t < held - 3_000 && out.iter().rev().find(|x| x.1 == State::Down).is_some_and(|x| t > x.0 + WIPE_MS) {
                        clashes.push((t, format!("{name} goes down while all of {team} are down")));
                    }
                    continue;
                }
                push(&mut out, t, State::Down);
                fell = t;
                // Down until the wipe that follows, if he can't have gone down twice.
                let wipe = self.facts[i..].iter().find(|w| w.what == What::Wipe && w.on_is(team) && w.t_ms - t <= 40_000).map(|w| w.t_ms);
                let once = !hidden && wipe.is_some_and(|w| !self.facts[i + 1..].iter().take_while(|x| x.t_ms <= w + SAME_MS).any(|x| maybe(x) || x.what == What::Elim && (is(&x.on) || is(&x.by) && x.t_ms > t + SAME_MS)));
                if !once {
                    push(&mut out, t + 1_000, State::Unknown);
                }
            } else if t > held && f.what == What::Elim && is(&f.by) && f.team_is(team) && t > fell.saturating_add(TRADE_MS) {
                up(&mut out, t);
            } else if t > held && maybe(f) && out.last().is_some_and(|x| x.1 == State::Up) {
                push(&mut out, t - 1_000, State::Unknown);
            }
        }
        clashes.into_iter().for_each(|(t, w)| self.clash(t, w));
        out
    }

    /// What the events did: your place, who went through or won by it, and what a
    /// wipe made possible.
    fn changed(&mut self, m: &Match) {
        let down: Vec<(i64, i64, String)> = self.facts.iter().filter(|f| f.what == What::Wipe).filter_map(|f| Some((f.t_ms, f.back_ms?, f.on_team.clone()?))).collect();
        for i in 0..self.facts.len() {
            let f = &self.facts[i];
            let mut did = Vec::new();
            did.extend(self.moved(f));
            if f.what == What::Steal && down.iter().any(|d| f.on_is(&d.2) && d.0 <= f.t_ms && f.t_ms <= d.1) {
                did.push(Did::WhileDown);
            }
            if let (What::Wipe, Some(back), Some(by)) = (f.what, f.back_ms, &f.team) {
                let paid = self.facts.iter().filter(|p| p.what == What::Paid && p.team_is(by) && (f.t_ms..=back).contains(&p.t_ms));
                did.extend(paid.filter_map(|p| p.cashout).map(|cashout| Did::Covered { cashout }));
            }
            if f.what == What::Paid {
                did.extend(self.decided(m, f));
            }
            self.facts[i].did.extend(did);
        }
    }

    /// The cash each team ended on, most first, and whether you got through or won
    /// with it. None: it isn't known, or the result says something else.
    fn result(&self, m: &Match) -> Option<(bool, Vec<(String, i64)>)> {
        let list = self.standings.last()?;
        // Money that was still running on the last list: who got it says a
        // scoreboard opened after it, or nothing does.
        let board = |t: &str| m.roster_reads.iter().filter(|r| r.t_ms > list.t_ms).flat_map(|r| &r.teams).filter(|x| x.rgb.and_then(slot_for) == Some(t)).filter_map(|x| x.cash).next_back();
        let mut last = Vec::new();
        for (team, cash, running) in &list.teams {
            let has = if *running == 0 { *cash } else { board(team).filter(|c| *c >= cash + running)? };
            last.push((team.clone(), has));
        }
        last.sort_by_key(|x| -x.1);
        let ok = match (m.end_kind?, last.len()) {
            (EndKind::Advance, 4) | (EndKind::Victory, 2 | 3) => true,
            (EndKind::Out, 2..=4) => false,
            _ => return None,
        };
        (on_top(&last, OWN_SLOT)? == ok).then_some((ok, last))
    }

    /// Why you got through, won or went out. None when that isn't sure: without
    /// the money list from the start of the round to its end.
    pub fn why(&self, m: &Match) -> Option<Why> {
        let end = m.ended_ms?;
        let whole = m.cash.teams.iter().all(|t| t.at.first().is_some_and(|a| a.cash <= FIRST) && end - t.seen_ms <= HIDDEN_MS);
        let (ok, last) = self.result(m).filter(|_| whole)?;
        let n = places(&last);
        let own = last.iter().find(|x| x.0 == OWN_SLOT)?.1;
        let other = last.get(if ok { n } else { n - 1 })?;
        let cash = (own - other.1).abs();
        let team = if ok { OWN_SLOT } else { other.0.as_str() };
        let did = if n == 1 { Did::Won } else { Did::Through };
        let paid = self.facts.iter().rev().find(|f| f.what == What::Paid && f.team_is(team) && f.did.contains(&did));
        let paid = match paid {
            Some(f) => {
                let held = &self.cashouts[f.cashout?].held;
                let (last, from) = held.split_last().filter(|h| h.0.0 == team)?;
                let stolen_from = from.last().map(|h| h.0.clone());
                // The first one seen with it may have taken it while the list was
                // hidden, and another team's box may be in the sum.
                let c = &self.cashouts[f.cashout?];
                let started = stolen_from.is_none() && c.started_by.as_deref() == Some(team) && f.cash == Some(c.cash);
                Some(Paid { cash: f.cash?, t_ms: if started || stolen_from.is_some() { last.1 } else { f.t_ms }, started, stolen_from })
            }
            // That it took none is only sure when every payout of yours is known.
            None if ok => {
                let at = &m.cash.teams.iter().find(|t| t.team == OWN_SLOT)?.at;
                let known = |t: i64| self.facts.iter().any(|f| f.what == What::Paid && f.team_is(OWN_SLOT) && (f.t_ms - t).abs() <= RUN_MS);
                // Level without one of them, or one only its pop-up told (which cashout
                // it was isn't known): nobody knows how that had ended.
                let open = |f: &Fact| f.what == What::Paid && f.team_is(OWN_SLOT) && self.without(m, f).is_none_or(|w| w.first().is_some_and(|x| x.is_none()));
                if n == 1 || self.facts.iter().any(open) || at.windows(2).any(|w| w[1].cash - w[0].cash >= CASHOUT && !known(w[1].t_ms)) {
                    return None;
                }
                None
            }
            None => None,
        };
        (cash > 0).then(|| Why { team: other.0.clone(), cash, paid })
    }

    /// Whether a payout's team had still got through or won without it, for each
    /// place the money had gone instead (nobody first, unless it was stolen).
    /// None of them: level.
    fn without(&self, m: &Match, f: &Fact) -> Option<Vec<Option<bool>>> {
        let (team, cash, c) = (f.team.as_deref()?, f.cash?, f.cashout?);
        let last = &self.result(m)?.1;
        // A wipe after it took its share of this money too.
        let after = self.facts.iter().filter(|w| w.what == What::Wipe && w.on_is(team) && w.t_ms > f.t_ms && w.did.iter().any(|d| matches!(d, Did::Cost { .. }))).count();
        let worth = (0..after).fold(cash, |c, _| wiped_to(c));
        // Stolen: without the steal it was the one's who had it.
        let held = &self.cashouts[c].held;
        let gone: Vec<Option<&str>> = match held.len() {
            1 => std::iter::once(None).chain(last.iter().filter(|x| x.0 != team).map(|x| Some(x.0.as_str()))).collect(),
            n => vec![Some(held[n - 2].0.as_str())],
        };
        let without = |to: &Option<&str>| {
            let all: Vec<(String, i64)> = last.iter().map(|x| (x.0.clone(), x.1 - if x.0 == team { worth } else { 0 } + if Some(x.0.as_str()) == *to { cash } else { 0 })).collect();
            on_top(&all, team)
        };
        Some(gone.iter().map(without).collect())
    }

    /// Whether a payout put its team through or made it win: the last standings
    /// without it, wherever the money had gone instead.
    fn decided(&self, m: &Match, f: &Fact) -> Option<Did> {
        let team = f.team.as_deref()?;
        let last = &self.result(m)?.1;
        let n = places(last);
        if !on_top(last, team)? {
            return None;
        }
        // In a final and in Quick Cash the match is over with the last payout, by
        // however much.
        if n == 1 && m.ended_ms? - f.t_ms <= HIDDEN_MS && !self.facts.iter().any(|x| x.what == What::Paid && x.t_ms > f.t_ms) {
            return Some(Did::Won);
        }
        // Level is not a win; it may be enough to get through.
        let lost = |x: Option<bool>| if n == 1 { x != Some(true) } else { x == Some(false) };
        self.without(m, f)?.into_iter().all(lost).then_some(if n == 1 { Did::Won } else { Did::Through })
    }
}

/// How many get through with so many teams, or win.
fn places(all: &[(String, i64)]) -> usize {
    if all.len() == 4 { 2 } else { 1 }
}

/// Whether a team is among those. None: level with one it matters against.
fn on_top(all: &[(String, i64)], team: &str) -> Option<bool> {
    let (n, has) = (places(all), all.iter().find(|x| x.0 == team)?.1);
    let (more, level) = (all.iter().filter(|x| x.1 > has).count(), all.iter().filter(|x| x.0 != team && x.1 == has).count());
    if more + level < n { Some(true) } else { Some(false).filter(|_| more >= n) }
}

/// Your team's place in one look at the list.
fn place_in(teams: &[(String, i64, i64)]) -> Option<usize> {
    let own = teams.iter().find(|x| x.0 == OWN_SLOT).map(|x| x.1 + x.2)?;
    (teams.iter().filter(|x| x.1 + x.2 == own).count() == 1).then(|| 1 + teams.iter().filter(|x| x.1 + x.2 > own).count())
}

/// From `t` on, unless something later is known already.
fn push(out: &mut Vec<(i64, State)>, t: i64, s: State) {
    let t = t.max(out.last().map_or(i64::MIN, |x| x.0));
    if out.last().is_none_or(|x| x.1 != s) {
        out.push((t, s));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::cashpanel::{CashAt, CashPanel, Down, Holder, TeamCash};
    use crate::lobby::{LobbyPlayer, LobbyTeam, default_colour};
    use crate::moments::tests::{event, game, revive, row, wipe};
    use crate::types::ScoreRow;

    /// A team's cash as it is read: (seconds, cash, running).
    pub(crate) type Cash<'a> = &'a [(i64, i64, i64)];
    pub(crate) const NONE: Cash = &[(1, 0, 0)];

    /// A knockout round, the teams in the order blue, orange, pink, purple.
    pub(crate) fn knockout(teams: [Cash; 4]) -> Session {
        let mut s = game();
        s.mode = Some("Tournament".into());
        let at = |x: Cash| x.iter().map(|&(t, cash, run)| CashAt { t_ms: t * 1_000, cash, running: Some(run).filter(|r| *r > 0) }).collect();
        let slots = [OWN_SLOT, "orange", "pink", "purple"];
        let there = |slot: &str| LobbyTeam { slot: slot.into(), rgb: default_colour(slot), own: slot == OWN_SLOT, name: None, cash: None, players: vec![], wipes: 0, kills: 0, deaths: 0 };
        s.matches[0].lobby.teams = slots.map(there).into();
        s.matches[0].cash = CashPanel { teams: slots.into_iter().zip(teams).map(|(team, x)| TeamCash { team: team.into(), at: at(x), seen_ms: 0, down: vec![] }).collect(), cashouts: vec![] };
        s
    }
    pub(crate) fn cashout(s: &mut Session, cash: i64, held: &[(&str, i64, i64)], paid: Option<i64>) {
        let holders = held.iter().map(|&(team, a, b)| Holder { team: team.into(), t_ms: a * 1_000, to_ms: b * 1_000 }).collect();
        s.matches[0].cash.cashouts.push(crate::cashpanel::Cashout { cash, holders, paid_ms: paid.map(|t| t * 1_000) });
    }
    pub(crate) fn down(s: &mut Session, team: &str, t: i64, back: i64) {
        s.matches[0].cash.teams.iter_mut().find(|x| x.team == team).unwrap().down.push(Down { t_ms: t * 1_000, back_ms: back * 1_000 });
    }
    /// The scoreboard at 1:00, with orange's elims on it.
    fn board(s: &mut Session, elims: i64) {
        let row = |name: &str, e: i64| serde_json::json!({ "name": name, "rgb": default_colour("orange"), "own": false, "stats": ScoreRow { elims: Some(e), deaths: Some(0), ..Default::default() } });
        let read = serde_json::json!({ "t_ms": 60_000, "rows": [row("a", elims), row("b", 0), row("c", 0)] });
        s.matches[0].roster_reads = vec![serde_json::from_value(read).unwrap()];
    }
    fn story(s: &Session) -> Story {
        Story::of(s, &s.matches[0])
    }
    /// What happened: second, what, who, on whom.
    fn told(st: &Story) -> Vec<String> {
        let line = |f: &Fact| format!("{} {:?} {}{}", f.t_ms / 1_000, f.what, f.team.as_deref().unwrap_or("?"), f.on_team.as_ref().map(|t| format!(">{t}")).unwrap_or_default());
        st.facts.iter().map(line).collect()
    }

    #[test]
    fn a_line_is_its_money_and_money_without_a_line_is_an_enemys_elim() {
        let mut s = knockout([&[(1, 0, 0), (21, 500, 0)], &[(1, 0, 0), (40, 500, 0)], NONE, NONE]);
        row(&mut s, 20_000, "Me", "P1");
        let st = story(&s);
        assert_eq!(told(&st), ["20 Elim blue>pink", "40 Elim orange"]);
        assert_eq!((&st.facts[0].from[..], &st.facts[1].from[..]), (&[Source::Feed, Source::Cash][..], &[Source::Cash][..]));
        assert!(st.clashes.is_empty());
        assert_eq!(unlined_elims(&s), []);
    }

    /// Skyway 2026-12-24 22:22, R2: DutmrLutd's elim, on screen for 0.6 s
    /// before the round's end took the feed away.
    #[test]
    fn your_teams_money_without_a_line_is_looked_at_closely() {
        let mut s = knockout([&[(1, 23_361, 0), (21, 23_861, 0)], NONE, NONE, NONE]);
        assert_eq!(unlined_elims(&s), [(0, 21_000)]);
        row(&mut s, 20_000, "Me", "P1");
        assert_eq!(unlined_elims(&s), []);
    }

    #[test]
    fn a_thousand_is_a_vault_or_two_elims_as_the_scoreboard_says() {
        let mut s = knockout([NONE, &[(1, 0, 0), (30, 1_000, 0)], NONE, NONE]);
        assert_eq!(told(&story(&s)), ["30 VaultOrTwoElims orange"]);
        board(&mut s, 0);
        assert_eq!(told(&story(&s)), ["30 Vault orange"]);
        board(&mut s, 2);
        assert_eq!(told(&story(&s)), ["30 Elim orange", "30 Elim orange"]);
        // More than the money says: something was missed, and it is told.
        board(&mut s, 3);
        let st = story(&s);
        assert_eq!((st.board_ok, st.board_looks, st.clashes.len()), (0, 1, 1));
    }

    #[test]
    fn a_steal_from_a_team_that_is_down_puts_you_through() {
        let mut s = knockout([
            &[(1, 0, 0), (200, 1_000, 8_000), (260, 9_000, 0)],
            &[(1, 0, 0), (100, 2_000, 8_000), (200, 2_000, 0)],
            &[(1, 0, 0), (50, 8_500, 0)],
            &[(1, 0, 0), (50, 2_500, 0)],
        ]);
        s.matches[0].end_kind = Some(EndKind::Advance);
        cashout(&mut s, 8_000, &[("orange", 100, 199), (OWN_SLOT, 200, 259)], Some(260));
        down(&mut s, "orange", 190, 216);
        let st = story(&s);
        let of = |w: What| st.facts.iter().find(|f| f.what == w).unwrap();
        assert_eq!((of(What::Start).team.as_deref(), st.cashouts[0].started_by.as_deref()), (Some("orange"), Some("orange")));
        assert_eq!(of(What::Steal).did, [Did::Place { from: 4, to: 1 }, Did::WhileDown]);
        assert_eq!(of(What::Paid).did, [Did::Through]);
    }

    /// Kept, and else whether all of you were down then.
    fn had(s: &Session) -> Vec<(bool, bool)> {
        story(s).had(&Eyes::of(s, &s.matches[0])).iter().map(|h| (h.kept, h.stood.is_some_and(|x| x.down == x.of))).collect()
    }

    /// Skyway 2026-12-05 17:29, R2: pink's box put into yours, stolen as one
    /// while all of you were down. Las Vegas 2026-12-05 13:50, R1: both stolen,
    /// won back and paid.
    #[test]
    fn two_boxes_in_one_cashout_are_one_you_had() {
        let mut s = knockout([&[(1, 0, 0), (100, 4_000, 18_000), (130, 4_000, 36_000), (200, 4_000, 0)], &[(1, 0, 0)], &[(1, 0, 0), (130, 4_000, 0)], &[(1, 0, 0), (200, 1_000, 36_000), (230, 37_000, 0)]]);
        for t in [100, 130] {
            cashout(&mut s, 18_000, &[(OWN_SLOT, t, 199), ("purple", 200, 229)], Some(230));
        }
        assert_eq!(had(&s), [(false, false)]);
        down(&mut s, OWN_SLOT, 190, 216);
        assert_eq!(had(&s), [(false, true)]);

        let mut s = knockout([&[(1, 0, 0)], NONE, NONE, NONE]);
        for t in [100, 130] {
            cashout(&mut s, 18_000, &[(OWN_SLOT, t, 179), ("orange", 180, 199), (OWN_SLOT, 200, 229)], Some(230));
        }
        assert_eq!(had(&s), [(true, false)]);
    }

    #[test]
    fn a_cashout_you_had_is_kept_or_stolen_for_good() {
        let mut s = knockout([&[(1, 0, 0)], NONE, NONE, NONE]);
        // Never yours.
        cashout(&mut s, 8_000, &[("orange", 10, 90)], Some(91));
        cashout(&mut s, 8_000, &[("pink", 20, 60), (OWN_SLOT, 61, 140)], Some(141));
        cashout(&mut s, 12_000, &[(OWN_SLOT, 40, 150), ("purple", 151, 160)], Some(161));
        // Yours to the end, and that it was paid wasn't seen.
        cashout(&mut s, 12_000, &[(OWN_SLOT, 300, 330)], None);
        assert_eq!(had(&s), [(false, false), (true, false)]);
        // No wipe is on the lists: your three deaths say it.
        for (who, t) in [("Me", 142), ("Ann", 143), ("Bob", 144)] {
            row(&mut s, t * 1_000, "P1", who);
        }
        assert_eq!(had(&s), [(false, true), (true, false)]);
    }

    #[test]
    fn your_own_elims_and_deaths_need_no_line() {
        let mut s = knockout([&[(1, 0, 0), (21, 500, 0)], &[(1, 0, 0), (100, 500, 0)], NONE, NONE]);
        event(&mut s, 20_000, EventKind::Elim, "P1");
        event(&mut s, 100_000, EventKind::Death, "O1");
        let st = story(&s);
        assert_eq!(told(&st), ["20 Elim blue>pink", "100 Elim orange>blue"]);
        assert!(st.clashes.is_empty());
        assert_eq!((st.up(OWN_SLOT, 50_000), st.up(OWN_SLOT, 101_000)), ((3, 3), (2, 2)));
    }

    #[test]
    fn a_final_is_won_by_the_steal_that_kept_it_open_and_by_the_last_payout() {
        let (own, orange): (Cash, Cash) = (&[(1, 0, 0), (250, 25_000, 0), (500, 50_000, 0)], &[(1, 0, 0), (100, 25_000, 0)]);
        let mut s = knockout([own, orange, NONE, NONE]);
        s.matches[0].cash.teams.truncate(2);
        s.matches[0].end_kind = Some(EndKind::Victory);
        cashout(&mut s, 25_000, &[("orange", 10, 99)], Some(100));
        cashout(&mut s, 25_000, &[("orange", 130, 199), (OWN_SLOT, 200, 249)], Some(250));
        cashout(&mut s, 25_000, &[(OWN_SLOT, 380, 499)], Some(500));
        let paid: Vec<_> = story(&s).facts.into_iter().filter(|f| f.what == What::Paid).map(|f| (f.t_ms / 1_000, f.did.contains(&Did::Won))).collect();
        assert_eq!(paid, [(100, false), (250, true), (500, true)]);
    }

    /// A round of 11 minutes, seen from start to end.
    fn whole(mut s: Session, end: EndKind) -> Session {
        (s.matches[0].ended_ms, s.matches[0].end_kind) = (Some(660_000), Some(end));
        s.matches[0].cash.teams.iter_mut().for_each(|t| t.seen_ms = 655_000);
        s
    }
    fn why(s: &Session) -> Option<Why> {
        whys(s).remove(0)
    }
    fn is(team: &str, cash: i64, paid: Option<(i64, i64, Option<&str>)>) -> Option<Why> {
        Some(Why { team: team.into(), cash, paid: paid.map(|(cash, t, from)| Paid { cash, t_ms: t * 1_000, started: false, stolen_from: from.map(Into::into) }) })
    }

    #[test]
    fn why_you_got_through_is_the_payout_or_that_it_took_none() {
        // Orange starts it, you take it: 9,000 against 8,500 and 2,500.
        let taken = || {
            let mut s = knockout([&[(1, 0, 0), (200, 1_000, 8_000), (260, 9_000, 0)], &[(1, 0, 0), (100, 2_000, 8_000), (200, 2_000, 0)], &[(1, 0, 0), (50, 500, 0), (90, 1_500, 0)], &[(1, 0, 0), (50, 1_000, 0), (300, 9_500, 0)]]);
            cashout(&mut s, 8_000, &[("orange", 100, 199), (OWN_SLOT, 200, 259)], Some(260));
            whole(s, EndKind::Advance)
        };
        assert_eq!(why(&taken()), is("orange", 7_000, Some((8_000, 200, Some("orange")))));
        // The recording began with money on the list; the list wasn't seen to the
        // end; you left before it; the list and the result don't agree.
        let not = |f: fn(&mut Match)| { let mut s = taken(); f(&mut s.matches[0]); why(&s) };
        assert_eq!(not(|m| m.cash.teams[2].at[0].cash = 5_000), None);
        assert_eq!(not(|m| m.cash.teams[2].seen_ms = 500_000), None);
        assert_eq!(not(|m| m.end_kind = None), None);
        assert_eq!(not(|m| m.end_kind = Some(EndKind::Out)), None);
        assert_eq!(not(|m| m.cash.teams.clear()), None);
        // Through by elims alone, and a payout that wasn't seen.
        let s = whole(knockout([&[(1, 0, 0), (30, 500, 0), (60, 1_000, 0)], &[(1, 0, 0), (40, 500, 0)], NONE, NONE]), EndKind::Advance);
        assert_eq!(why(&s), is("pink", 1_000, None));
        assert_eq!(why(&whole(knockout([&[(1, 0, 0), (60, 12_000, 0)], NONE, NONE, NONE]), EndKind::Advance)), None);
    }

    /// "Started" only when the money for it came in; else when it paid.
    #[test]
    fn why_says_who_started_it_only_when_that_is_sure() {
        let won = |first: Cash| {
            let mut s = knockout([first, &[(1, 0, 0), (40, 3_000, 0)], &[(1, 0, 0), (50, 2_500, 0)], NONE]);
            cashout(&mut s, 8_000, &[(OWN_SLOT, 200, 259)], Some(260));
            why(&whole(s, EndKind::Advance)).unwrap().paid.unwrap()
        };
        let sure = won(&[(1, 0, 0), (200, 2_000, 8_000), (260, 10_000, 0)]);
        assert_eq!((sure.started, sure.t_ms, sure.stolen_from), (true, 200_000, None));
        // Yours when the list was first seen again, with a steal's $1,000.
        let taken = won(&[(1, 0, 0), (200, 1_000, 8_000), (260, 9_000, 0)]);
        assert_eq!((taken.started, taken.t_ms), (false, 260_000));
    }

    /// Level with 3rd without it: neither "got you through" nor "you didn't need it".
    #[test]
    fn why_is_open_when_you_had_been_level() {
        let with = |third: i64| {
            let mut s = knockout([&[(1, 0, 0), (200, 1_000, 8_000), (260, 9_000, 0)], &[(1, 0, 0), (40, 12_000, 0)], NONE, NONE]);
            s.matches[0].cash.teams[2].at.push(serde_json::from_value(serde_json::json!({ "t_ms": 50_000, "cash": third })).unwrap());
            cashout(&mut s, 8_000, &[(OWN_SLOT, 200, 259)], Some(260));
            why(&whole(s, EndKind::Advance))
        };
        assert_eq!(with(1_000), None);
        assert_eq!(with(1_500).unwrap().paid.map(|p| p.cash), Some(8_000));
    }

    /// Your $8,000 put you through, and only its pop-up was read: that is not "you
    /// didn't need any single cashout".
    #[test]
    fn why_is_open_when_only_a_pop_up_told_a_payout() {
        let mut s = knockout([&[(1, 0, 0), (200, 1_000, 8_000), (260, 9_000, 0)], &[(1, 0, 0), (40, 12_000, 0)], &[(1, 0, 0), (50, 1_500, 0)], NONE]);
        s.matches[0].objectives.push(serde_json::from_value(serde_json::json!({ "t_ms": 260_000, "kind": "cashout_complete", "who": "team", "team": OWN_SLOT, "cash": 8_000, "sure": true })).unwrap());
        let mut s = whole(s, EndKind::Advance);
        assert!(story(&s).facts.iter().any(|f| f.what == What::Paid && f.cashout.is_none()));
        assert_eq!(why(&s), None);
        cashout(&mut s, 8_000, &[(OWN_SLOT, 200, 259)], Some(260));
        assert_eq!(why(&s).unwrap().paid.map(|p| p.cash), Some(8_000));
    }

    #[test]
    fn why_you_went_out_is_what_the_last_one_in_got() {
        let mut s = knockout([&[(1, 0, 0), (60, 1_000, 0)], &[(1, 0, 0), (100, 2_000, 8_000), (230, 10_000, 0)], &[(1, 0, 0), (50, 1_500, 0), (90, 3_000, 0)], &[(1, 0, 0), (50, 11_000, 0)]]);
        cashout(&mut s, 8_000, &[("orange", 100, 229)], Some(230));
        let mut s = whole(s, EndKind::Out);
        let started = is("orange", 9_000, Some((8_000, 100, None))).map(|w| Why { paid: w.paid.map(|p| Paid { started: true, ..p }), ..w });
        assert_eq!(why(&s), started);
        // Level with it, the result is somebody else's to tell.
        s.matches[0].cash.teams[0].at[1].cash = 10_000;
        assert_eq!(why(&s), None);
    }

    #[test]
    fn money_still_running_at_the_end_is_the_scoreboards_to_give() {
        let mut s = knockout([&[(1, 0, 0), (60, 1_000, 0)], &[(1, 0, 0), (50, 1_500, 0)], &[(1, 0, 0), (50, 9_000, 0), (600, 9_000, 8_000)], &[(1, 0, 0), (50, 8_500, 0)]]);
        s = whole(s, EndKind::Out);
        assert_eq!(why(&s), None);
        let read = serde_json::json!({ "t_ms": 656_000, "rows": [], "teams": [{ "name": null, "rgb": default_colour("pink"), "cash": 17_000 }] });
        s.matches[0].roster_reads = vec![serde_json::from_value(read).unwrap()];
        assert_eq!(why(&s), is("purple", 7_500, None));
    }

    #[test]
    fn a_final_is_over_with_the_last_payout_by_however_much() {
        let mut s = knockout([NONE, &[(1, 0, 0), (300, 25_000, 0), (645, 50_000, 0)], NONE, NONE]);
        s.matches[0].cash.teams.truncate(2);
        cashout(&mut s, 25_000, &[("orange", 100, 299)], Some(300));
        cashout(&mut s, 25_000, &[(OWN_SLOT, 400, 599), ("orange", 600, 644)], Some(645));
        assert_eq!(why(&whole(s, EndKind::Out)), is("orange", 50_000, Some((25_000, 600, Some(OWN_SLOT)))));
    }

    #[test]
    fn a_wipe_costs_in_ranked_also_when_the_cash_goes_down_late() {
        // $2,000, and 85% of it with an elim after, half a minute after the wipe.
        let mut s = knockout([&[(1, 0, 0), (40, 2_000, 0), (90, 2_200, 0)], NONE, NONE, NONE]);
        s.mode = Some("Ranked".into());
        wipe(&mut s, 60_000, OWN_SLOT, "orange");
        row(&mut s, 80_000, "Me", "P1");
        let wipes = |s: &Session| story(s).facts.into_iter().filter(|f| f.what == What::Wipe).map(|f| (f.t_ms, f.did)).collect::<Vec<_>>();
        assert_eq!(wipes(&s), [(60_000, vec![Did::Cost { cash: 300 }])]);
        s.mode = Some("Tournament".into());
        assert_eq!(wipes(&s), [(60_000, vec![])]);
    }

    #[test]
    fn a_second_box_lost_costs_half() {
        // Pink puts its $18,000 into the cashout blue has running, and orange takes both.
        let mut s = knockout([
            &[(1, 0, 0), (100, 4_000, 18_000), (150, 4_000, 36_000), (200, 4_000, 0)],
            &[(1, 0, 0), (200, 1_000, 36_000), (240, 37_000, 0)],
            &[(1, 0, 0), (50, 9_500, 0), (150, 13_500, 0), (240, 6_750, 0)],
            NONE,
        ]);
        for t in [100, 150] {
            cashout(&mut s, 18_000, &[(OWN_SLOT, t, 199), ("orange", 200, 239)], Some(240));
        }
        let st = story(&s);
        assert_eq!(st.cashouts.iter().map(|c| c.started_by.as_deref()).collect::<Vec<_>>(), [Some(OWN_SLOT), Some("pink")]);
        let f = st.facts.iter().find(|f| f.what == What::Halved).unwrap();
        assert_eq!((f.team.as_deref(), f.on_team.as_deref(), &f.did[..]), (Some("pink"), Some("orange"), &[Did::Cost { cash: 6_750 }][..]));
        // One steal and one payout, both for $36,000.
        let of = |w: What| st.facts.iter().filter(|f| f.what == w).map(|f| f.cash).collect::<Vec<_>>();
        assert_eq!((of(What::Steal), of(What::Paid)), (vec![Some(36_000)], vec![Some(36_000)]));
    }

    #[test]
    fn a_line_read_twice_is_one_elim() {
        let mut s = knockout([&[(1, 0, 0), (21, 500, 0)], NONE, NONE, NONE]);
        row(&mut s, 20_000, "Me", "P1");
        row(&mut s, 32_000, "Me", "P1");
        let st = story(&s);
        assert_eq!((told(&st), st.clashes.len()), (vec!["20 Elim blue>pink".to_string()], 1));
    }

    #[test]
    fn a_cashout_stolen_unseen_is_one_and_a_lost_digit_is_none() {
        let mut s = knockout([&[(1, 0, 0), (130, 1_000, 8_000)], &[(1, 0, 0), (50, 2_000, 8_000)], &[(1, 0, 0), (200, 4_000, 18_000)], NONE]);
        cashout(&mut s, 8_000, &[("orange", 50, 100)], None);
        cashout(&mut s, 8_000, &[(OWN_SLOT, 130, 180)], None);
        cashout(&mut s, 18_000, &[("pink", 200, 300)], None);
        cashout(&mut s, 8_000, &[("pink", 220, 223)], None);
        let st = story(&s);
        assert_eq!(st.cashouts.iter().map(|c| (c.cash, c.held.len())).collect::<Vec<_>>(), [(8_000, 2), (18_000, 1)]);
        assert_eq!(told(&st), ["50 Start orange", "130 Steal blue>orange", "200 Start pink"]);
    }

    #[test]
    fn a_steals_money_can_come_before_the_cashout_is_seen_with_the_team() {
        let mut s = knockout([&[(1, 0, 0), (50, 4_000, 18_000)], NONE, NONE, &[(1, 0, 0), (110, 1_000, 0), (119, 1_000, 18_000)]]);
        cashout(&mut s, 18_000, &[("blue", 50, 95), ("purple", 119, 140)], None);
        let st = story(&s);
        assert_eq!(told(&st), ["50 Start blue", "110 Steal purple>blue"]);
        assert_eq!(st.clashes, vec![]);
    }

    /// Your bar is gone from `from` to `to`, Ann's from `fell` to `to`.
    fn ann(cash: Cash, fell: i64, from: i64, to: i64) -> impl Fn(i64) -> State {
        let mut s = knockout([cash, NONE, NONE, NONE]);
        if cash.len() > 1 {
            cashout(&mut s, 18_000, &[("blue", cash[1].0, 200)], None);
        }
        row(&mut s, (fell + 1) * 1_000, "P2", "Ann");
        s.matches[0].health = crate::hp::Health { from_ms: 0, own: vec![(0, 250), (from as i32 * 10, -1), (to as i32 * 10, 250)], mates: vec![vec![(0, 100), (fell as i32 * 10, -1), (to as i32 * 10, 100)]] };
        let st = story(&s);
        move |t| st.lives.iter().find(|l| l.player == "Ann").unwrap().at(t * 1_000)
    }

    #[test]
    fn a_teammate_can_be_back_by_a_token_while_you_are_down() {
        let is = ann(NONE, 60, 80, 110);
        assert_eq!((is(59), is(75), is(88), is(95), is(111)), (State::Up, State::Down, State::Down, State::Unknown, State::Up));
        // With a cashout of yours running it goes twice as fast.
        let is = ann(&[(1, 0, 0), (50, 4_000, 18_000)], 60, 70, 110);
        assert_eq!((is(72), is(80), is(111)), (State::Down, State::Unknown, State::Up));
        // Your own bar is there: so is what his says.
        let is = ann(NONE, 60, 110, 111);
        assert_eq!(is(105), State::Down);
    }

    /// Galaxy Estates 2026-12-05 18:50, the final: no health bars in the report, and
    /// no countdown read. DolrcihOhYcuulz was down for 250 s.
    #[test]
    fn a_wiped_team_is_back_also_without_bars_and_a_countdown() {
        let mut s = knockout([NONE, NONE, NONE, NONE]);
        row(&mut s, 60_000, "P2", "Ann");
        wipe(&mut s, 70_000, OWN_SLOT, "pink");
        // Something she does much later is no sign that she was down until then.
        revive(&mut s, 200_000, "Ann", "Me");
        let is = |s: &Session, t: i64| story(s).lives.iter().find(|l| l.player == "Ann").unwrap().at(t * 1_000);
        assert_eq!((is(&s, 65), is(&s, 90), is(&s, 98), is(&s, 150)), (State::Down, State::Down, State::Up, State::Up));
        // The wipe came long after she can have been back by a token.
        let mut s = knockout([NONE, NONE, NONE, NONE]);
        row(&mut s, 60_000, "P2", "Ann");
        wipe(&mut s, 150_000, OWN_SLOT, "pink");
        assert_eq!((is(&s, 80), is(&s, 120), is(&s, 160), is(&s, 178)), (State::Down, State::Unknown, State::Down, State::Up));
    }

    /// Kyoto 1568 2026-12-23 21:32, round 2: the club tag, read once as a player who
    /// then left, took everybody's bar away.
    #[test]
    fn a_club_tag_read_as_a_teammate_takes_no_bars_away() {
        let mut s = knockout([NONE, NONE, NONE, NONE]);
        s.matches[0].lobby.players.iter_mut().for_each(|p| p.last_seen_ms = 300_000);
        let ann = s.matches[0].lobby.players.iter().find(|p| p.name == "Ann").unwrap().clone();
        s.matches[0].lobby.players.push(LobbyPlayer { name: "Atufk".into(), first_seen_ms: 90_000, last_seen_ms: 90_000, left_ms: Some(90_000), ..ann });
        row(&mut s, 61_000, "P2", "Ann");
        s.matches[0].health = crate::hp::Health { from_ms: 0, own: vec![(0, 250)], mates: vec![vec![(0, 100), (600, -1), (900, 100)]] };
        let st = story(&s);
        let is = |t: i64| st.lives.iter().find(|l| l.player == "Ann").unwrap().at(t * 1_000);
        assert_eq!((is(80), is(95)), (State::Down, State::Up));
        assert!(!st.lives.iter().any(|l| l.player == "Atufk"));
    }

    /// Galaxy Estates 2026-12-05 18:50, round 1, 1:11: SizGMUPS, on two pictures a
    /// second apart.
    #[test]
    fn an_elim_read_a_second_later_again_is_one() {
        let mut s = knockout([NONE, NONE, NONE, NONE]);
        s.matches[0].cash = Default::default();
        row(&mut s, 71_000, "Me", "P1");
        row(&mut s, 72_000, "Me", "P1");
        row(&mut s, 72_000, "Me", "P2");
        row(&mut s, 100_000, "Me", "P1");
        assert_eq!(story(&s).facts.iter().filter(|f| f.what == What::Elim).map(|f| (f.t_ms, f.on.as_deref().unwrap())).collect::<Vec<_>>(), [(71_000, "P1"), (72_000, "P2"), (100_000, "P1")]);
    }

    #[test]
    fn a_name_on_the_screen_is_no_death_while_the_bar_is_there() {
        let mut s = knockout([NONE, NONE, &[(1, 0, 0), (62, 500, 0)], NONE]);
        row(&mut s, 61_000, "P2", "Ann");
        row(&mut s, 200_000, "P2", "Ann");
        s.matches[0].health = crate::hp::Health { from_ms: 0, own: vec![(0, 250)], mates: vec![vec![(0, 100), (600, -1), (900, 100)]] };
        let st = story(&s);
        assert_eq!(told(&st), ["61 Elim pink>blue"]);
        assert_eq!(st.clashes.iter().map(|c| c.t_ms).collect::<Vec<_>>(), [200_000]);
    }

    #[test]
    fn who_is_alive_is_said_only_where_it_shows() {
        let mut s = knockout([&[(1, 0, 0), (21, 500, 0)], &[(1, 0, 0), (100, 500, 0)], &[(1, 0, 0), (201, 500, 0)], NONE]);
        row(&mut s, 20_000, "Me", "P1");
        row(&mut s, 200_000, "P2", "Ann");
        revive(&mut s, 210_000, "Me", "Ann");
        down(&mut s, "pink", 300, 326);
        let st = story(&s);
        let is = |who: &str, t: i64| st.lives.iter().find(|l| l.player == who).unwrap().at(t * 1_000);
        assert_eq!((is("P1", 10), is("P1", 20), is("P1", 30)), (State::Up, State::Down, State::Unknown));
        // Orange's elim may have been on any of them; who takes somebody down is up.
        assert_eq!((is("P2", 50), is("P2", 150), is("P2", 201)), (State::Up, State::Unknown, State::Up));
        assert_eq!((is("Ann", 205), is("Ann", 215)), (State::Down, State::Up));
        assert_eq!((st.up("pink", 310_000), st.up("pink", 326_000)), ((0, 0), (3, 3)));
    }
}
