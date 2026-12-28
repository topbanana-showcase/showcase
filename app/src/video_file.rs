//! A video file while it's written (Media Foundation's sink writer): it always
//! ends properly, also one that is stopped or goes wrong partway.

use std::cell::OnceCell;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use windows::Win32::Media::MediaFoundation::*;
use windows::core::{HSTRING, Interface};

/// The longest that ending a stopped one is waited for. It takes about 30 ms;
/// Windows itself gives an encoder that doesn't answer 5 s.
pub(crate) const ENDS_IN: Duration = Duration::from_secs(8);

/// Just let go of partway, a video card's encoder is taken apart while a call of
/// its own still waits, and that call brought the whole app down (NVIDIA's, with
/// two at work). `finish` waits for the encoder, and so does dropping this.
///
/// Once something couldn't be written (the drive is full or gone), Windows
/// doesn't wait for the encoder any more, and no longer says which one it is. So
/// it's held from the start, and then never taken apart (see `end`).
pub(crate) struct VideoFile {
    w: Option<IMFSinkWriter>,
    /// The video card's, from `begin` on.
    encoder: OnceCell<IMFTransform>,
}

impl VideoFile {
    pub fn create(path: &Path, attrs: &IMFAttributes) -> Result<Self> {
        let w = unsafe { MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, attrs) };
        Ok(Self { w: Some(w.with_context(|| format!("create {}", path.display()))?), encoder: OnceCell::new() })
    }

    /// Its streams are set: samples can come.
    pub fn begin(&self) -> windows::core::Result<()> {
        if let Some(t) = card_encoder(self) {
            let _ = self.encoder.set(t);
        }
        unsafe { self.BeginWriting() }
    }

    /// Whether the video card makes the picture.
    pub fn on_card(&self) -> bool {
        self.encoder.get().is_some()
    }

    /// All that was handed over goes in, and then it plays.
    pub fn finish(mut self) -> windows::core::Result<()> {
        self.w.take().map_or(Ok(()), |w| end(w, self.encoder.take()))
    }
}

impl std::ops::Deref for VideoFile {
    type Target = IMFSinkWriter;
    fn deref(&self) -> &IMFSinkWriter {
        self.w.as_ref().expect("only `finish` takes it")
    }
}

impl Drop for VideoFile {
    fn drop(&mut self) {
        struct Whole(IMFSinkWriter, Option<IMFTransform>);
        // Any thread may use them.
        unsafe impl Send for Whole {}
        let Some(w) = self.w.take().map(|w| Whole(w, self.encoder.take())) else { return };
        let ended = within(ENDS_IN, move || {
            let all = w;
            let Whole(w, encoder) = all;
            let _ = end(w, encoder);
        });
        if !ended {
            log::warn!("a stopped video takes long to end: left to itself");
        }
    }
}

/// Ends the file. If that fails, its encoder may still be at work, and nothing
/// says when it's done: it stays in memory for as long as the app runs.
fn end(w: IMFSinkWriter, encoder: Option<IMFTransform>) -> windows::core::Result<()> {
    let ended = unsafe { w.Finalize() };
    if ended.is_err() {
        std::mem::forget(encoder);
    }
    ended
}

/// The video card's encoder that a file's streams use; none: the processor's.
pub(crate) fn card_encoder(w: &IMFSinkWriter) -> Option<IMFTransform> {
    let w = w.cast::<IMFSinkWriterEx>().ok()?;
    for (stream, i) in (0..2).flat_map(|s| (0..8).map(move |i| (s, i))) {
        let (mut kind, mut t) = (windows::core::GUID::zeroed(), None);
        let found = unsafe { w.GetTransformForStream(stream, i, Some(&mut kind), &mut t) }.is_ok();
        let on_card = |t: &IMFTransform| unsafe { t.GetAttributes().and_then(|a| a.GetUINT32(&MF_TRANSFORM_ASYNC)) } == Ok(1);
        if let Some(t) = t.filter(|t| found && kind == MFT_CATEGORY_VIDEO_ENCODER && on_card(t)) {
            return Some(t);
        }
    }
    None
}

/// Runs it on a thread of its own and waits this long at most: a driver that
/// hangs there holds up nothing else. Whether it was over by then.
fn within(most: Duration, work: impl FnOnce() + Send + 'static) -> bool {
    let (over, done) = std::sync::mpsc::channel();
    let all = move || {
        work();
        let _ = over.send(());
    };
    std::thread::Builder::new().name("ends a video".into()).spawn(all).is_ok() && done.recv_timeout(most).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoder::{AUDIO_BLOCK, AUDIO_RATE};
    use crate::encoder_hw::{audio_type, write_audio};

    #[test]
    fn one_let_go_of_partway_is_ended() {
        let dir = std::env::temp_dir().join(format!("fr-video-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        crate::health::mf_start().unwrap();
        let begin = |name: &str| unsafe {
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 1).unwrap();
            let attrs = attrs.unwrap();
            attrs.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4).unwrap();
            let w = VideoFile::create(&dir.join(name), &attrs).unwrap();
            let s = w.AddStream(&audio_type(&MFAudioFormat_AAC, 20_000).unwrap()).unwrap();
            w.SetInputMediaType(s, &audio_type(&MFAudioFormat_PCM, AUDIO_RATE * AUDIO_BLOCK).unwrap(), None).unwrap();
            w.begin().unwrap();
            for n in 0..50 {
                write_audio(&w, s, &vec![7; (AUDIO_RATE / 50 * AUDIO_BLOCK) as usize], n * 200_000, 200_000).unwrap();
            }
            w
        };
        // Only one that was ended has its table of contents.
        let whole = |name: &str| std::fs::read(dir.join(name)).unwrap().windows(4).any(|w| w == b"moov");
        begin("finished.mp4").finish().unwrap();
        drop(begin("stopped.mp4"));
        assert_eq!((whole("finished.mp4"), whole("stopped.mp4")), (true, true));
        // And nobody holds it any more: the half-made file can go.
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn one_that_hangs_holds_up_nothing() {
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let t = std::time::Instant::now();
        assert!(!within(Duration::from_millis(50), move || drop(wait.recv())));
        assert!(t.elapsed() < Duration::from_secs(5));
        drop(go);
        assert!(within(Duration::from_secs(10), || {}));
    }

    /// The recorder ends its own, sound tracks are made without a video card, and
    /// so is `cardtry`'s still picture. Anything else goes through `VideoFile`.
    #[test]
    fn nobody_makes_a_video_without_it() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut own: Vec<_> = std::fs::read_dir(src).unwrap().map(|f| f.unwrap().path()).filter(|p| p.is_file()).collect();
        own.retain(|p| std::fs::read_to_string(p).unwrap_or_default().contains("MFCreateSinkWriterFromURL("));
        let mut own: Vec<_> = own.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        own.sort();
        assert_eq!(own, ["cardtry.rs", "encoder_hw.rs", "track_writer.rs", "unread_tests.rs", "video_file.rs"]);
    }
}
