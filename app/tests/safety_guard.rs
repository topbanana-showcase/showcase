//! Anti-cheat guard. The app may only list processes, find windows and capture
//! a window the way OBS's Window Capture does. Anything that opens, reads,
//! hooks, traces or sends input to another process fails the build here, as
//! does a Windows-startup entry. If one of these ever looks necessary, stop and
//! talk it through first: priority #1 is that nobody gets banned.
//!
//! One exception, since 2026-12-22, with the owner's yes: src/startup.rs may
//! keep one start entry, for this user only, while the player's switch is on
//! (it's off by default) AND a game waits to be read, so that reading can be
//! finished after the PC was turned off. Started that way the app reads, never
//! records, leaves at once for THE FINALS, and closes itself. The uninstaller's
//! two lines that take the entry away (under the app's name and the one it had
//! until 2026-12-22) are allowed too. Nothing else is: no other file, and no
//! autostart plugin.
//!
//! The network, since 2026-12-23, at the owner's request: src/updates.rs may ask
//! one address of ours for a newer version of the app and download it, through
//! Tauri's updater, which checks its signature. Never while THE FINALS runs.
//! Nothing else in the app may reach the network, nor may the page.

use std::path::{Path, PathBuf};

const FORBIDDEN: &[&str] = &[
    "OpenProcess", "ReadProcessMemory", "WriteProcessMemory", "VirtualAllocEx", "CreateRemoteThread",
    "SetWindowsHookEx", "SendInput", "keybd_event", "mouse_event", "RegisterHotKey", "GetAsyncKeyState",
    "StartTrace", "EnableTraceEx", "OpenTrace", "ProcessTrace", "DebugActiveProcess", "NtQueryInformationProcess",
    "SetWinEventHook", "UpdateLayeredWindow", "WS_EX_TOPMOST",
    // Which window is in front and what it says: the app asks only about its own.
    "GetForegroundWindow", "GetGUIThreadInfo", "GetWindowText",
    "VirtualProtect", "GetModuleHandle", "transmute", "SetWindowDisplayAffinity",
    "CurrentVersion\\Run", "CurrentVersion\\\\Run",
    // Input through window messages, always-on-top, and other routes into a process.
    "PostMessage", "SendMessage", "SetWindowPos", "HWND_TOPMOST", "NtOpenProcess", "ZwOpenProcess",
    "NtReadVirtualMemory", "Module32First", "TH32CS_SNAPMODULE", "DuplicateHandle", "PROCESS_VM_READ",
    // Windows functions looked up by name, so that no list shows them, and code of the processor's own.
    "GetProcAddress", "LoadLibrary", "libloading", "asm!", "link!(", "windows_link", "raw-dylib",
    // Keys and mouse, other threads, and what looks into programs.
    "AttachThreadInput", "RegisterRawInputDevices", "GetKeyState", "GetKeyboardState", "SetCursorPos", "OpenThread", "NtQuerySystemInformation", "MiniDumpWriteDump",
    // A window that lies over the game or hides from recordings, and ready-made menu items that press keys.
    "WS_EX_LAYERED", "WS_EX_TRANSPARENT", "always_on_top", "set_ignore_cursor_events", "content_protected", "PredefinedMenuItem", "DeviceEventFilter::Never", "DeviceEventFilter::Unfocused",
    // More rights, or somebody else's; and a handler that Windows calls when a program crashes.
    "OpenProcessToken", "OpenThreadToken", "AdjustTokenPrivileges", "DuplicateToken", "ImpersonateLoggedOnUser", "SeDebugPrivilege", "LogonUser", "CreateProcessAsUser", "SetUnhandledExceptionFilter", "WerRegister",
    // The front only ever goes to the running copy, by its number.
    "ASFW_ANY",
];

/// Where Windows keeps start entries. Only src/startup.rs may name it.
const RUN_KEY: &str = "CurrentVersion\\Run";

