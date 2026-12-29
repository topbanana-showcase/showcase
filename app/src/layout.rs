//! Screen layout: where THE FINALS draws its menus and HUD on a frame of any
//! size, aspect ratio and HUD scale.
//!
//! Everything the app reads is tuned on 16:9 frames at 1080p. The game lays
//! out two layers differently:
//!   * menus (scoreboard, results, death and end screens) sit in a centred
//!     box of the "UI aspect ratio" setting (16:9 by default), scaled to fit;
//!   * the HUD (killfeed, match clock, popups, chat) sits in a box of the
//!     "HUD aspect ratio" setting (Fill by default: the whole screen), each
//!     element pinned to its own corner or edge and sized by "HUD scale".
//! A rect in the 16:9 reference layout maps onto any frame through these
//! boxes, so frames are read as if they were the reference.
//!
//! With the game's Effects setting at Medium or more the HUD is slanted: what is
//! pinned to a corner is bent towards the middle of the screen's height (`drawn`).
//! Menus and what is pinned to the middle of an edge stay flat. The boxes above
//! are where things are on a flat HUD; a slanted corner is straightened first
//! (`straighten`), or read through `drawn_row`. Which of the two it is is told by
//! the health bar in the picture (`pixelcheck::find_bar`), not by the settings.
//!
//! The settings are read from the game's own save (`EmbarkOptionSaveGame.sav`).
//! A game rendered at another aspect than the frame (stretched 4:3) is read
//! from `GameUserSettings.ini`.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// The reference layout's aspect ratio.
pub const REF_ASPECT: f32 = 16.0 / 9.0;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HudLayout {
    /// Menu box aspect; None = the whole screen.
    #[serde(default = "ref_aspect")]
    pub ui_aspect: Option<f32>,
    /// HUD box aspect; None = the whole screen.
    #[serde(default)]
    pub hud_aspect: Option<f32>,
    /// HUD element size (1.0 = the game's default).
    #[serde(default = "one")]
    pub hud_scale: f32,
    /// The aspect the game renders at, when the frame is stretched from it.
    #[serde(default)]
    pub render_aspect: Option<f32>,
    /// The HUD's corners are slanted; None: not looked at yet (read as flat).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slant: Option<bool>,
}

/// How the HUD was drawn from a moment on, told by the health bar while playing.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Drawn {
    pub slant: bool,
    pub from_ms: i64,
    /// When that was sure: the sharp pictures before it are cut the old way.
    pub sure_ms: i64,
}

fn ref_aspect() -> Option<f32> {
    Some(REF_ASPECT)
}
fn one() -> f32 {
    1.0
}

impl Default for HudLayout {
    fn default() -> Self {
        Self { ui_aspect: Some(REF_ASPECT), hud_aspect: None, hud_scale: 1.0, render_aspect: None, slant: None }
    }
}

/// How far a slanted HUD is bent. Measured on 8 pictures (2026-12-27: 1080p and
/// 1440p, 16:9 and 21:9, with and without glow and lens distortion): the health
/// bar is straight to a quarter of a pixel, of 1080 lines.
const SLANT: f32 = 0.6;

/// A corner's height above or below the middle, slanted, for each of it flat.
fn bend(x: f32) -> f32 {
    1.0 / (1.0 + SLANT * x * (1.0 - x))
}

impl HudLayout {
    pub fn slanted(&self) -> bool {
        self.slant == Some(true)
    }

    /// The same, but for a frame whose corners are straight already.
    pub fn flat(&self) -> Self {
        Self { slant: None, ..*self }
    }

    /// Where the game draws what is at (x, y) in a corner of a flat HUD, in
    /// fractions of the frame: only the height changes.
    pub fn drawn(&self, x: f32, y: f32) -> f32 {
        if self.slanted() { 0.5 + (y - 0.5) * bend(x) } else { y }
    }

