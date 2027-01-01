#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod dial; // TEMPORARY-DIAL

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use finals_core::engine::{self, Command, EngineEvent, EngineHandle, Status};
use finals_core::lifecycle::{self, AfterGame, Back, CatchUp, CloseAction, Start};
use finals_core::session::Session;
use finals_core::folders::Folders;
use finals_core::settings::{Settings, Shrink, config_dir};
use finals_core::shrink::Target;
use finals_core::store::{SessionSummary, Store};
use finals_core::updates::{self, Updates};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};

struct AppState {
    settings: Mutex<Settings>,
    engine: EngineHandle,
    /// Set to stop the clip or video being made (it cleans up after itself).
    clip_cancel: Arc<AtomicBool>,
    /// The mic listened to for the level bar in setup and Settings, if any.
    mic_meter: Mutex<Option<finals_core::audio::MicMeter>>,
    /// THE FINALS is running right now (set from the engine's events).
    game_running: Arc<AtomicBool>,
    /// None: this copy gets no updates.
    updates: Option<Arc<Updates>>,
    /// Deleted on the page and not for real yet, by the game's id: Undo is still there.
    /// The page asks for it when Undo is gone; leaving before that, the app does it.
    going: Mutex<std::collections::BTreeMap<String, Going>>,
}

#[derive(Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum What {
    Game,
    Video,
    /// The video, and the highlights saved from it.
    Saved,
    /// Its stats and nothing else.
    Stats,
    /// Both, but not the highlights saved from it.
    VideoStats,
    /// A saved montage.
    Montage,
}
impl What {
    /// The game counts nowhere any more.
    fn uncounted(self) -> bool {
        matches!(self, What::Game | What::Stats | What::VideoStats)
    }
}

/// `also`: the folders of its copies that go with it.
struct Going {
    what: What,
    also: Vec<std::path::PathBuf>,
}

/// Set once the app starts to leave: it can't be opened or left again.
static LEAVING: AtomicBool = AtomicBool::new(false);
/// A new copy of the app waits for this one, which is leaving, to go.
static NEW_COPY_WAITS: AtomicBool = AtomicBool::new(false);
/// The window was opened: a copy started with the PC is a normal one from then on.
static OPENED: AtomicBool = AtomicBool::new(false);
/// Another copy was started with the game: one started with the PC makes way.
static GAME_COMING: AtomicBool = AtomicBool::new(false);
/// Started with the PC, to finish the reading.
static CATCHING_UP: AtomicBool = AtomicBool::new(false);
/// "close-asks" waits for the page of a window that was only made for it.
static ASKS: AtomicBool = AtomicBool::new(false);

/// Leaves once the engine has finished: the running report, the last chunk
/// written to disk, and post-match work (each capped inside the engine).
/// `by_hand`: closed by the player, so the reading stops here and carries on
/// at the next start. Waits on its own thread so the window never freezes.
fn quit_app(app: &AppHandle, by_hand: bool) {
    quit_then(app, by_hand, |app| app.exit(0));
}

/// `last`: what ends the app once all of that is done.
fn quit_then(app: &AppHandle, by_hand: bool, last: impl FnOnce(&AppHandle) + Send + 'static) {
    if LEAVING.swap(true, Ordering::Relaxed) {
        return;
    }
    // Closed as far as anyone can see: what's left happens out of sight.
    for w in app.webview_windows().values() {
        put_away(app, w);
    }
    if let Some(t) = app.tray_by_id("main") {
        let _ = t.set_visible(false);
    }
    if let Some(st) = app.try_state::<AppState>() {
        *st.engine.open.lock() = None;
        *st.mic_meter.lock() = None;
        end_comparing(app);
        st.engine.hurry.store(by_hand, Ordering::Relaxed);
        listen_for_a_new_copy(st.engine.hurry.clone());
    }
    let saving = app.try_state::<AppState>().map(|st| (st.engine.saving.clone(), st.clip_cancel.clone()));
    let engine = app.try_state::<AppState>().and_then(|st| {
        let _ = st.engine.tx.send(Command::Shutdown);
        st.engine.thread.lock().take()
    });
    let app = app.clone();
    std::thread::spawn(move || {
        if let Some(t) = engine {
            let t0 = std::time::Instant::now();
            while !t.is_finished() {
                if t0.elapsed().as_millis() as u64 > lifecycle::ENGINE_MAX_MS {
                    log::error!("the engine hangs: leaving without it");
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
        // A video or clip still being saved gets some time to finish; one
        // that needs longer is dropped and cleans up after itself.
        if let Some((busy, cancel)) = saving {
            let wait = |ms: &dyn Fn() -> u64| {
                let t0 = std::time::Instant::now();
                while !busy.lock().is_empty() && (t0.elapsed().as_millis() as u64) < ms() {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            };
            wait(&|| lifecycle::save_wait_ms(NEW_COPY_WAITS.load(Ordering::Relaxed)));
            cancel.store(true, Ordering::Relaxed);
            // A saved montage goes on at the next start.
            GIVE_WAY.store(true, Ordering::Relaxed);
            wait(&|| lifecycle::SAVE_STOP_MS);
        }
        if let Some(st) = app.try_state::<AppState>() {
            st.delete_going();
        }
        finals_core::crash::left(&config_dir());
        last(&app);
    });
}

/// The engine says a new version can go in: looked at once more, then the app
/// closes as it always does, and the installer starts it again.
fn update_now(app: &AppHandle) {
    let st = app.state::<AppState>();
    let shown = window_visible(app);
    let Some(up) = st.updates.clone().filter(|u| u.still_fine(shown)) else { return };
    let back = if !OPENED.load(Ordering::Relaxed) && CATCHING_UP.load(Ordering::Relaxed) {
        Back::CatchUp
    } else if shown {
        Back::Window
    } else if app.get_webview_window("main").is_some_and(|w| w.is_minimized().unwrap_or(false)) {
        Back::Minimized
    } else {
        Back::Tray
    };
    let game = st.settings.lock().game_process.clone();
    quit_then(app, true, move |app| {
        // Started again meanwhile: that copy waits for this one to go.
        if NEW_COPY_WAITS.load(Ordering::Relaxed) {
            return app.exit(0);
        }
        // The game goes first, even now.
        let game = finals_core::game::find_process(&game).is_some();
        if !game && let Err(e) = up.install(back) {
            log::error!("the other version didn't go in: {e:#}");
        }
        // Still here: this version carries on, or the one before, which has its place now.
        let again = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).args(if game { Back::Tray } else { back }.args()).spawn());
        if let Err(e) = again {
            log::error!("couldn't start again: {e}");
        }
        app.exit(0);
    });
}

/// The close button and the window's own close: hide while the game runs, ask
/// while games are read or videos made (the page answers with `close_answer`),
/// else quit.
fn close_requested(app: &AppHandle, window: &tauri::WebviewWindow) {
    let work = work_left(app);
    match lifecycle::on_close(app.state::<AppState>().game_running.load(Ordering::Relaxed), work.any()) {
        CloseAction::HideToTray => hide_to_tray(app, window),
        CloseAction::Ask => {
            // Closed from the taskbar while minimised: the question must be seen.
            let _ = window.unminimize();
            let _ = window.set_focus();
            let _ = app.emit("close-asks", work);
        }
        CloseAction::Quit => quit_app(app, true),
    }
}

fn work_left(app: &AppHandle) -> engine::Work {
    app.state::<AppState>().engine.status.lock().as_ref().map(|s| s.work).unwrap_or_default()
}

/// "Quit" in the tray: the same question, for which the window comes up.
fn quit_requested(app: &AppHandle) {
    let work = work_left(app);
    if lifecycle::on_quit(app.state::<AppState>().game_running.load(Ordering::Relaxed), work.any()) != CloseAction::Ask {
        return quit_app(app, true);
    }
    // A page that isn't there yet asks for it (`close_asked`).
    ASKS.store(app.get_webview_window("main").is_none(), Ordering::Relaxed);
    show_main(app);
    let _ = app.emit("close-asks", work);
}

/// The page has come up: is it for the question of "close-asks"?
#[tauri::command]
fn close_asked(app: AppHandle) -> Option<engine::Work> {
    ASKS.swap(false, Ordering::Relaxed).then(|| work_left(&app)).filter(|w| w.any())
}

fn hide_to_tray(app: &AppHandle, window: &tauri::WebviewWindow) {
    // Nobody sees the level bar now.
    *app.state::<AppState>().mic_meter.lock() = None;
    put_away(app, window);
    tell_seen(app);
}

/// Takes the window off the screen, and tells the page to stop what it plays.
fn put_away(app: &AppHandle, window: &tauri::WebviewWindow) {
    let _ = window.hide();
    // Back minimised after an update and opened from the taskbar, it still counts
    // as hidden for `hide`, which does nothing then.
    if let Ok(h) = window.hwnd() {
        let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::ShowWindow(h, windows::Win32::UI::WindowsAndMessaging::SW_HIDE) };
    }
    let _ = app.emit("window-away", ());
}

fn window_visible(app: &AppHandle) -> bool {
    app.get_webview_window("main").is_some_and(|w| w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(true))
}

/// Tells the page that its window was hidden, minimised or shown again:
/// Windows doesn't always, and what plays or draws by itself has to stop then.
fn tell_seen(app: &AppHandle) {
    static SEEN: AtomicBool = AtomicBool::new(false);
    let now = window_visible(app);
    // Dragging an edge asks many times a second: still seen is no news.
    if !(SEEN.swap(now, Ordering::Relaxed) && now) {
        let _ = app.emit("window-seen", now);
    }
}

/// The window size everything is drawn for (as in tauri.conf.json).
const DRAWN_FOR: (f64, f64) = (1360.0, 860.0);

/// How much larger everything is in a window of this size. Only a little: the room
/// of a large window is for more of the page, not for the same page blown up. In
/// steps, so dragging an edge doesn't redraw at every pixel; never smaller than drawn.
fn zoom_for(width: f64, height: f64) -> f64 {
    let fits = (width / DRAWN_FOR.0).min(height / DRAWN_FOR.1);
    (((1.0 + (fits - 1.0) / 4.0) * 20.0 + 1e-6).floor() / 20.0).max(1.0)
}

fn fit_page(w: &tauri::WebviewWindow) {
    let (Ok(size), Ok(scale)) = (w.inner_size(), w.scale_factor()) else { return };
    // Minimised: no size at all.
    if size.width == 0 || size.height == 0 {
        return;
    }
    let size = size.to_logical::<f64>(scale);
    if let Err(e) = w.set_zoom(zoom_for(size.width, size.height)) {
        log::warn!("couldn't fit the page to the window: {e}");
    }
}

/// Leave by itself in a while, or, once the window is opened, after all not.
fn leave_later(app: &AppHandle, on: bool) {
    if let Some(st) = app.try_state::<AppState>() {
        let _ = st.engine.tx.send(Command::LeaveLater(on));
    }
}

fn tray_text(leaving_soon: bool, finishing: bool) -> String {
    let name = finals_core::identity::APP_NAME;
    match (leaving_soon, finishing) {
        (_, true) => format!("{name}\nFinishing your games, then it closes"),
        (true, _) => format!("{name}\nClosing in about a minute"),
        _ => name.into(),
    }
}

impl AppState {
    /// The folder games go to now, and the others there may be games in.
    fn roots(&self) -> (std::path::PathBuf, Vec<std::path::PathBuf>) {
        let s = self.settings.lock().clone();
        let used = self.engine.status.lock().as_ref().map(|st| st.folder.clone());
        let mut others = vec![s.recordings_dir.clone()];
        others.extend(s.older_dirs);
        others.push(finals_core::folders::spare());
        (used.unwrap_or(s.recordings_dir), others)
    }
    fn folders(&self) -> Result<Folders, String> {
        let (used, others) = self.roots();
        Folders::open(&used, others).map_err(|e| e.to_string())
    }
    /// All of them, the one games go to now first.
    fn all_roots(&self) -> Vec<std::path::PathBuf> {
        let (used, others) = self.roots();
        let mut all = vec![used];
        for r in others {
            if !all.iter().any(|a| finals_core::folders::same(a, &r)) {
                all.push(r);
            }
        }
        all
    }
    /// Whether a file is in one of them.
    fn ours(&self) -> impl Fn(&std::path::Path) -> bool {
        let (used, mut roots) = self.roots();
        roots.push(used);
        move |p| p.canonicalize().is_ok_and(|p| roots.iter().any(|r| r.canonicalize().is_ok_and(|r| p.starts_with(r))))
    }
    /// The folder a game of the list is in, and its id there.
    fn store_of(&self, id: &str) -> Result<(Store, String), String> {
        let all = self.folders()?;
        let (st, id) = all.find(id);
        Ok((Store { root: st.root.clone() }, id))
    }
    /// A game's report as the page gets it: under the id the page knows.
    fn report(&self, id: &str) -> Result<(Store, Session), String> {
        let (store, real) = self.store_of(id)?;
        let s = store.load_session(&real).map_err(|e| e.to_string())?;
        Ok((store, Session { id: id.into(), ..s }))
    }
    /// Deletes it for real. `saving`: held throughout, so no video or clip of it is started
    /// meanwhile. Returns the folders where a copy couldn't be deleted.
    fn delete(&self, id: &str, g: &Going, saving: &[String]) -> Result<Vec<std::path::PathBuf>, String> {
        if g.what == What::Montage {
            drop_it(self, id);
            return Ok(Vec::new());
        }
        let live = live_id(self);
        if g.what != What::Game {
            let reading = finals_core::postmatch::reading_now().map(|(id, _)| id);
            if let Some(why) = lifecycle::delete_video_refused(id, live.as_deref(), reading.as_deref(), saving) {
                return Err(why.into());
            }
            let all = self.folders()?;
            let mut left = if g.what.uncounted() { all.delete_stats(id, &g.also).map_err(|e| e.to_string())? } else { Vec::new() };
            if g.what != What::Stats {
                let more = all.delete_video(id, g.what == What::Saved, &g.also).map_err(|e| e.to_string())?;
                left.extend(more.into_iter().filter(|f| !left.contains(f)).collect::<Vec<_>>());
            }
            return Ok(left);
        }
        if let Some(why) = lifecycle::delete_refused(id, live.as_deref(), saving) {
            return Err(why.into());
        }
        let began = self.report(id).ok().map(|(_, s)| s.started_ms);
        let left = self.folders()?.delete(id, &g.also).map_err(|e| e.to_string())?;
        if let Some(began) = began {
            finals_core::feedback::note_deleted(&config_dir(), began);
        }
        Ok(left)
    }
    /// The app leaves, and Undo with it. One the page is deleting right now is waited for.
    fn delete_going(&self) {
        let saving = self.engine.saving.lock();
        let going = std::mem::take(&mut *self.going.lock());
        for (id, g) in going {
            match self.delete(&id, &g, &saving) {
                Ok(left) if left.is_empty() => {}
                Ok(left) => log::warn!("deleted on leaving, but not in {} other folders", left.len()),
                Err(e) => log::warn!("not deleted on leaving: {e}"),
            }
        }
    }
    /// Whether this game is on none of the lists anymore.
    fn is_going(&self, id: &str) -> bool {
        self.going.lock().get(id).is_some_and(|g| g.what == What::Game)
    }
    /// The settings are free again before the files are looked at: the window
    /// may ask for them meanwhile.
    fn view(&self, store: &Store, s: Session) -> SessionView {
        let same_level = self.settings.lock().same_level;
        session_view(store, s, live_id(self).as_deref(), same_level)
    }
}

// ---------------------------------------------------------------- media protocol
// Footage is served over a small custom protocol (`media://`, which WebView2
// sees as http://media.localhost/...) instead of Tauri's asset protocol, whose
// byte-range handling made video stutter and replay in WebView2. Every request
// answers exactly the range asked for, and only files inside the recordings
// folders are served.

const MEDIA_MAX_CHUNK: u64 = 2 * 1024 * 1024;

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parse "bytes=a-b" / "bytes=a-" / "bytes=-n" into an inclusive range.
fn parse_range(h: &str, len: u64) -> Option<(u64, u64)> {
    let r = h.trim().strip_prefix("bytes=")?.split(',').next()?.trim();
    let (a, b) = r.split_once('-')?;
    let (start, end) = if a.is_empty() {
        let n: u64 = b.parse().ok()?;
        (len.saturating_sub(n), len.checked_sub(1)?)
    } else {
        let s: u64 = a.parse().ok()?;
        let e = if b.is_empty() { len.checked_sub(1)? } else { b.parse::<u64>().ok()?.min(len.checked_sub(1)?) };
        (s, e)
    };
    (start <= end && start < len).then_some((start, end))
}

fn media_response(roots: &[std::path::PathBuf], req: &tauri::http::Request<Vec<u8>>) -> tauri::http::Response<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    use tauri::http::{Response, StatusCode, header};
    let err = |code: StatusCode| Response::builder().status(code).body(Vec::new()).unwrap();
    // The page asks first whether it may name a range (ui/scrub.js reads the files itself).
    if req.method() == tauri::http::Method::OPTIONS {
        return Response::builder().status(StatusCode::NO_CONTENT).header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*").header(header::ACCESS_CONTROL_ALLOW_HEADERS, "range").body(Vec::new()).unwrap();
    }
    let raw = percent_decode(req.uri().path().trim_start_matches('/'));
    let path = std::path::PathBuf::from(raw);
    let Ok(p) = path.canonicalize() else { return err(StatusCode::NOT_FOUND) };
    if !roots.iter().any(|r| r.canonicalize().is_ok_and(|r| p.starts_with(r))) {
        return err(StatusCode::FORBIDDEN);
    }
    let Ok(mut f) = std::fs::File::open(&p) else { return err(StatusCode::NOT_FOUND) };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let ext = p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let ctype = match ext.as_str() {
        "mp4" => "video/mp4",
        "m4a" => "audio/mp4",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        _ => "application/octet-stream",
    };
    let range = req.headers().get(header::RANGE).and_then(|v| v.to_str().ok()).map(|h| parse_range(h, len));
    let (start, end, partial) = match range {
        Some(Some((s, e))) => (s, e.min(s + MEDIA_MAX_CHUNK - 1), true),
        Some(None) => {
            return Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{len}"))
                .body(Vec::new())
                .unwrap();
        }
        None => (0, len.saturating_sub(1), false),
    };
    let n = if len == 0 { 0 } else { end - start + 1 };
    let mut buf = vec![0u8; n as usize];
    if f.seek(SeekFrom::Start(start)).and_then(|_| f.read_exact(&mut buf)).is_err() {
        return err(StatusCode::INTERNAL_SERVER_ERROR);
    }
    let mut b = Response::builder()
        .header(header::CONTENT_TYPE, ctype)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, n.to_string())
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, "content-range"); // how large the file is
    b = if partial { b.status(StatusCode::PARTIAL_CONTENT).header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{len}")) } else { b.status(StatusCode::OK) };
    b.body(buf).unwrap()
}

