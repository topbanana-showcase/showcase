//! Check the reads against the TAB board.
//!
//! The kill feed, the centre pop-ups and the death banner are the source;
//! the TAB board is a check, per round, from 0:
//!   * only boards read inside the round count, and of those the largest set
//!     whose numbers only go up (the odd read out loses, not the rest);
//!   * the totals come from the events;
//!   * where the board and the events disagree between two reads, that is a
//!     note on the round (`Stats::board_check`), never a made-up event. The
//!     two known gaps the board may fill (an assist while you were down, the
//!     death in the slow-motion knockout ending) are added by
//!     `session::reconcile_with_killfeed`, labelled "from the board".
//!
//! Before the footage read of the rounds has run (`board_gaps` false), the
//! events aren't in yet: the totals are the board's numbers then.
//! The function is idempotent: it resets derived state before recomputing.

use crate::lobby::{KillRec, LobbyPlayer, RosterRead, RosterRow};
use crate::session::{BoardFill, BoardGap, Event, EventKind, EventStatus, FillStat, Match, ScoreSnapshot, Stats};
use crate::types::{ScoreRow, Source};

const LATE_SLACK_MS: i64 = 12_000;
/// Teammate eliminations the killfeed may have missed, when bounding assists.
const ASSIST_SLACK: i64 = 4;
/// How long after a scoreboard read a "missed" event can still turn up (you
/// sat on the scoreboard while dead, so the death screen was read late).
const LATE_PAIR_MS: i64 = 30_000;
/// A board read this long after the round's end still shows that round (the
/// final numbers, before the next round or the results).
pub const BOARD_AFTER_END_MS: i64 = 30_000;

const CORE: [&str; 4] = ["elims", "deaths", "assists", "revives"];

#[cfg(test)]
pub fn recalibrate(m: &mut Match) {
    recalibrate_with(m, true)
}

/// One stretch between two accepted board reads (or the round's start and
/// the first read) for one number: how many more the board counts than the
/// events found there (`gap`, below 0 for fewer), and those events.
#[derive(Debug, Clone)]
pub struct BoardWindow {
    pub from_ms: i64,
    pub to_ms: i64,
    pub gap: i64,
    pub events: Vec<usize>,
}

/// The board windows of one number, counting the events `include` lets in.
/// An event read a little after the board that already counts it (the death
/// screen read late, the feed hidden while the board was open) goes with
/// that board.
pub fn board_windows(m: &Match, kind: EventKind, stat: &str, include: impl Fn(&Event) -> bool) -> Vec<BoardWindow> {
    let mut reads: Vec<(i64, i64)> = m.scoreboards.iter().filter(|s| !s.rejected).filter_map(|s| Some((s.t_ms, s.row.get(stat)?))).collect();
    reads.sort_by_key(|r| r.0);
    let times: Vec<Option<i64>> = m.events.iter().map(|e| (e.kind == kind && counts(e) && include(e)).then_some(e.t_ms)).collect();
    windows(m.started_ms, reads, &times)
}

/// The windows between `reads` (time, the board's number; in time order), with
/// what was found when (`None`: not one of these). `BoardWindow::events` are
/// places in `times`.
fn windows(started_ms: i64, reads: Vec<(i64, i64)>, times: &[Option<i64>]) -> Vec<BoardWindow> {
    let within = |i: usize, from: i64, to: i64| times[i].is_some_and(|t| t > from && t <= to);
    let mut used = vec![false; times.len()];
    let mut out: Vec<BoardWindow> = Vec::new();
    let (mut pt, mut pv) = (started_ms - 1, 0i64);
    for (n, &(t, v)) in reads.iter().enumerate() {
        let delta = v - pv;
        let mut idx: Vec<usize> = (0..times.len()).filter(|&i| !used[i] && within(i, pt, t)).collect();
        if (idx.len() as i64) < delta {
            let mut late: Vec<usize> = (0..times.len()).filter(|&i| !used[i] && within(i, t, t + LATE_SLACK_MS)).collect();
            late.sort_by_key(|&i| times[i]);
            // Late, or after this board and another one missed? Where the next
            // board counts more than all found up to it, that many were missed,
            // and what came after this board stays after it (Quick Cash
            // 2026-12-28 02:05, 3:49: 2 assists, one of them found, the next at 3:52).
            let next = late.last().and_then(|&l| reads[n + 1..].iter().find(|r| times[l].is_some_and(|x| r.0 >= x)));
            let missed = next.map_or(0, |&(nt, nv)| nv - pv - (0..times.len()).filter(|&i| !used[i] && within(i, pt, nt)).count() as i64).max(0);
            late.truncate((delta - idx.len() as i64 - missed).max(0) as usize);
            idx.extend(late);
        }
        for &i in &idx {
            used[i] = true;
        }
        out.push(BoardWindow { from_ms: pt.max(started_ms), to_ms: t, gap: delta - idx.len() as i64, events: idx });
        (pt, pv) = (t, v);
    }
    // One short, the next one over by an event read soon after the first
    // board: that event was read late.
    for w in 0..out.len().saturating_sub(1) {
        if out[w].gap > 0 && out[w + 1].gap < 0 {
            let lim = out[w].to_ms + LATE_PAIR_MS;
            let mut movable: Vec<usize> = out[w + 1].events.iter().copied().filter(|&i| times[i].is_some_and(|t| t <= lim)).collect();
            movable.sort_by_key(|&i| times[i]);
            let k = out[w].gap.min(-out[w + 1].gap).min(movable.len() as i64);
            for &i in movable.iter().take(k as usize) {
                out[w + 1].events.retain(|&x| x != i);
                out[w].events.push(i);
            }
            out[w].gap -= k;
            out[w + 1].gap += k;
        }
    }
    out
}