/// Cargo.toml must not enable these (tracing, input, or a startup plugin).
const FORBIDDEN_FEATURES: &[&str] = &["Diagnostics_Etw", "Diagnostics_Debug", "ProcessSnapshotting", "UI_Accessibility", "Input_KeyboardAndMouse", "autostart"];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn source_never_touches_the_game() {
    let mut files = Vec::new();
    rust_files(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    assert!(!files.is_empty());
    let mut hits = Vec::new();
    for f in &files {
        let text = std::fs::read_to_string(f).unwrap();
        let start_entry = f.ends_with("src/startup.rs");
        for bad in FORBIDDEN {
            if text.contains(bad) && !(start_entry && *bad == RUN_KEY) {
                hits.push(format!("{} uses {bad}", f.display()));
            }
        }
    }
    assert!(hits.is_empty(), "forbidden near the game:\n{}", hits.join("\n"));
}

/// The number of the sign-in (crash.rs) is asked of the app's own token, by the number
/// that always means it. That can't point at another program.
#[test]
fn only_its_own_sign_in_is_asked_for() {
    let mut files = Vec::new();
    rust_files(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    for f in &files {
        let text = code(&std::fs::read_to_string(f).unwrap());
        let n = usize::from(f.ends_with("src/crash.rs"));
        for (what, all) in [("GetTokenInformation(own, ", n), ("GetTokenInformation(", n), ("let own = windows::Win32::Foundation::HANDLE(-4isize as *mut _);", n), ("HANDLE(-", n)] {
            assert_eq!(text.matches(what).count(), all, "{}: {what}", f.display());
        }
    }
}

#[test]
fn build_never_pulls_in_tracing_or_input() {
    let toml = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
    let hits: Vec<_> = FORBIDDEN_FEATURES.iter().filter(|f| toml.contains(*f)).collect();
    assert!(hits.is_empty(), "Cargo.toml enables {hits:?}");
}

/// A function of Windows declared by hand gets past the list above: only these two are.
#[test]
fn windows_functions_come_from_the_windows_library() {
    let own = "unsafe extern \"system\" {\n    fn SetErrorMode(mode: u32) -> u32;\n    fn QueryUnbiasedInterruptTime(t: *mut u64) -> i32;\n}";
    let mut files = Vec::new();
    rust_files(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    for f in &files {
        let mut text = std::fs::read_to_string(f).unwrap().replace("\r\n", "\n");
        if f.ends_with("src/cardtry.rs") {
            assert_eq!(text.matches(own).count(), 1);
            text = text.replacen(own, "", 1);
        }
        for (i, _) in text.match_indices("extern \"") {
            let rest = text[i..].splitn(3, '"').nth(2).unwrap();
            assert!(!rest.trim_start().starts_with('{'), "{} declares functions by hand", f.display());
        }
    }
}

/// No file of the game is ever opened, and its folders aren't looked for (the owner, 1 January:
/// "take it out"). Nothing in the source, comments and tests too, may name one of its files or
/// folders, the folder of Windows its settings are in, where Steam puts games, or a way to ask
/// Windows from where a program runs.
#[test]
fn the_games_files_and_folders_are_never_named() {
    let bad = [
        // Its settings and saves.
        "embarkoption", "gameusersettings", "savegames", "windowsclient", "gameplayoption", ".sav\"", ".ini\"", "join(\"discovery", "discovery\\", "discovery/", "join(\"saved",
        // Where they are.
        "localappdata", "data_local_dir", "local_data_dir", "cache_dir(",
        // Where it's installed.
        "steamapps", "libraryfolders", "steampath", "valve", "program files", "programfiles", "folderid_program",
        // From where a program runs.
        "queryfullprocessimagename", "getmodulefilename", "getprocessimagefilename", "module32", ".exe()",
    ];
    let app = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = vec![app.join("build.rs")];
    rust_files(&app.join("src"), &mut files);
    let hits: Vec<_> = files.iter().flat_map(|f| {
        let text = std::fs::read_to_string(f).unwrap().to_lowercase();
        bad.iter().filter(|b| text.contains(**b)).map(|b| format!("{} names {b}", f.display())).collect::<Vec<_>>()
    }).collect();
    assert!(hits.is_empty(), "{hits:#?}");
    // Where things are on the screen comes from the picture and the app's own settings alone.
    let layout = std::fs::read_to_string(app.join("src/layout.rs")).unwrap();
    for read in ["fs::", "File::", "OpenOptions", "env::", "PathBuf"] {
        assert!(!code(&layout).contains(read), "layout.rs: {read}");
    }
}

/// Our copies of other people's libraries neither: tao pressed a made-up ALT key
/// when Windows wouldn't bring the window to the front, and muda Ctrl+C and the like
/// for ready-made menu items, into whatever was there. The ones it's built with have
/// to be ours. What all the other libraries bring along shows in the finished program:
/// devtest/tools/exe-imports.mjs, which ship.ps1 runs.
#[test]
fn our_copies_of_libraries_press_no_keys() {
    let app = Path::new(env!("CARGO_MANIFEST_DIR"));
    let lock = std::fs::read_to_string(app.join("Cargo.lock")).unwrap().replace("\r\n", "\n");
    for name in ["tao", "muda", "windows-capture"] {
        let mut files = Vec::new();
        rust_files(&app.join("vendor").join(name), &mut files);
        assert!(!files.is_empty(), "no copy of {name}");
        let used: Vec<_> = lock.split("[[package]]").filter(|p| p.contains(&format!("\nname = \"{name}\"\n"))).collect();
        assert!(used.len() == 1 && !used[0].contains("source ="), "{name} isn't our copy: {used:?}");
    }
    let mut files = Vec::new();
    rust_files(&app.join("vendor"), &mut files);
    let bad = [
        "SendInput", "INPUT_KEYBOARD", "keybd_event", "mouse_event", "SetWindowsHookEx", "SetWinEventHook", "RegisterHotKey", "AttachThreadInput", "OpenProcess", "ReadProcessMemory",
        "WriteProcessMemory", "VirtualAllocEx", "CreateRemoteThread", "OpenThread", "StartTrace", "MiniDumpWriteDump",
    ];
    let hits: Vec<_> = files.iter().filter(|f| {
        let text = std::fs::read_to_string(f).unwrap();
        bad.iter().any(|b| text.contains(b))
    }).collect();
    assert!(hits.is_empty(), "{hits:?}");
}

/// The build looks at the finished program too, before it goes anywhere.
#[test]
fn the_build_checks_the_finished_program() {
    let app = Path::new(env!("CARGO_MANIFEST_DIR"));
    let ship = std::fs::read_to_string(app.join("ship.ps1")).unwrap();
    let (built, checked, copied) = (ship.find("cargo build --release"), ship.find("exe-imports.mjs"), ship.find("Copy-Item target"));
    assert!(built.is_some() && built < checked && checked < copied, "ship.ps1 doesn't check the program");
    let tool = std::fs::read_to_string(app.join("../devtest/tools/exe-imports.mjs")).unwrap();
    for name in ["OpenProcess", "ReadProcessMemory", "WriteProcessMemory", "VirtualAllocEx", "CreateRemoteThread", "SetWindowsHook", "SetWinEventHook", "StartTrace", "RegisterHotKey", "SendInput"] {
        assert!(tool.contains(&format!("\"{name}\"")), "{name} isn't looked for");
    }
}

/// The window library signs up for the raw keyboard and mouse unless it's told not to.
#[test]
fn no_raw_keyboard_or_mouse() {
    let main = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join("main.rs")).unwrap();
    assert!(code(&main).contains(".device_event_filter(tauri::DeviceEventFilter::Always)"));
}

/// The page may only do what it does: hear the app, ask its version, and move, size and
/// close its own window. No menus, no tray, nothing of another window.
#[test]
fn the_page_has_no_rights_it_doesnt_use() {
    let text = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("capabilities").join("default.json")).unwrap();
    let all: serde_json::Value = serde_json::from_str(&text).unwrap();
    let rights: Vec<_> = all["permissions"].as_array().unwrap().iter().map(|p| p.as_str().unwrap()).collect();
    assert_eq!(rights, [
        "core:app:allow-version", "core:event:allow-listen", "core:event:allow-unlisten", "core:window:allow-set-fullscreen", "core:window:allow-minimize",
        "core:window:allow-toggle-maximize", "core:window:allow-close", "core:window:allow-start-dragging", "core:window:allow-internal-toggle-maximize",
    ]);
}

/// The game's own sound track comes from Windows' audio engine (process
/// loopback), given the game's process ID as a number. No process handle,
/// no access rights, nothing opened on the game.
#[test]
fn game_sound_comes_from_the_audio_engine_by_process_id() {
    let audio = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join("audio.rs")).unwrap();
    assert!(audio.contains("VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK"));
    assert!(audio.contains("TargetProcessId: pid"));
    for bad in ["PROCESS_QUERY", "PROCESS_ALL_ACCESS", "PROCESS_ACCESS_RIGHTS", "GetProcessId", "Toolhelp", "find_process"] {
        assert!(!audio.contains(bad), "audio.rs uses {bad}");
    }
}

