//! Separate sound tracks beside each chunk: the game alone, voice chat (or, if the
//! player wants all he hears, every other sound on the PC), and the mic. The chunk's
//! MP4 keeps one track with all of them so exports and old players work as
//! before; the separate tracks are small AAC files next to it, which the
//! replay page plays in step with the video.
//!
//! This module is the pure part: file names, lining packets up on a chunk's
//! timeline, and mixing them. No Windows calls.

use std::collections::VecDeque;

use crate::encoder::{AUDIO_BLOCK, AUDIO_RATE};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Track {
    /// Everything the PC plays (default output device).
    Mix,
    /// THE FINALS only.
    Game,
    /// Voice chat; or everything except the game (`Settings::voice_only` off).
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

/// A sound behind by more than this isn't late: the PC slept (100 ns). It goes on
/// from now. Hours of silence, handed on piece by piece, took gigabytes of memory
/// and minutes, and until then no sound was recorded. No file goes on over so
/// long a gap either (`capture::paused`).
pub const SLEPT: i64 = 30 * 10_000_000;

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

    pub fn t0(&self) -> i64 {
        self.t0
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
        if rel - self.position_100ns() <= 5_000_000 {
            return Vec::new();
        }
        self.fill_to(rel - 1_000_000)
    }

    /// Silence to append so that the track reaches `rel`.
    pub fn fill_to(&mut self, rel: i64) -> Vec<u8> {
        let n = frames_for(rel - self.position_100ns()).max(0) as usize;
        self.frames += n as u64;
        vec![0u8; n * AUDIO_BLOCK as usize]
    }
}

/// Mixes lined-up tracks (all continuous from the chunk start) into one,
/// handing out only what all of them have reached.
pub struct Mixer(Vec<(Track, VecDeque<i16>)>);

impl Mixer {
    pub fn new(of: impl IntoIterator<Item = Track>) -> Self {
        Self(of.into_iter().map(|t| (t, VecDeque::new())).collect())
    }

    /// A track that isn't one of them is left out.
    pub fn push(&mut self, track: Track, pcm: &[u8]) {
        if let Some((_, q)) = self.0.iter_mut().find(|(t, _)| *t == track) {
            q.extend(samples(pcm));
        }
    }

    /// The mixed PCM all tracks cover.
    pub fn take(&mut self) -> Vec<u8> {
        let n = self.0.iter().map(|(_, q)| q.len()).min().unwrap_or(0);
        sum(self.0.iter_mut().map(|(_, q)| q), n)
    }
}

fn samples(pcm: &[u8]) -> impl Iterator<Item = i16> {
    pcm.chunks_exact(2).map(|s| i16::from_le_bytes([s[0], s[1]]))
}

/// The next `n` samples of each together, silence where one has none, with clipping
/// instead of wrapping.
fn sum<'a>(tracks: impl Iterator<Item = &'a mut VecDeque<i16>>, n: usize) -> Vec<u8> {
    let mut all = vec![0i32; n];
    for q in tracks {
        let there = n.min(q.len());
        all.iter_mut().zip(q.drain(..there)).for_each(|(a, x)| *a += x as i32);
    }
    all.into_iter().flat_map(|x| (x.clamp(i16::MIN as i32, i16::MAX as i32) as i16).to_le_bytes()).collect()
}

/// The sound of several programs, that come and go, as one without a gap: silence
/// with none of them. Each hands in packets by the clock.
pub struct Blend {
    t0: i64,
    /// Handed out so far.
    frames: i64,
    /// From there on, by a number of its own.
    lanes: Vec<(u32, VecDeque<i16>)>,
}

impl Blend {
    /// It waits this long for one that is late (100 ns). Longer, and the chunk's
    /// files would go on without it (`Lineup::catch_up`).
    const PATIENCE: i64 = 3_000_000;
    /// With none there: as far behind as the others are then (`audio`).
    const BEHIND: i64 = 300_000;

    pub fn new(t0: i64) -> Self {
        Self { t0, frames: 0, lanes: Vec::new() }
    }

    fn at(&self, frames: i64) -> i64 {
        self.t0 + (frames as i128 * 10_000_000 / AUDIO_RATE as i128) as i64
    }

    fn end(&self, lane: &VecDeque<i16>) -> i64 {
        self.at(self.frames + lane.len() as i64 / 2)
    }

    /// See `SLEPT`.
    fn wake(&mut self, now: i64) {
        if now - self.at(self.frames) > SLEPT {
            (self.t0, self.frames) = (now - Self::BEHIND, 0);
            self.lanes.iter_mut().for_each(|l| l.1.clear());
        }
    }

    pub fn place(&mut self, id: u32, qpc: i64, pcm: Vec<u8>) {
        self.wake(qpc);
        let i = self.lanes.iter().position(|l| l.0 == id).unwrap_or_else(|| {
            self.lanes.push((id, VecDeque::new()));
            self.lanes.len() - 1
        });
        let mut l = Lineup { t0: self.t0, frames: (self.frames + self.lanes[i].1.len() as i64 / 2) as u64 };
        self.lanes[i].1.extend(samples(&l.place(qpc, pcm)));
    }

    /// That one is gone.
    pub fn leave(&mut self, id: u32) {
        self.lanes.retain(|l| l.0 != id);
    }

    /// What all of them have by `now`, and when it starts.
    pub fn take(&mut self, now: i64) -> Option<(i64, Vec<u8>)> {
        self.wake(now);
        let all = self.lanes.iter().map(|l| self.end(&l.1)).min().unwrap_or(now - Self::BEHIND);
        let n = (frames_for(all.max(now - Self::PATIENCE) - self.t0) - self.frames).min(2 * AUDIO_RATE as i64);
        if n < AUDIO_RATE as i64 / 100 {
            return None;
        }
        let from = self.at(self.frames);
        self.frames += n;
        Some((from, sum(self.lanes.iter_mut().map(|l| &mut l.1), n as usize * 2)))
    }
}