#[derive(Serialize)]
struct ChunkView {
    file: String,
    path: String,
    start_ms: i64,
    end_ms: i64,
    exists: bool,
    /// File size, for the clipper to say how big a clip will be.
    bytes: u64,
    /// Its separate sound tracks: ("game" | "other" | "mic", path).
    tracks: Vec<(String, String)>,
    /// See `ChunkRef`.
    whole_sound: bool,
    voice_only: bool,
    sound_missing: bool,
}

#[derive(Serialize)]
struct SessionView {
    session: Session,
    chunks: Vec<ChunkView>,
    live: bool,
    /// Kills and deaths still to come from the recording.
    reading: bool,
    /// Waiting to be read again, or being read again: its numbers stand.
    reading_again: bool,
    /// From when to when its footage is this game (`Session::span`).
    span: Option<(i64, i64)>,
    /// The parts worth clipping, best first.
    moments: Vec<finals_core::moments::Moment>,
    /// Those only the montage may use.
    rest: Vec<finals_core::moments::Moment>,
    /// What the page may say of its numbers.
    shown: finals_core::progress::Shown,
    /// Why each round ended as it did, where that is sure.
    why: Vec<Option<finals_core::story::Why>>,
    /// How your team stood in each round, where that is sure.
    stood: Vec<finals_core::stood::HowYouStood>,
    /// What your elims and deaths were made with, where it's known: event id
    /// and name.
    made: std::collections::BTreeMap<u32, &'static str>,
    /// Your elims that stopped a steal: event ids.
    stops: Vec<u32>,
    /// What the mic and comms are played at to be the same level ("mic",
    /// "other"), under the sliders; empty: as recorded.
    gains: std::collections::BTreeMap<&'static str, f32>,
    /// Its rounds were read another way than the app reads now, and one check
    /// is missing: reading it again would add it, if the owner asks.
    read_another_way: bool,
    /// Small ones of the whole game for the timeline, once they're made.
    pictures: Option<finals_core::dragpics::Pictures>,
}

fn session_view(store: &Store, s: Session, live_id: Option<&str>, same_level: bool) -> SessionView {
    let chunks = s
        .chunks
        .iter()
        .map(|c| {
            let p = store.chunk_path(&c.file);
            let tracks = store.chunk_tracks(&c.file).into_iter().map(|(t, p)| (t.key().to_string(), p.to_string_lossy().to_string())).collect();
            let size = std::fs::metadata(&p).map(|m| m.len());
            ChunkView { file: c.file.clone(), exists: size.is_ok(), bytes: size.unwrap_or(0), path: p.to_string_lossy().to_string(), start_ms: c.start_ms, end_ms: c.end_ms, tracks, whole_sound: c.whole_sound, voice_only: c.voice_only, sound_missing: c.sound_missing }
        })
        .collect();
    let live = live_id == Some(s.id.as_str());
    let reading = finals_core::postmatch::reading_rounds(&s);
    let reading_again = finals_core::postmatch::reading_again(&s);
    let (moments, rest) = finals_core::moments::listed(if live { Vec::new() } else { store.moments(&s) });
    let read_another_way = finals_core::postmatch::read_another_way(&s);
    let made = finals_core::madewith::of_events(&s);
    let stops = finals_core::cashbars::stopped(&s).iter().map(|x| x.event).collect();
    let pictures = finals_core::dragpics::of(store, &s);
    let gains = finals_core::loudness::gains(&s, same_level);
    let (span, shown) = (s.span(), finals_core::progress::shown(&s));
    let why = if live { Vec::new() } else { finals_core::story::whys(&s) };
    let stood = if live { Vec::new() } else { finals_core::stood::of(&s) };
    SessionView { span, session: s.by_the_board(), chunks, live, reading, reading_again, moments, rest, shown, why, stood, made, stops, gains, read_another_way, pictures }
}

fn live_id(state: &AppState) -> Option<String> {
    state.engine.status.lock().as_ref().and_then(|s| s.live.as_ref().map(|l| l.id.clone()))
}

#[tauri::command]
fn get_status(state: State<AppState>) -> Option<Status> {
    state.engine.status.lock().clone()
}

#[tauri::command]
fn get_settings(state: State<AppState>) -> Settings {
    state.settings.lock().clone()
}

/// The ways to save videos, the one chosen, and GB an hour (Settings, the home page).
#[tauri::command(async)]
fn footage_rates(state: State<AppState>) -> finals_core::settings::FootageRates {
    let wide = finals_core::shrink::wide(state.folders().ok().as_ref().map(|f| f.in_use()));
    finals_core::settings::footage_rates(&state.settings.lock(), wide)
}

/// What Settings says about making videos smaller.
#[derive(Serialize)]
struct ShrinkInfo {
    /// This PC can make the smallest ones.
    smaller: bool,
    /// Games from before the app made videos smaller, that could be too.
    older: OlderGames,
}

#[derive(Serialize)]
struct OlderGames {
    games: usize,
    /// Bytes they give back as videos are saved now; while they stay as
    /// recorded, at the two sizes from before.
    better: u64,
    smaller: u64,
}

