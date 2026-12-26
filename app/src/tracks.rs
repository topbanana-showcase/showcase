//! Separate sound tracks beside each chunk: the game alone, every other sound
//! on the PC, and the mic. The chunk's MP4 keeps one mixed track (the whole
//! PC, plus the mic when it's recorded) so exports and old players work as
//! before; the separate tracks are small AAC files next to it, which the
//! replay page plays in step with the video.
//!
//! This module is the pure part: file names, lining packets up on a chunk's
//! timeline, and mixing two tracks. No Windows calls.

use std::collections::VecDeque;

use crate::encoder::{AUDIO_BLOCK, AUDIO_RATE};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Track {
    /// Everything the PC plays (default output device): the MP4's track.
    Mix,
    /// THE FINALS only.
    Game,
    /// Everything except the game (voice chat, music, videos).
    Other,
    /// The user's microphone.
    Mic,
}

/// The tracks written as their own files, in the order the replay lists them.
pub const SIDE: [Track; 3] = [Track::Game, Track::Other, Track::Mic];

impl Track {
    pub fn key(self) -> &'static str {
        match self {
            Track::Mix => "mix",
            Track::Game => "game",
            Track::Other => "other",
            Track::Mic => "mic",
        }
    }

    #[cfg(test)]
    pub fn from_key(k: &str) -> Option<Track> {
        [Track::Mix, Track::Game, Track::Other, Track::Mic].into_iter().find(|t| t.key() == k)
    }

    /// AAC bitrate of the track's own file, in bytes per second (the values
    /// Windows' AAC encoder takes: 12000, 16000, 20000 or 24000).
    pub fn aac_bytes_per_sec(self) -> u32 {
        match self {
            Track::Mix | Track::Game => 20_000, // 160 kbps, as the MP4's track
            Track::Other => 16_000,             // 128 kbps
            Track::Mic => 12_000,               // 96 kbps: a voice
        }
    }
}

/// The file of a chunk's separate track: "X.mp4" -> "X.game.m4a".
pub fn side_file(chunk: &str, t: Track) -> String {
    let stem = chunk.strip_suffix(".mp4").unwrap_or(chunk);
    format!("{stem}.{}.m4a", t.key())
}

/// The chunk a separate-track file belongs to ("X.game.m4a" -> "X.mp4").
pub fn chunk_of_side(file: &str) -> Option<String> {
    let rest = file.strip_suffix(".m4a")?;
    let (stem, key) = rest.rsplit_once('.')?;
    SIDE.iter().any(|t| t.key() == key).then(|| format!("{stem}.mp4"))
}

/// Extra disk space per hour of footage for the separate tracks.
pub fn extra_bytes_per_hour(mic: bool) -> u64 {
    SIDE.iter().filter(|t| mic || **t != Track::Mic).map(|t| t.aac_bytes_per_sec() as u64 * 3600).sum()
}

fn frames_for(d100ns: i64) -> i64 {
    d100ns * AUDIO_RATE as i64 / 10_000_000
}

/// Lines one sound source up on a chunk's timeline: the PCM handed out is
/// continuous from the chunk's start, because the files stamp samples by
/// count. Overlaps are trimmed and gaps filled with silence.
pub struct Lineup {
    t0: i64,
    frames: u64,
}

impl Lineup {
    /// `t0`: the chunk's start (QPC, 100 ns).
    pub fn new(t0: i64) -> Self {
        Self { t0, frames: 0 }
    }

    /// Time covered so far, from the chunk start (100 ns).
    pub fn position_100ns(&self) -> i64 {
        (self.frames as i128 * 10_000_000 / AUDIO_RATE as i128) as i64
    }

    fn cursor(&self) -> i64 {
        self.t0 + self.position_100ns()
    }

    /// PCM to append for a packet starting at `qpc` (empty if it's all
    /// before the cursor). A gap over 20 ms is filled with silence first.
    pub fn place(&mut self, qpc: i64, mut pcm: Vec<u8>) -> Vec<u8> {
        let cur = self.cursor();
        let dur = pcm.len() as i64 / AUDIO_BLOCK as i64 * 10_000_000 / AUDIO_RATE as i64;
        if qpc + dur <= cur {
            return Vec::new();
        }
        let out = if qpc < cur {
            let skip = frames_for(cur - qpc) as usize * AUDIO_BLOCK as usize;
            pcm.drain(..skip.min(pcm.len()));
            pcm
        } else if qpc > cur + 200_000 {
            let gap = frames_for(qpc - cur) as usize * AUDIO_BLOCK as usize;
            let mut v = vec![0u8; gap];
            v.extend_from_slice(&pcm);
            v
        } else {
            pcm
        };
        self.frames += (out.len() / AUDIO_BLOCK as usize) as u64;
        out
    }

    /// Silence to append when the track is over 0.5 s behind `rel` (time from
    /// the chunk start), bringing it to 0.1 s behind. Keeps a source that has
    /// gone quiet from stalling the files.
    pub fn catch_up(&mut self, rel: i64) -> Vec<u8> {
        let behind = rel - self.position_100ns();
        if behind <= 5_000_000 {
            return Vec::new();
        }
        let n = frames_for(behind - 1_000_000).max(0) as usize;
        self.frames += n as u64;
        vec![0u8; n * AUDIO_BLOCK as usize]
    }
}

/// Mixes two lined-up tracks (both continuous from the chunk start) into
/// one, handing out only what both have reached.
#[derive(Default)]
pub struct Mixer {
    a: VecDeque<i16>,
    b: VecDeque<i16>,
}

impl Mixer {
    pub fn push(&mut self, second: bool, pcm: &[u8]) {
        let q = if second { &mut self.b } else { &mut self.a };
        q.extend(pcm.chunks_exact(2).map(|s| i16::from_le_bytes([s[0], s[1]])));
    }