#[test]
fn guard_list_covers_messages_topmost_and_other_process_reads() {
    for name in [
        "PostMessage", "SendMessage", "SetWindowPos", "HWND_TOPMOST", "NtOpenProcess", "ZwOpenProcess",
        "NtReadVirtualMemory", "Module32First", "TH32CS_SNAPMODULE", "DuplicateHandle", "PROCESS_VM_READ",
    ] {
        assert!(FORBIDDEN.contains(&name), "{name} is not guarded");
    }
    assert!(FORBIDDEN_FEATURES.contains(&"autostart"));
}

#[test]
fn config_and_installer_never_add_startup_or_always_on_top() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    for (file, bad) in [
        ("tauri.conf.json", ["alwaysOnTop", r"CurrentVersion\Run"]),
        ("installer-hooks.nsh", ["alwaysOnTop", r"CurrentVersion\Run"]),
    ] {
        let text = std::fs::read_to_string(dir.join(file)).unwrap();
        // The uninstaller takes the app's own entry away.
        let text = UNINSTALL_LINES.iter().fold(text, |t, l| t.replacen(l, "", 1));
        for b in bad {
            assert!(!text.contains(b), "{file} contains {b}");
        }
    }
    let hooks = std::fs::read_to_string(dir.join("installer-hooks.nsh")).unwrap();
    let uninstall = hooks.split("NSIS_HOOK_POSTUNINSTALL").nth(1).unwrap();
    for line in UNINSTALL_LINES {
        assert_eq!(uninstall.matches(line).count(), 1, "uninstalling leaves the start entry behind");
    }
}

