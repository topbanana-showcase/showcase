//! Footage decoding, and the red death banner.
//!
//! The death screen's red banner along the bottom of the screen ("RESPAWN
//! AVAILABLE IN" / "TEAM RESPAWNING IN") appears the moment you're
//! eliminated. After the round read, every frame of each round is checked
//! for it (only pixels, no OCR): each new banner is one death, a cross-check
//! of the deaths the kill feed and death screen gave.

use crate::session::{ChunkRef, Session};
use anyhow::{Context, Result, anyhow};
use std::path::{Path, PathBuf};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::core::{GUID, HSTRING, Interface};

/// Gaps shorter than this inside the banner (it blinks out for ~0.5 s as the
/// killer card slides in) don't end it.
const GAP_TOLERANCE_MS: i64 = 1_000;
/// A red flash shorter than this along the bottom is not the banner.
const MIN_BANNER_MS: i64 = 300;

/// Bump when the alignment rules change, so older reports are re-aligned.
/// (Deaths are no longer moved: kept for the reports' version field.)
pub const ALIGN_VERSION: u32 = 1;

/// Does this frame show the red death banner along the bottom? Checked on
/// two rows, avoiding the "Space Watch Replay" box on the left and the
/// countdown text in the middle. The scoreboard darkens it but keeps the hue,
/// so this goes by the colour's balance rather than its brightness.
/// `rgb(x, y)` reads a pixel.
#[cfg(test)]
pub fn has_death_banner(width: usize, height: usize, rgb: impl Fn(usize, usize) -> Option<(f32, f32, f32)>) -> bool {
    banner_fraction(width, height, rgb) >= 0.85
}

/// Share of the sampled bottom pixels that are banner red.
#[cfg(test)]
pub fn banner_fraction(width: usize, height: usize, rgb: impl Fn(usize, usize) -> Option<(f32, f32, f32)>) -> f32 {
    banner_fraction_in(&crate::layout::HudLayout::default(), width, height, rgb)
}

/// `banner_fraction` on a frame of the game's layout: the banner is HUD,
/// pinned along the bottom (places are of the 16:9 reference).
pub fn banner_fraction_in(layout: &crate::layout::HudLayout, width: usize, height: usize, rgb: impl Fn(usize, usize) -> Option<(f32, f32, f32)>) -> f32 {
    let g = crate::layout::Geometry::new(&crate::layout::for_frame(*layout, width as u32, height as u32), width as u32, height as u32);
    let at = |fx: f32, fy: f32| g.point([fx, fy], Some([0.5, 1.0]));
    let mut red = 0usize;
    let mut total = 0usize;
    for fy in [0.955f32, 0.975] {
        let y = ((height as f32 * at(0.5, fy)[1]) as usize).min(height.saturating_sub(1));
        for (a, b) in [(0.20f32, 0.31f32), (0.68, 0.96)] {
            let (x0, x1) = ((width as f32 * at(a, fy)[0]).max(0.0) as usize, ((width as f32 * at(b, fy)[0]) as usize).min(width));
            for x in (x0..x1).step_by(4) {
                let Some((r, g, b)) = rgb(x, y) else { continue };
                total += 1;
                if r > 60.0 && r > g * 2.2 && r > b * 1.7 {
                    red += 1;
                }
            }
        }
    }
    if total == 0 { 0.0 } else { red as f32 / total as f32 }
}

pub(crate) fn shows_banner(f: &FrameView) -> bool {
    let frac = banner_fraction_in(&f.layout, f.w, f.h, |x, y| f.rgb(x, y));
    if std::env::var("FR_ALIGN_DEBUG").is_ok() {
        eprintln!("F {frac:.2}");
    }
    frac >= 0.85
}

/// Where your own row can be on the TAB scoreboard (of the 16:9 reference):
/// your team is the first, and the full-width board and the one squeezed by
/// pinned contracts both have the row across these x.
const OWN_ROW_X: (f32, f32) = (0.25, 0.62);
const OWN_ROW_Y: (f32, f32) = (0.16, 0.42);
/// How high the row is (40 px of 1080), give or take: not a flash or the sky.
const OWN_ROW_H: std::ops::RangeInclusive<f32> = 0.030..=0.044;

/// Does this frame show the TAB scoreboard? By your own row, the one row
/// drawn white on it: a band of just its height, white right across. It is
/// there, or gone, from one frame to the next (the board doesn't fade).
pub fn shows_board(layout: &crate::layout::HudLayout, width: usize, height: usize, rgb: impl Fn(usize, usize) -> Option<(f32, f32, f32)>) -> bool {
    let g = crate::layout::Geometry::new(&crate::layout::for_frame(*layout, width as u32, height as u32), width as u32, height as u32);
    let at = |fx: f32, fy: f32| g.point([fx, fy], None);
    let (x0, x1) = ((width as f32 * at(OWN_ROW_X.0, 0.0)[0]) as usize, (width as f32 * at(OWN_ROW_X.1, 0.0)[0]) as usize);
    let (y0, y1) = ((height as f32 * at(0.0, OWN_ROW_Y.0)[1]) as usize, (height as f32 * at(0.0, OWN_ROW_Y.1)[1]) as usize);
    let unit = height as f32 * (at(0.0, 1.0)[1] - at(0.0, 0.0)[1]);
    let xs: Vec<usize> = (x0..x1).step_by(((x1.saturating_sub(x0)) / 60).max(1)).collect();
    // The row's own text is dark: a line through it is still three quarters
    // white (0.75-0.78 on 32 boards; bright walls and skies 0.60-0.63).
    let white = |y: usize| {
        let mut dark = 0;
        for &x in &xs {
            if !rgb(x, y).is_some_and(|(r, g, b)| r > 200.0 && g > 200.0 && b > 200.0) {
                dark += 1;
                if dark * 3 > xs.len() {
                    return false;
                }
            }
        }
        true
    };
    let mut from = None;
    for y in (y0..=y1).step_by(2) {
        match (white(y), from) {
            (true, None) => from = Some(y),
            (false, Some(a)) => {
                if OWN_ROW_H.contains(&((y - a) as f32 / unit)) {
                    return true;
                }
                from = None;
            }
            _ => {}
        }
    }
    false
}

/// One decoded NV12 frame, read pixel by pixel.
pub(crate) struct FrameView<'a> {
    /// Its time in the file.
    pub ms: i64,
    pub w: usize,
    pub h: usize,
    /// How the game drew it.
    pub layout: crate::layout::HudLayout,
    data: &'a [u8],
    pitch: usize,
    uv: usize,
    /// The decoder on the processor marks it as damaged (the video card isn't asked).
    pub damaged: bool,
}

/// A pixel's (r, g, b), before clamping.
#[inline(always)]
pub(crate) fn yuv_rgb(y: u8, u: u8, v: u8) -> (f32, f32, f32) {
    let (y, u, v) = (y as f32, u as f32 - 128.0, v as f32 - 128.0);
    (y + 1.402 * v, y - 0.344 * u - 0.714 * v, y + 1.772 * u)
}

/// A frame's pixels as the decoder gave them, to be looked at later: well
/// under half of what they are as BGRA.
pub(crate) struct Kept {
    ms: i64,
    w: usize,
    h: usize,
    layout: crate::layout::HudLayout,
    data: Vec<u8>,
    pitch: usize,
    uv: usize,
    damaged: bool,
}

