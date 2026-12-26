//! Footage health check over finished chunks.
//!
//! Reads every sample's timestamp straight from the MP4 through an
//! `IMFSourceReader` on the compressed streams (no decoding, so a two-minute
//! chunk takes a fraction of a second) and reports dropped / duplicate /
//! out-of-order frames, timestamp gaps, the keyframe interval and how far the
//! audio track ends from the video track.
//!
//! Note: the Standard engine papers over a dropped capture frame by sending
//! the previous frame again at the new timestamp, so those repeats are only
//! visible in the capture stats (`duplicated`), not here.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use serde::Serialize;
use windows::Win32::Media::MediaFoundation::*;
use windows::core::HSTRING;

#[derive(Debug, Clone, Serialize, Default)]
pub struct ChunkHealth {
    pub file: String,
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub video_frames: usize,
    pub video_s: f64,
    pub audio_s: Option<f64>,
    /// Audio end minus video end, in ms (positive: audio runs longer).
    pub av_drift_ms: Option<f64>,
    /// Samples whose time is below an earlier sample's (decode order). Non-zero
    /// means B-frames (reordering) or a broken writer.
    pub out_of_order: usize,
    /// Samples sharing a timestamp with another.
    pub duplicates: usize,
    /// Gaps between consecutive frames longer than 1.5 frame intervals.
    pub gaps: usize,
    pub max_gap_ms: f64,
    /// Frames missing according to the gaps (sum of gap/interval - 1).
    pub dropped_est: usize,
    pub keyframes: usize,
    pub keyframe_interval_avg_s: f64,
    pub keyframe_interval_max_s: f64,
    /// Video frames vs. duration x fps (1.0 = every slot filled).
    pub fill: f64,
    pub error: Option<String>,
}

impl ChunkHealth {
    pub fn ok(&self) -> bool {
        self.error.is_none() && self.out_of_order == 0 && self.duplicates == 0 && self.gaps == 0 && self.av_drift_ms.is_none_or(|d| d.abs() < 250.0)
    }
}

pub(crate) fn mf_start() -> Result<()> {
    use std::sync::OnceLock;
    static STARTED: OnceLock<bool> = OnceLock::new();
    let ok = *STARTED.get_or_init(|| unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).is_ok()
    });
    if ok { Ok(()) } else { Err(anyhow!("Media Foundation unavailable")) }
}

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;

struct Sample {
    ts: i64,
    dur: i64,
    key: bool,
}

/// Every sample of one stream: (time, duration, keyframe), in file order.
unsafe fn read_stream(r: &IMFSourceReader, stream: u32) -> Result<Vec<Sample>> {
    let mut out = Vec::new();
    unsafe {
        loop {
            let mut flags = 0u32;
            let mut ts = 0i64;
            let mut sample: Option<IMFSample> = None;
            r.ReadSample(stream, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample))?;
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                break;
            }
            let Some(s) = sample else { continue };
            let dur = s.GetSampleDuration().unwrap_or(0);
            let key = s.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0;
            out.push(Sample { ts, dur, key });
        }
    }
    Ok(out)
}

pub fn check_file(path: &Path) -> ChunkHealth {
    let mut h = ChunkHealth { file: path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(), ..Default::default() };
    if let Err(e) = check_into(path, &mut h) {
        h.error = Some(format!("{e:#}"));
    }
    h
}

