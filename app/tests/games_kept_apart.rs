//! Which reports stay games of their own (`Store::upgrade_sessions`). The
//! review of 2026-12-22 found two ways to lose one: two Quick Cash games in a
//! row joined into one, and a game left early set aside as the results screens
//! of the game before it.

use finals_core::lobby::{KillRec, LobbyPlayer};
use finals_core::session::{Event, EventKind, EventStatus, HUD_NEVER_SEEN, Match, ScoreSnapshot, Session, Stats};
use finals_core::store::Store;
use finals_core::types::{EndKind, ScoreRow, Source};

const T0: i64 = 1_798_000_000_000;
const S: i64 = 1_000;

fn store(name: &str) -> Store {
    let dir = std::env::temp_dir().join(format!("finals_apart_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    Store::new(&dir).unwrap()
}

/// A Quick Cash game recorded and read as the app does it now.
fn game(from: i64, secs: i64) -> Session {
    let mut s = Session::new(from, "Me");
    let to = from + secs * S;
    s.mode = Some("Quick Cash".into());
    s.ended_ms = Some(to);
    s.result = Some(EndKind::Victory);
    s.round_reading_off = true;
    s.chunks.push(finals_core::session::ChunkRef::new(format!("{from}.mp4"), from - 10 * S, to + 10 * S));
    let m = serde_json::json!({ "index": 1, "label": "Match 1", "started_ms": from, "ended_ms": to, "end_kind": "victory", "end_text": null, "events": [], "scoreboards": [], "stats": Stats::default() });
    s.matches.push(serde_json::from_value::<Match>(m).unwrap());
    read(&mut s);
    s
}
/// Its recording read, by the version of today.
fn read(s: &mut Session) {
    (s.rounds, s.looks, s.banners, s.reads) = (2, 1, 1, finals_core::postmatch::READS_VERSION);
}
fn unread(s: &mut Session) {
    (s.rounds, s.looks, s.banners, s.reads) = (0, 0, 0, 0);
}
/// Left or crashed: no end, no result, no mode.
fn cut_short(mut s: Session) -> Session {
    (s.mode, s.result, s.matches[0].end_kind) = (None, None, None);
    s
}
fn kill(t: i64, victim: &str) -> KillRec {
    KillRec { t_ms: t, killer_raw: "Me".into(), victim_raw: victim.into(), killer_rgb: Some([0, 133, 187]), victim_rgb: Some([240, 110, 0]), second: true, ..Default::default() }
}
fn elim(id: u32, t: i64) -> Event {
    Event { id, t_ms: t, kind: EventKind::Elim, detail: None, raw_detail: None, team: None, source: Source::Popup, confidence: 0.7, status: EventStatus::Unverified, range_start_ms: None, user_locked: false, user_who: None }
}
fn board(t: i64, [e, a, d, r]: [i64; 4]) -> ScoreSnapshot {
    ScoreSnapshot { t_ms: t, row: ScoreRow { elims: Some(e), assists: Some(a), deaths: Some(d), revives: Some(r), ..Default::default() }, rejected: false, final_screen: false }
}
fn players(names: &[&str]) -> Vec<LobbyPlayer> {
    names.iter().map(|n| LobbyPlayer { name: (*n).into(), team: Some("orange".into()), confirmed: true, ..Default::default() }).collect()
}

/// The reports left, oldest first, after the app has looked them over.
fn left(name: &str, games: &[&Session]) -> Vec<Session> {
    let st = store(name);
    games.iter().for_each(|s| st.save_session(s).unwrap());
    st.upgrade_sessions();
    let mut all = st.list_sessions();
    all.sort_by_key(|s| s.started_ms);
    let gone = std::fs::read_dir(st.root.join("backups/echoes")).map(|d| d.count()).unwrap_or(0);
    assert_eq!(all.len() + gone, games.len(), "what goes is kept in backups");
    let _ = std::fs::remove_dir_all(&st.root);
    all
}

/// Monaco, 2026-12-04 14:51: the clock was read once, 17:57 after 6 s, and the
/// next game's clock begins there again.
#[test]
fn two_games_in_a_row_stay_two() {
    let mut a = game(T0, 803);
    a.clock_marks = vec![(T0 + 6 * S, 1_077)];
    a.matches[0].kills = vec![kill(T0 + 100 * S, "Pax")];
    let from = T0 + 923 * S;
    for (into, clock) in [(5, 1_078), (6, 1_077), (8, 1_075), (20, 1_063), (60, 1_023)] {
        let mut b = game(from, 700);
        b.clock_marks = vec![(from + into * S, clock)];
        b.matches[0].kills = vec![kill(from + 50 * S, "Pia")];
        let all = left("two", &[&a, &b]);
        assert_eq!(all.iter().map(|s| s.matches[0].kills.len()).collect::<Vec<_>>(), [1, 1], "first clock {clock}");
        // Not read yet, as they are right after the second one.
        unread(&mut b);
        assert_eq!(left("two", &[&a, &b]).len(), 2);
    }
}

/// The app closed in the middle of a game and started again.
fn halves() -> (Session, Session) {
    let mut a = game(T0, 300);
    (a.result, a.matches[0].end_kind) = (None, None);
    let mut b = game(T0 + 330 * S, 400);
    a.clock_marks = vec![(T0 + 6 * S, 1_077)];
    b.clock_marks = vec![(T0 + 340 * S, 743)];
    // The files meet; a kill between the two is in both reads.
    a.chunks[0].end_ms = T0 + 315 * S;
    a.matches[0].kills = vec![kill(T0 + 100 * S, "Pax"), kill(T0 + 312 * S, "Pia")];
    b.chunks[0].start_ms = T0 + 311 * S;
    b.matches[0].kills = vec![kill(T0 + 312 * S + 300, "Pia"), kill(T0 + 318 * S, "Pax"), kill(T0 + 500 * S, "Pia")];
    (a, b)
}

#[test]
fn a_game_the_app_was_restarted_in_is_one_again() {
    let (a, b) = halves();
    let times = |s: &Session| s.matches[0].kills.iter().map(|k| (k.t_ms - T0) / S).collect::<Vec<_>>();
    let all = left("halves", &[&a, &b]);
    assert_eq!(all.len(), 1);
    assert_eq!((all[0].ended_ms, all[0].result, all[0].chunks.len()), (b.ended_ms, b.result, 2));
    assert_eq!(times(&all[0]), [100, 312, 318, 500], "the one both reads have counts once");
    assert!(!all[0].rounds_to_come(), "both halves were read");
    // The clock stood still for a minute in between.
    let paused = Session { clock_marks: vec![(T0 + 340 * S, 743 + 60)], ..b.clone() };
    assert_eq!(left("halves", &[&a, &paused]).len(), 1);
    // Each waits until both are read.
    for n in 0..2 {
        let mut s = [a.clone(), b.clone()];
        unread(&mut s[n]);
        assert_eq!(left("halves", &[&s[0], &s[1]]).len(), 2);
    }
}

#[test]
fn anything_that_speaks_against_it_keeps_two_games() {
    let (a, b) = halves();
    let with = |f: &dyn Fn(&mut Session, &mut Session)| {
        let (mut a, mut b) = (a.clone(), b.clone());
        f(&mut a, &mut b);
        left("against", &[&a, &b]).len()
    };
    assert_eq!(with(&|a, b| (a.map, b.map) = (Some("Monaco".into()), Some("Monaco".into()))), 1);
    assert_eq!(with(&|a, b| (a.map, b.map) = (Some("Monaco".into()), Some("Seoul".into()))), 2);
    let boards = |to: [i64; 4]| {
        with(&move |a: &mut Session, b: &mut Session| {
            a.matches[0].scoreboards = vec![board(T0 + 250 * S, [4, 1, 2, 0])];
            b.matches[0].scoreboards = vec![board(T0 + 400 * S, to)];
        })
    };
    assert_eq!((boards([5, 1, 2, 0]), boards([1, 0, 0, 0])), (1, 2));
    let lobby = |names: &'static [&'static str]| {
        with(&move |a: &mut Session, b: &mut Session| {
            a.matches[0].lobby.players = players(&["Pax", "Pia", "Quill", "Rook", "Sable"]);
            b.matches[0].lobby.players = players(names);
        })
    };
    // One left, one is read a letter off.
    assert_eq!(lobby(&["Pax", "Pia", "Qui1l", "Rook", "Tundra"]), 1);
    assert_eq!(lobby(&["Umbra", "Vale", "Wren", "Rook", "Tundra"]), 2);
}

/// Tournament, 2026-12-22 20:19, then a game left after not two minutes.
#[test]
fn a_game_left_early_stays_a_game() {
    let a = game(T0, 600);
    let from = T0 + 737 * S;
    for secs in [40, 115] {
        let mut b = cut_short(game(from, secs));
        // Before its read nothing tells it from the results screens.
        unread(&mut b);
        assert_eq!(left("early", &[&a, &b]).len(), 2, "{secs} s, not read");
        // Nor if the read failed, or its video went before it.
        b.read_problem = Some("not read".into());
        assert_eq!(left("early", &[&a, &b]).len(), 2);
        (b.footage_deleted, b.read_problem) = (true, None);
        b.chunks.clear();
        assert_eq!(left("early", &[&a, &b]).len(), 2);
        // Read: a kill, somebody else's too, or the match clock says so.
        let b = cut_short(game(from, secs));
        let with = |f: &dyn Fn(&mut Session)| {
            let mut b = b.clone();
            f(&mut b);
            left("early", &[&a, &b]).len()
        };
        assert_eq!(with(&|b| b.matches[0].kills = vec![kill(from + 30 * S, "Pax")]), 2);
        assert_eq!(with(&|b| b.matches[0].events = vec![elim(1, from + 30 * S)]), 2);
        assert_eq!(with(&|b| b.clock_marks = vec![(from + 6 * S, 1_077)]), 2);
        assert_eq!(with(&|b| b.matches[0].scoreboards = vec![board(from + 20 * S, [0, 0, 0, 0])]), 2);
        // Nothing of a match: the practice range (2026-12-22 20:14), a menu.
        assert_eq!(with(&|_| ()), 1);
        assert_eq!(with(&|b| b.clock_marks = vec![(from + 5 * S, 12)]), 1, "a countdown between games");
    }
}

/// What the rule was made for: the results screens read as a game.
#[test]
fn the_results_screens_are_no_game() {
    let mut a = game(T0, 672);
    a.mode = None;
    a.clock_marks = vec![(T0 + 6 * S, 1_077)];
    a.matches[0].kills = vec![kill(T0 + 670 * S, "Pax")];
    a.matches[0].scoreboards = vec![board(T0 + 600 * S, [9, 2, 3, 1])];
    let from = T0 + 682 * S;
    let mut echo = game(from, 90);
    (echo.result, echo.hud_problem) = (None, Some(HUD_NEVER_SEEN.into()));
    // The last game's end, its board and its clock, and a word like an elim.
    let m = &mut echo.matches[0];
    m.kills = vec![kill(T0 + 670 * S, "Pax"), kill(T0 + 676 * S, "Pia"), KillRec { killer_raw: "EXTRACTED".into(), victim_raw: "x".into(), t_ms: from + 9 * S, ..Default::default() }];
    m.scoreboards = vec![board(from + 40 * S, [10, 2, 3, 1])];
    m.events = vec![elim(1, from + 9 * S), elim(2, T0 + 671 * S), elim(3, T0 + 676 * S)];
    echo.clock_marks = vec![(from + 5 * S, 1_077 - 660)];
    let all = left("echo", &[&a, &echo]);
    assert_eq!(all.len(), 1);
    assert_eq!((all[0].id.as_str(), all[0].mode.as_deref()), (a.id.as_str(), Some("Quick Cash")), "it knew the mode");
    assert_eq!(all[0].matches[0].kills.len(), 1);
    // Nothing recorded of it: as before.
    unread(&mut echo);
    echo.chunks.clear();
    (echo.matches[0].kills, echo.matches[0].scoreboards) = (vec![], vec![]);
    assert_eq!(left("echo", &[&a, &echo]).len(), 1);
}

/// `GAMES=<folder of reports> cargo test --test games_kept_apart -- --ignored`:
/// copies of saved reports, looked over: which are left (`GAMES_OUT`).
#[test]
#[ignore]
fn saved_games() {
    let st = store("saved");
    for f in std::fs::read_dir(std::env::var("GAMES").unwrap()).unwrap().flatten() {
        std::fs::copy(f.path(), st.root.join("sessions").join(f.file_name())).unwrap();
    }
    st.upgrade_sessions();
    let mut out: Vec<String> = st.list_sessions().iter().map(|s| format!("{} {} {} {}/{}/{}/{} {}", s.id, s.matches.len(), (s.ended_ms.unwrap_or(0) - s.started_ms) / S, s.totals.elims, s.totals.deaths, s.totals.assists, s.totals.revives, s.result.map_or("-".into(), |r| format!("{r:?}")))).collect();
    out.sort();
    std::fs::write(std::env::var("GAMES_OUT").unwrap(), out.join("\n")).unwrap();
    let _ = std::fs::remove_dir_all(&st.root);
}
