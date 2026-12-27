//! What a kill was made with, from the white icon between the two names of a
//! kill-feed row: the shape is compared with one shape per kind. Beside
//! `feedicon` (which only tells kills from revives) and used after it: nothing
//! here changes how names, kills or revives are read.

use std::sync::OnceLock;

use crate::ocr::Image;

/// The kinds, in the order of their shapes: a short name to keep, the name to
/// show, whether its shape was made from our own pictures of the game, the slot
/// it lies in, and the classes that can carry it (Light, Medium, Heavy). Names
/// were compared with the icons on thefinals.wiki. All shapes here were
/// made so. The game has more kinds: to add one, put its line in kill_icons.names
/// and its shape at the same place in kill_icons.pgm. The short name is in saved reports and stays when the game renames
/// something (Thermal Vision came back as True Sight in 12.0.0).
pub const KINDS: &[(&str, &str, bool, Sort, &str)] = &{
    use Sort::*;
    include!("../assets/kill_icons.names")
};
/// The kinds without a shape here, a short name and the name to show: reports of a
/// version that had one keep their names.
const UNSEEN: &[(&str, &str)] = include!("../assets/kill_icons.unseen");
/// The shapes side by side (PGM, 8-bit grey, `W` x `H` each), as a kill-feed
/// crop at `feedicon::SCALE` shows them on a dark scene: means of up to 60
/// pictures of 19 games (2026-12-04 to 06). Those of gadgets that hardly ever make
/// an elim are from the slots at the bottom right (own ones, and teammates' while
/// down), 68 to a slot's 64 pixels. Only to compare with, never to show.
const SHAPES: &[u8] = include_bytes!("../assets/kill_icons.pgm");

/// Where a kind lies: a specialization at Q, the weapon at 1, gadgets at 2 to 4.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sort {
    Special,
    Weapon,
    Gadget,
    /// In the kill feed only.
    Never,
}

/// Classes, a bit each.
pub type Classes = u8;
pub const LIGHT: Classes = 1;
pub const MEDIUM: Classes = 2;
pub const HEAVY: Classes = 4;
pub const ANY: Classes = LIGHT | MEDIUM | HEAVY;

/// The name to show for a kind.
pub fn called(kind: &str) -> Option<&'static str> {
    KINDS.iter().map(|k| (k.0, k.1)).chain(UNSEEN.iter().copied()).find(|k| k.0 == kind).map(|k| k.1)
}

/// The classes that can carry a kind.
pub fn carried_by(kind: &str) -> Classes {
    KINDS.iter().find(|k| k.0 == kind).map_or(ANY, |k| k.4.chars().fold(0, |all, c| all | match c { 'L' => LIGHT, 'M' => MEDIUM, _ => HEAVY }))
}

const W: usize = 72;
const H: usize = 56;
/// The icon's room in the crop, from the end of the killer's name.
const LEFT: i32 = -14;
const ROOM_W: usize = 140;
const ROOM_H: usize = 72;
/// Where a shape's left edge may lie in the room (it may stick out of it).
const FROM_X: i32 = -8;
const TO_X: i32 = 52;

/// Icons are white; with fewer pixels this bright (`SOME`) there is none to see.
const WHITE: u8 = 190;
const SOME: usize = 40;
/// How much brighter than the scene an icon cut by the room's left edge is there.
const CUT: i16 = 70;
/// Likeness (normalised correlation) from which it is that kind, and how much
/// less any other kind must be like it.
const FROM: f32 = 0.85;
const AHEAD: f32 = 0.06;
/// The same when only a few kinds are possible.
const FROM_FEW: f32 = 0.8;
/// Two kinds almost the same: always a little nearer to the right one, so less
/// is asked between the two, but more likeness (a third kind like them must not
/// pass for one).
const TWINS: [(&str, &str, f32); 3] = [("lh1", "pike556", 0.03), ("pyro_mine", "explosive_mine", 0.012), ("glitch_trap", "explosive_mine", 0.012)];
const TWIN_FROM: f32 = 0.93;

