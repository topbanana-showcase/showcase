//! The game's own show of your team around a clip, and how its scenes meet: the
//! intro cuts to the play in the logo's white flash, and the red doors close
//! over the play and open on the celebration, as in the game.
//!
//! Around the play only the game itself is heard, never a voice of your team, and
//! its sound doesn't cut where the picture does: the intro's runs on under the
//! play until the announcer is done, and the celebration's starts before its picture.

use anyhow::Result;
use windows::Win32::Media::MediaFoundation::*;
use windows::core::Interface;

use crate::clip::{Part, frames, sounds};
use crate::encoder::{AUDIO_BLOCK, AUDIO_RATE};
use crate::tracks::{Track, soft_limit};

/// The intro ends in the logo's white flash, and the play comes out of it.
const FLASH_MS: i64 = 520;
/// The intro starts out of black, its first pictures all black: the game's own is
/// cut a little into it, and the first picture is what a player shows of a clip.
const OPEN_MS: i64 = 260;
const SHUT_MS: i64 = 40;
/// The celebration ends in black, and its sound a little slower.
const BLACK_MS: i64 = 230;
const END_MS: i64 = 600;
/// How long the red takes over the picture, and what is measured of it, in
/// widths of the picture: how far its lower edge is ahead for each line of the
/// height, and how wide its blurred edge is. The same in every game.
const DOORS_MS: i64 = 240;
const DOORS_LEAN: f32 = 0.443;
const DOORS_SOFT: f32 = 0.026;
/// How long the intro is heard after its picture, and how fast it goes then. In
/// all 28 of them the announcer's last word ends within 0.7 s of the flash, and
/// 1.3 s after it somebody else speaks.
pub(crate) const TAIL_MS: i64 = 900;
const GO_MS: i64 = 200;
/// How long the celebration is heard before its picture. The game starts the
/// announcer's line at a fixed time, whatever he says: 2.7 to 2.8 s before the
/// doors are shut in all the endings seen. Before it he comes in out of nothing.
pub(crate) const LEAD_MS: i64 = 3_150;
/// How loud the play still is under him.
const UNDER: f32 = 0.35;
/// How fast he comes in, and how fast your team's voices go where the play runs on
/// into the celebration.
const COME_MS: i64 = 300;
const VOICE_MS: i64 = 120;
/// How fast the play comes up under the end of the intro.
const PLAY_MS: i64 = 300;

/// The above, for the page: the montage on it plays its ending by them
/// (`film` in ui/banner.js).
#[derive(serde::Serialize)]
pub struct Rules {
    doors_ms: i64,
    doors_lean: f32,
    doors_soft: f32,
    tail_ms: i64,
    lead_ms: i64,
    come_ms: i64,
    under: f32,
    black_ms: i64,
    end_ms: i64,
    /// A game looked at by an older version than this is looked at again soon.
    stage: u32,
}

pub const RULES: Rules = Rules { doors_ms: DOORS_MS, doors_lean: DOORS_LEAN, doors_soft: DOORS_SOFT, tail_ms: TAIL_MS, lead_ms: LEAD_MS, come_ms: COME_MS, under: UNDER, black_ms: BLACK_MS, end_ms: END_MS, stage: crate::stage::STAGE_VERSION };

/// A play, and what comes before and after it in a clip.
#[derive(Debug, Default)]
pub struct Show {
    pub(crate) before: Vec<Part>,
    pub(crate) play: Vec<Part>,
    pub(crate) after: Vec<Part>,
    /// The play goes on into the celebration by itself: nothing to join.
    runs_on: bool,
    /// The game's sound after the intro, and before the celebration.
    tail: Vec<Part>,
    lead: Vec<Part>,
    /// What Discord shows of it before it's played (`clip::Job`).
    pub(crate) cover: Option<Part>,
}

impl Show {
    /// The picture at the start of `part` is its cover. Without the intro it needs
    /// none: then the play itself is what it starts with.
    pub fn covered(self, part: Option<Part>) -> Self {
        Self { cover: part.filter(|_| !self.before.is_empty()).map(|p| Part { tracks: vec![], ..p }), ..self }
    }

