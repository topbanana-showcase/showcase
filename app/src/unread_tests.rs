//! A recording that can't be read, in whole or in part, never costs the
//! report anything (tests of `postmatch`).

use super::*;
use crate::session::{ChunkRef, EventKind, SessionManager};
use crate::types::Source;

/// Three files of ten seconds: the round is 0-30 s.
const FILES: [&str; 3] = ["a.mp4", "b.mp4", "c.mp4"];

/// A grey video that opens and shows nothing, `secs` long: big soft blocks
/// that keep changing, so its bytes are spread over its length.
pub(super) fn grey_video(path: &std::path::Path, secs: i64) {
    video(path, secs, 200_000, 0);
}

/// The same with `grain` on it, for a file that takes all of `bits`.
pub(crate) fn video(path: &std::path::Path, secs: i64, bits: u32, grain: u32) {
    video_sized(path, secs, bits, grain, (320, 192));
}

#[allow(non_snake_case)]
pub(crate) fn video_sized(path: &std::path::Path, secs: i64, bits: u32, grain: u32, (W, H): (u32, u32)) {
    use windows::Win32::Media::MediaFoundation::*;
    use windows::core::HSTRING;
    const FPS: i64 = 10;
    crate::health::mf_start().unwrap();
    let noise = |i: i64| (i as u32).wrapping_mul(2_654_435_761) >> 16;
    let kind = |sub| unsafe {
        let t = MFCreateMediaType().unwrap();
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).unwrap();
        t.SetGUID(&MF_MT_SUBTYPE, sub).unwrap();
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32).unwrap();
        t.SetUINT64(&MF_MT_FRAME_SIZE, ((W as u64) << 32) | H as u64).unwrap();
        t.SetUINT64(&MF_MT_FRAME_RATE, ((FPS as u64) << 32) | 1).unwrap();
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1 << 32) | 1).unwrap();
        t
    };
    unsafe {
        let mut attrs = None;
        MFCreateAttributes(&mut attrs, 2).unwrap();
        let attrs = attrs.unwrap();
        attrs.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1).unwrap();
        attrs.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4).unwrap();
        let w = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, &attrs).unwrap();
        let out = kind(&MFVideoFormat_H264);
        out.SetUINT32(&MF_MT_AVG_BITRATE, bits).unwrap();
        let stream = w.AddStream(&out).unwrap();
        w.SetInputMediaType(stream, &kind(&MFVideoFormat_NV12), None).unwrap();
        w.BeginWriting().unwrap();
        let size = W * H * 3 / 2;
        for n in 0..secs * FPS {
            let buf = MFCreateMemoryBuffer(size).unwrap();
            let mut p = std::ptr::null_mut();
            buf.Lock(&mut p, None, None).unwrap();
            for i in 0..(W * H) as i64 {
                *p.add(i as usize) = 80 + ((i % W as i64 / 32 + i / W as i64 / 32 + n) % 5 * 6) as u8 + (noise(i + n * 7_919) % (grain + 1)) as u8;
            }
            std::ptr::write_bytes(p.add((W * H) as usize), 128, (W * H / 2) as usize);
            buf.Unlock().unwrap();
            buf.SetCurrentLength(size).unwrap();
            let s = MFCreateSample().unwrap();
            s.AddBuffer(&buf).unwrap();
            s.SetSampleTime(n * 10_000_000 / FPS).unwrap();
            s.SetSampleDuration(10_000_000 / FPS).unwrap();
            w.WriteSample(stream, &s).unwrap();
        }
        w.Finalize().unwrap();
    }
}

