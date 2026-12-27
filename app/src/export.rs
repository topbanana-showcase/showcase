//! Export a game as one video file: the chunks' compressed H.264 samples are
//! copied into a single MP4 (no re-encoding, so it's fast and lossless). Gaps
//! between chunks (recording paused in menus) are closed up.
//!
//! The sound is made again, from the separate tracks or the chunk's own.
//! Copied, it drifted from the picture: a chunk's sound is some 20 to 70 ms
//! shorter than its picture, and an MP4 plays its sound without gaps, so that
//! added up to 0.3 s over a game.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use windows::Win32::Media::MediaFoundation::*;
use windows::core::HSTRING;

use crate::clip::{FULL_AAC, Part, sound};
use crate::encoder::{AUDIO_BLOCK, AUDIO_RATE};
use crate::encoder_hw::{audio_type, write_audio};
use crate::session::Session;

/// File name for an exported game: mode, map and start time, with anything
/// Windows won't take in a file name replaced.
pub fn export_name(s: &Session) -> String {
    let when = chrono::DateTime::from_timestamp_millis(s.started_ms)
        .map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H-%M").to_string())
        .unwrap_or_else(|| s.id.clone());
    let mut parts: Vec<String> = Vec::new();
    if let Some(m) = s.mode.as_deref().filter(|m| !m.trim().is_empty()) {
        parts.push(m.trim().to_string());
    }
    if let Some(m) = s.map.as_deref().filter(|m| !m.trim().is_empty()) {
        parts.push(m.trim().to_string());
    }
    parts.push(when);
    let name: String = parts.join(" - ").chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c }).collect();
    format!("{}.mp4", name.trim().trim_end_matches('.'))
}

/// A path in `dir` for `name` that doesn't exist yet ("x.mp4", "x (2).mp4", ...).
pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    if !p.exists() {
        return p;
    }
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, "mp4"));
    (2..).map(|n| dir.join(format!("{stem} ({n}).{ext}"))).find(|p| !p.exists()).unwrap()
}

/// Removes exports the app was closed or killed in the middle of.
pub fn remove_unfinished(dir: &Path) {
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        // The second by `clip::make`, for a game partly made smaller.
        if name.ends_with(".mp4.part") || name.ends_with(".part.mp4") {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

/// Stops a video there is no room for before it's begun.
pub fn room_for(out: &Path, bytes: u64) -> Result<()> {
    let dir = out.parent().map(Path::to_path_buf).unwrap_or_default();
    match (crate::store::Store { root: dir }).free_bytes() {
        Ok(free) => enough(free, bytes),
        Err(_) => Ok(()), // not known: writing it will tell
    }
}

fn enough(free: u64, bytes: u64) -> Result<()> {
    let say = |b: u64| if b < 1_000_000_000 { format!("{} MB", b.div_ceil(1_000_000)) } else { format!("{:.1} GB", b as f64 / 1e9) };
    if free < bytes + ROOM_LEFT {
        bail!("there isn't enough room on the drive. It takes about {}, and {} is free", say(bytes + ROOM_LEFT), say(free));
    }
    Ok(())
}

/// Never fills the drive to the last byte.
const ROOM_LEFT: u64 = 200_000_000;

/// The drive ran full while a video was written.
pub(crate) fn drive_full(e: &anyhow::Error) -> bool {
    use windows::Win32::Foundation::{ERROR_DISK_FULL, ERROR_HANDLE_DISK_FULL};
    let full = [ERROR_DISK_FULL, ERROR_HANDLE_DISK_FULL];
    e.chain().any(|x| {
        x.downcast_ref::<windows::core::Error>().is_some_and(|x| full.iter().any(|c| c.to_hresult() == x.code()))
            || x.downcast_ref::<std::io::Error>().and_then(|x| x.raw_os_error()).is_some_and(|x| full.iter().any(|c| c.0 as i32 == x))
    })
}

/// Why a video couldn't be saved, for the player.
pub fn said(e: &anyhow::Error) -> String {
    if drive_full(e) {
        "the drive is full. Free up some space and try again".into()
    } else if let Some(why) = e.downcast_ref::<crate::clip::MixedOnly>() {
        why.to_string()
    } else {
        format!("{e:#}")
    }
}

/// What follows `explorer` to show a file in its folder. Explorer takes the
/// line apart by itself: only the path may be in quotes, not all of it, which
/// is what `Command::arg` would do for a path with a space.
fn select_arg(path: &str) -> String {
    format!("/select,\"{path}\"")
}

pub fn show_in_folder(path: &str) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("explorer").raw_arg(select_arg(path)).spawn().map(|_| ())
}

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;

fn open(path: &Path) -> Result<IMFSourceReader> {
    unsafe {
        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 1)?;
        let attrs = attrs.ok_or_else(|| anyhow!("no attributes"))?;
        Ok(MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), &attrs).with_context(|| format!("open {}", path.display()))?)
    }
}

