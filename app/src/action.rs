//! The action of a highlight, for the montage: your elims in it, the teammates you
//! got back up with the defibrillator, and the cashouts you stole. It says when each
//! was and how far a cut round it can go; how long the cuts are is up to the page
//! (`pace` in ui/banner.js). They are those the highlight was found by
//! (`crate::moments`), each at its exact moment once the video was looked at for it
//! (`crate::beat`): all of them, in order, and the waiting between them is left out.

use serde::{Deserialize, Serialize};

use crate::beat::Beat;
use crate::session::{Event, EventKind, EventStatus, Match, Session};
use crate::types::Source;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    #[default]
    Elim,
    /// A teammate brought back with the defibrillator. One you hold a key for isn't.
    Save,
    /// A cashout stolen: the moment it goes through, not the seconds before.
    Steal,
}

impl What {
    pub(crate) fn is_elim(&self) -> bool {
        *self == What::Elim
    }
}

/// Something of yours, at the time it has in the report.
#[derive(Debug, Clone, PartialEq)]
pub struct Deed {
    pub t_ms: i64,
    /// The first time any of it was read: the pop-up of an elim can be before that.
    pub seen_ms: i64,
    pub what: What,
    /// Of an elim: who it was.
    pub name: Option<String>,
    /// The report is sure of what it was. A revive whose icon in the feed wasn't read is
    /// a save only once the video shows the defibrillator's number go down for it.
    pub sure: bool,
}

/// One of them, or some that follow each other quickly.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Action {
    /// The first and the last of them; as long as that isn't known exactly, the
    /// earliest and the latest it can be.
    pub first_ms: i64,
    pub at_ms: i64,
    /// From when to when a cut round them can go: you're up, no scoreboard, the
    /// round is on, the pop-up of the one before is gone and the next one isn't there yet.
    pub open_ms: i64,
    pub clear_ms: i64,
    pub elims: usize,
    /// All of them, elims too.
    pub deeds: usize,
    /// Each of them: its time in the report, and when it really was. A name is read up to
    /// two seconds later, which can be after the cut.
    pub each: Vec<(i64, i64)>,
}

/// Those this close together stay together: two elims, an elim and a save, a steal and
/// an elim. A name can wait that long behind the one before it: they stand 2.1 s each.
/// The time between others is left out.
const LINK_MS: i64 = 3_000;
/// Of a cut there has to be at least this much before the first of them and after the last.
const BEFORE_MS: i64 = 600;
const AFTER_MS: i64 = 400;
/// The name of who it was comes up 0.05 to 0.15 s after the elim. Later than this it
/// waited behind something else, and you don't see what happened.
const NAME_MS: i64 = 250;
/// Where the elim itself wasn't found: so long before its name.
const NAMED_MS: i64 = 80;
/// The game is read about once a second: what it says was up to twice this
/// before.
const READ_MS: i64 = 600;
/// Its pop-up can come this long after that.
const AFTER_READ_MS: i64 = 300;
/// A pop-up stands so long.
const TITLE_MS: i64 = 3_500;
/// The red bar of your death and its time in the report belong together this near.
const BAR_MS: std::ops::RangeInclusive<i64> = -2_500..=700;
/// A death known only from the feed was up to this long before its time there, and
/// keeps you away this long.
const DEATH_READ_MS: i64 = 1_200;
const DEAD_MS: i64 = 8_000;
/// A scoreboard is up this long before and after it was read.
const BOARD_MS: i64 = 700;
/// "QUALIFIED" or "KNOCKED OUT" came up to this long before the picker takes a round
/// to be over (22 of 24 rounds looked at).
const WORDS_MS: i64 = 2_000;
/// The doors of a win start to close this long before the celebration shows.
pub(crate) const DOORS_MS: i64 = 1_600;

/// One with its moment.
#[derive(Debug, Clone, Copy)]
struct Timed {
    /// The earliest and the latest it can have been.
    from: i64,
    at: i64,
    /// Its name is gone by then.
    gone: i64,
    /// It came up at once.
    named: bool,
}

