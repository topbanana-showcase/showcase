//! Windows' built-in OCR engine (Windows.Media.Ocr): no bundled models, fast on
//! small crops. Includes crop/upscale preprocessing for small HUD text.

use anyhow::{Context, Result, anyhow};
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Security::Cryptography::CryptographicBuffer;
use windows::core::HSTRING;

use crate::four::{self, Four};
use crate::types::{OcrLine, OcrWord};

/// The size every frame is read at: the reference layout (16:9, 1080p).
pub const REF_W: u32 = 1920;
pub const REF_H: u32 = 1080;

thread_local! {
    /// The frame as captured, its layout, and the prepared (reference) frame
    /// made from it (by address): crops of the prepared frame are cut from
    /// the captured one, at its full detail, through the layout.
    static RAW: std::cell::RefCell<Option<(Captured, usize)>> = const { std::cell::RefCell::new(None) };
}

/// A frame as captured, and where the game puts things on it.
#[derive(Clone)]
struct Captured {
    raw: std::sync::Arc<Image>,
    g: crate::layout::Geometry,
    /// A round's HUD is on it, laid out by itself (not a menu, nor the board).
    hud: bool,
}

/// What is read off the whole picture of a round though it's the HUD's: where
/// it is on the reference, and its corner. The money list, the clock, the
/// team's plates and the bar while you're dead.
const HUD_PARTS: [([f32; 4], [f32; 2]); 4] = [
    ([0.0, 0.0, 0.2, 0.3], [0.0, 0.0]),
    ([0.4, 0.0, 0.6, 0.12], [0.5, 0.0]),
    ([0.0, 0.55, 0.2, 1.0], [0.0, 1.0]),
    ([0.25, 0.92, 0.75, 1.0], [0.5, 1.0]),
];

impl Captured {
    fn new(raw: &std::sync::Arc<Image>, l: &crate::layout::HudLayout, g: crate::layout::Geometry) -> Self {
        Self { raw: raw.clone(), g, hud: !g.hud_matches_ui() && shows_hud(raw, l) }
    }

    /// A part of the reference picture: what is the menus' from where they
    /// are, and in a round what is the HUD's from where that is.
    fn part(&self, rect: [f32; 4], ow: u32, oh: u32, contrast: bool) -> Image {
        let mut out = self.raw.resample(self.g.rect(rect, None), ow, oh, contrast);
        for (b, anchor) in HUD_PARTS.iter().filter(|_| self.hud) {
            let px = |v: f32, from: f32, len: f32, n: u32| ((v - from) / len * n as f32).round().clamp(0.0, n as f32) as u32;
            let (x0, x1) = (px(b[0], rect[0], rect[2], ow), px(b[2], rect[0], rect[2], ow));
            let (y0, y1) = (px(b[1], rect[1], rect[3], oh), px(b[3], rect[1], rect[3], oh));
            if x0 >= x1 || y0 >= y1 {
                continue;
            }
            let (sx, sy) = (rect[2] / ow as f32, rect[3] / oh as f32);
            let here = [rect[0] + x0 as f32 * sx, rect[1] + y0 as f32 * sy, (x1 - x0) as f32 * sx, (y1 - y0) as f32 * sy];
            let p = self.raw.resample(self.g.rect(here, Some(*anchor)), x1 - x0, y1 - y0, contrast);
            for (y, row) in p.bgra.chunks_exact(p.width as usize * 4).enumerate() {
                let o = ((y0 as usize + y) * ow as usize + x0 as usize) * 4;
                out.bgra[o..o + row.len()].copy_from_slice(row);
            }
        }
        out
    }
}

/// Whether a round's HUD is on a frame, and no menu nor the board over it.
fn shows_hud(raw: &Image, l: &crate::layout::HudLayout) -> bool {
    let (w, h) = (raw.width as usize, raw.height as usize);
    let c = crate::pixelcheck::clues(l, &raw.bgra, raw.width, raw.height);
    let at = |x: usize, y: usize| raw.bgra.get((y * w + x) * 4..).filter(|p| x < w && p.len() > 3).map(|p| (p[2] as f32, p[1] as f32, p[0] as f32));
    let menu = || crate::pixelcheck::on_menu(l, raw.width, raw.height, |(x0, y0, x1, y1), look| {
        let row = |y: u32| &raw.bgra[((y * raw.width + x0) * 4) as usize..((y * raw.width + x1) * 4) as usize];
        Some(look(&(y0..y1).flat_map(row).copied().collect::<Vec<u8>>(), x1 - x0, y1 - y0))
    });
    (c.hud || c.cash_panel) && !c.summary && !menu() && !crate::align::shows_board(l, w, h, at)
}

/// A captured frame with a slanted HUD made as if it was flat (menus are), and
/// the layout to read it by from then on. Any other frame stays as it is.
pub fn straighten(raw: &mut Image, l: &crate::layout::HudLayout) -> crate::layout::HudLayout {
    if l.slanted() && shows_hud(raw, l) {
        crate::layout::straighten(l, &mut raw.bgra, raw.width, raw.height);
    }
    l.flat()
}

/// A frame of any size and aspect as the reference frame the reading is
/// tuned on (menus where a 16:9 1080p frame has them). HUD regions read after
/// this on the same thread follow the HUD's own layout.
pub fn prepare(raw: &std::sync::Arc<Image>, layout: &crate::layout::HudLayout) -> std::sync::Arc<Image> {
    let p = Prepared::new(raw, layout);
    p.install();
    p.img
}

/// A prepared frame with the captured one it was made from, to be read on
/// any thread.
#[derive(Clone)]
pub struct Prepared {
    img: std::sync::Arc<Image>,
    raw: Option<Captured>,
}

impl Prepared {
    pub fn new(raw: &std::sync::Arc<Image>, layout: &crate::layout::HudLayout) -> Self {
        if layout.slanted() {
            let mut flat = Image::clone(raw);
            let l = straighten(&mut flat, layout);
            return Self::new(&std::sync::Arc::new(flat), &l);
        }
        let l = crate::layout::for_frame(*layout, raw.width, raw.height);
        let g = crate::layout::Geometry::new(&l, raw.width, raw.height);
        if g.is_reference() && raw.width == REF_W && raw.height == REF_H {
            return Self { img: raw.clone(), raw: None };
        }
        let raw = Captured::new(raw, &l, g);
        Self { img: std::sync::Arc::new(raw.part([0.0, 0.0, 1.0, 1.0], REF_W, REF_H, false)), raw: Some(raw) }
    }

    /// The frame, ready to read on this thread.
    pub fn install(&self) -> &Image {
        RAW.with(|r| *r.borrow_mut() = self.raw.as_ref().map(|raw| (raw.clone(), self.img.bgra.as_ptr() as usize)));
        &self.img
    }
}

/// A crop of the prepared frame `img` cut from the captured frame instead:
/// the same size as `img.crop_scaled` gives, from the place the layout puts
/// it (`anchor`: a HUD element's corner; None: a menu).
fn crop_from_raw(img: &Image, rect: [f32; 4], scale: f32, anchor: Option<[f32; 2]>) -> Option<Image> {
    RAW.with(|r| {
        let r = r.borrow();
        let (from, ptr) = r.as_ref()?;
        if img.bgra.as_ptr() as usize != *ptr {
            return None;
        }
        // The crop `crop_scaled` would take, to whole reference pixels.
        let (fw, fh) = (img.width as f32, img.height as f32);
        let x0 = (rect[0] * fw).clamp(0.0, fw - 1.0).floor();
        let y0 = (rect[1] * fh).clamp(0.0, fh - 1.0).floor();
        let x1 = ((rect[0] + rect[2]) * fw).clamp(x0 + 1.0, fw).floor();
        let y1 = ((rect[1] + rect[3]) * fh).clamp(y0 + 1.0, fh).floor();
        let ow = (((x1 - x0) * scale).round() as u32).max(1);
        let oh = (((y1 - y0) * scale).round() as u32).max(1);
        let snapped = [x0 / fw, y0 / fh, (x1 - x0) / fw, (y1 - y0) / fh];
        Some(match anchor.filter(|_| !from.g.hud_matches_ui()) {
            Some(a) => from.raw.resample(from.g.rect(snapped, Some(a)), ow, oh, true),
            None => from.part(snapped, ow, oh, true),
        })
    })
}

/// Whether names on `img` are drawn as `crate::drawn` was measured on: a
/// recording of 1080 lines, or a shrunk one of 720.
fn letters_known(img: &Image) -> bool {
    RAW.with(|r| match r.borrow().as_ref() {
        Some((from, ptr)) if img.bgra.as_ptr() as usize == *ptr => from.g.is_reference() && [(REF_W, REF_H), (1280, 720)].contains(&(from.raw.width, from.raw.height)),
        _ => true,
    })
}

/// Forget the captured frame (the next reads aren't of it).
pub fn clear_prepared() {
    RAW.with(|r| *r.borrow_mut() = None);
}

/// A picture in the greys Windows reads it in (it makes these itself of a
/// coloured one, in twice the time): how bright a colour is, in `STEPS` even
/// steps, as sRGB. Found by asking it for every colour there is (2026-12-26).
fn grey(bgra: &[u8]) -> Vec<u8> {
    const STEPS: f64 = 3354.0;
    const HALF: u32 = 1 << 15;
    static OF: std::sync::OnceLock<(Vec<[u32; 3]>, Vec<u8>)> = std::sync::OnceLock::new();
    let (bright, level) = OF.get_or_init(|| {
        let linear = |v: f64| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        let srgb = |v: f64| if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
        let bright = (0..256).map(|v| [0.0722, 0.7152, 0.2126].map(|part| (part * linear(v as f64 / 255.0) * STEPS * 65_536.0).round() as u32));
        (bright.collect(), (0..=STEPS as u32).map(|i| (255.0 * srgb(i as f64 / STEPS)).round() as u8).collect())
    });
    let of = |[b, g, r, _]: [u8; 4]| level[((bright[b as usize][0] + bright[g as usize][1] + bright[r as usize][2] + HALF) >> 16) as usize];
    let (pixels, _) = bgra.as_chunks::<4>();
    // The ink pictures are grey as they are: one short table does them.
    if pixels.iter().all(|[b, g, r, _]| b == g && g == r) {
        let of: [u8; 256] = std::array::from_fn(|v| of([v as u8; 4]));
        return pixels.iter().map(|p| of[p[0] as usize]).collect();
    }
    pixels.iter().map(|p| of(*p)).collect()
}

/// Where each HUD region is pinned on screen (fractions of the HUD box);
/// other regions are menus.
pub fn hud_anchor(region: &str) -> Option<[f32; 2]> {
    match region {
        "killfeed" => Some([1.0, 0.0]),
        "top" => Some([0.5, 0.0]),
        "center" => Some([0.5, 0.5]),
        "chat" => Some([0.0, 1.0]),
        _ => None,
    }
}

/// A HUD region of a prepared frame, cut from the captured frame where its
/// HUD has its own layout: the same size and place as on the reference.
pub fn hud_crop(img: &Image, rect: [f32; 4], scale: f32, anchor: Option<[f32; 2]>) -> Image {
    crop_from_raw(img, rect, scale, anchor).unwrap_or_else(|| img.crop_scaled(rect, scale))
}

/// A BGRA frame in CPU memory, tightly packed.
#[derive(Clone)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// A colour of the HUD's letters: how much a pixel is of it (0..1), and which of four
/// pixels can be of it at all, told far quicker (`crate::four`).
#[derive(Clone, Copy)]
struct Colour {
    of: fn([u8; 3]) -> f32,
    may: fn(&[u8; 16]) -> u32,
}

const WHITE: Colour = Colour { of: popup_white, may: |p| crate::four::pale(p, 168) };
const YELLOW: Colour = Colour { of: popup_yellow, may: |p| crate::four::strong(p, 179) };
const TEAM: Colour = Colour { of: team_ink, may: |p| crate::four::strong(p, 103) };

impl Colour {
    /// The pixels that have some of it, and how much.
    fn each(self, bgra: &[u8], mut on: impl FnMut(usize, f32)) {
        let mut one = |i: usize, p: &[u8]| {
            let v = (self.of)([p[2], p[1], p[0]]);
            if v > 0.0 {
                on(i, v);
            }
        };
        let (fours, rest) = bgra.as_chunks::<16>();
        for (n, four) in fours.iter().enumerate() {
            let mut may = (self.may)(four);
            while may != 0 {
                let k = may.trailing_zeros() as usize;
                may &= may - 1;
                one(n * 4 + k, &four[k * 4..]);
            }
        }
        rest.chunks_exact(4).enumerate().for_each(|(k, p)| one(fours.len() * 4 + k, p));
    }
}

impl Image {
    /// A picture file (JPEG, PNG) as BGRA.
    pub fn load(path: &std::path::Path) -> Result<Image> {
        use windows::Win32::Graphics::Imaging::{CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICImagingFactory, WICConvertBitmapSource, WICDecodeMetadataCacheOnDemand};
        use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
        let file = std::fs::read(path)?;
        unsafe {
            // (Any thread may load one; it stays as it is where that is done.)
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let stream = wic.CreateStream()?;
            stream.InitializeFromMemory(&file)?;
            let frame = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?.GetFrame(0)?;
            let (mut width, mut height) = (0, 0);
            frame.GetSize(&mut width, &mut height)?;
            let mut bgra = vec![0; width as usize * height as usize * 4];
            WICConvertBitmapSource(&GUID_WICPixelFormat32bppBGRA, &frame)?.CopyPixels(std::ptr::null(), width * 4, &mut bgra)?;
            Ok(Image { width, height, bgra })
        }
    }
    /// Crop a normalised rect and resample by `scale` (bilinear when upscaling,
    /// box when downscaling). Also boosts contrast a little for HUD text.
    pub fn crop_scaled(&self, rect: [f32; 4], scale: f32) -> Image {
        if let Some(c) = crop_from_raw(self, rect, scale, None) {
            return c;
        }
        let fw = self.width as f32;
        let fh = self.height as f32;
        let x0 = (rect[0] * fw).clamp(0.0, fw - 1.0) as u32;
        let y0 = (rect[1] * fh).clamp(0.0, fh - 1.0) as u32;
        let x1 = ((rect[0] + rect[2]) * fw).clamp(x0 as f32 + 1.0, fw) as u32;
        let y1 = ((rect[1] + rect[3]) * fh).clamp(y0 as f32 + 1.0, fh) as u32;
        let cw = x1 - x0;
        let ch = y1 - y0;
        let ow = ((cw as f32 * scale).round() as u32).max(1);
        let oh = ((ch as f32 * scale).round() as u32).max(1);
        let mut out = vec![255u8; (ow * oh * 4) as usize];
        let stride = self.width as usize * 4;
        let inv = 1.0 / scale;
        // The two source pixels an output pixel lies between, and how far on.
        let between = |o: u32, n: u32| {
            let s = ((o as f32 + 0.5) * inv - 0.5).max(0.0);
            let a = (s as u32).min(n - 1);
            (a as usize, (a + 1).min(n - 1) as usize, s - a as f32)
        };
        let cols: Vec<(usize, usize, f32)> = (0..ow).map(|ox| between(ox, cw)).collect();
        // A source row at the output's width.
        let widen = |y: usize, to: &mut [Four]| {
            let (from, _) = self.bgra[(y0 as usize + y) * stride + x0 as usize * 4..][..cw as usize * 4].as_chunks::<4>();
            for (p, &(a, b, f)) in to.iter_mut().zip(&cols) {
                *p = four::between(four::pixel(from[a]), four::pixel(from[b]), f);
            }
        };
        // The two source rows an output row lies between, the next ones mostly
        // the same.
        let none = four::four([0.0; 4]);
        let (mut top, mut bot) = (vec![none; ow as usize], vec![none; ow as usize]);
        let mut held = (usize::MAX, usize::MAX);
        for (oy, row) in out.chunks_exact_mut(ow as usize * 4).enumerate() {
            let (a, b, f) = between(oy as u32, ch);
            if held.0 != a {
                if held.1 == a {
                    std::mem::swap(&mut top, &mut bot);
                    held.1 = usize::MAX;
                } else {
                    widen(a, &mut top);
                }
                held.0 = a;
            }
            if held.1 != b {
                widen(b, &mut bot);
                held.1 = b;
            }
            for ((p, t), u) in row.chunks_mut(16).zip(top.chunks(4)).zip(bot.chunks(4)) {
                let mut v = [none; 4];
                for ((v, t), u) in v.iter_mut().zip(t).zip(u) {
                    // mild contrast stretch around mid-grey
                    *v = four::stretched(four::between(*t, *u, f), 128.0, 1.15);
                }
                p.copy_from_slice(&four::bytes(v)[..p.len()]);
            }
        }
        Image { width: ow, height: oh, bgra: out }
    }

    /// Resample a normalised rect (may reach past the frame: edges repeat)
    /// to `ow` x `oh`: averaged when shrinking, bilinear otherwise.
    /// `contrast`: the same mild stretch as `crop_scaled`.
    pub fn resample(&self, rect: [f32; 4], ow: u32, oh: u32, contrast: bool) -> Image {
        let (fw, fh) = (self.width as f32, self.height as f32);
        let (ow, oh) = (ow.max(1), oh.max(1));
        let sx = rect[2] * fw / ow as f32;
        let sy = rect[3] * fh / oh as f32;
        let (x0, y0) = (rect[0] * fw, rect[1] * fh);
        let stride = self.width as usize * 4;
        let src = &self.bgra;
        let (wm, hm) = (self.width as i64 - 1, self.height as i64 - 1);
        let at = |x: i64, y: i64, c: usize| src[y.clamp(0, hm) as usize * stride + x.clamp(0, wm) as usize * 4 + c] as f32;
        let mut out = vec![0u8; (ow * oh * 4) as usize];
        if sx <= 1.5 && sy <= 1.5 {
            // The two source pixels an output pixel lies between, and how far on.
            let between = |o: u32, from: f32, step: f32, last: i64| {
                let p = from + (o as f32 + 0.5) * step - 0.5;
                let a = p.floor();
                ((a as i64).clamp(0, last) as usize, (a as i64 + 1).clamp(0, last) as usize, p - a)
            };
            let cols: Vec<(usize, usize, f32)> = (0..ow).map(|ox| between(ox, x0, sx, wm)).collect();
            // A source row at the output's width.
            let widen = |y: usize, to: &mut [Four]| {
                let (from, _) = src[y * stride..][..stride].as_chunks::<4>();
                for (p, &(a, b, f)) in to.iter_mut().zip(&cols) {
                    *p = four::between(four::pixel(from[a]), four::pixel(from[b]), f);
                }
            };
            let none = four::four([0.0; 4]);
            // The two source rows held, the next ones mostly the same.
            let mut rows = [(usize::MAX, vec![none; ow as usize]), (usize::MAX, vec![none; ow as usize])];
            for (oy, row) in out.chunks_exact_mut(ow as usize * 4).enumerate() {
                let (a, b, f) = between(oy as u32, y0, sy, hm);
                if rows[0].0 != a && rows[1].0 == a {
                    rows.swap(0, 1);
                }
                for (held, y) in rows.iter_mut().zip([a, b]).filter(|(held, y)| held.0 != *y) {
                    widen(y, &mut held.1);
                    held.0 = y;
                }
                for ((p, t), u) in row.chunks_mut(16).zip(rows[0].1.chunks(4)).zip(rows[1].1.chunks(4)) {
                    let mut v = [none; 4];
                    for ((v, t), u) in v.iter_mut().zip(t).zip(u) {
                        *v = four::between(*t, *u, f);
                        if contrast {
                            *v = four::stretched(*v, 128.0, 1.15);
                        }
                    }
                    p.copy_from_slice(&four::bytes(v)[..p.len()]);
                }
            }
            return Image { width: ow, height: oh, bgra: out };
        }
        // Source pixels per output pixel, for averaging.
        let (nx, ny) = (sx.floor().max(1.0) as i64, sy.floor().max(1.0) as i64);
        for oy in 0..oh {
            let cy = y0 + (oy as f32 + 0.5) * sy;
            for ox in 0..ow {
                let cx = x0 + (ox as f32 + 0.5) * sx;
                let o = ((oy * ow + ox) * 4) as usize;
                for c in 0..3 {
                    let (xa, ya) = ((cx - nx as f32 / 2.0).round() as i64, (cy - ny as f32 / 2.0).round() as i64);
                    let mut sum = 0.0;
                    for y in ya..ya + ny {
                        for x in xa..xa + nx {
                            sum += at(x, y, c);
                        }
                    }
                    let v = sum / (nx * ny) as f32;
                    let v = if contrast { (v - 128.0) * 1.15 + 128.0 } else { v };
                    out[o + c] = v.clamp(0.0, 255.0) as u8;
                }
                out[o + 3] = 255;
            }
        }
        Image { width: ow, height: oh, bgra: out }
    }
}

