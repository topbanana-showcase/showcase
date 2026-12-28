//! Sharp pictures of the kill feed and the centre "ELIMINATED" pop-up, taken
//! once a second during a round straight from the captured frame (a copy of
//! two small boxes, no reading), so the after-game read sees them as sharp as
//! the screen was instead of through the video's compression. Read once,
//! then deleted.

use std::path::{Path, PathBuf};

/// The boxes, as fractions of the reference layout: [x0, y0, x1, y1]. Where
/// they are on a frame: `place`.
/// The kill feed: the "killfeed" reading region (top right).
pub const KILLFEED_BOX: [f32; 4] = [0.62, 0.014, 1.0, 0.17];
/// The "ELIMINATED <name>" pop-up band, below the crosshair.
pub const POPUP_BOX: [f32; 4] = [0.3, 0.62, 0.7, 0.76];

/// File-name letters of the two boxes.
pub const KINDS: [(char, [f32; 4]); 2] = [('k', KILLFEED_BOX), ('c', POPUP_BOX)];

/// Where the box of `kind` is on a `w` x `h` frame of this layout, in
/// fractions: what's cut there live is pasted back there after the game. (On a
/// 16:9 frame at the normal HUD size, the box itself.)
pub fn place(kind: char, l: &crate::layout::HudLayout, w: u32, h: u32) -> [f32; 4] {
    let (b, region) = if kind == 'k' { (KILLFEED_BOX, "killfeed") } else { (POPUP_BOX, "center") };
    crate::layout::on_frame(l, w, h).edges(b, crate::ocr::hud_anchor(region))
}

/// What to cut out of a `w` x `h` frame for the picture of `kind`, and the box it is
/// a picture of (`place`). With a slanted HUD the feed's lines hang lower towards the
/// middle: more is cut out, and made straight before it is written
/// (`layout::straight`), so the files are as large as ever and read as any other.
pub fn cut(kind: char, l: &crate::layout::HudLayout, w: u32, h: u32) -> [(u32, u32, u32, u32); 2] {
    let b = place(kind, l, w, h);
    [if kind == 'k' { l.drawn_box(b) } else { b }, b].map(|b| pixels(b, w, h))
}

/// A picture this close in time stands in for the video frame.
pub const MATCH_MS: i64 = 500;

/// A box in pixels of a w x h frame: (x0, y0, x1, y1), never empty.
pub fn pixels(b: [f32; 4], w: u32, h: u32) -> (u32, u32, u32, u32) {
    let px = |f: f32, n: u32| ((f * n as f32).round() as u32).min(n);
    let (x0, y0) = (px(b[0], w), px(b[1], h));
    (x0.min(w.saturating_sub(1)), y0.min(h.saturating_sub(1)), px(b[2], w).max(x0 + 1).min(w), px(b[3], h).max(y0 + 1).min(h))
}

pub fn file_name(t_ms: i64, kind: char) -> String {
    format!("{t_ms}_{kind}.jpg")
}

/// The pictures in `dir` taken in [from, to]: (time, kind, path), oldest first.
pub fn list(dir: &Path, from: i64, to: i64) -> Vec<(i64, char, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<(i64, char, PathBuf)> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jpg"))
        .filter_map(|p| {
            let stem = p.file_stem()?.to_str()?.to_string();
            let (t, k) = stem.split_once('_')?;
            let k = k.chars().next().filter(|c| KINDS.iter().any(|(x, _)| x == c))?;
            Some((t.parse::<i64>().ok()?, k, p))
        })
        .filter(|(t, ..)| (from..=to).contains(t))
        .collect();
    out.sort();
    out
}

/// For a frame at `t`: the nearest picture of each kind within MATCH_MS.
pub fn for_time(pics: &[(i64, char, PathBuf)], t: i64) -> Vec<(char, PathBuf)> {
    KINDS
        .iter()
        .filter_map(|(k, _)| pics.iter().filter(|(pt, pk, _)| pk == k && (pt - t).abs() <= MATCH_MS).min_by_key(|(pt, ..)| (pt - t).abs()).map(|(_, k, p)| (*k, p.clone())))
        .collect()
}

