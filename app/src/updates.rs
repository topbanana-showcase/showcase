//! The app updates itself: it looks for a newer version, downloads it in the
//! background and puts it in when nobody is playing and nothing is being done.
//!
//! The network part is Tauri's updater. It asks one address for one small file
//! (`latest.json`: the newest version, where its installer is, and that
//! installer's signature), downloads the installer, and refuses it unless it
//! was signed with our key for that very version. Address and key are in one
//! place, `plugins.updater` in `tauri.conf.json`; while they are empty nothing
//! here does anything and no request is made. Nothing is sent about the player.
//!
//! This is the only file that may use the network (`tests/safety_guard.rs`).
//! Based on the updater of Finals Replay 0.3.0 by QuentinSoftpaw.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use anyhow::{Context, bail, ensure};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tauri::plugin::TauriPlugin;
use tauri::{AppHandle, Emitter, Runtime, Url};
use tauri_plugin_updater::{Error, UpdaterExt};

use crate::lifecycle::{Back, WAIT_FOR_GAME_MS};

/// The first look is this long after the start, and the next ones this far
/// apart. Not while THE FINALS runs: then the look comes right after it.
const FIRST_LOOK: Duration = Duration::from_secs(20);
const LOOK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// After one that failed (no internet, say).
const LOOK_AGAIN: Duration = Duration::from_secs(30 * 60);
/// The longest an answer and a download may take.
const ASK_TIME: Duration = Duration::from_secs(30);
const GET_TIME: Duration = Duration::from_secs(20 * 60);
/// An open window nobody has touched for this long isn't in use.
pub const IDLE: Duration = Duration::from_secs(5 * 60);
/// A version whose installer was started and that still isn't there isn't tried
/// again by itself for this long: whatever stopped it would stop it again.
const TRY_AGAIN_MS: i64 = 24 * 60 * 60 * 1000;

// ------------------------------------------------------------- when

/// What goes on, as the engine sees it at one moment.
#[derive(Debug, Default, Clone, Copy)]
pub struct Now {
    /// A new version is downloaded and may go in by itself (`may_go`).
    pub ready: bool,
    /// THE FINALS runs, its menus included, or the benchmark waits for it.
    pub game: bool,
    /// A game is recorded, or something of one isn't safely on disk yet.
    pub recording: bool,
    /// A recording is read, made smaller, or its small pictures are made.
    pub working: bool,
    /// A video or a clip is being saved.
    pub saving: bool,
    /// See `in_use`.
    pub in_use: bool,
}

/// Whether the new version goes in now: that closes the app for a few seconds.
/// Work that is going on is finished first. Work that only waits its turn does
/// not count: the new version carries on with it.
pub fn may_install(n: Now) -> bool {
    n.ready && !(n.game || n.recording || n.working || n.saving || n.in_use)
}

/// Whether a downloaded version may go in as far as the player's wishes go:
/// `asked` for with "Update now", or by itself with the switch on, unless it
/// was tried just before (`tried`). Never with a game on its way.
fn may_go(asked: bool, switch_on: bool, tried: bool, game: bool) -> bool {
    !game && (asked || (switch_on && !tried))
}

/// Whether someone would notice: the window is open and was used a moment ago,
/// or something fills the whole screen (another game, a film). Who has clicked
/// "Update now" expects it.
fn in_use(window_open: bool, used_ago: Option<Duration>, full_screen: bool, asked: bool) -> bool {
    !asked && (full_screen || (window_open && used_ago.is_some_and(|t| t < IDLE)))
}

/// Windows' own answer to "is this a bad moment to show something?".
fn full_screen() -> bool {
    use windows::Win32::UI::Shell::{QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
    unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| [QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN, QUNS_PRESENTATION_MODE].contains(&s))
}

/// What the engine is told, for `Now`.
#[derive(Default)]
pub struct Signal {
    pub ready: AtomicBool,
    pub in_use: AtomicBool,
}

