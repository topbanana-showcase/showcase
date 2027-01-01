//! Saves a game the way the player picked once it has been read: the picture
//! is encoded again on the video card with fewer bits, and smaller if they
//! picked that; the sound is copied as it is, and every frame keeps its time.
//! The files of a game take the originals' places together, or none does, once
//! each has been checked against its original, frame by frame. A file stays as
//! it was recorded while one of its games is new, kept or not read yet, or a
//! saved highlight or one of a game's best moments plays in it (`Stay`): a game
//! can be of two sizes.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use anyhow::{Context, Result, bail, ensure};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::Interface;

use windows::Win32::Graphics::Direct3D11::*;

use crate::clip::{ALL, AUDIO, VIDEO, attributes, gpu, halves, open, picture_size, read, shown};
use crate::scale::{Scaler, device, texture};
use crate::session::{ChunkRef, Session};
use crate::settings::{EncodePreset, Shrink, widening};
use crate::store::{BUFFER_MS, Store};

/// How a read game is saved. The bits are for a 16:9 picture that many lines
/// high at `fps` frames a second; other files get them by their pixels, and half
/// as many again for twice the frames.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Target {
    /// The picture's height; a lower one is never blown up. None: it keeps its
    /// size, and the bits are for 1080 lines.
    pub lines: Option<u32>,
    pub fps: f64,
    /// Bits a second as H.264.
    pub bits: u32,
    /// As AV1 with this many instead, where the video card makes it.
    pub av1: Option<u32>,
}

impl Shrink {
    /// The owner picked the bits of both by eye.
    pub fn target(self) -> Option<Target> {
        let better = Target { lines: None, fps: 30.0, bits: 8_000_000, av1: None };
        match self {
            Shrink::Off => None,
            Shrink::Better => Some(better),
            Shrink::Smaller => Some(Target { av1: Some(5_000_000), ..better }),
        }
    }
}

impl Target {
    /// The files of this kind.
    pub fn of(p: EncodePreset) -> Self {
        Self { lines: Some(p.height), fps: p.fps as f64, bits: p.bitrate, av1: None }
    }

    /// The size a picture is saved at.
    fn size(&self, w: u32, h: u32) -> (u32, u32) {
        match self.lines {
            Some(l) if h > l => (((w as u64 * l as u64 + h as u64 / 2) / h as u64) as u32 & !1, l),
            _ => (w, h),
        }
    }

    /// The bits a picture of this size is saved with, on this PC.
    fn bits(&self, size: (u32, u32), fps: f64) -> u32 {
        self.bits_as(self.codec(), size, fps)
    }

    fn bits_as(&self, codec: Codec, (w, h): (u32, u32), fps: f64) -> u32 {
        let l = self.lines.unwrap_or(1080) as f64;
        let bits = if codec == Codec::Av1 { self.av1.unwrap_or(self.bits) } else { self.bits };
        (bits as f64 * (w as f64 * h as f64) / (l * l * 16.0 / 9.0) * 1.5f64.powf((fps / self.fps).log2())) as u32
    }

    /// A file of this size with no more bits than that stays as it is. The choices
    /// from before (`Shrink`) go by H.264's bits for AV1 too.
    fn enough(&self, size: (u32, u32), fps: f64) -> f64 {
        let codec = if self.lines.is_none() { Codec::H264 } else { self.codec() };
        self.bits_as(codec, size, fps) as f64 * NEAR
    }

    fn codec(&self) -> Codec {
        if self.av1.is_some() && can_av1() { Codec::Av1 } else { Codec::H264 }
    }
}

/// A file of the right size within this much of its bits stays as it is.
const NEAR: f64 = 1.3;
/// What a smaller copy is called until it takes the original's place.
pub const HALF_MADE: &str = ".smaller";
/// And once it is whole and checked. It stays when the rest of its game has to
/// wait, so only what was under way is made again.
pub const MADE: &str = ".made";
/// The newest games stay as recorded until there are this many newer ones: a
/// highlight saved a while after the game is still sharp.
pub const SHARP_GAMES: usize = 3;

/// What stays as recorded in games that are made smaller (`Settings::sharp`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sharp {
    /// So many of the newest games with video, whole, and every game's best
    /// moments. None: only the best moments of the last evening.
    pub games: Option<usize>,
    /// What the player saved.
    pub saved: bool,
}
/// Files made at once. The video card has room to spare with one.
const AT_ONCE: usize = 2;
/// Left free on the drive, beside the copy.
const SPARE_BYTES: u64 = 300_000_000;

/// Games whose files may be open: those being saved as a video or clip,
/// and the one shown in the window. Locked in this order, before the store.
#[derive(Clone, Default)]
pub struct InUse {
    pub saving: Arc<parking_lot::Mutex<Vec<String>>>,
    pub open: Arc<parking_lot::Mutex<Option<String>>>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    /// Some of the game's footage is smaller now.
    pub changed: bool,
    pub left: Left,
}

/// What is left to do on a game.
#[derive(Debug, Default, PartialEq)]
pub enum Left {
    #[default]
    Nothing,
    /// It went wrong, and would again: not before the app's next start.
    Failed,
    /// A game started: go on from there.
    Stopped,
    /// Files in use, or that a new game may still claim, or no room on the drive.
    Later,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Codec {
    H264,
    /// Looks better at few bits, but only newer video cards can make it.
    Av1,
}

/// AV1 went wrong on this PC: not tried again before the app's next start.
static AV1_FAILED: AtomicBool = AtomicBool::new(false);
/// So did our own way to a smaller picture (`Scaler`): the card's, a little softer, is used.
static SCALER_FAILED: AtomicBool = AtomicBool::new(false);

/// The game being made smaller now, and how far along (%).
static NOW: parking_lot::Mutex<Option<(String, u8)>> = parking_lot::Mutex::new(None);

pub fn now() -> Option<(String, u8)> {
    NOW.lock().clone()
}

/// Whether this PC's video card makes AV1, and Windows can read it back.
pub fn can_av1() -> bool {
    static CAN: OnceLock<bool> = OnceLock::new();
    !AV1_FAILED.load(Ordering::Relaxed)
        && *CAN.get_or_init(|| {
            let can = av1_here();
            log::info!("shrink: AV1 on this PC: {can:?}");
            can.unwrap_or(false)
        })
}

/// On a thread of its own: asking sets up COM for the thread it's asked on, and
/// no window can open on that one afterwards. The settings ask as the app starts.
fn av1_here() -> Result<bool> {
    std::thread::spawn(ask_av1).join().unwrap_or_else(|_| bail!("the check crashed"))
}

fn ask_av1() -> Result<bool> {
    use windows::Win32::Graphics::{Direct3D11::ID3D11Device, Dxgi::IDXGIDevice};
    crate::health::mf_start()?;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let card = gpu()?;
        let h = card.OpenDeviceHandle()?;
        let (mut dev, id) = (None::<ID3D11Device>, ID3D11Device::IID);
        let got = card.LockDevice(h, &id, &mut dev as *mut _ as *mut _, true);
        let _ = card.UnlockDevice(h, false);
        let _ = card.CloseDeviceHandle(h);
        got?;
        let luid = dev.context("no graphics device")?.cast::<IDXGIDevice>()?.GetAdapter()?.GetDesc()?.AdapterLuid;
        let this_card = attributes()?;
        this_card.SetBlob(&MFT_ENUM_ADAPTER_LUID, &[luid.LowPart.to_le_bytes(), luid.HighPart.to_le_bytes()].concat())?;
        let av1 = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_AV1 };
        let any = |list: *mut Option<IMFActivate>, n: u32| {
            // Ours to let go, each and the list.
            (0..n as usize).for_each(|i| drop(std::ptr::read(list.add(i))));
            windows::Win32::System::Com::CoTaskMemFree(Some(list as _));
            n > 0
        };
        let (mut list, mut n) = (std::ptr::null_mut(), 0);
        MFTEnum2(MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER, None, Some(&av1), &this_card, &mut list, &mut n)?;
        let writes = any(list, n);
        let (mut list, mut n) = (std::ptr::null_mut(), 0);
        MFTEnumEx(MFT_CATEGORY_VIDEO_DECODER, MFT_ENUM_FLAG_ALL, Some(&av1), None, &mut list, &mut n)?;
        Ok(any(list, n) && writes)
    }
}

/// Its report has all it can get from the full-size footage: read whole, with
/// nothing in doubt. And the player neither keeps it nor lacks a say: recorded
/// while that was on, or allowed since (`allow_older`).
fn served(s: &Session) -> bool {
    s.may_shrink && ready(s)
}

fn ready(s: &Session) -> bool {
    !s.kept
        && s.ended_ms.is_some()
        && !s.footage_deleted
        && !s.matches.is_empty()
        && !crate::postmatch::pending(s)
        && s.read_problem.is_none()
        && s.hud_problem.is_none()
        && !crate::postmatch::footage_unread(s)
}

/// Which files stay as they were recorded, given all the reports.
pub struct Stay(std::collections::HashSet<String>);

impl Stay {
    /// Beside `sharp`, the best moments of the last time played always do, until
    /// it's another day's: time to look at them and export one at its best.
    pub fn new(store: &Store, all: &[Session], sharp: Sharp) -> Self {
        Self::of(store, all, sharp, &served)
    }

    fn of(store: &Store, all: &[Session], sharp: Sharp, goes: &dyn Fn(&Session) -> bool) -> Self {
        let mut games: Vec<&Session> = all.iter().filter(|s| !s.matches.is_empty() && !s.chunks.is_empty() && !s.footage_deleted).collect();
        games.sort_by_key(|s| std::cmp::Reverse(s.started_ms));
        let last = games.first().map(|s| evening(s.started_ms));
        let new = games.into_iter().take(sharp.games.unwrap_or(0)).flat_map(|s| &s.chunks);
        // The end of one game can be the start of another: neither may need it.
        let needed = all.iter().flat_map(|s| {
            let goes = goes(s);
            let top = if goes && (sharp.games.is_some() || last == Some(evening(s.started_ms))) && s.chunks.iter().any(|c| c.shrunk.is_none()) { crate::moments::top(&store.moments(s)) } else { vec![] };
            s.chunks.iter().filter(move |c| !goes || sharp.saved && in_highlight(s, c) || top.iter().any(|t| c.start_ms < t.1 && c.end_ms > t.0))
        });
        Self(new.chain(needed).map(|c| c.file.clone()).collect())
    }

    fn has(&self, c: &ChunkRef) -> bool {
        self.0.contains(&c.file)
    }
}

/// The day a game counts for: up to six in the morning, still the one before (as
/// on the pages: `BestMoments.nights` in ui/moments.js).
pub(crate) fn evening(ms: i64) -> chrono::NaiveDate {
    use chrono::TimeZone;
    let at = chrono::Local.timestamp_millis_opt(ms - 6 * 3_600_000).single().unwrap_or_default();
    at.date_naive()
}

/// The games with footage to make smaller now, in the order they were played.
pub fn due(store: &Store, all: &[Session], sharp: Sharp) -> Vec<String> {
    let stay = Stay::new(store, all, sharp);
    let mut games: Vec<&Session> = all.iter().filter(|s| wanted(s, &stay)).collect();
    games.sort_by_key(|s| s.started_ms);
    games.into_iter().map(|s| s.id.clone()).collect()
}

fn wanted(s: &Session, stay: &Stay) -> bool {
    served(s) && s.chunks.iter().any(|c| c.shrunk.is_none() && !stay.has(c))
}

/// A highlight the player saved plays in it: it stays as it was recorded.
fn in_highlight(s: &Session, c: &ChunkRef) -> bool {
    s.marks.iter().any(|k| k.needs(c.start_ms, c.end_ms))
}

/// Bytes a file gives back once it's saved as `to`; `p` is what it was
/// recorded with, about, and `wide` how much wider than 16:9.
fn saves(store: &Store, c: &ChunkRef, p: EncodePreset, wide: f64, to: &Target) -> u64 {
    let bytes = |bits: f64| bits * (c.end_ms - c.start_ms).max(0) as f64 / 8000.0;
    let now = std::fs::metadata(store.chunk_path(&c.file)).map_or(0, |m| m.len()) as f64;
    let (size, fps) = (to.size(((p.height * 16 / 9) as f64 * wide) as u32, p.height), p.fps as f64);
    let bits = to.bits(size, fps) as f64;
    // With the sound, a little over the target.
    if c.shrunk.is_none() && now > bytes(to.enough(size, fps)) { (now - bytes(bits * 1.05)) as u64 } else { 0 }
}

/// Bytes the games give back once they're saved as `to`: those that are due,
/// and those that will be once they're read. `but`: they stay as they are.
pub fn will_save(store: &Store, all: &[Session], sharp: Sharp, but: &dyn Fn(&str) -> bool, p: EncodePreset, wide: f64, to: &Target) -> u64 {
    let soon = |s: &Session| s.may_shrink && !s.kept && !s.footage_deleted && (crate::postmatch::pending(s) || served(s));
    let stay = Stay::of(store, all, sharp, &soon);
    let mut seen = std::collections::HashSet::new();
    all.iter().filter(|s| soon(s) && !but(&s.id)).flat_map(|s| &s.chunks).filter(|c| !stay.has(c) && seen.insert(&c.file)).map(|c| saves(store, c, p, wide, to)).sum()
}

/// Games recorded while footage stayed as it was, that could be made smaller.
#[derive(Debug, Default, PartialEq, serde::Serialize)]
pub struct Older {
    pub games: usize,
    /// Bytes they give back.
    pub saves: u64,
}

fn older_ones(store: &Store, sharp: Sharp, p: EncodePreset, to: &Target) -> (Older, Vec<String>) {
    let all = store.list_sessions();
    let stay = Stay::of(store, &all, sharp, &ready);
    let (mut out, mut ids, mut counted) = (Older::default(), Vec::new(), std::collections::HashSet::new());
    for s in all.iter().filter(|s| !s.may_shrink && ready(s)) {
        // Recorded at another quality than now, maybe: its files say.
        let (p, wide) = s.chunks.iter().find_map(|c| picture(&store.chunk_path(&c.file)).ok()).map_or((p, 1.0), |(w, h, fps)| (EncodePreset { height: h, fps: fps.round() as _, ..p }, widening((w, h))));
        let files: Vec<&ChunkRef> = s.chunks.iter().filter(|c| !stay.has(c) && saves(store, c, p, wide, to) > 0).collect();
        if files.is_empty() {
            continue;
        }
        for c in files.into_iter().filter(|c| counted.insert(c.file.clone())) {
            out.saves += saves(store, c, p, wide, to);
        }
        ids.push(s.id.clone());
    }
    out.games = ids.len();
    (out, ids)
}

pub fn older(store: &Store, sharp: Sharp, p: EncodePreset, to: &Target) -> Older {
    older_ones(store, sharp, p, to).0
}

/// The player wants those made smaller too. How many.
pub fn allow_older(store: &Store, sharp: Sharp, p: EncodePreset, to: &Target) -> Result<usize> {
    let ids = older_ones(store, sharp, p, to).1;
    for id in &ids {
        store.edit(id, |s| {
            s.may_shrink = true;
            Ok(())
        })?;
    }
    Ok(ids.len())
}

/// A footage file as it is.
struct Piece {
    file: String,
    len_ms: i64,
    size: (u32, u32),
    fps: f64,
    bits: f64,
    /// It was saved like this before: never encoded a second time.
    done: bool,
}

/// The size a file is encoded at. None: it stays as it is.
fn plan(p: &Piece, to: &Target) -> Option<(u32, u32)> {
    let size = to.size(p.size.0, p.size.1);
    (!p.done && (size != p.size || p.bits > to.enough(size, p.fps))).then_some(size)
}

/// Saves a read game as `to`. Its files are made a few at a time and take
/// their places together; until then, and if anything goes wrong or it's
/// stopped, the game stays as it was.
pub fn run(store: &Store, id: &str, to: &Target, sharp: Sharp, uses: &InUse, stop: &dyn Fn() -> bool) -> Result<Outcome> {
    run_with(store, id, to, sharp, uses, stop, None)
}

