//! Reading-accuracy scoring (dev only): what the reader returned for a
//! saved picture against a hand-written answer.

use anyhow::{Context, Result, bail};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Kill,
    Revive,
    SelfElim,
    /// A team-wipe row: team name > team name.
    TeamWipe,
}

/// One kill-feed row as it really is on a picture.
#[derive(Debug, Clone)]
pub struct Answer {
    pub pic: String,
    pub killer: String,
    pub action: Action,
    pub victim: String,
    /// Fading out or covered: scored apart.
    pub obstructed: bool,
}

/// A read name below this similarity to every player is no player.
pub const MIN_SIM: f32 = 0.5;

/// The answers file, grouped by picture in file order. Tab-separated
/// `pic  killer  action  victim  [obstructed]`; `#` starts a comment; a
/// picture with an empty feed is `pic  -  -  -`.
pub fn load_answers(path: &Path) -> Result<Vec<(String, Vec<Answer>)>> {
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let mut out: Vec<(String, Vec<Answer>)> = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim_end();
        if line.trim().is_empty() {
            continue;
        }
        let f: Vec<&str> = line.split('\t').map(str::trim).collect();
        if f.len() < 4 {
            bail!("line {}: need pic, killer, action, victim", n + 1);
        }
        let pic = f[0].to_string();
        if out.last().is_none_or(|(p, _)| *p != pic) {
            out.push((pic.clone(), Vec::new()));
        }
        if f[2] == "-" {
            continue;
        }
        let action = match f[2] {
            "kill" => Action::Kill,
            "revive" => Action::Revive,
            "self" => Action::SelfElim,
            "team" => Action::TeamWipe,
            a => bail!("line {}: unknown action {a}", n + 1),
        };
        let obstructed = f.get(4).is_some_and(|s| *s == "obstructed");
        out.last_mut().unwrap().1.push(Answer { pic, killer: f[1].into(), action, victim: f[3].into(), obstructed });
    }
    Ok(out)
}

/// Every player named in these answers.
pub fn roster(answers: &[Answer]) -> Vec<String> {
    let mut r: Vec<String> = Vec::new();
    for a in answers {
        for n in [&a.killer, &a.victim] {
            if !r.contains(n) {
                r.push(n.clone());
            }
        }
    }
    r
}

/// The player a read name is closest to, if it is close to any.
pub fn closest<'a>(read: &str, roster: &'a [String]) -> Option<&'a str> {
    roster
        .iter()
        .map(|n| (n, crate::text::name_similarity(read, n)))
        .filter(|(_, s)| *s >= MIN_SIM)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(n, _)| n.as_str())
}

#[derive(Debug, Default, Clone)]
pub struct Score {
    pub right: usize,
    pub total: usize,
    pub obstructed_right: usize,
    pub obstructed_total: usize,
    pub extra: usize,
    pub misses: Vec<String>,
}

impl Score {
    pub fn add(&mut self, o: Score) {
        self.right += o.right;
        self.total += o.total;
        self.obstructed_right += o.obstructed_right;
        self.obstructed_total += o.obstructed_total;
        self.extra += o.extra;
        self.misses.extend(o.misses);
    }
}

/// One picture: each answer row is right when some read row names the
/// same two players (and the same action, once the reader gives one).
/// Read rows no answer claims are `extra`.
pub fn score_picture(answers: &[&Answer], read: &[(String, Option<Action>, String)], roster: &[String]) -> Score {
    let mut s = Score::default();
    let mut used = vec![false; read.len()];
    for a in answers {
        let hit = read.iter().enumerate().position(|(i, (k, act, v))| {
            !used[i] && closest(k, roster) == Some(a.killer.as_str()) && closest(v, roster) == Some(a.victim.as_str()) && act.is_none_or(|x| x == a.action)
        });
        if let Some(i) = hit {
            used[i] = true;
        }
        let (right, total) = if a.obstructed { (&mut s.obstructed_right, &mut s.obstructed_total) } else { (&mut s.right, &mut s.total) };
        *total += 1;
        if hit.is_some() {
            *right += 1;
        } else if !a.obstructed {
            s.misses.push(format!("{} > {}", a.killer, a.victim));
        }
    }
    s.extra = used.iter().filter(|u| !**u).count();
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ans(k: &str, v: &str) -> Answer {
        Answer { pic: "p".into(), killer: k.into(), action: Action::Kill, victim: v.into(), obstructed: false }
    }
    fn read(k: &str, v: &str) -> (String, Option<Action>, String) {
        (k.into(), None, v.into())
    }
    fn names(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn exact_row_is_right() {
        let a = ans("HotGerere", "Gmisszv");
        let s = score_picture(&[&a], &[read("HotGerere", "Gmisszv")], &names(&["HotGerere", "Gmisszv"]));
        assert_eq!((s.right, s.total, s.extra), (1, 1, 0));
    }

    #[test]
    fn misspelt_but_right_player_is_right() {
        let a = ans("HotGerere", "Ikkorukm_Ito1");
        let s = score_picture(&[&a], &[read("HotGerere", "Ikkorukm_It01")], &names(&["HotGerere", "Ikkorukm_Ito1"]));
        assert_eq!(s.right, 1);
    }

    #[test]
    fn clan_tag_alone_is_not_the_name() {
        let a = ans("HotGerere", "Gmisszv");
        let s = score_picture(&[&a], &[read("ATUFK", "Gmisszv")], &names(&["HotGerere", "Gmisszv"]));
        assert_eq!((s.right, s.misses.len()), (0, 1));
    }

    #[test]
    fn similar_names_pick_the_closer_player() {
        let roster = names(&["HotGerere", "Fap", "Fapp44"]);
        let a = ans("HotGerere", "Fapp44");
        assert_eq!(score_picture(&[&a], &[read("HotGerere", "Fap44")], &roster).right, 1);
        assert_eq!(score_picture(&[&a], &[read("HotGerere", "Fap")], &roster).right, 0);
    }

    #[test]
    fn invented_row_counts_as_extra() {
        let s = score_picture(&[], &[read("HotGerere", "Gmisszv")], &names(&["HotGerere", "Gmisszv"]));
        assert_eq!((s.extra, s.total), (1, 0));
    }

    #[test]
    fn obstructed_rows_are_counted_apart() {
        let mut a = ans("HotGerere", "Gmisszv");
        a.obstructed = true;
        let s = score_picture(&[&a], &[], &names(&["HotGerere", "Gmisszv"]));
        assert_eq!((s.obstructed_total, s.obstructed_right, s.total), (1, 0, 0));
    }

    #[test]
    fn team_wipe_row_loads() {
        let p = std::env::temp_dir().join("fr_accuracy_team.tsv");
        std::fs::write(&p, "a.jpg\tThe Big Splash\tteam\tThe Boundless\nb.jpg\t-\t-\t-\n").unwrap();
        let pics = load_answers(&p).unwrap();
        assert_eq!(pics.len(), 2);
        assert_eq!(pics[0].1[0].action, Action::TeamWipe);
        assert!(pics[1].1.is_empty());
    }

    #[test]
    fn missing_victim_is_a_miss() {
        let a = ans("HotGerere", "Gmisszv");
        let s = score_picture(&[&a], &[read("HotGerere", "")], &names(&["HotGerere", "Gmisszv"]));
        assert_eq!(s.right, 0);
    }
}