/// The video with its contents list moved to the front, then cut short: it
/// opens, and breaks off partway.
fn cut_short(path: &std::path::Path) {
    let v = std::fs::read(path).unwrap();
    let at = |b: &[u8], i: usize| u32::from_be_bytes(b[i..i + 4].try_into().unwrap());
    let (mut head, mut list, mut data) = (Vec::new(), Vec::new(), Vec::new());
    let mut i = 0;
    while i < v.len() {
        let n = at(&v, i) as usize;
        let part = v[i..i + n].to_vec();
        match &v[i + 4..i + 8] {
            b"ftyp" => head = part,
            b"moov" => list = part,
            _ => data.extend(part),
        }
        i += n;
    }
    // Where the frames are, now that the list is before them.
    let i = list.windows(4).position(|w| w == b"stco").unwrap() + 8;
    for k in 0..at(&list, i) as usize {
        let to = i + 4 + 4 * k;
        let moved = at(&list, to) + list.len() as u32;
        list[to..to + 4].copy_from_slice(&moved.to_be_bytes());
    }
    data.truncate(data.len() * 6 / 10);
    std::fs::write(path, [head, list, data].concat()).unwrap();
}

fn elim(t: i64, victim: &str) -> Signal {
    Signal::Elim { t, victim: Some(victim.into()), source: Source::Popup, confidence: 0.9 }
}

fn death(t: i64, killer: &str) -> Signal {
    Signal::Death { t, killer: Some(killer.into()), source: Source::DeathScreen, confidence: 0.9 }
}

fn chat(t: i64, name: &str) -> Signal {
    Signal::Chat { t, kind: crate::lobby::ChatKind::Joined, name: name.into() }
}

/// A report with something in each file's stretch of its one round, its
/// rounds to be read (again).
fn game() -> Session {
    let mut m = SessionManager::new("Ranger");
    for t in (0..=20_000).step_by(1000) {
        m.on_signal(&Signal::InMatch { t, clock: None });
    }
    let mut s = m.session.take().unwrap();
    s.matches[0].started_ms = 0;
    s.matches[0].ended_ms = Some(30_000);
    s.ended_ms = Some(30_000);
    s.round_reading_off = true;
    s.mode = Some("Quick Cash".into());
    s.map = Some("Monaco".into());
    s.art = ART_VERSION;
    s.chunks = (0..3).map(|i| ChunkRef::new(FILES[i as usize], i * 10_000, (i + 1) * 10_000)).collect();
    crate::session::apply_round_signals(&mut s, &[elim(5_000, "Alpha"), chat(6_000, "Alpha"), elim(15_000, "Bravo"), chat(16_000, "Bravo"), elim(25_000, "Charlie"), chat(26_000, "Charlie")]);
    assert_eq!(elims(&s), [5_000, 15_000, 25_000]);
    s
}

fn times(s: &Session, kind: EventKind) -> Vec<i64> {
    use crate::session::EventStatus::*;
    s.matches[0].events.iter().filter(|e| e.kind == kind && !matches!(e.status, Duplicate | Removed | Misread)).map(|e| e.t_ms).collect()
}

fn elims(s: &Session) -> Vec<i64> {
    times(s, EventKind::Elim)
}

