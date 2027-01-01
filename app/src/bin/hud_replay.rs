//! Developer tool for testing and tuning detection without the full app.
//!
//!   hud-replay ocr <image.jpg|png> [--player NAME] [--profile hud_profile.json]
//!       OCR every HUD region of a screenshot and print lines + detected signals.
//!   hud-replay replay <diagnostics_dir> [--player NAME] [--profile FILE] [--reocr]
//!       Re-run the detector and session grouping over a diagnostics capture
//!       (observations.jsonl, or the saved frames with --reocr).
//!   hud-replay capture-test <process.exe> <seconds> <out_dir> [--quality low|medium|high]
//!                [--engine standard|hardware] [--chunk SECS] [--no-audio]
//!       Record a window through the real capture/encode/audio path, printing
//!       per-chunk capture/encode cost and the process's CPU use.
//!   hud-replay health <chunks_dir|file.mp4> [--json]
//!       Footage health check: timestamps, gaps, keyframes, A/V drift.

use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use finals_core::capture::{Capture, CaptureEvent, OcrFrame, RecordConfig, Shared};
use finals_core::detector::Detector;
use finals_core::hud::HudProfile;
use finals_core::ocr::{Image, Ocr};
use finals_core::session::{FinalizeReason, SessionManager};
use finals_core::settings::{CaptureEngine, Quality};
use finals_core::types::{Observation, Signal};
use finals_core::{audio, game};
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, BitmapTransform, ColorManagementMode, ExifOrientationMode};
use windows::Storage::{FileAccessMode, StorageFile};
use windows::core::HSTRING;
use windows_capture::capture::GraphicsCaptureApiHandler;
use windows_capture::settings::*;
use windows_capture::window::Window;

/// The text reader: Windows OCR, or PaddleOCR with `--engine paddle`
/// (model files in `--model DIR`, default devtest/models/paddle-en-v5).
fn make_ocr(args: &[String]) -> Result<Ocr> {
    let ocr = Ocr::new()?;
    // paddle: PaddleOCR's reader on our line finder; paddle-det: with
    // PaddleOCR's own text finder too (--det DIR), as it is designed to run.
    let engine = arg_value(args, "--engine");
    if matches!(engine.as_deref(), Some("paddle" | "paddle-det")) {
        #[cfg(feature = "paddle")]
        {
            let dir = arg_value(args, "--model").unwrap_or_else(|| "../devtest/models/paddle-en-v5".into());
            if engine.as_deref() == Some("paddle-det") {
                let det = arg_value(args, "--det").unwrap_or_else(|| "../devtest/models/paddle-det-v5".into());
                return ocr.with_paddle_finder(std::path::Path::new(&dir), std::path::Path::new(&det));
            }
            return ocr.with_paddle(std::path::Path::new(&dir));
        }
        #[cfg(not(feature = "paddle"))]
        anyhow::bail!("built without the paddle feature");
    }
    Ok(ocr)
}

fn arg_value(args: &[String], key: &str) -> Option<String> {
    args.iter().position(|a| a == key).and_then(|i| args.get(i + 1).cloned())
}

fn load_profile(args: &[String]) -> Result<HudProfile> {
    match arg_value(args, "--profile") {
        Some(p) => HudProfile::from_json(&std::fs::read_to_string(p)?),
        None => Ok(HudProfile::default_profile()),
    }
}

/// The words with letters or digits in them (no icon noise, no arrow).
fn named<'a>(ws: &[&'a finals_core::types::OcrWord]) -> Vec<&'a finals_core::types::OcrWord> {
    ws.iter().filter(|w| w.text.chars().any(|c| c.is_alphanumeric())).copied().collect()
}

// Kill-feed name grading: the app's own measure (finals_core::ocr::name_box,
// name_grade, box_pixels), so the clear line set here holds in the app.
use finals_core::ocr::{box_pixels, name_box as boxed, name_grade as grade_box};

/// Striping in a box: the mean change from one pixel to the next over the
/// change across two, down the rows and along the columns (the larger). A
/// plain picture changes more over two pixels (under 1); one with every
/// other line off, across or up and down (a striped capture, Monaco
/// 2026-12-04 18:54, 8:15), more from one to the next (over 1).
fn stripes_in(img: &Image, b: [f32; 4]) -> f32 {
    let (bw, px) = box_pixels(img, b);
    let rows = px.len() / bw;
    if rows < 3 || bw < 3 {
        return 0.0;
    }
    let lum = |x: usize, y: usize| {
        let p = &px[y * bw + x];
        0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]
    };
    let ratio = |step: (usize, usize)| {
        let (mut d1, mut d2) = (0.0f32, 0.0f32);
        for y in 0..rows - 2 * step.1 {
            for x in 0..bw - 2 * step.0 {
                let a = lum(x, y);
                d1 += (a - lum(x + step.0, y + step.1)).abs();
                d2 += (a - lum(x + 2 * step.0, y + 2 * step.1)).abs();
            }
        }
        d1 / d2.max(1.0)
    };
    ratio((0, 1)).max(ratio((1, 0)))
}

fn load_image(path: &Path) -> Result<Image> {
    let abs = std::path::absolute(path)?;
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(abs.as_os_str()))?.join()?;
    let stream = file.OpenAsync(FileAccessMode::Read)?.join()?;
    let dec = BitmapDecoder::CreateAsync(&stream)?.join()?;
    let (w, h) = (dec.PixelWidth()?, dec.PixelHeight()?);
    let pd = dec
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Bgra8,
            BitmapAlphaMode::Premultiplied,
            &BitmapTransform::new()?,
            ExifOrientationMode::IgnoreExifOrientation,
            ColorManagementMode::DoNotColorManage,
        )?
        .join()?;
    let bytes = pd.DetachPixelData()?.to_vec();
    // Frames are saved as captured, with the game's layout beside them
    // (diagnostics/<run>/layout.json): read them as the live reader did.
    let layout = [path.parent(), path.parent().and_then(|p| p.parent())]
        .into_iter()
        .flatten()
        .find_map(|d| std::fs::read_to_string(d.join("layout.json")).ok())
        .and_then(|j| serde_json::from_str(&j).ok())
        .unwrap_or_default();
    let raw = std::sync::Arc::new(Image { width: w, height: h, bgra: bytes });
    let img = finals_core::ocr::prepare(&raw, &layout);
    Ok(std::sync::Arc::try_unwrap(img).unwrap_or_else(|a| (*a).clone()))
}

fn ocr_all_regions(ocr: &Ocr, prof: &HudProfile, img: &Image, t: i64) -> Result<Vec<Observation>> {
    let mut out = Vec::new();
    for (name, r) in finals_core::ocr::region_order(prof) {
        let lines = finals_core::ocr::recognize_region(ocr, prof, &name, &r, img)?;
        if let Some(close) = finals_core::rankpanel::close_look(ocr, &name, &lines, img) {
            out.push(Observation { video: false, t_ms: t, region: finals_core::rankpanel::REGION.into(), lines: close });
        }
        out.push(Observation { video: false, t_ms: t, region: name.clone(), lines });
    }
    Ok(out)
}

fn cmd_ocr(args: &[String]) -> Result<()> {
    let path = PathBuf::from(args.get(2).context("image path required")?);
    let prof = load_profile(args)?;
    let player = arg_value(args, "--player").unwrap_or_default();
    let ocr = Ocr::new()?;
    let img = load_image(&path)?;
    println!("image {}x{}", img.width, img.height);
    let mut det = Detector::new(prof.clone(), &player);
    let t0 = Instant::now();
    let obs = ocr_all_regions(&ocr, &prof, &img, 1_000)?;
    println!("OCR of all regions took {:.0} ms", t0.elapsed().as_secs_f32() * 1000.0);
    let mut sigs = Vec::new();
    for o in &obs {
        println!("\n== region {} ({} lines)", o.region, o.lines.len());
        for l in &o.lines {
            let (x, y, w, h) = l.bbox();
            println!("  [{x:.3},{y:.3} {w:.3}x{h:.3}] {}", l.text);
            if o.region == "sb_rows" {
                println!("      {}", l.words.iter().map(|w| format!("{}@{:.3}", w.text, w.x)).collect::<Vec<_>>().join("  "));
            }
        }
        sigs.extend(det.feed(o));
    }
    // A second identical pass confirms scoreboard reads (they need 2 agreeing reads).
    for o in &obs {
        let mut o2 = o.clone();
        o2.t_ms += 340;
        sigs.extend(det.feed(&o2));
    }
    sigs.extend(det.flush(i64::MAX));
    println!("\n== signals");
    for s in sigs {
        println!("  {}", serde_json::to_string(&s)?);
    }
    Ok(())
}

/// screens <folder> [--player NAME] [--hud-scale 0.9] [--hud-aspect 1.778] [--ui-aspect 2.389]:
/// for each picture of a whole screen in it, a line of JSON: every box the reader looks at,
/// in fractions of the picture as it is, and what it reads there. `devtest/tools/screens.mjs`
/// draws them.
fn cmd_screens(args: &[String]) -> Result<()> {
    use finals_core::layout::{HudLayout, on_frame};
    use finals_core::{align, feedpics, hp, pixelcheck, slots, stage};
    let mut layout = HudLayout::default();
    let number = |k: &str| arg_value(args, k).and_then(|v| v.parse::<f32>().ok());
    layout.hud_scale = number("--hud-scale").unwrap_or(layout.hud_scale);
    layout.hud_aspect = number("--hud-aspect").or(layout.hud_aspect);
    layout.ui_aspect = number("--ui-aspect").or(layout.ui_aspect);
    let (prof, player, ocr) = (load_profile(args)?, arg_value(args, "--player").unwrap_or_default(), Ocr::new()?);
    let mut files: Vec<_> = std::fs::read_dir(args.get(2).context("a folder of pictures")?)?.flatten().map(|e| e.path()).collect();
    files.retain(|p| p.extension().is_some_and(|x| ["png", "jpg", "jpeg", "bmp"].iter().any(|e| x.eq_ignore_ascii_case(e))));
    files.sort();
    let (tl, tr, bl, br, top, mid) = (Some([0.0, 0.0]), Some([1.0, 0.0]), Some([0.0, 1.0]), Some([1.0, 1.0]), Some([0.5, 0.0]), Some([0.5, 0.5]));
    for path in files {
        let raw = Arc::new(Image::load(&path)?);
        let (w, h) = (raw.width, raw.height);
        let g = on_frame(&layout, w, h);
        layout.slant = pixelcheck::bar_slant(&layout, &raw.bgra, w, h);
        // What is pinned to a corner is where a slanted HUD has it.
        let edges = |b: [f32; 4], a: Option<[f32; 2]>| if a.is_some_and(|a| a[0] != 0.5 && a[1] != 0.5) { layout.drawn_box(g.edges(b, a)) } else { g.edges(b, a) };
        let xywh = |r: [f32; 4]| [r[0], r[1], r[0] + r[2], r[1] + r[3]];
        let region = |k: &str| prof.region(k).map(|r| xywh(r.rect)).unwrap_or_default();
        let boxes: Vec<_> = [
            ("round", "Cash, live", pixelcheck::CASH_BOX, tl),
            ("round", "Cash", [0.0, 0.0, 0.2, 0.3], tl),
            ("round", "Clock, live", pixelcheck::CLOCK_BOX, top),
            ("round", "Top", region("top"), top),
            ("round", "Feed", feedpics::KILLFEED_BOX, tr),
            ("round", "Pop-up", feedpics::POPUP_BOX, mid),
            ("round", "Middle", region("center"), mid),
            ("round", "Chat", region("chat"), bl),
            ("round", "Team plates", [0.0, 0.55, 0.2, 1.0], bl),
            ("round", "Health, live", pixelcheck::HEALTH_BOX, bl),
            ("round", "Bar while dead", [0.25, 0.92, 0.75, 1.0], Some([0.5, 1.0])),
            ("round", "Loadout", xywh(slots::CORNER), br),
            ("menu", "Scoreboard", region("sb_rows"), None),
            ("menu", "Rank score column", region("sb_rs"), None),
            ("menu", "Summary bar", pixelcheck::SUMMARY_BOX, None),
            ("menu", "Summary tabs", pixelcheck::TABS_BOX, None),
            ("menu", "Main menu bar", pixelcheck::MENU_BOX, None),
            ("menu", "Menu page's bell", pixelcheck::BELL_BOX, None),
            ("menu", "Menu page's corner", pixelcheck::CORNER_BOX, None),
            ("menu", "Menus", [0.0, 0.0, 1.0, 1.0], None),
        ]
        .into_iter()
        .map(|(on, name, b, anchor)| serde_json::json!({ "on": on, "name": name, "box": edges(b, anchor) }))
        .collect();
        // A picture's colours, and the same as a video has them.
        let rgb = |x: usize, y: usize| raw.bgra.get((y * w as usize + x) * 4..).filter(|p| x < w as usize && p.len() > 3).map(|p| (p[2] as f32, p[1] as f32, p[0] as f32));
        let filmed = |x: usize, y: usize| rgb(x, y).map(|(r, g, b)| (r * 219.0 / 255.0 + 16.0, g * 219.0 / 255.0 + 16.0, b * 219.0 / 255.0 + 16.0));
        let clues = pixelcheck::clues(&layout, &raw.bgra, w, h);
        let board = align::shows_board(&layout, w as usize, h as usize, rgb);
        let img = finals_core::ocr::prepare(&raw, &layout);
        let slots = slots::look(&slots::corner(&img)).map(|l| (l.hand, l.slots.map(|s| s.kinds.first().copied())));
        let mut det = Detector::new(prof.clone(), &player);
        let (mut read, mut signals) = (Vec::new(), Vec::new());
        for o in ocr_all_regions(&ocr, &prof, &img, 1_000)? {
            // Where on the picture each line is; the whole picture has the HUD's corners in it.
            for l in &o.lines {
                let (x, y, lw, lh) = l.bbox();
                let (cx, cy) = (x + lw / 2.0, y + lh / 2.0);
                let corner = [([0.0, 0.0, 0.2, 0.3], tl), ([0.4, 0.0, 0.6, 0.12], top), ([0.0, 0.55, 0.2, 1.0], bl), ([0.25, 0.92, 0.75, 1.0], Some([0.5, 1.0]))];
                let in_corner = || corner.iter().find(|(b, _)| !board && (clues.hud || clues.cash_panel) && (b[0]..b[2]).contains(&cx) && (b[1]..b[3]).contains(&cy)).and_then(|c| c.1);
                let anchor = finals_core::ocr::hud_anchor(&o.region).or_else(|| (o.region == "full").then(in_corner).flatten());
                read.push(serde_json::json!({ "region": o.region, "text": l.text, "box": edges([x, y, x + lw, y + lh], anchor) }));
            }
            signals.extend(det.feed(&o));
            let again = Observation { t_ms: o.t_ms + 340, ..o };
            signals.extend(det.feed(&again));
        }
        signals.extend(det.flush(i64::MAX));
        finals_core::ocr::clear_prepared();
        let bar = hp::look(&layout, w as usize, h as usize, &|x, y| rgb(x, layout.drawn_row(x, y, w as usize, h as usize))).map(|l| serde_json::json!({ "own": l.own, "max": l.max, "mates": l.mates }));
        let shows = [(clues.hud, "a round (health bar)"), (clues.cash_panel, "cash panel"), (clues.clock_plate, "clock"), (clues.summary, "summary bar"), (board, "scoreboard")];
        let shows: Vec<_> = shows.into_iter().filter_map(|(is, what)| is.then_some(what)).chain(stage::on_picture(w as usize, h as usize, &filmed)).collect();
        println!("{}", serde_json::json!({ "file": path.file_name().unwrap_or_default().to_string_lossy(), "w": w, "h": h, "layout": layout, "round": !board && (clues.hud || clues.cash_panel || bar.is_some()), "shows": shows, "health": bar, "loadout": slots, "boxes": boxes, "read": read, "signals": signals }));
    }
    Ok(())
}

fn cmd_replay(args: &[String]) -> Result<()> {
    let dir = PathBuf::from(args.get(2).context("diagnostics dir required")?);
    let prof = load_profile(args)?;
    let player = arg_value(args, "--player").unwrap_or_default();
    let mut det = Detector::new(prof.clone(), &player);
    let mut mgr = SessionManager::new(&player);
    let mut observations: Vec<Observation> = Vec::new();

    if args.iter().any(|a| a == "--reocr") {
        let ocr = Ocr::new()?;
        let mut frames: Vec<PathBuf> = std::fs::read_dir(dir.join("frames"))?.flatten().map(|e| e.path()).collect();
        frames.sort();
        eprintln!("re-OCR of {} frames...", frames.len());
        for f in frames {
            let t: i64 = f.file_stem().and_then(|s| s.to_str()).and_then(|s| s.parse().ok()).unwrap_or(0);
            let img = load_image(&f)?;
            observations.extend(ocr_all_regions(&ocr, &prof, &img, t)?);
        }
    } else {
        // --hybrid: the live observations, plus the scoreboard helper crops
        // (sb_*) re-read from the saved frames (they postdate the capture).
        // --ink: the killfeed of the saved frames read again from its team
        // colours (the live reads alternate; older captures had none).
        let hybrid = args.iter().any(|a| a == "--hybrid");
        let ink = args.iter().any(|a| a == "--ink");
        let (from, to) = (arg_value(args, "--from").and_then(|v| v.parse::<i64>().ok()).unwrap_or(0), arg_value(args, "--to").and_then(|v| v.parse::<i64>().ok()).unwrap_or(i64::MAX));
        if hybrid || ink {
            let ocr = Ocr::new()?;
            let mut frames: Vec<PathBuf> = std::fs::read_dir(dir.join("frames"))?.flatten().map(|e| e.path()).collect();
            frames.sort();
            eprintln!("re-OCR of {} frames...", frames.len());
            let kf = prof.def.regions.get("killfeed").cloned();
            for f in frames {
                let t: i64 = f.file_stem().and_then(|s| s.to_str()).and_then(|s| s.parse().ok()).unwrap_or(0);
                if t < from || t > to {
                    continue;
                }
                let img = load_image(&f)?;
                if let (true, Some(r)) = (ink, &kf) {
                    let lines = finals_core::ocr::recognize_killfeed_ink(&ocr, &img, r.rect, r.scale)?;
                    observations.push(Observation { video: false, t_ms: t, region: "killfeed".into(), lines });
                }
                if !hybrid {
                    continue;
                }
                // The full read places the board (and says whether one is up).
                let mut sb = false;
                for (name, r) in finals_core::ocr::region_order(&prof).into_iter().filter(|(n, _)| n == "full" || n.starts_with("sb_")) {
                    let lines = finals_core::ocr::recognize_region(&ocr, &prof, &name, &r, &img)?;
                    if name == "full" {
                        sb = lines.iter().filter(|l| ["COMBAT", "SUPPORT", "OBJECTIVE"].iter().any(|a| l.text.to_uppercase().contains(a))).count() >= 2;
                        continue;
                    }
                    if sb {
                        observations.push(Observation { video: false, t_ms: t, region: name, lines });
                    }
                }
            }
        }
        let f = std::fs::File::open(dir.join("observations.jsonl"))?;
        for line in std::io::BufReader::new(f).lines() {
            if let Ok(o) = serde_json::from_str::<Observation>(&line?) {
                if o.t_ms >= from && o.t_ms <= to {
                    observations.push(o);
                }
            }
        }
    }
    observations.sort_by_key(|o| o.t_ms);
    let t_first = observations.first().map(|o| o.t_ms).unwrap_or(0);
    let fmt = |t: i64| {
        let s = (t - t_first) / 1000;
        format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    };
    let mut sessions: Vec<finals_core::session::Session> = Vec::new();
    let handle = |s: Signal, mgr: &mut SessionManager, det: &mut Detector, sessions: &mut Vec<_>| {
        let show_kills = std::env::args().any(|a| a == "--kills");
        let show_rosters = std::env::args().any(|a| a == "--rosters");
        if !matches!(s, Signal::InMatch { .. } | Signal::Kill { .. } | Signal::Roster { .. } | Signal::Menu { .. })
            || (show_kills && matches!(s, Signal::Kill { .. }))
            || (show_rosters && matches!(s, Signal::Roster { .. }))
        {
            println!("{}  {}", fmt(s.t()), serde_json::to_string(&s).unwrap());
        }
        // Post-match screens after the report was saved (as the engine does).
        if matches!(s, Signal::FinalStats { .. } | Signal::FinalBoard { .. } | Signal::TeamCard { .. } | Signal::RsUpdate { .. }) && mgr.session.is_none() {
            if let Some(last) = sessions.last_mut() {
                let last: &mut finals_core::session::Session = last;
                let recent = last.ended_ms.is_some_and(|e| s.t() >= e && s.t() - e < 20 * 60_000);
                if recent {
                    match s {
                        Signal::RsUpdate { .. } => finals_core::session::apply_rs_update(last, &s),
                        _ => finals_core::session::apply_final(last, &s),
                    };
                }
            }
            return;
        }
        for a in mgr.on_signal(&s) {
            if let finals_core::session::Action::FinalizeRequested(r) = a {
                if let Some(mut x) = mgr.finalize(s.t(), r) {
                    // As the engine hands a game over.
                    finals_core::session::close_live_reading(&mut x, true);
                    sessions.push(x);
                }
            }
            let _ = det;
        }
    };
    let mut last_tick = 0;
    for o in &observations {
        for s in det.feed(o) {
            handle(s, &mut mgr, &mut det, &mut sessions);
        }
        if o.t_ms - last_tick > 1000 {
            last_tick = o.t_ms;
            for a in mgr.tick(o.t_ms) {
                if let finals_core::session::Action::FinalizeRequested(r) = a {
                    for s in det.flush(i64::MAX) {
                        let _ = mgr.on_signal(&s);
                    }
                    if let Some(x) = mgr.finalize(o.t_ms, r) {
                        sessions.push(x);
                    }
                }
            }
        }
    }
    for s in det.flush(i64::MAX) {
        handle(s, &mut mgr, &mut det, &mut sessions);
    }
    if let Some(x) = mgr.finalize(observations.last().map(|o| o.t_ms).unwrap_or(0), FinalizeReason::GameClosed) {
        sessions.push(x);
    }
    // --out <dir>: save the re-analysed reports (chunks attached from the
    // recordings folder that holds this diagnostics capture).
    if let Some(out) = arg_value(args, "--out") {
        let out = PathBuf::from(out);
        let rec_root = dir.parent().and_then(|p| p.parent()).map(|p| p.to_path_buf());
        let out_store = finals_core::store::Store::new(&out)?;
        for s in &mut sessions {
            if let Some(root) = &rec_root {
                if let Ok(src) = finals_core::store::Store::new(root) {
                    src.attach_chunks(s);
                    if !std::env::args().any(|a| a == "--no-copy") {
                        for c in &s.chunks {
                            let _ = std::fs::copy(src.chunk_path(&c.file), out_store.chunk_path(&c.file));
                        }
                    }
                }
            }
            out_store.save_session(s)?;
            eprintln!("saved {} ({} chunks) to {}", s.id, s.chunks.len(), out.display());
        }
    }
    println!("\n== {} session(s)", sessions.len());
    for s in &sessions {
        println!(
            "session {}  mode={:?} map={:?} tournament={} result={:?}  elims={} deaths={} assists={} revives={} cash={:?} calibrated={}",
            s.id, s.mode, s.map, s.tournament, s.result, s.totals.elims, s.totals.deaths, s.totals.assists, s.totals.revives, s.totals.team_cash, s.totals.calibrated
        );
        for m in &s.matches {
            println!(
                "   {:<12} {} -> {}  end={:?}  E{} D{} A{} R{}  (ocr E{} D{}, {} scoreboard reads)",
                m.label,
                fmt(m.started_ms),
                m.ended_ms.map(fmt).unwrap_or_default(),
                m.end_kind,
                m.stats.elims,
                m.stats.deaths,
                m.stats.assists,
                m.stats.revives,
                m.stats.ocr_elims,
                m.stats.ocr_deaths,
                m.stats.scoreboard_reads
            );
            println!(
                "     lobby: {} teams, {} kills seen ({} involving your team), {} roster reads",
                m.lobby.teams.len(),
                m.kills.len(),
                m.kills.iter().filter(|k| k.team_involved).count(),
                m.roster_reads.len()
            );
            for t in &m.lobby.teams {
                println!("       {:<7} {:?} {:?} cash={:?} kills={} deaths={} wipes={}  players={:?}", t.slot, t.rgb, t.name, t.cash, t.kills, t.deaths, t.wipes, t.players);
            }
            for p in &m.lobby.players {
                println!("       player {:<18} team={:?} confirmed={} aliases={:?}", p.name, p.team, p.confirmed, p.aliases);
            }
            for e in &m.lobby.events {
                println!("       {} {:?} team={:?} player={:?} by={:?} ({})", fmt(e.t_ms), e.kind, e.team, e.player, e.by_team, e.source);
            }
            for k in m.kills.iter().filter(|k| k.team_involved) {
                println!(
                    "       {} {}{:?} {} {}{:?}",
                    fmt(k.t_ms),
                    k.killer.clone().unwrap_or_default(),
                    k.killer_team,
                    if k.revive { "revived" } else { ">" },
                    k.victim.clone().unwrap_or_default(),
                    k.victim_team
                );
            }
            for e in m.events.iter().filter(|e| matches!(e.kind, finals_core::session::EventKind::Elim | finals_core::session::EventKind::Death)) {
                println!("       mine {} {:?} {:?} team={:?} ({:?})", fmt(e.t_ms), e.kind, e.detail, e.team, e.status);
            }
        }
    }
    Ok(())
}

