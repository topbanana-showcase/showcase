//! What a finished read is followed by: when your team was on show, where the fights of
//! the highlights began, when what you did in them really was, the timeline's small
//! pictures, and what you played with. All of it comes from the video, so they share the
//! wait: the pictures and the loadout need nothing of the others and are made beside them.

use anyhow::Result;

use crate::session::Session;
use crate::store::Store;
use crate::{beat, dragpics, loadout, opening, stage};

/// Is any of it still to be done for this game?
pub fn wanted(store: &Store, s: &Session) -> bool {
    dragpics::wanted(store, s) || stage::wanted(s) || loadout::wanted(s) || beat::wanted(store, s) || opening::wanted(store, s)
}

/// A new read has taken the place of `old`: what followed that one stays only where it
/// goes with the new one too, the rest is done again.
pub(crate) fn follow(s: &mut Session, old: &Session) {
    beat::keep_known(s);
    // Where a fight began hangs on the health and the assists read, too.
    s.openings.clear();
    s.paybacks.clear();
    // Both are looked for round by round.
    let rounds = |s: &Session| s.matches.iter().map(|m| (m.started_ms, m.ended_ms, m.end_kind)).collect::<Vec<_>>();
    if rounds(s) != rounds(old) {
        (s.stage, s.loadouts) = (None, None);
    }
}

/// Does what is left of it. True if anything was kept. An error when `stop` says so, or
/// the first one that came up: the others are finished all the same.
pub fn run(store: &Store, id: &str, stop: &(dyn Fn() -> bool + Sync)) -> Result<bool> {
    let _kept = crate::bigblocks::kept();
    let beside = |work: fn(&Store, &str, &(dyn Fn() -> bool + Sync)) -> Result<bool>| {
        move || {
            crate::readahead::low_priority();
            work(store, id, stop)
        }
    };
    std::thread::scope(|scope| {
        let others = [scope.spawn(beside(dragpics::run)), scope.spawn(beside(|st, id, stop| loadout::run(st, id, stop)))];
        // In this order: which highlights there are, and what is looked at in them, hangs
        // on what the one before found.
        let shown = stage::run(store, id, stop).and_then(|a| Ok(a | opening::run(store, id, stop)? | beat::run(store, id, stop)?));
        let mut all = vec![shown];
        all.extend(others.map(|t| t.join().unwrap_or_else(|e| std::panic::resume_unwind(e))));
        all.into_iter().try_fold(false, |any, r| Ok(any | r?))
    })
}
