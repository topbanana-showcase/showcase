//! TEMPORARY-DIAL, for feedback only: "Help us make better highlights" (ui/dial.js). The
//! player sees a few of their own clips in two versions, and picks the one that starts
//! better. Here is what that page needs of the app: which clips, where else each could
//! start, by what the report already knows (no video is read), and one small file with
//! the picks. How to take it out is on top of ui/dial.js.
//!
//! Where the player wants a clip to start isn't part of this: it's in the game's report
//! (`Mark::from_ms`) and stays when this goes.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::UNIX_EPOCH;

use finals_core::hp;
use finals_core::lobby::OWN_SLOT;
use finals_core::moments::{self, Moment};
use finals_core::objectives::ObjectiveKind;
use finals_core::opening;
use finals_core::session::{EventKind, EventStatus, Match, Session};
use finals_core::settings::config_dir;
use finals_core::store::{SessionSummary, Store, once_free, write_atomic};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::State;

use crate::AppState;

/// Asked only after so many finished games, every round again, and about the latest of them.
const GAMES: usize = 5;
const LATEST: usize = 15;
/// The file never gets bigger than this: a round is about 6 kB of it.
const FILE_MAX: usize = 1_000_000;

/// Never further back than this, and what a clip nothing leads up to shows (as `opening`).
const MOST_MS: i64 = 20_000;
const LEAST_MS: i64 = 3_800;
/// This close together it is one stretch of a fight: no clip starts in the middle of one.
const LINK_MS: i64 = 3_000;
/// Nothing for longer than this: what is before it was another fight.
const APART_MS: i64 = 10_000;
/// An elim, a steal: a clip doesn't start right on it, nor leaves out what it is about.
const AFTER_MS: i64 = 1_500;
/// Losses under this say nothing to a player.
const HIT: i16 = 10;

