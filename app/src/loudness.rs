//! The mic and comms at the same level: how loud people talk on each of the
//! two tracks, measured once a game, and what each is played at so they meet.
//! The replay, clips and exports all take it from here (`gains`); the player's
//! sliders come on top. The recordings are never changed.
//!
//! Loudness as in EBU R128 (ITU-R BS.1770): 0.4 s at a time, weighted as ears
//! do, and only the stretches near the loud ones count, so silence and
//! what is faint between the talking don't.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::session::Session;
use crate::store::Store;
use crate::tracks::Track;

/// Less talk than this (seconds) says nothing about how loud somebody is.
const ENOUGH_S: f32 = 10.0;
/// Fainter than this isn't taken for talk and never counts: where nobody spoke
/// a mic measured -38 to -41 (keys, breath). The standard's own floor, -70, let
/// minutes of that hide a few words, and the mic was turned up.
const TALK: f32 = -35.0;
/// The standard's floor.
#[cfg(test)]
const FLOOR: f32 = -70.0;
/// At most this many dB up or down.
const MOST: f32 = 10.0;
/// Closer than this is the same level to the ear: left as recorded.
const SAME: f32 = 1.0;

/// How loud people talk on a game's tracks (LUFS); None: hardly anybody does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Voices {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mic: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other: Option<f32>,
}

impl Voices {
    /// What the mic and comms are turned by, in dB: each half of the way.
    fn turn(&self) -> (f32, f32) {
        match (self.mic, self.other) {
            (Some(m), Some(o)) if (m - o).abs() >= SAME => {
                let half = ((o - m) / 2.0).clamp(-MOST, MOST);
                (half, -half)
            }
            _ => (0.0, 0.0),
        }
    }
}

/// What each track that isn't played as recorded is played at. `on`: the
/// player's switch (`Settings::same_level`).
pub fn gains(s: &Session, on: bool) -> BTreeMap<&'static str, f32> {
    let (mic, other) = s.voices.filter(|_| on).unwrap_or_default().turn();
    if mic == 0.0 { BTreeMap::new() } else { [(Track::Mic, mic), (Track::Other, other)].map(|(t, db)| (t.key(), 10f32.powf(db / 20.0))).into() }
}

/// How loud each track goes into a saved video: the sliders (None: all in the
/// middle) on top of the same level. None: everything as recorded.
pub fn levels(s: &Session, on: bool, sliders: Option<&HashMap<String, f32>>) -> Option<HashMap<&'static str, f32>> {
    let g = gains(s, on);
    if sliders.is_none() && g.is_empty() {
        return None;
    }
    let of = |k: &str| sliders.and_then(|l| l.get(k)).copied().unwrap_or(1.0) * g.get(k).copied().unwrap_or(1.0);
    Some(crate::tracks::SIDE.iter().map(|t| (t.key(), of(t.key()))).collect())
}

/// Whether its voices are still to be measured: both tracks are there.
pub fn wanted(store: &Store, s: &Session) -> bool {
    s.voices.is_none() && s.chunks.iter().any(|c| both(store, &c.file).is_some())
}

fn both(store: &Store, file: &str) -> Option<[std::path::PathBuf; 2]> {
    let t = store.chunk_tracks(file);
    let of = |k| t.iter().find(|x| x.0 == k).map(|x| x.1.clone());
    Some([of(Track::Mic)?, of(Track::Other)?])
}

/// Measures a game's two voices (a few seconds; the files are only read).
/// None: stopped. An error if a track couldn't be read at all, which says
/// nothing about who talks on it.
pub fn measure(store: &Store, s: &Session, stop: &dyn Fn() -> bool) -> Result<Option<Voices>> {
    let t = std::time::Instant::now();
    let files: Vec<_> = s.chunks.iter().filter_map(|c| both(store, &c.file)).collect();
    // Both tracks side by side.
    let tracks = crate::readahead::each(&[0, 1], 2, stop, |&n, stop| {
        let (mut m, mut read) = (Meter::default(), false);
        for f in files.iter().map(|f| &f[n]) {
            match m.file(f, stop) {
                Ok(()) => read = true,
                Err(e) => log::warn!("loudness: {}: {e:#}", f.display()),
            }
            if stop() {
                break;
            }
        }
        read.then(|| (m.talk(), m.peak_db()))
    });
    if stop() {
        return Ok(None);
    }
    let [Some((mic, mic_peak)), Some((other, peak))] = tracks[..] else { bail!("a sound track couldn't be read") };
    // Talk of None is hardly any: silent, or only too quiet. The mic gave its
    // loudest while it was recorded: a track far below that lost it on the way.
    log::info!("loudness {}: mic {mic:?} (its track's loudest {mic_peak:?} dB, the mic's own {:?}), comms {other:?} ({peak:?} dB), in {:.1} s", s.id, s.mic.as_ref().and_then(|m| m.loudest_db), t.elapsed().as_secs_f32());
    Ok(Some(Voices { mic, other }))
}