    /// The mixed PCM both tracks cover, with clipping instead of wrapping.
    pub fn take(&mut self) -> Vec<u8> {
        let n = self.a.len().min(self.b.len());
        let mut out = Vec::with_capacity(n * 2);
        for (x, y) in self.a.drain(..n).zip(self.b.drain(..n)) {
            out.extend_from_slice(&mix_sample(x, y).to_le_bytes());
        }
        out
    }
}

/// Keeps the peaks of tracks turned up inside full level (1.0): untouched up to
/// 80% of it, then bent over smoothly. The replay's curve (`softLimit` in
/// ui/sound.js), so a clip sounds like it did there.
pub fn soft_limit(x: f32) -> f32 {
    let a = x.abs();
    if a <= 0.8 { x } else { x.signum() * (0.8 + 0.2 * ((a - 0.8) / 0.2).tanh()) }
}

pub fn mix_sample(a: i16, b: i16) -> i16 {
    (a as i32 + b as i32).clamp(i16::MIN as i32, i16::MAX as i32) as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: i64 = 10_000;

    fn pcm(ms: i64, v: i16) -> Vec<u8> {
        let frames = ms * 48;
        (0..frames * 2).flat_map(|_| v.to_le_bytes()).collect()
    }

    #[test]
    fn side_files_sit_beside_their_chunk() {
        let c = "2026-12-05_20-01-02-123.mp4";
        assert_eq!(side_file(c, Track::Game), "2026-12-05_20-01-02-123.game.m4a");
        assert_eq!(side_file(c, Track::Other), "2026-12-05_20-01-02-123.other.m4a");
        assert_eq!(side_file(c, Track::Mic), "2026-12-05_20-01-02-123.mic.m4a");
        for t in SIDE {
            assert_eq!(chunk_of_side(&side_file(c, t)).as_deref(), Some(c));
            assert_eq!(Track::from_key(t.key()), Some(t));
        }
        assert_eq!(chunk_of_side(c), None);
        assert_eq!(chunk_of_side("x.music.m4a"), None);
        assert_eq!(chunk_of_side("x.m4a"), None);
    }

    #[test]
    fn extra_storage_per_hour() {
        // 160 + 128 + 96 kbps: about 173 MB an hour, 130 MB without the mic.
        assert_eq!(extra_bytes_per_hour(true), 172_800_000);
        assert_eq!(extra_bytes_per_hour(false), 129_600_000);
    }

    #[test]
    fn lineup_trims_overlap_and_fills_gaps() {
        let t0 = 1_000_000_000;
        let mut l = Lineup::new(t0);
        // Before the chunk: dropped.
        assert!(l.place(t0 - 100 * MS, pcm(50, 1)).is_empty());
        // Starts 10 ms early: the first 10 ms are trimmed.
        assert_eq!(l.place(t0 - 10 * MS, pcm(30, 1)).len(), pcm(20, 1).len());
        assert_eq!(l.position_100ns(), 20 * MS);
        // Small jitter (10 ms late) is not padded.
        assert_eq!(l.place(t0 + 30 * MS, pcm(10, 1)).len(), pcm(10, 1).len());
        assert_eq!(l.position_100ns(), 30 * MS);
        // A 100 ms gap is filled with silence before the packet.
        let out = l.place(t0 + 130 * MS, pcm(10, 7));
        assert_eq!(out.len(), pcm(110, 0).len());
        assert!(out[..pcm(100, 0).len()].iter().all(|&b| b == 0));
        assert_eq!(l.position_100ns(), 140 * MS);
    }

    #[test]
    fn lineup_catches_up_a_silent_source() {
        let mut l = Lineup::new(0);
        assert!(l.catch_up(400 * MS).is_empty());
        let pad = l.catch_up(600 * MS);
        assert_eq!(pad.len(), pcm(500, 0).len());
        assert_eq!(l.position_100ns(), 500 * MS);
    }

    #[test]
    fn mixer_hands_out_what_both_tracks_cover() {
        let mut m = Mixer::default();
        m.push(false, &pcm(20, 100));
        assert!(m.take().is_empty(), "nothing until the second track arrives");
        m.push(true, &pcm(10, 50));
        let out = m.take();
        assert_eq!(out.len(), pcm(10, 0).len());
        assert!(out.chunks_exact(2).all(|s| i16::from_le_bytes([s[0], s[1]]) == 150));
        m.push(true, &pcm(10, -30));
        let out = m.take();
        assert!(out.chunks_exact(2).all(|s| i16::from_le_bytes([s[0], s[1]]) == 70));
    }

    #[test]
    fn turned_up_peaks_stay_inside_full_level() {
        for x in [0.0, 0.3, -0.8] {
            assert_eq!(soft_limit(x), x);
        }
        // The same numbers as devtest/sound.test.mjs has for the replay.
        for (x, y) in [(0.9, 0.892_423), (1.0, 0.952_319), (-1.5, -0.999_635), (6.0, 1.0)] {
            assert!((soft_limit(x) - y).abs() < 1e-5, "{x}: {}", soft_limit(x));
        }
        let mut last = -1.1;
        for i in -600..=600 {
            let y = soft_limit(i as f32 / 100.0);
            assert!(y >= last && y.abs() <= 1.0);
            last = y;
        }
    }

    #[test]
    fn mixing_clips_instead_of_wrapping() {
        assert_eq!(mix_sample(30_000, 10_000), i16::MAX);
        assert_eq!(mix_sample(-30_000, -10_000), i16::MIN);
        assert_eq!(mix_sample(1_000, -400), 600);
    }
}
