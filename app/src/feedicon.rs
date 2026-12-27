//! The icon between the two names of a kill-feed row: how the players went
//! down (a weapon, fire, a fall) or one of the game's two revive icons, the
//! white double plus and the two tilted cards of the defibrillator. The icon
//! tells a team kill from a revive; the names' colours can't.

use crate::ocr::Image;
use crate::types::OcrLine;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeedIcon {
    Revive,
    Kill,
}

/// The two revive icons side by side (PGM, 8-bit grey, `W` x `H` each), as a
/// kill-feed crop at `SCALE` shows them on a dark scene: the mean of the
/// clear ones in 20 games' sharp pictures.
const SHAPES: &[u8] = include_bytes!("../assets/revive_icons.pgm");
const W: usize = 72;
const H: usize = 51;
/// The crop's pixels per reference (1080p) pixel the shapes are drawn at.
pub const SCALE: f32 = 2.0;
/// The icon's room in the crop: from the end of the killer's name (its box
/// can be a few pixels long) to the arrow, and half a row up and down.
const ROOM: (i32, i32, i32) = (-14, 93, 36);

/// Icons are white; this bright is icon (or a white scene).
const WHITE: u8 = 190;
/// Likeness to a revive icon (normalised correlation) from which it is one.
const REVIVE_FROM: f32 = 0.85;
/// Under this, a clear icon is no revive.
const KILL_UNDER: f32 = 0.7;

fn shapes() -> [Vec<u8>; 2] {
    let px = &SHAPES[SHAPES.len() - 2 * W * H..];
    [0, W].map(|x0| (0..W * H).map(|i| px[i / W * 2 * W + x0 + i % W]).collect())
}

/// How alike the grey picture `g` (`gw` wide) is to `shape` with the shape's
/// corner at (x0, y0): 1 the same, 0 nothing alike.
fn likeness(g: &[u8], gw: usize, x0: usize, y0: usize, shape: &[u8]) -> f32 {
    // Whole numbers, at most 72 x 51 x 255 x 255.
    let (mut s, mut ss, mut t, mut tt, mut st) = (0u32, 0u32, 0u32, 0u32, 0u32);
    for y in 0..H {
        let row = &g[(y0 + y) * gw + x0..][..W];
        for (&a, &b) in row.iter().zip(&shape[y * W..][..W]) {
            let (a, b) = (a as u32, b as u32);
            s += a;
            ss += a * a;
            t += b;
            tt += b * b;
            st += a * b;
        }
    }
    let [s, ss, t, tt, st] = [s, ss, t, tt, st].map(f64::from);
    let n = (W * H) as f64;
    let (var, shape_var) = (ss - s * s / n, tt - t * t / n);
    // One flat colour (white on white) is like nothing.
    if var < 100.0 * n { 0.0 } else { ((st - s * t / n) / (var * shape_var).sqrt()) as f32 }
}

/// The icon right of a name ending at `x`, on the row centred at `cy`
/// (pixels of a kill-feed `crop` at `SCALE`). None: can't tell (faded, cut
/// off, a white scene, a marker over it, no icon at all).
pub fn icon_right_of(crop: &Image, x: f32, cy: f32) -> Option<FeedIcon> {
    let (g, gw, gh) = room(crop, x, cy)?;
    let white = g.iter().filter(|v| **v >= WHITE).count();
    if white < 90 {
        return None;
    }
    let like = shapes().iter().map(|s| likest(&g, gw, gh, s)).fold(0.0f32, f32::max);
    if like >= REVIVE_FROM {
        return Some(FeedIcon::Revive);
    }
    (like < KILL_UNDER && white < 2_000 && stands_clear(&g, gw, gh)).then_some(FeedIcon::Kill)
}

/// Whether that icon is a revive's made with the defibrillator, and not the plus
/// of one by hand.
pub fn defib_right_of(crop: &Image, x: f32, cy: f32) -> bool {
    let Some((g, gw, gh)) = room(crop, x, cy) else { return false };
    let [plus, defib] = shapes().map(|s| likest(&g, gw, gh, &s));
    defib >= REVIVE_FROM && defib > plus
}

