//! The app's own name and the Windows names it claims, so it never shares
//! settings, recordings, a lock or a startup entry with an installed Finals
//! Replay.
//!
//! Until 2026-12-22 the app was called "Finals Tracker", then for a day "THE
//! FINALS Post Game", then until 2026-12-24 "THE FINALS Showcase" (those two
//! never in an installer that anyone ran). Only what people see was renamed
//! (here, `tauri.conf.json`, `ui`, `installer-hooks.nsh`). The settings
//! folder, the lock and the signals, the exe's file name and the bundle
//! identifier (the window's own data) keep the old name on purpose: the
//! settings and games carry over with nothing moved, and an older version and
//! this one share one lock, so they never run side by side.

use windows::core::{PCWSTR, w};

/// A build for trying out an update beside the installed app (feature
/// `update-test`, never on by itself): it has names of its own for everything
/// below, so the two never touch each other's settings, games or lock.
const TEST: bool = cfg!(feature = "update-test");

/// The name people see: window title, tray, setup.
pub const APP_NAME: &str = if TEST { "Showcase Update Test" } else { "Showcase" };
/// What it was called before, oldest first: only to take over what has these
/// names.
pub const OLD_APP_NAMES: [&str; 3] = if TEST { ["Showcase Update Test 1", "Showcase Update Test 2", "Showcase Update Test 3"] } else { ["Finals Tracker", "THE FINALS Post Game", "THE FINALS Showcase"] };
/// Folder under %APPDATA% for settings and logs (the old name, see above).
pub const CONFIG_DIR: &str = if TEST { "FinalsUpdateTest" } else { "FinalsTracker" };
/// Default folder under the user's Videos for recordings. One with an old
/// name goes on being used where it is (`settings::first_folder`).
pub const RECORDINGS_DIR: &str = APP_NAME;
/// Held for the life of the process: one copy at a time, whichever version.
pub const MUTEX: PCWSTR = if TEST { w!("Local\\FinalsUpdateTestSingleInstance") } else { w!("Local\\FinalsTrackerSingleInstance") };
/// Another launch sets this to ask the running copy to show its window.
pub const SHOW_EVENT: PCWSTR = if TEST { w!("Local\\FinalsUpdateTestShow") } else { w!("Local\\FinalsTrackerShow") };


/// Exists while the running copy is closing. Set by a copy started meanwhile,
/// which waits its turn: the closing one leaves the rest for it.
pub const LEAVING_EVENT: PCWSTR = if TEST { w!("Local\\FinalsUpdateTestLeaving") } else { w!("Local\\FinalsTrackerLeaving") };

/// Set by a copy started with the game, while it finds the app running: THE
/// FINALS is on its way. The running one stays for it; one that only finishes
/// the reading makes way at once.
pub const GAME_COMING_EVENT: PCWSTR = if TEST { w!("Local\\FinalsUpdateTestGameComing") } else { w!("Local\\FinalsTrackerGameComing") };

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_never_matches_finals_replay() {
        assert!(crate::settings::config_dir().ends_with("FinalsTracker"));
        for s in [APP_NAME, CONFIG_DIR, RECORDINGS_DIR].into_iter().chain(OLD_APP_NAMES) {
            assert!(!s.to_lowercase().replace(' ', "").contains("finalsreplay"));
        }
    }

    /// The versions up to 2026-12-22 hold these very names (the installed one
    /// of 2026-12-03 has the lock and the show signal): change one, and an old
    /// and a new version record the same game side by side.
    #[test]
    fn older_versions_and_this_one_share_one_lock() {
        let names = [MUTEX, SHOW_EVENT, LEAVING_EVENT, GAME_COMING_EVENT].map(|n| unsafe { n.to_string() }.unwrap());
        assert_eq!(names, ["SingleInstance", "Show", "Leaving", "GameComing"].map(|n| format!(r"Local\FinalsTracker{n}")));
        assert_eq!(CONFIG_DIR, "FinalsTracker");
        assert!(!TEST && RECORDINGS_DIR == "Showcase");
    }

    /// One name, everywhere people see it, and the exe and the window's data
    /// where they were.
    #[test]
    fn the_name_is_the_same_everywhere() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let read = |f: &str| std::fs::read_to_string(dir.join(f)).unwrap();
        let conf: serde_json::Value = serde_json::from_str(&read("tauri.conf.json")).unwrap();
        assert_eq!(conf["productName"], APP_NAME);
        assert_eq!(conf["app"]["windows"][0]["title"], APP_NAME);
        assert_eq!(conf["identifier"], "com.finalstracker.app");
        assert_eq!(env!("CARGO_PKG_NAME"), "finals-tracker");
        // In the top bar part of it may be bold.
        let page = read("../ui/index.html").replace("<b>", "").replace("</b>", "");
        assert!(page.contains(&format!("<title>{APP_NAME}</title>")) && page.contains(&format!("<span>{APP_NAME}</span>")));
        assert!(read("../README.md").starts_with(&format!("![{APP_NAME}]")));
        let hooks = read("installer-hooks.nsh");
        assert!(hooks.contains(&format!("!define NEW_NAME \"{APP_NAME}\"")) && hooks.contains(&format!("!define OLD_NAME \"{}\"", OLD_APP_NAMES[0])));
        for f in ["tauri.conf.json", "../ui/index.html", "../ui/app.js", "../ui/settings.js"] {
            let text = read(f).replace("// Finals Tracker", "").replace("<b>", "");
            assert!(OLD_APP_NAMES.iter().all(|old| !text.contains(old)), "{f} still has an old name");
        }
    }
}
