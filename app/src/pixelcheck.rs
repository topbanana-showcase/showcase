//! Pixel check: is a round on screen, from colours alone (no text reading).
//!
//! The clue that decides is `hud`: your health bar, bottom left, a row of
//! white blocks. It's in the same place in every mode (and the practice
//! range) and for every class (only its length changes), and gone on menus,
//! loading, character select, results and death screens. Only the first
//! blocks are looked at, so class health and balance patches don't matter.
//!
//! `summary`: the summary bar, a flat dark strip across the top over the red
//! summary screen, shown between rounds and at the end of the game. It ends
//! a round. Checked on every recording (2026-12-04): at all 15 round ends,
//! 0-5 s after them, and never mid-round.
//!
//! `cash_panel` (top-left team cash) and `clock_plate` (top-centre clock) are
//! the Stage 2 clues, Cashout only; kept for comparing, they decide nothing.
//!
//! `MatchWatch` turns about one clue reading per second into round start and
//! end. Missing frames (game minimised, capture paused) are "unknown", never
//! "no clues": they freeze the timers.

use crate::layout::{Drawn, HudLayout, on_frame};

/// What one frame shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Clues {
    /// The health bar: a round (or the range) is on screen.
    pub hud: bool,
    pub cash_panel: bool,
    pub clock_plate: bool,
    /// The summary bar: a round has just ended.
    pub summary: bool,
    /// On a summary screen: the Standout Contestants tab (the three best
    /// players) is the one showing.
    pub standout: bool,
    /// On a summary screen: it has a third tab (Team Performance), so it's
    /// the last summary of the game, not one between rounds.
    pub final_tabs: bool,
}

/// A box as fractions of the frame: x0, y0, x1, y1.
type Box4 = [f32; 4];

/// Pixel counts in one box, as fractions of the pixels looked at.
#[derive(Debug, Clone, Copy, Default)]
pub struct Counts {
    /// Vivid colour (team marks): strongly saturated and not dark.
    pub vivid: f32,
    /// Near-white (digits, numbers).
    pub white: f32,
    /// Dark (the plates and panels behind the text).
    pub dark: f32,
}

/// Looks at every `step`-th pixel in both directions (a grid, cheap on a 4K frame).
pub fn counts(bgra: &[u8], w: u32, h: u32, b: Box4) -> Counts {
    counts_by(bgra, w, h, b, |_, y| y)
}

/// `counts`, each pixel from the row that `row` says.
fn counts_by(bgra: &[u8], w: u32, h: u32, b: Box4, row: impl Fn(usize, usize) -> usize) -> Counts {
    let (w, h) = (w as usize, h as usize);
    if w == 0 || h == 0 || bgra.len() < w * h * 4 {
        return Counts::default();
    }
    let (x0, x1) = ((b[0] * w as f32) as usize, ((b[2] * w as f32) as usize).min(w));
    let (y0, y1) = ((b[1] * h as f32) as usize, ((b[3] * h as f32) as usize).min(h));
    // About 640 px across the whole frame whatever its size.
    let step = (w / 640).max(1);
    let (mut n, mut vivid, mut white, mut dark) = (0u32, 0u32, 0u32, 0u32);
    for y in (y0..y1).step_by(step) {
        for x in (x0..x1).step_by(step) {
            let o = (row(x, y) * w + x) * 4;
            let (bl, g, r) = (bgra[o] as i32, bgra[o + 1] as i32, bgra[o + 2] as i32);
            let (mx, mn) = (r.max(g).max(bl), r.min(g).min(bl));
            n += 1;
            if mx >= 140 && mx - mn >= 90 {
                vivid += 1;
            }
            if mn >= 200 {
                white += 1;
            }
            if mx <= 70 {
                dark += 1;
            }
        }
    }
    if n == 0 {
        return Counts::default();
    }
    let f = |c: u32| c as f32 / n as f32;
    Counts { vivid: f(vivid), white: f(white), dark: f(dark) }
}

/// The start of the health bar, bottom left: its first two and a half
/// blocks (the bar runs 0.035-0.233 across at full Medium health, and
/// empties from the right).
pub const HEALTH_BOX: Box4 = [0.036, 0.906, 0.10, 0.925];
/// Measured on the fixtures (2026-12-04): 93.7-94.8% white with the bar up
/// (every match frame and the range), 0-0.3% everywhere else.
const HEALTH_WHITE_MIN: f32 = 0.5;

/// A box in pixels of a `w` x `h` frame: x0, y0, x1, y1 (end exclusive),
/// rounded as `counts` rounds it, at least `rows` high.
fn crop(b: Box4, w: u32, h: u32, rows: u32) -> (u32, u32, u32, u32) {
    let px = |f: f32, n: u32| ((f * n as f32) as u32).min(n);
    let [x0, y0, x1, y1] = b;
    (px(x0, w), px(y0, h), px(x1, w).max(px(x0, w) + 1), px(y1, h).max(px(y0, h) + rows))
}

/// Where the health bar and the cash panel are pinned (see `layout`): the
/// bottom left and the top left corner. The other boxes here are menus.
const BOTTOM_LEFT: Option<[f32; 2]> = Some([0.0, 1.0]);
const TOP_LEFT: Option<[f32; 2]> = Some([0.0, 0.0]);

/// The health box in pixels of a `w` x `h` frame. Live, only this is copied.
pub fn health_crop(l: &HudLayout, w: u32, h: u32) -> (u32, u32, u32, u32) {
    crop(on_frame(l, w, h).edges(HEALTH_BOX, BOTTOM_LEFT), w, h, 1)
}

/// The health bar, from the health box alone (see `health_crop`).
pub fn hud_in_crop(bgra: &[u8], w: u32, h: u32) -> bool {
    // Every pixel of the small crop; the full-frame path samples a grid.
    let (w, h) = (w as usize, h as usize);
    if w == 0 || h == 0 || bgra.len() < w * h * 4 {
        return false;
    }
    let white = bgra.chunks_exact(4).take(w * h).filter(|p| p[0].min(p[1]).min(p[2]) >= 200).count();
    white as f32 / (w * h) as f32 >= HEALTH_WHITE_MIN
}

/// The health box with what is over and under the bar, and the most of it that is
/// white with the bar alone in it (36-38% on flat fixtures, 37-58% slanted): a wall
/// as white as the bar doesn't say how the bar is drawn.
const AROUND_BOX: Box4 = [HEALTH_BOX[0], 0.885, HEALTH_BOX[2], 0.945];
const AROUND_WHITE_MAX: f32 = 0.6;

/// A box in pixels: x0, y0, x1, y1 (end exclusive).
type Px = (u32, u32, u32, u32);

/// Where that is drawn on a `w` x `h` frame, slanted or not.
fn around_crop(l: &HudLayout, w: u32, h: u32) -> Px {
    crop(l.drawn_box(on_frame(l, w, h).edges(AROUND_BOX, BOTTOM_LEFT)), w, h, 1)
}

/// How much of a box beside the health bar is white, by where `l` has it on a
/// `w` x `h` frame, of which `bgra` is the piece `at`.
fn white_in(l: &HudLayout, b: Box4, (w, h): (u32, u32), at: Px, bgra: &[u8]) -> f32 {
    let (x0, y0, x1, y1) = crop(on_frame(l, w, h).edges(b, BOTTOM_LEFT), w, h, 1);
    let is_white = |x: u32, y: u32| {
        let y = (l.drawn_row(x as usize, y as usize, w as usize, h as usize) as u32).checked_sub(at.1)?;
        let p = bgra.get(((y * (at.2 - at.0) + x.checked_sub(at.0)?) * 4) as usize..)?.first_chunk::<4>()?;
        Some(p[0].min(p[1]).min(p[2]) >= 200)
    };
    let white = (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).filter(|&(x, y)| is_white(x, y) == Some(true)).count();
    white as f32 / ((x1 - x0) * (y1 - y0)) as f32
}

/// The health bar as `l` has it, and it alone (`AROUND_BOX`).
fn bar_alone(l: &HudLayout, size: (u32, u32), at: Px, bgra: &[u8]) -> bool {
    white_in(l, HEALTH_BOX, size, at, bgra) >= HEALTH_WHITE_MIN && white_in(l, AROUND_BOX, size, at, bgra) <= AROUND_WHITE_MAX
}