const UNINSTALL_LINES: [&str; 4] = [
    r#"DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Showcase""#,
    r#"DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "THE FINALS Showcase""#,
    r#"DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "THE FINALS Post Game""#,
    r#"DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Finals Tracker""#,
];

/// The start entry stays inside what was agreed: this user's, one value, and
/// only written by the engine, which asks `lifecycle::wants_start_entry` (its
/// test there, and the engine's own, cover the switch and the waiting game).
#[test]
fn the_start_entry_is_this_users_one_value() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let startup = std::fs::read_to_string(src.join("startup.rs")).unwrap();
    assert_eq!(startup.matches(RUN_KEY).count(), 1);
    // One place writes, and only under the app's own name: the old ones are
    // only ever taken away.
    assert_eq!(startup.matches("RegSetKeyValueW(").count(), 1);
    assert!(startup.contains("[(OLD_APP_NAMES[0], None), (OLD_APP_NAMES[1], None), (OLD_APP_NAMES[2], None), (APP_NAME, command)]"));
    for bad in ["HKEY_LOCAL_MACHINE", "RunOnce", "StartupApproved", "schtasks"] {
        assert!(!startup.contains(bad), "startup.rs uses {bad}");
    }
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    let users: Vec<_> = files.iter().filter(|f| !f.ends_with("src/startup.rs") && std::fs::read_to_string(f).unwrap().contains("WindowsRun")).collect();
    assert!(users.len() == 1 && users[0].ends_with("src/engine.rs"), "{users:?}");
    let s = finals_core::settings::Settings::default();
    assert!(!s.catch_up, "the switch is off until the player turns it on");
    use finals_core::lifecycle::wants_start_entry;
    assert!(wants_start_entry(true, true));
    assert!(!wants_start_entry(false, true) && !wants_start_entry(true, false) && !wants_start_entry(false, false));
}