/// `tries`: what is known by now of a game that goes on without a file that went
/// wrong. Not read again: a note that can't be written knows nothing of it.
fn run_with(store: &Store, id: &str, to: &Target, sharp: Sharp, uses: &InUse, stop: &dyn Fn() -> bool, tries: Option<Tries>) -> Result<Outcome> {
    let mut out = Outcome::default();
    if !store.session_path(id).exists() {
        return Ok(out);
    }
    store.undo_swap()?; // never a copy of a copy
    let s = store.load_session(id)?;
    let all = store.list_sessions();
    let stay = Stay::new(store, &all, sharp);
    if !wanted(&s, &stay) {
        return Ok(out);
    }
    let games = |file: &str| all.iter().filter(|s| s.chunks.iter().any(|x| x.file == file)).collect::<Vec<_>>();
    // A file that won't open has no picture to save: it stays.
    let look = |c: &ChunkRef| {
        let path = store.chunk_path(&c.file);
        let p = path.exists().then(|| piece(&path, c)).transpose();
        p.unwrap_or_else(|e| {
            log::warn!("shrink {id}: {} stays as it is: {e:#}", c.file);
            None
        })
    };
    let mut tries = tries.unwrap_or_else(|| Tries::read(store, to));
    let pieces: Vec<Piece> = s.chunks.iter().filter(|c| !stay.has(c) && !tries.files.contains(&c.file)).filter_map(look).collect();
    let last_ms = s.chunks.iter().map(|c| c.end_ms).max().unwrap_or(0);
    let sizes: Vec<_> = pieces.iter().map(|p| plan(p, to)).collect();
    // Nothing is left but what went wrong before, or won't open.
    let still = |c: &ChunkRef| c.shrunk.is_none() && !stay.has(c) && pieces.iter().any(|p| p.file == c.file);
    if !s.chunks.iter().any(still) {
        out.left = Left::Failed;
        return Ok(out);
    }
    if crate::clock::now_ms() - last_ms < BUFFER_MS || pieces.iter().any(|p| games(&p.file).iter().any(|s| uses.has(&s.id))) || !crate::cardtry::ready() {
        out.left = Left::Later;
        return Ok(out);
    }
    if stop() {
        out.left = Left::Stopped;
        return Ok(out);
    }
    if tries.of(id) >= MOST_TRIES {
        log::info!("shrink {id}: it stays as it is, it went wrong {MOST_TRIES} times");
        out.left = Left::Failed;
        return Ok(out);
    }
    let before = tries.of(id);
    tries.note(store, id, before + 1);
    match make_or_else(to.codec(), &|codec| save(store, id, &pieces, &sizes, to, codec, sharp, uses, stop), stop, &AV1_FAILED) {
        Ok(true) => {
            out.changed = true;
            // One that won't open won't next time either.
            if s.chunks.iter().any(|c| c.shrunk.is_none() && !stay.has(c) && !pieces.iter().any(|p| p.file == c.file)) {
                out.left = Left::Failed;
            }
        }
        // A report that can't be read may need the files: it won't be repaired
        // in a minute.
        Ok(false) if !pieces.iter().any(|p| games(&p.file).iter().any(|s| uses.has(&s.id))) && store.report_problem().is_some() => out.left = Left::Failed,
        Ok(false) => out.left = Left::Later,
        Err(_) if stop() => out.left = Left::Stopped,
        Err(e) => {
            // One file is at fault: it stays as it is, and the others go without it, now.
            // It was no try of theirs.
            if let Some(Wrong(file)) = e.downcast_ref::<Wrong>().filter(|w| pieces.len() > 1 && store.chunk_path(&w.0).exists()) {
                log::warn!("shrink {id}: {file} stays as it is: {e:#}");
                tries.files.insert(file.clone());
                tries.note(store, id, before);
                return run_with(store, id, to, sharp, uses, stop, Some(tries));
            }
            log::warn!("shrink {id}: it stays as it is: {e:#}");
            out.left = Left::Failed;
            return Ok(out); // the try stays noted
        }
    }
    tries.note(store, id, 0);
    Ok(out)
}

/// So many times a game is tried that goes wrong each time.
const MOST_TRIES: u32 = 2;

/// How often a game was tried and it went wrong, or took the app down with it: noted
/// before each try, and taken back after one that did neither. With another card or
/// driver, another choice, or once copies are made another way (`MAKES`), all of them
/// are tried anew.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Tries {
    with: String,
    games: std::collections::BTreeMap<String, u32>,
    /// Files that went wrong by themselves: they stay as they are, and the rest of
    /// their game doesn't wait for them.
    #[serde(default)]
    files: std::collections::BTreeSet<String>,
}

/// Bump when copies are made or checked another way: what went wrong is tried anew. Not
/// with every version of the app: the same file went wrong again after each update, a
/// minute and a half of work each time (a friend's PC, 2026-12-27 and 28).
const MAKES: u32 = 1;

/// The file a copy went wrong of.
#[derive(Debug)]
struct Wrong(String);

impl std::fmt::Display for Wrong {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl Tries {
    fn file(store: &Store) -> PathBuf {
        store.root.join("shrink_tries.json")
    }

    fn read(store: &Store, to: &Target) -> Self {
        let with = format!("{MAKES}, {}, {to:?}", crate::capture::first_card().unwrap_or_default());
        let noted = std::fs::read(Self::file(store)).ok().and_then(|b| serde_json::from_slice::<Self>(&b).ok());
        noted.filter(|t| t.with == with).unwrap_or(Self { with, ..Default::default() })
    }

    fn of(&self, id: &str) -> u32 {
        self.games.get(id).copied().unwrap_or(0)
    }

    fn note(&mut self, store: &Store, id: &str, times: u32) {
        if times == 0 { self.games.remove(id) } else { self.games.insert(id.into(), times) };
        self.keep(store, id);
    }

    fn keep(&self, store: &Store, id: &str) {
        let file = Self::file(store);
        let res = if self.games.is_empty() && self.files.is_empty() { std::fs::remove_file(&file).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e.into()) }) } else { serde_json::to_vec(self).map_err(Into::into).and_then(|b| crate::store::write_atomic(&file, &b)) };
        if let Err(e) = res {
            log::warn!("shrink {id}: the try isn't noted: {e:#}");
        }
    }
}

/// The app closes in the middle of this one: that is no fault of the game's.
pub fn left_partway(store: &Store, id: &str, to: &Target) {
    Tries::read(store, to).note(store, id, 0);
}

fn piece(path: &Path, c: &ChunkRef) -> Result<Piece> {
    let ((w, h, fps), len_ms) = (picture(path)?, (c.end_ms - c.start_ms).max(1));
    Ok(Piece { file: c.file.clone(), len_ms, size: (w, h), fps, bits: std::fs::metadata(path)?.len() as f64 * 8000.0 / len_ms as f64, done: c.shrunk.is_some() || saved_before(path) })
}

impl InUse {
    pub(crate) fn has(&self, id: &str) -> bool {
        self.saving.lock().iter().any(|s| s == id) || self.open.lock().as_deref() == Some(id)
    }

    /// Does this while nobody can begin to use the game; None: it is in use.
    pub(crate) fn unless<T>(&self, id: &str, work: impl FnOnce() -> T) -> Option<T> {
        let (saving, open) = (self.saving.lock(), self.open.lock());
        (!saving.iter().any(|s| s == id) && open.as_deref() != Some(id)).then(work)
    }

    /// Puts the copies in place, unless a game they belong to is in use.
    /// Held throughout: nobody opens a file as it changes.
    fn swap(&self, store: &Store, new: &[Copy], sharp: Sharp) -> Result<bool> {
        let (saving, open) = (self.saving.lock(), self.open.lock());
        // Asked again: a highlight saved while they were made keeps its file,
        // and so does a moment that is one of the best only now.
        let stay = std::cell::OnceCell::new();
        let stays = |s: &Session| {
            let stay = stay.get_or_init(|| Stay::new(store, &store.list_sessions(), sharp));
            s.chunks.iter().any(|c| stay.has(c) && new.iter().any(|n| n.file == c.file))
        };
        store.swap_footage(new, &|s| !stays(s) && !saving.contains(&s.id) && open.as_deref() != Some(&s.id))
    }
}

/// A file's smaller copy (None: it stays, being small already), and its bits a
/// second then.
pub struct Copy {
    pub file: String,
    pub new: Option<PathBuf>,
    pub bits: u32,
}

/// Makes the copies and puts them in place. False: they can't be now.
#[allow(clippy::too_many_arguments)]
fn save(store: &Store, id: &str, pieces: &[Piece], sizes: &[Option<(u32, u32)>], to: &Target, codec: Codec, sharp: Sharp, uses: &InUse, stop: &dyn Fn() -> bool) -> Result<bool> {
    let bits = |p: &Piece, size| to.bits_as(codec, size, p.fps);
    // H.264 after AV1 failed can take as much as the recording does.
    let gains = |(p, size): (&Piece, &Option<_>)| size.is_none_or(|s| s != p.size || p.bits > bits(p, s) as f64 * NEAR);
    ensure!(codec == to.codec() || pieces.iter().zip(sizes).all(gains), "no smaller without AV1");
    let needs = pieces.iter().zip(sizes).filter_map(|(p, size)| Some(bits(p, (*size)?) as f64 * p.len_ms as f64 / 8000.0 * 1.5)).sum::<f64>() as u64 + SPARE_BYTES;
    let free = free_bytes(store)?;
    if free < needs {
        log::info!("shrink {id}: the drive is too full for now ({} MB free, it takes {})", free / 1_000_000, needs / 1_000_000);
        return Ok(false);
    }
    let t = std::time::Instant::now();
    // The name says how it was made: with another choice it's made anew.
    let made = |p: &Piece, (w, h): (u32, u32)| store.chunk_path(&format!("{}.{w}x{h}-{codec:?}-{}{MADE}", p.file, bits(p, (w, h))));
    let work: Vec<(&Piece, (u32, u32))> = pieces.iter().zip(sizes).filter_map(|(p, size)| Some((p, (*size)?))).collect();
    let make = |p: &Piece, size: (u32, u32), stop: &(dyn Fn() -> bool + Sync)| -> Result<()> {
        let (path, small, whole, t) = (store.chunk_path(&p.file), store.chunk_path(&format!("{}{HALF_MADE}", p.file)), made(p, size), std::time::Instant::now());
        if whole.exists() && saved_before(&whole) {
            return Ok(());
        }
        let res = one(&path, &small, p, size, codec, bits(p, size), stop).and_then(|o| std::fs::rename(&small, &whole).map(|_| o).context("keep the copy"));
        if res.is_err() {
            let _ = std::fs::remove_file(&small);
        }
        let (now, is) = res.with_context(|| Wrong(p.file.clone()))?;
        log::info!("shrink {}: {}p {:.1} to {}p {:.1} Mbps ({codec:?}) in {:.1} s, {is}", p.file, p.size.1, p.bits / 1e6, size.1, now / 1e6, t.elapsed().as_secs_f32());
        Ok(())
    };
    let res = make_all(id, AT_ONCE, &work, &make, stop).and_then(|_| {
        let copies = pieces.iter().zip(sizes).map(|(p, size)| {
            let new = size.map(|size| made(p, size));
            let bits = new.as_ref().map_or(Ok(p.bits), |f| std::fs::metadata(f).map(|m| m.len() as f64 * 8000.0 / p.len_ms as f64))?;
            Ok(Copy { file: p.file.clone(), new, bits: bits as u32 })
        });
        let copies = copies.collect::<Result<Vec<_>>>()?;
        // Another size may have been picked meanwhile, or none.
        ensure!(!stop(), "stopped");
        // A file held by another program for a moment is no fault of the
        // encoder's: the originals are back, and it's tried again later.
        uses.swap(store, &copies, sharp).or_else(|e| {
            log::warn!("shrink {id}: the copies couldn't take their places: {e:#}");
            Ok(false)
        })
    });
    // The drive filled up meanwhile: neither the card nor the game did that.
    let full = |e: anyhow::Error| match free_bytes(store) {
        Ok(free) if free < SPARE_BYTES && !stop() => {
            log::info!("shrink {id}: the drive filled up ({} MB free), for later: {e:#}", free / 1_000_000);
            Ok(false)
        }
        _ => Err(e),
    };
    let wrong = res.is_err();
    let res = res.or_else(full);
    // Something is wrong with one: none of them can take its place.
    if wrong && !stop() {
        work.iter().for_each(|(p, size)| drop(std::fs::remove_file(made(p, *size))));
    }
    log::info!("shrink {id}: {} files in {:.1} s: {}", work.len(), t.elapsed().as_secs_f32(), match &res { Ok(true) => "in place", Ok(false) => "in use, for later", Err(_) if stop() => "stopped, for later", Err(_) => "not kept" });
    res
}

fn free_bytes(store: &Store) -> Result<u64> {
    #[cfg(test)]
    if let Some(free) = tests::FREE.with_borrow_mut(|f| f.pop()) {
        return Ok(free);
    }
    store.free_bytes()
}

/// Makes every copy, a few at a time. The video card can run short with several
/// at work, or with another program on it: whoever that happens to leaves, and
/// what's left is made one by one. An error if one goes wrong then, or when it's
/// stopped before the last.
fn make_all(id: &str, at_once: usize, work: &[(&Piece, (u32, u32))], make: &(dyn Fn(&Piece, (u32, u32), &(dyn Fn() -> bool + Sync)) -> Result<()> + Sync), stop: &dyn Fn() -> bool) -> Result<()> {
    struct Now;
    impl Drop for Now {
        fn drop(&mut self) {
            *NOW.lock() = None;
        }
    }
    let say = |n: usize| *NOW.lock() = Some((id.to_string(), (n * 100 / work.len().max(1)) as u8));
    say(0);
    let _now = Now;
    let (next, done, halt, again) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicBool::new(false), parking_lot::Mutex::new(Vec::new()));
    let copy = |i: usize| -> Result<()> {
        let (p, size) = &work[i];
        make(p, *size, &|| halt.load(Ordering::Relaxed))?;
        say(done.fetch_add(1, Ordering::Relaxed) + 1);
        Ok(())
    };
    let some = || {
        unsafe {
            use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
        }
        while !halt.load(Ordering::Relaxed) {
            let i = next.fetch_add(1, Ordering::Relaxed);
            if i >= work.len() {
                return;
            }
            if let Err(e) = copy(i) {
                if !halt.load(Ordering::Relaxed) {
                    log::info!("shrink {id}: {} is made again, by itself: {e:#}", work[i].0.file);
                }
                again.lock().push(i);
                return;
            }
        }
    };
    let alone = || -> Result<()> {
        let rest = std::mem::take(&mut *again.lock()).into_iter().chain(next.load(Ordering::Relaxed)..work.len());
        rest.take_while(|_| !halt.load(Ordering::Relaxed)).try_for_each(copy)
    };
    let watched = |t: &dyn Fn() -> bool| {
        while !t() {
            if stop() {
                halt.store(true, Ordering::Relaxed);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    std::thread::scope(|s| {
        let all: Vec<_> = (0..at_once.min(work.len())).map(|_| s.spawn(some)).collect();
        watched(&|| all.iter().all(|t| t.is_finished()));
        if done.load(Ordering::Relaxed) < work.len() && !halt.load(Ordering::Relaxed) {
            let t = s.spawn(alone);
            watched(&|| t.is_finished());
            return t.join().unwrap_or_else(|_| bail!("making a copy crashed"));
        }
        Ok(())
    })?;
    ensure!(done.into_inner() == work.len(), "stopped");
    Ok(())
}

/// One file's copy, checked and on the disk: its bits a second, and the most
/// how alike they are.
fn one(path: &Path, small: &Path, p: &Piece, size: (u32, u32), codec: Codec, bits: u32, stop: &(dyn Fn() -> bool + Sync)) -> Result<(f64, Alike)> {
    let alike = sharp_or_else(size != p.size, stop, &|sharp| {
        let seen = write_part(path, small, codec, size, bits, None, sharp, stop)?;
        mark(small, &format!("{}x{}, {:.1} Mbps", p.size.0, p.size.1, p.bits / 1e6))?;
        check(path, small, &seen, stop)
    })?;
    // On the disk itself before it takes the original's place.
    std::fs::OpenOptions::new().write(true).open(small)?.sync_all()?;
    let now = std::fs::metadata(small)?.len() as f64 * 8000.0 / p.len_ms as f64;
    ensure!(now < p.bits, "it came out no smaller");
    Ok((now, alike))
}

/// Made smaller our own way, or the card's where that goes wrong.
fn sharp_or_else<T>(smaller: bool, stop: &dyn Fn() -> bool, make: &dyn Fn(bool) -> Result<T>) -> Result<T> {
    let sharp = smaller && !SCALER_FAILED.load(Ordering::Relaxed);
    match make(sharp) {
        Err(e) if sharp && !stop() => {
            log::info!("shrink: once more, with pictures made smaller the card's way: {e:#}");
            let res = make(false);
            if res.is_ok() {
                SCALER_FAILED.store(true, Ordering::Relaxed);
            }
            res
        }
        res => res,
    }
}

/// As planned, or as H.264 where AV1 goes wrong. `failed`: it did, and H.264
/// didn't, so it isn't the footage's fault.
fn make_or_else(plan: Codec, make: &dyn Fn(Codec) -> Result<bool>, stop: &dyn Fn() -> bool, failed: &AtomicBool) -> Result<bool> {
    match make(plan) {
        Err(e) if plan == Codec::Av1 && !stop() => {
            log::warn!("shrink: AV1 failed, so as H.264: {e:#}");
            let res = make(Codec::H264);
            // Not where that one is only put off: nothing was made as H.264 either.
            if matches!(res, Ok(true)) {
                failed.store(true, Ordering::Relaxed);
            }
            res
        }
        res => res,
    }
}

/// Bytes of the mark at the end of a file saved before: a box players skip.
const MARK: usize = 120;
/// With the name the app had when the first files were marked: it's how they are
/// known, so it stays whatever the app is called.
const MARK_SAYS: &str = "THE FINALS Post Game saved this smaller. Recorded as ";

/// Says in the file itself that it was saved before, and from what: reports
/// can get lost, and it must never be encoded a second time.
pub(crate) fn mark(path: &Path, was: &str) -> Result<()> {
    use std::io::Write;
    let mut b = [(MARK as u32).to_be_bytes().as_slice(), b"free", MARK_SAYS.as_bytes(), was.as_bytes()].concat();
    b.resize(MARK, 0);
    Ok(std::fs::OpenOptions::new().append(true).open(path)?.write_all(&b)?)
}

/// There, and never made smaller.
pub fn as_recorded(path: &Path) -> bool {
    path.exists() && !saved_before(path)
}

pub(crate) fn saved_before(path: &Path) -> bool {
    marked(path).is_some()
}

/// What its mark says it was recorded as.
pub(crate) fn marked(path: &Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut b = [0u8; MARK];
    std::fs::File::open(path).and_then(|mut f| f.seek(SeekFrom::End(-(MARK as i64))).and_then(|_| f.read_exact(&mut b))).ok()?;
    let was = b[8..].strip_prefix(MARK_SAYS.as_bytes())?;
    Some(String::from_utf8_lossy(was).trim_end_matches('\0').to_string())
}

/// The size of its picture before it was made smaller. None if it wasn't.
pub(crate) fn recorded_size(path: &Path) -> Option<(u32, u32)> {
    let was = marked(path)?;
    let (w, h) = was.split(',').next()?.split_once('x')?;
    Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
}

/// What a game's footage took before it was made smaller, about: its files
/// say. None if none of it was.
pub fn was_bytes(store: &Store, s: &Session) -> Option<u64> {
    let mut any = false;
    let was = |c: &ChunkRef| {
        let path = store.chunk_path(&c.file);
        let mbps = c.shrunk.and_then(|_| marked(&path)?.rsplit(", ").next()?.strip_suffix(" Mbps")?.parse::<f64>().ok());
        any |= mbps.is_some();
        mbps.map_or_else(|| std::fs::metadata(&path).map_or(0, |m| m.len()), |m| (m * 125.0 * (c.end_ms - c.start_ms) as f64) as u64)
    };
    let all = s.chunks.iter().map(was).sum();
    any.then_some(all)
}

/// How much wider than 16:9 this player's games are (`settings::widening`): as
/// the newest recording is, else as the main screen is. None: no folder to look in.
pub fn wide(store: Option<&Store>) -> f64 {
    let newest = store.and_then(|st| st.load_chunks().iter().rev().take(3).find_map(|c| picture(&st.chunk_path(&c.file)).ok()));
    widening(newest.map_or_else(main_screen, |(w, h, _)| (w, h)))
}

fn main_screen() -> (u32, u32) {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    let of = |i| unsafe { GetSystemMetrics(i) }.max(0) as u32;
    (of(SM_CXSCREEN), of(SM_CYSCREEN))
}

/// What an hour recorded with this preset takes once saved as `to`.
pub fn gb_per_hour_after(p: EncodePreset, to: Option<&Target>) -> f32 {
    EncodePreset { bitrate: bits_after(p, to), ..p }.gb_per_hour()
}

/// The bits a second of its picture then.
pub fn bits_after(p: EncodePreset, to: Option<&Target>) -> u32 {
    let Some(to) = to else { return p.bitrate };
    let (w, h) = (p.height * 16 / 9, p.height);
    let size = to.size(w, h);
    if size == (w, h) && p.bitrate as f64 <= to.enough(size, p.fps as f64) { p.bitrate } else { to.bits(size, p.fps as f64).min(p.bitrate) }
}

/// A target told on the command line: better, smaller, or lines and Mbps (and
/// Mbps as AV1) for 30 frames a second.
pub fn told(args: &[String]) -> Option<Target> {
    let mbps = |i: usize| args.get(i).and_then(|v| v.parse::<f64>().ok()).map(|v| (v * 1e6) as u32);
    match args.first().map(|a| a.as_str()) {
        None | Some("better") => Shrink::Better.target(),
        Some("smaller") => Shrink::Smaller.target(),
        Some(lines) => Some(Target { lines: Some(lines.parse().ok()?), fps: 30.0, bits: mbps(1)?, av1: mbps(2) }),
    }
}

/// A file's picture: width, height, frames a second.
fn picture(path: &Path) -> Result<(u32, u32, f64)> {
    crate::health::mf_start()?;
    let t = unsafe { open(path, &attributes()?)?.GetNativeMediaType(VIDEO, 0).context("no video in the footage")? };
    let ((w, h), (n, d)) = (picture_size(path, &t)?, halves(unsafe { t.GetUINT64(&MF_MT_FRAME_RATE)? }));
    Ok((w, h, n as f64 / d.max(1) as f64))
}

/// A file's frames, decoded on the video card and left there; at another size
/// if asked for one.
fn decoded(path: &Path, card: &IMFDXGIDeviceManager, size: Option<(u32, u32)>) -> Result<IMFSourceReader> {
    unsafe {
        let attrs = attributes()?;
        attrs.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, card)?;
        attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        if size.is_some() {
            attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        }
        let r = open(path, &attrs)?;
        r.SetStreamSelection(ALL, false)?;
        r.SetStreamSelection(VIDEO, true)?;
        let nv12 = MFCreateMediaType()?;
        nv12.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        nv12.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
        if let Some((w, h)) = size {
            nv12.SetUINT64(&MF_MT_FRAME_SIZE, (w as u64) << 32 | h as u64)?;
            nv12.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1 << 32) | 1)?;
            // At its own frame rate, or the reader drops and repeats frames.
            nv12.SetUINT64(&MF_MT_FRAME_RATE, r.GetNativeMediaType(VIDEO, 0)?.GetUINT64(&MF_MT_FRAME_RATE)?)?;
        }
        r.SetCurrentMediaType(VIDEO, None, &nv12)?;
        Ok(r)
    }
}

