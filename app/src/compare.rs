//! "See the difference" in Settings: the same few seconds of the player's last
//! game in two ways to save it, side by side. As recorded is the footage itself;
//! the others are made when asked for, in a folder of their own that goes when
//! it's closed, or at the app's next start.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Serialize;

use crate::session::{EventKind, Session};
use crate::settings::SaveAs;
use crate::store::Store;

pub const LEN_MS: i64 = 5_000;
/// Before an elim: most of the fight is over when it's on screen.
const LEAD_MS: i64 = 3_500;
/// Ours, in a folder that may have files of the player's own.
const MADE: &str = ".compare.mp4";
/// The last frames of a file: its length is a little uncertain.
const END_MS: i64 = 500;

/// Where in which file.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Piece {
    pub id: String,
    pub file: String,
    pub from_ms: i64,
    pub len_ms: i64,
}

/// The seconds with most of the player's elims in the newest game that still is
/// as recorded, or somewhere in the middle of it. `full`: this file is there
/// and wasn't made smaller.
pub fn pick(games: &[Session], full: &dyn Fn(&str) -> bool) -> Option<Piece> {
    let mut games: Vec<&Session> = games.iter().filter(|s| s.ended_ms.is_some() && !s.footage_deleted).collect();
    games.sort_by_key(|s| -s.started_ms);
    games.into_iter().find_map(|s| {
        let elims: Vec<i64> = s.matches.iter().flat_map(|m| &m.events).filter(|e| e.kind == EventKind::Elim).map(|e| e.t_ms).collect();
        let files = s.chunks.iter().filter(|c| c.shrunk.is_none() && c.end_ms - c.start_ms >= LEN_MS + END_MS);
        let mut best: Option<(usize, Piece)> = None;
        for c in files {
            let last = c.end_ms - END_MS - LEN_MS;
            let mine = elims.iter().filter(|t| (c.start_ms..c.end_ms).contains(*t)).map(|t| (t - LEAD_MS).clamp(c.start_ms, last));
            for from in mine.chain([(c.start_ms + last) / 2]) {
                let n = elims.iter().filter(|t| (from..from + LEN_MS).contains(*t)).count();
                if best.as_ref().is_none_or(|(b, _)| n > *b) && full(&c.file) {
                    best = Some((n, Piece { id: s.id.clone(), file: c.file.clone(), from_ms: from - c.start_ms, len_ms: LEN_MS }));
                }
            }
        }
        best.map(|b| b.1)
    })
}

/// It starts on a frame: both sides then change theirs at the same moment.
pub fn on_a_frame(store: &Store, p: Piece) -> Result<Piece> {
    let from_ms = crate::shrink::frame_at(&store.chunk_path(&p.file), p.from_ms)?;
    Ok(Piece { from_ms, ..p })
}

fn dir(root: &Path) -> PathBuf {
    root.join("compare")
}

/// The piece saved that way: its file, or None where it's the recording itself.
pub fn make(store: &Store, p: &Piece, to: SaveAs, stop: &dyn Fn() -> bool) -> Result<Option<PathBuf>> {
    let Some(target) = to.target() else { return Ok(None) };
    let name = format!("{}p{}-{:?}", to.height, to.fps, to.quality).to_lowercase();
    let out = dir(&store.root).join(format!("{name}{MADE}"));
    if !out.exists() {
        std::fs::create_dir_all(dir(&store.root)).context("make a folder for it")?;
        // Only a finished one gets its name.
        let half = out.with_file_name(format!("{name}.half{MADE}"));
        let _waits = crate::waits::short();
        crate::shrink::save_piece(&store.chunk_path(&p.file), &half, &target, (p.from_ms, p.from_ms + p.len_ms), stop)?;
        std::fs::rename(&half, &out)?;
    }
    Ok(Some(out))
}

