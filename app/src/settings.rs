//! User settings, persisted as JSON in %APPDATA%\FinalsTracker (the app's old
//! name: see `identity`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::layout::HudLayout;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Quality {
    /// 1080p at 30 fps: sharp text for reading after the match, about 60%
    /// of High's size. The lowest quality: 720p footage misread numbers
    /// (2026-12-03), so the old Low (720p) and Medium (900p) load as this.
    #[serde(alias = "low", alias = "medium")]
    Hd30,
    High,
    /// Up to 1440p at 120 fps: big files, and the extra encoding can cost
    /// in-game FPS on a busy machine.
    Max,
}

/// How clean a saved video stays when a lot moves.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Low,
    Medium,
    High,
    /// Close to Medium's look with two thirds of its bits, as AV1: only on a PC
    /// that can (`shrink::can_av1`), as Medium elsewhere.
    Av1,
}

/// How a game's video is saved once its stats are ready. It's recorded at
/// `recorded`, which the stats are read from.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct SaveAs {
    /// 720, 1080 or 1440.
    pub height: u32,
    /// 30, 60 or 120.
    pub fps: u32,
    pub quality: Level,
}

/// Mbps for Low, Medium and High, by height and frames a second: the one place
/// every size in the app comes from. From real files: 1080p at 30 with 16
/// (as recorded) and 8 (made smaller). The others are worked out: twice the
/// frames 1.5 times the bits, 720p half, 1440p 1.75 times; Low is half of
/// Medium, High 1.5 times.
const MBPS: [(u32, u32, [u32; 3]); 9] = [
    (720, 30, [4, 8, 12]),
    (720, 60, [6, 12, 18]),
    (720, 120, [9, 18, 27]),
    (1080, 30, [8, 16, 24]),
    (1080, 60, [12, 24, 36]),
    (1080, 120, [18, 36, 54]),
    (1440, 30, [14, 28, 42]),
    (1440, 60, [21, 42, 64]),
    (1440, 120, [32, 64, 96]),
];

/// As recorded: what the reader is tuned on.
pub const FULL: SaveAs = SaveAs { height: 1080, fps: 30, quality: Level::Medium };
/// The same picture with half the bits, made by `shrink`.
pub const HALF: SaveAs = SaveAs { height: 1080, fps: 30, quality: Level::Low };

/// The choices that work from start to end (recorded, read, saved, played,
/// clipped). Settings offers only these; one not in here is never used, not
/// even from a settings file.
pub const PROVEN: &[SaveAs] = &[small(Level::Low), small(Level::Av1), small(Level::Medium), HALF, SaveAs { quality: Level::Av1, ..FULL }, FULL];

/// The sizes the owner compared by eye (2026-12-22): AV1 is their pick.
const fn small(quality: Level) -> SaveAs {
    SaveAs { height: 720, fps: 30, quality }
}

impl SaveAs {
    /// None: not a choice this version knows.
    pub fn mbps(self) -> Option<u32> {
        self.bits().map(|b| (b + 500_000) / 1_000_000)
    }

    fn bits(self) -> Option<u32> {
        let (_, _, m) = MBPS.iter().find(|(h, f, _)| (*h, *f) == (self.height, self.fps))?;
        Some(match self.quality {
            Level::Av1 => m[Level::Medium as usize] * 1_000_000 / 3 * 2,
            q => m[q as usize] * 1_000_000,
        })
    }

    /// The file it ends up as.
    pub fn saved(self) -> Option<EncodePreset> {
        Some(EncodePreset { height: self.height, fps: self.fps, bitrate: self.bits()? })
    }

    /// What `shrink` makes of the recording. None: it stays.
    pub(crate) fn target(self) -> Option<crate::shrink::Target> {
        if !self.made_smaller() {
            return None;
        }
        // Where AV1 fails after all, it's Medium.
        let h264 = if self.quality == Level::Av1 { SaveAs { quality: Level::Medium, ..self } } else { self };
        Some(crate::shrink::Target { av1: (h264 != self).then(|| self.bits()).flatten(), ..crate::shrink::Target::of(h264.saved()?) })
    }

    /// What it's recorded at: 1080p Medium at the least, as the stats are read
    /// from it, and as saved where that is more.
    pub fn recorded(self) -> Option<EncodePreset> {
        let height = self.height.max(FULL.height);
        let least = SaveAs { height, quality: Level::Medium, ..self }.bits()?;
        Some(EncodePreset { height, fps: self.fps, bitrate: least.max(self.bits()?) })
    }

    /// The recording is replaced by a smaller file.
    pub fn made_smaller(self) -> bool {
        self.saved() != self.recorded()
    }

    /// Itself, or the nearest that works where it isn't proven.
    fn usable(self) -> SaveAs {
        if PROVEN.contains(&self) {
            self
        } else if self.made_smaller() {
            HALF
        } else {
            FULL
        }
    }

    /// On a PC that makes AV1, or not.
    fn on(self, av1: impl Fn() -> bool) -> SaveAs {
        if self.quality == Level::Av1 && !av1() { SaveAs { quality: Level::Medium, ..self } } else { self }
    }
}

/// Which games are recorded.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum RecordFilter {
    #[default]
    All,
    Ranked,
    /// The modes in `Settings::record_modes`.
    Custom,
}

/// Modes the game names as themselves. Any other reading ("Tournament", which
/// ranked and World Tour show too) doesn't say which mode it is.
const SURE_MODES: [&str; 11] = ["Ranked", "World Tour", "Cashout (Bots)", "Quick Cash", "Bank It", "Power Shift", "Team Deathmatch", "Terminal Attack", "Head 2 Head", "Point Break", "Practice Range"];

/// Which capture/encode pipeline records footage.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CaptureEngine {
    /// Windows.Media.Transcoding (MediaTranscoder fed by a MediaStreamSource).
    Standard,
    /// IMFSinkWriter sharing the capture's D3D11 device, frames stay on the
    /// GPU end to end. Falls back to Standard on any failure.
    #[default]
    Hardware,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct EncodePreset {
    pub height: u32,
    pub fps: u32,
    pub bitrate: u32,
}

/// How many times the bits of 16:9 a picture of this shape gets. A preset's are
/// for 16:9: a wider one gets as many more as it is wider, or an ultrawide game
/// would look worse than the same choice elsewhere, and be taken for one already
/// made smaller (`shrink` goes by the pixels too).
pub fn widening((w, h): (u32, u32)) -> f64 {
    (w as f64 * 9.0 / (h.max(1) as f64 * 16.0)).max(1.0)
}

impl EncodePreset {
    pub fn widened(self, wide: f64) -> Self {
        Self { bitrate: (self.bitrate as f64 * wide) as u32, ..self }
    }

    /// The picture, and 160 kbps of sound.
    pub fn gb_per_hour(self) -> f32 {
        (self.bitrate as f32 + 160_000.0) / 8.0 * 3600.0 / 1e9
    }
}

