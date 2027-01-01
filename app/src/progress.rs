//! What the Progress page shows, taken from the saved reports. Only what a
//! report is sure of gets through: a number the TAB board and the reads don't
//! agree on, a round not seen to its end or a result never read is `None`,
//! and the page leaves it out.

use serde::Serialize;

use crate::firstdown::{self, Down};
use crate::ranked::RsCheck;
use crate::session::{EventKind, EventStatus, Match, Session, SCORES, UNKNOWN_KILLER, YOURS};
use crate::stood::Eyes;
use crate::story::{Had, Story};
use crate::types::EndKind;

/// The game's own names for the teammates it fills in.
const BOTS: [&str; 3] = ["Max", "Billy", "Barbara"];
/// A tournament round lasts at least this long: one shorter in the report
/// wasn't recorded from its start.
const WHOLE_ROUND_MS: i64 = 5 * 60_000;
/// The list of what you did is as good as whole: one off, or a quarter. What is
/// worked out from the list and not from the scoreboard needs that.
fn sure(n: i64, off: i64) -> bool {
    off.abs() <= 1 || off.abs() * 4 <= n
}
/// The scoreboard's number counts, whatever was found. Further apart than this,
/// one of the two was read wrong (the most in 107 rounds: 5 assists, 1 January 2027).
const FAR_OFF: i64 = 5;
/// A board is compared from here on, with this many players on it.
const BOARD_FROM_MS: i64 = 4 * 60_000;
const BOARD_ROWS: usize = 8;
/// This many of the others must have a readable number.
const BOARD_OTHERS: usize = 6;

#[derive(Debug, Clone, Serialize)]
pub struct Progress {
    /// Your name as the newest game shows it.
    pub player: String,
    /// Games against real players, oldest first.
    pub games: Vec<Game>,
    /// Bot matches, oldest first. A list of their own: whatever adds up `games`
    /// can't have one in it.
    pub bots: Vec<Game>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Game {
    pub id: String,
    pub started_ms: i64,
    pub mode: Option<String>,
    /// A private match: on its own, beside those of its mode.
    pub private: bool,
    pub map: Option<String>,
    pub tournament: bool,
    /// Its kills and deaths are still to come from the recording.
    pub reading: bool,
    pub won: Option<bool>,
    /// Final place in a tournament.
    pub place: Option<u32>,
    /// In a tournament round 1, round 2 and the final, as far as it went
    /// (`None`: not recorded). In any other mode the game itself.
    pub rounds: Vec<Option<Round>>,
    /// Rank points won or lost, when the readings agree.
    pub points: Option<i32>,
    /// Who got you most, and how often: only when nobody else did as often.
    pub foe: Option<(String, u32)>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Round {
    /// Moved on, or won.
    pub through: Option<bool>,
    pub kills: Count,
    pub deaths: Count,
    pub assists: Count,
    pub revives: Count,
    /// The deaths that ended a life in which you got nobody.
    pub empty: Count,
    /// The times you died first and it cost your team (`crate::firstdown`).
    pub first: First,
    pub arms: Arms,
    /// What became of each cashout your team had (`crate::story`). Only the
    /// Progress page asks for it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cashouts: Vec<Had>,
    /// Each time one of you went down first: whether all of you were up again, or
    /// else the team was wiped (`crate::stood`). Only for the Progress page, too.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub up_again: Vec<bool>,
    /// Why its numbers aren't counted: the graphs say so instead of skipping it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left: Option<&'static str>,
    /// They count, but might be off, and why: a "?" beside them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub maybe: Option<&'static str>,
}

/// What you played a round with.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Arms {
    /// Your loadout, by the names on screen: Q, 1, 2, 3, 4. None: not known, or
    /// changed in the middle of the round.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub with: Option<[Option<&'static str>; 5]>,
    /// What your elims were made with, and how many (`crate::madewith`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub by: Vec<(&'static str, u32)>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct First {
    pub n: Option<i64>,
    /// Where the game's page counts its times from.
    pub from_ms: i64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub times: Vec<Down>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Count {
    pub n: Option<i64>,
    /// You and the player in the middle of the others, on the round's last
    /// full scoreboard.
    pub versus: Option<(i64, f64)>,
}

pub fn progress(sessions: &[Session]) -> Progress {
    let mut all: Vec<&Session> = sessions.iter().filter(|s| finished(s) && !s.no_stats).collect();
    all.sort_by_key(|s| s.started_ms);
    let (bots, games): (Vec<_>, Vec<_>) = all.into_iter().partition(|s| with_bots(s));
    Progress { player: games.last().map(|s| own_name(s)).unwrap_or_default(), games: crate::store::at_once(games, game), bots: crate::store::at_once(bots, game) }
}

/// What a page may say of a game's numbers: one answer for every page.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Shown {
    /// Nobody knows them (`Session::unread_numbers`), or the player deleted them:
    /// none is shown, and no average has them in it.
    pub unread: bool,
    /// The player deleted them (`Session::no_stats`).
    pub no_stats: bool,
    /// Of each recorded round, the numbers the report isn't sure of.
    pub unsure: Vec<Vec<&'static str>>,
    /// Of each recorded round, the scores that are from before its end, and
    /// when they were read (`Session::score_as_of`). Then the whole game's.
    pub as_of: Vec<std::collections::BTreeMap<&'static str, i64>>,
    pub as_of_game: Vec<&'static str>,
    /// The same as in `Game` (there `rounds`).
    pub place: Option<u32>,
    pub points: Option<i32>,
    pub by_round: Vec<Option<Round>>,
}

pub fn shown(s: &Session) -> Shown {
    let (place, by_round) = place_and_rounds(s);
    let unread = s.unread_numbers() || s.no_stats;
    let unsure = |i: usize| YOURS.into_iter().filter(|k| !unread && doubt(s, i, k).is_some()).collect();
    let as_of = (0..s.matches.len()).map(|i| SCORES.into_iter().filter_map(|k| Some((k, s.score_as_of(i, k)?))).collect()).collect();
    let as_of_game = SCORES.into_iter().filter(|k| s.total_is_old(k)).collect();
    Shown { unread, no_stats: s.no_stats, unsure: (0..s.matches.len()).map(unsure).collect(), as_of, as_of_game, place, points: points(s).filter(|_| !s.no_stats), by_round }
}

/// How far the scoreboard is from what was found.
fn off(m: &Match, stat: &str) -> i64 {
    m.stats.board_check.iter().filter(|g| g.stat == stat).map(|g| g.diff).sum()
}

/// Your list of these is as good as whole.
fn agreed(m: &Match, stat: &str) -> bool {
    sure(m.number(stat), off(m, stat))
}

/// Why one of a round's numbers might be off. The scoreboard has everything up to
/// your last look at it, and the kill feed what came after. So only what is missing
/// after that look can be missing in the number (the owner, 1 January 2027: a "?"
/// "should only pop up when the scoreboard isnt opened for the last few moments").
fn doubt(s: &Session, i: usize, stat: &str) -> Option<&'static str> {
    let m = &s.matches[i];
    let look = crate::calibrate::last_score(m, stat).map(|l| l.0);
    let (end, last) = (m.ended_ms.unwrap_or(i64::MAX), i + 1 == s.matches.len());
    let short = m.ended_ms.is_some_and(|e| s.tournament && e - m.started_ms < WHOLE_ROUND_MS);
    [
        (s.unread.iter().any(|&(a, b)| a < end && b > m.started_ms && look.is_none_or(|l| b > l)), "gap"),
        (look.is_none() && s.joined_late_ms().is_some(), "start"),
        (short && (look.is_none() || m.end_kind.is_none()), "short"),
        (m.ended_ms.is_none() || (m.end_kind.is_none() && last), "end"),
        (off(m, stat).abs() > FAR_OFF, "board"),
    ].into_iter().find(|w| w.0).map(|w| w.1)
}