impl Kept {
    pub fn view(&self) -> FrameView<'_> {
        FrameView { ms: self.ms, w: self.w, h: self.h, layout: self.layout, data: &self.data, pitch: self.pitch, uv: self.uv, damaged: self.damaged }
    }

    pub fn bytes(&self) -> usize {
        self.data.len()
    }
}

impl FrameView<'_> {
    pub fn keep(&self) -> Kept {
        Kept { ms: self.ms, w: self.w, h: self.h, layout: self.layout, data: self.data.to_vec(), pitch: self.pitch, uv: self.uv, damaged: self.damaged }
    }

    pub fn rgb(&self, x: usize, y: usize) -> Option<(f32, f32, f32)> {
        self.yuv(x, y).map(|(y, u, v)| yuv_rgb(y, u, v))
    }

    /// `rgb` and `yuv` of a pixel in a corner of the HUD, by where it is on a flat one
    /// (a slanted one is drawn elsewhere, see `layout`).
    pub fn corner_rgb(&self, x: usize, y: usize) -> Option<(f32, f32, f32)> {
        self.rgb(x, self.layout.drawn_row(x, y, self.w, self.h))
    }

    pub fn corner_yuv(&self, x: usize, y: usize) -> Option<(u8, u8, u8)> {
        self.yuv(x, self.layout.drawn_row(x, y, self.w, self.h))
    }

    /// The pixel as the file has it: brightness and the two colour values.
    pub fn yuv(&self, x: usize, y: usize) -> Option<(u8, u8, u8)> {
        let o = self.uv + (y / 2) * self.pitch + (x / 2) * 2;
        Some((*self.data.get(y * self.pitch + x)?, *self.data.get(o)?, *self.data.get(o + 1)?))
    }

    /// How light a pixel is, no colour.
    pub fn light(&self, x: usize, y: usize) -> Option<u8> {
        self.data.get(y * self.pitch + x).copied()
    }

    /// The whole frame as BGRA (for saving a still).
    pub fn to_bgra(&self) -> Vec<u8> {
        use crate::four;
        let mut out = vec![255u8; self.w * self.h * 4];
        let none = four::four([0.0; 4]);
        // What the colour adds to a pixel's brightness and what it takes away,
        // for blue, green and red (`yuv_rgb`, step by step).
        let mut tint = vec![(none, none); self.w.div_ceil(2)];
        for (y, row) in out.chunks_exact_mut(self.w * 4).enumerate() {
            let (l, c) = (y * self.pitch, self.uv + (y / 2) * self.pitch);
            // A row the frame doesn't hold stays black.
            let (luma, chroma) = (self.data.get(l..l + self.w), self.data.get(c..c + self.w.next_multiple_of(2)));
            let (Some(luma), Some(chroma)) = (luma, chroma) else {
                row.chunks_exact_mut(4).for_each(|p| p[..3].fill(0));
                continue;
            };
            // Two pixels side by side share their colour, and two rows do.
            if y % 2 == 0 {
                for (t, uv) in tint.iter_mut().zip(chroma.chunks_exact(2)) {
                    let (u, v) = (uv[0] as f32 - 128.0, uv[1] as f32 - 128.0);
                    *t = (four::four([1.772 * u, -0.344 * u, 1.402 * v, 0.0]), four::four([0.0, 0.714 * v, 0.0, 0.0]));
                }
            }
            for ((px, ys), t) in row.chunks_mut(16).zip(luma.chunks(4)).zip(tint.chunks(2)) {
                let mut v = [none; 4];
                for (i, &yy) in ys.iter().enumerate() {
                    v[i] = four::tinted(yy as f32, t[i / 2].0, t[i / 2].1);
                }
                px.copy_from_slice(&four::bytes(v)[..px.len()]);
            }
        }
        out
    }
}

/// A decoded footage file, read frame by frame in the decoder's own NV12
/// (no colour conversion: only a few pixels per frame are looked at).
pub(crate) struct Reader {
    r: RefCell<IMFSourceReader>,
    path: PathBuf,
    /// The video card, when it decodes.
    card: RefCell<Option<Card>>,
    /// Frames decoded and not given yet, oldest first.
    coming: RefCell<VecDeque<Coming>>,
    pub w: usize,
    pub h: usize,
    layout: crate::layout::HudLayout,
    turns: Vec<Turn>,
    /// Bytes per row of the luma plane.
    pitch: Cell<usize>,
    /// The last two frames given since the last seek (ms into the file).
    given: Cell<(Option<i64>, Option<i64>)>,
    /// A read of it went wrong since last asked (`broke`).
    broke: Cell<bool>,
    /// How many frames the video card is asked for ahead.
    ahead: usize,
    watch: RefCell<Option<Watch>>,
}

/// What the frames read for something else showed of the death banner, so
/// the footage needn't be decoded again for it.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BannerNotes {
    /// Stretches of footage with every frame looked at (absolute ms).
    pub looked: Vec<(i64, i64)>,
    /// The frames that showed the banner.
    pub shown: Vec<i64>,
    /// Your cashout's bar in the money list: from, to, and whether it was red
    /// (`crate::objectives::own_bar`).
    #[serde(default)]
    pub bar: Vec<(i64, i64, bool)>,
    /// The health bars, bottom left (`crate::hp`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hp: Vec<crate::hp::Seen>,
    /// Every team's bar in the money list (`crate::cashbars`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub list: Vec<crate::cashbars::Same>,
    /// When the kill feed's sharp picture lay dark under a menu
    /// (`crate::feedpics::dimmed`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dimmed: Vec<i64>,
    /// You held the key at another team's cashout (`crate::ownsteal`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holds: Vec<crate::ownsteal::Hold>,
}

pub type SharedNotes = std::sync::Arc<std::sync::Mutex<BannerNotes>>;

/// Stretches of footage a read wanted and got no picture of (absolute ms):
/// the file is gone, won't open, or is broken there.
pub type Unread = std::sync::Mutex<Vec<(i64, i64)>>;

pub(crate) fn add_unread(unread: &Unread, from: i64, to: i64) {
    if let Ok(mut u) = unread.lock() {
        u.push((from, to));
    }
}

/// What the watch saw on the frames that went by, in their order
/// (`BannerNotes::add`): files read side by side are noted one after the other.
pub(crate) enum Saw {
    /// A frame, with the start of the stretch when it is a new one's first,
    /// and whether it showed the banner.
    Frame { from: Option<i64>, t: i64, shown: bool },
    /// The file ended.
    End(i64),
    Bar(i64, bool),
    Health(i64, crate::hp::Look),
    List(i64, crate::cashbars::Look),
    /// How far the ring at "E STEAL" was.
    Ring(i64, u8),
}

