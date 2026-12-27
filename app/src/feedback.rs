//! What a player hands over when they say how the app does: one small text file,
//! put on the clipboard for them to paste where they like. The app sends nothing.
//!
//! In it: their own words, the PC and the settings, what the app made of their
//! last games (numbers, what they put right and what the reader saw there,
//! highlights and thumbs), and the end of the log. Another player's name only
//! where they corrected one, in that game: how it was misread is what helps.
//! Never a video or sound, and pictures only if they tick it (`pictures`).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::overhead::Benchmark;
use crate::session::{Event, EventKind, EventStatus, Match, Session};
use crate::settings::Settings;
use crate::store::{SessionSummary, write_atomic};
use crate::types::Source;

/// The games in it, newest first, and how much of the log.
const GAMES: usize = 10;
const LOG_BYTES: usize = 250_000;
/// Discord takes ten files at once, and one is the text.
const PICTURES: usize = 8;

/// What the reader saw this close to a correction may be what it was about.
const NEAR_MS: i64 = 6_000;

/// One thing the player put right: before and after, and what the reader saw
/// around it. None: it wasn't about what was read.
fn correction(s: &Session, m: &Match, e: &Event) -> Option<Value> {
    let by_hand = e.source == Source::Manual;
    let off = e.status == EventStatus::Removed;
    if e.kind == EventKind::Bookmark || !(e.user_locked || by_hand || e.user_who.is_some()) || (by_hand && off) {
        return None;
    }
    let how = if off { "taken off" } else if by_hand { "added" } else if e.user_who.is_some() { "named" } else { "said right" };
    let app = match s.auto_names.iter().find(|a| a.event_id == e.id) {
        Some(a) => a.detail.clone(),
        None => e.detail.clone(),
    };
    let secs = |t: i64| (t - e.t_ms) as f64 / 1000.0;
    let near = |t: i64, ms: i64| (t - e.t_ms).abs() <= ms;
    let over = |a: i64, b: i64| a <= e.t_ms && e.t_ms <= b;
    let feed: Vec<_> = m.kills.iter().filter(|k| near(k.t_ms, NEAR_MS) && !k.team_wipe).collect();
    let you = |k: &crate::lobby::KillRec| if !k.player_involved { "no" } else if k.killer.as_deref().is_some_and(|n| n == m.lobby.me()) { "did it" } else { "had it done" };
    // The other name of that line, in each picture it was read in.
    let side = usize::from(e.kind != EventKind::Death);
    let read: BTreeSet<&String> = feed.iter().filter(|k| k.player_involved && near(k.t_ms, 3_000)).flat_map(|k| k.reads.iter().map(|r| &r[side])).filter(|r| !r.is_empty()).collect();
    let mut hidden = Vec::new();
    if s.death_banners.iter().any(|b| over(b.start_ms, b.end_ms)) {
        hidden.push("you were down");
    }
    if m.scoreboards.iter().filter(|b| !b.final_screen).map(|b| b.t_ms).chain(m.roster_reads.iter().map(|r| r.t_ms)).any(|t| near(t, 2_000)) {
        hidden.push("the TAB board was open");
    }
    if s.unread.iter().any(|&(a, b)| over(a, b)) {
        hidden.push("not recorded or not readable");
    }
    Some(json!({
        "round": m.index, "s": (e.t_ms - m.started_ms) / 1000, "what": e.kind, "how": how,
        "app_said": app.filter(|_| !by_hand), "player_says": e.user_who, "name_as_read": if by_hand { BTreeSet::new() } else { read }, "seen_in": e.source,
        "feed_lines_near": feed.iter().map(|k| json!({ "off_s": secs(k.t_ms), "you": you(k), "revive": k.revive, "pictures": k.seen })).collect::<Vec<_>>(),
        "pop_ups_near": m.popup_heads.iter().filter(|p| near(p.t_ms, NEAR_MS)).map(|p| json!({ "off_s": secs(p.t_ms), "kind": p.kind })).collect::<Vec<_>>(),
        "in_the_way": hidden,
    }))
}

