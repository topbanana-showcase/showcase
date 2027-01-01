//! On-disk layout and retention.
//!
//! <recordings_dir>/
//!   chunks/<yyyy-mm-dd_hh-mm-ss>.mp4   continuous footage in short chunks
//!   chunks/index.json                  chunk registry (file, start, end)
//!   sessions/<id>.json                 one report per game
//!   diagnostics/<date>/...             optional tuning captures

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use windows::Win32::System::Threading::{GetCurrentThread, GetThreadPriority, SetThreadPriority, THREAD_PRIORITY};

use crate::session::{ChunkRef, Session, Stats};
use crate::types::EndKind;

/// Whole or not at all, a power cut included: the new file is on the disk
/// itself (not only in Windows' memory) before it takes the old one's place.
pub fn write_atomic(p: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = p.with_extension("tmp");
    let write = || -> std::io::Result<()> {
        let mut f = fs::File::create(&tmp)?;
        std::io::Write::write_all(&mut f, bytes)?;
        f.sync_all()
    };
    write().with_context(|| format!("write {}", tmp.display()))?;
    once_free(|| fs::rename(&tmp, p)).with_context(|| format!("rename to {}", p.display()))?;
    Ok(())
}

/// Another program (a virus scanner, a backup) can hold a file for a moment:
/// tried again then, for a second.
pub fn once_free<T>(work: impl Fn() -> std::io::Result<T>) -> std::io::Result<T> {
    let start = std::time::Instant::now();
    loop {
        match work() {
            // Access denied, in use, partly locked.
            Err(e) if matches!(e.raw_os_error(), Some(5 | 32 | 33)) && start.elapsed().as_millis() < 1_000 => std::thread::sleep(std::time::Duration::from_millis(50)),
            r => return r,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionSummary {
    pub id: String,
    pub started_ms: i64,
    pub ended_ms: Option<i64>,
    pub mode: Option<String>,
    #[serde(default)]
    pub private: bool,
    /// A bot match (`progress::with_bots`): see `Settings::bot_highlights`.
    #[serde(default)]
    pub bots: bool,
    /// The name set in Settings when it was played, and the one its boards had
    /// (`Session::name_seen`). Home asks when they differ.
    #[serde(default)]
    pub name_set: String,
    #[serde(default)]
    pub name_seen: Option<String>,
    #[serde(default)]
    pub map: Option<String>,
    pub tournament: bool,
    pub result: Option<EndKind>,
    pub matches: usize,
    pub totals: Stats,
    pub footage_deleted: bool,
    pub footage_bytes: u64,
    /// What its footage took before it was made smaller, about.
    #[serde(default)]
    pub was_bytes: Option<u64>,
    /// The player keeps this game (`Session::kept`).
    #[serde(default)]
    pub kept: bool,
    /// Its place among the games that lose their footage when the storage
    /// limit needs room (0: the first), in the order `enforce_cap` takes
    /// them. None: it isn't in line.
    #[serde(default)]
    pub goes: Option<usize>,
    /// It is in a folder used before (`crate::folders`): the storage limit
    /// doesn't count it.
    #[serde(default)]
    pub older: bool,
    /// Its folder, where another game of the list has the same id.
    #[serde(default)]
    pub copy_in: Option<PathBuf>,
    #[serde(default)]
    pub ranked: Option<crate::ranked::Ranked>,
    #[serde(default)]
    pub mic: Option<crate::session::MicInGame>,
    /// Kills and deaths still to come from the recording.
    #[serde(default)]
    pub reading: bool,
    /// Waiting to be read again, or being read again: its numbers stand.
    #[serde(default)]
    pub reading_again: bool,
    /// The parts worth clipping, best first (the home page's Top 3).
    #[serde(default)]
    pub moments: Vec<crate::moments::Moment>,
    /// Those only the montage may use (`moments::listed`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rest: Vec<crate::moments::Moment>,
    #[serde(flatten)]
    pub shown: crate::progress::Shown,
}

/// A map's loading-screen stills and block colour.
#[derive(Debug, Clone, Serialize)]
pub struct MapArt {
    pub images: Vec<PathBuf>,
    pub colour: Option<[u8; 3]>,
}

/// While this file is in the recordings folder, the kill-feed and pop-up
/// pictures are kept after their read.
pub const KEEP_FEED_FILE: &str = "keep-feed-pictures.txt";

/// Held around every load-change-save of a report or of the list of footage
/// files, on whichever thread (the engine, the reader, the window): what one
/// saves is never lost under another's older copy. Methods that hold it call
/// each other. Nothing else is locked while it is held.
static LOCK: parking_lot::ReentrantMutex<()> = parking_lot::const_reentrant_mutex(());

fn lock() -> parking_lot::ReentrantMutexGuard<'static, ()> {
    LOCK.lock()
}

/// What an original is called while its smaller copy takes its place.
const SET_ASIDE: &str = ".was";
/// How long a copy that is done waits for the rest of its game (`shrink`).
const MADE_WAITS_S: u64 = 3 * 86_400;

/// Footage outside any game is kept this long: a new game may still claim it.
pub const BUFFER_MS: i64 = 4 * 60_000;

/// Kept free on the recordings' drive, however high the storage limit is:
/// about two games as they are recorded.
pub const DRIVE_SPARE_BYTES: u64 = 5_000_000_000;
/// With less than this free even so, the next game can't be recorded: games
/// not read yet lose their footage too.
pub const DRIVE_FULL_BYTES: u64 = 2_000_000_000;

/// Bytes free for this program on this folder's drive.
pub fn free_in(dir: &Path) -> Result<u64> {
    let mut free = 0u64;
    unsafe { windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(&windows::core::HSTRING::from(dir.as_os_str()), Some(&mut free), None, None)? };
    Ok(free)
}

/// The footage there may be: the storage limit, or what the drive has room
/// for when that is less.
fn room(cap_bytes: u64, footage: u64, free: u64) -> u64 {
    cap_bytes.min((footage + free).saturating_sub(DRIVE_SPARE_BYTES))
}

/// When a game may lose its footage to the storage limit, in the order it
/// happens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Goes {
    /// As soon as room is needed.
    Now,
    /// Once it has been read, or before that when the drive is full.
    OnceRead,
    /// Once another game has been finished: the newest one always stays.
    OnceNotNewest,
}

/// Which games lose their footage to the storage limit, first to last: the
/// oldest first, those not read yet after the others. Never a kept game, one
/// being recorded, one in use, one a saved montage is still to be made of
/// (`held`), or one whose footage a report that can't be read may need too.
/// The one place that decides it, for `enforce_cap` and for what the games page says goes next.
fn in_line<'a>(reports: &'a [Session], hurt: &[Hurt], held: &std::collections::HashSet<String>, in_use: &[&str]) -> Vec<(Goes, &'a Session)> {
    let with_footage = || reports.iter().filter(|s| s.ended_ms.is_some() && !s.footage_deleted && !s.chunks.is_empty());
    let newest = with_footage().map(|s| s.started_ms).max();
    let mut line: Vec<_> = with_footage()
        .filter(|s| !s.kept && !in_use.contains(&s.id.as_str()) && !s.chunks.iter().any(|c| held.contains(&c.file) || hurt.iter().any(|h| h.needs(c))))
        .map(|s| {
            let when = if Some(s.started_ms) == newest {
                Goes::OnceNotNewest
            } else if crate::postmatch::pending(s) {
                Goes::OnceRead
            } else {
                Goes::Now
            };
            (when, s)
        })
        .collect();
    line.sort_by_key(|(when, s)| (*when, s.started_ms));
    line
}

/// Whether "Clear older videos" may take this game's: it's over, read and not kept.
fn clears(s: &Session) -> bool {
    s.ended_ms.is_some() && !s.footage_deleted && !s.chunks.is_empty() && !s.kept && !crate::postmatch::pending(s) && !crate::postmatch::reading_rounds(s)
}

/// A game's report is about footage from this long before the time in its
/// name, until this long after: far more than any game takes.
const HURT_BEFORE_MS: i64 = 10 * 60_000;
const HURT_AFTER_MS: i64 = 6 * 3_600_000;

/// A report that can't be read (damaged, or saved by a newer version): what
/// is known of the footage it needs.
struct Hurt {
    id: String,
    /// What is left of its text: the footage files it names are its own.
    text: String,
    /// Around when it was played. The list of files may be what is damaged.
    span: (i64, i64),
}

impl Hurt {
    /// None when nothing says when it was played.
    fn new(id: String, bytes: &[u8]) -> Option<Self> {
        let at = chrono::NaiveDateTime::parse_from_str(&id, "%Y-%m-%d_%H-%M-%S").ok()?.and_local_timezone(chrono::Local).earliest()?.timestamp_millis();
        Some(Self { id, text: String::from_utf8_lossy(bytes).into_owned(), span: (at - HURT_BEFORE_MS, at + HURT_AFTER_MS) })
    }
    fn at(&self, from: i64, to: i64) -> bool {
        to >= self.span.0 && from <= self.span.1
    }
    /// Whether this file may be its footage: when in doubt, yes.
    fn needs(&self, c: &ChunkRef) -> bool {
        self.at(c.start_ms, c.end_ms) || self.text.contains(&c.file)
    }
}

/// Does this for each, a few at once (one after the other, hundreds of games
/// take long), and gives the answers in the order asked. The threads that help
/// are as important as the one that asks: a job in the background stays one.
pub(crate) fn at_once<T: Send, R: Send>(all: Vec<T>, each: impl Fn(T) -> R + Sync) -> Vec<R> {
    // A third of the PC's threads, four at most, as the after-game read.
    let n = (std::thread::available_parallelism().map_or(1, |n| n.get()) / 3).clamp(1, 4).min(all.len());
    let todo = parking_lot::Mutex::new(all.into_iter().enumerate());
    let priority = unsafe { GetThreadPriority(GetCurrentThread()) };
    let work = || {
        let mut mine = Vec::new();
        loop {
            // Let go before the work on it starts.
            let next = todo.lock().next();
            let Some((i, x)) = next else { return mine };
            mine.push((i, each(x)));
        }
    };
    let mut done = std::thread::scope(|scope| {
        let others: Vec<_> = (1..n)
            .map(|_| {
                scope.spawn(|| {
                    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY(priority)) };
                    work()
                })
            })
            .collect();
        let mut done = work();
        for t in others {
            done.extend(t.join().unwrap_or_else(|why| std::panic::resume_unwind(why)));
        }
        done
    });
    done.sort_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, r)| r).collect()
}

fn read_report(file: &PathBuf) -> Result<Session> {
    // Another program (a virus scanner, a backup) can hold it for a moment: the game was gone meanwhile.
    let mut s: Session = serde_json::from_slice(&once_free(|| fs::read(file))?)?;
    // Right wherever it is shown; the file itself waits for its next change.
    s.number_rounds();
    Ok(s)
}

/// Whether a file or folder has a name the app gives: when it was made.
pub fn dated(name: &str) -> bool {
    name.get(..19).is_some_and(|t| chrono::NaiveDateTime::parse_from_str(t, "%Y-%m-%d_%H-%M-%S").is_ok())
}

/// A file in the list of footage.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Listed {
    #[serde(flatten)]
    chunk: ChunkRef,
    /// A report had it, and the app hasn't let go of it since. With no such
    /// report there now, that one went missing outside the app (a folder
    /// copied halfway, say): the file stays.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    used: bool,
}

pub struct Store {
    pub root: PathBuf,
}