// ------------------------------------------------------------- what is remembered

/// `%APPDATA%\<app>\update.json`.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Note {
    /// The version the window last ran as.
    shown: String,
    /// The version whose installer was last started, and when.
    tried: String,
    tried_ms: i64,
}

impl Note {
    fn read(dir: &Path) -> Self {
        std::fs::read(dir.join("update.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    fn write(&self, dir: &Path) {
        let done = serde_json::to_vec(self).map_err(anyhow::Error::from).and_then(|b| crate::store::write_atomic(&dir.join("update.json"), &b));
        if let Err(e) = done {
            log::warn!("update.json: {e:#}");
        }
    }
    fn tried_lately(&self, version: &str, now_ms: i64) -> bool {
        self.tried == version && (0..TRY_AGAIN_MS).contains(&(now_ms - self.tried_ms))
    }
}

/// The window opens: is this another version than it last ran as? Only once,
/// and not for the first version that asks.
fn newly_updated(dir: &Path, version: &str) -> bool {
    let mut n = Note::read(dir);
    if n.shown == version {
        return false;
    }
    let before = std::mem::replace(&mut n.shown, version.into());
    n.write(dir);
    !before.is_empty()
}

// ------------------------------------------------------------- the network

/// Registered whether updates are on or not; by itself it does nothing. The
/// page has no permission to use it (`capabilities/default.json`).
pub fn plugin<R: Runtime>() -> TauriPlugin<R, tauri_plugin_updater::Config> {
    tauri_plugin_updater::Builder::new().build()
}

/// Our one address, or None while it or the key isn't filled in.
fn address(plugins: &std::collections::HashMap<String, serde_json::Value>) -> Option<Url> {
    let conf = plugins.get("updater")?;
    let [url] = conf["endpoints"].as_array()?.as_slice() else { return None };
    conf["pubkey"].as_str().filter(|k| !k.trim().is_empty())?;
    url.as_str()?.parse().ok()
}

/// The installer has to be where `latest.json` is.
fn same_place(a: &Url, b: &Url) -> bool {
    (a.scheme(), a.host_str(), a.port_or_known_default()) == (b.scheme(), b.host_str(), b.port_or_known_default())
}

/// The address is private: it stays out of the log.
fn plain(e: Error) -> anyhow::Error {
    match e {
        Error::Reqwest(e) => e.without_url().into(),
        e => e.into(),
    }
}

/// A version downloaded, its signature checked.
#[derive(Debug)]
pub struct Got {
    pub version: String,
    /// What `latest.json` said, from which the plugin installs.
    said: serde_json::Value,
    installer: Vec<u8>,
}

/// Looks for a newer version and downloads it. None: this is the newest, or
/// the newer one is `skip`.
pub async fn fetch<R: Runtime>(app: &AppHandle<R>, skip: Option<&str>) -> anyhow::Result<Option<Got>> {
    let home = address(&app.config().plugins.0).context("no address")?;
    let updater = app.updater_builder().timeout(ASK_TIME).build().map_err(plain)?;
    let Some(mut new) = updater.check().await.map_err(plain)? else { return Ok(None) };
    if skip == Some(new.version.as_str()) {
        return Ok(None);
    }
    ensure!(same_place(&home, &new.download_url), "its installer is on another server");
    new.timeout = Some(GET_TIME);
    let installer = new.download(|_, _| {}, || {}).await.map_err(plain)?;
    Ok(Some(Got { version: new.version, said: new.raw_json, installer }))
}

// ------------------------------------------------------------- at work

/// What Settings shows.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Page {
    /// The version that runs.
    now: String,
    state: PageState,
    /// The one that is ready.
    version: Option<String>,
    asked: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum PageState {
    #[default]
    Idle,
    /// The rest but `Ready` only after "Check now".
    Looking,
    Newest,
    Failed,
    Ready,
}

/// What `watch` is told each second.
pub struct Side {
    pub switch_on: bool,
    pub game_running: bool,
}

pub struct Updates {
    app: AppHandle,
    signal: Arc<Signal>,
    got: Mutex<Option<Got>>,
    page: Mutex<Page>,
    used: Mutex<Option<Instant>>,
    /// THE FINALS was being started then.
    coming: Mutex<Option<Instant>>,
    asked: AtomicBool,
    /// The one that is ready was tried a short while ago.
    tried: AtomicBool,
    look_now: AtomicBool,
}

impl Updates {
    /// None: there is no address, or this copy wasn't put here by the
    /// installer (a build run from its folder), which an update would leave
    /// as it is.
    pub fn new(app: &AppHandle, signal: Arc<Signal>) -> Option<Arc<Self>> {
        address(&app.config().plugins.0)?;
        if !std::env::current_exe().is_ok_and(|exe| exe.with_file_name("uninstall.exe").is_file()) {
            log::info!("updates: off, this copy isn't installed");
            return None;
        }
        let page = Page { now: app.package_info().version.to_string(), ..Default::default() };
        Some(Arc::new(Self {
            app: app.clone(),
            signal,
            got: Default::default(),
            page: Mutex::new(page),
            used: Default::default(),
            coming: Default::default(),
            asked: Default::default(),
            tried: Default::default(),
            look_now: Default::default(),
        }))
    }

    pub fn page(&self) -> Page {
        self.page.lock().clone()
    }

    fn show(&self, change: impl FnOnce(&mut Page)) {
        let mut p = self.page.lock();
        let before = p.clone();
        change(&mut p);
        if *p != before {
            let _ = self.app.emit("update", p.clone());
        }
    }

    /// The version that runs, the first time the window asks after an update.
    pub fn newly_updated(&self) -> Option<String> {
        let now = self.page().now;
        newly_updated(&crate::settings::config_dir(), &now).then_some(now)
    }

    /// Someone does something in the window, or watches a video there.
    pub fn used(&self) {
        *self.used.lock() = Some(Instant::now());
    }

    /// THE FINALS is being started; it isn't running yet.
    pub fn game_coming(&self) {
        *self.coming.lock() = Some(Instant::now());
    }

    fn coming(&self) -> bool {
        self.coming.lock().is_some_and(|t| t.elapsed() < Duration::from_millis(WAIT_FOR_GAME_MS))
    }

    /// "Check now".
    pub fn look_now(&self) {
        if self.got.lock().is_none() {
            self.show(|p| p.state = PageState::Looking);
            self.look_now.store(true, Ordering::Relaxed);
        }
    }

    /// "Update now": as soon as what goes on is finished, window or not.
    pub fn install_now(&self) {
        self.asked.store(true, Ordering::Relaxed);
        self.show(|p| p.asked = true);
    }

    /// Looked at once more just before the app closes for it.
    pub fn still_fine(&self, window_open: bool) -> bool {
        !self.coming() && !self.in_use(window_open)
    }

    fn in_use(&self, window_open: bool) -> bool {
        in_use(window_open, self.used.lock().map(|t| t.elapsed()), full_screen(), self.asked.load(Ordering::Relaxed))
    }

    /// Tells the engine how things stand on this side.
    fn tell_engine(&self, s: &Side, window_open: &dyn Fn() -> bool) {
        let (asked, tried) = (self.asked.load(Ordering::Relaxed), self.tried.load(Ordering::Relaxed));
        let ready = self.got.lock().is_some() && may_go(asked, s.switch_on, tried, s.game_running || self.coming());
        self.signal.in_use.store(ready && self.in_use(window_open()), Ordering::Relaxed);
        self.signal.ready.store(ready, Ordering::Relaxed);
    }

    /// Looks and downloads at the right moments, for as long as the app runs.
    pub fn watch(self: &Arc<Self>, side: impl Fn() -> Side + Send + 'static, window_open: impl Fn() -> bool + Send + 'static) {
        let me = self.clone();
        std::thread::spawn(move || {
            let mut next = Instant::now() + FIRST_LOOK;
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let s = side();
                me.tell_engine(&s, &window_open);
                let by_hand = me.look_now.swap(false, Ordering::Relaxed);
                let due = s.switch_on && Instant::now() >= next && !s.game_running && !me.coming();
                if me.got.lock().is_some() || !(by_hand || due) {
                    continue;
                }
                if by_hand {
                    me.show(|p| p.state = PageState::Looking);
                }
                let found = me.get(by_hand, &|| side().game_running);
                next = Instant::now() + if found.is_ok() { LOOK_EVERY } else { LOOK_AGAIN };
                match found {
                    Ok(Some(got)) => {
                        log::info!("version {} is ready", got.version);
                        let tried = Note::read(&crate::settings::config_dir()).tried_lately(&got.version, crate::clock::now_ms());
                        me.tried.store(tried, Ordering::Relaxed);
                        me.show(|p| (p.state, p.version) = (PageState::Ready, Some(got.version.clone())));
                        *me.got.lock() = Some(got);
                    }
                    Ok(None) => me.show(|p| p.state = if by_hand { PageState::Newest } else { PageState::Idle }),
                    Err(e) => {
                        log::warn!("looking for a new version: {e:#}");
                        me.show(|p| p.state = if by_hand { PageState::Failed } else { PageState::Idle });
                    }
                }
            }
        });
    }

    /// Given up at once when THE FINALS starts: its connection is the game's.
    fn get(&self, by_hand: bool, game: &dyn Fn() -> bool) -> anyhow::Result<Option<Got>> {
        let note = Note::read(&crate::settings::config_dir());
        let skip = (!by_hand && note.tried_lately(&note.tried, crate::clock::now_ms())).then_some(note.tried);
        let (tx, rx) = std::sync::mpsc::channel();
        let app = self.app.clone();
        let task = tauri::async_runtime::spawn(async move {
            let _ = tx.send(fetch(&app, skip.as_deref()).await);
        });
        loop {
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(found) => return found,
                Err(RecvTimeoutError::Timeout) if game() => {
                    task.abort();
                    bail!("THE FINALS was started");
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => bail!("it stopped half-way"),
            }
        }
    }

    /// Starts the installer and ends the app, which the installer then starts
    /// again (`back`). Only comes back if that didn't work. Everything has to
    /// be saved by now.
    pub fn install(&self, back: Back) -> anyhow::Result<()> {
        let got = self.got.lock().take().context("nothing to install")?;
        let dir = crate::settings::config_dir();
        Note { tried: got.version.clone(), tried_ms: crate::clock::now_ms(), ..Note::read(&dir) }.write(&dir);
        // Left to itself the plugin starts the app again with whatever this copy
        // was started with. After "Play THE FINALS" that would start the game.
        let args = ["/R", "/ARGS"].into_iter().chain(back.args().iter().copied());
        let updater = self.app.updater_builder().restart_after_install(false).installer_args(args).build().map_err(plain)?;
        let new = updater.restore_update(got.said).map_err(plain)?.context("it isn't newer")?;
        log::info!("version {} goes in", got.version);
        new.install(got.installer).map_err(plain)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plugins(address: serde_json::Value, key: &str) -> std::collections::HashMap<String, serde_json::Value> {
        [("updater".to_string(), serde_json::json!({ "endpoints": address, "pubkey": key }))].into()
    }

    #[test]
    fn it_goes_in_only_when_nothing_goes_on() {
        let fine = Now { ready: true, ..Default::default() };
        assert!(may_install(fine));
        assert!(!may_install(Now::default()), "there is nothing to install");
        for (why, n) in [
            ("THE FINALS runs", Now { game: true, ..fine }),
            ("a game is recorded", Now { recording: true, ..fine }),
            ("a game is read or made smaller", Now { working: true, ..fine }),
            ("a clip is saved", Now { saving: true, ..fine }),
            ("someone uses the window", Now { in_use: true, ..fine }),
        ] {
            assert!(!may_install(n), "{why}");
        }
    }

    #[test]
    fn an_open_window_counts_until_it_has_been_left_alone() {
        let (just, long) = (Some(Duration::from_secs(20)), Some(IDLE));
        assert!(in_use(true, just, false, false));
        assert!(!in_use(true, long, false, false));
        assert!(!in_use(true, None, false, false), "opened by the last update, and nobody came");
        assert!(!in_use(false, just, false, false), "it's in the tray");
        assert!(in_use(false, long, true, false), "another game fills the screen");
        assert!(!in_use(true, just, true, true), "Update now was clicked");
    }

    #[test]
    fn the_switch_and_update_now_decide() {
        assert!(may_go(false, true, false, false));
        assert!(!may_go(false, false, false, false), "the switch is off");
        assert!(may_go(true, false, false, false), "but it was asked for");
        assert!(!may_go(false, true, true, false), "it was tried just before");
        assert!(may_go(true, true, true, false));
        assert!(!may_go(true, true, false, true), "a game goes first whatever was clicked");
    }

    #[test]
    fn without_an_address_and_a_key_there_are_no_updates() {
        use serde_json::json;
        let url = "https://example.com/x/latest.json";
        assert_eq!(address(&plugins(json!([url]), "key")).unwrap().as_str(), url);
        assert_eq!(address(&plugins(json!([]), "key")), None);
        assert_eq!(address(&plugins(json!([url]), " ")), None);
        assert_eq!(address(&plugins(json!([url, url]), "key")), None, "only ever one");
        assert_eq!(address(&Default::default()), None);
    }

    #[test]
    fn the_installer_comes_from_our_own_server() {
        let at = |s: &str| s.parse::<Url>().unwrap();
        let home = at("https://a.example/secret/latest.json");
        assert!(same_place(&home, &at("https://a.example/files/x.exe")));
        for other in ["http://a.example/x.exe", "https://b.example/x.exe", "https://a.example:444/x.exe", "https://a.example.evil.org/x.exe"] {
            assert!(!same_place(&home, &at(other)), "{other}");
        }
    }

    /// The real settings, as they are filled in or not: all of it or nothing.
    /// Without the key an installer can't be signed; without the .sig there is
    /// nothing to publish.
    #[test]
    fn the_address_the_key_and_the_signing_go_together() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let u = &conf["plugins"]["updater"];
        let on = !u["endpoints"].as_array().unwrap().is_empty();
        assert_eq!(!u["pubkey"].as_str().unwrap().is_empty(), on);
        assert_eq!(conf["bundle"]["createUpdaterArtifacts"].as_bool().unwrap(), on);
        assert_eq!(address(&serde_json::from_value(conf["plugins"].clone()).unwrap()).is_some(), on);
        assert_eq!(u["windows"]["installMode"], "passive");
        assert_eq!(u["requireSignedVersion"], true, "an old installer can't pass as a new one");
    }

    #[test]
    fn the_version_is_the_same_in_both_places() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(conf["version"], env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn the_update_is_mentioned_once() {
        let dir = std::env::temp_dir().join(format!("finals_update_note_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!newly_updated(&dir, "0.3.0"), "the first version that asks");
        assert!(!newly_updated(&dir, "0.3.0"));
        // Its installer was started; what was shown stays noted.
        Note { tried: "0.3.1".into(), tried_ms: 1_000, ..Note::read(&dir) }.write(&dir);
        assert!(newly_updated(&dir, "0.3.1"));
        assert!(!newly_updated(&dir, "0.3.1"));
        let n = Note::read(&dir);
        assert!(n.tried_lately("0.3.1", 2_000) && !n.tried_lately("0.3.2", 2_000));
        assert!(!n.tried_lately("0.3.1", 1_000 + TRY_AGAIN_MS), "the next day it may");
        assert!(!n.tried_lately("0.3.1", 0), "the clock was put back");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