fn check_into(path: &Path, h: &mut ChunkHealth) -> Result<()> {
    mf_start()?;
    unsafe {
        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 1)?;
        let attrs = attrs.ok_or_else(|| anyhow!("no attributes"))?;
        let r = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), &attrs).with_context(|| format!("open {}", path.display()))?;
        r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        r.SetStreamSelection(VIDEO, true)?;
        let vt = r.GetNativeMediaType(VIDEO, 0)?;
        let size = vt.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
        h.width = (size >> 32) as u32;
        h.height = (size & 0xffff_ffff) as u32;
        let fr = vt.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(30 << 32 | 1);
        h.fps = (fr >> 32) as f32 / ((fr & 0xffff_ffff) as f32).max(1.0);
        let video = read_stream(&r, VIDEO)?;
        let has_audio = r.SetStreamSelection(AUDIO, true).is_ok();
        let audio = if has_audio {
            r.SetStreamSelection(VIDEO, false)?;
            let v = windows::Win32::System::Com::StructuredStorage::PROPVARIANT::from(0i64);
            r.SetCurrentPosition(&windows::core::GUID::zeroed(), &v)?;
            read_stream(&r, AUDIO).ok()
        } else {
            None
        };
        analyse(h, &video, audio.as_deref());
    }
    Ok(())
}

fn analyse(h: &mut ChunkHealth, video: &[Sample], audio: Option<&[Sample]>) {
    let interval = 10_000_000.0 / h.fps.max(1.0) as f64;
    h.video_frames = video.len();
    let mut max_seen = i64::MIN;
    for s in video {
        if s.ts < max_seen {
            h.out_of_order += 1;
        }
        max_seen = max_seen.max(s.ts);
    }
    let mut ts: Vec<i64> = video.iter().map(|s| s.ts).collect();
    ts.sort_unstable();
    for w in ts.windows(2) {
        let d = (w[1] - w[0]) as f64;
        if d <= 0.0 {
            h.duplicates += 1;
        } else if d > interval * 1.5 {
            h.gaps += 1;
            h.dropped_est += ((d / interval).round() as usize).saturating_sub(1);
        }
        h.max_gap_ms = h.max_gap_ms.max(d / 10_000.0);
    }
    let v_start = ts.first().copied().unwrap_or(0);
    let v_end = video.iter().map(|s| s.ts + s.dur.max(interval as i64)).max().unwrap_or(0);
    h.video_s = (v_end - v_start) as f64 / 1e7;
    h.fill = if h.video_s > 0.0 { h.video_frames as f64 / (h.video_s * h.fps as f64) } else { 0.0 };
    let keys: Vec<i64> = {
        let mut k: Vec<i64> = video.iter().filter(|s| s.key).map(|s| s.ts).collect();
        k.sort_unstable();
        k
    };
    h.keyframes = keys.len();
    if keys.len() >= 2 {
        let gaps: Vec<f64> = keys.windows(2).map(|w| (w[1] - w[0]) as f64 / 1e7).collect();
        h.keyframe_interval_avg_s = gaps.iter().sum::<f64>() / gaps.len() as f64;
        h.keyframe_interval_max_s = gaps.iter().cloned().fold(0.0, f64::max);
    } else {
        h.keyframe_interval_max_s = h.video_s;
        h.keyframe_interval_avg_s = h.video_s;
    }
    if let Some(a) = audio.filter(|a| !a.is_empty()) {
        let a_start = a.iter().map(|s| s.ts).min().unwrap_or(0);
        let a_end = a.iter().map(|s| s.ts + s.dur).max().unwrap_or(0);
        h.audio_s = Some((a_end - a_start) as f64 / 1e7);
        h.av_drift_ms = Some((a_end - v_end) as f64 / 10_000.0);
    }
}

/// A single file, or every .mp4 in a directory (sorted by name = time).
pub fn check_path(p: &Path) -> Result<Vec<ChunkHealth>> {
    let files: Vec<PathBuf> = if p.is_dir() {
        let mut v: Vec<PathBuf> = std::fs::read_dir(p)?.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4"))).collect();
        v.sort();
        v
    } else {
        vec![p.to_path_buf()]
    };
    Ok(files.iter().map(|f| check_file(f)).collect())
}

