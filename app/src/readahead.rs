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

/// Threads reading pictures: a third of the PC's, so that most of it is
/// always free; at least one, and no more than four.
pub fn threads() -> usize {
    let n = std::env::var("FR_READ_THREADS").ok().and_then(|v| v.parse().ok());
    n.unwrap_or_else(|| (std::thread::available_parallelism().map_or(1, |n| n.get()) / 3).min(4)).max(1)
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
        // As many pictures under way as keep every thread busy.
        let (order_tx, order_rx) = bounded::<(T, Reads)>(n + 1);
        for _ in 0..n {
            let (jobs, halt) = (jobs_rx.clone(), &halt);
            scope.spawn(move || work(prof, regions, awards, &jobs, halt));
        }
        drop(jobs_rx);
        scope.spawn(|| {
            let rx = board_rx;
            work(prof, regions, awards, &rx, &halt)
        });
        scope.spawn(move || {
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

fn work(prof: &HudProfile, regions: &[(String, RegionDef)], awards: bool, jobs: &Receiver<Job>, halt: &AtomicBool) {
    low_priority();
    let ocr = match Ocr::new() {
        Ok(o) => o,
        Err(e) => return log::warn!("reading thread: {e:#}"),
    };
    for j in jobs {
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
