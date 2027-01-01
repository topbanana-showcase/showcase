//! The montage of the Highlights page as a file, just as Watch plays it. The
//! page says what is in it (`plan` in ui/film.js): the scenes, every sound with
//! how loud it is at each moment, and how the mix is pressed together. Here it's
//! only put together, with the clip maker's own pieces (clip.rs, clipshow.rs).

use std::path::{Path, PathBuf};

use anyhow::{Result, ensure};

use crate::clip::{Part, frames, sounds};
use crate::clipshow::Seams;
use crate::encoder::AUDIO_RATE;
use crate::tracks::{Track, side_file};

/// Longer than any montage: more isn't one, and all its sound is held at once.
const MAX_S: f64 = 180.0;

/// A stretch of a file, in seconds from its start.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct Stretch {
    path: PathBuf,
    from: f64,
    to: f64,
}

impl Stretch {
    fn part(&self) -> Part {
        let ms = |s: f64| (s * 1000.0).round() as i64;
        Part { path: self.path.clone(), from_ms: ms(self.from), to_ms: ms(self.to), tracks: vec![], joined: (false, false) }
    }
}

/// How a scene comes in: straight, out of the logo's white flash, or after the
/// red doors that close over the one before it.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum Into {
    Cut,
    Flash,
    Doors,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct Scene {
    #[serde(flatten)]
    of: Stretch,
    into: Into,
    /// From here on (seconds of the file) its last picture stays, and it ends in black.
    #[serde(default)]
    stay: Option<f64>,
}

/// One sound, over all the files it goes on in. `at`: when it starts in the film.
/// `curve`: how loud it is when, in seconds of the film, in straight lines.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct Heard {
    parts: Vec<Stretch>,
    at: f64,
    gain: f32,
    curve: Vec<(f64, f32)>,
}

/// The settings of the page's compressor (DynamicsCompressorNode in a browser),
/// and how loud it all is after it.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct Press {
    threshold: f32,
    knee: f32,
    ratio: f32,
    attack: f32,
    release: f32,
    after: f32,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Plan {
    scenes: Vec<Scene>,
    sounds: Vec<Heard>,
    press: Press,
    /// The picture at its start is what Discord shows of it (`clip::Job`). One put
    /// together by an older version has none.
    #[serde(default)]
    cover: Option<Stretch>,
}

/// What the file is called.
pub fn name() -> String {
    format!("Montage - {}.mp4", chrono::Local::now().format("%Y-%m-%d %H-%M"))
}

impl Plan {
    fn stretches(&self) -> impl Iterator<Item = &Stretch> {
        self.scenes.iter().map(|s| &s.of).chain(self.sounds.iter().flat_map(|s| &s.parts)).chain(&self.cover)
    }

    pub(crate) fn cover(&self) -> Option<Part> {
        self.cover.as_ref().map(Stretch::part)
    }

    /// The videos it is made of.
    pub fn videos(&self) -> impl Iterator<Item = &Path> {
        self.scenes.iter().map(|s| s.of.path.as_path())
    }

    /// The recordings its pictures and sounds are from, by their videos' names.
    pub fn recordings(&self) -> Vec<String> {
        let name = |s: &Stretch| s.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        self.stretches().map(name).map(|n| crate::tracks::chunk_of_side(&n).unwrap_or(n)).collect()
    }

    /// Only files of recorded games, only the game's own sound of them, never a
    /// voice, and nothing that can't be a montage.
    pub fn check(&self, ours: impl Fn(&Path) -> bool) -> Result<()> {
        let all: f64 = self.stretches().map(|s| s.to - s.from).sum();
        ensure!(!self.scenes.is_empty() && self.stretches().all(|s| s.from >= 0.0 && s.to > s.from) && all <= MAX_S * 2.0, "that's no montage");
        ensure!(self.sounds.iter().all(|s| !s.curve.is_empty() && !s.parts.is_empty() && (0.0..MAX_S).contains(&s.at)), "that's no montage");
        let game = side_file("", Track::Game);
        ensure!(self.sounds.iter().flat_map(|s| &s.parts).all(|p| p.path.to_string_lossy().ends_with(&game)), "only the game's sound goes in a montage");
        ensure!(self.stretches().all(|s| ours(&s.path)), "a video of it isn't there anymore");
        Ok(())
    }

    /// The scenes, one after the other. They are silent: the sound isn't cut
    /// where they are.
    pub(crate) fn parts(&self) -> Vec<Part> {
        self.scenes.iter().map(|s| Part { tracks: vec![(s.of.path.clone(), 0.0)], ..s.of.part() }).collect()
    }