    /// Nothing around it.
    pub fn only(play: &[Part]) -> Self {
        Self { play: play.to_vec(), ..Default::default() }
    }

    /// `of`: the footage between two moments of the game, with the sound wanted in
    /// the play. `after` starts where the doors are shut, or in the play: that
    /// goes on into it.
    pub fn new(of: impl Fn(i64, i64) -> Vec<Part>, before: Option<(i64, i64)>, play: (i64, i64), after: Option<(i64, i64)>) -> Self {
        let end = after.map_or(play.1, |a| play.1.min(a.0));
        let mut s = Self { play: of(play.0, end), runs_on: after.is_some_and(|a| a.0 <= play.1), ..Default::default() };
        let level = level(&s.play);
        let game = |from: i64, to: i64| of(from, to).into_iter().map(|p| only_game(p, level)).collect::<Vec<_>>();
        if let Some((from, to)) = before {
            s.before = game(from, to);
            // Nothing the play has itself: it would be heard twice.
            let until = to + TAIL_MS;
            let next = game(to, if play.0 >= to { until.min(play.0) } else { until });
            s.tail = next.into_iter().take(1).filter(|p| s.before.last().is_some_and(|l| p.path == l.path && p.from_ms == l.to_ms)).collect();
        }
        if let Some((from, to)) = after {
            s.after = game(from, to);
            // The last of a play that runs on has it too, without the voices in it.
            // Else it comes when the intro is over, and with nothing the play has.
            let room = length(&s.play) - length(&s.tail);
            let since = if s.runs_on { from - VOICE_MS } else { (from - LEAD_MS.min(room)).max(end) };
            // With no more of it missing than between two files.
            s.lead = Some(game(since, from)).filter(|l| length(l) >= from - since - 100).unwrap_or_default();
        }
        s
    }
}

fn length(p: &[Part]) -> i64 {
    p.iter().map(Part::len_ms).sum()
}

/// How loud the game is around a play: as in it, or as recorded where only your
/// team is heard in it. Of a play without sound: not at all.
fn level(play: &[Part]) -> f32 {
    let mut all = play.iter().flat_map(|p| &p.tracks).filter(|t| t.1 > 0.0).peekable();
    if all.peek().is_none() && play.iter().any(|p| !p.tracks.is_empty()) {
        return 0.0;
    }
    let game = crate::tracks::side_file("", Track::Game);
    all.find(|t| t.0.to_string_lossy().ends_with(&game)).map_or(1.0, |t| t.1)
}

/// A part with only the game's sound. Recorded as one with your team's voices,
/// it has none: what they say isn't to be heard there.
fn only_game(p: Part, level: f32) -> Part {
    let name = p.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let of = |t| p.path.with_file_name(crate::tracks::side_file(&name, t));
    let game = of(Track::Game);
    let level = if game.exists() { level } else { 0.0 };
    // The one that stays out says that the video's own sound can't stand in.
    Part { tracks: vec![(game, level), (of(Track::Other), 0.0)], ..p }
}

/// From 0 to 1 between two moments, gently at both ends.
fn rise(ms: f64, from: i64, to: i64) -> f32 {
    let x = ((ms - from as f64) / (to - from).max(1) as f64).clamp(0.0, 1.0) as f32;
    x * x * (3.0 - 2.0 * x)
}

/// Sound that lies over the clip's own from one of its frames on.
#[derive(Debug, PartialEq)]
struct Over {
    from: usize,
    mix: Vec<f32>,
}

/// How the scenes of a clip meet, on its own clock (ms).
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Seams {
    /// Where the play starts, the celebration starts and the clip ends. None:
    /// only the play, and nothing is touched.
    cuts: Option<(i64, i64, i64)>,
    intro: bool,
    ending: bool,
    runs_on: bool,
    /// How long the celebration is heard before its picture.
    lead: i64,
    over: Vec<Over>,
    /// From here on the last picture stays.
    stay: Option<i64>,
}