/// The icon's room in the crop, grey, and its size.
fn room(crop: &Image, x: f32, cy: f32) -> Option<(Vec<u8>, usize, usize)> {
    let (x, cy) = (x.round() as i32, cy.round() as i32);
    let (rx0, rx1, ry0, ry1) = (x + ROOM.0, x + ROOM.1, cy - ROOM.2, cy + ROOM.2);
    if rx0 < 0 || ry0 < 0 || rx1 > crop.width as i32 || ry1 > crop.height as i32 {
        return None;
    }
    let (gw, gh) = ((rx1 - rx0) as usize, (ry1 - ry0) as usize);
    // The icon's white against coloured names and scenes: the least of R, G, B.
    let g = (0..gw * gh)
        .map(|i| {
            let p = ((ry0 as usize + i / gw) * crop.width as usize + rx0 as usize + i % gw) * 4;
            crop.bgra[p].min(crop.bgra[p + 1]).min(crop.bgra[p + 2])
        })
        .collect();
    Some((g, gw, gh))
}

/// How alike `shape` is to that room where it fits best.
fn likest(g: &[u8], gw: usize, gh: usize, shape: &[u8]) -> f32 {
    let mut like = 0.0f32;
    for dy in (0..=gh - H).step_by(2) {
        for dx in (0..=gw - W).step_by(2) {
            like = like.max(likeness(g, gw, dx, dy, shape));
        }
    }
    like
}

/// A whole white shape on a scene that isn't: no white at the edges, nothing
/// else bright beside it.
fn stands_clear(g: &[u8], gw: usize, gh: usize) -> bool {
    let at = |x: usize, y: usize| g[y * gw + x];
    let edge = (0..gw).any(|x| at(x, 0) >= WHITE || at(x, gh - 1) >= WHITE) || (0..gh).any(|y| at(0, y) >= WHITE || at(gw - 1, y) >= WHITE);
    if edge {
        return false;
    }
    let (mut behind, mut bright) = (0, 0);
    for y in 0..gh {
        for x in 0..gw {
            let beside = (y.saturating_sub(3)..(y + 4).min(gh)).any(|b| g[b * gw + x.saturating_sub(3)..b * gw + (x + 4).min(gw)].iter().any(|v| *v >= WHITE));
            if !beside {
                behind += 1;
                bright += (at(x, y) >= 150) as usize;
            }
        }
    }
    bright * 50 < behind
}

/// The names' colours as drawn: your team and the three others (medians of
/// 2,691 names in 19 games), and Team Deathmatch's other team.
const NAMES: [[i32; 3]; 5] = [[5, 125, 172], [206, 44, 143], [216, 109, 10], [124, 59, 209], [174, 24, 62]];
/// A colour channel further than this from the scene shows.
const SHOWS: i32 = 40;

/// Whether the place left of the row's icon is seen empty: nobody took that
/// player down (a self-elimination). The victim's name starts at `x`, on the row
/// centred at `cy` (pixels of a kill-feed `crop` at `SCALE`). Only where the
/// icon and the arrow show, and a name of any team's colour would.
///
/// A killer's last letters stand right beside the icon, so that much is
/// looked at, against the scene above and below the row. Of 19 games' rows read
/// without a killer: 13 self-eliminations, each seen empty in at least one
/// picture; 206 pictures of rows with a killer, none (2026-12-22).
pub fn nobody_left_of_icon(crop: &Image, x: f32, cy: f32) -> bool {
    let (x, cy) = (x.round() as i32, cy.round() as i32);
    let (w, h) = (crop.width as i32, crop.height as i32);
    if cy < ABOVE + 3 || cy + ABOVE + 3 > h || x > w {
        return false;
    }
    let at = |x: i32, y: i32| {
        let i = ((y * w + x) * 4) as usize;
        [crop.bgra[i + 2] as i32, crop.bgra[i + 1] as i32, crop.bgra[i] as i32]
    };
    let white = |x: i32| (cy - HALF - 6..cy + HALF + 6).filter(|&y| at(x, y).iter().all(|c| *c >= WHITE as i32)).count() >= 2;
    // From the victim's name leftwards: the first white shape wider than an
    // arrow. A thin icon (a slanted gun: Fangwai 2026-12-26 00:21, R1 7:49)
    // shows in bits, closer to each other than the arrow is to any icon.
    let (mut icon, mut c) = (None::<(i32, i32)>, x - 9);
    while c >= (x - 300).max(0) {
        if white(c) {
            icon = match icon {
                Some((l, r)) if l - c < 20 => Some((c, r)),
                Some((l, r)) if r - l >= ICON_WIDE => break,
                _ => Some((c, c)),
            };
        }
        c -= 1;
    }
    let Some((left, right)) = icon.filter(|(l, r)| (ICON_WIDE..=130).contains(&(r - l))) else { return false };
    arrows(&at, right + 10..(right + 72).min(w), cy).iter().any(|a| (22..=48).contains(&(a - right))) && empty_left_of(&at, left, cy)
}

