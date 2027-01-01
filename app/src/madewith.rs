//! What each kill was made with: the icon in its kill-feed row (`killicon`),
//! named after everything else of a game is read, and never changing how names,
//! kills or revives are read (but for the one thing only it can tell, an
//! elimination with the defibrillator: `KillRec::by_defib`). The read leaves with each row where its sharp
//! pictures show it (`KillRec::at`); this step names it and takes that away
//! again, so a game read before there was such a step has nothing to look at and
//! is never read for it.
//!
//! The own slots bottom right (`slots`) are looked at only where they can say
//! more: an own elim whose icon stayed unknown, and two own elims with the same
//! thrown gadget close together (one throw?).

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::Result;

use crate::feedicon::FeedIcon;
use crate::lobby::KillRec;
use crate::ocr::Image;
use crate::session::{Event, EventKind, EventStatus, Match, Session};

/// So many of a row's pictures saying the same are enough.
const ENOUGH: usize = 2;
/// The loadout of an elim: the slots this long before it to this long after.
const SLOTS_BEFORE_MS: i64 = 30_000;
const SLOTS_AFTER_MS: i64 = 3_000;
/// An event and its row are this close at most (`crate::lobby`).
const SAME_MS: i64 = 7_000;

/// Whether rows are still to be named.
pub fn wanted(s: &Session) -> bool {
    s.matches.iter().flat_map(|m| &m.kills).any(|k| !k.at.is_empty())
}

/// One row's answer: whose it is (time, killer, victim as read), what it was
/// made with, and whether that was the same throw as the own elim before it.
#[derive(Debug)]
pub struct Named {
    row: (i64, String, String),
    made: Option<String>,
    same_throw: bool,
}

fn row_of(k: &KillRec) -> (i64, String, String) {
    (k.t_ms, k.killer_raw.clone(), k.victim_raw.clone())
}

/// An own elimination, by its row.
fn own_elim(m: &Match, k: &KillRec) -> bool {
    let me = m.lobby.players.iter().find(|p| p.is_player).map(|p| &p.name);
    me.is_some() && k.killer.as_ref() == me && k.victim.as_ref() != me && !k.revive && !k.duplicate && !k.team_wipe && !k.self_kill && !k.team_kill()
}

/// The place right of a killer's name that ends at `x` on the row centred at
/// `cy` (fractions of the frame): that part of the crop the reader makes of the
/// kill feed (`rect`), pixel for pixel, and the two in it.
fn icon_place(frame: &Image, rect: [f32; 4], x: f32, cy: f32) -> (Image, f32, f32) {
    let scale = crate::feedicon::SCALE;
    let part = |at: f32, from: f32, long: f32, n: u32, before: f32, after: f32| {
        // The feed's edges, and the place in it, in whole pixels of the frame.
        let n = n as f32;
        let (a, b) = ((from * n).floor(), ((from + long) * n).floor());
        let at = (at - from) / long * (b - a);
        let (p, q) = ((a + at.floor() - before).max(a), (a + at.floor() + after).min(b));
        ((p + 0.25) / n, (q - p).max(1.0) / n, (at - (p - a)) * scale)
    };
    let (x0, w, x) = part(x, rect[0], rect[2], frame.width, 24.0, 88.0);
    let (y0, h, cy) = part(cy, rect[1], rect[3], frame.height, 32.0, 32.0);
    (crate::ocr::hud_crop(frame, [x0, y0, w, h], scale, crate::ocr::hud_anchor("killfeed")), x, cy)
}

/// The kill feed's sharp pictures, the last few kept: rows next to each other
/// share them.
struct Pictures<'a> {
    rect: [f32; 4],
    files: BTreeMap<i64, &'a PathBuf>,
    held: Vec<(i64, crate::ocr::Prepared)>,
    opened: usize,
}