/// What the report knows of the time around a clip, in seconds from its first elim, and
/// after a hit the health that was left.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
enum Seen {
    Hit(&'static str, f64, i16),
    Other(&'static str, f64),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct Start {
    id: usize,
    from_ms: i64,
    /// Seconds before the first elim.
    same: f64,
    /// The health then, where it's known.
    #[serde(skip_serializing_if = "Option::is_none")]
    hp: Option<i16>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Clip {
    id: String,
    at_ms: i64,
    to_ms: i64,
    /// The start the app made.
    now: usize,
    /// Of a game since the last round: those are asked about first.
    fresh: bool,
    marks: Vec<Seen>,
    starts: Vec<Start>,
}

/// What happened in the round: what, and when.
fn seen(m: &Match) -> Vec<(&'static str, i64)> {
    let me = m.lobby.players.iter().find(|p| p.is_player).map(|p| &p.name);
    let events = m.events.iter().filter(|e| !matches!(e.status, EventStatus::Duplicate | EventStatus::Inferred | EventStatus::Removed));
    let mut out: Vec<_> = events.filter_map(|e| {
        let what = match e.kind {
            EventKind::Elim => "elim",
            EventKind::Assist => "assist",
            // Without a teammate's name it was the player who got back up.
            EventKind::Revive if e.detail.is_some() => "revive",
            EventKind::Death => "down",
            _ => return None,
        };
        Some((what, e.t_ms))
    }).collect();
    for k in m.kills.iter().filter(|k| !k.duplicate && !k.team_wipe && k.victim.is_some()) {
        let mine = me.is_some() && k.victim.as_ref() == me;
        if k.revive && mine {
            out.push(("revived", k.t_ms));
        } else if !k.revive && !mine && me.is_some() && k.victim_team.as_deref() == Some(OWN_SLOT) {
            out.push(("mate_down", k.t_ms));
        }
    }
    out.sort_by_key(|x| x.1);
    out
}

/// Every time the player lost health: when, and what was left.
fn hits(m: &Match) -> Vec<(i64, i16)> {
    m.health.own.windows(2).filter(|w| w[1].1 >= 0 && w[0].1 - w[1].1 >= HIT).map(|w| (m.health.from_ms + w[1].0 as i64 * 100, w[1].1)).collect()
}

/// Where else a clip could start and still make sense: right before its first elim, and
/// before each stretch of the fight that led up to it. `from`: as far back as it can go.
fn starts(m: &Match, x: &Moment, from: i64) -> Vec<i64> {
    let (at, seen) = (x.at_ms, seen(m));
    let last = |kinds: &[&str]| seen.iter().filter(|s| kinds.contains(&s.0) && s.1 < at).map(|s| s.1).max();
    // Not into the fight before, nor to where the player lay on the floor for good.
    let down = last(&["down"]).filter(|&d| !last(&["revived"]).is_some_and(|r| r > d));
    let back = down.map(|d| m.health.own.iter().filter(|h| h.1 > 0).map(|h| m.health.from_ms + h.0 as i64 * 100).find(|&t| t > d + 2_000).unwrap_or(at));
    let least = [Some(from), Some(at - MOST_MS), last(&["elim"]).map(|t| t + AFTER_MS), back].into_iter().flatten().max().unwrap_or(from);
    // The steal it is about stays in it.
    let steal = m.objectives.iter().filter(|o| o.kind == ObjectiveKind::CashoutStolen && (x.start_ms..at).contains(&o.t_ms)).map(|o| o.t_ms - AFTER_MS).min();
    let most = steal.unwrap_or(i64::MAX).min(at - LEAST_MS);

    // Shown so long before each of them (as `opening`).
    let lead = |what: &str| match what { "assist" => 2_000, "hurt" => 1_100, _ => 1_300 };
    let mut led: Vec<(i64, i64)> = seen.iter().filter(|s| matches!(s.0, "assist" | "revive" | "revived" | "mate_down")).map(|s| (s.1, s.1 - lead(s.0))).chain(hits(m).iter().map(|h| (h.0, h.0 - lead("hurt")))).filter(|l| l.0 < at).collect();
    led.sort_by_key(|l| std::cmp::Reverse(l.0));
    let (mut out, mut on, mut show) = (vec![at - LEAST_MS], at, None);
    for (t, from) in led {
        if on - t > LINK_MS {
            out.extend(show);
        }
        if on - t > APART_MS || at - t > MOST_MS {
            show = None;
            break;
        }
        (on, show) = (t, Some(from));
    }
    out.extend(show);
    let mut out: Vec<i64> = out.into_iter().map(|t| t.min(at - LEAST_MS)).filter(|t| (least..=most).contains(t)).collect();
    out.sort();
    out.dedup();
    out
}

/// The clips of a game that could be asked about, the best first. The page takes those
/// with two starts that really differ, a few of them (`Dial.choose`).
fn clips(store: &Store, id: &str, s: &Session) -> Vec<Clip> {
    // Where some of its fights began isn't known yet.
    if opening::wanted(store, s) {
        return Vec::new();
    }
    let all = store.moments(s);
    let of = |x: &Moment| {
        let m = s.matches.get(x.round)?;
        // The player said something about its start already.
        if !x.watch || x.rest || x.vote < 0 || s.marks.iter().any(|k| k.from_ms.is_some() && (x.start_ms..=x.end_ms).contains(&k.at_ms)) {
            return None;
        }
        opening::of(s, x.at_ms)?.from_ms?;
        let mut film: Vec<(i64, i64)> = s.chunks.iter().filter(|c| store.chunk_path(&c.file).exists()).map(|c| (c.start_ms, c.end_ms)).collect();
        film.sort();
        // All of it is there, without a hole.
        let mut from = film.iter().find(|f| (f.0..f.1).contains(&x.at_ms))?.0;
        for f in film.iter().rev().filter(|f| f.1 <= x.at_ms + 2_000) {
            if f.0 < from && from - f.1 <= 500 {
                from = f.0;
            }
        }
        let before = all.iter().filter(|o| o.end_ms <= x.start_ms).map(|o| o.end_ms).max().unwrap_or(i64::MIN);
        let other = starts(m, x, from.max(before).max(m.started_ms).max(x.end_ms - 60_000));
        let secs = |t: i64| (t - x.at_ms) as f64 / 1_000.0;
        let mut starts: Vec<Start> = std::iter::once(x.start_ms).chain(other.into_iter().filter(|&t| t != x.start_ms)).enumerate().map(|(i, t)| Start { id: i + 1, from_ms: t, same: -secs(t), hp: hp::at(&m.health.own, m.health.tenths(t)) }).collect();
        starts.sort_by_key(|x| x.from_ms);
        let near = |t: i64| t >= x.at_ms - MOST_MS - 4_000 && t <= x.end_ms;
        let mut marks: Vec<(i64, Seen)> = seen(m).into_iter().map(|(what, t)| (t, Seen::Other(what, secs(t)))).chain(hits(m).into_iter().map(|(t, left)| (t, Seen::Hit("hurt", secs(t), left)))).filter(|x| near(x.0)).collect();
        marks.sort_by_key(|x| x.0);
        Some(Clip { id: id.into(), at_ms: x.at_ms, to_ms: x.end_ms, now: 1, fresh: true, marks: marks.into_iter().map(|x| x.1).collect(), starts })
    };
    all.iter().filter_map(of).filter(|c| c.starts.len() > 1).collect()
}

/// The file with the picks, and what of it goes with the feedback, in plain lines.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Kept {
    /// The page's own: what was asked, and the picks.
    #[serde(default)]
    state: Value,
    #[serde(default)]
    lines: String,
    /// The finished games since `since`, by when they started. Kept here, so a game
    /// that is deleted afterwards still counts.
    #[serde(default)]
    played: Vec<i64>,
    /// The end of the last round, or "Not now". None: a file from before there were rounds.
    #[serde(default)]
    since: Option<i64>,
}

fn file(dir: &Path) -> PathBuf {
    dir.join("clip-feedback.json")
}

/// One at a time: the count and the page write the same file.
static FILE: Mutex<()> = Mutex::new(());

/// What is in the file. None: there is one, but it can't be read now.
fn read(dir: &Path) -> Option<Kept> {
    match once_free(|| std::fs::read(file(dir))) {
        Ok(b) => serde_json::from_slice(&b).ok(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Kept::default()),
        Err(_) => None,
    }
}

/// The same, to write it next (with `FILE` held). A damaged one is set aside and it begins
/// anew: left as it was it could never be read, and the card stayed away for good.
fn open(dir: &Path) -> Option<Kept> {
    let k = read(dir);
    let bytes = if k.is_none() { std::fs::read(file(dir)).ok()? } else { return k };
    if let Err(e) = serde_json::from_slice::<Kept>(&bytes) {
        log::warn!("the clip feedback is damaged, it begins anew: {e}");
        once_free(|| std::fs::rename(file(dir), dir.join("clip-feedback.damaged.json"))).ok()?;
    }
    read(dir)
}

fn kept(dir: &Path) -> Kept {
    read(dir).unwrap_or_default()
}

fn list<'a>(state: &'a Value, what: &str) -> &'a [Value] {
    state[what].as_array().map_or(&[], |l| l)
}