    /// All that is heard, and what lies over the picture.
    pub(crate) fn seams(&self) -> Result<Seams> {
        let (mut end, mut flash, mut doors, mut stay) = (0, None, None, None);
        for (i, s) in self.scenes.iter().enumerate() {
            match s.into {
                // The first one has nothing to come out of.
                Into::Flash if i > 0 => flash = flash.or(Some(end)),
                Into::Doors if i > 0 => doors = Some(end),
                _ => {}
            }
            stay = s.stay.map(|t| end + ((t - s.of.from) * 1000.0).round() as i64);
            end += s.of.part().len_ms();
        }
        let mut mix = vec![0f32; frames(end) * 2];
        for s in &self.sounds {
            let last = s.parts.len() - 1;
            let parts: Vec<_> = s.parts.iter().enumerate().map(|(i, p)| Part { joined: (i > 0, i < last), ..p.part() }).collect();
            let at = (s.at * AUDIO_RATE as f64).round() as usize;
            for (i, (f, m)) in sounds(&parts)?.chunks_exact(4).zip(mix.get_mut(at * 2..).unwrap_or_default().chunks_exact_mut(2)).enumerate() {
                let gain = s.gain * level(&s.curve, (at + i) as f64 / AUDIO_RATE as f64);
                m[0] += i16::from_le_bytes([f[0], f[1]]) as f32 * gain;
                m[1] += i16::from_le_bytes([f[2], f[3]]) as f32 * gain;
            }
        }
        press(&mut mix, &self.press);
        Ok(Seams::film(flash, doors, stay, end, mix))
    }
}

/// How loud a curve is at a time.
fn level(curve: &[(f64, f32)], t: f64) -> f32 {
    match curve.iter().position(|p| p.0 > t) {
        None => curve.last().map_or(0.0, |p| p.1),
        Some(0) => curve[0].1,
        Some(i) => {
            let ((a, x), (b, y)) = (curve[i - 1], curve[i]);
            x + (y - x) * ((t - a) / (b - a)) as f32
        }
    }
}

/// How long the compressor hears ahead, and how fast its ear lets go of a peak.
const AHEAD_S: f32 = 0.006;
const EAR_S: f32 = 0.010;
/// Back up it goes 5 dB in this much of the release time: the quicker the more
/// there is to go back (12 dB or more, 8, 4, none).
const BACK_DB: f32 = 5.0;
const BACK: [f32; 5] = [0.09, 0.16, 0.42, 0.98, 0.98];