/// The names in the corrections stay: how one was taken for the other.
fn corrected_names(s: &Session) -> BTreeSet<String> {
    let events = s.matches.iter().flat_map(|m| m.events.iter().filter_map(|e| correction(s, m, e)));
    events.flat_map(|c| [c["app_said"].clone(), c["player_says"].clone()].into_iter().chain(c["name_as_read"].as_array().cloned().unwrap_or_default()))
        .filter_map(|v| v.as_str().map(|n| n.trim().to_string())).collect()
}

/// One game: the numbers shown, what the player changed, and its highlights.
fn highlight(m: &crate::moments::Moment, s: Option<&Session>) -> Value {
    let not_gold = s.is_some_and(|s| s.marks.iter().any(|k| k.no_star && k.is_of(m)));
    json!({ "round": m.round, "title": m.title, "why": m.detail, "sorts": m.sorts, "score": m.score, "great": m.great, "star": m.star, "not_gold": not_gold, "best": m.best, "saved": m.saved, "thumb": m.vote, "s": (m.end_ms - m.start_ms) / 1000 })
}

fn game(g: &SessionSummary, s: Option<&Session>) -> Value {
    let t = &g.totals;
    let changed: Vec<Value> = s.into_iter().flat_map(|s| s.matches.iter().flat_map(move |m| m.events.iter().filter_map(move |e| correction(s, m, e)))).collect();
    let board: Vec<Value> = s.into_iter().flat_map(|s| &s.matches).map(|m| {
        let at = |t: i64| (t - m.started_ms) / 1000;
        let gaps: Vec<Value> = m.stats.board_check.iter().map(|g| json!({ "what": g.stat, "board_has_more": g.diff, "from_s": at(g.from_ms), "to_s": at(g.to_ms), "before_recording": g.before_recording })).collect();
        json!({ "round": m.index, "looks": m.stats.scoreboard_reads, "gaps": gaps, "from_board_only": m.board_fills.len() })
    }).collect();
    let typed_rank = s.and_then(|s| s.ranked.as_ref()).filter(|r| r.rs_before_manual.is_some() || r.rs_after_manual.is_some())
        .map(|r| json!({ "app_before": r.rs_before, "player_before": r.rs_before_manual, "app_after": r.rs_after_read, "player_after": r.rs_after_manual }));
    let highlights: Vec<Value> = g.moments.iter().map(|m| highlight(m, s)).collect();
    json!({
        "game": g.id, "mode": g.mode, "map": g.map, "tournament": g.tournament, "result": g.result, "minutes": g.ended_ms.map(|e| (e - g.started_ms) / 60_000),
        "elims": t.elims, "deaths": t.deaths, "assists": t.assists, "revives": t.revives, "team_cash": t.team_cash,
        "still_reading": g.reading, "not_sure_of": g.shown.unsure, "numbers_unknown": g.shown.unread,
        "problem": s.and_then(|s| s.read_problem.clone()), "hud_problem": s.and_then(|s| s.hud_problem.clone()), "parts_not_read": s.map(|s| s.unread_parts.len()),
        "gb": (g.footage_bytes as f64 / 1e7).round() / 100.0, "was_gb": g.was_bytes.map(|b| (b as f64 / 1e7).round() / 100.0),
        "replay_watched": s.is_some_and(|s| s.watched), "board": board, "changed_by_player": changed, "rank_typed_in": typed_rank, "highlights": highlights,
    })
}

/// The settings, without folders and the microphone's name.
fn plain_settings(s: &Settings) -> Value {
    let mut v = serde_json::to_value(s).unwrap_or_default();
    if let Some(o) = v.as_object_mut() {
        for k in ["recordings_dir", "older_dirs", "limit_asks", "mic_device"] {
            o.remove(k);
        }
        o.insert("mic".into(), match s.mic_device.as_str() { "off" => "off", "" | "default" => "Windows' own", _ => "picked" }.into());
    }
    v
}

/// The end of a log, from a whole line on.
fn log_end(text: &str, most: usize) -> &str {
    let Some(mut at) = text.len().checked_sub(most) else { return text };
    while !text.is_char_boundary(at) {
        at += 1;
    }
    &text[text[at..].find('\n').map_or(at, |n| at + n + 1)..]
}