/// The app starts nothing but itself and Windows' own Explorer: a second copy to
/// try the graphics card (`--try-card`, which ends with the app), itself again after an
/// update, Steam's own link to the game, a folder, and a saved file in its folder.
/// Each is here word for word; anything new has to be put here first.
const STARTS: [(&str, &str); 5] = [
    ("src/cardtry.rs", "let mut c = Command::new(&exe);\n        c.args([ARG, what]);"),
    ("src/main.rs", "std::env::current_exe().and_then(|exe| std::process::Command::new(exe).args(if game { Back::Tray } else { back }.args()).spawn())"),
    ("src/main.rs", "std::process::Command::new(\"explorer\").arg(config_dir()).spawn()"),
    ("src/main.rs", "std::process::Command::new(\"explorer\").arg(lifecycle::STEAM_RUN_URL).spawn()"),
    ("src/export.rs", "std::process::Command::new(\"explorer\").raw_arg(select_arg(path)).spawn()"),
];

/// Other ways to start a program, or to get at one.
const OTHER_STARTS: &[&str] = &[
    "ShellExecute", "CreateProcess", "WinExec", "LaunchUri", "LaunchFile", "Command as", "process::*", "process::{", "CommandExt as", "tauri_plugin_shell",
    "tauri_plugin_opener", "tauri_plugin_autostart", "open::that", "QueueUserAPC", "SetThreadContext", "SuspendThread", "NtSuspend",
];

/// A file's code without the tests at its end.
fn code(text: &str) -> String {
    text.replace("\r\n", "\n").split("\n#[cfg(test)]\nmod tests {").next().unwrap().to_string()
}

#[test]
fn it_starts_only_itself_and_steams_link() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    let mut hits = Vec::new();
    for f in &files {
        let mut code = code(&std::fs::read_to_string(f).unwrap());
        for (_, start) in STARTS.iter().filter(|(at, _)| f.ends_with(at)) {
            assert_eq!(code.matches(start).count(), 1, "{} without {start}", f.display());
            code = code.replacen(start, "", 1);
        }
        for bad in OTHER_STARTS.iter().chain(&["Command::new"]) {
            if code.contains(bad) {
                hits.push(format!("{} uses {bad}", f.display()));
            }
        }
        // Only its own copy is put in a job, and only itself is ended by the app.
        for (own, count) in [("AssignProcessToJobObject(", 1), ("TerminateProcess(GetCurrentProcess()", 1)] {
            let what = own.split('(').next().unwrap();
            let used = code.matches(&format!("{what}(")).count();
            let allowed = if f.ends_with("src/cardtry.rs") { count } else { 0 };
            if used != allowed || code.matches(own).count() != allowed {
                hits.push(format!("{} uses {what}", f.display()));
            }
        }
    }
    assert!(hits.is_empty(), "programs started or ended:\n{}", hits.join("\n"));
    assert!(finals_core::lifecycle::STEAM_RUN_URL.starts_with("steam://rungameid/"), "only Steam's own link");

    // The other side: only as the first word, from the app itself, and ended in time.
    let cardtry = code(&std::fs::read_to_string(src.join("cardtry.rs")).unwrap());
    assert_eq!(finals_core::cardtry::ARG, "--try-card");
    for must in ["std::env::current_exe()", "[arg, what] if arg == ARG && KINDS.contains(&what.as_str()) && ours()", "thing(args, by_itself)", "end_after(BY_ITSELF);", "together.take(&p)", "JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE"] {
        assert!(cardtry.contains(must), "cardtry.rs without {must}");
    }
    assert!(!finals_core::cardtry::asked(["app.exe", "--try-card", "clip"].map(String::from)), "this test isn't the app");
}

