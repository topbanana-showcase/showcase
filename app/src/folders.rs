//! Every videos folder the app has used, shown as one: picking another folder
//! drops no game. New games go to the one in use; an older one is only read,
//! and written to only by what the player does with a game in it. One whose
//! drive isn't there is left out until it is.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::ranked::HistoryEntry;
use crate::session::Session;
use crate::store::{MapArt, SessionSummary, Store, sanitize_id};

/// Where games go while the chosen folder can't be used.
pub fn spare() -> PathBuf {
    crate::settings::config_dir().join("recordings")
}

/// The same folder, however it is written.
pub fn same(a: &Path, b: &Path) -> bool {
    let plain = |p: &Path| p.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect::<Vec<_>>();
    plain(a) == plain(b) || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// Between a game's id and the mark of its folder, where the first folder has
/// a game of that id too that isn't the same (`Folders::summaries`).
const MARK: char = '~';

fn mark(root: &Path) -> String {
    let h = root.to_string_lossy().to_lowercase().bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    format!("{h:016x}")
}

/// The same report in another folder. Not said by its id alone: it lists the
/// same files, and they are as big. Without any file left to look at, it was
/// played at the same times, to the millisecond.
fn same_game(a: &Store, x: &Session, b: &Store, y: &Session) -> bool {
    let size = |p: PathBuf| std::fs::metadata(p).ok().map(|m| m.len());
    let files = |st: &Store, s: &Session| s.chunks.iter().map(|c| (c.file.clone(), size(st.chunk_path(&c.file)), st.chunk_tracks(&c.file).into_iter().map(|(_, p)| size(p)).collect::<Vec<_>>())).collect::<Vec<_>>();
    let times = |s: &Session| (s.started_ms, s.ended_ms, s.matches.iter().map(|m| (m.started_ms, m.ended_ms)).collect::<Vec<_>>());
    let (f, g) = (files(a, x), files(b, y));
    x.id == y.id && f == g && (f.iter().any(|f| f.1.is_some()) || times(x) == times(y))
}

/// A folder that has the same game too, for the question before deleting.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct GameCopy {
    pub folder: PathBuf,
    pub kept: bool,
}

pub struct Folders {
    in_use: Store,
    /// The one used last first.
    older: Vec<Store>,
}

impl Folders {
    /// `older`: those that aren't there, and one named twice, are left out.
    pub fn open(in_use: &Path, older: impl IntoIterator<Item = PathBuf>) -> Result<Self> {
        let mut all = Self { in_use: Store::new(in_use)?, older: Vec::new() };
        for root in older {
            // Not `Store::new`: nothing is made in them.
            if root.join("sessions").is_dir() && !all.stores().any(|st| same(&st.root, &root)) {
                all.older.push(Store { root });
            }
        }
        Ok(all)
    }

    pub fn in_use(&self) -> &Store {
        &self.in_use
    }

    fn stores(&self) -> impl Iterator<Item = &Store> {
        std::iter::once(&self.in_use).chain(&self.older)
    }

    /// The folder a game of the list is in, and its id there.
    pub fn find(&self, id: &str) -> (&Store, String) {
        if let Some((real, of)) = id.rsplit_once(MARK)
            && let Some(st) = self.older.iter().find(|st| mark(&st.root) == of)
        {
            return (st, real.into());
        }
        (self.stores().find(|st| st.load_session(id).is_ok()).unwrap_or(&self.in_use), id.into())
    }

    /// The other folders that have this very game too.
    pub fn copies(&self, id: &str) -> Vec<GameCopy> {
        let (st, id) = self.find(id);
        let Ok(s) = st.load_session(&id) else { return Vec::new() };
        self.stores()
            .filter(|o| o.root != st.root)
            .filter_map(|o| o.load_session(&id).ok().filter(|c| same_game(st, &s, o, c)).map(|c| GameCopy { folder: o.root.clone(), kept: c.kept }))
            .collect()
    }