/// The live look at the health bar: whether it's there (None: can't look), and
/// slanted or not. As it was seen last (`l`: one small copy, on a flat HUD the
/// same as ever), and when it isn't there the other way: the player may have
/// changed the setting. `read` copies a box and has it looked at.
pub fn find_bar(l: &HudLayout, w: u32, h: u32, mut read: impl FnMut(Px, &dyn Fn(&[u8], u32, u32) -> bool) -> Option<bool>) -> (Option<bool>, Option<bool>) {
    let at = around_crop(l, w, h);
    let there = if l.slanted() { read(at, &|px, _, _| white_in(l, HEALTH_BOX, (w, h), at, px) >= HEALTH_WHITE_MIN) } else { read(health_crop(l, w, h), &hud_in_crop) };
    if there != Some(false) {
        return (there, there.map(|_| l.slanted()));
    }
    let other = HudLayout { slant: Some(!l.slanted()), ..*l };
    let at = around_crop(&other, w, h);
    match read(at, &|px, _, _| bar_alone(&other, (w, h), at, px)) {
        Some(true) => (Some(true), other.slant),
        _ => (there, None),
    }
}

/// Whether a whole frame's health bar is slanted; None: no bar plainly there.
pub fn bar_slant(l: &HudLayout, bgra: &[u8], w: u32, h: u32) -> Option<bool> {
    [false, true].into_iter().find(|&s| bar_alone(&HudLayout { slant: Some(s), ..*l }, (w, h), (0, 0, w, h), bgra))
}

/// Looks in a row that say the same before it counts: a white thing in the
/// wrong place for a moment changes nothing.
const SLANT_HOLD: u32 = 2;
/// And before it counts against what is known: shaken by a fire, a slanted bar
/// looked flat twice in a row, and with the player down right after, half a
/// minute of the kill feed was cut out crooked (Monaco 2026-12-28 02:05, 1:47).
const SLANT_CHANGE: u32 = 10;

/// How the HUD is drawn, by one look at the bar a second (`find_bar`).
#[derive(Debug, Default)]
pub struct SlantWatch {
    way: Option<bool>,
    n: u32,
    /// The way of the last bar seen, and since when it is that.
    since: Option<(bool, i64)>,
}

impl SlantWatch {
    /// One look at `t`, and what is known so far; Some once enough of them say so.
    pub fn feed(&mut self, t: i64, seen: Option<bool>, known: Option<bool>) -> Option<Drawn> {
        if let Some(way) = seen && self.since.is_none_or(|s| s.0 != way) {
            self.since = Some((way, t));
        }
        self.n = if seen == self.way { self.n.saturating_add(1) } else { 1 };
        self.way = seen;
        let hold = if known.is_some() && known != seen { SLANT_CHANGE } else { SLANT_HOLD };
        self.since.filter(|_| seen.is_some() && self.n >= hold).map(|(slant, from_ms)| Drawn { slant, from_ms, sure_ms: t })
    }
}

/// The cash panel in pixels of a `w` x `h` frame, as `health_crop`.
#[cfg(test)]
pub fn cash_crop(l: &HudLayout, w: u32, h: u32) -> (u32, u32, u32, u32) {
    crop(on_frame(l, w, h).edges(CASH_BOX, TOP_LEFT), w, h, 1)
}

/// The cash panel, from its box alone (see `cash_crop`).
#[cfg(test)]
pub fn cash_in_crop(bgra: &[u8], w: u32, h: u32) -> bool {
    let a = counts(bgra, w, h, [0.0, 0.0, 1.0, 1.0]);
    CASH_VIVID.contains(&a.vivid) && (CASH_WHITE_MIN..=CASH_WHITE_MAX).contains(&a.white)
}

/// The summary bar's box: its top edge (first row) down to just under it
/// (last row), across the middle of the screen.
pub const SUMMARY_BOX: Box4 = [0.2, 0.008, 0.8, 0.076];

/// The summary bar in pixels of a `w` x `h` frame, as `health_crop`.
pub fn summary_crop(l: &HudLayout, w: u32, h: u32) -> (u32, u32, u32, u32) {
    crop(on_frame(l, w, h).edges(SUMMARY_BOX, None), w, h, 2)
}

/// Mean red, green, blue and their spread along one row of a BGRA image,
/// every few pixels.
fn row_stats(bgra: &[u8], w: usize, y: usize) -> ([f32; 3], f32) {
    let step = (w / 240).max(1);
    let px: Vec<[f32; 3]> = (0..w).step_by(step).map(|x| { let o = (y * w + x) * 4; [bgra[o + 2] as f32, bgra[o + 1] as f32, bgra[o] as f32] }).collect();
    let n = px.len().max(1) as f32;
    let m = [0, 1, 2].map(|i| px.iter().map(|p| p[i]).sum::<f32>() / n);
    let var = px.iter().map(|p| (0..3).map(|i| (p[i] - m[i]).powi(2)).sum::<f32>()).sum::<f32>() / n / 3.0;
    (m, var.sqrt())
}

/// The summary bar, from its box alone (see `summary_crop`): the top row is
/// one even dark plum colour (about 30, 22, 29; game scenery is never that
/// even), and the bottom row is the deep red summary background.
/// Measured on every recording, 2026-12-04: bar top spread under 4, scenes
/// and the Tab scoreboard 11+.
pub fn summary_in_crop(bgra: &[u8], w: u32, h: u32) -> bool {
    let (w, h) = (w as usize, h as usize);
    if w == 0 || h < 2 || bgra.len() < w * h * 4 {
        return false;
    }
    let (top, spread) = row_stats(bgra, w, 0);
    let (under, _) = row_stats(bgra, w, h - 1);
    let (hi, lo) = (top[0].max(top[1]).max(top[2]), top[0].min(top[1]).min(top[2]));
    spread <= 8.0 && hi <= 50.0 && lo >= 12.0 && under[0] - under[1] >= 25.0 && under[1] <= 25.0
}

/// The main menu's top bar: the tabs (HOME, MODES, ... ACADEMY) on navy.
pub const MENU_BOX: Box4 = [0.0, 0.012, 0.7, 0.05];

/// The menu bar in pixels of a `w` x `h` frame, as `health_crop`.
pub fn menu_crop(l: &HudLayout, w: u32, h: u32) -> (u32, u32, u32, u32) {
    crop(on_frame(l, w, h).edges(MENU_BOX, None), w, h, 2)
}

/// The menu bar, from its box alone (see `menu_crop`): near its top and its
/// bottom edge (clear of the tab words), a dark navy band with one solid
/// yellow block, the selected tab. Measured 2026-12-04 on the main menu
/// (navy about 12-35, 30-60, 40-85; tab 225-246, 178-186, 42-60).
pub fn menu_in_crop(bgra: &[u8], w: u32, h: u32) -> bool {
    let (w, h) = (w as usize, h as usize);
    if w < 20 || h < 3 || bgra.len() < w * h * 4 {
        return false;
    }
    let row_ok = |y: usize| {
        let (mut navy, mut yellow, mut run, mut best) = (0usize, 0usize, 0usize, 0usize);
        for x in 0..w {
            let o = (y * w + x) * 4;
            let (b, g, r) = (bgra[o] as i32, bgra[o + 1] as i32, bgra[o + 2] as i32);
            if r > 170 && g > 120 && b < 110 && r - b > 90 {
                yellow += 1;
                run += 1;
                best = best.max(run);
                continue;
            }
            run = 0;
            if b >= r + 8 && r.max(g).max(b) < 150 {
                navy += 1;
            }
        }
        let rest = (w - yellow).max(1) as f32;
        let tab = best as f32 / w as f32;
        (0.03..=0.15).contains(&tab) && (yellow as f32) < 0.2 * w as f32 && navy as f32 / rest >= 0.75
    };
    row_ok(h * 15 / 100) && row_ok(h * 85 / 100)
}

