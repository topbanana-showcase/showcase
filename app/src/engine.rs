//! Orchestrator: watches for the game, runs capture/audio/OCR, feeds the
//! detector and session manager, saves reports and enforces retention.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use parking_lot::Mutex;
use serde::Serialize;
use windows_capture::capture::{CaptureControl, GraphicsCaptureApiHandler};
use windows_capture::graphics_capture_api::GraphicsCaptureApi;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings, MinimumUpdateIntervalSettings,
    SecondaryWindowSettings, Settings as CapSettings,
};
use windows_capture::window::Window;

use crate::audio::{self, AudioPacket};
use crate::capture::{Capture, CaptureEvent, OcrFrame, RecordConfig, Shared};
use crate::clock;
use crate::detector::Detector;
use crate::diagnostics::{self, Diagnostics};
use crate::game;
use crate::hud::HudProfile;
use crate::ocr::Ocr;
use crate::session::{Action, EventKind, FinalizeReason, Phase, SessionManager, Stats};
use crate::settings::{Settings, config_dir};
use crate::shrink::Left;
#[cfg(test)]
use crate::shrink::SHARP_GAMES;
use crate::store::Store;
use crate::types::{Observation, Signal, Source};
use crate::voice;

use crate::overhead::FILE as BENCHMARK_FILE;

#[derive(Debug, Clone, Serialize, Default)]
pub struct LiveMatch {
    pub label: String,
    pub stats: Stats,
    pub ended: bool,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct LiveSession {
    pub id: String,
    pub started_ms: i64,
    pub mode: Option<String>,
    pub tournament: bool,
    pub matches: Vec<LiveMatch>,
    pub totals: Stats,
}

/// What closing the app would leave for its next start: games to be read and
/// videos to be made smaller, the ones under way included, and whether a video
/// or clip is being saved.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Work {
    pub read: usize,
    pub shrink: usize,
    pub saving: bool,
}

impl Work {
    pub fn any(self) -> bool {
        self != Self::default()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub game_running: bool,
    pub capturing: bool,
    pub recording: bool,
    /// See `Engine::in_play`: other heavy work waits.
    pub in_play: bool,
    /// See `Engine::lobby_since`: games are read there, until the next match.
    pub in_lobby: bool,
    pub phase: Phase,
    pub live: Option<LiveSession>,
    /// What is wrong now, in plain words (`Trouble`).
    pub errors: Vec<String>,
    /// THE FINALS is open and can't be recorded, or a game is on and isn't: why.
    pub not_recorded: Option<&'static str>,
    /// The games whose reports can't be read (see `Store::damaged`).
    pub damaged: Vec<String>,
    pub footage_gb: f32,
    pub cap_gb: f32,
    /// What the footage may take up now: less than `cap_gb` when the drive
    /// has no room for that much.
    pub limit_gb: f32,
    /// What of the footage goes as games waiting for it are made smaller.
    pub soon_gb: f32,
    /// The recordings' drive is almost full: what it still has free.
    pub drive_low_gb: Option<f32>,
    pub ocr_ms: f32,
    /// Windows can read English text. While it can't, games are recorded and
    /// wait to be read.
    pub ocr_ok: bool,
    /// HDR is on in Windows, which the app isn't made for. Whether the game uses it isn't known.
    pub game_hdr: bool,
    pub player_name_missing: bool,
    pub diagnostics: bool,
    /// The benchmark (`crate::overhead`): how long it still takes while it
    /// runs, whether it waits for the game, and the last one's result.
    pub overhead_test: Option<String>,
    pub benchmark_waiting: bool,
    /// It waits because the game on screen has other rounds in its report.
    pub benchmark_next: bool,
    /// It runs, but the game's overlay can't be read.
    pub benchmark_unread: bool,
    pub benchmark: Option<crate::overhead::Benchmark>,
    /// A game is in progress, but its mode isn't recorded (settings).
    pub skipped_mode: Option<String>,
    pub last_frame_age_ms: i64,
    pub profile_warning: Option<String>,
    /// The chosen recordings folder can't be used (its drive is missing):
    /// which, and where games are recorded instead.
    pub folder_missing: Option<(std::path::PathBuf, std::path::PathBuf)>,
    /// Where games go now, and whether a chosen folder waits until the game
    /// is closed.
    pub folder: std::path::PathBuf,
    pub folder_waits: bool,
    /// Capture/encode cost of the current (or last) chunk.
    pub perf: Option<crate::capture::PerfSummary>,
    /// True when the Hardware engine is selected but fell back to Standard.
    pub engine_fallback: bool,
    /// And why, for the player, if it happened since the app started.
    pub engine_note: Option<&'static str>,
    /// The game whose recording is being read now, and how far along (%).
    pub reading: Option<(String, u8)>,
    /// The games read after it, first to last.
    pub to_read: Vec<String>,
    /// Those of them that are read even while THE FINALS is open ("Read now").
    pub read_now: Vec<String>,
    /// The game whose footage is being made smaller now, and how far along (%).
    pub shrinking: Option<(String, u8)>,
    /// The games whose footage is made smaller after it, first to last.
    pub to_shrink: Vec<String>,
    /// How many of them this PC couldn't, in this run of the app.
    pub shrink_failed: usize,
    /// Windows doesn't give the game's sound by itself: videos have everything
    /// the PC plays, and no mic.
    pub whole_sound: bool,
    /// The voice apps that are open.
    pub voice_apps: Vec<String>,
    /// THE FINALS has closed and the app leaves in a while.
    pub leaving_soon: bool,
    /// ... but not before what it waits for is done.
    pub finishing: bool,
    pub work: Work,
}

/// What the player is told about, for as long as it lasts. What exactly went
/// wrong is only in the log.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Trouble {
    /// Until the game is captured, or closed.
    Capture,
    /// Until a file begun after it is finished.
    Recording,
    /// Until all of it is saved.
    Saving,
    /// Until what no game needs could go again.
    CleaningUp,
    /// Until a game is read, or asked to be.
    ReadAgain,
    /// Until they are switched off once more.
    ExtraPictures,
}

impl Trouble {
    fn words(self) -> &'static str {
        match self {
            Self::Capture => "THE FINALS can't be recorded right now. Showcase keeps trying. If this doesn't go away, restart THE FINALS.",
            Self::Recording => "The recording stopped for a moment, so part of your last game may be missing.",
            Self::Saving => "Your last game couldn't be saved yet. Is the drive full or unplugged? Showcase will keep trying.",
            Self::CleaningUp => "Showcase can't delete old videos right now, so they may take up more space than your limit.",
            Self::ReadAgain => "Showcase couldn't redo a game's stats, so it keeps the old ones.",
            Self::ExtraPictures => "Some of the extra pictures couldn't be deleted. You'll find them in your videos folder, under diagnostics.",
        }
    }
}

pub enum Command {
    SettingsChanged(Settings),
    FinishSession,
    Bookmark,
    /// "Read now". True: also while THE FINALS is open, for this game only.
    ReadNow(String, bool),
    /// Read this finished game again (`postmatch::read_again` noted it): its
    /// id, and the folder it is in.
    ReadAgain(String, std::path::PathBuf),
    /// Leave by itself in a while (`lifecycle::STAY_MS`), or after all not.
    LeaveLater(bool),
    /// The same, but only once all of `Work` is done: the player closed the
    /// window and wants it finished.
    FinishThenLeave,
    /// THE FINALS is being started: it isn't running yet.
    GameComing,
    /// Only finish the reading, from a while after now on, and record nothing
    /// (started with the PC), or be the normal app again.
    CatchUp(bool),
    /// Reports changed: some may have work waiting now.
    LookForWork,
    /// Measure what the app costs the game (6 minutes of play).
    OverheadTest,
    /// Not after all, or no further.
    OverheadStop,
    Shutdown,
}

pub enum EngineEvent {
    Status(Status),
    SessionSaved(String),
    /// Post-match work changed a saved report (event times).
    SessionUpdated(String),
    GameDetected,
    /// THE FINALS has exited (its last game is already finalised).
    GameClosed,
    /// It hasn't come back in the time it was given.
    TimeToLeave,
    /// A new version is ready and nothing goes on (`updates::may_install`).
    TimeToUpdate,
}

#[derive(Clone)]
pub struct EngineHandle {
    pub tx: Sender<Command>,
    pub status: Arc<Mutex<Option<Status>>>,
    /// The engine thread: joined after `Command::Shutdown` so leaving waits
    /// for the last chunk and post-match work.
    pub thread: Arc<Mutex<Option<std::thread::JoinHandle<()>>>>,
    /// Set when leaving shouldn't wait for the reading (see `lifecycle`).
    pub hurry: Arc<AtomicBool>,
    /// The games being saved as a video or a clip (one video at a time; a montage
    /// is of several games): their footage isn't deleted. Locked before the
    /// store, never inside it.
    pub saving: Arc<Mutex<Vec<String>>>,
    /// The game whose report is open in the window: its footage isn't
    /// swapped for a smaller copy while it may be playing. Locked after
    /// `saving`, before the store.
    pub open: Arc<Mutex<Option<String>>>,
    /// A game still waits to be read, or is being read (true until the engine
    /// has looked).
    pub waiting: Arc<AtomicBool>,
    pub update: Arc<crate::updates::Signal>,
}

/// A game shorter than this says nothing about its mic.
const MIC_GAME_MS: i64 = 180_000;

/// What is recorded with these settings, where this Windows `can` give the sound
/// of one program by itself or not.
fn wanted(s: &Settings, can: bool) -> audio::Wanted {
    audio::Wanted { split: s.record_audio && can, voice_only: s.voice_only, game_only: s.game_only, mic: s.mic() }
}

struct CaptureRun {
    control: Option<CaptureControl<Capture, anyhow::Error>>,
    audio: AudioRun,
}

/// The sound threads of a capture run.
struct AudioRun {
    stop: Arc<AtomicBool>,
    threads: Vec<std::thread::JoinHandle<()>>,
    /// The game's process ID (for its process loopback), from the process list.
    game_pid: u32,
    /// What it was started with.
    with: audio::Wanted,
}

impl AudioRun {
    fn start(tx: &Sender<AudioPacket>, with: audio::Wanted, game_pid: u32, voices: &audio::Voices, loudest: &Arc<AtomicU32>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let sources = audio::sources(&with, game_pid).into_iter().map(|src| audio::spawn_source(tx.clone(), stop.clone(), src, loudest.clone()));
        // Only the game: the track is there, and no app is ever in it.
        let voices = if with.game_only { Default::default() } else { voices.clone() };
        let voice = (with.split && with.voice_only).then(|| audio::spawn_voice(tx.clone(), stop.clone(), voices));
        Self { stop: stop.clone(), threads: sources.chain(voice).collect(), game_pid, with }
    }

    fn stop(self) {
        self.stop.store(true, Ordering::Relaxed);
        for t in self.threads {
            let _ = t.join();
        }
    }
}

impl CaptureRun {
    fn stop(mut self) {
        if let Some(c) = self.control.take() {
            let _ = c.stop();
        }
        self.audio.stop();
    }
}

/// No border around the game and frames no faster than the recording takes
/// them, each only where this Windows can do it (before 24H2 not all can):
/// asked for where it can't, the capture doesn't start at all. Without them
/// Windows draws its border, and `Capture::record` skips the extra frames.
fn capture_extras(border: bool, interval: bool, every: Duration) -> (DrawBorderSettings, MinimumUpdateIntervalSettings) {
    (
        if border { DrawBorderSettings::WithoutBorder } else { DrawBorderSettings::Default },
        if interval { MinimumUpdateIntervalSettings::Custom(every) } else { MinimumUpdateIntervalSettings::Default },
    )
}

pub fn start(settings: Settings, on_event: Arc<dyn Fn(EngineEvent) + Send + Sync>) -> EngineHandle {
    let (tx, rx) = unbounded::<Command>();
    let status = Arc::new(Mutex::new(None));
    let st2 = status.clone();
    let hurry = Arc::new(AtomicBool::new(false));
    let uses = crate::shrink::InUse::default();
    let (saving, open) = (uses.saving.clone(), uses.open.clone());
    let hurry2 = hurry.clone();
    let waiting = Arc::new(AtomicBool::new(true));
    let waiting2 = waiting.clone();
    let update = Arc::new(crate::updates::Signal::default());
    let update2 = update.clone();
    let thread = std::thread::Builder::new()
        .name("engine".into())
        .spawn(move || {
            let mut e = Engine::new(settings, on_event, st2);
            // Recorded while the chosen folder was missing.
            e.spare = Some(crate::folders::spare());
            e.look_in_folders();
            e.hurry = hurry2;
            e.uses = uses;
            e.waiting = waiting2;
            e.update = update2;
            e.start_entry = Box::new(crate::startup::WindowsRun);
            e.run(rx);
        })
        .expect("spawn engine");
    EngineHandle { tx, status, thread: Arc::new(Mutex::new(Some(thread))), hurry, saving, open, waiting, update }
}

/// The round the benchmark runs in is left out, whole; no other is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BenchmarkRound {
    No,
    /// On screen, also once the benchmark is over.
    On,
    /// Over: its results screens may show, until the menu or the next round.
    Over,
}

/// A benchmark asked for and not begun by then is off again: forgotten, it
/// would take a round of a game days later.
const BENCHMARK_WAIT_MS: i64 = 30 * 60_000;

struct Engine {
    /// A running overhead test.
    overhead: Option<crate::overhead::OverheadTest>,
    /// The health bar was seen during the open report. Never seen: the
    /// report says so (its rounds are read from the footage either way).
    hud_seen: bool,
    /// Asked for, and when; starts in the next round of a game that has none
    /// in its report yet.
    overhead_pending: Option<i64>,
    benchmark_round: BenchmarkRound,
    /// The open report has a round that is over.
    round_before: bool,
    benchmark: Option<crate::overhead::Benchmark>,
    settings: Settings,
    on_event: Arc<dyn Fn(EngineEvent) + Send + Sync>,
    status_out: Arc<Mutex<Option<Status>>>,
    store: Store,
    detector: Detector,
    manager: SessionManager,
    shared: Arc<Shared>,
    cap_events: Receiver<CaptureEvent>,
    audio_tx: Sender<AudioPacket>,
    obs_rx: Receiver<(Observation, f32)>,
    boost_until: Arc<AtomicI64>,
    diag: Arc<Mutex<Option<Diagnostics>>>,
    diag_enabled: Arc<AtomicBool>,
    ocr_ok: Arc<AtomicBool>,
    /// Shadow mode: the pixel check's readings and what it makes of them.
    pixel_watch: crate::pixelcheck::MatchWatch,
    /// Ends the recording when the game's last standout screen ends.
    record_end: crate::pixelcheck::RecordEnd,
    /// After a game: (its id, until when, where) to keep full-size stills
    /// of the results screens for reading after the match.
    stills_target: Arc<Mutex<Option<(String, i64, std::path::PathBuf)>>>,
    run: Option<CaptureRun>,
    game_running: bool,
    last_game_check: Instant,
    capture_retry_at: Instant,
    recent_saved: VecDeque<(String, i64)>,
    troubles: Vec<Trouble>,
    /// When `Trouble::Recording` was last seen.
    recording_failed_ms: i64,
    /// See `Store::report_problem`, and `Status::damaged`.
    report_problem: Option<String>,
    damaged: Vec<String>,
    ocr_ms: f32,
    last_autosave: Instant,
    last_status: Instant,
    profile_warning: Option<String>,
    frames_total: Arc<AtomicU64>,
    /// See `Status::game_hdr`: looked up at the start and when a game begins to be recorded.
    hdr: bool,
    /// Reports waiting for post-match work, done one at a time while no game
    /// is in progress.
    post_queue: crate::readqueue::ReadQueue,
    post_busy: Arc<AtomicBool>,
    post_stop: Arc<AtomicBool>,
    post_rx: Receiver<(String, PostOutcome)>,
    post_tx: Sender<(String, PostOutcome)>,
    last_post_check: Instant,
    hurry: Arc<AtomicBool>,
    /// The app leaves by itself this long (`stay`) after then.
    quiet_since: Option<Instant>,
    stay: Duration,
    /// All of `Work` is done before that (`Command::FinishThenLeave`), until the
    /// window is opened again.
    finish_first: bool,
    uses: crate::shrink::InUse,
    /// Games read, whose footage is still to be made smaller: worked on when
    /// none waits to be read, by the same thread, one at a time.
    shrink_queue: crate::readqueue::ReadQueue,
    shrink_stop: Arc<AtomicBool>,
    /// Read games without small pictures for their timeline (`dragpics`) or not
    /// looked at for the banner (`stage`) yet, oldest first; done newest first.
    drag_queue: crate::readqueue::ReadQueue,
    drag_stop: Arc<AtomicBool>,
    /// When saved highlights are looked through next, and how the reports were when it was
    /// last done and nothing was left to do.
    shorter_at: Instant,
    shorter_seen: Option<std::time::SystemTime>,
    /// What keeps `post_busy` is making footage smaller, not a read.
    shrinking: bool,
    /// The game whose footage that is (none: small pictures are being made).
    smaller_now: Option<String>,
    /// Not before then (the next in line can't be done yet).
    shrink_at: Instant,
    /// What the footage is being saved as, while `shrinking`.
    /// What the one made smaller now becomes, and `Settings::sharp` for it.
    shrink_to: Option<(crate::shrink::Target, crate::shrink::Sharp)>,
    /// Games whose footage couldn't be made smaller (`Left::Failed`): not tried
    /// again before the app's next start.
    shrink_left: std::collections::HashSet<String>,
    /// Games whose stars have been looked at since they were read (`save_stars`).
    starred: std::collections::HashSet<String>,
    /// Bytes that go as the games waiting for it are made smaller.
    soon: u64,
    /// See `shrink::wide`. Looked up between games, not during one.
    wide: f64,
    /// The app is closing: nothing new is made smaller, and nobody waits for it.
    leaving: bool,
    /// The mic's loudest sample since the last game, and since when this mic
    /// is the one recorded (ms).
    mic_loudest: Arc<AtomicU32>,
    mic_since: i64,
    /// Whether Windows gives the game's sound by itself.
    separate: &'static audio::Separate,
    /// The voice apps it knows, those that are open, and what of them is listened to.
    voice_known: &'static [voice::App],
    voice: voice::Found,
    voices: audio::Voices,
    waiting: Arc<AtomicBool>,
    /// Windows' start entry, and whether it's there (None: not known yet).
    start_entry: Box<dyn crate::startup::StartEntry>,
    start_entry_on: Option<bool>,
    /// Started with the PC to finish the reading: no game is recorded, and
    /// none is read while one runs.
    catching_up: bool,
    /// Nothing is read before then.
    read_from: Instant,
    /// The recordings folder chosen during a game, until it's in use.
    new_folder: Option<std::path::PathBuf>,
    /// Where games went while the chosen folder was missing.
    spare: Option<std::path::PathBuf>,
    /// The folders whose unread games are in the line; one whose drive went
    /// is looked through again once it's back.
    looked: Vec<std::path::PathBuf>,
    last_look: Instant,
    /// Games in the line, or being read, that aren't in the folder in use:
    /// which folder each is in.
    elsewhere: std::collections::HashMap<String, std::path::PathBuf>,
    /// The game being read.
    reading: Option<String>,
    /// Finished recording files not in the list yet, and finished reports
    /// not on disk yet: kept until they could be saved.
    unsaved_files: Vec<crate::session::ChunkRef>,
    /// When the recording file begun last did.
    file_began_ms: i64,
    unsaved_reports: Vec<crate::session::Session>,
    /// The list of games is to be looked over (`tidy_reports`).
    tidy_due: bool,
    /// Files have come in since the last `clean_up`.
    clean_up_due: bool,
    /// The settings the game in progress began with, if they changed since.
    began_with: Option<Settings>,
    /// Since when a recording file is being written with no game on.
    writing_since: Option<Instant>,
    update: Arc<crate::updates::Signal>,
}

enum PostOutcome {
    Updated,
    Unchanged,
    /// Interrupted (a game started) or footage not ready: first in line again.
    Again,
    /// Its read went wrong: why.
    Failed(String),
    /// Not a read: its footage was made smaller, or some of it.
    Shrunk(crate::shrink::Outcome),
    /// Some: its small pictures are made (true) or weren't needed. None:
    /// stopped by something that goes first.
    Drawn(Option<Result<bool, String>>),
    /// Saved highlights of games whose video is gone take less room (`shorter`): of
    /// these games, and whether one has to wait.
    Shorter(Vec<String>, bool),
}

impl Engine {
    fn new(settings: Settings, on_event: Arc<dyn Fn(EngineEvent) + Send + Sync>, status_out: Arc<Mutex<Option<Status>>>) -> Self {
        crate::layout::choose(settings.hud());
        let store = Store::new(&settings.recordings_dir).unwrap_or_else(|e| {
            log::error!("recordings dir unusable ({e:#}); falling back to config dir");
            Store::new(&crate::folders::spare()).expect("fallback store")
        });
        let (profile, profile_warning) = HudProfile::load_or_default(&config_dir());
        let benchmark = crate::overhead::last(&store.root);
        let detector = Detector::new(profile.clone(), &settings.player_name);
        let manager = SessionManager::new(&settings.player_name);
        let wide = crate::shrink::wide(Some(&store));

        let (ocr_tx, ocr_rx) = bounded::<OcrFrame>(1);
        // Up to four sources at ~100 packets a second each.
        let (audio_tx, audio_rx) = bounded::<AudioPacket>(8_000);
        let (ev_tx, ev_rx) = unbounded::<CaptureEvent>();
        let shared = Arc::new(Shared::new(
            RecordConfig {
                preset: settings.record_preset(),
                audio: settings.record_audio,
                chunk_seconds: settings.chunk_seconds,
                chunks_dir: store.chunks_dir(),
                engine: settings.capture_engine,
                split: settings.record_audio,
                voice_only: settings.voice_only,
                mic: settings.mic().is_some(),
                whole_sound: false,
            },
            ocr_tx,
            audio_rx,
            ev_tx,
        ));

        let (obs_tx, obs_rx) = unbounded::<(Observation, f32)>();
        let stills_target = Arc::new(Mutex::new(None::<(String, i64, std::path::PathBuf)>));
        let boost_until = Arc::new(AtomicI64::new(0));
        let diag_enabled = Arc::new(AtomicBool::new(settings.diagnostics));
        let diag = Arc::new(Mutex::new(None::<Diagnostics>));
        let ocr_ok = Arc::new(AtomicBool::new(true));
        let (post_tx, post_rx) = unbounded::<(String, PostOutcome)>();
        spawn_ocr_thread(profile, ocr_rx, obs_tx, stills_target.clone(), boost_until.clone(), diag.clone(), diag_enabled.clone(), shared.clone(), ocr_ok.clone());

        let mut e = Self {
            settings,
            on_event,
            status_out,
            store,
            detector,
            manager,
            shared,
            cap_events: ev_rx,
            audio_tx,
            obs_rx,
            boost_until,
            diag,
            diag_enabled,
            ocr_ok,
            pixel_watch: crate::pixelcheck::MatchWatch::new(),
            record_end: Default::default(),
            stills_target,
            run: None,
            game_running: false,
            last_game_check: Instant::now() - Duration::from_secs(10),
            capture_retry_at: Instant::now(),
            recent_saved: VecDeque::new(),
            troubles: Vec::new(),
            recording_failed_ms: 0,
            report_problem: None,
            damaged: Vec::new(),
            ocr_ms: 0.0,
            overhead: None,
            hud_seen: false,
            overhead_pending: None,
            benchmark_round: BenchmarkRound::No,
            round_before: false,
            benchmark,
            last_autosave: Instant::now(),
            last_status: Instant::now() - Duration::from_secs(10),
            profile_warning,
            frames_total: Arc::new(AtomicU64::new(0)),
            hdr: crate::capture::hdr(),
            post_queue: Default::default(),
            post_busy: Arc::new(AtomicBool::new(false)),
            post_stop: Arc::new(AtomicBool::new(false)),
            post_rx,
            post_tx,
            last_post_check: Instant::now(),
            hurry: Default::default(),
            quiet_since: None,
            finish_first: false,
            stay: Duration::from_millis(crate::lifecycle::STAY_MS),
            uses: Default::default(),
            shrink_queue: Default::default(),
            shrink_stop: Default::default(),
            drag_queue: Default::default(),
            drag_stop: Default::default(),
            shorter_at: Instant::now() + SHORTER_FIRST,
            shorter_seen: None,
            shrinking: false,
            smaller_now: None,
            shrink_at: Instant::now(),
            shrink_to: None,
            shrink_left: Default::default(),
            starred: Default::default(),
            soon: 0,
            wide,
            leaving: false,
            mic_loudest: Default::default(),
            separate: audio::Separate::here(),
            voice_known: voice::APPS,
            voice: Default::default(),
            voices: Default::default(),
            mic_since: 0,
            waiting: Arc::new(AtomicBool::new(true)),
            start_entry: Box::new(crate::startup::NoEntry),
            start_entry_on: None,
            catching_up: false,
            read_from: Instant::now(),
            new_folder: None,
            spare: None,
            looked: Vec::new(),
            last_look: Instant::now(),
            elsewhere: Default::default(),
            reading: None,
            unsaved_files: Vec::new(),
            file_began_ms: 0,
            unsaved_reports: Vec::new(),
            tidy_due: false,
            clean_up_due: false,
            began_with: None,
            writing_since: None,
            update: Default::default(),
        };
        recover_interrupted_sessions(&e.store);
        if e.settings.keep_range {
            e.store.keep_range();
        }
        // Rebuild reports saved by older logic, fold results-screen echoes.
        for id in e.store.upgrade_sessions() {
            log::info!("report {id} put in order");
        }
        // Re-check ranked games with the current cross-checks.
        for id in e.store.heal_ranked() {
            log::info!("ranked: healed RS for {id}");
        }
        e.store.prune_empty_chunks();
        crate::dragpics::prune(&e.store);
        // Last: a game the app was closed in the middle of only has an end,
        // and so something to read, from here on.
        e.look_in_folders();
        e
    }

    /// The games whose footage can be made smaller now: with each new game, one
    /// more is no longer among the newest.
    fn queue_shrinks(&mut self) {
        for id in crate::shrink::due(&self.store, &self.store.list_sessions(), self.settings.sharp()).iter().filter(|id| !self.shrink_left.contains(*id)) {
            self.shrink_queue.finished(id);
        }
    }

    /// Older reports still to be read, or their footage to be made smaller,
    /// in the order they were played.
    fn queue_pending(&mut self) {
        self.queue_shrinks();
        let mut all = self.store.list_sessions();
        all.sort_by_key(|s| s.started_ms);
        for s in all {
            if crate::postmatch::pending(&s) {
                self.post_queue.finished(&s.id);
            } else {
                if crate::after::wanted(&self.store, &s) {
                    self.drag_queue.finished(&s.id);
                }
            }
        }
    }

