//! The after-game read's pictures, read on a few threads at once.
//!
//! One thread fetches the pictures (video frames, sharp crops), a few read
//! their regions, and the caller takes the results in the pictures' own
//! order, one region at a time: what comes after the reader (`detector`)
//! can't tell it from reading them one by one.
//!
//! A region's read depends on its picture alone, except the scoreboard's:
//! its crops follow where the last full-screen read found the board
//! (`ocr::recognize_full`). Those run on one thread, in picture order; only
//! the full-screen read's first pass, which needs no board, is shared out.

use crate::hud::{HudProfile, RegionDef};
use crate::ocr::{Ocr, Prepared};
use crate::types::OcrLine;
use anyhow::{Result, anyhow};
use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use std::sync::atomic::{AtomicBool, Ordering};

/// Threads reading pictures: two thirds of the PC's, which with the fetching
/// and the board makes about 80% of it; at least one, and no more than ten
/// (each has a picture or two in memory). With THE FINALS open it is half of them,
/// so its lobby stays smooth: 49 s instead of 45 for three rounds (2026-12-28).
/// Beside a match ("Read now") a quarter.
pub fn threads() -> usize {
    let n = std::env::var("FR_READ_THREADS").ok().and_then(|v| v.parse().ok());
    n.unwrap_or_else(now)
}

fn now() -> usize {
    so_many(std::thread::available_parallelism().map_or(1, |n| n.get()), GAME_OPEN.load(Ordering::Relaxed), GAME_ON.load(Ordering::Relaxed))
}

/// THE FINALS is open, in its lobby or in a match.
pub static GAME_OPEN: AtomicBool = AtomicBool::new(false);
/// A game is being played.
pub static GAME_ON: AtomicBool = AtomicBool::new(false);

fn so_many(of_pc: usize, open: bool, game_on: bool) -> usize {
    if game_on { (of_pc / 4).clamp(1, 3) } else if open { (of_pc / 2).clamp(1, 8) } else { (of_pc * 2 / 3).clamp(1, 10) }
}

/// Whether the `k`th thread rests: the game was opened or a match began while it
/// was reading, and the first few go on alone until that is over.
fn rests(k: usize) -> bool {
    (GAME_ON.load(Ordering::Relaxed) || GAME_OPEN.load(Ordering::Relaxed)) && k >= now()
}
const REST: std::time::Duration = std::time::Duration::from_millis(50);

/// The next one to do, for the `k`th thread. None: there are no more.
fn next<T>(jobs: &Receiver<T>, k: usize) -> Option<T> {
    while rests(k) {
        if jobs.is_empty() {
            match jobs.try_recv() {
                Ok(j) => return Some(j),
                Err(crossbeam_channel::TryRecvError::Disconnected) => return None,
                Err(crossbeam_channel::TryRecvError::Empty) => {}
            }
        }
        std::thread::sleep(REST);
    }
    jobs.recv().ok()
}

/// A picture to read, and the caller's note on it. None: nothing to read,
/// only passed on in its turn.
pub struct Picture<T> {
    pub note: T,
    pub img: Option<Prepared>,
    /// The regions wanted, as places in the list given to `read`.
    pub regions: Vec<usize>,
}