    /// The row of a `w` x `h` frame in which pixel (x, y) of a flat HUD's corner is.
    #[inline]
    pub fn drawn_row(&self, x: usize, y: usize, w: usize, h: usize) -> usize {
        if !self.slanted() {
            return y;
        }
        (self.drawn((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32) * h as f32) as usize
    }

    /// The part of the frame that a box in a corner (x0, y0, x1, y1) is drawn in.
    pub fn drawn_box(&self, [x0, y0, x1, y1]: [f32; 4]) -> [f32; 4] {
        [x0, self.drawn(x0, y0).min(self.drawn(x1, y0)), x1, self.drawn(x0, y1).max(self.drawn(x1, y1))]
    }
}

/// A box in pixels: x0, y0, x1, y1 (end exclusive).
type Px = (u32, u32, u32, u32);

/// Box `to` of a flat HUD's corner on a `w` x `h` frame, made of `src`: box
/// `from` of that frame with the HUD slanted (BGRA, at least `drawn_box`).
pub fn straight(src: &[u8], from: Px, to: Px, (w, h): (u32, u32)) -> Vec<u8> {
    use crate::four;
    let (wide, last) = ((from.2 - from.0) as usize, (from.3 - from.1) as usize - 1);
    let (px, _) = src.as_chunks::<4>();
    let mid = h as f32 / 2.0;
    let bends: Vec<f32> = (to.0..to.2).map(|x| bend((x as f32 + 0.5) / w as f32)).collect();
    let left = (to.0 - from.0) as usize;
    let mut out = Vec::with_capacity(bends.len() * (to.3 - to.1) as usize * 4);
    for y in to.1..to.3 {
        let off = y as f32 + 0.5 - mid;
        // Between the two pixels above each other it lies between.
        let at = |i: usize| {
            let p = (mid + off * bends[i] - 0.5 - from.1 as f32).clamp(0.0, last as f32);
            let a = p as usize;
            four::between(four::pixel(px[a * wide + left + i]), four::pixel(px[(a + 1).min(last) * wide + left + i]), p - a as f32)
        };
        for i in (0..bends.len()).step_by(4) {
            let v = std::array::from_fn(|k| at((i + k).min(bends.len() - 1)));
            out.extend_from_slice(&four::bytes(v)[..(bends.len() - i).min(4) * 4]);
        }
    }
    out
}

/// What is slanted, on the reference, and its corner: the money list, the kill
/// feed (with what is under it), the team's plates, the chat and the loadout.
const SLANTED: [([f32; 4], [f32; 2]); 5] = [
    ([0.0, 0.0, 0.2, 0.3], [0.0, 0.0]),
    ([0.62, 0.0, 1.0, 0.25], [1.0, 0.0]),
    ([0.0, 0.55, 0.2, 1.0], [0.0, 1.0]),
    ([0.0, 0.55, 0.3, 0.88], [0.0, 1.0]),
    ([0.76, 0.75, 1.0, 1.0], [1.0, 1.0]),
];

/// Top of the red bar along the bottom while you are dead: flat, over all of them.
const DEAD_BAR_TOP: f32 = 0.925;

/// Makes the corners of a slanted HUD flat, on a whole frame (BGRA) of a round.
pub fn straighten(l: &HudLayout, bgra: &mut [u8], w: u32, h: u32) {
    let g = on_frame(l, w, h);
    let rgb = |x: usize, y: usize| bgra[(y * w as usize + x) * 4..].first_chunk().map(|[b, g, r]| (*r as f32, *g as f32, *b as f32));
    let end = if crate::align::banner_fraction_in(l, w as usize, h as usize, rgb) >= 0.85 { DEAD_BAR_TOP } else { 1.0 };
    let parts = SLANTED.map(|([x0, y0, x1, y1], corner)| {
        let b = [x0, y0, x1, y1.min(end)];
        let to = crate::feedpics::pixels(g.edges(b, Some(corner)), w, h);
        (to, straight(bgra, (0, 0, w, h), to, (w, h)))
    });
    for ((x0, y0, x1, _), part) in parts {
        for (y, row) in part.chunks_exact((x1 - x0) as usize * 4).enumerate() {
            let o = ((y0 as usize + y) * w as usize + x0 as usize) * 4;
            bgra[o..o + row.len()].copy_from_slice(row);
        }
    }
}

/// A box in screen units (screen height = 1, width = aspect).
#[derive(Debug, Clone, Copy)]
struct Bx {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

/// The layout worked out for one frame shape.
#[derive(Debug, Clone, Copy)]
pub struct Geometry {
    /// Screen aspect the game lays out for.
    aspect: f32,
    ui: Bx,
    hud: Bx,
    hud_scale: f32,
}

fn fit(aspect: f32, want: Option<f32>) -> Bx {
    let a = want.filter(|a| *a > 0.1).unwrap_or(aspect);
    let (w, h) = if a >= aspect { (aspect, aspect / a) } else { (a, 1.0) };
    Bx { x: (aspect - w) / 2.0, y: (1.0 - h) / 2.0, w, h }
}

impl Geometry {
    pub fn new(layout: &HudLayout, width: u32, height: u32) -> Self {
        let frame = width.max(1) as f32 / height.max(1) as f32;
        let aspect = layout.render_aspect.filter(|a| *a > 0.1).unwrap_or(frame);
        Self { aspect, ui: fit(aspect, layout.ui_aspect), hud: fit(aspect, layout.hud_aspect), hud_scale: layout.hud_scale.clamp(0.3, 3.0) }
    }