/// Pastes `src` (sw x sh, BGRA) into box `b` of `dst` (dw x dh, BGRA),
/// scaled to fit (bilinear).
pub fn paste(dst: &mut [u8], dw: usize, dh: usize, src: &[u8], sw: usize, sh: usize, b: [f32; 4]) {
    if sw == 0 || sh == 0 || src.len() < sw * sh * 4 || dst.len() < dw * dh * 4 {
        return;
    }
    let (x0, y0, x1, y1) = pixels(b, dw as u32, dh as u32);
    let (bw, bh) = ((x1 - x0) as usize, (y1 - y0) as usize);
    // The two source pixels a pixel lies between, and how far on.
    let between = |i: usize, n: usize, of: usize| {
        let f = ((i as f32 + 0.5) * of as f32 / n as f32 - 0.5).clamp(0.0, (of - 1) as f32);
        (f as usize, (f as usize + 1).min(of - 1), f.fract())
    };
    let cols: Vec<_> = (0..bw).map(|x| between(x, bw, sw)).collect();
    // The left and right pixel's part of a source row, at the box's width.
    let parts = |y: usize, to: &mut Vec<[f32; 8]>| {
        let row = &src[y * sw * 4..][..sw * 4];
        to.clear();
        to.extend(cols.iter().map(|&(a, b, w)| std::array::from_fn(|c| if c < 4 { row[a * 4 + c] as f32 * (1.0 - w) } else { row[b * 4 + c - 4] as f32 * w })));
    };
    let (mut top, mut bot) = (Vec::with_capacity(bw), Vec::with_capacity(bw));
    for y in 0..bh {
        let (ya, yb, w) = between(y, bh, sh);
        parts(ya, &mut top);
        parts(yb, &mut bot);
        let d = ((y0 as usize + y) * dw + x0 as usize) * 4;
        for ((p, t), u) in dst[d..d + bw * 4].chunks_exact_mut(4).zip(&top).zip(&bot) {
            for c in 0..4 {
                let v = t[c] * (1.0 - w) + t[c + 4] * (1.0 - w) + u[c] * w + u[c + 4] * w;
                // Rounded (f32::round calls a library function).
                let whole = v as i32;
                p[c] = (whole + (v - whole as f32 >= 0.5) as i32) as u8;
            }
        }
    }
}

/// Whether the feed's picture lies dark under a menu drawn over the whole
/// screen (Steam's, Shift+Tab: Las Vegas 2026-12-04 21:43, R3 10:16): nothing
/// in it is bright but the menu's own white words, 0.8% of it at 1440p (a dark
/// place has none). A line of the feed itself is far brighter, and in colour.
pub fn dimmed(pic: &crate::ocr::Image) -> bool {
    let all = pic.bgra.len() / 4;
    let (mut bright, mut coloured) = (0, 0);
    for p in pic.bgra.chunks_exact(4) {
        let top = p[0].max(p[1]).max(p[2]);
        if top > 60 {
            bright += 1;
            coloured += ((top - p[0].min(p[1]).min(p[2])) as usize * 2 >= top as usize) as usize;
            if bright * 50 > all || coloured * 2500 > all {
                return false;
            }
        }
    }
    bright * 300 > all
}

/// A dimmed picture (`dimmed`) made bright again (`BRIGHTER`), every colour as
/// it is: a pixel that would be too bright is only as bright as it can be in
/// its own colour.
pub fn brightened(pic: &crate::ocr::Image, by: u32) -> crate::ocr::Image {
    let mut out = pic.clone();
    for p in out.bgra.chunks_exact_mut(4) {
        let c = [p[0], p[1], p[2]].map(|v| (v as u32).saturating_sub(BLACK) * by);
        let top = c[0].max(c[1]).max(c[2]).max(255);
        p.iter_mut().zip(c).for_each(|(v, c)| *v = (c * 255 / top) as u8);
    }
    out
}

/// Steam's menu leaves 12 of the blue letters' 211, 17 of the pink ones' 230 and
/// 1 of the black. Blue names over a dark place fit best at the second (Fortune
/// 2026-12-05 13:09, R1 6:06), pink ones over a light place at the first
/// (2026-12-22 20:31, R2 7:23).
pub const BRIGHTER: [u32; 2] = [16, 30];
const BLACK: u32 = 1;

/// A pop-up picture on its own (`frame_of`), to be read as the reference.
pub fn pop_up_frame(pic: &crate::ocr::Image) -> crate::ocr::Image {
    frame_of(pic, POPUP_BOX)
}