type Lines = Result<Vec<OcrLine>>;
/// A region's lines, and what was read of it close up: the rank panel's
/// figures (`rankpanel`) or the lines under a pop-up (`awards`), each a region
/// of its own.
type Read = Result<(Vec<OcrLine>, Option<(&'static str, Vec<OcrLine>)>)>;

struct Job {
    img: Prepared,
    region: usize,
    /// The full-screen read's first pass, for the board thread to finish.
    first_pass: Option<Receiver<Read>>,
    reply: Sender<Read>,
}

/// One picture's reads, as they come in.
pub struct Reads(Vec<(usize, Receiver<Read>)>);

impl Reads {
    /// What a region of this picture read as (its own error: this read went
    /// wrong). An error outside means no more reads are coming.
    pub fn take(&self, region: usize) -> Result<Read> {
        let (_, r) = self.0.iter().find(|(i, _)| *i == region).ok_or_else(|| anyhow!("region {region} wasn't asked for"))?;
        r.recv().map_err(|_| anyhow!("a reading thread ended"))
    }

    /// Whether this region of the picture was asked for.
    pub fn asked(&self, region: usize) -> bool {
        self.0.iter().any(|(i, _)| *i == region)
    }

    /// Every region asked for, in the order asked.
    pub fn all(&self) -> impl Iterator<Item = (usize, Result<Read>)> {
        self.0.iter().map(|(i, _)| (*i, self.take(*i)))
    }
}

/// Reads every picture `fetch` hands over (it stops when the hand-over says
/// false), and gives `take` each one's note and reads, in order. An error
/// from `take` stops the read. `awards`: the lines under the pop-ups are
/// wanted too.
pub fn read<T: Send>(prof: &HudProfile, regions: &[(String, RegionDef)], awards: bool, fetch: impl FnOnce(&mut dyn FnMut(Picture<T>) -> bool) + Send, mut take: impl FnMut(T, Reads) -> Result<()>) -> Result<()> {
    // No reader on this PC: said once, before anything is started.
    Ocr::new()?;
    let n = threads();
    let halt = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let (jobs_tx, jobs_rx) = unbounded::<Job>();
        let (board_tx, board_rx) = unbounded::<Job>();
        // As many pictures under way as keep every thread busy, also while
        // the board thread is at one with the scoreboard up.
        let (order_tx, order_rx) = bounded::<(T, Reads)>(n + 3);
        for k in 0..n {
            let (jobs, halt) = (jobs_rx.clone(), &halt);
            scope.spawn(move || work(prof, regions, awards, &jobs, k, halt));
        }
        drop(jobs_rx);
        scope.spawn(|| {
            let rx = board_rx;
            work(prof, regions, awards, &rx, 0, &halt)
        });
        scope.spawn(move || {
            low_priority();
            fetch(&mut |p| {
                let mut reads = Vec::new();
                let mut jobs = Vec::new();
                for region in p.regions.iter().copied().filter(|_| p.img.is_some()) {
                    let (reply, r) = bounded(1);
                    reads.push((region, r));
                    jobs.push((region, reply));
                }
                if order_tx.send((p.note, Reads(reads))).is_err() {
                    return false;
                }
                let Some(img) = p.img else { return true };
                for (region, reply) in jobs {
                    let name = regions[region].0.as_str();
                    let img = img.clone();
                    let (to, job) = if name == "full" {
                        let (first, r) = bounded(1);
                        let _ = jobs_tx.send(Job { img: img.clone(), region, first_pass: None, reply: first });
                        (&board_tx, Job { img, region, first_pass: Some(r), reply })
                    } else if name.starts_with("sb_") {
                        (&board_tx, Job { img, region, first_pass: None, reply })
                    } else {
                        (&jobs_tx, Job { img, region, first_pass: None, reply })
                    };
                    let _ = to.send(job);
                }
                true
            });
        });
        let mut out = Ok(());
        for (note, reads) in &order_rx {
            out = take(note, reads);
            if out.is_err() {
                break;
            }
        }
        // Stopped: what's under way is dropped, nothing new starts.
        halt.store(out.is_err(), Ordering::Relaxed);
        drop(order_rx);
        out
    })
}

fn work(prof: &HudProfile, regions: &[(String, RegionDef)], awards: bool, jobs: &Receiver<Job>, k: usize, halt: &AtomicBool) {
    low_priority();
    let ocr = match Ocr::new() {
        Ok(o) => o,
        Err(e) => return log::warn!("reading thread: {e:#}"),
    };
    while let Some(j) = next(jobs, k) {
        if halt.load(Ordering::Relaxed) {
            continue;
        }
        let (name, def) = &regions[j.region];
        let img = j.img.install();
        let lines: Lines = match (&j.first_pass, name.as_str()) {
            (Some(first), _) => first.recv().map_err(|_| anyhow!("a reading thread ended")).and_then(|r| r).and_then(|(l, _)| crate::ocr::finish_full(&ocr, prof, img, &crate::ocr::board_anchors(prof), l)),
            (None, "full") => crate::ocr::read_full(&ocr, img),
            _ => crate::ocr::recognize_region(&ocr, prof, name, def, img),
        };
        let close = lines.as_ref().ok().and_then(|l| {
            // Only the finished full-screen read: its first pass is half the work.
            let panel = j.first_pass.as_ref().and_then(|_| crate::rankpanel::close_look(&ocr, name, l, img)).map(|c| (crate::rankpanel::REGION, c));
            panel.or_else(|| awards.then(|| crate::awards::close_look(&ocr, name, l, img)).flatten().map(|c| (crate::awards::REGION, c)))
        });
        let _ = j.reply.send(lines.map(|l| (l, close)));
    }
}

