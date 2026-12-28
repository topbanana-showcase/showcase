//! The own loadout bottom right: what lies in the five slots and how many are
//! left of it. The short list a kill's icon has to come from, and the proof
//! that one throw made several elims. Looked at only around own elims; nothing
//! here reads or changes names, kills or revives.

use std::sync::OnceLock;

use crate::killicon::{self, ANY, Classes, Dots, KINDS, MEDIUM, Sort};
use crate::ocr::Image;

/// The corner of the frame the slots are in, and its size at 1080p. A watched
/// teammate's slots lie higher and are not in it. From the middle of a pixel, so
/// that no rounding makes it one wider or narrower.
pub const CORNER: [f32; 4] = [1490.5 / 1920.0, 890.5 / 1080.0, 390.0 / 1920.0, 110.0 / 1080.0];
const CW: usize = 390;
const CH: usize = 110;
/// The first slot's corner in it, a slot's side, and the next one's distance.
const X: i32 = 26;
const Y: i32 = 26;
const SIDE: usize = 64;
const NEXT: i32 = 68;
/// The big number's box, wide and tall, and where it is from the last slot's corner.
pub(crate) const COUNT: (usize, usize) = (44, 42);
const COUNT_AT: (i32, i32) = (12, -50);
/// How far the whole row sways.
const SWAY: i32 = 14;

/// A slot is one of these kinds: at least so like it, and no more than that
/// behind the likest (less for two that are nearly the same, `killicon::ahead`).
const LIKE: f32 = 0.8;
const BEHIND: f32 = 0.03;

/// The numbers 0 to 3 as the slots show them (PGM, 8-bit grey, side by side).
const NUMBERS: &[u8] = include_bytes!("../assets/slot_numbers.pgm");
const NW: usize = 11;
const NH: usize = 17;

/// One slot: the kinds it may be (none: nothing that makes elims, or not
/// clear) and the number on it (none for the one in hand, or not clear).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Slot {
    pub kinds: Vec<&'static str>,
    pub left: Option<u8>,
}

/// One look at the row: Q, 1, 2, 3, 4, and which of them is in hand.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub hand: usize,
    pub slots: [Slot; 5],
}

/// The corner of a prepared frame.
pub fn corner(img: &Image) -> Image {
    crate::ocr::hud_crop(img, CORNER, 1.0, Some([1.0, 1.0]))
}

/// The row of slots as one frame shows it, before anything in it is named.
pub(crate) struct Row {
    /// The slot in hand (0 is Q).
    pub hand: usize,
    g: Vec<u8>,
    /// The first slot's corner.
    x: i32,
    y: i32,
}

impl Row {
    /// None: no slot in hand to be seen, as in `look`. `place` is `CORNER`.
    pub fn of(f: &crate::align::FrameView, place: [f32; 4]) -> Option<Self> {
        Self::in_corner(grey(f, place))
    }

    fn in_corner(g: Vec<u8>) -> Option<Self> {
        let (hand, x, y) = in_hand(&g)?;
        Some(Self { hand, g, x: x - NEXT * hand as i32, y })
    }

    /// The big number over the last slot, how much is left of what is in hand, as light
    /// as it is in `COUNT`. It sways with the row.
    pub fn count(&self, f: &crate::align::FrameView) -> Vec<u8> {
        const UP: i32 = 60;
        let g = grey(f, [CORNER[0], CORNER[1] - UP as f32 / 1080.0, CORNER[2], CORNER[3]]);
        let (x, y) = (self.x + 4 * NEXT + COUNT_AT.0, self.y + UP + COUNT_AT.1);
        (0..COUNT.1 as i32).flat_map(|b| (0..COUNT.0 as i32).map(move |a| (a, b))).map(|(a, b)| at(&g, x + a, y + b)).collect()
    }

    /// The kinds each of the slots asked for may be, in the hands of one of
    /// these classes (`ANY`: not known).
    pub fn kinds(&self, want: [bool; 5], of: Classes) -> [Vec<&'static str>; 5] {
        let shapes: Vec<_> = shapes().iter().chain(quiet()).collect();
        row(&softened(&self.g), (self.x, self.y), self.hand, &shapes, want, of)
    }
}

