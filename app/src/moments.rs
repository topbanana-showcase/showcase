//! Best moments: what you did best in a finished game, best first; the first
//! one is its play of the game (`Moment::best`), if it is worth it.
//!
//! Your elims and revives that follow one another are one fight. It counts
//! with two elims or more; a cashout of your team's can make a moment with one
//! or none. You are always the star: what your teammates did alone is none. The
//! owner's 66 ratings (2026-12-22) say what is great, elims close together and
//! one of:
//!
//! * the last one alive, and you win two elims or more: 30;
//! * a whole enemy team by yourself: 30;
//! * your team took out a whole team together within 8 s with at most one of
//!   you down: 15 for each of them that was yours, 5 when that was your only
//!   elim. 31 of 140 wipes in 33 games were that fast;
//! * a cashout the fight led to (stolen, paid, or a try at stealing it held
//!   off), whenever in the round: 30, or 10 with a single elim and more of
//!   your help;
//! * in its place, a late one that put you through or won the round: 40, or 25
//!   with a single elim. One that didn't is worth nothing more: the owner wants none that didn't matter.
//!
//! Two of your elims within 8 s that were the end of a team, with none of the
//! above, add 5: better than another double elim, not great by themselves.
//!
//! Your assists and revives around such a cashout add 5 each. Without any elim
//! the late one that decided the round is worth 20, your own steal that won the
//! tournament 60, a teammate's only 10 and only when you helped ("i do basically
//! nothing the entire clip", 24 December: three quick elims of yours are better). A fight while your
//! team's cashout ran, which then paid, gets 10.
//!
//! A steal in the last seconds before it pays adds up to 15 more.
//!
//! Nearly down and an elim after that all the same: 10, with two 20
//! (`crate::hp`). No gold star for it, and nothing where health wasn't read.
//!
//! What you used a gadget for is a play: 15 for each gadget that took somebody
//! out (`madewith::gadgets`), 25 for each further one the same throw or blast
//! got. The 15 lift its place but make no gold star, the 25 can. A thrown one
//! counts with a single elim too, if you were still up ("a perfectly thrown pyro
//! grenade" finishing somebody, 25 December). Whom you finish off right after
//! with your weapon is in the same fight, so it is one play with it; whether it
//! was the grenade that weakened them isn't read, and nowhere said. No icon
//! read, no gadget.
//!
//! Elims come first: the first one adds 10, each further one 15 right after the one before,
//! fading to nothing 20 s after it. Half if you went down right after (not
//! when a cashout decided the round: there it was worth it). What came of a
//! fight only ever adds: a round lost or no cashout takes nothing away. From
//! `GREAT` on it may go on the front page. A revive between two elims, two elims
//! at once, the buzzer and computer players made no difference. What a moment is
//! called: `crate::momentnames`.
//!
//! Points alone don't list one: it also needs a real fight of yours (`Moment::fought`).
//! The owner's marks (25 December): an elim, a revive and a teammate's steal, or
//! two elims half a minute apart, are no highlight, but good for the montage. So
//! those are only for it (`Moment::rest`), as long as the game keeps `KEPT` others:
//! someone without many great moments still has some.
//!
//! Whether the video still exists changes nothing here (`Moment::watch`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::hp::Health;
use crate::lobby::{KILL_ROW_MS, KillRec, OWN_SLOT, slot_for};
use crate::action::{Action, Deed, What};
use crate::madewith::Gadget;
use crate::momentnames::{Cashed, Facts, words};
use crate::objectives::{Decided, Objective, ObjectiveKind, Then, Who};
use crate::session::{Event, EventKind, EventStatus, Match, Session};
use crate::types::{EndKind, Source};

/// Listed per game, at most.
pub const MAX_PER_GAME: usize = 8;
/// One without a real fight is still listed while its game has no more than this.
const KEPT: usize = 2;
/// Two of your elims this close are a real fight (the owner cut a clip of two that
/// were 16 s apart, and wanted none of two that were 31 s apart).
const FOUGHT_MS: i64 = 20_000;
/// The fewest points of a great one: two elims within 10 s and one of the
/// things above, or one and the cashout that decided the round.
const GREAT: i64 = 45;
/// The highlight of the match is rarer than a great one: this many points, or a
/// whole team down with you as the last one alive, or the cashout that won it
/// all ("truly incredible", the owner, 24 December: of 86 rated clips 18 have
/// it, 4.5 stars on average and none with 3 or fewer).
const STAR: i64 = 60;
/// An elim right after the one before it, fading to nothing at `FADE_MS`. "The
/// highlights should emphasize elims over anything else" (the owner, 25
/// December; it was 10, and six elims with a team wipe came to 39). For a gold
/// star it counts as before: those stay the few they are.
const QUICK: i64 = 15;
const QUICK_STAR: i64 = 10;
const FADE_MS: i64 = 20_000;
/// The fewest elims of a fight that decided nothing.
const FIGHT_ELIMS: usize = 2;
/// A cashout the fight led to; with a single elim only when you helped more.
const CASH: i64 = 30;
const CASH_ONE: i64 = 10;
/// A late one that decided the round. With a single elim it is still great (both
/// rated ones are), but behind a real fight.
const DECIDED: i64 = 40;
const DECIDED_ONE: i64 = 25;
/// A late cashout of yours that decided the round, without an elim near it.
const UNFOUGHT: i64 = 20;
/// The same, but a teammate's, and you helped.
const THEIRS: i64 = 10;
/// The same, stolen by you, and it won the tournament.
const CROWN: i64 = 60;
/// A steal just before it paid, that you fought for (or your own that won the
/// tournament: any other quiet one is "a wash", the owner): all of
/// it up to `CLOSE_MS`, fading to nothing at `CLOSE_FADE_MS`. Rated 4.75 stars
/// on average when it paid within 10 s, 4.0 when later (18 steals; "a close
/// moment like this is what the finals is all about", 24 December).
const CLOSE: i64 = 15;
const CLOSE_MS: i64 = 10_000;
const CLOSE_FADE_MS: i64 = 30_000;
/// Each assist and revive of yours around a cashout of your team's.
const HELP: i64 = 5;
/// Your team took out a whole team together, this fast: for each of them that
/// was yours, or for the only elim you had ...
const STOMP: i64 = 15;
const STOMP_ONE: i64 = 5;
const STOMP_MS: i64 = 8_000;
/// ... with this many elims, assists and revives of yours in it.
const STOMP_PARTS: usize = 2;
/// Two elims this close together that were the end of a whole team: rated 3.9
/// stars on average, others as quick 3.1 (14 clips).
const FINISHED: i64 = 5;
const FINISHED_MS: i64 = 8_000;
/// A fight while your team's cashout ran, which then paid.
const HELD: i64 = 10;
/// A gadget that took somebody out: by itself it ranks above two quick elims ...
const GADGET: i64 = 15;
/// ... and each further one with the same throw or blast. Two of them are great,
/// three are what the owner calls "a rare moment".
const SAME_USE: i64 = 25;
/// You were nearly down, no more than `LOW` percent, and still took one of them
/// out before you were well again; the same with two or more. The 3 rated clips
/// that have it got 4.5 stars on average, the 55 others with health read 3.8.
/// It lifts a play among its game's best and makes no gold star by itself.
const CLOSE_CALL: i64 = 10;
const CLOSE_CALL_MORE: i64 = 20;
const LOW: i16 = 20;
/// The bars are ahead of the pop-ups and lines by about this much.
const BARS_MS: i64 = 1_000;
/// The fewest points of a game's best moment: two elims within 10 s.
const WORTH: i64 = 17;
/// A cashout this soon after a fight is shown with it.
const SOON_MS: i64 = 15_000;
/// Elims and revives this close together are one fight.
const LINK_MS: i64 = 15_000;
/// From a fight's first act to its last, so its clip fits a minute.
const FIGHT_MAX_MS: i64 = 45_000;
/// Down this soon after your last act: you didn't come out of it.
const AFTER_MS: i64 = 6_000;
/// A round's end is read off the screens after it, this long after its clock
/// ran out.
const END_READ_MS: i64 = 7_000;
/// Whether late cashouts count at all. On trial: off, and moments come from
/// the fights alone.
const CASHOUTS: bool = true;
/// A steal that decided the round is a moment in its last minute.
const LAST_MINUTE_MS: i64 = 60_000;
/// A cashout started with no more than this on the clock.
const LATE_START_MS: i64 = 20_000;
/// Stealing takes about this long; it is read when it is done.
const STEAL_MS: i64 = 8_000;
/// Players a team has, where teams can be wiped.
const TEAM: usize = 3;
/// A team is wiped by kills at most this far apart (as `lobby` counts it).
const WIPE_MS: i64 = 25_000;
/// A teammate who went down can be back this soon (the count on screen starts
/// at 15 or 30) ...
const DOWN_MS: i64 = 14_000;
/// ... and at the latest after about this. In between, only what the feed
/// shows next (revived, or your team wiped) tells they were still down.
const DOWN_MAX_MS: i64 = 31_000;
/// Kill-feed rows and pop-ups of one kill are read up to this far apart.
const SAME_MS: i64 = 2_500;
/// Shown before the fight (the reads are 1 to 2 s late), and before a teammate
/// went down.
const LEAD_IN_MS: i64 = 5_000;
const LEAD_DOWN_MS: i64 = 2_000;
/// A grenade was in the air so long before that (14 throws in the videos): it is
/// what there is to see.
const LEAD_THROW_MS: i64 = 3_000;
/// Still the same clip when you do something this soon after it (you may be going
/// for the next one: Bernal 2026-12-05, 5:39) ...
const TAIL_MS: i64 = 8_000;
/// ... and shown after the last of it when nothing more happened: just long
/// enough to see it and read its pop-up. It was on screen about half a second
/// before its time here (21 of 23 looked at on 25 December). 8 and 4 seconds
/// were both too much standing around.
const TAIL_END_MS: i64 = 2_000;
/// Once you are down, a teammate's part is still shown this long.
const WATCH_MS: i64 = 10_000;
/// A clip starts before your teammates went down, as far back as this.
const BUILD_UP_MS: i64 = 10_000;
const CLIP_MAX_MS: i64 = 60_000;
/// A steal that decided it, without a fight: getting there in time is the
/// story, and of the win only that it is one (the owner, 23 December).
const RUN_UP_MS: i64 = 25_000;
const AFTER_WIN_MS: i64 = 5_000;
/// Kept as recorded before and after a moment: its clip can still be moved.
const ROOM_MS: i64 = 15_000;
/// So many of a game's best moments stay as recorded without being saved.
const TOP: usize = 3;
/// The longest name a player can give one.
const NAME_MAX: usize = 40;
/// Recordings this close together play on as one.
const JOIN_MS: i64 = 2_000;
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Moment {
    /// The game's id.
    pub game: String,
    /// Which round (index into the game's matches).
    pub round: usize,
    /// The clip: the build-up and what came of it included.
    pub start_ms: i64,
    pub end_ms: i64,
    /// The first elim; the cashout where there is none.
    pub at_ms: i64,
    /// A short call, "Told you it wasn't over", and under it what happened:
    /// "1v2, 2 elims in 7 seconds, 1 revive" (`crate::momentnames`).
    pub title: String,
    pub detail: String,
    #[serde(skip)]
    pub facts: Facts,
    /// What it can be found by: "steal", "wipe", "elims" (three or more), "revive",
    /// "alone" (as the last one alive), "late" (a cashout paid seconds later).
    pub sorts: Vec<String>,
    pub score: i64,
    /// Good enough for the front page; the others only for their own game.
    pub great: bool,
    /// One of the few that may be the highlight of its match.
    pub star: bool,
    /// The game's best one, its play of the game. A game without a good one has
    /// none.
    pub best: bool,
    /// The gadget behind two of its elims or more, where that is proven.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub made_with: Option<String>,
    /// A real fight of yours: two elims close together, your own steal, or a cashout
    /// that put you through or won.
    #[serde(skip)]
    pub fought: bool,
    /// Without one, in a game that has enough others: only the montage may use it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub rest: bool,
    /// Its video is still here: it can be played and clipped.
    pub watch: bool,
    /// Saved by the player: it stays on the Highlights page, with its video.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub saved: bool,
    /// The player's thumb: 1 up, -1 down, 0 none.
    #[serde(skip_serializing_if = "is_zero")]
    pub vote: i8,
    /// What you did in it (`crate::action`): what the montage shows.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub action: Vec<Action>,
    /// When one of them was isn't known exactly yet (`crate::beat`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub rough: bool,
}

fn is_zero(x: &i8) -> bool {
    *x == 0
}

/// What the player said about one moment, kept in its game's report. It is
/// found again by its time, so a new read of the game doesn't lose it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub at_ms: i64,
    pub start_ms: i64,
    pub end_ms: i64,
    pub round: usize,
    pub title: String,
    pub detail: String,
    #[serde(default)]
    pub saved: bool,
    #[serde(default)]
    pub vote: i8,
    /// The player's own name for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sorts: Vec<String>,
    /// A star the player took off the saved ones: the app doesn't save it again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub let_go: bool,
}

impl Mark {
    fn is_of(&self, m: &Moment) -> bool {
        (m.start_ms..=m.end_ms).contains(&self.at_ms)
    }
    /// Its video has to stay, and stays as it was recorded. One saved before the
    /// run-up was shown knows a later start.
    pub fn needs(&self, start_ms: i64, end_ms: i64) -> bool {
        self.saved && start_ms < self.end_ms + ROOM_MS && end_ms > self.start_ms.min(self.at_ms - RUN_UP_MS) - ROOM_MS
    }
}