/// Takes the name of the Windows account out of every path.
fn no_account(text: &str) -> String {
    let (mut out, mut rest) = (String::with_capacity(text.len()), text);
    while let Some(i) = rest.to_ascii_lowercase().find("\\users\\") {
        let from = i + "\\users\\".len();
        let from = from + rest[from..].starts_with('\\') as usize; // in quotes a \ is two
        out.push_str(&rest[..from]);
        out.push_str("me");
        rest = &rest[from..];
        rest = &rest[rest.find(['\\', '/', '"', '\'', '\n']).unwrap_or(rest.len())..];
    }
    out + rest
}

/// Takes the videos folders out, but for their drive: they can have anybody's
/// name in them, and the log says where every file goes.
fn no_folders(text: String, s: &Settings) -> String {
    let mut dirs: Vec<String> = std::iter::once(&s.recordings_dir).chain(&s.older_dirs).chain(&s.limit_asks).map(|d| d.to_string_lossy().trim_end_matches('\\').to_string()).collect();
    // One in another goes first. A whole drive says nothing.
    dirs.retain(|d| d.len() > 3);
    dirs.sort_by_key(|d| std::cmp::Reverse(d.len()));
    let mut text = text;
    for d in dirs {
        let to = format!(r"{}\(videos)", d.chars().take(2).collect::<String>());
        // In quotes a \ is two.
        for (d, to) in [(d.replace('\\', r"\\"), to.replace('\\', r"\\")), (d, to)] {
            let (d, low) = (d.to_ascii_lowercase(), text.to_ascii_lowercase());
            let mut out = String::with_capacity(text.len());
            let mut at = 0;
            for (i, _) in low.match_indices(&d) {
                out += &text[at..i];
                out += &to;
                at = i + d.len();
            }
            text = out + &text[at..];
        }
    }
    text
}

/// Whether `c` can be a part of a name.
fn letter(c: Option<char>) -> bool {
    c.is_some_and(|c| c.is_alphanumeric() || c == '_')
}

/// Takes other players' names out, where they stand by themselves.
fn no_names(text: String, names: &BTreeSet<String>) -> String {
    let mut text = text;
    for n in names {
        let mut at = 0;
        while let Some(i) = text[at..].find(n.as_str()).map(|i| i + at) {
            let end = i + n.len();
            if letter(text[..i].chars().next_back()) || letter(text[end..].chars().next()) {
                at = end;
            } else {
                text.replace_range(i..end, "(player)");
                at = i + "(player)".len();
            }
        }
    }
    text
}

/// Every name in a report, as it was read too.
fn names_in(s: &Session) -> impl Iterator<Item = String> + '_ {
    s.matches.iter().flat_map(|m| &m.lobby.players).flat_map(|p| std::iter::once(&p.name).chain(&p.aliases)).map(|n| n.trim().to_string())
}

/// Takes names out of the log that no report may know: one just read. The app
/// writes none (any more, the lines of 0.5.0 are left out), but what a crash or
/// a damaged report says can quote one.
fn no_reads(log: &str) -> String {
    const NAMED: [&str; 3] = ["second look at the assist at", "(by Some(", "your row on the board reads"];
    const QUOTED: [&str; 3] = [" of `", "slicing `", "string \""];
    let mut out = String::with_capacity(log.len());
    for l in log.lines().filter(|l| !NAMED.iter().any(|n| l.contains(n))) {
        match QUOTED.iter().filter_map(|q| l.find(q).map(|i| i + q.len())).min() {
            Some(i) => out.extend([&l[..i], "...\n"]),
            None => out.extend([l, "\n"]),
        }
    }
    out
}

/// The PC as it is now: a card that never recorded says nothing in the log.
pub struct Pc {
    pub windows: String,
    pub screen: String,
    /// Every screen, see `capture::screens`.
    pub screens: Vec<String>,
    /// What this PC has of what the app would like, and what it has given up on.
    pub has: String,
    pub gave_up: Vec<String>,
    /// Every graphics card, see `capture::cards`.
    pub cards: Vec<String>,
    /// Where the videos go: bytes free, and the whole drive.
    pub free: Option<(u64, u64)>,
}

