//! A pass-through media sink that sees what the encoder hands Media
//! Foundation's MP4 sink, before the MP4 sink takes it apart. By QuentinSoftpaw
//! (Finals Replay 0.4.0). Only used on AMD cards.
//!
//! The MP4 sink writes the setup the encoder reports into the file and drops
//! the one inside its key frames (MF_MPEG4SINK_SPSPPS_PASSTHROUGH doesn't
//! change that). If the two differ, nothing can decode the file, and the right
//! one is gone. This proxy keeps the SPS and PPS of the first frame that
//! carried any, for `avcc::correct`. Everything is forwarded unchanged.
//!
//! It can also end the file when the encoder never comes back (`Ending`), on
//! every card.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::Context;
use parking_lot::Mutex;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::core::{GUID, HRESULT, IUnknown, Interface, Ref, Result, implement};

/// Frames looked at: the first is a key frame, and they come every 2 seconds.
/// An encoder that sent no setup by then doesn't.
const LOOK: usize = 300;

/// What the encoder's first frames held.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Tapped {
    /// What the first frame was made of (see `avcc::kind`), for the log.
    pub first: Vec<u8>,
    /// SPS and PPS units of the first frame that carried any.
    pub sent: Vec<Vec<u8>>,
    frames: usize,
}

impl Tapped {
    fn done(&self) -> bool {
        !self.sent.is_empty() || self.frames >= LOOK
    }

    /// Looks at one encoded frame.
    fn record(&mut self, frame: &[u8]) {
        let units = crate::avcc::units(frame);
        if self.frames == 0 {
            self.first = units.iter().map(|u| crate::avcc::kind(u)).collect();
        }
        self.frames += 1;
        self.sent = units.iter().filter(|u| matches!(crate::avcc::kind(u), 7 | 8)).map(|u| u.to_vec()).collect();
    }
}

/// Who ends the file. Only one does: whoever takes it from `Open`.
enum End {
    Open(Rest),
    /// The sink writer, as always.
    Writer,
    /// `Ending::end`. Nothing of the writer's reaches the file any more.
    Here,
}

/// What it takes to end the file without the sink writer.
struct Rest {
    sink: IMFMediaSink,
    fin: IMFFinalizableMediaSink,
    /// Known where the sink was made here.
    file: Option<IMFByteStream>,
}
// Any thread may use Media Foundation's sinks and streams.
unsafe impl Send for Rest {}

/// Told when the MP4 sink has written the file's index.
#[implement(IMFAsyncCallback)]
struct Ended {
    fin: IMFFinalizableMediaSink,
    over: std::sync::mpsc::Sender<Result<()>>,
}

impl IMFAsyncCallback_Impl for Ended_Impl {
    fn GetParameters(&self, _flags: *mut u32, _queue: *mut u32) -> Result<()> {
        Err(windows::Win32::Foundation::E_NOTIMPL.into())
    }
    fn Invoke(&self, r: Ref<IMFAsyncResult>) -> Result<()> {
        let _ = self.over.send(unsafe { self.fin.EndFinalize(r.as_ref()) });
        Ok(())
    }
}

impl Rest {
    fn end(self) -> anyhow::Result<()> {
        let index = || unsafe {
            for i in 0..self.sink.GetStreamSinkCount()? {
                // Sound waiting for its picture, or the other way round, goes in too.
                let _ = self.sink.GetStreamSinkByIndex(i)?.PlaceMarker(MFSTREAMSINK_MARKER_ENDOFSEGMENT, std::ptr::null(), std::ptr::null());
            }
            let (over, done) = std::sync::mpsc::channel();
            let told: IMFAsyncCallback = Ended { fin: self.fin.clone(), over }.into();
            self.fin.BeginFinalize(&told, None)?;
            done.recv()??;
            anyhow::Ok(())
        };
        let written = index();
        // The writer that hangs still holds the sink: without this the file
        // would stay open until the app is closed.
        unsafe {
            let _ = self.sink.Shutdown();
            if let Some(f) = &self.file {
                let _ = f.Close();
            }
        }
        written
    }
}

/// What went through to the file.
pub struct Tap {
    pub seen: Mutex<Tapped>,
    /// Pictures that reached the file.
    pub reached: AtomicU64,
    pub ending: Arc<Ending>,
}

/// A way to end a file its sink writer never ends.
pub struct Ending(Mutex<End>);

impl Ending {
    fn new(sink: IMFMediaSink, file: Option<IMFByteStream>) -> Result<Self> {
        let fin = sink.cast()?;
        Ok(Self(Mutex::new(End::Open(Rest { sink, fin, file }))))
    }

    /// Of a sink writer that made its MP4 sink itself, once it has begun.
    /// Nothing of the recording goes through here, so it can't be told whether
    /// the writer is already ending the file: only for one given up on.
    pub fn of(w: &IMFSinkWriter) -> Result<Self> {
        let mut sink: Option<IMFMediaSink> = None;
        unsafe { w.GetServiceForStream(MF_SINK_WRITER_MEDIASINK.0 as u32, &GUID::zeroed(), &IMFMediaSink::IID, &mut sink as *mut _ as *mut *mut core::ffi::c_void)? };
        Self::new(sink.ok_or(MF_E_SHUTDOWN)?, None)
    }