    /// Puts the unread games of every folder there is in the line. Each is read
    /// where it is, so none hangs on which folder is in use.
    fn look_in_folders(&mut self) {
        use crate::folders::same;
        self.last_look = Instant::now();
        let mut all = vec![self.store.root.clone()];
        for d in self.settings.older_dirs.iter().chain([&self.settings.recordings_dir]).chain(&self.spare) {
            if !all.iter().any(|a| same(a, d)) {
                all.push(d.clone());
            }
        }
        let mut found = Vec::new();
        for (n, root) in all.into_iter().enumerate() {
            if !root.join("sessions").is_dir() {
                self.looked.retain(|d| *d != root);
            } else if !self.looked.contains(&root) {
                self.looked.push(root.clone());
                if n == 0 {
                    self.look_at_reports();
                    self.queue_pending();
                    continue;
                }
                let st = Store { root };
                recover_interrupted_sessions(&st);
                found.extend(st.list_sessions().into_iter().filter(|s| crate::postmatch::reading_rounds(s) || crate::postmatch::reading_again(s)).map(|s| (s.started_ms, s.id, st.root.clone())));
            }
        }
        found.sort();
        for (_, id, root) in found {
            // A copy of one in the folder in use has its stats from there.
            if !self.post_queue.contains(&id) && self.reading.as_ref() != Some(&id) && !self.store.session_path(&id).exists() {
                self.post_queue.finished(&id);
                self.elsewhere.insert(id, root);
            }
        }
    }

    /// The folder a game of the line is in.
    fn store_of(&self, id: &str) -> Store {
        Store { root: self.elsewhere.get(id).unwrap_or(&self.store.root).clone() }
    }

    fn trouble(&mut self, t: Trouble, why: impl std::fmt::Display) {
        log::warn!("{why}");
        if !self.troubles.contains(&t) {
            self.troubles.push(t);
        }
    }

    fn over(&mut self, t: Trouble) {
        self.troubles.retain(|x| *x != t);
    }

    /// Whether every report can be read. It reads them all.
    fn look_at_reports(&mut self) {
        let now = self.store.report_problem();
        if let Some(why) = now.as_ref().filter(|_| now != self.report_problem) {
            log::warn!("{why}");
        }
        self.damaged = if now.is_some() { self.store.damaged() } else { Vec::new() };
        self.report_problem = now;
    }

    /// Old footage couldn't be removed: because of a report that can't be
    /// read, or for another reason.
    fn not_cleaned_up(&mut self, why: anyhow::Error) {
        self.look_at_reports();
        if self.report_problem.is_none() {
            self.trouble(Trouble::CleaningUp, format!("{why:#}"));
        }
    }

