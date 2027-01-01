//! Which known name a read holds. A pop-up or kill-feed name is one of the
//! 12-30 players on the game's TAB board, so instead of spelling it out and
//! comparing spellings, each roster name is scored against the reader's
//! letter likelihoods (`Letters`, PaddleOCR's per-step output) the way the
//! reader itself was trained (CTC): over every way the name's letters can
//! line up with the steps. O/0, a smudged letter or a clipped first letter
//! then cost a little for the right name and a lot for every other one.

use crate::types::Letters;

/// ln p of a letter that is not among a step's likeliest.
const FLOOR: f32 = -12.0;
/// The cost of a read letter left over before or after the name: a clan tag
/// or junk beside it. Every roster name pays it alike.
pub const EXTRA: f32 = 1.0;

/// A name's letters as the reader's are kept: letters and digits, upper case.
fn target(name: &str) -> Vec<char> {
    name.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_uppercase()).collect()
}

/// How much less likely `name` is than the reader's own read of `letters`,
/// in nats: 0 when the read is the name exactly. The least, over the ways
/// the name can line up with the steps (each letter over one or more
/// steps, blanks between, a doubled letter needs a blank between), of how
/// much less likely each step's part is than the step's likeliest; letters
/// read before or after the name cost `EXTRA` each.
pub fn cost(letters: &Letters, name: &str) -> f32 {
    let tgt = target(name);
    let steps = &letters.steps;
    if tgt.is_empty() || steps.is_empty() {
        return f32::INFINITY;
    }
    // Extended labels: blank, c1, blank, c2, ..., cL, blank.
    let ext: Vec<Option<char>> = (0..2 * tgt.len() + 1).map(|j| if j % 2 == 1 { Some(tgt[j / 2]) } else { None }).collect();
    let n = ext.len();
    let lp = |t: usize, c: Option<char>| match c {
        None => steps[t].blank,
        Some(c) => steps[t].top.iter().find(|(k, _)| *k == c).map_or(FLOOR, |(_, p)| *p),
    };
    let best = |t: usize| steps[t].top.first().map_or(steps[t].blank, |(_, p)| p.max(steps[t].blank));
    let greedy = |t: usize| steps[t].top.first().filter(|(_, p)| *p > steps[t].blank).map(|(c, _)| *c);
    // A step that starts a read letter, outside the name, costs EXTRA.
    let spare = |t: usize| match greedy(t) {
        Some(c) if t == 0 || greedy(t - 1) != Some(c) => EXTRA,
        _ => 0.0,
    };
    // The name ends on its last letter or the blank after it.
    let ended = |d: &[f32]| d[n - 1].min(d[n - 2]);
    const INF: f32 = f32::INFINITY;
    // States: before the name, the extended labels, after the name.
    let mut pre = spare(0);
    let mut d = vec![INF; n];
    d[0] = best(0) - lp(0, ext[0]);
    d[1] = best(0) - lp(0, ext[1]);
    let mut post = INF;
    for t in 1..steps.len() {
        let mut nd = vec![INF; n];
        for j in 0..n {
            let mut m = d[j];
            if j >= 1 {
                m = m.min(d[j - 1]);
            }
            if j >= 2 && ext[j].is_some() && ext[j] != ext[j - 2] {
                m = m.min(d[j - 2]);
            }
            if j <= 1 {
                m = m.min(pre);
            }
            if m < INF {
                nd[j] = m + best(t) - lp(t, ext[j]);
            }
        }
        post = post.min(ended(&d)) + spare(t);
        pre += spare(t);
        d = nd;
    }
    ended(&d).min(post)
}

/// The roster name `letters` most likely hold: (index, its cost, how much
/// more the next best costs). None for an empty roster.
pub fn pick(letters: &Letters, roster: &[String]) -> Option<(usize, f32, f32)> {
    let mut costs: Vec<(usize, f32)> = roster.iter().enumerate().map(|(i, n)| (i, cost(letters, n))).collect();
    costs.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
    let (i, c) = *costs.first()?;
    let margin = costs.get(1).map_or(f32::INFINITY, |s| s.1 - c);
    Some((i, c, margin))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::LetterStep;

    /// Steps from a sure read: each char a letter at ln 0 (others FLOOR),
    /// '-' a blank.
    fn sure(s: &str) -> Letters {
        Letters {
            steps: s
                .chars()
                .map(|c| if c == '-' { LetterStep { blank: 0.0, top: vec![] } } else { LetterStep { blank: -10.0, top: vec![(c, 0.0)] } })
                .collect(),
        }
    }

    #[test]
    fn an_exact_read_costs_nothing() {
        assert_eq!(cost(&sure("-SEKE-"), "Seke"), 0.0);
        // A doubled letter needs a blank between.
        assert_eq!(cost(&sure("-GBMBPIS-S-S-"), "GbmBpisss"), 0.0);
    }

    #[test]
    fn a_tag_costs_extra_per_letter() {
        assert_eq!(cost(&sure("-ROHNT--OZKEBA-"), "OZKEBA"), 5.0 * EXTRA);
    }

    #[test]
    fn a_look_alike_beats_other_names() {
        // "ZEILNXO8", with 0 a close second at the O.
        let mut l = sure("-ZEILNXO8-");
        l.steps[7].top = vec![('O', -0.4), ('0', -1.1)];
        let roster = vec!["Seke".to_string(), "ZEILNX08".to_string(), "Zeilnx".to_string()];
        let (i, c, margin) = pick(&l, &roster).unwrap();
        assert_eq!(i, 1);
        assert!(c < 1.0 && margin > 1.0, "cost {c} margin {margin}");
    }

    #[test]
    fn a_clipped_first_letter_still_picks_the_name() {
        let roster = vec!["GbmBpisss".to_string(), "HotGerere".to_string()];
        let (i, _, margin) = pick(&sure("--MBPIS-S-S-"), &roster).unwrap();
        assert_eq!(i, 0);
        assert!(margin > 10.0);
    }
}