impl Quality {
    pub fn preset(self) -> EncodePreset {
        match self {
            // ~7.3 GB per hour
            Quality::Hd30 => EncodePreset { height: 1080, fps: 30, bitrate: 16_000_000 },
            // ~4.5 GB per hour
            Quality::High => EncodePreset { height: 1080, fps: 60, bitrate: 10_000_000 },
            // ~18 GB per hour. Never above the game window's own size.
            Quality::Max => EncodePreset { height: 1440, fps: 120, bitrate: 40_000_000 },
        }
    }
    pub fn gb_per_hour(self) -> f32 {
        let p = self.preset();
        p.gb_per_hour()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// In-game name (Embark ID); the "#1234" suffix is optional.
    pub player_name: String,
    /// How videos are saved. None: still one of the choices of versions before
    /// it (`quality` High or Max, `shrink` Smaller), which stays until the
    /// player picks another. A choice this version hasn't proven yet stays in
    /// the file, for the version it came from; see `video`.
    #[serde(default, deserialize_with = "save_choice", skip_serializing_if = "Option::is_none")]
    pub save_as: Option<SaveAs>,
    /// The choice before `save_as`. Still written, with `shrink`, so that a
    /// version from before it opens the file and does the nearest it can.
    pub quality: Quality,
    pub record_audio: bool,
    pub recordings_dir: PathBuf,
    /// The folders used before it, the last one first: their games stay in the
    /// list (`crate::folders`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub older_dirs: Vec<PathBuf>,
    /// A folder that held more than the limit allows when it was picked: the
    /// limit takes no video there until the player has said yes (`after`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_asks: Option<PathBuf>,
    /// Footage of the oldest games is deleted beyond this (stats are kept).
    pub storage_cap_gb: f32,
    /// Executable name of the game.
    pub game_process: String,
    /// Save periodic screenshots + OCR logs for tuning detection.
    pub diagnostics: bool,
    pub diagnostics_cap_gb: f32,
    pub chunk_seconds: u32,
    /// Jumping to an event (feed, timeline, Prev/Next) starts playback this
    /// many seconds before it. Not in Settings: only the file has it.
    pub lead_in_s: f32,
    /// Capture/encode pipeline; applies from the next chunk.
    pub capture_engine: CaptureEngine,
    /// Version of the engine default applied (1: Hardware became the
    /// default; settings saved before it move to Hardware once).
    #[serde(default)]
    pub engine_default: u32,
    /// Which games are recorded (footage and report).
    pub record_filter: RecordFilter,
    /// The modes recorded with `RecordFilter::Custom`.
    pub record_modes: Vec<String>,
    /// The first-run setup has been filled in. Settings saved
    /// before it existed count as set up.
    #[serde(default = "yes")]
    pub setup_done: bool,
    /// Until Build 66 a switch: off, the video had the whole PC as one sound and no
    /// mic. Always on now (`sanitized`); older versions still read it.
    pub split_audio: bool,
    /// Of the PC's sound only the game and voice chat (`voice`) are recorded, no
    /// music. Off: everything the player hears.
    #[serde(default = "yes")]
    pub voice_only: bool,
    /// Nothing but the game: no voice chat, and no mic whatever `mic_device` says.
    /// (`voice_only` is on with it, so an older version records no music either; and in the file
    /// the mic is off with it, see `mic_kept`.)
    #[serde(default)]
    pub game_only: bool,
    /// The mic and comms play equally loud in the replay, clips and exports
    /// (see `loudness`); off: as they were recorded.
    #[serde(default = "yes")]
    pub same_level: bool,
    /// Make a game's footage smaller once it has been read (see `shrink`): the
    /// full-quality video is replaced, so it's off until the player picks a size.
    #[serde(default, deserialize_with = "shrink_choice")]
    pub shrink: Shrink,
    /// The newest games whole and every game's best moments stay as recorded.
    /// Off: only the best moments of the last time played (`shrink::Stay`).
    #[serde(default = "yes")]
    pub keep_sharp: bool,
    /// Saved highlights stay as recorded; off: they're made smaller too.
    #[serde(default = "yes")]
    pub saved_sharp: bool,
    /// A game's stars (`moments::Moment::star`) are saved by themselves, so
    /// their video stays.
    #[serde(default = "yes")]
    pub save_stars: bool,
    /// Home, the Highlights page and the montage have highlights from bot
    /// matches too. Off: only the game's own page, and the saved ones.
    #[serde(default = "yes")]
    pub bot_highlights: bool,
    /// Recordings of the practice range are kept like a game you press Keep on
    /// (`Store::keep_range`). For testing: only a copy that isn't installed shows it.
    #[serde(default)]
    pub keep_range: bool,
    /// After a night of games the home page asks how the app did.
    #[serde(default = "yes")]
    pub ask_feedback: bool,
    /// The mic for its track: "" = Windows' default, "off" = no mic,
    /// otherwise a Windows device ID.
    pub mic_device: String,
    /// Only in the file, and only with `game_only`: the mic that was picked. `mic_device` says
    /// "off" there, so an older version, which knows nothing of `game_only`, records none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mic_kept: Option<String>,
    /// How big the HUD is, in percent: "HUD scale" in the game's options.
    pub hud_size: f32,
    /// The box the HUD is drawn in, and the one of the menus: "fill" (the whole screen) or a
    /// shape as "21:9". The game's "HUD aspect ratio" and "UI aspect ratio".
    pub hud_shape: String,
    pub menu_shape: String,
    /// The shape the game renders in where its picture is stretched to the screen's ("4:3");
    /// "": it isn't. Only ever known from an older version, which looked it up.
    pub stretched_from: String,
    /// These four are as the player has them: taken over from the newest report once, as older
    /// versions read them from the game's files (`take_hud`), or set by hand.
    #[serde(default)]
    pub hud_known: bool,
    /// "Finish reading games when my PC starts" (see `startup`).
    pub catch_up: bool,
    /// New versions are looked for and put in by themselves (see `updates`).
    pub auto_update: bool,
}

fn yes() -> bool {
    true
}

/// Where recordings go with nothing saved. A folder from under an old name of
/// the app is used where it is.
fn first_folder(videos: &Path) -> PathBuf {
    let old = crate::identity::OLD_APP_NAMES.iter().map(|n| videos.join(n)).find(|d| d.is_dir());
    old.unwrap_or_else(|| videos.join(crate::identity::RECORDINGS_DIR))
}

/// What becomes of a game's footage once it has been read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Shrink {
    /// It stays as recorded.
    #[default]
    Off,
    /// About half the size.
    Better,
    /// About a third, where the video card can make it look good enough;
    /// elsewhere as `Better`.
    Smaller,
}

/// Anything that isn't one of the choices is Off: footage made smaller can't
/// be brought back.
fn shrink_choice<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Shrink, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(v).unwrap_or_default())
}

/// One this version can't read counts as none: `quality` and `shrink` say it then.
fn save_choice<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<SaveAs>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(v).unwrap_or_default())
}

pub const MIC_OFF: &str = "off";

/// The shapes Settings offers, next to "fill".
pub const SHAPES: [&str; 5] = ["4:3", "16:10", "16:9", "21:9", "32:9"];
pub const FILL: &str = "fill";
const MENU_SHAPE: &str = "16:9";

/// "21:9" as a number, None of it for "fill". Outer None: not a shape.
fn shape(v: &str) -> Option<Option<f32>> {
    if v.trim().eq_ignore_ascii_case(FILL) {
        return Some(None);
    }
    let (a, b) = v.split_once(':')?;
    let r = a.trim().parse::<f32>().ok()? / b.trim().parse::<f32>().ok()?;
    (1.0..=4.0).contains(&r).then_some(Some(r))
}

/// The other way round. One that isn't offered stays what it is.
fn shape_name(a: Option<f32>) -> String {
    let Some(a) = a else { return FILL.into() };
    let same = |s: &&str| shape(s).flatten().is_some_and(|b| (a - b).abs() < 1e-3);
    SHAPES.iter().copied().find(same).map_or_else(|| format!("{a:.4}:1"), str::to_string)
}

impl Settings {
    /// Where the game draws its HUD and menus, for games from now on.
    pub fn hud(&self) -> HudLayout {
        HudLayout {
            ui_aspect: shape(&self.menu_shape).unwrap_or(HudLayout::default().ui_aspect),
            hud_aspect: shape(&self.hud_shape).flatten(),
            hud_scale: self.hud_size / 100.0,
            render_aspect: shape(&self.stretched_from).flatten(),
            slant: None,
        }
    }

    fn same_hud(&self, o: &Self) -> bool {
        (self.hud_size, &self.hud_shape, &self.menu_shape, &self.stretched_from) == (o.hud_size, &o.hud_shape, &o.menu_shape, &o.stretched_from)
    }

    /// Once: as the newest game's report has the layout. Older versions read it from the game's
    /// files for every game; without this, whoever plays with another HUD size would get wrong
    /// stats from one day to the next. Whether the settings are to be saved.
    pub fn take_hud(&mut self, spare: &Path) -> bool {
        if self.hud_known {
            return false;
        }
        let roots: Vec<&Path> = std::iter::once(&self.recordings_dir).chain(&self.older_dirs).map(PathBuf::as_path).chain([spare]).collect();
        let Some(l) = crate::store::last_layout(&roots) else {
            // Its drive may only be away for now: asked again at the next start.
            self.hud_known = self.recordings_dir.is_dir();
            return self.hud_known;
        };
        log::info!("the HUD as in the newest report: {l:?}");
        (self.hud_size, self.hud_shape, self.menu_shape) = (l.hud_scale * 100.0, shape_name(l.hud_aspect), shape_name(l.ui_aspect));
        self.stretched_from = l.render_aspect.map_or_else(String::new, |a| shape_name(Some(a)));
        self.hud_known = true;
        *self = std::mem::take(self).sanitized();
        true
    }

    /// How videos are saved now: a proven choice, or None for one from before.
    pub fn video(&self) -> Option<SaveAs> {
        self.save_as.map(|v| v.usable().on(crate::shrink::can_av1))
    }

    /// What games are recorded at.
    pub fn record_preset(&self) -> EncodePreset {
        self.video().and_then(SaveAs::recorded).unwrap_or_else(|| self.quality.preset())
    }