/// No stretch of the round is without a picture.
fn seen_whole(s: &Session, m: &Match) -> bool {
    !s.unread.iter().any(|&(a, b)| m.ended_ms.is_none_or(|end| a < end) && b > m.started_ms)
}

/// Rank points won or lost, when the readings agree or you typed your score in.
fn points(s: &Session) -> Option<i32> {
    let r = s.ranked.as_ref()?;
    let typed = r.rs_after_manual.is_some() && r.rs_start.is_some();
    r.total.filter(|_| typed || matches!(r.check, Some(RsCheck::Agree | RsCheck::PlacementCorrected | RsCheck::EndCorrected)))
}

/// A bot match: the game says so, or your teammates are its own.
pub fn with_bots(s: &Session) -> bool {
    s.mode.as_deref().unwrap_or("").contains("(Bots)") || s.matches.iter().any(|m| {
        let mut mates = m.lobby.mates().peekable();
        mates.peek().is_some() && mates.all(|p| BOTS.contains(&p.name.as_str()))
    })
}

/// A finished game, against players or bots. The Practice Range is none.
fn finished(s: &Session) -> bool {
    s.ended_ms.is_some() && !s.matches.is_empty() && (s.mode.is_some() || s.result.is_some()) && s.mode.as_deref() != Some("Practice Range")
}

/// A finished game against real players.
fn counts(s: &Session) -> bool {
    finished(s) && !with_bots(s)
}

fn own_name(s: &Session) -> String {
    let seen = s.matches.iter().rev().flat_map(|m| &m.lobby.players).find(|p| p.is_player && !p.name.is_empty()).map(|p| p.name.as_str());
    seen.unwrap_or(&s.player_name).split('#').next().unwrap_or("").trim().to_string()
}

fn game(s: &Session) -> Game {
    let reading = crate::postmatch::reading_rounds(s);
    let won = match s.result {
        Some(EndKind::Victory) => Some(true),
        Some(EndKind::Out) => Some(false),
        _ => None,
    };
    let (place, mut rounds) = place_and_rounds(s);
    for (r, m) in rounds.iter_mut().rev().zip(s.matches.iter().rev()) {
        if let Some(r) = r.as_mut().filter(|_| !m.cash.cashouts.is_empty()) {
            let (st, eyes) = (Story::of(s, m), Eyes::of(s, m));
            (r.cashouts, r.up_again) = (st.had(&eyes), eyes.up_again(&st));
        }
    }
    Game { id: s.id.clone(), started_ms: s.started_ms, mode: s.mode.clone(), private: s.private, map: s.map.clone(), tournament: s.tournament, reading, won, place, rounds, points: points(s), foe: foe(s) }
}

/// The final place and the rounds, those before the recording began first.
fn place_and_rounds(s: &Session) -> (Option<u32>, Vec<Option<Round>>) {
    let (place, missed) = s.place_and_missed();
    let mut rounds: Vec<Option<Round>> = vec![None; missed];
    rounds.extend((0..s.matches.len()).map(|i| Some(round(s, i))));
    (place, rounds)
}

/// The whole round was recorded, from its start and without a hole.
fn whole(s: &Session, m: &Match, end: i64) -> bool {
    !(s.tournament && end - m.started_ms < WHOLE_ROUND_MS) && s.joined_late_ms().is_none() && seen_whole(s, m)
}

/// Of each recorded round, why Progress leaves it out or puts a "?" on it. Only
/// for the feedback file. Empty: it's all in, and sure.
pub fn left_out(s: &Session) -> Vec<Vec<&'static str>> {
    let of = |i: usize| {
        if s.rounds_to_come() {
            return vec!["still to be read"];
        }
        if !counts(s) {
            return vec!["not a finished game against players"];
        }
        let r = round(s, i);
        r.left.into_iter().map(|w| ("left out", w)).chain(r.maybe.map(|w| ("might be off", w))).map(|(k, w)| match (k, w) {
            ("left out", "short") => "left out: too little of it was recorded",
            ("left out", "start") => "left out: its start wasn't recorded",
            ("left out", _) => "left out: its end wasn't seen",
            (_, "gap") => "might be off: a hole in the recording after the last look at the scoreboard",
            (_, "end") => "might be off: its end wasn't seen",
            _ => "might be off: the scoreboard says something else",
        }).collect()
    };
    (0..s.matches.len()).map(of).collect()
}

/// A round out of the numbers, and one in them that might be off: why, in one word
/// for the Progress page (`WHY` in progress.js). Every round counts, unless nobody
/// knows its numbers: its start wasn't recorded and no scoreboard has it, or too
/// little of it was. Only for your elims and deaths: the page speaks of a round.
fn left(s: &Session, i: usize) -> (Option<&'static str>, Option<&'static str>) {
    if s.rounds_to_come() {
        return (None, None); // not yet
    }
    match doubt(s, i, "elims").or_else(|| doubt(s, i, "deaths")) {
        Some(w @ ("start" | "short")) => (Some(w), None),
        w if s.matches[i].ended_ms.is_none() => (w, None),
        w => (None, w),
    }
}

fn round(s: &Session, i: usize) -> Round {
    let (m, more) = (&s.matches[i], i + 1 < s.matches.len());
    let through = match m.end_kind {
        Some(EndKind::Victory) => Some(true),
        Some(EndKind::Out) => (!more).then_some(false), // yet another round came: one of the two is wrong
        Some(EndKind::Advance) => Some(true),
        // The next round was played, so this one was passed.
        Some(EndKind::Generic) | None => (more && s.tournament).then_some(true),
    };
    let (left, maybe) = left(s, i);
    let Some(end) = m.ended_ms.filter(|_| left.is_none() && !s.rounds_to_come()) else { return Round { through, left, ..Default::default() } };
    let whole = m.end_kind.is_some() && whole(s, m, end);
    let count = |stat: &str| Count { n: Some(m.number(stat)), versus: versus(m, stat) };
    // Which death came first says nothing when some of them weren't read.
    let arms = Arms { with: s.loadouts.as_ref().and_then(|l| l.of_round(m.started_ms, end)).map(|x| x.map(|k| crate::madewith::said(k?))), by: elims_by(s, m) };
    let empty = Count { n: empty_lives(m).filter(|_| whole && agreed(m, "elims") && agreed(m, "deaths")), versus: None };
    let times = if whole && agreed(m, "deaths") { firstdown::downs(s, m) } else { None };
    Round {
        through,
        kills: count("elims"),
        deaths: count("deaths"),
        assists: count("assists"),
        revives: count("revives"),
        empty,
        arms,
        first: First { n: times.as_ref().map(|t| t.len() as i64), from_ms: if s.matches.len() == 1 { m.started_ms } else { s.started_ms }, times: times.unwrap_or_default() },
        cashouts: Vec::new(),
        up_again: Vec::new(),
        left,
        maybe,
    }
}

