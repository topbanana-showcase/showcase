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
//! A steal you broke off yourself lists its clip too, behind all the others and with
//! `STOPPED` points at most: it takes no place and makes no star.
//!
//! A steal of yours that just failed after a real fight is one too, in the same way (`misses`).
//!
//! Whether the video still exists changes nothing here (`Moment::watch`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::hp::Health;
use crate::lobby::{KILL_ROW_MS, KillRec, OWN_SLOT, slot_for};
use crate::action::{Action, Deed, What};
use crate::madewith::Gadget;
use crate::momentnames::{Cashed, Facts, words};
use crate::text::name_similarity;
use crate::objectives::{Decided, Objective, ObjectiveKind, Then, Who};
use crate::session::{Event, EventKind, EventStatus, Match, Session};
use crate::types::{EndKind, Source};

/// Listed per game, at most. One that is there for a steal you broke off, or for one that
/// decided the round early, comes on top: no other gives up its place for it.
pub const MAX_PER_GAME: usize = 8;
/// One without a real fight is still listed while its game has no more than this.
const KEPT: usize = 2;
/// Two of your elims this close are a real fight (the owner cut a clip of two that
/// were 16 s apart, and wanted none of two that were 31 s apart).
const FOUGHT_MS: i64 = 20_000;
/// The fewest points of a great one: two elims within 10 s and one of the
/// things above, or one and the cashout that decided the round.
const GREAT: i64 = 45;
/// A gold star is rarer than a great one: this many points of its own count
/// (`gold`), whatever happened in it. "Maybe the gold star clips need to be harder
/// to get somehow" (the owner, 28 December, of eight clips).
const STAR: i64 = 60;
/// What a cashout adds to the fight for a gold star. A steal by how late it was:
/// all of it when it paid this soon after, nothing from `GOLD_EARLY_MS` on ("it's
/// more about how last second it was"). Your own a little more.
const GOLD_LATE: i64 = 50;
const GOLD_LATE_OWN: i64 = 55;
const GOLD_LATE_MS: i64 = 6_000;
const GOLD_EARLY_MS: i64 = 20_000;
/// Any other cashout your elims made room for.
const GOLD_CASH: i64 = 10;
/// Defended by an elim of yours, and the steal that won the tournament guarded so.
const GOLD_DEFENDED: i64 = 30;
const GOLD_GUARDED: i64 = 40;
/// An elim this long before a teammate's steal made room for it.
const GOLD_ROOM_MS: i64 = 10_000;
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
/// You broke off a steal of your team's cashout, and it paid: a small addition ("nothing
/// crazy, but i'd want to see that one", 26 December). It lets its clip in, and adds no
/// points. One that is only listed for it has at most what a single elim has: too few for
/// the front page and the best of its match, and it stands behind the others (`Moment::small`).
const STOPPED: i64 = 10;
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
/// Before an assist, where the video shows how the fight began.
const LEAD_HELP_MS: i64 = 2_000;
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
const TAIL_END_MS: i64 = 2_500;
/// After a steal, a revive that ends it, going down or the end of the round there is less to
/// see (the owner's cuts of 26 December: 1.3 to 1.9 s).
const TAIL_DONE_MS: i64 = 1_500;
/// A steal or a payout so long after the last of the fighting is another story: the clip stays
/// with the fight (the owner, 26 December, on 28 s with the payout and 13 without: "i definitely
/// prefer the shorter one"). A payout counts from its steal, where the clip shows that.
const QUIET_MS: i64 = 12_000;
/// Losing this much of your health just before a win pays is still fighting for it.
const STILL_FIGHTING: f32 = 0.2;
/// You open the scoreboard when it is over. From so long after the last thing on, the clip
/// ends before it, by this much.
const BOARD_AFTER_MS: i64 = 1_000;
const BOARD_BEFORE_MS: i64 = 500;
/// An elim is shown at least so long, or until the scoreboard comes. By then its sound is over
/// too: two strokes, the second 0.35 to 0.5 s after the hit (172 of them laid over one another).
const TAIL_LEAST_MS: i64 = 2_200;
/// After a cashout that paid Scotty is done talking about it by then: where the owner ends it.
const SCOTTY_MS: i64 = 4_800;
/// Somebody you get back up later than this after the fight isn't part of its clip (the
/// owner on 9 s: "i probably wouldnt show the res in my own clip").
const UP_MS: i64 = 7_500;
/// And getting them back up isn't shown to its end: the clip is over partly through the first
/// one, so long before it is done (the owner, 31 December: "i want to see that im going for
/// something at the end of the clip, i just dont really want to sit through the entire thing").
/// It still counts.
const UP_LEFT_MS: i64 = 2_500;
/// With one that comes later than this after the last you did, there is nothing to see yet of
/// it; and going there isn't shown for longer than the other.
const UP_SOON_MS: i64 = 12_000;
const UP_PART_MS: i64 = 6_000;
/// Getting somebody up by hand takes about this long.
const UP_TAKES_MS: i64 = 5_000;
/// What a teammate does with a cashout, or a payout, so long after the last you did counts too,
/// but isn't waited for, unless it decided the round or is what makes it one at all.
const WAIT_MS: i64 = 6_000;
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
/// So soon after a teammate went down you got the one who did it: one and the same fight. In the
/// owner's recordings the two belong together up to 10 s (Monaco 2026-12-28, 2:09 AM: over the
/// roofs to the one who took both down); from 11 s on another enemy, a walk or a rest is between
/// them. The feed is read about once a second.
const AVENGED_MS: i64 = 10_500;
/// A try at a steal of yours that got this far, in hundredths, was close.
const NEAR: u8 = 40;
/// The next try so soon after is the same story: that one counts.
const AGAIN_MS: i64 = 12_000;
/// From so long before a try was off to so long after, an elim or an assist of yours makes a fight of it.
const MISS_FIGHT_MS: std::ops::RangeInclusive<i64> = -10_000..=5_000;
/// It was the last chance: another team is paid by then ...
const MISS_PAID_MS: std::ops::RangeInclusive<i64> = -1_000..=10_000;
/// ... and yours has none of it until then (Bernal 2026-12-24, 11:08 PM: a teammate stole that very box 11 s later).
const MISS_OURS_MS: std::ops::RangeInclusive<i64> = 0..=20_000;
/// You went down at the box.
const MISS_DOWN_MS: std::ops::RangeInclusive<i64> = -1_500..=3_500;
/// So much of it is shown after, and a payout that comes until `MISS_WAIT_MS`.
const MISS_TAIL_MS: i64 = 3_000;
const MISS_WAIT_MS: i64 = 4_000;
/// A name in the feed is read as somebody's from this likeness on (`Lobby::reads_as_me`), and
/// two players whose names are this much alike could be taken for one another.
const READS_AS: f32 = 0.78;
const ALIKE: f32 = 0.7;
/// A hidden line (`crate::momentnames`) comes at most once in so many games, never twice on one
/// evening, and the same one again only after many more.
const HIDDEN_APART: usize = 25;
const HIDDEN_AGAIN: usize = 150;
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Moment {
    /// The game's id.
    pub game: String,
    /// Which round (index into the game's matches).
    pub round: usize,
    /// The clip: the build-up and what came of it included.
    pub start_ms: i64,
    pub end_ms: i64,
    /// Where it ends when the winners' celebration is put behind it, where that is earlier
    /// (`Round::moment`): the announcer speaks over the last 3 s then, and the doors close. None: at `end_ms`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outro_ms: Option<i64>,
    /// The same without the steal at its end, unless its name is about that.
    #[serde(skip)]
    pub beside_ms: Option<i64>,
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
    /// You broke off a steal in it; whether it is only listed for that.
    #[serde(skip)]
    pub stopped: bool,
    #[serde(skip)]
    pub small: bool,
    /// Your own steal that just failed after a fight (`misses`), "to see 'oh man that was so close!'"
    /// (the owner, 29 December). Only its own game lists it, last: it is no star and no best one,
    /// the app never saves it, and neither Home nor the montage shows it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub missed: bool,
    /// A steal in it decided the round early (`Cash::early`), and what it has without
    /// that, for one of the places of its game: less than anything when it wouldn't be there.
    #[serde(skip)]
    pub early: bool,
    #[serde(skip)]
    pub rank: i64,
    /// Without one, in a game that has enough others: only the montage may use it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub rest: bool,
    /// Its video is still here: it can be played and clipped.
    pub watch: bool,
    /// Saved: it stays on the Highlights page, with its video.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub saved: bool,
    /// And by the app, not the player (`Mark::by_app`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub by_app: bool,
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
    /// The player took it off the saved ones: the app doesn't save it again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub let_go: bool,
    /// The app saved it, not the player: a star, or what stays when videos are cleared.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_app: bool,
    /// It's a steal that just failed (`Moment::missed`), also if it isn't found anymore.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub missed: bool,
    /// The player says it isn't gold: it has no star, whatever it is worth.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_star: bool,
    /// Where the player wants it to start, whatever the app finds. Its end stays the app's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_ms: Option<i64>,
}