/// The pages behind the main menu (Contracts, an event, Social, Career, Inbox,
/// Contestants, Loadout) have their name in that bar and no tabs, so the app
/// took them for a game and recorded (2026-12-28). All of them have the bell at
/// the right end of the bar, and two buttons in the bottom right corner. Never the
/// buttons alone: the side menu over a round (Social, Quick settings) has them too.
pub const BELL_BOX: Box4 = [2370.0 / 2560.0, 26.0 / 1440.0, 2400.0 / 2560.0, 58.0 / 1440.0];
pub const CORNER_BOX: Box4 = [2452.0 / 2560.0, 1356.0 / 1440.0, 2528.0 / 2560.0, 1396.0 / 1440.0];

#[rustfmt::skip]
const BELL: [&str; 16] = [
    "...............",
    "...............",
    ".........##....",
    "........###....",
    ".......#####...",
    "......#######..",
    ".....#########.",
    ".....#########.",
    ".....#########.",
    ".....#########.",
    ".....#########.",
    "....###########",
    "...............",
    "........###....",
    "........###....",
    "...............",
];
#[rustfmt::skip]
const CORNER: [&str; 20] = [
    "......................................",
    "......................................",
    "...##############.........##..........",
    "..################.......###........#.",
    "..################.......###.......##.",
    "..################.......###......###.",
    "..####........####.......###.....####.",
    "..################.......###....#####.",
    "..################.......###...######.",
    "..####........####.......###..#######.",
    "..####........####.......###..#######.",
    "..################.......###...######.",
    "..################.......###....#####.",
    "..####........####.......###.....####.",
    "..################.......###......###.",
    "..################.......###.......##.",
    "..################.......###........#.",
    "...##############.........##..........",
    "......................................",
    "......................................",
];

/// How much a box looks like a shape, light on dark or dark on light (the bell
/// is dark on yellow while the Inbox is open): 1 is the very shape, 0 anything
/// else, whatever the colours are. 0 too when it hardly stands out.
fn likeness(shape: &[&str], bgra: &[u8], w: u32, h: u32) -> f32 {
    let (w, h, rows, cols) = (w as usize, h as usize, shape.len(), shape[0].len());
    if w == 0 || h == 0 || bgra.len() < w * h * 4 {
        return 0.0;
    }
    // Each cell of the shape: the brightness of the pixels under it.
    const N: usize = 4;
    let cell = |r: usize, c: usize| {
        let at = |i: usize, k: usize, cells: usize, px: usize| ((i * N + k) * 2 + 1) * px / (2 * N * cells);
        let of = |k: usize| {
            let o = (at(r, k / N, rows, h) * w + at(c, k % N, cols, w)) * 4;
            (bgra[o] as f32 + 2.0 * bgra[o + 1] as f32 + bgra[o + 2] as f32) / 4.0
        };
        (0..N * N).map(of).sum::<f32>() / (N * N) as f32
    };
    let px: Vec<(f32, bool)> = shape.iter().enumerate().flat_map(|(r, row)| row.bytes().enumerate().map(move |(c, b)| (r, c, b == b'#'))).map(|(r, c, on)| (cell(r, c), on)).collect();
    let n = px.len() as f32;
    let (on, off): (Vec<&(f32, bool)>, Vec<_>) = px.iter().partition(|p| p.1);
    let mean = |v: &[&(f32, bool)]| v.iter().map(|p| p.0).sum::<f32>() / v.len().max(1) as f32;
    let (a, b) = (mean(&on), mean(&off));
    let all = px.iter().map(|p| p.0).sum::<f32>() / n;
    let spread = (px.iter().map(|p| (p.0 - all).powi(2)).sum::<f32>() / n).sqrt();
    if (a - b).abs() < STANDS_OUT {
        return 0.0;
    }
    (a - b).abs() * (on.len() as f32 * off.len() as f32).sqrt() / n / spread
}

/// Of 255: the shapes on a menu page are 55 and more away from what is around them.
const STANDS_OUT: f32 = 25.0;
/// Both shapes have to be this much like themselves. Measured on 18,000 frames of
/// games and 40,000 pictures of the kill feed's corner, 2026-12-28: in the menus
/// 0.78 and more (0.88 on an ultrawide), in a game never both above 0.4.
const SHAPE_MIN: f32 = 0.75;

/// Whether the main menu or a page behind it is on screen. `read` copies a box
/// and has it looked at: the bar with the tabs first, then the bell, and the
/// corner only where a bell is. A page under a pop-up is blurred and has neither.
pub fn on_menu(l: &HudLayout, w: u32, h: u32, mut read: impl FnMut(Px, &dyn Fn(&[u8], u32, u32) -> bool) -> Option<bool>) -> bool {
    let at = |b: Box4| crop(on_frame(l, w, h).edges(b, None), w, h, 2);
    read(menu_crop(l, w, h), &menu_in_crop) == Some(true)
        || read(at(BELL_BOX), &|px, w, h| likeness(&BELL, px, w, h) >= SHAPE_MIN) == Some(true)
            && read(at(CORNER_BOX), &|px, w, h| likeness(&CORNER, px, w, h) >= SHAPE_MIN) == Some(true)
}

/// The name of the Settings page, top left.
pub const SETTINGS_BOX: Box4 = [130.0 / 2560.0, 16.0 / 1440.0, 306.0 / 2560.0, 72.0 / 1440.0];
#[rustfmt::skip]
const SETTINGS: [&str; 14] = [
    "............................................",
    "............................................",
    "....####.################.##..#..####.####..",
    "....##...###..########.##.##.##.###...##....",
    "...##....##...##...##..##.##.##.##...##.....",
    "...##....#....##...##..##.#####.#....##.....",
    "...####.####..##...##..#..####.##.##.####...",
    "....###.###...##..##..##.#####.##.##..###...",
    ".....##.##....#...##..##.#####.##.##...##...",
    ".....##.#....##...##..##.#####.##.#....##...",
    "..####.####..##...##..##.#..##.####.####....",
    "..####.####..##...#..##.##..#..####.####....",
    "............................................",
    "............................................",
];

/// Whether what `on_menu` can't see may lie over the main menu: Settings (no bell,
/// no buttons), or the side menu on the right (it covers the bell). Both open in a
/// game too, so this never says "the menu", only "still", right after it
/// (`SessionManager::still_in_menu`). 2026-12-30: Settings started a recording.
pub fn may_cover_menu(l: &HudLayout, w: u32, h: u32, mut read: impl FnMut(Px, &dyn Fn(&[u8], u32, u32) -> bool) -> Option<bool>) -> bool {
    let at = |b: Box4| crop(on_frame(l, w, h).edges(b, None), w, h, 2);
    read(at(CORNER_BOX), &|px, w, h| likeness(&CORNER, px, w, h) >= SHAPE_MIN) == Some(true) || read(at(SETTINGS_BOX), &|px, w, h| likeness(&SETTINGS, px, w, h) >= SHAPE_MIN) == Some(true)
}

/// The summary screen's tab row, under the summary bar: Standout
/// Contestants, then Round Results (between rounds) or Tournament Result and
/// Team Performance (the last summary).
pub const TABS_BOX: Box4 = [0.06, 0.095, 0.36, 0.128];

/// The tab row in pixels of a `w` x `h` frame, as `health_crop`.
pub fn tabs_crop(l: &HudLayout, w: u32, h: u32) -> (u32, u32, u32, u32) {
    crop(on_frame(l, w, h).edges(TABS_BOX, None), w, h, 1)
}

/// From the tab row alone (see `tabs_crop`): the first tab selected (a
/// light box, about 69% light; unselected tabs about 5%), and whether a
/// third tab is there (any light text at its place; none between rounds).
/// "Light" is a little below white: the recording's decoder renders the
/// light-grey box darker than a screenshot does.
pub fn tabs_in_crop(bgra: &[u8], w: u32, h: u32) -> (bool, bool) {
    let (w, h) = (w as usize, h as usize);
    if w == 0 || h == 0 || bgra.len() < w * h * 4 {
        return (false, false);
    }
    let span = TABS_BOX[2] - TABS_BOX[0];
    let white = |a: f32, b: f32| {
        let (x0, x1) = (((a - TABS_BOX[0]) / span * w as f32) as usize, (((b - TABS_BOX[0]) / span * w as f32) as usize).min(w));
        let (mut n, mut k) = (0usize, 0usize);
        for y in 0..h {
            for x in x0..x1 {
                let o = (y * w + x) * 4;
                n += 1;
                if bgra[o].min(bgra[o + 1]).min(bgra[o + 2]) >= 170 {
                    k += 1;
                }
            }
        }
        k as f32 / n.max(1) as f32
    };
    (white(0.06, 0.16) >= 0.3, white(0.28, 0.36) >= 0.004)
}

