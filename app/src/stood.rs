//! How your team stood: how many of you were down while a cashout was stolen from
//! you, and what followed when the first of you went down. Worked out afresh from
//! a round's story (`crate::story`): nothing is read for it, nothing is kept.
//!
//! It says how you stood while something happened, never that it happened because
//! of it: somebody down also means that a fight is on. It never says who was
//! first. And it says nothing when it isn't sure, in Quick Cash, without the
//! teams' cash, and in a round somebody of yours joined late or left.

use serde::Serialize;

use crate::lobby::OWN_SLOT;
use crate::session::{Match, Session};
use crate::story::{Fact, Life, State, Story, What};
use crate::types::EndKind;

/// A steal takes 6 to 7 s: what is said of it was so from its first moment to its last.
const STEAL_MS: i64 = 6_000;
const LAST_MS: i64 = 500;
/// A line of the kill feed is up for 7 to 8 s. With the screen covered this long
/// (a window over the game) one can have come and gone unseen.
const LINE_MS: i64 = 6_000;
/// And this long is no flicker of the bar: the cash list wasn't seen either.
const COVER_MS: i64 = 1_000;
/// Nobody is down longer than this.
const DOWN_MS: i64 = 31_000;
/// The first one down and the others: a trade's lines come up this far apart.
const SAME_MS: i64 = 1_500;
/// His bar goes, and may flicker, for this long after his line.
const SETTLED_MS: i64 = 2_000;
/// One wipe, told by its line and by its countdown.
const ONE_WIPE_MS: i64 = 10_000;
/// For the line over the recap: so many of them, and at least half.
const OFTEN: usize = 3;

/// How many of your team were down, of how many: `down` all the time, `most` at
/// some moment of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Stood {
    pub down: usize,
    pub most: usize,
    pub of: usize,
}

/// A cashout `team` stole from you, and how you stood while they did.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Lost {
    pub t_ms: i64,
    pub team: String,
    #[serde(flatten)]
    pub stood: Stood,
}

/// How often one of you went down first, and how often then the whole team.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Followed {
    pub first: usize,
    pub wiped: usize,
    pub of: usize,
}

/// What a round's recap and timeline may say.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct HowYouStood {
    pub lost: Vec<Lost>,
    /// Only for a round you went out in, when it was often so and all of them are sure.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub followed: Option<Followed>,
}

/// Of each round.
pub fn of(s: &Session) -> Vec<HowYouStood> {
    let one = |m: &Match| {
        let (st, eyes) = (Story::of(s, m), Eyes::of(s, m));
        HowYouStood { lost: eyes.lost(&st), followed: eyes.followed(&st).filter(|_| m.end_kind == Some(EndKind::Out)) }
    };
    s.matches.iter().map(one).collect()
}

/// What is known of a round's seeing: how many you are, and when the screen was
/// covered. How many: None where nothing is said at all.
pub struct Eyes {
    of: Option<usize>,
    /// None: no health bars in the report, so it isn't known.
    covered: Option<Vec<(i64, i64)>>,
}

/// The first of you down: when, and whether then all of you were up again (or
/// the team wiped). None: the round was over before.
struct First {
    up_again: Option<bool>,
    sure: bool,
}

impl Eyes {
    pub fn of(s: &Session, m: &Match) -> Eyes {
        let own = || m.lobby.mates().chain(m.lobby.players.iter().filter(|p| p.is_player));
        let small = matches!(m.cash.teams.len(), 2 | 4) && s.mode.as_deref() != Some("Quick Cash");
        let there = own().all(|p| p.left_ms.is_none() && p.joined_ms.is_none());
        let of = Some(own().count()).filter(|n| small && there && matches!(n, 2 | 3) && !m.lobby.me().is_empty());
        Eyes { of, covered: covered(s, m) }
    }