impl Store {
    pub fn new(root: &Path) -> Result<Self> {
        let s = Self { root: root.to_path_buf() };
        fs::create_dir_all(s.chunks_dir())?;
        fs::create_dir_all(s.sessions_dir())?;
        Ok(s)
    }
    pub fn chunks_dir(&self) -> PathBuf {
        self.root.join("chunks")
    }
    pub fn sessions_dir(&self) -> PathBuf {
        self.root.join("sessions")
    }
    pub fn diagnostics_dir(&self) -> PathBuf {
        self.root.join("diagnostics")
    }
    /// Always in the folder, whatever a report says.
    pub fn chunk_path(&self, file: &str) -> PathBuf {
        self.chunks_dir().join(Path::new(file).file_name().unwrap_or_default())
    }
    /// A chunk's separate sound tracks that exist (game, other, mic).
    pub fn chunk_tracks(&self, file: &str) -> Vec<(crate::tracks::Track, PathBuf)> {
        crate::tracks::SIDE.iter().map(|&t| (t, self.chunk_path(&crate::tracks::side_file(file, t)))).filter(|(_, p)| p.exists()).collect()
    }
    /// Deletes a chunk and its separate sound tracks. True once the video is gone.
    fn remove_chunk(&self, file: &str) -> bool {
        for (_, p) in self.chunk_tracks(file) {
            let _ = fs::remove_file(p);
        }
        fs::remove_file(self.chunk_path(file)).is_ok() || !self.chunk_path(file).exists()
    }
    /// Loading-screen stills, one folder per map (kept when footage goes).
    pub fn maps_dir(&self) -> PathBuf {
        self.root.join("maps")
    }
    /// Map name -> its loading-screen stills (newest last) and colour.
    pub fn map_art(&self) -> std::collections::BTreeMap<String, MapArt> {
        let mut out = std::collections::BTreeMap::new();
        let Ok(rd) = fs::read_dir(self.maps_dir()) else { return out };
        for d in rd.flatten().filter(|e| e.path().is_dir()) {
            let mut files: Vec<PathBuf> = fs::read_dir(d.path()).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "jpg")).collect();
            files.sort();
            let colour = fs::read_to_string(d.path().join("colour.json")).ok().and_then(|t| serde_json::from_str(&t).ok());
            if !files.is_empty() {
                out.insert(d.file_name().to_string_lossy().to_string(), MapArt { images: files, colour });
            }
        }
        out
    }

    // ------------------------------------------------------------ chunks

    pub fn load_chunks(&self) -> Vec<ChunkRef> {
        self.chunk_index().unwrap_or_default().into_iter().map(|l| l.chunk).collect()
    }

    /// The same, to change and save again. An error while the list is there
    /// but another program holds it: what it had would be lost.
    fn chunk_index(&self) -> Result<Vec<Listed>> {
        let p = self.chunks_dir().join("index.json");
        let mut v: Vec<Listed> = match once_free(|| fs::read(&p)) {
            Ok(b) => serde_json::from_slice(&b).unwrap_or_default(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e).with_context(|| format!("read {}", p.display())),
        };
        v.retain(|l| self.chunk_path(&l.chunk.file).exists());
        v.sort_by_key(|l| l.chunk.start_ms);
        Ok(v)
    }

    fn save_chunks(&self, v: &[Listed]) -> Result<()> {
        write_atomic(&self.chunks_dir().join("index.json"), serde_json::to_string(v)?.as_bytes())
    }

    /// The app is about to take this report away: its footage may go, unless
    /// another one lists it. By its text, so one that can't be read counts too.
    fn release(&self, id: &str) -> Result<()> {
        let bytes = match once_free(|| fs::read(self.session_path(id))) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            // Taken away unread, its videos stayed for good, as those of a game that went missing.
            Err(e) => return Err(e).context("read the report"),
        };
        let text = String::from_utf8_lossy(&bytes);
        // A damaged one can have lost every name: then by the time. What another
        // report has is marked again before anything goes.
        let nameless = !text.contains(".mp4") && serde_json::from_slice::<Session>(&bytes).is_err();
        let hurt = nameless.then(|| Hurt::new(id.to_string(), &bytes)).flatten();
        let mut index = self.chunk_index()?;
        let its = index.iter_mut().filter(|l| l.used && (text.contains(&l.chunk.file) || hurt.as_ref().is_some_and(|h| h.needs(&l.chunk))));
        if its.map(|l| l.used = false).count() > 0 {
            self.save_chunks(&index)?;
        }
        Ok(())
    }

    pub fn add_chunk(&self, c: ChunkRef) -> Result<()> {
        let _lock = lock();
        let mut v = self.chunk_index()?;
        v.retain(|x| x.chunk.file != c.file);
        v.push(Listed { chunk: c, used: false });
        v.sort_by_key(|l| l.chunk.start_ms);
        self.save_chunks(&v)
    }

    /// Finished files newer than every one listed: the app or the PC stopped
    /// just before they were. They go on the list, so their game has them, or
    /// they go with what no game needs. With nothing listed yet, a player's very
    /// first file: only what the game the app stopped in would have. How many.
    pub fn list_left_out(&self) -> Result<usize> {
        let _lock = lock();
        let mut v = self.chunk_index()?;
        let before = v.iter().map(|l| l.chunk.clone()).max_by_key(|c| c.end_ms);
        let last = before.as_ref().map(|c| c.end_ms);
        let cut: Vec<_> = if last.is_some() { Vec::new() } else { self.list_sessions().iter().filter(|s| s.ended_ms.is_none() && s.chunks.is_empty()).map(Session::footage_window).collect() };
        if last.is_none() && cut.is_empty() {
            return Ok(0);
        }
        let known = v.len();
        for e in fs::read_dir(self.chunks_dir())?.flatten() {
            let file = e.file_name().to_string_lossy().to_string();
            if !file.ends_with(".mp4") || !dated(&file) || v.iter().any(|l| l.chunk.file == file) {
                continue;
            }
            // It is saved as its last picture is in.
            let Some(end) = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64) else { continue };
            // By Windows' clock, which can be a second or two off the app's: it
            // goes right on from the last one listed.
            let follows = |start: i64| match last {
                Some(last) => end > last && start > last - 5_000,
                None => cut.iter().any(|(a, b)| end >= *a && start <= *b),
            };
            if last.is_none_or(|last| end > last) && let Some(long) = crate::clip::length_ms(&e.path()) && follows(end - long) {
                let start = last.filter(|last| end - long < last + 5_000).unwrap_or(end - long);
                let end = start + long;
                log::info!("{file} was finished but not listed: it is now");
                // Its sound was recorded as the one's before it; with none, it may
                // hold anything the PC played.
                let apart = !self.chunk_tracks(&file).is_empty();
                v.push(Listed { chunk: ChunkRef { whole_sound: before.as_ref().is_none_or(|b| b.whole_sound) && !apart, voice_only: before.as_ref().is_some_and(|b| b.voice_only) && apart, ..ChunkRef::new(file, start, end) }, used: false });
            }
        }
        if v.len() > known {
            v.sort_by_key(|l| l.chunk.start_ms);
            self.save_chunks(&v)?;
        }
        Ok(v.len() - known)
    }

    // ---------------------------------------------------------- sessions

    pub fn session_path(&self, id: &str) -> PathBuf {
        self.sessions_dir().join(format!("{}.json", sanitize_id(id)))
    }

    pub fn save_session(&self, s: &Session) -> Result<()> {
        let _lock = lock();
        write_atomic(&self.session_path(&s.id), serde_json::to_string_pretty(s)?.as_bytes())
    }

    /// Changes a report as it is on disk now, and saves it. Work that takes a
    /// while is done first, on a copy, and only its outcome put in here, so
    /// what the player or another part of the app changed meanwhile stands. A
    /// report deleted meanwhile stays deleted (an error, as when `change`
    /// gives one: nothing is saved).
    pub fn edit<T>(&self, id: &str, change: impl FnOnce(&mut Session) -> Result<T>) -> Result<(Session, T)> {
        let _lock = lock();
        let mut s = self.load_session(id)?;
        let out = change(&mut s)?;
        self.save_session(&s)?;
        Ok((s, out))
    }

    /// Keeps a report whose place a new read of its recording is about to
    /// take, in backups/read-again.
    pub fn back_up(&self, s: &Session) -> Result<()> {
        let dir = self.root.join("backups").join("read-again");
        fs::create_dir_all(&dir)?;
        let old = Session { read_again: false, ..s.clone() };
        let name = format!("{}_{}.json", sanitize_id(&s.id), chrono::Local::now().format("%Y-%m-%d_%H-%M-%S"));
        write_atomic(&dir.join(name), serde_json::to_string_pretty(&old)?.as_bytes())
    }

    pub fn load_session(&self, id: &str) -> Result<Session> {
        read_report(&self.session_path(id))
    }

    pub fn list_sessions(&self) -> Vec<Session> {
        self.reports().0
    }

    /// Every report, newest first, those that can't be read, and the names of
    /// those of which nothing at all is known.
    fn reports(&self) -> (Vec<Session>, Vec<Hurt>, Vec<String>) {
        let (mut out, mut hurt, mut unreadable) = (Vec::new(), Vec::new(), Vec::new());
        match fs::read_dir(self.sessions_dir()) {
            Ok(rd) => {
                let files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
                for (p, read) in files.iter().zip(at_once(files.iter().collect(), read_report)) {
                    match read {
                        Ok(s) => out.push(s),
                        // Deleted since the folder was listed.
                        Err(_) if !p.exists() => {}
                        Err(e) => {
                            log::warn!("report {}: {e:#}", p.display());
                            let id = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                            match fs::read(p).ok().and_then(|b| Hurt::new(id.clone(), &b)) {
                                Some(h) => hurt.push(h),
                                None => unreadable.push(id),
                            }
                        }
                    }
                }
            }
            Err(e) => {
                log::warn!("reports folder: {e}");
                unreadable.push("the reports folder".into());
            }
        }
        out.sort_by_key(|s| std::cmp::Reverse(s.started_ms));
        (out, hurt, unreadable)
    }

    /// Every report, to decide what no game needs any more, and those that
    /// can't be read: the footage they may need stays. An error while nothing
    /// is known of one, not even when it was played.
    fn all_reports(&self) -> Result<(Vec<Session>, Vec<Hurt>)> {
        let (reports, hurt, unreadable) = self.reports();
        anyhow::ensure!(unreadable.is_empty(), "The report of {} can't be read. No recordings are deleted until it is repaired or removed.", unreadable.join(", "));
        Ok((reports, hurt))
    }

    /// What to tell the player about reports that can't be read.
    pub fn report_problem(&self) -> Option<String> {
        match self.all_reports() {
            Ok((reports, hurt)) if hurt.is_empty() => {
                let has: std::collections::HashSet<&str> = reports.iter().flat_map(|s| s.chunks.iter().map(|c| c.file.as_str())).collect();
                let index = self.chunk_index().unwrap_or_default();
                let left: Vec<u64> = index.iter().filter(|l| l.used && !has.contains(l.chunk.file.as_str())).map(|l| fs::metadata(self.chunk_path(&l.chunk.file)).map_or(0, |m| m.len())).collect();
                (!left.is_empty()).then(|| format!("{:.1} GB of video belongs to games whose reports are missing from the sessions folder. It is kept: put the reports back, or delete the video from the chunks folder yourself.", left.iter().sum::<u64>() as f64 / 1e9))
            }
            Ok((_, hurt)) => Some(format!("The report of {} can't be read. The recordings from around then are kept until it is repaired or removed.", hurt.iter().map(|h| h.id.as_str()).collect::<Vec<_>>().join(", "))),
            Err(why) => Some(format!("{why:#}")),
        }
    }

    /// The games whose reports can't be read, by their files' names.
    pub fn damaged(&self) -> Vec<String> {
        let (_, hurt, unreadable) = self.reports();
        let mut ids: Vec<String> = hurt.into_iter().map(|h| h.id).chain(unreadable).filter(|id| self.session_path(id).is_file()).collect();
        ids.sort();
        ids
    }

    /// The player gives up on a report that can't be read: what is left of it
    /// goes, and its footage as any that no game needs.
    pub fn remove_damaged(&self, id: &str) -> Result<()> {
        let _lock = lock();
        let bytes = once_free(|| fs::read(self.session_path(id)))?;
        anyhow::ensure!(serde_json::from_slice::<Session>(&bytes).is_err(), "This report can be read again, so it stays.");
        self.delete_session(id)
    }

    pub fn summaries(&self) -> Vec<SessionSummary> {
        let (all, hurt, _) = self.reports();
        let line: Vec<String> = in_line(&all, &hurt, &self.held(), &[]).into_iter().map(|(_, s)| s.id.clone()).collect();
        at_once(all, |s| SessionSummary { goes: line.iter().position(|id| *id == s.id), ..self.summary(s) })
    }

    pub fn summary(&self, s: Session) -> SessionSummary {
        let footage_bytes = self.bytes_of(&s);
        let was_bytes = crate::shrink::was_bytes(self, &s);
        let reading = crate::postmatch::reading_rounds(&s);
        let reading_again = crate::postmatch::reading_again(&s);
        let (moments, rest) = crate::moments::listed(self.moments(&s));
        let shown = crate::progress::shown(&s);
        let bots = crate::progress::with_bots(&s);
        let name_seen = s.name_seen();
        let totals = s.clone().by_the_board().totals;
        SessionSummary {
            id: s.id,
            started_ms: s.started_ms,
            ended_ms: s.ended_ms,
            mode: s.mode,
            private: s.private,
            bots,
            name_set: s.player_name,
            name_seen,
            map: s.map,
            tournament: s.tournament,
            result: s.result,
            matches: s.matches.len(),
            totals,
            footage_deleted: s.footage_deleted,
            footage_bytes,
            was_bytes,
            kept: s.kept,
            goes: None,
            older: false,
            copy_in: None,
            ranked: s.ranked,
            mic: s.mic,
            reading,
            reading_again,
            moments,
            rest,
            shown,
        }
    }

    /// The best moments of a finished game. Its footage only decides which of
    /// them can still be watched.
    pub fn moments(&self, s: &Session) -> Vec<crate::moments::Moment> {
        if crate::postmatch::reading_rounds(s) {
            return Vec::new();
        }
        let footage: Vec<(i64, i64)> = s.chunks.iter().filter(|c| self.chunk_path(&c.file).exists()).map(|c| (c.start_ms, c.end_ms)).collect();
        crate::moments::find(s, &footage)
    }

    /// Attach every registered chunk overlapping the session's footage window.
    /// Returns true if anything changed.
    pub fn attach_chunks(&self, s: &mut Session) -> bool {
        if s.footage_deleted {
            return false;
        }
        let (a, b) = s.footage_window();
        let mut changed = false;
        for c in self.load_chunks() {
            if c.end_ms >= a && c.start_ms <= b && !s.chunks.iter().any(|x| x.file == c.file) {
                s.chunks.push(c);
                changed = true;
            }
        }
        s.chunks.sort_by_key(|c| c.start_ms);
        changed
    }

    /// Times the app was running, as merged [start, end] spans. Ranked healing
    /// uses it to prove no game was missed between two ranked games.
    pub fn coverage(&self) -> Vec<(i64, i64)> {
        self.saved("coverage.json").unwrap_or_default()
    }

    /// A list saved in the folder; none was yet: empty. An error while it can't
    /// be read: what it holds would be lost if it was saved again.
    fn saved<T: serde::de::DeserializeOwned>(&self, name: &str) -> Result<Vec<T>> {
        let p = self.root.join(name);
        let bytes = match once_free(|| fs::read(&p)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            r => r.with_context(|| format!("read {}", p.display()))?,
        };
        serde_json::from_slice(&bytes).or_else(|e| {
            log::warn!("{name} is damaged, so it was set aside: {e}");
            fs::rename(&p, p.with_extension("damaged"))?;
            Ok(Vec::new())
        })
    }
    /// Extend the current coverage span to `now` (or start a new one).
    pub fn mark_coverage(&self, now: i64) {
        let Ok(mut v) = self.saved::<(i64, i64)>("coverage.json") else { return };
        match v.last_mut() {
            Some(last) if now - last.1 <= crate::ranked::COVERAGE_SLACK_MS && now >= last.0 => last.1 = now,
            _ => v.push((now, now)),
        }
        v.retain(|s| now - s.1 < 90 * 86_400_000);
        if let Ok(b) = serde_json::to_vec(&v) {
            let _ = write_atomic(&self.root.join("coverage.json"), &b);
        }
    }
    /// Ranked history (outlives reports and footage), refreshed from the reports.
    pub fn ranked_history(&self) -> Vec<crate::ranked::HistoryEntry> {
        let _lock = lock();
        let read = self.saved("ranked_history.json");
        let known = read.is_ok();
        let saved = read.unwrap_or_default();
        let merged = crate::ranked::merge_history(saved.clone(), &self.list_sessions());
        if known && merged != saved && !merged.is_empty() {
            if let Ok(b) = serde_json::to_vec_pretty(&merged) {
                let _ = write_atomic(&self.root.join("ranked_history.json"), &b);
            }
        }
        merged
    }
    /// The same as it was saved last.
    pub fn saved_ranked(&self) -> Vec<crate::ranked::HistoryEntry> {
        self.saved("ranked_history.json").unwrap_or_default()
    }

    /// Menu rank-score readings (time, RS within division).
    pub fn menu_rs(&self) -> Vec<(i64, i32)> {
        self.saved("menu_rs.json").unwrap_or_default()
    }
    pub fn add_menu_rs(&self, t: i64, within: i32) {
        let Ok(mut v) = self.saved::<(i64, i32)>("menu_rs.json") else { return };
        v.push((t, within));
        v.retain(|x| t - x.0 < 180 * 86_400_000);
        if let Ok(b) = serde_json::to_vec(&v) {
            let _ = write_atomic(&self.root.join("menu_rs.json"), &b);
        }
    }

    /// Cross-check ranked games and save any that changed.
    pub fn heal_ranked(&self) -> Vec<String> {
        let _lock = lock();
        let mut all = self.list_sessions();
        let before: Vec<Option<crate::ranked::Ranked>> = all.iter().map(|s| s.ranked.clone()).collect();
        crate::ranked::apply_menu_readings(&mut all, &self.menu_rs());
        let menu_changed: Vec<String> = all.iter().zip(&before).filter(|(s, b)| s.ranked != **b).map(|(s, _)| s.id.clone()).collect();
        let mut changed = crate::ranked::heal(&mut all, &self.coverage());
        changed.extend(menu_changed);
        changed.sort();
        changed.dedup();
        for s in all.iter().filter(|s| changed.contains(&s.id)) {
            let _ = self.save_session(s);
        }
        let _ = self.ranked_history();
        changed
    }

    /// Self-healing for saved reports, run at startup and after each save:
    /// * the practice range, and a recording with nothing in it, are set aside;
    /// * a "game" that was only the previous game's results screens is folded
    ///   back into it, and the rest of a game split off by a misread result is
    ///   joined back on (the extra file moved to backups/echoes);
    /// * reports saved by an older version get their record and totals brought
    ///   up to date (the original copied to backups/logic-v<N> first). Their
    ///   rounds stay as they were read;
    /// * highlights without a name of their own get one.
    /// Only what a report's recording says can tell the first two, so it is
    /// read first (`session::not_read_yet`).
    /// Returns the ids of reports that changed or went.
    pub fn upgrade_sessions(&self) -> Vec<String> {
        use crate::session::{absorb_echo, is_continuation, is_empty_game, is_practice_range, is_results_echo, merge_continuation, LOGIC_VERSION};
        let _lock = lock();
        let mut all = self.list_sessions();
        all.sort_by_key(|s| s.started_ms);
        let mut changed: Vec<String> = Vec::new();
        let mut echoes: Vec<String> = Vec::new();
        let mut joined: Vec<(String, i64)> = Vec::new();
        let mut last_kept: Option<usize> = None;
        for i in 0..all.len() {
            if (is_empty_game(&all[i]) || is_practice_range(&all[i])) && !all[i].kept {
                log::info!("report {} had nothing in it{}: set aside", all[i].id, if is_practice_range(&all[i]) { " (the practice range)" } else { "" });
                echoes.push(all[i].id.clone());
                continue;
            }
            if let Some(k) = last_kept {
                if is_results_echo(&all[k], &all[i]) {
                    let echo = all[i].clone();
                    absorb_echo(&mut all[k], &echo);
                    log::info!("report {} was the results screens of {}: folded in", echo.id, all[k].id);
                    echoes.push(echo.id);
                    changed.push(all[k].id.clone());
                    all[k].logic = 0;
                    continue;
                }
                if is_continuation(&all[k], &all[i]) {
                    let rest = all[i].clone();
                    merge_continuation(&mut all[k], &rest);
                    log::info!("report {} was the rest of {} (split by a misread result): joined", rest.id, all[k].id);
                    echoes.push(rest.id);
                    changed.push(all[k].id.clone());
                    joined.push((all[k].id.clone(), rest.started_ms));
                    all[k].logic = 0;
                    continue;
                }
            }
            last_kept = Some(i);
        }
        for id in &echoes {
            let dir = self.root.join("backups").join("echoes");
            if fs::create_dir_all(&dir).is_ok() && self.release(id).is_ok() && fs::rename(self.session_path(id), dir.join(format!("{}.json", sanitize_id(id)))).is_err() {
                log::warn!("couldn't move {id} to backups");
            }
        }
        for s in all.iter_mut().filter(|s| !echoes.contains(&s.id) && s.ended_ms.is_some() && s.logic < LOGIC_VERSION) {
            let dir = self.root.join("backups").join(format!("logic-v{}", s.logic));
            let backup = dir.join(format!("{}.json", sanitize_id(&s.id)));
            if !backup.exists() {
                let _ = fs::create_dir_all(&dir);
                let _ = fs::copy(self.session_path(&s.id), &backup);
            }
            let seams: Vec<i64> = joined.iter().filter(|(id, _)| *id == s.id).map(|(_, t)| *t).collect();
            s.bring_up_to_date(&seams);
            changed.push(s.id.clone());
        }
        // Every highlight has its own name, for good.
        let mut games: Vec<_> = all.iter_mut().filter(|s| !echoes.contains(&s.id) && s.ended_ms.is_some()).map(|s| (self.moments(s), s)).map(|(m, s)| (s, m)).collect();
        changed.extend(crate::moments::give_names(&mut games));
        changed.sort();
        changed.dedup();
        for s in all.iter().filter(|s| changed.contains(&s.id)) {
            if let Err(e) = self.save_session(s) {
                log::warn!("saving rebuilt report {}: {e:#}", s.id);
            }
        }
        changed.extend(echoes);
        changed
    }

    /// Smaller copies take the places of the originals, and every report that
    /// lists one says so: all of them, or none if anything goes wrong or the
    /// app is stopped in the middle (`undo_swap`). Only if those reports all
    /// may lose the originals, and no report that can't be read and no saved
    /// montage still to be made may need one;
    /// false: nothing done.
    pub fn swap_footage(&self, copies: &[crate::shrink::Copy], may: &dyn Fn(&Session) -> bool) -> Result<bool> {
        let _lock = lock();
        self.undo_swap()?;
        let copy = |file: &str| copies.iter().find(|c| c.file == file);
        let (all, hurt) = self.all_reports()?;
        let held = self.held();
        let mut listing: Vec<Session> = all.into_iter().filter(|s| s.chunks.iter().any(|c| copy(&c.file).is_some())).collect();
        // A game may have been deleted meanwhile.
        let there = |c: &crate::shrink::Copy| self.chunk_path(&c.file).exists() && listing.iter().any(|s| s.chunks.iter().any(|x| x.file == c.file));
        let needed = |s: &Session| s.chunks.iter().any(|c| copy(&c.file).is_some() && hurt.iter().any(|h| h.needs(c)));
        if copies.is_empty() || !copies.iter().all(there) || !listing.iter().all(may) || listing.iter().any(needed) || copies.iter().any(|c| held.contains(&c.file)) {
            return Ok(false);
        }
        // Which files' reports are about to say something new.
        let fresh: Vec<&str> = copies.iter().filter(|c| listing.iter().any(|s| s.chunks.iter().any(|x| x.file == c.file && x.shrunk.is_none()))).map(|c| c.file.as_str()).collect();
        write_atomic(&self.swap_note(), serde_json::to_string(&fresh)?.as_bytes())?;
        let res = (|| -> Result<()> {
            for c in copies {
                let Some(new) = &c.new else { continue };
                let path = self.chunk_path(&c.file);
                once_free(|| fs::rename(&path, self.original(&c.file))).with_context(|| format!("set {} aside", path.display()))?;
                once_free(|| fs::rename(new, &path)).with_context(|| format!("replace {}", path.display()))?;
            }
            for s in &mut listing {
                s.chunks.iter_mut().filter(|c| c.shrunk.is_none()).for_each(|c| c.shrunk = copy(&c.file).map(|n| n.bits));
                self.save_session(s)?;
            }
            // From here on the copies stand.
            Ok(once_free(|| fs::remove_file(self.swap_note()))?)
        })();
        if let Err(e) = res {
            self.undo_swap().context("the originals come back at the next start")?;
            return Err(e);
        }
        for c in copies {
            let _ = fs::remove_file(self.original(&c.file));
        }
        Ok(true)
    }

    /// The parts of its pieces that a game's saved highlights play in take the pieces'
    /// places (`shorter`): in the report and on the disk. False, and nothing is done: the
    /// report isn't as it was any more, or something else may need a piece.
    /// Stopped anywhere in between, the report still has files that are all there: the new
    /// ones are listed first, unused, and the old ones go last.
    pub fn shorten(&self, was: &Session, new: &[crate::shorter::Shorter]) -> Result<bool> {
        let _lock = lock();
        let (all, hurt) = self.all_reports()?;
        let held = self.held();
        let Some(mut s) = all.iter().find(|s| s.id == was.id).cloned() else { return Ok(false) };
        let of = |file: &str| new.iter().find(|n| n.old == file);
        let theirs = |c: &ChunkRef| all.iter().any(|o| o.id != s.id && o.chunks.iter().any(|x| x.file == c.file)) || held.contains(&c.file) || hurt.iter().any(|h| h.needs(c));
        if new.is_empty() || serde_json::to_value(&s)? != serde_json::to_value(was)? || !new.iter().all(|n| s.chunks.iter().any(|c| c.file == n.old)) || s.chunks.iter().any(|c| of(&c.file).is_some() && theirs(c)) {
            return Ok(false);
        }
        // Nothing of the old goes unless all of the new is there, its sounds too.
        for n in new {
            let all = 1 + self.chunk_tracks(&n.old).len();
            for p in &n.parts {
                ensure!(crate::shorter::places(self, &p.file).len() == all && self.chunk_path(&crate::shorter::not_yet(&p.file)).exists(), "{} is not whole", p.file);
            }
        }
        let mut index = self.chunk_index()?;
        index.iter_mut().filter(|l| of(&l.chunk.file).is_some()).for_each(|l| l.used = false);
        index.extend(new.iter().flat_map(|n| &n.parts).map(|c| Listed { chunk: c.clone(), used: false }));
        let res = (|| -> Result<()> {
            self.save_chunks(&index)?;
            for (from, to) in new.iter().flat_map(|n| &n.parts).flat_map(|c| crate::shorter::places(self, &c.file)) {
                once_free(|| fs::rename(&from, &to)).with_context(|| format!("put {} in place", to.display()))?;
            }
            s.chunks = s.chunks.iter().flat_map(|c| of(&c.file).map_or_else(|| vec![c.clone()], |n| n.parts.clone())).collect();
            self.save_session(&s)
        })();
        // The old ones go, or the new ones if the report couldn't be saved. What is open
        // somewhere goes with the next prune.
        let any = new.iter().flat_map(|n| n.parts.iter().map(|c| c.file.clone()).chain([n.old.clone()])).collect();
        if let Err(e) = self.prune(crate::clock::now_ms(), None, BUFFER_MS, Some(&any)) {
            log::warn!("video of {}: {e:#}", was.id);
        }
        res.map(|_| true)
    }

    /// Every report, or an error while one of them can't be read.
    pub(crate) fn whole_reports(&self) -> Result<Vec<Session>> {
        let (reports, hurt) = self.all_reports()?;
        anyhow::ensure!(hurt.is_empty(), "a report can't be read");
        Ok(reports)
    }

    /// Nobody else changes or deletes a report while this is held.
    pub(crate) fn hold(&self) -> parking_lot::ReentrantMutexGuard<'static, ()> {
        lock()
    }

    /// There while copies take the originals' places: the files whose reports
    /// say so only once it's done.
    fn swap_note(&self) -> PathBuf {
        self.root.join("swap.json")
    }

    /// An original set aside while its copy takes its place.
    fn original(&self, file: &str) -> PathBuf {
        self.chunk_path(&format!("{file}{SET_ASIDE}"))
    }

    /// Puts the originals back where a swap was stopped in the middle.
    pub fn undo_swap(&self) -> Result<()> {
        let _lock = lock();
        let note = self.swap_note();
        if !note.exists() {
            return Ok(());
        }
        let fresh: Vec<String> = serde_json::from_slice(&once_free(|| fs::read(&note))?)?;
        for s in self.reports().0 {
            if s.chunks.iter().any(|c| c.shrunk.is_some() && fresh.contains(&c.file)) {
                self.edit(&s.id, |s| Ok(s.chunks.iter_mut().filter(|c| fresh.contains(&c.file)).for_each(|c| c.shrunk = None)))?;
            }
        }
        for e in fs::read_dir(self.chunks_dir())?.flatten() {
            if let Some(file) = e.file_name().to_string_lossy().strip_suffix(SET_ASIDE) {
                once_free(|| fs::rename(e.path(), self.chunk_path(file))).with_context(|| format!("put {file} back"))?;
            }
        }
        log::warn!("shrink: stopped while the copies took their places, so the originals are back");
        Ok(once_free(|| fs::remove_file(&note))?)
    }

    /// Remove a report file only (footage is left to retention).
    pub fn delete_session_file(&self, id: &str) -> Result<()> {
        let _lock = lock();
        let p = self.session_path(id);
        if p.exists() {
            self.release(id)?;
            once_free(|| fs::remove_file(&p))?;
        }
        Ok(())
    }

    /// Full-size stills of a game's results screens, `<ms>.jpg`, kept only
    /// until they've been read after the match.
    pub fn stills_dir(&self, session_id: &str) -> PathBuf {
        self.root.join("stills").join(sanitize_id(session_id))
    }

    /// The stills taken in [from, to], oldest first.
    pub fn stills_in(&self, id: &str, from: i64, to: i64) -> Vec<(i64, PathBuf)> {
        stills_in_dir(&self.stills_dir(id), from, to)
    }

    /// Stills set aside after reading (dev mode, FT_KEEP_STILLS), for
    /// comparing the reading from stills against the video.
    pub fn kept_stills(&self, id: &str) -> Vec<(i64, PathBuf)> {
        stills_in_dir(&self.root.join("stills-kept").join(sanitize_id(id)), i64::MIN, i64::MAX)
    }

    /// Done with a game's stills: deleted, or set aside when `keep`.
    pub fn remove_stills_or_keep(&self, id: &str, keep: bool) {
        // Nothing (left) to set aside: keep what an earlier pass kept.
        if !self.stills_dir(id).exists() {
            return;
        }
        if keep {
            let to = self.root.join("stills-kept").join(sanitize_id(id));
            let _ = fs::remove_dir_all(&to);
            if fs::create_dir_all(self.root.join("stills-kept")).is_ok() && fs::rename(self.stills_dir(id), &to).is_ok() {
                let _ = fs::remove_file(to.join("until"));
                return;
            }
        }
        let _ = fs::remove_dir_all(self.stills_dir(id));
    }
}