#[tauri::command(async)]
fn shrink_info(state: State<AppState>) -> Result<ShrinkInfo, String> {
    let (p, to, sharp) = { let s = state.settings.lock(); (s.record_preset(), s.save_target(), s.sharp()) };
    let all = state.folders()?;
    let of = |to: Option<Target>| to.map(|to| finals_core::shrink::older(all.in_use(), sharp, p, &to)).unwrap_or_default();
    let (better, smaller) = (of(to.or(Shrink::Better.target())), of(to.or(Shrink::Smaller.target())));
    Ok(ShrinkInfo { smaller: finals_core::shrink::can_av1(), older: OlderGames { games: better.games, better: better.saves, smaller: smaller.saves } })
}

/// The player asked for those older games to be made smaller too: how many.
#[tauri::command(async)]
fn shrink_older(state: State<AppState>) -> Result<usize, String> {
    let (p, to, sharp) = { let s = state.settings.lock(); (s.record_preset(), s.save_target(), s.sharp()) };
    let Some(to) = to else { return Ok(0) };
    let n = finals_core::shrink::allow_older(state.folders()?.in_use(), sharp, p, &to).map_err(|e| format!("{e:#}"))?;
    let _ = state.engine.tx.send(Command::LookForWork);
    Ok(n)
}

/// The input devices for the mic picker.
#[tauri::command]
fn list_mics() -> Result<Vec<finals_core::audio::MicDevice>, String> {
    finals_core::audio::list_mics().map_err(|e| format!("{e:#}"))
}

/// The level bar beside a mic picker: listens to this mic ("" is Windows'
/// default) and sends its level, in place of any other; None stops.
#[tauri::command]
fn mic_listen(app: AppHandle, state: State<AppState>, mic: Option<String>) {
    let mut m = state.mic_meter.lock();
    *m = None;
    if let Some(id) = mic {
        *m = Some(finals_core::audio::MicMeter::start((!id.is_empty()).then_some(id), move |v| {
            let _ = app.emit("mic-level", v);
        }));
    }
}

#[tauri::command]
fn save_settings(state: State<AppState>, settings: Settings, agreed: Option<bool>) -> Result<Settings, String> {
    let mut now = state.settings.lock();
    let s = settings.sanitized().after(&now, agreed.unwrap_or(false));
    if let Some(why) = s.refused() {
        return Err(why.into());
    }
    // One whose drive is missing just now doesn't keep the rest from being saved.
    if let Err(e) = std::fs::create_dir_all(&s.recordings_dir)
        && s.recordings_dir != now.recordings_dir
    {
        return Err(format!("This folder can't be used: {e}"));
    }
    s.save().map_err(|e| e.to_string())?;
    finals_core::feedback::note_settings(&config_dir(), &now, &s);
    *now = s.clone();
    drop(now);
    let _ = state.engine.tx.send(Command::SettingsChanged(s.clone()));
    Ok(s)
}

#[derive(Clone, Serialize)]
struct ExportEvent {
    id: String,
    progress: f32,
    path: Option<String>,
    error: Option<String>,
    /// Waiting because a game is being recorded.
    paused: bool,
    /// Saved, but with something to know about it.
    note: Option<String>,
    /// The player stopped it: nothing was saved.
    cancelled: bool,
}

/// Notes games as those being saved as a video or a clip, until dropped:
/// nothing deletes their footage meanwhile.
struct Saving(Arc<Mutex<Vec<String>>>, AppHandle);

impl Saving {
    /// Refused for the game being recorded, and while another is saved. A saved
    /// montage that is being made gives way: that goes on after this one.
    fn start(app: &AppHandle, state: &AppState, ids: Vec<String>) -> Result<Self, String> {
        if live_id(state).is_some_and(|l| ids.contains(&l)) {
            return Err("This game is still recording.".into());
        }
        let t0 = std::time::Instant::now();
        while MAKING.lock().is_some() && t0.elapsed().as_secs() < 5 {
            GIVE_WAY.store(true, Ordering::Relaxed);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let mut busy = state.engine.saving.lock();
        if !busy.is_empty() {
            return Err("Another video is still being saved.".into());
        }
        *busy = ids;
        state.clip_cancel.store(false, Ordering::Relaxed);
        Ok(Self(state.engine.saving.clone(), app.clone()))
    }
}

impl Drop for Saving {
    fn drop(&mut self) {
        self.0.lock().clear();
        make_montages(&self.1);
    }
}

/// The sliders of the separate sound tracks ("game", "other", "mic") for a
/// saved video, unless they're all in the middle.
type Levels = Option<std::collections::HashMap<String, f32>>;

/// The footage an export of this game is made of: the recording as it is.
fn export_parts(store: &finals_core::store::Store, s: &finals_core::session::Session, levels: &Levels, same_level: bool) -> Vec<finals_core::clip::Part> {
    finals_core::clip::footage(store, s, s.span().unwrap_or((i64::MIN, i64::MAX)), levels.as_ref(), same_level, true)
}

/// A piece's place in the game, from its file's name.
fn place<'a>(s: &'a finals_core::session::Session, p: &finals_core::clip::Part) -> Option<&'a finals_core::session::ChunkRef> {
    s.chunks.iter().find(|c| p.path.ends_with(&c.file))
}

/// Whether something of the game happens in this piece.
fn eventful(s: &finals_core::session::Session, p: &finals_core::clip::Part) -> bool {
    place(s, p).is_some_and(|c| s.matches.iter().flat_map(|m| &m.events).any(|e| (c.start_ms..=c.end_ms).contains(&e.t_ms)))
}

/// What is asked before a game is exported: about how big it gets, if that can
/// be told now, and where it goes.
#[derive(Serialize)]
struct ExportInfo {
    bytes: Option<u64>,
    folder: String,
}

#[tauri::command(async)]
fn export_info(state: State<AppState>, id: String) -> Result<ExportInfo, String> {
    let (store, s) = state.report(&id)?;
    let folder = store.root.join("exports").to_string_lossy().into_owned();
    // No file is opened beside a game being recorded.
    let bytes = if state.engine.status.lock().as_ref().is_some_and(|s| s.in_play) {
        None
    } else {
        let size = |parts| finals_core::export::without_scraps(parts, &|p| eventful(&s, p), &|| false).and_then(|(parts, _)| finals_core::export::size(&parts));
        size(export_parts(&store, &s, &None, false)).inspect_err(|e| log::warn!("size of export {id}: {e:#}")).ok()
    };
    Ok(ExportInfo { bytes, folder })
}

/// Merges a game's footage, as much as the replay plays, into one MP4 in `<recordings>\exports`, in the
/// background. Progress, then the saved path or an error, arrive as
/// "export" events.
#[tauri::command(async)]
fn export_game(app: AppHandle, state: State<AppState>, id: String, levels: Levels) -> Result<(), String> {
    let saving = Saving::start(&app, &state, vec![id.clone()])?;
    let (store, s) = state.report(&id)?;
    let chunks = export_parts(&store, &s, &levels, state.settings.lock().same_level);
    if chunks.is_empty() {
        return Err("This game has no video.".into());
    }
    let dir = store.root.join("exports");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let out = finals_core::export::unique_path(&dir, &finals_core::export::export_name(&s));
    finals_core::export::remove_unfinished(&dir);
    let status = state.engine.status.clone();
    let cancel = state.clip_cancel.clone();
    std::thread::spawn(move || {
        let last = std::cell::Cell::new(-1.0f32);
        // Nothing is opened or copied while a game is recorded, as with clips.
        let hold = || {
            let in_play = || status.lock().as_ref().is_some_and(|s| s.in_play);
            finals_core::clip::hold(&in_play, &|| cancel.load(Ordering::Relaxed), &|paused| {
                let _ = app.emit("export", ExportEvent { id: id.clone(), progress: last.get().max(0.0), path: None, error: None, paused, note: None, cancelled: false });
            })
        };
        let mut note = None;
        let res = finals_core::export::without_scraps(chunks, &|p| eventful(&s, p), &hold).and_then(|(chunks, scraps)| {
            let gone: Vec<_> = scraps.iter().map(|p| (place(&s, p).map_or(0, |c| c.start_ms - s.started_ms), p.to_ms - p.from_ms)).collect();
            note = finals_core::export::left_out_note(&gone);
            finals_core::export::write(
                &chunks,
                &out,
                &mut |p| {
                    if p - last.get() >= 0.01 {
                        last.set(p);
                        let _ = app.emit("export", ExportEvent { id: id.clone(), progress: p, path: None, error: None, paused: false, note: None, cancelled: false });
                    }
                },
                &hold,
            )
        });
        let stopped = cancel.load(Ordering::Relaxed); // the next video begins with it off
        drop(saving);
        let ev = match res {
            Ok(()) => ExportEvent { id: id.clone(), progress: 1.0, path: Some(out.to_string_lossy().into_owned()), error: None, paused: false, note, cancelled: false },
            Err(_) if stopped => ExportEvent { id: id.clone(), progress: 0.0, path: None, error: None, paused: false, note: None, cancelled: true },
            Err(e) => {
                log::warn!("export {id}: {e:#}");
                ExportEvent { id: id.clone(), progress: 0.0, path: None, error: Some(finals_core::export::said(&e)), paused: false, note: None, cancelled: false }
            }
        };
        let _ = app.emit("export", ev);
    });
    Ok(())
}

#[derive(Clone, Serialize)]
struct ClipEvent {
    id: String,
    discord: bool,
    progress: f32,
    path: Option<String>,
    /// It is on the clipboard, ready to paste.
    copied: bool,
    error: Option<String>,
    cancelled: bool,
    /// Waiting because a game is being recorded.
    paused: bool,
}

/// Saves the part of a game between two moments in `<recordings>\clips`, in
/// the background; made for Discord, it is also put on the clipboard.
/// `before` and `after`: what of the game's own show goes around it (from, to).
/// `everything`: the player picked everything they hear (`clip::footage`).
/// `cover`: the moment whose picture Discord shows of it.
/// Progress, then the outcome, arrive as "clip" events.
#[tauri::command(async)]
#[allow(clippy::too_many_arguments)]
fn make_clip(app: AppHandle, state: State<AppState>, id: String, from_ms: i64, to_ms: i64, before: Option<(i64, i64)>, after: Option<(i64, i64)>, discord: bool, levels: Levels, everything: bool, cover: Option<i64>) -> Result<(), String> {
    let saving = Saving::start(&app, &state, vec![id.clone()])?;
    let (store, s) = state.report(&id)?;
    let same_level = state.settings.lock().same_level;
    let of = |from, to| finals_core::clip::footage(&store, &s, (from, to), levels.as_ref(), same_level, everything);
    let cover = cover.filter(|_| discord).and_then(|at| of(at, at + 1000).into_iter().next());
    let show = finals_core::clipshow::Show::new(of, before, (from_ms, to_ms), after).covered(cover);
    let same = finals_core::fordiscord::mark(MADE_BY, &show);
    let name = finals_core::clip::clip_name(&s, from_ms);
    save_clip(app, &state, saving, id, &store.root, &name, discord, same, move |out, progress, hold| finals_core::clip::make_with(&show, out, discord, progress, hold))
}

/// Saves the montage of the Highlights page the same way: `plan` is what Watch
/// plays (ui/film.js). Its "clip" events have the id "montage".
#[tauri::command(async)]
fn make_film(app: AppHandle, state: State<AppState>, plan: finals_core::film::Plan, discord: bool) -> Result<(), String> {
    plan.check(state.ours()).map_err(|e| e.to_string())?;
    let within = |s: &Session| s.chunks.iter().any(|c| plan.videos().any(|v| v.ends_with(&c.file)));
    let games = state.folders()?.sessions().into_iter().filter(within).map(|s| s.id).collect::<Vec<_>>();
    if games.is_empty() {
        return Err("The games it was made from are gone.".into());
    }
    let saving = Saving::start(&app, &state, games)?;
    let root = state.roots().0;
    let same = finals_core::fordiscord::mark(MADE_BY, &plan);
    save_clip(app, &state, saving, "montage".into(), &root, &finals_core::film::name(), discord, same, move |out, progress, hold| finals_core::clip::make_film(&plan, out, discord, progress, hold))
}

