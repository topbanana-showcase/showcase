//! Which programs are voice chat, and which of their processes to listen to: from
//! the names in Windows' own list of what runs, as the game is found. Nothing is
//! opened; `audio` hands the numbers to Windows' audio engine.

use crate::game::Listed;

pub struct App {
    pub name: &'static str,
    pub exe: &'static str,
    /// It plays its sound in processes of its own, below its first one.
    pub parts: bool,
}

/// Not here, as their sound can't be told from other sound of the same program:
/// Discord in a browser, and Steam's voice chat (steamwebhelper.exe also plays the
/// overlay's browser). Which program plays the Xbox party isn't known for sure.
pub const APPS: &[App] = &[
    App { name: "Discord", exe: "Discord.exe", parts: true },
    App { name: "Discord", exe: "DiscordPTB.exe", parts: true },
    App { name: "Discord", exe: "DiscordCanary.exe", parts: true },
    App { name: "Discord", exe: "Vesktop.exe", parts: true },
    App { name: "TeamSpeak", exe: "TeamSpeak.exe", parts: false },
    App { name: "TeamSpeak", exe: "ts3client_win64.exe", parts: false },
    App { name: "TeamSpeak", exe: "ts3client_win32.exe", parts: false },
    App { name: "Mumble", exe: "mumble.exe", parts: false },
];

/// The voice apps that are open.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Found {
    pub names: Vec<String>,
    /// Windows gives the sound of each of these and of all that it started.
    pub pids: Vec<u32>,
}

pub(crate) fn find(all: &[Listed], apps: &[App]) -> Found {
    let mut found = Found::default();
    for app in apps {
        let its = |p: &&Listed| p.name.eq_ignore_ascii_case(app.exe);
        for first in all.iter().filter(its).filter(|p| !all.iter().filter(its).any(|q| q.pid == p.parent && q.pid != p.pid)) {
            if !found.names.iter().any(|n| n == app.name) {
                found.names.push(app.name.into());
            }
            take(all, app, first.pid, &mut found.pids, 0);
        }
    }
    found.pids.sort_unstable();
    found.pids.dedup();
    found
}

/// This process with all below it. But a browser or a player opened from a chat is
/// below it too, and its music would come along: then only the app's own parts (from
/// the next look at the list on, a second later at most).
fn take(all: &[Listed], app: &App, pid: u32, pids: &mut Vec<u32>, deep: u32) {
    if !app.parts || only_its_own(all, app, pid, 0) {
        pids.push(pid);
    } else if deep < DEEPEST {
        below(all, pid).filter(|p| p.name.eq_ignore_ascii_case(app.exe)).for_each(|p| take(all, app, p.pid, pids, deep + 1));
    }
}

/// Windows gives a number again once it's free, so the list could go round in circles.
const DEEPEST: u32 = 8;

fn below(all: &[Listed], pid: u32) -> impl Iterator<Item = &Listed> {
    all.iter().filter(move |p| p.parent == pid && p.pid != pid)
}

fn only_its_own(all: &[Listed], app: &App, pid: u32, deep: u32) -> bool {
    deep > DEEPEST || below(all, pid).all(|p| p.name.eq_ignore_ascii_case(app.exe) && only_its_own(all, app, p.pid, deep + 1))
}

