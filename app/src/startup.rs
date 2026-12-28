//! Windows' start entry for "Finish reading games when my PC starts": one
//! value of this app's own among the current user's Run entries. The engine
//! keeps it there only while the switch is on and a game waits (see
//! `lifecycle::wants_start_entry`), so on other days nothing starts at all.
//! One with an old name of the app is taken away first, so there are never two.

use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW};
use windows::core::{HSTRING, PCWSTR, w};

use crate::identity::{APP_NAME, OLD_APP_NAMES};

const RUN_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");

/// Where the start entry is kept. The engine has `NoEntry` unless it's given
/// the real one, so no test can touch Windows' own.
pub trait StartEntry: Send {
    /// There, starting `command`, or not there.
    fn set(&self, command: Option<&str>) -> anyhow::Result<()>;
}

pub struct NoEntry;

impl StartEntry for NoEntry {
    fn set(&self, _: Option<&str>) -> anyhow::Result<()> {
        Ok(())
    }
}

/// The real one.
pub struct WindowsRun;

impl StartEntry for WindowsRun {
    fn set(&self, command: Option<&str>) -> anyhow::Result<()> {
        for (name, command) in steps(command) {
            let name = HSTRING::from(name);
            let r = unsafe {
                match command {
                    Some(c) => {
                        let v: Vec<u16> = c.encode_utf16().chain([0]).collect();
                        RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, &name, REG_SZ.0, Some(v.as_ptr() as *const _), (v.len() * 2) as u32)
                    }
                    None => match RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, &name) {
                        ERROR_FILE_NOT_FOUND => continue,
                        r => r,
                    },
                }
            };
            r.ok()?;
        }
        Ok(())
    }
}

/// The names to go through, in order, and what each is to start (None: it
/// goes). The next is only done once the one before it worked.
fn steps(command: Option<&str>) -> [(&'static str, Option<&str>); 4] {
    [(OLD_APP_NAMES[0], None), (OLD_APP_NAMES[1], None), (OLD_APP_NAMES[2], None), (APP_NAME, command)]
}

/// What the entry starts: this app, to catch up.
pub fn command(exe: &std::path::Path) -> String {
    format!(r#""{}" {}"#, exe.display(), crate::lifecycle::CATCH_UP_ARG)
}

#[cfg(test)]
mod tests {
    /// Whatever was there before, under any name: one entry at most, and
    /// it has the new name.
    #[test]
    fn an_entry_with_the_old_name_is_taken_over() {
        for before in [vec![], vec!["Finals Tracker"], vec!["THE FINALS Post Game"], vec!["THE FINALS Showcase"], vec!["Showcase"], vec!["Finals Tracker", "THE FINALS Post Game", "THE FINALS Showcase", "Showcase"]] {
            for command in [Some("x --catch-up"), None] {
                let mut there: std::collections::BTreeMap<&str, &str> = before.iter().map(|n| (*n, "old")).collect();
                for (name, c) in super::steps(command) {
                    match c {
                        Some(c) => there.insert(name, c),
                        None => there.remove(name),
                    };
                }
                assert_eq!(there.into_iter().collect::<Vec<_>>(), command.map(|c| ("Showcase", c)).into_iter().collect::<Vec<_>>(), "{before:?}");
            }
        }
    }

    #[test]
    fn the_entry_starts_the_app_to_catch_up() {
        let c = super::command(std::path::Path::new(r"C:\Users\A B\Finals Tracker\finals-tracker.exe"));
        assert_eq!(c, r#""C:\Users\A B\Finals Tracker\finals-tracker.exe" --catch-up"#);
    }
}