/// The corner of a decoded frame as `look` sees it: the least of R, G and B,
/// with the contrast every HUD crop gets. Straight from the video's own
/// brightness and colour, and nothing else of the frame.
fn grey(f: &crate::align::FrameView, place: [f32; 4]) -> Vec<u8> {
    let g = crate::layout::Geometry::new(&crate::layout::for_frame(f.layout, f.w as u32, f.h as u32), f.w as u32, f.h as u32);
    let r = g.rect([(place[0] * 1920.0).floor() / 1920.0, (place[1] * 1080.0).floor() / 1080.0, CW as f32 / 1920.0, CH as f32 / 1080.0], (!g.hud_matches_ui()).then_some([1.0, 1.0]));
    // The two pixels each one lies between, and how far on.
    let between = |from: f32, long: f32, n: usize, size: usize| -> Vec<(usize, usize, f32)> {
        let last = size as i64 - 1;
        (0..n).map(|i| (from + (i as f32 + 0.5) / n as f32 * long) * size as f32 - 0.5).map(|p| ((p.floor() as i64).clamp(0, last) as usize, (p.floor() as i64 + 1).clamp(0, last) as usize, p - p.floor())).collect()
    };
    let (cols, rows) = (between(r[0], r[2], CW, f.w), between(r[1], r[3], CH, f.h));
    let pixel = |x: usize, y: usize| {
        let Some((y, u, v)) = f.yuv(x, y) else { return 0.0 };
        let (u, v) = (u as f32 - 128.0, v as f32 - 128.0);
        (y as f32 + (1.772 * u).min(1.402 * v).min(-0.344 * u - 0.714 * v)).clamp(0.0, 255.0)
    };
    // On a slanted HUD it lies between two rows of the frame.
    let least = |x: usize, y: usize| {
        if !f.layout.slanted() {
            return pixel(x, y);
        }
        let p = (f.layout.drawn((x as f32 + 0.5) / f.w as f32, (y as f32 + 0.5) / f.h as f32) * f.h as f32 - 0.5).max(0.0);
        pixel(x, p as usize) * (1.0 - p.fract()) + pixel(x, p as usize + 1) * p.fract()
    };
    let mut out = Vec::with_capacity(CW * CH);
    for &(ya, yb, fy) in &rows {
        for &(xa, xb, fx) in &cols {
            // On a 1080p frame a pixel is a pixel.
            let v = if fx < 0.01 && fy < 0.01 {
                least(xa, ya)
            } else {
                (least(xa, ya) * (1.0 - fx) + least(xb, ya) * fx) * (1.0 - fy) + (least(xa, yb) * (1.0 - fx) + least(xb, yb) * fx) * fy
            };
            out.push(((v - 128.0) * 1.15 + 128.0).clamp(0.0, 255.0) as u8);
        }
    }
    out
}

/// The slots in a `corner`. None: no slot in hand to be seen (down, watching a
/// teammate, carrying a cashbox, a menu).
pub fn look(corner: &Image) -> Option<Look> {
    if (corner.width as usize, corner.height as usize) != (CW, CH) {
        return None;
    }
    // White, whatever the scene's colour: the least of R, G, B.
    let g: Vec<u8> = corner.bgra.chunks_exact(4).map(|p| p[0].min(p[1]).min(p[2])).collect();
    let (hand, x, y) = in_hand(&g)?;
    let first = x - NEXT * hand as i32;
    let soft = softened(&g);
    let shapes: Vec<_> = shapes().iter().collect();
    let mut kinds = row(&soft, (first, y), hand, &shapes, [true; 5], ANY);
    let slots = std::array::from_fn(|n| Slot { kinds: std::mem::take(&mut kinds[n]), left: if n == hand { None } else { number(&g, first + NEXT * n as i32, y) } });
    Some(Look { hand, slots })
}

fn at(g: &[u8], x: i32, y: i32) -> u8 {
    if x < 0 || y < 0 || x >= CW as i32 || y >= CH as i32 { 0 } else { g[y as usize * CW + x as usize] }
}