    /// Whether the file was ended by `end`.
    pub fn ended_here(&self) -> bool {
        matches!(*self.0.lock(), End::Here)
    }

    /// The encoder doesn't come back, so the sink writer waits for it for ever
    /// and never writes the index, without which nothing plays: ends the file
    /// with all that has reached it. False: the sink writer is past the encoder
    /// and ending it itself.
    pub fn end(&self, most: Duration) -> anyhow::Result<bool> {
        let rest = {
            let mut end = self.0.lock();
            match std::mem::replace(&mut *end, End::Here) {
                End::Open(rest) => rest,
                other => {
                    *end = other;
                    return Ok(false);
                }
            }
        };
        let (over, done) = std::sync::mpsc::channel();
        let work = move || drop(over.send(rest.end()));
        std::thread::Builder::new().name("ends a video".into()).spawn(work)?;
        done.recv_timeout(most).context("the file doesn't answer")??;
        Ok(true)
    }

    /// The sink writer ends the file itself; an error if that was done here.
    pub fn writers(&self) -> Result<()> {
        let mut end = self.0.lock();
        if matches!(*end, End::Here) {
            return Err(MF_E_SHUTDOWN.into());
        }
        *end = End::Writer;
        Ok(())
    }
}

/// Wraps `inner` (an MP4 sink writing to `file`): returns the sink to hand the
/// sink writer and what it will have seen.
pub fn tap(inner: IMFMediaSink, file: IMFByteStream) -> Result<(IMFMediaSink, Arc<Tap>)> {
    let fin: IMFFinalizableMediaSink = inner.cast()?;
    let ending = Arc::new(Ending::new(inner.clone(), Some(file))?);
    let tap = Arc::new(Tap { seen: Mutex::default(), reached: AtomicU64::new(0), ending });
    let sink: IMFMediaSink = TapSink { inner, fin, streams: Mutex::new(Vec::new()), tap: tap.clone() }.into();
    Ok((sink, tap))
}

#[implement(IMFFinalizableMediaSink, IMFMediaSink, IMFClockStateSink)]
struct TapSink {
    inner: IMFMediaSink,
    fin: IMFFinalizableMediaSink,
    /// Wrappers handed out, by the inner stream's identifier.
    streams: Mutex<Vec<(u32, IMFStreamSink)>>,
    tap: Arc<Tap>,
}

impl TapSink {
    /// The wrapper for an inner stream; only the first video stream is tapped.
    fn wrap(&self, s: IMFStreamSink) -> Result<IMFStreamSink> {
        let id = unsafe { s.GetIdentifier()? };
        let mut v = self.streams.lock();
        if let Some((_, w)) = v.iter().find(|(i, _)| *i == id) {
            return Ok(w.clone());
        }
        let video = unsafe { s.GetMediaTypeHandler().and_then(|h| h.GetMajorType()).is_ok_and(|m| m == MFMediaType_Video) };
        let w: IMFStreamSink = TapStream { inner: s, video, tap: self.tap.clone() }.into();
        v.push((id, w.clone()));
        Ok(w)
    }
}

impl IMFMediaSink_Impl for TapSink_Impl {
    fn GetCharacteristics(&self) -> Result<u32> {
        unsafe { self.inner.GetCharacteristics() }
    }
    fn AddStreamSink(&self, id: u32, t: Ref<IMFMediaType>) -> Result<IMFStreamSink> {
        let s = unsafe { self.inner.AddStreamSink(id, t.as_ref())? };
        self.wrap(s)
    }
    fn RemoveStreamSink(&self, id: u32) -> Result<()> {
        self.streams.lock().retain(|(i, _)| *i != id);
        unsafe { self.inner.RemoveStreamSink(id) }
    }
    fn GetStreamSinkCount(&self) -> Result<u32> {
        unsafe { self.inner.GetStreamSinkCount() }
    }
    fn GetStreamSinkByIndex(&self, i: u32) -> Result<IMFStreamSink> {
        let s = unsafe { self.inner.GetStreamSinkByIndex(i)? };
        self.wrap(s)
    }
    fn GetStreamSinkById(&self, id: u32) -> Result<IMFStreamSink> {
        let s = unsafe { self.inner.GetStreamSinkById(id)? };
        self.wrap(s)
    }
    fn SetPresentationClock(&self, c: Ref<IMFPresentationClock>) -> Result<()> {
        unsafe { self.inner.SetPresentationClock(c.as_ref()) }
    }
    fn GetPresentationClock(&self) -> Result<IMFPresentationClock> {
        unsafe { self.inner.GetPresentationClock() }
    }
    fn Shutdown(&self) -> Result<()> {
        self.streams.lock().clear();
        self.tap.ending.writers()?;
        unsafe { self.inner.Shutdown() }
    }
}

