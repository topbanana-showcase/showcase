//! The club tags worn in a game, and whether a read is one with no name behind
//! it. A tag stands boxed before a name; read alone, it is a name nobody could
//! read, never a player ("ATUFK", Kyoto 2026-12-23 21:32 R2; "CECI" on a death
//! screen, Monaco 23:18 R3). Every source that can add or name a player asks
//! here (`crate::lobby`).

use std::collections::{BTreeMap, BTreeSet};

use crate::lobby::{RosterRead, RosterRow, row_slot};
use crate::session::Match;
use crate::text::{fold_confusables, levenshtein, name_similarity, norm_alnum};

/// A tag this long may be read with a letter wrong and is still that tag.
const LONG: usize = 5;
/// Two rows this alike are one player's (as `lobby` takes them).
const SAME: f32 = 0.72;
/// On this many boards, or lines of the feed, a name is a player's.
const SEEN: usize = 2;

/// Letters that look alike in the game's fonts count as one.
fn key(s: &str) -> String {
    fold_confusables(&norm_alnum(s))
}

#[derive(Debug, Default)]
pub struct ClubTags {
    /// Each tag and the names read behind it.
    worn: BTreeMap<String, BTreeSet<String>>,
    /// Those called like a tag who do play.
    players: BTreeSet<String>,
}

impl ClubTags {
    /// `me`: your name.
    pub fn of(rounds: &[Match], me: &str) -> Self {
        let mut t = Self::default();
        let rows = || rounds.iter().flat_map(|m| &m.roster_reads).flat_map(|r| &r.rows);
        for (tag, name) in rows().filter_map(|r| Some((key(r.tag.as_deref()?), &r.name))) {
            // (A name with only its "#1234" left behind it is no tag: YKODO.)
            if tag.chars().count() >= 2 && !crate::lobby::discriminator_only(name) {
                let behind = t.worn.entry(tag.clone()).or_default();
                if key(name).chars().count() >= 2 && key(name) != tag {
                    behind.insert(name.clone());
                }
            }
        }
        for p in rounds.iter().flat_map(|m| &m.plates).filter(|p| p.tag) {
            t.worn.entry(key(&p.name)).or_default();
        }
        if t.worn.is_empty() {
            return t;
        }
        let named: BTreeMap<String, &str> = rows().filter(|r| !r.own && t.like(&r.name).is_some()).map(|r| (key(&r.name), r.name.as_str())).collect();
        for (k, name) in named {
            let boards: usize = rounds.iter().map(|m| m.roster_reads.iter().filter(|b| t.stands_himself(m, b, &k)).map(|b| b.t_ms).collect::<BTreeSet<_>>().len()).sum();
            if boards >= SEEN || in_small_letters(rounds, name) {
                t.players.insert(k);
            }
        }
        for n in rounds.iter().flat_map(|m| &m.kills).flat_map(|k| [&k.killer_raw, &k.victim_raw]) {
            if !t.players.contains(&key(n)) && t.like(n).is_some() && in_small_letters(rounds, n) {
                t.players.insert(key(n));
            }
        }
        t.players.insert(key(me));
        t
    }

    /// The tag a read is, look-alike letters, the box's edges read as letters
    /// ("IATUFKI") and one wrong letter of a long one included.
    fn like(&self, read: &str) -> Option<&BTreeSet<String>> {
        let k = key(read);
        let inner = k.strip_prefix('I').and_then(|x| x.strip_suffix('I')).filter(|x| x.chars().count() >= 2);
        let near = || self.worn.iter().find(|(t, _)| t.chars().count() >= LONG && k.chars().count() + 1 >= LONG && levenshtein(t, &k) <= 1).map(|(_, w)| w);
        self.worn.get(&k).or_else(|| self.worn.get(inner?)).or_else(near)
    }

    /// A tag with no name behind it: somebody whose name wasn't read.
    pub fn alone(&self, read: &str) -> bool {
        !self.is_player(read) && self.like(read).is_some()
    }

    /// A line's name without the tag read before it: two clubmates' names must
    /// not be alike for the tag they share ("ATUFK Scueedfecd" was Dolrcih,
    /// once read "ATUFK DOLRCIHOHYCUULZ", 2026-12-03 20:03).
    pub fn behind<'a>(&self, read: &'a str) -> &'a str {
        let after = |(i, _): (usize, &str)| {
            let (before, name) = read.split_at(i);
            let tag = before.split_whitespace().next_back()?;
            (norm_alnum(name).chars().count() >= 3 && self.alone(tag)).then(|| name.trim_start())
        };
        read.match_indices(' ').rev().find_map(after).unwrap_or(read)
    }

    /// Somebody who plays under a name that is also a tag of this game.
    pub fn is_player(&self, read: &str) -> bool {
        self.players.contains(&key(read))
    }

    /// Whether the player called like a tag stands on this board, and not a
    /// clubmate whose name wasn't read: a tag before the name, or nobody else
    /// of the team missing who wears that tag or is on a later board.
    fn stands_himself(&self, m: &Match, board: &RosterRead, k: &str) -> bool {
        let Some(row) = board.rows.iter().find(|r| !r.own && key(&r.name) == k) else { return false };
        if row.tag.is_some() {
            return true;
        }
        let has = |b: &RosterRead, n: &str| b.rows.iter().any(|r| name_similarity(&r.name, n) >= SAME);
        let mate = |r: &&RosterRow| !r.own && row_slot(r) == row_slot(row) && self.like(&r.name).is_none() && !r.name.is_empty();
        let worn = self.like(k);
        let missing = |later: bool, r: &RosterRow| {
            let wears = r.tag.as_deref().is_some_and(|t| self.like(t) == worn);
            !has(board, &r.name) && (wears || later && m.roster_reads.iter().filter(|b| has(b, &r.name)).count() >= SEEN)
        };
        !m.roster_reads.iter().any(|b| b.rows.iter().filter(mate).any(|r| missing(b.t_ms > board.t_ms, r)))
    }
}