#[cfg(test)]
pub(crate) use tests::{Playing, hum, late};

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::time::{Duration, Instant};

    /// A program of its own under some name that hums, for `engine`'s test.
    pub struct Playing(std::process::Child, std::path::PathBuf);

    impl Playing {
        /// `opens`: "name=Hz,…", which it starts in turn. 0 Hz: no sound.
        pub fn start(dir: &Path, name: &str, hz: f64, opens: &str) -> Self {
            let on = dir.join(format!("{name} {:?}", Instant::now()).replace(|c: char| !c.is_ascii_alphanumeric(), "_"));
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(&on, "").unwrap();
            Self(open(dir, name, hz, opens, &on), on)
        }
        pub fn pid(&self) -> u32 {
            self.0.id()
        }
    }

    impl Drop for Playing {
        fn drop(&mut self) {
            // Those it opened look for this file too.
            let _ = std::fs::remove_file(&self.1);
            let _ = self.0.wait();
        }
    }

    fn open(dir: &Path, name: &str, hz: f64, opens: &str, on: &Path) -> std::process::Child {
        use std::os::windows::process::CommandExt;
        // No console either: its host would be a program of another name below it.
        const DETACHED: u32 = 8;
        let exe = dir.join(name);
        if !exe.exists() {
            std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        }
        let mut c = std::process::Command::new(exe);
        c.args(["--ignored", "--exact", "voice::tests::plays"]).env("FT_HZ", hz.to_string()).env("FT_OPENS", opens).env("FT_ON", on);
        c.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).creation_flags(DETACHED).spawn().unwrap()
    }

    /// Hums at -60 dB, louder and softer once a second by the clock, until its file
    /// is gone (or two minutes are over).
    #[test]
    #[ignore = "a part of a test in engine.rs"]
    fn plays() {
        use windows::Win32::Media::Audio::*;
        use windows::Win32::System::Com::*;
        let (Ok(hz), Some(on)) = (std::env::var("FT_HZ"), std::env::var_os("FT_ON").map(std::path::PathBuf::from)) else { return };
        let hz: f64 = hz.parse().unwrap();
        let mut others: Vec<_> = std::env::var("FT_OPENS").unwrap().split(',').filter_map(|o| o.split_once('=')).map(|(name, hz)| open(on.parent().unwrap(), name, hz.parse().unwrap(), "", &on)).collect();
        let t = Instant::now();
        let more = || on.exists() && t.elapsed() < Duration::from_secs(120);
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
            let client: IAudioClient = all.GetDefaultAudioEndpoint(eRender, eConsole).unwrap().Activate(CLSCTX_ALL, None).unwrap();
            let fmt = WAVEFORMATEX { wFormatTag: WAVE_FORMAT_PCM as u16, nChannels: 2, nSamplesPerSec: 48_000, nAvgBytesPerSec: 192_000, nBlockAlign: 4, wBitsPerSample: 16, cbSize: 0 };
            // A second of it, so that a busy PC doesn't make it stutter.
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, 10_000_000, 0, &fmt, None).unwrap();
            let (out, size): (IAudioRenderClient, u32) = (client.GetService().unwrap(), client.GetBufferSize().unwrap());
            if hz > 0.0 {
                client.Start().unwrap();
            }
            // The clock at its first sample; from there on it counts.
            let (mut n, t0) = (0u64, crate::clock::qpc_100ns() as f64 / 1e7);
            while more() {
                let free = if hz > 0.0 { size - client.GetCurrentPadding().unwrap() } else { 0 };
                if free > 0 {
                    let to = std::slice::from_raw_parts_mut(out.GetBuffer(free).unwrap() as *mut i16, free as usize * 2);
                    for s in to.chunks_exact_mut(2) {
                        let t = n as f64 / 48_000.0;
                        let loud = (std::f64::consts::PI * (t0 + t)).sin().powi(2);
                        s.fill((33.0 * loud * (std::f64::consts::TAU * hz * t).sin()).round() as i16);
                        n += 1;
                    }
                    out.ReleaseBuffer(free, 0).unwrap();
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        for o in &mut others {
            let _ = o.wait();
        }
    }

    /// How much of one tone is in some s16 stereo sound: its real and imaginary part.
    fn tone(pcm: &[u8], hz: f64) -> (f64, f64) {
        let n = pcm.len() / 4;
        let sum = pcm.chunks_exact(4).enumerate().fold((0.0, 0.0), |(re, im), (i, s)| {
            let soft = 1.0 - (std::f64::consts::TAU * i as f64 / n as f64).cos();
            let (x, a) = (i16::from_le_bytes([s[0], s[1]]) as f64 / 32_768.0 * soft, std::f64::consts::TAU * hz * i as f64 / 48_000.0);
            (re + x * a.cos(), im - x * a.sin())
        });
        (sum.0 * 2.0 / n as f64, sum.1 * 2.0 / n as f64)
    }

    /// In dB below the loudest there can be.
    pub fn hum(pcm: &[u8], hz: f64) -> f64 {
        let (re, im) = tone(pcm, hz);
        20.0 * re.hypot(im).max(1e-9).log10()
    }

    /// Where its getting louder and softer stands, in ms of its second.
    pub fn late(pcm: &[u8], hz: f64) -> f64 {
        let ((a, b), (c, d)) = (tone(pcm, hz), tone(pcm, hz + 1.0));
        // -(c + di) / (a + bi)
        (-(d * a - c * b)).atan2(-(c * a + d * b)) / std::f64::consts::TAU * 1_000.0
    }

    fn list(v: &[(u32, u32, &str)]) -> Vec<Listed> {
        v.iter().map(|&(pid, parent, name)| Listed { pid, parent, name: name.into() }).collect()
    }

    /// As on the owner's PC, 27 December: Discord's sound is in one of its parts.
    #[test]
    fn discord_is_found_with_its_parts_and_nothing_else_is() {
        let pc = [(10, 1, "explorer.exe"), (20, 9, "Discord.exe"), (21, 20, "Discord.exe"), (22, 20, "Discord.exe"), (30, 10, "steam.exe"), (31, 30, "steamwebhelper.exe"), (32, 30, "Discovery-d.exe"), (40, 10, "Spotify.exe"), (41, 1, "SpotifyXboxGamebarWebView.exe"), (50, 10, "msedge.exe")];
        assert_eq!(find(&list(&pc), APPS), Found { names: vec!["Discord".into()], pids: vec![20] });
        // Closed; and another one that starts, by any case of its name.
        assert_eq!(find(&list(&pc[4..]), APPS), Found::default());
        let more: Vec<_> = pc.into_iter().chain([(60, 10, "MUMBLE.EXE"), (70, 10, "ts3client_win64.exe"), (80, 10, "DiscordCanary.exe")]).collect();
        assert_eq!(find(&list(&more), APPS), Found { names: vec!["Discord".into(), "TeamSpeak".into(), "Mumble".into()], pids: vec![20, 60, 70, 80] });
    }

    #[test]
    fn what_was_opened_from_a_chat_is_left_out() {
        let mut pc = list(&[(20, 9, "Discord.exe"), (21, 20, "Discord.exe"), (22, 20, "Discord.exe"), (23, 22, "Discord.exe"), (40, 20, "Spotify.exe"), (41, 40, "Spotify.exe")]);
        assert_eq!(find(&pc, APPS).pids, [21, 22], "its parts, each with all below it");
        pc.push(Listed { pid: 50, parent: 22, name: "chrome.exe".into() });
        assert_eq!(find(&pc, APPS).pids, [21, 23]);
        // One that plays its sound itself is heard all the same.
        assert_eq!(find(&list(&[(60, 1, "mumble.exe"), (61, 60, "chrome.exe")]), APPS).pids, [60]);
    }

    #[test]
    fn a_number_used_again_never_hangs_it() {
        let round = list(&[(20, 21, "Discord.exe"), (21, 20, "Discord.exe"), (22, 22, "Discord.exe"), (23, 22, "Discord.exe"), (24, 23, "x.exe"), (23, 24, "x.exe")]);
        let _ = find(&round, APPS);
    }
}