pub fn format_table(r: &[ChunkHealth]) -> String {
    let mut s = String::from("file                              size       fps  frames   video_s  fill   ooo  dup  gaps  max_gap_ms  drop~  key_avg_s key_max_s  av_drift_ms  ok\n");
    for h in r {
        if let Some(e) = &h.error {
            s += &format!("{:<33} ERROR {e}\n", h.file);
            continue;
        }
        s += &format!(
            "{:<33} {:>4}x{:<5} {:>4.0} {:>7} {:>9.2} {:>5.3} {:>5} {:>4} {:>5} {:>11.1} {:>6} {:>10.2} {:>9.2} {:>12} {}\n",
            h.file, h.width, h.height, h.fps, h.video_frames, h.video_s, h.fill, h.out_of_order, h.duplicates, h.gaps, h.max_gap_ms, h.dropped_est,
            h.keyframe_interval_avg_s, h.keyframe_interval_max_s, h.av_drift_ms.map(|d| format!("{d:.0}")).unwrap_or("-".into()), if h.ok() { "yes" } else { "NO" }
        );
    }
    let good: Vec<&ChunkHealth> = r.iter().filter(|h| h.error.is_none()).collect();
    if !good.is_empty() {
        let n = good.len() as f64;
        let frames: usize = good.iter().map(|h| h.video_frames).sum();
        let gaps: usize = good.iter().map(|h| h.gaps).sum();
        let drop: usize = good.iter().map(|h| h.dropped_est).sum();
        let ooo: usize = good.iter().map(|h| h.out_of_order).sum();
        let dup: usize = good.iter().map(|h| h.duplicates).sum();
        let drift: Vec<f64> = good.iter().filter_map(|h| h.av_drift_ms).collect();
        let max_drift = drift.iter().cloned().fold(0.0f64, |a, b| a.max(b.abs()));
        let fill = good.iter().map(|h| h.fill).sum::<f64>() / n;
        s += &format!(
            "\nTOTAL {} chunks ({} errors): {frames} frames, fill {fill:.4}, {gaps} gaps (~{drop} frames missing, {:.3}%), {ooo} out-of-order, {dup} duplicate ts, max |A/V drift| {max_drift:.0} ms, {} chunks flagged\n",
            good.len(),
            r.len() - good.len(),
            drop as f64 / (frames + drop).max(1) as f64 * 100.0,
            good.iter().filter(|h| !h.ok()).count()
        );
    }
    s
}

// ---------------------------------------------------------------- does it play?
// Some graphics cards write files without any error that never play, or play
// as solid green or black. The checks above see only the frames' times, so a
// finished file can also be decoded (on the processor) and looked at.