    fn hidden(&self, from: i64, to: i64) -> bool {
        self.covered.as_ref().is_none_or(|c| c.iter().any(|x| x.1 - x.0 >= LINE_MS && x.1 > from && x.0 < to))
    }

    /// Each state of yours, as it is from `from` on and as it changes until `to`.
    /// While your team's countdown runs all are down, also one whose fall wasn't read.
    fn states<'a>(&self, st: &'a Story, from: i64, to: i64) -> Vec<(i64, Vec<State>)> {
        let own: Vec<_> = st.lives.iter().filter(|l| l.team == OWN_SLOT).collect();
        if self.of != Some(own.len()) {
            return Vec::new();
        }
        let away: Vec<(i64, i64)> = st.facts.iter().filter(|f| f.what == What::Wipe && f.on_team.as_deref() == Some(OWN_SLOT)).filter_map(|f| Some((f.t_ms, f.back_ms?))).collect();
        let mut at: Vec<i64> = own.iter().flat_map(|l| l.is.iter().map(|x| x.0)).chain(away.iter().flat_map(|x| [x.0, x.1])).filter(|t| (from + 1..=to).contains(t)).chain([from]).collect();
        at.sort();
        at.dedup();
        let is = |t: i64, l: &Life| if away.iter().any(|x| (x.0..x.1).contains(&t)) { State::Down } else { l.at(t) };
        at.into_iter().map(|t| (t, own.iter().map(|l| is(t, l)).collect())).collect()
    }

    /// How you stood while a cashout was stolen that was theirs at `t`. Neither up
    /// nor down: all of you up at one moment of it, somebody down at another.
    pub fn stood(&self, st: &Story, t: i64) -> Option<Stood> {
        let of = self.of?;
        // Covered in the middle of it (the replay of your death), it was theirs at
        // some moment of that, and a fall in it is known only after.
        let cover = self.covered.iter().flatten().filter(|x| x.1 > t - STEAL_MS && x.0 < t).map(|x| x.0).min();
        let all = self.states(st, cover.map_or(t, |c| c.min(t)) - STEAL_MS, t - LAST_MS);
        let is = |x: &(i64, Vec<State>), s: State| x.1.iter().filter(|y| **y == s).count();
        if all.is_empty() || all.iter().any(|x| is(x, State::Unknown) > 0) {
            return None;
        }
        let (least, most) = (all.iter().map(|x| is(x, State::Down)).min()?, all.iter().map(|x| is(x, State::Down)).max()?);
        // Nobody of a wiped team can go down unseen, or be brought back.
        let seen = least == of || (cover.is_none() && !self.hidden(t - DOWN_MS, t));
        (seen && (least > 0 || most == 0)).then_some(Stood { down: least, most, of })
    }

    fn lost(&self, st: &Story) -> Vec<Lost> {
        let steal = |f: &&Fact| f.what == What::Steal && f.on_team.as_deref() == Some(OWN_SLOT);
        st.facts.iter().filter(steal).filter_map(|f| Some(Lost { t_ms: f.t_ms, team: f.team.clone()?, stood: self.stood(st, f.t_ms)? })).collect()
    }

    /// From the first of you going down while the others were up, until all of you
    /// are up again or the whole team is down.
    fn firsts(&self, st: &Story) -> Vec<First> {
        let on_you = |f: &&Fact| f.on_team.as_deref() == Some(OWN_SLOT);
        let mut wipes: Vec<i64> = st.facts.iter().filter(on_you).filter(|f| f.what == What::Wipe).map(|f| f.t_ms).collect();
        wipes.dedup_by(|b, a| *b - *a <= ONE_WIPE_MS);
        let mut out = Vec::new();
        let mut until = i64::MIN;
        for f in st.facts.iter().filter(on_you).filter(|f| matches!(f.what, What::Elim | What::Fell)) {
            let Some(who) = f.on.as_deref().filter(|_| f.t_ms >= until) else { continue };
            let others: Vec<State> = st.lives.iter().filter(|l| l.team == OWN_SLOT && l.player != who).map(|l| l.at(f.t_ms - SAME_MS)).collect();
            if self.of != Some(others.len() + 1) || others.contains(&State::Down) {
                continue;
            }
            let wipe = wipes.iter().copied().find(|w| *w >= f.t_ms - SAME_MS);
            let after = self.states(st, f.t_ms + SETTLED_MS, wipe.unwrap_or(st.to_ms) - 1);
            let up = after.iter().find(|x| x.1.iter().all(|s| *s == State::Up)).map(|x| x.0).filter(|t| wipe.is_none_or(|w| *t < w));
            until = up.or(wipe).unwrap_or(st.to_ms);
            // With nobody known to be down, all of you may have been up before.
            let maybe_up = after.iter().any(|x| x.0 < until && !x.1.contains(&State::Down));
            let sure = !others.contains(&State::Unknown) && !maybe_up && !self.hidden(f.t_ms - LINE_MS, until);
            out.push(First { up_again: up.map(|_| true).or(wipe.map(|_| false)), sure });
        }
        out
    }

    /// For Progress: each time one of you went down first whether all of you were
    /// up again, the sure ones.
    pub fn up_again(&self, st: &Story) -> Vec<bool> {
        self.firsts(st).iter().filter(|f| f.sure).filter_map(|f| f.up_again).collect()
    }

    fn followed(&self, st: &Story) -> Option<Followed> {
        let all = self.firsts(st);
        let wiped = all.iter().filter(|f| f.up_again == Some(false)).count();
        (all.iter().all(|f| f.sure) && wiped >= OFTEN && wiped * 2 >= all.len()).then_some(Followed { first: all.len(), wiped, of: self.of? })
    }
}