impl Pc {
    pub fn now(screen: String, videos: &Path) -> Self {
        let free = crate::store::Store { root: videos.to_path_buf() }.free_bytes().ok().zip(crate::space::drive_bytes(videos).ok());
        let yes = |b: bool| if b { "yes" } else { "no" };
        let alone = crate::audio::Separate::here().answer().map_or("not known", yes);
        let has = format!("AV1 {}, reading English {}, the game's sound by itself {alone}", yes(crate::shrink::can_av1()), yes(crate::ocr::Ocr::new().is_ok()));
        Self { windows: windows_version(), screen, screens: crate::capture::screens(), has, gave_up: crate::capture::gave_up(&crate::settings::config_dir()), cards: crate::capture::cards(), free }
    }

    fn text(&self) -> String {
        let list = |v: &[String], none: &str| if v.is_empty() { none.to_string() } else { v.join("; ") };
        let gb = |b: u64| b / 1_000_000_000;
        let free = self.free.map_or("?".into(), |(f, all)| format!("{} of {} GB free where the videos go", gb(f), gb(all)));
        format!("windows {}\nscreen {}\nscreens {}\ncards {}\nhas {}\ngave up on {}\ndisk {free}", self.windows, self.screen, list(&self.screens, "?"), list(&self.cards, "?"), self.has, list(&self.gave_up, "nothing"))
    }
}

/// As "10.0.26100.2605 24H2".
fn windows_version() -> String {
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, REG_ROUTINE_FLAGS, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW};
    use windows::core::{HSTRING, w};
    let get = |name: &str, kind: REG_ROUTINE_FLAGS| -> Option<Vec<u8>> {
        let (mut b, mut n) = (vec![0u8; 128], 128u32);
        let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"), &HSTRING::from(name), kind, None, Some(b.as_mut_ptr() as _), Some(&mut n)) };
        r.is_ok().then(|| { b.truncate(n as usize); b })
    };
    let words = |name: &str| get(name, RRF_RT_REG_SZ).map(|b| String::from_utf16_lossy(&b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()).trim_end_matches('\0').to_string()).unwrap_or("?".into());
    let small = get("UBR", RRF_RT_REG_DWORD).and_then(|b| b.try_into().ok()).map_or(0, u32::from_le_bytes);
    format!("10.0.{}.{small} {}", words("CurrentBuild"), words("DisplayVersion"))
}

/// What the file says. `games`: newest first. `names`: of everybody in any report.
#[allow(clippy::too_many_arguments)]
fn text(words: &str, version: &str, pc: &Pc, settings: &Settings, speed: Option<&Benchmark>, games: &[(SessionSummary, Option<Session>)], names: BTreeSet<String>, log: &str) -> String {
    let own = settings.player_name.split('#').next().unwrap_or_default().trim().to_lowercase();
    let corrected: BTreeSet<String> = games.iter().filter_map(|(_, s)| s.as_ref()).flat_map(corrected_names).collect();
    let names: BTreeSet<String> = names.into_iter().filter(|n| n.chars().count() >= 3 && n.to_lowercase() != own).collect();
    let but_corrected = names.difference(&corrected).cloned().collect();
    let card = log.lines().rev().find_map(|l| l.split_once("] ").filter(|(_, l)| l.contains(" driver ") && l.contains("video support")).map(|(_, l)| l)).unwrap_or("nothing recorded yet");
    let speed = match speed {
        None => "never run".into(),
        Some(b) => {
            let day = chrono::DateTime::from_timestamp_millis(b.at_ms).map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string()).unwrap_or_default();
            match (b.with, b.without) {
                (Some(w), Some(o)) => format!("{w:.0} FPS recording, {o:.0} FPS only watching, can be off by {:.0}, {day}", b.sway),
                _ => format!("couldn't read the game's speed, {day}"),
            }
        }
    };
    let list: Vec<String> = games.iter().map(|(g, s)| game(g, s.as_ref()).to_string()).collect();
    let clean = |t: String| no_account(&no_folders(t, settings));
    let pc = clean(format!("== PC\nversion {version}\n{}\nrecorded with {card}\nbenchmark {speed}\n\n== Settings\n{}", pc.text(), plain_settings(settings)));
    let log = no_names(clean(no_reads(log_end(log, LOG_BYTES))), &names);
    let (n, list) = (list.len(), no_names(clean(list.join("\n")), &but_corrected));
    format!("Showcase feedback\n\n== In their words\n{}\n\n{pc}\n\n== Last {n} games, newest first\n{list}\n\n== Log\n{log}\n", words.trim())
}

