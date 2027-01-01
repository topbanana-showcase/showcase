//! What the app takes up on the player's drive, by what it is: every file in
//! the recordings folder is counted once, so the parts add up to the whole.

use std::collections::HashMap;
use std::path::Path;

use serde::Serialize;

use crate::store::Store;

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Part {
    pub bytes: u64,
    /// Games, or files for clips.
    pub count: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Space {
    /// Videos of games, as recorded.
    pub full: Part,
    /// And made smaller.
    pub small: Part,
    /// Of kept games, and what saved highlights play in: these never go.
    pub kept: Part,
    pub clips: Part,
    /// Saved montages: these never go either.
    pub montages: Part,
    /// Small pictures: of the replay's timeline, and to read the stats from.
    pub pictures: Part,
    /// Reports and their backups.
    pub stats: Part,
    /// "Save extra pictures" (`crate::diagnostics`).
    pub extra: Part,
    /// Video of no game yet, or half made, copies for Discord (they go by
    /// themselves), and what isn't the app's.
    pub other: Part,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Full,
    Small,
    Kept,
}

impl Space {
    pub fn total(&self) -> u64 {
        [self.full, self.small, self.kept, self.clips, self.montages, self.pictures, self.stats, self.extra, self.other].iter().map(|p| p.bytes).sum()
    }

    pub fn of(store: &Store) -> Self {
        let mut kinds: HashMap<String, Kind> = HashMap::new();
        let mut out = Self::default();
        for s in store.list_sessions() {
            let mut has = [false; 3];
            for c in s.chunks.iter().filter(|c| store.chunk_path(&c.file).exists()) {
                let stays = s.kept || s.footage_deleted || s.marks.iter().any(|k| k.needs(c.start_ms, c.end_ms));
                let kind = if stays { Kind::Kept } else if c.shrunk.is_some() { Kind::Small } else { Kind::Full };
                has[kind as usize] = true;
                // Two games can share a file: it stays if either needs it.
                let k = kinds.entry(c.file.clone()).or_insert(kind);
                if stays {
                    *k = Kind::Kept;
                }
            }
            for (p, has) in [&mut out.full, &mut out.small, &mut out.kept].into_iter().zip(has) {
                p.count += has as usize;
            }
        }
        each_file(&store.root, &mut |path, bytes| {
            let mut dirs = path.strip_prefix(&store.root).unwrap_or(path).iter().map(|d| d.to_string_lossy());
            let copied = path.starts_with(crate::fordiscord::folder(&store.root));
            let (top, name) = (dirs.next().unwrap_or_default().to_string(), path.file_name().unwrap_or_default().to_string_lossy().to_string());
            let part = match top.as_str() {
                "chunks" => {
                    // The separate sounds go with their video.
                    let video = crate::tracks::chunk_of_side(&name).unwrap_or(name);
                    match kinds.get(&video) {
                        Some(Kind::Full) => &mut out.full,
                        Some(Kind::Small) => &mut out.small,
                        Some(Kind::Kept) => &mut out.kept,
                        None => &mut out.other,
                    }
                }
                "clips" if !copied => {
                    out.clips.count += 1;
                    &mut out.clips
                }
                "montages" if name.ends_with(".mp4") => {
                    out.montages.count += 1;
                    &mut out.montages
                }
                "drag" | "feed" | "stills" | "maps" => &mut out.pictures,
                "sessions" | "backups" | "progress" => &mut out.stats,
                "diagnostics" => &mut out.extra,
                _ if name.ends_with(".json") => &mut out.stats,
                _ => &mut out.other,
            };
            part.bytes += bytes;
        });
        out
    }
}

/// Every file under a folder. What a link points to is somewhere else.
fn each_file(dir: &Path, f: &mut dyn FnMut(&Path, u64)) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        match e.metadata() {
            Ok(m) if m.is_dir() => each_file(&e.path(), f),
            Ok(m) if m.is_file() => f(&e.path(), m.len()),
            _ => {}
        }
    }
}

/// The whole drive a folder is on, in bytes.
pub fn drive_bytes(dir: &Path) -> anyhow::Result<u64> {
    let mut all = 0u64;
    unsafe { windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(&windows::core::HSTRING::from(dir.as_os_str()), None, Some(&mut all), None)? };
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::moments::Mark;
    use crate::session::ChunkRef;

    #[test]
    fn every_file_is_counted_once_and_under_what_it_is() {
        let root = std::env::temp_dir().join(format!("finals_space_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let st = Store::new(&root).unwrap();
        // Four games: full size, made smaller, kept, and one with a saved
        // highlight in its first piece only. The first two share a file.
        for (n, files) in [vec!["a", "ab"], vec!["ab", "b"], vec!["c"], vec!["d1", "d2"]].into_iter().enumerate() {
            let mut s = crate::shrink::tests::read_game(n as i64);
            (s.id, s.kept) = (format!("g{n}"), n == 2);
            s.chunks = files.iter().enumerate().map(|(i, f)| ChunkRef::new(format!("{f}.mp4"), i as i64 * 100_000, (i as i64 + 1) * 100_000)).collect();
            if n == 1 {
                s.chunks[1].shrunk = Some(1);
            }
            if n == 3 {
                s.marks = vec![Mark { at_ms: 50_000, start_ms: 40_000, end_ms: 60_000, round: 0, title: String::new(), detail: String::new(), saved: true, vote: 0, name: None, sorts: vec![], let_go: false, by_app: false, missed: false, no_star: false, from_ms: None }];
            }
            st.save_session(&s).unwrap();
        }
        let put = |f: &str, n: usize| {
            let p = root.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, vec![0; n]).unwrap();
        };
        for (f, n) in [("chunks/a.mp4", 100), ("chunks/a.mic.m4a", 10), ("chunks/ab.mp4", 1000), ("chunks/b.mp4", 7), ("chunks/c.mp4", 300), ("chunks/d1.mp4", 50), ("chunks/d2.mp4", 60), ("chunks/new.mp4", 5), ("clips/one.mp4", 9), ("clips/discord/copied.mp4", 6), ("montages/Montage - m1.mp4", 21), ("montages/m1.json", 1), ("feed/x/1.jpg", 3), ("drag/1.jpg", 4), ("diagnostics/x/frames/1.jpg", 11), ("notes.txt", 2)] {
            put(f, n);
        }
        let s = Space::of(&st);
        assert_eq!((s.full, s.small, s.kept), (Part { bytes: 1170, count: 3 }, Part { bytes: 7, count: 1 }, Part { bytes: 350, count: 2 }));
        assert_eq!((s.clips, s.montages, s.pictures.bytes, s.extra.bytes, s.other.bytes), (Part { bytes: 9, count: 1 }, Part { bytes: 21, count: 1 }, 7, 11, 13));
        let mut all = 0;
        each_file(&root, &mut |_, n| all += n);
        assert_eq!(s.total(), all);
        assert!(drive_bytes(&root).unwrap() >= all);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The real folder, only looked at: `SPACE_IN=<folder> cargo test --lib -- --ignored --nocapture what_a_folder_takes`.
    #[test]
    #[ignore]
    fn what_a_folder_takes() {
        let t = std::time::Instant::now();
        let s = Space::of(&Store { root: std::env::var("SPACE_IN").unwrap().into() });
        println!("{} in {:.2} s", serde_json::to_string(&s).unwrap(), t.elapsed().as_secs_f32());
    }
}