/// Ends the recording when the last summary's standout screen ends (the
/// next tab, or Space), once per game until `reset`. A Tab look hides the
/// summary bar for a while; only `GONE_READINGS` without it (straight to
/// the menu) also ends it.
#[derive(Debug, Default)]
pub struct RecordEnd {
    seen: u32,
    gone: u32,
    done: bool,
}

/// Readings in a row without a summary screen, after the last standout
/// screen, that end the recording (longer than a Tab look).
const GONE_READINGS: u32 = 15;

impl RecordEnd {
    /// One reading; `Some(t)` once: stop recording at `t`.
    pub fn feed(&mut self, t_ms: i64, c: Option<Clues>) -> Option<i64> {
        let c = c?;
        if self.done {
            return None;
        }
        if c.summary && c.standout && c.final_tabs {
            self.seen += 1;
            self.gone = 0;
            return None;
        }
        if self.seen < 2 {
            self.seen = 0;
            return None;
        }
        if c.summary && !c.standout {
            self.done = true;
            return Some(t_ms);
        }
        if !c.summary {
            self.gone += 1;
            if self.gone >= GONE_READINGS {
                self.done = true;
                return Some(t_ms);
            }
        }
        None
    }

    /// Stopped already for this game.
    pub fn done(&self) -> bool {
        self.done
    }

    /// The next game: watch again.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// The team-cash panel, top left.
pub const CASH_BOX: Box4 = [0.015, 0.03, 0.16, 0.26];
/// The match clock, top centre.
pub const CLOCK_BOX: Box4 = [0.44, 0.03, 0.56, 0.08];

/// Thresholds measured on the fixtures (tests/fixtures/pixel, 2026-12-03):
/// in a match the cash box is 6.6-13.5% vivid with at least 0.6% white;
/// menus and loading screens are 0-4% or 22-100% vivid. The clock box in a
/// match has 0.6-5% white digits and no vivid colour; results screens have a
/// red background there (15-18% vivid), and sky or bright menus 14%+ white.
const CASH_VIVID: std::ops::RangeInclusive<f32> = 0.05..=0.18;
/// On a slanted HUD: 3.5-5.5% while down (2026-12-27 18:08), and 0-2% or 23% and
/// more in the menus and loading screens before a round (19:28).
const CASH_VIVID_SLANTED: f32 = 0.03;
const CASH_WHITE_MIN: f32 = 0.003;
/// The end-of-round scoreboard puts its coloured team rows in the same
/// corner, with ~10% white text; the cash panel in a match stays under 4%.
const CASH_WHITE_MAX: f32 = 0.07;
const CLOCK_WHITE: std::ops::RangeInclusive<f32> = 0.004..=0.10;
const CLOCK_VIVID_MAX: f32 = 0.10;

pub fn clues(l: &HudLayout, bgra: &[u8], w: u32, h: u32) -> Clues {
    let g = on_frame(l, w, h);
    let row = |x: usize, y: usize| l.drawn_row(x, y, w as usize, h as usize);
    let a = counts_by(bgra, w, h, g.edges(CASH_BOX, TOP_LEFT), row);
    let least = if l.slanted() { CASH_VIVID_SLANTED } else { *CASH_VIVID.start() };
    let vivid = least..=*CASH_VIVID.end();
    let b = counts(bgra, w, h, g.edges(CLOCK_BOX, Some([0.5, 0.0])));
    let summary = {
        let (x0, y0, x1, y1) = summary_crop(l, w, h);
        let (fw, cw) = (w as usize, (x1 - x0) as usize);
        let ok = bgra.len() >= fw * h as usize * 4;
        ok && {
            let mut crop = Vec::with_capacity(cw * (y1 - y0) as usize * 4);
            for y in y0..y1 {
                let o = (y as usize * fw + x0 as usize) * 4;
                crop.extend_from_slice(&bgra[o..o + cw * 4]);
            }
            summary_in_crop(&crop, x1 - x0, y1 - y0)
        }
    };
    let (standout, final_tabs) = if summary {
        let (x0, y0, x1, y1) = tabs_crop(l, w, h);
        let (fw, cw) = (w as usize, (x1 - x0) as usize);
        let mut crop = Vec::with_capacity(cw * (y1 - y0) as usize * 4);
        for y in y0..y1 {
            let o = (y as usize * fw + x0 as usize) * 4;
            crop.extend_from_slice(&bgra[o..o + cw * 4]);
        }
        tabs_in_crop(&crop, x1 - x0, y1 - y0)
    } else {
        (false, false)
    };
    Clues {
        summary,
        standout,
        final_tabs,
        hud: counts_by(bgra, w, h, g.edges(HEALTH_BOX, BOTTOM_LEFT), row).white >= HEALTH_WHITE_MIN,
        cash_panel: vivid.contains(&a.vivid) && (CASH_WHITE_MIN..=CASH_WHITE_MAX).contains(&a.white),
        clock_plate: CLOCK_WHITE.contains(&b.white) && b.vivid <= CLOCK_VIVID_MAX,
    }
}

/// A round starts once the health bar has held this long.
pub const START_HOLD_MS: i64 = 10_000;
/// The backstop when no summary bar comes (a mode without one, leaving): a
/// round ends this long after the last health bar. Longer than any respawn
/// or spectating, so being dead never ends a round.
pub const END_QUIET_MS: i64 = 180_000;
/// Summary-bar readings in a row that end a round (one stray frame doesn't).
const SUMMARY_HOLD: u32 = 2;
/// The intro before the HUD shows (map card, drop-in): the start is put this
/// far before the first clue.
pub const PRE_ROLL_MS: i64 = 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchEvent {
    Started { at_ms: i64 },
    Ended { at_ms: i64 },
}

/// Readings further apart than this are a gap: the time between them counts
/// for nothing (neither holding nor quiet).
const MAX_STEP_MS: i64 = 5_000;

#[derive(Debug, Default)]
pub struct MatchWatch {
    in_match: bool,
    /// The time of the previous reading that had a frame, if the reading
    /// just before this one had a frame.
    prev_t: Option<i64>,
    /// Before a round: how long the health bar has held, and since when.
    hold_ms: i64,
    hold_from: Option<i64>,
    /// In a match: how long neither clue has shown, and the last clue.
    quiet_ms: i64,
    last_clue: i64,
    /// Summary-bar readings in a row, and the first one's time.
    summary_n: u32,
    summary_from: i64,
}

impl MatchWatch {
    pub fn new() -> Self {
        Self::default()
    }

    /// One reading; `None` means there was no frame to look at.
    pub fn feed(&mut self, t_ms: i64, c: Option<Clues>) -> Option<WatchEvent> {
        let Some(c) = c else {
            self.prev_t = None;
            return None;
        };
        let dt = match self.prev_t {
            Some(p) if (0..=MAX_STEP_MS).contains(&(t_ms - p)) => t_ms - p,
            _ => 0,
        };
        self.prev_t = Some(t_ms);
        if !self.in_match {
            if !c.hud {
                self.hold_ms = 0;
                self.hold_from = None;
                return None;
            }
            if self.hold_from.is_none() {
                self.hold_from = Some(t_ms);
                self.hold_ms = 0;
            } else {
                self.hold_ms += dt;
            }
            if self.hold_ms >= START_HOLD_MS {
                let from = self.hold_from.unwrap_or(t_ms);
                self.in_match = true;
                self.quiet_ms = 0;
                self.last_clue = t_ms;
                self.hold_ms = 0;
                self.hold_from = None;
                return Some(WatchEvent::Started { at_ms: from - PRE_ROLL_MS });
            }
            return None;
        }
        // The summary bar ends the round where it first showed.
        if c.summary {
            if self.summary_n == 0 {
                self.summary_from = t_ms;
            }
            self.summary_n += 1;
            if self.summary_n >= SUMMARY_HOLD {
                let at = self.summary_from;
                *self = Self { prev_t: self.prev_t, ..Self::default() };
                return Some(WatchEvent::Ended { at_ms: at });
            }
        } else {
            self.summary_n = 0;
        }
        // Only the health bar keeps a round going: the cash panel's look-alikes
        // (after-game scoreboard, main menu) stretched round ends.
        if c.hud {
            self.quiet_ms = 0;
            self.last_clue = t_ms;
            return None;
        }
        self.quiet_ms += dt;
        if self.quiet_ms >= END_QUIET_MS {
            self.in_match = false;
            self.quiet_ms = 0;
            return Some(WatchEvent::Ended { at_ms: self.last_clue });
        }
        None
    }