/// Measures them and keeps it in the report, unless that is done.
pub fn keep(store: &Store, id: &str, stop: &dyn Fn() -> bool) -> Result<Session> {
    let s = store.load_session(id)?;
    if !wanted(store, &s) {
        return Ok(s);
    }
    let Some(v) = measure(store, &s, stop)? else { return Ok(s) };
    put(store, id, v)
}

pub fn put(store: &Store, id: &str, v: Voices) -> Result<Session> {
    Ok(store.edit(id, |s| Ok(s.voices = Some(v)))?.0)
}

const RATE: usize = crate::encoder::AUDIO_RATE as usize;
/// A new 0.4 s stretch begins every 0.1 s.
const STEP: usize = RATE / 10;

/// BS.1770's weighting at 48 kHz (b0, b1, b2, a1, a2): the head, then the lows.
const WEIGHTING: [[f64; 5]; 2] = [
    [1.53512485958697, -2.69169618940638, 1.19839281085285, -1.69065929318241, 0.73248077421585],
    [1.0, -2.0, 1.0, -1.99004745483398, 0.99007225036621],
];

#[derive(Default)]
struct Meter {
    /// The filters' memory, per channel.
    past: [[[f64; 2]; 2]; 2],
    sum: f64,
    n: usize,
    /// The last tenths of a second of this file.
    steps: Vec<f64>,
    /// Power of each 0.4 s.
    blocks: Vec<f64>,
    /// The loudest sample.
    peak: f64,
}

impl Meter {
    /// Stereo, 1.0 is full level.
    fn push(&mut self, frame: [f64; 2]) {
        for (past, mut x) in self.past.iter_mut().zip(frame) {
            self.peak = self.peak.max(x.abs());
            for (p, [b0, b1, b2, a1, a2]) in past.iter_mut().zip(WEIGHTING) {
                let y = b0 * x + p[0];
                *p = [b1 * x - a1 * y + p[1], b2 * x - a2 * y];
                x = y;
            }
            self.sum += x * x;
        }
        self.n += 1;
        if self.n == STEP {
            self.steps.push(self.sum / STEP as f64);
            (self.sum, self.n) = (0.0, 0);
            if let [.., a, b, c, d] = self.steps[..] {
                self.blocks.push((a + b + c + d) / 4.0);
            }
        }
    }

    fn file(&mut self, path: &Path, stop: &dyn Fn() -> bool) -> Result<()> {
        *self = Self { blocks: std::mem::take(&mut self.blocks), peak: self.peak, ..Self::default() };
        crate::clip::each_sound(path, &mut |pcm| {
            for f in pcm.chunks_exact(4) {
                self.push([[f[0], f[1]], [f[2], f[3]]].map(|b| i16::from_le_bytes(b) as f64 / 32768.0));
            }
            !stop()
        })
    }

    /// How loud what's over `floor` is, and for how many seconds: only what is
    /// within 10 dB of its average counts.
    fn loudness(&self, floor: f32) -> (f32, f32) {
        let lufs = |p: f64| -0.691 + 10.0 * p.max(1e-12).log10();
        let mean = |over: f64| {
            let (n, sum) = self.blocks.iter().filter(|&&p| lufs(p) > over).fold((0, 0.0), |(n, s), p| (n + 1, s + p));
            (lufs(sum / f64::from(n.max(1))), n)
        };
        let floor = floor as f64;
        let (l, n) = mean(floor.max(mean(floor).0 - 10.0));
        (l as f32, n as f32 / 10.0)
    }

    /// As `audio::in_db`.
    fn peak_db(&self) -> Option<f32> {
        crate::audio::in_db((self.peak * 32768.0) as u32)
    }