    fn run(&mut self, rx: Receiver<Command>) {
        loop {
            // Commands
            while let Ok(cmd) = rx.try_recv() {
                match cmd {
                    Command::SettingsChanged(s) => self.apply_settings(s),
                    Command::FinishSession => self.finalize(FinalizeReason::UserRequested),
                    Command::Bookmark => self.bookmark(),
                    Command::CatchUp(on) => {
                        self.catching_up = on;
                        self.read_from = Instant::now() + Duration::from_millis(if on { crate::lifecycle::CATCH_UP_WAIT_MS } else { 0 });
                    }
                    Command::ReadNow(id, in_game) => self.read_now(&id, in_game),
                    Command::ReadAgain(id, root) => {
                        log::info!("post-match {id}: read again, as asked");
                        if !crate::folders::same(&root, &self.store.root) {
                            self.elsewhere.insert(id.clone(), root);
                        }
                        self.post_queue.finished(&id);
                        self.over(Trouble::ReadAgain);
                    }
                    Command::LeaveLater(on) => {
                        self.finish_first &= on;
                        self.quiet_since = (on && !self.game_running).then(Instant::now);
                    }
                    Command::FinishThenLeave => {
                        self.finish_first = true;
                        self.quiet_since = (!self.game_running).then(Instant::now);
                    }
                    Command::GameComing => self.quiet_since = self.quiet_since.map(|_| Instant::now()),
                    Command::LookForWork => {
                        self.queue_pending();
                        self.enforce_retention();
                    }
                    Command::OverheadTest => {
                        self.overhead_pending = Some(clock::now_ms());
                        log::info!("overhead test requested");
                    }
                    Command::OverheadStop => self.overhead_stop(),
                    Command::Shutdown => {
                        self.finalize(FinalizeReason::GameClosed);
                        // Capture stops now: no stills to wait for.
                        self.set_stills(None);
                        if let Some(r) = self.run.take() {
                            r.stop();
                        }
                        self.wait_for_chunks(Duration::from_millis(crate::lifecycle::CHUNK_WAIT_MS));
                        // Nothing records any more: a clip that waited for the
                        // game can be finished before the app leaves.
                        self.shared.want_record.store(false, Ordering::Relaxed);
                        self.publish_status();
                        self.finish_post_work_before_leaving();
                        if let Some(d) = self.diag.lock().as_mut() {
                            d.flush();
                        }
                        return;
                    }
                }
            }

            if self.last_game_check.elapsed() >= Duration::from_secs(1) {
                self.last_game_check = Instant::now();
                self.watch_game();
                self.leave_in_time();
                self.change_folder();
            }

            self.drain_capture_events();
            self.drain_observations();
            self.drain_pixel();
            self.update_lobby();
            self.update_stills();

            let now = clock::now_ms();
            for a in self.manager.tick(now) {
                self.handle_action(a);
            }
            // After the last standout screen the recording stays off until
            // the menu would have stopped it anyway (then the next game
            // records from its loading screen as before).
            let wanted = self.want_recording(now);
            if !wanted {
                self.record_end.reset();
            }
            let want = self.game_running && wanted && self.skipped_mode().is_none() && !self.record_end.done();
            self.overhead_tick(now);
            let want = match self.overhead.as_ref().and_then(|t| t.stage_at(now)) {
                Some(stage) => self.game_running && stage.works(),
                None => want,
            };
            self.shared.want_record.store(want, Ordering::Relaxed);

            if self.last_autosave.elapsed() >= Duration::from_secs(20) {
                self.last_autosave = Instant::now();
                self.store.mark_coverage(now);
                self.save_finished();
                self.autosave();
            }
            if self.last_status.elapsed() >= Duration::from_millis(1000) {
                self.last_status = Instant::now();
                self.publish_status();
            }
            // First: the moment between two pieces of work is a good one too.
            self.update_in_time();
            self.post_match_work();
            self.keep_start_entry();
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Once, when a new version may go in; `main.rs` takes it from there.
    fn update_in_time(&mut self) {
        let mut now = crate::updates::Now {
            ready: self.update.ready.load(Ordering::Relaxed),
            game: self.game_running || self.overhead_pending.is_some(),
            recording: self.in_play() || !self.shared.files_done() || !self.unsaved_files.is_empty() || !self.unsaved_reports.is_empty(),
            working: self.post_busy.load(Ordering::Relaxed) || self.finish_first && self.work().any(),
            saving: !self.uses.saving.lock().is_empty(),
            in_use: self.update.in_use.load(Ordering::Relaxed),
        };
        if !crate::updates::may_install(now) {
            return;
        }
        // The last look for the game can be a second old.
        now.game = game::find_process(&self.settings.game_process).is_some();
        if crate::updates::may_install(now) {
            self.update.ready.store(false, Ordering::Relaxed);
            // Nothing new begins while the app gets ready to close.
            self.last_post_check = Instant::now();
            (self.on_event)(EngineEvent::TimeToUpdate);
        }
    }

    /// Does a game still wait to be read, or is one being read? The one place
    /// that says so, for the start entry too: making footage smaller is never
    /// a reason to start with the PC.
    fn reading_waits(&self) -> bool {
        // Windows can't read yet: nothing to stay open or start for.
        if !self.ocr_ok.load(Ordering::Relaxed) {
            return false;
        }
        // A read that has just ended may have to be tried again.
        let reading = self.post_busy.load(Ordering::Relaxed) || !self.post_rx.is_empty();
        self.post_queue.ids().next().is_some() || (reading && !self.shrinking)
    }

    fn work(&self) -> Work {
        // What Windows can't read now, or nobody wants smaller, isn't waited for.
        let read = if self.ocr_ok.load(Ordering::Relaxed) { self.post_queue.ids().chain(self.reading.iter().filter(|id| !self.post_queue.contains(id))).count() } else { 0 };
        let shrink = self.settings.save_target().map_or(0, |_| self.shrink_queue.ids().chain(self.smaller_now.iter().filter(|id| !self.shrink_queue.contains(id))).count());
        // A saved montage goes on by itself at the next start: nobody is asked about it.
        Work { read, shrink, saving: self.uses.saving.lock().iter().any(|s| s != crate::montages::MAKES) }
    }

    /// What the app finishes before it leaves by itself.
    fn holds_on(&self) -> bool {
        self.reading_waits() || self.finish_first && self.work().any()
    }

    /// Windows starts the app with the PC only while something waits: the
    /// entry is written when a game joins the line, and goes with the last.
    fn keep_start_entry(&mut self) {
        let waiting = self.reading_waits();
        self.waiting.store(waiting, Ordering::Relaxed);
        let want = crate::lifecycle::wants_start_entry(self.settings.catch_up, waiting);
        if self.start_entry_on == Some(want) {
            return;
        }
        self.start_entry_on = Some(want);
        let command = std::env::current_exe().map(|exe| crate::startup::command(&exe)).unwrap_or_default();
        match self.start_entry.set(want.then_some(command.as_str())) {
            Ok(()) => log::info!("start entry wanted: {want}"),
            Err(e) => log::warn!("the start entry: {e:#}"),
        }
    }

    /// What is wanted, or what Windows can do, changed: the sound threads start
    /// again (the chunk is cut too, as its sound setup no longer matches).
    fn set_sound(&mut self, s: &Settings) {
        let (can, run) = (self.separate.can(s.voice_only), self.run.as_mut());
        let with = wanted(s, can);
        let run = run.filter(|r| r.audio.with != with);
        if let Some(run) = &run {
            // First, so that nothing of what isn't wanted any more gets into the next
            // chunk. Not waited for: one that still asks Windows for its sound can
            // take seconds.
            run.audio.stop.store(true, Ordering::Relaxed);
        }
        {
            let mut c = self.shared.config.lock();
            (c.split, c.voice_only) = (with.split, with.voice_only);
            c.whole_sound = s.record_audio && !can;
        }
        if let Some(run) = run {
            run.audio = AudioRun::start(&self.audio_tx, with, run.audio.game_pid, &self.voices, &self.mic_loudest);
            self.mic_loudest.store(0, Ordering::Relaxed);
            self.mic_since = clock::now_ms();
            log::info!("the sound started again ({:?})", run.audio.with);
        }
    }

    /// The voice apps that opened or closed.
    fn watch_voice(&mut self, all: &[game::Listed]) {
        let found = voice::find(all, self.voice_known);
        if found != self.voice {
            log::info!("voice chat: {found:?}");
            *self.voices.lock() = found.pids.clone();
            self.voice = found;
        }
    }

    fn apply_settings(&mut self, s: Settings) {
        {
            let mut c = self.shared.config.lock();
            c.preset = s.record_preset();
            c.audio = s.record_audio;
            c.chunk_seconds = s.chunk_seconds;
            if c.engine != s.capture_engine {
                // A fresh choice gets a fresh chance after an earlier fallback.
                crate::capture::retry_hw(&self.shared);
            }
            c.engine = s.capture_engine;
            c.mic = s.mic().is_some();
        }
        self.set_sound(&s);
        crate::layout::choose(s.hud());
        // Which games are recorded: from the next one on.
        if self.manager.session.is_none() {
            self.began_with = None;
        } else if self.began_with.is_none() {
            self.began_with = Some(self.settings.clone());
        }
        let shrink_on = s.save_target().is_some() && (self.settings.save_target().is_none() || self.settings.keep_sharp && !s.keep_sharp || self.settings.saved_sharp && !s.saved_sharp);
        if (s.record_audio, s.mic()) != (self.settings.record_audio, self.settings.mic()) {
            self.mic_loudest.store(0, Ordering::Relaxed);
            self.mic_since = clock::now_ms();
        }
        self.new_folder = (s.recordings_dir != self.store.root).then(|| s.recordings_dir.clone());
        self.detector.set_player_name(&s.player_name);
        self.manager.set_player(&s.player_name);
        self.diag_enabled.store(s.diagnostics, Ordering::Relaxed);
        if self.settings.diagnostics && !s.diagnostics {
            // Switched off, after the page's question: they go, in the folders
            // used before too. The files being written are closed first.
            self.diag_new_folder();
            let roots = std::iter::once(&self.store.root).chain(&s.older_dirs);
            let dirs: Vec<_> = roots.map(|root| Store { root: root.clone() }.diagnostics_dir()).collect();
            self.over(Trouble::ExtraPictures);
            for dir in dirs {
                if dir.is_dir()
                    && let Err(e) = diagnostics::clear(&dir)
                {
                    self.trouble(Trouble::ExtraPictures, format!("deleting the extra pictures: {e}"));
                }
            }
        }
        if s.player_name != self.settings.player_name {
            if let Some(sess) = self.manager.session.as_mut() {
                sess.player_name = s.player_name.clone();
            }
        }
        // Reload the HUD profile too, so edits to hud_profile.json apply. Not
        // during a game: every setting is saved by itself, and the detector
        // would forget what it has just seen each time.
        if !self.in_play() {
            let (profile, warn) = HudProfile::load_or_default(&config_dir());
            self.profile_warning = warn;
            self.detector = Detector::new(profile, &s.player_name);
        }
        self.settings = s;
        if self.other_size() {
            self.shrink_stop.store(true, Ordering::Relaxed);
        }
        if shrink_on {
            self.queue_pending();
        }
        self.change_folder();
        self.enforce_retention();
        self.publish_status();
    }

    /// Moves to the recordings folder chosen in settings, once no game and no
    /// file of the old one is open. Its unread games keep their place in the
    /// line and are read where they are.
    fn change_folder(&mut self) {
        if self.new_folder.is_none() || self.in_play() || self.shrinking || !self.shared.files_done() {
            return;
        }
        // The last file of the game before still belongs in the old folder.
        self.drain_capture_events();
        self.attach_recent_chunks();
        // Without its drive there is nothing to wait for.
        let there = self.store.root.is_dir();
        // The last game's results screens can still be opened in the menus.
        let ending = self.game_running && !self.recent_saved.is_empty() || self.stills_target.lock().is_some();
        if there && (ending || !self.unsaved_files.is_empty() || !self.unsaved_reports.is_empty()) {
            return;
        }
        let Some(dir) = self.new_folder.take() else { return };
        let st = match Store::new(&dir) {
            Ok(st) => st,
            // Said by `folder_missing`.
            Err(e) => return log::warn!("can't use the recordings folder: {e:#}"),
        };
        if there && std::mem::take(&mut self.tidy_due) {
            self.tidy_reports(&Store { root: self.store.root.clone() });
        }
        self.move_to(st);
    }

    /// The videos folder's drive has gone, and a game is to be recorded: it goes
    /// to the spare folder, as it would at the app's start. A game begun before
    /// goes on there as one of its own: the first part of it is in the other
    /// folder, and is read once that is back.
    fn use_spare(&mut self) {
        // Only the folder had gone: made again.
        if self.shrinking || Store::new(&self.store.root).is_ok() {
            return;
        }
        let Some(Ok(st)) = self.spare.as_ref().map(|d| Store::new(d)) else { return };
        log::warn!("{} isn't there: games go to {} for now", self.store.root.display(), st.root.display());
        self.set_stills(None);
        if let Some(s) = self.manager.session.as_mut() {
            s.id = crate::session::Session::new(clock::now_ms(), "").id;
        }
        self.move_to(st);
        self.publish_status();
    }

    /// From now on games go to this folder.
    fn move_to(&mut self, st: Store) {
        let dir = st.root.clone();
        self.shared.config.lock().chunks_dir = st.chunks_dir();
        let old = std::mem::replace(&mut self.store, st).root;
        for id in self.post_queue.ids().chain(&self.reading) {
            self.elsewhere.entry(id.clone()).or_insert_with(|| old.clone());
        }
        self.elsewhere.retain(|_, d| !crate::folders::same(d, &dir));
        self.recent_saved.clear();
        self.shrink_queue = Default::default();
        self.drag_queue = Default::default();
        // It may have been looked through as an older one: more counts now.
        self.looked.retain(|d| !crate::folders::same(d, &dir));
        recover_interrupted_sessions(&self.store);
        self.look_in_folders();
    }

    /// See `Status::folder_missing`. Not a folder chosen during a game,
    /// which is only used after it.
    fn folder_missing(&self) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
        let (chosen, used) = (&self.settings.recordings_dir, &self.store.root);
        (self.new_folder.is_none() && chosen != used).then(|| (chosen.clone(), used.clone()))
    }

    // -------------------------------------------------------------- game

    /// Straight after a look for the game, so that one that has just come back
    /// is never missed.
    fn leave_in_time(&mut self) {
        let Some(since) = self.quiet_since else { return };
        if self.game_running {
            self.quiet_since = None;
        } else if self.holds_on() {
            self.quiet_since = Some(Instant::now());
        } else if since.elapsed() >= self.stay {
            self.quiet_since = None;
            (self.on_event)(EngineEvent::TimeToLeave);
        }
    }

    fn watch_game(&mut self) {
        self.watch_programs(&game::listed());
    }

    fn watch_programs(&mut self, all: &[game::Listed]) {
        // Something always runs: Windows had no list to give just now (it is short
        // of memory, say). That took the game for closed, and cut the round in two.
        if all.is_empty() {
            return;
        }
        let pid = game::find_in(all, &self.settings.game_process).next();
        self.watch_voice(all);
        self.separate.ask(pid.is_some() && !self.game_running);
        // Windows said something else than what it is recorded by now.
        let now = self.shared.config.lock().split;
        if now != wanted(&self.settings, self.separate.can(self.settings.voice_only)).split {
            self.set_sound(&self.settings.clone());
        }
        match pid {
            Some(_pid) => {
                if !self.game_running {
                    self.game_running = true;
                    (self.on_event)(EngineEvent::GameDetected);
                    self.diag_new_folder();
                }
                if self.catching_up {
                    return;
                }
                let dead = self.run.as_ref().and_then(|r| r.control.as_ref()).map(|c| c.is_finished()).unwrap_or(false);
                if dead {
                    if let Some(r) = self.run.take() {
                        r.stop();
                    }
                    self.capture_retry_at = Instant::now() + Duration::from_secs(3);
                }
                if self.run.is_none() && Instant::now() >= self.capture_retry_at {
                    if let Some((pid, hwnd)) = game::find_game_window(&self.settings.game_process) {
                        match self.start_capture(hwnd, pid) {
                            Ok(r) => {
                                self.run = Some(r);
                                self.over(Trouble::Capture);
                            }
                            Err(e) => {
                                self.trouble(Trouble::Capture, format!("Capture failed to start: {e:#}"));
                                self.capture_retry_at = Instant::now() + Duration::from_secs(5);
                            }
                        }
                    }
                }
            }
            None => {
                if self.game_running {
                    self.game_running = false;
                    self.over(Trouble::Capture);
                    log::info!("THE FINALS closed");
                    self.shared.want_record.store(false, Ordering::Relaxed);
                    if let Some(r) = self.run.take() {
                        r.stop();
                    }
                    self.finalize(FinalizeReason::GameClosed);
                    // `finalize` ends the round on screen only with a report open:
                    // the benchmark's has none.
                    let ev = self.pixel_watch.close();
                    self.shared.round_on.store(false, Ordering::Relaxed);
                    self.pixel_event(ev);
                    self.manager.reset_for_game_exit();
                    self.benchmark_round = BenchmarkRound::No;
                    if let Some(d) = self.diag.lock().as_mut() {
                        d.flush();
                    }
                    (self.on_event)(EngineEvent::GameClosed);
                }
            }
        }
    }

    /// `game_pid` comes from the process list (a number): it's only handed to
    /// Windows' audio engine for the game's own sound track.
    fn start_capture(&mut self, hwnd: windows::Win32::Foundation::HWND, game_pid: u32) -> anyhow::Result<CaptureRun> {
        let fps = self.shared.config.lock().preset.fps.max(1);
        let interval = Duration::from_micros((1_000_000 / fps as u64) * 9 / 10);
        let (border, interval) = capture_extras(
            GraphicsCaptureApi::is_border_settings_supported().unwrap_or(false),
            GraphicsCaptureApi::is_minimum_update_interval_supported().unwrap_or(false),
            interval,
        );
        let cs = CapSettings::new(
            Window::from_raw_hwnd(hwnd.0),
            CursorCaptureSettings::WithoutCursor,
            border,
            SecondaryWindowSettings::Default,
            interval,
            DirtyRegionSettings::Default,
            ColorFormat::Bgra8,
            self.shared.clone(),
        );
        self.set_sound(&self.settings.clone());
        let control = Capture::start_free_threaded(cs).map_err(|e| anyhow::anyhow!("{e}"))?;
        let audio = AudioRun::start(&self.audio_tx, wanted(&self.settings, self.separate.can(self.settings.voice_only)), game_pid, &self.voices, &self.mic_loudest);
        log::info!("capture started ({:?})", audio.with);
        self.hdr = crate::capture::hdr();
        Ok(CaptureRun { control: Some(control), audio })
    }

    fn drain_capture_events(&mut self) {
        let mut folder_gone = false;
        while let Ok(ev) = self.cap_events.try_recv() {
            match ev {
                CaptureEvent::ChunkStarted { start_ms, .. } => self.file_began_ms = start_ms,
                CaptureEvent::ChunkFinished(c) => {
                    if c.start_ms > self.recording_failed_ms {
                        self.over(Trouble::Recording);
                    }
                    self.unsaved_files.push(c);
                    self.attach_recent_chunks();
                    self.clean_up_due = true;
                    if self.room_needed() {
                        self.clean_up();
                    }
                }
                // It goes on with the other engine: said by `engine_note`.
                CaptureEvent::Error(m) if m.starts_with("Hardware capture engine unavailable") => {}
                CaptureEvent::Error(m) => {
                    self.recording_failed_ms = clock::now_ms();
                    self.trouble(Trouble::Recording, m);
                }
                CaptureEvent::FolderGone => folder_gone = true,
                CaptureEvent::Closed => {
                    self.capture_retry_at = Instant::now() + Duration::from_secs(2);
                }
            }
        }
        if self.clean_up_due && self.manager.session.is_none() && self.overhead.is_none() {
            self.clean_up();
        }
        // Said again every few seconds: once no file of the old folder is open.
        if folder_gone && self.shared.files_done() {
            self.drain_capture_events();
            self.use_spare();
        }
    }

    /// Waits until nothing records and every chunk is written (its finish
    /// thread done and its event handled), or `max` passes.
    fn wait_for_chunks(&mut self, max: Duration) {
        let until = Instant::now() + max;
        while Instant::now() < until {
            self.drain_capture_events();
            if self.shared.files_done() {
                self.drain_capture_events();
                self.attach_recent_chunks();
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        log::warn!("left before every chunk was written");
    }

    /// Leaving after a game: give the games queued now one post-match pass
    /// each (deaths lined up, map art), up to a cap. Games that need a retry,
    /// or that the cap cut off, are picked up at the next start.
    fn finish_post_work_before_leaving(&mut self) {
        let todo: std::collections::HashSet<String> = self.post_queue.ids().cloned().collect();
        let mut picked_up = std::collections::HashSet::new();
        let start = Instant::now();
        self.leaving = true;
        self.shrink_stop.store(true, Ordering::Relaxed);
        self.drag_stop.store(true, Ordering::Relaxed);
        if let (Some(id), Some((to, _))) = (&self.smaller_now, &self.shrink_to) {
            crate::shrink::left_partway(&self.store, id, to);
        }
        loop {
            // THE FINALS is back: out of its way.
            if self.last_game_check.elapsed() >= Duration::from_secs(1) {
                self.last_game_check = Instant::now();
                if game::find_process(&self.settings.game_process).is_some() {
                    self.hurry.store(true, Ordering::Relaxed);
                }
            }
            // Once a game has left the queue it has had its pass (a retry
            // puts it back for the next start, not for this wait).
            picked_up.extend(todo.iter().filter(|id| !self.post_queue.contains(*id)).cloned());
            let started = picked_up.len() == todo.len();
            // Never waited for: a half-made copy is cleared at the next start.
            let busy = self.post_busy.load(Ordering::Relaxed) && !self.shrinking;
            if crate::lifecycle::post_work_done(started, busy, start.elapsed().as_millis() as u64, self.hurry.load(Ordering::Relaxed)) {
                break;
            }
            self.drain_capture_events();
            self.post_match_work();
            self.keep_start_entry();
            std::thread::sleep(Duration::from_millis(250));
        }
        // Cap reached mid-work: ask the worker to stop and give it a moment to save.
        self.post_stop.store(true, Ordering::Relaxed);
        let until = Instant::now() + Duration::from_secs(5);
        while self.post_busy.load(Ordering::Relaxed) && !self.shrinking && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(100));
        }
        // A file that took longer than `wait_for_chunks` waits.
        self.drain_capture_events();
        self.save_finished();
        // What was cut off just now waits again (and nothing new begins).
        self.last_post_check = Instant::now();
        self.post_match_work();
        self.keep_start_entry();
    }

    // ------------------------------------------------------- detection

    /// Back in the lobby finished games are read, also where the recorder runs:
    /// it goes on beside that. The file with the end of the game in it is
    /// closed for it.
    fn update_lobby(&mut self) {
        let lobby = self.lobby_since();
        if self.shared.in_lobby.swap(lobby.is_some(), Ordering::Relaxed) == lobby.is_some() {
            return;
        }
        log::info!("{}", if lobby.is_some() { "in the lobby: finished games can be read" } else { "not in the lobby any more" });
        if lobby.is_some_and(|since| self.file_began_ms < since) && self.shared.recording.load(Ordering::Relaxed) {
            self.shared.cut_request.store(true, Ordering::Relaxed);
        }
    }

    fn update_stills(&mut self) {
        let cur = self.stills_target.lock().as_ref().map(|(id, until, _)| (id.clone(), *until));
        let live = self.manager.session.as_ref().map(|s| (s.id.clone(), self.manager.ending_since()));
        let want = crate::postmatch::stills_wanted(cur.clone(), live, self.game_running && self.lobby_since().is_none(), clock::now_ms());
        if want != cur {
            self.set_stills(want);
        }
    }

    /// Starts or stops stills, and notes it beside them so reading waits.
    fn set_stills(&mut self, want: Option<(String, i64)>) {
        let mut t = self.stills_target.lock();
        if let Some((old, _, _)) = t.as_ref() {
            if want.as_ref().is_none_or(|(id, _)| id != old) {
                self.store.set_stills_until(old, 0);
            }
        }
        *t = want.map(|(id, until)| {
            self.store.set_stills_until(&id, until);
            log::info!("stills of {id}'s results screens until {until}");
            let dir = self.store.stills_dir(&id);
            (id, until, dir)
        });
    }

    /// The health bar, read once a second by the capture step from a small
    /// crop: it decides when a round is on (the text reader is off then), and
    /// each reading that sees it keeps the round going in the report.
    fn drain_pixel(&mut self) {
        // A map's loading screen while stopped in the menus: a game is
        // coming, record it from here (before, it came back ~15 s after the
        // menu went, past the loading screen the map's colour comes from).
        let seen = self.shared.loading_seen_ms.swap(0, Ordering::Relaxed);
        if seen > 0 && !self.pixel_watch.in_match() {
            if !self.want_recording(clock::now_ms()) {
                log::info!("loading screen seen: recording again");
            }
            self.manager.loading_screen(seen);
            self.record_end.reset();
        }
        // The main menu's top bar (pixel check): the menu now, without
        // waiting for its words to be read.
        let menu = self.shared.menu_seen_ms.swap(0, Ordering::Relaxed);
        if menu > 0 {
            // The menu bar never shows during a round (the pause menu has
            // none): a round still open has ended. The practice range has no
            // summary bar, so leaving it was never seen (2026-12-04: it kept
            // recording until stopped by hand).
            if self.pixel_watch.in_match() {
                log::info!("main menu seen: the round on screen has ended");
                let ev = self.pixel_watch.close();
                self.shared.round_on.store(false, Ordering::Relaxed);
                self.pixel_event(ev);
            }
            self.apply_signal(Signal::Menu { t: menu });
        }
        let over = self.shared.over_menu_ms.swap(0, Ordering::Relaxed);
        if over > 0 && !self.pixel_watch.in_match() {
            self.manager.still_in_menu(over);
        }
        // A round's pictures are all cut from the same places.
        if !self.pixel_watch.in_match() {
            // (How the HUD is slanted isn't among the settings: the capture sees it.)
            let mut l = self.shared.layout.lock();
            *l = crate::layout::HudLayout { slant: l.slant, ..crate::layout::current() };
        }
        let rx = self.shared.hud_rx.clone();
        while let Ok((t, c)) = rx.try_recv() {
            let ev = self.pixel_watch.feed(t, Some(c));
            self.pixel_event(ev);
            if let Some(at) = self.record_end.feed(t, Some(c)) {
                log::info!("recording ends at {at}: the last standout screen is over");
            }
            // No text reading for the whole round, dead or spectating too.
            self.shared.round_on.store(self.pixel_watch.in_match(), Ordering::Relaxed);
            // Dead or spectating still counts as in the round: only the
            // summary bar (or the backstop) ends it.
            if self.pixel_watch.in_match() {
                self.apply_signal(Signal::InMatch { t, clock: None });
                let slant = self.shared.layout.lock().slant;
                if let Some(s) = self.manager.session.as_mut() {
                    self.hud_seen = true;
                    s.layout.get_or_insert_with(crate::layout::current).slant = slant;
                    s.drawn_so(*self.shared.drawn.lock());
                }
            }
        }
        // The bar not found in this game (a new look of the HUD, say): the sharp
        // pictures are taken all the same. How the last game was drawn says nothing
        // about this one: they are cut as if it was flat (see postmatch::read_game).
        let by_clock = !self.hud_seen && self.manager.round_by_clock(clock::now_ms());
        if by_clock && !self.shared.round_by_clock.load(Ordering::Relaxed) {
            self.shared.layout.lock().slant = None;
        }
        self.shared.round_by_clock.store(by_clock, Ordering::Relaxed);
    }

    fn pixel_event(&mut self, ev: Option<crate::pixelcheck::WatchEvent>) {
        use crate::pixelcheck::WatchEvent;
        match ev {
            Some(WatchEvent::Started { at_ms }) => {
                log::info!("pixel: match started at {at_ms}");
                self.record_end.reset();
                if self.benchmark_round == BenchmarkRound::Over {
                    self.benchmark_round = BenchmarkRound::No;
                }
            }
            Some(WatchEvent::Ended { at_ms }) => {
                log::info!("pixel: match ended at {at_ms}");
                self.round_before = self.manager.session.is_some();
                if self.benchmark_round == BenchmarkRound::On {
                    // It ends with its round: the next one is the player's.
                    self.benchmark_round = BenchmarkRound::Over;
                    self.overhead_done(clock::now_ms());
                }
            }
            None => {}
        }
    }

    fn drain_observations(&mut self) {
        let mut sigs = Vec::new();
        while let Ok((obs, ms)) = self.obs_rx.try_recv() {
            if obs.region == "perf" {
                // Only of play, and once the app does what this turn is for:
                // an encoder can take a while to start, and a file to finish.
                let stage = crate::overhead::Stage::from_u8(self.shared.test_stage.load(Ordering::Relaxed));
                let set = stage.is_some_and(|s| if s.works() { self.shared.recording.load(Ordering::Relaxed) } else { self.shared.files_done() });
                if self.pixel_watch.in_match()
                    && set
                    && let (Some(t), Some(r)) = (self.overhead.as_mut(), crate::overhead::parse_overlay(&obs.lines))
                {
                    t.add(clock::now_ms(), r);
                }
                continue;
            }
            // The test game isn't a report: nothing is detected meanwhile.
            if self.overhead.is_some() {
                continue;
            }
            self.ocr_ms = self.ocr_ms * 0.95 + ms * 0.05;
            if self.diag_enabled.load(Ordering::Relaxed) {
                if let Some(d) = self.diag.lock().as_mut() {
                    d.log_observation(&obs);
                }
            }
            sigs.extend(self.detector.feed(&obs));
            if self.detector.scoreboard_active(obs.t_ms) {
                self.boost_until.store(obs.t_ms + 2_000, Ordering::Relaxed);
            }
        }
        for s in sigs {
            self.apply_signal(s);
        }
    }

    fn apply_signal(&mut self, s: Signal) {
        // Nothing of the benchmark's round is kept, and its results screens are
        // no other game's: only what tells about the next round goes through.
        match (self.benchmark_round, &s) {
            (BenchmarkRound::No, _) => {}
            (BenchmarkRound::Over, Signal::Menu { .. }) => self.benchmark_round = BenchmarkRound::No,
            (_, Signal::Menu { .. } | Signal::Lobby { .. } | Signal::MenuRs { .. }) => {}
            (BenchmarkRound::Over, Signal::Mode { .. } | Signal::RoundBanner { .. } | Signal::RankedTable { .. } | Signal::Map { .. }) => {}
            _ => return,
        }
        if self.diag_enabled.load(Ordering::Relaxed) {
            if let Some(d) = self.diag.lock().as_mut() {
                d.log_signal(&s);
            }
        }
        if matches!(s, Signal::Scoreboard { .. } | Signal::MatchEnd { .. } | Signal::RoundBanner { .. } | Signal::Placement { .. } | Signal::RankedTable { .. } | Signal::PlayerRs { .. } | Signal::MenuRs { .. }) {
            log::info!("signal: {s:?}");
        }
        // Play read live during a round (no health bar switched the text
        // reader off) is never used: the after-game read has the rounds.
        if !self.manager.takes_live(&s) {
            return;
        }
        // The menu's rank score is kept outside any session: it tells the
        // previous ranked game's RS afterwards. Heal right away.
        if let Signal::MenuRs { t, within } = &s {
            self.store.add_menu_rs(*t, *within);
            for id in self.store.heal_ranked() {
                log::info!("ranked: healed RS for {id}");
            }
        }
        // Post-match screens opened after the report was saved: they still
        // belong to that game while no other has started.
        if matches!(s, Signal::FinalStats { .. } | Signal::FinalBoard { .. } | Signal::TeamCard { .. } | Signal::RsUpdate { .. }) && self.manager.session.is_none() {
            let last = self.store.list_sessions().into_iter().max_by_key(|x| x.started_ms);
            if let Some(last) = last.filter(|l| l.ended_ms.is_some_and(|e| s.t() >= e && s.t() - e < LATE_FINAL_MS)) {
                let added = self.store.edit(&last.id, |last| {
                    let applied = match s {
                        Signal::RsUpdate { .. } => crate::session::apply_rs_update(last, &s),
                        _ => crate::session::apply_final(last, &s),
                    };
                    anyhow::ensure!(applied, "nothing new");
                    Ok(())
                });
                if added.is_ok() {
                    log::info!("post-match screen added to {}", last.id);
                    (self.on_event)(EngineEvent::SessionSaved(last.id.clone()));
                }
            }
            return;
        }
        // A picture from the game's last moment can be read just after it closed:
        // the game it would begin never ends, and nothing is read meanwhile.
        if !self.game_running && self.manager.session.is_none() {
            return;
        }
        let actions = self.manager.on_signal(&s);
        for a in actions {
            self.handle_action(a);
        }
    }

    fn handle_action(&mut self, a: Action) {
        match a {
            Action::SessionStarted => {
                log::info!("session started");
            }
            Action::MatchStarted(i) => {
                log::info!("match {i} started");
                self.detector.reset_match();
            }
            Action::MatchEnded(i) => {
                log::info!("match {i} ended");
                self.autosave();
            }
            Action::FinalizeRequested(r) => self.finalize(r),
        }
    }

    fn bookmark(&mut self) {
        let now = clock::now_ms();
        if let Some(s) = self.manager.session.as_mut() {
            if let Some(i) = s.matches.iter().rposition(|m| m.started_ms <= now) {
                let id = s.next_event_id;
                s.next_event_id += 1;
                s.matches[i].events.push(crate::session::Event {
                    id,
                    t_ms: now,
                    kind: EventKind::Bookmark,
                    detail: Some("Manual bookmark".into()),
                    raw_detail: None,
                    team: None,
                    source: Source::Manual,
                    confidence: 1.0,
                    status: crate::session::EventStatus::Confirmed,
                    range_start_ms: None,
                    user_locked: true,
                    user_who: None,
                });
            }
        }
    }

    // -------------------------------------------------------- sessions

    fn finalize(&mut self, reason: FinalizeReason) {
        if self.manager.session.is_none() {
            return;
        }
        // The colour check may still be counting out the last round's quiet
        // time: end that round now, at its last clue, so it's in this report.
        self.drain_pixel();
        let ev = self.pixel_watch.close();
        self.shared.round_on.store(false, Ordering::Relaxed);
        self.pixel_event(ev);
        for s in self.detector.flush(i64::MAX) {
            if self.diag_enabled.load(Ordering::Relaxed) {
                if let Some(d) = self.diag.lock().as_mut() {
                    d.log_signal(&s);
                }
            }
            if self.manager.takes_live(&s) {
                let _ = self.manager.on_signal(&s);
            }
        }
        let now = clock::now_ms();
        let Some(mut s) = self.manager.finalize(now, reason.clone()) else { return };
        self.round_before = false;
        // The rounds are always read back from the footage after the game.
        // The health bar never seen (an unusual HUD layout): the report
        // says so.
        let hud_seen = std::mem::take(&mut self.hud_seen);
        if !hud_seen {
            log::warn!("session {}: the health bar was never seen", s.id);
        }
        crate::session::close_live_reading(&mut s, hud_seen);
        s.mic = self.mic_in_game(s.started_ms, now);
        self.detector.reset_match();
        let wanted = self.wants_mode(s.mode.as_deref());
        self.began_with = None;
        if !wanted {
            // A mode left out in settings: no report, and its footage goes
            // with the rolling buffer.
            log::info!("session {} not kept: {:?} isn't recorded", s.id, s.mode);
            let _ = self.store.delete_session_file(&s.id);
            self.shared.cut_request.store(true, Ordering::Relaxed);
            self.publish_status();
            return;
        }
        log::info!("session {} finalised ({reason:?}): {} matches", s.id, s.matches.len());
        // Close the running chunk so the end of the game is on disk promptly.
        self.shared.cut_request.store(true, Ordering::Relaxed);
        self.store.attach_chunks(&mut s);
        s.may_shrink = self.settings.save_target().is_some();
        if let Err(e) = self.store.save_session(&s) {
            self.trouble(Trouble::Saving, format!("saving report: {e:#}"));
            self.unsaved_reports.push(s.clone());
        }
        self.recent_saved.push_back((s.id.clone(), now));
        // Stills of the results screens: from when its end was seen, or from now.
        if self.stills_target.lock().as_ref().is_none_or(|(sid, _, _)| *sid != s.id) {
            self.set_stills(Some((s.id.clone(), now + crate::postmatch::RESULTS_SPAN_MS)));
        }
        // Read after the games that finished before it.
        self.post_queue.finished(&s.id);
        while self.recent_saved.len() > 4 {
            self.recent_saved.pop_front();
        }
        (self.on_event)(EngineEvent::SessionSaved(s.id.clone()));
        self.tidy_due = true;
        if crate::ranked::is_ranked(&s) {
            self.store.mark_coverage(now);
            for id in self.store.heal_ranked() {
                log::info!("ranked: healed RS for {id}");
            }
        }
        self.enforce_retention();
        self.publish_status();
    }

    /// Whether the mic gave any sound in the game that ends now. None: it
    /// wasn't to be recorded, or not for long enough to say.
    fn mic_in_game(&mut self, started_ms: i64, now: i64) -> Option<crate::session::MicInGame> {
        let loudest = self.mic_loudest.swap(0, Ordering::Relaxed);
        let long = now - started_ms.max(self.mic_since) >= MIC_GAME_MS;
        (long && wanted(&self.settings, self.separate.can(self.settings.voice_only)).split && self.settings.mic().is_some()).then(|| {
            let loudest_db = audio::in_db(loudest);
            log::info!("the mic in this game: {}", loudest_db.map_or("not a sound".into(), |v| format!("{v:.1} dB at its loudest")));
            crate::session::MicInGame { device: self.settings.mic_device.clone(), heard: audio::heard(loudest), loudest_db }
        })
    }

    /// "Read now". Asked for in the lobby it stops for the next match, like any
    /// other; `in_game` (the player was asked) is for one in a match.
    fn read_now(&mut self, id: &str, in_game: bool) {
        let in_game = in_game && self.lobby_since().is_none();
        if self.post_queue.read_now(id, in_game) {
            log::info!("post-match {id}: read now, as asked{}", if in_game { ", with the game open" } else { "" });
            self.read_from = Instant::now();
        }
    }

    /// Post-match work (deaths lined up with the footage, map art): one report
    /// at a time on a low-priority thread, only while no game is in progress
    /// (in the lobby it goes on, recorded or not); a game starting stops it,
    /// and it's picked up again afterwards.
    fn post_match_work(&mut self) {
        while let Ok((id, out)) = self.post_rx.try_recv() {
            let st = self.store_of(&id);
            let older = self.elsewhere.contains_key(&id);
            if !matches!(out, PostOutcome::Shrunk(_)) {
                self.reading = None;
            }
            if matches!(out, PostOutcome::Updated | PostOutcome::Unchanged | PostOutcome::Failed(_)) {
                self.post_queue.over(&id);
            }
            // Its drive went: no fault of the game. It is found again once
            // the drive is back.
            if matches!(out, PostOutcome::Failed(_)) && !st.sessions_dir().is_dir() {
                log::warn!("post-match {id}: its folder is gone for now");
                self.elsewhere.remove(&id);
                self.looked.retain(|d| *d != st.root);
                continue;
            }
            if !matches!(out, PostOutcome::Again | PostOutcome::Failed(_)) {
                self.elsewhere.remove(&id);
            }
            match out {
                PostOutcome::Updated => {
                    self.starred.remove(&id);
                    self.over(Trouble::ReadAgain);
                    if older {
                        self.tidy_reports(&st);
                    } else {
                        self.tidy_due = true;
                        self.queue_shrinks();
                        self.drag_queue.finished(&id);
                    }
                    (self.on_event)(EngineEvent::SessionUpdated(id));
                    // Its footage stayed until it was read, over the limit or not.
                    self.enforce_retention();
                }
                PostOutcome::Unchanged if older => {}
                PostOutcome::Unchanged => {
                    self.queue_shrinks();
                    self.drag_queue.finished(&id);
                }
                PostOutcome::Drawn(out) => {
                    self.shrinking = false;
                    match out {
                        Some(Ok(true)) => {
                            // Names that waited for what the video shows (`moments::give_names`).
                            if crate::momentnames::hides(&id) && let Ok(st) = Store::new(&self.store.root) {
                                self.tidy_reports(&st);
                            }
                            (self.on_event)(EngineEvent::SessionUpdated(id))
                        }
                        Some(Ok(false)) => {}
                        // Without them the replay works too: tried again at
                        // the next start.
                        Some(Err(why)) => log::warn!("drag pictures {id}: {why}"),
                        None => self.drag_queue.finished(&id),
                    }
                }
                PostOutcome::Shorter(changed, later) => {
                    self.shrinking = false;
                    if later {
                        self.shorter_seen = None;
                    }
                    for id in changed {
                        (self.on_event)(EngineEvent::SessionUpdated(id));
                    }
                }
                PostOutcome::Shrunk(o) => {
                    (self.shrinking, self.smaller_now) = (false, None);
                    match o.left {
                        Left::Nothing => {}
                        Left::Failed => {
                            self.shrink_left.insert(id.clone());
                        }
                        Left::Stopped => self.shrink_queue.again(&id),
                        Left::Later => {
                            // The app doesn't stay for one that can't be done now:
                            // it's in the line again at the next start.
                            if !self.finish_first {
                                self.shrink_queue.finished(&id);
                            }
                            self.shrink_at = Instant::now() + SHRINK_LATER;
                        }
                    }
                    if o.changed {
                        (self.on_event)(EngineEvent::SessionUpdated(id));
                    }
                    self.enforce_retention();
                }
                PostOutcome::Again => self.post_queue.again(&id),
                PostOutcome::Failed(why) => {
                    log::warn!("post-match {id}: {why}");
                    if self.post_queue.failed(&id) {
                        // Never silent: the report says it couldn't be read.
                        self.elsewhere.remove(&id);
                        let again = st.edit(&id, |s| {
                            let again = std::mem::take(&mut s.read_again);
                            if !again {
                                s.read_problem = Some(format!("The recording couldn't be read after {} tries: {why}", crate::readqueue::MAX_FAILS));
                            }
                            Ok(again)
                        });
                        // Read again by hand: nothing is wrong with the report it has.
                        if again.is_ok_and(|(_, again)| again) {
                            self.trouble(Trouble::ReadAgain, format!("{id} couldn't be read again, so it keeps the report it had: {why}"));
                        }
                        (self.on_event)(EngineEvent::SessionUpdated(id));
                    }
                }
            }
        }
        let lobby = self.lobby_since();
        let in_game = (self.in_play() && lobby.is_none()) || (self.catching_up && self.game_running);
        crate::readahead::GAME_ON.store(in_game, Ordering::Relaxed);
        crate::readahead::GAME_OPEN.store(self.game_running, Ordering::Relaxed);
        // Only what the player allowed is read beside a game ("Read now").
        self.post_stop.store(in_game && !self.reading.as_ref().is_some_and(|id| self.post_queue.even_in_game(id)), Ordering::Relaxed);
        let allowed = in_game.then(|| self.post_queue.next_in_game().cloned()).flatten();
        // Making footage smaller also gives way to the game's menus, to a
        // game waiting to be read, and to the app closing.
        let not_now = in_game || self.game_running || self.leaving || self.new_folder.is_some() || self.post_queue.ids().next().is_some();
        let no_shrink = not_now || self.settings.save_target().is_none();
        self.shrink_stop.store(no_shrink || self.other_size(), Ordering::Relaxed);
        self.drag_stop.store(not_now, Ordering::Relaxed);
        if (in_game && allowed.is_none()) || self.post_busy.load(Ordering::Relaxed) || self.last_post_check.elapsed() < Duration::from_secs(5) || Instant::now() < self.read_from {
            return;
        }
        self.last_post_check = Instant::now();
        if !in_game && self.last_look.elapsed() >= LOOK_EVERY {
            self.look_in_folders();
        }
        // Not before the game's last chunk is attached and written. In this
        // order: a file that is done has been announced.
        let (done, written) = (self.shared.files_done(), self.shared.finishing.load(Ordering::SeqCst) == 0);
        self.drain_capture_events();
        self.attach_recent_chunks();
        let open = !done || !self.unsaved_files.is_empty();
        // The file open in the lobby was begun there: no finished game is in it.
        let of_lobby = written && self.unsaved_files.is_empty() && lobby.is_some_and(|since| self.file_began_ms >= since);
        let its = open && !of_lobby;
        if !open {
            // Every file of these is in: only one still open, however long
            // (the game was minimised), can be of a game that old.
            let now = clock::now_ms();
            self.recent_saved.retain(|(_, t)| now - t < 10 * 60_000);
        }
        // It's written in a moment, and may be the end of a game over for so
        // long that `footage_ready` no longer waits for it.
        self.writing_since = its.then(|| self.writing_since.unwrap_or_else(Instant::now));
        // Beside a game a file is always open. It is the next game's if this
        // one's video is all in; if not it may be its own, however long ago
        // it ended.
        let wait = match allowed {
            Some(id) => open && !self.video_is_in(&id),
            None => self.writing_since.is_some_and(|t| t.elapsed() < Duration::from_millis(crate::lifecycle::CHUNK_WAIT_MS)),
        };
        if wait {
            return;
        }
        // Ready once no video file is open (see postmatch::footage_ready), and
        // each is in the list.
        crate::postmatch::set_footage_open(its);
        if !open && !in_game && std::mem::take(&mut self.tidy_due) {
            self.tidy_reports(&Store { root: self.store.root.clone() });
        }
        // Without Windows' English text pack every read fails, and none of
        // the games is to blame: they wait for it.
        let can_read = self.ocr_ok.load(Ordering::Relaxed);
        let Some(id) = can_read.then(|| self.post_queue.take(in_game)).flatten() else {
            // Nor while a file or a report is still to be saved. The small
            // pictures first: someone may open the game now.
            if !not_now && !open && self.unsaved_reports.is_empty() {
                if self.drag_queue.ids().next().is_some() {
                    self.draw_next();
                } else if !no_shrink && Instant::now() >= self.shrink_at && self.shrink_queue.ids().next().is_some() {
                    self.shrink_next();
                } else if Instant::now() >= self.shorter_at {
                    self.shorten_saved();
                }
            }
            return;
        };
        let root = self.store_of(&id).root;
        self.reading = Some(id.clone());
        let (busy, stop, tx) = (self.post_busy.clone(), self.post_stop.clone(), self.post_tx.clone());
        let ocr_ok = self.ocr_ok.clone();
        let name = self.settings.player_name.clone();
        busy.store(true, Ordering::Relaxed);
        // It is one that may be read now.
        stop.store(false, Ordering::Relaxed);
        let _ = std::thread::Builder::new().name("post-match".into()).spawn(move || {
            unsafe {
                use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
            }
            let _waits = crate::waits::short();
            let read = || Store::new(&root).map_err(anyhow::Error::from).and_then(|st| {
                // Its report is gone (deleted, or a stopped practice-range
                // game): nothing to read, don't try again every 5 s.
                if !st.session_path(&id).exists() {
                    log::info!("post-match {id}: its report is gone, skipped");
                    return Ok((false, false, false));
                }
                let s = st.load_session(&id)?;
                let ready = crate::postmatch::pending(&s);
                crate::postmatch::read_under(&st, &id, &name)?;
                let r = crate::postmatch::run(&st, &id, &|| stop.load(Ordering::Relaxed))?;
                let still = st.load_session(&id).map(|s| crate::postmatch::pending(&s)).unwrap_or(false);
                Ok((ready, r.is_some(), still))
            });
            let out = match no_crash(read) {
                Ok((_, true, _)) => PostOutcome::Updated,
                // Done with nothing new: still tell the page, so a
                // "Reading recording" tag goes away.
                Ok((true, false, false)) => PostOutcome::Updated,
                // Footage not on disk yet (recent game): later.
                Ok((true, false, true)) => PostOutcome::Again,
                Ok(_) => PostOutcome::Unchanged,
                Err(e) => {
                    // Stopped by a game starting, or Windows can't read: not
                    // its fault.
                    if stop.load(Ordering::Relaxed) || !ocr_ok.load(Ordering::Relaxed) {
                        let why = if stop.load(Ordering::Relaxed) { "stopped, for later".into() } else { format!("{e:#}") };
                        log::info!("post-match {id}: {why}");
                        PostOutcome::Again
                    } else {
                        PostOutcome::Failed(format!("{e:#}"))
                    }
                }
            };
            // A read that crashed left its "Reading ... %" up.
            crate::postmatch::set_reading(None);
            let _ = tx.send((id, out));
            busy.store(false, Ordering::Relaxed);
        });
    }

    /// The video of this game is on disk up to its end: the file that is open
    /// is another game's.
    fn video_is_in(&self, id: &str) -> bool {
        let st = self.store_of(id);
        let Ok(s) = st.load_session(id) else { return false };
        s.ended_ms.is_some_and(|end| s.chunks.iter().any(|c| c.end_ms >= end && st.chunk_path(&c.file).exists()))
    }

    /// Finds your team's show in a read game, where its fights began and when what you did really was, makes
    /// its small pictures and sees what you played with, on the thread the reads use: the one open in the
    /// window, else the newest.
    fn draw_next(&mut self) {
        let open = self.uses.open.lock().clone();
        let Some(id) = open.filter(|id| self.drag_queue.contains(id)).or_else(|| self.drag_queue.ids().last().cloned()) else { return };
        self.drag_queue.remove(&id);
        self.shrinking = true;
        let (root, busy, stop, tx) = (self.store.root.clone(), self.post_busy.clone(), self.drag_stop.clone(), self.post_tx.clone());
        busy.store(true, Ordering::Relaxed);
        let _ = std::thread::Builder::new().name("drag-pictures".into()).spawn(move || {
            unsafe {
                use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
            }
            let _waits = crate::waits::short();
            let stopped = || stop.load(Ordering::Relaxed);
            let work = |st: Store| crate::after::run(&st, &id, &stopped);
            let out = no_crash(|| Store::new(&root).and_then(work));
            let out = if out.is_err() && stopped() { None } else { Some(out.map_err(|e| format!("{e:#}"))) };
            let _ = tx.send((id, PostOutcome::Drawn(out)));
            busy.store(false, Ordering::Relaxed);
        });
    }

    /// Makes the footage of the next read game smaller, on the thread the
    /// reads use. The game open in the window waits its turn.
    fn shrink_next(&mut self) {
        let Some(to) = self.settings.save_target() else { return };
        let open = self.uses.open.lock().clone();
        let Some(id) = self.shrink_queue.ids().find(|id| Some(*id) != open.as_ref()).cloned() else { return };
        self.shrink_queue.remove(&id);
        (self.shrinking, self.smaller_now) = (true, Some(id.clone()));
        let sharp = self.settings.sharp();
        self.shrink_to = Some((to, sharp));
        let (root, uses, to) = (self.store.root.clone(), self.uses.clone(), to);
        let (busy, stop, tx) = (self.post_busy.clone(), self.shrink_stop.clone(), self.post_tx.clone());
        busy.store(true, Ordering::Relaxed);
        let _ = std::thread::Builder::new().name("shrink".into()).spawn(move || {
            unsafe {
                use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
            }
            let _waits = crate::waits::short();
            // Once stopped it stays so, however soon it could go on.
            let stopped = std::cell::Cell::new(false);
            let stop = || {
                stopped.set(stopped.get() || stop.load(Ordering::Relaxed));
                stopped.get()
            };
            let work = || Store::new(&root).and_then(|st| crate::shrink::run(&st, &id, &to, sharp, &uses, &stop));
            let out = no_crash(work).unwrap_or_else(|e| {
                log::warn!("shrink {id}: {e:#}");
                crate::shrink::Outcome { changed: false, left: Left::Failed }
            });
            let _ = tx.send((id, PostOutcome::Shrunk(out)));
            busy.store(false, Ordering::Relaxed);
        });
    }

    /// Saved highlights of games whose video is gone keep only themselves, on the thread
    /// the reads use. Looked at now and then, and only if a report changed since.
    fn shorten_saved(&mut self) {
        self.shorter_at = Instant::now() + SHORTER_EVERY;
        // Every report that is saved changes its folder.
        let now = std::fs::metadata(self.store.sessions_dir()).and_then(|m| m.modified()).ok();
        if now.is_none() || now == self.shorter_seen {
            return;
        }
        (self.shorter_seen, self.shrinking) = (now, true);
        let (root, uses) = (self.store.root.clone(), self.uses.clone());
        let (busy, stop, tx) = (self.post_busy.clone(), self.drag_stop.clone(), self.post_tx.clone());
        busy.store(true, Ordering::Relaxed);
        let _ = std::thread::Builder::new().name("shorter".into()).spawn(move || {
            unsafe {
                use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
            }
            let _waits = crate::waits::short();
            let stopped = || stop.load(Ordering::Relaxed);
            let out = no_crash(|| Store::new(&root).and_then(|st| crate::shorter::run(&st, &uses, &stopped)));
            let (changed, later) = out.unwrap_or_else(|e| {
                log::warn!("saved highlights stay as they are: {e:#}");
                Default::default()
            });
            let _ = tx.send((String::new(), PostOutcome::Shorter(changed, later)));
            busy.store(false, Ordering::Relaxed);
        });
    }

    /// Another size was picked than the one being made, or none.
    fn other_size(&self) -> bool {
        self.shrinking && self.settings.save_target().map(|to| (to, self.settings.sharp())) != self.shrink_to
    }

    /// A game ended and its files are in, or one was read: what turns out to be
    /// no game goes, and halves of one game are joined.
    fn tidy_reports(&mut self, st: &Store) {
        let older = st.root != self.store.root;
        if self.settings.keep_range {
            st.keep_range();
        }
        for id in st.upgrade_sessions() {
            match st.load_session(&id) {
                Ok(s) if older && crate::postmatch::reading_rounds(&s) => {
                    self.post_queue.finished(&id);
                    self.elsewhere.insert(id.clone(), st.root.clone());
                }
                Ok(s) if !older && crate::postmatch::pending(&s) => self.post_queue.finished(&id),
                Err(_) if self.store_of(&id).root == st.root && !st.session_path(&id).exists() => {
                    self.post_queue.remove(&id);
                    self.elsewhere.remove(&id);
                    if !older {
                        self.shrink_queue.remove(&id);
                        self.drag_queue.remove(&id);
                    }
                }
                _ => {}
            }
            (self.on_event)(EngineEvent::SessionUpdated(id));
        }
    }

    /// Finished files into the list and finished reports onto the disk. What
    /// can't be saved now stays for the next time.
    fn save_finished(&mut self) {
        for c in std::mem::take(&mut self.unsaved_files) {
            if let Err(e) = self.store.add_chunk(c.clone()) {
                self.trouble(Trouble::Saving, format!("chunk index: {e:#}"));
                self.unsaved_files.push(c);
            }
        }
        for s in std::mem::take(&mut self.unsaved_reports) {
            if let Err(e) = self.store.save_session(&s) {
                self.trouble(Trouble::Saving, format!("saving report: {e:#}"));
                self.unsaved_reports.push(s);
                continue;
            }
            // Until now it had no end on disk, and so nothing to read.
            self.post_queue.finished(&s.id);
            self.tidy_due = true;
            (self.on_event)(EngineEvent::SessionSaved(s.id));
        }
        if self.unsaved_files.is_empty() && self.unsaved_reports.is_empty() {
            self.over(Trouble::Saving);
        }
    }

    /// Attach newly finished chunks to sessions that just ended.
    fn attach_recent_chunks(&mut self) {
        self.save_finished();
        let ids: Vec<String> = self.recent_saved.iter().map(|(id, _)| id.clone()).collect();
        for id in ids {
            let _ = self.store.edit(&id, |s| {
                anyhow::ensure!(self.store.attach_chunks(s), "nothing new");
                Ok(())
            });
        }
    }

    fn autosave(&mut self) {
        if let Some(id) = self.skipped_mode().and_then(|_| self.manager.session.as_ref().map(|s| s.id.clone())) {
            let _ = self.store.delete_session_file(&id);
            return;
        }
        if let Some(s) = self.manager.session.as_mut() {
            let mut copy = s.clone();
            copy.recompute();
            copy.may_shrink = self.settings.save_target().is_some();
            self.store.attach_chunks(&mut copy);
            let _ = self.store.save_session(&copy);
        }
    }

    /// A game is on, recorded or not, or its loading screen is: reading and
    /// clips wait.
    fn in_play(&self) -> bool {
        self.manager.session.is_some() || self.shared.in_play()
    }

    /// Back in the game's lobby, since when (`SessionManager::lobby_since`). The
    /// recorder can still be running there, or again: `in_play` says yes then.
    fn lobby_since(&self) -> Option<i64> {
        self.manager.lobby_since(self.shared.last_frame_ms.load(Ordering::Relaxed)).filter(|_| self.game_running && self.overhead.is_none())
    }

    /// The game in progress is of a mode left out in settings.
    fn skipped_mode(&self) -> Option<String> {
        let mode = self.manager.session.as_ref()?.mode.clone()?;
        (!self.wants_mode(Some(&mode))).then_some(mode)
    }

    /// Whether a game of this mode is recorded. The one in progress goes by the
    /// choice it began with.
    fn wants_mode(&self, mode: Option<&str>) -> bool {
        self.began_with.as_ref().unwrap_or(&self.settings).wants_mode(mode)
    }

    fn want_recording(&self, now: i64) -> bool {
        self.manager.want_recording(now, self.shared.last_frame_ms.load(Ordering::Relaxed))
    }

    /// What no game needs goes, and the storage limit is kept. That reads every
    /// report there is, so it waits until the game in progress is over, unless
    /// `room_needed`.
    fn clean_up(&mut self) {
        self.clean_up_due = false;
        self.prune_buffer();
        self.enforce_retention();
    }

    fn room_needed(&self) -> bool {
        let long_game = self.settings.record_preset().widened(self.wide).bitrate as u64 / 8 * 40 * 60;
        room_needed(self.store.free_bytes().ok(), self.store.footage_bytes(), self.settings.cap_bytes().saturating_add(self.soon), long_game)
    }

    /// Footage outside any game is only kept as a short rolling buffer.
    fn prune_buffer(&mut self) {
        let now = clock::now_ms();
        let protect = self.manager.session.as_ref().map(|s| s.footage_window());
        self.store.prune_orphan_stills(now);
        self.store.prune_empty_chunks();
        match self.store.prune_unreferenced(now, protect, crate::store::BUFFER_MS) {
            Ok(_) => self.over(Trouble::CleaningUp),
            Err(e) => self.not_cleaned_up(e),
        }
    }

    /// The stars of the games read since the last look, saved before room is
    /// made for others. Not those of a bot match while its highlights are off.
    fn save_stars(&mut self) {
        if !self.settings.save_stars {
            return;
        }
        for s in self.store.list_sessions() {
            let off = !self.settings.bot_highlights && crate::progress::with_bots(&s);
            if s.ended_ms.is_none() || crate::postmatch::reading_rounds(&s) || off || !self.starred.insert(s.id.clone()) {
                continue;
            }
            match self.store.save_stars(&s) {
                Ok(true) => (self.on_event)(EngineEvent::SessionUpdated(s.id)),
                Ok(false) => {}
                Err(e) => {
                    log::warn!("the stars of {} couldn't be saved: {e:#}", s.id);
                    self.starred.remove(&s.id);
                }
            }
        }
    }

    /// The storage limit. Not in a folder that was over it when it was picked,
    /// until the player has agreed to its videos going.
    fn enforce_retention(&mut self) {
        if self.report_problem.is_some() {
            self.look_at_reports(); // repaired or removed since?
        }
        if self.manager.session.is_none() {
            self.wide = crate::shrink::wide(Some(&self.store));
        }
        // Half-made copies lie beside the originals: it runs again after.
        if self.shrinking {
            return;
        }
        self.save_stars();
        if self.settings.limit_asks.as_ref().is_some_and(|d| crate::folders::same(d, &self.store.root)) {
            return;
        }
        let cap = self.settings.cap_bytes();
        // Games still to be made smaller count as what they will take, or new
        // ones at full size would push out older ones that fit.
        self.soon = self.settings.save_target().map_or(0, |to| {
            let all = self.store.list_sessions();
            crate::shrink::will_save(&self.store, &all, self.settings.sharp(), &|id| self.shrink_left.contains(id), self.settings.record_preset(), self.wide, &to)
        });
        let cap = cap + self.soon;
        let live = self.manager.session.as_ref();
        // Held throughout: no video or clip is started on footage about to go.
        let saving = self.uses.saving.lock();
        let keep: Vec<&str> = live.map(|s| s.id.as_str()).into_iter().chain(saving.iter().map(String::as_str)).collect();
        let res = self.store.enforce_cap(cap, &keep, live.map(|s| s.footage_window()));
        drop(saving);
        match res {
            Ok(d) if !d.is_empty() => {
                log::info!("retention: removed footage of {} old games", d.len());
                d.into_iter().for_each(|id| (self.on_event)(EngineEvent::SessionUpdated(id)));
            }
            Ok(_) => {}
            Err(e) => self.not_cleaned_up(e),
        }
        diagnostics::prune(&self.store.diagnostics_dir(), (self.settings.diagnostics_cap_gb as f64 * 1e9) as u64);
    }

    fn diag_new_folder(&mut self) {
        *self.diag.lock() = Some(Diagnostics::new(&self.store.diagnostics_dir()));
    }

    // ----------------------------------------------------------- status

    /// Ends the overhead test, waiting or running, and puts everything back.
    fn overhead_stop(&mut self) {
        self.overhead_pending = None;
        if self.overhead.take().is_some() {
            self.shared.test_stage.store(0, Ordering::Relaxed);
            self.diag_enabled.store(self.settings.diagnostics, Ordering::Relaxed);
        }
        self.publish_status();
    }

    /// The round on screen is all the open report has, if there is one: with
    /// the benchmark in it nothing else is lost. The practice range can't be
    /// told from a match, so that is all there is to go by.
    fn only_this_round(&self) -> bool {
        self.manager.session.as_ref().is_none_or(|s| !self.round_before && s.matches.len() <= 1 && s.matches.iter().all(|m| m.ended_ms.is_none()))
    }

    /// Begins the overhead test. The round it runs in isn't kept (see
    /// `only_this_round`), and its footage goes with the rolling buffer.
    fn overhead_start(&mut self, now: i64) {
        self.overhead_pending = None;
        if let Some(s) = self.manager.finalize(now, FinalizeReason::UserRequested) {
            let _ = self.store.delete_session_file(&s.id);
        }
        self.began_with = None;
        self.hud_seen = false;
        self.detector.reset_match();
        self.benchmark_round = BenchmarkRound::On;
        self.overhead = Some(crate::overhead::OverheadTest::new(now));
        log::info!("overhead test started");
    }

    /// Drive a running overhead test: switch the app's work on and off, and
    /// at the end keep the result and put everything back.
    fn overhead_tick(&mut self, now: i64) {
        if let Some(asked) = self.overhead_pending {
            if now - asked >= BENCHMARK_WAIT_MS {
                log::info!("overhead test not begun in time: off again");
                self.overhead_stop();
            } else if self.run.is_some() && self.game_running && self.pixel_watch.in_match() && self.only_this_round() {
                self.overhead_start(now);
            }
        }
        let playing = self.pixel_watch.in_match();
        let Some(t) = &mut self.overhead else { return };
        t.tick(now, playing);
        match t.stage_at(now) {
            Some(stage) => {
                self.shared.test_stage.store(stage as u8, Ordering::Relaxed);
                self.diag_enabled.store(false, Ordering::Relaxed);
            }
            None => self.overhead_done(now),
        }
    }

    /// The benchmark is over: its time is up, or the round it runs in is.
    /// What it measured till then is the result, if that is enough.
    fn overhead_done(&mut self, now: i64) {
        let Some(t) = &self.overhead else { return };
        let (report, result) = (t.report(), t.result(now));
        self.overhead_stop();
        log::info!("overhead test finished\n{report}");
        if let Err(e) = serde_json::to_vec(&result).map_err(anyhow::Error::from).and_then(|b| crate::store::write_atomic(&self.store.root.join(BENCHMARK_FILE), &b)) {
            log::warn!("saving the benchmark: {e:#}");
        }
        self.benchmark = Some(result);
    }

    /// See `Status::not_recorded`. Between two files nothing records either: it
    /// is one that couldn't be begun or broke off.
    fn not_recorded(&self) -> Option<&'static str> {
        if self.troubles.contains(&Trouble::Capture) {
            return Some(Trouble::Capture.words());
        }
        let off = self.troubles.contains(&Trouble::Recording) && self.shared.want_record.load(Ordering::Relaxed) && !self.shared.recording.load(Ordering::Relaxed);
        off.then(|| match self.store.free_bytes() {
            Ok(free) if free < crate::store::DRIVE_FULL_BYTES => "This game isn't being recorded: the drive for your videos is full. Free up some space and recording continues automatically.",
            _ => "This game isn't being recorded right now. Showcase will keep trying.",
        })
    }