impl BannerNotes {
    pub(crate) fn add(&mut self, saw: Saw) {
        match saw {
            Saw::Frame { from, t, shown } => {
                if let Some(from) = from {
                    self.looked.push((from, t));
                }
                if let Some(l) = self.looked.last_mut() {
                    l.1 = l.1.max(t);
                }
                if shown {
                    self.shown.push(t);
                }
            }
            Saw::End(t) => {
                if let Some(l) = self.looked.last_mut() {
                    l.1 = l.1.max(t);
                }
            }
            Saw::Bar(t, red) => match self.bar.last_mut() {
                Some(l) if l.2 == red && (0..=2 * BAR_EVERY_MS + 50).contains(&(t - l.1)) => l.1 = t,
                _ => self.bar.push((t, t, red)),
            },
            Saw::Health(t, l) => crate::hp::note(&mut self.hp, t, &l),
            Saw::List(t, l) => crate::cashbars::note(&mut self.list, t, &l),
            Saw::Ring(t, full) => crate::ownsteal::note(&mut self.holds, t, full),
        }
    }

    /// The stretches of a file in [from, to] that weren't looked at.
    fn missing(&self, c: &ChunkRef, from: i64, to: i64) -> Vec<(i64, i64)> {
        // A step back in the footage starts a new stretch over the last one.
        let mut looked = self.looked.clone();
        looked.sort();
        let (mut at, end) = (from.max(c.start_ms), to.min(c.end_ms));
        let mut out = Vec::new();
        for (x, y) in looked {
            if x > at && at < end {
                out.push((at, x.min(end)));
            }
            at = at.max(y);
        }
        if at < end {
            out.push((at, end));
        }
        out
    }
}

/// The watch a reader keeps for the banner (`Reader::watch_banner`).
struct Watch {
    start_ms: i64,
    end_ms: i64,
    /// The frames come one after the other, with no seek since the last.
    going: Cell<bool>,
    /// When the bars in the money list were last looked at.
    bar_ms: Cell<i64>,
    /// And the health bars.
    hp_ms: Cell<i64>,
    /// And the ring you steal with.
    ring_ms: Cell<i64>,
    /// What it saw since last asked (`Reader::saw`).
    saw: RefCell<Vec<Saw>>,
    boards: RefCell<Boards<Kept>>,
}

/// A board up this long is on the sharp pictures of that moment too. One
/// taken just before it opened covers its headings, and the board isn't known
/// (Bernal 2026-12-22, 35:30).
const BOARD_SETTLED_MS: i64 = 100;

/// The TAB scoreboards that went by: one can be up and gone between two of
/// the frames read, a second apart (Seoul 2026-12-22, 10:54, up for 0.4 s).
struct Boards<P> {
    /// The board up now: since when, and its last frame so far (None once
    /// one of its frames was read).
    up: Option<(i64, Option<(i64, P)>)>,
    /// The last frame of each that went by unread.
    missed: Vec<(i64, P)>,
}

impl<P> Boards<P> {
    fn new() -> Self {
        Self { up: None, missed: Vec::new() }
    }

    /// A frame goes by; `board`: it shows one, and its picture.
    fn frame(&mut self, ms: i64, board: bool, picture: impl FnOnce() -> P) {
        match &mut self.up {
            _ if !board => self.gone(),
            None => self.up = Some((ms, Some((ms, picture())))),
            Some((_, Some(last))) => *last = (ms, picture()),
            Some((_, None)) => {}
        }
    }

    /// The last frame that went by was read.
    fn read(&mut self) {
        if let Some((since, last)) = &mut self.up {
            if last.as_ref().is_some_and(|(ms, _)| ms - *since >= BOARD_SETTLED_MS) {
                *last = None;
            }
        }
    }

    fn gone(&mut self) {
        self.missed.extend(self.up.take().and_then(|(_, last)| last));
    }
}

/// The bars in the money list are looked at this often: one turns red for a
/// third of a second, once a second, while the cashout is being stolen.
const BAR_EVERY_MS: i64 = crate::cashbars::EVERY_MS;

impl Watch {
    fn bar(&self, f: &FrameView) {
        if (0..BAR_EVERY_MS).contains(&(f.ms - self.bar_ms.get())) {
            return;
        }
        self.bar_ms.set(f.ms);
        self.saw.borrow_mut().push(Saw::List(self.start_ms + f.ms, crate::cashbars::look(f)));
        let Some(red) = crate::objectives::own_bar(&f.layout, f.w, f.h, |x, y| f.corner_rgb(x, y)) else { return };
        self.saw.borrow_mut().push(Saw::Bar(self.start_ms + f.ms, red));
    }

    /// Down, the bars are a teammate's: not looked at.
    fn health(&self, f: &FrameView, down: bool) {
        if (0..crate::hp::EVERY_MS - 5).contains(&(f.ms - self.hp_ms.get())) {
            return;
        }
        self.hp_ms.set(f.ms);
        let seen = (!down).then(|| crate::hp::look(&f.layout, f.w, f.h, &|x, y| f.corner_rgb(x, y))).flatten();
        self.saw.borrow_mut().extend(seen.map(|l| Saw::Health(self.start_ms + f.ms, l)));
    }

    /// Down, it would be a teammate's screen.
    fn ring(&self, f: &FrameView, down: bool) {
        if (0..crate::ownsteal::EVERY_MS - 5).contains(&(f.ms - self.ring_ms.get())) {
            return;
        }
        self.ring_ms.set(f.ms);
        let full = (!down).then(|| crate::ownsteal::look(&f.layout, f.w, f.h, |x, y| f.light(x, y))).flatten();
        self.saw.borrow_mut().extend(full.map(|l| Saw::Ring(self.start_ms + f.ms, l)));
    }

    fn frame(&self, ms: i64, shown: bool) {
        let t = self.start_ms + ms;
        // The file's first frame may be a few ms in.
        let from = (!self.going.replace(true)).then(|| if ms <= 50 { self.start_ms.min(t) } else { t });
        self.saw.borrow_mut().push(Saw::Frame { from, t, shown });
    }

    fn file_ended(&self) {
        self.boards.borrow_mut().gone();
        if self.going.get() {
            self.saw.borrow_mut().push(Saw::End(self.end_ms));
        }
    }
}

const STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

fn mf_start() -> Result<()> {
    use std::sync::OnceLock;
    static STARTED: OnceLock<bool> = OnceLock::new();
    let ok = *STARTED.get_or_init(|| unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).is_ok()
    });
    if ok { Ok(()) } else { Err(anyhow!("Media Foundation unavailable")) }
}

/// Opens footage files for one read. It holds the video card while it lives
/// (never in a static or thread-local: a card let go as its thread or the
/// program is being torn down takes the program with it).
pub(crate) struct Decoder {
    /// None: the processor decodes.
    gpu: Option<(IMFDXGIDeviceManager, ID3D11Device)>,
    /// How the game drew the footage's frames.
    layout: crate::layout::HudLayout,
    /// The files of a game whose HUD's slant was changed in the middle of it.
    turns: Vec<(String, Vec<Turn>)>,
}

/// The HUD is slanted, or not, from here on (ms into the file).
type Turn = (i64, bool);

/// The layout of a frame `ms` into a file.
fn layout_at(l: crate::layout::HudLayout, turns: &[Turn], ms: i64) -> crate::layout::HudLayout {
    let slant = turns.iter().rev().find(|t| t.0 <= ms).or(turns.first()).map(|t| t.1).or(l.slant);
    crate::layout::HudLayout { slant, ..l }
}

