//! Died first: the times you were the first of your team to go down in a fight
//! and it cost your team something. Worked out afresh from a report's kill feed.
//!
//! The owner, 25 December: not a mate falling right after you (that is a team
//! fight), but "if you die first and then it causes the rest of your team to die
//! as well, or to go out of the way to get you back", and above all down, back up,
//! and down again.
//!
//! A fight begins with the first of you being hit, by the health bars
//! (`crate::hp`), and it is a new one when you were all well again before. You
//! went first when your team has no line in the feed since then and nobody of
//! yours was down. A teammate you left nearly down who falls soon after was in
//! it with you: a team fight.
//!
//! Reports without health have only the feed: no line of your team for
//! `QUIET_MS` before you fell. The limits come from 62 deaths watched or listed
//! in 51 rounds of December 2026.

use serde::Serialize;

use crate::hp::Fall;
use crate::lobby::{KillRec, OWN_SLOT, slot_for};
use crate::moments::{counted, is_own, real_kill};
use crate::session::{EventKind, Match, Session};

/// The fight was already on when your team had a line this shortly before: with
/// 15 s your own elim of the same fight was missed twice (15 and 16 s before).
const QUIET_MS: i64 = 20_000;
/// Lines read off one picture have no order.
const SAME_MS: i64 = 500;
/// A feed line and the death it belongs to.
const ROW_MS: i64 = 2_500;
/// A teammate gone this soon after you was being shot at when you fell: a team
/// fight. In the videos those who fell within 4 s were mostly nearly down
/// already, those who fell 5 s later or more mostly had full health.
const TOGETHER_MS: i64 = 4_500;
/// Known to be well when you fell, he can go this fast by himself; known to be
/// low, it takes this long until it is another matter.
const WELL: i16 = 90;
const WELL_MS: i64 = 3_000;
const LOW: i16 = 50;
const LOW_MS: i64 = 10_000;
/// A teammate who falls later than this has a fight of their own.
const AFTER_MS: i64 = 25_000;
/// Nobody stays down longer than this (`moments`).
const DOWN_MAX_MS: i64 = 31_000;
/// Down again this soon after the revive.
const AGAIN_MS: i64 = 20_000;
/// Your teammates, one who left and was replaced included. Five against five is
/// another game.
const MATES: std::ops::RangeInclusive<usize> = 1..=3;

/// One time you died first. At least one of the last three is there.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Down {
    pub at_ms: i64,
    /// A teammate got you back up this long after.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revived_ms: Option<i64>,
    /// And you were down again this long after that.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub again_ms: Option<i64>,
    /// While you were down a teammate fell too, this long after you.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mate_ms: Option<i64>,
    /// ... and then the whole team was down, this long after you.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wiped_ms: Option<i64>,
}