/// Icons on the desktop are made in desktop.rs, for the app itself. And one program is
/// put in another's place: the app's own, with the version before it (goback.rs), when
/// updates.rs says so. Neither is ever given another program.
#[test]
fn icons_and_the_version_before_are_only_the_apps_own() {
    let mut files = Vec::new();
    rust_files(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    for f in &files {
        let text = code(&std::fs::read_to_string(f).unwrap().replace("\r\n", "\n"));
        if f.ends_with("src/desktop.rs") {
            assert_eq!(text.matches("add_in(").count(), 2, "it's called once");
            assert!(text.contains("add_in(&folder()?, &std::env::current_exe()?, game)"));
        } else {
            for link in ["IShellLink", "IPersistFile", ".lnk"] {
                assert!(!text.contains(link), "{} makes a shortcut: {link}", f.display());
            }
        }
        let goes = "std::env::current_exe().map_err(Into::into).and_then(|exe| goback::go(&dir, &exe, &now))";
        let own = f.ends_with("src/updates.rs");
        assert!(!own || text.contains(goes));
        assert_eq!(text.matches("goback::go(").count(), own as usize, "{}", f.display());
        if f.ends_with("src/goback.rs") {
            assert_eq!(text.matches("fn swap(").count(), 1);
            assert_eq!(text.matches("swap(").count(), 2, "only go() changes the program");
        }
    }
}

/// Ways to reach the network. Only src/updates.rs may, and only through the
/// updater plugin, which asks the one address in tauri.conf.json.
const NETWORK: &[&str] = &[
    "tauri_plugin_updater", "tauri_plugin_http", "tauri_plugin_websocket", "reqwest", "ureq", "hyper::", "isahc", "TcpStream", "TcpListener",
    "UdpSocket", "std::net", "tokio::net", "WinSock", "WSAStartup", "WinHttp", "WinInet", "InternetOpen", "URLDownloadToFile", "BackgroundIntelligentTransfer",
    "BackgroundTransfer", "Web::Http", "HttpClient", "Networking::", "curl", "Invoke-WebRequest",
];

#[test]
fn only_the_updater_uses_the_network() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    rust_files(&dir.join("src"), &mut files);
    let mut hits = Vec::new();
    for f in &files {
        let text = std::fs::read_to_string(f).unwrap();
        // The log leaves the plugin's own lines out, by its name.
        let text = if f.ends_with("src/logging.rs") { text.replacen("starts_with(\"tauri_plugin_updater\")", "", 1) } else { text };
        for way in NETWORK {
            if text.contains(way) && !(f.ends_with("src/updates.rs") && *way == "tauri_plugin_updater") {
                hits.push(format!("{} uses {way}", f.display()));
            }
        }
    }
    assert!(hits.is_empty(), "the network outside the updater:\n{}", hits.join("\n"));

    // In updates.rs one place asks, one loads, and the address is never
    // written there: it comes from the settings of the build.
    let updates = std::fs::read_to_string(dir.join("src").join("updates.rs")).unwrap();
    let code = updates.split("#[cfg(test)]").next().unwrap();
    assert_eq!(code.matches(".check()").count(), 1);
    assert_eq!(code.matches(".download(").count(), 1);
    assert!(code.contains("ensure!(same_place(&home, &new.download_url)"), "an installer from anywhere");
    for bad in ["http://", "https://", ".endpoints(", ".pubkey(", ".header(", ".headers(", ".proxy(", "configure_client", "dangerous"] {
        assert!(!code.contains(bad), "updates.rs has {bad}");
    }

    // No other package of ours for it, either.
    let toml = std::fs::read_to_string(dir.join("Cargo.toml")).unwrap();
    for bad in ["reqwest", "ureq", "hyper", "curl", "tauri-plugin-http", "tauri-plugin-websocket", "WinSock", "WinHttp", "WinInet", "Networking", "BackgroundIntelligent"] {
        assert!(!toml.contains(bad), "Cargo.toml has {bad}");
    }
    let plugins: Vec<_> = toml.lines().filter(|l| l.starts_with("tauri-plugin")).collect();
    assert!(plugins.len() == 1 && plugins[0].starts_with("tauri-plugin-updater "), "{plugins:?}");
}