impl IMFFinalizableMediaSink_Impl for TapSink_Impl {
    fn BeginFinalize(&self, cb: Ref<IMFAsyncCallback>, state: Ref<IUnknown>) -> Result<()> {
        self.tap.ending.writers()?;
        unsafe { self.fin.BeginFinalize(cb.as_ref(), state.as_ref()) }
    }
    fn EndFinalize(&self, r: Ref<IMFAsyncResult>) -> Result<()> {
        unsafe { self.fin.EndFinalize(r.as_ref()) }
    }
}

impl IMFClockStateSink_Impl for TapSink_Impl {
    fn OnClockStart(&self, t: i64, off: i64) -> Result<()> {
        unsafe { self.inner.cast::<IMFClockStateSink>()?.OnClockStart(t, off) }
    }
    fn OnClockStop(&self, t: i64) -> Result<()> {
        unsafe { self.inner.cast::<IMFClockStateSink>()?.OnClockStop(t) }
    }
    fn OnClockPause(&self, t: i64) -> Result<()> {
        unsafe { self.inner.cast::<IMFClockStateSink>()?.OnClockPause(t) }
    }
    fn OnClockRestart(&self, t: i64) -> Result<()> {
        unsafe { self.inner.cast::<IMFClockStateSink>()?.OnClockRestart(t) }
    }
    fn OnClockSetRate(&self, t: i64, r: f32) -> Result<()> {
        unsafe { self.inner.cast::<IMFClockStateSink>()?.OnClockSetRate(t, r) }
    }
}

#[implement(IMFStreamSink, IMFMediaEventGenerator)]
struct TapStream {
    inner: IMFStreamSink,
    video: bool,
    tap: Arc<Tap>,
}

impl IMFMediaEventGenerator_Impl for TapStream_Impl {
    fn GetEvent(&self, flags: MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS) -> Result<IMFMediaEvent> {
        unsafe { self.inner.GetEvent(flags) }
    }
    fn BeginGetEvent(&self, cb: Ref<IMFAsyncCallback>, state: Ref<IUnknown>) -> Result<()> {
        unsafe { self.inner.BeginGetEvent(cb.as_ref(), state.as_ref()) }
    }
    fn EndGetEvent(&self, r: Ref<IMFAsyncResult>) -> Result<IMFMediaEvent> {
        unsafe { self.inner.EndGetEvent(r.as_ref()) }
    }
    fn QueueEvent(&self, met: u32, ext: *const GUID, hr: HRESULT, v: *const PROPVARIANT) -> Result<()> {
        unsafe { self.inner.QueueEvent(met, ext, hr, v) }
    }
}

impl IMFStreamSink_Impl for TapStream_Impl {
    fn GetMediaSink(&self) -> Result<IMFMediaSink> {
        unsafe { self.inner.GetMediaSink() }
    }
    fn GetIdentifier(&self) -> Result<u32> {
        unsafe { self.inner.GetIdentifier() }
    }
    fn GetMediaTypeHandler(&self) -> Result<IMFMediaTypeHandler> {
        unsafe { self.inner.GetMediaTypeHandler() }
    }
    fn ProcessSample(&self, s: Ref<IMFSample>) -> Result<()> {
        if self.tap.ending.ended_here() {
            return Err(MF_E_SHUTDOWN.into());
        }
        if let (true, Some(smp)) = (self.video, s.as_ref()) {
            self.tap.reached.fetch_add(1, Ordering::Relaxed);
            let mut t = self.tap.seen.lock();
            if !t.done() {
                // Reading a sample's bytes doesn't change it.
                unsafe {
                    if let Ok(buf) = smp.ConvertToContiguousBuffer() {
                        let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
                        if buf.Lock(&mut p, None, Some(&mut len)).is_ok() {
                            t.record(std::slice::from_raw_parts(p, len as usize));
                            let _ = buf.Unlock();
                        }
                    }
                }
            }
        }
        unsafe { self.inner.ProcessSample(s.as_ref()) }
    }
    fn PlaceMarker(&self, kind: MFSTREAMSINK_MARKER_TYPE, value: *const PROPVARIANT, ctx: *const PROPVARIANT) -> Result<()> {
        unsafe { self.inner.PlaceMarker(kind, value, ctx) }
    }
    fn Flush(&self) -> Result<()> {
        unsafe { self.inner.Flush() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_setup_of_the_first_frame_that_has_one() {
        let mut t = Tapped::default();
        t.record(&[0, 0, 0, 1, 0x09, 0x10, 0, 0, 1, 0x65, 4]);
        assert!(!t.done());
        t.record(&[0, 0, 0, 1, 0x09, 0x10, 0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 3, 0, 0, 1, 0x65, 4, 5]);
        assert!(t.done());
        assert_eq!(t.first, [9, 5]);
        assert_eq!(t.sent, [vec![0x67, 1, 2], vec![0x68, 3]]);
    }
}
