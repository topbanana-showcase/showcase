//! PaddleOCR trial (feature "paddle"): PaddlePaddle's English line reader
//! (PP-OCRv5 mobile, `en_PP-OCRv5_mobile_rec_onnx`) run on the ONNX runtime
//! Windows ships in System32. It reads one line of text per call and finds
//! no text itself, so `Reader::recognize` finds the lines first: dark ink
//! on a grey ink image, HUD text colours (white, yellow, team) on a colour
//! crop. Words come back like Windows OCR's, with boxes from the reader's
//! own letter positions. After-game only, one thread.

use anyhow::{Context, Result, anyhow};
use std::path::Path;

use crate::ocr::Image;
use crate::types::{LetterStep, Letters, OcrLine, OcrWord};

/// A read letter: its text, its middle (pixels), its probability, its step.
pub type Letter = (String, f32, f32, usize);

/// The reader's input height.
const H: usize = 48;

pub struct Reader {
    session: ort::Session,
    /// Letters by class: 0 is "blank", the last is a space.
    chars: Vec<String>,
    /// PaddleOCR's own text finder (PP-OCRv5 mobile det), if loaded: lines
    /// come from it instead of `text_lines`, as PaddleOCR is designed to run.
    det: Option<ort::Session>,
}

impl Reader {
    /// `dir` holds `inference.onnx` and `inference.yml` (its letter list).
    pub fn new(dir: &Path) -> Result<Self> {
        let dll = std::env::var("FR_ORT_DLL").unwrap_or_else(|_| "C:/Windows/System32/onnxruntime.dll".into());
        ort::init_from(dll).commit().map_err(|e| anyhow!("ONNX runtime: {e}"))?;
        let threads = std::env::var("FR_PADDLE_THREADS").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
        let session = ort::Session::builder()
            .and_then(|b| b.with_intra_threads(threads))
            .and_then(|b| b.with_inter_threads(1))
            .and_then(|b| b.commit_from_file(dir.join("inference.onnx")))
            .map_err(|e| anyhow!("PaddleOCR model: {e}"))?;
        let yml = std::fs::read_to_string(dir.join("inference.yml")).context("inference.yml")?;
        let mut chars = vec![String::new()];
        let mut on = false;
        for l in yml.lines() {
            if l.trim_end() == "  character_dict:" {
                on = true;
                continue;
            }
            if !on {
                continue;
            }
            let Some(v) = l.strip_prefix("  - ") else { break };
            let v = if v.len() >= 2 && v.starts_with('\'') && v.ends_with('\'') {
                v[1..v.len() - 1].replace("''", "'")
            } else if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
                v[1..v.len() - 1].replace("\\\\", "\\").replace("\\\"", "\"")
            } else {
                v.to_string()
            };
            chars.push(v);
        }
        chars.push(" ".into());
        Ok(Self { session, chars, det: None })
    }

    /// Find text with PaddleOCR's own finder (`dir` holds its
    /// `inference.onnx`) instead of `text_lines`.
    pub fn with_finder(mut self, dir: &Path) -> Result<Self> {
        let threads = std::env::var("FR_PADDLE_THREADS").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
        self.det = Some(
            ort::Session::builder()
                .and_then(|b| b.with_intra_threads(threads))
                .and_then(|b| b.with_inter_threads(1))
                .and_then(|b| b.commit_from_file(dir.join("inference.onnx")))
                .map_err(|e| anyhow!("PaddleOCR finder model: {e}"))?,
        );
        Ok(self)
    }

    /// Text boxes (x0, y0, x1, y1) in pixels of `img`, as PaddleOCR's
    /// DBPostProcess finds them: the picture resized so its long side is
    /// 960 (FR_DET_LONG) or by FR_DET_SCALE, sides multiples of 32, BGR
    /// normalised with ImageNet's mean and spread; the text-probability map
    /// over 0.3 in pieces, a piece kept if its mean is 0.6+, grown by
    /// area x 1.5 / perimeter ("unclip").
    fn find_text(&self, det: &ort::Session, img: &Image) -> Result<Vec<(usize, usize, usize, usize)>> {
        let (w, h) = (img.width as usize, img.height as usize);
        let env = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<f32>().ok());
        let r = env("FR_DET_SCALE").unwrap_or_else(|| env("FR_DET_LONG").unwrap_or(960.0) / w.max(h) as f32);
        let rw = (((w as f32 * r) / 32.0).ceil() as usize).max(1) * 32;
        let rh = (((h as f32 * r) / 32.0).ceil() as usize).max(1) * 32;
        let mean = [0.485f32, 0.456, 0.406];
        let std = [0.229f32, 0.224, 0.225];
        let mut x = ndarray::Array4::<f32>::zeros((1, 3, rh, rw));
        for y in 0..rh {
            let fy = ((y as f32 + 0.5) * h as f32 / rh as f32 - 0.5).clamp(0.0, h as f32 - 1.0);
            for xx in 0..rw {
                let fx = ((xx as f32 + 0.5) * w as f32 / rw as f32 - 0.5).clamp(0.0, w as f32 - 1.0);
                let (xa, ya) = (fx.floor() as usize, fy.floor() as usize);
                let (xb, yb) = ((xa + 1).min(w - 1), (ya + 1).min(h - 1));
                let (tx, ty) = (fx - xa as f32, fy - ya as f32);
                for c in 0..3 {
                    // bgra is BGR order, as PaddleOCR decodes.
                    let p = |a: usize, b: usize| img.bgra[(b * w + a) * 4 + c] as f32;
                    let v = (p(xa, ya) * (1.0 - tx) + p(xb, ya) * tx) * (1.0 - ty) + (p(xa, yb) * (1.0 - tx) + p(xb, yb) * tx) * ty;
                    x[[0, c, y, xx]] = (v / 255.0 - mean[c]) / std[c];
                }
            }
        }
        let out = det.run(ort::inputs!["x" => x.view()].map_err(|e| anyhow!("{e}"))?).map_err(|e| anyhow!("PaddleOCR finder: {e}"))?;
        let m = out[0].try_extract_tensor::<f32>().map_err(|e| anyhow!("{e}"))?;
        let at = |i: usize| m[[0, 0, i / rw, i % rw]];
        let on: Vec<bool> = (0..rh * rw).map(|i| at(i) > 0.3).collect();
        let (label, pieces) = crate::ocr::ink_pieces(&on, rw, rh);
        let mut sums = vec![(0f32, 0usize); pieces.len()];
        for (i, &l) in label.iter().enumerate() {
            if l > 0 {
                let s = &mut sums[l as usize - 1];
                (s.0, s.1) = (s.0 + at(i), s.1 + 1);
            }
        }
        let (fx, fy) = (w as f32 / rw as f32, h as f32 / rh as f32);
        let mut boxes = Vec::new();
        for (k, &(x0, y0, x1, y1)) in pieces.iter().enumerate() {
            let (sum, n) = sums[k];
            if sum / (n as f32) < 0.6 || x1 - x0 < 2 || y1 - y0 < 2 {
                continue;
            }
            let (bw, bh) = ((x1 - x0 + 1) as f32, (y1 - y0 + 1) as f32);
            let d = bw * bh * 1.5 / (2.0 * (bw + bh));
            let a0 = ((x0 as f32 - d) * fx).max(0.0) as usize;
            let b0 = ((y0 as f32 - d) * fy).max(0.0) as usize;
            let a1 = (((x1 as f32 + 1.0 + d) * fx) as usize).min(w);
            let b1 = (((y1 as f32 + 1.0 + d) * fy) as usize).min(h);
            if a1 > a0 + 1 && b1 > b0 + 1 {
                boxes.push((a0, b0, a1, b1));
            }
        }
        Ok(boxes)
    }

    /// One line image read: its text (each letter's middle in pixels of
    /// `img`, its probability and its step), and every step's letter
    /// likelihoods.
    pub fn read_line(&self, img: &Image, x0: usize, y0: usize, x1: usize, y1: usize) -> Result<(Vec<Letter>, Vec<LetterStep>)> {
        let (sw, sh) = ((x1 - x0) as f32, (y1 - y0) as f32);
        let w = ((sw * H as f32 / sh).round() as usize).clamp(16, 3200);
        let mut input = ndarray::Array4::<f32>::zeros((1, 3, H, w));
        let iw = img.width as usize;
        for y in 0..H {
            let fy = (y0 as f32 + (y as f32 + 0.5) * sh / H as f32 - 0.5).clamp(0.0, img.height as f32 - 1.0);
            for x in 0..w {
                let fx = (x0 as f32 + (x as f32 + 0.5) * sw / w as f32 - 0.5).clamp(0.0, img.width as f32 - 1.0);
                // Bilinear.
                let (xa, ya) = (fx.floor() as usize, fy.floor() as usize);
                let (xb, yb) = ((xa + 1).min(iw - 1), (ya + 1).min(img.height as usize - 1));
                let (tx, ty) = (fx - xa as f32, fy - ya as f32);
                for c in 0..3 {
                    let p = |xx: usize, yy: usize| img.bgra[(yy * iw + xx) * 4 + c] as f32;
                    let v = (p(xa, ya) * (1.0 - tx) + p(xb, ya) * tx) * (1.0 - ty) + (p(xa, yb) * (1.0 - tx) + p(xb, yb) * tx) * ty;
                    input[[0, c, y, x]] = (v / 255.0 - 0.5) / 0.5;
                }
            }
        }
        let out = self.session.run(ort::inputs!["x" => input.view()].map_err(|e| anyhow!("{e}"))?).map_err(|e| anyhow!("PaddleOCR run: {e}"))?;
        let probs = out[0].try_extract_tensor::<f32>().map_err(|e| anyhow!("{e}"))?;
        let shape = probs.shape().to_vec();
        let (t, k) = (shape[1], shape[2]);
        let step = sw / t as f32;
        let mut letters = Vec::new();
        let mut steps = Vec::with_capacity(t);
        let mut prev = 0usize;
        for i in 0..t {
            let (mut best, mut bp) = (0usize, f32::MIN);
            // Letter likelihoods: punctuation and spaces count as blank,
            // upper and lower case as one.
            let mut blank = 0f32;
            let mut alnum: Vec<(char, f32)> = Vec::new();
            for c in 0..k {
                let p = probs[[0, i, c]];
                if p > bp {
                    (best, bp) = (c, p);
                }
                let ch = self.chars.get(c).and_then(|s| s.chars().next()).filter(|ch| ch.is_alphanumeric());
                match ch {
                    Some(ch) => {
                        let ch = ch.to_uppercase().next().unwrap_or(ch);
                        match alnum.iter_mut().find(|(a, _)| *a == ch) {
                            Some(e) => e.1 += p,
                            None => alnum.push((ch, p)),
                        }
                    }
                    None => blank += p,
                }
            }
            alnum.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
            alnum.truncate(8);
            steps.push(LetterStep { blank: blank.max(1e-12).ln(), top: alnum.into_iter().map(|(c, p)| (c, p.max(1e-12).ln())).collect() });
            if best != 0 && best != prev && best < self.chars.len() {
                letters.push((self.chars[best].clone(), x0 as f32 + (i as f32 + 0.5) * step, bp, i));
            }
            prev = best;
        }
        Ok((letters, steps))
    }

    /// Like `Ocr::recognize`: the lines of `img` (a crop of the full frame
    /// at `rect`, scaled by `scale`), in fractions of the full frame.
    pub fn recognize(&self, img: &Image, rect: [f32; 4], scale: f32, full_w: u32, full_h: u32) -> Result<Vec<OcrLine>> {
        let (fw, fh) = (full_w as f32, full_h as f32);
        let (ox, oy) = (rect[0] * fw, rect[1] * fh);
        let mut out: Vec<(f32, f32, Vec<OcrWord>)> = Vec::new();
        // As designed, PaddleOCR drops a whole line under 0.5 (drop_score);
        // with our own line finder, each word under 0.5 is dropped.
        let (lines, word_min) = match &self.det {
            Some(det) => (self.find_text(det, img)?, 0.0),
            None => (text_lines(img), 0.5),
        };
        for (x0, y0, x1, y1) in lines {
            let (letters, steps) = self.read_line(img, x0, y0, x1, y1)?;
            if std::env::var("FR_PADDLE_DEBUG").is_ok() {
                eprintln!("paddle line {x0},{y0}-{x1},{y1}: {:?}", letters.iter().map(|l| format!("{}{}", l.0, if l.2 < 0.5 { "?" } else { "" })).collect::<String>());
            }
            let line_conf = letters.iter().map(|l| l.2).sum::<f32>() / letters.len().max(1) as f32;
            if self.det.is_some() && line_conf < 0.5 {
                continue;
            }
            // Letters into words at spaces; a word's box spans its letters
            // (half a letter's width either side).
            let half = 0.3 * (y1 - y0) as f32;
            let mut words = Vec::new();
            let mut cur: Vec<&Letter> = Vec::new();
            // A word's steps: from just after the space before it to just
            // before the space after it.
            let mut flush = |cur: &mut Vec<&Letter>, from: usize, to: usize| {
                if cur.is_empty() {
                    return;
                }
                let conf = cur.iter().map(|l| l.2).sum::<f32>() / cur.len() as f32;
                if conf >= word_min {
                    let a = (cur[0].1 - half).max(x0 as f32);
                    let b = (cur[cur.len() - 1].1 + half).min(x1 as f32);
                    let (bx, by, bw, bh) = (a, y0 as f32, b - a, (y1 - y0) as f32);
                    words.push(OcrWord {
                        text: cur.iter().map(|l| l.0.as_str()).collect(),
                        x: (ox + bx / scale) / fw,
                        y: (oy + by / scale) / fh,
                        w: (bw / scale) / fw,
                        h: (bh / scale) / fh,
                        rgb: crate::ocr::word_colour(img, bx, by, bw, bh),
                        clear: None,
                        icon: None,
                        again: false,
                        letters: {
                            if std::env::var("FR_CTC_DEBUG").is_ok() {
                                let g: String = steps[from..to].iter().map(|s| s.top.first().filter(|t| t.1 > s.blank).map_or('-', |t| t.0)).collect();
                                eprintln!("word {:?} steps {from}..{to}: {g}", cur.iter().map(|l| l.0.as_str()).collect::<String>());
                            }
                            Some(std::sync::Arc::new(Letters { steps: steps[from..to].to_vec() }))
                        },
                    });
                }
                cur.clear();
            };
            let mut from = 0;
            for l in &letters {
                if l.0 == " " {
                    flush(&mut cur, from, l.3);
                    from = l.3 + 1;
                } else {
                    cur.push(l);
                }
            }
            flush(&mut cur, from, steps.len());
            if !words.is_empty() {
                out.push(((y0 + y1) as f32 / 2.0, (y1 - y0) as f32, words));
            }
        }
        // Pieces of one row (a kill-feed row's two names) are one line, as
        // Windows OCR gives them.
        out.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        let mut rows: Vec<(f32, f32, Vec<OcrWord>)> = Vec::new();
        for (cy, lh, ws) in out {
            match rows.last_mut() {
                Some(r) if (r.0 - cy).abs() < 0.3 * r.1.min(lh) => r.2.extend(ws),
                _ => rows.push((cy, lh, ws)),
            }
        }
        Ok(rows
            .into_iter()
            .map(|(_, _, mut ws)| {
                ws.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap());
                OcrLine::from_words(ws)
            })
            .collect())
    }
}

