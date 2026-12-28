//! Your teammates' plates, bottom left: a health bar with the name under it,
//! one above the other over your own. The full pictures of the after-game
//! read show them once a second already, so this costs no reading.
//!
//! They say for certain who is on your team, with no TAB board needed: on 23
//! games (2026-12-23) each of the 81 teammates of 38 rounds was read letter
//! for letter in 86 pictures or more, and no enemy ever.
//!
//! Only pictures with your own name under the big bar count: down and
//! watching a teammate, the plates change places and yours is one of them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::lobby::LobbyPlayer;
use crate::text::{fold_confusables, norm_alnum, strip_tag};
use crate::types::{OcrLine, OcrWord, Signal};

/// A name on a teammate's plate, and in how many pictures of the round.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Plate {
    pub name: String,
    pub pics: u32,
    /// No name but the club tag before one (`crate::clubtags`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tag: bool,
}

/// From the top of your own name up to that of the plate above it, and from
/// plate to plate (Team Deathmatch has four).
const FIRST: f32 = 0.1064;
const NEXT: f32 = 0.0593;
const PLATES: usize = 4;
/// Small letters start lower, and the whole corner shakes when you're hit.
const OFF: f32 = 0.012;
/// Where a plate's words start: past the gadget's icon, before the
/// microphone and the skull.
const WORDS: std::ops::Range<f32> = 0.055..0.16;
/// A name is on its plate all round long; a misread or something passing
/// behind it isn't.
const MIN_PICS: u32 = 10;

/// The same letters, those that look alike in the game's font (I and l, 0
/// and O) counted as one. Nothing looser: a name merely like it is another.
fn key(name: &str) -> String {
    fold_confusables(&norm_alnum(name))
}

/// One picture's plates, from the lowest up: each one's words, the name last
/// (the build's letter and the club tag stand before it).
/// `me`: your name as set, with or without its "#1234".
pub fn rows(lines: &[OcrLine], me: &str) -> Vec<Vec<String>> {
    let me = key(strip_tag(me));
    let words: Vec<&OcrWord> = lines.iter().flat_map(|l| &l.words).filter(|w| w.x < WORDS.end).collect();
    let Some(own) = words.iter().find(|w| w.y > 0.9 && w.x < 0.1 && !me.is_empty() && key(&w.text) == me) else { return vec![] };
    (0..PLATES)
        .filter_map(|i| {
            let y = own.y - FIRST - NEXT * i as f32;
            let mut row: Vec<&&OcrWord> = words.iter().filter(|w| w.x >= WORDS.start && (w.y - y).abs() <= OFF && key(&w.text).chars().count() >= 2).collect();
            row.sort_by(|a, b| a.x.total_cmp(&b.x));
            // Your team's name stands where the next plate would.
            let team = row.last().is_some_and(|w| team_word(&w.text));
            (!row.is_empty() && !team).then(|| row.iter().map(|w| w.text.clone()).collect())
        })
        .collect()
}

fn team_word(w: &str) -> bool {
    let w = key(w);
    crate::lobby::official_team_names().iter().any(|n| key(n) == w || n.split_whitespace().any(|p| key(p) == w))
}

/// The names on the plates over a round. A word that stands before a name as
/// often as it is one is a club tag, and kept as one.
pub fn settle<'a>(sigs: impl IntoIterator<Item = &'a Signal>) -> Vec<Plate> {
    let mut seen: BTreeMap<String, (BTreeMap<&str, u32>, BTreeMap<&str, u32>)> = BTreeMap::new();
    for row in sigs.into_iter().flat_map(|s| if let Signal::Plates { rows, .. } = s { &rows[..] } else { &[] }) {
        let Some((name, before)) = row.split_last() else { continue };
        *seen.entry(key(name)).or_default().0.entry(name).or_default() += 1;
        for w in before {
            *seen.entry(key(w)).or_default().1.entry(w).or_default() += 1;
        }
    }
    let mut out: Vec<Plate> = seen
        .into_values()
        .filter_map(|(spelt, before)| {
            let (pics, as_tag) = (spelt.values().sum::<u32>(), before.values().sum::<u32>());
            let tag = as_tag > pics;
            let (name, _) = if tag { before } else { spelt }.into_iter().max_by_key(|&(_, n)| n)?;
            let sure = pics.abs_diff(as_tag) >= MIN_PICS && (!tag || name.chars().any(|c| c.is_alphabetic()) && name.chars().count() <= 6);
            sure.then(|| Plate { name: name.to_string(), pics: pics.max(as_tag), tag })
        })
        .collect();
    out.sort_by(|a, b| b.pics.cmp(&a.pics).then_with(|| a.name.cmp(&b.name)));
    out
}

/// The rest of the same round, from a report that goes on after this one.
pub fn extend(plates: &mut Vec<Plate>, rest: Vec<Plate>) {
    for p in rest {
        match plates.iter_mut().find(|x| x.tag == p.tag && key(&x.name) == key(&p.name)) {
            Some(x) => x.pics += p.pics,
            None => plates.push(p),
        }
    }
}