// ---------------------------------------------------------------- saved montages
// One saved is a video of its own (`finals_core::montages`). Only Save makes one.
// It never runs beside the game: it stops as that starts, and what was begun is made
// anew when the game is closed, or when the app is opened again.

/// The one being made right now.
static MAKING: Mutex<Option<String>> = Mutex::new(None);
/// Set to stop that one: something else goes first. It is made later.
static GIVE_WAY: AtomicBool = AtomicBool::new(false);

/// All of them for the page, the one saved last first. `making`: that one now;
/// `later`: once the game is closed.
fn montages(state: &AppState) -> Vec<serde_json::Value> {
    let mut all: Vec<serde_json::Value> = Vec::new();
    for m in state.all_roots().iter().flat_map(|r| finals_core::montages::list(r)) {
        if !all.iter().any(|a| a["id"] == m["id"]) {
            all.push(m);
        }
    }
    all.sort_by_key(|m| std::cmp::Reverse(m["saved_ms"].as_i64()));
    let (now, plays) = (MAKING.lock().clone(), playing(state));
    for m in &mut all {
        let waits = m["path"].is_null() && m["failed"].is_null();
        m["making"] = (waits && m["id"].as_str() == now.as_deref()).into();
        m["later"] = (waits && plays).into();
    }
    all
}

/// The game is open, or one is being recorded.
fn playing(state: &AppState) -> bool {
    state.game_running.load(Ordering::Relaxed) || state.engine.status.lock().as_ref().is_some_and(|s| s.in_play)
}

fn tell_montages(app: &AppHandle) {
    let _ = app.emit("montages", montages(&app.state::<AppState>()));
}

#[tauri::command(async)]
fn saved_montages(state: State<AppState>) -> Vec<serde_json::Value> {
    montages(&state)
}

/// Save: `plan` as for `make_film`, `about` what the page shows of it. It is on
/// the list at once, and its video follows (the event "montages").
#[tauri::command(async)]
fn save_montage(app: AppHandle, state: State<AppState>, plan: finals_core::film::Plan, about: serde_json::Value) -> Result<Vec<serde_json::Value>, String> {
    plan.check(state.ours()).map_err(|e| e.to_string())?;
    let root = state.roots().0;
    // No file is opened beside the game. Then the room is looked at as it is made.
    if !playing(&state) {
        finals_core::clip::film_room(&plan, &finals_core::montages::video(&root, "new")).map_err(|e| finals_core::export::said(&e))?;
    }
    finals_core::montages::keep(&root, plan, about, finals_core::clock::now_ms()).map_err(|e| finals_core::export::said(&e))?;
    make_montages(&app);
    Ok(montages(&state))
}

/// It's no longer saved, and Undo is gone.
#[tauri::command(async)]
fn drop_montage(app: AppHandle, state: State<AppState>, id: String) {
    state.going.lock().remove(&id);
    drop_it(&state, &id);
    make_montages(&app);
}

fn drop_it(state: &AppState, id: &str) {
    for root in state.all_roots() {
        if let Err(e) = finals_core::montages::drop(&root, id) {
            log::warn!("montage {id}: {e:#}");
        }
    }
    if MAKING.lock().as_deref() == Some(id) {
        GIVE_WAY.store(true, Ordering::Relaxed);
    }
}

/// A saved one once more, as `make_film` does it: from its own video. `cover`: the
/// ms of it whose picture Discord shows.
#[tauri::command(async)]
fn copy_montage(app: AppHandle, state: State<AppState>, id: String, discord: bool, cover: Option<i64>) -> Result<(), String> {
    let path = montages(&state).into_iter().find(|m| m["id"] == id.as_str()).and_then(|m| m["path"].as_str().map(std::path::PathBuf::from)).ok_or("Its video is no longer available.")?;
    let saving = Saving::start(&app, &state, vec!["montage".into()])?;
    let root = state.roots().0;
    let same = finals_core::fordiscord::mark(MADE_BY, &(&path, cover));
    save_clip(app, &state, saving, "montage".into(), &root, &finals_core::film::name(), discord, same, move |out, progress, hold| finals_core::clip::film_again(&path, cover, out, discord, progress, hold))
}

/// Makes those that have no video yet, one after the other, in the background.
fn make_montages(app: &AppHandle) {
    static AGAIN: AtomicBool = AtomicBool::new(false);
    static RUNS: AtomicBool = AtomicBool::new(false);
    AGAIN.store(true, Ordering::SeqCst);
    if RUNS.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        loop {
            while AGAIN.swap(false, Ordering::SeqCst) {
                while make_one(&app) {}
            }
            RUNS.store(false, Ordering::SeqCst);
            // Asked for just now: whoever comes first goes on.
            if !AGAIN.load(Ordering::SeqCst) || RUNS.swap(true, Ordering::SeqCst) {
                return;
            }
        }
    });
}

/// False: there is none left, or not now.
fn make_one(app: &AppHandle) -> bool {
    let Some(state) = app.try_state::<AppState>() else { return false };
    let roots = state.all_roots();
    if LEAVING.load(Ordering::Relaxed) || !roots.iter().any(|r| finals_core::montages::waits(r)) {
        return false;
    }
    // The engine's last look for the game can be a second old, and just started it had none.
    if playing(&state) || finals_core::game::find_process(&state.settings.lock().game_process).is_some() {
        return false;
    }
    let now = {
        let mut busy = state.engine.saving.lock();
        if !busy.is_empty() {
            return false; // when that is done, this is asked for again
        }
        *busy = vec![finals_core::montages::MAKES.into()];
        GIVE_WAY.store(false, Ordering::Relaxed);
        *MAKING.lock() = Some(String::new());
        Making(state.engine.saving.clone())
    };
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| roots.iter().for_each(|r| finals_core::montages::tidy(r)));
    let Some((root, (id, plan))) = roots.into_iter().find_map(|r| finals_core::montages::begin(&r, finals_core::clock::now_ms()).map(|m| (r, m))) else {
        drop(now);
        tell_montages(app); // one may have been given up
        return false;
    };
    *MAKING.lock() = Some(id.clone());
    tell_montages(app);
    let done = finals_core::montages::make(&root, &id, &plan, state.ours(), &|| GIVE_WAY.load(Ordering::Relaxed) || playing(&state));
    drop(now);
    tell_montages(app);
    // Its games' videos may go or be made smaller now.
    let _ = state.engine.tx.send(Command::LookForWork);
    done
}

/// As `Saving`, for a saved montage: other things ask it to give way. Its games'
/// videos are held by `montages::held`.
struct Making(Arc<Mutex<Vec<String>>>);

impl Drop for Making {
    fn drop(&mut self) {
        self.0.lock().clear();
        *MAKING.lock() = None;
    }
}

/// Makes a clip in the background with `make` (the file, its progress, and what
/// it asks before every frame), in the clips folder of `root`; one for Discord in
/// the folder for those (`fordiscord`). `same`: what tells it from every other, and
/// one for Discord that is still there is copied as it is, not made again.
#[allow(clippy::too_many_arguments)]
fn save_clip<F>(app: AppHandle, state: &AppState, saving: Saving, id: String, root: &std::path::Path, name: &str, discord: bool, same: u64, make: F) -> Result<(), String>
where
    F: FnOnce(&std::path::Path, &mut dyn FnMut(f32), &dyn Fn() -> bool) -> anyhow::Result<()> + Send + 'static,
{
    let dir = if discord { finals_core::fordiscord::folder(root) } else { root.join("clips") };
    if discord {
        finals_core::fordiscord::clear(root, finals_core::fordiscord::STAYS);
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let out = finals_core::export::unique_path(&dir, name);
    finals_core::clip::remove_unfinished(&dir);
    let status = state.engine.status.clone();
    let cancel = state.clip_cancel.clone();
    std::thread::spawn(move || {
        let ev = |progress| ClipEvent { id: id.clone(), discord, progress, path: None, copied: false, error: None, cancelled: false, paused: false };
        let last = std::cell::Cell::new(0.0f32);
        let stop = || cancel.load(Ordering::Relaxed);
        // Nothing is made while a game is recorded.
        let hold = || {
            let in_play = || status.lock().as_ref().is_some_and(|s| s.in_play);
            finals_core::clip::hold(&in_play, &stop, &|paused| {
                let _ = app.emit("clip", ClipEvent { paused, ..ev(last.get()) });
            })
        };
        let list = finals_core::settings::config_dir().join("discord-copies.json");
        let before = discord.then(|| finals_core::fordiscord::again(&list, same)).flatten();
        let (new, out) = (before.is_none(), before.unwrap_or(out));
        let res = if !new { Ok(()) } else { make(
            &out,
            &mut |p| {
                if (p - last.get()).abs() >= 0.01 {
                    last.set(p);
                    let _ = app.emit("clip", ev(p));
                }
            },
            &hold,
        ) };
        if discord && new && res.is_ok() {
            finals_core::fordiscord::note(&list, same, &out);
        }
        let done = match res {
            Ok(()) => {
                let copied = discord && {
                    let owner = app.webview_windows().values().next().and_then(|w| w.hwnd().ok()).map_or(0, |h| h.0 as isize);
                    finals_core::clip::copy_files(std::slice::from_ref(&out), owner).inspect_err(|e| log::warn!("copy clip: {e:#}")).is_ok()
                };
                ClipEvent { path: Some(out.to_string_lossy().into_owned()), copied, ..ev(1.0) }
            }
            Err(_) if stop() => ClipEvent { cancelled: true, ..ev(0.0) },
            Err(e) => {
                log::warn!("clip {id}: {e:#}");
                ClipEvent { error: Some(finals_core::export::said(&e)), ..ev(0.0) }
            }
        };
        // Only now: leaving waits for it, so the copy is on the clipboard too.
        drop(saving);
        let _ = app.emit("clip", done);
    });
    Ok(())
}

/// Which game's report the window shows (none: another page): its footage
/// isn't swapped for a smaller copy while it may be playing.
#[tauri::command]
fn showing_game(state: State<AppState>, id: Option<String>) {
    *state.engine.open.lock() = id;
}

#[tauri::command]
fn cancel_clip(state: State<AppState>) {
    state.clip_cancel.store(true, Ordering::Relaxed);
}

/// The title bar's close button (see `close_requested`).
#[tauri::command]
fn close_window(app: AppHandle, window: tauri::WebviewWindow) {
    close_requested(&app, &window);
}

/// What the player said to "close-asks". `keep`: go on in the tray and leave
/// once all is done; else leave now, and the rest waits for the next start.
#[tauri::command]
fn close_answer(app: AppHandle, window: tauri::WebviewWindow, keep: bool) {
    let st = app.state::<AppState>();
    if keep {
        // Nobody watches a game now: its video can be made smaller too.
        *st.engine.open.lock() = None;
        end_comparing(&app);
        hide_to_tray(&app, &window);
        let _ = st.engine.tx.send(Command::FinishThenLeave);
    } else if st.game_running.load(Ordering::Relaxed) {
        // The game was started meanwhile: it is recorded.
        hide_to_tray(&app, &window);
    } else {
        quit_app(&app, true);
    }
}

// What reads or saves reports works beside the window (`async`): on its own
// thread it stood still meanwhile, the longer the more games. The page sends
// what changes a report one after the other (`IN_ORDER` in ui/app.js).
#[tauri::command(async)]
fn ranked_history(state: State<AppState>) -> Result<Vec<finals_core::ranked::HistoryEntry>, String> {
    let mut all = state.folders()?.ranked_history();
    all.retain(|e| !state.is_going(&e.id));
    Ok(all)
}

/// The numbers of the Progress page.
#[tauri::command(async)]
fn progress(state: State<AppState>) -> Result<finals_core::progress::Progress, String> {
    let mut all = state.folders()?.sessions();
    let off: Vec<String> = state.going.lock().iter().filter(|(_, g)| g.what.uncounted()).map(|(id, _)| id.clone()).collect();
    all.retain(|s| !off.contains(&s.id));
    Ok(finals_core::progress::progress(&all))
}

#[tauri::command(async)]
fn list_sessions(state: State<AppState>) -> Result<Vec<SessionSummary>, String> {
    let games = state.folders()?.summaries();
    dial::played(&games); // TEMPORARY-DIAL
    Ok(games)
}

#[tauri::command(async)]
fn get_session(state: State<AppState>, id: String) -> Result<SessionView, String> {
    let (store, s) = state.report(&id)?;
    Ok(state.view(&store, s))
}

/// How a clip ends on the celebration, for the montage on the Highlights page.
#[tauri::command]
fn show_rules() -> finals_core::clipshow::Rules {
    finals_core::clipshow::RULES
}

/// How loud each of these stretches of sound files is (path, from and to in ms),
/// in dB. None: it's silent, or can't be read.
#[tauri::command(async)]
fn how_loud(state: State<AppState>, parts: Vec<(std::path::PathBuf, i64, i64)>) -> Vec<Option<f32>> {
    let ours = state.ours();
    let of = |(p, from, to): &(std::path::PathBuf, i64, i64)| if *to > *from && to - from <= 60_000 && ours(p) { finals_core::clip::loud(p, *from, *to) } else { Ok(None) };
    parts.iter().map(|p| of(p).unwrap_or_else(|e| { log::warn!("how loud: {}: {e:#}", p.0.display()); None })).collect()
}

/// Measures how loud the mic and comms of a game are, if that wasn't done yet
/// (an older game, opened), and says what they're played at. Not while a game
/// is played: the next time it's opened.
#[tauri::command(async)]
fn even_voices(state: State<AppState>, id: String) -> Result<std::collections::BTreeMap<&'static str, f32>, String> {
    let (store, real) = state.store_of(&id)?;
    let s = store.load_session(&real).map_err(|e| e.to_string())?;
    let status = state.engine.status.clone();
    let in_play = || status.lock().as_ref().is_some_and(|s| s.in_play);
    let on = state.settings.lock().same_level;
    if !on || in_play() || !finals_core::postmatch::footage_ready(&store, &s) {
        return Ok(finals_core::loudness::gains(&s, on));
    }
    let s = finals_core::loudness::keep(&store, &real, &in_play).map_err(|e| format!("{e:#}"))?;
    Ok(finals_core::loudness::gains(&s, on))
}