/// Whether a recorded file plays.
#[derive(Debug, Clone, PartialEq)]
pub enum Plays {
    Yes,
    /// It doesn't, and why.
    No(&'static str),
    /// Too short, or black without a sign that the game showed anything (a
    /// loading screen): ask the next file.
    Unsure,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Look {
    Picture,
    /// Green as only an empty frame is: no real colour has both colour values
    /// near zero.
    Green,
    Black,
    /// The decoder says it's damaged: with the wrong setup in a file it still
    /// gives pictures, but none of them whole.
    Damaged,
}

fn look(f: &crate::align::FrameView) -> Look {
    if f.damaged {
        return Look::Damaged;
    }
    let (mut n, mut green, mut lit) = (0usize, 0usize, false);
    for y in (0..f.h).step_by(8) {
        for x in (0..f.w).step_by(8) {
            let Some((y, u, v)) = f.yuv(x, y) else { continue };
            n += 1;
            if u < 24 && v < 24 {
                green += 1;
            } else if y > 28 || u.abs_diff(128) > 12 || v.abs_diff(128) > 12 {
                lit = true;
            }
        }
    }
    if green * 5 > n * 4 {
        Look::Green
    } else if lit {
        Look::Picture
    } else {
        Look::Black
    }
}

/// What the looks at a file (those that could be decoded) come to. `at_bar`:
/// the one at a moment when the game itself showed the health bar.
fn judge(looks: &[Look], at_bar: Option<Look>) -> Plays {
    let all = || looks.iter().copied().chain(at_bar);
    if all().next().is_none() {
        Plays::No("no picture in it could be decoded")
    } else if all().any(|l| l == Look::Picture) {
        Plays::Yes
    } else if all().any(|l| l == Look::Green) {
        Plays::No("its picture is solid green")
    } else if all().any(|l| l == Look::Damaged) {
        Plays::No("its pictures are damaged")
    } else if at_bar.is_some() {
        Plays::No("its picture is black while the game showed one")
    } else {
        Plays::Unsure
    }
}

/// Decodes a few frames of a finished file and looks at them. `bar_ms`: when
/// (ms into the file) the health bar was seen on the game's own picture.
pub fn plays(path: &Path, len_ms: i64, bar_ms: Option<i64>) -> Plays {
    // Too short to tell, or something else holds the file.
    if len_ms < 3_000 || std::fs::File::open(path).is_err() {
        return Plays::Unsure;
    }
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    let r = match crate::align::Decoder::on_processor().open(path) {
        Ok(r) => r,
        Err(e) => {
            log::warn!("{}: {e:#}", path.display());
            return Plays::No("it doesn't open");
        }
    };
    // The game is being played: only the key frame before each place is
    // decoded. The health bar's moment is the exact one.
    let key = |ms: i64| r.seek(ms).ok().and_then(|_| r.next_with(look).ok()??.1);
    let looks: Vec<Look> = [len_ms / 10, len_ms / 2, len_ms * 9 / 10].into_iter().filter_map(key).collect();
    judge(&looks, bar_ms.and_then(|ms| crate::align::frame_at(&r, ms, look)))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn what_the_looks_at_a_file_come_to() {
        use Look::*;
        assert!(matches!(judge(&[], None), Plays::No(_)));
        assert!(matches!(judge(&[Green, Green], None), Plays::No(_)));
        assert!(matches!(judge(&[Black, Green], None), Plays::No(_)));
        assert!(matches!(judge(&[Black, Damaged], None), Plays::No(_)));
        assert_eq!(judge(&[Damaged, Picture], None), Plays::Yes);
        // One good picture is enough: a round can start or end in black.
        assert_eq!(judge(&[Green, Picture], None), Plays::Yes);
        assert_eq!(judge(&[Picture], Some(Black)), Plays::Yes);
        // Black alone may be a loading screen; with the health bar on the
        // game's own picture it can't be.
        assert_eq!(judge(&[Black, Black], None), Plays::Unsure);
        assert!(matches!(judge(&[Black, Black], Some(Black)), Plays::No(_)));
    }

    /// Writes 5 s of H.264 whose every frame is this brightness and colour,
    /// with a brighter block in it when `block`.
    fn write_mp4(path: &Path, y: u8, uv: u8, block: bool) {
        let (w, h) = (320, 240);
        let mut px = vec![y; w * h];
        if block {
            px[w * 100..w * 140].fill(200);
        }
        px.resize(w * h * 3 / 2, uv);
        write_picture(path, w, h, &px, 5);
    }

    /// Writes seconds of H.264 of this one NV12 picture.
    pub(crate) fn write_picture(path: &Path, w: usize, h: usize, px: &[u8], secs: i64) {
        let fps = 30i64;
        mf_start().unwrap();
        unsafe {
            let wr = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, None).unwrap();
            let kind = |sub: &windows::core::GUID| {
                let t = MFCreateMediaType().unwrap();
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).unwrap();
                t.SetGUID(&MF_MT_SUBTYPE, sub).unwrap();
                t.SetUINT64(&MF_MT_FRAME_SIZE, (w as u64) << 32 | h as u64).unwrap();
                t.SetUINT64(&MF_MT_FRAME_RATE, (fps as u64) << 32 | 1).unwrap();
                t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, 1 << 32 | 1).unwrap();
                t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32).unwrap();
                t
            };
            let out = kind(&MFVideoFormat_H264);
            out.SetUINT32(&MF_MT_AVG_BITRATE, 1_000_000).unwrap();
            let s = wr.AddStream(&out).unwrap();
            wr.SetInputMediaType(s, &kind(&MFVideoFormat_NV12), None).unwrap();
            wr.BeginWriting().unwrap();
            for i in 0..fps * secs {
                let buf = MFCreateMemoryBuffer(px.len() as u32).unwrap();
                let mut p = std::ptr::null_mut();
                buf.Lock(&mut p, None, None).unwrap();
                std::ptr::copy_nonoverlapping(px.as_ptr(), p, px.len());
                buf.Unlock().unwrap();
                buf.SetCurrentLength(px.len() as u32).unwrap();
                let smp = MFCreateSample().unwrap();
                smp.AddBuffer(&buf).unwrap();
                smp.SetSampleTime(i * 10_000_000 / fps).unwrap();
                smp.SetSampleDuration(10_000_000 / fps).unwrap();
                wr.WriteSample(s, &smp).unwrap();
            }
            wr.Finalize().unwrap();
        }
    }

    /// Whole files, as a card that can't would write them.
    #[test]
    fn files_that_do_not_play_are_found() {
        let dir = std::env::temp_dir().join(format!("ft-plays-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str, y: u8, uv: u8, block: bool| {
            let p = dir.join(name);
            write_mp4(&p, y, uv, block);
            p
        };
        let green = file("green.mp4", 0, 0, false);
        let black = file("black.mp4", 16, 128, false);
        let game = file("game.mp4", 16, 128, true);
        assert_eq!(plays(&green, 5_000, None), Plays::No("its picture is solid green"));
        assert_eq!(plays(&black, 5_000, None), Plays::Unsure);
        assert!(matches!(plays(&black, 5_000, Some(2_000)), Plays::No(_)));
        assert_eq!(plays(&game, 5_000, Some(2_000)), Plays::Yes);
        assert_eq!(plays(&game, 1_000, None), Plays::Unsure);
        // The good file with its decoder setup (avcC) gone, and one cut off
        // before its index was written.
        let whole = std::fs::read(&game).unwrap();
        let at = whole.windows(4).position(|w| w == b"avcC").unwrap();
        let bare = dir.join("bare.mp4");
        std::fs::write(&bare, [&whole[..at], b"free", &whole[at + 4..]].concat()).unwrap();
        assert!(matches!(plays(&bare, 5_000, None), Plays::No(_)));
        let cut = dir.join("cut.mp4");
        std::fs::write(&cut, &whole[..whole.len() / 4]).unwrap();
        assert!(matches!(plays(&cut, 5_000, None), Plays::No(_)));
        // Not there (any more): nothing to say about the card.
        assert_eq!(plays(&dir.join("gone.mp4"), 5_000, None), Plays::Unsure);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn v(ts: &[i64]) -> Vec<Sample> {
        ts.iter().enumerate().map(|(i, &t)| Sample { ts: t, dur: 333_333, key: i % 60 == 0 }).collect()
    }

    #[test]
    fn detects_gaps_dups_and_reordering() {
        let mut h = ChunkHealth { fps: 30.0, ..Default::default() };
        let f = 333_333i64;
        // 0,1,2, (3 missing), 4, 4 (dup), 6, 5 (out of order)
        analyse(&mut h, &v(&[0, f, 2 * f, 4 * f, 4 * f, 6 * f, 5 * f]), None);
        assert_eq!(h.duplicates, 1);
        assert_eq!(h.out_of_order, 1);
        assert_eq!(h.gaps, 1);
        assert_eq!(h.dropped_est, 1);
    }

    #[test]
    fn clean_stream_is_ok() {
        let mut h = ChunkHealth { fps: 30.0, ..Default::default() };
        let ts: Vec<i64> = (0..300).map(|i| i * 333_333).collect();
        let a = vec![Sample { ts: 0, dur: 100_000_000, key: true }];
        analyse(&mut h, &v(&ts), Some(&a));
        assert!(h.ok(), "{h:?}");
        assert_eq!(h.keyframes, 5);
        assert!((h.keyframe_interval_avg_s - 2.0).abs() < 0.01);
    }
}