    pub fn in_match(&self) -> bool {
        self.in_match
    }

    /// The game's report is closing (main menu, or the game closed): an open
    /// match ends at its last clue rather than waiting out the quiet time,
    /// and a start half-held is forgotten.
    pub fn close(&mut self) -> Option<WatchEvent> {
        let was_in = self.in_match;
        let last = self.last_clue;
        *self = Self::default();
        was_in.then_some(WatchEvent::Ended { at_ms: last })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn fixtures() -> Vec<(String, Vec<u8>, u32, u32)> {
        let dir = std::env::var("FT_PIXEL_DIR").map(PathBuf::from).unwrap_or_else(|_| Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pixel"));
        let mut out: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect::<Vec<PathBuf>>();
        out.sort();
        out.into_iter().map(|p| { let (px, w, h) = load_png(&p); (p.file_stem().unwrap().to_string_lossy().into_owned(), px, w, h) }).collect()
    }

    fn load_png(path: &Path) -> (Vec<u8>, u32, u32) {
        use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, BitmapTransform, ColorManagementMode, ExifOrientationMode};
        use windows::Storage::{FileAccessMode, StorageFile};
        use windows::core::HSTRING;
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.to_string_lossy().replace('/', "\\"))).unwrap().join().unwrap();
        let stream = file.OpenAsync(FileAccessMode::Read).unwrap().join().unwrap();
        let dec = BitmapDecoder::CreateAsync(&stream).unwrap().join().unwrap();
        let (w, h) = (dec.PixelWidth().unwrap(), dec.PixelHeight().unwrap());
        let pd = dec
            .GetPixelDataTransformedAsync(BitmapPixelFormat::Bgra8, BitmapAlphaMode::Ignore, &BitmapTransform::new().unwrap(), ExifOrientationMode::IgnoreExifOrientation, ColorManagementMode::DoNotColorManage)
            .unwrap()
            .join()
            .unwrap();
        (pd.DetachPixelData().unwrap().to_vec(), w, h)
    }

    /// Prints each fixture's counts, for picking the thresholds.
    #[test]
    #[ignore]
    fn measure_fixtures() {
        for (name, px, w, h) in fixtures() {
            let hb = counts(&px, w, h, [0.036, 0.906, 0.10, 0.925]);
            let wb = counts(&px, w, h, [0.80, 0.85, 0.98, 0.905]);
            println!("{name:24} health w{:.3} v{:.3} d{:.3}   weapon w{:.3} v{:.3} d{:.3}", hb.white, hb.vivid, hb.dark, wb.white, wb.vivid, wb.dark);
        }
        for (name, px, w, h) in fixtures() {
            let a = counts(&px, w, h, CASH_BOX);
            let b = counts(&px, w, h, CLOCK_BOX);
            println!("{name:24} cash v{:.3} w{:.3} d{:.3}   clock v{:.3} w{:.3} d{:.3}  {:?}", a.vivid, a.white, a.dark, b.vivid, b.white, b.dark, clues(&HudLayout::default(), &px, w, h));
        }
    }

    #[test]
    fn clues_on_fixtures() {
        let all = fixtures();
        assert!(all.len() >= 30, "fixtures missing: {}", all.len());
        for (name, px, w, h) in &all {
            let c = clues(&HudLayout::default(), px, *w, *h);
            let kind = name.split('_').next().unwrap();
            // The health bar: on in a round and the range, gone everywhere else
            // (death and knockout screens included).
            if kind != "tab" {
                assert_eq!(c.hud, matches!(kind, "match" | "range"), "{name}: hud {}", c.hud);
            }
            // The summary bar (top strip between rounds and at the end): on
            // every summary screen, never in a round or before one (the Tab
            // scoreboard heading included). The after-game pages (DEFEATED,
            // WINNERS, filed as menu/results) share it: harmless, the game
            // is over by then and the bar never starts a round.
            if kind == "summary" {
                assert!(c.summary, "{name}: no summary bar");
            } else if !matches!(kind, "menu" | "results") {
                assert!(!c.summary, "{name}: summary bar");
            }
            match kind {
                "summary" | "tab" => {}
                // The clock hides behind bright scenery sometimes (this
                // Skyway frame); the cash panel never does.
                "match" => {
                    assert!(c.cash_panel, "{name}: no cash panel");
                    assert!(c.clock_plate || name == "match_skyway_1", "{name}: no clock");
                }
                "dead" | "knockout" => assert!(c.cash_panel, "{name}: no cash panel"),
                "menu" | "loading" | "mapcard" | "range" => assert!(!(c.cash_panel && c.clock_plate), "{name}: both clues"),
                "results" => assert!(!c.cash_panel, "{name}: cash panel on results"),
                _ => panic!("unknown fixture kind {name}"),
            }
            // A match can't start from these: no cash panel at all.
            if matches!(kind, "menu" | "loading" | "mapcard" | "range" | "results") {
                assert!(!c.cash_panel, "{name}: cash panel");
            }
        }
    }

    /// A frame whose cash box is `vivid` team colour and `white` text over dark.
    fn cash_box_frame(vivid: f32, white: f32) -> (Vec<u8>, u32, u32) {
        let (w, h) = (640u32, 360u32);
        let mut px = vec![0u8; (w * h * 4) as usize];
        let (x0, x1) = ((CASH_BOX[0] * w as f32) as u32, (CASH_BOX[2] * w as f32) as u32);
        let (y0, y1) = ((CASH_BOX[1] * h as f32) as u32, (CASH_BOX[3] * h as f32) as u32);
        let n = ((x1 - x0) * (y1 - y0)) as f32;
        let (nv, nw) = ((vivid * n) as u32, (white * n) as u32);
        let mut i = 0u32;
        for y in y0..y1 {
            for x in x0..x1 {
                let o = ((y * w + x) * 4) as usize;
                let c = if i < nv { [220, 60, 40] } else if i < nv + nw { [240, 240, 240] } else { [20, 20, 20] };
                px[o..o + 3].copy_from_slice(&c);
                i += 1;
            }
        }
        (px, w, h)
    }

    #[test]
    fn scoreboard_rows_are_not_the_cash_panel() {
        // In a match the cash box is 6-14% team colour with 0.6-4% white.
        let (px, w, h) = cash_box_frame(0.10, 0.02);
        assert!(clues(&HudLayout::default(), &px, w, h).cash_panel);
        // The end-of-round scoreboard's team rows: as colourful, but ~10% white.
        let (px, w, h) = cash_box_frame(0.17, 0.10);
        assert!(!clues(&HudLayout::default(), &px, w, h).cash_panel);
    }

    const HUD: Clues = Clues { hud: true, cash_panel: false, clock_plate: false, summary: false, standout: false, final_tabs: false };
    /// The old clues without the health bar (a scoreboard, a death screen).
    const CASH: Clues = Clues { hud: false, cash_panel: true, clock_plate: true, summary: false, standout: false, final_tabs: false };
    const NONE: Clues = Clues { hud: false, cash_panel: false, clock_plate: false, summary: false, standout: false, final_tabs: false };
    const SUMMARY: Clues = Clues { hud: false, cash_panel: false, clock_plate: false, summary: true, standout: false, final_tabs: false };

