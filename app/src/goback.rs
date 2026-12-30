//! "Go back to 0.6.2" in Settings: the version before is kept, one only, and
//! can take the place of the one that runs.
//!
//! The installer puts it aside just before it writes the new one
//! (`installer-hooks.nsh`): the program is one file, so that is all there is to
//! keep. It never comes from the network. The new version notes its hash at its
//! first start, and it has to be the same when it is used. Going back happens
//! where an update would go in: nothing is recorded, read or saved, and THE
//! FINALS isn't running (`updates.rs`). The app gives its own file another name
//! and puts the older one in its place; no installer runs.
//!
//! Games, videos and settings stay where they are. An older version drops what
//! it doesn't know when it saves a file, and gives highlights names of its own
//! if it doesn't know theirs: that is noted before (`Left`), and put back once
//! a newer version runs again.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::layout::Drawn;
use crate::moments::Called;
use crate::opening::Payback;
use crate::settings::Settings;
use crate::store::{Store, write_atomic};

/// The oldest version that opens what this one writes. Move it up as soon as a
/// file of the player's gets something an older one can't read: a new kind in an
/// `enum`, a field that means something else. (What it only drops is all right,
/// see `Left`.) Tried with devtest/tools/older-version before each release. Also
/// above every version that isn't safe beside a game, in the release that mends it:
/// this app must never bring such a one back.
pub const OPENS: &str = "0.6.2";
/// The first version that knows it was gone back to: it leaves out the one that
/// was left. An older one only waits a day with it, so its switch goes off.
/// (The public 0.6.3 has no going back.)
pub const KNOWS: &str = "0.7.0";

/// In the app's own folder: the version before, its number as the installer
/// wrote it, and what this app noted about it.
const DIR: &str = "before";
const PROGRAM: &str = "Showcase.exe";
const NUMBER: &str = "version.txt";
const NOTE: &str = "before.json";
/// What was there when the app went back.
const LEFT: &str = "went-back.json";
/// Beside the program: the one that was left (a running file can't be deleted,
/// only renamed), and the older one on its way in.
const OLD: &str = "left.exe";
const PART: &str = "before.part";
/// Two times of one highlight are never further apart than this.
const SAME_MS: i64 = 5_000;

/// "0.6.2" as numbers.
fn number(v: &str) -> Option<[u32; 3]> {
    let mut n = v.trim().split('.').map(|x| x.parse().ok());
    let all = [n.next()??, n.next()??, n.next()??];
    n.next().is_none().then_some(all)
}

/// Whether version `a` is older than `b`. Not when one of them isn't a version.
pub fn older(a: &str, b: &str) -> bool {
    number(a).zip(number(b)).is_some_and(|(a, b)| a < b)
}

fn sha256(p: &Path) -> Result<String> {
    use windows::Security::Cryptography::Core::{HashAlgorithmNames, HashAlgorithmProvider};
    use windows::Security::Cryptography::CryptographicBuffer;
    let bytes = std::fs::read(p).with_context(|| p.display().to_string())?;
    let sum = HashAlgorithmProvider::OpenAlgorithm(&HashAlgorithmNames::Sha256()?)?.HashData(&CryptographicBuffer::CreateFromByteArray(&bytes)?)?;
    Ok(CryptographicBuffer::EncodeToHexString(&sum)?.to_string())
}

fn read<T: serde::de::DeserializeOwned>(p: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(p).ok()?).ok()
}

// ------------------------------------------------------------- the version before

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Note {
    version: String,
    sha256: String,
}

/// The version there is to go back to from `now`. The first time its hash is
/// noted. One that can't be used any more (this one is older, or it couldn't
/// open today's files) goes, as it only takes room.
pub fn before(dir: &Path, now: &str) -> Option<String> {
    let d = dir.join(DIR);
    let version = std::fs::read_to_string(d.join(NUMBER)).ok()?.trim().to_string();
    if !older(&version, now) || older(&version, OPENS) {
        log::info!("version {version} isn't one to go back to");
        forget(dir);
        return None;
    }
    if read::<Note>(&d.join(NOTE)).is_none_or(|n| n.version != version) {
        let noted = sha256(&d.join(PROGRAM)).and_then(|sha256| write_atomic(&d.join(NOTE), &serde_json::to_vec(&Note { version: version.clone(), sha256 })?));
        if let Err(e) = noted {
            log::warn!("version {version} can't be kept: {e:#}");
            return None;
        }
        log::info!("version {version} is kept to go back to");
    }
    d.join(PROGRAM).is_file().then_some(version)
}

