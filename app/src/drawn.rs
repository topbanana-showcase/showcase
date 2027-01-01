//! Letters of a scoreboard name told by how they are drawn: 1, I and L, and 0
//! and O. OCR takes them for each other; the board's font doesn't. A 1 has a
//! flag at its top and a foot on both sides, an L a foot on the right, an I
//! neither, and the sides of a 0 stand closer together than an O's.
//!
//! Measured on 4,800 board rows of 32 games (2026-12-04 to 24), checked by
//! eye against enlarged pictures: 7,880 of 7,886 letters right, 55 left
//! open; the six stand in names OCR had read wrong otherwise (a D as an O).
//!
//! Only on the pictures it was measured on, 1080p and a shrunk game's 720p
//! (`ocr::letters_known`): elsewhere nothing is told, and the name stays as
//! OCR read it.

use crate::ocr::Image;

/// A word of the row-by-row board that holds a name as drawn (`letters`).
const MARK: &str = "\u{1}";
/// A doubtful letter whose shape couldn't be told.
pub const OPEN: char = '?';

/// The cut-out: this many rows, the first this far above the row's centre.
const H: usize = 26;
const ABOVE: i32 = 16;
/// How wide a name can be (px), and the room in front of it.
const W: usize = 175;
const ROOM: i32 = 4;
/// Two letters of a name are never this far apart (px); its last one and the
/// icon behind the "#1234" are 45 or more.
const APART: i32 = 15;

/// The sides of a 0 stand 6.2-6.7 px apart, an O's 7.0-7.7 (middle to middle).
const ZERO_MAX: f32 = 6.75;
const O_MIN: f32 = 6.9;
const ROUND: std::ops::Range<f32> = 5.6..8.2;

fn thin(c: char) -> bool {
    matches!(c, '1' | 'I' | 'L' | '|' | '!')
}

fn round(c: char) -> bool {
    matches!(c, '0' | 'O')
}

/// Whether a letter as OCR read it can be the one drawn.
pub fn alike(read: char, drawn: char) -> bool {
    let r = read.to_ascii_uppercase();
    (thin(r) && thin(drawn)) || (round(r) && round(drawn))
}

/// How wide a letter is drawn (px), at least and at most.
fn width(c: char) -> (f32, f32) {
    let w = match c {
        c if thin(c) => return (2.5, 7.9),
        c if round(c) => return (8.6, 9.7),
        '2' => 8.0,
        '3' | 'P' => 8.2,
        '4' => 9.6,
        '5' => 7.9,
        '6' | '9' | 'S' => 8.5,
        '7' => 9.2,
        'T' => 8.8,
        'B' | 'Z' => 8.7,
        'A' => 10.4,
        'N' | 'H' => 9.5,
        'M' => 12.2,
        'X' => 9.7,
        'Y' | 'C' => 9.3,
        'G' | 'U' | 'D' | 'K' => 9.4,
        'E' | 'F' => 7.4,
        'R' => 8.9,
        'W' => 14.4,
        'V' => 10.0,
        'J' => 4.2,
        '.' => 2.9,
        'Q' => 9.6,
        '-' => 6.2,
        _ => 9.0,
    };
    (w, w)
}

/// A piece of touching ink.
#[derive(Clone, Copy)]
struct Piece {
    x0: i32,
    x1: i32,
    y0: i32,
    y1: i32,
    n: u32,
    sum_x: i32,
    max: f32,
}

/// One row's ink, 0 (background) to 1 (as bright as the name).
struct Ink {
    w: usize,
    v: Vec<f32>,
}

impl Ink {
    /// The row cut out of the picture: your own row is dark on white, the
    /// others white on their team's colour.
    fn cut(img: &Image, left: i32, top: i32) -> Option<Ink> {
        let w = W.min((img.width as i32 - left).max(0) as usize);
        if left < 0 || top < 0 || w < 20 || top as usize + H > img.height as usize {
            return None;
        }
        let mut light = Vec::with_capacity(w * H);
        for y in top as usize..top as usize + H {
            let at = (y * img.width as usize + left as usize) * 4;
            light.extend(img.bgra[at..at + w * 4].chunks_exact(4).map(|p| p[0].min(p[1]).min(p[2])));
        }
        let mut hist = [0u32; 260];
        for v in &light {
            hist[*v as usize + 2] += 1;
        }
        let (mut bg, mut most) = (0, 0);
        for v in 0..256 {
            let n = hist[v..v + 5].iter().sum::<u32>();
            if n > most {
                (bg, most) = (v, n);
            }
        }
        let bg = bg as f32;
        let ink = |v: f32| if bg > 150.0 { (bg - v) / (bg - 16.0) } else { (v - bg) / (235.0 - bg) };
        Some(Ink { w, v: light.into_iter().map(|v| ink(v as f32).clamp(0.0, 1.2)).collect() })
    }

