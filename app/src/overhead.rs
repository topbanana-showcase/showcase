//! Benchmark: what the app costs the game.
//!
//! The game's own performance overlay (FPS, frame time, CPU and GPU time,
//! along the top edge) is read once a second from a small crop, the same all
//! the way through. The app takes turns: it does everything it does in any
//! game, or it only watches. The difference is what the app costs. That the
//! app watches at all can't be left out: the overlay is read by watching.

use std::path::Path;

use crate::types::OcrLine;

/// How long a turn is.
pub const STAGE_MS: i64 = 45_000;
/// Readings this soon after a switch are left out (things settle).
pub const SETTLE_MS: i64 = 6_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// The game is captured, its sound too, and the health bar looked for;
    /// nothing is recorded, copied or read.
    Watching = 1,
    /// The app as it is in any game: `capture` does the same as with no
    /// test on. What is added there is measured here by itself.
    Normal = 2,
}

impl Stage {
    pub fn from_u8(v: u8) -> Option<Stage> {
        [Stage::Watching, Stage::Normal].into_iter().find(|s| *s as u8 == v)
    }
    pub fn label(self) -> &'static str {
        match self {
            Stage::Watching => "only watching",
            Stage::Normal => "recording as normal",
        }
    }
    /// The app does its work: records, and copies what it does in any game.
    pub fn works(self) -> bool {
        self == Stage::Normal
    }
}

/// Four turns each, in an order that a game getting slower or faster over
/// time, evenly or not, weighs on both alike.
const ORDER: [Stage; 8] = {
    use Stage::*;
    [Watching, Normal, Normal, Watching, Normal, Watching, Watching, Normal]
};

/// One reading of the game's overlay.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    pub fps: f32,
    pub frame_ms: Option<f32>,
    pub cpu_ms: Option<f32>,
    pub gpu_ms: Option<f32>,
}

/// "FPS 68 | Frame Time (ms) 14.6 | CPU - Game (ms) 13.9 | CPU - Render (ms)
/// | GPU (ms) 5.9 | GPU Utilization 55%", as OCR reads it: labels misread
/// ("Garne", "Frane", "fits)"), decimal points dropped ("164'" for 16.4,
/// "52" for 5.2) and letters for digits ("6B" for 68, "14S" for 14.5).
pub fn parse_overlay(lines: &[OcrLine]) -> Option<Reading> {
    let mut words: Vec<(f32, String)> = lines.iter().flat_map(|l| l.words.iter().map(|w| (w.x, w.text.clone()))).collect();
    words.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let toks: Vec<String> = words.into_iter().map(|w| w.1).collect();
    let up = |i: usize| toks[i].to_ascii_uppercase();
    // Where each field's label starts; a value is never taken past the next one.
    let is_label = |i: usize| {
        let u = up(i);
        ["FP", "FRA", "CPU", "REN", "GPU", "UTI", "I-I"].iter().any(|l| u.starts_with(l)) || ((u.starts_with("GA")) && u.len() <= 6)
    };
    let digits = |t: &str| -> Option<(f32, bool)> {
        if !t.chars().any(|c| c.is_ascii_digit()) {
            return None;
        }
        let fixed: String = t
            .chars()
            .filter_map(|c| match c {
                '0'..='9' | '.' => Some(c),
                'B' => Some('8'),
                'S' | 's' => Some('5'),
                'O' | 'o' => Some('0'),
                'I' | 'l' => Some('1'),
                _ => None,
            })
            .collect();
        let fixed = fixed.trim_matches('.');
        let v: f32 = fixed.parse().ok()?;
        Some((v, fixed.contains('.')))
    };
    let value_after = |i: usize| -> Option<(f32, bool)> {
        (i + 1..toks.len().min(i + 5)).take_while(|&j| !is_label(j)).find_map(|j| digits(&toks[j]))
    };
    let label = |pred: &dyn Fn(&str) -> bool| (0..toks.len()).find(|&i| pred(&up(i)));
    // Milliseconds always show one decimal: put a dropped point back.
    let ms = |v: Option<(f32, bool)>| v.map(|(v, dot)| if dot { v } else { v / 10.0 }).filter(|v| (0.5..=200.0).contains(v));
    let frame_ms = ms(label(&|t| t.starts_with("FRA")).and_then(value_after));
    let cpu_ms = ms(label(&|t| t.starts_with("GA") && t.len() <= 6).and_then(value_after));
    // GPU (ms), not GPU Utilization.
    let gpu_ms = ms((0..toks.len()).find(|&i| up(i).starts_with("GPU") && toks.get(i + 1).is_some_and(|n| !n.to_ascii_uppercase().starts_with("UT"))).and_then(value_after));
    let fps_read = label(&|t| t.starts_with("FP")).and_then(value_after).map(|(v, _)| v).filter(|v| (5.0..=1000.0).contains(v));
    // FPS and frame time describe the same thing: keep them only if they agree.
    // When they disagree one of them is misread, and there's no telling which.
    let fps = match (fps_read, frame_ms) {
        (Some(f), Some(ft)) => (((f - 1000.0 / ft) / f).abs() <= 0.2).then_some(f),
        (None, Some(ft)) => Some((1000.0 / ft).round()),
        (Some(f), None) => Some(f),
        (None, None) => None,
    }
    .filter(|f| (20.0..=400.0).contains(f))?;
    // A part can't take longer than the whole frame.
    let within = |v: Option<f32>| v.filter(|v| frame_ms.is_none_or(|ft| *v <= ft * 1.3));
    Some(Reading { fps, frame_ms, cpu_ms: within(cpu_ms), gpu_ms: within(gpu_ms) })
}

