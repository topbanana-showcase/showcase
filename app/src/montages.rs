//! The montages the player saved: each is one finished video of its own in
//! `montages`, with a small file beside it that says what it is. Once the video
//! is there it needs none of its games' any more.
//!
//! Until then nothing deletes the videos it is made of (`held`, asked where
//! footage goes: `Store::prune`), but never for longer than `HOLD_MS`. The app
//! was closed, or a game began: it is made later. Can't it be made at all, it
//! lets go of them and says why.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::film::Plan;
use crate::store::{once_free, sanitize_id, write_atomic};

/// Longer than this no video is held for one, whatever happens.
pub const HOLD_MS: i64 = 7 * 86_400_000;
/// The app went down in the middle of it this often: it isn't tried again.
const TRIES: u32 = 2;
/// What stands in the engine's list of what is being saved while one is made.
pub const MAKES: &str = "a saved montage";
/// What the page says of one takes a few KB.
const ABOUT_MAX: usize = 200_000;

/// One at a time reads and changes them.
static LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Saved {
    /// What the page shows of it (`about` in ui/montage.js), as it was given.
    about: Value,
    saved_ms: i64,
    /// What it is made of. None: it's made, or never will be.
    #[serde(default)]
    plan: Option<Plan>,
    /// How often it was begun without an end.
    #[serde(default)]
    tries: u32,
    /// Why it can't be made.
    #[serde(default)]
    failed: Option<String>,
    /// Taken off by the player, but its video was still open somewhere.
    #[serde(default)]
    dropped: bool,
    /// What a later version notes too stays in it.
    #[serde(flatten)]
    more: serde_json::Map<String, Value>,
}

pub fn folder(root: &Path) -> PathBuf {
    root.join("montages")
}

fn note(root: &Path, id: &str) -> PathBuf {
    folder(root).join(format!("{id}.json"))
}

/// Its video. The name is one of the app's own (`clip::remove_unfinished`).
pub fn video(root: &Path, id: &str) -> PathBuf {
    folder(root).join(format!("Montage - {id}.mp4"))
}

fn read(file: &Path) -> Result<Saved> {
    Ok(serde_json::from_slice(&once_free(|| std::fs::read(file))?)?)
}

fn write(root: &Path, id: &str, s: &Saved) -> Result<()> {
    write_atomic(&note(root, id), &serde_json::to_vec(s)?)
}

/// All of a folder, the one saved last first. One that can't be read stays as it is.
fn all(root: &Path) -> Vec<(String, Saved)> {
    let mut out: Vec<_> = std::fs::read_dir(folder(root))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.path(), e.file_name().to_string_lossy().strip_suffix(".json")?.to_string())))
        .filter_map(|(p, id)| read(&p).inspect_err(|e| log::warn!("montage {id}: {e:#}")).ok().map(|s| (id, s)))
        .collect();
    out.sort_by_key(|(_, s)| std::cmp::Reverse(s.saved_ms));
    out
}

/// What the page shows: what it gave, with `path` once the video is there, or
/// `failed`, why there is none.
pub fn list(root: &Path) -> Vec<Value> {
    let _one = LOCK.lock();
    let mut out = Vec::new();
    for (id, s) in all(root).into_iter().filter(|(_, s)| !s.dropped) {
        let Value::Object(mut about) = s.about else { continue };
        let (path, there) = (video(root, &id), video(root, &id).is_file());
        let failed = s.failed.or((s.plan.is_none() && !there).then(|| "Its video is no longer available.".into()));
        about.insert("id".into(), id.into());
        about.insert("saved_ms".into(), s.saved_ms.into());
        about.insert("path".into(), if s.plan.is_none() && there { path.to_string_lossy().into() } else { Value::Null });
        about.insert("failed".into(), failed.map_or(Value::Null, Value::String));
        out.push(Value::Object(about));
    }
    out
}

/// The player pressed Save: it's on the list from now on, and its videos are held.
/// The same one saved again: once more only if it couldn't be made, or its video is gone.
pub fn keep(root: &Path, plan: Plan, about: Value, now: i64) -> Result<()> {
    let _one = LOCK.lock();
    let id = about["id"].as_str().unwrap_or_default().to_string();
    ensure!(!id.is_empty() && id.len() <= 40 && sanitize_id(&id) == id && about.to_string().len() <= ABOUT_MAX, "that's no montage");
    if let Ok(s) = read(&note(root, &id))
        && !s.dropped
        && s.failed.is_none()
        && (s.plan.is_some() || video(root, &id).is_file())
    {
        return Ok(());
    }
    std::fs::create_dir_all(folder(root))?;
    write(root, &id, &Saved { about, saved_ms: now, plan: Some(plan), tries: 0, failed: None, dropped: false, more: Default::default() }).context("save the montage")
}