/// From when to when the video of a game's best moments stays as recorded.
/// One with a thumb down makes room for the next.
pub fn top(all: &[Moment]) -> Vec<(i64, i64)> {
    all.iter().filter(|m| m.vote >= 0 && !m.rest).take(TOP).map(|m| (m.start_ms - ROOM_MS, m.end_ms + ROOM_MS)).collect()
}

/// The ones that are listed, and those only the montage may use.
pub fn listed(all: Vec<Moment>) -> (Vec<Moment>, Vec<Moment>) {
    all.into_iter().partition(|m| !m.rest)
}

/// Saves the moment at `at_ms` and sets its thumb, or takes both back.
pub fn mark(s: &mut Session, all: &[Moment], at_ms: i64, saved: bool, vote: i8) -> anyhow::Result<()> {
    remark(s, all, at_ms, |k| {
        k.let_go = !saved && (k.let_go || k.saved);
        (k.saved, k.vote) = (saved, vote.signum());
    })
}

/// The stars the app saves by itself (`Settings::save_stars`): not without their
/// video, nor one with a thumb down or that the player took off again.
pub fn stars_to_save(s: &Session, all: &[Moment]) -> Vec<i64> {
    all.iter().filter(|m| m.star && m.watch && !m.saved && m.vote >= 0 && !s.marks.iter().any(|k| k.let_go && k.is_of(m))).map(|m| m.at_ms).collect()
}

/// Gives the moment at `at_ms` the player's own name; an empty one takes it back.
pub fn name(s: &mut Session, all: &[Moment], at_ms: i64, name: &str) -> anyhow::Result<()> {
    let name: String = name.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(NAME_MAX).collect();
    remark(s, all, at_ms, |k| k.name = Some(name).filter(|n| !n.is_empty()))
}

/// What the player said about a moment, changed; one that says nothing goes.
fn remark(s: &mut Session, all: &[Moment], at_ms: i64, change: impl FnOnce(&mut Mark)) -> anyhow::Result<()> {
    let m = all.iter().find(|m| m.at_ms == at_ms).ok_or_else(|| anyhow::anyhow!("This highlight isn't there anymore."))?;
    let was = s.marks.iter().find(|k| k.is_of(m));
    // Its title is the app's own, also while it has the player's.
    let title = was.filter(|k| k.name.is_some()).map_or(&m.title, |k| &k.title).clone();
    let mut k = Mark { at_ms, start_ms: m.start_ms, end_ms: m.end_ms, round: m.round, title, detail: m.detail.clone(), saved: m.saved, vote: m.vote, name: was.and_then(|k| k.name.clone()), sorts: m.sorts.clone(), let_go: was.is_some_and(|k| k.let_go) };
    change(&mut k);
    s.marks.retain(|k| !k.is_of(m));
    if k.saved || k.vote != 0 || k.name.is_some() || (k.let_go && m.star) {
        s.marks.push(k);
    }
    Ok(())
}

/// A highlight's name, which it keeps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Called {
    pub at_ms: i64,
    pub name: String,
}

/// The name a moment was given: a saved one's in any case, another's as long as
/// it's still true (an elim may have been taken off since).
fn given(s: &Session, m: &Moment) -> Option<String> {
    let saved = s.marks.iter().find(|k| k.saved && k.is_of(m)).map(|k| k.title.clone());
    saved.or_else(|| {
        let c = s.called.iter().find(|c| (m.start_ms..=m.end_ms).contains(&c.at_ms))?;
        let base = c.name.split(", again").next().and_then(|n| n.split(", take ").next())?;
        m.facts.names(&s.id).iter().any(|n| n.0 == c.name || n.0 == base).then(|| c.name.clone())
    })
}

/// Gives every highlight that can be watched or is saved a name of its own,
/// one that no other of them has, the oldest game first. Those that have one
/// keep it. `games`: with their moments. Returns the games that changed.
pub fn give_names(games: &mut [(&mut Session, Vec<Moment>)]) -> Vec<String> {
    let mut taken: std::collections::HashSet<String> = Default::default();
    let mut without: Vec<(usize, usize)> = Vec::new();
    for (g, (s, all)) in games.iter().enumerate() {
        for (i, m) in all.iter().enumerate().filter(|(_, m)| m.watch || m.saved) {
            let own = s.marks.iter().find(|k| k.is_of(m)).and_then(|k| k.name.as_ref());
            let has = own.cloned().or_else(|| given(s, m));
            // Two had the same before names were kept: the later one gets another.
            if !has.is_some_and(|n| taken.insert(n)) && own.is_none() {
                without.push((g, i));
            }
        }
    }
    let mut changed = Vec::new();
    for (g, i) in without {
        let (s, all) = &mut games[g];
        let m = &all[i];
        let Some(name) = crate::momentnames::free(&m.facts.names(&s.id), |n| taken.contains(n)) else { continue };
        taken.insert(name.clone());
        for k in s.marks.iter_mut().filter(|k| k.is_of(m)) {
            k.title = name.clone();
        }
        s.called.retain(|c| !(m.start_ms..=m.end_ms).contains(&c.at_ms));
        s.called.push(Called { at_ms: m.at_ms, name });
        if changed.last() != Some(&s.id) {
            changed.push(s.id.clone());
        }
    }
    changed
}

/// The best moments of a finished game, best first, none overlapping.
/// `footage`: the spans of the game's recordings that still exist. They only
/// decide what can be watched, never what is found or how it ranks.
pub fn find(s: &Session, footage: &[(i64, i64)]) -> Vec<Moment> {
    let Some(ended) = s.ended_ms else { return Vec::new() };
    let footage = joined(footage);
    let made = Made { names: crate::madewith::of_events(s), gadgets: crate::madewith::gadgets(s) };
    let mut all: Vec<(Moment, i64)> = Vec::new();
    let mut deeds = Vec::new(); // of each round
    for (round, m) in s.matches.iter().enumerate() {
        let r = Round::of(m, ended, s.tournament, &made);
        deeds.push(r.deeds());
        let action = |f: &[Act]| crate::action::of(s, m, &deeds[round], (f[0].t_ms, f[f.len() - 1].t_ms), r.over_ms);
        all.extend(r.fights().iter().filter_map(|f| Some(Moment { action: action(f), ..r.moment(f, &footage)? })).map(|x| (r.run_up(&x, &footage), x)).map(|(from, x)| (Moment { game: s.id.clone(), round, ..x }, from)));
    }
    all.sort_by_key(|(x, _)| (std::cmp::Reverse(x.score), x.start_ms));
    let mut out: Vec<Moment> = Vec::new();
    let mut run_ups = Vec::new();
    for (x, from) in all {
        if out.len() < MAX_PER_GAME && out.iter().all(|o| x.end_ms <= o.start_ms || x.start_ms >= o.end_ms) {
            run_ups.push(from);
            out.push(x);
        }
    }
    // As far as it doesn't run into the one before.
    for (i, from) in run_ups.into_iter().enumerate() {
        let before = out.iter().map(|o| o.end_ms).filter(|&e| e <= out[i].start_ms).max().unwrap_or(i64::MIN);
        out[i].start_ms = from.max(before);
    }
    for x in &mut out {
        x.rough = !crate::action::wanted(s, &deeds[x.round], x.looked()).is_empty();
        let thrown = crate::madewith::one_throw(&s.matches[x.round], x.at_ms, x.end_ms);
        if let Some(k) = s.marks.iter().find(|k| k.is_of(x)) {
            (x.saved, x.vote) = (k.saved, k.vote);
        }
        x.made_with = thrown.map(|t| t.0.to_string());
        x.facts.one_throw = thrown.map(|t| (t.0.to_string(), t.1));
        x.facts.map = s.matches[x.round].map.clone().or_else(|| s.map.clone());
    }
    let named: Vec<_> = out.iter().map(|x| (x.facts.clone(), given(s, x))).collect();
    for (x, w) in out.iter_mut().zip(words(&s.id, &named)) {
        (x.title, x.detail, x.sorts) = (w.name, w.line, x.facts.sorts());
        if let Some(own) = s.marks.iter().find(|k| k.is_of(x)).and_then(|k| k.name.clone()) {
            x.title = own;
        }
    }
    // The least of them go first. What the player saved, liked or named stays.
    let mut left = out.iter().filter(|m| m.vote >= 0).count();
    for m in out.iter_mut().rev().filter(|m| !m.fought && !m.star && m.vote >= 0) {
        if left > KEPT && !s.marks.iter().any(|k| (k.saved || k.vote > 0 || k.name.is_some()) && k.is_of(m)) {
            m.rest = true;
            left -= 1;
        }
    }
    if let Some(m) = out.iter_mut().find(|m| !m.rest).filter(|m| m.score >= WORTH) {
        m.best = true;
    }
    // A saved one that isn't found any more stays as it was saved.
    for k in s.marks.iter().filter(|k| k.saved && k.round < s.matches.len()) {
        if !out.iter().any(|m| k.is_of(m)) {
            let watch = footage.iter().any(|f| f.0 <= k.at_ms && k.at_ms < f.1);
            out.push(Moment { game: s.id.clone(), round: k.round, start_ms: k.start_ms, end_ms: k.end_ms, at_ms: k.at_ms, title: k.name.as_ref().unwrap_or(&k.title).clone(), detail: k.detail.clone(), facts: Facts::default(), sorts: k.sorts.clone(), score: 0, great: false, star: false, best: false, made_with: None, fought: true, rest: false, watch, saved: true, vote: k.vote, action: Vec::new(), rough: false });
        }
    }
    out
}

impl Moment {
    /// From when to when it's looked at closely. A save or a steal can be before its first elim.
    fn looked(&self) -> (i64, i64) {
        (self.action.first().map_or(self.at_ms, |a| a.first_ms.min(self.at_ms)), self.end_ms)
    }
}

/// What still has to be looked at for the action of this highlight.
pub(crate) fn to_look_at(s: &Session, x: &Moment) -> Vec<Deed> {
    let Some(ended) = s.ended_ms else { return Vec::new() };
    let r = Round::of(&s.matches[x.round], ended, s.tournament, &Made { names: Default::default(), gadgets: Default::default() });
    crate::action::wanted(s, &r.deeds(), x.looked())
}

/// Something you did in a fight.
#[derive(Debug, Clone)]
struct Act {
    t_ms: i64,
    did: Did,
}

#[derive(Debug, Clone, PartialEq)]
enum Did {
    Elim(Enemy),
    /// A teammate.
    Revive,
    Cash(Cash),
}

impl Act {
    fn elim(&self) -> Option<&Enemy> {
        if let Did::Elim(e) = &self.did { Some(e) } else { None }
    }
    fn cash(&self) -> Option<&Cash> {
        if let Did::Cash(c) = &self.did { Some(c) } else { None }
    }
}