/// How many of your lives ended without an elim. An elim just after the end was
/// still made in it. None when the round's list isn't what was counted.
fn empty_lives(m: &Match) -> Option<i64> {
    const TRADE_MS: i64 = 1_500;
    let at = |kind: EventKind| {
        let mut t: Vec<i64> = m.events.iter().filter(|e| e.kind == kind && crate::moments::counted(e)).map(|e| e.t_ms).collect();
        t.sort();
        t
    };
    let (elims, deaths) = (at(EventKind::Elim), at(EventKind::Death));
    if deaths.len() as i64 != m.stats.deaths || elims.len() as i64 != m.stats.elims {
        return None;
    }
    let mut from = i64::MIN;
    let empty = deaths.iter().filter(|&&d| {
        let life = from..=d + TRADE_MS;
        from = d + TRADE_MS + 1;
        !elims.iter().any(|t| life.contains(t))
    });
    Some(empty.count() as i64)
}

/// The weapon or gadget of each of your elims in a round whose icon was read.
fn elims_by(s: &Session, m: &Match) -> Vec<(&'static str, u32)> {
    let made = crate::madewith::of_events(s);
    let mut n: std::collections::BTreeMap<&str, u32> = Default::default();
    for e in m.events.iter().filter(|e| e.kind == EventKind::Elim && crate::moments::counted(e)) {
        if let Some(k) = made.get(&e.id) {
            *n.entry(k).or_default() += 1;
        }
    }
    n.into_iter().collect()
}

/// You and the usual player at the same moment.
fn versus(m: &Match, stat: &str) -> Option<(i64, f64)> {
    let b = m.roster_reads.iter().rev().find(|b| b.rows.len() >= BOARD_ROWS && b.rows.iter().any(|r| r.own) && b.t_ms > m.started_ms + BOARD_FROM_MS)?;
    let own = b.rows.iter().find(|r| r.own)?;
    let me = own.stats.get(stat).or_else(|| m.scoreboards.iter().find(|x| x.t_ms == b.t_ms && !x.rejected).and_then(|x| x.row.get(stat)))?;
    let mut others: Vec<i64> = b.rows.iter().filter(|r| !r.own).filter_map(|r| r.stats.get(stat)).collect();
    if others.len() < BOARD_OTHERS {
        return None;
    }
    others.sort();
    let n = others.len();
    Some((me, (others[(n - 1) / 2] + others[n / 2]) as f64 / 2.0))
}