    /// What a game's files become once it has been read. None: they stay.
    pub fn save_target(&self) -> Option<crate::shrink::Target> {
        match self.video() {
            Some(v) => v.target(),
            None => self.shrink.target(),
        }
    }

    /// What stays as recorded, for `shrink::Stay`.
    pub fn sharp(&self) -> crate::shrink::Sharp {
        crate::shrink::Sharp { games: self.keep_sharp.then_some(crate::shrink::SHARP_GAMES), saved: self.saved_sharp }
    }

    /// The mic to record (`Some(None)` = Windows' default), or None for no mic.
    pub fn mic(&self) -> Option<Option<String>> {
        match self.mic_device.trim() {
            _ if self.game_only => None,
            "" => Some(None),
            MIC_OFF => None,
            id => Some(Some(id.to_string())),
        }
    }

    /// Whether a game of this mode is recorded. An unknown mode is (the mode
    /// is often only read partway through), and so is one that isn't surely
    /// another: a game is never thrown away on a doubt.
    pub fn wants_mode(&self, mode: Option<&str>) -> bool {
        let Some(mode) = mode.filter(|m| SURE_MODES.iter().any(|s| s.eq_ignore_ascii_case(m))) else { return true };
        let ranked = mode.to_ascii_lowercase().contains("rank");
        match self.record_filter {
            RecordFilter::All => true,
            RecordFilter::Ranked => ranked,
            RecordFilter::Custom => self.record_modes.iter().any(|m| m.eq_ignore_ascii_case(mode) || (ranked && m.eq_ignore_ascii_case("Ranked"))),
        }
    }
}

/// One way to save videos, as the page shows it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct VideoChoice {
    pub height: u32,
    pub fps: u32,
    /// None: a choice from before (`Settings::save_as`).
    pub quality: Option<Level>,
    pub mbps: u32,
    pub recorded: EncodePreset,
    /// The recording is replaced by a smaller file.
    pub smaller: bool,
    /// GB an hour, once saved.
    pub gb_per_hour: f32,
}

/// What Settings offers for the video, what is chosen now, and what the
/// separate sound tracks add an hour: the page has no figures of its own.
#[derive(Debug, Clone, Serialize)]
pub struct FootageRates {
    pub choices: Vec<VideoChoice>,
    pub now: VideoChoice,
    /// See `widening`: the figures here have it in them.
    pub wide: f64,
    /// Separate tracks, with the mic and without.
    pub tracks: f32,
    pub tracks_no_mic: f32,
}

fn choice(v: SaveAs) -> Option<VideoChoice> {
    let (saved, recorded) = (v.saved()?, v.recorded()?);
    Some(VideoChoice { height: v.height, fps: v.fps, quality: Some(v.quality), mbps: v.mbps()?, recorded, smaller: v.made_smaller(), gb_per_hour: saved.gb_per_hour() })
}

impl VideoChoice {
    /// Of a screen that much wider than 16:9. The sound takes no more there.
    fn widened(self, wide: f64) -> Self {
        let sound = EncodePreset { bitrate: 0, ..self.recorded }.gb_per_hour();
        Self {
            mbps: (self.mbps as f64 * wide).round() as u32,
            recorded: self.recorded.widened(wide),
            gb_per_hour: if wide > 1.0 { (self.gb_per_hour - sound) * wide as f32 + sound } else { self.gb_per_hour },
            ..self
        }
    }
}

/// `wide`: see `shrink::wide`.
pub fn footage_rates(s: &Settings, wide: f64) -> FootageRates {
    let tracks = |mic| crate::tracks::extra_bytes_per_hour(mic) as f32 / 1e9;
    let now = s.video().and_then(choice).unwrap_or_else(|| {
        let recorded = s.quality.preset();
        let gb_per_hour = crate::shrink::gb_per_hour_after(recorded, s.shrink.target().as_ref());
        let smaller = gb_per_hour < recorded.gb_per_hour();
        let mbps = if smaller { crate::shrink::bits_after(recorded, s.shrink.target().as_ref()) } else { recorded.bitrate } / 1_000_000;
        VideoChoice { height: recorded.height, fps: recorded.fps, quality: None, mbps, recorded, smaller, gb_per_hour }
    });
    let choices = choices(crate::shrink::can_av1()).into_iter().map(|v| v.widened(wide)).collect();
    FootageRates { choices, now: now.widened(wide), wide, tracks: tracks(true), tracks_no_mic: tracks(false) }
}

/// Those a PC with or without AV1 has.
fn choices(av1: bool) -> Vec<VideoChoice> {
    PROVEN.iter().filter(|v| v.on(|| av1) == **v).filter_map(|v| choice(*v)).collect()
}

/// What a new install saves videos as: the owner's own pick of the small ones
/// (medium where there's no AV1).
pub const NEW: SaveAs = small(Level::Av1);
/// The storage limit a new install starts with.
pub const NEW_CAP_GB: f32 = 15.0;

impl Default for Settings {
    fn default() -> Self {
        let videos = std::env::var_os("USERPROFILE")
            .map(|p| PathBuf::from(p).join("Videos"))
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            player_name: String::new(),
            save_as: Some(FULL),
            quality: Quality::Hd30,
            record_audio: true,
            recordings_dir: first_folder(&videos),
            older_dirs: Vec::new(),
            limit_asks: None,
            storage_cap_gb: 40.0,
            game_process: DEFAULT_GAME_PROCESS.into(),
            diagnostics: false,
            diagnostics_cap_gb: 3.0,
            chunk_seconds: 120,
            lead_in_s: 5.0,
            capture_engine: CaptureEngine::Hardware,
            engine_default: ENGINE_DEFAULT,
            record_filter: RecordFilter::All,
            record_modes: vec!["Ranked".into(), "World Tour".into()],
            setup_done: false,
            split_audio: true,
            voice_only: true,
            game_only: false,
            same_level: true,
            shrink: Shrink::Off,
            keep_sharp: true,
            saved_sharp: true,
            save_stars: true,
            bot_highlights: true,
            keep_range: false,
            ask_feedback: true,
            mic_device: String::new(),
            mic_kept: None,
            hud_size: 100.0,
            hud_shape: FILL.into(),
            menu_shape: MENU_SHAPE.into(),
            stretched_from: String::new(),
            hud_known: false,
            catch_up: false,
            auto_update: true,
        }
    }
}

/// See `Settings::engine_default`.
pub const ENGINE_DEFAULT: u32 = 1;

/// THE FINALS runs as Discovery-d.exe (allow variants).
pub const DEFAULT_GAME_PROCESS: &str = "Discovery*.exe";

/// Settings files that couldn't be read as a whole.
static DAMAGED: parking_lot::Mutex<Vec<PathBuf>> = parking_lot::Mutex::new(Vec::new());

/// Nothing was wrong with any: saving them unasked takes nothing away.
pub fn whole() -> bool {
    DAMAGED.lock().is_empty()
}

pub fn config_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(crate::identity::CONFIG_DIR)
}

impl Settings {
    pub fn path() -> PathBuf {
        config_dir().join("settings.json")
    }

    pub fn load() -> Self {
        Self::load_from(&Self::path())
    }

    /// Nothing saved yet. Only here do the videos and their limit start small
    /// (the default stays 40 GB, as recorded): whoever has settings or
    /// recordings already never gets that by himself, as it would take footage.
    fn new_install() -> Self {
        let mut s = Self::default();
        if !s.recordings_dir.is_dir() {
            s = s.small();
        }
        s
    }

    fn small(mut self) -> Self {
        (self.storage_cap_gb, self.save_as, self.keep_sharp, self.saved_sharp) = (NEW_CAP_GB, Some(NEW), false, false);
        self.sanitized()
    }

    /// No video is in the folder, for certain.
    fn nothing_recorded(&self) -> bool {
        match std::fs::read_dir(self.recordings_dir.join("chunks")) {
            Ok(mut files) => files.next().is_none(),
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        }
    }

    pub fn load_from(p: &Path) -> Self {
        Self::load_with(p, Self::default())
    }

