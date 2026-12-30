//! What the owner changes on a report by hand: an event taken off, put back,
//! confirmed or added, and who was in it.
//!
//! A change by hand changes that event and its number, by one, and nothing
//! else: the round is not worked out again (a number can come from the board
//! alone, with no events behind it).

use crate::calibrate;
use crate::session::{AutoName, BoardGap, Event, EventKind, EventStatus, FillStat, Match, Session};
use crate::types::Source;

/// action: "remove" | "restore" | "confirm"
pub fn update_event(s: &mut Session, event_id: u32, action: &str) -> Result<(), String> {
    let status = |now: EventStatus| match action {
        // Deleted by hand: a footage read again leaves it deleted.
        "remove" => Ok(EventStatus::Removed),
        // Restored by hand: automatic passes leave it alone.
        "restore" => Ok(EventStatus::Unverified),
        "confirm" => Ok(now),
        _ => Err("unknown action".to_string()),
    };
    let (m, i) = find(s, |e| e.id == event_id)?;
    let (kind, to) = (m.events[i].kind, status(m.events[i].status)?);
    change(m, kind, |m| {
        m.events[i].status = to;
        m.events[i].user_locked = true;
        i
    });
    s.sum_up();
    Ok(())
}

/// Name the other player of an elim or death by hand (None hands it back to
/// the automatic name).
pub fn set_event_who(s: &mut Session, event_id: u32, who: Option<String>) -> Result<(), String> {
    let who = who.map(|w| w.trim().to_string()).filter(|w| !w.is_empty());
    let kept = s.auto_names.iter().position(|a| a.event_id == event_id);
    let (m, i) = find(s, |e| e.id == event_id && matches!(e.kind, EventKind::Elim | EventKind::Death))?;
    let player = |m: &Match, n: String| m.lobby.players.iter().find(|p| p.name.eq_ignore_ascii_case(&n)).map(|p| (p.name.clone(), p.team.clone())).unwrap_or((n, None));
    // Named by hand by a version that didn't keep the automatic name: the
    // name as first read stands for it.
    let first_read = |m: &Match| {
        let read = m.events[i].raw_detail.clone().map(|r| player(m, r));
        AutoName { event_id, team: read.as_ref().and_then(|r| r.1.clone()), detail: read.map(|r| r.0) }
    };
    match who {
        Some(n) => {
            let auto = match &m.events[i] {
                e if e.user_who.is_none() => AutoName { event_id, detail: e.detail.clone(), team: e.team.clone() },
                _ => first_read(m),
            };
            let (name, team) = player(m, n.clone());
            let e = &mut m.events[i];
            (e.detail, e.team, e.user_who, e.user_locked) = (Some(name), team, Some(n), true);
            if kept.is_none() {
                s.auto_names.push(auto);
            }
        }
        None if m.events[i].user_who.is_some() => {
            let first = first_read(m);
            let auto = kept.map_or(first, |k| s.auto_names.remove(k));
            let (m, i) = find(s, |e| e.id == event_id)?;
            let e = &mut m.events[i];
            (e.detail, e.team, e.user_who) = (auto.detail, auto.team, None);
        }
        None => {}
    }
    s.sum_up();
    Ok(())
}

/// An elim, death or bookmark added by hand at a time.
pub fn add_event(s: &mut Session, t_ms: i64, kind: &str) -> Result<u32, String> {
    let kind = match kind {
        "elim" => EventKind::Elim,
        "death" => EventKind::Death,
        _ => EventKind::Bookmark,
    };
    let idx = s.matches.iter().rposition(|m| m.started_ms <= t_ms).unwrap_or(0);
    if s.matches.is_empty() {
        return Err("No matches in this game".into());
    }
    let id = s.next_event_id.max(1);
    s.next_event_id = id + 1;
    change(&mut s.matches[idx], kind, |m| {
        let at = m.events.partition_point(|e| (e.t_ms, e.id) <= (t_ms, id));
        m.events.insert(at, Event {
            id,
            t_ms,
            kind,
            detail: Some("Added manually".into()),
            raw_detail: None,
            team: None,
            source: Source::Manual,
            confidence: 1.0,
            status: EventStatus::Unverified,
            range_start_ms: None,
            user_locked: true,
            user_who: None,
        });
        at
    });
    s.sum_up();
    Ok(id)
}