impl Seams {
    /// `before`, `play`, `after`: how long each is. `tail` and `lead`:
    /// the game's sound, as in `Show`.
    fn of((before, play, after): (i64, i64, i64), runs_on: bool, tail: &[u8], lead: &[u8]) -> Self {
        if before + after == 0 {
            return Self::default();
        }
        let (won, end) = (before + play, before + play + after);
        let mut s = Self { cuts: Some((before, won, end)), intro: before > 0, ending: after > 0, runs_on, ..Default::default() };
        let ms = |pcm: &[u8]| (pcm.len() / AUDIO_BLOCK as usize / frames(1)) as i64;
        let gone = before + ms(tail).min(play);
        s.lay(before, tail, |ms| 1.0 - rise(ms, gone - GO_MS, gone));
        // Where a game has no sound of its own, there is nothing to turn the play down for.
        if lead.iter().any(|b| *b != 0) {
            s.lead = ms(lead);
            let from = won - s.lead;
            // One that the play runs on into only changes over to the same.
            let come = if runs_on { VOICE_MS } else { COME_MS };
            s.lay(from, lead, |ms| rise(ms, from, from + come));
        }
        s
    }

    /// A film's (`film.rs`): its scenes are silent, and all of its sound lies over
    /// them. `flash`: the scene that comes out of the white one starts. `doors`:
    /// they are shut, and it ends in black. `stay`: its last picture stays from there
    /// on, up to black too.
    pub(crate) fn film(flash: Option<i64>, doors: Option<i64>, stay: Option<i64>, end: i64, sound: Vec<f32>) -> Self {
        let cuts = Some((flash.unwrap_or(0), doors.unwrap_or(end), end));
        Self { cuts, intro: flash.is_some(), ending: doors.or(stay).is_some(), runs_on: doors.is_none(), stay, over: vec![Over { from: 0, mix: sound }], ..Default::default() }
    }

    /// Reads what is heard across the cuts.
    pub(crate) fn read(show: &Show) -> Result<Self> {
        let s = Self::of((length(&show.before), length(&show.play), length(&show.after)), show.runs_on, &sounds(&show.tail)?, &sounds(&show.lead)?);
        if s.ending {
            log::info!("clip: the celebration is heard from {} ms before its picture{}", s.lead, if s.runs_on { ", which the play runs on into" } else { "" });
        }
        Ok(s)
    }

    /// Lays some of a sound that starts `at` over the clip, as loud as `gain` says.
    fn lay(&mut self, at: i64, pcm: &[u8], gain: impl Fn(f64) -> f32) {
        let skip = frames(-at);
        let all = pcm.chunks_exact(2).map(|v| i16::from_le_bytes([v[0], v[1]]) as f32).enumerate().skip(skip * 2);
        let mix: Vec<_> = all.map(|(i, v)| v * gain(at as f64 + (i / 2) as f64 * 1000.0 / AUDIO_RATE as f64)).collect();
        if mix.iter().any(|v| *v != 0.0) {
            self.over.push(Over { from: frames(at), mix });
        }
    }

    /// Only the play.
    pub(crate) fn plain(&self) -> bool {
        self.cuts.is_none()
    }

    /// When the doors are shut over the play, if they are: the first frame from
    /// there on has their red.
    pub(crate) fn shut(&self) -> Option<i64> {
        self.cuts.filter(|_| self.ending && !self.runs_on).map(|c| c.1)
    }

    /// Whether the picture before is still to be seen at `ms`.
    pub(crate) fn stays(&self, ms: f64) -> bool {
        self.stay.is_some_and(|t| ms >= t as f64)
    }

    /// How loud the scenes themselves are at a moment.
    fn gain(&self, ms: f64) -> f32 {
        let Some((cut, won, end)) = self.cuts else { return 1.0 };
        let mut g = 1.0;
        if self.intro {
            g *= rise(ms, 0, 8);
            if ms >= cut as f64 {
                g *= rise(ms, cut, cut + PLAY_MS);
            }
        }
        if self.ending {
            if ms < won as f64 {
                if self.lead > 0 && !self.runs_on {
                    g *= UNDER + (1.0 - UNDER) * (1.0 - rise(ms, won - self.lead, won - self.lead + 2 * COME_MS));
                }
                g *= 1.0 - rise(ms, won - if self.runs_on { VOICE_MS } else { DOORS_MS }, won);
            }
            g *= 1.0 - rise(ms, end - END_MS, end);
        }
        g
    }