/// Games are counted from here. In a file from before there were rounds: the newest clip
/// it asked about, or when "Not now" was pressed, which was the last time it was written.
fn since(dir: &Path, k: &Kept) -> i64 {
    let written = || std::fs::metadata(file(dir)).ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok().map(|d| d.as_millis() as i64);
    let asked = || list(&k.state, "clips").iter().filter_map(|c| c["at_ms"].as_i64()).max();
    k.since.or_else(|| if k.state["ask"] == "later" { written() } else { asked() }).unwrap_or(0)
}

/// A finished game with highlights, against people.
fn counts(g: &SessionSummary) -> bool {
    g.ended_ms.is_some() && !g.reading && !g.reading_again && !g.bots && !(g.moments.is_empty() && g.rest.is_empty())
}

/// Adds the finished games it doesn't know yet, by when they started.
fn count(dir: &Path, games: impl Iterator<Item = i64>) -> Option<Kept> {
    let _one = FILE.lock();
    let mut k = open(dir)?;
    let since = since(dir, &k);
    let new: Vec<i64> = games.filter(|t| *t > since && !k.played.contains(t)).collect();
    if !new.is_empty() && k.state["ask"] != "never" {
        k.since = Some(since);
        k.played.extend(new);
        keep(dir, &k).ok()?;
    }
    Some(k)
}