    fn at(&self, x: i32, y: i32) -> f32 {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= H as i32 {
            return 0.0;
        }
        self.v[y as usize * self.w + x as usize].min(1.0)
    }

    /// The ink of a column (between two when `x` is), mean over rows `a..=b`.
    fn col(&self, x: f32, a: i32, b: i32) -> f32 {
        let (i, f) = (x.floor() as i32, x - x.floor());
        (a..=b).map(|y| (1.0 - f) * self.at(i, y) + f * self.at(i + 1, y)).sum::<f32>() / (b - a + 1).max(1) as f32
    }

    /// What touches at this much ink, left to right.
    fn pieces(&self, min: f32) -> Vec<Piece> {
        let w = self.w as i32;
        let mut seen = vec![false; self.v.len()];
        let mut out: Vec<Piece> = Vec::new();
        let mut todo = Vec::new();
        // (The rows at the very top are the row above.)
        for s in 2 * self.w..self.v.len() {
            if seen[s] || self.v[s] < min {
                continue;
            }
            seen[s] = true;
            todo.push(s);
            let mut p = Piece { x0: i32::MAX, x1: 0, y0: i32::MAX, y1: 0, n: 0, sum_x: 0, max: 0.0 };
            while let Some(k) = todo.pop() {
                let (x, y) = ((k % self.w) as i32, (k / self.w) as i32);
                (p.x0, p.x1, p.y0, p.y1) = (p.x0.min(x), p.x1.max(x), p.y0.min(y), p.y1.max(y));
                (p.n, p.sum_x, p.max) = (p.n + 1, p.sum_x + x, p.max.max(self.v[k]));
                for (nx, ny) in [(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)] {
                    if nx < 0 || nx >= w || ny < 0 || ny >= H as i32 {
                        continue;
                    }
                    let z = (ny * w + nx) as usize;
                    if !seen[z] && self.v[z] >= min {
                        seen[z] = true;
                        todo.push(z);
                    }
                }
            }
            if p.n >= 4 || p.max > 0.9 {
                out.push(p);
            }
        }
        let mid = |p: &Piece| p.sum_x as f32 / p.n as f32;
        out.sort_by(|a, b| mid(a).total_cmp(&mid(b)));
        out
    }
}

/// Which letters each piece of ink is, by their widths: (first, how many) a
/// piece, one to three letters where they touch. None unless all pieces and
/// all letters are used.
fn spell(pieces: &[Piece], text: &[char]) -> Option<Vec<(usize, usize)>> {
    let (n, m) = (pieces.len(), text.len());
    let mut best: Vec<Vec<Option<(f32, usize)>>> = vec![vec![None; m + 1]; n + 1];
    best[0][0] = Some((0.0, 0));
    for i in 0..n {
        let w = (pieces[i].x1 - pieces[i].x0 + 1) as f32;
        for j in 0..m {
            let Some((cost, _)) = best[i][j] else { continue };
            let (mut lo, mut hi) = (0.0, 0.0);
            for k in 1..=3.min(m - j) {
                let (a, b) = width(text[j + k - 1]);
                lo += a - if k > 1 { 1.5 } else { 0.0 };
                hi += b + if k > 1 { 1.2 } else { 0.0 };
                let off = (lo - w).max(w - hi).max(0.0);
                if off > 1.8 {
                    continue;
                }
                let c = cost + off + (k - 1) as f32 * 1.5;
                if best[i + 1][j + k].is_none_or(|b| c < b.0) {
                    best[i + 1][j + k] = Some((c, k));
                }
            }
        }
    }
    let mut j = m;
    let mut out = Vec::with_capacity(n);
    for i in (1..=n).rev() {
        let (_, k) = best[i][j]?;
        out.push((j - k, k));
        j -= k;
    }
    out.reverse();
    (n > 0 && j == 0).then_some(out)
}

/// The middle one.
fn median(mut v: Vec<i32>) -> i32 {
    v.sort_unstable();
    v[v.len() / 2]
}