fn cmd_capture_test(args: &[String]) -> Result<()> {
    let exe = args.get(2).context("process name required")?;
    let secs: u64 = args.get(3).context("seconds required")?.parse()?;
    let out = PathBuf::from(args.get(4).context("out dir required")?);
    let quality = match arg_value(args, "--quality").as_deref() {
        Some("high") => Quality::High,
        Some("max") => Quality::Max,
        _ => Quality::Hd30,
    };
    let engine = match arg_value(args, "--engine").as_deref() {
        Some("hardware") | Some("hw") => CaptureEngine::Hardware,
        _ => CaptureEngine::Standard,
    };
    let chunk_seconds: u32 = arg_value(args, "--chunk").and_then(|s| s.parse().ok()).unwrap_or(30);
    let audio_on = !args.iter().any(|a| a == "--no-audio");
    std::fs::create_dir_all(&out)?;
    let (pid, hwnd) = game::find_game_window(exe).ok_or_else(|| anyhow!("no window for {exe}"))?;
    println!("capturing {exe} pid={pid} size={:?}", game::window_size(hwnd));

    let (ocr_tx, ocr_rx) = crossbeam_channel::bounded::<OcrFrame>(1);
    let (audio_tx, audio_rx) = crossbeam_channel::bounded(2000);
    let (ev_tx, ev_rx) = crossbeam_channel::unbounded();
    let mut shared = Shared::new(RecordConfig { preset: quality.preset(), audio: audio_on, chunk_seconds, chunks_dir: out.clone(), engine, split: false, mic: false, voice_only: false,
        whole_sound: false }, ocr_tx, audio_rx, ev_tx);
    // Never the player's own note on their card.
    shared.hw_marker = out.join("hardware_unplayable.txt");
    let shared = Arc::new(shared);
    shared.want_record.store(true, Ordering::Relaxed);
    println!("engine requested: {engine:?}, quality {quality:?}, chunk {chunk_seconds}s, audio {audio_on}");
    let cpu0 = process_cpu_100ns();
    let wall0 = Instant::now();
    let audio_stop = Arc::new(AtomicBool::new(false));
    let audio_thread = audio::spawn(audio_tx, audio_stop.clone());
    let fps = quality.preset().fps as u64;
    let cs = Settings::new(
        Window::from_raw_hwnd(hwnd.0),
        CursorCaptureSettings::WithoutCursor,
        DrawBorderSettings::WithoutBorder,
        SecondaryWindowSettings::Default,
        MinimumUpdateIntervalSettings::Custom(Duration::from_micros(1_000_000 / fps * 9 / 10)),
        DirtyRegionSettings::Default,
        ColorFormat::Bgra8,
        shared.clone(),
    );
    let control = Capture::start_free_threaded(cs).map_err(|e| anyhow!("{e}"))?;

    // OCR a couple of grabs on the side to exercise that path too.
    let ocr_thread = std::thread::spawn(move || -> Result<u32> {
        let ocr = Ocr::new()?;
        let prof = HudProfile::default_profile();
        let mut n = 0;
        let full = prof.region("full").unwrap().clone();
        while let Ok(f) = ocr_rx.recv_timeout(Duration::from_secs(3)) {
            let t = Instant::now();
            let lines = ocr.recognize(&f.image, full.rect, 1.0, f.image.width, f.image.height)?;
            if n < 2 {
                println!("OCR full frame {}x{}: {} lines in {:.0} ms; first: {:?}", f.image.width, f.image.height, lines.len(), t.elapsed().as_secs_f32() * 1000.0, lines.first().map(|l| &l.text));
            }
            n += 1;
        }
        Ok(n)
    });

    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(secs) {
        std::thread::sleep(Duration::from_millis(500));
        while let Ok(ev) = ev_rx.try_recv() {
            match ev {
                CaptureEvent::ChunkStarted { file, .. } => {
                    println!("chunk started {file} [{}]", shared.active_engine.lock())
                }
                CaptureEvent::ChunkFinished(c) => {
                    println!("chunk finished {} ({:.1}s)", c.file, (c.end_ms - c.start_ms) as f32 / 1000.0);
                    if let Some(p) = shared.last_perf.lock().clone() {
                        println!("  perf {}", p.line());
                    }
                }
                CaptureEvent::Error(e) => println!("ERROR {e}"),
                CaptureEvent::FolderGone => println!("the folder is gone"),
                CaptureEvent::Closed => println!("window closed"),
            }
        }
    }
    shared.want_record.store(false, Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis(300));
    control.stop().map_err(|e| anyhow!("{e}"))?;
    audio_stop.store(true, Ordering::Relaxed);
    let _ = audio_thread.join();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        match ev_rx.recv_timeout(Duration::from_millis(500)) {
            Ok(CaptureEvent::ChunkFinished(c)) => {
                println!("chunk finished {} ({:.1}s)", c.file, (c.end_ms - c.start_ms) as f32 / 1000.0);
                break;
            }
            Ok(CaptureEvent::Error(e)) => println!("ERROR {e}"),
            Ok(_) => {}
            Err(_) => {}
        }
    }
    if let Some(p) = shared.last_perf.lock().clone() {
        println!("  perf (last chunk) {}", p.line());
    }
    let cpu = (process_cpu_100ns() - cpu0) as f64 / 1e7;
    let wall = wall0.elapsed().as_secs_f64();
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) as f64;
    println!("process CPU: {cpu:.1} s over {wall:.1} s = {:.2}% of one core ({:.2}% of {cores} cores)", cpu / wall * 100.0, cpu / wall / cores * 100.0);
    println!("frames encoded: {}, dropped: {}", shared.frames_encoded.load(Ordering::Relaxed), shared.frames_dropped.load(Ordering::Relaxed));
    drop(shared);
    match ocr_thread.join() {
        Ok(Ok(n)) => println!("ocr passes: {n}"),
        Ok(Err(e)) => println!("ocr error: {e:#}"),
        Err(_) => println!("ocr thread panicked"),
    }
    Ok(())
}

/// User + kernel CPU time of this process, in 100 ns units.
fn process_cpu_100ns() -> i64 {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe {
        if GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u).is_err() {
            return 0;
        }
    }
    let f = |t: FILETIME| ((t.dwHighDateTime as i64) << 32) | t.dwLowDateTime as i64;
    f(k) + f(u)
}

/// A reference (16:9 1080p) frame drawn the way the game would draw it at
/// another size, aspect ratio and HUD layout: menus in the menu box, the HUD
/// regions pinned to their corners of the HUD box. `hud`: 0 a menu screen
/// (no HUD), 1 the scoreboard over play (killfeed and clock), 2 play.
fn warp(src: &Image, prof: &HudProfile, l: &finals_core::layout::HudLayout, w: u32, h: u32, hud_level: u8) -> Image {
    use finals_core::layout::Geometry;
    let g = Geometry::new(&finals_core::layout::for_frame(*l, w, h), w, h);
    let hud: Vec<([f32; 4], [f32; 2])> = ["killfeed", "top", "chat", "center"]
        .iter()
        // Over a scoreboard the reference's HUD corners hold board headers
        // too: drawn as the menu only.
        .filter(|_| hud_level >= 2)
        .filter_map(|n| Some((prof.region(n)?.rect, finals_core::ocr::hud_anchor(n)?)))
        .collect();
    let inside = |q: [f32; 2], r: &[f32; 4]| q[0] >= r[0] && q[0] < r[0] + r[2] && q[1] >= r[1] && q[1] < r[1] + r[3];
    let (sw, sh) = (src.width as f32, src.height as f32);
    let mut out = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let f = [(x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32];
            let p = hud.iter().find_map(|(r, a)| Some(g.unpoint(f, Some(*a))).filter(|q| inside(*q, r))).or_else(|| {
                let q = g.unpoint(f, None);
                // The reference's HUD isn't at its menu place here.
                // Over a scoreboard the board shows there (the reference's
                // killfeed covered it; its copy stays).
                (hud_level < 2 || g.hud_matches_ui() || !hud.iter().any(|(r, _)| inside(q, r))).then_some(q)
            });
            let o = ((y * w + x) * 4) as usize;
            out[o + 3] = 255;
            let Some(q) = p.filter(|q| (0.0..1.0).contains(&q[0]) && (0.0..1.0).contains(&q[1])) else {
                continue;
            };
            let (px, py) = (q[0] * sw - 0.5, q[1] * sh - 0.5);
            let (xa, ya) = (px.floor().max(0.0), py.floor().max(0.0));
            let (fx, fy) = ((px - xa).clamp(0.0, 1.0), (py - ya).clamp(0.0, 1.0));
            let (xa, ya) = (xa as u32, ya as u32);
            let (xb, yb) = ((xa + 1).min(src.width - 1), (ya + 1).min(src.height - 1));
            for c in 0..3 {
                let at = |x: u32, y: u32| src.bgra[((y * src.width + x) * 4) as usize + c] as f32;
                let v = (at(xa, ya) * (1.0 - fx) + at(xb, ya) * fx) * (1.0 - fy) + (at(xa, yb) * (1.0 - fx) + at(xb, yb) * fx) * fy;
                out[o + c] = v.round() as u8;
            }
        }
    }
    Image { width: w, height: h, bgra: out }
}

/// Words per region, for comparing reads.
fn region_words(obs: &[Observation]) -> std::collections::BTreeMap<String, Vec<String>> {
    let mut m = std::collections::BTreeMap::new();
    for o in obs {
        let v: &mut Vec<String> = m.entry(o.region.clone()).or_default();
        v.extend(o.lines.iter().flat_map(|l| l.words.iter().map(|w| finals_core::text::norm_alnum(&w.text))).filter(|w| w.len() >= 2));
    }
    m
}

/// `layouts <frames_dir|diag_dir>... [--n N]`: real frames re-drawn at other
/// resolutions, aspect ratios and HUD layouts, read back, and compared with
/// the read of the frame itself (share of its words found, per region).
fn cmd_layouts(args: &[String]) -> Result<()> {
    use finals_core::layout::HudLayout;
    let prof = load_profile(args)?;
    let n: usize = arg_value(args, "--n").and_then(|v| v.parse().ok()).unwrap_or(30);
    let mut frames: Vec<PathBuf> = Vec::new();
    for d in args[2..].iter().take_while(|a| !a.starts_with("--")) {
        let d = PathBuf::from(d);
        let d = if d.join("frames").is_dir() { d.join("frames") } else { d };
        let mut v: Vec<PathBuf> = std::fs::read_dir(&d)?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "jpg")).collect();
        v.sort();
        let step = (v.len() as f32 / n as f32).max(1.0);
        frames.extend((0..n).map(|i| (i as f32 * step) as usize).filter(|&i| i < v.len()).map(|i| v[i].clone()));
    }
    let r169 = 16.0 / 9.0;
    let variants: Vec<(&str, HudLayout, u32, u32)> = vec![
        ("1440p 16:9", HudLayout::default(), 2560, 1440),
        ("4K 16:9", HudLayout::default(), 3840, 2160),
        ("720p 16:9", HudLayout::default(), 1280, 720),
        ("21:9 HUD fill", HudLayout::default(), 3440, 1440),
        ("21:9 HUD 16:9", HudLayout { hud_aspect: Some(r169), ..Default::default() }, 3440, 1440),
        ("21:9 1080p fill", HudLayout::default(), 2560, 1080),
        ("32:9 HUD fill", HudLayout::default(), 5120, 1440),
        ("16:10 fill", HudLayout::default(), 1920, 1200),
        ("4:3 native", HudLayout::default(), 1440, 1080),
        ("4:3 stretched", HudLayout { render_aspect: Some(4.0 / 3.0), ..Default::default() }, 1920, 1080),
        ("HUD scale 80%", HudLayout { hud_scale: 0.8, ..Default::default() }, 1920, 1080),
        ("HUD scale 120%", HudLayout { hud_scale: 1.2, ..Default::default() }, 1920, 1080),
        ("21:9 fill 90%", HudLayout { hud_scale: 0.9, ..Default::default() }, 3440, 1440),
    ];
    let ocr = Ocr::new()?;
    let regions = ["killfeed", "top", "center", "chat", "full", "sb_rows", "sb_rs"];
    // [variant][region] = (found, total)
    let mut score = vec![vec![(0usize, 0usize); regions.len()]; variants.len()];
    let mut counts = [0usize; 3];
    for (fi, f) in frames.iter().enumerate() {
        let src = load_image(f)?;
        if (src.width, src.height) != (1920, 1080) {
            continue;
        }
        // Two reads each: the killfeed alternates between its two readings.
        let read2 = |img: Image, l: &HudLayout| -> Result<[std::collections::BTreeMap<String, Vec<String>>; 2]> {
            let raw = std::sync::Arc::new(img);
            let frame = finals_core::ocr::prepare(&raw, l);
            Ok([region_words(&ocr_all_regions(&ocr, &prof, &frame, 0)?), region_words(&ocr_all_regions(&ocr, &prof, &frame, 0)?)])
        };
        let own = read2(src.clone(), &HudLayout::default())?;
        let board = own[0].get("full").is_some_and(|w| w.iter().filter(|x| ["COMBAT", "SUPPORT", "OBJECTIVE"].contains(&x.as_str())).count() >= 2);
        // In play: the match clock shows.
        let playing = own[0].get("top").is_some_and(|w| w.iter().any(|x| (3..=4).contains(&x.len()) && x.chars().all(|c| c.is_ascii_digit())));
        let hud_level = if board {
            1
        } else if playing {
            2
        } else {
            0
        };
        counts[hud_level as usize] += 1;
        let mut baselines: std::collections::HashMap<u32, [std::collections::BTreeMap<String, Vec<String>>; 2]> = std::collections::HashMap::new();
        for (vi, (_, l, w, h)) in variants.iter().enumerate() {
            // Against a plain 16:9 frame of the same height (as soft as this
            // one): what's left is the layout, not the resolution. "vs 1080p"
            // rows compare with the frame itself.
            // (the height the 16:9 layout is drawn at: 16:10 and 4:3 draw it
            // smaller than the screen).
            let drawn = (*h as f32 * ((*w as f32 / *h as f32) / (16.0 / 9.0)).min(1.0)).round() as u32 / 2 * 2;
            // --hud-sized: HUD scale rows against the HUD's drawn size (their
            // HUD columns only mean anything then).
            let scaled = args.iter().any(|a| a == "--hud-sized") && variants[vi].0.contains("scale");
            let bh = if scaled {
                (drawn as f32 * l.hud_scale).round() as u32 / 2 * 2
            } else if variants[vi].0.ends_with("16:9") || variants[vi].0.contains("stretched") || variants[vi].0.contains("scale") {
                1080
            } else {
                drawn
            };
            if !baselines.contains_key(&bh) {
                let b = if bh == 1080 { own.clone() } else { read2(warp(&src, &prof, &HudLayout::default(), bh * 16 / 9, bh, hud_level), &HudLayout::default())? };
                baselines.insert(bh, b);
            }
            let base = baselines[&bh].clone();
            let img = warp(&src, &prof, l, *w, *h, hud_level);
            if let Some(d) = arg_value(args, "--dump") {
                let _ = img.save_bmp(&PathBuf::from(d).join(format!("{fi}_{}.bmp", variants[vi].0.replace([' ', ':', '%'], "_"))));
            }
            let got = read2(img, l)?;
            if args.iter().any(|a| a == "--words") {
                for r in ["sb_rows"] {
                    println!(
                        "{} {r}
  want {:?}
  got  {:?}",
                        variants[vi].0,
                        base[0].get(r),
                        got[0].get(r)
                    );
                }
            }
            for (ri, r) in regions
                .iter()
                .enumerate()
                .filter(|(_, r)| match **r {
                    // Only where the game shows them: the scoreboard regions over a
                    // board, the HUD in play.
                    "full" => true,
                    "killfeed" | "top" | "center" | "chat" => hud_level >= 2,
                    _ => board,
                })
                .flat_map(|x| [(x, 0), (x, 1)])
                .map(|((ri, r), k)| ((ri, k), r))
            {
                let (ri, k) = ri;
                let want = base[k].get(*r).cloned().unwrap_or_default();
                let mut have = got[k].get(*r).cloned().unwrap_or_default();
                let mut found = 0;
                for x in &want {
                    if let Some(i) = have.iter().position(|y| y == x) {
                        have.swap_remove(i);
                        found += 1;
                    }
                }
                if found < want.len() && arg_value(args, "--miss").is_some_and(|m| variants[vi].0 == m) {
                    println!("{fi} {} k{k} {r}: lost {}/{}: left {:?}", f.display(), want.len() - found, want.len(), have);
                }
                score[vi][ri].0 += found;
                score[vi][ri].1 += want.len();
            }
        }
        eprint!("\r{}/{} frames", fi + 1, frames.len());
    }
    eprintln!();
    println!("frames: {} menu, {} scoreboard, {} play", counts[0], counts[1], counts[2]);
    print!("{:<18}", "layout");
    for r in regions {
        print!("{r:>10}");
    }
    println!("{:>10}", "all");
    for (vi, (name, ..)) in variants.iter().enumerate() {
        print!("{name:<18}");
        for (f, t) in &score[vi] {
            if *t == 0 { print!("{:>10}", "-") } else { print!("{:>9.1}%", 100.0 * *f as f32 / *t as f32) }
        }
        let (f, t) = score[vi].iter().fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
        println!("{:>9.1}%", 100.0 * f as f32 / t.max(1) as f32);
    }
    Ok(())
}