/// Its hash is still the one that was noted.
pub fn whole(dir: &Path) -> bool {
    let d = dir.join(DIR);
    read::<Note>(&d.join(NOTE)).is_some_and(|n| sha256(&d.join(PROGRAM)).is_ok_and(|s| s == n.sha256))
}

/// Only what the installer and this app put there.
pub fn forget(dir: &Path) {
    let d = dir.join(DIR);
    for f in [PROGRAM, NOTE, NUMBER] {
        let _ = std::fs::remove_file(d.join(f));
    }
    let _ = std::fs::remove_dir(d);
}

/// Puts the older program in the place of `exe`, which may be running. Either
/// it's there at the end, or everything is as it was.
fn swap(exe: &Path, from: &Path, sum: &str) -> Result<()> {
    let (part, old) = (exe.with_file_name(PART), exe.with_file_name(OLD));
    if old.exists() {
        std::fs::remove_file(&old).context("the last one that was left is still there")?;
    }
    let ready = (|| -> Result<()> {
        std::fs::copy(from, &part).context("copy it beside the app")?;
        // On the drive itself, not only in Windows' memory: the power may go right after.
        std::fs::OpenOptions::new().write(true).open(&part)?.sync_all()?;
        ensure!(sha256(&part)? == sum, "it isn't what was kept");
        std::fs::rename(exe, &old).context("set this version aside")
    })();
    if ready.is_err() {
        let _ = std::fs::remove_file(&part);
        return ready;
    }
    if let Err(e) = std::fs::rename(&part, exe) {
        std::fs::rename(&old, exe).context("this version doesn't get its place back")?;
        let _ = std::fs::remove_file(&part);
        return Err(e).context("put it in place");
    }
    Ok(())
}

/// What is left of a change beside the program goes, once it no longer runs.
pub fn tidy(exe: &Path) {
    for f in [OLD, PART] {
        let _ = std::fs::remove_file(exe.with_file_name(f));
    }
}

/// From `now` to the version before. Everything has to be saved by now; the app
/// then starts itself again from the same place.
pub fn go(dir: &Path, exe: &Path, now: &str) -> Result<()> {
    let to = before(dir, now).context("there is no version before")?;
    let d = dir.join(DIR);
    let note: Note = read(&d.join(NOTE)).context("nothing is known of it")?;
    let left = Left::note(dir, now, &to)?;
    if let Err(e) = swap(exe, &d.join(PROGRAM), &note.sha256) {
        let _ = std::fs::remove_file(dir.join(LEFT));
        return Err(e);
    }
    if left.switched_off && let Err(e) = switch(dir, false) {
        log::warn!("version {to} may update itself: {e:#}");
    }
    forget(dir);
    log::info!("version {now} goes back to {to}");
    Ok(())
}

// ------------------------------------------------------------- the player's files

const SETTINGS: &str = "settings.json";
/// The small files of the player's an older version may write without what it doesn't know.
const FILES: [&str; 2] = [SETTINGS, "clip-feedback.json"];

/// What an older version could drop or change, as it was when the app went back.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Left {
    from: String,
    to: String,
    /// "Update by itself" was switched off for it, and goes on again.
    switched_off: bool,
    files: BTreeMap<String, Value>,
    games: Vec<Game>,
}

/// Of a game's report: its highlights' names, and what only its video told.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Game {
    folder: PathBuf,
    id: String,
    called: Vec<Called>,
    /// The names of those the player has said something about, by their times.
    titles: Vec<(i64, String)>,
    /// Those the app saved, not the player.
    by_app: Vec<i64>,
    drawn: Vec<Drawn>,
    paybacks: Vec<Payback>,
    /// The player deleted its stats.
    no_stats: bool,
}

