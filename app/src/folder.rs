//! Windows' own "pick a folder" window, for where videos go.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize};
use windows::Win32::UI::Shell::{FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH};
use windows::core::HSTRING;

use crate::identity::{OLD_APP_NAMES, RECORDINGS_DIR};

/// Asks for a folder, over the app's window (its handle as a number) and from
/// where videos go now. None: closed without a choice.
pub fn pick(owner: isize, from: &Path) -> Result<Option<PathBuf>> {
    let from = from.to_path_buf();
    // A thread of its own: the window needs one set up its way.
    std::thread::spawn(move || unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let picked = ask(owner, &from);
        CoUninitialize();
        picked
    })
    .join()
    .map_err(|_| anyhow::anyhow!("the folder window failed"))?
}

unsafe fn ask(owner: isize, from: &Path) -> Result<Option<PathBuf>> {
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).context("folder window")?;
        d.SetOptions(d.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
        d.SetTitle(&HSTRING::from("Where should videos go?"))?;
        if let Some(at) = from.parent()
            && let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(at.as_os_str()), None)
        {
            let _ = d.SetFolder(&item);
        }
        if let Err(e) = d.Show(Some(HWND(owner as *mut _))) {
            return if e.code() == ERROR_CANCELLED.to_hresult() { Ok(None) } else { Err(e.into()) };
        }
        let name = d.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = name.to_string();
        CoTaskMemFree(Some(name.0 as *const _));
        Ok(Some(PathBuf::from(path?)))
    }
}

/// Where videos go for the folder picked: one of its own inside it, so they
/// never mix with what else is there, unless it is one already. A "sessions"
/// folder alone can be anybody's. Finals Replay's looks just like one of ours, and
/// it still uses it: the storage limit here would delete its videos.
pub fn for_videos(picked: &Path) -> PathBuf {
    if picked.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Finals Replay")) {
        return picked.join(RECORDINGS_DIR);
    }
    let own = picked.file_name().is_some_and(|n| OLD_APP_NAMES.iter().chain([&RECORDINGS_DIR]).any(|o| n.eq_ignore_ascii_case(o)));
    if own || (picked.join("sessions").is_dir() && picked.join("chunks").join("index.json").is_file()) { picked.to_path_buf() } else { picked.join(RECORDINGS_DIR) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn videos_get_a_folder_of_their_own() {
        let dir = std::env::temp_dir().join(format!("finals_folder_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(for_videos(&dir), dir.join(RECORDINGS_DIR));
        // One the app used before, by its name or by what is in it.
        assert_eq!(for_videos(&dir.join("finals tracker")), dir.join("finals tracker"));
        assert_eq!(for_videos(&dir.join(RECORDINGS_DIR)), dir.join(RECORDINGS_DIR));
        std::fs::create_dir_all(dir.join("sessions")).unwrap();
        assert_eq!(for_videos(&dir), dir.join(RECORDINGS_DIR), "another program's");
        std::fs::create_dir_all(dir.join("chunks")).unwrap();
        std::fs::write(dir.join("chunks").join("index.json"), "[]").unwrap();
        assert_eq!(for_videos(&dir), dir);
        let replay = dir.join("Finals Replay");
        std::fs::create_dir_all(replay.join("sessions")).unwrap();
        std::fs::create_dir_all(replay.join("chunks")).unwrap();
        std::fs::write(replay.join("chunks").join("index.json"), "[]").unwrap();
        assert_eq!(for_videos(&replay), replay.join(RECORDINGS_DIR), "the app this one comes from has its own");
        assert_eq!(for_videos(Path::new("D:\\")), Path::new("D:\\").join(RECORDINGS_DIR), "a whole drive");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