/// One address of ours at most, over https, never the original author's, and
/// none of the plugin's checks switched off. The page can't use the plugin.
#[test]
fn updates_come_from_our_one_address() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(dir.join("tauri.conf.json")).unwrap();
    let conf: serde_json::Value = serde_json::from_str(&text).unwrap();
    let updater = conf["plugins"]["updater"].as_object().unwrap();
    let mut keys: Vec<_> = updater.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["endpoints", "pubkey", "requireSignedVersion", "windows"], "nothing that weakens it");
    let at = updater["endpoints"].as_array().unwrap();
    assert!(at.len() <= 1);
    for url in at {
        let url = url.as_str().unwrap();
        assert!(url.starts_with("https://"), "{url}");
        // The original author's releases, and what would tell a server more.
        assert!(!url.contains("QuentinSoftpaw") && !url.contains("{{"), "{url}");
    }
    assert!(!updater["pubkey"].as_str().unwrap().contains("UldUVHBsYWRvOVlse"), "the original author's key");
    assert_eq!(conf["plugins"].as_object().unwrap().len(), 1);
    let allowed = std::fs::read_to_string(dir.join("capabilities").join("default.json")).unwrap();
    assert!(!allowed.contains("updater"));
}

/// The page itself reaches nothing outside the app.
#[test]
fn the_page_reaches_nothing_on_the_network() {
    let ui = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("ui");
    let mut found = Vec::new();
    for e in std::fs::read_dir(ui).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| ["js", "html", "css"].iter().any(|y| x == *y)) {
            let text = std::fs::read_to_string(&p).unwrap();
            for bad in ["WebSocket", "EventSource", "XMLHttpRequest", "sendBeacon"] {
                assert!(!text.contains(bad), "{} uses {bad}", p.display());
            }
            for (i, _) in text.match_indices("://") {
                let start = text[..i].rfind(|c: char| !c.is_ascii_alphabetic()).map_or(0, |k| k + 1);
                let host: String = text[i + 3..].chars().take_while(|c| c.is_ascii_alphanumeric() || ".-".contains(*c)).collect();
                if ["http", "https", "ws", "wss"].contains(&&text[start..i]) && !["www.w3.org", "media.localhost"].contains(&host.as_str()) {
                    found.push(host);
                }
            }
        }
    }
    assert_eq!(found, Vec::<String>::new());
    let conf = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tauri.conf.json")).unwrap();
    let conf: serde_json::Value = serde_json::from_str(&conf).unwrap();
    assert_eq!(conf["app"]["security"]["csp"]["connect-src"], "'self' ipc: http://ipc.localhost http://media.localhost");
}