/// The folders with games. None is made that isn't there.
fn folders(dir: &Path) -> Vec<Store> {
    let s = Settings::load_from(&dir.join(SETTINGS));
    std::iter::once(s.recordings_dir).chain(s.older_dirs).filter(|f| f.join("sessions").is_dir()).filter_map(|f| Store::new(&f).ok()).collect()
}

fn switch(dir: &Path, on: bool) -> Result<()> {
    let p = dir.join(SETTINGS);
    let mut all: serde_json::Map<String, Value> = read(&p).context("the settings can't be read")?;
    all.insert("auto_update".into(), on.into());
    write_atomic(&p, serde_json::to_string_pretty(&all)?.as_bytes())
}

impl Left {
    fn note(dir: &Path, from: &str, to: &str) -> Result<Self> {
        let files: BTreeMap<String, Value> = FILES.iter().filter_map(|f| Some((f.to_string(), read(&dir.join(f))?))).collect();
        let on = files.get(SETTINGS).is_some_and(|s| s["auto_update"] != false);
        let mut games = Vec::new();
        for st in folders(dir) {
            for s in st.list_sessions() {
                let titles: Vec<_> = s.marks.iter().map(|k| (k.at_ms, k.title.clone())).collect();
                if !(s.called.is_empty() && titles.is_empty() && s.drawn.is_empty() && s.paybacks.is_empty()) || s.no_stats {
                    games.push(Game { folder: st.root.clone(), id: s.id, called: s.called, titles, by_app: s.marks.iter().filter(|k| k.by_app).map(|k| k.at_ms).collect(), drawn: s.drawn, paybacks: s.paybacks, no_stats: s.no_stats });
                }
            }
        }
        let left = Left { from: from.into(), to: to.into(), switched_off: on && older(to, KNOWS), files, games };
        write_atomic(&dir.join(LEFT), &serde_json::to_vec(&left)?)?;
        Ok(left)
    }
}

/// The version that was left for `now`, if this is the one the app went back to.
pub fn left(dir: &Path, now: &str) -> Option<String> {
    read::<Left>(&dir.join(LEFT)).filter(|l| l.to == now).map(|l| l.from)
}

/// Before anything else of the player's is read: a newer version than the one the
/// app went back to runs again, and what that one dropped comes back.
pub fn settle(dir: &Path, now: &str) {
    let p = dir.join(LEFT);
    let Some(mut l) = read::<Left>(&p).filter(|l| older(&l.to, now)) else { return };
    for (f, was) in std::mem::take(&mut l.files) {
        if let Err(e) = mend(&dir.join(&f), &was) {
            log::warn!("{f}: {e:#}");
        }
    }
    if std::mem::take(&mut l.switched_off) && let Err(e) = switch(dir, true) {
        log::warn!("updates stay switched off: {e:#}");
    }
    // One whose drive isn't there waits for it.
    l.games.retain(|g| {
        !g.back().unwrap_or_else(|e| {
            log::warn!("the names of {}: {e:#}", g.id);
            true
        })
    });
    log::info!("version {now} runs, after {} went back to {}; {} games wait for their drive", l.from, l.to, l.games.len());
    let kept = if l.games.is_empty() { std::fs::remove_file(&p).map_err(Into::into) } else { serde_json::to_vec(&l).map_err(Into::into).and_then(|b| write_atomic(&p, &b)) };
    if let Err(e) = kept {
        log::warn!("{LEFT}: {e:#}");
    }
}

/// What isn't in the file any more gets back in; what is there stays as it is now.
fn mend(p: &Path, was: &Value) -> Result<()> {
    let Some(mut now) = read::<serde_json::Map<String, Value>>(p) else { return Ok(()) };
    // A setting that is only written when there is one may have been taken back.
    let always = serde_json::to_value(Settings::default())?;
    let had = now.len();
    for (k, v) in was.as_object().into_iter().flatten() {
        if !now.contains_key(k) && (!p.ends_with(SETTINGS) || always.get(k).is_some()) {
            now.insert(k.clone(), v.clone());
        }
    }
    if now.len() == had { Ok(()) } else { write_atomic(p, serde_json::to_string_pretty(&now)?.as_bytes()) }
}