/// A cashout of your team's.
#[derive(Debug, Clone, PartialEq)]
struct Cash {
    kind: ObjectiveKind,
    /// By you, not a teammate.
    yours: bool,
    /// Late, and without it your team wouldn't have won or gone through.
    decided: Option<Decided>,
    paid_ms: Option<i64>,
    amount: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
struct Enemy {
    name: Option<String>,
    team: Option<String>,
}

/// What your elims were made with, by their events, where that was read.
struct Made {
    names: BTreeMap<u32, &'static str>,
    gadgets: BTreeMap<u32, Gadget>,
}

/// An enemy team your team wiped.
struct Wipe {
    t_ms: i64,
    team: String,
    /// Every one of them was yours.
    solo: bool,
    /// Three players, from the first one's last death to the last one's.
    took: Option<(i64, i64)>,
}

/// What the reads say of a round, as far as fights go.
struct Round {
    acts: Vec<Act>,
    wipes: Vec<Wipe>,
    /// When you went down.
    deaths: Vec<i64>,
    /// When you had an assist or an elim.
    busy: Vec<i64>,
    /// When you had an assist.
    assists: Vec<i64>,
    /// What your elims were made with, where that was read.
    made: Vec<(i64, &'static str)>,
    /// Those with a gadget.
    gadgets: Vec<(i64, Gadget)>,
    /// When somebody got you back up.
    raised: Vec<i64>,
    /// Which of your revives were surely with the defibrillator, by their own row in the feed.
    saves: Vec<i64>,
    /// When each teammate was surely down.
    downs: Vec<Vec<(i64, i64)>>,
    /// When you were surely the last one alive (teams of three).
    alone: Vec<(i64, i64)>,
    /// Your team's cashouts that paid, from their start or steal on.
    held: Vec<(i64, i64)>,
    /// When your team started, stole, defended or got a cashout.
    cash_ms: Vec<i64>,
    /// Won here means the tournament.
    tournament: bool,
    /// When its clock ran out, about.
    over_ms: i64,
    health: Health,
    /// As far as the replay shows of the round.
    span: (i64, i64),
}

/// Counted, and at a time that was really read (the board's own additions
/// only say it happened between two looks at the board).
pub(crate) fn counted(e: &Event) -> bool {
    matches!(e.status, EventStatus::Confirmed | EventStatus::Unverified) && e.source != Source::Scoreboard
}

pub(crate) fn real_kill(k: &KillRec) -> bool {
    !k.revive && !k.team_wipe && !k.duplicate
}

pub(crate) fn is_own(team: &Option<String>) -> bool {
    team.as_deref() == Some(OWN_SLOT)
}

impl Round {
    fn of(m: &Match, game_ended: i64, tournament: bool, made: &Made) -> Round {
        let mates: Vec<&str> = m.lobby.players.iter().filter(|p| is_own(&p.team) && !p.is_player).map(|p| p.name.as_str()).collect();
        let me = m.lobby.players.iter().find(|p| p.is_player).map(|p| p.name.clone());
        let mut events: Vec<&Event> = m.events.iter().filter(|e| counted(e)).collect();
        events.sort_by_key(|e| e.t_ms);
        let mut acts: Vec<Act> = Vec::new();
        for e in &events {
            let did = match e.kind {
                EventKind::Elim if !is_own(&e.team) => Did::Elim(Enemy { name: e.detail.clone(), team: e.team.clone() }),
                // Without a teammate's name it was you who got revived.
                EventKind::Revive if e.detail.as_deref().is_some_and(|d| mates.contains(&d)) => Did::Revive,
                _ => continue,
            };
            // The same enemy again at once: read twice.
            if matches!(&did, Did::Elim(Enemy { name: Some(_), .. })) && acts.iter().any(|a| a.did == did && e.t_ms - a.t_ms <= SAME_MS) {
                continue;
            }
            acts.push(Act { t_ms: e.t_ms, did });
        }
        let mut kills: Vec<&KillRec> = m.kills.iter().filter(|k| !k.duplicate).collect();
        kills.sort_by_key(|k| k.t_ms);
        let downs: Vec<Vec<(i64, i64)>> = mates.iter().map(|mate| downs(&kills, mate)).collect();
        let alone = match &downs[..] {
            [a, b] => a.iter().flat_map(|x| b.iter().map(|y| (x.0.max(y.0), x.1.min(y.1)))).filter(|x| x.0 <= x.1).collect(),
            _ => Vec::new(),
        };
        let ended_ms = m.ended_ms.unwrap_or(game_ended);
        acts.extend(cashouts(m, ended_ms - END_READ_MS));
        acts.sort_by_key(|a| a.t_ms);
        let ours = || m.objectives.iter().filter(|o| ours(o) && o.kind != ObjectiveKind::VaultOpened);
        Round {
            held: ours().filter(|o| o.then == Some(Then::Paid)).filter_map(|o| Some((o.t_ms, o.paid_ms?))).collect(),
            cash_ms: ours().map(|o| o.t_ms).collect(),
            tournament,
            wipes: wipes(&kills, &acts),
            acts,
            busy: events.iter().filter(|e| matches!(e.kind, EventKind::Elim | EventKind::Assist)).map(|e| e.t_ms).collect(),
            made: events.iter().filter(|e| e.kind == EventKind::Elim).filter_map(|e| Some((e.t_ms, *made.names.get(&e.id)?))).collect(),
            gadgets: events.iter().filter_map(|e| Some((e.t_ms, made.gadgets.get(&e.id)?.clone()))).collect(),
            saves: events.iter().filter(|e| e.kind == EventKind::Revive && kills.iter().any(|k| k.revive && k.made.as_deref() == Some(crate::madewith::DEFIB) && k.killer.is_some() && k.killer == me && k.victim.is_some() && k.victim == e.detail && (k.t_ms - e.t_ms).abs() <= SAME_MS)).map(|e| e.t_ms).collect(),
            raised: kills.iter().filter(|k| k.revive && k.victim.is_some() && k.victim == me).map(|k| k.t_ms).collect(),
            assists: events.iter().filter(|e| e.kind == EventKind::Assist).map(|e| e.t_ms).collect(),
            deaths: events.iter().filter(|e| e.kind == EventKind::Death).map(|e| e.t_ms).collect(),
            downs,
            alone,
            over_ms: ended_ms - END_READ_MS,
            health: m.health.clone(),
            span: (m.started_ms - 15_000, ended_ms + 10_000),
        }
    }

    /// Your elims, saves and steals, as the action of a highlight takes them.
    fn deeds(&self) -> Vec<Deed> {
        let of = |a: &Act| {
            let what = match &a.did {
                Did::Elim(_) => What::Elim,
                Did::Revive if self.saves.contains(&a.t_ms) => What::Save,
                Did::Cash(c) if c.yours && c.kind == ObjectiveKind::CashoutStolen => What::Steal,
                _ => return None,
            };
            Some(Deed { t_ms: a.t_ms, what, name: a.elim().and_then(|e| e.name.clone()) })
        };
        self.acts.iter().filter_map(of).collect()
    }

    /// Your acts, fight by fight: close together, or on one team as it was
    /// wiped. Going down ends a fight, unless you took them with you or your
    /// team got the cashout. A cashout belongs to the fight before it, which
    /// lasts until the team you fought is wiped, by whoever; only one that
    /// decided the round can come first.
    fn fights(&self) -> Vec<Vec<Act>> {
        let mut out: Vec<Vec<Act>> = Vec::new();
        for a in &self.acts {
            if let Some(f) = out.last_mut() {
                let team = |x: &Act| x.elim().and_then(|e| e.team.clone());
                let wiped = self.wipes.iter().filter(|w| a.cash().is_some() && w.t_ms <= a.t_ms + SAME_MS && f.iter().any(|x| team(x).as_ref() == Some(&w.team) && x.t_ms >= w.t_ms - WIPE_MS && x.t_ms <= w.t_ms + SAME_MS));
                let prev = wiped.map(|w| w.t_ms).fold(f[f.len() - 1].t_ms, i64::max);
                let same_wipe = team(a).is_some_and(|t| {
                    self.wipes.iter().any(|w| w.team == t && a.t_ms <= w.t_ms + SAME_MS && f.iter().any(|x| team(x).as_ref() == Some(&t) && x.t_ms >= w.t_ms - WIPE_MS))
                });
                let down = a.cash().is_none() && self.deaths.iter().any(|&d| d > prev && d < a.t_ms - SAME_MS);
                if (a.t_ms - prev <= LINK_MS || same_wipe) && a.t_ms - f[0].t_ms <= FIGHT_MAX_MS && !down {
                    f.push(a.clone());
                    continue;
                }
            }
            if a.cash().is_none_or(|c| c.decided.is_some()) {
                out.push(vec![a.clone()]);
            }
        }
        out
    }

    /// Your assists and revives in this time.
    fn helped(&self, from: i64, to: i64) -> usize {
        let revives = self.acts.iter().filter(|a| a.did == Did::Revive).map(|a| a.t_ms);
        self.assists.iter().copied().chain(revives).filter(|&t| t >= from && t <= to).count()
    }

    /// You lay on the floor: down a little before, and nobody got you up since.
    fn lying(&self, t: i64) -> bool {
        self.deaths.iter().any(|&d| d < t && t - d <= DOWN_MS && !self.raised.iter().any(|&r| r > d && r <= t))
    }

    /// How many of them were yours, when your team wiped them together and fast,
    /// you had a real part in it and never more than one of you was down.
    fn stomp(&self, w: &Wipe, elims: &[(i64, &Enemy)]) -> Option<usize> {
        let (from, to) = w.took.filter(|t| !w.solo && t.1 - t.0 <= STOMP_MS)?;
        let mine = elims.iter().filter(|e| e.1.team.as_ref() == Some(&w.team) && e.0 >= from && e.0 <= to).count();
        let down = self.downs.iter().filter(|m| m.iter().any(|d| d.0 <= to && d.1 >= from)).count();
        let real = mine > 0 && mine + self.helped(from - SAME_MS, to + SAME_MS) >= STOMP_PARTS;
        let standing = self.downs.len() == TEAM - 1 && down <= 1 && !self.deaths.iter().any(|&d| d >= from && d <= to + SAME_MS);
        (real && standing).then_some(mine)
    }

    /// From when on a moment may be shown: earlier than its start only for a
    /// steal that decided the round, without a fight.
    fn run_up(&self, m: &Moment, footage: &[(i64, i64)]) -> i64 {
        let stolen = m.facts.cash.as_ref().is_some_and(|c| c.kind == ObjectiveKind::CashoutStolen && (c.won || c.through));
        if m.facts.elims > 0 || !stolen {
            return m.start_ms;
        }
        let film = footage.iter().find(|f| f.0 <= m.at_ms && m.at_ms < f.1).map_or(m.start_ms, |f| f.0);
        let died = self.deaths.iter().copied().filter(|&d| d < m.at_ms).max().unwrap_or(i64::MIN);
        (m.at_ms - RUN_UP_MS).max(self.span.0).max(film).max(died).min(m.start_ms)
    }