/// When the first frame from there on is shown, in whole ms (never after it).
pub(crate) fn frame_at(path: &Path, from_ms: i64) -> Result<i64> {
    crate::health::mf_start()?;
    unsafe {
        let r = open(path, &attributes()?)?;
        r.SetStreamSelection(ALL, false)?;
        r.SetStreamSelection(VIDEO, true)?;
        crate::clip::seek(&r, from_ms)?;
        loop {
            let (end, ts, s) = read(&r, VIDEO)?;
            if s.is_some() && ts >= from_ms * 10_000 {
                return Ok(ts / 10_000);
            }
            ensure!(!end, "no footage there");
        }
    }
}

/// A few seconds of a file (from, to, in ms) as `to` would save them, without
/// sound: to look at, not to keep.
pub(crate) fn save_piece(src: &Path, out: &Path, to: &Target, part: (i64, i64), stop: &dyn Fn() -> bool) -> Result<()> {
    let (w, h, fps) = picture(src)?;
    let (codec, size) = (to.codec(), to.size(w, h));
    sharp_or_else(size != (w, h), stop, &|sharp| write_part(src, out, codec, size, to.bits_as(codec, size, fps), Some(part), sharp, stop).map(|_| ()))
}

/// `save_piece` one way only, for `cardtry`: `sharp` as in `write_part`.
pub(crate) fn try_piece(src: &Path, out: &Path, to: &Target, part: (i64, i64), sharp: bool) -> Result<()> {
    let (w, h, fps) = picture(src)?;
    let (codec, size) = (to.codec(), to.size(w, h));
    write_part(src, out, codec, size, to.bits_as(codec, size, fps), Some(part), sharp, &|| false).map(|_| ())
}

/// Writes `src` again as `out` at `size` with fewer bits, or `part` of it (from, to, in
/// ms). Frames stay on the video card all the way; a PC without a hardware encoder gets
/// an error. `sharp`: a smaller picture is made our own way (`Scaler`).
#[allow(clippy::too_many_arguments)]
fn write_part(src: &Path, out: &Path, codec: Codec, size: (u32, u32), bits: u32, part: Option<(i64, i64)>, sharp: bool, stop: &dyn Fn() -> bool) -> Result<Seen> {
    let (mut seen, mut frames) = (Seen::default(), 0usize);
    crate::health::mf_start()?;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let native = open(src, &attributes()?)?.GetNativeMediaType(VIDEO, 0).context("no video in the footage")?;
        let was = picture_size(src, &native)?;
        let own = was == size;
        ensure!(crate::cardtry::ready(), "the card wasn't tried yet");
        let (card, dev) = crate::clip::video_card()?;
        let way = if sharp || own { crate::capture::SMALLER } else { crate::capture::SMALLER_CARD };
        let mut start = crate::capture::CardStart::noted(&crate::settings::config_dir(), way, &crate::capture::adapter_key(&dev))?;
        let video = decoded(src, &card, (!own && !sharp).then_some(size))?;
        let attrs = attributes()?;
        attrs.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
        attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        attrs.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, &card)?;
        let w = crate::video_file::VideoFile::create(out, &attrs)?;

        let fps = native.GetUINT64(&MF_MT_FRAME_RATE)?;
        let (n, d) = halves(fps);
        seen.asked = bits as f64 / 8.0 * d as f64 / n.max(1) as f64;
        let gop = (n / d.max(1)).max(1) * 2;
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, if codec == Codec::Av1 { &MFVideoFormat_AV1 } else { &MFVideoFormat_H264 })?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, if own { native.GetUINT64(&MF_MT_FRAME_SIZE)? } else { (size.0 as u64) << 32 | size.1 as u64 })?;
        t.SetUINT64(&MF_MT_FRAME_RATE, fps)?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1 << 32) | 1)?;
        t.SetUINT32(&MF_MT_AVG_BITRATE, bits)?;
        if codec == Codec::H264 {
            t.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        }
        t.SetUINT32(&MF_MT_MAX_KEYFRAME_SPACING, gop)?;
        let vs = w.AddStream(&t).with_context(|| format!("AddStream({codec:?})"))?;
        let enc = attributes()?;
        // This many on average, and up to twice that where the picture is busy:
        // for the same size, fights keep far more than at a fixed rate.
        enc.SetUINT32(&CODECAPI_AVEncCommonRateControlMode, eAVEncCommonRateControlMode_PeakConstrainedVBR.0 as u32)?;
        enc.SetUINT32(&CODECAPI_AVEncCommonMeanBitRate, bits)?;
        enc.SetUINT32(&CODECAPI_AVEncCommonMaxBitRate, bits * 2)?;
        enc.SetUINT32(&CODECAPI_AVEncMPVGOPSize, gop)?;
        // Reordered frames played back jittery in the app (see encoder_hw).
        enc.SetUINT32(&CODECAPI_AVEncMPVDefaultBPictureCount, 0)?;
        let (mut input, mut scaler) = (video.GetCurrentMediaType(VIDEO)?, None);
        if !own && sharp {
            input = MFCreateMediaType()?;
            input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            input.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            input.SetUINT64(&MF_MT_FRAME_SIZE, (size.0 as u64) << 32 | size.1 as u64)?;
            input.SetUINT64(&MF_MT_FRAME_RATE, fps)?;
            input.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1 << 32) | 1)?;
            scaler = Some(Scaler::new(&card, was, &input).context("get ready to make pictures smaller")?);
        }
        w.SetInputMediaType(vs, &input, &enc).context("SetInputMediaType(video)")?;

        // The sound goes over as it is.
        let sound = open(src, &attributes()?)?;
        sound.SetStreamSelection(ALL, false)?;
        let au = match sound.GetNativeMediaType(AUDIO, 0) {
            Ok(t) if part.is_none() => {
                sound.SetStreamSelection(AUDIO, true)?;
                let i = w.AddStream(&t).context("AddStream(sound)")?;
                w.SetInputMediaType(i, &t, None)?;
                Some(i)
            }
            _ => None,
        };
        let (from, to) = part.map_or((0, i64::MAX), |(a, b)| (a * 10_000, b * 10_000));
        // Goes to the keyframe before it; the frames up to it aren't written.
        if part.is_some() {
            crate::clip::seek(&video, from / 10_000)?;
        }
        let (mut first, mut looks) = (None, None);
        w.begin().context("BeginWriting")?;
        ensure!(w.on_card(), "this PC has no hardware video encoder");

        let mut next = match au {
            Some(_) => read(&sound, AUDIO)?,
            None => (true, 0, None),
        };
        // Sound goes in alongside the frames, so neither waits for the other.
        let mut sound_to = |until: i64| -> Result<()> {
            let Some(au) = au else { return Ok(()) };
            while !next.0 && next.1 <= until {
                if let Some(s) = next.2.take() {
                    w.WriteSample(au, &s).context("write the sound")?;
                }
                next = read(&sound, AUDIO)?;
            }
            Ok(())
        };
        loop {
            if stop() {
                bail!("stopped");
            }
            let (end, ts, s) = read(&video, VIDEO)?;
            if s.is_some() && ts >= to {
                break;
            }
            if let Some(s) = s.filter(|_| part.is_none() || ts >= from) {
                if part.is_some() {
                    s.SetSampleTime(ts - *first.get_or_insert(ts))?;
                }
                sound_to(ts)?;
                // The original itself, before anything is done to it.
                let looks = match &mut looks {
                    Some(l) => l,
                    None => {
                        let now = shown(&video)?;
                        seen.size = if scaler.is_some() { size } else { now };
                        seen.blocks = across(now);
                        looks.insert(Looks::new(&card, now, seen.blocks)?)
                    }
                };
                seen.looks.extend(looks.take(&s)?);
                frames += 1;
                let s = match &scaler {
                    Some(x) => x.small(&s).context("make a picture smaller")?,
                    None => s,
                };
                w.WriteSample(vs, &s).context("write a frame")?;
                if frames == crate::capture::STARTED {
                    start.over();
                }
            }
            if end {
                break;
            }
        }
        ensure!(part.is_none() || frames > 0, "no footage there");
        while let Some(l) = looks.as_mut().map(Looks::next).transpose()?.flatten() {
            seen.looks.push(l);
        }
        sound_to(i64::MAX)?;
        w.finish().context("finish the file")?;
    }
    if codec == Codec::Av1 {
        say_size(out, seen.size)?;
    }
    Ok(seen)
}

/// The original as `write` saw it, for `check`.
#[derive(Default)]
struct Seen {
    /// The picture itself, without the lines that only fill up its last blocks.
    size: (u32, u32),
    /// Blocks across it.
    blocks: usize,
    /// Bytes a frame that the copy was asked to take.
    asked: f64,
    /// Every frame.
    looks: Vec<Look>,
}

/// Windows writes an AV1 picture's size with the filled-up lines (1088 for
/// 1080), and a player then stretches it: the true size goes in its place.
pub(crate) fn say_size(path: &Path, (w, h): (u32, u32)) -> Result<()> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().read(true).write(true).open(path)?;
    to_av1_size(&mut f)?;
    f.write_all(&[(w as u16).to_be_bytes(), (h as u16).to_be_bytes()].concat())?;
    Ok(())
}

/// The size an AV1 file says its picture has: the true one, see `say_size`.
pub(crate) fn said_size(path: &Path) -> Result<(u32, u32)> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    to_av1_size(&mut f)?;
    let mut b = [0u8; 4];
    f.read_exact(&mut b)?;
    Ok((u16::from_be_bytes([b[0], b[1]]) as u32, u16::from_be_bytes([b[2], b[3]]) as u32))
}

/// Goes to where an MP4 file has the width and height of its AV1 picture.
fn to_av1_size(f: &mut std::fs::File) -> Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    // Boxes: 4 bytes length, 4 name, then what's in them.
    let (mut at, mut end) = (0u64, f.metadata()?.len());
    let mut path = ["moov", "trak", "mdia", "minf", "stbl", "stsd", "av01"].iter().peekable();
    while let Some(name) = path.peek() {
        ensure!(at + 8 <= end, "no {name} in the file");
        let mut head = [0u8; 16];
        f.seek(SeekFrom::Start(at))?;
        f.read_exact(&mut head[..8])?;
        let (mut size, mut inside) = (u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as u64, 8);
        if size == 1 {
            f.read_exact(&mut head[8..])?;
            (size, inside) = (u64::from_be_bytes(head[8..].try_into()?), 16);
        }
        ensure!(size >= inside && at + size <= end, "a broken file");
        if &head[4..8] != name.as_bytes() {
            at += size;
            continue;
        }
        if **name == "av01" {
            // After it: 24 bytes of other things, then width and height.
            f.seek(SeekFrom::Start(at + 32))?;
            return Ok(());
        }
        // The list of formats has 8 bytes of its own first.
        (at, end) = (at + inside + if **name == "stsd" { 8 } else { 0 }, at + size);
        path.next();
    }
    Ok(())
}

/// One stream's samples as stored: (time, length, its bytes' fingerprint if asked, or how many they are).
pub(crate) fn samples(path: &Path, stream: u32, bytes: bool, stop: &dyn Fn() -> bool) -> Result<Vec<(i64, i64, u64)>> {
    use std::hash::{DefaultHasher, Hasher};
    let r = open(path, &attributes()?)?;
    let mut out = Vec::new();
    unsafe {
        r.SetStreamSelection(ALL, false)?;
        if r.SetStreamSelection(stream, true).is_err() {
            return Ok(out);
        }
        loop {
            if stop() {
                bail!("stopped");
            }
            let (end, ts, s) = read(&r, stream)?;
            if let Some(s) = s {
                let mut h = DefaultHasher::new();
                let size = s.GetTotalLength()? as u64;
                if bytes {
                    let b = s.ConvertToContiguousBuffer()?;
                    let (mut p, mut n) = (std::ptr::null_mut(), 0u32);
                    b.Lock(&mut p, None, Some(&mut n))?;
                    h.write(std::slice::from_raw_parts(p, n as usize));
                    b.Unlock()?;
                }
                out.push((ts, s.GetSampleDuration().unwrap_or(0), if bytes { h.finish() } else { size }));
            }
            if end {
                return Ok(out);
            }
        }
    }
}

/// A frame's brightness may differ by this much on average (of 255), and each of its two
/// colours. In 20 whole files real copies stay below 13 and 4.
const MOST_OFF: f32 = 20.0;
const MOST_OFF_COLOUR: f32 = 10.0;
/// So much of what there is to see has to be there (`like`): in one frame, in three in a
/// row and in 2 seconds together. The worst of real copies, in the busiest fights at the fewest
/// bits, are at 0.43, 0.70 and 0.83; another picture is at 0.2, and 2 seconds at an
/// eighth of the bits at 0.6.
const LEAST_FRAME: f32 = 0.3;
const LEAST_THREE: f32 = 0.55;
const LEAST: f32 = 0.7;
/// So much where 2 seconds took under half the bits that were asked for. An encoder only
/// leaves bits unused where the picture is easy: real copies keep 0.98 there.
const LEAST_SPARED: f32 = 0.94;