/// The same for a team wiped by nobody ("> The High Notes": Skyway 2026-12-04
/// 20:57, R1 3:51). That line has no icon, so the place is the one left of the
/// arrow; between the arrow and the name (from `x`) is the team's sign.
pub fn nobody_left_of_arrow(crop: &Image, x: f32, cy: f32) -> bool {
    let (x, cy) = (x.round() as i32, cy.round() as i32);
    let (w, h) = (crop.width as i32, crop.height as i32);
    if cy < ABOVE + 3 || cy + ABOVE + 3 > h || x > w {
        return false;
    }
    let at = |x: i32, y: i32| {
        let i = ((y * w + x) * 4) as usize;
        [crop.bgra[i + 2] as i32, crop.bgra[i + 1] as i32, crop.bgra[i] as i32]
    };
    arrows(&at, (x - 190).max(0)..x - 60, cy).last().is_some_and(|&a| empty_left_of(&at, a, cy))
}

/// An icon is at least this wide. The narrowest, a grenade, is 24 to 26
/// (Monaco 2026-12-23 23:18, R3 8:23), the arrow 10 to 14.
const ICON_WIDE: i32 = 18;
/// The row's height, and how far above and below it the scene is taken.
const HALF: i32 = 13;
const ABOVE: i32 = 22;
/// How much of the place left of the icon is looked at (a name of two
/// letters fills a quarter of it), and the space before it.
const LOOK: i32 = 90;
const SPACE: i32 = 6;

/// Nothing but the scene in the last letters' place left of `left`.
fn empty_left_of(at: &dyn Fn(i32, i32) -> [i32; 3], left: i32, cy: i32) -> bool {
    if left - SPACE - LOOK < 0 {
        return false;
    }
    let mut ink = 0;
    for x in left - SPACE - LOOK..left - SPACE {
        let mean = |from: i32| [0, 1, 2].map(|i| (from..from + 6).map(|y| at(x, y)[i]).sum::<i32>() / 6);
        let (above, below) = (mean(cy - ABOVE - 3), mean(cy + ABOVE - 3));
        let far = |a: [i32; 3], b: [i32; 3]| (0..3).map(|i| (a[i] - b[i]).abs()).max().unwrap_or(0);
        if NAMES.iter().any(|n| far(*n, [0, 1, 2].map(|i| (above[i] + below[i]) / 2)) < SHOWS) {
            return false;
        }
        ink += (cy - HALF..cy + HALF).any(|y| {
            let k = y - (cy - ABOVE);
            far(at(x, y), [0, 1, 2].map(|i| above[i] + (below[i] - above[i]) * k / (2 * ABOVE))) > SHOWS
        }) as i32;
    }
    ink * 100 < LOOK * 15
}

/// Where the feed's ">" begins on a row, of columns `within`: pale, always the
/// same size.
fn arrows(at: &dyn Fn(i32, i32) -> [i32; 3], within: std::ops::Range<i32>, cy: i32) -> Vec<i32> {
    let mut shapes: Vec<[i32; 4]> = Vec::new();
    for c in within {
        let scene = (0..3).map(|i| (at(c, cy - 22)[i] + at(c, cy + 22)[i]) / 2).min().unwrap_or(0);
        let pale: Vec<i32> = (cy - 17..cy + 17)
            .filter(|&y| {
                let p = at(c, y);
                let (lo, hi) = (*p.iter().min().unwrap(), *p.iter().max().unwrap());
                lo - scene >= 35 && hi - lo < 60
            })
            .collect();
        if pale.len() < 2 {
            continue;
        }
        let (top, end) = (pale[0], pale[pale.len() - 1]);
        match shapes.last_mut() {
            Some(s) if c - s[1] <= 3 => *s = [s[0], c, s[2].min(top), s[3].max(end)],
            _ => shapes.push([c, c, top, end]),
        }
    }
    shapes.iter().filter(|s| (9..=16).contains(&(s[1] - s[0])) && (23..=31).contains(&(s[3] - s[2]))).map(|s| s[0]).collect()
}

/// The icon right of each word of a kill-feed read, kept on the word (only
/// a killer's name has one). `crop`: the feed at `SCALE`, cut from `rect`.
pub fn mark(crop: &Image, rect: [f32; 4], lines: &mut [OcrLine]) {
    for w in lines.iter_mut().flat_map(|l| l.words.iter_mut()).filter(|w| w.rgb.is_some()) {
        let x = (w.x + w.w - rect[0]) / rect[2] * crop.width as f32;
        let cy = (w.cy() - rect[1]) / rect[3] * crop.height as f32;
        w.icon = icon_right_of(crop, x, cy);
    }
}