fn foe(s: &Session) -> Option<(String, u32)> {
    let mut by: std::collections::BTreeMap<&str, u32> = Default::default();
    let deaths = s.matches.iter().flat_map(|m| &m.events).filter(|e| e.kind == EventKind::Death && !matches!(e.status, EventStatus::Removed | EventStatus::Duplicate | EventStatus::Misread | EventStatus::Disputed));
    // "Missed", "Added": a note in place of a name.
    for who in deaths.filter_map(|e| e.detail.as_deref()).filter(|d| !d.is_empty() && !["Missed", "Added", "Manual", UNKNOWN_KILLER].iter().any(|n| d.starts_with(n))) {
        *by.entry(who).or_default() += 1;
    }
    let (who, n) = by.iter().max_by_key(|x| *x.1)?;
    (*n >= 3 && by.values().filter(|x| *x == n).count() == 1).then(|| (who.to_string(), *n))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::Stats;

    const MIN: i64 = 60_000;

    /// A ten-minute round for each end, "place" on the last one.
    fn cup(ends: &[Option<&str>], place: Option<u32>) -> Session {
        let mut s = Session::new(0, "Me#1234");
        s.mode = Some("Tournament".into());
        s.tournament = true;
        s.ended_ms = Some(ends.len() as i64 * 11 * MIN);
        for (i, end) in ends.iter().enumerate() {
            let at = i as i64 * 11 * MIN;
            let text = place.filter(|_| i + 1 == ends.len()).map(|p| format!("{p} place in the tournament"));
            let stats = Stats { elims: 8, deaths: 5, assists: 3, revives: 2, ..Default::default() };
            s.matches.push(serde_json::from_value(serde_json::json!({ "index": i + 1, "label": "", "started_ms": at, "ended_ms": at + 10 * MIN, "end_kind": end, "end_text": text, "events": [], "scoreboards": [], "stats": stats })).unwrap());
        }
        s.result = s.matches.last().and_then(|m| m.end_kind);
        s
    }
    fn one(s: Session) -> Game {
        progress(&[s]).games.remove(0)
    }
    fn through(g: &Game) -> Vec<Option<Option<bool>>> {
        g.rounds.iter().map(|r| r.as_ref().map(|r| r.through)).collect()
    }

    #[test]
    fn how_far_a_tournament_went() {
        let g = one(cup(&[Some("advance"), Some("out")], Some(3)));
        assert_eq!((g.place, g.won), (Some(3), Some(false)));
        assert_eq!(through(&g), [Some(Some(true)), Some(Some(false))]);
        assert_eq!(g.rounds[1].as_ref().unwrap().kills.n, Some(8));
        assert_eq!(one(cup(&[Some("advance"), Some("advance"), Some("victory")], None)).place, Some(1));
    }
    #[test]
    fn a_life_in_which_you_got_nobody() {
        let empty = |elims: &[i64], deaths: &[i64]| {
            let mut s = cup(&[Some("out")], Some(5));
            let m = &mut s.matches[0];
            (m.stats.elims, m.stats.deaths) = (elims.len() as i64, deaths.len() as i64);
            for (kind, t) in elims.iter().map(|t| (EventKind::Elim, t)).chain(deaths.iter().map(|t| (EventKind::Death, t))) {
                let id = m.events.len() as u32 + 1;
                m.events.push(serde_json::from_value(serde_json::json!({ "id": id, "t_ms": t * 1000, "kind": kind, "source": "popup", "confidence": 1.0, "status": "confirmed" })).unwrap());
            }
            one(s).rounds[0].as_ref().unwrap().empty.n
        };
        assert_eq!(empty(&[], &[]), Some(0));
        assert_eq!(empty(&[20, 25, 100], &[30, 60, 110]), Some(1));
        // You both fell: that elim still belongs to the life before.
        assert_eq!(empty(&[31], &[30, 60]), Some(1));
        assert_eq!(empty(&[33], &[30, 60]), Some(1));
        assert_eq!(empty(&[33], &[30, 31]), Some(2));
        // Not everything counted is in the list.
        let mut s = cup(&[Some("out")], Some(5));
        s.matches[0].stats.deaths = 5;
        assert_eq!(one(s).rounds[0].as_ref().unwrap().empty.n, None);
    }
    #[test]
    fn a_recording_begun_after_round_1() {
        let g = one(cup(&[Some("advance"), Some("victory")], None));
        assert_eq!(through(&g), [None, Some(Some(true)), Some(Some(true))]);
        // Fifth place is out in round 1: with two rounds played, it was misread.
        let g = one(cup(&[Some("advance"), Some("out")], Some(5)));
        assert_eq!((g.place, g.rounds.len()), (None, 2));
    }
    #[test]
    fn an_end_never_seen() {
        let g = one(cup(&[Some("advance"), None], None));
        assert_eq!((g.place, g.won), (None, None));
        // It counts as far as it was seen, and says that it might be off.
        let r = g.rounds[1].as_ref().unwrap();
        assert_eq!((r.through, r.left, r.maybe, r.kills.n), (None, None, Some("end"), Some(8)));
        // The next round was played, so round 1 was passed.
        assert_eq!(through(&one(cup(&[Some("generic"), Some("out")], Some(4))))[0], Some(Some(true)));
    }
    #[test]
    fn what_a_round_was_played_with() {
        use crate::loadout::{Had, Loadouts};
        let had = |from_ms, weapon: Option<&str>, spec: Option<&str>, secs| Had { from_ms, to_ms: from_ms + 60_000, items: [spec, weapon, Some("pyro_grenade"), None, Some("defibrillator")].map(|x| x.map(Into::into)), held: [0, secs, 0, 0, 0] };
        let mut s = cup(&[Some("advance"), Some("out")], Some(3));
        let with = |s: &Session, had: Vec<Had>| {
            let mut s = s.clone();
            s.loadouts = Some(Loadouts { version: 1, had });
            one(s).rounds.iter().map(|r| r.as_ref().unwrap().arms.with).collect::<Vec<_>>()
        };
        let akm = Some([Some("Dematerializer"), Some("AKM"), Some("Pyro Grenade"), None, Some("Defibrillator")]);
        // A short life in which Q was never clear, and one with nothing clear.
        assert_eq!(with(&s, vec![had(MIN, Some("akm"), Some("dematerializer"), 300), had(5 * MIN, Some("akm"), None, 20), had(7 * MIN, None, None, 8)]), [akm, None]);
        // Another weapon for a good part of it: neither.
        assert_eq!(with(&s, vec![had(MIN, Some("akm"), None, 300), had(5 * MIN, Some("cerberus_12ga"), None, 100)]), [None, None]);
        s.loadouts = None;
        assert_eq!(one(s).rounds[0].as_ref().unwrap().arms, Arms::default());
    }
    #[test]
    fn dying_first_is_known_only_from_todays_read() {
        let mut s = cup(&[Some("out")], Some(5));
        s.matches[0].lobby = crate::moments::tests::bernal().matches.remove(0).lobby;
        let first = |s: &Session| { let r = one(s.clone()).rounds.remove(0).unwrap(); (r.deaths.n, r.first.n) };
        assert_eq!(first(&s), (Some(5), None));
        s.reads = 3;
        assert_eq!(first(&s), (Some(5), Some(0)));
    }
    /// 23 December: a game being played, and one whose recording couldn't be
    /// read, stood in the list with 0 elims and 0 deaths and pulled the
    /// averages down.
    #[test]
    fn numbers_nobody_knows_are_unread_not_zero() {
        let mut s = cup(&[Some("out")], Some(5));
        assert!(!shown(&s).unread);
        // Read live, by an older version: its numbers stand.
        s.rounds = 0;
        assert!(!shown(&s).unread);
        s.round_reading_off = true;
        s.read_problem = Some("The video files can't be opened.".into());
        assert!(!crate::postmatch::reading_rounds(&s) && shown(&s).unread);
        assert_eq!(shown(&s).by_round[0].as_ref().unwrap().kills.n, None);
        s.rounds = 2;
        assert!(!shown(&s).unread);
        s.ended_ms = None;
        assert!(shown(&s).unread);
    }
    #[test]
    fn a_number_the_report_isnt_sure_of_is_named() {
        let mut s = cup(&[Some("advance"), Some("out")], Some(3));
        let gap = |diff| vec![crate::session::BoardGap { stat: "elims".into(), diff, from_ms: 0, to_ms: 1, before_recording: false }];
        s.matches[1].stats.board_check = gap(9);
        assert_eq!(shown(&s).unsure, [vec![], vec!["elims"]]);
        // The scoreboard has two more: then that is the number.
        s.matches[1].stats.board_check = gap(2);
        assert_eq!(shown(&s).unsure, [vec![], vec![]] as [Vec<&str>; 2]);
        s.unread = vec![(3 * MIN, 4 * MIN)];
        assert_eq!(shown(&s).unsure[0].len(), 4);
        // A look at the scoreboard after the hole has what was in it.
        board(&mut s, 0, 5 * MIN, [1, 1, 1]);
        s.matches[0].scoreboards[0].row.elims = Some(8);
        assert_eq!(shown(&s).unsure[0], ["deaths", "assists", "revives"]);
        assert_eq!(shown(&s).by_round, one(s).rounds);
    }
    #[test]
    fn every_round_counts_and_says_where_it_might_be_off() {
        let s = cup(&[Some("advance"), Some("out")], Some(3));
        let why = |s: &Session| one(s.clone()).rounds.iter().map(|r| r.as_ref().and_then(|r| r.left.or(r.maybe))).collect::<Vec<_>>();
        let n = |s: &Session| one(s.clone()).rounds.iter().map(|r| r.as_ref().unwrap().kills.n).collect::<Vec<_>>();
        assert_eq!(why(&s), [None, None]);
        let gap = |stat: &str, diff| vec![crate::session::BoardGap { stat: stat.into(), diff, from_ms: 0, to_ms: 1, before_recording: false }];
        let with = |f: &dyn Fn(&mut Session)| { let mut s = s.clone(); f(&mut s); s };
        let hole = with(&|s| s.unread = vec![(MIN, 2 * MIN)]);
        assert_eq!((why(&hole), n(&hole)), (vec![Some("gap"), None], vec![Some(8), Some(8)]));
        // Fortune Stadium, 2026-12-27 18:49, round 1: 2 elims missing between two looks at the board.
        let two = with(&|s| s.matches[1].stats.board_check = gap("elims", 2));
        assert_eq!((why(&two), n(&two)), (vec![None, None], vec![Some(8), Some(10)]));
        let far = with(&|s| s.matches[1].stats.board_check = gap("elims", 9));
        assert_eq!((why(&far), n(&far)), (vec![None, Some("board")], vec![Some(8), Some(17)]));
        // Only the assists are that far off: the round says nothing.
        assert_eq!(why(&with(&|s| s.matches[1].stats.board_check = gap("assists", 9))), [None, None]);
        assert_eq!(why(&with(&|s| s.matches[1].end_kind = None))[1], Some("end"));
        // A minute of a round, and nobody knows the rest of it.
        let short = with(&|s| s.matches[1].ended_ms = Some(s.matches[1].started_ms + MIN));
        assert_eq!((why(&short)[1], n(&short)[1]), (Some("short"), None));
        // The scoreboard does: then it counts like any other.
        let mut known = short.clone();
        board(&mut known, 1, 1_000, [1, 1, 1]);
        (known.matches[1].scoreboards[0].row.elims, known.matches[1].scoreboards[0].row.deaths) = (Some(8), Some(5));
        assert_eq!((why(&known)[1], n(&known)[1]), (None, Some(8)));
    }
    /// A scoreboard with these scores in a round, `before` its end.
    fn board(s: &mut Session, round: usize, before: i64, [combat, support, objective]: [i64; 3]) {
        let m = &mut s.matches[round];
        let row = crate::types::ScoreRow { combat: Some(combat), support: Some(support), objective: Some(objective), ..Default::default() };
        m.scoreboards.push(crate::session::ScoreSnapshot { t_ms: m.ended_ms.unwrap() - before, row, rejected: false, final_screen: false });
        (m.stats.combat, m.stats.support, m.stats.objective) = (Some(combat), Some(support), Some(objective));
    }
    fn card(s: &mut Session, after: i64, combat: i64, support: i64) -> bool {
        let t = s.matches.last().unwrap().ended_ms.unwrap() + after;
        crate::session::apply_final(s, &crate::types::Signal::TeamCard { t, row: crate::types::ScoreRow { combat: Some(combat), support: Some(support), ..Default::default() } })
    }
    /// Bernal, 2026-12-27 18:05, Quick Cash: 2,360 stood there as the combat
    /// score, from a scoreboard four minutes before the end. It was 5,379.
    #[test]
    fn an_old_score_says_so_and_the_end_screen_has_the_final_one() {
        let mut s = cup(&[Some("out")], None);
        (s.mode, s.tournament) = (Some("Quick Cash".into()), false);
        board(&mut s, 0, 220_000, [2_360, 200, 4_000]);
        s.sum_up();
        let at = s.matches[0].ended_ms.unwrap() - 220_000;
        assert_eq!((s.totals.combat, shown(&s).as_of), (Some(2_360), vec![[("combat", at), ("objective", at), ("support", at)].into()]));
        assert_eq!(shown(&s).as_of_game, SCORES);
        // The card, up before the round's end was noticed. It is kept once.
        assert!(card(&mut s, -7_000, 5_379, 323) && !card(&mut s, -7_000, 5_379, 323));
        let core = |s: &Session| (s.totals.elims, s.totals.deaths, s.totals.assists, s.totals.revives);
        assert_eq!((s.matches[0].stats.combat, s.totals.combat, s.totals.support, core(&s)), (Some(5_379), Some(5_379), Some(323), (8, 5, 3, 2)));
        assert_eq!((shown(&s).as_of, shown(&s).as_of_game), (vec![[("objective", at)].into()], vec!["objective"]));
        // Worked out again it is the same.
        s.recompute();
        assert_eq!((s.matches[0].stats.combat, s.matches[0].stats.objective), (Some(5_379), Some(4_000)));
        // A game before this one had its own.
        assert!(!card(&mut s, -11 * MIN, 9_000, 900));
    }
    #[test]
    fn a_misread_card_changes_nothing() {
        let mut s = cup(&[Some("out")], None);
        (s.mode, s.tournament) = (Some("Quick Cash".into()), false);
        board(&mut s, 0, 37_000, [4_984, 2_246, 0]);
        // Less than the scoreboard had: a digit is gone.
        assert!(card(&mut s, 1_000, 494, 2_246));
        assert_eq!((s.totals.combat, shown(&s).as_of_game), (Some(4_984), vec!["combat", "objective"]));
        // One against one says nothing; what most pictures say counts.
        s.cards.clear();
        card(&mut s, 1_000, 8_984, 2_246);
        card(&mut s, 2_000, 4_984, 2_246);
        assert_eq!((s.totals.combat, shown(&s).as_of_game), (Some(4_984), vec!["combat", "objective"]));
        card(&mut s, 3_000, 4_984, 2_246);
        assert_eq!((s.totals.combat, shown(&s).as_of_game), (Some(4_984), vec!["objective"]));
    }
    /// 2026-12-04 21:43: the card counts every round (19,336 = 7,060 + 7,837 + 4,439).
    #[test]
    fn a_tournaments_card_is_every_round() {
        let three = |seen: [i64; 3]| {
            let mut s = cup(&[Some("advance"), Some("advance"), Some("out")], Some(2));
            for (i, (n, before)) in [7_060, 7_837, 3_000].into_iter().zip(seen).enumerate() {
                board(&mut s, i, before, [n, 500, 0]);
            }
            card(&mut s, 11_000, 19_336, 2_523);
            (s.matches.iter().map(|m| m.stats.combat.unwrap()).collect::<Vec<_>>(), s.totals.combat, shown(&s))
        };
        let (rounds, all, now) = three([0, -21_000, 60_000]);
        assert_eq!((rounds, all), (vec![7_060, 7_837, 4_439], Some(19_336)));
        assert!(!now.as_of[2].contains_key("combat") && !now.as_of_game.contains(&"combat"));
        // What was scored after round 2's last scoreboard is on the card too, not known whose.
        let (rounds, all, now) = three([0, 90_000, 60_000]);
        assert_eq!((rounds, all), (vec![7_060, 7_837, 3_000], Some(19_336)));
        assert!(now.as_of[1].contains_key("combat") && now.as_of[2].contains_key("combat") && !now.as_of_game.contains(&"combat"));
        // With round 1 not recorded the card has more than this game.
        let mut late = cup(&[Some("advance"), Some("out")], Some(2));
        board(&mut late, 0, 0, [7_837, 500, 0]);
        board(&mut late, 1, 60_000, [3_000, 500, 0]);
        card(&mut late, 11_000, 19_336, 2_523);
        assert_eq!((late.matches[1].stats.combat, late.totals.combat), (Some(3_000), Some(10_837)));
    }
    #[test]
    fn rank_points_only_when_the_readings_agree() {
        let mut s = cup(&[Some("advance"), Some("out")], Some(3));
        let points = |s: &Session, check, typed| {
            let mut s = s.clone();
            s.ranked = Some(crate::ranked::Ranked { total: Some(395), rs_start: Some(28_550), check, rs_after_manual: typed, placement: Some(3), ..Default::default() });
            assert_eq!(shown(&s).points, one(s.clone()).points);
            shown(&s).points
        };
        s.ranked = None;
        assert_eq!(points(&s, Some(RsCheck::Agree), None), Some(395));
        // The score after doesn't fit, or the bonus was never read.
        assert_eq!((points(&s, Some(RsCheck::Conflict), None), points(&s, None, None)), (None, None));
        assert_eq!(points(&s, None, Some(28_945)), Some(395), "typed in by the player");
    }
    #[test]
    fn rounds_are_named_by_the_place_the_game_ended_on() {
        let labels = |mode: &str, ends: &[Option<&str>], place| {
            let mut s = cup(ends, place);
            s.mode = Some(mode.into());
            s.matches.iter_mut().enumerate().for_each(|(i, m)| m.label = format!("Match {}", i + 1));
            s.sum_up();
            s.matches.into_iter().map(|m| m.label).collect::<Vec<_>>()
        };
        // Galaxy Estates, 5 December 19:09: begun in round 2, and won.
        let late = ["Knockout Round 2", "Final Round"];
        assert_eq!(labels("Ranked", &[Some("advance"), Some("victory")], None), late);
        assert_eq!(labels("Tournament", &[Some("advance"), Some("victory")], None), late);
        assert_eq!(labels("Ranked", &[Some("advance"), Some("out")], Some(3)), ["Knockout Round 1", "Knockout Round 2"]);
        assert_eq!(labels("Tournament", &[Some("advance"), Some("out")], Some(3)), ["Match 1", "Match 2"]);
        // An end nobody saw says nothing of which round it was.
        assert_eq!(labels("Ranked", &[Some("advance"), None], None), ["Knockout Round 1", "Knockout Round 2"]);
    }
    #[test]
    fn a_tournament_with_rank_points_is_ranked() {
        let mode = |table: usize, mode: &str| {
            let mut s = cup(&[Some("out")], Some(6));
            s.mode = Some(mode.into());
            s.ranked = Some(crate::ranked::Ranked { table: vec![Some(100); table], ..Default::default() });
            s.sum_up();
            s.mode.unwrap()
        };
        assert_eq!((mode(8, "Tournament"), mode(0, "Tournament"), mode(8, "Quick Cash")), ("Ranked".into(), "Tournament".into(), "Quick Cash".into()));
    }
    #[test]
    fn the_whole_games_scores_need_every_round() {
        let mut s = cup(&[Some("advance"), Some("out")], Some(3));
        s.matches[0].stats.combat = Some(1_000);
        (s.matches[1].stats.combat, s.matches[1].stats.support) = (Some(2_000), Some(300));
        s.sum_up();
        assert_eq!((s.totals.combat, s.totals.support, s.totals.objective), (Some(3_000), None, None));
        assert_eq!((s.totals.elims, s.totals.deaths, s.totals.assists, s.totals.revives), (16, 10, 6, 4));
    }
    #[test]
    fn a_game_with_scoreboards_doesnt_say_it_had_none() {
        let mut s = cup(&[Some("out")], Some(5));
        s.notes = vec!["No scoreboard was read this game, so stats come from screen detection only.".into(), "The game closed before the session ended.".into()];
        s.sum_up();
        assert_eq!(s.notes.len(), 2);
        s.matches[0].scoreboards = vec![crate::session::ScoreSnapshot { t_ms: 5 * MIN, row: Default::default(), rejected: false, final_screen: false }];
        s.sum_up();
        assert_eq!(s.notes, ["The game closed before the session ended."]);
    }

    /// Galaxy Estates, 5 December: the game closed 6:48 into round 2 and was
    /// started again 29 seconds later. Its last clock said 9:19, six minutes
    /// before the next part's first, 2:36.
    fn halves() -> (Session, Session) {
        let (mut a, mut b) = (cup(&[Some("advance"), None], None), cup(&[Some("advance"), Some("victory")], None));
        let ranked = |place| crate::ranked::Ranked { table: [1_034, 712, 320, -77, -395, -395, -776, -776].map(Some).to_vec(), rs_before: Some(26_708), rs_before_reads: vec![26_708; 3], own_total: true, placement_read: place, ..Default::default() };
        let by = a.ended_ms.unwrap() + 30_000;
        b.started_ms += by;
        b.ended_ms = b.ended_ms.map(|e| e + by);
        for m in &mut b.matches {
            (m.started_ms, m.ended_ms) = (m.started_ms + by, m.ended_ms.map(|e| e + by));
        }
        for (s, place) in [(&mut a, None), (&mut b, Some(1))] {
            (s.mode, s.map, s.rounds, s.results, s.round_reading_off) = (Some("Ranked".into()), Some("Galaxy Estates".into()), 2, 3, true);
            s.ranked = Some(ranked(place));
            s.id = format!("g{}", s.started_ms);
        }
        a.clock_marks = vec![(a.matches[1].started_ms + 51_000, 559)];
        b.clock_marks = vec![(a.clock_marks[0].0 + 403_000, 156)];
        let mark = |s: &Session, round: usize| serde_json::from_value(serde_json::json!({ "at_ms": s.matches[round].started_ms, "start_ms": 0, "end_ms": 1, "round": round, "title": "t", "detail": "d", "saved": true })).unwrap();
        (a.marks, b.marks) = (vec![mark(&a, 1)], vec![mark(&b, 0), mark(&b, 1)]);
        (a, b)
    }
    #[test]
    fn a_tournament_cut_in_two_is_one_game_again() {
        use crate::session::{is_continuation, merge_continuation};
        let (mut a, b) = halves();
        assert!(is_continuation(&a, &b));
        merge_continuation(&mut a, &b);
        a.bring_up_to_date(&[b.started_ms]);
        assert_eq!(a.matches.iter().map(|m| (m.index, m.label.as_str(), m.end_kind)).collect::<Vec<_>>(), [(1, "Knockout Round 1", Some(EndKind::Advance)), (2, "Knockout Round 2", Some(EndKind::Advance)), (3, "Final Round", Some(EndKind::Victory))]);
        assert_eq!((a.result, a.ended_ms, a.matches[1].ended_ms), (Some(EndKind::Victory), b.ended_ms, b.matches[0].ended_ms));
        assert_eq!(a.marks.iter().map(|k| k.round).collect::<Vec<_>>(), [1, 1, 2], "a saved highlight stays in its round");
        assert!(a.marks.iter().all(|k| k.saved && a.matches[k.round].started_ms <= k.at_ms && k.at_ms <= a.matches[k.round].ended_ms.unwrap()));
        let r = a.ranked.as_ref().unwrap();
        assert_eq!((r.placement, r.base, r.start()), (Some(1), Some(1_034), Some(26_708)));
        assert!(a.results == 3 && a.rounds == 2, "nothing is read from the video again");
        // It is one ranked game too.
        let saved: Vec<_> = [&halves().0, &b].map(|s| crate::ranked::HistoryEntry::from_session(s).unwrap()).to_vec();
        assert_eq!(crate::ranked::merge_history(saved, &[a.clone()]).iter().map(|e| &e.id).collect::<Vec<_>>(), [&a.id]);
    }
    /// The overview at the end counts every round, also the ones before the cut.
    #[test]
    fn a_cut_tournaments_last_round_is_what_the_others_leave() {
        use crate::session::{apply_final, merge_continuation};
        use crate::types::{ScoreRow, Signal};
        let (mut a, mut b) = halves();
        // 8 elims in each round, 3 of round 2 before the cut.
        for (m, n) in a.matches.iter_mut().chain(&mut b.matches).zip([8, 3, 5, 8]) {
            m.events = (1..=n).map(|i| serde_json::from_value(serde_json::json!({ "id": i, "t_ms": m.started_ms + i * 30_000, "kind": "elim", "detail": format!("Player{i}{n}"), "raw_detail": null, "source": "popup", "confidence": 0.9, "status": "unverified" })).unwrap()).collect();
            m.stats = Stats { elims: n, calibrated: true, ..Default::default() };
        }
        let end = b.ended_ms.unwrap();
        assert!(apply_final(&mut b, &Signal::FinalStats { t: end + 5_000, row: ScoreRow { elims: Some(24), ..Default::default() } }));
        let last = |s: &Session| s.matches.last().unwrap().scoreboards.iter().find(|x| x.final_screen).and_then(|x| x.row.elims);
        assert_eq!(last(&b), None, "a round is missing: the end screen can't say what this one was");
        // The scoreboard was opened in every round, after the cut too: it goes on.
        for (m, n) in a.matches.iter_mut().chain(&mut b.matches).zip([2, 2, 3 + 2, 2]) {
            m.scoreboards.push(serde_json::from_value(serde_json::json!({ "t_ms": m.started_ms + 60_000, "row": { "elims": n }, "rejected": false })).unwrap());
        }
        merge_continuation(&mut a, &b);
        a.bring_up_to_date(&[b.started_ms]);
        assert_eq!((a.matches[1].stats.elims, last(&a), a.totals.elims), (8, Some(8), 24));
    }
    #[test]
    fn two_tournaments_stay_two() {
        use crate::session::is_continuation;
        let (a, b) = halves();
        let not = |why: &str, change: &dyn Fn(&mut Session, &mut Session)| {
            let (mut a, mut b) = (a.clone(), b.clone());
            change(&mut a, &mut b);
            assert!(!is_continuation(&a, &b), "{why}");
        };
        not("its end was seen", &|a, _| a.matches[1].end_kind = Some(EndKind::Out));
        not("another map", &|_, b| b.map = Some("Seoul".into()));
        not("no map", &|a, _| a.map = None);
        not("another mode", &|_, b| b.mode = Some("Tournament".into()));
        not("the clock began again", &|_, b| b.clock_marks[0].1 = 590);
        not("too long after", &|a, _| a.ended_ms = a.ended_ms.map(|e| e - 180_000));
        not("neither a clock nor the same score", &|a, b| { a.clock_marks.clear(); b.ranked.as_mut().unwrap().rs_before = Some(26_313) });
        not("out in round 1", &|_, b| { b.matches.truncate(1); b.result = Some(EndKind::Out); b.matches[0].end_kind = b.result; b.ranked.as_mut().unwrap().placement = Some(5) });
        not("not read yet", &|_, b| { b.rounds = 0; b.footage_deleted = true });
        let (mut a, b) = (a, b);
        a.clock_marks.clear();
        assert!(is_continuation(&a, &b), "without a clock, the same score going in");
    }
    #[test]
    fn the_scoreboards_number_counts() {
        let gap = |diff| crate::session::BoardGap { stat: "elims".into(), diff, from_ms: 0, to_ms: 1, before_recording: false };
        let mut s = cup(&[Some("out")], Some(5));
        s.matches[0].stats.board_check = vec![gap(1)];
        assert_eq!(one(s.clone()).rounds[0].as_ref().unwrap().kills.n, Some(9));
        // One found too many, and three missing in two places.
        s.matches[0].stats.board_check = vec![gap(-1)];
        assert_eq!(one(s.clone()).rounds[0].as_ref().unwrap().kills.n, Some(7));
        s.matches[0].stats.board_check = vec![gap(2), gap(1)];
        let r = one(s.clone()).rounds.remove(0).unwrap();
        assert_eq!((r.kills.n, r.deaths.n, r.maybe), (Some(11), Some(5), None));
        // The pages show the same number, and the report keeps what was found.
        s.totals = s.matches[0].stats.clone();
        let t = s.clone().by_the_board();
        assert_eq!((t.totals.elims, t.matches[0].stats.elims, s.totals.elims, t.totals.deaths), (11, 11, 8, 5));
        // A hole after the round is no hole of its.
        s.unread = vec![(11 * MIN, 12 * MIN)];
        assert_eq!(one(s.clone()).rounds[0].as_ref().unwrap().maybe, None);
        // Most of the round wasn't recorded, and no scoreboard has it.
        s.matches[0].started_ms = 6 * MIN;
        assert_eq!(one(s).rounds[0].as_ref().unwrap().deaths.n, None);
    }
    #[test]
    fn bots_and_unfinished_games_dont_count() {
        let mut bots = cup(&[Some("victory")], None);
        bots.mode = Some("Cashout (Bots)".into());
        let mut live = cup(&[None], None);
        live.ended_ms = None;
        assert!(with_bots(&bots) && !with_bots(&live));
        let list = crate::store::Store { root: std::env::temp_dir().join("finals_no_such_folder") };
        assert_eq!([&bots, &live].map(|s| list.summary(s.clone()).bots), [true, false], "the pages know it too");
        assert!(progress(&[bots, live]).games.is_empty());
        let mut s = cup(&[Some("victory")], None);
        let player = |name: &str| serde_json::json!({ "name": name, "team": "blue", "first_seen_ms": 0, "last_seen_ms": 0, "confirmed": true, "is_player": name == "Me" });
        s.matches[0].lobby.players = ["Me", "Max", "Billy"].map(|n| serde_json::from_value(player(n)).unwrap()).to_vec();
        assert!(progress(&[s.clone()]).games.is_empty());
        // One real teammate who goes by Max.
        s.matches[0].lobby.players[2].name = "Ann".into();
        assert_eq!(progress(&[s]).games.len(), 1);
    }
    /// Three bot matches, one of each kind: the game says so in a tournament and
    /// in a Quick Cash, or the teammates are its own.
    fn bot_matches() -> Vec<Session> {
        let mut said = cup(&[Some("advance"), Some("victory")], None);
        said.mode = Some("Cashout (Bots)".into());
        let mut quick = cup(&[Some("victory")], None);
        (quick.mode, quick.tournament) = (Some("Quick Cash (Bots)".into()), false);
        let mut mates = cup(&[Some("out")], Some(5));
        let player = |name: &str| serde_json::json!({ "name": name, "team": "blue", "first_seen_ms": 0, "last_seen_ms": 0, "confirmed": true, "is_player": name == "Bot fighter" });
        mates.matches[0].lobby.players = ["Bot fighter", "Max", "Billy"].map(|n| serde_json::from_value(player(n)).unwrap()).to_vec();
        [said, quick, mates].into_iter().enumerate().map(|(i, mut s)| { s.id = format!("bots{i}"); s.started_ms = 1_000 * (i as i64 + 1); s.matches[0].stats.elims = 99; s }).collect()
    }
    #[test]
    fn bot_matches_have_a_list_of_their_own() {
        let bots = bot_matches();
        // Newest first, as the store gives them.
        let mut list: Vec<Session> = bots.iter().rev().cloned().collect();
        let mut range = cup(&[Some("generic")], None);
        range.mode = Some("Practice Range".into());
        let mut with_mates = bots[2].clone();
        with_mates.mode = range.mode.clone();
        let mut live = bots[0].clone();
        live.ended_ms = None;
        list.extend([range, with_mates, live]);
        let p = progress(&list);
        assert!(p.games.is_empty());
        assert_eq!(p.bots.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["bots0", "bots1", "bots2"]);
        assert_eq!(p.bots[0].rounds[1].as_ref().unwrap().kills.n, Some(99), "round 1 wasn't recorded");
    }
    /// The hard rule: a bot match is in no number of the real games, whatever
    /// else is in the list and wherever it stands in it.
    #[test]
    fn a_bot_match_changes_nothing_of_the_real_games() {
        let mut real: Vec<Session> = [cup(&[Some("advance"), Some("out")], Some(3)), cup(&[Some("advance"), Some("advance"), Some("victory")], None), halves().0, halves().1].into();
        for (i, s) in real.iter_mut().enumerate() {
            (s.id, s.started_ms) = (format!("real{i}"), 500 + 1_000 * i as i64);
        }
        let of = |list: &[Session]| { let mut p = serde_json::to_value(progress(list)).unwrap(); (p.as_object_mut().unwrap().remove("bots").unwrap(), p) };
        let (none, without) = of(&real);
        assert_eq!((none, without["games"].as_array().unwrap().len()), (serde_json::json!([]), 4));
        for first in [true, false] {
            let list = if first { [bot_matches(), real.clone()].concat() } else { [real.clone(), bot_matches()].concat() };
            let (bots, with) = of(&list);
            // Every field there is, also those added later.
            assert_eq!(with, without);
            assert_eq!(bots.as_array().unwrap().len(), 3);
        }
    }
    #[test]
    fn against_the_usual_player() {
        let mut s = cup(&[Some("out")], Some(5));
        let row = |n: i64| serde_json::json!({ "name": format!("P{n}"), "rgb": null, "own": n == 7, "stats": { "elims": n } });
        s.matches[0].roster_reads = vec![serde_json::from_value(serde_json::json!({ "t_ms": 9 * MIN, "rows": (1..=8).map(row).collect::<Vec<_>>() })).unwrap()];
        let r = one(s).rounds.remove(0).unwrap();
        assert_eq!((r.kills.versus, r.deaths.versus), (Some((7, 4.0)), None));
    }
    #[test]
    fn who_got_you_most() {
        let mut s = cup(&[Some("out")], Some(5));
        let death = |i: usize, who: &str| serde_json::from_value(serde_json::json!({ "id": i, "t_ms": i, "kind": "death", "detail": who, "status": "confirmed", "source": "killfeed", "confidence": 1.0 })).unwrap();
        s.matches[0].events = ["Ann", "Bob", "Ann", "Ann"].iter().enumerate().map(|(i, w)| death(i, w)).collect();
        assert_eq!(one(s.clone()).foe, Some(("Ann".into(), 3)));
        s.matches[0].events.extend([death(5, "Bob"), death(6, "Bob")]);
        assert_eq!(one(s).foe, None);
    }

    /// Only for the Progress page, in the rounds that have them, and a report from
    /// before the money was read has none.
    #[test]
    fn the_cashouts_your_team_had() {
        use crate::cashpanel::{Cashout, Holder};
        let mut s = cup(&[Some("advance"), Some("out")], Some(3));
        let holder = |team: &str, from: i64, to: i64| Holder { team: team.into(), t_ms: s.matches[1].started_ms + from, to_ms: s.matches[1].started_ms + to };
        let all = vec![
            Cashout { cash: 8_000, holders: vec![holder("blue", MIN, 3 * MIN)], paid_ms: Some(s.matches[1].started_ms + 3 * MIN) },
            Cashout { cash: 12_000, holders: vec![holder("blue", 5 * MIN, 6 * MIN), holder("pink", 6 * MIN, 7 * MIN)], paid_ms: Some(s.matches[1].started_ms + 7 * MIN) },
        ];
        assert!(!serde_json::to_string(&one(s.clone())).unwrap().contains("cashouts"));
        s.matches[1].cash.cashouts = all;
        let had: Vec<Vec<bool>> = one(s.clone()).rounds.iter().map(|r| r.as_ref().unwrap().cashouts.iter().map(|h| h.kept).collect()).collect();
        assert_eq!(had, [vec![], vec![true, false]]);
        assert!(shown(&s).by_round.iter().flatten().all(|r| r.cashouts.is_empty()));
    }

    /// What the page gets from real reports. `PROGRESS_IN=<recordings
    /// folder>` (read only), `PROGRESS_OUT=<file>` for the browser mock:
    /// cargo test --lib -- --ignored --nocapture progress_of_real_games
    #[test]
    #[ignore]
    fn progress_of_real_games() {
        let store = crate::store::Store { root: std::env::var("PROGRESS_IN").unwrap().into() };
        // As the page opens it, five times.
        for _ in 0..5 {
            let at = std::time::Instant::now();
            let all = store.list_sessions();
            let read = at.elapsed();
            let p = progress(&all);
            println!("{} reports read in {read:?}, worked out in {:?}", all.len(), at.elapsed() - read);
            std::fs::write(std::env::var("PROGRESS_OUT").unwrap(), serde_json::to_string(&p).unwrap()).unwrap();
        }
    }

    /// What a new version makes of saved games. `NUMBERS_IN=<a COPY of the
    /// recordings folder>` (its reports are changed as the app does when it
    /// starts), `NUMBERS_OUT=<folder>` for the browser mock,
    /// `NUMBERS_AGAIN=1`: every report's record and totals worked out again:
    /// cargo test --lib -- --ignored pages_of_real_games
    #[test]
    #[ignore]
    fn pages_of_real_games() {
        let [root, out] = ["NUMBERS_IN", "NUMBERS_OUT"].map(|k| std::path::PathBuf::from(std::env::var(k).unwrap()));
        assert!(!root.join("feed").exists(), "a copy, not the recordings folder itself");
        let store = crate::store::Store { root };
        if std::env::var_os("NUMBERS_AGAIN").is_some() {
            for mut s in store.list_sessions() {
                s.logic = 0;
                store.save_session(&s).unwrap();
            }
        }
        let to_read = || store.list_sessions().iter().filter(|s| crate::postmatch::pending(s)).map(|s| s.id.clone()).collect::<Vec<_>>();
        println!("to read before: {:?}", to_read());
        println!("changed: {:?}", store.upgrade_sessions());
        println!("to read: {:?}", to_read());
        println!("healed: {:?}", store.heal_ranked());
        let write = |name: &str, v: serde_json::Value| std::fs::write(out.join(name), v.to_string()).unwrap();
        write("ranked_history.json", serde_json::to_value(store.ranked_history()).unwrap());
        write("summaries.json", serde_json::to_value(store.summaries()).unwrap());
        write("progress.json", serde_json::to_value(progress(&store.list_sessions())).unwrap());
    }
}