fn stills_in_dir(dir: &Path, from: i64, to: i64) -> Vec<(i64, PathBuf)> {
    {
        let Ok(rd) = fs::read_dir(dir) else { return Vec::new() };
        let mut out: Vec<(i64, PathBuf)> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "jpg"))
            .filter_map(|p| Some((p.file_stem()?.to_str()?.parse::<i64>().ok()?, p)))
            .filter(|(t, _)| (from..=to).contains(t))
            .collect();
        out.sort();
        out
    }
}

impl Store {
    pub fn remove_stills(&self, id: &str) {
        self.remove_stills_or_keep(id, std::env::var_os("FT_KEEP_STILLS").is_some());
    }

    /// Notes until when a game's stills are being taken (a file in its
    /// folder, so a crash leaves nothing stuck: the time just passes).
    pub fn set_stills_until(&self, id: &str, until: i64) {
        let d = self.stills_dir(id);
        if fs::create_dir_all(&d).is_ok() {
            let _ = fs::write(d.join("until"), until.to_string());
        }
    }

    /// Are this game's stills still being taken? Reading them waits till then.
    pub fn stills_taking(&self, id: &str, now: i64) -> bool {
        fs::read_to_string(self.stills_dir(id).join("until")).ok().and_then(|s| s.trim().parse::<i64>().ok()).is_some_and(|until| now <= until)
    }

    /// Removes pictures no read is waiting for (normally gone once read):
    /// a game not read yet keeps its own, however old. Stills still being
    /// taken stay, and so do kill-feed pictures of the last 2 days (a game
    /// just played may have no report yet).
    pub fn prune_orphan_stills(&self, now: i64) {
        let Ok((reports, hurt)) = self.all_reports() else { return };
        let waiting: Vec<&Session> = reports.iter().filter(|s| crate::postmatch::pending(s)).collect();
        let spans: Vec<(i64, i64)> = waiting.iter().map(|s| crate::postmatch::feed_span(s)).collect();
        let mut old = self.feed_in(i64::MIN, now - 2 * 86_400_000);
        old.retain(|(t, ..)| !spans.iter().any(|(a, b)| a <= t && t <= b) && !hurt.iter().any(|h| h.at(*t, *t)));
        self.remove_feed(&old);
        let Ok(rd) = fs::read_dir(self.root.join("stills")) else { return };
        for e in rd.flatten() {
            let id = e.file_name().to_string_lossy().into_owned();
            if dated(&id) && !self.stills_taking(&id, now) && !waiting.iter().any(|s| s.id == id) && !hurt.iter().any(|h| h.id == id) {
                let _ = fs::remove_dir_all(e.path());
            }
        }
    }

    /// The sharp kill-feed / pop-up pictures taken during rounds.
    pub fn feed_dir(&self) -> PathBuf {
        self.root.join("feed")
    }

    /// Those taken in [from, to]: (time, kind, path), oldest first.
    pub fn feed_in(&self, from: i64, to: i64) -> Vec<(i64, char, PathBuf)> {
        crate::feedpics::list(&self.feed_dir(), from, to)
    }

    /// Gone once read, unless `KEEP_FEED_FILE` is in the recordings folder
    /// (test builds: to read a game again with and without them).
    pub fn remove_feed(&self, pics: &[(i64, char, PathBuf)]) {
        if self.root.join(KEEP_FEED_FILE).exists() {
            return;
        }
        for (_, _, p) in pics {
            let _ = fs::remove_file(p);
        }
    }

    pub fn delete_session(&self, id: &str) -> Result<()> {
        let _lock = lock();
        self.delete_session_file(id)?;
        self.remove_stills(id);
        crate::dragpics::remove(self, id);
        // Its footage goes with the next prune if it can't now.
        if let Err(e) = self.prune_unreferenced(crate::clock::now_ms(), None, BUFFER_MS) {
            log::warn!("footage of {id}: {e:#}");
        }
        Ok(())
    }

    /// The same in a folder used before: its own videos go with it, and
    /// nothing else that may lie there.
    pub fn delete_only(&self, id: &str) -> Result<()> {
        let _lock = lock();
        let own = self.load_session(id)?.chunks.into_iter().map(|c| c.file).collect();
        self.delete_session_file(id)?;
        self.remove_stills(id);
        crate::dragpics::remove(self, id);
        if let Err(e) = self.prune(crate::clock::now_ms(), None, 0, Some(&own)) {
            log::warn!("footage of {id}: {e:#}");
        }
        Ok(())
    }

    /// The one place footage is deleted: files no report lists, that ended
    /// before `now - keep_ms` and don't overlap `protect` (the live session
    /// window). A file two games share stays while either lists it, and one a
    /// report that can't be read may need stays too, as does one whose report
    /// the app never took away (`Listed::used`), and one that a saved montage
    /// is still to be made of (`crate::montages`).
    pub fn prune_unreferenced(&self, now: i64, protect: Option<(i64, i64)>, keep_ms: i64) -> Result<usize> {
        self.prune(now, protect, keep_ms, None)
    }