/// Average colour of the most saturated bright pixels in a word box: the text
/// colour for coloured HUD text (team colours in the killfeed), else None.
pub(crate) fn word_colour(img: &Image, x: f32, y: f32, w: f32, h: f32) -> Option<[u8; 3]> {
    let x0 = x.max(0.0) as u32;
    let y0 = y.max(0.0) as u32;
    let x1 = ((x + w) as u32).min(img.width);
    let y1 = ((y + h) as u32).min(img.height);
    let mut px: Vec<(f32, [u8; 3])> = Vec::new();
    for yy in y0..y1 {
        for xx in x0..x1 {
            let i = ((yy * img.width + xx) * 4) as usize;
            let c = [img.bgra[i + 2], img.bgra[i + 1], img.bgra[i]];
            let (_, s, v) = crate::text::hsv(c);
            if v > 0.4 && s > 0.3 {
                px.push((s * v, c));
            }
        }
    }
    let area = ((x1 - x0) * (y1 - y0)).max(1) as usize;
    if px.len() < 6 || px.len() * 40 < area {
        return None;
    }
    px.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let top = &px[..(px.len() / 3).max(3)];
    let n = top.len() as u32;
    let sum = top.iter().fold([0u32; 3], |a, (_, c)| [a[0] + c[0] as u32, a[1] + c[1] as u32, a[2] + c[2] as u32]);
    Some([(sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8])
}

impl Image {
    /// Invert horizontal bands that are mostly near-white within [x0, x1]
    /// (fractions). The scoreboard highlights your own row white with dark
    /// text, which Windows OCR reads badly; inverted it looks like the other rows.
    pub fn invert_bright_rows(&mut self, x0: f32, x1: f32) -> usize {
        let w = self.width as usize;
        let h = self.height as usize;
        let xa = (x0 * w as f32) as usize;
        let xb = ((x1 * w as f32) as usize).min(w);
        if xb <= xa + 10 {
            return 0;
        }
        let bright: Vec<bool> = (0..h)
            .map(|y| {
                let row = &self.bgra[(y * w + xa) * 4..(y * w + xb) * 4];
                let mut n = 0usize;
                for p in row.chunks_exact(4) {
                    if p[0] > 200 && p[1] > 200 && p[2] > 200 {
                        n += 1;
                    }
                }
                n * 10 > (xb - xa) * 6
            })
            .collect();
        let min_run = (h / 70).max(8);
        let mut inverted = 0;
        let mut y = h / 10;
        while y < h * 9 / 10 {
            if bright[y] {
                let start = y;
                while y < h && bright[y] {
                    y += 1;
                }
                if y - start >= min_run {
                    for yy in start.saturating_sub(2)..(y + 2).min(h) {
                        for p in self.bgra[(yy * w + xa) * 4..(yy * w + xb) * 4].chunks_exact_mut(4) {
                            p[0] = 255 - p[0];
                            p[1] = 255 - p[1];
                            p[2] = 255 - p[2];
                        }
                    }
                    inverted += 1;
                }
            }
            y += 1;
        }
        inverted
    }
}

/// OCR the whole frame; if it looks like the scoreboard, invert the
/// highlighted (own) row and OCR again so its numbers are readable.
impl Image {
    /// Narrow vertical strips centred on `xs`, placed side by side with `gap`
    /// pixels between them (filled with each row's background). Windows OCR
    /// won't read a lone digit, but a row of strips reads as "2 2 6 1".
    pub fn strips(&self, xs: &[f32], half_w: f32, y: f32, h: f32, scale: f32, gap: u32) -> Image {
        let parts: Vec<Image> = xs.iter().map(|x| self.crop_scaled([x - half_w, y, 2.0 * half_w, h], scale)).collect();
        let oh = parts.iter().map(|p| p.height).min().unwrap_or(1);
        let ow: u32 = parts.iter().map(|p| p.width).sum::<u32>() + gap * (parts.len() as u32 + 1);
        let mut out = vec![0u8; (ow * oh * 4) as usize];
        for row in 0..oh {
            let mut x = 0u32;
            let mut put = |x: &mut u32, px: &[u8]| {
                let o = ((row * ow + *x) * 4) as usize;
                out[o..o + 4].copy_from_slice(px);
                *x += 1;
            };
            for p in &parts {
                let rs = (row * p.width * 4) as usize;
                let edge = p.bgra[rs..rs + 4].to_vec();
                for _ in 0..gap {
                    put(&mut x, &edge);
                }
                for c in 0..p.width {
                    let o = rs + (c * 4) as usize;
                    put(&mut x, &p.bgra[o..o + 4]);
                }
            }
            if let Some(p) = parts.last() {
                let rs = (row * p.width * 4) as usize + ((p.width - 1) * 4) as usize;
                let edge = p.bgra[rs..rs + 4].to_vec();
                for _ in 0..gap {
                    put(&mut x, &edge);
                }
            }
        }
        Image { width: ow, height: oh, bgra: out }
    }
}

/// Centre of the scoreboard's build-letter column (L/M/H) on the full-width board.
pub const SB_BUILD_X: f32 = 0.1935;

thread_local! {
    /// The scoreboard's place as last measured by a full-screen read on this
    /// (OCR) thread. The full read comes first in a frame (`region_order`),
    /// so the scoreboard crops after it follow where the board really is.
    static BOARD: std::cell::Cell<crate::detector::BoardLayout> = const { std::cell::Cell::new(crate::detector::BoardLayout::REFERENCE) };
    /// The last full-screen read on this thread showed the scoreboard.
    static BOARD_ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The row-by-row read found your row on the last board: the full read
    /// needn't read it again.
    static ROWS_OK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// OCR one profile region of a frame. "full" is the whole screen; "sb_core"
/// is the scoreboard's E/A/D/R columns as side-by-side strips (x positions in
/// the result are meaningless; rows keep their y).
pub fn recognize_region(ocr: &Ocr, prof: &crate::hud::HudProfile, name: &str, r: &crate::hud::RegionDef, img: &Image) -> Result<Vec<OcrLine>> {
    if name == "full" {
        return recognize_full(ocr, prof, img, &board_anchors(prof));
    }
    let board = BOARD.with(|b| b.get());
    // No board on this picture, nothing to read of one. (Its RS column only
    // counts with your own row read beside it.)
    if matches!(name, "sb_rows" | "sb_rs") && !BOARD_ON.with(|b| b.get()) {
        return Ok(Vec::new());
    }
    if name == "sb_rows" {
        return recognize_rows(ocr, prof, img, board);
    }
    if name == "sb_core" {
        let cols = &prof.def.rules.scoreboard_columns;
        // Build letter column (L/M/H) first, then E/A/D/R.
        let xs: Vec<f32> = std::iter::once(board.left(SB_BUILD_X))
            .chain(["elims", "assists", "deaths", "revives"].iter().filter_map(|k| cols.get(*k).map(|x| board.stat(*x))))
            .collect();
        if xs.len() == 5 {
            // Wide enough that OCR keeps the strips apart; columns are 45 px
            // apart even on the squeezed board.
            let hw = 0.008;
            const GAP: u32 = 10;
            let strip = img.strips(&xs, hw, r.rect[1], r.rect[3], r.scale, GAP);
            let lines = ocr.recognize(&strip, [0.0, r.rect[1], 1.0, r.rect[3]], r.scale, img.width, img.height)?;
            // Put each digit back at its real column (from its strip) and row.
            let fw = img.width as f32;
            let sw = (2.0 * hw * fw * r.scale).round().max(1.0);
            let mut words: Vec<OcrWord> = lines
                .into_iter()
                .flat_map(|l| l.words)
                .filter_map(|w| {
                    let strip_of = |px: f32| ((px - GAP as f32) / (sw + GAP as f32)).floor();
                    let x0 = w.x * fw * r.scale;
                    let x1 = x0 + w.w * fw * r.scale;
                    let col = strip_of((x0 + x1) / 2.0);
                    // One word across two strips is two cells read as one
                    // ("1" "1" -> "11"): no column can claim it.
                    if strip_of(x0 + 2.0) != strip_of(x1 - 2.0) {
                        return None;
                    }
                    (0.0..5.0).contains(&col).then(|| OcrWord { x: xs[col as usize] - 0.004, w: 0.008, ..w })
                })
                .collect();
            words.sort_by(|a, b| a.y.partial_cmp(&b.y).unwrap());
            let mut rows: Vec<Vec<OcrWord>> = Vec::new();
            for w in words {
                match rows.last_mut() {
                    Some(row) if (row[0].cy() - w.cy()).abs() < 0.01 => row.push(w),
                    _ => rows.push(vec![w]),
                }
            }
            return Ok(rows
                .into_iter()
                .map(|mut r| {
                    r.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap());
                    OcrLine::from_words(r)
                })
                .collect());
        }
    }
    // The killfeed is read from its team colours only: every row of the
    // kill-feed test set is read right that way at least once while on
    // screen, and the plain read invented rows (2026-12-05).
    // Trial, paddle builds only: FR_PADDLE_RAW reads these two regions as
    // the picture is, with no colour layers (PaddleOCR as designed).
    let raw = cfg!(feature = "paddle") && std::env::var("FR_PADDLE_RAW").is_ok();
    if name == "killfeed" && !raw {
        let feed = FeedCrop::new(img, r.rect, r.scale);
        let mut lines = feed.recognize(ocr, img)?;
        feed.fill_missing_names(ocr, img, &mut lines);
        feed.look_again(ocr, img, &mut lines)?;
        debug_assert_eq!(r.scale, crate::feedicon::SCALE);
        crate::feedicon::mark(&feed.crop, r.rect, &mut lines);
        return Ok(lines);
    }
    if name == "center" && !raw {
        let mut lines = recognize_popup_layers(ocr, img, r.scale)?;
        if !lines.is_empty() {
            let below = recognize_plain(ocr, name, BELOW_POPUP, r.scale, img)?;
            lines.extend(below.into_iter().filter(|l| l.cy() >= POPUP_RECT[1] + POPUP_RECT[3]));
            lines.sort_by(|a, b| a.cy().partial_cmp(&b.cy()).unwrap());
        }
        return Ok(lines);
    }
    // Only who came and went is taken from the chat, and that stands on its top
    // line (all 71 in 23 games, 2026-12-26): with no word there, the rest of it
    // isn't read.
    if name == "chat" {
        let line = recognize_plain(ocr, name, [r.rect[0], r.rect[1], r.rect[2], CHAT_LINE], r.scale, img)?;
        if !line.iter().flat_map(|l| &l.words).any(|w| w.text.chars().filter(|c| c.is_alphabetic()).count() >= 3) {
            return Ok(Vec::new());
        }
    }
    // Other scoreboard crops sit in its left part (the RS column).
    let rect = if name.starts_with("sb_") { [board.left(r.rect[0]).max(0.0), r.rect[1], r.rect[2], r.rect[3]] } else { r.rect };
    recognize_plain(ocr, name, rect, r.scale, img)
}

/// How high the chat's top line is, with room around it.
const CHAT_LINE: f32 = 0.05;

/// A part of the frame read as it is, no colour picked out. `name`: the region
/// it belongs to, which tells where it sits on a wide screen.
pub fn recognize_plain(ocr: &Ocr, name: &str, rect: [f32; 4], scale: f32, img: &Image) -> Result<Vec<OcrLine>> {
    ocr.recognize(&hud_crop(img, rect, scale, hud_anchor(name)), rect, scale, img.width, img.height)
}

/// Regions in OCR order: the scoreboard helper crops first, so a frame's
/// full-screen read can use them.
pub fn region_order(prof: &crate::hud::HudProfile) -> Vec<(String, crate::hud::RegionDef)> {
    let mut v: Vec<(String, crate::hud::RegionDef)> = prof.def.regions.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    v.sort_by_key(|(k, _)| (k != "full", !k.starts_with("sb_"), k.clone()));
    v
}

/// The words that tell a scoreboard.
pub fn board_anchors(prof: &crate::hud::HudProfile) -> Vec<String> {
    prof.def.rules.scoreboard_anchors.iter().map(|a| a.to_uppercase()).collect()
}

pub fn recognize_full(ocr: &Ocr, prof: &crate::hud::HudProfile, img: &Image, anchors: &[String]) -> Result<Vec<OcrLine>> {
    let lines = read_full(ocr, img)?;
    finish_full(ocr, prof, img, anchors, lines)
}

/// The full-screen read's first pass: the frame as it is, and the money list.
pub fn read_full(ocr: &Ocr, img: &Image) -> Result<Vec<OcrLine>> {
    let mut lines = ocr.recognize(img, [0.0, 0.0, 1.0, 1.0], 1.0, img.width, img.height)?;
    lines.extend(crate::objectives::read_list(ocr, img, &lines)?);
    // On a wide screen the red bar while you are dead goes on past the frame the
    // menus have, and what tells that you watch a teammate is at its ends.
    let wide = RAW.with(|r| r.borrow().as_ref().is_some_and(|(from, ptr)| *ptr == img.bgra.as_ptr() as usize && !from.g.hud_matches_ui()));
    let rgb = |x: usize, y: usize| img.bgra[(y * img.width as usize + x) * 4..].first_chunk().map(|[b, g, r, _]| (*r as f32, *g as f32, *b as f32));
    if wide && crate::align::banner_fraction_in(&Default::default(), img.width as usize, img.height as usize, rgb) >= 0.85 {
        let end = [0.0, 0.92, 0.25, 0.08];
        lines.extend(ocr.recognize(&hud_crop(img, end, 1.0, Some([0.0, 1.0])), end, 1.0, img.width, img.height)?);
    }
    Ok(lines)
}

/// The rest of the full-screen read, from its first pass: where the
/// scoreboard is, and what only reads a second way.
pub fn finish_full(ocr: &Ocr, prof: &crate::hud::HudProfile, img: &Image, anchors: &[String], lines: Vec<OcrLine>) -> Result<Vec<OcrLine>> {
    let rect = [0.0, 0.0, 1.0, 1.0];
    let words: std::collections::HashSet<String> =
        lines.iter().flat_map(|l| l.words.iter().map(|w| crate::text::norm_alnum(&w.text))).collect();
    let hits = anchors.iter().filter(|a| words.contains(a.as_str())).count();
    BOARD_ON.with(|b| b.set(hits >= 2));
    if hits < 2 {
        ROWS_OK.with(|r| r.set(false));
    }
    if hits >= 2 && ROWS_OK.with(|r| r.get()) {
        let board = crate::detector::BoardLayout::measure(&prof.def.rules, &lines).unwrap_or(crate::detector::BoardLayout::REFERENCE);
        BOARD.with(|b| b.set(board));
        return Ok(lines);
    }
    if hits >= 2 {
        let board = crate::detector::BoardLayout::measure(&prof.def.rules, &lines).unwrap_or(crate::detector::BoardLayout::REFERENCE);
        BOARD.with(|b| b.set(board));
        let mut fixed = img.clone();
        // Your own row is drawn white: invert it so its dark text reads.
        if fixed.invert_bright_rows(board.left(0.17), board.stat(0.94).min(1.0)) > 0 {
            // Keep the original words' colours where possible: recolour from the
            // original image (inversion flips hues).
            let mut l2 = ocr.recognize(&fixed, rect, 1.0, img.width, img.height)?;
            let (fw, fh) = (img.width as f32, img.height as f32);
            for l in &mut l2 {
                for w in &mut l.words {
                    w.rgb = word_colour(img, w.x * fw, w.y * fh, w.w * fw, w.h * fh);
                }
            }
            return Ok(l2);
        }
    }
    // The post-match overview: its big numbers (the K/D's "0.7") are often
    // missed at full size; read the stat grid again enlarged.
    let up = |s: &str| lines.iter().any(|l| l.text.to_uppercase().contains(s));
    if up("PERSONAL") && up("OVERVIEW") {
        let rect = [0.24, 0.27, 0.42, 0.44];
        // White text on red: the darkest channel, turned over, is dark text on white.
        let mut crop = img.crop_scaled(rect, 2.0);
        for p in crop.bgra.chunks_exact_mut(4) {
            let v = 255 - p[0].min(p[1]).min(p[2]);
            p[0] = v;
            p[1] = v;
            p[2] = v;
        }
        let mut extra = ocr.recognize(&crop, rect, 2.0, img.width, img.height)?;
        // Its tall condensed italics (the K/D's "0.7") only read shrunk.
        let small_rect = [0.359, 0.278, 0.3125, 0.083];
        let small = img.crop_scaled(small_rect, 0.4).padded(40);
        let pad = 40.0 / 0.4;
        let padded_rect = [small_rect[0] - pad / img.width as f32, small_rect[1] - pad / img.height as f32, 0.0, 0.0];
        let mut extra2 = ocr.recognize(&small, padded_rect, 0.4, img.width, img.height)?;
        let mut out = lines;
        out.append(&mut extra);
        out.append(&mut extra2);
        return Ok(out);
    }
    Ok(lines)
}

pub struct Ocr {
    engine: OcrEngine,
    /// PaddleOCR trial: when set, it reads instead of Windows OCR.
    #[cfg(feature = "paddle")]
    paddle: Option<crate::paddle::Reader>,
}

impl Ocr {
    pub fn new() -> Result<Self> {
        // Any English will do. Another language's reader isn't used: it was
        // never tried on this game, and would misread names without a word.
        let engine = OcrEngine::TryCreateFromLanguage(&Language::CreateLanguage(&HSTRING::from("en-US"))?)
            .ok()
            .or_else(|| {
                let there = OcrEngine::AvailableRecognizerLanguages().ok()?;
                let english = there.into_iter().find(|l| l.LanguageTag().is_ok_and(|t| t.to_string().starts_with("en")))?;
                OcrEngine::TryCreateFromLanguage(&english).ok()
            })
            .context("Windows has no English text recognition")?;
        let ocr = Self {
            engine,
            #[cfg(feature = "paddle")]
            paddle: None,
        };
        // Trial switch, paddle builds only: FR_PADDLE_DIR (and FR_PADDLE_DET_DIR
        // for PaddleOCR's own text finder) swaps the reader everywhere the app
        // reads (the after-game read included). Unset, nothing changes.
        #[cfg(feature = "paddle")]
        if let Ok(dir) = std::env::var("FR_PADDLE_DIR") {
            return match std::env::var("FR_PADDLE_DET_DIR") {
                Ok(det) => ocr.with_paddle_finder(std::path::Path::new(&dir), std::path::Path::new(&det)),
                Err(_) => ocr.with_paddle(std::path::Path::new(&dir)),
            };
        }
        Ok(ocr)
    }

    /// Read with PaddleOCR (model files in `dir`) instead of Windows OCR.
    #[cfg(feature = "paddle")]
    pub fn with_paddle(mut self, dir: &std::path::Path) -> Result<Self> {
        self.paddle = Some(crate::paddle::Reader::new(dir)?);
        Ok(self)
    }

    /// PaddleOCR with its own text finder (finder model in `det_dir`).
    #[cfg(feature = "paddle")]
    pub fn with_paddle_finder(mut self, dir: &std::path::Path, det_dir: &std::path::Path) -> Result<Self> {
        self.paddle = Some(crate::paddle::Reader::new(dir)?.with_finder(det_dir)?);
        Ok(self)
    }

    /// OCR `img`, which is a crop of the full frame at `rect` scaled by `scale`.
    /// Returned coordinates are fractions of the full frame.
    pub fn recognize(&self, img: &Image, rect: [f32; 4], scale: f32, full_w: u32, full_h: u32) -> Result<Vec<OcrLine>> {
        #[cfg(feature = "paddle")]
        if let Some(p) = &self.paddle {
            return p.recognize(img, rect, scale, full_w, full_h);
        }
        let buf = CryptographicBuffer::CreateFromByteArray(&grey(&img.bgra))?;
        let bmp = SoftwareBitmap::CreateCopyFromBuffer(&buf, BitmapPixelFormat::Gray8, img.width as i32, img.height as i32)?;
        let res = self.engine.RecognizeAsync(&bmp)?.join().map_err(|e| anyhow!("OCR failed: {e}"))?;
        let fw = full_w as f32;
        let fh = full_h as f32;
        let ox = rect[0] * fw;
        let oy = rect[1] * fh;
        // Text taken for tilted (poles behind it do that) is read from the
        // picture turned upright, and the words' places are in that one. So
        // they are turned back, clockwise by the angle, about the picture's
        // centre (as Microsoft's `OcrResult.TextAngle` says to).
        let tilt = res.TextAngle().and_then(|a| a.Value()).unwrap_or(0.0);
        if tilt != 0.0 {
            log::debug!("ocr tilt {tilt:.3} on {}x{}", img.width, img.height);
        }
        let (sin, cos) = (tilt.to_radians().sin() as f32, tilt.to_radians().cos() as f32);
        let (mx, my) = (img.width as f32 / 2.0, img.height as f32 / 2.0);
        let mut out = Vec::new();
        for line in res.Lines()? {
            let mut words = Vec::new();
            for w in line.Words()? {
                let mut r = w.BoundingRect()?;
                let (dx, dy) = (r.X + r.Width / 2.0 - mx, r.Y + r.Height / 2.0 - my);
                r.X = mx + dx * cos - dy * sin - r.Width / 2.0;
                r.Y = my + dx * sin + dy * cos - r.Height / 2.0;
                words.push(OcrWord {
                    text: w.Text()?.to_string(),
                    x: (ox + r.X / scale) / fw,
                    y: (oy + r.Y / scale) / fh,
                    w: (r.Width / scale) / fw,
                    h: (r.Height / scale) / fh,
                    rgb: word_colour(img, r.X, r.Y, r.Width, r.Height),
                    letters: None, again: false, icon: None, clear: None,
                });
            }
            if !words.is_empty() {
                out.push(OcrLine::from_words(words));
            }
        }
        Ok(out)
    }
}

// ------------------------------------------------------------ scoreboard rows

/// Row centres on the scoreboard (fractions of the height): your team's three
/// rows, then up to three more teams of three. Measured at 1080p: rows are
/// 44 px apart, team blocks 144 px apart.
pub const SB_ROW_YS: [f32; 12] = {
    let mut v = [0.0f32; 12];
    let mut k = 0;
    while k < 3 {
        v[k] = (219.0 + 44.0 * k as f32) / 1080.0;
        k += 1;
    }
    let mut t = 0;
    while t < 3 {
        let mut k = 0;
        while k < 3 {
            v[3 + t * 3 + k] = (430.0 + 144.0 * t as f32 + 44.0 * k as f32) / 1080.0;
            k += 1;
        }
        t += 1;
    }
    v
};
/// The same on the post-match scoreboard tab (drawn lower; the gap between
/// your team and the rest is wider).
pub const SB_POST_ROW_YS: [f32; 12] = {
    let mut v = [0.0f32; 12];
    let mut k = 0;
    while k < 3 {
        v[k] = (252.0 + 44.0 * k as f32) / 1080.0;
        k += 1;
    }
    let mut t = 0;
    while t < 3 {
        let mut k = 0;
        while k < 3 {
            v[3 + t * 3 + k] = (476.0 + 144.0 * t as f32 + 44.0 * k as f32) / 1080.0;
            k += 1;
        }
        t += 1;
    }
    v
};
/// E/A/D/R on the post-match tab, which has no respawn column.
const SB_POST_CORE: [(&str, f32); 4] = [("elims", 0.468), ("assists", 0.515), ("deaths", 0.562), ("revives", 0.609)];
/// Half the height of a row's crop.
const SB_ROW_HALF_H: f32 = 0.0165;
/// Build letter column, and the identity part (RS, club tag, name), on the
/// full-width board.
pub const SB_IDENT: (f32, f32) = (0.2, 0.43);
/// Stats a row is read for, in order.
pub const SB_STATS: [&str; 7] = ["elims", "assists", "deaths", "revives", "combat", "support", "objective"];

/// One cell of a row: where it is on the frame and where its words go.
#[derive(Clone, Copy)]
struct Cell {
    /// Frame x range.
    x0: f32,
    x1: f32,
    /// Reference-board x range the words are mapped onto.
    r0: f32,
    r1: f32,
    /// Fixed cell (build letter, a stat): words are centred on it.
    fixed: bool,
    /// One of the E/A/D/R numbers.
    core: bool,
}

fn sb_cells(board: crate::detector::BoardLayout, cols: &std::collections::BTreeMap<String, f32>) -> Vec<Cell> {
    // Identity first, then the build letter right beside the E/A/D/R digits:
    // OCR skips a lone character but reads a group ("M 1 0 1 1").
    let first = cols.get("elims").map(|x| board.stat(*x)).unwrap_or(0.45);
    let id_end = board.left(SB_IDENT.1).min(first - 0.02);
    let mut cells = vec![Cell { x0: board.left(SB_IDENT.0), x1: id_end, r0: SB_IDENT.0, r1: SB_IDENT.0 + (id_end - board.left(SB_IDENT.0)), fixed: false, core: false }];
    cells.push(Cell { x0: board.left(SB_BUILD_X - 0.0065), x1: board.left(SB_BUILD_X + 0.0065), r0: SB_BUILD_X - 0.004, r1: SB_BUILD_X + 0.004, fixed: true, core: false });
    for k in SB_STATS {
        let Some(&rx) = cols.get(k) else { continue };
        let x = match SB_POST_CORE.iter().find(|(n, _)| *n == k).filter(|_| board.post) {
            Some((_, px)) => board.stat(*px),
            None => board.stat(rx),
        };
        let core = matches!(k, "elims" | "assists" | "deaths" | "revives");
        let hw = if core { 0.0065 } else { 0.024 };
        cells.push(Cell { x0: x - hw, x1: x + hw, r0: rx - 0.004, r1: rx + 0.004, fixed: true, core });
        // The build letter again, a little apart, after the last single
        // digit: OCR drops a digit that ends a group. Its words are dropped.
        if k == "revives" {
            let b = cells[1];
            cells.push(Cell { r0: -1.0, r1: -1.0, ..b });
        }
    }
    cells
}

impl Image {
    /// Columns x0..x1 of a one-line crop below its middle, in the colour they
    /// have at its middle.
    fn wipe_below(&mut self, x0: usize, x1: usize) {
        let (w, h) = (self.width as usize, self.height as usize);
        for x in x0..x1.min(w) {
            let p = (h / 2 * w + x) * 4;
            let mid = [self.bgra[p], self.bgra[p + 1], self.bgra[p + 2]];
            for y in h / 2..h {
                self.bgra[(y * w + x) * 4..][..3].copy_from_slice(&mid);
            }
        }
    }

    /// What is right of column `x`.
    fn from_column(&self, x: usize) -> Image {
        let w = self.width as usize;
        let x = x.min(w - 1);
        Image { width: (w - x) as u32, height: self.height, bgra: self.bgra.chunks_exact(w * 4).flat_map(|r| &r[x * 4..]).copied().collect() }
    }

    /// Pixel (r, g, b) at a frame fraction.
    fn rgb_at(&self, fx: f32, fy: f32) -> [u8; 3] {
        let x = ((fx * self.width as f32) as u32).min(self.width - 1);
        let y = ((fy * self.height as f32) as u32).min(self.height - 1);
        let i = ((y * self.width + x) * 4) as usize;
        [self.bgra[i + 2], self.bgra[i + 1], self.bgra[i]]
    }
}

/// Read the scoreboard row by row: each row's cells (build letter, identity,
/// each stat) are cut out, turned into dark text on white (the darkest
/// channel: white text is bright in all three, team colours are not; your own
/// white row already is), enlarged, and laid out as one image for a single OCR
/// call. Words come back on the reference board (`BoardLayout::REFERENCE`)
/// at their row's centre, one line per row, coloured with the row's team
/// (white for your own highlighted row).
pub fn recognize_rows(ocr: &Ocr, prof: &crate::hud::HudProfile, img: &Image, board: crate::detector::BoardLayout) -> Result<Vec<OcrLine>> {
    // Tuned on hand-checked boards (ranked and Quick Cash): every cell read.
    const SCALE: f32 = 1.75;
    const GAP: u32 = 8;
    let cells = sb_cells(board, &prof.def.rules.scoreboard_columns);
    // Crops per row and cell.
    let mut rows: Vec<Vec<Image>> = Vec::new();
    let mut bgs: Vec<Option<[u8; 3]>> = Vec::new();
    let ys = if board.post { SB_POST_ROW_YS } else { SB_ROW_YS };
    for &y in &ys {
        let id = cells[0];
        let raw: Vec<Image> = cells.iter().map(|c| img.crop_scaled([c.x0, y - SB_ROW_HALF_H, c.x1 - c.x0, 2.0 * SB_ROW_HALF_H], SCALE)).collect();
        // Background: the most common darkest-channel level in the identity cell.
        let mins: Vec<u8> = raw[0].bgra.chunks_exact(4).map(|p| p[0].min(p[1]).min(p[2])).collect();
        let mut hist = [0u32; 32];
        for m in &mins {
            hist[(*m / 8) as usize] += 1;
        }
        let bg_level = hist.iter().enumerate().max_by_key(|(_, n)| **n).map(|(i, _)| i as u32 * 8 + 4).unwrap_or(0);
        let bright = bg_level > 150;
        let sample = img.rgb_at(id.x1 + 0.006, y);
        let (_, s, _) = crate::text::hsv(sample);
        // Your own row is marked white.
        bgs.push(if bright { Some([255, 255, 255]) } else { (s > 0.3).then_some(sample) });
        rows.push(
            raw.into_iter()
                .map(|mut c| {
                    // Stretch so the row's background is white.
                    let bg = if bright { bg_level } else { 255 - bg_level }.max(64) as f32;
                    for p in c.bgra.chunks_exact_mut(4) {
                        let m = p[0].min(p[1]).min(p[2]);
                        let v = if bright { m } else { 255 - m };
                        let v = ((v as f32) * 255.0 / bg).min(255.0) as u8;
                        p[0] = v;
                        p[1] = v;
                        p[2] = v;
                    }
                    c
                })
                .collect::<Vec<_>>(),
        );
    }
    let tag_boxes: Vec<Vec<(usize, usize)>> = rows.iter_mut().map(|row| clean_ident(&mut row[0], SCALE)).collect();
    let rh = rows[0].iter().map(|c| c.height).min().unwrap_or(1);
    let widths: Vec<u32> = rows[0].iter().map(|c| c.width).collect();
    let pad = |ci: usize| if cells[ci].r0 < 0.0 { GAP * 3 } else { 0 };
    let ow: u32 = widths.iter().sum::<u32>() + GAP * (widths.len() as u32 + 1) + (0..cells.len()).map(pad).sum::<u32>();
    let oh: u32 = rows.len() as u32 * (rh + GAP) + GAP;
    let mut out = vec![255u8; (ow * oh * 4) as usize];
    let mut piece_x: Vec<u32> = Vec::new();
    for (ri, row) in rows.iter().enumerate() {
        let top = GAP + ri as u32 * (rh + GAP);
        let mut x = GAP;
        for (ci, c) in row.iter().enumerate() {
            x += pad(ci);
            if ri == 0 {
                piece_x.push(x);
            }
            for yy in 0..rh.min(c.height) {
                let src = (yy * c.width * 4) as usize;
                let dst = (((top + yy) * ow + x) * 4) as usize;
                let n = (c.width.min(widths[ci]) * 4) as usize;
                out[dst..dst + n].copy_from_slice(&c.bgra[src..src + n]);
            }
            x += widths[ci] + GAP;
        }
    }
    let mosaic = Image { width: ow, height: oh, bgra: out };
    if let Ok(p) = std::env::var("FR_DUMP_ROWS") {
        let _ = mosaic.save_bmp(std::path::Path::new(&p));
    }
    // Coordinates in mosaic pixels: pass the mosaic as its own full frame.
    let lines = ocr.recognize(&mosaic, [0.0, 0.0, 1.0, 1.0], 1.0, ow, oh)?;
    let mut per_row: Vec<Vec<OcrWord>> = vec![Vec::new(); rows.len()];
    for w in lines.into_iter().flat_map(|l| l.words) {
        let (px0, px1) = (w.x * ow as f32, (w.x + w.w) * ow as f32);
        let pcy = (w.y + w.h / 2.0) * oh as f32;
        let ri = ((pcy - GAP as f32 / 2.0) / (rh + GAP) as f32).floor();
        if !(0.0..rows.len() as f32).contains(&ri) {
            continue;
        }
        let ri = ri as usize;
        let piece = |px: f32| piece_x.iter().enumerate().rev().find(|(_, s)| px >= **s as f32 - GAP as f32 / 2.0).map(|(i, _)| i);
        let (Some(a), Some(b)) = (piece(px0 + 2.0), piece(px1 - 2.0)) else { continue };
        if a != b {
            continue;
        }
        let c = cells[a];
        if c.r0 < 0.0 {
            continue;
        }
        let (x, wd) = if c.fixed {
            (c.r0, c.r1 - c.r0)
        } else {
            let pw = widths[a] as f32;
            let f0 = ((px0 - piece_x[a] as f32) / pw).clamp(0.0, 1.0);
            let f1 = ((px1 - piece_x[a] as f32) / pw).clamp(0.0, 1.0);
            (c.r0 + f0 * (c.r1 - c.r0), (f1 - f0) * (c.r1 - c.r0))
        };
        let y = SB_ROW_YS[ri];
        // A word inside a club tag box is marked as the tag.
        let mid = (px0 + px1) / 2.0 - piece_x[a] as f32;
        let text = if a == 0 && tag_boxes[ri].iter().any(|(l, r)| mid >= *l as f32 && mid < *r as f32) { format!("[{}]", w.text.trim_matches(|c: char| matches!(c, '[' | ']'))) } else { w.text };
        per_row[ri].push(OcrWord { letters: None, again: false, icon: None, clear: None, text, x, y: y - 0.007, w: wd, h: 0.014, rgb: bgs[ri] });
    }
    // An E/A/D/R number skipped in a row that is there: those cells again.
    let mut skipped: Vec<(usize, usize, Image, usize)> = Vec::new();
    for ri in (0..rows.len()).filter(|&ri| !per_row[ri].is_empty()) {
        for (ci, c) in cells.iter().enumerate().filter(|(_, c)| c.core) {
            if !per_row[ri].iter().any(|w| w.x == c.r0 && crate::text::parse_cell(&w.text).is_some()) {
                skipped.extend(number_ink(&rows[ri][ci]).map(|(ink, digits)| (ri, ci, ink, digits)));
            }
        }
    }
    if !skipped.is_empty() {
        let numbers: Vec<(&Image, usize)> = skipped.iter().map(|(_, _, ink, digits)| (ink, *digits)).collect();
        for ((ri, ci, ..), number) in skipped.iter().zip(read_numbers_again(ocr, &numbers)?) {
            let c = cells[*ci];
            if let Some(text) = number {
                per_row[*ri].push(OcrWord { letters: None, again: false, icon: None, clear: None, text, x: c.r0, y: SB_ROW_YS[*ri] - 0.007, w: c.r1 - c.r0, h: 0.014, rgb: bgs[*ri] });
            }
        }
    }
    // A row with numbers but no name: OCR skipped it ("WWW"). Read those
    // identity cells again, larger and with room around them, on their own.
    let name_like = |t: &str| !t.starts_with('[') && crate::text::a_name(t);
    let missing: Vec<usize> = (0..rows.len())
        .filter(|&ri| per_row[ri].iter().any(|w| w.x > SB_IDENT.1) && !per_row[ri].iter().any(|w| w.x >= SB_IDENT.0 - 0.003 && w.x < SB_IDENT.1 && name_like(&w.text)))
        .collect();
    if !missing.is_empty() {
        // As drawn, at full size: wiping the "#1234" left a short name with
        // nothing for OCR to hold on to.
        const UP: f32 = 1.0;
        const PAD: u32 = 30;
        let id0 = cells[0];
        let ys = if board.post { SB_POST_ROW_YS } else { SB_ROW_YS };
        // From just after the club tag box, so the tag can't run into the name.
        let fw = img.width as f32;
        let start = |ri: usize| tag_boxes[ri].iter().min_by_key(|(l, _)| *l).map(|(_, r)| id0.x0 + (*r as f32 + 2.0) / SCALE / fw).unwrap_or(id0.x0);
        let cellsz: Vec<Image> = missing
            .iter()
            .map(|&ri| {
                let under = underscores(&rows[ri][0], SCALE);
                if under.is_empty() {
                    return img.crop_scaled([start(ri), ys[ri] - SB_ROW_HALF_H, id0.x1 - start(ri), 2.0 * SB_ROW_HALF_H], UP);
                }
                // Two underscores under a name and OCR skips it whole
                // ("MY_MOHITB_ZUMC17"): they're wiped, and the gaps they
                // leave put them back (`detector::parse_rows`). A name that
                // long can do without its "#1234", which would run into it.
                let mut c = rows[ri][0].clone();
                for (a, b) in under {
                    c.wipe_below(a.saturating_sub(1), b + 1);
                }
                c.from_column(((start(ri) - id0.x0) * fw * SCALE) as usize)
            })
            .collect();
        let starts: Vec<f32> = missing.iter().map(|&ri| start(ri)).collect();
        let cw = cellsz.iter().map(|c| c.width).max().unwrap_or(1) + 2 * PAD;
        let ch = cellsz.iter().map(|c| c.height).max().unwrap_or(1) + PAD;
        let oh2 = ch * cellsz.len() as u32 + PAD;
        let fill = cellsz.first().map(|c| [c.bgra[0], c.bgra[1], c.bgra[2], 255]).unwrap_or([0, 0, 0, 255]);
        let mut out2: Vec<u8> = fill.iter().copied().cycle().take((cw * oh2 * 4) as usize).collect();
        for (k, c) in cellsz.iter().enumerate() {
            let top = PAD + k as u32 * ch;
            for yy in 0..c.height {
                let src = (yy * c.width * 4) as usize;
                let dst = (((top + yy) * cw + PAD) * 4) as usize;
                let n = (c.width * 4) as usize;
                out2[dst..dst + n].copy_from_slice(&c.bgra[src..src + n]);
            }
        }
        let again = Image { width: cw, height: oh2, bgra: out2 };
        let id = cells[0];
        for w in ocr.recognize(&again, [0.0, 0.0, 1.0, 1.0], 1.0, cw, oh2)?.into_iter().flat_map(|l| l.words) {
            let pcy = (w.y + w.h / 2.0) * oh2 as f32;
            let k = ((pcy - PAD as f32) / ch as f32).floor();
            if !(0.0..missing.len() as f32).contains(&k) {
                continue;
            }
            let ri = missing[k as usize];
            let (px0, px1) = (w.x * cw as f32 - PAD as f32, (w.x + w.w) * cw as f32 - PAD as f32);
            // Back to the identity cell: this crop began at `starts[k]`.
            let off = (starts[k as usize] - id0.x0) / (id0.x1 - id0.x0);
            let span = 1.0 - off;
            let pw = cellsz[k as usize].width as f32;
            let (f0, f1) = (off + span * (px0 / pw).clamp(0.0, 1.0), off + span * (px1 / pw).clamp(0.0, 1.0));
            let text = w.text;
            // Keep what the first read had (a tag, the RS); add the rest.
            if per_row[ri].iter().any(|x| x.text == text) {
                continue;
            }
            per_row[ri].push(OcrWord { letters: None, again: false, icon: None, clear: None, text, x: id.r0 + f0 * (id.r1 - id.r0), y: SB_ROW_YS[ri] - 0.007, w: (f1 - f0) * (id.r1 - id.r0), h: 0.014, rgb: bgs[ri] });
        }
    }
    ROWS_OK.with(|r| r.set(per_row.first().is_some_and(|w| w.first().is_some_and(|w| w.rgb == Some([255, 255, 255]))) && per_row.iter().filter(|r| !r.is_empty()).count() >= 3));
    Ok(per_row
        .into_iter()
        .zip(ys)
        .filter(|(r, _)| !r.is_empty())
        .map(|(mut r, y)| {
            r.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap());
            // The name's look-alike letters by their shape, as a word of its own.
            let id = cells[0];
            let drawn = crate::detector::board_name(&r).filter(|_| letters_known(img)).and_then(|(name, x)| crate::drawn::letters(img, id.x0 + (x - id.r0) / (id.r1 - id.r0) * (id.x1 - id.x0), y, &name));
            if let Some(d) = drawn {
                let w = r[0].clone();
                r.push(OcrWord { text: crate::drawn::as_word(&d), x: 0.0, w: 0.0, ..w });
            }
            OcrLine::from_words(r)
        })
        .collect())
}