/// What a round leaves to be shown.
struct Free {
    /// Down from, to.
    down: Vec<(i64, i64)>,
    boards: Vec<i64>,
    over: i64,
}

impl Free {
    fn of(s: &Session, m: &Match, over: i64) -> Free {
        let bar = |t: i64| s.death_banners.iter().filter(|b| b.fresh != Some(false) && BAR_MS.contains(&(b.start_ms - t))).max_by_key(|b| b.end_ms - b.start_ms);
        let died = m.events.iter().filter(|e| e.kind == EventKind::Death && crate::moments::counted(e)).map(|e| e.t_ms);
        let doors = s.stage.as_ref().and_then(|x| x.winners).map(|w| w.0 - DOORS_MS);
        Free {
            down: died.map(|t| bar(t).map_or((t - DEATH_READ_MS, t + DEAD_MS), |b| (b.start_ms, b.end_ms))).collect(),
            boards: m.scoreboards.iter().map(|b| b.t_ms).chain(m.roster_reads.iter().map(|b| b.t_ms)).collect(),
            over: doors.filter(|d| *d > m.started_ms).map_or(over - WORDS_MS, |d| d.min(over - WORDS_MS)),
        }
    }

    /// The free stretch `t` is in; None: it isn't in one.
    fn round(&self, t: i64) -> Option<(i64, i64)> {
        let blocked = self.down.iter().copied().chain(self.boards.iter().map(|b| (b - BOARD_MS, b + BOARD_MS))).chain([(self.over, i64::MAX)]);
        let (mut from, mut to) = (0, i64::MAX);
        for (a, z) in blocked {
            if a <= t && t < z {
                return None;
            }
            if a > t {
                to = to.min(a);
            } else {
                from = from.max(z);
            }
        }
        Some((from, to))
    }
}

/// The action of the highlight whose acts are `own`, out of all your deeds in its
/// round. `over`: when the round's clock ran out, about. One of it is left out only
/// when nothing of it is on the screen, when you're down, the board is open or the round
/// is over there, or when it's an elim alone and its name didn't come up at once.
pub(crate) fn of(s: &Session, m: &Match, all: &[Deed], own: (i64, i64), over: i64) -> Vec<Action> {
    let mut deeds: Vec<(bool, bool, Timed, (i64, i64))> = all.iter().filter_map(|e| {
        let t = timed(e, known(s, e))?;
        let each = (e.t_ms, e.t_ms.clamp(t.from, t.at));
        Some(((own.0..=own.1).contains(&e.t_ms), e.what.is_elim(), t, each))
    }).collect();
    deeds.sort_by_key(|e| e.2.at);
    let free = Free::of(s, m, over);
    // Each with where its free stretch ends, and whether its first one's name came at once.
    let mut out: Vec<(Action, i64, bool)> = Vec::new();
    for (i, (mine, elim, e, each)) in deeds.iter().enumerate() {
        // As long as nothing else of yours happens.
        let clear = |to: i64| deeds.get(i + 1).map_or(to, |n| to.min(n.2.from.max(e.at + LINK_MS)));
        if let Some((a, to, _)) = out.last_mut().filter(|(a, to, _)| e.from - a.at_ms <= LINK_MS && to - e.at >= AFTER_MS) {
            (a.at_ms, a.clear_ms, a.elims, a.deeds) = (e.at, clear(*to), a.elims + *elim as usize, a.deeds + 1);
            a.each.push(*each);
            continue;
        }
        let Some((from, to)) = free.round(e.from).filter(|_| *mine) else { continue };
        // Not in the middle of the pop-up before it, unless there's no room without.
        let open = deeds[..i].iter().map(|b| b.2.gone).filter(|g| e.from - g >= BEFORE_MS).max().map_or(from, |g| g.max(from));
        if e.from - open >= BEFORE_MS && to - e.at >= AFTER_MS {
            out.push((Action { first_ms: e.from, at_ms: e.at, open_ms: open, clear_ms: clear(to), elims: *elim as usize, deeds: 1, each: vec![*each] }, to, e.named));
        }
    }
    // Of quick ones the names wait for each other: those are always in it.
    out.into_iter().filter(|(a, _, named)| *named || a.deeds > 1).map(|a| a.0).collect()
}