    /// Height of the reference layout (1.0) inside a box, in screen units:
    /// the 16:9 reference fitted into it.
    fn unit(b: &Bx) -> f32 {
        b.h.min(b.w / REF_ASPECT)
    }

    /// Map a reference point (fractions of the 16:9 layout) to frame
    /// fractions. `anchor` = None: a menu, centred in the menu box. Some:
    /// a HUD element pinned at that point of the HUD box (0..1 each way).
    pub fn point(&self, p: [f32; 2], anchor: Option<[f32; 2]>) -> [f32; 2] {
        let (b, a, s) = match anchor {
            None => (&self.ui, [0.5, 0.5], 1.0),
            Some(a) => (&self.hud, a, self.hud_scale),
        };
        let u = Self::unit(b) * s;
        let x = b.x + a[0] * b.w + (p[0] - a[0]) * REF_ASPECT * u;
        let y = b.y + a[1] * b.h + (p[1] - a[1]) * u;
        [x / self.aspect, y]
    }

    /// The reference point a frame point shows (inverse of `point`).
    pub fn unpoint(&self, f: [f32; 2], anchor: Option<[f32; 2]>) -> [f32; 2] {
        let (b, a, s) = match anchor {
            None => (&self.ui, [0.5, 0.5], 1.0),
            Some(a) => (&self.hud, a, self.hud_scale),
        };
        let u = Self::unit(b) * s;
        [a[0] + (f[0] * self.aspect - b.x - a[0] * b.w) / (REF_ASPECT * u), a[1] + (f[1] - b.y - a[1] * b.h) / u]
    }

    /// Map a reference rect [x, y, w, h] to frame fractions.
    pub fn rect(&self, r: [f32; 4], anchor: Option<[f32; 2]>) -> [f32; 4] {
        let a = self.point([r[0], r[1]], anchor);
        let b = self.point([r[0] + r[2], r[1] + r[3]], anchor);
        [a[0], a[1], b[0] - a[0], b[1] - a[1]]
    }

    /// A reference box [x0, y0, x1, y1] on the frame, in fractions; on a
    /// frame that is the reference the very same numbers.
    pub fn edges(&self, b: [f32; 4], anchor: Option<[f32; 2]>) -> [f32; 4] {
        if self.is_reference() {
            return b;
        }
        let (a, z) = (self.point([b[0], b[1]], anchor), self.point([b[2], b[3]], anchor));
        [a[0], a[1], z[0], z[1]].map(|v| v.clamp(0.0, 1.0))
    }

    /// Whether this frame is the reference layout already (any 16:9 frame at
    /// the default HUD scale): menus and the HUD both map 1:1.
    pub fn is_reference(&self) -> bool {
        self.hud_matches_ui() && (self.ui.w - self.aspect).abs() < 1e-3 && (self.ui.h - 1.0).abs() < 1e-3
    }

    /// Whether HUD elements land where the menu mapping puts them.
    pub fn hud_matches_ui(&self) -> bool {
        (self.hud_scale - 1.0).abs() < 1e-3 && (self.hud.w - self.ui.w).abs() < 1e-3 && (self.hud.h - self.ui.h).abs() < 1e-3 && (Self::unit(&self.ui) - Self::unit(&self.hud)).abs() < 1e-4
    }
}

// ---- the game's settings ----

fn discovery_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Discovery").join("Saved"))
}

/// Option values from the game's save: `<key>\0` then `<value>\0`, each as a
/// length-prefixed string.
fn save_value<'a>(data: &'a [u8], key: &str) -> Option<&'a str> {
    let needle = format!("{key}\0");
    let at = data.windows(needle.len()).position(|w| w == needle.as_bytes())? + needle.len();
    let len = u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?) as usize;
    if len == 0 {
        return Some("");
    }
    let s = data.get(at + 4..at + 4 + len)?;
    std::str::from_utf8(s.strip_suffix(&[0]).unwrap_or(s)).ok()
}