impl Pictures<'_> {
    /// What `kind` says of the row's icon in its pictures: the most named, once
    /// enough of them say the same or none is left.
    fn vote(&mut self, k: &KillRec, kind: &dyn Fn(&Image, f32, f32) -> Option<&'static str>) -> Option<String> {
        let w = crate::feedpics::MATCH_MS;
        let mut said: Vec<(&str, usize)> = Vec::new();
        for &(t, x, cy) in &k.at {
            let Some((&pt, path)) = self.files.range(t - w..=t + w).min_by_key(|(pt, _)| (*pt - t).abs()) else { continue };
            if !self.held.iter().any(|h| h.0 == pt) {
                let Ok(pic) = Image::load(path) else { continue };
                self.opened += 1;
                if self.held.len() >= 4 {
                    self.held.remove(0);
                }
                let frame = std::sync::Arc::new(crate::feedpics::frame_of(&pic, crate::feedpics::KILLFEED_BOX));
                self.held.push((pt, crate::ocr::Prepared::new(&frame, &Default::default())));
            }
            let Some((_, frame)) = self.held.iter().find(|h| h.0 == pt) else { continue };
            let (crop, x, cy) = icon_place(frame.install(), self.rect, x, cy);
            let Some(is) = kind(&crop, x, cy) else { continue };
            match said.iter_mut().find(|x| x.0 == is) {
                Some(x) => x.1 += 1,
                None => said.push((is, 1)),
            }
            if said.len() == 1 && said[0].1 >= ENOUGH {
                break;
            }
        }
        said.sort_by_key(|x| std::cmp::Reverse(x.1));
        let tie = said.len() > 1 && said[0].1 == said[1].1;
        said.first().filter(|_| !tie).map(|x| x.0.to_string())
    }
}

/// Names the icon of every row, from the sharp pictures it was read in.
pub fn look(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf, feed: &[(i64, char, PathBuf)], stop: &dyn Fn() -> bool) -> Result<Vec<Named>> {
    let start = std::time::Instant::now();
    let prof = crate::hud::HudProfile::default_profile();
    let rect = prof.def.regions.get("killfeed").ok_or_else(|| anyhow::anyhow!("no kill feed region"))?.rect;
    let files = feed.iter().filter(|(_, k, _)| *k == 'k').map(|(t, _, p)| (*t, p)).collect();
    let mut pics = Pictures { rect, files, held: Vec::new(), opened: 0 };
    let mut slots = SlotLooks::new(s, chunk_path);
    let mut out: Vec<Named> = Vec::new();
    for m in &s.matches {
        let first = out.len();
        let rows: Vec<&KillRec> = m.kills.iter().filter(|k| !k.at.is_empty() && !k.team_wipe).collect();
        for k in &rows {
            if stop() {
                anyhow::bail!("stopped: a game started");
            }
            let mut made = match k.icon {
                Some(FeedIcon::Revive) => pics.vote(k, &|c, x, cy| crate::feedicon::defib_right_of(c, x, cy).then_some(DEFIB)),
                _ => pics.vote(k, &crate::killicon::kind_right_of),
            };
            if made.is_none() && own_elim(m, k) {
                let short = crate::slots::short_list(&slots.between(k.t_ms - SLOTS_BEFORE_MS, k.t_ms + SLOTS_AFTER_MS));
                if !short.is_empty() {
                    made = pics.vote(k, &|c, x, cy| crate::killicon::kind_of_own(c, x, cy, &short));
                }
            }
            out.push(Named { row: row_of(k), made, same_throw: false });
        }
        // Two own elims in a row with the same thrown gadget: one throw?
        let mine: Vec<usize> = (0..rows.len()).filter(|&i| own_elim(m, rows[i])).collect();
        for (n, &b) in mine.iter().enumerate() {
            let Some(kind) = out[first + b].made.clone() else { continue };
            let Some(&a) = mine[..n].iter().rev().find(|&&a| out[first + a].made.as_ref() == Some(&kind)) else { continue };
            let (ta, tb) = (rows[a].t_ms, rows[b].t_ms);
            out[first + b].same_throw = slots.one_throw(&kind, ta, tb);
        }
    }
    crate::ocr::clear_prepared();
    log::info!("made with: {} of {} rows named, {} the same throw as the one before; {} pictures and {} looks at the slots, {} ms", out.iter().filter(|n| n.made.is_some()).count(), out.len(), out.iter().filter(|n| n.same_throw).count(), pics.opened, slots.seen.len(), start.elapsed().as_millis());
    Ok(out)
}