/// The white square of the slot in hand: which one, and its corner.
fn in_hand(g: &[u8]) -> Option<(usize, i32, i32)> {
    let mut best: Option<(i32, usize, i32, i32)> = None;
    for n in 0..5 {
        for (dx, dy) in (-SWAY..=SWAY).flat_map(|dy| (-SWAY..=SWAY).map(move |dx| (dx, dy))) {
            let (x, y) = (X + NEXT * n as i32 + dx, Y + dy);
            if y + SIDE as i32 > CH as i32 || [(5, 5), (58, 5), (5, 58), (58, 58)].iter().any(|(a, b)| at(g, x + a, y + b) < 195) {
                continue;
            }
            let (mut inside, mut outside) = (0i32, 0i32);
            for k in 4..60 {
                inside += [(k, 2), (k, 61), (2, k), (61, k)].iter().map(|(a, b)| at(g, x + a, y + b) as i32).sum::<i32>();
                outside += [(k, -2), (k, 65), (-2, k), (65, k)].iter().map(|(a, b)| at(g, x + a, y + b) as i32).sum::<i32>();
            }
            let (inside, step) = (inside / 224, (inside - outside) / 224);
            if inside >= 190 && step > 40 && best.is_none_or(|b| step > b.0) {
                best = Some((step, n, x, y));
            }
        }
    }
    best.map(|(_, n, x, y)| (n, x, y))
}

/// As soft as the kill feed's shapes.
fn softened(g: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; CW * CH];
    for y in 1..CH - 1 {
        for x in 1..CW - 1 {
            let row = |y: usize| g[y * CW + x - 1] as u32 + 2 * g[y * CW + x] as u32 + g[y * CW + x + 1] as u32;
            out[y * CW + x] = ((row(y - 1) + 2 * row(y) + row(y + 1)) / 16) as u8;
        }
    }
    out
}

const TALL: usize = 52;
/// What makes no kills, as a slot shows it (PGM, 8-bit grey, `SIDE` x `TALL`).
/// The defibrillator is the mean of 151 pictures of 19 games; the kill feed has
/// it as a revive. The glitch trap does no damage and is never in the kill feed
/// (it would pass for a mine there); its picture is still empty.
const DEFIB: &[u8] = include_bytes!("../assets/slot_defibrillator.pgm");
const TRAP: &[u8] = include_bytes!("../assets/slot_glitch_trap.pgm");
pub const GLITCH_TRAP: &str = "glitch_trap";

/// A kind as the slots show it, which slots, and who can carry it.
struct Shape {
    kind: &'static str,
    sort: Sort,
    of: Classes,
    dots: Dots,
}

/// The kill feed's shapes at the slots' size (64 to a feed icon's 68), every
/// 2nd pixel.
fn shapes() -> &'static [Shape] {
    static S: OnceLock<Vec<Shape>> = OnceLock::new();
    S.get_or_init(|| {
        (0..KINDS.len())
            .filter(|&n| KINDS[n].3 != Sort::Never)
            .map(|n| {
                let px = |x: i32, y: i32| killicon::shape_at(n, x, y) as f32;
                let mut v = Vec::new();
                for y in (0..TALL).step_by(2) {
                    for x in (0..SIDE).step_by(2) {
                        let (fx, fy) = ((x as f32 - 31.5) * 68.0 / 64.0 + 35.5, (y as f32 - 25.5) * 68.0 / 64.0 + 27.5);
                        let (ix, iy, u, w) = (fx.floor() as i32, fy.floor() as i32, fx - fx.floor(), fy - fy.floor());
                        v.push(((px(ix, iy) * (1.0 - u) + px(ix + 1, iy) * u) * (1.0 - w) + (px(ix, iy + 1) * (1.0 - u) + px(ix + 1, iy + 1) * u) * w) as i16);
                    }
                }
                Shape { kind: KINDS[n].0, sort: KINDS[n].3, of: killicon::carried_by(KINDS[n].0), dots: Dots::of(v) }
            })
            .collect()
    })
}

/// And those that make no kills, both a Medium's. All black: no shape of it yet.
fn quiet() -> &'static [Shape] {
    static S: OnceLock<Vec<Shape>> = OnceLock::new();
    S.get_or_init(|| {
        let all = [(crate::madewith::DEFIB, DEFIB), (GLITCH_TRAP, TRAP)].map(|(kind, pgm)| (kind, &pgm[pgm.len() - SIDE * TALL..]));
        let shape = |(kind, px): (&'static str, &'static [u8])| Shape { kind, sort: Sort::Gadget, of: MEDIUM, dots: Dots::of((0..TALL).step_by(2).flat_map(|y| (0..SIDE).step_by(2).map(move |x| px[y * SIDE + x] as i16)).collect()) };
        all.into_iter().filter(|(_, px)| px.iter().any(|&p| p > 0)).map(shape).collect()
    })
}