/// A frame on its way: its time in the file and its pixels (None: an empty
/// sample), the end of the file, or what went wrong.
type Coming = Result<Option<(i64, Option<Pixels>)>>;

/// A decoded frame's NV12 pixels: in memory, or being copied there from the
/// video card.
enum Pixels {
    /// And whether the decoder says the picture is damaged.
    Memory(IMFMediaBuffer, bool),
    Copying(ID3D11Texture2D),
}

/// How many frames the video card is asked for ahead of the one given. It
/// works on several at once, but each takes a few milliseconds to come
/// back: asked for one by one, most of a read was waiting for them.
/// They wait in memory, 3 MB each at 1080p: 22 MB at most with the one given.
const CARD_AHEAD: usize = 6;

/// The video card's side of a reader.
struct Card {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    /// Textures the processor can read, to use again.
    spare: Vec<ID3D11Texture2D>,
}

impl Card {
    fn new(device: &ID3D11Device) -> Result<Self> {
        Ok(Self { device: device.clone(), context: unsafe { device.GetImmediateContext()? }, spare: Vec::new() })
    }

    /// Starts copying a decoded frame to where the processor can read it.
    fn fetch(&mut self, sample: &IMFSample) -> Result<ID3D11Texture2D> {
        unsafe {
            let buf: IMFDXGIBuffer = sample.GetBufferByIndex(0)?.cast()?;
            let mut tex: Option<ID3D11Texture2D> = None;
            buf.GetResource(&ID3D11Texture2D::IID, &mut tex as *mut _ as *mut _)?;
            let tex = tex.ok_or_else(|| anyhow!("no texture"))?;
            let to = match self.spare.pop() {
                Some(t) => t,
                None => {
                    let mut d = D3D11_TEXTURE2D_DESC::default();
                    tex.GetDesc(&mut d);
                    let d = D3D11_TEXTURE2D_DESC {
                        MipLevels: 1,
                        ArraySize: 1,
                        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                        Usage: D3D11_USAGE_STAGING,
                        BindFlags: 0,
                        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                        MiscFlags: 0,
                        ..d
                    };
                    let mut t = None;
                    self.device.CreateTexture2D(&d, None, Some(&mut t))?;
                    t.ok_or_else(|| anyhow!("no texture"))?
                }
            };
            self.context.CopySubresourceRegion(&to, 0, 0, 0, 0, &tex, buf.GetSubresourceIndex()?, None);
            self.context.Flush();
            Ok(to)
        }
    }
}

impl Decoder {
    /// The video card's own video part does the work where there is one,
    /// leaving the processor (and the card's 3D part) nearly free.
    pub fn new() -> Self {
        let gpu = mf_start().and_then(|_| Self::video_card()).inspect_err(|e| log::info!("video decoding on the processor: {e:#}")).ok();
        Self { gpu, layout: crate::layout::current(), turns: Vec::new() }
    }

    /// Without the video card: whether a file plays at all is judged by
    /// Windows' own decoder, not by the card that made it.
    pub fn on_processor() -> Self {
        Self { gpu: None, layout: crate::layout::HudLayout::default(), turns: Vec::new() }
    }

    /// The video card does the work.
    pub fn on_card(&self) -> bool {
        self.gpu.is_some()
    }

    /// For the footage of one game: its frames are laid out as it was then.
    pub fn of(s: &Session) -> Self {
        let turns = |c: &ChunkRef| (c.file.clone(), s.drawn.iter().map(|d| (d.from_ms - c.start_ms, d.slant)).collect());
        let turns = if s.drawn.len() > 1 { s.chunks.iter().map(turns).collect() } else { Vec::new() };
        Self { layout: s.hud_layout(), turns, ..Self::new() }
    }

    pub fn open(&self, path: &Path) -> Result<Reader> {
        self.open_for(path, false)
    }

    /// For single frames far apart, each after a seek: the decoder hands one
    /// over as soon as it has it, and none is decoded ahead.
    pub fn open_single(&self, path: &Path) -> Result<Reader> {
        self.open_for(path, true)
    }

    fn turns_in(&self, path: &Path) -> Vec<Turn> {
        self.turns.iter().find(|t| path.ends_with(&t.0)).map(|t| t.1.clone()).unwrap_or_default()
    }

    fn open_for(&self, path: &Path, single: bool) -> Result<Reader> {
        mf_start()?;
        let turns = || self.turns_in(path);
        if self.gpu.is_some() {
            match Reader::open(path, self.gpu.as_ref(), (self.layout, turns()), single) {
                Ok(r) => return Ok(r),
                Err(e) => log::info!("video decoding on the processor: {e:#}"),
            }
        }
        Reader::open(path, None, (self.layout, turns()), single)
    }

    fn video_card() -> Result<(IMFDXGIDeviceManager, ID3D11Device)> {
        if std::env::var_os("FR_NO_GPU_DECODE").is_some() {
            anyhow::bail!("switched off");
        }
        crate::clip::video_card()
    }
}

/// How long a row of the decoder's frames is in memory, for a picture `w` wide.
fn row_length(t: &IMFMediaType, w: usize) -> usize {
    let wide = || unsafe { t.GetUINT64(&MF_MT_FRAME_SIZE) }.map_or(0, |s| crate::clip::halves(s).0 as usize);
    unsafe { t.GetUINT32(&MF_MT_DEFAULT_STRIDE) }.map_or_else(|_| wide(), |s| (s as i32).unsigned_abs() as usize).max(w)
}

