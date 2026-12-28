//! The picture code against the plain way of writing it, pixel for pixel:
//! what the text reader gets must not change by one pixel, or its reads do.

use super::*;
use crate::text::hsv;

/// The plain way: each pixel by itself, as the reading was tuned with.
mod plain {
    use super::*;

    pub fn hsv(c: [u8; 3]) -> (f32, f32, f32) {
        let [r, g, b] = c.map(|v| v as f32 / 255.0);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let d = max - min;
        let h = if d < 1e-6 {
            0.0
        } else if max == r {
            60.0 * (((g - b) / d).rem_euclid(6.0))
        } else if max == g {
            60.0 * ((b - r) / d + 2.0)
        } else {
            60.0 * ((r - g) / d + 4.0)
        };
        (h, if max < 1e-6 { 0.0 } else { d / max }, max)
    }

    pub fn white((_, s, v): (f32, f32, f32)) -> f32 {
        if s >= 0.2 { 0.0 } else { ((v - 0.82) / 0.06).clamp(0.0, 1.0) }
    }

    pub fn yellow((h, s, v): (f32, f32, f32)) -> f32 {
        if !(45.0..=65.0).contains(&h) { 0.0 } else { ((s - 0.6) / 0.15).clamp(0.0, 1.0) * ((v - 0.7) / 0.15).clamp(0.0, 1.0) }
    }

    pub fn score((h, s, v): (f32, f32, f32)) -> bool {
        (38.0..=70.0).contains(&h) && s > 0.45 && v > 0.43
    }

    pub fn team((h, s, v): (f32, f32, f32)) -> f32 {
        if !TEAM_HUES.iter().any(|(a, b)| h >= *a && h <= *b) { 0.0 } else { ((s - 0.5) / 0.12).clamp(0.0, 1.0) * ((v - 0.4) / 0.3).clamp(0.0, 1.0) }
    }

    pub fn crop(img: &Image, rect: [f32; 4], scale: f32) -> Image {
        let (fw, fh) = (img.width as f32, img.height as f32);
        let x0 = (rect[0] * fw).clamp(0.0, fw - 1.0) as u32;
        let y0 = (rect[1] * fh).clamp(0.0, fh - 1.0) as u32;
        let x1 = ((rect[0] + rect[2]) * fw).clamp(x0 as f32 + 1.0, fw) as u32;
        let y1 = ((rect[1] + rect[3]) * fh).clamp(y0 as f32 + 1.0, fh) as u32;
        let (cw, ch) = (x1 - x0, y1 - y0);
        let (ow, oh) = (((cw as f32 * scale).round() as u32).max(1), ((ch as f32 * scale).round() as u32).max(1));
        let inv = 1.0 / scale;
        let mut out = Vec::new();
        for oy in 0..oh {
            let sy = ((oy as f32 + 0.5) * inv - 0.5).max(0.0);
            let y_a = (sy as u32).min(ch - 1);
            let y_b = (y_a + 1).min(ch - 1);
            let fy = sy - y_a as f32;
            for ox in 0..ow {
                let sx = ((ox as f32 + 0.5) * inv - 0.5).max(0.0);
                let x_a = (sx as u32).min(cw - 1);
                let x_b = (x_a + 1).min(cw - 1);
                let fx = sx - x_a as f32;
                for c in 0..3 {
                    let p = |x: u32, y: u32| img.bgra[(((y0 + y) * img.width + x0 + x) * 4 + c) as usize] as f32;
                    let top = p(x_a, y_a) * (1.0 - fx) + p(x_b, y_a) * fx;
                    let bot = p(x_a, y_b) * (1.0 - fx) + p(x_b, y_b) * fx;
                    let v = top * (1.0 - fy) + bot * fy;
                    out.push(((v - 128.0) * 1.15 + 128.0).clamp(0.0, 255.0) as u8);
                }
                out.push(255);
            }
        }
        Image { width: ow, height: oh, bgra: out }
    }