/// Which of them have to be looked at for the action of a highlight, from its first
/// act to its end, to be exact: its own, and those just before and after it.
pub(crate) fn wanted(s: &Session, all: &[Deed], (from, to): (i64, i64)) -> Vec<Deed> {
    all.iter().filter(|e| e.t_ms > from - TITLE_MS && e.t_ms < to + 2 * READ_MS && known(s, e).is_none_or(|b| !b.now())).map(|e| Deed { seen_ms: first_read(s, e), ..e.clone() }).collect()
}

/// When its pop-up was first read. The report has an elim at its row in the feed, and
/// that pop-up as a repeat of it.
fn first_read(s: &Session, e: &Deed) -> i64 {
    let up = e.t_ms - crate::pairing::HEAD_SPAN_MS..e.t_ms;
    let own = |x: &&Event| x.kind == EventKind::Elim && x.status == EventStatus::Duplicate && x.source == Source::Popup && e.name.is_some() && x.detail == e.name && up.contains(&x.t_ms);
    let first = s.matches.iter().flat_map(|m| &m.events).filter(own).map(|x| x.t_ms).min();
    first.filter(|_| e.what.is_elim()).unwrap_or(e.t_ms)
}

fn known<'a>(s: &'a Session, e: &Deed) -> Option<&'a Beat> {
    s.beats.iter().find(|b| b.right() && b.is_of(e))
}