    fn publish_status(&mut self) {
        let now = clock::now_ms();
        let live = self.manager.session.as_ref().map(|s| {
            let mut c = s.clone();
            c.recompute();
            LiveSession {
                id: c.id.clone(),
                started_ms: c.started_ms,
                mode: c.mode.clone(),
                tournament: c.tournament,
                matches: c.matches.iter().map(|m| LiveMatch { label: m.label.clone(), stats: m.stats.clone(), ended: m.ended_ms.is_some() }).collect(),
                totals: c.totals.clone(),
            }
        });
        let frames = self.shared.frames_encoded.load(Ordering::Relaxed);
        self.frames_total.store(frames, Ordering::Relaxed);
        let st = Status {
            reading: crate::postmatch::reading_now(),
            to_read: self.post_queue.ids().cloned().collect(),
            read_now: self.post_queue.ids().filter(|id| self.post_queue.even_in_game(id)).cloned().collect(),
            shrinking: crate::shrink::now(),
            to_shrink: self.settings.save_target().map_or_else(Vec::new, |_| self.shrink_queue.ids().cloned().collect()),
            whole_sound: self.separate.whole(self.settings.voice_only),
            voice_apps: self.voice.names.clone(),
            shrink_failed: self.settings.save_target().map_or(0, |_| self.shrink_left.len()),
            leaving_soon: self.quiet_since.is_some(),
            finishing: self.quiet_since.is_some() && self.holds_on(),
            work: self.work(),
            game_running: self.game_running,
            capturing: self.run.is_some(),
            recording: self.shared.recording.load(Ordering::Relaxed),
            in_play: self.in_play(),
            in_lobby: self.lobby_since().is_some(),
            phase: self.manager.phase,
            live,
            not_recorded: self.not_recorded(),
            errors: self.report_problem.iter().cloned().chain(self.troubles.iter().map(|t| t.words().to_string())).collect(),
            damaged: self.damaged.clone(),
            footage_gb: self.store.footage_bytes() as f32 / 1e9,
            cap_gb: self.settings.storage_cap_gb,
            limit_gb: self.store.limit((self.settings.storage_cap_gb as f64 * 1e9) as u64) as f32 / 1e9,
            soon_gb: self.soon as f32 / 1e9,
            drive_low_gb: self.store.free_bytes().ok().filter(|b| *b < crate::store::DRIVE_SPARE_BYTES).map(|b| b as f32 / 1e9),
            ocr_ms: self.ocr_ms,
            ocr_ok: self.ocr_ok.load(Ordering::Relaxed),
            game_hdr: self.hdr,
            player_name_missing: self.settings.player_name.trim().is_empty(),
            diagnostics: self.settings.diagnostics,
            skipped_mode: self.skipped_mode(),
            overhead_test: self.overhead.as_ref().and_then(|t| {
                t.stage_at(now)?;
                let left = (t.started_ms + crate::overhead::OverheadTest::total_ms() - now).max(0) / 1000;
                Some(format!("Benchmark running, {}:{:02} left.", left / 60, left % 60))
            }),
            benchmark_waiting: self.overhead_pending.is_some(),
            benchmark_next: self.overhead_pending.is_some() && !self.only_this_round(),
            benchmark_unread: self.overhead.as_ref().is_some_and(|t| t.unread(now)),
            benchmark: self.benchmark.clone(),
            last_frame_age_ms: now - self.shared.last_frame_ms.load(Ordering::Relaxed),
            profile_warning: self.profile_warning.clone(),
            folder_missing: self.folder_missing(),
            folder: self.store.root.clone(),
            folder_waits: self.new_folder.is_some(),
            perf: self.shared.perf(),
            engine_fallback: self.settings.capture_engine == crate::settings::CaptureEngine::Hardware && self.shared.hw_disabled.load(Ordering::Relaxed),
            engine_note: *self.shared.hw_note.lock(),
        };
        *self.status_out.lock() = Some(st.clone());
        (self.on_event)(EngineEvent::Status(st));
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_ocr_thread(
    profile: HudProfile,
    rx: Receiver<OcrFrame>,
    tx: Sender<(Observation, f32)>,
    stills_target: Arc<Mutex<Option<(String, i64, std::path::PathBuf)>>>,
    boost_until: Arc<AtomicI64>,
    diag: Arc<Mutex<Option<Diagnostics>>>,
    diag_enabled: Arc<AtomicBool>,
    shared: Arc<Shared>,
    ocr_ok: Arc<AtomicBool>,
) {
    std::thread::Builder::new()
        .name("ocr".into())
        .spawn(move || {
            unsafe {
                let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
            }
            let ocr = loop {
                match Ocr::new() {
                    Ok(o) => break o,
                    Err(e) => {
                        if ocr_ok.swap(false, Ordering::Relaxed) {
                            log::error!("{e:#}");
                        }
                    }
                }
                // The player may add it meanwhile.
                std::thread::sleep(Duration::from_secs(10));
                if matches!(rx.try_recv(), Err(crossbeam_channel::TryRecvError::Disconnected)) {
                    return;
                }
            };
            if !ocr_ok.swap(true, Ordering::Relaxed) {
                log::info!("Windows can read English text now");
            }
            // Lower priority than the game.
            unsafe {
                use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
            }
            let mut last_run: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
            let regions = crate::ocr::region_order(&profile);
            let mut last_still = i64::MIN / 2;
            let (still_tx, still_rx) = bounded::<(std::path::PathBuf, Vec<u8>, u32, u32)>(1);
            let _ = std::thread::Builder::new().name("stills".into()).spawn(move || {
                use windows_capture::encoder::{ImageEncoder, ImageEncoderPixelFormat, ImageFormat};
                unsafe {
                    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};
                    let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
                }
                let Ok(enc) = ImageEncoder::new(ImageFormat::Jpeg, ImageEncoderPixelFormat::Bgra8) else { return };
                while let Ok((path, px, w, h)) = still_rx.recv() {
                    let done = path.parent().map(std::fs::create_dir_all).transpose().map_err(anyhow::Error::from).and_then(|_| Ok(std::fs::write(&path, enc.encode(&px, w, h)?)?));
                    if let Err(e) = done {
                        log::warn!("still {}: {e:#}", path.display());
                    }
                }
            });
            while let Ok(f) = rx.recv() {
                let t = f.t_ms;
                if f.perf {
                    // The overlay crop, enlarged 4x (its text is ~7 px tall).
                    let r = crate::hud::RegionDef { rect: [0.0, 0.0, 1.0, 1.0], scale: 4.0, every_ms: 1000, boost_ms: None };
                    let started = Instant::now();
                    crate::ocr::clear_prepared();
                    if let Ok(lines) = crate::ocr::recognize_region(&ocr, &profile, "perf", &r, &f.image) {
                        let _ = tx.send((Observation { video: false, t_ms: t, region: "perf".into(), lines }, started.elapsed().as_secs_f32() * 1000.0));
                    }
                    continue;
                }
                // After a game only (never during one): a full-size still a
                // second of the results screens, written on its own thread;
                // skipped if that thread is still busy with the last one.
                let target = stills_target.lock().clone();
                if let Some((_, until, dir)) = target {
                    if t <= until && t - last_still >= 1000 && !still_tx.is_full() {
                        last_still = t;
                        let _ = still_tx.try_send((dir.join(format!("{t}.jpg")), f.image.bgra.clone(), f.image.width, f.image.height));
                    }
                }
                let boosted = boost_until.load(Ordering::Relaxed) > t;
                // Any resolution, aspect ratio and HUD scale: read as the
                // 16:9 1080p frame the reading is tuned on.
                let layout = crate::layout::current();
                let raw = std::sync::Arc::new(f.image);
                let frame = crate::ocr::prepare(&raw, &layout);
                for (name, r) in &regions {
                    let every = if boosted { r.boost_ms.unwrap_or(r.every_ms) } else { r.every_ms } as i64;
                    let last = last_run.get(name).copied().unwrap_or(0);
                    if t - last < every - 60 {
                        continue;
                    }
                    last_run.insert(name.clone(), t);
                    let started = Instant::now();
                    let res = crate::ocr::recognize_region(&ocr, &profile, name, r, &frame);
                    match res {
                        Ok(lines) => {
                            let ms = started.elapsed().as_secs_f32() * 1000.0;
                            // The rank panel's figures, read close up first.
                            if let Some(b) = crate::rankpanel::close_look(&ocr, name, &lines, &frame) {
                                let _ = tx.send((Observation { video: false, t_ms: t, region: crate::rankpanel::REGION.into(), lines: b }, ms));
                            }
                            let _ = tx.send((Observation { video: false, t_ms: t, region: name.clone(), lines }, ms));
                        }
                        Err(e) => log::warn!("ocr {name}: {e:#}"),
                    }
                }
                // Diagnostics keep sampling outside recording too, so pre-game
                // screens (ranked RS table) are captured for tuning.
                if diag_enabled.load(Ordering::Relaxed) {
                    let slow = !shared.want_record.load(Ordering::Relaxed);
                    if let Some(d) = diag.lock().as_mut() {
                        d.note_layout(&layout);
                        d.maybe_save_frame(t, &raw, boosted && !slow, slow);
                    }
                }
            }
        })
        .expect("spawn ocr");
}

/// A crash in `work` as an ordinary error, so one game's read can't stop the
/// others (what crashed is in the log, from the panic hook).
fn no_crash<T>(work: impl FnOnce() -> anyhow::Result<T>) -> anyhow::Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|p| {
        let why = p.downcast_ref::<String>().map(String::as_str).or_else(|| p.downcast_ref::<&str>().copied()).unwrap_or("unknown");
        Err(anyhow::anyhow!("the reader crashed: {why}"))
    })
}

/// The drive runs low, or the footage is over the limit by more than a long
/// game takes: that can't wait for the end of the game in progress.
fn room_needed(free: Option<u64>, footage: u64, limit: u64, long_game: u64) -> bool {
    free.is_some_and(|b| b < crate::store::DRIVE_SPARE_BYTES) || footage > limit.saturating_add(long_game)
}

/// How long after a game its post-match screens can still be opened.
const LATE_FINAL_MS: i64 = 20 * 60_000;
/// A game whose footage can't be made smaller yet is looked at again then.
const SHRINK_LATER: Duration = Duration::from_secs(60);
/// Saved highlights are made shorter (`shorten_saved`) a while after the start, when
/// everything else that waits had its turn, and looked at again so often.
const SHORTER_FIRST: Duration = Duration::from_secs(2 * 60);
const SHORTER_EVERY: Duration = Duration::from_secs(11 * 60);

/// How often a folder whose drive was gone is looked for.
const LOOK_EVERY: Duration = Duration::from_secs(60);