/// The list of games was asked for: also after every game, and before one is deleted.
pub fn played(games: &[SessionSummary]) {
    count(&config_dir(), games.iter().filter(|g| counts(g)).map(|g| g.started_ms));
}

/// What the page wrote. `counted`: a round is over, or it's "Not now": from `now` on
/// the games count for the next one.
fn save(dir: &Path, state: Value, lines: String, counted: bool, now: i64) -> anyhow::Result<()> {
    let _one = FILE.lock();
    let k = open(dir).unwrap_or_default();
    let (played, since) = if counted { (Vec::new(), Some(now)) } else { (k.played.clone(), Some(since(dir, &k))) };
    keep(dir, &Kept { state, lines, played, since })
}

fn keep(dir: &Path, k: &Kept) -> anyhow::Result<()> {
    let b = serde_json::to_vec(k)?;
    anyhow::ensure!(b.len() <= FILE_MAX, "Too much was written for one file.");
    write_atomic(&file(dir), &b)
}

/// What the player typed for the feedback, and their picks under it.
pub fn with(words: String) -> String {
    under(words, &kept(&config_dir()))
}

fn under(words: String, k: &Kept) -> String {
    let picks = if k.lines.trim().is_empty() { String::new() } else { format!("\n\n== Clip starts they picked\n{}", k.lines.trim()) };
    format!("{}\n\nClip starts: {}{picks}", words.trim(), so_far(k))
}

/// How far they are with it, in a few words: why there are no picks, if there are none.
fn so_far(k: &Kept) -> String {
    let (s, new) = (&k.state, k.played.len());
    let games = |n: usize| format!("{n} game{}", if n == 1 { "" } else { "s" });
    let (round, ask, over) = (s["round"].as_u64().unwrap_or(1), s["ask"].as_str().unwrap_or(""), s["over"] == true);
    let (shown, clips) = (s["shown"].as_u64().unwrap_or(0), list(s, "clips"));
    let begun = over || s["read"] == true && !clips.is_empty();
    let mut out = Vec::new();
    if begun {
        let done = clips.iter().filter(|c| !s["picks"][format!("{}:{}", c["id"].as_str().unwrap_or(""), c["at_ms"])]["pick"].is_null()).count();
        out.push(format!("round {round}, {done} of {} done", clips.len()));
        if over && done < clips.len() {
            out.push("the others skipped".into());
        }
    } else if shown > 0 {
        out.push(format!("{}shown {}", if round > 1 { format!("round {round} ") } else { String::new() }, if shown == 1 { "once".into() } else { format!("{shown} times") }));
        if ask.is_empty() {
            out.push("not opened".into());
        }
    } else if ask.is_empty() {
        return format!("never asked ({} with highlights so far)", games(new));
    }
    match ask {
        "later" => out.push(format!("Not now{}", s["no_on"].as_str().map(|d| format!(" on {d}")).unwrap_or_default())),
        "never" => out.push("Don't ask again".into()),
        _ => {}
    }
    if ask != "never" && (over || ask == "later") {
        out.push(format!("{} since", games(new)));
    }
    out.join(", ")
}

#[derive(Serialize)]
pub struct Asked {
    state: Value,
    /// Enough games since the last round.
    ready: bool,
    clips: Vec<Clip>,
}

/// Are clips to be looked for: for a new round, or to begin one by hand after "Not now"?
/// Not while one is going on: there's a clip without a pick that can still be watched (`plays`: its game, and when it was).
fn wanted(state: &Value, ready: bool, plays: impl Fn(&str, i64) -> bool) -> bool {
    let clips = if state["over"] == true { &[] } else { list(state, "clips") };
    let on = clips.iter().any(|c| c["id"].as_str().is_some_and(|id| plays(id, c["at_ms"].as_i64().unwrap_or(0)) && state["picks"][format!("{id}:{}", c["at_ms"])]["pick"].is_null()));
    state["ask"] != "never" && !on && (ready || state["ask"] == "later" && clips.is_empty())
}

