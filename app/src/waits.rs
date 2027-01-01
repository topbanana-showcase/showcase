//! Short waits stay short while the app works behind the scenes. With its window
//! minimised or covered, Windows may stretch each of a program's shorter waits to about
//! 15 ms, and the video card is waited for thousands of times: two files took 38 s
//! to be made smaller instead of 8. Asked for only while something is made or
//! read, and given back after. It changes no priority.

use std::cell::Cell;
use std::marker::PhantomData;

use parking_lot::Mutex;

#[derive(Default)]
struct Asked {
    /// Works going on that want it.
    works: u32,
    /// Those of them that stand still while a game is played (`clip::hold`).
    still: u32,
}

impl Asked {
    /// Tells `windows` only when it becomes another than before.
    fn change(&mut self, by: impl FnOnce(&mut Self), windows: impl FnOnce(bool)) {
        let was = self.on();
        by(self);
        if self.on() != was {
            windows(self.on());
        }
    }

    fn on(&self) -> bool {
        self.works > self.still
    }
}

static ASKED: Mutex<Asked> = Mutex::new(Asked { works: 0, still: 0 });

thread_local! {
    /// How many this thread holds.
    static HERE: Cell<u32> = const { Cell::new(0) };
}

/// For as long as it's held, also when the work fails. It stays on its thread.
#[must_use]
pub struct Short(PhantomData<*const ()>);

pub fn short() -> Short {
    HERE.set(HERE.get() + 1);
    ASKED.lock().change(|a| a.works += 1, tell);
    Short(PhantomData)
}

impl Drop for Short {
    fn drop(&mut self) {
        HERE.set(HERE.get() - 1);
        ASKED.lock().change(|a| a.works -= 1, tell);
    }
}

/// This thread's work waits for a game to end: it needs nothing till then.
#[must_use]
pub(crate) struct Still(u32);

pub(crate) fn still() -> Still {
    let n = HERE.get();
    ASKED.lock().change(|a| a.still += n, tell);
    Still(n)
}

impl Drop for Still {
    fn drop(&mut self) {
        ASKED.lock().change(|a| a.still -= self.0, tell);
    }
}

/// Only Windows 11 stretches the waits of a program behind the scenes, and only it
/// knows the setting: Windows 10 calls it an incorrect parameter. `version` as
/// `feedback::windows_version` says it; one that can't be read is asked.
fn stretches(version: &str) -> bool {
    version.split('.').nth(2).and_then(|b| b.parse::<u32>().ok()).is_none_or(|build| build >= 22_000)
}

/// Without it the work goes on as before, only slower.
fn tell(on: bool) {
    static ASK: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| stretches(&crate::feedback::windows_version()));
    if !*ASK {
        return;
    }
    if let Err(e) = ask(on) {
        log::info!("Windows keeps short waits as it likes: {e:#}");
    }
}

/// Off: Windows decides again.
fn ask(on: bool) -> windows::core::Result<()> {
    use windows::Win32::System::Threading::*;
    let mask = if on { PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION } else { 0 };
    let s = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ControlMask: mask, StateMask: 0 };
    unsafe { SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, &s as *const _ as *const _, size_of_val(&s) as u32) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asked_once_for_all_works_and_given_back_after_the_last() {
        let (mut a, said) = (Asked::default(), std::cell::RefCell::new(Vec::new()));
        let mut by = |f: fn(&mut Asked)| a.change(f, |on| said.borrow_mut().push(on));
        by(|a| a.works += 1);
        by(|a| a.works += 1);
        by(|a| a.works -= 1);
        assert_eq!(*said.borrow(), [true]);
        // A clip that waits for a game to end.
        by(|a| a.still += 1);
        assert_eq!(*said.borrow(), [true, false]);
        by(|a| a.still -= 1);
        by(|a| a.works -= 1);
        assert_eq!(*said.borrow(), [true, false, true, false]);
    }

    #[test]
    fn windows_10_is_not_asked() {
        // A friend's log, 2026-12-28: "parameter is incorrect", twice for every game.
        assert!(!stretches("10.0.19045.6456 22H2"));
        assert!(stretches("10.0.22000.1 21H2") && stretches("10.0.26100.2605 24H2"));
        assert!(stretches("10.0.?.0 ?"));
    }

    #[test]
    fn windows_takes_it_and_takes_it_back() {
        ask(true).unwrap();
        ask(false).unwrap();
    }

    /// Reads COPIES of games as the app does behind a minimised window, with and
    /// without: `WAITS_ROOT=<folder> WAITS_GAMES=<id>[;<id>...] cargo test --lib --
    /// --ignored --nocapture reads_behind_a_minimised_window`. Their reports, not
    /// read yet, are in <folder>/orig.
    #[test]
    #[ignore]
    fn reads_behind_a_minimised_window() {
        use windows::Win32::UI::WindowsAndMessaging::*;
        std::thread::spawn(|| unsafe {
            let w = CreateWindowExW(WINDOW_EX_STYLE(0), windows::core::w!("STATIC"), windows::core::w!("waits"), WS_OVERLAPPEDWINDOW, 100, 100, 600, 400, None, None, None, None).unwrap();
            let _ = ShowWindow(w, SW_SHOWMINNOACTIVE);
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() {
                DispatchMessageW(&m);
            }
        });
        std::thread::sleep(std::time::Duration::from_millis(1500));
        crate::logging::init(None);
        let st = crate::store::Store { root: std::env::var("WAITS_ROOT").unwrap().into() };
        for id in std::env::var("WAITS_GAMES").unwrap().split(';') {
            for with in [false, true, false, true] {
                std::fs::copy(st.root.join("orig").join(format!("{id}.json")), st.session_path(id)).unwrap();
                let _ = std::fs::remove_dir_all(st.root.join("drag"));
                let _short = with.then(short);
                let t = std::time::Instant::now();
                crate::postmatch::run(&st, id, &|| false).unwrap();
                let read = t.elapsed().as_secs_f32();
                let t = std::time::Instant::now();
                crate::dragpics::run(&st, id, &|| false).unwrap();
                println!("{id} {}: read in {read:.1} s, small pictures in {:.1} s", if with { "with" } else { "without" }, t.elapsed().as_secs_f32());
                std::fs::copy(st.session_path(id), st.root.join(format!("{id}-{}.json", if with { "with" } else { "without" }))).unwrap();
            }
        }
    }
}
