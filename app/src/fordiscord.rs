//! Clips and montages copied for Discord. Nobody saved these: they are pasted
//! once, right away. The clipboard only has the file's path, and Discord reads it
//! as it sends it, so each stays for a day and then goes by itself. What a player
//! saves is in the folder above, where nothing is ever deleted.

use std::path::{Path, PathBuf};
use std::time::Duration;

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

#[cfg(test)]
mod tests {
    use super::*;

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
