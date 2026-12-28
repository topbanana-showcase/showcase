//! Names that make trouble (tests of `lobby`, `session` and `detector`):
//! names like yours, names ending in numbers, names that are club tags.

#[cfg(test)]
mod tests {
    use crate::detector::Detector;
    use crate::hud::HudProfile;
    use crate::lobby::{KillRec, RosterRead, RosterRow};
    use crate::session::{Event, EventKind, EventStatus, Match, Session};
    use crate::types::{OcrLine, OcrWord, ScoreRow, Signal, Source};

    const BLUE: [u8; 3] = [0, 133, 187];
    const ORANGE: [u8; 3] = [240, 110, 0];

    fn row(name: &str, rgb: Option<[u8; 3]>) -> RosterRow {
        RosterRow { name: name.into(), rgb, own: rgb.is_none(), stats: ScoreRow::default(), build: None, tag: None, rs: None, cells: true, drawn: None, y: None }
    }

    fn kill(t_ms: i64, k: &str, kc: [u8; 3], v: &str, vc: [u8; 3]) -> KillRec {
        KillRec { t_ms, killer_raw: k.into(), victim_raw: v.into(), killer_rgb: Some(kc), victim_rgb: Some(vc), second: true, ..Default::default() }
    }

    fn event(id: u32, t_ms: i64, kind: EventKind, who: &str) -> Event {
        Event { id, t_ms, kind, detail: Some(who.into()), raw_detail: Some(who.into()), team: None, source: Source::Killfeed, confidence: 0.75, status: EventStatus::Unverified, range_start_ms: None, user_locked: false, user_who: None }
    }

    /// One round of ten minutes with `boards` boards of these rows.
    fn game(player: &str, rows: &[RosterRow], boards: i64, kills: Vec<KillRec>, events: Vec<Event>) -> Session {
        let mut s = Session::new(0, player);
        s.matches.push(Match {
            index: 1,
            label: "Match 1".into(),
            started_ms: 0,
            ended_ms: Some(600_000),
            end_kind: None,
            end_text: None,
            events,
            scoreboards: vec![],
            stats: Default::default(),
            kills,
            roster_reads: (0..boards).map(|i| RosterRead { t_ms: 10_000 + 100_000 * i, rows: rows.to_vec(), teams: vec![] }).collect(),
            chat: vec![],
            own_wipes: vec![],
            popup_heads: vec![],
            lobby: Default::default(),
            map: None,
            board_fills: vec![],
            objectives: vec![],
            through_by: None,
            cash: Default::default(),
            plates: vec![],
            opening_clock: None, health: Default::default(), awards: vec![], steals: vec![],
        });
        s.recompute();
        s
    }

    /// Your events of one kind that count: when, and whom they name.
    fn mine(s: &Session, kind: EventKind) -> Vec<(i64, String)> {
        s.matches[0].events.iter().filter(|e| e.kind == kind && !matches!(e.status, EventStatus::Removed | EventStatus::Duplicate | EventStatus::Misread)).map(|e| (e.t_ms, e.detail.clone().unwrap_or_default().to_uppercase())).collect()
    }

    /// The names of the kills as shown.
    fn sides(s: &Session) -> Vec<(String, String)> {
        let up = |n: &Option<String>| n.clone().unwrap_or_default().to_uppercase();
        s.matches[0].kills.iter().map(|k| (up(&k.killer), up(&k.victim))).collect()
    }

    fn two_teams(own: &str, mates: [&str; 2]) -> Vec<RosterRow> {
        vec![row(own, None), row(mates[0], Some(BLUE)), row(mates[1], Some(BLUE)), row("SEKE", Some(ORANGE)), row("GMISSZV", Some(ORANGE)), row("BOLIDZPUIK", Some(ORANGE))]
    }

    fn s(a: &str, b: &str) -> (String, String) {
        (a.into(), b.into())
    }

    /// A teammate whose name begins with yours: his kills and deaths are his,
    /// also those the reader took for yours by their likeness.
    #[test]
    fn a_teammate_with_a_name_like_yours_is_not_you() {
        for (me, mate) in [("Pofe", "PofeHips"), ("Player1", "Player2"), ("Steve", "Stevo")] {
            let kills = vec![
                kill(60_000, me, BLUE, "Seke", ORANGE),
                kill(100_000, mate, BLUE, "Gmisszv", ORANGE),
                kill(200_000, "Bolidzpuik", ORANGE, mate, BLUE),
                kill(300_000, "Bolidzpuik", ORANGE, me, BLUE),
            ];
            let events = vec![event(1, 60_000, EventKind::Elim, "SEKE"), event(2, 100_000, EventKind::Elim, "GMISSZV"), event(3, 200_000, EventKind::Death, "BOLIDZPUIK"), event(4, 300_000, EventKind::Death, "BOLIDZPUIK")];
            let mut g = game(me, &two_teams(&me.to_uppercase(), [&mate.to_uppercase(), "KUURAKZAZZUH"]), 2, kills, events);
            for _ in 0..2 {
                assert_eq!(mine(&g, EventKind::Elim), vec![(60_000, "SEKE".to_string())], "{me}");
                assert_eq!(mine(&g, EventKind::Death), vec![(300_000, "BOLIDZPUIK".to_string())], "{me}");
                g.recompute();
            }
        }
    }

