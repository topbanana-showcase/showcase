//! The memory for pictures, used again while a game is read. Every step of a read makes
//! a picture of a megabyte or more and drops it a moment later. Windows gives such a
//! block back to the PC at once and clears each new one page by page, one thread at a
//! time: with ten threads at it, most of the time of the small steps (a copy 0.77 ms,
//! into the same memory again 0.22, 2026-12-26). So while something is `kept`, freed
//! blocks wait here for the next one of their size. Outside a read nothing is held.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Smaller ones Windows keeps itself; a larger one is no picture of ours.
const LEAST: usize = 256 << 10;
const MOST: usize = 32 << 20;
/// Sizes a block can have between one doubling and the next, and in all.
const STEPS: usize = 8;
const SIZES: usize = (MOST / LEAST).ilog2() as usize * STEPS + 1;
/// Blocks held of one size, and bytes in all.
const HELD: usize = 24;
const HELD_BYTES: usize = 96 << 20;

/// The size that is asked of Windows for a block of `n` bytes, and its place in the
/// list. None: not one of ours. It hangs on `n` alone, so a block has the same size
/// when it is given back.
fn size_of(n: usize) -> Option<(usize, usize)> {
    if !(LEAST..=MOST).contains(&n) {
        return None;
    }
    let below = (n / LEAST).ilog2() as usize;
    let step = (LEAST << below) / STEPS;
    let k = (n - (LEAST << below)).div_ceil(step);
    Some(((LEAST << below) + k * step, below * STEPS + k))
}

struct Held {
    of: [[*mut u8; HELD]; SIZES],
    n: [usize; SIZES],
    bytes: usize,
}

// They are nobody's while they are here.
unsafe impl Send for Held {}

pub struct Blocks {
    held: Mutex<Held>,
    /// How many `Kept` there are.
    kept: AtomicUsize,
}

impl Blocks {
    pub const fn new() -> Self {
        Self { held: Mutex::new(Held { of: [[std::ptr::null_mut(); HELD]; SIZES], n: [0; SIZES], bytes: 0 }), kept: AtomicUsize::new(0) }
    }

    fn held(&self) -> std::sync::MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn take(&self, place: usize, size: usize) -> Option<*mut u8> {
        if self.kept.load(Ordering::Relaxed) == 0 {
            return None;
        }
        let mut h = self.held();
        let n = h.n[place].checked_sub(1)?;
        h.n[place] = n;
        h.bytes -= size;
        Some(h.of[place][n])
    }

    /// False: no room, or nothing is kept now.
    fn keep(&self, block: *mut u8, place: usize, size: usize) -> bool {
        if self.kept.load(Ordering::Relaxed) == 0 {
            return false;
        }
        let mut h = self.held();
        let n = h.n[place];
        // (Asked again under the lock: `Kept` clears the list under it.)
        if n == HELD || h.bytes + size > HELD_BYTES || self.kept.load(Ordering::Relaxed) == 0 {
            return false;
        }
        h.of[place][n] = block;
        h.n[place] += 1;
        h.bytes += size;
        true
    }

    fn clear(&self) {
        let mut h = self.held();
        for place in 0..SIZES {
            let (below, k) = (place / STEPS, place % STEPS);
            let size = (LEAST << below) + k * ((LEAST << below) / STEPS);
            while h.n[place] > 0 {
                h.n[place] -= 1;
                let block = h.of[place][h.n[place]];
                unsafe { System.dealloc(block, whole(size)) };
            }
        }
        h.bytes = 0;
    }
}

/// How a block of ours is asked for (nothing in them needs more than 16).
fn whole(size: usize) -> Layout {
    unsafe { Layout::from_size_align_unchecked(size, 16) }
}

fn ours(l: Layout) -> Option<(usize, usize)> {
    size_of(l.size()).filter(|_| l.align() <= 16)
}

