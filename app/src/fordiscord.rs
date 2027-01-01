//! Clips and montages copied for Discord. Nobody saved these: they are pasted
//! once, right away. The clipboard only has the file's path, and Discord reads it
//! as it sends it, so each stays for a day and then goes by itself. What a player
//! saves is in the folder above, where nothing is ever deleted.

//!
//! The same one copied again in that time is the same file again (`again`): only
//! its path goes on the clipboard once more.

use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

pub const STAYS: Duration = Duration::from_secs(24 * 3600);

/// Where they are, in a videos folder.
pub fn folder(root: &Path) -> PathBuf {
    root.join("clips").join("discord")
}

/// Takes away the app's own ones that are at least `old`. One that is open, still
/// being sent say, stays until the next time.
pub fn clear(root: &Path, old: Duration) {
    let dir = folder(root);
    // Never through a link: what is behind one is somebody's own folder.
    let real = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir());
    if !dir.parent().is_some_and(real) || !real(&dir) {
        return;
    }
    for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        let ours = name.ends_with(".mp4") && (name.starts_with("Clip - ") || name.starts_with("Montage - "));
        let left = |m: std::fs::Metadata| m.is_file() && m.modified().ok().and_then(|at| at.elapsed().ok()).is_some_and(|age| age >= old);
        if ours && f.metadata().is_ok_and(left) && !crate::store::in_use(&f.path()) {
            match std::fs::remove_file(f.path()) {
                Ok(()) => log::info!("copied for Discord a day ago, gone now: {name}"),
                Err(e) => log::warn!("{name}: {e}"),
            }
        }
    }
}

/// What tells one from every other: all that it is made of, as `made_of`, and the
/// app that made it, as the next one may make it a little differently.
pub fn mark(app: &str, made_of: &impl std::fmt::Debug) -> u64 {
    let mut h = DefaultHasher::new();
    (app, format!("{made_of:?}")).hash(&mut h);
    h.finish()
}

/// What is noted of each copy: its mark and its size.
type Notes = BTreeMap<PathBuf, (u64, u64)>;

fn notes(list: &Path) -> Notes {
    std::fs::read(list).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn size(p: &Path) -> Option<u64> {
    std::fs::metadata(p).ok().filter(|m| m.is_file()).map(|m| m.len())
}

/// The copy made before with this mark, if it is still there as it was. It stays
/// for another day from now on. `list`: where they are noted.
pub fn again(list: &Path, mark: u64) -> Option<PathBuf> {
    let (p, _) = notes(list).into_iter().find(|(p, n)| n.0 == mark && size(p) == Some(n.1))?;
    if let Err(e) = std::fs::File::options().write(true).open(&p).and_then(|f| f.set_modified(SystemTime::now())) {
        log::warn!("{}: {e}", p.display());
    }
    Some(p)
}

/// Notes a new one, and forgets those that are gone.
pub fn note(list: &Path, mark: u64, made: &Path) {
    let mut all = notes(list);
    all.retain(|p, n| n.0 != mark && size(p).is_some());
    if let Some(bytes) = size(made) {
        all.insert(made.to_path_buf(), (mark, bytes));
    }
    let res = serde_json::to_vec(&all).map_err(anyhow::Error::from).and_then(|b| crate::store::write_atomic(list, &b));
    if let Err(e) = res {
        log::warn!("the copies for Discord aren't noted: {e:#}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_copy_again_is_the_same_file_while_it_is_there() {
        let root = std::env::temp_dir().join(format!("ft-copied-again-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let (list, clip, other) = (root.join("copies.json"), root.join("Clip - Monaco.mp4"), root.join("Clip - Bernal.mp4"));
        let (a, b) = (mark("1", &("monaco", 5)), mark("1", &("monaco", 6)));
        assert!(a != b && a != mark("2", &("monaco", 5)) && a == mark("1", &("monaco", 5)));
        assert_eq!(again(&list, a), None, "nothing was ever copied");
        std::fs::write(&clip, "video").unwrap();
        std::fs::write(&other, "another").unwrap();
        note(&list, a, &clip);
        note(&list, b, &other);
        let old = SystemTime::now() - Duration::from_secs(23 * 3600);
        std::fs::File::options().write(true).open(&clip).unwrap().set_modified(old).unwrap();
        assert_eq!((again(&list, a), again(&list, b)), (Some(clip.clone()), Some(other.clone())));
        assert!(std::fs::metadata(&clip).unwrap().modified().unwrap().elapsed().unwrap() < Duration::from_secs(60), "it stays for another day");
        // Somebody put something else in its place, or it's gone.
        std::fs::write(&clip, "something else").unwrap();
        std::fs::remove_file(&other).unwrap();
        assert_eq!((again(&list, a), again(&list, b)), (None, None));
        // Made anew it is found again, and the one that is gone is forgotten.
        note(&list, a, &clip);
        assert_eq!((again(&list, a), notes(&list).len()), (Some(clip), 1));
        // A list that can't be read is as good as none.
        std::fs::write(&list, "{").unwrap();
        assert_eq!(again(&list, a), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_copy_for_discord_goes_after_a_day_and_nothing_else_does() {
        let root = std::env::temp_dir().join(format!("ft-for-discord-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (dir, elsewhere) = (folder(&root), root.join("elsewhere"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        let put = |p: PathBuf, hours: u64| {
            std::fs::write(&p, "video").unwrap();
            let at = std::time::SystemTime::now() - Duration::from_secs(hours * 3600);
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(at).unwrap();
            p
        };
        let old = [put(dir.join("Clip - Monaco.mp4"), 25), put(dir.join("Montage - Dec 26.mp4"), 900)];
        let stay = [
            put(dir.join("Clip - Monaco (2).mp4"), 23),
            put(dir.join("holiday.mp4"), 900),
            put(root.join("clips").join("Clip - Monaco.mp4"), 900),
            put(root.join("clips").join("Montage - Dec 26.mp4"), 900),
        ];
        let sent = put(dir.join("Clip - Bernal.mp4"), 900);
        let open = std::fs::File::open(&sent).unwrap();
        clear(&root, STAYS);
        assert!(!old.iter().any(|p| p.exists()) && stay.iter().all(|p| p.exists()));
        assert!(sent.exists(), "Discord still reads it");
        drop(open);
        clear(&root, STAYS);
        assert!(!sent.exists() && stay.iter().all(|p| p.exists()));
        // The folder is a link to another one: not ours to tidy.
        let theirs = put(elsewhere.join("Clip - Kyoto.mp4"), 900);
        std::fs::remove_dir_all(&dir).unwrap();
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&dir).arg(&elsewhere).output().unwrap();
        assert!(made.status.success() && dir.join("Clip - Kyoto.mp4").exists());
        clear(&root, STAYS);
        assert!(theirs.exists());
        std::fs::remove_dir(&dir).unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }
}