fn store(name: &str, s: &Session) -> Store {
    let dir = std::env::temp_dir().join(format!("finals_unread_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let st = Store::new(&dir).unwrap();
    st.save_session(s).unwrap();
    st
}

/// The report as saved, for comparing whole.
fn saved(st: &Store, s: &Session) -> serde_json::Value {
    serde_json::to_value(st.load_session(&s.id).unwrap()).unwrap()
}

/// None of the files can be read: the read fails, and the report is as it was.
fn fails_and_changes_nothing(name: &str, write: impl Fn(&std::path::Path)) {
    let mut s = game();
    // Nothing done on it yet, not even the map's picture or the results.
    (s.art, s.map) = (0, None);
    s.matches[0].map = None;
    let st = store(name, &s);
    for f in FILES {
        write(&st.chunk_path(f));
    }
    let before = saved(&st, &s);
    let r = run(&st, &s.id, &|| false);
    assert_eq!(saved(&st, &s), before, "the report changed");
    assert!(r.is_err(), "a recording that can't be read counted as read");
    assert!(pending(&st.load_session(&s.id).unwrap()));
    let _ = std::fs::remove_dir_all(&st.root);
}

#[test]
fn missing_files_fail_the_read_and_the_report_stays() {
    fails_and_changes_nothing("missing", |_| ());
}

#[test]
fn files_that_wont_open_fail_the_read_and_the_report_stays() {
    fails_and_changes_nothing("wont_open", |p| std::fs::write(p, b"not a video").unwrap());
}

/// One of three files can't be read: its stretch stays as the report had
/// it, the rest is the new read's (which sees nothing in a grey video).
fn keeps_the_bad_files_stretch(name: &str, bad: impl Fn(&std::path::Path)) {
    let s = game();
    let st = store(name, &s);
    grey_video(&st.chunk_path("a.mp4"), 10);
    bad(&st.chunk_path("b.mp4"));
    grey_video(&st.chunk_path("c.mp4"), 10);
    run(&st, &s.id, &|| false).unwrap();
    let got = st.load_session(&s.id).unwrap();
    assert_eq!(elims(&got), [15_000]);
    assert_eq!(got.matches[0].chat.iter().map(|c| c.t_ms).collect::<Vec<_>>(), [16_000]);
    // Said on the report; not tried again and again.
    assert_eq!(serde_json::to_value(&got).unwrap()["unread_parts"], serde_json::json!([format!("0:10 to 0:20 of {}", got.matches[0].label)]));
    assert!(!pending(&got));
    let _ = std::fs::remove_dir_all(&st.root);
}

#[test]
fn one_missing_file_among_good_ones_keeps_its_stretch() {
    keeps_the_bad_files_stretch("one_missing", |_| ());
}

#[test]
fn one_file_that_wont_open_among_good_ones_keeps_its_stretch() {
    keeps_the_bad_files_stretch("one_wont_open", |p| std::fs::write(p, b"not a video").unwrap());
}

/// Rounds read, then the files went bad before the death banners were
/// checked: with no banner seen, the second death looked like the first one
/// read again.
#[test]
fn deaths_are_not_called_rereads_by_footage_nobody_saw() {
    let mut s = game();
    (s.rounds, s.reads) = (ROUNDS_VERSION, READS_VERSION);
    s.matches[0].events.clear();
    crate::session::apply_round_signals(&mut s, &[death(3_000, "Delta"), death(27_000, "Echo")]);
    assert_eq!(times(&s, EventKind::Death), [3_000, 27_000]);
    // All of it.
    let st = store("banners_all", &s);
    let r = run(&st, &s.id, &|| false);
    assert_eq!(times(&st.load_session(&s.id).unwrap(), EventKind::Death), [3_000, 27_000]);
    assert!(r.is_err());
    let _ = std::fs::remove_dir_all(&st.root);
    // The second death's file only.
    let st = store("banners_one", &s);
    grey_video(&st.chunk_path("a.mp4"), 10);
    grey_video(&st.chunk_path("b.mp4"), 10);
    run(&st, &s.id, &|| false).unwrap();
    let got = st.load_session(&s.id).unwrap();
    assert_eq!(times(&got, EventKind::Death), [3_000, 27_000]);
    assert!(!pending(&got));
    let _ = std::fs::remove_dir_all(&st.root);
}

/// All good: the footage read still owns the round, and nothing is said.
#[test]
fn a_whole_recording_still_replaces_what_the_round_had() {
    let s = game();
    let st = store("whole", &s);
    for f in FILES {
        grey_video(&st.chunk_path(f), 10);
    }
    run(&st, &s.id, &|| false).unwrap();
    let got = st.load_session(&s.id).unwrap();
    assert!(elims(&got).is_empty() && got.matches[0].chat.is_empty());
    assert!(serde_json::to_value(&got).unwrap().get("unread_parts").is_none());
    let _ = std::fs::remove_dir_all(&st.root);
}

/// At the edge of a stretch that wasn't read: what the report had in it is
/// weighed by name against the new reads just after it.
#[test]
fn reads_just_past_an_unread_stretch_are_told_from_what_was_in_it() {
    let mut s = game();
    s.matches[0].events.clear();
    crate::session::apply_round_signals(&mut s, &[elim(12_000, "Alpha"), elim(19_000, "Bravo"), elim(23_000, "Charlie")]);
    s.unread = vec![(10_000, 20_000)];
    let had = s.clone();
    // Bravo's pop-up is still up when the picture comes back; Charlie is new.
    crate::session::take_round_signals(&mut s, &[elim(20_500, "Bravo"), elim(22_800, "Charlie")]);
    assert_eq!(elims(&s), [12_000, 20_500, 22_800]);
    // Two seconds apart, two players: both stay.
    let mut s = had;
    crate::session::take_round_signals(&mut s, &[elim(21_000, "Delta")]);
    assert_eq!(elims(&s), [12_000, 19_000, 21_000]);
}

/// Your team wiped at 8:27, the picture gone from 6:51 to 8:51, the wiped
/// screen still up after it (Galaxy Estates 2026-12-05 12:55): one wipe.
#[test]
fn a_wiped_screen_still_up_after_an_unread_stretch_is_no_second_wipe() {
    let wiped = |t| Signal::OwnTeamWiped { t };
    let wipes = |at: i64, sigs: &[Signal]| {
        let mut s = game();
        (s.matches[0].ended_ms, s.ended_ms) = (Some(90_000), Some(90_000));
        s.matches[0].own_wipes = vec![at];
        s.unread = vec![(10_000, 40_000)];
        crate::session::take_round_signals(&mut s, sigs);
        s.matches[0].own_wipes.clone()
    };
    assert_eq!(wipes(16_000, &[wiped(40_500)]), [16_000]);
    // The wipe itself read again too, just before the picture went.
    assert_eq!(wipes(12_000, &[wiped(9_000), wiped(40_500)]), [9_000]);
    // Back in and wiped again: two.
    assert_eq!(wipes(16_000, &[wiped(52_000)]), [16_000, 52_000]);
    assert_eq!(wipes(10_000, &[wiped(41_000)]), [10_000, 41_000]);
}

/// A read stopped after a file that couldn't be read, then carried on with
/// the file back: its stretch was still never read.
#[test]
fn a_resumed_read_remembers_what_it_couldnt_read() {
    let s = game();
    let st = store("resumed", &s);
    for f in FILES {
        grey_video(&st.chunk_path(f), 10);
    }
    let from = RoundProgress { done_to_ms: 22_000, unread: vec![(10_000, 20_000)], ..RoundProgress::fresh() };
    let unread = Unread::default();
    let mut kept = Vec::new();
    read_rounds(&s, &|f| st.chunk_path(f), &[], &from, &Default::default(), &unread, &mut |p| kept.push(p.unread.clone()), &|| false).unwrap();
    assert_eq!(joined(&unread), [(10_000, 20_000)]);
    assert!(!kept.is_empty() && kept.iter().all(|u| *u == [(10_000, 20_000)]));
    let _ = std::fs::remove_dir_all(&st.root);
}

/// Events in a gap with no recording at all are the report's too, and
/// nothing is said to have failed.
#[test]
fn a_gap_in_the_recording_keeps_what_the_report_had_there() {
    let mut s = game();
    s.chunks.remove(1);
    let st = store("gap", &s);
    grey_video(&st.chunk_path("a.mp4"), 10);
    grey_video(&st.chunk_path("c.mp4"), 10);
    run(&st, &s.id, &|| false).unwrap();
    let got = st.load_session(&s.id).unwrap();
    assert_eq!(elims(&got), [15_000]);
    assert!(got.unread_parts.is_empty() && !pending(&got));
    let _ = std::fs::remove_dir_all(&st.root);
}

#[test]
fn what_couldnt_be_read_is_said_in_words() {
    let mut s = game();
    let label = s.matches[0].label.clone();
    note_unread_rounds(&mut s, &[(-20_000, 8_000)]);
    assert_eq!(s.unread_parts, [format!("0:00 to 0:08 of {label}")]);
    note_unread_results(&mut s, &[(28_000, 40_000)]);
    assert_eq!(s.unread_parts, [format!("0:00 to 0:08 of {label}"), LOST_RESULTS.to_string()]);
    // The rounds read again, all but their margin this time.
    note_unread_rounds(&mut s, &[(35_000, 40_000)]);
    assert_eq!(s.unread_parts, [LOST_RESULTS, "the seconds around a round"]);
}

/// A file that opens and breaks partway: up to there the new read's, after
/// it the report's.
#[test]
fn a_file_that_breaks_partway_keeps_what_the_report_had_after_the_break() {
    let mut s = game();
    // In one go: a later pass takes a read within 5 s for one it has.
    s.matches[0].events.clear();
    crate::session::apply_round_signals(&mut s, &[elim(5_000, "Alpha"), elim(11_000, "Delta"), elim(15_000, "Bravo"), elim(19_000, "Echo"), death(19_500, "Foxtrot"), elim(25_000, "Charlie")]);
    assert_eq!(elims(&s), [5_000, 11_000, 15_000, 19_000, 25_000]);
    let st = store("partway", &s);
    for f in FILES {
        grey_video(&st.chunk_path(f), 10);
    }
    cut_short(&st.chunk_path("b.mp4"));
    let whole = crate::align::stills_at(&st.chunk_path("a.mp4"), &[1_000, 9_000]).unwrap().len();
    let cut = crate::align::stills_at(&st.chunk_path("b.mp4"), &[1_000, 9_000]).unwrap().len();
    assert_eq!((whole, cut), (2, 1), "the test's own videos");
    run(&st, &s.id, &|| false).unwrap();
    let got = st.load_session(&s.id).unwrap();
    println!("said: {:?}, kept: {:?}", got.unread_parts, elims(&got));
    let e = elims(&got);
    assert!(e.contains(&19_000) && !e.iter().any(|t| [5_000, 11_000, 25_000].contains(t)), "{e:?}");
    assert_eq!(times(&got, EventKind::Death), [19_500]);
    assert!(got.unread_parts.len() == 1 && got.unread_parts[0].contains(" to 0:20 of "), "{:?}", got.unread_parts);
    assert!(!pending(&got));
    let _ = std::fs::remove_dir_all(&st.root);
}

// --- A finished game read again by hand.

/// Read before, by an older version: three elims and what the player did to
/// it. Its video and its sharp pictures are there.
fn read_before(name: &str) -> (Store, Session) {
    let mut s = game();
    (s.rounds, s.looks, s.banners, s.reads) = (ROUNDS_VERSION, LOOKS_VERSION, BANNERS_VERSION, READS_VERSION);
    let st = store(name, &s);
    for f in FILES {
        grey_video(&st.chunk_path(f), 10);
    }
    std::fs::create_dir_all(st.feed_dir()).unwrap();
    for t in 0..30 {
        for (kind, _) in crate::feedpics::KINDS {
            std::fs::write(st.feed_dir().join(crate::feedpics::file_name(t * 1000 + 100, kind)), b"x").unwrap();
        }
    }
    (st, s)
}

fn backups(st: &Store) -> Vec<Session> {
    let Ok(rd) = std::fs::read_dir(st.root.join("backups").join("read-again")) else { return Vec::new() };
    rd.flatten().map(|e| serde_json::from_slice(&std::fs::read(e.path()).unwrap()).unwrap()).collect()
}

/// What the new read finds in the first ten seconds, which a kept place says
/// are read: the video itself shows nothing.
fn found_so_far(st: &Store, s: &Session, sigs: Vec<Signal>) {
    save_progress(st, &s.id, &RoundProgress { done_to_ms: 10_000, sigs, ..RoundProgress::fresh() });
}

#[test]
fn reading_again_is_offered_only_with_the_video_and_the_sharp_pictures() {
    let (st, s) = read_before("again_offer");
    assert!(can_read_again(&st, &s));
    let no = |what: &str, change: &dyn Fn(&mut Session)| {
        let mut x = s.clone();
        change(&mut x);
        assert!(!can_read_again(&st, &x), "{what}");
    };
    no("being played", &|x| x.ended_ms = None);
    no("its video was deleted", &|x| x.footage_deleted = true);
    no("its video was made smaller", &|x| x.chunks[1].shrunk = Some(1));
    no("never read yet", &|x| x.rounds = 0);
    no("asked already", &|x| x.read_again = true);
    // A round without them: the next one of the evening, say.
    no("a round has no pictures", &|x| {
        let mut m = x.matches[0].clone();
        (m.started_ms, m.ended_ms) = (100_000, Some(130_000));
        x.matches.push(m);
        x.ended_ms = Some(130_000);
    });
    // Only the first ten seconds have them.
    let before = saved(&st, &s);
    st.feed_in(10_000, i64::MAX).iter().for_each(|(_, _, p)| std::fs::remove_file(p).unwrap());
    assert!(!can_read_again(&st, &s));
    st.remove_feed(&st.feed_in(i64::MIN, i64::MAX));
    assert!(!can_read_again(&st, &s), "no pictures at all: 2026-12-03");
    // The health bar was never seen: it never had any, and has nothing to lose.
    assert!(can_read_again(&st, &Session { hud_problem: Some("never seen".into()), ..s.clone() }));
    assert!(read_again(&st, &s.id).is_err());
    assert_eq!(saved(&st, &s), before);
    let (st, s) = read_before("again_offer");
    std::fs::remove_file(st.chunk_path("b.mp4")).unwrap();
    assert!(!can_read_again(&st, &s), "a file of its video is gone");
    let _ = std::fs::remove_dir_all(&st.root);
}

/// It was given up on for good, with its video still there: whatever was wrong
/// (the driver, a version of the app) may be right by now.
#[test]
fn a_game_that_could_not_be_read_can_be_tried_again() {
    let (st, mut s) = read_before("again_failed");
    (s.rounds, s.read_problem) = (0, Some("The recording couldn't be read after 5 tries: why".into()));
    st.save_session(&s).unwrap();
    // Without its sharp pictures too, or a piece of the video: there is nothing to lose.
    st.remove_feed(&st.feed_in(i64::MIN, i64::MAX));
    std::fs::remove_file(st.chunk_path("b.mp4")).unwrap();
    assert!(can_read_again(&st, &s) && !pending(&s));
    read_again(&st, &s.id).unwrap();
    let now = st.load_session(&s.id).unwrap();
    assert!(pending(&now) && reading_rounds(&now) && !now.read_again && now.read_problem.is_none(), "as if it had just ended");
    assert!(!can_read_again(&st, &now), "it is in the line");
    for f in FILES {
        let _ = std::fs::remove_file(st.chunk_path(f));
    }
    assert!(!can_read_again(&st, &s), "nothing left to read");
    let _ = std::fs::remove_dir_all(&st.root);
}

/// Stopped at every kind of place (a game starts, the app is closed or
/// crashes: nothing is saved after the stop), it goes on the next time, and
/// the report is the old one, to the letter, until the new one is whole.
#[test]
fn a_stopped_second_read_leaves_the_old_report_until_it_is_done() {
    let (st, s) = read_before("again_stopped");
    read_again(&st, &s.id).unwrap();
    let old = saved(&st, &s);
    assert_eq!((elims(&s), old["read_again"].clone()), (vec![5_000, 15_000, 25_000], true.into()));
    found_so_far(&st, &s, vec![elim(8_000, "Delta")]);
    let (mut stops, mut parts) = (0, std::collections::BTreeSet::new());
    for after in (0..).map(|n: u32| n * n) {
        let asked = std::cell::Cell::new(0);
        let r = run(&st, &s.id, &|| {
            asked.set(asked.get() + 1);
            asked.get() > after
        });
        if r.is_ok() {
            break;
        }
        stops += 1;
        assert_eq!(saved(&st, &s), old, "stopped after {after}");
        assert!(backups(&st).is_empty() && progress_path(&st, &s.id).exists());
        parts.insert(load_progress(&st, &s.id).done_to_ms);
    }
    assert!(stops > 3 && !parts.is_empty(), "{stops} stops, places {parts:?}");
    let now = st.load_session(&s.id).unwrap();
    assert_eq!(elims(&now), [8_000], "all of the new read, and only that");
    assert!(!now.read_again && !pending(&now) && !progress_path(&st, &s.id).exists());
    // The old one is in the backups, as it was before it was asked for.
    let kept = backups(&st);
    assert_eq!(kept.iter().map(|b| serde_json::to_value(b).unwrap()).collect::<Vec<_>>(), [serde_json::to_value(&s).unwrap()]);
    let _ = std::fs::remove_dir_all(&st.root);
}

/// None of its video opens any more: an error, and the report stays.
#[test]
fn a_second_read_that_fails_leaves_the_old_report() {
    let (st, s) = read_before("again_fails");
    read_again(&st, &s.id).unwrap();
    let old = saved(&st, &s);
    FILES.iter().for_each(|f| std::fs::write(st.chunk_path(f), b"not a video").unwrap());
    assert!(run(&st, &s.id, &|| false).is_err());
    assert_eq!(saved(&st, &s), old);
    assert!(backups(&st).is_empty());
    let _ = std::fs::remove_dir_all(&st.root);
}

/// What the player did to the report, before the second read and while it went
/// on, is in the new one: events taken off, added and named, rank points and
/// that the game is kept.
#[test]
fn what_the_player_did_outlives_a_second_read() {
    let (st, s) = read_before("again_edits");
    let id_at = |t: i64| s.matches[0].events.iter().find(|e| e.t_ms == t).unwrap().id;
    let hand = |change: &dyn Fn(&mut Session)| drop(st.edit(&s.id, |s| Ok(change(s))).unwrap());
    hand(&|s| {
        crate::edit::update_event(s, id_at(5_000), "remove").unwrap();
        crate::edit::add_event(s, 20_000, "bookmark").unwrap();
        s.kept = true;
        s.ranked = Some(crate::ranked::Ranked { rs_before_manual: Some(20_000), rs_after_manual: Some(20_250), rs_after_read: Some(20_100), placement_read: Some(1), ..Default::default() });
    });
    read_again(&st, &s.id).unwrap();
    let asked_with = st.load_session(&s.id).unwrap().ranked.unwrap();
    // The new read finds the one taken off again, and a new one.
    // The new read finds a teammate's total too.
    found_so_far(&st, &s, vec![elim(5_100, "Alpha"), Signal::PlayerRs { t: 6_000, rs: 31_000 }, elim(9_500, "Delta")]);
    let asked = std::cell::Cell::new(0);
    run(&st, &s.id, &|| {
        asked.set(asked.get() + 1);
        if asked.get() == 2 {
            hand(&|s| {
                crate::edit::add_event(s, 28_000, "elim").unwrap();
                s.ranked.as_mut().unwrap().rs_after_manual = Some(20_300);
            });
        }
        false
    })
    .unwrap();
    assert!(asked.get() > 2);
    let now = st.load_session(&s.id).unwrap();
    assert_eq!(elims(&now), [9_500, 28_000], "{:?}", now.matches[0].events);
    assert_eq!(times(&now, EventKind::Bookmark), [20_000]);
    let r = now.ranked.as_ref().unwrap();
    assert_eq!((r.rs_before, &r.rs_before_reads, r.own_total), (asked_with.rs_before, &asked_with.rs_before_reads, asked_with.own_total));
    assert_eq!((now.kept, r.rs_before_manual, r.rs_after_manual, r.rs_after_read, r.placement_read), (true, Some(20_000), Some(20_300), Some(20_100), Some(1)));
    let _ = std::fs::remove_dir_all(&st.root);
}

/// A place an earlier read left behind is not where the new one starts.
#[test]
fn a_second_read_starts_at_the_beginning() {
    let (st, s) = read_before("again_start");
    found_so_far(&st, &s, vec![elim(8_000, "Old")]);
    read_again(&st, &s.id).unwrap();
    assert_eq!(load_progress(&st, &s.id), RoundProgress::fresh());
    // Once asked for, it is in the line, and its report still counts.
    let s = st.load_session(&s.id).unwrap();
    assert!(pending(&s) && reading_again(&s) && !reading_rounds(&s));
    assert!(read_again(&st, &s.id).is_err(), "twice");
    let _ = std::fs::remove_dir_all(&st.root);
}