/// How long a video file is.
fn file_ms(p: &Path) -> Result<i64> {
    use windows::Win32::Media::MediaFoundation::*;
    unsafe {
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        let r = MFCreateSourceReaderFromURL(&HSTRING::from(p.as_os_str()), None)?;
        let len = r.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)?;
        Ok(len.Anonymous.Anonymous.Anonymous.uhVal as i64 / 10_000)
    }
}

fn cmd_health(args: &[String]) -> Result<()> {
    let target = PathBuf::from(args.get(2).context("usage: health <chunks_dir|file.mp4> [--json] [--plays]")?);
    if args.iter().any(|a| a == "--plays") {
        // The check of a run's first Hardware file, made of every file, as if
        // the health bar had been seen a quarter of the way in.
        let mut files: Vec<PathBuf> = if target.is_dir() { std::fs::read_dir(&target)?.flatten().map(|e| e.path()).collect() } else { vec![target] };
        files.retain(|p| p.extension().is_some_and(|x| x == "mp4"));
        files.sort();
        for p in files {
            let len = file_ms(&p).unwrap_or(0);
            let (t, cpu) = (Instant::now(), process_cpu_100ns());
            let r = finals_core::health::plays(&p, len, Some(len / 4));
            println!("{} {len} ms long: {r:?}, {} ms, processor {} ms", p.display(), t.elapsed().as_millis(), (process_cpu_100ns() - cpu) / 10_000);
        }
        return Ok(());
    }
    let reports = finals_core::health::check_path(&target)?;
    if args.iter().any(|a| a == "--json") {
        println!("{}", serde_json::to_string_pretty(&reports)?);
    } else {
        println!("{}", finals_core::health::format_table(&reports));
    }
    Ok(())
}

/// Nearest-pixel resize (keeps every pixel's real colour, as the pixel
/// check sees them when it samples a grid).
fn resize_nearest(bgra: &[u8], w: usize, h: usize, nw: usize, nh: usize) -> Vec<u8> {
    let mut out = vec![0u8; nw * nh * 4];
    for y in 0..nh {
        let sy = ((2 * y + 1) * h) / (2 * nh);
        for x in 0..nw {
            let sx = ((2 * x + 1) * w) / (2 * nw);
            let (o, s) = ((y * nw + x) * 4, (sy.min(h - 1) * w + sx.min(w - 1)) * 4);
            out[o..o + 4].copy_from_slice(&bgra[s..s + 4]);
        }
    }
    out
}

/// hud-replay pixelcheck <recordings_dir> [--out report.md] [--only <session id part>]
/// Runs the pixel check over each saved game's footage at 1 frame/s and
/// compares its match spans with the ones live reading found.
/// hud-replay video-obs <recordings_dir> <session_id> <out_dir> [--step ms]:
/// read every screen region from a saved game's footage, as the live reader
/// would have, into <out_dir>/observations.jsonl (for `replay <out_dir>`).
fn cmd_video_obs(args: &[String]) -> Result<()> {
    use std::io::Write;
    let usage = "usage: video-obs <recordings_dir> <session_id> <out_dir> [--step ms]";
    let dir = PathBuf::from(args.get(2).context(usage)?);
    let id = args.get(3).context(usage)?;
    let out = PathBuf::from(args.get(4).context(usage)?);
    let step = arg_value(args, "--step").and_then(|v| v.parse::<i64>().ok()).unwrap_or(1000);
    let s: finals_core::session::Session = serde_json::from_str(&std::fs::read_to_string(dir.join("sessions").join(format!("{id}.json")))?)?;
    std::fs::create_dir_all(&out)?;
    let mut f = std::io::BufWriter::new(std::fs::File::create(out.join("observations.jsonl"))?);
    let prof = HudProfile::default_profile();
    let ocr = Ocr::new()?;
    let layout = finals_core::layout::current();
    let mut chunks = s.chunks.clone();
    chunks.sort_by_key(|c| c.start_ms);
    let (t0, mut n, mut err) = (Instant::now(), 0usize, None);
    for c in &chunks {
        let p = dir.join("chunks").join(&c.file);
        if !p.exists() {
            continue;
        }
        finals_core::align::each_still(&p, step, |rel, st| {
            if err.is_some() {
                return;
            }
            let raw = Arc::new(Image { width: st.w as u32, height: st.h as u32, bgra: st.bgra.clone() });
            let img = finals_core::ocr::prepare(&raw, &layout);
            match ocr_all_regions(&ocr, &prof, &img, c.start_ms + rel) {
                Ok(obs) => {
                    for o in obs.into_iter().filter(|o| !o.lines.is_empty()) {
                        let _ = writeln!(f, "{}", serde_json::to_string(&o).unwrap());
                    }
                    n += 1;
                }
                Err(e) => err = Some(e),
            }
        })?;
    }
    if let Some(e) = err {
        return Err(e);
    }
    eprintln!("{} frames read in {:.0}s; player {:?}", n, t0.elapsed().as_secs_f64(), s.player_name);
    Ok(())
}

fn cmd_pixelcheck(args: &[String]) -> Result<()> {
    use finals_core::pixelcheck::{MatchWatch, WatchEvent, clues};
    let dir = PathBuf::from(args.get(2).context("usage: pixelcheck <recordings_dir> [--out report.md] [--only id]")?);
    let only = arg_value(args, "--only");
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir.join("sessions"))?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    files.sort();
    let s_ = |ms: i64| format!("{:.0}", ms as f64 / 1000.0);
    let mut out = vec!["| Game | Live match (s from game start) | Pixel match | Start diff (s) | End diff (s) |".to_string(), "|---|---|---|---|---|".to_string()];
    let (mut ok, mut total, mut extra) = (0, 0, 0);
    for f in files {
        let Ok(s) = serde_json::from_str::<finals_core::session::Session>(&std::fs::read_to_string(&f)?) else {
            continue;
        };
        if only.as_ref().is_some_and(|o| !s.id.contains(o.as_str())) || s.chunks.is_empty() {
            continue;
        }
        let t0 = Instant::now();
        let mut w = MatchWatch::new();
        let mut spans: Vec<(i64, i64)> = Vec::new();
        let mut open: Option<i64> = None;
        let mut last_t = 0i64;
        let mut rec_end = finals_core::pixelcheck::RecordEnd::default();
        let mut rec_stop: Option<i64> = None;
        let mut chunks = s.chunks.clone();
        chunks.sort_by_key(|c| c.start_ms);
        for c in &chunks {
            let p = dir.join("chunks").join(&c.file);
            if !p.exists() {
                continue;
            }
            finals_core::align::each_still(&p, 1000, |rel, st| {
                let t = c.start_ms + rel;
                last_t = t;
                let cl = clues(&s.hud_layout(), &st.bgra, st.w as u32, st.h as u32);
                if let Some(at) = rec_end.feed(t, Some(cl)) {
                    rec_stop.get_or_insert(at);
                }
                match w.feed(t, Some(cl)) {
                    Some(WatchEvent::Started { at_ms }) => open = Some(at_ms),
                    Some(WatchEvent::Ended { at_ms }) => spans.push((open.take().unwrap_or(at_ms), at_ms)),
                    None => {}
                }
            })?;
        }
        // The report closes with the footage: as the app does, an open match
        // ends at its last clue.
        if let Some(WatchEvent::Ended { at_ms }) = w.close() {
            spans.push((open.take().unwrap_or(at_ms), at_ms));
        }
        let rel = |t: i64| t - s.started_ms;
        println!(
            "{}: recording would stop at {} (footage ends {}, last round ends {})",
            s.id,
            rec_stop.map(|t| s_(rel(t))).unwrap_or_else(|| "never".into()),
            s_(rel(last_t)),
            s.matches.last().and_then(|m| m.ended_ms).map(|t| s_(rel(t))).unwrap_or_default()
        );
        let mut used = vec![false; spans.len()];
        for m in &s.matches {
            total += 1;
            let (a, b) = (m.started_ms, m.ended_ms.unwrap_or(s.ended_ms.unwrap_or(m.started_ms)));
            let hit = spans.iter().enumerate().filter(|(_, p)| p.0 < b && p.1 > a).max_by_key(|(_, p)| p.1.min(b) - p.0.max(a));
            let row = match hit {
                Some((i, p)) => {
                    used[i] = true;
                    let (ds, de) = ((p.0 - a) / 1000, (p.1 - b) / 1000);
                    if ds.abs() <= 60 && de.abs() <= 60 {
                        ok += 1;
                    }
                    format!("| {} {} | {}-{} | {}-{} | {:+} | {:+} |", s.id, m.label, s_(rel(a)), s_(rel(b)), s_(rel(p.0)), s_(rel(p.1)), ds, de)
                }
                None => format!("| {} {} | {}-{} | none | | |", s.id, m.label, s_(rel(a)), s_(rel(b))),
            };
            println!("{row}");
            out.push(row);
        }
        for (i, p) in spans.iter().enumerate().filter(|(i, _)| !used[*i]) {
            let _ = i;
            extra += 1;
            let row = format!("| {} (no live match) | | {}-{} | | |", s.id, s_(rel(p.0)), s_(rel(p.1)));
            println!("{row}");
            out.push(row);
        }
        eprintln!("{}: {} spans in {:.0}s", s.id, spans.len(), t0.elapsed().as_secs_f32());
    }
    let summary = format!("\n{ok} of {total} live matches have a pixel match within 60 s at both ends; {extra} pixel matches with no live match.");
    println!("{summary}");
    out.push(summary);
    if let Some(o) = arg_value(args, "--out") {
        std::fs::write(o, out.join("\n") + "\n")?;
    }
    Ok(())
}

/// hud-replay frames <chunk.mp4> <out_dir> <ms>... [--size 640x360 | --full]
fn cmd_frames(args: &[String]) -> Result<()> {
    use windows_capture::encoder::{ImageEncoder, ImageEncoderPixelFormat, ImageFormat};
    let (Some(src), Some(dir)) = (args.get(2), args.get(3)) else { anyhow::bail!("usage: frames <chunk.mp4> <out_dir> <ms>... [--size WxH | --full]") };
    let times: Vec<i64> = args[4..].iter().take_while(|a| !a.starts_with("--")).map(|a| a.parse()).collect::<Result<_, _>>()?;
    let full = args.iter().any(|a| a == "--full");
    let (nw, nh) = arg_value(args, "--size").and_then(|s| s.split_once('x').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))).unwrap_or((640usize, 360usize));
    std::fs::create_dir_all(dir)?;
    let enc = ImageEncoder::new(ImageFormat::Png, ImageEncoderPixelFormat::Bgra8)?;
    for (t, s) in finals_core::align::stills_at(Path::new(src), &times)? {
        let (px, w, h) = if full { (s.bgra, s.w, s.h) } else { (resize_nearest(&s.bgra, s.w, s.h, nw, nh), nw, nh) };
        let out = Path::new(dir).join(format!("{t}.png"));
        std::fs::write(&out, enc.encode(&px, w as u32, h as u32)?)?;
        println!("{} ({}x{} from {}x{})", out.display(), w, h, s.w, s.h);
    }
    Ok(())
}

/// bars <root> [id...]: what the red bar of each death says, read again
/// from the videos that are still there, beside what the report has. Then
/// the deaths with another killer once the report is worked out anew (with
/// the bars it has, with these, and once more), and any number that changes.
/// It works on copies and saves nothing.
fn cmd_bars(args: &[String]) -> Result<()> {
    let root = std::path::Path::new(args.get(2).context("root")?);
    for s in finals_core::store::Store::new(root)?.list_sessions() {
        if args.len() > 3 && !args[3..].contains(&s.id) || !s.chunks.iter().any(|c| root.join("chunks").join(&c.file).exists()) {
            continue;
        }
        let mut now = finals_core::postmatch::read_bars_again(&s, &|f: &str| root.join("chunks").join(f))?;
        // What is said where the video is gone stays as it was.
        let filmed = |t: i64| s.chunks.iter().any(|c| c.start_ms <= t && t < c.end_ms && root.join("chunks").join(&c.file).exists());
        for (a, b) in s.death_banners.iter().zip(&mut now) {
            if !filmed(a.start_ms + 500) {
                *b = a.clone();
            }
        }
        for (a, b) in s.death_banners.iter().zip(&now) {
            let death = s.matches.iter().find_map(|m| m.events.iter().filter(|e| e.kind == finals_core::session::EventKind::Death && (e.t_ms - a.start_ms).abs() < 8_000).min_by_key(|e| (e.t_ms - a.start_ms).abs()).map(|e| (m.started_ms, e.detail.clone())));
            println!("{}\t{}\t{:?}\t{:?} {:?}\t{:?} {:?}", s.id, (a.start_ms - death.as_ref().map_or(s.started_ms, |d| d.0)) / 1000, death.map(|d| d.1), a.fresh, a.killer, b.fresh, b.killer);
        }
        let mut old = s.clone();
        old.recompute();
        let mut new = s.clone();
        new.death_banners = now;
        new.recompute();
        let mut again = new.clone();
        again.recompute();
        type Death = (usize, i64, Option<String>);
        let deaths = |s: &finals_core::session::Session| -> Vec<Death> {
            use finals_core::session::{EventKind, EventStatus};
            let there = |e: &&finals_core::session::Event| e.kind == EventKind::Death && !matches!(e.status, EventStatus::Removed | EventStatus::Duplicate | EventStatus::Misread);
            s.matches.iter().enumerate().flat_map(|(i, m)| m.events.iter().filter(there).map(move |e| (i, (e.t_ms - m.started_ms) / 1000, e.detail.clone()))).collect()
        };
        let all = [&s, &old, &new, &again].map(deaths);
        let mut times: Vec<_> = all.iter().flatten().map(|d| (d.0, d.1)).collect();
        times.sort();
        times.dedup();
        for (i, t) in times {
            let who = all.each_ref().map(|d| d.iter().find(|d| (d.0, d.1) == (i, t)).map_or("(no death)", |d| d.2.as_deref().unwrap_or("-")));
            if who.iter().any(|w| *w != who[0]) {
                println!("killer\t{}\t{i}\t{}:{:02}\t{}", s.id, t / 60, t % 60, who.join("\t"));
            }
        }
        let numbers = |s: &finals_core::session::Session| s.matches.iter().map(|m| &m.stats).chain([&s.totals]).map(|t| [t.elims, t.deaths, t.assists, t.revives]).collect::<Vec<_>>();
        if [&old, &new, &again].iter().any(|x| numbers(x) != numbers(&s)) {
            println!("NUMBERS\t{}\t{:?}\t{:?}\t{:?}\t{:?}", s.id, numbers(&s), numbers(&old), numbers(&new), numbers(&again));
        }
        let (a, b) = (finals_core::session::unclaimed_banners(&old), finals_core::session::unclaimed_banners(&new));
        if a.len() != b.len() {
            println!("bars no death goes with\t{}\t{:?}\t{:?}", s.id, a.iter().map(|b| &b.1).collect::<Vec<_>>(), b.iter().map(|b| &b.1).collect::<Vec<_>>());
        }
    }
    Ok(())
}

fn cmd_rebuild(args: &[String]) -> Result<()> {
    // hud-replay rebuild <session.json> [out.json]: re-run the lobby and
    // tally passes on a saved session (after detection rule changes).
    let Some(src) = args.get(2) else { anyhow::bail!("usage: rebuild <session.json> [out.json]") };
    let mut s: finals_core::session::Session = serde_json::from_str(&std::fs::read_to_string(src)?)?;
    s.recompute();
    for m in &s.matches {
        for k in m.kills.iter().filter(|k| k.revive && !k.duplicate) {
            println!("{:7.1}  {} revived {}", (k.t_ms - m.started_ms) as f64 / 1000.0, k.killer.as_deref().unwrap_or("?"), k.victim.as_deref().unwrap_or("?"));
        }
    }
    println!("revives: {}", s.totals.revives);
    if let Some(out) = args.get(3) {
        std::fs::write(out, serde_json::to_string_pretty(&s)?)?;
    }
    Ok(())
}

/// Every game in the folder, its best and its saved moments aside.
const PLAIN: finals_core::shrink::Sharp = finals_core::shrink::Sharp { games: Some(0), saved: true };