    /// Feeds one reading a second over [from, to) and returns the events.
    fn run(w: &mut MatchWatch, from: i64, to: i64, c: impl Fn(i64) -> Option<Clues>) -> Vec<WatchEvent> {
        (from..to).step_by(1000).filter_map(|t| w.feed(t, c(t))).collect()
    }

    /// A watch that has just started a match at 0 (health bar from -10 s).
    fn started() -> MatchWatch {
        let mut w = MatchWatch::new();
        assert_eq!(run(&mut w, -10_000, 1, |_| Some(HUD)), vec![WatchEvent::Started { at_ms: -10_000 - PRE_ROLL_MS }]);
        w
    }

    #[test]
    fn start_needs_hud_held() {
        let mut w = MatchWatch::new();
        assert!(run(&mut w, 0, 9_001, |_| Some(HUD)).is_empty());
        assert!(!w.in_match());
        assert_eq!(w.feed(10_000, Some(HUD)), Some(WatchEvent::Started { at_ms: -PRE_ROLL_MS }));
        assert!(w.in_match());
        // The old cash panel and clock without the health bar never start one.
        let mut w = MatchWatch::new();
        assert!(run(&mut w, 0, 60_000, |_| Some(CASH)).is_empty());
    }

    #[test]
    fn loading_screen_is_seen_on_map_cards_only() {
        // Live, from the screen itself (BGRA), so recording can start again
        // the moment a map's loading screen (its title card) shows. The
        // "loading_" fixtures are the logo wipe before it, not the card.
        for (name, px, w, h) in fixtures() {
            let seen = crate::postmatch::loading_colour_bgra(&px, w as usize, h as usize).is_some();
            assert_eq!(seen, name.starts_with("mapcard_"), "{name}");
        }
    }

    #[test]
    fn summary_tabs_on_fixtures() {
        // name, standout tab selected, third tab (final summary)
        for (name, standout, last) in [("summary_bernal_1", true, true), ("summary_vegas_1", false, false), ("summary_kyoto_1", false, true)] {
            let (_, px, w, h) = fixtures().into_iter().find(|f| f.0 == name).unwrap();
            let c = clues(&HudLayout::default(), &px, w, h);
            assert_eq!((c.standout, c.final_tabs), (standout, last), "{name}");
        }
        // Never without the summary bar.
        for (name, px, w, h) in fixtures() {
            let c = clues(&HudLayout::default(), &px, w, h);
            if !c.summary {
                assert!(!c.standout && !c.final_tabs, "{name}");
            }
        }
    }

    const STANDOUT_LAST: Clues = Clues { hud: false, cash_panel: false, clock_plate: false, summary: true, standout: true, final_tabs: true };
    const RESULT_LAST: Clues = Clues { hud: false, cash_panel: false, clock_plate: false, summary: true, standout: false, final_tabs: true };
    const STANDOUT_ROUND: Clues = Clues { hud: false, cash_panel: false, clock_plate: false, summary: true, standout: true, final_tabs: false };
    const RESULT_ROUND: Clues = Clues { hud: false, cash_panel: false, clock_plate: false, summary: true, standout: false, final_tabs: false };

    fn stops(r: &mut RecordEnd, from: i64, to: i64, c: Clues) -> Vec<i64> {
        (from..to).step_by(1000).filter_map(|t| r.feed(t, Some(c))).collect()
    }

    #[test]
    fn recording_stops_when_the_last_standout_screen_ends() {
        let mut r = RecordEnd::default();
        assert!(stops(&mut r, 0, 11_000, STANDOUT_LAST).is_empty());
        assert_eq!(stops(&mut r, 11_000, 20_000, RESULT_LAST), vec![11_000]);
        // Once only, until reset for the next game.
        assert!(stops(&mut r, 20_000, 40_000, STANDOUT_LAST).is_empty());
        assert!(stops(&mut r, 40_000, 50_000, NONE).is_empty());
        r.reset();
        // Straight to the menu: 15 s without any summary screen.
        assert!(stops(&mut r, 100_000, 105_000, STANDOUT_LAST).is_empty());
        assert_eq!(stops(&mut r, 105_000, 130_000, NONE), vec![119_000]);
    }

    #[test]
    fn a_look_at_the_tab_scoreboard_does_not_end_the_standout_screen() {
        // Tab over the standout screen hides the summary bar (seen in a
        // real game: 9 s); the screen goes on underneath.
        let mut r = RecordEnd::default();
        assert!(stops(&mut r, 0, 4_000, STANDOUT_LAST).is_empty());
        assert!(stops(&mut r, 4_000, 13_000, NONE).is_empty());
        assert_eq!(stops(&mut r, 13_000, 20_000, RESULT_LAST), vec![13_000]);
    }

    #[test]
    fn recording_goes_on_after_a_between_rounds_standout_screen() {
        let mut r = RecordEnd::default();
        assert!(stops(&mut r, 0, 11_000, STANDOUT_ROUND).is_empty());
        assert!(stops(&mut r, 11_000, 30_000, RESULT_ROUND).is_empty());
        assert!(stops(&mut r, 30_000, 60_000, HUD).is_empty());
    }

    #[test]
    fn one_reading_of_the_last_standout_screen_is_not_enough() {
        let mut r = RecordEnd::default();
        assert!(r.feed(0, Some(STANDOUT_LAST)).is_none());
        assert!(stops(&mut r, 1_000, 30_000, NONE).is_empty());
        // A missing frame is not the screen ending.
        let mut r = RecordEnd::default();
        assert!(stops(&mut r, 0, 5_000, STANDOUT_LAST).is_empty());
        assert!(r.feed(5_000, None).is_none());
        assert_eq!(r.feed(6_000, Some(RESULT_LAST)), Some(6_000));
    }

    #[test]
    fn summary_bar_ends_the_round_where_it_appears() {
        let mut w = started();
        assert!(run(&mut w, 1_000, 30_000, |_| Some(HUD)).is_empty());
        assert!(run(&mut w, 30_000, 40_000, |_| Some(NONE)).is_empty());
        // Two readings in a row: ended at the first.
        assert!(w.feed(40_000, Some(SUMMARY)).is_none());
        assert_eq!(w.feed(41_000, Some(SUMMARY)), Some(WatchEvent::Ended { at_ms: 40_000 }));
        assert!(!w.in_match());
        // The bar never starts a round.
        assert!(run(&mut w, 42_000, 100_000, |_| Some(SUMMARY)).is_empty());
        assert!(!w.in_match());
    }

    #[test]
    fn one_stray_summary_reading_is_not_an_end() {
        let mut w = started();
        assert!(w.feed(5_000, Some(SUMMARY)).is_none());
        assert!(run(&mut w, 6_000, 60_000, |_| Some(HUD)).is_empty());
        assert!(w.in_match());
    }

    #[test]
    fn dead_for_two_minutes_is_not_an_end() {
        // Dead or spectating: no health bar, nothing else needed.
        let mut w = started();
        assert!(run(&mut w, 1_000, 150_000, |_| Some(NONE)).is_empty());
        assert!(run(&mut w, 150_000, 160_000, |_| Some(HUD)).is_empty());
        assert!(w.in_match());
    }

    #[test]
    fn dead_for_40s_is_not_an_end() {
        let mut w = started();
        assert!(run(&mut w, 1_000, 41_000, |_| Some(NONE)).is_empty());
        assert!(run(&mut w, 41_000, 120_000, |_| Some(HUD)).is_empty());
        assert!(w.in_match());
    }

    #[test]
    fn no_summary_bar_ends_after_three_quiet_minutes_at_last_health_bar() {
        // A mode or exit without the summary bar: the backstop.
        let mut w = started();
        assert!(run(&mut w, 1_000, 30_000, |_| Some(HUD)).is_empty());
        // Last health bar at 29 s; quiet from 30 s. The cash panel doesn't
        // keep it going any more (after-game screens look like it).
        assert!(run(&mut w, 30_000, 200_000, |_| Some(CASH)).is_empty());
        assert_eq!(run(&mut w, 200_000, 240_000, |_| Some(NONE)), vec![WatchEvent::Ended { at_ms: 29_000 }]);
        assert!(!w.in_match());
    }

    #[test]
    fn cash_panel_never_starts_a_round() {
        // The end-of-round scoreboard looks like it.
        let mut w = MatchWatch::new();
        assert!(run(&mut w, 0, 60_000, |_| Some(CASH)).is_empty());
    }