/// A picture is compared in blocks: so many down, and as many across as make them
/// square. Each has so many points across and down, as if the picture had 360
/// lines: that is where mush shows, and a size of its own doesn't.
const DOWN: usize = 45;
const POINTS: usize = 8;
/// Every frame is looked at: so many rows of it, every second block. The next
/// frame shows others, and 30 of them the whole picture.
const ROWS: usize = 3;

/// What is seen of a picture: the brightness of every point, block by block,
/// then one colour of each block, then the other.
type Look = Vec<u8>;

/// Looks at pictures on the video card, a while after they came: whoever waits for
/// each one stands still, and long where Windows stretches short waits (`waits`).
struct Looks {
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
    /// The picture itself, without the lines that only fill up its last blocks.
    size: (u32, u32),
    /// Which of its lines and columns a point is made of, and how much of each.
    down: Vec<Point>,
    across: Vec<Point>,
    frames: usize,
    asked: std::collections::VecDeque<(ID3D11Texture2D, usize)>,
    free: Vec<ID3D11Texture2D>,
}

/// The first line (or column) that is part of a point, and the parts of that and
/// the next ones, of 256.
type Point = (usize, Vec<u32>);

/// Blocks across a picture of this size.
fn across((w, h): (u32, u32)) -> usize {
    ((w as usize * DOWN + h as usize / 2) / h.max(1) as usize).max(2)
}

/// `size` lines or columns made into so many points.
fn points(size: usize, of: usize) -> Vec<Point> {
    let edge = |i: usize| i as f64 * size as f64 / of as f64;
    let part = |i: usize| {
        let (a, b) = (edge(i), edge(i + 1));
        let (first, last) = (a as usize, ((b - 1e-6) as usize).min(size - 1));
        // Rounded, they still make up the whole.
        let upto = |p: usize| ((b.min(p as f64) - a).max(0.0) / (b - a) * 256.0).round() as u32;
        (first, (first..=last).map(|p| if p == last { 256 - upto(p) } else { upto(p + 1) - upto(p) }).collect())
    };
    (0..of).map(part).collect()
}

impl Looks {
    /// So many are on their way before the first is asked for.
    const BEHIND: usize = 6;

    /// `blocks`: across, as in the picture it's compared with.
    fn new(card: &IMFDXGIDeviceManager, size: (u32, u32), blocks: usize) -> Result<Self> {
        let dev = device(card)?;
        let (down, across) = (points(size.1 as usize, DOWN * POINTS), points(size.0 as usize, blocks * POINTS));
        Ok(Self { ctx: unsafe { dev.GetImmediateContext()? }, dev, size, down, across, frames: 0, asked: Default::default(), free: vec![] })
    }

    /// The rows looked at in a frame, and the line of the picture each one is copied from.
    fn rows(&self, frame: usize) -> [(usize, usize); ROWS] {
        std::array::from_fn(|i| {
            let row = frame * 4 % (DOWN / ROWS) + i * (DOWN / ROWS);
            (row, self.down[row * POINTS].0 & !1)
        })
    }

    /// Lines copied for a row: an even number, as the colours have half of them.
    fn lines(&self) -> usize {
        ((self.size.1 as usize * POINTS).div_ceil(DOWN * POINTS) + 3) & !1
    }

    /// Takes this one along, and gives back one from before once there are enough.
    fn take(&mut self, s: &IMFSample) -> Result<Option<Look>> {
        let lines = self.lines() as u32;
        unsafe {
            let (tex, at) = texture(s)?;
            let mut d = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut d);
            let new = || -> Result<ID3D11Texture2D> {
                let d = D3D11_TEXTURE2D_DESC { Height: lines * ROWS as u32, MipLevels: 1, ArraySize: 1, Usage: D3D11_USAGE_STAGING, BindFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, MiscFlags: 0, ..d };
                let mut t = None;
                self.dev.CreateTexture2D(&d, None, Some(&mut t))?;
                t.context("no room for a picture")
            };
            let to = self.free.pop().map_or_else(new, Ok)?;
            for (i, (_, line)) in self.rows(self.frames).into_iter().enumerate() {
                let area = D3D11_BOX { left: 0, top: line as u32, front: 0, right: d.Width, bottom: (line as u32 + lines).min(d.Height), back: 1 };
                self.ctx.CopySubresourceRegion(&to, 0, 0, i as u32 * lines, 0, &tex, at, Some(&area));
            }
            self.ctx.Flush();
            self.asked.push_back((to, self.frames));
            self.frames += 1;
        }
        if self.asked.len() > Self::BEHIND { self.next() } else { Ok(None) }
    }

    /// The oldest one still on its way.
    fn next(&mut self) -> Result<Option<Look>> {
        let Some((t, frame)) = self.asked.pop_front() else { return Ok(None) };
        let look = unsafe {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx.Map(&t, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let pitch = m.RowPitch as usize;
            // The brightness of every line, then the colours of every second one.
            let bytes = std::slice::from_raw_parts(m.pData as *const u8, pitch * (self.lines() * ROWS * 3 / 2));
            let look = self.look(bytes, pitch, frame);
            self.ctx.Unmap(&t, 0);
            look
        };
        self.free.push(t);
        Ok(Some(look))
    }

    /// `bytes`: the rows of that frame, one below the other, as NV12.
    fn look(&self, bytes: &[u8], pitch: usize, frame: usize) -> Look {
        let (lines, blocks) = (self.lines(), self.across.len() / POINTS);
        let (mut light, mut colours) = (Vec::with_capacity(ROWS * blocks / 2 * (POINTS * POINTS + 2)), [vec![], vec![]]);
        for (i, (row, first)) in self.rows(frame).into_iter().enumerate() {
            let down = &self.down[row * POINTS..][..POINTS];
            for block in ((frame + row) % 2..blocks).step_by(2) {
                let across = &self.across[block * POINTS..][..POINTS];
                for (y, ys) in down {
                    for (x, xs) in across {
                        let line = |(n, part): (usize, &u32)| bytes[(i * lines + y - first + n) * pitch + x..].iter().zip(xs).map(|(b, x)| *b as u32 * x).sum::<u32>() * part;
                        light.push((ys.iter().enumerate().map(line).sum::<u32>() >> 16) as u8);
                    }
                }
                let (y, x) = ((down[0].0 - first) / 2..=(down[POINTS - 1].0 - first) / 2, across[0].0 / 2..=across[POINTS - 1].0 / 2);
                for (c, colours) in colours.iter_mut().enumerate() {
                    let sum: u32 = y.clone().flat_map(|y| x.clone().map(move |x| (y, x))).map(|(y, x)| bytes[(lines * ROWS + i * lines / 2 + y) * pitch + x * 2 + c] as u32).sum();
                    colours.push((sum / (y.clone().count() * x.clone().count()) as u32) as u8);
                }
            }
        }
        light.into_iter().chain(colours.into_iter().flatten()).collect()
    }
}

/// Bytes of a look that are brightness.
fn light(look: &Look) -> usize {
    look.len() / (POINTS * POINTS + 2) * POINTS * POINTS
}

/// How much two pictures differ on average: in brightness, and in the colour that does most.
fn off(a: &Look, b: &Look) -> (f32, f32) {
    let part = |r: std::ops::Range<usize>| a[r.clone()].iter().zip(&b[r.clone()]).map(|(a, b)| a.abs_diff(*b) as u32).sum::<u32>() as f32 / r.len().max(1) as f32;
    let (n, blocks) = (light(a), light(a) / POINTS / POINTS);
    (part(0..n), part(n..n + blocks).max(part(n + blocks..a.len())))
}

/// How much of what there is to see in one picture is there in the other: 1 for all of
/// it, less where it's a blur or sits elsewhere. Added up over its blocks, and how
/// many those are: one that is about one shade has nothing to compare.
fn like(a: &Look, b: &Look) -> (f32, u32) {
    const N: f32 = (POINTS * POINTS) as f32;
    let (n, mut all) = (light(a), (0.0, 0));
    for (a, b) in a[..n].chunks(POINTS * POINTS).zip(b[..n].chunks(POINTS * POINTS)) {
        let (mut sa, mut sb, mut aa, mut bb, mut ab) = (0u32, 0u32, 0u32, 0u32, 0u32);
        for (a, b) in a.iter().zip(b).map(|(a, b)| (*a as u32, *b as u32)) {
            (sa, sb, aa, bb, ab) = (sa + a, sb + b, aa + a * a, bb + b * b, ab + a * b);
        }
        let (ma, mb) = (sa as f32 / N, sb as f32 / N);
        let (va, vb, both) = (aa as f32 / N - ma * ma, bb as f32 / N - mb * mb, ab as f32 / N - ma * mb);
        if va >= 25.0 {
            all = (all.0 + (2.0 * both + 20.0) / (va + vb + 20.0), all.1 + 1);
        }
    }
    all
}

/// One frame of two videos: `off` and `like`.
type Compared = ((f32, f32), (f32, u32));

/// How alike two videos are: each the worst there is, and from which frame on.
#[derive(Debug, Clone, Copy)]
struct Alike {
    /// The most a frame differs (`off`).
    light: (f32, usize),
    colour: (f32, usize),
    /// How much of what there is to see is there (`like`): in one frame, in three in a
    /// row, in 2 seconds, and in 2 seconds that took under half of their bits.
    frame: (f32, usize),
    three: (f32, usize),
    least: (f32, usize),
    spared: (f32, usize),
}

impl std::fmt::Display for Alike {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "alike {:.2} in the worst 2 s, {:.2} in the worst frame, which differ by {:.1} at most, colours by {:.1}", self.least.0, self.frame.0, self.light.0, self.colour.0)
    }
}

/// `times`: when the frames are shown (100 ns), `bytes`: how many each one takes in the
/// copy, `asked`: and how many it was asked to take.
fn alike(times: &[i64], frames: &[Compared], bytes: &[u64], asked: f64) -> Alike {
    let (all, none) = ((1.0, 0), (0.0, 0));
    let mut is = Alike { light: none, colour: none, frame: all, three: all, least: all, spared: all };
    let less = |a: &mut (f32, usize), b: f32, i: usize| if b < a.0 { *a = (b, i) };
    let more = |a: &mut (f32, usize), b: f32, i: usize| if b > a.0 { *a = (b, i) };
    // Where there is next to nothing to compare, nothing is missing either.
    let like = |frames: &[Compared]| {
        let (sum, n) = frames.iter().fold((0.0, 0), |a, f| (a.0 + f.1.0, a.1 + f.1.1));
        if n < 20 * frames.len().min(5) as u32 { 1.0 } else { sum / n as f32 }
    };
    let mut to = 0;
    for (i, f) in frames.iter().enumerate() {
        more(&mut is.light, f.0.0, i);
        more(&mut is.colour, f.0.1, i);
        less(&mut is.frame, like(&frames[i..=i]), i);
        if let Some(three) = frames.get(i..i + 3) {
            less(&mut is.three, like(three), i);
        }
        if i > 0 && to == frames.len() {
            continue; // the last 2 whole seconds began before
        }
        while to < frames.len() && times[to] - times[i] < 20_000_000 {
            to += 1;
        }
        let now = like(&frames[i..to]);
        less(&mut is.least, now, i);
        if (bytes[i..to].iter().sum::<u64>() as f64) < asked * (to - i) as f64 / 2.0 {
            less(&mut is.spared, now, i);
        }
    }
    is
}

impl Alike {
    /// An error if the copy isn't good enough to take the original's place.
    fn judge(self) -> Result<Self> {
        for ((off, i), most) in [(self.light, MOST_OFF), (self.colour, MOST_OFF_COLOUR)] {
            ensure!(off <= most, "frame {i} doesn't look the same: off by {off:.1}");
        }
        for ((like, i), least, what) in [(self.frame, LEAST_FRAME, "frame"), (self.three, LEAST_THREE, "3 frames"), (self.least, LEAST, "2 s"), (self.spared, LEAST_SPARED, "2 s with bits to spare")] {
            ensure!(like >= least, "it doesn't look the same from frame {i} on: {like:.2} alike ({what})");
        }
        Ok(self)
    }
}

/// An error unless `new` is `old` with fewer bits: the same frames at
/// the same times, all of them decoding and showing the same, and the very
/// same sound. `seen` is `old` as `write` saw it. How alike they are, for the log.
fn check(old: &Path, new: &Path, seen: &Seen, stop: &(dyn Fn() -> bool + Sync)) -> Result<Alike> {
    std::thread::scope(|s| {
        // Side by side: each goes through a whole file.
        let list = |path: &'static str, file, stream, bytes| s.spawn(move || samples(file, stream, bytes, stop).with_context(|| path));
        let (a, b, sound, sound_now) = (list("the original's frames", old, VIDEO, false), list("the copy's frames", new, VIDEO, false), list("the original's sound", old, AUDIO, true), list("the copy's sound", new, AUDIO, true));
        let shown = plays(new, seen, stop);
        let done = |t: std::thread::ScopedJoinHandle<Result<Vec<_>>>| t.join().unwrap_or_else(|_| bail!("a check crashed"));
        let (a, b, sound, sound_now) = (done(a)?, done(b)?, done(sound)?, done(sound_now)?);
        let (times, frames) = shown?;
        ensure!(!a.is_empty() && a.len() == b.len(), "{} frames became {}", a.len(), b.len());
        if let Some((x, y)) = a.iter().zip(&b).find(|(x, y)| (x.0, x.1) != (y.0, y.1)) {
            bail!("a frame moved: {:?} to {:?}", (x.0, x.1), (y.0, y.1));
        }
        ensure!(sound == sound_now, "the sound isn't the same");
        ensure!(times.len() == a.len() && frames.len() == a.len(), "{} of {} frames decode", times.len(), a.len());
        if let Some(n) = (0..a.len()).find(|&n| times[n] != a[n].0) {
            bail!("frame {n} moved to {}", times[n]);
        }
        let bytes: Vec<u64> = b.iter().map(|b| b.2).collect();
        alike(&times, &frames, &bytes, seen.asked).judge()
    })
}