fn main() -> Result<()> {
    if finals_core::cardtry::asked(std::env::args()) {
        return Ok(());
    }
    finals_core::logging::init(None);
    // hud-replay try-card: as the app does at its start on a card it hasn't met.
    if std::env::args().nth(1).as_deref() == Some("try-card") {
        let t = std::time::Instant::now();
        finals_core::cardtry::watch(Default::default());
        println!("tried: {} in {:.1?}; given up on: {:#?}", finals_core::cardtry::ready(), t.elapsed(), finals_core::capture::gave_up(&finals_core::settings::config_dir()));
        return Ok(());
    }
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    let args: Vec<String> = std::env::args().collect();
    fn cmd_banners(args: &[String]) -> anyhow::Result<()> {
        // hud-replay banners <session.json> <chunks_dir>: the red death
        // banners in each round (round time).
        let (Some(src), Some(dir)) = (args.get(2), args.get(3)) else { anyhow::bail!("usage: banners <session.json> <chunks_dir>") };
        let s: finals_core::session::Session = serde_json::from_str(&std::fs::read_to_string(src)?)?;
        let t = std::time::Instant::now();
        let spans = finals_core::align::scan_banners(&s, &|f: &str| std::path::Path::new(dir).join(f), &Default::default(), &Default::default(), &|| false)?;
        let clock = |ms: i64| {
            let neg = ms < 0;
            let s = ms.abs() / 1000;
            format!("{}{}:{:02}.{}", if neg { "-" } else { "" }, s / 60, s % 60, ms.abs() % 1000 / 100)
        };
        for m in &s.matches {
            let end = m.ended_ms.unwrap_or(i64::MAX);
            let here: Vec<String> =
                spans.iter().filter(|(a, _)| *a >= m.started_ms - 2_000 && *a <= end + 2_000).map(|(a, b)| format!("{}-{}", clock(a - m.started_ms), clock(b - m.started_ms))).collect();
            println!("{}: {}", m.label, here.join(", "));
        }
        println!("scanned in {:.1}s", t.elapsed().as_secs_f32());
        Ok(())
    }
    match args.get(1).map(|s| s.as_str()) {
        Some("ocr") => cmd_ocr(&args),
        Some("screens") => cmd_screens(&args),
        Some("replay") => cmd_replay(&args),
        Some("capture-test") => cmd_capture_test(&args),
        Some("health") => cmd_health(&args),
        // hp-put <folder of reports> <folder of what hp printed, <file>.txt> <out>:
        // the health put into the reports as the after-game read does.
        Some("hp-put") => {
            for f in std::fs::read_dir(&args[2])?.flatten().filter(|f| f.path().extension().is_some_and(|e| e == "json")) {
                let Ok(mut s) = serde_json::from_slice::<finals_core::session::Session>(&std::fs::read(f.path())?) else { continue };
                let (mut seen, mut missing) = (Vec::new(), 0);
                for c in s.chunks.clone() {
                    let name = Path::new(&c.file).file_name().unwrap_or_default().to_string_lossy().to_string();
                    let Ok(text) = std::fs::read_to_string(Path::new(&args[3]).join(format!("{name}.txt"))) else {
                        missing += 1;
                        continue;
                    };
                    for l in text.lines() {
                        let v: Vec<&str> = l.split_whitespace().collect();
                        let (Some("0"), true, Ok(ms)) = (v.get(1).copied(), v.len() == 8, v[0].parse::<i64>()) else { continue };
                        let Ok(own) = v[2].parse() else { continue };
                        let look = finals_core::hp::Look { own, max: v[3].parse().ok().filter(|m| *m > 0), mates: [4, 5, 6, 7].map(|i| v[i].parse().ok()) };
                        finals_core::hp::note(&mut seen, c.start_ms + ms, &look);
                    }
                }
                finals_core::hp::put(&mut s, &seen);
                let of = |h: &finals_core::hp::Health| h.own.len() + h.mates.iter().map(|m| m.len()).sum::<usize>();
                println!("{}: {} runs, steps {:?}, files missing {missing} of {}", s.id, seen.len(), s.matches.iter().map(|m| of(&m.health)).collect::<Vec<_>>(), s.chunks.len());
                std::fs::create_dir_all(&args[4])?;
                std::fs::write(Path::new(&args[4]).join(f.file_name()), serde_json::to_vec(&s)?)?;
            }
            Ok(())
        }
        // hp <file.mp4> [every ms]: the health bars, a line per look.
        // hp-cut <file of nv12 pieces> <frame w> <h> <piece x> <y> <w> <h>
        Some("hp-cut") => {
            let n: Vec<usize> = args[3..9].iter().map(|x| x.parse().unwrap_or(0)).collect();
            let data = std::fs::read(&args[2])?;
            let t0 = Instant::now();
            for piece in data.chunks_exact(n[4] * n[5] * 3 / 2) {
                let l = finals_core::hp::look_in_cut(&Default::default(), (n[0], n[1]), (n[2], n[3], n[4], n[5]), piece);
                println!("{}", l.map_or("-".into(), |l| format!("{:.3} {} {}", l.own, l.max.unwrap_or(0), l.mates.map(|m| m.map_or("-".into(), |m| format!("{m:.3}"))).join(" "))));
            }
            eprintln!("{:?}", t0.elapsed());
            Ok(())
        }
        Some("hp") => {
            let every = args.get(3).and_then(|x| x.parse().ok()).unwrap_or(100);
            let t0 = Instant::now();
            for (ms, banner, l) in finals_core::hp::scan(Some(Default::default()), Path::new(&args[2]), every)? {
                let l = l.map(|l| format!("{:.3} {} {}", l.own, l.max.unwrap_or(0), l.mates.map(|m| m.map_or("-".into(), |m| format!("{m:.3}"))).join(" ")));
                println!("{ms} {} {}", banner as u8, l.unwrap_or("-".into()));
            }
            eprintln!("{:.1} s", t0.elapsed().as_secs_f32());
            Ok(())
        }
        // ring <root> <folder of videos> <session id>... [--keep]: your own tries at a steal, as
        // the saved video shows them (it is only read), and the time the looks took. With --keep
        // into the report in <root>.
        Some("ring") => {
            let store = finals_core::store::Store::new(Path::new(args.get(2).context("a folder")?))?;
            for id in args[4..].iter().filter(|a| *a != "--keep") {
                let t0 = Instant::now();
                let mut s = store.load_session(id)?;
                let (seen, took, n) = finals_core::ownsteal::scan(Path::new(&args[3]), &s)?;
                let whole = finals_core::ownsteal::whole(&seen);
                finals_core::ownsteal::put(&mut s, &seen, &[(i64::MIN, i64::MAX)]);
                println!("{}", serde_json::json!({ "game": id, "holds": whole, "tries": s.own_tries, "looks": n, "ms": took.as_millis() as u64, "all_s": t0.elapsed().as_secs() }));
                if args.iter().any(|a| a == "--keep") {
                    let tries = s.own_tries.clone();
                    store.edit(id, |s| {
                        s.own_tries = tries;
                        Ok(())
                    })?;
                }
            }
            Ok(())
        }
        Some("banners") => cmd_banners(&args),
        Some("frames") => cmd_frames(&args),
        // stage <session.json or folder of them> <chunks_dir>...: what the video has of your
        // team's intros and the winners, a line of JSON a game. Files are only read.
        Some("stage") => {
            let src = std::path::Path::new(args.get(2).context("a report or a folder of them")?);
            let dirs: Vec<_> = args[3..].iter().map(std::path::PathBuf::from).collect();
            let mut files = if src.is_dir() { std::fs::read_dir(src)?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect() } else { vec![src.to_path_buf()] };
            files.sort();
            for f in files {
                let s: finals_core::session::Session = serde_json::from_str(&std::fs::read_to_string(&f)?)?;
                let place = |f: &str| dirs.iter().map(|d| d.join(f)).find(|p| p.exists()).unwrap_or_default();
                let t = std::time::Instant::now();
                let seen = finals_core::stage::look(&s, &place, &|| false)?;
                println!("{}", serde_json::json!({ "id": s.id, "stage": seen, "seconds": t.elapsed().as_secs_f32(), "processor": finals_core::postmatch::processor_seconds() }));
            }
            Ok(())
        }
        // loadout <session.json> <chunks_dir> [--every ms] [--save <file>] [--all | --mates]:
        // what you played with; --save: the report with it, in another file. --all:
        // every key frame of the rounds, a line each; --mates: the same for the
        // slots of whoever you watch. The recordings are only read.
        // loadout --app <root> <id>: as the app does it, into the report.
        Some("loadout") if args.get(2).is_some_and(|a| a == "--app") => {
            let store = finals_core::store::Store::new(std::path::Path::new(args.get(3).context("a root")?))?;
            println!("{}", finals_core::loadout::run(&store, args.get(4).context("a game")?, &|| false)?);
            Ok(())
        }
        Some("loadout") => {
            use finals_core::loadout;
            let mut s: finals_core::session::Session = serde_json::from_str(&std::fs::read_to_string(args.get(2).context("a report")?)?)?;
            let dir = std::path::PathBuf::from(args.get(3).context("its chunks")?);
            let t = std::time::Instant::now();
            let (all, mates) = (args.iter().any(|a| a == "--all"), args.iter().any(|a| a == "--mates"));
            let say = |l: &loadout::Look| println!("{} {} {}", l.t_ms, if l.hand > 4 { "-".into() } else { l.hand.to_string() }, l.kinds.iter().map(|k| if k.is_empty() { ".".into() } else { k.join("/") }).collect::<Vec<_>>().join(" "));
            if all || mates {
                let mut place = finals_core::slots::CORNER;
                if mates {
                    (place[0], place[1]) = (place[0] + 20.0 / 1920.0, place[1] - 94.0 / 1080.0);
                }
                loadout::every_look(&s, &|f| dir.join(f), place)?.iter().for_each(say);
            } else {
                let every = arg_value(&args, "--every").and_then(|v| v.parse().ok()).unwrap_or(loadout::EVERY_MS);
                s.loadouts = loadout::look(&s, &|f| dir.join(f), every, &|| false)?;
                for h in s.loadouts.iter().flat_map(|h| &h.had) {
                    println!("{}", serde_json::to_string(h)?);
                }
                if let Some(to) = arg_value(&args, "--save") {
                    std::fs::write(to, serde_json::to_string(&s)?)?;
                }
            }
            eprintln!("{} {:.1} s, {:.1} of processor", s.id, t.elapsed().as_secs_f32(), finals_core::postmatch::processor_seconds());
            Ok(())
        }
        Some("pixelcheck") => cmd_pixelcheck(&args),
        Some("video-obs") => cmd_video_obs(&args),
        Some("kfbench") => {
            // hud-replay kfbench <frames dir> [--every N]: the killfeed read as
            // the app reads it vs from its team-coloured ink, frame by frame.
            let dir = PathBuf::from(args.get(2).context("frames dir required")?);
            let every: usize = arg_value(&args, "--every").and_then(|v| v.parse().ok()).unwrap_or(1);
            let prof = load_profile(&args)?;
            let ocr = Ocr::new()?;
            let r = prof.def.regions.get("killfeed").context("no killfeed region")?.clone();
            let mut files: Vec<_> = std::fs::read_dir(&dir)?.filter_map(|e| e.ok()).map(|e| e.path()).collect();
            files.sort();
            let (mut na, mut nb, mut nf) = (0usize, 0usize, 0usize);
            let (mut only_a, mut only_b) = (0usize, 0usize);
            let (mut ta, mut tb) = (0f32, 0f32);
            let mut det = finals_core::detector::Detector::new(prof.clone(), &arg_value(&args, "--player").unwrap_or_default());
            for p in files.iter().step_by(every) {
                let mut img = load_image(p)?;
                // A kill-feed picture ("<t>_k.jpg"): put it where it sits in a 1080p frame.
                if p.to_string_lossy().ends_with("_k.jpg") {
                    img = finals_core::ocr::Image::load(p)?;
                    let (w, h) = (1920usize, 1080usize);
                    let mut px = vec![0u8; w * h * 4];
                    finals_core::feedpics::paste(&mut px, w, h, &img.bgra, img.width as usize, img.height as usize, finals_core::feedpics::KILLFEED_BOX);
                    img = finals_core::ocr::Image { width: w as u32, height: h as u32, bgra: px };
                }
                if let Some(dir) = arg_value(&args, "--save") {
                    let _ = img.crop_scaled(r.rect, r.scale).save_bmp(&std::path::Path::new(&dir).join(format!("{}.bmp", p.file_stem().unwrap().to_string_lossy())));
                }
                let t = Instant::now();
                let mut a = ocr.recognize(&img.crop_scaled(r.rect, r.scale), r.rect, r.scale, img.width, img.height)?;
                if args.iter().any(|a| a == "--fill") {
                    finals_core::ocr::fill_missing_names(&ocr, &img, r.rect, r.scale, &mut a);
                }
                ta += t.elapsed().as_secs_f32();
                let t = Instant::now();
                let b = finals_core::ocr::recognize_killfeed_ink(&ocr, &img, r.rect, r.scale)?;
                tb += t.elapsed().as_secs_f32();
                let (ra, rb) = (finals_core::detector::killfeed_rows(&a), finals_core::detector::killfeed_rows(&b));
                nf += 1;
                na += ra.len();
                nb += rb.len();
                let has =
                    |rs: &[(String, String)], r: &(String, String)| rs.iter().any(|x| finals_core::text::name_similarity(&x.0, &r.0) >= 0.6 && finals_core::text::name_similarity(&x.1, &r.1) >= 0.6);
                only_a += ra.iter().filter(|r| !has(&rb, r)).count();
                only_b += rb.iter().filter(|r| !has(&ra, r)).count();
                if args.iter().any(|a| a == "--raw") {
                    println!("{}", p.file_name().unwrap().to_string_lossy());
                    for (tag, ls) in [("app", &a), ("ink", &b)] {
                        for l in ls.iter() {
                            println!("   {tag} raw: {}", l.words.iter().map(|w| format!("{}@{:.3}{}", w.text, w.x, if w.rgb.is_some() { "c" } else { "" })).collect::<Vec<_>>().join("  "));
                        }
                    }
                }
                // --detect: the kill-feed reads the detector makes of these
                // pictures, one read each, plain and ink in turn as the
                // after-game read does.
                if args.iter().any(|a| a == "--detect") {
                    let t0: i64 = p.file_stem().and_then(|s| s.to_str()).and_then(|s| s.split('_').next()).and_then(|s| s.parse().ok()).unwrap_or(0);
                    let mut lines = if nf % 2 == 1 { a.clone() } else { b.clone() };
                    if nf % 2 == 0 && args.iter().any(|a| a == "--fill") {
                        finals_core::ocr::fill_missing_names(&ocr, &img, r.rect, r.scale, &mut lines);
                    }
                    if args.iter().any(|a| a == "--raw") {
                        for row in finals_core::detector::regroup_rows(&lines) {
                            println!(
                                "   row y{:.3} {} : {}",
                                row.cy(),
                                if nf % 2 == 1 { "app" } else { "ink" },
                                row.words.iter().map(|w| format!("{}{}", w.text, w.rgb.map(|c| format!("[{},{},{}]", c[0], c[1], c[2])).unwrap_or_default())).collect::<Vec<_>>().join(" ")
                            );
                        }
                    }
                    for s in det.feed(&finals_core::types::Observation { video: false, t_ms: t0, region: "killfeed".into(), lines }) {
                        print_feed_signal(&s);
                    }
                }
                if ra != rb {
                    println!("{}", p.file_name().unwrap().to_string_lossy());
                    println!("   app: {:?}", ra);
                    println!("   ink: {:?}", rb);
                }
            }
            for s in det.flush(i64::MAX) {
                print_feed_signal(&s);
            }
            println!("only app {only_a}, only ink {only_b}");
            println!("{nf} frames: app {na} rows ({:.1} ms/frame), ink {nb} rows ({:.1} ms/frame)", ta * 1000.0 / nf as f32, tb * 1000.0 / nf as f32);
            Ok(())
        }
        Some("feedscan") => {
            // hud-replay feedscan <feed dir> [--every N] [--sample M]: list
            // the kill-feed pictures whose read rows differ from the last
            // listed one, plus every Mth picture (default 40) so silent
            // misreads get picked too. For building accuracy test sets.
            let dir = PathBuf::from(args.get(2).context("feed dir required")?);
            let every: usize = arg_value(&args, "--every").and_then(|v| v.parse().ok()).unwrap_or(2);
            let sample: usize = arg_value(&args, "--sample").and_then(|v| v.parse().ok()).unwrap_or(40);
            let prof = load_profile(&args)?;
            let ocr = Ocr::new()?;
            let regions = finals_core::ocr::region_order(&prof);
            let (_, def) = regions.iter().find(|(n, _)| n == "killfeed").context("no killfeed region")?;
            let mut files: Vec<_> = std::fs::read_dir(&dir)?.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.to_string_lossy().ends_with("_k.jpg")).collect();
            files.sort();
            let mut last: Vec<(String, String)> = Vec::new();
            for (i, p) in files.iter().enumerate().step_by(every) {
                let src = finals_core::ocr::Image::load(p)?;
                let (w, h) = (1920usize, 1080usize);
                let mut px = vec![0u8; w * h * 4];
                finals_core::feedpics::paste(&mut px, w, h, &src.bgra, src.width as usize, src.height as usize, finals_core::feedpics::KILLFEED_BOX);
                let raw = std::sync::Arc::new(finals_core::ocr::Image { width: w as u32, height: h as u32, bgra: px });
                let img = finals_core::ocr::prepare(&raw, &finals_core::layout::current());
                let crop = finals_core::ocr::hud_crop(&img, def.rect, def.scale, finals_core::ocr::hud_anchor("killfeed"));
                // --ink: every picture, read as the ink read does, each row's
                // words with their colours (for cataloguing row kinds).
                if args.iter().any(|a| a == "--ink") {
                    let mut l = finals_core::ocr::recognize_killfeed_ink(&ocr, &img, def.rect, def.scale)?;
                    finals_core::ocr::fill_missing_names(&ocr, &img, def.rect, def.scale, &mut l);
                    let rows: Vec<String> = finals_core::detector::regroup_rows(&l)
                        .iter()
                        .map(|r| r.words.iter().map(|w| format!("{}{}", w.text, w.rgb.map(|c| format!("[{},{},{}]", c[0], c[1], c[2])).unwrap_or_default())).collect::<Vec<_>>().join(" "))
                        .collect();
                    println!("{}\t{}", p.display(), rows.join(" | "));
                    continue;
                }
                let rows = finals_core::detector::killfeed_rows(&ocr.recognize(&crop, def.rect, def.scale, img.width, img.height)?);
                let sampled = i % (every * sample) == 0;
                if rows != last || sampled {
                    println!("{}\t{}\t{}", p.display(), if sampled && rows == last { "sample" } else { "changed" }, rows.iter().map(|(k, v)| format!("{k} > {v}")).collect::<Vec<_>>().join(" | "));
                    last = rows;
                }
            }
            Ok(())
        }
        Some("glyphs") => {
            // hud-replay glyphs <answers.tsv> --out <json>: cut kill-feed
            // letters from names Windows OCR read exactly, in every picture
            // of the answer folders under reread-root (reread-1205 stays
            // unseen, to score on). See namematch.rs.
            use finals_core::{accuracy, namematch};
            let path = PathBuf::from(args.get(2).context("answers file required")?);
            let out = PathBuf::from(arg_value(&args, "--out").context("--out required")?);
            let base = path.parent().map(PathBuf::from).unwrap_or_default();
            let prof = load_profile(&args)?;
            let ocr = Ocr::new()?;
            let regions = finals_core::ocr::region_order(&prof);
            let (_, def) = regions.iter().find(|(n, _)| n == "killfeed").context("no killfeed region")?;
            let pics = accuracy::load_answers(&path)?;
            let folder = |p: &str| std::path::Path::new(p).parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
            let mut folders: Vec<String> = pics.iter().map(|(p, _)| folder(p)).filter(|f| f.contains("reread-root")).collect();
            folders.dedup();
            // Per char: width -> (summed ink, count).
            let mut sums: std::collections::BTreeMap<char, std::collections::BTreeMap<usize, (Vec<f32>, usize)>> = Default::default();
            let (mut rights, mut gaps): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
            let mut advs: std::collections::BTreeMap<char, Vec<usize>> = Default::default();
            let mut wanted: std::collections::BTreeSet<char> = Default::default();
            let gh = namematch::GLYPH_H;
            for f in &folders {
                let game: Vec<accuracy::Answer> = pics.iter().filter(|(p, _)| folder(p) == *f).flat_map(|(_, a)| a.clone()).collect();
                let roster = accuracy::roster(&game);
                wanted.extend(roster.iter().flat_map(|n| n.chars()));
                let mut files: Vec<PathBuf> = std::fs::read_dir(base.join(f))?.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.to_string_lossy().ends_with("_k.jpg")).collect();
                files.sort();
                eprintln!("{f}: {} pictures, roster {}", files.len(), roster.len());
                for file in files {
                    let src = finals_core::ocr::Image::load(&file)?;
                    let (w, h) = (1920usize, 1080usize);
                    let mut px = vec![0u8; w * h * 4];
                    finals_core::feedpics::paste(&mut px, w, h, &src.bgra, src.width as usize, src.height as usize, finals_core::feedpics::KILLFEED_BOX);
                    let raw = std::sync::Arc::new(finals_core::ocr::Image { width: w as u32, height: h as u32, bgra: px });
                    let img = finals_core::ocr::prepare(&raw, &finals_core::layout::current());
                    let crop = finals_core::ocr::hud_crop(&img, def.rect, def.scale, finals_core::ocr::hud_anchor("killfeed"));
                    let (cw, ch) = (crop.width as usize, crop.height as usize);
                    let ink: Vec<f32> = crop.team_ink().bgra.chunks_exact(4).map(|p| (255 - p[0]) as f32 / 255.0).collect();
                    let lines = finals_core::ocr::recognize_killfeed_ink(&ocr, &img, def.rect, def.scale)?;
                    for l in &lines {
                        for (wi, wd) in l.words.iter().enumerate() {
                            if wd.text.chars().count() < 3 || !roster.contains(&wd.text) {
                                continue;
                            }
                            let r = def.rect;
                            let x0 = (((wd.x - r[0]) / r[2] * cw as f32) as isize - 4).max(0) as usize;
                            let x1 = ((((wd.x + wd.w) - r[0]) / r[2] * cw as f32) as usize + 4).min(cw - 1);
                            let y0 = (((wd.y - r[1]) / r[3] * ch as f32) as isize - 4).max(0) as usize;
                            let y1 = ((((wd.y + wd.h) - r[1]) / r[3] * ch as f32) as usize + 4).min(ch - 1);
                            let Some(top) = (y0..=y1).find(|&y| (x0..=x1).any(|x| ink[y * cw + x] >= 0.25)) else {
                                continue;
                            };
                            if top + gh > ch {
                                continue;
                            }
                            let bw = x1 - x0 + 1;
                            let sub: Vec<f32> = (0..gh).flat_map(|y| (x0..=x1).map(move |x| (top + y) * cw + x)).map(|i| ink[i]).collect();
                            let Some(slices) = namematch::slice_letters(&sub, bw, gh, &wd.text) else {
                                continue;
                            };
                            if wi + 1 == l.words.len() {
                                rights.push(x0 + slices.last().unwrap().1);
                            }
                            for (c, pair) in wd.text.chars().zip(slices.windows(2)) {
                                gaps.push(pair[1].0 - pair[0].1 - 1);
                                advs.entry(c).or_default().push(pair[1].0 - pair[0].0);
                            }
                            for (c, &(a, b)) in wd.text.chars().zip(&slices) {
                                let gw = b - a + 1;
                                let e = sums.entry(c).or_default().entry(gw).or_insert_with(|| (vec![0.0; gw * gh], 0));
                                for y in 0..gh {
                                    for x in 0..gw {
                                        e.0[y * gw + x] += sub[y * bw + a + x];
                                    }
                                }
                                e.1 += 1;
                            }
                        }
                    }
                }
            }
            let median = |v: &mut Vec<usize>| {
                v.sort();
                v.get(v.len() / 2).copied().unwrap_or(0)
            };
            let mut glyphs = std::collections::BTreeMap::new();
            for (c, widths) in &sums {
                // The most common width only: averaging slices of other
                // widths would smear the letter.
                let (gw, (sum, n)) = widths.iter().max_by_key(|(_, (_, n))| *n).unwrap();
                let total: usize = widths.values().map(|(_, n)| n).sum();
                println!("{c}: {n} of {total} at width {gw}, next letter {} on", advs.get(c).map(|v| v.len()).unwrap_or(0));
                let adv = advs.get_mut(c).map(|v| median(v)).unwrap_or(0);
                glyphs.insert(*c, namematch::Glyph { w: *gw, adv, ink: sum.iter().map(|s| (s / *n as f32 * 255.0).round() as u8).collect() });
            }
            let missing: String = wanted.iter().filter(|c| !glyphs.contains_key(c)).collect();
            println!("missing from the glyph file: {missing:?}");
            let g = namematch::Glyphs { glyphs, victim_right: median(&mut rights), gap: median(&mut gaps) };
            println!("victim_right {}, gap {}", g.victim_right, g.gap);
            std::fs::write(&out, serde_json::to_string(&g)?)?;
            Ok(())
        }
        Some("darkfeed") => {
            // hud-replay darkfeed <session.json> <feed dir>: the kill-feed
            // pictures that lay dark under a menu, and the lines matched in
            // them made bright again.
            let [file, dir] = [2, 3].map(|i| args.get(i).map(PathBuf::from));
            let s: finals_core::session::Session = serde_json::from_slice(&std::fs::read(file.context("session.json")?)?)?;
            let least: f32 = arg_value(&args, "--min").and_then(|v| v.parse().ok()).unwrap_or(finals_core::namematch::MIN_SCORE);
            let feed: Vec<_> = finals_core::feedpics::list(&dir.context("feed dir")?, s.started_ms, i64::MAX).into_iter().filter(|(_, k, _)| *k == 'k').collect();
            let glyphs = finals_core::namematch::load_glyphs();
            for (i, m) in s.matches.iter().enumerate() {
                let lobby: Vec<String> = m.lobby.players.iter().map(|p| p.name.clone()).collect();
                let end = m.ended_ms.unwrap_or(m.started_ms);
                for (t, _, p) in feed.iter().filter(|(t, ..)| (m.started_ms..=end).contains(t)) {
                    let pic = finals_core::ocr::Image::load(p)?;
                    if !finals_core::feedpics::dimmed(&pic) {
                        continue;
                    }
                    let at = Instant::now();
                    let rows: Vec<_> = finals_core::feedpics::BRIGHTER.iter().flat_map(|&by| finals_core::namematch::match_rows_at(&finals_core::namematch::sharp_crop(&finals_core::feedpics::brightened(&pic, by)), &glyphs, &lobby, least)).collect();
                    let rel = (t - m.started_ms) / 1000;
                    println!("R{} {}:{:02} {t} {} ms {}", i + 1, rel / 60, rel % 60, at.elapsed().as_millis(), rows.iter().map(|r| format!("{} > {} {:.2}", r.killer.as_deref().unwrap_or("?"), r.victim, r.score)).collect::<Vec<_>>().join(" | "));
                }
            }
            let dark: Vec<i64> = feed.iter().filter(|(_, _, p)| finals_core::ocr::Image::load(p).is_ok_and(|x| finals_core::feedpics::dimmed(&x))).map(|(t, ..)| *t).collect();
            let at = Instant::now();
            for x in finals_core::postmatch::lines_under_a_menu(&s, &feed, &dark) {
                println!("   => {}", serde_json::to_string(&x)?);
            }
            println!("lines looked for in {} ms, {} dark pictures", at.elapsed().as_millis(), dark.len());
            Ok(())
        }
        Some("matchshow") => {
            // hud-replay matchshow <picture> <name> --out <bmp> [--glyphs <json>]:
            // where the name's stamp fits the picture best, as three bands:
            // the real ink, the stamp, and both (red = real, green = stamp,
            // yellow = both).
            use finals_core::namematch;
            let pic = PathBuf::from(args.get(2).context("picture required")?);
            let name = args.get(3).context("name required")?.clone();
            let out = PathBuf::from(arg_value(&args, "--out").context("--out required")?);
            let glyphs = match arg_value(&args, "--glyphs") {
                Some(p) => namematch::load_glyphs_from(std::path::Path::new(&p))?,
                None => namematch::load_glyphs(),
            };
            let prof = load_profile(&args)?;
            let regions = finals_core::ocr::region_order(&prof);
            let (_, def) = regions.iter().find(|(n, _)| n == "killfeed").context("no killfeed region")?;
            let src = finals_core::ocr::Image::load(&pic)?;
            let (w, h) = (1920usize, 1080usize);
            let mut px = vec![0u8; w * h * 4];
            finals_core::feedpics::paste(&mut px, w, h, &src.bgra, src.width as usize, src.height as usize, finals_core::feedpics::KILLFEED_BOX);
            let img = finals_core::ocr::prepare(&std::sync::Arc::new(finals_core::ocr::Image { width: w as u32, height: h as u32, bgra: px }), &finals_core::layout::current());
            let crop = finals_core::ocr::hud_crop(&img, def.rect, def.scale, finals_core::ocr::hud_anchor("killfeed"));
            let (cw, ch) = (crop.width as usize, crop.height as usize);
            let ink: Vec<f32> = crop.team_ink().bgra.chunks_exact(4).map(|p| (255 - p[0]) as f32 / 255.0).collect();
            let s = glyphs.stamp(&name).context("a letter of the name is not in the glyph file")?;
            let gh = namematch::GLYPH_H;
            let mut best = (f32::MIN, 0, 0);
            for y in 0..=ch - gh {
                for x in 0..=cw - s.w {
                    let v = namematch::ncc(&ink, cw, x, y, &s);
                    if v > best.0 {
                        best = (v, x, y);
                    }
                }
            }
            let (sc, bx, by) = best;
            println!("{name}: best fit {sc:.2} at x {bx} y {by}; name ends at {} (feed edge {})", bx + s.w - namematch::MARGIN - 1, glyphs.victim_right);
            let pad = 30usize;
            let (x0, x1) = (bx.saturating_sub(pad), (bx + s.w + pad).min(cw));
            let (y0, y1) = (by.saturating_sub(8), (by + gh + 8).min(ch));
            let (ow, bh) = (x1 - x0, y1 - y0);
            let mut o = finals_core::ocr::Image { width: ow as u32, height: (bh * 3) as u32, bgra: vec![255; ow * bh * 3 * 4] };
            for y in y0..y1 {
                for x in x0..x1 {
                    let real = ink[y * cw + x];
                    let st = if y >= by && y < by + gh && x >= bx && x < bx + s.w { s.ink[(y - by) * s.w + x - bx] } else { 0.0 };
                    let (r, g) = ((real * 255.0) as u8, (st * 255.0) as u8);
                    for (band, c) in [(0usize, [255 - r, 255 - r, 255 - r]), (1, [255 - g, 255 - g, 255 - g]), (2, [r, g, 0])] {
                        let i = ((band * bh + y - y0) * ow + x - x0) * 4;
                        o.bgra[i] = c[2];
                        o.bgra[i + 1] = c[1];
                        o.bgra[i + 2] = c[0];
                    }
                }
            }
            o.save_bmp(&out)?;
            Ok(())
        }
        Some("fontglyphs") => {
            // hud-replay fontglyphs --font <ttf> --like <cut glyphs json> --out <json>:
            // the kill-feed letters drawn from a font instead of cut from
            // pictures, sized so a capital is as tall as in the cut set.
            // The feed's right edge and the letter gap come from the cut set.
            use ab_glyph::{Font, FontRef, PxScale, point};
            use finals_core::namematch;
            let font_bytes = std::fs::read(arg_value(&args, "--font").context("--font required")?)?;
            let font = FontRef::try_from_slice(&font_bytes).map_err(|e| anyhow::anyhow!("{e}"))?;
            let like = namematch::load_glyphs_from(std::path::Path::new(&arg_value(&args, "--like").context("--like required")?))?;
            let out = PathBuf::from(arg_value(&args, "--out").context("--out required")?);
            let gh = namematch::GLYPH_H;
            // Capital height in the cut set: the ink rows of 'B'.
            let b = like.glyphs.get(&'B').context("cut set has no B")?;
            let rows: Vec<usize> = (0..gh).filter(|&y| (0..b.w).any(|x| b.ink[y * b.w + x] >= 64)).collect();
            let cap = (rows.last().unwrap() - rows.first().unwrap() + 1) as f32;
            let h_at = |px: f32| font.outline_glyph(font.glyph_id('H').with_scale_and_position(PxScale::from(px), point(0.0, 0.0))).map(|o| o.px_bounds().height()).unwrap_or(0.0);
            let px = 100.0 * cap / h_at(100.0);
            let cap_top = -font.outline_glyph(font.glyph_id('H').with_scale_and_position(PxScale::from(px), point(0.0, 0.0))).unwrap().px_bounds().min.y;
            let mut glyphs = std::collections::BTreeMap::new();
            for c in ('a'..='z').chain('A'..='Z').chain('0'..='9').chain(['_']) {
                let Some(o) = font.outline_glyph(font.glyph_id(c).with_scale_and_position(PxScale::from(px), point(0.0, cap_top))) else {
                    continue;
                };
                let bb = o.px_bounds();
                let (bw, top) = (bb.width().ceil() as usize + 1, bb.min.y.floor() as isize);
                let mut ink = vec![0f32; bw * gh];
                o.draw(|x, y, v| {
                    let r = top + y as isize;
                    if (0..gh as isize).contains(&r) && (x as usize) < bw {
                        ink[r as usize * bw + x as usize] = v;
                    }
                });
                // Trimmed like the cut letters: columns with ink at 0.25.
                let on: Vec<usize> = (0..bw).filter(|&x| (0..gh).any(|y| ink[y * bw + x] >= 0.25)).collect();
                let (Some(&x0), Some(&x1)) = (on.first(), on.last()) else {
                    continue;
                };
                let w = x1 - x0 + 1;
                let data = (0..gh).flat_map(|y| (x0..=x1).map(move |x| (y, x))).map(|(y, x)| (ink[y * bw + x] * 255.0).round() as u8).collect();
                glyphs.insert(c, namematch::Glyph { w, adv: 0, ink: data });
            }
            println!("{} letters at {px:.1} px (capital {cap} px tall)", glyphs.len());
            let g = namematch::Glyphs { glyphs, victim_right: like.victim_right, gap: like.gap };
            std::fs::write(&out, serde_json::to_string(&g)?)?;
            Ok(())
        }
        Some("feedtest") => {
            // hud-replay feedtest <answers.tsv> [--method plain|ink|app] [--save dir]:
            // read each answered kill-feed picture and score the rows
            // against the answers (see accuracy.rs). Picture paths are
            // relative to the answers file. plain / ink are the after-game
            // read's two ways on their own; app is the read as it runs
            // (the two in turn).
            use finals_core::accuracy;
            let path = PathBuf::from(args.get(2).context("answers file required")?);
            let base = path.parent().map(PathBuf::from).unwrap_or_default();
            let method = arg_value(&args, "--method").unwrap_or_else(|| "app".into());
            let save = arg_value(&args, "--save").map(PathBuf::from);
            let prof = load_profile(&args)?;
            let ocr = make_ocr(&args)?;
            let regions = finals_core::ocr::region_order(&prof);
            let (_, def) = regions.iter().find(|(n, _)| n == "killfeed").context("no killfeed region")?;
            // --folder NAME: only pictures whose path holds NAME.
            let only = arg_value(&args, "--folder");
            let pics: Vec<_> = accuracy::load_answers(&path)?.into_iter().filter(|(p, _)| only.as_ref().is_none_or(|o| p.contains(o.as_str()))).collect();
            // --method match: names matched against the roster, with the
            // glyph file given by --glyphs (default: the app's).
            let glyphs = match arg_value(&args, "--glyphs") {
                Some(p) => finals_core::namematch::load_glyphs_from(std::path::Path::new(&p))?,
                None => finals_core::namematch::load_glyphs(),
            };
            // --min X: the cutoff for a good fit (default: the app's).
            let min = arg_value(&args, "--min").and_then(|v| v.parse::<f32>().ok()).unwrap_or(finals_core::namematch::MIN_SCORE);
            // --pick ctc: each side's name is the roster player its letter
            // likelihoods hold (`ctc::pick`) when one fits (at most
            // --ctc-cost nats per letter, --ctc-margin less than the next
            // best); else the plain read stays.
            let ctc = arg_value(&args, "--pick").as_deref() == Some("ctc");
            let ctc_cost = arg_value(&args, "--ctc-cost").and_then(|v| v.parse::<f32>().ok()).unwrap_or(2.0);
            let ctc_margin = arg_value(&args, "--ctc-margin").and_then(|v| v.parse::<f32>().ok()).unwrap_or(3.0);
            let rows_of = |lines: &[finals_core::types::OcrLine], roster: &[String]| -> Vec<(String, Option<accuracy::Action>, String)> {
                if !ctc {
                    return finals_core::detector::killfeed_rows(lines).into_iter().map(|(k, v)| (k, None, v)).collect();
                }
                let name = |(n, l): (String, Option<finals_core::types::Letters>)| -> String {
                    let Some((i, c, m)) = l.as_ref().and_then(|l| finals_core::ctc::pick(l, roster)) else { return n };
                    let len = n.chars().filter(|c| c.is_alphanumeric()).count().max(1) as f32;
                    if c <= ctc_cost * len && m >= ctc_margin { roster[i].clone() } else { n }
                };
                finals_core::detector::killfeed_rows_letters(lines).into_iter().map(|(k, v)| (name(k), None, name(v))).collect()
            };
            let matched = |crop: &finals_core::ocr::Image, roster: &[String]| -> Vec<(String, Option<accuracy::Action>, String)> {
                finals_core::namematch::match_rows_at(crop, &glyphs, roster, min).into_iter().map(|r| (r.killer.unwrap_or_default(), None, r.victim)).collect()
            };
            // One roster per game: the pictures of one folder.
            let folder = |p: &str| std::path::Path::new(p).parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
            let mut total = accuracy::Score::default();
            // Player rows only: team names are not in the roster.
            let mut players = accuracy::Score::default();
            let t = Instant::now();
            for (pic, answers) in &pics {
                let game: Vec<accuracy::Answer> = pics.iter().filter(|(p, _)| folder(p) == folder(pic)).flat_map(|(_, a)| a.clone()).collect();
                let roster = accuracy::roster(&game);
                let src = finals_core::ocr::Image::load(&base.join(pic))?;
                let (w, h) = (1920usize, 1080usize);
                let mut px = vec![0u8; w * h * 4];
                finals_core::feedpics::paste(&mut px, w, h, &src.bgra, src.width as usize, src.height as usize, finals_core::feedpics::KILLFEED_BOX);
                let raw = std::sync::Arc::new(finals_core::ocr::Image { width: w as u32, height: h as u32, bgra: px });
                let img = finals_core::ocr::prepare(&raw, &finals_core::layout::current());
                let crop = finals_core::ocr::hud_crop(&img, def.rect, def.scale, finals_core::ocr::hud_anchor("killfeed"));
                if let Some(dir) = &save {
                    let stem = std::path::Path::new(pic).file_stem().unwrap().to_string_lossy().to_string();
                    let _ = crop.save_bmp(&dir.join(format!("{stem}.bmp")));
                    let _ = finals_core::ocr::killfeed_reader_image(&crop).save_bmp(&dir.join(format!("{stem}_ink.bmp")));
                }
                let lines = match method.as_str() {
                    "match" => Vec::new(),
                    // raw: the crop to the reader, none of our steps.
                    "raw" => ocr.recognize(&crop, def.rect, def.scale, img.width, img.height)?,
                    "plain" => {
                        let mut l = ocr.recognize(&crop, def.rect, def.scale, img.width, img.height)?;
                        finals_core::ocr::fill_missing_names(&ocr, &img, def.rect, def.scale, &mut l);
                        l
                    }
                    "ink" => {
                        let mut l = finals_core::ocr::recognize_killfeed_ink(&ocr, &img, def.rect, def.scale)?;
                        finals_core::ocr::fill_missing_names(&ocr, &img, def.rect, def.scale, &mut l);
                        l
                    }
                    _ => finals_core::ocr::recognize_region(&ocr, &prof, "killfeed", def, &img)?,
                };
                let read: Vec<(String, Option<accuracy::Action>, String)> =
                    if method == "match" { matched(&crop, &roster) } else { rows_of(&lines, &roster) };
                let refs: Vec<&accuracy::Answer> = answers.iter().collect();
                let prefs: Vec<&accuracy::Answer> = answers.iter().filter(|a| a.action != accuracy::Action::TeamWipe).collect();
                players.add(accuracy::score_picture(&prefs, &read, &roster));
                let s = accuracy::score_picture(&refs, &read, &roster);
                if !s.misses.is_empty() || s.extra > 0 {
                    println!("{pic} | missed {:?} | read {:?}", s.misses, read.iter().map(|(k, _, v)| format!("{k} > {v}")).collect::<Vec<_>>());
                }
                total.add(s);
            }
            let ms = t.elapsed().as_secs_f32() * 1000.0 / pics.len().max(1) as f32;
            println!(
                "{method}: rows right {} of {} (obstructed {} of {}), extra {}, {} pictures, {ms:.0} ms/picture",
                total.right,
                total.total,
                total.obstructed_right,
                total.obstructed_total,
                total.extra,
                pics.len()
            );
            println!("player rows: {} of {}, rows read that are no answer (wrong or made up): {}", players.right, players.total, players.extra);
            // --window MS: per row instead of per picture. Each answered row
            // (one per kill, however many pictures were answered for it) is
            // right if it is read right in any picture of its game within
            // MS of an answered one: the timeline needs one clear read.
            if let Some(win) = arg_value(&args, "--window").and_then(|v| v.parse::<i64>().ok()) {
                let t_of = |p: &std::path::Path| p.file_stem().and_then(|s| s.to_str()).and_then(|s| s.split('_').next()).and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
                let read_rows = |p: &std::path::Path, roster: &[String]| -> Result<Vec<(String, Option<accuracy::Action>, String)>> {
                    let src = finals_core::ocr::Image::load(p)?;
                    let (w, h) = (1920usize, 1080usize);
                    let mut px = vec![0u8; w * h * 4];
                    finals_core::feedpics::paste(&mut px, w, h, &src.bgra, src.width as usize, src.height as usize, finals_core::feedpics::KILLFEED_BOX);
                    let img = finals_core::ocr::prepare(&std::sync::Arc::new(finals_core::ocr::Image { width: w as u32, height: h as u32, bgra: px }), &finals_core::layout::current());
                    if method == "match" {
                        return Ok(matched(&finals_core::ocr::hud_crop(&img, def.rect, def.scale, finals_core::ocr::hud_anchor("killfeed")), roster));
                    }
                    let crop = finals_core::ocr::hud_crop(&img, def.rect, def.scale, finals_core::ocr::hud_anchor("killfeed"));
                    let mut l = match method.as_str() {
                        "raw" | "plain" => ocr.recognize(&crop, def.rect, def.scale, img.width, img.height)?,
                        _ => finals_core::ocr::recognize_killfeed_ink(&ocr, &img, def.rect, def.scale)?,
                    };
                    if method != "raw" {
                        finals_core::ocr::fill_missing_names(&ocr, &img, def.rect, def.scale, &mut l);
                    }
                    Ok(rows_of(&l, roster))
                };
                // One entry per kill: the same row answered in pictures less
                // than 10 s apart is one row.
                let mut rows: Vec<(String, i64, i64, accuracy::Answer)> = Vec::new();
                for (pic, answers) in &pics {
                    let t0 = t_of(std::path::Path::new(pic));
                    for a in answers {
                        match rows.iter_mut().find(|(f, _, last, b)| *f == folder(pic) && b.killer == a.killer && b.victim == a.victim && b.action == a.action && t0 - *last < 10_000) {
                            Some(r) => {
                                r.2 = t0;
                                r.3.obstructed &= a.obstructed;
                            }
                            None => rows.push((folder(pic), t0, t0, a.clone())),
                        }
                    }
                }
                let mut cache: std::collections::HashMap<PathBuf, Vec<(String, Option<accuracy::Action>, String)>> = std::collections::HashMap::new();
                let (mut right, mut total, mut oright, mut ototal) = (0, 0, 0, 0);
                for (f, first, last, a) in &rows {
                    let game: Vec<accuracy::Answer> = pics.iter().filter(|(p, _)| folder(p) == *f).flat_map(|(_, x)| x.clone()).collect();
                    let roster = accuracy::roster(&game);
                    let mut near: Vec<PathBuf> = std::fs::read_dir(base.join(f))?
                        .filter_map(|e| e.ok())
                        .map(|e| e.path())
                        .filter(|p| p.to_string_lossy().ends_with("_k.jpg") && t_of(p) >= first - win && t_of(p) <= last + win)
                        .collect();
                    near.sort();
                    let mut hit = false;
                    for p in &near {
                        if !cache.contains_key(p) {
                            cache.insert(p.clone(), read_rows(p, &roster)?);
                        }
                        let mut plain = a.clone();
                        plain.obstructed = false;
                        hit |= accuracy::score_picture(&[&plain], &cache[p], &roster).right > 0;
                    }
                    let (r, n) = if a.obstructed { (&mut oright, &mut ototal) } else { (&mut right, &mut total) };
                    *n += 1;
                    if hit {
                        *r += 1;
                    } else {
                        println!("row never read: {} > {} ({f}, {} pictures within {win} ms)", a.killer, a.victim, near.len());
                    }
                }
                println!("per row: {right} of {total} read right at least once (hard to see: {oright} of {ototal}), {} pictures read", cache.len());
            }
            Ok(())
        }
        Some("pics") => {
            // hud-replay pics <picture>... [--player NAME]: the kill-feed and
            // pop-up pictures ("<t>_k.jpg" / "<t>_c.jpg") read as the
            // after-game read reads them: each region's lines (word, colour)
            // and what the detector makes of them, in order.
            let prof = load_profile(&args)?;
            let ocr = make_ocr(&args)?;
            let mut det = finals_core::detector::Detector::new(prof.clone(), &arg_value(&args, "--player").unwrap_or_default());
            let regions = finals_core::ocr::region_order(&prof);
            for p in args[2..].iter().take_while(|a| !a.starts_with("--")).map(PathBuf::from) {
                let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string();
                let Some((t0, kind)) = stem.split_once('_') else {
                    continue;
                };
                let t0: i64 = t0.parse().unwrap_or(0);
                let (region, b) = if kind == "k" { ("killfeed", finals_core::feedpics::KILLFEED_BOX) } else { ("center", finals_core::feedpics::POPUP_BOX) };
                let pic = finals_core::ocr::Image::load(&p)?;
                let (w, h) = (1920usize, 1080usize);
                let mut px = vec![0u8; w * h * 4];
                finals_core::feedpics::paste(&mut px, w, h, &pic.bgra, pic.width as usize, pic.height as usize, b);
                let raw = std::sync::Arc::new(finals_core::ocr::Image { width: w as u32, height: h as u32, bgra: px });
                let img = finals_core::ocr::prepare(&raw, &finals_core::layout::current());
                let Some((name, def)) = regions.iter().find(|(n, _)| n == region) else {
                    continue;
                };
                let lines = finals_core::ocr::recognize_region(&ocr, &prof, name, def, &img)?;
                println!("{stem}");
                for l in &lines {
                    println!(
                        "   {}",
                        l.words.iter().map(|w| format!("{}@{:.3},{:.3}{}", w.text, w.x, w.y, w.rgb.map(|c| format!("[{},{},{}]", c[0], c[1], c[2])).unwrap_or_default())).collect::<Vec<_>>().join(" ")
                    );
                }
                for s in det.feed(&finals_core::types::Observation { video: false, t_ms: t0, region: name.clone(), lines }) {
                    println!("   => {}", serde_json::to_string(&s)?);
                }
            }
            for s in det.flush(i64::MAX) {
                println!("   => {}", serde_json::to_string(&s)?);
            }
            Ok(())
        }
        Some("feedcache") => {
            // hud-replay feedcache <reads.jsonl> <feed dir> <out.jsonl>: a saved
            // read pass (FR_READ_CACHE) with its sharp kill-feed pictures read
            // again by this build, the rest as it was: a change to the
            // kill-feed read tried on whole games in minutes.
            let [from, dir, to] = [2, 3, 4].map(|i| args.get(i).map(PathBuf::from));
            let (from, dir, to) = (from.context("reads.jsonl")?, dir.context("feed dir")?, to.context("out.jsonl")?);
            let prof = load_profile(&args)?;
            let ocr = make_ocr(&args)?;
            let regions = finals_core::ocr::region_order(&prof);
            let (name, def) = regions.iter().find(|(n, _)| n == "killfeed").context("killfeed region")?;
            let (w, h) = (1920usize, 1080usize);
            let (mut again, t0) = (0, Instant::now());
            let mut out = String::new();
            for l in std::fs::read_to_string(&from)?.lines().filter(|l| !l.is_empty()) {
                let mut v: serde_json::Value = serde_json::from_str(l)?;
                let p = dir.join(format!("{}_k.jpg", v["t"]));
                if v["r"] == "killfeed" && v["v"] != true && p.exists() {
                    let pic = Image::load(&p)?;
                    let mut px = vec![0u8; w * h * 4];
                    finals_core::feedpics::paste(&mut px, w, h, &pic.bgra, pic.width as usize, pic.height as usize, finals_core::feedpics::KILLFEED_BOX);
                    let raw = Arc::new(Image { width: w as u32, height: h as u32, bgra: px });
                    let img = finals_core::ocr::prepare(&raw, &finals_core::layout::current());
                    v["l"] = serde_json::to_value(finals_core::ocr::recognize_region(&ocr, &prof, name, def, &img)?)?;
                    again += 1;
                }
                out.push_str(&serde_json::to_string(&v)?);
                out.push('\n');
            }
            std::fs::write(&to, out)?;
            println!("{}: {again} kill-feed pictures read again in {:.1} s", from.display(), t0.elapsed().as_secs_f32());
            Ok(())
        }
        Some("logocache") => {
            // hud-replay logocache <root> <session_id> <reads.jsonl> <out.jsonl>:
            // a saved read pass (FR_READ_CACHE) with the colours of the money
            // list's logos (and the cash they stand by, read again where it
            // was missed) added from the footage, the rest as it was.
            let [root, id, from, to] = [2, 3, 4, 5].map(|i| args.get(i));
            let (root, id, from, to) = (root.context("root")?, id.context("id")?, from.context("reads.jsonl")?, to.context("out.jsonl")?);
            let store = finals_core::store::Store::new(std::path::Path::new(root))?;
            let s = store.load_session(id)?;
            let ocr = make_ocr(&args)?;
            let mut took = Duration::ZERO;
            let mut reads: Vec<serde_json::Value> = std::fs::read_to_string(from)?.lines().filter(|l| !l.is_empty()).map(serde_json::from_str).collect::<Result<_, _>>()?;
            let (mut n, t0) = (0, Instant::now());
            for c in &s.chunks {
                let mine: Vec<usize> = (0..reads.len()).filter(|&i| reads[i]["r"] == "full" && reads[i]["t"].as_i64().is_some_and(|t| c.start_ms <= t && t < c.end_ms)).collect();
                let at: Vec<i64> = mine.iter().filter_map(|&i| reads[i]["t"].as_i64()).map(|t| t - c.start_ms).collect();
                finals_core::align::each_still_at(&s, &store.chunk_path(&c.file), &at, |k, f| {
                    let raw = Arc::new(Image { width: f.w as u32, height: f.h as u32, bgra: f.bgra });
                    let img = finals_core::ocr::prepare(&raw, &s.hud_layout());
                    let Ok(mut lines) = serde_json::from_value::<Vec<finals_core::types::OcrLine>>(reads[mine[k]]["l"].clone()) else { return };
                    let t1 = Instant::now();
                    let Ok(more) = finals_core::objectives::read_list(&ocr, &img, &lines) else { return };
                    took += t1.elapsed();
                    n += more.len();
                    lines.extend(more);
                    if let Ok(l) = serde_json::to_value(lines) {
                        reads[mine[k]]["l"] = l;
                    }
                })?;
            }
            std::fs::write(to, reads.iter().map(|r| r.to_string() + "\n").collect::<String>())?;
            println!("{id}: {n} lines more in {:.1} s ({:.1} s of it reading)", t0.elapsed().as_secs_f32(), took.as_secs_f32());
            Ok(())
        }
        Some("feedrows") => {
            // hud-replay feedrows <reads.jsonl> [--player NAME]: the kill-feed
            // lines the detector makes of a saved read pass, one JSON line
            // each. No footage, boards or pop-ups: a game in under a second
            // (FR_FEED_DEBUG shows every picture and how the lines moved).
            let prof = load_profile(&args)?;
            let mut det = Detector::new(prof, &arg_value(&args, "--player").unwrap_or_default());
            let mut reads: Vec<finals_core::types::Observation> = Vec::new();
            for l in std::fs::read_to_string(args.get(2).context("reads.jsonl")?)?.lines().filter(|l| !l.is_empty()) {
                let v: serde_json::Value = serde_json::from_str(l)?;
                if v["r"] == "killfeed" {
                    reads.push(finals_core::types::Observation { video: v["v"] == true, t_ms: v["t"].as_i64().context("t")?, region: "killfeed".into(), lines: serde_json::from_value(v["l"].clone())? });
                }
            }
            let mut out = Vec::new();
            for o in reads {
                out.extend(det.feed(&o));
            }
            out.extend(det.flush(i64::MAX));
            for s in out {
                if let finals_core::types::Signal::Kill { t, killer, victim, seen, icon, reads, .. } = s {
                    println!("{}", serde_json::json!({ "t": t, "k": killer, "v": victim, "n": seen, "icon": icon, "reads": reads }));
                }
            }
            Ok(())
        }
        Some("moneyrows") => {
            // hud-replay moneyrows <reads.jsonl> [from ms] [to ms]: the money
            // list's rows in every picture of a saved read pass, one line each:
            // the time, then team, cash and the cashout running of each row.
            let ms = |i: usize, or: i64| args.get(i).and_then(|a| a.parse().ok()).unwrap_or(or);
            let (from, to) = (ms(3, 0), ms(4, i64::MAX));
            for l in std::fs::read_to_string(args.get(2).context("reads.jsonl")?)?.lines().filter(|l| !l.is_empty()) {
                let v: serde_json::Value = serde_json::from_str(l)?;
                let t = v["t"].as_i64().context("t")?;
                if v["r"] == "full" && (from..=to).contains(&t) {
                    let rows = finals_core::objectives::money_rows(&serde_json::from_value::<Vec<finals_core::types::OcrLine>>(v["l"].clone())?);
                    let row = |r: &finals_core::objectives::MoneyRow| format!("{}:{} {}{}", r.3, r.2.as_deref().unwrap_or("?"), r.0.map_or("?".into(), |c| c.to_string()), r.1.map(|c| format!("+{c}")).unwrap_or_default());
                    println!("{t} {}", rows.iter().map(row).collect::<Vec<_>>().join(" | "));
                }
            }
            Ok(())
        }
        Some("feedgrade") => {
            // hud-replay feedgrade <feed dir> <from ms> <to ms> [--player NAME]:
            // every kill-feed picture ("<t>_k.jpg") in the span read as the
            // after-game read reads it, one JSON line per row read: the names,
            // their colours, and how clear the picture is there, for scoring
            // the reading on clear pictures first (2026-12-08). Per side: sat
            // and val of the name's colour as read (a faded or blended name
            // reads grey), ink (share of the name's box in that colour) and
            // contrast (that colour against the rest of the box, 0-441). Per
            // row: stripes (change from one pixel row to the next against
            // over two rows; above 1, the picture is striped).
            let dir = PathBuf::from(args.get(2).context("feed dir")?);
            let from: i64 = args.get(3).and_then(|v| v.parse().ok()).context("from ms")?;
            let to: i64 = args.get(4).and_then(|v| v.parse().ok()).context("to ms")?;
            let prof = load_profile(&args)?;
            let ocr = make_ocr(&args)?;
            let det = Detector::new(prof.clone(), &arg_value(&args, "--player").unwrap_or_default());
            let regions = finals_core::ocr::region_order(&prof);
            let (name, def) = regions.iter().find(|(n, _)| n == "killfeed").context("killfeed region")?;
            let mut pics: Vec<(i64, PathBuf)> = std::fs::read_dir(&dir)?
                .filter_map(|e| e.ok())
                .filter_map(|e| {
                    let p = e.path();
                    let t: i64 = p.file_stem()?.to_str()?.strip_suffix("_k")?.parse().ok()?;
                    (t >= from && t <= to).then_some((t, p))
                })
                .collect();
            pics.sort();
            let (w, h) = (1920usize, 1080usize);
            for (t, p) in pics {
                let pic = Image::load(&p)?;
                let mut px = vec![0u8; w * h * 4];
                finals_core::feedpics::paste(&mut px, w, h, &pic.bgra, pic.width as usize, pic.height as usize, finals_core::feedpics::KILLFEED_BOX);
                let raw = Arc::new(Image { width: w as u32, height: h as u32, bgra: px });
                let img = finals_core::ocr::prepare(&raw, &finals_core::layout::current());
                let lines = finals_core::ocr::recognize_region(&ocr, &prof, name, def, &img)?;
                let file = p.file_name().and_then(|f| f.to_str()).unwrap_or_default().to_string();
                for (r, left, right) in det.feed_rows(t, &lines) {
                    let left: Vec<&finals_core::types::OcrWord> = left.iter().collect();
                    let right: Vec<&finals_core::types::OcrWord> = right.iter().collect();
                    let all: Vec<&finals_core::types::OcrWord> = left.iter().chain(right.iter()).copied().collect();
                    let side = |ws: Vec<&finals_core::types::OcrWord>, rgb: Option<[u8; 3]>| {
                        let ws = named(&ws);
                        match (rgb, boxed(&ws)) {
                            (Some(c), Some(b)) => {
                                let (_, s, v) = finals_core::text::hsv(c);
                                let (ink, contrast) = grade_box(&raw, b, c);
                                serde_json::json!({ "sat": s, "val": v, "ink": ink, "contrast": contrast })
                            }
                            _ => serde_json::Value::Null,
                        }
                    };
                    let stripes = boxed(&named(&all)).map(|b| stripes_in(&raw, b));
                    println!(
                        "{}",
                        serde_json::json!({
                            "pic": file, "t": t, "cy": r.cy, "killer": r.killer, "victim": r.victim,
                            "krgb": r.killer_rgb, "vrgb": r.victim_rgb,
                            "k": side(left, r.killer_rgb), "v": side(right, r.victim_rgb), "stripes": stripes,
                        })
                    );
                }
            }
            Ok(())
        }
        Some("popuptest") => {
            // hud-replay popuptest <answers.tsv> [--player NAME]: read each
            // answered pop-up picture on its own, as the after-game read
            // reads it, and score it. Answer lines: picture (relative to the
            // answers file), kind (elim / assist / revive / teamwipe, or -
            // for no event pop-up), name, and "obstructed" when hard to see.
            // A team wipe bonus is no event of its own. Kind right: the
            // events read are exactly the answer's kind. Name right: a
            // header read for that kind names it (case ignored).
            use finals_core::types::Signal;
            let path = PathBuf::from(args.get(2).context("answers file required")?);
            let base = path.parent().map(PathBuf::from).unwrap_or_default();
            let prof = load_profile(&args)?;
            let ocr = make_ocr(&args)?;
            let player = arg_value(&args, "--player").unwrap_or_default();
            let regions = finals_core::ocr::region_order(&prof);
            let (_, def) = regions.iter().find(|(n, _)| n == "center").context("no center region")?;
            // --method plain: the centre crop read as it is, no colour layers.
            let plain = arg_value(&args, "--method").as_deref() == Some("plain");
            let read_center = |ocr: &Ocr, img: &finals_core::ocr::Image| -> Result<Vec<finals_core::types::OcrLine>> {
                if plain {
                    let crop = finals_core::ocr::hud_crop(img, def.rect, def.scale, finals_core::ocr::hud_anchor("center"));
                    ocr.recognize(&crop, def.rect, def.scale, img.width, img.height)
                } else {
                    finals_core::ocr::recognize_region(ocr, &prof, "center", def, img)
                }
            };
            let text = std::fs::read_to_string(&path)?;
            let norm = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_uppercase();
            let (mut n, mut kind_ok, mut named, mut name_ok, mut obs, mut obs_ok) = (0, 0, 0, 0, 0, 0);
            let t = Instant::now();
            for line in text.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()) {
                let f: Vec<&str> = line.split('\t').collect();
                let (pic, kind, name) = (f[0], f.get(1).copied().unwrap_or("-"), f.get(2).copied().unwrap_or(""));
                let obstructed = f.get(3) == Some(&"obstructed");
                let want = if kind == "teamwipe" { "-" } else { kind };
                let src = finals_core::ocr::Image::load(&base.join(pic))?;
                let (w, h) = (1920usize, 1080usize);
                let mut px = vec![0u8; w * h * 4];
                finals_core::feedpics::paste(&mut px, w, h, &src.bgra, src.width as usize, src.height as usize, finals_core::feedpics::POPUP_BOX);
                let img = finals_core::ocr::prepare(&std::sync::Arc::new(finals_core::ocr::Image { width: w as u32, height: h as u32, bgra: px }), &finals_core::layout::current());
                // --save DIR: the picture the reader is handed, as a BMP.
                if let Some(dir) = arg_value(&args, "--save") {
                    let stem = std::path::Path::new(pic).file_stem().unwrap().to_string_lossy().to_string();
                    let _ = finals_core::ocr::hud_crop(&img, def.rect, def.scale, finals_core::ocr::hud_anchor("center")).save_bmp(&PathBuf::from(&dir).join(format!("{stem}.bmp")));
                    let band = finals_core::ocr::popup_band(&img, def.scale);
                    for (layer, n) in finals_core::ocr::popup_layer_images(&band).iter().zip(["white", "yellow", "team"]) {
                        let _ = layer.save_bmp(&PathBuf::from(&dir).join(format!("{stem}_{n}.bmp")));
                    }                }
                let lines = read_center(&ocr, &img)?;
                let mut det = finals_core::detector::Detector::new(prof.clone(), &player);
                let t0 = 1_000_000;
                let mut sigs = det.feed(&finals_core::types::Observation { video: false, t_ms: t0, region: "center".into(), lines: lines.clone() });
                sigs.extend(det.flush(i64::MAX));
                let mut kinds: Vec<&str> = Vec::new();
                let mut names: Vec<(String, String)> = Vec::new();
                for s in &sigs {
                    match s {
                        Signal::Elim { victim, .. } => {
                            kinds.push("elim");
                            if let Some(v) = victim {
                                names.push(("elim".into(), v.clone()));
                            }
                        }
                        Signal::Assist { .. } => kinds.push("assist"),
                        Signal::Revive { .. } => kinds.push("revive"),
                        Signal::PopupHead { kind, name, .. } => names.push((kind.clone(), name.clone())),
                        _ => {}
                    }
                }
                kinds.sort();
                kinds.dedup();
                let k_ok = if want == "-" { kinds.is_empty() } else { kinds == [want] };
                let has_name = want != "-" && !name.is_empty();
                let n_ok = has_name && names.iter().any(|(k, v)| k == want && norm(v) == norm(name));
                n += 1;
                kind_ok += k_ok as i32;
                named += has_name as i32;
                name_ok += n_ok as i32;
                if obstructed {
                    obs += 1;
                    obs_ok += (k_ok && (!has_name || n_ok)) as i32;
                }
                if !k_ok || (has_name && !n_ok) {
                    let shown: Vec<String> = lines.iter().map(|l| l.text.clone()).collect();
                    println!(
                        "{pic} | want {kind} {name}{} | read {:?} names {:?} | lines {:?}",
                        if obstructed { " (obstructed)" } else { "" },
                        kinds,
                        names.iter().map(|(k, v)| format!("{k}:{v}")).collect::<Vec<_>>(),
                        shown
                    );
                }
            }
            let ms = t.elapsed().as_secs_f32() * 1000.0 / n.max(1) as f32;
            println!("pop-ups: kind right {kind_ok} of {n}, name right {name_ok} of {named} (obstructed fully right {obs_ok} of {obs}), {ms:.0} ms/picture");
            // --window MS: names as the app settles them. Each header read
            // (of the answer's kind) is matched to the game's TAB roster (the
            // saved report's lobby), most votes win (`pairing::head_name`);
            // right if the winner is the roster player the answer names.
            // Reads from the answered picture alone, then from every pop-up
            // picture within MS of it.
            if let Some(win) = arg_value(&args, "--window").and_then(|v| v.parse::<i64>().ok()) {
                let t_of = |p: &std::path::Path| p.file_stem().and_then(|s| s.to_str()).and_then(|s| s.split('_').next()).and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
                // --pick ctc: a read with letter likelihoods (PaddleOCR) names the
                // roster player whose name they hold (`ctc::pick`), if it fits:
                // at most --ctc-cost nats per letter and --ctc-margin less than
                // the next best; else no one. Reads without them by spelling.
                let ctc = arg_value(&args, "--pick").as_deref() == Some("ctc");
                let ctc_cost = arg_value(&args, "--ctc-cost").and_then(|v| v.parse::<f32>().ok()).unwrap_or(2.0);
                let ctc_margin = arg_value(&args, "--ctc-margin").and_then(|v| v.parse::<f32>().ok()).unwrap_or(3.0);
                type Head = (String, String, Option<std::sync::Arc<finals_core::types::Letters>>);
                let mut cache: std::collections::HashMap<PathBuf, Vec<Head>> = std::collections::HashMap::new();
                let mut heads = |p: &std::path::Path| -> Result<Vec<Head>> {
                    if let Some(h) = cache.get(p) {
                        return Ok(h.clone());
                    }
                    let src = finals_core::ocr::Image::load(p)?;
                    let (w, h) = (1920usize, 1080usize);
                    let mut px = vec![0u8; w * h * 4];
                    finals_core::feedpics::paste(&mut px, w, h, &src.bgra, src.width as usize, src.height as usize, finals_core::feedpics::POPUP_BOX);
                    let img = finals_core::ocr::prepare(&std::sync::Arc::new(finals_core::ocr::Image { width: w as u32, height: h as u32, bgra: px }), &finals_core::layout::current());
                    let lines = read_center(&ocr, &img)?;
                    let mut det = finals_core::detector::Detector::new(prof.clone(), &player);
                    let mut sigs = det.feed(&finals_core::types::Observation { video: false, t_ms: 1_000_000, region: "center".into(), lines });
                    sigs.extend(det.flush(i64::MAX));
                    let out: Vec<Head> = sigs.into_iter().filter_map(|s| if let Signal::PopupHead { kind, name, letters, .. } = s { Some((kind, name, letters)) } else { None }).collect();
                    cache.insert(p.to_path_buf(), out.clone());
                    Ok(out)
                };
                let (mut total, mut one, mut many) = (0, 0, 0);
                for line in text.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()) {
                    let f: Vec<&str> = line.split('\t').collect();
                    let (pic, kind, name) = (f[0], f.get(1).copied().unwrap_or("-"), f.get(2).copied().unwrap_or(""));
                    if name.is_empty() || !["elim", "assist", "revive"].contains(&kind) {
                        continue;
                    }
                    let p = base.join(pic);
                    let dir = p.parent().map(PathBuf::from).unwrap_or_default();
                    let t0 = t_of(&p);
                    // The game's roster: the saved report the picture falls in.
                    let mut roster: Vec<String> = Vec::new();
                    for e in std::fs::read_dir(dir.join("../sessions"))?.flatten() {
                        let Ok(s) = serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(e.path())?) else { continue };
                        let (a, b) = (s["started_ms"].as_i64().unwrap_or(0), s["ended_ms"].as_i64().unwrap_or(0));
                        if a <= t0 && t0 <= b {
                            for m in s["matches"].as_array().into_iter().flatten() {
                                for pl in m["lobby"]["players"].as_array().into_iter().flatten() {
                                    // As the fixed board reader gives it: reports
                                    // read before it keep the "#1234" tag.
                                    if let Some(n) = pl["name"].as_str().map(finals_core::text::cut_board_tag).filter(|n| !roster.iter().any(|r| finals_core::text::name_similarity(r, n) >= 0.8)) {
                                        roster.push(n);
                                    }
                                }
                            }
                            break;
                        }
                    }
                    let resolve = |r: &str| -> Option<usize> {
                        roster.iter().enumerate().map(|(i, n)| (i, finals_core::text::name_similarity(n, r))).filter(|(_, s)| *s >= 0.55).max_by(|a, b| a.1.partial_cmp(&b.1).unwrap()).map(|(i, _)| i)
                    };
                    let Some(truth) = resolve(name) else {
                        println!("{pic} | {name}: not on the roster {roster:?}");
                        continue;
                    };
                    total += 1;
                    // Each read as the roster player it names ("" for none),
                    // with what it read: the name or the ctc pick's numbers.
                    let reads = |hs: &[Head]| -> Vec<(String, String)> {
                        hs.iter()
                            .filter(|(k, _, _)| k == kind)
                            .map(|(_, n, l)| match (ctc, l) {
                                (true, Some(l)) => match finals_core::ctc::pick(l, &roster) {
                                    Some((i, c, m)) => {
                                        let len = n.chars().filter(|c| c.is_alphanumeric()).count().max(1) as f32;
                                        let ok = c <= ctc_cost * len && m >= ctc_margin;
                                        (if ok { i.to_string() } else { String::new() }, format!("{n}={}:{c:.1}/{m:.1}{}", roster[i], if ok { "" } else { "(no)" }))
                                    }
                                    None => (String::new(), n.clone()),
                                },
                                _ => (resolve(n).map(|i| i.to_string()).unwrap_or_default(), n.clone()),
                            })
                            .collect()
                    };
                    let by_index = |r: &str| r.parse::<usize>().ok();
                    let single = reads(&heads(&p)?);
                    let ok1 = finals_core::pairing::head_name(&single.iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), by_index) == Some(truth);
                    let mut near: Vec<PathBuf> = std::fs::read_dir(&dir)?.flatten().map(|e| e.path()).filter(|q| q.to_string_lossy().ends_with("_c.jpg") && (t_of(q) - t0).abs() <= win).collect();
                    near.sort();
                    // Every read with its picture's time.
                    let mut timed: Vec<(i64, (String, String))> = Vec::new();
                    for q in &near {
                        let t = t_of(q);
                        timed.extend(reads(&heads(q)?).into_iter().map(|r| (t, r)));
                    }
                    // Grouped by pop-up as the app does (`pairing::head_groups`),
                    // only the answered picture's pop-up votes: its group, or the
                    // nearest in time if its own picture read none. --no-group:
                    // all pictures within the window vote, as before.
                    let voters: Vec<&(i64, (String, String))> = if args.iter().any(|a| a == "--no-group") {
                        timed.iter().collect()
                    } else {
                        let rs: Vec<(i64, &str)> = timed.iter().map(|(t, r)| (*t, r.0.as_str())).collect();
                        let groups = finals_core::pairing::head_groups(&rs, by_index);
                        let dist = |g: &Vec<usize>| g.iter().map(|&i| (rs[i].0 - t0).abs()).min().unwrap_or(i64::MAX);
                        groups.iter().min_by_key(|g| dist(g)).map(|g| g.iter().map(|&i| &timed[i]).collect()).unwrap_or_default()
                    };
                    let won = finals_core::pairing::head_name(&voters.iter().map(|s| s.1 .0.as_str()).collect::<Vec<_>>(), by_index);
                    let all: Vec<&String> = voters.iter().map(|s| &s.1 .1).collect();
                    let okn = won == Some(truth);
                    one += ok1 as i32;
                    many += okn as i32;
                    if !okn {
                        println!("{pic} | {kind} {name} | {} pictures, reads {all:?} -> {:?} | roster {roster:?}", near.len(), won.map(|i| roster[i].clone()));
                    }
                }
                println!("names with the roster: one picture {one} of {total}, pictures within {win} ms {many} of {total}, {} pictures read", cache.len());
            }
            Ok(())
        }
        Some("gamecheck") => {
            // hud-replay gamecheck <session.json> <feed dir> <match no.> --engine paddle-det|windows:
            // a recorded match's kill-feed and pop-up pictures (kept feed
            // folder) read after the game, kills / deaths per roster player
            // and the player's assists counted and set against the TAB board
            // (the roster's final E/A/D in the saved report). Same kill = same
            // pair within 8 s. paddle-det reads the raw crop with the roster
            // pick (as designed), windows reads as the app does.
            let sj: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(args.get(2).context("session json")?)?)?;
            let dir = PathBuf::from(args.get(3).context("feed dir")?);
            let mi: usize = args.get(4).and_then(|v| v.parse().ok()).unwrap_or(1) - 1;
            let paddle = arg_value(&args, "--engine").as_deref() == Some("paddle-det");
            let prof = load_profile(&args)?;
            let ocr = make_ocr(&args)?;
            let m = &sj["matches"][mi];
            let (t0, t1) = (m["started_ms"].as_i64().unwrap_or(0), m["ended_ms"].as_i64().unwrap_or(0));
            let me = sj["player_name"].as_str().unwrap_or("").split('#').next().unwrap_or("").to_string();
            let mut roster: Vec<String> = Vec::new();
            let mut board: Vec<(Option<i64>, Option<i64>, Option<i64>)> = Vec::new();
            for pl in m["lobby"]["players"].as_array().into_iter().flatten() {
                let n = finals_core::text::cut_board_tag(pl["name"].as_str().unwrap_or(""));
                if roster.iter().any(|r| finals_core::text::name_similarity(r, &n) >= 0.8) {
                    continue;
                }
                roster.push(n);
                board.push((pl["stats"]["elims"].as_i64(), pl["stats"]["assists"].as_i64(), pl["stats"]["deaths"].as_i64()));
            }
            let regions = finals_core::ocr::region_order(&prof);
            let kdef = regions.iter().find(|(n, _)| n == "killfeed").context("killfeed")?.1.clone();
            let cdef = regions.iter().find(|(n, _)| n == "center").context("center")?.1.clone();
            let mut pics: Vec<(i64, char, PathBuf)> = std::fs::read_dir(&dir)?
                .flatten()
                .filter_map(|e| {
                    let p = e.path();
                    let s = p.file_stem()?.to_str()?.to_string();
                    let (t, k) = s.split_once('_')?;
                    let t: i64 = t.parse().ok()?;
                    (t >= t0 && t <= t1).then(|| (t, k.chars().next().unwrap_or('k'), p))
                })
                .collect();
            pics.sort();
            let load = |p: &Path, b: [f32; 4]| -> Result<std::sync::Arc<finals_core::ocr::Image>> {
                let src = finals_core::ocr::Image::load(p)?;
                let (w, h) = (1920usize, 1080usize);
                let mut px = vec![0u8; w * h * 4];
                finals_core::feedpics::paste(&mut px, w, h, &src.bgra, src.width as usize, src.height as usize, b);
                Ok(finals_core::ocr::prepare(&std::sync::Arc::new(finals_core::ocr::Image { width: w as u32, height: h as u32, bgra: px }), &finals_core::layout::current()))
            };
            let at = |t: i64| (t - t0) as f32 / 1000.0;
            // Kill feed.
            let (mut kills, mut unmatched): (Vec<(i64, usize, usize, String)>, Vec<(i64, String, String)>) = (Vec::new(), Vec::new());
            let (mut nk, mut ms_k) = (0, 0u128);
            for (t, kind, p) in pics.iter().filter(|x| x.1 == 'k') {
                let img = load(p, finals_core::feedpics::KILLFEED_BOX)?;
                let st = Instant::now();
                let lines = if paddle {
                    let crop = finals_core::ocr::hud_crop(&img, kdef.rect, kdef.scale, finals_core::ocr::hud_anchor("killfeed"));
                    ocr.recognize(&crop, kdef.rect, kdef.scale, img.width, img.height)?
                } else {
                    let mut l = finals_core::ocr::recognize_killfeed_ink(&ocr, &img, kdef.rect, kdef.scale)?;
                    finals_core::ocr::fill_missing_names(&ocr, &img, kdef.rect, kdef.scale, &mut l);
                    l
                };
                ms_k += st.elapsed().as_millis();
                nk += 1;
                let _ = kind;
                for (k, v) in feed_pairs(&lines, &roster, paddle) {
                    let (ki, vi) = (finals_core::accuracy::closest(&k, &roster).and_then(|n| roster.iter().position(|r| r == n)), finals_core::accuracy::closest(&v, &roster).and_then(|n| roster.iter().position(|r| r == n)));
                    match (ki, vi) {
                        (Some(a), Some(b)) => match kills.iter_mut().find(|x| x.1 == a && x.2 == b && (t - x.0).abs() <= 8_000) {
                            Some(x) => x.0 = *t,
                            None => kills.push((*t, a, b, p.file_name().unwrap().to_string_lossy().to_string())),
                        },
                        _ => {
                            let key = format!("{k} > {v}");
                            if !unmatched.iter().any(|u| u.1 == key && (t - u.0).abs() <= 8_000) {
                                unmatched.push((*t, key, p.file_name().unwrap().to_string_lossy().to_string()));
                            }
                        }
                    }
                }
            }
            // Pop-ups: your assists and eliminations.
            let mut det = finals_core::detector::Detector::new(prof.clone(), &me);
            let (mut nc, mut ms_c) = (0, 0u128);
            let mut sigs: Vec<finals_core::types::Signal> = Vec::new();
            for (t, _, p) in pics.iter().filter(|x| x.1 == 'c') {
                let img = load(p, finals_core::feedpics::POPUP_BOX)?;
                let st = Instant::now();
                let lines = if paddle {
                    let crop = finals_core::ocr::hud_crop(&img, cdef.rect, cdef.scale, finals_core::ocr::hud_anchor("center"));
                    ocr.recognize(&crop, cdef.rect, cdef.scale, img.width, img.height)?
                } else {
                    finals_core::ocr::recognize_region(&ocr, &prof, "center", &cdef, &img)?
                };
                ms_c += st.elapsed().as_millis();
                nc += 1;
                sigs.extend(det.feed(&finals_core::types::Observation { video: false, t_ms: *t, region: "center".into(), lines }));
            }
            sigs.extend(det.flush(i64::MAX));
            let assists: Vec<i64> = sigs.iter().filter_map(|s| if let finals_core::types::Signal::Assist { t, .. } = s { Some(*t) } else { None }).collect();
            let elims: Vec<i64> = sigs.iter().filter_map(|s| if let finals_core::types::Signal::Elim { t, .. } = s { Some(*t) } else { None }).collect();
            println!("{} {} {}: {} kill-feed pictures {:.0} ms each ({:.0} s), {} pop-up pictures {:.0} ms each ({:.0} s)", sj["map"]["name"], sj["mode"], m["label"], nk, ms_k as f32 / nk.max(1) as f32, ms_k as f32 / 1000.0, nc, ms_c as f32 / nc.max(1) as f32, ms_c as f32 / 1000.0);
            let (mut ok, mut all) = (0, 0);
            println!("{:<22} {:>13} {:>13}   (read / board)", "player", "elims", "deaths");
            for (i, n) in roster.iter().enumerate() {
                let (ke, kd) = (kills.iter().filter(|x| x.1 == i).count() as i64, kills.iter().filter(|x| x.2 == i).count() as i64);
                let (be, _, bd) = board[i];
                let is_me = finals_core::text::name_similarity(n, &me) >= 0.8;
                if be.is_some() {
                    all += 2;
                    ok += (be == Some(ke)) as i32 + (bd == Some(kd)) as i32;
                }
                println!("{:<22} {:>6}/{:<6} {:>6}/{:<6}{}", n, ke, be.map_or("?".into(), |v| v.to_string()), kd, bd.map_or("?".into(), |v| v.to_string()), if is_me { "  (you)" } else { "" });
                if be.is_some() && (be != Some(ke) || bd != Some(kd)) {
                    for x in kills.iter().filter(|x| x.1 == i || x.2 == i) {
                        println!("      {:>6.1}s into the match: {} > {} ({})", at(x.0), roster[x.1], roster[x.2], x.3);
                    }
                }
            }
            let mine = roster.iter().position(|n| finals_core::text::name_similarity(n, &me) >= 0.8);
            if let Some(i) = mine {
                println!("you: assists from pop-ups {} / board {:?}, eliminations from pop-ups {} / board {:?}", assists.len(), board[i].1, elims.len(), board[i].0);
                for t in &assists {
                    println!("      assist pop-up {:.1}s into the match", at(*t));
                }
            }
            println!("board stats matched: {ok} of {all}; kills read {}, rows with a name not on the roster: {}", kills.len(), unmatched.len());
            for u in unmatched.iter().take(40) {
                println!("      {:>6.1}s unmatched {} ({})", at(u.0), u.1, u.2);
            }
            Ok(())
        }
        Some("postmatch") => {
            // hud-replay postmatch <root> <session id> [--again] [--stop-after secs] [--stay secs]:
            // the post-match footage work (alignment, map art, results
            // screens, rounds) on a saved report; --stop-after stops it as a
            // game starting would; --again asks for a finished one as "Read
            // again" does (a stopped one goes on without it); --stay leaves it
            // open afterwards, as the app is, to see what it still holds.
            let (Some(root), Some(id)) = (args.get(2), args.get(3)) else { anyhow::bail!("usage: postmatch <root> <session id> [--again] [--stop-after secs]") };
            let store = finals_core::store::Store::new(std::path::Path::new(root))?;
            if args.iter().any(|a| a == "--again") {
                finals_core::postmatch::read_again(&store, id)?;
            }
            let t = std::time::Instant::now();
            let stop_after = arg_value(&args, "--stop-after").and_then(|v| v.parse::<u64>().ok()).map(std::time::Duration::from_secs);
            let r = finals_core::postmatch::run(&store, id, &|| stop_after.is_some_and(|d| t.elapsed() >= d));
            if let Some(stay) = arg_value(&args, "--stay").and_then(|v| v.parse().ok()) {
                println!("over after {:.2} s", t.elapsed().as_secs_f32());
                std::thread::sleep(std::time::Duration::from_secs(stay));
            }
            let r = r?;
            let s = store.load_session(id)?;
            println!("{} in {:.0}s; aligned {} art {} results {}", if r.is_some() { "changed" } else { "unchanged" }, t.elapsed().as_secs_f32(), s.aligned, s.art, s.results);
            println!("rounds {} mode {:?}: E{} D{} A{} R{}", s.rounds, s.mode, s.totals.elims, s.totals.deaths, s.totals.assists, s.totals.revives);
            for m in &s.matches {
                println!("   {:<12} E{} D{} A{}  {} scoreboard reads, {} killfeed lines", m.label, m.stats.elims, m.stats.deaths, m.stats.assists, m.stats.scoreboard_reads, m.kills.len());
            }
            if let Some(r) = &s.ranked {
                println!("ranked: placement {:?} base {:?} perf {:?} RS {:?} -> {:?} total {:?} check {:?}", r.placement, r.base, r.perf_bonus, r.rs_start, r.rs_after, r.total, r.check);
            }
            Ok(())
        }
        // export <root> <id> [out.mp4] [--from <s> --to <s>] [--tracks [game,other,mic]]
        // [--show <ms,ms[,ms,ms]>]: the game as one video as the app writes it, or a clip
        // between two times, with the game's own show of your team around it (from and to,
        // as BestMoments.show in ui/moments.js gives them) and only these tracks.
        // [--discord [--cover <ms>]]: as it is copied for Discord, which shows that moment of it.
        Some("export") => {
            let (root, id) = (args.get(2).context("root")?, args.get(3).context("id")?);
            let store = finals_core::store::Store::new(std::path::Path::new(root))?;
            let s = store.load_session(id)?;
            let secs = |k: &str| arg_value(&args, k).and_then(|v| v.parse::<f64>().ok()).map(|v| s.chunks[0].start_ms + (v * 1000.0) as i64);
            let (from, to) = (secs("--from"), secs("--to"));
            let chunks: Vec<_> = s.chunks.iter().map(|c| (store.chunk_path(&c.file), c.start_ms, c.end_ms)).filter(|c| c.0.exists()).collect();
            let parts = finals_core::clip::parts(&chunks, from.unwrap_or(i64::MIN), to.unwrap_or(i64::MAX));
            let (mut parts, scraps) = finals_core::export::without_scraps(parts, &|_| false, &|| false)?;
            scraps.iter().for_each(|p| eprintln!("left out: {}", p.path.display()));
            let only = arg_value(&args, "--tracks").filter(|v| !v.starts_with("--"));
            let mix = |p: &mut finals_core::clip::Part| {
                if args.iter().any(|a| a == "--tracks") {
                    let level = |t: finals_core::tracks::Track| if only.as_ref().is_none_or(|o| o.contains(t.key())) { 1.0 } else { 0.0 };
                    p.tracks = store.chunk_tracks(&p.path.file_name().unwrap().to_string_lossy()).into_iter().map(|(t, f)| (f, level(t))).collect();
                }
            };
            parts.iter_mut().for_each(mix);
            let of = |from, to| {
                let mut parts = finals_core::clip::parts(&chunks, from, to);
                parts.iter_mut().for_each(mix);
                parts
            };
            let show: Vec<i64> = arg_value(&args, "--show").map(|v| v.split(',').map(|x| x.parse().unwrap_or(0)).collect()).unwrap_or_default();
            let scene = |k: usize| Some((*show.get(k)?, *show.get(k + 1)?)).filter(|x| x.0 > 0);
            let show = finals_core::clipshow::Show::new(of, scene(0), (from.unwrap_or_default(), to.unwrap_or_default()), scene(2));
            let show = show.covered(arg_value(&args, "--cover").and_then(|v| v.parse::<i64>().ok()).and_then(|at| of(at, at + 1000).into_iter().next()));
            let (t, out) = (std::time::Instant::now(), args.get(4).filter(|a| !a.starts_with("--")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(finals_core::export::export_name(&s))));
            if from.is_some() {
                finals_core::clip::make_with(&show, &out, args.iter().any(|a| a == "--discord"), &mut |_| {}, &|| false)?;
            } else {
                finals_core::export::write(&parts, &out, &mut |_| {}, &|| false)?;
            }
            println!("{} parts, {} bytes in {:.1} s, {:.1} s of processor", parts.len(), std::fs::metadata(&out)?.len(), t.elapsed().as_secs_f32(), finals_core::postmatch::processor_seconds());
            Ok(())
        }
        // film <plan.json> <out.mp4> [--discord] [--stop-at <0 to 1>]: the montage of the Highlights page as
        // the app saves it, from the plan the page makes (`plan` in ui/film.js).
        Some("film") => {
            let plan: finals_core::film::Plan = serde_json::from_slice(&std::fs::read(args.get(2).context("plan")?)?)?;
            plan.check(|p| p.exists())?;
            let (t, out) = (std::time::Instant::now(), PathBuf::from(args.get(3).context("out")?));
            let (stop, far) = (arg_value(&args, "--stop-at").and_then(|v| v.parse::<f32>().ok()), std::cell::Cell::new(0.0));
            finals_core::clip::make_film(&plan, &out, args.iter().any(|a| a == "--discord"), &mut |p| far.set(p), &|| stop.is_some_and(|s| far.get() >= s))?;
            println!("{} bytes in {:.1} s, {:.1} s of processor", std::fs::metadata(&out)?.len(), t.elapsed().as_secs_f32(), finals_core::postmatch::processor_seconds());
            Ok(())
        }
        // shrink <root> <id> [better|smaller | <lines> <Mbps> [<Mbps as AV1>]] [--stop-after <s>]:
        // a read game's footage made smaller, as the app does it. Swaps the files: only on copies.
        Some("shrink") => {
            let (root, id) = (args.get(2).context("root")?, args.get(3).context("id")?);
            let store = finals_core::store::Store::new(std::path::Path::new(root))?;
            let t = std::time::Instant::now();
            let stop_after = arg_value(&args, "--stop-after").and_then(|v| v.parse::<f32>().ok());
            let to = finals_core::shrink::told(&args[4.min(args.len())..]).context("better, smaller, or lines and Mbps")?;
            let out = finals_core::shrink::run(&store, id, &to, PLAIN, &Default::default(), &|| stop_after.is_some_and(|d| t.elapsed().as_secs_f32() >= d))?;
            println!("{out:?} in {:.1} s, {:.1} s of processor", t.elapsed().as_secs_f32(), finals_core::postmatch::processor_seconds());
            Ok(())
        }
        Some("story") => {
            // hud-replay story <report.json>...: every round's story (`story.rs`) and
            // why it ended so, a line each, and how long working it out took.
            for f in &args[2..] {
                let s: finals_core::session::Session = serde_json::from_str(&std::fs::read_to_string(f)?)?;
                let t = std::time::Instant::now();
                let all: Vec<_> = s.matches.iter().map(|m| (finals_core::story::Story::of(&s, m), m)).map(|(st, m)| (st.why(m), st)).collect();
                let took = t.elapsed().as_secs_f64() * 1000.0;
                let stood = finals_core::stood::of(&s);
                for (i, (why, st)) in all.iter().enumerate() {
                    println!("{}", serde_json::json!({ "id": s.id, "round": i, "took_ms": took, "why": why, "stood": stood[i], "story": st }));
                }
            }
            Ok(())
        }
        // steals <report.json>...: every steal in it, and which of your elims
        // stopped one. Of a read's notes (`.list` beside FR_READ_CACHE's file): worked out new.
        Some("steals") => {
            for f in &args[2..] {
                if f.ends_with(".list") {
                    println!("{}", serde_json::to_string(&finals_core::cashbars::of_notes(&serde_json::from_slice::<Vec<_>>(&std::fs::read(f)?)?))?);
                    continue;
                }
                let s: finals_core::session::Session = serde_json::from_str(&std::fs::read_to_string(f)?)?;
                let stops = finals_core::cashbars::stopped(&s);
                for (i, m) in s.matches.iter().enumerate() {
                    println!("{}", serde_json::json!({ "id": s.id, "round": i, "label": m.label, "started_ms": m.started_ms, "steals": m.steals, "stops": stops.iter().filter(|x| x.round == i).map(|x| (x.event, x.t_ms)).collect::<Vec<_>>() }));
                }
            }
            Ok(())
        }
        // moments <root> [--new-names]: the best moments of its games, a line of JSON
        // each; named as if none of them had a name yet (nothing is written).
        Some("moments") => {
            let store = finals_core::store::Store::new(std::path::Path::new(args.get(2).context("root")?))?;
            let mut all = store.list_sessions();
            if args.iter().any(|a| a == "--new-names") {
                all.sort_by(|a, b| a.id.cmp(&b.id));
                for s in &mut all {
                    s.called.clear();
                    s.marks.clear();
                }
                let mut games: Vec<_> = all.iter_mut().map(|s| (store.moments(s), s)).map(|(m, s)| (s, m)).collect();
                finals_core::moments::give_names(&mut games);
            }
            for s in all {
                for m in store.moments(&s) {
                    println!("{}", serde_json::to_string(&m)?);
                    if args.iter().any(|a| a == "--facts") {
                        eprintln!("{} {} {} {:?}", s.id, m.at_ms, m.title, m.facts);
                    }
                }
            }
            Ok(())
        }
        Some("bars") => cmd_bars(&args),
        // older <root> [--allow]: the games Settings offers to make smaller, or as its
        // button does. Only on copies.
        Some("older") => {
            let store = finals_core::store::Store::new(std::path::Path::new(args.get(2).context("root")?))?;
            let (p, to) = (finals_core::settings::Quality::Hd30.preset(), finals_core::settings::Shrink::Better.target().unwrap());
            println!("{:?}", finals_core::shrink::older(&store, PLAIN, p, &to));
            if args.iter().any(|a| a == "--allow") {
                println!("allowed: {}", finals_core::shrink::allow_older(&store, PLAIN, p, &to)?);
            }
            Ok(())
        }
        Some("feedcompare") => {
            // hud-replay feedcompare <root> <session id>: read a game's rounds
            // twice, with the kill-feed and pop-up pictures and with the
            // kill-feed ones only, and show what differs (needs the pictures
            // kept: keep-feed-pictures.txt in the recordings folder).
            use finals_core::types::Signal;
            let (Some(root), Some(id)) = (args.get(2), args.get(3)) else { anyhow::bail!("usage: feedcompare <root> <session id>") };
            let store = finals_core::store::Store::new(std::path::Path::new(root))?;
            let s = store.load_session(id)?;
            let all = store.feed_in(s.started_ms - finals_core::session::ROUND_MARGIN_MS, s.ended_ms.unwrap_or(i64::MAX) + finals_core::session::ROUND_MARGIN_MS);
            let kf: Vec<_> = all.iter().filter(|(_, k, _)| *k == 'k').cloned().collect();
            println!("pictures: {} ({} kill-feed, {} pop-up)", all.len(), kf.len(), all.len() - kf.len());
            let from = finals_core::postmatch::RoundProgress::fresh();
            let line = |x: &Signal| -> Option<String> {
                let at = |t: i64| format!("{:>6.1}", (t - s.started_ms) as f64 / 1000.0);
                Some(match x {
                    Signal::Elim { t, victim, .. } => {
                        format!("{} elim {}", at(*t), victim.as_deref().unwrap_or("?"))
                    }
                    Signal::Death { t, killer, .. } => {
                        format!("{} death by {}", at(*t), killer.as_deref().unwrap_or("?"))
                    }
                    Signal::Assist { t, name } => format!("{} assist {name:?}", at(*t)),
                    Signal::Revive { t, name } => format!("{} revive {name:?}", at(*t)),
                    Signal::Kill { t, killer, victim, .. } => format!("{} feed {killer} > {victim}", at(*t)),
                    _ => return None,
                })
            };
            let mut reads = Vec::new();
            for (name, feed) in [("both", &all), ("kill-feed only", &kf)] {
                let t = std::time::Instant::now();
                let sigs = finals_core::postmatch::read_rounds(&s, &|f| store.chunk_path(f), feed, &from, &Default::default(), &Default::default(), &mut |_| {}, &|| false)?;
                let lines: Vec<String> = sigs.iter().filter_map(line).collect();
                println!("{name}: {} reads in {:.0}s", lines.len(), t.elapsed().as_secs_f32());
                reads.push(lines);
            }
            for (name, a, b) in [("only with pop-up pictures", &reads[0], &reads[1]), ("only without", &reads[1], &reads[0])] {
                let diff: Vec<&String> = a.iter().filter(|x| !b.contains(x)).collect();
                println!("{name}: {}", diff.len());
                for d in diff {
                    println!("   {d}");
                }
            }
            Ok(())
        }
        Some("rawocr") => {
            // hud-replay rawocr <image> [scale]: the image straight to the
            // text reader, every word it returns.
            let Some(p) = args.get(2) else { anyhow::bail!("usage: rawocr <image> [scale]") };
            let scale: f32 = args.get(3).and_then(|v| v.parse().ok()).unwrap_or(1.0);
            let img = finals_core::ocr::Image::load(std::path::Path::new(p))?;
            let img = if scale != 1.0 { img.crop_scaled([0.0, 0.0, 1.0, 1.0], scale) } else { img };
            let ocr = Ocr::new()?;
            for l in ocr.recognize(&img, [0.0, 0.0, 1.0, 1.0], 1.0, img.width, img.height)? {
                println!("{}", l.words.iter().map(|w| format!("{}@{:.2}", w.text, w.x)).collect::<Vec<_>>().join("  "));
            }
            Ok(())
        }
        Some("action") => {
            // hud-replay action <root> <session id> <at ms>...: looks at these
            // highlights' acts in the video, keeps the moments in the report, and
            // prints the highlights as they are then.
            let (Some(root), Some(id)) = (args.get(2), args.get(3)) else { anyhow::bail!("usage: action <root> <id> <at ms>...") };
            let store = finals_core::store::Store::new(std::path::Path::new(root))?;
            let at = args[4..].iter().map(|t| t.parse::<i64>()).collect::<Result<Vec<_>, _>>()?;
            let t = std::time::Instant::now();
            finals_core::beat::keep(&store, id, &at, &|| false)?;
            eprintln!("{} ms", t.elapsed().as_millis());
            for m in store.moments(&store.load_session(id)?).iter().filter(|m| at.contains(&m.at_ms)) {
                println!("{}", serde_json::to_string(m)?);
            }
            Ok(())
        }
        Some("opening") => {
            // hud-replay opening <root> <session id>...: for every highlight the hits and
            // what was in hand before its first elim, as the video shows them.
            let Some(root) = args.get(2) else { anyhow::bail!("usage: opening <root> <id>...") };
            let store = finals_core::store::Store::new(std::path::Path::new(root))?;
            // With --keep as the app does it: into the report.
            for id in args[3..].iter().filter(|_| args.last().is_some_and(|a| a == "--keep")).filter(|a| *a != "--keep") {
                eprintln!("{id} {}", finals_core::opening::run(&store, id, &|| false)?);
            }
            if args.last().is_some_and(|a| a == "--keep") {
                return Ok(());
            }
            for id in &args[3..] {
                let s = store.load_session(id)?;
                for m in store.moments(&s).iter().filter(|m| m.watch) {
                    let t = std::time::Instant::now();
                    let known = finals_core::opening::known(&s, m.at_ms);
                    let (seen, _) = finals_core::opening::look(&s, &|f| store.chunk_path(f), m.at_ms, &known, &|| false)?;
                    let took = t.elapsed().as_millis();
                    let hands: Vec<_> = seen.chunk_by(|a, b| a.hand == b.hand).map(|c| (c[0].ms - m.at_ms, c[0].hand)).collect();
                    let hits: Vec<_> = finals_core::opening::hits(&seen).iter().map(|h| h - m.at_ms).collect();
                    println!("{}", serde_json::json!({ "began": finals_core::opening::began(&seen, &known, m.at_ms).map(|b| b - m.at_ms), "game": id, "at": m.at_ms, "title": m.title, "star": m.star, "rest": m.rest, "saved": m.saved, "vote": m.vote, "start": m.start_ms - m.at_ms, "end": m.end_ms - m.at_ms, "hits": hits, "hands": hands, "frames": seen.len(), "took": took }));
                }
            }
            Ok(())
        }
        Some("window") => {
            // hud-replay window <root> <session id> <from s> <to s> [--step ms]:
            // read one stretch of a game (seconds from the session's start)
            // as the round read does and print what it finds. With
            // FR_FEED_DEBUG set, every kill-feed row read too.
            let (Some(root), Some(id), Some(a), Some(b)) = (args.get(2), args.get(3), args.get(4), args.get(5)) else { anyhow::bail!("usage: window <root> <id> <from s> <to s> [--step ms]") };
            let store = finals_core::store::Store::new(std::path::Path::new(root))?;
            let s = store.load_session(id)?;
            let step = arg_value(&args, "--step").and_then(|v| v.parse::<i64>().ok()).unwrap_or(1000);
            let (a, b) = (s.started_ms + (a.parse::<f64>()? * 1000.0) as i64, s.started_ms + (b.parse::<f64>()? * 1000.0) as i64);
            let feed = store.feed_in(a - 2_000, b + 2_000);
            for x in finals_core::postmatch::read_window(&s, &|f| store.chunk_path(f), &feed, a, b, step)? {
                println!("{:8.1} {}", (x.t() - s.started_ms) as f64 / 1000.0, serde_json::to_string(&x)?);
            }
            Ok(())
        }
        Some("nameless") => {
            // hud-replay nameless <root> <session id> [out.json]: the close
            // look at kills, revives and deaths with no name, printed (and
            // the report with them, to out.json).
            let (Some(root), Some(id)) = (args.get(2), args.get(3)) else { anyhow::bail!("usage: nameless <root> <session id> [out.json]") };
            let store = finals_core::store::Store::new(std::path::Path::new(root))?;
            let mut s = store.load_session(id)?;
            let feed = store.feed_in(s.started_ms - finals_core::session::ROUND_MARGIN_MS, s.ended_ms.unwrap_or(i64::MAX) + finals_core::session::ROUND_MARGIN_MS);
            let t = std::time::Instant::now();
            println!("with no name: {:?}", finals_core::session::nameless_moments(&s).iter().map(|t| (t - s.started_ms) / 1000).collect::<Vec<_>>());
            let a = finals_core::postmatch::read_nameless(&s, &|f| store.chunk_path(f), &feed, &|| false)?;
            println!("{} reads in {:.0}s", a.len(), t.elapsed().as_secs_f32());
            for x in &a {
                println!("   {:7.1} {}", (x.t() - s.started_ms) as f64 / 1000.0, serde_json::to_string(x)?);
            }
            finals_core::session::apply_round_signals(&mut s, &a);
            println!("with no name now: {:?}", finals_core::session::nameless_moments(&s).iter().map(|t| (t - s.started_ms) / 1000).collect::<Vec<_>>());
            if let Some(out) = args.get(4) {
                std::fs::write(out, serde_json::to_string_pretty(&s)?)?;
            }
            Ok(())
        }
        Some("assists") => {
            // hud-replay assists <root> <session id>: the close look around
            // teammates' kills for missed ASSIST pop-ups, printed (not saved).
            let (Some(root), Some(id)) = (args.get(2), args.get(3)) else { anyhow::bail!("usage: assists <root> <session id>") };
            let store = finals_core::store::Store::new(std::path::Path::new(root))?;
            let mut s = store.load_session(id)?;
            let t = std::time::Instant::now();
            println!("teammate kills with no assist near: {:?}", finals_core::session::assist_moments(&s).iter().map(|t| (t - s.started_ms) / 1000).collect::<Vec<_>>());
            let a = finals_core::postmatch::read_assists(&s, &|f| store.chunk_path(f), &|| false)?;
            println!("found {} in {:.0}s at {:?}", a.len(), t.elapsed().as_secs_f32(), a.iter().map(|x| (x.t() - s.started_ms) as f64 / 1000.0).collect::<Vec<_>>());
            finals_core::session::apply_round_signals(&mut s, &a);
            println!("assists now {}", s.totals.assists);
            Ok(())
        }
        Some("update") => {
            // hud-replay update <session.json> <out.json>: the report as the
            // app saves it when a new version starts (`Store::upgrade_sessions`).
            let (Some(src), Some(out)) = (args.get(2), args.get(3)) else { anyhow::bail!("usage: update <session.json> <out.json>") };
            let mut s: finals_core::session::Session = serde_json::from_str(&std::fs::read_to_string(src)?)?;
            s.bring_up_to_date(&[]);
            std::fs::write(out, serde_json::to_string_pretty(&s)?)?;
            Ok(())
        }
        Some("edit") => {
            // hud-replay edit <session.json> <out.json> <event id> <remove |
            // restore | confirm | name=X | auto>, or add <elim|death>:<ms>:
            // one change by hand, the way the app makes it. More
            // pairs after it are made one after the other.
            let (Some(src), Some(out)) = (args.get(2), args.get(3)) else { anyhow::bail!("usage: edit <session.json> <out.json> <event id> <action>...") };
            let mut s: finals_core::session::Session = serde_json::from_str(&std::fs::read_to_string(src)?)?;
            for p in args[4..].chunks(2) {
                let [id, what] = p else { anyhow::bail!("an event id and what to do with it go in pairs") };
                let r = if id == "add" {
                    let (kind, t) = what.split_once(':').ok_or_else(|| anyhow::anyhow!("add <elim|death>:<ms>"))?;
                    finals_core::edit::add_event(&mut s, t.parse()?, kind).map(|_| ())
                } else {
                    let id: u32 = id.parse()?;
                    match (what.as_str(), what.strip_prefix("name=")) {
                        (_, Some(n)) => finals_core::edit::set_event_who(&mut s, id, Some(n.into())),
                        ("auto", _) => finals_core::edit::set_event_who(&mut s, id, None),
                        (a, _) => finals_core::edit::update_event(&mut s, id, a),
                    }
                };
                r.map_err(anyhow::Error::msg)?;
            }
            std::fs::write(out, serde_json::to_string_pretty(&s)?)?;
            Ok(())
        }
        Some("rebuild") => cmd_rebuild(&args),
        Some("perf") => {
            // hud-replay perf <frame.jpg>...: read the game's performance
            // overlay the way the overhead test does (crop, 4x, parse).
            let prof = load_profile(&args)?;
            let ocr = Ocr::new()?;
            for p in args.iter().skip(2).filter(|a| !a.starts_with("--")) {
                let img = load_image(std::path::Path::new(p))?;
                let [x0, y0, x1, y1] = finals_core::capture::PERF_STRIP;
                let crop = img.crop_scaled([x0, y0, x1 - x0, y1 - y0], 1.0);
                let r = finals_core::hud::RegionDef { rect: [0.0, 0.0, 1.0, 1.0], scale: 4.0, every_ms: 1000, boost_ms: None };
                let lines = finals_core::ocr::recognize_region(&ocr, &prof, "perf", &r, &crop)?;
                if args.iter().any(|a| a == "--raw") {
                    let mut w: Vec<_> = lines.iter().flat_map(|l| l.words.iter()).collect();
                    w.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap());
                    println!("  {}", w.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" | "));
                }
                println!("{p}: {:?}", finals_core::overhead::parse_overlay(&lines));
            }
            Ok(())
        }
        Some("upgrade") => {
            // hud-replay upgrade <recordings_root>: the startup self-healing
            // pass (rebuild old reports, fold results-screen echoes).
            let Some(root) = args.get(2) else { anyhow::bail!("usage: upgrade <recordings_root>") };
            let store = finals_core::store::Store::new(std::path::Path::new(root))?;
            for id in store.upgrade_sessions() {
                println!("rebuilt {id}");
            }
            for id in store.heal_ranked() {
                println!("ranked healed {id}");
            }
            Ok(())
        }
        Some("post") => {
            // hud-replay post <recordings_root> <session_id> [--force] [--stop-after <seconds>] [--after]
            // --stop-after stops it as a game starting does; the next post carries on.
            // --after: what follows a read in the app is done too (`after`).
            let (Some(root), Some(id)) = (args.get(2), args.get(3)) else { anyhow::bail!("usage: post <recordings_root> <session_id> [--force]") };
            let store = finals_core::store::Store::new(std::path::Path::new(root))?;
            if args.iter().any(|a| a == "--force") {
                let mut s = store.load_session(id)?;
                s.art = 0;
                store.save_session(&s)?;
            }
            let t = std::time::Instant::now();
            let after = args.iter().position(|a| a == "--stop-after").and_then(|i| args.get(i + 1)).and_then(|v| v.parse::<f32>().ok()).unwrap_or(f32::MAX);
            let r = finals_core::postmatch::run(&store, id, &|| t.elapsed().as_secs_f32() > after);
            if t.elapsed().as_secs_f32() > after {
                println!("told to stop at {after} s, back at {:.2} s", t.elapsed().as_secs_f32());
            }
            let r = r?;
            println!("done in {:.1}s, times changed: {}", t.elapsed().as_secs_f32(), r.is_some());
            if args.iter().any(|a| a == "--after") {
                finals_core::after::run(&store, id, &|| false)?;
                println!("everything ready in {:.1}s", t.elapsed().as_secs_f32());
            }
            println!("{:#?}", store.map_art());
            Ok(())
        }
        Some("layouts") => cmd_layouts(&args),
        // results-compare <root> <id>: the results read from the stills kept
        // in dev mode vs from the video alone, side by side.
        Some("results-compare") => {
            let (root, id) = (args.get(2).context("root")?, args.get(3).context("id")?);
            let store = finals_core::store::Store::new(std::path::Path::new(root))?;
            let s = store.load_session(id)?;
            let mut stills = store.kept_stills(id);
            if stills.is_empty() {
                stills = store.stills_in(id, i64::MIN, i64::MAX);
            }
            let size: u64 = stills.iter().filter_map(|(_, p)| std::fs::metadata(p).ok()).map(|m| m.len()).sum();
            println!("{} stills, {:.0} MB in all ({:.0} KB each)", stills.len(), size as f64 / 1e6, size as f64 / 1e3 / stills.len().max(1) as f64);
            let pick = |sigs: &[Signal]| -> Vec<String> {
                sigs.iter()
                    .filter_map(|g| match g {
                        Signal::Placement { place, .. } => Some(format!("placement {place}")),
                        Signal::RsUpdate { .. } | Signal::Map { .. } => serde_json::to_string(g).ok(),
                        _ => None,
                    })
                    .collect()
            };
            let chunk = |f: &str| store.chunk_path(f);
            let a = pick(&finals_core::postmatch::read_results(&s, &chunk, &stills, &Default::default(), &|| false)?);
            let b = pick(&finals_core::postmatch::read_results(&s, &chunk, &[], &Default::default(), &|| false)?);
            println!("\nFrom the stills:");
            a.iter().for_each(|l| println!("  {l}"));
            println!("\nFrom the video only:");
            b.iter().for_each(|l| println!("  {l}"));
            if let Some(r) = &s.ranked {
                println!("\nIn the saved report: {}", serde_json::to_string(r)?);
            }
            println!("Map in the report: {:?}", s.map);
            Ok(())
        }
        // results <root> <id>: the results screens read from the footage
        // (printed, not saved).
        Some("results") => {
            let (root, id) = (args.get(2).context("root")?, args.get(3).context("id")?);
            let store = finals_core::store::Store::new(std::path::Path::new(root))?;
            let s = store.load_session(id)?;
            let t = std::time::Instant::now();
            let sigs = finals_core::postmatch::read_results(&s, &|f: &str| store.chunk_path(f), &store.stills_in(&s.id, i64::MIN, i64::MAX), &Default::default(), &|| false)?;
            for g in sigs {
                println!("{}", serde_json::to_string(&g)?);
            }
            eprintln!("{:.1}s", t.elapsed().as_secs_f32());
            Ok(())
        }
        _ => {
            eprintln!(
                "usage: hud-replay ocr <image> [--player NAME] | replay <diag_dir> [--player NAME] [--reocr] | capture-test <exe> <secs> <out_dir> [--engine standard|hardware] | health <chunks_dir|file> | layouts <frames_dir>... [--n N] [--hud-sized] | results <root> <id> | export <root> <id> [out.mp4]"
            );
            Ok(())
        }
    }
}