/// The name `text` (as OCR read it, without tag and "#1234") on the board row
/// whose centre is at `y`, starting at `x` (parts of the picture), as drawn:
/// its 1, I, L, 0 and O by their shape, `OPEN` where that can't be told, the
/// rest as given. None when the ink isn't that name's, letter by letter.
pub fn letters(img: &Image, x: f32, y: f32, text: &str) -> Option<String> {
    let (iw, ih) = (img.width as f32, img.height as f32);
    if !(1076.0..=1092.0).contains(&ih) || (iw / ih * 9.0 / 16.0 - 1.0).abs() > 0.01 {
        return None;
    }
    let text: Vec<char> = text.to_uppercase().chars().collect();
    if !text.iter().any(|&c| thin(c) || round(c)) {
        return None;
    }
    let ink = Ink::cut(img, (x * iw).floor() as i32 - ROOM, (y * ih).round() as i32 - ABOVE)?;
    let mut found: Option<(usize, Vec<Piece>, Vec<(usize, usize)>)> = None;
    // Letters that touch come apart at more ink.
    for min in [0.45, 0.55, 0.65, 0.75] {
        let mut pieces = ink.pieces(min);
        let mut first: Vec<f32> = pieces.iter().take(4).map(|p| p.max).collect();
        first.sort_by(|a, b| b.total_cmp(a));
        let Some(bright) = first.get(1).or(first.first()).copied() else { continue };
        // The "#1234" behind the name is dim: too dim to be a piece at all at
        // some ink, and then the platform icon comes next, far off.
        let end = (0..pieces.len()).find(|&i| pieces[i].max <= bright * 0.72 || (i > 0 && pieces[i].x0 - pieces[i - 1].x1 > APART)).unwrap_or(pieces.len());
        pieces.truncate(end);
        let Some(spelt) = spell(&pieces, &text) else { continue };
        let touching = spelt.iter().filter(|s| s.1 > 1).count();
        if found.as_ref().is_none_or(|f| touching < f.0) {
            found = Some((touching, pieces, spelt));
        }
        if touching == 0 {
            break;
        }
    }
    let (_, pieces, spelt) = found?;
    let caps: Vec<&Piece> = pieces.iter().zip(&spelt).filter(|(_, s)| s.1 == 1 && !matches!(text[s.0], '_' | '-' | '.' | 'J' | 'Q')).map(|(p, _)| p).collect();
    if caps.is_empty() {
        return None;
    }
    let (y0, y1) = (median(caps.iter().map(|p| p.y0).collect()), median(caps.iter().map(|p| p.y1).collect()));
    let h = y1 - y0 + 1;
    if !(10..=16).contains(&h) {
        return None;
    }
    let mut out: Vec<char> = text.iter().map(|&c| if thin(c) || round(c) { OPEN } else { c }).collect();
    for (p, &(j, k)) in pieces.iter().zip(&spelt) {
        let here = &text[j..j + k];
        if k == 1 && round(here[0]) {
            let mid = (h as f32 * 0.3).round() as i32;
            out[j] = zero_or_o(&ink, p, y0 + mid, y1 - mid);
            continue;
        }
        let at: Vec<usize> = (j..j + k).filter(|&q| thin(text[q])).collect();
        // Beside a letter that has an upright of its own, whose is whose isn't told.
        if at.is_empty() || here.iter().any(|&c| !thin(c) && !"AVWXYZS2357".contains(c)) {
            continue;
        }
        let stems = uprights(&ink, p, y0, y1);
        if stems.len() == at.len() {
            for (s, q) in stems.into_iter().zip(at) {
                out[q] = one_i_or_l(&ink, s, y0, y1);
            }
        }
    }
    Some(out.into_iter().collect())
}

/// 0 or O, by how far apart its two sides stand halfway up (rows `a..=b`).
fn zero_or_o(ink: &Ink, p: &Piece, a: i32, b: i32) -> char {
    let (x0, x1) = (p.x0 as f32, p.x1 as f32);
    let v = |x: f32| ink.col(x, a, b);
    let left = v(x0).max(v(x0 + 1.0)).max(v(x0 + 2.0)) / 2.0;
    let right = v(x1).max(v(x1 - 1.0)).max(v(x1 - 2.0)) / 2.0;
    let mut l = x0 - 1.0;
    while l < x1 && v(l) < left {
        l += 0.05;
    }
    let mut r = x1 + 1.0;
    while r > x0 && v(r) < right {
        r -= 0.05;
    }
    // The middle of the ink over one side's width.
    let side = |from: f32| {
        let (s, n) = (0..17).map(|q| from + q as f32 * 0.25).fold((0.0, 0.0), |(s, n), x| (s + v(x) * x, n + v(x)));
        s / n
    };
    match side(r - 3.2) - side(l - 0.8) {
        d if !ROUND.contains(&d) => OPEN,
        d if d < ZERO_MAX => '0',
        d if d > O_MIN => 'O',
        _ => OPEN,
    }
}