/// The newest games.
fn newest(mut games: Vec<SessionSummary>) -> Vec<SessionSummary> {
    games.sort_by_key(|g| std::cmp::Reverse(g.started_ms));
    games.truncate(GAMES);
    games
}

/// What the video shows where the player put something right, the newest first,
/// as pictures beside the file (over the last ones). `report`: a game's, by its
/// id in the list, and where its videos are.
pub fn pictures(dir: &Path, games: Vec<SessionSummary>, report: impl Fn(&str) -> Option<(crate::store::Store, Session)>) -> Vec<PathBuf> {
    for i in 1..=PICTURES {
        let _ = std::fs::remove_file(dir.join(format!("showcase-picture-{i}.jpg")));
    }
    let mut out = Vec::new();
    for (store, s) in newest(games).iter().filter_map(|g| report(&g.id)) {
        for t in corrected_at(&s) {
            let Some(c) = s.chunks.iter().find(|c| (c.start_ms..c.end_ms).contains(&t)) else { continue };
            let path = dir.join(format!("showcase-picture-{}.jpg", out.len() + 1));
            let mut made = false;
            let res = crate::align::each_still_at(&s, &store.chunk_path(&c.file), &[t - c.start_ms], |_, p| {
                made = crate::diagnostics::jpeg(&p.bgra, p.w as u32, p.h as u32).is_some_and(|b| std::fs::write(&path, b).is_ok());
            });
            if let Err(e) = res {
                log::warn!("no picture for the feedback from {}: {e:#}", c.file);
            }
            if made {
                out.push(path);
            }
            if out.len() == PICTURES {
                return out;
            }
        }
    }
    out
}

/// When the video shows what was put right: a moment later, the feed's line is
/// there by then.
fn corrected_at(s: &Session) -> Vec<i64> {
    s.matches.iter().flat_map(|m| m.events.iter().filter(|e| correction(s, m, e).is_some()).map(|e| e.t_ms + 700)).collect()
}