/// How much less like it another kind must be, when it is `like` this one:
/// `most`, or what their being twins asks.
pub(crate) fn ahead(kind: &str, other: &str, like: f32, most: f32) -> f32 {
    TWINS.iter().find(|t| like >= TWIN_FROM && ((t.0, t.1) == (kind, other) || (t.1, t.0) == (kind, other))).map_or(most, |t| t.2)
}

/// Kinds that pass for others where they have no shape here to be told by (the
/// public copy has only shapes made from our own pictures): which, who carries
/// it, whether it makes elims, for what it passes, and how like that it can get
/// (0.02 more than the icon on the wiki is). The other is then named only when
/// it is more like it than that. With a shape for each of them this says nothing.
const PASSES_FOR: [(&str, Classes, bool, [&str; 2], f32); 5] = [
    ("glitch_trap", MEDIUM, false, ["explosive_mine", "pyro_mine"], 1.01),
    ("gas_mine", MEDIUM, true, ["explosive_mine", "pyro_mine"], 0.935),
    ("smoke_grenade", ANY, false, ["sonar_grenade", "gas_grenade"], 0.935),
    ("goo_grenade", ANY, false, ["sonar_grenade", "gas_grenade"], 0.935),
    ("glitch_grenade", LIGHT, false, ["sonar_grenade", "gas_grenade"], 0.935),
];

/// What a `kind` seen with this likeness may be instead, in the hands of one of
/// these classes: only kinds without a shape here.
pub(crate) fn or_unseen(kind: &str, like: f32, of: Classes, elims_only: bool) -> Vec<&'static str> {
    let maybe = PASSES_FOR.iter().filter(|p| p.3.contains(&kind) && like < p.4 && p.1 & of != 0 && (p.2 || !elims_only));
    maybe.map(|p| p.0).filter(|k| !KINDS.iter().any(|x| x.0 == *k) && !crate::slots::has_shape(k)).collect()
}

/// Every `step`th pixel of a shape, or of the room where one may lie, with
/// their sum and how far they spread. Whole numbers: at most 1,008 x 255 x 255.
pub(crate) struct Dots {
    px: Vec<i16>,
    sum: i32,
    spread: f32,
}

impl Dots {
    pub(crate) fn of(px: Vec<i16>) -> Self {
        let sum = px.iter().map(|&p| p as i32).sum::<i32>();
        let sq = px.iter().map(|&p| p as i32 * p as i32).sum::<i32>();
        let spread = (sq as f64 - sum as f64 * sum as f64 / px.len() as f64) as f32;
        Self { px, sum, spread }
    }

    /// Where a shape's corner is at (x0, y0) of the room.
    fn at(room: &[i16], x0: i32, y0: i32, step: usize) -> Self {
        let mut px = Vec::with_capacity(H.div_ceil(step) * W.div_ceil(step));
        for y in (0..H as i32).step_by(step) {
            let from = (y + y0 + PAD) as usize * PADDED_W + (x0 + PAD) as usize;
            px.extend(room[from..from + W].iter().step_by(step));
        }
        Self::of(px)
    }

    /// 1 the same, 0 nothing alike.
    pub(crate) fn likeness(&self, shape: &Dots) -> f32 {
        let n = self.px.len() as f64;
        // One flat colour (white on white) is like nothing.
        if (self.spread as f64) < 100.0 * n {
            return 0.0;
        }
        let both = self.px.iter().zip(&shape.px).map(|(&a, &b)| a as i32 * b as i32).sum::<i32>();
        (both as f64 - self.sum as f64 * shape.sum as f64 / n) as f32 / (self.spread * shape.spread).sqrt()
    }
}

/// A kind's shape at one pixel (0 outside it).
pub(crate) fn shape_at(kind: usize, x: i32, y: i32) -> u8 {
    if x < 0 || y < 0 || x >= W as i32 || y >= H as i32 {
        return 0;
    }
    SHAPES[SHAPES.len() - KINDS.len() * W * H + y as usize * KINDS.len() * W + kind * W + x as usize]
}

