//! The two icons on the desktop: one opens only this app, the other the app and,
//! through Steam, the game (`lifecycle::PLAY_ARG`). The installer puts the second
//! one there. Made here only when the player asks for it; one that's there already
//! stays as it is. The uninstaller takes both away (it looks for these names).

use std::path::{Path, PathBuf};

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile, STGM_READ};
use windows::Win32::UI::Shell::{FOLDERID_Desktop, IShellLinkW, KF_FLAG_DEFAULT, SHGetKnownFolderPath, ShellLink};
use windows::core::{HSTRING, Interface};

use crate::identity::APP_NAME;

/// The icon that starts the game too, as in `installer-hooks.nsh` and `Marks.shortcut`.
pub const GAME_ICON: &str = "Showcase + THE FINALS";
/// Its name until 2026-12-29.
const GAME_ICON_WAS: &str = "Play THE FINALS";

/// Where Windows has the desktop now: OneDrive can have moved it.
fn folder() -> anyhow::Result<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None)?;
        let s = p.to_string();
        CoTaskMemFree(Some(p.0 as *const _));
        Ok(s?.into())
    }
}

fn icon_in(folder: &Path, game: bool) -> PathBuf {
    folder.join(format!("{}.lnk", if game { GAME_ICON } else { APP_NAME }))
}

/// Whether it's on the desktop.
pub fn there(game: bool) -> bool {
    folder().is_ok_and(|f| icon_in(&f, game).exists())
}

/// Puts it there.
pub fn add(game: bool) -> anyhow::Result<()> {
    add_in(&folder()?, &std::env::current_exe()?, game)
}

/// What an icon opens.
fn opens(link: &Path) -> anyhow::Result<PathBuf> {
    unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        l.cast::<IPersistFile>()?.Load(&HSTRING::from(link), STGM_READ)?;
        let mut p = [0u16; 1024];
        l.GetPath(&mut p, std::ptr::null_mut(), 0)?;
        Ok(String::from_utf16_lossy(&p[..p.iter().position(|c| *c == 0).unwrap_or(p.len())]).into())
    }
}

fn add_in(folder: &Path, exe: &Path, game: bool) -> anyhow::Result<()> {
    let at = icon_in(folder, game);
    if at.exists() {
        return Ok(());
    }
    unsafe {
        // The window's own thread has it already, and then this changes nothing.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        // The app's own under the old name only gets the new one.
        let was = folder.join(format!("{GAME_ICON_WAS}.lnk"));
        if game && was.exists() && opens(&was).is_ok_and(|p| p.as_os_str().eq_ignore_ascii_case(exe.as_os_str())) {
            return Ok(std::fs::rename(&was, &at)?);
        }
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(exe))?;
        if game {
            link.SetArguments(&HSTRING::from(crate::lifecycle::PLAY_ARG))?;
        }
        link.SetIconLocation(&HSTRING::from(exe), 0)?;
        if let Some(home) = exe.parent() {
            link.SetWorkingDirectory(&HSTRING::from(home))?;
        }
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(at.as_path()), true)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(link: &Path) -> String {
        unsafe {
            let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            l.cast::<IPersistFile>().unwrap().Load(&HSTRING::from(link), STGM_READ).unwrap();
            let mut a = [0u16; 1024];
            l.GetArguments(&mut a).unwrap();
            String::from_utf16_lossy(&a[..a.iter().position(|c| *c == 0).unwrap()])
        }
    }

    #[test]
    fn each_icon_opens_the_app_and_one_that_is_there_stays() {
        let dir = std::env::temp_dir().join(format!("showcase-icon-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = std::env::current_exe().unwrap();
        for (game, says) in [(false, ""), (true, "--play")] {
            add_in(&dir, &exe, game).unwrap();
            let at = icon_in(&dir, game);
            assert!(opens(&at).unwrap().as_os_str().eq_ignore_ascii_case(exe.as_os_str()));
            assert_eq!(words(&at), says);
            std::fs::write(&at, "theirs").unwrap();
            add_in(&dir, &exe, game).unwrap();
            assert_eq!(std::fs::read_to_string(&at).unwrap(), "theirs");
        }
        // The app's own under the old name is the same icon; one of another program isn't.
        let (at, was) = (icon_in(&dir, true), dir.join("Play THE FINALS.lnk"));
        std::fs::rename(&at, dir.join("away")).unwrap();
        add_in(&dir, &exe, true).unwrap();
        std::fs::rename(&at, &was).unwrap();
        add_in(&dir, &exe, true).unwrap();
        assert!(at.exists() && !was.exists() && words(&at) == "--play");
        std::fs::remove_file(&at).unwrap();
        add_in(&dir, Path::new("C:\\Windows\\notepad.exe"), true).unwrap();
        std::fs::rename(&at, &was).unwrap();
        add_in(&dir, &exe, true).unwrap();
        assert!(at.exists() && was.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The installer, the pages and the app call it the same.
    #[test]
    fn the_icon_has_one_name_everywhere() {
        let read = |f: &str| std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(f)).unwrap();
        assert!(read("installer-hooks.nsh").contains(&format!("!define GAME_ICON \"{GAME_ICON}\"")));
        assert!(read("../ui/marks.js").contains(&format!("name = \"{GAME_ICON}\"")));
    }
}