/// Whether `kind` is one of those, with a shape.
pub(crate) fn has_shape(kind: &str) -> bool {
    quiet().iter().any(|s| s.kind == kind)
}

/// What the slots asked for may hold, the first one's corner at (x, y): only
/// what can lie in that slot, and nobody carries another class's things. The
/// weapon says the class, or else the specialization.
fn row(g: &[u8], (x, y): (i32, i32), hand: usize, shapes: &[&Shape], want: [bool; 5], mut of: Classes) -> [Vec<&'static str>; 5] {
    let like: [Vec<f32>; 5] = std::array::from_fn(|n| if want[n] { likeness(g, x + NEXT * n as i32, y, n == hand, shapes) } else { Vec::new() });
    for n in [1, 0] {
        let seen = may_be(shapes, &like[n], n, of).iter().fold(0, |all, s| all | s.of);
        if seen != 0 {
            of &= seen;
        }
    }
    std::array::from_fn(|n| {
        let mut kinds: Vec<_> = may_be(shapes, &like[n], n, of).iter().map(|s| s.kind).collect();
        let best = shapes.iter().zip(&like[n]).filter(|(s, _)| kinds.contains(&s.kind)).fold(0f32, |b, (_, &l)| b.max(l));
        let more: Vec<_> = kinds.iter().flat_map(|k| killicon::or_unseen(k, best, of, false)).collect();
        kinds.extend(more);
        kinds
    })
}

/// The shapes slot `n` is that much like, of those the classes can carry there.
fn may_be<'a>(shapes: &[&'a Shape], like: &[f32], n: usize, of: Classes) -> Vec<&'a Shape> {
    let sort = [Sort::Special, Sort::Weapon, Sort::Gadget][n.min(2)];
    let all = || shapes.iter().zip(like).filter(|(s, _)| s.sort == sort && s.of & of != 0);
    let Some((first, &best)) = all().max_by(|a, b| a.1.total_cmp(b.1)) else { return Vec::new() };
    all().filter(|&(s, &l)| l >= LIKE && best - l <= killicon::ahead(first.kind, s.kind, best, BEHIND)).map(|(s, _)| *s).collect()
}

/// How like each shape the slot with its corner at (x, y) is. The one in hand
/// is dark on white.
fn likeness(g: &[u8], x: i32, y: i32, hand: bool, shapes: &[&Shape]) -> Vec<f32> {
    let side = SIDE as i32;
    let mut like = vec![0f32; shapes.len()];
    for (dx, dy) in (-2..=14).step_by(2).flat_map(|dy| (-6..=6).step_by(2).map(move |dx| (dx, dy))) {
        let mut v = Vec::with_capacity(SIDE * TALL / 4);
        for a in (0..TALL as i32).step_by(2) {
            for b in (0..side).step_by(2) {
                let (px, py) = (b + dx, a + dy);
                let inside = (0..side).contains(&px) && (0..side).contains(&py);
                v.push(match (inside, hand) {
                    (false, _) => 0,
                    (true, false) => at(g, x + px, y + py) as i16,
                    (true, true) => 235 - at(g, x + px, y + py).min(235) as i16,
                });
            }
        }
        let here = Dots::of(v);
        for (l, s) in like.iter_mut().zip(shapes) {
            *l = l.max(here.likeness(&s.dots));
        }
    }
    like
}

/// The small number right above a slot's icon.
fn number(g: &[u8], x: i32, y: i32) -> Option<u8> {
    static S: OnceLock<Vec<Dots>> = OnceLock::new();
    let shapes = S.get_or_init(|| {
        let all = &NUMBERS[NUMBERS.len() - 4 * NW * NH..];
        (0..4).map(|n| Dots::of((0..NH).flat_map(|y| (0..NW).map(move |x| all[y * 4 * NW + n * NW + x] as i16)).collect())).collect()
    });
    let mut like = [0f32; 4];
    for (dx, dy) in (-1..=1).flat_map(|dy| (-2..=1).map(move |dx| (dx, dy))) {
        let v = (0..NH as i32).flat_map(|b| (0..NW as i32).map(move |a| (a, b))).map(|(a, b)| at(g, x + 50 + dx + a, y + 3 + dy + b) as i16).collect();
        let here = Dots::of(v);
        for (l, s) in like.iter_mut().zip(shapes) {
            *l = l.max(here.likeness(s));
        }
    }
    let n = (0..4).max_by(|&a, &b| like[a].total_cmp(&like[b]))?;
    (like[n] >= 0.8 && (0..4).all(|o| o == n || like[n] - like[o] >= 0.1)).then_some(n as u8)
}