impl Game {
    /// False: its folder isn't there.
    fn back(&self) -> Result<bool> {
        if !self.folder.join("sessions").is_dir() {
            return Ok(false);
        }
        let st = Store::new(&self.folder)?;
        // Deleted since.
        if !st.session_path(&self.id).is_file() {
            return Ok(true);
        }
        let near = |a: i64, b: i64| (a - b).abs() < SAME_MS;
        let s = st.load_session(&self.id)?;
        let others = s.called.iter().filter(|c| !self.called.iter().any(|k| near(k.at_ms, c.at_ms)));
        let called: Vec<Called> = self.called.iter().chain(others).cloned().collect();
        let title = |at: i64, now: &str| self.titles.iter().find(|t| near(t.0, at)).map_or(now, |t| &t.1).to_string();
        let by_app = |k: &crate::moments::Mark| k.by_app || (k.saved && self.by_app.iter().any(|&at| near(at, k.at_ms)));
        // Its video may be gone, and then nobody can look for them again.
        let paybacks: Vec<Payback> = self.paybacks.iter().filter(|p| !s.paybacks.iter().any(|k| (k.down_ms, k.got_ms) == (p.down_ms, p.got_ms))).cloned().collect();
        if called == s.called && s.marks.iter().all(|k| title(k.at_ms, &k.title) == k.title && by_app(k) == k.by_app) && (self.drawn.is_empty() || !s.drawn.is_empty()) && paybacks.is_empty() && self.no_stats <= s.no_stats {
            return Ok(true);
        }
        st.edit(&self.id, |s| {
            s.called = called;
            s.marks.iter_mut().for_each(|k| (k.title, k.by_app) = (title(k.at_ms, &k.title), by_app(k)));
            if s.drawn.is_empty() {
                s.drawn = self.drawn.clone();
            }
            s.paybacks.extend(paybacks);
            s.no_stats |= self.no_stats;
            Ok(())
        })?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::Session;

    const NOW: &str = "0.7.5";
    const T: i64 = 1_798_000_000_000;

    /// 0.4.1 and older sent an ALT key of their own to bring their window to the front.
    /// The app presses no keys any more. 0.6.2 was looked through (Dec 2026): it doesn't.
    #[test]
    fn a_version_that_pressed_keys_never_comes_back() {
        assert!(!older(OPENS, "0.6.2"), "older ones may press a key of their own");
        assert!(!older(KNOWS, OPENS));
    }

    /// Only files of the app's own, in its own two folders.
    #[test]
    fn the_names_lead_nowhere_else() {
        for n in [DIR, PROGRAM, NUMBER, NOTE, LEFT, OLD, PART, FILES[0], FILES[1]] {
            assert!(!n.is_empty() && !n.contains("..") && n.chars().all(|c| c.is_ascii_alphanumeric() || "-.".contains(c)), "{n}");
        }
    }

    /// The installer puts the version before where it is looked for here, and takes
    /// away what a change of version leaves beside the program.
    #[test]
    fn the_installer_uses_the_same_names() {
        let hooks = include_str!("../installer-hooks.nsh");
        let data = format!("$APPDATA\\${{DATA_DIR}}\\{DIR}\\");
        assert!(hooks.contains(&format!("CopyFiles /SILENT \"$INSTDIR\\${{MAINBINARYNAME}}.exe\" \"{data}{PROGRAM}\"")));
        assert!(hooks.contains(&format!("FileOpen $R5 \"{data}{NUMBER}\" w")));
        for f in [OLD, PART] {
            assert_eq!(hooks.matches(&format!("Delete \"$INSTDIR\\{f}\"")).count(), 2, "{f}: after an update and when the app is uninstalled");
        }
        assert!(hooks.contains(&format!("!define DATA_DIR \"{}\"", crate::identity::CONFIG_DIR)));
    }

    /// The app's folder with a version kept in it, a program beside it, and one game.
    struct Pc {
        root: PathBuf,
        dir: PathBuf,
        exe: PathBuf,
        store: Store,
    }

    fn pc(name: &str, kept: &str) -> Pc {
        let root = std::env::temp_dir().join(format!("finals_goback_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (dir, app) = (root.join("data"), root.join("app"));
        for d in [&dir.join(DIR), &app] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(app.join("finals-tracker.exe"), "the new one").unwrap();
        std::fs::write(dir.join(DIR).join(PROGRAM), "the old one").unwrap();
        std::fs::write(dir.join(DIR).join(NUMBER), format!("{kept}\r\n")).unwrap();
        let store = Store::new(&root.join("games")).unwrap();
        let settings = Settings { recordings_dir: store.root.clone(), storage_cap_gb: 77.0, bot_highlights: false, ..Default::default() };
        std::fs::write(dir.join(SETTINGS), serde_json::to_string(&settings).unwrap()).unwrap();
        let mut s = Session::new(T, "Ranger");
        s.id = "g".into();
        s.called = vec![Called { at_ms: T + 60_000, name: "Rack them up".into() }];
        s.marks = vec![serde_json::from_value(serde_json::json!({ "at_ms": T + 60_000, "start_ms": T + 50_000, "end_ms": T + 70_000, "round": 0, "title": "Rack them up", "detail": "", "saved": true, "by_app": true })).unwrap()];
        s.drawn = vec![Drawn { slant: false, from_ms: T, sure_ms: T }, Drawn { slant: true, from_ms: T + 9, sure_ms: T + 10 }];
        s.paybacks = vec![Payback::new((T + 50_000, T + 60_000), true)];
        s.no_stats = true;
        store.save_session(&s).unwrap();
        Pc { exe: app.join("finals-tracker.exe"), dir, store, root }
    }

    impl Pc {
        fn runs(&self) -> String {
            std::fs::read_to_string(&self.exe).unwrap()
        }
        fn settings(&self) -> Value {
            read(&self.dir.join(SETTINGS)).unwrap()
        }
        /// As 0.6.2 left it, tried on 2026-12-29: without what it doesn't know, and the
        /// highlight under another name. A click there, and one more highlight.
        fn older_version_runs(&self) {
            let mut s = self.settings();
            s.as_object_mut().unwrap().remove("bot_highlights");
            s["storage_cap_gb"] = 50.0.into();
            std::fs::write(self.dir.join(SETTINGS), s.to_string()).unwrap();
            self.store.edit("g", |s| {
                s.drawn.clear();
                s.no_stats = false;
                s.paybacks.clear();
                s.called = vec![Called { at_ms: T + 61_000, name: "Its own".into() }, Called { at_ms: T + 500_000, name: "Another".into() }];
                s.marks[0].title = "Its own".into();
                (s.marks[0].vote, s.marks[0].by_app) = (1, false);
                Ok(())
            }).unwrap();
        }
    }

    impl Drop for Pc {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn versions_are_compared_as_numbers() {
        assert!(older("0.6.9", "0.6.10") && older("0.6.10", "0.7.0") && !older("0.6.2", "0.6.2") && !older("0.7.0", "0.6.9"));
        for odd in ["", "0.6", "0.6.2.0", "0.6.x", "new"] {
            assert!(!older(odd, NOW) && !older(NOW, odd), "{odd}");
        }
        assert!(!older(env!("CARGO_PKG_VERSION"), KNOWS), "this one knows it");
        assert!(older("0.6.3", KNOWS), "the public one doesn't");
        assert!(!older(KNOWS, OPENS));
    }

    #[test]
    fn only_an_older_version_that_opens_todays_files_is_offered() {
        for (kept, there) in [("0.7.4", true), (OPENS, true), ("0.6.1", false), (NOW, false), ("0.8.0", false), ("", false)] {
            let p = pc(&format!("offered_{kept}"), kept);
            assert_eq!(before(&p.dir, NOW), there.then(|| kept.to_string()), "{kept}");
            assert_eq!(p.dir.join(DIR).exists(), there, "{kept}: what is no use takes no room");
        }
        // The first version with this, or a new player: nothing was kept.
        let p = pc("offered_none", "0.7.4");
        std::fs::remove_dir_all(p.dir.join(DIR)).unwrap();
        assert_eq!(before(&p.dir, NOW), None);
        assert!(go(&p.dir, &p.exe, NOW).is_err());
        assert_eq!(p.runs(), "the new one");
        // The installer was stopped half-way.
        let p = pc("offered_half", "0.7.4");
        std::fs::remove_file(p.dir.join(DIR).join(PROGRAM)).unwrap();
        assert_eq!(before(&p.dir, NOW), None);
    }

    #[test]
    fn going_back_keeps_everything_of_the_players() {
        let p = pc("goes", "0.7.4");
        let (game, settings) = (std::fs::read(p.store.session_path("g")).unwrap(), std::fs::read(p.dir.join(SETTINGS)).unwrap());
        assert_eq!(before(&p.dir, NOW).as_deref(), Some("0.7.4"));
        go(&p.dir, &p.exe, NOW).unwrap();
        assert_eq!(p.runs(), "the old one");
        assert_eq!(std::fs::read(p.store.session_path("g")).unwrap(), game);
        assert_eq!(std::fs::read(p.dir.join(SETTINGS)).unwrap(), settings, "it knows which one to leave out");
        // One program too many at most, and that goes with the next start.
        assert!(!p.dir.join(DIR).exists());
        tidy(&p.exe);
        assert_eq!(std::fs::read_dir(p.exe.parent().unwrap()).unwrap().count(), 1);
        // The one that runs now knows what was left, and there's none before it.
        assert_eq!(left(&p.dir, "0.7.4").as_deref(), Some(NOW));
        settle(&p.dir, "0.7.4");
        assert_eq!(left(&p.dir, "0.7.4").as_deref(), Some(NOW), "as often as it's started");
        assert_eq!(before(&p.dir, "0.7.4"), None);
        assert_eq!(left(&p.dir, "0.7.6"), None);
    }

    #[test]
    fn what_the_older_version_dropped_comes_back_with_the_next_one() {
        let p = pc("returns", "0.6.2");
        assert_eq!(before(&p.dir, NOW).as_deref(), Some("0.6.2"));
        go(&p.dir, &p.exe, NOW).unwrap();
        assert_eq!(p.settings()["auto_update"], false, "0.6.2 would take the same one again the next day");
        p.older_version_runs();
        settle(&p.dir, "0.7.6");
        let (now, s) = (p.settings(), p.store.load_session("g").unwrap());
        assert_eq!((&now["auto_update"], &now["bot_highlights"], &now["storage_cap_gb"]), (&true.into(), &false.into(), &50.0.into()), "what was changed meanwhile stays");
        assert_eq!(s.called.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Rack them up", "Another"]);
        assert_eq!((s.marks[0].title.as_str(), s.marks[0].vote, s.marks[0].saved, s.marks[0].by_app), ("Rack them up", 1, true, true));
        assert!(s.chunks.is_empty(), "no video to look in again");
        assert_eq!((s.drawn.len(), s.no_stats, s.paybacks), (2, true, vec![Payback::new((T + 50_000, T + 60_000), true)]));
        assert!(!p.dir.join(LEFT).exists(), "once");
    }

    /// A report can have nothing but these. One that was found again meanwhile stays as it is.
    #[test]
    fn paybacks_come_back_on_their_own_and_never_twice() {
        let p = pc("paybacks", "0.6.3");
        let (one, two) = ((T + 50_000, T + 60_000), (T + 70_000, T + 80_000));
        let only = |found: Vec<Payback>| {
            p.store.edit("g", |s| {
                (s.called, s.marks, s.drawn, s.paybacks) = (Vec::new(), Vec::new(), Vec::new(), found);
                Ok(())
            }).unwrap();
        };
        only(vec![Payback::new(one, true), Payback::new(two, true)]);
        go(&p.dir, &p.exe, NOW).unwrap();
        only(vec![Payback::new(two, false)]);
        settle(&p.dir, NOW);
        assert_eq!(p.store.load_session("g").unwrap().paybacks, [Payback::new(two, false), Payback::new(one, true)]);
        assert!(!p.dir.join(LEFT).exists());
    }

    /// One the app had saved, taken off in the older version: nothing brings it back.
    #[test]
    fn what_was_taken_off_the_saved_ones_there_stays_off() {
        let p = pc("taken_off", "0.6.2");
        go(&p.dir, &p.exe, NOW).unwrap();
        p.older_version_runs();
        p.store.edit("g", |s| {
            (s.marks[0].saved, s.marks[0].let_go) = (false, true);
            Ok(())
        }).unwrap();
        settle(&p.dir, NOW);
        let k = p.store.load_session("g").unwrap().marks.remove(0);
        assert_eq!((k.saved, k.let_go, k.by_app), (false, true, false));
    }

    #[test]
    fn a_switch_that_was_off_stays_off() {
        let p = pc("switch", "0.6.2");
        switch(&p.dir, false).unwrap();
        go(&p.dir, &p.exe, NOW).unwrap();
        settle(&p.dir, NOW);
        assert_eq!(p.settings()["auto_update"], false);
    }

    #[test]
    fn games_on_a_drive_that_isnt_there_wait_for_it() {
        let p = pc("drive", "0.6.2");
        go(&p.dir, &p.exe, NOW).unwrap();
        p.older_version_runs();
        let away = p.root.join("away");
        std::fs::rename(&p.store.root, &away).unwrap();
        settle(&p.dir, NOW);
        assert!(p.dir.join(LEFT).exists() && !p.store.root.exists(), "and no empty folder is made");
        // The player switches it off meanwhile: that isn't undone.
        switch(&p.dir, false).unwrap();
        std::fs::rename(&away, &p.store.root).unwrap();
        settle(&p.dir, NOW);
        assert_eq!(p.store.load_session("g").unwrap().called[0].name, "Rack them up");
        assert_eq!(p.settings()["auto_update"], false);
        assert!(!p.dir.join(LEFT).exists());
        // A game that was deleted there holds up nothing.
        let p = pc("deleted", "0.6.2");
        go(&p.dir, &p.exe, NOW).unwrap();
        std::fs::remove_file(p.store.session_path("g")).unwrap();
        settle(&p.dir, NOW);
        assert!(!p.dir.join(LEFT).exists() && !p.store.session_path("g").exists());
    }

    #[test]
    fn a_damaged_one_is_never_put_in() {
        let p = pc("damaged", "0.7.4");
        assert!(before(&p.dir, NOW).is_some() && whole(&p.dir));
        std::fs::write(p.dir.join(DIR).join(PROGRAM), "the old onf").unwrap();
        assert!(!whole(&p.dir));
        let why = format!("{:#}", go(&p.dir, &p.exe, NOW).unwrap_err());
        assert!(why.contains("isn't what was kept"), "{why}");
        assert_eq!(p.runs(), "the new one");
        assert_eq!(std::fs::read_dir(p.exe.parent().unwrap()).unwrap().count(), 1);
        assert_eq!(left(&p.dir, "0.7.4"), None, "and nothing says it went back");
        forget(&p.dir);
        assert_eq!(before(&p.dir, NOW), None);
    }

    /// The real thing: Windows' own ping under the app's name, while it runs, and
    /// another program in its place that starts from there.
    #[test]
    fn it_works_on_a_program_that_runs() {
        let p = pc("runs", "0.7.4");
        let windows = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
        std::fs::copy(windows.join("ping.exe"), &p.exe).unwrap();
        std::fs::copy(windows.join("where.exe"), p.dir.join(DIR).join(PROGRAM)).unwrap();
        let quiet = std::process::Stdio::null;
        let mut on = std::process::Command::new(&p.exe).args(["-n", "30", "127.0.0.1"]).stdout(quiet()).spawn().unwrap();
        before(&p.dir, NOW).unwrap();
        let went = go(&p.dir, &p.exe, NOW);
        let still = on.try_wait().unwrap().is_none();
        tidy(&p.exe);
        let stays = p.exe.with_file_name(OLD).exists();
        let new = std::process::Command::new(&p.exe).arg("/?").output();
        on.kill().unwrap();
        on.wait().unwrap();
        went.unwrap();
        assert!(still && stays, "the one that was left runs on until it closes itself");
        assert!(new.unwrap().status.success(), "where /?");
        tidy(&p.exe);
        assert!(!p.exe.with_file_name(OLD).exists(), "then its file goes");
    }
}