    #[test]
    fn closing_ends_an_open_match_at_its_last_clue() {
        // The game's report closes 30 s after the last clue (main menu, or
        // the game closed): the match ends there, not 45 s later.
        let mut w = started();
        assert!(run(&mut w, 1_000, 20_000, |_| Some(HUD)).is_empty());
        assert!(run(&mut w, 20_000, 50_000, |_| Some(NONE)).is_empty());
        assert_eq!(w.close(), Some(WatchEvent::Ended { at_ms: 19_000 }));
        assert!(!w.in_match());
        // Nothing open (between rounds, or already ended): nothing to close.
        assert_eq!(w.close(), None);
        // A half-held start is forgotten: the next game starts fresh.
        let mut w = MatchWatch::new();
        assert!(run(&mut w, 0, 8_000, |_| Some(HUD)).is_empty());
        assert_eq!(w.close(), None);
        assert!(run(&mut w, 100_000, 102_000, |_| Some(HUD)).is_empty());
        assert!(!w.in_match());
    }

    #[test]
    fn gap_in_frames_is_not_quiet() {
        let mut w = started();
        // 100 s quiet, 300 s without frames, 70 s quiet: 170 s of quiet seen.
        assert!(run(&mut w, 1_000, 101_000, |_| Some(NONE)).is_empty());
        assert!(run(&mut w, 101_000, 401_000, |_| None).is_empty());
        assert!(run(&mut w, 401_000, 471_000, |_| Some(NONE)).is_empty());
        assert!(w.in_match());
        // The timers resume: 10 s more quiet ends it at the last clue (0 s).
        assert_eq!(run(&mut w, 471_000, 485_000, |_| Some(NONE)), vec![WatchEvent::Ended { at_ms: 0 }]);
        // A gap before a start doesn't count as holding either.
        let mut w = MatchWatch::new();
        assert!(run(&mut w, 0, 5_000, |_| Some(HUD)).is_empty());
        assert!(run(&mut w, 5_000, 60_000, |_| None).is_empty());
        assert!(run(&mut w, 60_000, 64_000, |_| Some(HUD)).is_empty());
        assert!(!w.in_match());
    }

    #[test]
    fn menu_flicker_never_starts() {
        let mut w = MatchWatch::new();
        assert!(run(&mut w, 0, 300_000, |t| Some(if (t / 1000) % 2 == 0 { HUD } else { NONE })).is_empty());
        assert!(run(&mut w, 300_000, 600_000, |_| Some(CASH)).is_empty());
        assert!(!w.in_match());
    }

    #[test]
    fn hud_from_the_small_crop_matches_the_full_frame() {
        // Live, only the health box is copied off the GPU: the same answer.
        for (name, px, w, h) in fixtures() {
            let (x0, y0, x1, y1) = health_crop(&HudLayout::default(), w, h);
            let mut crop = Vec::new();
            for y in y0..y1 {
                let o = ((y * w + x0) * 4) as usize;
                crop.extend_from_slice(&px[o..o + ((x1 - x0) * 4) as usize]);
            }
            assert_eq!(hud_in_crop(&crop, x1 - x0, y1 - y0), clues(&HudLayout::default(), &px, w, h).hud, "{name}");
            let (x0, y0, x1, y1) = cash_crop(&HudLayout::default(), w, h);
            let mut crop = Vec::new();
            for y in y0..y1 {
                let o = ((y * w + x0) * 4) as usize;
                crop.extend_from_slice(&px[o..o + ((x1 - x0) * 4) as usize]);
            }
            assert_eq!(cash_in_crop(&crop, x1 - x0, y1 - y0), clues(&HudLayout::default(), &px, w, h).cash_panel, "{name} cash");
            let (x0, y0, x1, y1) = summary_crop(&HudLayout::default(), w, h);
            let mut crop = Vec::new();
            for y in y0..y1 {
                let o = ((y * w + x0) * 4) as usize;
                crop.extend_from_slice(&px[o..o + ((x1 - x0) * 4) as usize]);
            }
            assert_eq!(summary_in_crop(&crop, x1 - x0, y1 - y0), clues(&HudLayout::default(), &px, w, h).summary, "{name} summary");
        }
        // A 4K frame's crop is still small.
        let (x0, y0, x1, y1) = health_crop(&HudLayout::default(), 3840, 2160);
        assert!((x1 - x0) * (y1 - y0) < 12_000, "{:?}", (x0, y0, x1, y1));
    }

    /// `find_bar` on a whole frame, and how many boxes it looked at.
    fn found(slant: Option<bool>, px: &[u8], w: u32, h: u32) -> ((Option<bool>, Option<bool>), usize) {
        let mut looks = 0;
        let seen = find_bar(&HudLayout { slant, ..Default::default() }, w, h, |(x0, y0, x1, y1), f| {
            looks += 1;
            let cut: Vec<u8> = (y0..y1).flat_map(|y| px[((y * w + x0) * 4) as usize..((y * w + x1) * 4) as usize].to_vec()).collect();
            Some(f(&cut, x1 - x0, y1 - y0))
        });
        (seen, looks)
    }

    /// A flat bar is found as ever, with one look, and no flat picture has a slanted
    /// one. After a slanted game it's found too.
    #[test]
    fn a_flat_health_bar_is_never_taken_for_a_slanted_one() {
        for (name, px, w, h) in fixtures() {
            let hud = clues(&HudLayout::default(), &px, w, h).hud;
            let want = (Some(hud), hud.then_some(false));
            assert_eq!(found(Some(false), &px, w, h), (want, if hud { 1 } else { 2 }), "{name}");
            assert_eq!(found(None, &px, w, h).0, want, "{name}");
            assert_eq!(found(Some(true), &px, w, h).0, want, "{name}");
        }
    }

    #[test]
    fn one_look_does_not_change_the_slant() {
        let mut w = SlantWatch::default();
        let mut feed = |v: &[Option<bool>]| v.iter().filter_map(|s| w.feed(0, *s, None)).last().map(|d| d.slant);
        assert_eq!(feed(&[Some(false)]), None);
        assert_eq!(feed(&[Some(false), Some(true), Some(false)]), Some(false));
        assert_eq!(feed(&[Some(true), None, Some(true)]), None);
        assert_eq!(feed(&[Some(true)]), Some(true));
        // Known to be slanted: a bar shaken by a fire changes nothing, the setting does.
        let mut w = SlantWatch::default();
        let mut feed = |v: &[Option<bool>]| v.iter().filter_map(|s| w.feed(0, *s, Some(true))).last().map(|d| d.slant);
        assert_eq!(feed(&[Some(true), Some(true), Some(false), Some(false), Some(false), None, None]), Some(true));
        assert_eq!(feed(&[Some(false); 9]), None);
        assert_eq!(feed(&[Some(false)]), Some(false));
    }

    /// The setting changed while playing: sure ten looks later, but drawn that way
    /// since the first of them. Looks that see no bar say nothing.
    #[test]
    fn a_change_of_the_slant_is_dated_from_its_first_look() {
        let mut w = SlantWatch::default();
        let looks = [vec![Some(true); 5], vec![None; 3], vec![Some(false); 2], vec![None], vec![Some(false); 10]].concat();
        let (mut known, mut told) = (None, Vec::new());
        for (i, seen) in looks.into_iter().enumerate() {
            if let Some(d) = w.feed(i as i64 * 1_000, seen, known) {
                if known != Some(d.slant) {
                    told.push(d);
                }
                known = Some(d.slant);
            }
        }
        assert_eq!(told, [Drawn { slant: true, from_ms: 0, sure_ms: 1_000 }, Drawn { slant: false, from_ms: 8_000, sure_ms: 20_000 }]);
    }