/// Loading-screen stills per map, for the games list.
#[tauri::command(async)]
fn map_art(state: State<AppState>) -> Result<std::collections::BTreeMap<String, finals_core::store::MapArt>, String> {
    Ok(state.folders()?.map_art())
}

/// The other folders with the same game, to ask about before it is deleted.
#[tauri::command(async)]
fn game_copies(state: State<AppState>, id: String) -> Result<Vec<finals_core::folders::GameCopy>, String> {
    Ok(state.folders()?.copies(&id))
}

/// `also`: the folders of its copies that go with it. Returns those where it
/// couldn't be deleted.
#[tauri::command(async)]
fn delete_session(state: State<AppState>, id: String, also: Vec<std::path::PathBuf>) -> Result<Vec<std::path::PathBuf>, String> {
    let saving = state.engine.saving.lock();
    state.going.lock().remove(&id);
    state.delete(&id, &Going { what: What::Game, also }, &saving)
}

/// Deleted on the page, with Undo still there. `what` None: it's back.
#[tauri::command]
fn delete_soon(state: State<AppState>, id: String, what: Option<What>, also: Vec<std::path::PathBuf>) {
    let mut going = state.going.lock();
    match what {
        Some(what) => going.insert(id, Going { what, also }),
        None => going.remove(&id),
    };
}

/// The same for just its video: the stats stay, and the saved highlights unless `saved`.
#[tauri::command(async)]
fn delete_video(state: State<AppState>, id: String, saved: bool, also: Vec<std::path::PathBuf>) -> Result<Vec<std::path::PathBuf>, String> {
    let saving = state.engine.saving.lock();
    state.going.lock().remove(&id);
    state.delete(&id, &Going { what: if saved { What::Saved } else { What::Video }, also }, &saving)
}

/// The same for its stats: the game stays on the list. `video`: that goes too.
#[tauri::command(async)]
fn delete_stats(state: State<AppState>, id: String, video: bool, also: Vec<std::path::PathBuf>) -> Result<Vec<std::path::PathBuf>, String> {
    let saving = state.engine.saving.lock();
    state.going.lock().remove(&id);
    state.delete(&id, &Going { what: if video { What::VideoStats } else { What::Stats }, also }, &saving)
}

/// Those of these games whose video may go now: not one being recorded, read or saved from.
fn free_to_clear(state: &AppState, ids: Vec<String>, saving: &[String]) -> Vec<String> {
    let live = live_id(state);
    let reading = finals_core::postmatch::reading_now().map(|(id, _)| id);
    ids.into_iter().filter(|id| lifecycle::delete_video_refused(id, live.as_deref(), reading.as_deref(), saving).is_none()).collect()
}

/// "Clear older videos": every highlight of these games is saved, then their videos go.
/// Returns how many did.
#[tauri::command(async)]
fn clear_videos(state: State<AppState>, ids: Vec<String>) -> Result<usize, String> {
    let saving = state.engine.saving.lock();
    let ids = free_to_clear(&state, ids, &saving);
    state.folders()?.in_use().clear_videos(&ids).map_err(|e| e.to_string())
}

/// What that would free, in bytes, and of how many games, for the question before it.
#[tauri::command(async)]
fn clear_frees(state: State<AppState>, ids: Vec<String>) -> Result<(u64, usize), String> {
    let ids = free_to_clear(&state, ids, &state.engine.saving.lock());
    state.folders()?.in_use().clear_frees(&ids).map_err(|e| e.to_string())
}

/// What `delete_video` would free, in bytes, for the question before it: without the
/// saved highlights, and with them.
#[tauri::command(async)]
fn video_frees(state: State<AppState>, id: String) -> Result<[u64; 2], String> {
    let (store, real) = state.store_of(&id)?;
    let frees = |saved| store.video_frees(&real, saved).map_err(|e| e.to_string());
    Ok([frees(false)?, frees(true)?])
}

/// Remove a report that can't be read (`Status::damaged`).
#[tauri::command(async)]
fn remove_damaged(state: State<AppState>, id: String) -> Result<(), String> {
    let saving = state.engine.saving.lock();
    if let Some(why) = lifecycle::delete_refused(&id, live_id(&state).as_deref(), &saving) {
        return Err(why.into());
    }
    state.folders()?.in_use().remove_damaged(&id).map_err(|e| e.to_string())?;
    // What it held back can go now.
    let _ = state.engine.tx.send(Command::LookForWork);
    Ok(())
}

/// Keep a game (the storage limit never takes its footage), or stop keeping it.
#[tauri::command(async)]
fn keep_game(state: State<AppState>, id: String, keep: bool) -> Result<(), String> {
    if live_id(&state).as_deref() == Some(id.as_str()) {
        return Err("This game is still being recorded.".into());
    }
    let (store, real) = state.store_of(&id)?;
    store.set_kept(&real, keep).map_err(|e| e.to_string())?;
    if !keep {
        // Its video may be made smaller now.
        let _ = state.engine.tx.send(Command::LookForWork);
    }
    Ok(())
}

/// A highlight saved, or given a thumb up (1) or down (-1). `mine`: Save was pressed,
/// maybe before the app was told that it had been taken off.
#[tauri::command(async)]
fn mark_moment(state: State<AppState>, id: String, at_ms: i64, saved: bool, vote: i8, mine: Option<bool>) -> Result<(), String> {
    let (store, real) = state.store_of(&id)?;
    store.mark_moment(&real, at_ms, saved, vote).map_err(|e| e.to_string())?;
    if mine == Some(true) {
        store.mine(&real, at_ms).map_err(|e| e.to_string())?;
    }
    if !saved {
        // Its video may be made smaller now.
        let _ = state.engine.tx.send(Command::LookForWork);
    }
    Ok(())
}

/// The player's own name for a highlight; an empty one gives it the app's again.
#[tauri::command(async)]
fn name_moment(state: State<AppState>, id: String, at_ms: i64, name: String) -> Result<(), String> {
    let (store, real) = state.store_of(&id)?;
    store.name_moment(&real, at_ms, &name).map_err(|e| e.to_string())
}

/// Its replay was played: no corrections then means more than nobody looked.
#[tauri::command(async)]
fn replay_watched(state: State<AppState>, id: String) -> Result<(), String> {
    let (store, real) = state.store_of(&id)?;
    store.edit(&real, |s| {
        s.watched = true;
        Ok(())
    }).map(|_| ()).map_err(|e| e.to_string())
}

/// A change to a report by hand, and the report with it.
fn edit_report(state: &AppState, id: &str, change: impl FnOnce(&mut Session) -> anyhow::Result<()>) -> Result<SessionView, String> {
    let (store, real) = state.store_of(id)?;
    let (s, ()) = store.edit(&real, change).map_err(|e| e.to_string())?;
    Ok(state.view(&store, Session { id: id.into(), ..s }))
}

/// action: "remove" | "restore" | "confirm"
#[tauri::command(async)]
fn update_event(state: State<AppState>, session_id: String, event_id: u32, action: String) -> Result<SessionView, String> {
    edit_report(&state, &session_id, |s| finals_core::edit::update_event(s, event_id, &action).map_err(anyhow::Error::msg))
}

/// Name the other player of an elim/death by hand (None hands it back to
/// the automatic reads).
#[tauri::command(async)]
fn set_event_who(state: State<AppState>, session_id: String, event_id: u32, who: Option<String>) -> Result<SessionView, String> {
    edit_report(&state, &session_id, |s| finals_core::edit::set_event_who(s, event_id, who).map_err(anyhow::Error::msg))
}

/// RS going in and after a ranked game, entered by hand (None clears one).
/// The ranked games around it are worked out again.
#[tauri::command(async)]
fn set_ranked_rs(state: State<AppState>, session_id: String, before: Option<i32>, after: Option<i32>) -> Result<SessionView, String> {
    let ok = |v: Option<i32>| v.filter(|x| (0..=200_000).contains(x));
    edit_report(&state, &session_id, |s| {
        let r = s.ranked.get_or_insert_with(Default::default);
        r.rs_before_manual = ok(before);
        r.rs_after_manual = ok(after);
        r.reconcile();
        Ok(())
    })?;
    state.store_of(&session_id)?.0.heal_ranked();
    let (store, s) = state.report(&session_id)?;
    Ok(state.view(&store, s))
}

/// Add a manual elim/death/bookmark at a time (used from the replay viewer).
#[tauri::command(async)]
fn add_event(state: State<AppState>, session_id: String, t_ms: i64, kind: String) -> Result<SessionView, String> {
    edit_report(&state, &session_id, |s| finals_core::edit::add_event(s, t_ms, &kind).map(|_| ()).map_err(anyhow::Error::msg))
}

/// The number beside the app's name (`build.rs`); empty: none was given.
const BUILD: &str = env!("SHOWCASE_BUILD");

/// What made a copy for Discord: another version may make the same one differently.
const MADE_BY: &str = concat!(env!("CARGO_PKG_VERSION"), " build ", env!("SHOWCASE_BUILD"));

/// An icon on the desktop: there or not, after putting it there if asked. game: the one that starts the game too.
#[tauri::command]
fn desktop_icon(game: bool, add: bool) -> Result<bool, String> {
    if add {
        finals_core::desktop::add(game).map_err(|e| { log::warn!("no icon on the desktop: {e:#}"); "Windows didn't let Showcase put an icon on your desktop.".to_string() })?;
    }
    Ok(finals_core::desktop::there(game))
}

#[tauri::command]
fn get_build() -> &'static str {
    BUILD
}

/// None: the page says nothing about updates.
#[tauri::command]
fn get_update(state: State<AppState>) -> Option<updates::Page> {
    state.updates.as_ref().map(|u| u.page())
}

#[tauri::command]
fn check_update(state: State<AppState>) -> Result<(), String> {
    if state.game_running.load(Ordering::Relaxed) {
        return Err("Close THE FINALS first, then try again.".into());
    }
    if let Some(u) = &state.updates {
        u.look_now();
    }
    Ok(())
}