/// The kill feed writes a name as its player does, a tag in capitals: read with
/// small letters that look like no capital, it is a name.
fn in_small_letters(rounds: &[Match], name: &str) -> bool {
    let small = |n: &str| n.chars().any(|c| c.is_ascii_lowercase() && !"cikloprsuvwxz".contains(c));
    let sides = rounds.iter().flat_map(|m| &m.kills).flat_map(|k| [&k.killer_raw, &k.victim_raw]);
    sides.filter(|n| small(n) && key(n) == key(name)).count() >= SEEN
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lobby::KillRec;
    use crate::session::{EventKind, Session};
    use crate::types::Signal;

    const BLUE: [u8; 3] = [26, 140, 185];
    const ORANGE: [u8; 3] = [211, 116, 28];
    const PINK: [u8; 3] = [208, 58, 150];
    const PURPLE: [u8; 3] = [140, 82, 214];
    /// Three teams beside yours, and what each player wears.
    const OTHERS: [(&str, &str, [u8; 3]); 9] = [("BimckvKob", "CECI", ORANGE), ("Sadu", "CECI", ORANGE), ("MoncuZpipb", "CECI", ORANGE), ("T5embak", "BFOL", PINK), ("DZSkodx", "", PINK), ("CofuhyalBaidu", "56I3", PINK), ("Glipu", "73HT", PURPLE), ("Nigocu", "OH", PURPLE), ("werhcur", "POPRT", PURPLE)];

    fn row(name: &str, tag: &str, rgb: [u8; 3]) -> RosterRow {
        let text = |s: &str| s.to_uppercase();
        RosterRow { name: text(name), rgb: Some(rgb), own: false, stats: Default::default(), build: None, tag: (!tag.is_empty()).then(|| text(tag)), rs: None, cells: true, drawn: None, y: None }
    }

    /// A game of one round, four boards. `mates`: name and tag. `alone`: on
    /// that board, only the tag of that row was read.
    fn game(mates: [(&str, &str); 2], alone: &[(usize, &str)]) -> Session {
        let boards = (0..4).map(|i| {
            let mut rows = vec![RosterRow { own: true, rgb: None, ..row("HotGerere", "", BLUE) }];
            rows.extend(mates.iter().map(|(n, t)| row(n, t, BLUE)).chain(OTHERS.iter().map(|(n, t, c)| row(n, t, *c))));
            for (_, n) in alone.iter().filter(|a| a.0 == i) {
                let r = rows.iter_mut().find(|r| r.name == n.to_uppercase()).unwrap();
                r.name = r.tag.take().unwrap();
            }
            RosterRead { t_ms: 100_000 * (i as i64 + 1), rows, teams: vec![] }
        });
        let mut s = Session::new(0, "HotGerere");
        let mut m: Match = serde_json::from_value(serde_json::json!({ "index": 1, "label": "", "started_ms": 0, "ended_ms": 600_000, "end_kind": null, "end_text": null, "events": [], "scoreboards": [], "stats": crate::session::Stats::default(), "kills": [] })).unwrap();
        m.roster_reads = boards.collect();
        s.matches.push(m);
        s
    }

    fn line(t_ms: i64, killer: &str, kc: [u8; 3], victim: &str, vc: [u8; 3]) -> KillRec {
        KillRec { t_ms, killer_raw: killer.into(), victim_raw: victim.into(), killer_rgb: Some(kc), victim_rgb: Some(vc), ..Default::default() }
    }

    fn names(s: &Session) -> Vec<String> {
        let mut v: Vec<String> = s.matches[0].lobby.players.iter().map(|p| p.name.to_uppercase()).collect();
        v.sort();
        v
    }

    /// Kyoto 2026-12-23 21:32 R2 and Monaco 23:18 R3, with any clan's tags: the
    /// same on both mates, one each, of two letters, with digits, none.
    #[test]
    fn a_tag_alone_is_never_a_player() {
        for (a, b) in [("ATUFK", "ATUFK"), ("ERDSM", "ROHNT"), ("OH", "XQ"), ("9T1RB", "56I3"), ("LRG", "")] {
            let mates = [("Gilgo_Swaggins", a), ("DeckpZatb", b)];
            let mut whole = game(mates, &[]);
            whole.recompute();
            let mut s = game(mates, &[(2, "Gilgo_Swaggins"), (0, "MoncuZpipb"), (1, "T5embak"), (3, "CofuhyalBaidu"), (1, "Glipu"), (2, "Nigocu")]);
            // On the feed (its box's edges read as letters too), the death
            // screen and in the chat.
            let edges = format!("I{a}I");
            s.matches[0].kills = vec![line(50_000, "CECI", ORANGE, "HotGerere", BLUE), line(150_000, a, BLUE, "DZSkodx", PINK), line(250_000, "werhcur", PURPLE, &edges, BLUE), line(350_000, "56I3", PINK, "73HT", PURPLE)];
            s.matches[0].chat.push(crate::lobby::ChatRec { t_ms: 90_000, kind: crate::lobby::ChatKind::Joined, name_raw: a.into() });
            crate::session::apply_round_signals(&mut s, &[Signal::Death { t: 450_000, killer: Some("CECI".into()), source: crate::types::Source::DeathScreen, confidence: 0.8 }]);
            s.recompute();
            assert_eq!(names(&s), names(&whole), "{a} {b}");
            let m = &s.matches[0];
            let real = |n: &Option<String>| n.as_ref().is_none_or(|n| names(&whole).contains(&n.to_uppercase()));
            assert!(m.kills.iter().all(|k| real(&k.killer) && real(&k.victim)), "{a} {b}: {:?}", m.kills);
            assert!(m.events.iter().filter(|e| e.kind == EventKind::Death).all(|e| real(&e.detail)), "{:?}", m.events);
            assert!(m.lobby.events.iter().all(|e| real(&e.player)), "{:?}", m.lobby.events);
            // Three wear it: it can't be told whose it is.
            assert_eq!(m.kills[0].killer, None);
        }
    }

    /// 2026-12-03 20:03, round 1, 12:05: the tag read glued to one's name, then
    /// before the other's.
    #[test]
    fn a_shared_tag_makes_no_two_names_alike() {
        let mut s = game([("DolrcihOhYcuulz", "ATUFK"), ("Scueedfecd", "ATUFK")], &[]);
        let glued = s.matches[0].roster_reads[1].rows.iter_mut().find(|r| r.name == "DOLRCIHOHYCUULZ").unwrap();
        glued.name = "ATUFK DOLRCIHOHYCUULZ".into();
        let raws = ["ATUFK", "TIE-EZ ATUFK Scueedfecd", "ATUFK Scueedfecd", "I.!TUFUV Scueedfecd", "fecd"];
        s.matches[0].kills = raws.iter().enumerate().map(|(i, r)| line(50_000 + 30_000 * i as i64, r, BLUE, "DZSkodx", PINK)).collect();
        s.recompute();
        let m = &s.matches[0];
        assert!(m.kills[1..].iter().all(|k| k.killer.as_deref() == Some("Scueedfecd")), "{:?}", m.kills);
        assert_eq!(m.lobby.players.len(), 12);
    }

    /// Called just like a tag, a mate's or an enemy's, or with one in the name.
    #[test]
    fn a_player_called_like_a_tag_stays() {
        for (mates, who) in [
            ([("ATUFK", "ATUFK"), ("DeckpZatb", "ATUFK")], "ATUFK"),
            ([("Atufk", ""), ("DeckpZatb", "ATUFK")], "ATUFK"),
            ([("Ceci", "ATUFK"), ("DeckpZatb", "ATUFK")], "CECI"),
            ([("oh", ""), ("DeckpZatb", "")], "OH"),
            ([("56I3", "56I3"), ("DeckpZatb", "")], "56I3"),
            ([("Atufk_Tom", "ATUFK"), ("DeckpZatb", "ATUFK")], "ATUFK_TOM"),
        ] {
            let mut s = game(mates, &[]);
            s.matches[0].kills = vec![line(150_000, mates[0].0, BLUE, "DZSkodx", PINK)];
            s.recompute();
            assert_eq!((s.matches[0].lobby.players.len(), names(&s).contains(&who.to_string())), (12, true), "{who}: {:?}", names(&s));
            assert_eq!(s.matches[0].kills[0].killer.as_deref().map(str::to_uppercase).as_deref(), Some(who));
        }
    }

    /// No scoreboard opened: your clubmates' plates show the tag.
    #[test]
    fn a_tag_only_the_plates_show_is_known_too() {
        let mut s = game([("GilgoZxussirz", ""), ("DeckpZatb", "")], &[]);
        s.matches[0].roster_reads.clear();
        s.matches[0].kills = vec![line(50_000, "GilgoZxussirz", BLUE, "Sadu", ORANGE), line(70_000, "ATUFK", BLUE, "Sadu", ORANGE), line(90_000, "ATUFK", BLUE, "Sadu", ORANGE)];
        let mut without = s.clone();
        without.recompute();
        assert!(names(&without).contains(&"ATUFK".to_string()));
        s.matches[0].plates = vec![crate::plates::Plate { name: "ATUFK".into(), pics: 200, tag: true }];
        s.recompute();
        assert!(!names(&s).contains(&"ATUFK".to_string()), "{:?}", names(&s));
    }
}