    /// Every game once, newest first, to count: it was played once, however
    /// many folders have it, and however they differ. The folder in use goes
    /// first, then the one used last. A part of a game that was joined to it,
    /// or set aside, in one folder doesn't count by itself in the other.
    fn once<T>(&self, games: impl Fn(&Store) -> Vec<T>, name: impl Fn(&T) -> (&str, i64)) -> Vec<T> {
        let (mut out, mut seen, mut before) = (Vec::new(), HashSet::new(), Vec::<&Store>::new());
        for st in self.stores() {
            for g in games(st) {
                let id = name(&g).0.to_string();
                let set_aside = before.iter().any(|b| b.root.join("backups").join("echoes").join(format!("{}.json", sanitize_id(&id))).exists());
                if !set_aside && seen.insert(id) {
                    out.push(g);
                }
            }
            before.push(st);
        }
        out.sort_by_key(|g| std::cmp::Reverse(name(g).1));
        out
    }

    pub fn sessions(&self) -> Vec<Session> {
        self.once(Store::list_sessions, |s| (s.id.as_str(), s.started_ms))
    }

    /// The games list. A folder copied by hand has the same games as the one
    /// it came from: each is listed once, always from the same folder, with
    /// what the player corrected in it. Where the two aren't the same any more
    /// (`same_game`) both are, the second one with its folder and an id of its
    /// own.
    pub fn summaries(&self) -> Vec<SessionSummary> {
        let mut out = self.in_use.summaries();
        for (i, st) in self.older.iter().enumerate() {
            for mut s in st.summaries() {
                let before = || self.stores().take(i + 1);
                // One set aside there was the same too.
                let set_aside = |b: &Store| std::fs::read(b.root.join("backups").join("echoes").join(format!("{}.json", sanitize_id(&s.id)))).ok().and_then(|t| serde_json::from_slice(&t).ok());
                if let Ok(own) = st.load_session(&s.id)
                    && before().any(|b| b.load_session(&s.id).ok().or_else(|| set_aside(b)).is_some_and(|x| same_game(b, &x, st, &own)))
                {
                    continue;
                }
                if before().any(|b| b.load_session(&s.id).is_ok()) {
                    s.id = format!("{}{MARK}{}", s.id, mark(&st.root));
                    s.copy_in = Some(st.root.clone());
                    // Its best moments are the other one's.
                    s.moments.clear();
                    s.rest.clear();
                }
                // The storage limit is for the folder in use.
                (s.goes, s.older) = (None, true);
                out.push(s);
            }
        }
        out.sort_by_key(|s| std::cmp::Reverse(s.started_ms));
        out
    }

    /// Every ranked game once: the report shown, else what a folder still
    /// knows of one deleted. Only the folder in use saves its own.
    pub fn ranked_history(&self) -> Vec<HistoryEntry> {
        let own = self.in_use.ranked_history();
        if self.older.is_empty() {
            return own;
        }
        let known = |st: &Store| if st.root == self.in_use.root { own.clone() } else { st.saved_ranked() };
        crate::ranked::merge_history(self.once(known, |e| (e.id.as_str(), e.started_ms)), &self.sessions())
    }

    /// Map name -> its pictures from every folder, the newest last.
    pub fn map_art(&self) -> BTreeMap<String, MapArt> {
        let mut out = self.in_use.map_art();
        for (map, art) in self.older.iter().flat_map(Store::map_art) {
            match out.get_mut(&map) {
                None => {
                    out.insert(map, art);
                }
                Some(have) => {
                    let new: Vec<PathBuf> = art.images.into_iter().filter(|p| !have.images.iter().any(|h| h.file_name() == p.file_name())).collect();
                    drop(have.images.splice(0..0, new));
                    have.colour = have.colour.or(art.colour);
                }
            }
        }
        out
    }

    /// Deletes a game, and the same game in the folders the player was asked
    /// about. Returns those of them where it couldn't be: not there just now,
    /// or no longer the same game. There nothing was touched.
    pub fn delete(&self, id: &str, also: &[PathBuf]) -> Result<Vec<PathBuf>> {
        self.each(id, also, |st, id, older| if older { st.delete_only(id) } else { st.delete_session(id) })
    }

    /// The same for just its video, and its saved moments if `saved` (`Store::delete_video`).
    pub fn delete_video(&self, id: &str, saved: bool, also: &[PathBuf]) -> Result<Vec<PathBuf>> {
        self.each(id, also, |st, id, older| st.delete_video(id, saved, older))
    }