/// The columns of a piece inked over the letters' whole height.
fn uprights(ink: &Ink, p: &Piece, y0: i32, y1: i32) -> Vec<f32> {
    let mut out: Vec<(f32, f32)> = Vec::new();
    for q in 0..=((p.x1 - p.x0 + 1) * 4) {
        let x = p.x0 as f32 - 0.5 + q as f32 * 0.25;
        let v = (y0 + 1..y1).map(|y| ink.col(x, y, y)).fold(f32::MAX, f32::min);
        if v < 0.6 {
            continue;
        }
        match out.last_mut() {
            Some(l) if x - l.0 < 4.0 => {
                if v > l.1 {
                    *l = (x, v);
                }
            }
            _ => out.push((x, v)),
        }
    }
    out.into_iter().map(|o| o.0).collect()
}

/// 1, I or L, by what stands out from its upright at `x`.
fn one_i_or_l(ink: &Ink, x: f32, y0: i32, y1: i32) -> char {
    let v = |x: f32| ink.col(x, y0 + 4, y1 - 4);
    let full = v(x);
    let (mut a, mut b) = (x, x);
    while a > x - 4.0 && v(a) > full / 2.0 {
        a -= 0.1;
    }
    while b < x + 4.0 && v(b) > full / 2.0 {
        b += 0.1;
    }
    let (mid, half) = ((a + b) / 2.0, (b - a) / 2.0);
    if half > 2.2 {
        return OPEN;
    }
    // Ink without a gap from the upright out to there: a neighbour's isn't.
    let out = |to: f32, r0: i32, r1: i32| (0..=8).map(|k| ink.col(mid + to * k as f32 / 8.0, r0, r1)).fold(f32::MAX, f32::min) / full;
    let (left, right, flag) = (out(-half - 1.6, y1 - 1, y1), out(half + 1.6, y1 - 1, y1), out(-half - 1.3, y0 + 1, y0 + 2));
    if left > 0.65 && right > 0.65 && flag > 0.5 {
        '1'
    } else if left < 0.5 && right < 0.5 && flag < 0.45 {
        'I'
    } else if left < 0.5 && right > 0.65 && flag < 0.45 {
        'L'
    } else {
        OPEN
    }
}

/// A name as drawn, as a word beside its row's own (`detector::parse_rows`).
pub fn as_word(drawn: &str) -> String {
    format!("{MARK}{drawn}")
}

/// The name such a word holds; None for every other word.
pub fn of_word(text: &str) -> Option<&str> {
    text.strip_prefix(MARK)
}

/// How many pictures must show a letter drawn one way, and how much of all
/// that tell it at all.
pub const PICTURES: usize = 2;
const SHARE: f32 = 0.8;

