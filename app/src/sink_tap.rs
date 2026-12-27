//! A pass-through media sink that sees what the encoder hands Media
//! Foundation's MP4 sink, before the MP4 sink takes it apart. By QuentinSoftpaw
//! (Finals Replay 0.4.0). Only used on AMD cards.
//!
//! The MP4 sink writes the setup the encoder reports into the file and drops
//! the one inside its key frames (MF_MPEG4SINK_SPSPPS_PASSTHROUGH doesn't
//! change that). If the two differ, nothing can decode the file, and the right
//! one is gone. This proxy keeps the SPS and PPS of the first frame that
//! carried any, for `avcc::correct`. Everything is forwarded unchanged.

use std::sync::Arc;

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

/// Wraps `inner` (an MP4 sink): returns the sink to hand the sink writer and
/// what it will have seen.
pub fn tap(inner: IMFMediaSink) -> Result<(IMFMediaSink, Arc<Mutex<Tapped>>)> {
    let fin: IMFFinalizableMediaSink = inner.cast()?;
    let seen = Arc::new(Mutex::new(Tapped::default()));
    let sink: IMFMediaSink = TapSink { inner, fin, streams: Mutex::new(Vec::new()), seen: seen.clone() }.into();
    Ok((sink, seen))
}

#[implement(IMFFinalizableMediaSink, IMFMediaSink, IMFClockStateSink)]
struct TapSink {
    inner: IMFMediaSink,
    fin: IMFFinalizableMediaSink,
    /// Wrappers handed out, by the inner stream's identifier.
    streams: Mutex<Vec<(u32, IMFStreamSink)>>,
    seen: Arc<Mutex<Tapped>>,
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
        let w: IMFStreamSink = TapStream { inner: s, seen: if video { Some(self.seen.clone()) } else { None } }.into();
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
        unsafe { self.inner.Shutdown() }
    }
}

impl IMFFinalizableMediaSink_Impl for TapSink_Impl {
    fn BeginFinalize(&self, cb: Ref<IMFAsyncCallback>, state: Ref<IUnknown>) -> Result<()> {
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
    seen: Option<Arc<Mutex<Tapped>>>,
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
        if let (Some(seen), Some(smp)) = (&self.seen, s.as_ref()) {
            let mut t = seen.lock();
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