unsafe impl GlobalAlloc for Blocks {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        match ours(l) {
            Some((size, place)) => self.take(place, size).unwrap_or_else(|| unsafe { System.alloc(whole(size)) }),
            None => unsafe { System.alloc(l) },
        }
    }

    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        match ours(l) {
            Some((size, place)) => match self.take(place, size) {
                Some(b) => {
                    unsafe { b.write_bytes(0, l.size()) };
                    b
                }
                None => unsafe { System.alloc_zeroed(whole(size)) },
            },
            None => unsafe { System.alloc_zeroed(l) },
        }
    }

    unsafe fn dealloc(&self, block: *mut u8, l: Layout) {
        match ours(l) {
            Some((size, place)) if self.keep(block, place, size) => {}
            Some((size, _)) => unsafe { System.dealloc(block, whole(size)) },
            None => unsafe { System.dealloc(block, l) },
        }
    }

    unsafe fn realloc(&self, block: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let new = unsafe { Layout::from_size_align_unchecked(n, l.align()) };
        match (ours(l), ours(new)) {
            (None, None) => unsafe { System.realloc(block, l, n) },
            (Some(a), Some(b)) if a == b => block,
            _ => unsafe {
                let to = self.alloc(new);
                if !to.is_null() {
                    std::ptr::copy_nonoverlapping(block, to, l.size().min(n));
                    self.dealloc(block, l);
                }
                to
            },
        }
    }
}

#[global_allocator]
static BLOCKS: Blocks = Blocks::new();

/// While there is one of these, freed blocks are used again. With the last, they go
/// back to the PC.
pub struct Kept(());

pub fn kept() -> Kept {
    BLOCKS.kept.fetch_add(1, Ordering::Relaxed);
    Kept(())
}

impl Drop for Kept {
    fn drop(&mut self) {
        if BLOCKS.kept.fetch_sub(1, Ordering::Relaxed) == 1 {
            BLOCKS.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_size_fits_and_has_a_place_of_its_own() {
        let mut last = (0, usize::MAX);
        for n in (LEAST..=MOST).step_by(4_099).chain([MOST]) {
            let (size, place) = size_of(n).unwrap();
            assert!(size >= n && size <= n + n / STEPS && place < SIZES, "{n}: {size}, {place}");
            assert_eq!(size_of(size), Some((size, place)));
            assert!((size, place) == last || size > last.0 && place != last.1);
            last = (size, place);
        }
        assert!(size_of(LEAST - 1).is_none() && size_of(MOST + 1).is_none());
    }

    #[test]
    fn a_block_is_used_again_only_while_kept() {
        let b = Blocks::new();
        let l = Layout::from_size_align(3 << 20, 1).unwrap();
        unsafe {
            let a = b.alloc(l);
            b.dealloc(a, l);
            assert_eq!(b.held().bytes, 0, "nothing is held outside a read");
            b.kept.store(1, Ordering::Relaxed);
            let a = b.alloc(l);
            a.write_bytes(7, l.size());
            b.dealloc(a, l);
            assert!(b.held().bytes >= l.size());
            let again = b.alloc_zeroed(l);
            assert_eq!(again, a);
            assert!((0..l.size()).all(|i| *again.add(i) == 0));
            // Grown and shrunk, what is in it goes along.
            again.write_bytes(9, l.size());
            let big = b.realloc(again, l, 5 << 20);
            assert!((0..l.size()).all(|i| *big.add(i) == 9));
            let small = b.realloc(big, Layout::from_size_align(5 << 20, 1).unwrap(), 1_000);
            assert!((0..1_000).all(|i| *small.add(i) == 9));
            b.dealloc(small, Layout::from_size_align(1_000, 1).unwrap());
            b.clear();
            let h = b.held();
            assert_eq!((h.bytes, h.n.iter().sum::<usize>()), (0, 0));
        }
    }

    #[test]
    fn many_threads_never_share_one() {
        let _kept = kept();
        std::thread::scope(|s| {
            for t in 0..8u8 {
                s.spawn(move || {
                    for i in 0..200usize {
                        let v = vec![t; (300 << 10) + i * 1_000 % (2 << 20)];
                        std::thread::yield_now();
                        assert!(v.iter().step_by(997).all(|x| *x == t));
                    }
                });
            }
        });
    }
}