/// The number in a stat cell (dark on white), cut out close, and how many
/// digits it is drawn with. None for an empty cell, and for digits that are cut
/// off (a board sliding in). The game's digits never touch: over 14,520
/// cells read at first, the pieces of ink were as many as the digits in all but 3.
fn number_ink(cell: &Image) -> Option<(Image, usize)> {
    let (w, h) = (cell.width as usize, cell.height as usize);
    let on: Vec<bool> = cell.bgra.chunks_exact(4).map(|p| p[0] < 128).collect();
    let mut digits = ink_pieces(&on, w, h).1;
    // A digit is 0.4 of the crop tall (the edge of your white row, along the
    // bottom, is lower). One that touches the crop's edge is cut off, and the
    // whole number with it: a 10 whose 0 is, is no 1 (Galaxy Estates 2026-12-22).
    digits.retain(|&(_, y0, _, y1)| (y1 + 1 - y0) * 8 >= h * 3);
    if !(1..=2).contains(&digits.len()) || digits.iter().any(|&(x0, y0, x1, y1)| x0 == 0 || y0 == 0 || x1 + 1 >= w || y1 + 1 >= h) {
        return None;
    }
    let (x0, y0, x1, y1) = digits.iter().fold((w, h, 0, 0), |a, d| (a.0.min(d.0), a.1.min(d.1), a.2.max(d.2), a.3.max(d.3)));
    // With the soft edge around it.
    let (x0, y0, x1, y1) = (x0 - 1, y0 - 1, x1 + 2, y1 + 2);
    let bgra = (y0..y1).flat_map(|y| &cell.bgra[(y * w + x0) * 4..(y * w + x1) * 4]).copied().collect();
    Some((Image { width: (x1 - x0) as u32, height: (y1 - y0) as u32, bgra }, digits.len()))
}