/// Writes it to `<dir>\showcase-feedback.txt`, over the last one. `report`: a
/// game's, by its id in the list. `log`: the one before it, put aside when it got
/// too big, is `.old.log` beside it.
pub fn write(dir: &Path, words: &str, version: &str, pc: &Pc, settings: &Settings, speed: Option<&Benchmark>, games: Vec<SessionSummary>, report: impl Fn(&str) -> Option<Session>, log: &Path) -> anyhow::Result<PathBuf> {
    // The log goes further back than the games in it.
    let names = games.iter().filter_map(|g| report(&g.id)).flat_map(|s| names_in(&s).collect::<Vec<_>>()).collect();
    let games: Vec<_> = newest(games).into_iter().map(|g| { let s = report(&g.id); (g, s) }).collect();
    let read = |p: &Path| std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let mut said = read(log);
    if said.len() < LOG_BYTES {
        said.insert_str(0, &read(&log.with_extension("old.log")));
    }
    let out = dir.join("showcase-feedback.txt");
    write_atomic(&out, text(words, version, pc, settings, speed, &games, names, &said).as_bytes())?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_account_is_in_no_path() {
        assert_eq!(no_account(r"at C:\Users\A B\Videos\x.mp4 and C:\users\A B"), r"at C:\Users\me\Videos\x.mp4 and C:\users\me");
        assert_eq!(no_account(r#"{"a":"C:\\Users\\A B\\AppData"}"#), r#"{"a":"C:\\Users\\me\\AppData"}"#);
        assert_eq!(no_account("nothing here"), "nothing here");
    }

    #[test]
    fn other_players_are_not_named() {
        let names = ["Piyi", "Ann B"].map(String::from).into();
        assert_eq!(no_names("Piyi beat Ann B, KiwiTime, xKiwi, \"Piyi\"".into(), &names), "(player) beat (player), KiwiTime, xKiwi, \"(player)\"");
    }

    /// Asked for on 2026-12-24: what a player puts right is what the reader missed.
    #[test]
    fn a_correction_says_what_was_before_and_what_the_reader_saw() {
        let mut s = crate::edit::saved::game();
        let kill = |t_ms: i64, reads: &str| crate::lobby::KillRec { t_ms, killer: Some("HotGerere".into()), player_involved: true, reads: vec![["HotGerere".into(), reads.into()]], seen: 3, ..Default::default() };
        let m = &s.matches[0];
        let (at, elim, death) = (m.started_ms, m.events[0].id, m.events[1].id);
        s.matches[0].kills = vec![kill(at + 60_500, "Marl0w"), kill(at + 590_000, "far away")];
        assert!(s.matches[0].events.iter().all(|e| correction(&s, &s.matches[0], e).is_none()), "nothing was changed yet");
        crate::edit::set_event_who(&mut s, elim, Some("Midnight".into())).unwrap();
        crate::edit::update_event(&mut s, death, "remove").unwrap();
        crate::edit::add_event(&mut s, at + 351_000, "elim").unwrap();
        crate::edit::add_event(&mut s, at + 352_000, "bookmark").unwrap();
        let l: Vec<Value> = s.matches[0].events.iter().filter_map(|e| correction(&s, &s.matches[0], e)).collect();
        let of = |how: &str| l.iter().find(|c| c["how"] == how).unwrap_or_else(|| panic!("{how}: {l:?}"));
        let c = of("named");
        assert_eq!((c["s"].as_i64(), c["app_said"].as_str(), c["player_says"].as_str()), (Some(60), Some("Marlow"), Some("Midnight")));
        assert_eq!((c["name_as_read"].clone(), c["feed_lines_near"][0]["you"].clone(), c["feed_lines_near"][0]["off_s"].clone()), (json!(["Marl0w"]), json!("did it"), json!(0.5)));
        assert_eq!((of("taken off")["what"].clone(), of("added")["what"].clone(), l.len()), (json!("death"), json!("elim"), 3));
        // The board was open at 5:50, and nothing in the feed.
        assert_eq!((of("added")["in_the_way"].clone(), of("added")["feed_lines_near"].clone()), (json!(["the TAB board was open"]), json!([])));
        // Those two names stay readable, and only those.
        assert_eq!(corrected_names(&s), ["Marl0w", "Marlow", "Midnight"].map(String::from).into());
        assert_eq!(corrected_at(&s).len(), 3);
        // Added and taken off again: nothing happened.
        let id = s.matches[0].events.iter().find(|e| e.source == Source::Manual && e.kind == EventKind::Elim).unwrap().id;
        crate::edit::update_event(&mut s, id, "remove").unwrap();
        assert_eq!(s.matches[0].events.iter().filter_map(|e| correction(&s, &s.matches[0], e)).count(), 2);
    }

    #[test]
    fn it_says_which_one_the_player_doesnt_find_gold() {
        let mut s = crate::moments::tests::bernal();
        let film = [(i64::MIN, i64::MAX)];
        let all = crate::moments::find(&s, &film);
        crate::moments::mark(&mut s, &all, all[0].at_ms, true, 0).unwrap();
        let said = |s: &Session| {
            let h = highlight(&crate::moments::find(s, &film)[0], Some(s));
            (h["star"].clone(), h["not_gold"].clone())
        };
        assert_eq!(said(&s), (json!(true), json!(false)));
        s.marks[0].no_star = true;
        assert_eq!(said(&s), (json!(false), json!(true)));
    }

    #[test]
    fn the_log_starts_at_a_line() {
        assert_eq!(log_end("one\ntwo\nthree\n", 9), "three\n");
        assert_eq!(log_end("one\n", 100), "one\n");
        assert_eq!(log_end("ééé\nab\n", 5), "ab\n");
    }

    /// What the file would say of this PC, to look at.
    #[test]
    #[ignore]
    fn this_pc() {
        let t = std::time::Instant::now();
        let alone = crate::audio::Separate::here();
        alone.ask(true);
        println!("asked in {:?}", t.elapsed());
        while alone.answer().is_none() && t.elapsed().as_secs() < 15 {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        println!("the game's sound by itself: {:?} after {:?}", alone.answer(), t.elapsed());
        println!("{}\nin {:?}", Pc::now("2560x1440".into(), &std::env::temp_dir()).text(), t.elapsed());
    }

    /// This PC's own, whatever it is.
    #[test]
    fn it_knows_this_windows() {
        let v = windows_version();
        assert!(v.starts_with("10.0.") && !v.contains('?') && v.len() > 12, "{v}");
    }

    /// The log names the file at every recording that begins: the settings left the
    /// folder out, and the log said it all the same.
    #[test]
    fn the_videos_folder_isnt_in_the_log_either() {
        let s = Settings { recordings_dir: r"D:\Jane Doe\Showcase".into(), older_dirs: vec![r"C:\Users\A B\OneDrive - Jane's Shop\Showcase\".into(), r"D:\Jane Doe".into(), "E:\\".into()], ..Default::default() };
        let pc = Pc { windows: "?".into(), screen: "?".into(), screens: vec![], has: "?".into(), gave_up: vec![], cards: vec![], free: None };
        let log = r#"standard encoder for D:\Jane Doe\Showcase\chunks\1.mp4 started in 90 ms
post-match: "D:\\Jane Doe\\Showcase\\chunks\\1.mp4"; d:\jane doe\showcase isn't there
clip: C:\Users\A B\OneDrive - Jane's Shop\Showcase\clips\a.mp4, E:\other
"#;
        let t = text("", "", &pc, &s, None, &[], BTreeSet::new(), log);
        assert!(!t.to_lowercase().contains("jane"), "{t}");
        assert!(t.contains(r"standard encoder for D:\(videos)\chunks\1.mp4 started in 90 ms") && t.contains(r"E:\other"), "{t}");
    }

    /// Whoever's name it is, and however old the game: the log of 2026-12-27 still
    /// had one in it, of a game no longer among the last ten.
    #[test]
    fn nobody_is_named_in_the_log() {
        let dir = std::env::temp_dir().join(format!("finals_feedback_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = crate::edit::saved::game();
        let elim = s.matches[0].events[0].id;
        crate::edit::set_event_who(&mut s, elim, Some("Midnight".into())).unwrap();
        s.matches[0].lobby.players = ["Listed9", "Midnight"].map(|n| crate::lobby::LobbyPlayer { name: n.into(), ..Default::default() }).into();
        let store = crate::store::Store { root: dir.clone() };
        let games = |n: i64| (0..n).map(|i| SessionSummary { id: format!("g{i}"), started_ms: i, ..store.summary(s.clone()) }).collect::<Vec<_>>();
        let log = dir.join("app.log");
        std::fs::write(&log, r#"1 [INFO] a line of any kind with Listed9 and Midnight in it
2 [INFO] second look at the assist at 5: read ["Unlisted0"], chose Some("Unlisted1")
3 [INFO] post-match g: death from the death banner in Round 1 at 9:23 (by Some("Unlisted2")): no kill-feed row on a close look
4 [INFO] your row on the board reads Unlisted3, not the name set in Settings: that is you in this game
5 [ERROR] panic: panicked at src\text.rs:9:41:
start byte index 1 is not a char boundary; it is inside 'é' (bytes 0..2) of `éUnlisted4`
6 [WARN] report x: invalid type: string "Unlisted5", expected i64 at line 1 column 9
7 [INFO] the last line
"#).unwrap();
        let pc = Pc { windows: "?".into(), screen: "?".into(), screens: vec![], has: "?".into(), gave_up: vec![], cards: vec![], free: None };
        // Only the oldest game, the eleventh, has them.
        let report = |id: &str| if id == "g0" { Some(s.clone()) } else { None };
        let said = |games: Vec<SessionSummary>| std::fs::read_to_string(write(&dir, "", "", &pc, &Settings::default(), None, games, report, &log).unwrap()).unwrap();
        let t = said(games(GAMES as i64 + 1));
        for n in ["Listed9", "Midnight", "Unlisted"] {
            assert!(!t.contains(n), "{n}: {t}");
        }
        assert!(t.contains("1 [INFO] a line of any kind with (player) and (player) in it\n") && t.contains("not a char boundary") && t.contains("report x: invalid type") && t.ends_with("7 [INFO] the last line\n\n"), "{t}");
        // One the player put right is named there, and nowhere else.
        let t = said(games(1));
        assert_eq!(t.matches("Midnight").count(), 1, "{t}");
        assert!(t.contains(r#""player_says":"Midnight""#), "{t}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The log had just been put aside for a new one (`logging`).
    #[test]
    fn a_new_log_brings_the_end_of_the_old_one() {
        let dir = std::env::temp_dir().join(format!("finals_feedback_old_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (log, old) = (dir.join("app.log"), dir.join("app.old.log"));
        let line = |i: usize| format!("{i:06} {}\n", "x".repeat(92));
        let lines = |r: std::ops::Range<usize>| r.map(line).collect::<String>();
        let pc = Pc { windows: "?".into(), screen: "?".into(), screens: vec![], has: "?".into(), gave_up: vec![], cards: vec![], free: None };
        let said = || std::fs::read_to_string(write(&dir, "", "", &pc, &Settings::default(), None, vec![], |_| None, &log).unwrap()).unwrap().split_once("== Log\n").unwrap().1.trim_end().to_string();
        std::fs::write(&old, lines(0..5_000)).unwrap();
        std::fs::write(&log, lines(5_000..5_010)).unwrap();
        let t = said();
        assert!(t.ends_with(lines(4_900..5_010).trim_end()) && (LOG_BYTES - 200..=LOG_BYTES).contains(&t.len()), "{}", t.len());
        // Long enough by itself: nothing of the old one.
        std::fs::write(&log, lines(5_000..9_000)).unwrap();
        assert!(said().starts_with("0065"), "{}", &said()[..20]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn it_says_what_was_typed_and_no_folder_or_mic() {
        let s = Settings { player_name: "Me#1".into(), recordings_dir: r"D:\Secret".into(), mic_device: "{0.0.1}.Yeti".into(), ..Default::default() };
        let pc = Pc { windows: "10.0.19045.1 22H2".into(), screen: "2560x1440".into(), screens: vec!["2560x1440 on card X, HDR".into()], has: "AV1 no".into(), gave_up: vec!["clip: closed".into()], cards: vec!["card X driver 1".into(), "card Y driver 2".into()], free: Some((66_400_000_000, 250_000_000_000)) };
        let t = text("  It works!\n", "0.3.0", &pc, &s, None, &[], BTreeSet::new(), "2026 [INFO] card X driver 1, video support\n2026 [WARN] C:\\Users\\A B\\a\n");
        assert!(t.starts_with("Showcase feedback\n\n== In their words\nIt works!\n\n== PC\nversion 0.3.0\nwindows 10.0.19045.1 22H2\nscreen 2560x1440\nscreens 2560x1440 on card X, HDR\ncards card X driver 1; card Y driver 2\nhas AV1 no\ngave up on clip: closed\ndisk 66 of 250 GB free where the videos go\nrecorded with card X driver 1, video support\nbenchmark never run\n"), "{t}");
        let b = |with| Benchmark { at_ms: 1_798_100_000_000, with, without: Some(150.4), sway: 2.6 };
        let t = |b: &Benchmark| text("", "", &pc, &s, Some(b), &[], BTreeSet::new(), "");
        assert!(t(&b(Some(141.0))).contains("\nbenchmark 141 FPS recording, 150 FPS only watching, can be off by 3, 2026-12-2"));
        assert!(t(&b(None)).contains("\nbenchmark couldn't read the game's speed, 2026-12-2"));
        let pc = Pc { windows: "?".into(), screen: "?".into(), screens: Vec::new(), has: "?".into(), gave_up: Vec::new(), cards: Vec::new(), free: None };
        let t = text("", "", &pc, &s, None, &[], BTreeSet::new(), r"C:\Users\A B\a");
        assert!(t.contains("\ncards ?\nhas ?\ngave up on nothing\ndisk ?\nrecorded with nothing recorded yet\n"), "{t}");
        assert!(t.contains(r#""mic":"picked""#) && t.contains("Last 0 games"), "{t}");
        for private in ["Secret", "Yeti", "A B"] {
            assert!(!t.contains(private), "{private}: {t}");
        }
    }
}