/// `name` with its look-alike letters as the board's pictures draw them, one
/// vote a picture; those that can't tell a letter must not be the most. The
/// board has capitals only: a letter drawn as I or L is
/// the small one where the kill feed (`feed`: its spellings of the name) has
/// it, an O small after a small letter (the feed reads one between digits as
/// a 0, and says no more).
pub fn settle(name: &str, drawn: &[String], feed: &[&str]) -> String {
    let k: Vec<char> = name.chars().collect();
    let same = |d: &[char]| {
        d.len() == k.len() && {
            let open = |(&c, &x): (&char, &char)| x == OPEN || alike(c, x);
            let off = k.iter().zip(d).filter(|&(c, x)| !c.eq_ignore_ascii_case(x) && !open((c, x))).count();
            off * 5 <= k.len()
        }
    };
    let votes: Vec<Vec<char>> = drawn.iter().map(|d| d.chars().collect::<Vec<char>>()).filter(|d| same(d)).collect();
    let mut out: Vec<char> = Vec::with_capacity(k.len());
    for (p, &c) in k.iter().enumerate() {
        let told: Vec<char> = votes.iter().map(|d| d[p]).filter(|&x| alike(c, x)).collect();
        let most = ['1', 'I', 'L', '0', 'O'].into_iter().map(|x| (told.iter().filter(|&&t| t == x).count(), x)).max_by_key(|m| m.0);
        let open = votes.iter().filter(|d| d[p] == OPEN).count();
        let Some((_, x)) = most.filter(|m| m.0 >= PICTURES && m.0 >= open && m.0 as f32 >= SHARE * told.len() as f32) else {
            out.push(c);
            continue;
        };
        // The board's own capitals stay capitals.
        let small = k.iter().any(|c| c.is_lowercase());
        out.push(match x {
            _ if c.eq_ignore_ascii_case(&x) => c,
            'I' if small && feed.iter().any(|f| f.chars().count() == k.len() && f.chars().nth(p) == Some('i')) => 'i',
            'L' if small => 'l',
            'O' if p > 0 && k[p - 1].is_lowercase() => 'o',
            x => x,
        });
    }
    out.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_clear_majority_of_pictures_settles_a_letter() {
        // lonm1k (2026-12-04 22:23): the kill feed reads "lonmlk", the board "LONMIK".
        assert_eq!(settle("lonmlk", &d(&["LONM1K", "LONM1K", "LONM?K"]), &["lonmlk", "lonmik"]), "lonm1k");
        // One picture is not enough, nor are pictures that disagree.
        assert_eq!(settle("lonmlk", &d(&["LONM1K"]), &[]), "lonmlk");
        assert_eq!(settle("lonmlk", &d(&["LONM1K", "LONM1K", "LONMIK"]), &[]), "lonmlk");
        // KcaRpautmiaRotso (Fortune Stadium 2026-12-30 20:25): its last O, close to the
        // "#2420", was told in 4 pictures of 36, as a 0.
        assert_eq!(settle("lonmlk", &d(&["LONM1K", "LONM1K", "LONM?K", "LONM?K", "LONM?K"]), &[]), "lonmlk");
        // Nothing drawn, nothing changed.
        assert_eq!(settle("lonmlk", &[], &[]), "lonmlk");
    }

    #[test]
    fn the_small_letters_stay_the_kill_feeds() {
        assert_eq!(settle("MillCeha", &d(&["MILLCEHA", "MILLCEHA"]), &["MillCeha"]), "MillCeha");
        assert_eq!(settle("IDucialV", &d(&["LDUCIALV", "LDUCIALV"]), &["IDucialV"]), "lDucialV");
        assert_eq!(settle("Qaempatlhu_pw", &d(&["QAEMPATIHU_PW", "QAEMPATIHU_PW"]), &["Qaempatlhu_pw"]), "QaempatIhu_pw");
        assert_eq!(settle("Sooghadsn034", &d(&["SOOGHADSNO34", "SOOGHADSNO34"]), &["Sooghadsn034"]), "Sooghadsno34");
        assert_eq!(settle("kovvaa", &d(&["K0VVAA", "K0VVAA"]), &["k0vvaa", "kovvaa"]), "k0vvaa");
        // The board's spelling alone is all capitals.
        assert_eq!(settle("UWEI", &d(&["UWE1", "UWE1"]), &[]), "UWE1");
        assert_eq!(settle("GOI", &d(&["GOL", "GOL"]), &[]), "GOL");
    }

    #[test]
    fn only_look_alikes_and_only_of_the_same_name() {
        // A D that OCR read as an O is no 0.
        assert_eq!(settle("Duhimzayar", &d(&["0UHIMZAYAR", "0UHIMZAYAR"]), &[]), "Duhimzayar");
        // Another length, another name.
        assert_eq!(settle("lonmlk", &d(&["LONM1KZ", "LONM1KZ"]), &[]), "lonmlk");
        assert_eq!(settle("Iq", &d(&["J0", "J0"]), &[]), "Iq");
    }

    #[test]
    fn every_piece_of_ink_must_be_a_letter() {
        let p = |x0: i32, x1: i32| Piece { x0, x1, y0: 2, y1: 14, n: 20, sum_x: 0, max: 1.0 };
        // Three pieces as wide as a T, a C and a 1.
        let three = [p(4, 12), p(14, 23), p(25, 32)];
        assert_eq!(spell(&three, &['T', 'C', 'I']), Some(vec![(0, 1), (1, 1), (2, 1)]));
        // A letter more or less than OCR read: not told.
        assert_eq!(spell(&three, &['T', 'C']), None);
        assert_eq!(spell(&three[..2], &['T', 'C', 'M']), None);
        // The A and the 1 touch.
        assert_eq!(spell(&[p(5, 11), p(13, 22), p(24, 42)], &['E', 'N', 'A', 'I']), Some(vec![(0, 1), (1, 1), (2, 2)]));
    }

    #[test]
    fn other_picture_sizes_tell_nothing() {
        for (w, h) in [(1280u32, 720u32), (2580, 1080), (2560, 1440)] {
            let img = Image { width: w, height: h, bgra: vec![255; (w * h * 4) as usize] };
            assert_eq!(letters(&img, 0.25, 0.3, "LONMIK"), None);
        }
    }
}