/// Text pixels: dark ink on a grey ink image (every pixel grey), HUD text
/// colours on a colour crop.
fn text_mask(img: &Image) -> Vec<bool> {
    let grey = img.bgra.chunks_exact(4).all(|p| p[0] == p[1] && p[1] == p[2]);
    img.bgra.chunks_exact(4).map(|p| if grey { p[0] < 128 } else { crate::ocr::is_hud_text([p[2], p[1], p[0]]) }).collect()
}

/// Text lines as pixel boxes (x0, y0, x1, y1): letter-sized pieces of text
/// pixels joined with neighbours of a like height at a like height. Bands
/// of rows were not enough: junk ink running top to bottom (an explosion,
/// a wall in a team colour) made the whole picture one band.
pub fn text_lines(img: &Image) -> Vec<(usize, usize, usize, usize)> {
    let (w, h) = (img.width as usize, img.height as usize);
    let on = text_mask(img);
    let (_, mut pieces) = crate::ocr::ink_pieces(&on, w, h);
    // Specks are no letters; neither is anything taller than a third of
    // the picture.
    pieces.retain(|&(x0, y0, x1, y1)| (x1 - x0 + 1) * (y1 - y0 + 1) >= 12 && y1 - y0 + 1 <= (h / 3).max(12));
    pieces.sort_by_key(|p| p.0);
    // Lines: (x0, y0, x1, y1, letter height).
    let mut lines: Vec<(usize, usize, usize, usize, usize)> = Vec::new();
    for (x0, y0, x1, y1) in pieces {
        let ph = y1 - y0 + 1;
        let cy = (y0 + y1) as f32 / 2.0;
        let fit = lines.iter().position(|&(lx0, ly0, lx1, ly1, lh)| {
            let lcy = (ly0 + ly1) as f32 / 2.0;
            let _ = lx0;
            let near = x0 as f32 <= lx1 as f32 + 1.2 * lh as f32;
            // A letter: like height, like middle. A small mark (dot, dash,
            // "+") only inside the line's rows.
            let letter = (ph as f32) >= 0.6 * lh as f32 && (ph as f32) <= 1.6 * lh as f32 && (cy - lcy).abs() <= 0.35 * lh as f32;
            let mark = ph < lh && y0 + 1 >= ly0 && y1 <= ly1 + 1;
            near && (letter || mark)
        });
        match fit {
            Some(i) => {
                let l = &mut lines[i];
                (l.0, l.1, l.2, l.3) = (l.0.min(x0), l.1.min(y0), l.2.max(x1), l.3.max(y1));
                l.4 = l.4.max(ph.min(l.4 * 3 / 2));
            }
            None => lines.push((x0, y0, x1, y1, ph)),
        }
    }
    lines
        .into_iter()
        .filter(|&(x0, _, x1, _, lh)| lh >= 8 && x1 - x0 + 1 >= lh / 2)
        .map(|(x0, y0, x1, y1, lh)| {
            let pad = lh / 4 + 2;
            (x0.saturating_sub(pad), y0.saturating_sub(pad), (x1 + 1 + pad).min(w), (y1 + 1 + pad).min(h))
        })
        .collect()
}