/// Looks at the own slots in the recording, one a key frame, each opened once.
struct SlotLooks<'a> {
    s: &'a Session,
    chunks: Vec<(&'a crate::session::ChunkRef, PathBuf)>,
    seen: BTreeMap<i64, Option<crate::slots::Look>>,
}

impl<'a> SlotLooks<'a> {
    fn new(s: &'a Session, chunk_path: &dyn Fn(&str) -> PathBuf) -> Self {
        Self { s, chunks: s.chunks.iter().map(|c| (c, chunk_path(&c.file))).filter(|(_, p)| p.exists()).collect(), seen: BTreeMap::new() }
    }

    /// Whether one throw is proven to have made the own elims at both times.
    fn one_throw(&mut self, kind: &str, first: i64, last: i64) -> bool {
        let Some(works) = crate::slots::works_ms(kind).filter(|w| last - first <= *w) else { return false };
        let looks = self.between(first - works - crate::slots::BLIND, last + SLOTS_AFTER_MS);
        crate::slots::one_throw(&looks, kind, first, last)
    }

    fn between(&mut self, from: i64, to: i64) -> Vec<(i64, crate::slots::Look)> {
        let layout = self.s.hud_layout_at(to);
        let apart = crate::align::KEYFRAME_MS;
        for (c, p) in self.chunks.iter().filter(|(c, _)| c.start_ms < to && c.end_ms > from) {
            let times: Vec<i64> = (from.max(c.start_ms)..to.min(c.end_ms)).step_by(apart as usize).filter(|t| self.seen.range(t - apart + 1..=*t).next().is_none()).map(|t| t - c.start_ms).collect();
            if times.is_empty() {
                continue;
            }
            let look = |f: crate::align::Still| {
                let raw = std::sync::Arc::new(Image { width: f.w as u32, height: f.h as u32, bgra: f.bgra });
                crate::slots::look(&crate::slots::corner(&crate::ocr::prepare(&raw, &layout)))
            };
            match crate::align::key_stills(self.s, p, &times, look) {
                Ok(found) => self.seen.extend(found.into_iter().map(|(t, l)| (c.start_ms + t, l))),
                Err(e) => log::warn!("made with: the slots at {from}: {e:#}"),
            }
        }
        self.seen.range(from..=to).filter_map(|(t, l)| Some((*t, l.clone()?))).collect()
    }
}

/// The names into a report; where to look for them has served. True when it
/// named any.
pub fn take(s: &mut Session, named: &[Named]) -> bool {
    let mut any = false;
    for k in s.matches.iter_mut().flat_map(|m| &mut m.kills) {
        if let Some(n) = named.iter().find(|n| n.row == row_of(k)) {
            any |= n.made.is_some();
            (k.made, k.same_throw) = (n.made.clone(), n.same_throw);
        }
        k.at.clear();
    }
    // An elimination with the defibrillator was taken for a revive so far.
    if s.matches.iter().flat_map(|m| &m.kills).any(|k| k.revive && k.made.as_deref() == Some(DEFIB) && k.killer_team != k.victim_team) {
        s.recompute();
    }
    any
}

/// The defibrillator: its icon is the one of a revive made with it.
pub const DEFIB: &str = "defibrillator";

/// Used at somebody by hand or set for them: an elim with one is a play of its
/// own (`crate::moments`). Not the turret, which does it alone, and nothing
/// that belongs to a weapon or a specialization.
const GADGETS: [&str; 10] = ["pyro_grenade", "frag_grenade", "gas_grenade", "rpg7", "c4", "breach_charge", "pyro_mine", "explosive_mine", "gas_mine", DEFIB];
/// Elims with one gadget this close together: one blast.
const BLAST_MS: i64 = 2_500;

