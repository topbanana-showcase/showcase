//! The lines under your centre pop-ups that say what a play was: "ELIMINATION",
//! "DOUBLE ELIMINATION", "DEFENSE". Yellow ones pay points and everyone gets
//! them; white ones pay fans and are your sponsor's "signature plays", so
//! somebody with another sponsor has others. Kept as a list of their own:
//! nothing else in a report is counted from them.
//!
//! The newest line stands on top, the older ones slide down and fade, a
//! white one within half a second. The pop-up's normal read has the bright
//! ones; the faded ones are read once more from a small strip (`close_look`).

use crate::ocr::{Image, Ocr};
use crate::text::{levenshtein, norm_alnum};
use crate::types::{OcrLine, Signal};
use serde::{Deserialize, Serialize};

/// The strip's region name, fed to the detector just before the pop-up's own.
pub const REGION: &str = "awards";

/// The lines seen in 23 games (2026-12-04 to 12-22) and what each paid.
const POINTS: [(&str, u32); 13] = [
    ("ELIMINATION", 250),
    ("ASSIST", 100),
    ("REVIVE", 200),
    ("TEAM WIPE", 250),
    ("CASHOUT COMPLETE", 200),
    ("VAULT OPENED", 500),
    ("TEAM OPENED VAULT", 250),
    ("CASHOUT STARTED", 1000),
    ("TEAM STARTED CASHOUT", 500),
    ("CASHOUT STOLEN", 1000),
    ("TEAM STOLE A CASHOUT", 500),
    ("DEFENSE", 100),
    ("GLITCHED OPPONENT", 50),
];
const FANS: [(&str, u32); 12] = [
    ("BUDDY HOP", 5),
    ("GADGET CANNED", 10),
    ("FLOW STATE", 40),
    ("DOUBLE ELIMINATION", 20),
    ("HEADSHOT", 10),
    ("FROM THE HIP", 10),
    ("HIGH-FLYER", 40),
    ("PROPERTY DAMAGE", 20),
    ("TEAM RESTOCK", 40),
    ("STUBBORN STEAL", 70),
    ("EXTRA HOT", 5),
    ("SPECIAL DELIVERY", 20),
];

/// One line of a pop-up.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Award {
    pub t_ms: i64,
    pub line: String,
    /// What such a line pays, one of the two.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub points: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fans: Option<u32>,
    /// When the pop-up it stood in came up: lines with the same one were on
    /// screen together.
    pub popup_ms: i64,
}

/// Where the lines stand: right-aligned at `EDGE`, or while a line's own
/// number stands there, its name at `NAME_EDGE`.
const EDGE: f32 = 0.4905;
const NAME_EDGE: f32 = 0.4655;
const OFF: f32 = 0.004;
const ROWS: std::ops::Range<f32> = 0.68..0.79;
/// How tall a line's letters are.
const TALL: f32 = 0.014;

/// One picture's line, and how far down it stands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shown {
    pub line: String,
    pub y: f32,
}

