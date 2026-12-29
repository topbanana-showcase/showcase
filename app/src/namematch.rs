//! Kill-feed names read by matching: each known player's name is drawn
//! from letters cut out of the game's own kill feed, and the best-fitting
//! name wins. A weak best fit gives no name (a marker), never a guess.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Every glyph is a soft-ink column slice this tall at crop scale 2, its
/// top at the top of the name's ink.
pub const GLYPH_H: usize = 32;

/// A column of a name's ink counts as ink at this much.
const INK_ON: f32 = 0.25;
/// Solid letter ink: the blanks around a name may hold faint background
/// (a stripe 4 px before CuhokDezzuc's R, a gun's smudge after
/// SensuqauSned), never a letter.
const LETTER_ON: f32 = 0.5;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Glyph {
    pub w: usize,
    /// From this letter's left edge to the next letter's (crop px), as
    /// the game spaces it; 0 = not measured (width + `gap`).
    #[serde(default)]
    pub adv: usize,
    /// Row-major, `w * GLYPH_H` values of ink 0..255.
    pub ink: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Glyphs {
    pub glyphs: BTreeMap<char, Glyph>,
    /// Median x (crop px) where victim names end: the feed's right edge.
    pub victim_right: usize,
    /// Median blank width between letters.
    pub gap: usize,
}

/// A name's ink (rows of `w`, 0..1) split into one column range per char
/// of `text`, at columns with no ink. `None` when letters touch or the
/// pieces don't match the chars.
pub fn slice_letters(ink: &[f32], w: usize, h: usize, text: &str) -> Option<Vec<(usize, usize)>> {
    let on = |x: usize| (0..h).any(|y| ink[y * w + x] >= INK_ON);
    let mut pieces: Vec<(usize, usize)> = Vec::new();
    for x in 0..w {
        if !on(x) {
            continue;
        }
        match pieces.last_mut() {
            Some(p) if p.1 + 1 == x => p.1 = x,
            _ => pieces.push((x, x)),
        }
    }
    (pieces.len() == text.chars().count()).then_some(pieces)
}

/// Blank columns each side of a stamp: a short name can't fit inside a
/// longer one ("Top" in "HotGerere") without ink where it wants none.
pub const MARGIN: usize = 6;

/// A best fit below this is no name. Set from the test set (Task 3).
pub const MIN_SCORE: f32 = 0.6;

/// A killer half under a menu's words still counts from here, where the victim
/// fits by `MIN_SCORE` and two pictures say the same (32 games: the true ones
/// 0.45 to 0.8, any other 0.40 at most).
pub const PART_SCORE: f32 = 0.45;

/// The killer's name ends at least this far (crop px) left of the
/// victim's: the weapon icon and the arrow sit between.
const KILLER_GAP: usize = 60;

/// A name ends where a blank wider than any gap between its letters
/// starts: "Top" inside "HotGerere" is no name end.
const NAME_END_GAP: usize = 8;

/// Victims end anywhere from this far left of `victim_right` to the
/// crop's right edge.
const VICTIM_SLACK: usize = 20;

/// A name drawn from the glyph file: soft ink, `w` wide, `GLYPH_H` tall,
/// with `MARGIN` blank columns each side.
#[derive(Debug, Clone)]
pub struct Stamp {
    pub name: String,
    pub w: usize,
    pub ink: Vec<f32>,
}

impl Glyphs {
    /// `None` when a letter of the name was never seen.
    pub fn stamp(&self, name: &str) -> Option<Stamp> {
        let gs: Vec<&Glyph> = name.chars().map(|c| self.glyphs.get(&c)).collect::<Option<_>>()?;
        if gs.is_empty() {
            return None;
        }
        let adv = |g: &Glyph| if g.adv > 0 { g.adv } else { g.w + self.gap };
        let w = 2 * MARGIN + gs[..gs.len() - 1].iter().map(|g| adv(g)).sum::<usize>() + gs[gs.len() - 1].w;
        let mut ink = vec![0.0; w * GLYPH_H];
        let mut x0 = MARGIN;
        for g in gs {
            for y in 0..GLYPH_H {
                for x in 0..g.w {
                    ink[y * w + x0 + x] = g.ink[y * g.w + x] as f32 / 255.0;
                }
            }
            x0 += adv(g);
        }
        Some(Stamp { name: name.to_string(), w, ink })
    }
}

/// Zero-mean normalised correlation of a stamp with the image (rows of
/// `iw`) at (x, y): 1 is the same shape, 0 when either is flat (a wall).
pub fn ncc(img: &[f32], iw: usize, x: usize, y: usize, s: &Stamp) -> f32 {
    let ih = img.len() / iw;
    if x + s.w > iw || y + GLYPH_H > ih {
        return 0.0;
    }
    let n = (s.w * GLYPH_H) as f32;
    let ma = s.ink.iter().sum::<f32>() / n;
    let mb = (0..GLYPH_H).map(|r| img[(y + r) * iw + x..(y + r) * iw + x + s.w].iter().sum::<f32>()).sum::<f32>() / n;
    let (mut ab, mut aa, mut bb) = (0.0f32, 0.0f32, 0.0f32);
    for r in 0..GLYPH_H {
        for c in 0..s.w {
            let a = s.ink[r * s.w + c] - ma;
            let b = img[(y + r) * iw + x + c] - mb;
            ab += a * b;
            aa += a * a;
            bb += b * b;
        }
    }
    let den = (aa * bb).sqrt();
    if den < 1e-4 { 0.0 } else { ab / den }
}

/// One kill-feed row read by matching. `killer` is `None` for a skull or
/// fire row, or when no known name fits well (a marker).
#[derive(Debug, Clone, PartialEq)]
pub struct MatchedRow {
    pub y: usize,
    pub killer: Option<String>,
    pub victim: String,
    pub score: f32,
}

/// The rows of a kill-feed crop, top first, each name the roster's best
/// fit. Victims end at the feed's right edge; killers end left of them.
pub fn match_rows(crop: &crate::ocr::Image, glyphs: &Glyphs, roster: &[String]) -> Vec<MatchedRow> {
    match_rows_at(crop, glyphs, roster, MIN_SCORE)
}

/// `match_rows` with another cutoff for a good fit (to compare cutoffs).
pub fn match_rows_at(crop: &crate::ocr::Image, glyphs: &Glyphs, roster: &[String], min: f32) -> Vec<MatchedRow> {
    let (cw, ch) = (crop.width as usize, crop.height as usize);
    if ch < GLYPH_H {
        return Vec::new();
    }
    let img: Vec<f32> = crate::ocr::team_ink_without_tags(crop).bgra.chunks_exact(4).map(|p| (255 - p[0]) as f32 / 255.0).collect();
    let stamps: Vec<Stamp> = roster.iter().filter_map(|n| glyphs.stamp(n)).collect();
    // Where a stamp sits so its name ends at column `end`.
    // A name starts after a blank wider than any gap between its letters:
    // "Fap" inside "DolrcihOhYcuulz" is no name start.
    // Bold real letters reach a pixel or two past the stamp's edge.
    // Letters are solid; faint background in the blank does not count.
    let starts_clear = |x0: usize, y: usize| (x0.saturating_sub(NAME_END_GAP + 2)..x0.saturating_sub(2)).all(|c| (y..y + GLYPH_H).all(|r| img[r * cw + c] < LETTER_ON));
    let at_end = |s: &Stamp, end: isize| -> Option<usize> {
        let x = end + 1 + MARGIN as isize - s.w as isize;
        (x >= 0 && x as usize + s.w <= cw).then_some(x as usize)
    };
    // Where names end in the rows starting at y: solid ink with a blank wider
    // than a letter gap (or the crop's edge) after it.
    let name_ends = |y: usize, from: usize, to: usize| -> Vec<usize> {
        let col_on = |c: usize| (y..y + GLYPH_H).any(|r| img[r * cw + c] >= LETTER_ON);
        (from..to.min(cw)).filter(|&c| col_on(c) && !(c + 1..(c + 1 + NAME_END_GAP).min(cw)).any(col_on)).collect()
    };
    // Victims end in the feed's right strip: its edge moves between
    // pictures (KuurakZazzuh ends 55 px right of another picture's edge).
    let strip = glyphs.victim_right.saturating_sub(VICTIM_SLACK);
    let best_victim = |y: usize, slack: isize| -> Option<(f32, usize, usize)> {
        let mut best: Option<(f32, usize, usize)> = None;
        let ends = name_ends(y, strip, cw);
        for (i, s) in stamps.iter().enumerate() {
            for &e in &ends {
                for dx in -slack..=slack {
                    if let Some(x) = at_end(s, e as isize + dx) {
                        let sc = if starts_clear(x + MARGIN, y) { ncc(&img, cw, x, y, s) } else { 0.0 };
                        if best.is_none_or(|b| sc > b.0) {
                            best = Some((sc, i, x));
                        }
                    }
                }
            }
        }
        best
    };
    // Coarse pass over every other line, then a closer look near each
    // line that nearly fits.
    let mut found: Vec<(f32, usize, usize, usize)> = Vec::new();
    for y in (0..=ch - GLYPH_H).step_by(2) {
        if best_victim(y, 2).is_some_and(|b| b.0 >= min * 0.75) {
            for yy in y.saturating_sub(2)..=(y + 2).min(ch - GLYPH_H) {
                if let Some((sc, i, x)) = best_victim(yy, 2) {
                    if sc >= min {
                        found.push((sc, yy, i, x));
                    }
                }
            }
        }
    }
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut rows: Vec<MatchedRow> = Vec::new();
    for (sc, y, i, x) in found {
        if rows.iter().any(|r| r.y.abs_diff(y) < 20) {
            continue;
        }
        let victim_x0 = x + MARGIN;
        // Killer: a stamp whose name ends where some ink in this row ends.
        let ends = name_ends(y, 0, victim_x0.saturating_sub(KILLER_GAP));
        let mut killer: Option<(f32, usize)> = None;
        for (k, s) in stamps.iter().enumerate() {
            if k == i {
                continue;
            }
            for &e in &ends {
                for dx in -2..=2isize {
                    let Some(kx) = at_end(s, e as isize + dx) else {
                        continue;
                    };
                    for ky in y.saturating_sub(2)..=(y + 2).min(ch - GLYPH_H) {
                        let ksc = if starts_clear(kx + MARGIN, ky) { ncc(&img, cw, kx, ky, s) } else { 0.0 };
                        if ksc >= min && killer.is_none_or(|b| ksc > b.0) {
                            killer = Some((ksc, k));
                        }
                    }
                }
            }
        }
        rows.push(MatchedRow { y, killer: killer.map(|(_, k)| stamps[k].name.clone()), victim: stamps[i].name.clone(), score: sc });
    }
    rows.sort_by_key(|r| r.y);
    rows
}

/// A sharp kill-feed picture (`feedpics`) cropped the way the reader crops
/// the kill feed off a full frame, ready for `match_rows`.
pub fn sharp_crop(pic: &crate::ocr::Image) -> crate::ocr::Image {
    let (w, h) = (1920usize, 1080usize);
    let mut px = vec![0u8; w * h * 4];
    crate::feedpics::paste(&mut px, w, h, &pic.bgra, pic.width as usize, pic.height as usize, crate::feedpics::KILLFEED_BOX);
    let img = crate::ocr::Image { width: w as u32, height: h as u32, bgra: px };
    let r = crate::hud::HudProfile::default_profile().def.regions.get("killfeed").unwrap().clone();
    crate::ocr::hud_crop(&img, r.rect, r.scale, crate::ocr::hud_anchor("killfeed"))
}

/// A glyph file at `path` (to compare letter sets).
pub fn load_glyphs_from(path: &std::path::Path) -> anyhow::Result<Glyphs> {
    Ok(serde_json::from_str(&std::fs::read_to_string(path)?)?)
}

/// The glyph file built by `hud-replay glyphs`.
pub fn load_glyphs() -> Glyphs {
    serde_json::from_str(include_str!("../assets/killfeed_glyphs.json")).expect("killfeed_glyphs.json")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn letters_split_at_blank_columns() {
        // 3 blocks of ink 4 wide, 2 blank columns between: "abc"
        let (w, h) = (16, 4);
        let ink: Vec<f32> = (0..w * h).map(|i| if (i % w) % 6 < 4 { 1.0 } else { 0.0 }).collect();
        assert_eq!(slice_letters(&ink, w, h, "abc"), Some(vec![(0, 3), (6, 9), (12, 15)]));
    }

    #[test]
    fn touching_letters_give_no_slices() {
        let (w, h) = (16, 4);
        let ink: Vec<f32> = (0..w * h).map(|i| if (i % w) % 6 < 4 { 1.0 } else { 0.0 }).collect();
        assert_eq!(slice_letters(&ink, w, h, "abcd"), None);
    }

    fn names(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    /// A saved kill-feed picture as the reader crops it.
    pub(crate) fn crop(fixture: &str) -> crate::ocr::Image {
        let pic = crate::ocr::Image::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/killfeed").join(fixture)).unwrap();
        sharp_crop(&pic)
    }

    #[test]
    fn each_letter_sets_where_the_next_one_starts() {
        let one = |w: usize, adv: usize| Glyph { w, adv, ink: vec![255; w * GLYPH_H] };
        let g = Glyphs { glyphs: [('a', one(2, 5)), ('b', one(3, 0))].into_iter().collect(), victim_right: 0, gap: 1 };
        // a: 2 wide, next letter 5 on; b: no spacing measured, so width + gap.
        let s = g.stamp("aab").unwrap();
        assert_eq!(s.w, 2 * MARGIN + 5 + 5 + 3);
        let s = g.stamp("ba").unwrap();
        assert_eq!(s.w, 2 * MARGIN + 3 + 1 + 2);
        assert_eq!(s.ink[MARGIN + 4], 1.0);
    }

    #[test]
    fn missing_letter_gives_no_stamp() {
        assert!(load_glyphs().stamp("a\u{263A}b").is_none());
    }

    #[test]
    fn flat_ink_scores_zero() {
        let g = load_glyphs();
        let s = g.stamp("HotGerere").unwrap();
        let img = vec![1.0f32; (s.w + 10) * (GLYPH_H + 10)];
        assert_eq!(ncc(&img, s.w + 10, 2, 2, &s), 0.0);
    }

    #[test]
    fn empty_feed_gives_no_rows() {
        let rows = match_rows(&crop("empty_feed.jpg"), &load_glyphs(), &names(&["HotGerere", "GilgoZxussirz", "DolrcihOhYcuulz"]));
        assert!(rows.is_empty(), "{rows:?}");
    }

    #[test]
    fn glyph_file_has_the_common_letters() {
        let g = load_glyphs();
        for c in "aeinorstABDST".chars() {
            assert!(g.glyphs.contains_key(&c), "{c}");
        }
        assert!(g.victim_right > 1300 && g.victim_right < 1460, "{}", g.victim_right);
    }
}