/// Played this long without one reading: the player is told, instead of only
/// after 6 minutes. A switch between turns leaves out a few seconds by itself.
const UNREAD_MS: i64 = 20_000;
/// Readings a turn needs to count: it has about 39 at the most.
const ENOUGH: usize = 15;
/// Turns each of the two needs, or there's no telling the app's cost from the
/// game's own ups and downs.
const TURNS: usize = 3;

/// The last result, in the recordings folder.
pub const FILE: &str = "benchmark.json";

pub fn last(root: &Path) -> Option<Benchmark> {
    std::fs::read(root.join(FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok())
}

/// The last test's answer, as Settings shows it.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct Benchmark {
    pub at_ms: i64,
    /// Frames a second while the app records as it normally does, and while
    /// it only watches. None: the game's overlay couldn't be read enough.
    pub with: Option<f32>,
    pub without: Option<f32>,
    /// How far apart the two can come out by the game's own ups and downs: a
    /// difference no bigger than this says nothing.
    pub sway: f32,
}

fn pct(v: &mut [f32], p: f32) -> Option<f32> {
    v.sort_by(f32::total_cmp);
    v.get((v.len().saturating_sub(1) as f32 * p).round() as usize).copied()
}

/// A few numbers' average, and the square of how far it can be off.
fn average(v: &[f32]) -> (f32, f32) {
    let n = v.len() as f32;
    let mean = v.iter().sum::<f32>() / n;
    (mean, v.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / (n - 1.0) / n)
}

#[derive(Debug, Clone)]
pub struct OverheadTest {
    pub started_ms: i64,
    /// Each reading with the number of its turn in `ORDER`.
    pub samples: Vec<(usize, Reading)>,
    /// The last `tick`.
    ticked_ms: Option<i64>,
    /// The last reading, also one too soon after a switch to count: how long
    /// the test had run by then.
    read_at: i64,
}

impl OverheadTest {
    pub fn new(now: i64) -> Self {
        Self { started_ms: now, samples: Vec::new(), ticked_ms: None, read_at: 0 }
    }

    /// Between rounds the time stands still: the results screens and the wait
    /// for the next round run at a speed of their own.
    pub fn tick(&mut self, now: i64, playing: bool) {
        if !playing {
            self.started_ms += now - self.ticked_ms.unwrap_or(now);
        }
        self.ticked_ms = Some(now);
    }

    /// The stage at `now`, or None once the test is over.
    pub fn stage_at(&self, now: i64) -> Option<Stage> {
        let i = ((now - self.started_ms).max(0) / STAGE_MS) as usize;
        ORDER.get(i).copied()
    }

    /// The overlay can't be read right now.
    pub fn unread(&self, now: i64) -> bool {
        now - self.started_ms - self.read_at >= UNREAD_MS
    }

    pub fn total_ms() -> i64 {
        STAGE_MS * ORDER.len() as i64
    }

    pub fn add(&mut self, now: i64, r: Reading) {
        self.read_at = now - self.started_ms;
        let into = (now - self.started_ms).max(0) % STAGE_MS;
        if into < SETTLE_MS {
            return;
        }
        let i = ((now - self.started_ms).max(0) / STAGE_MS) as usize;
        if i < ORDER.len() {
            self.samples.push((i, r));
        }
    }

    /// The one answer the player asked for: the game's speed while the app
    /// records, and while it only watches.
    pub fn result(&self, now: i64) -> Benchmark {
        let of = |s: Stage| {
            let turns: Vec<f32> = (0..ORDER.len()).filter(|i| ORDER[*i] == s).filter_map(|i| {
                let mut fps: Vec<f32> = self.samples.iter().filter(|(at, _)| *at == i).map(|(_, r)| r.fps).collect();
                if fps.len() < ENOUGH { None } else { pct(&mut fps, 0.5) }
            }).collect();
            (turns.len() >= TURNS).then(|| average(&turns))
        };
        match (of(Stage::Normal), of(Stage::Watching)) {
            // 2.5: with this few turns, chance alone stays within it 19 times in 20.
            (Some((with, a)), Some((without, b))) => Benchmark { at_ms: now, with: Some(with), without: Some(without), sway: 2.5 * (a + b).sqrt() },
            _ => Benchmark { at_ms: now, ..Default::default() },
        }
    }