    /// `none`: the settings there are with nothing saved.
    fn load_with(p: &Path, none: Self) -> Self {
        let text = match crate::store::once_free(|| std::fs::read(p)) {
            Ok(b) => String::from_utf8_lossy(&b).into_owned(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Self::new_install(),
            Err(e) => {
                log::warn!("the settings can't be read: {e}");
                String::new()
            }
        };
        if let Ok(s) = serde_json::from_str::<Settings>(&text) {
            return s.sanitized();
        }
        // Damaged, or from another version: what can be used is, and the file
        // is kept before anything is saved over it.
        log::warn!("the settings are damaged: only what can be read of them is used");
        DAMAGED.lock().push(p.to_path_buf());
        let mut all = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&text).unwrap_or_default();
        all.retain(|k, v| serde_json::from_value::<Settings>(serde_json::json!({ k.as_str(): v })).is_ok());
        // Nothing is known, and there's nothing to lose: as a new player starts.
        if all.is_empty() && none.nothing_recorded() {
            return none.small();
        }
        let whole = ["storage_cap_gb", "recordings_dir"].iter().all(|k| all.contains_key(*k));
        let mut s = serde_json::from_value::<Settings>(all.into()).unwrap_or_default().sanitized();
        if !whole {
            // The player's own limit isn't known: it takes no video unasked.
            s.limit_asks = Some(s.recordings_dir.clone());
        }
        s
    }

    pub fn save(&self) -> anyhow::Result<()> {
        self.save_to(&Self::path())
    }

    fn save_to(&self, p: &Path) -> anyhow::Result<()> {
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        let mut damaged = DAMAGED.lock();
        if damaged.iter().any(|d| d == p) {
            if p.exists() {
                std::fs::copy(p, p.with_extension("damaged.json"))?;
            }
            damaged.retain(|d| d != p);
        }
        crate::store::write_atomic(p, serde_json::to_string_pretty(&self.in_file())?.as_bytes())
    }

    /// As the file has them: see `mic_kept`.
    fn in_file(&self) -> Self {
        let mut s = self.clone();
        s.mic_kept = s.game_only.then(|| std::mem::replace(&mut s.mic_device, MIC_OFF.into()));
        s
    }

    /// These, saved over `was`: which folders were used before, and whether
    /// the limit has to ask first, is worked out here, whatever the page sent.
    /// `agreed`: the player said yes to the videos going.
    pub fn after(mut self, was: &Settings, agreed: bool) -> Self {
        use crate::folders::same;
        let moved = !same(&self.recordings_dir, &was.recordings_dir);
        self.older_dirs = was.older_dirs.clone();
        if moved {
            // One chosen but never used has no games: it isn't shown.
            self.older_dirs.retain(|d| !same(d, &was.recordings_dir) && !same(d, &self.recordings_dir));
            self.older_dirs.insert(0, was.recordings_dir.clone());
        }
        let asked = was.limit_asks.is_some() && !moved;
        let there = self.recordings_dir.join("sessions").is_dir();
        // What can't be told isn't agreed to either.
        let loses = || crate::store::Store { root: self.recordings_dir.clone() }.over_limit(self.cap_bytes()).map_or(true, |n| n > 0);
        // Games still to be made smaller count as what they will take. Saved
        // larger from now on, the folder can be over the limit at once.
        let bits = |s: &Settings| s.save_target().map_or(u32::MAX, |t| t.av1.unwrap_or(t.bits));
        let larger = !moved && bits(&self) > bits(was);
        let asks = !agreed && (moved || asked || larger) && if there { loses() } else { asked };
        self.limit_asks = asks.then(|| self.recordings_dir.clone());
        // Set by hand: nothing is taken over anymore.
        self.hud_known |= was.hud_known || !self.same_hud(was);
        self
    }

    pub fn cap_bytes(&self) -> u64 {
        (self.storage_cap_gb as f64 * 1e9) as u64
    }

    /// Why these can't be saved, if so. A folder without its drive would count
    /// from wherever the app was started (Steam: the game's own folder).
    pub fn refused(&self) -> Option<&'static str> {
        (!self.recordings_dir.is_absolute()).then_some(r"Type the full path of the recordings folder, with its drive (for example D:\Showcase).")
    }

    pub fn sanitized(mut self) -> Self {
        // Saved before `save_as`: the same as it was, under its new name.
        self.save_as = self.save_as.or(match (self.quality, self.shrink) {
            (Quality::Hd30, Shrink::Off) => Some(FULL),
            (Quality::Hd30, Shrink::Better) => Some(HALF),
            _ => None,
        });
        if let Some(v) = self.video() {
            let nearest = if v.quality == Level::Av1 { Shrink::Smaller } else if v.made_smaller() { Shrink::Better } else { Shrink::Off };
            (self.quality, self.shrink) = (Quality::Hd30, nearest);
        }
        if let Some(mic) = self.mic_kept.take().filter(|_| self.game_only) {
            self.mic_device = mic;
        }
        self.player_name = without_tag(&self.player_name);
        self.storage_cap_gb = self.storage_cap_gb.clamp(2.0, 10_000.0);
        self.diagnostics_cap_gb = self.diagnostics_cap_gb.clamp(0.2, 100.0);
        self.hud_size = if self.hud_size.is_finite() { self.hud_size.clamp(30.0, 300.0) } else { 100.0 };
        for (v, none) in [(&mut self.hud_shape, FILL), (&mut self.menu_shape, MENU_SHAPE)] {
            *v = shape(v).map_or_else(|| none.into(), shape_name);
        }
        self.stretched_from = shape(&self.stretched_from).flatten().map_or_else(String::new, |a| shape_name(Some(a)));
        self.chunk_seconds = self.chunk_seconds.clamp(30, 600);
        if self.engine_default < ENGINE_DEFAULT {
            self.capture_engine = CaptureEngine::Hardware;
            self.engine_default = ENGINE_DEFAULT;
        }
        if !self.split_audio {
            // His voice stays out; the rest is as it now is for everybody.
            (self.split_audio, self.mic_device) = (true, MIC_OFF.into());
        }
        self.lead_in_s = if self.lead_in_s.is_finite() { self.lead_in_s.clamp(0.0, 30.0) } else { 5.0 };
        // v0.1 defaulted to "Discovery.exe", but the game runs as Discovery-d.exe.
        if self.game_process.trim().is_empty() || self.game_process.trim().eq_ignore_ascii_case("Discovery.exe") {
            self.game_process = DEFAULT_GAME_PROCESS.into();
        }
        self
    }
}

/// A name typed with the club tag in front of it, as the game shows it
/// ("[ABC] Ranger", "ABC Ranger#1234"), without: clubmates' lines would count as
/// yours for the tag they share. The number behind it goes too: Settings asks for
/// the name without it, and nothing is read by it. Names have no spaces in them.
pub(crate) fn without_tag(typed: &str) -> String {
    let name = with_number(typed);
    // Only a number: as it was typed.
    match crate::text::strip_tag(&name).trim() {
        "" => name,
        plain => plain.to_string(),
    }
}