/// What was asked so far, and what could be asked in a new round. None: not now, ask again later.
#[tauri::command(async)]
pub fn dial_in(state: State<AppState>) -> Result<Option<Asked>, String> {
    if state.game_running.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let mut games = state.folders()?.summaries();
    games.retain(counts);
    let dir = config_dir();
    let Some(k) = count(&dir, games.iter().map(|g| g.started_ms)) else { return Ok(None) };
    let (ready, since) = (k.state["ask"] != "never" && k.played.len() >= GAMES, since(&dir, &k));
    let plays = |id: &str, at: i64| games.iter().any(|g| g.id == id && !g.footage_deleted && g.moments.iter().any(|m| m.watch && (m.at_ms - at).abs() < 2_000));
    if !wanted(&k.state, ready, plays) {
        return Ok(Some(Asked { state: k.state, ready, clips: Vec::new() }));
    }
    games.sort_by_key(|g| std::cmp::Reverse(g.started_ms));
    let of = |g: &SessionSummary| state.report(&g.id).ok().map(|(store, s)| clips(&store, &g.id, &s).into_iter().map(|c| Clip { fresh: g.started_ms > since, ..c }).collect::<Vec<_>>());
    let clips = games.iter().take(LATEST).filter_map(of).flatten().collect();
    Ok(Some(Asked { state: k.state, ready, clips }))
}

#[tauri::command(async)]
pub fn dial_save(asked: Value, lines: String, counted: bool) -> Result<(), String> {
    let now = UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis() as i64);
    save(&config_dir(), asked, lines, counted, now).map_err(|e| format!("{e:#}"))
}