/// A picture of box `b` on its own, in its place of an otherwise black
/// reference frame, whatever layout it was cut from: 1080 lines, 1920 wide
/// (or as the picture's box says, if it was cut from another shape).
pub fn frame_of(pic: &crate::ocr::Image, b: [f32; 4]) -> crate::ocr::Image {
    let aspect = pic.width as f32 / (b[2] - b[0]) / (pic.height as f32 / (b[3] - b[1]));
    let (w, h) = (if (aspect - 16.0 / 9.0).abs() < 0.03 { 1920 } else { (1080.0 * aspect).round() as usize }, 1080usize);
    let mut bgra = vec![0u8; w * h * 4];
    paste(&mut bgra, w, h, &pic.bgra, pic.width as usize, pic.height as usize, b);
    crate::ocr::Image { width: w as u32, height: h as u32, bgra }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boxes_in_pixels_at_1080p() {
        assert_eq!(pixels(KILLFEED_BOX, 1920, 1080), (1190, 15, 1920, 184));
        assert_eq!(pixels(POPUP_BOX, 1920, 1080), (576, 670, 1344, 821));
    }

    /// 2026-12-22: at HUD size 120% the fixed box cut a sixth off the feed's
    /// long names and the pop-up's last line. The same part of the HUD is cut
    /// at any screen shape and HUD size, and is read back as the reference.
    #[test]
    fn the_same_part_of_the_hud_is_cut_on_any_screen() {
        use crate::layout::{HudLayout, on_frame};
        let normal = HudLayout::default();
        // The very same pixels as ever at 16:9 (the numbers of before).
        for (w, h) in [(1920, 1080), (2560, 1440), (3840, 2160), (1280, 720)] {
            for (kind, b) in KINDS {
                assert_eq!(place(kind, &normal, w, h), b);
            }
        }
        let cut = |kind| pixels(place(kind, &normal, 2560, 1440), 2560, 1440);
        assert_eq!((cut('k'), cut('c')), ((1587, 20, 2560, 245), (768, 893, 1792, 1094)));
        for (l, w, h) in [
            (normal, 1920u32, 1200u32),
            (normal, 3440, 1440),
            (HudLayout { hud_scale: 0.8, ..normal }, 2560, 1440),
            (HudLayout { hud_scale: 1.2, ..normal }, 2560, 1440),
            (HudLayout { hud_aspect: Some(16.0 / 9.0), ..normal }, 3440, 1440),
        ] {
            for ((kind, b), region) in KINDS.into_iter().zip(["killfeed", "center"]) {
                let at = place(kind, &l, w, h);
                let back = [[at[0], at[1]], [at[2], at[3]]].map(|p| on_frame(&l, w, h).unpoint(p, crate::ocr::hud_anchor(region))).concat();
                assert!(back.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3), "{kind} {l:?} {w}x{h}: {back:?}");
                // On its own it's the reference frame's box, whatever it was cut from.
                let (x0, y0, x1, y1) = pixels(at, w, h);
                let pic = crate::ocr::Image { width: x1 - x0, height: y1 - y0, bgra: vec![9; ((x1 - x0) * (y1 - y0) * 4) as usize] };
                assert_eq!(frame_of(&pic, b).width, 1920, "{kind} {l:?} {w}x{h}");
            }
        }
    }

    #[test]
    fn a_picture_is_pasted_over_its_box_only() {
        let (dw, dh) = (10, 10);
        let mut dst = vec![0u8; dw * dh * 4];
        let src = vec![200u8; 3 * 2 * 4];
        paste(&mut dst, dw, dh, &src, 3, 2, [0.5, 0.5, 1.0, 1.0]);
        let at = |x: usize, y: usize| dst[(y * dw + x) * 4];
        assert_eq!((at(5, 5), at(9, 9), at(4, 4), at(9, 4), at(0, 9)), (200, 200, 0, 0, 0));
    }

    #[test]
    fn pictures_are_found_by_time_and_kind() {
        let dir = std::env::temp_dir().join(format!("ft-feedpics-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for n in [file_name(1_000, 'k'), file_name(1_000, 'c'), file_name(2_000, 'k'), "until".into(), "5_x.jpg".into()] {
            std::fs::write(dir.join(n), b"x").unwrap();
        }
        let all = list(&dir, i64::MIN, i64::MAX);
        assert_eq!(all.iter().map(|(t, k, _)| (*t, *k)).collect::<Vec<_>>(), vec![(1_000, 'c'), (1_000, 'k'), (2_000, 'k')]);
        assert_eq!(list(&dir, 1_500, 3_000).len(), 1);
        let near = for_time(&all, 1_900);
        assert_eq!(near.iter().map(|(k, p)| (*k, p.file_name().unwrap().to_string_lossy().into_owned())).collect::<Vec<_>>(), vec![('k', "2000_k.jpg".to_string())]);
        assert!(for_time(&all, 3_000).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
