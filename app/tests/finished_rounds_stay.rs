//! `Session::recompute` works a round out from its reads with the rules of the
//! day. Only the game being played and the after-game read may do that: a
//! round once read stays as it was read, whatever version of the app opens,
//! edits or adds to it later (`Session::sum_up`).

use std::path::Path;

/// file, function: why it may.
const MAY: &[(&str, &str, &str)] = &[
    ("engine.rs", "autosave", "the game being played"),
    ("engine.rs", "publish_status", "the game being played"),
    ("session.rs", "end_match", "the game being played"),
    ("session.rs", "on_signal", "the game being played"),
    ("session.rs", "finalize", "the game being played"),
    ("session.rs", "results_screen_joined", "a game still being played, or whose rounds are still to be read"),
    ("session.rs", "take_round_signals", "the after-game read"),
    ("session.rs", "apply_round_signals", "the after-game read"),
    ("session.rs", "add_banner_death", "the after-game read"),
    ("postmatch.rs", "take_banners", "the after-game read: what check_banners found"),
    ("postmatch.rs", "take_looks", "the after-game read: what the close looks found"),
    ("madewith.rs", "take", "the after-game read, its last step: an elimination with the defibrillator is no revive"),
    ("postmatch.rs", "look_after_rounds", "the after-game read: on its own copy, for the next look"),
    ("bin/hud_replay.rs", "cmd_rebuild", "the developer's tool: a rebuild on purpose"),
    ("bin/hud_replay.rs", "cmd_bars", "the developer's tool: on copies, to print what would change"),
];

fn code(dir: &Path, base: &Path, out: &mut Vec<(String, String)>) {
    for f in std::fs::read_dir(dir).unwrap().flatten().map(|f| f.path()) {
        if f.is_dir() {
            code(&f, base, out);
        } else if f.extension().is_some_and(|x| x == "rs") {
            out.push((f.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/"), std::fs::read_to_string(&f).unwrap()));
        }
    }
}

/// The calls in a file outside its tests, with the function each is in.
fn calls(text: &str, what: &str) -> Vec<(usize, String)> {
    let (mut out, mut skip, mut cfg, mut inside) = (Vec::new(), false, false, String::new());
    for (n, l) in text.lines().enumerate() {
        if skip {
            skip = l != "}";
            continue;
        }
        if l == "#[cfg(test)]" {
            cfg = true;
            continue;
        }
        if std::mem::take(&mut cfg) && l.contains("mod ") {
            skip = !l.ends_with(';');
            continue;
        }
        let t = l.trim_start();
        if t.starts_with("//") {
            continue;
        }
        if let Some((before, after)) = t.split_once("fn ") {
            if before.is_empty() || before.ends_with(' ') && before.split_whitespace().all(|w| w.starts_with("pub") || matches!(w, "async" | "const" | "unsafe" | "extern")) {
                inside = after.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            }
        }
        if l.contains(what) {
            out.push((n + 1, inside.clone()));
        }
    }
    out
}

#[test]
fn only_live_play_and_the_after_game_read_work_a_round_out() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    code(&src, &src, &mut files);
    let mut wrong = Vec::new();
    let mut seen = 0;
    for (file, text) in &files {
        for what in [".recompute()", "::recompute(", "::recompute)"] {
            for (line, inside) in calls(text, what) {
                seen += 1;
                if !MAY.iter().any(|(f, g, _)| f == file && *g == inside) {
                    wrong.push(format!("{file}:{line} in {inside}()"));
                }
            }
        }
    }
    assert!(seen > 5, "found only {seen} calls: this test no longer reads the code");
    assert!(wrong.is_empty(), "recompute() would work a finished round out again; use sum_up():\n{}", wrong.join("\n"));
}
