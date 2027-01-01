//! When the app runs and when it leaves. It starts with THE FINALS (from
//! the Play shortcut), sits in the tray while the game
//! runs, and quits a minute after the game closes and its stats are ready. Opened by hand it
//! behaves like a normal window, and asks when it's closed before its work is done. With the switch for it on, it also starts with
//! the PC when games are still waiting to be read, and leaves once they are.
//! Pure decisions only; `main.rs` and the engine act on them.

/// Passed when started alongside the game: tray only, no window.
pub const WITH_GAME_ARG: &str = "--with-game";
/// Started with the game but it never came up (launch cancelled or failed):
/// give up after this long.
pub const WAIT_FOR_GAME_MS: u64 = 180_000;

/// Passed by Windows' start entry (`startup`): tray only, finish the reading,
/// leave.
pub const CATCH_UP_ARG: &str = "--catch-up";
/// Started with the PC: reading begins this much later, so that signing in
/// isn't slowed.
pub const CATCH_UP_WAIT_MS: u64 = 60_000;

/// What started this copy of the app.
/// Passed by the installer of an update, with how the app was (`Back`).
pub const UPDATED_ARG: &str = "--updated";

/// How the app comes back after an update: the way it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Back {
    /// With its window, which doesn't put itself in front.
    Window,
    Minimized,
    /// In the tray, and leaving by itself in a while as it was about to.
    Tray,
    /// Only finishing the reading.
    CatchUp,
}