    /// His kill confirms your assist as any teammate's does.
    #[test]
    fn a_teammate_with_a_name_like_yours_confirms_your_assist() {
        let assist = Event { source: Source::Popup, detail: None, ..event(1, 100_000, EventKind::Assist, "GMISSZV") };
        let g = game("Pofe", &two_teams("POFE", ["POFEHIPS", "KUURAKZAZZUH"]), 2, vec![kill(101_000, "PofeHips", BLUE, "Gmisszv", ORANGE)], vec![assist]);
        let e = &g.matches[0].events[0];
        assert_eq!((g.matches[0].events.len(), e.kind, e.confidence > 0.8), (1, EventKind::Assist, true), "{:?}", g.matches[0].events);
    }

    /// A name in the kill feed never has its "#1234": what ends it is the name.
    #[test]
    fn a_kill_feed_name_that_ends_in_numbers_is_whole() {
        let kills = |n: &str| vec![kill(60_000, n, ORANGE, "KuurakZazzuh", BLUE), kill(100_000, n, ORANGE, "KuurakZazzuh", BLUE)];
        for name in ["Pozapm1324", "Zmonn1777", "Gpoy5050", "Kepp88", "Scr1132", "Boss2"] {
            let mut rows = two_teams("HOTGERERE", ["DOLRCIHOHYCUULZ", "KUURAKZAZZUH"]);
            rows[3].name = name.to_uppercase();
            let g = game("HotGerere", &rows, 2, kills(name), vec![]);
            assert_eq!(sides(&g)[0], s(&name.to_uppercase(), "KUURAKZAZZUH"));
            assert!(g.matches[0].lobby.players.iter().any(|p| p.name == name), "{name}: {:?}", g.matches[0].lobby.players);
            // Your own, as set in Settings.
            let g = game(name, &two_teams(&name.to_uppercase(), ["DOLRCIHOHYCUULZ", "KUURAKZAZZUH"]), 2, vec![], vec![]);
            assert_eq!(g.matches[0].lobby.players.iter().find(|p| p.is_player).map(|p| p.name.as_str()), Some(name));
        }
    }

    fn word(text: &str, x: f32, y: f32, w: f32, rgb: [u8; 3]) -> OcrWord {
        OcrWord { letters: None, again: false, icon: None, clear: None, text: text.into(), x, y, w, h: 0.015, rgb: Some(rgb) }
    }

    /// The board as the whole screen reads it: its rows' names.
    fn whole_screen_board(player: &str, names: &[(&str, [u8; 3])]) -> Vec<RosterRow> {
        let white = [255, 255, 255];
        let mut lines: Vec<OcrLine> = [("COMBAT", 0.6682, 0.03), ("SUPPORT", 0.7667, 0.033), ("OBJECTIVE", 0.8651, 0.035)].iter().map(|&(t, x, w)| OcrLine::from_words(vec![word(t, x, 0.15, w, white)])).collect();
        lines.extend(names.iter().enumerate().map(|(i, &(n, c))| OcrLine::from_words(vec![word(n, 0.232, 0.187 + 0.041 * i as f32, 0.08, c)])));
        let mut d = Detector::new(HudProfile::default_profile(), player);
        let mut out = d.feed(&crate::types::Observation { video: false, t_ms: 10_000, region: "full".into(), lines });
        out.extend(d.flush(i64::MAX));
        out.into_iter().find_map(|s| if let Signal::Roster { rows, .. } = s { Some(rows) } else { None }).unwrap_or_default()
    }