    pub fn paste(dst: &mut Image, src: &Image, b: [f32; 4]) {
        let (dw, sw, sh) = (dst.width as usize, src.width as usize, src.height as usize);
        let (x0, y0, x1, y1) = crate::feedpics::pixels(b, dst.width, dst.height);
        let (bw, bh) = ((x1 - x0) as usize, (y1 - y0) as usize);
        for y in 0..bh {
            let fy = ((y as f32 + 0.5) * sh as f32 / bh as f32 - 0.5).clamp(0.0, (sh - 1) as f32);
            let (ya, wy) = (fy.floor() as usize, fy.fract());
            let yb = (ya + 1).min(sh - 1);
            for x in 0..bw {
                let fx = ((x as f32 + 0.5) * sw as f32 / bw as f32 - 0.5).clamp(0.0, (sw - 1) as f32);
                let (xa, wx) = (fx.floor() as usize, fx.fract());
                let xb = (xa + 1).min(sw - 1);
                for c in 0..4 {
                    let p = |xx: usize, yy: usize| src.bgra[(yy * sw + xx) * 4 + c] as f32;
                    let v = p(xa, ya) * (1.0 - wx) * (1.0 - wy) + p(xb, ya) * wx * (1.0 - wy) + p(xa, yb) * (1.0 - wx) * wy + p(xb, yb) * wx * wy;
                    dst.bgra[((y0 as usize + y) * dw + x0 as usize + x) * 4 + c] = v.round() as u8;
                }
            }
        }
    }

    /// `f`'s ink over the faded crop, the boxes blanked.
    pub fn over_faded(crop: &Image, f: fn((f32, f32, f32)) -> f32, boxes: &[(usize, usize, usize, usize)]) -> Image {
        let mut out = crop.clone();
        for (i, (p, o)) in out.bgra.chunks_exact_mut(4).zip(crop.bgra.chunks_exact(4)).enumerate() {
            let (x, y) = (i % crop.width as usize, i / crop.width as usize);
            let ink = 255 - (f(hsv([o[2], o[1], o[0]])) * 255.0) as u8;
            let g = (o[0] as u32 + o[1] as u32 + o[2] as u32) / 3;
            let blank = boxes.iter().any(|&(x0, y0, x1, y1)| (x0..=x1).contains(&x) && (y0..=y1).contains(&y));
            p[..3].fill(if blank { 255 } else { (ink as u32).min(200 + g * 55 / 255) as u8 });
        }
        out
    }

    pub fn padded(img: &Image, pad: u32) -> Image {
        let (ow, oh) = (img.width + 2 * pad, img.height + 2 * pad);
        let mut out = Vec::new();
        for y in 0..oh {
            for x in 0..ow {
                let inside = (pad..pad + img.width).contains(&x) && (pad..pad + img.height).contains(&y);
                let i = if inside { (((y - pad) * img.width + x - pad) * 4) as usize } else { 0 };
                out.extend_from_slice(&[img.bgra[i], img.bgra[i + 1], img.bgra[i + 2], if inside { img.bgra[i + 3] } else { 255 }]);
            }
        }
        Image { width: ow, height: oh, bgra: out }
    }

    pub fn upright(crop: &Image, (top, tall): (usize, usize), smooth: bool) -> Image {
        let (w, h) = (crop.width as usize, crop.height as usize);
        let mid = top as f32 + (tall - 1) as f32 / 2.0;
        let reach = 1.1 * tall as f32;
        let mut out = crop.clone();
        for y in (mid - reach).max(0.0) as usize..((mid + reach).round() as usize).min(h) {
            let by = POPUP_TITLE_SLANT * (mid - y as f32);
            let whole = if smooth { by.floor() } else { by.round() };
            let part = if smooth { by - whole } else { 0.0 };
            for x in 0..w {
                let at = |k: isize| (y * w + (x as isize + whole as isize + k).clamp(0, w as isize - 1) as usize) * 4;
                for c in 0..4 {
                    out.bgra[(y * w + x) * 4 + c] = (crop.bgra[at(0) + c] as f32 * (1.0 - part) + crop.bgra[at(1) + c] as f32 * part).round() as u8;
                }
            }
        }
        out
    }

    pub fn title_rows(crop: &Image) -> Vec<[usize; 2]> {
        let w = crop.width as usize;
        let on = |f: fn((f32, f32, f32)) -> f32, i: usize| f(hsv([crop.bgra[i + 2], crop.bgra[i + 1], crop.bgra[i]])) > 0.5;
        (0..crop.height as usize).map(|y| [white as fn(_) -> _, team].map(|f| (w / 5..w * 4 / 5).filter(|x| on(f, (y * w + x) * 4)).count())).collect()
    }