/// The times you died first in a round. None: it can't be said, as the feed was
/// read by an older version, or this isn't a game of small teams.
pub fn downs(s: &Session, m: &Match) -> Option<Vec<Down>> {
    let me = m.lobby.me();
    let mates: Vec<&str> = m.lobby.players.iter().filter(|p| is_own(&p.team) && !p.is_player).map(|p| p.name.as_str()).collect();
    if s.reads == 0 || me.is_empty() || !MATES.contains(&mates.len()) {
        return None;
    }
    let mut rows: Vec<&KillRec> = m.kills.iter().filter(|k| !k.duplicate).collect();
    rows.sort_by_key(|k| k.t_ms);
    let mut wipes: Vec<i64> = rows.iter().filter(|k| k.team_wipe && k.victim_rgb.and_then(slot_for) == Some(OWN_SLOT)).map(|k| k.t_ms).chain(m.own_wipes.iter().copied()).collect();
    wipes.sort();
    rows.retain(|k| !k.team_wipe);
    let is = |who: &Option<String>, n: &str| who.as_deref() == Some(n);
    let mate = |who: &Option<String>| who.as_deref().is_some_and(|n| mates.contains(&n));
    let fell = |k: &KillRec, n: &str| real_kill(k) && is(&k.victim, n);
    let row_of = |t: i64| rows.iter().find(|k| fell(k, me) && (k.t_ms - t).abs() <= ROW_MS);

    let mut deaths: Vec<i64> = m.events.iter().filter(|e| e.kind == EventKind::Death && counted(e)).map(|e| e.t_ms).collect();
    deaths.sort();
    let mut out = Vec::new();
    for (i, &t) in deaths.iter().enumerate() {
        // By an enemy: not a fall, your own grenade or a teammate's fire.
        let Some(row) = row_of(t).filter(|k| !k.self_kill && k.killer_team.is_some() && !is_own(&k.killer_team)) else { continue };
        let ours = |k: &KillRec| !std::ptr::eq(*row, k) && [&k.killer, &k.victim].into_iter().any(|n| is(n, me) || mate(n));
        let bars = Fall::of(m, row.t_ms);
        let since = bars.as_ref().map_or(t - QUIET_MS, |b| b.began(rows.iter().filter(|k| ours(k) && k.t_ms <= t + SAME_MS).map(|k| k.t_ms)));
        if rows.iter().any(|k| ours(k) && k.t_ms >= since && k.t_ms <= t + SAME_MS) {
            continue;
        }
        // Still down from before: no sign of them since, nor did the team start over.
        let still_down = |n: &str| {
            let Some(d) = rows.iter().rfind(|k| fell(k, n) && k.t_ms < t && k.t_ms >= t - DOWN_MAX_MS) else { return false };
            !wipes.iter().any(|&w| w >= d.t_ms - SAME_MS && w < t) && !rows.iter().any(|k| k.t_ms > d.t_ms && k.t_ms < t && (is(&k.killer, n) || k.revive && is(&k.victim, n)))
        };
        let health = |n: &str| bars.as_ref().and_then(|b| b.mate(n));
        if mates.iter().any(|n| health(n).map_or_else(|| still_down(n), |h| h == 0)) {
            continue;
        }
        let next = deaths.get(i + 1).copied().unwrap_or(i64::MAX);
        let revived = rows.iter().find(|k| k.revive && is(&k.victim, me) && k.t_ms > t && k.t_ms <= t + DOWN_MAX_MS && k.t_ms < next).map(|k| k.t_ms);
        let back = revived.unwrap_or(next).min(t + AFTER_MS + 1);
        let fell_next = rows.iter().find(|k| real_kill(k) && mate(&k.victim) && k.t_ms > t && k.t_ms < back);
        let together = match fell_next.and_then(|k| health(k.victim.as_deref()?)) {
            Some(h) if h >= WELL => WELL_MS,
            Some(h) if h <= LOW => LOW_MS,
            _ => TOGETHER_MS,
        };
        let mate_fell = fell_next.map(|k| k.t_ms);
        if mate_fell.is_some_and(|f| f - t <= together) {
            continue;
        }
        let down = Down {
            at_ms: t,
            revived_ms: revived.map(|r| r - t),
            again_ms: revived.and_then(|r| Some(next - r).filter(|&a| a <= AGAIN_MS)),
            mate_ms: mate_fell.map(|f| f - t),
            wiped_ms: mate_fell.and_then(|f| wipes.iter().find(|&&w| w >= f - SAME_MS && w < revived.unwrap_or(next).min(t + DOWN_MAX_MS))).map(|w| w - t),
        };
        if down.revived_ms.is_some() || down.mate_ms.is_some() {
            out.push(down);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::moments::tests::{event, game, revive, row, wipe};

    fn read() -> Session {
        let mut s = game();
        s.reads = 3;
        s
    }
    /// You fell: the pop-up's event and the feed's line.
    fn fall(s: &mut Session, t: i64, by: &str) {
        row(s, t, by, "Me");
        event(s, t, EventKind::Death, by);
    }
    fn found(s: &Session) -> Vec<Down> {
        downs(s, &s.matches[0]).unwrap()
    }
    fn down(at_ms: i64) -> Down {
        Down { at_ms, ..Default::default() }
    }

    /// 2026-12-05, 5 s after a revive down again, and then all of them.
    #[test]
    fn down_revived_and_down_again() {
        let mut s = read();
        fall(&mut s, 100_000, "P1");
        revive(&mut s, 105_000, "Ann", "Me");
        row(&mut s, 106_000, "P1", "Ann");
        fall(&mut s, 109_000, "P2");
        row(&mut s, 111_000, "P2", "Bob");
        wipe(&mut s, 111_000, OWN_SLOT, "pink");
        assert_eq!(found(&s), [Down { revived_ms: Some(5_000), again_ms: Some(4_000), ..down(100_000) }]);
    }

    /// Las Vegas 2026-12-05: both had full health when you fell.
    #[test]
    fn the_team_goes_down_after_you() {
        let mut s = read();
        fall(&mut s, 100_000, "P1");
        row(&mut s, 106_000, "P1", "Ann");
        row(&mut s, 108_000, "P2", "Bob");
        wipe(&mut s, 108_000, OWN_SLOT, "pink");
        assert_eq!(found(&s), [Down { mate_ms: Some(6_000), wiped_ms: Some(8_000), ..down(100_000) }]);
    }

    #[test]
    fn a_team_fight_or_no_harm_done_is_left_out() {
        let mut s = read();
        // Ann was nearly down already.
        fall(&mut s, 100_000, "P1");
        row(&mut s, 102_000, "P1", "Ann");
        row(&mut s, 112_000, "P1", "Bob");
        wipe(&mut s, 112_000, OWN_SLOT, "pink");
        // Nobody fell after you and nobody came.
        fall(&mut s, 300_000, "P1");
        assert_eq!(found(&s), []);
    }

    /// Three that a limit of 15 s got wrong: the fight was already on.
    #[test]
    fn a_fight_already_on_is_left_out() {
        let after = |before: fn(&mut Session)| {
            let mut s = read();
            before(&mut s);
            fall(&mut s, 100_000, "P1");
            revive(&mut s, 110_000, "Ann", "Me");
            found(&s).len()
        };
        assert_eq!(after(|_| ()), 1);
        assert_eq!(after(|s| row(s, 84_000, "Me", "P2")), 0);
        assert_eq!(after(|s| row(s, 90_000, "Bob", "P2")), 0);
        assert_eq!(after(|s| revive(s, 95_000, "Me", "Bob")), 0);
        // Bob is still down, or back in time.
        assert_eq!(after(|s| row(s, 72_000, "P2", "Bob")), 0);
        assert_eq!(after(|s| { row(s, 60_000, "P2", "Bob"); revive(s, 70_000, "Ann", "Bob") }), 1);
        // Another team's fight is none of yours.
        assert_eq!(after(|s| row(s, 95_000, "O1", "P3")), 1);
    }

    /// Health of the round: (tenths, value) of yours and of Ann's and Bob's.
    fn health(s: &mut Session, own: &[(i32, i16)], ann: &[(i32, i16)], bob: &[(i32, i16)]) {
        s.matches[0].health = crate::hp::Health { from_ms: 0, own: own.into(), mates: vec![ann.into(), bob.into()] };
    }

    /// The bars say when a fight began: 13 s after your team's last line, all
    /// well again in between (Las Vegas 2026-12-05, 10:38), or a long one with
    /// nobody ever well (2026-12-06, 0:49, at 105 of 250 for 7 s).
    #[test]
    fn a_fight_begins_with_the_first_hit() {
        let found_with = |own: &[(i32, i16)]| {
            let mut s = read();
            row(&mut s, 87_000, "Bob", "P2");
            fall(&mut s, 100_000, "P1");
            revive(&mut s, 110_000, "Ann", "Me");
            health(&mut s, own, &[(0, 100), (992, -1)], &[(0, 100), (992, -1)]);
            found(&s).len()
        };
        assert_eq!(found_with(&[]), 0);
        assert_eq!(found_with(&[(0, 250), (970, 120), (992, -1)]), 1);
        assert_eq!(found_with(&[(0, 250), (860, 105), (992, -1)]), 0);
        assert_eq!(found_with(&[(0, 250), (860, 105), (950, 250), (970, 120), (992, -1)]), 1);
    }

    /// Skyway 2026-12-04, 5:06: he was at 17 when you fell and gone 8 s later.
    /// Bernal 2026-12-24, 3:39: both well, one gone after 4 s.
    #[test]
    fn a_teammate_nearly_down_was_in_it_too() {
        let found_with = |at: i16, after: i64| {
            let mut s = read();
            // Which bar is Ann's.
            row(&mut s, 50_000, "P1", "Ann");
            fall(&mut s, 100_000, "P1");
            row(&mut s, 100_000 + after, "P1", "Ann");
            health(&mut s, &[(0, 250), (970, 120), (992, -1)], &[(0, 100), (490, -1), (700, 100), (970, at), (992, -1)], &[(0, 100), (992, -1)]);
            found(&s).len()
        };
        assert_eq!([found_with(17, 8_000), found_with(17, 12_000), found_with(70, 5_000), found_with(70, 4_000), found_with(100, 4_000), found_with(100, 2_000)], [0, 1, 1, 0, 1, 0]);
        // Down when you fell: no line of the feed says he is back.
        assert_eq!(found_with(-1, 12_000), 0);
    }

    #[test]
    fn only_deaths_by_an_enemy_with_a_line() {
        let mut s = read();
        event(&mut s, 100_000, EventKind::Death, "P1"); // no line
        revive(&mut s, 105_000, "Ann", "Me");
        fall(&mut s, 200_000, "Me");
        s.matches[0].kills.last_mut().unwrap().self_kill = true;
        revive(&mut s, 205_000, "Ann", "Me");
        fall(&mut s, 300_000, "Bob"); // a teammate's fire
        revive(&mut s, 305_000, "Ann", "Me");
        assert_eq!(found(&s), []);
    }

    #[test]
    fn unknown_when_the_feed_is_from_an_older_read_or_the_team_is_large() {
        let mut s = read();
        assert_eq!(downs(&s, &s.matches[0]), Some(vec![]));
        s.reads = 0;
        assert_eq!(downs(&s, &s.matches[0]), None);
        s.reads = 3;
        s.matches[0].lobby.players.iter_mut().for_each(|p| p.team = Some(OWN_SLOT.into()));
        assert_eq!(downs(&s, &s.matches[0]), None);
    }

    /// Every one in real reports (read only). `FIRST_IN=<folder of reports>`:
    /// cargo test --lib -- --ignored --nocapture first_downs_of_real_games
    #[test]
    #[ignore]
    fn first_downs_of_real_games() {
        let mut files: Vec<_> = std::fs::read_dir(std::env::var("FIRST_IN").unwrap()).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
        files.sort();
        for s in files.iter().filter_map(|p| serde_json::from_slice::<Session>(&std::fs::read(p).unwrap()).ok()) {
            for m in &s.matches {
                let Some(v) = downs(&s, m) else { continue };
                println!("{} {} {}: {} of {} deaths", s.id, m.label, m.map.as_deref().unwrap_or("?"), v.len(), m.stats.deaths);
                for d in v {
                    let at = (d.at_ms - s.started_ms) / 1000;
                    println!("  {}:{:02} {}", at / 60, at % 60, serde_json::to_string(&d).unwrap());
                }
            }
        }
    }
}
