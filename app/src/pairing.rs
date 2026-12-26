//! One rule for the kill feed and the centre pop-ups: kills, revives and
//! assists (user, 2026-12-05).
//!
//! The kill-feed row is the event: who, and when. The pop-up confirms it,
//! and gives the name when the row is unreadable, from its header
//! ("ELIMINATED [TAG] NAME", "REVIVE [TAG] NAME"). An assist pop-up pairs
//! with the teammate's kill row it was for.
//!
//! Pop-ups queue (Las Vegas 2026-12-04, Match 2, 7:59-8:04): each kill gets
//! its own header, which replaces the one before, while the score lines
//! below stack up. So a header read belongs to the latest pop-up up to it,
//! and rows and pop-ups pair one to one, in the order they came.

/// Pairs events with rows one to one, in the order they came (never
/// crossing): as many pairs as fit, then the least time between them. A row
/// can pair with an event when `row - event` is within `-before..=after`.
/// For each event, the index of its row.
pub fn pair(events: &[i64], rows: &[i64], before: i64, after: i64) -> Vec<Option<usize>> {
    let mut ei: Vec<usize> = (0..events.len()).collect();
    ei.sort_by_key(|&i| events[i]);
    let mut ri: Vec<usize> = (0..rows.len()).collect();
    ri.sort_by_key(|&j| rows[j]);
    let (n, m) = (ei.len(), ri.len());
    // best[i][j]: (pairs, -time apart) for the first i events and j rows.
    let mut best = vec![vec![(0usize, 0i64); m + 1]; n + 1];
    for i in 1..=n {
        for j in 1..=m {
            let mut b = best[i - 1][j].max(best[i][j - 1]);
            let d = rows[ri[j - 1]] - events[ei[i - 1]];
            if (-before..=after).contains(&d) {
                let (c, cost) = best[i - 1][j - 1];
                b = b.max((c + 1, cost - d.abs()));
            }
            best[i][j] = b;
        }
    }
    let mut out: Vec<Option<usize>> = vec![None; events.len()];
    let (mut i, mut j) = (n, m);
    while i > 0 && j > 0 {
        let d = rows[ri[j - 1]] - events[ei[i - 1]];
        if (-before..=after).contains(&d) && best[i][j] == (best[i - 1][j - 1].0 + 1, best[i - 1][j - 1].1 - d.abs()) {
            out[ei[i - 1]] = Some(ri[j - 1]);
            i -= 1;
            j -= 1;
        } else if best[i][j] == best[i - 1][j] {
            i -= 1;
        } else {
            j -= 1;
        }
    }
    out
}

/// A pop-up header read this long before its event (the event's time is
/// its pop-up's first sighting or its row) still belongs to it.
pub const HEAD_LEAD_MS: i64 = 1_000;
/// How long a header stays up: a read later than this after the event is
/// another pop-up's.
pub const HEAD_SPAN_MS: i64 = 3_500;

/// Which event each header read belongs to: the latest event up to it
/// (`HEAD_LEAD_MS` early allowed), at most `HEAD_SPAN_MS` before it. The
/// next kill's header replaces the one before. `other(event, header)`: the
/// event's own title stood somewhere else than this header, so it isn't his.
pub fn heads_of(events: &[i64], heads: &[i64], other: impl Fn(usize, usize) -> bool) -> Vec<Option<usize>> {
    heads
        .iter()
        .enumerate()
        .map(|(n, &h)| {
            events
                .iter()
                .enumerate()
                .filter(|(i, e)| **e <= h + HEAD_LEAD_MS && h - **e <= HEAD_SPAN_MS && !other(*i, n))
                .max_by_key(|(_, e)| **e)
                .map(|(i, _)| i)
        })
        .collect()
}

/// The name an event's header reads agree on: each read is a vote for the
/// player it resolves to (`resolve`); most votes win.
pub fn head_name(reads: &[&str], resolve: impl Fn(&str) -> Option<usize>) -> Option<usize> {
    let mut votes: Vec<(usize, usize)> = Vec::new();
    for r in reads {
        if let Some(i) = resolve(r) {
            match votes.iter_mut().find(|(p, _)| *p == i) {
                Some(v) => v.1 += 1,
                None => votes.push((i, 1)),
            }
        }
    }
    // Most votes; on a tie the first read wins.
    votes.iter().copied().fold(None, |best: Option<(usize, usize)>, v| if best.is_none_or(|b| v.1 > b.1) { Some(v) } else { best }).map(|v| v.0)
}

/// Header reads further apart than this are two pop-ups: the box went away
/// and came back (pictures come about every second).
pub const HEAD_GROUP_GAP_MS: i64 = 2_500;

