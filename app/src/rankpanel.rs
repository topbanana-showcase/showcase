//! The RANK SCORE UPDATE panel, read close up. The full-screen read runs the
//! change, the rank badge and the RS together ("-3 ,622RS") and drops digits
//! of the dim breakdown ("5 RS" for "-395 RS"); the same reader gets both
//! right from an enlarged cut of each.

use crate::detector::{rs_amount, rs_panel_heading, rs_value};
use crate::ocr::{Image, Ocr};
use crate::types::OcrLine;

/// The region name of a close look, handed to the detector just before the
/// full-screen read it belongs to.
pub const REGION: &str = "rs_box";

/// The figures' boxes, from the panel's heading down (fractions of the 16:9
/// frame): the panel itself moves with the table above it.
const BELOW_HEADING: f32 = 0.0475;
const BOX_H: f32 = 0.11;

/// The new RS, right of the rank badge.
fn rs_box(heading_y: f32) -> [f32; 4] {
    [0.66, heading_y + BELOW_HEADING, 0.18, BOX_H]
}

/// The breakdown's figures: finishing position, abandons, bonus.
fn figures_box(heading_y: f32) -> [f32; 4] {
    [0.44, heading_y + BELOW_HEADING, 0.10, BOX_H]
}

/// Enlargements tried in turn: now and then one reads blank.
const SCALES: [f32; 3] = [3.0, 4.0, 2.0];

fn inside(l: &OcrLine, b: [f32; 4]) -> bool {
    let (x, _, w, _) = l.bbox();
    let (cx, cy) = (x + w / 2.0, l.cy());
    cx > b[0] && cx < b[0] + b[2] && cy > b[1] && cy < b[1] + b[3]
}

/// With the rank panel on screen (`lines`, the full-screen read), its figures
/// read close up. None on any other screen: no work there.
pub fn close_look(ocr: &Ocr, region: &str, lines: &[OcrLine], img: &Image) -> Option<Vec<OcrLine>> {
    if region != "full" {
        return None;
    }
    let (_, _, y) = rs_panel_heading(lines)?;
    let read = |b: [f32; 4]| SCALES.iter().filter_map(move |&s| ocr.recognize(&img.crop_scaled(b, s), b, s, img.width, img.height).ok());
    let mut out = read(rs_box(y)).find(|l| l.iter().any(|l| l.text.split_whitespace().any(|w| rs_value(w).is_some()))).unwrap_or_default();
    out.extend(whole_figures(read(figures_box(y)).flatten().collect()));
    Some(out)
}

/// The breakdown's figures, each row's widest read: the bright line that
/// sweeps over the panel makes a read lose digits ("5 RS" for "-395 RS",
/// Fangwai 2026-12-03 18:56), never gain them.
fn whole_figures(reads: Vec<OcrLine>) -> Vec<OcrLine> {
    let mut rows: Vec<OcrLine> = vec![];
    for l in reads.into_iter().filter(|l| rs_amount(&l.text).is_some()) {
        match rows.iter_mut().find(|r| (r.cy() - l.cy()).abs() < 0.012) {
            Some(r) if l.bbox().2 > r.bbox().2 + 0.003 => *r = l,
            Some(_) => {}
            None => rows.push(l),
        }
    }
    rows
}

/// The full-screen read with the close look in place of its own text there.
pub fn with_close_look(full: &[OcrLine], close: &[OcrLine]) -> Vec<OcrLine> {
    let Some((_, _, y)) = rs_panel_heading(full) else { return full.to_vec() };
    let read: Vec<[f32; 4]> = [rs_box(y), figures_box(y)].into_iter().filter(|b| close.iter().any(|l| inside(l, *b))).collect();
    full.iter().filter(|l| !read.iter().any(|b| inside(l, *b))).chain(close).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::OcrWord;

    /// Fangwai's reads of 2026-12-03: the front of the figure lost at one
    /// enlargement, its "RS" at another.
    #[test]
    fn a_figure_is_its_widest_read() {
        let line = |text: &str, x: f32, y: f32, w: f32| OcrLine::from_words(vec![OcrWord { letters: None, again: false, icon: None, clear: None, text: text.into(), x, y, w, h: 0.014, rgb: None }]);
        let reads = vec![line("5 RS", 0.502, 0.670, 0.017), line("ORS", 0.502, 0.703, 0.018), line("-395 s", 0.488, 0.670, 0.033), line("-395 RS", 0.488, 0.669, 0.032), line("0 RS", 0.501, 0.703, 0.019), line("ORS", 0.502, 0.736, 0.018)];
        let got: Vec<String> = whole_figures(reads).into_iter().map(|l| l.text).collect();
        assert_eq!(got, ["-395 RS", "ORS", "ORS"]);
    }
}