    /// For the log: readings, median FPS, the slow end (10th percentile) and
    /// median frame/CPU/GPU times of both, and the difference.
    pub fn report(&self) -> String {
        let f = |v: Option<f32>| v.map(|x| format!("{x:6.1}")).unwrap_or_else(|| "     -".into());
        let mut out = String::from("Showcase benchmark\n\n                              reads  FPS med  FPS p10  frame ms  CPU-game ms  GPU ms   cost\n");
        let mut prev: Option<f32> = None;
        for s in [Stage::Watching, Stage::Normal] {
            let pick = |g: &dyn Fn(&Reading) -> Option<f32>| self.samples.iter().filter(|(i, _)| ORDER[*i] == s).filter_map(|(_, r)| g(r)).collect::<Vec<f32>>();
            let mut fps = pick(&|r| Some(r.fps));
            let n = fps.len();
            let med = pct(&mut fps, 0.5);
            let low = pct(&mut fps, 0.1);
            let cost = match (prev, med) {
                (Some(p), Some(m)) => format!("{:+6.1} FPS", m - p),
                _ => String::new(),
            };
            out += &format!(
                "{:<29} {:5}  {}   {}   {}      {}     {}   {}\n",
                s.label(),
                n,
                f(med),
                f(low),
                f(pct(&mut pick(&|r| r.frame_ms), 0.5)),
                f(pct(&mut pick(&|r| r.cpu_ms), 0.5)),
                f(pct(&mut pick(&|r| r.gpu_ms), 0.5)),
                cost
            );
            prev = med;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{OcrLine, OcrWord};

    fn line(words: &[(&str, f32)]) -> OcrLine {
        OcrLine::from_words(words.iter().map(|(t, x)| OcrWord { letters: None, again: false, icon: None, clear: None, text: (*t).into(), x: *x, y: 0.2, w: 0.02, h: 0.5, rgb: None }).collect())
    }

    #[test]
    fn reads_the_overlay_as_ocr_sees_it() {
        // Real reads of a 4x crop of the overlay.
        let l = vec![
            line(&[("FPS", 0.068), ("68", 0.112)]),
            line(&[("Frame", 0.161), ("Time", 0.19), ("tns)", 0.22), ("14.6", 0.28)]),
            line(&[("CPU", 0.34), ("•", 0.36), ("Garne", 0.37), ("trts)", 0.41), ("13.9", 0.463)]),
            line(&[("CPU", 0.522), ("-", 0.54), ("Render", 0.55), ("tns)", 0.6)]),
            line(&[("GPU", 0.714), ("lms)", 0.74), ("5.9", 0.796)]),
            line(&[("GPU", 0.85), ("Utiization", 0.87)]),
        ];
        let r = parse_overlay(&l).unwrap();
        assert_eq!(r, Reading { fps: 68.0, frame_ms: Some(14.6), cpu_ms: Some(13.9), gpu_ms: Some(5.9) });
        // Real misreads: decimal points dropped, letters for digits, a
        // missing FPS number (taken from the frame time instead).
        let toks = |ws: &[&str]| vec![line(&ws.iter().enumerate().map(|(i, t)| (*t, i as f32 * 0.05)).collect::<Vec<_>>())];
        let r = parse_overlay(&toks(&["FPS", "Frarne", "Time", "fits)", "164'", "CPU", "-", "Garne", "Irnsl", "157", "CPU", "Render", "tnsl", "6.8", "GPU", "56", "GPU", "I-Itiitzat•on"])).unwrap();
        assert_eq!(r, Reading { fps: 61.0, frame_ms: Some(16.4), cpu_ms: Some(15.7), gpu_ms: Some(5.6) });
        let r = parse_overlay(&toks(&["FPS", "6B", "Frane", "Tine", "fits)", "14S", "CPU", "•", "Gane", "fits)", "14.0", "CPU", "-", "Render", "fits)", "62", "GPU", "52", "GPU", "Utiization", "56%"])).unwrap();
        assert_eq!(r, Reading { fps: 68.0, frame_ms: Some(14.5), cpu_ms: Some(14.0), gpu_ms: Some(5.2) });
        // No overlay: nothing.
        assert!(parse_overlay(&[line(&[("WINNERS", 0.4)])]).is_none());
    }

    #[test]
    fn the_two_take_turns_and_settle() {
        let mut t = OverheadTest::new(0);
        assert_eq!(OverheadTest::total_ms(), 6 * 60_000, "as the page says");
        assert_eq!(t.stage_at(0), Some(Stage::Watching));
        assert_eq!(t.stage_at(STAGE_MS + 1), Some(Stage::Normal));
        assert_eq!(t.stage_at(OverheadTest::total_ms() - 1), Some(Stage::Normal));
        assert_eq!(t.stage_at(OverheadTest::total_ms()), None);
        for s in [Stage::Watching, Stage::Normal] {
            assert_eq!((ORDER.iter().filter(|o| **o == s).count(), Stage::from_u8(s as u8)), (4, Some(s)));
        }
        assert_eq!(Stage::from_u8(0), None, "no test on");
        let r = Reading { fps: 70.0, frame_ms: None, cpu_ms: None, gpu_ms: None };
        t.add(1_000, r); // settling
        t.add(10_000, r);
        t.add(STAGE_MS + 10_000, Reading { fps: 60.0, ..r });
        assert_eq!(t.samples.len(), 2);
        let rep = t.report();
        assert!(rep.contains("-10.0 FPS"), "{rep}");
    }

    /// The whole test with a speed for each turn of `ORDER`, one reading a
    /// second; None: the overlay can't be read then.
    fn played(fps: impl Fn(usize) -> Option<f32>) -> Benchmark {
        let mut t = OverheadTest::new(0);
        for s in 0..OverheadTest::total_ms() / 1000 {
            if let Some(fps) = fps((s * 1000 / STAGE_MS) as usize) {
                t.add(s * 1000, Reading { fps, frame_ms: None, cpu_ms: None, gpu_ms: None });
            }
        }
        t.result(7)
    }

    #[test]
    fn the_result_is_the_speed_with_and_without_and_how_sure_that_is() {
        let speed = |i: usize| if ORDER[i].works() { 140.0 } else { 150.0 };
        assert_eq!(played(|i| Some(speed(i))), Benchmark { at_ms: 7, with: Some(140.0), without: Some(150.0), sway: 0.0 });
        // The game itself gets slower all along: it weighs on both alike.
        let b = played(|i| Some(speed(i) - i as f32));
        assert_eq!(b.without.unwrap() - b.with.unwrap(), 10.0);
        // One turn in a much slower place: not sure any more.
        let b = played(|i| Some(speed(i) - if i == 7 { 40.0 } else { 0.0 }));
        assert_eq!((b.with, b.without), (Some(130.0), Some(150.0)));
        assert!(b.sway > 20.0, "{b:?}");
        // The usual ups and downs of a few FPS don't hide a cost of ten.
        let b = played(|i| Some(speed(i) + [2.0, -1.0, 1.0, -2.0, 0.0, 1.0, -1.0, 2.0][i]));
        assert!(b.sway > 1.0 && b.sway < 5.0, "{b:?}");
    }

    #[test]
    fn the_time_stands_still_between_rounds() {
        let mut t = OverheadTest::new(0);
        t.tick(STAGE_MS / 2, true);
        t.tick(STAGE_MS / 2 + 90_000, false);
        assert_eq!(t.stage_at(STAGE_MS / 2 + 90_000), Some(Stage::Watching), "where it was");
        t.tick(STAGE_MS + 90_000 + 1, true);
        assert_eq!(t.stage_at(STAGE_MS + 90_000 + 1), Some(Stage::Normal));
    }

    #[test]
    fn an_overlay_that_cannot_be_read_is_told_while_playing() {
        let r = Reading { fps: 70.0, frame_ms: None, cpu_ms: None, gpu_ms: None };
        let mut t = OverheadTest::new(0);
        t.tick(UNREAD_MS - 1, true);
        assert!(!t.unread(UNREAD_MS - 1));
        assert!(t.unread(UNREAD_MS));
        t.add(UNREAD_MS, r);
        assert!(!t.unread(UNREAD_MS + 1), "read again");
        // Between rounds nothing is read, and that is fine.
        t.tick(UNREAD_MS + 90_000, false);
        assert!(!t.unread(UNREAD_MS + 90_000));
        // The first seconds after a switch don't count, but were read.
        let n = t.samples.len();
        t.add(t.started_ms + STAGE_MS + 1_000, r);
        assert_eq!((t.samples.len(), t.unread(t.started_ms + STAGE_MS + 2_000)), (n, false));
    }

    #[test]
    fn a_benchmark_that_read_too_little_says_so() {
        assert_eq!(played(|_| None), Benchmark { at_ms: 7, ..Default::default() });
        // The game was closed after half of it: two turns each.
        assert_eq!(played(|i| (i < 4).then_some(100.0)).with, None);
        // One turn couldn't be read: enough is left.
        assert_eq!(played(|i| (i != 2).then_some(100.0)).with, Some(100.0));
    }
}