impl Mark {
    pub(crate) fn is_of(&self, m: &Moment) -> bool {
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
    all.iter().filter(|m| m.vote >= 0 && !m.rest && !m.missed).take(TOP).map(|m| (m.start_ms - ROOM_MS, m.end_ms + ROOM_MS)).collect()
}

/// The ones that are listed, and those only the montage may use.
pub fn listed(all: Vec<Moment>) -> (Vec<Moment>, Vec<Moment>) {
    all.into_iter().partition(|m| !m.rest)
}

/// Saves the moment at `at_ms` and sets its thumb, or takes both back.
pub fn mark(s: &mut Session, all: &[Moment], at_ms: i64, saved: bool, vote: i8) -> anyhow::Result<()> {
    remark(s, all, at_ms, |k| {
        k.let_go = !saved && (k.let_go || k.saved);
        k.by_app &= saved;
        (k.saved, k.vote) = (saved, vote.signum());
    })
}

/// The player saved it, also one that the app had saved until then.
pub fn mine(s: &mut Session, all: &[Moment], at_ms: i64) -> anyhow::Result<()> {
    remark(s, all, at_ms, |k| k.by_app = false)
}

/// The app saves it by itself. One the player saved stays the player's.
pub fn save(s: &mut Session, all: &[Moment], at_ms: i64) -> anyhow::Result<()> {
    remark(s, all, at_ms, |k| {
        k.by_app |= !k.saved;
        (k.saved, k.let_go) = (true, false);
    })
}

/// The stars the app saves by itself (`Settings::save_stars`): not without their
/// video, nor one with a thumb down or that the player took off again.
pub fn stars_to_save(s: &Session, all: &[Moment]) -> Vec<i64> {
    all.iter().filter(|m| m.star && m.watch && !m.saved && m.vote >= 0 && !s.marks.iter().any(|k| k.let_go && k.is_of(m))).map(|m| m.at_ms).collect()
}

/// Saves every highlight the player can still watch, before the rest of its video goes:
/// all but one with a thumb down, and a steal that just failed.
pub fn save_all(s: &mut Session, all: &[Moment]) -> anyhow::Result<()> {
    for m in all.iter().filter(|m| m.watch && !m.rest && !m.missed && !m.saved && m.vote >= 0) {
        save(s, all, m.at_ms)?;
    }
    Ok(())
}

/// Gives the moment at `at_ms` the player's own name; an empty one takes it back.
pub fn name(s: &mut Session, all: &[Moment], at_ms: i64, name: &str) -> anyhow::Result<()> {
    let name: String = name.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(NAME_MAX).collect();
    remark(s, all, at_ms, |k| k.name = Some(name).filter(|n| !n.is_empty()))
}

/// From here on the player wants the moment at `at_ms` to be shown; None: where the app says.
pub fn begin(s: &mut Session, all: &[Moment], at_ms: i64, from_ms: Option<i64>) -> anyhow::Result<()> {
    remark(s, all, at_ms, |k| k.from_ms = from_ms)
}

/// What the player said about a moment, changed; one that says nothing goes.
fn remark(s: &mut Session, all: &[Moment], at_ms: i64, change: impl FnOnce(&mut Mark)) -> anyhow::Result<()> {
    let m = all.iter().find(|m| m.at_ms == at_ms).ok_or_else(|| anyhow::anyhow!("This highlight is no longer available."))?;
    let was = s.marks.iter().find(|k| k.is_of(m));
    // Its title is the app's own, also while it has the player's.
    let title = was.filter(|k| k.name.is_some()).map_or(&m.title, |k| &k.title).clone();
    let mut k = Mark { at_ms, start_ms: m.start_ms, end_ms: m.end_ms, round: m.round, title, detail: m.detail.clone(), saved: m.saved, vote: m.vote, name: was.and_then(|k| k.name.clone()), sorts: m.sorts.clone(), let_go: was.is_some_and(|k| k.let_go), by_app: was.is_some_and(|k| k.by_app), missed: m.missed, no_star: was.is_some_and(|k| k.no_star), from_ms: was.and_then(|k| k.from_ms) };
    change(&mut k);
    s.marks.retain(|k| !k.is_of(m));
    if k.saved || k.vote != 0 || k.name.is_some() || k.no_star || k.from_ms.is_some() || k.let_go {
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

/// The name the report has for a moment.
fn written<'a>(s: &'a Session, m: &Moment) -> Option<&'a Called> {
    s.called.iter().filter(|c| (m.start_ms..=m.end_ms).contains(&c.at_ms)).min_by_key(|c| (c.at_ms - m.at_ms).abs())
}

/// The name a moment was given: a saved one's in any case, another's as long as
/// it's still true (an elim may have been taken off since).
fn given(s: &Session, m: &Moment) -> Option<String> {
    let saved = s.marks.iter().find(|k| k.saved && k.is_of(m)).map(|k| k.title.clone());
    saved.or_else(|| {
        let c = written(s, m)?;
        let base = c.name.split(", again").next().and_then(|n| n.split(", take ").next())?;
        m.facts.is_called(&c.name).or_else(|| m.facts.is_called(base)).map(|_| c.name.clone())
    })
}

/// Gives every highlight a name of its own and writes it in the report: from then on
/// it is that highlight's, whichever others are found or go. None of its game ever has
/// the same, and one that another that can be watched or is saved has comes back only
/// when all that are true are used: the one the longest ago. The oldest game first. `games`: with their moments. Returns the games that changed.
pub fn give_names(games: &mut [(&mut Session, Vec<Moment>)]) -> Vec<String> {
    // Which game had a name last.
    let mut taken: std::collections::HashMap<String, usize> = Default::default();
    let mut without: Vec<(usize, usize)> = Vec::new();
    let mut changed = Vec::new();
    for (g, (s, all)) in games.iter_mut().enumerate() {
        for (i, m) in all.iter().enumerate() {
            let own = s.marks.iter().find(|k| k.is_of(m)).and_then(|k| k.name.clone());
            let named = own.is_some();
            let has = own.or_else(|| given(s, m));
            // Two of a game had the same before names were kept: the later one gets another.
            let fine = has.clone().is_some_and(|n| !shown(m) || taken.insert(n, g) != Some(g));
            if named {
                continue;
            }
            match has.filter(|_| fine) {
                None => without.push((g, i)),
                // A saved one's is only in what the player said about it, which can go.
                Some(name) if written(s, m).is_none() => {
                    s.called.push(Called { at_ms: m.at_ms, name });
                    changed.push(s.id.clone());
                }
                Some(_) => {}
            }
        }
    }
    for (g, i, line) in hide(games, &mut without) {
        let (s, all) = &mut games[g];
        call(s, &all[i], line.into());
        changed.push(s.id.clone());
    }
    for (g, i) in without {
        let (s, all) = &mut games[g];
        let m = &all[i];
        // Also not one of a highlight of this game that isn't found right now.
        let ago = |n: &str| if s.called.iter().any(|c| c.name == n) { Some(0) } else { taken.get(n).filter(|_| shown(m)).map(|&t| t.abs_diff(g)) };
        let Some(name) = crate::momentnames::free(&m.facts.names(&s.id), ago) else { continue };
        if shown(m) {
            taken.insert(name.clone(), g);
        }
        call(s, m, name);
        changed.push(s.id.clone());
    }
    changed.sort();
    changed.dedup();
    changed
}

/// Writes a highlight's name in the report.
fn call(s: &mut Session, m: &Moment, name: String) {
    for k in s.marks.iter_mut().filter(|k| k.is_of(m)) {
        k.title = name.clone();
    }
    s.called.retain(|c| !(m.start_ms..=m.end_ms).contains(&c.at_ms));
    s.called.push(Called { at_ms: m.at_ms, name });
}

/// Which of the highlights `without` a name get one of the hidden lines: taken out of those, each
/// with its game. Which games may have one and which line it is hang on the game alone, and one that
/// is written somewhere keeps its distance to both sides: games read in another order rename nothing.
/// Where the video still has to show whether it was payback, the game's that could have one wait.
fn hide(games: &[(&mut Session, Vec<Moment>)], without: &mut Vec<(usize, usize)>) -> Vec<(usize, usize, &'static str)> {
    let evening = |g: usize| crate::shrink::evening(games[g].0.started_ms);
    // Also of a highlight that isn't found right now.
    let written = |s: &Session| s.called.iter().map(|c| &c.name).chain(s.marks.iter().map(|k| &k.title)).filter(|n| crate::momentnames::is_hidden(n)).cloned().collect::<Vec<_>>();
    let mut there: Vec<(usize, String)> = games.iter().enumerate().flat_map(|(g, x)| written(x.0).into_iter().map(move |n| (g, n))).collect();
    let mut out = Vec::new();
    for (g, (s, all)) in games.iter().enumerate().filter(|(_, x)| crate::momentnames::hides(&x.0.id)) {
        let mine: Vec<usize> = without.iter().filter(|w| w.0 == g && !all[w.1].rest).map(|w| w.1).collect();
        if mine.is_empty() || there.iter().any(|t| t.0.abs_diff(g) < HIDDEN_APART || evening(t.0) == evening(g)) {
            continue;
        }
        let waits = |i: usize| all[i].watch && paybacks(&s.matches[all[i].round], all[i].start_ms, all[i].end_ms).iter().any(|p| !s.paybacks.iter().any(|k| k.is_of(p.0)));
        if mine.iter().any(|&i| waits(i)) {
            without.retain(|w| w.0 != g || all[w.1].rest || !waits(w.1) && all[w.1].facts.hidden(&s.id).is_empty());
            continue;
        }
        let lines = mine.iter().flat_map(|&i| all[i].facts.hidden(&s.id).into_iter().map(move |(at, line)| (at, i, line)));
        if let Some((_, i, line)) = lines.filter(|l| !there.iter().any(|t| t.1 == l.2 && t.0.abs_diff(g) < HIDDEN_AGAIN)).min() {
            there.push((g, line.into()));
            without.retain(|w| *w != (g, i));
            out.push((g, i, line));
        }
    }
    out
}

/// On the Highlights page: it can be watched, or the player saved it.
fn shown(m: &Moment) -> bool {
    m.watch || m.saved
}

/// The best moments of a finished game, best first, none overlapping.
/// `footage`: the spans of the game's recordings that still exist. They only
/// decide what can be watched, never what is found or how it ranks.
pub fn find(s: &Session, footage: &[(i64, i64)]) -> Vec<Moment> {
    let Some(ended) = s.ended_ms else { return Vec::new() };
    let footage = joined(footage);
    let made = Made { names: crate::madewith::of_events(s), gadgets: crate::madewith::gadgets(s) };
    let mut all: Vec<(Moment, i64)> = Vec::new();
    let stops = crate::cashbars::stopped(s);
    let mut deeds = Vec::new(); // of each round
    for (round, m) in s.matches.iter().enumerate() {
        let mut r = Round::of(m, ended, s.tournament, &made);
        r.stops = stops.iter().filter(|x| x.round == round).map(|x| x.t_ms).collect();
        r.span.1 = doors(s, m).map_or(r.span.1, |d| d.min(r.span.1));
        deeds.push(r.deeds());
        let action = |f: &[Act]| crate::action::of(s, m, &deeds[round], (f[0].t_ms, f[f.len() - 1].t_ms), r.over_ms);
        all.extend(r.fights().iter().filter_map(|f| Some(Moment { action: action(f), ..r.ranked(f, &footage)? })).map(|x| (r.run_up(&x, &footage, crate::opening::of(s, x.at_ms).and_then(|o| o.from_ms)), x)).map(|(from, x)| (Moment { game: s.id.clone(), round, ..x }, from)));
    }
    all.sort_by_key(|(x, _)| (std::cmp::Reverse(x.rank), x.start_ms));
    let mut out: Vec<Moment> = Vec::new();
    let mut places = 0;
    // Those on top only where the others leave room.
    for on_top in [false, true] {
        let (first, mut run_ups) = (out.len(), Vec::new());
        for (mut x, from) in std::mem::take(&mut all) {
            if !on_top && (x.rank == i64::MIN || out.len() >= MAX_PER_GAME) {
                if x.stopped || x.early {
                    all.push((x, from));
                }
            } else if out.iter().all(|o| x.end_ms <= o.start_ms || x.start_ms >= o.end_ms) {
                run_ups.push(from);
                x.small = on_top && !x.early;
                out.push(x);
            }
        }
        if !on_top {
            places = out.len();
        }
        // As far as it doesn't run into the one before.
        for (i, from) in (first..).zip(run_ups) {
            let before = out.iter().map(|o| o.end_ms).filter(|&e| e <= out[i].start_ms).max().unwrap_or(i64::MIN);
            out[i].start_ms = from.max(before);
        }
    }
    // On top of all the others, where none of them shows it or a part of it: those stay as they are.
    for q in &misses(s) {
        if out.iter().all(|o| q.shown_to_ms() <= o.start_ms || q.first_ms >= o.end_ms) {
            out.push(q.moment(s, &footage, &out));
        }
    }
    for x in &mut out {
        x.rough = !x.missed && !crate::action::wanted(s, &deeds[x.round], x.looked()).is_empty();
        let thrown = crate::madewith::one_throw(&s.matches[x.round], x.at_ms, x.end_ms);
        if let Some(k) = s.marks.iter().find(|k| k.is_of(x)) {
            (x.saved, x.by_app, x.vote) = (k.saved, k.by_app, k.vote);
        }
        x.made_with = thrown.map(|t| t.0.to_string());
        x.facts.one_throw = thrown.map(|t| (t.0.to_string(), t.1));
        x.facts.map = s.matches[x.round].map.clone().or_else(|| s.map.clone());
        for ((down, _), mate) in paybacks(&s.matches[x.round], x.start_ms, x.end_ms).into_iter().filter(|p| s.paybacks.iter().any(|k| k.after && k.is_of(p.0))) {
            // A name with a club tag still on it, or only the tag, wasn't read right.
            let tags = crate::clubtags::ClubTags::of(&s.matches, s.matches[x.round].lobby.me());
            if !x.facts.payback.contains(&mate) && tags.behind(&mate) == mate && !tags.alone(&mate) {
                // Also where the clip ends while you are at it.
                let up = s.matches[x.round].events.iter().any(|e| e.kind == EventKind::Revive && counted(e) && e.detail.as_ref() == Some(&mate) && (down..=x.end_ms + UP_PART_MS).contains(&e.t_ms));
                x.facts.brother |= x.facts.revives > 0 && up;
                x.facts.payback.push(mate);
            }
        }
    }
    let named: Vec<_> = out.iter().map(|x| (x.facts.clone(), given(s, x))).collect();
    for (x, w) in out.iter_mut().zip(words(&s.id, &named)) {
        (x.title, x.detail, x.sorts) = (w.name, w.line, x.facts.sorts());
        if x.beside_ms.is_some() && !x.facts.about_cash(&x.title) {
            x.outro_ms = x.beside_ms;
        }
        // Halfway between that and its whole end: you still see it get going (the owner, 1 January: "split the difference").
        x.outro_ms = x.outro_ms.map(|t| t + (x.end_ms - t) / 2);
        if let Some(own) = s.marks.iter().find(|k| k.is_of(x)).and_then(|k| k.name.clone()) {
            x.title = own;
        }
    }
    // The least of them go first. What the player saved, liked or named stays.
    let mut left = out[..places].iter().filter(|m| m.vote >= 0).count();
    for m in out[..places].iter_mut().rev().filter(|m| !m.fought && !m.star && m.vote >= 0) {
        if left > KEPT && !s.marks.iter().any(|k| (k.saved || k.vote > 0 || k.name.is_some()) && k.is_of(m)) {
            (m.rest, m.small) = (!m.stopped && !m.early, m.stopped && !m.early);
            left -= 1;
        }
    }
    out.sort_by_key(|m| (m.missed, m.small, std::cmp::Reverse(m.score), m.start_ms));
    for m in out.iter_mut().filter(|m| m.small) {
        (m.score, m.great, m.star) = (m.score.min(STOPPED), false, false);
    }
    if let Some(m) = out.iter_mut().find(|m| !m.rest).filter(|m| m.score >= WORTH) {
        m.best = true;
    }
    // Last of all: listed and ranked as with it.
    for m in out.iter_mut().filter(|m| m.star) {
        m.star = !s.marks.iter().any(|k| k.no_star && k.is_of(m));
    }
    // Where the player wants it to start. Nothing above knows of it: which there are, their
    // order and names and every other one's start stay the same.
    let ends: Vec<i64> = out.iter().map(|m| m.end_ms).collect();
    for m in &mut out {
        if let Some(from) = s.marks.iter().find(|k| k.is_of(m)).and_then(|k| k.from_ms) {
            let film = footage.iter().find(|f| f.0 <= m.at_ms && m.at_ms < f.1).map_or(i64::MIN, |f| f.0);
            let before = ends.iter().copied().filter(|&e| e <= m.start_ms).max().unwrap_or(i64::MIN);
            m.start_ms = from.max(film).max(before).max(m.end_ms - CLIP_MAX_MS).min(m.at_ms);
        }
    }
    // A saved one that isn't found any more stays as it was saved.
    for k in s.marks.iter().filter(|k| k.saved && k.round < s.matches.len()) {
        if !out.iter().any(|m| k.is_of(m)) {
            let watch = footage.iter().any(|f| f.0 <= k.at_ms && k.at_ms < f.1);
            out.push(Moment { game: s.id.clone(), round: k.round, start_ms: k.from_ms.unwrap_or(k.start_ms), end_ms: k.end_ms, outro_ms: None, beside_ms: None, at_ms: k.at_ms, title: k.name.as_ref().unwrap_or(&k.title).clone(), detail: k.detail.clone(), facts: Facts::default(), sorts: k.sorts.clone(), score: 0, great: false, star: false, best: false, made_with: None, fought: true, stopped: false, small: false, missed: k.missed, early: false, rank: 0, rest: false, watch, saved: true, by_app: k.by_app, vote: k.vote, action: Vec::new(), rough: false });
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
    crate::action::wanted(s, &deeds(s, &s.matches[x.round], ended), x.looked())
}

/// What you did in a game, all of it, as the closer look knows it.
pub(crate) fn all_deeds(s: &Session) -> Vec<Deed> {
    s.ended_ms.map_or_else(Vec::new, |ended| s.matches.iter().flat_map(|m| deeds(s, m, ended)).collect())
}

fn deeds(s: &Session, m: &Match, ended: i64) -> Vec<Deed> {
    Round::of(m, ended, s.tournament, &Made { names: Default::default(), gadgets: Default::default() }).deeds()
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
    /// A steal of which the same is true, but earlier in the round. It counts as any
    /// cashout does, with one elim of yours too, and isn't half of it when you went down after
    /// (the owner, 26 December: one "i really like", one "a fine highlight", but first only
    /// without a greater one).
    early: bool,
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

/// When the red doors close after a round you passed or a game you won: from then on it's
/// the show, not the round.
fn doors(s: &Session, m: &Match) -> Option<i64> {
    let stage = s.stage.as_ref()?;
    let won = stage.winners.map(|w| w.0 - crate::action::DOORS_MS);
    let passed = stage.qualified.iter().map(|q| q.red_ms).find(|&t| t > m.started_ms && m.ended_ms.is_none_or(|e| t < e + 20_000));
    passed.or(won.filter(|&t| t > m.started_ms))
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
    /// The same, and to which team.
    fell: Vec<(i64, Option<String>)>,
    /// When you lost health.
    hurt: Vec<i64>,
    /// When the scoreboard was up.
    boards: Vec<i64>,
    /// Your team's elims, and on which team.
    ours: Vec<(i64, String)>,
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
    /// Your elims that broke off a steal, as far as they count.
    stops: Vec<i64>,
    /// Your team's cashouts that paid, from their start or steal on.
    held: Vec<(i64, i64)>,
    /// When your team started, stole, defended or got a cashout.
    cash_ms: Vec<i64>,
    /// When it stole one.
    steals: Vec<i64>,
    /// When one paid.
    paid_ms: Vec<i64>,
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

/// The same player going down again at once: one elim, read twice.
pub(crate) fn read_twice(t: i64, again: i64) -> bool {
    again - t <= SAME_MS
}

pub(crate) fn real_kill(k: &KillRec) -> bool {
    !k.revive && !k.team_wipe && !k.duplicate
}

pub(crate) fn is_own(team: &Option<String>) -> bool {
    team.as_deref() == Some(OWN_SLOT)
}

impl Round {
    fn of(m: &Match, game_ended: i64, tournament: bool, made: &Made) -> Round {
        let mates: Vec<&str> = m.lobby.mates().map(|p| p.name.as_str()).collect();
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
            if matches!(&did, Did::Elim(Enemy { name: Some(_), .. })) && acts.iter().any(|a| a.did == did && read_twice(a.t_ms, e.t_ms)) {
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
            // Not one a teammate starts while you lie on the floor.
            cash_ms: ours().filter(|o| o.kind != ObjectiveKind::CashoutStarted || !events.iter().any(|e| e.kind == EventKind::Death && e.t_ms < o.t_ms && o.t_ms - e.t_ms <= DOWN_MS)).map(|o| o.t_ms).collect(),
            steals: ours().filter(|o| o.kind == ObjectiveKind::CashoutStolen).map(|o| o.t_ms).collect(),
            paid_ms: ours().filter(|o| o.kind == ObjectiveKind::CashoutComplete).map(|o| o.t_ms).collect(),
            tournament,
            stops: Vec::new(),
            wipes: wipes(&kills, &acts),
            ours: kills.iter().filter(|k| real_kill(k) && is_own(&k.killer_team) && !is_own(&k.victim_team)).filter_map(|k| Some((k.t_ms, k.victim_team.clone()?))).collect(),
            acts,
            busy: events.iter().filter(|e| matches!(e.kind, EventKind::Elim | EventKind::Assist)).map(|e| e.t_ms).collect(),
            made: events.iter().filter(|e| e.kind == EventKind::Elim).filter_map(|e| Some((e.t_ms, *made.names.get(&e.id)?))).collect(),
            gadgets: events.iter().filter_map(|e| Some((e.t_ms, made.gadgets.get(&e.id)?.clone()))).collect(),
            saves: events.iter().filter(|e| e.kind == EventKind::Revive && kills.iter().any(|k| k.revive && k.made.as_deref() == Some(crate::madewith::DEFIB) && k.killer.is_some() && k.killer == me && k.victim.is_some() && k.victim == e.detail && (k.t_ms - e.t_ms).abs() <= SAME_MS)).map(|e| e.t_ms).collect(),
            raised: kills.iter().filter(|k| k.revive && k.victim.is_some() && k.victim == me).map(|k| k.t_ms).collect(),
            assists: events.iter().filter(|e| e.kind == EventKind::Assist).map(|e| e.t_ms).collect(),
            deaths: events.iter().filter(|e| e.kind == EventKind::Death).map(|e| e.t_ms).collect(),
            fell: events.iter().filter(|e| e.kind == EventKind::Death).map(|e| (e.t_ms, e.team.clone())).collect(),
            hurt: m.health.losses().filter(|l| l.1 >= crate::opening::HURT).map(|l| l.0).collect(),
            boards: m.scoreboards.iter().map(|b| b.t_ms).collect(),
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
                Did::Revive => What::Save,
                Did::Cash(c) if c.yours && c.kind == ObjectiveKind::CashoutStolen => What::Steal,
                _ => return None,
            };
            Some(Deed { t_ms: a.t_ms, seen_ms: a.t_ms, what, name: a.elim().and_then(|e| e.name.clone()), sure: a.did != Did::Revive || self.saves.contains(&a.t_ms) })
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

    /// Whether a cashout at `t`, after a fight since `first`, is long after the last of it: your
    /// elims and assists, enemy teams wiped, your revives, and every time you were hit.
    fn far(&self, first: i64, t: i64) -> bool {
        let revives = self.acts.iter().filter(|a| a.did == Did::Revive).map(|a| &a.t_ms);
        let fighting = self.busy.iter().chain(&self.hurt).chain(revives).copied().chain(self.wipes.iter().map(|w| w.t_ms));
        t - fighting.filter(|x| (first..t).contains(x)).max().unwrap_or(first) > QUIET_MS
    }

    /// When your team began the fight that won it the box it stole at `steal`: from its last
    /// elim before that back, on the same team and without a long gap.
    fn fought_for(&self, steal: i64) -> Option<i64> {
        let (last, team) = self.ours.iter().rfind(|e| e.0 <= steal && steal - e.0 <= LINK_MS)?;
        Some(self.ours.iter().rev().filter(|e| e.1 == *team && e.0 <= *last).fold(*last, |t, e| if t - e.0 <= TAIL_MS { e.0 } else { t }))
    }

    /// From when on a moment is shown: from where the video shows its fight `began`, or
    /// earlier than its start for a steal that decided the round, without a fight.
    fn run_up(&self, m: &Moment, footage: &[(i64, i64)], began: Option<i64>) -> i64 {
        let stolen = m.facts.cash.as_ref().is_some_and(|c| c.kind == ObjectiveKind::CashoutStolen && (c.won || c.through));
        let film = footage.iter().find(|f| f.0 <= m.at_ms && m.at_ms < f.1).map_or(m.start_ms, |f| f.0);
        // The fight that won the box is part of the steal.
        let steal = self.acts.iter().find(|a| a.t_ms >= m.at_ms && a.t_ms <= m.end_ms && a.cash().is_some_and(|c| c.kind == ObjectiveKind::CashoutStolen));
        let won = steal.and_then(|a| self.fought_for(a.t_ms)).map_or(i64::MAX, |t| t - LEAD_HELP_MS);
        if let (Some(from), true) = (began, m.facts.elims > 0) {
            // The seconds a steal just before it takes are part of it. So is how you came to
            // be the last one alive.
            let steal = self.acts.iter().filter(|a| a.cash().is_some_and(|c| c.yours && c.kind == ObjectiveKind::CashoutStolen)).map(|a| a.t_ms - STEAL_MS);
            let alone = self.alone.iter().filter(|a| a.0 < m.at_ms && m.at_ms <= a.1).map(|a| a.0 - LEAD_HELP_MS);
            let with = steal.chain(alone).filter(|&t| t < from && t >= from - SAME_MS - LEAD_HELP_MS && t >= m.start_ms).min();
            return with.unwrap_or(from).min(won).max(self.span.0).max(film).max(m.end_ms - CLIP_MAX_MS);
        }
        if m.facts.elims > 0 || !stolen {
            return won.max(self.span.0).max(film).max(m.end_ms - CLIP_MAX_MS).min(m.start_ms);
        }
        let died = self.deaths.iter().copied().filter(|&d| d < m.at_ms).max().unwrap_or(i64::MIN);
        (m.at_ms - RUN_UP_MS).max(self.span.0).max(film).max(died).min(m.start_ms)
    }

    /// The moment a fight is, and its `rank`. A steal that decided the round early leaves
    /// that alone, and whether it is gold.
    fn ranked(&self, fight: &[Act], footage: &[(i64, i64)]) -> Option<Moment> {
        let x = self.moment(fight, footage)?;
        if !x.early {
            return Some(Moment { rank: if x.small { i64::MIN } else { x.score }, ..x });
        }
        let mut plain = fight.to_vec();
        for a in &mut plain {
            if let Did::Cash(c) = &mut a.did {
                c.early = false;
            }
        }
        let (rank, fought, star) = self.moment(&plain, footage).filter(|p| !p.small).map_or((i64::MIN, false, false), |p| (p.score, p.fought, p.star));
        Some(Moment { rank, fought, star, ..x })
    }

    /// What the cashout adds to a fight for a gold star, and whether going down
    /// takes nothing from it: it was for the cashout.
    fn gold(&self, elims: &[(i64, &Enemy)], cash: Option<(i64, &Cash)>, held: bool, went_down: bool) -> (i64, bool) {
        let Some((t, c)) = cash else { return (if held { HELD } else { 0 }, false) };
        // Yours while it still counted down.
        let during = elims.iter().any(|e| e.0 >= t - SAME_MS && c.paid_ms.is_none_or(|p| e.0 <= p));
        if c.kind == ObjectiveKind::CashoutDefended && during {
            return (GOLD_DEFENDED, false);
        }
        let stolen = c.kind == ObjectiveKind::CashoutStolen;
        if stolen && !c.yours && c.decided == Some(Decided::Won) && self.tournament && !went_down && elims.len() >= FIGHT_ELIMS && during {
            return (GOLD_GUARDED, false);
        }
        // You made room for a teammate's, and were still up when it was theirs.
        let room = elims.iter().map(|e| e.0).filter(|&e| e <= t && t - e <= GOLD_ROOM_MS).max().is_some_and(|e| !self.deaths.iter().any(|&d| d > e && d <= t));
        let most = if c.yours { GOLD_LATE_OWN } else { GOLD_LATE };
        let left = c.paid_ms.map(|p| p - t).filter(|&p| p > 0 && stolen && (c.yours || room));
        let late = left.map_or(0, |p| most * (GOLD_EARLY_MS - p).clamp(0, GOLD_EARLY_MS - GOLD_LATE_MS) / (GOLD_EARLY_MS - GOLD_LATE_MS));
        let stood = late > 0 || stolen && room;
        (late.max(if went_down && !stood { 0 } else { GOLD_CASH }), stood)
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
        let settled = fight.last()?.t_ms;
        let went_down = self.deaths.iter().any(|&d| d >= last - 1_000 && d <= settled + AFTER_MS);
        // A teammate's is no play of yours when you were down.
        let early = |c: &Cash| c.early && (c.yours || !went_down);
        // You were in the thick of it: what you did around it, elims aside.
        let help = |c: (i64, &Cash)| self.helped(c.0 - LINK_MS, c.0 + LINK_MS);
        let cash = decider.or_else(|| cashouts().find(|&c| c.0 >= first - SAME_MS && (early(c.1) || n + help(c) + usize::from(c.1.yours) >= FIGHT_ELIMS)));
        let early = decider.is_none() && cashouts().any(|c| early(c.1) && c.0 >= first - SAME_MS);
        let helped = cash.map_or(0, help);
        if n == 0 && helped == 0 && !decider?.1.yours {
            return None;
        }
        // Down right after: your team's end of it is shown, not their next one.
        let fell = self.deaths.iter().copied().find(|&d| d >= settled - 1_000 && d <= settled + TAIL_MS);
        // Your team finishes a team off: part of it when it comes soon, or when you
        // helped (12 s of walking around until then: Bernal 2026-12-05, 32:22).
        let until = fell.map_or(settled + TAIL_MS, |d| d + WATCH_MS);
        let yours = |t: i64| t <= until || self.assists.iter().any(|a| (a - t).abs() <= SAME_MS);
        let wipes: Vec<&Wipe> = self.wipes.iter().filter(|w| w.t_ms >= first - SAME_MS && w.t_ms <= last + LINK_MS && yours(w.t_ms) && elims.iter().any(|e| e.1.team.as_ref() == Some(&w.team))).collect();
        let stomp = wipes.iter().find_map(|w| Some((w.took?, self.stomp(w, &elims)?)));
        // The gadgets in it, and those elims that came with one of an elim before.
        let gadgets: Vec<&(i64, Gadget)> = self.gadgets.iter().filter(|g| elims.iter().any(|e| e.0 == g.0)).collect();
        let same_use = (1..gadgets.len()).filter(|&i| gadgets[i].1.again && gadgets[..i].iter().any(|g| g.1.kind == gadgets[i].1.kind)).count();
        // One thrown well needs no second elim, but you to be there.
        let throw = gadgets.iter().any(|g| g.1.thrown) && !went_down && !self.lying(last);
        let stopped = elims.iter().any(|e| self.stops.contains(&e.0));
        let small = n < FIGHT_ELIMS && cash.is_none() && stomp.is_none() && !throw;
        if small && !stopped {
            return None;
        }
        let held = cash.is_none() && self.held.iter().any(|h| h.0 <= first && last <= h.1);

        // Won as the last one alive. A teammate down in the very same picture:
        // which came first isn't known (a known order is a millisecond apart).
        let alone_at = |t: i64| self.alone.iter().find(|a| t > a.0 && t <= a.1);
        let clutch: Vec<_> = elims.iter().filter(|e| alone_at(e.0).is_some()).collect();
        let clutch_points = if n < 2 || clutch.is_empty() { 0 } else { 30 };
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
        let share = if went_down && decider.is_none() && !early { 2 } else { 1 };
        let score = ((score + close_call + GADGET * (gadgets.len() - same_use) as i64) * FADE_MS + QUICK * quick) / share / FADE_MS;
        let great = score >= GREAT;
        let fought = decider.is_some() || cash.is_some_and(|(_, c)| c.yours && c.kind == ObjectiveKind::CashoutStolen) || elims.windows(2).any(|w| w[1].0 - w[0].0 <= FOUGHT_MS);
        // What makes a star: without the gadgets (one grenade that hit is good, not
        // one of the few), and quick elims alone don't do it either.
        let whole = stomp.filter(|_| !solo).map_or(0, |s| if n < FIGHT_ELIMS { STOMP_ONE } else { STOMP * s.1 as i64 });
        let won_by = 10 + clutch_points + if solo { 30 } else { 0 } + whole + HELP * helped as i64 + SAME_USE * same_use as i64;
        let (paid_off, stood) = self.gold(&elims, cash, held, went_down);
        let star = (won_by * FADE_MS + QUICK_STAR * quick) / if went_down && !stood { 2 } else { 1 } / FADE_MS + paid_off >= STAR;

        // The clip: from before the trouble began to where it is settled.
        let trouble = self.downs.iter().flatten().map(|d| d.0).filter(|&t| t < first && first - t <= BUILD_UP_MS).min();
        // An assist of yours just before it is where the fight began.
        let before = self.acts.iter().map(|a| a.t_ms).filter(|&t| t < first).max().unwrap_or(i64::MIN);
        let helped_first = self.assists.iter().copied().filter(|&t| n > 0 && t < first && first - t <= BUILD_UP_MS && t > before).min();
        let paid = |t: i64| self.paid_ms.iter().any(|&p| (p - t).abs() <= BARS_MS);
        // Without somebody got back up long after it, unless you were the last one alive:
        // then it is how that ends.
        // With the first cashout that paid after it, not the next one too.
        let first_paid = fight.iter().map(|a| a.t_ms).find(|&t| t >= last && paid(t) && decider.is_none());
        // Only up to a cashout long after it either, unless that won the game.
        let another = |a: &&Act| n > 0 && a.t_ms > last && a.cash().is_some_and(|c| c.decided != Some(Decided::Won)) && self.far(first, a.t_ms);
        let another = fight.iter().find(another).map_or(i64::MAX, |a| a.t_ms);
        let shown = || fight.iter().filter(|a| a.t_ms < another);
        let fought_to = shown().filter(|a| a.did != Did::Revive).map(|a| a.t_ms).max().unwrap_or(settled);
        let shown_to = shown().map(|a| a.t_ms).filter(|&t| (clutch_points > 0 || t <= fought_to + UP_MS) && first_paid.is_none_or(|p| t <= p)).max().unwrap_or(settled);
        // The last there is to see of it: what you did, a team that's out, what decided the round.
        let wiped = wipes.iter().map(|w| w.t_ms).max().unwrap_or(last);
        let mine = shown().filter(|a| a.t_ms <= shown_to && (a.elim().is_some() || a.cash().is_some_and(|c| c.yours))).map(|a| a.t_ms).max().unwrap_or(last).max(wiped);
        let done = if n == 0 { shown_to.max(wiped) } else { shown().filter(|a| a.t_ms <= shown_to && a.cash().is_some_and(|c| c.decided.is_some() || a.t_ms - mine <= WAIT_MS || n <= FIGHT_ELIMS && stomp.is_none() && clutch_points == 0 && cash.is_some_and(|x| x.0 == a.t_ms))).map(|a| a.t_ms).fold(mine, i64::max) };
        // Only what the clip shows is said of it.
        let revived = revives.iter().filter(|&&t| (t > first || n == 0) && t <= shown_to).count();
        // What came of the cashout, where a clip has the room for it.
        let won = decider.is_some_and(|c| c.1.decided == Some(Decided::Won));
        // A win that is paid long after the last of it isn't waited for (the owner, 29 December,
        // on 28 s: "the cashout finishes so far after everything else happens").
        // One stray hit just before it is no fight, being shot down to a few points is.
        let still = |p: i64| self.busy.iter().chain(&revives).copied().chain(self.wipes.iter().map(|w| w.t_ms)).any(|t| (p - QUIET_MS..p).contains(&t)) || self.health.lost(p - QUIET_MS, p) >= STILL_FIGHTING;
        let late = |p: i64| p - done > QUIET_MS && !still(p);
        let waits = won && decider.and_then(|c| c.1.paid_ms).is_some_and(late);
        let result = decider.filter(|c| won && !waits || !won && c.0 <= shown_to).and_then(|c| if won { c.1.paid_ms } else { Some(self.over_ms) });
        let begun = fight.iter().find_map(|a| a.cash().filter(|c| a.t_ms < first && c.kind == ObjectiveKind::CashoutStolen).map(|_| a.t_ms - STEAL_MS)).unwrap_or(first);
        let begun = helped_first.map_or(begun, |t| t.min(begun));
        let begun = if gadgets.first().is_some_and(|g| g.0 == first && g.1.thrown) { begun.min(first - LEAD_THROW_MS) } else { begun };
        let from = trouble.map_or(begun - LEAD_IN_MS, |t| (t - LEAD_DOWN_MS).min(begun - LEAD_IN_MS));
        let result = result.filter(|&t| t > done && t + TAIL_END_MS - (begun - LEAD_IN_MS) <= CLIP_MAX_MS);
        let done = result.unwrap_or(done);
        // A cashout that comes soon is what it led to.
        let mut paid_off = done;
        while !paid(paid_off) && let Some(&t) = self.cash_ms.iter().find(|&&t| t > paid_off).filter(|&&t| t <= paid_off + if n == 0 || paid_off != mine || self.steals.contains(&paid_off) { SOON_MS } else { WAIT_MS } && t + TAIL_END_MS - from <= CLIP_MAX_MS && (n == 0 || self.cash_ms.contains(&paid_off) || !self.far(first, t))) {
            paid_off = t;
        }
        // Down to a team you fought in it, that is, and soon after the last of the fighting:
        // to another one is another fight.
        let theirs = |team: &Option<String>| n == 0 || team.is_none() || elims.iter().any(|e| e.1.team == *team);
        let fighting = |to: i64| wipes.iter().map(|w| w.t_ms).chain(self.busy.iter().copied()).filter(|&t| t <= to).fold(fought_to, i64::max);
        let down = |to: i64| self.fell.iter().filter(|d| theirs(&d.1)).map(|d| d.0).find(|&d| d >= shown_to - 1_000 && d <= to.min(fighting(d) + TAIL_MS));
        // On while you still do something, until you go down or the next fight.
        let on_from = |done: i64| {
            let mut on = done;
            while let Some(&t) = self.busy.iter().find(|&&t| t > on && t <= on + TAIL_MS && down(t).is_none()) {
                on = t;
            }
            on
        };
        let tail = |t: i64| if paid(t) { SCOTTY_MS } else if self.steals.contains(&t) || t > last && revives.contains(&t) { TAIL_DONE_MS } else { TAIL_END_MS };
        // Where the clip ends; `by_hand`: with a look at somebody you get back up without the defibrillator.
        let ending = |done: i64, paid_off: i64, by_hand: bool| {
            let (on, next) = (on_from(done), self.acts.iter().map(|a| a.t_ms).find(|&t| t > settled).map_or(i64::MAX, |t| (t - LEAD_IN_MS).max(done).max(paid_off)));
            let all = paid_off.max(on);
            let end = if waits || n == 0 && result.is_some() {
                all + AFTER_WIN_MS
            } else if n > 0 && !won && self.over_ms >= all - 1_000 && self.over_ms <= all + TAIL_MS {
                // The round is over: its result comes up, and that is the end of it.
                self.over_ms + TAIL_DONE_MS
            } else {
                // Then somebody is got back up: a look at that, no more.
                // One with the defibrillator is over at once: that one whole.
                let up = revives.iter().find(|&&t| n > 0 && t > on && t <= shown_to.min(on + UP_SOON_MS)).map_or(0, |&t| if self.saves.contains(&t) { t + TAIL_DONE_MS } else if by_hand { (t - UP_LEFT_MS).min(on + UP_PART_MS) } else { 0 });
                down(on + TAIL_MS).map_or((on + tail(on)).max(up), |d| d.max(done) + TAIL_DONE_MS).max(paid_off + tail(paid_off))
            };
            // Every elim it shows is heard to its end.
            let mut end = end.min(next);
            for a in self.acts.iter().filter(|a| a.elim().is_some() && a.t_ms >= first) {
                if a.t_ms <= end {
                    end = end.max(a.t_ms + TAIL_END_MS);
                }
            }
            let shot = self.acts.iter().rfind(|a| a.elim().is_some() && a.t_ms <= end).map_or(0, |a| a.t_ms);
            self.boards.iter().find(|&&b| b >= all.max(shot) + BOARD_AFTER_MS).map_or(end, |&b| end.min((b - BOARD_BEFORE_MS).max(b.min(shot + TAIL_LEAST_MS))))
        };
        let end = ending(done, paid_off, true);
        // With the winners' celebration behind it nothing may be cut in the middle: it ends before
        // you get somebody up by hand, and before a steal that is the last of it. That one only
        // where the fight would be one without it, and it didn't decide the round; and not where
        // the name is about it, which `find` knows (the owner, 1 January: "for hand revives and
        // steals that happen at the end of a highlight. not for highlights whos entire point is the steal").
        let heard = |t: i64| t + if paid(t) { SCOTTY_MS } else { TAIL_LEAST_MS };
        let (outro, done_with) = (ending(done, paid_off, false), paid_off.max(on_from(done)));
        let outro = revives.iter().find(|&&t| t > outro && !self.saves.contains(&t)).map_or(outro, |&t| outro.min((t - UP_TAKES_MS).max(heard(done_with))));
        let stolen = done_with;
        let before = self.cash_ms.iter().copied().filter(|t| (first..stolen).contains(t)).fold(last.max(wiped), i64::max);
        let beside = self.steals.contains(&stolen) && before < stolen && (n >= FIGHT_ELIMS || stomp.is_some()) && !cashouts().any(|c| c.0 == stolen && (c.1.decided.is_some() || c.1.early)) && !self.saves.iter().any(|t| (stolen..end).contains(t));
        // Not even your hand on the box, as long as what came before is heard to its end.
        let beside = beside.then(|| ending(before, before, false).min((stolen - STEAL_MS).max(heard(before))));
        let start_ms = from.max(self.span.0);
        let end_ms = end.min(self.span.1).min(start_ms.max(paid_off + TAIL_END_MS - CLIP_MAX_MS) + CLIP_MAX_MS);
        let start_ms = start_ms.max(end_ms - CLIP_MAX_MS);
        // Watchable when the fight itself is on film; its edges may be cut.
        let film = footage.iter().find(|f| f.0 <= first - SAME_MS && f.1 >= last);
        let (start_ms, end_ms) = film.map_or((start_ms, end_ms), |f| (start_ms.max(f.0), end_ms.min(f.1)));
        let (outro_ms, beside_ms) = (Some(outro).filter(|&t| t < end_ms), beside.filter(|&t| t < end_ms));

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
            // Only one the clip shows.
            cash: cash.filter(|c| n == 0 || c.0 <= shown_to.max(paid_off)).map(|(t, c)| Cashed {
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
            missed: None,
            payback: vec![],
            brother: false,
            slammed: elims.iter().any(|e| with(e.0) == Some("Charge 'N' Slam")),
            carried: 2 * n > self.ours.iter().filter(|o| (first - SAME_MS..=last + SAME_MS).contains(&o.0)).count(),
            with: first_with.filter(|w| elims.iter().all(|e| with(e.0) == Some(w))).map(String::from),
        };
        Some(Moment { game: String::new(), round: 0, start_ms, end_ms, outro_ms, beside_ms, at_ms: first, title: String::new(), detail: String::new(), facts, sorts: vec![], score, great, star, best: false, made_with: None, fought, stopped, small, missed: false, early, rank: 0, rest: false, watch: film.is_some(), saved: false, by_app: false, vote: 0, action: vec![], rough: false })
    }
}

/// Your team's, and surely read.
fn ours(o: &Objective) -> bool {
    o.sure && matches!(o.who, Who::You | Who::Teammate | Who::Team)
}

/// Your team's cashouts, as far as surely read. A steal that was lost again came
/// to nothing. In the last minute only one that decided the round counts: it
/// wasn't worth it when you were knocked out anyway, or would have gone through
/// without it. A steal that decided it before that is `early`.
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
        let early = o.kind == ObjectiveKind::CashoutStolen && !late && paid && decided.is_some();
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
        out.push(Act { t_ms: o.t_ms, did: Did::Cash(Cash { kind: o.kind, yours: o.who == Who::You, decided, early, paid_ms: o.paid_ms, amount: payout.and_then(|p| p.cash) }) });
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

/// When in this time a teammate went down and when you got the enemy who had done it, each
/// with that teammate's name.
/// Only by their two lines in the feed, in that order, both names surely read, your elim's own
/// event with it. Nobody else got that one in between: then it was their payback. Whether you
/// were on that enemy before, only the video shows (`crate::opening::Payback`).
pub(crate) fn paybacks(m: &Match, from: i64, to: i64) -> Vec<((i64, i64), String)> {
    let mates: Vec<&str> = m.lobby.mates().map(|p| p.name.as_str()).collect();
    let mut kills: Vec<&KillRec> = m.kills.iter().filter(|k| real_kill(k) && (from..=to).contains(&k.t_ms)).collect();
    kills.sort_by_key(|k| k.t_ms);
    let fell = kills.iter().filter(|k| k.victim.as_deref().is_some_and(|v| mates.contains(&v)) && k.killer_team.is_some() && !is_own(&k.killer_team) && surely(m, k, 0) && surely(m, k, 1));
    fell.filter_map(|d| {
        // In one picture the feed's order is a millisecond; the same time: not known.
        let k = kills.iter().find(|k| k.t_ms > d.t_ms && k.victim == d.killer)?;
        let yours = k.killer.as_deref() == Some(m.lobby.me()) && k.victim_team == d.killer_team && surely(m, k, 1);
        let counted = || m.events.iter().any(|e| e.kind == EventKind::Elim && counted(e) && e.detail == k.victim && (e.t_ms - k.t_ms).abs() <= SAME_MS);
        (k.t_ms - d.t_ms <= AVENGED_MS && yours && counted()).then(|| ((d.t_ms, k.t_ms), d.victim.clone().unwrap_or_default()))
    })
    .collect()
}

/// A steal of your own that just failed, and is a good clip too.
#[derive(Debug, Clone, PartialEq)]
struct Miss {
    round: usize,
    /// The first you did in that fight, or your hand on the box.
    first_ms: i64,
    /// The try was off.
    to_ms: i64,
    paid_ms: i64,
    down: bool,
}

/// Whose the cashout you tried to steal is later on: whose it was while you were at it, as the
/// money list showed, and whoever stole it from them since. None: it didn't show, or two at once.
fn holder(m: &Match, t: &crate::ownsteal::OwnTry, later: i64) -> Option<String> {
    let at: Vec<_> = m.steals.iter().filter(|x| x.from_ms < t.to_ms && x.to_ms > t.from_ms).collect();
    let first = at.first().filter(|a| at.iter().all(|x| x.team == a.team))?;
    let stolen = m.steals.iter().filter(|x| x.from_ms >= first.from_ms && x.to_ms <= later && x.end == crate::cashbars::End::Stolen);
    stolen.fold(Some(first.team.clone()), |has, x| if has.as_ref() == Some(&x.team) { x.by.clone() } else { has })
}

/// Not every steal that fails (the owner, 29 December: "it should be a good clip on top of
/// that"). It got close, you took somebody out or had hurt somebody who went down, right around
/// it, and it was the last chance: another team is paid for that very cashout soon after, or the
/// round is over then. Two can run at a time, and a payout of the other one ends nothing.
fn misses(s: &Session) -> Vec<Miss> {
    let near: Vec<_> = s.own_tries.iter().filter(|t| t.full >= NEAR).collect();
    let last = near.iter().filter(|t| !near.iter().any(|x| x.from_ms > t.to_ms && x.from_ms - t.to_ms < AGAIN_MS));
    last.filter_map(|t| {
        let (round, m) = s.matches.iter().enumerate().find(|(_, m)| m.started_ms <= t.to_ms && m.ended_ms.is_none_or(|e| t.to_ms <= e + END_READ_MS))?;
        let events = || m.events.iter().filter(|e| counted(e)).map(|e| (e.kind, e.t_ms, &e.team));
        let fought = events().filter(|e| matches!(e.0, EventKind::Elim | EventKind::Assist) && !is_own(e.2) && MISS_FIGHT_MS.contains(&(e.1 - t.to_ms))).map(|e| e.1).min()?;
        // Quick Cash never has more than one.
        let over = s.mode.as_deref() == Some("Quick Cash") || m.ended_ms.is_some_and(|e| e - t.to_ms <= *MISS_PAID_MS.end());
        let paid = |o: &&Objective| o.kind == ObjectiveKind::CashoutComplete && o.team.is_some() && !is_own(&o.team) && MISS_PAID_MS.contains(&(o.t_ms - t.to_ms)) && (over || holder(m, t, o.t_ms) == o.team);
        let paid_ms = m.objectives.iter().find(paid)?.t_ms;
        let yours = |o: &Objective| is_own(&o.team) && matches!(o.kind, ObjectiveKind::CashoutStolen | ObjectiveKind::CashoutComplete) && MISS_OURS_MS.contains(&(o.t_ms - t.to_ms));
        let down = events().any(|e| e.0 == EventKind::Death && MISS_DOWN_MS.contains(&(e.1 - t.to_ms)));
        (!m.objectives.iter().any(yours)).then_some(Miss { round, first_ms: fought.min(t.from_ms), to_ms: t.to_ms, paid_ms, down })
    })
    .collect()
}

impl Miss {
    fn shown_to_ms(&self) -> i64 {
        if self.paid_ms - self.to_ms <= MISS_WAIT_MS { (self.to_ms + MISS_TAIL_MS).max(self.paid_ms + TAIL_DONE_MS) } else { self.to_ms + MISS_TAIL_MS }
    }

    /// One of its own, behind all the others of its game (`Moment::small`). The montage takes
    /// nothing of it: nothing came of it.
    fn moment(&self, s: &Session, footage: &[(i64, i64)], others: &[Moment]) -> Moment {
        let m = &s.matches[self.round];
        let to = self.shown_to_ms();
        let film = footage.iter().find(|f| f.0 <= self.first_ms && f.1 >= self.to_ms);
        let before = others.iter().map(|o| o.end_ms).filter(|&e| e <= self.first_ms).max().unwrap_or(i64::MIN);
        let start_ms = (self.first_ms - LEAD_IN_MS).max(before).max(m.started_ms).max(film.map_or(i64::MIN, |f| f.0));
        let mut elims: Vec<i64> = m.events.iter().filter(|e| counted(e) && e.kind == EventKind::Elim && !is_own(&e.team) && (self.first_ms..=to).contains(&e.t_ms)).map(|e| e.t_ms).collect();
        elims.sort_unstable();
        let facts = Facts { elims: elims.len(), over_ms: elims.last().zip(elims.first()).map_or(0, |(b, a)| b - a), missed: Some(self.down), went_down: self.down, tournament: s.tournament, ..Default::default() };
        let end_ms = to.min(film.map_or(i64::MAX, |f| f.1));
        Moment { game: s.id.clone(), round: self.round, start_ms, end_ms, outro_ms: None, beside_ms: None, at_ms: elims.first().copied().unwrap_or(self.first_ms), title: String::new(), detail: String::new(), facts, sorts: vec![], score: STOPPED, great: false, star: false, best: false, made_with: None, fought: true, stopped: false, small: true, missed: true, early: false, rank: i64::MIN, rest: false, watch: film.is_some(), saved: false, by_app: false, vote: 0, action: vec![], rough: false }
    }
}

/// Whether the killer (0) or the victim (1) of a line is surely who it says: one of its reads is
/// that name and nobody else's, and nobody in the round has a name much like it.
fn surely(m: &Match, k: &KillRec, side: usize) -> bool {
    let (who, raw) = [(&k.killer, &k.killer_raw), (&k.victim, &k.victim_raw)][side];
    let Some(who) = who else { return false };
    let others: Vec<&str> = m.lobby.players.iter().map(|p| p.name.as_str()).filter(|n| n != who).collect();
    let is = |r: &str| {
        let like = name_similarity(r, who);
        like >= READS_AS && others.iter().all(|o| name_similarity(r, o) < like)
    };
    others.iter().all(|o| name_similarity(o, who) < ALIKE) && std::iter::once(raw).chain(k.reads.iter().map(|r| &r[side])).any(|r| is(r))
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

    /// The same, once the video was looked at: you were on them before Ann went down.
    fn seen() -> Session {
        let mut s = bernal();
        s.paybacks = paybacks(&s.matches[0], 0, 900_000).into_iter().map(|p| crate::opening::Payback::new(p.0, false)).collect();
        s
    }

    #[test]
    fn last_one_alive_against_a_whole_team() {
        let s = bernal();
        assert_eq!(best(&s), ("Solo team wipe as the last one alive, 3 elims in 7 seconds, 2 revives".into(), 94));
        // From before the first teammate went down to partly through the first revive. Both count.
        let v = find(&s, &FILM);
        assert_eq!((v.len(), v[0].start_ms, v[0].end_ms, v[0].at_ms), (1, 91_000, 108_500, 99_000));
    }

    /// Galaxy Estates 2026-12-24, 11:45 PM: a teammate goes down, 2 s later you get the one who did it.
    #[test]
    fn the_one_who_took_a_teammate_down() {
        let after = |t: i64| {
            let mut s = game();
            elim(&mut s, 98_000, "O1");
            row(&mut s, 100_000, "P1", "Ann");
            elim(&mut s, 100_000 + t, "P1");
            s
        };
        // As if the video showed that you began on them after it.
        let is = |s: &Session| {
            let mut s = s.clone();
            s.paybacks = paybacks(&s.matches[0], 0, 900_000).into_iter().map(|p| crate::opening::Payback::new(p.0, true)).collect();
            find(&s, &FILM)[0].facts.payback.first().cloned()
        };
        assert_eq!([1, 2_000, 10_400, 11_100].map(|t| is(&after(t))), [Some("Ann".to_string()), Some("Ann".into()), Some("Ann".into()), None]);
        let s = after(2_000);
        let with = |change: fn(&mut Session)| {
            let mut s = s.clone();
            change(&mut s);
            is(&s)
        };
        assert_eq!(with(|s| s.matches[0].kills[1].t_ms = 102_000), None, "in one picture, in no known order");
        assert_eq!(with(|s| s.matches[0].kills[1].t_ms = 102_001), None, "you got them first");
        assert_eq!(with(|s| s.matches[0].kills[1].killer = Some("P2".into())), None, "another one did it");
        assert_eq!(with(|s| s.matches[0].kills[1].killer_team = Some("orange".into())), None, "the colours don't agree");
        assert_eq!(with(|s| s.matches[0].kills[1].killer_raw = "P".into()), None, "not surely read");
        assert_eq!(with(|s| s.matches[0].kills[1].killer_team = Some(OWN_SLOT.into())), None, "a teammate's own fire");
        assert_eq!(with(|s| s.matches[0].kills[1].victim = Some("Me".into())), None, "that was you, no teammate");
        assert_eq!(with(|s| s.matches[0].kills[1].revive = true), None);
        assert_eq!(with(|s| row(s, 101_000, "Bob", "P1")), None, "Bob had got that one");
        assert_eq!(with(|s| s.matches[0].kills[2].killer = Some("Bob".into())), None, "Bob's line");
        // Two whose names are much alike: it could have been either.
        assert_eq!(
            with(|s| {
                for (i, name) in [(3, "Wanderer1"), (4, "Wanderer2")] {
                    s.matches[0].lobby.players[i].name = name.into();
                }
                for k in 1..3 {
                    let k = &mut s.matches[0].kills[k];
                    let side = if k.killer.as_deref() == Some("P1") { (&mut k.killer, &mut k.killer_raw) } else { (&mut k.victim, &mut k.victim_raw) };
                    (*side.0, *side.1) = (Some("Wanderer1".into()), "Wanderer1".into());
                }
                s.matches[0].events[1].detail = Some("Wanderer1".into());
            }),
            None
        );
        // Only where the clip shows both, and it changes nothing but the end of the line.
        assert_eq!([100_000, 100_001].map(|from| paybacks(&s.matches[0], from, 102_000)), [vec![((100_000, 102_000), "Ann".to_string())], vec![]]);
        // Not looked at yet, or on them before it: nothing is said.
        let mut early = s.clone();
        early.paybacks = vec![crate::opening::Payback::new((100_000, 102_000), false)];
        assert!([&s, &early].iter().all(|s| find(s, &FILM)[0].facts.payback.is_empty()));
        let mut proven = s.clone();
        proven.paybacks = vec![crate::opening::Payback::new((100_000, 102_000), true)];
        let (was, now) = (find(&s, &FILM), find(&proven, &FILM));
        assert!(now[0].detail.ends_with(", payback for Ann") && !was[0].detail.contains("payback"), "{}", now[0].detail);
        let mut same = now.clone();
        for (x, w) in same.iter_mut().zip(&was) {
            (x.detail, x.facts.payback) = (w.detail.clone(), vec![]);
        }
        assert_eq!(same, was, "the name, the cut, the score, the star, the order");
    }

    /// Fortune Stadium 2026-12-27, 7:07 PM: an elim, then half the ring, and it is paid a second later.
    #[test]
    fn a_steal_that_just_fails() {
        use crate::ownsteal::OwnTry;
        let paid = |s: &mut Session, t: i64, team: &str| s.matches[0].objectives.push(serde_json::from_value(serde_json::json!({ "t_ms": t, "kind": "cashout_complete", "who": if team == OWN_SLOT { "team" } else { "enemy" }, "team": team, "sure": true })).unwrap());
        // The money list, while you were at it: whose it was.
        let bar = |team: &str, to_ms: i64| crate::cashbars::Try { team: team.into(), from_ms: to_ms - 3_300, to_ms, end: crate::cashbars::End::Stopped, reds: 3, ..Default::default() };
        let mut s = game();
        elim(&mut s, 94_100, "P1");
        s.matches[0].steals = vec![bar("pink", 100_100)];
        s.own_tries = vec![OwnTry { from_ms: 96_700, to_ms: 100_000, full: 51 }];
        assert!(find(&s, &FILM).is_empty(), "nobody was paid: they could still get it");
        paid(&mut s, 101_100, "pink");
        let all = find(&s, &FILM);
        assert_eq!(all.iter().map(|m| (m.start_ms, m.end_ms, m.at_ms, m.great || m.star || m.best, m.facts.line())).collect::<Vec<_>>(), [(89_100, 103_000, 94_100, false, "1 elim, your steal just missed".into())]);
        let with = |change: &dyn Fn(&mut Session)| {
            let mut s = s.clone();
            change(&mut s);
            find(&s, &FILM).len()
        };
        assert_eq!(with(&|s| s.own_tries[0].full = 39), 0, "not close");
        assert_eq!(with(&|s| s.matches[0].events[0].t_ms = 89_000), 0, "no fight round it");
        assert_eq!(with(&|s| s.matches[0].events[0].kind = EventKind::Assist), 1, "somebody you had hurt");
        assert_eq!(with(&|s| paid(s, 116_000, OWN_SLOT)), 0, "your team got it after all");
        assert_eq!(with(&|s| s.matches[0].objectives[0].t_ms = 111_000), 0, "time enough for another try");
        assert_eq!(with(&|s| {
            s.own_tries.push(OwnTry { from_ms: 101_000, to_ms: 103_000, full: 45 });
            s.matches[0].steals.push(bar("pink", 103_100));
            s.matches[0].objectives[0].t_ms = 104_000;
        }), 1, "two tries, one story");
        // Two cashouts can run at a time: only the payout of that very one ends it, or the round's end.
        assert_eq!(with(&|s| s.matches[0].objectives[0].team = Some("orange".into())), 0, "the other one was paid");
        assert_eq!(with(&|s| s.matches[0].steals.clear()), 0, "which one it was isn't known");
        assert_eq!(with(&|s| s.matches[0].steals.push(bar("orange", 100_000))), 0, "nor here");
        assert_eq!(with(&|s| { s.matches[0].steals.clear(); s.mode = Some("Quick Cash".into()); }), 1, "there is only one");
        assert_eq!(with(&|s| { s.matches[0].steals.clear(); s.matches[0].ended_ms = Some(108_000); }), 1, "the round is over");
        let taken = crate::cashbars::Try { by: Some("orange".into()), end: crate::cashbars::End::Stolen, ..bar("pink", 104_000) };
        for (team, n) in [("orange", 1), ("pink", 0)] {
            assert_eq!(with(&|s| {
                s.matches[0].steals.push(taken.clone());
                (s.matches[0].objectives[0].t_ms, s.matches[0].objectives[0].team) = (106_000, Some(team.into()));
            }), n, "{team}: stolen from them by another one before it paid");
        }
        // Fights enough for all the places: they stay what they were, and it comes on top, last.
        let mut full = fights(MAX_PER_GAME as i64);
        let at = 90_000 + 80_000;
        elim(&mut full, at, "P1");
        let was = find(&full, &FILM);
        assert_eq!(was.len(), MAX_PER_GAME);
        full.matches[0].steals = vec![bar("pink", at + 5_100)];
        full.own_tries = vec![OwnTry { from_ms: at + 2_000, to_ms: at + 5_000, full: 86 }];
        paid(&mut full, at + 12_000, "pink");
        let now = find(&full, &FILM);
        assert_eq!((now.len(), &now[..was.len()]), (was.len() + 1, &was[..]));
        // One a highlight shows, or shows a part of, changes nothing.
        let mut own = game();
        ["P1", "P2"].iter().zip([91_000, 95_000]).for_each(|(p, t)| drop(elim(&mut own, t, p)));
        paid(&mut own, 98_000, "pink");
        own.matches[0].steals = vec![bar("pink", 98_000)];
        let plain = find(&own, &FILM);
        for to_ms in [97_000, 99_000] {
            own.own_tries = vec![OwnTry { from_ms: 95_500, to_ms, full: 68 }];
            assert_eq!(find(&own, &FILM), plain);
        }
        // The owner: "they shouldnt ever pop up as a gold star or on the home page". Nor does the
        // app keep one by itself, or a sharp video for it. The player can.
        assert!(all[0].missed && all[0].sorts.is_empty() && all[0].action.is_empty() && !all[0].rough && all[0].score < 25);
        assert_eq!((stars_to_save(&s, &all).len(), top(&all).len()), (0, 0));
        save_all(&mut s, &all).unwrap();
        assert!(s.marks.is_empty());
        mark(&mut s, &all, all[0].at_ms, true, 1).unwrap();
        let kept = find(&s, &FILM);
        assert!(kept.len() == 1 && kept[0].saved && kept[0].missed && !kept[0].star && !kept[0].best);
        // Read again, and not found anymore: it is still one that failed, for Home and the montage.
        s.own_tries.clear();
        let s: Session = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        let kept = find(&s, &FILM);
        assert!(kept.len() == 1 && kept[0].saved && kept[0].missed && top(&kept).is_empty());
        // In a mark from before nothing was said of it.
        let old = serde_json::to_string(&s.marks[0]).unwrap().replace(",\"missed\":true", "");
        assert!(!old.contains("\"missed\"") && !serde_json::from_str::<Mark>(&old).unwrap().missed);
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

    /// Kyoto 1568 2026-12-23 21:32, round 2: the club tag, on one picture of the
    /// board, was a third teammate nobody knew anything about.
    #[test]
    fn a_name_seen_once_is_no_teammate_who_could_be_up() {
        let mut s = game();
        s.matches[0].lobby.players.iter_mut().for_each(|p| p.last_seen_ms = 300_000);
        row(&mut s, 95_000, "P1", "Ann");
        row(&mut s, 97_000, "P2", "Bob");
        elim(&mut s, 100_000, "P1");
        elim(&mut s, 104_000, "P2");
        let bob = s.matches[0].lobby.players.iter().find(|p| p.name == "Bob").unwrap().clone();
        s.matches[0].lobby.players.push(LobbyPlayer { name: "Atufk".into(), first_seen_ms: 90_000, last_seen_ms: 90_000, ..bob });
        assert_eq!(best(&s), ("1v2, 2 elims in 4 seconds".into(), 52));
        // Somebody who was there for long may be up.
        s.matches[0].lobby.players.last_mut().unwrap().last_seen_ms = 200_000;
        assert_eq!(best(&s), Default::default());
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
        assert_eq!((v[0].start_ms, v[0].at_ms, v[0].end_ms), (873_000, 878_000, 894_500));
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
        assert_eq!((v[0].score, v[0].start_ms, v[0].end_ms), (47, 855_000, 894_500));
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
        assert_eq!((find(&s, &FILM)[0].start_ms, find(&s, &FILM)[0].end_ms), (846_000, 894_500));
        s.matches[0].ended_ms = Some(913_000);
        s.ended_ms = Some(913_000);
        assert_eq!((find(&s, &FILM)[0].start_ms, find(&s, &FILM)[0].end_ms), (846_000, 876_800));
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
        // It was lost again: no part of the fight. It counts as what came of it, but isn't waited for.
        s.matches[0].objectives[0].then = Some(Then::Lost);
        assert_eq!(clip(&s), (95_000, 108_500));
        cash(&mut far, 122_000, "cashout_stolen", "teammate", 60_000, None);
        far.matches[0].objectives[0].then = Some(Then::Lost);
        assert_eq!(clip(&far), (95_000, 108_500));
        // Your teammates finish that team: soon after it's part of it, 12 s on
        // it isn't (Bernal 2026-12-05, 32:22).
        for (t, end) in [(113_000, 115_500), (118_000, 108_500)] {
            let mut s = game();
            elim(&mut s, 100_000, "P1");
            elim(&mut s, 106_000, "P2");
            wipe(&mut s, t, "pink", OWN_SLOT);
            assert_eq!((clip(&s).1, find(&s, &FILM)[0].facts.wipe), (end, end == 115_500));
            // You had a part in it: shown, however long it took.
            event(&mut s, t, EventKind::Assist, "P3");
            assert_eq!((clip(&s).1, find(&s, &FILM)[0].facts.wipe), (t + 2_500, true));
        }
        // The same, 34:49: the win, 48 s after the first elim.
        let mut s = game();
        (s.matches[0].ended_ms, s.matches[0].end_kind) = (Some(149_000), Some(EndKind::Victory));
        s.ended_ms = Some(160_000);
        elim(&mut s, 100_000, "P1");
        cash(&mut s, 116_000, "cashout_stolen", "teammate", 32_000, Some("won"));
        elim(&mut s, 117_000, "P2");
        wipe(&mut s, 117_000, "pink", OWN_SLOT);
        // It pays 31 s after the last of it: that isn't waited for any more.
        assert_eq!(clip(&s), (95_000, 122_000));
        // Galaxy Estates 2026-12-22, 18:01: down, and only watching the others
        // for 24 s more.
        let mut s = game();
        elim(&mut s, 100_000, "P1");
        elim(&mut s, 104_000, "P2");
        event(&mut s, 106_000, EventKind::Death, "P3");
        row(&mut s, 118_500, "Ann", "P3");
        wipe(&mut s, 118_500, "pink", OWN_SLOT);
        assert_eq!(clip(&s).1, 107_500);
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
        assert_eq!((v[0].start_ms, v[0].end_ms), (92_000, 102_500));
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
        assert_eq!(clip(&s), (95_000, 108_500));
        // An assist just before it is where it began (Monaco 2026-12-23, 26:27).
        let mut early = s.clone();
        event(&mut early, 92_000, EventKind::Assist, "P2");
        assert_eq!(clip(&early), (87_000, 108_500));
        // On while you still fight.
        let mut on = s.clone();
        event(&mut on, 113_000, EventKind::Assist, "P2");
        event(&mut on, 120_000, EventKind::Assist, "P3");
        assert_eq!(clip(&on), (95_000, 122_500));
        // Until you go down.
        event(&mut s, 109_000, EventKind::Death, "P3");
        assert_eq!(clip(&s), (95_000, 110_500));
    }

    #[test]
    fn the_video_says_where_the_fight_began() {
        let mut s = game();
        elim(&mut s, 100_000, "P1");
        elim(&mut s, 106_000, "O1");
        let open = |from: Option<i64>, more: &dyn Fn(&mut Session)| {
            let mut s = s.clone();
            s.openings = vec![serde_json::from_value(serde_json::json!({ "look": crate::opening::LOOK, "at_ms": 100_000, "from_ms": from })).unwrap()];
            more(&mut s);
            find(&s, &FILM).first().map(|m| (m.start_ms, m.end_ms)).unwrap()
        };
        assert_eq!(open(Some(97_600), &|_| ()), (97_600, 108_500));
        assert_eq!(open(Some(91_000), &|_| ()), (91_000, 108_500));
        // No video of it: as without it.
        assert_eq!(open(None, &|_| ()), (95_000, 108_500));
        // A teammate down somewhere before it isn't where it began.
        assert_eq!(open(Some(97_600), &|s| { row(s, 93_000, "P2", "Ann"); }), (97_600, 108_500));
    }

    #[test]
    fn the_clip_ends_with_the_fight() {
        let clip = |s: &Session| find(s, &FILM).first().map(|m| (m.start_ms, m.end_ms)).unwrap();
        // Somebody got back up 9 s after it: no part of the clip (the owner's mark, 25 December).
        let mut s = game();
        elim(&mut s, 100_000, "P1");
        elim(&mut s, 106_000, "O1");
        revive(&mut s, 115_000, "Me", "Ann");
        assert_eq!(clip(&s), (95_000, 108_500));
        // Right after it: part of it.
        let mut s = game();
        elim(&mut s, 100_000, "P1");
        elim(&mut s, 106_000, "O1");
        revive(&mut s, 108_000, "Me", "Ann");
        assert_eq!(clip(&s), (95_000, 108_500));
        assert_eq!(find(&s, &FILM)[0].facts.revives, 1);
        // Your cashout pays, and another one 9 s later: until Scotty is done with the first.
        let mut s = game();
        elim(&mut s, 100_000, "P1");
        elim(&mut s, 106_000, "O1");
        for t in [109_000, 118_000] {
            s.matches[0].objectives.push(serde_json::from_value(serde_json::json!({ "t_ms": t, "kind": "cashout_complete", "who": "team", "team": "blue", "cash": 8_000, "sure": true })).unwrap());
        }
        assert_eq!(clip(&s), (95_000, 113_800));
        // A cashout a teammate starts right after it is what it led to, 8 s on it isn't waited for. And not once you are down.
        let started = |t: i64| { let mut s = game(); elim(&mut s, 100_000, "P1"); elim(&mut s, 106_000, "O1"); s.matches[0].objectives.push(serde_json::from_value(serde_json::json!({ "t_ms": t, "kind": "cashout_started", "who": "teammate", "team": "blue", "cash": 8_000, "sure": true })).unwrap()); s };
        assert_eq!(clip(&started(111_000)), (95_000, 113_500));
        let mut s = started(114_000);
        assert_eq!(clip(&s), (95_000, 108_500));
        event(&mut s, 111_000, EventKind::Death, "P2");
        assert_eq!(clip(&s), (95_000, 112_500));
    }

    /// Two elims, the last at 1:46, and when their clip ends with `more`.
    fn ends(more: impl Fn(&mut Session)) -> i64 {
        let mut s = game();
        elim(&mut s, 100_000, "P1");
        elim(&mut s, 106_000, "O1");
        more(&mut s);
        find(&s, &FILM).first().unwrap().end_ms
    }
    fn board(s: &mut Session, t: i64) {
        s.matches[0].scoreboards.push(serde_json::from_value(serde_json::json!({ "t_ms": t, "row": crate::types::ScoreRow::default() })).unwrap());
    }
    fn paid(s: &mut Session, t: i64) {
        s.matches[0].objectives.push(serde_json::from_value(serde_json::json!({ "t_ms": t, "kind": "cashout_complete", "who": "team", "team": "blue", "cash": 8_000, "sure": true })).unwrap());
    }

    #[test]
    fn a_cashout_long_after_the_fight_is_another_story() {
        // Monaco 2026-12-23, 26:41, and Galaxy Estates 2026-12-05, 8:33.
        assert_eq!(ends(|s| cash(s, 118_500, "cashout_stolen", "teammate", 12_000, None)), 108_500);
        assert_eq!(ends(|s| paid(s, 118_500)), 108_500);
        // Not long after it: with what it paid, however long that takes from there.
        assert_eq!(ends(|s| cash(s, 112_000, "cashout_stolen", "teammate", 13_000, None)), 125_000 + SCOTTY_MS);
        assert_eq!(ends(|s| paid(s, 117_000)), 117_000 + SCOTTY_MS);
        // Still under fire until then.
        let hurt = |t: i64| Health { from_ms: 0, own: vec![(900, 250), ((t / 100) as i32, 200)], mates: vec![] };
        assert_eq!(ends(|s| { s.matches[0].health = hurt(110_000); paid(s, 118_500) }), 118_500 + SCOTTY_MS);
        // It isn't said of a clip that doesn't show it, and counts all the same.
        let of = |t: i64| {
            let mut s = game();
            elim(&mut s, 100_000, "P1");
            elim(&mut s, 106_000, "O1");
            elim(&mut s, 107_000, "P2");
            cash(&mut s, t, "cashout_stolen", "teammate", 20_000, None);
            find(&s, &FILM).remove(0)
        };
        let (near, far) = (of(118_000), of(119_500));
        assert!(near.facts.cash.is_some() && far.facts.cash.is_none());
        assert_eq!(near.score, far.score);
    }

    #[test]
    fn a_win_is_waited_for_only_when_it_is_paid_soon() {
        // The last steal of a tournament, 28 seconds before it paid, and nothing in between.
        let win = |s: &mut Session, who: &str, at: i64, after: i64| {
            (s.matches[0].ended_ms, s.matches[0].end_kind) = (Some(at + after + 1_000), Some(EndKind::Victory));
            s.ended_ms = Some(at + after + 12_000);
            cash(s, at, "cashout_stolen", who, after, Some("won"));
        };
        let won = |after: i64| ends(|s| win(s, "teammate", 110_000, after));
        assert_eq!(won(28_000), 110_000 + AFTER_WIN_MS);
        assert_eq!(won(10_000), 120_000 + SCOTTY_MS);
        // Still fighting for it until then.
        let more = ends(|s| { win(s, "teammate", 110_000, 28_000); elim(s, 116_000, "O2"); elim(s, 128_000, "O3"); });
        assert_eq!(more, 138_000 + SCOTTY_MS);
        // A stray hit a second before it pays is no fight (Las Vegas 2026-12-22), going from
        // 170 to 15 is (2026-12-26).
        let hit = |to: i16| ends(|s| {
            win(s, "teammate", 110_000, 28_000);
            s.matches[0].health = Health { from_ms: 0, own: vec![(900, 250), (1_370, to)], mates: vec![] };
        });
        assert_eq!((hit(241), hit(120)), (110_000 + AFTER_WIN_MS, 138_000 + SCOTTY_MS));
        // Without a fight: how you got there, and that it is a steal.
        let mut s = game();
        win(&mut s, "you", 112_000, 28_000);
        assert_eq!(find(&s, &FILM)[0].end_ms, 112_000 + AFTER_WIN_MS);
    }

    #[test]
    fn the_clip_ends_with_the_round() {
        // Its clock runs out at 14:53.
        let over = |t: i64| ends(|s| s.matches[0].ended_ms = Some(t + END_READ_MS));
        assert_eq!(over(110_000), 110_000 + TAIL_DONE_MS);
        assert_eq!(over(130_000), 108_500);
        // Down right before that: until it is over all the same.
        assert_eq!(ends(|s| { s.matches[0].ended_ms = Some(117_000); event(s, 108_000, EventKind::Death, "P3"); }), 111_500);
    }

    #[test]
    fn going_down_to_somebody_else_is_no_part_of_it() {
        let down = |t: i64, who: &str| ends(|s| { event(s, t, EventKind::Death, who); });
        assert_eq!(down(110_000, "P3"), 111_500);
        // To a team that wasn't in it. Nobody read: as if it was.
        assert_eq!(ends(|s| { let i = event(s, 110_000, EventKind::Death, "P3"); s.matches[0].events[i].team = Some("purple".into()); }), 108_500);
        assert_eq!(ends(|s| { let i = event(s, 110_000, EventKind::Death, "P3"); s.matches[0].events[i].team = None; }), 111_500);
        // Long after the fight, only because somebody got back up in between.
        assert_eq!(ends(|s| { revive(s, 112_000, "Me", "Ann"); event(s, 117_000, EventKind::Death, "P3"); }), 109_500);
    }

    /// The owner, 31 December, on Monaco (5 December, the revive done 8.1 s after the last elim): "i want to
    /// see that im going for something at the end of the clip, i just dont really want to sit through the entire thing".
    #[test]
    fn it_ends_while_you_get_somebody_up() {
        let up = |l: &[i64]| { let mut s = bernal(); s.matches[0].events.retain(|e| e.kind != EventKind::Revive); for &t in l { revive(&mut s, t, "Me", "Bob"); } let m = find(&s, &FILM).remove(0); (m.end_ms, m.facts.revives) };
        assert_eq!(up(&[]), (108_500, 0));
        assert_eq!(up(&[114_100]), (111_600, 1));
        // The first of two; and going there takes no longer than 6 s of it.
        assert_eq!(up(&[114_100, 121_000]), (111_600, 2));
        assert_eq!(up(&[117_000]), (112_000, 1));
        // So long after it, there is nothing of it to see yet.
        assert_eq!(up(&[119_000]).0, 108_500);
        // One with the defibrillator is seen whole, also a little later.
        let zap = |t: i64| { let mut s = bernal(); s.matches[0].events.retain(|e| e.kind != EventKind::Revive); revive(&mut s, t, "Me", "Bob"); let id = s.matches[0].kills.len(); s.matches[0].kills[id - 1].made = Some(crate::madewith::DEFIB.into()); let k = &s.matches[0].kills[id - 1]; assert!(k.revive && k.victim.as_deref() == Some("Bob")); find(&s, &FILM).remove(0).end_ms };
        assert_eq!(zap(114_100), 115_600);
        assert_eq!(zap(117_000), 118_500);
    }

    /// The owner, 1 January, on the announcer who began to speak as the revive started: it ends
    /// before that, and before a steal it isn't about.
    #[test]
    fn with_the_celebration_behind_it_nothing_is_cut_in_the_middle() {
        let of = |change: &dyn Fn(&mut Session)| {
            let mut s = bernal();
            s.matches[0].events.retain(|e| e.kind != EventKind::Revive);
            change(&mut s);
            let m = find(&s, &FILM).remove(0);
            (m.end_ms, m.outro_ms, m.title)
        };
        assert_eq!(of(&|_| {}).1, None, "nothing at its end");
        for (t, end, before) in [(114_100, 111_600, 110_050), (117_000, 112_000, 110_250), (113_200, 110_700, 109_450)] /* halfway from 108_500, 108_500 and 108_200 */ {
            let (was, outro, _) = of(&|s| drop(revive(s, t, "Me", "Bob")));
            assert_eq!((was, outro), (end, Some(before)));
        }
        assert_eq!(of(&|s| { revive(s, 114_100, "Me", "Bob"); let k = s.matches[0].kills.len() - 1; s.matches[0].kills[k].made = Some(crate::madewith::DEFIB.into()); }).1, None, "the defibrillator is seen whole");
        // A steal at the end of a fight, with a name about the fight, and one about the steal.
        let steal = |who: &'static str, name: &'static str, decided: Option<&'static str>| of(&|s| {
            cash(s, 112_000, "cashout_stolen", who, 60_000, decided);
            s.matches[0].end_kind = Some(EndKind::Victory);
            let m = find(s, &FILM).remove(0);
            s.called = vec![Called { at_ms: m.at_ms, name: name.into() }];
        });
        let (end, outro, name) = steal("teammate", "Last one up, team wiped!", None);
        assert_eq!((end, name.as_str()), (113_500, "Last one up, team wiped!"));
        assert!(outro.is_some_and(|t| ((106_000 + TAIL_LEAST_MS + end) / 2..=(108_500 + end) / 2).contains(&t)), "{outro:?}");
        let (_, outro, name) = steal("you", "And the cashout too!", None);
        assert!(outro.is_none() || name != "And the cashout too!", "{outro:?} {name}");
        assert_eq!(steal("you", "", Some("won")).1, None, "it won it");
    }

    #[test]
    fn the_scoreboard_is_no_part_of_it() {
        assert_eq!(ends(|s| board(s, 108_800)), 108_300);
        assert_eq!(ends(|s| board(s, 110_000)), 108_500);
        // Up for a moment in the middle of it.
        assert_eq!(ends(|s| board(s, 103_000)), 108_500);
        // Right after the last elim: that is shown as long as it can be, and heard to its end.
        assert_eq!(ends(|s| board(s, 108_300)), 108_200);
        assert_eq!(ends(|s| board(s, 107_500)), 107_500);
        assert_eq!(ends(|s| board(s, 107_050)), 107_050);
    }

    #[test]
    fn every_elim_is_heard_to_its_end() {
        // Down in the same moment, the round over, or a steal right before it.
        assert_eq!(ends(|s| { event(s, 106_100, EventKind::Death, "O1"); }), 108_500);
        assert_eq!(ends(|s| s.matches[0].ended_ms = Some(106_000 + END_READ_MS)), 108_500);
        assert_eq!(ends(|s| cash(s, 105_500, "cashout_stolen", "you", 60_000, None)), 108_500);
        // Down, and on again soon with another one: that is another highlight.
        for t in (107_000..118_000).step_by(500) {
            let mut s = game();
            elim(&mut s, 100_000, "P1");
            elim(&mut s, 103_000, "O1");
            event(&mut s, 104_000, EventKind::Death, "P3");
            revive(&mut s, 105_000, "Ann", "Me");
            elim(&mut s, t, "P2");
            elim(&mut s, t + 3_000, "P1");
            for m in find(&s, &FILM) {
                for e in [100_000, 103_000, t, t + 3_000].into_iter().filter(|e| (m.start_ms..=m.end_ms).contains(e)) {
                    assert!(m.end_ms - e >= TAIL_LEAST_MS, "{t}: {e} in {} to {}", m.start_ms, m.end_ms);
                }
            }
        }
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
        // Quick ones and the whole team down, with or without your team.
        let fight = |alone: bool, all: bool| {
            let mut s = game();
            if alone {
                row(&mut s, 97_000, "O1", "Ann");
                row(&mut s, 98_000, "O1", "Bob");
            }
            elim(&mut s, 100_000, "P1");
            elim(&mut s, 102_000, "P2");
            if all {
                elim(&mut s, 103_000, "P3");
            }
            wipe(&mut s, 103_000, "pink", OWN_SLOT);
            find(&s, &FILM).first().map(|m| (m.great, m.star))
        };
        assert_eq!(fight(true, true), Some((true, true)), "all three, both teammates down");
        // Two of them: great, and no more a star ("Back from the brink", 28 December: no).
        assert_eq!(fight(true, false), Some((true, false)));
        assert_eq!(fight(false, false).map(|m| m.1), Some(false));
        assert!(find(&bernal(), &FILM)[0].star);
        // Three spread out as a team: listed, no star.
        assert!(find(&fights(1), &FILM).iter().all(|m| !m.star));
    }

    // The owner, 2026-12-28: "it's more about how last second it was", and "if a
    // teammate gets the steal specifically because I sacrificed ... that's pretty
    // good play".
    #[test]
    fn a_steal_makes_a_star_by_how_late_it_was() {
        let star = |who: &str, later: i64, down: Option<i64>| {
            let mut s = game();
            elim(&mut s, 100_000, "P1");
            elim(&mut s, 102_000, "P2");
            cash(&mut s, 106_000, "cashout_stolen", who, later, None);
            if let Some(t) = down {
                event(&mut s, t, EventKind::Death, "P3");
            }
            find(&s, &FILM)[0].star
        };
        for who in ["you", "teammate"] {
            assert!(star(who, 5_000, None), "{who}: paid 5 s later");
            assert!(!star(who, 18_000, None), "{who}: nothing last second about it");
            assert!(!star(who, 60_000, None), "{who}: early");
            assert!(star(who, 5_000, Some(108_000)), "{who}: went down for it");
        }
        // Down before the teammate had it: that one was theirs.
        assert!(!star("teammate", 5_000, Some(104_000)));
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
        let game = |n: usize| Session { id: format!("game {n}"), ..seen() };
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
        // Many more than there are names: an old one comes back, never "take 3" and
        // never one of the same game.
        let mut many: Vec<Session> = (0..200).map(game).collect();
        give(&mut many);
        let all = titles(&many);
        assert!(all.iter().all(|t| !t.contains(", take") && !t.contains(", again")), "{all:?}");
        assert!(many.iter().all(|s| s.called.iter().all(|c| s.called.iter().filter(|x| x.name == c.name).count() == 1)));
        assert_eq!((give(&mut many), titles(&many) == all), (0, true));
        // Two saved ones of two games that have the same: both keep it.
        let mut two = vec![game(1), game(2)];
        for s in &mut two {
            let all = find(s, &FILM);
            mark(s, &all, all[0].at_ms, true, 0).unwrap();
            s.marks[0].title = "Yoink".into();
        }
        // (Written down, too.)
        assert_eq!(give(&mut two), 2);
        let t = titles(&two);
        assert_eq!(t[..2], ["Yoink", "Yoink"]);
        // An elim taken off: a name that counted it isn't true any more.
        let s = &mut two[1];
        s.marks.clear();
        s.called = vec![Called { at_ms: find(s, &FILM)[0].at_ms, name: "Nobody knows this one".into() }];
        assert_ne!(find(s, &FILM)[0].title, "Nobody knows this one");
    }

    /// The hidden lines: how far apart, and in whatever order the games are read.
    #[test]
    fn a_hidden_line_is_rare_and_stays() {
        const DAY: i64 = 86_400_000;
        // One each evening, all of them with the last one alive and a whole team; named before or not.
        let all = |n: i64| (0..n).map(|i| Session { id: format!("2027-{i}"), started_ms: i * DAY + 50_000_000, ..seen() }).collect::<Vec<_>>();
        let give = |l: &mut [Session]| {
            let mut games: Vec<_> = l.iter_mut().map(|s| (find(s, &FILM), s)).map(|(m, s)| (s, m)).collect();
            give_names(&mut games);
        };
        let hidden = |l: &[Session]| l.iter().enumerate().flat_map(|(g, s)| s.called.iter().map(move |c| (g, c.name.clone()))).filter(|c| crate::momentnames::is_hidden(&c.1)).collect::<Vec<_>>();
        let mut l = all(400);
        give(&mut l);
        let was = hidden(&l);
        assert!(was.iter().all(|h| h.1 == "Yeah, just me." && crate::momentnames::hides(&l[h.0].id)));
        assert!((2..=3).contains(&was.len()) && was.windows(2).all(|w| w[1].0 - w[0].0 >= HIDDEN_AGAIN), "{was:?}");
        assert!(was.iter().all(|h| find(&l[h.0], &FILM)[0].title == h.1));
        // Again, or from the files: the same.
        let names = |l: &[Session]| l.iter().map(|s| s.called.clone()).collect::<Vec<_>>();
        let before = names(&l);
        give(&mut l);
        assert_eq!(names(&l), before);
        // With more lines to choose from, two are still so far apart.
        let more = |l: &mut [Session]| l.iter_mut().for_each(|s| for (i, p) in ["P1", "P2", "P3"].iter().enumerate() { elim(s, 107_000 + i as i64 * 1_000, p); });
        let mut l = all(400);
        more(&mut l);
        give(&mut l);
        let was = hidden(&l);
        assert!(was.len() > 3 && was.windows(2).all(|w| w[1].0 - w[0].0 >= HIDDEN_APART), "{was:?}");
        // Read one by one in another order: what was given stays, and they are as far apart.
        let mut l = all(120);
        more(&mut l);
        let of: Vec<Session> = l.iter().map(|s| Session { matches: vec![], ..s.clone() }).collect();
        let full = std::mem::replace(&mut l, of);
        for i in (0..120).map(|i| i * 77 % 120) {
            let given = names(&l);
            l[i] = full[i].clone();
            give(&mut l);
            assert!(names(&l).iter().zip(&given).enumerate().all(|(g, (now, was))| g == i || now == was));
        }
        let now = hidden(&l);
        assert!(!now.is_empty() && now.windows(2).all(|w| w[1].0 - w[0].0 >= HIDDEN_APART), "{now:?}");
        // All on one evening: one of them at most.
        let mut l = all(60);
        l.iter_mut().for_each(|s| s.started_ms = 50_000_000);
        give(&mut l);
        assert_eq!(hidden(&l).len(), 1);
        // One that has its name keeps it.
        let mut l = all(60);
        for s in &mut l {
            s.called = vec![Called { at_ms: 99_000, name: "What a solo stand!".into() }];
        }
        give(&mut l);
        assert!(hidden(&l).is_empty());
    }

    /// Whether it was payback the video shows a little later: until then the name isn't written.
    #[test]
    fn a_name_waits_for_what_the_video_shows() {
        let id = (0..).map(|i| format!("2027-{i}")).find(|g| crate::momentnames::hides(g)).unwrap();
        let mut s = Session { id, ..game() };
        row(&mut s, 100_000, "P1", "Ann");
        elim(&mut s, 102_000, "P1");
        elim(&mut s, 108_000, "O1");
        revive(&mut s, 112_000, "Me", "Ann");
        let give = |s: &mut Session, film: &[(i64, i64)]| {
            let all = find(s, film);
            give_names(&mut [(s, all)]);
            s.called.first().map(|c| c.name.clone())
        };
        let pays = paybacks(&s.matches[0], 0, 900_000);
        assert_eq!((pays.len(), give(&mut s, &FILM)), (1, None));
        let looked = |after: bool| Session { paybacks: vec![crate::opening::Payback::new(pays[0].0, after)], ..s.clone() };
        let got = give(&mut looked(true), &FILM).unwrap();
        assert!(["Revenge is a fool's game", "You're my brother"].contains(&got.as_str()), "{got}");
        assert!(find(&looked(true), &FILM)[0].facts.brother && !find(&looked(false), &FILM)[0].facts.brother);
        assert!(give(&mut looked(false), &FILM).is_some_and(|n| !crate::momentnames::is_hidden(&n)));
        // Without its video nobody can look: it has its name at once.
        assert!(give(&mut s.clone(), &[]).is_some_and(|n| !crate::momentnames::is_hidden(&n)));
    }

    // Seen on 2026-12-26: one more highlight in a game took a name, and three others
    // got new ones. Also where the video is gone.
    #[test]
    fn one_more_highlight_or_one_less_renames_no_other() {
        let names = |s: &Session, film: &[(i64, i64)]| find(s, film).into_iter().map(|m| (m.at_ms, m.title)).collect::<BTreeMap<_, _>>();
        for film in [&FILM[..], &[]] {
            let give = |s: &mut Session| {
                let all = find(s, film);
                give_names(&mut [(s, all)]).len()
            };
            let mut s = thin(3);
            assert_eq!((give(&mut s), give(&mut s)), (1, 0));
            let was = names(&s, film);
            // A better one, first in the list, and one like the others.
            let mut more = s.clone();
            more.matches[0].events.extend(fights(1).matches[0].events.iter().map(|e| Event { id: e.id + 100, t_ms: e.t_ms + 460_000, ..e.clone() }));
            elim(&mut more, 620_000, "P1");
            elim(&mut more, 624_000, "P2");
            give(&mut more);
            let now = names(&more, film);
            assert!(now.len() == was.len() + 2 && was.iter().all(|(at, n)| now[at] == *n), "{was:?} {now:?}");
            assert_eq!(now.values().collect::<std::collections::BTreeSet<_>>().len(), now.len(), "{now:?}");
            // Gone, and somebody new meanwhile: the name waits for it.
            let mut less = more.clone();
            less.matches[0].events.retain(|e| e.t_ms > 200_000);
            elim(&mut less, 800_000, "P1");
            elim(&mut less, 804_000, "P2");
            give(&mut less);
            let left = names(&less, film);
            assert!(left.len() == now.len() && left.iter().filter(|x| *x.0 != 800_000).all(|(at, n)| now[at] == *n));
            assert!(now.values().all(|n| *n != left[&800_000]), "{now:?} {left:?}");
            less.matches[0].events.extend(s.matches[0].events.iter().filter(|e| e.t_ms <= 200_000).cloned());
            assert_eq!((give(&mut less), names(&less, film)[&100_000].clone()), (0, was[&100_000].clone()));
        }
    }

    /// Your elim at `t` breaks off a steal of your team's cashout, which then pays.
    fn stop(s: &mut Session, t: i64, who: &str) {
        use crate::cashbars::{End, Try};
        elim(s, t, who);
        let m = &mut s.matches[0];
        m.steals.push(Try { team: OWN_SLOT.into(), by: None, from_ms: t - 4_000, to_ms: t - 600, end: End::Stopped, reds: 4 });
        m.awards.push(serde_json::from_value(serde_json::json!({ "t_ms": t + 200, "line": "DEFENSE", "popup_ms": t })).unwrap());
        cash(s, t + 20_000, "cashout_complete", "team", 0, None);
    }

    // The owner, 2026-12-26: a stopped steal is a small addition ("nothing crazy, but i'd
    // want to see that one"), and never makes a clip gold.
    #[test]
    fn a_stopped_steal_lets_its_clip_in_and_moves_no_other() {
        let of = |s: &Session| find(s, &FILM).into_iter().map(|m| (m.at_ms, m.score, m.star, m.best, m.great, m.rest)).collect::<Vec<_>>();
        for n in [0, 2, 5] {
            // One elim by itself: listed last, too little for the front page.
            let mut s = fights(n);
            let was = of(&s);
            stop(&mut s, 30_000, "O1");
            let now = of(&s);
            assert_eq!(now[..was.len()], was, "{n}");
            assert_eq!(now[was.len()..], [(30_000, 10, false, false, false, false)], "{n}");
        }
        // Also where the game has all it can have.
        let mut s = game();
        for t in (0..9).map(|i| 100_000 + i * 80_000) {
            elim(&mut s, t, "P1");
            elim(&mut s, t + 4_000, "P2");
        }
        let was = of(&s);
        stop(&mut s, 30_000, "O1");
        assert_eq!((was.len(), of(&s).len(), of(&s)[..8] == was), (8, 9, true));
        // In a clip that is there anyway it changes nothing.
        let mut s = fights(2);
        let mut plain = s.clone();
        stop(&mut s, 100_000, "O1");
        elim(&mut plain, 100_000, "O1");
        cash(&mut plain, 120_000, "cashout_complete", "team", 0, None);
        assert_eq!(of(&s), of(&plain));
        // One that would only be for the montage is listed, behind the others.
        let mut s = thin(2);
        assert!(of(&s).iter().any(|m| m.0 == 700_000 && m.5));
        stop(&mut s, 725_000, "P2");
        let l = find(&s, &FILM);
        assert_eq!(l.iter().map(|m| (m.at_ms, m.rest)).collect::<Vec<_>>(), [(100_000, false), (250_000, false), (700_000, false)]);
        assert!(l[2].score <= STOPPED && !l[2].best);
    }

    // Real cases (the owner, 2026-12-26): Monaco 2026-12-23, 4:52 and Galaxy 2026-12-22, 9:32.
    #[test]
    fn a_steal_that_decided_the_round_early_counts_and_shows_its_fight() {
        // A teammate's: his two elims and yours finish that team off, then he steals.
        let mut s = game();
        s.matches[0].end_kind = Some(EndKind::Advance);
        for (t, who) in [(268_000, "O2"), (274_000, "O3")] {
            row(&mut s, t, "Ann", who);
        }
        elim(&mut s, 280_000, "O1");
        let none = s.clone();
        cash(&mut s, 292_000, "cashout_stolen", "teammate", 13_000, Some("through"));
        assert_eq!(find(&none, &FILM), []);
        let m = &find(&s, &FILM)[0];
        assert_eq!((m.score, m.star, m.great, m.rest, m.start_ms), (20, false, false, false, 266_000));
        // Not while you lie on the floor.
        let mut down = s.clone();
        event(&mut down, 281_000, EventKind::Death, "P1");
        assert_eq!(find(&down, &FILM), []);
        // One without a say in the round is as before.
        let mut other = none.clone();
        cash(&mut other, 292_000, "cashout_stolen", "teammate", 13_000, None);
        assert_eq!(find(&other, &FILM), []);
        // Your own, and down right after: not half of it, and no gold.
        let of = |decided| {
            let mut s = game();
            s.matches[0].end_kind = Some(EndKind::Advance);
            elim(&mut s, 559_000, "P1");
            elim(&mut s, 573_000, "P2");
            event(&mut s, 575_000, EventKind::Death, "P2");
            cash(&mut s, 572_000, "cashout_stolen", "you", 84_000, decided);
            find(&s, &FILM).into_iter().map(|m| (m.score, m.star)).collect::<Vec<_>>()
        };
        assert_eq!((of(Some("through")), of(None)), (vec![(44, false)], vec![(22, false)]));
    }

    // The owner's team wipes of Monaco 2026-12-23 and Las Vegas 2026-12-04 had to go for one.
    #[test]
    fn no_other_gives_up_its_place_for_a_steal_that_decided_the_round_early() {
        let of = |s: &Session| find(s, &FILM).into_iter().map(|m| (m.at_ms, m.start_ms, m.end_ms, m.score, m.star, m.rest)).collect::<Vec<_>>();
        let steal = |s: &mut Session| {
            elim(s, 30_000, "O1");
            cash(s, 40_000, "cashout_stolen", "teammate", 13_000, Some("through"));
        };
        let mut full = game();
        for t in (0..9).map(|i| 100_000 + i * 80_000) {
            elim(&mut full, t, "P1");
            elim(&mut full, t + 4_000, "P2");
        }
        // The game that has all it can have, and those where one is only for the montage or just stays.
        for (n, mut s) in [(8, full), (3, thin(2)), (2, thin(1))] {
            s.matches[0].end_kind = Some(EndKind::Advance);
            let was = of(&s);
            steal(&mut s);
            let (new, now): (Vec<_>, Vec<_>) = of(&s).into_iter().partition(|m| m.0 == 30_000);
            assert_eq!((was.len(), now), (n, was));
            assert_eq!(new.iter().map(|m| (m.3, m.4, m.5)).collect::<Vec<_>>(), [(20, false, false)]);
        }
    }

    // The owner on 2026-12-29: "I don't remember saving a lot of them."
    #[test]
    fn a_saved_one_knows_whether_the_app_or_the_player_saved_it() {
        let (mut s, all) = (bernal(), find(&bernal(), &FILM));
        let at = all[0].at_ms;
        let how = |s: &Session| s.marks.iter().find(|k| k.saved).map(|k| k.by_app);
        let now = |s: &Session| find(s, &FILM);
        save(&mut s, &all, at).unwrap();
        assert_eq!(how(&s), Some(true));
        // A thumb or a name changes nothing about it, nor does a new start of the app.
        let l = now(&s);
        mark(&mut s, &l, at, true, 1).unwrap();
        let l = now(&s);
        name(&mut s, &l, at, "Mine").unwrap();
        s = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(how(&s), Some(true));
        // Taken off and saved again by hand it is the player's, whatever the app does then.
        let l = now(&s);
        mark(&mut s, &l, at, false, 0).unwrap();
        assert_eq!(how(&s), None);
        let l = now(&s);
        mark(&mut s, &l, at, true, 0).unwrap();
        let l = now(&s);
        save(&mut s, &l, at).unwrap();
        assert_eq!(how(&s), Some(false));
        // The page says it of the same one, also of one that isn't found any more.
        let said = |s: &Session| now(s).into_iter().filter(|m| m.saved).map(|m| m.by_app).collect::<Vec<_>>();
        assert_eq!(said(&s), [false]);
        let (mut app, nothing) = (bernal(), &mut bernal());
        save(&mut app, &all, at).unwrap();
        assert_eq!(said(&app), [true]);
        nothing.marks = app.marks.clone();
        nothing.matches[0].events.clear();
        assert_eq!(said(nothing), [true]);
        // Pressed by hand while the app still has it as its own.
        let l = now(&app);
        mine(&mut app, &l, at).unwrap();
        assert_eq!((how(&app), said(&app)), (Some(false), vec![false]));
        // Reports from before don't know it: they count as the player's.
        let old: Mark = serde_json::from_str(r#"{"at_ms":1,"start_ms":0,"end_ms":2,"round":0,"title":"","detail":"","saved":true}"#).unwrap();
        assert!(!old.by_app);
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

    // It was gold in the version that saved it, isn't now, and may be again: 6 of the
    // owner's highlights are gold in 0.6.2 and not in 0.7.0.
    #[test]
    fn one_the_player_took_off_stays_off_also_while_it_has_no_star() {
        let (mut s, mut all) = (bernal(), find(&bernal(), &FILM));
        let at = all[0].at_ms;
        save(&mut s, &all, at).unwrap();
        (all[0].star, all[0].saved) = (false, true);
        mark(&mut s, &all, at, false, 0).unwrap();
        s = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        let now = find(&s, &FILM);
        assert!(now[0].star && !now[0].saved && !stars_to_save(&s, &now).contains(&at));
    }

    // The owner, 2026-12-27, of one with a star: "its good. but idk if its gold worthy".
    #[test]
    fn a_start_the_player_picked_moves_only_that_one() {
        let mut s = fights(3);
        let all = find(&s, &FILM);
        for (i, m) in all.iter().enumerate() {
            for from in [m.at_ms - 9_000, m.at_ms - 1_500] {
                begin(&mut s, &all, m.at_ms, Some(from)).unwrap();
                let want: Vec<Moment> = all.iter().enumerate().map(|(k, x)| Moment { start_ms: if k == i { from } else { x.start_ms }, ..x.clone() }).collect();
                assert!(find(&s, &FILM) == want, "nothing else of it, and nothing of the others");
            }
            // A thumb on top of that keeps it, and without both nothing is left of it.
            let now = find(&s, &FILM);
            mark(&mut s, &now, m.at_ms, false, 1).unwrap();
            assert_eq!(find(&s, &FILM)[i].start_ms, m.at_ms - 1_500);
            let now = find(&s, &FILM);
            mark(&mut s, &now, m.at_ms, false, 0).unwrap();
            let now = find(&s, &FILM);
            begin(&mut s, &now, m.at_ms, None).unwrap();
            assert_eq!(s.marks, []);
            assert!(find(&s, &FILM) == all);
        }
        // Never before the video begins or into the one before, never after its first elim, a minute at most.
        for (from, want) in [(0, all[1].end_ms.max(all[2].end_ms - CLIP_MAX_MS)), (i64::MAX, all[2].at_ms)] {
            begin(&mut s, &all, all[2].at_ms, Some(from)).unwrap();
            assert_eq!(find(&s, &FILM)[2].start_ms, want);
        }
        assert!(begin(&mut s, &all, 5, Some(0)).is_err());
    }

    #[test]
    fn the_player_can_say_one_is_not_gold() {
        // A slow one, alone, and the steal at the end of it: only its star keeps that listed.
        let mut slow = thin(2);
        slow.matches[0].events.retain(|e| e.t_ms < 700_000);
        slow.matches[0].kills.retain(|k| k.t_ms < 700_000);
        row(&mut slow, 690_000, "O1", "Ann");
        row(&mut slow, 691_000, "O1", "Bob");
        elim(&mut slow, 700_000, "P1");
        revive(&mut slow, 710_000, "Me", "Ann");
        elim(&mut slow, 721_000, "P2");
        wipe(&mut slow, 721_000, "pink", OWN_SLOT);
        cash(&mut slow, 725_000, "cashout_stolen", "teammate", 5_000, None);
        let m = &find(&slow, &FILM)[0];
        assert!(m.star && !m.fought && !m.rest, "{m:?}");
        for (mut s, gold) in [(bernal(), true), (thin(2), false), (slow, true)] {
            let all = find(&s, &FILM);
            assert_eq!(all[0].star, gold);
            for m in &all {
                let no = Mark { at_ms: m.at_ms, start_ms: m.start_ms, end_ms: m.end_ms, round: m.round, title: m.title.clone(), detail: m.detail.clone(), saved: false, vote: 0, name: None, sorts: m.sorts.clone(), let_go: false, by_app: false, missed: false, no_star: true, from_ms: None };
                s.marks = vec![no.clone()];
                let one = |x: &Moment| Moment { star: x.star && x.at_ms != m.at_ms, ..x.clone() };
                assert!(find(&s, &FILM) == all.iter().map(one).collect::<Vec<_>>(), "only the star, only of this one");
            }
        }
        let mut s = bernal();
        let all = find(&s, &FILM);
        let at = all[0].at_ms;
        assert!(!serde_json::to_string(&s).unwrap().contains("no_star"));
        mark(&mut s, &all, at, true, 0).unwrap();
        assert!(!serde_json::to_string(&s).unwrap().contains("no_star"), "written only where it was said");
        s.marks[0].no_star = true;
        let gone = |s: &Session| {
            let l = find(s, &FILM);
            assert!(!stars_to_save(s, &l).contains(&at));
            !l[0].star && (l[0].score, l[0].great, l[0].best) == (all[0].score, all[0].great, all[0].best)
        };
        assert!(gone(&s));
        // Not saved any more, a thumb and back, a name and back: still said.
        for (saved, vote) in [(false, 0), (false, 1), (false, 0), (true, 0), (false, 0)] {
            let now = find(&s, &FILM);
            mark(&mut s, &now, at, saved, vote).unwrap();
            assert!(s.marks.len() == 1 && gone(&s), "{saved} {vote}");
        }
        for own in ["Mine", ""] {
            let now = find(&s, &FILM);
            name(&mut s, &now, at, own).unwrap();
            assert!(gone(&s));
        }
        // Never saved, on the disk and back, and read again a second off.
        s.marks[0].let_go = false;
        s = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        s.marks[0].at_ms += 1_000;
        assert!(gone(&s));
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
        assert_eq!((v[0].start_ms, v[0].end_ms, v[0].watch, v[0].score), (95_000, 108_500, true, all[0].score));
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