/// "EHudAspectRatio::AR_21_9" -> Some(Some(21/9)); "...::Fill" -> Some(None).
fn aspect_value(v: &str) -> Option<Option<f32>> {
    let tail = v.rsplit("::").next()?;
    if tail.eq_ignore_ascii_case("fill") || tail.eq_ignore_ascii_case("native") {
        return Some(None);
    }
    let mut n = tail.trim_start_matches(|c: char| !c.is_ascii_digit()).split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty());
    let (a, b): (f32, f32) = (n.next()?.parse().ok()?, n.next()?.parse().ok()?);
    (a > 0.0 && b > 0.0).then_some(Some(a / b))
}

/// HUD scale as saved: a factor ("0.9") or a percentage ("90.0"); empty is
/// the default.
fn scale_value(v: &str) -> Option<f32> {
    let x: f32 = v.trim().parse().ok()?;
    let x = if x > 3.0 { x / 100.0 } else { x };
    (0.3..=3.0).contains(&x).then_some(x)
}

/// The layout from the game's saved options (missing ones keep defaults).
pub fn parse_save(data: &[u8]) -> HudLayout {
    let mut l = HudLayout::default();
    if let Some(a) = save_value(data, "GameplayOption.Display.UIAspectRatio").and_then(aspect_value) {
        l.ui_aspect = a;
    }
    if let Some(a) = save_value(data, "GameplayOption.Display.HudAspectRatio").and_then(aspect_value) {
        l.hud_aspect = a;
    }
    if let Some(s) = save_value(data, "GameplayOption.Display.HudScale").and_then(scale_value) {
        l.hud_scale = s;
    }
    l
}

/// The render aspect from GameUserSettings.ini, in exclusive fullscreen only
/// (the one mode where the game's resolution can be stretched to the screen).
pub fn parse_ini_render_aspect(ini: &str) -> Option<f32> {
    let get = |k: &str| ini.lines().find_map(|l| l.trim().strip_prefix(k)?.strip_prefix('=')?.trim().parse::<f32>().ok());
    if get("FullscreenMode")? != 0.0 {
        return None;
    }
    let (w, h) = (get("ResolutionSizeX")?, get("ResolutionSizeY")?);
    (w > 0.0 && h > 0.0).then_some(w / h)
}

/// Settings of the game the app isn't made for, as its own file has them. A
/// setting the file doesn't have isn't known, and nothing is said of it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Unusual {
    pub hdr: bool,
    /// The game's language ("de", "pt-BR"), if it isn't English.
    pub language: Option<String>,
}

pub fn parse_ini_unusual(ini: &str) -> Unusual {
    let get = |k: &str| ini.lines().find_map(|l| Some(l.trim().strip_prefix(k)?.strip_prefix('=')?.trim()));
    let english = |c: &str| c.split(['-', '_']).next().is_some_and(|l| l.eq_ignore_ascii_case("en"));
    Unusual {
        hdr: get("bUseHDRDisplayOutput").is_some_and(|v| v.eq_ignore_ascii_case("true")),
        language: get("Culture").filter(|c| !c.is_empty() && !english(c)).map(str::to_string),
    }
}

fn read_settings() -> (HudLayout, Unusual) {
    let Some(dir) = discovery_dir() else { return Default::default() };
    let mut l = std::fs::read(dir.join("SaveGames").join("EmbarkOptionSaveGame.sav")).map(|d| parse_save(&d)).unwrap_or_default();
    let ini = std::fs::read_to_string(dir.join("Config").join("WindowsClient").join("GameUserSettings.ini")).unwrap_or_default();
    l.render_aspect = parse_ini_render_aspect(&ini);
    (l, parse_ini_unusual(&ini))
}

static CURRENT: Mutex<Option<(Instant, HudLayout, Unusual)>> = Mutex::new(None);