#[tauri::command]
fn install_update(state: State<AppState>) {
    if let Some(u) = &state.updates {
        u.install_now();
    }
}

/// To the version before (`goback`).
#[tauri::command(async)]
fn go_back(state: State<AppState>) -> Result<(), String> {
    state.updates.as_ref().map_or(Ok(()), |u| u.go_back().map_err(|e| format!("{e:#}")))
}

/// Someone uses the window: an update waits.
#[tauri::command]
fn window_used(state: State<AppState>) {
    if let Some(u) = &state.updates {
        u.used();
    }
}

#[tauri::command]
fn finish_session(state: State<AppState>) {
    let _ = state.engine.tx.send(Command::FinishSession);
}

/// "Read now": this waiting game before the others. `in_game`: the player was
/// asked, and wants it read while THE FINALS is open.
#[tauri::command]
fn read_now(state: State<AppState>, id: String, in_game: bool) {
    let _ = state.engine.tx.send(Command::ReadNow(id, in_game));
}

/// Whether "Read again" is offered for this game. Not for the second copy of
/// one: the line knows a game by its id alone.
#[tauri::command(async)]
fn can_read_again(state: State<AppState>, id: String) -> Result<bool, String> {
    let (store, s) = state.report(&id)?;
    Ok(state.store_of(&id)?.1 == id && finals_core::postmatch::can_read_again(&store, &s))
}

/// The player wants this finished game read again. The report stays as it is
/// until that is done.
#[tauri::command(async)]
fn read_again(state: State<AppState>, id: String) -> Result<SessionView, String> {
    let (store, real) = state.store_of(&id)?;
    if real != id {
        return Err("Showcase can't check this copy again.".into());
    }
    finals_core::postmatch::read_again(&store, &id).map_err(|e| e.to_string())?;
    let _ = state.engine.tx.send(Command::ReadAgain(id.clone(), store.root.clone()));
    get_session(state, id)
}

#[tauri::command]
fn add_live_bookmark(state: State<AppState>) {
    let _ = state.engine.tx.send(Command::Bookmark);
}

#[tauri::command]
fn start_overhead_test(state: State<AppState>) {
    let _ = state.engine.tx.send(Command::OverheadTest);
}

/// Not after all, or no further.
#[tauri::command]
fn stop_overhead_test(state: State<AppState>) {
    let _ = state.engine.tx.send(Command::OverheadStop);
}

/// "See the difference" (see `compare`). `closed` goes up when it's closed,
/// which ends one still being made; the lock is held while one is. With the
/// recordings folder it is in: another one may be in use by the time it closes.
#[derive(Default)]
struct Comparing {
    closed: std::sync::atomic::AtomicU64,
    piece: Mutex<Option<(std::path::PathBuf, finals_core::compare::Piece)>>,
}

#[derive(Serialize)]
struct Compared {
    id: String,
    /// The footage it's in, and where.
    path: std::path::PathBuf,
    from_ms: i64,
    len_ms: i64,
}

#[tauri::command(async)]
fn compare_open(state: State<AppState>, comparing: State<Comparing>) -> Result<Compared, String> {
    if state.game_running.load(Ordering::Relaxed) {
        return Err("Close THE FINALS first, then try again.".into());
    }
    let all = state.folders()?;
    let store = all.in_use();
    let p = finals_core::compare::pick(&store.list_sessions(), &|f| finals_core::shrink::as_recorded(&store.chunk_path(f)));
    let p = p.ok_or("None of your games are in full quality anymore. Check back right after your next one.")?;
    let p = finals_core::compare::on_a_frame(store, p).map_err(|e| {
        log::warn!("compare: {e:#}");
        "Your last game's video can't be opened."
    })?;
    // Not swapped for a smaller one meanwhile. The next page takes this back.
    *state.engine.open.lock() = Some(p.id.clone());
    *comparing.piece.lock() = Some((store.root.clone(), p.clone()));
    Ok(Compared { path: store.chunk_path(&p.file), id: p.id, from_ms: p.from_ms, len_ms: p.len_ms })
}

/// Its file saved that way. None: that is the recording itself.
#[tauri::command(async)]
fn compare_make(state: State<AppState>, comparing: State<Comparing>, save_as: finals_core::settings::SaveAs) -> Result<Option<std::path::PathBuf>, String> {
    let closed = comparing.closed.load(Ordering::Relaxed);
    let piece = comparing.piece.lock();
    let Some((root, p)) = piece.as_ref() else { return Err("Closed.".into()) };
    let stop = || comparing.closed.load(Ordering::Relaxed) != closed || state.game_running.load(Ordering::Relaxed);
    finals_core::compare::make(&Store { root: root.clone() }, p, save_as, &stop).map_err(|e| {
        log::warn!("compare: {e:#}");
        "This PC can't save a video this way.".into()
    })
}

#[tauri::command(async)]
fn compare_close(app: AppHandle) {
    end_comparing(&app);
}

fn end_comparing(app: &AppHandle) {
    let comparing = app.state::<Comparing>();
    comparing.closed.fetch_add(1, Ordering::Relaxed);
    if let Some((root, _)) = comparing.piece.lock().take() {
        finals_core::compare::clear(&root);
    }
}

#[derive(Serialize)]
struct FolderInfo {
    /// Free room on the drive the videos are on.
    free_gb: f32,
}

#[tauri::command(async)]
fn folder_info(state: State<AppState>) -> Result<FolderInfo, String> {
    let store = Store::new(&state.settings.lock().recordings_dir).map_err(|e| e.to_string())?;
    Ok(FolderInfo { free_gb: store.free_bytes().map_err(|e| format!("{e:#}"))? as f32 / 1e9 })
}

/// What takes up the space: the folder in use by what's in it, the folders
/// used before, and the drive.
#[derive(Serialize)]
struct SpaceInfo {
    parts: finals_core::space::Space,
    total: u64,
    older: u64,
    /// The extra pictures, in every folder: what switching them off deletes.
    extra: u64,
    free: u64,
    drive: u64,
}

#[tauri::command(async)]
fn space_info(state: State<AppState>) -> Result<SpaceInfo, String> {
    let (dir, older) = {
        let s = state.settings.lock();
        (s.recordings_dir.clone(), s.older_dirs.clone())
    };
    let store = Store::new(&dir).map_err(|e| e.to_string())?;
    let parts = finals_core::space::Space::of(&store);
    let older: Vec<_> = older.into_iter().filter(|d| d.is_dir()).map(|root| finals_core::space::Space::of(&Store { root })).collect();
    let extra = older.iter().map(|p| p.extra.bytes).sum::<u64>() + parts.extra.bytes;
    Ok(SpaceInfo { total: parts.total(), parts, older: older.iter().map(|p| p.total()).sum(), extra, free: store.free_bytes().map_err(|e| format!("{e:#}"))?, drive: finals_core::space::drive_bytes(&dir).map_err(|e| format!("{e:#}"))? })
}

#[derive(Serialize)]
struct FolderCheck {
    /// Its games that would lose their video to the storage limit.
    loses: usize,
    /// The videos there. None: a higher limit wouldn't keep them, the drive
    /// is full.
    used_gb: Option<f32>,
}

/// For the question before the limit counts in a folder. Without `cap_gb`: the
/// limit there is.
#[tauri::command(async)]
fn folder_check(state: State<AppState>, dir: std::path::PathBuf, cap_gb: Option<f32>) -> Result<FolderCheck, String> {
    let store = Store { root: dir };
    if !store.sessions_dir().is_dir() {
        return Ok(FolderCheck { loses: 0, used_gb: None });
    }
    let mut s = state.settings.lock().clone();
    s.storage_cap_gb = cap_gb.unwrap_or(s.storage_cap_gb);
    let cap = s.cap_bytes();
    let loses = |cap| store.over_limit(cap).map_err(|e| format!("{e:#}"));
    Ok(FolderCheck { loses: loses(cap)?, used_gb: (loses(u64::MAX / 2)? == 0).then(|| store.footage_bytes() as f32 / 1e9) })
}

/// Windows' window to pick a folder: where videos would go then. None: closed.
#[tauri::command(async)]
fn pick_folder(window: tauri::WebviewWindow, state: State<AppState>) -> Result<Option<std::path::PathBuf>, String> {
    let from = state.settings.lock().recordings_dir.clone();
    let owner = window.hwnd().map_err(|e| e.to_string())?.0 as isize;
    Ok(finals_core::folder::pick(owner, &from).map_err(|e| format!("{e:#}"))?.map(|p| finals_core::folder::for_videos(&p)))
}

fn screen_of(window: &tauri::WebviewWindow) -> String {
    window.primary_monitor().ok().flatten().map_or_else(|| "?".into(), |m| format!("{}x{} at {:.0}%", m.size().width, m.size().height, m.scale_factor() * 100.0))
}

/// Their own words and how the app does on this PC, in a small file on the
/// clipboard, to paste on Discord. Nothing is sent. Gives back where it is.
/// `pictures`: with what the video shows where they put something right.
#[tauri::command(async)]
fn copy_feedback(window: tauri::WebviewWindow, state: State<AppState>, words: String, pictures: Option<bool>) -> Result<std::path::PathBuf, String> {
    let owner = window.hwnd().map_err(|e| e.to_string())?.0 as isize;
    let words = dial::with(words); // TEMPORARY-DIAL
    let screen = screen_of(&window);
    let version = format!("{} build {}", window.app_handle().package_info().version, if BUILD.is_empty() { "?" } else { BUILD });
    let settings = state.settings.lock().clone();
    let speed = state.engine.status.lock().as_ref().and_then(|s| s.benchmark.clone());
    let games = state.folders()?.summaries();
    let pc = finals_core::feedback::Pc::now(screen, &settings.recordings_dir);
    let log = config_dir().join("logs").join("app.log");
    let file = finals_core::feedback::write(&config_dir(), &words, &version, &pc, &settings, speed.as_ref(), games, |id| state.report(id).ok(), &log).map_err(|e| format!("{e:#}"))?;
    let mut files = vec![file.clone()];
    // No video is opened while a game is played.
    if pictures == Some(true) && !state.engine.status.lock().as_ref().is_some_and(|s| s.in_play) {
        let games = state.folders()?.summaries();
        files.extend(finals_core::feedback::pictures(&config_dir(), games, |id| state.report(id).ok()));
    }
    finals_core::clip::copy_files(&files, owner).map_err(|e| format!("{e:#}"))?;
    Ok(file)
}

/// When the app last closed by itself, if nobody has answered yet (`crash.rs`).
#[tauri::command]
fn crashed() -> Option<i64> {
    finals_core::crash::asks(&config_dir()).map(|c| c.at_ms)
}

/// Writes the note about it and puts it on the clipboard, or, without `copy`,
/// doesn't ask again.
#[tauri::command(async)]
fn crash_note(window: tauri::WebviewWindow, state: State<AppState>, copy: bool) -> Result<(), String> {
    let dir = config_dir();
    if let Some(it) = finals_core::crash::asks(&dir).filter(|_| copy) {
        let owner = window.hwnd().map_err(|e| e.to_string())?.0 as isize;
        let screen = screen_of(&window);
        let settings = state.settings.lock().clone();
        let pc = finals_core::feedback::Pc::now(screen, &settings.recordings_dir);
        let text = finals_core::feedback::crash_note(&it, &pc, &settings, state.folders()?.summaries(), |id| state.report(id).ok());
        let file = finals_core::crash::write(&dir, &it, &text).map_err(|e| format!("{e:#}"))?;
        finals_core::clip::copy_files(&[file], owner).map_err(|e| format!("{e:#}"))?;
    }
    finals_core::crash::answered(&dir);
    Ok(())
}