    /// The board prints "#1234" after every name, and the "#" is read as small
    /// letters or signs, not as a capital T: SCR1132 is that player's name (Las
    /// Vegas 2026-12-05 13:50).
    #[test]
    fn a_capital_before_a_boards_numbers_is_the_name() {
        let cases = [("HOTGEREREä6425", "HOTGERERE"), ("SCR1132", "SCR1132"), ("SCR1132tt9014", "SCR1132"), ("POZAPM1324#1234", "POZAPM1324"), ("KEPP88t*3232", "KEPP88"), ("DATNUlZATmi76", "DATNUIZAT"), ("SENSENW6t$8751", "SENSENW6"), ("KUURAKZAZZUHß1877", "KUURAKZAZZUH"), ("G9Ctt6640", "G9C")];
        let rows = whole_screen_board("HotGerere", &cases.map(|(r, _)| (r, ORANGE)));
        assert_eq!(rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), cases.map(|(_, n)| n));
    }

    /// One row of a board is yours, however much another's name is like yours.
    #[test]
    fn one_row_of_a_board_is_yours() {
        for names in [["POFEtt4444", "POFEHIPStt8888"], ["POFEHIPStt8888", "POFEtt4444"]] {
            let rows = whole_screen_board("Pofe", &[(names[0], [230, 230, 230]), (names[1], BLUE), ("SEKEtt7603", ORANGE), ("GMISSZVtt4274", ORANGE)]);
            assert_eq!(rows.iter().filter(|r| r.own).map(|r| r.name.as_str()).collect::<Vec<_>>(), ["POFE"], "{rows:?}");
        }
    }

    /// Two players whose names are all look-alike letters stay two names.
    #[test]
    fn two_players_with_look_alike_names_keep_their_own() {
        let mut rows = two_teams("HOTGERERE", ["ILILI", "KUURAKZAZZUH"]);
        rows[3].name = "LLLLL".into();
        let g = game("HotGerere", &rows, 2, vec![kill(60_000, "IlIlI", BLUE, "Seke", ORANGE), kill(90_000, "lllll", ORANGE, "KuurakZazzuh", BLUE)], vec![]);
        let names: std::collections::BTreeSet<&str> = g.matches[0].lobby.players.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names.len(), 6, "{names:?}");
        let k = &g.matches[0].kills;
        assert_ne!(k[0].killer, k[1].killer);
    }

    /// Your two assists in two seconds, on enemies with names alike: the second
    /// title stands elsewhere and the total went up.
    #[test]
    fn two_assists_on_names_alike_are_two() {
        let yellow = [250, 210, 30];
        let title = |name: &str, x: f32, w: f32| OcrLine::from_words(vec![word("ASSIST", x, 0.666, 0.033, [255, 255, 255]), word(name, x + 0.036, 0.666, w, ORANGE)]);
        let score = |n: &str| OcrLine::from_words(vec![word("ASSIST", 0.4615, 0.708, 0.029, yellow), word(n, 0.5184, 0.706, 0.019, yellow)]);
        let pictures = vec![
            (1_000, vec![title("SHADOW", 0.460, 0.040), score("100")]),
            (2_000, vec![title("SHADOW", 0.460, 0.040), score("100")]),
            (3_000, vec![title("SHADE", 0.4635, 0.033), score("200")]),
            (4_000, vec![title("SHADE", 0.4635, 0.033), score("200")]),
        ];
        let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
        let mut out = Vec::new();
        for (t_ms, lines) in pictures {
            out.extend(d.feed(&crate::types::Observation { video: false, t_ms, region: "center".into(), lines }));
        }
        out.extend(d.flush(i64::MAX));
        let got: Vec<_> = out.iter().filter_map(|x| if let Signal::Assist { t, name } = x { Some((*t, name.as_deref())) } else { None }).collect();
        assert_eq!(got, vec![(1_000, Some("SHADOW")), (3_000, Some("SHADE"))]);
    }

    /// Renamed in the game, not in Settings: your white row says who you are,
    /// once three boards read it alike.
    #[test]
    fn your_white_row_names_you_when_settings_do_not() {
        let kills = || vec![kill(60_000, "SececeNicb", BLUE, "Seke", ORANGE), kill(100_000, "Bolidzpuik", ORANGE, "SececeNicb", BLUE)];
        for set in ["Dolrcih99", ""] {
            let g = game(set, &two_teams("SECECENICB", ["JULLOT", "KUURAKZAZZUH"]), 3, kills(), vec![]);
            assert_eq!(mine(&g, EventKind::Elim), vec![(60_000, "SEKE".to_string())], "{set:?}");
            assert_eq!(mine(&g, EventKind::Death), vec![(100_000, "BOLIDZPUIK".to_string())], "{set:?}");
            let players = &g.matches[0].lobby.players;
            assert_eq!((players.len(), players.iter().find(|p| p.is_player).map(|p| p.name.as_str())), (6, Some("SececeNicb")), "{players:?}");
        }
        // Fewer boards, or a misread of the name set: that one stays.
        let me = |g: &Session| g.matches[0].lobby.players.iter().find(|p| p.is_player).map(|p| p.name.clone()).unwrap();
        let one = |set: &str, kills| me(&game(set, &two_teams("SECECENICB", ["JULLOT", "KUURAKZAZZUH"]), 1, kills, vec![]));
        assert_eq!(one("Dolrcih99", kills()), "Dolrcih99");
        // Unless the feed names that player often, and never the one set.
        let more = |who: &str| kills().into_iter().chain([kill(140_000, who, BLUE, "Seke", ORANGE)]).collect::<Vec<_>>();
        assert_eq!(one("Dolrcih99", more("SececeNicb")), "SececeNicb");
        assert_eq!(one("Dolrcih99", more("SececeNicb").into_iter().chain([kill(170_000, "Dolrcih99", BLUE, "Seke", ORANGE)]).collect()), "Dolrcih99");
        let g = game("HotGerere", &two_teams("H0TGEREPE", ["JULLOT", "KUURAKZAZZUH"]), 4, vec![], vec![]);
        assert_eq!(g.matches[0].lobby.players.iter().find(|p| p.is_player).map(|p| p.name.as_str()), Some("HotGerere"));
    }

    /// Kiwi plays, and Zed wears [KIWI]: two rows of one board are two people.
    #[test]
    fn a_player_called_like_anothers_club_tag_is_a_player() {
        let mut rows = two_teams("HOTGERERE", ["DOLRCIHOHYCUULZ", "KUURAKZAZZUH"]);
        rows[3].name = "PIYI".into();
        rows[4] = RosterRow { tag: Some("PIYI".into()), ..row("BADDAT", Some(ORANGE)) };
        let g = game("HotGerere", &rows, 2, vec![kill(60_000, "Piyi", ORANGE, "KuurakZazzuh", BLUE), kill(90_000, "Baddat", ORANGE, "KuurakZazzuh", BLUE)], vec![]);
        assert_eq!(sides(&g), [s("PIYI", "KUURAKZAZZUH"), s("BADDAT", "KUURAKZAZZUH")]);
        // Read alone, with no such player, it is still his tag.
        rows[3].name = "SEKE".into();
        let g = game("HotGerere", &rows, 2, vec![kill(60_000, "PIYI", ORANGE, "KuurakZazzuh", BLUE)], vec![]);
        assert_eq!(sides(&g), [s("BADDAT", "KUURAKZAZZUH")]);
    }

    /// A chat name before its "HAS LEFT" with letters that take another number
    /// of bytes as capitals is read whole.
    #[test]
    fn a_chat_name_with_odd_letters_is_no_crash() {
        for name in ["HotGog", "ııéa", "ﬁﬁéa", "ŉßéa", "İİéa"] {
            let text = format!("{name} HAS LEFT THE GAME");
            let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
            let l = OcrLine::from_words(text.split(' ').enumerate().map(|(i, w)| word(w, 0.02 + 0.03 * i as f32, 0.7, 0.025, [255, 255, 255])).collect());
            let out = d.feed(&crate::types::Observation { video: false, t_ms: 1_000, region: "chat".into(), lines: vec![l] });
            assert!(matches!(&out[..], [Signal::Chat { name: n, .. }] if n == name), "{name}: {out:?}");
        }
    }

    /// The words after a chat name are none of it ("DajioezZnell has", 2026-12-24
    /// 22:22, spoke for a board read "DAJIOEZZNEE"), read as one with it either
    /// ("GMWLX83has", 23:44).
    #[test]
    fn a_chat_name_ends_where_its_line_goes_on() {
        for text in ["DajioezZnell has disconnected", "DajioezZnell has reconnected", "DajioezZnell has abandoned the match", "DajioezZnell disconnected", "DajioezZnell has left the match", "DajioezZnell has joined", "DajioezZnellhas disconnected", "DajioezZnellhas left the game", "DajioezZnellhas joined the game"] {
            let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
            let l = OcrLine::from_words(text.split(' ').enumerate().map(|(i, w)| word(w, 0.02 + 0.03 * i as f32, 0.7, 0.025, [255, 255, 255])).collect());
            let out = d.feed(&crate::types::Observation { video: false, t_ms: 1_000, region: "chat".into(), lines: vec![l] });
            assert!(matches!(&out[..], [Signal::Chat { name, .. }] if name == "DajioezZnell"), "{text}: {out:?}");
        }
    }

    /// A game's pictures are read by the HUD settings it was played with, not by
    /// those set since. An older report has none kept.
    #[test]
    fn a_game_keeps_the_hud_settings_it_was_played_with() {
        let mut m = crate::session::SessionManager::new("HotGerere");
        m.on_signal(&Signal::InMatch { t: 1_000, clock: None });
        let mut s = m.session.take().unwrap();
        assert_eq!(s.layout, Some(crate::layout::current()));
        let played = crate::layout::HudLayout { hud_scale: 0.77, ..Default::default() };
        s.layout = Some(played);
        let saved: Session = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(saved.hud_layout(), played);
        s.layout = None;
        assert!(!serde_json::to_string(&s).unwrap().contains("hud_scale"));
        assert_eq!(s.hud_layout(), crate::layout::current());
    }
}