/// Numbers the first read skipped (`number_ink`), read again. Windows OCR
/// skips a lone character but reads a group, so each number stands three times
/// in a line of its own ("7 7 7"). It counts only when the line reads as three
/// times the same number, with as many digits as are drawn.
/// Measured 2026-12-23 on 380 boards: 681 of 701 skipped numbers read, none
/// against the boards around it. Of 14,520 numbers read at first 14,177 read
/// again this way, every one the same.
fn read_numbers_again(ocr: &Ocr, numbers: &[(&Image, usize)]) -> Result<Vec<Option<String>>> {
    const GAP: u32 = 10;
    const LINE_GAP: u32 = 20;
    const PAD: u32 = 60;
    let lines: Vec<Image> = numbers.iter().map(|(n, _)| side_by_side(&[(*n).clone(), (*n).clone(), (*n).clone()], GAP)).collect();
    let line_h = lines.iter().map(|l| l.height).max().unwrap_or(1) + LINE_GAP;
    let (ow, oh) = (lines.iter().map(|l| l.width).max().unwrap_or(1) + 2 * PAD, lines.len() as u32 * line_h + 2 * PAD);
    let mut out = vec![255u8; (ow * oh * 4) as usize];
    for (k, l) in lines.iter().enumerate() {
        for (y, row) in l.bgra.chunks_exact(l.width as usize * 4).enumerate() {
            let at = (((PAD + k as u32 * line_h) as usize + y) * ow as usize + PAD as usize) * 4;
            out[at..at + row.len()].copy_from_slice(row);
        }
    }
    let mut words: Vec<Vec<OcrWord>> = vec![Vec::new(); lines.len()];
    for w in ocr.recognize(&Image { width: ow, height: oh, bgra: out }, [0.0, 0.0, 1.0, 1.0], 1.0, ow, oh)?.into_iter().flat_map(|l| l.words) {
        let k = ((w.cy() * oh as f32 - PAD as f32 + LINE_GAP as f32 / 2.0) / line_h as f32).floor();
        if (0.0..lines.len() as f32).contains(&k) {
            words[k as usize].push(w);
        }
    }
    Ok(words
        .into_iter()
        .zip(numbers)
        .map(|(mut ws, (_, digits))| {
            ws.sort_by(|a, b| a.x.total_cmp(&b.x));
            three_times(&ws.iter().map(|w| w.text.as_str()).collect::<String>(), *digits)
        })
        .collect())
}

/// The number of `digits` digits that `text` is three times ("777", "o o o"),
/// None for anything else.
fn three_times(text: &str, digits: usize) -> Option<String> {
    let read: Option<String> = text.chars().filter(|c| !c.is_whitespace()).map(|c| crate::text::parse_cell(&c.to_string()).map(|v| v.to_string())).collect();
    let number = read.as_ref()?.get(..digits)?;
    (read.as_deref() == Some(number.repeat(3).as_str())).then(|| number.to_string())
}

impl Image {
    /// Save as a 24-bit BMP (debugging).
    pub fn save_bmp(&self, path: &std::path::Path) -> std::io::Result<()> {
        let row = (self.width * 3).div_ceil(4) * 4;
        let size = 54 + row * self.height;
        let mut b: Vec<u8> = Vec::with_capacity(size as usize);
        b.extend_from_slice(b"BM");
        b.extend_from_slice(&size.to_le_bytes());
        b.extend_from_slice(&[0, 0, 0, 0, 54, 0, 0, 0, 40, 0, 0, 0]);
        b.extend_from_slice(&(self.width as i32).to_le_bytes());
        b.extend_from_slice(&(-(self.height as i32)).to_le_bytes());
        b.extend_from_slice(&[1, 0, 24, 0, 0, 0, 0, 0]);
        b.extend_from_slice(&(row * self.height).to_le_bytes());
        b.extend_from_slice(&[0u8; 16]);
        for y in 0..self.height {
            let start = b.len();
            for x in 0..self.width {
                let i = ((y * self.width + x) * 4) as usize;
                b.extend_from_slice(&self.bgra[i..i + 3]);
            }
            b.resize(start + row as usize, 0);
        }
        std::fs::write(path, b)
    }
}

/// The underscores in a tidied identity cell (`clean_ident`), as x ranges in
/// its pixels: runs of columns with ink only under the line the letters stand
/// on (where the ink of most columns ends).
fn underscores(cell: &Image, scale: f32) -> Vec<(usize, usize)> {
    let (w, h) = (cell.width as usize, cell.height as usize);
    let ink = |x: usize, y: usize| cell.bgra[(y * w + x) * 4] < 128;
    let top: Vec<Option<usize>> = (0..w).map(|x| (0..h).find(|&y| ink(x, y))).collect();
    let mut ends: Vec<usize> = (0..w).filter_map(|x| (0..h).rev().find(|&y| ink(x, y))).collect();
    ends.sort_unstable();
    let Some(&line) = ends.get(ends.len() / 2) else { return Vec::new() };
    let mut out: Vec<(usize, usize)> = Vec::new();
    for x in (0..w).filter(|&x| top[x].is_some_and(|y| y > line)) {
        match out.last_mut() {
            Some(l) if l.1 == x => l.1 = x + 1,
            _ => out.push((x, x + 1)),
        }
    }
    // Wider than a letter's tail or a comma, narrower than a row's edge.
    out.retain(|(a, b)| (5.0 * scale..15.0 * scale).contains(&((b - a) as f32)));
    out
}

/// Tidy a row's identity cell (dark text on white, grey levels in all three
/// channels):
/// * a dark box (your RS on your own white row) is turned the other way up;
/// * light ink is the "#1234" after the name and the club tag in its box:
///   inside a box (two light full-height edges) it's darkened, elsewhere it's
///   wiped, so the name ends cleanly.
/// Returns the club tag boxes found (x ranges in the cell's pixels).
fn clean_ident(img: &mut Image, scale: f32) -> Vec<(usize, usize)> {
    let (w, h) = (img.width as usize, img.height as usize);
    if w < 4 || h < 4 {
        return Vec::new();
    }
    let v = |img: &Image, x: usize, y: usize| img.bgra[(y * w + x) * 4];
    let (b0, b1) = (h / 4, h * 3 / 4);
    let runs = |flags: &[bool]| {
        let mut out = Vec::new();
        let mut x = 0;
        while x < flags.len() {
            if flags[x] {
                let s = x;
                while x < flags.len() && flags[x] {
                    x += 1;
                }
                out.push((s, x));
            } else {
                x += 1;
            }
        }
        out
    };
    // Dark boxes: wide runs of columns dark just above and below the text
    // (the text inside is light).
    let (ya, yb) = (h / 5, h * 4 / 5);
    let dark: Vec<bool> = (0..w).map(|x| v(img, x, ya) < 150 && v(img, x, yb) < 150 && v(img, x, ya + 2) < 150 && v(img, x, yb - 2) < 150).collect();
    // A comma dips below the line: bridge short breaks.
    let mut dark_runs: Vec<(usize, usize)> = Vec::new();
    for (a, b) in runs(&dark) {
        match dark_runs.last_mut() {
            Some(l) if (a - l.1) as f32 <= 5.0 * scale => l.1 = b,
            _ => dark_runs.push((a, b)),
        }
    }
    for (a, b) in dark_runs.into_iter().filter(|(a, b)| (b - a) as f32 >= 12.0 * scale) {
        // Take in the box's soft edges.
        let pad = (2.0 * scale) as usize;
        let (a, b) = (a.saturating_sub(pad), (b + pad).min(w));
        let inside: Vec<bool> = (0..h).map(|y| (a..b).map(|x| v(img, x, y) as u32).sum::<u32>() / ((b - a) as u32) < 170).collect();
        let mut bg: Vec<u8> = Vec::new();
        for y in (0..h).filter(|&y| inside[y]) {
            for x in a..b {
                let i = (y * w + x) * 4;
                let n = 255 - img.bgra[i];
                bg.push(n);
                img.bgra[i] = n;
            }
        }
        bg.sort_unstable();
        let lvl = bg.get(bg.len() / 2).copied().unwrap_or(255).max(64) as f32;
        for y in (0..h).filter(|&y| inside[y]) {
            for x in a..b {
                let i = (y * w + x) * 4;
                img.bgra[i] = ((img.bgra[i] as f32) * 255.0 / lvl).min(255.0) as u8;
            }
        }
        // What's left of the box's outline above and below.
        for y in (0..h).filter(|&y| !inside[y]) {
            for x in a..b {
                img.bgra[(y * w + x) * 4] = 255;
            }
        }
    }
    // Club tag boxes: a grey outline with grey text, so every column across
    // it is grey at its darkest (the outline's top and bottom).
    let colmin: Vec<u8> = (0..w).map(|x| (b0..b1).map(|y| v(img, x, y)).min().unwrap_or(255)).collect();
    let grey: Vec<bool> = colmin.iter().map(|m| (105..190).contains(m)).collect();
    // A row has one tag at most, before the name: the "#1234" after it can
    // look the same.
    let boxes: Vec<(usize, usize)> = runs(&grey).into_iter().filter(|(a, b)| ((b - a) as f32) >= 14.0 * scale && ((b - a) as f32) <= 80.0 * scale).take(1).collect();
    for &(a, b) in &boxes {
        let n = (b - a) as f32;
        // The outline: rows and columns mostly inked across the box.
        let row_line: Vec<bool> = (0..h).map(|y| (a..b).filter(|&x| v(img, x, y) < 200).count() as f32 >= 0.7 * n).collect();
        // Its ends: the columns near either side with a tall line in them.
        let end = (5.0 * scale) as usize;
        let col_line: Vec<bool> = (a..b).map(|x| (x < a + end || x + end >= b) && (0..h).filter(|&y| v(img, x, y) < 215).count() as f32 >= 0.35 * h as f32).collect();
        for y in 0..h {
            for x in a..b {
                let i = (y * w + x) * 4;
                let p = img.bgra[i];
                let n = if row_line[y] || col_line[x - a] { 255 } else { ((p as f32 - 110.0) * 2.5).clamp(0.0, 255.0) as u8 };
                img.bgra[i] = n;
                img.bgra[i + 1] = n;
                img.bgra[i + 2] = n;
            }
        }
    }
    // Light ink with no dark ink near it isn't part of a name's letters
    // (their soft edges are light too).
    let r = (2.0 * scale).ceil() as usize;
    let src: Vec<u8> = (0..w * h).map(|k| img.bgra[k * 4]).collect();
    let near_dark = |x: usize, y: usize| {
        let (x0, x1, y0, y1) = (x.saturating_sub(r), (x + r + 1).min(w), y.saturating_sub(r), (y + r + 1).min(h));
        (y0..y1).any(|yy| (x0..x1).any(|xx| src[yy * w + xx] < 100))
    };
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 4;
            let p = img.bgra[i];
            let n = match boxes.iter().any(|(a, b)| x >= *a && x < *b) {
                true => p,
                false if p >= 120 && !near_dark(x, y) => 255,
                false => p,
            };
            img.bgra[i] = n;
            img.bgra[i + 1] = n;
            img.bgra[i + 2] = n;
        }
    }
    boxes
}

impl Image {
    /// The image with a border of `pad` pixels in its corner colour: Windows
    /// OCR misses text that runs up to the edge of a small image.
    pub fn padded(&self, pad: u32) -> Image {
        let (ow, oh) = (self.width + 2 * pad, self.height + 2 * pad);
        let empty = [self.bgra[0], self.bgra[1], self.bgra[2], 255].repeat(ow as usize);
        let side = &empty[..pad as usize * 4];
        let mut out = Vec::with_capacity((ow * oh * 4) as usize);
        (0..pad).for_each(|_| out.extend_from_slice(&empty));
        for row in self.bgra.chunks_exact(self.width as usize * 4) {
            [side, row, side].iter().for_each(|part| out.extend_from_slice(part));
        }
        (0..pad).for_each(|_| out.extend_from_slice(&empty));
        Image { width: ow, height: oh, bgra: out }
    }
}

/// The centre pop-up's white title letters, 0..1 ("ELIMINATED", "ASSIST"):
/// grey and 90%+ bright. A white wall behind them is 70-80% (pop-up test
/// set 2026-12-06).
/// A HUD text colour: the pop-up white or yellow, or a team colour.
pub(crate) fn is_hud_text(c: [u8; 3]) -> bool {
    popup_white(c) > 0.5 || popup_yellow(c) > 0.5 || team_ink(c) > 0.5
}

/// A colour's brightest part and how far its dimmest is under it, of 255: what
/// `hsv` makes its value and saturation of. Enough to turn down most pixels,
/// for a fraction of its cost.
fn value_and_spread(c: [u8; 3]) -> (u32, u32) {
    let max = c[0].max(c[1]).max(c[2]) as u32;
    (max, max - c[0].min(c[1]).min(c[2]) as u32)
}

fn popup_white(c: [u8; 3]) -> f32 {
    let (max, spread) = value_and_spread(c);
    if max < 210 || spread * 5 > max {
        return 0.0;
    }
    let (_, s, v) = crate::text::hsv(c);
    if s >= 0.2 {
        return 0.0;
    }
    ((v - 0.82) / 0.06).clamp(0.0, 1.0)
}

/// The pop-up's yellow score letters, 0..1 ("ELIMINATION +250"): hue ~50,
/// saturation and brightness 90%+. Grass is a dull yellow-green (saturation
/// 30-60%, brightness 50-70%).
fn popup_yellow(c: [u8; 3]) -> f32 {
    let (max, spread) = value_and_spread(c);
    if max < 179 || spread * 5 < max * 3 {
        return 0.0;
    }
    let (h, s, v) = crate::text::hsv(c);
    if !(45.0..=65.0).contains(&h) {
        return 0.0;
    }
    ((s - 0.6) / 0.15).clamp(0.0, 1.0) * ((v - 0.7) / 0.15).clamp(0.0, 1.0)
}