/// Every kind's shape, on every 4th pixel (to find it) and every 2nd (to judge).
fn shapes() -> &'static [[Dots; 2]] {
    static S: OnceLock<Vec<[Dots; 2]>> = OnceLock::new();
    S.get_or_init(|| {
        let all = &SHAPES[SHAPES.len() - KINDS.len() * W * H..];
        let wide = KINDS.len() * W;
        let dots = |n: usize, step: usize| Dots::of((0..H).step_by(step).flat_map(|y| (0..W).step_by(step).map(move |x| all[y * wide + n * W + x] as i16)).collect());
        (0..KINDS.len()).map(|n| [dots(n, 4), dots(n, 2)]).collect()
    })
}

/// Black around the room, for a shape that sticks out of it.
const PAD: i32 = 24;
const PADDED_W: usize = ROOM_W + 2 * PAD as usize;
const PADDED_H: usize = ROOM_H + 2 * PAD as usize;

/// The kind of the icon right of a name ending at `x`, on the row centred at
/// `cy` (pixels of a kill-feed `crop` at `feedicon::SCALE`). None: not clear
/// (faded, a white scene, a marker over it, a kind not known, no icon).
pub fn kind_right_of(crop: &Image, x: f32, cy: f32) -> Option<&'static str> {
    likest(crop, x, cy, None)
}

/// The same for an own elim, with `slots::short_list` around it: it must be one
/// of those, and where the icon alone isn't clear enough it only has to be told
/// apart from them. An empty list is no list.
pub fn kind_of_own(crop: &Image, x: f32, cy: f32, short: &[&str]) -> Option<&'static str> {
    match kind_right_of(crop, x, cy) {
        Some(k) => (short.is_empty() || short.contains(&k)).then_some(k),
        None if short.is_empty() => None,
        None => likest(crop, x, cy, Some(short)),
    }
}

