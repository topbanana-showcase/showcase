//! The games waiting for their after-game read, in the order they finished.

use std::collections::{HashMap, VecDeque};

/// A game whose read fails this many times is left, with the reason on its report.
pub const MAX_FAILS: u32 = 5;

#[derive(Default)]
pub struct ReadQueue {
    ids: VecDeque<String>,
    fails: HashMap<String, u32>,
}

impl ReadQueue {
    /// A game that has finished: read after the ones before it.
    pub fn finished(&mut self, id: &str) {
        if !self.contains(id) {
            self.ids.push_back(id.to_string());
        }
    }

    /// The next game to read, taken off the queue.
    pub fn take(&mut self) -> Option<String> {
        self.ids.pop_front()
    }

    /// Its read was stopped (a game started) or its video isn't all written
    /// yet: it stays first in line.
    pub fn again(&mut self, id: &str) {
        self.remove(id);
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

    /// The player asked for this one next. False if it isn't waiting.
    pub fn read_next(&mut self, id: &str) -> bool {
        if !self.contains(id) {
            return false;
        }
        self.again(id);
        true
    }

    /// Deleted: never touched again.
    pub fn remove(&mut self, id: &str) {
        self.ids.retain(|x| x != id);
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
        assert_eq!(q.take().as_deref(), Some("a"));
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
        assert!(q.read_next("c"));
        assert_eq!(order(&q), ["c", "a", "b"]);
        assert!(!q.read_next("gone"));
        assert_eq!(order(&q), ["c", "a", "b"]);
    }

    #[test]
    fn a_failing_game_waits_its_turn_then_is_left() {
        let mut q = ReadQueue::default();
        for id in ["a", "b"] {
            q.finished(id);
        }
        let id = q.take().unwrap();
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