/// The money list's white and yellow letters dark on light, with rows that
/// go down to the right by `tilt` pixels a pixel made level.
pub(crate) fn money_ink(crop: &Image, tilt: f32) -> Image {
    let (w, h) = (crop.width as usize, crop.height as usize);
    let mut out = Image { width: crop.width, height: crop.height, bgra: vec![255; crop.bgra.len()] };
    for (i, p) in out.bgra.chunks_exact_mut(4).enumerate() {
        let (x, y) = (i % w, i / w + (tilt * (i % w) as f32) as usize);
        if y < h {
            let from = &crop.bgra[(y * w + x) * 4..][..4];
            p[..3].fill(255 - from[2].min(from[1]));
        }
    }
    out
}

/// The least share of a pop-up word's box in its layer's colour: letters
/// fill a good part of their box, a faded word of another colour none.
const POPUP_OWN_INK: f32 = 0.08;

/// The pop-up band ([x, y, w, h], 1080p): the sharp pop-up pictures' box.
pub const POPUP_RECT: [f32; 4] = [0.3, 0.62, 0.4, 0.14];

/// Where a pop-up's older lines slide out of the band, read as they are while
/// one is up. The rest of the "center" region isn't read by itself: what else
/// shows there (GETTING REVIVED, a round's end) the full-screen read has, and
/// in 23 games no event, name or number came from there alone (2026-12-26).
const BELOW_POPUP: [f32; 4] = [0.28, 0.735, 0.42, 0.085];

/// The pop-up title's slant: its letters lean right 0.2 px per px of height
/// (11 degrees, the same in every pop-up of the test set, 2026-12-06).
const POPUP_TITLE_SLANT: f32 = 0.2;
/// The title's letters are this tall, a fraction of the band's height (22 of
/// 151 rows at 1080p, white title and team-coloured name alike).
const POPUP_TITLE_H: f32 = 22.0 / 151.0;

/// How many pixels of each row of a pop-up band are of a colour, in the middle
/// of the band, where every title is.
fn row_ink(crop: &Image, colour: Colour) -> Vec<f32> {
    let w = crop.width as usize;
    let count = |row: &[u8]| {
        let mut n = 0;
        colour.each(&row[w / 5 * 4..w * 4 / 5 * 4], |_, v| n += (v > 0.5) as u32);
        n as f32
    };
    crop.bgra.chunks_exact(w * 4).map(count).collect()
}

/// The title's letters in a pop-up band crop: their top row and how many
/// rows they take. The title is drawn higher while you are dead (row 31 of
/// 151 at 1080p, 50 alive), so it is found in the picture. A row of letters
/// is a block of ink exactly as tall as they are, with none just above and
/// just below it: the block that stands out most, for its white title word
/// and its team-coloured name each on its own (a wall in one of the colours
/// hides that one only).
fn popup_title_rows(crop: &Image) -> (usize, usize) {
    let h = crop.height as usize;
    let tall = (POPUP_TITLE_H * h as f32).round() as usize;
    let edge = (tall / 7).max(1);
    let layers = [row_ink(crop, WHITE), row_ink(crop, TEAM)];
    let mean = |ink: &[f32], a: usize, b: usize| ink[a..b].iter().sum::<f32>() / (b - a) as f32;
    let stands_out = |y: usize| -> f32 {
        layers
            .iter()
            .map(|ink| {
                // One row either side is left out: letters' edges are blurred.
                let inside = mean(ink, y, y + tall);
                let more = (inside - mean(ink, y - 1 - edge, y - 1).max(mean(ink, y + tall + 1, y + tall + 1 + edge))).max(0.0);
                more * more / inside.max(1.0)
            })
            .sum()
    };
    let top = (edge + 1..h.saturating_sub(tall + edge + 1)).max_by(|&a, &b| stands_out(a).total_cmp(&stands_out(b))).unwrap_or(0);
    (top, tall)
}

/// A pop-up score line's yellow, fresh or fading.
pub fn is_score_yellow(c: [u8; 3]) -> bool {
    let (max, spread) = value_and_spread(c);
    if max < 110 || spread * 20 < max * 9 {
        return false;
    }
    let (h, s, v) = crate::text::hsv(c);
    (38.0..=70.0).contains(&h) && s > 0.45 && v > 0.43
}

/// The score line's letters, in band heights like the title's: how far under
/// the title's top they start, and how tall they are.
const POPUP_SCORE_DY: f32 = 43.0 / 151.0;
const POPUP_SCORE_H: f32 = 15.0 / 151.0;
/// The least yellow ink a row of the score line has on either side of its
/// divider, a share of the band's width. In 90 pictures taken while dead:
/// yours 0.017 and more (0.002-0.007 as it fades out), a watched teammate's
/// under 0.001 (20 games, 2026-12-22).
const POPUP_SCORE_INK: f32 = 0.005;

/// Whether the pop-up's yellow score line is drawn under its title ("ELIMINATION
/// | +250"): yellow ink at its place, on both sides of the divider in the
/// middle, and none just above and below it. Told from the picture, for a
/// faint line shows long after it can be read.
fn popup_score_line(crop: &Image, title_top: usize) -> bool {
    let (w, h) = (crop.width as usize, crop.height as usize);
    let rows = |f: f32| (f * h as f32).round() as usize;
    let (tall, slack) = (rows(POPUP_SCORE_H), rows(3.0 / 151.0));
    let yellow = |i: usize| is_score_yellow([crop.bgra[i + 2], crop.bgra[i + 1], crop.bgra[i]]);
    let at = title_top + rows(POPUP_SCORE_DY);
    // Each row's yellow left and right of the divider, for the rows looked at.
    let from = at.saturating_sub(2 * slack + 1).min(h);
    let sides = [(w / 5, w / 2), (w / 2, w * 4 / 5)]
        .map(|(x0, x1)| (from..(at + tall + 2 * slack + 1).min(h)).map(|y| (x0..x1).filter(|x| yellow((y * w + x) * 4)).count()).collect::<Vec<_>>());
    (at.saturating_sub(slack)..=at + slack).any(|y| {
        sides.iter().all(|on| {
            let ink = |a: usize, b: usize| {
                let b = b.min(h);
                let a = a.min(b);
                on[a - from..b - from].iter().sum::<usize>() as f32 / (b - a).max(1) as f32 / w as f32
            };
            let around = ink(y.saturating_sub(slack + 1), y - 1).max(ink(y + tall + 1, y + tall + 1 + slack));
            ink(y, y + tall) - around >= POPUP_SCORE_INK
        })
    })
}

/// The pop-up band crop with its title row ("ELIMINATED [TAG] NAME") stood
/// upright. Slanted and heavy, its letters read as junk ("fliMWATfD") or
/// not at all; the score lines under it are upright already and stay as
/// they are.
/// The pop-up band, title upright, cut at exactly the pixels its sharp
/// picture is pasted into (`feedpics::pixels`, which rounds). Cut from
/// POPUP_RECT as is, the crop starts one row higher (669 of 1080, not 670):
/// a row of video, and the name went unread over some of it (Monaco 17:16
/// R1 3:24, 2026-12-08). The half pixel keeps the cut from falling a row
/// short.
pub fn popup_band(img: &Image, scale: f32) -> Image {
    let crop = popup_crop(img, scale);
    upright_title(&crop, popup_title_rows(&crop), false)
}

fn popup_crop(img: &Image, scale: f32) -> Image {
    let (x0, y0, x1, y1) = crate::feedpics::pixels(crate::feedpics::POPUP_BOX, img.width, img.height);
    let (w, h) = (img.width as f32, img.height as f32);
    let rect = [(x0 as f32 + 0.5) / w, (y0 as f32 + 0.5) / h, (x1 - x0) as f32 / w, (y1 - y0) as f32 / h];
    hud_crop(img, rect, scale, hud_anchor("center"))
}

/// A crop of the pop-up band with its title row, wherever it is drawn
/// (`popup_title_rows`), stood upright: each row moved by whole pixels, or,
/// `smooth`, by exactly as much as it leans.
fn upright_title(crop: &Image, (top, tall): (usize, usize), smooth: bool) -> Image {
    let (w, h) = (crop.width as usize, crop.height as usize);
    if std::env::var("FR_POPUP_DEBUG").is_ok() {
        eprintln!("popup title at row {top} of {h}");
    }
    // Their middle row, which stays where it is.
    let mid = top as f32 + (tall - 1) as f32 / 2.0;
    let reach = 1.1 * tall as f32;
    let (y0, y1) = ((mid - reach).max(0.0) as usize, ((mid + reach).round() as usize).min(h));
    let mut out = crop.clone();
    for y in y0..y1 {
        let by = POPUP_TITLE_SLANT * (mid - y as f32);
        let whole = if smooth { by.floor() } else { by.round() };
        let part = if smooth { by - whole } else { 0.0 };
        if part == 0.0 {
            // Moved by whole pixels; the edge's own repeat.
            let (from, to) = (&crop.bgra[y * w * 4..][..w * 4], &mut out.bgra[y * w * 4..][..w * 4]);
            for (x, p) in to.chunks_exact_mut(4).enumerate() {
                let a = (x as isize + whole as isize).clamp(0, w as isize - 1) as usize * 4;
                p.copy_from_slice(&from[a..a + 4]);
            }
            continue;
        }
        for x in 0..w {
            let at = |k: isize| (y * w + (x as isize + whole as isize + k).clamp(0, w as isize - 1) as usize) * 4;
            let (d, a, b) = ((y * w + x) * 4, at(0), at(1));
            for c in 0..4 {
                out.bgra[d + c] = (crop.bgra[a + c] as f32 * (1.0 - part) + crop.bgra[b + c] as f32 * part).round() as u8;
            }
        }
    }
    out
}

/// The words of the red bar along the bottom while you are dead, and how many rows
/// each of theirs is made into.
const BAR_RECT: [f32; 4] = [0.25, 0.925, 0.5, 0.075];
const BAR_SCALE: f32 = 2.0;
/// Their letters are narrow and heavy: Windows misses fewer of them made this much
/// wider. (No wider: Windows 10 reads no picture over 2600 across.)
const BAR_WIDER: f32 = 1.3;
/// They lean as a pop-up's title does. It is how they are drawn: the bar is the same
/// with the HUD's corners slanted and flat (2026-12-28 and 2026-12-06).
const BAR_LEAN: f32 = POPUP_TITLE_SLANT;
/// How bright they are in a crop of a video's frame: none of a letter, and all of it.
/// The clan tag in its box beside a name is dimmer, and so is the red.
const BAR_INK: [f32; 2] = [188.0, 251.0];

/// The words of the red bar of a prepared frame, black on white and upright.
fn bar_words(img: &Image) -> Image {
    let crop = hud_crop(img, BAR_RECT, BAR_SCALE, Some([0.5, 1.0]));
    let (w, h) = (crop.width as usize, crop.height as usize);
    let wide = (w as f32 * BAR_WIDER) as usize;
    let mut out = vec![255u8; wide * h * 4];
    for (y, (row, to)) in crop.bgra.chunks_exact(w * 4).zip(out.chunks_exact_mut(wide * 4)).enumerate() {
        let ink: Vec<f32> = row.chunks_exact(4).map(|p| (0.114 * p[0] as f32 + 0.587 * p[1] as f32 + 0.299 * p[2] as f32 - BAR_INK[0]) / (BAR_INK[1] - BAR_INK[0])).map(|v| v.clamp(0.0, 1.0)).collect();
        let lean = BAR_LEAN * ((h as f32 - 1.0) / 2.0 - y as f32);
        for (x, p) in to.chunks_exact_mut(4).enumerate() {
            let at = ((x as f32 + 0.5) / BAR_WIDER - 0.5 + lean).clamp(0.0, (w - 1) as f32);
            let (a, part) = (at as usize, at.fract());
            p[..3].fill((255.0 * (1.0 - ink[a] * (1.0 - part) - ink[(a + 1).min(w - 1)] * part)) as u8);
        }
    }
    Image { width: wide as u32, height: h as u32, bgra: out }
}

/// What the red bar of a prepared frame says. Only the words: where they stand is
/// told as in the wider picture.
pub fn recognize_bar(ocr: &Ocr, img: &Image) -> Result<Vec<OcrLine>> {
    ocr.recognize(&bar_words(img), BAR_RECT, BAR_SCALE, img.width, img.height)
}

/// The same bar as it is, for what isn't in its big white letters: the small
/// "[Space] Respawn", and words still fading in.
pub fn recognize_bar_plain(ocr: &Ocr, img: &Image) -> Result<Vec<OcrLine>> {
    ocr.recognize(&hud_crop(img, BAR_RECT, BAR_SCALE, Some([0.5, 1.0])), BAR_RECT, BAR_SCALE, img.width, img.height)
}

/// The three images the pop-up is read from: white, yellow and team ink,
/// each over a faded copy of the band crop.
pub fn popup_layer_images(crop: &Image) -> [Image; 3] {
    let inks = [WHITE, YELLOW, TEAM].map(|c| crop.ink_of(c));
    std::array::from_fn(|i| popup_layer_image(crop, &inks[i], i))
}

/// `ink`: the band's ink of that layer's colour.
fn popup_layer_image(crop: &Image, ink: &Image, layer: usize) -> Image {
    // (Clan tags stand in the team's layer only.)
    let boxes = if layer == 2 { tag_boxes(ink) } else { Vec::new() };
    ink_over_faded(crop, ink, &boxes)
}

/// Whether there is ink enough for a word anywhere in these rows of an ink picture: so
/// many dark pixels in one patch of it. The least any word read had was twice this
/// (2 games' pop-ups, 3,300 pictures, 2026-12-26). Not for the kill feed: what is read
/// there of a line with no ink yet is why it gets its second look.
fn holds_a_word(ink: &Image, rows: std::ops::Range<usize>) -> bool {
    const PATCH: (usize, usize) = (48, 32);
    const LEAST: u32 = 16;
    let w = ink.width as usize;
    let mut patches = vec![0u32; w.div_ceil(PATCH.0)];
    for some in ink.bgra[rows.start * w * 4..rows.end * w * 4].chunks(PATCH.1 * w * 4) {
        patches.fill(0);
        for row in some.chunks_exact(w * 4) {
            for (n, part) in patches.iter_mut().zip(row.chunks(PATCH.0 * 4)) {
                *n += part.chunks_exact(4).map(|p| (p[0] < 128) as u32).sum::<u32>();
            }
        }
        if patches.iter().any(|n| *n >= LEAST) {
            return true;
        }
    }
    false
}

/// The centre pop-up read one colour at a time: its white title, its yellow
/// score lines and the team-coloured name, each as ink over a faded copy of
/// the band, then put back together row by row. Read as one picture, a busy
/// background (grass, coins, a bright wall) hid the pop-up from Windows OCR
/// altogether, and each name is one colour (2026-12-06).
pub fn recognize_popup_layers(ocr: &Ocr, img: &Image, scale: f32) -> Result<Vec<OcrLine>> {
    let crop = popup_crop(img, scale);
    let (title, tall) = popup_title_rows(&crop);
    let paid = popup_score_line(&crop, title);
    let mut words = popup_words(ocr, img, scale, &upright_title(&crop, (title, tall), false), (title, tall), false)?;
    // Rows: words whose middles are less than half a title's height apart.
    words.sort_by(|a, b| (a.y + a.h / 2.0).partial_cmp(&(b.y + b.h / 2.0)).unwrap());
    let mut rows: Vec<Vec<OcrWord>> = Vec::new();
    for w in words {
        match rows.last_mut() {
            Some(r) if (r[0].y + r[0].h / 2.0 - (w.y + w.h / 2.0)).abs() < 0.012 => r.push(w),
            _ => rows.push(vec![w]),
        }
    }
    // The title's line stands where its letters do (a word's box can be a
    // few pixels off), and tells whether its score line is there.
    let (y0, y1) = title_y(&crop, (title, tall));
    Ok(rows
        .into_iter()
        .map(|mut r| {
            r.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap());
            let mut l = OcrLine::from_words(r);
            if (y0..y1).contains(&l.cy()) {
                l.words.iter_mut().for_each(|w| (w.y, w.h) = (y0, y1 - y0));
                l.paid = Some(paid);
            }
            l
        })
        .collect())
}

/// The words of a pop-up picture's title read a second way, for one the first
/// read gave no name of (`crate::postmatch::name_assists`): stood upright
/// smoothly, and the title's own strip instead of the whole band. Windows OCR
/// passes over a sharp word now and then, another one with every small change
/// to the picture: on all pictures no way loses fewer than the first, and of
/// 17 tried on the 66 pop-ups of the key it read no whole title of, this one
/// read the most, 29 (20 games, 2026-12-22).
pub fn read_title_again(ocr: &Ocr, img: &Image, scale: f32) -> Result<Vec<OcrWord>> {
    let crop = popup_crop(img, scale);
    let rows = popup_title_rows(&crop);
    let (y0, y1) = title_y(&crop, rows);
    let mut words = popup_words(ocr, img, scale, &upright_title(&crop, rows, true), rows, true)?;
    words.retain(|w| (y0..y1).contains(&(w.y + w.h / 2.0)));
    words.iter_mut().for_each(|w| (w.y, w.h) = (y0, y1 - y0));
    Ok(words)
}

/// The top and the bottom of the title's letters on the screen.
fn title_y(crop: &Image, (title, tall): (usize, usize)) -> (f32, f32) {
    let y = |row: usize| POPUP_RECT[1] + row as f32 / crop.height as f32 * POPUP_RECT[3];
    (y(title), y(title + tall))
}

/// The words of a pop-up band crop with its title upright, each colour read
/// on its own. `strip`: the title's rows only.
fn popup_words(ocr: &Ocr, img: &Image, scale: f32, crop: &Image, (title, tall): (usize, usize), strip: bool) -> Result<Vec<OcrWord>> {
    const PAD: u32 = 16;
    let rect = POPUP_RECT;
    // The rows read.
    let room = tall / 8;
    let (top, end) = if strip { (title.saturating_sub(room), (title + tall + room).min(crop.height as usize)) } else { (0, crop.height as usize) };
    let pad = PAD as f32 / scale;
    let prect = [rect[0] - pad / img.width as f32, rect[1] + (top as f32 / scale - pad) / img.height as f32, 0.0, 0.0];
    let (cw, ch) = (crop.width as f32, crop.height as f32);
    // Share of a word's box drawn in a colour: the faded background keeps
    // the other colours' words readable in every layer, so a word's colour is
    // told by its pixels, not by the layer it was read in.
    let share = |f: fn([u8; 3]) -> f32, x: f32, y: f32, w: f32, h: f32| {
        let (x0, y0) = (x.max(0.0) as u32, y.max(0.0) as u32);
        let (x1, y1) = (((x + w) as u32).min(crop.width), ((y + h) as u32).min(crop.height));
        let mut on = 0usize;
        for yy in y0..y1 {
            for xx in x0..x1 {
                let i = ((yy * crop.width + xx) * 4) as usize;
                on += (f([crop.bgra[i + 2], crop.bgra[i + 1], crop.bgra[i]]) > 0.5) as usize;
            }
        }
        on as f32 / ((x1.saturating_sub(x0)) * (y1.saturating_sub(y0))).max(1) as f32
    };
    let mut words: Vec<OcrWord> = Vec::new();
    let mut white: Vec<OcrWord> = Vec::new();
    let mut white_title = false;
    for (li, colour) in [WHITE, YELLOW, TEAM].into_iter().enumerate() {
        let ink = crop.ink_of(colour);
        if li == 0 {
            let near = title.saturating_sub(tall / 2)..(title + tall * 3 / 2).min(crop.height as usize);
            white_title = holds_a_word(&ink, near);
        }
        // A word is kept only for this colour in its box, or, in the title, for white.
        if !holds_a_word(&ink, 0..crop.height as usize) && !(li > 0 && white_title) {
            continue;
        }
        let mut layer = popup_layer_image(crop, &ink, li);
        if strip {
            let row = layer.width as usize * 4;
            (layer.bgra, layer.height) = (layer.bgra[top * row..end * row].to_vec(), (end - top) as u32);
        }
        for l in ocr.recognize(&layer.padded(PAD), prect, scale, img.width, img.height)? {
            for mut w in l.words {
                let x = (w.x - rect[0]) / rect[2] * cw;
                let y = (w.y - rect[1]) / rect[3] * ch;
                let (ww, wh) = (w.w / rect[2] * cw, w.h / rect[3] * ch);
                let own = share(colour.of, x, y, ww, wh);
                if std::env::var("FR_POPUP_DEBUG").is_ok() {
                    eprintln!("popup layer {li}: {:?} own ink {own:.2}{}", w.text, if own < POPUP_OWN_INK { " (dropped)" } else { "" });
                }
                w.rgb = word_colour(crop, x, y, ww, wh);
                let in_title = (title as f32..(title + tall) as f32).contains(&(y + wh / 2.0));
                if own >= POPUP_OWN_INK {
                    words.push(w);
                } else if in_title && share(popup_white, x, y, ww, wh) >= POPUP_OWN_INK {
                    white.push(w);
                }
            }
        }
    }
    // The title's white word ("ASSIST"), as sharp in the other layers as in
    // its own, where Windows OCR passes over it now and then: taken from them
    // where its own gave nothing. A name's letters are its own layer's only.
    for w in white {
        let same_place = |o: &OcrWord| o.x < w.x + w.w && w.x < o.x + o.w && (o.y + o.h / 2.0 - (w.y + w.h / 2.0)).abs() < 0.012;
        if !words.iter().any(same_place) {
            words.push(w);
        }
    }
    Ok(words)
}