/// The line `l` is: a known one, in its place, in its colour, with no more
/// than one letter in five misread and no other as near.
pub(crate) fn known(l: &OcrLine) -> Option<Shown> {
    let words: Vec<_> = l.words.iter().filter(|w| w.x > 0.3 && w.x + w.w / 2.0 < 0.4975).collect();
    let mut best: Option<Shown> = None;
    for edge in [EDGE, NAME_EDGE] {
        let Some(last) = words.iter().rposition(|w| (w.x + w.w - edge).abs() < OFF) else { continue };
        // Counted from its foot: what is read into it from the scene above
        // makes the box up to twice as tall, never deeper.
        let y = words[last].y + words[last].h - TALL;
        if !ROWS.contains(&y) {
            continue;
        }
        let mut read = String::new();
        for w in words[..=last].iter().rev() {
            read.insert_str(0, &norm_alnum(&w.text).to_uppercase());
            if read.len() > 24 {
                break;
            }
            let mut near: Vec<(usize, usize, bool, &'static str)> = [(&POINTS[..], true), (&FANS[..], false)]
                .into_iter()
                .flat_map(|(list, paid)| list.iter().map(move |&(n, _)| (n, paid)))
                .map(|(n, paid)| {
                    let name: String = n.chars().filter(|c| c.is_ascii_alphabetic()).collect();
                    (levenshtein(&read, &name), name.len(), paid, n)
                })
                .collect();
            near.sort_unstable();
            let (off, len, points, name) = near[0];
            // "REVIVE" stands in white over a teammate who is down, and
            // "ELIMINATION" is the end of "DOUBLE ELIMINATION".
            let coloured = !points || w.rgb.is_some_and(crate::ocr::is_score_yellow);
            if off <= len / 5 && near[1].0 > off && coloured && best.as_ref().is_none_or(|b| b.line.len() < name.len()) {
                best = Some(Shown { line: name.into(), y });
            }
        }
    }
    best
}

/// One picture's lines, top first: the pop-up's own read, and what only the
/// strip has.
pub fn shown(popup: &[OcrLine], strip: &[OcrLine]) -> Vec<Shown> {
    let mut out: Vec<Shown> = popup.iter().filter_map(known).collect();
    for s in strip.iter().filter_map(known) {
        if !out.iter().any(|o| (o.y - s.y).abs() < 0.012) {
            out.push(s);
        }
    }
    out.sort_by(|a, b| a.y.total_cmp(&b.y));
    out
}

/// A line is up for 2 to 4.5 s, now and then unread in between.
const UP_MS: i64 = 5_200;
const UNREAD_MS: i64 = 2_600;
/// A line this much higher than it stood is a new one: rows are 0.029 apart,
/// and going down moves them all up by 0.0195.
const HIGHER: f32 = 0.024;

/// A round's lines: each once, however many pictures show it. A line only
/// ever moves down, and never past another.
pub fn settle<'a>(sigs: impl IntoIterator<Item = &'a Signal>) -> Vec<Award> {
    struct Up {
        at: usize,
        y: f32,
        last: i64,
    }
    let mut pics: Vec<(i64, &[Shown])> = sigs.into_iter().filter_map(|s| if let Signal::Awards { t, lines } = s { Some((*t, &lines[..])) } else { None }).collect();
    pics.sort_by_key(|p| p.0);
    let mut out: Vec<Award> = Vec::new();
    // Those on screen, top first.
    let mut up: Vec<Up> = Vec::new();
    for (t, lines) in pics {
        up.retain(|u| t - u.last <= UNREAD_MS);
        let popup_ms = up.first().map_or(t, |u| out[u.at].popup_ms);
        let mut from = 0;
        for l in lines {
            let same = (from..up.len()).find(|&i| {
                let u = &up[i];
                out[u.at].line == l.line && l.y > u.y - HIGHER && t - out[u.at].t_ms <= UP_MS
            });
            let i = same.unwrap_or(from);
            if same.is_some() {
                (up[i].y, up[i].last) = (l.y, t);
            } else {
                let pays = |list: &[(&str, u32)]| list.iter().find(|(n, _)| *n == l.line).map(|x| x.1);
                up.insert(i, Up { at: out.len(), y: l.y, last: t });
                out.push(Award { t_ms: t, line: l.line.clone(), points: pays(&POINTS), fans: pays(&FANS), popup_ms });
            }
            from = i + 1;
        }
    }
    out
}

/// The strip: left of the divider, from the first line's place while dead to
/// the third's while alive.
const STRIP: [f32; 4] = [0.345, 0.677, 0.1515, 0.12];
const SCALE: f32 = 1.5;
/// Half a letter stroke and a little, in the strip's own pixels.
const STROKE: usize = 3;

/// With a pop-up on screen (`lines`, the "center" read), its lines read once
/// more with the faded ones brought out. None otherwise: no work there.
pub fn close_look(ocr: &Ocr, region: &str, lines: &[OcrLine], img: &Image) -> Option<Vec<OcrLine>> {
    let popup = |l: &OcrLine| l.words.first().is_some_and(|w| w.x > 0.36 && w.x < 0.62 && w.y > 0.63 && w.y < 0.728);
    if region != "center" || !lines.iter().any(popup) {
        return None;
    }
    let crop = crate::ocr::hud_crop(img, STRIP, SCALE, crate::ocr::hud_anchor("center"));
    let (ink, blue) = strokes(&crop, STROKE);
    const PAD: u32 = 16;
    let (w, h) = (img.width as f32, img.height as f32);
    let pad = PAD as f32 / SCALE;
    let mut out = ocr.recognize(&black_on_white(&crop, &ink).padded(PAD), [STRIP[0] - pad / w, STRIP[1] - pad / h, 0.0, 0.0], SCALE, img.width, img.height).ok()?;
    for word in out.iter_mut().flat_map(|l| &mut l.words) {
        let px = |v: f32, from: f32, full: f32, max: u32| (((v - from) * full * SCALE).max(0.0) as usize).min(max as usize);
        let (x0, x1) = (px(word.x, STRIP[0], w, crop.width), px(word.x + word.w, STRIP[0], w, crop.width));
        let (y0, y1) = (px(word.y, STRIP[1], h, crop.height), px(word.y + word.h, STRIP[1], h, crop.height));
        let sum = |v: &[u8]| (y0..y1).flat_map(|y| &v[y * crop.width as usize..][x0..x1]).map(|&p| p as u32).sum::<u32>() as f32;
        // Yellow adds no blue to what is behind it, white as much as the rest.
        word.rgb = Some([255, 255, (sum(&blue) / sum(&ink).max(1.0) * 255.0).min(255.0) as u8]);
    }
    Some(out)
}