/// Header reads `(time, name)` grouped by pop-up, in time order: a new group
/// starts where the box went away and came back (`HEAD_GROUP_GAP_MS`) or the
/// name changes to another player (`resolve`), except one odd read between
/// two reads of the same player, which is a misread. Reads that resolve to
/// no one join the group they fall in. Each group is indexes into `reads`.
pub fn head_groups(reads: &[(i64, &str)], resolve: impl Fn(&str) -> Option<usize>) -> Vec<Vec<usize>> {
    let mut order: Vec<usize> = (0..reads.len()).collect();
    order.sort_by_key(|&i| reads[i].0);
    // (who, members) per group.
    let mut groups: Vec<(Option<usize>, Vec<usize>)> = Vec::new();
    for &i in &order {
        let who = resolve(reads[i].1);
        let fresh = match groups.last() {
            None => true,
            Some((gw, members)) => reads[i].0 - reads[*members.last().unwrap()].0 > HEAD_GROUP_GAP_MS || matches!((gw, who), (Some(a), Some(b)) if *a != b),
        };
        if fresh {
            groups.push((who, vec![i]));
        } else {
            let g = groups.last_mut().unwrap();
            g.0 = g.0.or(who);
            g.1.push(i);
        }
    }
    // One odd read between two of the same player: a misread, not a pop-up.
    let mut k = 1;
    while k + 1 < groups.len() {
        let near = |a: usize, b: usize| reads[*groups[b].1.first().unwrap()].0 - reads[*groups[a].1.last().unwrap()].0 <= HEAD_GROUP_GAP_MS;
        if groups[k].1.len() == 1 && groups[k - 1].0.is_some() && groups[k - 1].0 == groups[k + 1].0 && near(k - 1, k) && near(k, k + 1) {
            let (mid, next) = (groups.remove(k), groups.remove(k));
            groups[k - 1].1.extend(mid.1);
            groups[k - 1].1.extend(next.1);
        } else {
            k += 1;
        }
    }
    groups.into_iter().map(|g| g.1).collect()
}

/// The name of the pop-up an event's header reads belong to: the reads
/// grouped by pop-up (`head_groups`), the latest group that had started by
/// the event's time (`HEAD_LEAD_MS` early allowed, as `heads_of`), voted on
/// by itself (`head_name`). A later pop-up's reads (the next kill, a few
/// seconds on) never vote in it.
pub fn head_name_at(reads: &[(i64, &str)], event_t: i64, resolve: impl Fn(&str) -> Option<usize> + Copy) -> Option<usize> {
    let groups = head_groups(reads, resolve);
    let started = |g: &&Vec<usize>| g.iter().map(|&i| reads[i].0).min().is_some_and(|t| t <= event_t + HEAD_LEAD_MS);
    let g = groups.iter().rev().find(started).or(groups.first())?;
    head_name(&g.iter().map(|&i| reads[i].1).collect::<Vec<_>>(), resolve)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gunhilda's and Sigrid's assist pop-ups one after the other, two
    /// seconds apart (Las Vegas 2026-12-04, SIGRID at 1796422950811): a
    /// misread between, a name the board lacks, and a long gap to the next.
    #[test]
    fn a_pop_ups_reads_vote_apart_from_the_next_ones() {
        let names = ["Sigrid", "Gunhilda", "Poppy"];
        let res = |r: &str| names.iter().position(|n| crate::text::name_similarity(n, r) >= 0.7);
        let reads = [(0, "SIGRID"), (1_000, "SIGRID"), (2_000, "GUNHILDA"), (3_000, "GUNHILDA"), (4_000, "GUNHILDA")];
        assert_eq!(head_groups(&reads, res), vec![vec![0, 1], vec![2, 3, 4]]);
        assert_eq!(head_name_at(&reads, 0, res), Some(0));
        assert_eq!(head_name_at(&reads, 500, res), Some(0));
        assert_eq!(head_name_at(&reads, 2_000, res), Some(1));
        // One odd read inside a pop-up is a misread; an unread one joins.
        let reads = [(0, "SIGRID"), (1_000, "POPPY"), (2_000, "SIGRID"), (3_000, "xx")];
        assert_eq!(head_groups(&reads, res), vec![vec![0, 1, 2, 3]]);
        // The box away and back with the same name is two pop-ups.
        let reads = [(0, "SIGRID"), (1_000, "SIGRID"), (9_000, "SIGRID")];
        assert_eq!(head_groups(&reads, res), vec![vec![0, 1], vec![2]]);
    }

    #[test]
    fn rows_pair_one_to_one_nearest_first() {
        // Two pop-ups, one row: the row goes to the nearer one only.
        assert_eq!(pair(&[10_000, 13_000], &[13_500], 7_000, 7_000), vec![None, Some(0)]);
        // Each its own.
        assert_eq!(pair(&[10_000, 13_000], &[10_500, 13_500], 7_000, 7_000), vec![Some(0), Some(1)]);
        // Out of reach.
        assert_eq!(pair(&[10_000], &[18_000], 7_000, 7_000), vec![None]);
    }

    /// TDM 2026-12-04 18:31, 11:54-11:59: Seke then XorppvLFFJ. The second
    /// pop-up's row never goes to the first.
    #[test]
    fn queued_pop_ups_never_pair_across() {
        // Rows at 11:57 and 11:59; pop-ups at 11:54 and 11:58. Nearest first
        // would pair 11:58 with 11:57 and then 11:54 with 11:59: crossed.
        let ev = [714_000, 718_000];
        let rows = [717_000, 719_000];
        assert_eq!(pair(&ev, &rows, 7_000, 7_000), vec![Some(0), Some(1)]);
    }

    #[test]
    fn a_header_belongs_to_the_latest_pop_up_up_to_it() {
        // Kills at 7:59 and 8:04; headers read at 8:01 (GbmBpisss) and 8:05
        // (SizKumDufz).
        let ev = [479_000, 484_000];
        assert_eq!(heads_of(&ev, &[481_000, 485_000, 483_500, 495_000], |_, _| false), vec![Some(0), Some(1), Some(1), None]);
    }

    #[test]
    fn header_reads_vote() {
        let names = ["GbmBpisss", "SizKumDufz"];
        let res = |r: &str| names.iter().position(|n| crate::text::name_similarity(n, r) >= 0.7);
        assert_eq!(head_name(&["GBMBPISSS", "grmrnbbb", "GBMBPlSSS"], res), Some(0));
        assert_eq!(head_name(&["zzz"], res), None);
    }
}