/// Team text colours' hues (degrees): your team's blue, the enemies' orange,
/// pink and purple, and the enemy's red in two-team modes (TDM, Power Shift,
/// Breakpoint; TDM 2026-12-04: "Dihkxdec90" at hue 347-350). Killfeed names
/// are drawn in these and nothing else.
const TEAM_HUES: [(f32, f32); 6] = [(180.0, 215.0), (18.0, 45.0), (300.0, 335.0), (255.0, 300.0), (335.0, 360.0), (0.0, 10.0)];

/// A word colour (as `word_colour` measures it) that is a team's.
pub fn is_team_colour(c: [u8; 3]) -> bool {
    team_ink(c) >= 0.5
}

/// How much a pixel looks like team-coloured HUD text, 0..1: a saturated,
/// bright pixel in one of the team hues.
fn team_ink(c: [u8; 3]) -> f32 {
    let (max, spread) = value_and_spread(c);
    if max < 103 || spread * 2 < max {
        return 0.0;
    }
    let (h, s, v) = crate::text::hsv(c);
    if !TEAM_HUES.iter().any(|(a, b)| h >= *a && h <= *b) {
        return 0.0;
    }
    // Tuned on 313 killfeed frames (2026-12-01): lower thresholds bloat the
    // strokes, which Windows OCR reads worse.
    ((s - 0.5) / 0.12).clamp(0.0, 1.0) * ((v - 0.4) / 0.3).clamp(0.0, 1.0)
}

impl Image {
    /// Team-coloured text as dark ink on white, everything else white. The
    /// killfeed is drawn straight over the game, and a busy background (a
    /// crowd, foliage, a bright sky) hides its names from OCR; the names'
    /// colours don't change with the background.
    pub fn team_ink(&self) -> Image {
        self.ink_of(TEAM)
    }

    /// How much each pixel is of a colour (0..1), as dark ink on white.
    fn ink_of(&self, colour: Colour) -> Image {
        let mut out = vec![255; self.bgra.len()];
        colour.each(&self.bgra, |i, v| out[i * 4..i * 4 + 3].fill(255 - (v * 255.0) as u8));
        Image { width: self.width, height: self.height, bgra: out }
    }
}

/// Clan-tag boxes in a team-ink image, as (x0, y0, x1, y1) pixels: a
/// piece of ink whose top and bottom are straight lines and which has
/// other ink (the tag's letters) inside it.
fn tag_boxes(ink: &Image) -> Vec<(usize, usize, usize, usize)> {
    let (w, h) = (ink.width as usize, ink.height as usize);
    let on: Vec<bool> = ink.bgra.chunks_exact(4).map(|p| p[0] < 128).collect();
    let (label, pieces) = ink_pieces(&on, w, h);
    pieces
        .iter()
        .enumerate()
        .filter(|&(k, &(x0, y0, x1, y1))| {
            let id = k as u32 + 1;
            // A tag box is wider than tall; a bold letter (R, e) is taller.
            if x1 - x0 < 12 || y1 - y0 < 10 || x1 - x0 < y1 - y0 {
                return false;
            }
            let line = |y: usize| (x0..=x1).filter(|x| label[y * w + x] == id).count() * 10 >= (x1 - x0 + 1) * 6;
            let holds_ink = (y0 + 3..y1.saturating_sub(2)).any(|y| (x0 + 3..x1.saturating_sub(2)).any(|x| on[y * w + x] && label[y * w + x] != id));
            // Blur softens the outermost row of an edge: one of the first
            // few rows must be straight.
            (y0..=y0 + 3).any(line) && (y1 - 3..=y1).any(line) && holds_ink
        })
        .map(|(_, b)| *b)
        .collect()
}

/// Connected pieces of `on` pixels: each pixel's piece number (0 = off,
/// else index + 1) and each piece's box (x0, y0, x1, y1).
pub(crate) fn ink_pieces(on: &[bool], w: usize, h: usize) -> (Vec<u32>, Vec<(usize, usize, usize, usize)>) {
    let mut label = vec![0u32; w * h];
    let mut pieces: Vec<(usize, usize, usize, usize)> = Vec::new();
    let mut stack = Vec::new();
    // (Most of a picture has none: a stretch of 32 without is passed over at once.)
    let some = on.chunks(32).enumerate().filter(|(_, part)| part.iter().fold(false, |a, b| a | b)).flat_map(|(n, part)| n * 32..n * 32 + part.len());
    for start in some {
        if !on[start] || label[start] != 0 {
            continue;
        }
        let id = pieces.len() as u32 + 1;
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
        stack.push(start);
        label[start] = id;
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            for (dx, dy) in [(-1i32, 0i32), (1, 0), (0, -1), (0, 1)] {
                let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                    continue;
                }
                let j = ny as usize * w + nx as usize;
                if on[j] && label[j] == 0 {
                    label[j] = id;
                    stack.push(j);
                }
            }
        }
        pieces.push((x0, y0, x1, y1));
    }
    (label, pieces)
}

/// The feed's lines are this far apart, in heights of its crop.
const ROW_SPACING: f32 = 0.2226;
/// A name's letters are 11.5 to 15 lines of the 1080p frame tall, a clan
/// tag's 8.5 to 9.5 (4,600 words of 20 games' pictures, 2026-12-22).
const NAME_TALL: f32 = 13.0 / 1080.0;
const TAG_LETTERS: f32 = 10.5 / 1080.0;
/// So much ink unread where a line ends can be the end of a name (pixels of the crop).
const UNREAD_INK: usize = 100;

/// The five team colours as the kill feed draws its letters (in a crop with
/// `hud_crop`'s contrast).
const LETTER_COLOURS: [[f32; 3]; 5] = [[0.0, 150.0, 211.0], [255.0, 127.0, 1.0], [255.0, 47.0, 173.0], [123.0, 51.0, 225.0], [225.0, 16.0, 50.0]];

impl Image {
    /// The feed's letters told from what is behind them, as dark ink on white:
    /// how far each pixel is on the way from what is behind it to a team's
    /// letter colour. A sky, a fire or a stripe of a team's own colour is its
    /// own background and gives no ink. Behind a pixel is its column's middle
    /// value over one line's spacing: letters cover less than half of it.
    /// Only in the columns `cols`; white elsewhere.
    fn lifted_ink(&self, cols: std::ops::Range<usize>) -> Image {
        // Rows that share one background, and the rows looked at for it.
        const STEP: usize = 8;
        const EVERY: usize = 3;
        let (w, h) = (self.width as usize, self.height as usize);
        let half = (h as f32 * ROW_SPACING / 2.0).round() as usize;
        let mut out = self.clone();
        out.bgra.chunks_exact_mut(4).for_each(|p| p[..3].fill(255));
        if h <= 2 * half + 1 {
            return out;
        }
        let cols = cols.start.min(cols.end)..cols.end;
        let mut rows: Vec<Vec<u8>> = vec![Vec::new(); 2 * half / EVERY + 1];
        for top in (0..h).step_by(STEP) {
            let from = (top + STEP / 2).saturating_sub(half).min(h - 1 - 2 * half);
            for (row, y) in rows.iter_mut().zip((from..).step_by(EVERY)) {
                row.clear();
                row.extend_from_slice(&self.bgra[(y * w + cols.start) * 4..(y * w + cols.end) * 4]);
            }
            let mid = middle_row(&mut rows);
            for x in cols.clone() {
                let behind: [f32; 3] = std::array::from_fn(|c| mid[(x - cols.start) * 4 + 2 - c] as f32);
                let ways: [([f32; 3], f32); 5] = LETTER_COLOURS.map(|t| {
                    let v: [f32; 3] = std::array::from_fn(|c| t[c] - behind[c]);
                    (v, v.iter().map(|d| d * d).sum())
                });
                for y in top..(top + STEP).min(h) {
                    let i = (y * w + x) * 4;
                    let p: [f32; 3] = std::array::from_fn(|c| self.bgra[i + 2 - c] as f32 - behind[c]);
                    let off: f32 = p.iter().map(|d| d * d).sum();
                    if off < 200.0 {
                        continue;
                    }
                    let mut ink = 0f32;
                    for (v, far) in &ways {
                        // The background is this colour itself: nothing to tell.
                        if *far < 900.0 {
                            continue;
                        }
                        let on = (p[0] * v[0] + p[1] * v[1] + p[2] * v[2]) / far;
                        if on <= 0.45 {
                            continue;
                        }
                        // Off the way between the two: another colour.
                        let aside = ((off - on * on * far).max(0.0) / far).sqrt();
                        ink = ink.max(((on - 0.45) / 0.3).min(1.0) * ((0.45 - aside) / 0.15).clamp(0.0, 1.0));
                    }
                    out.bgra[i..i + 3].fill(255 - (ink * 255.0) as u8);
                }
            }
        }
        out
    }
}

/// The middle value of every column of `rows`, sorted column by column (whole
/// rows at once: the processor does 16 columns in one step).
fn middle_row(rows: &mut [Vec<u8>]) -> &[u8] {
    let mid = rows.len() / 2;
    for sorted in 0..=mid {
        for i in 1..rows.len() - sorted {
            let (a, b) = rows.split_at_mut(i);
            for (p, q) in a[i - 1].iter_mut().zip(b[0].iter_mut()) {
                (*p, *q) = ((*p).min(*q), (*p).max(*q));
            }
        }
    }
    &rows[mid]
}

/// The kill feed cut from a frame, for all that is read from it.
struct FeedCrop {
    rect: [f32; 4],
    scale: f32,
    crop: Image,
    /// Its team ink, and the clan-tag boxes in it.
    ink: Image,
    boxes: Vec<(usize, usize, usize, usize)>,
}

/// See `FeedCrop::recognize`.
pub fn recognize_killfeed_ink(ocr: &Ocr, img: &Image, rect: [f32; 4], scale: f32) -> Result<Vec<OcrLine>> {
    FeedCrop::new(img, rect, scale).recognize(ocr, img)
}

/// See `FeedCrop::fill_missing_names`.
pub fn fill_missing_names(ocr: &Ocr, img: &Image, rect: [f32; 4], scale: f32, lines: &mut [OcrLine]) {
    FeedCrop::new(img, rect, scale).fill_missing_names(ocr, img, lines)
}

impl FeedCrop {
    fn new(img: &Image, rect: [f32; 4], scale: f32) -> Self {
        let crop = hud_crop(img, rect, scale, hud_anchor("killfeed"));
        let ink = crop.team_ink();
        let boxes = tag_boxes(&ink);
        Self { rect, scale, crop, ink, boxes }
    }

    /// The killfeed read from its team-coloured ink, with each word's colour
    /// taken from the original crop. Clan-tag boxes are blanked: beside one,
    /// the text reader reads neither the tag nor the name ("[YPCVP] Gmisszv"
    /// gave nothing, 2026-12-05).
    fn recognize(&self, ocr: &Ocr, img: &Image) -> Result<Vec<OcrLine>> {
        self.read_ink(ocr, img, &self.ink, &self.boxes)
    }

    fn read_ink(&self, ocr: &Ocr, img: &Image, ink: &Image, boxes: &[(usize, usize, usize, usize)]) -> Result<Vec<OcrLine>> {
        const PAD: u32 = 16;
        let Self { rect, scale, crop, .. } = self;
        let ink = ink_over_faded(crop, ink, boxes).padded(PAD);
        let pad = PAD as f32 / scale;
        let prect = [rect[0] - pad / img.width as f32, rect[1] - pad / img.height as f32, 0.0, 0.0];
        let mut lines = ocr.recognize(&ink, prect, *scale, img.width, img.height)?;
        let (cw, ch) = (crop.width as f32, crop.height as f32);
        for l in &mut lines {
            for w in &mut l.words {
                let x = (w.x - rect[0]) / rect[2] * cw;
                let y = (w.y - rect[1]) / rect[3] * ch;
                w.rgb = word_colour(crop, x, y, w.w / rect[2] * cw, w.h / rect[3] * ch);
                w.clear = word_clear(img, w);
            }
        }
        Ok(lines)
    }

    /// Whether a line shows of which a name was not read: one name read and
    /// the other not, or, where every line ends, ink where nothing was read.
    fn name_unread(&self, lines: &[OcrLine]) -> bool {
        let edge = crate::detector::FEED_RIGHT_EDGE;
        let words = || lines.iter().flat_map(|l| &l.words);
        let named = || words().filter(|w| w.text == crate::detector::NO_KILLER || (has_letters(w) && w.h > TAG_LETTERS && w.rgb.is_some_and(is_team_colour)));
        let row = |a: &OcrWord, b: &OcrWord| (a.cy() - b.cy()).abs() < a.h.max(b.h) * 0.7;
        // (A name's own words stand closer than the icon and the arrow are wide.)
        let apart = |a: &OcrWord, b: &OcrWord| b.x - (a.x + a.w) > a.h * 9.0 / 16.0 * 2.0;
        let half = named().any(|w| !named().any(|o| row(o, w) && (apart(o, w) || apart(w, o))));
        if half {
            return true;
        }
        let (w, h) = (self.crop.width as usize, self.crop.height as usize);
        let to_x = |f: f32| ((f - self.rect[0]) / self.rect[2] * w as f32).max(0.0) as usize;
        let (x0, x1) = (to_x(edge - 0.015), to_x(edge + 0.02).min(w));
        let ink = self.crop.lifted_ink(x0..x1);
        let rows: Vec<usize> = (0..h)
            .map(|y| {
                let at = self.rect[1] + y as f32 / h as f32 * self.rect[3];
                if words().any(|o| has_letters(o) && o.x + o.w > edge - 0.015 && at > o.y - o.h * 0.4 && at < o.y + o.h * 1.4) {
                    return 0;
                }
                (x0..x1).filter(|x| ink.bgra[(y * w + x) * 4] < 128).count()
            })
            .collect();
        rows.windows((h as f32 * NAME_TALL / self.rect[3]) as usize).any(|r| r.iter().sum::<usize>() >= UNREAD_INK)
    }

    /// A word's colour where its letters are solid in the lifted ink: `word_colour`
    /// can't tell them from a background in a team's colour.
    fn colour_of_ink(&self, ink: &Image, o: &OcrWord) -> Option<[u8; 3]> {
        let (w, h) = (self.crop.width as f32, self.crop.height as f32);
        let to = |f: f32, at: f32, of: f32, n: f32| ((f - at) / of * n).clamp(0.0, n) as usize;
        let (x0, x1) = (to(o.x, self.rect[0], self.rect[2], w), to(o.x + o.w, self.rect[0], self.rect[2], w));
        let (y0, y1) = (to(o.y, self.rect[1], self.rect[3], h), to(o.y + o.h, self.rect[1], self.rect[3], h));
        let mut c: [Vec<u8>; 3] = Default::default();
        for i in (y0..y1).flat_map(|y| (x0..x1).map(move |x| (y * w as usize + x) * 4)) {
            if ink.bgra[i] < 32 {
                (0..3).for_each(|k| c[k].push(self.crop.bgra[i + 2 - k]));
            }
        }
        let mid = c[0].len() / 2;
        (mid > 0).then(|| c.each_mut().map(|v| *v.select_nth_unstable(mid).1))
    }

    /// A second look at what the first left: names in places of the feed where
    /// nothing was read, from the lifted ink. What was read stays as it was read
    /// (an unread killer's "?" is none), and a name only counts with the other
    /// one of its line.
    fn look_again(&self, ocr: &Ocr, img: &Image, lines: &mut Vec<OcrLine>) -> Result<()> {
        if !self.name_unread(lines) {
            return Ok(());
        }
        let ink = self.crop.lifted_ink(0..self.crop.width as usize);
        let mut boxes = tag_boxes(&ink);
        // A tag's box is one line tall; a wall's ink is no box.
        boxes.retain(|b| ((b.3 - b.1) as f32) < ROW_SPACING * self.crop.height as f32 * 0.75);
        let mut again = self.read_ink(ocr, img, &ink, &boxes)?;
        for w in again.iter_mut().flat_map(|l| &mut l.words) {
            w.rgb = self.colour_of_ink(&ink, w).or(w.rgb);
            w.clear = word_clear(img, w);
        }
        let same_row = |a: &OcrWord, b: &OcrWord| (a.cy() - b.cy()).abs() < a.h.max(b.h) * 0.7;
        let empty = |n: &OcrWord| !lines.iter().flat_map(|l| &l.words).any(|w| has_letters(w) && same_row(w, n) && w.x < n.x + n.w && n.x < w.x + w.w);
        // (A tag's letters are smaller than a name's.)
        let mut found: Vec<Vec<OcrWord>> = names_of(&again);
        found.retain(|n| n.iter().any(|w| w.h > TAG_LETTERS) && n.iter().all(|w| w.rgb.is_some_and(is_team_colour) && empty(w)));
        let read = names_of(lines);
        let span = |n: &[OcrWord]| (n[0].x, n[n.len() - 1].x + n[n.len() - 1].w);
        let mut new = Vec::new();
        for n in &found {
            let (x0, x1) = span(n);
            // The icon and the arrow lie between a line's two names.
            let apart = n[0].h * 9.0 / 16.0 * 2.0;
            let others = || read.iter().chain(&found).filter(|o| same_row(&o[0], &n[0])).map(|o| span(o));
            let whole = if x1 >= crate::detector::FEED_RIGHT_EDGE { others().any(|o| o.1 < x0 - apart) } else { others().any(|o| o.1 >= crate::detector::FEED_RIGHT_EDGE && o.0 > x1 + apart) };
            if whole {
                new.push(OcrLine::from_words(n.iter().map(|w| OcrWord { again: true, ..w.clone() }).collect()));
            }
        }
        for l in lines.iter_mut() {
            let named = |w: &OcrWord| w.text == crate::detector::UNREAD_KILLER && new.iter().any(|n| same_row(&n.words[0], w) && n.words[0].x < w.x + w.w && w.x < n.words[n.words.len() - 1].x + n.words[n.words.len() - 1].w);
            if l.words.iter().any(named) {
                *l = OcrLine::from_words(l.words.iter().filter(|w| !named(w)).cloned().collect());
            }
        }
        lines.extend(new);
        Ok(())
    }
}