/// How much brighter each pixel is than what is behind strokes up to `2 * r`
/// wide: in red and green (white and yellow alike), and in blue.
fn strokes(crop: &Image, r: usize) -> (Vec<u8>, Vec<u8>) {
    let (w, h) = (crop.width as usize, crop.height as usize);
    // The least or the most of each pixel's neighbours along rows or columns.
    let run = |from: &[u8], down: bool, most: bool| {
        let (n, step) = if down { (h, w) } else { (w, 1) };
        let mut out = vec![0u8; from.len()];
        for (at, o) in out.iter_mut().enumerate() {
            let i = if down { at / w } else { at % w };
            let near = (i.saturating_sub(r)..=(i + r).min(n - 1)).map(|k| from[at + k * step - i * step]);
            *o = if most { near.max() } else { near.min() }.unwrap_or(0);
        }
        out
    };
    let lifted = |v: Vec<u8>| -> Vec<u8> {
        let behind = run(&run(&run(&run(&v, false, false), true, false), false, true), true, true);
        v.iter().zip(&behind).map(|(a, b)| a.saturating_sub(*b)).collect()
    };
    (lifted(crop.bgra.chunks_exact(4).map(|p| p[1].min(p[2])).collect()), lifted(crop.bgra.chunks_exact(4).map(|p| p[0]).collect()))
}