/// `board_gaps`: the footage read of the rounds has run, so the events are
/// in: the totals come from them and the board's disagreements become
/// notes. False before it: the board's numbers count, and no notes.
pub fn recalibrate_with(m: &mut Match, board_gaps: bool) {
    // Reset derived state. Older reports' placeholders go (none are made
    // any more), unless the user pinned one.
    m.events.retain(|e| e.status != EventStatus::Inferred || e.user_locked);
    for e in &mut m.events {
        if !matches!(e.status, EventStatus::Removed | EventStatus::Duplicate | EventStatus::Misread) && !(e.user_locked && e.status == EventStatus::Inferred) {
            e.status = EventStatus::Unverified;
        }
    }
    pick_boards(m);

    let mut stats = Stats::default();
    stats.scoreboard_reads = m.scoreboards.iter().filter(|s| !s.rejected).count() as u32;
    stats.calibrated = stats.scoreboard_reads > 0;
    let read = |e: &Event| counts(e) && e.source != Source::Scoreboard;
    stats.ocr_elims = m.events.iter().filter(|e| e.kind == EventKind::Elim && read(e)).count() as i64;
    stats.ocr_deaths = m.events.iter().filter(|e| e.kind == EventKind::Death && read(e)).count() as i64;

    let mut reads: Vec<(i64, ScoreRow)> = m.scoreboards.iter().filter(|s| !s.rejected).map(|s| (s.t_ms, s.row.clone())).collect();
    reads.sort_by_key(|r| r.0);
    for (stat, kind) in [("elims", EventKind::Elim), ("deaths", EventKind::Death), ("assists", EventKind::Assist), ("revives", EventKind::Revive)] {
        let windows = board_windows(m, kind, stat, |_| true);
        for w in windows.iter().filter(|w| w.gap >= 0) {
            for &i in &w.events {
                m.events[i].status = EventStatus::Confirmed;
            }
        }
        // Placeholders the user pinned in older reports still count.
        let pinned = m.events.iter().filter(|e| e.kind == kind && e.user_locked && e.status == EventStatus::Inferred).count() as i64;
        let found = m.events.iter().filter(|e| e.kind == kind && counts(e)).count() as i64 + pinned;
        let total = if board_gaps {
            found
        } else {
            // Before the footage read: the last board, plus what came after.
            match reads.iter().rev().find_map(|(t, r)| Some((*t, r.get(stat)?))) {
                Some((t, v)) => v + m.events.iter().filter(|e| e.kind == kind && counts(e) && e.t_ms > t).count() as i64,
                None => found,
            }
        };
        match stat {
            "elims" => stats.elims = total,
            "deaths" => stats.deaths = total,
            "assists" => stats.assists = total,
            _ => stats.revives = total,
        }
        if board_gaps {
            for w in windows.iter().filter(|w| w.gap != 0) {
                stats.board_check.push(BoardGap { stat: stat.into(), diff: w.gap, from_ms: w.from_ms, to_ms: w.to_ms, before_recording: false });
            }
        }
    }
    sort_notes(&mut stats.board_check);

    // Each score from the latest read that has it (the post-match overview
    // has no combat score; `Session::card_score` does).
    let score = |stat: &str| last_score(m, stat).map(|(_, n)| n);
    (stats.combat, stats.support, stats.objective) = (score("combat"), score("support"), score("objective"));
    // With the list on screen read, the same as on your team's card.
    let own = crate::lobby::OWN_SLOT;
    stats.team_cash = m.cash.last(own).and_then(|_| crate::lobby::last_cash(m, own)).or_else(|| reads.iter().rev().find_map(|(_, r)| r.team_cash));
    m.events.sort_by_key(|e| (e.t_ms, e.id));
    m.stats = stats;
    if board_gaps {
        m.board_fills = board_fills(m);
    }
}

/// The latest read of a round that has this score, and when it was.
pub fn last_score(m: &Match, stat: &str) -> Option<(i64, i64)> {
    m.scoreboards.iter().filter(|s| !s.rejected).filter_map(|s| Some((s.t_ms, s.row.get(stat)?))).max_by_key(|r| r.0)
}

/// A board read and the roster read of the same TAB open are this close.
const SAME_TAB_MS: i64 = 1_500;

/// What the accepted board reads count that no read found, for you (all
/// four numbers, from your events) and your teammates (elims and deaths, from
/// their kill-feed rows). Never enemies: the feed only shows rows involving
/// your team, so their board numbers hold kills it never shows. Never where
/// the board counts fewer: that stays a note. Counted cumulatively, so a
/// stretch one over and a later one one short make no fill. Reads up to
/// `LATE_SLACK_MS` after a board count with it (the feed dims while TAB is
/// open; the death screen is read late).
pub fn board_fills(m: &Match) -> Vec<BoardFill> {
    let boards: Vec<&crate::session::ScoreSnapshot> = {
        let mut b: Vec<_> = m.scoreboards.iter().filter(|s| !s.rejected && !s.final_screen).collect();
        b.sort_by_key(|s| s.t_ms);
        b
    };
    let mut out = Vec::new();
    let mut add = |player: &str, stat: FillStat, checks: Vec<(i64, i64)>, app_at: &dyn Fn(i64) -> i64| {
        let (mut filled, mut prev) = (0i64, m.started_ms);
        for (t, board) in checks {
            let need = board - app_at(t) - filled;
            if need > 0 {
                out.push(BoardFill { player: player.to_string(), stat, count: need as u32, from_ms: prev, to_ms: t });
                filled += need;
            }
            prev = t;
        }
    };

    let me = m.lobby.players.iter().find(|p| p.is_player).map(|p| p.name.clone()).unwrap_or_default();
    for (stat, kind, fs) in [("elims", EventKind::Elim, FillStat::Elims), ("assists", EventKind::Assist, FillStat::Assists), ("deaths", EventKind::Death, FillStat::Deaths), ("revives", EventKind::Revive, FillStat::Revives)] {
        let checks: Vec<(i64, i64)> = boards.iter().filter_map(|s| Some((s.t_ms, s.row.get(stat)?))).collect();
        let app_at = |t: i64| m.events.iter().filter(|e| e.kind == kind && counts(e) && e.t_ms <= t + LATE_SLACK_MS).count() as i64;
        add(&me, fs, checks, &app_at);
    }

    for p in mates(m) {
        // Their row in each roster read taken with an accepted board.
        let rows = board_rows(m, &p.name, |r, _| boards.iter().any(|s| (s.t_ms - r.t_ms).abs() <= SAME_TAB_MS));
        let by = |stat: &str, t: i64| m.kills.iter().filter(|k| k.t_ms <= t + LATE_SLACK_MS && in_feed_count(k, &p.name, stat)).count() as i64;
        let elims = |t: i64| by("elims", t);
        let deaths = |t: i64| by("deaths", t);
        add(&p.name, FillStat::Elims, rows.iter().filter_map(|(t, s)| Some((*t, s.elims?))).collect(), &elims);
        add(&p.name, FillStat::Deaths, rows.iter().filter_map(|(t, s)| Some((*t, s.deaths?))).collect(), &deaths);
    }
    out
}

/// Your teammates in the round.
fn mates(m: &Match) -> impl Iterator<Item = &LobbyPlayer> {
    m.lobby.players.iter().filter(|p| !p.is_player && p.team.as_deref() == Some(crate::lobby::OWN_SLOT))
}

/// Whether the board counts this kill-feed row toward `name`'s number (a team
/// kill gives the killer nothing).
fn in_feed_count(k: &KillRec, name: &str, stat: &str) -> bool {
    let is = |x: &Option<String>| x.as_deref() == Some(name);
    !k.duplicate
        && !k.team_wipe
        && match stat {
            "elims" => !k.revive && !k.self_kill && !k.team_kill() && is(&k.killer),
            "deaths" => !k.revive && is(&k.victim),
            "revives" => k.revive && is(&k.killer),
            _ => false,
        }
}

/// A teammate's row on each board read that `from` lets in, in time order.
/// Their own odd read loses, as yours does in `pick_boards`.
fn board_rows<'a>(m: &'a Match, name: &str, from: impl Fn(&RosterRead, &RosterRow) -> bool) -> Vec<(i64, &'a ScoreRow)> {
    let mut rows: Vec<(i64, &ScoreRow)> = m
        .roster_reads
        .iter()
        .filter_map(|r| r.rows.iter().filter(|x| !x.own && from(r, x)).map(|x| (crate::text::name_similarity(&x.name, name), x)).filter(|(s, _)| *s >= 0.8).max_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, x)| (r.t_ms, &x.stats)))
        .collect();
    rows.sort_by_key(|(t, _)| *t);
    let keep = longest_rising(&rows.iter().map(|(_, s)| *s).collect::<Vec<_>>());
    rows.into_iter().zip(keep).filter_map(|(r, k)| k.then_some(r)).collect()
}