fn find(s: &mut Session, is: impl Fn(&Event) -> bool) -> Result<(&mut Match, usize), String> {
    s.matches.iter_mut().find_map(|m| m.events.iter().position(&is).map(|i| (m, i))).ok_or_else(|| "Event not found".to_string())
}

/// Make one change to one event (`make` says which) and move the round's
/// number of its kind by what it did to the count.
fn change(m: &mut Match, kind: EventKind, make: impl FnOnce(&mut Match) -> usize) {
    let (stat, fill) = match kind {
        EventKind::Elim => ("elims", FillStat::Elims),
        EventKind::Death => ("deaths", FillStat::Deaths),
        EventKind::Assist => ("assists", FillStat::Assists),
        EventKind::Revive => ("revives", FillStat::Revives),
        _ => {
            make(m);
            return;
        }
    };
    let count = |m: &Match| m.events.iter().filter(|e| e.kind == kind && calibrate::in_totals(e)).count() as i64;
    let before = count(m);
    let i = make(m);
    let by = count(m) - before;
    if by == 0 {
        return;
    }
    let number = match kind {
        EventKind::Elim => &mut m.stats.elims,
        EventKind::Death => &mut m.stats.deaths,
        EventKind::Assist => &mut m.stats.assists,
        _ => &mut m.stats.revives,
    };
    let was = *number;
    *number += by;
    let now = *number;
    // Your own row: the round's number, or the board's if that was higher.
    // Taking one off never raises it (an end screen misread as 14 elims,
    // 2026-12-05 17:29).
    let board = m.scoreboards.iter().filter(|b| !b.rejected).filter_map(|b| b.row.get(stat)).max().unwrap_or(0);
    if let Some(row) = m.lobby.players.iter_mut().find(|p| p.is_player).and_then(|p| p.stats.as_mut()) {
        match row.get(stat) {
            Some(r) if r == was && by < 0 => row.set(stat, now.max(board.min(r))),
            Some(r) if r >= now => {}
            _ => row.set(stat, now),
        }
    }
    // The board's note on this number, where the events are what makes it.
    if was != before {
        return;
    }
    let windows = calibrate::board_windows(m, kind, stat, |_| true);
    if calibrate::in_totals(&m.events[i]) && windows.iter().any(|w| w.gap >= 0 && w.events.contains(&i)) {
        m.events[i].status = EventStatus::Confirmed;
    }
    m.stats.board_check.retain(|g| g.stat != stat);
    m.stats.board_check.extend(windows.iter().filter(|w| w.gap != 0).map(|w| BoardGap { stat: stat.into(), diff: w.gap, from_ms: w.from_ms, to_ms: w.to_ms, before_recording: false }));
    calibrate::sort_notes(&mut m.stats.board_check);
    let mates: Vec<String> = m.lobby.players.iter().filter(|p| !p.is_player).map(|p| p.name.clone()).collect();
    let yours = |f: &crate::session::BoardFill| f.stat == fill && !mates.contains(&f.player);
    let fresh = calibrate::board_fills(m).into_iter().filter(yours);
    let at = m.board_fills.iter().position(yours).unwrap_or(m.board_fills.len());
    m.board_fills.retain(|f| !yours(f));
    m.board_fills.splice(at..at, fresh);
}

/// Saved rounds that hold things today's rules would never say: two deaths a
/// second apart that both count, a duplicate they would count, a lobby and a
/// kill feed that name nobody the same way. Whatever works them out again
/// shows.
#[cfg(test)]
pub(crate) mod saved {
    use super::*;
    use crate::session::{BoardGap, Match, ScoreSnapshot, Stats};
    use crate::types::ScoreRow;

    pub fn ev(id: u32, t_ms: i64, kind: EventKind, detail: Option<&str>, status: EventStatus) -> Event {
        Event { id, t_ms, kind, detail: detail.map(Into::into), raw_detail: detail.map(|d| format!("{d}?")), team: detail.map(|_| "red".into()), source: Source::Killfeed, confidence: 0.9, status, range_start_ms: None, user_locked: false, user_who: None }
    }

    pub fn board(t_ms: i64, elims: i64, deaths: i64, assists: i64, revives: i64) -> ScoreSnapshot {
        ScoreSnapshot { t_ms, row: ScoreRow { elims: Some(elims), deaths: Some(deaths), assists: Some(assists), revives: Some(revives), ..Default::default() }, rejected: false, final_screen: false }
    }