/// Everything the looks saw in the slots, and what needs no slot.
pub fn short_list(looks: &[(i64, Look)]) -> Vec<&'static str> {
    let mut all: Vec<&'static str> = looks.iter().flat_map(|(_, l)| l.slots.iter().flat_map(|s| s.kinds.iter().copied())).collect();
    all.sort_unstable();
    all.dedup();
    if !all.is_empty() {
        all.extend(["quick_melee", "skull", "fall"]);
    }
    all
}

/// What is thrown and gone, how long it can still make elims (flight, fire or
/// gas, burning on; rather too long), and how soon the next one is there. From
/// thefinals.wiki, 2026-12-22. Mines, C4 and breach charges can lie around by
/// two or three: which of them it was is never shown.
const THROWN: [(&str, i64, i64); 4] =
    [("pyro_grenade", 18_000, 24_000), ("frag_grenade", 6_000, 20_000), ("gas_grenade", 15_000, 20_000), ("rpg7", 6_000, 45_000)];
/// Longer without a look, and a new life with a full slot may lie between.
pub const BLIND: i64 = 5_000;

/// How long a throw of `kind` can make elims. None: one throw is never proven.
pub fn works_ms(kind: &str) -> Option<i64> {
    THROWN.iter().find(|t| t.0 == kind).map(|t| t.1)
}

/// So many of it at once when full.
fn full(kind: &str) -> u8 {
    if kind == "gas_grenade" { 2 } else { 1 }
}

/// Whether two own elims with `kind` this far apart, in one life, are of one
/// throw by the game's own times: it still worked, and the next one couldn't
/// have been there yet.
pub fn too_soon_for_another(kind: &str, apart_ms: i64) -> bool {
    THROWN.iter().any(|&(k, works, next)| k == kind && full(k) == 1 && apart_ms <= works.min(next - works))
}