/// Whether there is something to do here: one to make, or one to clear away.
pub fn waits(root: &Path) -> bool {
    let _one = LOCK.lock();
    all(root).iter().any(|(_, s)| s.dropped || s.plan.is_some())
}

/// The next one to make, the first saved first. It counts as tried from here on,
/// until `later` or `made`.
pub fn begin(root: &Path, now: i64) -> Option<(String, Plan)> {
    let _one = LOCK.lock();
    for (id, mut s) in all(root).into_iter().rev().filter(|(_, s)| !s.dropped) {
        let Some(plan) = s.plan.clone() else { continue };
        let late = now - s.saved_ms > HOLD_MS;
        if late || s.tries >= TRIES {
            log::warn!("montage {id}: given up, {}", if late { "it waited too long" } else { "the app went down with it" });
            (s.plan, s.failed) = (None, Some("It couldn't be made.".into()));
        } else {
            s.tries += 1;
        }
        // Not noted: it could be begun again and again.
        match write(root, &id, &s) {
            Ok(()) if s.plan.is_some() => return Some((id, plan)),
            Ok(()) => {}
            Err(e) => log::warn!("montage {id}: {e:#}"),
        }
    }
    None
}

fn change(root: &Path, id: &str, f: impl FnOnce(&mut Saved)) -> Result<()> {
    let mut s = read(&note(root, id))?;
    f(&mut s);
    write(root, id, &s)
}

/// Makes the one `begin` gave. False: `stop` said so, and it's made later. Else its
/// video is there, or it's said why there is none.
pub fn make(root: &Path, id: &str, plan: &Plan, ours: impl Fn(&Path) -> bool, stop: &dyn Fn() -> bool) -> bool {
    let t0 = std::time::Instant::now();
    let res = plan.check(ours).and_then(|()| crate::clip::make_film(plan, &video(root, id), false, &mut |_| {}, stop));
    let took = t0.elapsed().as_secs_f32();
    if res.is_err() && stop() {
        log::info!("montage {id}: stopped after {took:.1} s, it's made later");
        later(root, id);
        return false;
    }
    match &res {
        Ok(()) => log::info!("montage {id}: made in {took:.1} s"),
        Err(e) => log::warn!("montage {id}: failed after {took:.1} s: {e:#}"),
    }
    if let Err(e) = made(root, id, res.err().map(|e| crate::export::said(&e))) {
        log::warn!("montage {id}: {e:#}");
    }
    true
}

/// A game began, the app leaves, or something the player asked for goes first.
fn later(root: &Path, id: &str) {
    let _one = LOCK.lock();
    if note(root, id).exists()
        && let Err(e) = change(root, id, |s| s.tries = s.tries.saturating_sub(1))
    {
        log::warn!("montage {id}: {e:#}");
    }
}

/// It's there, or (`failed`) never will be: its games' videos are free again.
pub(crate) fn made(root: &Path, id: &str, failed: Option<String>) -> Result<()> {
    let _one = LOCK.lock();
    // Taken off while it was made.
    if !read(&note(root, id)).is_ok_and(|s| !s.dropped) {
        return gone(root, id);
    }
    change(root, id, |s| (s.plan, s.failed) = (None, failed))
}

/// The player took it off, and Undo is gone.
pub fn drop(root: &Path, id: &str) -> Result<()> {
    let _one = LOCK.lock();
    if sanitize_id(id) != id || !note(root, id).exists() {
        return Ok(());
    }
    // Noted first: its video may be open somewhere, or the app stopped here.
    change(root, id, |s| (s.dropped, s.plan) = (true, None))?;
    // What can't go now goes at the next start.
    gone(root, id).unwrap_or_else(|e| log::warn!("montage {id}: {e:#}"));
    Ok(())
}

fn gone(root: &Path, id: &str) -> Result<()> {
    for f in [video(root, id), note(root, id)] {
        if f.exists() {
            once_free(|| std::fs::remove_file(&f)).with_context(|| f.display().to_string())?;
        }
    }
    Ok(())
}