fn likest(crop: &Image, x: f32, cy: f32, among: Option<&[&str]>) -> Option<&'static str> {
    let (x0, y0) = (x.round() as i32 + LEFT, cy.round() as i32 - ROOM_H as i32 / 2);
    let (w, h) = (crop.width as i32, crop.height as i32);
    let mut room = vec![0i16; PADDED_W * PADDED_H];
    let mut white = 0;
    for y in 0..ROOM_H as i32 {
        for x in 0..ROOM_W as i32 {
            let (cx, cy) = (x0 + x, y0 + y);
            if cx < 0 || cy < 0 || cx >= w || cy >= h {
                continue;
            }
            // The icon's white against coloured names and scenes: the least of R, G, B.
            let p = ((cy * w + cx) * 4) as usize;
            let v = crop.bgra[p].min(crop.bgra[p + 1]).min(crop.bgra[p + 2]);
            white += (v >= WHITE) as usize;
            room[(y + PAD) as usize * PADDED_W + (x + PAD) as usize] = v as i16;
        }
    }
    // Something bright runs out of the room on the left: the name was read too
    // far to the right, and the icon is cut (an AKM without its muzzle looks
    // like another rifle).
    let mut edge: Vec<i16> = (0..ROOM_H).map(|y| room[(y + PAD as usize) * PADDED_W + PAD as usize]).collect();
    edge.sort_unstable();
    if white < SOME || edge[ROOM_H - 1] - edge[ROOM_H / 2] >= CUT {
        return None;
    }
    // Where each kind fits best.
    let mut found: Vec<(f32, usize, i32, i32)> = (0..KINDS.len()).filter(|&n| among.is_none_or(|a| a.contains(&KINDS[n].0))).map(|n| (0.0, n, 0, 0)).collect();
    for y in (0..=(ROOM_H - H) as i32).step_by(2) {
        for x in (FROM_X..=TO_X).step_by(2) {
            let here = Dots::at(&room, x, y, 4);
            for best in found.iter_mut() {
                let l = here.likeness(&shapes()[best.1][0]);
                if l > best.0 {
                    *best = (l, best.1, x, y);
                }
            }
        }
    }
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    // The likest six, looked at closely.
    let mut close: Vec<(f32, usize)> = found[..6.min(found.len())]
        .iter()
        .map(|&(_, n, x, y)| {
            let near = (-2..=2).flat_map(|dy| (-2..=2).map(move |dx| (dx, dy)));
            (near.map(|(dx, dy)| Dots::at(&room, x + dx, y + dy, 2).likeness(&shapes()[n][1])).fold(0f32, f32::max), n)
        })
        .collect();
    close.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (like, kind) = (close.first()?.0, KINDS[close[0].1].0);
    let sure = close[1..].iter().all(|c| like - c.0 >= ahead(kind, KINDS[c.1].0, like, AHEAD));
    (like >= among.map_or(FROM, |_| FROM_FEW) && sure && or_unseen(kind, like, ANY, true).is_empty()).then_some(kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shape_is_its_own_kind_on_a_black_scene() {
        let head = format!("P5\n{} {}\n255\n", KINDS.len() * W, H);
        assert!(SHAPES.starts_with(head.as_bytes()));
        assert_eq!(SHAPES.len(), head.len() + KINDS.len() * W * H);
        for (n, (name, ..)) in KINDS.iter().enumerate() {
            let all = &SHAPES[head.len()..];
            let (w, h) = (300usize, 120usize);
            let mut bgra = vec![0u8; w * h * 4];
            for y in 0..H {
                for x in 0..W {
                    let v = all[y * KINDS.len() * W + n * W + x];
                    bgra[((y + 30) * w + x + 100) * 4..][..3].fill(v);
                }
            }
            let is = kind_right_of(&Image { width: w as u32, height: h as u32, bgra }, 106.0, 58.0);
            assert_eq!(is, Some(*name));
        }
    }

    /// The kill feed as the reader crops it, from a sharp picture.
    fn feed_of(pic: &std::path::Path) -> Image {
        let pic = Image::load(pic).unwrap();
        let (w, h) = (1920usize, 1080usize);
        let mut px = vec![0u8; w * h * 4];
        crate::feedpics::paste(&mut px, w, h, &pic.bgra, pic.width as usize, pic.height as usize, crate::feedpics::KILLFEED_BOX);
        let img = crate::ocr::prepare(&std::sync::Arc::new(Image { width: w as u32, height: h as u32, bgra: px }), &crate::layout::HudLayout::default());
        let r = crate::hud::HudProfile::default_profile().def.regions["killfeed"].clone();
        assert_eq!(r.scale, crate::feedicon::SCALE);
        let crop = crate::ocr::hud_crop(&img, r.rect, r.scale, crate::ocr::hud_anchor("killfeed"));
        crate::ocr::clear_prepared();
        crop
    }

    /// Developer run over saved sharp pictures: KILL_ICONS_LIST has a line
    /// "<picture ms> <x> <cy> <mark> [<kind>,<kind>...]" per name (crop pixels), KILL_ICONS_FEED is the
    /// feed folder; writes "<line> <kind>" to KILL_ICONS_OUT and prints the cost.
    #[test]
    #[ignore = "needs saved games"]
    fn kinds_of_saved_pictures() {
        let env = |k: &str| std::env::var(k).unwrap();
        let (list, feed) = (std::fs::read_to_string(env("KILL_ICONS_LIST")).unwrap(), std::path::PathBuf::from(env("KILL_ICONS_FEED")));
        let (mut out, mut held, mut spent, mut asked) = (String::new(), (String::new(), None::<Image>), std::time::Duration::ZERO, 0);
        shapes();
        for l in list.lines() {
            let f: Vec<&str> = l.split_whitespace().collect();
            if held.0 != f[0] {
                held = (f[0].to_string(), Some(feed_of(&feed.join(format!("{}_k.jpg", f[0])))));
            }
            let t = std::time::Instant::now();
            // The short list of an own elim.
            let short: Vec<&str> = f.get(4).map(|s| s.split(',').collect()).unwrap_or_default();
            let k = kind_of_own(held.1.as_ref().unwrap(), f[1].parse().unwrap(), f[2].parse().unwrap(), &short);
            spent += t.elapsed();
            asked += 1;
            out.push_str(&format!("{l} {}\n", k.unwrap_or("-")));
        }
        std::fs::write(env("KILL_ICONS_OUT"), out).unwrap();
        println!("{asked} names, {:.3} s, {:.2} ms each", spent.as_secs_f64(), spent.as_secs_f64() * 1000.0 / asked as f64);
    }
}