/// The strokes in black on white, each row as strong as the ones near it: a
/// faded line as black as a bright one.
fn black_on_white(crop: &Image, ink: &[u8]) -> Image {
    let (w, h) = (crop.width as usize, crop.height as usize);
    let near = h / 14;
    let tops: Vec<u8> = ink
        .chunks_exact(w)
        .map(|row| {
            let mut row = row.to_vec();
            row.sort_unstable();
            row[w * 97 / 100]
        })
        .collect();
    let mut out = Image { width: crop.width, height: crop.height, bgra: vec![255; crop.bgra.len()] };
    for y in 0..h {
        let top = tops[y.saturating_sub(near)..(y + near + 1).min(h)].iter().copied().max().unwrap_or(0).max(25) as f32;
        for x in 0..w {
            let on = (ink[y * w + x] as f32 / top).min(1.0);
            out.bgra[(y * w + x) * 4..][..3].fill(255 - (on * 255.0) as u8);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::OcrWord;

    const YELLOW: [u8; 3] = [240, 240, 20];
    const WHITE: [u8; 3] = [240, 240, 240];

    /// A line right-aligned at `edge`, its words read as `text`.
    fn line(text: &str, edge: f32, y: f32, rgb: [u8; 3]) -> OcrLine {
        let mut x = edge;
        let mut words: Vec<OcrWord> = text
            .split(' ')
            .rev()
            .map(|t| {
                let w = 0.005 * t.len() as f32;
                x -= w;
                let word = OcrWord { letters: None, again: false, icon: None, clear: None, text: t.into(), x, y, w, h: 0.014, rgb: Some(rgb) };
                x -= 0.003;
                word
            })
            .collect();
        words.reverse();
        OcrLine::from_words(words)
    }

    fn names(l: &[OcrLine]) -> Vec<String> {
        shown(l, &[]).into_iter().map(|s| s.line).collect()
    }

    #[test]
    fn only_a_known_line_in_its_place_and_colour_counts() {
        assert_eq!(names(&[line("ELIMINATION", EDGE, 0.708, YELLOW), line("DOUBLE ELIMINATION", EDGE, 0.737, WHITE)]), ["ELIMINATION", "DOUBLE ELIMINATION"]);
        assert_eq!(names(&[line("BUODY HOP", EDGE, 0.708, WHITE)]), ["BUDDY HOP"], "a letter misread");
        assert_eq!(names(&[line("CASHOUT STARTED", NAME_EDGE, 0.708, YELLOW)]), ["CASHOUT STARTED"], "its number still beside it");
        assert!(names(&[line("REVIVE", EDGE, 0.708, WHITE)]).is_empty(), "the marker over a teammate who is down");
        assert!(names(&[line("ELIMINATION", 0.52, 0.708, YELLOW)]).is_empty(), "somewhere else");
        assert!(names(&[line("ELIMINATION", EDGE, 0.667, YELLOW)]).is_empty(), "the title's place");
        assert!(names(&[line("BIG SURPRISE", EDGE, 0.708, WHITE), line("CANNED", EDGE, 0.737, WHITE)]).is_empty(), "never guessed");
    }

    #[test]
    fn the_strip_only_adds_what_the_popup_read_lacks() {
        let popup = [line("ELIMINATION", EDGE, 0.708, YELLOW)];
        let strip = [line("ELIMINATION", EDGE, 0.709, YELLOW), line("HEADSHOT", EDGE, 0.737, WHITE)];
        assert_eq!(shown(&popup, &strip).iter().map(|s| s.line.as_str()).collect::<Vec<_>>(), ["ELIMINATION", "HEADSHOT"]);
    }

    /// Bernal 2026-12-05 19:29, R1 2:02 (the real reads): the strip's box
    /// reached twice as high as the pop-up's, and one elimination was two.
    #[test]
    fn one_line_read_with_the_scene_above_it_is_still_one() {
        let at = |y: f32, h: f32| {
            let mut l = line("ELIMINATION", EDGE, y, YELLOW);
            l.words[0].h = h;
            [l]
        };
        assert_eq!(shown(&at(0.7083, 0.0136), &at(0.6943, 0.0284)).len(), 1);
        assert_eq!(shown(&at(0.7083, 0.0136), &at(0.7373, 0.0142)).len(), 2, "the next row's");
    }

    fn pic(t: i64, lines: &[(&'static str, f32)]) -> Signal {
        Signal::Awards { t, lines: lines.iter().map(|&(line, y)| Shown { line: line.into(), y }).collect() }
    }

    #[test]
    fn a_line_counts_once_while_it_slides_down() {
        let s = [
            pic(1_000, &[("ELIMINATION", 0.708)]),
            pic(2_000, &[("ELIMINATION", 0.708), ("HEADSHOT", 0.737), ("ELIMINATION", 0.766)]),
            pic(3_000, &[("HEADSHOT", 0.737)]),
            pic(9_000, &[("ELIMINATION", 0.708)]),
        ];
        let got: Vec<(i64, String, i64)> = settle(&s).into_iter().map(|a| (a.t_ms, a.line, a.popup_ms)).collect();
        let want = [(1_000, "ELIMINATION", 1_000), (2_000, "HEADSHOT", 1_000), (2_000, "ELIMINATION", 1_000), (9_000, "ELIMINATION", 9_000)];
        assert_eq!(got, want.map(|(t, l, p)| (t, l.to_string(), p)));
    }

    #[test]
    fn a_second_one_on_top_is_a_new_one() {
        let s = [pic(1_000, &[("ASSIST", 0.737)]), pic(2_000, &[("ASSIST", 0.708)])];
        assert_eq!(settle(&s).len(), 2);
    }

    /// Bernal 2026-12-22 21:22, round 2: a vault marker's distance read as
    /// one with the line.
    #[test]
    fn read_a_little_higher_or_moved_by_your_death_it_is_the_same_line() {
        let s = [pic(1_000, &[("VAULT OPENED", 0.708)]), pic(2_000, &[("VAULT OPENED", 0.694)]), pic(3_000, &[("VAULT OPENED", 0.688)])];
        assert_eq!(settle(&s).len(), 1);
    }

    #[test]
    fn what_a_line_pays_is_said_once() {
        let a = settle(&[pic(1, &[("DEFENSE", 0.708), ("FLOW STATE", 0.737)])]);
        assert_eq!((a[0].points, a[0].fans, a[1].points, a[1].fans), (Some(100), None, None, Some(40)));
        assert_eq!(serde_json::to_string(&a[0]).unwrap(), r#"{"t_ms":1,"line":"DEFENSE","points":100,"popup_ms":1}"#);
    }

    /// A faded yellow line on a grey wall comes out as black as a bright one.
    #[test]
    fn faded_strokes_are_brought_out_and_keep_their_colour() {
        let (w, h) = (60usize, 28usize);
        let mut crop = Image { width: w as u32, height: h as u32, bgra: [120u8, 120, 120, 255].repeat(w * h) };
        for y in 8..20 {
            for x in [20, 21, 30, 31] {
                crop.bgra[(y * w + x) * 4..][..3].copy_from_slice(&[110, 170, 170]);
            }
        }
        let (ink, blue) = strokes(&crop, STROKE);
        let at = 14 * w + 20;
        assert_eq!((ink[at], blue[at], ink[at + 5]), (50, 0, 0));
        let out = black_on_white(&crop, &ink);
        assert_eq!((out.bgra[at * 4], out.bgra[(at + 5) * 4]), (0, 255));
    }
}