fn blob(t: &IMFMediaType, key: &windows::core::GUID) -> Vec<u8> {
    unsafe {
        let n = t.GetBlobSize(key).unwrap_or(0) as usize;
        let mut v = vec![0u8; n];
        if n > 0 && t.GetBlob(key, &mut v, None).is_err() {
            v.clear();
        }
        v
    }
}

/// Sound mixed again, on its way into the file: placed by count, so it runs on
/// without a seam and never drifts from the picture.
struct Remix {
    stream: u32,
    /// Audio frames written so far.
    sent: i64,
    /// The chunk's sound still to go.
    pcm: Vec<u8>,
    at: usize,
    /// The last of it that was written.
    last: Vec<u8>,
}

impl Remix {
    /// The next sound up to `until` (100 ns, in the file), a fiftieth of a
    /// second at most: when it starts and lasts, and silence after the end.
    fn next(&mut self, until: i64) -> Option<(i64, i64, Vec<u8>)> {
        let time = |n: i64| (n as i128 * 10_000_000 / AUDIO_RATE as i128) as i64;
        let left = (until as i128 * AUDIO_RATE as i128 / 10_000_000) as i64 - self.sent;
        if left <= 0 {
            return None;
        }
        let n = left.min(AUDIO_RATE as i64 / 50);
        let end = self.at + n as usize * AUDIO_BLOCK as usize;
        let mut out = self.pcm.get(self.at..end.min(self.pcm.len())).unwrap_or_default().to_vec();
        out.resize(end - self.at, 0);
        let from = time(self.sent);
        (self.at, self.sent) = (end, self.sent + n);
        self.last = out[out.len() - AUDIO_BLOCK as usize..].to_vec();
        Some((from, time(self.sent) - from, out))
    }
}

/// A piece in another size than the rest is left out if it's no longer than this.
const SCRAP_MS: i64 = 3_000;

/// The picture size and quality of a footage file: only equal ones can be merged.
/// One made smaller counts as what it was recorded at, like the rest of its game:
/// the video of a saved highlight stays as it is.
fn kind(path: &Path) -> Result<Kind> {
    let t = unsafe { open(path)?.GetNativeMediaType(VIDEO, 0).with_context(|| format!("no video in {}", path.display()))? };
    let size = match crate::shrink::recorded_size(path) {
        Some(size) => size,
        None => crate::clip::picture_size(path, &t)?,
    };
    Ok(Kind { size, av1: crate::clip::is_av1(&t), header: blob(&t, &MF_MT_MPEG_SEQUENCE_HEADER) })
}

#[derive(PartialEq)]
struct Kind {
    size: (u32, u32),
    av1: bool,
    header: Vec<u8>,
}

/// Whether pieces have to be encoded again to become one video: they were made
/// smaller and some not yet, or as AV1, which not every player takes, or the
/// game's window changed size.
fn mixed(kinds: &[Kind]) -> bool {
    kinds.iter().any(|k| k.av1 || *k != kinds[0])
}