    /// Sound (16-bit stereo) from `frame` of the clip on.
    pub(crate) fn sound(&self, pcm: &mut [u8], frame: usize) {
        if self.plain() {
            return;
        }
        for (i, f) in pcm.chunks_exact_mut(AUDIO_BLOCK as usize).enumerate() {
            let at = frame + i;
            let gain = self.gain(at as f64 * 1000.0 / AUDIO_RATE as f64);
            for (side, v) in f.chunks_exact_mut(2).enumerate() {
                let over: f32 = self.over.iter().filter_map(|o| o.mix.get(at.checked_sub(o.from)? * 2 + side)).sum();
                if gain < 1.0 || over != 0.0 {
                    let sum = i16::from_le_bytes([v[0], v[1]]) as f32 * gain + over;
                    v.copy_from_slice(&((soft_limit(sum / 32768.0) * 32768.0) as i16).to_le_bytes());
                }
            }
        }
    }

    /// How black it is at `ms`: before the intro, and at the end of an ending.
    fn black(&self, ms: f64, end: i64) -> f32 {
        let open = if self.intro { 1.0 - (ms - SHUT_MS as f64) as f32 / (OPEN_MS - SHUT_MS) as f32 } else { 0.0 };
        let shut = if self.ending { 1.0 - (end as f64 - ms) as f32 / BLACK_MS as f32 } else { 0.0 };
        open.max(shut).clamp(0.0, 1.0)
    }

    /// The picture at `ms` of the clip as it is to be: a copy where something
    /// lies over it, as the decoder may still need its own. `red`: the doors'.
    pub(crate) fn picture(&self, s: IMFSample, ms: f64, size: (u32, u32), red: Option<[u8; 3]>) -> Result<IMFSample> {
        let Some((cut, won, end)) = self.cuts else { return Ok(s) };
        // The flash is as good as white for a moment, then goes.
        let white = if self.intro && ms >= cut as f64 { ((1.0 - (ms - cut as f64) as f32 / FLASH_MS as f32) * 1.1).clamp(0.0, 0.95) } else { 0.0 };
        let black = self.black(ms, end);
        if white > 0.0 {
            return painted(&s, size, [235, 128, 128], |_, _| white);
        }
        if black > 0.0 {
            return painted(&s, size, [16, 128, 128], |_, _| black);
        }
        match red {
            Some(red) if self.shut().is_some() && ms >= (won - DOORS_MS) as f64 && ms < won as f64 => {
                let done = 1.0 - (won as f64 - ms) as f32 / DOORS_MS as f32;
                painted(&s, size, red, |x, y| doors_at(x, y, size.1 as f32 / size.0 as f32, done))
            }
            _ => Ok(s),
        }
    }
}

/// How much of the red is at a point (0 to 1 across, and down in the same
/// measure) of a picture `h` high when the doors are `done` (0 to 1) closing.
fn doors_at(x: f32, y: f32, h: f32, done: f32) -> f32 {
    let (lean, all) = (DOORS_LEAN * y, 1.0 + DOORS_LEAN * h + DOORS_SOFT);
    // Its edge at the top: from where nothing is to be seen yet, to all across.
    let edge = 1.0 - all * (1.0 - done) + lean;
    ((edge + DOORS_SOFT - x) / DOORS_SOFT).clamp(0.0, 1.0)
}

