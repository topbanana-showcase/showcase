//! The games waiting for their after-game read, in the order they finished.

use std::collections::{HashMap, HashSet, VecDeque};

/// A game whose read fails this many times is left, with the reason on its report.
pub const MAX_FAILS: u32 = 5;

#[derive(Default)]
pub struct ReadQueue {
    ids: VecDeque<String>,
    fails: HashMap<String, u32>,
    /// To be read even while THE FINALS is open: the player said so, for these only.
    even_in_game: HashSet<String>,
}

impl ReadQueue {
    /// A game that has finished: read after the ones before it.
    pub fn finished(&mut self, id: &str) {
        if !self.contains(id) {
            self.ids.push_back(id.to_string());
        }
    }

    /// The next game to read, taken off the queue. With THE FINALS open only
    /// one the player allowed then.
    pub fn take(&mut self, in_game: bool) -> Option<String> {
        let at = self.ids.iter().position(|id| !in_game || self.even_in_game(id))?;
        self.ids.remove(at)
    }

    /// Whether this one may be read while THE FINALS is open, until it's read.
    pub fn even_in_game(&self, id: &str) -> bool {
        self.even_in_game.contains(id)
    }

    /// The first of those that wait.
    pub fn next_in_game(&self) -> Option<&String> {
        self.ids.iter().find(|id| self.even_in_game(id))
    }

    /// Its read is over, well or not: from now on it waits like the others.
    pub fn over(&mut self, id: &str) {
        self.even_in_game.remove(id);
    }

    /// Its read was stopped (a game started) or its video isn't all written
    /// yet: it stays first in line.
    pub fn again(&mut self, id: &str) {
        self.ids.retain(|x| x != id);
        self.ids.push_front(id.to_string());
    }

    /// Its read went wrong: the others go first. True once it has failed
    /// `MAX_FAILS` times; then it leaves the queue.
    pub fn failed(&mut self, id: &str) -> bool {
        let n = self.fails.entry(id.to_string()).or_insert(0);
        *n += 1;
        let n = *n;
        self.remove(id);
        if n >= MAX_FAILS {
            return true;
        }
        self.ids.push_back(id.to_string());
        false
    }

    /// "Read now": this one goes first, and with `in_game` it's read even
    /// while THE FINALS is open. False if it isn't waiting.
    pub fn read_now(&mut self, id: &str, in_game: bool) -> bool {
        if !self.contains(id) {
            return false;
        }
        self.again(id);
        if in_game {
            self.even_in_game.insert(id.to_string());
        }
        true
    }

    /// Deleted: never touched again.
    pub fn remove(&mut self, id: &str) {
        self.ids.retain(|x| x != id);
        self.over(id);
    }

    pub fn contains(&self, id: &str) -> bool {
        self.ids.iter().any(|x| x == id)
    }

    pub fn ids(&self) -> impl Iterator<Item = &String> {
        self.ids.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(q: &ReadQueue) -> Vec<&str> {
        q.ids().map(|s| s.as_str()).collect()
    }

    #[test]
    fn games_are_read_in_the_order_they_finished() {
        let mut q = ReadQueue::default();
        for id in ["a", "b", "c", "b"] {
            q.finished(id);
        }
        assert_eq!(order(&q), ["a", "b", "c"]);
        assert_eq!(q.take(false).as_deref(), Some("a"));
        // Stopped by a game starting: still first.
        q.again("a");
        assert_eq!(order(&q), ["a", "b", "c"]);
    }

    #[test]
    fn the_player_can_pick_the_next_game() {
        let mut q = ReadQueue::default();
        for id in ["a", "b", "c"] {
            q.finished(id);
        }
        assert!(q.read_now("c", false));
        assert_eq!(order(&q), ["c", "a", "b"]);
        assert!(!q.read_now("gone", false));
        assert_eq!(order(&q), ["c", "a", "b"]);
    }

    #[test]
    fn with_the_game_open_only_the_one_allowed_is_read() {
        let mut q = ReadQueue::default();
        for id in ["a", "b", "c"] {
            q.finished(id);
        }
        // Asked for without that: first in line, and it waits.
        q.read_now("b", false);
        assert!(q.next_in_game().is_none() && q.take(true).is_none());
        q.read_now("c", true);
        q.read_now("a", false);
        assert_eq!(q.take(true).as_deref(), Some("c"));
        // Its video wasn't all there yet: still allowed.
        q.again("c");
        assert_eq!(q.take(true).as_deref(), Some("c"));
        q.over("c");
        // Read again another time: not allowed any more.
        q.finished("c");
        assert_eq!(q.take(true), None);
        // Nor one that failed, or was deleted.
        for id in ["a", "b"] {
            q.read_now(id, true);
        }
        q.failed("a");
        q.remove("b");
        assert_eq!((q.take(true), order(&q)), (None, vec!["c", "a"]));
    }

    #[test]
    fn a_failing_game_waits_its_turn_then_is_left() {
        let mut q = ReadQueue::default();
        for id in ["a", "b"] {
            q.finished(id);
        }
        let id = q.take(false).unwrap();
        for _ in 1..MAX_FAILS {
            assert!(!q.failed(&id));
            assert_eq!(q.ids().last().map(|s| s.as_str()), Some("a"));
        }
        assert!(q.failed(&id));
        assert_eq!(order(&q), ["b"]);
    }

    #[test]
    fn a_deleted_game_leaves_at_once() {
        let mut q = ReadQueue::default();
        for id in ["a", "b"] {
            q.finished(id);
        }
        q.remove("a");
        assert_eq!(order(&q), ["b"]);
    }
}