    fn talk(&self) -> Option<f32> {
        let (l, s) = self.loudness(TALK);
        (s >= ENOUGH_S).then_some((l * 10.0).round() / 10.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Seconds of a tone at this peak level (dB under full), both channels.
    fn tone(m: &mut Meter, s: f64, db: f64) {
        for i in 0..(s * RATE as f64) as usize {
            let x = 10f64.powf(db / 20.0) * (i as f64 * 1000.0 * std::f64::consts::TAU / RATE as f64).sin();
            m.push([x, x]);
        }
    }

    fn game(mic: Option<f32>, other: Option<f32>) -> Session {
        let mut s = crate::edit::saved::game();
        s.voices = Some(Voices { mic, other });
        s
    }

    fn db(g: f32) -> f32 {
        20.0 * g.log10()
    }

    /// EBU Tech 3341, cases 1 and 3: the tone's own level, whatever quieter
    /// parts are around it.
    #[test]
    fn measures_as_the_standard_says() {
        let mut m = Meter::default();
        tone(&mut m, 20.0, -23.0);
        assert!((m.loudness(FLOOR).0 + 23.0).abs() < 0.1, "{:?}", m.loudness(FLOOR));
        let mut m = Meter::default();
        tone(&mut m, 10.0, -36.0);
        tone(&mut m, 60.0, -23.0);
        tone(&mut m, 10.0, -36.0);
        assert!((m.loudness(FLOOR).0 + 23.0).abs() < 0.1, "{:?}", m.loudness(FLOOR));
    }

    /// Most of a voice track is silence with keys and breath in it: a minute
    /// of talk in twenty minutes measures as the talk alone.
    #[test]
    fn only_the_talk_counts() {
        let mut m = Meter::default();
        tone(&mut m, 600.0, -75.0);
        tone(&mut m, 60.0, -18.0);
        tone(&mut m, 60.0, -42.0);
        assert!((m.talk().unwrap() + 18.0).abs() < 0.3, "{:?}", m.talk());
    }

    #[test]
    fn hardly_any_talk_is_left_alone() {
        let mut m = Meter::default();
        assert_eq!(m.talk(), None, "nothing recorded");
        tone(&mut m, 300.0, -84.0);
        assert_eq!(m.talk(), None, "a muted mic, as in the games of December 5");
        assert!((m.peak_db().unwrap() + 84.0).abs() < 1.0 && Meter::default().peak_db().is_none(), "{:?}", m.peak_db());
        tone(&mut m, 90.0, -39.0);
        assert_eq!(m.talk(), None, "only keys and breath");
        tone(&mut m, 5.0, -18.0);
        assert_eq!(m.talk(), None, "a few words, however long the keys go on");
        tone(&mut m, 15.0, -18.0);
        assert!((m.talk().unwrap() + 18.0).abs() < 0.3, "enough of them, over minutes of keys: {:?}", m.talk());
        assert!(gains(&game(None, Some(-17.0)), true).is_empty() && levels(&game(None, Some(-17.0)), true, None).is_none());
        assert!(gains(&game(Some(-17.0), None), true).is_empty(), "nobody on comms");
    }

    #[test]
    fn both_meet_half_way() {
        let g = gains(&game(Some(-14.0), Some(-24.0)), true);
        assert!((db(g["mic"]) + 5.0).abs() < 0.01 && (db(g["other"]) - 5.0).abs() < 0.01 && !g.contains_key("game"), "{g:?}");
        assert!(gains(&game(Some(-16.7), Some(-16.8)), true).is_empty(), "the same to the ear");
        let g = gains(&game(Some(-34.0), Some(-6.0)), true);
        assert!((db(g["mic"]) - MOST).abs() < 0.01, "never more than so much: {g:?}");
    }

    /// The sliders come on top, the game stays as it is, and with nothing to
    /// change a saved video keeps the recording's own sound.
    #[test]
    fn the_sliders_come_on_top() {
        let s = game(Some(-14.0), Some(-24.0));
        let all = levels(&s, true, None).unwrap();
        assert_eq!(all["game"], 1.0);
        let mine = HashMap::from([("game".into(), 0.5), ("other".into(), 1.0), ("mic".into(), 0.4)]);
        let l = levels(&s, true, Some(&mine)).unwrap();
        assert!((l["mic"] - 0.4 * all["mic"]).abs() < 1e-6 && l["other"] == all["other"] && l["game"] == 0.5);
        assert_eq!(levels(&game(Some(-17.8), Some(-17.5)), true, None), None);
        // Switched off: as recorded, and only the sliders.
        assert!(gains(&s, false).is_empty() && levels(&s, false, None).is_none());
        assert_eq!(levels(&s, false, Some(&mine)).unwrap()["mic"], 0.4);
        assert_eq!(levels(&game(Some(-17.8), Some(-17.5)), true, Some(&mine)).unwrap()["mic"], 0.4);
    }

    /// The whole way, on real sound files and a thread that never decoded any:
    /// measured, kept, the files untouched. (A decoder that wasn't started once
    /// had every game down as one nobody talks in.)
    #[test]
    fn a_game_is_measured_and_its_files_stay_as_they_are() {
        let dir = std::env::temp_dir().join(format!("finals_loudness_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::new(&dir).unwrap();
        let mut s = game(None, None);
        s.voices = None;
        s.chunks = vec![crate::session::ChunkRef::new("a.mp4", 0, 15_000)];
        store.save_session(&s).unwrap();
        for (t, db) in [(Track::Mic, -12.0f64), (Track::Other, -24.0)] {
            let w = crate::track_writer::TrackWriter::new(&store.chunk_path(&crate::tracks::side_file("a.mp4", t)), t);
            for k in 0..150 {
                let of = |i: usize| (10f64.powf(db / 20.0) * ((k * STEP + i) as f64 * 1000.0 * std::f64::consts::TAU / RATE as f64).sin() * 32767.0) as i16;
                w.send((0..STEP).flat_map(|i| [of(i), of(i)]).flat_map(i16::to_le_bytes).collect());
            }
            w.finish();
        }
        let files = || ["a.mic.m4a", "a.other.m4a"].map(|f| std::fs::read(store.chunk_path(f)).unwrap());
        let before = files();
        assert!(before.iter().all(|f| f.len() > 10_000));
        let v = std::thread::scope(|t| t.spawn(|| keep(&store, &s.id, &|| false).unwrap()).join().unwrap()).voices.unwrap();
        assert!((v.mic.unwrap() + 12.0).abs() < 0.5 && (v.other.unwrap() + 24.0).abs() < 0.5, "{v:?}");
        assert_eq!(store.load_session(&s.id).unwrap().voices, Some(v));
        assert!(before == files(), "only read");
        // Tracks that can't be read say nothing: tried again the next time.
        store.save_session(&s).unwrap();
        std::fs::write(store.chunk_path("a.mic.m4a"), b"no sound").unwrap();
        assert!(keep(&store, &s.id, &|| false).is_err() && store.load_session(&s.id).unwrap().voices.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Real recordings, only read: LOUDNESS_ROOT is a recordings folder.
    #[test]
    fn real_games() {
        let Ok(root) = std::env::var("LOUDNESS_ROOT") else { return };
        let store = Store { root: root.into() };
        let mut without = 0;
        for f in std::fs::read_dir(store.sessions_dir()).unwrap().flatten() {
            let mut s = store.load_session(&f.path().file_stem().unwrap().to_string_lossy()).unwrap();
            s.voices = None;
            if !wanted(&store, &s) {
                without += 1;
                continue;
            }
            let t = std::time::Instant::now();
            s.voices = measure(&store, &s, &|| false).unwrap();
            let took = t.elapsed().as_secs_f32();
            let v = s.voices.unwrap();
            // Measured again as a clip gets them: each track at its level.
            let l = levels(&s, true, None).unwrap_or_default();
            let after = Track::from_key("mic").into_iter().chain(Track::from_key("other")).map(|t| {
                let mut m = Meter::default();
                for c in &s.chunks {
                    let f = store.chunk_path(&crate::tracks::side_file(&c.file, t));
                    let part = crate::clip::Part { path: f.clone(), from_ms: 0, to_ms: c.end_ms - c.start_ms, tracks: vec![(f, l.get(t.key()).copied().unwrap_or(1.0))], joined: (false, false) };
                    m = Meter { blocks: m.blocks, ..Meter::default() };
                    for b in crate::clip::sound(&part).unwrap().chunks_exact(4) {
                        m.push([[b[0], b[1]], [b[2], b[3]]].map(|b| i16::from_le_bytes(b) as f64 / 32768.0));
                    }
                }
                m.loudness(TALK).0
            });
            println!("{} mic {:?} comms {:?} -> {:.1?} ({took:.1} s) {:.2?}", s.id, v.mic, v.other, after.collect::<Vec<_>>(), gains(&s, true));
        }
        println!("{without} games without both tracks");
    }
}