/// Your teammates' elims, deaths and revives over the whole round: the last
/// board that shows the number, plus their kill-feed rows after it, by the
/// same windows as your own numbers (a row read just after the board that
/// already counts it goes with that board). Never below what the board says.
/// A number no board ever showed comes from the kill feed alone, and says so
/// (`LobbyPlayer::from_feed`), for a player whose name is on a teammate's
/// plate (`crate::plates`) in a round recorded whole (`recorded_whole`):
/// without a board 222 of 229 were right, the others one too low. Anyone
/// else's stays unread. In a mode with no revives (`no_revives`) a feed row
/// of one was misread and counts for nobody.
/// Their assists and scores show nowhere but on the board.
pub fn mates_after_board(m: &mut Match, whole: bool, no_revives: bool) {
    if m.ended_ms.is_none() {
        return;
    }
    // Boards of this round; the greyed summary after it, not read cell by
    // cell, has its deaths in the revives column (`lobby::rebuild_in`).
    let from = |r: &RosterRead, x: &RosterRow| r.t_ms >= m.started_ms && (x.cells || m.ended_ms.is_none_or(|e| r.t_ms <= e));
    let mut totals: Vec<(String, &str, i64, bool)> = Vec::new();
    for p in mates(m) {
        let rows = board_rows(m, &p.name, from);
        // No row of the feed read at all: that says nothing about anybody.
        let counted = whole && !m.kills.is_empty() && crate::plates::shows(&m.plates, &m.lobby.players, &p.name);
        for stat in ["elims", "deaths", "revives"] {
            let reads: Vec<(i64, i64)> = rows.iter().filter_map(|(t, s)| Some((*t, s.get(stat)?))).collect();
            let last = reads.last().copied();
            let from_feed = last.is_none() && p.stats.as_ref().and_then(|s| s.get(stat)).is_none();
            if last.is_none() && !(from_feed && counted) {
                continue;
            }
            let (read_at, shown) = last.unwrap_or((i64::MIN, 0));
            let times: Vec<Option<i64>> = m.kills.iter().map(|k| (!(no_revives && k.revive) && in_feed_count(k, &p.name, stat)).then_some(k.t_ms)).collect();
            let on_board: Vec<usize> = windows(m.started_ms, reads, &times).into_iter().flat_map(|w| w.events).collect();
            let after = (0..times.len()).filter(|i| !on_board.contains(i) && times[*i].is_some_and(|t| t > read_at)).count() as i64;
            totals.push((p.name.clone(), stat, shown + after, from_feed));
        }
    }
    for (name, stat, v, from_feed) in totals {
        let Some(p) = m.lobby.players.iter_mut().find(|p| p.name == name) else { continue };
        if from_feed {
            p.from_feed.push(stat.to_string());
        }
        let row = p.stats.get_or_insert_with(Default::default);
        if row.get(stat).is_none_or(|board| v > board) {
            row.set(stat, v);
        }
    }
}

/// What the clock starts from, in seconds.
const ROUND_CLOCK: i64 = 570;
const FINAL_CLOCK: i64 = 840;
const DEATHMATCH_CLOCK: i64 = 300;
/// It may stand this much lower when the round's first picture comes.
const CLOCK_LATE: i64 = 15;

/// Whether the recording has all of a round, and so its whole kill feed: no
/// stretch without a picture, and the clock at its start when it began.
/// Unknown counts as no. `round`: which one of a tournament, from 0.
pub fn recorded_whole(m: &Match, round: Option<usize>, mode: Option<&str>, unread: &[(i64, i64)]) -> bool {
    let from = match mode {
        _ if round == Some(2) => FINAL_CLOCK,
        // More on the clock than a knockout round has: a final already going.
        _ if round.is_some() && m.opening_clock.is_some_and(|c| c > (ROUND_CLOCK + FINAL_CLOCK) / 2) => return false,
        _ if round.is_some() => ROUND_CLOCK,
        Some("Quick Cash") => crate::session::QUICK_CASH_CLOCK,
        Some("Team Deathmatch") => DEATHMATCH_CLOCK,
        _ => return false,
    };
    m.opening_clock.is_some_and(|c| c >= from - CLOCK_LATE) && m.ended_ms.is_some_and(|end| !unread.iter().any(|&(a, b)| a < end && b > m.started_ms))
}

/// One numbers row only goes up from another (numbers left out don't count).
fn rising(a: &ScoreRow, b: &ScoreRow) -> bool {
    !CORE.iter().any(|k| matches!((a.get(k), b.get(k)), (Some(x), Some(y)) if y < x))
}

/// Which of `rows` (in time order) make the largest set whose numbers only
/// go up: one odd read loses, not every read after it. Ties keep the earlier
/// reads.
fn longest_rising(rows: &[&ScoreRow]) -> Vec<bool> {
    let n = rows.len();
    let mut len = vec![1usize; n];
    let mut prev: Vec<Option<usize>> = vec![None; n];
    for b in 0..n {
        for a in 0..b {
            if len[a] + 1 > len[b] && rising(rows[a], rows[b]) {
                len[b] = len[a] + 1;
                prev[b] = Some(a);
            }
        }
    }
    let mut keep = vec![false; n];
    let mut at = (0..n).fold(None, |best: Option<usize>, b| match best {
        Some(x) if len[x] >= len[b] => Some(x),
        _ => Some(b),
    });
    while let Some(b) = at {
        keep[b] = true;
        at = prev[b];
    }
    keep
}

/// Boards read this close after each other are one press of TAB.
const ONE_OPENING_MS: i64 = 10_000;