/// The names in what was read: words as close as one name's (`one_name`).
fn names_of(lines: &[OcrLine]) -> Vec<Vec<OcrWord>> {
    let mut names: Vec<Vec<OcrWord>> = Vec::new();
    for l in lines {
        let mut on = false;
        for w in &l.words {
            if !has_letters(w) {
                continue;
            }
            match names.last_mut() {
                Some(n) if on && w.x - (n[n.len() - 1].x + n[n.len() - 1].w) <= w.h * 9.0 / 16.0 => n.push(w.clone()),
                _ => names.push(vec![w.clone()]),
            }
            on = true;
        }
    }
    names
}

/// How clearly a coloured word stands out from what's behind it, in `img`
/// (the frame the word's place is a fraction of): `name_grade`'s contrast.
pub fn word_clear(img: &Image, w: &OcrWord) -> Option<f32> {
    let c = w.rgb?;
    Some(name_grade(img, name_box(&[w])?, c).1)
}

/// The box around a name's words (fractions of the frame), padded so some
/// of what's behind the name is always in it (a name read in part, "eels",
/// would be all ink).
pub fn name_box(ws: &[&OcrWord]) -> Option<[f32; 4]> {
    if ws.is_empty() {
        return None;
    }
    let f = |g: fn(&OcrWord) -> f32, min: bool| ws.iter().map(|w| g(w)).fold(if min { f32::MAX } else { f32::MIN }, if min { f32::min } else { f32::max });
    let (px, py) = (0.004, 0.005);
    Some([(f(|w| w.x, true) - px).max(0.0), (f(|w| w.y, true) - py).max(0.0), (f(|w| w.x + w.w, false) + px).min(1.0), (f(|w| w.y + w.h, false) + py).min(1.0)])
}

/// A box's pixels (fractions of the frame) of a BGRA frame, as RGB, and
/// the box's width in pixels.
pub fn box_pixels(img: &Image, b: [f32; 4]) -> (usize, Vec<[f32; 3]>) {
    let (w, h) = (img.width as usize, img.height as usize);
    let x0 = ((b[0] * w as f32) as usize).min(w - 1);
    let x1 = ((b[2] * w as f32).ceil() as usize).clamp(x0 + 1, w);
    let y0 = ((b[1] * h as f32) as usize).min(h - 1);
    let y1 = ((b[3] * h as f32).ceil() as usize).clamp(y0 + 1, h);
    let mut px = Vec::with_capacity((x1 - x0) * (y1 - y0));
    for y in y0..y1 {
        for x in x0..x1 {
            let i = (y * w + x) * 4;
            px.push([img.bgra[i + 2] as f32, img.bgra[i + 1] as f32, img.bgra[i] as f32]);
        }
    }
    (x1 - x0, px)
}

/// How a name in colour `c` stands out in its box: the share of the box in
/// that colour (ink; a clear name ~0.15-0.35, a faded one little) and the
/// colour's distance from the mean of the box's other pixels (contrast;
/// clear from `crate::feedstack::CLEAR_CONTRAST`).
pub fn name_grade(img: &Image, b: [f32; 4], c: [u8; 3]) -> (f32, f32) {
    let c = [c[0] as f32, c[1] as f32, c[2] as f32];
    let d = |p: &[f32; 3]| ((p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2) + (p[2] - c[2]).powi(2)).sqrt();
    let (_, px) = box_pixels(img, b);
    let ink = px.iter().filter(|p| d(p) < 60.0).count();
    let bg: Vec<&[f32; 3]> = px.iter().filter(|p| d(p) >= 100.0).collect();
    let contrast = if bg.is_empty() {
        0.0
    } else {
        let n = bg.len() as f32;
        d(&[bg.iter().map(|p| p[0]).sum::<f32>() / n, bg.iter().map(|p| p[1]).sum::<f32>() / n, bg.iter().map(|p| p[2]).sum::<f32>() / n])
    };
    (ink as f32 / px.len().max(1) as f32, contrast)
}

/// The image the text reader gets for a kill-feed crop.
/// The crop's team ink with clan-tag boxes blanked: a box right beside a
/// name hides where the name starts.
pub fn team_ink_without_tags(crop: &Image) -> Image {
    let mut ink = crop.team_ink();
    let boxes = tag_boxes(&ink);
    fill_boxes(&mut ink, &boxes, 255);
    ink
}

pub fn killfeed_reader_image(crop: &Image) -> Image {
    let ink = crop.team_ink();
    ink_over_faded(crop, &ink, &tag_boxes(&ink))
}

/// An ink image (dark ink on white) over a faded copy of its crop: OCR reads
/// the text, darkened, much better than the ink alone (it keeps the ">" and
/// the word shapes). `boxes` are blanked.
fn ink_over_faded(crop: &Image, ink: &Image, boxes: &[(usize, usize, usize, usize)]) -> Image {
    // Floor of the faded background (white = 255).
    const BG: u32 = 200;
    // By a pixel's blue, green and red together.
    let faded: [u8; 766] = std::array::from_fn(|sum| (BG + sum as u32 / 3 * (255 - BG) / 255) as u8);
    let mut bgra = vec![255; ink.bgra.len()];
    for ((to, p), o) in bgra.as_chunks_mut::<4>().0.iter_mut().zip(ink.bgra.as_chunks::<4>().0).zip(crop.bgra.as_chunks::<4>().0) {
        let v = p[0].min(faded[o[0] as usize + o[1] as usize + o[2] as usize]);
        *to = [v, v, v, 255];
    }
    let mut out = Image { width: ink.width, height: ink.height, bgra };
    fill_boxes(&mut out, boxes, 255);
    out
}

/// Paints the boxes in one grey.
fn fill_boxes(img: &mut Image, boxes: &[(usize, usize, usize, usize)], grey: u8) {
    let w = img.width as usize;
    for &(x0, y0, x1, y1) in boxes {
        for y in y0..=y1 {
            img.bgra[(y * w + x0) * 4..(y * w + x1 + 1) * 4].chunks_exact_mut(4).for_each(|p| p[..3].fill(grey));
        }
    }
}

/// Where a killer name sits on a kill-feed row read as "> Victim": the
/// team-coloured text left of the weapon icon, as (x0, x1) in pixels of
/// `crop`, between rows `y0..y1`, left of the arrow at `arrow_x`. A self-
/// elimination (skull) or a hazard (fire) has only a white icon there; a
/// killer OCR skipped (two-letter names like "IQ") still shows as ink.
pub fn killer_ink(crop: &Image, y0: u32, y1: u32, arrow_x: u32) -> Option<(u32, u32)> {
    let (w, h) = (crop.width, crop.height);
    let (y0, y1, arrow_x) = (y0.min(h), y1.min(h), arrow_x.min(w));
    let band = y1.saturating_sub(y0);
    if band < 4 || arrow_x == 0 {
        return None;
    }
    let col: Vec<u32> = (0..arrow_x)
        .map(|x| (y0..y1).filter(|&y| { let i = ((y * w + x) * 4) as usize; team_ink([crop.bgra[i + 2], crop.bgra[i + 1], crop.bgra[i]]) > 0.5 }).count() as u32)
        .collect();
    // Letters: columns with a few ink pixels, in a run broken only by the
    // gaps between letters. The rightmost run is the killer (its weapon
    // icon is white, so it leaves a gap before the arrow).
    let gap = (band / 2).max(3);
    let mut x1 = None;
    let mut x = arrow_x as i64 - 1;
    let mut last = 0u32;
    let mut ink = 0u32;
    while x >= 0 {
        let c = col[x as usize];
        if c >= 2 {
            x1.get_or_insert(x as u32);
            last = x as u32;
            ink += c;
        } else if let Some(_) = x1 {
            if last - x as u32 > gap {
                break;
            }
        }
        x -= 1;
    }
    let x1 = x1?;
    let x0 = last;
    // Big enough to be letters (a two-letter name is about a band wide), and
    // close enough to the arrow: only the weapon icon (a few bands wide) lies between.
    let wide = x1 + 1 - x0;
    (wide * 2 >= band && ink * 6 >= wide * band && arrow_x - x1 <= band * 6).then_some((x0, x1 + 1))
}

impl FeedCrop {
    /// Kill-feed rows with one name read and the other not, though it shows as
    /// ink where it belongs: that ink read again on its own, enlarged, or beside
    /// the name that was read. OCR skips short names on either side ("IQ >
    /// KuurakZazzuh"; "HotGerere > Oh", clear in nine pictures and read in none:
    /// Seoul 2026-12-04 20:32, R2 1:16-1:24). A killer still unread is "?", so the
    /// row isn't taken for a self-elimination; a victim still unread stays so.
    fn fill_missing_names(&self, ocr: &Ocr, img: &Image, lines: &mut [OcrLine]) {
        let (rect, whole) = (self.rect, &self.crop);
        // A clan tag's box is no name: blanked, its place kept.
        let blanked = std::cell::LazyCell::new(|| {
            let mut c = whole.clone();
            fill_boxes(&mut c, &self.boxes, 0);
            c
        });
        let (cw, ch) = (whole.width as f32, whole.height as f32);
        let to_x = |f: f32| ((f - rect[0]) / rect[2] * cw).max(0.0);
        let to_y = |f: f32| ((f - rect[1]) / rect[3] * ch).max(0.0);
        for n in 0..lines.len() {
            let killer = missing_killer(lines, n, whole, &to_x, &to_y);
            let Some(m) = killer.or_else(|| missing_victim(lines, n)) else { continue };
            let v = &m.known;
            // The icon shows and nobody stands left of it: a self-elimination.
            if !m.victim && nobody_there(img, rect, v) {
                let mut words = lines[n].words.clone();
                words.insert(m.at, OcrWord { letters: None, again: false, icon: Some(crate::feedicon::FeedIcon::Kill), clear: None, text: crate::detector::NO_KILLER.into(), x: (v.x - 0.05).max(rect[0]), y: v.y, w: 0.01, h: v.h, rgb: None });
                lines[n] = OcrLine::from_words(words);
                continue;
            }
            let crop: &Image = &blanked;
            let (y0, y1) = (to_y(v.y) as u32, (to_y(v.y + v.h).ceil() as u32).min(crop.height));
            let band = y1.saturating_sub(y0) as f32;
            // Left of the arrow for a killer; a victim's name is the last ink of the row.
            let until = if m.victim { cw } else { m.arrow };
            let Some((x0, x1)) = killer_ink(crop, y0, y1, until as u32) else { continue };
            if m.victim {
                // The weapon icon and the arrow lie between the two names, and
                // every victim's name ends at the same place.
                if (x0 as f32) < to_x(v.x + v.w) + 2.0 * band || (x1 as f32) < to_x(crate::detector::FEED_RIGHT_EDGE) {
                    continue;
                }
            } else if m.guessed && m.arrow - (x1 as f32) < band {
                // A weapon icon lies between the killer's name and the arrow.
                continue;
            }
            let (sx0, sy0) = ((x0 as f32 - band * 0.5).max(0.0), (y0 as f32 - band * 0.4).max(0.0));
            let (sx1, sy1) = ((x1 as f32 + band * 0.5).min(cw), (y1 as f32 + band * 0.4).min(ch));
            // Dark ink on white, enlarged, with room around it. Windows OCR won't
            // read some alone ("IQ"): those are read beside the row's other name.
            let part = |x0: f32, x1: f32, s: f32| crop.crop_scaled([x0 / cw, sy0 / ch, (x1 - x0) / cw, (sy1 - sy0) / ch], s).team_ink();
            let sub = part(sx0, sx1, 2.0).padded(24);
            let read = ocr.recognize(&sub, [0.0, 0.0, 1.0, 1.0], 1.0, sub.width, sub.height).ok().unwrap_or_default();
            let mut text = read.iter().flat_map(|l| l.words.iter()).map(|w| w.text.trim_matches(|c: char| !c.is_alphanumeric())).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ");
            if text.is_empty() && v.text.chars().filter(|c| c.is_alphanumeric()).count() >= 3 {
                let known = ((to_x(v.x) - band * 0.3).max(0.0), (to_x(v.x + v.w) + band * 0.3).min(cw));
                text = read_beside(ocr, &part, (sx0, sx1), known, band);
            }
            if text.is_empty() {
                if m.victim {
                    continue;
                }
                text = crate::detector::UNREAD_KILLER.into();
            }
            let (fx0, fx1) = (rect[0] + x0 as f32 / cw * rect[2], rect[0] + x1 as f32 / cw * rect[2]);
            let rgb = word_colour(crop, x0 as f32, y0 as f32, (x1 - x0) as f32, band);
            let mut word = OcrWord { letters: None, again: false, icon: None, clear: None, text, x: fx0, y: v.y, w: fx1 - fx0, h: v.h, rgb };
            word.clear = word_clear(img, &word);
            let mut words = lines[n].words.clone();
            words.insert(m.at, word);
            lines[n] = OcrLine::from_words(words);
        }
    }
}

/// Whether the place left of the icon of victim `v`'s row is seen empty (of
/// the arrow, for a team wiped: its line has no icon).
fn nobody_there(img: &Image, rect: [f32; 4], v: &OcrWord) -> bool {
    let crop = hud_crop(img, rect, crate::feedicon::SCALE, hud_anchor("killfeed"));
    let (x, cy) = ((v.x - rect[0]) / rect[2] * crop.width as f32, (v.cy() - rect[1]) / rect[3] * crop.height as f32);
    let team = v.text.to_uppercase().starts_with("THE ");
    crate::feedicon::nobody_left_of_icon(&crop, x, cy) || (team && crate::feedicon::nobody_left_of_arrow(&crop, x, cy))
}

/// A name of a kill-feed row that wasn't read, and what says where it is.
struct MissingName {
    victim: bool,
    /// Where it goes among the line's words.
    at: usize,
    /// The row's other name.
    known: OcrWord,
    /// The arrow's place (pixels of the crop; for a killer), and whether it
    /// was read or only guessed.
    arrow: f32,
    guessed: bool,
}

/// Where the ink of a name starting at `x` begins on rows `y0..y1`, with what
/// stands beside it less than `gap` away: its clan tag, found as a box or not
/// (thin blue lines over dark are often no closed box: "JO > [ATUFK]
/// HotGerere", Monaco 2026-12-04 18:54, R2 10:39, eight clear pictures).
fn ink_start(crop: &Image, y0: u32, y1: u32, x: u32, gap: u32) -> u32 {
    let ink = |x: u32| {
        (y0..y1.min(crop.height)).any(|y| {
            let i = ((y * crop.width + x) * 4) as usize;
            team_ink([crop.bgra[i + 2], crop.bgra[i + 1], crop.bgra[i]]) > 0.5
        })
    };
    let mut start = x.min(crop.width);
    while let Some(next) = (start.saturating_sub(gap)..start).find(|&c| ink(c)) {
        start = next;
    }
    start
}

fn has_letters(w: &OcrWord) -> bool {
    w.text.chars().any(|c| c.is_alphanumeric())
}

/// The words as one name, if they stand as close as one name's do ("Hi
/// rahkMis", "The High Notes"); a clan tag or another name is further off. A
/// team's name begins at its "The": before it stands the team's sign, read as
/// a letter or not ("O The High Notes", Skyway 2026-12-04 20:57, R1 5:23).
fn one_name(words: &[OcrWord]) -> Option<OcrWord> {
    let words = match words {
        [sign, name @ ..] if sign.text.chars().count() == 1 && name.first().is_some_and(|w| w.text.eq_ignore_ascii_case("The")) => name,
        _ => words,
    };
    let mut named = words.iter().filter(|w| has_letters(w));
    let mut name = named.next()?.clone();
    for w in named {
        // (A row's height is as wide as it is high in 16:9 pixels.)
        if w.x - (name.x + name.w) > name.h * 9.0 / 16.0 {
            return None;
        }
        name.w = w.x + w.w - name.x;
        name.text = format!("{} {}", name.text, w.text);
    }
    Some(name)
}

/// Line `n` is "> Victim": nothing read left of the arrow.
fn missing_killer(lines: &[OcrLine], n: usize, crop: &Image, to_x: &dyn Fn(f32) -> f32, to_y: &dyn Fn(f32) -> f32) -> Option<MissingName> {
    let l = &lines[n];
    let m = match l.words.iter().position(|w| w.text.contains('>')) {
        Some(i) => {
            if l.words[..i].iter().any(has_letters) || l.words[i].text.split('>').next().is_some_and(|s| s.chars().any(|c| c.is_alphanumeric())) {
                return None;
            }
            // The victim's own name (after any clan tag): the row's last word.
            let after = &l.words[i + 1..];
            let v = after.iter().rfind(|w| w.text.chars().filter(|c| c.is_alphanumeric()).count() >= 3).or_else(|| after.iter().find(|w| has_letters(w)))?;
            MissingName { victim: false, at: i, known: v.clone(), arrow: to_x(l.words[i].x), guessed: false }
        }
        // No arrow read (the ink read can lose it, and the tag): a line
        // of one name ending where the rows end, at the right, is a
        // victim. Its arrow is a band left of the name or of its clan tag
        // (Seoul 2026-12-04 20:32, R2 1:04: "Oh > KuurakZazzuh" read as
        // "KuurakZazzuh" alone, taken for a self-elimination).
        None => {
            let v = one_name(&l.words)?;
            if v.x + v.w < crate::detector::FEED_RIGHT_EDGE {
                return None;
            }
            let (y0, y1) = (to_y(v.y) as u32, (to_y(v.y + v.h).ceil() as u32).min(crop.height));
            let band = y1.saturating_sub(y0);
            let start = ink_start(crop, y0, y1, to_x(v.x) as u32, band) as f32;
            let band = band as f32;
            MissingName { victim: false, at: 0, known: v, arrow: (start - band).max(0.0), guessed: true }
        }
    };
    // OCR often reads the killer as a line of its own: then it's there.
    let apart = lines.iter().enumerate().any(|(k, o)| k != n && o.words.iter().any(|w| to_x(w.x) < m.arrow && (w.cy() - m.known.cy()).abs() < m.known.h * 0.6 && has_letters(w)));
    (!apart).then_some(m)
}

/// Line `n` ends with a killer: a name in a team colour, ending well before a
/// victim's would, and nothing read right of it on its row.
fn missing_victim(lines: &[OcrLine], n: usize) -> Option<MissingName> {
    let at = lines[n].words.iter().rposition(has_letters)? + 1;
    let k = lines[n].words[at - 1].clone();
    let end = k.x + k.w;
    if !k.rgb.is_some_and(is_team_colour) || end >= crate::detector::FEED_RIGHT_EDGE {
        return None;
    }
    let apart = lines.iter().flat_map(|l| &l.words).any(|w| has_letters(w) && w.x > end && (w.cy() - k.cy()).abs() < k.h * 0.6);
    (!apart).then_some(MissingName { victim: true, at: lines[n].words.len(), known: k, arrow: 0.0, guessed: false })
}