/// When something was over the game: neither your health bar is there nor the red
/// banner you have while you are down.
fn covered(s: &Session, m: &Match) -> Option<Vec<(i64, i64)>> {
    let own: Vec<(i64, bool)> = m.health.own.iter().map(|x| (m.health.from_ms + x.0 as i64 * 100, x.1 >= 0)).collect();
    let end = own.last()?.0.max(m.ended_ms.or(s.ended_ms).unwrap_or(0));
    let mut out = Vec::new();
    for (i, &(from, _)) in own.iter().enumerate().filter(|x| !x.1.1) {
        let to = own.get(i + 1).map_or(end, |x| x.0);
        let mut at = from;
        for b in s.death_banners.iter().filter(|b| b.end_ms > from && b.start_ms < to) {
            out.push((at, b.start_ms));
            at = at.max(b.end_ms);
        }
        out.push((at, to));
    }
    out.retain(|x| x.1 - x.0 >= COVER_MS);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hp::Health;
    use crate::moments::tests::{revive, row, wipe};
    use crate::session::DeathBanner;
    use crate::story::tests::{NONE, cashout, down, knockout};

    /// A round of 15 minutes with a cashout of yours that pink steals at 5:00. All
    /// bars are there but for whoever is down: (name, from, to) in seconds.
    fn stolen(falls: &[(&str, i64, i64)]) -> Session {
        let mut s = knockout([&[(1, 0, 0), (200, 4_000, 18_000), (300, 4_000, 0)], NONE, &[(1, 0, 0), (300, 1_000, 18_000)], NONE]);
        cashout(&mut s, 18_000, &[(OWN_SLOT, 200, 299), ("pink", 300, 330)], Some(331));
        let bar = |name: &str, full: i16| {
            let of = falls.iter().filter(|f| f.0 == name).flat_map(|f| [(f.1 as i32 * 10, -1), (f.2 as i32 * 10, full)]);
            [(0, full)].into_iter().chain(of).collect::<Vec<_>>()
        };
        s.matches[0].health = Health { from_ms: 0, own: bar("Me", 250), mates: vec![bar("Ann", 100), bar("Bob", 100)] };
        for f in falls {
            row(&mut s, f.1 * 1_000 + 500, "P1", f.0);
            if f.0 == "Me" {
                s.death_banners.push(DeathBanner { start_ms: f.1 * 1_000, end_ms: f.2 * 1_000, fresh: Some(true), killer: None });
            }
        }
        s
    }
    /// Down of how many, where that was so all the time.
    fn at(s: &Session) -> Option<(usize, usize)> {
        assert!(of(s)[0].lost.iter().all(|x| x.stood.down == x.stood.most));
        down_of(s)
    }
    fn down_of(s: &Session) -> Option<(usize, usize)> {
        let l = &of(s)[0].lost;
        l.first().map(|x| {
            assert_eq!((l.len(), x.team.as_str(), x.t_ms), (1, "pink", 300_000));
            (x.stood.down, x.stood.of)
        })
    }

    #[test]
    fn how_many_were_down_while_a_cashout_was_stolen() {
        assert_eq!(at(&stolen(&[])), Some((0, 3)));
        assert_eq!(at(&stolen(&[("Ann", 285, 310)])), Some((1, 3)));
        assert_eq!(at(&stolen(&[("Ann", 285, 310), ("Me", 288, 312)])), Some((2, 3)));
        // One more in the middle of it: both are said.
        let s = stolen(&[("Ann", 285, 310), ("Me", 288, 312), ("Bob", 297, 314)]);
        assert_eq!(of(&s)[0].lost[0].stood, Stood { down: 2, most: 3, of: 3 });
        // Up first and down then, or the other way round: neither is so.
        assert_eq!(at(&stolen(&[("Ann", 297, 310)])), None);
        assert_eq!(at(&stolen(&[("Ann", 280, 297)])), None);
    }

    /// The countdown is enough, also with a fall nobody read.
    #[test]
    fn a_wiped_team_is_all_down() {
        let mut s = stolen(&[("Ann", 285, 317)]);
        down(&mut s, OWN_SLOT, 290, 316);
        assert_eq!(at(&s), Some((3, 3)));
        s.matches[0].health = Health::default();
        assert_eq!(at(&s), Some((3, 3)));
    }

    /// Las Vegas Stadium 2026-12-04 21:43, the final at 10:32: Steam was over the
    /// game for 10 s while you were down, and a teammate's fall was behind it.
    #[test]
    fn a_covered_kill_list_is_not_sure() {
        let mut s = stolen(&[("Me", 280, 311)]);
        assert_eq!(at(&s), Some((1, 3)));
        let mut again = s.death_banners[0].clone();
        (s.death_banners[0].end_ms, again.start_ms) = (283_000, 293_000);
        s.death_banners.push(again);
        assert_eq!(at(&s), None);
        // The replay of your death is shorter than a line is up.
        s.death_banners[1].start_ms = 288_000;
        assert_eq!(at(&s), Some((1, 3)));
        // No bars at all: nobody knows whether anything was over it.
        s.matches[0].health = Health::default();
        assert_eq!(at(&s), None);
    }

    /// Galaxy Estates 2026-12-22 20:31, the final at 2:42: they stole it and the last
    /// of you fell during the replay of your death; both are known only after it.
    #[test]
    fn a_steal_behind_your_replay_is_not_sure() {
        let mut s = stolen(&[("Ann", 285, 314), ("Me", 288, 316)]);
        assert_eq!(at(&s), Some((2, 3)));
        let mut again = s.death_banners[0].clone();
        (s.death_banners[0].end_ms, again.start_ms) = (294_000, 299_300);
        s.death_banners.push(again);
        assert_eq!(at(&s), None);
        // All of you down since before the replay: so they were, whenever it was.
        down(&mut s, OWN_SLOT, 286, 316);
        assert_eq!(at(&s), Some((3, 3)));
    }

    #[test]
    fn a_team_of_two_and_the_rounds_that_say_nothing() {
        let without = |s: &mut Session, name: &str| s.matches[0].lobby.players.retain(|p| p.name != name);
        let mut two = stolen(&[("Ann", 285, 310)]);
        without(&mut two, "Bob");
        assert_eq!(at(&two), Some((1, 2)));
        down(&mut two, OWN_SLOT, 290, 316);
        assert_eq!(at(&two), Some((2, 2)));

        let is = |f: fn(&mut Session)| {
            let mut s = stolen(&[("Ann", 285, 310)]);
            f(&mut s);
            at(&s)
        };
        assert_eq!(is(|_| ()), Some((1, 3)));
        assert_eq!(is(|s| s.matches[0].lobby.players[2].left_ms = Some(400_000)), None);
        assert_eq!(is(|s| s.matches[0].lobby.players[2].joined_ms = Some(100_000)), None);
        assert_eq!(is(|s| s.mode = Some("Quick Cash".into())), None);
        // Alone, or your name never read.
        assert_eq!(is(|s| s.matches[0].lobby.players.retain(|p| p.is_player || p.team.as_deref() != Some(OWN_SLOT))), None);
        assert_eq!(is(|s| s.matches[0].lobby.players[0].name.clear()), None);
    }

    /// What followed, for Progress and for the recap.
    fn then(s: &Session) -> (Vec<bool>, Option<(usize, usize)>) {
        let m = &s.matches[0];
        (Eyes::of(s, m).up_again(&Story::of(s, m)), of(s)[0].followed.map(|f| (f.first, f.wiped)))
    }

    #[test]
    fn one_down_and_then_all_up_again_or_all_down() {
        // Ann is brought back twice (once Bob went too, that is the same time), and
        // three times the rest followed.
        let mut falls = vec![("Ann", 20, 30), ("Ann", 60, 80), ("Bob", 65, 75)];
        for t in [400, 500, 600] {
            falls.extend([("Ann", t, t + 34), ("Me", t + 4, t + 34), ("Bob", t + 8, t + 34)]);
        }
        let mut s = stolen(&falls);
        for t in [30, 80, 75] {
            revive(&mut s, t * 1_000, "Me", if t == 75 { "Bob" } else { "Ann" });
        }
        for t in [400, 500, 600] {
            down(&mut s, OWN_SLOT, t + 8, t + 34);
            wipe(&mut s, (t + 8) * 1_000, OWN_SLOT, "pink");
        }
        assert_eq!(then(&s), (vec![true, true, false, false, false], None));
        s.matches[0].end_kind = Some(EndKind::Out);
        assert_eq!(then(&s).1, Some((5, 3)));
        s.matches[0].end_kind = Some(EndKind::Advance);
        assert_eq!(then(&s).1, None);
        // One of them not sure: the count isn't either. Progress leaves that one out.
        s.matches[0].end_kind = Some(EndKind::Out);
        s.matches[0].health.own.extend([(7_000, -1), (7_100, 250)]);
        s.matches[0].health.mates[0].extend([(7_050, -1), (7_120, 100)]);
        row(&mut s, 705_500, "P1", "Ann");
        revive(&mut s, 712_000, "Me", "Ann");
        assert_eq!(then(&s), (vec![true, true, false, false, false], None));
    }

    #[test]
    fn seldom_followed_is_no_sentence() {
        let mut s = stolen(&[("Ann", 20, 30), ("Ann", 60, 70), ("Ann", 100, 110), ("Ann", 400, 434), ("Me", 404, 434), ("Bob", 408, 434)]);
        s.matches[0].end_kind = Some(EndKind::Out);
        down(&mut s, OWN_SLOT, 408, 434);
        assert_eq!(then(&s), (vec![true, true, true, false], None));
        // The round is over with one of you down: neither.
        let mut s = stolen(&[("Ann", 880, 899)]);
        s.matches[0].health.mates[0].pop();
        assert_eq!(then(&s), (vec![], None));
    }
}