/// Keeps the peaks of tracks turned up inside full level (1.0): untouched up to
/// 80% of it, then bent over smoothly. The replay's curve (`softLimit` in
/// ui/sound.js), so a clip sounds like it did there.
pub fn soft_limit(x: f32) -> f32 {
    let a = x.abs();
    if a <= 0.8 { x } else { x.signum() * (0.8 + 0.2 * ((a - 0.8) / 0.2).tanh()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: i64 = 10_000;

    fn pcm(ms: i64, v: i16) -> Vec<u8> {
        let frames = ms * 48;
        (0..frames * 2).flat_map(|_| v.to_le_bytes()).collect()
    }

    /// It handed on all the hours the PC slept, as silence, at once.
    #[test]
    fn voice_chat_goes_on_from_now_after_the_pc_slept() {
        const HOUR: i64 = 3_600_000 * MS;
        let mut b = Blend::new(0);
        b.place(1, 0, pcm(1_000, 100));
        assert_eq!(b.take(1_000 * MS).unwrap(), (0, pcm(1_000, 100)));
        // With no voice app there, and with one that speaks again first.
        let mut bytes = 0;
        let mut takes = |b: &mut Blend, now: i64| {
            while let Some((from, pcm)) = b.take(now) {
                assert!(now - from < 2_000 * MS, "of now");
                bytes += pcm.len();
            }
        };
        takes(&mut b, 8 * HOUR);
        b.place(1, 16 * HOUR, pcm(1_000, 100));
        takes(&mut b, 16 * HOUR + 1_000 * MS);
        assert!(bytes < pcm(2_000, 0).len(), "{bytes} bytes");
        b.place(1, 16 * HOUR + 1_000 * MS, pcm(100, 7));
        assert_eq!(b.take(16 * HOUR + 1_100 * MS).unwrap().1, pcm(100, 7));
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
    fn mixer_hands_out_what_all_tracks_cover() {
        let mut m = Mixer::new([Track::Game, Track::Other, Track::Mic]);
        m.push(Track::Game, &pcm(20, 100));
        m.push(Track::Mic, &pcm(20, 1));
        assert!(m.take().is_empty(), "nothing until the last track arrives");
        m.push(Track::Other, &pcm(10, 50));
        m.push(Track::Mix, &pcm(10, 9_999)); // not one of them
        assert_eq!(m.take(), pcm(10, 151));
        m.push(Track::Other, &pcm(10, -30));
        assert_eq!(m.take(), pcm(10, 71));
        assert!(m.take().is_empty());
        let mut one = Mixer::new([Track::Mix]);
        one.push(Track::Mix, &pcm(10, 7));
        assert_eq!(one.take(), pcm(10, 7));
        assert!(Mixer::new([]).take().is_empty());
    }

    /// Programs start, are late, and go: what comes out never has a gap, never runs
    /// ahead, and each is heard when it played.
    #[test]
    fn programs_that_come_and_go_are_one_sound_in_step() {
        let (t0, mut b) = (5_000_000_000, Blend::new(5_000_000_000));
        let mut out = Vec::new();
        let mut take = |b: &mut Blend, ms: i64| {
            while let Some((from, p)) = b.take(t0 + ms * MS) {
                assert_eq!(from, t0 + out.len() as i64 / 4 * 10_000_000 / 48_000, "right after the last");
                out.extend(p);
            }
            out.len() as i64 / 4 / 48
        };
        assert_eq!(take(&mut b, 1_000), 970, "nobody there: silence, just behind");
        b.place(1, t0 + 1_000 * MS, pcm(10, 100));
        assert_eq!(take(&mut b, 1_010), 1_010);
        b.place(1, t0 + 1_010 * MS, pcm(100, 100));
        b.place(2, t0 + 1_050 * MS, pcm(20, 7));
        assert_eq!(take(&mut b, 1_110), 1_070, "both have that much");
        assert_eq!(take(&mut b, 1_300), 1_070, "the second is late: waited for");
        b.place(1, t0 + 1_110 * MS, pcm(290, 100));
        assert_eq!(take(&mut b, 1_400), 1_100, "but not for ever");
        b.place(2, t0 + 1_070 * MS, pcm(330, 7)); // its first 30 ms are too late
        assert_eq!(take(&mut b, 1_400), 1_400);
        b.leave(1);
        b.place(2, t0 + 1_400 * MS, pcm(50, 7));
        assert_eq!(take(&mut b, 1_450), 1_450);
        b.leave(2);
        assert_eq!(take(&mut b, 1_500), 1_470);
        let at = |ms: i64| i16::from_le_bytes([out[(ms * 48 * 4) as usize], out[(ms * 48 * 4) as usize + 1]]);
        let heard: Vec<_> = [500, 980, 1_000, 1_040, 1_060, 1_080, 1_105, 1_399, 1_430, 1_460].map(at).into();
        assert_eq!(heard, [0, 0, 100, 100, 107, 100, 107, 107, 7, 0]);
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
        let of = |a, b| {
            let mut m = Mixer::new([Track::Game, Track::Mic]);
            m.push(Track::Game, &pcm(1, a));
            m.push(Track::Mic, &pcm(1, b));
            i16::from_le_bytes(m.take()[..2].try_into().unwrap())
        };
        assert_eq!((of(30_000, 10_000), of(-30_000, -10_000), of(1_000, -400)), (i16::MAX, i16::MIN, 600));
    }
}