/// One of your elims with a gadget.
#[derive(Debug, Clone, PartialEq)]
pub struct Gadget {
    pub kind: &'static str,
    /// Thrown or shot at them, so it is worth seeing by itself: a mine goes off
    /// while you are elsewhere.
    pub thrown: bool,
    /// It was the same one that made your elim with it before: proven by the
    /// slots, or there can't have been a second one yet.
    pub again: bool,
}

/// Your elims with a gadget: event id -> which. Only where the icon was read.
pub fn gadgets(s: &Session) -> BTreeMap<u32, Gadget> {
    let rows = rows(s);
    let mut out = BTreeMap::new();
    for m in &s.matches {
        let mut mine: Vec<(&Event, &KillRec, &'static str)> = m.events.iter().filter(|e| e.kind == EventKind::Elim).filter_map(|e| rows.get(&e.id).map(|k| (e, *k))).filter(|(_, k)| own_elim(m, k)).filter_map(|(e, k)| Some((e, k, *GADGETS.iter().find(|g| k.made.as_deref() == Some(g))?))).collect();
        mine.sort_by_key(|x| x.1.t_ms);
        for (i, (e, k, kind)) in mine.iter().enumerate() {
            let again = mine[..i].iter().rev().find(|b| b.2 == *kind).is_some_and(|b| {
                let apart = k.t_ms - b.1.t_ms;
                k.same_throw || apart <= BLAST_MS || crate::slots::too_soon_for_another(kind, apart)
            });
            out.insert(e.id, Gadget { kind, thrown: crate::slots::works_ms(kind).is_some(), again });
        }
    }
    out
}

/// How the page says it. None: not shown (the skull: nobody knows for sure what
/// it stands for).
pub fn said(kind: &str) -> Option<&'static str> {
    match kind {
        "skull" => None,
        "fall" => Some("Fell off the map"),
        DEFIB => Some("Defibrillator"),
        crate::slots::GLITCH_TRAP => Some("Glitch Trap"),
        _ => crate::killicon::called(kind),
    }
}

/// What to say next to your elims and deaths: event id -> name.
pub fn of_events(s: &Session) -> BTreeMap<u32, &'static str> {
    rows(s).into_iter().filter_map(|(id, k)| Some((id, said(k.made.as_deref()?)?))).collect()
}

/// The kill-feed row of each of your elims and deaths, by its event's id.
fn rows(s: &Session) -> BTreeMap<u32, &KillRec> {
    let mut out = BTreeMap::new();
    for m in &s.matches {
        let Some(me) = m.lobby.players.iter().find(|p| p.is_player).map(|p| p.name.as_str()) else { continue };
        for e in m.events.iter().filter(|e| matches!(e.kind, EventKind::Elim | EventKind::Death) && e.status != EventStatus::Inferred) {
            let Some(who) = e.detail.as_deref() else { continue };
            let sides = if e.kind == EventKind::Elim { (me, who) } else { (who, me) };
            let row = m
                .kills
                .iter()
                .filter(|k| !k.revive && !k.duplicate && !k.team_wipe && (k.killer.as_deref(), k.victim.as_deref()) == (Some(sides.0), Some(sides.1)) && (k.t_ms - e.t_ms).abs() <= SAME_MS)
                .min_by_key(|k| (k.t_ms - e.t_ms).abs());
            if let Some(k) = row {
                out.insert(e.id, k);
            }
        }
    }
    out
}