/// Nothing of it stays in this recordings folder; what isn't ours does.
pub fn clear(root: &Path) {
    let Ok(rd) = std::fs::read_dir(dir(root)) else { return };
    let mut rest = 0;
    for f in rd.flatten() {
        if !f.file_name().to_string_lossy().ends_with(MADE) {
            rest += 1;
        } else if let Err(e) = std::fs::remove_file(f.path()) {
            log::warn!("compare: {} stays: {e}", f.path().display());
            rest += 1;
        }
    }
    if rest == 0 {
        let _ = std::fs::remove_dir(dir(root));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::ChunkRef;
    use crate::settings::{FULL, HALF, Level};

    fn game(id: &str, at: i64, elims: &[i64]) -> Session {
        let mut s = crate::shrink::tests::read_game(1);
        (s.id, s.started_ms, s.ended_ms) = (id.into(), at, Some(at + 60_000));
        s.chunks = vec![ChunkRef::new(format!("{id}a.mp4"), at, at + 20_000), ChunkRef::new(format!("{id}b.mp4"), at + 20_000, at + 40_000)];
        let mut e = s.matches[0].events[0].clone();
        e.kind = EventKind::Elim;
        s.matches.truncate(1);
        s.matches[0].events = elims.iter().map(|t| crate::session::Event { t_ms: at + t, ..e.clone() }).collect();
        s
    }

    #[test]
    fn the_busiest_seconds_of_the_newest_full_game() {
        let both = [game("old", 0, &[5_000]), game("new", 100_000, &[2_000, 12_000, 13_000, 39_900])];
        let at = |games: &[Session], full: &dyn Fn(&str) -> bool| pick(games, full).map(|p| (p.file, p.from_ms));
        let all = |_: &str| true;
        assert_eq!(at(&both, &all), Some(("newa.mp4".into(), 8_500)));
        // Only that game's second file is left, then only the older game.
        assert_eq!(at(&both, &|f| f != "newa.mp4"), Some(("newb.mp4".into(), 14_500)), "not past its end");
        assert_eq!(at(&both, &|f| f.starts_with("old")), Some(("olda.mp4".into(), 1_500)));
        assert_eq!(at(&both, &|_| false), None);
        let mut small = both.clone();
        small[1].chunks.iter_mut().for_each(|c| c.shrunk = Some(8_000_000));
        assert_eq!(at(&small, &all).unwrap().0, "olda.mp4");
        assert_eq!(at(&[game("calm", 0, &[])], &all), Some(("calma.mp4".into(), 7_250)));
    }

    /// Five seconds in that size, from the asked frame on, and nothing left after.
    #[test]
    fn a_piece_is_made_once_and_nothing_stays() {
        let root = std::env::temp_dir().join(format!("finals_compare_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = Store::new(&root).unwrap();
        crate::postmatch::unread_tests::video(&store.chunk_path("a.mp4"), 10, 1_000_000, 20);
        let p = on_a_frame(&store, Piece { id: "x".into(), file: "a.mp4".into(), from_ms: 3_220, len_ms: LEN_MS }).unwrap();
        assert_eq!(p.from_ms, 3_300);
        assert_eq!(make(&store, &p, FULL, &|| false).unwrap(), None, "the recording itself");
        assert!(make(&store, &p, HALF, &|| true).is_err());
        let out = make(&store, &p, HALF, &|| false).unwrap().unwrap();
        assert_eq!(crate::shrink::tests::times(&out), (0..50).map(|i| i * 1_000_000).collect::<Vec<_>>());
        crate::shrink::tests::same_picture(&store.chunk_path("a.mp4"), 33, &out, 0);
        let made = std::fs::metadata(&out).unwrap().modified().unwrap();
        make(&store, &p, HALF, &|| false).unwrap();
        assert_eq!(std::fs::metadata(&out).unwrap().modified().unwrap(), made, "not made again");
        assert_ne!(make(&store, &p, SaveAs { quality: Level::Low, height: 720, fps: 30 }, &|| false).unwrap().unwrap(), out);
        // A file of the player's in a folder of that name isn't touched.
        let own = root.join("compare").join("holiday.mp4");
        std::fs::write(&own, "x").unwrap();
        clear(&root);
        assert_eq!(std::fs::read_dir(root.join("compare")).unwrap().flatten().map(|f| f.path()).collect::<Vec<_>>(), [own.clone()]);
        std::fs::remove_file(own).unwrap();
        clear(&root);
        assert!(!root.join("compare").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// COMPARE_ROOT: a recordings folder (a copy). Every way to save, from a real
    /// game: how long each takes, and that both sides show the same frames.
    /// COMPARE_KEEP: they stay, to look at.
    #[test]
    #[ignore]
    fn pieces_of_a_real_game() {
        crate::health::mf_start().unwrap();
        let store = Store::new(std::path::Path::new(&std::env::var("COMPARE_ROOT").unwrap())).unwrap();
        let p = pick(&store.list_sessions(), &|f| crate::shrink::as_recorded(&store.chunk_path(f))).unwrap();
        let p = on_a_frame(&store, p).unwrap();
        println!("{p:?}");
        let src = store.chunk_path(&p.file);
        let all = crate::shrink::tests::times(&src);
        let first = all.iter().position(|t| *t >= p.from_ms * 10_000).unwrap();
        for c in crate::settings::PROVEN.iter().copied().filter(|c| c.target().is_some()) {
            let t = std::time::Instant::now();
            let out = make(&store, &p, c, &|| false).unwrap().unwrap();
            println!("{:?}: {} ms, {} KB", out.file_name().unwrap(), t.elapsed().as_millis(), std::fs::metadata(&out).unwrap().len() / 1000);
            let now = crate::shrink::tests::times(&out);
            for (i, t) in now.iter().enumerate() {
                assert!((t - (all[first + i] - all[first])).abs() < 20_000, "frame {i}: {t} for {}", all[first + i] - all[first]);
            }
            assert!(now.len() >= 145, "{}", now.len());
            for n in [0, 70, 140] {
                crate::shrink::tests::same_picture(&src, first + n, &out, n);
            }
        }
        if std::env::var("COMPARE_KEEP").is_err() {
            clear(&store.root);
        }
    }
}