#[tauri::command]
fn open_config_dir() -> Result<(), String> {
    std::process::Command::new("explorer").arg(config_dir()).spawn().map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn reveal_file(path: String) -> Result<(), String> {
    finals_core::export::show_in_folder(&path).map_err(|e| e.to_string())
}

fn single_instance(with_game: bool) -> bool {
    use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows::Win32::System::Threading::CreateMutexW;
    unsafe {
        let h = CreateMutexW(None, true, finals_core::identity::MUTEX);
        if let Err(e) = &h {
            // Not ours to open: a copy started as administrator has it.
            return e.code() != windows::Win32::Foundation::ERROR_ACCESS_DENIED.to_hresult();
        }
        // The handle is never closed: held for the life of the process.
        let first = GetLastError() != ERROR_ALREADY_EXISTS;
        first || h.is_ok_and(|lock| after_the_one_leaving(lock, with_game))
    }
}

/// The running copy may be closing: it still has recordings to read, for
/// minutes, and records no game any more. Then it's told to leave the rest,
/// and this copy takes over once it's gone (`lock`: the one-copy lock).
/// Started with the game, just after the last one closed, it can be here
/// before the running copy knows it's leaving: it's given a few seconds.
fn after_the_one_leaving(lock: windows::Win32::Foundation::HANDLE, with_game: bool) -> bool {
    use windows::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
    use windows::Win32::System::Threading::{EVENT_MODIFY_STATE, OpenEventW, SetEvent, WaitForSingleObject};
    let t = std::time::Instant::now();
    let mut leaving = false;
    // The event goes with the closing copy. Gone, and the lock still taken:
    // another start was first.
    while t.elapsed().as_millis() < lifecycle::LEAVE_MAX_MS as u128 {
        let Ok(ev) = (unsafe { OpenEventW(EVENT_MODIFY_STATE, false, finals_core::identity::LEAVING_EVENT) }) else {
            let early = with_game && !leaving && t.elapsed().as_millis() < lifecycle::MAY_LEAVE_MS as u128;
            if early {
                // The running copy stays for it, or, started with the PC, makes
                // way (each time round: it may be only just starting itself).
                signal_running_instance(finals_core::identity::GAME_COMING_EVENT);
            }
            match unsafe { WaitForSingleObject(lock, if early { 250 } else { 0 }) } {
                WAIT_TIMEOUT if early => continue,
                r => return r != WAIT_TIMEOUT,
            }
        };
        leaving = true;
        unsafe {
            let _ = SetEvent(ev);
            let _ = CloseHandle(ev);
            if WaitForSingleObject(lock, 500) != WAIT_TIMEOUT {
                log::info!("the copy that was closing has gone after {} ms", t.elapsed().as_millis());
                return true;
            }
        }
    }
    false
}

/// Closing: if the app is started again meanwhile, that copy records the
/// next game, so this one drops what it can.
fn listen_for_a_new_copy(hurry: Arc<AtomicBool>) {
    use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
    let Ok(ev) = (unsafe { CreateEventW(None, true, false, finals_core::identity::LEAVING_EVENT) }) else { return };
    let ev = ev.0 as usize;
    std::thread::spawn(move || {
        unsafe { WaitForSingleObject(windows::Win32::Foundation::HANDLE(ev as *mut _), INFINITE) };
        log::info!("started again while closing: leaving the reading for the new copy");
        NEW_COPY_WAITS.store(true, Ordering::Relaxed);
        hurry.store(true, Ordering::Relaxed);
    });
}

/// Shows the main window, creating it first if the app started in the tray
/// (the web view isn't loaded until someone opens it). Returns true if it
/// already existed. Not once the app is leaving: nothing works any more.
fn show_main(app: &AppHandle) -> bool {
    if LEAVING.load(Ordering::Relaxed) {
        return false;
    }
    leave_later(app, false);
    if let Some(u) = app.try_state::<AppState>().and_then(|st| st.updates.clone()) {
        u.used();
    }
    if !OPENED.swap(true, Ordering::Relaxed)
        && let Some(st) = app.try_state::<AppState>()
    {
        // Started with the PC only to finish the reading: not any more.
        let _ = st.engine.tx.send(Command::CatchUp(false));
        make_montages(app);
    }
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        tell_seen(app);
        return true;
    }
    if let Some(w) = make_window(app, |b| b) {
        let _ = w.set_focus();
    }
    false
}

fn make_window(app: &AppHandle, as_: impl FnOnce(WindowBuilder) -> WindowBuilder) -> Option<tauri::WebviewWindow> {
    let cfg = app.config().app.windows.iter().find(|w| w.label == "main")?;
    let made = tauri::WebviewWindowBuilder::from_config(app, cfg).and_then(|b| as_(b).build());
    made.inspect(fit_page).inspect_err(|e| log::error!("couldn't open the window: {e}")).ok()
}

type WindowBuilder<'a> = tauri::WebviewWindowBuilder<'a, tauri::Wry, AppHandle>;

/// After an update: as it was, and never in front of what the player does now.
fn come_back(app: &AppHandle, back: Back) {
    if back == Back::Tray {
        return leave_later(app, true);
    }
    OPENED.store(true, Ordering::Relaxed);
    let min = back == Back::Minimized;
    if let Some(w) = make_window(app, |b| b.focused(false).visible(!min).initialization_script("window.cameBack = true;"))
        && min
    {
        let _ = w.minimize();
    }
}

const SHOW_EVENT: windows::core::PCWSTR = finals_core::identity::SHOW_EVENT;

/// Another launch (Start menu, shortcut) signals the running instance to
/// show its window, whether or not one exists yet.
fn listen_for_show(app: AppHandle) {
    on_signal(SHOW_EVENT, move || {
        let a = app.clone();
        let _ = app.run_on_main_thread(move || {
            show_main(&a);
        });
    });
}

/// Does `f` each time another launch signals `event`.
fn on_signal(event: windows::core::PCWSTR, f: impl Fn() + Send + 'static) {
    use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
    let Ok(ev) = (unsafe { CreateEventW(None, false, false, event) }) else { return };
    let ev = ev.0 as usize;
    std::thread::spawn(move || loop {
        let h = windows::Win32::Foundation::HANDLE(ev as *mut _);
        unsafe { WaitForSingleObject(h, INFINITE) };
        f();
    });
}

/// Where the running copy leaves its process number: nobody has to look for it,
/// or open it, to name it. An old one is never used: this is only read while a
/// copy runs, and each writes its own as it starts.
fn number_file() -> std::path::PathBuf {
    config_dir().join("running.txt")
}

fn running_copy() -> Option<u32> {
    std::fs::read_to_string(number_file()).ok()?.trim().parse().ok()
}

