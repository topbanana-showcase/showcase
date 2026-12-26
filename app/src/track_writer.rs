//! Writes one separate sound track (see `tracks`) to its own AAC file next to
//! a chunk. The file is opened on the writer's own thread, so starting a
//! chunk never waits for it; anything that fails only loses that track.

use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

use anyhow::{Context, Result, anyhow};
use crossbeam_channel::{Sender, unbounded};
use windows::Win32::Media::MediaFoundation::*;
use windows::core::HSTRING;

use crate::encoder::{AUDIO_BLOCK, AUDIO_RATE};
use crate::encoder_hw::{audio_type, write_audio};
use crate::tracks::Track;

pub struct TrackWriter {
    pub track: Track,
    pub path: PathBuf,
    tx: Option<Sender<Vec<u8>>>,
    thread: Option<JoinHandle<Result<u64>>>,
}

impl TrackWriter {
    pub fn new(path: &Path, track: Track) -> Self {
        let (tx, rx) = unbounded::<Vec<u8>>();
        let p = path.to_path_buf();
        let thread = std::thread::Builder::new()
            .name(format!("track-{}", track.key()))
            .spawn(move || -> Result<u64> {
                crate::health::mf_start()?;
                let w = unsafe { open(&p, track) };
                let (w, stream) = match w {
                    Ok(x) => x,
                    Err(e) => {
                        while rx.recv().is_ok() {}
                        return Err(e);
                    }
                };
                let mut frames = 0u64;
                let mut err = None;
                while let Ok(pcm) = rx.recv() {
                    if err.is_some() || pcm.is_empty() {
                        continue;
                    }
                    let n = (pcm.len() / AUDIO_BLOCK as usize) as u64;
                    let ts = (frames as i128 * 10_000_000 / AUDIO_RATE as i128) as i64;
                    let dur = (n as i128 * 10_000_000 / AUDIO_RATE as i128) as i64;
                    if let Err(e) = unsafe { write_audio(&w, stream, &pcm, ts, dur) } {
                        err = Some(e);
                    }
                    frames += n;
                }
                let fin = unsafe { w.Finalize() };
                if let Some(e) = err {
                    return Err(e);
                }
                if frames > 0 {
                    fin.context("finish the track file")?;
                }
                Ok(frames)
            })
            .ok();
        Self { track, path: path.to_path_buf(), tx: Some(tx), thread }
    }

    /// Continuous s16 stereo 48 kHz from the chunk start (see `tracks::Lineup`).
    pub fn send(&self, pcm: Vec<u8>) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(pcm);
        }
    }

    /// Waits for the file to be finished. A track with no sound or a failed
    /// one is removed, so the replay simply doesn't offer it.
    pub fn finish(mut self) {
        drop(self.tx.take());
        let r = match self.thread.take() {
            Some(t) => t.join().unwrap_or_else(|_| Err(anyhow!("track writer panicked"))),
            None => Err(anyhow!("track writer never started")),
        };
        match r {
            Ok(frames) if frames > 0 => {}
            Ok(_) => {
                let _ = std::fs::remove_file(&self.path);
            }
            Err(e) => {
                log::warn!("{} track {}: {e:#}", self.track.key(), self.path.display());
                let _ = std::fs::remove_file(&self.path);
            }
        }
    }
}

impl Drop for TrackWriter {
    fn drop(&mut self) {
        drop(self.tx.take());
    }
}

unsafe fn open(path: &Path, track: Track) -> Result<(IMFSinkWriter, u32)> {
    unsafe {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 2)?;
        let attrs = attrs.ok_or_else(|| anyhow!("no attributes"))?;
        attrs.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
        let w = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, &attrs).with_context(|| format!("create {}", path.display()))?;
        let aout = audio_type(&MFAudioFormat_AAC, track.aac_bytes_per_sec())?;
        aout.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)?;
        let s = w.AddStream(&aout).context("AddStream(aac)")?;
        let ain = audio_type(&MFAudioFormat_PCM, AUDIO_RATE * AUDIO_BLOCK)?;
        ain.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, AUDIO_BLOCK)?;
        w.SetInputMediaType(s, &ain, None).context("SetInputMediaType(pcm)")?;
        w.BeginWriting().context("BeginWriting")?;
        Ok((w, s))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes a real AAC file through Media Foundation.
    /// `cargo test --lib -- --ignored track_file_is_written`
    #[test]
    #[ignore]
    fn track_file_is_written() {
        let dir = std::env::temp_dir().join(format!("fr-track-test-{}", std::process::id()));
        let p = dir.join("c.game.m4a");
        let w = TrackWriter::new(&p, Track::Game);
        // Two seconds of a 440 Hz tone in 10 ms packets.
        for k in 0..200 {
            let mut pcm = Vec::new();
            for i in 0..480 {
                let t = (k * 480 + i) as f32 / AUDIO_RATE as f32;
                let v = ((t * 440.0 * std::f32::consts::TAU).sin() * 8000.0) as i16;
                pcm.extend_from_slice(&v.to_le_bytes());
                pcm.extend_from_slice(&v.to_le_bytes());
            }
            w.send(pcm);
        }
        w.finish();
        let len = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        // ~160 kbps for 2 s is about 40 kB.
        assert!(len > 20_000 && len < 80_000, "{len} bytes");
        // A track that got no sound leaves no file.
        let q = dir.join("c.mic.m4a");
        TrackWriter::new(&q, Track::Mic).finish();
        assert!(!q.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