/// Whether one throw of `kind` is proven to have made all own elims from
/// `first` to `last` (ms): its slot was full since before anything thrown
/// earlier could still work, went down by one before the first elim, and no
/// next one was there before the last. `looks` in order of time.
pub fn one_throw(looks: &[(i64, Look)], kind: &str, first: i64, last: i64) -> bool {
    let Some(&(_, works, next)) = THROWN.iter().find(|t| t.0 == kind) else { return false };
    let from = first - works;
    let near: Vec<&(i64, Look)> = looks.iter().filter(|(t, _)| (from - BLIND..=last + BLIND).contains(t)).collect();
    // Its slot: where most looks have it (used up it is too faint to tell).
    let has = |n: usize| near.iter().filter(|(_, l)| l.slots[n].kinds == [kind]).count();
    let Some(slot) = (0..5).max_by_key(|&n| has(n)).filter(|&n| has(n) > 0) else { return false };
    // Another item seen in it: the loadout was changed.
    if near.iter().any(|(_, l)| l.slots[slot].kinds.iter().any(|&k| k != kind)) {
        return false;
    }
    // The number at each look; in hand it shows none.
    let seen: Vec<(i64, Option<u8>)> =
        near.iter().filter(|(_, l)| slot == l.hand || l.slots[slot].left.is_some()).map(|(t, l)| (*t, l.slots[slot].left)).collect();
    let Some(a) = seen.iter().rposition(|s| s.0 <= from) else { return false };
    let seen = &seen[a..];
    if seen.windows(2).any(|w| w[1].0 - w[0].0 > BLIND) || seen.last().is_none_or(|s| last - s.0 > BLIND) {
        return false;
    }
    let numbers: Vec<(i64, u8)> = seen.iter().filter_map(|s| Some((s.0, s.1?))).collect();
    let Some(down) = numbers.iter().position(|s| s.1 != numbers[0].1) else { return false };
    let full = full(kind);
    // The last look before it went down: thrown after that.
    let thrown = numbers[..down].last().map_or(i64::MAX, |s| s.0);
    numbers[0].1 == full && numbers[down..].iter().all(|s| s.1 == full - 1 || s.0 > last) && thrown < first && last < thrown + next
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corner_of(pic: &str) -> Image {
        let pic = Image::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/slots").join(pic)).unwrap();
        let (w, h) = (1920usize, 1080usize);
        let mut px = vec![0u8; w * h * 4];
        crate::feedpics::paste(&mut px, w, h, &pic.bgra, pic.width as usize, pic.height as usize, [1460.0 / 1920.0, 864.0 / 1080.0, 1.0, 1004.0 / 1080.0]);
        corner(&Image { width: w as u32, height: h as u32, bgra: px })
    }

    /// Dec 5 18:50, round 1: 10 s before and 2.5 s after an elim by fire.
    #[test]
    fn a_real_loadout() {
        let l = look(&corner_of("pyro_ready.jpg")).unwrap();
        assert_eq!((l.hand, &l.slots[1].kinds, &l.slots[2]), (1, &vec!["akm"], &Slot { kinds: vec!["pyro_grenade"], left: Some(1) }));
        assert_eq!((l.slots[0].left, l.slots[3].left), (Some(1), Some(1)));
        // Used up, with the jump pad in hand.
        let l = look(&corner_of("pyro_thrown.jpg")).unwrap();
        assert_eq!((l.hand, l.slots[0].left, l.slots[2].left, l.slots[4].left), (3, Some(2), Some(0), Some(1)));
        assert_eq!(look(&Image { width: 390, height: 110, bgra: vec![0; 390 * 110 * 4] }), None);
    }

    /// The same loadout, for its own sake: the defibrillator is told too, and a
    /// slot nobody asked for isn't looked at.
    #[test]
    fn every_slot_of_a_real_loadout() {
        let row = |pic: &str| Row::in_corner(corner_of(pic).bgra.chunks_exact(4).map(|p| p[0].min(p[1]).min(p[2])).collect()).unwrap();
        // On its way back it is yellow, and can't be told.
        let r = row("pyro_ready.jpg");
        assert_eq!((r.hand, r.kinds([false, true, true, true, true], ANY)), (1, [vec![], vec!["akm"], vec!["pyro_grenade"], vec!["jump_pad"], vec![]]));
        // One used up is faint, and still what it is.
        let r = row("pyro_thrown.jpg");
        assert_eq!((r.hand, r.kinds([false, true, true, true, true], ANY)), (3, [vec![], vec!["akm"], vec!["pyro_grenade"], vec!["jump_pad"], vec!["defibrillator"]]));
    }

    /// The row with these drawn in it, "" nothing; the weapon is in hand.
    fn drawn(items: [&str; 5]) -> Row {
        let mut g = vec![0u8; CW * CH];
        for (n, kind) in items.iter().enumerate() {
            let shape = KINDS.iter().position(|k| k.0 == *kind);
            for (y, x) in (0..SIDE as i32).flat_map(|y| (0..SIDE as i32).map(move |x| (y, x))) {
                let up = y - 6;
                let v = match shape {
                    Some(k) => killicon::shape_at(k, ((x as f32 - 31.5) * 68.0 / 64.0 + 35.5).round() as i32, ((up as f32 - 25.5) * 68.0 / 64.0 + 27.5).round() as i32),
                    None if *kind == GLITCH_TRAP && (0..TALL as i32).contains(&up) => TRAP[TRAP.len() - SIDE * TALL + up as usize * SIDE + x as usize],
                    None => 0,
                };
                g[(Y + y) as usize * CW + (X + NEXT * n as i32 + x) as usize] = if n == 1 { 235 - v.min(235) } else { v };
            }
        }
        Row { hand: 1, g, x: X, y: Y }
    }

    #[test]
    fn a_slot_holds_only_what_can_lie_there_for_that_class() {
        let seen = |items, of| drawn(items).kinds([true; 5], of);
        assert_eq!(seen(["dematerializer", "akm", "", "", ""], ANY)[..2], [vec!["dematerializer"], vec!["akm"]]);
        // A dematerializer on its way back looks like a barricade (Las Vegas
        // 2026-12-05 13:50, a teammate's): that is a gadget and says nothing at Q.
        let back = seen(["barricade", "", "jump_pad", "", ""], ANY);
        assert!(back[0].iter().all(|k| *k == "dematerializer") && back[2] == ["jump_pad"], "{back:?}");
        // Everything has somebody to carry it, weapons and specializations one class.
        for k in KINDS {
            assert!(!k.4.is_empty() && k.4.chars().all(|c| "LMH".contains(c)) && (k.4.len() == 1 || matches!(k.3, Sort::Gadget | Sort::Never)), "{k:?}");
        }
    }

    /// Two mines and the trap look nearly the same.
    #[test]
    fn a_mine_or_the_trap() {
        let seen = |items, of| drawn(items).kinds([true; 5], of)[2].clone();
        let heavy = |k| seen(["winch_claw", "sledgehammer", k, "", ""], ANY);
        let medium = |k| seen(["shockwave", "akm", k, "", ""], ANY);
        assert_eq!((heavy("pyro_mine"), heavy("explosive_mine")), (vec!["pyro_mine"], vec!["explosive_mine"]));
        assert!(!heavy(GLITCH_TRAP).contains(&GLITCH_TRAP) && !medium("pyro_mine").contains(&"pyro_mine"));
        // Without a shape of the trap here nobody can tell: both.
        if has_shape(GLITCH_TRAP) {
            assert_eq!((medium(GLITCH_TRAP), medium("explosive_mine")), (vec![GLITCH_TRAP], vec!["explosive_mine"]));
        } else {
            assert!(["explosive_mine", GLITCH_TRAP].iter().all(|k| medium("explosive_mine").contains(k)));
        }
        // Not known who: both, so neither is said. Known from before: not both.
        let who = seen(["", "", "pyro_mine", "", ""], ANY);
        assert!(who.contains(&"pyro_mine") && who.contains(&GLITCH_TRAP), "{who:?}");
        assert!(!seen(["", "", "pyro_mine", "", ""], killicon::HEAVY).contains(&GLITCH_TRAP));
        // The specialization says it too, where the weapon isn't clear.
        assert!(!seen(["winch_claw", "", "pyro_mine", "", ""], ANY).contains(&GLITCH_TRAP));
    }

    /// What has no shape here isn't taken for what it looks like.
    #[test]
    fn a_smoke_grenade_is_no_sonar_grenade() {
        let gone = |k: &str| !KINDS.iter().any(|x| x.0 == k);
        let or = |kind, like, of, elims| killicon::or_unseen(kind, like, of, elims);
        assert_eq!(or("sonar_grenade", 0.92, killicon::HEAVY, false).contains(&"smoke_grenade"), gone("smoke_grenade"));
        assert_eq!(or("explosive_mine", 0.92, ANY, true), if gone("gas_mine") { vec!["gas_mine"] } else { vec![] });
        // With a shape for each of them nothing is ever held back.
        if has_shape(GLITCH_TRAP) && !["gas_mine", "smoke_grenade", "goo_grenade", "glitch_grenade"].iter().any(|k| gone(k)) {
            assert!(KINDS.iter().all(|k| or(k.0, 0.0, ANY, false).is_empty()));
        }
        // More like it than those ever are; in the kill feed, where they never
        // are; another class's.
        assert!(or("sonar_grenade", 0.95, ANY, false).is_empty() && or("gas_grenade", 0.9, ANY, true).is_empty());
        assert!(or("explosive_mine", 0.92, killicon::HEAVY, false).is_empty());
    }

    /// Looks one a second from 0: the number on the slot, 9 in hand, 8 no look.
    fn looks(kind: &'static str, numbers: &[u8]) -> Vec<(i64, Look)> {
        let one = |n: u8| {
            let mut slots: [Slot; 5] = Default::default();
            slots[2] = Slot { kinds: vec![kind], left: (n < 4).then_some(n) };
            Look { hand: if n == 9 { 2 } else { 1 }, slots }
        };
        numbers.iter().enumerate().filter(|(_, n)| **n != 8).map(|(t, n)| (t as i64 * 1000, one(*n))).collect()
    }

    #[test]
    fn one_throw_or_not_shown() {
        let pyro = |n: &[u8], last: i64| one_throw(&looks("pyro_grenade", n), "pyro_grenade", 24_000, last);
        // 20 s ready, in hand, thrown at 22 s; elims at 24 and 30 s.
        let n = [vec![1u8; 20], vec![9, 9], vec![0; 12]].concat();
        assert!(pyro(&n, 30_000));
        // Mines lie around; another item says nothing.
        assert!(!one_throw(&looks("pyro_mine", &n), "pyro_mine", 24_000, 30_000));
        assert!(!one_throw(&looks("pyro_grenade", &n), "frag_grenade", 24_000, 30_000));
        // Not looked at for 6 s: maybe a new life with a new one.
        let mut gap = n.clone();
        gap[12..18].fill(8);
        assert!(!pyro(&gap, 30_000));
        // Used up a moment before: the one before may still burn.
        let mut before = n.clone();
        before[..10].fill(0);
        assert!(!pyro(&before, 30_000));
        // The next one came before the last elim.
        assert!(!pyro(&[n.clone(), vec![0; 12], vec![1, 9, 0, 0]].concat(), 49_000));
        // Never seen going down, or no looks at all.
        assert!(!pyro(&[1; 34], 30_000));
        assert!(!pyro(&[], 30_000));
        // Two gas grenades: one gone, or both.
        let gas = |a: u8, b: u8| one_throw(&looks("gas_grenade", &[vec![2u8; 20], vec![a; 4], vec![b; 6]].concat()), "gas_grenade", 23_000, 28_000);
        assert!(gas(1, 1));
        assert!(!gas(1, 0));
    }

    #[test]
    fn the_next_one_is_never_there_that_soon() {
        let one = too_soon_for_another;
        assert!(one("pyro_grenade", 0) && one("pyro_grenade", 6_000) && !one("pyro_grenade", 7_000));
        assert!(one("frag_grenade", 6_000) && !one("frag_grenade", 6_500));
        // Two of them in hand, or never told apart.
        assert!(!one("gas_grenade", 1_000) && !one("c4", 0) && !one("akm", 0));
    }

    /// Developer run: SLOTS_DIR has <game>.bin (corners, 390 x 110 grey) and
    /// <game>.json (their times); SLOTS_THROWS "<game> <kind> <first> <last>".
    #[test]
    #[ignore = "needs saved games"]
    fn slots_of_saved_games() {
        let env = |k: &str| std::env::var(k).unwrap();
        let dir = std::path::PathBuf::from(env("SLOTS_DIR"));
        let throws = std::fs::read_to_string(env("SLOTS_THROWS")).unwrap();
        let (mut out, mut spent, mut n) = (String::new(), std::time::Duration::ZERO, 0);
        let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|f| f.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "bin")).collect();
        files.sort();
        shapes();
        for f in files {
            let game = f.file_stem().unwrap().to_string_lossy().to_string();
            let times: Vec<i64> = serde_json::from_str(&std::fs::read_to_string(f.with_extension("json")).unwrap()).unwrap();
            let all = std::fs::read(&f).unwrap();
            let mut looks = Vec::new();
            for (t, g) in times.iter().zip(all.chunks_exact(CW * CH)) {
                // With the contrast every HUD crop gets.
                let more = |v: u8| ((v as f32 - 128.0) * 1.15 + 128.0).clamp(0.0, 255.0) as u8;
                let img = Image { width: CW as u32, height: CH as u32, bgra: g.iter().flat_map(|&v| [more(v), more(v), more(v), 255]).collect() };
                let now = std::time::Instant::now();
                let l = look(&img);
                spent += now.elapsed();
                n += 1;
                if let Some(l) = l {
                    let s: Vec<String> = l.slots.iter().map(|s| format!("{}:{}", s.kinds.join("/"), s.left.map_or("-".into(), |n| n.to_string()))).collect();
                    out.push_str(&format!("{game} {t} {} {}\n", l.hand, s.join(" ")));
                    looks.push((*t, l));
                }
            }
            looks.sort_by_key(|l| l.0);
            for t in throws.lines().map(|l| l.split(' ').collect::<Vec<_>>()).filter(|t| t[0] == game) {
                println!("THROW {} {} {} {} {}", t[0], t[1], t[2], t[3], one_throw(&looks, t[1], t[2].parse().unwrap(), t[3].parse().unwrap()));
            }
        }
        std::fs::write(env("SLOTS_OUT"), out).unwrap();
        println!("{n} looks, {:.2} s, {:.2} ms each", spent.as_secs_f64(), spent.as_secs_f64() * 1000.0 / n as f64);
    }
}