/// What `of` takes from the game's settings (re-read at most every 20 s).
fn settings<R>(of: impl Fn(&HudLayout, &Unusual) -> R) -> R {
    let mut g = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
    if g.as_ref().is_none_or(|s| s.0.elapsed() >= Duration::from_secs(20)) {
        let (l, u) = read_settings();
        *g = Some((Instant::now(), l, u));
    }
    g.as_ref().map(|s| of(&s.1, &s.2)).unwrap_or_else(|| of(&HudLayout::default(), &Unusual::default()))
}

/// The game's current layout.
pub fn current() -> HudLayout {
    settings(|l, _| *l)
}

/// The game's current settings the app isn't made for.
pub fn unusual() -> Unusual {
    settings(|_, u| u.clone())
}

/// The layout worked out for a captured or recorded frame of this size.
pub fn on_frame(l: &HudLayout, width: u32, height: u32) -> Geometry {
    Geometry::new(&for_frame(*l, width, height), width, height)
}

/// A stretched render only shows as such when the frame's aspect differs.
pub fn for_frame(mut l: HudLayout, width: u32, height: u32) -> HudLayout {
    let frame = width.max(1) as f32 / height.max(1) as f32;
    if l.render_aspect.is_some_and(|a| (a - frame).abs() / frame < 0.02) {
        l.render_aspect = None;
    }
    l
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 4], b: [f32; 4]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3)
    }

    /// A slanted corner made straight is the flat one; from a cut-out as from the
    /// whole frame, on any screen.
    #[test]
    fn a_slanted_corner_is_made_straight() {
        let l = HudLayout { slant: Some(true), ..Default::default() };
        for (w, h) in [(1920u32, 1080u32), (2560, 1440), (3440, 1440)] {
            // Stripes of a line of the feed's height, as the game draws them slanted.
            let of = |y: f32| ((y * 25.0) as u32 % 2 * 200) as u8;
            let flat = |x: u32, y: u32| {
                let (x, y) = ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
                0.5 + (y - 0.5) * (1.0 + SLANT * x * (1.0 - x))
            };
            let mut px: Vec<u8> = (0..w * h).flat_map(|i| [of(flat(i % w, i / w).max(0.0)); 4]).collect();
            let [cut, to] = crate::feedpics::cut('k', &l, w, h);
            assert!(cut.0 == to.0 && cut.1 <= to.1 && cut.2 == to.2 && cut.3 > to.3);
            let whole = straight(&px, (0, 0, w, h), to, (w, h));
            assert_eq!(whole.len() as u32, (to.2 - to.0) * (to.3 - to.1) * 4);
            // Each stripe level right across; beside its edges it is between the two.
            for (n, row) in whole.chunks_exact((to.2 - to.0) as usize * 4).enumerate() {
                let is = |y: u32| of((y as f32 + 0.5) / h as f32);
                let y = to.1 + n as u32;
                if is(y - 2) == is(y + 2) {
                    assert!(row.iter().step_by(4).all(|v| v.abs_diff(is(y)) <= 2), "{w}x{h} {y}");
                }
            }
            let part: Vec<u8> = (cut.1..cut.3).flat_map(|y| px[((y * w + cut.0) * 4) as usize..((y * w + cut.2) * 4) as usize].to_vec()).collect();
            assert!(straight(&part, cut, to, (w, h)) == whole, "{w}x{h}");
            straighten(&l, &mut px, w, h);
            let feed: Vec<u8> = (to.1..to.3).flat_map(|y| px[((y * w + to.0) * 4) as usize..((y * w + to.2) * 4) as usize].to_vec()).collect();
            assert!(feed == whole, "{w}x{h}");
        }
    }

    /// Dead, the red bar with whom you watch at its right ("PREV / NEXT") stays as it is
    /// (Monaco 2026-12-27 20:06, R1 3:28: not read, his elim counted as yours).
    #[test]
    fn the_bar_while_dead_is_not_slanted() {
        let l = HudLayout { slant: Some(true), ..Default::default() };
        let (w, h) = (1920u32, 1080u32);
        // Stripes over all of it, faint ones on the bar.
        let px: Vec<u8> = (0..w * h).flat_map(|i| if i / w >= 1000 { [60, 20 + (i / w % 4) as u8, 200, 0] } else { [(i / w % 40) as u8 * 5; 4] }).collect();
        let mut now = px.clone();
        straighten(&l, &mut now, w, h);
        let bar = (1000 * w * 4) as usize;
        assert!(now[bar..] == px[bar..] && now[..bar] != px[..bar]);
        let at = ((900 * w + 1600) * 4) as usize;
        assert_ne!(now[at..at + 400], px[at..at + 400]);
    }

    /// Nothing moves on a flat HUD, nor in one not looked at yet.
    #[test]
    fn a_flat_hud_is_where_it_was() {
        for slant in [None, Some(false)] {
            let l = HudLayout { slant, ..Default::default() };
            let b = [0.62, 0.014, 1.0, 0.17];
            assert_eq!((l.drawn_row(700, 41, 1920, 1080), l.drawn_box(b)), (41, b));
            let [cut, of] = crate::feedpics::cut('k', &l, 2560, 1440);
            assert_eq!((cut, of), ((1587, 20, 2560, 245), (1587, 20, 2560, 245)));
        }
        // An older report, and one of a game not looked at.
        let l: HudLayout = serde_json::from_str("{}").unwrap();
        assert!(l.slant.is_none() && !serde_json::to_string(&l).unwrap().contains("slant"));
    }

    #[test]
    fn any_16_9_frame_is_the_reference() {
        for (w, h) in [(1920, 1080), (2560, 1440), (3840, 2160), (1280, 720)] {
            let g = Geometry::new(&HudLayout::default(), w, h);
            assert!(g.is_reference());
            assert!(close(g.rect([0.62, 0.014, 0.38, 0.156], Some([1.0, 0.0])), [0.62, 0.014, 0.38, 0.156]));
        }
    }

    #[test]
    fn ultrawide_menus_centre_and_the_hud_fills() {
        // 21:9 (3440x1440): menus in a centred 16:9 box, the killfeed at the
        // right edge, the clock centred at the top, chat at the left.
        let g = Geometry::new(&HudLayout::default(), 3440, 1440);
        let a = 3440.0 / 1440.0;
        let side = (a - REF_ASPECT) / 2.0 / a;
        assert!(close(g.rect([0.0, 0.0, 1.0, 1.0], None), [side, 0.0, REF_ASPECT / a, 1.0]));
        let kf = g.rect([0.62, 0.014, 0.38, 0.156], Some([1.0, 0.0]));
        assert!((kf[0] + kf[2] - 1.0).abs() < 1e-3 && (kf[2] - 0.38 * REF_ASPECT / a).abs() < 1e-3);
        let top = g.rect([0.3, 0.0, 0.4, 0.11], Some([0.5, 0.0]));
        assert!((top[0] + top[2] / 2.0 - 0.5).abs() < 1e-3);
        let chat = g.rect([0.0, 0.55, 0.36, 0.33], Some([0.0, 1.0]));
        assert!(chat[0].abs() < 1e-3 && (chat[1] - 0.55).abs() < 1e-3);
        assert!(!g.hud_matches_ui());
        // The HUD boxed to 16:9 too: one mapping for both.
        let boxed = Geometry::new(&HudLayout { hud_aspect: Some(REF_ASPECT), ..Default::default() }, 3440, 1440);
        assert!(boxed.hud_matches_ui() && !boxed.is_reference());
    }

    #[test]
    fn sixteen_ten_letterboxes_menus_and_spreads_the_hud() {
        let g = Geometry::new(&HudLayout::default(), 1920, 1200);
        // Menu: full width, 1080/1200 tall, centred.
        assert!(close(g.rect([0.0, 0.0, 1.0, 1.0], None), [0.0, 0.05, 1.0, 0.9]));
        // Killfeed pinned top-right at width scale.
        assert!(close(g.rect([0.62, 0.0, 0.38, 0.1], Some([1.0, 0.0])), [0.62, 0.0, 0.38, 0.09]));
        // Chat pinned bottom-left.
        let c = g.rect([0.0, 0.9, 0.2, 0.1], Some([0.0, 1.0]));
        assert!(close(c, [0.0, 0.91, 0.2, 0.09]));
    }

    #[test]
    fn hud_scale_shrinks_elements_towards_their_corner() {
        let g = Geometry::new(&HudLayout { hud_scale: 0.8, ..Default::default() }, 1920, 1080);
        assert!(close(g.rect([0.62, 0.0, 0.38, 0.2], Some([1.0, 0.0])), [1.0 - 0.38 * 0.8, 0.0, 0.38 * 0.8, 0.16]));
        let c = g.rect([0.4, 0.4, 0.2, 0.2], Some([0.5, 0.5]));
        assert!(close(c, [0.42, 0.42, 0.16, 0.16]));
        // Menus don't scale with the HUD.
        assert!(close(g.rect([0.1, 0.1, 0.5, 0.5], None), [0.1, 0.1, 0.5, 0.5]));
    }

    #[test]
    fn stretched_four_three_is_read_in_its_own_layout() {
        let l = for_frame(HudLayout { render_aspect: Some(4.0 / 3.0), ..Default::default() }, 1920, 1080);
        let g = Geometry::new(&l, 1920, 1080);
        // 4:3 render: the 16:9 menu box is letterboxed in it, then stretched.
        let m = g.rect([0.0, 0.0, 1.0, 1.0], None);
        assert!(close(m, [0.0, 0.125, 1.0, 0.75]));
        // A real 4:3 frame is not stretched.
        assert_eq!(for_frame(l, 1440, 1080).render_aspect, None);
        assert_eq!(for_frame(HudLayout { render_aspect: Some(16.0 / 9.0), ..Default::default() }, 2560, 1440).render_aspect, None);
    }

    #[test]
    fn the_games_saved_options_are_read() {
        let mut d = Vec::new();
        let mut put = |s: &str| {
            let b = format!("{s}\0");
            d.extend((b.len() as u32).to_le_bytes());
            d.extend(b.as_bytes());
        };
        put("GameplayOption.Display.UIAspectRatio");
        put("EUIAspectRatio::AR_16_9");
        put("GameplayOption.Display.HudAspectRatio");
        put("EHudAspectRatio::AR_21_9");
        put("GameplayOption.Display.HudScale");
        put("85.0");
        let l = parse_save(&d);
        assert_eq!(l.ui_aspect, Some(16.0 / 9.0));
        assert_eq!(l.hud_aspect, Some(21.0 / 9.0));
        assert!((l.hud_scale - 0.85).abs() < 1e-6);
        // Defaults: Fill and an empty scale.
        let mut d = Vec::new();
        for s in ["GameplayOption.Display.HudAspectRatio", "EHudAspectRatio::Fill"] {
            let b = format!("{s}\0");
            d.extend((b.len() as u32).to_le_bytes());
            d.extend(b.as_bytes());
        }
        d.extend(b"\x20\0\0\0GameplayOption.Display.HudScale\0\0\0\0\0");
        let l = parse_save(&d);
        assert_eq!((l.hud_aspect, l.hud_scale), (None, 1.0));
        assert_eq!(scale_value("1.1"), Some(1.1));
        assert_eq!(aspect_value("EUIAspectRatio::AR_32_9"), Some(Some(32.0 / 9.0)));
    }

    #[test]
    fn hdr_and_another_language_are_known_only_from_the_file() {
        let ini = "[Internationalization]\nCulture=en\n[x]\nbUseHDRDisplayOutput=False\nHDRDisplayOutputNits=1000\n";
        assert_eq!(parse_ini_unusual(ini), Unusual::default());
        assert_eq!(parse_ini_unusual(&ini.replace("=en", "=en-GB")), Unusual::default());
        let other = parse_ini_unusual(&ini.replace("=en", "=pt-BR").replace("False", "True"));
        assert_eq!(other, Unusual { hdr: true, language: Some("pt-BR".into()) });
        // Not said: not known.
        for unknown in ["", "Culture=\n", "HDRDisplayOutputNits=1000\n"] {
            assert_eq!(parse_ini_unusual(unknown), Unusual::default());
        }
    }

    #[test]
    fn exclusive_fullscreen_resolution_gives_the_render_aspect() {
        let ini = "[x]\nFullscreenMode=0\nResolutionSizeX=1440\nResolutionSizeY=1080\n";
        assert_eq!(parse_ini_render_aspect(ini), Some(4.0 / 3.0));
        assert_eq!(parse_ini_render_aspect(&ini.replace("FullscreenMode=0", "FullscreenMode=1")), None);
    }
}