/// Which board reads count for the round (the rest are `rejected`).
fn pick_boards(m: &mut Match) {
    for s in &mut m.scoreboards {
        s.rejected = false;
    }
    // Only boards read in this round: one read 20 s before the Las Vegas
    // Final (2026-12-04) still showed Match 2's numbers.
    let end = m.ended_ms.map_or(i64::MAX, |e| e.saturating_add(BOARD_AFTER_END_MS));
    for s in &mut m.scoreboards {
        if !s.final_screen && (s.t_ms < m.started_ms || s.t_ms > end) {
            s.rejected = true;
        }
    }

    // Every assist is a teammate's elimination you helped with, and your
    // team's eliminations all show in your killfeed. A read claiming more
    // assists than that (plus a few rows the feed may have missed) is a
    // misread: the infinity column read as "50".
    let me = m.lobby.players.iter().find(|p| p.is_player).map(|p| p.name.clone());
    let team_elims_by = |t: i64| {
        m.kills
            .iter()
            .filter(|k| k.t_ms <= t + LATE_SLACK_MS && !k.revive && !k.duplicate && !k.team_wipe)
            .filter(|k| !k.team_kill() && k.killer_team.as_deref() == Some(crate::lobby::OWN_SLOT) && k.killer.is_some() && k.killer != me)
            .count() as i64
    };
    let lobby_known = !m.lobby.players.is_empty();
    let too_many: Vec<bool> = m.scoreboards.iter().map(|s| lobby_known && s.row.assists.is_some_and(|a| a > team_elims_by(s.t_ms) + ASSIST_SLACK)).collect();
    for (s, bad) in m.scoreboards.iter_mut().zip(too_many) {
        s.rejected |= bad;
    }

    // The post-match overview has the game's final numbers: a read above them
    // was misread, whatever came before it. But the board opened twice, some
    // time apart, and above them both times, isn't misread twice: the overview
    // was, or its totals less the rounds before are off. The objective score
    // says nothing about that: the scoreboard after the match counts it
    // differently.
    if let Some(f) = m.scoreboards.iter().position(|s| s.final_screen) {
        let fin = m.scoreboards[f].row.clone();
        let over = |s: &ScoreSnapshot, k: &str| matches!((s.row.get(k), fin.get(k)), (Some(x), Some(y)) if x > y);
        let firm = |s: &ScoreSnapshot| ["elims", "deaths", "revives", "support"].iter().any(|k| over(s, k));
        let mut times: Vec<i64> = m.scoreboards.iter().filter(|s| !s.final_screen && !s.rejected && firm(s)).map(|s| s.t_ms).collect();
        times.sort_unstable();
        if times.windows(2).any(|w| w[1] - w[0] > ONE_OPENING_MS) {
            m.scoreboards[f].rejected = true;
        } else {
            for s in m.scoreboards.iter_mut().filter(|s| !s.final_screen) {
                s.rejected |= firm(s) || over(s, "objective");
            }
        }
    }

    // The largest set of reads whose numbers only go up: one odd read loses,
    // not every read after it. Ties keep the earlier reads.
    let mut idx: Vec<usize> = (0..m.scoreboards.len()).filter(|&i| !m.scoreboards[i].rejected).collect();
    idx.sort_by_key(|&i| m.scoreboards[i].t_ms);
    let keep = longest_rising(&idx.iter().map(|&i| &m.scoreboards[i].row).collect::<Vec<_>>());
    // A read with a number left out can't be compared directly: check each
    // kept read against the highest kept so far too.
    let mut high = ScoreRow::default();
    for (k, &i) in idx.iter().enumerate() {
        let row = &m.scoreboards[i].row;
        if !keep[k] || !rising(&high, row) {
            m.scoreboards[i].rejected = true;
            continue;
        }
        for f in CORE {
            if let Some(v) = row.get(f) {
                if high.get(f).map_or(true, |h| v > h) {
                    high.set(f, v);
                }
            }
        }
    }
}

/// By time, then in the board's order.
pub(crate) fn sort_notes(notes: &mut [BoardGap]) {
    notes.sort_by_key(|g| (g.to_ms, CORE.iter().position(|k| *k == g.stat)));
}

/// An event the round's numbers count (a placeholder the user pinned in an
/// older report too).
pub(crate) fn in_totals(e: &Event) -> bool {
    counts(e) || (e.user_locked && e.status == EventStatus::Inferred)
}