/// None: it was looked for, and nothing of it is on the screen.
fn timed(e: &Deed, b: Option<&Beat>) -> Option<Timed> {
    let Some(b) = b else { return e.sure.then_some(Timed { from: e.t_ms - 2 * READ_MS, at: e.t_ms + AFTER_READ_MS, gone: e.t_ms + AFTER_READ_MS + TITLE_MS, named: true }) };
    if !e.what.is_elim() {
        return b.hit_ms.map(|at| Timed { from: at, at, gone: at + TITLE_MS, named: true });
    }
    // Without a name on time it was read off the feed.
    let at = b.hit_ms.or(b.up_ms.map(|up| if up <= e.t_ms { up - NAMED_MS } else { e.t_ms - READ_MS }))?;
    Some(Timed { from: at, at, gone: b.gone_ms.unwrap_or(b.up_ms.unwrap_or(at) + TITLE_MS), named: b.up_ms.is_some_and(|up| up - at <= NAME_MS) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::moments::tests::{cash, event, game, revive};
    use crate::session::DeathBanner;

    /// When it really was, and its name came up and went.
    type Seen = (Option<i64>, Option<i64>, Option<i64>);
    /// A game with your elims at these times; None: not looked at yet.
    fn with(elims: &[(i64, Option<Seen>)]) -> Session {
        let mut s = game();
        for ((t, seen), who) in elims.iter().zip(["P1", "P2", "P3", "O1", "P1", "P2", "P3", "O1"]) {
            event(&mut s, *t, EventKind::Elim, who);
            s.beats.extend(seen.map(|(hit, up, gone)| Beat::new(*t, hit, up, gone)));
        }
        s
    }
    /// Seen at `hit`, its name right after it.
    fn seen(t: i64, hit: i64, gone: i64) -> (i64, Option<Seen>) {
        (t, Some((Some(hit), Some(hit + 100), Some(gone))))
    }
    fn two() -> Session {
        with(&[seen(100_000, 99_100, 102_600), seen(110_000, 109_600, 113_100)])
    }
    fn actions(s: &Session) -> Vec<Action> {
        crate::moments::find(s, &[(0, 1_000_000)]).into_iter().flat_map(|m| m.action).collect()
    }
    /// The first one, the last one, elims.
    fn cuts(s: &Session) -> Vec<(i64, i64, usize)> {
        actions(s).iter().map(|a| (a.first_ms, a.at_ms, a.elims)).collect()
    }
    /// From when to when a cut can go.
    fn room(s: &Session) -> Vec<(i64, i64)> {
        actions(s).iter().map(|a| (a.open_ms, a.clear_ms)).collect()
    }
    fn rough(s: &Session) -> bool {
        crate::moments::find(s, &[(0, 1_000_000)])[0].rough
    }

    #[test]
    fn each_elim_is_where_it_was_and_has_the_time_until_the_next() {
        let s = two();
        assert_eq!(cuts(&s), [(99_100, 99_100, 1), (109_600, 109_600, 1)]);
        assert_eq!(room(&s), [(0, 109_600), (102_600, 891_000)], "not into the next one, nor with the name before it");
        assert!(!rough(&s));
    }
    #[test]
    fn not_looked_at_yet_it_can_have_been_a_while() {
        let s = with(&[(100_000, None), (110_000, None)]);
        assert_eq!(cuts(&s), [(98_800, 100_300, 1), (108_800, 110_300, 1)]);
        assert_eq!(actions(&s)[0].each, [(100_000, 100_000)]);
        assert!(rough(&s));
        // An older version looked at it, but not for this.
        let mut s = s;
        s.beats = [100_000, 110_000].map(|t| serde_json::from_value(serde_json::json!({ "read_ms": t, "up_ms": t })).unwrap()).into();
        assert!(rough(&s));
        assert_eq!(cuts(&s)[0], (98_800, 100_300, 1));
    }
    #[test]
    fn where_the_marks_werent_found_it_is_right_before_its_name() {
        let s = with(&[(100_000, Some((None, Some(99_200), Some(102_600)))), seen(110_000, 109_600, 113_100)]);
        assert_eq!(cuts(&s)[0], (99_120, 99_120, 1));
        assert_eq!(actions(&s)[0].each, [(100_000, 99_120)], "the montage finds it in the report by its time there");
        assert!(!rough(&s), "and it isn't looked for again");
    }
    #[test]
    fn those_that_follow_at_once_stay_together() {
        let s = with(&[seen(100_000, 99_500, 101_600), seen(102_900, 102_500, 104_600), seen(106_000, 105_501, 107_600)]);
        assert_eq!(actions(&s)[0].each, [(100_000, 99_500), (102_900, 102_500)]);
        assert_eq!(cuts(&s), [(99_500, 102_500, 2), (105_501, 105_501, 1)]);
    }
    /// Without the name at once you see somebody shot at, and then nothing.
    #[test]
    fn an_elim_whose_name_came_late_or_never_isnt_in_it() {
        for name in [Some(99_351), None] {
            assert_eq!(cuts(&with(&[(100_000, Some((Some(99_100), name, None))), seen(110_000, 109_600, 113_100)])), [(109_600, 109_600, 1)], "{name:?}");
        }
        assert_eq!(cuts(&with(&[(100_000, Some((Some(99_100), Some(99_350), None))), seen(110_000, 109_600, 113_100)])).len(), 2);
    }
    /// The cut the owner saw, December 25: the second one's name waited behind the
    /// first one's, and the film cut away right before it.
    #[test]
    fn but_right_after_another_one_its_name_may_wait() {
        let late = |name| with(&[seen(100_674, 100_240, 102_406), (101_736, Some((Some(101_300), name, None)))]);
        assert_eq!(cuts(&late(Some(102_573))), [(100_240, 101_300, 2)]);
        assert_eq!(cuts(&late(None)), [(100_240, 101_300, 2)]);
    }
    /// The best kind of play there is. Names stand 2.1 s each while others wait, so of a
    /// quick run only the first one's comes up at once.
    #[test]
    fn a_quick_run_is_always_in_it_whole_looked_at_or_not() {
        for (n, apart) in [(5, 1_000), (5, 1_500), (6, 1_200), (7, 1_400), (4, 600), (5, 1_900)] {
            let at = |i: i64| 100_000 + i * apart;
            let up = |i: i64| (0..=i).map(|k| at(k) + 100 + (i - k) * 2_100).max().unwrap();
            // Found is only a name that comes up soon enough after it was read.
            let name = |i: i64| Some(up(i)).filter(|u| u - at(i) < 2_400);
            let s = with(&(0..n).map(|i| (at(i) + 700, Some((Some(at(i)), name(i), name(i).map(|u| u + 2_100))))).collect::<Vec<_>>());
            assert_eq!(cuts(&s), [(at(0), at(n - 1), n as usize)], "{n} at {apart}");
            let l = cuts(&with(&(0..n).map(|i| (at(i) + 700, None)).collect::<Vec<_>>()));
            assert_eq!(l, [(at(0) - 500, at(n - 1) + 1_000, n as usize)], "{n} at {apart}, not looked at yet");
        }
    }
    #[test]
    fn a_quick_run_doesnt_need_its_first_name_or_every_one_in_the_middle() {
        let s = |first, middle| cuts(&with(&[(100_000, Some((Some(99_100), first, None))), (101_000, Some(middle)), (102_000, Some((Some(101_300), None, None)))]));
        assert_eq!(s(Some(99_800), (Some(100_200), None, None)), [(99_100, 101_300, 3)], "another title was there");
        // Counted twice in the report, or not to be seen: it isn't one, but takes nothing with it.
        assert_eq!(s(Some(99_200), (None, None, None)), [(99_100, 101_300, 2)]);
    }
    #[test]
    fn a_cut_can_start_under_the_name_before_it_only_when_there_is_no_room_without() {
        let s = |gone| room(&with(&[seen(100_000, 99_000, gone), seen(103_000, 102_700, 106_200)]))[1].0;
        assert_eq!(s(102_000), 102_000);
        assert_eq!(s(102_200), 0);
    }

    /// A teammate brought back by you: with the defibrillator, by its row in the feed.
    fn save(s: &mut Session, t: i64, made: Option<&str>) {
        revive(s, t, "Me", "Ann");
        s.matches[0].kills.last_mut().unwrap().made = made.map(Into::into);
    }
    fn steal(s: &mut Session, t: i64) {
        cash(s, t, "cashout_stolen", "you", 20_000, None);
    }
    /// Looked at, and found at `hit`.
    fn found(s: &mut Session, what: What, t: i64, hit: Option<i64>) {
        s.beats.push(Beat::at(&Deed { t_ms: t, seen_ms: t, what, name: None, sure: true }, hit));
    }
    /// The first one, the last one, elims, all of them.
    fn all(s: &Session) -> Vec<(i64, i64, usize, usize)> {
        actions(s).iter().map(|a| (a.first_ms, a.at_ms, a.elims, a.deeds)).collect()
    }
    #[test]
    fn a_save_right_after_an_elim_is_in_its_cut_and_later_it_has_its_own() {
        let s = |hit| {
            let mut s = two();
            save(&mut s, 113_500, Some("defibrillator"));
            found(&mut s, What::Save, 113_500, Some(hit));
            all(&s)
        };
        assert_eq!(s(112_600), [(99_100, 99_100, 1, 1), (109_600, 112_600, 1, 2)]);
        assert_eq!(s(112_601), [(99_100, 99_100, 1, 1), (109_600, 109_600, 1, 1), (112_601, 112_601, 0, 1)]);
    }
    #[test]
    fn a_steal_and_the_elim_right_after_it_stay_together() {
        let mut s = with(&[seen(100_000, 99_100, 102_600), seen(105_000, 104_600, 107_100)]);
        steal(&mut s, 103_000);
        found(&mut s, What::Steal, 103_000, Some(102_300));
        assert_eq!(all(&s), [(99_100, 99_100, 1, 1), (102_300, 104_600, 1, 2)]);
    }
    /// December 22, 20:23: two elims, a teammate brought back and the cashout they were
    /// for. Only the elims were in the film.
    #[test]
    fn everything_the_play_led_to_is_in_it_in_order_without_the_waiting() {
        let mut s = with(&[seen(100_000, 99_100, 102_000), seen(104_100, 103_500, 105_600)]);
        save(&mut s, 106_100, Some("defibrillator"));
        found(&mut s, What::Save, 106_100, Some(105_400));
        steal(&mut s, 113_900);
        found(&mut s, What::Steal, 113_900, Some(113_000));
        assert_eq!(all(&s), [(99_100, 99_100, 1, 1), (103_500, 105_400, 1, 2), (113_000, 113_000, 0, 1)]);
        assert!(!rough(&s));
    }
    /// December 24, 22:15: somebody was brought back 9 s before the first elim.
    #[test]
    fn one_before_the_first_elim_is_looked_for_too() {
        let mut s = two();
        save(&mut s, 91_000, Some("defibrillator"));
        let l = |s: &Session| crate::moments::to_look_at(s, &crate::moments::find(s, &[(0, 1_000_000)])[0]);
        assert!(rough(&s));
        assert_eq!(l(&s), [Deed { t_ms: 91_000, seen_ms: 91_000, what: What::Save, name: None, sure: true }]);
        found(&mut s, What::Save, 91_000, Some(90_200));
        assert!(!rough(&s) && l(&s).is_empty());
        assert_eq!(all(&s)[0], (90_200, 90_200, 0, 1));
    }
    #[test]
    fn one_not_found_or_not_surely_yours_isnt_in_it_and_takes_nothing_with_it() {
        let s = |f: &dyn Fn(&mut Session)| {
            let mut s = two();
            f(&mut s);
            all(&s)
        };
        assert_eq!(s(&|s| save(s, 112_000, None)), s(&|_| {}), "not to be told, not looked at yet");
        assert_eq!(s(&|s| {
            save(s, 112_000, None);
            found(s, What::Save, 112_000, None);
        }), s(&|_| {}), "held a key for it");
        assert_eq!(s(&|s| cash(s, 112_000, "cashout_stolen", "teammate", 20_000, None)), s(&|_| {}), "a teammate's");
        assert_eq!(s(&|s| {
            save(s, 112_000, Some("defibrillator"));
            found(s, What::Save, 112_000, None);
        }), s(&|_| {}));
        let mut s = two();
        save(&mut s, 112_000, Some("defibrillator"));
        assert!(rough(&s), "it's looked for first");
        found(&mut s, What::Elim, 112_000, Some(111_000));
        assert!(rough(&s), "an elim at the same time is something else");
    }
    /// Nozomi 2026-12-27 19:30: an elim, and 2 s later a teammate back up. The feed's icon
    /// wasn't read, and the cut ended before it.
    #[test]
    fn a_revive_whose_icon_wasnt_read_is_a_save_once_the_video_shows_it() {
        let mut s = two();
        save(&mut s, 112_000, None);
        assert!(rough(&s), "it's looked for");
        found(&mut s, What::Save, 112_000, Some(111_400));
        assert!(!rough(&s));
        assert_eq!(all(&s), [(99_100, 99_100, 1, 1), (109_600, 111_400, 1, 2)]);
    }
    #[test]
    fn down_with_the_board_open_or_over_there_is_none() {
        let both = |f: &dyn Fn(&mut Session)| {
            let mut s = two();
            f(&mut s);
            cuts(&s).iter().map(|c| c.0).collect::<Vec<_>>()
        };
        let down = |s: &mut Session, t: i64, up_again: i64| {
            event(s, t + 900, EventKind::Death, "Me");
            s.death_banners.push(DeathBanner { start_ms: t, end_ms: up_again, fresh: Some(true), killer: None });
        };
        assert_eq!(both(&|_| {}), [99_100, 109_600]);
        assert_eq!(both(&|s| down(s, 109_900, 118_000)), [99_100], "it can't be seen anymore");
        assert_eq!(both(&|s| down(s, 110_100, 118_000)), [99_100, 109_600], "long enough");
        assert_eq!(both(&|s| down(s, 90_000, 98_800)), [109_600], "not up yet");
        assert_eq!(both(&|s| s.matches[0].roster_reads.push(crate::lobby::RosterRead { t_ms: 109_000, rows: vec![], teams: vec![] })), [99_100]);
        // The round's end is read off the screens about 7 s after its clock, and the
        // words come up to 2 s before that.
        assert_eq!(both(&|s| s.matches[0].ended_ms = Some(118_900)), [99_100]);
        assert_eq!(both(&|s| s.matches[0].ended_ms = Some(119_000)), [99_100, 109_600]);
    }
    /// December 5 and 6: the last cut, longer than the others, ran into "KNOCKED OUT"
    /// 8.2 s before the round's end in the report.
    #[test]
    fn it_can_go_on_only_until_the_round_is_over_or_the_wins_own_doors_close() {
        let mut s = with(&[seen(880_000, 879_500, 883_000), seen(888_000, 887_600, 890_000)]);
        assert_eq!(room(&s)[1].1, 891_000);
        s.stage = Some(serde_json::from_value(serde_json::json!({ "version": 1, "intros": [], "winners": [892_000, 899_000] })).unwrap());
        assert_eq!(room(&s)[1].1, 892_000 - DOORS_MS);
    }
    #[test]
    fn looked_at_are_its_own_and_the_ones_right_beside_it() {
        let mut s = with(&[(97_000, None), (100_000, None), (110_000, None), (200_000, None)]);
        s.matches[0].events[1].status = EventStatus::Unverified;
        let all = crate::moments::find(&s, &[(0, 1_000_000)]);
        let l = crate::moments::to_look_at(&s, &all[0]);
        assert_eq!(l.iter().map(|a| a.t_ms).collect::<Vec<_>>(), [97_000, 100_000, 110_000]);
        s.beats = l.iter().map(|e| Beat::new(e.t_ms, None, None, None)).collect();
        assert!(!rough(&s), "found or not, once");
        assert!(crate::moments::to_look_at(&s, &all[0]).is_empty());
    }
    /// Las Vegas Stadium, December 6, 18:03: the feed was read a second after the pop-up.
    #[test]
    fn it_was_first_read_when_its_pop_up_was() {
        let mut s = with(&[(100_000, None), (110_000, None)]);
        for (t, who, source, status) in [
            (99_000, "P1", Source::Popup, EventStatus::Duplicate),
            (99_500, "P1", Source::Popup, EventStatus::Duplicate),
            (96_400, "P1", Source::Popup, EventStatus::Duplicate),
            (109_000, "P1", Source::Popup, EventStatus::Duplicate),
            (108_000, "P2", Source::Killfeed, EventStatus::Duplicate),
            (107_000, "P2", Source::Popup, EventStatus::Misread),
        ] {
            let n = event(&mut s, t, EventKind::Elim, who);
            (s.matches[0].events[n].source, s.matches[0].events[n].status) = (source, status);
        }
        let l = crate::moments::to_look_at(&s, &crate::moments::find(&s, &[(0, 1_000_000)])[0]);
        assert_eq!(l.iter().map(|d| (d.t_ms, d.seen_ms)).collect::<Vec<_>>(), [(100_000, 99_000), (110_000, 110_000)]);
    }
    /// December 4: the board opened 0.7 s after the second of two quick elims.
    #[test]
    fn one_with_no_room_until_it_is_known_exactly_is_still_looked_at() {
        let mut s = with(&[(100_000, None), (101_700, None)]);
        s.matches[0].roster_reads.push(crate::lobby::RosterRead { t_ms: 102_400, rows: vec![], teams: vec![] });
        assert!(rough(&s) && actions(&s).iter().all(|a| a.elims < 2));
        s.beats = [(100_000, 99_300), (101_700, 100_800)].map(|(t, hit)| Beat::new(t, Some(hit), Some(hit + 100), Some(hit + 1_500))).into();
        assert_eq!(cuts(&s), [(99_300, 100_800, 2)]);
    }
}