    pub fn score_line(crop: &Image, title_top: usize) -> bool {
        let (w, h) = (crop.width as usize, crop.height as usize);
        let rows = |f: f32| (f * h as f32).round() as usize;
        let (tall, slack) = (rows(POPUP_SCORE_H), rows(3.0 / 151.0));
        let ink = |a: usize, b: usize, x0: usize, x1: usize| {
            let b = b.min(h);
            let yellow = |i: usize| score(hsv([crop.bgra[i + 2], crop.bgra[i + 1], crop.bgra[i]]));
            let on = (a.min(b)..b).map(|y| (x0..x1).filter(|x| yellow((y * w + x) * 4)).count()).sum::<usize>();
            on as f32 / (b - a.min(b)).max(1) as f32 / w as f32
        };
        let at = title_top + rows(POPUP_SCORE_DY);
        (at.saturating_sub(slack)..=at + slack).any(|y| {
            [(w / 5, w / 2), (w / 2, w * 4 / 5)].iter().all(|&(x0, x1)| {
                let around = ink(y.saturating_sub(slack + 1), y - 1, x0, x1).max(ink(y + tall + 1, y + tall + 1 + slack, x0, x1));
                ink(y, y + tall, x0, x1) - around >= POPUP_SCORE_INK
            })
        })
    }
}

/// Every colour there is.
#[test]
fn colours_are_told_as_before() {
    for n in 0..1u32 << 24 {
        let [r, g, b, _] = n.to_le_bytes();
        let c = [r, g, b];
        let p = plain::hsv(c);
        let q = hsv(c);
        assert!(q.0.to_bits() == p.0.to_bits() && (q.1, q.2) == (p.1, p.2), "{c:?}");
        assert!((popup_white(c), popup_yellow(c), team_ink(c), is_score_yellow(c)) == (plain::white(p), plain::yellow(p), plain::team(p), plain::score(p)), "{c:?}");
        let four = [b, g, r, 255].repeat(4);
        for colour in [WHITE, YELLOW, TEAM] {
            assert!((colour.of)(c) == 0.0 || (colour.may)(four.as_slice().try_into().unwrap()) == 15, "{c:?}");
        }
    }
}

/// A layer goes unread only where it has too little ink for a word: a dash of 16 pixels
/// anywhere, and it is read.
#[test]
fn a_layer_is_read_when_its_colour_shows() {
    let mut band = Image { width: 1152, height: 227, bgra: [60, 90, 70, 255].repeat(1152 * 227) };
    let all = |band: &Image| [WHITE, YELLOW, TEAM].map(|c| holds_a_word(&band.ink_of(c), 0..227));
    assert_eq!(all(&band), [false; 3]);
    let end = band.bgra.len();
    for (c, want) in [([255, 255, 255], [true, false, false]), ([250, 215, 40], [false, true, false]), ([5, 125, 172], [false, false, true])] {
        band.bgra[end - 15 * 4..].as_chunks_mut::<4>().0.fill([c[2], c[1], c[0], 255]);
        assert_eq!(all(&band), [false; 3], "15 pixels of {c:?}");
        band.bgra[end - 16 * 4..].as_chunks_mut::<4>().0.fill([c[2], c[1], c[0], 255]);
        assert_eq!(all(&band), want, "{c:?}");
        band.bgra[end - 16 * 4..].as_chunks_mut::<4>().0.fill([60, 90, 70, 255]);
    }
}

fn same(a: &Image, b: &Image, what: &str) {
    assert_eq!((a.width, a.height), (b.width, b.height), "{what}: size");
    let differ = a.bgra.iter().zip(&b.bgra).filter(|(x, y)| x != y).count();
    assert_eq!(differ, 0, "{what}: values that differ");
}