/// kfbench --detect: a kill-feed entry, or your elim or death.
fn print_feed_signal(s: &finals_core::types::Signal) {
    use finals_core::types::Signal;
    match s {
        Signal::Kill { t, killer, victim, .. } => println!("   KILL {t} '{killer}' > '{victim}'"),
        Signal::Elim { t, victim, confidence, .. } => println!("   ELIM {t} {victim:?} {confidence:.2}"),
        Signal::Death { t, killer, confidence, .. } => println!("   DEATH {t} {killer:?} {confidence:.2}"),
        _ => {}
    }
}

/// A kill-feed read's (killer, victim) names: with the roster pick (ctc) for
/// PaddleOCR reads that carry letter likelihoods, as written otherwise.
fn feed_pairs(lines: &[finals_core::types::OcrLine], roster: &[String], ctc: bool) -> Vec<(String, String)> {
    if !ctc {
        return finals_core::detector::killfeed_rows(lines);
    }
    let name = |(n, l): (String, Option<finals_core::types::Letters>)| -> String {
        let Some((i, c, m)) = l.as_ref().and_then(|l| finals_core::ctc::pick(l, roster)) else { return n };
        let len = n.chars().filter(|c| c.is_alphanumeric()).count().max(1) as f32;
        if c <= 2.0 * len && m >= 3.0 { roster[i].clone() } else { n }
    };
    finals_core::detector::killfeed_rows_letters(lines).into_iter().map(|(k, v)| (name(k), name(v))).collect()
}
