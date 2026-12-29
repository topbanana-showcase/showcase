//! What you played with: your own five slots bottom right (`slots`), looked at
//! in the recording's whole pictures (key frames) after a game is read. Its own
//! step, like `stage`: nothing else in a report depends on it, and a game made
//! smaller has it too. A slot is said only where several pictures of one life
//! agree; a teammate's slots, seen while you are down, lie higher on the screen
//! and are never looked at.

use std::path::PathBuf;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::align::{Decoder, KEYFRAME_MS};
use crate::killicon::{ANY, Classes, carried_by};
use crate::session::Session;
use crate::slots::{CORNER, Row};
use crate::store::Store;

/// Bump when more can be read: every game is looked at again.
pub const LOADOUT_VERSION: u32 = 1;

/// What a game's video has of it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Loadouts {
    pub version: u32,
    /// In order of time; one goes on for as long as it stays the same.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub had: Vec<Had>,
}

/// One loadout, from the first to the last picture of it (absolute ms).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Had {
    pub from_ms: i64,
    pub to_ms: i64,
    /// Q, 1, 2, 3, 4: kinds of `crate::killicon`. None: never clear.
    pub items: [Option<String>; 5],
    /// Seconds each of them was in hand, by the pictures looked at.
    pub held: [u32; 5],
}

/// A picture this often: a life of 18 seconds has the three it takes, a longer
/// round some hundred, and a whole tournament is done in a few seconds.
pub const EVERY_MS: i64 = 6_000;
/// A round's loadout is said when it was yours for this part of the time you
/// were up, in percent.
const MOST: u32 = 80;

impl Loadouts {
    /// What you played a round with, but for a short life with something else.
    pub fn of_round(&self, from_ms: i64, to_ms: i64) -> Option<[Option<&str>; 5]> {
        let had: Vec<&Had> = self.had.iter().filter(|h| h.from_ms >= from_ms && h.from_ms < to_ms).collect();
        let secs = |h: &Had| h.held.iter().sum::<u32>();
        let main = had.iter().filter(|h| h.items[1].is_some()).max_by_key(|h| secs(h))?;
        let mut items: [Option<&str>; 5] = std::array::from_fn(|n| main.items[n].as_deref());
        let mut most = 0;
        for h in &had {
            // The same weapon, and nothing else known to be different.
            if h.items[1] == main.items[1] && h.items.iter().zip(&items).all(|(a, b)| a.is_none() || b.is_none() || a.as_deref() == *b) {
                most += secs(h);
                items.iter_mut().zip(&h.items).for_each(|(a, b)| *a = a.or(b.as_deref()));
            }
        }
        (most * 100 >= had.iter().map(|h| secs(h)).sum::<u32>() * MOST).then_some(items)
    }
}

/// Without a look at your own slots for this much longer you may have been
/// down, and back with something else.
const GAP_MS: i64 = 1_000;
/// So many pictures of a life have to agree on a slot, and no more than one in
/// so many of them may say something else.
const AGREE: u32 = 3;
const TO_ONE: u32 = 5;
/// A slot still not clear after this many tries stays unknown in that life.
const TRIES: u32 = 24;

/// Whether a finished, read game is still to be looked at.
pub fn wanted(s: &Session) -> bool {
    s.ended_ms.is_some() && !s.footage_deleted && !s.chunks.is_empty() && !s.matches.is_empty() && !crate::postmatch::pending(s) && s.loadouts.as_ref().is_none_or(|x| x.version < LOADOUT_VERSION)
}

/// Looks at a game and keeps what there is in its report. False: nothing was
/// to be done, or no video could be read. An error when `stop` says so.
pub fn run(store: &Store, id: &str, stop: &dyn Fn() -> bool) -> Result<bool> {
    if !store.session_path(id).exists() {
        return Ok(false);
    }
    let s = store.load_session(id)?;
    if !wanted(&s) {
        return Ok(false);
    }
    let t = std::time::Instant::now();
    let Some(seen) = look(&s, &|f| store.chunk_path(f), EVERY_MS, stop)? else { return Ok(false) };
    log::info!("loadout {id}: {} in {} rounds, in {:.1} s", seen.had.len(), s.matches.len(), t.elapsed().as_secs_f32());
    store.edit(id, |s| Ok(s.loadouts = Some(seen)))?;
    Ok(true)
}

