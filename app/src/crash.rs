//! When the app closed by itself: a line on Home offers a short note about it,
//! which the player can copy and send. Nothing is sent by the app.
//!
//! While the app runs there is a mark in its folder. Leaving the normal way
//! takes it away (`left`). Still there at the next start, it crashed or was
//! ended from outside: the end of the log is put aside then, before the new
//! start writes on. Signing out or shutting down the PC ends the app too, but
//! that is no crash: the mark has the number of the sign-in, and it is another
//! one after that. So does another version, whose installer closed this one.
//!
//! All of it is about the app itself. Nothing here looks at another program.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::store::write_atomic;

const MARK: &str = "running.json";
const CRASHED: &str = "crashed.json";
/// What is kept of the log. The last minutes are what counts.
const LOG_BYTES: usize = 60_000;

#[derive(Serialize, Deserialize, PartialEq, Debug)]
struct Mark {
    sign_in: String,
    version: String,
}

/// What is known of the last time it closed by itself.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Crashed {
    pub version: String,
    /// When the log had its last line.
    pub at_ms: i64,
    pub log: String,
}

/// The number Windows gave this sign-in: a new one each time somebody signs in.
/// None if it can't say, and then nothing is ever called a crash.
fn sign_in() -> Option<String> {
    use windows::Win32::Security::{GetTokenInformation, TOKEN_STATISTICS, TokenStatistics};
    // What Windows calls GetCurrentProcessToken(): this app's own, always there.
    let own = windows::Win32::Foundation::HANDLE(-4isize as *mut _);
    let (mut t, mut n) = (TOKEN_STATISTICS::default(), 0u32);
    unsafe { GetTokenInformation(own, TokenStatistics, Some(&mut t as *mut _ as *mut _), size_of::<TOKEN_STATISTICS>() as u32, &mut n) }.ok()?;
    Some(format!("{:x}-{:x}", t.AuthenticationId.HighPart, t.AuthenticationId.LowPart))
}

/// The app starts, and no other copy of it runs. To be called before this start
/// writes into the log.
pub fn began(dir: &Path, version: &str, log: &Path) {
    if let Some(now) = sign_in() {
        began_as(dir, Mark { sign_in: now, version: version.into() }, log);
    }
}

fn began_as(dir: &Path, now: Mark, log: &Path) {
    let was: Option<Mark> = std::fs::read(dir.join(MARK)).ok().and_then(|b| serde_json::from_slice(&b).ok());
    if was.as_ref() == Some(&now) {
        let read = |p: &Path| std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let at = std::fs::metadata(log).and_then(|m| m.modified()).map(chrono::DateTime::<chrono::Utc>::from).unwrap_or_else(|_| chrono::Utc::now());
        let mut said = read(log);
        // The log was put aside a moment before, because it had got too big.
        if said.len() < LOG_BYTES {
            said.insert_str(0, &read(&log.with_extension("old.log")));
        }
        let it = Crashed { version: now.version.clone(), at_ms: at.timestamp_millis(), log: crate::feedback::log_end(&said, LOG_BYTES).into() };
        save(&dir.join(CRASHED), &it);
    }
    save(&dir.join(MARK), &now);
}

fn save(to: &Path, what: &impl Serialize) {
    if let Err(e) = serde_json::to_vec(what).map_err(anyhow::Error::from).and_then(|b| write_atomic(to, &b)) {
        log::warn!("couldn't note that the app runs: {e:#}");
    }
}

/// The app leaves the normal way.
pub fn left(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(MARK));
}

/// The crash nobody has answered yet.
pub fn asks(dir: &Path) -> Option<Crashed> {
    std::fs::read(dir.join(CRASHED)).ok().and_then(|b| serde_json::from_slice(&b).ok())
}

/// The player copied the note or doesn't want to: it isn't asked again.
pub fn answered(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(CRASHED));
}

const FILE: &str = "Showcase crash note";

/// Writes the note to `dir`, in place of the last one.
pub fn write(dir: &Path, it: &Crashed, text: &str) -> anyhow::Result<PathBuf> {
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if f.file_name().to_str().is_some_and(|n| n.starts_with(FILE) && n.ends_with(".txt")) {
            let _ = std::fs::remove_file(f.path());
        }
    }
    let out = dir.join(format!("{FILE}{}.txt", when(it).format(" - %b %-d, %-I.%M %p")));
    write_atomic(&out, text.as_bytes())?;
    Ok(out)
}

pub(crate) fn when(it: &Crashed) -> chrono::DateTime<chrono::Local> {
    chrono::DateTime::from_timestamp_millis(it.at_ms).unwrap_or_default().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("finals_crash_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn mark(sign_in: &str, version: &str) -> Mark {
        Mark { sign_in: sign_in.into(), version: version.into() }
    }

    #[test]
    fn windows_has_a_number_for_this_sign_in() {
        assert!(sign_in().is_some_and(|s| s.len() > 2));
        assert_eq!(sign_in(), sign_in());
    }

    #[test]
    fn only_an_app_that_closed_by_itself_asks() {
        let d = dir("asks");
        let log = d.join("app.log");
        std::fs::write(&log, "one\nthe last line\n").unwrap();
        // The first start ever, and one after leaving the normal way.
        began_as(&d, mark("1", "0.7.3"), &log);
        assert_eq!(asks(&d), None);
        left(&d);
        began_as(&d, mark("1", "0.7.3"), &log);
        assert_eq!(asks(&d), None);
        // Signed out, or the PC shut down, while it ran.
        began_as(&d, mark("2", "0.7.3"), &log);
        assert_eq!(asks(&d), None);
        // The setup of another version closed it.
        began_as(&d, mark("2", "0.7.4"), &log);
        assert_eq!(asks(&d), None);
        // It crashed.
        began_as(&d, mark("2", "0.7.4"), &log);
        let it = asks(&d).unwrap();
        assert_eq!((it.version.as_str(), it.log.as_str()), ("0.7.4", "one\nthe last line\n"));
        assert!((chrono::Utc::now().timestamp_millis() - it.at_ms).abs() < 60_000);
        // Asked until there is an answer, also after closing normally.
        left(&d);
        began_as(&d, mark("2", "0.7.4"), &log);
        assert!(asks(&d).is_some());
        answered(&d);
        assert_eq!(asks(&d), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_damaged_mark_is_no_crash() {
        let d = dir("damaged");
        std::fs::write(d.join(MARK), "{").unwrap();
        std::fs::write(d.join(CRASHED), "").unwrap();
        began_as(&d, mark("1", "0.7.3"), &d.join("none.log"));
        assert_eq!(asks(&d), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn there_is_one_note_and_it_says_from_when() {
        let d = dir("note");
        std::fs::write(d.join("Showcase crash note - Dec 1, 1.00 AM.txt"), "old").unwrap();
        std::fs::write(d.join("settings.json"), "{}").unwrap();
        let at = chrono::NaiveDate::from_ymd_opt(2026, 12, 31).unwrap().and_hms_opt(21, 5, 0).unwrap().and_local_timezone(chrono::Local).unwrap();
        let out = write(&d, &Crashed { version: "0.7.3".into(), at_ms: at.timestamp_millis(), log: String::new() }, "new").unwrap();
        assert_eq!(out.file_name().unwrap().to_str(), Some("Showcase crash note - Dec 31, 9.05 PM.txt"));
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 2);
        let _ = std::fs::remove_dir_all(&d);
    }
}