    /// The same for just its stats (`Store::delete_stats`).
    pub fn delete_stats(&self, id: &str, also: &[PathBuf]) -> Result<Vec<PathBuf>> {
        self.each(id, also, |st, id, _| st.delete_stats(id))
    }

    /// `go`: with the folder, the game's id there, and whether it's one used before.
    fn each(&self, id: &str, also: &[PathBuf], go: impl Fn(&Store, &str, bool) -> Result<()>) -> Result<Vec<PathBuf>> {
        let copies = if also.is_empty() { Vec::new() } else { self.copies(id) };
        let (st, id) = self.find(id);
        go(st, &id, st.root != self.in_use.root)?;
        let gone = |dir: &PathBuf| {
            copies.iter().any(|c| same(&c.folder, dir))
                && self.stores().find(|o| same(&o.root, dir)).is_some_and(|o| go(o, &id, true).inspect_err(|e| log::warn!("copy of {id}: {e:#}")).is_ok())
        };
        Ok(also.iter().filter(|d| !gone(d)).cloned().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ranked::Ranked;
    use crate::session::ChunkRef;
    use std::fs;

    const T0: i64 = 1_760_000_000_000;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("finals_folders_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    /// A read game with a video of 1000 bytes, `hour` hours after T0.
    fn game(st: &Store, hour: i64) -> Session {
        let t = T0 + hour * 3_600_000;
        let mut s = Session::new(t, "Ranger");
        (s.ended_ms, s.logic) = (Some(t + 600_000), crate::session::LOGIC_VERSION);
        let round = serde_json::json!({ "index": 1, "label": "R1", "started_ms": t, "ended_ms": t + 600_000, "events": [], "scoreboards": [], "stats": crate::session::Stats::default() });
        s.matches.push(serde_json::from_value(round).unwrap());
        let file = format!("{hour}.mp4");
        fs::write(st.chunk_path(&file), vec![0u8; 1000]).unwrap();
        s.chunks.push(ChunkRef::new(&file, t, t + 600_000));
        st.add_chunk(s.chunks[0].clone()).unwrap();
        st.save_session(&s).unwrap();
        s
    }

    fn ranked(st: &Store, hour: i64, before: i32, after: i32) -> Session {
        let mut s = game(st, hour);
        s.ranked = Some(Ranked { rs_before: Some(before), rs_after_manual: Some(after), ..Default::default() });
        s.ranked.as_mut().unwrap().reconcile();
        st.save_session(&s).unwrap();
        s
    }

    fn copy(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for e in fs::read_dir(from).unwrap().flatten() {
            let to = to.join(e.file_name());
            if e.path().is_dir() {
                copy(&e.path(), &to);
            } else {
                fs::copy(e.path(), to).unwrap();
            }
        }
    }

    /// Every file below, with its bytes.
    fn all_files(d: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut out = BTreeMap::new();
        for e in fs::read_dir(d).unwrap().flatten() {
            if e.path().is_dir() {
                out.extend(all_files(&e.path()));
            } else {
                out.insert(e.path(), fs::read(e.path()).unwrap());
            }
        }
        out
    }

    fn ids(v: &[SessionSummary]) -> Vec<&str> {
        v.iter().map(|s| s.id.as_str()).collect()
    }

    #[test]
    fn games_of_two_folders_are_one_list_and_the_older_one_is_only_read() {
        let (old, new) = (dir("two_old"), dir("two_new"));
        let (a, b) = (Store::new(&old).unwrap(), Store::new(&new).unwrap());
        let (first, second, third) = (ranked(&a, 1, 20_000, 20_250), game(&a, 2), ranked(&b, 3, 20_250, 20_400));
        fs::create_dir_all(a.maps_dir().join("Seoul")).unwrap();
        fs::write(a.maps_dir().join("Seoul").join("1.jpg"), b"x").unwrap();
        let was = all_files(&old);
        let f = Folders::open(&new, [old.clone(), new.clone(), old.join("."), dir("no_drive")]).unwrap();
        assert_eq!(f.older.len(), 1);
        let v = f.summaries();
        assert_eq!(ids(&v), [&third.id, &second.id, &first.id]);
        assert_eq!(v.iter().map(|s| (s.older, s.goes, s.footage_bytes)).collect::<Vec<_>>(), [(false, Some(0), 1000), (true, None, 1000), (true, None, 1000)]);
        assert_eq!(f.sessions().len(), 3);
        assert_eq!(f.ranked_history().iter().map(|e| e.id.clone()).collect::<Vec<_>>(), [first.id.clone(), third.id.clone()]);
        assert_eq!(f.map_art()["Seoul"].images.len(), 1);
        assert_eq!((&f.find(&first.id).0.root, &f.find(&third.id).0.root), (&old, &new));
        // The limit of the folder in use takes nothing here.
        b.enforce_cap(0, &[], None).unwrap();
        assert!(all_files(&old) == was, "written to by looking");
        let _ = (fs::remove_dir_all(&old), fs::remove_dir_all(&new));
    }

    #[test]
    fn just_the_video_goes_in_the_folders_asked_about_and_nothing_else_there() {
        let (old, new) = (dir("video_old"), dir("video_new"));
        let b = Store::new(&new).unwrap();
        let (g, other) = (game(&b, 1), game(&b, 2));
        copy(&new, &old);
        // A video of no report in the other folder: nobody clicked on that one.
        fs::write(old.join("chunks").join("stray.mp4"), b"x").unwrap();
        let there = |d: &Path| ["1.mp4", "2.mp4", "stray.mp4"].map(|f| d.join("chunks").join(f).exists());
        let f = Folders::open(&new, [old.clone()]).unwrap();
        assert_eq!((there(&new), there(&old)), ([true, true, false], [true; 3]));
        // The box isn't ticked: only here.
        f.delete_video(&g.id, false, &[]).unwrap();
        assert_eq!((there(&new), there(&old)), ([false, true, false], [true; 3]));
        assert!(f.delete_video(&other.id, false, std::slice::from_ref(&old)).unwrap().is_empty());
        assert_eq!((there(&new), there(&old)), ([false; 3], [true, false, true]));
        // Both games are still in the list, with their report in both folders.
        assert_eq!(f.sessions().len(), 2);
        assert!([&b, &Store { root: old.clone() }].iter().all(|st| st.load_session(&other.id).unwrap().footage_deleted));
        let _ = (fs::remove_dir_all(&old), fs::remove_dir_all(&new));
    }

    #[test]
    fn a_game_in_an_older_folder_is_kept_corrected_and_deleted_there() {
        let (old, new) = (dir("click_old"), dir("click_new"));
        let a = Store::new(&old).unwrap();
        let (gone, stays) = (game(&a, 1), game(&a, 2));
        // A video of no report: nobody clicked on that one.
        fs::write(a.chunk_path("stray.mp4"), b"x").unwrap();
        a.add_chunk(ChunkRef::new("stray.mp4", T0 - 900_000, T0 - 800_000)).unwrap();
        let f = Folders::open(&new, [old.clone()]).unwrap();
        f.find(&stays.id).0.set_kept(&stays.id, true).unwrap();
        f.find(&stays.id).0.edit(&stays.id, |s| crate::edit::add_event(s, T0 + 7_300_000, "elim").map(|_| ()).map_err(anyhow::Error::msg)).unwrap();
        let now = a.load_session(&stays.id).unwrap();
        assert!(now.kept && now.totals.elims == 1 && !f.in_use().session_path(&stays.id).exists());
        assert_eq!((f.copies(&gone.id), f.delete(&gone.id, &[]).unwrap()), (vec![], vec![]));
        assert_eq!(ids(&f.summaries()), [&stays.id]);
        assert_eq!(["1.mp4", "2.mp4", "stray.mp4"].map(|c| a.chunk_path(c).exists()), [false, true, true]);
        assert_eq!(a.load_chunks().iter().map(|c| c.file.clone()).collect::<Vec<_>>(), ["stray.mp4", "2.mp4"]);
        let _ = (fs::remove_dir_all(&old), fs::remove_dir_all(&new));
    }

    #[test]
    fn a_folder_copied_by_hand_shows_each_game_once() {
        let (old, new) = (dir("copy_old"), dir("copy_new"));
        let a = Store::new(&old).unwrap();
        let (first, part, last) = (ranked(&a, 1, 20_000, 20_250), game(&a, 2), ranked(&a, 3, 20_250, 20_400));
        copy(&old, &new);
        let b = Store::new(&new).unwrap();
        b.set_kept(&first.id, true).unwrap();
        // Joined to another game in the folder in use, as its clean-up does.
        fs::create_dir_all(new.join("backups").join("echoes")).unwrap();
        fs::rename(b.session_path(&part.id), new.join("backups").join("echoes").join(format!("{}.json", part.id))).unwrap();
        let f = Folders::open(&new, [old.clone()]).unwrap();
        let v = f.summaries();
        assert_eq!(ids(&v), [&last.id, &first.id]);
        assert!(v[1].kept && !v[1].older, "the folder in use is shown");
        assert_eq!((f.ranked_history().len(), f.sessions().len()), (2, 2));
        assert_eq!(f.copies(&last.id), [GameCopy { folder: old.clone(), kept: false }]);
        let _ = (fs::remove_dir_all(&old), fs::remove_dir_all(&new));
    }

    /// A folder with games at hours 1 and 2, and its copy, which is in use.
    fn copied(name: &str) -> (Folders, PathBuf, PathBuf, [Session; 2]) {
        let (old, new) = (dir(&format!("{name}_old")), dir(&format!("{name}_new")));
        let a = Store::new(&old).unwrap();
        let games = [game(&a, 1), game(&a, 2)];
        copy(&old, &new);
        (Folders::open(&new, [old.clone()]).unwrap(), old, new, games)
    }

    #[test]
    fn a_copied_game_is_deleted_in_both_folders_or_only_in_one() {
        let (f, old, new, [one, two]) = copied("del");
        let left = |d: &Path, s: &Session| (Store { root: d.into() }.session_path(&s.id).exists(), d.join("chunks").join(&s.chunks[0].file).exists());
        // Both: nothing else in either.
        assert_eq!(f.delete(&one.id, &[old.clone()]).unwrap(), Vec::<PathBuf>::new());
        assert_eq!([left(&new, &one), left(&old, &one), left(&new, &two), left(&old, &two)], [(false, false), (false, false), (true, true), (true, true)]);
        // Only this one: the other is a game of the list like any other.
        assert_eq!(f.delete(&two.id, &[]).unwrap(), Vec::<PathBuf>::new());
        assert_eq!((left(&new, &two), left(&old, &two)), ((false, false), (true, true)));
        let v = f.summaries();
        assert_eq!((ids(&v), v[0].older, v[0].copy_in.clone()), (vec![two.id.as_str()], true, None));
        let _ = (fs::remove_dir_all(&old), fs::remove_dir_all(&new));
    }

    #[test]
    fn copies_that_differ_are_two_games_and_never_deleted_together() {
        let (f, old, new, [one, two]) = copied("differ");
        // The same name and time, but another video.
        fs::write(old.join("chunks").join(&one.chunks[0].file), vec![0u8; 999]).unwrap();
        let v = f.summaries();
        assert_eq!(v.iter().map(|s| s.copy_in.clone()).collect::<Vec<_>>(), [None, None, Some(old.clone())]);
        let theirs = v.iter().find(|s| s.copy_in.is_some()).unwrap().id.clone();
        assert!(theirs != one.id && f.find(&one.id).0.root == new);
        assert_eq!((f.find(&theirs).0.root.clone(), f.find(&theirs).1), (old.clone(), one.id.clone()));
        // It was played once.
        assert_eq!(f.sessions().len(), 2);
        // Asked to all the same: the other one stays, and that is said.
        assert!(f.copies(&one.id).is_empty() && f.copies(&theirs).is_empty());
        assert_eq!(f.delete(&one.id, &[old.clone()]).unwrap(), [old.clone()]);
        let there = Store { root: old.clone() };
        assert!(there.session_path(&one.id).exists() && there.chunk_path(&one.chunks[0].file).exists());
        // Without its name-sake it has its own id again.
        assert_eq!(ids(&f.summaries()), [&two.id, &one.id]);
        let _ = (fs::remove_dir_all(&old), fs::remove_dir_all(&new));
    }

    /// Without videos, as after the storage limit: the times say it.
    #[test]
    fn copies_without_videos_are_told_by_their_times() {
        let (f, old, new, [one, two]) = copied("times");
        for d in [&old, &new] {
            for s in [&one, &two] {
                Store { root: d.clone() }.edit(&s.id, |s| { s.chunks.clear(); s.footage_deleted = true; Ok(()) }).unwrap();
            }
        }
        Store { root: old.clone() }.edit(&two.id, |s| { s.matches[0].ended_ms = Some(T0); Ok(()) }).unwrap();
        assert_eq!(f.summaries().len(), 3);
        assert_eq!((f.copies(&one.id).len(), f.copies(&two.id).len()), (1, 0));
        let _ = (fs::remove_dir_all(&old), fs::remove_dir_all(&new));
    }

    /// The drive of the second folder is pulled before the answer.
    #[test]
    fn a_copy_that_cant_be_reached_is_said_and_stays_whole() {
        let (f, old, new, [one, two]) = copied("pulled");
        assert_eq!(f.copies(&one.id).len(), 1);
        let away = old.with_extension("away");
        let _ = fs::remove_dir_all(&away);
        fs::rename(&old, &away).unwrap();
        let was = all_files(&away);
        // Asked again in a new list, or with the one from before.
        assert_eq!(Folders::open(&new, [old.clone()]).unwrap().delete(&one.id, &[old.clone()]).unwrap(), [old.clone()]);
        assert_eq!(f.delete(&two.id, &[old.clone()]).unwrap(), [old.clone()]);
        assert!(!old.exists() && all_files(&away) == was);
        assert!(Folders::open(&new, []).unwrap().summaries().is_empty(), "deleted here all the same");
        // Back again: both games are whole.
        fs::rename(&away, &old).unwrap();
        assert_eq!(f.summaries().iter().map(|s| s.footage_bytes).collect::<Vec<_>>(), [1000, 1000]);
        let _ = (fs::remove_dir_all(&old), fs::remove_dir_all(&new));
    }

    /// A ranked game stays in the history after its report is deleted: in
    /// each folder's own file. Two of those come together.
    #[test]
    fn rank_history_of_two_folders_loses_and_doubles_nothing() {
        let (old, new) = (dir("rank_old"), dir("rank_new"));
        let a = Store::new(&old).unwrap();
        let (r1, r2) = (ranked(&a, 1, 20_000, 20_250), ranked(&a, 2, 20_250, 20_400));
        a.ranked_history();
        a.delete_session(&r1.id).unwrap();
        copy(&old, &new);
        let b = Store::new(&new).unwrap();
        // Only the old folder still has the report of r2; r3 was deleted in
        // the new one.
        b.delete_session(&r2.id).unwrap();
        let (r3, r4) = (ranked(&b, 3, 20_400, 20_300), ranked(&b, 4, 20_300, 20_500));
        b.ranked_history();
        b.delete_session(&r3.id).unwrap();
        let of = |f: &Folders| f.ranked_history().into_iter().map(|e| (e.id, e.rs_after, e.has_report)).collect::<Vec<_>>();
        let all = vec![(r1.id.clone(), Some(20_250), false), (r2.id.clone(), Some(20_400), true), (r3.id.clone(), Some(20_300), false), (r4.id.clone(), Some(20_500), true)];
        let f = Folders::open(&new, [old.clone()]).unwrap();
        assert_eq!(of(&f), all);
        assert_eq!(of(&f), all, "the same again");
        // The other way round, and with the old drive away.
        assert_eq!(of(&Folders::open(&old, [new.clone()]).unwrap()), all);
        assert_eq!(of(&Folders::open(&new, []).unwrap()).len(), 4);
        let _ = (fs::remove_dir_all(&old), fs::remove_dir_all(&new));
    }

    #[test]
    fn an_older_folder_comes_back_with_its_drive() {
        let (old, new) = (dir("drive_old"), dir("drive_new"));
        let g = game(&Store::new(&old).unwrap(), 1);
        let away = old.with_extension("away");
        let _ = fs::remove_dir_all(&away);
        fs::rename(&old, &away).unwrap();
        let games = || Folders::open(&new, [old.clone()]).unwrap().summaries().len();
        assert_eq!((games(), old.exists()), (0, false), "nothing is made where the drive was");
        fs::rename(&away, &old).unwrap();
        assert_eq!(games(), 1);
        assert_eq!(Folders::open(&new, [old.clone()]).unwrap().find(&g.id).0.root, old);
        let _ = (fs::remove_dir_all(&old), fs::remove_dir_all(&new));
    }
}
