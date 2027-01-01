//! TEMPORARY-DIAL, for feedback only: "Help us make better highlights" (ui/dial.js). The
//! player sees a few of their own clips in two versions, and picks the one that ends
//! better. Here is what that page needs of the app: which clips, where else each could
//! end, by what the report already knows (no video is read), and one small file with
//! the picks. How to take it out is on top of ui/dial.js.
//!
//! A pick changes nothing about the clip, it only goes with the feedback. The rounds
//! before asked where clips should start. That did change them (`dial_pick`, `Mark::from_ms`):
//! it's in the game's report and stays when this goes.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::UNIX_EPOCH;

use finals_core::lobby::OWN_SLOT;
use finals_core::moments::{self, Moment};
use finals_core::objectives::{ObjectiveKind, Who};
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

/// The part both versions show, before the earlier one ends.
const SHOWN_MS: i64 = 8_000;
/// Versions differ by at least this much, and by no more than that.
const APART_MS: i64 = 2_500;
const MOST_MS: i64 = 10_000;
/// Shown after what the longer one waits for: it's there to be seen.
const DONE_MS: i64 = 1_500;
/// The longer one where nothing more happens, and how long after the last thing the shorter one ends.
const ON_MS: i64 = 4_000;
const TAIL_MS: i64 = 2_500;