/// The same to a copy that is only just starting (with the PC, say): it can't hear
/// it yet, and the click that was to open its window was lost. `before`: each time.
fn signal_once_heard(event: windows::core::PCWSTR, patience: std::time::Duration, before: impl Fn()) -> bool {
    let t = std::time::Instant::now();
    while !{
        before();
        signal_running_instance(event)
    } {
        if t.elapsed() >= patience {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    true
}

/// False: nobody listens for it.
fn signal_running_instance(event: windows::core::PCWSTR) -> bool {
    use windows::Win32::System::Threading::{EVENT_MODIFY_STATE, OpenEventW, SetEvent};
    unsafe {
        OpenEventW(EVENT_MODIFY_STATE, false, event).is_ok_and(|h| {
            let set = SetEvent(h).is_ok();
            let _ = windows::Win32::Foundation::CloseHandle(h);
            set
        })
    }
}

/// Started with the PC to finish the reading: leaves by itself once that's
/// done, or at once for THE FINALS, unless the player has opened it.
fn leave_when_caught_up(app: AppHandle, game_seen: Arc<AtomicBool>) {
    let next = move |app: &AppHandle| {
        let waiting = app.state::<AppState>().engine.waiting.load(Ordering::Relaxed);
        let game = game_seen.load(Ordering::Relaxed) || GAME_COMING.load(Ordering::Relaxed);
        lifecycle::catch_up_next(waiting, OPENED.load(Ordering::Relaxed), game)
    };
    std::thread::spawn(move || {
        while !LEAVING.load(Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(250));
            match next(&app) {
                CatchUp::GoOn => continue,
                CatchUp::Normal => return,
                _ => {}
            }
            // Looked at once more where the window opens too, so the two
            // can't cross.
            let (a, next) = (app.clone(), next.clone());
            let _ = app.run_on_main_thread(move || match next(&a) {
                CatchUp::Done => {
                    log::info!("all games read; leaving");
                    quit_app(&a, false);
                }
                CatchUp::GiveWay => {
                    log::info!("THE FINALS is starting; leaving the rest of the reading for later");
                    quit_app(&a, true);
                }
                _ => {}
            });
        }
    });
}

fn main() {
    // Only to see whether the graphics card copes: no log, no window.
    if finals_core::cardtry::asked(std::env::args()) {
        return;
    }
    finals_core::logging::init(Some(&config_dir().join("logs").join("app.log")));
    std::panic::set_hook(Box::new(|info| {
        log::error!("panic: {info}");
    }));
    let start = lifecycle::how_started(std::env::args());
    let with_game = start == lifecycle::Start::WithGame;
    // The Play shortcut: Steam starts the game the normal way (never as our child).
    if std::env::args().any(|a| a == lifecycle::PLAY_ARG) {
        if let Err(e) = std::process::Command::new("explorer").arg(lifecycle::STEAM_RUN_URL).spawn() {
            log::warn!("couldn't ask Steam to start the game: {e}");
        }
    }
    if !single_instance(with_game) {
        log::warn!("another instance is already running");
        // Started with the game while already open: the running copy records
        // it; never pop a window up over the game. Nor when the PC starts.
        if start == lifecycle::Start::ByHand {
            // Windows lets only the program in front bring up a window: that's this
            // one, which was just started, and it may hand that on.
            // Only to the running copy, by the number it left. One that is just
            // starting has left it by the time it hears.
            signal_once_heard(SHOW_EVENT, std::time::Duration::from_secs(15), || {
                if let Some(it) = running_copy() {
                    let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(it) };
                }
            });
        }
        return;
    }
    // For the next start, to hand the front on to this copy.
    let _ = std::fs::write(number_file(), std::process::id().to_string());
    let version = format!("{} build {}", env!("CARGO_PKG_VERSION"), if BUILD.is_empty() { "?" } else { BUILD });
    finals_core::crash::began(&config_dir(), &version, &config_dir().join("logs").join("app.log"));
    finals_core::logging::alone();
    log::info!("{} {} build {BUILD} starting", finals_core::identity::APP_NAME, env!("CARGO_PKG_VERSION"));

    finals_core::goback::settle(&config_dir(), env!("CARGO_PKG_VERSION"));
    let mut settings = Settings::load();
    let taken = settings.take_hud(&finals_core::folders::spare());
    if !Settings::path().exists() || taken && finals_core::settings::whole() {
        let _ = settings.save();
    }
    let started_at = std::time::Instant::now();

    tauri::Builder::default()
        // The window library would sign up for the raw keyboard and mouse. Nothing here uses that.
        .device_event_filter(tauri::DeviceEventFilter::Always)
        .plugin(updates::plugin())
        .register_asynchronous_uri_scheme_protocol("media", |ctx, req, responder| {
            let roots = ctx.app_handle().try_state::<AppState>().map(|s| s.roots());
            std::thread::spawn(move || match roots {
                Some((used, mut roots)) => {
                    roots.push(used);
                    responder.respond(media_response(&roots, &req))
                }
                None => responder.respond(tauri::http::Response::builder().status(503).body(Vec::new()).unwrap()),
            });
        })
        .setup(move |app| {
            let handle = app.handle().clone();
            let _ = std::fs::create_dir_all(&settings.recordings_dir);
            // Left where the app was killed while Settings showed one.
            app.manage(Comparing::default());
            for dir in settings.older_dirs.iter().chain([&settings.recordings_dir, &finals_core::folders::spare()]) {
                finals_core::compare::clear(dir);
                finals_core::fordiscord::clear(dir, finals_core::fordiscord::STAYS);
            }

            let h2 = handle.clone();
            let game_running = Arc::new(AtomicBool::new(false));
            let game_seen = Arc::new(AtomicBool::new(false));
            let (running_ev, seen_ev) = (game_running.clone(), game_seen.clone());
            let tray_says = Mutex::new(tray_text(false, false));
            let on_event: Arc<dyn Fn(EngineEvent) + Send + Sync> = Arc::new(move |ev| match ev {
                EngineEvent::Status(s) => {
                    let text = tray_text(s.leaving_soon, s.finishing);
                    let mut says = tray_says.lock();
                    if *says != text
                        && let Some(t) = h2.tray_by_id("main")
                    {
                        let _ = t.set_tooltip(Some(&text));
                        *says = text;
                    }
                    drop(says);
                    let _ = h2.emit("status", s);
                }
                EngineEvent::SessionSaved(id) => {
                    let _ = h2.emit("session-saved", id);
                }
                EngineEvent::GameClosed => {
                    // The engine has already finished the chunk and report.
                    running_ev.store(false, Ordering::Relaxed);
                    make_montages(&h2);
                    let h3 = h2.clone();
                    let _ = h2.run_on_main_thread(move || {
                        if lifecycle::on_game_closed(window_visible(&h3)) == AfterGame::LeaveLater {
                            leave_later(&h3, true);
                        }
                    });
                }
                EngineEvent::TimeToLeave => {
                    let h3 = h2.clone();
                    let _ = h2.run_on_main_thread(move || {
                        if !window_visible(&h3) {
                            log::info!("THE FINALS hasn't come back; leaving");
                            quit_app(&h3, false);
                        }
                    });
                }
                EngineEvent::TimeToUpdate => {
                    let h3 = h2.clone();
                    let _ = h2.run_on_main_thread(move || update_now(&h3));
                }
                EngineEvent::SessionUpdated(id) => {
                    let _ = h2.emit("session-updated", id);
                }
                EngineEvent::GameDetected => {
                    running_ev.store(true, Ordering::Relaxed);
                    seen_ev.store(true, Ordering::Relaxed);
                }
            });
            let eng = engine::start(settings.clone(), on_event);
            // `--overhead-test`: run the overhead test as soon as the game is up.
            if std::env::args().any(|a| a == "--overhead-test") {
                let _ = eng.tx.send(Command::OverheadTest);
            }
            let updates = Updates::new(&handle, eng.update.clone());
            finals_core::cardtry::watch(game_running.clone());
            app.manage(AppState { settings: Mutex::new(settings.clone()), engine: eng, clip_cancel: Arc::default(), mic_meter: Mutex::new(None), game_running, updates: updates.clone(), going: Mutex::default() });
            if let Some(u) = &updates {
                if with_game {
                    u.game_coming();
                }
                let (h, h2) = (handle.clone(), handle.clone());
                let side = move || {
                    let st = h.state::<AppState>();
                    updates::Side { switch_on: st.settings.lock().auto_update, game_running: st.game_running.load(Ordering::Relaxed) }
                };
                u.watch(side, move || window_visible(&h2));
            }
            // Started with the game but it never came up: leave rather than linger.
            if with_game {
                let (h4, game_seen) = (handle.clone(), game_seen.clone());
                std::thread::spawn(move || loop {
                    std::thread::sleep(std::time::Duration::from_secs(5));
                    let elapsed = started_at.elapsed().as_millis() as u64;
                    if lifecycle::should_give_up_waiting(true, elapsed, game_seen.load(Ordering::Relaxed)) {
                        log::info!("the game never started; leaving");
                        quit_app(&h4, false);
                        return;
                    }
                    if game_seen.load(Ordering::Relaxed) {
                        return;
                    }
                });
            }
            if start == lifecycle::Start::CatchUp {
                log::info!("started with the PC: finishing the reading, then leaving");
                CATCHING_UP.store(true, Ordering::Relaxed);
                let _ = app.state::<AppState>().engine.tx.send(Command::CatchUp(true));
                leave_when_caught_up(handle.clone(), game_seen);
            }
            listen_for_show(handle.clone());
            let h5 = handle.clone();
            on_signal(finals_core::identity::GAME_COMING_EVENT, move || {
                GAME_COMING.store(true, Ordering::Relaxed);
                if let Some(u) = &updates {
                    u.game_coming();
                }
                let _ = h5.state::<AppState>().engine.tx.send(Command::GameComing);
            });
            // Started with the game or the PC: tray only, no window (setup waits
            // for a hand start).
            match start {
                Start::ByHand => {
                    show_main(&handle);
                }
                Start::Updated(back) => come_back(&handle, back),
                Start::WithGame | Start::CatchUp => {}
            }

            // Tray
            let open = MenuItem::with_id(app, "open", &format!("Open {}", finals_core::identity::APP_NAME), true, None::<&str>)?;
            let finish = MenuItem::with_id(app, "finish", "End this recording", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &finish, &quit])?;
            let mut tray = TrayIconBuilder::with_id("main").tooltip(tray_text(false, false)).menu(&menu).show_menu_on_left_click(false);
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.on_menu_event(|app, e| match e.id.as_ref() {
                "open" => {
                    show_main(app);
                }
                "finish" => {
                    let st = app.state::<AppState>();
                    let _ = st.engine.tx.send(Command::FinishSession);
                }
                "quit" => quit_requested(app),
                _ => {}
            })
            .on_tray_icon_event(|tray, e| {
                if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                    show_main(tray.app_handle());
                }
            })
            .build(app)?;
            let _ = handle;
            Ok(())
        })
        .on_window_event(|window, event| {
            // Looked at again, as when it's opened from the tray.
            if let WindowEvent::Focused(true) = event {
                leave_later(window.app_handle(), false);
            }
            // Minimised and back come as a change of size.
            if let WindowEvent::Resized(_) | WindowEvent::Focused(_) = event {
                tell_seen(window.app_handle());
            }
            if let WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } = event
                && let Some(w) = window.app_handle().get_webview_window(window.label())
            {
                fit_page(&w);
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                if let Some(w) = window.app_handle().get_webview_window(window.label()) {
                    close_requested(window.app_handle(), &w);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_build,
            desktop_icon,
            get_status,
            export_info,
            export_game,
            make_clip,
            make_film,
            saved_montages,
            save_montage,
            drop_montage,
            copy_montage,
            cancel_clip,
            showing_game,
            get_settings,
            footage_rates,
            shrink_info,
            shrink_older,
            list_mics,
            mic_listen,
            save_settings,
            list_sessions,
            ranked_history,
            progress,
            close_window,
            close_answer,
            close_asked,
            get_session,
            show_rules,
            how_loud,
            even_voices,
            map_art,
            game_copies,
            delete_session,
            delete_stats,
            delete_soon,
            delete_video,
            video_frees,
            clear_videos,
            clear_frees,
            remove_damaged,
            keep_game,
            mark_moment,
            name_moment,
            replay_watched,
            update_event,
            set_event_who,
            add_event,
            set_ranked_rs,
            get_update,
            check_update,
            install_update,
            go_back,
            window_used,
            finish_session,
            add_live_bookmark,
            read_now,
            can_read_again,
            read_again,
            start_overhead_test,
            stop_overhead_test,
            folder_info,
            space_info,
            folder_check,
            compare_open,
            compare_make,
            compare_close,
            pick_folder,
            copy_feedback,
            crashed, crash_note,
            dial::dial_in, dial::dial_save, dial::dial_pick, // TEMPORARY-DIAL
            open_config_dir,
            reveal_file
        ])
        .run(tauri::generate_context!())
        .expect("error while running the app");
}

#[cfg(test)]
mod media_tests {
    use super::*;

    /// The page puts a file's size in its address (`?v=`), so a video made
    /// smaller isn't taken for the old one.
    #[test]
    fn a_video_plays_and_seeks_whatever_follows_its_name() {
        let root = std::env::temp_dir().join(format!("finals_media_{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a b.mp4"), b"0123456789").unwrap();
        let path = root.join("a b.mp4").to_string_lossy().replace('\\', "%5C").replace(':', "%3A").replace(' ', "%20");
        let get = |after: &str, range: &str| {
            let req = tauri::http::Request::builder().uri(format!("http://media.localhost/{path}{after}")).header("range", range).body(Vec::new()).unwrap();
            let r = media_response(std::slice::from_ref(&root), &req);
            (r.status().as_u16(), r.into_body())
        };
        for after in ["", "?v=80194768"] {
            assert_eq!(get(after, "bytes=0-"), (206, b"0123456789".to_vec()));
            assert_eq!(get(after, "bytes=4-6"), (206, b"456".to_vec()));
        }
        let _ = std::fs::remove_dir_all(&root);
    }


    #[test]
    fn ranges() {
        assert_eq!(parse_range("bytes=0-", 100), Some((0, 99)));
        assert_eq!(parse_range("bytes=10-19", 100), Some((10, 19)));
        assert_eq!(parse_range("bytes=90-200", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=-10", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=100-", 100), None);
        assert_eq!(parse_range("items=0-1", 100), None);
    }

    #[test]
    fn decodes_paths_and_serves_only_inside_root() {
        assert_eq!(percent_decode("C%3A%5CUsers%5Cme%20x.mp4"), r"C:\Users\me x.mp4");
        let root = std::env::temp_dir().join("fr_media_test");
        let _ = std::fs::create_dir_all(&root);
        let f = root.join("a.mp4");
        std::fs::write(&f, (0u8..=255).collect::<Vec<_>>()).unwrap();
        let enc = |p: &std::path::Path| p.to_string_lossy().bytes().map(|b| format!("%{b:02X}")).collect::<String>();
        let req = tauri::http::Request::builder().uri(format!("http://media.localhost/{}", enc(&f))).header("Range", "bytes=16-31").body(Vec::new()).unwrap();
        let other = std::env::temp_dir().join("fr_media_no_drive");
        let r = media_response(&[other, root.clone()], &req);
        assert_eq!(r.status(), 206);
        assert_eq!(r.body(), &(16u8..=31).collect::<Vec<_>>());
        assert_eq!(r.headers()["content-range"], "bytes 16-31/256");
        let outside = std::env::temp_dir().join("fr_media_outside.mp4");
        std::fs::write(&outside, b"x").unwrap();
        let req = tauri::http::Request::builder().uri(format!("http://media.localhost/{}", enc(&outside))).body(Vec::new()).unwrap();
        assert_eq!(media_response(&[root], &req).status(), 403);
    }
}

#[cfg(test)]
mod window_tests {
    use super::*;

    #[test]
    fn a_larger_window_shows_more_and_is_drawn_only_a_little_larger() {
        let at = |w: f64, h: f64| (zoom_for(w, h) * 100.0).round() as i64;
        // As it opens, a little smaller, and the smallest: as drawn.
        assert_eq!((at(1360.0, 860.0), at(1344.0, 851.0), at(1000.0, 640.0)), (100, 100, 100));
        // Full screen, and maximised above a taskbar.
        assert_eq!((at(1920.0, 1080.0), at(2560.0, 1440.0), at(2560.0, 1392.0), at(3840.0, 2160.0)), (105, 115, 115, 135));
        // Wide or tall alone isn't larger: what is short must still fit.
        assert_eq!((at(3440.0, 1440.0), at(2560.0, 860.0), at(1360.0, 1400.0)), (115, 100, 100));
        // The size it is drawn for is the one it opens with.
        let c: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let w = &c["app"]["windows"][0];
        assert_eq!((w["width"].as_f64(), w["height"].as_f64()), (Some(DRAWN_FOR.0), Some(DRAWN_FOR.1)));
    }

    #[test]
    fn a_click_while_the_first_copy_still_starts_opens_its_window() {
        use std::time::Duration;
        let name: Vec<u16> = format!("Local\\ft-test-show-{}\0", std::process::id()).encode_utf16().collect();
        let addr = name.as_ptr() as usize;
        let event = windows::core::PCWSTR(name.as_ptr());
        assert!(!signal_once_heard(event, Duration::from_millis(150), || {}), "nobody there at all");
        let (heard, hears) = std::sync::mpsc::channel();
        let first = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            on_signal(windows::core::PCWSTR(addr as *const u16), move || drop(heard.send(())));
        });
        assert!(signal_once_heard(event, Duration::from_secs(10), || {}));
        assert!(hears.recv_timeout(Duration::from_secs(5)).is_ok());
        first.join().unwrap();
    }
}