/// The gadget behind two or more of the own elims from `first` to `last`,
/// all from one throw and proven so, and how many they were.
pub fn one_throw(m: &Match, first: i64, last: i64) -> Option<(&'static str, usize)> {
    let mine: Vec<&KillRec> = m.kills.iter().filter(|k| (first..=last).contains(&k.t_ms) && own_elim(m, k)).collect();
    mine.iter().enumerate().find_map(|(n, k)| {
        if !k.same_throw || !mine[..n].iter().any(|a| a.made == k.made) {
            return None;
        }
        let more = mine[n + 1..].iter().filter(|a| a.made == k.made).take_while(|a| a.same_throw).count();
        Some((said(k.made.as_deref()?)?, 2 + more))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lobby::LobbyPlayer;

    /// One round: you and Ann (blue) against Pax and Pia (pink).
    fn game() -> Session {
        let mut s = Session::new(0, "Me");
        s.ended_ms = Some(900_000);
        let m = serde_json::json!({ "index": 1, "label": "Round 1", "started_ms": 0, "ended_ms": 900_000, "end_kind": null, "events": [], "scoreboards": [], "stats": crate::session::Stats::default() });
        s.matches.push(serde_json::from_value(m).unwrap());
        let player = |n: &str, t: &str| LobbyPlayer { name: n.into(), team: Some(t.into()), confirmed: true, is_player: n == "Me", ..Default::default() };
        s.matches[0].lobby.players = vec![player("Me", "blue"), player("Ann", "blue"), player("Pax", "pink"), player("Pia", "pink")];
        s
    }

    fn row(s: &mut Session, t: i64, killer: &str, victim: &str) -> usize {
        let team = |n: &str| Some(if n.starts_with('P') { "pink" } else { "blue" }.to_string());
        let kills = &mut s.matches[0].kills;
        kills.push(KillRec { t_ms: t, killer_raw: killer.into(), victim_raw: victim.into(), killer: Some(killer.into()), victim: Some(victim.into()), killer_team: team(killer), victim_team: team(victim), ..Default::default() });
        kills.len() - 1
    }

    fn event(s: &mut Session, id: u32, t: i64, kind: &str, who: &str) {
        let e = serde_json::json!({ "id": id, "t_ms": t, "kind": kind, "detail": who, "team": "pink", "source": "killfeed", "confidence": 1.0, "status": "confirmed", "range_start_ms": null });
        s.matches[0].events.push(serde_json::from_value(e).unwrap());
    }

    /// Developer run, as the app does it on the recordings: MADE_ROOT has the
    /// sessions and chunks; MADE_THROWS a line "<game> <kind> <first> <last>" each.
    #[test]
    #[ignore = "needs saved games"]
    fn throws_of_saved_games() {
        let root = PathBuf::from(std::env::var("MADE_ROOT").unwrap());
        for l in std::fs::read_to_string(std::env::var("MADE_THROWS").unwrap()).unwrap().lines() {
            let f: Vec<&str> = l.split(' ').collect();
            let s: Session = serde_json::from_str(&std::fs::read_to_string(root.join("sessions").join(format!("{}.json", f[0]))).unwrap()).unwrap();
            let now = std::time::Instant::now();
            let path = |f: &str| root.join("chunks").join(f);
            let mut slots = SlotLooks::new(&s, &path);
            let proven = slots.one_throw(f[1], f[2].parse().unwrap(), f[3].parse().unwrap());
            println!("{l} {proven} ({} looks, {} with slots, {} ms)", slots.seen.len(), slots.seen.values().flatten().count(), now.elapsed().as_millis());
        }
    }

    #[test]
    fn a_stop_comes_back_to_it() {
        let mut s = game();
        let i = row(&mut s, 10_000, "Me", "Pax");
        s.matches[0].kills[i].at = vec![(10_000, 0.861, 0.0313)];
        assert!(look(&s, &|f| f.into(), &[], &|| true).is_err() && wanted(&s));
    }

    #[test]
    fn your_elims_and_deaths_get_the_name_of_their_own_row() {
        let mut s = game();
        for (t, killer, victim, made) in [(10_000, "Me", "Pax", Some("akm")), (13_000, "Me", "Pax", Some("fall")), (20_000, "Pia", "Me", Some("skull")), (30_000, "Pia", "Me", Some("sword")), (40_000, "Ann", "Pax", Some("m11")), (50_000, "Me", "Pia", None)] {
            let i = row(&mut s, t, killer, victim);
            s.matches[0].kills[i].made = made.map(String::from);
        }
        for (id, t, kind, who) in [(1, 10_400, "elim", "Pax"), (2, 12_800, "elim", "Pax"), (3, 20_000, "death", "Pia"), (4, 29_000, "death", "Pia"), (5, 40_000, "assist", "Pax"), (6, 50_000, "elim", "Pia"), (7, 60_000, "elim", "Pax")] {
            event(&mut s, id, t, kind, who);
        }
        assert_eq!(of_events(&s), BTreeMap::from([(1, "AKM"), (2, "Fell off the map"), (4, "Sword")]));
        // The skull stays blank.
        assert_eq!(said("skull"), None);
        // Renamed by the game: a report from before says it right too. Gone from it: nothing.
        assert_eq!((said("thermal_vision"), said("recon_senses")), (Some("True Sight"), None));
        // A game saved before there were names.
        let mut old = serde_json::to_value(&s).unwrap();
        for k in old["matches"][0]["kills"].as_array_mut().unwrap() {
            k.as_object_mut().unwrap().remove("made");
        }
        let old: Session = serde_json::from_value(old).unwrap();
        assert!(of_events(&old).is_empty() && !wanted(&old));
    }

    #[test]
    fn elims_with_a_gadget_and_which_of_them_are_one_use() {
        let mut s = game();
        let rows = [(10_000, "Pax", Some("pyro_grenade"), false), (14_000, "Pia", Some("pyro_grenade"), false), (24_000, "Pax", Some("pyro_grenade"), true), (60_000, "Pia", Some("pyro_grenade"), false), (61_000, "Pax", Some("akm"), false), (62_000, "Pia", None, false), (70_000, "Pax", Some("c4"), false), (71_000, "Pia", Some("c4"), false), (80_000, "Pax", Some("c4"), false), (90_000, "Pia", Some("guardian_turret"), false)];
        for (id, (t, who, made, same)) in (0..).zip(rows) {
            let i = row(&mut s, t, "Me", who);
            (s.matches[0].kills[i].made, s.matches[0].kills[i].same_throw) = (made.map(String::from), same);
            event(&mut s, id, t + 300, "elim", who);
        }
        // A teammate who burned in it is none.
        let i = row(&mut s, 100_000, "Me", "Ann");
        s.matches[0].kills[i].made = Some("pyro_grenade".into());
        event(&mut s, 20, 100_000, "elim", "Ann");
        let found: Vec<(u32, bool, bool)> = gadgets(&s).into_iter().map(|(id, g)| (id, g.thrown, g.again)).collect();
        // 4 s after the first there can't have been another; 10 s after it was
        // proven; much later it was another one. C4 only in one blast.
        assert_eq!(found, [(0, true, false), (1, true, true), (2, true, true), (3, true, false), (6, false, false), (7, false, true), (8, false, false)]);
        assert_eq!(of_events(&s).len(), 10);
    }

    #[test]
    fn one_throw_only_when_proven_and_both_in_the_moment() {
        let mut s = game();
        for (t, who, same) in [(10_000, "Pax", false), (12_000, "Pia", true), (12_500, "Pop", true), (20_000, "Pax", false)] {
            let i = row(&mut s, t, "Me", who);
            let k = &mut s.matches[0].kills[i];
            (k.made, k.same_throw) = (Some("pyro_grenade".into()), same);
        }
        let m = &mut s.matches[0];
        assert_eq!(one_throw(m, 10_000, 12_000), Some(("Pyro Grenade", 2)));
        assert_eq!(one_throw(m, 10_000, 20_000), Some(("Pyro Grenade", 3)));
        assert_eq!(one_throw(m, 11_000, 12_000), None);
        m.kills[1].same_throw = false;
        assert_eq!(one_throw(m, 10_000, 12_000), None);
    }
}