/// One version: both begin at the same time, each has its own end.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct Start {
    id: usize,
    from_ms: i64,
    to_ms: i64,
    /// Its end, in seconds after the first elim.
    same: f64,
    /// What stands over it: when it ends, and nothing about which is better.
    line: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Clip {
    id: String,
    at_ms: i64,
    /// Where the longer one ends.
    to_ms: i64,
    /// The one the app made.
    now: usize,
    /// Of a game since the last round: those are asked about first.
    fresh: bool,
    /// What happens between the two ends: what, and how many seconds after the first elim.
    marks: Vec<(&'static str, f64)>,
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

/// Where else a clip could end and still make sense, and what the two lines say (the app's,
/// the other's). None: there's nothing to choose.
fn other_end(m: &Match, x: &Moment) -> Option<(i64, [String; 2])> {
    let seen = seen(m);
    // Starting or stealing a cashout is something they did, too.
    let cash = |kind: ObjectiveKind| m.objectives.iter().filter(move |o| o.kind == kind && o.who == Who::You).map(|o| o.t_ms);
    // Its result ends it, or its payout: nothing to choose there.
    let over = m.ended_ms.unwrap_or(i64::MAX);
    if x.end_ms + DONE_MS > over || m.objectives.iter().any(|o| o.kind == ObjectiveKind::CashoutComplete && (x.at_ms..=x.end_ms).contains(&o.t_ms)) {
        return None;
    }
    let mine = |kinds: &[&str]| seen.iter().filter(|s| kinds.contains(&s.0)).map(|s| s.1).collect::<Vec<_>>();
    let within = |t: &i64| *t >= x.at_ms && *t <= x.end_ms;
    // Another fight, or they're down: a longer one stops before that.
    let next = mine(&["elim", "assist", "down"]).into_iter().filter(|&t| t > x.end_ms).min().unwrap_or(i64::MAX);
    let longer = |t: i64| t + DONE_MS < next && t + DONE_MS < over && (x.end_ms + APART_MS..=x.end_ms + MOST_MS).contains(&(t + DONE_MS));
    let secs = |ms: i64| match (ms as f64 / 1_000.0).round() as i64 { 1 => "1 second".into(), n => format!("{n} seconds") };
    let up = mine(&["revive"]);
    if let Some(&t) = up.iter().find(|&&t| t > x.end_ms).filter(|&&t| longer(t)) {
        return Some((t + DONE_MS, ["Ends before your teammate is up.".into(), format!("{} longer, until your teammate is up.", secs(t + DONE_MS - x.end_ms))]));
    }
    if let Some(t) = cash(ObjectiveKind::CashoutStarted).chain(cash(ObjectiveKind::CashoutStolen)).filter(|&t| t > x.end_ms).min().filter(|&t| longer(t)) {
        return Some((t + DONE_MS, ["Ends before you get the cashout.".into(), format!("{} longer, until you get the cashout.", secs(t + DONE_MS - x.end_ms))]));
    }
    // They go down in it: that is its end.
    if mine(&["down"]).iter().any(within) {
        return None;
    }
    let fought = mine(&["elim", "assist"]).into_iter().filter(within).max().into_iter().chain(cash(ObjectiveKind::CashoutStolen).filter(within)).max()?;
    let shorter = (fought + TAIL_MS + APART_MS..=fought + TAIL_MS + MOST_MS).contains(&x.end_ms);
    // A teammate got back up at the end of it: without that.
    if shorter && up.iter().filter(|t| within(t)).any(|&t| t > fought) {
        return Some((fought + TAIL_MS, [format!("{} longer, until your teammate is up.", secs(x.end_ms - fought - TAIL_MS)), "Ends right after the fight.".into()]));
    }
    if shorter {
        return Some((fought + TAIL_MS, [format!("{} longer.", secs(x.end_ms - fought - TAIL_MS)), "Ends right after the fight.".into()]));
    }
    let to = x.end_ms + ON_MS;
    (to < next && to < over).then(|| (to, ["Ends right after the fight.".into(), format!("{} longer.", secs(ON_MS))]))
}

/// The clips of a game that could be asked about, the best first. The page takes a few
/// of them (`Dial.choose`).
fn clips(store: &Store, id: &str, s: &Session) -> Vec<Clip> {
    let of = |x: &Moment| {
        let m = s.matches.get(x.round)?;
        if !x.watch || x.rest || x.missed || x.vote < 0 {
            return None;
        }
        let (other, [own_line, other_line]) = other_end(m, x)?;
        let (short, long) = (other.min(x.end_ms), other.max(x.end_ms));
        let from_ms = (short - SHOWN_MS).max(x.start_ms);
        // All of it is on film, without a hole.
        let mut film: Vec<(i64, i64)> = s.chunks.iter().filter(|c| store.chunk_path(&c.file).exists()).map(|c| (c.start_ms, c.end_ms)).collect();
        film.sort();
        let there = film.iter().filter(|f| f.1 > from_ms).try_fold(from_ms, |to, f| if to >= long || f.0 > to + 500 { Err(to) } else { Ok(f.1) }).unwrap_or_else(|to| to);
        if there < long {
            return None;
        }
        let secs = |t: i64| (t - x.at_ms) as f64 / 1_000.0;
        let cash = m.objectives.iter().filter(|o| o.who == Who::You && matches!(o.kind, ObjectiveKind::CashoutStarted | ObjectiveKind::CashoutStolen)).map(|o| ("cashout", o.t_ms));
        let marks: Vec<_> = seen(m).into_iter().chain(cash).filter(|s| s.1 > short && s.1 <= long).map(|(what, t)| (what, secs(t))).collect();
        let version = |id, to_ms, line| Start { id, from_ms, to_ms, same: secs(to_ms), line };
        let mut starts = vec![version(1, x.end_ms, own_line), version(2, other, other_line)];
        starts.sort_by_key(|v| v.to_ms);
        Some(Clip { id: id.into(), at_ms: x.at_ms, to_ms: long, now: 1, fresh: true, marks, starts })
    };
    // Those where something happens between the two ends first: they say the most.
    let mut all: Vec<Clip> = store.moments(s).iter().filter_map(of).collect();
    all.sort_by_key(|c| c.marks.is_empty());
    all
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
    anyhow::ensure!(b.len() <= FILE_MAX, "That's too much text for one file.");
    write_atomic(&file(dir), &b)
}

/// What the player typed for the feedback, and their picks under it.
pub fn with(words: String) -> String {
    under(words, &kept(&config_dir()))
}

fn under(words: String, k: &Kept) -> String {
    let picks = if k.lines.trim().is_empty() { String::new() } else { format!("\n\n== What they picked\n{}", k.lines.trim()) };
    format!("{}\n\nClip feedback: {}{picks}", words.trim(), so_far(k))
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

    /// A round from 0 to 5:00 with these events and kill rows.
    fn round(events: &[(&str, i64, Option<&str>)], rows: &[(bool, &str, &str, i64)]) -> Match {
        let events: Vec<Value> = events.iter().enumerate().map(|(i, (kind, t, who))| json!({ "id": i, "t_ms": t, "kind": kind, "detail": who, "source": "merged", "confidence": 0.9, "status": "confirmed" })).collect();
        let rows: Vec<Value> = rows.iter().map(|(up, who, team, t)| json!({ "t_ms": t, "killer_raw": "", "victim_raw": "", "revive": up, "victim": who, "victim_team": team })).collect();
        let mut m: Match = serde_json::from_value(json!({ "index": 1, "label": "Round 1", "started_ms": 0, "ended_ms": 300_000, "scoreboards": [], "stats": finals_core::session::Stats::default(), "events": events, "kills": rows })).unwrap();
        m.lobby.players = vec![finals_core::lobby::LobbyPlayer { name: "Me".into(), team: Some(OWN_SLOT.into()), is_player: true, ..Default::default() }];
        m
    }

    fn clip() -> Moment {
        // Any moment will do; only its times count here.
        let mut s: Session = serde_json::from_value(json!({ "schema": 1, "id": "g", "player_name": "Me", "tournament": false, "chunks": [], "totals": finals_core::session::Stats::default(), "started_ms": 0, "ended_ms": 300_000, "matches": [], "marks": [{ "at_ms": AT, "start_ms": AT - 6_000, "end_ms": AT + 12_000, "round": 0, "title": "x", "detail": "", "saved": true }] })).unwrap();
        s.matches = vec![round(&[], &[])];
        moments::find(&s, &[]).remove(0)
    }

    #[test]
    fn the_other_end_waits_for_what_is_going_on_or_leaves_out_what_came_after() {
        let x = |end_ms| Moment { end_ms, ..clip() };
        let end = |events: &[(&str, i64, Option<&str>)], to: i64| other_end(&round(events, &[]), &x(to)).map(|(t, l)| (t - AT, l[0].clone(), l[1].clone()));
        let say = |t: i64, a: &str, b: &str| Some((t, a.to_string(), b.to_string()));
        let elim = ("elim", AT, Some("a"));
        // Getting a teammate up: shown whole, or not.
        assert_eq!(end(&[elim, ("revive", AT + 9_000, Some("Ann"))], AT + 5_000), say(10_500, "Ends before your teammate is up.", "6 seconds longer, until your teammate is up."));
        assert_eq!(end(&[elim, ("revive", AT + 6_000, Some("Ann"))], AT + 7_500), say(2_500, "5 seconds longer, until your teammate is up.", "Ends right after the fight."));
        // Nothing more: a little longer, or without the standing around.
        assert_eq!(end(&[elim], AT + 2_500), say(6_500, "Ends right after the fight.", "4 seconds longer."));
        assert_eq!(end(&[elim], AT + 7_000), say(2_500, "5 seconds longer.", "Ends right after the fight."));
        // Not into the next fight, nor past the end of the round or going down.
        assert_eq!(end(&[elim, ("elim", AT + 5_000, Some("b"))], AT + 2_500), None);
        assert_eq!(end(&[elim, ("death", AT + 2_000, None)], AT + 3_500), None);
        assert_eq!(other_end(&round(&[elim], &[]), &x(299_000)), None);
        let mut m = round(&[elim], &[]);
        let cash = |t: i64, kind: &str| serde_json::from_value(json!({ "t_ms": t, "kind": kind, "who": "you", "sure": true })).unwrap();
        m.objectives = vec![cash(AT + 7_000, "cashout_started")];
        assert_eq!(other_end(&m, &x(AT + 2_500)).unwrap(), (AT + 8_500, ["Ends before you get the cashout.".into(), "6 seconds longer, until you get the cashout.".into()]));
        m.objectives = vec![cash(AT + 2_000, "cashout_complete")];
        assert_eq!(other_end(&m, &x(AT + 6_800)), None, "it pays: that's the end of it");
    }

    fn told(state: Value, played: usize) -> String {
        so_far(&Kept { state, played: vec![1; played], ..Default::default() })
    }

    #[test]
    fn what_goes_with_the_feedback_stands_under_the_words() {
        assert_eq!(under(" It works! ".into(), &Kept::default()), "It works!\n\nClip feedback: never asked (0 games with highlights so far)");
        let k = Kept { state: json!({ "over": true, "clips": [{ "id": "g", "at_ms": 1 }], "picks": { "g:1": { "pick": 2 } } }), lines: "1. the later start\n".into(), ..Default::default() };
        assert_eq!(under(" It works! ".into(), &k), "It works!\n\nClip feedback: round 1, 1 of 1 done, 0 games since\n\n== What they picked\n1. the later start");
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
            println!("{} {} highlights, {} to ask about", s.id, store.moments(&s).len(), of.len());
            all.push((s.started_ms, of));
        }
        all.sort_by_key(|x| std::cmp::Reverse(x.0));
        std::fs::write(std::env::var("DIAL_OUT").unwrap(), serde_json::to_vec_pretty(&all.into_iter().flat_map(|x| x.1).collect::<Vec<_>>()).unwrap()).unwrap();
    }
}