/// Presses the mix (stereo, 16-bit scale) together as a browser's compressor
/// does, so the file sounds like Watch.
fn press(mix: &mut [f32], p: &Press) {
    let rate = AUDIO_RATE as f32;
    let (attack, ear) = ((p.attack * rate).max(1.0), 1.0 / (EAR_S * rate));
    // By how much one as loud as this is turned down, in dB.
    let down = |db: f32| {
        let over = db - p.threshold;
        let least = 1.0 / p.ratio - 1.0;
        if over <= 0.0 { 0.0 } else if over < p.knee { least * over * over / (2.0 * p.knee) } else { least * (over - p.knee / 2.0) }
    };
    let times = |db: f32| 10f32.powf(db / 20.0);
    // What the loudest there is loses, all of it gets back, but not all of that.
    let up = times(-0.6 * down(0.0)) * p.after;
    let ahead = (AHEAD_S * rate) as usize;
    let (mut heard, mut now, mut most) = (0f32, 0f32, 0.5f32);
    for i in 0..mix.len() / 2 {
        let peak = mix.get((i + ahead) * 2..(i + ahead) * 2 + 2).map_or(0.0, |f| f[0].abs().max(f[1].abs())) / 32768.0;
        let to = down(20.0 * peak.max(1e-6).log10());
        heard = if to < heard { to } else { heard + (to - heard) * ear };
        if heard < now {
            // To a quarter of a dB in the attack time.
            most = most.max(now - heard);
            now += (heard - now) * (1.0 - (0.25 / most).powf(1.0 / attack));
        } else {
            most = 0.5;
            let near = 3.0 * (1.0 - ((heard - now) / 12.0).min(1.0));
            let k = near as usize;
            let part = BACK[k] + (BACK[k + 1] - BACK[k]) * (near - k as f32);
            now = (now + BACK_DB / (p.release * rate * part)).min(heard);
        }
        let gain = times(now) * up;
        mix[i * 2] *= gain;
        mix[i * 2 + 1] *= gain;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRESS: Press = Press { threshold: -18.0, knee: 6.0, ratio: 3.0, attack: 0.005, release: 0.12, after: 0.72 };

    fn stretch(path: &str, from: f64, to: f64) -> Stretch {
        Stretch { path: path.into(), from, to }
    }

    fn plan(scenes: &[(&str, f64, f64, Into)], sounds: Vec<Heard>) -> Plan {
        Plan { scenes: scenes.iter().map(|s| Scene { of: stretch(s.0, s.1, s.2), into: s.3, stay: None }).collect(), sounds, press: PRESS, cover: None }
    }

    /// How loud a tone this loud comes out, in dB, once the compressor has settled.
    fn pressed(db: f32) -> f32 {
        let loud = 32768.0 * 10f32.powf(db / 20.0);
        let mut mix: Vec<f32> = (0..48_000).flat_map(|i| [(i as f32 * 1000.0 * std::f32::consts::TAU / 48_000.0).sin() * loud; 2]).collect();
        press(&mut mix, &PRESS);
        let top = mix[48_000..].iter().fold(0f32, |a, v| a.max(v.abs()));
        20.0 * (top / 32768.0).log10()
    }

    #[test]
    fn a_plan_from_the_page() {
        let p: Plan = serde_json::from_str(
            r#"{"scenes":[{"path":"a.mp4","from":60,"to":66.5,"into":"flash"},{"path":"b.mp4","from":158.2,"to":160.1,"into":"flash"},{"path":"c.mp4","from":300.0004,"to":309,"into":"doors"},{"path":"d.mp4","from":0,"to":1,"into":"cut"}],
                "sounds":[{"parts":[{"path":"a.game.m4a","from":60,"to":67.4}],"at":0,"gain":2.2,"curve":[[0,0],[0.15,1]]}],
                "press":{"threshold":-18,"knee":6,"ratio":3,"attack":0.005,"release":0.12,"after":0.72}}"#,
        )
        .unwrap();
        assert_eq!(p.parts().iter().map(|p| (p.from_ms, p.to_ms)).collect::<Vec<_>>(), [(60_000, 66_500), (158_200, 160_100), (300_000, 309_000), (0, 1_000)]);
        assert!(p.check(|_| true).is_ok());
    }

    #[test]
    fn only_the_games_own_sound_and_only_recorded_files() {
        let sound = |f: &str| Heard { parts: vec![stretch(f, 0.0, 2.0)], at: 0.0, gain: 1.0, curve: vec![(0.0, 1.0)] };
        let of = |f: &str| plan(&[("a.mp4", 0.0, 2.0, Into::Cut)], vec![sound("a.game.m4a"), sound(f)]);
        assert!(of("b.game.m4a").check(|_| true).is_ok());
        for voices in ["a.mp4", "a.other.m4a", "a.mic.m4a", "a.mix.m4a"] {
            assert!(of(voices).check(|_| true).is_err(), "{voices}");
        }
        assert!(of("b.game.m4a").check(|p| !p.starts_with("b.game.m4a")).is_err(), "not one of ours");
        for (from, to) in [(-1.0, 2.0), (3.0, 2.0), (f64::NAN, 2.0), (0.0, 1e9)] {
            assert!(plan(&[("a.mp4", from, to, Into::Cut)], vec![]).check(|_| true).is_err(), "{from} to {to}");
        }
        assert!(plan(&[], vec![]).check(|_| true).is_err());
    }

    #[test]
    fn a_passed_round_ends_on_a_picture_that_stays() {
        let mut p = plan(&[("a.mp4", 0.0, 2.0, Into::Flash), ("b.mp4", 60.0, 65.5, Into::Cut)], vec![]);
        let s = p.seams().unwrap();
        assert!(s.shut().is_none() && !s.stays(7_499.0));
        p.scenes[1] = serde_json::from_str(r#"{"path":"b.mp4","from":60,"to":65.5,"into":"cut","stay":64.75}"#).unwrap();
        let s = p.seams().unwrap();
        assert!(s.shut().is_none() && !s.stays(6_749.0) && s.stays(6_750.0), "no doors are drawn");
    }

    /// The video's own sound has the voices in it.
    #[test]
    fn the_scenes_themselves_are_silent() {
        let p = plan(&[("gone.mp4", 0.0, 0.5, Into::Cut)], vec![]);
        assert!(p.parts().iter().all(|p| crate::clip::sound(p).unwrap() == vec![0; frames(500) * 4]));
    }

    #[test]
    fn as_loud_as_the_page_says_at_every_moment() {
        let c = [(1.0, 0.0), (1.5, 1.0), (4.0, 1.0), (5.0, 0.35)];
        for (t, v) in [(0.0, 0.0), (1.25, 0.5), (2.0, 1.0), (4.5, 0.675), (9.0, 0.35)] {
            assert!((level(&c, t) - v).abs() < 1e-6, "{t}");
        }
    }

    /// The same tones, measured in the browser with these settings.
    #[test]
    fn the_mix_is_pressed_as_in_the_large_player() {
        for (db, there) in [(-40.0, -36.72), (-20.0, -16.72), (-15.0, -12.31), (-9.0, -9.80), (-3.0, -7.71), (0.0, -6.67)] {
            assert!((pressed(db) - there).abs() < 0.4, "{db}: {} is not {there}", pressed(db));
        }
    }
}