    pub fn round(started_ms: i64) -> Match {
        use EventKind::*;
        use EventStatus::*;
        let at = |t: i64| started_ms + t;
        let id = (started_ms / 1_000_000) as u32 * 100;
        let mut lobby = crate::lobby::Lobby::default();
        lobby.players.push(crate::lobby::LobbyPlayer { name: "HotGerere".into(), team: Some("blue".into()), is_player: true, stats: Some(ScoreRow { elims: Some(3), deaths: Some(2), assists: Some(1), revives: Some(1), ..Default::default() }), ..Default::default() });
        lobby.players.push(crate::lobby::LobbyPlayer { name: "Marlow".into(), team: Some("red".into()), ..Default::default() });
        Match {
            index: 1,
            label: "Round 1".into(),
            started_ms,
            ended_ms: Some(at(600_000)),
            end_kind: None,
            end_text: None,
            events: vec![
                ev(id + 1, at(60_000), Elim, Some("Marlow"), Confirmed),
                ev(id + 2, at(100_000), Death, Some("Marlow"), Confirmed),
                ev(id + 3, at(101_000), Death, Some("Marlow"), Confirmed),
                ev(id + 4, at(200_000), Elim, None, Confirmed),
                ev(id + 5, at(260_000), Assist, Some("Marlow"), Confirmed),
                ev(id + 6, at(300_000), Revive, None, Confirmed),
                ev(id + 7, at(400_000), Elim, Some("Marlow"), Unverified),
                ev(id + 8, at(450_000), Death, Some("Marlow"), Duplicate),
                ev(id + 9, at(500_000), Elim, Some("Marlow"), Misread),
            ],
            scoreboards: vec![board(at(350_000), 2, 3, 1, 1)],
            stats: Stats { elims: 3, deaths: 2, assists: 1, revives: 1, calibrated: true, scoreboard_reads: 1, board_check: vec![BoardGap { stat: "deaths".into(), diff: 1, from_ms: at(0), to_ms: at(350_000), before_recording: false }], ..Default::default() },
            kills: Vec::new(),
            roster_reads: Vec::new(),
            chat: Vec::new(),
            own_wipes: Vec::new(),
            popup_heads: Vec::new(),
            lobby,
            map: Some("Monaco".into()),
            board_fills: Vec::new(), objectives: vec![], through_by: None, cash: Default::default(), plates: vec![], opening_clock: None, health: Default::default(), awards: vec![], steals: vec![],
        }
    }

    /// A game whose rounds the footage read, saved by an older version.
    pub fn game() -> Session {
        let mut s = Session::new(1_000_000, "HotGerere");
        s.ended_ms = Some(2_600_000);
        s.mode = Some("Quick Cash".into());
        s.map = Some("Monaco".into());
        s.round_reading_off = true;
        s.rounds = crate::postmatch::ROUNDS_VERSION;
        s.banners = crate::postmatch::BANNERS_VERSION;
        s.matches = vec![round(1_000_000), round(2_000_000)];
        s.matches[1].index = 2;
        s.matches[1].label = "Round 2".into();
        s.next_event_id = 900;
        s.totals = Stats { elims: 6, deaths: 4, assists: 2, revives: 2, calibrated: true, scoreboard_reads: 2, ..Default::default() };
        s.logic = 1;
        s
    }