/// When each frame of a copy is shown, all of them decoded and compared with
/// the original as `write` saw it: how much each differs (`off`, `like`).
fn plays(new: &Path, seen: &Seen, stop: &dyn Fn() -> bool) -> Result<(Vec<i64>, Vec<Compared>)> {
    let card = gpu()?;
    let r = decoded(new, &card, None)?;
    let (mut times, mut looks, mut all) = (Vec::new(), None, Vec::with_capacity(seen.looks.len()));
    let mut was = seen.looks.iter();
    let mut compare = |now: Option<Look>| -> Result<()> {
        let Some(now) = now else { return Ok(()) };
        let was = was.next().context("more frames than were seen")?;
        all.push((off(was, &now), like(was, &now)));
        Ok(())
    };
    loop {
        if stop() {
            bail!("stopped");
        }
        let (end, ts, s) = read(&r, VIDEO)?;
        if let Some(s) = s {
            times.push(ts);
            let looks = match &mut looks {
                Some(l) => l,
                None => {
                    // Some video cards cut lines off.
                    let now = shown(&r)?;
                    ensure!(now == seen.size, "the picture is {now:?}, not {:?}", seen.size);
                    looks.insert(Looks::new(&card, now, seen.blocks)?)
                }
            };
            compare(looks.take(&s)?)?;
        }
        if end {
            break;
        }
    }
    while let Some(l) = looks.as_mut().map(Looks::next).transpose()?.flatten() {
        compare(Some(l))?;
    }
    Ok((times, all))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn write(src: &Path, out: &Path, codec: Codec, size: (u32, u32), bits: u32, stop: &dyn Fn() -> bool) -> Result<Seen> {
        write_part(src, out, codec, size, bits, None, std::env::var_os("SHRINK_CARDS_WAY").is_none(), stop)
    }
    use crate::session::ChunkRef;
    use std::cell::Cell;

    /// As the app's window does it. Asked on its thread, the app closed at once
    /// for whoever had picked AV1.
    #[test]
    fn a_window_can_open_where_av1_was_asked_about() {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoUninitialize};
        std::thread::spawn(|| {
            let _ = av1_here();
            let window = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            assert!(window.is_ok(), "{window:?}");
            unsafe { CoUninitialize() };
        })
        .join()
        .unwrap();
    }

    /// Two read games of three files, the middle one theirs both. Long ago.
    /// Game `n`, read whole and with nothing in doubt.
    pub(crate) fn read_game(n: i64) -> Session {
        let mut s = crate::edit::saved::game();
        s.id = format!("game{n}");
        s.started_ms += n;
        (s.may_shrink, s.read_problem, s.hud_problem) = (true, None, None);
        (s.unread, s.unread_parts, s.footage_deleted) = (vec![], vec![], false);
        (s.art, s.results, s.rounds, s.looks, s.banners, s.reads) = (99, 99, 2, 1, 1, crate::postmatch::READS_VERSION);
        s
    }

    fn games(name: &str) -> (Store, [Session; 2]) {
        let dir = std::env::temp_dir().join(format!("finals_shrink_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::new(&dir).unwrap();
        let two = [0, 1].map(|n| {
            let mut s = read_game(n);
            s.chunks = [n, n + 1].map(|i| ChunkRef::new(format!("{i}.mp4"), i * 10_000, (i + 1) * 10_000)).into();
            s
        });
        for s in &two {
            assert!(wanted(&store, s), "{} is read", s.id);
            store.save_session(s).unwrap();
        }
        (store, two)
    }

    /// With no game too new.
    fn run(st: &Store, id: &str, to: &Target, uses: &InUse, stop: &dyn Fn() -> bool) -> Result<Outcome> {
        super::run(st, id, to, keeps(0), uses, stop)
    }

    fn keeps(n: usize) -> Sharp {
        Sharp { games: Some(n), saved: true }
    }

    fn wanted(st: &Store, s: &Session) -> bool {
        super::wanted(s, &Stay::new(st, std::slice::from_ref(s), keeps(0)))
    }

    fn better() -> Target {
        Shrink::Better.target().unwrap()
    }

    /// A smaller picture too, with bits enough for the test's own.
    const LOWER: Target = Target { lines: Some(128), fps: 10.0, bits: 100_000, av1: None };

    fn copies(st: &Store, files: &[&str]) -> Vec<Copy> {
        files
            .iter()
            .map(|f| {
                let new = st.chunk_path(&format!("{f}{HALF_MADE}"));
                std::fs::write(&new, b"small").unwrap();
                Copy { file: f.to_string(), new: Some(new), bits: 7 }
            })
            .collect()
    }

    fn videos(st: &Store) {
        for i in 0..3 {
            crate::postmatch::unread_tests::video(&st.chunk_path(&format!("{i}.mp4")), 10, 1_000_000, 20);
        }
    }

    /// When a video's frames are shown (100 ns).
    pub(crate) fn times(f: &Path) -> Vec<i64> {
        samples(f, VIDEO, false, &|| false).unwrap().iter().map(|s| s.0).collect()
    }

    /// Frame `i` of one video is frame `j` of the other, and not the next one.
    pub(crate) fn same_picture(a: &Path, i: usize, b: &Path, j: usize) {
        let card = gpu().unwrap();
        let look = |f: &Path, n: usize| {
            let (r, mut at) = (decoded(f, &card, None).unwrap(), 0);
            loop {
                if let Some(s) = read(&r, VIDEO).unwrap().2 {
                    if at == n {
                        let size = shown(&r).unwrap();
                        let mut looks = Looks::new(&card, size, across(size)).unwrap();
                        looks.take(&s).unwrap();
                        return looks.next().unwrap().unwrap();
                    }
                    at += 1;
                }
            }
        };
        let off = |x: &[u8], y: &[u8]| x.iter().zip(y).map(|(x, y)| x.abs_diff(*y) as u32).sum::<u32>();
        let b = look(b, j);
        assert!(off(&look(a, i), &b) * 2 < off(&look(a, i + 1), &b), "{} {}", off(&look(a, i), &b), off(&look(a, i + 1), &b));
    }

    fn shown_sizes(st: &Store) -> Vec<(u32, u32)> {
        (0..3).map(|i| picture(&st.chunk_path(&format!("{i}.mp4"))).map(|p| (p.0, p.1)).unwrap()).collect()
    }

    fn sizes(st: &Store) -> Vec<u64> {
        (0..3).map(|i| std::fs::metadata(st.chunk_path(&format!("{i}.mp4"))).map(|m| m.len()).unwrap_or(0)).collect()
    }

    fn files(st: &Store) -> usize {
        std::fs::read_dir(st.chunks_dir()).unwrap().flatten().filter(|f| f.path().extension().is_none_or(|x| x != "json")).count()
    }

    #[test]
    fn only_a_game_read_whole_is_made_smaller() {
        let (st, [s, _]) = games("whole");
        let but = |f: &dyn Fn(&mut Session)| {
            let mut s = s.clone();
            f(&mut s);
            wanted(&st, &s)
        };
        assert!(but(&|_| {}));
        assert!(!but(&|s| s.may_shrink = false), "recorded while it was off");
        assert!(!but(&|s| s.rounds = 0), "not read yet");
        assert!(!but(&|s| s.looks = 0), "close looks still to come");
        assert!(!but(&|s| s.ended_ms = None));
        assert!(!but(&|s| s.read_problem = Some("x".into())));
        assert!(!but(&|s| s.unread = vec![(s.chunks[0].start_ms, s.chunks[0].start_ms + 1)]));
        // Nothing was recorded there: seen on 5 of the owner's 34 games, each
        // stopped 10 s after its end where the read looks for 20.
        assert!(but(&|s| s.unread = s.chunks.iter().map(|c| c.end_ms).max().map(|end| (end, end + 10_000)).into_iter().collect()));
        assert!(!but(&|s| s.unread_parts = vec!["x".into()]));
        assert!(!but(&|s| s.footage_deleted = true));
        assert!(!but(&|s| s.kept = true));
        assert!(!but(&|s| s.chunks.iter_mut().for_each(|c| c.shrunk = Some(1))), "done already");
        // A report from before the mark existed doesn't have it.
        let old = serde_json::to_value(&s).unwrap();
        let without = |mut v: serde_json::Value| {
            v.as_object_mut().unwrap().remove("may_shrink");
            serde_json::from_value::<Session>(v).unwrap()
        };
        assert!(!without(old).may_shrink);
        let _ = std::fs::remove_dir_all(&st.root);
    }

    #[test]
    fn a_file_in_use_or_of_a_game_still_to_be_read_keeps_its_original() {
        let (st, [a, b]) = games("in_use");
        let uses = InUse::default();
        let swap = |file: &str| uses.swap(&st, &copies(&st, &[file]), keeps(0)).unwrap();
        for i in 0..3 {
            std::fs::write(st.chunk_path(&format!("{i}.mp4")), b"original").unwrap();
        }
        // Shown in the window, or being saved: also when it's the other game's.
        *uses.open.lock() = Some(b.id.clone());
        assert!(!swap("1.mp4"));
        *uses.open.lock() = None;
        *uses.saving.lock() = vec!["another".into(), a.id.clone()];
        assert!(!swap("1.mp4"));
        uses.saving.lock().clear();
        // The other game isn't read yet.
        st.edit(&b.id, |s| Ok(s.rounds = 0)).unwrap();
        assert!(!swap("1.mp4"));
        assert_eq!(sizes(&st), [8, 8, 8]);
        assert!(swap("0.mp4"));
        st.edit(&b.id, |s| Ok(s.rounds = 2)).unwrap();
        // Both reports say so.
        assert!(swap("1.mp4"));
        assert_eq!(sizes(&st), [5, 5, 8]);
        assert_eq!(st.load_session(&b.id).unwrap().chunks[0].shrunk, Some(7));
        assert!(!wanted(&st, &st.load_session(&a.id).unwrap()));
        // Deleted meanwhile: the copy doesn't bring it back.
        std::fs::remove_file(st.chunk_path("2.mp4")).unwrap();
        assert!(!swap("2.mp4"));
        assert!(!st.chunk_path("2.mp4").exists());
        let _ = std::fs::remove_dir_all(&st.root);
    }

    #[test]
    fn stopped_partway_the_game_stays_as_it_was_and_is_done_later() {
        let (st, [a, b]) = games("stopped");
        for i in 0..3 {
            crate::postmatch::unread_tests::video(&st.chunk_path(&format!("{i}.mp4")), if i == 1 { 120 } else { 10 }, 1_000_000, 20);
        }
        let (uses, whole) = (InUse::default(), sizes(&st));
        // The game starts when one of the two made at once is done. Mostly the
        // short one, but the video card decides, and it can be both.
        let made = || std::fs::read_dir(st.chunks_dir()).unwrap().flatten().map(|f| f.path()).filter(|f| f.to_string_lossy().ends_with(MADE)).collect::<Vec<_>>();
        let stop = || !made().is_empty();
        assert_eq!(run(&st, &a.id, &better(), &uses, &stop).unwrap(), Outcome { changed: false, left: Left::Stopped });
        assert_eq!(sizes(&st), whole, "the first file has changed, though the game isn't done");
        let when = |f: &std::path::Path| std::fs::metadata(f).unwrap().modified().unwrap();
        // Each copy that is done, by the file it is of ("0.mp4.128x72-...").
        let done: Vec<_> = made().iter().map(|f| (format!("{}.mp4", f.file_name().unwrap().to_string_lossy().split('.').next().unwrap()), when(f))).collect();
        assert!((1..=2).contains(&done.len()), "{done:?}");
        assert_eq!(files(&st), 3 + done.len(), "the copy that is done stays, the half-made one doesn't");
        // The app closes and starts again: still there, unless its game went.
        st.prune_empty_chunks();
        assert_eq!(made().len(), done.len());
        assert_eq!(run(&st, &a.id, &better(), &uses, &|| false).unwrap(), Outcome { changed: true, left: Left::Nothing });
        for (file, at) in &done {
            assert_eq!(when(&st.chunk_path(file)), *at, "{file} was made twice");
        }
        let part = sizes(&st);
        assert!(part[0] * 2 < whole[0] && part[1] * 2 < whole[1] && part[2] == whole[2], "{whole:?} {part:?}");
        assert_eq!(files(&st), 3, "no original left");
        run(&st, &b.id, &better(), &uses, &|| false).unwrap();
        assert_eq!(sizes(&st)[1], part[1]);
        assert!(sizes(&st).iter().zip(&whole).all(|(a, b)| a * 2 < *b));
        // Nothing else about the reports changed.
        for was in [a, b] {
            let mut now = st.load_session(&was.id).unwrap();
            assert!(now.chunks.iter().all(|c| c.shrunk.is_some()) && !wanted(&st, &now));
            now.chunks.iter_mut().for_each(|c| c.shrunk = None);
            assert_eq!(serde_json::to_value(&now).unwrap(), serde_json::to_value(&was).unwrap());
        }
        let _ = std::fs::remove_dir_all(&st.root);
    }

    /// Another size was picked, or none, when all its copies were done: none of
    /// them takes an original's place, then or with the new size.
    #[test]
    fn stopped_when_all_is_made_the_copies_of_that_size_are_not_used() {
        let (st, [a, _]) = games("other_size");
        videos(&st);
        let whole = sizes(&st);
        let made = || std::fs::read_dir(st.chunks_dir()).unwrap().flatten().filter(|f| f.file_name().to_string_lossy().ends_with(MADE)).count();
        assert_eq!(run(&st, &a.id, &better(), &InUse::default(), &|| made() == 2).unwrap(), Outcome { changed: false, left: Left::Stopped });
        assert_eq!((sizes(&st), made()), (whole, 2));
        assert!(run(&st, &a.id, &LOWER, &InUse::default(), &|| false).unwrap().changed);
        assert_eq!(shown_sizes(&st), [(212, 128), (212, 128), (320, 192)]);
        let _ = std::fs::remove_dir_all(&st.root);
    }

    /// No room now is for later, and says nothing about the encoder; what won't
    /// open, or a report that can't be read may need, isn't tried again.
    #[test]
    fn what_is_left_says_whether_to_try_again() {
        let (st, [a, b]) = games("left");
        videos(&st);
        let left = |id: &str| run(&st, id, &LOWER, &InUse::default(), &|| false).unwrap().left;
        let length = |ms: i64| drop(st.edit(&a.id, |s| Ok(s.chunks[0].end_ms = ms)).unwrap());
        length(1_000_000_000_000);
        assert_eq!(left(&a.id), Left::Later, "its copy would take more than any drive has");
        length(10_000);
        let hurt = st.session_path("2020-01-01_00-00-00");
        std::fs::write(&hurt, br#"{"chunks":[{"file":"1.mp4""#).unwrap();
        assert_eq!(left(&a.id), Left::Failed);
        std::fs::remove_file(&hurt).unwrap();
        assert_eq!(left(&a.id), Left::Nothing);
        std::fs::write(st.chunk_path("2.mp4"), b"not a video").unwrap();
        assert_eq!(left(&b.id), Left::Failed);
        let _ = std::fs::remove_dir_all(&st.root);
    }

    #[test]
    fn a_picture_that_cant_be_made_our_way_is_made_the_cards() {
        let tried = std::cell::RefCell::new(Vec::new());
        let make = |sharp: bool| {
            tried.borrow_mut().push(sharp);
            ensure!(!sharp, "no");
            Ok(1)
        };
        assert!(sharp_or_else(true, &|| true, &make).is_err(), "stopped: not once more");
        assert!(sharp_or_else(true, &|| false, &|_| bail!("neither") as Result<()>).is_err());
        assert!(!SCALER_FAILED.load(Ordering::Relaxed), "it isn't to blame");
        assert_eq!(sharp_or_else(false, &|| false, &make).unwrap(), 1);
        assert_eq!(*tried.borrow(), [true, false]);
        assert_eq!(sharp_or_else(true, &|| false, &make).unwrap(), 1);
        assert_eq!(*tried.borrow(), [true, false, true, false]);
        SCALER_FAILED.store(false, Ordering::Relaxed);
    }

    /// Our own way gives the same picture as the card's: nothing moved, all its colours.
    #[test]
    fn made_smaller_our_own_way_it_shows_the_same() {
        let dir = std::env::temp_dir().join(format!("finals_shrink_scale_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let [a, ours, cards] = ["a.mp4", "ours.mp4", "cards.mp4"].map(|f| dir.join(f));
        crate::postmatch::unread_tests::video(&a, 10, 1_000_000, 20);
        let make = |to: &Path, sharp| {
            let seen = write_part(&a, to, Codec::H264, (480, 270), 2_000_000, None, sharp, &|| false).unwrap();
            assert_eq!(seen.size, (480, 270));
            check(&a, to, &seen, &|| false).unwrap()
        };
        let (ours, cards) = (make(&ours, true), make(&cards, false));
        assert!(ours.light.0.max(ours.colour.0) < 6.0, "{ours} {cards}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A copy with next to no bits: its sound and its times are all there, and it
    /// would have taken the recording's place for good.
    #[test]
    fn a_mushy_copy_is_refused() {
        let dir = std::env::temp_dir().join(format!("finals_shrink_mush_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let [a, good, mush] = ["a.mp4", "good.mp4", "mush.mp4"].map(|f| dir.join(f));
        crate::postmatch::unread_tests::video_sized(&a, 10, 6_000_000, 30, (640, 360));
        let make = |to: &Path, bits| {
            let seen = write(&a, to, Codec::H264, (640, 360), bits, &|| false).unwrap();
            (check(&a, to, &seen, &|| false), plays(to, &seen, &|| false).unwrap(), seen)
        };
        let (is, (times, fine), _) = make(&good, 5_000_000);
        is.unwrap();
        let (is, (_, bad), _) = make(&mush, 60_000);
        let why = is.unwrap_err().to_string();
        assert!(why.contains("look the same"), "{why}");
        // Nor one that is only like that for 2 seconds.
        let part: Vec<Compared> = (0..times.len()).map(|i| if (40..60).contains(&i) { bad[i] } else { fine[i] }).collect();
        let bytes = vec![5_000_000 / 80; times.len()];
        alike(&times, &fine, &bytes, 5e6 / 80.0).judge().unwrap();
        assert!(alike(&times, &part, &bytes, 5e6 / 80.0).judge().is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_may_be_missing_from_a_copy() {
        // 30 frames a second for 10 seconds, of 1000 bytes as was asked for.
        let times: Vec<i64> = (0..300).map(|i| i * 333_333).collect();
        let is = |like: &dyn Fn(usize) -> f32, bytes: &dyn Fn(usize) -> u64| {
            let frames: Vec<Compared> = (0..300).map(|i| ((3.0, 1.0), (like(i) * 100.0, 100))).collect();
            alike(&times, &frames, &(0..300).map(bytes).collect::<Vec<_>>(), 1000.0)
        };
        let ok = |a: Alike| a.judge().is_ok();
        assert!(ok(is(&|i| if i % 4 == 0 { 0.45 } else { 0.95 }, &|_| 1000)), "a busy fight at the fewest bits");
        assert!(ok(is(&|_| 0.98, &|_| 200)), "a calm one that takes few");
        assert!(!ok(is(&|_| 0.65, &|_| 1000)) && !ok(is(&|_| 0.9, &|_| 400)), "mush, and mush with bits to spare");
        // Only for two seconds, wherever they are, the end included.
        for at in [0, 100, 240] {
            assert!(!ok(is(&|i| if (at..at + 60).contains(&i) { 0.65 } else { 0.99 }, &|_| 1000)), "{at}");
            assert!(!ok(is(&|i| if (at..at + 60).contains(&i) { 0.9 } else { 0.99 }, &|i| if (at..at + 60).contains(&i) { 100 } else { 1200 })), "{at}");
        }
        // One frame of something else, and three that sit a little to the side.
        assert!(!ok(is(&|i| if i == 77 { 0.2 } else { 0.99 }, &|_| 1000)));
        assert!(!ok(is(&|i| if (77..80).contains(&i) { 0.4 } else { 0.99 }, &|_| 1000)));
        // Black, or one shade: nothing to compare.
        let dark: Vec<Compared> = vec![((1.0, 1.0), (0.0, 0)); 300];
        assert!(ok(alike(&times, &dark, &[10; 300], 1000.0)));
        // Half the frames were never recorded: the ones there took what was asked for.
        let few: Vec<i64> = times.iter().map(|t| t * 2).collect();
        assert!(ok(alike(&few, &[((3.0, 1.0), (90.0, 100)); 300], &[900; 300], 1000.0)));
    }

    /// The same points, whatever the size: also where a line of one is part of two.
    #[test]
    fn a_picture_of_any_size_has_the_same_points() {
        for (size, of) in [(1080, 360), (720, 360), (1440, 360), (900, 360), (768, 360), (192, 360), (1366, 640), (3440, 856)] {
            let all = points(size, of);
            // Brighter from line to line, so a point says where it is.
            let at: Vec<f64> = all.iter().map(|(first, parts)| parts.iter().enumerate().map(|(i, p)| (first + i) as f64 * *p as f64).sum::<f64>() / 256.0).collect();
            for (i, at) in at.iter().enumerate() {
                let should = (i as f64 + 0.5) * size as f64 / of as f64 - 0.5;
                assert!((at - should).abs() < 0.51, "{size} {i}: {at} {should}");
            }
            assert!(all.iter().all(|(first, p)| p.iter().sum::<u32>() == 256 && first + p.len() <= size));
        }
        assert_eq!([(1920, 1080), (1280, 720), (3440, 1440), (320, 192)].map(across), [80, 80, 108, 75]);
    }

    #[test]
    fn a_copy_that_isnt_the_same_video_is_refused() {
        let dir = std::env::temp_dir().join(format!("finals_shrink_check_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let [a, b, short] = ["a.mp4", "b.mp4", "short.mp4"].map(|f| dir.join(f));
        crate::postmatch::unread_tests::video(&a, 10, 1_000_000, 20);
        crate::postmatch::unread_tests::video(&short, 9, 1_000_000, 20);
        let mut seen = write(&a, &b, Codec::H264, (320, 192), 100_000, &|| false).unwrap();
        check(&a, &b, &seen, &|| false).unwrap();
        // Another picture at the same times.
        let same = seen.looks.clone();
        seen.looks = seen.looks.iter().map(|p| p.iter().map(|x| x ^ 0x40).collect()).collect();
        assert!(check(&a, &b, &seen, &|| false).unwrap_err().to_string().contains("look the same"));
        // The same one in other colours.
        seen.looks = same.iter().map(|p| p.iter().enumerate().map(|(i, x)| if i < light(p) { *x } else { x ^ 0x10 }).collect()).collect();
        assert!(check(&a, &b, &seen, &|| false).unwrap_err().to_string().contains("look the same"));
        seen.looks = same;
        assert!(check(&a, &short, &seen, &|| false).unwrap_err().to_string().contains("frames became"));
        // Lines cut off, as one maker's encoder did.
        let size = std::mem::replace(&mut seen.size, (640, 352));
        assert!(check(&a, &b, &seen, &|| false).unwrap_err().to_string().contains("the picture is"));
        seen.size = size;
        // Its end never reached the disk.
        let v = std::fs::read(&b).unwrap();
        std::fs::write(&b, &v[..v.len() / 2]).unwrap();
        assert!(check(&a, &b, &seen, &|| false).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bigger_and_smoother_pictures_get_more_bits() {
        let t = better();
        assert_eq!(t.bits((1920, 1080), 30.0), 8_000_000);
        assert_eq!(t.bits((1920, 1080), 60.0), 12_000_000);
        assert_eq!(t.bits((1920, 1080), 120.0), 18_000_000);
        assert_eq!(t.bits((2560, 1440), 30.0), 14_222_222);
        // Picked for 720p at 60: that is what such a picture gets.
        let t = Target { lines: Some(720), fps: 60.0, bits: 12_000_000, av1: None };
        assert_eq!((t.size(1920, 1080), t.bits((1280, 720), 60.0)), ((1280, 720), 12_000_000));
        assert_eq!(t.bits((1280, 720), 30.0), 8_000_000, "an older game at 30");
        assert_eq!(t.size(3440, 1440), (1720, 720));
        assert_eq!((t.size(1280, 720), t.size(640, 480)), ((1280, 720), (640, 480)), "never blown up");
    }

    /// What Settings says an hour takes: never more than it was recorded with.
    #[test]
    fn an_hour_takes_what_the_picked_size_does() {
        let (p, low) = (crate::settings::Quality::Hd30.preset(), Target { lines: Some(720), fps: 30.0, bits: 4_000_000, av1: None });
        assert_eq!(gb_per_hour_after(p, None), p.gb_per_hour());
        assert!((gb_per_hour_after(p, Some(&low)) - 1.872).abs() < 0.001);
        assert_eq!(gb_per_hour_after(p, Some(&Target { lines: Some(1080), bits: 16_000_000, ..low })), p.gb_per_hour());
    }

    fn a_piece(h: u32, mbps: f64, done: bool) -> Piece {
        Piece { file: String::new(), len_ms: 1, size: (h * 16 / 9, h), fps: 30.0, bits: mbps * 1e6, done }
    }

    #[test]
    fn a_game_never_changes_its_size_partway() {
        let t = Target { lines: Some(720), fps: 30.0, bits: 8_000_000, av1: None };
        let small = Some((1280, 720));
        // A quiet file has few bits already, but it goes along with the rest.
        assert_eq!([a_piece(1080, 16.0, false), a_piece(1080, 3.0, false)].map(|p| plan(&p, &t)), [small, small]);
        assert_eq!([a_piece(1080, 16.0, false), a_piece(720, 8.0, true)].map(|p| plan(&p, &t)), [small, None]);
        assert_eq!([a_piece(1080, 16.0, false), a_piece(1080, 8.0, true)].map(|p| plan(&p, &t)), [small, None], "never a second time");
        // The size stays: each file by its own bits.
        let t = Target { lines: Some(1080), ..t };
        assert_eq!([a_piece(1080, 16.0, false), a_piece(1080, 3.0, false), a_piece(1080, 16.0, true)].map(|p| plan(&p, &t)), [Some((1920, 1080)), None, None]);
        // 1080p as AV1: a third less than recorded is worth it, by its own bits.
        if can_av1() {
            let t = Target { bits: 16_000_000, av1: Some(10_666_666), ..t };
            assert_eq!([a_piece(1080, 14.8, false), a_piece(1080, 13.0, false)].map(|p| plan(&p, &t)), [Some((1920, 1080)), None]);
        }
    }

    /// The video card short of something for a moment isn't AV1 going wrong: that
    /// one is made again by itself, and only a second time counts.
    #[test]
    fn a_copy_that_fails_once_is_made_again_by_itself() {
        let pieces: Vec<Piece> = (0..6).map(|i| Piece { file: format!("{i}.mp4"), len_ms: 1000, size: (424, 256), fps: 30.0, bits: 1e6, done: false }).collect();
        let work: Vec<_> = pieces.iter().map(|p| (p, (212, 128))).collect();
        for (at_once, fails, fine) in [(2, 1, true), (4, 1, true), (1, 1, true), (2, 2, false)] {
            let (tries, busy, most) = (parking_lot::Mutex::new(vec![0; 6]), AtomicUsize::new(0), AtomicUsize::new(0));
            let res = make_all("again", at_once, &work, &|p, _, _| {
                let i: usize = p.file[..1].parse()?;
                let n = { let mut t = tries.lock(); t[i] += 1; t[i] };
                let now = busy.fetch_add(1, Ordering::Relaxed) + 1;
                if i == 2 && n > 1 {
                    most.fetch_max(now, Ordering::Relaxed);
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
                busy.fetch_sub(1, Ordering::Relaxed);
                ensure!(i != 2 || n > fails, "short of memory");
                Ok(())
            }, &|| false);
            assert_eq!(res.is_ok(), fine, "{at_once} {fails}");
            assert_eq!((tries.lock()[2], most.load(Ordering::Relaxed)), (2, 1), "again once, with nothing else at work");
            if fine {
                assert_eq!(*tries.lock(), [1, 1, 2, 1, 1, 1]);
            } else {
                assert!(res.unwrap_err().to_string().contains("short of memory"));
            }
            assert!(now().is_none());
        }
    }

    /// The newest games stay as recorded, with the file one shares with the game
    /// before it; each new game lets one more go.
    #[test]
    fn the_newest_games_stay_as_recorded() {
        let (st, [a, b]) = games("newest");
        videos(&st);
        let (uses, whole) = (InUse::default(), sizes(&st));
        let run = |id: &str, sharp| super::run(&st, id, &LOWER, keeps(sharp), &uses, &|| false).unwrap();
        let due = |sharp| due(&st, &st.list_sessions(), keeps(sharp));
        assert_eq!((due(3), due(2), due(1), due(0)), (vec![], vec![], vec![a.id.clone()], vec![a.id.clone(), b.id.clone()]));
        assert_eq!((run(&a.id, 2), run(&b.id, 1)), (Outcome::default(), Outcome::default()));
        assert_eq!(run(&a.id, 1), Outcome { changed: true, left: Left::Nothing });
        let now = sizes(&st);
        assert!(now[0] < whole[0] && now[1..] == whole[1..], "{whole:?} {now:?}");
        assert_eq!(due(1), Vec::<String>::new(), "the rest of it waits for the next game");
        // Without video or rounds it's none of them.
        let mut c = read_game(2);
        (c.chunks, c.matches) = (vec![ChunkRef::new("9.mp4", 90_000, 95_000)], vec![]);
        st.save_session(&c).unwrap();
        assert_eq!(due(1), Vec::<String>::new());
        c.matches = a.matches.clone();
        st.save_session(&c).unwrap();
        assert_eq!(due(1), [a.id.clone(), b.id.clone()]);
        assert_eq!(run(&b.id, 1), Outcome { changed: true, left: Left::Nothing });
        assert!(sizes(&st).iter().zip(&whole).all(|(a, b)| a < b));
        assert_eq!(due(1), Vec::<String>::new());
        // Kept, or not read yet: what the other shares with it stays too.
        let (st, [a, b]) = games("newest_kept");
        for (f, n) in [(&(|s: &mut Session| s.kept = true) as &dyn Fn(&mut Session), 1), (&|s| (s.kept, s.rounds) = (false, 0), 1), (&|s| s.rounds = 2, 2)] {
            st.edit(&b.id, |s| Ok(f(s))).unwrap();
            assert_eq!(super::due(&st, &st.list_sessions(), keeps(0)).len(), n);
            let stay = Stay::new(&st, &st.list_sessions(), keeps(0));
            assert_eq!(a.chunks.iter().map(|c| stay.has(c)).collect::<Vec<_>>(), [false, n == 1]);
        }
        let _ = std::fs::remove_dir_all(&st.root);
    }

    /// So do the best moments of any game, with room to move their clips; not
    /// the ones after those, nor one with a thumb down.
    #[test]
    fn the_best_moments_stay_as_recorded() {
        let (st, _) = games("top");
        let (mut s, fights) = (read_game(5), crate::moments::tests::fights(5));
        (s.started_ms, s.ended_ms, s.matches, s.next_event_id) = (0, fights.ended_ms, fights.matches, fights.next_event_id);
        let all = st.moments(&s);
        assert_eq!(all.len(), 5);
        let (from, to) = (0, 900_000);
        s.chunks = (0..(to - from) / 5_000).map(|i| ChunkRef::new(format!("t{i}.mp4"), from + i * 5_000, from + (i + 1) * 5_000)).collect();
        let stays = |s: &Session, at: i64| Stay::new(&st, std::slice::from_ref(s), keeps(0)).has(s.chunks.iter().find(|c| (c.start_ms..c.end_ms).contains(&at)).unwrap());
        for m in &all[..3] {
            assert!([m.start_ms - 14_000, m.start_ms, m.at_ms, m.end_ms - 1, m.end_ms + 14_000].iter().all(|&t| stays(&s, t)), "{}", m.title);
        }
        let far = |t: i64| all[..3].iter().all(|m| t < m.start_ms - 20_000 || t > m.end_ms + 20_000);
        assert!(s.chunks.iter().filter(|c| far(c.start_ms)).count() > 10 && s.chunks.iter().filter(|c| far(c.start_ms)).all(|c| !stays(&s, c.start_ms)));
        // With the switch off: until another day is played on, however many games
        // the same one has; then only what was saved.
        let later = |ms: i64| Session { started_ms: ms, chunks: vec![ChunkRef::new("later.mp4", ms, ms + 1)], ..read_game(6) };
        let small = |s: &Session, next: i64, saved: bool| {
            let stay = Stay::new(&st, &[s.clone(), later(next)], Sharp { games: None, saved });
            assert!(!stay.has(&later(next).chunks[0]), "the newest game isn't whole");
            all.iter().map(|m| stay.has(s.chunks.iter().find(|c| (c.start_ms..c.end_ms).contains(&m.at_ms)).unwrap())).collect::<Vec<_>>()
        };
        let (soon, day) = (3_600_000, 86_400_000);
        s.started_ms = day / 2; // noon somewhere: an hour later is the same day there but near six
        while evening(s.started_ms) != evening(s.started_ms + 2 * soon) {
            s.started_ms += soon;
        }
        assert_eq!(small(&s, s.started_ms + soon, false), [true, true, true, false, false]);
        assert_eq!(small(&s, s.started_ms + day, true), [false; 5]);
        let mut saved = s.clone();
        crate::moments::mark(&mut saved, &all, all[1].at_ms, true, 0).unwrap();
        assert!(small(&saved, s.started_ms + day, true)[1], "saved: as recorded for good");
        assert_eq!(small(&saved, s.started_ms + day, false), [false; 5], "or small like the rest");
        assert!(small(&saved, s.started_ms + soon, false)[1], "but not while there is time to export it");
        s.started_ms = 0;
        // One that is among the best only once its copy is made: asked again.
        let file = s.chunks.iter().find(|c| (c.start_ms..c.end_ms).contains(&all[3].at_ms)).unwrap().file.clone();
        assert!(!stays(&s, all[3].at_ms));
        std::fs::write(st.chunk_path(&file), b"original").unwrap();
        st.save_session(&s).unwrap();
        let swap = || InUse::default().swap(&st, &copies(&st, &[&file]), keeps(0)).unwrap();
        let was = s.clone();
        crate::moments::mark(&mut s, &all, all[0].at_ms, false, -1).unwrap();
        st.save_session(&s).unwrap();
        assert!(!swap());
        assert_eq!(std::fs::read(st.chunk_path(&file)).unwrap(), b"original");
        st.save_session(&was).unwrap();
        assert!(swap());
        assert!(stays(&s, all[3].at_ms) && (!far(all[0].at_ms) || !stays(&s, all[0].at_ms)));
        let _ = std::fs::remove_dir_all(&st.root);
    }

    /// A saved highlight plays from the video as it was recorded, in a game of
    /// another size; no longer saved, it goes along with the rest.
    #[test]
    fn the_video_of_a_saved_highlight_stays_as_recorded() {
        let (st, [a, b]) = games("highlight");
        videos(&st);
        let (uses, whole) = (InUse::default(), sizes(&st));
        // With the room after it, it ends in the first file: the second game has
        // no part in it.
        let mark = crate::moments::Mark { at_ms: -20_000, start_ms: -24_000, end_ms: -6_000, round: 0, title: "Yoink".into(), detail: String::new(), saved: true, vote: 0, name: None, sorts: vec![], let_go: false, by_app: false, missed: false, no_star: false, from_ms: None };
        st.edit(&a.id, |s| Ok(s.marks = vec![mark])).unwrap();
        assert_eq!(run(&st, &a.id, &LOWER, &uses, &|| false).unwrap(), Outcome { changed: true, left: Left::Nothing });
        let now = sizes(&st);
        assert!(now[0] == whole[0] && now[1] < whole[1] && now[2] == whole[2], "{whole:?} {now:?}");
        let s = st.load_session(&a.id).unwrap();
        assert_eq!(s.chunks.iter().map(|c| c.shrunk.is_some()).collect::<Vec<_>>(), [false, true]);
        assert!(!wanted(&st, &s) && wanted(&st, &st.load_session(&b.id).unwrap()), "only the second game's own file is left");
        // The whole game still goes into one video.
        let out = st.root.join("out.mp4");
        let parts = crate::clip::parts(&(0..2).map(|i| (st.chunk_path(&format!("{i}.mp4")), i * 10_000, (i + 1) * 10_000)).collect::<Vec<_>>(), i64::MIN, i64::MAX);
        crate::export::write(&parts, &out, &mut |_| {}, &|| false).unwrap();
        assert_eq!(samples(&out, VIDEO, false, &|| false).unwrap().len(), 200);
        st.edit(&a.id, |s| { s.marks[0].saved = false; Ok(()) }).unwrap();
        for s in [&a, &b] {
            assert_eq!(run(&st, &s.id, &LOWER, &uses, &|| false).unwrap(), Outcome { changed: true, left: Left::Nothing });
        }
        assert_eq!((shown_sizes(&st), files(&st)), (vec![(212, 128); 3], 3));
        let _ = std::fs::remove_dir_all(&st.root);
    }

    thread_local! {
        /// What `free_bytes` answers, the last one first.
        pub(super) static FREE: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(vec![]) };
    }

    /// Something else fills the drive while the copies are made. That was taken for a fault
    /// of AV1, off until the app's next start, or of the game, left as it was until then.
    #[test]
    fn a_drive_that_fills_up_partway_is_nobodys_fault() {
        let (st, [a, _]) = games("fills_up");
        videos(&st);
        let held = in_the_way(&st, "0.mp4");
        let (uses, whole) = (InUse::default(), sizes(&st));
        FREE.set(vec![1_000_000, u64::MAX]);
        assert_eq!(run(&st, &a.id, &LOWER, &uses, &|| false).unwrap(), Outcome { changed: false, left: Left::Later });
        assert!(sizes(&st) == whole && FREE.take().is_empty() && !Tries::file(&st).exists());
        // With room, the same error is one.
        assert_eq!(run(&st, &a.id, &LOWER, &uses, &|| false).unwrap().left, Left::Failed);
        drop(held);
        let _ = std::fs::remove_dir_all(&st.root);
        // AV1 failed there, and H.264 is put off too.
        let failed = AtomicBool::new(false);
        let put_off = |c: Codec| if c == Codec::Av1 { bail!("the drive is full") } else { Ok(false) };
        assert!(!make_or_else(Codec::Av1, &put_off, &|| false, &failed).unwrap() && !failed.into_inner(), "AV1 isn't to blame");
    }

    /// Another program holds the file this one's copy is written into: that fails.
    fn in_the_way(st: &Store, file: &str) -> std::fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new().write(true).create(true).share_mode(0).open(st.chunk_path(&format!("{file}{HALF_MADE}"))).unwrap()
    }

    /// Noted as one that is being tried.
    pub(crate) fn tried(store: &Store, id: &str, to: &Target) {
        let mut t = Tries::read(store, to);
        t.note(store, id, t.of(id) + 1);
    }

    /// Whatever goes wrong with a file goes wrong each time: made anew at every start of
    /// the app, for minutes, and never kept.
    #[test]
    fn a_game_that_goes_wrong_each_time_is_left_alone() {
        let (st, [a, b]) = games("wrong_each_time");
        videos(&st);
        let uses = InUse::default();
        let held = ["0.mp4", "1.mp4"].map(|f| in_the_way(&st, f));
        let run = |id: &str, to: &Target| run(&st, id, to, &uses, &|| false).unwrap().left;
        let whole = sizes(&st);
        let made = || st.root.join("shrink_tries.json").exists();
        assert_eq!((run(&a.id, &LOWER), run(&a.id, &LOWER), made()), (Left::Failed, Left::Failed, true));
        drop(held);
        // It would go well now, so this shows that it isn't tried.
        assert_eq!((run(&a.id, &LOWER), sizes(&st)), (Left::Failed, whole.clone()));
        run(&b.id, &LOWER);
        assert!(sizes(&st)[2] < whole[2], "the others are");
        assert_eq!(run(&a.id, &Target { bits: LOWER.bits + 1, ..LOWER }), Left::Nothing, "another choice");
        assert!(!made(), "nothing left to note");
        let _ = std::fs::remove_dir_all(&st.root);
    }

    /// A friend's PC, 2026-12-27: one file of seven came out unlike itself each time, and
    /// the other six were made for nothing, at two starts of every version.
    #[test]
    fn one_file_that_goes_wrong_holds_up_none_of_the_others() {
        let (st, [a, _]) = games("one_wrong");
        videos(&st);
        let (uses, whole) = (InUse::default(), sizes(&st));
        let held = in_the_way(&st, "0.mp4");
        let go = || run(&st, &a.id, &LOWER, &uses, &|| false).unwrap();
        assert_eq!(go(), Outcome { changed: true, left: Left::Failed });
        let now = sizes(&st);
        assert!(now[0] == whole[0] && now[1] < whole[1] && now[2] == whole[2], "{whole:?} {now:?}");
        drop(held);
        // It would go well now, so this shows that it isn't tried.
        assert_eq!((go(), sizes(&st)), (Outcome { changed: false, left: Left::Failed }, now.clone()));
        // Another choice: it's tried anew.
        run(&st, &a.id, &Target { bits: LOWER.bits + 1, ..LOWER }, &uses, &|| false).unwrap();
        assert!(sizes(&st)[0] < whole[0]);
        let _ = std::fs::remove_dir_all(&st.root);
    }

    /// The same with more of them: each one that went wrong was a try of the whole game,
    /// and after two the good ones were left as they were for good. Also when nothing can
    /// be noted (another program holds the note): it went on with the same file without end.
    #[test]
    fn however_many_files_go_wrong_the_others_are_made_smaller() {
        use std::os::windows::fs::OpenOptionsExt;
        for (bad, noted) in [(1, false), (2, true), (2, false), (3, true), (4, true)] {
            let (st, [mut a, _]) = games(&format!("wrong_{bad}_{noted}"));
            videos(&st);
            for i in 3..5 {
                crate::postmatch::unread_tests::video(&st.chunk_path(&format!("{i}.mp4")), 10, 1_000_000, 20);
            }
            a.chunks = (0..5).map(|i| ChunkRef::new(format!("{i}.mp4"), i * 10_000, (i + 1) * 10_000)).collect();
            st.save_session(&a).unwrap();
            let all = || (0..5).map(|i| std::fs::metadata(st.chunk_path(&format!("{i}.mp4"))).unwrap().len()).collect::<Vec<_>>();
            let (uses, whole) = (InUse::default(), all());
            let held: Vec<_> = (0..bad).map(|i| in_the_way(&st, &format!("{i}.mp4"))).collect();
            let note = (!noted).then(|| std::fs::OpenOptions::new().write(true).create(true).truncate(true).share_mode(0).open(Tries::file(&st)).unwrap());
            let t = std::time::Instant::now();
            let go = || run(&st, &a.id, &LOWER, &uses, &|| t.elapsed().as_secs() >= 60).unwrap();
            assert_eq!(go(), Outcome { changed: true, left: Left::Failed }, "{bad} {noted}");
            let now = all();
            assert!((0..5).all(|i| if i < bad { now[i] == whole[i] } else { now[i] < whole[i] }), "{bad} {noted}: {whole:?} {now:?}");
            drop((held, note));
            if noted {
                assert_eq!((go(), all()), (Outcome { changed: false, left: Left::Failed }, now), "{bad}: and none of them is tried again");
            }
            let _ = std::fs::remove_dir_all(&st.root);
        }
    }

    #[test]
    #[ignore = "a part of the test below"]
    fn an_app_that_falls_over_making_a_file_smaller() {
        let Some(root) = std::env::var_os("FT_FALLS_OVER") else { return };
        let st = Store::new(Path::new(&root)).unwrap();
        let begun = Cell::new(0);
        let _ = run(&st, "game0", &LOWER, &InUse::default(), &|| {
            begun.set(begun.get() + 1);
            // As a video driver does it: the whole program, at once.
            if begun.get() > 20 { std::process::abort() } else { false }
        });
    }

    /// A video driver that falls over takes the app with it, and did so again at every
    /// start: the same game came first each time.
    #[test]
    fn a_game_that_takes_the_app_down_is_not_tried_forever() {
        let (st, [a, _]) = games("falls_over");
        videos(&st);
        let start = || crate::cardtry::this_test_alone("shrink::tests::an_app_that_falls_over_making_a_file_smaller", "FT_FALLS_OVER", &st.root);
        assert_eq!([start(), start(), start()], [false, false, true], "the third time it's left alone");
        assert_eq!(st.load_session(&a.id).unwrap().chunks.iter().filter(|c| c.shrunk.is_some()).count(), 0);
        let _ = std::fs::remove_dir_all(&st.root);
    }

    /// At 720p or another smaller size: a game's files together, and it plays,
    /// cuts and is saved like any other, also where the next one is still as
    /// recorded.
    #[test]
    fn a_smaller_picture_goes_for_the_whole_game_at_once() {
        let (st, [a, b]) = games("lower");
        videos(&st);
        let (uses, whole) = (InUse::default(), sizes(&st));
        let run = |id: &str, stop: &dyn Fn() -> bool| run(&st, id, &LOWER, &uses, stop).unwrap();
        *uses.open.lock() = Some(b.id.clone());
        assert_eq!(run(&a.id, &|| false).left, Left::Later);
        *uses.open.lock() = None;
        // Stopped in the last file.
        let begun = Cell::new(false);
        let stop = || {
            begun.set(begun.get() || st.chunk_path(&format!("1.mp4{HALF_MADE}")).exists());
            begun.get()
        };
        assert_eq!(run(&a.id, &stop), Outcome { changed: false, left: Left::Stopped });
        // The originals are as they were. A finished copy waits for the next
        // time, and nothing half-made is left.
        let left = |end: &str| std::fs::read_dir(st.chunks_dir()).unwrap().flatten().filter(|f| f.file_name().to_string_lossy().ends_with(end)).count();
        assert_eq!((sizes(&st), left(HALF_MADE), files(&st)), (whole.clone(), 0, 3 + left(MADE)));

        assert_eq!(run(&a.id, &|| false), Outcome { changed: true, left: Left::Nothing });
        assert_eq!((shown_sizes(&st)[..2].to_vec(), files(&st)), (vec![(212, 128); 2], 3));
        assert_eq!(sizes(&st)[2], whole[2], "only the second game's");
        // Read again, the picture is the file's, not the larger one it is
        // decoded into (a 720p game was read as the corner of a 1080p one).
        let stills = crate::align::stills_at(&st.chunk_path("0.mp4"), &[1_000]).unwrap();
        assert_eq!(stills.iter().map(|(_, s)| (s.w, s.h)).collect::<Vec<_>>(), [(212, 128)]);
        assert!(!st.root.join("swap.json").exists());
        // Over the border, from the small picture into the one as recorded.
        let parts = |from, to| crate::clip::parts(&(0..3).map(|i| (st.chunk_path(&format!("{i}.mp4")), i * 10_000, (i + 1) * 10_000)).collect::<Vec<_>>(), from, to);
        let out = st.root.join("out.mp4");
        crate::clip::make(&parts(18_000, 22_000), &out, false, &mut |_| {}, &|| false).unwrap();
        assert_eq!(samples(&out, VIDEO, false, &|| false).unwrap().len(), 40);
        assert_eq!(run(&b.id, &|| false), Outcome { changed: true, left: Left::Nothing });
        assert_eq!((shown_sizes(&st), files(&st)), (vec![(212, 128); 3], 3));
        let now = sizes(&st);
        assert!(now.iter().zip(&whole).all(|(a, b)| a < b));
        for s in [&a, &b] {
            assert!(st.load_session(&s.id).unwrap().chunks.iter().all(|c| c.shrunk.is_some()));
        }
        // As one video, and a clip over the border of two files.
        for (from, to, frames) in [(i64::MIN, i64::MAX, 300), (8_000, 12_000, 40)] {
            if frames == 300 {
                crate::export::merge_chunks(&parts(from, to), &out, &mut |_| {}, &|| false).unwrap();
            } else {
                crate::clip::make(&parts(from, to), &out, false, &mut |_| {}, &|| false).unwrap();
                // Its index comes first, for who plays it over the internet.
                let file = std::fs::read(&out).unwrap();
                let names: Vec<_> = crate::clip::boxes(&file).unwrap().into_iter().map(|b| b.0).filter(|n| n == b"moov" || n == b"mdat").collect();
                assert_eq!(names, [*b"moov", *b"mdat"]);
                let r = decoded(&out, &gpu().unwrap(), None).unwrap();
                let (mut n, mut end) = (0, false);
                while !end {
                    let (e, _, s) = read(&r, VIDEO).unwrap();
                    (n, end) = (n + s.is_some() as usize, e);
                }
                assert_eq!(n, frames, "its pictures are where the index says");
            }
            assert_eq!(picture(&out).map(|p| (p.0, p.1)).unwrap(), (212, 128));
            assert_eq!(samples(&out, VIDEO, false, &|| false).unwrap().len(), frames);
        }
        // Its report lost what was done, or another size is picked: never a
        // second time.
        for s in [&a, &b] {
            st.edit(&s.id, |s| Ok(s.chunks.iter_mut().for_each(|c| c.shrunk = None))).unwrap();
        }
        let _ = super::run(&st, &a.id, &Target { lines: Some(96), bits: 50_000, ..LOWER }, keeps(0), &uses, &|| false).unwrap();
        assert_eq!(sizes(&st), now);
        let _ = std::fs::remove_dir_all(&st.root);
    }

    /// Something goes wrong while the copies take the originals' places, or
    /// the app is killed then: the originals are back, and the reports say so.
    #[test]
    fn stopped_while_the_copies_take_their_places_the_originals_come_back() {
        let (st, [a, b]) = games("undo");
        let put = || (0..3).for_each(|i| std::fs::write(st.chunk_path(&format!("{i}.mp4")), format!("original {i}")).unwrap());
        let is_whole = |why: &str| {
            for i in 0..3 {
                assert_eq!(std::fs::read_to_string(st.chunk_path(&format!("{i}.mp4"))).unwrap(), format!("original {i}"), "{why}");
            }
            for s in [&a, &b] {
                assert_eq!(serde_json::to_value(st.load_session(&s.id).unwrap()).unwrap(), serde_json::to_value(s).unwrap(), "{why}");
            }
        };
        put();
        let all = copies(&st, &["0.mp4", "1.mp4", "2.mp4"]);
        // The last copy is gone.
        std::fs::remove_file(all[2].new.as_ref().unwrap()).unwrap();
        assert!(st.swap_footage(&all, &|_| true).is_err());
        is_whole("a copy was missing");
        assert!(!st.root.join("swap.json").exists());
        // Killed: after the first file, and after a report was saved too.
        for reports in [0, 1, 2] {
            put();
            std::fs::write(st.root.join("swap.json"), r#"["0.mp4","1.mp4","2.mp4"]"#).unwrap();
            for i in 0..if reports == 0 { 1 } else { 3 } {
                let f = st.chunk_path(&format!("{i}.mp4"));
                std::fs::rename(&f, st.chunk_path(&format!("{i}.mp4.was"))).unwrap();
                std::fs::write(&f, "small").unwrap();
            }
            for s in [&a, &b].into_iter().take(reports) {
                st.edit(&s.id, |s| Ok(s.chunks.iter_mut().for_each(|c| c.shrunk = Some(7)))).unwrap();
            }
            st.prune_empty_chunks();
            is_whole(&format!("{reports} reports saved"));
            assert!(!st.root.join("swap.json").exists() && !st.chunk_path("0.mp4.was").exists());
        }
        // Killed once it was done: the copies stand, and the originals go.
        assert!(st.swap_footage(&copies(&st, &["0.mp4", "1.mp4", "2.mp4"]), &|_| true).unwrap());
        std::fs::write(st.chunk_path("1.mp4.was"), "original 1").unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(300);
        std::fs::File::options().write(true).open(st.chunk_path("1.mp4.was")).unwrap().set_modified(old).unwrap();
        st.prune_empty_chunks();
        assert!(!st.chunk_path("1.mp4.was").exists());
        assert_eq!(sizes(&st), [5, 5, 5]);
        assert!(st.load_session(&b.id).unwrap().chunks.iter().all(|c| c.shrunk == Some(7)));
        let _ = std::fs::remove_dir_all(&st.root);
    }

    /// Kept games stay, read ones from before go only once allowed, and what
    /// is said to come free is what does.
    #[test]
    fn older_games_are_made_smaller_only_once_allowed() {
        let (st, [a, b]) = games("older");
        let p = crate::settings::Quality::Hd30.preset();
        for i in 0..3 {
            // 10 s at 16 Mbps.
            std::fs::write(st.chunk_path(&format!("{i}.mp4")), vec![0; 20_000_000]).unwrap();
        }
        let (to, less) = (better(), Target { bits: 5_000_000, ..better() });
        assert_eq!(older(&st, keeps(0), p, &to), Older::default(), "they're made smaller anyway");
        for s in [&a, &b] {
            st.edit(&s.id, |s| Ok(s.may_shrink = false)).unwrap();
        }
        let both = older(&st, keeps(0), p, &to);
        assert_eq!(both.games, 2);
        assert!((28_000_000..31_000_000).contains(&both.saves) && older(&st, keeps(0), p, &less).saves > both.saves, "{both:?}");
        // One is kept: its files stay, the shared one too.
        st.set_kept(&b.id, true).unwrap();
        let one = older(&st, keeps(0), p, &to);
        assert_eq!((one.games, one.saves), (1, both.saves / 3));
        assert_eq!(allow_older(&st, keeps(0), p, &to).unwrap(), 1);
        assert!(wanted(&st, &st.load_session(&a.id).unwrap()) && !st.load_session(&b.id).unwrap().may_shrink);
        assert_eq!(older(&st, keeps(0), p, &to), Older::default());
        let _ = std::fs::remove_dir_all(&st.root);
    }

    /// A wide game is larger as recorded and once smaller, both as much as it is
    /// wider: so is what comes free.
    #[test]
    fn a_wide_game_gives_back_as_much_more() {
        let (st, [a, b]) = games("wide");
        let p = crate::settings::Quality::Hd30.preset();
        let gives = |size| {
            let wide = widening(size);
            for i in 0..3 {
                // 10 s at 16 Mbps, or what the wider picture gets.
                std::fs::write(st.chunk_path(&format!("{i}.mp4")), vec![0; (20_000_000.0 * wide) as usize]).unwrap();
            }
            will_save(&st, &[a.clone(), b.clone()], keeps(0), &|_| false, p, wide, &better()) as f64
        };
        let plain = gives((1920, 1080));
        assert!((28e6..31e6).contains(&plain) && gives((2560, 1600)) == plain, "{plain}");
        for size in [(3440, 1440), (5120, 1440)] {
            assert!((gives(size) / plain - widening(size)).abs() < 0.001, "{size:?}");
        }
        let _ = std::fs::remove_dir_all(&st.root);
    }

    /// What stays as recorded in a folder of games. Read only:
    /// `STAY_ROOT=<folder> cargo test --lib -- --ignored --nocapture what_stays`.
    #[test]
    #[ignore]
    fn what_stays_in_a_folder() {
        let st = Store { root: std::env::var("STAY_ROOT").unwrap().into() };
        let all = st.list_sessions();
        let t = std::time::Instant::now();
        let (stay, due) = (Stay::new(&st, &all, keeps(SHARP_GAMES)), due(&st, &all, keeps(SHARP_GAMES)));
        println!("{:.0} ms", t.elapsed().as_secs_f32() * 500.0);
        for s in &all {
            let n = |f: &dyn Fn(&ChunkRef) -> bool| s.chunks.iter().filter(|c| f(c)).count();
            println!("{} {:22} {:2} files, {:2} small, {:2} stay, {:2} to go{}", s.id, s.map.as_deref().unwrap_or("?"), s.chunks.len(), n(&|c| c.shrunk.is_some()), n(&|c| c.shrunk.is_none() && stay.has(c)), n(&|c| c.shrunk.is_none() && !stay.has(c)), if due.contains(&s.id) { "  DUE" } else { "" });
        }
    }

    /// SHRINK_THROTTLE: 1 the processor kept slow, 4 short waits made long, 5 both:
    /// what Windows does to a program with no window on screen.
    fn as_windows_would() {
        use windows::Win32::System::Threading::*;
        let Some(mask) = std::env::var("SHRINK_THROTTLE").ok().and_then(|v| v.parse::<u32>().ok()) else { return };
        let s = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ControlMask: 5, StateMask: mask };
        unsafe { SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, &s as *const _ as *const _, size_of_val(&s) as u32) }.unwrap();
        println!("throttled: {mask}");
    }

    /// How long it takes with so many files at once, on COPIES of footage:
    /// `SHRINK_FILES=<folder of .mp4> cargo test --lib -- --ignored --nocapture so_many_at_once`.
    #[test]
    #[ignore]
    fn so_many_at_once() {
        as_windows_would();
        let dir = PathBuf::from(std::env::var("SHRINK_FILES").unwrap());
        let files: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|f| f.path()).filter(|f| f.extension().is_some_and(|x| x == "mp4")).collect();
        let pieces: Vec<Piece> = files.iter().map(|f| piece(f, &ChunkRef::new(f.file_name().unwrap().to_string_lossy(), 0, 120_000)).unwrap()).collect();
        let (codec, size) = (if can_av1() { Codec::Av1 } else { Codec::H264 }, (1280, 720));
        let work: Vec<_> = pieces.iter().map(|p| (p, size)).collect();
        let parts = parking_lot::Mutex::new((0f32, 0f32, 0f32));
        let all_of = |f: &Path, size| {
            let t = std::time::Instant::now();
            let r = decoded(f, &gpu().unwrap(), size).unwrap();
            while !read(&r, VIDEO).unwrap().0 {}
            t.elapsed().as_secs_f32()
        };
        println!("taking the original apart: {:.2} s, and made small: {:.2} s", all_of(&files[0], None), all_of(&files[0], Some(size)));
        // What the check spends its time on.
        let (a, b, none) = (dir.join(&pieces[0].file), dir.join("one.smaller"), || false);
        write(&a, &b, codec, size, 5_333_333, &none).unwrap();
        for (what, f, stream) in [("old picture", &a, VIDEO), ("new picture", &b, VIDEO), ("old sound", &a, AUDIO), ("new sound", &b, AUDIO)] {
            let t = std::time::Instant::now();
            let n = samples(f, stream, stream == AUDIO, &none).unwrap().len();
            println!("{what}: {:.2} s, {n}", t.elapsed().as_secs_f32());
        }
        println!("decoding: {:.2} s", all_of(&b, None));
        std::fs::remove_file(&b).unwrap();
        let only = std::env::var("SHRINK_ONLY").ok().and_then(|n| n.parse().ok());
        for n in [1, 2, 3, 4, 6].into_iter().filter(|n| only.is_none_or(|o: usize| o == *n)) {
            *parts.lock() = (0.0, 0.0, 0.0);
            let make = |p: &Piece, size: (u32, u32), stop: &(dyn Fn() -> bool + Sync)| {
                let (from, to, t) = (dir.join(&p.file), dir.join(format!("{}{HALF_MADE}", p.file)), std::time::Instant::now());
                let seen = write(&from, &to, codec, size, 5_333_333, stop)?;
                let wrote = t.elapsed().as_secs_f32();
                let is = check(&from, &to, &seen, stop)?;
                let mut sum = parts.lock();
                sum.2 = sum.2.max(is.light.0);
                (sum.0, sum.1) = (sum.0 + wrote, sum.1 + t.elapsed().as_secs_f32() - wrote);
                Ok(std::fs::remove_file(&to)?)
            };
            let t = std::time::Instant::now();
            make_all("speed", n, &work, &make, &|| false).unwrap();
            let (sum, k) = (*parts.lock(), work.len() as f32);
            println!("{n} at once: {:.1} s for {k} files, {:.1} s each; one file: {:.1} s to make, {:.1} s to check, off by {:.1} at most", t.elapsed().as_secs_f32(), t.elapsed().as_secs_f32() / k, sum.0 / k, sum.1 / k, sum.2);
        }
    }

    /// Whichever size is chosen later, a file made smaller is left alone, also
    /// if its report doesn't say so; and its game isn't read again.
    #[test]
    fn nothing_is_made_smaller_or_read_twice() {
        let (st, [a, _]) = games("twice");
        for i in 0..3 {
            crate::postmatch::unread_tests::video(&st.chunk_path(&format!("{i}.mp4")), 10, 1_000_000, 20);
        }
        let (uses, seen) = (InUse::default(), Cell::new(false));
        let full: u64 = [&st.load_session(&a.id).unwrap()].iter().flat_map(|s| &s.chunks).map(|c| std::fs::metadata(st.chunk_path(&c.file)).unwrap().len()).sum();
        assert_eq!(was_bytes(&st, &st.load_session(&a.id).unwrap()), None);
        let watch = || {
            seen.set(seen.get() || now().is_some_and(|(id, p)| id == a.id && p < 100));
            false
        };
        run(&st, &a.id, &better(), &uses, &watch).unwrap();
        assert!(seen.get(), "it says which game is being made smaller");
        let was = was_bytes(&st, &st.load_session(&a.id).unwrap()).unwrap();
        assert!((was as f64 / full as f64 - 1.0).abs() < 0.1, "{was} of {full}");
        let once = sizes(&st);
        st.edit(&a.id, |s| Ok(s.chunks.iter_mut().for_each(|c| c.shrunk = None))).unwrap();
        run(&st, &a.id, &Target { bits: 1_000_000, ..better() }, &uses, &|| false).unwrap();
        assert_eq!(sizes(&st), once);
        // A later version reads more, or its read was undone.
        let mut s = st.load_session(&a.id).unwrap();
        (s.art, s.rounds, s.round_reading_off) = (0, 0, true);
        assert!(!crate::postmatch::pending(&s) && !crate::postmatch::reading_rounds(&s) && !crate::postmatch::read_another_way(&s));
        s.chunks.iter_mut().for_each(|c| c.shrunk = None);
        assert!(crate::postmatch::pending(&s));
        let _ = std::fs::remove_dir_all(&st.root);
    }

    /// A game waiting to be read again keeps its video as it was recorded, also
    /// when that was asked while the smaller copies were being made. So does
    /// the file it shares with the next game.
    #[test]
    fn a_game_to_be_read_again_is_not_made_smaller() {
        let (st, [a, b]) = games("again");
        for i in 0..3 {
            crate::postmatch::unread_tests::video(&st.chunk_path(&format!("{i}.mp4")), 10, 1_000_000, 20);
        }
        let (was, uses) = (sizes(&st), InUse::default());
        let ask = || drop(st.edit(&a.id, |s| Ok(s.read_again = true)).unwrap());
        let asked = Cell::new(false);
        run(&st, &a.id, &better(), &uses, &|| {
            if !asked.replace(true) {
                ask();
            }
            false
        })
        .unwrap();
        assert!(asked.get());
        assert_eq!(sizes(&st), was, "asked while the copies were made");
        run(&st, &a.id, &better(), &uses, &|| false).unwrap();
        assert_eq!(sizes(&st), was);
        run(&st, &b.id, &better(), &uses, &|| false).unwrap();
        let now = sizes(&st);
        assert!(now[..2] == was[..2] && now[2] < was[2], "{was:?} {now:?}");
        // Once read again it is made smaller like any other.
        st.edit(&a.id, |s| Ok(s.read_again = false)).unwrap();
        run(&st, &a.id, &better(), &uses, &|| false).unwrap();
        assert!(sizes(&st)[0] < was[0]);
        let _ = std::fs::remove_dir_all(&st.root);
    }

    #[test]
    fn av1_going_wrong_leaves_h264() {
        let (av1, h264) = (Codec::Av1, Codec::H264);
        // What was made, how it ended, and whether AV1 is tried again.
        let run = |plan, bad: &[Codec], stopped: bool| {
            let (made, failed) = (std::cell::RefCell::new(Vec::new()), AtomicBool::new(false));
            let make = |p: Codec| {
                made.borrow_mut().push(p);
                if bad.contains(&p) { bail!("no") } else { Ok(true) }
            };
            let ok = make_or_else(plan, &make, &|| stopped, &failed).is_ok();
            (made.into_inner(), ok, !failed.into_inner())
        };
        assert_eq!(run(av1, &[], false), (vec![av1], true, true));
        assert_eq!(run(av1, &[Codec::Av1], false), (vec![av1, h264], true, false));
        assert_eq!(run(av1, &[Codec::Av1, Codec::H264], false), (vec![av1, h264], false, true), "a broken file");
        assert_eq!(run(av1, &[Codec::Av1], true), (vec![av1], false, true), "stopped, not failed");
        assert_eq!(run(h264, &[Codec::H264], false), (vec![h264], false, true));
    }

    /// Two halves of one game, one made smaller and the other not read yet:
    /// that one is read first, and then they're joined.
    #[test]
    fn a_half_made_smaller_waits_for_the_other_to_be_read() {
        let (st, [mut a, mut b]) = games("halves");
        for s in [&mut a, &mut b] {
            s.tournament = false;
            s.matches.truncate(1);
            s.logic = crate::session::LOGIC_VERSION;
        }
        b.started_ms = a.ended_ms.unwrap() + 60_000;
        b.ended_ms = Some(b.started_ms + 600_000);
        a.clock_marks = vec![(b.started_ms - 60_000, 300)];
        b.clock_marks = vec![(b.started_ms, 240)];
        assert!(crate::session::is_continuation(&a, &b));
        a.chunks[0].shrunk = Some(1);
        b.rounds = 0;
        b.round_reading_off = true;
        for s in [&a, &b] {
            st.save_session(s).unwrap();
        }
        st.upgrade_sessions();
        assert_eq!(st.list_sessions().len(), 2);
        assert!(crate::postmatch::pending(&st.load_session(&b.id).unwrap()));
        st.edit(&b.id, |s| Ok(s.rounds = 2)).unwrap();
        st.upgrade_sessions();
        let all = st.list_sessions();
        assert_eq!(all.len(), 1);
        assert!(!crate::postmatch::pending(&all[0]), "it would be read again");
        let _ = std::fs::remove_dir_all(&st.root);
    }

    /// Where the video card makes AV1: it passes the check, says its true
    /// size, and becomes H.264 again in a saved video.
    #[test]
    fn av1_says_its_true_size_and_is_saved_as_h264() {
        if !can_av1() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("finals_shrink_av1_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let [a, b, out] = ["a.mp4", "b.mp4", "out.mp4"].map(|f| dir.join(f));
        crate::postmatch::unread_tests::video(&a, 10, 1_000_000, 20);
        let seen = write(&a, &b, Codec::Av1, (320, 192), 300_000, &|| false).unwrap();
        check(&a, &b, &seen, &|| false).unwrap();
        // Where Windows can't give its picture, a clip can't be made: it says
        // what helps. (Asked for a kind here that no PC can give.)
        for (f, av1) in [(&a, false), (&b, true)] {
            let said = unsafe {
                let t = MFCreateMediaType().unwrap();
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).unwrap();
                t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_WMV3).unwrap();
                format!("{:#}", crate::clip::show_as(&open(f, &attributes().unwrap()).unwrap(), &t).unwrap_err())
            };
            assert_eq!(said.contains("AV1 Video Extension"), av1, "{said}");
        }
        let native = |p: &Path| unsafe { open(p, &attributes().unwrap()).unwrap().GetNativeMediaType(VIDEO, 0).unwrap() };
        assert!(crate::clip::is_av1(&native(&b)));
        assert_eq!(picture_size(&b, &native(&b)).unwrap(), picture_size(&a, &native(&a)).unwrap());
        let parts = crate::clip::parts(&[(b.clone(), 0, 10_000)], i64::MIN, i64::MAX);
        crate::export::write(&parts, &out, &mut |_| {}, &|| false).unwrap();
        assert!(!crate::clip::is_av1(&native(&out)));
        assert_eq!(picture_size(&out, &native(&out)).unwrap(), seen.size);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Shrinks real footage: `SHRINK_IN=<file> SHRINK_OUT=<file> [SHRINK_MBPS=8] [SHRINK_LINES=720] [SHRINK_AV1=1]
    /// cargo test --lib -- --ignored shrinks_real_footage --nocapture`.
    #[test]
    #[ignore]
    fn shrinks_real_footage() {
        let (a, b) = (std::env::var("SHRINK_IN").unwrap(), std::env::var("SHRINK_OUT").unwrap());
        let num = |k: &str| std::env::var(k).ok().map(|v| v.parse::<f64>().unwrap());
        let bits = (num("SHRINK_MBPS").unwrap_or(8.0) * 1e6) as u32;
        crate::logging::init(None);
        let (t, c) = (std::time::Instant::now(), crate::postmatch::processor_seconds());
        let (w, h, _) = picture(Path::new(&a)).unwrap();
        let size = Target { lines: num("SHRINK_LINES").map(|l| l as u32), ..better() }.size(w, h);
        let seen = write(Path::new(&a), Path::new(&b), if std::env::var("SHRINK_AV1").is_ok() { Codec::Av1 } else { Codec::H264 }, size, bits, &|| false).unwrap();
        let (t1, c1) = (t.elapsed().as_secs_f32(), crate::postmatch::processor_seconds());
        let same = check(Path::new(&a), Path::new(&b), &seen, &|| false);
        let size = |p: &str| std::fs::metadata(p).unwrap().len();
        println!("{bits}: {} -> {} bytes; write {t1:.1} s, {:.1} s of processor; check {:.1} s, {:.1}; {same:?}", size(&a), size(&b), c1 - c, t.elapsed().as_secs_f32() - t1, crate::postmatch::processor_seconds() - c1);
    }

    /// Real footage as the recorder would have written it at fewer bits (its
    /// own encoder, without the sound), to see what the reader still gets:
    /// `RECODE_IN=<file>[;<file>...] RECODE_TO=<folder> RECODE_MBPS=12
    /// cargo test --lib -- --ignored records_again --nocapture`.
    #[test]
    #[ignore]
    fn records_again_at_fewer_bits() {
        use windows::Win32::Graphics::Direct3D11::*;
        let (files, to) = (std::env::var("RECODE_IN").unwrap(), PathBuf::from(std::env::var("RECODE_TO").unwrap()));
        let bits = (std::env::var("RECODE_MBPS").unwrap().parse::<f64>().unwrap() * 1e6) as u32;
        crate::health::mf_start().unwrap();
        for f in files.split(';').map(Path::new) {
            let out = to.join(f.file_name().unwrap());
            let (w, h, fps) = picture(f).unwrap();
            unsafe {
                let card = gpu().unwrap();
                let hnd = card.OpenDeviceHandle().unwrap();
                let (mut dev, id) = (None::<ID3D11Device>, ID3D11Device::IID);
                card.LockDevice(hnd, &id, &mut dev as *mut _ as *mut _, true).unwrap();
                card.UnlockDevice(hnd, false).unwrap();
                let dev = dev.unwrap();
                let ctx = dev.GetImmediateContext().unwrap();
                let attrs = attributes().unwrap();
                attrs.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &card).unwrap();
                attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1).unwrap();
                attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1).unwrap();
                let r = open(f, &attrs).unwrap();
                r.SetStreamSelection(ALL, false).unwrap();
                r.SetStreamSelection(VIDEO, true).unwrap();
                let t = MFCreateMediaType().unwrap();
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).unwrap();
                t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_ARGB32).unwrap();
                t.SetUINT64(&MF_MT_FRAME_SIZE, (w as u64) << 32 | h as u64).unwrap();
                t.SetUINT64(&MF_MT_FRAME_RATE, ((fps.round() as u64) << 32) | 1).unwrap();
                r.SetCurrentMediaType(VIDEO, None, &t).unwrap();
                let cfg = crate::encoder::EncoderConfig { src_width: w, src_height: h, out_width: w, out_height: h, fps: fps.round() as u32, bitrate: bits, audio: false };
                let mut enc = crate::encoder_hw::HwEncoder::new(&out, cfg, &dev).unwrap();
                let mut ring: Vec<(ID3D11Texture2D, crate::encoder::SlotFlag)> = Vec::new();
                let mut n = 0;
                loop {
                    let (end, ts, s) = read(&r, VIDEO).unwrap();
                    if let Some(s) = s {
                        let b: IMFDXGIBuffer = s.GetBufferByIndex(0).unwrap().cast().unwrap();
                        let mut tex = None::<ID3D11Texture2D>;
                        b.GetResource(&ID3D11Texture2D::IID, &mut tex as *mut _ as *mut _).unwrap();
                        let (tex, sub) = (tex.unwrap(), b.GetSubresourceIndex().unwrap());
                        if ring.is_empty() {
                            let d = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32, ..Default::default() };
                            for _ in 0..12 {
                                let mut x = None;
                                dev.CreateTexture2D(&d, None, Some(&mut x)).unwrap();
                                ring.push((x.unwrap(), Default::default()));
                            }
                        }
                        let slot = loop {
                            if let Some(x) = ring.iter().find(|x| x.1.load(Ordering::Acquire) == 0) { break x.clone() }
                            std::thread::sleep(std::time::Duration::from_millis(1));
                        };
                        slot.1.store(1, Ordering::Release);
                        let area = D3D11_BOX { left: 0, top: 0, front: 0, right: w, bottom: h, back: 1 };
                        ctx.CopySubresourceRegion(&slot.0, 0, 0, 0, 0, &tex, sub, Some(&area));
                        enc.send_frame(&slot.0, ts, slot.1.clone()).unwrap();
                        n += 1;
                    }
                    if end { break }
                }
                enc.finish().unwrap();
                println!("{}: {n} frames, {} -> {} bytes", out.display(), std::fs::metadata(f).unwrap().len(), std::fs::metadata(&out).unwrap().len());
            }
        }
    }
}