    /// 2026-12-22: at 16:10 the health bar was looked for where 16:9 has it,
    /// never found, and no round was seen live.
    #[test]
    fn the_health_bar_is_found_on_any_screen_and_hud_size() {
        let all = fixtures();
        let (name, px, w, h) = all.iter().find(|(_, px, w, h)| clues(&HudLayout::default(), px, *w, *h).hud).expect("a frame in a round");
        let normal = HudLayout::default();
        for (l, fw, fh) in [
            (normal, 1920, 1200),
            (normal, 2560, 1600),
            (normal, 3440, 1440),
            (HudLayout { hud_scale: 0.8, ..normal }, 1920, 1080),
            (HudLayout { hud_scale: 1.2, ..normal }, 1920, 1080),
            (HudLayout { render_aspect: Some(4.0 / 3.0), ..normal }, 1920, 1080),
        ] {
            let g = on_frame(&l, fw, fh);
            let look = |(x0, y0, x1, y1): (u32, u32, u32, u32)| {
                let mut crop = Vec::new();
                for y in y0..y1 {
                    for x in x0..x1 {
                        let p = g.unpoint([(x as f32 + 0.5) / fw as f32, (y as f32 + 0.5) / fh as f32], BOTTOM_LEFT);
                        let (sx, sy) = (((p[0] * *w as f32).max(0.0) as u32).min(w - 1), ((p[1] * *h as f32).max(0.0) as u32).min(h - 1));
                        crop.extend_from_slice(&px[((sy * w + sx) * 4) as usize..][..4]);
                    }
                }
                hud_in_crop(&crop, x1 - x0, y1 - y0)
            };
            assert!(look(health_crop(&l, fw, fh)), "{name} on {fw}x{fh}, {l:?}");
            // Where 16:9 has it, there's none on a 16:10 screen.
            if fw * 10 == fh * 16 {
                assert!(!look(crop(HEALTH_BOX, fw, fh, 1)), "{name} on {fw}x{fh}");
            }
        }
    }

    /// On a 16:9 screen every box is the very pixels it always was.
    #[test]
    fn boxes_on_16_9_are_where_they_were() {
        let l = HudLayout::default();
        assert_eq!(health_crop(&l, 1920, 1080), (69, 978, 192, 999));
        assert_eq!(summary_crop(&l, 1920, 1080), (384, 8, 1536, 82));
        assert_eq!(menu_crop(&l, 1920, 1080), (0, 12, 1344, 54));
        assert_eq!(tabs_crop(&l, 1920, 1080), (115, 102, 691, 138));
        assert_eq!(health_crop(&l, 2560, 1440), (92, 1304, 256, 1332));
        assert_eq!(summary_crop(&l, 2560, 1440), (512, 11, 2048, 109));
        assert_eq!(menu_crop(&l, 2560, 1440), (0, 17, 1792, 72));
        assert_eq!(tabs_crop(&l, 2560, 1440), (153, 136, 921, 184));
    }

    /// Sweep a folder of frames (FT_MENU_SWEEP) and list the ones the menu
    /// bar check says yes to, for looking at by eye.
    #[test]
    #[ignore]
    fn menu_bar_sweep() {
        let Ok(dir) = std::env::var("FT_MENU_SWEEP") else { return };
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
        files.sort();
        let mut yes = 0;
        for p in &files {
            let (px, w, h) = load_png(p);
            let (x0, y0, x1, y1) = menu_crop(&HudLayout::default(), w, h);
            let mut crop = Vec::new();
            for y in y0..y1 {
                let o = ((y * w + x0) * 4) as usize;
                crop.extend_from_slice(&px[o..o + ((x1 - x0) * 4) as usize]);
            }
            if menu_in_crop(&crop, x1 - x0, y1 - y0) {
                yes += 1;
                println!("MENU {}", p.file_name().unwrap().to_string_lossy());
            }
        }
        println!("MENU {yes} of {}", files.len());
    }

    #[test]
    fn main_menu_bar_on_fixtures_only() {
        // 2026-12-04: the menu was only known from reading its words, often
        // late, and two games merged. The top bar (navy, one yellow tab) is
        // on the main menu only: not the tournament bracket, the pause menu,
        // the results or a round.
        for (name, px, w, h) in fixtures() {
            let (x0, y0, x1, y1) = menu_crop(&HudLayout::default(), w, h);
            let mut crop = Vec::new();
            for y in y0..y1 {
                let o = ((y * w + x0) * 4) as usize;
                crop.extend_from_slice(&px[o..o + ((x1 - x0) * 4) as usize]);
            }
            let want = matches!(name.as_str(), "menu_skyway_1" | "menu_home_1");
            assert_eq!(menu_in_crop(&crop, x1 - x0, y1 - y0), want, "{name}");
        }
    }

    /// `on_menu` on a whole frame.
    fn menu_on(px: &[u8], w: u32, h: u32) -> bool {
        on_menu(&HudLayout::default(), w, h, |(x0, y0, x1, y1), look| {
            let row = |y: u32| &px[((y * w + x0) * 4) as usize..((y * w + x1) * 4) as usize];
            Some(look(&(y0..y1).flat_map(row).copied().collect::<Vec<u8>>(), x1 - x0, y1 - y0))
        })
    }

    /// Of the test pictures only the two main menus: no round, loading screen,
    /// bracket, pause menu, results.
    #[test]
    fn no_page_behind_the_main_menu_in_a_game() {
        for (name, px, w, h) in fixtures() {
            assert_eq!(menu_on(&px, w, h), matches!(name.as_str(), "menu_skyway_1" | "menu_home_1"), "{name}");
        }
    }

    /// The two spots cut out of recordings: `FT_PAGES=<folder>` with files
    /// `<name>_<width>x<height>_<bell|corner>.bgra`, the boxes of every frame after
    /// another. Prints how much each is like its shape at most, and the frames
    /// where both are.
    #[test]
    #[ignore]
    fn menu_pages_sweep() {
        let dir = PathBuf::from(std::env::var("FT_PAGES").unwrap());
        let mut names: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().filter_map(|e| Some(e.file_name().to_str()?.strip_suffix("_bell.bgra")?.to_string())).collect();
        names.sort();
        for name in names {
            let (w, h) = name.rsplit('_').next().and_then(|s| s.split_once('x')).map(|(w, h)| (w.parse::<u32>().unwrap(), h.parse::<u32>().unwrap())).unwrap();
            let of = |what: &str, b: Box4, shape: &[&str]| -> Vec<f32> {
                let (x0, y0, x1, y1) = crop(on_frame(&HudLayout::default(), w, h).edges(b, None), w, h, 2);
                let (cw, ch) = (x1 - x0, y1 - y0);
                println!("{name} {what} {cw}x{ch} at {x0},{y0}");
                std::fs::read(dir.join(format!("{name}_{what}.bgra"))).unwrap().chunks_exact((cw * ch * 4) as usize).map(|px| likeness(shape, px, cw, ch)).collect()
            };
            let (bell, corner) = (of("bell", BELL_BOX, &BELL), of("corner", CORNER_BOX, &CORNER));
            assert_eq!(bell.len(), corner.len());
            let hits: Vec<usize> = (0..bell.len()).filter(|&i| bell[i] >= SHAPE_MIN && corner[i] >= SHAPE_MIN).collect();
            let rest = |v: &[f32]| v.iter().enumerate().filter(|(i, _)| hits.binary_search(i).is_err()).map(|x| *x.1).fold(0.0, f32::max);
            let both = (0..bell.len()).filter(|i| hits.binary_search(i).is_err()).map(|i| bell[i].min(corner[i])).fold(0.0, f32::max);
            let least = hits.iter().map(|&i| bell[i].min(corner[i])).fold(1.0, f32::min);
            println!("{name}: {} frames, menu pages {} (least {least:.3}): {hits:?}; else at most bell {:.3}, corner {:.3}, both {both:.3}", bell.len(), hits.len(), rest(&bell), rest(&corner));
        }
    }

    #[test]
    fn range_counts_as_a_round_live() {
        // The range has the health bar: live it's a round (no reading while
        // you play there); the loading screen's mode says it's the range.
        let all = fixtures();
        let (_, px, wd, ht) = all.iter().find(|f| f.0.starts_with("range_")).expect("range fixture");
        let c = clues(&HudLayout::default(), px, *wd, *ht);
        let mut w = MatchWatch::new();
        assert_eq!(run(&mut w, 0, 11_000, |_| Some(c)).len(), 1);
        assert!(w.in_match());
    }
}