    /// `only`: of these files alone.
    fn prune(&self, now: i64, protect: Option<(i64, i64)>, keep_ms: i64, only: Option<&std::collections::HashSet<String>>) -> Result<usize> {
        let _lock = lock();
        let (sessions, hurt) = self.all_reports()?;
        let referenced: std::collections::HashSet<String> = sessions.iter().flat_map(|s| s.chunks.iter().map(|c| c.file.clone())).collect();
        let held = self.held();
        let mut chunks = self.chunk_index()?;
        let mut removed = 0;
        chunks.retain_mut(|l| {
            l.used |= referenced.contains(&l.chunk.file);
            let c = &l.chunk;
            let protected = protect.map(|(a, b)| c.end_ms >= a && c.start_ms <= b).unwrap_or(false);
            let old = c.end_ms < now - keep_ms;
            if only.is_none_or(|o| o.contains(&c.file)) && !l.used && !protected && old && !held.contains(&c.file) && !hurt.iter().any(|h| h.needs(c)) {
                if self.remove_chunk(&c.file) {
                    removed += 1;
                    return false;
                }
            }
            true
        });
        self.save_chunks(&chunks)?;
        // Stray mp4s that never made it into the index (e.g. after a crash) and are old.
        // Such a one was never finished: one that plays is somebody's.
        // Not while a report can't be read: it can't be told if they are its own.
        if let Ok(rd) = fs::read_dir(self.chunks_dir())
            && hurt.is_empty()
            && only.is_none()
        {
            let known: std::collections::HashSet<String> = chunks.iter().map(|l| l.chunk.file.clone()).collect();
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                // A separate sound track goes with its chunk's video.
                let video = if name.ends_with(".mp4") { Some(name.clone()) } else { crate::tracks::chunk_of_side(&name) };
                if let Some(video) = video
                    && !known.contains(&video)
                    && !referenced.contains(&video)
                    && !self.plays(&video)
                {
                    let age = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).map(|d| d.as_secs()).unwrap_or(0);
                    if age > 3600 && fs::remove_file(e.path()).is_ok() {
                        log::info!("removed {name}: never finished, and in no game");
                        removed += 1;
                    }
                }
            }
        }
        Ok(removed)
    }

    /// A finished video: its index is written last.
    fn plays(&self, file: &str) -> bool {
        crate::clip::finished(&self.chunk_path(file))
    }

    /// Remove empty (0-byte) chunk files left when recording stopped just
    /// after a new chunk opened, and half-made smaller copies (`shrink`) left
    /// when the app was stopped in the middle. Only files not in index.json or any report,
    /// over a minute old, and not open in any program (the recorder's own
    /// chunk is).
    pub fn prune_empty_chunks(&self) -> usize {
        if let Err(e) = self.undo_swap() {
            log::warn!("the originals of footage made smaller: {e:#}");
            return 0;
        }
        let Ok(rd) = fs::read_dir(self.chunks_dir()) else { return 0 };
        let mut known: std::collections::HashSet<String> = self.load_chunks().into_iter().map(|c| c.file).collect();
        known.extend(self.list_sessions().into_iter().flat_map(|s| s.chunks.into_iter().map(|c| c.file)));
        let mut removed = 0;
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let Ok(meta) = e.metadata() else { continue };
            // Or an original whose copy is in place.
            let made = name.strip_suffix(crate::shrink::MADE).and_then(|f| Some(&f[..f.find(".mp4.")? + 4]));
            let half_made = made.is_some() || name.ends_with(crate::shrink::HALF_MADE) || name.strip_suffix(SET_ASIDE).is_some_and(|f| self.chunk_path(f).exists());
            if !half_made && (!name.ends_with(".mp4") || meta.len() != 0 || known.contains(&name)) || !meta.is_file() {
                continue;
            }
            let age = meta.modified().ok().and_then(|t| t.elapsed().ok()).map(|d| d.as_secs()).unwrap_or(0);
            if age < 60 || in_use(&e.path()) {
                continue;
            }
            // Whole copies wait for the rest of their game, for a while.
            if made.is_some_and(|f| age < MADE_WAITS_S && crate::shrink::as_recorded(&self.chunk_path(f))) {
                continue;
            }
            if fs::remove_file(e.path()).is_ok() {
                log::info!("removed {} {name}", if half_made { "half-made" } else { "empty chunk" });
                removed += 1;
            }
        }
        removed
    }

    /// Bytes used by all chunks.
    pub fn footage_bytes(&self) -> u64 {
        fs::read_dir(self.chunks_dir())
            .map(|rd| rd.flatten().filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum())
            .unwrap_or(0)
    }

    /// The player keeps a game, or no longer does. An error when its footage
    /// has gone already: there is nothing left to keep.
    pub fn set_kept(&self, id: &str, kept: bool) -> Result<()> {
        self.edit(id, |s| {
            anyhow::ensure!(!kept || !s.footage_deleted, "This game's video was already deleted. You still have its stats.");
            s.kept = kept;
            Ok(())
        })?;
        Ok(())
    }

    /// `Settings::keep_range`: what turned out to be the practice range is kept, so
    /// `upgrade_sessions` leaves it and its video stays.
    pub fn keep_range(&self) {
        for s in self.list_sessions().iter().filter(|s| !s.kept && !s.footage_deleted && crate::session::is_practice_range(s)) {
            match self.set_kept(&s.id, true) {
                Ok(()) => log::info!("report {} is the practice range: kept, as you set it", s.id),
                Err(e) => log::warn!("couldn't keep {}: {e:#}", s.id),
            }
        }
    }

    /// The player saves one of a game's best moments, or gives it a thumb.
    pub fn mark_moment(&self, id: &str, at_ms: i64, saved: bool, vote: i8) -> Result<()> {
        self.edit(id, |s| {
            crate::moments::mark(s, &self.moments(s), at_ms, saved, vote)?;
            // The rest of its video went already: what was here for this one
            // alone goes too, unless another saved one needs it.
            if s.footage_deleted {
                self.let_go(s)?;
            }
            Ok(())
        })?;
        Ok(())
    }

    /// The player saved it by hand: from now on it isn't one of the app's.
    pub fn mine(&self, id: &str, at_ms: i64) -> Result<()> {
        self.edit(id, |s| crate::moments::mine(s, &self.moments(s), at_ms))?;
        Ok(())
    }

    /// Saves a game's stars (`moments::stars_to_save`). True if there were any.
    pub fn save_stars(&self, s: &Session) -> Result<bool> {
        if crate::moments::stars_to_save(s, &self.moments(s)).is_empty() {
            return Ok(false);
        }
        self.edit(&s.id, |s| {
            let all = self.moments(s);
            for at in crate::moments::stars_to_save(s, &all) {
                crate::moments::save(s, &all, at)?;
            }
            Ok(())
        })?;
        Ok(true)
    }

    /// The player's own name for one of a game's best moments; empty: the app's.
    pub fn name_moment(&self, id: &str, at_ms: i64, name: &str) -> Result<()> {
        self.edit(id, |s| crate::moments::name(s, &self.moments(s), at_ms, name))?;
        Ok(())
    }

    /// Takes a game's footage off its report, but for the pieces a saved moment
    /// plays in. The files leave with the next prune, by the index.
    fn let_go(&self, s: &mut Session) -> Result<()> {
        let chunks = std::mem::take(&mut s.chunks);
        let (stay, go): (Vec<_>, Vec<_>) = chunks.into_iter().partition(|c| crate::stage::stays(s, c));
        s.chunks = stay;
        let mut index = self.chunk_index()?;
        for c in go {
            match index.iter_mut().find(|l| l.chunk.file == c.file) {
                Some(l) => l.used = false,
                None => index.push(Listed { chunk: c, used: false }),
            }
        }
        self.save_chunks(&index)
    }

    /// Deletes just the stats of a game: its video and its highlights stay, and it
    /// counts nowhere any more (`Session::no_stats`).
    pub fn delete_stats(&self, id: &str) -> Result<()> {
        self.edit(id, |s| {
            anyhow::ensure!(s.ended_ms.is_some(), "This game is still in progress.");
            s.no_stats = true;
            Ok(())
        })?;
        Ok(())
    }

    /// Deletes just the video of a game, at the player's word: what the storage
    /// limit does to it (`make_room`), so its numbers and the pieces its saved
    /// moments play in stay. A kept one too: it is asked about. Of the files only
    /// its own go, and none another game or a report that can't be read may need.
    /// `saved`: the saved moments go with it. `older`: in a folder used before, where
    /// no game is being recorded.
    pub fn delete_video(&self, id: &str, saved: bool, older: bool) -> Result<()> {
        let _lock = lock();
        let mut s = self.load_session(id)?;
        if s.chunks.is_empty() || s.footage_deleted && !saved {
            return Ok(()); // it's gone already
        }
        anyhow::ensure!(s.ended_ms.is_some(), "This game is still in progress.");
        anyhow::ensure!(!crate::postmatch::reading_rounds(&s), "Showcase still needs this video to get the game's stats.");
        let own = s.chunks.iter().map(|c| c.file.clone()).collect();
        if saved {
            s.marks.iter_mut().filter(|k| k.saved).for_each(|k| (k.saved, k.let_go) = (false, true));
        }
        self.let_go(&mut s)?;
        (s.footage_deleted, s.kept) = (true, false);
        self.save_session(&s)?;
        crate::dragpics::remove(self, id);
        // What can't go now, as it's open somewhere, goes with the next prune.
        if let Err(e) = self.prune(crate::clock::now_ms(), None, if older { 0 } else { BUFFER_MS }, Some(&own)) {
            log::warn!("video of {id}: {e:#}");
        }
        Ok(())
    }

    /// "Clear older videos": the same for many games at once, but every highlight is saved
    /// first, so none goes. One that is kept, isn't over or isn't read yet stays as it is.
    /// Returns how many lost their video.
    pub fn clear_videos(&self, ids: &[String]) -> Result<usize> {
        let _lock = lock();
        let mut own = std::collections::HashSet::new();
        let mut n = 0;
        for id in ids {
            let mut s = self.load_session(id)?;
            if !clears(&s) {
                continue;
            }
            own.extend(s.chunks.iter().map(|c| c.file.clone()));
            let all = self.moments(&s);
            crate::moments::save_all(&mut s, &all)?;
            self.let_go(&mut s)?;
            s.footage_deleted = true;
            self.save_session(&s)?;
            crate::dragpics::remove(self, id);
            n += 1;
        }
        // What can't go now, as it's open somewhere, goes with the next prune.
        if let Err(e) = self.prune(crate::clock::now_ms(), None, BUFFER_MS, Some(&own)) {
            log::warn!("older videos: {e:#}");
        }
        Ok(n)
    }

    /// The bytes `clear_videos` frees, and of how many games: what the highlights play in stays.
    pub fn clear_frees(&self, ids: &[String]) -> Result<(u64, usize)> {
        let _lock = lock();
        let (mut all, hurt) = self.all_reports()?;
        let (mut stay, mut go, mut n) = (self.held(), std::collections::HashMap::new(), 0);
        for s in &mut all {
            let gone = ids.contains(&s.id) && clears(s);
            if gone {
                let found = self.moments(s);
                crate::moments::save_all(s, &found)?;
                n += 1;
            }
            for c in &s.chunks {
                if !gone || crate::stage::stays(s, c) || hurt.iter().any(|h| h.needs(c)) {
                    stay.insert(c.file.clone());
                } else {
                    go.insert(c.file.clone(), ());
                }
            }
        }
        let size = |p: PathBuf| fs::metadata(p).map_or(0, |m| m.len());
        let of = |f: &String| size(self.chunk_path(f)) + self.chunk_tracks(f).into_iter().map(|(_, p)| size(p)).sum::<u64>();
        Ok((go.keys().filter(|f| !stay.contains(*f)).map(of).sum(), n))
    }

    /// The bytes `delete_video` frees: without what stays for a saved moment (unless
    /// those go too), for another game or for a report that can't be read.
    pub fn video_frees(&self, id: &str, saved: bool) -> Result<u64> {
        let _lock = lock();
        let s = self.load_session(id)?;
        if s.footage_deleted && !saved {
            return Ok(0);
        }
        let (all, hurt) = self.all_reports()?;
        let held = self.held();
        let theirs: std::collections::HashSet<&str> = all.iter().filter(|o| o.id != s.id).flat_map(|o| o.chunks.iter().map(|c| c.file.as_str())).collect();
        let goes = |c: &&ChunkRef| (saved || !crate::stage::stays(&s, c)) && !theirs.contains(c.file.as_str()) && !held.contains(&c.file) && !hurt.iter().any(|h| h.needs(c));
        let size = |p: PathBuf| fs::metadata(p).map_or(0, |m| m.len());
        Ok(s.chunks.iter().filter(goes).map(|c| size(self.chunk_path(&c.file)) + self.chunk_tracks(&c.file).into_iter().map(|(_, p)| size(p)).sum::<u64>()).sum())
    }

    /// The recordings a saved montage is still to be made of.
    fn held(&self) -> std::collections::HashSet<String> {
        crate::montages::held(&self.root, crate::clock::now_ms())
    }

    /// Bytes free for this program on the recordings' drive.
    pub fn free_bytes(&self) -> Result<u64> {
        free_in(&self.root)
    }

    /// The footage there may be with this storage limit (see `room`).
    pub fn limit(&self, cap_bytes: u64) -> u64 {
        self.free_bytes().map_or(cap_bytes, |free| room(cap_bytes, self.footage_bytes(), free))
    }

    /// How many games of this folder would lose their footage to this limit:
    /// now, or once they are read or another one is finished.
    pub fn over_limit(&self, cap_bytes: u64) -> Result<usize> {
        let mut over = self.footage_bytes().saturating_sub(self.limit(cap_bytes));
        let (reports, hurt) = self.all_reports()?;
        let mut n = 0;
        for (_, s) in in_line(&reports, &hurt, &self.held(), &[]) {
            if over == 0 {
                break;
            }
            over = over.saturating_sub(self.bytes_of(s));
            n += 1;
        }
        Ok(n)
    }

    fn bytes_of(&self, s: &Session) -> u64 {
        s.chunks.iter().filter_map(|c| fs::metadata(self.chunk_path(&c.file)).ok()).map(|m| m.len()).sum()
    }

    /// Takes footage off games until it's under `cap_bytes` and the drive has
    /// `DRIVE_SPARE_BYTES` free, in the order of `in_line`. Kept games, the
    /// newest game and games not read yet stay even when that leaves it over
    /// the limit; only on a full drive do games not read yet go too. Reports
    /// stay.
    /// `keep`: games in use, never touched; `protect`: see
    /// `prune_unreferenced`. Returns the games that lost theirs.
    pub fn enforce_cap(&self, cap_bytes: u64, keep: &[&str], protect: Option<(i64, i64)>) -> Result<Vec<String>> {
        // Unknown (never seen): the storage limit alone counts.
        self.make_room(cap_bytes, keep, protect, &|| self.free_bytes().unwrap_or(u64::MAX / 2))
    }

    fn make_room(&self, cap_bytes: u64, keep: &[&str], protect: Option<(i64, i64)>, free: &dyn Fn() -> u64) -> Result<Vec<String>> {
        let _lock = lock();
        let mut deleted = Vec::new();
        let over = || {
            let footage = self.footage_bytes();
            footage > room(cap_bytes, footage, free())
        };
        let prune = || self.prune_unreferenced(crate::clock::now_ms(), protect, BUFFER_MS);
        if !over() {
            return Ok(deleted);
        }
        prune()?;
        let (reports, hurt) = self.all_reports()?;
        for (when, s) in in_line(&reports, &hurt, &self.held(), keep) {
            let may = match when {
                Goes::Now => true,
                Goes::OnceRead => free() < DRIVE_FULL_BYTES,
                Goes::OnceNotNewest => false,
            };
            if !may || !over() {
                break;
            }
            let mut s = s.clone();
            if crate::postmatch::reading_rounds(&s) {
                s.read_problem = Some("The drive was full, so the recording was deleted before Showcase could get your stats.".into());
            }
            self.let_go(&mut s)?;
            s.footage_deleted = true;
            self.save_session(&s)?;
            crate::dragpics::remove(self, &s.id);
            prune()?;
            deleted.push(s.id);
        }
        Ok(deleted)
    }
}

/// Whether another program (or this one) has the file open: on Windows an
/// open that shares nothing fails then.
pub(crate) fn in_use(p: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new().read(true).write(true).share_mode(0).open(p).is_err()
    }
    #[cfg(not(windows))]
    {
        let _ = p;
        false
    }
}

pub fn sanitize_id(id: &str) -> String {
    id.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).collect()
}