/// Reads a decoded frame (NV12) of `w` by `h`: its lines with how far they are
/// apart, and where the colours start.
fn nv12<T>(s: &IMFSample, (w, h): (usize, usize), f: impl FnOnce(&[u8], usize, usize) -> Result<T>) -> Result<T> {
    unsafe {
        let b = s.ConvertToContiguousBuffer()?;
        let plane: Option<IMF2DBuffer2> = b.cast().ok();
        let (mut row, mut start, mut pitch, mut n) = (std::ptr::null_mut(), std::ptr::null_mut(), w as i32, 0u32);
        match &plane {
            Some(b) => b.Lock2DSize(MF2DBuffer_LockFlags_Read, &mut row, &mut pitch, &mut start, &mut n)?,
            None => b.Lock(&mut row, None, Some(&mut n))?,
        }
        let res = (|| {
            let pitch = usize::try_from(pitch)?;
            // The colours follow the brightness, which may have more lines than
            // the picture (1088 for 1080).
            let lines = n as usize * 2 / 3 / pitch.max(1);
            anyhow::ensure!(pitch >= w && lines >= h, "a frame of {pitch} by {lines} for a picture of {w} by {h}");
            f(std::slice::from_raw_parts(row, n as usize), pitch, lines)
        })();
        match &plane {
            Some(b) => b.Unlock2D()?,
            None => b.Unlock()?,
        }
        res
    }
}

/// How far across a frame the doors' red is looked for: at the left of the 16:9 in
/// its middle. A wider screen may have black beside that.
fn red_at(w: usize, h: usize) -> usize {
    let mid = (h * 16 / 9).min(w);
    (w - mid) / 2 + mid / 40
}

/// The colour (Y, U, V) there, halfway down.
pub(crate) fn colour(s: &IMFSample, size: (u32, u32)) -> Result<[u8; 3]> {
    let (w, h) = (size.0 as usize, size.1 as usize);
    nv12(s, (w, h), |from, pitch, lines| {
        let (x, y) = (red_at(w, h), h / 4);
        let uv = (lines + y) * pitch + x / 2 * 2;
        Ok([from[y * 2 * pitch + x], from[uv], from[uv + 1]])
    })
}

/// Another one just like it, for a picture that is shown again.
pub(crate) fn again(s: &IMFSample, size: (u32, u32)) -> Result<IMFSample> {
    painted(s, size, [16, 128, 128], |_, _| 0.0)
}