/// Which pieces (kind, length, whether something happens in them) are scraps:
/// the game's window changed size and the recording started over a moment
/// later. Longer ones, or with an event of the game, are never dropped.
fn scraps<K: PartialEq>(pieces: &[(K, i64, bool)]) -> Vec<bool> {
    let total = |k: &K| pieces.iter().filter(|p| p.0 == *k).map(|p| p.1).sum::<i64>();
    let Some(main) = pieces.iter().map(|p| &p.0).max_by_key(|k| total(k)) else { return Vec::new() };
    pieces.iter().map(|(k, ms, busy)| k != main && *ms <= SCRAP_MS && !busy).collect()
}

/// Parts the scraps from the footage of a game: (to export, left out).
/// `busy`: something happens in this piece. `cancel`: as for `merge_chunks`.
pub fn without_scraps(chunks: Vec<Part>, busy: &dyn Fn(&Part) -> bool, cancel: &dyn Fn() -> bool) -> Result<(Vec<Part>, Vec<Part>)> {
    if cancel() {
        bail!("cancelled");
    }
    crate::health::mf_start()?;
    let pieces = chunks.iter().map(|p| Ok((kind(&p.path)?.size, p.to_ms - p.from_ms, busy(p)))).collect::<Result<Vec<_>>>()?;
    let mut out = scraps(&pieces).into_iter();
    Ok(chunks.into_iter().partition(|_| !out.next().unwrap_or(false)))
}

/// Writes a game's footage as one video. Merged as it is, unless some of it was
/// made smaller (`shrink`) and has to be encoded again, as for a clip.
pub fn write(chunks: &[Part], out: &Path, progress: &mut dyn FnMut(f32), cancel: &dyn Fn() -> bool) -> Result<()> {
    crate::health::mf_start()?;
    let kinds = chunks.iter().map(|p| kind(&p.path)).collect::<Result<Vec<_>>>()?;
    if mixed(&kinds) {
        return crate::clip::make(chunks, out, false, progress, cancel);
    }
    merge_chunks(chunks, out, progress, cancel)
}

/// About how big the video `write` makes of these gets.
pub fn size(chunks: &[Part]) -> Result<u64> {
    crate::health::mf_start()?;
    let kinds = chunks.iter().map(|p| kind(&p.path)).collect::<Result<Vec<_>>>()?;
    if mixed(&kinds) { crate::clip::about_bytes(chunks) } else { Ok(copied_bytes(chunks)) }
}

/// How big these are as they are.
fn copied_bytes(chunks: &[Part]) -> u64 {
    chunks.iter().map(|p| std::fs::metadata(&p.path).map(|m| m.len()).unwrap_or(0)).sum()
}

/// What the player is told about pieces left out: (when in the game, how long), in ms.
pub fn left_out_note(out: &[(i64, i64)]) -> Option<String> {
    let secs = (out.iter().map(|o| o.1).sum::<i64>() as f64 / 1000.0).max(0.1);
    let what = match out {
        [] => return None,
        [(at, _)] => {
            let (sign, at) = (if *at < 0 { "-" } else { "" }, at.abs());
            format!("{secs:.1} s at {sign}{}:{:02} was", at / 60_000, at / 1000 % 60)
        }
        _ => format!("{} short bits, {secs:.1} s in all, were", out.len()),
    };
    Some(format!("{what} left out: the picture had another size there."))
}