/// Where the HUD was in the newest game of these folders whose report says it.
pub fn last_layout(roots: &[&Path]) -> Option<crate::layout::HudLayout> {
    #[derive(Deserialize)]
    struct Of {
        layout: Option<crate::layout::HudLayout>,
    }
    let all = roots.iter().filter_map(|r| fs::read_dir(r.join("sessions")).ok()).flat_map(|d| d.flatten());
    let mut all: Vec<PathBuf> = all.map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    // Their names are when they began.
    all.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
    all.iter().find_map(|p| serde_json::from_slice::<Of>(&fs::read(p).ok()?).ok()?.layout)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("finals_store_test_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    fn put_still(st: &Store, id: &str, t: i64) {
        let d = st.stills_dir(id);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join(format!("{t}.jpg")), b"jpg").unwrap();
    }

    /// Off, the practice range goes once it was read; on, it stays, and a game is
    /// not touched by it.
    #[test]
    fn the_practice_range_stays_only_if_you_set_it() {
        for on in [false, true] {
            let dir = tmpdir(if on { "range-on" } else { "range-off" });
            let store = Store::new(&dir).unwrap();
            let game = crate::edit::saved::game();
            let mut range = crate::edit::saved::game();
            range.id = "2026-12-29_15-00-00".into();
            range.started_ms = game.ended_ms.unwrap() + 3_600_000;
            range.ended_ms = Some(range.started_ms + 400_000);
            range.matches.truncate(1);
            (range.mode, range.map, range.result) = (Some("Practice Range".into()), None, None);
            let m = &mut range.matches[0];
            (m.map, m.opening_clock) = (None, Some(1_780));
            m.scoreboards.clear();
            m.events.clear();
            assert!(crate::session::is_practice_range(&range));
            store.save_session(&game).unwrap();
            store.save_session(&range).unwrap();
            if on {
                store.keep_range();
            }
            store.upgrade_sessions();
            assert_eq!(store.load_session(&range.id).map(|s| s.kept).unwrap_or(false), on);
            assert!(!store.load_session(&game.id).unwrap().kept);
            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_new_version_leaves_the_saved_rounds_as_they_were_read() {
        let dir = tmpdir("rounds-stay");
        let store = Store::new(&dir).unwrap();
        let was = crate::edit::saved::game();
        store.save_session(&was).unwrap();
        assert_eq!(store.upgrade_sessions(), vec![was.id.clone()]);
        let now = store.load_session(&was.id).unwrap();
        assert_eq!(now.logic, crate::session::LOGIC_VERSION);
        assert_eq!(serde_json::to_value(&now.matches).unwrap(), serde_json::to_value(&was.matches).unwrap());
        assert_eq!(now.totals, was.totals);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stills_removed_after_reading() {
        let st = Store::new(&tmpdir("stills")).unwrap();
        for t in [1_000, 2_000, 3_000, 9_000] {
            put_still(&st, "g1", t);
        }
        let got: Vec<i64> = st.stills_in("g1", 1_500, 3_000).into_iter().map(|(t, _)| t).collect();
        assert_eq!(got, vec![2_000, 3_000]);
        assert!(st.stills_in("nope", 0, i64::MAX).is_empty());
        st.remove_stills("g1");
        assert!(!st.stills_dir("g1").exists());
        assert!(st.stills_in("g1", 0, i64::MAX).is_empty());
    }

    /// The sharp kill-feed pictures: found by time, deleted once read, and
    /// any left behind (a crash, a game not kept) cleared after 2 days.
    #[test]
    fn feed_pictures_are_found_removed_and_pruned() {
        let st = Store::new(&tmpdir("feed")).unwrap();
        std::fs::create_dir_all(st.feed_dir()).unwrap();
        let now = 10 * 86_400_000;
        for (t, k) in [(now - 5_000, 'k'), (now - 5_000, 'c'), (now - 1_000, 'k'), (now - 3 * 86_400_000, 'k')] {
            std::fs::write(st.feed_dir().join(crate::feedpics::file_name(t, k)), b"x").unwrap();
        }
        let game = st.feed_in(now - 10_000, now);
        assert_eq!(game.len(), 3);
        st.remove_feed(&game[..2]);
        assert_eq!(st.feed_in(i64::MIN, i64::MAX).len(), 2);
        st.prune_orphan_stills(now);
        let left: Vec<i64> = st.feed_in(i64::MIN, i64::MAX).into_iter().map(|(t, ..)| t).collect();
        assert_eq!(left, vec![now - 1_000]);
    }

    #[test]
    fn feed_pictures_are_kept_while_the_keep_file_is_there() {
        // Test builds: compare a game read with and without the pop-up
        // pictures, so they must outlive the read.
        let st = Store::new(&tmpdir("feedkeep")).unwrap();
        std::fs::create_dir_all(st.feed_dir()).unwrap();
        std::fs::write(st.root.join(KEEP_FEED_FILE), b"").unwrap();
        let now = 10 * 86_400_000;
        for t in [now - 5_000, now - 3 * 86_400_000] {
            std::fs::write(st.feed_dir().join(crate::feedpics::file_name(t, 'k')), b"x").unwrap();
        }
        st.remove_feed(&st.feed_in(i64::MIN, i64::MAX));
        st.prune_orphan_stills(now);
        assert_eq!(st.feed_in(i64::MIN, i64::MAX).len(), 2);
    }

    #[test]
    fn stills_can_be_kept_for_comparing() {
        let st = Store::new(&tmpdir("keep")).unwrap();
        put_still(&st, "g1", 5_000);
        st.remove_stills_or_keep("g1", true);
        assert!(!st.stills_dir("g1").exists());
        let kept: Vec<i64> = st.kept_stills("g1").into_iter().map(|(t, _)| t).collect();
        assert_eq!(kept, vec![5_000]);
        // A second pass with nothing new to set aside leaves the kept ones.
        st.remove_stills_or_keep("g1", true);
        assert_eq!(st.kept_stills("g1").len(), 1);
        // Not kept: simply gone.
        put_still(&st, "g2", 5_000);
        st.remove_stills_or_keep("g2", false);
        assert!(!st.stills_dir("g2").exists());
        assert!(st.kept_stills("g2").is_empty());
    }

    #[test]
    fn stills_left_after_their_read_are_removed() {
        let st = Store::new(&tmpdir("leftover")).unwrap();
        let now = 10 * 86_400_000;
        // A finished game whose after-match work is done (nothing pending).
        let mut s = Session::new(now - 600_000, "Ranger");
        s.id = "2026-01-01_10-00-00".into();
        s.ended_ms = Some(now - 300_000);
        s.aligned = crate::align::ALIGN_VERSION;
        s.art = crate::postmatch::ART_VERSION;
        s.results = crate::postmatch::RESULTS_VERSION;
        assert!(!crate::postmatch::pending(&s));
        st.save_session(&s).unwrap();
        // Still being taken: kept, and reading waits.
        put_still(&st, "2026-01-01_10-00-00", now - 1_000);
        st.set_stills_until("2026-01-01_10-00-00", now + 60_000);
        assert!(st.stills_taking("2026-01-01_10-00-00", now));
        st.prune_orphan_stills(now);
        assert!(st.stills_dir("2026-01-01_10-00-00").exists());
        // Taking over, read already done: removed.
        assert!(!st.stills_taking("2026-01-01_10-00-00", now + 61_000));
        st.prune_orphan_stills(now + 61_000);
        assert!(!st.stills_dir("2026-01-01_10-00-00").exists());
        // An empty stills folder doesn't trip anything.
        fs::create_dir_all(st.stills_dir("2026-01-01_11-00-00")).unwrap();
        st.prune_orphan_stills(now);
        assert!(!st.stills_dir("2026-01-01_11-00-00").exists());
    }

    #[test]
    fn orphan_stills_are_removed() {
        let st = Store::new(&tmpdir("orphans")).unwrap();
        let now = 10 * 86_400_000;
        let mut s = Session::new(now - 60_000, "Ranger");
        s.id = "2026-01-01_12-00-00".into();
        // Waiting for its after-match reading.
        s.ended_ms = Some(now - 30_000);
        s.chunks.push(ChunkRef::new("c.mp4", now - 60_000, now));
        st.save_session(&s).unwrap();
        put_still(&st, "2026-01-01_12-00-00", now - 30_000);
        // Another program's.
        put_still(&st, "my photos", now - 30_000);
        // No report for it.
        put_still(&st, "2026-01-01_13-00-00", now - 30_000);
        // A report, but the stills are more than 2 days old.
        let mut old = Session::new(now - 3 * 86_400_000, "Ranger");
        old.id = "2026-01-01_14-00-00".into();
        st.save_session(&old).unwrap();
        put_still(&st, "2026-01-01_14-00-00", now - 3 * 86_400_000);
        st.prune_orphan_stills(now);
        assert!(st.stills_dir("2026-01-01_12-00-00").exists());
        assert!(st.stills_dir("my photos").exists());
        assert!(!st.stills_dir("2026-01-01_13-00-00").exists());
        assert!(!st.stills_dir("2026-01-01_14-00-00").exists());
    }

    #[test]
    fn attach_prune_and_cap() {
        let d = tmpdir("a");
        let st = Store::new(&d).unwrap();
        for (i, (a, b)) in [(0, 120_000), (120_000, 240_000), (240_000, 360_000), (1_000_000, 1_120_000)].iter().enumerate() {
            let f = format!("c{i}.mp4");
            fs::write(st.chunk_path(&f), vec![0u8; 1000]).unwrap();
            st.add_chunk(ChunkRef::new(f, *a, *b)).unwrap();
        }
        let mut s = Session::new(150_000, "x");
        s.ended_ms = Some(250_000);
        s.read_problem = Some("not read".into());
        assert!(st.attach_chunks(&mut s));
        assert_eq!(s.chunks.len(), 3);
        st.save_session(&s).unwrap();
        // c3 is unreferenced and old -> pruned
        let removed = st.prune_unreferenced(2_000_000, None, 60_000).unwrap();
        assert_eq!(removed, 1);
        assert_eq!(st.load_chunks().len(), 3);
        // cap below usage deletes footage but keeps the report
        game(&st, 9, &["newest.mp4"], true);
        let del = st.enforce_cap(10, &[], None).unwrap();
        assert_eq!(del, vec![s.id.clone()]);
        let s2 = st.load_session(&s.id).unwrap();
        assert!(s2.footage_deleted);
        assert_eq!(st.load_chunks().len(), 1);
        let _ = fs::remove_dir_all(&d);
    }

    /// A folder copied without (all of) its reports: only what the app itself
    /// took a report away from may go.
    #[test]
    fn footage_whose_report_went_missing_stays() {
        let st = Store::new(&tmpdir("missing")).unwrap();
        let games = [1, 2, 3, 4].map(|h| game(&st, h, &[&format!("{h}.mp4")], true));
        st.prune_unreferenced(i64::MAX, None, 0).unwrap();
        assert!(st.report_problem().is_none());
        fs::remove_dir_all(st.sessions_dir()).unwrap();
        fs::create_dir_all(st.sessions_dir()).unwrap();
        assert_eq!(st.prune_unreferenced(i64::MAX, None, 0).unwrap(), 0);
        assert_eq!(on_disk(&st, &["1.mp4", "2.mp4", "3.mp4", "4.mp4"]), [true; 4]);
        assert!(st.report_problem().unwrap().contains("missing"));
        // The reports are back: what the app deletes goes, the rest stays.
        games.iter().for_each(|g| st.save_session(g).unwrap());
        assert!(st.report_problem().is_none());
        st.delete_session(&games[0].id).unwrap();
        st.delete_session_file(&games[1].id).unwrap();
        fs::write(st.session_path(&games[2].id), format!("{{ broken 3.mp4")).unwrap();
        st.delete_session(&games[2].id).unwrap();
        st.prune_unreferenced(i64::MAX, None, 0).unwrap();
        assert_eq!(on_disk(&st, &["1.mp4", "2.mp4", "3.mp4", "4.mp4"]), [false, false, false, true]);
        let _ = fs::remove_dir_all(&st.root);
    }

    /// A video nothing lists: one never finished goes, one that plays stays.
    #[test]
    fn only_unfinished_strays_go() {
        let st = Store::new(&tmpdir("strays")).unwrap();
        let part = |name: &[u8; 4], n: usize| [&(n as u32 + 8).to_be_bytes()[..], name, &vec![0; n]].concat();
        for (f, bytes) in [("cut.mp4", [part(b"ftyp", 8), part(b"mdat", 50)].concat()), ("whole.mp4", [part(b"ftyp", 8), part(b"mdat", 50), part(b"moov", 20)].concat())] {
            fs::write(st.chunk_path(f), bytes).unwrap();
            fs::File::options().write(true).open(st.chunk_path(f)).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(7_200)).unwrap();
        }
        st.prune_unreferenced(0, None, 0).unwrap();
        assert_eq!(on_disk(&st, &["cut.mp4", "whole.mp4"]), [false, true]);
        let _ = fs::remove_dir_all(&st.root);
    }

    /// The app stopped between finishing a file and listing it.
    #[test]
    fn a_finished_file_left_out_is_listed_again() {
        let st = Store::new(&tmpdir("left_out")).unwrap();
        let part = |name: &[u8; 4], inside: &[u8]| [&(inside.len() as u32 + 8).to_be_bytes()[..], name, inside].concat();
        // A minute long, counted in thousandths.
        let head = part(b"mvhd", &[[0u32, 0, 0, 1_000, 60_000].map(u32::to_be_bytes).concat(), vec![0; 80]].concat());
        let whole = [part(b"ftyp", &[0; 8]), part(b"mdat", &[0; 50]), part(b"moov", &head)].concat();
        let put = |f: &str, bytes: &[u8], end_ms: u64| {
            fs::write(st.chunk_path(f), bytes).unwrap();
            fs::File::options().write(true).open(st.chunk_path(f)).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_millis(end_ms)).unwrap();
        };
        let left = "2026-12-24_01-02-00-000.mp4";
        put(left, &whole, 1_158_600);
        assert_eq!(st.list_left_out().unwrap(), 0, "with nothing listed it can be anybody's");
        put("a.mp4", &whole, 1_100_000);
        st.add_chunk(ChunkRef::new("a.mp4", 1_040_000, 1_100_000)).unwrap();
        put("2026-12-24_01-03-00-000.mp4", &whole[..60], 1_220_000);
        put("2026-12-20_01-00-00-000.mp4", &whole, 900_000);
        put("holiday.mp4", &whole, 1_300_000);
        assert_eq!(st.list_left_out().unwrap(), 1);
        assert_eq!(st.load_chunks().iter().map(|c| (c.file.as_str(), c.start_ms, c.end_ms)).collect::<Vec<_>>(), [("a.mp4", 1_040_000, 1_100_000), (left, 1_100_000, 1_160_000)]);
        assert_eq!(st.list_left_out().unwrap(), 0);
        // It has the same sound as the one before it.
        assert!(st.load_chunks().iter().all(|c| !c.whole_sound));
        st.add_chunk(ChunkRef { whole_sound: true, ..ChunkRef::new(left, 1_100_000, 1_160_000) }).unwrap();
        for (next, end, separate) in [("2026-12-24_01-04-00-000.mp4", 1_220_000, false), ("2026-12-24_01-05-00-000.mp4", 1_280_000, true)] {
            put(next, &whole, end);
            if separate {
                fs::write(st.chunk_path(&crate::tracks::side_file(next, crate::tracks::Track::Game)), "").unwrap();
            }
            assert_eq!(st.list_left_out().unwrap(), 1);
            assert_eq!(st.load_chunks().last().map(|c| (c.file.clone(), c.whole_sound)), Some((next.into(), !separate)));
        }
        st.add_chunk(ChunkRef { voice_only: true, ..ChunkRef::new("2026-12-24_01-05-00-000.mp4", 1_220_000, 1_280_000) }).unwrap();
        let next = "2026-12-24_01-06-00-000.mp4";
        put(next, &whole, 1_340_000);
        fs::write(st.chunk_path(&crate::tracks::side_file(next, crate::tracks::Track::Game)), "").unwrap();
        assert_eq!(st.list_left_out().unwrap(), 1);
        assert!(st.load_chunks().last().is_some_and(|c| c.file == next && c.voice_only && !c.whole_sound));
        let _ = fs::remove_dir_all(&st.root);
    }

    /// The same with a new player's very first file: the first two minutes of their
    /// first game weren't in its report, and the file stayed there for good.
    #[test]
    fn the_very_first_file_left_out_is_its_games() {
        let st = Store::new(&tmpdir("first_left_out")).unwrap();
        let part = |name: &[u8; 4], inside: &[u8]| [&(inside.len() as u32 + 8).to_be_bytes()[..], name, inside].concat();
        let head = part(b"mvhd", &[[0u32, 0, 0, 1_000, 120_000].map(u32::to_be_bytes).concat(), vec![0; 80]].concat());
        let whole = [part(b"ftyp", &[0; 8]), part(b"mdat", &[0; 50]), part(b"moov", &head)].concat();
        let put = |f: &str, end_ms: u64| {
            fs::write(st.chunk_path(f), &whole).unwrap();
            fs::File::options().write(true).open(st.chunk_path(f)).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_millis(end_ms)).unwrap();
        };
        let first = "2026-12-24_01-02-00-000.mp4";
        put(first, 90_120_000);
        // Not theirs: another day's, and one with a name of its own.
        put("2026-12-20_01-00-00-000.mp4", 9_000_000);
        put("holiday.mp4", 90_120_000);
        let mut s = Session::new(90_030_000, "Ranger");
        s.ended_ms = Some(90_100_000);
        st.save_session(&s).unwrap();
        assert_eq!(st.list_left_out().unwrap(), 0, "that game was over: the app didn't stop in it");
        s.ended_ms = None;
        st.save_session(&s).unwrap();
        assert_eq!(st.list_left_out().unwrap(), 1);
        assert!(st.attach_chunks(&mut s));
        assert_eq!(s.chunks.iter().map(|c| (c.file.as_str(), c.start_ms, c.end_ms, c.whole_sound)).collect::<Vec<_>>(), [(first, 90_000_000, 90_120_000, true)]);
        let _ = fs::remove_dir_all(&st.root);
    }

    /// A list that can't be read is never saved over.
    #[test]
    fn lists_that_cant_be_read_are_not_lost() {
        use std::os::windows::fs::OpenOptionsExt;
        let st = Store::new(&tmpdir("lists")).unwrap();
        st.add_menu_rs(1_000, 5);
        let p = st.root.join("menu_rs.json");
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(&p).unwrap();
        st.add_menu_rs(2_000, 6);
        drop(held);
        assert_eq!(st.menu_rs(), [(1_000, 5)]);
        fs::write(&p, "[[1000, 5], [20").unwrap();
        st.add_menu_rs(3_000, 7);
        assert_eq!(st.menu_rs(), [(3_000, 7)]);
        assert_eq!(fs::read_to_string(st.root.join("menu_rs.damaged")).unwrap(), "[[1000, 5], [20");
        let _ = fs::remove_dir_all(&st.root);
    }

    #[test]
    fn deleting_a_game_leaves_the_one_being_played_its_footage() {
        let st = Store::new(&tmpdir("delete")).unwrap();
        let now = crate::clock::now_ms();
        let hour = 3_600_000;
        for (f, a, b) in [("old.mp4", now - hour, now - hour + 120_000), ("live.mp4", now - 121_000, now - 1_000)] {
            fs::write(st.chunk_path(f), vec![0u8; 1000]).unwrap();
            st.add_chunk(ChunkRef::new(f, a, b)).unwrap();
        }
        let mut old = Session::new(now - hour, "x");
        old.ended_ms = Some(now - hour + 100_000);
        assert!(st.attach_chunks(&mut old));
        st.save_session(&old).unwrap();
        // The game being played: its last file has just ended, and the
        // report on disk doesn't have it yet (it's saved every 20 s).
        let mut live = Session::new(now - 110_000, "x");
        st.save_session(&live).unwrap();
        st.delete_session(&old.id).unwrap();
        assert!(!st.session_path(&old.id).exists());
        assert!(!st.chunk_path("old.mp4").exists());
        assert!(st.attach_chunks(&mut live));
        assert_eq!(live.chunks.len(), 1);
        assert!(st.chunk_path("live.mp4").exists());
        let _ = fs::remove_dir_all(&st.root);
    }

    #[test]
    fn empty_stray_chunks_are_removed() {
        // 2026-12-04_19-17-25-450.mp4: recording stopped 1.5 s after the
        // chunk opened, leaving a 0-byte file outside index.json.
        let d = tmpdir("empty");
        let st = Store::new(&d).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(5 * 60);
        let put = |f: &str, bytes: usize, at: Option<std::time::SystemTime>| {
            let file = fs::File::create(st.chunk_path(f)).unwrap();
            file.set_len(bytes as u64).unwrap();
            if let Some(at) = at {
                file.set_modified(at).unwrap();
            }
        };
        put("empty_old.mp4", 0, Some(old));
        put("empty_new.mp4", 0, None); // could be opening right now
        put("stray_full.mp4", 1000, Some(old)); // real footage: the 1 h rule's
        put("listed_empty.mp4", 0, Some(old));
        st.add_chunk(ChunkRef::new("listed_empty.mp4", 0, 1)).unwrap();
        put("open_empty.mp4", 0, Some(old));
        let open = fs::OpenOptions::new().write(true).open(st.chunk_path("open_empty.mp4")).unwrap();
        assert_eq!(st.prune_empty_chunks(), 1);
        assert!(!st.chunk_path("empty_old.mp4").exists());
        for f in ["empty_new.mp4", "stray_full.mp4", "listed_empty.mp4", "open_empty.mp4"] {
            assert!(st.chunk_path(f).exists(), "{f}");
        }
        drop(open);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn separate_tracks_go_with_their_chunk() {
        use crate::tracks::{SIDE, Track, side_file};
        let d = tmpdir("tracks");
        let st = Store::new(&d).unwrap();
        for f in ["a.mp4", "b.mp4"] {
            fs::write(st.chunk_path(f), vec![0u8; 1000]).unwrap();
            for t in SIDE {
                fs::write(st.chunk_path(&side_file(f, t)), b"aac").unwrap();
            }
        }
        st.add_chunk(ChunkRef::new("a.mp4", 0, 120_000)).unwrap();
        st.add_chunk(ChunkRef::new("b.mp4", 120_000, 240_000)).unwrap();
        assert_eq!(st.chunk_tracks("a.mp4").iter().map(|(t, _)| *t).collect::<Vec<_>>(), vec![Track::Game, Track::Other, Track::Mic]);
        // Footage size counts the tracks too.
        assert_eq!(st.footage_bytes() as usize, 2 * 1000 + 6 * 3 + fs::metadata(st.chunks_dir().join("index.json")).unwrap().len() as usize);
        let mut s = Session::new(0, "x");
        s.ended_ms = Some(240_000);
        s.read_problem = Some("not read".into());
        s.chunks.push(ChunkRef::new("b.mp4", 120_000, 240_000));
        st.save_session(&s).unwrap();
        // a.mp4 isn't in a game: it goes, and its tracks with it.
        st.prune_unreferenced(i64::MAX, None, 0).unwrap();
        assert!(!st.chunk_path("a.mp4").exists());
        assert!(st.chunk_tracks("a.mp4").is_empty());
        assert_eq!(st.chunk_tracks("b.mp4").len(), 3);
        // Deleting the game's footage takes the tracks too.
        game(&st, 9, &["newest.mp4"], true);
        st.enforce_cap(0, &[], None).unwrap();
        assert!(st.chunk_tracks("b.mp4").is_empty());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_saved_report_with_one_round_twice_shows_both_right_and_stays_as_it_is() {
        let st = Store::new(&tmpdir("roundnames")).unwrap();
        let mut s = Session::new(0, "x");
        (s.tournament, s.ended_ms, s.logic) = (true, Some(1_800_000), crate::session::LOGIC_VERSION);
        s.matches = ["Match 1", "Round 1", "Final Round"].iter().enumerate().map(|(i, l)| serde_json::from_value(serde_json::json!({ "index": i + 1, "label": l, "started_ms": i * 600_000, "ended_ms": (i + 1) * 600_000, "end_kind": "advance", "events": [], "scoreboards": [], "stats": crate::session::Stats::default() })).unwrap()).collect();
        st.save_session(&s).unwrap();
        let file = fs::read(st.session_path(&s.id)).unwrap();
        for s in [st.load_session(&s.id).unwrap(), st.list_sessions().remove(0)] {
            assert_eq!(s.matches.iter().map(|m| m.label.as_str()).collect::<Vec<_>>(), ["Match 1", "Round 2", "Final Round"]);
        }
        assert_eq!(fs::read(st.session_path(&s.id)).unwrap(), file);
        let _ = fs::remove_dir_all(&st.root);
    }

    // ---- what may be deleted

    /// A finished game with these files (each 1000 bytes, on disk and in the
    /// index) an hour apart from the next, its recording read or not.
    fn game(st: &Store, hour: i64, files: &[&str], read: bool) -> Session {
        let t = hour * 3_600_000;
        let mut s = Session::new(t, "x");
        s.ended_ms = Some(t + 100_000);
        s.mode = Some("Cashout".into());
        s.map = Some("Seoul".into());
        s.round_reading_off = true;
        if read {
            s.art = crate::postmatch::ART_VERSION;
            s.results = crate::postmatch::RESULTS_VERSION;
            s.rounds = crate::postmatch::ROUNDS_VERSION;
            s.looks = crate::postmatch::LOOKS_VERSION;
            s.banners = crate::postmatch::BANNERS_VERSION;
        }
        for f in files {
            let c = ChunkRef::new(*f, t, t + 120_000);
            fs::write(st.chunk_path(f), vec![0u8; 1000]).unwrap();
            st.add_chunk(c.clone()).unwrap();
            s.chunks.push(c);
        }
        st.save_session(&s).unwrap();
        s
    }
    fn on_disk(st: &Store, files: &[&str]) -> Vec<bool> {
        files.iter().map(|f| st.chunk_path(f).exists()).collect()
    }

    #[test]
    fn the_storage_limit_spares_a_file_the_next_game_needs() {
        let st = Store::new(&tmpdir("cap_shared")).unwrap();
        // Back to back: the file with the first game's end has the second's start.
        let a = game(&st, 1, &["a.mp4", "both.mp4"], true);
        let b = game(&st, 2, &["both.mp4", "b.mp4"], true);
        let cap = st.footage_bytes() - 500;
        assert_eq!(st.enforce_cap(cap, &[], None).unwrap(), [a.id]);
        assert_eq!(on_disk(&st, &["a.mp4", "both.mp4", "b.mp4"]), [false, true, true]);
        assert!(!st.load_session(&b.id).unwrap().footage_deleted);
        let _ = fs::remove_dir_all(&st.root);
    }

    /// Asked to be read again, a game keeps its video until that is done.
    #[test]
    fn the_storage_limit_waits_until_a_game_is_read_again() {
        let st = Store::new(&tmpdir("cap_again")).unwrap();
        let [again, other, _newest] = [1, 2, 3].map(|n| game(&st, n, &[&format!("{n}.mp4")], true));
        st.edit(&again.id, |s| Ok(s.read_again = true)).unwrap();
        assert_eq!(st.enforce_cap(0, &[], None).unwrap(), [other.id]);
        assert_eq!(on_disk(&st, &["1.mp4", "2.mp4", "3.mp4"]), [true, false, true]);
        st.edit(&again.id, |s| Ok(s.read_again = false)).unwrap();
        assert_eq!(st.enforce_cap(0, &[], None).unwrap(), [again.id]);
        let _ = fs::remove_dir_all(&st.root);
    }

    #[test]
    fn the_storage_limit_waits_until_a_game_is_read() {
        let st = Store::new(&tmpdir("cap_unread")).unwrap();
        // A limit smaller than one game: it stays until it is read, and as
        // the newest until the next one is finished.
        let first = game(&st, 1, &["first.mp4"], false);
        assert!(st.enforce_cap(500, &[], None).unwrap().is_empty());
        game(&st, 1, &["first.mp4"], true);
        assert!(st.enforce_cap(500, &[], None).unwrap().is_empty());
        let unread = game(&st, 2, &["unread.mp4"], false);
        assert_eq!(st.enforce_cap(500, &[], None).unwrap(), [first.id]);
        // A game waiting to be read stays, the newest or not.
        let read = game(&st, 3, &["read.mp4"], true);
        let newest = game(&st, 4, &["newest.mp4"], false);
        assert_eq!(st.enforce_cap(500, &[], None).unwrap(), [read.id]);
        assert_eq!(on_disk(&st, &["first.mp4", "unread.mp4", "read.mp4", "newest.mp4"]), [false, true, false, true]);
        game(&st, 2, &["unread.mp4"], true);
        assert_eq!(st.enforce_cap(500, &[], None).unwrap(), [unread.id]);
        assert!(!st.load_session(&newest.id).unwrap().footage_deleted);
        let _ = fs::remove_dir_all(&st.root);
    }

    #[test]
    fn the_storage_limit_leaves_games_in_use_alone() {
        let st = Store::new(&tmpdir("cap_in_use")).unwrap();
        let (clip, live) = (game(&st, 1, &["clip.mp4"], true), game(&st, 2, &["live.mp4"], true));
        assert!(st.enforce_cap(0, &[&clip.id, &live.id], None).unwrap().is_empty());
        assert_eq!(on_disk(&st, &["clip.mp4", "live.mp4"]), [true, true]);
        let _ = fs::remove_dir_all(&st.root);
    }

    #[test]
    fn a_drive_with_less_room_than_the_limit_sets_the_limit() {
        let st = Store::new(&tmpdir("drive")).unwrap();
        let ids: Vec<String> = [(1, false), (2, true), (3, true), (4, true), (5, false)].iter().map(|&(h, read)| game(&st, h, &[&format!("{h}.mp4")], read).id).collect();
        st.set_kept(&ids[2], true).unwrap();
        // A drive with this much free besides what deleting gives back.
        let start = st.footage_bytes();
        let drive = |free: u64| {
            let st = &st;
            move || free + start - st.footage_bytes().min(start)
        };
        let cap = 100_000_000_000;
        assert!(st.make_room(cap, &[], None, &drive(DRIVE_SPARE_BYTES)).unwrap().is_empty());
        // One file short: the oldest one that was read goes.
        assert_eq!(st.make_room(cap, &[], None, &drive(DRIVE_SPARE_BYTES - 500)).unwrap(), [ids[1].clone()]);
        // More than is spare is gone: all that may go does, but nothing that
        // is kept, or still to be read.
        assert_eq!(st.make_room(cap, &[], None, &drive(DRIVE_SPARE_BYTES - 100_000)).unwrap(), [ids[3].clone()]);
        // Full: then those still to be read, and it is said. Never the newest.
        assert_eq!(st.make_room(cap, &[], None, &drive(1_000_000)).unwrap(), [ids[0].clone()]);
        assert!(st.load_session(&ids[0]).unwrap().read_problem.is_some());
        assert_eq!(on_disk(&st, &["1.mp4", "2.mp4", "3.mp4", "4.mp4", "5.mp4"]), [false, false, true, false, true]);
        // What is there may stay, less what the drive lacks to spare.
        assert_eq!(room(cap, 20_000_000_000, 8_000_000_000), 23_000_000_000);
        assert_eq!(room(cap, 20_000_000_000, 1_000_000_000), 16_000_000_000);
        assert_eq!(room(15_000_000_000, 20_000_000_000, 90_000_000_000), 15_000_000_000);
        assert_eq!(room(cap, 1_000_000_000, 0), 0);
        assert!(st.free_bytes().unwrap() > 0);
        let _ = fs::remove_dir_all(&st.root);
    }

    #[test]
    fn a_kept_game_never_loses_its_footage() {
        let st = Store::new(&tmpdir("kept")).unwrap();
        let ids: Vec<String> = (1..=4).map(|h| game(&st, h, &[&format!("{h}.mp4"), &format!("{h}b.mp4")], true).id).collect();
        st.set_kept(&ids[0], true).unwrap();
        assert!(st.load_session(&ids[0]).unwrap().kept);
        let cap = st.footage_bytes() - 500;
        assert_eq!(st.enforce_cap(cap, &[], None).unwrap(), [ids[1].clone()]);
        // However little room there is: the kept one and the newest stay.
        assert_eq!(st.enforce_cap(0, &[], None).unwrap(), [ids[2].clone()]);
        assert_eq!(on_disk(&st, &["1.mp4", "1b.mp4", "2.mp4", "3.mp4", "4.mp4"]), [true, true, false, false, true]);
        // No longer kept: in line again, the first.
        st.set_kept(&ids[0], false).unwrap();
        assert_eq!(st.enforce_cap(0, &[], None).unwrap(), [ids[0].clone()]);
        // Gone: nothing to keep any more, and that is said.
        assert!(st.set_kept(&ids[0], true).is_err());
        assert!(!st.load_session(&ids[0]).unwrap().kept);
        let _ = fs::remove_dir_all(&st.root);
    }

    /// A saved highlight keeps the pieces of video it plays in, and no more.
    #[test]
    fn a_saved_moment_keeps_its_own_piece_of_the_footage() {
        let st = Store::new(&tmpdir("saved_moment")).unwrap();
        let mut a = game(&st, 1, &["1.mp4", "1b.mp4"], true);
        game(&st, 2, &["2.mp4"], true);
        // The second piece follows the first; the saved one is in it.
        (a.chunks[1].start_ms, a.chunks[1].end_ms) = (a.chunks[0].end_ms, a.chunks[0].end_ms + 120_000);
        let at = a.chunks[1].start_ms + 60_000;
        a.marks = vec![crate::moments::Mark { at_ms: at, start_ms: at - 5_000, end_ms: at + 20_000, round: 0, title: "Yoink".into(), detail: String::new(), saved: true, vote: 0, name: None, sorts: vec![], let_go: false, by_app: false, missed: false, no_star: false, from_ms: None }];
        st.save_session(&a).unwrap();
        assert_eq!(st.enforce_cap(0, &[], None).unwrap(), [a.id.clone()]);
        assert_eq!(on_disk(&st, &["1.mp4", "1b.mp4", "2.mp4"]), [false, true, true]);
        let now = st.load_session(&a.id).unwrap();
        assert!(now.footage_deleted && now.marks == a.marks);
        assert_eq!(now.chunks.iter().map(|c| c.file.as_str()).collect::<Vec<_>>(), ["1b.mp4"]);
        // It isn't in line again, and the next time room is made it stays too.
        assert!(st.enforce_cap(0, &[], None).unwrap().is_empty());
        assert_eq!(on_disk(&st, &["1b.mp4"]), [true]);
        // Not saved any more: it goes with the next clean-up.
        st.edit(&a.id, |s| { s.marks.clear(); st.let_go(s) }).unwrap();
        st.enforce_cap(0, &[], None).unwrap();
        assert_eq!(on_disk(&st, &["1b.mp4", "2.mp4"]), [false, true]);
        let _ = fs::remove_dir_all(&st.root);
    }

    /// Nothing takes a video a saved montage is still to be made of, and as soon as
    /// it's made, or can't be, all goes on as if there had been none.
    #[test]
    fn what_a_saved_montage_waits_for_stays_only_until_it_is_made() {
        for failed in [None, Some("no room".to_string())] {
            let st = Store::new(&tmpdir("montage")).unwrap();
            let a = game(&st, 1, &["1.mp4", "1b.mp4"], true);
            let b = game(&st, 2, &["2.mp4"], true);
            game(&st, 3, &["3.mp4"], true);
            let side = st.chunk_path(&crate::tracks::side_file("1.mp4", crate::tracks::Track::Game));
            fs::write(&side, vec![0u8; 70]).unwrap();
            let path = |p: &Path| p.to_string_lossy().into_owned();
            let plan = serde_json::json!({
                "scenes": [{ "path": path(&st.chunk_path("2.mp4")), "from": 0, "to": 1, "into": "cut" }],
                "sounds": [{ "parts": [{ "path": path(&side), "from": 0, "to": 1 }], "at": 0, "gain": 1, "curve": [[0, 1]] }],
                "press": { "threshold": -18, "knee": 6, "ratio": 3, "attack": 0.005, "release": 0.12, "after": 0.72 }
            });
            crate::montages::keep(&st.root, serde_json::from_value(plan).unwrap(), serde_json::json!({ "id": "m1" }), crate::clock::now_ms()).unwrap();
            let files = ["1.mp4", "1b.mp4", "2.mp4", "3.mp4"];
            // The storage limit: neither of the two games, though both are older.
            assert!(st.enforce_cap(0, &[], None).unwrap().is_empty());
            assert!(st.summaries().iter().all(|s| s.goes.is_none() || s.id != a.id && s.id != b.id));
            // A smaller copy doesn't take its place.
            fs::write(st.chunk_path("2.small"), b"x").unwrap();
            let copies = [crate::shrink::Copy { file: "2.mp4".into(), new: Some(st.chunk_path("2.small")), bits: 1 }];
            assert!(!st.swap_footage(&copies, &|_| true).unwrap());
            // The player's word counts for the game, not for what the montage needs.
            assert_eq!((st.video_frees(&a.id, false).unwrap(), st.video_frees(&b.id, false).unwrap()), (1000, 0));
            st.delete_video(&a.id, false, false).unwrap();
            st.delete_session(&b.id).unwrap();
            assert!(st.load_session(&a.id).unwrap().footage_deleted && st.load_session(&b.id).is_err());
            assert_eq!(on_disk(&st, &files), [true, false, true, true]);
            assert!(side.exists());
            crate::montages::made(&st.root, "m1", failed).unwrap();
            st.prune_unreferenced(crate::clock::now_ms(), None, BUFFER_MS).unwrap();
            assert_eq!(on_disk(&st, &files), [false, false, false, true]);
            assert!(!side.exists());
            let _ = fs::remove_dir_all(&st.root);
        }
    }

    /// "Just the video": what the storage limit does, for this one game.
    #[test]
    fn deleting_just_the_video_keeps_the_rest() {
        let st = Store::new(&tmpdir("just_video")).unwrap();
        let mut a = game(&st, 1, &["1.mp4", "1b.mp4", "both.mp4"], true);
        let other = game(&st, 2, &["2.mp4"], true);
        // The second piece follows the first; the saved highlight is in it. The
        // third is the next game's too, as when one follows the other at once.
        for i in 1..3 {
            (a.chunks[i].start_ms, a.chunks[i].end_ms) = (a.chunks[i - 1].end_ms, a.chunks[i - 1].end_ms + 120_000);
        }
        st.edit(&other.id, |s| Ok(s.chunks.push(a.chunks[2].clone()))).unwrap();
        let at = a.chunks[1].start_ms + 60_000;
        a.marks = vec![crate::moments::Mark { at_ms: at, start_ms: at - 5_000, end_ms: at + 20_000, round: 0, title: "Yoink".into(), detail: String::new(), saved: true, vote: 0, name: None, sorts: vec![], let_go: false, by_app: false, missed: false, no_star: false, from_ms: None }];
        a.kept = true;
        st.save_session(&a).unwrap();
        let side = st.chunk_path(&crate::tracks::side_file("1.mp4", crate::tracks::SIDE[0]));
        fs::write(&side, vec![0u8; 70]).unwrap();
        // A file nobody lists: not of this game, so it isn't touched.
        fs::write(st.chunk_path("stray.mp4"), vec![0u8; 1000]).unwrap();
        st.add_chunk(ChunkRef::new("stray.mp4", 1, 2)).unwrap();
        let (was, bytes) = (numbers(&st), st.footage_bytes() - index_size(&st));
        // It says what goes, and that goes.
        assert_eq!(st.video_frees(&a.id, false).unwrap(), 1070);
        st.delete_video(&a.id, false, false).unwrap();
        assert_eq!(bytes - (st.footage_bytes() - index_size(&st)), 1070);
        let files = ["1.mp4", "1b.mp4", "both.mp4", "2.mp4", "stray.mp4"];
        assert_eq!(on_disk(&st, &files), [false, true, true, true, true]);
        assert!(!side.exists());
        let now = st.load_session(&a.id).unwrap();
        assert!(now.footage_deleted && !now.kept && now.marks == a.marks && !crate::postmatch::pending(&now));
        assert_eq!(now.chunks.iter().map(|c| c.file.as_str()).collect::<Vec<_>>(), ["1b.mp4"]);
        let mut then = was.clone();
        // No longer kept: a report leaves that out.
        then["reports"].as_array_mut().unwrap().iter_mut().filter(|r| r["id"] == *a.id).for_each(|r| drop(r.as_object_mut().unwrap().remove("kept")));
        then["list"].as_array_mut().unwrap().iter_mut().filter(|r| r["id"] == *a.id).for_each(|r| r["kept"] = false.into());
        assert_eq!(numbers(&st), then, "no number changes");
        // Only its stats: all else stays as it is, and it counts nowhere any more.
        let counted = |st: &Store| crate::progress::progress(&st.list_sessions()).games.iter().any(|g| g.id == a.id);
        let shown = |st: &Store| crate::progress::shown(&st.load_session(&a.id).unwrap());
        let before = counted(&st);
        st.delete_stats(&a.id).unwrap();
        let then = st.load_session(&a.id).unwrap();
        assert!(!counted(&st) && shown(&st).unread && shown(&st).no_stats && shown(&st).points.is_none());
        assert_eq!(serde_json::to_value(Session { no_stats: false, ..then }).unwrap(), serde_json::to_value(&now).unwrap());
        assert_eq!(on_disk(&st, &files), [false, true, true, true, true]);
        st.edit(&a.id, |s| Ok(s.no_stats = false)).unwrap();
        assert_eq!(counted(&st), before);
        // Once more: nothing left to do, and nothing breaks.
        assert_eq!(st.video_frees(&a.id, false).unwrap(), 0);
        st.delete_video(&a.id, false, false).unwrap();
        assert_eq!(on_disk(&st, &files), [false, true, true, true, true]);
        assert_eq!(st.load_session(&a.id).unwrap().chunks.len(), 1);
        assert!(!st.load_session(&other.id).unwrap().footage_deleted);
        // The next clean-up leaves the highlight its piece too.
        st.prune_unreferenced(crate::clock::now_ms(), None, BUFFER_MS).unwrap();
        // (The old file nobody lists is gone with it, as always.)
        assert_eq!(on_disk(&st, &files), [false, true, true, true, false]);
        // The saved highlight too, afterwards: its piece goes, the other game's stay, and no number changes.
        assert_eq!(st.video_frees(&a.id, true).unwrap(), 1000);
        st.delete_video(&a.id, true, false).unwrap();
        assert_eq!(on_disk(&st, &files), [false, false, true, true, false]);
        let now = st.load_session(&a.id).unwrap();
        assert!(now.chunks.is_empty() && !now.marks[0].saved && now.marks[0].let_go && serde_json::to_value(&now.matches).unwrap() == serde_json::to_value(&a.matches).unwrap());
        assert_eq!(st.video_frees(&a.id, true).unwrap(), 0);
        let _ = fs::remove_dir_all(&st.root);
    }

    /// "Clear older videos": every highlight that isn't saved is saved first, so none goes.
    #[test]
    fn clearing_older_videos_saves_every_highlight_first() {
        let st = Store::new(&tmpdir("clear_older")).unwrap();
        let mut a = game(&st, 1, &["1.mp4", "1b.mp4", "both.mp4"], true);
        let b = game(&st, 2, &["2.mp4"], true);
        for i in 1..3 {
            (a.chunks[i].start_ms, a.chunks[i].end_ms) = (a.chunks[i - 1].end_ms, a.chunks[i - 1].end_ms + 120_000);
        }
        st.save_session(&a).unwrap();
        // The third piece is also a newer game's, which stays.
        st.edit(&b.id, |s| Ok(s.chunks.push(a.chunks[2].clone()))).unwrap();
        // Three elims in a row in the second piece: a highlight nobody saved.
        let at = a.chunks[1].start_ms + 60_000;
        st.edit(&a.id, |s| {
            let g = crate::moments::tests::fights(1);
            let by = at - g.matches[0].events[0].t_ms;
            s.matches = g.matches;
            let m = &mut s.matches[0];
            (m.started_ms, m.ended_ms) = (s.started_ms, s.ended_ms);
            m.events.iter_mut().for_each(|e| e.t_ms += by);
            m.kills.iter_mut().for_each(|k| k.t_ms += by);
            Ok(())
        })
        .unwrap();
        let a = st.load_session(&a.id).unwrap();
        let found: Vec<_> = st.moments(&a).into_iter().filter(|m| m.watch && !m.rest).collect();
        assert!(!found.is_empty() && found.iter().all(|m| !m.saved), "there is a highlight to lose");
        let kept = game(&st, 3, &["3.mp4"], true);
        st.set_kept(&kept.id, true).unwrap();
        let unread = game(&st, 4, &["4.mp4"], false);
        let live = game(&st, 5, &["5.mp4"], true);
        st.edit(&live.id, |s| Ok(s.ended_ms = None)).unwrap();
        let ids = [&a, &kept, &unread, &live].map(|s| s.id.clone());
        let bytes = st.footage_bytes() - index_size(&st);
        // It says what goes, and that goes.
        assert_eq!(st.clear_frees(&ids).unwrap(), (1000, 1));
        assert!(st.load_session(&a.id).unwrap().marks.is_empty(), "asking changes nothing");
        assert_eq!(st.clear_videos(&ids).unwrap(), 1);
        assert_eq!(bytes - (st.footage_bytes() - index_size(&st)), 1000);
        assert_eq!(on_disk(&st, &["1.mp4", "1b.mp4", "both.mp4", "2.mp4", "3.mp4", "4.mp4", "5.mp4"]), [false, true, true, true, true, true, true]);
        let now = st.load_session(&a.id).unwrap();
        assert!(now.footage_deleted && serde_json::to_value(&now.matches).unwrap() == serde_json::to_value(&a.matches).unwrap());
        let left: Vec<_> = st.moments(&now).into_iter().filter(|m| m.watch && m.saved).map(|m| m.at_ms).collect();
        assert_eq!(left, found.iter().map(|m| m.at_ms).collect::<Vec<_>>(), "all of them still play");
        for s in [&kept, &unread, &live, &b] {
            assert!(!st.load_session(&s.id).unwrap().footage_deleted);
        }
        // Once more: nothing left to do.
        assert_eq!(st.clear_frees(&ids).unwrap(), (0, 0));
        assert_eq!(st.clear_videos(&ids).unwrap(), 0);
        let _ = fs::remove_dir_all(&st.root);
    }

    #[test]
    fn a_video_that_is_still_needed_is_not_deleted() {
        let st = Store::new(&tmpdir("video_needed")).unwrap();
        // Its stats aren't read yet, or it isn't over.
        let unread = game(&st, 1, &["1.mp4"], false);
        assert!(st.delete_video(&unread.id, true, false).is_err());
        let live = game(&st, 2, &["2.mp4"], true);
        st.edit(&live.id, |s| Ok(s.ended_ms = None)).unwrap();
        assert!(st.delete_video(&live.id, true, false).is_err());
        // The recorder's last file ended a moment ago: it goes a little later.
        let now = crate::clock::now_ms();
        let fresh = game(&st, 3, &["3.mp4"], true);
        st.edit(&fresh.id, |s| Ok((s.chunks[0].start_ms, s.chunks[0].end_ms) = (now - 60_000, now - 1_000))).unwrap();
        let mut index = st.chunk_index().unwrap();
        index.iter_mut().filter(|l| l.chunk.file == "3.mp4").for_each(|l| (l.chunk.start_ms, l.chunk.end_ms) = (now - 60_000, now - 1_000));
        st.save_chunks(&index).unwrap();
        st.delete_video(&fresh.id, false, false).unwrap();
        assert_eq!(on_disk(&st, &["1.mp4", "2.mp4", "3.mp4"]), [true, true, true]);
        st.prune_unreferenced(now + BUFFER_MS, None, BUFFER_MS).unwrap();
        assert_eq!(on_disk(&st, &["1.mp4", "2.mp4", "3.mp4"]), [true, true, false]);
        assert!(st.delete_video("no-such-game", false, false).is_err());
        let _ = fs::remove_dir_all(&st.root);
    }

    fn index_size(st: &Store) -> u64 {
        fs::metadata(st.chunks_dir().join("index.json")).map_or(0, |m| m.len())
    }

    #[test]
    fn with_kept_games_over_the_limit_each_new_game_stays_until_the_next() {
        let st = Store::new(&tmpdir("kept_full")).unwrap();
        let kept = game(&st, 1, &["kept.mp4"], true);
        st.set_kept(&kept.id, true).unwrap();
        let mut a = game(&st, 2, &["a.mp4"], false);
        assert!(st.enforce_cap(500, &[], None).unwrap().is_empty());
        // The next one is finished before the first was read: still nothing.
        let b = game(&st, 3, &["b.mp4"], false);
        assert!(st.enforce_cap(500, &[], None).unwrap().is_empty());
        a.read_problem = Some("read, one way or another".into());
        st.save_session(&a).unwrap();
        assert_eq!(st.enforce_cap(500, &[], None).unwrap(), [a.id]);
        assert_eq!(on_disk(&st, &["kept.mp4", "a.mp4", "b.mp4"]), [true, false, true]);
        assert!(!st.load_session(&b.id).unwrap().footage_deleted);
        let _ = fs::remove_dir_all(&st.root);
    }

    /// What the games page says goes next is what goes next.
    #[test]
    fn games_lose_their_footage_in_the_order_shown() {
        let st = Store::new(&tmpdir("order")).unwrap();
        for (h, read) in [(1, false), (2, true), (3, true), (4, true), (5, true), (6, true)] {
            game(&st, h, &[&format!("{h}.mp4")], read);
        }
        let id = |h: i64| Session::new(h * 3_600_000, "x").id;
        st.set_kept(&id(4), true).unwrap();
        let shown = |st: &Store| {
            let mut v: Vec<(usize, String)> = st.summaries().into_iter().filter_map(|s| Some((s.goes?, s.id))).collect();
            v.sort();
            v.into_iter().map(|(_, id)| id).collect::<Vec<_>>()
        };
        // The one still to be read after the others, the newest last.
        assert_eq!(shown(&st), [id(2), id(3), id(5), id(1), id(6)]);
        assert!(st.summaries().iter().all(|s| s.kept == (s.id == id(4))));
        // One at a time, each the first of those shown just before.
        for i in 0..4 {
            if i == 3 {
                game(&st, 1, &["1.mp4"], true);
            }
            let next = shown(&st).remove(0);
            let cap = st.footage_bytes() - 500;
            assert_eq!(st.enforce_cap(cap, &[], None).unwrap(), [next]);
        }
        assert_eq!(shown(&st), [id(6)]);
        let _ = fs::remove_dir_all(&st.root);
    }

    /// Every number of these games as the app shows them: the reports, the
    /// games list, the ranked history.
    fn numbers(st: &Store) -> serde_json::Value {
        let without = |mut v: serde_json::Value, names: &[&str]| {
            names.iter().for_each(|n| drop(v.as_object_mut().unwrap().remove(*n)));
            v
        };
        let reports: Vec<_> = st.list_sessions().iter().map(|s| without(serde_json::to_value(s).unwrap(), &["chunks", "footage_deleted"])).collect();
        // The moments are left out: they are there to play and clip.
        let list: Vec<_> = st.summaries().iter().map(|s| without(serde_json::to_value(s).unwrap(), &["footage_deleted", "footage_bytes", "goes", "moments", "rest"])).collect();
        serde_json::json!({ "reports": reports, "list": list, "ranked": st.ranked_history() })
    }

    /// Takes the footage off every game but the newest, and off that one too
    /// once another was finished: no number changes, not then and not when
    /// the app works its reports out again (a new version, ranked games).
    fn losing_footage_changes_no_number(was: &[Session], name: &str) {
        let with = Store::new(&tmpdir(&format!("{name}_with"))).unwrap();
        let without = Store::new(&tmpdir(&format!("{name}_without"))).unwrap();
        for st in [&with, &without] {
            for s in was {
                let mut s = s.clone();
                (s.kept, s.footage_deleted) = (false, false);
                if s.chunks.is_empty() {
                    s.chunks.push(ChunkRef::new(format!("{}.mp4", s.id), s.started_ms, s.ended_ms.unwrap()));
                }
                if crate::postmatch::pending(&s) {
                    s.read_problem = Some("read, one way or another".into());
                }
                for c in &s.chunks {
                    fs::write(st.chunk_path(&c.file), b"video").unwrap();
                    st.add_chunk(c.clone()).unwrap();
                }
                st.save_session(&s).unwrap();
            }
        }
        let before = numbers(&without);
        let last = was.iter().map(|s| s.started_ms).max().unwrap();
        let mut next = Session::new(last + 30 * 86_400_000, "x");
        next.ended_ms = Some(next.started_ms + 60_000);
        next.chunks.push(ChunkRef::new("next.mp4", next.started_ms, next.started_ms + 60_000));
        without.save_session(&next).unwrap();
        let taken = without.enforce_cap(0, &[], None).unwrap();
        assert_eq!(taken.len(), was.len());
        without.delete_session_file(&next.id).unwrap();
        assert!(without.list_sessions().iter().all(|s| s.footage_deleted && s.chunks.is_empty()));
        assert_eq!(numbers(&without), before);
        for st in [&with, &without] {
            for s in was {
                st.edit(&s.id, |s| Ok(s.logic = 0)).unwrap();
            }
            assert_eq!(st.upgrade_sessions().len(), was.len());
            st.heal_ranked();
        }
        assert_eq!(numbers(&without), numbers(&with));
        let _ = fs::remove_dir_all(&with.root);
        let _ = fs::remove_dir_all(&without.root);
    }

    #[test]
    fn a_game_keeps_every_number_without_its_footage() {
        losing_footage_changes_no_number(&[crate::edit::saved::game()], "numbers");
    }

    /// The same on real reports: KEEP_REPORTS is a copy of a `sessions`
    /// folder. Only their text is read; the footage is made up.
    #[test]
    #[ignore = "needs KEEP_REPORTS"]
    fn real_games_keep_every_number_without_their_footage() {
        let dir = PathBuf::from(std::env::var_os("KEEP_REPORTS").unwrap());
        let mut was: Vec<Session> = fs::read_dir(dir).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json")).map(|e| serde_json::from_slice(&fs::read(e.path()).unwrap()).unwrap()).collect();
        // A game still to be read has no numbers yet: it isn't taken.
        was.retain(|s| s.ended_ms.is_some() && !crate::postmatch::reading_rounds(s));
        println!("{} games, {} with ranked numbers", was.len(), was.iter().filter(|s| s.ranked.is_some()).count());
        losing_footage_changes_no_number(&was, "real");
    }

    #[test]
    fn a_report_that_cannot_be_read_keeps_what_it_may_need() {
        let st = Store::new(&tmpdir("unreadable")).unwrap();
        let old = game(&st, 1, &["old.mp4"], true);
        // Its list of files names one from another time.
        let hurt = game(&st, 100, &["hurt.mp4"], true);
        let far = ChunkRef::new("far.mp4", 0, 1);
        fs::write(st.chunk_path("far.mp4"), b"x").unwrap();
        st.add_chunk(far).unwrap();
        let near = game(&st, 101, &["near.mp4"], true);
        let later = game(&st, 200, &["later.mp4"], true);
        let newest = game(&st, 300, &["newest.mp4"], true);
        fs::write(st.chunk_path("stray.mp4"), b"x").unwrap();
        fs::File::options().write(true).open(st.chunk_path("stray.mp4")).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(7200)).unwrap();
        // Cut off in the middle, after a file's name.
        fs::write(st.session_path(&hurt.id), br#"{"id":"x","chunks":[{"file":"far.mp4""#).unwrap();
        assert!(st.report_problem().unwrap().contains(&hurt.id));
        // The game near it isn't in line: its files may be the other's too.
        let goes: Vec<String> = st.summaries().into_iter().filter(|s| s.goes.is_some()).map(|s| s.id).collect();
        assert_eq!(goes, [newest.id.clone(), later.id.clone(), old.id.clone()]);
        assert_eq!(st.enforce_cap(0, &[], None).unwrap(), [old.id, later.id]);
        let files = ["old.mp4", "far.mp4", "hurt.mp4", "near.mp4", "later.mp4", "newest.mp4", "stray.mp4"];
        assert_eq!(on_disk(&st, &files), [false, true, true, true, false, true, true]);
        assert!(!st.load_session(&near.id).unwrap().footage_deleted);
        // As a power cut leaves it: only its name says when it was.
        fs::write(st.session_path(&hurt.id), vec![0u8; 4096]).unwrap();
        st.prune_unreferenced(i64::MAX, None, 0).unwrap();
        assert_eq!(on_disk(&st, &files), [false, false, true, true, false, true, true]);
        // Only such a one can be removed, and then the footage no game needs
        // goes as usual.
        assert_eq!(st.damaged(), [hurt.id.clone()]);
        assert!(st.remove_damaged(&newest.id).is_err() && st.load_session(&newest.id).is_ok());
        st.remove_damaged(&hurt.id).unwrap();
        assert!(st.damaged().is_empty());
        assert!(st.report_problem().is_none());
        st.prune_unreferenced(i64::MAX, None, 0).unwrap();
        assert_eq!(on_disk(&st, &files), [false, false, false, true, false, true, false]);
        let _ = fs::remove_dir_all(&st.root);
    }

    #[test]
    fn reports_read_at_once_come_in_the_order_asked() {
        let st = Store::new(&tmpdir("at-once")).unwrap();
        let mut files: Vec<PathBuf> = (0..40).map(|i| st.session_path(&game(&st, i, &[], true).id)).collect();
        files.insert(17, st.session_path("not-there"));
        fs::write(&files[30], b"{").unwrap();
        let ids: Vec<Option<String>> = at_once(files.iter().collect(), read_report).into_iter().map(|r| r.ok().map(|s| s.id)).collect();
        let want: Vec<Option<String>> = files.iter().enumerate().map(|(i, p)| (i != 17 && i != 30).then(|| p.file_stem().unwrap().to_string_lossy().into_owned())).collect();
        assert_eq!(ids, want);
        assert!(at_once(Vec::<u8>::new(), |x| x).is_empty());
        // Asked by a background job, all of it stays in the background.
        let seen = std::thread::spawn(|| {
            crate::readahead::low_priority();
            at_once((0..40).collect(), |_| {
                std::thread::sleep(std::time::Duration::from_millis(2));
                unsafe { GetThreadPriority(GetCurrentThread()) }
            })
        });
        assert_eq!(seen.join().unwrap(), [windows::Win32::System::Threading::THREAD_PRIORITY_LOWEST.0; 40]);
        let _ = fs::remove_dir_all(&st.root);
    }

    #[test]
    fn nothing_is_deleted_while_a_report_says_nothing_at_all() {
        let st = Store::new(&tmpdir("unknown")).unwrap();
        let g = game(&st, 1, &["g.mp4"], true);
        game(&st, 9, &["newest.mp4"], true);
        fs::write(st.sessions_dir().join("a name of its own.json"), vec![0u8; 4096]).unwrap();
        assert!(st.prune_unreferenced(i64::MAX, None, 0).unwrap_err().to_string().contains("a name of its own"));
        assert!(st.enforce_cap(0, &[], None).is_err());
        st.delete_session(&g.id).unwrap();
        assert_eq!(on_disk(&st, &["g.mp4", "newest.mp4"]), [true, true]);
        let _ = fs::remove_dir_all(&st.root);
    }

    /// Opens a file as another program does that shares this much of it (0:
    /// nothing, 1: reading), and lets go of it after `ms`.
    fn held(p: &Path, share: u32, ms: u64) -> std::thread::JoinHandle<()> {
        use std::os::windows::fs::OpenOptionsExt;
        let f = fs::OpenOptions::new().read(true).share_mode(share).open(p).unwrap();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(ms));
            drop(f);
        })
    }

    #[test]
    fn a_file_another_program_holds_for_a_moment_is_still_saved() {
        let st = Store::new(&tmpdir("held")).unwrap();
        let mut g = game(&st, 1, &["a.mp4"], true);
        let free = held(&st.session_path(&g.id), 1, 300);
        g.notes.push("saved".into());
        st.save_session(&g).unwrap();
        assert_eq!(st.load_session(&g.id).unwrap().notes, ["saved"]);
        free.join().unwrap();
        // The list of files, not even readable meanwhile: nothing in it is lost.
        let free = held(&st.chunks_dir().join("index.json"), 0, 300);
        game(&st, 2, &["b.mp4"], true);
        assert_eq!(st.load_chunks().iter().map(|c| c.file.as_str()).collect::<Vec<_>>(), ["a.mp4", "b.mp4"]);
        free.join().unwrap();
        let _ = fs::remove_dir_all(&st.root);
    }

    #[test]
    fn a_report_another_program_holds_for_a_moment_is_still_there() {
        let st = Store::new(&tmpdir("held_report")).unwrap();
        let (a, b) = (game(&st, 1, &["a.mp4"], true), game(&st, 2, &["b.mp4"], true));
        st.prune_unreferenced(b.ended_ms.unwrap(), None, 0).unwrap();
        // Its game was gone from the list, and "can't be read".
        let free = held(&st.session_path(&a.id), 0, 300);
        assert_eq!((st.list_sessions().len(), st.damaged().len(), st.report_problem()), (2, 0, None));
        free.join().unwrap();
        // Deleted just then, its video stayed for good, as one of a game that went missing.
        let free = held(&st.session_path(&a.id), 0, 300);
        st.delete_session(&a.id).unwrap();
        free.join().unwrap();
        assert_eq!((st.report_problem(), st.chunk_path("a.mp4").exists(), st.chunk_path("b.mp4").exists()), (None, false, true));
        let _ = fs::remove_dir_all(&st.root);
    }

    #[test]
    fn a_file_finished_while_old_ones_are_deleted_stays_listed() {
        let st = Store::new(&tmpdir("race_index")).unwrap();
        let now = crate::clock::now_ms();
        let names: Vec<String> = (0..60).map(|i| format!("new{i}.mp4")).collect();
        std::thread::scope(|sc| {
            sc.spawn(|| {
                for n in &names {
                    fs::write(st.chunk_path(n), b"x").unwrap();
                    st.add_chunk(ChunkRef::new(n.clone(), now - 1_000, now)).unwrap();
                }
            });
            sc.spawn(|| {
                for i in 0..60 {
                    let old = format!("old{i}.mp4");
                    fs::write(st.chunk_path(&old), b"x").unwrap();
                    let _ = st.delete_session("another");
                }
            });
        });
        let listed: std::collections::HashSet<String> = st.load_chunks().into_iter().map(|c| c.file).collect();
        assert_eq!(names.iter().filter(|n| !listed.contains(*n)).count(), 0);
        let _ = fs::remove_dir_all(&st.root);
    }

    #[test]
    fn changes_made_at_the_same_time_all_stand() {
        let st = Store::new(&tmpdir("race_edit")).unwrap();
        let g = game(&st, 1, &["g.mp4"], true);
        std::thread::scope(|sc| {
            for who in ["player", "reader"] {
                let (st, g) = (&st, &g);
                sc.spawn(move || (0..40).for_each(|i| drop(st.edit(&g.id, |s| Ok(s.notes.push(format!("{who} {i}")))).unwrap())));
            }
            sc.spawn(|| (0..40).for_each(|_| drop(st.upgrade_sessions())));
        });
        assert_eq!(st.load_session(&g.id).unwrap().notes.len(), 80);
        let _ = fs::remove_dir_all(&st.root);
    }

    /// On a player's PC nothing is left of any of these: a game that was no game,
    /// one left early or with no rounds, one that couldn't be read, and the practice
    /// range or a mode that isn't recorded (no report at all).
    #[test]
    fn no_pictures_pile_up_whatever_became_of_the_game() {
        let st = Store::new(&tmpdir("no_pics_left")).unwrap();
        fs::create_dir_all(st.feed_dir()).unwrap();
        game(&st, 10, &["read.mp4"], true);
        let mut lost = game(&st, 20, &["lost.mp4"], false);
        lost.read_problem = Some("The recording couldn't be read after 3 tries".into());
        st.save_session(&lost).unwrap();
        let mut early = game(&st, 30, &[], true);
        early.matches.clear();
        st.save_session(&early).unwrap();
        for hour in [10, 20, 30, 40] {
            for (kind, _) in crate::feedpics::KINDS {
                fs::write(st.feed_dir().join(crate::feedpics::file_name(hour * 3_600_000 + 50_000, kind)), b"x").unwrap();
            }
        }
        for id in [&lost.id, &early.id] {
            put_still(&st, id, 30 * 3_600_000 + 90_000);
        }
        let left = || fs::read_dir(st.feed_dir()).unwrap().count() + fs::read_dir(st.root.join("stills")).unwrap().count();
        assert_eq!(left(), 10);
        st.prune_orphan_stills((40 + 49) * 3_600_000);
        assert_eq!(left(), 0);
        let _ = fs::remove_dir_all(&st.root);
    }

    #[test]
    fn pictures_of_a_game_not_read_yet_are_kept() {
        let st = Store::new(&tmpdir("pending_pics")).unwrap();
        fs::create_dir_all(st.feed_dir()).unwrap();
        let (unread, _) = (game(&st, 10, &["a.mp4"], false), game(&st, 20, &["b.mp4"], true));
        for hour in [10, 20, 30] {
            fs::write(st.feed_dir().join(crate::feedpics::file_name(hour * 3_600_000 + 50_000, 'k')), b"x").unwrap();
        }
        put_still(&st, &unread.id, 10 * 3_600_000 + 90_000);
        st.prune_orphan_stills(30 * 86_400_000);
        let left: Vec<i64> = st.feed_in(i64::MIN, i64::MAX).into_iter().map(|(t, ..)| t / 3_600_000).collect();
        assert_eq!(left, [10]);
        assert!(st.stills_dir(&unread.id).exists());
        let _ = fs::remove_dir_all(&st.root);
    }

    /// The owner, 1 January: "we should test what deleteing random games actually breaks".
    /// Real games (`DELETES_IN`, only read), in a folder of its own (`DELETES_OUT`) with an empty
    /// file for each video: deleted one after the other, each in a random way. After each one
    /// no other report may have changed, no video a game still lists may be gone, and all that
    /// counts over the games has to come out as if the deleted ones had never been there.
    /// cargo test --lib -- --ignored random_deletes_hurt_no_other_game
    #[test]
    #[ignore]
    fn random_deletes_hurt_no_other_game() {
        let [from, out] = ["DELETES_IN", "DELETES_OUT"].map(|k| std::path::PathBuf::from(std::env::var(k).unwrap()));
        for seed in 1u64..=12 {
            let root = out.join(format!("run{seed}"));
            assert!(!root.exists(), "a new folder");
            let store = Store { root: root.clone() };
            std::fs::create_dir_all(root.join("sessions")).unwrap();
            std::fs::create_dir_all(store.chunks_dir()).unwrap();
            for e in std::fs::read_dir(from.join("sessions")).unwrap().flatten() {
                std::fs::copy(e.path(), root.join("sessions").join(e.file_name())).unwrap();
            }
            for c in store.list_sessions().iter().flat_map(|s| &s.chunks) {
                std::fs::write(store.chunk_path(&c.file), b"x").unwrap();
                store.add_chunk(c.clone()).unwrap();
            }
            store.prune_unreferenced(crate::clock::now_ms(), None, 0).unwrap(); // knows whose they are now
            let text = |id: &str| std::fs::read(store.root.join("sessions").join(format!("{id}.json"))).unwrap();
            let all: Vec<String> = store.list_sessions().iter().map(|s| s.id.clone()).collect();
            let mut left = all.clone();
            let mut n = seed * 7919;
            let mut rnd = |k: usize| { n = n * 48271 % 2147483647; n as usize % k };
            let (mut whole, mut steps, mut ranks) = (0, 0, 0);
            while !left.is_empty() {
                let id = left[rnd(left.len())].clone();
                let before: Vec<(String, Vec<u8>)> = left.iter().filter(|x| **x != id).map(|x| (x.clone(), text(x))).collect();
                let way = if steps > 60 { 0 } else { rnd(5) };
                let done = match way {
                    0 | 1 => { left.retain(|x| *x != id); whole += 1; store.delete_session(&id) }
                    2 => store.delete_stats(&id),
                    3 => store.delete_video(&id, false, false),
                    _ => store.delete_video(&id, true, false),
                };
                done.unwrap_or_else(|e| panic!("run {seed}, {id}, way {way}: {e:#}"));
                steps += 1;
                for (x, was) in &before {
                    assert!(text(x) == *was, "run {seed}: deleting {id} ({way}) changed {x}");
                }
                let now = store.list_sessions();
                assert_eq!(now.len(), left.len(), "run {seed}: {id} ({way})");
                for c in now.iter().flat_map(|s| &s.chunks) {
                    assert!(store.chunk_path(&c.file).exists(), "run {seed}: {} went with {id} ({way})", c.file);
                }
                // What the pages show over all of them is made of those that are left.
                let sums = store.summaries();
                assert_eq!(sums.len(), left.len());
                let p = serde_json::to_value(crate::progress::progress(&now)).unwrap();
                assert!(!p.to_string().contains("null,null,null,null"), "{p}");
                let h = store.ranked_history();
                // Your rank moved in a deleted game too: its line stays, without a report to open.
                assert!(h.iter().all(|e| e.has_report == left.contains(&e.id)), "run {seed}: the history after {id}");
                assert!(h.len() >= ranks, "run {seed}: {id} took its rank along");
                ranks = h.len();
                // The same from a folder that never had the others.
                if steps % 20 == 0 {
                    let clean = Store { root: out.join("clean") };
                    let _ = std::fs::remove_dir_all(&clean.root);
                    std::fs::create_dir_all(clean.root.join("sessions")).unwrap();
                    for x in &left { std::fs::write(clean.root.join("sessions").join(format!("{x}.json")), text(x)).unwrap(); }
                    assert_eq!(serde_json::to_value(crate::progress::progress(&clean.list_sessions())).unwrap(), p);
                }
            }
            store.prune_unreferenced(crate::clock::now_ms(), None, 0).unwrap();
            let rest: Vec<_> = std::fs::read_dir(store.chunks_dir()).unwrap().flatten().map(|e| e.file_name()).filter(|f| f != "index.json").collect();
            assert!(rest.is_empty(), "run {seed}: no game is left, but {} files are: {:?}", rest.len(), rest.iter().take(3).collect::<Vec<_>>());
            println!("run {seed}: {steps} deletes, {whole} of {} games whole, no file left", all.len());
        }
    }
}