/// A copy of a decoded frame with a colour (Y, U, V) over it: how much of it is
/// at a point, `much` says (across and down, both in widths of the picture).
fn painted(s: &IMFSample, (w, h): (u32, u32), colour: [u8; 3], much: impl Fn(f32, f32) -> f32) -> Result<IMFSample> {
    let (w, h) = (w as usize, h as usize);
    nv12(s, (w, h), |from, pitch, lines| unsafe {
        let to = MFCreateMemoryBuffer((w * h * 3 / 2) as u32)?;
        let mut p = std::ptr::null_mut();
        to.Lock(&mut p, None, None)?;
        for (i, line) in std::slice::from_raw_parts_mut(p, w * h * 3 / 2).chunks_exact_mut(w).enumerate() {
            // Under the brightness come the colours, a line for two of it.
            let (at, y) = if i < h { (i, i) } else { (lines + i - h, (i - h) * 2) };
            for (x, (o, v)) in line.iter_mut().zip(&from[at * pitch..][..w]).enumerate() {
                let c = if i < h { colour[0] } else { colour[1 + x % 2] };
                let much = much(x as f32 / w as f32, y as f32 / w as f32);
                *o = (*v as f32 + (c as f32 - *v as f32) * much).round() as u8;
            }
        }
        to.Unlock()?;
        to.SetCurrentLength((w * h * 3 / 2) as u32)?;
        let new = MFCreateSample()?;
        new.AddBuffer(&to)?;
        Ok(new)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `ms` of a tone this loud, 16-bit stereo.
    fn tone(ms: i64, loud: i16) -> Vec<u8> {
        (0..frames(ms)).flat_map(|i| (if i % 100 < 50 { loud } else { -loud }).to_le_bytes().repeat(2)).collect()
    }

    /// The loudest in each 10 ms.
    fn peaks(pcm: &[u8]) -> Vec<i32> {
        let v: Vec<_> = pcm.chunks_exact(2).map(|v| (i16::from_le_bytes([v[0], v[1]]) as i32).abs()).collect();
        v.chunks(frames(10) * 2).map(|c| *c.iter().max().unwrap()).collect()
    }

    fn heard(s: &Seams, scenes: &[u8]) -> Vec<i32> {
        let mut pcm = scenes.to_vec();
        s.sound(&mut pcm, 0);
        peaks(&pcm)
    }

    #[test]
    fn only_the_play_is_not_touched() {
        let s = Seams::of((0, 20_000, 0), false, &[], &[]);
        assert!(s.plain() && s == Seams::default());
        assert_eq!(heard(&s, &tone(100, 30_000)), [30_000; 10]);
    }

    #[test]
    fn the_intro_is_heard_until_the_announcer_is_done_and_the_play_under_it() {
        // His last word ends 700 ms after the cut.
        let s = Seams::of((6_000, 20_000, 0), false, &tone(TAIL_MS, 8_000), &[]);
        let h = heard(&s, &[tone(6_000, 8_000), vec![0; frames(20_000) * 4]].concat());
        assert!(h[1..670].iter().all(|v| *v == 8_000), "the picture's cut is no cut in it");
        assert!(h[670..691].windows(2).all(|w| w[1] <= w[0]) && h[690..].iter().all(|v| *v == 0));
        let play = |ms: i64| s.gain(ms as f64);
        assert_eq!((play(5_999), play(6_000), play(6_300), play(26_000)), (1.0, 0.0, 1.0, 1.0));
        assert!((6_000..7_000).all(|t| (0.0..0.02).contains(&(play(t + 1) - play(t)))), "it only comes, and gently");
    }

    #[test]
    fn the_celebration_is_heard_from_before_he_speaks_under_the_end_of_the_play() {
        // Quiet, and from 2.8 s before the doors are shut on he speaks.
        let lead = [tone(LEAD_MS - 2_800, 20), tone(2_800, 6_000)].concat();
        let s = Seams::of((0, 20_000, 9_000), false, &[], &lead);
        let h = heard(&s, &[vec![0; frames(20_000) * 4], tone(9_000, 6_000)].concat());
        assert!(h[1_720..2_840].iter().all(|v| (5_998..=6_000).contains(v)), "all of it, and the picture's cut is no cut in it");
        assert!(h[2_840..].windows(2).all(|w| w[1] <= w[0]) && h[2_899] < 100);
        // The play is lower under it, and gone with its picture.
        let g = |ms: i64| s.gain(ms as f64);
        assert_eq!((g(16_850), g(17_450), g(19_760), g(20_000)), (1.0, UNDER, UNDER, 1.0));
        assert!(g(19_999) < 0.01 && (16_000..19_999).all(|t| (0.0..0.02).contains(&(g(t) - g(t + 1)))), "it only goes, and gently");
    }

    #[test]
    fn a_voice_of_your_team_is_gone_when_the_celebration_starts() {
        for (runs_on, lead) in [(true, VOICE_MS), (false, LEAD_MS), (false, 0)] {
            let s = Seams::of((0, 20_000, 9_000), runs_on, &[], &tone(lead, 1_000));
            let h = heard(&s, &[tone(20_000, 9_000), tone(9_000, 1_000)].concat());
            assert!(h[1_970] > 3_000 && h[1_999] < 1_500 && h[2_000..].iter().all(|v| *v <= 1_000), "{runs_on} {lead}: {}", h[1_999]);
        }
    }

    #[test]
    fn a_play_that_runs_into_the_celebration_has_no_seam_there() {
        let s = Seams::of((0, 20_000, 8_000), true, &[], &tone(VOICE_MS, 5_000));
        assert_eq!(s.shut(), None);
        assert!(heard(&s, &tone(28_000, 5_000))[1..2_740].iter().all(|v| (4_998..=5_000).contains(v)));
    }

    #[test]
    fn without_a_sound_of_the_game_the_play_is_heard_as_it_is() {
        // Its own is only silence: nothing to turn the play down for.
        let s = Seams::of((6_000, 20_000, 9_000), false, &tone(1_000, 0), &tone(LEAD_MS, 0));
        assert!(s.over.is_empty() && s.gain(6_300.0) == 1.0 && s.gain(25_700.0) == 1.0 && s.gain(25_999.0) < 0.01);
    }

    #[test]
    fn two_loud_sounds_together_do_not_clip() {
        let s = Seams::of((6_000, 20_000, 0), false, &tone(1_000, 20_000), &[]);
        let h = heard(&s, &tone(8_000, 20_000));
        assert!(h.iter().all(|v| *v < 32_767) && h.iter().any(|v| *v > 26_300));
    }

    /// The owner, 2026-12-30: a clip shared with its intro started on a dark picture
    /// of the walk-out.
    #[test]
    fn a_clip_with_an_intro_starts_all_black() {
        let film = |flash, stay| Seams::film(flash, None, stay, 10_000, vec![]);
        let black = |s: &Seams, ms: f64| s.black(ms, 10_000);
        let s = film(Some(6_000), Some(8_000));
        assert_eq!([0.0, 16.7, 33.3].map(|t| black(&s, t)), [1.0; 3]);
        assert!((0.3..0.7).contains(&black(&s, 150.0)));
        assert_eq!([260.0, 5_000.0, 9_000.0].map(|t| black(&s, t)), [0.0; 3]);
        assert_eq!(black(&s, 10_000.0), 1.0);
        // Only the play: as it is.
        assert_eq!(black(&film(None, None), 0.0), 0.0);
    }

    #[test]
    fn the_doors_close_from_the_left_and_the_bottom_first() {
        let h = 9.0 / 16.0;
        let share = |done: f32| (0..160 * 90).map(|i| doors_at((i % 160) as f32 / 160.0, (i / 160) as f32 / 160.0, h, done)).sum::<f32>() / 14_400.0;
        assert!(share(0.0) < 0.001 && share(1.0) > 0.999, "{} {}", share(0.0), share(1.0));
        assert!((0..10).all(|i| share(i as f32 / 10.0) <= share((i + 1) as f32 / 10.0)));
        assert!(doors_at(0.4, h, h, 0.5) > doors_at(0.4, 0.0, h, 0.5) && doors_at(0.1, 0.1, h, 0.5) > doors_at(0.9, 0.1, h, 0.5));
    }

    #[test]
    fn the_red_of_the_doors_is_not_taken_from_black_beside_them() {
        assert_eq!((red_at(1920, 1080), red_at(1280, 720), red_at(1440, 1080)), (48, 32, 36));
        // 21:9 and 32:9, with 16:9 in the middle of it.
        assert_eq!((red_at(2560, 1080), red_at(3840, 1080)), (368, 1008));
    }

    #[test]
    fn a_picture_with_a_colour_over_it_is_a_copy_of_only_the_picture() {
        crate::health::mf_start().unwrap();
        // 4 by 2 of a frame that has 4 lines, the last two only filled up.
        let was = [[35u8; 8], [99; 8], [28; 8]].concat();
        let s = unsafe {
            let b = MFCreateMemoryBuffer(24).unwrap();
            let mut p = std::ptr::null_mut();
            b.Lock(&mut p, None, None).unwrap();
            std::slice::from_raw_parts_mut(p, 24).copy_from_slice(&was);
            b.Unlock().unwrap();
            b.SetCurrentLength(24).unwrap();
            let s = MFCreateSample().unwrap();
            s.AddBuffer(&b).unwrap();
            s
        };
        let of = |s: &IMFSample, size| nv12(s, size, |v, _, _| Ok(v.to_vec())).unwrap();
        let white = painted(&s, (4, 2), [235, 128, 128], |_, _| 0.5).unwrap();
        assert_eq!(of(&white, (4, 2)), [[135u8; 8].as_slice(), &[78; 4]].concat());
        // A colour over the left half.
        let red = painted(&s, (4, 2), [77, 123, 205], |x, _| if x < 0.5 { 1.0 } else { 0.0 }).unwrap();
        assert_eq!(of(&red, (4, 2)), [77, 77, 35, 35, 77, 77, 35, 35, 123, 205, 28, 28]);
        assert_eq!(colour(&red, (4, 2)).unwrap(), [77, 123, 205]);
        assert_eq!(of(&s, (4, 4)), was, "the decoder's own stays");
        assert!(painted(&s, (4, 6), [16, 128, 128], |_, _| 0.5).is_err());
    }

    #[test]
    fn what_is_heard_across_a_cut_is_not_in_the_play_too() {
        let file = |n: &str, from: i64, to: i64| (std::path::PathBuf::from(n), from, to);
        let chunks = [file("a", 0, 100_000), file("b", 100_034, 200_000)];
        let show = |before, play, after| Show::new(|a, b| crate::clip::parts(&chunks, a, b), before, play, after);
        let span = |p: &[Part]| p.iter().map(|p| (p.from_ms, p.to_ms)).collect::<Vec<_>>();
        let of = |s: &Show| [span(&s.play), span(&s.after), span(&s.tail), span(&s.lead)];
        let (intro, won) = (Some((10_000, 16_400)), Some((90_000, 99_000)));
        let is = |play, tail, lead| [vec![play], vec![(90_000, 99_000)], vec![tail], vec![lead]];
        assert_eq!(of(&show(intro, (50_000, 70_000), won)), is((50_000, 70_000), (16_400, 17_300), (86_850, 90_000)));
        // The play starts close to the intro, and ends close to the celebration.
        assert_eq!(of(&show(intro, (16_900, 88_000), won)), is((16_900, 88_000), (16_400, 16_900), (88_000, 90_000)));
        // It is so short that he would still be speaking in the intro.
        assert_eq!(of(&show(intro, (50_000, 53_000), won)), is((50_000, 53_000), (16_400, 17_300), (87_900, 90_000)));
        // It ends where that starts, or in it: it goes on, and no moment comes twice.
        for to in [90_000, 95_000, 99_000] {
            let s = show(intro, (50_000, to), won);
            assert!(s.runs_on);
            assert_eq!(of(&s), is((50_000, 90_000), (16_400, 17_300), (89_880, 90_000)));
        }
        // Over the border of two files; and some of it wasn't recorded.
        assert_eq!(span(&show(None, (50_000, 70_000), Some((101_000, 109_000))).lead), [(97_850, 100_000), (0, 966)]);
        assert!(show(None, (50_000, 70_000), Some((201_000, 209_000))).lead.is_empty());
    }

    #[test]
    fn around_the_play_only_the_game_is_heard_whatever_is_in_the_play() {
        let dir = std::env::temp_dir().join(format!("clipshow-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.game.m4a"), "").unwrap();
        let (a, b) = (dir.join("a.mp4"), dir.join("b.mp4"));
        let beside = |t| dir.join(crate::tracks::side_file("a.mp4", t));
        let (game, team, mic) = (beside(Track::Game), beside(Track::Other), beside(Track::Mic));
        let around = |file: &std::path::Path, tracks: Vec<(std::path::PathBuf, f32)>| {
            let of = |from, to| vec![Part { path: file.into(), from_ms: from, to_ms: to, tracks: tracks.clone(), joined: (false, false) }];
            let s = Show::new(of, Some((0, 6_000)), (20_000, 40_000), Some((60_000, 69_000)));
            assert_eq!(s.play[0].tracks, tracks, "the play stays as you picked it");
            let all: Vec<_> = [&s.before, &s.after, &s.tail, &s.lead].into_iter().flatten().map(|p| p.tracks.clone()).collect();
            assert!(all.len() == 4 && all.iter().all(|t| t == &all[0] && t[1].1 == 0.0), "{all:?}");
            all[0][0].clone()
        };
        // Everything as the video has it, everything as separate tracks, only the game, only your team, nothing.
        assert_eq!(around(&a, vec![]), (game.clone(), 1.0));
        assert_eq!(around(&a, vec![(game.clone(), 1.5), (team.clone(), 0.8)]), (game.clone(), 1.5));
        assert_eq!(around(&a, vec![(game.clone(), 1.0), (team.clone(), 0.0), (mic.clone(), 0.0)]), (game.clone(), 1.0));
        assert_eq!(around(&a, vec![(game.clone(), 0.0), (team.clone(), 1.0), (mic.clone(), 1.0)]), (game.clone(), 1.0));
        assert_eq!(around(&a, vec![(game.clone(), 0.0), (team.clone(), 0.0), (mic.clone(), 0.0)]), (game.clone(), 0.0));
        // Recorded as one sound with the voices in it: silence.
        assert_eq!(around(&b, vec![]).1, 0.0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