fn with_number(typed: &str) -> String {
    let typed = typed.trim();
    let (name, number) = typed.split_at(typed.find('#').unwrap_or(typed.len()));
    // "Robin 4821": the number, its # left out. It always has four digits: fewer
    // are a part of the name ("Agent 47"), and that stays as it was typed.
    if number.is_empty()
        && let Some((name, digits)) = name.rsplit_once(char::is_whitespace)
        && !name.trim_end().ends_with(']')
        && digits.chars().all(|c| c.is_ascii_digit())
    {
        match digits.len() {
            4 => return with_number(&format!("{name}#{digits}")),
            1..=3 => return typed.to_string(),
            _ => {}
        }
    }
    let boxed = name.strip_prefix('[').and_then(|n| n.split_once(']')).map(|(_, n)| n);
    let mut words = boxed.unwrap_or(name).split_whitespace();
    match (words.next(), words.next(), words.next()) {
        (Some(only), None, _) => format!("{only}{number}"),
        (Some(tag), Some(name), None) if tag.chars().count() <= crate::text::TAG_MAX && !name.starts_with('[') => format!("{name}{number}"),
        _ => typed.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_club_tag_typed_with_the_name_is_left_out() {
        let is = |typed: &str| Settings { player_name: typed.into(), ..Default::default() }.sanitized().player_name;
        for typed in ["Ranger", " Ranger ", "[ABC] Ranger", "[ABC]Ranger", "ABC Ranger", "[A B] Ranger"] {
            assert_eq!(is(typed), "Ranger", "{typed}");
        }
        for typed in ["Ranger#1234", "Ranger #1234", "[ABC] Ranger#1234", "ABCDE Ranger#1234"] {
            assert_eq!(is(typed), "Ranger", "{typed}");
        }
        // The number without its #: a short name was taken for a tag, and only the
        // number stayed ("Robin 4821", tried in 0.5.0 on 2026-12-27).
        for typed in ["Robin 4821", "[ABC] Robin 4821", "ABC Robin 4821", "Robin#4821"] {
            assert_eq!(is(typed), "Robin", "{typed}");
        }
        assert_eq!(is("Ranger 1234"), "Ranger");
        assert_eq!(is("[ABC] 4821"), "4821", "a name of digits behind a tag");
        for typed in ["Agent 47", "Big Red Fox 79"] {
            assert_eq!(is(typed), typed, "fewer than four digits are a part of the name");
        }
        assert_eq!(is("Ninja [ABC]"), "Ninja [ABC]", "a tag behind it isn't the name");
        // No name behind it, or no tag in front of it: as it was typed.
        for typed in ["", "[ABC]", "[ABC", "#1234", "Dm.Caccam", "Lone Star Ranger", "Lonestar Ranger"] {
            assert_eq!(is(typed), typed);
        }
    }

    /// Max stays within H.264 level 5.2 (1440p120 is 1.73M macroblocks/s of
    /// its 2.07M; the encoder picks the level) and the per-hour estimate
    /// matches the UI's.
    #[test]
    fn max_quality_preset() {
        let p = Quality::Max.preset();
        assert_eq!((p.height, p.fps), (1440, 120));
        let mbs = (2560 / 16) * (1440 / 16) * p.fps;
        assert!(mbs <= 2_073_600);
        assert!((Quality::Max.gb_per_hour() - 18.1).abs() < 0.1);
        let q: Quality = serde_json::from_str("\"max\"").unwrap();
        assert_eq!(q, Quality::Max);
    }

    #[test]
    fn a_folder_used_before_is_remembered_until_it_is_used_again() {
        let to = |s: &Settings, dir: &str| Settings { recordings_dir: dir.into(), older_dirs: vec![r"X:\made up".into()], ..s.clone() }.after(s, false).older_dirs;
        let paths = |v: &[&str]| v.iter().map(PathBuf::from).collect::<Vec<_>>();
        let a = Settings { recordings_dir: r"Q:\A".into(), ..Default::default() };
        let at = |dir: &str, older: &[&str]| Settings { recordings_dir: dir.into(), older_dirs: paths(older), ..a.clone() };
        assert_eq!(to(&a, r"q:\a\"), paths(&[]), "only written another way");
        assert_eq!(to(&a, r"Q:\B"), paths(&[r"Q:\A"]));
        // A's drive wasn't there when the app started, so games went to B:
        // B stays known too when C is picked.
        assert_eq!(to(&at(r"Q:\B", &[r"Q:\A"]), r"Q:\C"), paths(&[r"Q:\B", r"Q:\A"]));
        let b = at(r"Q:\B", &[r"Q:\C", r"Q:\A"]);
        assert_eq!(to(&b, r"Q:\A"), paths(&[r"Q:\B", r"Q:\C"]));
        // Saved and opened again; without any, nothing new is in the file.
        let text = serde_json::to_string(&b).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&text).unwrap().older_dirs, b.older_dirs);
        assert!(!serde_json::to_string(&a).unwrap().contains("older_dirs"));
    }

    /// Footage made smaller can't be brought back: only once it was chosen.
    #[test]
    fn footage_stays_as_it_is_until_a_size_is_chosen() {
        let dir = std::env::temp_dir().join(format!("finals_settings_shrink_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("settings.json");
        let read = |text: Option<&str>| {
            let _ = std::fs::remove_file(&p);
            if let Some(t) = text {
                std::fs::write(&p, t).unwrap();
            }
            Settings::load_from(&p).shrink
        };
        assert_eq!(read(None), Shrink::Off, "a new install");
        assert_eq!(read(Some(r#"{"player_name":"x"}"#)), Shrink::Off, "saved before it existed");
        assert_eq!(read(Some("{ broken")), Shrink::Off);
        for (text, is) in [("true", Shrink::Off), ("\"tiny\"", Shrink::Off), ("\"better\"", Shrink::Better), ("\"smaller\"", Shrink::Smaller)] {
            assert_eq!(read(Some(&format!(r#"{{"player_name":"kept","shrink":{text}}}"#))), is, "{text}");
            assert_eq!(Settings::load_from(&p).player_name, "kept");
        }
        for to in [Shrink::Off, Shrink::Better, Shrink::Smaller] {
            let s = serde_json::to_string(&Settings { save_as: None, shrink: to, ..Default::default() }).unwrap();
            assert_eq!(read(Some(&s)), to);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Recordings from under the app's old name stay where they are.
    #[test]
    fn a_folder_with_the_old_name_stays_in_use() {
        let dir = std::env::temp_dir().join(format!("finals_settings_folder_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(first_folder(&dir), dir.join("Showcase"), "a new install");
        std::fs::create_dir_all(dir.join("THE FINALS Showcase")).unwrap();
        assert_eq!(first_folder(&dir), dir.join("THE FINALS Showcase"));
        std::fs::create_dir_all(dir.join("THE FINALS Post Game")).unwrap();
        assert_eq!(first_folder(&dir), dir.join("THE FINALS Post Game"));
        std::fs::create_dir_all(dir.join("Finals Tracker")).unwrap();
        assert_eq!(first_folder(&dir), dir.join("Finals Tracker"));
        // Saved settings have their own folder.
        let p = dir.join("settings.json");
        std::fs::write(&p, r#"{"recordings_dir":"D:\\Finals Tracker"}"#).unwrap();
        assert_eq!(Settings::load_from(&p).recordings_dir, PathBuf::from(r"D:\Finals Tracker"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 1080p at 30 fps, 16 Mbps: at 6 Mbps the kill feed smeared too much to
    /// read (bots game 2026-12-04, the user saw it too). Space is won back
    /// later by shrinking footage once it has been read.
    #[test]
    fn hd30_quality_preset() {
        let p = Quality::Hd30.preset();
        assert_eq!((p.height, p.fps, p.bitrate), (1080, 30, 16_000_000));
        assert!((Quality::Hd30.gb_per_hour() - 7.27).abs() < 0.01);
        let q: Quality = serde_json::from_str("\"hd30\"").unwrap();
        assert_eq!(q, Quality::Hd30);
    }

    /// 1080p30 is the lowest quality: 720p footage misread the RS (28,550
    /// for 27,213, 2026-12-03) and the reader is tuned on 1080p. New
    /// installs start on it, and saved Low or Medium settings move up to it.
    #[test]
    fn hd30_is_the_default_and_the_floor() {
        assert_eq!(Settings::default().quality, Quality::Hd30);
        for old in ["low", "medium"] {
            let s: Settings = serde_json::from_str(&format!(r#"{{"player_name":"X","quality":"{old}"}}"#)).unwrap();
            assert_eq!(s.quality, Quality::Hd30, "{old}");
        }
        assert_eq!(serde_json::to_string(&Quality::Hd30).unwrap(), "\"hd30\"");
    }

    /// A new install shows setup; settings saved before it existed skip it.
    #[test]
    fn first_run_shows_setup() {
        let fresh = Settings::default();
        assert!(!fresh.setup_done);
        let old: Settings = serde_json::from_str(r#"{"player_name":"X","quality":"low"}"#).unwrap();
        assert!(old.setup_done);
        let round: Settings = serde_json::from_str(&serde_json::to_string(&fresh).unwrap()).unwrap();
        assert!(!round.setup_done);
    }

    /// Diagnostic screenshots are opt-in: nothing extra is saved by default.
    #[test]
    fn diagnostics_off_by_default() {
        assert!(!Settings::default().diagnostics);
    }

    /// There is no Windows-startup or close-to-tray choice any more (the app
    /// starts with the game and the tray follows the game), but settings
    /// files that still hold them load fine, and they are not written back.
    #[test]
    fn old_startup_settings_still_load_and_are_dropped() {
        let s: Settings = serde_json::from_str(r#"{"start_with_windows":true,"close_to_tray":false}"#).unwrap();
        let json = serde_json::to_string(&s).unwrap();
        assert!(!json.contains("start_with_windows") && !json.contains("close_to_tray"), "{json}");
    }

    #[test]
    fn the_recordings_folder_must_be_a_full_path() {
        let refused = |dir: &str| Settings { recordings_dir: dir.into(), ..Default::default() }.refused();
        for bad in ["", "Videos", r"Videos\Finals", r"D:Videos", r"\Videos", r"..\Videos", r#""D:\Videos""#] {
            assert!(refused(bad).is_some(), "{bad}");
        }
        for good in [r"D:\", r"D:\My Videos", "D:/Videos", r"\\nas\games\Finals"] {
            assert_eq!(refused(good), None, "{good}");
        }
        assert_eq!(Settings::default().refused(), None);
    }

    /// Hardware is the default; settings saved while Standard was move to
    /// it once, and a later choice of Standard stays.
    #[test]
    fn hardware_is_the_default_engine() {
        assert_eq!(Settings::default().capture_engine, CaptureEngine::Hardware);
        let old: Settings = serde_json::from_str(r#"{"capture_engine":"standard"}"#).unwrap();
        assert_eq!(old.sanitized().capture_engine, CaptureEngine::Hardware);
        let chosen: Settings = serde_json::from_str(r#"{"capture_engine":"standard","engine_default":1}"#).unwrap();
        assert_eq!(chosen.sanitized().capture_engine, CaptureEngine::Standard);
    }

    #[test]
    fn record_filter_picks_modes() {
        let mut s = Settings::default();
        assert!(s.wants_mode(Some("Quick Cash")) && s.wants_mode(None));
        s.record_filter = RecordFilter::Ranked;
        assert!(s.wants_mode(Some("Ranked")) && !s.wants_mode(Some("Quick Cash")));
        assert!(s.wants_mode(None), "unknown mode: keep recording until it's read");
        // Ranked games were read as this (2026-12-04 20:57 and 22:23).
        assert!(s.wants_mode(Some("Tournament")) && s.wants_mode(Some("Something New")), "not surely another mode");
        assert!(["World Tour", "Cashout (Bots)"].iter().all(|m| !s.wants_mode(Some(m))));
        s.record_filter = RecordFilter::Custom;
        s.record_modes = vec!["Quick Cash".into()];
        assert!(s.wants_mode(Some("Quick Cash")) && !s.wants_mode(Some("Ranked")) && !s.wants_mode(Some("Bank It")));
        s.record_modes = vec!["World Tour".into()];
        assert!(s.wants_mode(Some("Tournament")) && s.wants_mode(Some("World Tour")) && !s.wants_mode(Some("Quick Cash")));
    }

    /// Whoever plays with a smaller HUD keeps it, as the newest game's report has it: once, and
    /// never over what was set by hand.
    #[test]
    fn the_hud_of_the_newest_report_is_taken_over_once() {
        let dir = std::env::temp_dir().join(format!("finals_settings_hud_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (now, before, none) = (dir.join("now"), dir.join("before"), dir.join("none"));
        for d in [&now, &before] {
            std::fs::create_dir_all(d.join("sessions")).unwrap();
        }
        let report = |d: &Path, id: &str, text: &str| std::fs::write(d.join("sessions").join(format!("{id}.json")), text).unwrap();
        let start = || Settings { recordings_dir: now.clone(), older_dirs: vec![before.clone()], ..Default::default() };
        let mut s = start();
        assert!(s.take_hud(&none) && s.hud_known && s.hud() == HudLayout::default(), "no game yet");
        assert!(!s.take_hud(&none), "once");
        // The newest one that says it, in whichever folder; one that can't be read is passed by.
        report(&now, "2026-12-01_10-00-00", r#"{"id":"a","layout":{"hud_scale":0.7}}"#);
        report(&before, "2026-12-30_10-00-00", r#"{"id":"b","layout":{"ui_aspect":2.3333333,"hud_aspect":1.7777778,"hud_scale":0.85,"render_aspect":1.3333334,"slant":true}}"#);
        report(&now, "2026-12-31_10-00-00", r#"{"id":"c"}"#);
        report(&now, "2026-12-31_11-00-00", "{");
        let mut s = start();
        assert!(s.take_hud(&none));
        assert_eq!((s.hud_size, s.hud_shape.as_str(), s.menu_shape.as_str(), s.stretched_from.as_str()), (85.0, "16:9", "21:9", "4:3"));
        let l = s.hud();
        assert!((l.hud_scale - 0.85).abs() < 1e-6 && l.hud_aspect == Some(16.0 / 9.0) && l.ui_aspect == Some(21.0 / 9.0) && l.render_aspect == Some(4.0 / 3.0));
        // Set by hand before it was ever looked for.
        let mut by_hand = Settings { hud_size: 90.0, ..start() }.sanitized().after(&start(), true);
        assert!(!by_hand.take_hud(&none) && by_hand.hud_size == 90.0);
        // The folder's drive is away: asked again.
        let mut away = Settings { recordings_dir: none.join("gone"), ..Default::default() };
        assert!(!away.take_hud(&none) && !away.hud_known);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Back on an older version, which knows no "only the game": the mic stays off there too, and
    /// the one picked is there again once it's switched off here.
    #[test]
    fn only_the_game_leaves_the_mic_off_in_an_older_version_too() {
        let p = std::env::temp_dir().join(format!("finals_settings_mic_{}.json", std::process::id()));
        for mic in ["yeti", "", MIC_OFF] {
            let s = Settings { game_only: true, mic_device: mic.into(), ..Default::default() };
            s.save_to(&p).unwrap();
            let file: serde_json::Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
            assert_eq!(file["mic_device"], MIC_OFF);
            let mut now = Settings::load_from(&p);
            assert!(now.game_only && now.mic().is_none() && now.mic_device == mic && now.mic_kept.is_none());
            now.game_only = false;
            now.save_to(&p).unwrap();
            assert!(!std::fs::read_to_string(&p).unwrap().contains("mic_kept"));
            assert_eq!(Settings::load_from(&p).mic_device, mic);
        }
        std::fs::remove_file(&p).unwrap();
    }

    #[test]
    fn a_hud_that_cant_be_is_the_games_default() {
        let of = |json: &str| serde_json::from_str::<Settings>(json).unwrap().sanitized();
        assert_eq!(of("{}").hud(), HudLayout::default());
        let s = of(r#"{"hud_size":5,"hud_shape":"wide","menu_shape":"1:0","stretched_from":"fill"}"#);
        assert_eq!((s.hud_size, s.hud_shape.as_str(), s.menu_shape.as_str(), s.stretched_from.as_str()), (30.0, "fill", "16:9", ""));
        for v in SHAPES.iter().chain([&FILL]) {
            let s = of(&format!(r#"{{"hud_shape":"{v}","menu_shape":"{v}"}}"#));
            assert_eq!((s.hud_shape.as_str(), s.menu_shape.as_str()), (*v, *v));
        }
        // One that isn't offered stays what it is, however often it is saved.
        let s = of(r#"{"hud_shape":"2.3889:1"}"#);
        assert_eq!((s.hud_shape.as_str(), s.clone().sanitized().hud_shape.as_str()), ("2.3889:1", "2.3889:1"));
    }

    #[test]
    fn music_and_mic_choice() {
        // No music by default, with Windows' default mic; old settings get the same.
        let mut s = Settings::default();
        assert!(s.voice_only && s.record_audio);
        assert_eq!(s.mic(), Some(None));
        let old = |json: &str| serde_json::from_str::<Settings>(json).unwrap().sanitized();
        let was = old(r#"{"player_name":"X","split_audio":true,"mic_device":"yeti"}"#);
        assert!(was.voice_only && was.mic() == Some(Some("yeti".into())));
        // Whoever had no mic or no sound at all keeps it like that.
        let was = old(r#"{"split_audio":false,"mic_device":"yeti"}"#);
        assert!(was.voice_only && was.split_audio && was.record_audio && was.mic().is_none());
        assert!(!old(r#"{"record_audio":false}"#).record_audio);
        // Only the game: no mic, and the one picked is still there after.
        let only = old(r#"{"game_only":true,"mic_device":"yeti"}"#);
        assert!(only.game_only && only.mic().is_none() && only.mic_device == "yeti" && !s.game_only);
        // Picked, it stays.
        assert!(!old(&serde_json::to_string(&Settings { voice_only: false, ..Default::default() }).unwrap()).voice_only);
        s.mic_device = MIC_OFF.into();
        assert_eq!(s.mic(), None);
        s.mic_device = "{0.0.1.00000000}.{abc}".into();
        assert_eq!(s.mic(), Some(Some("{0.0.1.00000000}.{abc}".into())));
        let round: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(round.mic(), s.mic());
    }

    /// The figure shown is what a 1080p30 file is at its full rate: two
    /// minutes of 2026-12-04 18:33 are 242,731,163 bytes. A quiet picture
    /// takes less, never more.
    #[test]
    fn storage_figures_match_the_files() {
        let measured = 242_731_163.0 * 30.0 / 1e9;
        let of = |v: SaveAs| footage_rates(&Settings { save_as: Some(v), ..Default::default() }, 1.0);
        let r = of(FULL);
        assert!((r.now.gb_per_hour - measured).abs() < 0.05, "{} shown, {measured} on disk", r.now.gb_per_hour);
        assert!((of(HALF).now.gb_per_hour - 3.67).abs() < 0.01);
        assert!((r.tracks - 0.173).abs() < 0.001 && (r.tracks_no_mic - 0.13).abs() < 0.001);
        // The choices of before: about a third where the video card makes AV1,
        // else a half. High and Max have nothing to spare.
        let before = |quality, shrink| footage_rates(&Settings { save_as: None, quality, shrink, ..Default::default() }, 1.0).now;
        let small = before(Quality::Hd30, Shrink::Smaller);
        let (gb, mbps) = if crate::shrink::can_av1() { (2.32, 5) } else { (3.67, 8) };
        assert!((small.gb_per_hour - gb).abs() < 0.01 && small.mbps == mbps && small.smaller && small.quality.is_none(), "{small:?}");
        for (q, mbps) in [(Quality::High, 10), (Quality::Max, 40)] {
            for to in [Shrink::Off, Shrink::Better, Shrink::Smaller] {
                let v = before(q, to);
                assert_eq!((v.mbps, v.smaller, v.gb_per_hour, v.quality), (mbps, false, q.gb_per_hour(), None));
            }
        }
    }

    /// 16:9, 16:10 and taller keep their figures; 21:9 and 32:9 take as much more
    /// as they are wider, with the same sound.
    #[test]
    fn a_wider_screen_takes_more_room() {
        let of = |v: SaveAs, size| footage_rates(&Settings { save_as: Some(v), ..Default::default() }, widening(size));
        for size in [(1920, 1080), (2560, 1440), (3840, 2160), (2560, 1600), (1080, 1920)] {
            assert_eq!(widening(size), 1.0, "{size:?}");
            let r = of(FULL, size);
            assert_eq!((r.now.gb_per_hour, r.now.mbps, r.now.recorded), (Quality::Hd30.gb_per_hour(), 16, Quality::Hd30.preset()));
            let plain: Vec<_> = PROVEN.iter().filter_map(|v| Some((v.mbps()?, v.saved()?.gb_per_hour()))).collect();
            assert!(r.choices.iter().all(|c| plain.contains(&(c.mbps, c.gb_per_hour))), "{:?}", r.choices);
        }
        for (size, full, half, mbps) in [((3440, 1440), 9.75, 4.91, 22), ((5120, 1440), 14.47, 7.27, 32)] {
            let (f, h) = (of(FULL, size), of(HALF, size));
            assert!((f.now.gb_per_hour - full).abs() < 0.01 && f.now.mbps == mbps, "{:?}", f.now);
            assert!((h.now.gb_per_hour - half).abs() < 0.01 && h.now.smaller, "{:?}", h.now);
            assert_eq!(h.now.recorded, f.now.recorded);
            assert!(f.choices.contains(&f.now) && f.choices.contains(&h.now), "the list and the choice say the same");
        }
    }

    /// These are what `shrink` makes: the page may not promise another size.
    #[test]
    fn the_proven_choices_are_what_the_app_does() {
        let (low, av1, medium) = ((720, 30, Some(Level::Low), 4, true), (720, 30, Some(Level::Av1), 5, true), (720, 30, Some(Level::Medium), 8, true));
        let (half, large, full) = ((1080, 30, Some(Level::Low), 8, true), (1080, 30, Some(Level::Av1), 11, true), (1080, 30, Some(Level::Medium), 16, false));
        let of = |can| choices(can).iter().map(|c| (c.height, c.fps, c.quality, c.mbps, c.smaller)).collect::<Vec<_>>();
        assert_eq!(of(true), [low, av1, medium, half, large, full]);
        assert_eq!(of(false), [low, medium, half, full], "a video card without AV1: not offered");
        let is = |lines, bits, av1| Some(crate::shrink::Target { lines: Some(lines), fps: 30.0, bits, av1 });
        assert_eq!(small(Level::Low).target(), is(720, 4_000_000, None));
        assert_eq!(small(Level::Medium).target(), is(720, 8_000_000, None));
        assert_eq!(small(Level::Av1).target(), is(720, 8_000_000, Some(5_333_332)), "Medium where AV1 fails after all");
        assert_eq!(SaveAs { quality: Level::Av1, ..FULL }.target(), is(1080, 16_000_000, Some(10_666_666)));
        assert_eq!(small(Level::Av1).on(|| false), small(Level::Medium), "settings from another PC");
        assert_eq!(SaveAs { quality: Level::Av1, ..FULL }.on(|| false), FULL);
        assert_eq!(Settings { save_as: Some(HALF), ..Default::default() }.save_target(), is(1080, 8_000_000, None));
        assert_eq!(Settings { save_as: Some(FULL), shrink: Shrink::Better, ..Default::default() }.save_target(), None);
        assert_eq!(Settings::default().save_target(), None, "nothing is made smaller before it's picked");
        assert_eq!(Settings { save_as: None, shrink: Shrink::Smaller, ..Default::default() }.save_target(), Shrink::Smaller.target());
        for v in PROVEN {
            assert_eq!(v.recorded().unwrap(), Quality::Hd30.preset(), "all are read from the same recording");
        }
        assert_eq!(Settings::default().record_preset(), Quality::Hd30.preset());
    }

    /// The stats are read from the recording: never under 1080p Medium, and
    /// never under what is saved.
    #[test]
    fn the_recording_is_at_least_what_the_reader_needs() {
        for (height, fps, m) in MBPS {
            for (quality, mbps) in [Level::Low, Level::Medium, Level::High].into_iter().zip(m) {
                let v = SaveAs { height, fps, quality };
                let (saved, rec) = (v.saved().unwrap(), v.recorded().unwrap());
                assert_eq!((v.mbps(), saved.bitrate), (Some(mbps), mbps * 1_000_000));
                assert!(rec.height >= 1080 && rec.height >= height && rec.fps == fps, "{v:?}: {rec:?}");
                assert!(rec.bitrate >= 16_000_000 && rec.bitrate >= saved.bitrate, "{v:?}: {rec:?}");
                assert_eq!(v.made_smaller(), height == 720 || quality == Level::Low, "{v:?}");
            }
        }
        let rec = |height, fps, quality| SaveAs { height, fps, quality }.recorded().unwrap();
        assert_eq!(rec(720, 60, Level::High), EncodePreset { height: 1080, fps: 60, bitrate: 24_000_000 });
        assert_eq!(rec(1080, 30, Level::High).bitrate, 24_000_000);
        assert_eq!(rec(1440, 60, Level::Low), EncodePreset { height: 1440, fps: 60, bitrate: 42_000_000 });
    }

    #[test]
    fn highlights_from_bot_matches_are_on_unless_switched_off() {
        let load = |text: &str| serde_json::from_str::<Settings>(text).unwrap().sanitized().bot_highlights;
        assert!(Settings::default().bot_highlights && load(r#"{"player_name":"X"}"#));
        assert!(!load(&serde_json::to_string(&Settings { bot_highlights: false, ..Default::default() }).unwrap()));
    }
    /// Settings from before `save_as` go on as they were, all of them. Only the name loses its number.
    #[test]
    fn older_settings_move_over_whole() {
        let load = |text: &str| serde_json::from_str::<Settings>(text).unwrap().sanitized();
        for (text, save, quality, shrink) in [
            (r#"{"quality":"hd30"}"#, Some(FULL), Quality::Hd30, Shrink::Off),
            (r#"{"quality":"low","shrink":"off"}"#, Some(FULL), Quality::Hd30, Shrink::Off),
            (r#"{"quality":"hd30","shrink":"better"}"#, Some(HALF), Quality::Hd30, Shrink::Better),
            (r#"{"quality":"hd30","shrink":"smaller"}"#, None, Quality::Hd30, Shrink::Smaller),
            (r#"{"quality":"high","shrink":"off"}"#, None, Quality::High, Shrink::Off),
            (r#"{"quality":"high","shrink":"better"}"#, None, Quality::High, Shrink::Better),
            (r#"{"quality":"max"}"#, None, Quality::Max, Shrink::Off),
        ] {
            let s = load(text);
            assert_eq!((s.save_as, s.quality, s.shrink), (save, quality, shrink), "{text}");
            assert_eq!(s.record_preset(), quality.preset(), "{text}");
            // Saved and opened again: the same.
            let again = load(&serde_json::to_string(&s).unwrap());
            assert_eq!((again.save_as, again.quality, again.shrink), (save, quality, shrink), "{text}, again");
        }
        let s = load(r#"{"player_name":"X#1","quality":"max","record_filter":"custom","record_modes":["Quick Cash"],"capture_engine":"standard","engine_default":1,"storage_cap_gb":77.0,"lead_in_s":9.0,"chunk_seconds":60,"mic_device":"yeti","record_audio":false,"game_process":"Mine*.exe","catch_up":true,"top500":false}"#);
        assert_eq!((s.record_filter, s.record_modes, s.capture_engine), (RecordFilter::Custom, vec!["Quick Cash".to_string()], CaptureEngine::Standard));
        assert_eq!((s.player_name.as_str(), s.storage_cap_gb, s.lead_in_s, s.chunk_seconds, s.mic_device.as_str(), s.game_process.as_str()), ("X", 77.0, 9.0, 60, "yeti", "Mine*.exe"));
        assert_eq!((s.record_audio, s.catch_up), (false, true));
    }

    /// Picking a way to save ends the choice from before.
    #[test]
    fn a_new_choice_takes_over_from_the_old_one() {
        for v in PROVEN {
            let s = Settings { save_as: Some(*v), quality: Quality::Max, shrink: Shrink::Smaller, ..Default::default() }.sanitized();
            assert_eq!((s.save_as, s.quality, s.shrink), (Some(*v), Quality::Hd30, match v.on(crate::shrink::can_av1) { FULL => Shrink::Off, SaveAs { quality: Level::Av1, .. } => Shrink::Smaller, _ => Shrink::Better }));
        }
    }

    /// A choice only a later version can do stays in the file, but isn't used.
    #[test]
    fn a_choice_not_proven_here_is_kept_and_not_used() {
        for (text, does) in [
            (r#"{"height":720,"fps":30,"quality":"high"}"#, HALF),
            (r#"{"height":1440,"fps":60,"quality":"high"}"#, FULL),
            (r#"{"height":2160,"fps":30,"quality":"medium"}"#, FULL),
        ] {
            let s = serde_json::from_str::<Settings>(&format!(r#"{{"player_name":"X","save_as":{text}}}"#)).unwrap().sanitized();
            assert_eq!((s.video(), s.record_preset()), (Some(does), Quality::Hd30.preset()), "{text}");
            assert_eq!(serde_json::to_value(s.save_as).unwrap(), serde_json::from_str::<serde_json::Value>(text).unwrap());
        }
        // One it can't even read: the fields of before say it.
        for bad in ["7", "null", r#"{"height":1080}"#, r#"{"height":1080,"fps":30,"quality":"ultra"}"#] {
            let s = serde_json::from_str::<Settings>(&format!(r#"{{"player_name":"X","shrink":"better","save_as":{bad}}}"#)).unwrap().sanitized();
            assert_eq!((s.player_name.as_str(), s.save_as), ("X", Some(HALF)), "{bad}");
        }
    }

    /// The version before `save_as` (e840954) opens a file of this one: every
    /// field it has, of the kind it knows. One it couldn't read would cost the
    /// player all settings.
    #[test]
    fn the_version_before_opens_this_ones_file() {
        #[derive(Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum OldQuality {
            Hd30,
            High,
            Max,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum OldFilter {
            All,
            Ranked,
            Custom,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum OldEngine {
            Standard,
            Hardware,
        }
        #[allow(dead_code)]
        #[derive(Deserialize)]
        struct Old {
            player_name: String,
            quality: OldQuality,
            record_audio: bool,
            recordings_dir: PathBuf,
            storage_cap_gb: f32,
            game_process: String,
            diagnostics: bool,
            diagnostics_cap_gb: f32,
            chunk_seconds: u32,
            lead_in_s: f32,
            capture_engine: OldEngine,
            engine_default: u32,
            record_filter: OldFilter,
            record_modes: Vec<String>,
            setup_done: bool,
            split_audio: bool,
            shrink: String,
            mic_device: String,
            catch_up: bool,
        }
        let far = SaveAs { height: 720, fps: 60, quality: Level::Low };
        for (save, quality, shrink) in [(Some(FULL), Quality::Hd30, "off"), (Some(HALF), Quality::Hd30, "better"), (Some(far), Quality::Hd30, "better"), (None, Quality::High, "off"), (None, Quality::Max, "off")] {
            for (filter, engine) in [(RecordFilter::All, CaptureEngine::Hardware), (RecordFilter::Ranked, CaptureEngine::Standard), (RecordFilter::Custom, CaptureEngine::Hardware)] {
                let s = Settings { player_name: "X".into(), save_as: save, quality, record_filter: filter, capture_engine: engine, older_dirs: vec![r"Q:\A".into()], limit_asks: Some(r"Q:\A".into()), ..Default::default() }.sanitized();
                let old: Old = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
                assert_eq!((old.player_name.as_str(), old.shrink.as_str()), ("X", shrink));
                assert!(matches!((old.quality, quality), (OldQuality::Hd30, Quality::Hd30) | (OldQuality::High, Quality::High) | (OldQuality::Max, Quality::Max)));
                assert!(matches!((old.record_filter, filter), (OldFilter::All, RecordFilter::All) | (OldFilter::Ranked, RecordFilter::Ranked) | (OldFilter::Custom, RecordFilter::Custom)));
                assert!(matches!((old.capture_engine, engine), (OldEngine::Standard, CaptureEngine::Standard) | (OldEngine::Hardware, CaptureEngine::Hardware)));
            }
        }
    }

    /// 15 GB is for new installs only. Everybody else keeps the limit he has:
    /// a lower one would delete recordings.
    #[test]
    fn only_a_new_install_starts_with_the_small_limit() {
        let dir = std::env::temp_dir().join(format!("finals_settings_cap_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("settings.json");
        let recorded = Settings::default().recordings_dir.is_dir();
        let new = Settings::load_from(&p);
        assert_eq!((new.storage_cap_gb, new.save_as, new.keep_sharp, new.saved_sharp), if recorded { (40.0, Some(FULL), true, true) } else { (15.0, Some(NEW), false, false) }, "nothing saved");
        for (text, cap) in [
            (r#"{"player_name":"x","storage_cap_gb":100.0}"#, 100.0),
            (r#"{"player_name":"x","storage_cap_gb":40.0}"#, 40.0),
            (r#"{"player_name":"x","storage_cap_gb":7.5}"#, 7.5),
            (r#"{"player_name":"x"}"#, 40.0),
        ] {
            std::fs::write(&p, text).unwrap();
            let s = Settings::load_from(&p);
            assert_eq!((s.storage_cap_gb, s.sharp()), (cap, crate::shrink::Sharp { games: Some(crate::shrink::SHARP_GAMES), saved: true }), "{text}");
            // Saved and opened again: the same.
            std::fs::write(&p, serde_json::to_string(&s).unwrap()).unwrap();
            assert_eq!(Settings::load_from(&p).storage_cap_gb, cap, "{text}, saved again");
        }
        // Nothing in it can be read: as a new player starts. But where there are
        // videos nothing gets smaller, and none goes unasked.
        for (i, text) in ["{ broken", "", "\0\0\0\0"].into_iter().enumerate() {
            std::fs::write(&p, text).unwrap();
            let home = dir.join(i.to_string());
            let load = || Settings::load_with(&p, Settings { recordings_dir: home.clone(), ..Default::default() });
            let all = |s: &Settings| (s.storage_cap_gb, s.save_as, s.keep_sharp, s.saved_sharp, s.setup_done, s.limit_asks.is_some());
            assert_eq!(all(&load()), (NEW_CAP_GB, Some(NEW), false, false, false, false), "{text:?}: no folder");
            std::fs::create_dir_all(home.join("chunks")).unwrap();
            assert_eq!(all(&load()), (NEW_CAP_GB, Some(NEW), false, false, false, false), "{text:?}: nothing recorded");
            std::fs::write(home.join("chunks").join("a.mp4"), "x").unwrap();
            assert_eq!(all(&load()), (40.0, Some(FULL), true, true, true, true), "{text:?}: a video");
        }
        // One value this version doesn't know: the others stand.
        std::fs::write(&p, r#"{"player_name":"x","storage_cap_gb":200.0,"recordings_dir":"Q:\\A","capture_engine":"next"}"#).unwrap();
        let s = Settings::load_from(&p);
        assert_eq!((s.player_name.as_str(), s.storage_cap_gb, s.capture_engine, s.limit_asks), ("x", 200.0, CaptureEngine::Hardware, None));
        // The limit isn't known: no video goes unasked, and the file is kept.
        for text in ["{ broken", r#"{"player_name":"x","storage_cap_gb":"a lot"}"#] {
            std::fs::write(&p, text).unwrap();
            let s = Settings::load_from(&p);
            assert_eq!(s.limit_asks.as_ref(), Some(&s.recordings_dir), "{text}");
            s.save_to(&p).unwrap();
            assert_eq!(std::fs::read_to_string(dir.join("settings.damaged.json")).unwrap(), text);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