fn counts(e: &Event) -> bool {
    matches!(e.status, EventStatus::Unverified | EventStatus::Confirmed | EventStatus::Disputed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::ScoreSnapshot;
    use crate::types::ScoreRow;

    fn ev(id: u32, t: i64, kind: EventKind, conf: f32) -> Event {
        Event { id, t_ms: t, kind, detail: None, raw_detail: None, team: None, source: Source::Killfeed, confidence: conf, status: EventStatus::Unverified, range_start_ms: None, user_locked: false, user_who: None }
    }
    fn sb(t: i64, e: i64, d: i64) -> ScoreSnapshot {
        ScoreSnapshot { t_ms: t, row: ScoreRow { elims: Some(e), deaths: Some(d), assists: Some(0), revives: Some(0), ..Default::default() }, rejected: false, final_screen: false }
    }
    fn sb4(t: i64, e: i64, d: i64, a: i64, r: i64) -> ScoreSnapshot {
        ScoreSnapshot { t_ms: t, row: ScoreRow { elims: Some(e), deaths: Some(d), assists: Some(a), revives: Some(r), ..Default::default() }, rejected: false, final_screen: false }
    }
    fn mk(events: Vec<Event>, sbs: Vec<ScoreSnapshot>) -> Match {
        Match { index: 1, label: "R1".into(), started_ms: 0, ended_ms: Some(1_000_000), end_kind: None, end_text: None, events, scoreboards: sbs, stats: Stats::default(), kills: vec![], roster_reads: vec![], chat: vec![], own_wipes: vec![], popup_heads: vec![], lobby: Default::default(), map: None, board_fills: vec![], objectives: vec![], through_by: None, cash: Default::default(), plates: vec![], opening_clock: None, health: Default::default(), awards: vec![], steals: vec![] }
    }
    fn gap(stat: &str, diff: i64, from_ms: i64, to_ms: i64) -> BoardGap {
        BoardGap { stat: stat.into(), diff, from_ms, to_ms, before_recording: false }
    }

    /// Galaxy ranked 2026-12-22, R1: 37,400 on the last board, 51,915 at the end.
    #[test]
    fn a_rounds_cash_is_the_lists_last_not_the_last_boards() {
        use crate::cashpanel::{CashAt, CashPanel, TeamCash};
        let mut board = sb(100_000, 0, 0);
        board.row.team_cash = Some(37_400);
        let mut m = mk(vec![], vec![board]);
        recalibrate(&mut m);
        assert_eq!(m.stats.team_cash, Some(37_400));
        let at = |t_ms, cash| CashAt { t_ms, cash, running: None };
        m.cash = CashPanel { teams: vec![TeamCash { team: "blue".into(), at: vec![at(90_000, 37_400), at(200_000, 51_915)], seen_ms: 210_000, down: vec![] }], cashouts: vec![] };
        recalibrate(&mut m);
        assert_eq!(m.stats.team_cash, Some(51_915));
    }

    /// The end screen's "11" read as "1": the boards, three that agree,
    /// were all thrown out for it, and the scores with them.
    #[test]
    fn an_end_screen_below_the_boards_is_the_one_misread() {
        let end = |e: i64| ScoreSnapshot { final_screen: true, ..sb(1_030_000, e, 3) };
        let with = |e: i64, high: i64| {
            let mut m = mk((0..11).map(|i| ev(i, 50_000 + i as i64 * 70_000, EventKind::Elim, 0.9)).collect(), vec![sb(300_000, 4, 1), sb(600_000, 8, 2), sb(900_000, high, 3), end(e)]);
            for s in &mut m.scoreboards[..3] {
                s.row.combat = Some(s.t_ms);
            }
            recalibrate(&mut m);
            (m.scoreboards.iter().map(|s| s.rejected).collect::<Vec<_>>(), m.stats.combat, m.stats.elims)
        };
        assert_eq!(with(1, 11), (vec![false, false, false, true], Some(900_000), 11));
        assert_eq!(with(11, 11), (vec![false; 4], Some(900_000), 11));
        // Too high on one press of TAB, read twice: that is the misread.
        let mut m = mk((0..11).map(|i| ev(i, 50_000 + i as i64 * 70_000, EventKind::Elim, 0.9)).collect(), vec![sb(300_000, 4, 1), sb(900_000, 71, 3), sb(901_000, 71, 3), end(11)]);
        recalibrate(&mut m);
        assert_eq!(m.scoreboards.iter().map(|s| s.rejected).collect::<Vec<_>>(), [false, true, true, false]);
        // Kyoto 2026-12-03 20:30, round 3: only the objective is above it, which
        // the scoreboard after the match counts differently. Its scores stay.
        let mut m = mk((0..11).map(|i| ev(i, 50_000 + i as i64 * 70_000, EventKind::Elim, 0.9)).collect(), vec![sb(600_000, 8, 2), sb(700_000, 9, 3), end(11)]);
        for (s, (objective, combat)) in m.scoreboards.iter_mut().zip([(1_900, 4_300), (1_900, 5_000), (1_700, 6_454)]) {
            (s.row.objective, s.row.combat) = (Some(objective), Some(combat));
        }
        recalibrate(&mut m);
        assert_eq!((m.scoreboards[2].rejected, m.stats.combat, m.stats.objective), (false, Some(6_454), Some(1_700)));
        // One board above it is the odd one out, as before.
        assert_eq!(with(11, 71), (vec![false, false, true, false], Some(600_000), 11));
    }

    // ---- unconfirmed fills from the board (you and your teammates only)

    use crate::lobby::{KillRec, LobbyPlayer, RosterRead, RosterRow, OWN_SLOT};


    fn player(name: &str, team: &str, me: bool) -> LobbyPlayer {
        LobbyPlayer { name: name.into(), team: Some(team.into()), is_player: me, confirmed: true, ..Default::default() }
    }
    /// A board read of the other rows (name, elims, deaths) at `t`.
    fn roster(t: i64, rows: &[(&str, i64, i64)]) -> RosterRead {
        RosterRead {
            t_ms: t,
            rows: rows.iter().map(|(n, e, d)| RosterRow { name: n.to_string(), rgb: None, own: false, stats: ScoreRow { elims: Some(*e), deaths: Some(*d), ..Default::default() }, build: None, tag: None, rs: None, cells: false, drawn: None, y: None }).collect(),
            teams: vec![],
        }
    }
    fn kill(t: i64, killer: &str, killer_team: &str, victim: &str, victim_team: &str) -> KillRec {
        KillRec { t_ms: t, killer_raw: killer.into(), victim_raw: victim.into(), killer: Some(killer.into()), victim: Some(victim.into()), killer_team: Some(killer_team.into()), victim_team: Some(victim_team.into()), ..Default::default() }
    }
    /// You, two teammates and one enemy; your own board row says nothing new.
    fn squad(sbs: Vec<ScoreSnapshot>, reads: Vec<RosterRead>, kills: Vec<KillRec>) -> Match {
        let mut m = mk(vec![], sbs);
        m.lobby.players = vec![player("HotGerere", OWN_SLOT, true), player("KuurakZazzuh", OWN_SLOT, false), player("BolidZpuik", OWN_SLOT, false), player("Enemy", "orange", false)];
        m.roster_reads = reads;
        m.kills = kills;
        m
    }
    fn fill(player: &str, stat: FillStat, count: u32, from_ms: i64, to_ms: i64) -> BoardFill {
        BoardFill { player: player.into(), stat, count, from_ms, to_ms }
    }

    /// A number as the page shows it.
    fn number(m: &Match, name: &str, stat: &str) -> Option<i64> {
        m.lobby.players.iter().find(|p| p.name == name).unwrap().stats.as_ref().and_then(|s| s.get(stat))
    }
    /// A round's teammate as `lobby::rebuild` leaves him: the last value read of each number.
    fn mate_with(end: i64, reads: Vec<RosterRead>, kills: Vec<KillRec>) -> Match {
        let mut m = squad(vec![], reads, kills);
        m.ended_ms = Some(end);
        let mut st = ScoreRow::default();
        for r in &m.roster_reads {
            for f in CORE {
                if let Some(v) = r.rows[0].stats.get(f) {
                    st.set(f, v);
                }
            }
        }
        m.lobby.players[1].stats = (!m.roster_reads.is_empty()).then_some(st);
        m
    }

    /// Galaxy Estates 2026-12-22, the Final: the last TAB at 10:32 gives
    /// Scueedfecd 6 elims and 7 deaths; he took out Kullzautat at 10:52 and
    /// fell to GahTuXegn at 10:54. The page kept the board's 6 and 7.
    #[test]
    fn a_teammates_rows_after_the_last_board_count() {
        let us = |t: i64| kill(t, "KuurakZazzuh", OWN_SLOT, "Enemy", "orange");
        let them = |t: i64| kill(t, "Enemy", "orange", "KuurakZazzuh", OWN_SLOT);
        let mut kills: Vec<KillRec> = [68_913, 221_080, 298_101, 304_175, 418_748, 589_795, 652_433].into_iter().map(us).collect();
        kills.extend([73_951, 145_941, 243_378, 305_189, 449_122, 516_818, 595_855, 654_455].into_iter().map(them));
        let mut m = mate_with(676_823, vec![roster(557_330, &[("KUURAKZAZZUH", 5, 6)]), roster(632_218, &[("KUURAKZAZZUH", 6, 7)])], kills);
        mates_after_board(&mut m, true, false);
        assert_eq!((number(&m, "KuurakZazzuh", "elims"), number(&m, "KuurakZazzuh", "deaths")), (Some(7), Some(8)));
        // Worked out again, it's the same.
        mates_after_board(&mut m, true, false);
        assert_eq!((number(&m, "KuurakZazzuh", "elims"), number(&m, "KuurakZazzuh", "deaths")), (Some(7), Some(8)));
    }

    /// Bernal 2026-12-22, round 1, DeckpZatb: the only board that shows more
    /// than zeros, at 4:00, already counts the death whose row came up a
    /// second later, and its revives cell wasn't read. Two more deaths follow
    /// (one a team kill), and three revives stood in the kill feed. The page
    /// said 3 deaths and 0 revives.
    #[test]
    fn a_row_read_just_after_the_board_is_on_it_and_an_unread_cell_is_no_zero() {
        let them = |t: i64| kill(t, "Enemy", "orange", "KuurakZazzuh", OWN_SLOT);
        let revive = |t: i64| KillRec { revive: true, ..kill(t, "KuurakZazzuh", OWN_SLOT, "BolidZpuik", OWN_SLOT) };
        let mut start = roster(7_000, &[("KUURAKZAZZUH", 0, 0)]);
        start.rows[0].stats.revives = Some(0);
        let kills = vec![them(93_786), them(172_997), them(241_909), them(334_106), kill(449_535, "HotGerere", OWN_SLOT, "KuurakZazzuh", OWN_SLOT), revive(164_860), revive(211_480), revive(225_669)];
        let mut m = mate_with(711_147, vec![start, roster(240_880, &[("KUURAKZAZZUH", 2, 3)])], kills);
        mates_after_board(&mut m, true, false);
        assert_eq!((number(&m, "KuurakZazzuh", "elims"), number(&m, "KuurakZazzuh", "deaths"), number(&m, "KuurakZazzuh", "revives")), (Some(2), Some(5), Some(3)));
        // On no board at all: unread, not a 0 nobody saw.
        assert!(["elims", "deaths", "revives", "assists"].iter().all(|s| number(&m, "BolidZpuik", s).is_none()));
        // Never the other teams: the feed holds few of the rows without your team.
        assert_eq!(number(&m, "Enemy", "elims"), None);
    }

    /// Seoul 2026-12-22 without its boards: DeckpZatb 1 elim, 8 deaths, 1 revive.
    /// His name is on a plate, so the kill feed's count is his, and is marked so.
    #[test]
    fn a_teammate_on_a_plate_and_on_no_board_has_the_feeds_numbers() {
        let mut kills = vec![kill(50_000, "BolidZpuik", OWN_SLOT, "Enemy", "orange"), KillRec { revive: true, ..kill(60_000, "BolidZpuik", OWN_SLOT, "HotGerere", OWN_SLOT) }];
        kills.extend((1..=8).map(|i| kill(i * 70_000, "Enemy", "orange", "BolidZpuik", OWN_SLOT)));
        let mut m = mate_with(600_000, vec![], kills);
        m.plates = vec![crate::plates::Plate { name: "BolidZpuik".into(), pics: 296, tag: false }];
        for _ in 0..2 {
            mates_after_board(&mut m, true, false);
            assert_eq!(["elims", "deaths", "revives", "assists"].map(|s| number(&m, "BolidZpuik", s)), [Some(1), Some(8), Some(1), None]);
            assert_eq!(m.lobby.players[2].from_feed, ["elims", "deaths", "revives"]);
            // On no plate: still unread. Enemies never.
            assert!(m.lobby.players[1].stats.is_none() && m.lobby.players[3].stats.is_none());
        }
    }

    /// Fortune 2026-12-05 13:09, Team Deathmatch, 1:22: "UmipKopc > wwww", read
    /// in one picture as a revive. Nobody can revive there.
    #[test]
    fn a_mode_without_revives_gives_a_teammate_none() {
        let mut m = mate_with(600_000, vec![], vec![KillRec { revive: true, ..kill(82_000, "BolidZpuik", OWN_SLOT, "HotGerere", OWN_SLOT) }]);
        m.plates = vec![crate::plates::Plate { name: "BolidZpuik".into(), pics: 296, tag: false }];
        mates_after_board(&mut m, true, true);
        assert_eq!(number(&m, "BolidZpuik", "revives"), Some(0));
    }

    /// Ranked 2026-12-05 19:09: recorded from 2:47 on the clock. The feed had 5
    /// elims for KuurakZazzuh, but not those of the seven minutes before.
    #[test]
    fn a_round_not_recorded_whole_has_no_numbers_from_the_feed() {
        let mut m = mate_with(200_000, vec![], vec![kill(50_000, "BolidZpuik", OWN_SLOT, "Enemy", "orange")]);
        m.plates = vec![crate::plates::Plate { name: "BolidZpuik".into(), pics: 86, tag: false }];
        mates_after_board(&mut m, false, false);
        assert!(m.lobby.players[2].stats.is_none() && m.lobby.players[2].from_feed.is_empty());

        let mut in_round = |round: Option<usize>, clock: Option<i64>, mode: Option<&str>, unread: &[(i64, i64)]| {
            m.opening_clock = clock;
            recorded_whole(&m, round, mode, unread)
        };
        // A final's clock starts at 14:00: at 11:00, or at 9:30, it was under way.
        assert!(in_round(Some(2), Some(870), None, &[]) && !in_round(Some(2), Some(660), None, &[]) && !in_round(Some(2), Some(570), None, &[]));
        assert!(!in_round(Some(0), Some(800), None, &[]) && in_round(Some(1), Some(610), None, &[]));
        let mut whole = |clock: Option<i64>, tournament: bool, mode: Option<&str>, unread: &[(i64, i64)]| in_round(tournament.then_some(0), clock, mode, unread);
        // Clocks as read: a round, a final, Quick Cash, Team Deathmatch.
        assert!(whole(Some(562), true, Some("Ranked"), &[]));
        assert!(whole(Some(1_082), false, Some("Quick Cash"), &[]) && whole(Some(293), false, Some("Team Deathmatch"), &[]));
        assert!(!whole(Some(173), true, Some("Ranked"), &[]) && !whole(Some(400), true, Some("Tournament"), &[]));
        assert!(!whole(Some(827), false, Some("Quick Cash"), &[]) && !whole(Some(200), false, Some("Team Deathmatch"), &[]));
        // No clock read, or a mode whose clock isn't known.
        assert!(!whole(None, true, Some("Ranked"), &[]) && !whole(Some(600), false, None, &[]));
        // No picture of a stretch of it; one outside it says nothing.
        assert!(!whole(Some(570), true, None, &[(199_000, 230_000)]) && whole(Some(570), true, None, &[(-20_000, 0), (200_000, 230_000)]));
    }

    /// On a plate too, what a board showed stays the board's; only a number it
    /// never showed (Bernal's revives cell) is the feed's.
    #[test]
    fn a_plate_changes_no_number_a_board_showed() {
        let kills = || vec![kill(100_000, "KuurakZazzuh", OWN_SLOT, "Enemy", "orange"), kill(400_000, "Enemy", "orange", "KuurakZazzuh", OWN_SLOT), KillRec { revive: true, ..kill(200_000, "KuurakZazzuh", OWN_SLOT, "BolidZpuik", OWN_SLOT) }];
        let on_plate = |m: &mut Match| m.plates = vec![crate::plates::Plate { name: "KuurakZazzuh".into(), pics: 300, tag: false }];
        let mut m = mate_with(600_000, vec![roster(300_000, &[("KUURAKZAZZUH", 2, 0)])], kills());
        on_plate(&mut m);
        mates_after_board(&mut m, true, false);
        assert_eq!(["elims", "deaths", "revives"].map(|s| number(&m, "KuurakZazzuh", s)), [Some(2), Some(1), Some(1)]);
        assert_eq!(m.lobby.players[1].from_feed, ["revives"]);
        // The board's number, though its row's name was read too badly to
        // follow: not touched.
        let mut m = mate_with(600_000, vec![], kills());
        on_plate(&mut m);
        m.lobby.players[1].stats = Some(ScoreRow { elims: Some(0), ..Default::default() });
        mates_after_board(&mut m, true, false);
        assert_eq!(number(&m, "KuurakZazzuh", "elims"), Some(0));
        assert_eq!(m.lobby.players[1].from_feed, ["deaths", "revives"]);
    }

    /// The board gives nothing for a team kill (Bernal 2026-12-22, round 2:
    /// DeckpZatb took out GilgoZxussirz and stayed at 1 elim), and what it
    /// does say is never lowered by rows the feed missed.
    #[test]
    fn a_team_kill_and_a_missed_row_leave_the_boards_number() {
        let kills = vec![kill(100_000, "KuurakZazzuh", OWN_SLOT, "Enemy", "orange"), kill(400_000, "KuurakZazzuh", OWN_SLOT, "BolidZpuik", OWN_SLOT)];
        let mut m = mate_with(600_000, vec![roster(300_000, &[("KUURAKZAZZUH", 2, 0), ("BOLIDZPUIK", 0, 0)])], kills);
        mates_after_board(&mut m, true, false);
        assert_eq!((number(&m, "KuurakZazzuh", "elims"), number(&m, "BolidZpuik", "deaths")), (Some(2), Some(1)));
    }

    #[test]
    fn a_teammate_elim_the_feed_never_showed_is_one_unconfirmed_fill() {
        let mut m = squad(
            vec![sb(300_000, 0, 0)],
            vec![roster(300_000, &[("KUURAKZAZZUH", 3, 0)])],
            vec![kill(100_000, "KuurakZazzuh", OWN_SLOT, "Enemy", "orange"), kill(200_000, "KuurakZazzuh", OWN_SLOT, "Enemy", "orange")],
        );
        recalibrate(&mut m);
        assert_eq!(m.board_fills, vec![fill("KuurakZazzuh", FillStat::Elims, 1, 0, 300_000)]);
    }

    #[test]
    fn a_board_counting_fewer_adds_no_fill() {
        let mut m = squad(
            vec![sb(300_000, 0, 0)],
            vec![roster(300_000, &[("KUURAKZAZZUH", 1, 0)])],
            vec![kill(100_000, "KuurakZazzuh", OWN_SLOT, "Enemy", "orange"), kill(200_000, "KuurakZazzuh", OWN_SLOT, "Enemy", "orange")],
        );
        recalibrate(&mut m);
        assert!(m.board_fills.is_empty());
    }

    #[test]
    fn enemies_get_no_fills() {
        let mut m = squad(vec![sb(300_000, 0, 0)], vec![roster(300_000, &[("ENEMY", 5, 0)])], vec![]);
        recalibrate(&mut m);
        assert!(m.board_fills.is_empty());
    }

    #[test]
    fn a_teammate_named_slightly_differently_on_the_board_is_still_matched() {
        let mut m = squad(
            vec![sb(300_000, 0, 0)],
            vec![roster(300_000, &[("BOLIDZPUIK00023", 3, 0)])],
            vec![kill(100_000, "BolidZpuik", OWN_SLOT, "Enemy", "orange"), kill(200_000, "BolidZpuik", OWN_SLOT, "Enemy", "orange")],
        );
        recalibrate(&mut m);
        assert_eq!(m.board_fills, vec![fill("BolidZpuik", FillStat::Elims, 1, 0, 300_000)]);
    }

    #[test]
    fn a_late_board_the_round_rejects_makes_no_fill() {
        let mut m = squad(vec![sb(1_100_000, 0, 0)], vec![roster(1_100_000, &[("KUURAKZAZZUH", 3, 0)])], vec![]);
        recalibrate(&mut m);
        assert!(m.scoreboards[0].rejected);
        assert!(m.board_fills.is_empty());
    }

    /// Fire, gas, a jump pad off a cliff: blue > blue that is no revive is
    /// the victim's death, and no one's elimination.
    #[test]
    fn a_team_kill_is_the_victims_death_not_an_elim() {
        let mut m = squad(
            vec![sb(300_000, 0, 0)],
            vec![roster(300_000, &[("KUURAKZAZZUH", 1, 0), ("BOLIDZPUIK", 0, 1)])],
            vec![kill(100_000, "KuurakZazzuh", OWN_SLOT, "BolidZpuik", OWN_SLOT)],
        );
        recalibrate(&mut m);
        assert_eq!(m.board_fills, vec![fill("KuurakZazzuh", FillStat::Elims, 1, 0, 300_000)]);
    }

    #[test]
    fn a_round_without_a_board_has_no_fills() {
        let mut m = squad(vec![], vec![roster(300_000, &[("KUURAKZAZZUH", 3, 0)])], vec![]);
        recalibrate(&mut m);
        assert!(m.board_fills.is_empty());
    }

    /// One board read a teammate's 4 as 14: like your own row, the odd read
    /// loses, so it makes no "+10" fill.
    #[test]
    fn a_teammate_board_number_read_wrong_once_makes_no_fill() {
        let mate = |t: i64| kill(t, "KuurakZazzuh", OWN_SLOT, "Enemy", "orange");
        let mut m = squad(
            vec![sb(100_000, 0, 0), sb(200_000, 0, 0), sb(300_000, 0, 0), sb(400_000, 0, 0)],
            vec![roster(100_000, &[("KUURAKZAZZUH", 1, 0)]), roster(200_000, &[("KUURAKZAZZUH", 14, 0)]), roster(300_000, &[("KUURAKZAZZUH", 3, 0)]), roster(400_000, &[("KUURAKZAZZUH", 4, 0)])],
            vec![mate(50_000), mate(150_000), mate(250_000), mate(350_000)],
        );
        recalibrate(&mut m);
        assert!(m.board_fills.is_empty(), "{:?}", m.board_fills);
    }

    #[test]
    fn fills_are_rebuilt_not_added_again() {
        let mut m = squad(vec![sb(300_000, 0, 0)], vec![roster(300_000, &[("KUURAKZAZZUH", 2, 0)])], vec![]);
        recalibrate(&mut m);
        recalibrate(&mut m);
        assert_eq!(m.board_fills, vec![fill("KuurakZazzuh", FillStat::Elims, 2, 0, 300_000)]);
    }

    #[test]
    fn your_death_the_reads_missed_is_an_unconfirmed_fill() {
        let mut m = squad(vec![sb(60_000, 0, 1)], vec![], vec![]);
        recalibrate(&mut m);
        assert_eq!(m.board_fills, vec![fill("HotGerere", FillStat::Deaths, 1, 0, 60_000)]);
    }

    #[test]
    fn no_scoreboard_counts_detections() {
        let mut m = mk(vec![ev(1, 10, EventKind::Elim, 0.7), ev(2, 20, EventKind::Death, 0.8)], vec![]);
        recalibrate(&mut m);
        assert_eq!((m.stats.elims, m.stats.deaths), (1, 1));
        assert!(!m.stats.calibrated);
        assert!(m.stats.board_check.is_empty());
    }

    /// Option (b): the board makes up no kill. It says how many more it
    /// counts than were found, and where; the total is what was found.
    #[test]
    fn a_board_with_more_kills_is_a_note_not_a_placeholder() {
        let mut m = mk(vec![ev(1, 10_000, EventKind::Elim, 0.7)], vec![sb(60_000, 3, 0)]);
        recalibrate(&mut m);
        assert_eq!(m.stats.elims, 1);
        assert!(m.events.iter().all(|e| e.status != EventStatus::Inferred));
        assert_eq!(m.events.len(), 1);
        assert_eq!(m.stats.board_check, vec![gap("elims", 2, 0, 60_000)]);
        assert_eq!(m.events[0].status, EventStatus::Confirmed);
    }

    #[test]
    fn a_board_with_fewer_kills_is_a_note_too() {
        let mut m = mk(
            vec![ev(1, 10_000, EventKind::Elim, 0.9), ev(2, 20_000, EventKind::Elim, 0.5), ev(3, 30_000, EventKind::Elim, 0.7)],
            vec![sb(60_000, 2, 0)],
        );
        recalibrate(&mut m);
        assert_eq!(m.stats.elims, 3);
        assert!(m.events.iter().all(|e| e.status != EventStatus::Disputed));
        assert_eq!(m.stats.board_check, vec![gap("elims", -1, 0, 60_000)]);
    }

    #[test]
    fn events_after_last_read_count() {
        let mut m = mk(vec![ev(1, 10_000, EventKind::Elim, 0.7), ev(2, 90_000, EventKind::Elim, 0.7)], vec![sb(60_000, 1, 0)]);
        recalibrate(&mut m);
        assert_eq!(m.stats.elims, 2);
        assert_eq!(m.events.iter().find(|e| e.id == 2).unwrap().status, EventStatus::Unverified);
        assert!(m.stats.board_check.is_empty());
    }

    /// Two reads that can't both be right, nothing else to go by: the
    /// earlier one stays.
    #[test]
    fn decreasing_read_rejected_and_idempotent() {
        let mut m = mk(vec![ev(1, 10_000, EventKind::Elim, 0.7)], vec![sb(60_000, 4, 1), sb(70_000, 1, 1)]);
        recalibrate(&mut m);
        assert!(!m.scoreboards[0].rejected && m.scoreboards[1].rejected);
        assert_eq!(m.stats.elims, 1);
        let n = m.events.len();
        recalibrate(&mut m);
        assert_eq!(m.events.len(), n);
        assert_eq!(m.stats.elims, 1);
    }

    /// One odd read in the middle (a 3 read as 8): it loses, the reads
    /// after it stay. Before, every later read was rejected for being lower.
    #[test]
    fn the_odd_board_read_out_loses_not_the_rest() {
        // Las Vegas 2026-12-04, Final Round's real boards, with a misread one
        // at 5:00 showing Match 2's 13 kills.
        let boards = vec![sb4(45_000, 0, 0, 0, 0), sb4(229_000, 0, 2, 1, 0), sb4(300_000, 13, 2, 3, 1), sb4(474_000, 3, 4, 2, 1), sb4(690_000, 6, 6, 3, 2)];
        let mut m = mk(vec![], boards);
        recalibrate(&mut m);
        let rejected: Vec<i64> = m.scoreboards.iter().filter(|s| s.rejected).map(|s| s.t_ms).collect();
        assert_eq!(rejected, vec![300_000]);
    }

    /// Las Vegas 2026-12-04, Final Round: the first board the app took was
    /// read 20 s before the round began and still showed Match 2's 13/2/3/1;
    /// every real board after it was then rejected as lower.
    #[test]
    fn only_boards_read_inside_the_round_count() {
        let start = 1_796_439_979_231;
        let mut m = mk(vec![], vec![sb4(start - 20_000, 13, 2, 3, 1), sb4(start + 45_000, 0, 0, 0, 0), sb4(start + 229_000, 0, 2, 1, 0), sb4(start + 474_000, 3, 4, 2, 1), sb4(start + 690_000, 6, 6, 3, 2)]);
        m.started_ms = start;
        m.ended_ms = Some(start + 688_000);
        // A board in the next round's time is not this round's either.
        m.scoreboards.push(sb4(start + 688_000 + BOARD_AFTER_END_MS + 5_000, 9, 9, 9, 9));
        recalibrate(&mut m);
        let kept: Vec<i64> = m.scoreboards.iter().filter(|s| !s.rejected).map(|s| s.t_ms - start).collect();
        assert_eq!(kept, vec![45_000, 229_000, 474_000, 690_000]);
    }

    #[test]
    fn death_seen_just_after_read_is_not_double_counted() {
        // Real case: scoreboard opened on the respawn screen says 5 deaths;
        // the killfeed entry for that 5th death is only read 2 s later.
        let mut evs: Vec<Event> = (0..4).map(|i| ev(i + 1, 10_000 + i as i64 * 20_000, EventKind::Death, 0.8)).collect();
        evs.push(ev(9, 92_000, EventKind::Death, 0.75));
        let mut m = mk(evs, vec![sb(90_000, 0, 5)]);
        recalibrate(&mut m);
        assert_eq!(m.stats.deaths, 5);
        assert!(m.stats.board_check.is_empty(), "{:?}", m.stats.board_check);
    }

    #[test]
    fn a_death_read_late_goes_with_the_board_that_counted_it() {
        // Real case: dead with the scoreboard open; the death screen is read
        // 15 s after the read that already counted the death.
        let evs = vec![ev(1, 10_000, EventKind::Death, 0.8), ev(2, 75_000, EventKind::Death, 0.8)];
        let mut m = mk(evs, vec![sb(60_000, 0, 2), sb(120_000, 0, 2)]);
        recalibrate(&mut m);
        assert_eq!(m.stats.deaths, 2);
        assert!(m.stats.board_check.is_empty(), "{:?}", m.stats.board_check);
        assert!(m.events.iter().all(|e| e.status == EventStatus::Confirmed), "{:?}", m.events.iter().map(|e| e.status).collect::<Vec<_>>());
        assert_eq!(m.events.len(), 2);
    }

    /// Before the footage read the events aren't in: the board's numbers
    /// count, and nothing is said about gaps.
    #[test]
    fn before_the_footage_read_the_board_counts() {
        let mut m = mk(vec![], vec![sb4(60_000, 6, 4, 4, 3)]);
        recalibrate_with(&mut m, false);
        assert_eq!((m.stats.elims, m.stats.deaths, m.stats.assists, m.stats.revives), (6, 4, 4, 3));
        assert!(m.stats.board_check.is_empty());
    }

    /// Assists need teammates' eliminations: "50" (the infinity column misread)
    /// with three teammate kills in the feed is not a read to trust.
    #[test]
    fn assists_beyond_team_elims_are_rejected() {
        use crate::lobby::{KillRec, LobbyPlayer};
        let row = |a: i64| ScoreRow { elims: Some(0), deaths: Some(0), assists: Some(a), revives: Some(0), ..Default::default() };
        let mut m = mk(vec![], vec![ScoreSnapshot { t_ms: 100_000, row: row(2), rejected: false, final_screen: false }, ScoreSnapshot { t_ms: 200_000, row: row(50), rejected: false, final_screen: false }]);
        m.lobby.players = vec![LobbyPlayer { name: "Me".into(), is_player: true, ..Default::default() }];
        m.kills = (0..3)
            .map(|i| KillRec { t_ms: 20_000 + i * 10_000, killer: Some("Mate".into()), killer_team: Some("blue".into()), victim: Some("Foe".into()), ..Default::default() })
            .collect();
        m.events = vec![ev(1, 50_000, EventKind::Assist, 0.6), ev(2, 60_000, EventKind::Assist, 0.6)];
        recalibrate(&mut m);
        assert!(!m.scoreboards[0].rejected && m.scoreboards[1].rejected);
        assert_eq!(m.stats.assists, 2);
    }

    #[test]
    fn removed_events_do_not_count() {
        let mut m = mk(vec![ev(1, 10_000, EventKind::Elim, 0.7)], vec![]);
        m.events[0].status = EventStatus::Removed;
        recalibrate(&mut m);
        assert_eq!(m.stats.elims, 0);
    }
}