/// Whether this player's name, and no other player's, is on a plate.
pub fn shows(plates: &[Plate], players: &[LobbyPlayer], name: &str) -> bool {
    let k = key(name);
    plates.iter().any(|p| !p.tag && key(&p.name) == k) && players.iter().filter(|p| key(&p.name) == k).count() == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Words of a picture as read: (text, x, top).
    fn pic(words: &[(&str, f32, f32)]) -> Vec<OcrLine> {
        words.iter().map(|&(t, x, y)| OcrLine::from_words(vec![serde_json::from_value(serde_json::json!({ "text": t, "x": x, "y": y, "w": 0.05, "h": 0.0185 })).unwrap()])).collect()
    }
    fn names(words: &[(&str, f32, f32)]) -> Vec<String> {
        rows(&pic(words), "HotGerere#6425").into_iter().map(|r| r.join(" ")).collect()
    }
    fn round(pics: &[(u32, &[&[&str]])]) -> Vec<Plate> {
        let sigs: Vec<Signal> = pics.iter().flat_map(|&(n, rows)| (0..n).map(move |i| Signal::Plates { t: i as i64, rows: rows.iter().map(|r| r.iter().map(|w| w.to_string()).collect()).collect() })).collect();
        settle(&sigs)
    }
    fn plate(name: &str, pics: u32) -> Plate {
        Plate { name: name.into(), pics, tag: false }
    }

    /// Seoul 2026-12-22 20:19, 0:15.
    #[test]
    fn the_names_over_your_own_are_your_teammates() {
        assert_eq!(
            names(&[("h.", 0.0396, 0.6991), ("THfPOW", 0.0547, 0.7046), ("5f5", 0.1099, 0.7046), ("Scueedfecd", 0.0979, 0.7685), ("DeckpZatb", 0.0979, 0.8278), ("250/250", 0.0370, 0.8685), ("HotGerere", 0.0646, 0.9333)])[..2],
            ["DeckpZatb", "Scueedfecd"]
        );
    }

    /// The same round at 0:40: down, watching Scueedfecd. His name is under
    /// the bar and yours, greyed, on a plate.
    #[test]
    fn while_you_watch_a_teammate_the_plates_say_nothing() {
        assert!(names(&[("THE", 0.0443, 0.6463), ("POWERHOUSES", 0.0583, 0.6398), ("DeckpZatb", 0.0875, 0.7093), ("HotGerere", 0.0875, 0.7685), ("190", 0.0297, 0.8111), ("Scueedfecd", 0.0542, 0.8759), ("Change", 0.0354, 0.9546)]).is_empty());
    }

    /// Team Deathmatch 2026-12-04 18:31, 0:15: four plates, one without a tag.
    #[test]
    fn four_teammates_have_four_plates() {
        assert_eq!(
            names(&[("P", 0.0880, 0.6519), ("TidkibrnMrebblap", 0.0979, 0.6491), ("12m", 0.1745, 0.6843), ("ATUFK", 0.0750, 0.7100), ("KuurakZazzuh", 0.0979, 0.7093), ("M", 0.0568, 0.7685), ("BihlonCagguc", 0.0688, 0.7676), ("DolrcihOhYcuuIz", 0.0979, 0.8269), ("HotGerere", 0.0646, 0.9333)]),
            ["DolrcihOhYcuuIz", "BihlonCagguc", "ATUFK KuurakZazzuh", "TidkibrnMrebblap"]
        );
    }

    /// Quick Cash 2026-12-04 17:16, 3:20: your team's name over two plates.
    #[test]
    fn your_teams_name_is_no_teammate() {
        assert_eq!(
            names(&[("8", 0.0401, 0.7), ("THE", 0.0547, 0.7046), ("BOUNDLESS", 0.0688, 0.7046), ("M", 0.0568, 0.7685), ("Max", 0.0693, 0.7685), ("L", 0.0583, 0.8278), ("Billy", 0.0693, 0.8278), ("307/325", 0.0375, 0.8685), ("HotGerere", 0.0646, 0.9333), ("ATUFK", 0.0380, 0.9361)]),
            ["Billy", "Max"]
        );
    }

    #[test]
    fn a_club_tag_and_a_name_hardly_ever_read_are_nobody() {
        let got = round(&[(300, &[&["ATUFK", "DeckpZatb"], &["Scueedfecd"]]), (30, &[&["ATUFK"]]), (9, &[&["Deckp2at"]]), (40, &[&["Deckp2atb"]])]);
        assert_eq!(got, [plate("DeckpZatb", 340), Plate { tag: true, ..plate("ATUFK", 300) }, plate("Scueedfecd", 300)]);
        assert!(!shows(&got, &[LobbyPlayer { name: "ATUFK".into(), ..Default::default() }], "ATUFK"));
    }

    #[test]
    fn only_the_very_name_and_only_when_one_player_has_it() {
        let players = |n: &[&str]| n.iter().map(|n| LobbyPlayer { name: n.to_string(), ..Default::default() }).collect::<Vec<_>>();
        let plates = [plate("DolrcihOhYcuuIz", 200), plate("Bill", 200)];
        let lobby = players(&["DolrcihOhYcuulz", "Bill", "Billy", "Ere"]);
        let on = |l: &[LobbyPlayer], n: &str| shows(&plates, l, n);
        assert!(on(&lobby, "DolrcihOhYcuulz") && on(&lobby, "Bill"));
        assert!(!on(&lobby, "Billy") && !on(&lobby, "Ere"));
        // Two players this font can't tell apart: neither.
        assert!(!on(&players(&["Bill", "BiIl"]), "Bill"));
    }

    #[test]
    fn two_halves_of_a_round_add_up() {
        let mut a = vec![plate("Max", 20)];
        extend(&mut a, vec![plate("Max", 15), plate("Billy", 12)]);
        assert_eq!(a, [plate("Max", 35), plate("Billy", 12)]);
    }
}