    /// Everything the report says, to compare.
    pub fn all(s: &Session) -> serde_json::Value {
        serde_json::to_value(s).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::saved::{all, board, game};
    use crate::session::Stats;

    /// Where two reports differ.
    fn differ(a: &serde_json::Value, b: &serde_json::Value, at: &str, out: &mut Vec<String>) {
        use serde_json::Value::*;
        match (a, b) {
            (Object(x), Object(y)) => {
                for k in x.keys().chain(y.keys().filter(|k| !x.contains_key(*k))) {
                    differ(x.get(k).unwrap_or(&Null), y.get(k).unwrap_or(&Null), &format!("{at}/{k}"), out);
                }
            }
            (Array(x), Array(y)) if x.len() == y.len() => x.iter().zip(y).enumerate().for_each(|(i, (p, q))| differ(p, q, &format!("{at}/{i}"), out)),
            _ if a != b => out.push(at.to_string()),
            _ => {}
        }
    }
    fn changed(a: &Session, b: &Session) -> Vec<String> {
        let mut v = Vec::new();
        differ(&all(a), &all(b), "", &mut v);
        v
    }

    #[test]
    fn taking_an_event_off_moves_its_number_by_one_and_nothing_else() {
        let was = game();
        let mut s = was.clone();
        update_event(&mut s, 107, "remove").unwrap();
        assert_eq!((s.matches[0].stats.elims, s.matches[0].stats.deaths, s.totals.elims, s.totals.deaths), (2, 2, 5, 4));
        assert_eq!(changed(&was, &s), ["/matches/0/events/6/status", "/matches/0/events/6/user_locked", "/matches/0/lobby/players/0/stats/elims", "/matches/0/stats/elims", "/totals/elims"]);
        // Put back: the number is what it was.
        update_event(&mut s, 107, "restore").unwrap();
        assert_eq!(changed(&was, &s), ["/matches/0/events/6/user_locked"]);
    }

    #[test]
    fn taking_one_off_never_raises_your_row() {
        let mut was = game();
        was.matches[0].scoreboards.push(crate::session::ScoreSnapshot { final_screen: true, ..board(1_610_000, 14, 2, 1, 1) });
        let row = |s: &Session| s.matches[0].lobby.players[0].stats.as_ref().unwrap().elims;
        let mut s = was.clone();
        update_event(&mut s, 107, "remove").unwrap();
        assert_eq!((s.matches[0].stats.elims, row(&s)), (2, Some(3)));
        update_event(&mut s, 107, "restore").unwrap();
        assert_eq!((s.matches[0].stats.elims, row(&s)), (3, Some(3)));
    }

    #[test]
    fn confirming_an_event_changes_no_number() {
        let was = game();
        let mut s = was.clone();
        update_event(&mut s, 102, "confirm").unwrap();
        assert_eq!(changed(&was, &s), ["/matches/0/events/1/user_locked"]);
    }

    #[test]
    fn putting_back_a_set_aside_event_counts_it() {
        let was = game();
        let mut s = was.clone();
        update_event(&mut s, 208, "restore").unwrap();
        assert_eq!((s.matches[0].stats.deaths, s.matches[1].stats.deaths, s.totals.deaths, s.totals.elims), (2, 3, 5, 6));
    }

    #[test]
    fn an_added_death_is_one_more_death() {
        let was = game();
        let mut s = was.clone();
        add_event(&mut s, 1_150_000, "death").unwrap();
        assert_eq!((s.matches[0].stats.deaths, s.totals.deaths, s.matches[0].stats.elims, s.matches[1].stats.deaths), (3, 5, 3, 2));
        assert_eq!(s.matches[0].events.len(), 10);
        // The board counted a third one: its note is settled, and it agrees.
        assert!(s.matches[0].stats.board_check.is_empty(), "{:?}", s.matches[0].stats.board_check);
        assert_eq!(s.matches[0].events.iter().find(|e| e.t_ms == 1_150_000).map(|e| e.status), Some(EventStatus::Confirmed));
        add_event(&mut s, 1_160_000, "bookmark").unwrap();
        assert_eq!((s.totals.elims, s.totals.deaths), (6, 5));
    }

    #[test]
    fn naming_an_event_changes_its_name_only() {
        let was = game();
        let mut s = was.clone();
        set_event_who(&mut s, 104, Some(" marlow ".into())).unwrap();
        assert_eq!((s.matches[0].events[3].detail.as_deref(), s.matches[0].events[3].team.as_deref()), (Some("Marlow"), Some("red")));
        assert!(changed(&was, &s).iter().all(|c| c.starts_with("/matches/0/events/3/") || c.starts_with("/auto_names")), "{:?}", changed(&was, &s));
        // Back to automatic: the name it had, which was none.
        set_event_who(&mut s, 104, None).unwrap();
        assert_eq!(changed(&was, &s), ["/matches/0/events/3/user_locked"]);
        // Named twice by hand: still the automatic one.
        set_event_who(&mut s, 101, Some("JO".into())).unwrap();
        set_event_who(&mut s, 101, Some("Nobody Known".into())).unwrap();
        assert_eq!((s.matches[0].events[0].detail.as_deref(), s.matches[0].events[0].team.as_deref()), (Some("Nobody Known"), None));
        set_event_who(&mut s, 101, None).unwrap();
        assert_eq!((s.matches[0].events[0].detail.as_deref(), s.matches[0].events[0].team.as_deref()), (Some("Marlow"), Some("red")));
    }

    #[test]
    fn a_name_given_before_the_automatic_one_was_kept_goes_back_to_the_first_read() {
        let mut s = game();
        let e = &mut s.matches[0].events[0];
        (e.detail, e.team, e.user_who, e.raw_detail) = (Some("JO".into()), None, Some("JO".into()), Some("marlow".into()));
        set_event_who(&mut s, 101, None).unwrap();
        let e = &s.matches[0].events[0];
        assert_eq!((e.detail.as_deref(), e.team.as_deref(), &e.user_who), (Some("Marlow"), Some("red"), &None));
        assert!(s.auto_names.is_empty());
    }

    #[test]
    fn the_boards_numbers_of_a_round_never_read_stay() {
        // Read live by an old version: the board said 10/6/2/4, nothing else.
        let mut was = game();
        was.round_reading_off = false;
        was.rounds = 0;
        was.banners = 0;
        was.matches.truncate(1);
        let m = &mut was.matches[0];
        m.events.clear();
        m.scoreboards = vec![board(1_590_000, 10, 6, 2, 4)];
        m.stats = Stats { elims: 10, deaths: 6, assists: 2, revives: 4, calibrated: true, scoreboard_reads: 1, ..Default::default() };
        was.totals = m.stats.clone();
        let mut s = was.clone();
        s.bring_up_to_date(&[]);
        assert_eq!(changed(&was, &s), ["/logic"]);
        // One added by hand is one more, not the only one.
        add_event(&mut s, 1_100_000, "elim").unwrap();
        assert_eq!((s.totals.elims, s.totals.deaths, s.totals.assists, s.totals.revives), (11, 6, 2, 4));
        assert!(s.matches[0].stats.board_check.is_empty(), "{:?}", s.matches[0].stats.board_check);
    }

    #[test]
    fn a_new_version_of_the_app_leaves_the_rounds_as_they_were_read() {
        let was = game();
        let mut s = was.clone();
        s.bring_up_to_date(&[]);
        assert_eq!(changed(&was, &s), ["/logic"]);
    }

    #[test]
    fn a_results_screen_read_later_leaves_the_rounds_alone() {
        use crate::types::Signal;
        let mut was = game();
        was.mode = Some("Ranked".into());
        let mut s = was.clone();
        crate::session::apply_placement(&mut s, 1);
        crate::session::apply_rs_update(&mut s, &Signal::RsUpdate { t: 2_700_000, base: Some(100), perf: Some(5), rs: Some(20_000) });
        assert_eq!(s.ranked.as_ref().and_then(|r| r.placement_read), Some(1));
        assert_eq!((s.matches[0].stats.clone(), s.matches[1].stats.clone(), s.totals.clone()), (was.matches[0].stats.clone(), was.matches[1].stats.clone(), was.totals.clone()));
        assert_eq!(all(&was)["matches"][0]["events"], all(&s)["matches"][0]["events"]);
        assert_eq!(all(&was)["matches"][0]["lobby"], all(&s)["matches"][0]["lobby"]);
    }

    #[test]
    fn after_a_crash_only_the_open_round_is_worked_out() {
        let mut was = game();
        was.ended_ms = None;
        (was.round_reading_off, was.rounds, was.banners) = (false, 0, 0);
        was.matches[1].ended_ms = None;
        let mut s = was.clone();
        s.close_interrupted();
        assert_eq!(s.ended_ms, Some(2_500_000));
        assert_eq!(all(&was)["matches"][0]["events"], all(&s)["matches"][0]["events"]);
        assert_eq!(s.matches[0].stats, was.matches[0].stats);
        // The open one is: what was set aside in it is weighed again, and
        // the third death, which its board counts, stands.
        assert!(s.matches[1].events.iter().all(|e| !matches!(e.status, EventStatus::Duplicate | EventStatus::Misread)), "{:?}", s.matches[1].events);
        assert_eq!((s.matches[0].stats.deaths, s.matches[1].stats.deaths), (2, 3));
        assert_eq!(s.totals.deaths, s.matches[0].stats.deaths + s.matches[1].stats.deaths);
    }

    // --- A change by hand, then the recording read (again).

    use crate::lobby::RosterRow;
    use crate::session::{take_round_signals, Match};
    use crate::types::{ScoreRow, Signal};

    const BLUE: [u8; 3] = [0, 133, 187];
    const PINK: [u8; 3] = [230, 40, 140];

    fn board_names() -> Signal {
        let row = |n: &str, rgb: Option<[u8; 3]>, own| RosterRow { name: n.into(), rgb, own, stats: ScoreRow::default(), build: None, tag: None, rs: None, cells: false, drawn: None, y: None };
        Signal::Roster { t: 10_000, rows: vec![row("HOTGERERE", None, true), row("DOLRCIHOHYCUULZ", Some(BLUE), false), row("SUTULONIM", Some(PINK), false), row("ROO_ZROMPV", Some(PINK), false)], teams: vec![] }
    }
    fn feed_row(t: i64, killer: &str, victim: &str) -> Signal {
        let rgb = |n: &str| Some(if ["HotGerere", "DolrcihOhYcuulz"].contains(&n) { BLUE } else { PINK });
        Signal::Kill { t, killer: killer.into(), victim: victim.into(), killer_rgb: rgb(killer), victim_rgb: rgb(victim), second: false, reads: vec![], seen: 3, video: 0, icon: None, at: vec![] }
    }
    fn elim(t: i64, who: &str) -> [Signal; 2] {
        [Signal::Elim { t, victim: Some(who.into()), source: Source::Merged, confidence: 0.9 }, feed_row(t + 300, "HotGerere", who)]
    }
    fn death(t: i64, by: &str) -> [Signal; 2] {
        [Signal::Death { t, killer: Some(by.into()), source: Source::Merged, confidence: 0.9 }, feed_row(t - 300, by, "HotGerere")]
    }

    /// Three elims, two of them 4 s apart, two deaths, a revive and an elim
    /// only its pop-up showed.
    fn footage() -> Vec<Signal> {
        let mut v = vec![board_names()];
        v.extend(elim(100_000, "Sutulonim"));
        v.extend(elim(104_000, "Roo_Zrompv"));
        v.extend(death(200_000, "Sutulonim"));
        // Its death screen read again.
        v.push(Signal::Death { t: 206_000, killer: Some("Sutulonim".into()), source: Source::DeathScreen, confidence: 0.6 });
        v.extend(elim(300_000, "Sutulonim"));
        v.extend([Signal::Revive { t: 350_000, name: None }, feed_row(350_500, "HotGerere", "DolrcihOhYcuulz")]);
        v.extend(death(400_000, "Roo_Zrompv"));
        v.push(Signal::Elim { t: 500_000, victim: None, source: Source::Popup, confidence: 0.7 });
        v.sort_by_key(|s| s.t());
        v
    }
    fn read_from(sigs: &[Signal]) -> Session {
        let mut s = Session::new(0, "HotGerere");
        s.ended_ms = Some(600_000);
        s.mode = Some("Quick Cash".into());
        s.round_reading_off = true;
        s.rounds = crate::postmatch::ROUNDS_VERSION;
        let mut m: Match = super::saved::round(0);
        (m.events, m.scoreboards, m.stats, m.lobby) = (Vec::new(), Vec::new(), Stats::default(), Default::default());
        s.matches = vec![m];
        assert!(take_round_signals(&mut s, sigs));
        s
    }
    fn numbers(s: &Session) -> [i64; 4] {
        let t = &s.totals;
        [t.elims, t.deaths, t.assists, t.revives]
    }

    #[test]
    fn an_event_taken_off_stays_off_when_the_recording_is_read_again() {
        let was = read_from(&footage());
        assert_eq!(numbers(&was), [4, 2, 0, 1], "{:?}", was.matches[0].events);
        let live: Vec<Event> = was.matches[0].events.iter().filter(|e| calibrate::in_totals(e)).cloned().collect();
        assert_eq!(live.len(), 7);
        for e in live {
            let mut s = was.clone();
            update_event(&mut s, e.id, "remove").unwrap();
            let now = numbers(&s);
            assert_eq!(now.iter().sum::<i64>(), 6);
            for _ in 0..2 {
                take_round_signals(&mut s, &footage());
                assert_eq!(numbers(&s), now, "{:?} at {} taken off, then read again: {:?}", e.kind, e.t_ms, s.matches[0].events);
            }
            // Worked out again without a read: the same.
            s.recompute();
            assert_eq!(numbers(&s), now, "{:?} at {}", e.kind, e.t_ms);
            // It can still be put back.
            update_event(&mut s, e.id, "restore").unwrap();
            assert_eq!(numbers(&s), [4, 2, 0, 1], "{:?} at {}", e.kind, e.t_ms);
        }
    }

    /// The same player killed twice within seconds (revived in between, two
    /// rows): the one taken off is that one, the other stays.
    #[test]
    fn of_two_close_kills_of_one_player_only_the_one_taken_off_goes() {
        let mut sigs = vec![board_names()];
        sigs.extend(elim(100_000, "Sutulonim"));
        sigs.extend(elim(106_000, "Sutulonim"));
        // Two rows up at once, by the feed's stack order.
        if let Some(Signal::Kill { second, .. }) = sigs.last_mut() {
            *second = true;
        }
        let was = read_from(&sigs);
        let times = |s: &Session| -> Vec<i64> { s.matches[0].events.iter().filter(|e| calibrate::in_totals(e)).map(|e| e.t_ms / 1_000).collect() };
        assert_eq!(times(&was), [100, 106], "{:?}", was.matches[0].events);
        // Read again whole, or with one of the two seen in the feed only.
        for lost in [0, 100_000, 106_000] {
            let again: Vec<Signal> = sigs.iter().filter(|x| !matches!(x, Signal::Elim { t, .. } if *t == lost)).cloned().collect();
            for (i, left) in [(0, 106), (1, 100)] {
                let mut s = was.clone();
                let id = s.matches[0].events[i].id;
                update_event(&mut s, id, "remove").unwrap();
                assert_eq!(times(&s), [left]);
                for _ in 0..2 {
                    take_round_signals(&mut s, &again);
                    assert_eq!((times(&s), numbers(&s)), (vec![left], [1, 0, 0, 0]), "without the pop-up at {lost}: {:?}", s.matches[0].events);
                }
                s.recompute();
                assert_eq!(times(&s), [left]);
            }
        }
    }

    /// A death read late off a covered feed has its banner's time; read again,
    /// it is first found where its row was read.
    #[test]
    fn a_death_at_its_banners_time_stays_off_when_the_recording_is_read_again() {
        use crate::session::DeathBanner;
        let mut sigs = vec![board_names()];
        sigs.extend(death(409_000, "Roo_Zrompv"));
        let mut s = read_from(&sigs);
        s.banners = 1;
        s.death_banners = vec![DeathBanner { start_ms: 400_000, end_ms: 404_000, fresh: Some(true), killer: None }];
        s.recompute();
        assert_eq!(s.matches[0].events.iter().map(|e| e.t_ms).collect::<Vec<_>>(), [400_000]);
        let id = s.matches[0].events[0].id;
        update_event(&mut s, id, "remove").unwrap();
        assert_eq!(numbers(&s), [0; 4]);
        for banners in [0, 1] {
            s.banners = banners;
            take_round_signals(&mut s, &sigs);
            assert_eq!(numbers(&s), [0; 4], "{:?}", s.matches[0].events);
        }
    }

    /// Nor does its death banner bring it back.
    #[test]
    fn a_death_taken_off_keeps_its_banner() {
        use crate::session::{unclaimed_banners, DeathBanner};
        let mut s = read_from(&footage());
        s.banners = 1;
        s.death_banners = vec![200_000, 400_000].into_iter().map(|t| DeathBanner { start_ms: t, end_ms: t + 3_000, fresh: Some(true), killer: None }).collect();
        assert!(unclaimed_banners(&s).is_empty());
        let id = s.matches[0].events.iter().find(|e| e.kind == EventKind::Death && e.t_ms == 400_000).unwrap().id;
        update_event(&mut s, id, "remove").unwrap();
        assert!(unclaimed_banners(&s).is_empty());
    }

    #[test]
    fn an_event_added_by_hand_counts_once_when_the_recording_is_read_again() {
        // The first read missed the elim at 107 s (3 s after the one before)
        // and the death at 460 s; the owner adds them.
        let mut s = read_from(&footage());
        add_event(&mut s, 108_000, "elim").unwrap();
        add_event(&mut s, 462_000, "death").unwrap();
        assert_eq!(numbers(&s), [5, 3, 0, 1]);
        // Missed again: they stay.
        take_round_signals(&mut s, &footage());
        assert_eq!(numbers(&s), [5, 3, 0, 1], "{:?}", s.matches[0].events);
        // Found this time: one each, not two.
        let mut better = footage();
        better.extend(elim(107_000, "Sutulonim"));
        better.extend(death(460_000, "Sutulonim"));
        better.sort_by_key(|x| x.t());
        for _ in 0..2 {
            take_round_signals(&mut s, &better);
            assert_eq!(numbers(&s), [5, 3, 0, 1], "{:?}", s.matches[0].events);
        }
        s.recompute();
        assert_eq!(numbers(&s), [5, 3, 0, 1]);
    }

    #[test]
    fn a_confirmed_or_named_event_counts_once_when_the_recording_is_read_again() {
        let was = read_from(&footage());
        for (i, e) in was.matches[0].events.iter().enumerate() {
            let mut s = was.clone();
            update_event(&mut s, e.id, "confirm").unwrap();
            if matches!(e.kind, EventKind::Elim | EventKind::Death) {
                set_event_who(&mut s, e.id, Some("Someone Else".into())).unwrap();
            }
            for _ in 0..2 {
                take_round_signals(&mut s, &footage());
                assert_eq!(numbers(&s), numbers(&was), "event {i} {:?} at {}: {:?}", e.kind, e.t_ms, s.matches[0].events);
            }
            let now = s.matches[0].events.iter().find(|x| x.id == e.id).unwrap();
            assert!(now.user_locked && (now.user_who.is_none() || now.detail.as_deref() == Some("Someone Else")));
        }
    }

    // --- Two halves of one game joined.

    #[test]
    fn joining_two_halves_works_out_the_round_across_the_seam_only() {
        let was = game();
        let mut s = was.clone();
        s.bring_up_to_date(&[2_300_000]);
        assert_eq!(all(&was)["matches"][0], all(&s)["matches"][0]);
        // The round across the seam is worked out: what was set aside in it
        // is weighed again.
        assert!(s.matches[1].events.iter().all(|e| e.status != EventStatus::Misread));
        assert_eq!(s.totals.deaths, s.matches[0].stats.deaths + s.matches[1].stats.deaths);
    }

    #[test]
    fn two_read_halves_joined_are_not_read_again() {
        let half = |from: i64, to: i64| {
            let mut s = read_from(&footage().into_iter().filter(|x| (from..to).contains(&x.t()) || matches!(x, Signal::Roster { .. })).collect::<Vec<_>>());
            (s.started_ms, s.ended_ms) = (from, Some(to));
            (s.matches[0].started_ms, s.matches[0].ended_ms) = (from, Some(to));
            (s.banners, s.reads) = (1, crate::postmatch::READS_VERSION);
            s.chunks = vec![crate::session::ChunkRef::new(format!("{from}.mp4"), from, to)];
            s
        };
        let (mut first, mut rest) = (half(0, 320_000), half(330_000, 600_000));
        // Each has a stretch its recording had no picture of.
        (first.unread, rest.unread) = (vec![(300_000, 310_000)], vec![(400_000, 410_000)]);
        (first.unread_parts, rest.unread_parts) = (vec!["5:00 to 5:10 of Round 1".into()], vec!["1:10 to 1:20 of Round 1".into()]);
        let sum: Vec<i64> = numbers(&first).iter().zip(numbers(&rest)).map(|(a, b)| a + b).collect();
        let mut s = first.clone();
        crate::session::merge_continuation(&mut s, &rest);
        s.bring_up_to_date(&[330_000]);
        assert!(s.rounds > 0 && s.banners > 0 && !s.rounds_to_come(), "it would be read again");
        assert_eq!(numbers(&s).to_vec(), sum, "{:?}", s.matches[0].events);
        // The time between them too, when nothing was recorded.
        assert_eq!(s.unread, [(-20_000, 0), (300_000, 310_000), (320_000, 330_000), (400_000, 410_000), (600_000, 620_000)]);
        assert_eq!(s.unread_parts, ["5:00 to 5:10 of Round 1", "6:40 to 6:50 of Round 1"]);
        // One of them not read yet: the game still has to be.
        let mut s = first;
        let mut unread = rest;
        unread.rounds = 0;
        unread.kept = true;
        crate::session::merge_continuation(&mut s, &unread);
        assert!(s.rounds_to_come());
        assert!(s.kept, "one half kept: so is the game");
    }
}