impl Back {
    pub fn args(self) -> &'static [&'static str] {
        match self {
            Back::Window => &[UPDATED_ARG, "window"],
            Back::Minimized => &[UPDATED_ARG, "minimized"],
            Back::Tray => &[UPDATED_ARG, "tray"],
            Back::CatchUp => &[CATCH_UP_ARG],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    ByHand,
    WithGame,
    CatchUp,
    Updated(Back),
}

pub fn how_started<I: IntoIterator<Item = S>, S: AsRef<str>>(args: I) -> Start {
    let args: Vec<S> = args.into_iter().collect();
    if started_with_game(args.iter().map(|a| a.as_ref())) {
        Start::WithGame
    } else if args.iter().any(|a| a.as_ref() == CATCH_UP_ARG) {
        Start::CatchUp
    } else if let Some(i) = args.iter().position(|a| a.as_ref() == UPDATED_ARG) {
        let how = args.get(i + 1).map(|a| a.as_ref());
        // Said in a way this version doesn't know: nothing pops up.
        Start::Updated([Back::Window, Back::Minimized].into_iter().find(|b| how == Some(b.args()[1])).unwrap_or(Back::Tray))
    } else {
        Start::ByHand
    }
}

/// Whether Windows is to start the app with the PC: only with the switch on,
/// and only while something waits.
pub fn wants_start_entry(on: bool, waiting: bool) -> bool {
    on && waiting
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatchUp {
    GoOn,
    /// Nothing waits any more.
    Done,
    /// THE FINALS runs or is on its way: leave at once, the rest waits for the
    /// next start. It records nothing itself; a copy started with the game
    /// takes over once it's gone.
    GiveWay,
    /// The player opened its window: it's the normal app from here on.
    Normal,
}

/// What a copy started with the PC does next.
pub fn catch_up_next(waiting: bool, opened: bool, game: bool) -> CatchUp {
    match (opened, game, waiting) {
        (true, ..) => CatchUp::Normal,
        (_, true, _) => CatchUp::GiveWay,
        (_, _, false) => CatchUp::Done,
        _ => CatchUp::GoOn,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAction {
    HideToTray,
    /// Something is still being done: the player says whether the app finishes
    /// it in the tray or leaves the rest for its next start.
    Ask,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterGame {
    StayOpen,
    /// Leave once `STAY_MS` has passed, unless the game comes back.
    LeaveLater,
}

/// The app doesn't leave right after THE FINALS: a crash or a quick restart
/// brings it back, however it's started, and it's recorded like any other.
/// Counted from the game's end or, if later, from the end of the reading.
pub const STAY_MS: u64 = 60_000;

/// The "Showcase + THE FINALS" icon: start like `--with-game`, then ask Steam
/// to start the game. Steam launches it as always, so this app is never the
/// game's parent process.
pub const PLAY_ARG: &str = "--play";
/// Steam's own link for starting THE FINALS (app 2073850).
pub const STEAM_RUN_URL: &str = "steam://rungameid/2073850";

/// Whether this launch came with the game (no window, tray only).
pub fn started_with_game<I: IntoIterator<Item = S>, S: AsRef<str>>(args: I) -> bool {
    args.into_iter().any(|a| a.as_ref() == WITH_GAME_ARG || a.as_ref() == PLAY_ARG)
}

/// The window's close button. While the game runs, an accidental close must
/// never stop recording, so it only hides; otherwise the app leaves, and asks
/// first while games are read or videos made (`engine::Work`).
pub fn on_close(game_running: bool, work: bool) -> CloseAction {
    match (game_running, work) {
        (true, _) => CloseAction::HideToTray,
        (_, true) => CloseAction::Ask,
        _ => CloseAction::Quit,
    }
}

/// "Quit" in the tray, asked the same as the window. While the game runs it was
/// asked for by name and leaves all the same: no question comes up over a game.
pub fn on_quit(game_running: bool, work: bool) -> CloseAction {
    on_close(false, work && !game_running)
}

/// THE FINALS just closed. Someone looking at the window keeps it; otherwise
/// the app leaves in a while.
pub fn on_game_closed(window_visible: bool) -> AfterGame {
    if window_visible { AfterGame::StayOpen } else { AfterGame::LeaveLater }
}

/// The app leaving by itself after a game waits at most this long for post-match work (death
/// alignment, map art). Whatever is left resumes at the next start.
pub const POST_WORK_CAP_MS: u64 = 180_000;
/// Leaving waits at most this long for the last chunk to be written. It takes
/// a second or two; a busy disk can need far longer, and without the wait the
/// game's end is lost.
pub const CHUNK_WAIT_MS: u64 = 60_000;

/// Then this long for a video or clip being saved: a minute, or, with a new
/// copy of the app waiting to record a game, only its last bit.
pub fn save_wait_ms(new_copy_waits: bool) -> u64 {
    if new_copy_waits { 10_000 } else { 60_000 }
}
/// And for it to stop and clean up.
pub const SAVE_STOP_MS: u64 = 10_000;

/// The engine hangs if it isn't done by now, every wait above used in full.
pub const ENGINE_MAX_MS: u64 = CHUNK_WAIT_MS + POST_WORK_CAP_MS + 30_000;
/// THE FINALS closed: this long at most until the app knows it's leaving.
pub const MAY_LEAVE_MS: u64 = 10_000;
/// No leaving takes longer than this.
pub const LEAVE_MAX_MS: u64 = ENGINE_MAX_MS + 60_000 + SAVE_STOP_MS;

/// Post-match work is finished (or has had its time; it resumes next start).
/// `hurry`: the player closed the app, or started the game again.
pub fn post_work_done(queue_empty: bool, busy: bool, waited_ms: u64, hurry: bool) -> bool {
    (queue_empty && !busy) || waited_ms >= POST_WORK_CAP_MS || hurry
}

/// Why a game can't be deleted now, if so. `live`: the game being played;
/// `saving`: those being saved as a video or a clip, which needs their footage.
pub fn delete_refused(id: &str, live: Option<&str>, saving: &[String]) -> Option<&'static str> {
    if live == Some(id) {
        return Some("This game is still in progress.");
    }
    if saving.iter().any(|s| s == id) {
        return Some("A video of this game is still being saved. Delete it when that's done.");
    }
    None
}

/// The same for just its video. `reading`: the game being read from its video.
pub fn delete_video_refused(id: &str, live: Option<&str>, reading: Option<&str>, saving: &[String]) -> Option<&'static str> {
    if reading == Some(id) {
        return Some("Showcase is still getting this game's stats. You can delete it when that's done.");
    }
    delete_refused(id, live, saving)
}

/// Counts a chunk being written on its own thread, until dropped.
pub struct FinishingGuard(std::sync::Arc<std::sync::atomic::AtomicUsize>);

impl FinishingGuard {
    pub fn new(counter: std::sync::Arc<std::sync::atomic::AtomicUsize>) -> Self {
        counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Self(counter)
    }
}

impl Drop for FinishingGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Only a with-game start gives up, and only if the game was never seen.
pub fn should_give_up_waiting(started_with_game: bool, elapsed_ms: u64, game_seen: bool) -> bool {
    started_with_game && !game_seen && elapsed_ms >= WAIT_FOR_GAME_MS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_hides_while_game_runs_however_started() {
        assert_eq!([on_close(true, false), on_close(true, true)], [CloseAction::HideToTray; 2]);
        assert_eq!([on_close(false, true), on_close(false, false)], [CloseAction::Ask, CloseAction::Quit]);
    }

    /// The tray's left without a word while games were read.
    #[test]
    fn quit_in_the_tray_asks_as_the_window_does() {
        assert_eq!([on_quit(false, true), on_quit(false, false)], [CloseAction::Ask, CloseAction::Quit]);
        assert_eq!([on_quit(true, true), on_quit(true, false)], [CloseAction::Quit; 2], "never over a game");
    }

    #[test]
    fn game_closed_leaves_later_unless_window_open() {
        assert!(matches!(on_game_closed(false), AfterGame::LeaveLater));
        assert!(matches!(on_game_closed(true), AfterGame::StayOpen));
        assert_eq!(STAY_MS, 60_000, "as short in the background as it can be");
    }

    #[test]
    fn gives_up_when_game_never_appears() {
        assert!(!should_give_up_waiting(true, 179_999, false));
        assert!(should_give_up_waiting(true, 180_000, false));
        assert!(!should_give_up_waiting(true, 999_999, true));
        assert!(!should_give_up_waiting(false, 999_999, false)); // opened by hand: never gives up
    }

    #[test]
    fn a_clip_gets_its_minute_unless_a_game_waits_to_be_recorded() {
        assert_eq!(save_wait_ms(false), 60_000);
        assert!(save_wait_ms(true) <= 10_000);
    }

    #[test]
    fn quits_only_after_post_match_work_or_its_cap() {
        assert!(!post_work_done(false, false, 0, false), "games still queued");
        assert!(!post_work_done(true, true, 0, false), "one still being worked on");
        assert!(post_work_done(true, false, 0, false));
        assert!(post_work_done(false, true, POST_WORK_CAP_MS, false), "cap reached: the rest resumes next start");
        assert!(post_work_done(false, true, 0, true), "THE FINALS was started again: that copy must record it");
    }

    #[test]
    fn finishing_guard_counts_until_dropped() {
        let n = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let g = FinishingGuard::new(n.clone());
        assert_eq!(n.load(std::sync::atomic::Ordering::SeqCst), 1);
        drop(g);
        assert_eq!(n.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[test]
    fn a_game_being_played_or_saved_is_not_deleted() {
        assert!(delete_refused("a", Some("a"), &[]).is_some());
        assert!(delete_refused("a", None, &["b".into(), "a".into()]).is_some());
        assert_eq!(delete_refused("a", Some("b"), &["c".into()]), None);
        assert_eq!(delete_refused("a", None, &[]), None);
        assert!(delete_video_refused("a", None, Some("a"), &[]).is_some());
        assert!(delete_video_refused("a", Some("a"), None, &[]).is_some());
        assert!(delete_video_refused("a", None, None, &["a".into()]).is_some());
        assert_eq!(delete_video_refused("a", Some("b"), Some("c"), &["d".into()]), None);
    }

    #[test]
    fn knows_what_started_it() {
        assert_eq!(how_started(["x.exe"]), Start::ByHand);
        assert_eq!(how_started(["x.exe", "--catch-up"]), Start::CatchUp);
        assert_eq!(how_started(["x.exe", "--play"]), Start::WithGame);
        assert_eq!(how_started(["x.exe", "--catch-up", "--with-game"]), Start::WithGame);
        for back in [Back::Window, Back::Minimized, Back::Tray] {
            assert_eq!(how_started(["x.exe"].iter().chain(back.args())), Start::Updated(back));
            assert!(!started_with_game(back.args()), "an update never starts the game");
        }
        assert_eq!(how_started(["x.exe"].iter().chain(Back::CatchUp.args())), Start::CatchUp);
        assert_eq!(how_started(["x.exe", "--updated"]), Start::Updated(Back::Tray));
    }

    #[test]
    fn starts_with_the_pc_only_when_asked_and_needed() {
        assert!(wants_start_entry(true, true));
        assert!(!wants_start_entry(true, false), "nothing to read: nothing starts");
        assert!(!wants_start_entry(false, true), "the switch is off");
    }

    #[test]
    fn a_start_with_the_pc_leaves_by_itself() {
        assert_eq!(catch_up_next(true, false, false), CatchUp::GoOn);
        assert_eq!(catch_up_next(false, false, false), CatchUp::Done);
        for waiting in [true, false] {
            assert_eq!(catch_up_next(waiting, false, true), CatchUp::GiveWay, "THE FINALS goes first");
            // Opened by the player, it stays, and records, like any other.
            assert_eq!(catch_up_next(waiting, true, false), CatchUp::Normal);
            assert_eq!(catch_up_next(waiting, true, true), CatchUp::Normal);
        }
    }

    #[test]
    fn with_game_start_never_shows_window() {
        assert!(started_with_game(["x.exe", "--with-game"]));
        assert!(!started_with_game(["x.exe"]));
    }
}