/// Merges `chunks` (in order) into `out`. Pictures are copied as they are: a
/// piece that starts within its file starts at the whole picture before that,
/// up to two seconds earlier, and one that ends within it a second later.
/// Their sound is as `clip::sound` mixes it. `progress` gets 0..1 as input
/// bytes are copied; `cancel` stops early (the partial file is removed). It is
/// asked before anything is opened and before every picture, and may take its
/// time to answer (`clip::hold`).
pub fn merge_chunks(chunks: &[Part], out: &Path, progress: &mut dyn FnMut(f32), cancel: &dyn Fn() -> bool) -> Result<()> {
    if cancel() {
        bail!("cancelled");
    }
    crate::health::mf_start()?;
    if chunks.is_empty() {
        bail!("no footage to export");
    }
    let total = copied_bytes(chunks).max(1);
    room_for(out, total + total / 20)?;
    let tmp = out.with_extension("mp4.part");
    let res = (|| -> Result<()> {
        unsafe {
            let first = open(&chunks[0].path)?;
            let vtype = first.GetNativeMediaType(VIDEO, 0).context("no video in the first chunk")?;
            let size = vtype.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
            let header = blob(&vtype, &MF_MT_MPEG_SEQUENCE_HEADER);
            drop(first);

            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 2)?;
            let attrs = attrs.ok_or_else(|| anyhow!("no attributes"))?;
            attrs.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
            attrs.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
            let w = MFCreateSinkWriterFromURL(&HSTRING::from(tmp.as_os_str()), None, &attrs).context("create the output file")?;
            let vs = w.AddStream(&vtype)?;
            w.SetInputMediaType(vs, &vtype, None)?;
            let has_sound = |c: &Part| !c.tracks.is_empty() || open(&c.path).is_ok_and(|r| r.GetNativeMediaType(AUDIO, 0).is_ok());
            let mut remix = None;
            if chunks.iter().any(has_sound) {
                let t = audio_type(&MFAudioFormat_AAC, FULL_AAC)?;
                t.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)?;
                let stream = w.AddStream(&t)?;
                let pcm = audio_type(&MFAudioFormat_PCM, AUDIO_RATE * AUDIO_BLOCK)?;
                pcm.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, AUDIO_BLOCK)?;
                w.SetInputMediaType(stream, &pcm, None)?;
                remix = Some(Remix { stream, sent: 0, pcm: Vec::new(), at: 0, last: Vec::new() });
            }
            w.BeginWriting()?;

            let mut offset = 0i64;
            let mut done = 0u64;
            for part in chunks {
                let path = &part.path;
                let sound_to = |remix: &mut Option<Remix>, until: i64| -> Result<()> {
                    if let Some(m) = remix {
                        while let Some((from, long, pcm)) = m.next(until) {
                            write_audio(&w, m.stream, &pcm, from, long)?;
                        }
                    }
                    Ok(())
                };
                let r = open(path)?;
                let vt = r.GetNativeMediaType(VIDEO, 0).with_context(|| format!("no video in {}", path.display()))?;
                if vt.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0) != size || blob(&vt, &MF_MT_MPEG_SEQUENCE_HEADER) != header {
                    bail!("the footage changes size or quality partway through the game");
                }
                r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
                r.SetStreamSelection(VIDEO, true)?;
                if part.from_ms > 0 && !crate::clip::seek(&r, part.from_ms)? {
                    continue;
                }
                let mut end = 0i64;
                // Where in its file the piece starts, once its first picture is there.
                let mut from: Option<i64> = None;
                loop {
                    if cancel() {
                        bail!("cancelled");
                    }
                    let mut flags = 0u32;
                    let mut ts = 0i64;
                    let mut sample: Option<IMFSample> = None;
                    r.ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample))?;
                    if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                        break;
                    }
                    let Some(s) = sample else { continue };
                    let from = match from {
                        Some(from) => from,
                        None => {
                            let at = if part.from_ms > 0 { ts } else { 0 };
                            if let Some(m) = &mut remix {
                                // A little over: the picture says where the chunk ends.
                                (m.pcm, m.at) = (sound(&Part { from_ms: at / 10_000, to_ms: part.to_ms + 1_000, ..part.clone() })?, 0);
                                if part.joined.0 {
                                    crate::clip::go_on(&m.last, &mut m.pcm);
                                }
                            }
                            *from.insert(at)
                        }
                    };
                    if ts >= (part.to_ms + 1_000) * 10_000 {
                        break;
                    }
                    let dur = s.GetSampleDuration().unwrap_or(0);
                    // The sound starts with the file, so the picture keeps its
                    // own time in it.
                    let t = (ts - from).max(0) + offset;
                    s.SetSampleTime(t)?;
                    end = end.max(t + dur);
                    done += s.GetTotalLength().unwrap_or(0) as u64;
                    sound_to(&mut remix, t)?;
                    w.WriteSample(vs, &s)?;
                    progress((done as f64 / total as f64).min(1.0) as f32);
                }
                offset = end.max(offset);
                sound_to(&mut remix, offset)?;
            }
            w.Finalize().context("finish the output file")?;
        }
        Ok(())
    })();
    match res {
        Ok(()) => {
            std::fs::rename(&tmp, out).with_context(|| format!("save {}", out.display()))?;
            progress(1.0);
            Ok(())
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_names_are_safe_and_unique() {
        let mut s = Session::new(0, "P");
        s.mode = Some("Ranked".into());
        s.map = Some("SYS$HORIZON: A/B?".into());
        let n = export_name(&s);
        assert!(n.starts_with("Ranked - SYS$HORIZON_ A_B_ - "), "{n}");
        assert!(n.ends_with(".mp4"));
        assert!(!n.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*']));

        let dir = std::env::temp_dir().join(format!("fr-export-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(unique_path(&dir, "a.mp4"), dir.join("a.mp4"));
        std::fs::write(dir.join("a.mp4"), b"").unwrap();
        assert_eq!(unique_path(&dir, "a.mp4"), dir.join("a (2).mp4"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_export_waits_for_the_game_before_it_opens_anything() {
        use std::cell::{Cell, RefCell};
        let dir = std::env::temp_dir().join(format!("fr-export-wait-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (game, said) = (Cell::new(3), RefCell::new(Vec::new()));
        // Three looks with a game in play, then it's over.
        let in_play = || {
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "it went on beside the game");
            game.set(game.get() - 1);
            game.get() > 0
        };
        let gone = || crate::clip::parts(&[(dir.join("gone.mp4"), 0, 120_000)], i64::MIN, i64::MAX);
        let merge = |cancel: &dyn Fn() -> bool| merge_chunks(&gone(), &dir.join("x.mp4"), &mut |_| {}, cancel).unwrap_err();
        let sort = |cancel: &dyn Fn() -> bool| without_scraps(gone(), &|_| false, cancel).unwrap_err();
        let e = merge(&|| crate::clip::hold(&in_play, &|| false, &|p| said.borrow_mut().push(p)));
        assert_eq!(*said.borrow(), [true, false]);
        assert!(e.to_string().contains("gone.mp4"), "{e:#}");
        // The same for the look at each file's size, which comes first.
        game.set(3);
        let e = sort(&|| crate::clip::hold(&in_play, &|| false, &|p| said.borrow_mut().push(p)));
        assert_eq!(*said.borrow(), [true, false, true, false]);
        assert!(e.to_string() != "cancelled", "{e:#}");
        // The app closes, or it's stopped, while it waits.
        let stopped = || crate::clip::hold(&|| true, &|| true, &|_| {});
        assert_eq!((merge(&stopped).to_string(), sort(&stopped).to_string()), ("cancelled".into(), "cancelled".into()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_unfinished_exports_are_removed() {
        let dir = std::env::temp_dir().join(format!("fr-export-left-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["Ranked - Monaco.mp4.part", "Ranked - Monaco.mp4", "notes.part"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        remove_unfinished(&dir);
        let mut left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|f| f.file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["Ranked - Monaco.mp4", "notes.part"]);
        remove_unfinished(&dir.join("not there"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An export ends where the replay does, also in the middle of a file.
    #[test]
    fn a_piece_of_a_file_goes_in_as_that_piece() {
        let dir = std::env::temp_dir().join(format!("fr-export-piece-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files = ["a.mp4", "b.mp4"].map(|f| dir.join(f));
        files.iter().for_each(|f| crate::postmatch::unread_tests::video(f, 10, 1_000_000, 20));
        let out = dir.join("out.mp4");
        let frames = |from, to| {
            let chunks = [(files[0].clone(), 0, 10_000), (files[1].clone(), 10_000, 20_000)];
            write(&crate::clip::parts(&chunks, from, to), &out, &mut |_| {}, &|| false).unwrap();
            crate::shrink::tests::times(&out)
        };
        assert_eq!(frames(i64::MIN, i64::MAX).len(), 200);
        // Five seconds of the second file, and the second it may run over.
        let t = frames(-15_000, 15_000);
        assert_eq!((t.len(), t[0]), (160, 0));
        // From the whole picture before six seconds in.
        let t = frames(6_000, 20_000);
        assert!((140..=200).contains(&t.len()) && t[0] == 0 && t.windows(2).all(|t| t[1] > t[0]), "{}", t.len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Copied or encoded again: stopped halfway, nothing of it is left. And it's
    /// about as big as was said before.
    #[test]
    fn a_stopped_export_leaves_no_file_and_a_whole_one_is_as_big_as_said() {
        use std::cell::Cell;
        let dir = std::env::temp_dir().join(format!("fr-export-stop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files = ["a.mp4", "b.mp4", "wide.mp4"].map(|f| dir.join(f));
        files[..2].iter().for_each(|f| crate::postmatch::unread_tests::video(f, 10, 1_000_000, 20));
        crate::postmatch::unread_tests::video_sized(&files[2], 10, 1_000_000, 20, (384, 192));
        let out = dir.join("out.mp4");
        for second in [1, 2] {
            let parts = crate::clip::parts(&[(files[0].clone(), 0, 10_000), (files[second].clone(), 10_000, 20_000)], i64::MIN, i64::MAX);
            assert_eq!(mixed(&parts.iter().map(|p| kind(&p.path).unwrap()).collect::<Vec<_>>()), second == 2);
            let (at, begun) = (Cell::new(0.0f32), Cell::new(false));
            let stop = || {
                begun.set(begun.get() || std::fs::read_dir(&dir).unwrap().count() > 3);
                at.get() > 0.4
            };
            let e = write(&parts, &out, &mut |p| at.set(p), &stop).unwrap_err();
            assert_eq!(e.to_string(), "cancelled");
            assert!(begun.get() && at.get() < 0.9, "halfway: {}", at.get());
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3, "only what was there before");
            write(&parts, &out, &mut |_| {}, &|| false).unwrap();
            let (said, is) = (size(&parts).unwrap(), std::fs::metadata(&out).unwrap().len());
            println!("said {said}, is {is}");
            if second == 1 {
                assert!(said.abs_diff(is) < is / 4, "said {said}, is {is}");
            }
            std::fs::remove_file(&out).unwrap();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Exports real footage. `EXPORT_IN=<file>@<ms long>[;...] EXPORT_AT=<from>,<to>
    /// EXPORT_OUT=<file> cargo test --lib -- --ignored exports_real_footage`. The files
    /// run on from one another; only the game's sound goes in.
    #[test]
    #[ignore]
    fn exports_real_footage() {
        let mut at = 0;
        let files: Vec<_> = std::env::var("EXPORT_IN").unwrap().split(';').map(|f| {
            let (f, ms) = f.rsplit_once('@').unwrap();
            let from = at;
            at += ms.parse::<i64>().unwrap();
            (PathBuf::from(f), from, at)
        }).collect();
        let cut: Vec<i64> = std::env::var("EXPORT_AT").unwrap().split(',').map(|x| x.parse().unwrap()).collect();
        let mut p = crate::clip::parts(&files, cut[0], cut[1]);
        for x in &mut p {
            x.tracks = [("game", 1.0), ("other", 0.0), ("mic", 0.0)].map(|(k, l)| (x.path.with_extension(format!("{k}.m4a")), l)).into();
        }
        crate::logging::init(None);
        let out = PathBuf::from(std::env::var("EXPORT_OUT").unwrap());
        write(&p, &out, &mut |_| {}, &|| false).unwrap();
        println!("said {}, is {} bytes", size(&p).unwrap(), std::fs::metadata(&out).unwrap().len());
    }

    #[test]
    fn a_game_in_two_sizes_is_encoded_again_as_one() {
        let kind = |size, av1, header: &[u8]| Kind { size, av1, header: header.to_vec() };
        let full = || kind((1920, 1080), false, b"a");
        assert!(!mixed(&[full(), full()]));
        assert!(mixed(&[full(), kind((1684, 1080), false, b"b")]), "its window changed size");
        assert!(mixed(&[full(), kind((1920, 1080), false, b"b")]) && mixed(&[kind((1920, 1080), true, b"")]));
    }

    #[test]
    fn a_full_drive_is_said_in_plain_words() {
        let full = "the drive is full. Free up some space and try again";
        let io = anyhow::Error::from(std::io::Error::from_raw_os_error(112)).context("write the clip");
        let win = anyhow::Error::from(windows::core::Error::from_hresult(windows::Win32::Foundation::ERROR_DISK_FULL.to_hresult())).context("write a frame");
        assert_eq!((said(&io), said(&win)), (full.to_string(), full.to_string()));
        assert_eq!(said(&anyhow!("b").context("a")), "a: b");
        assert!(enough(1_000_000_000, 700_000_000).is_ok());
        assert_eq!(enough(30_000_000, 40_000_000).unwrap_err().to_string(), "there isn't enough room on the drive. It takes about 240 MB, and 30 MB is free");
        assert!(enough(900_000_000, 3_000_000_000).unwrap_err().to_string().contains("about 3.2 GB, and 900 MB is free"));
    }

    #[test]
    fn explorer_gets_only_the_path_in_quotes() {
        use std::os::windows::process::CommandExt;
        let path = r"E:\My Videos\clips\Clip - Monaco.mp4";
        let mut c = std::process::Command::new("explorer");
        c.raw_arg(select_arg(path));
        assert_eq!(format!("{c:?}"), r#""explorer" /select,"E:\My Videos\clips\Clip - Monaco.mp4""#);
    }

    #[test]
    fn only_a_short_uneventful_piece_in_another_size_is_left_out() {
        // As in a real game: half a second in a smaller window near the start.
        let scrap = [('a', 87_000, true), ('b', 424, false), ('a', 120_000, true)];
        assert_eq!(scraps(&scrap), [false, true, false]);
        assert_eq!(scraps(&[('b', 424, false), ('a', 120_000, true), ('b', 900, false)]), [true, false, true]);
        assert_eq!(scraps(&[('a', 87_000, true), ('b', 424, true)]), [false, false], "an elim in it");
        assert_eq!(scraps(&[('a', 87_000, true), ('b', 20_000, false)]), [false, false], "a real change of size");
        assert_eq!(scraps(&[('a', 424, false)]), [false]);
        assert!(scraps::<char>(&[]).is_empty());
    }

    #[test]
    fn says_what_was_left_out() {
        assert_eq!(left_out_note(&[]), None);
        assert_eq!(left_out_note(&[(65_000, 424)]).unwrap(), "0.4 s at 1:05 was left out: the picture had another size there.");
        assert_eq!(left_out_note(&[(0, 400), (9_000, 800)]).unwrap(), "2 short bits, 1.2 s in all, were left out: the picture had another size there.");
    }

    #[test]
    fn sound_mixed_again_runs_on_without_a_seam() {
        const S: i64 = 10_000_000;
        let block = AUDIO_BLOCK as usize;
        let mut m = Remix { stream: 1, sent: 0, pcm: vec![7; 480 * block], at: 0, last: Vec::new() };
        // 10 ms of sound for 25 ms of picture: silence after it.
        let (from, long, pcm) = m.next(S / 40).unwrap();
        assert_eq!((from, long, pcm.len()), (0, S / 50, 960 * block));
        assert!(pcm[..480 * block].iter().all(|b| *b == 7) && pcm[480 * block..].iter().all(|b| *b == 0));
        assert_eq!(m.next(S / 40).unwrap().2.len(), 240 * block);
        assert!(m.next(S / 40).is_none());
        // The next chunk's sound starts where that ended; what one chunk has
        // too much is dropped with it.
        (m.pcm, m.at) = (vec![9; 96_000 * block], 0);
        let mut end = S / 40;
        while let Some((from, long, pcm)) = m.next(S) {
            assert_eq!(from, end);
            assert!(pcm.iter().all(|b| *b == 9));
            end = from + long;
        }
        assert_eq!((end, m.sent), (S, 48_000));
    }
}