    fn moment(&self, fight: &[Act], footage: &[(i64, i64)]) -> Option<Moment> {
        let elims: Vec<(i64, &Enemy)> = fight.iter().filter_map(|a| Some((a.t_ms, a.elim()?))).collect();
        let revives: Vec<i64> = fight.iter().filter(|a| a.did == Did::Revive).map(|a| a.t_ms).collect();
        let n = elims.len();
        let cashouts = || fight.iter().filter_map(|a| Some((a.t_ms, a.cash()?)));
        let decider = cashouts().find(|c| c.1.decided.is_some());
        // Without an elim only the cashout itself can be the moment.
        let (first, last) = match (elims.first(), elims.last(), decider) {
            (Some(a), Some(b), _) => (a.0, b.0),
            (_, _, Some(c)) => (c.0, c.0),
            _ => return None,
        };
        // You were in the thick of it: what you did around it, elims aside.
        let help = |c: (i64, &Cash)| self.helped(c.0 - LINK_MS, c.0 + LINK_MS);
        let cash = decider.or_else(|| cashouts().find(|&c| c.0 >= first - SAME_MS && n + help(c) + usize::from(c.1.yours) >= FIGHT_ELIMS));
        let helped = cash.map_or(0, help);
        if n == 0 && helped == 0 && !decider?.1.yours {
            return None;
        }
        let settled = fight.last()?.t_ms;
        // Down right after: your team's end of it is shown, not their next one.
        let fell = self.deaths.iter().copied().find(|&d| d >= settled - 1_000 && d <= settled + TAIL_MS);
        // Your team finishes a team off: part of it when it comes soon, or when you
        // helped (12 s of walking around until then: Bernal 2026-12-05, 32:22).
        let until = fell.map_or(settled + TAIL_MS, |d| d + WATCH_MS);
        let yours = |t: i64| t <= until || self.assists.iter().any(|a| (a - t).abs() <= SAME_MS);
        let wipes: Vec<&Wipe> = self.wipes.iter().filter(|w| w.t_ms >= first - SAME_MS && w.t_ms <= last + LINK_MS && yours(w.t_ms) && elims.iter().any(|e| e.1.team.as_ref() == Some(&w.team))).collect();
        let stomp = wipes.iter().find_map(|w| Some((w.took?, self.stomp(w, &elims)?)));
        let went_down = self.deaths.iter().any(|&d| d >= last - 1_000 && d <= settled + AFTER_MS);
        // The gadgets in it, and those elims that came with one of an elim before.
        let gadgets: Vec<&(i64, Gadget)> = self.gadgets.iter().filter(|g| elims.iter().any(|e| e.0 == g.0)).collect();
        let same_use = (1..gadgets.len()).filter(|&i| gadgets[i].1.again && gadgets[..i].iter().any(|g| g.1.kind == gadgets[i].1.kind)).count();
        // One thrown well needs no second elim, but you to be there.
        let throw = gadgets.iter().any(|g| g.1.thrown) && !went_down && !self.lying(last);
        if n < FIGHT_ELIMS && cash.is_none() && stomp.is_none() && !throw {
            return None;
        }
        let held = cash.is_none() && self.held.iter().any(|h| h.0 <= first && last <= h.1);

        // Won as the last one alive. A teammate down in the very same picture:
        // which came first isn't known (a known order is a millisecond apart).
        let alone_at = |t: i64| self.alone.iter().find(|a| t > a.0 && t <= a.1);
        let clutch: Vec<_> = elims.iter().filter(|e| alone_at(e.0).is_some()).collect();
        let clutch_points = if n < 2 || clutch.is_empty() { 0 } else { 30 };
        let revived = revives.iter().filter(|&&t| t > first || n == 0).count();
        let solo = wipes.iter().any(|w| w.solo && elims.iter().filter(|e| e.1.team.as_ref() == Some(&w.team)).count() >= TEAM);

        let quick: i64 = elims.windows(2).map(|w| (FADE_MS - (w[1].0 - w[0].0)).max(0)).sum();
        let mut score = 10 + clutch_points + if solo { 30 } else { 0 } + stomp.filter(|_| !solo).map_or(0, |s| if n < FIGHT_ELIMS { STOMP_ONE } else { STOMP * s.1 as i64 });
        score += if decider.is_some() {
            if n < FIGHT_ELIMS { DECIDED_ONE } else { DECIDED }
        } else if cash.is_some() {
            if n < FIGHT_ELIMS { CASH_ONE } else { CASH }
        } else if held {
            HELD
        } else {
            0
        };
        let finished = |w: &&Wipe| elims.windows(2).any(|p| p.iter().all(|e| e.1.team.as_ref() == Some(&w.team)) && p[1].0 - p[0].0 <= FINISHED_MS && (p[1].0 - w.t_ms).abs() <= SAME_MS);
        if !solo && stomp.is_none() && clutch_points == 0 && cash.is_none() && wipes.iter().any(finished) {
            score += FINISHED;
        }
        if let (0, Some((_, c))) = (n, decider) {
            score = match c.yours {
                true if c.decided == Some(Decided::Won) && self.tournament => CROWN,
                true => UNFOUGHT,
                false => THEIRS,
            };
        }
        // An elim on the way there never makes that one less.
        if decider.is_some_and(|(_, c)| c.yours && c.decided == Some(Decided::Won)) && self.tournament {
            score = score.max(CROWN);
        }
        score += HELP * helped as i64 + SAME_USE * same_use as i64;
        let fought = n >= FIGHT_ELIMS || (n > 0 && decider.is_some());
        let left = cash.filter(|(_, c)| c.kind == ObjectiveKind::CashoutStolen && (fought || (c.yours && c.decided == Some(Decided::Won) && self.tournament))).and_then(|(t, c)| Some(c.paid_ms? - t));
        score += left.filter(|&p| p > 0).map_or(0, |p| CLOSE * (CLOSE_FADE_MS - p).clamp(0, CLOSE_FADE_MS - CLOSE_MS) / (CLOSE_FADE_MS - CLOSE_MS));
        // Nearly down, and still won it.
        let low = self.health.low(first - LEAD_IN_MS, last).filter(|l| l.percent <= LOW && !went_down);
        let after_low = low.map_or(0, |l| elims.iter().filter(|e| e.0 - BARS_MS >= l.t_ms && self.health.hurt(e.0 - BARS_MS)).count());
        let close_call = [0, CLOSE_CALL, CLOSE_CALL_MORE][after_low.min(2)];
        let share = if went_down && decider.is_none() { 2 } else { 1 };
        // What makes a star: without the gadgets (one grenade that hit is good, not
        // one of the few), and quick elims alone don't do it either.
        let bare = (score * FADE_MS + QUICK_STAR * quick) / share / FADE_MS;
        let score = ((score + close_call + GADGET * (gadgets.len() - same_use) as i64) * FADE_MS + QUICK * quick) / share / FADE_MS;
        let great = score >= GREAT;
        let fought = decider.is_some() || cash.is_some_and(|(_, c)| c.yours && c.kind == ObjectiveKind::CashoutStolen) || elims.windows(2).any(|w| w[1].0 - w[0].0 <= FOUGHT_MS);
        let last_one = clutch_points > 0 && !went_down && (solo || stomp.is_some() || !wipes.is_empty());
        let star = bare >= STAR || bare >= GREAT && (last_one || cash.is_some_and(|c| c.1.decided == Some(Decided::Won)));

        // The clip: from before the trouble began to where it is settled.
        let trouble = self.downs.iter().flatten().map(|d| d.0).filter(|&t| t < first && first - t <= BUILD_UP_MS).min();
        // An assist of yours just before it is where the fight began.
        let before = self.acts.iter().map(|a| a.t_ms).filter(|&t| t < first).max().unwrap_or(i64::MIN);
        let helped_first = self.assists.iter().copied().filter(|&t| n > 0 && t < first && first - t <= BUILD_UP_MS && t > before).min();
        let done = wipes.iter().map(|w| w.t_ms).fold(settled, i64::max);
        // What came of the cashout, where a clip has the room for it.
        let result = decider.and_then(|c| if c.1.decided == Some(Decided::Won) { c.1.paid_ms } else { Some(self.over_ms) });
        let begun = fight.iter().find_map(|a| a.cash().filter(|c| a.t_ms < first && c.kind == ObjectiveKind::CashoutStolen).map(|_| a.t_ms - STEAL_MS)).unwrap_or(first);
        let begun = helped_first.map_or(begun, |t| t.min(begun));
        let begun = if gadgets.first().is_some_and(|g| g.0 == first && g.1.thrown) { begun.min(first - LEAD_THROW_MS) } else { begun };
        let from = trouble.map_or(begun - LEAD_IN_MS, |t| (t - LEAD_DOWN_MS).min(begun - LEAD_IN_MS));
        let result = result.filter(|&t| t > done && t + TAIL_END_MS - (begun - LEAD_IN_MS) <= CLIP_MAX_MS);
        let done = result.unwrap_or(done);
        // A cashout that comes soon is what it led to.
        let mut paid_off = done;
        while let Some(&t) = self.cash_ms.iter().find(|&&t| t > paid_off && t <= paid_off + SOON_MS && t + TAIL_END_MS - from <= CLIP_MAX_MS) {
            paid_off = t;
        }
        // On while you still do something, until you go down or the next fight.
        let next = self.acts.iter().map(|a| a.t_ms).find(|&t| t > settled).map_or(i64::MAX, |t| (t - LEAD_IN_MS).max(done).max(paid_off));
        let down = |to: i64| self.deaths.iter().copied().find(|&d| d >= settled - 1_000 && d <= to);
        let mut on = done;
        while let Some(&t) = self.busy.iter().find(|&&t| t > on && t <= on + TAIL_MS && down(t).is_none()) {
            on = t;
        }
        let end = if n == 0 && result.is_some() { paid_off + AFTER_WIN_MS } else { down(on + TAIL_MS).map_or(on + TAIL_END_MS, |d| d.max(done) + TAIL_END_MS).max(paid_off + TAIL_END_MS) };
        let start_ms = from.max(self.span.0);
        let end_ms = end.min(next).min(self.span.1).min(start_ms.max(paid_off + TAIL_END_MS - CLIP_MAX_MS) + CLIP_MAX_MS);
        let start_ms = start_ms.max(end_ms - CLIP_MAX_MS);
        // Watchable when the fight itself is on film; its edges may be cut.
        let film = footage.iter().find(|f| f.0 <= first - SAME_MS && f.1 >= last);
        let (start_ms, end_ms) = film.map_or((start_ms, end_ms), |f| (start_ms.max(f.0), end_ms.min(f.1)));

        // A 1v2 against one team, in a player's words.
        let one_team = clutch.len() >= 2 && clutch.iter().all(|e| e.1.team.is_some() && e.1.team == clutch[0].1.team) && (1..clutch.len()).all(|i| !clutch[..i].iter().any(|e| e.1 == clutch[i].1));
        let with = |t: i64| self.made.iter().find(|m| m.0 == t).map(|m| m.1);
        let first_with = elims.first().and_then(|e| with(e.0));
        let around = cash.map(|c| (c.0 - LINK_MS, c.0 + LINK_MS)).or(stomp.map(|((a, b), _)| (a - SAME_MS, b + SAME_MS)));
        let facts = Facts {
            elims: n,
            over_ms: last - first,
            alone: if clutch_points > 0 { clutch.len() } else { 0 },
            one_team,
            solo,
            stomp_ms: stomp.filter(|_| !solo).map(|((a, b), _)| b - a),
            wipe: !wipes.is_empty(),
            revives: revived,
            revive_between: revives.iter().any(|&t| t > first && t < last),
            assists: around.map_or(0, |(a, b)| self.assists.iter().filter(|&&t| t >= a && t <= b).count()),
            cash: cash.map(|(t, c)| Cashed {
                kind: c.kind,
                yours: c.yours,
                won: c.decided == Some(Decided::Won),
                through: c.decided == Some(Decided::Through),
                paid_after_ms: c.paid_ms.map(|p| p - t).filter(|&p| p > 0),
                amount: c.amount,
            }),
            held,
            went_down,
            tournament: self.tournament,
            one_throw: None,
            health: low.map(|l| (l.points, l.still)),
            gadget: gadgets.first().and_then(|g| Some((crate::madewith::said(g.1.kind)?.to_string(), gadgets.iter().filter(|x| x.1.kind == g.1.kind).count()))),
            map: None,
            with: first_with.filter(|w| elims.iter().all(|e| with(e.0) == Some(w))).map(String::from),
        };
        Some(Moment { game: String::new(), round: 0, start_ms, end_ms, at_ms: first, title: String::new(), detail: String::new(), facts, sorts: vec![], score, great, star, best: false, made_with: None, fought, rest: false, watch: film.is_some(), saved: false, vote: 0, action: vec![], rough: false })
    }
}

/// Your team's, and surely read.
fn ours(o: &Objective) -> bool {
    o.sure && matches!(o.who, Who::You | Who::Teammate | Who::Team)
}

/// Your team's cashouts, as far as surely read. A steal that was lost again came
/// to nothing. In the last minute only one that decided the round counts: it
/// wasn't worth it when you were knocked out anyway, or would have gone through
/// without it.
fn cashouts(m: &Match, over_ms: i64) -> Vec<Act> {
    let mut out = Vec::new();
    if !CASHOUTS {
        return out;
    }
    let survived = matches!(m.end_kind, Some(EndKind::Advance | EndKind::Victory));
    for o in m.objectives.iter().filter(|o| ours(o) && o.then != Some(Then::Lost)) {
        let late = over_ms - o.t_ms <= LAST_MINUTE_MS;
        let payout = m.objectives.iter().find(|p| p.kind == ObjectiveKind::CashoutComplete && Some(p.t_ms) == o.paid_ms);
        let decided = o.decided.or(payout.and_then(|p| p.decided)).filter(|d| survived && matches!(d, Decided::Won | Decided::Through));
        let paid = o.then == Some(Then::Paid) && o.paid_ms.is_some();
        let decided = match o.kind {
            ObjectiveKind::CashoutStolen if late && paid => decided,
            // By the clock on screen: its overtime comes on top.
            ObjectiveKind::CashoutStarted if paid && !o.overtime && o.left_ms.is_some_and(|l| l <= LATE_START_MS) => decided,
            ObjectiveKind::CashoutStolen | ObjectiveKind::CashoutComplete | ObjectiveKind::CashoutDefended if !late => None,
            _ => continue,
        };
        if late && decided.is_none() || o.kind == ObjectiveKind::CashoutStarted && decided.is_none() {
            continue;
        }
        out.push(Act { t_ms: o.t_ms, did: Did::Cash(Cash { kind: o.kind, yours: o.who == Who::You, decided, paid_ms: o.paid_ms, amount: payout.and_then(|p| p.cash) }) });
    }
    out
}

/// When a teammate was surely down: from the feed's line to their revive, or
/// to your team's wipe, when that came before they could have been back
/// otherwise; else as long as nobody is ever back sooner.
fn downs(kills: &[&KillRec], mate: &str) -> Vec<(i64, i64)> {
    let is = |n: &Option<String>| n.as_deref() == Some(mate);
    let own_wipe = |k: &KillRec| k.team_wipe && k.victim_rgb.and_then(slot_for) == Some(OWN_SLOT);
    let mut out = Vec::new();
    for (i, k) in kills.iter().enumerate() {
        // Killed by an enemy whose team was read (a revive's line can be
        // misread as a kill by nobody), or by themselves.
        if !real_kill(k) || !is(&k.victim) || !(k.self_kill || k.killer_team.is_some() && !is_own(&k.killer_team)) {
            continue;
        }
        let t = k.t_ms;
        let next = kills[i + 1..].iter().find(|n| own_wipe(n) || !n.team_wipe && (is(&n.victim) || is(&n.killer) && n.t_ms - t > SAME_MS));
        out.push((t, match next {
            Some(n) if (own_wipe(n) || n.revive && is(&n.victim)) && n.t_ms - t <= DOWN_MAX_MS => n.t_ms,
            Some(n) => n.t_ms.min(t + DOWN_MS),
            None => t + DOWN_MS,
        }));
    }
    out
}

/// The enemy teams your team wiped. Only what the kill feed announced ("The
/// Boundless > The Socialites"): a wipe worked out from who is dead misses
/// enemy revives, which the feed never shows.
fn wipes(kills: &[&KillRec], acts: &[Act]) -> Vec<Wipe> {
    let slot = |rgb: Option<[u8; 3]>| rgb.and_then(slot_for);
    let mut out: Vec<Wipe> = Vec::new();
    for k in kills.iter().filter(|k| k.team_wipe && slot(k.killer_rgb) == Some(OWN_SLOT)) {
        let (t_ms, Some(team)) = (k.t_ms, slot(k.victim_rgb).filter(|t| *t != OWN_SLOT)) else { continue };
        // The same row read again.
        if out.iter().any(|w| w.team == team && t_ms - w.t_ms <= WIPE_MS) {
            continue;
        }
        let during = |t: i64| t >= t_ms - WIPE_MS && t <= t_ms + SAME_MS;
        // Each player's last death in it: (when, who, by you).
        let mut dead: Vec<(i64, Option<&str>, bool)> = acts.iter().filter_map(|a| Some((a.t_ms, a.elim()?))).filter(|(t, e)| e.team.as_deref() == Some(team) && during(*t)).map(|(t, e)| (t, e.name.as_deref(), true)).collect();
        // A teammate's line for a player you just took out, while your line is
        // still up, is that line read wrong.
        let mine = dead.clone();
        dead.extend(
            kills.iter().filter(|k| real_kill(k) && !k.player_involved && k.victim_team.as_deref() == Some(team) && during(k.t_ms)).map(|k| (k.t_ms, k.victim.as_deref(), false)).filter(|d| !mine.iter().any(|m| m.1 == d.1 && (d.0 - m.0).abs() <= KILL_ROW_MS)),
        );
        dead.sort_by_key(|d| d.0);
        let last: Vec<_> = (0..dead.len()).filter(|&i| dead[i].1.is_none() || !dead[i + 1..].iter().any(|d| d.1 == dead[i].1)).map(|i| dead[i]).collect();
        let took = if last.len() >= TEAM { Some((last[0].0, last[last.len() - 1].0)) } else { None };
        out.push(Wipe { t_ms, team: team.into(), solo: took.is_some() && last.iter().all(|d| d.2), took });
    }
    out
}

/// Recordings that run on from one another, as one span.
fn joined(spans: &[(i64, i64)]) -> Vec<(i64, i64)> {
    let mut v = spans.to_vec();
    v.sort();
    let mut out: Vec<(i64, i64)> = Vec::new();
    for (a, b) in v {
        match out.last_mut() {
            Some(l) if a - l.1 <= JOIN_MS => l.1 = l.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::lobby::{Lobby, LobbyPlayer, default_colour};
    use crate::session::Stats;

    const FILM: [(i64, i64); 1] = [(0, 1_000_000)];

    /// A round of 900 s, you with Ann and Bob against P1 to P3 and O1.
    pub(crate) fn game() -> Session {
        let mut s = Session::new(0, "Me");
        s.id = "g".into();
        s.ended_ms = Some(900_000);
        let m = serde_json::from_value(serde_json::json!({
            "index": 1, "label": "Round 1", "started_ms": 0, "ended_ms": 900_000, "end_kind": null,
            "events": [], "scoreboards": [], "stats": Stats::default(),
        }));
        s.matches.push(m.unwrap());
        let player = |name: &str, team: &str| LobbyPlayer {
            name: name.into(), team: Some(team.into()), aliases: vec![], first_seen_ms: 0, last_seen_ms: 0, joined_ms: None, left_ms: None,
            stats: None, from_feed: vec![], confirmed: true, is_player: name == "Me", build: None, tags: vec![],
        };
        s.matches[0].lobby = Lobby {
            players: [("Me", "blue"), ("Ann", "blue"), ("Bob", "blue"), ("P1", "pink"), ("P2", "pink"), ("P3", "pink"), ("O1", "orange")].map(|(n, t)| player(n, t)).into(),
            teams: vec![],
            events: vec![],
            team_count: 3,
        };
        s
    }

    pub(crate) fn event(s: &mut Session, t: i64, kind: EventKind, who: &str) -> usize {
        let id = s.next_event_id;
        s.next_event_id += 1;
        let team = if who.starts_with('O') { "orange" } else if who.starts_with('P') { "pink" } else { OWN_SLOT };
        s.matches[0].events.push(Event {
            id, t_ms: t, kind, detail: Some(who.into()), raw_detail: None, team: Some(team.into()), source: Source::Merged, confidence: 1.0,
            status: EventStatus::Confirmed, range_start_ms: None, user_locked: false, user_who: None,
        });
        s.matches[0].events.len() - 1
    }
    pub(crate) fn row(s: &mut Session, t: i64, killer: &str, victim: &str) {
        let team = |n: &str| if n.starts_with('O') { "orange" } else if n.starts_with('P') { "pink" } else { OWN_SLOT };
        let k = serde_json::json!({ "t_ms": t, "killer_raw": killer, "victim_raw": victim, "killer": killer, "victim": victim,
            "killer_team": team(killer), "victim_team": team(victim), "player_involved": killer == "Me" || victim == "Me" });
        s.matches[0].kills.push(serde_json::from_value(k).unwrap());
    }
    /// Your elim: the pop-up's event and the feed's line.
    fn elim(s: &mut Session, t: i64, who: &str) -> usize {
        row(s, t, "Me", who);
        event(s, t, EventKind::Elim, who)
    }
    pub(crate) fn revive(s: &mut Session, t: i64, by: &str, who: &str) {
        row(s, t, by, who);
        s.matches[0].kills.last_mut().unwrap().revive = true;
        if by == "Me" {
            event(s, t, EventKind::Revive, who);
        }
    }
    pub(crate) fn wipe(s: &mut Session, t: i64, team: &str, by: &str) {
        row(s, t, "The Boundless", "The Socialites");
        let k = s.matches[0].kills.last_mut().unwrap();
        (k.team_wipe, k.killer_rgb, k.victim_rgb) = (true, Some(default_colour(by)), Some(default_colour(team)));
    }
    /// All of them: what happened, points.
    fn listed(s: &Session) -> Vec<(String, i64)> {
        find(s, &FILM).into_iter().map(|m| (m.facts.line(), m.score)).collect()
    }
    /// The best one, if it is great: what happened, points.
    fn best(s: &Session) -> (String, i64) {
        find(s, &FILM).into_iter().next().filter(|m| m.great).map(|m| (m.facts.line(), m.score)).unwrap_or_default()
    }
    /// What it was, without its facts.
    fn what(s: &Session) -> String {
        best(s).0.split(',').next().unwrap().into()
    }

    /// Fights far apart, each a moment.
    pub(crate) fn fights(n: i64) -> Session {
        let mut s = game();
        for t in (0..n).map(|i| 90_000 + i * 160_000) {
            ["P1", "P2", "P3"].iter().zip(0..).for_each(|(p, i)| drop(elim(&mut s, t + i * 3_000, p)));
            wipe(&mut s, t + 6_000, "pink", OWN_SLOT);
        }
        s
    }

    /// Bernal 2026-12-03, 27:19: the owner's favourite.
    pub(crate) fn bernal() -> Session {
        let mut s = game();
        row(&mut s, 91_000, "Ann", "P2");
        row(&mut s, 93_000, "P1", "Bob");
        elim(&mut s, 99_000, "P1");
        row(&mut s, 103_800, "P2", "Ann");
        elim(&mut s, 104_000, "P2");
        elim(&mut s, 106_000, "P3");
        wipe(&mut s, 106_000, "pink", OWN_SLOT);
        revive(&mut s, 111_000, "Me", "Bob");
        revive(&mut s, 118_000, "Me", "Ann");
        s
    }

    #[test]
    fn last_one_alive_against_a_whole_team() {
        let s = bernal();
        assert_eq!(best(&s), ("Solo team wipe as the last one alive, 3 elims in 7 seconds, 2 revives".into(), 94));
        // From before the first teammate went down to the last revive.
        let v = find(&s, &FILM);
        assert_eq!((v.len(), v[0].start_ms, v[0].end_ms, v[0].at_ms), (1, 91_000, 120_000, 99_000));
    }

    #[test]
    fn a_single_elim_is_no_moment_and_two_only_in_their_game() {
        // Bernal 2026-12-03, 1:20: the last of a team the others took down.
        let mut s = game();
        row(&mut s, 100_000, "Ann", "P1");
        row(&mut s, 105_000, "Bob", "P2");
        elim(&mut s, 110_000, "P3");
        wipe(&mut s, 110_000, "pink", OWN_SLOT);
        assert_eq!(listed(&s), []);
        // Two in a team fight, wipe and all, or two slow ones: not great.
        let mut s = game();
        for (t, who) in [(100_000, "P1"), (105_000, "P2"), (200_000, "P1"), (214_000, "O1")] {
            elim(&mut s, t, who);
        }
        wipe(&mut s, 105_000, "pink", OWN_SLOT);
        assert_eq!(best(&s), Default::default());
        assert_eq!(listed(&s), [("2 elims in 5 seconds, team wipe".into(), 26), ("2 elims in 14 seconds".into(), 14)]);
    }

    #[test]
    fn surely_the_last_one_alive_or_not_called_one() {
        // Skyway Stadium 2026-12-03, 15:41.
        let mut s = game();
        row(&mut s, 95_000, "P1", "Ann");
        row(&mut s, 97_000, "P2", "Bob");
        elim(&mut s, 100_000, "P1");
        elim(&mut s, 104_000, "P2");
        assert_eq!(best(&s), ("1v2, 2 elims in 4 seconds".into(), 52));
        let not_alone = |s: &Session| assert_eq!(best(s), Default::default());
        // Bob fell in the same picture as the last elim, the trade of it:
        // Fangwai City 2026-12-03, 10:24.
        let mut same = s.clone();
        same.matches[0].kills[1].t_ms = 104_000;
        not_alone(&same);
        // Ann was back up.
        let mut up = s.clone();
        revive(&mut up, 98_000, "Bob", "Ann");
        not_alone(&up);
        // She could have respawned by then ...
        let mut later = s.clone();
        later.matches[0].kills[0].t_ms = 82_000;
        not_alone(&later);
        // ... but was still down when you revived her: she hadn't.
        revive(&mut later, 109_000, "Me", "Ann");
        assert_eq!(what(&later), "1v2");
        // Nobody read on the left of her line: it could be her revive.
        let mut unread = s.clone();
        unread.matches[0].kills[0].killer_team = None;
        not_alone(&unread);
        // One elim as the last one, and nobody got back up.
        let mut one = game();
        row(&mut one, 95_000, "P1", "Ann");
        row(&mut one, 97_000, "P2", "Bob");
        elim(&mut one, 100_000, "P1");
        not_alone(&one);
        // It did when a second one came.
        revive(&mut one, 102_000, "Me", "Ann");
        elim(&mut one, 108_000, "P2");
        assert_eq!(what(&one), "Last one alive");
    }

    #[test]
    fn you_have_to_come_out_of_it() {
        let mut s = game();
        row(&mut s, 95_000, "P1", "Ann");
        row(&mut s, 97_000, "P2", "Bob");
        elim(&mut s, 100_000, "P1");
        elim(&mut s, 104_000, "P2");
        // Traded: down 3 s later.
        let mut t = s.clone();
        event(&mut t, 107_000, EventKind::Death, "P3");
        // Its own game still lists it, not called a clutch.
        assert_eq!((best(&t), listed(&t)), (Default::default(), vec![("2 elims in 4 seconds, then down".into(), 26)]));
        // The round was lost: a great fight all the same (Skyway Stadium
        // 2026-12-04, 3:34).
        let mut lost = s.clone();
        (lost.matches[0].ended_ms, lost.matches[0].end_kind) = (Some(114_000), Some(EndKind::Out));
        assert_eq!(what(&lost), "1v2");
        // Going down between two elims makes two fights of them.
        event(&mut s, 101_000, EventKind::Death, "P3");
        assert_eq!(best(&s), Default::default());
    }

    #[test]
    fn a_whole_team_by_yourself() {
        let team = |t: [i64; 3]| {
            let mut s = game();
            elim(&mut s, t[0], "P1");
            elim(&mut s, t[1], "P2");
            elim(&mut s, t[2], "P3");
            s
        };
        // Skyway Stadium 2026-12-03, 3:40.
        let mut s = team([100_000, 102_000, 107_000]);
        // The feed never said so: three in a row, only okay (Kyoto
        // 2026-12-03, 19:24).
        assert_eq!(best(&s), Default::default());
        wipe(&mut s, 107_000, "pink", OWN_SLOT);
        wipe(&mut s, 108_000, "pink", OWN_SLOT); // read again
        assert_eq!(best(&s), ("Solo team wipe, 3 elims in 7 seconds".into(), 64));
        // Your own line read once more as a teammate's (Bernal 28:28).
        row(&mut s, 104_000, "Ann", "P2");
        // As it left the screen (Seoul 2026-12-03, 3:21).
        row(&mut s, 107_000, "Bob", "P1");
        assert_eq!(what(&s), "Solo team wipe");
        // One was a teammate's.
        let mut shared = game();
        elim(&mut shared, 100_000, "P1");
        row(&mut shared, 102_000, "Ann", "P2");
        elim(&mut shared, 107_000, "P3");
        wipe(&mut shared, 107_000, "pink", OWN_SLOT);
        assert_eq!(best(&shared), ("Whole team down in 7 seconds, 2 elims in 7 seconds".into(), 49));
        // Slowly, 16 s apart: still one fight (Las Vegas 2026-12-04, 6:59).
        let mut slow = team([100_000, 104_000, 120_000]);
        wipe(&mut slow, 120_000, "pink", OWN_SLOT);
        assert_eq!(best(&slow), ("Solo team wipe, 3 elims in 20 seconds".into(), 55));
    }

    #[test]
    fn okay_is_not_enough() {
        // Elim, revive, elim: Fangwai City 2026-12-03, 3:09.
        let mut s = game();
        row(&mut s, 98_000, "P1", "Ann");
        elim(&mut s, 100_000, "P1");
        revive(&mut s, 102_000, "Me", "Ann");
        elim(&mut s, 104_000, "P2");
        wipe(&mut s, 104_000, "pink", OWN_SLOT);
        assert_eq!(best(&s), Default::default());
        // Three are okay; four at once are great: elims before anything else (the
        // owner, 25 December).
        elim(&mut s, 106_000, "O1");
        assert_eq!(best(&s), Default::default());
        elim(&mut s, 107_000, "P3");
        assert_eq!(best(&s), ("4 elims in 7 seconds, team wipe, 1 revive".into(), 54));
        elim(&mut s, 109_000, "O1");
        assert_eq!(best(&s), ("5 elims in 9 seconds, team wipe, 1 revive".into(), 68));
        // Without the teammate's name it was you who got revived.
        s.matches[0].events.iter_mut().find(|e| e.kind == EventKind::Revive).unwrap().detail = None;
        assert_eq!(best(&s).0, "5 elims in 9 seconds, team wipe");
        // An elim on the buzzer: Las Vegas 2026-12-06, 10:33.
        let mut s = game();
        s.matches[0].end_kind = Some(EndKind::Advance);
        elim(&mut s, 890_000, "P1");
        assert_eq!(listed(&s), []);
    }

    /// A cashout your team got: it paid `later` ms on.
    pub(crate) fn cash(s: &mut Session, t: i64, kind: &str, who: &str, later: i64, decided: Option<&str>) {
        let own = serde_json::json!({ "t_ms": t, "kind": kind, "who": who, "team": "blue", "sure": true, "then": "paid", "paid_ms": t + later, "decided": decided });
        let done = serde_json::json!({ "t_ms": t + later, "kind": "cashout_complete", "who": "team", "team": "blue", "cash": 18_000, "sure": true, "decided": decided });
        s.matches[0].objectives.extend([own, done].map(|o| serde_json::from_value::<crate::objectives::Objective>(o).unwrap()));
    }

    #[test]
    fn a_steal_that_put_you_through_and_a_fight() {
        // Las Vegas 2026-12-05, 11:07: two elims, the steal, down.
        let mut s = game();
        s.matches[0].end_kind = Some(EndKind::Advance);
        elim(&mut s, 878_000, "O1");
        elim(&mut s, 879_000, "O2");
        cash(&mut s, 882_000, "cashout_stolen", "teammate", 6_000, Some("through"));
        event(&mut s, 883_000, EventKind::Death, "P1");
        let v = find(&s, &FILM);
        assert_eq!((v[0].facts.line().as_str(), v[0].score), ("Team steal to get through, 2 elims in 1 second, then down, $18,000 paid", 79));
        // QUALIFIED is in the clip.
        assert_eq!((v[0].start_ms, v[0].at_ms, v[0].end_ms), (873_000, 878_000, 895_000));
        s.matches[0].objectives[0].who = Who::You;
        assert_eq!(what(&s), "Your steal to get through");
        // A better place, unknown, not surely read, or lost again: only two
        // elims (Las Vegas 2026-12-04, 22:22).
        for change in [|s: &mut Session| s.matches[0].objectives.iter_mut().for_each(|o| o.decided = Some(Decided::Place)), |s: &mut Session| s.matches[0].objectives.iter_mut().for_each(|o| o.decided = None), |s: &mut Session| s.matches[0].objectives[0].sure = false, |s: &mut Session| s.matches[0].objectives[0].then = Some(Then::Lost)] {
            let mut t = s.clone();
            change(&mut t);
            assert_eq!(best(&t), Default::default());
        }
        // Knocked out anyway, or the end wasn't read.
        for end in [Some(EndKind::Out), None] {
            let mut t = s.clone();
            t.matches[0].end_kind = end;
            assert_eq!(best(&t), Default::default());
        }
        // Bernal 2026-12-05, 10:09: the elim right after it.
        let mut s = game();
        s.matches[0].end_kind = Some(EndKind::Advance);
        cash(&mut s, 868_000, "cashout_stolen", "teammate", 14_000, Some("through"));
        // Without a fight: Las Vegas 2026-12-06, 9:23.
        assert_eq!(listed(&s), []);
        let mut far = s.clone();
        elim(&mut s, 869_000, "P1");
        let v = find(&s, &FILM);
        assert_eq!((v[0].score, v[0].start_ms, v[0].end_ms), (47, 855_000, 895_000));
        // Seoul 2026-12-04, 11:24: the elim long after it.
        elim(&mut far, 885_000, "P1");
        assert_eq!(best(&far), Default::default());
        // Monaco 2026-12-04, 9:29: your elim was the first of the team that
        // held it, your teammates got the others, then one stole it.
        let mut s = game();
        s.matches[0].end_kind = Some(EndKind::Advance);
        elim(&mut s, 851_000, "P1");
        cash(&mut s, 868_000, "cashout_stolen", "teammate", 4_000, Some("through"));
        assert_eq!(best(&s), Default::default());
        row(&mut s, 855_000, "Ann", "P2");
        row(&mut s, 864_000, "Ann", "P3");
        wipe(&mut s, 865_000, "pink", OWN_SLOT);
        assert_eq!(best(&s), ("Team steal to get through, 1 elim, team wipe, $18,000 paid 4 seconds later".into(), 50));
        // The end is 42 s on: in the clip. Were it 55 s, the elim comes first.
        assert_eq!((find(&s, &FILM)[0].start_ms, find(&s, &FILM)[0].end_ms), (846_000, 895_000));
        s.matches[0].ended_ms = Some(913_000);
        s.ended_ms = Some(913_000);
        assert_eq!((find(&s, &FILM)[0].start_ms, find(&s, &FILM)[0].end_ms), (846_000, 874_000));
        // A clutch is still what it was; both revives are near the steal.
        let mut s = bernal();
        (s.matches[0].ended_ms, s.matches[0].end_kind) = (Some(125_000), Some(EndKind::Victory));
        cash(&mut s, 112_000, "cashout_stolen", "you", 4_000, Some("won"));
        assert_eq!(best(&s), ("Solo team wipe as the last one alive to win the match, 3 elims in 7 seconds, 2 revives, your steal for $18,000".into(), 159));
        // Long before the end: a steal like any other.
        s.matches[0].ended_ms = Some(900_000);
        assert_eq!(best(&s).1, 149);
    }

    #[test]
    fn your_own_steal_that_won_the_tournament() {
        // Galaxy Estates 2026-12-22, 35:16: the last second, no elim near it.
        let mut s = game();
        s.tournament = true;
        s.matches[0].end_kind = Some(EndKind::Victory);
        cash(&mut s, 890_000, "cashout_stolen", "you", 1_000, Some("won"));
        assert_eq!(best(&s), ("Your steal to win the tournament, $18,000 paid 1 second later".into(), 75));
        assert_eq!(find(&s, &FILM)[0].at_ms, 890_000);
        // The run there is most of it, and TOURNAMENT WINNERS the end.
        let cut = |s: &Session| find(s, &FILM).iter().find(|m| m.at_ms == 890_000).map(|m| (m.start_ms, m.end_ms)).unwrap();
        assert_eq!(cut(&s), (865_000, 896_000));
        // Down on the way there: from then on. A fight just before it is its own.
        let mut down = s.clone();
        event(&mut down, 872_000, EventKind::Death, "P1");
        assert_eq!(cut(&down), (872_000, 896_000));
        let mut busy = s.clone();
        elim(&mut busy, 850_000, "P1");
        elim(&mut busy, 851_000, "P2");
        let all = find(&busy, &FILM);
        assert_eq!(all.len(), 2);
        assert_eq!(cut(&busy).0, all.iter().map(|m| m.end_ms).min().unwrap().max(865_000));
        // An elim or two on the way there never make it less, however late it paid.
        for later in [1_000, 20_000, 29_000] {
            let mut alone = game();
            alone.tournament = true;
            alone.matches[0].end_kind = Some(EndKind::Victory);
            cash(&mut alone, 870_000, "cashout_stolen", "you", later, Some("won"));
            let of = |s: &Session| find(s, &FILM).iter().map(|m| (m.score, m.great, m.star)).max().unwrap();
            let mut one = alone.clone();
            elim(&mut one, 866_000, "P1");
            assert!(of(&one) >= of(&alone), "{later}: {:?} is less than {:?}", of(&one), of(&alone));
            elim(&mut one, 849_000, "P2");
            assert!(of(&one) >= of(&alone), "{later}: {:?} is less than {:?}", of(&one), of(&alone));
        }
        // Quick Cash (Las Vegas 2026-12-04, 13:23): in its own game only.
        let mut quick = s.clone();
        quick.tournament = false;
        assert_eq!((best(&quick), listed(&quick)[0].1), (Default::default(), 20));
        // It put you through, a round to go: the same.
        let mut on = s.clone();
        on.matches[0].end_kind = Some(EndKind::Advance);
        on.matches[0].objectives.iter_mut().for_each(|o| o.decided = Some(Decided::Through));
        assert_eq!((best(&on), listed(&on)[0].1), (Default::default(), 20));
        // Not surely read, or it decided nothing.
        s.matches[0].objectives[0].sure = false;
        assert_eq!(listed(&s), []);
        s.matches[0].objectives.iter_mut().for_each(|o| (o.sure, o.decided) = (true, None));
        assert_eq!(listed(&s), []);
    }

    #[test]
    fn a_teammates_steal_counts_when_you_helped() {
        // Las Vegas 2026-12-06, 9:23: you were nowhere near it.
        let mut s = game();
        (s.tournament, s.matches[0].end_kind) = (true, Some(EndKind::Victory));
        cash(&mut s, 880_000, "cashout_stolen", "teammate", 10_000, Some("won"));
        assert_eq!((listed(&s), find(&s, &FILM).len()), (vec![], 0));
        // Long before it is no help.
        event(&mut s, 860_000, EventKind::Assist, "P1");
        assert_eq!(listed(&s), []);
        // An assist or a revive around it is, and more of it is better.
        event(&mut s, 875_000, EventKind::Assist, "P1");
        assert_eq!((best(&s), listed(&s)[0].1), (Default::default(), 15));
        revive(&mut s, 878_000, "Me", "Ann");
        assert_eq!(listed(&s), [("Team steal to win the tournament, 1 revive, 1 assist, $18,000 paid".into(), 20)]);
        // With an elim too: Fangwai City 2026-12-03, 9:12.
        elim(&mut s, 879_000, "P1");
        assert_eq!(best(&s).1, 60);
        // At any other time: one elim and the steal are listed if you did more.
        let mut s = game();
        elim(&mut s, 265_000, "P1");
        cash(&mut s, 276_000, "cashout_stolen", "teammate", 1_000, None);
        assert_eq!(listed(&s), []);
        event(&mut s, 270_000, EventKind::Assist, "P2");
        assert_eq!(listed(&s), [("1 elim, 1 assist, team steal for $18,000".into(), 25)]);
    }

    #[test]
    fn your_team_stomps_another() {
        // Bernal 2026-12-22, 33:37: three in 6 s, two of them yours, all of
        // you still up.
        let stomp = |at: [(i64, &str); 3]| {
            let mut s = game();
            for (i, (t, who)) in at.into_iter().enumerate() {
                let victim = ["P1", "P2", "P3"][i];
                if who == "Me" { elim(&mut s, t, victim); } else { row(&mut s, t, who, victim); }
            }
            wipe(&mut s, at[2].0, "pink", OWN_SLOT);
            s
        };
        let s = stomp([(100_000, "Me"), (105_000, "Ann"), (106_000, "Me")]);
        assert_eq!(best(&s), ("Whole team down in 6 seconds, 2 elims in 6 seconds".into(), 50));
        // It took longer: a double elim.
        assert_eq!(best(&stomp([(100_000, "Me"), (105_000, "Ann"), (109_000, "Me")])), Default::default());
        // One of you down is still most of you; two are not.
        let mut one = s.clone();
        row(&mut one, 103_000, "P2", "Ann");
        assert_eq!(what(&one), "Whole team down in 6 seconds");
        row(&mut one, 104_000, "P2", "Bob");
        assert_ne!(what(&one), "Whole team down in 6 seconds");
        // Nor when you went down yourself.
        let mut you = s.clone();
        event(&mut you, 104_000, EventKind::Death, "P3");
        assert_eq!(best(&you), Default::default());
        // You are the star of it: one elim alone isn't enough, with an assist
        // its own game lists it (Seoul 2026-12-22, 1:28), without an elim it
        // is your teammates'.
        let mut s = stomp([(100_000, "Ann"), (101_000, "Me"), (106_000, "Bob")]);
        assert_eq!(listed(&s), []);
        event(&mut s, 106_000, EventKind::Assist, "P3");
        assert_eq!((best(&s), listed(&s)), (Default::default(), vec![("Whole team down in 6 seconds, 1 elim, 1 assist".into(), 15)]));
        let mut s = stomp([(100_000, "Ann"), (101_000, "Ann"), (106_000, "Bob")]);
        event(&mut s, 106_000, EventKind::Assist, "P3");
        event(&mut s, 101_000, EventKind::Assist, "P2");
        assert_eq!(listed(&s), []);
    }

    #[test]
    fn a_fight_that_held_your_cashout() {
        // Kyoto 2026-12-05, 10:38: two elims while it ran, and it paid.
        let mut s = game();
        cash(&mut s, 80_000, "cashout_started", "teammate", 60_000, None);
        elim(&mut s, 100_000, "P1");
        elim(&mut s, 104_000, "O1");
        assert_eq!(listed(&s), [("2 elims in 4 seconds, your cashout held".into(), 32)]);
        // Lost, or paid before: no plus, and no minus.
        let mut lost = s.clone();
        lost.matches[0].objectives[0].then = Some(Then::Lost);
        assert_eq!(listed(&lost), [("2 elims in 4 seconds".into(), 22)]);
        s.matches[0].objectives[0].paid_ms = Some(103_000);
        assert_eq!(listed(&s)[0].1, 22);
    }

    #[test]
    fn the_clip_shows_what_came_of_it() {
        let clip = |s: &Session| find(s, &FILM).first().map(|m| (m.start_ms, m.end_ms)).unwrap();
        // Bernal 2026-12-22, 33:37: a teammate steals 10 s after the fight.
        let mut s = game();
        elim(&mut s, 100_000, "P1");
        elim(&mut s, 106_000, "O1");
        let mut far = s.clone();
        cash(&mut s, 116_000, "cashout_stolen", "teammate", 60_000, None);
        // It was lost again: no part of the fight, but still what came of it.
        s.matches[0].objectives[0].then = Some(Then::Lost);
        assert_eq!(clip(&s), (95_000, 118_000));
        cash(&mut far, 122_000, "cashout_stolen", "teammate", 60_000, None);
        far.matches[0].objectives[0].then = Some(Then::Lost);
        assert_eq!(clip(&far), (95_000, 108_000));
        // Your teammates finish that team: soon after it's part of it, 12 s on
        // it isn't (Bernal 2026-12-05, 32:22).
        for (t, end) in [(113_000, 115_000), (118_000, 108_000)] {
            let mut s = game();
            elim(&mut s, 100_000, "P1");
            elim(&mut s, 106_000, "P2");
            wipe(&mut s, t, "pink", OWN_SLOT);
            assert_eq!((clip(&s).1, find(&s, &FILM)[0].facts.wipe), (end, end == 115_000));
            // You had a part in it: shown, however long it took.
            event(&mut s, t, EventKind::Assist, "P3");
            assert_eq!((clip(&s).1, find(&s, &FILM)[0].facts.wipe), (t + 2_000, true));
        }
        // The same, 34:49: the win, 48 s after the first elim.
        let mut s = game();
        (s.matches[0].ended_ms, s.matches[0].end_kind) = (Some(149_000), Some(EndKind::Victory));
        s.ended_ms = Some(160_000);
        elim(&mut s, 100_000, "P1");
        cash(&mut s, 116_000, "cashout_stolen", "teammate", 32_000, Some("won"));
        elim(&mut s, 117_000, "P2");
        wipe(&mut s, 117_000, "pink", OWN_SLOT);
        assert_eq!(clip(&s), (95_000, 150_000));
        // Galaxy Estates 2026-12-22, 18:01: down, and only watching the others
        // for 24 s more.
        let mut s = game();
        elim(&mut s, 100_000, "P1");
        elim(&mut s, 104_000, "P2");
        event(&mut s, 106_000, EventKind::Death, "P3");
        row(&mut s, 118_500, "Ann", "P3");
        wipe(&mut s, 118_500, "pink", OWN_SLOT);
        assert_eq!(clip(&s).1, 108_000);
    }

    #[test]
    fn each_one_is_named() {
        let mut s = bernal();
        for (t, who) in [(300_000, "P1"), (303_000, "O1"), (400_000, "P1"), (403_000, "O1")] {
            elim(&mut s, t, who);
        }
        let v = find(&s, &FILM);
        assert_eq!(v.len(), 3);
        assert!(v.iter().all(|m| !m.title.is_empty() && m.detail.starts_with(&m.facts.line())), "{v:?}");
        assert!(v[0].title != v[1].title && v[1].title != v[2].title);
        // Both of the last fight's with one throw, as the feed's icons say.
        for k in s.matches[0].kills.iter_mut().filter(|k| k.t_ms >= 400_000) {
            (k.made, k.same_throw) = (Some("pyro_grenade".into()), k.t_ms > 400_000);
        }
        let v = find(&s, &FILM);
        let m = v.iter().find(|m| m.at_ms == 400_000).unwrap();
        assert_eq!((m.made_with.as_deref(), m.facts.line().as_str()), (Some("Pyro Grenade"), "2 elims in 3 seconds, one Pyro Grenade"));
    }

    /// Your elims at these times, made with this.
    fn made_with(at: &[(i64, &str, Option<&str>)]) -> Session {
        let mut s = game();
        for &(t, who, made) in at {
            elim(&mut s, t, who);
            s.matches[0].kills.last_mut().unwrap().made = made.map(String::from);
        }
        s
    }

    #[test]
    fn a_grenade_thrown_well_is_a_play() {
        let pyro = Some("pyro_grenade");
        // Skyway Stadium 2026-12-24, 7:57: in their face at the cashout.
        let mut s = made_with(&[(100_000, "P1", pyro)]);
        let v = find(&s, &FILM);
        assert_eq!((v[0].facts.line().as_str(), v[0].score, v[0].great, v[0].best), ("1 elim, with the Pyro Grenade", 25, false, true));
        // The throw is in the clip.
        assert_eq!((v[0].start_ms, v[0].end_ms), (92_000, 102_000));
        // Your weapon, an icon not read, or a mine that went off somewhere: none.
        for made in [Some("akm"), None, Some("skull"), Some("pyro_mine")] {
            assert_eq!(listed(&made_with(&[(100_000, "P1", made)])), []);
        }
        // More than two quick elims of the usual kind.
        assert!(listed(&made_with(&[(100_000, "P1", Some("akm")), (101_000, "P2", Some("akm"))]))[0].1 < 25);
        // It got them after you went down (Galaxy Estates 2026-12-22, 6:47) ...
        event(&mut s, 94_000, EventKind::Death, "P1");
        assert_eq!(listed(&s), []);
        // ... but not when you were up again, and thrown at each other is a trade.
        revive(&mut s, 97_000, "Ann", "Me");
        assert_eq!(listed(&s).len(), 1);
        event(&mut s, 101_000, EventKind::Death, "P1");
        assert_eq!(listed(&s), []);
    }

    #[test]
    fn several_with_one_gadget_are_the_best_there_is() {
        let (pyro, akm) = (Some("pyro_grenade"), Some("akm"));
        let two = find(&made_with(&[(100_000, "P1", pyro), (102_000, "P2", pyro)]), &FILM);
        assert_eq!((two[0].score, two[0].great, two[0].star), (63, true, false));
        // "3 elims with 1 pyro grenade": a star, without any cashout.
        let three = find(&made_with(&[(100_000, "P1", pyro), (101_000, "P2", pyro), (102_000, "O1", pyro)]), &FILM);
        assert_eq!((three[0].score, three[0].star), (103, true));
        // The owner's own example (Monaco 2026-11-23): two of them, and the two it
        // left standing finished off with the AKM. One play.
        let four = find(&made_with(&[(100_000, "P1", pyro), (101_500, "P2", pyro), (103_000, "O1", akm), (104_500, "P3", akm)]), &FILM);
        assert_eq!((four.len(), four[0].score, four[0].star, four[0].facts.line().as_str()), (1, 91, true, "4 elims in 5 seconds, two with the Pyro Grenade"));
        // One of them lifts a solo team wipe, but makes no star of it.
        let mut wiped = made_with(&[(100_000, "P1", pyro), (102_000, "P2", akm), (107_000, "P3", akm)]);
        wipe(&mut wiped, 107_000, "pink", OWN_SLOT);
        let v = find(&wiped, &FILM);
        assert_eq!((v[0].score, v[0].great, v[0].star), (79, true, false));
        // Two different ones, each its own use.
        let other = find(&made_with(&[(100_000, "P1", pyro), (102_000, "P2", Some("rpg7"))]), &FILM);
        assert_eq!(other[0].score, 53);
        // Gun elims are worth what they were.
        assert_eq!(listed(&made_with(&[(100_000, "P1", akm), (102_000, "P2", akm)])), listed(&made_with(&[(100_000, "P1", None), (102_000, "P2", None)])).into_iter().map(|x| (x.0 + ", with the AKM", x.1)).collect::<Vec<_>>());
    }

    #[test]
    fn a_game_has_one_best_moment_or_none() {
        let marked = |s: &Session| find(s, &FILM).iter().map(|m| m.best).collect::<Vec<_>>();
        let mut s = game();
        assert_eq!(marked(&s), [] as [bool; 0]);
        // Skyway Stadium 2026-12-04, 4:53: two elims 11 s apart, nothing else.
        elim(&mut s, 100_000, "P1");
        elim(&mut s, 111_000, "O1");
        assert_eq!(marked(&s), [false]);
        elim(&mut s, 200_000, "P1");
        elim(&mut s, 204_000, "O1");
        let v = find(&s, &FILM);
        assert_eq!((marked(&s), v[0].at_ms), (vec![true, false], 200_000));
    }

    #[test]
    fn a_cashout_started_with_seconds_left() {
        let mut s = game();
        s.matches[0].end_kind = Some(EndKind::Advance);
        elim(&mut s, 795_000, "P1");
        cash(&mut s, 800_000, "cashout_started", "you", 70_000, Some("through"));
        assert_eq!(best(&s), Default::default());
        s.matches[0].objectives[0].left_ms = Some(14_000);
        assert_eq!(listed(&s), [("Your cashout to get through, 1 elim, $18,000 paid".into(), 35)]);
    }

    #[test]
    fn a_cashout_the_fight_led_to_at_any_time() {
        // Las Vegas 2026-12-06, 2:00: two elims, the wipe, then a teammate
        // steals it.
        let mut s = game();
        elim(&mut s, 120_000, "P1");
        elim(&mut s, 122_000, "P2");
        assert_eq!(best(&s), Default::default());
        let mut held = s.clone();
        cash(&mut s, 132_000, "cashout_stolen", "teammate", 39_000, None);
        assert_eq!(best(&s), ("2 elims in 2 seconds, team steal for $18,000".into(), 53));
        // Lost again, or not surely read: nothing.
        let mut lost = s.clone();
        lost.matches[0].objectives[0].then = Some(Then::Lost);
        assert_eq!(best(&lost), Default::default());
        s.matches[0].objectives[0].sure = false;
        assert_eq!(best(&s), Default::default());
        // Another team was stealing yours and didn't get it.
        cash(&mut held, 124_000, "cashout_defended", "team", 0, None);
        assert_eq!(best(&held).0, "2 elims in 2 seconds, $18,000 cashout defended");
        // One elim: only okay (Seoul 2026-12-04, 4:25), and not listed.
        let mut one = game();
        elim(&mut one, 265_000, "P1");
        cash(&mut one, 276_000, "cashout_stolen", "teammate", 1_000, None);
        assert_eq!(listed(&one), []);
        // The steal came first: the fight didn't lead to it.
        let mut before = game();
        cash(&mut before, 110_000, "cashout_stolen", "teammate", 39_000, None);
        elim(&mut before, 120_000, "P1");
        elim(&mut before, 122_000, "P2");
        assert_eq!(best(&before), Default::default());
    }

    #[test]
    fn far_apart_is_only_okay() {
        // Skyway Stadium 2026-12-03, 2:30: the last one alive, 21 s apart.
        let mut s = game();
        row(&mut s, 95_000, "P1", "Ann");
        row(&mut s, 97_000, "P2", "Bob");
        elim(&mut s, 99_000, "P1");
        revive(&mut s, 105_000, "Me", "Ann");
        elim(&mut s, 119_000, "P2");
        assert_eq!((best(&s), listed(&s)[0].1), (Default::default(), 40));
    }

    #[test]
    fn the_clip_starts_late_and_runs_on() {
        // A revive before the first elim is no part of it (Seoul 2026-12-03,
        // 6:17); after the last one there is time for the next.
        let mut s = game();
        revive(&mut s, 88_000, "Me", "Ann");
        elim(&mut s, 100_000, "P1");
        elim(&mut s, 106_000, "O1");
        let clip = |s: &Session| find(s, &FILM).first().map(|m| (m.start_ms, m.end_ms)).unwrap();
        assert_eq!(clip(&s), (95_000, 108_000));
        // An assist just before it is where it began (Monaco 2026-12-23, 26:27).
        let mut early = s.clone();
        event(&mut early, 92_000, EventKind::Assist, "P2");
        assert_eq!(clip(&early), (87_000, 108_000));
        // On while you still fight.
        let mut on = s.clone();
        event(&mut on, 113_000, EventKind::Assist, "P2");
        event(&mut on, 120_000, EventKind::Assist, "P3");
        assert_eq!(clip(&on), (95_000, 122_000));
        // Until you go down.
        event(&mut s, 109_000, EventKind::Death, "P3");
        assert_eq!(clip(&s), (95_000, 111_000));
    }

    #[test]
    fn computer_players_count_in_full() {
        let mut s = bernal();
        let real = best(&s);
        s.mode = Some("Cashout (Bots)".into());
        assert_eq!(best(&s), real);
    }

    #[test]
    fn doubtful_elims_never_count() {
        let five = || {
            let mut s = game();
            elim(&mut s, 98_000, "P2");
            elim(&mut s, 100_000, "O1");
            elim(&mut s, 102_000, "P1");
            elim(&mut s, 104_000, "P2");
            let i = elim(&mut s, 106_000, "P3");
            (s, i)
        };
        assert_eq!(best(&five().0).0, "5 elims in 8 seconds");
        for st in [EventStatus::Removed, EventStatus::Duplicate, EventStatus::Misread, EventStatus::Disputed, EventStatus::Inferred] {
            let (mut s, i) = five();
            s.matches[0].events[i].status = st;
            assert_eq!(best(&s).0, "4 elims in 6 seconds", "{st:?}");
        }
        // What the board added has no real time; a teammate isn't an enemy;
        // the same one at once was read twice (Seoul 2026-12-03, 19:52).
        let (mut s, i) = five();
        s.matches[0].events[i].source = Source::Scoreboard;
        assert_eq!(best(&s).0, "4 elims in 6 seconds");
        let (mut s, i) = five();
        s.matches[0].events[i].team = Some(OWN_SLOT.into());
        assert_eq!(best(&s).0, "4 elims in 6 seconds");
        let (mut s, i) = five();
        (s.matches[0].events[i].t_ms, s.matches[0].events[i].detail) = (105_000, Some("P2".into()));
        assert_eq!(best(&s).0, "4 elims in 6 seconds");
    }

    // Six of the last seven games had a star; the owner wants it on the truly
    // incredible ones alone, and never missed there (24 December).
    #[test]
    fn the_star_is_for_the_rare_ones() {
        // Two quick ones and the whole team down, with or without your team.
        let fight = |alone: bool| {
            let mut s = game();
            if alone {
                row(&mut s, 97_000, "O1", "Ann");
                row(&mut s, 98_000, "O1", "Bob");
            }
            elim(&mut s, 100_000, "P1");
            elim(&mut s, 102_000, "P2");
            wipe(&mut s, 102_000, "pink", OWN_SLOT);
            find(&s, &FILM).first().map(|m| (m.great, m.star))
        };
        assert_eq!(fight(true), Some((true, true)), "both teammates down");
        assert_eq!(fight(false).map(|m| m.1), Some(false));
        assert!(find(&bernal(), &FILM)[0].star);
        // Three spread out as a team: listed, no star.
        assert!(find(&fights(1), &FILM).iter().all(|m| !m.star));
    }

    // Asked for on 2026-12-23: tick a highlight to save it, a thumb up or down.
    #[test]
    fn a_saved_one_and_its_thumb_are_found_again() {
        let mut s = bernal();
        let all = find(&s, &FILM);
        let at = all[0].at_ms;
        mark(&mut s, &all, at, true, 1).unwrap();
        let now = find(&s, &FILM);
        assert_eq!((now[0].saved, now[0].vote), (true, 1));
        assert_eq!(Moment { saved: false, vote: 0, ..now[0].clone() }, all[0], "nothing else about it changes");
        // It is in the report on disk.
        let back: Session = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.marks, s.marks);
        // Read again a second off: still the same one.
        s.marks[0].at_ms += 1_000;
        assert!(find(&s, &FILM)[0].saved);
        // Not found any more: it stays, as it was saved.
        let mut bare = s.clone();
        bare.matches[0].events.clear();
        bare.matches[0].kills.clear();
        let left = find(&bare, &FILM);
        assert_eq!(left.iter().filter(|m| m.saved).map(|m| (m.title.as_str(), m.watch)).collect::<Vec<_>>(), [(all[0].title.as_str(), true)]);
        // Its own name stands in every list, and neither saving nor a thumb loses it.
        let now = find(&s, &FILM);
        name(&mut s, &now, at, "  My   best one ").unwrap();
        let now = find(&s, &FILM);
        mark(&mut s, &now, at, true, 0).unwrap();
        assert_eq!((find(&s, &FILM)[0].title.as_str(), find(&s, &FILM)[0].saved), ("My best one", true));
        let now = find(&s, &FILM);
        name(&mut s, &now, at, " ").unwrap();
        assert_eq!(find(&s, &FILM)[0].title, all[0].title, "without one, the app's name is back");
        // Both taken back: nothing of it shows any more.
        let now = find(&s, &FILM);
        mark(&mut s, &now, at, false, 0).unwrap();
        assert!(find(&s, &FILM) == all);
        assert!(mark(&mut s, &all, 1, true, 0).is_err());
    }

    // The owner, 2026-12-24: "a highlight should have its name", and no two of
    // ten saved ones the same.
    #[test]
    fn every_highlight_has_its_own_name_for_good() {
        let give = |l: &mut Vec<Session>| {
            let mut games: Vec<_> = l.iter_mut().map(|s| (find(s, &FILM), s)).map(|(m, s)| (s, m)).collect();
            give_names(&mut games).len()
        };
        let titles = |l: &[Session]| l.iter().flat_map(|s| find(s, &FILM)).map(|m| m.title).collect::<Vec<_>>();
        let game = |n: usize| Session { id: format!("game {n}"), ..bernal() };
        let mut l: Vec<Session> = (0..30).map(game).collect();
        assert_eq!(give(&mut l), 30);
        let was = titles(&l);
        assert_eq!(was.iter().collect::<std::collections::BTreeSet<_>>().len(), was.len(), "{was:?}");
        // They stay: more games, the report on disk, saved and let go.
        l.push(game(30));
        assert_eq!(give(&mut l), 1);
        assert_eq!(titles(&l)[..was.len()], was);
        l = serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap();
        for (saved, vote) in [(true, 0), (false, 0)] {
            let (all, at) = (find(&l[3], &FILM), find(&l[3], &FILM)[0].at_ms);
            mark(&mut l[3], &all, at, saved, vote).unwrap();
            assert_eq!((give(&mut l), titles(&l)[..was.len()] == was), (0, true));
        }
        // Two saved ones from before that had the same: the later one changes.
        let mut two = vec![game(1), game(2)];
        for s in &mut two {
            let all = find(s, &FILM);
            mark(s, &all, all[0].at_ms, true, 0).unwrap();
            s.marks[0].title = "Yoink".into();
        }
        assert_eq!(give(&mut two), 1);
        let t = titles(&two);
        assert!(t[0] == "Yoink" && t[1] != "Yoink", "{t:?}");
        // An elim taken off: a name that counted it isn't true any more.
        let s = &mut two[1];
        s.marks.clear();
        s.called = vec![Called { at_ms: find(s, &FILM)[0].at_ms, name: "Nobody knows this one".into() }];
        assert_ne!(find(s, &FILM)[0].title, "Nobody knows this one");
    }

    // Asked for on 2026-12-24: the gold star ones save themselves.
    #[test]
    fn a_star_is_saved_by_itself_until_the_player_lets_it_go() {
        let stars = |s: &Session| stars_to_save(s, &find(s, &FILM));
        let mut s = bernal();
        let at = find(&s, &FILM)[0].at_ms;
        assert!(find(&s, &FILM).iter().all(|m| stars(&s).contains(&m.at_ms) == m.star) && stars(&s).contains(&at));
        assert!(stars_to_save(&s, &find(&s, &[])).is_empty(), "no video left to keep");
        // A thumb up alone changes nothing; a thumb down keeps it off.
        let set = |s: &mut Session, saved, vote| { let all = find(s, &FILM); mark(s, &all, at, saved, vote).unwrap() };
        set(&mut s, false, 1);
        assert!(stars(&s).contains(&at));
        set(&mut s, false, -1);
        assert!(!stars(&s).contains(&at));
        // Saved, then taken off again, also with a thumb after it and a new read.
        set(&mut s, true, 0);
        assert!(!stars(&s).contains(&at));
        set(&mut s, false, 0);
        assert!(!stars(&s).contains(&at) && !find(&s, &FILM)[0].saved);
        set(&mut s, false, 1);
        s = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert!(!stars(&s).contains(&at));
        // Saved by hand once more: it's like any other saved one.
        set(&mut s, true, 0);
        assert!(!s.marks[0].let_go);
    }

    /// A game with `n` double elims, and one with two elims 25 s apart around a revive.
    fn thin(n: i64) -> Session {
        let mut s = game();
        for t in (0..n).map(|i| 100_000 + i * 150_000) {
            elim(&mut s, t, "P1");
            elim(&mut s, t + 4_000, "P2");
        }
        elim(&mut s, 700_000, "P1");
        revive(&mut s, 712_000, "Me", "Ann");
        elim(&mut s, 725_000, "P2");
        s
    }

    #[test]
    fn without_a_real_fight_it_is_only_for_the_montage() {
        let of = |s: &Session| {
            let (l, rest) = super::listed(find(s, &FILM));
            (l.iter().map(|m| m.at_ms).collect::<Vec<_>>(), rest.iter().map(|m| m.at_ms).collect::<Vec<_>>())
        };
        assert_eq!(of(&thin(3)), (vec![100_000, 250_000, 400_000], vec![700_000]));
        // Someone without many others still has it.
        assert_eq!(of(&thin(1)), (vec![100_000, 700_000], vec![]));
        assert_eq!(of(&thin(0)), (vec![700_000], vec![]));
        // It is complete: the montage shows what is in it. Nothing is kept sharp for it.
        let mut s = thin(2);
        let all = find(&s, &FILM);
        let m = all.iter().find(|m| m.rest).unwrap();
        assert_eq!((m.at_ms, m.best, m.title.is_empty(), m.action.iter().map(|a| a.elims).sum::<usize>()), (700_000, false, false, 2));
        assert_eq!(top(&all).len(), 2);
        // What the player saved, liked or named stays listed; a thumb down doesn't bring it back.
        for (saved, vote, stays) in [(true, 0, true), (false, 1, true), (false, 0, false)] {
            mark(&mut s, &all, 700_000, saved, vote).unwrap();
            assert_eq!(of(&s).0.contains(&700_000), stays, "{saved} {vote}");
        }
        name(&mut s, &all, 700_000, "Mine").unwrap();
        assert_eq!(of(&s).1, Vec::<i64>::new());
    }

    #[test]
    fn a_steal_of_yours_is_a_real_fight_and_a_mates_is_not() {
        let fought = |yours: bool| {
            let mut s = thin(2);
            s.matches[0].events.retain(|e| e.t_ms < 700_000);
            s.matches[0].kills.retain(|k| k.t_ms < 700_000);
            elim(&mut s, 700_000, "P1");
            revive(&mut s, 703_000, "Me", "Ann");
            cash(&mut s, 706_000, "cashout_stolen", if yours { "you" } else { "teammate" }, 20_000, None);
            find(&s, &FILM).iter().find(|m| m.at_ms == 700_000).map(|m| (m.fought, m.rest))
        };
        assert_eq!((fought(true), fought(false)), (Some((true, false)), Some((false, true))));
    }

    #[test]
    fn the_video_decides_only_what_can_be_watched() {
        let s = bernal();
        let all = find(&s, &FILM);
        assert!(all[0].watch);
        let gone = find(&s, &[]);
        assert_eq!(gone, all.iter().cloned().map(|m| Moment { watch: false, ..m }).collect::<Vec<_>>());
        // Cut in the middle of the fight: the same, not to be watched.
        assert_eq!(find(&s, &[(0, 102_000)]), gone);
        // It starts just before the fight: a shorter build-up. Two files in a
        // row are one.
        let v = find(&s, &[(95_000, 102_000), (102_100, 150_000)]);
        assert_eq!((v[0].start_ms, v[0].end_ms, v[0].watch, v[0].score), (95_000, 120_000, true, all[0].score));
    }

    #[test]
    fn clips_fit_a_minute_and_dont_overlap() {
        // Elims all the way through.
        let mut s = game();
        for i in 0..100 {
            elim(&mut s, 100_000 + i * 7_000, ["P1", "P2", "O1"][i as usize % 3]);
        }
        let v = find(&s, &FILM);
        assert!(v.len() > 1 && v.len() <= MAX_PER_GAME, "{v:?}");
        for (i, a) in v.iter().enumerate() {
            assert!(a.end_ms - a.start_ms <= CLIP_MAX_MS);
            assert!(v[i + 1..].iter().all(|b| a.score >= b.score && (a.end_ms <= b.start_ms || b.end_ms <= a.start_ms)));
        }
        s.ended_ms = None;
        assert!(find(&s, &FILM).is_empty());
    }

    /// Down to 14 of 250 and still two more: closer than the same without.
    #[test]
    fn nearly_down_and_still_won() {
        let with = |own: &[(i32, i16)], dies: bool| {
            let mut s = game();
            for (t, who) in [(100_000, "P1"), (106_000, "P2"), (110_000, "O1")] {
                elim(&mut s, t, who);
            }
            if dies {
                event(&mut s, 113_000, EventKind::Death, "P3");
            }
            s.matches[0].health = Health { from_ms: 0, own: own.into(), mates: vec![] };
            let m = find(&s, &FILM).remove(0);
            (m.score, m.star, m.detail.split(". ").next().unwrap().to_string())
        };
        let (plain, _, _) = with(&[], false);
        let (close, star, words) = with(&[(0, 250), (1_020, 14)], false);
        assert_eq!((close - plain, star), (CLOSE_CALL_MORE, false));
        assert_eq!(words, "3 elims in 10 seconds, with about 15 health left");
        // Well again before the last one.
        let (one, _, words) = with(&[(0, 250), (1_020, 14), (1_070, 200)], false);
        assert_eq!((one - plain, words.as_str()), (CLOSE_CALL, "3 elims in 10 seconds, down to about 15 health"));
        // It only got that low as the last one fell, or not low at all.
        assert_eq!(with(&[(0, 250), (1_095, 14)], false).0, plain);
        assert_eq!(with(&[(0, 250), (1_020, 60)], false), with(&[], false));
        // Down right after: that is no close call.
        assert_eq!(with(&[(0, 250), (1_020, 14)], true), with(&[], true));
    }

    #[test]
    fn a_game_lists_its_best_few() {
        // Nine fights of two, and a great one last.
        let mut s = game();
        for i in 0..9 {
            elim(&mut s, 100_000 + i * 60_000, "P1");
            elim(&mut s, 103_000 + i * 60_000, "O1");
        }
        for (i, who) in ["P1", "P2", "P3"].into_iter().enumerate() {
            elim(&mut s, 700_000 + i as i64 * 3_000, who);
        }
        wipe(&mut s, 706_000, "pink", OWN_SLOT);
        let v = find(&s, &FILM);
        assert_eq!(v.iter().map(|m| (m.facts.elims, m.great)).collect::<Vec<_>>(), std::iter::once((3, true)).chain(std::iter::repeat_n((2, false), 7)).collect::<Vec<_>>());
    }

    /// Lists the moments of real reports. `MOMENTS_IN=<recordings folder>`
    /// (its `sessions` and `chunks`; read only), `MOMENTS_REPORTS=<folder>`
    /// for the reports elsewhere, `MOMENTS_OUT=<file>` for the summaries the
    /// browser mock loads (`?real=`):
    /// cargo test --lib -- --ignored --nocapture moments_of_real_games
    #[test]
    #[ignore]
    fn moments_of_real_games() {
        let store = crate::store::Store { root: std::env::var("MOMENTS_IN").unwrap().into() };
        let dir = std::env::var("MOMENTS_REPORTS").map_or(store.sessions_dir(), Into::into);
        let mut all: Vec<Session> = std::fs::read_dir(dir).unwrap().flatten().filter_map(|e| serde_json::from_str(&std::fs::read_to_string(e.path()).ok()?).ok()).collect();
        all.sort_by_key(|s| std::cmp::Reverse(s.started_ms));
        let clock = |ms: i64| format!("{}:{:02}", ms / 60_000, ms / 1000 % 60);
        let mut out = Vec::new();
        for s in all {
            println!("{} {} {}", s.id, s.mode.as_deref().unwrap_or("?"), s.map.as_deref().unwrap_or("?"));
            let (at, sum) = (s.started_ms, store.summary(s));
            for m in &sum.moments {
                if std::env::var_os("MOMENTS_WHY").is_some() {
                    println!("WHY|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{:?}|{}", m.game, m.round, m.at_ms, m.start_ms, m.end_ms, m.score, m.great, m.best, m.title, m.detail, m.facts, m.star);
                }
                println!("    {:>5}  {:<26} {:<58} {:>3} points, {} to {}{}", clock(m.at_ms - at), m.title, m.detail, m.score, clock(m.start_ms - at), clock(m.end_ms - at), if m.watch { "" } else { ", video gone" });
            }
            out.push(sum);
        }
        if let Ok(f) = std::env::var("MOMENTS_OUT") {
            std::fs::write(f, serde_json::to_string(&out).unwrap()).unwrap();
        }
    }
}
