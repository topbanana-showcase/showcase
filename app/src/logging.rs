//! Minimal logger: stderr plus an optional rolling log file.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::Mutex;

struct Logger {
    file: Mutex<Option<(File, PathBuf)>>,
    /// See `alone`.
    alone: AtomicBool,
}

static LOGGER: Logger = Logger { file: Mutex::new(None), alone: AtomicBool::new(false) };

/// A log bigger than this is put aside, and a new one begun.
const MAX_BYTES: u64 = 5_000_000;

fn open(p: &Path) -> Option<File> {
    std::fs::OpenOptions::new().create(true).append(true).open(p).ok()
}

impl Logger {
    fn write(&self, line: &str) {
        let mut file = self.file.lock();
        let Some((f, path)) = file.as_mut() else { return };
        if self.alone.load(Ordering::Relaxed) && f.metadata().is_ok_and(|m| m.len() > MAX_BYTES) {
            let _ = std::fs::rename(&*path, path.with_extension("old.log"));
            if let Some(new) = open(path) {
                *f = new;
            }
        }
        let _ = f.write_all(line.as_bytes());
    }
}

impl log::Log for Logger {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::Level::Info
    }
    fn log(&self, r: &log::Record) {
        // The updater's own lines have its address in them, which is private;
        // `updates` says what matters.
        if !self.enabled(r.metadata()) || r.target().starts_with("tauri_plugin_updater") {
            return;
        }
        let line = format!("{} [{}] {}\n", chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"), r.level(), r.args());
        eprint!("{line}");
        self.write(&line);
    }
    fn flush(&self) {
        if let Some((f, _)) = self.file.lock().as_mut() {
            let _ = f.flush();
        }
    }
}

/// This is the one copy of the app that runs, so the log is its own to put aside
/// (a copy that only finds the other one running writes a line and leaves).
pub fn alone() {
    LOGGER.alone.store(true, Ordering::Relaxed);
}

/// Initialise logging. If `file` is given, append there.
pub fn init(file: Option<&Path>) {
    if let Some(p) = file {
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        *LOGGER.file.lock() = open(p).map(|f| (f, p.to_path_buf()));
    }
    let _ = log::set_logger(&LOGGER);
    log::set_max_level(log::LevelFilter::Info);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_copy_that_runs_begins_a_new_log() {
        let dir = std::env::temp_dir().join(format!("finals_log_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (path, old) = (dir.join("app.log"), dir.join("app.old.log"));
        std::fs::write(&path, vec![b'x'; MAX_BYTES as usize + 1]).unwrap();
        let copy = |alone| Logger { file: Mutex::new(open(&path).map(|f| (f, path.clone()))), alone: AtomicBool::new(alone) };
        let (runs, second) = (copy(true), copy(false));
        second.write("already running\n");
        assert!(!old.exists());
        // It got too big since the start: also then.
        runs.write("one\n");
        runs.write("two\n");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\ntwo\n");
        assert!(std::fs::read_to_string(&old).unwrap().ends_with("xalready running\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