/// All that is made of a frame, both ways.
fn check(frame: &Image, name: &str) {
    let regions = &crate::hud::HudProfile::default_profile().def.regions;
    for (region, r) in regions {
        same(&frame.crop_scaled(r.rect, r.scale), &plain::crop(frame, r.rect, r.scale), &format!("{name}: {region}"));
    }
    let r = &regions["killfeed"];
    let feed = FeedCrop::new(frame, r.rect, r.scale);
    same(&ink_over_faded(&feed.crop, &feed.ink, &feed.boxes), &plain::over_faded(&feed.crop, plain::team, &feed.boxes), &format!("{name}: kill feed for the reader"));
    let band = popup_crop(frame, 1.5);
    let boxes = tag_boxes(&band.team_ink());
    for (layer, (f, boxes)) in popup_layer_images(&band).iter().zip([(plain::white as fn(_) -> _, &[][..]), (plain::yellow, &[]), (plain::team, &boxes)]) {
        same(layer, &plain::over_faded(&band, f, boxes), &format!("{name}: pop-up layer"));
    }
    for title in [popup_title_rows(&band), (0, 33), (band.height as usize - 33, 33)] {
        for smooth in [false, true] {
            same(&upright_title(&band, title, smooth), &plain::upright(&band, title, smooth), &format!("{name}: title at {title:?} upright"));
        }
    }
    for i in [&band, &feed.ink] {
        same(&i.padded(16), &plain::padded(i, 16), &format!("{name}: with a border"));
    }
    let rows: Vec<_> = row_ink(&band, WHITE).into_iter().zip(row_ink(&band, TEAM)).map(|(a, b)| [a as usize, b as usize]).collect();
    assert_eq!(rows, plain::title_rows(&band), "{name}: ink of the title's rows");
    for title in 0..band.height as usize {
        // Rows it could never be at made the plain way count below zero.
        if title + (POPUP_SCORE_DY * band.height as f32) as usize > 10 {
            assert_eq!(popup_score_line(&band, title), plain::score_line(&band, title), "{name}: score line under {title}");
        }
    }
}

/// `frame` with a sharp picture pasted in, both ways.
fn pasted(frame: &Image, pic: &Image, b: [f32; 4], name: &str) -> Image {
    let (mut a, mut p) = (frame.clone(), frame.clone());
    crate::feedpics::paste(&mut a.bgra, a.width as usize, a.height as usize, &pic.bgra, pic.width as usize, pic.height as usize, b);
    plain::paste(&mut p, pic, b);
    same(&a, &p, &format!("{name}: pasted"));
    a
}

fn pictures(dir: &std::path::Path) -> Vec<(String, Image)> {
    let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "jpg" || x == "png")).collect();
    files.sort();
    files.iter().map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), Image::load(p).unwrap())).collect()
}

/// Real pictures: whole frames (in a match, dead, the loading and results
/// screens, the board) as large as footage, and the sharp ones over them.
#[test]
fn pictures_are_made_pixel_for_pixel_as_before() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let frames: Vec<_> = pictures(&dir.join("pixel")).into_iter().map(|(n, f)| (n, f.resample([0.0, 0.0, 1.0, 1.0], REF_W, REF_H, false))).collect();
    for (name, f) in frames.iter().step_by(4) {
        check(f, name);
    }
    for (kind, b) in [("killfeed", crate::feedpics::KILLFEED_BOX), ("popups", crate::feedpics::POPUP_BOX)] {
        for (i, (name, pic)) in pictures(&dir.join(kind)).into_iter().enumerate() {
            let f = pasted(&frames[i % frames.len()].1, &pic, b, &name);
            if i % 4 == 0 {
                check(&f, &name);
            }
        }
    }
}

/// The same over a game's own pictures, spread over the whole of it:
/// FR_TEST_ROOT=<recordings folder> cargo test -- --ignored games_own
#[test]
#[ignore]
fn a_games_own_pictures_are_made_as_before() {
    let root = std::path::PathBuf::from(std::env::var("FR_TEST_ROOT").unwrap());
    let mut videos: Vec<_> = std::fs::read_dir(root.join("chunks")).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "mp4")).collect();
    videos.sort();
    let feed = crate::feedpics::list(&root.join("feed"), i64::MIN, i64::MAX);
    let mut n = 0;
    for (v, path) in videos.iter().enumerate() {
        let Ok(stills) = crate::align::stills_at(path, &[7_000 + v as i64 % 50 * 1_000, 65_000]) else { continue };
        for (k, (_, s)) in stills.iter().enumerate() {
            let mut frame = Image { width: s.w as u32, height: s.h as u32, bgra: s.bgra.clone() };
            check(&frame, &format!("{} still {k}", path.display()));
            for (_, kind, p) in feed.iter().skip((n * 97) % feed.len()).take(2) {
                let b = if *kind == 'k' { crate::feedpics::KILLFEED_BOX } else { crate::feedpics::POPUP_BOX };
                frame = pasted(&frame, &Image::load(p).unwrap(), b, &p.display().to_string());
            }
            check(&frame, &format!("{} still {k} with sharp pictures", path.display()));
            n += 1;
        }
    }
    println!("{n} frames, each as it is and with sharp pictures over it");
    assert!(n > 0);
}