/// Games the app was closed in the middle of get their end, and originals of
/// footage it was just making smaller come back.
fn recover_interrupted_sessions(st: &Store) {
    if let Err(why) = st.undo_swap() {
        log::warn!("the originals of footage made smaller: {why:#}");
    }
    if let Err(why) = st.list_left_out() {
        log::warn!("files left out of the list: {why:#}");
    }
    for mut s in st.list_sessions() {
        if s.ended_ms.is_none() {
            // Its footage first: a round goes on for as long as there is any.
            st.attach_chunks(&mut s);
            crate::session::close_live_reading(&mut s, true);
            s.close_interrupted();
            let _ = st.save_session(&s);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pixelcheck::Clues;
    use crate::session::{ChunkRef, Session};
    use crate::settings::{FULL, HALF};
    use crate::types::{EndKind, ScoreRow};

    /// An engine on an empty recordings folder of its own.
    fn engine(name: &str) -> Engine {
        let dir = std::env::temp_dir().join(format!("finals_engine_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut e = Engine::new(Settings { recordings_dir: dir, ..Default::default() }, Arc::new(|_| {}), Default::default());
        // Never the owner's own chat in a test.
        e.voice_known = &[];
        e
    }

    /// It's found in the middle of a game and lost again, and the other choice
    /// changes the recording at once.
    #[test]
    fn voice_apps_come_and_go_and_the_choice_counts_at_once() {
        let mut e = engine("voice");
        e.settings.mic_device = "off".into();
        e.voice_known = voice::APPS;
        let list = |v: &[(u32, &str)]| v.iter().map(|(pid, name)| game::Listed { pid: *pid, parent: 1, name: name.to_string() }).collect::<Vec<_>>();
        let see = |e: &mut Engine, v: &[(u32, &str)]| {
            e.watch_voice(&list(v));
            e.publish_status();
            (e.status_out.lock().as_ref().unwrap().voice_apps.clone(), e.voices.lock().clone())
        };
        assert_eq!(see(&mut e, &[(7, "Spotify.exe")]), (vec![], vec![]));
        assert_eq!(see(&mut e, &[(7, "Spotify.exe"), (8, "Discord.exe")]), (vec!["Discord".to_string()], vec![8]));
        assert_eq!(see(&mut e, &[(9, "Discord.exe")]).1, [9], "started again");
        assert_eq!(see(&mut e, &[]), (vec![], vec![]));
        let old = Arc::new(AtomicBool::new(false));
        e.run = Some(CaptureRun { control: None, audio: AudioRun { stop: old.clone(), threads: vec![], game_pid: std::process::id(), with: wanted(&e.settings, true) } });
        e.apply_settings(e.settings.clone());
        assert!(!old.load(Ordering::Relaxed), "nothing new");
        e.apply_settings(Settings { voice_only: false, ..e.settings.clone() });
        assert!(old.load(Ordering::Relaxed) && !e.shared.config.lock().voice_only);
        assert!(!e.run.as_ref().unwrap().audio.with.voice_only);
        // Only the game: at once too, and no mic whichever is picked.
        let all = Arc::new(AtomicBool::new(false));
        e.run.as_mut().unwrap().audio.stop = all.clone();
        e.apply_settings(Settings { voice_only: true, game_only: true, mic_device: String::new(), ..e.settings.clone() });
        let with = &e.run.as_ref().unwrap().audio.with;
        assert!(all.load(Ordering::Relaxed) && with.game_only && with.mic.is_none() && audio::sources(with, 7) == [audio::Source::Game(7)]);
        e.run.take().unwrap().audio.stop();
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    /// Stands in for Windows' own start entry.
    #[derive(Clone, Default)]
    struct FakeEntry(Arc<Mutex<Vec<Option<String>>>>);

    impl crate::startup::StartEntry for FakeEntry {
        fn set(&self, command: Option<&str>) -> anyhow::Result<()> {
            self.0.lock().push(command.map(str::to_string));
            Ok(())
        }
    }

    /// The owner's words: a great one must never slip through. Its video stays
    /// when room is made, unless the switch is off or the player let it go. One
    /// of a bot match isn't kept while highlights from those are off.
    #[test]
    fn a_star_is_saved_before_its_video_would_go() {
        let played = |name: &str, on: bool, let_go: bool, mode: &str, bots: bool| {
            let mut e = engine(name);
            let told = Arc::new(Mutex::new(0));
            let t = told.clone();
            e.on_event = Arc::new(move |ev| *t.lock() += matches!(ev, EngineEvent::SessionUpdated(_)) as usize);
            e.settings.save_stars = on;
            e.settings.bot_highlights = bots;
            let st = Store { root: e.store.root.clone() };
            // A game with a star at the start of its video, and a newer one.
            let (mut s, star) = (crate::shrink::tests::read_game(1), crate::moments::tests::bernal());
            (s.started_ms, s.ended_ms, s.matches, s.next_event_id) = (0, star.ended_ms, star.matches, star.next_event_id);
            s.mode = Some(mode.into());
            s.chunks = (0..3).map(|i| ChunkRef::new(format!("{i}.mp4"), i * 300_000, (i + 1) * 300_000)).collect();
            let mut new = crate::shrink::tests::read_game(2);
            (new.started_ms, new.ended_ms, new.chunks) = (2_000_000, Some(2_100_000), vec![ChunkRef::new("new.mp4", 2_000_000, 2_100_000)]);
            for c in s.chunks.iter().chain(&new.chunks) {
                std::fs::write(st.chunk_path(&c.file), vec![0u8; 1_000_000]).unwrap();
            }
            st.save_session(&s).unwrap();
            st.save_session(&new).unwrap();
            let at = st.moments(&s).into_iter().find(|m| m.star).unwrap().at_ms;
            e.settings.storage_cap_gb = 1.0;
            e.enforce_retention();
            let first = *told.lock();
            if let_go {
                st.mark_moment(&s.id, at, false, 0).unwrap();
                e.starred.clear(); // the app was started again
            }
            e.settings.storage_cap_gb = 0.001;
            e.enforce_retention();
            let now = st.load_session(&s.id).unwrap();
            assert!(now.footage_deleted);
            let out = (first, now.marks.iter().any(|m| m.saved), (0..3).map(|i| st.chunk_path(&format!("{i}.mp4")).exists()).collect::<Vec<_>>());
            let _ = std::fs::remove_dir_all(&st.root);
            out
        };
        let run = |name: &str, on, let_go| played(name, on, let_go, "Quick Cash", false);
        assert_eq!(run("star_on", true, false), (1, true, vec![true, false, false]), "only the piece it plays in stays");
        assert_eq!(run("star_off", false, false), (0, false, vec![false; 3]));
        assert_eq!(run("star_let_go", true, true), (1, false, vec![false; 3]), "the player's word stands");
        assert_eq!(played("star_bots_off", true, false, "Quick Cash (Bots)", false), (0, false, vec![false; 3]));
        assert_eq!(played("star_bots_on", true, false, "Quick Cash (Bots)", true), (1, true, vec![true, false, false]));
    }

    #[test]
    fn windows_starts_it_only_while_a_game_waits() {
        let mut e = engine("start_entry");
        let entry = FakeEntry::default();
        e.start_entry = Box::new(entry.clone());
        // Each change of the entry since the last look: there (true) or not.
        let changes = |e: &mut Engine| {
            e.keep_start_entry();
            e.keep_start_entry();
            entry.0.lock().drain(..).map(|c| c.is_some_and(|c| c.ends_with("--catch-up"))).collect::<Vec<_>>()
        };
        assert_eq!(changes(&mut e), [false], "one left behind goes");
        e.post_queue.finished("a");
        assert_eq!(changes(&mut e), [false; 0], "the switch is off");
        e.settings.catch_up = true;
        assert_eq!(changes(&mut e), [true]);
        // Being read: the PC may be turned off in the middle of it.
        let id = e.post_queue.take(false).unwrap();
        e.post_busy.store(true, Ordering::Relaxed);
        assert_eq!(changes(&mut e), [false; 0]);
        assert!(e.waiting.load(Ordering::Relaxed));
        e.post_busy.store(false, Ordering::Relaxed);
        assert_eq!(changes(&mut e), [false], "all read");
        assert!(!e.waiting.load(Ordering::Relaxed));
        // Ended, but the engine hasn't heard how yet: it may go on.
        e.post_tx.send((id.clone(), PostOutcome::Again)).unwrap();
        assert_eq!(changes(&mut e), [true]);
        e.last_post_check = Instant::now();
        e.post_match_work();
        assert_eq!(e.post_queue.take(false).as_ref(), Some(&id));
        assert_eq!(changes(&mut e), [false]);
        // One that keeps failing doesn't start the app for ever.
        e.post_queue.finished(&id);
        assert_eq!(changes(&mut e), [true]);
        while !e.post_queue.failed(&id) {}
        assert_eq!(changes(&mut e), [false]);
        e.post_queue.finished("b");
        e.settings.catch_up = false;
        assert_eq!(changes(&mut e), [false; 0]);
        // Making footage smaller doesn't count, waiting or going on.
        e.post_queue.take(false);
        (e.settings.catch_up, e.settings.save_as) = (true, Some(HALF));
        assert_eq!(changes(&mut e), [false; 0]);
        e.shrink_queue.finished("b");
        assert_eq!(changes(&mut e), [false; 0]);
        e.shrinking = true;
        e.post_busy.store(true, Ordering::Relaxed);
        assert_eq!(changes(&mut e), [false; 0]);
        e.post_busy.store(false, Ordering::Relaxed);
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    #[test]
    fn nothing_is_read_in_the_first_minute_with_the_pc() {
        let mut e = engine("read_from");
        e.post_queue.finished("gone");
        let look = |e: &mut Engine| {
            e.last_post_check = Instant::now() - Duration::from_secs(6);
            e.post_match_work();
            e.post_queue.contains("gone")
        };
        e.read_from = Instant::now() + Duration::from_secs(60);
        assert!(look(&mut e));
        e.read_from = Instant::now();
        // Nor while THE FINALS runs, which a copy like that doesn't record.
        (e.catching_up, e.game_running) = (true, true);
        assert!(look(&mut e) && e.post_stop.load(Ordering::Relaxed));
        e.game_running = false;
        assert!(!look(&mut e));
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    #[test]
    fn a_picture_read_after_the_game_closed_begins_no_game() {
        let mut e = engine("late_picture");
        let play = |e: &mut Engine| {
            let t = clock::now_ms();
            (0..10).for_each(|i| e.apply_signal(Signal::InMatch { t: t + i * 1_000, clock: None }));
        };
        play(&mut e);
        assert!(!e.in_play(), "nothing would end it, and no game is read meanwhile");
        e.game_running = true;
        play(&mut e);
        assert!(e.in_play());
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    /// 2026-12-22: THE FINALS closed soon after a game, and reading still
    /// waited out the 3 minutes of stills of its results screens.
    /// Windows gave no list of what runs for once: the game counted as closed,
    /// and its round was cut in two.
    #[test]
    fn a_look_that_finds_nothing_at_all_says_nothing_about_the_game() {
        let mut e = engine("no_list");
        e.settings.game_process = "ft-game.exe".into();
        e.game_running = true;
        e.manager.session = Some(Session::new(clock::now_ms(), "Ranger"));
        e.watch_programs(&[]);
        assert!(e.game_running && e.manager.session.is_some());
        e.watch_programs(&[game::Listed { pid: 4, parent: 0, name: "System".into() }]);
        assert!(!e.game_running && e.manager.session.is_none(), "it is closed");
        clear(&[&e.store.root]);
    }

    #[test]
    fn reading_begins_once_the_game_is_closed() {
        let mut e = engine("closed_reads");
        e.settings.game_process = "no_such_game.exe".into();
        e.game_running = true;
        let t = clock::now_ms();
        (0..10).for_each(|i| e.apply_signal(Signal::InMatch { t: t - 60_000 + i * 1_000, clock: None }));
        let id = e.manager.session.as_ref().unwrap().id.clone();
        e.finalize(FinalizeReason::BackToMenu);
        e.update_stills();
        let taking = |e: &Engine| e.store.stills_taking(&id, clock::now_ms());
        assert!(taking(&e), "still in the menus: its results screens may come");
        e.watch_game();
        e.update_stills();
        assert!(!taking(&e) && e.stills_target.lock().is_none());
        // One it is closed in the middle of has none to wait for either.
        e.game_running = true;
        (0..10).for_each(|i| e.apply_signal(Signal::InMatch { t: t + i * 1_000, clock: None }));
        let id = e.manager.session.as_ref().unwrap().id.clone();
        e.watch_game();
        e.update_stills();
        assert!(!e.game_running && !e.store.stills_taking(&id, clock::now_ms()));
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    /// Friends' games of 2026-12-27: back in the lobby, nothing was read until the
    /// 3 minutes of stills were over, "Read now" pressed or not, and not at all
    /// while the recorder ran on a page of the menu without its bar.
    #[test]
    fn reading_begins_in_the_lobby_and_stops_for_the_next_match() {
        let mut e = engine("lobby_reads");
        e.game_running = true;
        let t = clock::now_ms();
        let menu = |e: &mut Engine, from: i64, to: i64| (from..=to).step_by(1_000).for_each(|at| {
            e.shared.menu_seen_ms.store(at, Ordering::Relaxed);
            e.shared.last_frame_ms.store(at, Ordering::Relaxed);
            e.drain_pixel();
            e.update_lobby();
            e.update_stills();
        });
        let look = |e: &mut Engine| {
            e.last_post_check = Instant::now() - Duration::from_secs(6);
            e.post_match_work();
            e.post_queue.ids().count()
        };
        (0..10).for_each(|i| e.apply_signal(Signal::InMatch { t: t - 100_000 + i * 1_000, clock: None }));
        let id = e.manager.session.as_ref().unwrap().id.clone();
        // It closes on its results screens: those are still to come.
        e.finalize(FinalizeReason::MatchOver);
        e.update_lobby();
        e.update_stills();
        let taking = |e: &Engine| e.store.stills_taking(&id, clock::now_ms());
        assert!(taking(&e) && e.lobby_since().is_none());
        // Recording since before the menu: the file is cut, and waited for.
        e.shared.want_record.store(true, Ordering::Relaxed);
        e.shared.recording.store(true, Ordering::Relaxed);
        e.shared.cut_request.store(false, Ordering::Relaxed);
        e.file_began_ms = t - 60_000;
        menu(&mut e, t - 30_000, t - 27_000);
        assert!(taking(&e) && look(&mut e) == 1 && e.post_stop.load(Ordering::Relaxed), "not sure yet");
        menu(&mut e, t - 26_000, t - 20_000);
        assert!(!taking(&e) && e.shared.cut_request.load(Ordering::Relaxed) && e.shared.in_lobby.load(Ordering::Relaxed));
        e.ocr_ok.store(true, Ordering::Relaxed);
        assert_eq!(look(&mut e), 1, "its last file is still open");
        e.shared.finishing.store(1, Ordering::Relaxed);
        e.shared.events.send(CaptureEvent::ChunkStarted { file: "lobby.mp4".into(), start_ms: t - 19_000 }).unwrap();
        assert_eq!(look(&mut e), 1, "and now being written");
        e.shared.finishing.store(0, Ordering::Relaxed);
        // The next file is the lobby's: beside it the game is read.
        assert_eq!(look(&mut e), 0);
        assert!(e.reading.as_ref() == Some(&id) && !e.post_stop.load(Ordering::Relaxed) && e.in_play());
        // A loading screen: stopped at the next turn, and nothing new begins.
        e.post_queue.finished("next");
        e.shared.loading_seen_ms.store(t - 18_000, Ordering::Relaxed);
        e.drain_pixel();
        e.update_lobby();
        look(&mut e);
        assert!(e.post_stop.load(Ordering::Relaxed) && !e.shared.in_lobby.load(Ordering::Relaxed) && e.post_queue.contains("next"));
        // "Read now" pressed there with the question still up from the match:
        // it's first, and waits for the lobby like any other. In a match it goes on.
        menu(&mut e, t - 17_000, t - 10_000);
        e.publish_status();
        assert!(e.lobby_since().is_some() && e.status_out.lock().as_ref().unwrap().in_lobby);
        let press = |e: &mut Engine| {
            e.read_now("next", true);
            e.post_queue.even_in_game("next")
        };
        assert!(!press(&mut e));
        e.manager.loading_screen(t - 9_000);
        assert!(press(&mut e));
        // The benchmark is play, wherever it runs.
        menu(&mut e, t - 8_000, t);
        assert!(e.lobby_since().is_some());
        e.overhead = Some(crate::overhead::OverheadTest::new(t));
        assert!(e.lobby_since().is_none());
        while e.post_busy.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(5));
        }
        clear(&[&e.store.root]);
    }

    #[test]
    fn an_older_windows_is_not_asked_for_what_it_cannot_do() {
        let every = Duration::from_millis(30);
        let (off, plain) = (DrawBorderSettings::WithoutBorder, DrawBorderSettings::Default);
        let (timed, any) = (MinimumUpdateIntervalSettings::Custom(every), MinimumUpdateIntervalSettings::Default);
        assert_eq!(capture_extras(true, true, every), (off, timed), "as it always was");
        assert_eq!(capture_extras(true, false, every), (off, any), "Windows 11 before 24H2");
        assert_eq!(capture_extras(false, false, every), (plain, any), "Windows 10");
    }

    /// "The game" is this very test program (it has no window to record), or
    /// one that isn't there.
    #[test]
    fn it_leaves_a_while_after_the_game_unless_that_comes_back() {
        let left = Arc::new(AtomicU32::new(0));
        let l = left.clone();
        let mut e = engine("stay");
        e.on_event = Arc::new(move |ev| {
            if matches!(ev, EngineEvent::TimeToLeave) {
                l.fetch_add(1, Ordering::Relaxed);
            }
        });
        assert_eq!(e.stay, Duration::from_millis(crate::lifecycle::STAY_MS));
        // Plenty of room: a look takes longer on a busy PC.
        e.stay = Duration::from_millis(1_000);
        let me = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().into_owned();
        // As the engine's loop does, for so many ms: did it want to leave?
        let look = |e: &mut Engine, ms: u64| {
            let until = Instant::now() + Duration::from_millis(ms);
            while Instant::now() < until {
                e.watch_game();
                e.leave_in_time();
                std::thread::sleep(Duration::from_millis(10));
            }
            left.swap(0, Ordering::Relaxed)
        };
        let game = |e: &mut Engine, on: bool| {
            e.settings.game_process = if on { me.clone() } else { "no_such_game.exe".into() };
            e.watch_game();
            assert_eq!(e.game_running, on);
        };
        game(&mut e, true);
        game(&mut e, false);
        assert_eq!(look(&mut e, 1_300), 0, "only when it's told to");

        // Back in time: recorded as ever, and the leaving is off.
        game(&mut e, true);
        game(&mut e, false);
        e.quiet_since = Some(Instant::now());
        assert_eq!(look(&mut e, 100), 0);
        game(&mut e, true);
        assert_eq!(look(&mut e, 1_300), 0, "it left beside the game");
        assert!(e.quiet_since.is_none());
        game(&mut e, false);
        assert_eq!(look(&mut e, 1_300), 0, "each time the game closes is a new decision");

        // It doesn't come back: once, after the time.
        e.quiet_since = Some(Instant::now());
        assert_eq!(look(&mut e, 150), 0);
        assert_eq!(look(&mut e, 1_300), 1);
        assert_eq!(look(&mut e, 1_300), 0);

        // The time starts after the reading; making footage smaller isn't that.
        e.quiet_since = Some(Instant::now());
        e.post_queue.finished("waiting");
        assert_eq!(look(&mut e, 1_300), 0);
        e.post_queue.take(false);
        e.post_busy.store(true, Ordering::Relaxed);
        assert_eq!(look(&mut e, 1_300), 0, "it's being read");
        e.post_busy.store(false, Ordering::Relaxed);
        assert_eq!(look(&mut e, 150), 0);
        (e.shrinking, e.quiet_since) = (true, Some(Instant::now()));
        e.post_busy.store(true, Ordering::Relaxed);
        assert_eq!(look(&mut e, 1_300), 1);
        e.post_busy.store(false, Ordering::Relaxed);
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    /// The window was closed with "Keep going in the tray": it leaves once all
    /// is done, whatever that was, and not while something waits.
    #[test]
    fn closed_to_finish_it_leaves_only_when_all_is_done() {
        let left = Arc::new(AtomicU32::new(0));
        let l = left.clone();
        let mut e = engine("finish_first");
        e.on_event = Arc::new(move |ev| drop(l.fetch_add(matches!(ev, EngineEvent::TimeToLeave) as u32, Ordering::Relaxed)));
        e.settings.save_as = Some(HALF);
        e.stay = Duration::from_millis(100);
        let look = |e: &mut Engine| {
            for _ in 0..25 {
                e.leave_in_time();
                std::thread::sleep(Duration::from_millis(10));
            }
            left.swap(0, Ordering::Relaxed)
        };
        assert_eq!(e.work(), Work::default());
        e.post_queue.finished("a");
        e.reading = Some("b".into());
        e.shrink_queue.finished("c");
        e.smaller_now = Some("d".into());
        assert_eq!(e.work(), Work { read: 2, shrink: 2, saving: false }, "what is under way counts too");
        // Without being asked it doesn't stay for the videos.
        e.post_queue.take(false);
        e.reading = None;
        e.quiet_since = Some(Instant::now());
        assert_eq!(look(&mut e), 1);
        (e.finish_first, e.quiet_since) = (true, Some(Instant::now()));
        assert_eq!(look(&mut e), 0, "one is being made smaller, one waits");
        e.shrink_queue.take(false);
        assert_eq!(look(&mut e), 0);
        // One that can't be done now (no room on the drive) doesn't keep it.
        e.last_post_check = Instant::now();
        e.post_tx.send(("d".into(), PostOutcome::Shrunk(crate::shrink::Outcome { changed: false, left: Left::Later }))).unwrap();
        e.post_match_work();
        assert_eq!(e.work(), Work::default());
        *e.uses.saving.lock() = vec!["clip".into()];
        assert_eq!(look(&mut e), 0, "a video is being saved");
        e.uses.saving.lock().clear();
        assert_eq!(look(&mut e), 1);
        // Nothing gets smaller any more, and Windows can't read: nothing to wait for.
        e.shrink_queue.finished("c");
        e.post_queue.finished("a");
        e.settings.save_as = None;
        e.settings.shrink = crate::settings::Shrink::Off;
        e.ocr_ok.store(false, Ordering::Relaxed);
        assert_eq!(e.work(), Work::default());
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    /// "The game" is this very test program again.
    #[test]
    fn an_update_waits_for_the_game_and_for_work_going_on_but_not_for_the_line() {
        let asked = Arc::new(AtomicU32::new(0));
        let a = asked.clone();
        let mut e = engine("update");
        e.on_event = Arc::new(move |ev| {
            if matches!(ev, EngineEvent::TimeToUpdate) {
                a.fetch_add(1, Ordering::Relaxed);
            }
        });
        e.settings.game_process = "no_such_game.exe".into();
        // As the page's side does each second; twice, as the engine's loop runs on.
        let goes = |e: &mut Engine| {
            e.update.ready.store(true, Ordering::Relaxed);
            e.update_in_time();
            e.update_in_time();
            asked.swap(0, Ordering::Relaxed)
        };
        e.update_in_time();
        assert_eq!(asked.load(Ordering::Relaxed), 0, "there is none");
        assert_eq!(goes(&mut e), 1, "once");

        e.post_busy.store(true, Ordering::Relaxed);
        assert_eq!(goes(&mut e), 0, "a game is being read");
        e.shrinking = true;
        assert_eq!(goes(&mut e), 0, "or made smaller");
        (e.shrinking, e.post_busy) = (false, Default::default());
        *e.uses.saving.lock() = vec!["clip".into()];
        assert_eq!(goes(&mut e), 0);
        e.uses.saving.lock().clear();
        e.shared.recording.store(true, Ordering::SeqCst);
        assert_eq!(goes(&mut e), 0);
        e.shared.recording.store(false, Ordering::SeqCst);
        e.unsaved_reports.push(unread(1));
        assert_eq!(goes(&mut e), 0, "a report isn't on disk yet");
        e.unsaved_reports.clear();
        e.update.in_use.store(true, Ordering::Relaxed);
        assert_eq!(goes(&mut e), 0);
        e.update.in_use.store(false, Ordering::Relaxed);

        // THE FINALS, before the engine has noticed it, and after.
        e.settings.game_process = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().into_owned();
        assert!(!e.game_running);
        assert_eq!(goes(&mut e), 0);
        e.game_running = true;
        assert_eq!(goes(&mut e), 0);
        (e.game_running, e.settings.game_process) = (false, "no_such_game.exe".into());

        // What only waits its turn is left to the new version, and doesn't
        // begin in the seconds until the app closes.
        e.post_queue.finished("waits");
        e.last_post_check = Instant::now() - Duration::from_secs(6);
        assert_eq!(goes(&mut e), 1);
        e.post_match_work();
        assert!(e.post_queue.contains("waits") && !e.post_busy.load(Ordering::Relaxed));
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    /// Through the engine's own thread and commands, as the app uses it.
    #[test]
    fn a_game_on_its_way_or_an_opened_window_puts_the_leaving_off() {
        let dir = std::env::temp_dir().join(format!("finals_engine_test_stay_run_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (tx, rx) = unbounded();
        let settings = Settings { recordings_dir: dir.clone(), game_process: "no_such_game.exe".into(), ..Default::default() };
        let on_event: Arc<dyn Fn(EngineEvent) + Send + Sync> = Arc::new(move |ev| {
            if matches!(ev, EngineEvent::TimeToLeave) {
                let _ = tx.send(Instant::now());
            }
        });
        let status = Arc::new(Mutex::new(None));
        let (cmd, cmds) = unbounded();
        let st = status.clone();
        let thread = std::thread::spawn(move || {
            let mut e = Engine::new(settings, on_event, st);
            e.stay = Duration::from_millis(2_500);
            e.run(cmds);
        });
        let soon = || status.lock().as_ref().is_some_and(|s: &Status| s.leaving_soon);
        cmd.send(Command::GameComing).unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(4_000)).is_err() && !soon(), "nobody said it leaves");
        cmd.send(Command::LeaveLater(true)).unwrap();
        std::thread::sleep(Duration::from_millis(1_500));
        assert!(soon());
        let again = Instant::now();
        cmd.send(Command::GameComing).unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(10)).unwrap() - again >= Duration::from_millis(2_500), "its time started again");
        cmd.send(Command::LeaveLater(true)).unwrap();
        cmd.send(Command::LeaveLater(false)).unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(4_000)).is_err() && !soon());
        // Closed by hand meanwhile: at once.
        cmd.send(Command::LeaveLater(true)).unwrap();
        let t = Instant::now();
        cmd.send(Command::Shutdown).unwrap();
        thread.join().unwrap();
        assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// On a real PC, with programs of its own (`voice::tests::plays`) that hum too low
    /// and quiet to hear: a "game", a "voice app" that plays in a part of itself, a
    /// "music app", and another one opened from the voice app. Nothing but the first
    /// two is in any file, and the two are in step.
    /// `cargo test --release --lib -- --ignored --nocapture music_is_in_none_of_the_files`
    #[test]
    #[ignore]
    fn music_is_in_none_of_the_files() {
        use crate::voice::{Playing, hum, late};
        const GAME: f64 = 47.0;
        const VOICE: f64 = 61.0;
        const MUSIC: [f64; 2] = [113.0, 131.0];
        let mut e = engine("music");
        e.settings.mic_device = "off".into();
        e.settings.game_process = "ft-game.exe".into();
        e.voice_known = &[voice::App { name: "Test chat", exe: "ft-voice.exe", parts: true }];
        let dir = e.store.root.join("programs");
        let game = Playing::start(&dir, "ft-game.exe", GAME, "");
        let music = Playing::start(&dir, "ft-music.exe", MUSIC[0], "");
        let chat = || Playing::start(&dir, "ft-voice.exe", 0.0, &format!("ft-voice.exe={VOICE},ft-music.exe={}", MUSIC[1]));
        // What it's up against: the same way of listening, at the music itself.
        let alone = |pid: u32| {
            let (tx, rx) = bounded(8_000);
            let stop = Arc::new(AtomicBool::new(false));
            let t = audio::spawn_source(tx, stop.clone(), audio::Source::Voice(pid), Default::default());
            std::thread::sleep(Duration::from_secs(5));
            stop.store(true, Ordering::Relaxed);
            t.join().unwrap();
            rx.try_iter().flat_map(|p| p.pcm).skip(48_000 * 4).collect::<Vec<u8>>()
        };
        println!("the music app by itself: {:.0} dB", hum(&alone(music.pid()), MUSIC[0]));
        assert!(hum(&alone(music.pid()), MUSIC[0]) > -70.0);

        e.watch_game();
        assert!(e.game_running && e.voice.names.is_empty());
        e.run = Some(CaptureRun { control: None, audio: AudioRun::start(&e.audio_tx, wanted(&e.settings, true), game.pid(), &e.voices, &e.mic_loudest) });
        let (rx, cfg) = (e.shared.audio_rx.clone(), RecordConfig { chunks_dir: e.store.chunks_dir(), mic: false, ..e.shared.config.lock().clone() });
        let mut open: Option<Playing> = None;
        crate::capture::record_sound(&rx, &cfg, "a.mp4", 27, &mut |s| {
            match s {
                5 | 18 => open = Some(chat()),
                13 => open = None,
                _ => {}
            }
            e.watch_game();
        });
        assert_eq!(e.voice.names, ["Test chat"]);
        assert_eq!(e.voice.pids.len(), 1, "only its part, not the music it opened");
        assert_ne!(e.voice.pids[0], open.as_ref().unwrap().pid());
        println!("the voice app with all it opened: music at {:.0} dB", hum(&alone(open.as_ref().unwrap().pid()), MUSIC[1]));
        e.run.take().unwrap().audio.stop();
        drop((open, game, music));

        let read = |p: &std::path::Path| {
            let mut pcm = Vec::new();
            crate::clip::each_sound(p, &mut |b| {
                pcm.extend_from_slice(b);
                true
            })
            .unwrap();
            pcm
        };
        let part = |pcm: &[u8], from: usize, to: usize| pcm[from * 192_000..(to * 192_000).min(pcm.len())].to_vec();
        let mp4 = e.store.chunk_path("a.mp4");
        let [g, v] = [crate::tracks::Track::Game, crate::tracks::Track::Other].map(|t| e.store.chunk_path(&crate::tracks::side_file("a.mp4", t)));
        assert!(!e.store.chunk_path("a.mic.m4a").exists());
        // What a clip and "Export video" are made of it.
        let tracks = vec![(g.clone(), 1.0), (v.clone(), 1.0)];
        let clip = |name: &str, tracks: Vec<(std::path::PathBuf, f32)>| {
            let out = e.store.root.join(name);
            crate::clip::make(&[crate::clip::Part { path: mp4.clone(), from_ms: 0, to_ms: 26_000, tracks, joined: (false, false) }], &out, false, &mut |_| {}, &|| false).unwrap();
            out
        };
        let (plain, mixed) = (clip("plain.mp4", vec![]), clip("mixed.mp4", tracks));
        for (name, file) in [("the video", &mp4), ("game", &g), ("comms", &v), ("clip as recorded", &plain), ("clip with sliders", &mixed)] {
            let pcm = read(file);
            let at = |f: f64, from, to| hum(&part(&pcm, from, to), f);
            // What the voice app opens is known for what it is at the next look, a
            // second later.
            let new = [5, 6, 18, 19];
            let worst = (0..26).flat_map(|s| MUSIC.map(|f| if f == MUSIC[1] && new.contains(&s) { f64::MIN } else { at(f, s, s + 1) })).fold(f64::MIN, f64::max);
            println!("{name}, {:.2} s: game {:.0} {:.0} {:.0} dB; voice before {:.0}, open {:.0}, closed {:.0}, open again {:.0} dB; music at most {worst:.0} dB", pcm.len() as f64 / 192_000.0, at(GAME, 0, 4), at(GAME, 8, 12), at(GAME, 13, 17), at(VOICE, 0, 4), at(VOICE, 8, 12), at(VOICE, 14, 18), at(VOICE, 21, 25));
            assert!(worst < -95.0, "{name}: music");
            assert!(pcm.len() > 26 * 192_000 - 96_000);
            for (from, to) in [(0, 4), (4, 8), (8, 12), (12, 16), (16, 20), (20, 24)] {
                assert_eq!(at(GAME, from, to) > -75.0, name != "comms", "{name}: the game from {from} s");
            }
            for (from, to, there) in [(0, 4, false), (8, 12, true), (14, 18, false), (21, 25, true)] {
                assert_eq!(at(VOICE, from, to) > -75.0, there && name != "game", "{name}: the voice from {from} s");
            }
        }
        for (from, to) in [(8, 12), (21, 25)] {
            let (a, b) = (late(&part(&read(&g), from, to), GAME), late(&part(&read(&v), from, to), VOICE));
            let off = (a - b + 1_500.0).rem_euclid(1_000.0) - 500.0;
            println!("game and voice, from {from} s: {off:.1} ms apart");
            assert!(off.abs() < 30.0);
        }
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    /// What the sound threads take of one processor thread. Keeps no sound.
    #[test]
    #[ignore]
    fn what_the_sound_threads_cost() {
        let e = engine("sound-cost");
        let mine = || unsafe {
            use windows::Win32::Foundation::FILETIME;
            let (mut a, mut b, mut k, mut u) = Default::default();
            windows::Win32::System::Threading::GetProcessTimes(windows::Win32::System::Threading::GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u).unwrap();
            let t = |f: FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 1e7;
            t(k) + t(u)
        };
        let me = std::process::id();
        for (name, voice_only, pids) in [("everything you hear", false, vec![]), ("voice only, none open", true, vec![]), ("one voice app", true, vec![me]), ("in 6 parts", true, (0..6).map(|i| me + i * 4).collect())] {
            *e.voices.lock() = pids;
            let run = AudioRun::start(&e.audio_tx, audio::Wanted { split: true, voice_only, game_only: false, mic: None }, me, &e.voices, &e.mic_loudest);
            std::thread::sleep(Duration::from_secs(2));
            let t = mine();
            for _ in 0..80 {
                std::thread::sleep(Duration::from_millis(100));
                e.shared.audio_rx.try_iter().for_each(drop);
            }
            println!("{name}: {:.2} % of one processor thread", (mine() - t) / 8.0 * 100.0);
            run.stop();
        }
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    /// Windows says no while a game is on, on a PC where it never worked: it's
    /// recorded as one sound once that is sure, and says so. It says yes after all:
    /// back to separate tracks, in the same game. The start of a recording asks
    /// nothing and waits for nothing.
    #[test]
    fn the_recording_follows_what_windows_says_about_separate_sound() {
        let (yes, slow) = (Arc::new(AtomicBool::new(false)), Duration::from_millis(1_500)); // (far more than a busy PC takes for one look)
        let says = yes.clone();
        let ask = move || {
            std::thread::sleep(slow);
            if says.load(Ordering::Relaxed) { Ok(()) } else { Err(anyhow::anyhow!("not now")) }
        };
        let mut e = engine("whole-sound");
        e.separate = Box::leak(Box::new(audio::Separate::new(ask.clone(), Duration::ZERO, None)));
        // Never the owner's mic in a test.
        e.settings.mic_device = "off".into();
        e.settings.game_process = "no_such_game.exe".into();
        let me = std::process::id();
        e.run = Some(CaptureRun { control: None, audio: AudioRun { stop: Default::default(), threads: vec![], game_pid: me, with: wanted(&e.settings, true) } });
        let now = |e: &Engine| {
            let c = e.shared.config.lock();
            (c.split, c.whole_sound, e.run.as_ref().unwrap().audio.with.split)
        };
        let look = |e: &mut Engine, until: Option<bool>| {
            let t = Instant::now();
            while e.separate.answer() != until {
                let at = Instant::now();
                e.watch_game();
                assert!(at.elapsed() < slow, "the engine waited {:?}", at.elapsed());
                assert!(t.elapsed() < Duration::from_secs(20));
                std::thread::sleep(Duration::from_millis(10));
            }
            e.watch_game();
        };
        assert_eq!(now(&e), (true, false, true), "not known yet: as on nearly every PC");
        look(&mut e, Some(false));
        assert_eq!(now(&e), (true, false, true), "no music in it before that's sure");
        e.separate.refused_for(Duration::from_secs(30));
        e.watch_game();
        assert_eq!(now(&e), (false, true, false));
        e.publish_status();
        assert!(e.status_out.lock().as_ref().unwrap().whole_sound);
        // Without any sound there is nothing to say.
        e.apply_settings(Settings { record_audio: false, ..e.settings.clone() });
        assert_eq!(now(&e), (false, false, false));
        e.apply_settings(Settings { record_audio: true, ..e.settings.clone() });
        assert_eq!(now(&e), (false, true, false));
        yes.store(true, Ordering::Relaxed);
        e.separate.ask(true);
        look(&mut e, Some(true));
        assert_eq!(now(&e), (true, false, true));
        e.publish_status();
        assert!(!e.status_out.lock().as_ref().unwrap().whole_sound);
        // Where it worked once a no changes nothing, however long; but it does with
        // all he hears picked, as the whole PC is what he wants then.
        let once = e.store.root.join("once.txt");
        std::fs::write(&once, "").unwrap();
        yes.store(false, Ordering::Relaxed);
        e.separate = Box::leak(Box::new(audio::Separate::new(ask, Duration::ZERO, Some(once))));
        look(&mut e, Some(false));
        e.separate.refused_for(Duration::from_secs(3_000));
        e.watch_game();
        assert_eq!(now(&e), (true, false, true));
        e.publish_status();
        assert!(!e.status_out.lock().as_ref().unwrap().whole_sound);
        e.apply_settings(Settings { voice_only: false, ..e.settings.clone() });
        assert_eq!(now(&e), (false, true, false));
        e.apply_settings(Settings { voice_only: true, ..e.settings.clone() });
        assert_eq!(now(&e), (true, false, true));
        e.run.take().unwrap().audio.stop();
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    #[test]
    fn a_silent_mic_is_noted_with_its_game() {
        let mut e = engine("mic");
        let now = clock::now_ms();
        let long_ago = now - MIC_GAME_MS;
        let heard = |e: &mut Engine, loudest, from| {
            e.mic_loudest.store(loudest, Ordering::Relaxed);
            e.mic_in_game(from, now).map(|m| m.heard)
        };
        assert_eq!(heard(&mut e, 5, long_ago), Some(false));
        e.mic_loudest.store(328, Ordering::Relaxed);
        assert_eq!(e.mic_in_game(long_ago, now).unwrap().loudest_db, Some(-40.0));
        assert_eq!(heard(&mut e, 900, long_ago), Some(true));
        assert_eq!(e.mic_loudest.load(Ordering::Relaxed), 0, "each game on its own");
        assert_eq!(heard(&mut e, 0, now - 60_000), None, "too short to say");
        // Another mic, or none, chosen in the middle of the game.
        e.apply_settings(Settings { mic_device: "yeti".into(), ..e.settings.clone() });
        assert_eq!(heard(&mut e, 0, long_ago), None, "only just chosen");
        e.mic_since = 0;
        assert_eq!(e.mic_in_game(long_ago, now).unwrap().device, "yeti");
        e.settings.record_audio = false;
        assert_eq!(heard(&mut e, 0, long_ago), None);
        e.settings.record_audio = true;
        e.settings.mic_device = "off".into();
        assert_eq!(heard(&mut e, 0, long_ago), None);
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    #[test]
    fn a_game_not_recorded_is_in_play_too() {
        let mut e = engine("in_play");
        let shown = |e: &mut Engine| {
            e.publish_status();
            e.status_out.lock().as_ref().unwrap().in_play
        };
        assert!(!shown(&mut e));
        // Its mode is left out in settings: nothing records.
        e.manager.session = Some(Session::new(clock::now_ms(), "Ranger"));
        assert!(shown(&mut e));
        // The next game's loading screen: recorded, no report yet.
        e.manager.session = None;
        e.shared.want_record.store(true, Ordering::Relaxed);
        assert!(shown(&mut e));
        e.post_match_work();
        assert!(e.post_stop.load(Ordering::Relaxed), "a read went on");
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    /// A setting changed during a game, saved by itself now, leaves what the
    /// detector knows alone, but a new name counts at once.
    #[test]
    fn saving_a_setting_during_a_game_keeps_the_detector() {
        let mut e = engine("detector");
        let row = |t| Observation { video: false, region: "scoreboard".into(), t_ms: t, lines: Vec::new() };
        e.detector.feed(&row(5_000));
        e.manager.session = Some(Session::new(clock::now_ms(), "Ranger"));
        e.apply_settings(Settings { save_stars: false, player_name: "Zed".into(), ..e.settings.clone() });
        assert_eq!(e.detector.seen_by(), (5_000, "Zed"));
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    #[test]
    fn the_benchmark_waits_can_be_stopped_and_keeps_its_result() {
        let mut e = engine("benchmark");
        let at = |e: &mut Engine| {
            e.publish_status();
            let s = e.status_out.lock().clone().unwrap();
            (s.benchmark_waiting, s.overhead_test, s.benchmark)
        };
        assert_eq!(at(&mut e), (false, None, None));
        e.overhead_pending = Some(clock::now_ms());
        assert!(at(&mut e).0);
        e.overhead_stop();
        assert_eq!(at(&mut e), (false, None, None));
        // Running, then stopped: no result, and the parts are back on.
        let now = clock::now_ms();
        e.overhead = Some(crate::overhead::OverheadTest::new(now - 60_000));
        e.overhead_tick(now);
        assert!(e.shared.test_stage.load(Ordering::Relaxed) > 0);
        assert!(e.in_play(), "no waiting game is read, also while it only watches");
        assert!(at(&mut e).1.unwrap().starts_with("Benchmark running, 5:0"));
        e.overhead_stop();
        assert_eq!((at(&mut e), e.shared.test_stage.load(Ordering::Relaxed)), ((false, None, None), 0));
        // Back at the menu before the end: over, with what there is.
        round_begins(&mut e, now);
        e.overhead_start(now);
        e.shared.menu_seen_ms.store(now, Ordering::Relaxed);
        e.drain_pixel();
        assert!(e.overhead.is_none() && e.benchmark.take().is_some());
        // Played to the end: the result is there, also after a restart.
        e.overhead = Some(crate::overhead::OverheadTest::new(now - crate::overhead::OverheadTest::total_ms()));
        e.overhead_tick(now);
        let got = at(&mut e).2;
        assert_eq!(got, Some(crate::overhead::Benchmark { at_ms: now, ..Default::default() }));
        let mut again = Engine::new(e.settings.clone(), Arc::new(|_| {}), Default::default());
        assert_eq!(at(&mut again).2, got);
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    /// The health bar never seen: the sharp pictures are taken while the round's clock
    /// is, and not in a menu, nor where the bar is seen.
    #[test]
    fn a_round_without_its_bar_has_sharp_pictures() {
        let now = clock::now_ms();
        let on = |e: &mut Engine| {
            e.drain_pixel();
            e.shared.round_by_clock.load(Ordering::Relaxed)
        };
        let played = |name: &str, from: i64, to: i64| {
            let mut e = engine(name);
            e.game_running = true;
            (from..=to).step_by(1_000).for_each(|t| e.apply_signal(Signal::InMatch { t: now + t, clock: None }));
            e
        };
        let mut e = played("by_clock", -40_000, 0);
        e.shared.layout.lock().slant = Some(true);
        assert!(on(&mut e) && e.shared.layout.lock().slant.is_none());
        assert!(!e.shared.round_on.load(Ordering::Relaxed), "the text is still read");
        e.hud_seen = true;
        assert!(!on(&mut e));
        e.hud_seen = false;
        assert!(on(&mut e));
        e.shared.menu_seen_ms.store(now, Ordering::Relaxed);
        assert!(!on(&mut e), "a menu");
        let _ = std::fs::remove_dir_all(&e.store.root);
        for (name, from, to) in [("by_clock_new", -5_000, 0), ("by_clock_gone", -90_000, -30_000)] {
            let mut e = played(name, from, to);
            assert!(!on(&mut e), "{name}");
            let _ = std::fs::remove_dir_all(&e.store.root);
        }
        let mut e = engine("by_clock_none");
        assert!(!on(&mut e), "no game");
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    /// One reading a second of the capture's pixel check, as in a round.
    fn seen(e: &mut Engine, from: i64, secs: i64, c: Clues) {
        for i in 0..secs {
            e.shared.hud_tx.try_send((from + i * 1000, c)).unwrap();
            e.drain_pixel();
        }
    }
    const BAR: Clues = Clues { hud: true, summary: false, standout: false, final_tabs: false, cash_panel: false, clock_plate: false };
    const SUMMARY: Clues = Clues { hud: false, summary: true, ..BAR };
    const NOTHING: Clues = Clues { hud: false, ..BAR };

    /// The start of a round, or the practice range, and its end.
    fn round_begins(e: &mut Engine, t: i64) {
        seen(e, t, 15, BAR);
        assert!(e.pixel_watch.in_match());
        e.autosave();
    }
    fn round_ends(e: &mut Engine, t: i64, kind: EndKind) {
        seen(e, t, 3, SUMMARY);
        assert!(!e.pixel_watch.in_match());
        e.apply_signal(Signal::MatchEnd { t: t + 2_000, kind, text: "QUALIFIED".into() });
        e.autosave();
    }
    fn back_to_menu(e: &mut Engine, t: i64) {
        e.shared.menu_seen_ms.store(t, Ordering::Relaxed);
        e.drain_pixel();
        e.finalize(FinalizeReason::BackToMenu);
    }
    /// The rounds of each game kept, oldest first.
    fn kept(e: &Engine) -> Vec<usize> {
        let mut v = e.store.list_sessions();
        v.sort_by_key(|s| s.started_ms);
        v.iter().map(|s| s.matches.len()).collect()
    }
    fn benchmark_engine(name: &str) -> Engine {
        let mut e = engine(name);
        e.game_running = true;
        let audio = AudioRun { stop: Default::default(), threads: Vec::new(), game_pid: 0, with: audio::Wanted { split: false, voice_only: true, game_only: false, mic: None } };
        e.run = Some(CaptureRun { control: None, audio });
        e
    }
    /// (it waits, it waits for another game, it runs)
    fn benchmark_is(e: &mut Engine) -> (bool, bool, bool) {
        e.publish_status();
        let s = e.status_out.lock().clone().unwrap();
        (s.benchmark_waiting, s.benchmark_next, s.overhead_test.is_some())
    }
    const MIN: i64 = 60_000;

    #[test]
    fn a_benchmark_in_the_practice_range_leaves_nothing_and_takes_nothing() {
        let mut e = benchmark_engine("benchmark_range");
        let now = clock::now_ms();
        // A game from before, then the range, with Start pressed in it.
        round_begins(&mut e, now - 60 * MIN);
        round_ends(&mut e, now - 50 * MIN, EndKind::Out);
        back_to_menu(&mut e, now - 49 * MIN);
        round_begins(&mut e, now);
        assert_eq!(kept(&e), [1, 1], "the range looks like a round");
        e.overhead_pending = Some(now);
        e.overhead_tick(now);
        assert_eq!((benchmark_is(&mut e), kept(&e)), ((false, false, true), vec![1]));
        assert!(e.began_with.is_none(), "the next game goes by the settings as they are then");
        // The rest of the time in the range is nothing to keep either.
        e.overhead_tick(now + crate::overhead::OverheadTest::total_ms());
        assert!(e.overhead.is_none() && e.benchmark.is_some());
        seen(&mut e, now + 7 * MIN, 15, BAR);
        e.autosave();
        assert_eq!(kept(&e), [1]);
        back_to_menu(&mut e, now + 8 * MIN);
        round_begins(&mut e, now + 10 * MIN);
        assert_eq!(kept(&e), [1, 1], "the next game");
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    /// It deleted the two rounds before it, and none after it was counted.
    #[test]
    fn a_benchmark_started_in_round_3_waits_for_the_next_game() {
        let mut e = benchmark_engine("benchmark_round_3");
        let now = clock::now_ms();
        round_begins(&mut e, now);
        round_ends(&mut e, now + 10 * MIN, EndKind::Advance);
        round_begins(&mut e, now + 12 * MIN);
        round_ends(&mut e, now + 20 * MIN, EndKind::Advance);
        // Between two rounds as well.
        e.overhead_pending = Some(now + 21 * MIN);
        e.overhead_tick(now + 21 * MIN);
        assert_eq!(benchmark_is(&mut e), (true, true, false));
        round_begins(&mut e, now + 22 * MIN);
        e.overhead_tick(now + 23 * MIN);
        assert_eq!((benchmark_is(&mut e), kept(&e)), ((true, true, false), vec![3]));
        round_ends(&mut e, now + 30 * MIN, EndKind::Victory);
        back_to_menu(&mut e, now + 31 * MIN);
        assert_eq!((benchmark_is(&mut e), kept(&e)), ((true, false, false), vec![3]));
        round_begins(&mut e, now + 32 * MIN);
        e.overhead_tick(now + 33 * MIN);
        assert_eq!((benchmark_is(&mut e), kept(&e)), ((false, false, true), vec![3]));
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    /// The end of a round isn't always read from the screen's text: the report
    /// has it as one with the next.
    #[test]
    fn a_round_whose_end_was_not_read_counts_as_one_before() {
        let mut e = benchmark_engine("benchmark_unread_end");
        let now = clock::now_ms();
        round_begins(&mut e, now);
        seen(&mut e, now + 60_000, 3, SUMMARY);
        round_begins(&mut e, now + 90_000);
        assert_eq!(e.manager.session.as_ref().unwrap().matches.len(), 1);
        e.overhead_pending = Some(now);
        e.overhead_tick(now + 2 * MIN);
        assert_eq!((benchmark_is(&mut e), kept(&e)), ((true, true, false), vec![1]));
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    #[test]
    fn start_and_then_a_tournament_leaves_out_one_round_only() {
        let mut e = benchmark_engine("benchmark_queue");
        let now = clock::now_ms();
        round_begins(&mut e, now - 15 * MIN);
        round_ends(&mut e, now - 6 * MIN, EndKind::Out);
        back_to_menu(&mut e, now - 5 * MIN);
        let before = serde_json::to_string(&e.store.list_sessions()[0]).unwrap();
        e.overhead_pending = Some(now - MIN);
        round_begins(&mut e, now);
        e.overhead_tick(now + MIN);
        assert_eq!((benchmark_is(&mut e), kept(&e)), ((false, false, true), vec![1]));
        // It ends with its round. The results screens after it are nobody's.
        round_ends(&mut e, now + 5 * MIN, EndKind::Advance);
        assert!(e.overhead.is_none() && e.benchmark.is_some());
        e.apply_signal(Signal::InMatch { t: now + 5 * MIN + 10_000, clock: Some(20) });
        e.apply_signal(Signal::FinalStats { t: now + 5 * MIN + 10_000, row: ScoreRow { elims: Some(9), deaths: Some(9), ..Default::default() } });
        assert_eq!(kept(&e), [1]);
        assert_eq!(serde_json::to_string(&e.store.list_sessions()[0]).unwrap(), before, "the game before it");
        // The rounds after it are kept, with their videos.
        e.apply_signal(Signal::RoundBanner { t: now + 7 * MIN, label: "Round 2".into(), number: Some(2) });
        round_begins(&mut e, now + 7 * MIN + 30_000);
        round_ends(&mut e, now + 15 * MIN, EndKind::Advance);
        round_begins(&mut e, now + 17 * MIN);
        round_ends(&mut e, now + 25 * MIN, EndKind::Victory);
        e.unsaved_files = vec![ChunkRef::new("r1.mp4", now, now + 4 * MIN), ChunkRef::new("r2.mp4", now + 8 * MIN, now + 10 * MIN)];
        std::fs::create_dir_all(e.store.chunks_dir()).unwrap();
        ["r1.mp4", "r2.mp4"].iter().for_each(|f| std::fs::write(e.store.chunks_dir().join(f), "x").unwrap());
        e.save_finished();
        back_to_menu(&mut e, now + 26 * MIN);
        assert_eq!(kept(&e), [1, 2]);
        let mut all = e.store.list_sessions();
        all.sort_by_key(|s| s.started_ms);
        let labels: Vec<_> = all[1].matches.iter().map(|m| m.label.as_str()).collect();
        assert_eq!((all[1].tournament, labels), (true, vec!["Knockout Round 2", "Final Round"]), "the app knows one is missing");
        assert_eq!(all[1].chunks.iter().map(|c| c.file.as_str()).collect::<Vec<_>>(), ["r2.mp4"]);
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    #[test]
    fn the_app_or_the_game_closed_in_the_middle_loses_no_other_round() {
        let mut e = benchmark_engine("benchmark_closed");
        let now = clock::now_ms() - 21 * MIN;
        // In round 2 of a game, while the benchmark waits.
        round_begins(&mut e, now);
        round_ends(&mut e, now + 10 * MIN, EndKind::Advance);
        round_begins(&mut e, now + 12 * MIN);
        e.overhead_pending = Some(now + 13 * MIN);
        e.overhead_tick(now + 13 * MIN);
        e.finalize(FinalizeReason::GameClosed);
        assert_eq!(kept(&e), [2]);
        // The app opened again: nothing waits any more.
        let run = e.run.take();
        let mut e = Engine::new(e.settings.clone(), Arc::new(|_| {}), Default::default());
        e.run = run;
        assert_eq!(benchmark_is(&mut e), (false, false, false));
        // THE FINALS closed while it runs.
        e.settings.game_process = "no_such_game.exe".into();
        e.game_running = true;
        round_begins(&mut e, now + 20 * MIN);
        e.overhead_pending = Some(now + 20 * MIN);
        e.overhead_tick(now + 21 * MIN);
        assert_eq!(benchmark_is(&mut e), (false, false, true));
        e.watch_game();
        assert_eq!((benchmark_is(&mut e), kept(&e)), ((false, false, false), vec![2]));
        // Opened again: its menus are no round, the next game is one.
        (e.game_running, e.run) = (true, benchmark_engine("benchmark_closed_run").run);
        seen(&mut e, now + 22 * MIN, 5, NOTHING);
        e.autosave();
        assert_eq!(kept(&e), [2]);
        round_begins(&mut e, now + 25 * MIN);
        assert_eq!(kept(&e), [2, 1]);
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    #[test]
    fn a_forgotten_start_switches_itself_off() {
        let mut e = benchmark_engine("benchmark_forgotten");
        let now = clock::now_ms();
        e.overhead_pending = Some(now);
        e.overhead_tick(now + 29 * MIN);
        assert_eq!(benchmark_is(&mut e), (true, false, false));
        round_begins(&mut e, now + 31 * MIN);
        e.overhead_tick(now + 31 * MIN);
        assert_eq!((benchmark_is(&mut e), kept(&e)), ((false, false, false), vec![1]));
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    #[test]
    fn switching_the_extra_pictures_off_deletes_them() {
        let mut e = engine("extra_pictures");
        let old = e.store.root.with_extension("older");
        let on = Settings { diagnostics: true, older_dirs: vec![old.clone()], ..e.settings.clone() };
        e.apply_settings(on.clone());
        e.diag_new_folder();
        let sig = Signal::Menu { t: 1 };
        e.diag.lock().as_mut().unwrap().log_signal(&sig); // its files are open
        let dirs = [e.store.diagnostics_dir(), Store { root: old.clone() }.diagnostics_dir()];
        std::fs::create_dir_all(dirs[1].join("2026-12-05_20-15-00/frames")).unwrap();
        // Somebody else's, in a folder that happens to have this name too.
        let (theirs, own) = (dirs[1].join("notes.txt"), dirs[1].join("my car/scan.txt"));
        std::fs::create_dir_all(own.parent().unwrap()).unwrap();
        [&theirs, &own].iter().for_each(|f| std::fs::write(f, "x").unwrap());
        std::fs::write(old.join("notes.txt"), "x").unwrap();
        e.apply_settings(Settings { save_stars: false, ..on.clone() });
        assert!(dirs.iter().all(|d| d.is_dir()), "another setting");
        e.apply_settings(Settings { diagnostics: false, ..on });
        assert!(!dirs[0].exists() && !dirs[1].join("2026-12-05_20-15-00").exists());
        assert!(theirs.exists() && own.exists(), "what isn't the app's stays");
        assert!(old.join("notes.txt").exists() && e.store.sessions_dir().is_dir() && e.troubles.is_empty());
        let _ = std::fs::remove_dir_all(&e.store.root);
        let _ = std::fs::remove_dir_all(&old);
    }

    #[test]
    fn a_recordings_folder_chosen_during_a_game_is_used_after_it() {
        let mut e = engine("folder");
        let (old, new) = (e.store.root.clone(), e.store.root.with_extension("new"));
        e.manager.session = Some(Session::new(clock::now_ms(), "Ranger"));
        e.apply_settings(Settings { recordings_dir: new.clone(), ..e.settings.clone() });
        assert_eq!(e.store.root, old);
        // Other settings changed meanwhile: still waiting.
        e.apply_settings(e.settings.clone());
        e.manager.session = None;
        e.change_folder();
        assert_eq!((&e.store.root, e.shared.config.lock().chunks_dir.clone()), (&new, new.join("chunks")));
        let _ = std::fs::remove_dir_all(&old);
        let _ = std::fs::remove_dir_all(&new);
    }

    /// Smaller videos are for games recorded while that is on. Those of an
    /// older folder, or in one that is used from now on, wait for the player's yes.
    #[test]
    fn games_of_another_folder_arent_made_smaller_unasked() {
        let mut e = engine("folder_shrink");
        let (old, new) = (e.store.root.clone(), e.store.root.with_extension("new"));
        let _ = std::fs::remove_dir_all(&new);
        e.settings.save_as = Some(crate::settings::HALF);
        let game = |root: &std::path::Path, i: i64, id: &str, may: bool| {
            let mut s = crate::shrink::tests::read_game(i);
            (s.id, s.may_shrink) = (id.into(), may);
            s.chunks = vec![ChunkRef::new(format!("{id}.mp4"), 0, 60_000)];
            Store::new(root).unwrap().save_session(&s).unwrap();
        };
        // The newest ones stay as recorded.
        for (i, root) in (0..SHARP_GAMES as i64).flat_map(|i| [(i, &old), (i, &new)]) {
            game(root, 10 + i, &format!("newer{i}"), true);
        }
        for (i, (root, id, may)) in [(&old, "old_asked", true), (&old, "old", false), (&new, "new", false), (&new, "new_asked", true)].into_iter().enumerate() {
            game(root, i as i64, id, may);
        }
        e.queue_pending();
        let queued = |e: &Engine| ["old_asked", "old", "new", "new_asked"].into_iter().filter(|id| e.shrink_queue.contains(id)).collect::<Vec<_>>();
        assert_eq!(queued(&e), ["old_asked"]);
        e.apply_settings(Settings { recordings_dir: new.clone(), ..e.settings.clone() });
        e.change_folder();
        assert_eq!((&e.store.root, queued(&e)), (&new, vec!["new_asked"]));
        let _ = (std::fs::remove_dir_all(&old), std::fs::remove_dir_all(&new));
    }

    /// The app was stopped while smaller copies took the originals' places,
    /// and started with another folder since.
    #[test]
    fn originals_come_back_in_an_older_folder_too() {
        let mut e = engine("folder_swap");
        let old = Store::new(&e.store.root.with_extension("swap")).unwrap();
        std::fs::write(old.chunk_path("a.mp4.was"), b"the original").unwrap();
        std::fs::write(old.chunk_path("a.mp4"), b"copy").unwrap();
        std::fs::write(old.root.join("swap.json"), "[]").unwrap();
        e.settings.older_dirs = vec![old.root.clone()];
        e.look_in_folders();
        assert_eq!(std::fs::read(old.chunk_path("a.mp4")).unwrap(), b"the original");
        assert!(!old.root.join("swap.json").exists() && !old.chunk_path("a.mp4.was").exists());
        let _ = std::fs::remove_dir_all(&old.root);
    }

    /// A game to be read, its video missing.
    fn unread(at: i64) -> Session {
        let mut s = Session::new(at, "Ranger");
        (s.ended_ms, s.round_reading_off) = (Some(at + 60_000), true);
        s.chunks.push(ChunkRef::new("gone.mp4", at, at + 60_000));
        s
    }

    fn beside(e: &Engine, name: &str) -> std::path::PathBuf {
        let d = e.store.root.with_extension(name);
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    /// As the settings page picks a folder.
    fn pick(e: &mut Engine, dir: &std::path::Path, agreed: bool) {
        let s = Settings { recordings_dir: dir.into(), ..e.settings.clone() }.after(&e.settings, agreed);
        e.apply_settings(s);
    }

    /// Lets the engine read until nothing waits.
    fn read_all(e: &mut Engine) {
        for _ in 0..600 {
            e.last_post_check = Instant::now() - Duration::from_secs(6);
            e.post_match_work();
            if !e.reading_waits() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("still waiting: {:?}", e.post_queue.ids().collect::<Vec<_>>());
    }

    fn clear(dirs: &[&std::path::Path]) {
        dirs.iter().for_each(|d| drop(std::fs::remove_dir_all(d)));
    }

    /// The videos there were never the limit's to take: only once the player
    /// agrees, however often the app is started or the settings are saved.
    #[test]
    fn a_folder_over_the_limit_when_picked_keeps_its_videos_until_the_player_agrees() {
        let mut e = engine("full_folder");
        e.settings.storage_cap_gb = 0.0005; // half a megabyte
        let full = beside(&e, "full");
        let st = Store::new(&full).unwrap();
        for i in 0..4i64 {
            let at = clock::now_ms() - (10 - i) * 3_600_000;
            let mut s = crate::shrink::tests::read_game(i);
            s.chunks = vec![ChunkRef::new(format!("{i}.mp4"), at, at + 100)];
            std::fs::write(st.chunk_path(&s.chunks[0].file), vec![0u8; 200_000]).unwrap();
            st.save_session(&s).unwrap();
        }
        let gone = || (st.list_sessions().iter().filter(|s| s.footage_deleted).count(), (0..4).filter(|i| !st.chunk_path(&format!("{i}.mp4")).exists()).count());
        // Picked during a game too: the engine moves later, by itself.
        e.manager.session = Some(Session::new(clock::now_ms(), "Ranger"));
        pick(&mut e, &full, false);
        e.manager.session = None;
        e.change_folder();
        e.enforce_retention();
        assert_eq!((&e.store.root, gone()), (&full, (0, 0)));
        // Another setting saved, whatever the page sends along; a restart.
        let s = Settings { save_stars: false, limit_asks: None, ..e.settings.clone() }.after(&e.settings, false);
        e.apply_settings(s);
        assert_eq!(gone(), (0, 0));
        let mut again = Engine::new(e.settings.clone(), Arc::new(|_| {}), Default::default());
        again.enforce_retention();
        assert_eq!(gone(), (0, 0));
        // A game's smaller copies being made beside it take room only for now.
        let asked = e.settings.limit_asks.take();
        e.shrinking = true;
        e.enforce_retention();
        assert_eq!(gone(), (0, 0));
        (e.shrinking, e.settings.limit_asks) = (false, asked);
        // Games wait to be made smaller, and the player goes back to full size:
        // they may no longer fit, so it asks. A smaller choice never does.
        let small = Settings { limit_asks: None, save_as: Some(HALF), ..e.settings.clone() };
        let to = |v| Settings { save_as: Some(v), ..small.clone() }.after(&small, false).limit_asks;
        assert_eq!((to(FULL), to(HALF)), (Some(full.clone()), None));
        assert_eq!(Settings { save_as: Some(HALF), ..small.clone() }.after(&Settings { save_as: Some(FULL), ..small.clone() }, false).limit_asks, None);
        // A limit that holds them all asks nothing, and is the limit from then on.
        let s = Settings { storage_cap_gb: 0.001, ..e.settings.clone() }.after(&e.settings, false);
        assert_eq!(s.limit_asks, None);
        // Yes: the oldest go.
        pick(&mut e, &full, true);
        assert_eq!((e.settings.limit_asks.clone(), gone()), (None, (2, 2)));
        clear(&[&e.store.root, &full, &full.with_extension("")]);
    }

    /// Another folder is used at once, and the games of the old one are still
    /// read, in it, whatever becomes of the app or the PC meanwhile.
    #[test]
    fn the_old_folders_games_are_still_read_where_they_are() {
        let mut e = engine("still_read");
        let (old, new) = (Store::new(&e.store.root).unwrap(), beside(&e, "new"));
        let s = unread(0);
        old.save_session(&s).unwrap();
        e.queue_pending();
        pick(&mut e, &new, false);
        assert_eq!((&e.store.root, e.new_folder.clone(), e.post_queue.contains(&s.id)), (&new, None, true));
        // Closed and started again.
        let mut e = Engine::new(e.settings.clone(), Arc::new(|_| {}), Default::default());
        assert_eq!((&e.store.root, e.post_queue.contains(&s.id)), (&new, true));
        read_all(&mut e);
        assert!(old.load_session(&s.id).unwrap().read_problem.unwrap().contains("gone.mp4"), "it was tried in its own folder");
        assert!(!e.store.session_path(&s.id).exists() && e.elsewhere.is_empty());
        clear(&[&old.root, &new]);
    }

    /// A read that goes on while the folder changes belongs to the old one.
    #[test]
    fn a_read_that_ends_after_the_change_counts_in_its_own_folder() {
        let mut e = engine("mid_read");
        let (old, new) = (Store::new(&e.store.root).unwrap(), beside(&e, "new"));
        old.save_session(&unread(0)).unwrap();
        e.queue_pending();
        let id = e.post_queue.take(false).unwrap();
        e.reading = Some(id.clone());
        e.post_busy.store(true, Ordering::Relaxed);
        pick(&mut e, &new, false);
        assert_eq!((&e.store.root, e.post_queue.contains(&id)), (&new, false), "not a second time");
        e.post_busy.store(false, Ordering::Relaxed);
        e.post_tx.send((id.clone(), PostOutcome::Again)).unwrap();
        e.last_post_check = Instant::now();
        e.post_match_work();
        assert_eq!((e.post_queue.contains(&id), e.store_of(&id).root), (true, old.root.clone()));
        // And back to the old one: its game is one of the folder in use again.
        let back = old.root.clone();
        pick(&mut e, &back, false);
        assert!(e.elsewhere.is_empty() && e.post_queue.contains(&id));
        clear(&[&old.root, &new]);
    }

    /// Every folder ever used stays known, and its unread games are found
    /// whenever its drive is there.
    #[test]
    fn unread_games_are_found_in_every_folder_that_is_there() {
        let mut e = engine("every_folder");
        let (a, b, c, away) = (e.store.root.clone(), beside(&e, "b"), beside(&e, "c"), beside(&e, "away"));
        e.store.save_session(&unread(0)).unwrap();
        // B is picked during a game; the app is closed, and A's drive is gone
        // at the next start.
        e.manager.session = Some(Session::new(clock::now_ms(), "Ranger"));
        pick(&mut e, &b, false);
        let set = e.settings.clone();
        drop(e);
        std::fs::rename(&a, &away).unwrap();
        let mut e = Engine::new(set, Arc::new(|_| {}), Default::default());
        assert_eq!(e.store.root, b);
        e.store.save_session(&unread(100_000)).unwrap();
        e.queue_pending();
        pick(&mut e, &c, false);
        assert_eq!((&e.store.root, &e.settings.older_dirs), (&c, &vec![b.clone(), a.clone()]));
        let ids = |e: &Engine| e.post_queue.ids().cloned().collect::<Vec<_>>();
        assert_eq!(ids(&e), [unread(100_000).id]);
        // A's drive is back.
        std::fs::rename(&away, &a).unwrap();
        e.post_queue.take(false);
        e.last_look = Instant::now() - LOOK_EVERY;
        e.last_post_check = Instant::now() - Duration::from_secs(6);
        e.shared.finishing.store(1, Ordering::Relaxed); // nothing is read yet
        e.post_match_work();
        assert_eq!((ids(&e), e.store_of(&unread(0).id).root), (vec![unread(0).id], a.clone()));
        clear(&[&a, &b, &c]);
    }

    /// A finished game the player asked to have read again: its report counts
    /// meanwhile, the app being closed doesn't make it forget, and one that
    /// can't be read keeps the report it had, with nothing wrong said on it.
    #[test]
    fn a_game_read_again_waits_its_turn_and_loses_nothing() {
        let mut e = engine("read_again");
        let old = Store::new(&beside(&e, "old")).unwrap();
        let read = |at: i64| {
            let mut s = Session { read_again: true, ..unread(at) };
            (s.rounds, s.totals.elims) = (crate::postmatch::ROUNDS_VERSION, 7);
            s
        };
        let (here, there) = (read(100_000), read(300_000));
        e.store.save_session(&here).unwrap();
        old.save_session(&there).unwrap();
        let (tx, rx) = unbounded();
        tx.send(Command::ReadAgain(here.id.clone(), e.store.root.clone())).unwrap();
        tx.send(Command::ReadAgain(there.id.clone(), old.root.clone())).unwrap();
        tx.send(Command::Shutdown).unwrap();
        e.post_queue.finished("first");
        e.hurry.store(true, Ordering::Relaxed);
        e.run(rx);
        let ids = |e: &Engine| e.post_queue.ids().cloned().collect::<Vec<_>>();
        assert!(ids(&e).contains(&there.id) && e.store_of(&there.id).root == old.root, "{:?}", ids(&e));
        let set = Settings { older_dirs: vec![old.root.clone()], ..e.settings.clone() };
        drop(e);
        // The next start.
        let mut e = Engine::new(set, Arc::new(|_| {}), Default::default());
        assert_eq!((ids(&e), e.store_of(&there.id).root), (vec![here.id.clone(), there.id.clone()], old.root.clone()));
        assert_eq!(e.store.summaries().iter().map(|s| (s.reading, s.reading_again, s.totals.elims)).collect::<Vec<_>>(), [(false, true, 7)]);
        read_all(&mut e);
        for (st, was) in [(&e.store, &here), (&old, &there)] {
            let now = st.load_session(&was.id).unwrap();
            assert_eq!((now.read_again, &now.read_problem, now.totals.elims), (false, &None, 7));
        }
        assert_eq!(e.troubles, [Trouble::ReadAgain]);
        // Until it's asked for once more.
        let (tx, rx) = unbounded();
        tx.send(Command::ReadAgain(here.id.clone(), e.store.root.clone())).unwrap();
        tx.send(Command::Shutdown).unwrap();
        e.hurry.store(true, Ordering::Relaxed);
        e.run(rx);
        assert_eq!(e.troubles, []);
        clear(&[&e.store.root, &old.root]);
    }

    /// The PC slept and its drive was slow to come back: not the game's fault.
    #[test]
    fn a_game_whose_drive_is_gone_is_never_called_unreadable() {
        let mut e = engine("drive_gone");
        let (root, away) = (e.store.root.clone(), beside(&e, "away"));
        let id = unread(0).id;
        e.store.save_session(&unread(0)).unwrap();
        e.queue_pending();
        std::fs::rename(&root, &away).unwrap();
        for _ in 0..crate::readqueue::MAX_FAILS + 1 {
            e.post_queue.take(false);
            e.post_tx.send((id.clone(), PostOutcome::Failed("no drive".into()))).unwrap();
            e.last_post_check = Instant::now();
            e.post_match_work();
        }
        assert!(!e.post_queue.contains(&id));
        std::fs::rename(&away, &root).unwrap();
        e.look_in_folders();
        assert!(e.post_queue.contains(&id));
        assert_eq!(e.store.load_session(&id).unwrap().read_problem, None);
        assert!(!e.post_queue.failed(&id), "none of that counted as a try");
        clear(&[&root]);
    }

    /// The old folder's list is looked over before it is left, not the new one's.
    #[test]
    fn what_is_left_to_tidy_stays_with_its_folder() {
        let mut e = engine("tidy_first");
        let (old, new) = (Store::new(&e.store.root).unwrap(), beside(&e, "new"));
        // No game at all: nothing was seen in it, and it has no footage.
        let mut s = Session::new(0, "Ranger");
        s.ended_ms = Some(5_000);
        old.save_session(&s).unwrap();
        e.tidy_due = true;
        pick(&mut e, &new, false);
        assert_eq!((&e.store.root, e.tidy_due, old.session_path(&s.id).exists()), (&new, false, false));
        clear(&[&old.root, &new]);
    }

    /// The last game's results screens may still be opened in the menus.
    #[test]
    fn another_folder_waits_for_the_game_to_be_closed_but_not_for_a_missing_drive() {
        let mut e = engine("folder_waits");
        let (old, new) = (e.store.root.clone(), beside(&e, "new"));
        e.game_running = true;
        e.recent_saved.push_back(("last".into(), clock::now_ms()));
        pick(&mut e, &new, false);
        e.publish_status();
        let st = e.status_out.lock().clone().unwrap();
        assert_eq!((&st.folder, st.folder_waits, st.folder_missing), (&old, true, None));
        std::fs::remove_dir_all(&old).unwrap();
        e.change_folder();
        assert_eq!((&e.store.root, old.exists()), (&new, false));

        let back = beside(&e, "third");
        pick(&mut e, &back, false);
        e.recent_saved.push_back(("last".into(), clock::now_ms()));
        pick(&mut e, &new, false);
        assert_eq!(e.store.root, back);
        e.game_running = false;
        e.change_folder();
        assert_eq!(e.store.root, new);
        clear(&[&old, &new, &back]);
    }

    #[test]
    fn the_page_is_told_that_the_recordings_folder_is_missing() {
        let mut e = engine("missing");
        let shown = |e: &mut Engine| {
            e.publish_status();
            e.status_out.lock().as_ref().unwrap().folder_missing.clone()
        };
        let used = e.store.root.clone();
        assert_eq!(shown(&mut e), None);
        // Under a file instead of a folder: it can't be made, as on a drive
        // that isn't there.
        let drive = used.with_extension("drive");
        std::fs::write(&drive, b"").unwrap();
        let chosen = drive.join("Finals Tracker");
        e.manager.session = Some(Session::new(clock::now_ms(), "Ranger"));
        e.apply_settings(Settings { recordings_dir: chosen.clone(), ..e.settings.clone() });
        assert_eq!(shown(&mut e), None, "not tried yet");
        e.manager.session = None;
        e.change_folder();
        assert_eq!(shown(&mut e), Some((chosen.clone(), used.clone())));
        // The drive is back, and the settings saved again.
        std::fs::remove_file(&drive).unwrap();
        e.apply_settings(e.settings.clone());
        assert_eq!((shown(&mut e), &e.store.root), (None, &chosen));
        let _ = std::fs::remove_dir_all(&used);
        let _ = std::fs::remove_dir_all(&drive);
    }

    #[test]
    fn a_file_written_late_while_leaving_still_joins_its_game() {
        let mut e = engine("late_file");
        let now = clock::now_ms();
        let mut s = Session::new(now - 300_000, "Ranger");
        s.ended_ms = Some(now);
        e.store.save_session(&s).unwrap();
        e.recent_saved.push_back((s.id.clone(), now));
        e.hurry.store(true, Ordering::Relaxed);
        let late = ChunkRef::new("late.mp4", now - 60_000, now);
        std::fs::write(e.store.chunk_path(&late.file), b"x").unwrap();
        e.shared.events.send(CaptureEvent::ChunkFinished(late)).unwrap();
        e.finish_post_work_before_leaving();
        assert_eq!(e.store.load_session(&s.id).unwrap().chunks.len(), 1);
        assert_eq!(e.store.load_chunks().len(), 1);
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    /// Files (name, start, end) the recorder has just finished.
    fn finished(e: &Engine, files: &[(&str, i64, i64)]) {
        for &(name, start_ms, end_ms) in files {
            std::fs::write(e.store.chunk_path(name), b"x").unwrap();
            e.shared.events.send(CaptureEvent::ChunkFinished(ChunkRef::new(name, start_ms, end_ms))).unwrap();
        }
    }

    /// Each was said until the app was closed, in the words of the log.
    #[test]
    fn a_warning_goes_once_what_it_says_is_over() {
        let mut e = engine("warnings");
        let says = |e: &mut Engine| {
            e.publish_status();
            e.status_out.lock().as_ref().unwrap().errors.clone()
        };
        let now = clock::now_ms();
        // The other engine takes over: `engine_note` says it, nothing is lost.
        crate::capture::disable_hw(&e.shared, "0x8876017C");
        e.drain_capture_events();
        assert!(says(&mut e).is_empty());
        // The recorder failed: until a file begun after it is there.
        for why in ["could not start encoder: 0x80070005", "send frame: 0x887A0005"] {
            e.shared.events.send(CaptureEvent::Error(why.into())).unwrap();
        }
        finished(&e, &[("before.mp4", now - 60_000, now)]);
        e.drain_capture_events();
        assert_eq!(says(&mut e), [Trouble::Recording.words()], "once, and in plain words");
        finished(&e, &[("after.mp4", now + 60_000, now + 120_000)]);
        e.drain_capture_events();
        assert!(says(&mut e).is_empty());
        // The list of footage can't be written: until it is.
        let (index, away) = (e.store.chunks_dir().join("index.json"), e.store.root.join("away"));
        std::fs::rename(&index, &away).unwrap();
        std::fs::create_dir(&index).unwrap();
        e.unsaved_files.push(ChunkRef::new("before.mp4", now - 60_000, now));
        e.save_finished();
        assert_eq!(says(&mut e), [Trouble::Saving.words()]);
        std::fs::remove_dir(&index).unwrap();
        std::fs::rename(&away, &index).unwrap();
        e.save_finished();
        assert!(says(&mut e).is_empty());
        clear(&[&e.store.root]);
    }

    /// The page said "Starting capture", or that recording starts with a match,
    /// while the game was on and nothing was recorded.
    #[test]
    fn a_game_that_is_not_recorded_is_said_as_long_as_it_is_so() {
        let mut e = engine("not_recorded");
        let says = |e: &mut Engine| {
            e.publish_status();
            e.status_out.lock().as_ref().unwrap().not_recorded
        };
        assert_eq!(says(&mut e), None);
        e.trouble(Trouble::Capture, "no");
        assert_eq!(says(&mut e), Some(Trouble::Capture.words()));
        e.over(Trouble::Capture);
        // A file couldn't be begun. In the menus after it nothing is to be recorded.
        e.trouble(Trouble::Recording, "no");
        assert_eq!(says(&mut e), None);
        e.shared.want_record.store(true, Ordering::Relaxed);
        assert!(says(&mut e).unwrap().starts_with("This game isn't being recorded"));
        e.shared.recording.store(true, Ordering::Relaxed);
        assert_eq!(says(&mut e), None, "it goes on");
        clear(&[&e.store.root]);
    }

    /// It was said until the next start, and could only be removed by hand.
    #[test]
    fn a_damaged_report_is_said_until_it_is_removed() {
        let mut e = engine("damaged");
        let id = unread(0).id;
        std::fs::write(e.store.session_path(&id), "{ cut").unwrap();
        e = Engine::new(e.settings.clone(), Arc::new(|_| {}), Default::default());
        e.publish_status();
        let st = e.status_out.lock().clone().unwrap();
        assert!(st.errors.len() == 1 && st.errors[0].contains(&id), "{:?}", st.errors);
        assert_eq!(st.damaged, [id.clone()]);
        e.store.remove_damaged(&id).unwrap();
        e.enforce_retention();
        e.publish_status();
        let st = e.status_out.lock().clone().unwrap();
        assert!(st.errors.is_empty() && st.damaged.is_empty(), "{:?}", st.errors);
        clear(&[&e.store.root]);
    }

    #[test]
    fn the_status_says_which_game_is_read_next() {
        let mut e = engine("order");
        ["a", "b", "c"].iter().for_each(|id| e.post_queue.finished(id));
        e.post_queue.read_now("c", false);
        e.publish_status();
        let st = e.status_out.lock().clone().unwrap();
        assert_eq!((st.to_read, st.read_now), (["c", "a", "b"].map(String::from).to_vec(), vec![]));
        e.post_queue.read_now("b", true);
        e.publish_status();
        assert_eq!(e.status_out.lock().as_ref().unwrap().read_now, ["b"]);
        clear(&[&e.store.root]);
    }

    /// "Read now" with THE FINALS open: that game and no other, and never one
    /// whose own last file is still being written.
    #[test]
    fn beside_a_game_only_the_one_allowed_is_read() {
        let mut e = engine("read_now");
        let ago = |min: i64| clock::now_ms() - min * 60_000;
        let save = |e: &mut Engine, began: i64, video_to: i64| {
            let mut s = Session::new(began, "Ranger");
            s.ended_ms = Some(began + 9 * 60_000);
            s.round_reading_off = true;
            let file = format!("{began}.mp4");
            s.chunks.push(ChunkRef::new(&file, began, video_to));
            std::fs::write(e.store.chunk_path(&file), "x").unwrap();
            e.store.save_session(&s).unwrap();
            e.post_queue.finished(&s.id);
            s.id
        };
        let (at, late) = (ago(40), ago(24));
        let other = save(&mut e, ago(60), ago(50));
        let asked = save(&mut e, at, at + 10 * 60_000);
        let cut = save(&mut e, late, late + 8 * 60_000);
        // A game is on, and its file is open.
        e.manager.session = Some(Session::new(ago(1), "Ranger"));
        e.shared.recording.store(true, Ordering::Relaxed);
        // The one it starts to read.
        let look = |e: &mut Engine| {
            check_now(e);
            let now = e.reading.clone();
            while e.post_busy.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(5));
            }
            e.last_post_check = Instant::now();
            e.post_match_work();
            now
        };
        assert_eq!(look(&mut e), None, "without the click nothing changes");
        e.post_queue.read_now(&asked, false);
        assert_eq!(look(&mut e), None, "first in line isn't enough");
        // Its last minute is in the file that is still open, though it ended
        // a quarter of an hour ago.
        e.post_queue.read_now(&cut, true);
        assert_eq!(look(&mut e), None);
        e.writing_since = Some(Instant::now() - Duration::from_millis(crate::lifecycle::CHUNK_WAIT_MS));
        assert_eq!(look(&mut e), None, "read without its last file");
        assert!(e.post_queue.even_in_game(&cut), "it's still allowed");
        e.post_queue.over(&cut);
        // Allowed, and all of it is there: at once.
        e.writing_since = None;
        e.post_queue.read_now(&asked, true);
        assert_eq!(look(&mut e).as_ref(), Some(&asked));
        assert!(!e.post_queue.even_in_game(&asked));
        assert_eq!(look(&mut e), None, "the normal waiting is back");
        // One that is being read goes on, and any other stops for a game.
        for (allowed, stops) in [(true, false), (false, true)] {
            e.post_queue.read_now(&other, allowed);
            e.reading = Some(other.clone());
            e.last_post_check = Instant::now();
            e.post_match_work();
            assert_eq!(e.post_stop.load(Ordering::Relaxed), stops);
            e.post_queue.over(&other);
        }
        e.reading = None;
        clear(&[&e.store.root]);
    }

    fn check_now(e: &mut Engine) {
        e.last_post_check = Instant::now() - Duration::from_secs(6);
        e.post_match_work();
    }

    /// Every report is read for it, so not beside a game.
    #[test]
    fn what_no_game_needs_goes_once_the_game_is_over() {
        let mut e = engine("clean_up");
        let now = clock::now_ms();
        e.game_running = true;
        (0..10).for_each(|i| e.apply_signal(Signal::InMatch { t: now - 60_000 + i * 1_000, clock: None }));
        finished(&e, &[("menus.mp4", now - 3_600_000, now - 3_500_000), ("game.mp4", now - 60_000, now)]);
        e.drain_capture_events();
        let there = |e: &Engine, f: &str| e.store.chunk_path(f).exists();
        assert!(there(&e, "menus.mp4") && e.clean_up_due);
        e.finalize(FinalizeReason::BackToMenu);
        e.drain_capture_events();
        assert!(!there(&e, "menus.mp4") && there(&e, "game.mp4") && !e.clean_up_due);
        // Sooner where it can't wait.
        let gb = 1_000_000_000;
        assert!(!room_needed(Some(50 * gb), 104 * gb, 100 * gb, 5 * gb) && !room_needed(None, 0, 0, gb));
        assert!(room_needed(Some(50 * gb), 106 * gb, 100 * gb, 5 * gb), "a game that never ends");
        assert!(room_needed(Some(4 * gb), 10 * gb, 100 * gb, 5 * gb), "the drive runs low");
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    /// The drive with the videos is unplugged in the middle of a game: it goes
    /// on in the spare folder, and what was recorded before is read once the
    /// drive is back.
    #[test]
    fn a_drive_that_goes_in_a_game_loses_only_what_was_open() {
        let mut e = engine("unplugged");
        let (home, spare, away) = (e.store.root.clone(), beside(&e, "spare"), beside(&e, "away"));
        e.spare = Some(spare.clone());
        let t = clock::now_ms();
        e.game_running = true;
        (0..10).for_each(|i| e.apply_signal(Signal::InMatch { t: t - 600_000 + i * 1_000, clock: None }));
        finished(&e, &[("first.mp4", t - 600_000, t - 480_000)]);
        e.drain_capture_events();
        e.autosave();
        let first = e.manager.session.as_ref().unwrap().id.clone();
        let gone = |e: &mut Engine| {
            e.shared.events.send(CaptureEvent::FolderGone).unwrap();
            e.drain_capture_events();
        };
        // The folder alone was removed: made again.
        std::fs::remove_dir_all(e.store.chunks_dir()).unwrap();
        gone(&mut e);
        assert!(e.store.root == home && e.store.chunks_dir().is_dir() && e.folder_missing().is_none());
        std::fs::write(e.store.chunk_path("first.mp4"), b"x").unwrap();
        // Nothing can be made where the drive was.
        std::fs::rename(&home, &away).unwrap();
        std::fs::write(&home, b"").unwrap();
        // Its last file is still being closed.
        e.shared.finishing.store(1, Ordering::Relaxed);
        gone(&mut e);
        assert_eq!(e.store.root, home);
        e.shared.finishing.store(0, Ordering::Relaxed);
        gone(&mut e);
        assert_eq!((&e.store.root, e.shared.config.lock().chunks_dir.clone()), (&spare, e.store.chunks_dir()));
        assert_eq!(e.folder_missing(), Some((home.clone(), spare.clone())), "the player is told");
        let second = e.manager.session.as_ref().unwrap().id.clone();
        assert_ne!(first, second, "one game's report would hide the other's");
        (0..48).for_each(|i| e.apply_signal(Signal::InMatch { t: t - 480_000 + i * 10_000, clock: None }));
        finished(&e, &[("second.mp4", t - 120_000, t)]);
        e.drain_capture_events();
        e.finalize(FinalizeReason::BackToMenu);
        let files = |st: &Store, id: &str| st.load_session(id).unwrap().chunks.into_iter().map(|c| c.file).collect::<Vec<_>>();
        assert_eq!(files(&e.store, &second), ["second.mp4"]);
        // Plugged in again.
        std::fs::remove_file(&home).unwrap();
        std::fs::rename(&away, &home).unwrap();
        e.look_in_folders();
        assert_eq!(files(&Store { root: home.clone() }, &first), ["first.mp4"]);
        assert!([&first, &second].iter().all(|id| e.post_queue.contains(id)) && e.store_of(&first).root == home);
        clear(&[&home, &spare, &away]);
    }

    /// Which games are recorded was chosen in the middle of one: it stays, and
    /// the next goes by the new choice.
    #[test]
    fn another_choice_of_games_begins_with_the_next_one() {
        let mut e = engine("modes");
        let play = |e: &mut Engine| {
            e.manager.session = Some(Session { mode: Some("Quick Cash".into()), ..Session::new(clock::now_ms() - 60_000, "Ranger") });
        };
        let only = |e: &mut Engine, record_filter| e.apply_settings(Settings { record_filter, ..e.settings.clone() });
        use crate::settings::RecordFilter::{All, Ranked};
        play(&mut e);
        only(&mut e, Ranked);
        only(&mut e, Ranked);
        assert_eq!(e.skipped_mode(), None);
        let id = e.manager.session.as_ref().unwrap().id.clone();
        e.finalize(FinalizeReason::BackToMenu);
        assert!(e.store.session_path(&id).exists(), "no report");
        std::fs::remove_file(e.store.session_path(&id)).unwrap();
        play(&mut e);
        assert!(e.skipped_mode().is_some());
        only(&mut e, All);
        assert!(e.skipped_mode().is_some(), "its start is missing");
        e.finalize(FinalizeReason::BackToMenu);
        play(&mut e);
        assert_eq!(e.skipped_mode(), None);
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    /// Another size picked, or none, while a game is being made smaller: what is
    /// under way stops. A game is left alone only when it went wrong.
    #[test]
    fn another_size_stops_the_one_being_made() {
        let mut e = engine("other_size");
        e.apply_settings(Settings { save_as: Some(HALF), ..e.settings.clone() });
        (e.shrinking, e.shrink_to) = (true, e.settings.save_target().map(|to| (to, e.settings.sharp())));
        let stops = |e: &mut Engine| {
            e.post_match_work();
            e.shrink_stop.load(Ordering::Relaxed)
        };
        assert!(!stops(&mut e));
        e.apply_settings(Settings { save_as: Some(FULL), ..e.settings.clone() });
        assert!(e.shrink_stop.load(Ordering::Relaxed), "at once");
        assert!(stops(&mut e));
        e.apply_settings(Settings { save_as: Some(HALF), ..e.settings.clone() });
        assert!(!stops(&mut e));
        for (id, left) in [("done", Left::Nothing), ("bad", Left::Failed)] {
            e.post_tx.send((id.into(), PostOutcome::Shrunk(crate::shrink::Outcome { changed: false, left }))).unwrap();
        }
        e.post_match_work();
        assert!(!e.shrinking && e.shrink_left.iter().eq(["bad"]));
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    #[test]
    fn a_file_that_ends_long_after_its_game_is_still_read_with_it() {
        let mut e = engine("minimised");
        let now = clock::now_ms();
        let ago = |min: i64| now - min * 60_000;
        let mut s = Session::new(ago(30), "Ranger");
        s.ended_ms = Some(ago(20));
        s.round_reading_off = true;
        s.chunks.push(ChunkRef::new("a.mp4", ago(30), ago(21)));
        e.store.save_session(&s).unwrap();
        finished(&e, &[("a.mp4", ago(30), ago(21))]);
        e.drain_capture_events();
        e.recent_saved.push_back((s.id.clone(), ago(20)));
        e.post_queue.finished(&s.id);
        // Minimised on the results screens: its last file is still open.
        e.shared.recording.store(true, Ordering::Relaxed);
        check_now(&mut e);
        // A frame at last: the file ends, and is being written.
        e.shared.finishing.store(1, Ordering::Relaxed);
        e.shared.recording.store(false, Ordering::Relaxed);
        check_now(&mut e);
        assert!(e.post_queue.contains(&s.id), "read without its last file");
        finished(&e, &[("b.mp4", ago(21), ago(18))]);
        e.shared.finishing.store(0, Ordering::Relaxed);
        check_now(&mut e);
        assert!(!e.post_queue.contains(&s.id), "not read");
        assert!(e.store.chunk_path("b.mp4").exists(), "thrown away");
        assert_eq!(e.store.load_session(&s.id).unwrap().chunks.len(), 2);
        assert!(e.recent_saved.is_empty());
        while e.post_busy.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    /// The review of 2026-12-22: a game left early, its last file still being
    /// written, was set aside unread. Now its files come first, then its read.
    #[test]
    fn a_short_game_is_not_judged_before_its_files_are_in() {
        let mut e = engine("short_game");
        let now = clock::now_ms();
        let short = |e: &mut Engine, from: i64| {
            e.game_running = true;
            (0..40).for_each(|i| e.apply_signal(Signal::InMatch { t: from + i * 1_000, clock: None }));
            e.hud_seen = true;
            let id = e.manager.session.as_ref().unwrap().id.clone();
            e.finalize(FinalizeReason::UserRequested);
            e.set_stills(None);
            id
        };
        let id = short(&mut e, now - 45_000);
        let there = |e: &Engine, id: &str| e.store.session_path(id).exists();
        e.shared.finishing.store(1, Ordering::Relaxed);
        check_now(&mut e);
        assert!(there(&e, &id), "its file is still being written");
        finished(&e, &[("short.mp4", now - 60_000, now)]);
        e.shared.finishing.store(0, Ordering::Relaxed);
        check_now(&mut e);
        assert!(there(&e, &id), "its recording isn't read yet");
        while e.post_busy.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(10));
        }
        while e.post_rx.try_recv().is_ok() {}
        // Read, and nothing of a match in it: gone, from the queue too.
        e.store.edit(&id, |s| Ok(s.rounds = 2)).unwrap();
        e.post_queue.finished(&id);
        e.post_tx.send((id.clone(), PostOutcome::Updated)).unwrap();
        check_now(&mut e);
        assert!(!there(&e, &id) && !e.post_queue.contains(&id) && !e.shrink_queue.contains(&id));
        assert!(e.store.root.join("backups").join("echoes").join(format!("{id}.json")).exists());
        // One nothing was recorded of has nothing to wait for.
        e.store.prune_unreferenced(now + 86_400_000, None, 0).unwrap();
        let id = short(&mut e, now);
        check_now(&mut e);
        assert!(!there(&e, &id));
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    /// A game as it normally goes. Its files and its report are what they
    /// were before late files were waited for (this test passed then too).
    #[test]
    fn a_normal_game_keeps_the_same_files_and_report() {
        let mut e = engine("normal");
        let now = clock::now_ms();
        let t = |s: i64| now - 600_000 + s * 1_000;
        for s in 60..=300 {
            e.manager.on_signal(&Signal::InMatch { t: t(s), clock: None });
        }
        let id = e.manager.session.as_ref().unwrap().id.clone();
        // From before the game (the menus), then its own.
        finished(&e, &[("menu.mp4", t(-300), t(-180)), ("1.mp4", t(0), t(120)), ("2.mp4", t(120), t(240))]);
        e.drain_capture_events();
        e.autosave();
        e.finalize(FinalizeReason::UserRequested);
        check_now(&mut e);
        finished(&e, &[("3.mp4", t(240), t(360))]);
        e.drain_capture_events();
        check_now(&mut e);
        let s = e.store.load_session(&id).unwrap();
        let files: Vec<_> = s.chunks.iter().map(|c| (c.file.as_str(), c.start_ms, c.end_ms)).collect();
        assert_eq!(files, [("1.mp4", t(0), t(120)), ("2.mp4", t(120), t(240)), ("3.mp4", t(240), t(360))]);
        assert!(!e.store.chunk_path("menu.mp4").exists() && e.store.load_chunks().len() == 3);
        assert_eq!((s.matches.len(), s.matches[0].started_ms, s.read_problem), (1, t(55), None));
        while e.post_busy.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    /// Another program holds the list of files, then the report, for longer
    /// than a save waits.
    #[test]
    fn what_could_not_be_saved_is_saved_later() {
        use std::os::windows::fs::OpenOptionsExt;
        let hold = |p: &std::path::Path| std::fs::OpenOptions::new().read(true).share_mode(1).open(p).unwrap();
        let mut e = engine("unsaved");
        let now = clock::now_ms();
        for s in 0..=60 {
            e.manager.on_signal(&Signal::InMatch { t: now - 200_000 + s * 1_000, clock: None });
        }
        let id = e.manager.session.as_ref().unwrap().id.clone();
        finished(&e, &[("a.mp4", now - 200_000, now - 80_000)]);
        e.drain_capture_events();
        e.autosave();

        let held = hold(&e.store.session_path(&id));
        e.finalize(FinalizeReason::UserRequested);
        assert!(e.store.load_session(&id).unwrap().ended_ms.is_none(), "it could be saved");
        drop(held);
        // Looked at meanwhile: with no end, there was nothing to read.
        e.post_queue.remove(&id);
        let held = hold(&e.store.chunks_dir().join("index.json"));
        finished(&e, &[("b.mp4", now - 80_000, now)]);
        e.drain_capture_events();
        assert_eq!(e.store.load_chunks().len(), 1, "it could be saved");
        drop(held);

        e.attach_recent_chunks();
        let s = e.store.load_session(&id).unwrap();
        assert!(s.ended_ms.is_some());
        assert_eq!(s.chunks.iter().map(|c| c.file.as_str()).collect::<Vec<_>>(), ["a.mp4", "b.mp4"]);
        assert!(e.post_queue.contains(&id) && crate::postmatch::pending(&s));
        assert!(e.unsaved_files.is_empty() && e.unsaved_reports.is_empty());
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    #[test]
    fn a_game_cut_off_by_a_crash_is_read_at_the_next_start() {
        let dir = std::env::temp_dir().join(format!("finals_engine_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let st = Store::new(&dir).unwrap();
        let now = clock::now_ms();
        let game = |ago_min: i64, ended: bool| {
            let t = now - ago_min * 60_000;
            let mut m = SessionManager::new("Ranger");
            for s in 0..=60 {
                m.on_signal(&Signal::InMatch { t: t + s * 1_000, clock: None });
            }
            let mut s: Session = m.session.take().unwrap();
            s.round_reading_off = ended;
            s.ended_ms = ended.then_some(t + 300_000);
            s.chunks.push(ChunkRef::new(format!("{ago_min}.mp4"), t, t + 300_000));
            std::fs::write(st.chunk_path(&s.chunks[0].file), b"x").unwrap();
            st.save_session(&s).unwrap();
            s.id
        };
        // The app went down in the middle of the older game.
        let (cut, whole) = (game(60, false), game(30, true));
        let e = Engine::new(Settings { recordings_dir: dir.clone(), ..Default::default() }, Arc::new(|_| {}), Default::default());
        assert_eq!(e.post_queue.ids().collect::<Vec<_>>(), [&cut, &whole]);
        // As long as its footage, so all of that is read.
        let s = st.load_session(&cut).unwrap();
        assert_eq!((s.ended_ms, s.matches[0].ended_ms), (Some(s.chunks[0].end_ms), Some(s.chunks[0].end_ms)));
        drop(e);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The small pictures for the timeline: after every read, before files are
    /// made smaller, never while the game's program runs, also with "smaller"
    /// switched off, and the game open in the window first.
    #[test]
    fn small_pictures_are_made_only_when_nothing_else_is_to_be_done() {
        let mut e = engine("drag_last");
        e.settings.save_as = Some(FULL);
        let tick = |e: &mut Engine| {
            e.last_post_check = Instant::now() - Duration::from_secs(6);
            e.post_match_work();
            let until = Instant::now() + Duration::from_secs(5);
            while e.post_busy.load(Ordering::Relaxed) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let waiting = |e: &Engine| e.drag_queue.ids().cloned().collect::<Vec<_>>();
        for id in ["old", "open", "new"] {
            e.drag_queue.finished(id);
        }
        *e.uses.open.lock() = Some("open".into());
        e.post_queue.finished("unread");
        tick(&mut e);
        assert!(waiting(&e).len() >= 3 && !e.post_queue.contains("unread"), "the read is first");
        e.game_running = true;
        tick(&mut e);
        assert!(waiting(&e).len() >= 3 && e.drag_stop.load(Ordering::Relaxed), "not beside the game");
        // It was read, and so waits as well.
        e.drag_queue.remove("unread");
        e.game_running = false;
        tick(&mut e);
        assert_eq!(waiting(&e), ["old", "new"], "the open one first");
        tick(&mut e);
        assert_eq!(waiting(&e), ["old"], "then the newest");
        // One stopped halfway waits again; one whose report is gone doesn't.
        e.post_tx.send(("half".into(), PostOutcome::Drawn(None))).unwrap();
        e.game_running = true;
        tick(&mut e);
        assert_eq!(waiting(&e), ["old", "half"]);
        assert!(!e.shrinking);
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    /// Making files smaller comes after every read, never while the game's
    /// program runs, and leaving doesn't wait for it.
    #[test]
    fn files_are_made_smaller_only_when_nothing_else_is_to_be_done() {
        let mut e = engine("shrink_last");
        e.settings.save_as = Some(HALF);
        let tick = |e: &mut Engine| {
            e.last_post_check = Instant::now() - Duration::from_secs(6);
            e.post_match_work();
            let until = Instant::now() + Duration::from_secs(5);
            while e.post_busy.load(Ordering::Relaxed) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        e.shrink_queue.finished("done");
        e.post_queue.finished("unread");
        tick(&mut e);
        assert!(e.shrink_queue.contains("done") && !e.post_queue.contains("unread"), "the read is first");
        e.game_running = true;
        tick(&mut e);
        assert!(e.shrink_queue.contains("done") && e.shrink_stop.load(Ordering::Relaxed), "not beside the game");
        e.game_running = false;
        e.settings.save_as = Some(FULL);
        tick(&mut e);
        assert!(e.shrink_queue.contains("done"), "switched off");
        e.settings.save_as = Some(HALF);
        *e.uses.open.lock() = Some("done".into());
        tick(&mut e);
        assert!(e.shrink_queue.contains("done"), "its report is open");
        *e.uses.open.lock() = None;
        // One is being worked on and doesn't answer. Closing isn't counted against it.
        (e.shrinking, e.leaving) = (true, false);
        let to = e.settings.save_target().unwrap();
        (e.smaller_now, e.shrink_to) = (Some("done".into()), Some((to, e.settings.sharp())));
        let tries = e.store.root.join("shrink_tries.json");
        crate::shrink::tests::tried(&e.store, "done", &to);
        assert!(tries.exists());
        e.post_busy.store(true, Ordering::Relaxed);
        let t = Instant::now();
        e.finish_post_work_before_leaving();
        assert!(t.elapsed() < Duration::from_secs(1) && e.shrink_queue.contains("done"), "leaving waited");
        assert!(e.shrink_stop.load(Ordering::Relaxed) && !tries.exists());
        e.post_busy.store(false, Ordering::Relaxed);
        (e.shrinking, e.leaving, e.smaller_now) = (false, false, None);
        tick(&mut e);
        assert!(!e.shrink_queue.contains("done") && !e.shrink_stop.load(Ordering::Relaxed));
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    /// The whole engine on COPIES of read games, with a stand-in for the game
    /// (never THE FINALS itself) started and closed again partway:
    /// `SHRINK_ROOT=<recordings copy> SHRINK_STANDIN=<some other exe that runs on>
    /// cargo test --lib -- --ignored a_game_starting --nocapture`.
    #[test]
    #[ignore]
    fn a_game_starting_stops_it_and_it_goes_on_after() {
        crate::logging::init(None);
        let (root, exe) = (std::env::var("SHRINK_ROOT").unwrap(), std::env::var("SHRINK_STANDIN").unwrap());
        let name = std::path::Path::new(&exe).file_name().unwrap().to_string_lossy().into_owned();
        assert!(!name.to_lowercase().starts_with("discovery"));
        let settings = Settings { recordings_dir: root.into(), game_process: name, storage_cap_gb: 10_000.0, save_as: Some(HALF), ..Default::default() };
        let st = Store::new(&settings.recordings_dir).unwrap();
        let done = || st.list_sessions().iter().flat_map(|s| &s.chunks).filter(|c| c.shrunk.is_some()).count();
        let half = || std::fs::read_dir(st.chunks_dir()).unwrap().flatten().filter(|f| f.file_name().to_string_lossy().ends_with(crate::shrink::HALF_MADE)).count();
        let wait = |what: &str, ok: &dyn Fn() -> bool| {
            let t = Instant::now();
            while !ok() {
                assert!(t.elapsed() < Duration::from_secs(400), "waiting for {what}");
                std::thread::sleep(Duration::from_millis(20));
            }
            println!("{what}: {:.1} s", t.elapsed().as_secs_f32());
        };
        let h = start(settings, Arc::new(|_| {}));
        wait("two copies made and a third begun", &|| half() >= 3);
        let mut game = std::process::Command::new(&exe).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap();
        wait("the copies gone after the game started", &|| half() == 0);
        let at = done();
        assert_eq!(at, 0, "a game partly done");
        std::thread::sleep(Duration::from_secs(12));
        assert_eq!((done(), half()), (at, 0), "it went on beside the game");
        game.kill().unwrap();
        let _ = game.wait();
        wait("a whole game done after the game, and another begun", &|| done() > at && half() > 0);
        let t = Instant::now();
        h.tx.send(Command::Shutdown).unwrap();
        h.thread.lock().take().unwrap().join().unwrap();
        println!("the app closed in the middle of a file: {:.2} s; {} done, {} half-made", t.elapsed().as_secs_f32(), done(), half());
    }

    /// New full-size games don't push out older ones that fit once the new ones
    /// are smaller; a game that can't be made smaller counts in full.
    #[test]
    fn games_to_be_made_smaller_count_as_what_they_will_take() {
        let mut e = engine("soon");
        e.settings.save_as = Some(HALF);
        e.settings.storage_cap_gb = 0.0005; // half a megabyte
        let now = clock::now_ms();
        // And the newest, that stay as recorded, are next to nothing.
        for i in 0..3 + SHARP_GAMES as i64 {
            // 100 ms at 16 Mbps, some 200 KB.
            let at = now - (10 - i) * 3_600_000;
            let mut s = crate::shrink::tests::read_game(i);
            s.chunks = vec![ChunkRef::new(format!("{i}.mp4"), at, at + 100)];
            std::fs::write(e.store.chunk_path(&s.chunks[0].file), vec![0u8; if i < 3 { 200_000 } else { 10 }]).unwrap();
            e.store.save_session(&s).unwrap();
        }
        let gone = |e: &Engine| e.store.list_sessions().iter().filter(|s| s.footage_deleted).count();
        e.enforce_retention();
        assert_eq!(gone(&e), 0);
        assert!((250_000..300_000).contains(&e.soon), "{}", e.soon);
        // Tried, and they stay as they are.
        e.shrink_left = e.store.list_sessions().into_iter().map(|s| s.id).collect();
        e.enforce_retention();
        assert_eq!((gone(&e), e.soon), (1, 0));
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    /// Marked as it ends; an older report never is.
    #[test]
    fn a_game_is_marked_as_it_ends() {
        // Recorded while it's off: only once the player says so (`allow_older`).
        for to in [HALF, FULL] {
            let mut e = engine(&format!("marked_{:?}", to.quality));
            e.settings.save_as = Some(to);
            e.manager.session = Some(Session::new(clock::now_ms() - 60_000, "Ranger"));
            let id = e.manager.session.as_ref().unwrap().id.clone();
            e.finalize(FinalizeReason::UserRequested);
            assert_eq!(e.store.load_session(&id).unwrap().may_shrink, to == HALF);
            let _ = std::fs::remove_dir_all(&e.store.root);
        }
    }

    #[test]
    fn a_crash_in_the_reader_is_an_ordinary_failed_read() {
        let none: Vec<i32> = Vec::new();
        let why = |r: anyhow::Result<i32>| format!("{:#}", r.unwrap_err());
        assert!(why(no_crash(|| Ok(none[3]))).starts_with("the reader crashed: index out of bounds"));
        assert_eq!(why(no_crash(|| panic!("no letters"))), "the reader crashed: no letters");
        assert_eq!(why(no_crash(|| anyhow::bail!("won't open"))), "won't open");
        assert_eq!(no_crash(|| Ok(7)).unwrap(), 7);
    }

    /// Slanted or not, changed by the player in the middle of a round: each
    /// picture is read by how it was drawn then. With one setting all through,
    /// nothing is noted, whatever the game before it was played with.
    #[test]
    fn a_slant_changed_in_the_middle_is_kept_with_its_times() {
        use crate::layout::Drawn;
        let mut e = engine("slant_changed");
        let now = clock::now_ms();
        e.manager.session = Some(Session::new(now, "Ranger"));
        let mut look = |d: Drawn| {
            e.shared.layout.lock().slant = Some(d.slant);
            *e.shared.drawn.lock() = Some(d);
            for i in 0..20 {
                e.shared.hud_tx.try_send((now + i * 1_000, crate::pixelcheck::Clues { hud: true, ..Default::default() })).unwrap();
            }
            e.drain_pixel();
            e.manager.session.clone().unwrap()
        };
        look(Drawn { slant: true, from_ms: now - 900_000, sure_ms: now - 60_000 });
        let s = look(Drawn { slant: false, from_ms: now + 5_000, sure_ms: now + 14_000 });
        assert!(!serde_json::to_string(&s).unwrap().contains("drawn"), "the game before");
        assert_eq!([0, 90_000].map(|t| s.hud_layout_at(now + t)), [s.hud_layout(); 2]);
        let s = look(Drawn { slant: true, from_ms: now + 300_000, sure_ms: now + 310_000 });
        let s: Session = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!([0, 5_000, 299_999, 300_000, 900_000].map(|t| s.hud_layout_at(now + t).slanted()), [false, false, false, true, true]);
        assert_eq!([5_000, 299_999, 300_000, 309_999, 310_000].map(|t| s.cut_the_old_way(now + t)), [false, false, true, true, false]);
        let _ = std::fs::remove_dir_all(&e.store.root);
    }

    /// The HUD set another way in the middle of a round: its pictures are all cut from the same places.
    #[test]
    fn the_layout_stays_for_the_whole_round() {
        let dir = std::env::temp_dir().join(format!("finals_engine_layout_{}", std::process::id()));
        let mut e = Engine::new(Settings { recordings_dir: dir.clone(), ..Default::default() }, Arc::new(|_| {}), Default::default());
        let then = crate::layout::HudLayout { hud_scale: 0.77, ..Default::default() };
        *e.shared.layout.lock() = then;
        for i in 0..20 {
            e.pixel_watch.feed(i * 1_000, Some(crate::pixelcheck::Clues { hud: true, ..Default::default() }));
        }
        assert!(e.pixel_watch.in_match());
        e.drain_pixel();
        assert_eq!(*e.shared.layout.lock(), then);
        e.pixel_watch.close();
        e.drain_pixel();
        assert_eq!(*e.shared.layout.lock(), crate::layout::current());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Without Windows' English text pack: a game waits as long as it takes,
    /// nothing is held against it, and it's read once the pack is there.
    #[test]
    fn games_wait_for_the_text_pack() {
        let dir = std::env::temp_dir().join(format!("finals_engine_pack_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = Session::new(0, "Ranger");
        s.ended_ms = Some(60_000);
        s.round_reading_off = true;
        s.chunks.push(ChunkRef::new("gone.mp4", 0, 60_000));
        Store::new(&dir).unwrap().save_session(&s).unwrap();
        let mut e = Engine::new(Settings { recordings_dir: dir.clone(), ..Default::default() }, Arc::new(|_| {}), Default::default());
        // Its own reading thread has started (this PC has the pack).
        std::thread::sleep(Duration::from_millis(500));
        let look = |e: &mut Engine, n: usize| {
            for _ in 0..n {
                e.last_post_check = Instant::now() - Duration::from_secs(6);
                e.post_match_work();
                std::thread::sleep(Duration::from_millis(20));
            }
            e.store.load_session(&s.id).unwrap().read_problem
        };
        e.ocr_ok.store(false, Ordering::Relaxed);
        assert_eq!(look(&mut e, 50), None);
        assert!(e.post_queue.contains(&s.id));
        // Nor does the app stay open, or start with the PC, for it.
        assert!(!e.reading_waits());
        e.ocr_ok.store(true, Ordering::Relaxed);
        assert!(e.reading_waits());
        // The reading thread gives way to all else the PC does.
        let t = Instant::now();
        while look(&mut e, 5).is_none() {
            assert!(t.elapsed() < Duration::from_secs(120), "never read");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A recording whose files are gone: after its tries the report says so,
    /// and is not marked read.
    #[test]
    fn a_recording_that_cant_be_read_is_said_on_the_report() {
        let dir = std::env::temp_dir().join(format!("finals_engine_unread_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = Session::new(0, "Ranger");
        s.ended_ms = Some(60_000);
        s.round_reading_off = true;
        s.chunks.push(ChunkRef::new("gone.mp4", 0, 60_000));
        Store::new(&dir).unwrap().save_session(&s).unwrap();
        let mut e = Engine::new(Settings { recordings_dir: dir.clone(), ..Default::default() }, Arc::new(|_| {}), Default::default());
        let report = |e: &Engine| e.store.load_session(&s.id).unwrap();
        for _ in 0..300 {
            e.last_post_check = Instant::now() - Duration::from_secs(6);
            e.post_match_work();
            let r = report(&e);
            if r.read_problem.is_some() || r.rounds > 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let r = report(&e);
        assert_eq!((r.rounds, r.art, r.results), (0, 0, 0), "marked read");
        assert!(r.read_problem.unwrap().contains("gone.mp4"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