/// Does `work` on every item, up to `at_once` side by side, and gives what came of
/// each, in order. `stop` is asked here, and passed on to the threads. Once it says so
/// no other item is begun: fewer come back than went in.
pub fn each<T: Sync, R: Send>(items: &[T], at_once: usize, stop: &dyn Fn() -> bool, work: impl Fn(&T, &(dyn Fn() -> bool + Sync)) -> R + Sync) -> Vec<R> {
    let (next, over) = (std::sync::atomic::AtomicUsize::new(0), AtomicBool::new(false));
    let over_now = || over.load(Ordering::Relaxed);
    let some = |k: usize| {
        low_priority();
        let mut out = Vec::new();
        while !over_now() {
            if rests(k) && next.load(Ordering::Relaxed) < items.len() {
                std::thread::sleep(REST);
                continue;
            }
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(x) = items.get(i) else { break };
            out.push((i, work(x, &over_now)));
        }
        out
    };
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..at_once.min(items.len())).map(|k| scope.spawn(move || some(k))).collect();
        while threads.iter().any(|t| !t.is_finished()) {
            over.store(over_now() || stop(), Ordering::Relaxed);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let mut all: Vec<_> = threads.into_iter().flat_map(|t| t.join().unwrap_or_else(|e| std::panic::resume_unwind(e))).collect();
        all.sort_by_key(|x| x.0);
        all.into_iter().map(|x| x.1).collect()
    })
}

/// The game, and everything else, goes before this thread.
pub fn low_priority() {
    unsafe {
        use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beside_a_game_it_reads_with_few_threads() {
        let of = |open, game_on| [2, 6, 12, 32].map(|n| so_many(n, open, game_on));
        assert_eq!((of(false, false), of(true, false), of(true, true)), ([1, 4, 8, 10], [1, 3, 6, 8], [1, 1, 3, 3]));
    }

    /// With a match on only the first few go on; the others end with them.
    #[test]
    fn a_match_that_begins_holds_threads_back_and_nothing_hangs() {
        let (tx, rx) = unbounded::<u32>();
        (0..40).for_each(|i| tx.send(i).unwrap());
        drop(tx);
        GAME_ON.store(true, Ordering::Relaxed);
        let got: usize = std::thread::scope(|s| (0..12).map(|k| { let rx = rx.clone(); s.spawn(move || std::iter::from_fn(|| next(&rx, k)).count()) }).collect::<Vec<_>>().into_iter().map(|t| t.join().unwrap()).sum());
        assert_eq!(got, 40);
        let all: Vec<u32> = (0..30).collect();
        assert_eq!(each(&all, 12, &|| false, |x, _| *x), all);
        GAME_ON.store(false, Ordering::Relaxed);
    }

    fn numbered(give: &mut dyn FnMut(Picture<u32>) -> bool, handed: &std::sync::atomic::AtomicU32) {
        for note in 0..1_000 {
            handed.store(note, Ordering::Relaxed);
            if !give(Picture { note, img: None, regions: vec![0] }) {
                return;
            }
        }
    }

    #[test]
    fn pictures_come_back_in_order_and_an_error_stops_the_read() {
        let prof = HudProfile::default_profile();
        let handed = std::sync::atomic::AtomicU32::new(0);
        let mut seen = Vec::new();
        read(&prof, &[], false, |give| numbered(give, &handed), |n, _| {
            seen.push(n);
            Ok(())
        })
        .unwrap();
        assert_eq!(seen, (0..1_000).collect::<Vec<_>>());
        let r = read(&prof, &[], false, |give| numbered(give, &handed), |n, _| if n == 5 { Err(anyhow!("stopped")) } else { Ok(()) });
        assert_eq!(r.unwrap_err().to_string(), "stopped");
        assert!(handed.load(Ordering::Relaxed) < 50, "went on reading after the stop");
    }
}