/// One life, as it is looked at.
#[derive(Default)]
struct Life {
    from_ms: i64,
    to_ms: i64,
    votes: [Vec<(&'static str, u32)>; 5],
    tries: [u32; 5],
    held: [u32; 5],
}

impl Life {
    fn item(&self, n: usize) -> Option<&'static str> {
        let all: u32 = self.votes[n].iter().map(|v| v.1).sum();
        self.votes[n].iter().max_by_key(|v| v.1).filter(|v| v.1 >= AGREE && (all - v.1) * TO_ONE <= v.1).map(|v| v.0)
    }
    /// Whose hands these are, by the weapon or else the specialization.
    fn class(&self) -> Classes {
        [1, 0].iter().find_map(|&n| self.item(n)).map_or(ANY, carried_by)
    }
    fn had(&self) -> Had {
        Had { from_ms: self.from_ms, to_ms: self.to_ms, items: std::array::from_fn(|n| self.item(n).map(Into::into)), held: self.held }
    }
}

/// One look: when, which slot was in hand, and the kinds of the slots looked at.
pub struct Look {
    pub t_ms: i64,
    pub hand: usize,
    pub kinds: [Vec<&'static str>; 5],
}

/// What the video of a game has. None: none of it could be read.
pub fn look(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf, every_ms: i64, stop: &dyn Fn() -> bool) -> Result<Option<Loadouts>> {
    let mut chunks: Vec<_> = s.chunks.iter().map(|c| (c, chunk_path(&c.file))).filter(|c| c.1.exists()).collect();
    chunks.sort_by_key(|c| c.0.start_ms);
    let decoder = Decoder::of(s);
    let mut read = false;
    let mut out = Loadouts { version: LOADOUT_VERSION, had: Vec::new() };
    for m in &s.matches {
        let (from, to) = (m.started_ms, m.ended_ms.or(s.ended_ms).unwrap_or(i64::MAX));
        let mut lives: Vec<Life> = Vec::new();
        for (c, path) in chunks.iter().filter(|c| c.0.end_ms > from && c.0.start_ms < to) {
            let r = match decoder.open_single(path) {
                Ok(r) => r,
                Err(e) => {
                    log::warn!("loadout: {}: {e:#}", c.file);
                    continue;
                }
            };
            let mut last = i64::MIN;
            let mut at = (from - c.start_ms).max(0);
            while at < to.min(c.end_ms) - c.start_ms {
                if stop() {
                    bail!("stopped: a game started");
                }
                let Ok(Some((ms, row))) = r.seek(at).and_then(|_| r.next_with(|f| Row::of(f, CORNER))) else { break };
                read = true;
                at += every_ms;
                let t = c.start_ms + ms;
                // The same whole picture again: they lie further apart in this file.
                let new = ms > std::mem::replace(&mut last, ms);
                let Some(row) = row.flatten().filter(|_| new && t >= from) else { continue };
                if lives.last().is_none_or(|l| t - l.to_ms > every_ms + GAP_MS) {
                    lives.push(Life { from_ms: t, ..Default::default() });
                }
                let l = lives.last_mut().expect("just put there");
                l.to_ms = t;
                l.held[row.hand] += (every_ms / 1_000) as u32;
                let want: [bool; 5] = std::array::from_fn(|n| l.item(n).is_none() && l.tries[n] < TRIES);
                let kinds = if want.contains(&true) { row.kinds(want, l.class()) } else { Default::default() };
                for n in 0..5 {
                    l.tries[n] += want[n] as u32;
                    if let [k] = kinds[n][..] {
                        match l.votes[n].iter_mut().find(|v| v.0 == k) {
                            Some(v) => v.1 += 1,
                            None => l.votes[n].push((k, 1)),
                        }
                    }
                }
            }
        }
        for life in lives {
            join(&mut out.had, life, from);
        }
        // Before the round, or a moment of something else: it says nothing.
        out.had.retain(|h| h.items.iter().any(Option::is_some));
    }
    Ok(read.then_some(out))
}

/// Adds a life: to the one before it in the same round when nothing seen in
/// it says something else. Short lives are often too short to be sure of a
/// slot by themselves.
fn join(all: &mut Vec<Had>, life: Life, round_from: i64) {
    // The weapon: the same wherever it was clear. A gadget: once may be misread.
    let fits = |n: usize, was: &Option<String>| {
        let same: u32 = life.votes[n].iter().filter(|v| was.as_deref() == Some(v.0)).map(|v| v.1).sum();
        let other = life.votes[n].iter().map(|v| v.1).sum::<u32>() - same;
        was.is_none() || other == 0 || n != 1 && other <= same.max(1)
    };
    let now = life.had();
    if let Some(l) = all.last_mut().filter(|l| l.from_ms >= round_from) {
        if l.items[1].is_some() && (0..5).all(|n| fits(n, &l.items[n])) {
            l.to_ms = now.to_ms;
            l.items.iter_mut().zip(now.items).for_each(|(a, b)| *a = a.take().or(b));
            l.held.iter_mut().zip(now.held).for_each(|(a, b)| *a += b);
            return;
        }
    }
    all.push(now);
}

/// Every look at a place in the rounds, everything in it named (developer).
pub fn every_look(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf, place: [f32; 4]) -> Result<Vec<Look>> {
    let decoder = Decoder::of(s);
    let mut out = Vec::new();
    for c in &s.chunks {
        let Ok(r) = decoder.open_single(&chunk_path(&c.file)) else { continue };
        for at in (0..c.end_ms - c.start_ms).step_by(KEYFRAME_MS as usize) {
            if !s.matches.iter().any(|m| (m.started_ms..=m.ended_ms.unwrap_or(i64::MAX)).contains(&(c.start_ms + at))) {
                continue;
            }
            let Ok(Some((ms, row))) = r.seek(at).and_then(|_| r.next_with(|f| Row::of(f, place))) else { break };
            let kinds = row.as_ref().and_then(|x| x.as_ref()).map(|x| x.kinds([true; 5], ANY));
            out.push(Look { t_ms: c.start_ms + ms, hand: row.flatten().map_or(9, |x| x.hand), kinds: kinds.unwrap_or_default() });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AKM: [&str; 5] = ["dematerializer", "akm", "pyro_grenade", "jump_pad", "defibrillator"];

    /// A life from `at` with the weapon in hand, each slot seen so often ("" never).
    fn life(at: i64, items: [&'static str; 5], seen: u32) -> Life {
        let votes = items.map(|k| if k.is_empty() { vec![] } else { vec![(k, seen)] });
        Life { from_ms: at, to_ms: at + 6_000 * seen as i64, votes, held: [0, 6 * seen, 0, 0, 0], ..Default::default() }
    }
    fn joined(lives: Vec<Life>) -> Vec<(Vec<String>, u32)> {
        let mut all = Vec::new();
        lives.into_iter().for_each(|l| join(&mut all, l, 0));
        all.iter().map(|h| (h.items.iter().map(|i| i.clone().unwrap_or("?".into())).collect(), h.held[1])).collect()
    }

    #[test]
    fn a_slot_takes_three_pictures_that_agree() {
        let mut l = life(0, AKM, 2);
        assert_eq!(l.item(1), None);
        l.votes[1] = vec![("akm", 3)];
        assert_eq!(l.item(1), Some("akm"));
        l.votes[1].push(("fcar", 1));
        assert_eq!(l.item(1), None);
        l.votes[1][0].1 = 5;
        assert_eq!(l.item(1), Some("akm"));
    }

    #[test]
    fn the_weapon_or_the_specialization_says_the_class() {
        use crate::killicon::{LIGHT, MEDIUM};
        assert_eq!(life(0, AKM, 3).class(), MEDIUM);
        assert_eq!(life(0, ["grappling_hook", "", "frag_grenade", "", ""], 3).class(), LIGHT);
        // Seen too rarely, or carried by everybody.
        assert_eq!((life(0, AKM, 2).class(), life(0, ["", "", "frag_grenade", "", ""], 3).class()), (ANY, ANY));
    }

    #[test]
    fn lives_with_the_same_loadout_are_one() {
        let sonar = ["dematerializer", "akm", "sonar_grenade", "jump_pad", "defibrillator"];
        assert_eq!(joined(vec![life(0, AKM, 5), life(60_000, AKM, 1), life(90_000, ["", "akm", "", "", ""], 8)]), [(AKM.map(String::from).to_vec(), 84)]);
        assert_eq!(joined(vec![life(0, AKM, 5), life(60_000, sonar, 5), life(120_000, sonar, 2)]).len(), 2);
        // One picture of another gadget may be a misread, one of another weapon
        // is no longer sure.
        assert_eq!(joined(vec![life(0, AKM, 5), life(60_000, sonar, 1)]).len(), 1);
        let short = joined(vec![life(0, AKM, 5), life(60_000, ["", "cerberus_12ga", "", "", ""], 1)]);
        assert_eq!((short.len(), &short[1].0[1][..]), (2, "?"));
    }

    #[test]
    fn a_round_starts_afresh() {
        let mut all = Vec::new();
        join(&mut all, life(0, AKM, 5), 0);
        join(&mut all, life(700_000, AKM, 5), 690_000);
        assert_eq!(all.len(), 2);
    }

    #[test]
    fn looked_at_once_after_the_game_was_read() {
        let mut s = Session::new(0, "Me#1234");
        s.chunks.push(crate::session::ChunkRef::new("a.mp4", 0, 1));
        s.matches.push(serde_json::from_value(serde_json::json!({ "index": 1, "label": "", "started_ms": 0, "ended_ms": 1, "events": [], "scoreboards": [], "stats": crate::session::Stats::default() })).unwrap());
        assert!(!wanted(&s), "still on");
        (s.ended_ms, s.rounds, s.looks, s.banners, s.results, s.art) = (Some(1), 9, 9, 9, 9, 9);
        assert!(wanted(&s));
        s.chunks[0].shrunk = Some(5_000_000);
        assert!(wanted(&s), "made smaller: still");
        // A report without it is as it always was.
        assert!(!serde_json::to_string(&s).unwrap().contains("loadouts"));
        s.loadouts = Some(Loadouts { version: LOADOUT_VERSION, had: Vec::new() });
        assert!(!wanted(&s));
        s.loadouts = None;
        s.footage_deleted = true;
        assert!(!wanted(&s));
    }
}
