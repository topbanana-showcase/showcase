//! Turns OCR observations into game signals. Pure logic: no Windows APIs, so the
//! whole thing is unit-testable and can be replayed over saved diagnostics.
//!
//! Elim/death candidates are held briefly (`MERGE_HOLD_MS`) so that the same
//! event seen in several places (popup + killfeed + death screen) is merged into
//! one signal with higher confidence instead of being double-counted.

use std::collections::HashMap;
use std::sync::LazyLock;

static ROUND_HEADING: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new("^ *(KNOCKOUT |FINAL )?ROUND( [0-9]+)? +").unwrap());

use crate::feedicon::FeedIcon;
use crate::feedstack::{FeedRead, FeedTrack, Mine};
use crate::hud::{HudProfile, any_match};
use crate::text::{best_name_match, levenshtein, name_similarity, norm_alnum, parse_cell, parse_int, same_team_colour};
use crate::types::{EndKind, Observation, OcrLine, OcrWord, ScoreRow, Signal, Source, TitleAt};

// Killfeed entries can show up a few seconds after the popup, so hold
// candidates long enough to merge them.
pub(crate) const MERGE_HOLD_MS: i64 = 8_000;
/// Confidence of an elim or death from your killfeed row read once, and
/// read again.
const KILLFEED_ONE_READ: f32 = 0.7;
const KILLFEED_REREAD: f32 = 0.8;
const DEATH_MERGE_WINDOW_MS: i64 = 9_000;
const DEATH_CLEAR_MS: i64 = 5_000;
/// The full screen is read every second: one read this long ago still tells
/// whether you watch a teammate (the bar is misread now and then).
const BAR_MS: i64 = 2_000;
/// A death keeps you on the respawn screen for a while (often 20-30 s); don't
/// start a new death before this, whatever the screen shows in between.
const DEAD_MIN_MS: i64 = 15_000;
/// Revive/respawn prompts within this long of a death's start are that death.
const DEATH_CONTINUE_MS: i64 = 45_000;
/// A teammate's revive takes at least this long after the death.
const REVIVE_MIN_MS: i64 = 3_000;
/// The death screen fades out for a moment after the revive row appears.
const REVIVE_SETTLE_MS: i64 = 3_500;
/// Names from kill-feed rows that left this recently still help read the
/// death card.
const FEED_NAMES_MS: i64 = 15_000;
/// A pop-up's title comes this soon after its score line where one title
/// stood before it (1-2 s, 3 s at most, 68 in 20 games). Behind more of them
/// it comes later still, and then has no score line left under it.
const TITLE_WAIT_MS: i64 = 3_500;
const POPUP_MEMORY_MS: i64 = 3_000;
/// Pop-up score lines whose words' tops sit this far below the title's or
/// more are older ones (the newest 0.041 below it, the next 0.071).
const OLD_SCORE_ROW: f32 = 0.056;
/// The title's top where it is drawn while you are alive (1080p), for a
/// picture whose title was not read.
const TITLE_Y: f32 = 0.669;
/// Halfway between the title's two heights: 0.648 while you are dead (the red
/// respawn bar pushes the pop-ups up), 0.667 alive, each within 0.002 in 20
/// games.
const DEAD_TITLE_Y: f32 = 0.657;
/// The title's place: its two heights, and the slack of a word's box.
pub(crate) const TITLE_PLACE: std::ops::RangeInclusive<f32> = 0.635..=0.68;

#[derive(Debug, Clone)]
struct Pending {
    sig: Signal,
}

pub struct Detector {
    prof: HudProfile,
    /// The picture being read came from the video (`Observation::video`).
    video: bool,
    player: String,
    latest_t: i64,
    pending: Vec<Pending>,
    /// The kill feed's rows, followed by their place in its stack: which
    /// read is a new event and which the same row read again.
    feed: crate::feedstack::FeedStack,
    /// Names on kill-feed rows lately (keys), for the death card.
    feed_names: Vec<(String, i64)>,
    chat_seen: Vec<(String, i64)>,
    last_own_wipe: i64,
    /// Your name was read in blue on a kill-feed row (`mine_of`).
    own_blue: std::cell::Cell<bool>,
    last_roster: i64,
    /// The board read off the whole screen, held until its picture is done:
    /// its names carry the "#1234", so the row-by-row read of the same
    /// picture goes before it.
    rough_board: Option<Signal>,
    popup_seen: Vec<PopUp>,
    dead: bool,
    dead_last_seen: i64,
    /// The last read of the full screen, and the last that showed you watching
    /// a teammate (`watching_bar`).
    full_read: Option<i64>,
    watched: Option<i64>,
    /// Last respawn countdown read: (time, seconds shown).
    respawn_timer: Option<(i64, i32)>,
    dead_since: i64,
    last_inmatch: i64,
    /// When your recent kills were first found (for "DOUBLE ELIMINATION").
    recent_elims: Vec<(i64, Source)>,
    /// When a teammate last revived the player (killfeed "+" row, first sight
    /// of each row): ends the current death, so dying again soon after is a
    /// new death rather than more of the old one.
    revived_at: i64,
    last_round: (String, i64),
    /// Ranked readings: candidate own RS awaiting a second agreeing read, and
    /// the last time each ranked screen was reported.
    /// E/A/D/R digits from the strip crop of the same frame, as words placed
    /// at the real column positions (merged into the full-screen read).
    sb_core: Option<(i64, Vec<OcrLine>)>,
    /// The last full-screen read while a scoreboard was up (for a strip crop
    /// that arrives just after it).
    last_full: Option<(i64, Vec<OcrLine>)>,
    /// The last picture your total was read in.
    last_player_rs: i64,
    /// The last picture whose board named you in your row.
    own_row_named: i64,
    /// The rewards table on screen: when last seen, each row's reads and the
    /// skill range, judged together once it's gone (`rewards_over`).
    rewards: (i64, [Vec<i32>; 6], Option<String>),
    last_place_t: i64,
    last_menu_rs: (i32, i64),
    last_mode: (String, i64),
    last_map: (String, i64),
    last_end: HashMap<&'static str, i64>,
    last_menu: i64,
    last_menu_emit: i64,
    sb_last_read: Option<(ScoreRow, i64)>,
    sb_last_emitted: Option<ScoreRow>,
    sb_headers_seen: i64,
    /// Last row-by-row scoreboard read (`sb_rows`): while those come in, the
    /// full-screen read only adds the team labels and cash.
    last_rows_t: i64,
    /// Team labels and cash from the last full-screen read, and your team's cash.
    last_teams: (i64, Vec<crate::lobby::RosterTeam>, Option<i64>),
    /// Post-match overview: a read awaiting a second agreeing one, and the
    /// last one reported.
    overview_pending: Option<(ScoreRow, i64)>,
    overview_sent: Option<(ScoreRow, i64)>,
    /// When and where your card stood on the "TEAM PERFORMANCE" page: your
    /// name isn't read in every picture.
    own_card: Option<(i64, f32)>,
    /// The last full-screen read's board was the post-match tab.
    board_post: (i64, bool),
    last_final_board: i64,
    /// The RANK SCORE UPDATE panel on screen: its reads (time; base, bonus,
    /// RS), judged together once it's over (`settle_rs_panel`).
    rs_reads: Vec<(i64, (Option<i32>, Option<i32>, Option<i32>))>,
    /// The panel's figures read close up (`rankpanel`), just before the
    /// full frame they belong to.
    rs_close: Option<(i64, Vec<OcrLine>)>,
    /// The pop-up's lines read close up (`awards`), just before the pop-up.
    award_close: Option<(i64, Vec<OcrLine>)>,
}

/// The lobby of a private match: "Leave lobby" among the keys at the bottom,
/// with the match's settings or the list of spectators above it.
fn private_lobby(lines: &[OcrLine]) -> bool {
    let read = |l: &OcrLine, what: &str| norm_alnum(&l.text).contains(what);
    lines.iter().any(|l| l.cy() > 0.9 && read(l, "LEAVELOBBY")) && lines.iter().any(|l| l.cy() < 0.9 && (read(l, "GAMEMODE") || read(l, "SPECTATORS")))
}

impl Detector {
    /// A reader for a part of a round whose players are known (`FeedStack::meet`).
    pub fn among<'a>(prof: HudProfile, player_name: &str, players: impl Iterator<Item = &'a str>) -> Self {
        let mut det = Self::new(prof, player_name);
        players.for_each(|n| det.feed.meet(n));
        det
    }

    pub fn new(prof: HudProfile, player_name: &str) -> Self {
        Self {
            prof,
            video: false,
            player: player_name.trim().to_string(),
            latest_t: 0,
            pending: Vec::new(),
            feed: Default::default(),
            feed_names: Vec::new(),
            chat_seen: Vec::new(),
            last_own_wipe: i64::MIN / 2,
            own_blue: Default::default(),
            last_roster: i64::MIN / 2,
            rough_board: None,
            popup_seen: Vec::new(),
            dead: false,
            dead_last_seen: 0,
            full_read: None,
            watched: None,
            respawn_timer: None,
            dead_since: i64::MIN / 2,
            last_inmatch: i64::MIN / 2,
            recent_elims: Vec::new(),
            revived_at: i64::MIN / 2,
            last_round: (String::new(), i64::MIN / 2),
            sb_core: None,
            last_rows_t: 0,
            last_teams: (0, Vec::new(), None),
            overview_pending: None,
            overview_sent: None,
            own_card: None,
            board_post: (0, false),
            last_final_board: 0,
            rs_reads: Vec::new(),
            rs_close: None,
            award_close: None,
            last_full: None,
            last_player_rs: i64::MIN / 2,
            own_row_named: i64::MIN / 2,
            rewards: (i64::MIN / 2, Default::default(), None),
            last_place_t: i64::MIN / 2,
            last_menu_rs: (0, i64::MIN / 2),
            last_mode: (String::new(), i64::MIN / 2),
            last_map: (String::new(), i64::MIN / 2),
            last_end: HashMap::new(),
            last_menu: i64::MIN / 2,
            last_menu_emit: i64::MIN / 2,
            sb_last_read: None,
            sb_last_emitted: None,
            sb_headers_seen: i64::MIN / 2,
        }
    }

    /// The time of its last picture, and the player it watches for.
    #[cfg(test)]
    pub fn seen_by(&self) -> (i64, &str) {
        (self.latest_t, &self.player)
    }

    pub fn set_player_name(&mut self, name: &str) {
        self.player = name.trim().to_string();
    }

    pub fn profile(&self) -> &HudProfile {
        &self.prof
    }

    /// True while a scoreboard was seen in the last 2 seconds (OCR thread speeds up).
    pub fn scoreboard_active(&self, now: i64) -> bool {
        now - self.sb_headers_seen < 2_000
    }

    fn in_regions(list: &[String], region: &str) -> bool {
        list.iter().any(|r| r == region)
    }

    /// Process one observation; returns signals that are ready.
    pub fn feed(&mut self, obs: &Observation) -> Vec<Signal> {
        let t = obs.t_ms;
        self.video = obs.video;
        self.latest_t = self.latest_t.max(t);
        let mut out = Vec::new();
        if self.rough_board.as_ref().is_some_and(|b| b.t() != t) {
            out.extend(self.rough_board.take());
        }
        let region = obs.region.as_str();
        let lines: Vec<OcrLine> = obs
            .lines
            .iter()
            .map(|l| {
                let mut l = l.clone();
                let fix = |t: &str| t.split(' ').map(crate::text::caps_l_to_i).collect::<Vec<_>>().join(" ");
                l.text = fix(&l.text).to_uppercase().trim().to_string();
                for w in &mut l.words {
                    if region == "sb_rows" {
                        board_word(w);
                        continue;
                    }
                    if region == "full" {
                        w.text = crate::text::mark_row_tag(&w.text);
                    }
                    w.text = fix(&w.text).to_uppercase();
                }
                l
            })
            .collect();

        let rules = self.prof.def.rules.clone();

        if region == "sb_rows" {
            // The post-match tab: the game's final rows.
            let post = self.board_post.1 && (t - self.board_post.0).abs() < 3_000;
            if post {
                if let Some(rows) = parse_rows(&self.prof, &self.player, &lines) {
                    if t - self.last_final_board >= 1_500 {
                        self.last_final_board = t;
                        out.push(Signal::FinalBoard { t, rows });
                    }
                }
                return out;
            }
            if names_you(&self.player, &lines) {
                self.own_row_named = t;
            }
            if let Some(rows) = parse_rows(&self.prof, &self.player, &lines) {
                self.last_rows_t = t;
                // It takes the place of the same picture's rough one, which
                // fills in what it misses, your row's numbers too.
                let rough = self.rough_board.take();
                let first = rough.is_some();
                let rows = match rough {
                    Some(Signal::Roster { rows: rough, .. }) => with_rough_rows(rows, rough),
                    _ => rows,
                };
                let fresh = (t - self.last_teams.0).abs() < 3_000;
                let teams = if fresh { self.last_teams.1.clone() } else { Vec::new() };
                if let Some(own) = rows.iter().find(|r| r.own) {
                    let mut row = own.stats.clone();
                    if fresh {
                        row.team_cash = self.last_teams.2;
                    }
                    self.sb_headers_seen = t;
                    if let Some(sig) = self.accept_own_row(t, row) {
                        out.push(sig);
                    }
                    if let Some(rs) = own.rs {
                        self.player_rs_read(t, rs, &mut out);
                    }
                }
                if t - self.last_roster >= 1_000 || first {
                    self.last_roster = t;
                    out.push(Signal::Roster { t, rows, teams });
                }
            }
            return out;
        }
        if region == crate::rankpanel::REGION {
            self.rs_close = Some((t, lines));
            return out;
        }
        if region == crate::awards::REGION {
            self.award_close = Some((t, lines));
            return out;
        }
        if region == "sb_core" {
            let extra = core_words(&rules.scoreboard_columns, &lines);
            // A full-screen read just before this (replays from saved frames):
            // read the scoreboard again with the digits added.
            if let Some((ft, full)) = self.last_full.clone() {
                if (t - ft).abs() < 1_500 && !extra.is_empty() {
                    let merged: Vec<OcrLine> = full.into_iter().chain(extra.iter().cloned()).collect();
                    if let Some(sig) = self.detect_scoreboard(t, &merged) {
                        out.push(sig);
                    }
                }
            }
            self.sb_core = Some((t, extra));
            return out;
        }
        // The full-screen read misses lone digits; add the strip crop's.
        let lines = if region == "full" {
            match &self.sb_core {
                Some((ct, extra)) if (t - *ct).abs() < 1_500 && !extra.is_empty() => lines.iter().cloned().chain(extra.iter().cloned()).collect(),
                _ => lines,
            }
        } else {
            lines
        };

        if Self::in_regions(&rules.match_timer_regions, region) {
            let timer = lines.iter().any(|l| {
                self.prof.match_timer.is_match(&l.text) || l.words.iter().any(|w| self.prof.match_timer.is_match(&w.text))
            });
            if timer && t - self.last_inmatch >= 1_000 {
                self.last_inmatch = t;
                // The clock's value, only from its own place (a second timer
                // sits just below it).
                let clock = lines.iter().filter(|l| in_zone(Claim::MatchClock, l)).find_map(|l| {
                    l.words.iter().find(|w| self.prof.match_timer.is_match(&w.text)).and_then(|w| parse_clock(&w.text))
                });
                out.push(Signal::InMatch { t, clock });
            }
        }

        if region == "full" {
            self.full_read = Some(t);
            if lines.iter().any(watching_bar) {
                self.watched = Some(t);
            }
        }

        if Self::in_regions(&rules.elim_popup_regions, region) {
            self.detect_popups(t, &lines);
        }
        if matches!(region, "center" | "full") {
            // Dead and watching a teammate, "VAULT OPENED" is theirs.
            let near = |x: Option<i64>| x.is_some_and(|x| (t - BAR_MS..=t).contains(&x));
            let watching = near(self.watched);
            out.extend(crate::objectives::popups(&lines).into_iter().map(|(kind, who, cash)| {
                let who = if watching && who == crate::objectives::Who::You { crate::objectives::Who::Teammate } else { who };
                Signal::Objective { t, kind, who, cash }
            }));
        }
        if region == "center" {
            let strip = self.award_close.take().filter(|(ct, _)| *ct == t).map(|(_, l)| l).unwrap_or_default();
            let lines = crate::awards::shown(&lines, &strip);
            if !lines.is_empty() {
                out.push(Signal::Awards { t, lines });
            }
        }
        if region == "full" {
            let rows = crate::plates::rows(&obs.lines, &self.player);
            if !rows.is_empty() {
                out.push(Signal::Plates { t, rows });
            }
            let teams = crate::objectives::teams_down(&lines);
            if !teams.is_empty() {
                out.push(Signal::TeamsDown { t, teams });
            }
            let rows = crate::objectives::money_rows(&lines);
            let (clock, extra) = crate::objectives::round_clock(&lines);
            out.extend(crate::objectives::round_no(&lines).map(|n| Signal::RoundNo { t, n }));
            if !rows.is_empty() || clock.is_some() {
                out.push(Signal::Money { t, rows, clock, extra });
            }
        }

        if Self::in_regions(&rules.death_screen_regions, region) {
            for (i, l) in lines.iter().enumerate() {
                if any_match(&self.prof.death_screen, &l.text) && in_zone(Claim::DeathScreen, l) {
                    // "GETTING REVIVED" / "RESPAWN AVAILABLE IN" only happen
                    // during a death: soon after one, they're still that death.
                    // The respawn countdown tells them apart: a count that
                    // carries on from the last one is the same death.
                    let u = l.text.to_uppercase();
                    let timer = if u.contains("AVAI") { trailing_number(&u) } else { None };
                    // "GETTING REVIVED" lingers a moment after the revive row.
                    if self.revived_at > self.dead_since && t - self.revived_at < REVIVE_SETTLE_MS {
                        continue;
                    }
                    let revived = self.revived_at > self.dead_since;
                    if revived && self.dead {
                        self.dead = false;
                    }
                    let continuing = !self.dead
                        && !revived
                        && self.dead_since > 0
                        && t - self.dead_since < DEATH_CONTINUE_MS
                        && match timer {
                            Some(n) => self.respawn_timer.map(|(lt, ln)| (n - (ln - ((t - lt) / 1000) as i32)).abs() <= 3).unwrap_or(false),
                            None => u.contains("REVIV") && t - self.dead_last_seen < 12_000,
                        };
                    // A countdown that jumps back up is a new death, even if
                    // the last one never visibly ended (scoreboard open, etc.).
                    let restarted = match (timer, self.respawn_timer) {
                        (Some(n), Some((lt, ln))) => n >= 15 && n > ln - ((t - lt) / 1000) as i32 + 5,
                        _ => false,
                    };
                    if let Some(n) = timer {
                        self.respawn_timer = Some((t, n));
                    }
                    if restarted && self.dead && t - self.dead_since > 5_000 {
                        self.dead = false;
                    }
                    if continuing {
                        self.dead = true;
                        self.dead_last_seen = t;
                        continue;
                    }
                    let feed: Vec<String> = self.feed.names().flat_map(|r| r.first_names().map(norm_alnum)).chain(self.feed_names.iter().map(|(n, _)| n.clone())).filter(|n| !n.is_empty()).collect();
                    let killer = self.extract_killer(&lines, i).or_else(|| card_candidates(&obs.lines, rules.death_card_rect, &feed).into_iter().next());
                    self.death_seen(t, killer, Source::DeathScreen, 0.8);
                }
            }
        }

        if matches!(region, "full" | "top") {
            self.detect_ranked_screens(t, &lines, &mut out);
        }
        if region == "full" {
            if let Some(row) = parse_overview(&lines) {
                let agreed = self.overview_pending.as_ref().is_some_and(|(r, pt)| *r == row && t - pt < 10_000);
                let sent = self.overview_sent.as_ref().is_some_and(|(r, st)| *r == row && t - st < 300_000);
                if agreed && !sent {
                    self.overview_sent = Some((row.clone(), t));
                    out.push(Signal::FinalStats { t, row: row.clone() });
                }
                self.overview_pending = Some((row, t));
            }
            let known = self.own_card.filter(|(at, _)| (0..OWN_CARD_MS).contains(&(t - at))).map(|(_, x)| x);
            if let Some((x, row)) = parse_team_card(&self.player, &lines, known) {
                self.own_card = Some((t, x));
                if row != ScoreRow::default() {
                    out.push(Signal::TeamCard { t, row });
                }
            }
        }
        if region == "sb_rs" && self.scoreboard_active(t) {
            self.detect_player_rs(t, &lines, &mut out);
        }

        if region == "killfeed" {
            // Original casing: killfeed names are shown mixed-case.
            self.detect_killfeed(t, &obs.lines, &mut out);
            // The sharp pictures are of the play, never of the card.
            if let Some(n) = obs.lines.iter().find_map(card_seed).filter(|_| obs.video) {
                out.push(Signal::Seed { t, n });
            }
        }
        if Self::in_regions(&rules.chat_regions, region) {
            self.detect_chat(t, &obs.lines, &mut out);
        }
        if (region == "center" || region == "full") && lines.iter().any(|l| any_match(&self.prof.own_team_wipe, &l.text) && in_zone(Claim::TeamWipe, l)) {
            if t - self.last_own_wipe > 30_000 {
                out.push(Signal::OwnTeamWiped { t });
            }
            self.last_own_wipe = t;
        }

        if matches!(region, "killfeed" | "full" | "top") {
            if let Some(name) = detect_map(&self.prof.def.rules.maps, &lines) {
                if !(self.last_map.0 == name && t - self.last_map.1 < 60_000) {
                    out.push(Signal::Map { t, name: name.clone() });
                }
                self.last_map = (name, t);
            }
        }

        // Main-menu frames show playlist tiles with mode names: don't read those
        // as the current mode/round.
        let menu_now = region == "full" && self.detect_menu(t, &lines, &mut out);
        if (region == "full" || region == "center") && !menu_now && t - self.last_menu > 2_500 {
            self.detect_banners(t, &lines, &mut out);
        }
        if Self::in_regions(&rules.match_end_regions, region) && !menu_now {
            self.detect_match_end(t, &lines, &mut out);
        }
        // While the row-by-row read works, the full-screen read only gives the
        // team labels and cash.
        if region == "full" {
            if let Some(l) = BoardLayout::measure(&rules, &lines) {
                self.board_post = (t, l.post);
                if !l.post && !menu_now {
                    let of_100 = |x: f32| (x * 100.0).round() as i32;
                    out.push(Signal::BoardAt { t, wide: of_100(l.scale), moved: of_100(l.shift) });
                }
            }
        }
        let rows_live = self.last_rows_t > 0 && t - self.last_rows_t < 2_500;
        if region == "full" && !menu_now && rows_live {
            if count_headers(&self.prof, &lines) >= self.prof.def.rules.scoreboard_min_headers {
                self.sb_headers_seen = t;
            }
            if let Some((_, teams)) = parse_roster(&self.prof, &self.player, &lines) {
                let own_cash = own_team_cash(&self.prof, &lines).or_else(|| parse_scoreboard(&self.prof, &self.player, &lines).and_then(|r| r.team_cash));
                self.last_teams = (t, teams, own_cash);
            }
        }
        if region == "full" && !menu_now && !rows_live {
            if let Some(sig) = self.detect_scoreboard(t, &lines) {
                out.push(sig);
            }
            // After the read above, so a scoreboard's first frame counts.
            if self.scoreboard_active(t) {
                self.last_full = Some((t, lines.clone()));
            }
            if let Some((rows, teams)) = parse_roster(&self.prof, &self.player, &lines) {
                let own_cash = parse_scoreboard(&self.prof, &self.player, &lines).and_then(|r| r.team_cash);
                self.last_teams = (t, teams.clone(), own_cash);
                if t - self.last_roster >= 2_000 {
                    self.last_roster = t;
                    self.rough_board = Some(Signal::Roster { t, rows, teams });
                }
            }
        }

        // Death state clears once the death screen has been gone a while.
        if self.dead && t - self.dead_last_seen > DEATH_CLEAR_MS && t - self.dead_since > DEAD_MIN_MS {
            self.dead = false;
        }

        self.feed_names.retain(|(_, ts)| t - *ts < FEED_NAMES_MS);
        self.chat_seen.retain(|(_, ts)| t - *ts < 60_000);
        self.popup_seen.retain_mut(|p| {
            p.up = t - p.last < POPUP_MEMORY_MS;
            p.up || (p.key.is_empty() && t - p.waits < POPUP_MEMORY_MS)
        });

        out.extend(self.flush(t));
        out
    }

    /// The rank panel has gone: what it settled on, if anything.
    fn rs_panel_over(&mut self) -> Option<Signal> {
        let reads = std::mem::take(&mut self.rs_reads);
        let t = reads.last()?.0;
        let (base, perf, rs) = settle_rs_panel(&reads.iter().map(|r| r.1).collect::<Vec<_>>());
        (base.is_some() || perf.is_some() || rs.is_some()).then_some(Signal::RsUpdate { t, base, perf, rs })
    }

    /// The rewards table has gone: the amounts its reads agree on, if they are
    /// spaced as a table's are (a dim one can be cut the same way every time).
    fn rewards_over(&mut self) -> Option<Signal> {
        let reads = std::mem::take(&mut self.rewards.1);
        let skill = self.rewards.2.take();
        let rows: [Option<i32>; 6] = std::array::from_fn(|i| whole_amount(&reads[i]));
        let known: Vec<(i32, i32)> = rows.iter().enumerate().filter_map(|(i, v)| Some((i as i32, (*v)?))).collect();
        let spaced = known.windows(2).all(|w| (REWARD_STEP.0..=REWARD_STEP.1).contains(&((w[0].1 - w[1].1) / (w[1].0 - w[0].0))));
        let table = vec![rows[0], rows[1], rows[2], rows[3], rows[4], rows[4], rows[5], rows[5]];
        (!known.is_empty() && spaced).then_some(Signal::RankedTable { t: self.rewards.0, table, skill })
    }

    /// Emit pending elim/death candidates older than the merge hold. Pass
    /// `i64::MAX` to flush everything (end of session).
    pub fn flush(&mut self, now: i64) -> Vec<Signal> {
        let mut ready = Vec::new();
        if now == i64::MAX {
            ready.extend(self.rough_board.take());
            // The read is over: every kill-feed row still open has left.
            let step = self.feed.finish();
            self.feed_step(step, &mut ready);
            ready.extend(self.rs_panel_over());
            ready.extend(self.rewards_over());
        }
        // Your line read into one up for long: its elim has that one's time until the
        // next pictures show it is a new line, and waits for them.
        const NEXT_READS_MS: i64 = 3_000;
        let tracks = &self.feed.tracks;
        let read_just_now = |s: &Signal| matches!(s, Signal::Elim { t, source: Source::Killfeed, .. } if tracks.iter().any(|tr| tr.first == *t && tr.reads.iter().find(|r| r.mine.is_some()).is_some_and(|r| now - r.t < NEXT_READS_MS)));
        let mut keep = Vec::new();
        for p in self.pending.drain(..) {
            if now == i64::MAX || now - p.sig.t() >= MERGE_HOLD_MS && !read_just_now(&p.sig) {
                ready.push(p.sig);
            } else {
                keep.push(p);
            }
        }
        self.pending = keep;
        ready.sort_by_key(|s| s.t());
        ready
    }

    // ---------------------------------------------------------------- popups

    /// A pop-up that isn't yours: dead, you watch a teammate and see his
    /// ("ELIMINATED KOU_ZKUN" for his kill, Skyway 2026-12-01). While the bar
    /// shows that you watch, every pop-up is his: so in all 37 of theirs
    /// sorted by eye, and none of your 566 stood within 2 s of it (20 games,
    /// 2026-12-22). Where only the centre is read (the close look for
    /// assists) nobody sees the bar: the height it pushes the title to tells
    /// that you are dead, and one with no score line of yours under it, which
    /// the game draws only for you, can't be told and counts for nothing.
    fn teammates_pop_up(&self, t: i64, l: &OcrLine) -> bool {
        let near = |x: Option<i64>| x.is_some_and(|x| (t - BAR_MS..=t).contains(&x));
        if near(self.full_read) { near(self.watched) } else { TITLE_PLACE.contains(&l.words[0].y) && l.words[0].y < DEAD_TITLE_Y && l.paid != Some(true) }
    }

    fn detect_popups(&mut self, t: i64, lines: &[OcrLine]) {
        self.detect_popup_lines(t, lines);
        // "DOUBLE ELIMINATION", "TRIPLE …": that many kills in this streak,
        // though the header may still name only the first (Las Vegas
        // 2026-12-05 13:50, round 1, 11:07: Gmisszv's kill under
        // bmavjrills's name, his feed row unread). Kills short of the count
        // are added unnamed; a feed row read later joins one.
        let level = lines.iter().filter(|l| in_zone(Claim::ElimPopup, l)).filter_map(|l| multi_elim_level(&l.text)).max();
        if let Some(n) = level {
            self.recent_elims.retain(|(x, _)| t - x <= MULTI_ELIM_MS);
            // A kill can be here twice, from its pop-up and from its row.
            let of = |from: Source| self.recent_elims.iter().filter(|(_, s)| *s == from).count();
            let mut have = of(Source::Popup).max(of(Source::Killfeed));
            while have < n {
                self.pending.push(Pending { sig: Signal::Elim { t, victim: None, source: Source::Popup, confidence: 0.6 } });
                self.recent_elims.push((t, Source::Popup));
                have += 1;
            }
        }
    }

    /// Whether a pop-up of yours read at `t` is a new one: one pop-up is one
    /// event, however many pictures show it. It is told by its title, a new
    /// one for each event: by its name, and where the name wasn't read by
    /// its place, when the running total went up with it (Las Vegas
    /// 2026-12-05 18:50, R2 3:07: "ASSIST" with RK1's name unread, right
    /// after MGPTB's). A score line with no title read is the pop-up on
    /// screen. Names alike are one title too, unless it moved and the total
    /// went up ("SHADOW", then "SHADE"). (Two names in one place may be one title read badly: told
    /// where the names are matched to players, `session::one_event_per_title`.)
    ///
    /// Titles queue, score lines don't: each title stands about 3 s, and one
    /// that waited for others comes when its score line has gone. So a title
    /// with no score line of its own under it (`paid`) is that of the score
    /// line that has waited longest, for as long as titles stood in its way
    /// (Bernal 2026-12-22 21:22, 35:29: "REVIVE +950" under ELIMINATED
    /// PABBI-RUZO, then TEAM WIPE, then "REVIVE DECKPZATB" alone at 35:33,
    /// two revives). With a score line of its own it is a new event.
    fn new_pop_up(&mut self, t: i64, kind: &'static str, name: &str, at: TitleAt, paid: bool) -> bool {
        let key = norm_alnum(name);
        let is = |p: &PopUp| {
            let moved = p.at.same_place(&at) == Some(false);
            p.up && p.kind == kind
                && if key.is_empty() {
                    !(moved && at.more_than(&p.at))
                } else if p.key.is_empty() {
                    !moved && t - p.first <= TITLE_WAIT_MS
                } else {
                    // (Read in part, in the same place, it is that name too:
                    // "SIRZ" of GILGOZXUSSIRZ, Skyway 2026-12-24 22:22, R1
                    // 4:14, one revive counted twice.)
                    let part = key.chars().count() >= 3 && p.key.contains(&key) && p.at.same_place(&at) == Some(true);
                    part || (name_similarity(&p.key, &key) >= 0.5 && !(moved && at.more_than(&p.at)))
                }
        };
        let waited = |p: &PopUp| !paid && !key.is_empty() && p.kind == kind && p.key.is_empty() && p.at.same_place(&at) != Some(false);
        let Some(i) = self.popup_seen.iter().rposition(is).or_else(|| self.popup_seen.iter().position(waited)) else {
            self.popup_seen.push(PopUp { kind, key, at, first: t, last: t, waits: t, up: true });
            return true;
        };
        let p = &mut self.popup_seen[i];
        if at.word.is_some() || at.name.is_some() {
            p.at.add(&at);
        }
        (p.last, p.up) = (t, true);
        if p.key.is_empty() && !key.is_empty() {
            p.key = key;
            let first = p.first;
            let unnamed = self.pending.iter_mut().find_map(|x| match &mut x.sig {
                Signal::Assist { t, name: n @ None } if kind == "assist" && *t == first => Some(n),
                Signal::Revive { t, name: n @ None } if kind == "revive" && *t == first => Some(n),
                Signal::Elim { t, victim: n @ None, source: Source::Popup, .. } if kind == "elim" && *t == first => Some(n),
                _ => None,
            });
            if let Some(n) = unnamed {
                *n = Some(name.to_string());
            }
        }
        false
    }

    fn detect_popup_lines(&mut self, t: i64, lines: &[OcrLine]) {
        let title_y = (0..lines.len()).find(|&i| popup_title(lines, i).is_some()).map_or(TITLE_Y, |i| lines[i].words[0].y);
        // The newest score line's number, and a title of which only the word
        // was read.
        let total = lines
            .iter()
            .filter(|o| in_zone(Claim::ElimPopup, o) && (title_y + 0.02..title_y + OLD_SCORE_ROW).contains(&o.words[0].y))
            .flat_map(|o| &o.words)
            .filter_map(|w| w.text.trim_start_matches('+').parse::<i64>().ok())
            .max();
        let word_only = |kind: &str| {
            let word = lines.iter().filter(|o| in_zone(Claim::ElimPopup, o) && TITLE_PLACE.contains(&o.words[0].y)).flat_map(|o| &o.words).find(|w| title_word(&w.text) == Some(kind)).and_then(title_edge);
            TitleAt { word, total, ..Default::default() }
        };
        // Whether the newest score line is that kind's.
        let paid = |kind: &str| {
            let word = match kind {
                "elim" => "ELIMINATION",
                "revive" => "REVIVE",
                _ => "ASSIST",
            };
            let newest = |o: &&OcrLine| in_zone(Claim::ElimPopup, o) && (title_y + 0.02..title_y + OLD_SCORE_ROW).contains(&o.words[0].y);
            lines.iter().filter(newest).flat_map(|o| &o.words).any(|w| w.rgb.is_some_and(crate::ocr::is_score_yellow) && w.text.contains(word))
        };
        // A title on screen, by a name's colour or a bonus's yellow ("BONUS",
        // "BOWS" as read), its word read or not: the ones after it wait.
        let stands = |l: &OcrLine| title_line(l) && l.words.iter().any(|w| w.rgb.is_some_and(|c| crate::ocr::is_score_yellow(c) || crate::ocr::is_team_colour(c)));
        if lines.iter().any(stands) {
            self.popup_seen.iter_mut().for_each(|p| p.waits = t);
        }
        for (i, l) in lines.iter().enumerate() {
            let text = &l.text;
            if self.teammates_pop_up(t, l) {
                continue;
            }
            // Score lines stack, the newest just under the title: one lower
            // down is an older event's, read when its own pop-up showed (a
            // TEAM WIPE BONUS over the "ELIMINATION" before it).
            if in_zone(Claim::ElimPopup, l) && l.words.first().is_some_and(|w| w.y >= title_y + OLD_SCORE_ROW) {
                continue;
            }
            // The header names who: every read is kept, for the report to
            // pair with your kill or revive (`crate::pairing`).
            // One read without its word, where another kind's title stands, is
            // that title: the score line under it is the next event's.
            let head = popup_head(lines, i).filter(|h| h.at.word.is_some() || !self.popup_seen.iter().any(|p| p.up && p.kind != h.kind && !p.key.is_empty() && p.at.same_place(&h.at) == Some(true)));
            let titled = head.as_ref().map(|h| TitleAt { total, ..h.at });
            // An elimination by its own title word, however it was read
            // ("ELIMINAT?D SIGRID", Monaco 2026-12-04 17:16, R1 6:41).
            let elim_title = head.as_ref().filter(|h| h.kind == "elim" && h.at.word.is_some()).map(|h| h.name.clone());
            if let Some(PopUpTitle { kind, name, letters, .. }) = head {
                let at = titled.unwrap_or_default();
                if self.player.is_empty() || name_similarity(&self.player, &name) < self.prof.def.name_similarity {
                    // (An elimination's is told below, with your own name.)
                    if kind == "revive" && self.new_pop_up(t, kind, &name, at, paid(kind)) {
                        self.pending.push(Pending { sig: Signal::Revive { t, name: Some(name.clone()) } });
                    }
                    if kind == "assist" && self.new_pop_up(t, kind, &name, at, paid(kind)) {
                        self.pending.push(Pending { sig: Signal::Assist { t, name: Some(name.clone()) } });
                    }
                    self.pending.push(Pending { sig: Signal::PopupHead { t, kind: kind.into(), name, letters, video: self.video, at } });
                }
            }
            if (elim_title.is_some() || any_match(&self.prof.elim_popup, text)) && !any_match(&self.prof.elim_popup_exclude, text) && in_zone(Claim::ElimPopup, l) {
                // The real popup is two lines: "ELIMINATED <victim>" (stylised,
                // often misread) over "ELIMINATION +250" (the score line, which
                // never names anyone).
                let victim = if text.starts_with("ELIMINATION") {
                    None
                } else {
                    let _ = i;
                    clean_name(&strip_keywords(text, &["YOU ELIMINATED", "ELIMINATED"])).filter(|v| plausible_name(v)).or(elim_title.filter(|v| name_shaped(v)))
                };
                if !self.player.is_empty() {
                    if let Some(v) = &victim {
                        if name_similarity(&self.player, v) >= self.prof.def.name_similarity {
                            continue; // our own name: not an elim popup
                        }
                    }
                }
                let at = titled.unwrap_or_else(|| word_only("elim"));
                if !self.new_pop_up(t, "elim", victim.as_deref().unwrap_or_default(), at, paid("elim")) {
                    continue;
                }
                self.add_elim(t, victim, Source::Popup, 0.7);
            }
            // With no title read, a score line of its own tells: in the
            // pop-up's place and yellow. A white "REVIVE" is the marker the
            // game draws over a downed teammate (Las Vegas 2026-12-05 12:55,
            // R1 4:46), and "GETTING REVIVED" shows higher up while you are
            // down (Las Vegas 2026-12-05 13:50, R2 4:07).
            let scored = |k: &str| in_zone(Claim::ElimPopup, l) && l.words.iter().any(|w| w.text.contains(k) && w.rgb.is_some_and(crate::ocr::is_score_yellow));
            if any_match(&self.prof.assist_popup, text) && scored("ASSIST") && self.new_pop_up(t, "assist", "", word_only("assist"), true) {
                self.pending.push(Pending { sig: Signal::Assist { t, name: None } });
            }
            if any_match(&self.prof.revive_popup, text) && !any_match(&self.prof.revive_popup_exclude, text) && scored("REVIVE") && self.new_pop_up(t, "revive", "", word_only("revive"), true) {
                self.pending.push(Pending { sig: Signal::Revive { t, name: None } });
            }
        }
    }

    fn extract_killer(&self, lines: &[OcrLine], i: usize) -> Option<String> {
        // The killer's clan tag sits in a box before the name: never the
        // name (Skyway 2026-12-04 22:23, 2:47: "ELIMINATED BY: [ATUFK]
        // GILGOZXUSSIRZ" read "by ATUFK"). A tag read alone has the name
        // beside it, read as a line of its own on the same row.
        let after_tag = |s: &str, cur: &OcrLine, next: Option<&OcrLine>| -> Option<String> {
            let next = next.filter(|n| (n.cy() - cur.cy()).abs() < 0.015 && n.words.first().zip(cur.words.last()).is_some_and(|(a, b)| a.x > b.x));
            let s = s.rsplit(']').next().unwrap_or(s).trim();
            let words: Vec<&str> = s.split_whitespace().collect();
            let tag_like = |w: &str| {
                let a: String = w.chars().filter(|c| c.is_alphanumeric()).collect();
                (3..=6).contains(&a.chars().count()) && a.chars().all(|c| c.is_uppercase() || c.is_ascii_digit())
            };
            if words.len() >= 2 && tag_like(words[0]) && words[1].chars().filter(|c| c.is_alphanumeric()).count() >= 3 {
                return clean_name(&words[1..].join(" "));
            }
            if words.len() <= 1 && words.first().is_none_or(|w| tag_like(w)) {
                if let Some(n) = next.and_then(|n| clean_name(&n.text)).filter(|n| plausible_name(n)) {
                    return Some(n);
                }
            }
            clean_name(s)
        };
        if let Some(c) = self.prof.death_killer.captures(&lines[i].text) {
            if let Some(m) = c.get(1) {
                return after_tag(m.as_str(), &lines[i], lines.get(i + 1));
            }
        }
        // "ELIMINATED BY" on one line, name on the next
        let head = lines[i].text.trim_end_matches(':').trim_end();
        if head.ends_with(" BY") || head == "ELIMINATED BY" {
            if let Some(n) = lines.get(i + 1) {
                return after_tag(&n.text, n, lines.get(i + 2));
            }
        }
        None
    }

    // -------------------------------------------------------------- killfeed

    fn detect_killfeed(&mut self, t: i64, lines: &[OcrLine], out: &mut Vec<Signal>) {
        // Real format: "[TAG] Killer <weapon icon> > [TAG] Victim". Windows OCR
        // splits rows into pieces, so rebuild rows from word positions, then
        // split at the ">" separator. Revives use the same format with a
        // revive icon (`feedicon`).
        let video = self.video;
        let reads: Vec<FeedRead> = regroup_rows(lines).iter().filter_map(|row| self.feed_read(t, row)).map(|r| FeedRead { video, ..r }).collect();
        if std::env::var("FR_FEED_DEBUG").is_ok() {
            eprintln!("feed {t}: {}", reads.iter().map(|r| format!("[{:.3} {:?} > {:?}{}]", r.cy, r.killer, r.victim, if r.mine.is_some() { " mine" } else { "" })).collect::<Vec<_>>().join(" "));
        }
        for r in &reads {
            for n in r.first_names().map(norm_alnum) {
                if n.is_empty() {
                    continue;
                }
                match self.feed_names.iter_mut().find(|(k, _)| *k == n) {
                    Some(e) => e.1 = t,
                    None => self.feed_names.push((n, t)),
                }
            }
        }
        // Which rows are new events and which were read before: their place
        // in the feed's stack decides (`feedstack`).
        let step = self.feed.picture(t, reads);
        self.feed_step(step, out);
    }

    /// The events of one kill-feed picture: your rows' elims, deaths and
    /// revives as soon as a row is known, and every row that left the feed
    /// as one kill-feed entry (with its names as read best).
    fn feed_step(&mut self, step: crate::feedstack::Step, out: &mut Vec<Signal>) {
        self.pending.retain(|p| !matches!(&p.sig, Signal::Elim { t, victim: Some(v), source: Source::Killfeed, .. } if step.taken_back.iter().any(|(at, n)| at == t && n == v)));
        let mut seen = Vec::new();
        for j in step.read {
            if seen.contains(&j) {
                continue;
            }
            seen.push(j);
            let tr = self.feed.tracks[j].clone();
            self.feed.tracks[j].mine_done = self.my_row(&tr);
        }
        for mut tr in step.done.into_iter().filter(|tr| !tr.name_plate()) {
            if tr.mine_done.is_none() {
                tr.mine_done = self.my_row(&tr);
            }
            out.extend(feed_kill(&tr, &|n| self.feed.knows(n)));
        }
    }

    /// Each kill-feed row of one picture as read, with the words of its
    /// killer and victim sides, split as `feed_read` splits them (dev tools:
    /// grading and scoring single pictures; reads nothing new).
    pub fn feed_rows(&self, t: i64, lines: &[OcrLine]) -> Vec<(FeedRead, Vec<OcrWord>, Vec<OcrWord>)> {
        regroup_rows(lines)
            .into_iter()
            .filter_map(|row| {
                let r = self.feed_read(t, &row)?;
                let (left, right) = match victim_only(&row.words) {
                    Some(right) => (Vec::new(), right),
                    None => split_at_arrow(&row.words).or_else(|| split_at_icon_gap(&row.words)).unwrap_or_else(|| (Vec::new(), row.words.clone())),
                };
                Some((r, left, right))
            })
            .collect()
    }

    /// One kill-feed row as read: the names either side of the arrow (an
    /// empty killer: nothing before it), their colours, and whether it's
    /// your row.
    fn feed_read(&self, t: i64, row: &OcrLine) -> Option<FeedRead> {
        let cy = row.cy();
        // "?": the reader saw a killer's name it couldn't read.
        let unread = row.words.iter().take_while(|w| !w.text.contains('>')).find(|w| w.text == UNREAD_KILLER);
        let nobody = row.words.iter().any(|w| w.text == NO_KILLER);
        let placed = ends_at_edge(&row.words);
        let (unknown, unknown_icon) = (unread.map(|w| w.rgb.unwrap_or([0, 0, 0])), unread.and_then(|w| w.icon));
        // "> Victim" with nothing before the arrow: a self-elimination
        // (zipline into the void, own explosives), or a killer's name OCR
        // missed: only a row that stays killer-less is a self-elimination.
        if let Some(right) = victim_only(&row.words) {
            if let Some((victim, victim_rgb)) = side_name(&right, placed).filter(|(_, rgb)| rgb.is_some()) {
                return Some(FeedRead { t, killer: String::new(), victim, killer_rgb: None, victim_rgb, killer_clear: None, victim_clear: side_clear(&right), again: (false, by_second_look(&right)), unknown, nobody, bare: None, icon: unknown_icon, cy, wide: None, mine: None, video: false });
            }
        }
        // The same with the skull and arrow not read at all: a name alone at
        // the feed's right edge, where every row's victim ends (Quick Cash
        // 2026-12-04 17:16, 10:04: only "HotGerere" read of "skull >
        // [ATUFK] HotGerere"). A killer's name ends well before it.
        let Some((left, right)) = split_at_arrow(&row.words).or_else(|| split_at_icon_gap(&row.words)) else {
            if let Some(r) = self.no_victim(t, row) {
                return Some(r);
            }
            let named: Vec<&OcrWord> = row.words.iter().filter(|w| !is_icon_noise(&w.text) && !crate::text::is_distance(w.text.trim())).collect();
            let edge = named.iter().map(|w| w.x + w.w).fold(0.0f32, f32::max) >= FEED_RIGHT_EDGE;
            if !named.is_empty() && edge && !row.text.contains('>') {
                let ws: Vec<OcrWord> = named.into_iter().cloned().collect();
                if let Some((victim, victim_rgb)) = side_name(&ws, placed).filter(|(v, rgb)| rgb.is_some_and(crate::ocr::is_team_colour) && v.chars().filter(|c| c.is_alphanumeric()).count() >= 3) {
                    let bare = (unread.is_none() && !nobody).then(|| ws.iter().map(|w| w.x + w.w).fold(0.0f32, f32::max));
                    return Some(FeedRead { t, killer: String::new(), victim, killer_rgb: None, victim_rgb, killer_clear: None, victim_clear: side_clear(&ws), again: (false, by_second_look(&ws)), unknown, nobody, bare, icon: unknown_icon, cy, wide: None, mine: None, video: false });
                }
            }
            return None;
        };
        // The icon sits right of the killer's name.
        let icon = left.iter().rev().find_map(|w| w.icon);
        let mine = self.mine_of(&left, &right, icon, placed);
        match (side_name(&left, placed), side_name(&right, placed)) {
            // Killfeed names are always in team colours; HUD text that strays
            // into the region (map info, scoreboard headers) is white/grey.
            (Some((killer, killer_rgb)), Some((victim, victim_rgb))) if killer_rgb.is_some() || victim_rgb.is_some() => {
                Some(FeedRead { t, killer, victim, killer_rgb, victim_rgb, killer_clear: side_clear(&left), victim_clear: side_clear(&right), again: (by_second_look(&left), by_second_look(&right)), unknown: None, nobody: false, bare: None, icon, cy, wide: feed_width(&left, &right), mine, video: false })
            }
            _ => {
                self.no_victim(t, row)
            }
        }
    }

    /// A killer in a team's colour with the row's icon right of it, and no name
    /// read after that: someone went down, who isn't known (an empty victim).
    fn no_victim(&self, t: i64, row: &OcrLine) -> Option<FeedRead> {
        let i = row.words.iter().rposition(|w| w.icon.is_some() && w.text != UNREAD_KILLER)?;
        let (left, right) = row.words.split_at(i + 1);
        let coloured = |w: &OcrWord| w.rgb.is_some_and(crate::ocr::is_team_colour) && w.text.chars().any(char::is_alphanumeric);
        if right.iter().any(coloured) {
            return None;
        }
        // A victim's name with a marker of the view read as the icon (SYS$HORIZON
        // 2026-12-26 16:11, Match 1, 9:30: "MarZepBmek", "52m" beside it).
        if left.iter().filter(|w| coloured(w)).any(|w| w.x + w.w > KILLER_ENDS) {
            return None;
        }
        let (killer, killer_rgb) = side_name(left, false).filter(|(_, rgb)| rgb.is_some_and(crate::ocr::is_team_colour))?;
        Some(FeedRead { t, killer, killer_rgb, killer_clear: side_clear(left), again: (by_second_look(left), false), icon: row.words[i].icon, cy: row.cy(), ..Default::default() })
    }

    /// Your own row: you eliminated them, they eliminated you, or a revive.
    /// The icon says which; where it can't be judged, both names in your
    /// team's colour are taken as a revive (a team kill there is missed).
    fn mine_of(&self, left: &[OcrWord], right: &[OcrWord], icon: Option<FeedIcon>, placed: bool) -> Option<Mine> {
        if self.player.is_empty() {
            return None;
        }
        let thr = self.prof.def.name_similarity;
        let lw: Vec<&str> = left.iter().map(|w| w.text.as_str()).collect();
        let rw: Vec<&str> = right.iter().map(|w| w.text.as_str()).collect();
        let (ls, li, lj) = best_name_match(&self.player, &lw);
        let (rs, ri, rj) = best_name_match(&self.player, &rw);
        if (ls < thr && rs < thr) || (ls >= thr && rs >= thr) {
            return None;
        }
        let player_is_killer = ls >= thr && ls > rs;
        let (me, mi, mj, other) = if player_is_killer { (left, li, lj, right) } else { (right, ri, rj, left) };
        let (other_name, other_rgb) = side_name(other, placed)?;
        let other_name = other_name.to_uppercase();
        // Colour of your name itself (not a grey club-tag box before it).
        let my_rgb = me.get(mi..mj).and_then(|ws| ws.iter().find_map(|w| w.rgb)).or_else(|| me.iter().filter_map(|w| w.rgb).find(|c| crate::text::hsv(*c).1 > 0.3));
        // Your team is blue: your name in another team's colour is somebody else who has the
        // same one (your number, "#1234", is never in the feed). Only once it was read in blue:
        // nobody has tried the game's Colorblind Mode, and there it may be another colour for
        // all of your rows. A colour that wasn't read says nothing.
        match my_rgb.filter(|c| crate::ocr::is_team_colour(*c)).and_then(crate::lobby::slot_for) {
            Some(s) if s == crate::lobby::OWN_SLOT => self.own_blue.set(true),
            Some(_) if self.own_blue.get() => return None,
            _ => {}
        }
        let revive = icon.map_or_else(|| matches!((my_rgb, other_rgb), (Some(a), Some(b)) if same_team_colour(a, b)), |i| i == FeedIcon::Revive);
        Some(match (player_is_killer, revive) {
            (true, true) => Mine::Revived,
            (true, false) => Mine::Elim(other_name),
            (false, true) => Mine::RevivedBy(other_name),
            (false, false) => Mine::Death(other_name),
        })
    }

    /// Your row's event, once per row, from when the row was first seen:
    /// later reads of the same row only make it surer (and may read the
    /// other name better), except that a row taken as a revive before its
    /// icon showed a kill is that kill. Returns the event made.
    fn my_row(&mut self, tr: &FeedTrack) -> Option<Mine> {
        let Some(kind) = tr.mine().cloned() else { return tr.mine_done.clone() };
        // An event made stays made (`session` weighs it against the row).
        if kind.is_revive() && tr.mine_done.as_ref().is_some_and(|m| !m.is_revive()) {
            return tr.mine_done.clone();
        }
        let name = tr.mine_name(&|n| self.feed.knows(n)).unwrap_or_default();
        let mine_reads = tr.reads.iter().filter(|r| r.mine.is_some()).count();
        let killer = matches!(kind, Mine::Elim(_));
        match tr.mine_done.as_ref().filter(|m| kind.is_revive() || !m.is_revive()) {
            None => {
                let conf = if mine_reads >= 2 { KILLFEED_REREAD } else { KILLFEED_ONE_READ };
                match &kind {
                    Mine::Elim(_) => self.add_elim(tr.first, Some(name.clone()), Source::Killfeed, conf),
                    Mine::Death(_) => self.death_seen(tr.first, Some(name.clone()), Source::Killfeed, conf),
                    Mine::RevivedBy(_) => self.revive_row(tr.first),
                    Mine::Revived => {}
                }
            }
            Some(old) => {
                // Read again: a row read once may be two rows run together
                // mid-animation; a row read again is there.
                if matches!(kind, Mine::Elim(_) | Mine::Death(_)) && tr.reads.last().is_some_and(|r| r.mine.is_some()) {
                    if old.name() != name {
                        self.rename(killer, old.name(), &name);
                    }
                    self.reread(killer, &name);
                }
            }
        }
        Some(match kind {
            Mine::Elim(_) => Mine::Elim(name),
            Mine::Death(_) => Mine::Death(name),
            Mine::RevivedBy(_) => Mine::RevivedBy(name),
            Mine::Revived => Mine::Revived,
        })
    }

    fn detect_chat(&mut self, t: i64, lines: &[OcrLine], out: &mut Vec<Signal>) {
        for l in lines {
            let upper = l.text.to_uppercase();
            for (kind, rs) in [(crate::lobby::ChatKind::Left, &self.prof.chat_left), (crate::lobby::ChatKind::Joined, &self.prof.chat_joined)] {
                let Some(m) = rs.iter().find_map(|r| r.find(&upper)) else { continue };
                // Name: the text before the phrase, minus a [CLUB] tag.
                // (A letter can take another number of bytes as a capital: the
                // place found in the capitals is counted off letter by letter.)
                let mut capitals = 0;
                let cut = l.text.char_indices().find(|(_, c)| {
                    let there = capitals >= m.start();
                    capitals += c.to_uppercase().map(char::len_utf8).sum::<usize>();
                    there
                });
                let before = l.text[..cut.map_or(l.text.len(), |(i, _)| i)].trim();
                let before = before.rsplit(']').next().unwrap_or(before).trim();
                let Some(name) = clean_name(before).filter(|n| name_shaped(n)) else { continue };
                let key = format!("{kind:?}:{}", norm_alnum(&name));
                if self.chat_seen.iter().any(|(k, _)| name_similarity(k, &key) >= 0.8) {
                    continue;
                }
                self.chat_seen.push((key, t));
                out.push(Signal::Chat { t, kind, name });
            }
        }
    }

    // ------------------------------------------------------ merge + pending

    /// Your elim as one source showed it. A pop-up and a kill-feed row are
    /// joined later, once the board has settled the names
    /// (`session::join_pop_ups`): as read, one name can differ too much
    /// ("JUZR.A" for Juzr.LE).
    fn add_elim(&mut self, t: i64, victim: Option<String>, source: Source, conf: f32) {
        self.pending.push(Pending { sig: Signal::Elim { t, victim, source, confidence: conf } });
        self.recent_elims.push((t, source));
    }

    /// Your killfeed row read again while its elim or death is still held:
    /// a row read once may be two rows run together mid-animation (Bernal:
    /// your name from the revive row under "caegj > ZAR.JADDAM"); a row read
    /// again is there. The calibration disputes the least sure first.
    fn reread(&mut self, killer: bool, name: &str) {
        for p in &mut self.pending {
            match &mut p.sig {
                Signal::Elim { victim: Some(v), source: Source::Killfeed, confidence, .. } if killer && name_similarity(v, name) >= 0.6 => {
                    *confidence = confidence.max(KILLFEED_REREAD);
                }
                Signal::Death { killer: Some(k), source: Source::Killfeed, confidence, .. } if !killer && name_similarity(k, name) >= 0.6 => {
                    *confidence = confidence.max(KILLFEED_REREAD);
                }
                _ => {}
            }
        }
    }

    /// A killfeed row of a teammate reviving the player (once per row).
    fn revive_row(&mut self, t: i64) {
        // A revive takes a few seconds: a "+" row right after the death is
        // someone else's (or a misread).
        if self.dead_since > 0 && t - self.dead_since >= REVIVE_MIN_MS {
            self.revived_at = t;
            self.dead = false;
            self.respawn_timer = None;
        }
    }

    /// Your row read better on a later read (a faded "Cku" first, then
    /// "Cepucm"): the held elim or death takes the better name.
    fn rename(&mut self, killer: bool, old: &str, new: &str) {
        for p in &mut self.pending {
            match &mut p.sig {
                Signal::Elim { victim: Some(v), source: Source::Killfeed, .. } if killer && v == old => *v = new.to_string(),
                Signal::Death { killer: Some(k), source: Source::Killfeed | Source::Merged, .. } if !killer && k == old => *k = new.to_string(),
                _ => {}
            }
        }
    }

    fn death_seen(&mut self, t: i64, killer: Option<String>, source: Source, conf: f32) {
        if self.dead && t - self.dead_last_seen > DEATH_CLEAR_MS && t - self.dead_since > DEAD_MIN_MS {
            self.dead = false;
        }
        if self.dead && self.revived_at > self.dead_since {
            self.dead = false;
        }
        let revived_at = self.revived_at;
        // Merge into a recent pending death (screen persists, killfeed lags),
        // unless the player was revived in between.
        for p in &mut self.pending {
            if let Signal::Death { t: pt, killer: pk, source: ps, confidence } = &mut p.sig {
                let revive_between = revived_at > (*pt).min(t) && revived_at <= (*pt).max(t);
                if (t - *pt).abs() <= DEATH_MERGE_WINDOW_MS && !revive_between {
                    if pk.is_none() && killer.is_some() {
                        *pk = killer.clone();
                    }
                    if *ps != source && *ps != Source::Merged {
                        *ps = Source::Merged;
                        *confidence = (confidence.max(conf) + 0.15).min(1.0);
                    }
                    self.dead = true;
                    self.dead_last_seen = t;
                    return;
                }
            }
        }
        if self.dead {
            // Still on the same death (already emitted).
            self.dead_last_seen = t;
            return;
        }
        self.dead = true;
        self.dead_last_seen = t;
        self.dead_since = t;
        self.pending.push(Pending { sig: Signal::Death { t, killer, source, confidence: conf } });
    }

    // ---------------------------------------------------- banners and modes

    fn detect_banners(&mut self, t: i64, lines: &[OcrLine], out: &mut Vec<Signal>) {
        for l in lines {
            let first = l.words.first();
            let header = first.map(|w| w.x < 0.12 && w.y < 0.1).unwrap_or(false);
            let skip_banner = l.text.contains('/') || l.text.contains("RESULT") || l.text.contains("ROUNDS") || l.text.contains(':')
                || (l.text.contains("FINAL") && !header);
            for r in self.prof.round_banner.iter().filter(|_| !skip_banner) {
                if let Some(c) = r.captures(&l.text) {
                    let g = c.get(1).map(|m| m.as_str().to_string()).unwrap_or_default();
                    let (label, number) = match g.parse::<u8>() {
                        Ok(n) => (format!("Round {n}"), Some(n)),
                        Err(_) => (title_case(&g), None),
                    };
                    if !(self.last_round.0 == label && t - self.last_round.1 < 60_000) {
                        out.push(Signal::RoundBanner { t, label: label.clone(), number });
                    }
                    self.last_round = (label, t);
                    break;
                }
            }
            // Mode names also appear in progress/button text on summary screens
            // ("WORLD TOUR BADGE: 14/24", "PLAY AGAIN - QUICK CASH"): ignore those.
            // A character select title starts with the round ("KNOCKOUT ROUND 2
            // CASHOUT (BOTS)"): its digit is not progress text.
            let u = ROUND_HEADING.replace(&l.text, "");
            let u = u.as_ref();
            // The home screen's selected-playlist box (bottom right, above
            // "CHANGE GAMEMODE") and recent menu frames: what you might queue
            // for, not what you're playing.
            let playlist_box = l.words.first().is_some_and(|w| w.x > 0.68 && w.y > 0.74 && w.y < 0.88);
            let in_menu = t - self.last_menu < 5_000;
            let noisy = playlist_box || in_menu || u.contains(':') || u.chars().any(|c| c.is_ascii_digit() && !u.contains("CA5H")) || ["BADGE", "SCORE", "PLAY AGAIN", "CHANGE", "LEADERBOARD"].iter().any(|k| u.contains(k));
            let mode = if noisy { None } else { self
                .prof
                .tournament_mode
                .iter()
                .find_map(|r| r.find(&l.text).map(|m| (m.as_str().to_string(), true)))
                .or_else(|| self.prof.other_mode.iter().find_map(|r| r.find(&l.text).map(|m| (m.as_str().replace("CA5H", "CASH"), false)))) };
            if let Some((name, tournament)) = mode {
                let name = canonical_mode(&name);
                if !(self.last_mode.0 == name && t - self.last_mode.1 < 60_000) {
                    out.push(Signal::Mode { t, name: name.clone(), tournament });
                }
                self.last_mode = (name, t);
            }
        }
    }

    /// Ranked screens: the round-intro RS table, the final placement, and the
    /// menu's rank-score readout.
    fn detect_ranked_screens(&mut self, t: i64, lines: &[OcrLine], out: &mut Vec<Signal>) {
        // Final placement: "2ND PLACE IN THE TOURNAMENT" (often "2NDPUCINWfTOURNAMfNT").
        for l in lines {
            let n: String = l.text.chars().filter(|c| c.is_alphanumeric()).collect();
            let tourn = ["TOURN", "MFNT", "PLAC", "PUCIN"].iter().any(|k| n.contains(k));
            if !tourn || n.len() < 8 {
                continue;
            }
            let b = n.as_bytes();
            if b[0].is_ascii_digit() && (b'1'..=b'8').contains(&b[0]) && (n[1..].starts_with("ST") || n[1..].starts_with("ND") || n[1..].starts_with("RD") || n[1..].starts_with("TH")) {
                let place = b[0] - b'0';
                if t - self.last_place_t > 60_000 {
                    out.push(Signal::Placement { t, place });
                }
                self.last_place_t = t;
            }
        }
        // RS table: values under the "RS REWARDS" header, top to bottom.
        if let Some(h) = lines.iter().find(|l| l.text.contains("REWARDS") && l.words.first().map(|w| w.x > 0.6).unwrap_or(false)) {
            let hx = h.words.first().unwrap().x;
            let hy = h.cy();
            if t - self.rewards.0 > RS_PANEL_GAP_MS {
                out.extend(self.rewards_over());
            }
            self.rewards.0 = t;
            for l in lines.iter().filter(|l| l.words.first().is_some_and(|w| w.x > hx - 0.05)) {
                if let (Some(row), Some(v)) = (reward_row(l.cy() - hy), signed_rs(&l.text)) {
                    self.rewards.1[row].push(v);
                }
            }
            let skill = lines.iter().find_map(|l| {
                let n: String = l.text.chars().filter(|c| c.is_alphanumeric()).collect();
                let i = n.find("RAN")?;
                let rest = &n[i + 3..];
                ["WIDE", "NARROW", "MEDIUM", "BALANCED"].iter().find(|k| rest.contains(*k)).map(|k| title_case(k))
            });
            self.rewards.2 = self.rewards.2.take().or(skill);
        } else if t - self.rewards.0 > RS_PANEL_GAP_MS {
            out.extend(self.rewards_over());
        }
        // Won the tournament: "TOURNAMENT WINNERS" (no "1ST PLACE" line).
        if lines.iter().any(|l| tournament_winners(&l.text)) {
            if t - self.last_place_t > 60_000 {
                out.push(Signal::Placement { t, place: 1 });
            }
            self.last_place_t = t;
        }
        // The rank panel: every figure on it counts first, so nothing is
        // said until it has gone (or the reading ends, `flush`).
        let close = self.rs_close.take().filter(|(c, _)| *c == t).map(|(_, l)| l);
        let panel = match &close {
            Some(close) => rs_panel(&crate::rankpanel::with_close_look(lines, close)),
            None => rs_panel(lines),
        };
        if self.rs_reads.last().is_some_and(|(l, _)| t - l > RS_PANEL_GAP_MS) {
            out.extend(self.rs_panel_over());
        }
        if let Some(read) = panel {
            self.rs_reads.push((t, read));
        }
        // Menu: "RANK SCORE" over "314 / 2,499".
        if let Some(i) = lines.iter().position(|l| l.text.contains("RANK SCORE") && !l.text.contains("TEAM")) {
            let near = lines.iter().filter(|l| (l.cy() - lines[i].cy()).abs() < 0.06).find_map(|l| {
                let (a, b) = l.text.split_once('/')?;
                let within: i32 = a.chars().filter(|c| c.is_ascii_digit()).collect::<String>().parse().ok()?;
                let top: String = b.chars().filter(|c| c.is_ascii_digit()).collect();
                (top == "2499" && within <= 2499).then_some(within)
            });
            if let Some(within) = near {
                if !(self.last_menu_rs.0 == within && t - self.last_menu_rs.1 < 120_000) {
                    out.push(Signal::MenuRs { t, within });
                }
                self.last_menu_rs = (within, t);
            }
        }
    }

    /// Your RS: the scoreboard's RS column at the height of your row, in a
    /// picture whose board has your name there. The row under it is a
    /// teammate's (Kyoto and Skyway, 2026-12-03: 18,043 and 28,550 taken for
    /// yours).
    fn detect_player_rs(&mut self, t: i64, lines: &[OcrLine], out: &mut Vec<Signal>) {
        if self.own_row_named != t {
            return;
        }
        // It stands a little over the middle of the row.
        let yours = crate::ocr::SB_ROW_YS[0] - 0.008;
        let Some(rs) = lines.iter().filter(|l| (l.cy() - yours).abs() < 0.012).find_map(|l| l.text.split_whitespace().find_map(board_total)) else { return };
        self.player_rs_read(t, rs, out);
    }

    /// A reading of your RS, one a picture: the game's reads are judged
    /// together (`Ranked::settle_totals`).
    fn player_rs_read(&mut self, t: i64, rs: i32, out: &mut Vec<Signal>) {
        if self.last_player_rs != t {
            self.last_player_rs = t;
            out.push(Signal::PlayerRs { t, rs });
        }
    }

    fn detect_match_end(&mut self, t: i64, lines: &[OcrLine], out: &mut Vec<Signal>) {
        let kinds: [(&'static str, EndKind); 4] = [
            ("victory", EndKind::Victory),
            ("out", EndKind::Out),
            ("advance", EndKind::Advance),
            ("generic", EndKind::Generic),
        ];
        // The end of a Team Deathmatch you lost says so before any other screen.
        if beaten_to_it(lines) {
            if t - self.last_end.get("out").copied().unwrap_or(i64::MIN / 2) >= 30_000 {
                out.push(Signal::MatchEnd { t, kind: EndKind::Out, text: "ELIMINATED".into() });
            }
            self.last_end.insert("out", t);
        }
        for l in lines {
            // End banners are a word or two; longer lines are rules/tips text
            // such as "VICTORY: FIRST TO REACH CASH GOAL WINS" on loading screens.
            if l.text.split_whitespace().count() > 4 || l.text.contains(':') {
                continue;
            }
            for (key, kind) in kinds {
                let claim = if kind == EndKind::Generic { Claim::Summary } else { Claim::Result };
                if !in_zone(claim, l) {
                    continue;
                }
                let rs = match kind {
                    EndKind::Victory => &self.prof.end_victory,
                    EndKind::Out => &self.prof.end_out,
                    EndKind::Advance => &self.prof.end_advance,
                    EndKind::Generic => &self.prof.end_generic,
                };
                if any_match(rs, &l.text) {
                    let last = self.last_end.get(key).copied().unwrap_or(i64::MIN / 2);
                    if t - last >= 30_000 {
                        out.push(Signal::MatchEnd { t, kind, text: l.text.clone() });
                    }
                    self.last_end.insert(key, t);
                }
            }
        }
    }

    /// Returns true if this frame looks like the main menu, or the lobby of a
    /// private match, which has none of its tabs.
    fn detect_menu(&mut self, t: i64, lines: &[OcrLine], out: &mut Vec<Signal>) -> bool {
        let words: std::collections::HashSet<String> =
            lines.iter().flat_map(|l| l.words.iter().map(|w| norm_alnum(&w.text))).collect();
        let joined: String = lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" | ");
        let hits = self
            .prof
            .def
            .rules
            .menu_keywords
            .iter()
            .filter(|k| if k.contains(' ') { joined.contains(k.as_str()) } else { words.contains(k.as_str()) })
            .count();
        let lobby = private_lobby(lines);
        let is_menu = hits >= self.prof.def.rules.menu_min_hits || lobby;
        if is_menu {
            if t - self.last_menu_emit >= 1_000 {
                self.last_menu_emit = t;
                out.push(Signal::Menu { t });
                if lobby {
                    out.push(Signal::Lobby { t });
                }
            }
            self.last_menu = t;
        }
        is_menu
    }

    // ------------------------------------------------------------ scoreboard

    fn detect_scoreboard(&mut self, t: i64, lines: &[OcrLine]) -> Option<Signal> {
        let row = parse_scoreboard(&self.prof, &self.player, lines);
        let headers_present = row.is_some() || count_headers(&self.prof, lines) >= self.prof.def.rules.scoreboard_min_headers;
        if headers_present {
            self.sb_headers_seen = t;
        }
        let row = row?;
        self.accept_own_row(t, row)
    }

    /// Your scoreboard row as read: emitted once two reads agree (or a single
    /// complete one).
    fn accept_own_row(&mut self, t: i64, row: ScoreRow) -> Option<Signal> {
        // Isolated digits are often dropped by OCR, so partial rows are fine as
        // long as two consecutive reads agree on every field both contain.
        if row.core_count() < 1 || row_field_count(&row) < 2 {
            return None;
        }
        let merged = match &self.sb_last_read {
            Some((prev, pt)) if t - pt < 4_000 && rows_compatible(prev, &row) => Some(merge_rows(prev, &row)),
            _ => None,
        };
        match merged {
            Some(m) => {
                self.sb_last_read = Some((m.clone(), t));
                if self.sb_last_emitted.as_ref() != Some(&m) {
                    self.sb_last_emitted = Some(m.clone());
                    return Some(Signal::Scoreboard { t, row: m });
                }
            }
            None => {
                // A complete row (every core stat plus two of the score
                // columns) is trustworthy on its own: a quick glance at the
                // scoreboard may only be caught once.
                let complete = row.core_count() == 4 && [row.combat, row.support, row.objective].iter().filter(|v| v.is_some()).count() >= 2;
                self.sb_last_read = Some((row.clone(), t));
                if complete && self.sb_last_emitted.as_ref() != Some(&row) {
                    self.sb_last_emitted = Some(row.clone());
                    return Some(Signal::Scoreboard { t, row });
                }
            }
        }
        None
    }

    /// Reset per-match memory (called by the session manager at match boundaries).
    pub fn reset_match(&mut self) {
        self.sb_last_emitted = None;
        self.sb_last_read = None;
        self.dead = false;
    }
}

const ROW_FIELDS: [&str; 8] = ["elims", "assists", "deaths", "revives", "combat", "support", "objective", "team_cash"];

fn row_field_count(r: &ScoreRow) -> usize {
    ROW_FIELDS.iter().filter(|k| r.get(k).is_some()).count()
}

/// Every field present in both rows is equal, and they share a core stat.
fn rows_compatible(a: &ScoreRow, b: &ScoreRow) -> bool {
    let mut shared_core = 0;
    for k in ROW_FIELDS {
        if let (Some(x), Some(y)) = (a.get(k), b.get(k)) {
            if x != y {
                return false;
            }
            if matches!(k, "elims" | "assists" | "deaths" | "revives") {
                shared_core += 1;
            }
        }
    }
    shared_core >= 1
}

fn merge_rows(a: &ScoreRow, b: &ScoreRow) -> ScoreRow {
    let mut m = a.clone();
    for k in ROW_FIELDS {
        if m.get(k).is_none() {
            if let Some(v) = b.get(k) {
                m.set(k, v);
            }
        }
    }
    m
}

/// Rebuild the kill feed's rows from OCR words: words whose vertical centres
/// line up are one row, ordered left to right.
pub fn regroup_rows(lines: &[OcrLine]) -> Vec<OcrLine> {
    let mut words: Vec<OcrWord> = lines.iter().flat_map(|l| l.words.iter().filter(|w| w.x < FEED_END).cloned()).collect();
    words.sort_by(|a, b| a.cy().partial_cmp(&b.cy()).unwrap_or(std::cmp::Ordering::Equal));
    let mut rows: Vec<Vec<OcrWord>> = Vec::new();
    for w in words {
        let fits = rows.last().map(|r| {
            let cy = r.iter().map(|x| x.cy()).sum::<f32>() / r.len() as f32;
            let h = r.iter().map(|x| x.h).fold(w.h, f32::max);
            (w.cy() - cy).abs() < h * 0.5
        });
        match fits {
            Some(true) => rows.last_mut().unwrap().push(w),
            _ => rows.push(vec![w]),
        }
    }
    rows.into_iter()
        .map(|mut r| {
            r.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal));
            OcrLine::from_words(r)
        })
        .collect()
}

/// Split a killfeed row at the ">" separator (it may be glued to a name).
fn split_at_arrow(words: &[OcrWord]) -> Option<(Vec<OcrWord>, Vec<OcrWord>)> {
    let i = words.iter().position(|w| w.text.contains('>'))?;
    let mut left = words[..i].to_vec();
    let mut right = words[i + 1..].to_vec();
    let txt = &words[i].text;
    let pos = txt.find('>')?;
    let before = txt[..pos].trim();
    let after = txt[pos + 1..].trim();
    if !before.is_empty() {
        left.push(OcrWord { text: before.to_string(), ..words[i].clone() });
    }
    if !after.is_empty() {
        right.insert(0, OcrWord { text: after.to_string(), ..words[i].clone() });
    }
    // Further arrows belong to a second entry merged into this row: cut there.
    if let Some(j) = right.iter().position(|w| w.text.contains('>')) {
        right.truncate(j);
    }
    if left.is_empty() || right.is_empty() {
        return None;
    }
    Some((left, right))
}

/// A kill-feed killer whose name shows but won't read (see
/// `ocr::fill_missing_names`).
pub const UNREAD_KILLER: &str = "?";

/// Stands where a kill-feed row's killer would, seen empty: a self-elimination
/// (`crate::feedicon::nobody_left_of_icon`).
pub const NO_KILLER: &str = "∅";

/// The two names of a line stand this far apart at least (the icon and the
/// arrow between them; 0.041 the least of 18,000 lines read in 32 games).
const NAMES_APART: f32 = 0.04;

/// So far left of a line's killer stands nothing of that line: his tag is right
/// beside his name.
const BESIDE_A_LINE: f32 = 0.05;

/// A killer's name ends left of here, for the icon, the arrow and a victim fit
/// beside it (0.911 at most in 32 games).
const KILLER_ENDS: f32 = 0.925;

/// Kill-feed rows end at the right edge (a victim's name ends about 0.965
/// across the 1080p frame); a killer's name ends by about 0.88.
pub(crate) const FEED_RIGHT_EDGE: f32 = 0.95;

/// Nothing of the feed lies further right than this: every victim's name ends
/// at 0.9645 at the latest. Of 43,000 words read in 24 games 53 did, each a
/// scrap of the view beside the feed.
const FEED_END: f32 = 0.9645;

/// "> Victim" with nothing readable before the arrow (a self-elimination):
/// the words after the arrow.
fn victim_only(words: &[OcrWord]) -> Option<Vec<OcrWord>> {
    let i = words.iter().position(|w| w.text.contains('>'))?;
    let txt = &words[i].text;
    let pos = txt.find('>')?;
    if words[..i].iter().any(|w| w.text.chars().any(|c| c.is_alphanumeric())) || txt[..pos].chars().any(|c| c.is_alphanumeric()) {
        return None;
    }
    let mut right = words[i + 1..].to_vec();
    let after = txt[pos + 1..].trim();
    if !after.is_empty() {
        right.insert(0, OcrWord { text: after.to_string(), ..words[i].clone() });
    }
    if let Some(j) = right.iter().position(|w| w.text.contains('>')) {
        right.truncate(j);
    }
    (!right.is_empty()).then_some(right)
}

/// Fallback when OCR misses the ">": split at the widest gap between words
/// (the weapon icon), if it is clearly wider than a space.
fn split_at_icon_gap(words: &[OcrWord]) -> Option<(Vec<OcrWord>, Vec<OcrWord>)> {
    // A teammate's distance marker ("14m") beside the row is no part of it:
    // its gap to the killer is wider than the one between the two names.
    // Nor is a weapon icon read as two letters ("Do") with no team colour:
    // it sits in the gap and shrinks it below the threshold.
    let mut ws: Vec<OcrWord> = words
        .iter()
        .filter(|w| !is_icon_noise(&w.text) && !crate::text::is_distance(w.text.trim()) && !(w.text.chars().filter(|c| c.is_alphanumeric()).count() <= 2 && !w.rgb.is_some_and(crate::ocr::is_team_colour)))
        .cloned()
        .collect();
    ws.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal));
    let widest = |ws: &[OcrWord]| {
        ws.windows(2)
            .enumerate()
            .map(|(i, p)| (i, p[1].x - (p[0].x + p[0].w)))
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
    };
    let (mut i, gap) = widest(&ws)?;
    if gap < 0.018 {
        return None;
    }
    // A line has the one gap. What stands left of a whole line, or of its
    // killer, is the view's: a teammate's name plate (SYS$HORIZON 2026-12-26
    // 16:11, Match 3, 7:00: "onald   HotGerere > Paunlaj"), a price, a marker.
    while widest(&ws[..=i]).is_some_and(|(_, g)| g >= BESIDE_A_LINE) {
        let (j, _) = widest(&ws[..=i])?;
        ws.drain(..=j);
        i -= j + 1;
    }
    while let Some((j, _)) = widest(&ws[i + 1..]).filter(|(_, g)| *g >= NAMES_APART && ws[i + 1].x - (ws[i].x + ws[i].w) >= BESIDE_A_LINE) {
        ws.drain(..=i);
        i = j;
    }
    let right = ws.split_off(i + 1);
    Some((ws, right))
}

/// How clear a kill-feed name is: the measure of its longest word (the
/// name; a stray read beside it is short). None: not measured.
fn side_clear(words: &[OcrWord]) -> Option<f32> {
    words.iter().filter(|w| w.clear.is_some()).max_by_key(|w| w.text.chars().filter(|c| c.is_alphanumeric()).count()).and_then(|w| w.clear)
}

/// Whether a side's name was read on the second look (`OcrWord::again`).
fn by_second_look(words: &[OcrWord]) -> bool {
    words.iter().any(|w| w.again)
}

/// How wide the killer's name is, and how far from its end the victim's ends
/// (`FeedRead::wide`): the last words in a team's colour on either side. A
/// victim's name read on into the view beside the feed ends where the feed does.
fn feed_width(left: &[OcrWord], right: &[OcrWord]) -> Option<(f32, f32, f32)> {
    let last = |ws: &[OcrWord]| ws.iter().rev().find(|w| w.rgb.is_some() && !is_icon_noise(&w.text)).map(|w| (w.w, w.x + w.w));
    let ((w, end), (_, right)) = (last(left)?, last(right)?);
    Some((w, right.min(FEED_END) - end, end))
}

/// The player name on one side of a killfeed row and its text colour. Drops
/// icon fragments and a leading club tag like "FFOLK" / "[JFE]". `placed`: the
/// row ends where kill-feed rows do (`ends_at_edge`), so what is in a team's
/// colour in it is a name, whatever it says.
fn side_name(words: &[OcrWord], placed: bool) -> Option<(String, Option<[u8; 3]>)> {
    let mut ws: Vec<&OcrWord> = words.iter().filter(|w| !is_icon_noise(&w.text) && !crate::text::is_distance(w.text.trim())).collect();
    if ws.len() >= 2 {
        let first = ws[0].text.trim_matches(|c: char| !c.is_alphanumeric());
        let looks_tag = ws[0].text.contains('[') || ws[0].text.contains(']')
            || (first.len() <= 6 && first.chars().all(|c| c.is_uppercase() || c.is_ascii_digit()) && ws[1].text.chars().filter(|c| c.is_alphanumeric()).count() >= 3);
        if looks_tag {
            ws.remove(0);
        }
    }
    let text = ws.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
    let text = text.rsplit(']').next().unwrap_or(&text).to_string();
    let rgb = ws.iter().find_map(|w| w.rgb);
    // What is in a team's colour is a name, however short ("IQ", "S17").
    let named = |v: &str| rgb.is_some_and(crate::ocr::is_team_colour) && name_shaped(v) && (placed || no_hud_word(v));
    let name = clean_name(&text).filter(|v| plausible_name(v) || named(v))?;
    Some((name, rgb))
}

/// Whether a row stands as a feed row does: its last word in a team's colour
/// ends at the feed's right edge, as every victim's name does (0.965). The
/// scoreboard's headings, sometimes read in a team's colour, end at 0.90; its
/// map line ends there too ("STANDARD ISSUE | SUNNY | 11:30 AM"), but only the
/// red wipe over the scoreboard colours it, all of it red (Monaco 2026-12-04 18:54,
/// 10:09).
fn ends_at_edge(words: &[OcrWord]) -> bool {
    let named = || words.iter().filter_map(|w| Some((w, w.rgb.filter(|c| crate::ocr::is_team_colour(*c))?)));
    let red = |c| !(10.0..335.0).contains(&crate::text::hsv(c).0);
    named().map(|(w, _)| w.x + w.w).fold(0.0f32, f32::max) >= FEED_RIGHT_EDGE && !named().all(|(_, c)| red(c))
}

/// Every player row of a scoreboard (names, team colours, stats) plus team
/// labels and cash. Requires the wide anchor headers.
/// Where the scoreboard sits on screen. The game draws it full width, or
/// squeezed to the left when pinned contracts take the right side. The stat
/// columns stretch together (same order, same relative spacing) and the team
/// block and names on the left move as one piece, so three numbers describe
/// it: a scale and offset for the columns, a shift for the left part.
/// Measured on every read from the COMBAT/SUPPORT/OBJECTIVE headings and the
/// team labels; `REFERENCE` is the full-width board the profile describes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoardLayout {
    pub scale: f32,
    pub offset: f32,
    pub shift: f32,
    /// The post-match scoreboard tab: drawn lower, with no respawn column
    /// (E/A/D/R spread wider).
    pub post: bool,
}

/// Headings lower than this are the post-match board's (live board ~0.165,
/// post-match ~0.193).
const POST_HEADER_Y: f32 = 0.178;

/// Centre of the team block (name and cash) on the full-width board.
const REF_TEAM_CX: f32 = 0.1346;
/// How far the left part moves per unit of column squeeze, for a board whose
/// team labels weren't read (measured on the contracts layout).
const SHIFT_PER_SQUEEZE: f32 = 0.104;

/// Where the E/A/D/R columns begin to be squeezed less than the wide ones: from
/// COMBAT leftwards, by this much of the way (measured on two Quick Cash games
/// with a pinned contract, 2026-12-28; nothing on the full-width board).
const CORE_BEFORE: f32 = 0.683;
const CORE_DRIFT: f32 = 0.043;

impl BoardLayout {
    pub const REFERENCE: Self = Self { scale: 1.0, offset: 0.0, shift: 0.0, post: false };

    /// A stat column's x, from its x on the full-width board.
    pub fn stat(&self, x: f32) -> f32 {
        let drift = if self.post { 0.0 } else { CORE_DRIFT * (CORE_BEFORE - x).max(0.0) * (1.0 - self.scale) };
        self.scale * x + self.offset - drift
    }

    /// A left-part x (team block, build letter, tag, name), from its x on the
    /// full-width board.
    pub fn left(&self, x: f32) -> f32 {
        x + self.shift
    }

    pub fn measure(rules: &crate::hud::RulesDef, lines: &[OcrLine]) -> Option<Self> {
        let mut pts: Vec<(f32, f32, f32)> = Vec::new();
        for a in &rules.scoreboard_anchors {
            let Some(&rx) = rules.scoreboard_columns.get(&a.to_lowercase()) else { continue };
            let hit = lines
                .iter()
                .flat_map(|l| l.words.iter())
                .filter(|w| norm_alnum(&w.text).eq_ignore_ascii_case(a))
                .min_by(|p, q| p.y.partial_cmp(&q.y).unwrap());
            if let Some(w) = hit {
                pts.push((rx, w.cx(), w.cy()));
            }
        }
        if pts.len() < 2 {
            return None;
        }
        let n = pts.len() as f32;
        let mx = pts.iter().map(|p| p.0).sum::<f32>() / n;
        let my = pts.iter().map(|p| p.1).sum::<f32>() / n;
        let sxx: f32 = pts.iter().map(|p| (p.0 - mx).powi(2)).sum();
        let sxy: f32 = pts.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
        if sxx < 1e-6 {
            return None;
        }
        let scale = sxy / sxx;
        if !(0.4..=1.3).contains(&scale) {
            return None;
        }
        let offset = my - scale * mx;
        // Every heading must sit on that line: ones read out of order or from
        // somewhere else aren't a scoreboard's.
        if pts.iter().any(|p| (scale * p.0 + offset - p.1).abs() > 0.012) {
            return None;
        }
        let header_y = pts.iter().map(|p| p.2).sum::<f32>() / n;
        let first = rules.scoreboard_columns.values().cloned().fold(f32::MAX, f32::min);
        let limit = scale * first + offset - 0.1;
        // Team labels ("THE MIGHTY") and cash ("$10,000") are centred in the
        // team block.
        let mut centres: Vec<f32> = lines
            .iter()
            .filter(|l| l.cy() > header_y)
            .filter(|l| {
                let t = l.text.trim().to_uppercase();
                t.starts_with("THE ") || (t.len() >= 2 && t.starts_with('$') && t[1..].trim().chars().all(|c| c.is_ascii_digit() || c == ',' || c == '.'))
            })
            .map(|l| {
                let (x, _, w, _) = l.bbox();
                x + w / 2.0
            })
            .filter(|cx| *cx < limit)
            .collect();
        centres.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let shift = match centres.get(centres.len() / 2) {
            Some(c) => c - REF_TEAM_CX,
            None => (scale - 1.0) * SHIFT_PER_SQUEEZE,
        };
        Some(Self { scale, offset, shift, post: header_y > POST_HEADER_Y })
    }
}

pub fn parse_roster(prof: &HudProfile, player: &str, lines: &[OcrLine]) -> Option<(Vec<crate::lobby::RosterRow>, Vec<crate::lobby::RosterTeam>)> {
    use crate::lobby::{RosterRow, RosterTeam};
    let rules = &prof.def.rules;
    let words: Vec<&OcrWord> = lines.iter().flat_map(|l| l.words.iter()).collect();
    let anchors: Vec<&&OcrWord> = words.iter().filter(|w| rules.scoreboard_anchors.iter().any(|a| a.eq_ignore_ascii_case(&norm_alnum(&w.text)))).collect();
    if anchors.len() < 2 {
        return None;
    }
    let layout = BoardLayout::measure(rules, lines).unwrap_or(BoardLayout::REFERENCE);
    let header_y = anchors.iter().map(|w| w.cy()).sum::<f32>() / anchors.len() as f32;
    let cols: Vec<(String, f32)> = rules.scoreboard_columns.iter().map(|(k, x)| (k.clone(), layout.stat(*x))).collect();
    let first_col = cols.iter().map(|c| c.1).fold(f32::MAX, f32::min);
    // The team block ends and the player rows begin here.
    let rows_x = layout.left(0.17);
    // Name words: left of the stat columns, below the headers, with letters or
    // the "#1234" behind a name ("G9C" has but two letters).
    let mut names: Vec<&OcrWord> = words
        .iter()
        .copied()
        .filter(|w| w.cy() > header_y + 0.015 && w.x > rows_x && w.x < first_col - 0.05)
        .filter(|w| w.text.contains('#') || w.text.chars().filter(|c| c.is_alphabetic()).count() >= 3)
        .collect();
    names.sort_by(|a, b| a.cy().partial_cmp(&b.cy()).unwrap());
    let mut rows: Vec<RosterRow> = Vec::new();
    let mut colours = Vec::new();
    let mut last_y = -1.0f32;
    for w in names.iter().copied() {
        if (w.cy() - last_y).abs() < 0.012 {
            continue; // one name per row
        }
        last_y = w.cy();
        // Names with spaces/underscores can come back as several words.
        let mut parts: Vec<&OcrWord> = words
            .iter()
            .copied()
            .filter(|n| (n.cy() - w.cy()).abs() < 0.012 && n.x > rows_x && n.x < first_col - 0.05)
            .filter(|n| n.text.chars().filter(|c| c.is_alphanumeric()).count() >= 2)
            .collect();
        parts.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap());
        // The platform icon after the name reads as a short number ("60").
        while parts.len() >= 2 && parts.last().is_some_and(|p| p.text.chars().count() <= 3 && p.text.chars().all(|c| c.is_ascii_digit())) {
            parts.pop();
        }
        // A club tag box in front of the name (short, all caps): keep it apart.
        let mut tag = None;
        if parts.len() >= 2 && parts[0].text.chars().count() <= 6 && parts[0].text.chars().all(|c| !c.is_lowercase()) && parts[1].text.chars().count() > parts[0].text.chars().count() {
            let t = norm_alnum(&parts[0].text).to_uppercase();
            // A run of digits is the RS in front of a ranked name, not a tag.
            if (3..=5).contains(&t.len()) && t.chars().any(|c| c.is_alphabetic()) {
                tag = Some(t);
            }
            parts.remove(0);
        }
        let joined = parts.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join(" ");
        // "#8465" is often misread ("t*84", "TT2013", "Ä7977").
        let name: String = crate::text::board_name(&cut_misread_tag(&joined));
        if name.chars().filter(|c| c.is_alphanumeric()).count() < 3 {
            continue;
        }
        let own = !player.is_empty() && name_similarity(player, &name) >= prof.def.name_similarity;
        let band = (w.h * 0.8).max(0.008);
        let mut stats = ScoreRow::default();
        // The post-match tab's columns sit elsewhere: names only.
        for (stat, x) in cols.iter().filter(|_| !layout.post) {
            let cand = words
                .iter()
                .filter(|n| (n.cy() - w.cy()).abs() < band && (n.cx() - x).abs() < 0.02 * layout.scale)
                .filter_map(|n| parse_cell(&n.text).map(|v| ((n.cx() - x).abs(), v)))
                .min_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
            if let Some((_, v)) = cand {
                stats.set(stat, v);
            }
        }
        // Build letter: a lone L/M/H just left of the name, on the same row.
        let build = words
            .iter()
            .filter(|n| (n.cy() - w.cy()).abs() < 0.012 && n.x > rows_x && n.x < w.x)
            .find_map(|n| match n.text.trim() {
                "L" => Some('L'),
                "M" => Some('M'),
                "H" => Some('H'),
                _ => None,
            });
        colours.push(w.rgb);
        rows.push(RosterRow { name, rgb: if own { None } else { w.rgb }, own, stats, build, tag, rs: None, cells: false, drawn: None, y: Some(w.cy()) });
    }
    // One row is yours: of names alike ("POFE", "POFEHIPS"), the most alike.
    let like = |r: &RosterRow| name_similarity(player, &r.name);
    if let Some(best) = rows.iter().enumerate().filter(|(_, r)| r.own).max_by(|a, b| like(a.1).total_cmp(&like(b.1)).then(b.0.cmp(&a.0))).map(|(i, _)| i) {
        for (i, (r, rgb)) in rows.iter_mut().zip(colours).enumerate() {
            if r.own && i != best {
                (r.own, r.rgb) = (false, rgb);
            }
        }
    }
    if rows.len() < 3 {
        return None;
    }
    // Post-match summary screens list stat names where names would be.
    const STAT_WORDS: [&str; 9] = ["ELIMINATIONS", "DEATHS", "REVIVES", "OBJECTIVES", "SCOREBOARD", "ASSISTS", "DAMAGE", "SUPPORT", "OVERVIEW"];
    if rows.iter().any(|r| STAT_WORDS.iter().any(|w| norm_alnum(&r.name).to_uppercase().starts_with(w))) {
        return None;
    }
    // Team labels and cash, left of the rows.
    let mut teams: Vec<RosterTeam> = Vec::new();
    let mut labels: Vec<&OcrWord> = words.iter().copied().filter(|w| w.x < rows_x && w.cy() > header_y && w.text.chars().filter(|c| c.is_alphabetic()).count() >= 3).collect();
    labels.sort_by(|a, b| a.cy().partial_cmp(&b.cy()).unwrap());
    for l in lines.iter().filter(|l| l.words.first().map(|w| w.x < rows_x && w.cy() > header_y).unwrap_or(false)) {
        if l.text.chars().filter(|c| c.is_alphabetic()).count() >= 4 && !l.text.contains('$') {
            let rgb = l.words.iter().find_map(|w| w.rgb);
            let cash = lines
                .iter()
                .filter(|c| c.text.contains('$') && c.words.first().map(|w| w.x < rows_x).unwrap_or(false))
                .filter(|c| c.cy() > l.cy() && c.cy() - l.cy() < 0.05)
                .find_map(|c| prof.cash.captures(&c.text).and_then(|m| m.get(1)).and_then(|m| parse_int(m.as_str())));
            // One of the game's team names or none: "THE LERS" is what was
            // left of STEAMROLLERS, not a new team (Las Vegas 2026-12-04
            // 21:43). The kill feed's team-wipe rows name such a team.
            let name = snap_team(&rules.team_names, &l.text);
            if name.is_some() || cash.is_some() {
                teams.push(RosterTeam { name, rgb, cash });
            }
        }
    }
    let _ = labels;
    Some((rows, teams))
}

fn cut_misread_tag(s: &str) -> String {
    // Keep the leading name part; stop where a lowercase/punctuation glitch is
    // followed by digits (e.g. "AL-NUGNUDATOt*84" -> "AL-NUGNUDATO").
    let chars: Vec<char> = s.chars().collect();
    let upper_name = chars.iter().filter(|c| c.is_alphabetic()).all(|c| c.is_uppercase() || !c.is_alphabetic());
    if upper_name {
        return s.trim().to_string();
    }
    let mut end = chars.len();
    for i in 1..chars.len() {
        if chars[i].is_lowercase() && chars[..i].iter().filter(|c| c.is_alphabetic()).all(|c| c.is_uppercase()) && chars[i..].iter().any(|c| c.is_ascii_digit()) {
            end = i;
            break;
        }
    }
    chars[..end].iter().collect::<String>().trim_end_matches(|c: char| !c.is_alphanumeric() && c != '_').to_string()
}

/// A centre pop-up's header: "ELIMINATED [TAG] NAME" ("elim") or "REVIVE
/// [TAG] NAME" ("revive"), with the name as read. The lettering is
/// stylised and reads badly ("fliMINATfD", "11MINATfD GRMRNBBB" for
/// ELIMINATED GBMBPISSS); the tag box is dropped. The score lines under it
/// ("ELIMINATION 250", "REVIVE 100") name nobody.
///
/// Read in colour (`crate::ocr::recognize_popup_layers`), the name is the
/// header's team-coloured words, whatever the title word read as: a bounty
/// ("$100", yellow) is no part of it, and the kind is the title word's or,
/// unread, the score line's just under it. That way an assist names its
/// enemy too ("assist").
///
/// A title stands in its place (`TITLE_PLACE`): words lower down are score
/// lines or another screen's ("5 GLIKPIPUMVPB 5 / ASSISTS", the round's
/// figures, Las Vegas 2026-12-05 12:55, 10:34). It names someone in the
/// colour of their team: the hold-to-revive prompt over a downed teammate
/// shows only "REVIVE" (Monaco 2026-12-04 17:16, 1:23). Read with no
/// colours, a revive's score line under it ("REVIVE +200", or its "200"
/// apart) has to tell the two apart.
fn popup_head(lines: &[OcrLine], i: usize) -> Option<PopUpTitle> {
    let head = popup_title(lines, i)?;
    let l = &lines[i];
    let scored = || {
        lines.iter().any(|o| {
            let digits = o.text.split(|c: char| !c.is_ascii_digit()).any(|r| r.len() >= 2);
            in_zone(Claim::ElimPopup, o) && o.cy() > l.cy() + 0.02 && o.cy() < l.cy() + 0.07 && digits && !o.text.to_uppercase().contains("RESPAWN")
        })
    };
    let coloured = l.words.iter().any(|w| w.rgb.is_some_and(crate::ocr::is_team_colour));
    (head.kind != "revive" || coloured || scored()).then_some(head)
}

/// A pop-up's title: its kind ("elim", "assist", "revive"), the name as
/// read, that name's letter likelihoods, and where it stood.
struct PopUpTitle {
    kind: &'static str,
    name: String,
    letters: Option<std::sync::Arc<crate::types::Letters>>,
    at: TitleAt,
}

/// The kind a pop-up's title word says.
pub(crate) fn title_word(w: &str) -> Option<&'static str> {
    let a: String = w.to_uppercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let near = |k: &str| crate::text::levenshtein(&a, k) <= 1;
    if (6..=12).contains(&a.len()) && !a.contains("ION") && !a.ends_with("IO") && ["MINAT", "LIMIN", "IMINA", "MWAT", "INATED", "NATFD", "NATED"].iter().any(|k| a.contains(k)) {
        Some("elim")
    } else if (5..=8).contains(&a.len()) && (near("REVIVE") || near("REVIVED") || a.contains("EVIV") || a.contains("FVIV")) {
        Some("revive")
    } else if (5..=7).contains(&a.len()) && near("ASSIST") {
        Some("assist")
    } else {
        None
    }
}

/// Where the title word starts, if its front was read: it begins with the
/// word's first letter, or is as long as the word ("fliMlNATfD"). With its
/// front cut off ("LIMINATED", "EL MINATED") or a stray sign before it
/// ("-REVIVE") it reads as another place. Of 911 readings (20 games,
/// 2026-12-22) 14 were no front, and 9 of those were 5 to 44 px off.
fn title_edge(w: &OcrWord) -> Option<f32> {
    let word = match title_word(&w.text)? {
        "elim" => "ELIMINATED",
        "revive" => "REVIVE",
        _ => "ASSIST",
    };
    let first = w.text.chars().next().filter(|c| c.is_alphanumeric())?;
    (first.eq_ignore_ascii_case(&word.chars().next()?) || w.text.chars().filter(|c| c.is_alphanumeric()).count() >= word.len()).then_some(w.x)
}

/// The team-coloured letters of an assist's title, from its words alone
/// ("ASSIST DWHEBV"). None: they aren't an assist's title.
pub fn assist_letters(words: &[OcrWord]) -> Option<String> {
    let coloured = |w: &&OcrWord| w.rgb.is_some_and(crate::ocr::is_team_colour);
    let assist = words.iter().any(|w| !coloured(&w) && title_word(&w.text) == Some("assist"));
    let letters = words.iter().filter(coloured).map(|w| w.text.as_str()).collect::<String>().to_uppercase();
    (assist && !letters.is_empty()).then_some(letters)
}

/// A pop-up's words where its title stands.
fn title_line(l: &OcrLine) -> bool {
    in_zone(Claim::ElimPopup, l) && TITLE_PLACE.contains(&l.words[0].y)
}

fn popup_title(lines: &[OcrLine], i: usize) -> Option<PopUpTitle> {
    let l = &lines[i];
    if !title_line(l) {
        return None;
    }
    let alnum = |t: &str| t.to_uppercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>();
    let named: Vec<&OcrWord> = l.words.iter().filter(|w| w.rgb.is_some_and(crate::ocr::is_team_colour)).collect();
    // "CASHOUT COMPLETE BONUS $12,000" is a payout's and names nobody (Las
    // Vegas 2026-12-04 21:43, R2 6:33: "COMPLETE" in an orange light, over
    // the score line of the assist that waited). Its BONUS is always yellow,
    // hue 54-60 in 321 reads; a team's orange, a name's, is 30 at most.
    if l.words.iter().any(|w| crate::text::levenshtein(&alnum(&w.text), "BONUS") <= 1 && w.rgb.is_some_and(crate::ocr::is_score_yellow)) {
        return None;
    }
    if !named.is_empty() {
        // The title word is the one nearest before the name: a "REVIVE" over a
        // downed teammate can be read into the same line ("REVIVE ELIMINATED
        // KPOCUV", Las Vegas 2026-12-04 21:43, R1 7:04).
        let first_named = l.words.iter().position(|w| w.rgb.is_some_and(crate::ocr::is_team_colour)).unwrap_or(l.words.len());
        let is_title = |w: &&OcrWord| title_word(&w.text).is_some();
        let title = l.words[..first_named].iter().rev().find(is_title).or_else(|| l.words.iter().find(is_title));
        // (Yellow, or it is no score line: over your own body the game writes
        // your name with a white "REVIVE" under it, 0.065 lower, for your
        // teammates. Read "notuerere", it was a revive of yours: Seoul
        // 2026-12-22 20:19, 9:38. In 21 games all 133 score lines that told
        // the kind were yellow, and the 3 white ones that marker.)
        let score = lines.iter().filter(|o| in_zone(Claim::ElimPopup, o) && o.cy() > l.cy() + 0.02 && o.cy() < l.cy() + 0.07).min_by(|a, b| a.cy().partial_cmp(&b.cy()).unwrap()).and_then(|o| {
            let says = |k: &str| o.words.iter().any(|w| w.rgb.is_some_and(crate::ocr::is_score_yellow) && w.text.to_uppercase().contains(k));
            // Or read in pieces ("ELIMI TION", Monaco 2026-12-04 17:16, R1 6:39).
            let line = crate::awards::known(o).map(|x| x.line).unwrap_or_default();
            [("ELIMINATION", "elim"), ("ASSIST", "assist"), ("REVIVE", "revive")].into_iter().find(|(k, _)| says(k) || line.contains(k)).map(|(_, kind)| kind)
        });
        // The score line under a title can be of an event whose own title
        // still waits: a revive names a teammate, the others an enemy, or it
        // isn't this one's (Bernal 2026-12-22 21:22, 35:29: "PABBI(EO", the
        // word of ELIMINATED PABBI-RUZO unread, over "REVIVE +950". In 23
        // games the colour fits in 116 of 119 titles read without their word).
        let mate = named.last().and_then(|w| w.rgb).and_then(crate::lobby::slot_for) == Some(crate::lobby::OWN_SLOT);
        let kind = title.and_then(|w| title_word(&w.text)).or(score.filter(|k| (*k == "revive") == mate))?;
        // A clan tag read in spite of its box being blanked: names have no spaces.
        let mut rest = &named[..];
        while rest.len() > 1 && alnum(&rest[0].text).len() <= 6 {
            rest = &rest[1..];
        }
        let at = TitleAt { word: title.and_then(title_edge), name: Some(rest[0].x), end: rest.last().map(|w| w.x + w.w), total: None };
        let name = rest.iter().map(|w| w.text.as_str()).collect::<String>();
        let name = name.trim_matches(|c: char| !c.is_alphanumeric());
        // The title word itself in a team's colour is nobody's name.
        if title_word(name).is_some() {
            return None;
        }
        // The letter likelihoods of all the team-coloured words, tag and
        // all: which known name they hold is told later (`crate::ctc`).
        let letters = crate::types::Letters::join(l.words.iter().filter(|w| w.rgb.is_some_and(crate::ocr::is_team_colour)).map(|w| w.letters.as_deref())).map(std::sync::Arc::new);
        // After its title word, a team's colour is a name's whatever it says.
        let fits = name_shaped(name) && (title.is_some() || no_hud_word(name));
        return fits.then(|| PopUpTitle { kind, name: name.to_string(), letters, at });
    }
    let h = l.words.iter().position(|w| matches!(title_word(&w.text), Some("elim" | "revive")))?;
    // Only icon junk before it ("GETTING REVIVED" is the death screen).
    if l.words[..h].iter().any(|w| alnum(&w.text).len() > 2) {
        return None;
    }
    let kind = title_word(&l.words[h].text)?;
    let rest: Vec<&str> = l.words[h + 1..]
        .iter()
        .map(|w| w.text.as_str())
        .filter(|w| !crate::text::is_distance(w) && !is_icon_noise(w) && !w.starts_with('+') && !w.chars().all(|c| c.is_ascii_digit() || matches!(c, ',' | '.')))
        .collect();
    // "ELIMINATED BY" is your death.
    if rest.first().is_some_and(|w| alnum(w) == "BY") {
        return None;
    }
    // The tag's box in front of the name: names have no spaces.
    let mut rest = &rest[..];
    while rest.len() > 1 && alnum(rest[0]).len() <= 6 {
        rest = &rest[1..];
    }
    let name = rest.concat();
    let name = name.trim_matches(|c: char| !c.is_alphanumeric());
    // "DOUBLE ELIMINAT ION": the end of a score line.
    if ["ION", "TION", "IONS"].contains(&alnum(name).as_str()) {
        return None;
    }
    (plausible_name(name) || alnum(name).len() == 2).then(|| PopUpTitle { kind, name: name.to_string(), letters: None, at: TitleAt { word: title_edge(&l.words[h]), ..Default::default() } })
}

/// OCR fragments of the weapon/revive icon, e.g. "X", "+", "*".
fn is_icon_noise(s: &str) -> bool {
    let a = s.chars().filter(|c| c.is_alphanumeric()).count();
    a <= 1
}

/// Built like a player name: two letters or digits, one of them a letter
/// ("IQ", "S17"). Enough where only a name can stand (Cashout_Bmooyx, Bernal
/// 2026-12-22 21:22, 22:14).
fn name_shaped(s: &str) -> bool {
    crate::text::a_name(s) && !s.contains(':')
}

/// None of the HUD's words, like a score line's or the scoreboard's headings.
fn no_hud_word(s: &str) -> bool {
    let u = s.to_uppercase();
    const HUD: [&str; 9] = ["ELIMINAT", "FANS", "ASSIST", "COMBAT", "SUPPORT", "OBJECTIVE", "STANDARD", "SCOREBOARD", "CASHOUT"];
    !HUD.iter().any(|h| u.contains(h))
}

/// A plausible player name in text of no team's colour, where numbers and
/// scraps stand too ("25O"): longer, and none of the HUD's words.
fn plausible_name(s: &str) -> bool {
    let alnum = s.chars().filter(|c| c.is_alphanumeric()).count();
    let letters = s.chars().filter(|c| c.is_alphabetic()).count();
    alnum >= 3 && letters >= 2 && name_shaped(s) && no_hud_word(s)
}

fn strip_keywords(text: &str, kws: &[&str]) -> String {
    let mut s = text.to_string();
    for k in kws {
        if let Some(i) = s.find(k) {
            s = format!("{}{}", &s[..i], &s[i + k.len()..]);
            break;
        }
    }
    s.trim_matches(|c: char| !c.is_alphanumeric()).trim().to_string()
}

/// The killer's name from the death screen's "ELIMINATED BY" card: text inside
/// the card area, minus the heading, the "284 by" damage line prefix and
/// numbers. Picks the name seen most often (it appears twice on the card).
/// Names on the death card, best first: ones matching a name seen in the
/// killfeed, then the most repeated, then the longest. A club-tag box in
/// front of the name ("[EASTC] LiLAgNo") is dropped.
fn card_candidates(lines: &[OcrLine], rect: [f32; 4], feed_names: &[String]) -> Vec<String> {
    if lines.iter().any(|l| l.text.to_uppercase().contains("HAZARD")) {
        return vec!["Hazard".to_string()];
    }
    let mut c = card_raw(lines, rect);
    for (n, _) in c.iter_mut() {
        if let Some(i) = n.rfind(']') {
            *n = n[i + 1..].trim().to_string();
        }
    }
    c.retain(|(n, _)| n.chars().filter(|ch| ch.is_alphanumeric()).count() >= 2);
    let known = |n: &str| feed_names.iter().any(|f| name_similarity(f, &norm_alnum(n)) >= 0.7);
    c.sort_by(|a, b| known(&b.0).cmp(&known(&a.0)).then(b.1.cmp(&a.1)).then(b.0.len().cmp(&a.0.len())));
    c.into_iter().map(|(n, _)| n).collect()
}

fn card_raw(lines: &[OcrLine], rect: [f32; 4]) -> Vec<(String, usize)> {
    let [x, y, w, h] = rect;
    let mut seen: Vec<(String, usize)> = Vec::new();
    for l in lines {
        let words: Vec<&OcrWord> = l
            .words
            .iter()
            .filter(|wd| {
                let (cx, cy) = (wd.x + wd.w / 2.0, wd.y + wd.h / 2.0);
                cx >= x && cx <= x + w && cy >= y && cy <= y + h
            })
            .filter(|wd| {
                // The heading is often misread, so match it loosely.
                let u = wd.text.to_uppercase();
                !(u == "BY" || crate::text::is_bar_heading(&wd.text) || u.chars().all(|c| c.is_ascii_digit() || !c.is_alphanumeric()))
            })
            .collect();
        let text = words.iter().map(|wd| wd.text.as_str()).collect::<Vec<_>>().join(" ");
        if let Some(n) = clean_name(&text) {
            match seen.iter_mut().find(|(s, _)| s.eq_ignore_ascii_case(&n)) {
                Some(e) => e.1 += 1,
                None => seen.push((n, 1)),
            }
        }
    }
    seen
}

/// Rows of the E/A/D/R strip crop ("2 2 6 1") turned into digit words at the
/// real column positions, so the scoreboard parser reads them like any cell.
fn core_words(cols: &std::collections::BTreeMap<String, f32>, lines: &[OcrLine]) -> Vec<OcrLine> {
    let xs: Vec<f32> = ["elims", "assists", "deaths", "revives"].iter().filter_map(|k| cols.get(*k).copied()).collect();
    if xs.len() != 4 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for l in lines {
        // Already placed at the real columns by the OCR step.
        let words: Vec<OcrWord> = l
            .words
            .iter()
            .filter(|w| {
                let build = w.x < 0.3 && matches!(w.text.trim(), "L" | "M" | "H");
                build || (w.x > 0.3 && crate::text::parse_cell(&w.text).is_some())
            })
            .cloned()
            .collect();
        if !words.is_empty() {
            out.push(OcrLine::from_words(words));
        }
    }
    out
}

/// A signed RS value like "+1,326 RS", "+996B" (RS misread) or "-241 RS".
/// Where the RS update's heading sits from its FINISHING POSITION label
/// (1080p frame fractions), and its width.
/// This long without the RANK SCORE UPDATE panel: it has gone (it stays about
/// 7 s; a frame or two of it can fail to read).
const RS_PANEL_GAP_MS: i64 = 5_000;

/// A multi-kill streak's kills come within this long of each other.
const MULTI_ELIM_MS: i64 = 10_000;

/// "DOUBLE ELIMINATION" 2, "TRIPLE" 3, "QUADRUPLE"/"QUAD" 4, as OCR reads
/// them ("DOIjBLE ELIMINATION").
fn multi_elim_level(text: &str) -> Option<usize> {
    let u = text.to_uppercase();
    if !u.contains("LIMINATION") {
        return None;
    }
    let w: Vec<String> = u.split_whitespace().map(|x| x.chars().filter(|c| c.is_alphabetic()).collect()).collect();
    w.iter().find_map(|x| match x.as_str() {
        _ if x.contains("QUAD") => Some(4),
        _ if x.contains("RIPLE") || x.contains("TRIPL") => Some(3),
        _ if x.contains("OUBLE") || (x.starts_with("DO") && x.ends_with("BLE") && (5..=7).contains(&x.len())) => Some(2),
        _ => None,
    })
}
const PANEL_HEADING_DX: f32 = 0.236;
const PANEL_HEADING_DY: f32 = 0.073;
const PANEL_HEADING_W: f32 = 0.135;

/// Where the RANK SCORE UPDATE panel is on a results screen: its heading's
/// left edge, width and middle height. It sits lower the more teams are in
/// the table above it. The heading is stylised and often unread; the
/// FINISHING POSITION label sits at a fixed place under it.
pub fn rs_panel_heading(lines: &[OcrLine]) -> Option<(f32, f32, f32)> {
    let heading = lines.iter().find(|l| {
        let n: String = l.text.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_ascii_uppercase();
        n.contains("SCOREUPDATE") || n.contains("SCORFUPDATE") || (n.contains("UPDAT") && (n.contains("RANK") || n.contains("SCOR")))
    });
    let finishing = lines.iter().find(|l| {
        let n: String = l.text.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_ascii_uppercase();
        n.starts_with("FINISHING") && l.bbox().0 < 0.3 && l.cy() > 0.6
    });
    match (heading, finishing) {
        (Some(h), _) => Some((h.bbox().0, h.bbox().2, h.cy())),
        (None, Some(f)) => Some((f.bbox().0 + PANEL_HEADING_DX, PANEL_HEADING_W, f.cy() - PANEL_HEADING_DY)),
        _ => None,
    }
}

/// The RANK SCORE UPDATE panel on one results screen, if it's there: the
/// FINISHING POSITION and PERFORMANCE BONUS figures and the big RS right of
/// the rank badge, each as read (they count before they settle).
pub fn rs_panel(lines: &[OcrLine]) -> Option<(Option<i32>, Option<i32>, Option<i32>)> {
    let (hx, hw, hy) = rs_panel_heading(lines)?;
    let label_y = |keys: &[&str]| lines.iter().find(|l| l.bbox().0 < hx - 0.1 && l.cy() > hy && l.cy() < hy + 0.2 && keys.iter().any(|k| l.text.to_ascii_uppercase().contains(k))).map(|l| l.cy());
    let value_at = |y: f32| lines.iter().find(|l| (l.cy() - y).abs() < 0.012 && l.bbox().0 > hx + 0.02 && l.bbox().0 < hx + 0.11).and_then(|l| rs_amount(&l.text));
    let base = label_y(&["FINISHING", "POSITION"]).and_then(value_at);
    let perf = label_y(&["BONUS", "PERFORMANCE"]).and_then(value_at);
    let rs = lines.iter().filter(|l| l.bbox().0 > hx + hw * 0.9 && l.cy() > hy + 0.05 && l.cy() < hy + 0.16).find_map(|l| l.text.split_whitespace().rev().find_map(rs_value));
    Some((base, perf, rs))
}

/// The panel's settled figures from its reads in time order (base, bonus,
/// RS): each the last value read twice running. The panel first shows the
/// RS going in, then counts: while the change isn't zero, a value equal to
/// the first RS shown is the RS going in, never the new one (Skyway
/// 2026-12-03: 26,697 caught before counting).
pub fn settle_rs_panel(reads: &[(Option<i32>, Option<i32>, Option<i32>)]) -> (Option<i32>, Option<i32>, Option<i32>) {
    let steady = |v: Vec<Option<i32>>, bad: Option<i32>| {
        let seen: Vec<i32> = v.into_iter().flatten().collect();
        seen.windows(2).rev().find(|w| w[0] == w[1] && Some(w[0]) != bad).map(|w| w[0])
    };
    let base = steady(reads.iter().map(|r| r.0).collect(), None);
    let perf = steady(reads.iter().map(|r| r.1).collect(), None);
    let first = reads.iter().find_map(|r| r.2);
    // No settled base: whether it moved isn't known, so the first RS shown
    // may be the one going in.
    let moved = base.is_none_or(|b| b + perf.unwrap_or(0) != 0);
    let rs = steady(reads.iter().map(|r| r.2).collect(), first.filter(|_| moved));
    (base, perf, rs)
}

/// From one row of the rewards table to the next: 306 to 467 in the 12 tables
/// of 2026-12-03 to 12-05, with a little room.
const REWARD_STEP: (i32, i32) = (250, 520);

/// One reward's amount from its reads. A dim one loses digits (".28 RS" for
/// "-728 RS" in half of Kyoto's of 2026-12-03) and never gains any: only the
/// longest figures read twice are weighed, and those have to agree.
fn whole_amount(reads: &[i32]) -> Option<i32> {
    let digits = |v: i32| v.unsigned_abs().to_string().len();
    let twice = reads.iter().filter(|&v| reads.iter().filter(|x| *x == v).count() >= 2);
    let longest = twice.map(|&v| digits(v)).max()?;
    crate::ranked::agreed(&reads.iter().copied().filter(|&v| digits(v) == longest).collect::<Vec<_>>())
}

/// The row (1st, 2nd, 3rd, 4th, 5th-6th, 7th-8th) of the ranked table's amount
/// this far under its RS REWARDS heading (fractions of the frame). The table
/// itself is higher or lower on the screen; its rows are always here.
fn reward_row(dy: f32) -> Option<usize> {
    let row = (dy - 0.038) / 0.0386;
    let near = row.round();
    ((row - near).abs() < 0.2 && (0.0..6.0).contains(&near)).then_some(near as usize)
}

/// The ranked table's six rows (1st, 2nd, 3rd, 4th, 5th-6th, 7th-8th) of a
/// report from before they were read by their place on the screen, from
/// the values read, top to bottom. With one missing, the spacing says where:
/// neighbouring rows are 300-470 apart, so a gap about twice that is the
/// missing row (often 4th, a short number near zero); otherwise it's the
/// bottom row.
pub fn table_rows(v: &[i32]) -> [Option<i32>; 6] {
    let mut rows = [None; 6];
    if v.len() == 6 {
        for (r, x) in rows.iter_mut().zip(v) {
            *r = Some(*x);
        }
        return rows;
    }
    let gaps: Vec<i32> = v.windows(2).map(|w| w[0] - w[1]).collect();
    let (wide, &g) = gaps.iter().enumerate().max_by_key(|(_, g)| **g).unwrap();
    let next = gaps.iter().enumerate().filter(|(i, _)| *i != wide).map(|(_, g)| *g).max().unwrap_or(0);
    let missing = if g * 10 > next * 13 { wide + 1 } else { 5 };
    let mut k = 0;
    for (i, r) in rows.iter_mut().enumerate() {
        if i != missing {
            *r = v.get(k).copied();
            k += 1;
        }
    }
    rows
}

/// "TOURNAMENT WINNERS" as OCR reads it ("TOURNAMfNTWWNfRS").
fn tournament_winners(s: &str) -> bool {
    let n: String = s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_ascii_uppercase();
    let Some(i) = n.find("TOURNAM") else { return false };
    let rest = &n[i + 7..];
    let Some(j) = rest.find("NT").filter(|j| *j <= 2) else { return false };
    let tail = &rest[j + 2..];
    tail.starts_with('W') && (tail.ends_with("RS") || tail.ends_with("R5")) && (5..=8).contains(&tail.len())
}

/// An RS figure on the RS update ("1,194 RS", "32 RS", "-368 RS", "0 RS"
/// read as "ORS"): an optional sign, then the number.
pub fn rs_amount(s: &str) -> Option<i32> {
    let t: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    let mut cs = t.chars().peekable();
    let neg = matches!(cs.peek(), Some('-' | '—' | '–' | '.' | '·' | '•' | '_' | '~'));
    if neg || cs.peek() == Some(&'+') {
        cs.next();
    }
    let mut d = String::new();
    let mut rest = String::new();
    for c in cs.by_ref() {
        if c.is_ascii_digit() {
            d.push(c);
        } else if c == ',' && !d.is_empty() {
            continue;
        } else if d.is_empty() && let Some(x) = crate::text::digit_like(c) {
            d.push(x);
        } else {
            rest.push(c);
            break;
        }
    }
    rest.extend(cs);
    // The figure is followed by its "RS" (or nothing).
    if !(rest.is_empty() || rest.starts_with('R') || rest.starts_with('B') || rest.starts_with('8')) {
        return None;
    }
    let v: i32 = d.parse().ok()?;
    (v < 10_000).then_some(if neg { -v } else { v })
}

/// A signed RS change as the ranked table prints it ("+1,002 RS", "-8 RS").
/// OCR reads the minus as "." and glues the "RS" on as "B" ("+1,002B",
/// ".547RS"); a letter before any digit is a digit read as a letter
/// ("-BRS" for "-8 RS"). Only a whole figure, up to its "RS": cut off
/// ("+70,'R5" for "+702 RS") it says nothing.
fn signed_rs(s: &str) -> Option<i32> {
    let t = s.trim();
    let mut cs = t.chars();
    let neg = match cs.next()? {
        '+' => false,
        '-' | '—' | '–' | '.' | '·' | '•' | '_' | '~' => true,
        _ => return None,
    };
    let mut d = String::new();
    let mut comma = None;
    let mut rest = cs.peekable();
    while let Some(&c) = rest.peek() {
        if c.is_ascii_digit() {
            d.push(c);
        } else if c == ',' && !d.is_empty() && comma.is_none() {
            comma = Some(d.len());
        } else if d.is_empty() && let Some(x) = crate::text::digit_like(c) {
            d.push(x);
        } else {
            break;
        }
        rest.next();
    }
    let rest: String = rest.collect();
    if comma.is_some_and(|at| d.len() - at != 3) || !(rest.trim().is_empty() || rest.trim_start().starts_with(['R', 'B'])) {
        return None;
    }
    let v: i32 = d.parse().ok()?;
    (v > 0 && v < 10_000).then_some(if neg { -v } else { v })
}

/// Digits ending a line ("RESPAWNAVAIUBLfW20" -> 20, "...W18 @ 00" -> 18).
/// A line ending in a letter ("...W2F") is a misread and gives nothing.
fn trailing_number(s: &str) -> Option<i32> {
    let s = s.split(" @").next().unwrap_or(s).trim_end();
    let d: String = s.chars().rev().take_while(|c| c.is_ascii_digit()).collect();
    let n: i32 = d.chars().rev().collect::<String>().parse().ok()?;
    (1..=60).contains(&n).then_some(n)
}

fn clean_name(s: &str) -> Option<String> {
    let s = s.trim_matches(|c: char| !c.is_alphanumeric() && c != '#').trim();
    // Distance markers ("23m") from the world HUD are never names.
    let compact: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    if crate::text::is_distance(&compact) {
        return None;
    }
    // Drop trailing cash / score fragments like "+$500"
    let s = s.split(['+', '$']).next().unwrap_or("").trim();
    if s.chars().filter(|c| c.is_alphanumeric()).count() < 2 || s.len() > 40 {
        None
    } else {
        Some(s.to_string())
    }
}

/// The map name from a frame: the post-match header "WINNERS QUICKCASH /
/// GALAXYESTATES" (any map, prettified against the known list), or the intro
/// card in the top-right corner ("KYOTO 1568"), which must match a known map.
/// "10:48" -> 648 seconds.
fn parse_clock(s: &str) -> Option<u32> {
    let s = s.trim().replace('.', ":");
    let (m, sec) = s.split_once(':')?;
    let (m, sec): (u32, u32) = (m.trim().parse().ok()?, sec.trim().parse().ok()?);
    (sec < 60 && m < 60).then_some(m * 60 + sec)
}

/// Kinds of screen text that turn into claims about the game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Claim {
    /// WINNERS / DEFEATED / QUALIFIED / VICTORY.
    Result,
    /// MATCH SUMMARY.
    Summary,
    /// TEAM RESPAWNING IN (your whole team is down).
    TeamWipe,
    /// ELIMINATED BY card, GETTING REVIVED, RESPAWN AVAILABLE IN.
    DeathScreen,
    /// ELIMINATED <victim> / ELIMINATION +250.
    ElimPopup,
    /// The match clock at the top centre.
    MatchClock,
}

/// The red bar along the bottom while you watch a teammate (or fly free):
/// "Comms Wheel" at its left, his name over "PREV / NEXT" at its right. Over
/// your own body it says "Watch Replay" and has neither. Against the pop-ups
/// sorted by eye: read in all 37 of a teammate's, in none of your 20 while
/// dead and 546 while alive (2026-12-22).
fn watching_bar(l: &OcrLine) -> bool {
    l.words.iter().any(|w| w.y >= 0.92 && ((w.x < 0.25 && matches!(w.text.as_str(), "COMMS" | "WHEEL")) || (w.x >= 0.85 && matches!(w.text.as_str(), "PREV" | "NEXT"))))
}

/// A pop-up of yours on screen: its kind, its title's name (once read), and
/// when it was first and last seen. `up`: it still shows. After that, only one
/// whose title has yet to come is kept, while others' titles stand (`waits`:
/// when one last did).
struct PopUp {
    kind: &'static str,
    key: String,
    at: TitleAt,
    first: i64,
    last: i64,
    waits: i64,
    up: bool,
}

/// Where each kind of claim really shows on screen (1080p, as fractions of
/// the frame), measured from every line matching its words in every capture
/// so far. OCR finds the same words in places that mean nothing: a wall
/// poster ("VICTORY PROTOCOL" in Fangwai), tips ("AFK AFTER EVERY RESPAWN
/// IN"), rules text on loading screens. A claim only counts from its place.
/// "ELIMINATED" across the middle of the screen and under it "OPPONENTS REACHED THE CASH
/// TARGET!": they have the match. After a round the second line stands there too, but
/// under "WON ROUND 1" (Fortune Stadium 2026-12-05, 5:00 and 10:04). The pop-up of your
/// own elims is a quarter as high, and the letters are read badly at that size: of the
/// second line often only the first word.
fn beaten_to_it(lines: &[OcrLine]) -> bool {
    let letters = |l: &OcrLine| l.text.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_uppercase();
    let tall = |l: &OcrLine| l.words.iter().map(|w| w.h).fold(0.0f32, f32::max);
    let word = lines.iter().find(|l| tall(l) >= 0.05 && l.words.len() == 1 && (0.2..=0.45).contains(&l.words[0].x) && name_similarity(&letters(l), "ELIMINATED") >= 0.65);
    let Some(word) = word.map(|l| l.words[0].y) else { return false };
    let under = lines.iter().filter(|l| l.words.first().is_some_and(|w| w.y > word && w.y < word + 0.25)).map(letters);
    let won = lines.iter().map(letters).any(|l| l.contains("ROUND"));
    !won && under.into_iter().any(|l| l.starts_with("OPPON"))
}

fn in_zone(claim: Claim, l: &OcrLine) -> bool {
    let Some(w) = l.words.first() else { return false };
    let (x, y) = (w.x, w.y);
    let h = l.words.iter().map(|w| w.h).fold(0.0f32, f32::max);
    match claim {
        // Headers along the top edge (2.8%+ high) or the big centre banner
        // (10%+). Posters and signs are small.
        Claim::Result => h >= 0.022,
        // Top left, small.
        Claim::Summary => y <= 0.16 && x <= 0.45,
        // The bottom bar.
        Claim::TeamWipe => y >= 0.88 && h >= 0.022,
        // The card on the right, GETTING REVIVED mid-screen, the bottom bar.
        Claim::DeathScreen => {
            (x >= 0.6 && (0.1..=0.32).contains(&y)) || ((0.3..=0.6).contains(&x) && (0.44..=0.56).contains(&y)) || (y >= 0.88 && h >= 0.022)
        }
        // Centre, just below the crosshair.
        Claim::ElimPopup => (0.28..=0.62).contains(&x) && (0.55..=0.85).contains(&y),
        // Top centre (another timer sits lower, around 0.087).
        Claim::MatchClock => (0.43..=0.55).contains(&x) && (0.01..=0.07).contains(&y),
    }
}

/// One kill-feed row that left the feed, as one entry: its names as read
/// best, from when it was first seen. A row whose killer was never read is a
/// self-elimination when the killer's place was seen empty, in one picture or
/// more ("> HotGerere", Dec 5 2026 17:29, R2 10:30: up for under a second);
/// else a kill by someone not known ("?"), once read twice 1.5 s apart.
///
/// A name the second look read counts if it is `known` (read by the first look
/// elsewhere, or a team's): else it stays unread.
fn feed_kill(tr: &FeedTrack, known: &dyn Fn(&str) -> bool) -> Option<Signal> {
    let (killer, killer_again, killer_rgb) = tr.killer(known);
    let (mut victim, victim_again, victim_rgb) = tr.victim(known);
    if victim.is_empty() {
        if killer.is_empty() {
            return None;
        }
        // Never read in any picture: a kill (or revive) of someone not known.
        victim = UNREAD_KILLER.to_string();
    }
    let at: Vec<(i64, f32, f32)> = tr.reads.iter().filter(|r| !r.video).filter_map(|r| Some((r.t, r.wide?.2, r.cy))).collect();
    let seen = tr.reads.len().min(u16::MAX as usize) as u16;
    let video = tr.reads.iter().filter(|r| r.video).count().min(u16::MAX as usize) as u16;
    // Every picture's read: the best one may name nobody on the board where
    // another picture of the row reads a player clean (`crate::lobby`).
    let mut reads: Vec<[String; 2]> = Vec::new();
    for r in &tr.reads {
        // (The second look spells no name the first one read.)
        let pair = [(&r.killer, r.again.0 && !killer_again), (&r.victim, r.again.1 && !victim_again)].map(|(n, not)| if not { String::new() } else { n.clone() });
        if !reads.contains(&pair) {
            reads.push(pair);
        }
    }
    if !killer.is_empty() {
        return Some(Signal::Kill { t: tr.first, killer, victim, killer_rgb, victim_rgb, second: true, reads, seen, video, icon: tr.icon(), at });
    }
    let unknown = tr.reads.iter().find_map(|r| r.unknown);
    // A line seen once: its killer's ink and its icon must show ("Seke >
    // HotGerere", Nozomi 2026-12-04 18:31, R1 9:31, the TAB board over it before).
    let nobody = tr.reads.iter().any(|r| r.nobody);
    let shown = nobody || tr.reads.iter().any(|r| r.unknown.is_some() && r.icon.is_some());
    if !shown && (tr.reads.len() < 2 || tr.last - tr.first < 1_500) {
        return None;
    }
    let killer = if nobody { String::new() } else { UNREAD_KILLER.to_string() };
    let unknown = unknown.filter(|_| !nobody);
    Some(Signal::Kill { t: tr.first, killer, victim, killer_rgb: unknown.filter(|c| *c != [0, 0, 0]), victim_rgb, second: true, reads, seen, video, icon: tr.icon(), at })
}

/// The text after a results-header word ("WINNERS QUICKCASH / MAP"), as
/// opposed to a bare line with a "/" in it.
fn rest_is_header(rest: &str, line: &str) -> bool {
    rest.len() < line.len()
}

/// Your team's seed on the card before a ranked round: the number in brackets
/// after its name, top right ("THE RETROS (6)"), which ends where the map's
/// name over it does. A 1 reads as I or l, the closing bracket as J, the name
/// however it likes ("iHfJfT5fTTfRS(7)"); any other number isn't one. The
/// opening bracket reads as a 1 or / too ("THE RETROS 14)", Skyway Stadium
/// 2026-12-24, every time): there are eight teams, so before a digit and a
/// closing bracket it can be nothing else.
fn card_seed(l: &OcrLine) -> Option<u32> {
    let (x, _, w, _) = l.bbox();
    if !(0.935..0.957).contains(&(x + w)) || !(0.120..0.160).contains(&l.cy()) {
        return None;
    }
    let text = l.text.trim();
    let (name, n) = text.strip_suffix([')', 'J', ']'])?.rsplit_once('(').or_else(|| {
        let (at, _) = text.strip_suffix(')')?.char_indices().next_back()?;
        Some((text[..at].strip_suffix(['1', '/'])?, &text[at..text.len() - 1]))
    })?;
    if name.chars().filter(|c| c.is_alphanumeric()).count() < 5 {
        return None;
    }
    match n.trim() {
        "I" | "l" | "|" => Some(1),
        n => n.parse().ok().filter(|n| (1..=8).contains(n)),
    }
}

fn detect_map(maps: &[String], lines: &[OcrLine]) -> Option<String> {
    let known = |s: &str, min: f32| -> Option<String> {
        maps.iter()
            .map(|m| (m, name_similarity(&fold_map(s), &fold_map(m))))
            .filter(|(_, sim)| *sim >= min)
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
            .map(|(m, _)| m.clone())
    };
    for l in lines {
        let u = l.text.trim();
        // "WINNERS QUICKCASH / MAP", "DEFEATED QUICKCA5H / FAN6WAICITY": the
        // post-match header, top left.
        let header = l.words.first().is_some_and(|w| w.x < 0.15 && w.y < 0.12);
        let rest = ["WINNERS ", "WINNER ", "DEFEATED ", "DEFEAT ", "VICTORY ", "ELIMINATED "].iter().find_map(|p| u.strip_prefix(p));
        if let Some(rest) = rest.or(if header && u.contains('/') { Some(u) } else { None }) {
            if let Some((_, map)) = rest.split_once('/') {
                let map = map.trim();
                if norm_alnum(map).chars().count() >= 4 && !map.contains(':') {
                    if let Some(m) = known(map, 0.72) {
                        return Some(m);
                    }
                    // A map we don't know yet only from the results header
                    // itself (WINNERS / DEFEATED ...), never from any "/" in
                    // that corner (ranked's KNOCKOUT ZONE label read as
                    // "...„/OkN01W3BOCQ"), and only when it reads as words:
                    // letters, digits only as a word of their own ("1568"),
                    // not "11 $101 00" off a cash or timer readout.
                    let fixed = map.replace('5', "S");
                    let words_ok = fixed.split_whitespace().all(|w| w.chars().all(|c| c.is_alphabetic() || matches!(c, '\'' | '-')) || w.chars().all(|c| c.is_ascii_digit()));
                    let letters = fixed.chars().filter(|c| c.is_alphabetic()).count();
                    if rest_is_header(rest, u) && words_ok && letters >= 5 {
                        return Some(title_case(&fixed));
                    }
                }
            }
        }
    }
    for l in lines {
        let Some(w) = l.words.first() else { continue };
        if w.x < 0.6 || w.y > 0.12 || l.text.contains('>') || l.words.len() > 3 {
            continue;
        }
        let n = norm_alnum(&l.text).chars().count();
        if let Some(m) = known(&l.text, 0.84) {
            if n <= norm_alnum(&m).chars().count() + 5 {
                return Some(m);
            }
        }
    }
    lines.iter().filter(|l| is_map_heading(l)).find_map(|l| garbled_map(maps, &l.text))
}

/// Whether a line stands where, and as large as, a map's name does: right in
/// the top corner of the screens before a round, twice as tall as the kill
/// feed's names there, or across the top left of the loading screen.
fn is_map_heading(l: &OcrLine) -> bool {
    let Some(w) = l.words.first() else { return false };
    let corner = w.x >= 0.6 && w.y <= 0.06 && w.h >= 0.019;
    let title = w.x < 0.1 && w.y < 0.3 && w.h >= 0.1;
    l.words.len() <= 3 && (corner || title)
}

/// The map a heading names. Its slanted capitals are often read wrong
/// ("6AUXVf5TATf5" is GALAXY ESTATES), but the maps are few and unlike each
/// other: the closest one, when no other comes near. Failing that, the only
/// one that begins as the heading does: "FAN6wmarv" is FANGWAI CITY, whose
/// slanted WAI is never read (2026-12-26 00:21).
fn garbled_map(maps: &[String], text: &str) -> Option<String> {
    let fold = |s: &str| norm_alnum(&fold_map(s));
    // Some headings carry a year ("MONACO 2017").
    let year = |w: &str| w.len() == 4 && w.chars().all(|c| c.is_ascii_digit());
    let short = text.rsplit_once(' ').filter(|(_, last)| year(last)).map(|(name, _)| fold(name));
    let read: Vec<String> = std::iter::once(fold(text)).chain(short).collect();
    let alike = |m: &str| {
        let m = fold(m);
        read.iter().map(|r| 1.0 - levenshtein(r, &m) as f32 / r.chars().count().max(m.chars().count()).max(1) as f32).fold(0.0, f32::max)
    };
    // "Las Vegas" is what a cut "LAS VEGAS STADIUM" looks like.
    let begins_another = |m: &str| maps.iter().any(|o| o != m && fold(o).starts_with(&fold(m)));
    let mut by: Vec<(f32, &String)> = maps.iter().filter(|m| !begins_another(m)).map(|m| (alike(m), m)).collect();
    by.sort_by(|a, b| b.0.total_cmp(&a.0));
    let next = by.get(1).map_or(0.0, |x| x.0);
    if let Some((_, m)) = by.first().filter(|(sim, _)| *sim >= 0.64 && sim - next >= 0.1) {
        return Some((*m).clone());
    }
    let start = read[0].get(..5)?;
    let mut begin = maps.iter().filter(|m| fold(m).starts_with(start));
    begin.next().filter(|_| begin.next().is_none()).cloned()
}

/// Snap a team label read off the scoreboard ("The Setters", "TE JET SETTERS")
/// to the official name. None when nothing is close enough.
pub fn snap_team(names: &[String], raw: &str) -> Option<String> {
    // "&" and "and" are one ("The Shock & Awe" on screen); the full-screen
    // read glues words together, "THE" included ("THESHOCK&AWE").
    let core = |s: &str| -> String {
        let u = s.trim().to_uppercase().replace('&', " AND ");
        let u = ["THE ", "THE'", "TE ", "HE ", "THF "].iter().find_map(|p| u.strip_prefix(p)).unwrap_or(&u).to_string();
        norm_alnum(&u).to_uppercase()
    };
    let glued = |c: String| match c.strip_prefix("THE") {
        Some(rest) if rest.chars().count() >= 4 => rest.to_string(),
        _ => c,
    };
    let c = glued(core(raw));
    if c.chars().count() < 4 {
        return None;
    }
    let mut scored: Vec<(f32, &String)> = names
        .iter()
        .map(|n| {
            let k = glued(core(n));
            let mut sim = name_similarity(&c, &k);
            // A dropped word ("The Setters"): the read is a clean part of the name.
            if c.chars().count() >= 5 && (k.ends_with(&c) || k.starts_with(&c)) {
                sim = sim.max(0.9);
            }
            (sim, n)
        })
        .collect();
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
    let (best, name) = *scored.first()?;
    let runner = scored.get(1).map(|s| s.0).unwrap_or(0.0);
    (best >= 0.6 && best - runner >= 0.1).then(|| name.clone())
}

/// Stylised headings read E as F: undo it for matching against known words.
/// Map names compared with OCR's letter/digit swaps folded ("FAN6WAI" ->
/// "FANGWAI"); applied to both sides, so "Kyoto 1568" still matches itself.
fn fold_map(s: &str) -> String {
    fold_ef(&s.to_uppercase()).chars().map(|c| match c { '6' => 'G', '5' => 'S', '0' => 'O', '1' => 'I', c => c }).collect()
}

fn fold_ef(s: &str) -> String {
    s.chars().map(|c| if c == 'F' { 'E' } else { c }).collect()
}

/// Mode names with OCR spacing normalised ("QUICKCASH" -> "Quick Cash").
fn canonical_mode(s: &str) -> String {
    const MODES: [&str; 12] = ["Cashout (Bots)", "Quick Cash", "Bank It", "Power Shift", "Team Deathmatch", "Terminal Attack", "Head 2 Head", "Point Break", "Practice Range", "World Tour", "Ranked", "Tournament"];
    let k = norm_alnum(s);
    MODES.iter().find(|m| norm_alnum(m) == k).map(|m| m.to_string()).unwrap_or_else(|| title_case(s))
}

fn title_case(s: &str) -> String {
    s.split_whitespace()
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

struct HeaderHit {
    stat: String,
    cx: f32,
    cy: f32,
    single_letter: bool,
}

fn header_hits(prof: &HudProfile, lines: &[OcrLine]) -> Vec<HeaderHit> {
    let mut hits = Vec::new();
    for l in lines {
        for w in &l.words {
            let n = norm_alnum(&w.text);
            for h in &prof.def.rules.scoreboard_headers {
                if h.aliases.iter().any(|a| *a == n) {
                    hits.push(HeaderHit { stat: h.stat.clone(), cx: w.cx(), cy: w.cy(), single_letter: n.len() == 1 });
                }
            }
        }
    }
    // Headings sit on one row. With the wide ones read, a heading word off
    // that row is other text ("Score 20 Eliminations..." in a pinned contract
    // level with your own row).
    let anchors = &prof.def.rules.scoreboard_anchors;
    let mut row_ys: Vec<f32> = hits.iter().filter(|h| anchors.iter().any(|a| a.eq_ignore_ascii_case(&h.stat))).map(|h| h.cy).collect();
    if row_ys.len() >= 2 {
        row_ys.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let row_y = row_ys[row_ys.len() / 2];
        hits.retain(|h| (h.cy - row_y).abs() < 0.015);
    }
    // Single-letter headers (E/A/D/R) only count when several sit on one row,
    // otherwise any stray "A" in the HUD would look like a header.
    let need = prof.def.rules.single_letter_headers_need_full_words.max(1);
    let singles: Vec<(f32, f32)> = hits.iter().filter(|h| h.single_letter).map(|h| (h.cx, h.cy)).collect();
    hits.retain(|h| {
        if !h.single_letter {
            return true;
        }
        let same_row = singles.iter().filter(|(_, y)| (y - h.cy).abs() < 0.012).count();
        same_row >= need + 1
    });
    hits
}

fn count_headers(prof: &HudProfile, lines: &[OcrLine]) -> usize {
    let hits = header_hits(prof, lines);
    let mut stats: Vec<&str> = hits.iter().map(|h| h.stat.as_str()).collect();
    stats.sort();
    stats.dedup();
    stats.len()
}

/// Find the player's row on a scoreboard and read its numbers.
pub fn parse_scoreboard(prof: &HudProfile, player: &str, lines: &[OcrLine]) -> Option<ScoreRow> {
    if player.is_empty() {
        return None;
    }
    let hits = header_hits(prof, lines);
    {
        let mut stats: Vec<&str> = hits.iter().map(|h| h.stat.as_str()).collect();
        stats.sort();
        stats.dedup();
        if stats.len() < prof.def.rules.scoreboard_min_headers {
            return None;
        }
    }
    let all_words: Vec<&OcrWord> = lines.iter().flat_map(|l| l.words.iter()).collect();
    // The post-match tab's columns sit elsewhere: the row-by-row read has it.
    if BoardLayout::measure(&prof.def.rules, lines).is_some_and(|l| l.post) {
        return None;
    }

    // Candidate rows: lines containing the player's name.
    let mut best: Option<(ScoreRow, usize)> = None;
    for l in lines {
        let ws: Vec<&str> = l.words.iter().map(|w| w.text.as_str()).collect();
        let (sim, _i, j) = best_name_match(player, &ws);
        if sim < prof.def.name_similarity || j == 0 {
            continue;
        }
        let name_end_x = l.words[j - 1].x + l.words[j - 1].w;
        let (_, ly, _, lh) = l.bbox();
        let row_cy = ly + lh / 2.0;
        let band = (lh * 0.8).max(0.008);

        // Nearest header occurrence above this row, per stat.
        let mut cols: HashMap<String, (f32, f32)> = HashMap::new();
        for h in &hits {
            let dy = row_cy - h.cy;
            if dy <= 0.0 {
                continue;
            }
            let e = cols.entry(h.stat.clone()).or_insert((h.cx, dy));
            if dy < e.1 {
                *e = (h.cx, dy);
            }
        }
        // OCR rarely reads the single-letter E/A/D/R headers. When the wide
        // anchor headers (COMBAT/SUPPORT/OBJECTIVE) are present, fill missing
        // columns from the profile's known layout.
        let anchors_seen = hits.iter().filter(|h| prof.def.rules.scoreboard_anchors.iter().any(|a| a.eq_ignore_ascii_case(&h.stat))).count();
        if anchors_seen >= 2 {
            let layout = BoardLayout::measure(&prof.def.rules, lines).unwrap_or(BoardLayout::REFERENCE);
            for (stat, x) in &prof.def.rules.scoreboard_columns {
                cols.entry(stat.clone()).or_insert((layout.stat(*x), 0.0));
            }
        }
        if cols.len() < prof.def.rules.scoreboard_min_headers {
            continue;
        }
        let mut col_xs: Vec<f32> = cols.values().map(|v| v.0).collect();
        col_xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let min_spacing = col_xs.windows(2).map(|w| w[1] - w[0]).fold(f32::MAX, f32::min);
        let tol = if min_spacing.is_finite() && min_spacing < 1.0 { (min_spacing * 0.6).min(0.05) } else { 0.04 };

        let nums: Vec<&&OcrWord> = all_words
            .iter()
            .filter(|w| (w.cy() - row_cy).abs() < band && w.x >= name_end_x - 0.002 && parse_cell(&w.text).is_some())
            .collect();

        let mut row = ScoreRow::default();
        let mut used = 0;
        for (stat, (hx, _)) in &cols {
            let cand = nums
                .iter()
                .map(|w| ((w.cx() - hx).abs(), w))
                .filter(|(d, _)| *d < tol)
                .min_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
            if let Some((_, w)) = cand {
                if let Some(v) = parse_cell(&w.text) {
                    let plausible = match stat.as_str() {
                        "elims" | "assists" | "deaths" | "revives" => v <= 99,
                        _ => v <= 999_999,
                    };
                    if plausible {
                        row.set(stat, v);
                        used += 1;
                    }
                }
            }
        }
        // Team cash: nearest $ amount above (within the team block) or on the row.
        let mut cash: Option<(i64, f32)> = None;
        for cl in lines {
            let dy = row_cy - cl.cy();
            if !(-band..=0.30).contains(&dy) {
                continue;
            }
            if let Some(c) = prof.cash.captures(&cl.text) {
                if let Some(v) = c.get(1).and_then(|m| parse_int(m.as_str())) {
                    if cash.map(|(_, d)| dy.abs() < d).unwrap_or(true) {
                        cash = Some((v, dy.abs()));
                    }
                }
            }
        }
        row.team_cash = cash.map(|c| c.0);
        if best.as_ref().map(|b| used > b.1).unwrap_or(used > 0) {
            best = Some((row, used));
        }
    }
    best.map(|b| b.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(text: &str, x: f32, y: f32, wd: f32) -> OcrWord {
        OcrWord { letters: None, again: false, icon: None, clear: None, text: text.into(), x, y, w: wd, h: 0.02, rgb: None }
    }
    /// A kill-feed name: yours or a teammate's (blue), another team's (orange).
    fn own(text: &str, x: f32, y: f32, wd: f32) -> OcrWord {
        wc(text, x, y, wd, [0, 133, 187])
    }
    fn foe(text: &str, x: f32, y: f32, wd: f32) -> OcrWord {
        wc(text, x, y, wd, [240, 110, 0])
    }
    /// What the kill feed means for you, without its entries.
    fn no_rows(s: Vec<Signal>) -> Vec<Signal> {
        s.into_iter().filter(|x| !matches!(x, Signal::Kill { .. })).collect()
    }
    /// A result header word at its real size (2.9% of the frame height).
    fn hw(text: &str, x: f32, y: f32, wd: f32) -> OcrWord {
        OcrWord { h: 0.029, ..w(text, x, y, wd) }
    }
    fn line(words: Vec<OcrWord>) -> OcrLine {
        OcrLine::from_words(words)
    }
    fn obs(t: i64, region: &str, lines: Vec<OcrLine>) -> Observation {
        Observation { video: false, t_ms: t, region: region.into(), lines }
    }
    fn det() -> Detector {
        Detector::new(HudProfile::default_profile(), "Ranger#1234")
    }
    fn drain(d: &mut Detector) -> Vec<Signal> {
        d.flush(i64::MAX)
    }

    #[test]
    fn timer_gives_in_match() {
        let mut d = det();
        let s = d.feed(&obs(1000, "top", vec![line(vec![w("07:42", 0.48, 0.02, 0.04)])]));
        assert!(matches!(s.as_slice(), [Signal::InMatch { t: 1000, .. }]), "{s:?}");
        // rate limited
        assert!(d.feed(&obs(1500, "top", vec![line(vec![w("07:41", 0.48, 0.02, 0.04)])])).is_empty());
    }

    #[test]
    fn killfeed_elim_and_dedupe() {
        let mut d = det();
        let kf = |t| {
            obs(t, "killfeed", vec![line(vec![own("Ranger", 0.75, 0.05, 0.05), w(">", 0.83, 0.05, 0.01), foe("Victim99", 0.86, 0.05, 0.07)])])
        };
        d.feed(&kf(1000));
        d.feed(&kf(1400));
        d.feed(&kf(4000));
        let s = no_rows(drain(&mut d));
        assert_eq!(s.len(), 1);
        match &s[0] {
            Signal::Elim { victim, source, .. } => {
                assert_eq!(victim.as_deref(), Some("VICTIM99"));
                assert_eq!(*source, Source::Killfeed);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    /// Joined once the names are settled (`session::join_pop_ups`), not here.
    #[test]
    fn a_pop_up_and_its_row_are_each_told() {
        let mut d = det();
        d.feed(&obs(1000, "center", vec![line(vec![w("ELIMINATED", 0.45, 0.6, 0.08), w("VICTIM99", 0.54, 0.6, 0.06)])]));
        d.feed(&obs(1300, "killfeed", vec![line(vec![own("Ranger", 0.75, 0.05, 0.05), w(">", 0.83, 0.05, 0.01), foe("Victim99", 0.86, 0.05, 0.07)])]));
        let s: Vec<Signal> = drain(&mut d).into_iter().filter(|x| !matches!(x, Signal::PopupHead { .. })).collect();
        let from: Vec<Source> = s.iter().filter_map(|x| if let Signal::Elim { source, .. } = x { Some(*source) } else { None }).collect();
        assert_eq!(from, vec![Source::Popup, Source::Killfeed], "{s:?}");
    }

    #[test]
    fn killfeed_split_into_separate_ocr_lines() {
        // Real Windows OCR output: each name is its own line.
        let mut d = det();
        d.feed(&obs(1000, "killfeed", vec![
            line(vec![own("Ranger", 0.742, 0.072, 0.028)]),
            line(vec![w(">", 0.84, 0.072, 0.008), foe("Victim99", 0.861, 0.072, 0.044)]),
        ]));
        let s = no_rows(drain(&mut d));
        assert!(matches!(&s[..], [Signal::Elim { victim: Some(v), .. }] if v == "VICTIM99"), "{s:?}");
    }

    fn wc(text: &str, x: f32, y: f32, wd: f32, rgb: [u8; 3]) -> OcrWord {
        OcrWord { rgb: Some(rgb), ..w(text, x, y, wd) }
    }

    #[test]
    fn real_killfeed_revive_is_not_a_death() {
        // "ZtilludEnlez [+] > [FFOLK] Al-Nugnudato": a teammate (same blue)
        // revived the player.
        let mut d = Detector::new(HudProfile::default_profile(), "Al-Nugnudato");
        let blue = [40, 150, 220];
        d.feed(&obs(1000, "killfeed", vec![line(vec![
            wc("ZtilludEnlez", 0.814, 0.025, 0.06, blue),
            w(">", 0.875, 0.026, 0.006),
            wc("Al-Nugnudato", 0.918, 0.025, 0.06, blue),
        ])]));
        // Only the row's kill-feed entry (a revive): no death.
        assert!(drain(&mut d).iter().all(|s| matches!(s, Signal::Kill { .. })));
        // An enemy (pink) killing the player is a death.
        let mut d = Detector::new(HudProfile::default_profile(), "Al-Nugnudato");
        d.feed(&obs(1000, "killfeed", vec![line(vec![
            wc("Snuecfoaditi", 0.813, 0.025, 0.06, [230, 60, 170]),
            w("> Al-Nugnudato", 0.882, 0.026, 0.07),
        ])]));
        let s: Vec<Signal> = drain(&mut d).into_iter().filter(|s| !matches!(s, Signal::Kill { .. })).collect();
        assert!(matches!(&s[..], [Signal::Death { killer: Some(k), .. }] if k == "SNUECFOADITI"), "{s:?}");
    }

    #[test]
    fn real_killfeed_ocr_variants_dedupe() {
        // The same entry read differently across frames.
        let mut d = Detector::new(HudProfile::default_profile(), "Al-Nugnudato");
        for (t, me, sep, victim) in [(1000, "Al-Nugnudato", ">", "Lahcf_4"), (1340, "Al-Nugnudato", "X >", "LAhcf_4"),
            (1700, "AJNugnudato", ">", "LCcf_4"), (2400, "Al-Nugnudatm", "> Lahc", "")] {
            let mut ws = vec![own(me, 0.836, 0.025, 0.06), foe(sep, 0.9, 0.025, 0.01)];
            if !victim.is_empty() { ws.push(foe(victim, 0.937, 0.025, 0.04)); }
            d.feed(&obs(t, "killfeed", vec![line(ws)]));
        }
        let s = drain(&mut d);
        assert_eq!(s.iter().filter(|x| matches!(x, Signal::Elim { .. })).count(), 1, "{s:?}");
    }

    #[test]
    fn revive_pop_up_is_a_revive_and_the_hold_prompt_is_not() {
        // Quick Cash bots 2026-12-04 17:16, 1:24-1:32: the "REVIVE" prompt
        // over Billy for 4 s, then the pop-up "REVIVE Billy" over "REVIVE
        // +200" (read too as "REVIVE 200", "REVIVE + 200") for 3 s.
        let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
        let mut s = Vec::new();
        let at = |x: &str, y: f32| line(vec![w(x, 0.47, y, 0.04)]);
        let score = |x: &str, y: f32| line(vec![OcrWord { rgb: SCORE, ..w(x, 0.47, y, 0.04) }]);
        for t in [84_000, 85_000, 86_000, 87_000, 88_000] {
            s.extend(d.feed(&obs(t, "center", vec![at("REVIVE", 0.507), at("B REVIVE", 0.586)])));
        }
        assert!(!s.iter().any(|x| matches!(x, Signal::Revive { .. })), "{s:?}");
        s.extend(d.feed(&obs(89_000, "center", vec![score("REVIVE 200", 0.693)])));
        s.extend(d.feed(&obs(90_000, "center", vec![at("REVIVE Billy", 0.666), score("REVIVE +200", 0.706)])));
        s.extend(d.feed(&obs(91_000, "center", vec![at("REVIVE", 0.666), score("REVIVE + 200", 0.704)])));
        s.extend(drain(&mut d));
        assert_eq!(s.iter().filter(|x| matches!(x, Signal::Revive { .. })).count(), 1, "{s:?}");
    }

    #[test]
    fn getting_revived_read_without_getting_is_not_your_revive() {
        // Las Vegas 2026-12-05 13:50, R2 4:07 (the real reads): you are down,
        // Gilgo revives you. "GETTING REVIVED" shows mid-screen, above the
        // pop-ups, read once as "REVIVED" alone, then in full. Not a revive
        // of yours (it was one, 2026-12-08).
        let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
        let mut s = Vec::new();
        let at = |x: &str, wx: f32, y: f32| line(vec![w(x, wx, y, 0.03)]);
        s.extend(d.feed(&obs(87_612, "center", vec![at("REVIVED", 0.501, 0.486), at("THANKS", 0.492, 0.586)])));
        s.extend(d.feed(&obs(88_633, "center", vec![line(vec![w("GETTING", 0.444, 0.486, 0.03), w("REVIVED", 0.501, 0.486, 0.03)]), at("THANKS", 0.492, 0.586)])));
        s.extend(drain(&mut d));
        assert!(!s.iter().any(|x| matches!(x, Signal::Revive { .. })), "{s:?}");
    }

    #[test]
    fn real_popup_burst_is_one_elim_and_one_assist() {
        let mut d = Detector::new(HudProfile::default_profile(), "Al-Nugnudato");
        let mut s = Vec::new();
        let frames: [(i64, &[&str]); 6] = [
            (1000, &["ELIMINATION", "250"]),
            (1340, &["BKAMIULUCCUMH", "ELIMINATED", "250"]),
            (1700, &["fliMINATfD", "ELIMINATION"]),
            (2000, &["ELIMINATION ,ZSO., *"]),
            (2400, &["ELIMINATION +250"]),
            (20000, &["ASSIST +100"]),
        ];
        for (t, ls) in frames {
            let lines = ls.iter().enumerate().map(|(i, x)| line(vec![OcrWord { rgb: SCORE, ..w(x, 0.44, 0.67 + i as f32 * 0.03, 0.1) }])).collect();
            s.extend(d.feed(&obs(t, "center", lines)));
        }
        for t in [20340, 20700, 21500, 23000] {
            s.extend(d.feed(&obs(t, "center", vec![line(vec![OcrWord { rgb: SCORE, ..w("ASSIST +100", 0.46, 0.71, 0.08) }])])));
        }
        s.extend(drain(&mut d));
        assert_eq!(s.iter().filter(|x| matches!(x, Signal::Elim { .. })).count(), 1, "{s:?}");
        assert_eq!(s.iter().filter(|x| matches!(x, Signal::Assist { .. })).count(), 1, "{s:?}");
    }

    /// 2026-12-05 19:09, R2 9:37 (the real read): the score line said
    /// "ELIMINATION +350" while the title still was the assist's before it.
    /// The elimination is named by its own title, a second later.
    #[test]
    fn an_elimination_takes_its_own_title_not_the_one_before() {
        let cw = |t: &str, x: f32, y: f32, rgb: Option<[u8; 3]>| OcrWord { rgb, ..w(t, x, y, 0.05) };
        let (orange, yellow) = (Some([254, 125, 0]), Some([250, 237, 15]));
        let score = || line(vec![cw("ELIMINATION", 0.44, 0.705, yellow), cw("350", 0.52, 0.707, yellow)]);
        let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
        let mut s = d.feed(&obs(576_600, "center", vec![line(vec![cw("BT_DWHEBH", 0.50, 0.667, orange)]), score()]));
        for t in [577_600, 578_600] {
            s.extend(d.feed(&obs(t, "center", vec![line(vec![cw("ELIMINATED", 0.45, 0.667, None), cw("KIIBCO", 0.52, 0.667, orange)]), score()])));
        }
        s.extend(drain(&mut d));
        let named: Vec<_> = s.iter().filter_map(|x| if let Signal::Elim { t, victim, .. } = x { Some((*t, victim.as_deref())) } else { None }).collect();
        assert_eq!(named, vec![(576_600, Some("KIIBCO"))], "{s:?}");
        // Its title word misread.
        let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
        let mut s = d.feed(&obs(401_200, "center", vec![line(vec![cw("ELIMINAT?D", 0.45, 0.667, None), cw("SIGRID", 0.52, 0.667, orange)]), score()]));
        s.extend(drain(&mut d));
        assert!(s.iter().any(|x| matches!(x, Signal::Elim { victim: Some(v), .. } if v == "SIGRID")), "{s:?}");
    }

    /// Monaco 2026-12-04 17:16, R1 6:39 (the real read): a marker stood over the
    /// title word, and the score line was read in pieces.
    #[test]
    fn a_score_line_read_in_pieces_tells_what_the_pop_up_is() {
        let cw = |t: &str, x: f32, y: f32, wd: f32, rgb: [u8; 3]| OcrWord { rgb: Some(rgb), ..w(t, x, y, wd) };
        let read = |score: Vec<OcrWord>| {
            let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
            let mut s = d.feed(&obs(399_000, "center", vec![line(vec![cw("•ATE.p'", 0.441, 0.667, 0.05, [202, 138, 95]), cw("GUNHILDA", 0.509, 0.667, 0.05, [254, 42, 182])]), line(score)]));
            s.extend(drain(&mut d));
            s.iter().filter_map(|x| if let Signal::PopupHead { kind, name, .. } = x { Some(format!("{kind} {name}")) } else { None }).collect::<Vec<_>>()
        };
        let (a, b, c) = ([248, 232, 23], [252, 233, 19], [250, 234, 10]);
        assert_eq!(read(vec![cw("ELIMI", 0.437, 0.708, 0.024, a), cw("TION", 0.471, 0.708, 0.0195, b), cw("+", 0.510, 0.711, 0.004, c)]), ["elim GUNHILDA"]);
        // Too little of it says nothing.
        assert_eq!(read(vec![cw("TION", 0.471, 0.708, 0.0195, b), cw("+", 0.510, 0.711, 0.004, c)]), Vec::<String>::new());
    }

    /// 2026-12-06 17:48, R2 5:19 (the real reads): the title word alone, then
    /// "-REVIVE DOLRCIHOHYCUULZ" with the sign counted as its left edge, 7 px
    /// off. One revive.
    #[test]
    fn a_sign_before_the_title_word_is_not_where_it_starts() {
        let cw = |t: &str, x: f32, wd: f32, rgb: Option<[u8; 3]>| OcrWord { rgb, ..w(t, x, 0.667, wd) };
        let blue = Some([0, 151, 211]);
        let score = || line(vec![OcrWord { rgb: Some([250, 240, 16]), ..w("REVIVE 200", 0.46, 0.707, 0.08) }]);
        let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
        let mut s = d.feed(&obs(319_600, "center", vec![line(vec![cw("REVIVE", 0.418, 0.06, None)]), score()]));
        s.extend(d.feed(&obs(320_600, "center", vec![line(vec![cw("-REVIVE", 0.414236, 0.06, None), cw("DOLRCIHOHYCUULZ", 0.4875, 0.09548, blue)]), score()])));
        s.extend(d.feed(&obs(321_600, "center", vec![line(vec![cw("REVIVE", 0.418056, 0.06, None), cw("ÖOLRCIHOHYCUULZ", 0.4875, 0.09548, blue)]), score()])));
        s.extend(d.feed(&obs(322_600, "center", vec![line(vec![cw("REVIVE", 0.417708, 0.06, None), cw("DOLRCIHOHYCUULZ", 0.4875, 0.09548, blue)])])));
        s.extend(drain(&mut d));
        assert_eq!(s.iter().filter(|x| matches!(x, Signal::Revive { .. })).count(), 1, "{s:?}");
        let edges: Vec<bool> = s.iter().filter_map(|x| if let Signal::PopupHead { at, .. } = x { Some(at.word.is_some()) } else { None }).collect();
        assert_eq!(edges, vec![false, true, true], "{s:?}");
        // Its front cut off, it isn't where the word starts either.
        assert!(title_edge(&w("LIMINATED", 0.43, 0.667, 0.08)).is_none());
        assert!(["fliMlNATfD", "ELIMINAT?D", "ELIMINA"].iter().all(|x| title_edge(&w(x, 0.43, 0.667, 0.08)).is_some()));
    }

    /// Las Vegas 2026-12-04 21:43, R1 7:04 (the real read): the "REVIVE" over
    /// a downed teammate read into one line with your pop-up, "REVIVE
    /// ELIMINATED KPOCUV" over "ELIMINATION + 250". The title is the word
    /// before the name: an elimination, no revive (it was a revive,
    /// 2026-12-08).
    #[test]
    fn a_revive_prompt_read_into_the_title_row_is_not_the_title() {
        let cw = |t: &str, x: f32, y: f32, rgb: Option<[u8; 3]>| OcrWord { rgb, ..w(t, x, y, 0.05) };
        let (pink, yellow) = (Some([254, 43, 182]), Some([250, 237, 20]));
        let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
        let mut s = d.feed(&obs(10_000, "center", vec![line(vec![cw("REVIVE", 0.40, 0.668, None), cw("ELIMINATED", 0.45, 0.668, None), cw("KPOCUV", 0.52, 0.668, pink)]), line(vec![cw("ELIMINATION + 250", 0.45, 0.708, yellow)])]));
        s.extend(drain(&mut d));
        assert!(!s.iter().any(|x| matches!(x, Signal::Revive { .. })), "{s:?}");
        assert!(s.iter().any(|x| matches!(x, Signal::PopupHead { kind, .. } if kind == "elim")), "{s:?}");
    }

    /// The pop-up's name is its team-coloured words on the title row: the
    /// slanted title word often reads as junk ("fliMlNATfO"), a bounty ("$100",
    /// yellow, in modes where kills pay cash) is no part of it, and an assist
    /// names the enemy too (pop-up test set 2026-12-06).
    #[test]
    fn popup_name_is_the_team_coloured_words() {
        let cw = |t: &str, x: f32, y: f32, rgb: Option<[u8; 3]>| OcrWord { rgb, ..w(t, x, y, 0.05) };
        let (red, orange, pink, yellow) = (Some([192, 31, 59]), Some([225, 116, 13]), Some([220, 50, 152]), Some([245, 225, 15]));
        let heads = |lines: Vec<OcrLine>| {
            let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
            let mut s = d.feed(&obs(10_000, "center", lines));
            s.extend(drain(&mut d));
            s.into_iter().filter_map(|x| if let Signal::PopupHead { kind, name, .. } = x { Some((kind, name)) } else { None }).collect::<Vec<_>>()
        };
        let score = |t: &str| line(vec![cw(t, 0.45, 0.708, yellow)]);
        let goztek = heads(vec![line(vec![cw("fliMlNATfO", 0.42, 0.666, None), cw("GOZTEK", 0.5, 0.666, red), cw("$100", 0.56, 0.666, yellow)]), score("ELIMINATION + 250")]);
        assert_eq!(goztek, vec![("elim".to_string(), "GOZTEK".to_string())]);
        let gooey = heads(vec![line(vec![cw("ASSIST", 0.43, 0.666, None), cw("BOOUXNOK", 0.5, 0.666, orange)]), score("ASSIST + 100")]);
        assert_eq!(gooey, vec![("assist".to_string(), "BOOUXNOK".to_string())]);
        // The title word not read at all: the score line says what it was.
        let poppy = heads(vec![line(vec![cw("POPPY", 0.5, 0.666, pink)]), score("ELIMINATION + 250")]);
        assert_eq!(poppy, vec![("elim".to_string(), "POPPY".to_string())]);
    }

    /// Stood upright, the title reads ("REVIVE KUURAKZAZZUH") where the score
    /// line under it may not ("200" apart, "REVIVE • 200"): the title alone
    /// is the revive, once (pop-up test set 2026-12-06).
    #[test]
    fn a_revive_title_is_a_revive() {
        let cw = |t: &str, x: f32, rgb: Option<[u8; 3]>| OcrWord { rgb, ..w(t, x, 0.666, 0.05) };
        let title = || line(vec![cw("REVIVE", 0.42, None), cw("KUURAKZAZZUH", 0.5, Some([25, 135, 182]))]);
        let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
        let mut s = d.feed(&obs(10_000, "center", vec![title(), line(vec![w("200", 0.5, 0.708, 0.03)])]));
        s.extend(d.feed(&obs(11_000, "center", vec![title(), line(vec![w("REVIVE • 200", 0.45, 0.708, 0.1)])])));
        s.extend(drain(&mut d));
        assert_eq!(s.iter().filter(|x| matches!(x, Signal::Revive { .. })).count(), 1, "{s:?}");
        // Its line faded, or never drawn (Seoul 2026-12-04 20:32 R1 3:19,
        // Monaco 17:16 R1 9:36): still the revive.
        let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
        let mut s = d.feed(&obs(10_000, "center", vec![title()]));
        s.extend(drain(&mut d));
        assert_eq!(s.iter().filter(|x| matches!(x, Signal::Revive { .. })).count(), 1, "{s:?}");
    }

    /// The hold-to-revive prompt over a downed teammate (skull, "REVIVE",
    /// sometimes the teammate's name tag above) sits in the pop-up's place,
    /// and its word can read in the team colour (Monaco 2026-12-04 17:16,
    /// 1:23, 15 such prompts in 21 games, 2026-12-07). It names nobody beside
    /// it; the pop-up's title does.
    #[test]
    fn a_hold_prompt_names_nobody_and_is_no_revive() {
        let cw = |t: &str, x: f32, y: f32, rgb: Option<[u8; 3]>| OcrWord { rgb, ..w(t, x, y, 0.05) };
        let cyan = Some([25, 135, 182]);
        let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
        let mut s = Vec::new();
        for t in [83_000, 84_000, 85_000] {
            s.extend(d.feed(&obs(t, "center", vec![line(vec![cw("REVIVE", 0.55, 0.66, cyan)])])));
        }
        s.extend(d.feed(&obs(86_000, "center", vec![line(vec![cw("DOLRCIHOHYCUULZ", 0.52, 0.58, Some([60, 200, 90]))]), line(vec![cw("REVIVE", 0.54, 0.64, None)])])));
        s.extend(drain(&mut d));
        assert!(!s.iter().any(|x| matches!(x, Signal::Revive { .. })), "{s:?}");
    }

    /// Las Vegas 2026-12-05 12:55, 10:34 (the real reads): the round's figures
    /// after it ended, "Eliminations 5 5" over "Assists", no pop-up's place.
    #[test]
    fn a_figure_on_the_rounds_summary_is_no_assist() {
        let cw = |t: &str, x: f32, y: f32, rgb: [u8; 3]| OcrWord { rgb: Some(rgb), ..w(t, x, y, 0.03) };
        let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
        let mut s = d.feed(&obs(634_000, "center", vec![
            line(vec![cw("Support", 0.28, 0.691, [108, 67, 82]), cw("Score", 0.30, 0.691, [113, 73, 88])]),
            line(vec![cw("cns", 0.30, 0.722, [181, 129, 30]), cw("5", 0.40, 0.718, [197, 144, 40]), cw("Glikpipumvpb", 0.44, 0.718, [184, 132, 21]), cw("5", 0.56, 0.718, [197, 144, 39])]),
            line(vec![cw("Eliminations", 0.28, 0.719, [182, 131, 20])]),
            line(vec![cw("Assists", 0.44, 0.746, [186, 131, 31])]),
            line(vec![cw("Assists", 0.28, 0.746, [120, 71, 88])]),
        ]));
        s.extend(drain(&mut d));
        assert!(!s.iter().any(|x| matches!(x, Signal::Elim { .. } | Signal::Assist { .. } | Signal::Revive { .. } | Signal::PopupHead { .. })), "{s:?}");
    }

    /// Score lines stack: the newest just under the title, older ones fading
    /// below it (pop-up test set 2026-12-06: TEAM WIPE BONUS over an old
    /// "ELIMINATION", DEFENSE BONUS over an old "ASSIST"). Those older
    /// lines' events were read when their own pop-up showed.
    #[test]
    fn old_score_lines_are_no_new_event() {
        let at = |ls: &[&str]| ls.iter().zip([(0.666f32, None), (0.708, SCORE), (0.738, SCORE)]).map(|(x, (y, rgb))| line(vec![OcrWord { rgb, ..w(x, 0.44, y, 0.1) }])).collect::<Vec<_>>();
        for ls in [&["TfAMWIPf BOWS", "TEAM WIPE +500", "ELIMINATION"][..], &["DEFENSE BOWS", "DEFENSE +200", "ASSIST"][..], &["CASHOUT STARTED BONUS", "CASHOUT STARTED +1000", "REVIVE +200"][..]] {
            let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
            let mut s = d.feed(&obs(10_000, "center", at(ls)));
            s.extend(drain(&mut d));
            assert!(!s.iter().any(|x| matches!(x, Signal::Elim { .. } | Signal::Assist { .. } | Signal::Revive { .. })), "{ls:?}: {s:?}");
        }
    }

    /// A score line's yellow.
    const SCORE: Option<[u8; 3]> = Some([251, 242, 26]);

    /// A picture of a pop-up: its time, title and score line. The title: its
    /// word (empty: unread), where that starts, and the name with its place
    /// and colour (none: a bonus's).
    type Picture<'a> = (i64, Option<(&'a str, f32, Option<(&'a str, f32, [u8; 3])>)>, Option<&'a str>);

    /// Your pop-ups as counted from those pictures.
    fn counted(frames: &[Picture]) -> Vec<(i64, &'static str, Option<String>)> {
        let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
        let mut s = Vec::new();
        for (t, title, score) in frames {
            let mut ls = Vec::new();
            if let Some((word, x, name)) = title {
                let second = name.map_or(OcrWord { rgb: SCORE, ..w("BONUS", 0.517, 0.667, 0.033) }, |(n, x, c)| wc(n, x, 0.667, 0.06, c));
                ls.push(line(if word.is_empty() { vec![second] } else { vec![w(word, *x, 0.667, 0.035), second] }));
            }
            if let Some((what, sum)) = score.and_then(|x| x.split_once('+')) {
                ls.push(line(vec![OcrWord { rgb: SCORE, ..w(what.trim(), 0.44, 0.7075, 0.05) }, OcrWord { rgb: SCORE, ..w(sum, 0.5184, 0.706, 0.02) }]));
            }
            // (A picture's other parts come first, as in a game.)
            s.extend(d.feed(&obs(*t, "killfeed", vec![])));
            s.extend(d.feed(&obs(*t, "center", ls)));
        }
        s.extend(drain(&mut d));
        s.into_iter()
            .filter_map(|x| match x {
                Signal::Revive { t, name } => Some((t, "revive", name)),
                Signal::Assist { t, name } => Some((t, "assist", name)),
                Signal::Elim { t, victim, .. } => Some((t, "elim", victim)),
                _ => None,
            })
            .collect()
    }

    /// Titles queue and score lines don't. The real reads, one revive each:
    /// Seoul 2026-12-22 20:19, 3:15 (it waits for LOLOLOLOLOLOLWDD's title) and
    /// Bernal 21:22, 35:29 (for PABBI-RUZO's and TEAM WIPE's, "BONUS" once read
    /// "BOWS"). Each counted twice, the owner's first wrong totals in weeks.
    #[test]
    fn a_title_that_waited_is_no_second_event() {
        let (orange, blue) = ([254, 125, 0], [0, 150, 213]);
        let elim = Some(("ELIMINATED", 0.4064, Some(("LOLOLOLOLOLOLWDD", 0.4997, orange))));
        let ward = |n: &'static str| Some(("REVIVE", 0.4309, Some((n, 0.4998, blue))));
        let seoul = counted(&[
            (195_500, elim, Some("REVIVE +1200")),
            (196_500, Some(("", 0.0, Some(("UGOLE", 0.4753, [218, 112, 13])))), Some("REVIVE +1200")),
            (197_500, Some(("", 0.0, Some(("LOLOLOLOLOLOLWDD", 0.4997, orange)))), None),
            (199_500, ward("DFECD"), None),
            (200_500, ward("CAEDFECD"), None),
            (201_600, ward("SCUEEDFECD"), None),
        ]);
        assert_eq!(seoul.iter().filter(|x| x.1 == "revive").collect::<Vec<_>>(), vec![&(195_500, "revive", Some("DFECD".to_string()))]);
        let wipe = Some(("TEAM WIPE", 0.4514, None));
        let queue = |kind: &'static str, word: &'static str, n: &'static str, c: [u8; 3], score: &'static str| {
            let title = Some((word, 0.4361, Some((n, 0.5056, c))));
            let cabo = Some((if kind == "elim" { "ASSIST" } else { "ELIMINATED" }, 0.4110, Some(("PABBIRUZO", 0.5045, orange))));
            counted(&[
                (88_700, cabo, Some(if kind == "elim" { "ASSIST +750" } else { "ELIMINATION +750" })),
                (89_700, Some(("", 0.0, Some(("PABBI(EO", 0.5045, [223, 121, 30])))), Some(score)),
                (90_700, wipe, Some("TEAM WIPE +1200")),
                (91_700, wipe, Some("TEAM WIPE +1200")),
                (92_700, wipe, None),
                (94_800, title, None),
                (95_800, title, None),
            ])
            .into_iter()
            .filter(|x| x.1 == kind)
            .collect::<Vec<_>>()
        };
        // A revive, an assist and an elimination alike.
        assert_eq!(queue("revive", "REVIVE", "DECKPZATB", blue, "REVIVE •+950"), vec![(89_700, "revive", Some("DECKPZATB".into()))]);
        assert_eq!(queue("assist", "ASSIST", "SEKE", orange, "ASSIST +950"), vec![(89_700, "assist", Some("SEKE".into()))]);
        assert_eq!(queue("elim", "ELIMINATED", "SEKE", orange, "ELIMINATION +950"), vec![(89_700, "elim", Some("SEKE".into()))]);
    }

    /// Two revives a few seconds apart stay two: both told by one score line
    /// under another title, their own after it; the second with a score line of
    /// its own; and a title with none left, after nothing that waited.
    #[test]
    fn two_revives_close_together_are_two() {
        let blue = [0, 150, 213];
        let (a, b) = (Some(("REVIVE", 0.4309, Some(("SCUEEDFECD", 0.4998, blue)))), Some(("REVIVE", 0.4361, Some(("DECKPZATB", 0.5056, blue)))));
        let wipe = Some(("TEAM WIPE", 0.4514, None));
        let names = |f: &[Picture]| counted(f).into_iter().map(|x| x.2.unwrap_or_default()).collect::<Vec<_>>();
        assert_eq!(names(&[(1_000, wipe, Some("REVIVE +700")), (2_000, wipe, Some("REVIVE +900")), (3_000, wipe, None), (4_000, wipe, None), (5_000, a, None), (6_000, a, None), (8_000, b, None)]), ["SCUEEDFECD", "DECKPZATB"]);
        assert_eq!(names(&[(1_000, wipe, Some("REVIVE +700")), (2_000, wipe, None), (3_000, a, None), (6_000, b, Some("REVIVE +200"))]), ["SCUEEDFECD", "DECKPZATB"]);
        assert_eq!(names(&[(1_000, a, Some("REVIVE +200")), (4_000, b, None)]), ["SCUEEDFECD", "DECKPZATB"]);
        // The first one's title never read, the second one's with its own line.
        assert_eq!(names(&[(1_000, wipe, Some("REVIVE +700")), (2_000, wipe, None), (4_000, wipe, None), (6_000, b, Some("REVIVE +200"))]), ["", "DECKPZATB"]);
    }

    /// Over your body the game writes your name and "REVIVE" for your
    /// teammates, in white, at a pop-up's height when you look at it so (the
    /// real reads, Seoul 2026-12-22 20:19, 9:38 and Galaxy 20:31, 15:34).
    #[test]
    fn the_marker_on_your_own_body_is_no_revive_of_yours() {
        for (name, rgb, y, word) in [("notuerere", [13, 122, 144], 0.6620, Some([66, 110, 90])), ("IoxUerere", [8, 103, 143], 0.6661, None)] {
            let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
            let mut s = d.feed(&obs(9_000, "center", vec![line(vec![wc(name, 0.4337, y, 0.032, rgb)]), line(vec![OcrWord { rgb: word, ..w("REVIVE", 0.4382, y + 0.0654, 0.023) }])]));
            s.extend(drain(&mut d));
            assert!(!s.iter().any(|x| matches!(x, Signal::Revive { .. } | Signal::PopupHead { .. })), "{s:?}");
        }
    }

    /// Bernal 2026-12-22 21:22, 22:14 (the real reads): "HotGerere >
    /// Cashout_Bmooyx" stood clear in the feed for eight pictures and was
    /// taken for the HUD's word. In a feed row's place and a team's colour it
    /// is a name, and so after a title's word; the scoreboard's headings are
    /// none, in whatever colour they read.
    #[test]
    fn a_player_may_be_called_like_a_hud_word() {
        let purple = [126, 58, 206];
        let feed = |ws: Vec<OcrWord>| {
            let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
            let mut s = Vec::new();
            for t in [1_000, 2_000, 3_000] {
                s.extend(d.feed(&obs(t, "killfeed", vec![line(ws.clone())])));
            }
            s.extend(drain(&mut d));
            s.into_iter().filter_map(|x| if let Signal::Kill { killer, victim, .. } = x { Some((killer, victim)) } else { None }).collect::<Vec<_>>()
        };
        let (me, bmooyx) = (|| wc("HotGerere", 0.8062, 0.0603, 0.037, [7, 125, 169]), || wc("Cashout_Bmooyx", 0.9072, 0.0598, 0.057, purple));
        assert_eq!(feed(vec![me(), bmooyx()]), vec![("HotGerere".to_string(), "Cashout_Bmooyx".to_string())]);
        assert_eq!(feed(vec![wc("Cashout_Bmooyx", 0.80, 0.0603, 0.057, purple), wc("HotGerere", 0.928, 0.0603, 0.037, [7, 125, 169])]), vec![("Cashout_Bmooyx".to_string(), "HotGerere".to_string())]);
        // Las Vegas 2026-12-04 21:43 (the real reads).
        assert_eq!(feed(vec![wc("COMBAT", 0.6677, 0.1464, 0.030, [117, 91, 43]), wc("SUPPORT", 0.7661, 0.1464, 0.033, [119, 93, 49]), wc("OBJECTIVE", 0.8651, 0.1464, 0.035, [125, 98, 60])]), vec![]);
        // Monaco 2026-12-04 18:54 (the real reads).
        assert_eq!(feed(vec![wc("STANDARD15SUf", 0.8091, 0.0594, 0.060, [148, 32, 53]), wc("I", 0.9335, 0.0552, 0.001, [140, 24, 45]), wc("nn", 0.9455, 0.0566, 0.017, [141, 24, 45])]), vec![]);
        let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
        let mut s = d.feed(&obs(1_000, "center", vec![line(vec![w("ELIMINATED", 0.4094, 0.6669, 0.058), wc("CASHOUT", 0.5026, 0.6669, 0.044, [151, 63, 254]), wc("BMOOYX", 0.5530, 0.6669, 0.039, [152, 64, 254])])]));
        s.extend(drain(&mut d));
        assert!(s.iter().any(|x| matches!(x, Signal::Elim { victim: Some(v), .. } if v == "CASHOUTBMOOYX")), "{s:?}");
    }

    /// Every assist has its own title; the number beside it is a running total
    /// of everything recent, never a count. The real reads: Quick Cash
    /// 2026-12-04 17:16 5:53 (two at once: "+200" under the first name, the
    /// second title after it), Bernal 2026-12-05 19:09 R1 2:57, Las Vegas
    /// 2026-12-06 17:48 R1 9:00, and Las Vegas 2026-12-04 21:43 R2 6:32 (its
    /// score line under the cashout's title, then its own).
    #[test]
    fn each_assist_title_is_one_assist() {
        let title = |n: &str| line(vec![w("ASSIST", 0.42, 0.666, 0.05), OcrWord { rgb: Some([220, 50, 152]), ..w(n, 0.5, 0.666, 0.06) }]);
        let score = |x: &str| line(vec![OcrWord { rgb: SCORE, ..w(x, 0.44, 0.708, 0.1) }]);
        let cashout = || line(vec![w("CASHOUT", 0.40, 0.666, 0.05), w("COMPLETE", 0.45, 0.666, 0.05), OcrWord { rgb: SCORE, ..w("BONUS", 0.51, 0.666, 0.05) }]);
        let assists = |frames: Vec<(i64, Vec<OcrLine>)>| {
            let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
            let mut s = Vec::new();
            for (t, ls) in frames {
                s.extend(d.feed(&obs(t, "center", ls)));
            }
            s.extend(drain(&mut d));
            s.into_iter().filter_map(|x| if let Signal::Assist { t, name } = x { Some((t, name.unwrap_or_default())) } else { None }).collect::<Vec<_>>()
        };
        let one = |t: i64, n: &str| (t, n.to_string());
        let two_at_once = vec![(1_000, vec![title("SIGRID"), score("ASSIST +200")]), (2_000, vec![title("SIGRID"), score("ASSIST +200")]), (3_000, vec![title("GUNHILDA"), score("ASSIST +200")])];
        assert_eq!(assists(two_at_once), vec![one(1_000, "SIGRID"), one(3_000, "GUNHILDA")]);
        let bernal = vec![(1_000, vec![title("MGHTB"), score("ASSIST +100")]), (2_000, vec![title("MGPTB")]), (3_000, vec![title("MGPTB"), score("ASSIST +100")]), (4_000, vec![title("DAANVA"), score("ASSIST +200")]), (5_000, vec![title("DAANVA%IE"), score("ASSIST +200")])];
        assert_eq!(assists(bernal), vec![one(1_000, "MGHTB"), one(4_000, "DAANVA")]);
        let vegas = vec![(1_000, vec![score("ASSIST +100")]), (2_000, vec![title("NONNWLICIU"), score("ASSIST +100")]), (4_000, vec![score("ASSIST +150")]), (5_000, vec![title("YNAUNVAUZAL"), score("ASSIST +200")])];
        assert_eq!(assists(vegas), vec![one(1_000, "NONNWLICIU"), one(5_000, "YNAUNVAUZAL")]);
        // (The title's word unread, the next one in an orange light.)
        let complete = line(vec![OcrWord { rgb: Some([151, 70, 7]), ..w("COMPLETE", 0.45, 0.648, 0.05) }, OcrWord { rgb: Some([254, 236, 0]), ..w("BONUS", 0.51, 0.648, 0.033) }]);
        let cash = vec![(700, vec![complete, score("ASSIST +300")]), (1_200, vec![title("NETSIUD2YUUC"), score("ASSIST +300")])];
        assert_eq!(assists(cash), vec![one(700, "NETSIUD2YUUC")]);
        // (Told by its yellow: the orange nearest to it, a player called so.)
        let called = line(vec![OcrWord { rgb: Some([255, 255, 255]), ..w("ASSIST", 0.44, 0.667, 0.04) }, OcrWord { rgb: Some([210, 110, 9]), ..w("BONUS", 0.5, 0.667, 0.05) }]);
        assert_eq!(assists(vec![(1_000, vec![called, score("ASSIST +100")])]), vec![one(1_000, "BONUS")]);
        let cash = vec![(1_000, vec![cashout(), score("ASSIST +300")]), (1_250, vec![score("ASSIST +300")]), (1_500, vec![title("NETSIUD2YUUC"), score("ASSIST +300")])];
        assert_eq!(assists(cash), vec![one(1_000, "NETSIUD2YUUC")]);
    }

    /// Las Vegas 2026-12-05 18:50, R2 3:05 (the real reads): ASSIST MGPTB,
    /// then ASSIST [UGFK] RK1 with the name unread. Its title starts somewhere
    /// else and the total went up: two assists. The first title's own word,
    /// read without the name, is no second one.
    #[test]
    fn a_title_with_its_name_unread_is_told_by_its_place() {
        let title = |x: f32| line(vec![w("ASSIST", x, 0.666, 0.033)]);
        let mgptb = || line(vec![OcrWord { rgb: Some([152, 64, 254]), ..w("MGPTB", 0.5170, 0.666, 0.031) }]);
        let score = |n: &str| line(vec![OcrWord { rgb: SCORE, ..w("ASSIST", 0.4615, 0.708, 0.029) }, OcrWord { rgb: SCORE, ..w(n, 0.5184, 0.706, 0.019) }]);
        let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
        let mut s = Vec::new();
        for (t, ls) in [
            (1_000, vec![mgptb(), score("100")]),
            (2_000, vec![title(0.4524), score("100")]),
            (3_000, vec![title(0.4597), score("200")]),
            (4_000, vec![score("200")]),
            (5_000, vec![title(0.4597), score("200")]),
        ] {
            s.extend(d.feed(&obs(t, "center", ls)));
        }
        s.extend(drain(&mut d));
        let got: Vec<_> = s.iter().filter_map(|x| if let Signal::Assist { t, name } = x { Some((*t, name.as_deref())) } else { None }).collect();
        assert_eq!(got, vec![(1_000, Some("MGPTB")), (3_000, None)], "{s:?}");
    }

    /// Monaco 2026-12-23 23:18, R2 at 23:33:11 (the real reads): ASSIST
    /// BIMCKVKOB, only its word read, then ASSIST MONCUZPIPB, only its name.
    /// A title is centred: one that starts where the first did ends before
    /// this one does. With the total gone up, two assists.
    #[test]
    fn a_name_ending_past_the_first_titles_end_is_another_title() {
        let word = |t: &str| line(vec![w(t, 0.4415, 0.667, 0.033)]);
        let name = |n: &str, x: f32, wd: f32| line(vec![OcrWord { rgb: Some([254, 125, 0]), ..w(n, x, 0.667, wd) }]);
        let score = |n: &str| line(vec![OcrWord { rgb: SCORE, ..w("ASSIST", 0.4615, 0.708, 0.029) }, OcrWord { rgb: SCORE, ..w(n, 0.5184, 0.706, 0.019) }]);
        let assists = |second: OcrLine, total: &str| {
            let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
            let mut s = Vec::new();
            for (t, ls) in [(1_517, vec![score("100")]), (2_525, vec![word("ASSIST"), score("100")]), (3_539, vec![word("A5515T"), score("100")]), (4_554, vec![second, score(total)])] {
                s.extend(d.feed(&obs(t, "center", ls)));
            }
            s.extend(drain(&mut d));
            s.into_iter().filter_map(|x| if let Signal::Assist { t, name } = x { Some((t, name)) } else { None }).collect::<Vec<_>>()
        };
        assert_eq!(assists(name("MONCUZPIPB", 0.49965, 0.0632), "200"), vec![(1_517, None), (4_554, Some("MONCUZPIPB".into()))]);
        // His own name, read later: one, however the total grew.
        assert_eq!(assists(name("BIMCKVKOB", 0.5031, 0.0552), "200"), vec![(1_517, Some("BIMCKVKOB".into()))]);
        // Only part of it: it ends too early, which says nothing.
        assert_eq!(assists(name("BIMCKV", 0.5031, 0.0370), "200"), vec![(1_517, Some("BIMCKV".into()))]);
    }

    /// Las Vegas 2026-12-04 21:43, R1 6:32: "ELIMINATION +250" with no title,
    /// ever, and no feed row. It is a kill of nobody known; the title two
    /// seconds later is a revive's, and a later kill's title is that kill's.
    #[test]
    fn a_score_line_with_no_title_is_a_nameless_kill() {
        let score = |x: &str| line(vec![OcrWord { rgb: SCORE, ..w(x, 0.44, 0.708, 0.1) }]);
        let title = |k: &str, n: &str, c: [u8; 3]| line(vec![w(k, 0.42, 0.666, 0.05), OcrWord { rgb: Some(c), ..w(n, 0.5, 0.666, 0.06) }]);
        let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
        let mut s = Vec::new();
        for (t, ls) in [
            (1_000, vec![score("ELIMINATION +250")]),
            (2_000, vec![score("ELIMINATION +250")]),
            (3_000, vec![title("REVIVE", "GILGOZXUSSIRZ", [25, 135, 182]), score("REVIVE +450")]),
            (4_000, vec![title("REVIVE", "GILGOZXUSSIRZ", [25, 135, 182]), score("REVIVE +450")]),
            (4_700, vec![title("ELIMINATED", "SEKE", [220, 50, 152]), score("ELIMINATION +700")]),
        ] {
            s.extend(d.feed(&obs(t, "center", ls)));
        }
        s.extend(drain(&mut d));
        let elims: Vec<_> = s.iter().filter_map(|x| if let Signal::Elim { t, victim, .. } = x { Some((*t, victim.as_deref())) } else { None }).collect();
        assert_eq!(elims, vec![(1_000, None), (4_700, Some("SEKE"))], "{s:?}");
        assert_eq!(s.iter().filter(|x| matches!(x, Signal::Revive { .. })).count(), 1, "{s:?}");
    }

    /// Skyway 2026-12-24 22:22, R1 4:13 (the real reads): the tag's box and a
    /// blue wall hid most of the name in the second picture. One revive.
    #[test]
    fn a_title_read_in_part_the_second_time_is_one_event() {
        let title = |name: &str, x: f32| line(vec![OcrWord { rgb: Some([240, 240, 240]), ..w("REVIVE", 0.42535, 0.66, 0.05) }, OcrWord { rgb: Some([25, 135, 182]), ..w(name, x, 0.66, 0.5762 - x) }]);
        let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
        let mut s = Vec::new();
        for (t, name, x) in [(1_000, "GILGOZXUSSIRZ", 0.4948), (2_000, "SIRZ", 0.5534), (3_000, "GILGOZXUSSIRZ", 0.4944)] {
            s.extend(d.feed(&obs(t, "center", vec![title(name, x)])));
        }
        s.extend(drain(&mut d));
        assert_eq!(s.iter().filter(|x| matches!(x, Signal::Revive { .. })).count(), 1, "{s:?}");
    }

    /// Las Vegas 2026-12-05 13:50, round 1, 11:07 (the real reads): you
    /// eliminate bmavjrills, then Gmisszv. Gmisszv's feed row never reads
    /// (the name blank), and the pop-up keeps bmavjrills's name, but says
    /// "DOUBLE ELIMINATION" (+250 then +500): two kills.
    #[test]
    fn double_elimination_popup_is_two_kills() {
        let at = |ls: &[&str]| ls.iter().enumerate().map(|(i, x)| line(vec![w(x, 0.44, 0.667 + i as f32 * 0.04, 0.1)])).collect::<Vec<_>>();
        // Each kill is told by its pop-up, and by its row where that was read.
        let elims = |s: &[Signal], from: Source| s.iter().filter_map(|x| if let Signal::Elim { t, victim, source, .. } = x { (*source == from).then(|| (*t, victim.clone())) } else { None }).collect::<Vec<_>>();
        let (b, o) = ([6, 126, 173], [215, 109, 10]);
        let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
        let mut s = Vec::new();
        s.extend(d.feed(&obs(246_547, "center", at(&["ELIMINATED BMAVJRIES", "ELIMINATION +250"]))));
        s.extend(d.feed(&Observation { video: false, t_ms: 246_547, region: "killfeed".into(), lines: vec![kf_row(0.033, "HotGerere", b, "bmavjrills", o)] }));
        s.extend(d.feed(&obs(247_548, "center", at(&["ELIMINATED BMAVJRIES", "DOUBLE ELIMINATION +250"]))));
        s.extend(d.feed(&Observation { video: false, t_ms: 247_548, region: "killfeed".into(), lines: vec![kf_row(0.067, "HotGerere", b, "bmavjrills", o)] }));
        s.extend(d.feed(&obs(248_563, "center", at(&["ATfD", "+500", "DOIjBLE ELIMINATION"]))));
        s.extend(d.feed(&obs(249_563, "center", at(&["ELIMW/TfD", "+500"]))));
        s.extend(drain(&mut d));
        let e = elims(&s, Source::Popup);
        assert_eq!((e.len(), elims(&s, Source::Killfeed).len()), (2, 1), "{s:?}");
        assert!(e.iter().any(|x| x.1.as_deref().is_some_and(|v| v.starts_with("BMAVJRI"))), "{s:?}");
        // Both rows read (a usual double kill): still two, not three.
        let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
        let mut s = Vec::new();
        s.extend(d.feed(&obs(100_000, "center", at(&["ELIMINATED SEKE", "ELIMINATION +250"]))));
        s.extend(d.feed(&Observation { video: false, t_ms: 100_000, region: "killfeed".into(), lines: vec![kf_row(0.033, "HotGerere", b, "Seke", o)] }));
        s.extend(d.feed(&obs(101_000, "center", at(&["ELIMINATED DATNUIZAT", "DOUBLE ELIMINATION +500"]))));
        s.extend(d.feed(&Observation { video: false, t_ms: 101_000, region: "killfeed".into(), lines: vec![kf_row(0.033, "HotGerere", b, "Datnuizat", o), kf_row(0.067, "HotGerere", b, "Seke", o)] }));
        s.extend(d.feed(&obs(102_000, "center", at(&["DOUBLE ELIMINATION +500"]))));
        s.extend(d.feed(&Observation { video: false, t_ms: 102_000, region: "killfeed".into(), lines: vec![kf_row(0.033, "HotGerere", b, "Datnuizat", o), kf_row(0.067, "HotGerere", b, "Seke", o)] }));
        s.extend(drain(&mut d));
        assert_eq!((elims(&s, Source::Popup).len(), elims(&s, Source::Killfeed).len()), (2, 2), "{s:?}");
    }

    /// Skyway 2026-12-04 22:23, 2:47: the death card "ELIMINATED BY: [ATUFK]
    /// GILGOZXUSSIRZ" was read "by ATUFK". The clan tag is never the name.
    #[test]
    fn the_killers_clan_tag_is_not_his_name() {
        let d = Detector::new(HudProfile::default_profile(), "HotGerere");
        let k = |lines: Vec<OcrLine>| d.extract_killer(&lines, 0);
        // The tag on the heading's line, the name beside it as its own line.
        assert_eq!(k(vec![line(vec![w("ELIMINATED", 0.62, 0.2, 0.05), w("BY:", 0.675, 0.2, 0.02), w("ATUFK", 0.7, 0.2, 0.03)]), line(vec![w("GILGOZXUSSIRZ", 0.74, 0.2, 0.08)])]).as_deref(), Some("GILGOZXUSSIRZ"));
        // Tag and name on one line.
        assert_eq!(k(vec![line(vec![w("ELIMINATED", 0.62, 0.2, 0.05), w("BY:", 0.675, 0.2, 0.02), w("ATUFK", 0.7, 0.2, 0.03), w("GILGOZXUSSIRZ", 0.74, 0.2, 0.08)])]).as_deref(), Some("GILGOZXUSSIRZ"));
        // A short name alone stays, whatever sits lower down.
        assert_eq!(k(vec![line(vec![w("ELIMINATED", 0.62, 0.2, 0.05), w("BY:", 0.675, 0.2, 0.02), w("OGUI", 0.7, 0.2, 0.03)]), line(vec![w("RESPAWN AVAILABLE IN", 0.62, 0.3, 0.1)])]).as_deref(), Some("OGUI"));
    }

    /// Las Vegas 2026-12-04, Match 2, 7:59-8:05, the pop-up pictures as read:
    /// each kill's header names its victim, stylised and half read.
    #[test]
    fn pop_up_headers_name_the_kill_and_the_revive() {
        let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
        let frames: [(i64, Vec<OcrLine>); 6] = [
            (776_883, vec![line(vec![w("fliMINATfD", 0.426, 0.666, 0.06)]), line(vec![w("ELIMINATION", 0.412, 0.708, 0.06), w("250", 0.476, 0.708, 0.02), w("+250", 0.51, 0.706, 0.03)])]),
            (778_905, vec![line(vec![w("11MINATfD", 0.432, 0.664, 0.06), w("=grmrnbbb", 0.494, 0.666, 0.07)]), line(vec![w("19m", 0.397, 0.685, 0.02)])]),
            (781_956, vec![line(vec![w("f11MINATf", 0.418, 0.661, 0.06), w("•zoS12KUMDUF2", 0.481, 0.666, 0.09)])]),
            // Team wipe and score lines: nobody.
            (782_964, vec![line(vec![w("TfAMWIPf", 0.452, 0.666, 0.06), w("BOW", 0.516, 0.666, 0.03)]), line(vec![w("ELIMINATION", 0.437, 0.738, 0.06), w("+250", 0.51, 0.706, 0.03)])]),
            // Nozomi 21:11, Match 2, 1:30.
            (900_000, vec![line(vec![w("REVIVE", 0.424, 0.666, 0.05), w("ATUFK", 0.47, 0.666, 0.04), w("DOLRCIHOHYCUULZ", 0.51, 0.666, 0.1)]), line(vec![w("REVIVE", 0.43, 0.708, 0.05), w("+100", 0.51, 0.706, 0.03)])]),
            // Your death screen is no pop-up.
            (950_000, vec![line(vec![w("ELIMINATED", 0.45, 0.666, 0.06), w("BY", 0.5, 0.666, 0.02), w("BOLIDZPUIK", 0.52, 0.666, 0.08)])]),
        ];
        let mut s = Vec::new();
        for (t, lines) in frames {
            s.extend(d.feed(&obs(t, "center", lines)));
        }
        s.extend(drain(&mut d));
        let heads: Vec<(i64, String, String)> = s.iter().filter_map(|x| match x {
            Signal::PopupHead { t, kind, name, .. } => Some((*t, kind.clone(), name.clone())),
            _ => None,
        }).collect();
        assert_eq!(heads, vec![(778_905, "elim".into(), "GRMRNBBB".into()), (781_956, "elim".into(), "ZOS12KUMDUF2".into()), (900_000, "revive".into(), "DOLRCIHOHYCUULZ".into())]);
    }

    #[test]
    fn real_scoreboard_single_letter_headers_missing() {
        // OCR of the real Quick Cash scoreboard after inverting the white row:
        // E/A headers missing, R zero missing.
        let l = vec![
            line(vec![w("SCOREBOARD", 0.067, 0.140, 0.065)]),
            line(vec![w("D", 0.536, 0.146, 0.005)]),
            line(vec![w("R", 0.574, 0.146, 0.005)]),
            line(vec![w("COMBAT", 0.668, 0.146, 0.030)]),
            line(vec![w("SUPPORT", 0.767, 0.146, 0.033)]),
            line(vec![w("OBJECTIVE", 0.86, 0.146, 0.045)]),
            line(vec![w("$0", 0.130, 0.254, 0.011)]),
            line(vec![w("K", 0.222, 0.187, 0.004), w("AL-NUGNUDATOt*84", 0.232, 0.187, 0.078)]),
            line(vec![w("5", 0.461, 0.187, 0.005)]),
            line(vec![w("4", 0.498, 0.187, 0.005)]),
            line(vec![w("5", 0.536, 0.187, 0.005)]),
            line(vec![w("3,065", 0.671, 0.187, 0.022)]),
            line(vec![w("791", 0.775, 0.187, 0.015)]),
            line(vec![w("500", 0.875, 0.187, 0.015)]),
            line(vec![w("SIZTOLAtt2013", 0.208, 0.228, 0.082)]),
            line(vec![w("7", 0.461, 0.228, 0.005)]),
        ];
        let row = parse_scoreboard(&HudProfile::default_profile(), "Al-Nugnudato", &l).expect("row");
        assert_eq!((row.elims, row.assists, row.deaths, row.revives), (Some(5), Some(4), Some(5), None));
        assert_eq!((row.combat, row.support, row.objective), (Some(3065), Some(791), Some(500)));
    }

    #[test]
    fn partial_scoreboard_reads_merge() {
        // Real OCR: zeros read as "o", a lone "1" dropped in one read.
        let mk = |deaths: Option<&str>| {
            let mut l = vec![
                line(vec![w("ELIMS", 0.471, 0.24, 0.03)]),
                line(vec![w("ASSISTS", 0.543, 0.24, 0.045)]),
                line(vec![w("DEATHS", 0.627, 0.24, 0.04)]),
                line(vec![w("REVIVES", 0.705, 0.24, 0.045)]),
                line(vec![w("Ranger", 0.158, 0.331, 0.03)]),
                line(vec![w("2", 0.481, 0.332, 0.006)]),
                line(vec![w("o", 0.559, 0.332, 0.006)]),
            ];
            if let Some(dv) = deaths {
                l.push(line(vec![w(dv, 0.641, 0.332, 0.004)]));
            }
            l
        };
        let mut d = det();
        d.feed(&obs(1000, "full", mk(None)));
        let s = d.feed(&obs(1340, "full", mk(Some("1"))));
        let row = s.iter().find_map(|s| if let Signal::Scoreboard { row, .. } = s { Some(row.clone()) } else { None }).expect("scoreboard");
        assert_eq!((row.elims, row.assists, row.deaths), (Some(2), Some(0), Some(1)));
    }

    #[test]
    fn two_different_victims_are_two_elims() {
        let mut d = det();
        d.feed(&obs(1000, "killfeed", vec![
            line(vec![own("Ranger", 0.75, 0.05, 0.05), w(">", 0.83, 0.05, 0.01), foe("Alpha", 0.86, 0.05, 0.07)]),
            line(vec![own("Ranger", 0.75, 0.08, 0.05), foe("> Bravo", 0.83, 0.08, 0.07)]),
        ]));
        assert_eq!(no_rows(drain(&mut d)).len(), 2);
    }

    #[test]
    fn death_screen_persists_as_one_death() {
        let mut d = det();
        for i in 0..10 {
            d.feed(&obs(1000 + i * 340, "center", vec![line(vec![
                w("ELIMINATED", 0.4, 0.5, 0.08),
                w("BY", 0.49, 0.5, 0.02),
                w("BADGUY", 0.52, 0.5, 0.06),
            ])]));
        }
        d.feed(&obs(2000, "killfeed", vec![line(vec![foe("BadGuy", 0.75, 0.05, 0.05), w(">", 0.83, 0.05, 0.01), own("Ranger", 0.86, 0.05, 0.05)])]));
        let s = no_rows(drain(&mut d));
        assert_eq!(s.len(), 1, "{s:?}");
        match &s[0] {
            Signal::Death { killer, source, .. } => {
                assert_eq!(killer.as_deref(), Some("BADGUY"));
                assert_eq!(*source, Source::Merged);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn second_death_after_respawn() {
        let mut d = det();
        let ds = |t| obs(t, "center", vec![line(vec![w("RESPAWNING", 0.4, 0.5, 0.08), w("IN", 0.49, 0.5, 0.02), w("12", 0.52, 0.5, 0.02)])]);
        let mut all = Vec::new();
        all.extend(d.feed(&ds(1000)));
        all.extend(d.feed(&ds(5000)));
        all.extend(d.feed(&obs(25_000, "top", vec![])));
        all.extend(d.feed(&ds(60_000)));
        all.extend(drain(&mut d));
        let deaths = all.into_iter().filter(|s| matches!(s, Signal::Death { .. })).count();
        assert_eq!(deaths, 2);
    }

    #[test]
    fn elim_popup_excludes_own_death() {
        let mut d = det();
        d.feed(&obs(1000, "center", vec![line(vec![w("YOU", 0.4, 0.5, 0.03), w("WERE", 0.44, 0.5, 0.04), w("ELIMINATED", 0.49, 0.5, 0.08)])]));
        let s = drain(&mut d);
        assert!(s.iter().all(|s| !matches!(s, Signal::Elim { .. })), "{s:?}");
        assert!(s.iter().any(|s| matches!(s, Signal::Death { .. })));
    }

    /// Real case (Skyway, 2026-12-01): dead, respawn counting down, watching
    /// a teammate whose kill popped "ELIMINATED KOU_ZKUN". Not your elim;
    /// once the countdown has run out a popup is yours again.
    #[test]
    fn spectated_teammates_popup_is_not_your_elim() {
        let mut d = det();
        let popup = |t: i64, name: &str, paid: bool| obs(t, "center", vec![OcrLine { paid: Some(paid), ..line(vec![w("ELIMINATED", 0.43, 0.649, 0.06), w(name, 0.5, 0.649, 0.05)]) }]);
        let tall = |s: &str, x: f32, wd: f32| OcrWord { h: 0.029, ..w(s, x, 0.949, wd) };
        let timer = |t: i64, n: u32| obs(t, "full", vec![line(vec![tall("COMMS", 0.12, 0.03), tall("WHEEL", 0.16, 0.03), tall(&format!("RESPAWNAVAIUBLfW{n}"), 0.378, 0.2)])]);
        d.feed(&obs(1_000, "full", vec![line(vec![tall("ELIMINATED", 0.424, 0.1), tall("BY", 0.53, 0.02)])]));
        // Over your own body yet: yours, score line or not (Seoul 2026-12-04
        // 20:32 R1 3:19, as you died).
        let mut all = d.feed(&obs(1_500, "full", vec![line(vec![tall("WATCH", 0.05, 0.03), tall("REPLAY", 0.08, 0.03), tall("RESPAWNAVAIUBLfW30", 0.378, 0.2)])]));
        all.extend(d.feed(&popup(1_600, "OCKICLUY", false)));
        for (k, n) in (0..28).zip((2..=29).rev()) {
            all.extend(d.feed(&timer(2_000 + k * 1_000, n)));
        }
        all.extend(d.feed(&popup(29_300, "KOU_ZKUN", false)));
        // (That one's title read in two pieces: Las Vegas 2026-12-04 21:43,
        // R1 10:40, a teammate's.)
        all.extend(d.feed(&obs(29_350, "center", vec![line(vec![w("ELIMINATED", 0.413, 0.649, 0.06), w("HCETNMEVIETNH", 0.502, 0.628, 0.09)])])));
        // Respawned: no bar, so yours, with its score line faded out too.
        all.extend(d.feed(&obs(44_500, "full", vec![])));
        all.extend(d.feed(&popup(45_000, "ZAR.JADDAM", false)));
        // Only the centre read, as in the close look: told by its height.
        all.extend(d.feed(&popup(60_000, "ZKAHIWW", false)));
        all.extend(d.feed(&popup(65_000, "GLIPEK", true)));
        all.extend(drain(&mut d));
        let elims: Vec<Option<String>> = all.into_iter().filter_map(|s| match s { Signal::Elim { victim, .. } => Some(victim), _ => None }).collect();
        assert_eq!(elims, ["OCKICLUY", "ZAR.JADDAM", "GLIPEK"].map(|n| Some(n.to_string())).to_vec());
    }

    /// Your grenade's kill while you watch a teammate: a pop-up there is
    /// taken for his, and the kill counts once, from its kill-feed row.
    #[test]
    fn a_kill_of_yours_while_you_watch_a_teammate_is_told_by_its_row() {
        let mut d = det();
        let tall = |s: &str, x: f32, wd: f32| OcrWord { h: 0.029, ..w(s, x, 0.949, wd) };
        let mut all = Vec::new();
        for t in [1_000, 2_000, 3_000] {
            all.extend(d.feed(&obs(t, "full", vec![line(vec![tall("COMMS", 0.12, 0.03), tall("WHEEL", 0.16, 0.03), tall("NEXT", 0.95, 0.03)])])));
            if t > 1_000 {
                all.extend(d.feed(&obs(t, "center", vec![OcrLine { paid: Some(true), ..line(vec![w("ELIMINATED", 0.43, 0.649, 0.06), w("GLIPEK", 0.5, 0.649, 0.05)]) }])));
            }
            all.extend(d.feed(&obs(t, "killfeed", vec![line(vec![own("Ranger", 0.75, 0.05, 0.05), w(">", 0.83, 0.05, 0.01), foe("Glipek", 0.86, 0.05, 0.05)])])));
        }
        all.extend(drain(&mut d));
        let elims: Vec<(Option<String>, Source)> = all.into_iter().filter_map(|s| match s { Signal::Elim { victim, source, .. } => Some((victim, source)), _ => None }).collect();
        assert_eq!(elims, vec![(Some("GLIPEK".into()), Source::Killfeed)]);
    }

    /// A row of yours read once is less sure than one read again: two rows
    /// caught mid-animation can run together into a kill that never was.
    #[test]
    fn killfeed_row_read_again_is_surer() {
        let row = |t: i64, v: &str| obs(t, "killfeed", vec![line(vec![own("Ranger", 0.75, 0.05, 0.05), w(">", 0.83, 0.05, 0.01), foe(v, 0.86, 0.05, 0.07)])]);
        let mut d = det();
        let mut all = d.feed(&row(1_000, "Victim99"));
        all.extend(d.feed(&row(1_400, "Victim99")));
        all.extend(d.feed(&row(30_000, "Bravo99")));
        all.extend(drain(&mut d));
        let conf: Vec<f32> = all.iter().filter_map(|s| match s { Signal::Elim { confidence, .. } => Some(*confidence), _ => None }).collect();
        assert_eq!(conf.len(), 2, "{all:?}");
        assert!(conf[0] > conf[1], "{conf:?}");
    }

    /// One row of the row-by-row read, as `ocr::recognize_rows` returns it.
    fn sb_row(i: usize, rgb: [u8; 3], build: &str, ident: &[&str], stats: &[&str]) -> OcrLine {
        let y = crate::ocr::SB_ROW_YS[i] - 0.007;
        let mut ws = Vec::new();
        if !build.is_empty() {
            ws.push(OcrWord { letters: None, again: false, icon: None, clear: None, text: build.into(), x: crate::ocr::SB_BUILD_X - 0.004, y, w: 0.008, h: 0.014, rgb: Some(rgb) });
        }
        // The platform icon behind the name reads as digits, a "#1234" away.
        let icon = |k: usize, t: &str| k > 0 && k + 1 == ident.len() && t.len() <= 2 && t.chars().all(|c| c.is_ascii_digit());
        for (k, t) in ident.iter().enumerate() {
            ws.push(OcrWord { letters: None, again: false, icon: None, clear: None, text: (*t).into(), x: 0.21 + 0.03 * k as f32 + if icon(k, t) { 0.026 } else { 0.0 }, y, w: 0.025, h: 0.014, rgb: Some(rgb) });
        }
        let cols = [0.4635, 0.501, 0.538, 0.576, 0.683, 0.782, 0.882];
        for (t, x) in stats.iter().zip(cols) {
            ws.push(OcrWord { letters: None, again: false, icon: None, clear: None, text: (*t).into(), x: x - 0.004, y, w: 0.008, h: 0.014, rgb: Some(rgb) });
        }
        OcrLine::from_words(ws)
    }

    #[test]
    fn rows_read_build_rs_tag_name_and_stats() {
        let p = det().profile().clone();
        let white = [255, 255, 255];
        let blue = [5, 127, 174];
        let pink = [208, 47, 153];
        let lines = vec![
            sb_row(0, white, "L", &["28,039", "|", "AL-NUGNUDATO"], &["2", "1", "2", "o", "1,446", "180", "500"]),
            sb_row(1, blue, "M", &["a", "28,495", "[NYPLS]", "DEE"], &["4", "1", "o", "1", "2,473", "640", "1,000"]),
            sb_row(2, blue, "", &["2821", "LONDKAIZEKTU", "60"], &["1", "2", "1"]),
            sb_row(3, pink, "M", &["-", "[MIGGI]", "SIZANM23"], &["1", "0", "2", "1", "-", "-", "-"]),
        ];
        let rows = parse_rows(&p, "Al-Nugnudato", &lines).unwrap();
        assert_eq!(rows.len(), 4);
        let me = &rows[0];
        assert!(me.own && me.rgb.is_none());
        assert_eq!((me.build, me.rs, me.stats.elims, me.stats.revives, me.stats.combat), (Some('L'), Some(28_039), Some(2), Some(0), Some(1_446)));
        assert_eq!((rows[1].name.as_str(), rows[1].tag.as_deref(), rows[1].rs, rows[1].build), ("DEE", Some("NYPLS"), Some(28_495), Some('M')));
        // RS without its comma lost a digit: not taken; the platform icon goes.
        assert_eq!((rows[2].name.as_str(), rows[2].rs, rows[2].build), ("LONDKAIZEKTU", None, None));
        assert_eq!((rows[3].name.as_str(), rows[3].tag.as_deref(), rows[3].stats.revives, rows[3].stats.combat), ("SIZANM23", Some("MIGGI"), Some(1), None));
        // The row's stats reach your scoreboard reading and your RS.
        let mut d = det();
        d.set_player_name("Al-Nugnudato");
        let mut sigs = d.feed(&obs(1_000, "sb_rows", lines.clone()));
        sigs.extend(d.feed(&obs(1_500, "sb_rows", lines)));
        assert!(sigs.iter().any(|s| matches!(s, Signal::Scoreboard { row, .. } if row.elims == Some(2) && row.combat == Some(1_446))));
        assert!(sigs.iter().any(|s| matches!(s, Signal::PlayerRs { rs: 28_039, .. })));
        assert!(sigs.iter().any(|s| matches!(s, Signal::Roster { rows, .. } if rows.len() == 4)));
    }

    /// Skyway 2026-12-04 20:57: the board reader misses the total in the white
    /// row; the RS column has it, with the teammates' under it.
    #[test]
    fn your_total_is_the_one_in_your_row() {
        let col = |rows: &[(usize, &str)]| rows.iter().map(|(i, v)| OcrLine::from_words(vec![w(v, 0.229, crate::ocr::SB_ROW_YS[*i] - 0.018, 0.024)])).collect::<Vec<_>>();
        let board = |name: &str| vec![sb_row(0, [255; 3], "", &[name], &["6", "2", "7", "3"]), sb_row(1, [5, 127, 174], "", &["11,287", "KUURAKZAZZUH"], &["3", "1", "10", "1"]), sb_row(2, [5, 127, 174], "", &["18,609", "DOLRCIHOHYCUULZ"], &["0", "1", "9", "1"])];
        let total = |name: &str, rs: &[(usize, &str)]| {
            let mut d = det();
            d.set_player_name("HotGerere");
            let mut sigs = vec![];
            for t in [1_000, 2_000, 3_000] {
                sigs.extend(d.feed(&obs(t, "full", vec![])));
                sigs.extend(d.feed(&obs(t, "sb_rows", board(name))));
                sigs.extend(d.feed(&obs(t, "sb_rs", col(rs))));
            }
            sigs.iter().filter_map(|s| if let Signal::PlayerRs { rs, .. } = s { Some(*rs) } else { None }).collect::<Vec<_>>()
        };
        assert_eq!(total("HOTGERERE#6425", &[(0, "28,015"), (1, "11,287")]), [28_015; 3]);
        // Its comma missed; a digit missed.
        assert_eq!(total("HOTGERERE#6425", &[(0, "A 28015"), (1, "11,287")]), [28_015; 3]);
        assert_eq!(total("HOTGERERE#6425", &[(0, "2815"), (1, "11,287")]), Vec::<i32>::new());
        // Your row's total not read: a teammate's isn't yours.
        assert_eq!(total("HOTGERERE#6425", &[(1, "11,287")]), Vec::<i32>::new());
        // No name in the row: not taken.
        assert_eq!(total("#6425", &[(0, "28,015")]), Vec::<i32>::new());
    }

    #[test]
    fn a_short_first_word_without_a_box_is_part_of_the_name() {
        // 2026-12-05 18:50, round 2: "[TOIFD] BT_DWHEBKW", its tag not read in
        // most pictures.
        let st = ["1", "2", "3", "0"];
        // Only an underscore leaves a gap of its width: a word broken in two.
        let mut hot = sb_row(8, [166, 81, 1], "M", &["BOOUX", "NOK"], &st);
        hot.words[2].x = hot.words[1].x + hot.words[1].w + 0.0009;
        // Nozomi 2026-12-04 21:11: the platform icon behind the name reads "9".
        let relentless = sb_row(9, [191, 25, 145], "M", &["1M", "KULUTRLUZZ", "97", "9"], &st);
        let lines = vec![
            sb_row(0, [255, 255, 255], "L", &["AL-NUGNUDATO"], &st),
            sb_row(5, [166, 81, 1], "M", &["BT", "DWHEBKW"], &st),
            sb_row(6, [166, 81, 1], "M", &["[TOIFD]", "BT", "DWHEBKW"], &st),
            hot,
            relentless,
        ];
        let rows = parse_rows(det().profile(), "Al-Nugnudato", &lines).unwrap();
        assert_eq!(rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["AL-NUGNUDATO", "BT_DWHEBKW", "BT_DWHEBKW", "BOOUXNOK", "1M_KULUTRLUZZ_97"]);
        assert_eq!((rows[1].tag.as_deref(), rows[2].tag.as_deref()), (None, Some("TOIFD")));
    }

    /// Seoul 2026-12-22, 4:18: "[BH999] RUVHAA13", the tag's box read in pieces.
    /// He was "_Ruvhaa13".
    #[test]
    fn a_tag_read_in_pieces_is_not_part_of_the_name() {
        let st = ["2", "0", "2", "3"];
        let mut row = sb_row(3, [213, 24, 151], "M", &["[U']", "[']", "[ooo]", "RUVHAA13"], &st);
        for (w, (x, wd)) in row.words[1..5].iter_mut().zip([(0.2068, 0.0048), (0.2134, 0.0009), (0.2155, 0.0104), (0.2315, 0.0428)]) {
            (w.x, w.w) = (x, wd);
        }
        let lines = vec![sb_row(0, [255; 3], "", &["HOTGERERE"], &["2", "1", "2", "1"]), sb_row(1, [5, 127, 174], "", &["SCUEEDFECD"], &["1", "0", "2", "0"]), row];
        let rows = parse_rows(det().profile(), "HotGerere", &lines).unwrap();
        assert_eq!((rows[2].name.as_str(), rows[2].tag.as_deref()), ("RUVHAA13", None));
    }

    #[test]
    fn a_picture_with_a_clean_board_does_not_give_the_rough_one() {
        // Nozomi 2026-12-05 13:22, 2:19: TAB up for one picture. The whole
        // screen read "TIRUPIKJOLPEZU09667", the rows "TIRUPIKJOLPEZU".
        let names = |sigs: &[Signal]| -> Vec<Vec<String>> { sigs.iter().filter_map(|s| match s { Signal::Roster { rows, .. } => Some(rows.iter().map(|r| r.name.clone()).collect()), _ => None }).collect() };
        let st = ["1", "2", "3", "0"];
        let rows = vec![
            sb_row(0, [255, 255, 255], "L", &["AL-NUGNUDATO"], &st),
            sb_row(1, [5, 127, 174], "M", &["SIZTOLA"], &st),
            sb_row(3, [166, 81, 1], "H", &["TIRUPIKJOLPEZU"], &st),
        ];
        let mut clean = parse_rows(det().profile(), "Al-Nugnudato", &rows).unwrap();
        let mut rough = clean.clone();
        rough[2].name = "TIRUPIKJOLPEZU09667".into();
        // A number the clean read misses is taken from the rough one.
        clean[2].stats.revives = None;
        rough.iter_mut().for_each(|r| r.cells = false);
        let both = with_rough_rows(clean, rough);
        assert_eq!(both.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["AL-NUGNUDATO", "SIZTOLA", "TIRUPIKJOLPEZU"]);
        assert_eq!(both[2].stats.revives, Some(0));
        // Two names, one inside the other (Las Vegas 2026-12-05 17:29): each
        // takes its own row's numbers, whatever the order.
        let row = |name: &str, elims: Option<i64>| crate::lobby::RosterRow { name: name.into(), own: false, stats: ScoreRow { elims, ..Default::default() }, y: None, ..both[1].clone() };
        let bots = with_rough_rows(vec![row("SON7837", None), row("SON7837ZBJ", None)], vec![row("SON7837TT6094", Some(3)), row("SON7837ZBJ", Some(5))]);
        assert_eq!(bots.iter().map(|r| r.stats.elims).collect::<Vec<_>>(), [Some(3), Some(5)]);
        // The two reads of one picture are matched by where a row stands: a
        // name read as its clan tag alone is no player more (Galaxy Estates
        // 2026-12-24 23:44, 0:06:29: "ATUFK" where DM.CACCAM was read).
        let placed = |name: &str, elims: Option<i64>, y: f32| crate::lobby::RosterRow { y: Some(y), ..row(name, elims) };
        let both = with_rough_rows(vec![placed("DM.CACCAM", None, 0.236)], vec![placed("ATUFK", Some(3), 0.234), placed("AMIRMOIPN", Some(1), 0.276)]);
        assert_eq!(both.iter().map(|r| (r.name.as_str(), r.stats.elims)).collect::<Vec<_>>(), [("DM.CACCAM", Some(3)), ("AMIRMOIPN", Some(1))]);
        // A row the clean read misses is filled in from the rough one.
        let mut d = det();
        d.set_player_name("Al-Nugnudato");
        let mut sigs = d.feed(&obs(1_000, "full", squeezed_board(true)));
        let rough = d.rough_board.clone();
        assert!(matches!(&rough, Some(Signal::Roster { rows, .. }) if rows.iter().any(|r| r.name == "AMIRMOIPN")), "{rough:?}");
        let some = vec![sb_row(0, [255, 255, 255], "L", &["AL-NUGNUDATO"], &st), sb_row(1, [5, 127, 174], "M", &["USAKP_GLURM00"], &st), sb_row(6, [166, 81, 1], "H", &["NEF-TEVMIRZ"], &st)];
        sigs.extend(d.feed(&obs(1_000, "sb_rows", some)));
        sigs.extend(d.flush(i64::MAX));
        assert_eq!(names(&sigs), [["AL-NUGNUDATO", "USAKP_GLURM00", "NEF-TEVMIRZ", "AMIRMOIPN"].map(String::from).to_vec()]);
        // No clean read of the picture: the rough one stands.
        let mut d = det();
        d.set_player_name("Al-Nugnudato");
        let mut sigs = d.feed(&obs(1_000, "full", squeezed_board(true)));
        sigs.extend(d.flush(i64::MAX));
        assert_eq!(names(&sigs).len(), 1);
    }

    /// Galaxy 2026-12-22, 24:04: TAB up for one picture. The row reader missed
    /// the 11 in your row; the whole screen's read had it, but missed the
    /// OBJECTIVE heading, so wasn't taken for your row. The board was kept
    /// with your 11 on it, your own numbers weren't.
    #[test]
    fn your_row_too_is_filled_from_the_same_pictures_other_read() {
        let mut full: Vec<OcrLine> = [("COMBAT", 0.668, 0.030), ("SUPPORT", 0.766, 0.034)].iter().map(|&(t, x, wd)| line(vec![w(t, x, 0.146, wd)])).collect();
        full.push(line(vec![w("$42,985", 0.117, 0.254, 0.035)]));
        let mine = [("P", 0.273, 0.003), ("HOTGEREREtt6425", 0.282, 0.077), ("11", 0.459, 0.009), ("7", 0.498, 0.005), ("6", 0.536, 0.005), ("4", 0.573, 0.006), ("7,147", 0.671, 0.023), ("1,631", 0.771, 0.022), ("3,400", 0.871, 0.023)];
        full.push(line(mine.iter().map(|&(t, x, wd)| w(t, x, 0.188, wd)).collect()));
        full.push(line(vec![w("DECKPZATBä5628", 0.282, 0.229, 0.079), w("7", 0.461, 0.229, 0.005)]));
        full.push(line(vec![w("SCUEEDFECDä3678", 0.282, 0.269, 0.085), w("5", 0.461, 0.269, 0.005)]));
        let rows = vec![
            sb_row(0, [255; 3], "M", &["HOTGERERE"], &["", "7", "6", "4", "7,147", "1,631", "3,400"]),
            sb_row(1, [25, 131, 159], "", &["DECKPZATB"], &["7", "4", "6", "o", "4,138", "95", "3,650"]),
            sb_row(2, [25, 131, 159], "M", &["SCUEEDFECD"], &["5", "5", "6", "4", "4,872", "1,130", "3,150"]),
        ];
        let mut d = det();
        d.set_player_name("HotGerere");
        let mut sigs = d.feed(&obs(1_000, "full", full));
        sigs.extend(d.feed(&obs(1_000, "sb_rows", rows)));
        let own: Vec<_> = sigs.iter().filter_map(|s| if let Signal::Scoreboard { row, .. } = s { Some((row.elims, row.assists, row.deaths, row.revives)) } else { None }).collect();
        assert_eq!(own, [(Some(11), Some(7), Some(6), Some(4))]);
    }

    #[test]
    fn rows_keep_names_that_end_in_digits_and_drop_a_broken_rs() {
        let (blue, orange) = ([5, 127, 174], [166, 81, 1]);
        let st = ["1", "2", "3", "0"];
        let mut d = det();
        d.set_player_name("Al-Nugnudato");
        // Las Vegas 2026-12-05 17:29: two players; "tt6094" is a "#6094", with
        // the platform icon right behind it.
        let mut tagged = sb_row(9, orange, "M", &["SON7837tt6094", "9"], &st);
        (tagged.words[1].w, tagged.words[2].x) = (0.0646, tagged.words[1].x + 0.0699);
        let lines = vec![
            sb_row(0, [255, 255, 255], "L", &["AL-NUGNUDATO"], &st),
            sb_row(1, blue, "M", &["R", "17356", "DOLRCIHOHYCUULZ"], &st),
            sb_row(6, orange, "H", &["SON7837ZBJ", "9"], &st),
            sb_row(8, orange, "M", &["SON7837", "9"], &st),
            tagged,
        ];
        let sigs = d.feed(&obs(1_000, "sb_rows", lines));
        let names: Vec<String> = sigs.iter().find_map(|s| match s { Signal::Roster { rows, .. } => Some(rows.iter().map(|r| r.name.clone()).collect()), _ => None }).unwrap();
        assert_eq!(names[1..], ["DOLRCIHOHYCUULZ", "SON7837ZBJ", "SON7837", "SON7837"]);
    }

    #[test]
    fn overview_gives_the_final_numbers() {
        // Real OCR of the Fortune Stadium overview: ELIMINATIONS garbled.
        let lines = vec![
            line(vec![w("PERSONAL", 0.067, 0.104, 0.05), w("PERFORMANCE", 0.12, 0.104, 0.06)]),
            line(vec![w("OVERVIEW", 0.060, 0.186, 0.071)]),
            line(vec![w("fliMWATIONS", 0.137, 0.305, 0.096)]),
            line(vec![w("7", 0.331, 0.305, 0.010)]),
            line(vec![w("AVERAGE", 0.137, 0.355, 0.033)]),
            line(vec![w("9", 0.335, 0.355, 0.005)]),
            line(vec![w("DAMAGE", 0.137, 0.479, 0.059)]),
            line(vec![w("2948", 0.300, 0.479, 0.040)]),
            line(vec![w("SUPPORT", 0.137, 0.653, 0.062)]),
            line(vec![w("1,790", 0.304, 0.653, 0.036)]),
            line(vec![w("K/D", 0.422, 0.305, 0.03)]),
            line(vec![w("0.7", 0.605, 0.305, 0.02)]),
            line(vec![w("REVIVES", 0.422, 0.479, 0.056)]),
            line(vec![w("5", 0.616, 0.479, 0.010)]),
            line(vec![w("3", 0.620, 0.529, 0.005)]),
            line(vec![w("OBJECTIVE", 0.423, 0.653, 0.067)]),
            line(vec![w("1,450", 0.589, 0.653, 0.036)]),
        ];
        let r = parse_overview(&lines).unwrap();
        assert_eq!((r.elims, r.deaths, r.revives, r.support, r.objective), (Some(7), Some(10), Some(5), Some(1_790), Some(1_450)));
        assert_eq!((deaths_from_kd(7, 0.7), deaths_from_kd(0, 0.0), deaths_from_kd(1, 0.1)), (Some(10), None, None));
        // Two agreeing reads make one signal.
        let mut d = det();
        let mut s = d.feed(&obs(1_000, "full", lines.clone()));
        s.extend(d.feed(&obs(1_400, "full", lines.clone())));
        s.extend(d.feed(&obs(1_800, "full", lines)));
        assert_eq!(s.iter().filter(|x| matches!(x, Signal::FinalStats { .. })).count(), 1);
    }

    /// The "TEAM PERFORMANCE" page as the real ones were read: where each word
    /// stood, for as many cards from the left edge `x0` on.
    fn team_page(x0: f32, names: &[&str], scores: &[[&str; 3]]) -> Vec<OcrLine> {
        let mut l = vec![line(vec![w("TEAM", 0.179, 0.094, 0.019), w("PERFORMANCE", 0.2, 0.094, 0.053)])];
        for (i, (name, [combat, objective, support])) in names.iter().zip(scores).enumerate() {
            let x = x0 + i as f32 * 0.1625;
            if !name.is_empty() {
                l.push(line(vec![w(name, x + 0.016, 0.206, 0.045)]));
            }
            l.push(line(vec![w("Combat", x, 0.633, 0.025), w("Score", x + 0.0265, 0.633, 0.018)]));
            l.push(line(vec![w("m*ctive", x, 0.661, 0.030), w("Score", x + 0.032, 0.661, 0.018)]));
            l.push(line(vec![w("Support", x, 0.688, 0.025), w("Score", x + 0.0265, 0.688, 0.018)]));
            l.push(line(vec![w("Eliminations", x, 0.715, 0.039)]));
            for (n, y) in [(combat, 0.633), (objective, 0.661), (support, 0.688), (&"8", 0.715)] {
                if !n.is_empty() {
                    l.push(line(vec![w(n, x + 0.105, y, 0.019)]));
                }
            }
        }
        l
    }
    #[test]
    fn your_card_has_your_scores() {
        let row = |c: i64, o: Option<i64>, s: i64| ScoreRow { combat: Some(c), objective: o, support: Some(s), ..Default::default() };
        // Bernal, 2026-12-27 18:16: up for under two seconds.
        let scores = [["4,120", "1,250", "1,821"], ["5,379", "4,200", "323"], ["2.978", "1750", "474"]];
        let page = |name: &str| team_page(0.2755, &["SCUEEDFECD", name, "DOLRCIHOHYCÆIZ"], &scores);
        assert_eq!(parse_team_card("HotGerere#1234", &page("HDTGERERE"), None).unwrap().1, row(5_379, Some(4_200), 323));
        // A name that wasn't read: nobody's, unless it is known where yours stands.
        assert_eq!(parse_team_card("HotGerere", &page(""), None), None);
        assert_eq!(parse_team_card("HotGerere", &page(""), Some(0.4382)).unwrap().1, row(5_379, Some(4_200), 323));
        // Separators read as points, or not at all.
        assert_eq!(parse_team_card("DolrcihOhYcuulz", &page("HOTGERERE"), None).unwrap().1, row(2_978, Some(1_750), 474));
        // Five on five: four cards beside each other, and no objective score.
        let five = team_page(0.113, &["", "SOMEONE", "HOTGERERE", "BIHLONCAGGUC"], &[["8,998", "", "1,554"], ["11,902", "", "596"], ["15,651", "", "625"], ["8,047", "", "5"]]);
        assert_eq!(parse_team_card("HotGerere", &five, None).unwrap().1, row(15_651, None, 625));
        // The other page has none.
        assert_eq!(parse_team_card("HotGerere", &[line(vec![w("PERSONAL", 0.067, 0.104, 0.05), w("OVERVIEW", 0.060, 0.186, 0.071)])], Some(0.438)), None);
        assert_eq!(["5,379", ".4,241", "2.978", "1750", "0", "085", "5,37", "Score"].map(card_number), [Some(5_379), Some(4_241), Some(2_978), Some(1_750), Some(0), None, None, None]);
        // Every picture says what it read, the ones without your name too.
        let mut d = Detector::new(HudProfile::default_profile(), "HotGerere#1234");
        let said: Vec<_> = [(1_000, ""), (2_000, "HOTGERERE"), (3_000, ""), (20_000, "")].iter().flat_map(|(t, name)| d.feed(&obs(*t, "full", page(*name)))).filter(|s| matches!(s, Signal::TeamCard { .. })).collect();
        assert_eq!(said, [2_000, 3_000].map(|t| Signal::TeamCard { t, row: row(5_379, Some(4_200), 323) }));
    }

    #[test]
    fn ranked_table_values_as_ocr_reads_them() {
        let v: Vec<Option<i32>> = ["+1,002B", "+672 RS", "-112B", ".547RS", "-BRS", "+316 RS", "RS"].iter().map(|s| signed_rs(s)).collect();
        assert_eq!(v, vec![Some(1_002), Some(672), Some(-112), Some(-547), Some(-8), Some(316), None]);
        // Cut off: +702, -827 and -12 as read on 2026-12-04 and 12-05.
        assert_eq!(["+70,'R5", "-8,'7R5", "-1,'R5"].map(signed_rs), [None; 3]);
    }

    /// Kyoto 2026-12-03 19:12: "-422" read "-42" and "+8" missed made 4th
    /// place cost 42. Each amount belongs to the row it stands in, once read
    /// the same twice.
    #[test]
    fn a_reward_belongs_to_the_row_it_stands_in() {
        // Heading and rows where they stand on the bracket screen.
        let table = |rows: &[(usize, &str)]| {
            let mut v = vec![line(vec![w("RS", 0.889, 0.150, 0.015), w("REWARDS", 0.906, 0.150, 0.04)])];
            v.extend(rows.iter().map(|(i, s)| line(vec![w(s, 0.903, 0.188 + 0.0386 * *i as f32, 0.04)])));
            v
        };
        let told = |pictures: &[&[(usize, &str)]]| {
            let mut d = det();
            for (i, rows) in pictures.iter().enumerate() {
                assert!(d.feed(&obs(i as i64 * 1_000, "full", table(rows))).is_empty(), "nothing while it's on screen");
            }
            d.feed(&obs(60_000, "full", vec![])).into_iter().find_map(|s| if let Signal::RankedTable { table, .. } = s { Some([table[0], table[1], table[2], table[3], table[5], table[7]]) } else { None })
        };
        let whole: &[(usize, &str)] = &[(0, "+1,142RS"), (1, "+808 RS"), (2, "+341 RS"), (3, "+8 RS"), (4, "-422 RS"), (5, "-728 RS")];
        let dim: &[(usize, &str)] = &[(0, "+1,142RS"), (1, "+808 RS"), (2, "+341 RS"), (4, "-42,'R5"), (5, ".28 RS")];
        assert_eq!(told(&[dim, dim, dim, whole, whole]), Some([Some(1_142), Some(808), Some(341), Some(8), Some(-422), Some(-728)]));
        // Cut the same way every time: it doesn't fit the others.
        assert_eq!(told(&[dim, dim, dim]), None);
        // Bernal 2026-12-03: -621 twice, -521 three times.
        let last = |s: &'static str| -> Vec<(usize, &str)> { vec![(0, "+1,254RS"), (1, "+923 RS"), (5, s)] };
        let bernal = ["-621 RS", "-621 RS", "-521 RS", "-521 RS", "-521 RS"].map(last);
        assert_eq!(told(&bernal.iter().map(|v| v.as_slice()).collect::<Vec<_>>()), Some([Some(1_254), Some(923), None, None, None, None]));
    }

    #[test]
    fn table_rows_find_the_missing_one() {
        // The 4th row (+70ish) missed: the gap from 400 to -368 is two rows wide.
        assert_eq!(table_rows(&[1_194, 863, 400, -368, -677]), [Some(1_194), Some(863), Some(400), None, Some(-368), Some(-677)]);
        // Evenly spaced: the bottom row is the one missing.
        assert_eq!(table_rows(&[1_191, 862, 402, 73, -367]), [Some(1_191), Some(862), Some(402), Some(73), Some(-367), None]);
        assert_eq!(table_rows(&[1_087, 758, 299, -28, -464, -776]).map(|x| x.unwrap()), [1_087, 758, 299, -28, -464, -776]);
    }

    #[test]
    fn rs_update_and_winners_as_ocr_reads_them() {
        assert!(tournament_winners("TOURNAMfNTWWNfRS") && tournament_winners("TOURNAMENT WINNERS") && !tournament_winners("WINNERS QUICKCASH / MONACO"));
        assert_eq!(["1,194 RS", "32 RS", "ORS", "-368 RS", ".368B", "PHENOMENAL"].map(rs_amount), [Some(1_194), Some(32), Some(0), Some(-368), Some(-368), None]);
        // The summary after winning (1080p frame): RS counting up, then settled.
        let frame = |rs: &str| {
            vec![
                line(vec![w("TOURNAMfNTWWNfRS", 0.400, 0.015, 0.156)]),
                line(vec![w("RANKSCOREUPDATE", 0.433, 0.714, 0.135)]),
                line(vec![w("FINISHING", 0.197, 0.794, 0.04), w("POSITION", 0.24, 0.794, 0.036)]),
                line(vec![w("1,194", 0.485, 0.794, 0.02), w("RS", 0.508, 0.794, 0.012)]),
                line(vec![w("TEAMMATE", 0.197, 0.828, 0.04), w("ABANDONS", 0.24, 0.828, 0.045)]),
                line(vec![w("ORS", 0.502, 0.828, 0.018)]),
                line(vec![w("BONUS,", 0.257, 0.861, 0.031)]),
                line(vec![w("PHENOMENAL", 0.397, 0.860, 0.057)]),
                line(vec![w("32", 0.497, 0.861, 0.01), w("RS", 0.509, 0.861, 0.01)]),
                line(vec![w("80", 0.617, 0.814, 0.02), w("S", 0.64, 0.814, 0.01), w(rs, 0.70, 0.814, 0.08)]),
            ]
        };
        let mut d = det();
        let mut sigs = Vec::new();
        for (t, rs) in [(1_000, "28,219B"), (2_000, "28,499RS"), (3_000, "28,499RS"), (4_000, "28,499RS")] {
            sigs.extend(d.feed(&obs(t, "full", frame(rs))));
        }
        assert!(!sigs.iter().any(|s| matches!(s, Signal::RsUpdate { .. })), "nothing while it may still be counting");
        sigs.extend(d.flush(i64::MAX));
        let ups: Vec<_> = sigs.iter().filter_map(|s| match s { Signal::RsUpdate { base, perf, rs, .. } => Some((*base, *perf, *rs)), _ => None }).collect();
        assert_eq!(ups, vec![(Some(1_194), Some(32), Some(28_499))]);
        assert_eq!(sigs.iter().filter(|s| matches!(s, Signal::Placement { place: 1, .. })).count(), 1);
        // Without the stylised heading, the FINISHING POSITION label places it.
        let mut d = det();
        let bare: Vec<OcrLine> = frame("28,499RS").into_iter().filter(|l| !l.text.contains("UPDATE")).collect();
        d.feed(&obs(1_000, "full", bare.clone()));
        d.feed(&obs(2_000, "full", bare));
        let sigs = d.flush(i64::MAX);
        assert!(sigs.iter().any(|s| matches!(s, Signal::RsUpdate { base: Some(1_194), perf: Some(32), .. })));
    }

    /// Real case (Fangwai, then Kyoto, 2026-12-01): the next game's panel
    /// started from the last game's figures (its new RS, its bonus) when its
    /// own hadn't been read yet. Nothing carries over between panels.
    #[test]
    fn rs_update_starts_fresh_each_game() {
        let frame = |base: &str, perf: &str, rs: &str| {
            let mut v = vec![line(vec![w("FINISHING", 0.197, 0.794, 0.04), w("POSITION", 0.24, 0.794, 0.036)]), line(vec![w("BONUS,", 0.257, 0.861, 0.031)])];
            if !base.is_empty() {
                v.push(line(vec![w(base, 0.485, 0.794, 0.02), w("RS", 0.508, 0.794, 0.012)]));
            }
            if !perf.is_empty() {
                v.push(line(vec![w(perf, 0.497, 0.861, 0.01), w("RS", 0.509, 0.861, 0.01)]));
            }
            if !rs.is_empty() {
                v.push(line(vec![w(rs, 0.70, 0.814, 0.08)]));
            }
            v
        };
        let mut d = det();
        for t in [1_000, 2_000] {
            d.feed(&obs(t, "full", frame("-906", "0", "27,997RS")));
        }
        // Ten minutes later, the next game's panel: only its breakdown reads.
        let mut sigs = Vec::new();
        for (t, b, p) in [(600_000, "-209", ""), (601_000, "-258", "48"), (602_000, "-258", "48")] {
            sigs.extend(d.feed(&obs(t, "full", frame(b, p, ""))));
        }
        sigs.extend(d.flush(i64::MAX));
        let ups: Vec<_> = sigs.iter().filter_map(|s| match s { Signal::RsUpdate { base, perf, rs, .. } => Some((*base, *perf, *rs)), _ => None }).collect();
        assert_eq!(ups, vec![(Some(-906), Some(0), None), (Some(-258), Some(48), None)]);
    }

    fn full_lines_at(y: f32) -> Vec<OcrLine> {
        vec![line(vec![w("COMBAT", 0.666, y - 0.007, 0.034)]), line(vec![w("SUPPORT", 0.765, y - 0.007, 0.034)]), line(vec![w("OBJECTIVE", 0.862, y - 0.007, 0.04)])]
    }

    #[test]
    fn rs_needs_its_comma() {
        assert_eq!((rs_value("28,221"), rs_value("2821"), rs_value("8,221"), rs_value("128,221")), (Some(28_221), None, Some(8_221), None));
    }

    fn scoreboard_lines(elims: &str, deaths: &str) -> Vec<OcrLine> {
        vec![
            line(vec![w("$24,500", 0.12, 0.18, 0.06)]),
            line(vec![
                w("ELIMS", 0.50, 0.20, 0.04),
                w("ASSISTS", 0.56, 0.20, 0.05),
                w("DEATHS", 0.63, 0.20, 0.05),
                w("REVIVES", 0.70, 0.20, 0.05),
                w("COMBAT", 0.77, 0.20, 0.05),
            ]),
            line(vec![w("Teammate", 0.20, 0.25, 0.07), w("3", 0.515, 0.25, 0.01), w("1", 0.58, 0.25, 0.01)]),
            line(vec![
                w("Ranger", 0.20, 0.29, 0.05),
                w(elims, 0.515, 0.29, 0.01),
                w("2", 0.58, 0.29, 0.01),
                w(deaths, 0.65, 0.29, 0.01),
                w("1", 0.72, 0.29, 0.01),
                w("4,210", 0.785, 0.29, 0.035),
            ]),
        ]
    }

    #[test]
    fn scoreboard_parses_player_row() {
        let p = HudProfile::default_profile();
        let row = parse_scoreboard(&p, "Ranger", &scoreboard_lines("7", "4")).unwrap();
        assert_eq!(row.elims, Some(7));
        assert_eq!(row.assists, Some(2));
        assert_eq!(row.deaths, Some(4));
        assert_eq!(row.revives, Some(1));
        assert_eq!(row.combat, Some(4210));
        assert_eq!(row.team_cash, Some(24500));
    }

    #[test]
    fn scoreboard_needs_two_agreeing_reads() {
        let mut d = det();
        assert!(d.feed(&obs(1000, "full", scoreboard_lines("7", "4"))).iter().all(|s| !matches!(s, Signal::Scoreboard { .. })));
        let s = d.feed(&obs(1340, "full", scoreboard_lines("7", "4")));
        assert!(s.iter().any(|s| matches!(s, Signal::Scoreboard { .. })));
        // identical again: not re-emitted
        let s = d.feed(&obs(1680, "full", scoreboard_lines("7", "4")));
        assert!(s.iter().all(|s| !matches!(s, Signal::Scoreboard { .. })));
        assert!(d.scoreboard_active(1700));
    }

    #[test]
    fn menu_detection() {
        let mut d = det();
        let l = vec![line(vec![w("HOME", 0.1, 0.05, 0.03), w("MODES", 0.2, 0.05, 0.05), w("STORE", 0.3, 0.05, 0.04), w("ACADEMY", 0.4, 0.05, 0.05)])];
        assert!(d.feed(&obs(1000, "full", l)).contains(&Signal::Menu { t: 1000 }));
    }

    #[test]
    fn a_private_matchs_lobby_is_the_menu() {
        // Two matches with friends, 2026-12-23: 6 minutes of lobby were
        // recorded. As read there; its slanted headings can't be.
        let lobby = |foot: &str, y: f32| {
            vec![line(vec![w("Game", 0.063, 0.272, 0.03), w("mode", 0.095, 0.272, 0.027)]), line(vec![w("QUICK", 0.071, 0.315, 0.025), w("CASH", 0.1, 0.315, 0.02)]),
                line(vec![w("SPECTATORS", 0.327, 0.638, 0.053)]), line(vec![w("Leave", 0.313, y, 0.02), w(foot, 0.336, y, 0.023)])]
        };
        let s = det().feed(&obs(1000, "full", lobby("lobby", 0.949)));
        assert!(s.contains(&Signal::Menu { t: 1000 }) && s.contains(&Signal::Lobby { t: 1000 }), "{s:?}");
        assert!(!s.iter().any(|s| matches!(s, Signal::Mode { .. })), "{s:?}");
        let menu = |l| det().feed(&obs(1000, "full", l)).iter().any(|s| matches!(s, Signal::Menu { .. }));
        assert!(!menu(lobby("match", 0.949)) && !menu(lobby("lobby", 0.5)));
        assert!(!menu(lobby("lobby", 0.949).split_off(3)), "nothing else of the lobby");
    }

    #[test]
    fn real_main_menu_is_menu_and_suppresses_mode() {
        // OCR of a real THE FINALS main menu (1080p), including the misreads.
        let words = [("HOME", 0.067, 0.020), ("MODES", 0.118, 0.020), ("CONTESTANTS", 0.175, 0.020), ("EQUIPMENT", 0.261, 0.011),
            ("SPONSOR", 0.33, 0.011), ("BATTLEPA55'", 0.40, 0.011), ("STORE", 0.47, 0.011), ("ACADEMY", 0.539, 0.020)];
        let mut l = vec![line(words.iter().map(|(t, x, y)| w(t, *x, *y, 0.04)).collect())];
        l.push(line(vec![w("PUV", 0.737, 0.728, 0.07)]));
        l.push(line(vec![w("RANKED", 0.738, 0.803, 0.03), w("CASHOUT", 0.77, 0.803, 0.04)]));
        l.push(line(vec![w("DAILY", 0.063, 0.585, 0.03), w("CONTRACTS", 0.095, 0.585, 0.04)]));
        let mut d = det();
        let s = d.feed(&obs(1000, "full", l));
        assert!(s.contains(&Signal::Menu { t: 1000 }), "{s:?}");
        assert!(!s.iter().any(|s| matches!(s, Signal::Mode { .. } | Signal::Lobby { .. })), "{s:?}");
    }

    #[test]
    fn real_summary_screen_mode_and_win() {
        let mut d = det();
        let s = d.feed(&obs(1000, "full", vec![
            line(vec![hw("WINNERS", 0.054, 0.016, 0.05), hw("QUICKCA5H", 0.11, 0.016, 0.06), hw("/", 0.18, 0.016, 0.01), hw("GALAXYESTATES", 0.2, 0.016, 0.08)]),
            line(vec![w("WORLD", 0.6, 0.5, 0.04), w("TOUR", 0.65, 0.5, 0.03), w("BADGE:", 0.69, 0.5, 0.04), w("14/24", 0.74, 0.5, 0.03)]),
            line(vec![w("PLAY", 0.6, 0.9, 0.03), w("AGAIN", 0.64, 0.9, 0.04), w("-", 0.69, 0.9, 0.01), w("QUICK", 0.7, 0.9, 0.03), w("CASH", 0.74, 0.9, 0.03)]),
        ]));
        assert!(s.iter().any(|x| matches!(x, Signal::MatchEnd { kind: EndKind::Victory, .. })), "{s:?}");
        assert!(!s.iter().any(|x| matches!(x, Signal::Mode { tournament: true, .. })), "{s:?}");
        assert!(s.iter().any(|x| matches!(x, Signal::Mode { name, .. } if name == "Quick Cash")), "{s:?}");
        assert!(s.iter().any(|x| matches!(x, Signal::Map { name, .. } if name == "Galaxy Estates")), "{s:?}");
    }

    #[test]
    fn real_defeated_header_quick_cash_fangwai() {
        let mut d = det();
        let s = d.feed(&obs(1000, "full", vec![line(vec![
            w("DEFEATED", 0.054, 0.016, 0.05),
            w("QUICKCA5H", 0.11, 0.016, 0.06),
            w("/", 0.18, 0.016, 0.01),
            w("FAN6WAICITY", 0.2, 0.016, 0.08),
        ])]));
        assert!(s.iter().any(|x| matches!(x, Signal::Mode { name, tournament: false, .. } if name == "Quick Cash")), "{s:?}");
        assert!(s.iter().any(|x| matches!(x, Signal::Map { name, .. } if name == "Fangwai City")), "{s:?}");
    }

    /// Galaxy ranked, 2026-12-02: the KNOCKOUT ZONE label in the corner
    /// read as "...„/OkN01W3BOCQ" renamed the map.
    #[test]
    fn a_slash_in_the_corner_is_no_map() {
        let mut d = det();
        let s = d.feed(&obs(1000, "full", vec![line(vec![w("...„/OkN01W3BOCQ", 0.024, 0.076, 0.09)])]));
        assert!(!s.iter().any(|x| matches!(x, Signal::Map { .. })), "{s:?}");
        // From a real header, a map we don't know yet still comes through.
        let mut d = det();
        let s = d.feed(&obs(1000, "full", vec![line(vec![w("WINNERS", 0.054, 0.016, 0.05), w("QUICKCASH", 0.11, 0.016, 0.06), w("/", 0.18, 0.016, 0.01), w("CAXHOXC", 0.2, 0.016, 0.06), w("HEIGHTS", 0.27, 0.016, 0.06)])]));
        assert!(s.iter().any(|x| matches!(x, Signal::Map { name, .. } if name == "Caxhoxc Heights")), "{s:?}");
        // Letters and digits mixed in one word is a misread.
        let mut d = det();
        let s = d.feed(&obs(1000, "full", vec![line(vec![w("WINNERS", 0.054, 0.016, 0.05), w("QUICKCASH", 0.11, 0.016, 0.06), w("/", 0.18, 0.016, 0.01), w("OKN01W3BOCQ", 0.2, 0.016, 0.06)])]));
        assert!(!s.iter().any(|x| matches!(x, Signal::Map { .. })), "{s:?}");
    }

    #[test]
    fn defeated_header_is_a_loss() {
        let mut d = det();
        let s = d.feed(&obs(1000, "full", vec![line(vec![hw("DEFEATED", 0.054, 0.016, 0.05), hw("QUICKCASH", 0.11, 0.016, 0.06), hw("/", 0.18, 0.016, 0.01)])]));
        assert!(s.iter().any(|x| matches!(x, Signal::MatchEnd { kind: EndKind::Out, .. })), "{s:?}");
    }

    #[test]
    fn bots_character_select_is_cashout_bots() {
        // The character select title of a bots tournament, 2026-12-04:
        // "KNOCKOUT ROUND 2  CASHOUT (BOTS)" (ranked says "RANKED CASHOUT").
        let mut d = det();
        let s = d.feed(&obs(1000, "full", vec![line(vec![hw("KNOCKOUT", 0.06, 0.03, 0.08), hw("ROUND", 0.14, 0.03, 0.05), hw("2", 0.19, 0.03, 0.01), w("CASHOUT", 0.21, 0.04, 0.04), w("(BOTS)", 0.255, 0.04, 0.03)])]));
        assert!(s.iter().any(|x| matches!(x, Signal::Mode { name, tournament: true, .. } if name == "Cashout (Bots)")), "{s:?}");
    }

    #[test]
    fn home_playlist_box_is_not_the_mode() {
        let mut d = det();
        let s = d.feed(&obs(1000, "center", vec![line(vec![w("RANKED", 0.738, 0.803, 0.03), w("cg", 0.77, 0.803, 0.01)])]));
        assert!(!s.iter().any(|x| matches!(x, Signal::Mode { .. })), "{s:?}");
    }

    #[test]
    fn team_names_snap_ampersand_and_glued_the() {
        // Galaxy ranked, 2026-12-02: purple's label on the board.
        let names: Vec<String> = ["The Shock & Awe", "The Big Splash", "The Steamrollers", "The Overdogs", "The Retros"].iter().map(|s| s.to_string()).collect();
        assert_eq!(snap_team(&names, "THESHOCK&AWE").as_deref(), Some("The Shock & Awe"));
        assert_eq!(snap_team(&names, "THE SHOCK & AWE").as_deref(), Some("The Shock & Awe"));
        assert_eq!(snap_team(&names, "The Shock Awe").as_deref(), Some("The Shock & Awe"));
        let old: Vec<String> = vec!["The Shock and Awe".into(), "The Retros".into()];
        assert_eq!(snap_team(&old, "THESHOCK&AWE").as_deref(), Some("The Shock and Awe"));
        assert_eq!(snap_team(&names, "THERETROS").as_deref(), Some("The Retros"));
        assert_eq!(snap_team(&names, "THEO").as_deref(), None);
    }

    #[test]
    fn team_names_snap() {
        let names: Vec<String> = ["The Jet Setters", "The Overdogs", "The Kingfish", "The Retros", "The Live Wires", "The Steamrollers"].iter().map(|s| s.to_string()).collect();
        assert_eq!(snap_team(&names, "The Setters").as_deref(), Some("The Jet Setters"));
        assert_eq!(snap_team(&names, "TE JET SETTERS").as_deref(), Some("The Jet Setters"));
        assert_eq!(snap_team(&names, "The'Jet Seger").as_deref(), Some("The Jet Setters"));
        assert_eq!(snap_team(&names, "THE OVERDOCS").as_deref(), Some("The Overdogs"));
        assert_eq!(snap_team(&names, "The Kingfish").as_deref(), Some("The Kingfish"));
        assert_eq!(snap_team(&names, "The Brand New Team"), None);
    }

    /// Galaxy ranked, 2026-12-24 22:06, out in round 1: no closing screen named
    /// the map, and the reads of its heading were all thrown away.
    #[test]
    fn a_garbled_map_heading_names_the_map() {
        let map = |region: &str, l: OcrLine| det().feed(&obs(1000, region, vec![l])).into_iter().find_map(|x| if let Signal::Map { name, .. } = x { Some(name) } else { None });
        let at = |text: &str, x, y, h| line(text.split(' ').enumerate().map(|(i, t)| OcrWord { h, ..w(t, x + 0.05 * i as f32, y, 0.04) }).collect());
        for (read, want) in [
            ("6AUXVf5TATf5", "Galaxy Estates"),
            ("6AIAWf5TATf5", "Galaxy Estates"),
            ("6AUWE5TATf5", "Galaxy Estates"),
            ("USVf6ASSTADWM", "Las Vegas Stadium"),
            ("swwAY5TAD/UM", "Skyway Stadium"),
            ("F0RTLINf5TADILIM", "Fortune Stadium"),
            ("Ncz0M1/t1TADf1", "Nozomi Citadel"),
            ("M0NAC0 2017", "Monaco"),
            ("FAN6wmarv", "Fangwai City"),
            ("fAN6wmary 2030", "Fangwai City"),
        ] {
            assert_eq!(map("killfeed", at(read, 0.86, 0.026, 0.022)).as_deref(), Some(want), "{read}");
        }
        assert_eq!(map("full", at("6Auxvf5TATf5", 0.03, 0.09, 0.17)).as_deref(), Some("Galaxy Estates"), "the loading screen");
        // Names in the kill feed are half as tall; a cut heading could be two maps.
        assert_eq!(map("killfeed", at("6AUXVf5TATf5", 0.86, 0.026, 0.014)), None);
        assert_eq!(map("killfeed", at("\"AS STADIUM", 0.86, 0.023, 0.021)), None);
        assert_eq!(map("killfeed", at("LASVfwmarv", 0.86, 0.023, 0.021)), None, "two maps begin like that");
        assert_eq!(map("killfeed", at("Zkheisnk Rnilli", 0.86, 0.025, 0.022)), None);
    }

    #[test]
    fn map_intro_card() {
        let mut d = det();
        let s = d.feed(&obs(1000, "killfeed", vec![
            line(vec![w("KYOTO", 0.882, 0.024, 0.03), w("1568", 0.915, 0.024, 0.02)]),
            line(vec![w("1", 0.9, 0.05, 0.01), w("6:OOPM", 0.91, 0.05, 0.03)]),
        ]));
        assert!(s.iter().any(|x| matches!(x, Signal::Map { name, .. } if name == "Kyoto 1568")), "{s:?}");
        // A killfeed name elsewhere on screen is not a map.
        let s = d.feed(&obs(2000, "full", vec![line(vec![w("Monaco", 0.3, 0.5, 0.05)])]));
        assert!(!s.iter().any(|x| matches!(x, Signal::Map { .. })), "{s:?}");
        let mut d = det();
        let s = d.feed(&obs(1000, "full", vec![line(vec![w("WINNER'S", 0.1, 0.1, 0.05), w("COMPLEX", 0.16, 0.1, 0.06)])]));
        assert!(!s.iter().any(|x| matches!(x, Signal::MatchEnd { .. })), "{s:?}");
    }

    #[test]
    fn your_seed_is_in_brackets_after_the_team_on_the_card() {
        // One word or several, ending where the card ends (as read 2026-12-04 to 24).
        let card = |text: &str, x: f32, y: f32| line(vec![w(text, x, y, 0.946 - x)]);
        let look = |video, l| crate::types::Observation { video, ..obs(1000, "killfeed", vec![l]) };
        let seed = |l: OcrLine| det().feed(&look(true, l)).into_iter().find_map(|x| if let Signal::Seed { n, .. } = x { Some(n) } else { None });
        assert_eq!(seed(line(vec![w("THE", 0.851, 0.126, 0.025), w("RETROS", 0.877, 0.126, 0.051), w("(6)", 0.931, 0.128, 0.015)])), Some(6));
        for (read, n) in [("* iHfJfT5fTTfRS(7)", Some(7)), ("THfÅOWfRHOL15fS(2J", Some(2)), ("THEKIN6f1SH(I)", Some(1)), ("THEKINff1SH(l)", Some(1)), ("THE KINGFISH (1)", Some(1)), ("THE RETROS (8)", Some(8)),
            ("THE RETROS 14)", Some(4)), ("Q THfRfTROS/4)", Some(4)), ("THE KINGFISH 11)", Some(1)),
            // Not read, or none of the eight.
            ("THfPOWfRHOL15fS(?)", None), ("THE RETROS (9)", None), ("THE RETROS (0)", None), ("THE RETROS (12)", None), ("THE RETROS", None), ("(6)", None), ("THE RETROS (6", None),
            ("THE RETROS 4)", None), ("THE RETROS 24)", None), ("THE RETROS 14J", None), ("THE RETROS 14", None), ("14)", None), ("THE RETROS 19)", None)] {
            assert_eq!(seed(card(read, 0.85, 0.126)), n, "{read}");
        }
        // Another place on the picture, and a sharp picture of the play.
        assert_eq!((seed(card("THE RETROS (6)", 0.85, 0.06)), seed(line(vec![w("THE RETROS (6)", 0.7, 0.126, 0.1)]))), (None, None));
        assert!(!det().feed(&look(false, card("THE RETROS (6)", 0.85, 0.126))).iter().any(|x| matches!(x, Signal::Seed { .. })));
    }

    #[test]
    fn poster_in_the_map_is_not_a_result() {
        // Fangwai: "VICTORY PROTOCOL" on a wall, small, mid-game.
        let small = |t: &str, x: f32| OcrWord { letters: None, again: false, icon: None, clear: None, text: t.into(), x, y: 0.414, w: 0.03, h: 0.011, rgb: Some([116, 65, 80]) };
        let mut d = det();
        let s = d.feed(&obs(1000, "full", vec![line(vec![small("VICTORY", 0.569), small("PROTOCOL", 0.6)])]));
        assert!(!s.iter().any(|x| matches!(x, Signal::MatchEnd { .. })), "{s:?}");
    }

    #[test]
    fn the_other_team_reaching_the_cash_target_is_the_end() {
        // Fortune Stadium 2026-12-05, 10:04, as it was read.
        let big = |text: &str| line(vec![OcrWord { h: 0.09, ..w(text, 0.253, 0.49, 0.24) }]);
        let under = |text: &str| line(vec![hw(text, 0.37, 0.64, 0.03)]);
        let ends = |lines: Vec<OcrLine>| det().feed(&obs(1000, "center", lines)).iter().any(|x| matches!(x, Signal::MatchEnd { kind: EndKind::Out, .. }));
        assert!(ends(vec![big("f\u{c6}IMINATfD"), under("OPPONfN75RfAWfDWfCASHTAR6ff!")]));
        assert!(ends(vec![big("ELIMINATED"), under("OPPONENTSREACHEDTHECASHTARGET!")]));
        assert!(ends(vec![big("f\u{c6}IMINATfD"), under("OPPONENTS")]));
        // After a round it isn't, nor is an elim of yours, nor your own team's.
        assert!(!ends(vec![line(vec![OcrWord { h: 0.05, ..w("WON", 0.68, 0.47, 0.06) }, OcrWord { h: 0.05, ..w("ROUND", 0.74, 0.47, 0.06) }]), under("OPPONENTSREACHEDTHECASHTARGET!")]));
        assert!(!ends(vec![line(vec![hw("ELIMINATED", 0.42, 0.66, 0.02), hw("P1", 0.5, 0.66, 0.02)]), under("OPPONENTSREACHEDTHECASHTARGET!")]));
        assert!(!ends(vec![big("ELIMINATED")]));
    }

    #[test]
    fn loading_screen_rules_are_not_a_match_end() {
        let mut d = det();
        let s = d.feed(&obs(1000, "full", vec![line(vec![w("VICTORY:", 0.3, 0.8, 0.05), w("FIRST", 0.36, 0.8, 0.03), w("TO", 0.4, 0.8, 0.01), w("REACH", 0.42, 0.8, 0.03), w("CASH", 0.46, 0.8, 0.03), w("GOAL", 0.5, 0.8, 0.03), w("WINS", 0.54, 0.8, 0.03)])]));
        assert!(!s.iter().any(|x| matches!(x, Signal::MatchEnd { .. })), "{s:?}");
    }

    #[test]
    fn round_banner_and_end() {
        let mut d = det();
        let s = d.feed(&obs(1000, "full", vec![line(vec![w("ROUND", 0.45, 0.3, 0.05), w("2", 0.51, 0.3, 0.01)])]));
        assert!(s.iter().any(|s| matches!(s, Signal::RoundBanner { number: Some(2), .. })));
        let s = d.feed(&obs(2000, "full", vec![line(vec![hw("QUALIFIED", 0.49, 0.02, 0.08)])]));
        assert!(s.iter().any(|s| matches!(s, Signal::MatchEnd { kind: EndKind::Advance, .. })));
    }
    /// A kill-feed row of real reads: `cy` its centre, names with their
    /// colours (a name with spaces is several words), the arrow between.
    fn kf_row(cy: f32, killer: &str, krgb: [u8; 3], victim: &str, vrgb: [u8; 3]) -> OcrLine {
        let h = 0.014;
        let mut ws = Vec::new();
        let mut x = 0.80;
        for k in killer.split(' ').filter(|k| !k.is_empty()) {
            ws.push(OcrWord { letters: None, again: false, icon: None, clear: None, text: k.into(), x, y: cy - h / 2.0, w: 0.006 * k.len() as f32, h, rgb: Some(krgb) });
            x += 0.006 * k.len() as f32 + 0.004;
        }
        ws.push(OcrWord { letters: None, again: false, icon: None, clear: None, text: ">".into(), x: 0.875, y: cy - h / 2.0, w: 0.004, h, rgb: None });
        let mut x = 0.91;
        for v in victim.split(' ').filter(|v| !v.is_empty()) {
            ws.push(OcrWord { letters: None, again: false, icon: None, clear: None, text: v.into(), x, y: cy - h / 2.0, w: 0.006 * v.len() as f32, h, rgb: Some(vrgb) });
            x += 0.006 * v.len() as f32 + 0.004;
        }
        OcrLine::from_words(ws)
    }

    /// A row read with one name only (no arrow): not a row the reader uses.
    fn kf_part(cy: f32, text: &str, rgb: [u8; 3]) -> OcrLine {
        OcrLine::from_words(vec![OcrWord { letters: None, again: false, icon: None, clear: None, text: text.into(), x: 0.82, y: cy - 0.007, w: 0.05, h: 0.014, rgb: Some(rgb) }])
    }

    fn feed_frames(player: &str, frames: Vec<(i64, Vec<OcrLine>)>) -> Vec<Signal> {
        let mut d = Detector::new(HudProfile::default_profile(), player);
        let mut sigs = Vec::new();
        for (t, lines) in frames {
            sigs.extend(d.feed(&Observation { video: false, t_ms: t, region: "killfeed".into(), lines }));
        }
        sigs.extend(d.flush(i64::MAX));
        sigs
    }

    /// A teammate reviving you with a "30m" marker's yellow over his name
    /// (Fangwai, 3:00): the icon says revive, whatever colour was read.
    #[test]
    fn a_revive_with_the_colour_misread_is_no_death() {
        let mut row = kf_row(0.032, "GilgoZxussirz", [230, 200, 20], "HotGerere", BLUE);
        row.words[0].icon = Some(FeedIcon::Revive);
        let sigs = feed_frames("HotGerere", (0..3).map(|i| (10_000 + 1_000 * i, vec![row.clone()])).collect());
        assert!(!sigs.iter().any(|s| matches!(s, Signal::Death { .. })), "{sigs:?}");
    }

    /// Skyway Stadium 2026-12-04 22:23, round 1, 2:43: "GilgoZxussirz >
    /// HotGerere", blue both sides, with a kill's icon: your death, though
    /// the first picture couldn't show the icon. With a revive's icon, or
    /// none that can be judged, no death.
    #[test]
    fn a_teammates_row_is_a_death_or_a_revive_by_its_icon() {
        use FeedIcon::{Kill, Revive};
        for (icons, want) in [([None, Some(Kill), Some(Kill)], Some(Kill)), ([None, Some(Revive), Some(Revive)], Some(Revive)), ([None, None, None], None)] {
            let frames = icons.iter().enumerate().map(|(i, icon)| {
                let mut row = kf_row(0.032, "GilgoZxussirz", BLUE, "HotGerere", BLUE);
                row.words[0].icon = *icon;
                (10_000 + 1_000 * i as i64, vec![row])
            });
            let sigs = feed_frames("HotGerere", frames.collect());
            let deaths = sigs.iter().filter(|s| matches!(s, Signal::Death { .. })).count();
            assert_eq!(deaths, (want == Some(Kill)) as usize, "{icons:?}: {sigs:?}");
            assert!(sigs.iter().any(|s| matches!(s, Signal::Kill { icon, .. } if *icon == want)), "{sigs:?}");
        }
    }

    const BLUE: [u8; 3] = [7, 127, 173];
    const ORANGE: [u8; 3] = [217, 106, 10];

    /// Fangwai City 2026-12-03 18:56: the panel shows "-395 RS · 26,622"
    /// (the RS going in), counts down ("-61 · 26,288"), and settles at
    /// 26,228 for ~3 s; the breakdown counts too (0, -195, -395). Skyway
    /// 2026-12-03: only the RS going in was read twice: no new RS.
    #[test]
    fn rs_panel_takes_the_settled_value_not_the_first() {
        let r = |b: i32, rs: Option<i32>| (Some(b), None, rs);
        let fangwai = [r(0, Some(26_622)), r(0, Some(26_622)), r(-195, Some(26_400)), r(-395, Some(26_288)), r(-395, Some(26_228)), r(-395, Some(26_228)), r(-395, Some(26_228))];
        assert_eq!(settle_rs_panel(&fangwai), (Some(-395), None, Some(26_228)));
        let skyway = [r(-200, Some(26_697)), r(-200, Some(26_697)), r(-200, None), r(-200, Some(26_510))];
        assert_eq!(settle_rs_panel(&skyway), (Some(-200), None, None));
        // No change at all: the RS going in is the RS after.
        let flat = [r(0, Some(27_000)), r(0, Some(27_000))];
        assert_eq!(settle_rs_panel(&flat).2, Some(27_000));
    }

    /// Skyway 2026-12-04 20:57, 3:32-3:52 (the reads one a second, plain and
    /// ink in turn). You eliminate Nmuka_taun_vibn (3:35) and Cepucm (3:36),
    /// then revive KuurakZazzuh (3:40). The Cepucm row first reads faded as
    /// "Cku", on top of the Nmuka row; read cleanly two seconds later it has
    /// moved down one place under the revive row: the same row, one kill.
    #[test]
    fn faded_row_read_again_lower_down_is_one_kill() {
        let (b, o) = (BLUE, ORANGE);
        let frames = vec![
            (212_640, vec![kf_row(0.038, "Cepucm", o, "DolrcihOhYcuulz", b), kf_row(0.073, "bhutdebh", o, "KuurakZazzuh", b)]),
            (213_668, vec![kf_row(0.037, "Cepucm", o, "Dolrcih0hYcuulz", b), kf_row(0.071, "bhutdebh", o, "KuurakZazzuh", b)]),
            (214_676, vec![kf_row(0.052, "HotGerere", b, "Nmuka_taun_vibn", o), kf_row(0.087, "Cepucm", o, "DolrcihOhYcuulz", b), kf_row(0.121, "bhutdebh", o, "KuurakZazzuh", b)]),
            (215_697, vec![kf_row(0.064, "HotGerere", b, "Nmuka taun vibn", o), kf_row(0.099, "Cepucm", o, "DolrcihOhYcuuiz", b), kf_row(0.134, "bhutdebh", o, "KuurakZazzuh", b)]),
            (216_719, vec![kf_part(0.100, "Cepucm", o)]),
            (217_740, vec![kf_row(0.032, "HOTGpere", b, "Cku&", o), kf_part(0.067, "HotGerere", b), kf_row(0.101, "Ckucm", o, "DolrckhYcuulz", b)]),
            (218_769, vec![]),
            (219_769, vec![kf_row(0.032, "HotGerere", b, "KuurakZazzuh", b), kf_row(0.067, "HotGerere", b, "Cepucm", o), kf_row(0.102, "HotGerere", b, "Nmuka taun vibn", o)]),
            (220_777, vec![kf_part(0.100, "Nmuka", o)]),
            (221_791, vec![kf_row(0.032, "HotGerere", b, "KuurakZazzuh", b), kf_row(0.066, "notGerere", b, "kucm", o), kf_part(0.102, "HotGerere", b)]),
            (222_792, vec![kf_row(0.033, "HotGerere", b, "KuurakZazzuh", b), kf_row(0.067, "HotGerere", b, "Cepucm", o)]),
            (223_821, vec![kf_row(0.032, "HotGerere", b, "KuurakZazzuh", b)]),
            (224_835, vec![kf_row(0.033, "HotGerere", b, "KuurakZazzuh", b)]),
        ];
        let sigs = feed_frames("HotGerere", frames);
        let elims: Vec<(i64, String)> = sigs.iter().filter_map(|s| match s { Signal::Elim { t, victim, .. } => Some((*t, victim.clone().unwrap_or_default())), _ => None }).collect();
        assert_eq!(elims.len(), 2, "{elims:?}");
        assert!(elims[0].1.starts_with("NMUKA"), "{elims:?}");
        assert_eq!(elims[1].1, "CEPUCM", "{elims:?}");
        assert!(elims[1].0 <= 217_740, "first seen as Cku: {elims:?}");
        let kills: Vec<(String, String)> = sigs.iter().filter_map(|s| match s { Signal::Kill { killer, victim, .. } => Some((killer.clone(), victim.clone())), _ => None }).collect();
        // Cepucm > Dolrcih, bhutdebh > Kuurak, Nmuka, Cepucm, the revive.
        assert_eq!(kills.len(), 5, "{kills:?}");
        assert!(kills.contains(&("HotGerere".to_string(), "Cepucm".to_string())), "{kills:?}");
    }

    /// Las Vegas 2026-12-04 21:43, round 1, 3:56-4:19. BolidZpuik eliminates
    /// you (4:02), GilgoZxussirz picks you up (4:09), BolidZpuik eliminates
    /// Gilgo (4:10) and you again (4:12): the second row first read sliding
    /// in with your clan tag for your name, then on a new row above the
    /// revive. Two deaths, though the same killer, the same victim, 10 s
    /// apart.
    #[test]
    fn same_killer_again_after_a_revive_is_a_second_death() {
        let (b, o) = (BLUE, ORANGE);
        let sb_kuurak = |cy: f32, v: &str| kf_row(cy, "BolidZpuik", o, v, b);
        let frames = vec![
            (236_089, vec![sb_kuurak(0.032, "KuurakZazzuh")]),
            (237_097, vec![sb_kuurak(0.032, "KuurakZazzuh")]),
            (238_125, vec![sb_kuurak(0.033, "KuurakZazzuh")]),
            (239_126, vec![sb_kuurak(0.033, "KuurakZazzuh")]),
            (240_154, vec![sb_kuurak(0.026, "KuurakZazzuh")]),
            (241_162, vec![sb_kuurak(0.037, "Kuurak2azzuh")]),
            (242_176, vec![kf_row(0.032, "BolidZpuik", o, "HotGerere", b), sb_kuurak(0.067, "KuurakZazzuh")]),
            (243_191, vec![kf_row(0.032, "BolidZpuik", o, "HotGerere", b), kf_part(0.076, "Boliddpyk", o)]),
            (244_198, vec![kf_row(0.031, "BolidZpuik", o, "HotGerere", b)]),
            (245_213, vec![kf_row(0.032, "BolidZpuik", o, "HotGerere", b)]),
            (246_241, vec![kf_row(0.032, "BolidZpuik", o, "HotGerere", b)]),
            (247_249, vec![kf_row(0.032, "BolidZpë", o, "HotGpr", b)]),
            (248_256, vec![]),
            (249_264, vec![kf_row(0.033, "GilgoZxusscrz", b, "HotGerere", b), kf_row(0.067, "BolidZpuik", o, "HotGerere", b)]),
            (250_265, vec![kf_row(0.032, "BolidZpuik", o, "GilgoZxussirz", b), kf_row(0.067, "GilgoZxussirz", b, "HotGerere", b)]),
            (251_286, vec![kf_part(0.118, "sussirz", b)]),
            (252_294, vec![kf_row(0.020, "BolidZpulk", o, "IATUFK", [9, 113, 154]), kf_row(0.055, "GilgoZxussirz", b, "HotGerere", b)]),
            (253_308, vec![kf_row(0.031, "The Retros", o, "The Steamrollers", b), kf_row(0.067, "BolidZpuik", o, "HotGerere", b), kf_row(0.102, "BolidZpuik", o, "GilgoZxussirz", b), kf_row(0.136, "GRgoZxuss;ns", b, "Hotzerere", b)]),
            (254_316, vec![kf_part(0.031, "Steamrollers", b)]),
            (255_317, vec![kf_row(0.031, "The", o, "The Steamrollers", b), kf_row(0.067, "BolidZpuik", o, "HotGerere", b), kf_row(0.102, "BolidZpuik", o, "GilgoZxussirz", b), kf_row(0.136, "GilgoZxussvrz", b, "HotGerere", b)]),
            (257_360, vec![kf_row(0.031, "The Retros", o, "The Steamrollers", b), kf_row(0.067, "BolidZpuik", o, "HotGerere", b), kf_row(0.102, "BolidZpuik", o, "GilgoZxuspi", b)]),
            (258_374, vec![kf_row(0.031, "The Retros", o, "The Steamrollers", b), kf_row(0.067, "BolidZpuik", o, "HotGerere", b)]),
            (259_382, vec![kf_row(0.031, "The Retros", o, "The Steamrollers", b), kf_row(0.067, "BolidZpuik", o, "HotGerere", b)]),
        ];
        let sigs = feed_frames("HotGerere", frames);
        let deaths: Vec<(i64, String)> = sigs.iter().filter_map(|s| match s { Signal::Death { t, killer, .. } => Some((*t, killer.clone().unwrap_or_default())), _ => None }).collect();
        assert_eq!(deaths.len(), 2, "{deaths:?}");
        assert!(deaths.iter().all(|d| d.1 == "BOLIDZPUIK"), "{deaths:?}");
        assert!(deaths[1].0 >= 252_294 && deaths[1].0 <= 253_308, "{deaths:?}");
        let on_me = sigs.iter().filter(|s| matches!(s, Signal::Kill { killer, victim, .. } if killer == "BolidZpuik" && victim == "HotGerere")).count();
        assert_eq!(on_me, 2, "{sigs:?}");
        // The clan-tag read is part of the second row, not a row of its own.
        assert!(!sigs.iter().any(|s| matches!(s, Signal::Kill { victim, .. } if victim == "IATUFK")), "{sigs:?}");
    }

    /// Las Vegas 2026-12-04 21:43, match 2, 6:27-6:36 (the real reads). You
    /// eliminate hnegftlefun585 and YnetsludZyuuc eliminates you (a trade).
    /// The death screen hides the feed for ~5 s; when it can be read again,
    /// your row is still there, pushed down by "GilgoZxussirz >
    /// YnetsludZyuuc". Compared with the last stack seen before the gap, it's
    /// the same row: one kill, not two.
    #[test]
    fn row_still_there_after_the_death_screen_is_one_kill() {
        let (b, r) = (BLUE, [215, 44, 132]);
        let frames = vec![
            (385_679, vec![kf_row(0.033, "HotGerere", b, "hnegftlefun585", r)]),
            (386_694, vec![kf_row(0.033, "YnetsludZyuuc", r, "IotGerere", b), kf_row(0.067, "HotGerere", b, "hnegftlefun585", r)]),
            (387_708, vec![kf_part(0.032, "Yna'.ú!udZxuuc", r), kf_part(0.067, "HotGerere", b)]),
            (388_730, vec![kf_part(0.067, "nmtGerere", b)]),
            (389_730, vec![]),
            (390_731, vec![]),
            (391_739, vec![kf_row(0.049, "GilgoZxussirz", b, "YhsludZyuuc", r), kf_row(0.084, "YnetsludZyuuc", r, "HotGerere", b), kf_row(0.120, "HotGerere", b, "hnegftlefun585", r)]),
            (392_739, vec![kf_row(0.033, "GilgoZxussirz", b, "YnetsludZyuuc", r), kf_row(0.066, "YnetsludZyuuc", r, "HotGerere", b), kf_row(0.102, "HotGerere", b, "hnegftlefun585", r)]),
            (393_740, vec![kf_row(0.033, "GilgoZxussirz", b, "YnetsudZyuuc", r), kf_row(0.067, "YneHludZyuuc", r, "HotGerere", b)]),
            (394_761, vec![kf_row(0.033, "GilgoZxussirz", b, "YnetuludZyuuc", r)]),
            (395_762, vec![kf_row(0.033, "The Steamrollers", b, "The Mighty", r), kf_row(0.067, "KuurakZazzuh", b, "SCR1132", r), kf_row(0.102, "GilgoZxussirz", b, "YnetsludZyuuc", r)]),
        ];
        let sigs = feed_frames("HotGerere", frames);
        let elims: Vec<i64> = sigs.iter().filter_map(|s| match s { Signal::Elim { t, .. } => Some(*t), _ => None }).collect();
        assert_eq!(elims, vec![385_679], "{sigs:?}");
        let deaths = sigs.iter().filter(|s| matches!(s, Signal::Death { .. })).count();
        assert_eq!(deaths, 1, "{sigs:?}");
        let mine = sigs.iter().filter(|s| matches!(s, Signal::Kill { killer, victim, .. } if killer == "HotGerere" && victim == "hnegftlefun585")).count();
        assert_eq!(mine, 1, "{sigs:?}");
        let on_me = sigs.iter().filter(|s| matches!(s, Signal::Kill { victim, .. } if victim.contains("otGerere"))).count();
        assert_eq!(on_me, 1, "{sigs:?}");
    }

    /// Quick Cash 2026-12-04 17:16, 7:36-7:47 (the real reads). You
    /// eliminate Poppy and Rowan, then Gunhilda eliminates you. At 7:41 a
    /// blurry frame reads only your Rowan row, two places too low; the next
    /// frame shows the rows only one place down, under Gunhilda's new row.
    /// One lone read mustn't move the stack: Poppy and Rowan once each.
    #[test]
    fn lone_read_too_low_does_not_move_the_stack() {
        let (b, o, p) = ([39, 156, 190], [198, 111, 29], [199, 41, 150]);
        let frames = vec![
            (456_000, vec![kf_row(0.059, "", b, "Poppy", o)]),
            (457_000, vec![kf_row(0.028, "The Boundless", b, "The Socialites", o), kf_row(0.064, "HotGerere", b, "Rowan", o), kf_row(0.099, "HotGerere", b, "Poppy", o)]),
            (458_000, vec![kf_row(0.129, "HotGerere", b, "Rowan", o)]),
            (459_000, vec![kf_row(0.032, "Gunhilda", p, "HotGerere", b), kf_row(0.065, "The Boundless", b, "The Sociites", o), kf_row(0.102, "HotGerere", b, "Rowan", o), kf_row(0.137, "HotGerere", b, "Poppy", o)]),
            (460_000, vec![kf_row(0.031, "Guhhitda", p, "HotGerehieb", b), kf_row(0.065, "Thé Bounåless", b, "The 90*es", o), kf_row(0.099, "HotGerere", b, "kowan", o), kf_row(0.137, "HotGerere", b, "Poppy", o)]),
            (461_000, vec![kf_row(0.032, "Gunhilda", p, "HotGerere", b), kf_row(0.067, "The Boundless", b, "The Socialites", o), kf_row(0.101, "Hot6erere", b, "Rowan", o), kf_row(0.137, "HotGerere", b, "Poppy", o)]),
            (462_000, vec![kf_row(0.065, "TGe BoGndlesS", b, "ctalites", o)]),
            (463_000, vec![kf_row(0.032, "Gunhilda", p, "HotGerere", b), kf_row(0.066, "The Boundless", b, "The Socialites", o), kf_row(0.102, "HotGerere", b, "Rowan", o)]),
            (464_000, vec![kf_row(0.065, "The Boundless", b, "The,Sqcialites", o), kf_row(0.102, "HotGerere", b, "Rowan", o)]),
            (465_000, vec![kf_row(0.031, "The Boundless", b, "The Steamrollers", p), kf_row(0.065, "Max", b, "Gunhilda", p), kf_row(0.102, "Gunhilda", p, "HotGerere", b)]),
            (466_000, vec![kf_row(0.031, "The Boundless", b, "the Steamrollers", p), kf_row(0.106, "Gunhilda", p, "hotGerere", b)]),
        ];
        let sigs = feed_frames("HotGerere", frames);
        let elims: Vec<String> = sigs.iter().filter_map(|s| match s { Signal::Elim { victim, .. } => victim.clone(), _ => None }).collect();
        assert_eq!(elims.iter().filter(|v| *v == "ROWAN").count(), 1, "{sigs:?}");
        let kills = |k: &str, v: &str| sigs.iter().filter(|s| matches!(s, Signal::Kill { killer, victim, .. } if killer.contains(k) && victim.contains(v))).count();
        assert_eq!(kills("HotGerere", "Rowan"), 1, "{sigs:?}");
        assert_eq!(kills("HotGerere", "Poppy"), 1, "{sigs:?}");
        assert_eq!(kills("Boundless", "cialites"), 1, "{sigs:?}");
        assert_eq!(sigs.iter().filter(|s| matches!(s, Signal::Death { .. })).count(), 1, "{sigs:?}");
    }

    /// Team Deathmatch 2026-12-04 18:31, 11:20-11:30 (the real reads). You
    /// eliminate XorppvLFFJ (11:20); at 11:25 one blurry frame reads only
    /// your row, as "HotGerere > Iprmm•ti", in the same place under the
    /// same KuurakZazzuh row: the stack didn't move, so it's the Xorppv row
    /// misread, not a new kill.
    #[test]
    fn garbled_read_in_place_of_a_known_row_is_that_row() {
        let (b, r) = ([5, 119, 180], [170, 16, 47]);
        let frames = vec![
            (792_586, vec![kf_row(0.033, "HotGerere", b, "XorppvLFFJ", r), kf_row(0.067, "rppvLFFJ", r, "BihlonCagguc", b), kf_row(0.102, "Diikxee8?EO", r, "TidkibrnMrebblap", b), kf_row(0.136, "KuurakZazzuh", b, "Datnuizat", r)]),
            (793_586, vec![kf_row(0.032, "HotGerere", b, "XorppvLFFJ", r), kf_row(0.067, "XorppvLFFJ", r, "BihlonCagguc", b), kf_row(0.102, "Dihkxdec90", r, "TidkibrnMrebblap", b), kf_row(0.136, "KuurakZazzuh", b, "Datnulzat", r)]),
            (794_586, vec![kf_row(0.032, "KuurakZazzuh", b, "Dihkxdec90", r), kf_row(0.067, "HotGerere", b, "XorppvLFFJ", r), kf_row(0.102, "XorppvLFFJ", r, "BihlonCagguc", b), kf_row(0.136, "Dihkxdec90", r, "TidkibrnMrebblap", b)]),
            (795_586, vec![kf_row(0.033, "Kuura*zuh", b, "Dihkxdec90", r), kf_row(0.067, "HotGerere", b, "XorppvLFFJ", r), kf_row(0.102, "XorppvLFFJ", r, "BihlonCagguc", b)]),
            (796_586, vec![kf_row(0.032, "KuurakZazzuh", b, "Dihkxdec90", r), kf_row(0.067, "HotGerere", b, "XorppvLFFJ", r)]),
            (797_586, vec![kf_row(0.067, "HotGerere", [9, 132, 166], "Iprmm•ti", [168, 4, 59])]),
            (798_586, vec![kf_row(0.033, "lee»akZazzuh", b, "Dihkxdec90", r)]),
            (799_586, vec![kf_row(0.032, "KuurakZazzuh", b, "Dlhkxdec90", r), kf_row(0.067, "HotGerere", b, "XorppvLFFJ", r)]),
            (800_586, vec![kf_row(0.032, "KuurakZazzuh", b, "Dihkxdec90", r), kf_row(0.067, "HotGerere", b, "XorppvLFFJ", r)]),
            (801_586, vec![kf_row(0.042, "KuurakZazzuh", b, "Dihkxdec90", r)]),
            (802_586, vec![kf_row(0.034, "KuurakZazzuh", b, "Dihkxdec90", r)]),
        ];
        let sigs = feed_frames("HotGerere", frames);
        let elims: Vec<String> = sigs.iter().filter_map(|s| match s { Signal::Elim { victim, .. } => victim.clone(), _ => None }).collect();
        assert_eq!(elims, vec!["XORPPVLFFJ".to_string()], "{sigs:?}");
        assert!(!sigs.iter().any(|s| matches!(s, Signal::Kill { victim, .. } if victim.starts_with("Iprmm"))), "{sigs:?}");
    }

    /// Two quick kills by the same player on the same team: the second row
    /// comes in on top, the first moves down. Two kills.
    #[test]
    fn same_killer_new_victim_on_top_is_a_new_kill() {
        let (b, r) = ([5, 119, 180], [170, 16, 47]);
        let frames = vec![
            (100_000, vec![kf_row(0.033, "HotGerere", b, "XorppvLFFJ", r)]),
            (101_000, vec![kf_row(0.033, "HotGerere", b, "XorppvLFFJ", r)]),
            (102_000, vec![kf_row(0.033, "HotGerere", b, "Seke", r)]),
            (103_000, vec![kf_row(0.033, "HotGerere", b, "Seke", r), kf_row(0.067, "HotGerere", b, "XorppvLFFJ", r)]),
        ];
        let sigs = feed_frames("HotGerere", frames);
        assert_eq!(sigs.iter().filter(|s| matches!(s, Signal::Elim { .. })).count(), 2, "{sigs:?}");
    }

    /// Seoul 2026-12-03 19:37, R2, 19:52 into the recording: one line on top
    /// of the feed all the while, read two ways (its places as on the video,
    /// its letters as the live reader of that day had them). That reader knew
    /// lines by their names and counted two.
    #[test]
    fn one_line_read_two_ways_in_its_place_is_one_elim() {
        let pink = [253, 44, 182];
        let at = |text: &str, x0: f32, x1: f32, y: f32, rgb: [u8; 3]| OcrWord { icon: (rgb == BLUE).then_some(FeedIcon::Kill), ..wc(text, x0, y, x1 - x0, rgb) };
        let row = |k: (&str, f32, f32), v: (&str, f32), y: f32| vec![line(vec![at(k.0, k.1, k.2, y, BLUE)]), line(vec![at(v.0, v.1, 0.9616, y, pink)])];
        for (killer, victim) in [("IATUFKJ", "IF04FOl hotcjokcaZ0D"), ("IATUFKJ HotGerere", "IF04FOl hotcjokcaZ0D")] {
            let sigs = feed_frames(
                "HotGerere",
                vec![
                    (842_572, row(("tGerere", 0.8110, 0.8416), ("HotcjOcPraZ0z", 0.9050), 0.0320)),
                    (843_259, row((killer, 0.7787, 0.8416), (victim, 0.8790), 0.0320)),
                    (844_259, row(("HotGerere", 0.8027, 0.8416), ("HotcjOcPraZoz", 0.9050), 0.0320)),
                ],
            );
            assert_eq!(sigs.iter().filter(|s| matches!(s, Signal::Elim { .. })).count(), 1, "{sigs:?}");
        }
    }

    /// Monaco 2026-12-23 23:18, Final Round, 4:53 (the real reads): in one
    /// picture a scrap of the view right of the feed read "ilit#i", taken for
    /// a line; five seconds later "HotGerere > MoncuZpipb", read on into the
    /// view ("gmpZ5c8"), was taken for that line: one kill counted twice.
    #[test]
    fn nothing_right_of_the_feed_is_a_line() {
        let at = |text: &str, x0: f32, x1: f32, y: f32, rgb: [u8; 3]| OcrWord { icon: (rgb == BLUE).then_some(FeedIcon::Kill), ..wc(text, x0, y, x1 - x0, rgb) };
        let row = |k: (f32, f32), v: &str, x: (f32, f32), y: f32| vec![line(vec![at("HotGerere", k.0, k.1, y, BLUE)]), line(vec![at(v, x.0, x.1, y, ORANGE)])];
        let sadu = |y: f32| row((0.8523, 0.8895), "SadU", (0.9476, 0.9640), y);
        let bimckv = |y: f32| row((0.8346, 0.8718), "BimckvKob", (0.9299, 0.9643), y);
        let norma = |y: f32| row((0.8304, 0.8677), "MoncuZpipb", (0.9257, 0.9640), y);
        let scrap = vec![line(vec![at("ilit#i", 0.9822, 1.0004, 0.0471, [160, 53, 62])])];
        let sigs = feed_frames(
            "HotGerere",
            vec![
                (861_590, [sadu(0.0251), bimckv(0.0598)].concat()),
                (862_597, [sadu(0.0251), bimckv(0.0598)].concat()),
                (863_626, [sadu(0.0251), bimckv(0.0598)].concat()),
                (864_626, [sadu(0.0301), scrap, bimckv(0.0671)].concat()),
                (865_627, [norma(0.0279), sadu(0.0628)].concat()),
                (866_649, [norma(0.0251), sadu(0.0628)].concat()),
                (867_663, norma(0.0253)),
                (869_664, row((0.8304, 0.8677), "gmpZ5c8", (0.9219, 1.0), 0.0946)),
                (870_693, norma(0.0946)),
            ],
        );
        assert_eq!(sigs.iter().filter(|s| matches!(s, Signal::Kill { .. })).count(), 3, "{sigs:?}");
        assert_eq!(sigs.iter().filter(|s| matches!(s, Signal::Elim { .. })).count(), 3, "{sigs:?}");
    }

    /// The same pair again after the feed was empty for longer than a row
    /// stays up is a new row, even with no row read in between.
    #[test]
    fn same_row_after_a_long_empty_feed_is_new() {
        let (b, o) = (BLUE, ORANGE);
        let row = || vec![kf_row(0.033, "HotGerere", b, "Cepucm", o)];
        let mut frames: Vec<(i64, Vec<OcrLine>)> = (0..4).map(|i| (100_000 + i * 1_000, row())).collect();
        frames.extend((4..20).map(|i| (100_000 + i * 1_000, vec![])));
        frames.extend((20..23).map(|i| (100_000 + i * 1_000, row())));
        let sigs = feed_frames("HotGerere", frames);
        assert_eq!(sigs.iter().filter(|s| matches!(s, Signal::Elim { .. })).count(), 2, "{sigs:?}");
    }

    #[test]
    fn same_kill_twice_on_screen_is_two_kills() {
        // An instant revive and the same elim again: two identical rows at
        // once, one under the other. One row read over and over (and
        // flickering, or read twice at the same place) stays one kill.
        let (blue, orange) = ([0, 133, 191], [240, 110, 0]);
        let row = |cy: f32| kf_row(cy, "Al-Nugnudato", blue, "JmacprKucdumic", orange);
        let count = |frames: Vec<(i64, Vec<OcrLine>)>| {
            let s = feed_frames("Al-Nugnudato", frames);
            (s.iter().filter(|x| matches!(x, Signal::Kill { .. })).count(), s.iter().filter(|x| matches!(x, Signal::Elim { .. })).count())
        };
        let once = vec![(1_000, vec![row(0.032)]), (2_000, vec![row(0.032)]), (3_000, vec![]), (4_000, vec![row(0.032)])];
        assert_eq!(count(once.clone()), (1, 1));
        // The same row read twice in one picture, at one place: one.
        let mut twice = once.clone();
        twice.push((5_000, vec![row(0.032), row(0.041)]));
        twice.push((5_500, vec![row(0.032), row(0.041)]));
        assert_eq!(count(twice.clone()), (1, 1));
        // A second row under the first: a second kill, and it stays two.
        let mut two = twice;
        two.push((6_000, vec![row(0.032), row(0.0665)]));
        two.push((7_000, vec![row(0.032), row(0.0665)]));
        two.push((8_000, vec![row(0.032), row(0.0665)]));
        assert_eq!(count(two), (2, 2));
        // Both at once from the start: two.
        assert_eq!(count(vec![(1_000, vec![row(0.032), row(0.0665)]), (2_000, vec![row(0.032), row(0.0665)])]), (2, 2));
        // Gone a while and back on its own: a new row, a new kill.
        assert_eq!(count(vec![(1_000, vec![row(0.032)]), (2_000, vec![row(0.032)]), (9_000, vec![row(0.032)])]), (2, 2));
    }

    /// Las Vegas 2026-12-04 21:43, round 1, 3:35-3:38: one kill on
    /// SizKumDufz, its row read again as "Si#1umDufz" (a "#" inside the
    /// name, no tag) at the same place: one kill.
    #[test]
    fn row_misread_with_a_hash_in_place_is_one_kill() {
        let row = |v: &str| kf_row(0.032, "HotGerere", BLUE, v, ORANGE);
        let s = feed_frames("HotGerere", vec![(1_000, vec![row("SizKkDuwz")]), (2_000, vec![row("SizKumDufz")]), (3_000, vec![row("Si#1umDufz")]), (4_000, vec![row("SizKumDufz")])]);
        assert_eq!(s.iter().filter(|x| matches!(x, Signal::Elim { .. })).count(), 1, "{s:?}");
        assert_eq!(s.iter().filter(|x| matches!(x, Signal::Kill { .. })).count(), 1, "{s:?}");
    }

    /// Bernal 2026-12-05 19:29, round 2, 7:28-7:35: one row "DibSibbakSulg >
    /// KuurakZazzuh" alone at the top for 8 s, its killer read five ways, and
    /// one picture with the whole feed caught part-way down: one kill
    /// (it was three, 2026-12-07).
    #[test]
    fn lone_top_row_read_many_ways_is_one_kill() {
        let (purple, blue, orange) = ([129, 63, 209], [3, 127, 177], [215, 110, 9]);
        let dig = |cy: f32, k: &str| kf_row(cy, k, purple, "KuurakZazzuh", blue);
        let s = feed_frames(
            "HotGerere",
            vec![
                (59_096, vec![kf_row(0.033, "DolrcihOhYcuupz", blue, "IDC", orange), kf_row(0.067, "IDC", orange, "DolrcihOhYcuulz", blue)]),
                (60_117, vec![kf_row(0.033, "DolrcihOhcuulz", blue, "IDC", orange), kf_row(0.067, "IDC", orange, "DolrcihOhYcuulz", blue)]),
                (61_125, vec![kf_row(0.032, "Dolrcih0hYcuulz", blue, "IDC", orange), kf_row(0.067, "IDC", orange, "Dolrcih0hYcuulz", blue)]),
                (62_146, vec![dig(0.033, "DibSibbakSulg"), kf_row(0.067, "DolrcihOhYcuulz", blue, "IDC", orange), kf_row(0.102, "IDC", orange, "DolrcihOhYcuulz", blue)]),
                (63_154, vec![dig(0.060, "DiaSibaakSulg"), kf_row(0.129, "IDC", orange, "DolrcihOhYcuulz", blue)]),
                (64_168, vec![dig(0.033, "DiaSibbakSuIg")]),
                (65_190, vec![dig(0.033, "DrbSrbbakSurg")]),
                (66_211, vec![dig(0.033, "DibSibbakSulg")]),
                (67_233, vec![]),
                (68_233, vec![dig(0.032, "Die qgeiD3t4")]),
                (69_262, vec![dig(0.033, "DiaSibbakSulg")]),
                (70_290, vec![]),
                (71_305, vec![]),
                (72_326, vec![]),
            ],
        );
        let digs: Vec<_> = s.iter().filter(|x| matches!(x, Signal::Kill { victim, .. } if victim == "KuurakZazzuh")).collect();
        assert_eq!(digs.len(), 1, "{s:?}");
        assert_eq!(s.iter().filter(|x| matches!(x, Signal::Kill { .. })).count(), 3, "{s:?}");
    }

    /// Monaco 2026-12-04 17:16, R1 3:14-3:27 (the real reads): you eliminate
    /// Ivar, his row leaves the top place, one picture reads no row, and
    /// "HotGerere > Gunhilda" (same pink team) comes into that place. Two
    /// kills: Gunhilda, read clean six times, is no misread of Ivar (it was
    /// folded into his row, 2026-12-08). The same holds for any two of one
    /// team killed by one player about 8 s apart.
    #[test]
    fn next_victim_of_the_same_team_in_the_empty_top_place_is_a_new_kill() {
        let (blue, pink) = ([3, 123, 169], [213, 49, 147]);
        let row = |cy: f32, k: &str, v: &str| kf_row(cy, k, blue, v, pink);
        let s = feed_frames(
            "HotGerere",
            vec![
                (92_689, vec![row(0.032, "HotGerere", "Ivar")]),
                (93_717, vec![row(0.033, "HotGerpe", "Ivy")]),
                (94_718, vec![row(0.035, "Hot6æ", "Ivy")]),
                (95_739, vec![row(0.032, "HotGerere", "Ivar")]),
                (96_761, vec![row(0.033, "HotGerere", "Ivar")]),
                (97_782, vec![row(0.033, "HotGerere", "Ivar")]),
                (98_797, vec![row(0.033, "HotGerere", "Ivar")]),
                (99_811, vec![]),
                (100_819, vec![row(0.032, "HotGerere", "Gunhilda")]),
                (101_820, vec![row(0.032, "HotGerere", "Gunhilda")]),
                (102_841, vec![row(0.033, "HotGerere", "Gunhilda")]),
                (103_842, vec![]),
                (104_863, vec![row(0.033, "", "Gunhilda")]),
                (105_892, vec![row(0.033, "HotGerere", "Gunhilda")]),
                (106_906, vec![row(0.032, "HotGerere", "Gunhilda")]),
                (107_907, vec![]),
                (108_928, vec![]),
                (109_936, vec![]),
                (110_937, vec![]),
                (111_937, vec![]),
            ],
        );
        let victims: Vec<&str> = s.iter().filter_map(|x| match x { Signal::Kill { victim, .. } => Some(victim.as_str()), _ => None }).collect();
        assert_eq!(victims, vec!["Ivar", "Gunhilda"], "{s:?}");
    }

    /// Monaco 2026-12-04 17:16, R1 3:08-3:20 (the real reads of that line): your "HotGerere >
    /// Ivar" slides in while "Gunhilda > Billy" is read in the top place, and its
    /// first read counts to that line until the next picture shows it was a new
    /// one. One elimination, Ivar's, when he fell; none at Billy's time.
    #[test]
    fn an_elim_read_into_the_line_before_goes_with_its_own_line() {
        const KILL: Option<FeedIcon> = Some(FeedIcon::Kill);
        // (text, x, width, top, height, colour, contrast, icon)
        type W<'a> = (&'a str, f32, f32, f32, f32, [u8; 3], f32, Option<FeedIcon>);
        let row = |ws: &[W]| OcrLine::from_words(ws.iter().map(|&(text, x, w, y, h, rgb, clear, icon)| OcrWord { letters: None, again: false, icon, clear: Some(clear), text: text.into(), x, y, w, h, rgb: Some(rgb) }).collect());
        let s = feed_frames(
            "HotGerere",
            vec![
                (188_486, vec![row(&[("Billy", 0.951, 0.014, 0.026, 0.013, [45,133,180], 177.0, None)])]),
                (189_493, vec![]),
                (190_501, vec![]),
                (191_522, vec![row(&[("?", 0.868, 0.040, 0.025, 0.014, [230,61,151], 131.0, KILL), ("-Billy", 0.945, 0.019, 0.025, 0.014, [65,126,167], 132.0, None)])]),
                (192_551, vec![row(&[("Billy", 0.951, 0.014, 0.025, 0.015, [36,130,176], 158.0, None)])]),
                (193_559, vec![row(&[("Guttlilda", 0.878, 0.029, 0.023, 0.016, [210,45,146], 202.0, KILL)]), row(&[("Blily", 0.951, 0.014, 0.025, 0.015, [4,123,170], 192.0, None)])]),
                (194_573, vec![row(&[("not6erere", 0.872, 0.036, 0.019, 0.022, [11,124,168], 150.0, KILL)]), row(&[("Ivr", 0.952, 0.013, 0.024, 0.014, [220,56,159], 161.0, None)])]),
                (195_574, vec![row(&[("HotGerere", 0.871, 0.038, 0.025, 0.015, [18,130,177], 123.0, None)]), row(&[("Ivar", 0.952, 0.013, 0.025, 0.012, [236,67,165], 98.0, None)])]),
                (196_602, vec![row(&[("HotGerpe", 0.871, 0.038, 0.025, 0.015, [28,144,194], 140.0, None)]), row(&[("Ivy", 0.952, 0.013, 0.025, 0.013, [222,67,170], 122.0, None)])]),
                (197_603, vec![row(&[("Hot6æ", 0.871, 0.038, 0.024, 0.016, [25,144,193], 124.0, KILL)]), row(&[("Ivy", 0.952, 0.013, 0.025, 0.012, [212,55,158], 123.0, None)])]),
                (198_624, vec![row(&[("HotGerere", 0.871, 0.038, 0.025, 0.014, [9,126,172], 144.0, KILL)]), row(&[("Ivar", 0.952, 0.012, 0.026, 0.011, [210,46,150], 224.0, None)])]),
            ],
        );
        let elims: Vec<(i64, &str)> = s.iter().filter_map(|x| match x { Signal::Elim { t, victim: Some(v), .. } => Some((*t, v.as_str())), _ => None }).collect();
        assert_eq!(elims, vec![(194_573, "IVAR")], "{s:?}");
    }

    /// The same with the line before up for longer than an elim waits for its pop-up
    /// (Fortune Stadium 2026-12-27 18:49, R2: a teammate's line from 4:27, yours in
    /// its place at 4:37 was one more elim, at 4:27).
    #[test]
    fn an_elim_read_into_a_line_up_for_long_goes_with_its_own_line() {
        let (b, r) = ([5, 119, 180], [170, 16, 47]);
        let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
        let mut s = Vec::new();
        for t in (267_000..300_000).step_by(1_000) {
            let lines = match t / 1_000 {
                // (Read as wide as yours once: it goes with that line at first.)
                270 => vec![kf_row(0.031, "Gmcnfi3kl", b, "Marble", r)],
                267..=276 => vec![kf_row(0.031, "Greenfield", b, "Marble", r)],
                277..=284 => vec![kf_row(0.032, "HotGerere", b, "Shadow", r)],
                _ => vec![],
            };
            s.extend(d.feed(&Observation { video: false, t_ms: t, region: "killfeed".into(), lines }));
        }
        s.extend(d.flush(i64::MAX));
        let elims: Vec<(i64, &str)> = s.iter().filter_map(|x| match x { Signal::Elim { t, victim: Some(v), .. } => Some((*t, v.as_str())), _ => None }).collect();
        assert_eq!(elims, vec![(277_000, "SHADOW")], "{s:?}");
    }

    /// Team Deathmatch 2026-12-04 18:31, R1 0:33-0:42 (the real reads): your
    /// "HotGerere > XorppvLFFJ" comes in on top read once as garbage, is pushed
    /// down by "Dihkxdec90 > HotGerere" and read right from then on. One kill:
    /// a lone garbled read is no row of its own to split from (it became two,
    /// 2026-12-08).
    #[test]
    fn a_row_first_read_as_garbage_then_right_is_one_kill() {
        let (b, r) = ([5, 119, 180], [170, 16, 47]);
        let s = feed_frames(
            "HotGerere",
            vec![
                (33_442, vec![kf_row(0.033, "Dihkxdec90", r, "DolrcihOhYcuulz", b), kf_row(0.067, "Seke", r, "TidkibrnMrebblap", b)]),
                (34_456, vec![kf_row(0.032, "Dihkxdec90", r, "DolrcihOhYcuulz", b)]),
                (36_479, vec![kf_row(0.025, "HotGerere", b, "joiGnyC)0ö.t", r), kf_row(0.061, "Txdec90", r, "DolrcihOhYcuulz", b)]),
                (37_479, vec![kf_row(0.033, "Dihkxdec90", r, "HotGerere", b), kf_row(0.067, "HotGerere", b, "XorppvLFFJ", r), kf_row(0.102, "Dihkxdec90", r, "DolrcihOhYcuulz", b)]),
                (38_508, vec![kf_row(0.033, "Dihkxdec90", r, "HOTGerere", b), kf_row(0.102, "hkxdec90", r, "DolrkOhcuulz", b)]),
                (39_536, vec![kf_row(0.033, "Dihkxdec90", r, "Hot6pere", b), kf_row(0.102, "Dihkxdec90", r, "D*khcuulz", b)]),
                (40_551, vec![kf_row(0.033, "Dihkxdec90", r, "HotGerere", b)]),
                (41_572, vec![kf_row(0.032, "OihkXdec90", r, "HotGerere", b), kf_row(0.067, "HotGerere", b, "XorppvLFFJ", r)]),
                (42_600, vec![]),
                (48_000, vec![]),
                (54_000, vec![]),
            ],
        );
        let johnny = s.iter().filter(|x| matches!(x, Signal::Kill { killer, .. } if killer == "HotGerere")).count();
        assert_eq!(johnny, 1, "{s:?}");
    }

    /// Skyway Stadium 2026-12-05 17:29, R2 8:47-8:56 (the real reads): "Sizzan_Sooc
    /// > HotGerere" sits on top over a bright stand, its killer read "SOOC" five
    /// times, then a new row pushes it one place down, where it reads in full. The
    /// same row moved down: one kill (it was two, 2026-12-08).
    #[test]
    fn a_row_pushed_down_is_followed_though_its_killer_reads_differently() {
        let (purple, blue, pink) = ([129, 63, 209], [3, 127, 177], [215, 50, 150]);
        let boot = |cy: f32, k: &str| kf_row(cy, k, purple, "HotGerere", blue);
        let s = feed_frames(
            "HotGerere",
            vec![
                (53_478, vec![boot(0.033, "SOOC")]),
                (54_507, vec![boot(0.032, "Boor")]),
                (55_514, vec![boot(0.033, "SOOC")]),
                (56_522, vec![boot(0.032, "SOO")]),
                (57_522, vec![boot(0.033, "SOO")]),
                (58_544, vec![kf_row(0.032, "KuurakZazzuh", blue, "KKYTn VukrpMZuta", pink), boot(0.067, "SIZZAN_SOOC")]),
                (59_552, vec![kf_row(0.032, "KuurakZazzuh", blue, "KKYTn VukrpMZuta", pink), boot(0.067, "SIZZAN_SOOC")]),
                (62_588, vec![kf_row(0.033, "KuurakZazzuh", blue, "TTV", pink)]),
                (68_000, vec![]),
                (74_000, vec![]),
            ],
        );
        let on_you = s.iter().filter(|x| matches!(x, Signal::Kill { victim, .. } if victim == "HotGerere")).count();
        assert_eq!(on_you, 1, "{s:?}");
    }

    /// Las Vegas Stadium 2026-12-04 21:43, R3 6:00-6:24 (the real reads): "HotGerere
    /// > GilgoZxussirz" on top, then a team row comes in on top and the next row
    /// reads "HotGerere > C.C.E", then "H.U.C.C.E". A new kill: three letters say
    /// nothing about which row it is (it was joined to Gilgo's row, 2026-12-08).
    #[test]
    fn a_short_read_name_shows_no_move_of_the_stack() {
        // Colours and clearness as read: The Steamrollers is your team (blue).
        let (blue, purple, red) = ([6, 123, 170], [150, 70, 220], [220, 110, 96]);
        let gilgo = |k: &str, v: &str| kf_row_clear(0.033, k, blue, 180.0, v, blue, 180.0);
        let team = |cy: f32| kf_row_clear(cy, "The Steamrollers", blue, 160.0, "The Jet Setters", purple, 136.0);
        let pekka = |v: &str| kf_row_clear(0.067, "HotGerere", blue, 180.0, v, purple, 115.0);
        let s = feed_frames(
            "HotGerere",
            vec![
                (40_459, vec![kf_row_clear(0.038, "HotGerere", blue, 180.0, "GilgoZxussihz", blue, 180.0)]),
                (41_466, vec![gilgo("HotGerere", "GilgoZxusTlrz")]),
                (42_467, vec![gilgo("HotGerere", "GilgoZxusslrz")]),
                (43_489, vec![gilgo("HotGerere", "GilgoZxussirz")]),
                (44_496, vec![gilgo("HotGerere", "GilgoZxusslrz")]),
                (45_504, vec![gilgo("HotGerere", "611goZxussirz")]),
                (46_525, vec![gilgo("HotGerere", "GilgoZxusslrz")]),
                (47_533, vec![gilgo("IotGerere", "GilgoZxusslrz")]),
                (48_554, vec![]),
                (49_555, vec![]),
                (50_583, vec![]),
                (51_605, vec![]),
                (52_605, vec![]),
                (53_620, vec![]),
                (54_641, vec![]),
                (55_656, vec![]),
                (56_671, vec![team(0.029), pekka("C.C.E"), kf_row_clear(0.157, "", blue, 0.0, "G/Æi", red, 75.0)]),
                (57_699, vec![team(0.031), kf_row_clear(0.067, "Hot6erere", blue, 180.0, "H.U C.C.E", purple, 111.0)]),
                (58_720, vec![team(0.030), pekka("H.U.C.C.E")]),
                (59_728, vec![team(0.030), pekka("H.U.C.C.E")]),
                (60_743, vec![pekka("H.U CE")]),
                (61_750, vec![team(0.030), pekka("H.U.C.C.E")]),
                (67_000, vec![]),
                (73_000, vec![]),
            ],
        );
        let mine: Vec<&str> = s.iter().filter_map(|x| match x { Signal::Kill { killer, victim, .. } if killer.contains("Gerere") => Some(victim.as_str()), _ => None }).collect();
        assert_eq!(mine.len(), 2, "{s:?}");
        assert!(mine.iter().any(|v| v.contains("C.C.E")), "{s:?}");
    }

    /// TDM 2026-12-04 18:31, R1 1:28-1:40 (the real reads): "Dihkxdec90 >
    /// DolrcihOhYcuulz" comes in on top in a picture where the rows under it
    /// were not read; a second later a new row comes in over it. The two older
    /// rows show the stack moved two places, the Dihkxdec row moved one: the
    /// same row, one kill (it was two, 2026-12-08).
    #[test]
    fn a_row_read_alone_on_top_is_followed_when_the_stack_moves() {
        let (b, r) = ([5, 119, 180], [170, 16, 47]);
        let s = feed_frames(
            "HotGerere",
            vec![
                (0_625, vec![kf_row(0.032, "HotGerere", b, "Seke", r), kf_row(0.066, "BihlonCa5guc.i", b, "hiwwZucdf89", r)]),
                (1_647, vec![kf_row(0.032, "hHoÅGerere", b, "Seke", r), kf_row(0.068, "BihlonCagguc", b, "WkahiwwZucdf89", r)]),
                (2_648, vec![kf_row(0.033, "XorppvLFFJ", r, "TidkibrnMrebblap", b), kf_row(0.067, "HotGerere", b, "Seke", r), kf_row(0.102, "BihlonCagguc", b, "ZkahiwwZucdf89", r)]),
                (3_676, vec![kf_row(0.033, "XorppvLFFJ", r, "TidkibrnMrebblap", b), kf_row(0.067, "HotGerere", b, "Seke", r), kf_row(0.102, "Bihlon Cagguc", b, "ZkahiwwZucdf89", r)]),
                (4_690, vec![kf_row(0.032, "Dihkxdec90", r, "DolrcihOniYcúúiZ", b)]),
                (5_712, vec![kf_row(0.032, "BihlonCagguc", b, "XorppvLFFJ", r), kf_row(0.067, "Dihkxdec90", r, "DolrcihOhYcuulz", b), kf_row(0.102, "XorppvLFFJ", r, "TidkibrnMrebblap", b), kf_row(0.136, "HotGerere", b, "Seke", r)]),
                (6_713, vec![kf_row(0.032, "BihlonCäggúc,2", b, "XorppvLFFJ", r), kf_row(0.067, "Dihkxda?O", r, "DdlrcphOhYcuulz", b), kf_row(0.102, "", r, "TidkibrnMrebblap", b)]),
                (7_713, vec![kf_row(0.032, "BihlonCagguc", b, "XorppvLFFJ", r), kf_row(0.067, "ykxdT90", r, "DolrcihOhYcuulz", b), kf_row(0.102, "XornvkFFJ", r, "TidkibrnMrebblap", b)]),
                (8_742, vec![kf_row(0.067, "Dihkxdec90", r, "DolrckOhYcuulz", b), kf_row(0.102, "XorppvLFFJ", r, "TidkibrnMrebblan", b)]),
                (9_749, vec![kf_row(0.033, "BihlonCagguc", b, "XorppvLFFJ", r), kf_row(0.067, "Dihkxdec90", r, "DolrcihOhYcuulz", b), kf_row(0.106, "XorppvO()(V", r, "TidkibrnMrebblap", b)]),
                (10_750, vec![kf_row(0.033, "BihlonCagguc", b, "xorppvLFFJ", r), kf_row(0.067, "Dihkxdec90", r, "DolrcihOhYcuulz", b)]),
                (11_778, vec![kf_row(0.033, "BihlonCagguc", b, "XorppvLFFJ", r), kf_row(0.067, "Dihkxdec90", r, "DolrcihOhYcuulz", b)]),
                (17_000, vec![]),
                (23_000, vec![]),
            ],
        );
        let dolrcih = s.iter().filter(|x| matches!(x, Signal::Kill { killer, .. } if killer.starts_with("Dihkx"))).count();
        assert_eq!(dolrcih, 1, "{s:?}");
    }

    /// Nozomi 2026-12-04 18:31, R1 9:30-10:00 (the real reads): "HotGerere > Seke"
    /// at 9:37, read at 9:43 as "HotGerere > diliie" three places down. One kill.
    #[test]
    fn a_victim_misread_as_the_row_is_pushed_down_is_one_kill() {
        let (B, R, O, P) = ([5u8, 119, 180], [170u8, 16, 47], [217u8, 106, 10], [120u8, 60, 200]);
        let _ = (B, R, O, P);
        let s = feed_frames(
            "HotGerere",
            vec![
                (0, vec![]),
                (1021, vec![kf_row(0.032, "", B, "HotGerere", B)]),
                (2050, vec![]),
                (3071, vec![kf_row(0.066, "atnuizat", R, "TidkibrnMrebblaf", B)]),
                (4099, vec![kf_row(0.032, "Yoh", R, "DolrcihOhYcuulz", B), kf_row(0.067, "", B, "TidkiarnMrebblap", B), kf_row(0.104, "TidkibrnMrebblap", B, "ZkahiwwZucJ9", R)]),
                (5128, vec![kf_row(0.032, "", B, "cihOhYcuul", B), kf_row(0.067, "Dainumzm•t", R, "ibrnMrebbla", B), kf_row(0.102, "uter", B, "ZkahiwwZucdf89", R)]),
                (6142, vec![kf_row(0.026, "", B, "heels", B)]),
                (7150, vec![kf_row(0.032, "Hotu—a", B, "Seke", R), kf_row(0.101, "Dátnuizat", R, "Tnd*nMrebblap", B), kf_row(0.136, "", B, "ZkahiwwZucdf89", R)]),
                (8151, vec![kf_row(0.031, "", B, "Seke", R), kf_row(0.067, "XorppvD(FJ.'a", R, "DolrcihOhYcuulz", B), kf_row(0.102, "Datnußat", R, "TidkibrnMrebblap", B), kf_row(0.136, "TidkibrnMrebblap", B, "ZkahiwwZucdf89", R)]),
                (9151, vec![kf_row(0.032, "Hotuer", B, "Seke", R), kf_row(0.136, "#nMrebbnap", B, "ZkahirrZucdj.89", R)]),
                (10159, vec![kf_row(0.067, "ornvLFFJ", R, "BihlonCag", B), kf_row(0.136, "XorppvLFFJ", R, "DoprcihOhYcuulj", B)]),
                (11166, vec![kf_row(0.031, "", B, "Datnuizat", R), kf_row(0.101, "", B, "Seke", R)]),
                (12195, vec![]),
                (13216, vec![kf_row(0.033, "KuurakZazzuh", B, "zrovLFFJ", R), kf_row(0.090, "IornvkFFJ", R, "BihlonCagguc", B), kf_row(0.134, "HotGerere", B, "diliie", R)]),
                (14245, vec![kf_row(0.066, "KuurakZäzzuh", B, "Datnuizat", R), kf_row(0.101, "GrppvLFFJ", R, "Bihlon Cagguc", B), kf_row(0.136, "HotGerere", B, "Seke", R)]),
                (15245, vec![kf_row(0.032, "", B, "xorppvLFFJ", R), kf_row(0.070, "fzzuh", B, "Datnuizat", R), kf_row(0.102, "XorppvLFFJ", R, "Bihlon Ruber", B)]),
                (16246, vec![kf_row(0.066, "", B, "Datnumzat", R), kf_row(0.101, "", B, "Cagguc", B)]),
                (17254, vec![kf_row(0.041, "tiber", B, "XorppvkFFJ", R), kf_row(0.074, "turakZazzui", B, "Datnuizat", R), kf_row(0.108, "XorrmivkwFJk", R, "BihlonCagguc", B)]),
                (18261, vec![kf_row(0.033, "KuurakZazzuh", B, "XorppvLFFJ", R)]),
                (19290, vec![kf_row(0.032, "", B, "XorppvLFFJ", R)]),
                (20290, vec![]),
                (21312, vec![]),
                (22333, vec![]),
                (23341, vec![]),
                (24355, vec![]),
                (25356, vec![]),
                (26357, vec![]),
                (27357, vec![kf_row(0.033, "DolrcihOhYcuulz", B, "Dihkxdec90", R)]),
                (28379, vec![kf_row(0.032, "DolrcihOhYcuulz", B, "Dihkxdec90", R)]),
                (29380, vec![]),
            ],
        );
        let n = s.iter().filter(|x| matches!(x, Signal::Kill { killer: k, victim: v, .. } if k.to_uppercase().starts_with("HOT") && (v.contains("Seke") || v.contains("diliie")))).count();
        assert_eq!(n, 1, "{s:?}");
    }

    /// Monaco 2026-12-04 18:54, R1 7:05-7:25 (the real reads): "DolrcihOhYcuulz >
    /// ErroatcetcHimuv", read at 7:15 as "> tiliij" two places down. One kill.
    #[test]
    fn a_victim_misread_two_places_down_is_one_kill() {
        let (B, R, O, P) = ([5u8, 119, 180], [170u8, 16, 47], [217u8, 106, 10], [120u8, 60, 200]);
        let _ = (B, R, O, P);
        let s = feed_frames(
            "HotGerere",
            vec![
                (0, vec![kf_row(0.032, "Dolrcih0hYcuuiz", B, "MtulekuXo", P)]),
                (1001, vec![]),
                (2022, vec![]),
                (3051, vec![]),
                (4052, vec![]),
                (5073, vec![]),
                (6081, vec![kf_row(0.031, "ErroatcetcHimuv", P, "KuurakZazzuh", B)]),
                (7088, vec![kf_row(0.032, "DolrcihOhYcuulz", B, "ErroatcetcHimuv", P), kf_row(0.067, "ErroatcetcHimuv", P, "KuurakZazzuh", B)]),
                (8103, vec![kf_row(0.020, "akrkhahyhuulz", B, "1121Pl ErroatcetcHlmuv", P), kf_row(0.053, "ErroatcetcHimuv", P, "KuurakZazzuh", B)]),
                (9103, vec![kf_row(0.040, "DolrcihOhYcuulz", B, "ErroatcetcHimuv", P), kf_row(0.075, "ErroatcetcHimuv", P, "KuurakZazzuh", B)]),
                (10118, vec![kf_row(0.100, "DolrcihOhYcuulz", B, "tiliij", P)]),
                (11119, vec![kf_row(0.032, "The Live Wires", R, "The Mighty", R), kf_row(0.067, "Glipek", P, "DolrcihOhYcuulz", B), kf_row(0.101, "DolrcihOhYcuulz", B, "jp) ErroatcetcHimuv", P), kf_row(0.136, "ErroatcetcHimuv", P, "KuurakZazzuh", B)]),
                (12126, vec![kf_row(0.031, "The Live Wires", R, "The Mighty", R), kf_row(0.067, "Glipek", P, "Dolrcih0hYcuulz", B), kf_row(0.100, "DolrcihOhYcuulz", B, "Erroap#ntcHimuv", P), kf_row(0.136, "ErroatcetcHimuv", P, "KuurakZazzuh", B)]),
                (13148, vec![]),
                (14176, vec![kf_row(0.033, "The Live Wires", R, "The Mighty", R), kf_row(0.066, "Glipek", P, "Dolrci@iYcuulz", B), kf_row(0.101, "Dolrcih0hYcuulz", B, "gti", P)]),
                (15191, vec![kf_row(0.031, "The Live", R, "The Mlghty", R), kf_row(0.066, "tlÆ) Glipek", P, "Dolrcih0hYcuuiz", B)]),
                (16191, vec![kf_row(0.031, "The LiVT Wires", R, "The Mighty", R), kf_row(0.067, "Glipek", P, "DolrcihOhYcuulz", B)]),
                (17199, vec![kf_row(0.032, "The Live Wires", R, "The Mighty", R), kf_row(0.067, "GLipek", P, "DolrcihOhYcuulz", B)]),
                (18213, vec![]),
                (19228, vec![]),
            ],
        );
        let n = s.iter().filter(|x| matches!(x, Signal::Kill { killer: k, victim: v, .. } if k.contains("olrc") && !v.is_empty() && !v.contains("Mtuleku"))).count();
        assert_eq!(n, 1, "{s:?}");
    }

    /// Monaco 2026-12-05 18:26, R1 1:00-1:52 (the real reads): "HotGerere >
    /// Cgult13_1", read at 1:44 as "> C*rXi" with a map marker over the name,
    /// one place down. One kill.
    #[test]
    fn a_map_marker_over_the_victim_is_one_kill() {
        let (B, R, O, P) = ([5u8, 119, 180], [170u8, 16, 47], [217u8, 106, 10], [120u8, 60, 200]);
        let _ = (B, R, O, P);
        let s = feed_frames(
            "HotGerere",
            vec![
                (0, vec![]),
                (799, vec![]),
                (1800, vec![]),
                (2821, vec![]),
                (3843, vec![]),
                (4843, vec![]),
                (5872, vec![]),
                (6886, vec![]),
                (7894, vec![]),
                (8916, vec![]),
                (9930, vec![]),
                (10958, vec![]),
                (11987, vec![]),
                (12994, vec![]),
                (13995, vec![]),
                (15010, vec![]),
                (16010, vec![]),
                (17025, vec![]),
                (18053, vec![]),
                (19061, vec![]),
                (20068, vec![]),
                (21090, vec![]),
                (22097, vec![]),
                (23112, vec![]),
                (24120, vec![]),
                (25134, vec![]),
                (26156, vec![kf_row(0.032, "TwrcokimAyam", R, "Dolrcih0hYcuulz", B)]),
                (27184, vec![kf_row(0.033, "TwrcokimAyam", R, "DolrcihOhYcuulz", B)]),
                (28206, vec![kf_row(0.032, "TwrcokimAyam", R, "Dolrcph0hYcuulz", B)]),
                (29220, vec![]),
                (30249, vec![]),
                (31249, vec![kf_row(0.032, "TwrcokimAyam", R, "Dolrcph0hYcuulz", B)]),
                (32271, vec![]),
                (33292, vec![kf_row(0.033, "TwrcokimAyam", R, "Dolrcph0hYcuulz", B)]),
                (34321, vec![]),
                (35335, vec![]),
                (36336, vec![]),
                (37336, vec![]),
                (38337, vec![kf_row(0.035, "HotGerere", B, "Cgult13", R), kf_row(0.070, "KuurakZazzuh", B, "Zkheiunk_Rnilli", R)]),
                (39338, vec![]),
                (40345, vec![kf_row(0.030, "HotGerere", B, "rupi9.1", R)]),
                (41360, vec![kf_row(0.032, "HotGerere", B, "Cgult13", R), kf_row(0.067, "KuurakZazzuh", B, "Zkheisnk_Rnilli", R)]),
                (42360, vec![kf_row(0.067, "HotGerere", B, "Cgult13", R), kf_row(0.102, "KuurakZazzuh", B, "Zkheisnk Rnilli", R)]),
                (43375, vec![kf_row(0.032, "TwrpkimAbam", R, "HotGerere", B), kf_row(0.067, "HotGerere", B, "Cg t13", R), kf_row(0.102, "KuurakZazzuh", B, "Zkheisnk_Rnilli", R)]),
                (44383, vec![kf_row(0.032, "TwrcokimAyam", R, "IotGerere", B), kf_row(0.069, "HotGerere", B, "C*rXi", R), kf_row(0.102, "KuuhcakZazzuh", B, "Zkheisnk_Rnilli", R)]),
                (45383, vec![kf_row(0.032, "TwrcokimAyam", R, "HotGerere", B), kf_row(0.067, "HotGerere", B, "Cgult13", R), kf_row(0.102, "KuurakZazzuh", B, "Zkheisnk_Rnilli", R)]),
                (46384, vec![kf_row(0.032, "TwrcokimAyam", R, "HotGerere", B)]),
                (47384, vec![kf_row(0.032, "TwrcokimAyam", R, "IotGerere", B)]),
                (48413, vec![]),
                (49420, vec![kf_row(0.033, "", B, "Kúbrak27zzqh", B), kf_row(0.073, "TvpkimAyam", R, "rTqpBat1fhf", B)]),
                (50428, vec![]),
                (51450, vec![]),
            ],
        );
        let n = s.iter().filter(|x| matches!(x, Signal::Kill { killer: k, victim: v, .. } if k.to_uppercase().starts_with("HOT"))).count();
        assert_eq!(n, 1, "{s:?}");
    }

    /// Las Vegas 2026-12-05 13:50, R1 10:40-11:00 (the real reads): "Gmisszv >
    /// KuurakZazzuh", read once as "Gmezf > KuurakZazzuh". One kill.
    #[test]
    fn a_killer_misread_beside_its_row_is_one_kill() {
        let (B, R, O, P) = ([5u8, 119, 180], [170u8, 16, 47], [217u8, 106, 10], [120u8, 60, 200]);
        let _ = (B, R, O, P);
        let s = feed_frames(
            "HotGerere",
            vec![
                (0, vec![kf_row(0.033, "Htztu", R, "HotGerere", B)]),
                (769, vec![kf_row(0.032, "BohdopEH*tztu", R, "HotGerere", B)]),
                (1784, vec![]),
                (2791, vec![kf_row(0.033, "BohdopúHåtztu", R, "Hot6erere", B)]),
                (3806, vec![kf_row(0.032, "Bohdop Hetztu", R, "HotGerere", B)]),
                (4827, vec![kf_row(0.032, "Gt)ndoprEepztu", R, "HotGerere", B)]),
                (5849, vec![kf_row(0.038, "Bohdop Hetztu", R, "IotGerere", B)]),
                (6849, vec![]),
                (7878, vec![]),
                (8892, vec![]),
                (9914, vec![kf_row(0.033, "Gmezf", O, "KuurakZazzuh", B)]),
                (10921, vec![kf_row(0.033, "Gmisszv", O, "Kuu", B)]),
                (11943, vec![kf_row(0.033, "Gmisszv", O, "KuurakZazzuh", B)]),
                (12950, vec![kf_row(0.033, "Oisszv", O, "KuurakZazzuh", B)]),
                (13979, vec![kf_row(0.033, "Gmisszv", O, "KuurakZazzuh", B)]),
                (15000, vec![]),
                (16029, vec![kf_row(0.033, "Gmisszv", O, "KuurakZazzuh", B)]),
                (17057, vec![kf_row(0.032, "Gmisszf", O, "Kcuri'Zazzui", B)]),
                (18079, vec![kf_row(0.033, "GilgoZxussirz", B, "HotGerere", B)]),
                (19093, vec![kf_row(0.033, "GilgoZxussirz", B, "HotGerere", B)]),
            ],
        );
        let n = s.iter().filter(|x| matches!(x, Signal::Kill { killer: k, victim: v, .. } if (k.starts_with("Gmi") || k.starts_with("Gme")) && v.contains("uur"))).count();
        assert_eq!(n, 1, "{s:?}");
    }

    /// Las Vegas 2026-12-05 13:50, R1 4:10-4:56 (the real reads): "KuurakZazzuh >
    /// Jet" first read one place down with the top row unread, then again
    /// after a blank picture. One kill.
    #[test]
    fn a_row_cut_off_at_the_top_then_at_rest_is_one_kill() {
        let (B, R, O, P) = ([5u8, 119, 180], [170u8, 16, 47], [217u8, 106, 10], [120u8, 60, 200]);
        let _ = (B, R, O, P);
        let s = feed_frames(
            "HotGerere",
            vec![
                (0, vec![]),
                (1001, vec![]),
                (2008, vec![]),
                (3009, vec![]),
                (4037, vec![]),
                (5066, vec![]),
                (6080, vec![]),
                (7095, vec![]),
                (8109, vec![]),
                (9124, vec![]),
                (10145, vec![]),
                (11153, vec![]),
                (12161, vec![]),
                (13175, vec![]),
                (14183, vec![]),
                (15204, vec![]),
                (16212, vec![]),
                (17219, vec![]),
                (18234, vec![]),
                (19234, vec![]),
                (20242, vec![]),
                (21250, vec![]),
                (22264, vec![]),
                (23293, vec![]),
                (24293, vec![]),
                (25315, vec![]),
                (26315, vec![]),
                (27316, vec![]),
                (28337, vec![]),
                (29359, vec![]),
                (30387, vec![]),
                (31402, vec![]),
                (32430, vec![kf_row(0.032, "RUMMX", P, "GilgoZxussirz", B)]),
                (33445, vec![kf_row(0.032, "RUMMX", P, "GilgoZxusslrz", B)]),
                (34459, vec![kf_row(0.032, "RUMMX", P, "GilgoZxusslhZ';2", B)]),
                (35460, vec![kf_row(0.052, "RUMMX", P, "611cJoZ'i'usiirz", B)]),
                (36468, vec![kf_row(0.066, "KuurakZazzuh", B, "Fap", P), kf_row(0.101, "RUMMX", P, "GilgoZxussirz", B)]),
                (37468, vec![kf_row(0.031, "RUMMX", P, "KuurakZazzuh", B), kf_row(0.067, "KuurakZazzuh", B, "let", P), kf_row(0.102, "RUMMX", P, "GilgoZxussirz", B)]),
                (38469, vec![]),
                (39477, vec![kf_row(0.066, "Kuuhcakbazzuh•s", B, "Fap", P), kf_row(0.102, "", B, "GilgoZxusslrz", B)]),
                (40477, vec![kf_row(0.023, "GUMMX", P, "KuurakZazzuh", B)]),
                (41499, vec![kf_row(0.041, "RUMMX", P, "K.uurak2äzziuh", B), kf_row(0.077, "KuurakZazzuh", B, "Fap", P)]),
                (42527, vec![kf_row(0.068, "Kuurak2azzmh", B, "Fap", P)]),
                (43528, vec![kf_row(0.024, "MMX", P, "KuurakZazzuh", B)]),
                (44549, vec![]),
            ],
        );
        let n = s.iter().filter(|x| matches!(x, Signal::Kill { killer: k, victim: v, .. } if k.starts_with("Kuu") && (v.contains("Fap") || v.contains("let")))).count();
        assert_eq!(n, 1, "{s:?}");
    }

    /// Las Vegas 2026-12-06 17:48, R1 9:50-10:25 (the real reads and colours):
    /// "NONNWLICIU > Scueedfecd" (pink on blue) up for five seconds, then the
    /// revive "HotGerere > Scueedfecd" comes in at the same place: a death and
    /// a revive, never one row read twice.
    #[test]
    fn a_kill_then_a_revive_of_the_same_player_in_its_place_stays_two() {
        let (B, R, O, P) = ([5u8, 119, 180], [170u8, 16, 47], [217u8, 106, 10], [120u8, 60, 200]);
        let _ = (B, R, O, P);
        let s = feed_frames(
            "HotGerere",
            vec![
                (0, vec![]),
                (1015, vec![]),
                (2023, vec![]),
                (3023, vec![]),
                (4031, vec![]),
                (5038, vec![]),
                (6067, vec![]),
                (7074, vec![]),
                (8082, vec![]),
                (9096, vec![]),
                (10111, vec![]),
                (11126, vec![]),
                (12147, vec![kf_row_clear(0.033, "DolrcihOhYcuulz", [18, 136, 182], 111.2, "Biskezox57", [219, 125, 27], 151.7)]),
                (13175, vec![kf_row_clear(0.032, "DolrcihOhYcuulz", [23, 139, 185], 127.2, "Biukezox57", [221, 134, 40], 169.9)]),
                (14197, vec![kf_row_clear(0.067, "", [0, 0, 1], 200.0, "Biukezof57", [189, 129, 51], 158.5)]),
                (15211, vec![kf_row_clear(0.067, "", [0, 0, 1], 200.0, "Biskezox57", [217, 115, 18], 151.9)]),
                (16226, vec![kf_row_clear(0.067, "DolrcihOhcuulz", [13, 131, 177], 112.6, "Biukezox57", [216, 117, 21], 151.8)]),
                (17234, vec![kf_row_clear(0.031, "NONNWLICIU", [240, 75, 183], 146.4, "Scueedfecd", [7, 130, 177], 127.3)]),
                (18241, vec![]),
                (19256, vec![kf_row_clear(0.031, "NONNWLICIU", [232, 68, 176], 141.0, "Smueedfecd", [31, 156, 204], 179.4)]),
                (20263, vec![kf_row_clear(0.031, "NONNWLICIU", [243, 75, 183], 159.4, "Scueedfecd", [33, 155, 203], 194.3)]),
                (21264, vec![kf_row_clear(0.031, "NONNWLICIU", [236, 74, 183], 158.1, "Scueedfecd", [33, 157, 204], 208.5)]),
                (22278, vec![kf_row_clear(0.041, "", [0, 0, 1], 200.0, "Scueedfecd", [44, 129, 167], 106.8)]),
                (23307, vec![]),
                (24328, vec![kf_row_clear(0.032, "HotGepe", [30, 158, 205], 137.8, "Suueed«i", [15, 142, 190], 93.5)]),
                (25350, vec![kf_row_clear(0.032, "HotGerere", [5, 127, 175], 121.9, "Scuadxcd", [25, 157, 205], 154.5)]),
                (26351, vec![kf_row_clear(0.032, "HotGppe", [18, 136, 182], 105.0, "Scueedfecd", [3, 127, 175], 162.7)]),
                (27358, vec![]),
                (28380, vec![kf_row_clear(0.032, "HotGerere", [7, 128, 175], 136.5, "Scueedfecd", [2, 126, 174], 178.3)]),
                (29380, vec![kf_row_clear(0.033, "HotGerere", [12, 130, 176], 110.9, "Scueedfecd", [5, 129, 178], 133.6)]),
                (30381, vec![kf_row_clear(0.022, "", [0, 0, 1], 200.0, "Scueedfecd", [2, 121, 167], 144.2)]),
                (31388, vec![]),
                (32389, vec![]),
                (33404, vec![]),
            ],
        );
        let n = s.iter().filter(|x| matches!(x, Signal::Kill { victim: v, .. } if v.starts_with("Scu") || v.starts_with("Smu") || v.starts_with("Suu"))).count();
        assert_eq!(n, 2, "{s:?}");
    }

    /// Monaco 2026-12-05 18:26, R1 1:44, the full read: the yellow "B" map
    /// marker over "Cgult13_1" read it "C*rXi" in orange, one picture, in the
    /// very place of "HotGerere > Cgult13", under "TwrcokimAyam > HotGerere"
    /// read unmoved above it. One kill, not two (reads traced from the run).
    #[test]
    fn a_map_marker_over_the_victim_in_the_full_read_is_one_kill() {
        let s = feed_frames(
            "HotGerere",
            vec![
                (0, vec![kf_row_clear(0.033, "TwrcokimAyam", [213, 44, 135], 190.9, "Dolrcph0hYcuulz", [9, 124, 164], 181.4)]),
                (5045, vec![kf_row_clear(0.035, "HotGerere", [8, 121, 165], 189.5, "Cgult13", [215, 43, 145], 217.4), kf_row_clear(0.070, "KuurakZazzuh", [8, 125, 171], 194.0, "Zkheiunk_Rnilli", [218, 45, 147], 222.5)]),
                (7053, vec![kf_row_clear(0.030, "HotGerere", [13, 124, 170], 143.6, "rupi9.1", [207, 51, 145], 108.7)]),
                (8068, vec![kf_row_clear(0.032, "HotGerere", [3, 124, 169], 196.0, "Cgult13", [214, 43, 146], 218.9), kf_row_clear(0.067, "KuurakZazzuh", [2, 123, 170], 195.1, "Zkheisnk_Rnilli", [212, 43, 146], 219.2)]),
                (9068, vec![kf_row_clear(0.067, "HotGerere", [6, 123, 168], 192.2, "Cgult13", [215, 43, 146], 222.3), kf_row_clear(0.102, "KuurakZazzuh", [6, 123, 167], 190.8, "Zkheisnk Rnilli", [214, 42, 145], 220.2)]),
                (10083, vec![kf_row_clear(0.032, "TwrpkimAbam", [219, 55, 147], 128.7, "HotGerere", [7, 124, 168], 184.1), kf_row_clear(0.067, "HotGerere", [78, 155, 164], 111.7, "Cg t13", [218, 45, 138], 220.2), kf_row_clear(0.102, "KuurakZazzuh", [27, 147, 191], 149.1, "Zkheisnk_Rnilli", [215, 46, 141], 207.4)]),
                (11091, vec![kf_row_clear(0.032, "TwrcokimAyam", [216, 44, 139], 191.7, "IotGerere", [9, 125, 166], 187.6), kf_row_clear(0.069, "HotGerere", [10, 127, 156], 168.4, "C*rXi", [232, 111, 86], 170.5), kf_row_clear(0.102, "KuuhcakZazzuh", [10, 127, 168], 183.2, "Zkheisnk_Rnilli", [215, 44, 138], 192.5)]),
                (12091, vec![kf_row_clear(0.032, "TwrcokimAyam", [215, 45, 142], 191.2, "HotGerere", [8, 126, 167], 181.5), kf_row_clear(0.067, "HotGerere", [9, 126, 166], 178.6, "Cgult13", [216, 45, 144], 194.7), kf_row_clear(0.102, "KuurakZazzuh", [9, 126, 166], 177.7, "Zkheisnk_Rnilli", [214, 46, 141], 194.0)]),
                (13092, vec![kf_row_clear(0.032, "TwrcokimAyam", [215, 45, 141], 190.1, "HotGerere", [12, 126, 165], 185.9)]),
                (14092, vec![kf_row_clear(0.032, "TwrcokimAyam", [218, 44, 137], 184.3, "IotGerere", [11, 126, 165], 186.7)]),
                (16000, vec![]),
                (18000, vec![]),
                (20000, vec![]),
                (22000, vec![]),
            ],
        );
        let n = s.iter().filter(|x| matches!(x, Signal::Kill { killer: k, .. } if k == "HotGerere")).count();
        assert_eq!(n, 1, "{s:?}");
    }

    /// Monaco 2026-12-05 18:26, R1 4:09-4:22: "HotGerere > toatey" (its
    /// first read garbled, "ecw"), then "HotGerere > Gouk" in the place it
    /// left. Two kills: the row's name had settled on toatey, and Gouk is
    /// clearly another name; the garbled read let Gouk in as the same row.
    #[test]
    fn a_settled_name_keeps_out_a_clearly_other_name() {
        let (b, o) = ([10u8, 126, 168], [221u8, 109, 7]);
        let mut frames = vec![(0, vec![kf_row(0.032, "HotGerere", b, "ecw", o)])];
        for t in [1_000, 2_000, 3_000] {
            frames.push((t, vec![kf_row(0.032, "HotGerere", b, "toatey", o)]));
        }
        frames.push((4_000, vec![]));
        frames.push((5_000, vec![]));
        for t in [6_000, 7_000, 8_000, 9_000] {
            frames.push((t, vec![kf_row(0.032, "The Jet Setters", b, "The Boundless", o), kf_row(0.067, "HotGerere", b, "Gouk", o)]));
        }
        for t in [12_000, 15_000, 18_000] {
            frames.push((t, vec![]));
        }
        let s = feed_frames("HotGerere", frames);
        let n = s.iter().filter(|x| matches!(x, Signal::Kill { killer: k, .. } if k == "HotGerere")).count();
        assert_eq!(n, 2, "{s:?}");
    }

    /// Two kills by one player of one team, the second coming in on top while
    /// the first is still read one place down: two kills, never one row read
    /// twice (`fold_one_off` takes only a row read once).
    #[test]
    fn two_kills_by_one_killer_of_one_team_stay_two() {
        let (b, o) = ([5u8, 119, 180], [217u8, 106, 10]);
        let mut frames = vec![(0, vec![kf_row(0.032, "HotGerere", b, "Gmisszv", o)])];
        for t in (1_000..=6_000).step_by(1_000) {
            frames.push((t, vec![kf_row(0.032, "HotGerere", b, "bmavjrills", o), kf_row(0.067, "HotGerere", b, "Gmisszv", o)]));
        }
        let s = feed_frames("HotGerere", frames);
        assert_eq!(s.iter().filter(|x| matches!(x, Signal::Kill { .. })).count(), 2, "{s:?}");
    }

    /// A new row on top with the killer of the row under it and its victim
    /// misread: a new kill, not the lower row misread.
    #[test]
    fn a_new_row_on_top_with_a_lower_rows_killer_is_new() {
        let (b, r) = ([5u8, 119, 180], [170u8, 16, 47]);
        let mut frames: Vec<(i64, Vec<OcrLine>)> = (0..4).map(|i| (i * 1_000, vec![kf_row(0.032, "HotGerere", b, "Seke", r)])).collect();
        frames.push((4_000, vec![kf_row(0.032, "HotGerere", b, "Xq9zz", r), kf_row(0.067, "HotGerere", b, "Seke", r)]));
        for t in (5_000..=8_000).step_by(1_000) {
            frames.push((t, vec![kf_row(0.032, "HotGerere", b, "Luuj", r), kf_row(0.067, "HotGerere", b, "Seke", r)]));
        }
        let s = feed_frames("HotGerere", frames);
        assert_eq!(s.iter().filter(|x| matches!(x, Signal::Kill { .. })).count(), 2, "{s:?}");
    }

    /// Seoul 2026-12-04 20:32, R2 1:04-1:13 (the real reads): "> KuurakZazzuh",
    /// no killer name, on top for 5 s; then you revive him and "HotGerere +
    /// KuurakZazzuh" comes in on top. The revive is a row of its own, at its
    /// own time: it was taken for the kill row (the same two names, one
    /// blank), dated 1:04, and counted again with the pop-up at 1:10
    /// (2026-12-08).
    #[test]
    fn a_row_with_no_killer_is_not_the_revive_row_over_it() {
        let (blue, pink) = ([3, 124, 173], [213, 45, 153]);
        let moog = |cy: f32| kf_row(cy, "HotGerere", blue, "Moog", pink);
        let neon = |cy: f32| kf_row(cy, "DolrcihOhYcuulz", blue, "RaorZmaf33", pink);
        let down = |cy: f32| kf_row(cy, "", blue, "KuurakZazzuh", blue);
        let s = feed_frames(
            "HotGerere",
            vec![
                (18_369, vec![neon(0.033)]),
                (19_390, vec![moog(0.033), neon(0.067)]),
                (20_398, vec![moog(0.032), neon(0.067)]),
                (21_405, vec![moog(0.032), neon(0.067)]),
                (22_434, vec![down(0.032), moog(0.067), neon(0.102)]),
                (23_441, vec![down(0.032), moog(0.067), neon(0.102)]),
                (24_449, vec![down(0.032), moog(0.067), neon(0.102)]),
                (25_457, vec![down(0.032), moog(0.067), neon(0.102)]),
                (26_471, vec![down(0.032), moog(0.067)]),
                (27_479, vec![down(0.067)]),
                (28_500, vec![down(0.051)]),
                (29_508, vec![kf_row(0.032, "HotGerere", blue, "KuurakZazzuh", blue), down(0.072)]),
                (30_522, vec![kf_row(0.033, "HotGerere", blue, "KuurakZazzuh", blue)]),
                (31_523, vec![kf_row(0.033, "HotGerere", blue, "KuurakZazzuh", blue)]),
                (37_000, vec![]),
                (43_000, vec![]),
            ],
        );
        let revive = s.iter().find_map(|x| match x { Signal::Kill { t, killer, victim, .. } if killer == "HotGerere" && victim == "KuurakZazzuh" => Some(*t), _ => None });
        assert!(revive.is_some_and(|t| t >= 28_500), "{s:?}");
    }

    /// Monaco 2026-12-04 18:54, R1 8:12-8:19 (the real reads): "> XuumXihduc"
    /// (your kill, the killer not read yet) on top, then caught sliding down
    /// as "HotGerere > nder", the front of the name cut off. One kill: "hduc"
    /// is in "Xuumxihduc", no other name (it was two, 2026-12-08).
    #[test]
    fn a_name_cut_short_while_sliding_is_the_same_row() {
        let (blue, red) = ([3, 124, 173], [218, 57, 156]);
        let femboy = |cy: f32, v: &str| kf_row(cy, "vnacarnawakgofur", red, v, blue);
        let feet = |cy: f32, k: &str, v: &str| kf_row(cy, k, blue, v, red);
        let s = feed_frames(
            "HotGerere",
            vec![
                (74_469, vec![femboy(0.032, "DolrcnaOhYcuulz")]),
                (75_470, vec![femboy(0.032, "DoprcihOeYcuuiz")]),
                (76_498, vec![feet(0.031, "", "XuumXihduc"), femboy(0.067, "Dolrcih cuulz")]),
                (77_520, vec![feet(0.031, "", "Xuumrhduc"), femboy(0.067, "DolrcihOhcuug")]),
                (78_541, vec![feet(0.031, "", "JXuumXihduc"), femboy(0.067, "Ycuulz")]),
                (79_556, vec![feet(0.047, "HotGerere", "hduc"), femboy(0.081, "DolrcihOhYcuulz")]),
                (80_570, vec![kf_row(0.032, "", red, "KuurakZazzuh", blue), femboy(0.101, "DolrcihOhYcuulz")]),
                (81_571, vec![kf_row(0.032, "Roo_Zrompx", red, "KuurakZazzuh", blue), feet(0.067, "HotGerere", "Xuumxihduc")]),
                (82_579, vec![kf_row(0.032, "Roo_Zrompx", red, "KuurakZazzuh", blue), feet(0.067, "Hot6erere", "Xuumxihdum")]),
                (83_579, vec![kf_row(0.033, "Roo_Zrompv", red, "KuurakZazzuh", blue), feet(0.102, "HotGerere", "Xuumxihduc")]),
                (89_000, vec![]),
                (95_000, vec![]),
            ],
        );
        let mine = s.iter().filter(|x| matches!(x, Signal::Kill { killer, victim, .. } if killer.starts_with("Hot") && victim.to_lowercase().contains("hduc"))).count();
        assert_eq!(mine, 1, "{s:?}");
    }

    /// Seoul 2026-12-04 20:32, R1 5:18-5:25 (the real reads): "KuurakZazzuh >
    /// WECXYC" on top, then "Juzr.LE > KuurakZazzuh" comes in over it and it
    /// reads "> WECXYC" one place down, its killer not read. The same row: a
    /// name not read says nothing against the move (it was two kills,
    /// 2026-12-08).
    #[test]
    fn a_row_pushed_down_with_its_killer_not_read_is_followed() {
        let (blue, pink, orange) = ([3, 124, 173], [213, 45, 153], [215, 110, 9]);
        let xany = |cy: f32, k: &str| kf_row(cy, k, blue, "WECXYC", pink);
        let west = |cy: f32| kf_row(cy, "Juzr.LE", pink, "KuurakZazzuh", blue);
        let s = feed_frames(
            "HotGerere",
            vec![
                (24_428, vec![xany(0.033, "KuurakZazzuh")]),
                (25_449, vec![xany(0.033, "KuurakZazzuh")]),
                (26_464, vec![west(0.033), xany(0.066, "")]),
                (27_478, vec![kf_row(0.056, "Juzr.LE", pink, "KuurakZazzuh", blue), xany(0.091, "KuurakZazzuh")]),
                (28_479, vec![kf_row(0.031, "The Socialites", orange, "The Powerhouses", pink), kf_row(0.067, "HotGerere", blue, "Juzr.LE", pink), west(0.102), xany(0.136, "KuurakZazzuh")]),
                (29_480, vec![kf_row(0.031, "The Socialites", orange, "The Powerhouses", pink), kf_row(0.067, "HotGerere", blue, "Juzr.LE", pink), west(0.102), xany(0.136, "KuurakZazzuh")]),
                (35_000, vec![]),
                (41_000, vec![]),
            ],
        );
        let n = s.iter().filter(|x| matches!(x, Signal::Kill { victim, .. } if victim == "WECXYC")).count();
        assert_eq!(n, 1, "{s:?}");
    }

    /// Las Vegas 2026-12-05 13:50, R2 1:14-1:22 (the real reads): "Vogtii >
    /// GilgoZxussirz" on top, then read once one place down, alone and
    /// garbled ("9Vogtl > GicgoZxusTlrz", its colours read wrong), the new
    /// row over it not read yet;
    /// then "Bim Bcevvlab > HotGerere" on top and Vogtii's row under it. One
    /// kill (it was two, 2026-12-08).
    #[test]
    fn a_row_read_alone_one_place_down_before_the_new_row_shows_is_followed() {
        let (blue, purple) = ([4, 124, 170], [125, 57, 201]);
        let yoshi = |cy: f32, k: &str, v: &str| kf_row(cy, k, purple, v, blue);
        let snuff = |cy: f32| kf_row(cy, "Bim Bcevvlab", purple, "HotGerere", blue);
        let s = feed_frames(
            "HotGerere",
            vec![
                (15_530, vec![yoshi(0.039, "Vogtii", "GilgoZxussirz")]),
                (16_537, vec![yoshi(0.033, "Vogtii", "GilgoZxusslrz")]),
                (17_559, vec![kf_row_clear(0.066, "9Vogtl", [152, 90, 7], 180.0, "GicgoZxusTlrz", [49, 117, 120], 180.0)]),
                (18_580, vec![snuff(0.035), yoshi(0.067, "Vogtii", "GilgoZxussirz")]),
                (19_588, vec![snuff(0.032), yoshi(0.067, "Vogtii", "GilgoZxussirz")]),
                (25_000, vec![]),
                (31_000, vec![]),
            ],
        );
        let n = s.iter().filter(|x| matches!(x, Signal::Kill { victim, .. } if victim.contains("Zxus"))).count();
        assert_eq!(n, 1, "{s:?}");
    }

    /// Galaxy Estates 2026-12-05 19:09, R2 7:18-7:35 (the real reads): you die
    /// to "Nptudom39" (orange), then Dolrcih revives you ("DolrcihOhYcuulz +
    /// HotGerere", blue) in the same place. Nptudom's kill stays a kill: a
    /// blue Dolrcih read names the row only if most of its reads do (the
    /// kill was lost into the revive, 2026-12-09).
    #[test]
    fn a_revive_in_the_place_of_your_death_row_keeps_the_kill() {
        let (blue, orange) = ([4, 124, 170], [215, 110, 9]);
        let k = |cy: f32, killer: &str, v: &str| kf_row_clear(cy, killer, orange, 180.0, v, blue, 180.0);
        let d = |cy: f32, killer: &str, v: &str| kf_row_clear(cy, killer, blue, 180.0, v, blue, 180.0);
        let s = feed_frames(
            "HotGerere",
            vec![
                (39_934, vec![k(0.032, "Nptudom39", "IJN€XP HotGerere")]),
                (40_949, vec![k(0.032, "Nptudom39", "HotGerere")]),
                (41_963, vec![k(0.032, "Nptudom39", "HotGerere")]),
                (42_971, vec![k(0.032, "Nptudom39", "HotGerere")]),
                (43_971, vec![kf_row_clear(0.028, "Npp*dom39", orange, 136.8, "HotGsare", blue, 132.8)]),
                (45_000, vec![k(0.032, "Nptudom39", "HotGerere")]),
                (46_007, vec![kf_row_clear(0.038, "Nptudom39", orange, 112.5, "HotGerere", blue, 114.8)]),
                (47_015, vec![]),
                (48_020, vec![]),
                (49_023, vec![kf_row_clear(0.033, "", blue, 0.0, "HotGerere", blue, 186.9)]),
                (50_031, vec![kf_row_clear(0.033, "DolrcihOhYcuulz", blue, 100.7, "Hot6erere", blue, 104.6)]),
                (51_038, vec![kf_row_clear(0.033, "DolrcihOhYcuulz", blue, 100.8, "HotGerere", blue, 110.6)]),
                (52_046, vec![d(0.032, "DolrcihOhYcuuiz", "HotGerere")]),
                (53_068, vec![d(0.032, "Dolrcih0hYcuulz", "HotGerere")]),
                (54_082, vec![d(0.032, "DolrcihOhYcuulz", "HotGerere")]),
                (55_090, vec![d(0.101, "sap) Dolrcih0hYcuulz", "Hot6erere")]),
                (61_000, vec![]),
                (67_000, vec![]),
            ],
        );
        assert!(s.iter().any(|x| matches!(x, Signal::Kill { killer, victim, .. } if killer.starts_with("Nptu") && victim == "HotGerere")), "{s:?}");
    }

    /// Skyway Stadium 2026-12-04 20:57, R1 5:15-5:21 (the real reads): "KuurakZazzuh
    /// > Solet" on top, then two places down with the two rows over it not
    /// read, then "> Solet" there with its killer not read. One kill: the
    /// name not read says nothing against it (it was two, 2026-12-09).
    #[test]
    fn a_row_read_lower_with_its_killer_blank_is_found_by_name() {
        let (blue, purple, orange) = ([3, 124, 173], [124, 62, 217], [215, 110, 9]);
        let z = |cy: f32, k: &str, v: &str| kf_row(cy, k, blue, v, purple);
        let notes = |cy: f32, v: &str| kf_row(cy, "", blue, v, orange);
        let kuurak = |cy: f32| kf_row(cy, "", purple, "KuurakZazzuh", blue);
        let s = feed_frames(
            "HotGerere",
            vec![
                (48_368, vec![z(0.032, "KuurakZazzuh", "Solet"), kf_row(0.067, "KupopuYA", purple, "DolrcihOhYcuulz", blue)]),
                (49_389, vec![z(0.102, "pcakZazzuh", "Solet")]),
                (50_397, vec![notes(0.033, "The High Notes")]),
                (51_398, vec![notes(0.033, "The High Notes"), kuurak(0.067), z(0.100, "", "Solet")]),
                (52_405, vec![notes(0.031, "The High Notes"), kuurak(0.067), z(0.102, "KuurakZazzuh", "Solet")]),
                (53_406, vec![notes(0.037, "thc High Noh"), z(0.101, "KuurakZazzuh", "Sozetl")]),
                (54_420, vec![notes(0.032, "High Notes")]),
                (55_428, vec![notes(0.031, "The High Notes")]),
                (61_000, vec![]),
                (67_000, vec![]),
            ],
        );
        let n = s.iter().filter(|x| matches!(x, Signal::Kill { victim, .. } if victim.starts_with("So"))).count();
        assert_eq!(n, 1, "{s:?}");
    }

    /// Nozomi Citadel 2026-12-05 13:22, R1 2:08-2:20 (the real reads): you
    /// revive Kuurak ("HotGerere + KuurakZazzuh"); then three rows come at
    /// once and push everything three places down, one of them "> KuurakZazzuh"
    /// (he eliminates himself). That's a row of its own: the revive row moved
    /// down with the rest (it was taken for it, 2026-12-09).
    #[test]
    fn a_self_elimination_is_not_the_revive_row_pushed_past_it() {
        let (blue, orange) = ([4, 125, 172], [216, 112, 14]);
        let kv = |cy: f32, v: &str| kf_row(cy, "TirupikJolpezu", orange, v, blue);
        let rev = |cy: f32| kf_row(cy, "HotGerere", blue, "KuurakZazzuh", blue);
        let after = |k: &str| vec![kf_row(0.033, "", blue, "The Big Splash", orange), kf_row(0.067, "", blue, "KuurakZazzuh", blue), kf_row(0.102, k, blue, "Huryenur", orange), kv(0.136, "GilgoZxussirz")];
        let s = feed_frames(
            "HotGerere",
            vec![
                (68_654, vec![kv(0.033, "HotGerere"), rev(0.067), kf_row(0.102, "HotGerere", blue, "GqeikaLoontu", orange)]),
                (69_495, vec![kv(0.033, "HotGerere"), rev(0.067)]),
                (70_496, vec![kv(0.033, "HotGerere"), rev(0.067)]),
                (71_497, vec![kf_row(0.039, "", orange, "Hot6erere", blue)]),
                (72_511, vec![kv(0.033, "GilgoZxussirz")]),
                (73_533, vec![kv(0.033, "GilgoZxusslrz")]),
                (74_547, after("KuurakZazzuh")),
                (75_576, after("Kuurak2azzuh")),
                (76_576, after("")),
                (77_577, after("KuurakZazzuh")),
                (83_000, vec![]),
                (89_000, vec![]),
            ],
        );
        let n = s.iter().filter(|x| matches!(x, Signal::Kill { victim, .. } if victim == "KuurakZazzuh")).count();
        assert_eq!(n, 2, "{s:?}");
    }

    /// The feed's reads of real pictures, one a line: the time, then each word as
    /// text@x,y,width,height,red:green:blue,clearness (no colour: not measured).
    fn real_frames(table: &str) -> Vec<(i64, Vec<OcrLine>)> {
        let word = |w: &str| {
            let (text, at) = w.rsplit_once('@').unwrap();
            let p: Vec<&str> = at.split(',').collect();
            let f = |i: usize| p[i].parse::<f32>().unwrap();
            let rgb: Vec<u8> = p[4].split(':').filter_map(|c| c.parse().ok()).collect();
            OcrLine::from_words(vec![OcrWord { letters: None, again: false, icon: None, clear: p[5].parse().ok(), text: text.into(), x: f(0), y: f(1), w: f(2), h: f(3), rgb: rgb.try_into().ok() }])
        };
        table.lines().map(str::trim).filter(|l| !l.is_empty()).map(|l| { let mut ws = l.split(' '); (ws.next().unwrap().parse().unwrap(), ws.map(word).collect()) }).collect()
    }

    /// The kill rows of real pictures, as "killer > victim", in order.
    fn real_kills(table: &str) -> Vec<String> {
        let mut frames = real_frames(table);
        let end = frames.last().unwrap().0;
        frames.extend((1..=12).map(|i| (end + i * 1_000, vec![])));
        feed_frames("HotGerere", frames).iter().filter_map(|s| match s { Signal::Kill { killer, victim, .. } => Some(format!("{killer} > {victim}")), _ => None }).collect()
    }

    /// Skyway Stadium 2026-12-04 20:57, R1 4:29-4:46 (the real reads): the skull row
    /// "> DolrcihOhYcuulz" reads eight times with nobody before it, then leaves,
    /// and "KuurakZazzuh + DolrcihOhYcuulz" comes into its place. A row that
    /// settled on having no killer is a self-elimination, and the revive that
    /// follows a row of its own (it was one row, the revive, 2026-12-21).
    #[test]
    fn a_self_elimination_then_the_revive_in_its_place_are_two_rows() {
        let k = real_kills(
            r#"
            269405 ∅@.854,.0251,.010,.0144,, DolrcihOhYcuulz@.904,.0251,.060,.0144,5:126:171,171
            270434 ATUFK@.881,.0270,.017,.0083,7:121:163,132 DolrcihOhYcuulz@.904,.0251,.060,.0144,6:127:172,158 74m@.948,.1575,.015,.0120,,
            271441 Dolrcih0hYcuulz@.903,.0145,.060,.0176,7:129:173,147
            272463 DolrcihOhYcuulz@.904,.0251,.060,.0144,9:129:173,142
            273463 DolrcihOhYcuulz@.905,.0297,.060,.0153,9:130:173,141
            274464 ATUFK@.881,.0270,.017,.0083,7:121:163,136 Dolrcih0hYcuulz@.904,.0251,.060,.0144,6:127:171,163
            275485 DolrcihOhYcuulz@.904,.0251,.060,.0148,12:130:174,129
            276507 ATUFK@.881,.0279,.017,.0088,19:125:163,113 DolrcihOhYcuulz@.904,.0256,.060,.0153,14:130:173,123
            277515
            278536 KuurakZazzuh@.787,.0251,.052,.0144,12:129:171,145 DolrcihOhYcuulz@.904,.0251,.060,.0144,11:129:171,148
            279551 KuurakZazzuh@.787,.0251,.052,.0144,6:126:170,154 ATUFK@.881,.0270,.017,.0083,7:120:162,137 Dolrcih0hYcuulz@.904,.0251,.060,.0144,5:127:171,163
            280572 KuurakZazzuh@.787,.0251,.052,.0144,9:129:173,135 ATUFK@.881,.0270,.017,.0088,9:122:164,130 DolrcihOhYcuuiz@.904,.0251,.060,.0144,7:128:173,149
            281587 KuurakZazzuh@.787,.0251,.052,.0144,8:128:172,142 ATUFK@.881,.0270,.017,.0088,10:123:163,131 DolrcihOhYcuulz@.904,.0251,.060,.0144,7:128:172,150
            282594 KuurakZazzuh@.787,.0251,.052,.0144,6:126:170,162 Dolrcih0hYcuuiz@.904,.0251,.060,.0144,5:126:171,170
            283616 KuurakZazzuh@.787,.0251,.052,.0144,8:128:172,137 DolrcihOhYcuuiz@.904,.0251,.060,.0144,7:127:172,150
            284623 KuurakZazzuh@.787,.0251,.052,.0144,10:129:173,131 DolrcihOhYcuuiz@.904,.0251,.060,.0144,8:129:174,142
            285645 turak&zzup@.787,.0246,.053,.0153,22:142:191,118 Dolrcih0hYcuulz@.904,.0251,.060,.0144,4:125:172,152
            286673
            "#,
        );
        assert_eq!(k.len(), 2, "{k:?}");
        assert!(k[0].starts_with(" > ") && k[1].starts_with("KuurakZazzuh > "), "{k:?}");
    }

    /// Seoul 2026-12-04 20:32, R1 9:48-10:09 (the real reads): the same, eight
    /// seconds apart, the revive one place down under a new row and its reviver
    /// read badly over a bright wall.
    #[test]
    fn a_self_elimination_then_a_badly_read_revive_are_two_rows() {
        let k = real_kills(
            r#"
            587550 KuurakZazzuh@.912,.0251,.052,.0144,32:151:194,181
            588571 KuurakZazzuh@.912,.0251,.052,.0144,30:148:190,171
            589579 ∅@.862,.0251,.010,.0144,, KuurakZazzup@.912,.0251,.052,.0144,26:143:186,143
            590579 KuurakZazzup@.912,.0251,.052,.0144,28:145:188,154
            591601 KuurakZazzuh@.912,.0251,.052,.0144,31:149:191,171
            592629 KuurakZazzuh@.912,.0251,.052,.0144,22:137:179,130
            593630 KuurakZazzuh@.913,.0293,.053,.0162,15:133:177,122
            594630
            595631
            596639
            597667
            598668
            599675 DolrcphOhYcuulZ@.787,.0242,.060,.0148,82:131:170,145
            600683 (@.887,.0237,.001,.0148,55:125:164,140 t'JNf@.889,.0260,.009,.0097,47:128:173,139 DolrcihOcYcuulz@.787,.0251,.060,.0144,42:128:171,148
            601691 twazoytipu@.816,.0251,.046,.0148,223:63:166,115 D*A'OhKpuulz@.787,.0594,.060,.0153,22:140:186,125 HotGerere@.927,.0251,.037,.0148,19:136:182,118 KuurakZazzup@.912,.0594,.053,.0153,17:135:182,116
            602691 twazoytipu@.816,.0251,.046,.0144,221:62:165,116 HotGerere@.927,.0246,.037,.0153,17:134:180,113 ?@.761,.0594,.086,.0153,25:140:185,118 Kuurak2azzuh@.912,.0594,.053,.0153,11:132:178,114
            603692 twazoytipu@.816,.0251,.046,.0144,222:63:166,116 DoypcOh%eels@.787,.0594,.060,.0153,21:139:185,121 XOtGerere@.927,.0251,.037,.0144,3:126:175,159 KuurakZazzuh@.911,.0594,.053,.0148,1:128:176,153
            604699 twazojtipu@.816,.0251,.046,.0148,215:56:160,143 HotGerere@.927,.0251,.037,.0153,0:129:179,155 DdRc&Ycuupz@.762,.0589,.085,.0157,23:141:186,109 KuurakZazzuh@.912,.0589,.052,.0157,0:129:180,152
            605707 Jtwazoytipu@.816,.0251,.046,.0148,215:55:159,162 D#ihOhYcuuiz@.787,.0594,.060,.0153,12:132:178,111 HotGerere@.927,.0246,.037,.0157,0:128:178,145 KuurakZazzuh@.912,.0589,.053,.0167,0:127:177,159
            606722 twazoytipu@.816,.0251,.046,.0148,215:55:160,136 HotGerere@.927,.0246,.037,.0148,10:127:176,130 KuuhroZazzuh@.912,.0594,.053,.0148,11:128:178,128
            607729 Jtwazojtipu@.816,.0251,.046,.0144,210:42:148,221 HotGerere@.928,.0256,.037,.0139,4:124:172,187
            608751 Jtwazojtipu@.816,.0251,.046,.0144,210:43:148,217 HotGerere@.928,.0256,.037,.0139,4:125:172,180
            "#,
        );
        assert_eq!(k.iter().filter(|x| x.contains("> Kuurak")).count(), 2, "{k:?}");
        assert!(k[0].starts_with(" > "), "{k:?}");
    }

    /// Skyway Stadium 2026-12-05 17:29, R2 8:43-9:12 (the real pictures, read by
    /// a reader tried that day): "SIZZAN_SOOC > KuurakZazzuh" reads "SIZZAN SOOC"
    /// (the front taken for a club tag), then "SIZZAN" alone. The halves of one
    /// name are one player: one kill.
    #[test]
    fn the_halves_of_a_name_are_one_player() {
        let k = real_kills(
            r#"
            523478 SIZZAN@.8138,.0251,.0253,.0116,134:72:219,110 HotGerere@.9270,.0246,.0375,.0157,14:131:178,111
            524507 HotGerere@.9270,.0246,.0375,.0153,14:131:174,119
            525514 ZZAN@.8208,.0251,.0180,.0116,143:79:227,103 SOOC@.8440,.0251,.0182,.0116,136:72:216,117 HotGerere@.9270,.0246,.0378,.0148,13:129:177,107
            526522 l¯OQYBQi@.7856,.0233,.0240,.0157,140:88:220,101 SIZZAN@.8135,.0251,.0255,.0116,136:75:224,106 _@.8395,.0371,.0034,.0023,123:77:200,133 SOO@.8440,.0251,.0141,.0116,141:76:219,109 r@.8591,.0251,.0034,.0106,140:73:221,111 HotGerere@.9270,.0246,.0378,.0153,12:130:176,114
            527522 SIZZAN@.8138,.0251,.0253,.0116,136:75:225,105 HotGerere@.9270,.0251,.0375,.0153,15:132:177,116
            528544 KuurakZazzuh@.7755,.0251,.0521,.0144,3:125:173,157 SIZZAN_SOOC@.8135,.0598,.0490,.0144,123:60:211,183 KKYTn@.8908,.0251,.0219,.0116,217:44:155,214 VukrpMZuta@.9177,.0251,.0466,.0116,212:45:154,211 HotGerere@.9276,.0603,.0367,.0139,3:125:175,168
            529552 KuurakZazzuh@.7755,.0251,.0521,.0144,5:125:172,154 SIZZAN_SOOC@.8135,.0594,.0490,.0148,125:60:211,176 KKYTn@.8908,.0251,.0221,.0116,218:45:153,193 VukrpMZuta@.9177,.0251,.0466,.0120,213:46:152,194 HotGerere@.9276,.0598,.0367,.0144,5:127:173,154
            530552 KuurakZazzuh@.7755,.0251,.0521,.0148,11:127:170,129 liæiil@.7854,.0575,.0242,.0167,131:69:197,126 SIZZAN@.8135,.0594,.0255,.0125,131:64:210,149 _S00C@.8411,.0594,.0214,.0148,130:63:209,155 KKYTn_VuapMZuta@.8908,.0246,.0734,.0153,216:60:139,182 Y@.9276,.0603,.0029,.0037,21:139:153,159 Wroru@.9315,.0603,.0328,.0190,73:170:142,137
            531567 KuurakZazzuh@.7755,.0251,.0518,.0144,19:131:189,129 r@.8908,.0251,.0036,.0111,218:54:163,142 KYTn@.8953,.0251,.0172,.0120,219:51:159,140 MentrMSøpu@.9137,.0251,.0503,.0148,200:53:164,135
            532588 Kuurak4azzuh@.7752,.0251,.0523,.0144,10:125:175,123 KKYTn„@.8908,.0246,.0247,.0148,206:48:154,142
            533596 (Jiiii"@.7499,.0233,.0206,.0157,27:131:187,124 KuurakZazzuh@.7755,.0251,.0518,.0148,22:135:192,131 KKYTn_VukrpMZuta@.8908,.0246,.0734,.0153,212:47:154,164
            534603 KuurakZazzuh@.7755,.0251,.0518,.0148,16:129:183,126 KKYTn_VukrpMZuta@.8908,.0246,.0734,.0153,205:49:154,144
            535618 KuurakZazzuh@.7757,.0251,.0521,.0148,11:125:174,123 'KYTn„VukrpMZuta@.8908,.0246,.0734,.0162,209:49:154,161
            536619
            537647
            538648
            539669 coop@.8285,.0191,.0188,.0222,129:67:217,143 KuucabZatzuh@.8863,.0191,.0776,.0222,15:131:178,106
            540670 SIZZAN@.7981,.0251,.0255,.0116,138:73:216,118 SOOC@.8289,.0251,.0182,.0116,140:82:233,102 tur*azzuh@.9119,.0246,.0529,.0157,23:142:192,107
            541691 SIZZAN@.7984,.0251,.0253,.0116,122:59:208,203 SOOC@.8289,.0251,.0182,.0116,124:61:210,210 KuurakZazzuh@.9122,.0251,.0518,.0144,3:125:172,184
            542692 SIZZAN@.7984,.0251,.0253,.0116,126:61:209,183 SOOC@.8289,.0251,.0182,.0116,127:63:211,190 KuurakZazzuh@.9122,.0251,.0518,.0144,4:126:173,167
            543699 SIZZAN@.7986,.0251,.0250,.0111,145:85:233,114 KuurakZazzuh@.9119,.0251,.0523,.0148,28:150:195,162
            544714 SIZZAN_SOOC@.7981,.0251,.0490,.0144,134:73:217,115 KuurakZazzuh@.9119,.0251,.0523,.0148,10:131:175,124
            545729 SIZZAN_SOOC@.7984,.0251,.0487,.0139,135:74:218,122 KuurakZazzuh@.9119,.0251,.0523,.0148,10:130:175,122
            546736 SIZZAN_SOOC@.7981,.0251,.0490,.0139,136:75:220,114 KuurakZazzuh@.9119,.0251,.0523,.0148,12:132:177,119
            547737
            548758
            549780
            550780
            551802
            "#,
        );
        assert_eq!(k.iter().filter(|x| x.contains("> Kuurak")).count(), 1, "{k:?}");
    }

    /// Monaco 2026-12-04 18:54, R2 6:10-6:23 (the real reads): "The Ultra-Rares >
    /// The Mighty" fades out over a bright wall and its killer's side reads "The"
    /// and "Rares". It is that line still, no second wipe.
    #[test]
    fn a_fading_line_whose_killer_reads_as_two_names_is_that_line() {
        let k = real_kills(
            r#"
            370571
            371578 OalrhihMhYcuuiz@.9044,.0251,.0596,.0139,87:153:122,117
            372600 The@.8304,.0251,.0122,.0120,217:49:148,200 Ultra@.8450,.0251,.0167,.0116,218:48:151,220 Sutulonim@.8078,.0941,.0318,.0120,213:46:148,205 -Rares@.8624,.0251,.0227,.0116,214:44:150,225 m@.9096,.0228,.0104,.0162,0:152:215,224 The@.9270,.0251,.0117,.0111,6:125:172,179 Mighty@.9414,.0251,.0229,.0148,3:127:173,181 IQ@.8542,.0603,.0062,.0139,215:47:152,222 HotGerere@.9273,.0603,.0370,.0139,5:126:170,179 DolrcihOhYcuulz@.9044,.0946,.0596,.0144,4:125:171,177
            373601 The@.8304,.0251,.0122,.0116,216:47:151,216 Ultra@.8450,.0251,.0167,.0116,218:48:152,219 Sutulonim@.8078,.0941,.0318,.0120,211:44:148,210 -Rares@.8624,.0251,.0227,.0116,215:45:149,223 m@.9096,.0228,.0104,.0157,0:153:214,239 The@.9270,.0256,.0117,.0106,5:124:172,193 Mighty@.9414,.0251,.0229,.0148,3:126:171,192 IQ@.8542,.0603,.0062,.0134,216:47:150,224 HotGerere@.9273,.0603,.0370,.0134,5:125:169,191 DolrcihOhYcuulz@.9044,.0946,.0596,.0144,4:124:171,192
            374622 The@.8304,.0251,.0122,.0116,216:48:150,215 Ultra@.8450,.0251,.0167,.0116,218:48:152,218 Sutulonim@.8078,.0941,.0315,.0120,211:45:147,209 -Rares@.8624,.0251,.0227,.0116,215:44:148,223 m@.9096,.0228,.0104,.0157,0:152:214,239 The@.9270,.0256,.0117,.0106,5:124:172,192 Mighty@.9414,.0251,.0229,.0148,3:126:171,192 IQ@.8542,.0603,.0062,.0134,216:47:151,225 HotGerere@.9273,.0603,.0370,.0134,5:125:170,191 Dolrcih()hYcuulz@.9044,.0946,.0596,.0144,4:124:170,192
            375623 The@.8307,.0251,.0120,.0116,214:47:151,222 Ultra@.8450,.0251,.0167,.0120,217:47:151,219 Sutulonim@.8078,.0941,.0318,.0120,213:45:146,206 -Rares@.8624,.0251,.0227,.0116,215:45:149,227 ATUFK@.8809,.0964,.0172,.0083,6:119:160,148 m@.9096,.0228,.0104,.0157,0:152:216,236 The@.9270,.0251,.0117,.0111,6:124:172,190 Mighty@.9414,.0251,.0229,.0148,3:126:172,184 IQ@.8542,.0603,.0062,.0139,216:46:149,228 HotGerere@.9273,.0603,.0370,.0139,6:126:171,179 DolrcihOhYcuupz@.9044,.0946,.0596,.0144,6:125:170,176
            376644 The@.8307,.0251,.0120,.0116,214:46:150,233 Ultra@.8450,.0251,.0167,.0116,219:47:150,225 Sutulonim@.8078,.0941,.0315,.0120,210:44:148,219 -Rares@.8624,.0251,.0227,.0116,215:44:150,237 m@.9096,.0228,.0104,.0157,0:152:216,242 The@.9270,.0256,.0117,.0106,5:123:171,193 Mighty@.9414,.0251,.0229,.0148,3:126:171,190 ?@.8542,.0603,.0062,.0139,215:46:150,239 HotGerere@.9273,.0603,.0370,.0139,5:125:169,188 DolrcihOhYcuupz@.9044,.0946,.0596,.0144,4:125:171,187
            377666 The@.8307,.0251,.0120,.0116,214:48:152,233 Ultra-Rares@.8450,.0251,.0401,.0116,215:45:152,235 Sutulonim@.8078,.0941,.0315,.0120,211:44:148,215 ATUFK@.8809,.0964,.0172,.0083,4:118:162,151 m@.9096,.0228,.0104,.0157,0:152:216,239 The@.9270,.0256,.0117,.0106,4:125:172,195 Mighty@.9414,.0251,.0229,.0148,2:125:174,194 IQ@.8542,.0603,.0062,.0134,214:44:151,236 HotGerere@.9276,.0603,.0367,.0134,3:125:171,184 DolrcihOhYcuulz@.9044,.0946,.0596,.0144,3:125:172,180
            378687 The@.8304,.0238,.0122,.0139,211:55:153,145 the@.9267,.0236,.0120,.0134,12:128:171,127 Mighty@.9413,.0249,.0232,.0157,9:128:171,129 ?@.8527,.0598,.0083,.0144,216:54:150,141 HotGerere@.9271,.0598,.0372,.0144,8:127:171,129
            379702 The@.8304,.0288,.0122,.0130,197:52:138,147 Rares@.8658,.0297,.0193,.0116,191:43:132,158
            380723
            381724
            382731
            "#,
        );
        assert_eq!(k.iter().filter(|x| x.contains("The")).collect::<Vec<_>>(), ["The Ultra-Rares > the Mighty"], "{k:?}");
    }

    /// Las Vegas Stadium 2026-12-05 13:50, R1 4:42-4:55 (the real reads): "KuurakZazzuh
    /// > Fap" before a red wall reads in the wall's red for one picture. Both names
    /// are the row's, "Fap" letter for letter: the colour was misread, one kill (it
    /// was two: only names of four letters or more could say so, 2026-12-21).
    #[test]
    fn a_row_with_a_short_name_read_in_a_walls_colour_is_one_kill() {
        let k = real_kills(
            r#"
            282145
            283173 @@.816,.0233,.008,.0157,100:51:175,178 RUMMX@.829,.0251,.022,.0116,122:58:211,214 GilgoZxussirz@.915,.0251,.049,.0148,4:125:171,170
            284188 @@.816,.0233,.008,.0157,99:50:175,182 RUMMX@.829,.0251,.022,.0116,121:57:212,216 GilgoZxusslrz@.915,.0251,.049,.0148,3:124:170,185
            285202 RUMMX@.829,.0251,.021,.0116,152:75:219,112 GilgoZxusslhZ';2@.915,.0246,.053,.0153,35:128:164,148
            286203 IUYQEJ@.831,.0140,.021,.0106,3:114:165,163 wuurakaaoauh.p@.856,.0140,.056,.0111,43:114:146,131 J@.960,.0140,.002,.0111,127:65:216,185 611cJoZ'i'usiirz•,@.921,.0427,.050,.0176,154:73:61,122 RUMMX@.834,.0459,.022,.0116,127:59:217,224
            287211 KuurakZazzuh@.851,.0598,.052,.0144,2:125:170,179 [j@.816,.0927,.009,.0153,102:51:173,174 RUMMX@.829,.0946,.022,.0116,123:58:213,213 D@.943,.0580,.008,.0157,114:56:188,192 Fap@.955,.0603,.009,.0134,123:58:208,215 GilgoZxussirz@.915,.0946,.049,.0148,3:125:170,177
            288211 E@.813,.0228,.009,.0162,123:66:186,130 RUMMX@.825,.0251,.022,.0116,139:72:219,128 RUMMX@.828,.0946,.022,.0116,136:68:218,163 KuurakZazzuh@.851,.0598,.053,.0139,6:126:170,157 KuurakZazzuh@.912,.0251,.052,.0144,7:126:171,159 let@.955,.0608,.009,.0130,126:65:211,161 GilgoZxussirz@.915,.0941,.049,.0153,11:129:173,148
            289212
            290220 Kuurakbazzuh•@.912,.0256,.056,.0134,86:54:71,125 Kuuhcakbazzuh•s@.851,.0580,.068,.0157,122:26:27,159 @Fap@.943,.0575,.022,.0167,138:21:69,127 :@.882,.0978,.001,.0069,133:8:0,197 ;@.912,.0913,.001,.0093,131:3:0,170 GilgoZxusslrz@.915,.0946,.049,.0148,30:112:150,169
            291220 GUMMX/@.829,.0140,.023,.0171,165:85:172,101 LK.uurakZazzuh@.850,.0534,.057,.0148,165:161:103,94 KuurakZazzuh@.915,.0186,.052,.0139,100:154:154,126
            292242 •RUMMX@.820,.0353,.024,.0111,182:108:191,109 K.uurak2äzziuh@.910,.0321,.052,.0171,91:144:152,105 Fap@.953,.0700,.010,.0134,136:66:210,140 KuurakZazzuh@.849,.0696,.052,.0144,63:149:173,160
            293270 Kuurak2azzmh@.851,.0612,.052,.0134,89:91:112,109 KuuicakZazzuh@.912,.0256,.052,.0134,94:79:95,62 Fap@.955,.0612,.010,.0134,144:46:153,135
            294271 MMX@.827,.0168,.013,.0111,153:57:203,153 KuurakZazzuh@.905,.0168,.052,.0139,19:121:166,179 Ifi$k•••@.712,.1112,.052,.0468,139:45:33,109
            295292
            "#,
        );
        assert_eq!(k.iter().filter(|x| x.contains("> Fap") || x.contains("> lap")).count(), 1, "{k:?}");
        assert_eq!(k.len(), 3, "{k:?}");
    }

    /// Las Vegas Stadium 2026-12-05 13:50, R2 6:34-6:40 (the real reads): a shaky
    /// feed reads "HotGerere > Bim_Bcevvlab" as "Totuerere > uff/es" every other
    /// picture. One line, in one place and as wide each time: one kill.
    #[test]
    fn a_garbled_read_in_a_lines_place_is_that_line() {
        let k = real_kills(
            r#"
            393685 uff/es@.944,.0230,.020,.0181,127:59:206,159
            394706 HotGerere@.822,.0256,.037,.0139,4:125:173,163 Bim@.922,.0251,.009,.0116,123:59:209,192 Bcevvlab@.936,.0246,.029,.0120,125:61:210,171
            395714 HotGerere@.822,.0251,.037,.0144,7:126:176,136 Bim@.922,.0251,.009,.0116,123:62:210,142 Bcevvlab@.936,.0246,.029,.0125,131:68:214,142
            396714 /@.822,.0250,.003,.0106,26:130:179,152 ope@.826,.0252,.013,.0139,8:125:175,142 erere@.840,.0233,.019,.0185,8:125:175,148 Off/ef@.945,.0227,.019,.0190,123:61:209,170
            397736 Totuerere@.823,.0154,.035,.0306,7:125:175,139 uff/es@.945,.0230,.020,.0185,126:60:210,179
            398743 HotGerere@.822,.0251,.037,.0148,6:126:176,132 Bim_Bcevvlab@.922,.0246,.042,.0148,127:59:208,177
            399765 Bcevvlab@.936,.0183,.028,.0259,150:36:114,127
            400786 HotGerere@.822,.0284,.037,.0139,7:118:161,138 Bim@.922,.0279,.009,.0116,114:58:192,163 Bcevvlab@.936,.0279,.029,.0120,116:56:193,165
            401808
            "#,
        );
        assert_eq!(k.len(), 1, "{k:?}");
        assert!(k[0].starts_with("HotGerere > ") && k[0].ends_with("Bcevvlab"), "{k:?}");
    }

    /// Monaco 2026-12-05 18:26, R2 6:52-7:13 (the real reads): "egeQ >
    /// DolrcihOhYcuulz" comes in with the team line "The High Notes > The Jet
    /// Setters" in the places other lines had, half read at first ("eGeQ > Wh"),
    /// once without its killer. One kill, by egeQ: no self-elimination.
    #[test]
    fn a_line_half_read_at_first_keeps_its_killer() {
        let k = real_kills(
            r#"
            411689
            412704
            413718
            414726
            415740 egeQ@.830,.0251,.017,.0144,122:59:208,180 KuurakZazzuh@.819,.0594,.052,.0153,6:127:175,140 KuurakZazzuh@.912,.0251,.052,.0144,4:126:174,162 VXUKZAPT054@.915,.0598,.050,.0139,125:60:213,195
            416748 egeQ@.831,.0251,.017,.0148,127:62:208,165 KuurakZazzuh@.819,.0598,.052,.0148,7:127:172,143 KuurakZazzuh@.912,.0251,.052,.0144,6:127:175,149 VXUKZAPT054@.915,.0598,.050,.0139,127:62:214,171
            417756 egeQ@.831,.0251,.016,.0144,120:57:208,191 KuurakZazzuh@.819,.0598,.052,.0144,4:125:172,158 KuurakZazzuh@.912,.0251,.052,.0144,3:124:173,170 VXUKZAPT054@.915,.0598,.050,.0139,124:60:214,190
            418756 egeQ@.831,.0251,.016,.0139,157:86:234,129 KuurakZazzuh@.819,.0594,.053,.0148,28:140:187,145 KuurakZazzuh@.912,.0251,.052,.0144,22:136:183,142 VXUKZAPT054@.915,.0598,.050,.0134,152:81:231,101
            419778 egeQ@.831,.0251,.016,.0144,122:57:204,218 KuurakZazzuh@.819,.0598,.052,.0144,3:123:168,188 KuurakZazzuh@.912,.0251,.052,.0144,3:124:171,194 VXUKZAPT054@.915,.0598,.049,.0139,125:58:210,221
            420778 fai@.854,.0251,.009,.0116,118:59:214,175 egeQ@.831,.0598,.017,.0139,119:60:212,177 be@.953,.0598,.008,.0116,2:127:177,139 ,rUKZAPT05B@.919,.0946,.045,.0134,121:64:217,155
            421786 u@.888,.0612,.004,.0097,39:180:222,104 Pe@.819,.0946,.008,.0116,3:127:179,109 er@.865,.0973,.007,.0088,3:125:171,137 op@.931,.0284,.008,.0116,5:128:179,107 ana@.953,.0279,.011,.0088,12:131:175,116 KuurakZazzuh@.912,.0598,.052,.0144,6:127:172,136 VXUKZAPT054@.915,.0946,.050,.0134,127:63:213,163
            422814 fal@.854,.0251,.008,.0111,147:88:241,142 eGeQ@.831,.0603,.016,.0139,145:87:237,94 KuurakZazzuh@.819,.1034,.052,.0139,4:99:142,105 HotGerere@.927,.0251,.037,.0144,3:125:175,163 KuurakZazzuh@.912,.0598,.052,.0144,2:126:174,168 VXUKZAPT054@.915,.1034,.049,.0130,92:45:161,146
            423836 ta@.854,.0251,.008,.0148,116:67:216,111 HotGerere@.927,.0251,.038,.0148,3:127:180,114
            424857 HotGerer@.927,.0251,.038,.0148,10:131:182,91
            425886 fai@.851,.0321,.008,.0116,123:56:210,217 HotGerere@.924,.0325,.037,.0144,4:124:171,190
            426907 The@.820,.0246,.012,.0125,126:62:215,174 High@.835,.0251,.015,.0148,127:62:216,193 Notes@.852,.0251,.020,.0120,127:58:215,192 eGeQ@.823,.0598,.017,.0144,122:59:210,184 D@.904,.0598,.004,.0116,5:132:180,134 ettc@.943,.0265,.014,.0102,3:126:177,133 n@.935,.0631,.003,.0079,1:128:179,147 Wh@.940,.0598,.010,.0130,3:128:177,132
            427929 i@.925,.0274,.001,.0069,52:148:191,123 fap@.928,.0258,.009,.0130,4:128:172,134 ?@.800,.0594,.039,.0157,129:73:214,130 gcihOhYcuq@.915,.0594,.043,.0157,4:126:175,143 (iiFi@.832,.0916,.018,.0171,104:56:182,105
            428929 High@.835,.0246,.015,.0167,129:67:213,154 Notes@.851,.0242,.020,.0125,129:60:215,186 egeQ@.823,.0598,.016,.0144,120:57:207,211 *@.897,.0214,.008,.0176,0:151:213,225 The@.913,.0251,.011,.0111,2:124:173,182 Fap@.928,.0256,.009,.0130,2:124:174,185 Setters@.939,.0256,.025,.0111,3:125:172,184 Dolrcih0hYcuulz@.904,.0598,.060,.0144,3:124:172,184
            429930 5UPPORT@.766,.1464,.034,.0153,, 2017@.952,.0265,.025,.0218,, '.•OOAM@.948,.0598,.027,.0148,81:109:125,136 OBJECTIVE@.865,.1464,.036,.0153,,
            430945 SUPPORT@.766,.1464,.034,.0153,, 2017@.952,.0265,.025,.0222,, OBJECTIVE@.865,.1464,.036,.0153,,
            431952 SUPPORT@.766,.1464,.034,.0153,, 2017@.952,.0265,.025,.0218,, COO@.948,.0598,.014,.0148,80:109:124,135 AM@.963,.0603,.012,.0139,, OBJECTIVE@.865,.1469,.036,.0148,,
            432967 The@.820,.0251,.012,.0116,127:61:216,207 High@.835,.0251,.015,.0153,126:61:214,195 Notes@.852,.0251,.020,.0125,126:58:215,193 *@.897,.0214,.008,.0181,0:151:213,220 The@.913,.0251,.011,.0116,3:125:173,169 fap@.928,.0256,.009,.0130,2:127:173,173 Setters@.939,.0251,.025,.0116,4:124:173,175 ?@.800,.0598,.039,.0144,122:62:204,151 Doircih0hYcuulz@.904,.0598,.060,.0144,3:125:173,175
            433981 SUPPORT@.766,.1464,.034,.0153,, 2017@.952,.0265,.025,.0222,, OBJECTIVE@.865,.1464,.036,.0153,,
            "#,
        );
        let on: Vec<&String> = k.iter().filter(|x| x.contains("hYcuulz")).collect();
        assert_eq!(on.len(), 1, "{k:?}");
        assert!(on[0].to_uppercase().starts_with("EGEQ > "), "{k:?}");
    }

    /// Nozomi Citadel 2026-12-04 18:31, R1 9:31: "Seke > HotGerere" read in one
    /// picture before it left (the TAB board was over it), Seke's name in ink but
    /// not in letters, its icon a kill's. A kill, by someone not made out; with no
    /// ink before the victim, once is not enough.
    #[test]
    fn a_line_seen_once_with_an_unread_killer_and_an_icon_is_kept() {
        let mut row = kf_row(0.032, "Seke", ORANGE, "HotGerere", BLUE);
        row.words[0].text = UNREAD_KILLER.into();
        row.words[0].icon = Some(crate::feedicon::FeedIcon::Kill);
        let kills = |row: OcrLine| feed_frames("Someone", vec![(1_000, vec![row]), (2_000, vec![]), (12_000, vec![])]).iter().filter(|s| matches!(s, Signal::Kill { .. })).count();
        assert_eq!(kills(row.clone()), 1);
        row.words.remove(0);
        assert_eq!(kills(row), 0);
    }

    /// Monaco 2026-12-05 19:29, R2 11:09-11:15: "Lil_zaurzub > KuurakZazzuh" with
    /// its victim unread in the first two pictures. One row, from the first of
    /// them. Read in none, the victim is someone not known.
    #[test]
    fn a_row_without_its_victim_is_a_row() {
        let whole = kf_row(0.067, "Lil_zaurzub", ORANGE, "KuurakZazzuh", BLUE);
        let mut half = whole.clone();
        half.words.truncate(1);
        let kills = |frames: Vec<(i64, Vec<OcrLine>)>| feed_frames("Someone", frames.into_iter().chain([(20_000, vec![])]).collect()).into_iter().filter_map(|s| if let Signal::Kill { t, killer, victim, .. } = s { Some((t, killer, victim)) } else { None }).collect::<Vec<_>>();
        assert_eq!(kills(vec![(1_000, vec![half.clone()])]), vec![], "a name with no icon is no row");
        half.words[0].icon = Some(crate::feedicon::FeedIcon::Kill);
        assert_eq!(kills(vec![(1_000, vec![half.clone()]), (2_000, vec![half.clone()]), (3_000, vec![whole.clone()]), (4_000, vec![whole])]), vec![(1_000, "Lil_zaurzub".to_string(), "KuurakZazzuh".to_string())]);
        assert_eq!(kills(vec![(1_000, vec![half])]), vec![(1_000, "Lil_zaurzub".to_string(), UNREAD_KILLER.to_string())]);
    }

    /// 2026-12-05 13:36, R1 8:20: your death and the revive after it are first
    /// read in one picture (the death screen was over the feed). The lower row
    /// came first: else no revive lies between this death and the one at 8:24,
    /// and they count as one.
    #[test]
    fn of_two_rows_first_read_together_the_lower_came_first() {
        let rows = vec![kf_row(0.032, "GilgoZxussirz", BLUE, "HotGerere", BLUE), kf_row(0.067, "UyhicitbDufihu", ORANGE, "HotGerere", BLUE)];
        let sigs = feed_frames("HotGerere", vec![(1_000, rows.clone()), (2_000, rows), (12_000, vec![])]);
        let at = |who: &str| sigs.iter().find_map(|s| if let Signal::Kill { t, killer, .. } = s { (killer == who).then_some(*t) } else { None }).unwrap();
        assert!(at("UyhicitbDufihu") < at("GilgoZxussirz"), "{sigs:?}");
    }

    /// Skyway Stadium 2026-12-04 20:57, R1 6:09-6:21 (the real reads): "Ogui >
    /// DolrcihOhYcuulz" was last read two places down when "Ogui > HotGerere" came
    /// in on top. It is no misread of the row that left the top place (that row was
    /// then made anew two places down, and counted twice, 2026-12-21).
    #[test]
    fn a_row_last_read_lower_down_is_not_misread_in_the_top_place() {
        let k = real_kills(
            r#"
            368594 Hot@.851,.0270,.012,.0148,29:140:176,144
            369608 [IN@.805,.0237,.014,.0148,148:95:223,91 Ogh@.825,.0251,.014,.0116,138:74:213,119 DolrchOhcuu@.904,.0251,.054,.0144,34:143:181,133 HotGQrere@.850,.0598,.037,.0148,30:143:182,144
            370637 Ogui@.825,.0251,.014,.0116,122:64:213,150 HotGerere@.850,.0598,.037,.0148,4:127:178,129 19m@.884,.1381,.013,.0111,, DolrcihOhYcuulz@.904,.0251,.060,.0148,4:127:176,139 Solet@.946,.0594,.018,.0125,124:62:217,163
            371644 Ogul@.825,.0251,.014,.0148,155:93:241,164 DolrckhYcuulz@.904,.0251,.060,.0148,16:137:189,91 HotGerea@.850,.0594,.037,.0153,8:132:185,87
            372652 Hoii6erere@.861,.0367,.037,.0162,66:121:157,128
            373666 Ogul@.825,.0946,.014,.0116,142:79:226,97 Púfk@.878,.0918,.020,.0157,61:162:197,150 DolrcihOnKpuu!z@.904,.0941,.060,.0148,21:136:181,130 notGpere@.850,.1288,.037,.0157,18:134:185,116
            374667 Ogui@.848,.0251,.014,.0120,132:67:205,123 Hotzerere@.830,.0594,.038,.0153,19:133:180,121 023@.825,.0946,.014,.0116,136:72:216,124 HotGerere@.927,.0246,.038,.0157,20:134:176,123 KeopuYA@.932,.0594,.031,.0125,131:68:210,120
            375668 Ogui@.848,.0251,.014,.0120,124:64:211,143 HotGerere@.830,.0594,.037,.0153,4:128:179,116 ogui@.825,.0941,.014,.0120,121:65:215,139 HotGerere@.927,.0251,.037,.0144,7:128:177,124 KupopuYA@.932,.0594,.032,.0125,125:66:215,133 DolrcihOhYcuulz@.904,.0936,.060,.0162,11:127:176,110
            376668 Ogul@.848,.0251,.014,.0120,120:62:210,159 HotGerere@.830,.0598,.037,.0148,4:127:178,128 ogui@.825,.0941,.014,.0120,117:65:214,137 HotGerere@.927,.0251,.037,.0144,4:126:178,139 KupopuYA@.932,.0598,.032,.0120,121:62:215,167 DolrcihOhYcuulz@.904,.0941,.060,.0148,3:127:178,143
            377669 Ogui@.848,.0251,.014,.0116,121:64:213,146 HotGerere@.830,.0598,.037,.0148,3:126:178,137 HotGerere@.927,.0251,.037,.0148,4:127:179,128 KupopuYA@.932,.0598,.032,.0120,120:62:215,169
            378690 Ogui@.848,.0251,.014,.0116,120:62:210,157 HotGerere@.830,.0598,.037,.0148,6:127:176,132 HotGerere@.927,.0251,.037,.0144,8:128:175,132 KupopuYA@.932,.0594,.032,.0125,128:65:214,145
            379691 HotGerere@.830,.0594,.038,.0153,16:132:182,117 Ogui@.828,.0246,.034,.0153,143:79:217,89 H"Gerere@.927,.0246,.037,.0153,16:130:181,126 KupopuYA@.932,.0589,.032,.0130,129:64:214,143
            380699 Ogui@.848,.0251,.014,.0116,120:58:207,201 HotGerere@.830,.0598,.037,.0144,3:125:173,167 HotGerere@.927,.0251,.037,.0144,3:125:173,175 KupopuYA@.932,.0598,.032,.0116,122:58:212,205
            "#,
        );
        assert_eq!(k.iter().filter(|x| x.contains("Dolrc")).count(), 1, "{k:?}");
        assert_eq!(k.iter().filter(|x| x.starts_with("O") && x.ends_with("> HotGerere")).count(), 1, "{k:?}");
    }

    /// Galaxy Estates 2026-12-05 12:55, R1 7:17-7:24 (the real reads): "GilgoZxussirz
    /// > MlubbimJuma" read on top, one place down, then not read for six
    /// pictures (busy background) while two rows come over it, then read
    /// again three places down. A row stays up about 8 s: still the same
    /// kill (it was two, 2026-12-09).
    #[test]
    fn a_row_missed_for_six_pictures_while_still_up_is_one_kill() {
        let (blue, orange) = ([5, 122, 168], [216, 107, 8]);
        let gilgo = |cy: f32, k: &str| kf_row(cy, k, blue, "MlubbimJuma", orange);
        let brad = |cy: f32| kf_row(cy, "", orange, "HotGerere", blue);
        let recon = |cy: f32| kf_row(cy, "", orange, "DolrcphOhYcuulz", blue);
        let s = feed_frames(
            "HotGerere",
            vec![
                (77_152, vec![gilgo(0.032, "GilgoZxussirz")]),
                (78_173, vec![gilgo(0.066, "GilgoZxusslrz")]),
                (79_181, vec![brad(0.032)]),
                (80_203, vec![brad(0.027)]),
                (81_217, vec![recon(0.032), brad(0.067)]),
                (82_225, vec![recon(0.032), brad(0.066)]),
                (83_253, vec![recon(0.032), brad(0.067)]),
                (84_275, vec![kf_row(0.033, "CuhokDezzuc", orange, "Dolrcih0hYcuuiz", blue), kf_row(0.067, "SensuqauSned", orange, "HotGerere", blue), gilgo(0.102, "GilgoZxussirz")]),
                (85_289, vec![kf_row(0.033, "CuhokDezuuc", orange, "Dolrcih0hYcuuiz", blue), kf_row(0.067, "SensuxuSned", orange, "HotGerere", blue)]),
                (91_000, vec![]),
                (97_000, vec![]),
            ],
        );
        let n = s.iter().filter(|x| matches!(x, Signal::Kill { victim, .. } if victim == "MlubbimJuma")).count();
        assert_eq!(n, 1, "{s:?}");
    }

    /// Monaco 2026-12-05 18:26, R1 6:37-6:47 (the real reads): "IkkubalekFudi >
    /// KuurakZazzuh" read six times, then once more garbled ("ikkußäfud")
    /// while the stack slid down, and never again. That last read is the
    /// row on its way down, not a new kill (it was two, 2026-12-09).
    #[test]
    fn a_row_read_last_while_sliding_down_is_the_same_kill() {
        let s = feed_frames(
            "HotGerere",
            vec![
                (77_166, vec![kf_row_clear(0.033, "IkkubalekFudi", [217, 106, 5], 164.3, "KuurakZazzuh", [9, 123, 164], 185.1)]),
                (78_180, vec![kf_row_clear(0.067, "IkkubalekFudi", [216, 107, 5], 183.2, "KuurakZazzuh", [5, 125, 168], 188.8)]),
                (79_202, vec![kf_row_clear(0.033, "HotGerere", [9, 126, 165], 171.5, "IkkubalekFudi", [218, 109, 7], 167.9), kf_row_clear(0.067, "Ikkubalekfudi", [218, 109, 6], 157.9, "KuurakZazzuh", [8, 128, 169], 173.5)]),
                (80_202, vec![kf_row_clear(0.033, "HotGerere", [12, 129, 167], 152.3, "Ikkubalekfudi", [217, 111, 9], 150.7), kf_row_clear(0.067, "IkkubalekFudi", [217, 111, 9], 137.3, "KuurakZazzuh", [10, 129, 170], 157.8)]),
                (81_210, vec![kf_row_clear(0.033, "HotGerere", [6, 125, 167], 178.6, "IkkubalekFudi", [215, 109, 8], 196.1), kf_row_clear(0.067, "IkkubalekFudi", [214, 108, 7], 187.2, "KuurakZazzuh", [4, 126, 170], 182.8)]),
                (82_217, vec![kf_row_clear(0.046, "HotGerere", [7, 127, 169], 187.5, "IkkubalekFudi", [217, 106, 6], 185.9), kf_row_clear(0.080, "IkkubalekFudi", [221, 109, 6], 180.5, "Kuurak2azzuh", [7, 125, 169], 187.2)]),
                (83_218, vec![kf_row_clear(0.085, "HotGerere", [35, 134, 180], 156.5, "Odi", [223, 106, 9], 122.1), kf_row_clear(0.120, "ikkußäfud", [230, 119, 29], 102.8, "KuurakZazzuh", [31, 134, 179], 149.6)]),
                (84_246, vec![kf_row_clear(0.019, "ne llers", [3, 128, 173], 187.0, "ne oounmess", [226, 111, 9], 215.8), kf_row_clear(0.052, "Hot? erere", [43, 145, 149], 174.6, "toatey", [217, 111, 13], 213.9), kf_row_clear(0.087, "", [0, 0, 0], 0.0, "KuurakZazzuh", [6, 127, 173], 193.7), kf_row_clear(0.122, "HotGerere", [8, 128, 175], 179.4, "IkkubalekFudi", [219, 111, 10], 213.4)]),
                (85_247, vec![kf_row_clear(0.030, "The Jet Setters", [8, 129, 174], 182.3, "The Boundless", [219, 108, 6], 190.9), kf_row_clear(0.102, "DolrcihOhYcuulz", [7, 124, 168], 174.4, "KuurakK,l", [70, 156, 127], 138.9), kf_row_clear(0.136, "HotGerere", [6, 124, 169], 177.1, "Ikkubalek\"di", [238, 162, 5], 229.3)]),
                (86_255, vec![kf_row_clear(0.031, "The Jet Setters", [8, 129, 174], 179.7, "The Boundless", [219, 108, 6], 184.0), kf_row_clear(0.067, "HotGerere", [7, 125, 169], 177.3, "toatey", [218, 108, 8], 181.2), kf_row_clear(0.102, "AAyFK DolrcihOhYcuulz", [9, 122, 162], 172.0, "Kuurak2azzuh", [15, 128, 170], 157.7), kf_row_clear(0.151, "", [0, 0, 0], 0.0, "IkkubalekFudi", [157, 80, 20], 0.0)]),
                (87_269, vec![kf_row_clear(0.031, "The Jet Setters", [8, 129, 174], 178.7, "The Boundless", [219, 108, 6], 183.6), kf_row_clear(0.067, "HotGerere", [8, 125, 169], 175.5, "toatey", [218, 108, 8], 180.8), kf_row_clear(0.102, "DolrcihOhYcuulz", [8, 125, 168], 169.5, "KuurakZazzuh", [7, 126, 170], 176.1)]),
                (93_000, vec![]),
                (99_000, vec![]),
            ],
        );
        let n = s.iter().filter(|x| matches!(x, Signal::Kill { killer, victim, .. } if victim.contains("uurak") && killer.to_lowercase().starts_with("ikk"))).count();
        assert_eq!(n, 1, "{s:?}");
    }

    /// Skyway Stadium 2026-12-05 17:29, R2 3:06-3:13 (the real reads): your
    /// "HotGerere > Xibekd" on top, read once garbled a little above its place
    /// ("IUYU!J othbererej > naro", the clan tag and a mangled name). No new
    /// row came in: the row on top stayed on top. So that read is the top row
    /// misread, not a new kill (it was two, 2026-12-09).
    #[test]
    fn a_garbled_read_over_a_row_that_never_moved_is_that_row() {
        let s = feed_frames(
            "HotGerere",
            vec![
                (12_282, vec![kf_row_clear(0.032, "HotGerere", [41, 144, 186], 113.3, "Xibekd", [198, 113, 31], 122.4)]),
                (13_290, vec![kf_row_clear(0.032, "HotGerere", [19, 136, 182], 114.4, "Xlbekd", [221, 118, 21], 140.9)]),
                (14_311, vec![kf_row_clear(0.020, "IUYU!J othbererej", [42, 126, 169], 143.6, "naro", [227, 106, 11], 122.0)]),
                (15_312, vec![kf_row_clear(0.032, "HotGpere", [20, 136, 182], 119.7, "Xibekd", [222, 116, 19], 133.3)]),
                (16_312, vec![kf_row_clear(0.032, "HotGerere", [19, 124, 171], 150.6, "Xibekd", [221, 106, 8], 150.1)]),
                (17_334, vec![kf_row_clear(0.036, "HotGerere", [13, 129, 176], 167.4, "Xibekd", [225, 109, 8], 167.5)]),
                (18_334, vec![kf_row_clear(0.032, "HotGerere", [6, 123, 170], 178.4, "Xibekd", [219, 108, 7], 205.1)]),
                (19_335, vec![kf_row_clear(0.032, "HotGerere", [6, 122, 170], 178.5, "Xibekd", [219, 108, 7], 199.5)]),
                (20_336, vec![]),
                (21_343, vec![]),
                (27_000, vec![]),
                (33_000, vec![]),
            ],
        );
        let n = s.iter().filter(|x| matches!(x, Signal::Kill { .. })).count();
        assert_eq!(n, 1, "{s:?}");
    }

    /// Skyway Stadium 2026-12-05 17:29, R2 3:36-3:43 (the real reads): Dolrcih's
    /// death to RRZNiBRVii on top for seven pictures, the killer read only at
    /// first ("RR*BRVA"), then not at all, then again ("RRZNIBRVA > D*cOhcuug").
    /// The row's last few reads named no killer; the reads that did tell it's
    /// that row misread, not a new kill (it was two, 2026-12-09).
    #[test]
    fn a_misread_in_place_is_checked_against_reads_with_names() {
        let s = feed_frames(
            "HotGerere",
            vec![
                (42_593, vec![kf_row_clear(0.032, "RR*BRVA", [225, 121, 25], 132.2, "Dolrci'Oh%uuIz", [25, 138, 184], 131.2)]),
                (43_614, vec![kf_row_clear(0.032, "RR*BRVi1", [225, 122, 25], 137.6, "DolrcihOhcuulz", [23, 138, 183], 124.0)]),
                (44_622, vec![kf_row_clear(0.032, "pabRVi1", [226, 124, 27], 137.0, "DolrcihOhYcuulz", [18, 134, 180], 116.4)]),
                (45_644, vec![kf_row_clear(0.032, "", [0, 0, 0], 0.0, "DolrcihOhYcuulz", [16, 133, 178], 112.6)]),
                (46_658, vec![kf_row_clear(0.033, "", [0, 0, 0], 0.0, "DolrcihOhYcuulz", [17, 135, 179], 115.0)]),
                (47_666, vec![kf_row_clear(0.033, "", [0, 0, 0], 0.0, "DolrcihOhYcuulz", [12, 131, 175], 128.5)]),
                (48_680, vec![kf_row_clear(0.033, "RRZNIBRVA", [233, 133, 34], 167.4, "D*cOhcuug", [23, 142, 188], 124.4)]),
                (49_702, vec![kf_row_clear(0.032, "RRZNIBRVA", [234, 133, 34], 171.4, "DOYä'OhYcuupz", [18, 136, 182], 113.3)]),
                (50_716, vec![]),
                (51_731, vec![]),
                (52_759, vec![]),
                (58_000, vec![]),
                (64_000, vec![]),
            ],
        );
        let n = s.iter().filter(|x| matches!(x, Signal::Kill { .. })).count();
        assert_eq!(n, 1, "{s:?}");
    }

    /// Skyway Stadium 2026-12-05 17:29, R2 2:20-2:29 (the real reads): Dolrcih's
    /// death to MvohoNutreZec on top, then two garbled reads caught sliding into
    /// the top place ("vuwrvu > I.Y.2.EE.J", "wonrmzan > A01rkhahyhuulZ"), then
    /// your death to RRZNiBRVii at rest there with Kyoto's row under it. The
    /// reads sliding in were that new row coming in: two kills, no more (they
    /// were two more rows, 2026-12-09).
    #[test]
    fn garbled_reads_sliding_into_the_place_a_new_row_takes_are_that_row() {
        let s = feed_frames(
            "HotGerere",
            vec![
                (68_754, vec![kf_row_clear(0.032, "nhoNutreZr", [225, 125, 30], 146.1, "DolrcihOhYcuulz", [15, 132, 177], 110.8)]),
                (69_776, vec![kf_row_clear(0.033, "Mnhoptreer", [231, 128, 29], 141.1, "DolrcihOhcuulz", [28, 145, 188], 150.5)]),
                (70_797, vec![kf_row_clear(0.019, "vuwrvu", [235, 125, 28], 135.4, "I.Y.2.EE.J", [50, 150, 193], 124.9)]),
                (71_805, vec![kf_row_clear(0.020, "wonrmzan", [244, 125, 25], 138.6, "A01rkhahyhuulZ", [29, 145, 191], 164.4)]),
                (72_833, vec![kf_row_clear(0.032, "RRZNIBXA", [222, 122, 27], 142.5, "HotGpere", [23, 141, 188], 120.9), kf_row_clear(0.067, "MnhoptreZR", [228, 127, 30], 151.0, "DdrkOhcuulz", [21, 140, 187], 118.3)]),
                (73_848, vec![kf_row_clear(0.033, "RRZYIBXA", [224, 123, 30], 143.9, "HotGpere", [26, 145, 193], 143.5)]),
                (74_848, vec![kf_row_clear(0.033, "RRZNIBXA", [227, 127, 32], 151.8, "Hot6pere", [19, 137, 184], 113.4)]),
                (75_870, vec![kf_row_clear(0.032, "RRZNIBXA", [221, 121, 27], 142.2, "HotGpere", [22, 140, 187], 121.4)]),
                (76_871, vec![kf_row_clear(0.032, "RRZNIBXA", [221, 121, 27], 142.4, "HotGpere", [21, 140, 187], 120.1)]),
                (77_878, vec![kf_row_clear(0.041, "", [0, 0, 0], 0.0, "HotGerere", [6, 123, 173], 158.9)]),
                (83_000, vec![]),
                (89_000, vec![]),
            ],
        );
        let n = s.iter().filter(|x| matches!(x, Signal::Kill { .. })).count();
        assert_eq!(n, 2, "{s:?}");
    }

    /// Seoul 2026-12-04 20:32, R2 7:45-7:57 (the real reads): "DolrcihOhYcuulz >
    /// ZnaalrvZpOtluj" read for seven pictures, one place down at the end, then
    /// once more, both names right, as the feed moved, a little higher than its
    /// place (mid-move the whole feed shows off its places). Its last read,
    /// not a new kill (it was two, 2026-12-09).
    #[test]
    fn a_last_read_off_its_place_while_the_feed_moves_is_the_same_kill() {
        let s = feed_frames(
            "HotGerere",
            vec![
                (23_253, vec![kf_row_clear(0.033, "DolrcihØhYcuug", [9, 127, 176], 133.9, "ZnaalrfZpOtluj", [122, 66, 213], 134.4), kf_row_clear(0.067, "Lehvru", [124, 68, 215], 169.0, "HotGerere", [6, 129, 178], 114.3)]),
                (24_274, vec![kf_row_clear(0.033, "", [0, 0, 0], 0.0, "ZnaaFfZpOtluj", [122, 67, 213], 133.8), kf_row_clear(0.067, "Lehvru", [127, 76, 221], 156.2, "HotGerere", [6, 128, 178], 119.1)]),
                (25_303, vec![kf_row_clear(0.032, "Dolrpahekuulz", [7, 128, 178], 130.5, "ZnaalrvZpOtluj", [124, 60, 211], 172.4), kf_row_clear(0.067, "Lehiru", [120, 60, 208], 190.1, "HotGerere", [5, 126, 175], 157.1)]),
                (26_303, vec![kf_row_clear(0.033, "DolrcihOhYcuulz", [13, 128, 176], 0.0, "ZnaaYNtiuj", [121, 69, 211], 112.5), kf_row_clear(0.067, "Lehh", [125, 73, 220], 104.0, "HotGerere", [10, 125, 173], 101.1)]),
                (27_332, vec![kf_row_clear(0.033, "", [0, 0, 0], 0.0, "DolrcihOhYcuulz", [8, 128, 176], 104.9), kf_row_clear(0.067, "DolrcihOhYcuu1z", [13, 126, 175], 100.5, "Znaa*vZpOtce", [121, 68, 212], 119.1), kf_row_clear(0.102, "Lehiru", [122, 72, 214], 103.6, "HotGerere", [9, 126, 174], 102.0)]),
                (28_353, vec![kf_row_clear(0.032, "Lehiru", [122, 58, 206], 203.4, "Dolrcih0hYcuulz", [3, 125, 171], 183.3), kf_row_clear(0.067, "Dolrcxh0hYcuulz", [3, 124, 171], 174.0, "ZnaalrvZp0tluj", [122, 58, 208], 211.4), kf_row_clear(0.102, "Lehiru", [122, 58, 206], 201.9, "HotGerere", [3, 125, 172], 179.8)]),
                (29_382, vec![kf_row_clear(0.032, "Lehiru", [121, 58, 207], 190.9, "Dolrcih0hYcuuiz", [3, 125, 173], 175.6), kf_row_clear(0.067, "Dolrcih0hYcuulz", [3, 124, 172], 170.4, "ZnaalrvZpOtluj", [122, 58, 209], 203.5), kf_row_clear(0.102, "Lehiru", [121, 58, 206], 204.2, "HotGerere", [3, 125, 172], 169.6)]),
                (30_389, vec![kf_row_clear(0.045, "Dolrcih0hYcuulz", [4, 124, 172], 179.6, "ZnaalrvZp0tluj", [126, 58, 209], 216.1)]),
                (31_404, vec![kf_row_clear(0.046, "KuurakZazzuh", [6, 125, 171], 179.1, "Soo Soglip", [123, 58, 204], 212.9), kf_row_clear(0.081, "Lehiru", [125, 60, 209], 200.9, "Dolrcih0hYcuulz", [5, 123, 169], 178.1)]),
                (32_418, vec![kf_row_clear(0.032, "KuurakZazzuh", [4, 123, 170], 179.0, "Soo Soglip", [124, 58, 206], 214.7), kf_row_clear(0.067, "Lehiru", [125, 58, 205], 193.8, "Dolrcih0hYcuulz", [4, 124, 171], 184.6)]),
                (33_419, vec![kf_row_clear(0.032, "Kuurak2azzuh", [8, 124, 171], 161.3, "Soo Soglip", [125, 59, 207], 204.4), kf_row_clear(0.067, "Lehiru", [127, 60, 206], 161.8, "Dolrcih0hYcuulz", [4, 124, 172], 178.1)]),
                (34_433, vec![kf_row_clear(0.032, "KuurakZazzuh", [4, 124, 170], 186.0, "Soo Soglip", [122, 58, 205], 219.6)]),
                (35_448, vec![kf_row_clear(0.032, "KuurakZazzuh", [3, 123, 170], 187.4, "Soo Soglip", [123, 58, 206], 216.1)]),
                (41_000, vec![]),
                (47_000, vec![]),
            ],
        );
        let n = s.iter().filter(|x| matches!(x, Signal::Kill { killer, .. } if killer.starts_with("Dolrc"))).count();
        assert_eq!(n, 1, "{s:?}");
    }

    /// Two kills in a row: the new row comes in on top in a picture that
    /// missed the older one, then both show. Still two kills, two elims.
    #[test]
    fn new_top_row_in_a_picture_missing_the_old_one_is_still_new() {
        let row = |cy: f32, v: &str| kf_row(cy, "HotGerere", BLUE, v, ORANGE);
        let s = feed_frames(
            "HotGerere",
            vec![
                (1_000, vec![row(0.032, "Huryenur")]),
                (2_000, vec![row(0.032, "Huryenur")]),
                (3_000, vec![row(0.032, "GqeikaLoontu")]),
                (4_000, vec![row(0.032, "GqeikaLoontu"), row(0.0665, "Huryenur")]),
                (5_000, vec![row(0.032, "GqeikaLoontu"), row(0.0665, "Huryenur")]),
            ],
        );
        assert_eq!(s.iter().filter(|x| matches!(x, Signal::Kill { .. })).count(), 2, "{s:?}");
        assert_eq!(s.iter().filter(|x| matches!(x, Signal::Elim { .. })).count(), 2, "{s:?}");
    }

    /// Galaxy Estates 2026-12-05 19:09, round 2, 7:23 and 7:33: "Nptudom39
    /// > HotGerere" (orange killer), one fading picture read as only
    /// "HotGerere", then "DolrcihOhYcuulz > HotGerere" (the revive, blue) in
    /// the same place. A killer in another team's colour is another row:
    /// the death and the revive, not one row.
    #[test]
    fn a_revive_in_the_place_of_the_death_is_its_own_row() {
        let lone = |t: i64| (t, vec![OcrLine::from_words(vec![OcrWord { letters: None, again: false, icon: None, clear: None, text: "HotGerere".into(), x: 0.928, y: 0.025, w: 0.056, h: 0.014, rgb: Some(BLUE) }])]);
        let death = |t: i64| (t, vec![kf_row(0.032, "Nptudom39", ORANGE, "HotGerere", BLUE)]);
        let revive = |t: i64| (t, vec![kf_row(0.032, "DolrcihOhYcuulz", BLUE, "HotGerere", BLUE)]);
        let s = feed_frames("HotGerere", vec![death(1_000), death(2_000), death(3_000), lone(4_000), revive(5_000), revive(6_000), revive(7_000)]);
        let kills: Vec<_> = s.iter().filter_map(|x| match x { Signal::Kill { killer, victim, .. } => Some((killer.as_str(), victim.as_str())), _ => None }).collect();
        assert_eq!(kills, vec![("Nptudom39", "HotGerere"), ("DolrcihOhYcuulz", "HotGerere")], "{s:?}");
    }

    /// A kill-feed row whose names are measured for clearness (contrast
    /// against what's behind them; clear from `CLEAR_CONTRAST`, 130).
    fn kf_row_clear(cy: f32, killer: &str, krgb: [u8; 3], kclear: f32, victim: &str, vrgb: [u8; 3], vclear: f32) -> OcrLine {
        let mut l = kf_row(cy, killer, krgb, victim, vrgb);
        for w in &mut l.words {
            w.clear = match w.rgb { Some(c) if c == krgb => Some(kclear), Some(c) if c == vrgb => Some(vclear), _ => None };
        }
        l
    }

    /// Nozomi Citadel 2026-12-04 21:11, round 1, 1:40-1:47: "RullKiom >
    /// DolrcihOhYcuulz", RullKiom pink, with one faded picture (contrast 75)
    /// reading RullKiom purple. A row's clearest pictures decide its colours;
    /// a less clear picture in another colour joins it: one kill, not two.
    #[test]
    fn a_faded_picture_in_another_colour_is_the_same_row() {
        const PINK: [u8; 3] = [205, 46, 162];
        const MIXED: [u8; 3] = [100, 57, 152];
        let row = |t: i64, k: [u8; 3], kc: f32, vc: f32| (t, vec![kf_row_clear(0.032, "RullKiom", k, kc, "DolrcihOhYcuulz", BLUE, vc)]);
        let kills = |s: &[Signal]| s.iter().filter_map(|x| match x { Signal::Kill { killer, victim, killer_rgb, .. } => Some((killer.clone(), victim.clone(), *killer_rgb)), _ => None }).collect::<Vec<_>>();
        let s = feed_frames("HotGerere", vec![row(1_000, PINK, 205.0, 180.0), row(2_000, PINK, 209.0, 180.0), row(3_000, MIXED, 75.0, 90.0), row(4_000, PINK, 210.0, 180.0), row(5_000, PINK, 207.0, 180.0)]);
        assert_eq!(kills(&s), vec![("RullKiom".to_string(), "DolrcihOhYcuulz".to_string(), Some(PINK))], "{s:?}");
        // No clear picture at all (a fight on a bright map): still one row,
        // in the colour of its clearest picture.
        let s = feed_frames("HotGerere", vec![row(1_000, PINK, 120.0, 110.0), row(2_000, MIXED, 75.0, 90.0), row(3_000, PINK, 115.0, 110.0)]);
        assert_eq!(kills(&s), vec![("RullKiom".to_string(), "DolrcihOhYcuulz".to_string(), Some(PINK))], "{s:?}");
        // Two clear pictures in two teams' colours stay two rows (the
        // death and the revive in its place, measured).
        let death = |t: i64| (t, vec![kf_row_clear(0.032, "Nptudom39", ORANGE, 200.0, "HotGerere", BLUE, 180.0)]);
        let revive = |t: i64| (t, vec![kf_row_clear(0.032, "DolrcihOhYcuulz", BLUE, 180.0, "HotGerere", BLUE, 180.0)]);
        let lone = |t: i64| (t, vec![OcrLine::from_words(vec![OcrWord { letters: None, again: false, icon: None, clear: Some(180.0), text: "HotGerere".into(), x: 0.928, y: 0.025, w: 0.056, h: 0.014, rgb: Some(BLUE) }])]);
        let s = feed_frames("HotGerere", vec![death(1_000), death(2_000), lone(3_000), revive(4_000), revive(5_000)]);
        assert_eq!(kills(&s).into_iter().map(|k| (k.0, k.1)).collect::<Vec<_>>(), vec![("Nptudom39".to_string(), "HotGerere".to_string()), ("DolrcihOhYcuulz".to_string(), "HotGerere".to_string())], "{s:?}");
    }

    /// A row read partly from the video (no sharp picture of those
    /// seconds) says how many of its reads came from there, so a wrong
    /// read can be traced to the video.
    #[test]
    fn a_row_counts_its_reads_from_video() {
        let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
        let mut s = Vec::new();
        for (t, video) in [(1_000, false), (2_000, true), (3_000, false), (4_000, true), (5_000, false)] {
            let lines = vec![kf_row(0.032, "RullKiom", ORANGE, "DolrcihOhYcuulz", BLUE)];
            s.extend(d.feed(&Observation { video, t_ms: t, region: "killfeed".into(), lines }));
        }
        s.extend(d.flush(i64::MAX));
        let rows: Vec<_> = s.iter().filter_map(|x| match x { Signal::Kill { seen, video, .. } => Some((*seen, *video)), _ => None }).collect();
        assert_eq!(rows, vec![(5, 2)], "{s:?}");
    }

    /// Two players with one name in two teams (their colours differ): two
    /// rows, two kills.
    #[test]
    fn same_name_in_another_team_is_another_row() {
        let row = |cy: f32, rgb: [u8; 3]| kf_row(cy, "Ranger", BLUE, "Shadow", rgb);
        let s = feed_frames("Ranger#1234", vec![(1_000, vec![row(0.032, ORANGE)]), (2_000, vec![row(0.032, [211, 62, 157]), row(0.0665, ORANGE)])]);
        assert_eq!(s.iter().filter(|x| matches!(x, Signal::Elim { .. })).count(), 2, "{s:?}");
    }

    /// Somebody with your exact name in another team (the owner, January 1): what they do is
    /// theirs, and the row where one of you takes the other down is yours from your side.
    #[test]
    fn your_name_in_another_teams_colour_is_not_you() {
        let mine = |rows: Vec<OcrLine>| {
            let n = rows.len() as i64;
            feed_frames("Ranger#1234", rows.into_iter().zip(0..n).flat_map(|(r, i)| (0..3).map(move |k| (1_000 + i * 30_000 + k * 1_000, vec![r.clone()]))).collect())
                .into_iter()
                .filter(|x| matches!(x, Signal::Elim { .. } | Signal::Death { .. }))
                .count()
        };
        // Once yours was there in blue, the other one's two rows are theirs.
        assert_eq!(mine(vec![kf_row(0.032, "Ranger", BLUE, "Shadow", ORANGE), kf_row(0.032, "Ranger", ORANGE, "Shadow", BLUE), kf_row(0.032, "Shadow", BLUE, "Ranger", ORANGE)]), 1);
        // Never in blue: the game shows your team in another colour, and they're yours.
        assert_eq!(mine(vec![kf_row(0.032, "Ranger", ORANGE, "Shadow", BLUE), kf_row(0.032, "Shadow", BLUE, "Ranger", ORANGE)]), 2);
        assert_eq!(mine(vec![kf_row(0.032, "Ranger", BLUE, "Shadow", ORANGE), kf_row(0.032, "Shadow", ORANGE, "Ranger", BLUE)]), 2);
    }

    #[test]
    fn death_screen_killer_after_a_colon_is_read() {
        // Monaco tournament 2026-12-04: the banner reads "ELIMINATED BY: IQ";
        // two-letter names (IQ, JO) were lost.
        let w = |t: &str| OcrWord { letters: None, again: false, icon: None, clear: None, text: t.into(), x: 0.4, y: 0.5, w: 0.05, h: 0.02, rgb: None };
        let line = |s: &str| OcrLine::from_words(s.split(' ').map(w).collect());
        let d = Detector::new(HudProfile::default_profile(), "HotGerere");
        for (lines, want) in [
            (vec![line("ELIMINATED BY: IQ")], "IQ"),
            (vec![line("ELIMINATED BY:"), line("JO")], "JO"),
            (vec![line("ELIMINATED BY Glipek")], "Glipek"),
        ] {
            assert_eq!(d.extract_killer(&lines, 0).as_deref(), Some(want), "{:?}", lines[0].text);
        }
    }

    /// Kill-feed rows with no killer read, from the 2026-12-04 games: the
    /// pixel check found a name it couldn't read ("?", IQ's pink), OCR read a
    /// two-letter name, or there is none (a fire icon, read only twice:
    /// the other reads lose the arrow).
    #[test]
    fn killfeed_rows_with_short_or_unread_killers() {
        let pink = Some([211, 62, 157]);
        let blue = Some([21, 146, 191]);
        let w = |t: &str, x: f32, ww: f32, rgb: Option<[u8; 3]>| OcrWord { letters: None, again: false, icon: None, clear: None, text: t.into(), x, y: 0.024, w: ww, h: 0.014, rgb };
        let run = |row: Vec<OcrWord>, times: &[i64]| {
            let mut d = Detector::new(HudProfile::default_profile(), "HotGerere");
            let mut sigs = Vec::new();
            for &t in times {
                sigs.extend(d.feed(&Observation { video: false, t_ms: t, region: "killfeed".into(), lines: vec![OcrLine::from_words(row.clone())] }));
            }
            sigs.extend(d.flush(i64::MAX));
            sigs.into_iter().filter_map(|s| match s {
                Signal::Kill { killer, victim, killer_rgb, .. } => Some((killer, victim, killer_rgb)),
                _ => None,
            }).collect::<Vec<_>>()
        };
        let victim = || vec![w(">", 0.874, 0.004, None), w("ATUFK", 0.882, 0.02, blue), w("KuurakZazzuh", 0.912, 0.046, blue)];
        let with = |first: Vec<OcrWord>| first.into_iter().chain(victim()).collect::<Vec<_>>();
        // A name seen but not read: a kill by someone unknown, in their colour.
        assert_eq!(run(with(vec![w("?", 0.840, 0.008, pink)]), &[1_000, 3_000, 5_000]), vec![("?".to_string(), "KuurakZazzuh".to_string(), pink)]);
        // One letter and two digits read: a name like any other.
        assert_eq!(run(with(vec![w("S17", 0.836, 0.012, pink)]), &[1_000]), vec![("S17".to_string(), "KuurakZazzuh".to_string(), pink)]);
        // A two-letter name read: an ordinary kill.
        assert_eq!(run(with(vec![w("IQ", 0.840, 0.008, pink)]), &[1_000]), vec![("IQ".to_string(), "KuurakZazzuh".to_string(), pink)]);
        // Nobody read before the arrow, twice two seconds apart: someone not known.
        assert_eq!(run(victim(), &[1_000, 3_000]), vec![("?".to_string(), "KuurakZazzuh".to_string(), None)]);
        // The killer's place seen empty, once is enough: a self-elimination.
        assert_eq!(run(with(vec![w(NO_KILLER, 0.862, 0.01, None)]), &[1_000]), vec![(String::new(), "KuurakZazzuh".to_string(), None)]);
        // Read once only: could still be a name OCR is about to read.
        assert_eq!(run(victim(), &[1_000]), vec![]);
    }

    /// What the second look read (`OcrWord::again`): it names a side the first
    /// look never read, if the feed knows the name, and spells none it did read.
    #[test]
    fn a_second_look_fills_and_never_spells() {
        let (orange, blue) = (Some([230, 120, 14]), Some([21, 146, 191]));
        let w = |t: &str, x: f32, rgb, again| OcrWord { letters: None, again, icon: None, clear: None, text: t.into(), x, y: 0.024, w: 0.045, h: 0.014, rgb };
        let row = |k: (&str, bool), v: (&str, bool)| vec![OcrLine::from_words(vec![w(k.0, 0.80, orange, k.1), w(">", 0.874, None, false), w(v.0, 0.915, blue, v.1)])];
        let kills = |frames: Vec<(i64, Vec<OcrLine>)>| {
            let s = feed_frames("Someone", frames.into_iter().chain([(60_000, vec![])]).collect());
            s.into_iter().filter_map(|s| if let Signal::Kill { t, killer, victim, reads, .. } = s { Some((t, killer, victim, reads)) } else { None }).collect::<Vec<_>>()
        };
        // Read once by the first look: its spelling, however often the second reads another.
        let s = kills(vec![(1_000, row(("UyhicitbDufihu", false), ("KuurakZazzuh", false))), (2_000, row(("UyhicitbOufihu", true), ("KuurakZazzuh", false))), (3_000, row(("UyhicitbOufihu", true), ("KuurakZazzuh", false)))]);
        assert_eq!(s.iter().map(|x| (x.0, x.1.as_str(), x.2.as_str())).collect::<Vec<_>>(), vec![(1_000, "UyhicitbDufihu", "KuurakZazzuh")]);
        assert!(s[0].3.iter().all(|r| r[0] != "UyhicitbOufihu"), "{:?}", s[0].3);
        // Never by the first look in this line, but known: that is who it is.
        let known = || vec![(1_000, row(("Nptudom39", false), ("KuurakZazzuh", false))), (2_000, row(("Nptudom39", false), ("KuurakZazzuh", false)))];
        let s = kills(known().into_iter().chain([(30_000, row(("Nptudom39", true), ("DolrcihOhYcuulz", false)))]).collect());
        assert_eq!(s.last().map(|x| (x.0, x.1.as_str(), x.2.as_str())), Some((30_000, "Nptudom39", "DolrcihOhYcuulz")));
        // The first look read ink that is no name, the second the name, over and
        // over (Monaco 2026-12-04 17:16, R1 2:17, "The Socialites I Illti").
        let s = kills(vec![(1_000, row(("The Socialites", false), ("The Boundless", true))), (2_000, row(("The Socialites", false), ("Illti", false))), (3_000, row(("The Socialites", false), ("The Boundless", true)))]);
        assert_eq!(s.iter().map(|x| x.2.as_str()).collect::<Vec<_>>(), vec!["The Boundless"]);
        // A name nobody has: it stays unread.
        let s = kills(known().into_iter().chain([(30_000, row(("vxpJ", true), ("DolrcihOhYcuulz", false))), (32_000, row(("vxpJ", true), ("DolrcihOhYcuulz", false)))]).collect());
        assert!(s.iter().all(|x| x.1 != "vxpJ"), "{s:?}");
    }

    /// Quick Cash 2026-12-04 17:16, 10:04: "skull > [ATUFK] HotGerere", you
    /// eliminated yourself. The reader got only the name: no skull, no
    /// arrow. A name alone at the feed's right edge is a victim (the rows
    /// end there); nobody was made out before it.
    #[test]
    fn a_name_alone_at_the_right_edge_is_a_killerless_row() {
        let w = |t: &str, x: f32, ww: f32, rgb: Option<[u8; 3]>| OcrWord { letters: None, again: false, icon: None, clear: None, text: t.into(), x, y: 0.019, w: ww, h: 0.014, rgb };
        let blue = Some([8, 128, 167]);
        let frames = [1_000, 2_000, 3_000].iter().map(|&t| (t, vec![OcrLine::from_words(vec![w("HotGerere", 0.928, 0.056, blue)])])).collect();
        let s = feed_frames("HotGerere", frames);
        assert!(s.iter().any(|x| matches!(x, Signal::Kill { killer, victim, .. } if killer == UNREAD_KILLER && victim == "HotGerere")), "{s:?}");
        // A name alone further left is a killer whose victim wasn't read: no row.
        let frames = [1_000, 2_000, 3_000].iter().map(|&t| (t, vec![OcrLine::from_words(vec![w("DibSibbakSulg", 0.80, 0.06, Some([129, 63, 209]))])])).collect();
        assert!(!feed_frames("HotGerere", frames).iter().any(|x| matches!(x, Signal::Kill { .. })));
    }

    /// A teammate's name plate held at the screen's right edge under the feed
    /// (Galaxy 2026-12-24 23:44, R1 9:15: "Dauynurkica", drifting up between
    /// 0.144 and 0.133) is no row of it: a new row comes in on top.
    #[test]
    fn a_name_plate_under_the_feed_is_no_row() {
        let w = |t: &str, x: f32, y: f32| OcrWord { letters: None, again: false, icon: None, clear: None, text: t.into(), x, y, w: 0.9645 - x, h: 0.0106, rgb: Some([12, 124, 162]) };
        let frames = [(1_000, 0.139), (2_000, 0.136), (3_000, 0.126)].iter().map(|&(t, y)| (t, vec![OcrLine::from_words(vec![w("Dauynurkica", 0.925, y)])])).collect();
        let s = feed_frames("HotGerere", frames);
        assert!(!s.iter().any(|x| matches!(x, Signal::Kill { .. })), "{s:?}");
    }

    /// One in the feed's top place, drifting with the view (Galaxy 2026-12-28
    /// 22:46, 8:54), is no row either. A row's name ends where it did in every
    /// picture, whatever is read into its start (19:30 on 2026-12-27, R3 3:46).
    #[test]
    fn a_name_plate_drifting_past_the_feeds_edge_is_no_row() {
        let kills = |at: &[(f32, f32)]| {
            let w = |x: f32, end: f32| OcrWord { letters: None, again: false, icon: None, clear: None, text: "WecpucFou44".into(), x, y: 0.019, w: end - x, h: 0.0106, rgb: Some([12, 124, 162]) };
            let frames = at.iter().enumerate().map(|(i, &(x, end))| ((i as i64 + 1) * 1_000, vec![OcrLine::from_words(vec![w(x, end)])])).collect();
            feed_frames("Someone", frames).into_iter().filter(|x| matches!(x, Signal::Kill { .. })).count()
        };
        assert_eq!(kills(&[(0.909, 0.9625), (0.920, 0.973), (0.903, 0.957), (0.924, 0.977)]), 0);
        assert_eq!(kills(&[(0.915, 0.9645), (0.889, 0.9646), (0.915, 0.9643)]), 1);
    }

    /// What stands in the view beside the feed is no part of its lines (the real
    /// words of SYS$HORIZON 2026-12-26 16:11).
    #[test]
    fn the_view_beside_a_line_is_none_of_it() {
        use crate::feedicon::FeedIcon::Kill;
        let w = |t: &str, x: f32, ww: f32, icon, rgb: [u8; 3]| OcrWord { letters: None, again: false, icon, clear: None, text: t.into(), x, y: 0.0598, w: ww, h: 0.0106, rgb: Some(rgb) };
        let kills = |ws: Vec<OcrWord>| feed_frames("Someone", vec![(1_000, vec![OcrLine::from_words(ws)]), (20_000, vec![])]).into_iter().filter_map(|s| if let Signal::Kill { killer, victim, .. } = s { Some(format!("{killer} > {victim}")) } else { None }).collect::<Vec<_>>();
        // Match 3, 7:00: a teammate's name plate left of the line.
        let line = || vec![w("HotGerere", 0.8364, 0.0378, Some(Kill), [4, 126, 179]), w("Paunlaj", 0.9385, 0.0260, None, [215, 112, 18])];
        assert_eq!(kills(line()), ["HotGerere > Paunlaj"]);
        for x in [0.62, 0.72, 0.765] {
            let plate = w("onald", x, 0.0164, None, [3, 121, 175]);
            assert_eq!(kills([vec![plate], line()].concat()), ["HotGerere > Paunlaj"], "{x}");
        }
        // Match 1, 9:30: a marker right of the victim read as the icon.
        assert_eq!(kills(vec![w("MarZepBmek", 0.8989, 0.0456, Some(Kill), [193, 55, 156])]), Vec::<String>::new());
        // A victim's name with a hole in it leaves the line its killer (Las Vegas
        // 2026-12-04 20:32).
        assert_eq!(kills(vec![w("UbakoNrem", 0.8073, 0.0370, None, [208, 58, 150]), w("Doi", 0.9089, 0.0104, None, [4, 126, 179]), w("eels", 0.9552, 0.0089, None, [4, 126, 179])]), ["UbakoNrem > Doi eels"]);
    }

    #[test]
    fn killfeed_row_without_killer_is_a_self_kill() {
        // Ziplining into the void: "> Al-Nugnudato" (and a "52m" marker nearby).
        let w = |t: &str, x: f32, y: f32, ww: f32, rgb: Option<[u8; 3]>| OcrWord { letters: None, again: false, icon: None, clear: None, text: t.into(), x, y, w: ww, h: 0.014, rgb };
        let obs = Observation {
            video: false,
            t_ms: 1_000,
            region: "killfeed".into(),
            lines: vec![
                OcrLine::from_words(vec![w(NO_KILLER, 0.868, 0.024, 0.01, None), w(">", 0.882, 0.026, 0.004, Some([62, 82, 128])), w("Al-Nugnudato", 0.918, 0.024, 0.046, Some([0, 133, 191]))]),
                OcrLine::from_words(vec![w("52m", 0.948, 0.039, 0.016, Some([241, 229, 0]))]),
            ],
        };
        let mut d = Detector::new(HudProfile::default_profile(), "Al-Nugnudato");
        let mut sigs = Vec::new();
        for k in 0..4 {
            let mut o = obs.clone();
            o.t_ms += k * 700;
            sigs.extend(d.feed(&o));
        }
        // The row's entry comes once it has left the feed.
        sigs.extend(d.flush(i64::MAX));
        assert!(sigs.iter().any(|s| matches!(s, Signal::Kill { killer, victim, .. } if killer.is_empty() && victim == "Al-Nugnudato")), "{sigs:?}");
        // A killer name read a moment later cancels it.
        let mut d = Detector::new(HudProfile::default_profile(), "Al-Nugnudato");
        let mut sigs = d.feed(&obs);
        let mut named = obs.clone();
        named.t_ms += 700;
        named.lines[0].words.insert(0, w("Reavu", 0.831, 0.025, 0.03, Some([128, 73, 209])));
        named.lines[0] = OcrLine::from_words(named.lines[0].words.clone());
        sigs.extend(d.feed(&named));
        for k in 2..5 {
            let mut o = obs.clone();
            o.t_ms += k * 700;
            sigs.extend(d.feed(&o));
        }
        sigs.extend(d.flush(i64::MAX));
        assert!(!sigs.iter().any(|s| matches!(s, Signal::Kill { killer, .. } if killer.is_empty())), "{sigs:?}");
    }

    /// The scoreboard squeezed left by pinned contracts (measured from the
    /// Nozomi game, 2026-11-30): headings, team labels and your own row, with
    /// a contract line level with that row.
    fn squeezed_board(contract: bool) -> Vec<OcrLine> {
        // Stat column centres on this board.
        let c = |x: f32, wd: f32| x - wd / 2.0;
        let mut v = vec![
            line(vec![w("COMBAT", c(0.5352, 0.03), 0.158, 0.03)]),
            line(vec![w("SUPPORT", c(0.5945, 0.033), 0.158, 0.033)]),
            line(vec![w("OBJECTIVE", c(0.6531, 0.035), 0.158, 0.035)]),
            line(vec![w("THE", 0.0656, 0.247, 0.012), w("HIGH", 0.0797, 0.247, 0.015), w("NOTES", 0.0974, 0.247, 0.02)]),
            line(vec![w("$0", 0.087, 0.265, 0.01)]),
            line(vec![w("THE", 0.0724, 0.577, 0.012), w("MIGHTY", 0.0865, 0.577, 0.025)]),
            line(vec![w("FFOLK", 0.158, 0.192, 0.02), w("AL-NUGNUDATOt*8465", 0.185, 0.192, 0.09), w("60", 0.269, 0.192, 0.008)]),
            line(vec![w("5", c(0.402, 0.005), 0.194, 0.005)]),
            line(vec![w("6", c(0.425, 0.005), 0.194, 0.005)]),
            line(vec![w("4", c(0.448, 0.005), 0.194, 0.005)]),
            line(vec![w("4", c(0.471, 0.005), 0.194, 0.005)]),
            line(vec![w("6,028", c(0.535, 0.022), 0.194, 0.022)]),
            line(vec![w("1,243", c(0.593, 0.022), 0.194, 0.022)]),
            line(vec![w("1,000", c(0.652, 0.022), 0.194, 0.022)]),
            line(vec![w("M", 0.145, 0.528, 0.006), w("NEF-TEVMIRZt*1795", 0.161, 0.524, 0.09), w("0", 0.255, 0.524, 0.005)]),
            line(vec![w("9", c(0.402, 0.005), 0.526, 0.005), w("4", c(0.425, 0.005), 0.526, 0.005), w("4", c(0.448, 0.005), 0.526, 0.005), w("5", c(0.471, 0.005), 0.526, 0.005)]),
            line(vec![w("H", 0.145, 0.391, 0.006), w("AMIRMOIPN", 0.161, 0.391, 0.06)]),
            // A club tag box sits a few pixels higher than its name.
            line(vec![w("H", 0.145, 0.232, 0.006), w("LRG", 0.158, 0.226, 0.016)]),
            line(vec![w("USAKP_GLURM00t*8221", 0.177, 0.235, 0.09)]),
            line(vec![w("5", c(0.402, 0.005), 0.391, 0.005), w("1", c(0.425, 0.005), 0.391, 0.005)]),
        ];
        if contract {
            v.push(line(vec![w("Score", 0.745, 0.1935, 0.024), w("20", 0.769, 0.1935, 0.01), w("ELIMINATIONS", 0.781, 0.1935, 0.048)]));
        }
        v
    }

    #[test]
    fn board_layout_is_measured_from_the_headings() {
        let p = HudProfile::default_profile();
        let l = BoardLayout::measure(&p.def.rules, &squeezed_board(false)).unwrap();
        assert!((l.scale - 0.59).abs() < 0.02, "{l:?}");
        // E, A, D and R stand where their numbers do: two digits are cut off
        // from 4 thousandths on (Galaxy Estates 2026-12-28, 23:00: 11 read as 1).
        for (rx, x) in [(0.4635, 0.402), (0.501, 0.425), (0.538, 0.448), (0.576, 0.471)] {
            assert!((l.stat(rx) - x).abs() < 0.0015, "{rx}: {} {l:?}", l.stat(rx));
        }
        assert!((l.shift + 0.0426).abs() < 0.004, "{l:?}");
        // The full-width board is the profile's own layout.
        let full = vec![
            line(vec![w("COMBAT", 0.6682, 0.15, 0.03)]),
            line(vec![w("SUPPORT", 0.7667, 0.15, 0.033)]),
            line(vec![w("OBJECTIVE", 0.8651, 0.15, 0.035)]),
            line(vec![w("$0", 0.1297, 0.30, 0.01)]),
        ];
        let l = BoardLayout::measure(&p.def.rules, &full).unwrap();
        assert!((l.scale - 1.0).abs() < 0.02 && l.stat(0.4635).abs() > 0.0 && (l.stat(0.4635) - 0.4635).abs() < 0.004 && l.shift.abs() < 0.003, "{l:?}");
        // Headings out of line are not a scoreboard.
        let odd = vec![line(vec![w("COMBAT", 0.30, 0.15, 0.03)]), line(vec![w("SUPPORT", 0.80, 0.15, 0.03)]), line(vec![w("OBJECTIVE", 0.40, 0.15, 0.03)])];
        assert!(BoardLayout::measure(&p.def.rules, &odd).is_none());
        // The post-match tab: headings lower down.
        let post: Vec<OcrLine> = full_lines_at(0.193);
        assert!(BoardLayout::measure(&p.def.rules, &post).is_some_and(|l| l.post));
        assert!(BoardLayout::measure(&p.def.rules, &full_lines_at(0.165)).is_some_and(|l| !l.post));
    }

    #[test]
    fn squeezed_scoreboard_reads_your_row() {
        let p = HudProfile::default_profile();
        // A pinned contract saying "Eliminations" level with your row is not
        // the Elims heading.
        let row = parse_scoreboard(&p, "Al-Nugnudato", &squeezed_board(true)).unwrap();
        assert_eq!((row.elims, row.assists, row.deaths, row.revives), (Some(5), Some(6), Some(4), Some(4)), "{row:?}");
        assert_eq!((row.combat, row.support, row.objective), (Some(6028), Some(1243), Some(1000)));
    }

    #[test]
    fn squeezed_scoreboard_lists_every_player() {
        let p = HudProfile::default_profile();
        let (rows, teams) = parse_roster(&p, "Al-Nugnudato", &squeezed_board(true)).unwrap();
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        // Names start left of where the full-width board's would; the
        // platform icon after a name ("60") isn't part of it.
        assert_eq!(names, ["AL-NUGNUDATO", "USAKP_GLURM00", "AMIRMOIPN", "NEF-TEVMIRZ"], "{rows:?}");
        assert_eq!(rows[1].tag.as_deref(), Some("LRG"));
        assert_eq!(rows[0].tag.as_deref(), Some("FFOLK"));
        assert_eq!((rows[3].stats.elims, rows[3].stats.revives, rows[3].build), (Some(9), Some(5), Some('M')));
        assert!(teams.iter().any(|t| t.name.as_deref() == Some("The High Notes")), "{teams:?}");
    }

    /// The panel shows the RS going in, then counts. Nothing is said until it
    /// is over, so a figure caught counting never stands (Skyway 2026-12-04
    /// 22:23 kept a base of 7; Skyway 2026-12-03 kept the RS going in).
    #[test]
    fn rank_panel_left_while_counting_says_no_new_rs() {
        let frame = |base: &str, rs: &str| vec![
            line(vec![w("RANKSCOREUPDATE", 0.433, 0.714, 0.135)]),
            line(vec![w("FINISHING", 0.197, 0.794, 0.04), w("POSITION", 0.24, 0.794, 0.036)]),
            line(vec![w(base, 0.485, 0.794, 0.02), w("RS", 0.508, 0.794, 0.012)]),
            line(vec![w(rs, 0.70, 0.814, 0.08)]),
        ];
        let last = |reads: &[(&str, &str)]| {
            let mut d = det();
            let mut sigs = Vec::new();
            for (i, (b, rs)) in reads.iter().enumerate() {
                sigs.extend(d.feed(&obs(i as i64 * 1000, "full", frame(b, rs))));
            }
            sigs.extend(d.flush(i64::MAX));
            let mut out = (None, None);
            for s in sigs {
                if let Signal::RsUpdate { base, rs, .. } = s {
                    out = (base.or(out.0), rs.or(out.1));
                }
            }
            out
        };
        assert_eq!(last(&[("7", "26,697RS")]), (None, None));
        assert_eq!(last(&[("396", "26,697RS"), ("396", "26,697RS"), ("396", "26,884RS")]), (Some(396), None));
        assert_eq!(last(&[("396", "26,697RS"), ("396", "26,697RS"), ("396", "26,884RS"), ("396", "27,214RS"), ("396", "27,214RS")]), (Some(396), Some(27_214)));
    }
}

/// An RS value as the scoreboard prints it: thousands always grouped
/// ("28,221"). A run of digits without the comma ("2821") lost a digit next to
/// it, so it isn't trusted.
pub fn rs_value(s: &str) -> Option<i32> {
    let t = s.trim_matches(|c: char| !c.is_ascii_digit());
    let (hi, lo) = t.split_once([',', '.'])?;
    if !(1..=2).contains(&hi.len()) || lo.len() != 3 || !hi.chars().chain(lo.chars()).all(|c| c.is_ascii_digit()) {
        return None;
    }
    let v: i32 = format!("{hi}{lo}").parse().ok()?;
    (1_000..=99_999).contains(&v).then_some(v)
}

/// A total in the scoreboard's RS column. Its comma is often missed, never a
/// digit with it once there are five ("26306", Seoul 2026-12-03).
fn board_total(s: &str) -> Option<i32> {
    let t = s.trim_matches(|c: char| !c.is_ascii_digit());
    rs_value(s).or_else(|| (t.len() == 5 && !t.starts_with('0')).then(|| t.parse().ok())?)
}

/// An RS at the start of a token, and what follows it.
fn rs_prefix(s: &str) -> Option<(i32, String)> {
    let t = s.trim_start_matches(|c: char| !c.is_ascii_digit());
    let digits_hi: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
    let after = &t[digits_hi.len()..];
    let mut it = after.chars();
    let sep = it.next()?;
    if !matches!(sep, ',' | '.') {
        return None;
    }
    let lo: String = it.clone().take(3).collect();
    if lo.len() != 3 || !lo.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let v = rs_value(&format!("{digits_hi},{lo}"))?;
    let rest: String = it.skip(3).collect();
    // A fourth digit means it wasn't an RS ("28,0391").
    if rest.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    Some((v, rest.trim_start_matches(|c: char| !c.is_alphanumeric()).to_string()))
}

/// Which scoreboard row a y belongs to.
fn row_index(y: f32) -> Option<usize> {
    crate::ocr::SB_ROW_YS.iter().position(|ry| (ry - y).abs() < 0.008)
}

/// The board's first row, always yours, was read with your name on it.
fn names_you(player: &str, rows: &[OcrLine]) -> bool {
    !player.is_empty() && rows.iter().filter(|l| row_index(l.cy()) == Some(0)).any(|l| {
        let words: Vec<&str> = l.words.iter().filter(|w| crate::drawn::of_word(&w.text).is_none()).map(|w| w.text.split('#').next().unwrap_or("")).collect();
        (0..words.len()).any(|i| name_similarity(player, words[i]) >= 0.6 || name_similarity(player, &words[i..].concat()) >= 0.6)
    })
}

/// Two words of a board this near in height are in one row (rows are 0.04 apart).
const SAME_ROW: f32 = 0.012;

/// The clean rows of a board (`parse_rows`), with what they miss from the same
/// picture's full-screen read: a row's numbers, and whole rows. The row reader
/// knows the board of four teams of three, so on five against five it has only
/// some rows (Nozomi 2026-12-04 18:31). Two rows in one place are one, however
/// each was read; those that stand between are told by name. A rough name can
/// have its "#1234" on it.
fn with_rough_rows(mut rows: Vec<crate::lobby::RosterRow>, rough: Vec<crate::lobby::RosterRow>) -> Vec<crate::lobby::RosterRow> {
    let up = |s: &str| norm_alnum(s).to_uppercase();
    let like = |c: &crate::lobby::RosterRow, r: &crate::lobby::RosterRow| {
        let (n, m) = (up(&c.name), up(&r.name));
        if c.y.zip(r.y).is_some_and(|(a, b)| (a - b).abs() < SAME_ROW) {
            return 2.0;
        }
        match (r.own && c.own, n.len() >= 4 && m.contains(&n)) {
            (true, _) => 1.0,
            (_, true) => 0.6 + 0.4 * n.len() as f32 / m.len() as f32,
            _ => name_similarity(&r.name, &c.name),
        }
    };
    // The closest pairs first: "SON7837" is in "SON7837ZBJ" too.
    let mut pairs: Vec<(f32, usize, usize)> = rows.iter().enumerate().flat_map(|(i, c)| rough.iter().enumerate().map(move |(j, r)| (like(c, r), i, j))).filter(|p| p.0 >= 0.6).collect();
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut rough: Vec<Option<crate::lobby::RosterRow>> = rough.into_iter().map(Some).collect();
    let mut done = vec![false; rows.len()];
    for (_, i, j) in pairs {
        if !done[i] {
            if let Some(r) = rough[j].take() {
                rows[i].stats = merge_rows(&rows[i].stats, &r.stats);
                done[i] = true;
            }
        }
    }
    rows.extend(rough.into_iter().flatten());
    rows
}

/// The gap an underscore leaves between two words of a board name, in screen
/// widths (0.0051-0.0060 in 20 games; within a broken word at most 0.0012,
/// or over 0.012 where letters are missing).
const SB_UNDERSCORE: (f32, f32) = (0.004, 0.008);

/// A word of the row-by-row board, evened out: in capitals, without the
/// "#1234" of a name.
fn board_word(w: &mut OcrWord) {
    if crate::drawn::of_word(&w.text).is_some() {
        return;
    }
    // What is cut goes from the word's box too: the platform icon stands
    // behind the "#1234", not behind the name.
    let name = crate::text::cut_row_tag(&w.text);
    w.w *= name.chars().count() as f32 / w.text.chars().count().max(1) as f32;
    w.text = name.split(' ').map(crate::text::caps_l_to_i).collect::<Vec<_>>().join(" ").to_uppercase();
}

/// The player's name on one row of the row-by-row board as OCR gave it, and
/// where it starts (on the reference board).
pub fn board_name(words: &[OcrWord]) -> Option<(String, f32)> {
    let mut words = words.to_vec();
    words.iter_mut().for_each(board_word);
    let id = identity(&words);
    (!id.name.is_empty()).then_some((id.name, id.x?))
}

/// What stands between a board row's build letter and its numbers:
/// [RS] [club tag] name#1234.
struct Identity {
    rs: Option<i32>,
    tag: Option<String>,
    name: String,
    /// Where the name starts.
    x: Option<f32>,
}

fn identity(words: &[OcrWord]) -> Identity {
    let mut toks: Vec<String> = words
        .iter()
        .filter(|w| w.x >= crate::ocr::SB_IDENT.0 - 0.003 && w.x < crate::ocr::SB_IDENT.1)
        .map(|w| w.text.trim().to_string())
        .filter(|t| !t.is_empty())
        .collect();
    // The rank emblem in front of the RS can read as a stray letter, and
    // the RS can run into what follows it ("28,043.1_AL-NUGNUDA-TO").
    let mut rs = None;
    if let Some((i, v, rest)) = toks.iter().take(2).enumerate().find_map(|(i, t)| rs_prefix(t).map(|(v, rest)| (i, v, rest))) {
        rs = Some(v);
        toks.drain(..=i);
        if rest.chars().filter(|c| c.is_alphanumeric()).count() >= 3 {
            toks.insert(0, rest);
        }
    } else if let Some(i) = toks.iter().take(2).position(|t| t.len() >= 4 && t.chars().all(|c| c.is_ascii_digit())) {
        // An RS that lost its comma ("R 17356 DOLRCIHOHYCUULZ"): maybe a
        // digit too, so it isn't taken, but it's no part of the name.
        if toks[i + 1..].iter().any(|t| t.chars().filter(|c| c.is_alphabetic()).count() >= 2) {
            toks.drain(..=i);
        }
    }
    // The empty RS of an unranked player.
    toks.retain(|t| !t.chars().all(|c| !c.is_alphanumeric()));
    // A name split where its underscore was ("BT DWHEBKW") is joined back
    // with one: it leaves a gap of its own width. A name broken into scraps
    // has narrower ones ("BOOUX NOK" is BOOUXNOK), or lost letters.
    let under = |a: &str, b: &str| {
        let end = words.iter().find(|w| w.text.trim() == a).map(|w| w.x + w.w);
        let start = words.iter().rev().find(|w| w.text.trim() == b).map(|w| w.x);
        end.zip(start).is_some_and(|(e, s)| (SB_UNDERSCORE.0..SB_UNDERSCORE.1).contains(&(s - e)))
    };
    // The platform icon after the name reads as a stray short token. It
    // stands a "#1234" away (0.029-0.039 in 20 games): a short word only an
    // underscore's gap away is the name's ("1M_KULUTRLUZZ_97").
    let icon = |t: &str| {
        let n = t.chars().filter(|c| c.is_alphanumeric()).count();
        n <= 2 || (n <= 3 && t.chars().all(|c| c.is_ascii_digit()))
    };
    while toks.len() >= 2 && toks.last().is_some_and(|t| icon(t) && !under(&toks[toks.len() - 2], t)) {
        toks.pop();
    }
    // The club tag: marked from its box by the OCR step ("[TGG9]"). A short
    // first word without one is the name's ("BT_DWHEBKW", "1M_KULUTRLUZZ").
    // One read in pieces ("[U'] ['] [OOO]") says no tag, but none of them is
    // the name's.
    let boxed = |t: &String| t.starts_with('[') && t.ends_with(']') && t.len() > 2;
    let tag = match &toks.iter().filter(|t| boxed(t)).collect::<Vec<_>>()[..] {
        [one] => Some(norm_alnum(one).to_uppercase()).filter(|n| n.chars().any(|c| c.is_alphabetic())),
        _ => None,
    };
    toks.retain(|t| !boxed(t));
    let x = toks.first().and_then(|t| words.iter().find(|w| w.x >= crate::ocr::SB_IDENT.0 - 0.003 && w.text.trim() == t)).map(|w| w.x);
    let mut name = toks.first().cloned().unwrap_or_default();
    for (a, b) in toks.iter().zip(toks.iter().skip(1)) {
        if under(a, b) {
            name.push('_');
        }
        name.push_str(b);
    }
    let name = name.trim_matches(|c: char| !c.is_alphanumeric()).to_string();
    Identity { rs, tag, name, x }
}

/// Read the row-by-row scoreboard crop (`ocr::recognize_rows`): words sit on
/// the reference board at their row's centre. Row 0 is always yours (your team
/// is listed first, you first in it), drawn white.
pub fn parse_rows(prof: &HudProfile, player: &str, lines: &[OcrLine]) -> Option<Vec<crate::lobby::RosterRow>> {
    use crate::lobby::RosterRow;
    let cols = &prof.def.rules.scoreboard_columns;
    let build_x = crate::ocr::SB_BUILD_X;
    let mut rows: Vec<(usize, RosterRow)> = Vec::new();
    for l in lines {
        let Some(w0) = l.words.first() else { continue };
        let Some(ri) = row_index(w0.cy()) else { continue };
        let at = |x: f32| l.words.iter().filter(move |w| (w.cx() - x).abs() < 0.003);
        let build = at(build_x).find_map(|w| match w.text.trim() {
            "L" => Some('L'),
            "M" => Some('M'),
            "H" => Some('H'),
            _ => None,
        });
        let mut stats = ScoreRow::default();
        for k in crate::ocr::SB_STATS {
            let Some(&x) = cols.get(k) else { continue };
            if let Some(v) = at(x).find_map(|w| parse_cell(&w.text)) {
                let ok = match k {
                    "elims" | "assists" | "deaths" | "revives" => v <= 99,
                    _ => v <= 999_999,
                };
                if ok {
                    stats.set(k, v);
                }
            }
        }
        let Identity { rs, tag, name, .. } = identity(&l.words);
        let bright = w0.rgb == Some([255, 255, 255]);
        let own = ri == 0 && (bright || (!player.is_empty() && name_similarity(player, &name) >= 0.6));
        let has_name = name.chars().filter(|c| c.is_alphanumeric()).count() >= 2;
        if !has_name && !own {
            continue;
        }
        // The name as drawn, letter by letter.
        let drawn = l.words.iter().find_map(|w| crate::drawn::of_word(&w.text)).filter(|_| has_name).map(String::from);
        rows.push((ri, RosterRow { drawn, name: if has_name { name } else { player.to_string() }, rgb: if bright { None } else { w0.rgb }, own, stats, build, tag, rs, cells: true, y: Some(w0.cy()) }));
    }
    // A scoreboard has your row and a few more.
    if rows.len() < 3 || !rows.iter().any(|(_, r)| r.own) {
        return None;
    }
    Some(rows.into_iter().map(|(_, r)| r).collect())
}

/// The post-match "PERSONAL PERFORMANCE" overview: each stat's name with its
/// value on the same line to the right (the AVERAGE and SEASON BEST lines
/// under it are separate lines). Deaths come from the K/D when only one
/// count gives it.
pub fn parse_overview(lines: &[OcrLine]) -> Option<ScoreRow> {
    let words: Vec<&OcrWord> = lines.iter().flat_map(|l| l.words.iter()).collect();
    let has = |s: &str| words.iter().any(|w| w.text.to_uppercase().contains(s));
    if !(has("PERSONAL") && has("OVERVIEW")) {
        return None;
    }
    // The stats sit in a grid, two columns of three: ELIMINATIONS, DAMAGE,
    // SUPPORT on the left; K/D, REVIVES, OBJECTIVE on the right. A label the
    // OCR garbled ("fliMWATIONS") is found from its neighbours.
    let label = |name: &str| words.iter().find(|w| { let n = norm_alnum(&w.text).to_uppercase(); n == name || (n.len() >= 5 && name_similarity(&n, name) >= 0.8) }).map(|w| (w.x, w.cy()));
    let (dmg, sup, rev, obj) = (label("DAMAGE"), label("SUPPORT"), label("REVIVES"), label("OBJECTIVE"));
    let pitch = dmg.zip(sup).map(|(a, b)| b.1 - a.1).or(rev.zip(obj).map(|(a, b)| b.1 - a.1)).filter(|p| *p > 0.1);
    let above = |l: Option<(f32, f32)>| l.zip(pitch).map(|(l, p)| (l.0, l.1 - p));
    let elim_at = label("ELIMINATIONS").or(above(dmg)).or(above(sup).and_then(|s| pitch.map(|p| (s.0, s.1 - p))));
    // "K/D" reads as "KD" or "KID".
    let kd_at = label("KD").or(label("KID")).or(above(rev));
    // The value: the rightmost number on the label's line, within its cell.
    let value = |at: Option<(f32, f32)>| -> Option<&OcrWord> {
        let (x, y) = at?;
        words
            .iter()
            .filter(|w| (w.cy() - y).abs() < 0.015 && w.x > x + 0.03 && w.x < x + 0.24)
            .filter(|w| w.text.chars().any(|c| c.is_ascii_digit()))
            .max_by(|a, b| a.x.partial_cmp(&b.x).unwrap())
            .copied()
    };
    let int = |at: Option<(f32, f32)>| value(at).and_then(|w| parse_int(&w.text));
    let mut row = ScoreRow { elims: int(elim_at), revives: int(rev), support: int(sup), objective: int(obj), ..Default::default() };
    let kd = value(kd_at).and_then(|w| w.text.trim().replace(',', ".").parse::<f32>().ok());
    if let (Some(e), Some(kd)) = (row.elims, kd) {
        row.deaths = deaths_from_kd(e, kd);
    }
    let found = [row.elims, row.revives, row.support, row.objective].iter().filter(|v| v.is_some()).count();
    (found >= 2 && row.elims.is_some()).then_some(row)
}

/// Your card stays where it is while the page is open.
const OWN_CARD_MS: i64 = 10_000;
/// The cards of the "TEAM PERFORMANCE" page: how far apart they stand when only
/// one was read, how high a card's name is over its scores, and the scores'
/// rows under the first one (combat). Measured on the pages of 12 real games.
const CARD_PITCH: f32 = 0.1625;
const CARD_NAME_ABOVE: f32 = 0.427;
const CARD_ROWS: [(&str, f32); 3] = [("combat", 0.0), ("objective", 0.0275), ("support", 0.055)];

/// The post-match "TEAM PERFORMANCE" page: a card for each player of your team,
/// with the name on top and the scores over every round below. Yours is the one
/// under your name, or the one at `known` in a picture where the name wasn't
/// read. Where it stands, and what was read on it.
pub fn parse_team_card(player: &str, lines: &[OcrLine], known: Option<f32>) -> Option<(f32, ScoreRow)> {
    let words: Vec<&OcrWord> = lines.iter().flat_map(|l| l.words.iter()).collect();
    let says = |w: &OcrWord, what: &str| name_similarity(&w.text, what) >= 0.8;
    let mut cards: Vec<(f32, f32)> = words
        .iter()
        .filter(|w| says(w, "COMBAT") && words.iter().any(|s| says(s, "SCORE") && (s.cy() - w.cy()).abs() < 0.008 && (-0.005..0.03).contains(&(s.x - w.x - w.w))))
        .map(|w| (w.x, w.cy()))
        .collect();
    cards.sort_by(|a, b| a.0.total_cmp(&b.0));
    let pitch = cards.windows(2).map(|c| c[1].0 - c[0].0).filter(|d| *d > 0.05).min_by(f32::total_cmp).unwrap_or(CARD_PITCH);
    let on = |x: f32, card: f32| (card - 0.02..card + pitch - 0.02).contains(&x);
    // Your name, over one of them.
    let named = |&(x, y): &(f32, f32)| {
        let near = |w: &&OcrWord| (y - w.cy() - CARD_NAME_ABOVE).abs() < 0.02 && on(w.x, x);
        lines
            .iter()
            .map(|l| l.words.iter().filter(near).map(|w| w.text.as_str()).collect::<Vec<_>>())
            .flat_map(|w| (0..w.len()).map(|i| name_similarity(player, w[i]).max(name_similarity(player, &w[i..].concat()))).collect::<Vec<_>>())
            .fold(0.0, f32::max)
    };
    let own = cards.iter().map(|c| (named(c), c)).filter(|(like, _)| !player.is_empty() && *like >= 0.6).max_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, c)| c);
    let &(x, y) = own.or_else(|| cards.iter().find(|c| known.is_some_and(|k| (c.0 - k).abs() < 0.01)))?;
    let mut row = ScoreRow::default();
    for (stat, down) in CARD_ROWS {
        let mut cell: Vec<&&OcrWord> = words.iter().filter(|w| (w.cy() - y - down).abs() < 0.01 && w.x > x + pitch * 0.4 && on(w.x, x)).collect();
        cell.sort_by(|a, b| a.x.total_cmp(&b.x));
        if let Some(n) = card_number(&cell.iter().map(|w| w.text.as_str()).collect::<String>()) {
            row.set(stat, n);
        }
    }
    Some((x, row))
}

/// A score as the cards write it: "5,379". One with a digit missing doesn't fit
/// that ("085", "5,37") and isn't one.
fn card_number(text: &str) -> Option<i64> {
    let text = text.trim_matches(|c: char| !c.is_alphanumeric());
    let whole = text.split([',', '.']).skip(1).all(|part| part.chars().count() == 3);
    parse_int(text).filter(|n| whole && (*n == 0 || !text.starts_with(['0', 'O', 'o'])))
}

/// Deaths for `elims` eliminations at a K/D shown to one decimal, if only one
/// count fits.
pub fn deaths_from_kd(elims: i64, kd: f32) -> Option<i64> {
    if elims <= 0 {
        return None;
    }
    let shown = |d: i64| ((elims as f32 / d.max(1) as f32) * 10.0).round() / 10.0;
    let fits: Vec<i64> = (0..=99).filter(|&d| (shown(d) - kd).abs() < 0.01).collect();
    (fits.len() == 1).then(|| fits[0])
}

/// Your team's cash: the "$" amount in the first (your) team block, left of
/// the rows.
fn own_team_cash(prof: &HudProfile, lines: &[OcrLine]) -> Option<i64> {
    let layout = BoardLayout::measure(&prof.def.rules, lines)?;
    let ys = if layout.post { crate::ocr::SB_POST_ROW_YS } else { crate::ocr::SB_ROW_YS };
    let (top, bottom) = (ys[0] - 0.03, ys[2] + 0.03);
    lines
        .iter()
        .filter(|l| l.cy() > top && l.cy() < bottom && l.words.first().is_some_and(|w| w.x < layout.left(0.17)))
        .find_map(|l| prof.cash.captures(&l.text).and_then(|m| m.get(1)).and_then(|m| parse_int(m.as_str())))
}

/// The killfeed rows a read parses into: (killer, victim) names. For
/// measuring readers against each other.
pub fn killfeed_rows(lines: &[OcrLine]) -> Vec<(String, String)> {
    regroup_rows(lines)
        .iter()
        .filter_map(|row| {
            let (l, r) = split_at_arrow(&row.words).or_else(|| split_at_icon_gap(&row.words))?;
            let ((k, kc), (v, vc)) = (side_name(&l, false)?, side_name(&r, false)?);
            (kc.is_some() || vc.is_some()).then_some((k, v))
        })
        .collect()
}

/// `killfeed_rows` with each side's letter likelihoods (PaddleOCR only):
/// all its words but icon junk and distances, tag included, for telling
/// which known name it is (`crate::ctc`).
pub fn killfeed_rows_letters(lines: &[OcrLine]) -> Vec<((String, Option<crate::types::Letters>), (String, Option<crate::types::Letters>))> {
    let letters = |ws: &[OcrWord]| crate::types::Letters::join(ws.iter().filter(|w| !is_icon_noise(&w.text) && !crate::text::is_distance(w.text.trim())).map(|w| w.letters.as_deref()));
    regroup_rows(lines)
        .iter()
        .filter_map(|row| {
            let (l, r) = split_at_arrow(&row.words).or_else(|| split_at_icon_gap(&row.words))?;
            let ((k, kc), (v, vc)) = (side_name(&l, false)?, side_name(&r, false)?);
            (kc.is_some() || vc.is_some()).then(|| ((k, letters(&l)), (v, letters(&r))))
        })
        .collect()
}