/// Images side by side on white, `gap` pixels apart, top-aligned.
fn side_by_side(parts: &[Image], gap: u32) -> Image {
    let ow = parts.iter().map(|p| p.width).sum::<u32>() + gap * parts.len().saturating_sub(1) as u32;
    let oh = parts.iter().map(|p| p.height).max().unwrap_or(1);
    let mut out = vec![255u8; (ow * oh * 4) as usize];
    let mut x0 = 0;
    for p in parts {
        for y in 0..p.height {
            let src = (y * p.width * 4) as usize;
            let dst = ((y * ow + x0) * 4) as usize;
            let n = (p.width * 4) as usize;
            out[dst..dst + n].copy_from_slice(&p.bgra[src..src + n]);
        }
        x0 += p.width + gap;
    }
    Image { width: ow, height: oh, bgra: out }
}

/// A name OCR won't read on its own ("IQ": Windows OCR returns nothing for
/// some lone two-letter words) read with the other name of its row beside it,
/// as one line of ink: OCR reads short words far better among others. Both as
/// (x0, x1); the words on the name's side are it, "" when none.
fn read_beside(ocr: &Ocr, part: &dyn Fn(f32, f32, f32) -> Image, name: (f32, f32), known: (f32, f32), band: f32) -> String {
    if known.1 <= known.0 {
        return String::new();
    }
    let first = name.0 < known.0;
    let (a, b) = if first { (name, known) } else { (known, name) };
    const PAD: u32 = 24;
    // A word space apart (a wide gap and OCR reads the two apart again).
    // Measured on the Monaco game's IQ rows (2026-12-04): at 3x it read
    // IQ on all 11 lines, 2.5x and 4x the same; 1.5x and 2x missed one.
    for s in [3.0, 2.5, 4.0] {
        let left = part(a.0, a.1, s);
        let gap = (band * s * 0.3) as u32;
        let split = PAD as f32 + left.width as f32 + gap as f32 / 2.0;
        let line = side_by_side(&[left, part(b.0, b.1, s)], gap).padded(PAD);
        let read = ocr.recognize(&line, [0.0, 0.0, 1.0, 1.0], 1.0, line.width, line.height).ok().unwrap_or_default();
        let words: Vec<&OcrWord> = read.iter().flat_map(|l| l.words.iter()).collect();
        let wanted = |w: &OcrWord| ((w.x + w.w / 2.0) * line.width as f32 <= split) == first;
        // Only when the known name was read too: then the line was read as one.
        if words.iter().all(|w| wanted(w)) {
            continue;
        }
        let text = words.iter().filter(|w| wanted(w)).map(|w| w.text.trim_matches(|c: char| !c.is_alphanumeric())).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ");
        if !text.is_empty() {
            return text;
        }
    }
    String::new()
}

#[cfg(test)]
mod grey_tests {
    use super::*;

    /// Every colour there is, against the greys Windows makes of them.
    #[test]
    fn the_greys_are_windows_own() {
        let mut other = 0;
        for some in 0..16u32 {
            let bgra: Vec<u8> = (some << 20..(some + 1) << 20).flat_map(|c| [(c >> 16) as u8, (c >> 8) as u8, c as u8, 255]).collect();
            let bmp = |px: &[u8], f| SoftwareBitmap::CreateCopyFromBuffer(&CryptographicBuffer::CreateFromByteArray(px).unwrap(), f, 1024, 1024).unwrap();
            let theirs = windows::Storage::Streams::Buffer::Create(1 << 20).unwrap();
            SoftwareBitmap::Convert(&bmp(&bgra, BitmapPixelFormat::Bgra8), BitmapPixelFormat::Gray8).unwrap().CopyToBuffer(&theirs).unwrap();
            let mut got = windows::core::Array::<u8>::new();
            CryptographicBuffer::CopyToByteArray(&theirs, &mut got).unwrap();
            for (a, b) in grey(&bgra).iter().zip(got.iter()) {
                assert!(a.abs_diff(*b) <= 1);
                other += (a != b) as u32;
            }
        }
        // (Those on the very edge of a step.)
        assert!(other < 100, "{other} colours of 16.7 million differ");
    }
}

#[cfg(test)]
mod ink_tests {
    use super::team_ink;

    /// A second look at a number never guesses.
    #[test]
    fn a_number_read_again_is_three_times_the_same() {
        let read = |t, n| super::three_times(t, n);
        assert_eq!(read("777", 1).as_deref(), Some("7"));
        assert_eq!(read("o o O", 1).as_deref(), Some("0"));
        assert_eq!(read("11 l1 11", 2).as_deref(), Some("11"));
        // A 4 beside a 4 can read as "14": it is drawn with one digit.
        for (t, n) in [("", 1), ("77", 1), ("778", 1), ("7777", 1), ("14 14 14", 1), ("111", 2), ("ggg", 1), ("44,4", 1)] {
            assert_eq!(read(t, n), None, "{t}");
        }
    }

    /// An empty cell, or a digit that is cut off, holds no number.
    #[test]
    fn a_cell_without_whole_digits_is_no_number() {
        let cell = |boxes: &[(usize, usize, usize, usize)]| {
            let mut c = super::Image { width: 44, height: 61, bgra: vec![255; 44 * 61 * 4] };
            for &(x0, y0, x1, y1) in boxes {
                for (x, y) in (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))) {
                    c.bgra[(y * 44 + x) * 4..][..3].fill(0);
                }
            }
            super::number_ink(&c).map(|(i, n)| (i.width, i.height, n))
        };
        assert_eq!(cell(&[]), None);
        assert_eq!(cell(&[(15, 18, 29, 43)]), Some((16, 27, 1)));
        // The edge of your white row below it is no part of it.
        assert_eq!(cell(&[(8, 18, 20, 43), (24, 18, 36, 43), (0, 55, 44, 61)]), Some((30, 27, 2)));
        // Half of a 10: not a 1.
        assert_eq!(cell(&[(16, 18, 24, 43), (30, 18, 44, 43)]), None);
        assert_eq!(cell(&[(15, 0, 29, 20)]), None);
        assert_eq!(cell(&[(15, 30, 29, 41)]), None);
    }

    /// Killfeed names in the team colours are ink; the white icons and the
    /// greys and skies behind them are not.
    #[test]
    fn team_colours_are_ink_and_the_rest_is_not() {
        // Red: the enemy in two-team modes (TDM 2026-12-04, "Dihkxdec90").
        for c in [[21, 146, 191], [211, 117, 28], [211, 62, 157], [140, 70, 200], [173, 25, 57], [222, 12, 48]] {
            assert!(team_ink(c) > 0.9, "{c:?}");
        }
        for c in [[255, 255, 255], [120, 120, 120], [20, 20, 20], [90, 200, 60], [180, 190, 205]] {
            assert!(team_ink(c) < 0.1, "{c:?}");
        }
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;
    use crate::layout::HudLayout;
    use std::sync::Arc;

    /// A frame with a bright block where `rect` (frame fractions) is.
    fn frame(w: u32, h: u32, rect: [f32; 4]) -> Image {
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let (fx, fy) = ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
                if fx >= rect[0] && fx < rect[0] + rect[2] && fy >= rect[1] && fy < rect[1] + rect[3] {
                    bgra[((y * w + x) * 4) as usize..][..3].copy_from_slice(&[255, 255, 255]);
                }
            }
        }
        Image { width: w, height: h, bgra }
    }

    fn mean(img: &Image) -> f32 {
        img.bgra.chunks_exact(4).map(|p| p[0] as f32).sum::<f32>() / (img.width * img.height) as f32
    }

    /// The killfeed of an ultrawide frame (pinned to its right edge) and a
    /// scoreboard cell (centred) both read as they would at 16:9 1080p.
    /// The letters of a name are told by their shape (`crate::drawn`) only on
    /// the sizes that was measured on.
    #[test]
    fn letters_are_known_at_the_sizes_measured() {
        let of = |w: u32, h: u32| {
            let raw = Arc::new(Image { width: w, height: h, bgra: vec![0; (w * h * 4) as usize] });
            super::letters_known(&prepare(&raw, &HudLayout::default()))
        };
        assert!(of(1920, 1080) && of(1280, 720));
        assert!(!of(2560, 1440) && !of(3440, 1440) && !of(2560, 1080));
        super::clear_prepared();
    }

    #[test]
    fn ultrawide_regions_read_like_the_reference() {
        let l = HudLayout::default();
        let g = crate::layout::Geometry::new(&l, 3440, 1440);
        let kf = [0.62, 0.014, 0.38, 0.156];
        let cell = [0.45, 0.4, 0.1, 0.05];
        let mut img = frame(3440, 1440, g.rect(kf, Some([1.0, 0.0])));
        let c = g.rect(cell, None);
        let more = frame(3440, 1440, c);
        for (p, q) in img.bgra.iter_mut().zip(&more.bgra) {
            *p = (*p).max(*q);
        }
        let canon = prepare(&Arc::new(img), &l);
        assert_eq!((canon.width, canon.height), (REF_W, REF_H));
        assert!(mean(&canon.crop_scaled(cell, 1.0)) > 240.0);
        let k = hud_crop(&canon, kf, 2.0, hud_anchor("killfeed"));
        // The size a 1080p frame's crop has.
        let plain = Image { width: REF_W, height: REF_H, bgra: vec![0; (REF_W * REF_H * 4) as usize] }.crop_scaled(kf, 2.0);
        assert_eq!((k.width, k.height), (plain.width, plain.height));
        assert!(mean(&k) > 240.0);
        clear_prepared();
    }

    /// A 16:9 picture as the game draws it on another screen: what is pinned to
    /// the HUD's edges there, everything else in the middle.
    fn drawn_on(src: &Image, l: &HudLayout, w: u32, h: u32, hud: bool) -> Image {
        let g = crate::layout::on_frame(l, w, h);
        let pinned = [([0.0, 0.0, 0.3, 0.3], [0.0, 0.0]), ([0.3, 0.0, 0.62, 0.12], [0.5, 0.0]), ([0.62, 0.0, 1.0, 0.18], [1.0, 0.0]), ([0.0, 0.55, 0.25, 1.0], [0.0, 1.0]), ([0.25, 0.92, 0.75, 1.0], [0.5, 1.0])];
        let inside = |p: [f32; 2], b: [f32; 4]| (b[0]..b[2]).contains(&p[0]) && (b[1]..b[3]).contains(&p[1]);
        let mut bgra = vec![60u8; (w * h * 4) as usize];
        for (i, to) in bgra.chunks_exact_mut(4).enumerate() {
            let f = [((i as u32 % w) as f32 + 0.5) / w as f32, ((i as u32 / w) as f32 + 0.5) / h as f32];
            let menu = g.unpoint(f, None);
            let from = pinned.iter().filter(|_| hud).find_map(|(b, a)| Some(g.unpoint(f, Some(*a))).filter(|p| inside(*p, *b)));
            let Some(p) = from.or_else(|| Some(menu).filter(|p| inside(*p, [0.0, 0.0, 1.0, 1.0]) && !(hud && pinned.iter().any(|(b, _)| inside(*p, *b))))) else { continue };
            let (x, y) = ((p[0] * src.width as f32 - 0.5).max(0.0), (p[1] * src.height as f32 - 0.5).max(0.0));
            let at = |x: u32, y: u32, c: usize| src.bgra[((y.min(src.height - 1) * src.width + x.min(src.width - 1)) * 4) as usize + c] as f32;
            for c in 0..3 {
                let row = |y: u32| at(x as u32, y, c) * (1.0 - x.fract()) + at(x as u32 + 1, y, c) * x.fract();
                to[c] = (row(y as u32) * (1.0 - y.fract()) + row(y as u32 + 1) * y.fract()).round() as u8;
            }
        }
        Image { width: w, height: h, bgra }
    }

    /// 2026-12-25: the money list, the clock and the teammates' plates are read
    /// off the whole picture, which was the menus' 16:9 part of it. On a wider
    /// or taller screen the HUD's edges aren't in that. In menus and on the TAB
    /// board, what stands in those places is the menus' own.
    #[test]
    fn the_whole_picture_is_the_reference_on_any_screen() {
        let normal = HudLayout::default();
        let screens = [(normal, 3440, 1440), (normal, 2560, 1600), (HudLayout { hud_scale: 0.9, ..normal }, 2560, 1440), (HudLayout { hud_scale: 1.2, ..normal }, 2560, 1440)];
        for (name, round) in [
            ("match_kyoto_1", true), ("match_seoul_1", true), ("match_skyway_1", true), ("match_galaxy_1", true), ("dead_kyoto_1", true), ("dead_seoul_1", true),
            ("tab_bernal_1", false), ("tab_fangwai_1", false), ("results_kyoto_1", false), ("summary_kyoto_1", false), ("menu_home_1", false), ("loading_kyoto_1", false), ("mapcard_seoul_1", false),
        ] {
            let src = Image::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pixel").join(format!("{name}.png"))).unwrap().resample([0.0, 0.0, 1.0, 1.0], REF_W, REF_H, false);
            for (l, w, h) in screens {
                let img = prepare(&Arc::new(drawn_on(&src, &l, w, h, round)), &l);
                for (part, _) in HUD_PARTS {
                    let rect = [part[0], part[1], part[2] - part[0], part[3] - part[1]];
                    // As the reader cuts it, and as the logos are looked at.
                    for (got, want) in [(img.crop_scaled(rect, 1.0), src.crop_scaled(rect, 1.0)), (img.resample(rect, 300, 300, false), src.resample(rect, 300, 300, false))] {
                        assert_eq!((got.width, got.height), (want.width, want.height));
                        let off = got.bgra.iter().zip(&want.bgra).filter(|(a, b)| a.abs_diff(**b) > 60).count() as f32 / got.bgra.len() as f32;
                        assert!(off < 0.02, "{name} on {w}x{h}, HUD {}: {:.0}% of {part:?} is something else", l.hud_scale, off * 100.0);
                    }
                }
                clear_prepared();
            }
        }
    }

    /// Four numbers at a time against one: not one value may change, or the
    /// reads of every recording that isn't 1080p do.
    #[test]
    fn a_resampled_picture_is_the_same_as_pixel_by_pixel() {
        let (w, h) = (211u32, 97u32);
        let mut n = 7u32;
        let bgra = (0..w * h * 4).map(|_| { n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); (n >> 24) as u8 }).collect();
        let img = Image { width: w, height: h, bgra };
        let at = |x: i64, y: i64, c: usize| img.bgra[(y.clamp(0, h as i64 - 1) * w as i64 + x.clamp(0, w as i64 - 1)) as usize * 4 + c] as f32;
        for (rect, ow, oh) in [([0.0, 0.0, 1.0, 1.0], 158, 73), ([0.0, 0.0, 1.0, 1.0], 317, 145), ([-0.1, -0.2, 1.3, 1.4], 183, 91), ([0.61, 0.013, 0.39, 0.16], 165, 31), ([0.5, 0.5, 0.01, 0.01], 9, 5)] {
            for contrast in [false, true] {
                let got = img.resample(rect, ow, oh, contrast);
                let (sx, sy) = (rect[2] * w as f32 / ow as f32, rect[3] * h as f32 / oh as f32);
                for (i, p) in got.bgra.chunks_exact(4).enumerate() {
                    let (px, py) = (rect[0] * w as f32 + ((i as u32 % ow) as f32 + 0.5) * sx - 0.5, rect[1] * h as f32 + ((i as u32 / ow) as f32 + 0.5) * sy - 0.5);
                    let (fx, fy, xa, ya) = (px - px.floor(), py - py.floor(), px.floor() as i64, py.floor() as i64);
                    let want: [u8; 3] = std::array::from_fn(|c| {
                        let row = |y: i64| at(xa, y, c) * (1.0 - fx) + at(xa + 1, y, c) * fx;
                        let v = row(ya) * (1.0 - fy) + row(ya + 1) * fy;
                        (if contrast { (v - 128.0) * 1.15 + 128.0 } else { v }).clamp(0.0, 255.0) as u8
                    });
                    assert_eq!((&p[..3], p[3]), (&want[..], 255), "{rect:?} to {ow}x{oh} at {i}");
                }
            }
        }
    }

    /// A 1440p 16:9 frame is the reference, shrunk.
    #[test]
    fn a_1440p_frame_shrinks_to_the_reference() {
        let r = [0.3, 0.3, 0.2, 0.1];
        let canon = prepare(&Arc::new(frame(2560, 1440, r)), &HudLayout::default());
        assert_eq!((canon.width, canon.height), (REF_W, REF_H));
        assert!(mean(&canon.crop_scaled([0.31, 0.31, 0.18, 0.08], 1.0)) > 250.0);
        assert!(mean(&canon.crop_scaled([0.6, 0.6, 0.2, 0.1], 1.0)) < 1.0);
        clear_prepared();
    }

    /// At a smaller HUD scale the killfeed is smaller, in the corner; read
    /// at the reference size all the same.
    #[test]
    fn a_smaller_hud_reads_at_the_reference_size() {
        let l = HudLayout { hud_scale: 0.8, ..Default::default() };
        let g = crate::layout::Geometry::new(&l, 1920, 1080);
        let kf = [0.62, 0.014, 0.38, 0.156];
        let canon = prepare(&Arc::new(frame(1920, 1080, g.rect(kf, Some([1.0, 0.0])))), &l);
        let k = hud_crop(&canon, kf, 2.0, hud_anchor("killfeed"));
        assert!(mean(&k) > 240.0);
        // Read straight from the frame, the old rect is mostly empty.
        assert!(mean(&canon.crop_scaled(kf, 1.0)) < 200.0);
        clear_prepared();
    }
}

#[cfg(test)]
mod team_ink_tests {
    use super::*;

    /// Pop-up letter colours against the backgrounds that hid them,
    /// measured on the pop-up test set (2026-12-06).
    #[test]
    fn popup_letters_stand_apart_from_walls_and_grass() {
        // White title letters (90%+ bright); a white wall (70-80%) is not.
        assert_eq!(popup_white([240, 240, 242]), 1.0);
        assert_eq!(popup_white([190, 190, 195]), 0.0);
        // Yellow score letters; grass (dull yellow-green) is not.
        assert_eq!(popup_yellow([245, 225, 15]), 1.0);
        assert_eq!(popup_yellow([150, 160, 85]), 0.0);
        // Team-coloured names are neither.
        assert_eq!(popup_white([25, 135, 182]), 0.0);
        assert_eq!(popup_yellow([225, 116, 13]), 0.0);
    }

    #[test]
    fn pink_sand_is_not_ink() {
        // 2026-12-04 Nozomi 3:50: the sand (saturation up to ~0.5) sits in
        // the enemy-red hues; it buried "Seke" and "XorppvLFFJ" as ink.
        assert_eq!(team_ink([166, 88, 88]), 0.0);
        assert_eq!(team_ink([174, 120, 125]), 0.0);
        // The names themselves (saturation ~0.85) stay full ink.
        assert_eq!(team_ink([192, 31, 59]), 1.0);
        assert_eq!(team_ink([25, 135, 182]), 1.0);
    }
}

#[cfg(test)]
#[path = "picture_tests.rs"]
mod picture_tests;