/// What is left of one the app went down with, or that was open as it was taken off.
pub fn tidy(root: &Path) {
    let _one = LOCK.lock();
    if !folder(root).is_dir() {
        return;
    }
    crate::clip::remove_unfinished(&folder(root));
    for (id, _) in all(root).into_iter().filter(|(_, s)| s.dropped) {
        gone(root, &id).unwrap_or_else(|e| log::warn!("montage {id}: {e:#}"));
    }
}

/// The recordings (their videos' names) that a montage still to be made needs.
pub fn held(root: &Path, now: i64) -> HashSet<String> {
    if !folder(root).is_dir() {
        return HashSet::new();
    }
    let _one = LOCK.lock();
    let waits = all(root).into_iter().filter(|(_, s)| !s.dropped && now - s.saved_ms <= HOLD_MS);
    waits.filter_map(|(_, s)| s.plan).flat_map(|p| p.recordings()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: i64 = 1_800_000_000_000;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ft-montages-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn plan(files: &[&str]) -> Plan {
        let scenes: Vec<_> = files.iter().map(|f| json!({ "path": format!("C:/v/chunks/{f}.mp4"), "from": 0, "to": 2, "into": "cut" })).collect();
        let parts = [json!({ "path": format!("C:/v/chunks/{}.game.m4a", files[0]), "from": 0, "to": 2 })];
        serde_json::from_value(json!({ "scenes": scenes, "sounds": [{ "parts": parts, "at": 0, "gain": 1, "curve": [[0, 1]] }], "press": { "threshold": -18, "knee": 6, "ratio": 3, "attack": 0.005, "release": 0.12, "after": 0.72 } })).unwrap()
    }

    fn save(root: &Path, id: &str, files: &[&str], now: i64) {
        keep(root, plan(files), json!({ "id": id, "title": "Last night" }), now).unwrap();
    }

    fn held_at(root: &Path, now: i64) -> Vec<String> {
        let mut l: Vec<_> = held(root, now).into_iter().collect();
        l.sort();
        l
    }

    /// The video as the clip maker leaves it.
    fn film(root: &Path, id: &str) {
        std::fs::write(video(root, id), "film").unwrap();
    }

    #[test]
    fn it_holds_its_videos_until_its_own_is_there() {
        let root = tmp("holds");
        assert!(list(&root).is_empty() && held(&root, NOW).is_empty() && begin(&root, NOW).is_none(), "a folder from before");
        assert!(!folder(&root).exists(), "and nothing is made in it");
        save(&root, "m1", &["a", "b"], NOW);
        assert_eq!(held_at(&root, NOW), ["a.mp4", "b.mp4"]);
        let l = list(&root);
        assert_eq!((&l[0]["title"], &l[0]["path"], &l[0]["failed"]), (&json!("Last night"), &Value::Null, &Value::Null));
        let (id, p) = begin(&root, NOW).unwrap();
        assert_eq!((id.as_str(), p.parts().len()), ("m1", 2), "what is made is what was saved");
        assert_eq!(held_at(&root, NOW).len(), 2, "while it is made too");
        film(&root, "m1");
        made(&root, "m1", None).unwrap();
        assert!(held(&root, NOW).is_empty() && begin(&root, NOW).is_none());
        assert_eq!(list(&root)[0]["path"], json!(video(&root, "m1").to_string_lossy()));
        std::fs::remove_file(video(&root, "m1")).unwrap();
        assert_eq!(list(&root)[0]["failed"], "Its video is no longer available.");
        save(&root, "m1", &["a"], NOW + 5);
        assert_eq!(held_at(&root, NOW), ["a.mp4"], "saved once more, it is made once more");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_hold_always_ends() {
        let root = tmp("ends");
        // It can't be made.
        save(&root, "m1", &["a"], NOW);
        begin(&root, NOW).unwrap();
        made(&root, "m1", Some("The drive is full.".into())).unwrap();
        assert!(held(&root, NOW).is_empty() && begin(&root, NOW).is_none());
        assert_eq!((&list(&root)[0]["failed"], &list(&root)[0]["path"]), (&json!("The drive is full."), &Value::Null));
        // Stopped for a game or by leaving, however often: it is tried again.
        save(&root, "m2", &["b"], NOW);
        for _ in 0..10 {
            assert_eq!(begin(&root, NOW).unwrap().0, "m2");
            later(&root, "m2");
        }
        // The app went down with it, twice.
        assert!(begin(&root, NOW).is_some() && begin(&root, NOW).is_some());
        assert!(begin(&root, NOW).is_none() && held(&root, NOW).is_empty());
        assert!(list(&root).iter().all(|m| m["failed"].is_string()));
        // Nothing ever got to it: also when nobody asks for the next one.
        save(&root, "m3", &["c"], NOW);
        assert!(held(&root, NOW + HOLD_MS).contains("c.mp4") && held(&root, NOW + HOLD_MS + 1).is_empty());
        assert!(begin(&root, NOW + HOLD_MS + 1).is_none());
        assert!(list(&root).iter().all(|m| m["failed"].is_string()));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// An older version was put back meanwhile, say: it holds nothing.
    #[test]
    fn a_video_that_is_gone_is_said_once_and_a_stop_is_no_failure() {
        let root = tmp("gone");
        save(&root, "m1", &["a"], NOW);
        let (id, p) = begin(&root, NOW).unwrap();
        assert!(!make(&root, &id, &p, |_| true, &|| true), "the game began");
        assert_eq!((held_at(&root, NOW).len(), &list(&root)[0]["failed"]), (1, &Value::Null));
        let (id, p) = begin(&root, NOW).unwrap();
        assert!(make(&root, &id, &p, |f| f.exists(), &|| false));
        assert_eq!(list(&root)[0]["failed"], "a video of it isn't there anymore");
        assert!(held(&root, NOW).is_empty() && begin(&root, NOW).is_none() && !waits(&root));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn what_a_later_version_noted_stays() {
        let root = tmp("more");
        save(&root, "m1", &["a"], NOW);
        let mut v: Value = serde_json::from_slice(&std::fs::read(note(&root, "m1")).unwrap()).unwrap();
        v["shared"] = json!([1, 2]);
        std::fs::write(note(&root, "m1"), v.to_string()).unwrap();
        begin(&root, NOW).unwrap();
        let v: Value = serde_json::from_slice(&std::fs::read(note(&root, "m1")).unwrap()).unwrap();
        assert_eq!((&v["shared"], &v["tries"]), (&json!([1, 2]), &json!(1)));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn taken_off_it_goes_with_its_video_also_while_it_is_made() {
        let root = tmp("drop");
        save(&root, "m1", &["a"], NOW);
        begin(&root, NOW).unwrap();
        super::drop(&root, "m1").unwrap();
        assert!(list(&root).is_empty() && held(&root, NOW).is_empty());
        later(&root, "m1");
        film(&root, "m1"); // done a moment later
        made(&root, "m1", None).unwrap();
        assert_eq!(std::fs::read_dir(folder(&root)).unwrap().count(), 0);
        // Open in another program: it goes at the next start.
        save(&root, "m2", &["a"], NOW);
        film(&root, "m2");
        made(&root, "m2", None).unwrap();
        let open = {
            use std::os::windows::fs::OpenOptionsExt;
            std::fs::OpenOptions::new().read(true).share_mode(1).open(video(&root, "m2")).unwrap()
        };
        super::drop(&root, "m2").unwrap();
        assert!(list(&root).is_empty() && video(&root, "m2").exists());
        std::mem::drop(open);
        std::fs::write(folder(&root).join("Montage - m3.part.mp4"), "half").unwrap();
        std::fs::write(folder(&root).join("mine.mp4"), "the player's own").unwrap();
        tidy(&root);
        assert_eq!(std::fs::read_dir(folder(&root)).unwrap().flatten().map(|f| f.file_name()).collect::<Vec<_>>(), ["mine.mp4"]);
        for bad in ["../m1", "", "a b"] {
            assert!(keep(&root, plan(&["a"]), json!({ "id": bad }), NOW).is_err());
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_damaged_one_takes_no_other_with_it() {
        let root = tmp("damaged");
        save(&root, "m1", &["a"], NOW);
        save(&root, "m2", &["b"], NOW + 1);
        assert_eq!(list(&root).iter().map(|m| m["id"].clone()).collect::<Vec<_>>(), ["m2", "m1"], "the last one first");
        assert_eq!(begin(&root, NOW).unwrap().0, "m1", "made in the order they were saved");
        std::fs::write(note(&root, "m1"), "{\"about\":").unwrap();
        film(&root, "m1");
        assert_eq!((list(&root).len(), held_at(&root, NOW)), (1, vec!["b.mp4".to_string()]));
        tidy(&root);
        assert!(note(&root, "m1").exists() && video(&root, "m1").exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