impl Reader {
    fn open(path: &Path, gpu: Option<&(IMFDXGIDeviceManager, ID3D11Device)>, (layout, turns): (crate::layout::HudLayout, Vec<Turn>), single: bool) -> Result<Self> {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 1)?;
            let attrs = attrs.ok_or_else(|| anyhow!("no attributes"))?;
            if let Some((manager, _)) = gpu {
                attrs.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, manager)?;
            }
            if single {
                attrs.SetUINT32(&MF_LOW_LATENCY, 1)?;
            }
            let r = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), &attrs).with_context(|| format!("open {}", path.display()))?;
            r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            r.SetStreamSelection(STREAM, true)?;
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            r.SetCurrentMediaType(STREAM, None, &t)?;
            let cur = r.GetCurrentMediaType(STREAM)?;
            let buffer = crate::clip::halves(cur.GetUINT64(&MF_MT_FRAME_SIZE)?);
            // A shrunk game's 1280x720 comes in the corner of a 1920x1088
            // buffer: the picture is as large as the file says, not that.
            let (w, h) = r.GetNativeMediaType(STREAM, 0).map_err(Into::into).and_then(|t| crate::clip::picture_size(path, &t)).unwrap_or(buffer);
            let (w, h) = (w.min(buffer.0) as usize, h.min(buffer.1) as usize);
            let pitch = row_length(&cur, w);
            let card = gpu.map(|(_, device)| Card::new(device)).transpose()?;
            Ok(Self { r: RefCell::new(r), path: path.to_path_buf(), card: RefCell::new(card), coming: RefCell::default(), w, h, layout, turns, pitch: Cell::new(pitch), given: Cell::new((None, None)), broke: Cell::new(false), ahead: if single { 0 } else { CARD_AHEAD }, watch: RefCell::new(None) })
        }
    }

    /// Whether the video failed (not just ended) since this was last asked.
    pub fn broke(&self) -> bool {
        self.broke.replace(false)
    }

    pub fn seek(&self, pos_ms: i64) -> Result<()> {
        self.coming.borrow_mut().clear();
        unsafe {
            let v = PROPVARIANT::from(pos_ms.max(0) * 10_000);
            self.r.borrow().SetCurrentPosition(&GUID::zeroed(), &v)?;
        }
        self.given.set((None, None));
        if let Some(w) = self.watch.borrow().as_ref() {
            w.going.set(false);
            w.boards.borrow_mut().gone();
        }
        Ok(())
    }

    /// The video card gave up partway (its driver restarted): the processor
    /// carries on after the last frame given.
    fn carry_on_without_gpu(&self) -> Result<()> {
        let soft = Self::open(&self.path, None, (self.layout, self.turns.clone()), self.ahead == 0)?;
        let given = self.given.get();
        if let Some(last) = given.1 {
            soft.seek(last)?;
            while let Some((t, _)) = soft.next_with(|_| ())? {
                if t >= last {
                    break;
                }
            }
        }
        self.coming.borrow_mut().clear();
        *self.card.borrow_mut() = None;
        self.pitch.set(soft.pitch.get());
        *self.r.borrow_mut() = soft.r.into_inner();
        Ok(())
    }

    /// Next frame: (time in the file in ms, banner shown), or None at the end.
    fn next(&self) -> Result<Option<(i64, bool)>> {
        self.next_with(shows_banner).map(|o| o.map(|(t, v)| (t, v.unwrap_or(false))))
    }

    /// The frame last given was read: a board on it is no missed one.
    pub fn board_read(&self) {
        if let Some(w) = self.watch.borrow().as_ref() {
            w.boards.borrow_mut().read();
        }
    }

    /// The TAB scoreboards that came and went unread since this was last
    /// asked (while watched, `watch_banner`): a frame of each, by its time.
    pub fn boards_missed(&self) -> Vec<(i64, Kept)> {
        self.watch.borrow().as_ref().map(|w| std::mem::take(&mut w.boards.borrow_mut().missed)).unwrap_or_default()
    }

    /// From here on, every frame read is checked for the death banner and
    /// the TAB scoreboard. The file is the footage `chunk`.
    pub fn watch_banner(&self, chunk: &ChunkRef) {
        *self.watch.borrow_mut() = Some(Watch { start_ms: chunk.start_ms, end_ms: chunk.end_ms, going: Cell::new(false), bar_ms: Cell::new(i64::MIN / 2), hp_ms: Cell::new(i64::MIN / 2), ring_ms: Cell::new(i64::MIN / 2), saw: RefCell::default(), boards: RefCell::new(Boards::new()) });
    }

    /// What the watch saw since this was last asked.
    pub fn saw(&self) -> Vec<Saw> {
        self.watch.borrow().as_ref().map(|w| w.saw.take()).unwrap_or_default()
    }

    /// Reads on up to and past `ms`, for the watch on the banner alone.
    pub fn watch_on_to(&self, ms: i64) {
        while self.given.get().1.is_some_and(|t| t <= ms) {
            if !matches!(self.next_with(|_| ()), Ok(Some(_))) {
                break;
            }
        }
    }

    /// Decodes one frame more.
    fn decode(&self) -> Coming {
        let (mut flags, mut ts, mut sample) = (0u32, 0i64, None::<IMFSample>);
        unsafe { self.r.borrow().ReadSample(STREAM, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample))? };
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            return Ok(None);
        }
        // The processor's decoder says only with its first frame how long its
        // rows are: a picture 2580 wide comes in rows of 2592.
        if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
            let now = unsafe { self.r.borrow().GetCurrentMediaType(STREAM)? };
            self.pitch.set(row_length(&now, self.w));
        }
        let pixels = match (sample, self.card.borrow_mut().as_mut()) {
            (None, _) => None,
            (Some(s), Some(card)) => Some(Pixels::Copying(card.fetch(&s)?)),
            (Some(s), None) => Some(unsafe { Pixels::Memory(s.ConvertToContiguousBuffer()?, s.GetUINT32(&MFSampleExtension_FrameCorruption).is_ok_and(|c| c != 0)) }),
        };
        Ok(Some((ts / 10_000, pixels)))
    }

    /// The next frame in order. The processor's decoder works ahead by
    /// itself; the video card is asked to.
    fn take(&self) -> Coming {
        let ahead = if self.card.borrow().is_some() { self.ahead } else { 0 };
        while self.coming.borrow().len() <= ahead && !self.coming.borrow().back().is_some_and(|c| !matches!(c, Ok(Some(_)))) {
            let next = self.decode();
            self.coming.borrow_mut().push_back(next);
        }
        let next = self.coming.borrow_mut().pop_front();
        next.unwrap_or(Ok(None))
    }

    /// Next frame: (time in the file in ms, what `look` made of it; None for
    /// an empty sample), or None at the end of the file.
    pub fn next_with<R>(&self, look: impl FnOnce(&FrameView) -> R) -> Result<Option<(i64, Option<R>)>> {
        let mut look = Some(look);
        loop {
            let given = self.take().and_then(|f| match f {
                None => Ok(None),
                Some((ms, None)) => Ok(Some((ms, false, None))),
                Some((ms, Some(p))) => self.open_pixels(ms, p, &mut look).map(|(shown, r)| Some((ms, shown, Some(r)))),
            });
            match given {
                Ok(Some((ms, shown, r))) => {
                    self.given.set((self.given.get().1, Some(ms)));
                    if let Some(w) = self.watch.borrow().as_ref() {
                        w.frame(ms, shown);
                    }
                    return Ok(Some((ms, r)));
                }
                Ok(None) => {
                    if let Some(w) = self.watch.borrow().as_ref() {
                        w.file_ended();
                    }
                    return Ok(None);
                }
                Err(e) if self.card.borrow().is_some() && look.is_some() => {
                    log::warn!("video decoding goes on on the processor: {e:#}");
                    self.carry_on_without_gpu()?;
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Whether the frame shows the banner (when it's watched for), and what
    /// `look` makes of it. An error comes before `look` is used.
    fn open_pixels<R, L: FnOnce(&FrameView) -> R>(&self, ms: i64, pixels: Pixels, look: &mut Option<L>) -> Result<(bool, R)> {
        let mut see = |data: &[u8], pitch: usize, damaged: bool| {
            // The chroma plane follows the luma plane, whose height may be
            // padded (1080 -> 1088): work it out from the buffer's size.
            let rows = (data.len() * 2 / 3) / pitch;
            let view = FrameView { ms, w: self.w, h: self.h, layout: layout_at(self.layout, &self.turns, ms), data, pitch, uv: rows.max(self.h) * pitch, damaged };
            let shown = self.watch.borrow().as_ref().is_some_and(|w| {
                w.bar(&view);
                let board = shows_board(&view.layout, view.w, view.h, |x, y| view.rgb(x, y));
                w.boards.borrow_mut().frame(ms, board, || view.keep());
                let down = shows_banner(&view);
                w.health(&view, down);
                w.ring(&view, down);
                down
            });
            look.take().map(|l| (shown, l(&view))).ok_or_else(|| anyhow!("looked already"))
        };
        unsafe {
            match pixels {
                Pixels::Memory(buf, damaged) => {
                    let (mut ptr, mut len) = (std::ptr::null_mut(), 0u32);
                    buf.Lock(&mut ptr, None, Some(&mut len))?;
                    let r = see(std::slice::from_raw_parts(ptr, len as usize), self.pitch.get(), damaged);
                    let _ = buf.Unlock();
                    r
                }
                Pixels::Copying(tex) => {
                    let mut card = self.card.borrow_mut();
                    let card = card.as_mut().ok_or_else(|| anyhow!("no video card"))?;
                    let (mut d, mut m) = (D3D11_TEXTURE2D_DESC::default(), D3D11_MAPPED_SUBRESOURCE::default());
                    tex.GetDesc(&mut d);
                    // Waits for the copy, if it isn't there yet.
                    card.context.Map(&tex, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
                    let pitch = m.RowPitch as usize;
                    let r = see(std::slice::from_raw_parts(m.pData as *const u8, pitch * d.Height as usize * 3 / 2), pitch, false);
                    card.context.Unmap(&tex, 0);
                    card.spare.push(tex);
                    r
                }
            }
        }
    }
}

/// Keyframes are this far apart in our recordings: a frame further ahead
/// than this is quicker reached by a seek.
pub(crate) const KEYFRAME_MS: i64 = 2_000;

/// What `look` makes of the first frame at or after `rel_ms` in this file.
/// Just ahead of the last frame given, it is read on to: a seek decodes from
/// the keyframe before again, and drops what the decoder had ready.
pub(crate) fn frame_at<R>(r: &Reader, rel_ms: i64, look: impl Fn(&FrameView) -> R) -> Option<R> {
    // The frame that passes the target, if it was the last one given.
    let passes = |ts: i64| ts + 20 >= rel_ms;
    let (before, last) = r.given.get();
    let ahead = last.is_some_and(|l| rel_ms - l <= KEYFRAME_MS) && !before.is_some_and(passes) && (before.is_some() || !last.is_some_and(passes));
    let failed = |_| r.broke.set(true);
    if !ahead {
        r.seek(rel_ms - 50).map_err(failed).ok()?;
    }
    if !(ahead && last.is_some_and(passes)) {
        for _ in 0..400 {
            match r.next_with(|_| ()).map_err(failed) {
                Ok(Some((ts, _))) if !passes(ts) => continue,
                Ok(Some(_)) => break,
                _ => return None,
            }
        }
    }
    // The frame just passed the target; read the next one with `look`.
    match r.next_with(&look).map_err(failed) {
        Ok(Some((_, v))) => v,
        _ => None,
    }
}

/// A frame as BGRA with its size, for tools and tests.
pub struct Still {
    pub w: usize,
    pub h: usize,
    pub bgra: Vec<u8>,
}

/// The frames at these times (ms into the file); a time past the end is left out.
pub fn stills_at(path: &Path, rel_ms: &[i64]) -> Result<Vec<(i64, Still)>> {
    let decoder = Decoder::new();
    let r = decoder.open(path)?;
    Ok(rel_ms.iter().filter_map(|&t| frame_at(&r, t, |f| Still { w: f.w, h: f.h, bgra: f.to_bgra() }).map(|s| (t, s))).collect())
}

/// The frames at these times (ms into the file, in order), one at a time.
pub fn each_still_at(s: &Session, path: &Path, rel_ms: &[i64], mut f: impl FnMut(usize, Still)) -> Result<()> {
    let decoder = Decoder::of(s);
    let r = decoder.open(path)?;
    for (i, &t) in rel_ms.iter().enumerate() {
        if let Some(still) = frame_at(&r, t, |f| Still { w: f.w, h: f.h, bgra: f.to_bgra() }) {
            f(i, still);
        }
    }
    Ok(())
}

/// What `look` makes of the key frame at or before each of these times (ms into
/// the file, in order), which needs no other frame decoded: (its time, the
/// answer).
pub(crate) fn key_stills<R>(s: &Session, path: &Path, rel_ms: &[i64], look: impl Fn(Still) -> R) -> Result<Vec<(i64, R)>> {
    let decoder = Decoder::of(s);
    let r = decoder.open(path)?;
    let mut out: Vec<(i64, R)> = Vec::new();
    for &t in rel_ms {
        r.seek(t)?;
        if let Some((at, Some(v))) = r.next_with(|f| Still { w: f.w, h: f.h, bgra: f.to_bgra() })?
            && out.last().is_none_or(|l| l.0 < at)
        {
            out.push((at, look(v)));
        }
    }
    Ok(out)
}

/// About every `every_ms` through the file, in order: `f(ms into the file, frame)`.
/// Only the frames handed to `f` are converted (the rest are just decoded).
pub fn each_still(path: &Path, every_ms: i64, mut f: impl FnMut(i64, &Still)) -> Result<()> {
    let decoder = Decoder::new();
    let r = decoder.open(path)?;
    let (mut next, mut last) = (0i64, -1_000i64);
    loop {
        // Frames are ~16-33 ms apart: convert the one expected at or after `next`.
        let want = last + 40 >= next;
        let Some((ts, s)) = r.next_with(|v| want.then(|| Still { w: v.w, h: v.h, bgra: v.to_bgra() }))? else { break };
        last = ts;
        if let Some(Some(st)) = s {
            if ts >= next - 40 {
                f(ts, &st);
                next = ts + every_ms;
            }
        }
    }
    Ok(())
}

/// The health bars about every `every_ms` through a file (`crate::hp::scan`).
pub(crate) fn looks(layout: Option<crate::layout::HudLayout>, path: &Path, every_ms: i64) -> Result<Vec<(i64, bool, Option<crate::hp::Look>)>> {
    let mut decoder = Decoder::new();
    decoder.layout = layout.unwrap_or(decoder.layout);
    let r = decoder.open(path)?;
    let (mut out, last, spent) = (Vec::new(), Cell::new(i64::MIN / 2), Cell::new(std::time::Duration::ZERO));
    let see = |v: &FrameView| {
        (v.ms - last.get() >= every_ms).then(|| {
            last.set(v.ms);
            let banner = shows_banner(v);
            let t = std::time::Instant::now();
            let l = crate::hp::look(&v.layout, v.w, v.h, &|x, y| v.corner_rgb(x, y));
            spent.set(spent.get() + t.elapsed());
            (v.ms, banner, l)
        })
    };
    while let Some((_, seen)) = r.next_with(see)? {
        out.extend(seen.flatten());
    }
    log::debug!("health bars: {} looks in {:?}", out.len(), spent.get());
    Ok(out)
}

/// A file ending this long before its listed end was cut short (a whole one
/// ends within 50 ms of it).
const CUT_SHORT_MS: i64 = 2_000;

/// The banner over [from, to] (absolute ms), one entry per decoded frame:
/// every frame of the footage, read in order (only a few pixels each).
/// What couldn't be read goes to `unread`.
fn banner_series(decoder: &Decoder, chunks: &[(ChunkRef, PathBuf)], from: i64, to: i64, unread: &Unread, stop: &dyn Fn() -> bool) -> Result<Vec<(i64, bool)>> {
    let mut out = Vec::new();
    for (c, path) in chunks.iter().filter(|(c, _)| c.end_ms >= from && c.start_ms <= to) {
        let reader = match decoder.open(path) {
            Ok(r) => r,
            Err(e) => {
                log::warn!("death banner: {e:#}");
                add_unread(unread, c.start_ms, c.end_ms);
                continue;
            }
        };
        if from > c.start_ms && reader.seek(from - c.start_ms - 1_000).is_err() {
            add_unread(unread, c.start_ms, c.end_ms);
            continue;
        }
        let mut frames = 0u32;
        let mut last = c.start_ms;
        loop {
            frames += 1;
            if frames % 600 == 0 && stop() {
                anyhow::bail!("stopped: a game started");
            }
            let (rel, shown) = match reader.next() {
                Ok(Some(f)) => f,
                Ok(None) => {
                    // Its end, or where it was cut short.
                    if c.end_ms - last > CUT_SHORT_MS {
                        add_unread(unread, last, c.end_ms);
                    }
                    break;
                }
                Err(e) => {
                    log::warn!("death banner: {}: {e:#}", c.file);
                    add_unread(unread, last, c.end_ms);
                    break;
                }
            };
            let abs = c.start_ms + rel;
            last = abs;
            if abs > to {
                break;
            }
            if abs >= from {
                out.push((abs, shown));
            }
        }
    }
    out.sort_by_key(|f| f.0);
    out.dedup_by_key(|f| f.0);
    Ok(out)
}

/// The banner's spans (start, end) in a frame series: gaps shorter than
/// `GAP_TOLERANCE_MS` (the banner blinks out as the killer card slides in,
/// or a frame is dark) don't end one; a span shorter than `MIN_BANNER_MS` is
/// something else red.
pub fn banner_spans(series: &[(i64, bool)]) -> Vec<(i64, i64)> {
    let mut out: Vec<(i64, i64)> = Vec::new();
    for &(t, shown) in series {
        if !shown {
            continue;
        }
        match out.last_mut() {
            Some(l) if t - l.1 <= GAP_TOLERANCE_MS => l.1 = t,
            _ => out.push((t, t)),
        }
    }
    out.retain(|(a, b)| b - a >= MIN_BANNER_MS);
    out
}

/// The death banners seen in each round of a game (absolute ms), from a
/// little before its start to its end: from `notes` where the round read
/// looked, and from the footage where it didn't (a start or an end the read
/// moved). What couldn't be read goes to `unread`.
pub fn scan_banners(s: &Session, chunk_path: &dyn Fn(&str) -> PathBuf, notes: &BannerNotes, unread: &Unread, stop: &dyn Fn() -> bool) -> Result<Vec<(i64, i64)>> {
    let (chunks, gone): (Vec<_>, Vec<_>) = s.chunks.iter().map(|c| (c.clone(), chunk_path(&c.file))).partition(|(_, p)| p.exists());
    for (c, _) in &gone {
        add_unread(unread, c.start_ms, c.end_ms);
    }
    let mut out = Vec::new();
    let decoder = std::cell::LazyCell::new(|| Decoder::of(s));
    let mut again = 0;
    for m in &s.matches {
        let end = m.ended_ms.or(s.ended_ms).unwrap_or(m.started_ms);
        let (from, to) = (m.started_ms - 2_000, end + 2_000);
        let mut series: Vec<(i64, bool)> = notes.shown.iter().filter(|t| (from..=to).contains(*t)).map(|&t| (t, true)).collect();
        for chunk in &chunks {
            for (a, b) in notes.missing(&chunk.0, from, to) {
                series.extend(banner_series(&decoder, std::slice::from_ref(chunk), a, b, unread, stop)?);
                again += b - a;
            }
        }
        series.sort();
        series.dedup_by_key(|f| f.0);
        out.extend(banner_spans(&series));
    }
    if again > 0 {
        log::info!("death banners: {:.1} s of footage the rounds' read didn't look at", again as f32 / 1000.0);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(w: usize, h: usize, bottom: [u8; 3]) -> Vec<u8> {
        let mut v = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let o = (y * w + x) * 4;
                let c = if y as f32 > h as f32 * 0.93 { bottom } else { [90, 90, 90] };
                v[o..o + 3].copy_from_slice(&[c[2], c[1], c[0]]);
            }
        }
        v
    }

    /// A file in which the player changed the slant, and the one after it.
    #[test]
    fn frames_are_laid_out_as_the_hud_was_drawn_then() {
        use crate::layout::Drawn;
        let mut s = Session::new(0, "Ranger");
        s.chunks = vec![ChunkRef::new("a.mp4", 0, 60_000), ChunkRef::new("b.mp4", 60_000, 120_000)];
        s.layout = Some(crate::layout::HudLayout { slant: Some(true), ..Default::default() });
        let slanted = |s: &Session| {
            let d = Decoder::of(s);
            [("a.mp4", 0), ("a.mp4", 39_999), ("a.mp4", 40_000), ("b.mp4", 0)].map(|(f, ms)| layout_at(d.layout, &d.turns_in(Path::new("G:/x").join(f).as_path()), ms).slanted())
        };
        assert_eq!(slanted(&s), [true; 4]);
        s.drawn = vec![Drawn { slant: false, from_ms: 5_000, sure_ms: 6_000 }, Drawn { slant: true, from_ms: 40_000, sure_ms: 50_000 }];
        assert_eq!(slanted(&s), [false, false, true, true]);
    }

    /// Every colour a frame can hold, as wide as its rows and narrower, against
    /// one pixel at a time: not one value may change, or the reads do.
    #[test]
    fn a_frame_becomes_the_same_picture_as_pixel_by_pixel() {
        let pitch = 512;
        for (level, w) in (0..=255).step_by(5).flat_map(|l| [(l as u8, 512), (l as u8, 511)]) {
            // Neighbours differ in brightness, and share their colour.
            let mut data: Vec<u8> = (0..pitch * 512).map(|i| level.wrapping_add((i % 2 + i / pitch % 2 * 2) as u8)).collect();
            data.extend((0..256 * 256).flat_map(|i| [(i % 256) as u8, (i / 256) as u8]));
            // Two rows the frame says it has and doesn't hold.
            let f = FrameView { ms: 0, w, h: 514, layout: crate::layout::HudLayout::default(), data: &data, pitch, uv: pitch * 512, damaged: false };
            let got = f.to_bgra();
            for (i, p) in got.chunks_exact(4).enumerate() {
                let (r, g, b) = if i / w < 512 { f.rgb(i % w, i / w).unwrap() } else { (0.0, 0.0, 0.0) };
                assert_eq!(p, [b, g, r, 255.0].map(|v| v.clamp(0.0, 255.0) as u8), "{level} at {}, {}", i % w, i / w);
            }
        }
    }

    /// 2026-12-25: a 3440x1440 screen is recorded 2580 wide, and the processor's
    /// decoder pads its rows to 2592: read as 2580, each stood a little
    /// further to the side than the one above it.
    #[test]
    fn the_processor_decodes_any_width_upright() {
        let dir = std::env::temp_dir().join(format!("ft-width-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (w, h) in [(1920, 1080), (1728, 1080), (2580, 1080), (1366, 768), (854, 480)] {
            // Dark on the left, bright on the right; its colour changes there too.
            let mut px: Vec<u8> = (0..w * h).map(|i| if i % w < w / 2 { 40 } else { 200 }).collect();
            px.extend((0..w * h / 2).map(|i| if i % w < w / 2 { 100 } else { 150 }));
            let path = dir.join(format!("{w}.mp4"));
            crate::health::tests::write_picture(&path, w, h, &px, 1);
            let r = Decoder::on_processor().open(&path).unwrap();
            let off = frame_at(&r, 500, |f| {
                assert_eq!((f.w, f.h), (w, h));
                let wrong = |x: usize, y: usize| {
                    let (l, u, v) = f.yuv(x, y).unwrap();
                    let want = if x < w / 2 { (40, 100) } else { (200, 150) };
                    l.abs_diff(want.0) > 20 || u.abs_diff(want.1) > 12 || v.abs_diff(want.1) > 12
                };
                (0..h).step_by(7).flat_map(|y| [2, w / 4, w / 2 - 20, w / 2 + 20, w * 3 / 4, w - 3].map(|x| (x, y))).filter(|p| wrong(p.0, p.1)).count()
            });
            assert_eq!(off, Some(0), "{w}x{h}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn banner_detected_bright_and_dimmed() {
        let (w, h) = (320, 180);
        for (rgb, want) in [([220, 40, 60], true), ([95, 18, 28], true), ([90, 90, 90], false), ([230, 140, 40], false)] {
            let f = frame(w, h, rgb);
            let px = |x: usize, y: usize| f.get((y * w + x) * 4..(y * w + x) * 4 + 3).map(|p| (p[2] as f32, p[1] as f32, p[0] as f32));
            assert_eq!(has_death_banner(w, h, px), want, "{rgb:?}");
        }
    }

    fn footage(spans: &[(i64, i64)]) -> Vec<(ChunkRef, PathBuf)> {
        spans.iter().map(|&(a, b)| (ChunkRef::new(format!("{a}.mp4"), a, b), PathBuf::new())).collect()
    }

    /// The board of Seoul 2026-12-22 (round 1, 10:54): up in the video from
    /// 10:54.14 to 10:54.54, between the frames read at 10:53.52 and 10:54.53
    /// (the frame after it: 10:54.57).
    #[test]
    fn a_board_up_between_two_reads_is_not_missed() {
        let mut b = Boards::new();
        let mut watch = |from: i64, to: i64, up: std::ops::Range<i64>| {
            for ms in (from..to).step_by(33) {
                b.frame(ms, up.contains(&ms), || ms);
            }
            b.read();
            std::mem::take(&mut b.missed)
        };
        assert_eq!(watch(53_000, 53_550, 54_140..54_550), vec![]);
        let missed = watch(53_550, 54_580, 54_140..54_550);
        assert_eq!(missed.len(), 1, "{missed:?}");
        assert!((54_500..54_550).contains(&missed[0].0), "{missed:?}");
        // One still up at a read is read there, and isn't a missed one after.
        assert_eq!(watch(55_000, 56_000, 55_700..56_300), vec![]);
        assert_eq!(watch(56_000, 57_000, 55_700..56_300), vec![]);
        // One that had only just opened may not be known by that read.
        assert_eq!(watch(57_000, 58_000, 57_950..58_400), vec![]);
        assert_eq!(watch(58_000, 59_000, 57_950..58_400).len(), 1);
    }

    #[test]
    fn only_footage_not_looked_at_yet_is_searched_for_banners() {
        let chunks = footage(&[(0, 10_000), (10_050, 20_000)]);
        // The second file was read in two goes, one stepping back.
        let mut n = BannerNotes { looked: vec![(0, 10_000), (10_050, 15_000), (14_000, 20_000)], ..Default::default() };
        let missing = |n: &BannerNotes, from, to| chunks.iter().flat_map(|(c, _)| n.missing(c, from, to)).collect::<Vec<_>>();
        assert_eq!(missing(&n, 1_000, 18_000), []);
        // Some of it skipped, and the end not reached: just that.
        n.looked[1].1 = 13_000;
        n.looked[2].1 = 17_000;
        assert_eq!(missing(&n, 1_000, 18_000), [(13_000, 14_000), (17_000, 18_000)]);
        assert_eq!(missing(&n, 1_000, 12_000), []);
        assert_eq!(missing(&BannerNotes::default(), 1_000, 18_000), [(1_000, 10_000), (10_050, 18_000)]);
    }

    /// The video card and the processor must decode the same pixels. Needs a
    /// recording: FR_TEST_VIDEO=<file.mp4> cargo test -- --ignored same_pixels
    #[test]
    #[ignore]
    fn the_video_card_decodes_the_same_pixels() {
        let path = PathBuf::from(std::env::var("FR_TEST_VIDEO").unwrap());
        let (card, cpu) = (Decoder::new(), Decoder { gpu: None, layout: Default::default(), turns: Vec::new() });
        assert!(card.gpu.is_some(), "no video card");
        let (a, b) = (card.open(&path).unwrap(), cpu.open(&path).unwrap());
        let (mut frames, mut differ) = (0, 0);
        loop {
            let x = a.next_with(|f| f.to_bgra()).unwrap();
            let y = b.next_with(|f| f.to_bgra()).unwrap();
            assert_eq!(x.as_ref().map(|f| f.0), y.as_ref().map(|f| f.0));
            if x.is_none() {
                break;
            }
            frames += 1;
            differ += (x != y) as u32;
        }
        assert!(a.card.borrow().is_some() && b.card.borrow().is_none());
        println!("{frames} frames, {differ} differ");
        assert_eq!(differ, 0);
    }

    /// The card giving up partway: the processor goes on with the next frame.
    #[test]
    #[ignore]
    fn same_pixels_after_the_card_gives_up() {
        let path = PathBuf::from(std::env::var("FR_TEST_VIDEO").unwrap());
        let (card, cpu) = (Decoder::new(), Decoder { gpu: None, layout: Default::default(), turns: Vec::new() });
        let (a, b) = (card.open(&path).unwrap(), cpu.open(&path).unwrap());
        for n in 0..200 {
            if n == 75 {
                a.carry_on_without_gpu().unwrap();
            }
            assert!(a.next_with(|f| f.to_bgra()).unwrap() == b.next_with(|f| f.to_bgra()).unwrap(), "frame {n}");
        }
        assert!(a.card.borrow().is_none());
    }

    #[test]
    fn banner_spans_bridge_small_gaps_and_drop_flashes() {
        let mut s: Vec<(i64, bool)> = (0..100).map(|i| (i * 100, false)).collect();
        for f in s.iter_mut().filter(|f| f.0 >= 2_000 && f.0 < 4_000) {
            f.1 = true; // first death
        }
        for f in s.iter_mut().filter(|f| f.0 >= 6_500) {
            f.1 = f.0 != 7_000; // second death, one flicker
        }
        s[50].1 = true; // a red flash at 5.0 s, one frame
        assert_eq!(banner_spans(&s), vec![(2_000, 3_900), (6_500, 9_900)]);
    }
}