/// From now on this clip starts there. `from_ms` None: where the app says.
#[tauri::command(async)]
pub fn dial_pick(state: State<AppState>, id: String, at_ms: i64, from_ms: Option<i64>) -> Result<(), String> {
    let (store, real) = state.store_of(&id)?;
    store.edit(&real, |s| moments::begin(s, &store.moments(s), at_ms, from_ms)).map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const AT: i64 = 100_000;

    /// A round from 0 to 5:00 with these events, kill rows and health.
    fn round(events: &[(&str, i64, Option<&str>)], rows: &[(bool, &str, &str, i64)], own: &[(i32, i16)]) -> Match {
        let events: Vec<Value> = events.iter().enumerate().map(|(i, (kind, t, who))| json!({ "id": i, "t_ms": t, "kind": kind, "detail": who, "source": "merged", "confidence": 0.9, "status": "confirmed" })).collect();
        let rows: Vec<Value> = rows.iter().map(|(up, who, team, t)| json!({ "t_ms": t, "killer_raw": "", "victim_raw": "", "revive": up, "victim": who, "victim_team": team })).collect();
        let mut m: Match = serde_json::from_value(json!({ "index": 1, "label": "Round 1", "started_ms": 0, "ended_ms": 300_000, "scoreboards": [], "stats": finals_core::session::Stats::default(), "events": events, "kills": rows })).unwrap();
        m.lobby.players = vec![finals_core::lobby::LobbyPlayer { name: "Me".into(), team: Some(OWN_SLOT.into()), is_player: true, ..Default::default() }];
        m.health.own = own.to_vec();
        m
    }

    fn clip(start_ms: i64) -> Moment {
        // Any moment will do; only its times count here.
        let mut s: Session = serde_json::from_value(json!({ "schema": 1, "id": "g", "player_name": "Me", "tournament": false, "chunks": [], "totals": finals_core::session::Stats::default(), "started_ms": 0, "ended_ms": 300_000, "matches": [], "marks": [{ "at_ms": AT, "start_ms": start_ms, "end_ms": AT + 12_000, "round": 0, "title": "x", "detail": "", "saved": true }] })).unwrap();
        s.matches = vec![round(&[], &[], &[])];
        moments::find(&s, &[]).remove(0)
    }

    #[test]
    fn a_start_is_right_before_the_elim_or_before_a_stretch_of_the_fight() {
        let x = clip(AT - 6_000);
        // Nothing led up to it: only one start makes sense.
        assert_eq!(starts(&round(&[("elim", AT, Some("a"))], &[], &[]), &x, 0), [AT - LEAST_MS]);
        // A revive, then a hit: before the one, or the other, never in between.
        let m = round(&[("revive", AT - 9_000, Some("Ann")), ("elim", AT, Some("a"))], &[], &[(700, 250), (955, 180), (960, 150)]);
        assert_eq!(starts(&m, &x, 0), [AT - 10_300, AT - 5_600, AT - LEAST_MS]);
        assert_eq!(starts(&m, &x, AT - 8_000), [AT - 5_600, AT - LEAST_MS], "the video begins later");
        // An assist long before that belongs to another fight, and nothing goes back over an elim.
        let m = round(&[("assist", AT - 19_500, Some("b")), ("revive", AT - 9_000, Some("Ann")), ("elim", AT, Some("a"))], &[], &[]);
        assert_eq!(starts(&m, &x, 0), [AT - 10_300, AT - LEAST_MS]);
        let m = round(&[("elim", AT - 9_500, Some("b")), ("revive", AT - 9_000, Some("Ann")), ("elim", AT, Some("a"))], &[], &[]);
        assert_eq!(starts(&m, &x, 0), [AT - LEAST_MS]);
    }

    #[test]
    fn it_never_starts_on_the_floor_and_never_leaves_out_the_steal() {
        let x = clip(AT - 9_000);
        let down = [("down", AT - 12_000, None), ("elim", AT, Some("a"))].map(|(k, t, w)| (if k == "down" { "death" } else { k }, t, w));
        let health = [(0, 250), (880, -1), (930, 250), (945, 200)];
        // Back in at 93.0: the hit at 94.5 is fine, the teammate who fell before isn't.
        let mate = [(false, "Ann", "blue", AT - 13_000)];
        assert_eq!(starts(&round(&down, &mate, &health), &x, 0), [AT - 6_600, AT - LEAST_MS]);
        // Got back up by a teammate: from there it's one fight.
        assert_eq!(starts(&round(&down, &[(true, "Me", "blue", AT - 8_000)], &[]), &x, 0), [AT - 9_300, AT - LEAST_MS]);
        let mut m = round(&[("revive", AT - 9_000, Some("Ann")), ("elim", AT, Some("a"))], &[], &[]);
        m.objectives = vec![serde_json::from_value(json!({ "t_ms": AT - 5_000, "kind": "cashout_stolen", "who": "you", "sure": true })).unwrap()];
        assert_eq!(starts(&m, &x, 0), [AT - 10_300]);
    }

    fn told(state: Value, played: usize) -> String {
        so_far(&Kept { state, played: vec![1; played], ..Default::default() })
    }

    #[test]
    fn what_goes_with_the_feedback_stands_under_the_words() {
        assert_eq!(under(" It works! ".into(), &Kept::default()), "It works!\n\nClip starts: never asked (0 games with highlights so far)");
        let k = Kept { state: json!({ "over": true, "clips": [{ "id": "g", "at_ms": 1 }], "picks": { "g:1": { "pick": 2 } } }), lines: "1. the later start\n".into(), ..Default::default() };
        assert_eq!(under(" It works! ".into(), &k), "It works!\n\nClip starts: round 1, 1 of 1 done, 0 games since\n\n== Clip starts they picked\n1. the later start");
    }

    #[test]
    fn one_line_says_why_there_are_no_picks() {
        let clips = json!([{ "id": "a", "at_ms": 1 }, { "id": "a", "at_ms": 2 }, { "id": "b", "at_ms": 3 }]);
        let picks = json!({ "a:1": { "pick": 2 }, "a:2": { "pick": "both" }, "b:3": { "say": "only words" } });
        assert_eq!(told(Value::Null, 3), "never asked (3 games with highlights so far)");
        assert_eq!(told(json!({ "shown": 1 }), 5), "shown once, not opened");
        assert_eq!(told(json!({ "shown": 4, "round": 2 }), 5), "round 2 shown 4 times, not opened");
        assert_eq!(told(json!({ "shown": 4, "ask": "later", "no_on": "2026-12-28" }), 1), "shown 4 times, Not now on 2026-12-28, 1 game since");
        assert_eq!(told(json!({ "ask": "later", "since": 7 }), 0), "Not now, 0 games since", "from before there were rounds");
        assert_eq!(told(json!({ "shown": 2, "ask": "never", "clips": clips }), 0), "shown 2 times, Don't ask again");
        assert_eq!(told(json!({ "round": 2, "read": true, "clips": clips, "picks": picks }), 5), "round 2, 2 of 3 done");
        assert_eq!(told(json!({ "read": true, "over": true, "clips": clips, "picks": picks }), 2), "round 1, 2 of 3 done, the others skipped, 2 games since");
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("showcase-dial-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
    fn games(dir: &Path, list: &[i64]) -> usize {
        count(dir, list.iter().copied()).unwrap().played.len()
    }

    #[test]
    fn deleted_games_still_count_and_every_round_counts_from_its_end() {
        let dir = folder("count");
        // They clean out their games after every evening.
        assert_eq!([games(&dir, &[10, 20]), games(&dir, &[]), games(&dir, &[30]), games(&dir, &[30, 40]), games(&dir, &[50])], [2, 2, 3, 4, 5]);
        // What the page writes leaves the count alone, until a round is over.
        save(&dir, json!({ "shown": 1 }), String::new(), false, 60).unwrap();
        assert_eq!(games(&dir, &[50]), 5);
        save(&dir, json!({ "over": true }), "x".into(), true, 60).unwrap();
        assert_eq!([games(&dir, &[10, 50]), games(&dir, &[50, 70]), games(&dir, &[70])], [0, 1, 1]);
        assert_eq!(kept(&dir).lines, "x");
        // Never again: nothing is counted.
        save(&dir, json!({ "ask": "never" }), String::new(), true, 80).unwrap();
        assert_eq!(games(&dir, &[90]), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_from_before_there_were_rounds_goes_on_with_all_its_picks() {
        let dir = folder("old");
        let clips: Vec<Value> = (1..=5).map(|i| json!({ "id": format!("g{i}"), "at_ms": i * 100, "to_ms": i * 100 + 9, "now": 1, "marks": [["revive", -9.5]], "starts": [{ "id": 1, "from_ms": 1, "same": 5.0 }] })).collect();
        let picks: Value = (1..=5).map(|i| (format!("g{i}:{}", i * 100), json!({ "about": "start", "pick": 2, "say": "mine" }))).collect::<serde_json::Map<_, _>>().into();
        let old = json!({ "state": { "topic": "start", "ask": "", "since": null, "over": true, "read": true, "clips": clips, "picks": picks }, "lines": "The app's start: 0." });
        std::fs::write(file(&dir), serde_json::to_vec_pretty(&old).unwrap()).unwrap();
        // Counted from the newest clip it asked about.
        assert_eq!([games(&dir, &[90, 490, 510, 520, 530]), games(&dir, &[540, 550])], [3, 5]);
        let k = kept(&dir);
        assert_eq!((&k.state, k.lines.as_str()), (&old["state"], "The app's start: 0."));
        assert_eq!(so_far(&k), "round 1, 5 of 5 done, 5 games since");
        assert!(wanted(&k.state, true, |id, _| id == "g1") && !wanted(&k.state, false, |id, _| id == "g1"));
        // "Not now" in one: from when it was written.
        std::fs::write(file(&dir), br#"{"state":{"ask":"later","since":9,"clips":[]},"lines":""}"#).unwrap();
        assert_eq!(games(&dir, &[500, i64::MAX]), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clips_are_looked_for_only_when_a_round_can_begin() {
        let on = json!({ "read": true, "clips": [{ "id": "a", "at_ms": 1 }, { "id": "b", "at_ms": 2 }], "picks": { "a:1": { "pick": 2 } } });
        let none = |_: &str, _: i64| false;
        assert!(!wanted(&on, true, |_, _| true), "one is going on");
        assert!(wanted(&on, true, |id, _| id == "a"), "what is left can't be watched anymore");
        assert!(!wanted(&on, true, |id, at| (id, at) == ("b", 2)), "asked about that very clip");
        assert!(!wanted(&on, false, |id, _| id == "a") && !wanted(&Value::Null, false, none) && wanted(&Value::Null, true, none));
        assert!(wanted(&json!({ "ask": "later" }), false, none), "by hand it's always there");
        assert!(!wanted(&json!({ "ask": "never" }), true, none));
    }

    #[test]
    fn the_picks_are_kept_in_a_file_of_their_own() {
        let dir = folder("file");
        assert!(kept(&dir).state.is_null() && kept(&dir).lines.is_empty());
        save(&dir, json!({ "picks": { "g:1": 2 } }), "x".into(), false, 1).unwrap();
        assert_eq!((kept(&dir).state["picks"]["g:1"].clone(), kept(&dir).lines), (json!(2), "x".into()));
        assert!(save(&dir, json!("x".repeat(FILE_MAX)), String::new(), false, 1).is_err());
        assert_eq!(kept(&dir).lines, "x", "what was there stays");
        // A hundred rounds fit, each pick as big as they come.
        let pick = json!({ "about": "start", "pick": 2, "say": "x".repeat(300), "sorts": ["elims", "steal"], "round": 1, "shown": [1, 2], "app": 1, "starts": [{ "id": 1, "s_before_first_elim": 12.4, "health": 249 }, { "id": 2, "s_before_first_elim": 6.7, "health": 249 }], "between": [{ "what": "mate_down", "s_before_first_elim": 9.1 }, { "what": "hurt", "s_before_first_elim": 4.2, "health": 155 }], "watched_s": { "1": 30, "2": 15 }, "met": true });
        let all: serde_json::Map<String, Value> = (0..500).map(|i| (format!("2026-12-26_20-59-00@C-Users-someone:{}", 1_766_000_000_000_i64 + i), pick.clone())).collect();
        save(&dir, json!({ "picks": all }), "x".repeat(500 * 600), false, 1).unwrap();
        std::fs::write(file(&dir), b"{").unwrap();
        assert!(kept(&dir).state.is_null(), "a damaged one is like none");
        // It was left as it is, and the card stayed away for good.
        assert_eq!(count(&dir, [5].into_iter()).unwrap().played, [5], "the count begins anew");
        assert_eq!(kept(&dir).played, [5]);
        assert_eq!(std::fs::read(dir.join("clip-feedback.damaged.json")).unwrap(), b"{", "and it is set aside");
        save(&dir, json!({ "ask": "later" }), "y".into(), true, 9).unwrap();
        assert_eq!((kept(&dir).lines, kept(&dir).since), ("y".into(), Some(9)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The clips of real games (copies of their reports): DIAL_FOLDER, and where to write them.
    #[test]
    #[ignore]
    fn of_real_games() {
        let store = Store { root: std::env::var("DIAL_FOLDER").unwrap().into() };
        let mut all = Vec::new();
        for s in store.list_sessions() {
            let of = clips(&store, &s.id, &s);
            println!("{} {} highlights, {} to ask about{}", s.id, store.moments(&s).len(), of.len(), if opening::wanted(&store, &s) { ", an opening is still wanted" } else { "" });
            all.push((s.started_ms, of));
        }
        all.sort_by_key(|x| std::cmp::Reverse(x.0));
        std::fs::write(std::env::var("DIAL_OUT").unwrap(), serde_json::to_vec_pretty(&all.into_iter().flat_map(|x| x.1).collect::<Vec<_>>()).unwrap()).unwrap();
    }
}
