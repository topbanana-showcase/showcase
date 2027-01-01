//! Session ("game") model and the state machine that groups matches into games.
//!
//! A *session* is one Cashout game: 1-3 tournament rounds (matches) played
//! back-to-back without returning to the main menu. Non-tournament modes give
//! one match per session.

use serde::{Deserialize, Serialize};

use crate::calibrate;
use crate::lobby::{self, ChatRec, KillRec, Lobby, RosterRead};
use crate::objectives::Objective;
use crate::types::{EndKind, ScoreRow, Signal, Source};

pub const SCHEMA: u32 = 1;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Elim,
    Death,
    Assist,
    Revive,
    RoundStart,
    RoundEnd,
    Scoreboard,
    Bookmark,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EventStatus {
    /// Detected after the last scoreboard read; counted, not yet verified.
    Unverified,
    /// A later scoreboard read agreed with it.
    Confirmed,
    /// Scoreboard says there were fewer; not counted.
    Disputed,
    /// Scoreboard says one happened in this window but OCR missed it.
    Inferred,
    /// The user deleted it (not counted, kept for undo).
    Removed,
    /// The same event read twice (worked out again on every recompute, so a
    /// better reading later can undo it; not counted).
    Duplicate,
    /// Something else read as this (a teammate's elimination pop-up, seen
    /// while dead). Worked out again on every recompute; not counted.
    Misread,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub id: u32,
    pub t_ms: i64,
    pub kind: EventKind,
    #[serde(default)]
    pub detail: Option<String>,
    /// The name as first read (before lobby correction).
    #[serde(default)]
    pub raw_detail: Option<String>,
    /// Team slot of the other player (victim for elims, killer for deaths).
    #[serde(default)]
    pub team: Option<String>,
    pub source: Source,
    pub confidence: f32,
    pub status: EventStatus,
    /// For inferred events: the window [range_start_ms, t_ms] it happened in.
    #[serde(default)]
    pub range_start_ms: Option<i64>,
    /// True when the user confirmed or added it (calibration won't dispute it).
    #[serde(default)]
    pub user_locked: bool,
    /// The other player as named by the user (watching the footage). Wins
    /// over every automatic naming pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_who: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScoreSnapshot {
    pub t_ms: i64,
    pub row: ScoreRow,
    /// Rejected as a misread (e.g. a value went down).
    #[serde(default)]
    pub rejected: bool,
    /// From the post-match overview: the game's final numbers.
    #[serde(default)]
    pub final_screen: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Stats {
    pub elims: i64,
    pub deaths: i64,
    pub assists: i64,
    pub revives: i64,
    pub combat: Option<i64>,
    pub support: Option<i64>,
    pub objective: Option<i64>,
    pub team_cash: Option<i64>,
    /// True if at least one scoreboard read anchored these numbers.
    pub calibrated: bool,
    /// Raw OCR detections before calibration, for transparency.
    pub ocr_elims: i64,
    pub ocr_deaths: i64,
    pub scoreboard_reads: u32,
    /// Where the TAB board and the reads disagree (per round; empty on the
    /// game's totals). Only a note: the totals come from the events.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub board_check: Vec<BoardGap>,
}

/// The numbers that are counted from the feed and the pop-ups, and that the scoreboard has too.
pub const YOURS: [&str; 4] = ["elims", "deaths", "assists", "revives"];

/// The numbers only the scoreboard and the end screens have.
pub const SCORES: [&str; 3] = ["combat", "support", "objective"];

impl Stats {
    pub fn score(&self, stat: &str) -> Option<i64> {
        match stat {
            "combat" => self.combat,
            "support" => self.support,
            _ => self.objective,
        }
    }
    fn yours(&mut self, stat: &str) -> &mut i64 {
        match stat {
            "elims" => &mut self.elims,
            "deaths" => &mut self.deaths,
            "assists" => &mut self.assists,
            _ => &mut self.revives,
        }
    }
    fn set_score(&mut self, stat: &str, n: Option<i64>) {
        *match stat {
            "combat" => &mut self.combat,
            "support" => &mut self.support,
            _ => &mut self.objective,
        } = n;
    }
}

impl Match {
    /// One of your numbers as the game has it: what the last look at the scoreboard
    /// said, and what was found after it. The scoreboard is never wrong, so where it
    /// has more than was found, or fewer, its number counts (the owner, 1 January 2027).
    pub fn number(&self, stat: &str) -> i64 {
        let found = *self.stats.clone().yours(stat);
        (found + self.stats.board_check.iter().filter(|g| g.stat == stat).map(|g| g.diff).sum::<i64>()).max(0)
    }
}

/// When the scoreboard a round's score is from was read, if that was before the
/// round was over.
fn old_score(m: &Match, stat: &str) -> Option<i64> {
    m.stats.score(stat)?;
    let (at, _) = calibrate::last_score(m, stat)?;
    m.ended_ms.filter(|end| at < end - BOARD_AT_END_MS).map(|_| at)
}

/// `count` more of `stat` for `player` than the reads found, somewhere
/// between `from_ms` and `to_ms` (two board reads). Never an enemy: the kill
/// feed only shows rows involving your team.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardFill {
    pub player: String,
    pub stat: FillStat,
    pub count: u32,
    pub from_ms: i64,
    pub to_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FillStat {
    Elims,
    Assists,
    Deaths,
    Revives,
}

/// "Board says `diff` more (or, below 0, fewer) `stat` than found between
/// `from_ms` and `to_ms`."
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardGap {
    /// "elims", "deaths", "assists" or "revives".
    pub stat: String,
    pub diff: i64,
    pub from_ms: i64,
    pub to_ms: i64,
    /// The recording began after the round did: the board counts what
    /// happened before it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub before_recording: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Match {
    pub index: u32,
    pub label: String,
    pub started_ms: i64,
    pub ended_ms: Option<i64>,
    pub end_kind: Option<EndKind>,
    #[serde(default)]
    pub end_text: Option<String>,
    pub events: Vec<Event>,
    pub scoreboards: Vec<ScoreSnapshot>,
    pub stats: Stats,
    /// Every killfeed entry seen (all players).
    #[serde(default)]
    pub kills: Vec<KillRec>,
    #[serde(default)]
    pub roster_reads: Vec<RosterRead>,
    #[serde(default)]
    pub chat: Vec<ChatRec>,
    /// Times the "TEAM RESPAWN" banner (own team wiped) was seen.
    #[serde(default)]
    pub own_wipes: Vec<i64>,
    /// Every centre pop-up header read ("ELIMINATED [TAG] NAME", "REVIVE
    /// [TAG] NAME"): the name for a pop-up event whose kill-feed row wasn't
    /// read (`crate::pairing`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub popup_heads: Vec<lobby::PopupHead>,
    /// Derived lobby model (players, teams, wipes, leavers).
    #[serde(default)]
    pub lobby: Lobby,
    #[serde(default)]
    pub map: Option<String>,
    /// What the TAB board counts that no read found, for you and your
    /// teammates: "unconfirmed (from the board)", kept apart from the read
    /// totals in `stats` (`calibrate::board_fills`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub board_fills: Vec<BoardFill>,
    /// Vaults opened, cashouts started, stolen and completed
    /// (`crate::objectives`); empty in a report read before they were.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub objectives: Vec<Objective>,
    /// A knockout round: your team's cash at its end less the best that
    /// didn't go through (out: less the last that did); None: not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub through_by: Option<i64>,
    /// Every team's cash through the round and who held each cashout
    /// (`crate::cashpanel`); empty in a report read before it was.
    #[serde(default, skip_serializing_if = "crate::cashpanel::CashPanel::is_empty")]
    pub cash: crate::cashpanel::CashPanel,
    /// The names on your teammates' plates, bottom left (`crate::plates`);
    /// empty in a report read before they were.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plates: Vec<crate::plates::Plate>,
    /// What the clock stood at as the round began, in seconds
    /// (`crate::objectives::opening_clock`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opening_clock: Option<i64>,
    /// Your health and your teammates' through the round (`crate::hp`), by the
    /// bars in the footage; empty in a report read before it was.
    #[serde(default, skip_serializing_if = "crate::hp::Health::is_empty")]
    pub health: crate::hp::Health,
    /// The lines under your pop-ups (`crate::awards`); empty in a report read
    /// before they were.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub awards: Vec<crate::awards::Award>,
    /// Every try at stealing a cashout, by any team: whose it was, from when to
    /// when, how it ended and who got it (`crate::cashbars`); empty in a report
    /// read before they were.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steals: Vec<crate::cashbars::Try>,
}

/// A red death banner seen in the footage (absolute ms), and the killer's
/// name as the death screen showed it then (banner text or the player card
/// on the right: a second read, the kill-feed row stays the main one).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeathBanner {
    pub start_ms: i64,
    pub end_ms: i64,
    /// What the bar said as it came up: "ELIMINATED BY" (true: a new
    /// death), only the respawn countdown (false: the same death back after
    /// its replay), or nothing read (None).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fresh: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub killer: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChunkRef {
    pub file: String,
    pub start_ms: i64,
    pub end_ms: i64,
    /// The file was made smaller after its game was read (or was small
    /// already): its bits a second now. Read again, it shows less than it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shrunk: Option<u32>,
    /// Its one sound is everything the PC played, friends and music too: Windows
    /// didn't give the game's by itself. A clip of it has no sound until the
    /// player asks for all of it (`clip::footage`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole_sound: bool,
    /// Its comms are only voice chat (`Settings::voice_only`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub voice_only: bool,
    /// Windows didn't give the game's sound for seconds of it: silence there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sound_missing: bool,
}

impl ChunkRef {
    pub fn new(file: impl Into<String>, start_ms: i64, end_ms: i64) -> Self {
        Self { file: file.into(), start_ms, end_ms, shrunk: None, whole_sound: false, voice_only: false, sound_missing: false }
    }
}

/// The mic of a game whose mic was to be recorded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MicInGame {
    /// As in `Settings::mic_device`.
    pub device: String,
    /// It gave some sound.
    pub heard: bool,
    /// Its loudest sample in dB (0: as loud as it goes). None: not a single one,
    /// or a report from before this was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loudest_db: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub schema: u32,
    pub id: String,
    pub started_ms: i64,
    pub ended_ms: Option<i64>,
    pub mode: Option<String>,
    /// It came straight from the lobby of a private match, the one place where
    /// the game says so: from the loading screen to the results nothing does.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
    pub tournament: bool,
    pub result: Option<EndKind>,
    pub player_name: String,
    pub matches: Vec<Match>,
    pub chunks: Vec<ChunkRef>,
    #[serde(default)]
    pub footage_deleted: bool,
    /// Its footage may be made smaller once it's read (see `shrink`): recorded
    /// while that was on, or the player said so. Others keep their originals.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub may_shrink: bool,
    /// The player keeps this game: the app never takes its footage by itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub kept: bool,
    /// The player deleted its stats and nothing else: it stays on the list, counts nowhere
    /// and shows no numbers. The report keeps what the highlights and the replay need.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_stats: bool,
    /// Its replay was watched: only then does a report without corrections say
    /// anything about its numbers (`crate::feedback`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub watched: bool,
    /// What the player said about its best moments (`crate::moments::Mark`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<crate::moments::Mark>,
    /// What its highlights are called (`crate::moments::give_names`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub called: Vec<crate::moments::Called>,
    /// Why the after-game read of the recording gave up, said on the report.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_problem: Option<String>,
    /// The player asked to have it read again (`postmatch::read_again`), and
    /// that isn't done yet: until then all of the report is the old one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_again: bool,
    /// Stretches of the rounds the last footage read had no picture of (a
    /// file gone or broken, no recording there; absolute ms): what the
    /// report has there is from before it, and stays.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unread: Vec<(i64, i64)>,
    /// The parts of the recording that were there to read and couldn't be,
    /// in words, said on the report.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unread_parts: Vec<String>,
    /// Said on the report when the health bar was never seen in the game:
    /// the rounds' starts and ends then come from the screen's text only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hud_problem: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mic: Option<MicInGame>,
    /// How loud people talk on the mic and comms tracks, measured once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voices: Option<crate::loudness::Voices>,
    /// When the pop-ups of the montage's elims came up, each found once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub beats: Vec<crate::beat::Beat>,
    /// Where the fights of the highlights began, each looked for once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub openings: Vec<crate::opening::Opening>,
    /// The teammates you paid somebody back for, each looked at once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paybacks: Vec<crate::opening::Payback>,
    /// Your own tries at another team's cashout that failed (`crate::ownsteal`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub own_tries: Vec<crate::ownsteal::OwnTry>,
    /// The game's own show of your team, where the video has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<crate::stage::Stage>,
    /// What you played with, as the video shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loadouts: Option<crate::loadout::Loadouts>,
    /// Version of the footage alignment applied to this report (0 = none).
    #[serde(default)]
    pub aligned: u32,
    /// Version of the loading-screen art grab done for this report (0 = none).
    #[serde(default)]
    pub art: u32,
    /// Version of the footage read of the results screens (0 = none).
    #[serde(default)]
    pub results: u32,
    /// Version of the footage read of the rounds (0 = none).
    #[serde(default)]
    pub rounds: u32,
    /// Version of the close looks after the round read, for assists and names
    /// it missed (0 = still to do; a report from before this was kept is
    /// taken as done).
    #[serde(default = "looks_before_kept")]
    pub looks: u32,
    /// Version of the death-banner check after the round read (0 = none).
    #[serde(default)]
    pub banners: u32,
    /// The way of reading the rounds were read with
    /// (`postmatch::READS_VERSION`; 0 = not known).
    #[serde(default)]
    pub reads: u32,
    /// The red death banners the footage showed in the rounds: each new
    /// banner is one death (a cross-check of the kill feed's deaths).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub death_banners: Vec<DeathBanner>,
    /// Recorded since the live reader stopped reading text in rounds (Stage
    /// 3): the rounds' kills, deaths and scoreboards come from the footage.
    /// False only for older games.
    #[serde(default)]
    pub round_reading_off: bool,
    /// The post-match overview as read: it totals every round. The last
    /// round's own numbers come of it each time the game is counted
    /// (`last_round_from_overview`): when it's read, the rounds before it may
    /// not have been counted yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overview: Option<ScoreSnapshot>,
    /// Your card on the post-match "TEAM PERFORMANCE" page, as each picture of
    /// it was read (when, and your scores over every round): `card_score`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cards: Vec<(i64, ScoreRow)>,
    /// Where the scoreboard stood each time it was read (when, and the two
    /// numbers of `Signal::BoardAt`), for the feedback file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub board_at: Vec<(i64, i32, i32)>,
    pub totals: Stats,
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub next_event_id: u32,
    /// Team colours measured from the screen this game (slot -> rgb).
    #[serde(default)]
    pub team_colours: std::collections::BTreeMap<String, [u8; 3]>,
    /// Map of the first round (each round keeps its own in `Match::map`).
    #[serde(default)]
    pub map: Option<String>,
    /// Ranked Score details, for ranked games.
    #[serde(default)]
    pub ranked: Option<crate::ranked::Ranked>,
    /// Version of the processing logic this report was last brought up to
    /// date with (`bring_up_to_date`, when the app starts).
    #[serde(default)]
    pub logic: u32,
    /// Match clock readings (time, seconds left) that agreed with each other,
    /// one every ~20 s plus the latest: which game this was and whether it
    /// carried on.
    #[serde(default)]
    pub clock_marks: Vec<(i64, u32)>,
    /// How the game drew its menus and HUD (its settings) when this game was
    /// played: its pictures are read that way, whatever is set since. None:
    /// an older report.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<crate::layout::HudLayout>,
    /// The HUD's slant where the player changed it in the middle of the game,
    /// oldest first: the first of them from the start (`hud_layout_at`).
    #[serde(default, skip_serializing_if = "never_changed")]
    pub drawn: Vec<crate::layout::Drawn>,
    /// The automatic names of the events named by hand, to go back to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub auto_names: Vec<AutoName>,
}

/// Before a game's start, for the loading screen and the countdown.
const SHOWN_BEFORE_MS: i64 = 15_000;
/// The other teams come on stage before yours, for so long at the most (`INTROS` in ui/app.js).
const SHOW_MS: i64 = 11_000;
/// The summary and rank screens count down from 22 seconds, or less, once the
/// game is over (seen on the 22 real games of December 2026).
const SHOWN_AFTER_MS: i64 = 25_000;

fn looks_before_kept() -> u32 {
    1
}

/// Who an event's other player was before the owner named it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoName {
    pub event_id: u32,
    pub detail: Option<String>,
    pub team: Option<String>,
}

/// Bump when saved reports need something from `sum_up` they lack. What their
/// rounds say never changes with it: a new way of reading rounds reaches a
/// saved game only by reading its recording again, which the owner asks for.
pub const LOGIC_VERSION: u32 = 25;

/// A game played without a scoreboard in sight.
const NO_BOARD: &str = "No scoreboard was read this game, so stats come from screen detection only.";

/// What the boards of a game say about the name set in Settings.
enum BoardName {
    Set,
    Other(String),
    Unknown,
}

impl Session {
    pub fn new(started_ms: i64, player_name: &str) -> Self {
        let id = chrono::DateTime::from_timestamp_millis(started_ms)
            .map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d_%H-%M-%S").to_string())
            .unwrap_or_else(|| started_ms.to_string());
        Self {
            schema: SCHEMA,
            id,
            started_ms,
            ended_ms: None,
            mode: None,
            private: false,
            no_stats: false,
            tournament: false,
            result: None,
            player_name: player_name.to_string(),
            matches: Vec::new(),
            chunks: Vec::new(),
            footage_deleted: false,
            may_shrink: false,
            kept: false,
            watched: false,
            marks: Vec::new(),
            called: Vec::new(),
            read_problem: None,
            read_again: false,
            voices: None,
            beats: Vec::new(),
            openings: Vec::new(),
            paybacks: Vec::new(),
            own_tries: Vec::new(),
            stage: None,
            loadouts: None,
            unread: Vec::new(),
            unread_parts: Vec::new(),
            hud_problem: None,
            mic: None,
            aligned: 0,
            art: 0,
            results: 0,
            rounds: 0,
            looks: 0,
            banners: 0,
            reads: 0,
            auto_names: Vec::new(),
            death_banners: Vec::new(),
            round_reading_off: false,
            overview: None,
            cards: Vec::new(),
            board_at: Vec::new(),
            totals: Stats::default(),
            notes: Vec::new(),
            next_event_id: 1,
            team_colours: Default::default(),
            map: None,
            ranked: None,
            logic: LOGIC_VERSION,
            clock_marks: Vec::new(),
            layout: None,
            drawn: Vec::new(),
        }
    }

    /// A saved report reaches this version of the app: its record and totals
    /// are brought up to date, its rounds stay as they were read. `seams`:
    /// where halves of one game were just put together (when the later one
    /// began): only the round across a seam is worked out, from what both
    /// halves have of it.
    pub fn bring_up_to_date(&mut self, seams: &[i64]) {
        self.overview_was_all_rounds();
        if seams.is_empty() {
            self.sum_up();
        } else {
            if self.rounds > 0 {
                // Which round is which, before its unread parts are named.
                self.settle_record();
                crate::postmatch::note_unread_joined(self);
            }
            // The overview at the end counts every round: what it leaves for
            // the last one is worked out again with the earlier half there.
            let last = self.overview.as_ref().and(self.matches.last()).map(|m| m.started_ms);
            self.work_out(|m| last == Some(m.started_ms) || seams.iter().any(|&t| m.started_ms < t && m.ended_ms.is_none_or(|e| e >= t)));
            // The halves settled their players' names apart.
            self.unify_players();
        }
        self.logic = LOGIC_VERSION;
    }

    /// The app closed in the middle of this game: it ends at the last thing
    /// it saw or has footage of. Only the round still open is worked out; the ones before it
    /// were finished.
    pub fn close_interrupted(&mut self) {
        let last = self
            .matches
            .iter()
            .flat_map(|m| m.ended_ms.into_iter().chain(m.events.iter().map(|e| e.t_ms)).chain(std::iter::once(m.started_ms)))
            .chain(self.chunks.iter().map(|c| c.end_ms))
            .max()
            .unwrap_or(self.started_ms);
        let mut open: Vec<i64> = Vec::new();
        for m in self.matches.iter_mut().filter(|m| m.ended_ms.is_none()) {
            m.ended_ms = Some(last.max(m.started_ms));
            open.push(m.started_ms);
        }
        self.ended_ms = Some(last);
        self.notes.push("Recovered after the app closed unexpectedly.".into());
        self.work_out(|m| open.contains(&m.started_ms));
    }

    /// Work out some rounds, the others already are.
    fn work_out(&mut self, which: impl Fn(&Match) -> bool) {
        self.tidy_rounds();
        self.settle_record();
        self.interpret_rounds(which);
        self.add_up();
    }

    /// A results screen's numbers joined the report. Rounds still being
    /// played or still to be read go by the board, so they are worked out
    /// again; a round already read stays as it was read.
    fn results_screen_joined(&mut self) {
        if self.ended_ms.is_none() || self.rounds_to_come() {
            self.recompute();
        } else {
            self.sum_up();
        }
    }

    pub fn active_match_mut(&mut self) -> Option<&mut Match> {
        self.matches.last_mut().filter(|m| m.ended_ms.is_none())
    }

    /// Footage window this session needs.
    pub fn footage_window(&self) -> (i64, i64) {
        let end = self.ended_ms.unwrap_or(i64::MAX / 2);
        // The results screens (banner with the map, placement, new RS) come
        // up to a few minutes after the end: keep them for reading later.
        (self.started_ms - 30_000, end + 3 * 60_000)
    }

    /// The part of that footage that is this game: what the replay plays and
    /// an export holds. To the last thing the report lists, then the summary
    /// and rank screens. What was recorded after them, for the reader, is the
    /// menu and the next game. None: it isn't over.
    pub fn span(&self) -> Option<(i64, i64)> {
        let end = self.ended_ms?;
        let last = self.matches.iter().flat_map(|m| {
            let mine = m.events.iter().map(|e| e.t_ms).chain(m.kills.iter().map(|k| k.t_ms));
            mine.chain(m.objectives.iter().map(|o| o.t_ms)).chain(m.lobby.events.iter().map(|e| e.t_ms))
        });
        let show = self.stage.as_ref().and_then(|x| x.intros.first()).map_or(i64::MAX, |own| own.from_ms - SHOW_MS);
        Some(((self.started_ms - SHOWN_BEFORE_MS).min(show), last.fold(end, i64::max) + SHOWN_AFTER_MS))
    }

    /// Work the whole report out from its reads, with today's rules: what the
    /// rounds hold, then `sum_up`. Only for the game being played and the
    /// after-game read (tests/finished_rounds_stay.rs): on a round already
    /// read it would put today's rules over what was read then.
    pub fn recompute(&mut self) {
        self.tidy_rounds();
        self.settle_record();
        self.interpret_rounds(|_| true);
        self.unify_players();
        self.add_up();
    }

    /// Bring the game's record and totals up to date with what its rounds
    /// say, without touching what they say: the round labels, the ranked
    /// result, the mode and map, the totals. For everything done to a report
    /// after its rounds were read.
    pub fn sum_up(&mut self) {
        self.settle_record();
        self.add_up();
    }

    /// The game's result, for a player who leaves before the end screens. Quick
    /// Cash goes to the first team with $20,000, a tournament's final to the first
    /// with $50,000 (thefinals.wiki): who that is stands on the cash panel. Before
    /// that nobody has won, and the result is not known.
    fn settle_result(&mut self) {
        let unknown = |k: Option<EndKind>| matches!(k, None | Some(EndKind::Generic));
        let Some(m) = self.matches.last_mut() else { return };
        // The QUALIFIED of an earlier round says nothing about the last one.
        if self.result == Some(EndKind::Advance) && unknown(m.end_kind) {
            self.result = m.end_kind;
        }
        let wins = match self.mode.as_deref() {
            Some("Quick Cash") => QUICK_CASH_WINS,
            // Two teams: a knockout round recorded in two parts can get the label too.
            _ if self.tournament && m.label == "Final Round" && m.cash.teams.len() == 2 => FINAL_WINS,
            _ => return,
        };
        if !unknown(self.result) || m.ended_ms.is_none() {
            return;
        }
        let Some(first) = m.cash.teams.iter().filter_map(|t| Some((t.at.iter().find(|a| a.cash >= wins)?.t_ms, &t.team))).min() else { return };
        let won = if first.1 == crate::lobby::OWN_SLOT { EndKind::Victory } else { EndKind::Out };
        self.result = Some(won);
        if unknown(m.end_kind) {
            m.end_kind = Some(won);
        }
    }

    fn tidy_rounds(&mut self) {
        if never_tournament(self.mode.as_deref()) {
            self.tournament = false;
        }
        // A short "round" with none of your events right after a game-ending
        // result (WINNERS, eliminated) is the results and summary screens read
        // as play: fold its reads back into the real match.
        while self.matches.len() > 1 {
            let n = self.matches.len();
            let (prev, last) = (&self.matches[n - 2], &self.matches[n - 1]);
            let dur = last.ended_ms.unwrap_or(i64::MAX / 2) - last.started_ms;
            let game_over = matches!(prev.end_kind, Some(EndKind::Victory) | Some(EndKind::Out)) || (!self.tournament && prev.end_kind.is_some());
            if !(game_over && last.events.is_empty() && dur < 90_000) {
                break;
            }
            let last = self.matches.pop().unwrap();
            let prev = self.matches.last_mut().unwrap();
            prev.kills.extend(last.kills);
            prev.roster_reads.extend(last.roster_reads);
            prev.chat.extend(last.chat);
            prev.own_wipes.extend(last.own_wipes);
            prev.popup_heads.extend(last.popup_heads);
            prev.objectives.extend(last.objectives);
            prev.awards.extend(last.awards);
            prev.steals.extend(last.steals);
            prev.through_by = last.through_by;
            prev.cash.extend(last.cash);
            crate::plates::extend(&mut prev.plates, last.plates);
            prev.health.extend(last.health);
            prev.scoreboards.extend(last.scoreboards);
            prev.scoreboards.sort_by_key(|x| x.t_ms);
            if prev.map.is_none() {
                prev.map = last.map;
            }
        }
        // A "match" under 30 s that never ended and has none of your events is
        // a results or bracket screen between rounds read as play (Bernal
        // ranked, 2026-12-03): its reads go to the round before it.
        let mut i = 1;
        while i < self.matches.len() {
            let m = &self.matches[i];
            let short = m.ended_ms.is_some_and(|e| e - m.started_ms < 30_000);
            if short && m.events.is_empty() && m.end_kind.is_none() {
                let junk = self.matches.remove(i);
                let prev = &mut self.matches[i - 1];
                prev.scoreboards.extend(junk.scoreboards);
                prev.scoreboards.sort_by_key(|x| x.t_ms);
                prev.roster_reads.extend(junk.roster_reads);
                prev.chat.extend(junk.chat);
            } else {
                i += 1;
            }
        }
        // Drop empty in-between "matches" (a banner or results screen between
        // rounds): no time, nothing recorded.
        if self.matches.len() > 1 {
            self.matches.retain(|m| {
                let dur = m.ended_ms.map(|e| e - m.started_ms).unwrap_or(i64::MAX);
                dur >= 30_000 || !m.events.is_empty() || !m.scoreboards.is_empty() || !m.roster_reads.is_empty()
            });
            for (i, m) in self.matches.iter_mut().enumerate() {
                m.index = i as u32 + 1;
            }
        }
        self.move_next_round_boards();
    }

    /// What the game was: labels and the ranked result.
    fn settle_record(&mut self) {
        if never_tournament(self.mode.as_deref()) {
            self.tournament = false;
        }
        // "Tournament" is only what the bracket says. The RS a place pays and
        // your RS on the scoreboard are shown in ranked ones alone.
        let rs_seen = self.ranked.as_ref().is_some_and(|r| r.table.iter().flatten().count() >= 4 || r.own_total && r.rs_before.is_some());
        if rs_seen && self.tournament && self.mode.as_deref().is_none_or(|m| m == "Tournament") {
            self.mode = Some("Ranked".into());
        }
        // Ranked tournaments: Knockout Round 1, Knockout Round 2, Final Round.
        // (Round headers can't be read reliably; the bracket screen shows all
        // three, so labels follow the order of rounds played.)
        let ranked_mode = self.mode.as_deref().map(|m| m.to_ascii_lowercase().contains("ranked")).unwrap_or(false);
        if ranked_mode {
            let standing = self.ranked_standing();
            let r = self.ranked.get_or_insert_with(Default::default);
            r.placement_standing = standing;
            // Tables saved before a missed row could be left empty: five rows
            // read were stored as 1, 2, 3, 4, 5-6. Work out where the gap was.
            if r.table.len() == 6 && r.table[4] == r.table[5] {
                let v: Vec<i32> = r.table[..5].iter().flatten().copied().collect();
                if v.len() == 5 {
                    let rows = crate::detector::table_rows(&v);
                    r.table = vec![rows[0], rows[1], rows[2], rows[3], rows[4], rows[4], rows[5], rows[5]];
                }
            }
            r.reconcile();
        } else if self.ranked.as_ref().is_some_and(|r| r.table.is_empty() && r.placement_read.is_none() && r.rs_before.is_none() && r.rs_after_read.is_none()) {
            // Taken for ranked from a menu reading, but it wasn't.
            self.ranked = None;
        }
        // The first one recorded isn't always the first one played.
        let (_, missed) = self.place_and_missed();
        if self.matches.len() + missed <= 3 && (ranked_mode || missed > 0) {
            const LABELS: [&str; 3] = ["Knockout Round 1", "Knockout Round 2", "Final Round"];
            for (m, label) in self.matches.iter_mut().zip(&LABELS[missed..]) {
                m.label = label.to_string();
            }
        }
        self.number_rounds();
        self.settle_result(); // it goes by the last round's label
    }

    /// No round has the number of one before it. Also for reports saved when
    /// the bracket could name one so (Galaxy Estates, 2026-12-24: round 1 twice).
    pub fn number_rounds(&mut self) {
        for i in 0..self.matches.len() {
            let (before, on) = self.matches.split_at_mut(i);
            let (next, label) = (next_number(before), &mut on[0].label);
            // "Match 2" is only a count; a round's own number may be further on.
            let wrong = |kind: &str| label.strip_prefix(kind).and_then(|n| n.parse::<u32>().ok()).filter(|&n| n < next || kind == "Match " && n > next);
            if let Some(kind) = ["Match ", "Round "].into_iter().find(|k| wrong(k).is_some()) {
                *label = format!("{kind}{next}");
            }
        }
    }

    /// The final place in a tournament, and how many of its rounds were over
    /// before the recording began: the place says which round the last one
    /// was. A place that doesn't allow the rounds there are was misread.
    pub fn place_and_missed(&self) -> (Option<u32>, usize) {
        let last = self.matches.len().saturating_sub(1);
        match self.final_place().filter(|_| self.tournament && !self.matches.is_empty()) {
            Some(p) => match (match p { 1 | 2 => 2usize, 3 | 4 => 1, _ => 0 }).checked_sub(last) {
                Some(missed) => (Some(p), missed),
                None => (None, 0),
            },
            None => (None, 0),
        }
    }

    /// The place: as worked out for a ranked game, else as the last round's
    /// end said it ("3 place in the tournament").
    fn final_place(&self) -> Option<u32> {
        if let Some(p) = self.ranked.as_ref().and_then(|r| r.placement) {
            return Some(p);
        }
        if self.result == Some(EndKind::Victory) {
            return Some(1);
        }
        let text = self.matches.last()?.end_text.as_deref()?;
        let (n, _) = text.split_once(" place")?;
        n.rsplit(' ').next()?.parse().ok().filter(|p| (1..=8).contains(p))
    }

    /// Nobody knows its numbers: it is still being played, or its recording is
    /// still to be read or couldn't be.
    pub fn unread_numbers(&self) -> bool {
        self.ended_ms.is_none() || self.rounds_to_come()
    }

    /// The rounds' kill feed and boards are still to be read from the
    /// recording: until then the board's numbers are all there is.
    pub fn rounds_to_come(&self) -> bool {
        self.round_reading_off && self.rounds == 0
    }

    /// The name you play under. The one set in Settings, unless the boards say
    /// you go by another: your row (the white one) read as one name on three or
    /// more boards, and never as anything like the one set. On fewer the feed has
    /// to agree: it names that player three times or more, and nobody like the
    /// one set (someone who hardly opens the board, and typed his name on Discord).
    fn name_in_game(&self) -> String {
        match self.name_on_boards() {
            BoardName::Other(name) => {
                log::info!("your row on the board has another name than Settings: that is you in this game");
                name
            }
            _ => crate::text::strip_tag(&self.player_name).trim().to_string(),
        }
    }

    /// The name you had in this game, where the boards say it: the one that was
    /// set in Settings then, or another. Home asks about another one.
    pub fn name_seen(&self) -> Option<String> {
        match self.name_on_boards() {
            BoardName::Set => Some(self.player_name.clone()),
            BoardName::Other(name) => {
                // The board writes capitals; the walk-out writes it as you do.
                let key = |n: &str| crate::text::fold_confusables(&crate::text::norm_alnum(n));
                let drawn = self.matches.iter().rev().flat_map(|m| &m.lobby.players).find(|p| p.is_player && key(&p.name) == key(&name));
                Some(drawn.map_or(name, |p| p.name.clone()))
            }
            BoardName::Unknown => None,
        }
    }

    fn name_on_boards(&self) -> BoardName {
        use crate::text::{fold_confusables, name_similarity, norm_alnum, strip_tag};
        let set = strip_tag(&self.player_name).trim();
        let boards = || self.matches.iter().flat_map(|m| &m.roster_reads).flat_map(|r| &r.rows);
        let tags: Vec<&String> = boards().filter_map(|r| r.tag.as_ref()).collect();
        let mut reads: std::collections::BTreeMap<String, Vec<&str>> = Default::default();
        for r in boards().filter(|r| r.own && r.cells) {
            let n = norm_alnum(&r.name);
            if name_similarity(&r.name, set) >= 0.5 {
                return BoardName::Set;
            }
            if tags.iter().any(|t| t.eq_ignore_ascii_case(&n)) {
                return BoardName::Unknown;
            }
            reads.entry(fold_confusables(&n)).or_default().push(&r.name);
        }
        match reads.into_values().max_by_key(|v| v.len()) {
            Some(v) if v.len() >= 3 || self.feed_knows(v[0], set) => {
                // Its most frequent spelling.
                let name = v.iter().max_by_key(|n| (v.iter().filter(|x| x == n).count(), std::cmp::Reverse(**n))).unwrap();
                BoardName::Other(name.to_string())
            }
            _ => BoardName::Unknown,
        }
    }

    /// The same report with your numbers as the scoreboard has them (`Match::number`),
    /// for the pages. Never saved: what was found and what the board says stay apart there.
    pub fn by_the_board(mut self) -> Session {
        for m in &mut self.matches {
            for stat in YOURS {
                let n = m.number(stat);
                let (now, all) = (m.stats.yours(stat), self.totals.yours(stat));
                *all += n - *now;
                *now = n;
                if let Some(row) = m.lobby.players.iter_mut().find(|p| p.is_player).and_then(|p| p.stats.as_mut()).filter(|r| r.get(stat).is_some()) {
                    row.set(stat, n);
                }
            }
        }
        self
    }

    /// The feed names this player three times or more, and never one like `other`.
    fn feed_knows(&self, name: &str, other: &str) -> bool {
        use crate::text::{fold_confusables, name_similarity, norm_alnum};
        let key = |n: &str| fold_confusables(&norm_alnum(n));
        let sides = || self.matches.iter().flat_map(|m| &m.kills).flat_map(|k| [&k.killer_raw, &k.victim_raw]);
        sides().filter(|n| key(n) == key(name)).count() >= 3 && !sides().any(|n| name_similarity(n, other) >= 0.7)
    }

    /// The rounds before the last, one number of theirs together: what was
    /// found and what the scoreboard says was missed. Nothing missed there may
    /// look missed in the last round.
    fn before_last(&self, stat: &str, found: impl Fn(&Stats) -> i64) -> i64 {
        let prev = self.matches.split_last().map_or(&[][..], |x| x.1);
        prev.iter().map(|m| found(&m.stats) + m.stats.board_check.iter().filter(|g| g.stat == stat).map(|g| g.diff).sum::<i64>()).sum()
    }

    /// Reports from before the overview was kept (up to 2026-12-23): where it
    /// was read before the rounds were, all of it was taken for the last
    /// round's, which then seemed to miss what the rounds before it have.
    fn overview_was_all_rounds(&mut self) {
        if self.overview.is_some() || !self.tournament || self.matches.len() < 2 {
            return;
        }
        let before = [
            ("elims", self.before_last("elims", |s| s.elims)),
            ("deaths", self.before_last("deaths", |s| s.deaths)),
            ("revives", self.before_last("revives", |s| s.revives)),
        ];
        let Some(m) = self.matches.last_mut() else { return };
        let Some(end) = m.scoreboards.iter_mut().find(|x| x.final_screen) else { return };
        let gap = |stat: &str| m.stats.board_check.iter().filter(|g| g.stat == stat && g.to_ms == end.t_ms).map(|g| g.diff).sum::<i64>();
        let read: Vec<_> = before.into_iter().filter(|(k, _)| end.row.get(k).is_some()).collect();
        // Every number of it is off by exactly those rounds: no chance.
        if read.iter().all(|&(_, n)| n == 0) || !read.iter().all(|(k, n)| gap(k) == *n) {
            return;
        }
        for (k, n) in &read {
            let left = end.row.get(k).map_or(0, |v| v - n);
            end.row.set(k, left);
        }
        let at = end.t_ms;
        m.stats.board_check.retain(|g| g.to_ms != at || !read.iter().any(|(k, _)| *k == g.stat));
    }

    /// What the overview's totals leave for the last round: them, less the
    /// rounds before it. None where one of those wasn't recorded or had no
    /// scoreboard to go by, or counts more than all of them together.
    fn overview_less_rounds(&self, total: &ScoreRow) -> Option<ScoreRow> {
        let prev = self.matches.split_last()?.1;
        if self.place_and_missed().1 > 0 || !prev.iter().all(|m| m.stats.calibrated) {
            return None;
        }
        let mut r = ScoreRow::default();
        for (f, before) in [
            ("elims", Some(self.before_last("elims", |s| s.elims))),
            ("deaths", Some(self.before_last("deaths", |s| s.deaths))),
            ("revives", Some(self.before_last("revives", |s| s.revives))),
            ("support", prev.iter().map(|m| m.stats.support).sum::<Option<i64>>()),
            ("objective", prev.iter().map(|m| m.stats.objective).sum()),
        ] {
            if let (Some(total), Some(b)) = (total.get(f), before) {
                if total < b {
                    return None;
                }
                r.set(f, total - b);
            }
        }
        Some(r)
    }

    /// The overview's part of the last round's final board, worked out again.
    /// What the scoreboard tab said (`Signal::FinalBoard`) stays.
    fn last_round_from_overview(&mut self) {
        let Some(seen) = self.overview.clone() else { return };
        let left = self.overview_less_rounds(&seen.row).unwrap_or_default();
        let Some(m) = self.matches.last_mut() else { return };
        let was = m.scoreboards.iter().find(|x| x.final_screen).cloned();
        m.scoreboards.retain(|x| !x.final_screen);
        let mut row = was.as_ref().map(|x| x.row.clone()).unwrap_or_default();
        let part = |total: Option<i64>, left: Option<i64>, now: Option<i64>| if total.is_some() { left } else { now };
        row.elims = part(seen.row.elims, left.elims, row.elims);
        row.deaths = part(seen.row.deaths, left.deaths, row.deaths);
        row.revives = part(seen.row.revives, left.revives, row.revives);
        row.support = part(seen.row.support, left.support, row.support);
        row.objective = part(seen.row.objective, left.objective, row.objective);
        if row != ScoreRow::default() {
            m.scoreboards.push(ScoreSnapshot { t_ms: was.map_or(seen.t_ms, |x| x.t_ms.min(seen.t_ms)), row, rejected: false, final_screen: true });
            m.scoreboards.sort_by_key(|x| x.t_ms);
        }
    }

    /// Keep a picture's read of your card. False when it isn't this game's (the
    /// card comes after the last round) or it is there already.
    fn keep_card(&mut self, t: i64, row: &ScoreRow) -> bool {
        if !self.matches.last().is_some_and(|m| t >= m.started_ms) || self.cards.iter().any(|c| c.0 == t) {
            return false;
        }
        self.cards.push((t, row.clone()));
        self.cards.sort_by_key(|c| c.0);
        true
    }

    /// What your card said of one of your scores: over every round, and in the
    /// last one, where the rounds before it are known to their end. It is what
    /// most pictures read, and never less than the scoreboards had: one less is
    /// a misread. None with a round missing: the card counts that one too.
    fn card_score(&self, stat: &str) -> Option<(i64, Option<i64>)> {
        let (last, prev) = self.matches.split_last()?;
        match self.place_and_missed() {
            (Some(_), 0) => {}
            (None, _) if !self.tournament => {}
            _ => return None,
        }
        let mut said: std::collections::BTreeMap<i64, usize> = Default::default();
        for n in self.cards.iter().filter(|c| c.0 >= last.started_ms).filter_map(|c| c.1.get(stat)) {
            *said.entry(n).or_default() += 1;
        }
        let most = *said.values().max()?;
        let mut top = said.iter().filter(|(_, n)| **n == most).map(|(v, _)| *v);
        let total = top.next().filter(|_| top.next().is_none())?;
        let before: i64 = prev.iter().filter_map(|m| m.stats.score(stat)).sum();
        if total < before + calibrate::last_score(last, stat).map_or(0, |(_, n)| n) {
            return None;
        }
        let known = prev.iter().all(|m| m.stats.score(stat).is_some() && old_score(m, stat).is_none());
        Some((total, known.then_some(total - before)))
    }

    /// When a round's score is from, where that was before the round was over
    /// and the end screens didn't say more: what was scored after it isn't in
    /// the number. None: it is the final one, or there is none.
    pub fn score_as_of(&self, round: usize, stat: &str) -> Option<i64> {
        let at = old_score(self.matches.get(round)?, stat)?;
        let on_card = round + 1 == self.matches.len() && self.card_score(stat).is_some_and(|(_, last)| last.is_some());
        (!on_card).then_some(at)
    }

    /// The same of the whole game's.
    pub fn total_is_old(&self, stat: &str) -> bool {
        self.card_score(stat).is_none() && (0..self.matches.len()).any(|i| self.score_as_of(i, stat).is_some())
    }

    /// Say what the rounds' reads mean: names, teams, what counts and what
    /// was read twice, the numbers, the board's notes.
    fn interpret_rounds(&mut self, which: impl Fn(&Match) -> bool) {
        // Board gaps (what the board counts that nothing read found) are
        // only looked at once the footage read of the rounds has run: before
        // it, the rounds' events aren't in yet (Nozomi 2026-12-04 21:11).
        // Older games read live in rounds have no such read to wait for.
        let board_gaps = !self.rounds_to_come();
        let you = self.name_in_game();
        let no_revives = self.mode.as_deref().is_some_and(|m| m.to_ascii_lowercase().contains("deathmatch"));
        let missed = self.place_and_missed().1;
        let tags = crate::clubtags::ClubTags::of(&self.matches, &you);
        let wanted: Vec<usize> = self.matches.iter().enumerate().filter(|(_, m)| which(m)).map(|(i, _)| i).collect();
        for i in wanted {
            if i + 1 == self.matches.len() {
                self.last_round_from_overview();
            }
            // The death banners, once the footage was checked for them.
            let banners = (self.banners > 0).then_some(self.death_banners.as_slice());
            let m = &mut self.matches[i];
            // Whoever a death named when the owner said it was right.
            let right: Vec<(u32, String)> = m.events.iter().filter(|e| e.kind == EventKind::Death && e.user_locked && e.user_who.is_none() && e.source != Source::Manual).filter_map(|e| Some((e.id, e.detail.clone()?))).collect();
            // Older reports stored a duplicate death as removed, over the
            // killer's name: put it back so it's worked out again. So is a
            // revive that got no credit.
            for e in &mut m.events {
                if e.status == EventStatus::Removed && !e.user_locked && matches!(e.detail.as_deref(), Some("Same death read twice" | lobby::NO_CREDIT)) {
                    e.status = EventStatus::Unverified;
                    e.detail = e.raw_detail.clone();
                }
            }
            // Worked out again below.
            m.kills.retain(|k| !k.from_death_screen);
            calibrate::recalibrate_with(m, board_gaps);
            let head_names = lobby::rebuild_in(m, &you, no_revives, &tags);
            reconcile_with_killfeed(m, &mut self.next_event_id, board_gaps, banners, &self.unread);
            for (id, who) in right {
                // (A name can be spelled better by now.)
                let same = |p: &&lobby::LobbyPlayer| crate::text::norm_alnum(&p.name) == crate::text::norm_alnum(&who);
                if let (Some(e), Some(p)) = (m.events.iter_mut().find(|e| e.id == id), m.lobby.players.iter().find(same)) {
                    (e.detail, e.team) = (Some(p.name.clone()), p.team.clone());
                }
            }
            join_pop_ups(m, &head_names);
            lines_from_death_screens(m);
            // The lobby pass can drop misreads (a revive read as an elim):
            // count again without them.
            calibrate::recalibrate_with(m, board_gaps);
            own_row_from_stats(m);
            let whole = calibrate::recorded_whole(m, self.tournament.then_some(missed + i), self.mode.as_deref(), &self.unread);
            calibrate::mates_after_board(m, whole, no_revives);
        }
    }

    /// The mode and map the rounds show, and the game's totals.
    fn add_up(&mut self) {
        // The practice range has your health and weapons on screen like a game, but
        // no name, and its clock counts down from 30:00 (2026-12-27 17:43). Quick
        // Cash has the longest of the others, 18:00. The settings opened in it leave words that look
        // like players, so those say nothing.
        if self.mode.is_none() && in_the_range(self) {
            self.mode = Some("Practice Range".into());
        }
        // The mode is read from the loading screen or the results screens;
        // when both were missed, a single round with three teams can only be
        // Quick Cash (Bank It and tournaments have four, others two).
        if self.mode.is_none() && !self.tournament && self.ranked.is_none() && self.matches.len() == 1 && self.matches[0].ended_ms.is_some() && self.matches[0].lobby.teams.len() == 3 {
            self.mode = Some("Quick Cash".into());
        }
        if self.map.is_none() {
            self.map = self.matches.iter().find_map(|m| m.map.clone());
        }
        // Recording that began after the match did: what the first scoreboard
        // shows that the recording didn't see happened before it started.
        if self.joined_late_ms().is_some() {
            let m = &mut self.matches[0];
            let first = m.scoreboards.iter().filter(|r| !r.rejected).map(|r| r.t_ms).min();
            for g in m.stats.board_check.iter_mut().filter(|g| g.diff > 0 && Some(g.to_ms) == first) {
                g.before_recording = true;
            }
        }
        // Team colours are fixed in the game; the UI uses its own palette.
        self.team_colours.clear();
        let mut t = Stats::default();
        for m in &self.matches {
            t.elims += m.stats.elims;
            t.deaths += m.stats.deaths;
            t.assists += m.stats.assists;
            t.revives += m.stats.revives;
            t.ocr_elims += m.stats.ocr_elims;
            t.ocr_deaths += m.stats.ocr_deaths;
            t.scoreboard_reads += m.stats.scoreboard_reads;
            t.calibrated |= m.stats.calibrated;
        }
        // One picture of the card can be misread, and the next ones say so: what
        // it put into the last round goes out again.
        if let Some(m) = self.matches.last_mut() {
            for stat in SCORES {
                if self.cards.iter().any(|c| c.0 >= m.started_ms && c.1.get(stat).is_some()) {
                    m.stats.set_score(stat, calibrate::last_score(m, stat).map(|(_, n)| n));
                }
            }
        }
        // Of the whole game only when every round has them.
        let whole = |of: fn(&Stats) -> Option<i64>| self.matches.iter().map(|m| of(&m.stats)).sum::<Option<i64>>().filter(|_| !self.matches.is_empty());
        (t.combat, t.support, t.objective) = (whole(|s| s.combat), whole(|s| s.support), whole(|s| s.objective));
        // The end screen's card has them to the last second.
        for stat in SCORES {
            let Some((total, last)) = self.card_score(stat) else { continue };
            t.set_score(stat, Some(total));
            if let (Some(_), Some(m)) = (last, self.matches.last_mut()) {
                m.stats.set_score(stat, last);
            }
        }
        // Said when the game ended: the boards are read from its recording.
        if self.matches.iter().any(|m| !m.scoreboards.is_empty()) {
            self.notes.retain(|n| n != NO_BOARD);
        }
        // Cash is per round; the session figure is the last round's team cash.
        t.team_cash = self.matches.iter().rev().find_map(|m| m.stats.team_cash);
        self.totals = t;
    }

    /// Where your team finished the ranked round it went out in, by cash:
    /// knockout round 1 (3rd/4th -> 5th-6th/7th-8th), round 2 (3rd/4th), the
    /// final (1st/2nd). Only with every team's cash read and an end seen.
    fn ranked_standing(&self) -> Option<u32> {
        let m = self.matches.last()?;
        m.ended_ms?;
        let teams = &m.lobby.teams;
        let expected = match self.matches.len() { 1 | 2 => 4, 3 => 2, _ => return None };
        if teams.len() != expected || teams.iter().any(|t| t.cash.is_none()) {
            return None;
        }
        let own = teams.iter().find(|t| t.own)?.cash?;
        if teams.iter().filter(|t| !t.own).any(|t| t.cash == Some(own)) {
            return None; // tied: the game breaks it some other way
        }
        let rank = 1 + teams.iter().filter(|t| !t.own && t.cash.unwrap_or(0) > own).count() as u32;
        match (self.matches.len(), rank) {
            (1, 3) => Some(5),
            (1, 4) => Some(7),
            (2, 3) | (2, 4) => Some(rank),
            (3, r) => Some(r),
            _ => None, // top 2 of a knockout round went through
        }
    }

    /// The next round's scoreboard can come up before its start is seen
    /// (Las Vegas ranked, 2026-12-02: round 1 ended at 11:33, round 2's
    /// board was read from 12:55, its start seen at 12:59). A board read
    /// after a round ended that shows two or more people none of that round's
    /// boards had is the next round's: nobody joins a round that's over.
    fn move_next_round_boards(&mut self) {
        use crate::text::name_similarity;
        for i in 0..self.matches.len().saturating_sub(1) {
            let Some(end) = self.matches[i].ended_ms else { continue };
            let known: Vec<String> = self.matches[i].roster_reads.iter().filter(|r| r.t_ms <= end).flat_map(|r| r.rows.iter().filter(|x| !x.own).map(|x| x.name.clone())).collect();
            if known.is_empty() {
                continue;
            }
            let (keep, moved): (Vec<_>, Vec<_>) = std::mem::take(&mut self.matches[i].roster_reads).into_iter().partition(|r| {
                r.t_ms <= end || r.rows.iter().filter(|x| !x.own && crate::text::norm_alnum(&x.name).len() >= 3 && !known.iter().any(|k| name_similarity(k, &x.name) >= 0.75)).count() < 2
            });
            self.matches[i].roster_reads = keep;
            if !moved.is_empty() {
                let next = &mut self.matches[i + 1];
                next.roster_reads.extend(moved);
                next.roster_reads.sort_by_key(|r| r.t_ms);
            }
        }
    }

    /// The same player across rounds: one spelling everywhere, and, where
    /// builds can't change mid-game (ranked, Cashout, World Tour), one build.
    /// Spelling and casing are settled apart: the letters as the lobby
    /// settled them, the casing from every mixed-case read of the name in
    /// the game (killfeed, death screen, chat), else title case
    /// (`text::display_casing`). Casing is display only.
    fn unify_players(&mut self) {
        // Sorted maps: equal counts settle the same way on every rebuild.
        use std::collections::BTreeMap;
        // OCR swaps 0/O, 1/l/I and 5/S: compare names with those folded.
        let key = |n: &str| {
            crate::text::norm_alnum(n)
                .to_lowercase()
                .chars()
                .map(|c| match c {
                    '0' => 'o',
                    '1' | 'i' => 'l',
                    '5' => 's',
                    c => c,
                })
                .collect::<String>()
        };
        let mut spellings: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
        // The spelling the lobby settled on (it weighs board and killfeed
        // reads letter by letter) beats a merely frequent misread.
        let mut chosen: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
        let mut builds: BTreeMap<String, BTreeMap<char, usize>> = BTreeMap::new();
        // The scoreboard's reads of each spelling (it writes in capitals).
        let mut on_board: BTreeMap<String, usize> = BTreeMap::new();
        // And the names whose look-alike letters it told by their shape.
        let mut drawn: BTreeMap<String, usize> = BTreeMap::new();
        for m in &self.matches {
            for r in m.roster_reads.iter().flat_map(|r| &r.rows) {
                *on_board.entry(r.name.to_uppercase()).or_default() += 1;
                if let Some(d) = r.drawn.as_ref().filter(|d| !d.contains(crate::drawn::OPEN)) {
                    *drawn.entry(d.to_uppercase()).or_default() += 1;
                }
            }
            for p in &m.lobby.players {
                *chosen.entry(key(&p.name)).or_default().entry(p.name.clone()).or_default() += 1;
                for a in std::iter::once(&p.name).chain(p.aliases.iter()) {
                    if key(a) == key(&p.name) {
                        *spellings.entry(key(&p.name)).or_default().entry(a.clone()).or_default() += 1;
                    }
                }
                if let Some(b) = p.build {
                    *builds.entry(key(&p.name)).or_default().entry(b).or_default() += 1;
                }
            }
        }
        // Casing evidence: every read of a name in the game, weighted by how
        // far that kind of read is trusted.
        let mut casing: BTreeMap<String, Vec<(String, f32)>> = BTreeMap::new();
        for m in &self.matches {
            for k in &m.kills {
                for r in [&k.killer_raw, &k.victim_raw] {
                    casing.entry(key(r)).or_default().push((r.trim().to_string(), crate::text::KILL_FEED));
                }
            }
            for e in &m.events {
                if let Some(r) = e.raw_detail.as_ref().filter(|_| e.source == Source::DeathScreen) {
                    casing.entry(key(r)).or_default().push((r.trim().to_string(), 0.8));
                }
            }
            for c in &m.chat {
                casing.entry(key(&c.name_raw)).or_default().push((c.name_raw.trim().to_string(), 0.5));
            }
        }
        let me = key(&self.player_name);
        // Two players of one round whose names are the same but for look-alike
        // letters ("IlIlI" and "lllll"): each keeps his own.
        let two = |k: &String| self.matches.iter().any(|m| m.lobby.players.iter().filter(|p| key(&p.name) == *k).count() > 1);
        let best: BTreeMap<String, String> = spellings
            .into_iter()
            .filter(|(k, _)| !two(k))
            .filter_map(|(k, v)| {
                let mixed = |s: &str| s.chars().any(|c| c.is_lowercase()) && s.chars().any(|c| c.is_uppercase());
                let c = chosen.get(&k);
                let picked = |s: &str| c.and_then(|c| c.get(s)).copied().unwrap_or(0);
                let board = |s: &str| on_board.get(&s.to_uppercase()).copied().unwrap_or(0);
                // As drawn on the board's pictures (one can be wrong).
                let told = |s: &str| drawn.get(&s.to_uppercase()).copied().filter(|n| *n >= crate::drawn::PICTURES).unwrap_or(0);
                // Letters: the lobby's choice in most rounds, a round whose
                // board told them apart first. Equal: the spelling the board
                // read most, then the last in order.
                let pick = v.iter().max_by_key(|(s, n)| (told(s), picked(s), mixed(s), s.chars().any(|c| c.is_lowercase()), **n, board(s)))?.0.clone();
                // You keep the name as set in Settings.
                if !me.is_empty() && k == me {
                    return Some((k, pick));
                }
                let reads = casing.get(&k).map(|v| v.as_slice()).unwrap_or(&[]);
                Some((k, crate::text::display_casing(&pick, told(&pick) > 0, reads)))
            })
            .collect();
        let mut best = best;
        for (wrong, right) in self.one_player_two_spellings(&key) {
            if let Some(n) = best.get(&right).cloned() {
                best.insert(wrong, n);
            }
        }
        let fixed = self.mode.as_deref().map(|m| {
            let m = m.to_ascii_lowercase();
            (m.contains("rank") || m.contains("cashout") || m.contains("world tour")) && !m.contains("quick")
        }).unwrap_or(false);
        let rename = |n: &mut String| {
            if let Some(b) = best.get(&key(n)) {
                if b != n {
                    *n = b.clone();
                }
            }
        };
        for m in &mut self.matches {
            for p in &mut m.lobby.players {
                rename(&mut p.name);
                if fixed {
                    if let Some(v) = builds.get(&key(&p.name)) {
                        p.build = v.iter().max_by_key(|(_, n)| **n).map(|(c, _)| *c);
                    }
                }
            }
            for t in &mut m.lobby.teams {
                for n in &mut t.players {
                    rename(n);
                }
            }
            for k in &mut m.kills {
                if let Some(n) = k.killer.as_mut() {
                    rename(n);
                }
                if let Some(n) = k.victim.as_mut() {
                    rename(n);
                }
            }
            for e in &mut m.events {
                if let Some(n) = e.detail.as_mut() {
                    rename(n);
                }
            }
        }
        // A named killer or victim with no team: the team that name was seen
        // in this game, in this round's kill feed first, then the other
        // rounds' (Nozomi 21:11 Match 2, 8:16 and 10:03: My_mohitb_zumc17,
        // purple, never on the board; Monaco 18:54 Match 2, 10:40: JO).
        let seen = |m: &Match, n: &str| -> Vec<String> {
            let n = key(n);
            let mut v: Vec<String> = Vec::new();
            for k in &m.kills {
                if k.duplicate || k.team_wipe {
                    continue;
                }
                for (name, team) in [(&k.killer, &k.killer_team), (&k.victim, &k.victim_team)] {
                    if let (Some(a), Some(t)) = (name, team) {
                        if key(a) == n {
                            v.push(t.clone());
                        }
                    }
                }
            }
            v.extend(m.lobby.players.iter().filter(|p| key(&p.name) == n).filter_map(|p| p.team.clone()));
            v
        };
        let most = |v: Vec<String>| -> Option<String> {
            let mut c: Vec<(String, usize)> = Vec::new();
            for t in v {
                match c.iter_mut().find(|x| x.0 == t) {
                    Some(x) => x.1 += 1,
                    None => c.push((t, 1)),
                }
            }
            c.into_iter().max_by_key(|x| x.1).map(|x| x.0)
        };
        let mut found: Vec<(usize, usize, String)> = Vec::new();
        for (mi, m) in self.matches.iter().enumerate() {
            for (ei, e) in m.events.iter().enumerate() {
                let Some(n) = e.detail.as_deref().filter(|_| e.team.is_none() && matches!(e.kind, EventKind::Elim | EventKind::Death)) else { continue };
                if !me.is_empty() && key(n) == me {
                    continue;
                }
                let team = most(seen(m, n)).or_else(|| most(self.matches.iter().enumerate().filter(|(j, _)| *j != mi).flat_map(|(_, o)| seen(o, n)).collect()));
                // Never your own team: no friendly fire.
                if let Some(t) = team.filter(|t| t != lobby::OWN_SLOT) {
                    found.push((mi, ei, t));
                }
            }
        }
        for (mi, ei, t) in found {
            self.matches[mi].events[ei].team = Some(t);
        }
    }

    /// Names read wrong for a whole round: a player only the board showed there
    /// ("DZSKODW", Kyoto 2026-12-23 21:32 R1) is the one of the same team in
    /// other rounds nearly called that ("DZSkodx"), whom the kill feed, in
    /// another font, reads that way too. Never two who play in one round. As
    /// keys: the wrong one, the right one.
    fn one_player_two_spellings(&self, key: &dyn Fn(&str) -> String) -> Vec<(String, String)> {
        use std::collections::BTreeMap;
        const ALIKE: f32 = 0.85;
        // The name, its team in each round, and how often the feed read it.
        let mut all: BTreeMap<String, (String, BTreeMap<usize, Option<String>>, usize)> = BTreeMap::new();
        for (i, m) in self.matches.iter().enumerate() {
            for p in &m.lobby.players {
                all.entry(key(&p.name)).or_insert_with(|| (p.name.clone(), BTreeMap::new(), 0)).1.insert(i, p.team.clone());
            }
        }
        for n in self.matches.iter().flat_map(|m| &m.kills).flat_map(|k| [&k.killer_raw, &k.victim_raw]) {
            if let Some(a) = all.get_mut(&key(n)) {
                a.2 += 1;
            }
        }
        let team = |r: &BTreeMap<usize, Option<String>>| r.values().flatten().next().cloned();
        let mut out = Vec::new();
        for (wrong, (n, rounds, _)) in all.iter().filter(|(_, a)| a.2 == 0) {
            let mut like = all.iter().filter(|(_, (o, r, feed))| *feed > 0 && !r.keys().any(|i| rounds.contains_key(i)) && team(r).is_some() && team(r) == team(rounds) && crate::text::name_similarity(n, o) >= ALIKE);
            if let (Some((right, _)), None) = (like.next(), like.next()) {
                out.push((wrong.clone(), right.clone()));
            }
        }
        out
    }

    fn push_event(&mut self, match_idx: usize, t_ms: i64, kind: EventKind, detail: Option<String>, source: Source, confidence: f32) {
        let id = self.next_event_id;
        self.next_event_id += 1;
        let m = &mut self.matches[match_idx];
        // An assist's or a revive's name is worked out anew each time from
        // what was read.
        let raw_detail = if matches!(kind, EventKind::Assist | EventKind::Revive) { detail.clone() } else { None };
        m.events.push(Event { id, t_ms, kind, detail, raw_detail, team: None, source, confidence, status: EventStatus::Unverified, range_start_ms: None, user_locked: false, user_who: None });
        m.events.sort_by_key(|e| e.t_ms);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Idle,
    Menu,
    InMatch,
    PostMatch,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FinalizeReason {
    TournamentOver,
    MatchOver,
    BackToMenu,
    Timeout,
    GameClosed,
    UserRequested,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    SessionStarted,
    MatchStarted(u32),
    MatchEnded(u32),
    /// Engine should flush the detector, then call `finalize`.
    FinalizeRequested(FinalizeReason),
}

/// Tunable timings for the state machine.
pub const NO_HUD_MATCH_END_MS: i64 = 150_000;
pub const SESSION_IDLE_TIMEOUT_MS: i64 = 6 * 60_000;
/// After a game-ending result the session stays open through the results and
/// summary screens (they carry the mode and final board) until the menu shows
/// or this long passes.
pub const POST_END_GRACE_MS: i64 = 90_000;
pub const MENU_FINALIZE_MS: i64 = 8_000;
pub const MENU_STOP_RECORDING_MS: i64 = 20_000;
/// The menu not seen for this long: a game may be coming, record.
const MENU_GONE_MS: i64 = 15_000;
/// The menu for this long is the menu, not a word read wrong.
const LOBBY_SEEN_MS: i64 = 5_000;
/// Its top bar is gone on some of its pages. But a loading screen that wasn't
/// noticed looks the same, and play comes 48 to 83 s after those (seen in
/// friends' logs, December 2026): well before that it isn't the menu any more.
const LOBBY_GONE_MS: i64 = 30_000;
/// A private match begins at most this long after its lobby was last seen (65 and
/// 51 s in the two of 2026-12-23, and others load slower).
const FROM_LOBBY_MS: i64 = 3 * 60_000;

pub struct SessionManager {
    pub session: Option<Session>,
    pub phase: Phase,
    player: String,
    last_inmatch: i64,
    last_menu: i64,
    /// Settings or the side menu, seen since then with no other screen between.
    over_menu: i64,
    /// The lobby of a private match, the last time it was seen.
    last_lobby: i64,
    menu_since: Option<i64>,
    pending_round: Option<(String, Option<u8>, i64)>,
    pending_mode: Option<(String, bool, i64)>,
    /// Ranked RS table seen on the intro screen before the session started.
    pending_ranked_table: Option<(Vec<Option<i32>>, Option<String>, i64)>,
    pending_map: Option<(String, i64)>,
    /// The session's mode was read during the match (not carried over from
    /// a menu before it).
    mode_in_match: bool,
    finalize_at: Option<(i64, FinalizeReason)>,
    finalize_requested: bool,
    /// Match HUD reads after a game-ending result. Real results are never
    /// followed by the HUD; a misread one (a poster saying "VICTORY" on a
    /// wall) is, and the round carries on.
    hud_after_end: Vec<i64>,
    /// Play set aside after a result, replayed if the round turns out to
    /// have carried on.
    held: Vec<Signal>,
    clock: ClockTrack,
    /// Map reads this session: (match index, name, count).
    map_votes: Vec<(usize, String, u32)>,
}

impl SessionManager {
    pub fn new(player: &str) -> Self {
        Self {
            session: None,
            phase: Phase::Idle,
            player: player.to_string(),
            last_inmatch: i64::MIN / 2,
            last_menu: i64::MIN / 2,
            over_menu: i64::MIN / 2,
            last_lobby: i64::MIN / 2,
            menu_since: None,
            pending_round: None,
            pending_mode: None,
            pending_ranked_table: None,
            pending_map: None,
            mode_in_match: false,
            finalize_at: None,
            finalize_requested: false,
            hud_after_end: Vec::new(),
            held: Vec::new(),
            clock: ClockTrack::default(),
            map_votes: Vec::new(),
        }
    }

    /// Live text reading covers menus, loading screens and results only.
    /// What it reads of play while a round is on (the health bar wasn't
    /// seen, so nothing switched it off) is never used: the after-game read
    /// has the rounds.
    pub fn takes_live(&self, sig: &Signal) -> bool {
        !(self.phase == Phase::InMatch && round_content(sig))
    }

    /// A round is on by its clock alone, read a moment ago: no menu, no end, and
    /// on for long enough that its health bar would have been seen by now.
    pub fn round_by_clock(&self, now: i64) -> bool {
        const LATELY_MS: i64 = 20_000;
        const BY_NOW_MS: i64 = 15_000;
        let on = self.session.as_ref().and_then(|s| s.matches.last()).is_some_and(|m| m.ended_ms.is_none() && now - m.started_ms > BY_NOW_MS);
        on && self.phase == Phase::InMatch && self.finalize_at.is_none() && now - self.last_inmatch < LATELY_MS && now - self.last_menu > LATELY_MS
    }

    /// When the open game's end was seen (its results screens are showing),
    /// while it waits to close.
    pub fn ending_since(&self) -> Option<i64> {
        self.session.as_ref()?;
        self.finalize_at.as_ref().map(|(at, _)| at - POST_END_GRACE_MS)
    }

    pub fn set_player(&mut self, p: &str) {
        self.player = p.to_string();
    }

    /// A map's loading screen is showing (seen live from its colour block).
    /// It's not the menu any more: record from now (the loading screen comes
    /// well before the reader sees the menu is gone).
    pub fn loading_screen(&mut self, _t: i64) {
        self.menu_since = None;
    }

    /// Recording is wanted unless we've been sitting in the main menu with no
    /// game in progress. Being generous here is what makes footage reliable.
    /// `seen`: when the game's last picture came. None come while it is
    /// minimised: the menu it was in then is still where it is.
    pub fn want_recording(&self, now: i64, seen: i64) -> bool {
        if self.session.is_some() {
            return true;
        }
        match self.menu_since {
            // Menu reads come in a few seconds behind the clock when OCR is busy:
            // a short gap between them is still the menu (no start-stop flapping).
            Some(since) => !(now - since > MENU_STOP_RECORDING_MS && seen - self.menu_lately() < MENU_GONE_MS),
            None => true,
        }
    }

    /// Back in the main menu with no game open: since when. A loading screen, a
    /// round's name or play ends it at once. Not the opposite of
    /// `want_recording`, which rather records a menu than misses a game.
    pub fn lobby_since(&self, seen: i64) -> Option<i64> {
        let since = self.menu_since.filter(|_| self.session.is_none())?;
        (self.last_menu - since >= LOBBY_SEEN_MS && seen - self.menu_lately() < LOBBY_GONE_MS).then_some(since)
    }

    /// Settings or the side menu is on screen (`pixelcheck::may_cover_menu`). Opened
    /// in the main menu it is still the menu. They open in a game too, so without
    /// the menu just before them they say nothing.
    pub fn still_in_menu(&mut self, t: i64) {
        if self.session.is_none() && self.menu_since.is_some() && t - self.menu_lately() < MENU_GONE_MS {
            self.over_menu = t;
        }
    }

    fn menu_lately(&self) -> i64 {
        self.last_menu.max(self.over_menu)
    }

    fn ensure_session(&mut self, t: i64, out: &mut Vec<Action>) {
        if self.session.is_none() {
            let mut s = Session::new(t, &self.player);
            s.layout = Some(crate::layout::current());
            // Any other game is queued for in the main menu, which is seen after it.
            s.private = self.last_lobby >= self.last_menu && t - self.last_lobby < FROM_LOBBY_MS;
            if let Some((name, tour, mt)) = self.pending_mode.take() {
                if t - mt < 5 * 60_000 {
                    s.mode = Some(name);
                    s.tournament |= tour;
                }
            }
            if let Some((table, skill, tt)) = self.pending_ranked_table.take() {
                if t - tt < 5 * 60_000 {
                    let r = s.ranked.get_or_insert_with(Default::default);
                    r.table = table;
                    r.skill_spread = skill;
                }
            }
            self.session = Some(s);
            self.mode_in_match = false;
            self.finalize_requested = false;
            out.push(Action::SessionStarted);
        }
    }

    fn start_match(&mut self, t: i64, out: &mut Vec<Action>) {
        self.ensure_session(t, out);
        let pending_round = self.pending_round.take();
        let s = self.session.as_mut().unwrap();
        let prev_end = s.matches.last().and_then(|m| m.ended_ms).unwrap_or(i64::MIN / 2);
        let mut start = (t - 5_000).max(prev_end);
        let index = s.matches.len() as u32 + 1;
        let mut label = format!("Match {index}");
        if let Some((l, _n, rt)) = pending_round {
            if t - rt < 120_000 {
                label = l;
                start = rt.max(prev_end);
                s.tournament = !never_tournament(s.mode.as_deref());
            }
        }
        if s.matches.is_empty() {
            s.started_ms = s.started_ms.min(start);
        }
        s.matches.push(Match {
            index,
            label,
            started_ms: start,
            ended_ms: None,
            end_kind: None,
            end_text: None,
            events: Vec::new(),
            scoreboards: Vec::new(),
            stats: Stats::default(),
            kills: Vec::new(),
            roster_reads: Vec::new(),
            chat: Vec::new(),
            own_wipes: Vec::new(),
            popup_heads: Vec::new(),
            lobby: Lobby::default(),
            map: self.pending_map.take().filter(|(_, mt)| t - mt < 180_000).map(|(n, _)| n),
            board_fills: vec![], objectives: vec![], through_by: None, cash: Default::default(), plates: vec![], opening_clock: None, health: Default::default(), awards: vec![], steals: vec![],
        });
        // The intro card read before the round counts as a vote for it: one
        // stray read later can't outvote it.
        if let Some(name) = s.matches.last().and_then(|m| m.map.clone()) {
            self.map_votes.push((s.matches.len() - 1, name, 1));
        }
        s.map = s.map.clone().or_else(|| s.matches.iter().find_map(|m| m.map.clone()));
        self.phase = Phase::InMatch;
        self.finalize_at = None;
        out.push(Action::MatchStarted(index));
    }

    fn end_match(&mut self, t: i64, kind: Option<EndKind>, text: Option<String>, out: &mut Vec<Action>) {
        self.hud_after_end.clear();
        self.held.clear();
        if let Some(s) = self.session.as_mut() {
            if let Some(m) = s.active_match_mut() {
                m.ended_ms = Some(t.max(m.started_ms));
                m.end_kind = kind;
                m.end_text = text;
                let idx = m.index;
                out.push(Action::MatchEnded(idx));
            }
            s.recompute();
        }
        self.phase = Phase::PostMatch;
    }

    /// Index of the match an event at time `t` belongs to, starting a new match
    /// if gameplay is clearly happening outside any match.
    fn match_for_event(&mut self, t: i64, out: &mut Vec<Action>) -> usize {
        if let Some(s) = &self.session {
            for (i, m) in s.matches.iter().enumerate().rev() {
                let end = m.ended_ms.map(|e| e + 10_000).unwrap_or(i64::MAX);
                if t >= m.started_ms - 5_000 && t <= end {
                    return i;
                }
            }
            // The game is over (WINNERS, eliminated): results and summary
            // screens can look like play, but no round follows.
            if self.finalize_at.is_some() && !s.matches.is_empty() {
                return s.matches.len() - 1;
            }
        }
        self.start_match(t, out);
        self.session.as_ref().unwrap().matches.len() - 1
    }

    /// Scoreboard/roster reads: after a round ends (results screen, between
    /// rounds) they still describe that round, so they never start a new one.
    fn match_for_read(&mut self, t: i64, out: &mut Vec<Action>) -> usize {
        if self.phase != Phase::InMatch {
            if let Some(s) = &self.session {
                if let Some((i, m)) = s.matches.iter().enumerate().last() {
                    if m.ended_ms.map(|e| t >= e && t - e < 120_000).unwrap_or(false) {
                        return i;
                    }
                }
            }
        }
        self.match_for_event(t, out)
    }

    /// The game is over (a final result was shown) and `t` is past its end:
    /// what looks like play is the results and summary screens.
    fn after_game_over(&self, t: i64) -> bool {
        if self.finalize_at.is_none() {
            return false;
        }
        let end = self.session.as_ref().and_then(|s| s.matches.last()).and_then(|m| m.ended_ms);
        end.is_some_and(|e| t > e + 2_000)
    }

    /// The match HUD keeps showing after a game-ending result: the result
    /// was misread (no real one is ever followed by the HUD), so the round
    /// is still on. Needs a few reads over several seconds.
    fn reopen_if_play_goes_on(&mut self, t: i64, clock_ticking: bool) -> bool {
        let Some(end) = self.session.as_ref().and_then(|s| s.matches.last()).and_then(|m| m.ended_ms) else { return false };
        if t <= end + 2_000 {
            return false;
        }
        self.hud_after_end.push(t);
        let n = self.hud_after_end.len();
        // The match clock still counting down from before is proof on its
        // own; otherwise a few HUD reads over several seconds.
        let ticks = self.hud_after_end.len() >= 2 && clock_ticking;
        if !ticks && (n < 3 || self.hud_after_end[n - 1] - self.hud_after_end[0] < 4_000) {
            return false;
        }
        let s = self.session.as_mut().unwrap();
        let m = s.matches.last_mut().unwrap();
        log::info!("result {:?} was followed by play: the round goes on", m.end_text);
        m.ended_ms = None;
        m.end_kind = None;
        m.end_text = None;
        s.result = None;
        self.finalize_at = None;
        self.hud_after_end.clear();
        self.phase = Phase::InMatch;
        true
    }

    pub fn on_signal(&mut self, sig: &Signal) -> Vec<Action> {
        let mut out = Vec::new();
        let gameplay = matches!(
            sig,
            Signal::Elim { .. } | Signal::Death { .. } | Signal::Assist { .. } | Signal::Revive { .. } | Signal::Kill { .. } | Signal::Chat { .. } | Signal::OwnTeamWiped { .. }
        );
        if gameplay {
            // Only the match HUD (health bar or clock) starts a game. In the
            // menus words can stand where play shows: the contract "Eliminate
            // 2 opponents using Quick Melee" was an elim (2026-12-22 20:08).
            if self.session.is_none() || self.phase == Phase::Menu {
                return out;
            }
            let t = sig.t();
            if self.after_game_over(t) {
                if self.held.len() < 500 {
                    self.held.push(sig.clone());
                }
                return out;
            }
        }
        match sig {
            Signal::InMatch { t, clock } => {
                self.last_inmatch = *t;
                self.menu_since = None;
                // The clock carrying on from before a result: the round goes on.
                let ticking = clock.and_then(|v| self.clock.observe(*t, v)).is_some_and(|carried_on| carried_on);
                if self.phase != Phase::InMatch && self.finalize_at.is_none() {
                    self.start_match(*t, &mut out);
                } else if self.phase == Phase::PostMatch && self.finalize_at.is_some() && self.reopen_if_play_goes_on(*t, ticking) {
                    // Play set aside since the false result belongs to the round.
                    for held in std::mem::take(&mut self.held) {
                        out.extend(self.on_signal(&held));
                    }
                }
                if let (Some(s), Some(mark)) = (self.session.as_mut(), self.clock.last) {
                    if self.phase == Phase::InMatch && mark.0 == *t {
                        // Keep one mark every ~20 s, the newest replacing the last.
                        let n = s.clock_marks.len();
                        if n > 1 && mark.0 - s.clock_marks[n - 2].0 < 20_000 {
                            s.clock_marks[n - 1] = mark;
                        } else {
                            s.clock_marks.push(mark);
                        }
                    }
                }
            }
            Signal::RoundBanner { t, label, number } => {
                self.menu_since = None;
                if let Some(s) = self.session.as_mut() {
                    s.tournament = !never_tournament(s.mode.as_deref());
                }
                // Banners only label rounds; rounds are split by their end
                // screens ("QUALIFIED") and gameplay resuming. Round text also
                // appears on bracket and results screens, so it can't split.
                if self.phase == Phase::InMatch {
                    let s = self.session.as_mut().unwrap();
                    let m = s.matches.last_mut().unwrap();
                    if t - m.started_ms < 60_000 {
                        m.label = label.clone();
                    }
                } else if number.is_none_or(|n| n as u32 >= self.session.as_ref().map_or(1, |s| next_number(&s.matches))) {
                    self.pending_round = Some((label.clone(), *number, *t));
                }
                // Else it is the round just played: the bracket shows it until
                // the other groups are done, and the next one isn't on yet.
            }
            Signal::Mode { t, name, tournament } => {
                if let Some(s) = self.session.as_mut() {
                    // A reading from before the match (menus, playlist tiles)
                    // gives way to the first one during it.
                    if s.mode.is_none() || !self.mode_in_match {
                        if s.mode.as_deref() != Some(name.as_str()) && s.mode.is_some() {
                            log::info!("mode: {:?} (read before the match) -> {name}", s.mode);
                            s.tournament = false;
                        }
                        s.mode = Some(name.clone());
                        self.mode_in_match = true;
                    }
                    s.tournament |= *tournament;
                    if never_tournament(s.mode.as_deref()) {
                        s.tournament = false;
                    }
                } else {
                    self.pending_mode = Some((name.clone(), *tournament, *t));
                }
            }
            Signal::Elim { t, victim, source, confidence } => {
                let i = self.match_for_event(*t, &mut out);
                self.session.as_mut().unwrap().push_event(i, *t, EventKind::Elim, victim.clone(), *source, *confidence);
            }
            Signal::Death { t, killer, source, confidence } => {
                let i = self.match_for_event(*t, &mut out);
                self.session.as_mut().unwrap().push_event(i, *t, EventKind::Death, killer.clone(), *source, *confidence);
            }
            Signal::Assist { t, name } => {
                if self.session.is_some() {
                    let i = self.match_for_event(*t, &mut out);
                    self.session.as_mut().unwrap().push_event(i, *t, EventKind::Assist, name.clone(), Source::Popup, 0.6);
                }
            }
            Signal::Revive { t, name } => {
                if self.session.is_some() {
                    let i = self.match_for_event(*t, &mut out);
                    self.session.as_mut().unwrap().push_event(i, *t, EventKind::Revive, name.clone(), Source::Popup, 0.6);
                }
            }
            Signal::Scoreboard { t, row } => {
                if self.session.is_some() || self.phase == Phase::InMatch {
                    let i = self.match_for_read(*t, &mut out);
                    let s = self.session.as_mut().unwrap();
                    s.matches[i].scoreboards.push(ScoreSnapshot { t_ms: *t, row: row.clone(), rejected: false, final_screen: false });
                    s.matches[i].scoreboards.sort_by_key(|x| x.t_ms);
                    s.recompute();
                }
            }
            Signal::Kill { t, killer, victim, killer_rgb, victim_rgb, second, reads, seen, video, icon, at } => {
                // Killfeed reads are context, not proof a game is on: only
                // record them while a game is in progress.
                if self.session.is_none() {
                    return out;
                }
                let i = self.match_for_event(*t, &mut out);
                let s = self.session.as_mut().unwrap();
                s.matches[i].kills.push(KillRec {
                    t_ms: *t,
                    killer_raw: killer.clone(),
                    victim_raw: victim.clone(),
                    killer_rgb: *killer_rgb,
                    victim_rgb: *victim_rgb,
                    second: *second,
                    reads: reads.clone(),
                    seen: *seen,
                    video: *video,
                    icon: *icon,
                    at: at.clone(),
                    ..Default::default()
                });
            }
            Signal::Roster { t, rows, teams } => {
                if self.session.is_some() || self.phase == Phase::InMatch {
                    let i = self.match_for_read(*t, &mut out);
                    let s = self.session.as_mut().unwrap();
                    s.matches[i].roster_reads.push(RosterRead { t_ms: *t, rows: rows.clone(), teams: teams.clone() });
                }
            }
            Signal::Chat { t, kind, name } => {
                if self.session.is_some() {
                    let i = self.match_for_event(*t, &mut out);
                    let s = self.session.as_mut().unwrap();
                    s.matches[i].chat.push(ChatRec { t_ms: *t, kind: *kind, name_raw: name.clone() });
                }
            }
            Signal::OwnTeamWiped { t } => {
                if self.session.is_some() || self.phase == Phase::InMatch {
                    let i = self.match_for_event(*t, &mut out);
                    self.session.as_mut().unwrap().matches[i].own_wipes.push(*t);
                }
            }
            // Only the after-game read names pop-ups (`apply_round_signals`).
            Signal::PopupHead { .. } | Signal::Objective { .. } | Signal::Money { .. } | Signal::TeamsDown { .. } | Signal::Awards { .. } | Signal::Plates { .. } | Signal::RoundNo { .. } | Signal::OwnBar { .. } | Signal::Steal { .. } | Signal::Seed { .. } => {}
            Signal::Map { t, name } => {
                let mut placed = false;
                if let Some(s) = self.session.as_mut() {
                    if let Some((mi, m)) = s.matches.iter_mut().enumerate().rev().find(|(_, m)| *t >= m.started_ms - 5_000 && m.ended_ms.map(|e| *t <= e + 300_000).unwrap_or(true)) {
                        // An intro card for the next round can show after the
                        // previous one ended: keep it for the next match.
                        if m.map.is_none() || m.ended_ms.is_none() {
                            // Every read of the round votes; one misread
                            // can't name the map.
                            let v = match self.map_votes.iter_mut().find(|(i, n, _)| *i == mi && n == name) {
                                Some(v) => {
                                    v.2 += 1;
                                    v.2
                                }
                                None => {
                                    self.map_votes.push((mi, name.clone(), 1));
                                    1
                                }
                            };
                            let best = self.map_votes.iter().filter(|(i, n, _)| *i == mi && Some(n) != m.map.as_ref()).map(|x| x.2).max().unwrap_or(0);
                            let current = self.map_votes.iter().find(|(i, n, _)| *i == mi && Some(n) == m.map.as_ref()).map(|x| x.2).unwrap_or(0);
                            if m.map.is_none() || (m.map.as_deref() != Some(name.as_str()) && v > current && v >= best) {
                                m.map = Some(name.clone());
                            }
                            placed = true;
                        } else if m.map.as_deref() == Some(name.as_str()) {
                            placed = true;
                        }
                    }
                    // The game's map is its first round's.
                    s.map = s.matches.iter().find_map(|m| m.map.clone()).or(s.map.clone());
                }
                if !placed {
                    self.pending_map = Some((name.clone(), *t));
                }
            }
            Signal::MatchEnd { t, kind, text } => {
                if self.phase == Phase::InMatch {
                    self.end_match(*t, Some(*kind), Some(text.clone()), &mut out);
                } else if let Some(s) = self.session.as_mut() {
                    // Refine the last match's outcome if this arrives just after it ended.
                    if let Some(m) = s.matches.last_mut() {
                        if m.ended_ms.map(|e| t - e < 90_000).unwrap_or(false)
                            && (m.end_kind.is_none() || m.end_kind == Some(EndKind::Generic) || *kind == EndKind::Victory)
                        {
                            m.end_kind = Some(*kind);
                            m.end_text = Some(text.clone());
                        }
                    }
                }
                if let Some(s) = self.session.as_mut() {
                    // A generic "MATCH SUMMARY" never replaces a known outcome.
                    if *kind != EndKind::Generic || s.result.is_none() {
                        s.result = Some(*kind);
                    }
                    let terminal = match kind {
                        EndKind::Victory | EndKind::Out => true,
                        EndKind::Advance => false,
                        EndKind::Generic => !s.tournament,
                    };
                    if terminal {
                        let reason = if s.tournament { FinalizeReason::TournamentOver } else { FinalizeReason::MatchOver };
                        self.finalize_at = Some((t + POST_END_GRACE_MS, reason));
                    }
                }
            }
            Signal::Placement { t, place } => {
                // "6TH PLACE IN THE TOURNAMENT" sits under the KNOCKED OUT
                // banner (whose stylised text rarely reads): the round is over.
                if self.session.is_some() {
                    let kind = if *place == 1 { EndKind::Victory } else { EndKind::Out };
                    out.extend(self.on_signal(&Signal::MatchEnd { t: *t, kind, text: format!("{} place in the tournament", place) }));
                }
                if let Some(s) = self.session.as_mut() {
                    apply_placement(s, *place);
                }
            }
            Signal::RankedTable { t, table, skill } => {
                // The intro screen shows before the first round's HUD: keep it
                // for the session that's about to start.
                match self.session.as_mut() {
                    Some(s) => {
                        let r = s.ranked.get_or_insert_with(Default::default);
                        r.table = crate::ranked::merge_tables(table, &r.table);
                        if skill.is_some() {
                            r.skill_spread = skill.clone();
                        }
                    }
                    None => self.pending_ranked_table = Some((table.clone(), skill.clone(), *t)),
                }
            }
            Signal::PlayerRs { rs, .. } => {
                // The RS on the scoreboard is the RS going into the tournament.
                if let Some(s) = self.session.as_mut() {
                    let r = s.ranked.get_or_insert_with(Default::default);
                    r.add_rs_before_read(*rs);
                    s.recompute();
                }
            }
            Signal::MenuRs { .. } | Signal::BoardAt { .. } => {}
            Signal::Lobby { t } => self.last_lobby = *t,
            Signal::RsUpdate { .. } => {
                if let Some(s) = self.session.as_mut() {
                    apply_rs_update(s, sig);
                }
            }
            Signal::FinalStats { .. } | Signal::FinalBoard { .. } | Signal::TeamCard { .. } => {
                if let Some(s) = self.session.as_mut() {
                    apply_final(s, sig);
                }
            }
            Signal::Menu { t } => {
                self.last_menu = *t;
                if self.menu_since.is_none() {
                    self.menu_since = Some(*t);
                }
                // An in-game pause menu can show some menu words; only treat it as
                // the main menu if the match HUD has been gone for a bit.
                if self.phase == Phase::InMatch && t - self.last_inmatch > 10_000 {
                    self.end_match(self.last_inmatch.max(*t - 10_000), None, None, &mut out);
                }
                if self.phase != Phase::InMatch {
                    self.phase = Phase::Menu;
                }
            }
        }
        out
    }

    pub fn tick(&mut self, now: i64) -> Vec<Action> {
        let mut out = Vec::new();
        if self.phase == Phase::InMatch && now - self.last_inmatch > NO_HUD_MATCH_END_MS {
            self.end_match(self.last_inmatch + 5_000, None, None, &mut out);
        }
        if self.session.is_some() && !self.finalize_requested {
            let reason = if let Some((at, r)) = &self.finalize_at {
                (now >= *at).then(|| r.clone())
            } else {
                None
            };
            let reason = reason.or_else(|| {
                let menu_long = self.menu_since.map(|s| now - s >= MENU_FINALIZE_MS && now - self.last_menu < 5_000).unwrap_or(false);
                if self.phase != Phase::InMatch && menu_long {
                    Some(FinalizeReason::BackToMenu)
                } else if self.phase != Phase::InMatch && now - self.last_activity() > SESSION_IDLE_TIMEOUT_MS {
                    Some(FinalizeReason::Timeout)
                } else {
                    None
                }
            });
            if let Some(r) = reason {
                self.finalize_requested = true;
                out.push(Action::FinalizeRequested(r));
            }
        }
        out
    }

    fn last_activity(&self) -> i64 {
        let s = self.session.as_ref();
        let last_end = s.and_then(|s| s.matches.last()).and_then(|m| m.ended_ms).unwrap_or(i64::MIN / 2);
        let start = s.map(|s| s.started_ms).unwrap_or(i64::MIN / 2);
        self.last_inmatch.max(last_end).max(start)
    }

    /// Close the session and hand it back for saving.
    pub fn finalize(&mut self, now: i64, reason: FinalizeReason) -> Option<Session> {
        let mut out = Vec::new();
        if self.phase == Phase::InMatch {
            let end = if reason == FinalizeReason::GameClosed { now } else { self.last_inmatch.min(now) + 5_000 };
            self.end_match(end.min(now), None, None, &mut out);
        }
        let mut s = self.session.take()?;
        self.map_votes.clear();
        self.hud_after_end.clear();
        self.held.clear();
        let end = s.matches.iter().filter_map(|m| m.ended_ms).max().unwrap_or(now);
        s.ended_ms = Some(end.max(s.started_ms));
        if s.matches.iter().all(|m| m.scoreboards.is_empty()) {
            s.notes.push(NO_BOARD.into());
        }
        if reason == FinalizeReason::GameClosed {
            s.notes.push("The game closed before the session ended.".into());
        }
        s.recompute();
        self.phase = if now - self.last_menu < 5_000 { Phase::Menu } else { Phase::Idle };
        self.finalize_at = None;
        self.finalize_requested = false;
        self.pending_round = None;
        self.pending_mode = None;
        Some(s)
    }

    pub fn reset_for_game_exit(&mut self) {
        self.phase = Phase::Idle;
        self.menu_since = None;
    }
}

/// What happened in this report's rounds isn't known: its recording is still
/// to be read, or couldn't be. Until it is, nothing says it is no game.
pub fn not_read_yet(s: &Session) -> bool {
    s.rounds_to_come() && (!s.chunks.is_empty() || s.footage_deleted)
}

/// Whether two clock readings are of one countdown: between them it ran down
/// by the time that passed, but for a pause (a minute at most in the rounds of
/// December 2026). The first seconds of the next game don't: 17:57 again after
/// twelve minutes.
fn clock_ran_on(a: (i64, u32), b: (i64, u32)) -> bool {
    let (passed, ran) = ((b.0 - a.0) / 1000, a.1 as i64 - b.1 as i64);
    ran <= passed + 4 && passed - ran <= 65 && ran * 2 >= passed
}

/// A match clock. The screens between games count down as well ("0:12",
/// 2026-12-22): only more than a minute is taken for a match's.
fn is_match_clock(mark: &(i64, u32)) -> bool {
    mark.1 > 60
}

const BOARD_KEYS: [&str; 4] = ["elims", "deaths", "assists", "revives"];

fn board_total(r: &ScoreSnapshot) -> i64 {
    BOARD_KEYS.iter().filter_map(|k| r.row.get(k)).sum()
}

/// Your row on board `b` can follow the one on `a`: nothing went down.
fn board_goes_on(a: &ScoreSnapshot, b: &ScoreSnapshot) -> bool {
    BOARD_KEYS.iter().all(|k| a.row.get(k).zip(b.row.get(k)).is_none_or(|(x, y)| y >= x))
}

fn last_board(s: &Session) -> Option<&ScoreSnapshot> {
    s.matches.last()?.scoreboards.iter().rev().find(|r| !r.rejected)
}

/// A "game" that is really the previous game's results and summary screens
/// read as play: it starts right after a game that ended with a final result,
/// lasts under two minutes, and once its recording was read holds nothing of a
/// match: no kill, no clock, no board, but for what those screens still show
/// of the game before.
pub fn is_results_echo(prev: &Session, cur: &Session) -> bool {
    let (Some(prev_end), Some(cur_end)) = (prev.ended_ms, cur.ended_ms) else { return false };
    let gap = cur.started_ms - prev_end;
    let over = matches!(prev.result, Some(EndKind::Victory) | Some(EndKind::Out))
        || (!prev.tournament && prev.matches.last().is_some_and(|m| m.end_kind.is_some()));
    if !over || !(-5_000..=180_000).contains(&gap) || cur_end - cur.started_ms >= 120_000 || not_read_yet(cur) {
        return false;
    }
    let events = |after: i64| cur.matches.iter().flat_map(|m| &m.events).filter(|e| e.status != EventStatus::Inferred && e.t_ms > after).count();
    if !cur.round_reading_off {
        // Read live during the game, by an older version.
        return cur.matches.iter().all(|m| m.scoreboards.is_empty()) && events(i64::MIN) <= 2;
    }
    // The read begins before the report does, where the game before ended: its
    // last rows and pop-ups stay a few seconds, too short for a new game.
    let new = prev_end + 10_000;
    let kill = cur.matches.iter().flat_map(|m| &m.kills).any(|k| k.t_ms > new && k.killer_rgb.is_some() && k.victim_rgb.is_some());
    let clock = cur.clock_marks.iter().any(|b| is_match_clock(b) && !prev.clock_marks.last().is_some_and(|&a| clock_ran_on(a, *b)));
    let board = cur.matches.iter().flat_map(|m| &m.scoreboards).any(|b| b.t_ms > new && !last_board(prev).is_some_and(|a| board_total(a) > 0 && board_goes_on(a, b)));
    // With no health bar at all, a word of those screens may pass for an elim.
    let words = if cur.hud_problem.is_some() { 2 } else { 0 };
    !kill && !clock && !board && events(new) <= words && !cur.matches.iter().flat_map(|m| &m.events).any(by_hand)
}

/// The match clock as read off the HUD. Digits get misread, so a reading
/// only counts once the next one agrees with it: a countdown never runs
/// faster than real time and never goes up (it may pause).
#[derive(Debug, Default, Clone)]
pub struct ClockTrack {
    /// Last reading that agreed with the one before (time, seconds left).
    pub last: Option<(i64, u32)>,
    cand: Option<(i64, u32)>,
}

/// `b` can follow `a` on the same running clock.
/// Quick Cash's match clock at the start (18:03, give or take the intro).
pub const QUICK_CASH_CLOCK: i64 = 1_083;
/// The cash that wins it.
const QUICK_CASH_WINS: i64 = 20_000;
/// And a tournament's final: two cashouts of $25,000.
const FINAL_WINS: i64 = 50_000;

impl Session {
    /// How far into the match the recording began, when the match clock
    /// says it started late (the app opened, or the game was joined, mid
    /// match). Quick Cash only: its clock always starts at the same time.
    pub fn joined_late_ms(&self) -> Option<i64> {
        if self.mode.as_deref() != Some("Quick Cash") || self.matches.len() != 1 {
            return None;
        }
        let start = self.matches[0].started_ms;
        let &(t, clock) = self.clock_marks.iter().find(|(t, _)| *t >= start && *t - start <= 60_000)?;
        let into = QUICK_CASH_CLOCK - clock as i64 - (t - start) / 1000;
        (into > 45).then_some(into * 1000)
    }
}

pub fn clock_follows(a: (i64, u32), b: (i64, u32)) -> bool {
    let dt = (b.0 - a.0) / 1000;
    dt >= 0 && (b.1 as i64) <= a.1 as i64 + 1 && (b.1 as i64) >= a.1 as i64 - dt - 4
}

impl ClockTrack {
    /// A reading. Some(true) when it carries on the clock already being
    /// followed, Some(false) when it starts following a new one (a new round
    /// or game), None while it's unconfirmed.
    pub fn observe(&mut self, t: i64, v: u32) -> Option<bool> {
        let r = (t, v);
        if let Some(l) = self.last {
            if clock_follows(l, r) {
                self.last = Some(r);
                return Some(true);
            }
        }
        if let Some(c) = self.cand {
            if t - c.0 >= 900 && clock_follows(c, r) {
                self.last = Some(r);
                self.cand = None;
                return Some(false);
            }
        }
        self.cand = Some(r);
        None
    }
}

/// The rest of a tournament the app or the game closed in the middle of. Only
/// when nobody saw the end of the round it was in, and the round's clock ran on
/// or, without one, both parts went in with the same score. And the rounds of
/// both have to fit in one tournament, up to the place it ended on.
fn cup_goes_on(prev: &Session, cur: &Session) -> bool {
    let (Some(last), Some(first)) = (prev.matches.last(), cur.matches.first()) else { return false };
    let map = |s: &Session, m: &Match| m.map.clone().or(s.map.clone());
    let over = last.end_kind.is_some() || matches!(prev.result, Some(EndKind::Victory | EndKind::Out));
    if over || prev.mode.is_none() || prev.mode != cur.mode || map(prev, last).is_none() || map(prev, last) != map(cur, first) {
        return false;
    }
    let (place, missed) = cur.place_and_missed();
    if prev.matches.len() + cur.matches.len() > 4 || place.is_some() && missed + 1 != prev.matches.len() {
        return false;
    }
    let before = prev.clock_marks.last().filter(|c| c.0 >= last.started_ms && is_match_clock(c));
    let after = cur.clock_marks.first().filter(|c| first.ended_ms.is_none_or(|e| c.0 <= e));
    if let (Some(&a), Some(&b)) = (before, after) {
        return clock_ran_on(a, b);
    }
    let score = |s: &Session| s.ranked.as_ref().filter(|r| r.own_total).and_then(|r| r.rs_before);
    score(prev).is_some() && score(prev) == score(cur)
}

/// Another map, other players, or a board that starts again: two games.
fn two_games(prev: &Session, cur: &Session) -> bool {
    let (a, b) = (prev.matches.last().unwrap(), &cur.matches[0]);
    if let (Some(x), Some(y)) = (a.map.as_ref().or(prev.map.as_ref()), b.map.as_ref().or(cur.map.as_ref()))
        && x != y
    {
        return true;
    }
    if let (Some(x), Some(y)) = (last_board(prev), b.scoreboards.iter().find(|r| !r.rejected))
        && !board_goes_on(x, y)
    {
        return true;
    }
    let others = |m: &Match| m.lobby.players.iter().filter(|p| p.confirmed && !p.is_player).map(|p| p.name.clone()).collect::<Vec<_>>();
    let (x, y) = (others(a), others(b));
    let (few, many) = if x.len() < y.len() { (x, y) } else { (y, x) };
    let shared = few.iter().filter(|n| many.iter().any(|o| crate::text::name_similarity(n, o) >= 0.78)).count();
    few.len() >= 4 && shared * 2 < few.len()
}

/// The rest of a game split off by a misread result, or by the app starting
/// again in the middle of it: it starts within three minutes of a single-round
/// game's end, and the match clock ran on from one to the other. Without a
/// clock, its first scoreboard read (in its first minute) carries on from the
/// last one before the split instead of starting from zero like a new game.
/// Both are read first, and in doubt they stay two games. A tournament's rest:
/// `cup_goes_on`.
pub fn is_continuation(prev: &Session, cur: &Session) -> bool {
    let (Some(prev_end), Some(_)) = (prev.ended_ms, cur.ended_ms) else { return false };
    let cup = prev.tournament && cur.tournament;
    if prev.tournament != cur.tournament || prev.matches.len() != 1 && !cup || prev.matches.is_empty() || cur.matches.is_empty() || prev.mode != cur.mode && prev.mode.is_some() && cur.mode.is_some() {
        return false;
    }
    if !(0..=180_000).contains(&(cur.started_ms - prev_end)) {
        return false;
    }
    if not_read_yet(prev) || not_read_yet(cur) || (prev.rounds > 0) != (cur.rounds > 0) || two_games(prev, cur) {
        return false;
    }
    if cup {
        return cup_goes_on(prev, cur);
    }
    if let (Some(&a), Some(&b)) = (prev.clock_marks.last(), cur.clock_marks.first()) {
        return clock_ran_on(a, b);
    }
    let first = cur.matches[0].scoreboards.iter().find(|r| !r.rejected && r.t_ms - cur.started_ms <= 60_000);
    let (Some(a), Some(b)) = (last_board(prev), first) else { return false };
    board_total(b) > 0 && board_total(a) > 0 && board_goes_on(a, b)
}

/// The lowest number the round after these can have.
fn next_number(before: &[Match]) -> u32 {
    before.iter().fold(1, |next, m| m.label.rsplit(' ').next().and_then(|n| n.parse().ok()).unwrap_or(next).max(next) + 1)
}

/// Join the split-off rest of a game back onto it: its first round goes on
/// from the last one here, the others follow.
pub fn merge_continuation(prev: &mut Session, cur: &Session) {
    let seam = prev.matches.len() - 1;
    prev.kept |= cur.kept;
    prev.private |= cur.private;
    prev.called.extend(cur.called.iter().cloned());
    prev.marks.extend(cur.marks.iter().cloned().map(|k| crate::moments::Mark { round: k.round + seam, ..k }));
    prev.clock_marks.extend(cur.clock_marks.iter().copied());
    prev.drawn.extend(cur.drawn.iter().copied());
    crate::postmatch::join_unread(prev, cur);
    let offset = prev.next_event_id.max(prev.matches.iter().flat_map(|m| m.events.iter().map(|e| e.id + 1)).max().unwrap_or(1));
    let mut src = cur.matches[0].clone();
    if let (true, true, Some(end), Some(film)) = (prev.rounds > 0, cur.rounds > 0, prev.ended_ms, prev.chunks.iter().map(|c| c.end_ms).max()) {
        // Each was read a little past its ends: what lies between them is in
        // both, and once is enough.
        let to = film.min(end + ROUND_MARGIN_MS);
        src.events.retain(|e| e.t_ms > to || by_hand(e));
        src.kills.retain(|k| k.t_ms > to);
        src.scoreboards.retain(|x| x.t_ms > to);
        src.roster_reads.retain(|x| x.t_ms > to);
        src.chat.retain(|x| x.t_ms > to);
        src.own_wipes.retain(|t| *t > to);
        src.popup_heads.retain(|x| x.t_ms > to);
        src.objectives.retain(|x| x.t_ms > to);
        src.awards.retain(|x| x.t_ms > to);
        src.steals.retain(|x| x.to_ms > to);
    }
    let src = &src;
    let m = &mut prev.matches[seam];
    m.events.extend(src.events.iter().filter(|e| e.status != EventStatus::Inferred || e.user_locked).cloned().map(|mut e| {
        e.id += offset;
        e
    }));
    m.events.sort_by_key(|e| e.t_ms);
    m.kills.extend(src.kills.iter().cloned());
    m.kills.sort_by_key(|k| k.t_ms);
    m.scoreboards.extend(src.scoreboards.iter().cloned());
    m.scoreboards.sort_by_key(|x| x.t_ms);
    m.roster_reads.extend(src.roster_reads.iter().cloned());
    m.roster_reads.sort_by_key(|x| x.t_ms);
    m.chat.extend(src.chat.iter().cloned());
    m.own_wipes.extend(src.own_wipes.iter().copied());
    m.popup_heads.extend(src.popup_heads.iter().cloned());
    m.objectives.extend(src.objectives.iter().cloned());
    m.awards.extend(src.awards.iter().cloned());
    m.steals.extend(src.steals.iter().cloned());
    m.through_by = src.through_by;
    m.cash.extend(src.cash.clone());
    crate::plates::extend(&mut m.plates, src.plates.clone());
    m.health.extend(src.health.clone());
    m.ended_ms = src.ended_ms;
    m.end_kind = src.end_kind;
    m.end_text = src.end_text.clone();
    if m.map.is_none() {
        m.map = src.map.clone();
    }
    for (i, more) in cur.matches.iter().enumerate().skip(1) {
        let mut more = more.clone();
        more.index = (seam + i + 1) as u32;
        more.events.iter_mut().for_each(|e| e.id += offset);
        prev.matches.push(more);
    }
    if let Some(r) = &cur.ranked {
        match &mut prev.ranked {
            Some(p) => p.go_on(r),
            None => prev.ranked = Some(r.clone()),
        }
    }
    prev.auto_names.extend(cur.auto_names.iter().cloned().map(|a| AutoName { event_id: a.event_id + offset, ..a }));
    prev.next_event_id = offset + cur.next_event_id + 1;
    prev.ended_ms = cur.ended_ms;
    prev.result = cur.result;
    prev.overview = cur.overview.clone();
    prev.cards = cur.cards.clone();
    prev.board_at.extend(&cur.board_at);
    prev.mode = prev.mode.clone().or_else(|| cur.mode.clone());
    prev.map = prev.map.clone().or_else(|| cur.map.clone());
    for c in &cur.chunks {
        if !prev.chunks.iter().any(|x| x.file == c.file) {
            prev.chunks.push(c.clone());
        }
    }
    prev.chunks.sort_by_key(|c| c.start_ms);
    // Line the deaths up with the footage again.
    prev.aligned = 0;
    prev.stage = None;
    prev.loadouts = None;
    // A tournament's rest was read to its own end: nothing to look for again.
    prev.results = if cur.tournament { cur.results } else { 0 };
    // Both halves read: so is the game. One of them not: it still has to be.
    if prev.rounds > 0 && cur.rounds > 0 {
        prev.rounds = prev.rounds.min(cur.rounds);
        prev.looks = prev.looks.min(cur.looks);
        prev.banners = prev.banners.min(cur.banners);
        prev.reads = if prev.reads == cur.reads { prev.reads } else { 0 };
        prev.death_banners.extend(cur.death_banners.iter().cloned());
        prev.death_banners.sort_by_key(|b| b.start_ms);
    } else {
        prev.rounds = 0;
        prev.looks = 0;
        prev.banners = 0;
        prev.reads = 0;
        prev.death_banners.clear();
        prev.unread.clear();
        prev.unread_parts.clear();
    }
    prev.round_reading_off |= cur.round_reading_off;
    prev.may_shrink &= cur.may_shrink;
    // The health bar seen in either part: it was there in this game.
    if cur.hud_problem.is_none() {
        prev.hud_problem = None;
    }
}

/// Seconds on the clock that no round has, only the practice range.
const RANGE_CLOCK: i64 = 25 * 60;

/// By its clock, with no board, no map and nothing put in by hand.
fn in_the_range(s: &Session) -> bool {
    let [m] = s.matches.as_slice() else { return false };
    s.map.is_none() && m.map.is_none() && m.scoreboards.is_empty() && m.opening_clock.is_some_and(|c| c >= RANGE_CLOCK)
        && m.events.iter().all(|e| !e.user_locked && e.source != Source::Manual)
}

/// Shooting at targets: nobody needs the recording. Only once it was read, and
/// never with another mode seen, nor with an elim, death, assist or revive of
/// yours: that is a game queued for from the range.
pub fn is_practice_range(s: &Session) -> bool {
    s.ended_ms.is_some() && !not_read_yet(s) && s.mode.as_deref().is_none_or(|m| m == "Practice Range") && in_the_range(s)
        && s.matches[0].events.iter().all(|e| !matches!(e.kind, EventKind::Elim | EventKind::Death | EventKind::Assist | EventKind::Revive) || e.status == EventStatus::Duplicate)
}

/// Not a game at all: under a minute, nothing of yours, no scoreboard, no
/// killfeed (a menu or practice screen that looked like play for a moment).
/// With the health bar never seen and no round lasting any time, what was
/// read as yours is the menu's too, unless you put it there. A health bar alone
/// is no match: the practice range has one (2026-12-22 20:14). The match clock
/// is one, and a recording not read yet may be.
pub fn is_empty_game(s: &Session) -> bool {
    let Some(end) = s.ended_ms else { return false };
    if not_read_yet(s) {
        return false;
    }
    let no_play = s.hud_problem.is_some() && s.matches.iter().all(|m| m.ended_ms.is_some_and(|e| e <= m.started_ms));
    let nothing = |e: &Event| e.status == EventStatus::Inferred || (no_play && !e.user_locked && e.source != Source::Manual);
    end - s.started_ms < 60_000
        && (no_play || !s.clock_marks.iter().any(is_match_clock))
        && s.matches.iter().all(|m| m.scoreboards.is_empty() && m.kills.is_empty() && m.events.iter().all(nothing))
}

/// Keep what the results screens told us (mode, map) on the real game.
pub fn absorb_echo(prev: &mut Session, echo: &Session) {
    prev.kept |= echo.kept;
    prev.marks.extend(echo.marks.iter().cloned());
    if prev.mode.is_none() {
        prev.mode = echo.mode.clone();
    }
    if prev.map.is_none() {
        prev.map = echo.map.clone();
    }
}

/// Your own row on the scoreboard: the last board read can be minutes before
/// the end, while the match stats also count what happened after it.
fn own_row_from_stats(m: &mut Match) {
    if m.ended_ms.is_none() {
        return;
    }
    let st = m.stats.clone();
    if let Some(p) = m.lobby.players.iter_mut().find(|p| p.is_player) {
        let row = p.stats.get_or_insert_with(Default::default);
        for (f, v) in [("elims", st.elims), ("deaths", st.deaths), ("assists", st.assists), ("revives", st.revives)] {
            if row.get(f).map_or(true, |cur| v > cur) {
                row.set(f, v);
            }
        }
    }
}

/// Check the player's own events against the killfeed, whose rows carry exact
/// times and names:
/// * one death read twice (the death screen read again a few seconds later,
///   or a killfeed and a screen reading of the same death) counts once;
/// * one elim of the same player read twice counts once;
/// * a row of an enemy eliminating the player with no death near it is a
///   death the screen reading missed.
///
/// Duplicates are worked out from scratch every time (never stored as a
/// removal), so a rebuild with better evidence can undo them.
/// Readings of one elim this far apart can still be one killfeed row.
const ELIM_REREAD_MS: i64 = 8_000;

/// An ASSIST pop-up and the teammate kill it's for: the pop-up shows about a
/// second before the feed row, read a second apart.
const ASSIST_MATCH_MS: i64 = 5_000;
/// Down at most this long when no revive of you was read and no death
/// banner says (then respawned).
const DOWN_MAX_MS: i64 = 30_000;
/// The row of your revive is read this long after the death banner went, at most.
const REVIVE_ROW_LATE_MS: i64 = 1_500;
/// The death banner comes back after the death's replay (the respawn
/// countdown) within this long: still the same death.
const BANNER_BACK_MS: i64 = 15_000;
/// A pop-up and a feed row of your kill this close are one kill.
const POPUP_ROW_MS: i64 = 3_000;
/// The board read this long before the round's end can still have seen the
/// knockout ending (it's read after it).
const BOARD_AT_END_MS: i64 = 2_000;

/// A death screen read again this long after the death (same killer, no
/// revive, no new killfeed row) is still that death.
const SAME_DEATH_SCREEN_MS: i64 = 90_000;

/// The killer of a death whose kill-feed row showed a name the reader
/// couldn't make out.
pub const UNKNOWN_KILLER: &str = "Unknown";

/// A death read this long after its banner came up still goes with it (the
/// kill-feed row can be read late), or this much before it.
const BANNER_BEFORE_DEATH_MS: i64 = 10_000;
const BANNER_AFTER_DEATH_MS: i64 = 3_000;

/// With the kill feed in view, a death's row is read this soon after its
/// banner comes up (141 of 142 deaths in 17 games). Later, the feed was
/// covered: the row came in some time before the first picture it's read in.
const ROW_IN_VIEW_MS: i64 = 3_000;
/// The same kill-feed row (same killer, same colour) read again this close.
const SAME_ROW_MS: i64 = 12_000;

/// The round's banners that can be a new death: in the round, and not one
/// back after its death's replay.
fn new_banners<'a>(m: &Match, all: &'a [DeathBanner]) -> Vec<&'a DeathBanner> {
    let end = m.ended_ms.unwrap_or(i64::MAX - 2_000);
    all.iter().filter(|b| b.fresh != Some(false) && b.start_ms >= m.started_ms - 2_000 && b.start_ms <= end + 2_000).collect()
}

/// Each death (in time order) takes the nearest banner not yet taken that
/// came up from `BANNER_BEFORE_DEATH_MS` before it to
/// `BANNER_AFTER_DEATH_MS` after: one banner, one death.
fn claim_banners(deaths: &[i64], starts: &[i64]) -> Vec<Option<usize>> {
    let mut taken = vec![false; starts.len()];
    deaths
        .iter()
        .map(|&t| {
            let j = (0..starts.len()).filter(|&j| !taken[j] && starts[j] >= t - BANNER_BEFORE_DEATH_MS && starts[j] <= t + BANNER_AFTER_DEATH_MS).min_by_key(|&j| (starts[j] - t).abs())?;
            taken[j] = true;
            Some(j)
        })
        .collect()
}

/// Deaths of yours the kill feed never showed (Monaco 2026-12-05 18:26, R2
/// 8:22; 2026-12-23 23:18, R3 7:56), by the enemy your own death screen named:
/// each gives its line, marked as from there. Only when no line near it could
/// be that death (its victim is you, unread, or a name no scoreboard has), and
/// the next scoreboard counts more deaths of yours than the lines do.
fn lines_from_death_screens(m: &mut Match) {
    // A line is there with the death or a moment after, and a death read late
    // had its line before.
    const BEFORE_MS: i64 = 9_000;
    const AFTER_MS: i64 = 10_000;
    let me = m.lobby.me().to_string();
    if me.is_empty() {
        return;
    }
    let player = |n: &Option<String>| n.as_deref().and_then(|n| m.lobby.players.iter().find(|p| p.name == n));
    let mut new: Vec<KillRec> = Vec::new();
    for e in m.events.iter().filter(|e| counted_death(e) && matches!(e.source, Source::DeathScreen | Source::DeathBanner) && e.user_who.is_none()) {
        let Some(killer) = player(&e.detail).filter(|p| p.team.as_deref().is_some_and(|t| t != lobby::OWN_SLOT)) else { continue };
        let maybe = |k: &KillRec| !k.revive && !k.team_wipe && (e.t_ms - BEFORE_MS..=e.t_ms + AFTER_MS).contains(&k.t_ms) && player(&k.victim).is_none_or(|p| p.is_player || !p.confirmed);
        if m.kills.iter().chain(&new).any(maybe) {
            continue;
        }
        let next = m.scoreboards.iter().filter(|b| !b.rejected && b.t_ms > e.t_ms).filter_map(|b| Some((b.t_ms, b.row.deaths?))).min();
        let lines = |to: i64| m.kills.iter().chain(&new).filter(|k| !k.revive && !k.team_wipe && !k.duplicate && k.t_ms <= to && k.victim.as_deref() == Some(me.as_str())).count() as i64;
        if next.is_none_or(|(t, deaths)| deaths <= lines(t)) {
            continue;
        }
        let rgb = |slot: &Option<String>| slot.as_deref().map(lobby::default_colour);
        let own = Some(lobby::OWN_SLOT.to_string());
        new.push(KillRec {
            t_ms: e.t_ms,
            killer_raw: killer.name.clone(),
            victim_raw: me.clone(),
            killer_rgb: rgb(&killer.team),
            victim_rgb: rgb(&own),
            killer: Some(killer.name.clone()),
            victim: Some(me.clone()),
            killer_team: killer.team.clone(),
            victim_team: own,
            team_involved: true,
            player_involved: true,
            from_death_screen: true,
            ..Default::default()
        });
    }
    if !new.is_empty() {
        m.kills.extend(new);
        m.kills.sort_by_key(|k| k.t_ms);
    }
}

/// A death the reads found (not one the board added).
fn counted_death(e: &Event) -> bool {
    e.kind == EventKind::Death && e.source != Source::Scoreboard && !matches!(e.status, EventStatus::Removed | EventStatus::Inferred | EventStatus::Duplicate | EventStatus::Misread)
}

/// Where a new banner's death screen ends: through its returns after the
/// replay (the respawn countdown), until the next new banner.
fn banner_end(all: &[DeathBanner], b: &DeathBanner) -> i64 {
    let mut end = b.end_ms;
    let mut later: Vec<&DeathBanner> = all.iter().filter(|x| x.start_ms > b.start_ms).collect();
    later.sort_by_key(|x| x.start_ms);
    for x in later {
        if x.fresh == Some(true) || x.start_ms > end + BANNER_BACK_MS {
            break;
        }
        if x.fresh == Some(false) {
            end = end.max(x.end_ms);
        }
    }
    end
}

/// The spans you were dead in, one per death the reads found: from its
/// death banner when the footage was checked for them (through the replay
/// and the respawn countdown), else up to `DOWN_MAX_MS`; cut short by a
/// revive of you.
fn dead_spans(m: &Match, banners: Option<&[DeathBanner]>, revived_me: &[i64]) -> Vec<(i64, i64)> {
    let mut deaths: Vec<i64> = m.events.iter().filter(|e| counted_death(e)).map(|e| e.t_ms).collect();
    deaths.sort();
    let bs: Vec<&DeathBanner> = banners.map(|all| new_banners(m, all)).unwrap_or_default();
    let claimed = claim_banners(&deaths, &bs.iter().map(|b| b.start_ms).collect::<Vec<_>>());
    deaths
        .iter()
        .zip(claimed)
        .map(|(&t, c)| {
            let (a, b) = match (c, banners) {
                (Some(j), Some(all)) => (bs[j].start_ms.min(t), banner_end(all, bs[j])),
                _ => (t, t + DOWN_MAX_MS),
            };
            // The banner goes as you're brought back, the row of it is read up
            // to a picture later: what is under that row came before it.
            let b = revived_me.iter().copied().filter(|r| *r > t).min().map_or(b, |r| if r <= b + REVIVE_ROW_LATE_MS { r } else { b });
            (a, b.max(a))
        })
        .collect()
}

/// New death banners ("ELIMINATED BY" read on the bar) that no death goes
/// with: deaths the reads missed, to be looked at closely. With the round
/// they're in.
pub fn unclaimed_banners(s: &Session) -> Vec<(usize, DeathBanner)> {
    let mut out = Vec::new();
    if s.banners == 0 {
        return out;
    }
    for (i, m) in s.matches.iter().enumerate() {
        let bs = new_banners(m, &s.death_banners);
        let starts: Vec<i64> = bs.iter().map(|b| b.start_ms).collect();
        // One the owner took off had its banner too.
        let mut deaths: Vec<i64> = m.events.iter().filter(|e| counted_death(e) || (e.kind == EventKind::Death && off_by_hand(e))).map(|e| e.t_ms).collect();
        deaths.sort();
        let claimed = claim_banners(&deaths, &starts);
        for (j, b) in bs.iter().enumerate() {
            if b.fresh == Some(true) && !claimed.contains(&Some(j)) {
                out.push((i, (*b).clone()));
            }
        }
    }
    out
}

/// A death only the banner showed (no kill-feed row even on a close look):
/// added at the banner's start, labelled "from the death banner", the
/// killer as the bar or the player card named them. False if it's there.
pub fn add_banner_death(s: &mut Session, i: usize, b: &DeathBanner) -> bool {
    if i >= s.matches.len() || s.matches[i].events.iter().any(|e| e.kind == EventKind::Death && e.source == Source::DeathBanner && e.t_ms == b.start_ms) {
        return false;
    }
    s.push_event(i, b.start_ms, EventKind::Death, b.killer.clone(), Source::DeathBanner, 0.6);
    s.recompute();
    true
}

/// The names in two pictures of one title can read as different as "nahj"
/// and "NLINTX" (Las Vegas 2026-12-05 12:55, 10:18). Titles never stand
/// together and one stands still for as long as it shows (`TitleAt`): within
/// that time, with no picture that shows it in another place and no higher
/// total under it, it is one title and one event, unless both names are
/// players of the round and not the same one (POPPY and SIGRID are as wide).
/// An event told by its score line first has its title later, and goes by that
/// one's time: it was left out here, and LoMruSp2's assist, told by its score
/// line in one look and by his title ("TOWN", a marker over it) in the other,
/// counted twice (Galaxy 2026-12-22 20:31, 14:16).
fn one_event_per_title(m: &mut Match) {
    for kind in [EventKind::Elim, EventKind::Assist, EventKind::Revive] {
        let heads: Vec<&lobby::PopupHead> = m.popup_heads.iter().filter(|h| h.kind == kind).collect();
        let player = |e: &Event| e.detail.clone().filter(|d| m.lobby.players.iter().any(|p| p.name == *d));
        let title = |e: &Event| {
            let late = |h: &&&lobby::PopupHead| (e.t_ms..=e.t_ms + crate::detector::MERGE_HOLD_MS).contains(&h.t_ms) && e.raw_detail.as_ref() == Some(&h.name_raw);
            heads.iter().find(|h| h.t_ms == e.t_ms).or_else(|| heads.iter().find(late)).copied()
        };
        // Told by a title of its own (not by a score line alone).
        let mut ev: Vec<(usize, &lobby::PopupHead)> = (0..m.events.len())
            .filter(|&i| m.events[i].kind == kind && matches!(m.events[i].source, Source::Popup | Source::Merged) && m.events[i].status != EventStatus::Removed && !m.events[i].user_locked)
            .filter(|&i| kind == EventKind::Revive || m.events[i].raw_detail.is_some())
            .filter_map(|i| Some((i, title(&m.events[i])?)))
            .collect();
        ev.sort_by_key(|(i, h)| (h.t_ms, m.events[*i].t_ms));
        let mut again = Vec::new();
        let mut kept: Option<(usize, i64)> = None;
        for (n, &(i, h)) in ev.iter().enumerate() {
            let (e, up) = (&m.events[i], h.t_ms);
            let next = ev.get(n + 1).map_or(i64::MAX, |(_, h)| h.t_ms);
            let same = kept.filter(|&(k, was_up)| {
                let k = &m.events[k];
                if matches!((player(k), player(e)), (Some(a), Some(b)) if a != b) || up - was_up > crate::pairing::HEAD_SPAN_MS {
                    return false;
                }
                let (was, now): (Vec<&lobby::PopupHead>, Vec<&lobby::PopupHead>) = heads.iter().copied().filter(|h| h.t_ms >= was_up && h.t_ms < next && h.t_ms - up <= crate::pairing::HEAD_SPAN_MS).partition(|h| h.t_ms < up);
                let places: Vec<Option<bool>> = was.iter().flat_map(|a| now.iter().map(|b| a.at.same_place(&b.at))).collect();
                let more = now.iter().find(|h| h.at.total.is_some()).is_some_and(|b| was.iter().max_by_key(|h| h.at.total).is_some_and(|a| b.at.more_than(&a.at)));
                !more && (places.contains(&Some(true)) || !places.contains(&Some(false)))
            });
            // The one whose name is known stays, else the one seen first.
            let rank = |e: &Event| (player(e).is_none(), e.t_ms);
            match same {
                Some((k, _)) if rank(e) < rank(&m.events[k]) => {
                    again.push(k);
                    kept = Some((i, up));
                }
                Some(_) => again.push(i),
                None => kept = Some((i, up)),
            }
        }
        for i in again {
            m.events[i].status = EventStatus::Duplicate;
        }
    }
}

/// Joins your elims to their pop-ups, the one place it is done: an elim
/// with a kill-feed row of you eliminating that player and a pop-up naming
/// them becomes one `Merged` event. Run once the names are settled and the
/// second readings marked. Each row and each pop-up serves one elim, paired
/// in the order they came (`crate::pairing`).
///
/// A pop-up names a player by its header reads (`head_names`, one per
/// `popup_heads`) or by its ELIMINATION event, whose name (where its own was
/// unreadable) is the row's it came with.
fn join_pop_ups(m: &mut Match, head_names: &[Option<String>]) {
    let me = m.lobby.me().to_string();
    let me = |n: &Option<String>| !me.is_empty() && n.as_deref() == Some(me.as_str());
    let live = |e: &Event| !matches!(e.status, EventStatus::Removed | EventStatus::Inferred | EventStatus::Duplicate | EventStatus::Misread);
    let mut victims: Vec<String> = m.events.iter().filter(|e| e.kind == EventKind::Elim && live(e)).filter_map(|e| e.detail.clone()).collect();
    victims.sort();
    victims.dedup();
    for v in victims {
        let elims: Vec<usize> = (0..m.events.len()).filter(|&i| m.events[i].kind == EventKind::Elim && live(&m.events[i]) && m.events[i].detail.as_ref() == Some(&v)).collect();
        let times: Vec<i64> = elims.iter().map(|&i| m.events[i].t_ms).collect();
        let rows: Vec<i64> = m.kills.iter().filter(|k| !k.duplicate && !k.team_wipe && !k.revive && !k.team_kill() && me(&k.killer) && k.victim.as_ref() == Some(&v)).map(|k| k.t_ms).collect();
        // Every sighting of a pop-up naming them; those close together are
        // one pop-up, counted from its first.
        let mut seen: Vec<i64> = m
            .popup_heads
            .iter()
            .zip(head_names)
            .filter(|(h, n)| h.kind == EventKind::Elim && n.as_ref() == Some(&v))
            .map(|(h, _)| h.t_ms)
            .chain(m.events.iter().filter(|e| e.kind == EventKind::Elim && e.source == Source::Popup && !matches!(e.status, EventStatus::Removed | EventStatus::Misread) && e.detail.as_ref() == Some(&v)).map(|e| e.t_ms))
            .collect();
        seen.sort();
        let pop_ups: Vec<i64> = seen.iter().enumerate().filter(|&(i, t)| i == 0 || t - seen[i - 1] > crate::pairing::HEAD_GROUP_GAP_MS).map(|(_, t)| *t).collect();
        let row_of = crate::pairing::pair(&times, &rows, ELIM_REREAD_MS, ELIM_REREAD_MS);
        let pop_up_of = crate::pairing::pair(&times, &pop_ups, ELIM_REREAD_MS, ELIM_REREAD_MS);
        for (n, &i) in elims.iter().enumerate() {
            let e = &mut m.events[i];
            if row_of[n].is_some() && pop_up_of[n].is_some() && matches!(e.source, Source::Popup | Source::Killfeed) {
                e.source = Source::Merged;
                e.confidence = (e.confidence + 0.2).min(1.0);
            }
        }
    }
}

/// An elimination or death of yours taken from a kill-feed row by a name like
/// yours, where the row's names, matched to the board since, are other
/// players': "PofeHips > Gmisszv" is no kill of Pofe's.
fn not_your_rows(m: &mut Match) {
    let Match { events, kills, lobby, .. } = m;
    let others = |n: &Option<String>| lobby.players.iter().any(|p| !p.is_player && Some(&p.name) == n.as_ref()) && n.as_deref() != Some(lobby.me());
    for e in events.iter_mut().filter(|e| matches!(e.kind, EventKind::Elim | EventKind::Death) && e.source == Source::Killfeed && !e.user_locked) {
        let Some(who) = e.raw_detail.as_deref() else { continue };
        let mut rows = kills
            .iter()
            .filter(|k| k.t_ms == e.t_ms && !k.team_wipe)
            .map(|k| if e.kind == EventKind::Elim { (&k.killer, &k.victim_raw) } else { (&k.victim, &k.killer_raw) })
            .filter(|(_, other)| crate::text::name_similarity(other, who) >= 0.75)
            .peekable();
        if rows.peek().is_some() && rows.all(|(side, _)| others(side)) {
            e.status = EventStatus::Misread;
        }
    }
}

/// What a death banner's `killer` says where the bar read "ELIMINATED SELF".
pub const BAR_SELF: &str = "ELIMINATED SELF";
/// And where it read "ELIMINATED BY A HAZARD": the word the death screen has for it.
pub const BAR_HAZARD: &str = "Hazard";

fn reconcile_with_killfeed(m: &mut Match, next_id: &mut u32, board_gaps: bool, banners: Option<&[DeathBanner]>, unread: &[(i64, i64)]) {
    use crate::text::name_similarity;
    for e in &mut m.events {
        if matches!(e.status, EventStatus::Duplicate | EventStatus::Misread) {
            e.status = EventStatus::Unverified;
        }
    }
    not_your_rows(m);
    one_event_per_title(m);
    // What the board filled in is worked out again at the end.
    m.events.retain(|e| e.source != Source::Scoreboard || e.user_locked);
    // Mid-round the detector still holds a death for a few seconds while its
    // sources merge; the killfeed row is already here. Wait for the round.
    if m.ended_ms.is_none() {
        return;
    }
    let me = m.lobby.me().to_string();
    let me = |n: &Option<String>| !me.is_empty() && n.as_deref() == Some(me.as_str());
    let live = |e: &Event| !matches!(e.status, EventStatus::Removed | EventStatus::Inferred | EventStatus::Duplicate | EventStatus::Misread);
    let enemy = |n: &str| m.lobby.players.iter().any(|p| p.name == n && p.team.is_some() && p.team.as_deref() != Some(lobby::OWN_SLOT));

    let usable = |k: &&KillRec| !k.duplicate && !k.team_wipe;
    // A killer not made out: in an enemy colour ("IQ"), or not even that.
    let unread_enemy = |k: &KillRec| k.killer_raw == crate::detector::UNREAD_KILLER && k.killer_team.as_deref() != Some(lobby::OWN_SLOT);
    // Rows of you going down, and revives of you.
    let feed: Vec<(i64, String, Option<String>)> = m
        .kills
        .iter()
        .filter(usable)
        // Your self-eliminations too ("> HotGerere", Quick Cash 2026-12-04
        // 17:16, 10:04): a death the board counts.
        .filter(|k| !k.revive && me(&k.victim) && (k.killer.as_deref().is_some_and(enemy) || unread_enemy(k) || k.self_kill || k.team_kill()))
        .map(|k| (k.t_ms, k.killer.clone().unwrap_or_else(|| UNKNOWN_KILLER.to_string()), k.killer_team.clone()))
        .collect();
    let revived_me: Vec<i64> = m.kills.iter().filter(usable).filter(|k| k.revive && me(&k.victim)).map(|k| k.t_ms).collect();
    // Rows the kill feed's stack order told apart: each its own event.
    let stacked: Vec<i64> = m.kills.iter().filter(usable).filter(|k| k.second).map(|k| k.t_ms).collect();
    let revived = |who: &str, a: i64, b: i64| m.kills.iter().filter(usable).any(|k| k.revive && k.victim.as_deref() == Some(who) && k.t_ms > a && k.t_ms <= b);
    // The killfeed row for a death read at `d`: the death screen shows with
    // (or a moment after) the row.
    let row_for = |d: i64| feed.iter().map(|f| f.0).filter(|r| *r >= d - 4_000 && *r <= d + 8_000).min_by_key(|r| (r - d).abs());
    // Rows of you eliminating someone.
    let my_rows: Vec<i64> = m.kills.iter().filter(usable).filter(|k| !k.revive && !k.team_kill() && me(&k.killer) && !me(&k.victim)).map(|k| k.t_ms).collect();

    // Deaths: nobody dies twice within 15 s without being revived in between
    // (the respawn timer alone is longer), unless two separate rows show it.
    let mut idx: Vec<usize> = (0..m.events.len()).filter(|&i| m.events[i].kind == EventKind::Death && live(&m.events[i])).collect();
    idx.sort_by_key(|&i| m.events[i].t_ms);
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for &i in &idx {
        let b = &m.events[i];
        let join = groups.last().is_some_and(|g| {
            let a = &m.events[*g.last().unwrap()];
            let first = m.events[g[0]].t_ms;
            let gap = b.t_ms - a.t_ms;
            let same_killer = match (&a.detail, &b.detail) {
                (Some(x), Some(y)) => x == y,
                _ => true,
            };
            let two_rows = matches!((row_for(a.t_ms), row_for(b.t_ms)), (Some(x), Some(y)) if (x - y).abs() > 2_000);
            let revive_between = revived_me.iter().any(|r| *r > a.t_ms && *r <= b.t_ms);
            // A long wait to respawn (tournaments: ~50 s): the death screen
            // lost for a moment and read again, naming the same killer, with
            // no killfeed row of its own (a second death shows one).
            let named_same = matches!((&a.detail, &b.detail), (Some(x), Some(y)) if name_similarity(x, y) >= 0.75);
            let screen_again = b.source == Source::DeathScreen && named_same && b.t_ms - first <= SAME_DEATH_SCREEN_MS && !revive_between && row_for(b.t_ms).is_none();
            (gap <= 3_000 && same_killer) || (gap <= 15_000 && b.t_ms - first <= 25_000 && !revive_between && !two_rows) || screen_again
        });
        if join {
            groups.last_mut().unwrap().push(i);
        } else {
            groups.push(vec![i]);
        }
    }
    let mut dup: Vec<usize> = Vec::new();
    for g in groups.iter().filter(|g| g.len() > 1) {
        // Keep the best reading: one the user confirmed, one with a killfeed
        // row, one naming a real enemy, the most confident, the earliest.
        let key = |i: usize| {
            let e = &m.events[i];
            (e.user_locked, row_for(e.t_ms).is_some(), e.detail.as_deref().is_some_and(enemy))
        };
        let keep = *g
            .iter()
            .max_by(|&&x, &&y| {
                key(x)
                    .cmp(&key(y))
                    .then(m.events[x].confidence.partial_cmp(&m.events[y].confidence).unwrap_or(std::cmp::Ordering::Equal))
                    .then(m.events[y].t_ms.cmp(&m.events[x].t_ms))
            })
            .unwrap();
        dup.extend(g.iter().copied().filter(|&i| i != keep && !m.events[i].user_locked));
    }

    // Elims: readings of the same victim a few seconds apart are one kill
    // per killfeed row of it. An instant revive and the same kill again
    // shows a second row (enemy revives never show in your killfeed, so the
    // rows are the evidence); a re-read under another spelling doesn't.
    let mut idx: Vec<usize> = (0..m.events.len()).filter(|&i| m.events[i].kind == EventKind::Elim && live(&m.events[i])).collect();
    idx.sort_by_key(|&i| m.events[i].t_ms);
    let mut clusters: Vec<(String, Vec<usize>)> = Vec::new();
    // Re-reads the killfeed proves (fewer rows than readings): the board
    // never brings these back; a shortfall is a missed kill, not this one.
    let mut proven: Vec<usize> = Vec::new();
    // Rows whose own pop-up was read too: no other pop-up is theirs.
    let mut with_pop_up: Vec<usize> = Vec::new();
    for &i in &idx {
        let Some(victim) = m.events[i].detail.clone() else { continue };
        let t = m.events[i].t_ms;
        // A row stays up ~7 s and its last reads can be garbled into another
        // spelling (Bernal: "EDbkR" 6.5 s after ZAR.JADDAM).
        match clusters.iter_mut().rev().find(|(v, g)| *v == victim && t - m.events[*g.last().unwrap()].t_ms <= ELIM_REREAD_MS) {
            Some((_, g)) if !revived(&victim, m.events[*g.last().unwrap()].t_ms, t) => g.push(i),
            _ => clusters.push((victim, vec![i])),
        }
    }
    for (victim, g) in clusters.iter().filter(|(_, g)| g.len() > 1) {
        let (first, last) = (m.events[g[0]].t_ms, m.events[*g.last().unwrap()].t_ms);
        let rows: Vec<i64> = m
            .kills
            .iter()
            .filter(usable)
            .filter(|k| !k.revive && me(&k.killer) && k.victim.as_deref() == Some(victim.as_str()) && k.t_ms >= first - 3_000 && k.t_ms <= last + 1_000)
            .map(|k| k.t_ms)
            .collect();
        let mut keep: Vec<usize> = g.iter().copied().filter(|&i| m.events[i].user_locked).collect();
        // Each row keeps the reading nearest to it, its own before a
        // pop-up's: the kill feed is the main source.
        for r in &rows {
            if let Some(&i) = g.iter().filter(|i| !keep.contains(i)).min_by_key(|&&i| ((m.events[i].t_ms - r).abs(), m.events[i].source == Source::Popup)) {
                keep.push(i);
            }
        }
        if keep.is_empty() {
            // No row: keep the most confident reading.
            let best = *g.iter().max_by(|&&a, &&b| m.events[a].confidence.partial_cmp(&m.events[b].confidence).unwrap_or(std::cmp::Ordering::Equal).then(m.events[b].t_ms.cmp(&m.events[a].t_ms))).unwrap();
            keep.push(best);
        }
        if !rows.is_empty() {
            proven.extend(g.iter().copied().filter(|i| !keep.contains(i)));
        }
        dup.extend(g.iter().copied().filter(|i| !keep.contains(i)));
        if g.iter().any(|&i| m.events[i].source == Source::Popup) {
            with_pop_up.extend(keep);
        }
    }
    // A pop-up naming the victim and a feed row a moment later that garbled
    // the name (Skyway 2026-12-04, 10:30: pop-up "Cepucm", row "HotGerere >
    // Cku"): one kill when only one row of yours is there. Left to the board
    // like any likely re-read; the pop-up's name stays.
    let team_of = |e: &Event| e.team.clone().or_else(|| e.detail.as_deref().and_then(|n| m.lobby.players.iter().find(|p| p.name == n)).and_then(|p| p.team.clone()));
    // A pop-up nobody's name was read in gives way to the row instead.
    let popups: Vec<usize> = idx.iter().copied().filter(|&i| m.events[i].source == Source::Popup).collect();
    for p in popups {
        if dup.contains(&p) {
            continue;
        }
        let tp = m.events[p].t_ms;
        if my_rows.iter().filter(|r| **r >= tp - 3_000 && **r <= tp + 8_000).count() > 1 {
            continue;
        }
        let other = idx.iter().copied().find(|&k| {
            let e = &m.events[k];
            k != p && !dup.contains(&k) && !with_pop_up.contains(&k) && !e.user_locked && e.source == Source::Killfeed && e.detail != m.events[p].detail && (e.t_ms - tp).abs() <= POPUP_ROW_MS && match (team_of(e), team_of(&m.events[p])) {
                (Some(a), Some(b)) => a == b,
                _ => true,
            }
        });
        if let Some(k) = other {
            dup.push(if m.events[p].detail.is_some() { k } else { p });
        }
    }

    // The scoreboard has the final say: between two board reads, readings
    // only become duplicates down to the count the board shows (two deaths
    // 7 s apart are real if it counts both; a revive can go unread). After
    // the last read there's nothing to check against, so the rules decide.
    let reads: Vec<(i64, ScoreRow)> = m.scoreboards.iter().filter(|s| !s.rejected).map(|s| (s.t_ms, s.row.clone())).collect();
    let mut confirmed_dup: Vec<usize> = Vec::new();
    for (kind, stat) in [(EventKind::Death, "deaths"), (EventKind::Elim, "elims")] {
        let (mut prev_t, mut prev_v) = (i64::MIN, 0i64);
        for (t, row) in &reads {
            let Some(v) = row.get(stat) else { continue };
            let in_window = |e: &Event| e.kind == kind && e.t_ms > prev_t && e.t_ms <= *t && live(e);
            let detected = m.events.iter().filter(|e| in_window(e)).count() as i64;
            let mut surplus = (detected - (v - prev_v)).max(0);
            for &i in dup.iter().filter(|&&i| in_window(&m.events[i])) {
                if surplus > 0 {
                    confirmed_dup.push(i);
                    surplus -= 1;
                }
            }
            (prev_t, prev_v) = (*t, v);
        }
        confirmed_dup.extend(dup.iter().copied().filter(|&i| m.events[i].kind == kind && m.events[i].t_ms > prev_t));
    }
    for i in confirmed_dup.into_iter().chain(proven) {
        m.events[i].status = EventStatus::Duplicate;
    }

    // The death banners, once the footage was checked: each new banner is
    // one death. A death with no new banner of its own is the death screen
    // read again (Las Vegas Final 2026-12-04 at 4:06, Skyway 20:57 at
    // 9:53), whatever the board says, when it also has no kill-feed row of
    // its own (none, or the row of an earlier death: same killer, same
    // colour). The row is the main proof: a death the kill feed shows stays
    // with no banner (a defib revive within ~2 s shows none). And only with
    // no sign of you alive since the death before it (a revive of you, an
    // event of yours, a kill-feed row of yours) can a death screen be one
    // read again: after them it's a new death, its row unread (a
    // self-elimination's "> HotGerere", 2026-12-04 17:16 at 10:04; Skyway
    // 22:23 at 3:48; Monaco 16:00 at 8:58). The banners alone don't say how
    // long you stayed dead (the replay between them). Where the footage
    // couldn't be read, no banner says nothing.
    let mut late_rows: Vec<(i64, i64)> = Vec::new();
    if let Some(all) = banners {
        let bs = new_banners(m, all);
        let starts: Vec<i64> = bs.iter().map(|b| b.start_ms).collect();
        let mut idx: Vec<usize> = (0..m.events.len()).filter(|&i| counted_death(&m.events[i])).collect();
        idx.sort_by_key(|&i| m.events[i].t_ms);
        let claimed = claim_banners(&idx.iter().map(|&i| m.events[i].t_ms).collect::<Vec<_>>(), &starts);
        let my_acts: Vec<i64> = m.kills.iter().filter(usable).filter(|k| me(&k.killer) && !me(&k.victim)).map(|k| k.t_ms).chain(m.events.iter().filter(|e| live(e) && matches!(e.kind, EventKind::Elim | EventKind::Assist | EventKind::Revive)).map(|e| e.t_ms)).collect();
        let mut gone = vec![false; idx.len()];
        let mut used: Vec<(i64, String, Option<String>)> = Vec::new();
        for (n, &i) in idx.iter().enumerate() {
            let t = m.events[i].t_ms;
            let prev = (0..n).rev().find(|&p| !gone[p]).map(|p| m.events[idx[p]].t_ms);
            let still_dead = prev.is_some_and(|p| t - p <= SAME_DEATH_SCREEN_MS && !revived_me.iter().any(|r| *r > p && *r < t) && !my_acts.iter().any(|a| *a > p + 3_000 && *a < t));
            let row = feed.iter().filter(|f| f.0 >= t - 4_000 && f.0 <= t + 8_000).min_by_key(|f| (f.0 - t).abs()).cloned();
            // A row the stack order told apart is its own row, whatever the
            // time (Las Vegas 2026-12-04 round 1: BolidZpuik twice, 10 s apart).
            let own_row = row.clone().filter(|r| !used.iter().any(|u| u.0 == r.0 || (!stacked.contains(&r.0) && u.1 == r.1 && u.2 == r.2 && (r.0 - u.0).abs() <= SAME_ROW_MS)));
            let e = &mut m.events[i];
            let looked = !unread.iter().any(|&(a, b)| a <= t && t <= b + BANNER_AFTER_DEATH_MS);
            if looked && claimed[n].is_none() && own_row.is_none() && still_dead && !e.user_locked && e.source != Source::Manual {
                log::info!("death at {} has no new death banner and no kill-feed row of its own: read again", t);
                gone[n] = true;
                e.status = EventStatus::Duplicate;
                continue;
            }
            // The feed was covered when the row came in (the TAB board over it,
            // Nozomi 2026-12-04 18:31, R1 9:23: read at 9:31): the banner has
            // the moment you died.
            if let Some(at) = claimed[n].filter(|&j| bs[j].fresh == Some(true)).map(|j| starts[j]).filter(|at| t - at > ROW_IN_VIEW_MS && !e.user_locked) {
                e.t_ms = at;
                if let Some(r) = &own_row {
                    late_rows.push((r.0, at));
                }
            }
            used.extend(row);
            // The bar's name is read clean, and it says who did it: over the
            // death screen's and the kill feed's (2026-12-27, 18:05 to 20:34).
            if let Some(k) = claimed[n].and_then(|j| bs[j].killer.as_deref()) {
                // "ELIMINATED SELF" or "BY A HAZARD": nobody else did it.
                if [BAR_SELF, BAR_HAZARD].contains(&k) && e.user_who.is_none() {
                    e.detail = Some(m.lobby.me().to_string()).filter(|n| !n.is_empty());
                    e.team = Some(lobby::OWN_SLOT.to_string());
                    continue;
                }
                let known = |n: &str| m.lobby.players.iter().any(|p| p.name == n);
                if e.user_who.is_none() {
                    // Like the whole of it ("ALISUGANP COBA" is Alisuganp_Coba), or a
                    // word (a tag in front). As like as another: the whole, then
                    // the one read before.
                    let whole = |n: &str| crate::text::bar_similarity(n, k);
                    let like = |n: &str| k.split_whitespace().map(|w| crate::text::bar_similarity(n, w)).fold(whole(n), f32::max);
                    let best = |a: &&lobby::LobbyPlayer, b: &&lobby::LobbyPlayer| {
                        let same = |p: &lobby::LobbyPlayer| e.detail.as_deref() == Some(p.name.as_str());
                        like(&a.name).total_cmp(&like(&b.name)).then(whole(&a.name).total_cmp(&whole(&b.name))).then(same(a).cmp(&same(b)))
                    };
                    let others = || m.lobby.players.iter().filter(|p| p.team.is_some() && !p.is_player);
                    let clear = others().filter(|p| like(&p.name) >= 0.75).max_by(best);
                    // A poor read ("TRIAMOX") says it where nothing else does: the
                    // enemy far closer to it than all others (TrillMoth).
                    let poor = || {
                        let mut near: Vec<_> = others().filter(|p| p.team.as_deref() != Some(lobby::OWN_SLOT)).map(|p| (like(&p.name), p)).collect();
                        near.sort_by(|a, b| b.0.total_cmp(&a.0));
                        let next = near.get(1).map_or(0.0, |l| l.0);
                        near.first().filter(|(s, _)| *s >= 0.5 && s - next >= 0.25).map(|(_, p)| *p)
                    };
                    let found = clear.or_else(|| poor().filter(|_| !e.detail.as_deref().is_some_and(known)));
                    if let Some(p) = found {
                        e.detail = Some(p.name.clone());
                        e.team = p.team.clone();
                    }
                }
            }
        }
    }
    let moved = |t: i64| late_rows.iter().find(|l| l.0 == t).map_or(t, |l| l.1);
    let feed: Vec<(i64, String, Option<String>)> = feed.iter().map(|f| (moved(f.0), f.1.clone(), f.2.clone())).collect();
    for k in m.kills.iter_mut().filter(|k| !k.revive && !k.duplicate && me(&k.victim)) {
        k.t_ms = moved(k.t_ms);
    }
    if !late_rows.is_empty() {
        m.kills.sort_by_key(|k| k.t_ms);
        m.events.sort_by_key(|e| e.t_ms);
    }

    // A row whose event the owner took off brings no new one; nor does the
    // row of one the owner added or named, whose name isn't the row's. One
    // event, one row.
    let hand: Vec<(EventKind, i64, Option<String>)> = m
        .events
        .iter()
        .filter(|e| off_by_hand(e) || (live(e) && (e.source == Source::Manual || e.user_who.is_some())))
        .map(|e| (e.kind, e.t_ms, e.detail.clone().filter(|_| e.source != Source::Manual && e.user_who.is_none())))
        .collect();
    // Of the rows no other event of the round explains, the ones that are
    // theirs: the nearest go together first.
    let theirs = |kind: EventKind, rows: &[(i64, Option<String>)]| -> Vec<bool> {
        let mut near: Vec<(i64, usize, usize)> = Vec::new();
        for (h, (_, at, name)) in hand.iter().enumerate().filter(|(_, h)| h.0 == kind) {
            for (r, (t, who)) in rows.iter().enumerate() {
                if (at - t).abs() <= HAND_MS && !matches!((name, who), (Some(a), Some(b)) if name_similarity(a, b) < 0.75) {
                    near.push(((at - t).abs(), h, r));
                }
            }
        }
        near.sort();
        let (mut used, mut out) = (vec![false; hand.len()], vec![false; rows.len()]);
        for (_, h, r) in near {
            if !used[h] && !out[r] {
                (used[h], out[r]) = (true, true);
            }
        }
        out
    };
    let mut deaths: Vec<i64> = m.events.iter().filter(|e| e.kind == EventKind::Death && live(e)).map(|e| e.t_ms).collect();
    let mut add = Vec::new();
    let died = |deaths: &[i64], t: i64| deaths.iter().any(|d| *d >= t - 8_000 && *d <= t + 4_000);
    let open: Vec<_> = feed.iter().filter(|f| !died(&deaths, f.0)).cloned().collect();
    let owners = theirs(EventKind::Death, &open.iter().map(|f| (f.0, Some(f.1.clone()))).collect::<Vec<_>>());
    for ((t, killer, team), by_owner) in open.into_iter().zip(owners) {
        if by_owner || died(&deaths, t) {
            continue;
        }
        // Still dead from an earlier death unless revived since.
        let prev = deaths.iter().copied().filter(|d| *d < t).max();
        if prev.is_some_and(|p| t - p < 25_000 && !revived_me.iter().any(|r| *r > p && *r < t)) {
            continue;
        }
        deaths.push(t);
        let id = (*next_id).max(1);
        *next_id = id + 1;
        add.push(Event {
            id,
            t_ms: t,
            kind: EventKind::Death,
            detail: Some(killer),
            raw_detail: None,
            team,
            source: Source::Killfeed,
            confidence: 0.75,
            status: EventStatus::Confirmed,
            range_start_ms: None,
            user_locked: false,
            user_who: None,
        });
    }
    // Your elims the detector missed: a readable row of you eliminating an
    // enemy, with no reading of that player's elim near it, is an elim at
    // the row's time (Quick Cash 2026-12-04 16:00: "HotGerere > Nix" at
    // 5:35). Any reading near it counts, a duplicate too: never a second one.
    let mine: Vec<(i64, String, Option<String>)> = m
        .kills
        .iter()
        .filter(usable)
        .filter(|k| !k.revive && !k.self_kill && me(&k.killer) && k.victim.as_deref().is_some_and(enemy))
        .map(|k| (k.t_ms, k.victim.clone().unwrap(), k.victim_team.clone()))
        .collect();
    let seen = |e: &Event, t: i64, victim: &str| e.kind == EventKind::Elim && e.status != EventStatus::Removed && (e.t_ms - t).abs() <= ELIM_REREAD_MS && e.detail.as_deref() == Some(victim);
    let open: Vec<_> = mine.into_iter().filter(|(t, v, _)| !m.events.iter().any(|e| seen(e, *t, v))).collect();
    let owners = theirs(EventKind::Elim, &open.iter().map(|o| (o.0, Some(o.1.clone()))).collect::<Vec<_>>());
    for ((t, victim, team), by_owner) in open.into_iter().zip(owners) {
        if by_owner || add.iter().any(|e| seen(e, t, &victim)) {
            continue;
        }
        let id = (*next_id).max(1);
        *next_id = id + 1;
        add.push(Event { id, t_ms: t, kind: EventKind::Elim, detail: Some(victim), raw_detail: None, team, source: Source::Killfeed, confidence: 0.75, status: EventStatus::Confirmed, range_start_ms: None, user_locked: false, user_who: None });
    }
    // Your revives: the "revived" pop-up is easy to miss, the row of you
    // reviving a teammate isn't (Quick Cash bots 2026-12-04 17:16: 3 rows,
    // no pop-up read). One with no revive near it is one at the row's time.
    let gave: Vec<(i64, Option<String>)> = m
        .kills
        .iter()
        .filter(usable)
        .filter(|k| k.revive && !k.no_credit && me(&k.killer) && !me(&k.victim) && k.victim_team.as_deref() == Some(lobby::OWN_SLOT))
        .map(|k| (k.t_ms, k.victim.clone()))
        .collect();
    // A row can be read late (first seen under the TAB board or the death
    // screen): a revive pop-up up to 10 s before it, naming nobody or the same
    // teammate, is the row's revive (Monaco 2026-12-04 16:00 R1 5:04/5:11).
    // Early only when it began as another row whose names couldn't be read
    // ("HotGerere > IKexuHoIdue" in pink light, pushed down by the revive:
    // Monaco 2026-12-30 20:39, R2, 14:03/14:11): a pop-up up to 10 s after it is
    // its revive if it names the same teammate, who didn't go down in between.
    let downs: Vec<(i64, String)> = m.kills.iter().filter(usable).filter(|k| !k.revive).filter_map(|k| Some((k.t_ms, k.victim.clone()?))).collect();
    let went_down = |who: &Option<String>, a: i64, b: i64| downs.iter().any(|(t, v)| *t > a && *t < b && who.as_deref().is_some_and(|w| crate::text::name_similarity(v, w) >= 0.6));
    let same_mate = |e: &Event, who: &Option<String>| match (e.detail.as_deref(), who.as_deref()) {
        (Some(d), Some(w)) => crate::text::name_similarity(d, w) >= 0.6,
        _ => true,
    };
    let seen = |e: &Event, t: i64, who: &Option<String>| e.kind == EventKind::Revive && e.status != EventStatus::Removed && ((e.t_ms - t).abs() <= 6_000 || (t > e.t_ms && t - e.t_ms <= 10_000 && same_mate(e, who)) || (e.t_ms > t && e.t_ms - t <= 10_000 && e.detail.is_some() && who.is_some() && same_mate(e, who) && !went_down(who, t, e.t_ms)));
    let open: Vec<_> = gave.into_iter().filter(|(t, who)| !m.events.iter().any(|e| seen(e, *t, who))).collect();
    let owners = theirs(EventKind::Revive, &open);
    for ((t, who), by_owner) in open.into_iter().zip(owners) {
        if by_owner || add.iter().any(|e| seen(e, t, &who)) {
            continue;
        }
        let id = (*next_id).max(1);
        *next_id = id + 1;
        add.push(Event { id, t_ms: t, kind: EventKind::Revive, detail: who, raw_detail: None, team: Some(lobby::OWN_SLOT.into()), source: Source::Killfeed, confidence: 0.75, status: EventStatus::Confirmed, range_start_ms: None, user_locked: false, user_who: None });
    }
    if !add.is_empty() {
        m.events.extend(add);
        m.events.sort_by_key(|e| e.t_ms);
    }
    if !board_gaps {
        return;
    }

    // The two gaps the board may fill, labelled "from the board"; any other
    // disagreement is only a note on the round (`calibrate`).
    let read = |e: &Event| e.source != Source::Scoreboard;
    let spans = dead_spans(m, banners, &revived_me);
    let mut add = Vec::new();
    let mut board_event = |t_ms: i64, range_start_ms: Option<i64>, kind: EventKind| {
        let id = (*next_id).max(1);
        *next_id = id + 1;
        Event { id, t_ms, kind, detail: None, raw_detail: None, team: None, source: Source::Scoreboard, confidence: 0.5, status: EventStatus::Confirmed, range_start_ms, user_locked: false, user_who: None }
    };

    // 1. Assists while you were dead: a teammate's kill then gives you one
    // with no pop-up (Skyway 2026-12-04 at 3:52 and 5:15). Where the board
    // counts more assists than the pop-ups between two reads, and a
    // teammate's kill no pop-up went with came while you were dead, the
    // assist goes in that span: a time range, not a made-up moment. More
    // such kills than the board's gap: one range over their spans.
    let (team_kills, team_victims): (Vec<i64>, Vec<(Option<String>, Option<String>)>) = m
        .kills
        .iter()
        .filter(usable)
        .filter(|k| !k.revive && !k.self_kill && k.killer_team.as_deref() == Some(lobby::OWN_SLOT) && !me(&k.killer) && k.victim_team.as_deref().is_some_and(|v| v != lobby::OWN_SLOT))
        .map(|k| (k.t_ms, (k.victim.clone(), k.victim_team.clone())))
        .unzip();
    // Each assist covers the one teammate kill it pairs with
    // (`crate::pairing`, the same rule as everywhere).
    let pops: Vec<i64> = m.events.iter().filter(|e| e.kind == EventKind::Assist && live(e)).map(|e| e.t_ms).collect();
    let mut taken = vec![false; team_kills.len()];
    for j in crate::pairing::pair(&pops, &team_kills, ASSIST_MATCH_MS, ASSIST_MATCH_MS).into_iter().flatten() {
        taken[j] = true;
    }
    // One the user kept, named or removed stays as they left it, and fills
    // its stretch: nothing is made up again there.
    let users = |kind: EventKind, a: i64, b: i64| m.events.iter().any(|e| e.kind == kind && e.source == Source::Scoreboard && e.user_locked && e.t_ms > a && e.t_ms <= b);
    // What the owner took off is missing against the board on purpose.
    let off = |kind: EventKind, w: &calibrate::BoardWindow| m.events.iter().filter(|e| e.kind == kind && off_by_hand(e) && e.source != Source::Scoreboard && e.t_ms > w.from_ms && e.t_ms <= w.to_ms).count() as i64;
    for w in calibrate::board_windows(m, EventKind::Assist, "assists", read) {
        let gap = w.gap - off(EventKind::Assist, &w);
        if gap <= 0 || users(EventKind::Assist, w.from_ms, w.to_ms) {
            continue;
        }
        let mut fit: Vec<usize> = Vec::new();
        let inside: Vec<(i64, i64)> = spans.iter().map(|&(a, b)| (a.max(w.from_ms), b.min(w.to_ms))).filter(|(a, b)| b > a).collect();
        let kills: Vec<(i64, i64)> = (0..team_kills.len())
            .filter(|&i| !taken[i])
            .filter_map(|i| inside.iter().copied().find(|&(a, b)| team_kills[i] > a && team_kills[i] <= b).inspect(|_| fit.push(i)))
            .collect();
        if kills.is_empty() {
            continue;
        }
        let n = (gap as usize).min(kills.len());
        let whole = (kills.iter().map(|s| s.0).min().unwrap(), kills.iter().map(|s| s.1).max().unwrap());
        for (a, b) in kills.iter().take(n) {
            let (a, b) = if n == kills.len() { (*a, *b) } else { whole };
            let mut e = board_event(b, Some(a), EventKind::Assist);
            // Whose it was, only where one elim alone fits.
            if let [i] = fit[..] {
                (e.detail, e.team) = team_victims[i].clone();
            }
            add.push(e);
        }
    }

    // 2. The death in the slow-motion knockout ending: no kill-feed row and
    // no death banner show it (Skyway 2026-12-04: the 8th death). When, from
    // the last board before the round's end to the last one after it (however
    // many there are), the board counts one more death than found (just one:
    // more means reads were missed), you were up at the end, and no death
    // banner in that stretch is left without its death, it goes at the
    // round's end.
    let at_end = m.ended_ms.and_then(|end| {
        let ws = calibrate::board_windows(m, EventKind::Death, "deaths", read);
        let over = ws.iter().position(|w| w.to_ms >= end - BOARD_AT_END_MS)?;
        Some((end, ws[over].from_ms, ws[over..].iter().map(|w| w.gap - off(EventKind::Death, w)).sum::<i64>()))
    });
    if let Some((end, from_ms, gap)) = at_end {
        let up_at_end = !spans.iter().any(|&(a, b)| a <= end && b >= end - 1_000);
        let bs: Vec<&DeathBanner> = banners.map(|all| new_banners(m, all)).unwrap_or_default();
        let mut deaths: Vec<i64> = m.events.iter().filter(|e| counted_death(e)).map(|e| e.t_ms).collect();
        deaths.sort();
        let claimed = claim_banners(&deaths, &bs.iter().map(|b| b.start_ms).collect::<Vec<_>>());
        let banner_left = bs.iter().enumerate().any(|(j, b)| b.fresh == Some(true) && b.start_ms > from_ms && b.start_ms <= end && !claimed.contains(&Some(j)));
        if gap == 1 && up_at_end && !banner_left && !users(EventKind::Death, i64::MIN, i64::MAX) {
            add.push(board_event(end, None, EventKind::Death));
        }
    }
    if !add.is_empty() {
        m.events.extend(add);
        m.events.sort_by_key(|e| e.t_ms);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sm() -> SessionManager {
        SessionManager::new("Ranger")
    }
    fn hud(m: &mut SessionManager, from: i64, to: i64) {
        let mut t = from;
        while t <= to {
            m.on_signal(&Signal::InMatch { t, clock: None });
            t += 1000;
        }
    }

    #[test]
    fn bots_tournament_placement_is_not_ranked() {
        // A tournament placement alone (bots, unranked) isn't a ranked game.
        let mut m = sm();
        hud(&mut m, 0, 20_000);
        let mut s = m.session.take().unwrap();
        apply_placement(&mut s, 1);
        assert!(s.ranked.is_none());
        assert!(s.tournament);
        assert_eq!(s.result, Some(EndKind::Victory));
        assert_eq!(s.matches[0].end_text.as_deref(), Some("1st place in the tournament"));
    }

    #[test]
    fn a_board_up_before_a_round_is_the_round_befores() {
        // Las Vegas 2026-12-04 21:43: round 2's end board, 20 s before round 3,
        // gave round 3 round 2's players.
        let row = |name: &str, elims| crate::lobby::RosterRow { name: name.into(), rgb: Some([166, 81, 1]), own: false, stats: ScoreRow { elims: Some(elims), ..Default::default() }, build: None, tag: None, rs: None, cells: true, drawn: None, y: None };
        let round = |index, a, b| Match { index, label: String::new(), started_ms: a, ended_ms: Some(b), end_kind: None, end_text: None, events: vec![], scoreboards: vec![], stats: Stats::default(), kills: vec![], roster_reads: vec![], chat: vec![], own_wipes: vec![], popup_heads: vec![], lobby: Default::default(), map: None, board_fills: vec![], objectives: vec![], through_by: None, cash: Default::default(), plates: vec![], opening_clock: None, health: Default::default(), awards: vec![], steals: vec![] };
        let mut m = sm();
        hud(&mut m, 0, 5_000);
        let mut s = m.session.take().unwrap();
        s.matches = vec![round(1, 0, 300_000), round(2, 340_000, 600_000)];
        let board = |t, name: &str, elims| Signal::Roster { t, rows: vec![row(name, elims)], teams: vec![] };
        // The next round's own board, all zeros, is the next round's.
        assert!(apply_round_signals(&mut s, &[board(322_000, "BOLIDZPUIK", 13), board(338_000, "YNETSLUDZYUUC", 0)]));
        let names = |i: usize| s.matches[i].roster_reads.iter().map(|r| r.rows[0].name.clone()).collect::<Vec<_>>();
        assert_eq!((names(0), names(1)), (vec!["BOLIDZPUIK".to_string()], vec!["YNETSLUDZYUUC".to_string()]));
    }

    #[test]
    fn team_deathmatch_is_never_a_tournament() {
        // Nozomi TDM 2026-12-04 18:31: a "Round 1" banner 9 s into the game
        // marked it a tournament. The mode read before it, after it, or only
        // from the footage after the game: never a tournament.
        let banner = |t| Signal::RoundBanner { t, label: "Round 1".into(), number: Some(1) };
        let tdm = |t| Signal::Mode { t, name: "Team Deathmatch".into(), tournament: false };
        // Mode first (menu), then the banner as the game starts.
        let mut m = sm();
        m.on_signal(&tdm(0));
        m.on_signal(&banner(1_000));
        hud(&mut m, 2_000, 20_000);
        assert!(!m.session.as_ref().unwrap().tournament);
        // Banner during play, then the mode.
        let mut m = sm();
        hud(&mut m, 0, 5_000);
        m.on_signal(&banner(6_000));
        m.on_signal(&tdm(7_000));
        m.on_signal(&banner(8_000));
        assert!(!m.session.as_ref().unwrap().tournament);
        // Banner live, the mode only from the footage.
        let mut m = sm();
        hud(&mut m, 0, 5_000);
        m.on_signal(&banner(6_000));
        let mut s = m.session.take().unwrap();
        assert!(s.tournament);
        apply_round_signals(&mut s, &[tdm(3_000)]);
        assert!(!s.tournament);
    }

    #[test]
    fn ranked_mode_text_makes_it_ranked() {
        let mut m = sm();
        hud(&mut m, 0, 20_000);
        let mut s = m.session.take().unwrap();
        s.mode = Some("Ranked Tournament".into());
        apply_placement(&mut s, 3);
        assert_eq!(s.ranked.as_ref().and_then(|r| r.placement_read), Some(3));
    }

    #[test]
    fn health_bar_alone_keeps_a_round_through_a_death() {
        // Stage 3: in a round only the health bar is read. A 30 s death (no
        // health bar) doesn't split it; with no end text read, it ends 5 s
        // after the last health bar once 150 s have passed without it.
        let mut m = sm();
        hud(&mut m, 0, 100_000);
        hud(&mut m, 130_000, 300_000);
        assert!(m.tick(400_000).is_empty());
        assert_eq!(m.session.as_ref().unwrap().matches.len(), 1);
        m.tick(451_000);
        let s = m.session.as_ref().unwrap();
        assert_eq!(s.matches.len(), 1);
        assert_eq!(s.matches[0].ended_ms, Some(305_000));
    }

    /// Two rounds, 0-100 s and 200-300 s, as a Stage 3 report has them: no
    /// in-round reads.
    fn two_rounds() -> Session {
        let mut m = sm();
        hud(&mut m, 0, 20_000);
        let mut s = m.session.take().unwrap();
        s.matches[0].ended_ms = Some(100_000);
        let mut r2 = s.matches[0].clone();
        r2.index = 1;
        r2.started_ms = 200_000;
        r2.ended_ms = Some(300_000);
        s.matches.push(r2);
        s.ended_ms = Some(300_000);
        s
    }

    fn elim(t: i64) -> Signal {
        Signal::Elim { t, victim: None, source: Source::Merged, confidence: 0.9 }
    }

    /// 27 December, 5:43 PM: the practice range stood in the list as a game on an
    /// unknown map. Its clock had begun at 30:00.
    #[test]
    fn the_practice_range_is_known_by_its_clock() {
        let with = |f: &dyn Fn(&mut Session)| {
            let mut s = two_rounds();
            s.matches.truncate(1);
            (s.mode, s.map, s.tournament, s.ranked, s.matches[0].map) = (None, None, false, None, None);
            s.matches[0].scoreboards.clear();
            s.matches[0].opening_clock = Some(1_780);
            f(&mut s);
            s.add_up();
            s.mode
        };
        assert_eq!(with(&|_| {}).as_deref(), Some("Practice Range"));
        // A round's own clock, and none read.
        for c in [Some(570), Some(840), Some(1_080), None] {
            assert_ne!(with(&|s| s.matches[0].opening_clock = c).as_deref(), Some("Practice Range"));
        }
        assert_eq!(with(&|s| s.mode = Some("Ranked".into())).as_deref(), Some("Ranked"));
        assert_ne!(with(&|s| s.map = Some("Bernal".into())).as_deref(), Some("Practice Range"));
        // Its recording goes: never one not read yet, or with a round's clock.
        let goes = |f: &dyn Fn(&mut Session)| {
            let mut s = two_rounds();
            s.matches.truncate(1);
            (s.mode, s.map, s.matches[0].map, s.ended_ms) = (None, None, None, Some(400_000));
            s.matches[0].scoreboards.clear();
            s.matches[0].opening_clock = Some(1_780);
            f(&mut s);
            is_practice_range(&s)
        };
        assert!(goes(&|_| {}) && goes(&|s| s.mode = Some("Practice Range".into())));
        assert!(!goes(&|s| s.ended_ms = None) && !goes(&|s| s.mode = Some("Quick Cash".into())) && !goes(&|s| s.map = Some("Monaco".into())));
        assert!(!goes(&|s| s.matches[0].events.push(Event { id: 1, t_ms: 90_000, kind: EventKind::Elim, detail: None, raw_detail: None, team: None, source: Source::Popup, confidence: 0.7, status: EventStatus::Confirmed, range_start_ms: None, user_locked: false, user_who: None })), "queued from the range into a match");
        assert!(!goes(&|s| s.matches[0].opening_clock = Some(1_080)) && !goes(&|s| s.matches[0].opening_clock = None));
    }
    #[test]
    fn round_signals_land_in_their_round() {
        let mut s = two_rounds();
        let sigs = vec![
            Signal::Mode { t: 150_000, name: "Cashout (Bots)".into(), tournament: true },
            elim(50_000),
            elim(250_000),
            // Just after round 2's end: still round 2's.
            Signal::Death { t: 310_000, killer: None, source: Source::DeathScreen, confidence: 0.8 },
            Signal::Scoreboard { t: 280_000, row: ScoreRow { elims: Some(1), deaths: Some(0), ..Default::default() } },
        ];
        assert!(apply_round_signals(&mut s, &sigs));
        assert_eq!(s.mode.as_deref(), Some("Cashout (Bots)"));
        assert_eq!(s.matches[0].events.iter().filter(|e| e.kind == EventKind::Elim).count(), 1);
        assert_eq!(s.matches[1].events.iter().filter(|e| e.kind == EventKind::Elim).count(), 1);
        assert_eq!(s.matches[1].events.iter().filter(|e| e.kind == EventKind::Death).count(), 1);
        assert_eq!(s.matches[1].scoreboards.len(), 1);
    }

    /// Bernal 2026-12-05 19:29: round 2 began the moment round 1 ended. A
    /// kill 9 s before that is round 1's, not round 2's (in its margin).
    #[test]
    fn a_read_in_a_rounds_last_seconds_is_that_rounds() {
        let mut s = two_rounds();
        s.matches[1].started_ms = 100_000;
        assert!(apply_round_signals(&mut s, &[elim(91_000), elim(110_000)]));
        assert_eq!(s.matches[0].events.iter().filter(|e| e.kind == EventKind::Elim).count(), 1);
        assert_eq!(s.matches[1].events.iter().filter(|e| e.kind == EventKind::Elim).count(), 1);
    }

    /// Quick Cash 2026-12-04: the footage read dropped the scoreboard's names
    /// and the left/joined chat, so players were pieced together from
    /// misspelt kill-feed names. Both belong to their round, once each.
    #[test]
    fn scoreboard_names_and_chat_from_the_footage_land_in_their_round() {
        let mut s = two_rounds();
        let row = crate::lobby::RosterRow { name: "Junjie".into(), rgb: Some([200, 52, 132]), own: false, stats: ScoreRow::default(), build: None, tag: None, rs: None, cells: false, drawn: None, y: None };
        let sigs = vec![
            Signal::Roster { t: 250_000, rows: vec![row], teams: vec![] },
            Signal::Chat { t: 260_000, kind: crate::lobby::ChatKind::Left, name: "Junjie".into() },
        ];
        assert!(apply_round_signals(&mut s, &sigs));
        assert_eq!(s.matches[1].roster_reads.len(), 1);
        assert_eq!(s.matches[1].roster_reads[0].rows[0].name, "Junjie");
        assert_eq!(s.matches[1].chat.len(), 1);
        // Read again (a resumed read): not doubled.
        assert!(!apply_round_signals(&mut s, &sigs));
        assert_eq!((s.matches[1].roster_reads.len(), s.matches[1].chat.len()), (1, 1));
    }

    /// Kyoto 2026-12-03: a teammate's 18,043 saved as yours. The after-game
    /// read of your own row takes its place, and reading again adds nothing.
    #[test]
    fn your_total_comes_from_the_after_game_read() {
        let mut s = Session::new(0, "HotGerere");
        s.mode = Some("Ranked".into());
        s.matches.push(kyoto_match());
        let mut r = crate::ranked::Ranked { table: vec![Some(1_142), Some(808), Some(341), Some(-42), None, None, Some(-728), Some(-728)], ..Default::default() };
        [8_043, 18_043, 18_043].into_iter().for_each(|x| r.add_rs_before_read(x));
        s.ranked = Some(r);
        let t = s.matches[0].started_ms;
        let table = [1_142, 808, 341, -42, -419, -419, -728, -728].map(Some).to_vec();
        let sigs = [Signal::RankedTable { t: t - 50_000, table: table.clone(), skill: None }, Signal::PlayerRs { t: t + 30_000, rs: 26_227 }, Signal::PlayerRs { t: t + 60_000, rs: 26_227 }];
        for _ in 0..2 {
            take_round_signals(&mut s, &sigs);
            let r = s.ranked.as_ref().unwrap();
            assert_eq!((r.rs_before, r.rs_before_reads.as_slice(), &r.table, r.own_total), (Some(26_227), &[26_227; 2][..], &table, true));
        }
    }

    #[test]
    fn your_seed_is_what_the_cards_say_most() {
        let mut s = two_rounds();
        let (one, two) = (s.matches[0].started_ms, s.matches[1].started_ms);
        let cards = |v: &[(i64, u32)]| v.iter().map(|&(t, n)| Signal::Seed { t, n }).collect::<Vec<_>>();
        let read = |s: &Session, v: &[(i64, u32)]| seed_read(s, &cards(v));
        // The rounds together, and a misread among them.
        assert_eq!(read(&s, &[(one - 40_000, 6), (two - 2_000, 6)]), Some(6));
        assert_eq!(read(&s, &[(one, 6), (one + 1_000, 8), (one + 2_000, 6)]), Some(6));
        // Once is not enough, as many for another neither, nor is it said later in a round.
        assert_eq!(read(&s, &[(one, 6)]), None);
        assert_eq!(read(&s, &[(one, 6), (one, 6), (two, 8), (two, 8)]), None);
        assert_eq!(read(&s, &[(two + 61_000, 6), (two + 62_000, 6)]), None);
        assert_eq!(read(&s, &[]), None);
        // Into a ranked game's report only, and a read without it takes none away.
        take_round_signals(&mut s, &cards(&[(one, 6), (one + 1_000, 6)]));
        assert_eq!(s.ranked, None);
        s.mode = Some("Ranked".into());
        s.ranked = Some(Default::default());
        assert!(take_round_signals(&mut s, &cards(&[(one, 6), (one + 1_000, 6)])));
        assert_eq!(s.ranked.as_ref().unwrap().seed, Some(6));
        take_round_signals(&mut s, &[]);
        assert_eq!(s.ranked.as_ref().unwrap().seed, Some(6));
    }

    #[test]
    fn round_signals_never_double_what_live_read() {
        // Live still reads the death screen (no health bar there): the
        // recording's read of the same death isn't added again, and a mode
        // read live stays.
        let mut s = two_rounds();
        s.mode = Some("Ranked".into());
        s.push_event(0, 50_000, EventKind::Death, None, Source::DeathScreen, 0.8);
        let sigs = vec![
            Signal::Mode { t: 10_000, name: "Tournament".into(), tournament: true },
            Signal::Death { t: 53_000, killer: None, source: Source::DeathScreen, confidence: 0.8 },
            elim(60_000),
        ];
        assert!(apply_round_signals(&mut s, &sigs));
        assert_eq!(s.mode.as_deref(), Some("Ranked"));
        assert_eq!(s.matches[0].events.iter().filter(|e| e.kind == EventKind::Death).count(), 1);
        assert_eq!(s.matches[0].events.iter().filter(|e| e.kind == EventKind::Elim).count(), 1);
        // The same killfeed line read live and off the compressed footage,
        // spelled a little differently: one line.
        s.matches[0].kills.push(KillRec { t_ms: 70_000, killer_raw: "RANGER".into(), victim_raw: "HORUKI".into(), ..Default::default() });
        let k = Signal::Kill { t: 71_000, killer: "RANGER".into(), victim: "H0RUKI".into(), killer_rgb: None, victim_rgb: None, second: false, reads: vec![], seen: 0, video: 0, icon: None, at: vec![] };
        apply_round_signals(&mut s, &[k]);
        assert_eq!(s.matches[0].kills.len(), 1);
        // A double kill off the footage is two elims (only live reads count
        // as already seen).
        assert!(apply_round_signals(&mut s, &[elim(250_000), elim(252_000)]));
        assert_eq!(s.matches[1].events.iter().filter(|e| e.kind == EventKind::Elim).count(), 2);
        // Outside every round (between them, past the 20 s margin): dropped.
        assert!(!apply_round_signals(&mut s, &[elim(150_000)]));
    }

    /// Las Vegas 2026-12-04 21:43, Match 2 and the Final Round as saved: the
    /// Final kept Match 2's board (13/2/3/1) read 20 s before it began.
    fn vegas_match2_and_final() -> Session {
        let mut s = two_rounds();
        s.matches[0].started_ms = 1_796_439_298_053;
        s.matches[0].ended_ms = Some(1_796_439_938_952);
        s.matches[1].started_ms = 1_796_439_979_231;
        s.matches[1].ended_ms = Some(1_796_440_666_994);
        s.ended_ms = s.matches[1].ended_ms;
        let stale = ScoreRow { elims: Some(13), assists: Some(3), deaths: Some(2), revives: Some(1), combat: Some(7837), support: Some(430), objective: Some(4550), team_cash: None };
        let f0 = s.matches[1].started_ms;
        for t in [f0 - 20_000, f0 - 19_000] {
            s.matches[1].scoreboards.push(ScoreSnapshot { t_ms: t, row: stale.clone(), rejected: false, final_screen: false });
        }
        // An elim the live reader once had in the Final, never on the video.
        s.push_event(1, f0 + 100_000, EventKind::Elim, Some("Ghost".into()), Source::Killfeed, 0.9);
        s.recompute();
        s
    }

    /// What the footage read finds in the Vegas Final: the real boards, 6
    /// kills, 6 deaths, 3 assists, 2 revives, and Match 2's board still up
    /// 20 s before the Final began.
    fn vegas_final_footage(f0: i64) -> Vec<Signal> {
        let row = |e: i64, d: i64, a: i64, r: i64| ScoreRow { elims: Some(e), deaths: Some(d), assists: Some(a), revives: Some(r), ..Default::default() };
        let mut v = vec![
            Signal::Scoreboard { t: f0 - 20_000, row: ScoreRow { elims: Some(13), assists: Some(3), deaths: Some(2), revives: Some(1), combat: Some(7837), support: Some(430), objective: Some(4550), team_cash: None } },
            Signal::Scoreboard { t: f0 + 45_000, row: row(0, 0, 0, 0) },
            Signal::Scoreboard { t: f0 + 229_000, row: row(0, 2, 1, 0) },
            Signal::Scoreboard { t: f0 + 474_000, row: row(3, 4, 2, 1) },
            Signal::Scoreboard { t: f0 + 689_834, row: row(6, 6, 3, 2) },
        ];
        for s in [141, 224, 281, 432, 613, 654] {
            v.push(Signal::Death { t: f0 + s * 1000, killer: None, source: Source::DeathScreen, confidence: 0.8 });
        }
        for s in [300, 330, 360, 510, 540, 660] {
            v.push(elim(f0 + s * 1000));
        }
        for s in [200, 400, 600] {
            v.push(Signal::Assist { t: f0 + s * 1000, name: None });
        }
        for s in [420, 620] {
            v.push(Signal::Revive { t: f0 + s * 1000, name: None });
        }
        v.sort_by_key(|x| x.t());
        v
    }

    /// Vegas Final: the footage read owns the round. What was there before
    /// (the stale board, a live elim) goes; the board read before the round
    /// began isn't the Final's; the real boards all count.
    #[test]
    fn footage_read_replaces_what_the_round_had() {
        let mut s = vegas_match2_and_final();
        let f0 = s.matches[1].started_ms;
        assert!(take_round_signals(&mut s, &vegas_final_footage(f0)));
        let m = &s.matches[1];
        assert!(m.scoreboards.iter().all(|b| b.t_ms >= f0), "{:?}", m.scoreboards.iter().map(|b| b.t_ms - f0).collect::<Vec<_>>());
        assert!(m.scoreboards.iter().all(|b| !b.rejected));
        assert!(m.events.iter().all(|e| e.status != EventStatus::Inferred && e.detail.as_deref() != Some("Ghost")));
        assert_eq!((m.stats.elims, m.stats.deaths, m.stats.assists, m.stats.revives), (6, 6, 3, 2));
        // Match 2 keeps its own end board once (read 0.7 s apart).
        assert!(s.matches[0].scoreboards.len() <= 1);
    }

    /// No health bar (an unusual HUD): live text reading runs through the
    /// rounds, but what it reads of play there is never used. Between
    /// rounds it still reads menus, loading screens and results.
    #[test]
    fn live_reads_of_play_in_a_round_are_not_used() {
        let mut m = sm();
        m.on_signal(&Signal::InMatch { t: 0, clock: Some(600) });
        assert_eq!(m.phase, Phase::InMatch);
        let kill = Signal::Kill { t: 5_000, killer: "RANGER".into(), victim: "FOE".into(), killer_rgb: None, victim_rgb: None, second: false, reads: vec![], seen: 0, video: 0, icon: None, at: vec![] };
        let board = Signal::Scoreboard { t: 5_000, row: ScoreRow { elims: Some(13), deaths: Some(2), ..Default::default() } };
        for sig in [elim(5_000), kill.clone(), board.clone(), Signal::OwnTeamWiped { t: 5_000 }, Signal::Revive { t: 5_000, name: None }] {
            assert!(!m.takes_live(&sig), "{sig:?}");
        }
        for sig in [Signal::InMatch { t: 5_000, clock: None }, Signal::Mode { t: 5_000, name: "Quick Cash".into(), tournament: false }, Signal::MatchEnd { t: 5_000, kind: EndKind::Advance, text: "QUALIFIED".into() }] {
            assert!(m.takes_live(&sig), "{sig:?}");
        }
        m.on_signal(&Signal::MatchEnd { t: 100_000, kind: EndKind::Advance, text: "QUALIFIED".into() });
        assert!(m.takes_live(&board));
    }

    /// Every game's rounds are read after it; one that never showed the
    /// health bar says so on its report.
    #[test]
    fn a_game_without_the_health_bar_says_so() {
        let mut s = two_rounds();
        close_live_reading(&mut s, true);
        assert!(s.round_reading_off && s.hud_problem.is_none());
        close_live_reading(&mut s, false);
        assert!(s.round_reading_off);
        assert_eq!(s.hud_problem.as_deref(), Some(HUD_NEVER_SEEN));
    }

    /// Nozomi 2026-12-04 21:11, Match 2: before its footage read the board
    /// gaps became 6 nameless kills and 4 deaths stamped at the board read
    /// 13 s after the recording stopped, and the read waited for footage
    /// that never came. No placeholders until the footage read has run.
    #[test]
    fn no_board_placeholders_before_the_footage_read() {
        let mut s = two_rounds();
        let m = &mut s.matches[1];
        m.started_ms = 1_796_437_353_621;
        m.ended_ms = Some(1_796_437_998_016);
        let row = |e: i64, d: i64, a: i64, r: i64| ScoreRow { elims: Some(e), deaths: Some(d), assists: Some(a), revives: Some(r), ..Default::default() };
        m.scoreboards = vec![
            ScoreSnapshot { t_ms: 1_796_437_391_350, row: row(0, 0, 0, 0), rejected: false, final_screen: false },
            ScoreSnapshot { t_ms: 1_796_438_010_740, row: row(6, 4, 4, 3), rejected: false, final_screen: false },
        ];
        s.ended_ms = Some(1_796_437_998_016);
        s.round_reading_off = true;
        s.rounds = 0;
        s.recompute();
        let m = &s.matches[1];
        assert!(m.events.iter().all(|e| e.status != EventStatus::Inferred), "{:?}", m.events.iter().map(|e| (e.kind, e.status)).collect::<Vec<_>>());
        // The board's numbers still count.
        assert_eq!((m.stats.elims, m.stats.deaths, m.stats.assists, m.stats.revives), (6, 4, 4, 3));
        assert!(m.stats.board_check.is_empty());
        // Once the footage read has run, the totals are what it found and
        // the board's gaps are notes; still no placeholders.
        s.rounds = crate::postmatch::ROUNDS_VERSION;
        s.recompute();
        let m = &s.matches[1];
        assert!(m.events.iter().all(|e| e.status != EventStatus::Inferred));
        assert_eq!((m.stats.elims, m.stats.deaths), (0, 0));
        assert_eq!(m.stats.board_check.iter().map(|g| (g.stat.as_str(), g.diff)).collect::<Vec<_>>(), vec![("elims", 6), ("deaths", 4), ("assists", 4), ("revives", 3)]);
        // Older games read live in rounds have no footage read to wait for.
        let mut s = two_rounds();
        s.matches[0].scoreboards = vec![ScoreSnapshot { t_ms: 90_000, row: row(2, 0, 0, 0), rejected: false, final_screen: false }];
        s.recompute();
        assert!(s.matches[0].events.iter().all(|e| e.status != EventStatus::Inferred));
        assert_eq!(s.matches[0].stats.board_check.len(), 1);
    }

    /// What the user did to a round stays through the footage read: an
    /// event added, one named, one deleted.
    #[test]
    fn user_edits_survive_the_footage_read() {
        let mut s = two_rounds();
        s.push_event(0, 40_000, EventKind::Elim, Some("Live".into()), Source::Killfeed, 0.9);
        s.push_event(0, 50_000, EventKind::Death, None, Source::Manual, 1.0);
        s.push_event(0, 60_000, EventKind::Elim, Some("Named".into()), Source::Killfeed, 0.9);
        s.push_event(0, 70_000, EventKind::Elim, None, Source::Killfeed, 0.9);
        for e in &mut s.matches[0].events {
            match e.t_ms {
                50_000 | 60_000 => e.user_locked = true,
                70_000 => {
                    e.status = EventStatus::Removed;
                    e.user_locked = true;
                }
                _ => {}
            }
        }
        s.matches[0].kills.push(KillRec { t_ms: 40_000, killer_raw: "RANGER".into(), victim_raw: "LIVE".into(), ..Default::default() });
        let sigs = vec![elim(60_500), elim(70_500), elim(80_000)];
        assert!(take_round_signals(&mut s, &sigs));
        let m = &s.matches[0];
        let kept: Vec<(i64, EventKind, EventStatus)> = m.events.iter().map(|e| (e.t_ms, e.kind, e.status)).collect();
        assert!(!kept.iter().any(|k| k.0 == 40_000), "{kept:?}");
        assert!(kept.iter().any(|k| k.0 == 50_000 && k.1 == EventKind::Death));
        assert!(kept.iter().any(|k| k.0 == 60_000) && !kept.iter().any(|k| k.0 == 60_500));
        assert!(kept.iter().any(|k| k.0 == 70_000 && k.2 == EventStatus::Removed) && !kept.iter().any(|k| k.0 == 70_500));
        assert!(kept.iter().any(|k| k.0 == 80_000));
        assert!(m.kills.is_empty());
        assert_eq!(m.stats.elims, 2);
    }

    #[test]
    fn tournament_three_rounds_one_session() {
        let mut m = sm();
        m.on_signal(&Signal::Mode { t: 0, name: "Ranked".into(), tournament: true });
        m.on_signal(&Signal::RoundBanner { t: 10_000, label: "Round 1".into(), number: Some(1) });
        hud(&mut m, 20_000, 600_000);
        m.on_signal(&Signal::Elim { t: 100_000, victim: Some("A".into()), source: Source::Killfeed, confidence: 0.75 });
        m.on_signal(&Signal::MatchEnd { t: 605_000, kind: EndKind::Advance, text: "QUALIFIED".into() });
        assert!(m.tick(640_000).is_empty());
        m.on_signal(&Signal::RoundBanner { t: 700_000, label: "Round 2".into(), number: Some(2) });
        hud(&mut m, 710_000, 1_300_000);
        m.on_signal(&Signal::MatchEnd { t: 1_305_000, kind: EndKind::Advance, text: "QUALIFIED".into() });
        m.on_signal(&Signal::RoundBanner { t: 1_400_000, label: "Final Round".into(), number: None });
        hud(&mut m, 1_410_000, 2_000_000);
        m.on_signal(&Signal::Death { t: 1_500_000, killer: None, source: Source::DeathScreen, confidence: 0.8 });
        m.on_signal(&Signal::MatchEnd { t: 2_005_000, kind: EndKind::Victory, text: "VICTORY".into() });
        assert!(m.tick(2_010_000).is_empty());
        let acts = m.tick(2_005_000 + POST_END_GRACE_MS);
        assert_eq!(acts, vec![Action::FinalizeRequested(FinalizeReason::TournamentOver)]);
        let s = m.finalize(2_031_000, FinalizeReason::TournamentOver).unwrap();
        assert_eq!(s.matches.len(), 3);
        assert_eq!(s.matches[0].label, "Knockout Round 1");
        assert_eq!(s.matches[2].label, "Final Round");
        assert!(s.tournament);
        assert_eq!(s.mode.as_deref(), Some("Ranked"));
        assert_eq!(s.result, Some(EndKind::Victory));
        assert_eq!(s.totals.elims, 1);
        assert_eq!(s.totals.deaths, 1);
        assert!(m.session.is_none());
    }

    #[test]
    fn ranked_bracket_banners_and_between_round_reads() {
        // What the game actually shows: the bracket ("FINAL ROUND" among the
        // labels) before each round, "ROUND 1/3 QUALIFIED" at the end, and a
        // scoreboard read on the results screen before the next round.
        let row = ScoreRow { elims: Some(5), assists: Some(3), deaths: Some(8), revives: Some(1), ..Default::default() };
        let mut m = sm();
        m.on_signal(&Signal::Mode { t: 0, name: "Ranked".into(), tournament: true });
        m.on_signal(&Signal::RoundBanner { t: 1_000, label: "Final Round".into(), number: None });
        m.on_signal(&Signal::RankedTable { t: 2_000, table: [1326, 996, 535, 206, -241, -241, -552, -552].map(Some).to_vec(), skill: Some("Wide".into()) });
        hud(&mut m, 20_000, 600_000);
        m.on_signal(&Signal::PlayerRs { t: 30_000, rs: 27_814 });
        m.on_signal(&Signal::MatchEnd { t: 605_000, kind: EndKind::Advance, text: "QUALIFIED".into() });
        m.on_signal(&Signal::RoundBanner { t: 605_500, label: "Round 1".into(), number: Some(1) });
        m.on_signal(&Signal::Scoreboard { t: 618_000, row: row.clone() });
        m.on_signal(&Signal::RoundBanner { t: 640_000, label: "Final Round".into(), number: None });
        hud(&mut m, 700_000, 1_300_000);
        m.on_signal(&Signal::MatchEnd { t: 1_305_000, kind: EndKind::Advance, text: "QUALIFIED".into() });
        m.on_signal(&Signal::RoundBanner { t: 1_306_000, label: "Round 2".into(), number: Some(2) });
        hud(&mut m, 1_400_000, 1_800_000);
        m.on_signal(&Signal::Placement { t: 1_810_000, place: 2 });
        m.on_signal(&Signal::MatchEnd { t: 1_830_000, kind: EndKind::Generic, text: "MATCH SUMMARY".into() });
        let s = m.finalize(1_900_000, FinalizeReason::TournamentOver).unwrap();
        let labels: Vec<&str> = s.matches.iter().map(|x| x.label.as_str()).collect();
        assert_eq!(labels, vec!["Knockout Round 1", "Knockout Round 2", "Final Round"]);
        assert_eq!(s.matches[0].scoreboards.len(), 1, "results-screen read belongs to round 1");
        assert!(s.matches[1].scoreboards.is_empty());
        let r = s.ranked.as_ref().unwrap();
        assert_eq!((r.placement, r.base, r.rs_before), (Some(2), Some(996), Some(27_814)));
        assert_eq!(s.result, Some(EndKind::Out));
    }

    #[test]
    fn a_game_says_which_name_its_boards_had() {
        use crate::lobby::{LobbyPlayer, RosterRead, RosterRow};
        let seen = |set: &str, reads: &[&str]| {
            let mut m = sm();
            m.on_signal(&Signal::Mode { t: 0, name: "Ranked".into(), tournament: true });
            hud(&mut m, 20_000, 600_000);
            m.on_signal(&Signal::MatchEnd { t: 605_000, kind: EndKind::Advance, text: "QUALIFIED".into() });
            let mut s = m.finalize(700_000, FinalizeReason::TournamentOver).unwrap();
            s.player_name = set.into();
            s.matches[0].roster_reads = (reads.iter().enumerate())
                .map(|(i, n)| RosterRead { t_ms: 60_000 + i as i64 * 30_000, rows: vec![RosterRow { name: n.to_string(), rgb: None, own: true, stats: Default::default(), build: Some('M'), tag: None, rs: None, cells: true, drawn: None, y: None }], teams: vec![] })
                .collect();
            s.matches[0].lobby.players = vec![LobbyPlayer { name: "Kettlewright".into(), is_player: true, ..Default::default() }];
            s.name_seen()
        };
        assert_eq!(seen("Ranger#1234", &["RANGER"]).as_deref(), Some("Ranger#1234"), "the name set");
        assert_eq!(seen("Ranger#1234", &["KETTLEWRIGHT"; 3]).as_deref(), Some("Kettlewright"), "another, as the walk-out writes it");
        assert_eq!(seen("Ranger#1234", &["KETTLEWRIGHT"; 2]), None, "two boards are too few");
        assert_eq!(seen("Ranger#1234", &["KETTLEWRIGHT", "KETTLEWRIGHT", "KETTLEWRIGHT", "RANGER"]).as_deref(), Some("Ranger#1234"));
        assert_eq!(seen("Ranger#1234", &[]), None, "the board was never open");
    }

    /// The names the boards of real games had, from the folder NAME_GAMES.
    #[test]
    #[ignore = "needs NAME_GAMES"]
    fn names_on_the_boards_of_real_games() {
        let dir = std::env::var("NAME_GAMES").unwrap();
        let mut n = [0; 3];
        for f in std::fs::read_dir(dir).unwrap().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|x| x == "json")) {
            let Ok(s) = serde_json::from_slice::<Session>(&std::fs::read(&f).unwrap()) else { continue };
            match s.name_seen() {
                Some(name) if name == s.player_name => n[0] += 1,
                Some(name) => {
                    n[1] += 1;
                    println!("{}: another name of {} letters, {}", s.id, name.chars().count(), if name.starts_with("Hot") { "as written in the game" } else { "in capitals or otherwise" });
                }
                None => n[2] += 1,
            }
        }
        println!("the one set: {}, another: {}, not known: {}", n[0], n[1], n[2]);
    }

    #[test]
    fn post_match_screens_give_the_final_numbers_even_after_saving() {
        use crate::lobby::RosterRow;
        let mut m = sm();
        m.on_signal(&Signal::Mode { t: 0, name: "Quick Cash".into(), tournament: false });
        hud(&mut m, 1_000, 300_000);
        m.on_signal(&Signal::Scoreboard { t: 200_000, row: ScoreRow { elims: Some(9), deaths: Some(3), assists: Some(1), revives: Some(0), ..Default::default() } });
        m.on_signal(&Signal::MatchEnd { t: 301_000, kind: EndKind::Out, text: "DEFEATED".into() });
        // The overview while the session is open: E7 (the 9 was a misread), D10 from K/D.
        m.on_signal(&Signal::FinalStats { t: 305_000, row: ScoreRow { elims: Some(7), deaths: Some(10), revives: Some(5), support: Some(1_790), objective: Some(1_450), ..Default::default() } });
        let mut s = m.finalize(400_000, FinalizeReason::TournamentOver).unwrap();
        // Before the footage read of the rounds, the board numbers count.
        s.round_reading_off = true;
        s.recompute();
        assert_eq!((s.matches[0].stats.elims, s.matches[0].stats.deaths, s.matches[0].stats.revives), (7, 10, 5));
        // The scoreboard tab opened later, after saving: adds assists and combat.
        let me = RosterRow { name: "RANGER".into(), rgb: None, own: true, stats: ScoreRow { elims: Some(7), assists: Some(4), deaths: Some(10), revives: Some(5), combat: Some(5_272), support: Some(1_790), objective: Some(1_450), team_cash: None }, build: Some('L'), tag: None, rs: None, cells: true, drawn: None, y: None };
        assert!(apply_final(&mut s, &Signal::FinalBoard { t: 860_000, rows: vec![me] }));
        let st = &s.matches[0].stats;
        assert_eq!((st.elims, st.deaths, st.assists, st.revives, st.combat), (7, 10, 4, 5, Some(5_272)));
        assert_eq!(s.matches[0].scoreboards.iter().filter(|x| x.final_screen).count(), 1);
        // Before the end it doesn't fit.
        assert!(!apply_final(&mut s, &Signal::FinalStats { t: 100_000, row: ScoreRow::default() }));
    }

    #[test]
    fn tournament_overview_minus_earlier_rounds_is_the_last_round() {
        let mut s = Session::new(0, "Ranger");
        let mk = |i: u32, from: i64, e: i64, d: i64, r: i64, sup: i64, obj: i64| {
            let mut m = Match {
                index: i, label: format!("Knockout Round {i}"), started_ms: from, ended_ms: Some(from + 500_000), end_kind: None, end_text: None,
                events: vec![], scoreboards: vec![], stats: Stats::default(), kills: vec![], roster_reads: vec![], chat: vec![], own_wipes: vec![], popup_heads: vec![],
                lobby: crate::lobby::Lobby::default(), map: None, board_fills: vec![], objectives: vec![], through_by: None, cash: Default::default(), plates: vec![], opening_clock: None, health: Default::default(), awards: vec![], steals: vec![],
            };
            m.scoreboards.push(ScoreSnapshot { t_ms: from + 400_000, row: ScoreRow { elims: Some(e), deaths: Some(d), assists: Some(0), revives: Some(r), support: Some(sup), objective: Some(obj), ..Default::default() }, rejected: false, final_screen: false });
            m
        };
        s.matches = vec![mk(1, 0, 7, 2, 1, 431, 2_350), mk(2, 600_000, 4, 5, 2, 700, 1_400)];
        // Before the footage read of the rounds, the board numbers count.
        s.round_reading_off = true;
        s.recompute();
        // Las Vegas: E12, K/D 1.5 (D8), R3, 1,139 support, 3,800 objective.
        let total = ScoreRow { elims: Some(12), deaths: Some(8), revives: Some(3), support: Some(1_139), objective: Some(3_800), ..Default::default() };
        assert!(apply_final(&mut s, &Signal::FinalStats { t: 1_200_000, row: total }));
        let st = &s.matches[1].stats;
        assert_eq!((st.elims, st.deaths, st.revives, st.support, st.objective), (5, 6, 2, Some(708), Some(1_450)));
    }

    /// Kyoto 2026-12-23 21:32: the overview (22 elims, 12 of them in round 1)
    /// was read before the recording of the rounds was, with nothing counted
    /// in round 1 yet: round 2 then missed 12 elims.
    #[test]
    fn an_overview_read_before_the_rounds_is_worked_out_when_they_are() {
        let ev = |id: u32, t: i64| Event { id, t_ms: t, kind: EventKind::Elim, detail: None, raw_detail: None, team: None, source: Source::Popup, confidence: 0.9, status: EventStatus::Unverified, range_start_ms: None, user_locked: false, user_who: None };
        let mk = |i: u32, from: i64, elims: i64| {
            let mut m = Match {
                index: i, label: format!("Knockout Round {i}"), started_ms: from, ended_ms: Some(from + 500_000), end_kind: None, end_text: None,
                events: vec![], scoreboards: vec![], stats: Stats::default(), kills: vec![], roster_reads: vec![], chat: vec![], own_wipes: vec![], popup_heads: vec![],
                lobby: crate::lobby::Lobby::default(), map: None, board_fills: vec![], objectives: vec![], through_by: None, cash: Default::default(), plates: vec![], opening_clock: None, health: Default::default(), awards: vec![], steals: vec![],
            };
            m.scoreboards.push(ScoreSnapshot { t_ms: from + 400_000, row: ScoreRow { elims: Some(elims), support: Some(100), ..Default::default() }, rejected: false, final_screen: false });
            m
        };
        let mut s = Session::new(0, "Ranger");
        s.matches = vec![mk(1, 0, 3), mk(2, 600_000, 1)];
        s.recompute();
        assert!(apply_final(&mut s, &Signal::FinalStats { t: 1_200_000, row: ScoreRow { elims: Some(5), support: Some(250), ..Default::default() } }));
        s.matches[0].events = (0..3).map(|i| ev(i, 100_000 + i as i64 * 40_000)).collect();
        s.matches[1].events = vec![ev(8, 700_000), ev(9, 1_050_000)];
        s.next_event_id = 20;
        s.recompute();
        let end = s.matches[1].scoreboards.iter().find(|x| x.final_screen).unwrap();
        assert_eq!((end.row.elims, end.row.support), (Some(2), Some(150)));
        assert!(s.matches[1].stats.board_check.is_empty(), "{:?}", s.matches[1].stats.board_check);
        assert_eq!((s.totals.elims, s.totals.support), (5, Some(250)));
    }

    /// Reports kept from before that: all rounds' numbers stand as the last
    /// round's, which seems to miss what the first has. Asked about by the
    /// owner on 2026-12-24 ("22?").
    #[test]
    fn an_old_report_with_all_rounds_as_the_last_one_is_put_right() {
        use crate::edit::saved::{board, round};
        let gap = |stat: &str, diff: i64| BoardGap { stat: stat.into(), diff, from_ms: 1_350_000, to_ms: 1_700_000, before_recording: false };
        let old = |end: (i64, i64, i64), gaps: Vec<BoardGap>| {
            let mut s = Session::new(0, "HotGerere");
            s.tournament = true;
            s.matches = vec![round(0), round(1_000_000)];
            s.matches[0].stats.board_check = vec![];
            let m = &mut s.matches[1];
            m.scoreboards.push(ScoreSnapshot { final_screen: true, ..board(1_700_000, end.0, end.1, 0, end.2) });
            m.stats.board_check = gaps;
            s.overview_was_all_rounds();
            let m = s.matches.pop().unwrap();
            (m.scoreboards.last().map(|b| (b.row.elims, b.row.deaths, b.row.revives)).unwrap(), m.stats.board_check)
        };
        // Three elims, two deaths and a revive in each round.
        let all = vec![gap("elims", 3), gap("deaths", 2), gap("revives", 1)];
        assert_eq!(old((6, 4, 2), all.clone()), ((Some(3), Some(2), Some(1)), vec![]));
        // Something really is missing: nothing is touched.
        let real = vec![gap("elims", 1)];
        assert_eq!(old((4, 2, 1), real.clone()), ((Some(4), Some(2), Some(1)), real));
        let mixed = vec![gap("elims", 4), gap("deaths", 2), gap("revives", 1)];
        assert_eq!(old((7, 4, 2), mixed.clone()), ((Some(7), Some(4), Some(2)), mixed));
    }

    /// A real report (`REPORT=<file>`): its end screen as the live app stores
    /// it, then the rounds worked out: what the last round is left with.
    #[test]
    #[ignore]
    fn overview_of_a_real_game() {
        let mut s: Session = serde_json::from_str(&std::fs::read_to_string(std::env::var("REPORT").unwrap()).unwrap()).unwrap();
        let seen = s.matches.last_mut().unwrap().scoreboards.iter().position(|x| x.final_screen).map(|i| s.matches.last_mut().unwrap().scoreboards.remove(i)).unwrap();
        println!("end screen {:?}", seen.row);
        s.overview = Some(seen);
        s.recompute();
        for m in &s.matches {
            println!("{}: {} elims {} deaths {} assists {} revives, not adding up: {:?}", m.label, m.stats.elims, m.stats.deaths, m.stats.assists, m.stats.revives, m.stats.board_check);
        }
    }

    #[test]
    fn between_round_killfeed_junk_is_not_a_round() {
        // Fortune ranked: a zero-length "round" between rounds 1 and 2 with
        // three garbage killfeed reads pushed the labels down a round.
        let mut s = Session::new(0, "Ranger");
        s.mode = Some("Ranked Tournament".into());
        s.tournament = true;
        let mk = |from: i64, len: i64| Match {
            index: 0, label: String::new(), started_ms: from, ended_ms: Some(from + len), end_kind: None, end_text: None,
            events: vec![], scoreboards: vec![], stats: Stats::default(), kills: vec![], roster_reads: vec![], chat: vec![], own_wipes: vec![], popup_heads: vec![],
            lobby: crate::lobby::Lobby::default(), map: None, board_fills: vec![], objectives: vec![], through_by: None, cash: Default::default(), plates: vec![], opening_clock: None, health: Default::default(), awards: vec![], steals: vec![],
        };
        let mut junk = mk(740_000, 0);
        junk.kills = serde_json::from_value(serde_json::json!([{ "t_ms": 745_000, "killer_raw": "TANDARD", "victim_raw": "OAM", "killer": "TANDARD", "victim": "OAM", "revive": true }])).unwrap();
        s.matches = vec![mk(0, 620_000), junk, mk(775_000, 620_000), mk(1_440_000, 680_000)];
        s.recompute();
        let labels: Vec<_> = s.matches.iter().map(|m| m.label.as_str()).collect();
        assert_eq!(labels, vec!["Knockout Round 1", "Knockout Round 2", "Final Round"]);
    }

    /// The footage runs on for three minutes, into the menu and the next game.
    /// The replay and an export end after the last thing the report points to.
    #[test]
    fn a_game_shows_to_its_last_event_and_the_summary() {
        let mut s = Session::new(100_000, "Ranger");
        assert_eq!(s.span(), None, "not over yet");
        s.ended_ms = Some(600_000);
        assert_eq!(s.span(), Some((85_000, 625_000)));
        // From the first team that comes on, if that is earlier.
        let own = |from_ms| crate::stage::Stage { intros: vec![crate::stage::Intro { from_ms, tunnel_ms: from_ms + 3_000, flash_ms: from_ms + 7_000 }], ..Default::default() };
        for (from, starts) in [(85_200, 74_200), (97_200, 85_000), (750_000, 85_000)] {
            s.stage = Some(own(from));
            assert_eq!(s.span(), Some((starts, 625_000)), "{from}");
        }
        s.stage = None;
        let mut m: Match = serde_json::from_value(serde_json::json!({ "index": 0, "label": "", "started_ms": 100_000, "ended_ms": 600_000, "end_kind": null, "events": [], "scoreboards": [], "stats": Stats::default(), "lobby": Lobby::default() })).unwrap();
        m.objectives = vec![crate::objectives::Objective { t_ms: 590_000, ..Default::default() }];
        s.matches = vec![m];
        assert_eq!(s.span(), Some((85_000, 625_000)), "before the end changes nothing");
        // A last pop-up, read after the end.
        s.matches[0].objectives[0].t_ms = 609_000;
        assert_eq!(s.span(), Some((85_000, 634_000)));
        assert!(s.span().unwrap().1 < s.footage_window().1);
    }

    #[test]
    fn footage_keeps_the_results_screens() {
        // Galaxy ranked, 2026-12-03: the DEFEATED banner came 30 s after the
        // game's end; the chunk holding it started 20 s after and was pruned.
        let mut s = Session::new(0, "Ranger");
        s.ended_ms = Some(600_000);
        assert!(s.footage_window().1 >= 600_000 + 3 * 60_000);
    }

    /// Galaxy Estates 2026-12-22, the Final, worked out whole: Scueedfecd's
    /// elim at 10:52 and death at 10:54 come after the last TAB (10:32: 6
    /// elims, 7 deaths), and are in his numbers on the page.
    #[test]
    fn a_teammates_numbers_go_on_after_the_last_board() {
        const US: [u8; 3] = [26, 135, 164];
        const PINK: [u8; 3] = [200, 52, 132];
        let mut s = Session::new(0, "HotGerere");
        let row = |name: &str, rgb, own, e, d| crate::lobby::RosterRow { name: name.into(), rgb, own, stats: ScoreRow { elims: Some(e), deaths: Some(d), assists: Some(0), revives: Some(0), ..Default::default() }, build: None, tag: None, rs: None, cells: true, drawn: None, y: None };
        let kill = |t: i64, k: &str, kc, v: &str, vc| crate::lobby::KillRec { t_ms: t, killer_raw: k.into(), victim_raw: v.into(), killer_rgb: Some(kc), victim_rgb: Some(vc), ..Default::default() };
        let rows = vec![row("HOTGERERE", None, true, 0, 0), row("SCUEEDFECD", Some(US), false, 6, 7), row("KULLZAUTAT", Some(PINK), false, 9, 9), row("GAHTUXEGN", Some(PINK), false, 9, 9)];
        s.matches = vec![Match {
            index: 1, label: String::new(), started_ms: 0, ended_ms: Some(676_823), end_kind: None, end_text: None,
            events: vec![], scoreboards: vec![], stats: Stats::default(),
            kills: vec![kill(652_433, "Scueedfecd", US, "Kullzautat", PINK), kill(654_455, "GahTuXegn", PINK, "Scueedfecd", US)],
            roster_reads: vec![crate::lobby::RosterRead { t_ms: 632_218, rows, teams: vec![] }], chat: vec![], own_wipes: vec![], popup_heads: vec![],
            lobby: crate::lobby::Lobby::default(), map: None, board_fills: vec![], objectives: vec![], through_by: None, cash: Default::default(), plates: vec![], opening_clock: None, health: Default::default(), awards: vec![], steals: vec![],
        }];
        let shown = |s: &Session, n: &str| s.matches[0].lobby.players.iter().find(|p| p.name.eq_ignore_ascii_case(n)).and_then(|p| p.stats.clone()).map(|r| (r.elims, r.deaths));
        for _ in 0..2 {
            s.recompute();
            assert_eq!(shown(&s, "Scueedfecd"), Some((Some(7), Some(8))));
            // The other teams stay as the board said: the feed doesn't show all of theirs.
            assert_eq!(shown(&s, "GahTuXegn"), Some((Some(9), Some(9))));
        }
    }

    #[test]
    fn between_round_reads_are_not_a_round() {
        // Bernal ranked, 2026-12-03: a zero-length "round" between rounds 1
        // and 2 held one scoreboard read and nothing else; kept, it made four
        // rounds and two "Final Round"s.
        let mut s = Session::new(0, "Ranger");
        s.mode = Some("Ranked Tournament".into());
        s.tournament = true;
        let mk = |from: i64, len: i64| Match {
            index: 0, label: String::new(), started_ms: from, ended_ms: Some(from + len), end_kind: None, end_text: None,
            events: vec![], scoreboards: vec![], stats: Stats::default(), kills: vec![], roster_reads: vec![], chat: vec![], own_wipes: vec![], popup_heads: vec![],
            lobby: crate::lobby::Lobby::default(), map: None, board_fills: vec![], objectives: vec![], through_by: None, cash: Default::default(), plates: vec![], opening_clock: None, health: Default::default(), awards: vec![], steals: vec![],
        };
        let mut junk = mk(740_000, 0);
        junk.scoreboards.push(ScoreSnapshot { t_ms: 740_000, row: ScoreRow { elims: Some(4), ..Default::default() }, rejected: false, final_screen: false });
        s.matches = vec![mk(0, 620_000), junk, mk(775_000, 620_000), mk(1_440_000, 680_000)];
        s.recompute();
        let labels: Vec<_> = s.matches.iter().map(|m| m.label.as_str()).collect();
        assert_eq!(labels, vec!["Knockout Round 1", "Knockout Round 2", "Final Round"]);
        assert_eq!(s.matches.iter().map(|m| m.scoreboards.len()).sum::<usize>(), 1, "the read is kept, in a real round");
    }

    /// Re-run the tidy-up on a real saved game (FT_SESSION = path to its
    /// json) and print the rounds.
    #[test]
    #[ignore]
    fn real_session_rounds() {
        let p = std::env::var("FT_SESSION").expect("FT_SESSION");
        let mut s: Session = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
        s.recompute();
        for m in &s.matches {
            println!("{} {} {:?}", m.index, m.label, m.ended_ms.map(|e| (e - m.started_ms) / 1000));
        }
    }

    #[test]
    fn a_quick_cash_left_before_the_end_screens_has_its_result() {
        // Bernal 2026-12-23 22:09: THIRD PLACE, and DEFEATED only 26 s later.
        let left = |pink: i64, blue: i64, seen: Option<EndKind>, mode: &str| {
            let mut s = crate::moments::tests::game();
            (s.mode, s.result, s.matches[0].end_kind) = (Some(mode.into()), seen, seen);
            let team = |team: &str, cash: i64| crate::cashpanel::TeamCash { team: team.into(), at: [(0, 0), (700_000, 10_000.min(cash)), (890_000, cash)].map(|(t_ms, cash)| crate::cashpanel::CashAt { t_ms, cash, running: None }).into(), seen_ms: 895_000, down: vec![] };
            s.matches[0].cash.teams = vec![team(crate::lobby::OWN_SLOT, blue), team("orange", 10_000), team("pink", pink)];
            s.sum_up();
            (s.result, s.matches[0].end_kind)
        };
        assert_eq!(left(20_000, 10_000, None, "Quick Cash"), (Some(EndKind::Out), Some(EndKind::Out)));
        assert_eq!(left(10_000, 20_000, None, "Quick Cash"), (Some(EndKind::Victory), Some(EndKind::Victory)));
        assert_eq!(left(20_000, 10_000, Some(EndKind::Generic), "Quick Cash").0, Some(EndKind::Out), "only MATCH SUMMARY was seen");
        // Left while it was still open: nobody has won it.
        assert_eq!(left(10_000, 10_000, None, "Quick Cash"), (None, None));
        // What the game said stands, and another mode has other rules.
        assert_eq!(left(20_000, 10_000, Some(EndKind::Victory), "Quick Cash").0, Some(EndKind::Victory));
        assert_eq!(left(20_000, 10_000, None, "Tournament").0, None);
    }

    /// A friend's tournament of 2026-12-28 21:30: they left the final at $25,000
    /// each, and round 2's QUALIFIED stood as the whole game's result.
    #[test]
    fn a_final_left_before_its_end_has_no_result_of_the_round_before() {
        let four = std::cell::Cell::new(false);
        let left = |mode: &str, last: &str, blue: i64, purple: i64, seen: Option<EndKind>| {
            let mut s = Session::new(0, "Ranger");
            (s.mode, s.tournament, s.result) = (Some(mode.into()), true, Some(EndKind::Advance));
            s.matches = ["Match 1", "Match 2", last].iter().enumerate().map(|(i, l)| serde_json::from_value(serde_json::json!({ "index": i + 1, "label": l, "started_ms": i * 700_000, "ended_ms": i * 700_000 + 600_000, "end_kind": "advance", "events": [], "scoreboards": [], "stats": Stats::default() })).unwrap()).collect();
            s.matches[2].end_kind = seen;
            let team = |team: &str, cash: i64| crate::cashpanel::TeamCash { team: team.into(), at: [(1_410_000, 0), (1_700_000, 25_000.min(cash)), (1_990_000, cash)].map(|(t_ms, cash)| crate::cashpanel::CashAt { t_ms, cash, running: None }).into(), seen_ms: 1_995_000, down: vec![] };
            s.matches[2].cash.teams = vec![team(crate::lobby::OWN_SLOT, blue), team("purple", purple)];
            if four.get() {
                s.matches[2].cash.teams.extend([team("orange", 0), team("pink", 0)]);
            }
            s.sum_up();
            let once = (s.result, s.matches[2].end_kind);
            s.sum_up();
            assert_eq!((s.result, s.matches[2].end_kind), once);
            once
        };
        for mode in ["Tournament", "Ranked"] {
            assert_eq!(left(mode, "Final Round", 25_000, 25_000, None), (None, None), "{mode}: nobody had won it yet");
            // The first with $50,000 has won it.
            assert_eq!(left(mode, "Final Round", 25_000, 50_000, None), (Some(EndKind::Out), Some(EndKind::Out)), "{mode}");
            assert_eq!(left(mode, "Final Round", 50_000, 25_000, None), (Some(EndKind::Victory), Some(EndKind::Victory)), "{mode}");
            assert_eq!(left(mode, "Final Round", 25_000, 25_000, Some(EndKind::Generic)).0, Some(EndKind::Generic), "{mode}: only MATCH SUMMARY was seen");
        }
        // In a knockout round $50,000 wins nothing, and one left early is as open.
        four.set(true);
        assert_eq!(left("Ranked", "Final Round", 25_000, 58_000, None), (None, None), "round 2 in two parts");
        assert_eq!(left("Tournament", "Match 3", 50_000, 25_000, None), (None, None));
        // A round got through and nothing after it: as it was.
        assert_eq!(left("Tournament", "Match 3", 50_000, 25_000, Some(EndKind::Advance)).0, Some(EndKind::Advance));
    }

    #[test]
    fn results_screens_finish_a_ranked_report() {
        // Won the tournament; the live reader caught neither the winners
        // screen nor the RS update, and stored a 5-row table the old way.
        let mut s = Session::new(0, "Ranger");
        s.mode = Some("Ranked Tournament".into());
        s.ended_ms = Some(2_100_000);
        s.ranked = Some(crate::ranked::Ranked { table: [1_194, 863, 400, -368, -677, -677].map(Some).to_vec(), rs_before: Some(27_273), ..Default::default() });
        s.matches = vec![Match {
            index: 1, label: String::new(), started_ms: 1_440_000, ended_ms: Some(2_090_000), end_kind: Some(EndKind::Generic), end_text: Some("MATCH SUMMARY".into()),
            events: vec![], scoreboards: vec![], stats: Stats::default(), kills: vec![], roster_reads: vec![], chat: vec![], own_wipes: vec![], popup_heads: vec![],
            lobby: crate::lobby::Lobby::default(), map: None, board_fills: vec![], objectives: vec![], through_by: None, cash: Default::default(), plates: vec![], opening_clock: None, health: Default::default(), awards: vec![], steals: vec![],
        }];
        s.recompute();
        assert_eq!(s.ranked.as_ref().unwrap().table[3], None);
        apply_placement(&mut s, 1);
        assert!(apply_rs_update(&mut s, &Signal::RsUpdate { t: 2_095_000, base: Some(1_194), perf: Some(32), rs: Some(28_499) }));
        let r = s.ranked.as_ref().unwrap();
        assert_eq!((r.placement, r.total, r.rs_after), (Some(1), Some(1_226), Some(28_499)));
        assert_eq!((s.result, s.matches[0].end_kind), (Some(EndKind::Victory), Some(EndKind::Victory)));
    }

    #[test]
    fn eliminated_in_round_one_finalizes() {
        let mut m = sm();
        m.on_signal(&Signal::RoundBanner { t: 0, label: "Round 1".into(), number: Some(1) });
        hud(&mut m, 5_000, 300_000);
        m.on_signal(&Signal::MatchEnd { t: 301_000, kind: EndKind::Out, text: "TEAM ELIMINATED".into() });
        let acts = m.tick(301_000 + POST_END_GRACE_MS);
        assert_eq!(acts, vec![Action::FinalizeRequested(FinalizeReason::TournamentOver)]);
        let s = m.finalize(330_000, FinalizeReason::TournamentOver).unwrap();
        assert_eq!(s.matches.len(), 1);
        assert_eq!(s.result, Some(EndKind::Out));
    }

    #[test]
    fn only_a_game_straight_from_its_lobby_is_a_private_match() {
        // As on 2026-12-23: 65 s from the lobby to the game.
        let lobby = |m: &mut SessionManager, t| {
            m.on_signal(&Signal::Menu { t });
            m.on_signal(&Signal::Lobby { t });
        };
        let game = |before: &dyn Fn(&mut SessionManager)| {
            let mut m = sm();
            before(&mut m);
            hud(&mut m, 100_000, 400_000);
            m.finalize(440_000, FinalizeReason::BackToMenu).unwrap().private
        };
        assert!(game(&|m| lobby(m, 35_000)));
        assert!(!game(&|_| ()), "the app was started in the round");
        assert!(!game(&|m| drop(m.on_signal(&Signal::Menu { t: 35_000 }))));
        assert!(!game(&|m| {
            lobby(m, 35_000);
            m.on_signal(&Signal::Menu { t: 40_000 });
        }), "left, and queued in the main menu");
        assert!(!game(&|m| lobby(m, -90_000)), "too long ago to be sure");
        // The next one is judged by itself.
        let mut m = sm();
        lobby(&mut m, 35_000);
        hud(&mut m, 100_000, 400_000);
        assert!(m.finalize(440_000, FinalizeReason::BackToMenu).unwrap().private);
        m.on_signal(&Signal::Menu { t: 450_000 });
        hud(&mut m, 500_000, 800_000);
        assert!(!m.finalize(840_000, FinalizeReason::BackToMenu).unwrap().private);
    }

    #[test]
    fn quick_cash_back_to_menu() {
        let mut m = sm();
        hud(&mut m, 0, 400_000);
        for t in (420_000..440_000).step_by(1000) {
            m.on_signal(&Signal::Menu { t });
        }
        assert_eq!(m.phase, Phase::Menu);
        let acts = m.tick(440_000);
        assert_eq!(acts, vec![Action::FinalizeRequested(FinalizeReason::BackToMenu)]);
        let s = m.finalize(440_000, FinalizeReason::BackToMenu).unwrap();
        assert_eq!(s.matches.len(), 1);
    }

    /// Galaxy Estates, 2026-12-24: after round 1 the bracket, with "KNOCKOUT
    /// ROUND 1" lit until the other groups are done, named the next round.
    #[test]
    fn the_bracket_of_the_round_just_played_doesnt_name_the_next() {
        let round_2 = |bracket: &str, number| {
            let mut m = sm();
            hud(&mut m, 0, 580_000);
            m.on_signal(&Signal::MatchEnd { t: 589_000, kind: EndKind::Advance, text: "QUALIFIED".into() });
            m.on_signal(&Signal::RoundBanner { t: 611_000, label: bracket.into(), number: Some(number) });
            hud(&mut m, 680_000, 1_340_000);
            let s = m.session.unwrap();
            assert!(s.tournament);
            (s.matches[1].label.clone(), s.matches[1].started_ms)
        };
        assert_eq!(round_2("Round 1", 1), ("Match 2".into(), 675_000), "it begins with its own screens");
        assert_eq!(round_2("Round 2", 2), ("Round 2".into(), 611_000));
    }

    #[test]
    fn no_two_rounds_have_one_number() {
        let named = |labels: &[&str]| {
            let mut s = Session::new(0, "Ranger");
            s.tournament = true;
            s.matches = labels.iter().map(|l| serde_json::from_value(serde_json::json!({ "index": 1, "label": l, "started_ms": 0, "ended_ms": 600_000, "end_kind": null, "events": [], "scoreboards": [], "stats": Stats::default() })).unwrap()).collect();
            s.sum_up();
            s.matches.into_iter().map(|m| m.label).collect::<Vec<_>>()
        };
        assert_eq!(named(&["Match 1", "Round 1", "Final Round"]), ["Match 1", "Round 2", "Final Round"]);
        // The rest of a game joined after a restart counts from 1 again.
        assert_eq!(named(&["Match 1", "Match 2", "Match 2"]), ["Match 1", "Match 2", "Match 3"]);
        // Recorded from round 2 on.
        assert_eq!(named(&["Round 2", "Match 2"]), ["Round 2", "Match 3"]);
        for right in [["Match 1", "Match 2", "Final Round"], ["Round 1", "Match 2", "Final Round"], ["Match 1", "Final Round", "Match 3"], ["Knockout Round 1", "Knockout Round 2", "Final Round"]] {
            assert_eq!(named(&right), right);
        }
    }

    #[test]
    fn hud_gap_ends_match_and_new_round_banner_starts_next() {
        let mut m = sm();
        m.on_signal(&Signal::RoundBanner { t: 0, label: "Round 1".into(), number: Some(1) });
        hud(&mut m, 1_000, 200_000);
        m.tick(200_000 + NO_HUD_MATCH_END_MS + 1);
        assert_eq!(m.phase, Phase::PostMatch);
        m.on_signal(&Signal::RoundBanner { t: 400_000, label: "Round 2".into(), number: Some(2) });
        hud(&mut m, 405_000, 410_000);
        let s = m.session.as_ref().unwrap();
        assert_eq!(s.matches.len(), 2);
        assert_eq!(s.matches[1].label, "Round 2");
        assert_eq!(s.matches[1].started_ms, 400_000);
    }

    #[test]
    fn stop_recording_after_long_menu_without_session() {
        let mut m = sm();
        for t in (0..30_000).step_by(1000) {
            m.on_signal(&Signal::Menu { t });
        }
        assert!(!m.want_recording(30_000, 30_000));
        m.on_signal(&Signal::InMatch { t: 31_000, clock: None });
        assert!(m.want_recording(31_000, 31_000));
    }

    /// Dec 30, 2:27 PM: 15 s in Settings, and it recorded.
    #[test]
    fn settings_opened_in_the_menu_is_still_the_menu() {
        let lobby = || {
            let mut m = sm();
            (0..30_000).step_by(1000).for_each(|t| drop(m.on_signal(&Signal::Menu { t })));
            m
        };
        let mut m = lobby();
        assert!(m.want_recording(60_000, 60_000), "nothing of the menu for half a minute");
        (30_000..=300_000).step_by(1000).for_each(|t| m.still_in_menu(t));
        assert!(!m.want_recording(300_000, 300_000));
        assert_eq!(m.lobby_since(300_000), Some(0));
        // Gone from there: as when the menu goes.
        assert!(m.want_recording(316_000, 316_000));
        m.still_in_menu(317_000);
        assert!(m.want_recording(317_000, 317_000), "too late: this one may be in a game");
        // A game that comes meanwhile is recorded, and Settings in it says nothing.
        for game in [Signal::InMatch { t: 40_000, clock: None }, Signal::RoundBanner { t: 40_000, label: "Round 1".into(), number: Some(1) }] {
            let mut m = lobby();
            m.still_in_menu(39_000);
            m.on_signal(&game);
            m.still_in_menu(41_000);
            assert!(m.want_recording(41_000, 41_000) && m.lobby_since(41_000).is_none());
        }
        let mut m = lobby();
        m.still_in_menu(39_000);
        m.loading_screen(40_000);
        m.still_in_menu(41_000);
        assert!(m.want_recording(41_000, 41_000));
        // Started with Settings open: not known where.
        let mut m = sm();
        m.still_in_menu(1_000);
        assert!(m.want_recording(1_000, 1_000));
    }

    /// Minimised in the menus: no pictures come, so no menu is seen either. It
    /// was taken for a game about to begin, and the last one wasn't read.
    #[test]
    fn a_game_minimised_in_the_menus_is_still_there() {
        let mut m = sm();
        for t in (0..30_000).step_by(1000) {
            m.on_signal(&Signal::Menu { t });
        }
        assert!(!m.want_recording(3_600_000, 29_500));
        // Back, and it isn't the menu any more: at once.
        assert!(m.want_recording(3_600_000, 3_600_000));
    }

    /// Friends' games of 2026-12-27: on the menu's other pages, which don't have
    /// its bar, the recorder came back on, and no game was read for minutes.
    #[test]
    fn the_lobby_is_the_menu_and_its_pages_until_a_match_comes() {
        let menu = |m: &mut SessionManager, from: i64, to: i64| (from..=to).step_by(1_000).for_each(|t| drop(m.on_signal(&Signal::Menu { t })));
        let mut m = sm();
        assert_eq!(m.lobby_since(0), None);
        menu(&mut m, 1_000, 3_000);
        assert_eq!(m.lobby_since(3_000), None, "read once or twice");
        menu(&mut m, 4_000, 30_000);
        assert_eq!(m.lobby_since(30_500), Some(1_000));
        assert!(m.want_recording(46_000, 46_000) && m.lobby_since(46_000).is_some(), "another page: recorded, and still the lobby");
        assert_eq!(m.lobby_since(60_000), None, "too long: a loading screen can have gone by");
        menu(&mut m, 61_000, 61_000);
        assert_eq!(m.lobby_since(61_500), Some(1_000));
        // Minimised there no picture comes, and back in a match it is over.
        assert!(m.lobby_since(61_500).is_some() && m.lobby_since(3_600_000).is_none());
        let ends = |sig: Option<Signal>| {
            let mut m = sm();
            menu(&mut m, 1_000, 30_000);
            match sig {
                Some(sig) => drop(m.on_signal(&sig)),
                None => m.loading_screen(30_200),
            }
            m.lobby_since(30_300).is_none()
        };
        assert!(ends(None) && ends(Some(Signal::InMatch { t: 30_200, clock: None })) && ends(Some(Signal::RoundBanner { t: 30_200, label: "Round 1".into(), number: Some(1) })));
        // Not while the game before is still open.
        let mut m = sm();
        hud(&mut m, 0, 100_000);
        menu(&mut m, 120_000, 127_000);
        assert!(m.session.is_some() && m.lobby_since(127_000).is_none());
    }

    #[test]
    fn game_end_is_known_before_the_report_closes() {
        // The results screens show while the game is still open (it closes
        // back at the menu): the moment of the end is what stills key off.
        let mut m = sm();
        hud(&mut m, 0, 100_000);
        assert_eq!(m.ending_since(), None);
        m.on_signal(&Signal::MatchEnd { t: 101_000, kind: EndKind::Victory, text: "WINNERS".into() });
        assert!(m.session.is_some());
        assert_eq!(m.ending_since(), Some(101_000));
    }

    #[test]
    fn summary_screen_does_not_overwrite_win() {
        let mut m = sm();
        hud(&mut m, 0, 100_000);
        m.on_signal(&Signal::MatchEnd { t: 101_000, kind: EndKind::Victory, text: "WINNERS".into() });
        m.on_signal(&Signal::MatchEnd { t: 140_000, kind: EndKind::Generic, text: "MATCH SUMMARY".into() });
        assert_eq!(m.session.as_ref().unwrap().result, Some(EndKind::Victory));
    }

    #[test]
    fn results_screen_after_win_is_not_a_new_round() {
        // Nozomi: the "WINNERS / EXTRACTED" banner read as a killfeed row
        // 10 s after the win opened a phantom "Match 2".
        let mut m = sm();
        hud(&mut m, 0, 100_000);
        m.on_signal(&Signal::MatchEnd { t: 101_000, kind: EndKind::Victory, text: "WINNERS".into() });
        m.on_signal(&Signal::Kill { t: 111_500, killer: "WINNERS".into(), victim: "EXTRACTED".into(), killer_rgb: None, victim_rgb: Some([254, 195, 31]), second: false, reads: vec![], seen: 0, video: 0, icon: None, at: vec![] });
        m.on_signal(&Signal::InMatch { t: 112_000, clock: None });
        assert_eq!(m.session.as_ref().unwrap().matches.len(), 1);
    }

    #[test]
    fn deaths_checked_against_the_killfeed() {
        // Bernal: the death screen read twice a second apart, and the next
        // death (after a revive) missed entirely.
        use crate::lobby::{RosterRead, RosterRow};
        let row = |n: &str, rgb: Option<[u8; 3]>, own| RosterRow { name: n.into(), rgb, own, stats: ScoreRow::default(), build: None, tag: None, rs: None, cells: false, drawn: None, y: None };
        let kill = |t, k: &str, kc, v: &str, vc, revive| KillRec { t_ms: t, killer_raw: k.into(), victim_raw: v.into(), killer_rgb: Some(kc), victim_rgb: Some(vc), revive, ..Default::default() };
        let death = |id, t| Event { id, t_ms: t, kind: EventKind::Death, detail: None, raw_detail: Some("HAAKLAGGAXXOKN".into()), team: None, source: Source::DeathScreen, confidence: 0.8, status: EventStatus::Confirmed, range_start_ms: None, user_locked: false, user_who: None };
        let (blue, orange) = ([0, 133, 187], [213, 114, 28]);
        let mut m = Match {
            index: 1, label: "Match 1".into(), started_ms: 0, ended_ms: Some(600_000), end_kind: None, end_text: None,
            events: vec![death(1, 37_000), death(2, 38_000)], scoreboards: vec![], stats: Stats::default(),
            kills: vec![
                kill(38_200, "HaaklaggAxxokn", orange, "Al-Nugnudato", blue, false),
                kill(42_100, "Pinfpenhac", blue, "Al-Nugnudato", blue, true),
                kill(47_000, "Hicdbozlic", orange, "Al-Nugnudato", blue, false),
            ],
            roster_reads: vec![RosterRead { t_ms: 10_000, rows: vec![
                row("AL-NUGNUDATO", None, true), row("PINFPENHAC", Some(blue), false), row("SIZMIMYU", Some(blue), false),
                row("HAAKLAGGAXXOKN", Some(orange), false), row("HICDBOZLIC", Some(orange), false), row("RPILLNEK", Some(orange), false),
            ], teams: vec![] }],
            chat: vec![], own_wipes: vec![], popup_heads: vec![], lobby: Default::default(), map: None, board_fills: vec![], objectives: vec![], through_by: None, cash: Default::default(), plates: vec![], opening_clock: None, health: Default::default(), awards: vec![], steals: vec![],
        };
        let mut next = 3;
        lobby::rebuild(&mut m, "Al-Nugnudato");
        reconcile_with_killfeed(&mut m, &mut next, true, None, &[]);
        let live: Vec<(i64, Option<&str>)> = m.events.iter().filter(|e| !matches!(e.status, EventStatus::Removed | EventStatus::Duplicate)).map(|e| (e.t_ms, e.detail.as_deref())).collect();
        assert_eq!(live, vec![(37_000, Some("HaaklaggAxxokn")), (47_000, Some("Hicdbozlic"))]);
        // Idempotent.
        reconcile_with_killfeed(&mut m, &mut next, true, None, &[]);
        assert_eq!(m.events.iter().filter(|e| !matches!(e.status, EventStatus::Removed | EventStatus::Duplicate)).count(), 2);
    }

    #[test]
    fn a_long_death_screen_seen_again_is_the_same_death() {
        // Monaco tournament 2026-12-04: dead ~50 s (no revive), the death
        // screen lost for a few seconds and read again naming the same
        // killer: one death (one killfeed row), not two. The next real death
        // (its own row) stays.
        use crate::lobby::{RosterRead, RosterRow};
        let row = |n: &str, rgb: Option<[u8; 3]>, own| RosterRow { name: n.into(), rgb, own, stats: ScoreRow::default(), build: None, tag: None, rs: None, cells: false, drawn: None, y: None };
        let kill = |t, k: &str, kc, v: &str, vc| KillRec { t_ms: t, killer_raw: k.into(), victim_raw: v.into(), killer_rgb: Some(kc), victim_rgb: Some(vc), ..Default::default() };
        let death = |id, t, k: &str, source| Event { id, t_ms: t, kind: EventKind::Death, detail: Some(k.into()), raw_detail: Some(k.to_uppercase()), team: None, source, confidence: 0.8, status: EventStatus::Confirmed, range_start_ms: None, user_locked: false, user_who: None };
        let (blue, purple, pink) = ([0, 133, 187], [150, 90, 220], [230, 40, 140]);
        let mut m = Match {
            index: 1, label: "Match 1".into(), started_ms: 0, ended_ms: Some(630_000), end_kind: None, end_text: None,
            events: vec![death(1, 401_000, "Glipek", Source::Merged), death(2, 453_000, "Glipek", Source::DeathScreen), death(3, 525_000, "Roo_Zrompv", Source::Killfeed)],
            scoreboards: vec![], stats: Stats::default(),
            kills: vec![kill(400_500, "Glipek", purple, "HotGerere", blue), kill(524_500, "Roo_Zrompv", pink, "HotGerere", blue)],
            roster_reads: vec![RosterRead { t_ms: 10_000, rows: vec![
                row("HOTGERERE", None, true), row("DOLRCIHOHYCUULZ", Some(blue), false), row("KUURAKZAZZUH", Some(blue), false),
                row("GLIPEK", Some(purple), false), row("ROO_ZROMPV", Some(pink), false),
            ], teams: vec![] }],
            chat: vec![], own_wipes: vec![], popup_heads: vec![], lobby: Default::default(), map: None, board_fills: vec![], objectives: vec![], through_by: None, cash: Default::default(), plates: vec![], opening_clock: None, health: Default::default(), awards: vec![], steals: vec![],
        };
        let mut next = 4;
        lobby::rebuild(&mut m, "HotGerere");
        reconcile_with_killfeed(&mut m, &mut next, true, None, &[]);
        let live: Vec<i64> = m.events.iter().filter(|e| e.kind == EventKind::Death && !matches!(e.status, EventStatus::Removed | EventStatus::Duplicate)).map(|e| e.t_ms).collect();
        assert_eq!(live, vec![401_000, 525_000]);
    }

    /// Monaco tournament 2026-12-04, round 2 at 6:12: "IQ > HotGerere",
    /// the killer seen but unreadable ("?", pink). No death screen read:
    /// the row is the death, by an unknown pink player.
    #[test]
    fn a_kill_by_an_unread_enemy_is_your_death() {
        use crate::lobby::{RosterRead, RosterRow};
        let row = |n: &str, rgb: Option<[u8; 3]>, own| RosterRow { name: n.into(), rgb, own, stats: ScoreRow::default(), build: None, tag: None, rs: None, cells: false, drawn: None, y: None };
        let (blue, pink) = ([0, 133, 187], [230, 40, 140]);
        let mut m = Match {
            index: 1, label: "Match 1".into(), started_ms: 0, ended_ms: Some(630_000), end_kind: None, end_text: None,
            events: vec![], scoreboards: vec![], stats: Stats::default(),
            kills: vec![KillRec { t_ms: 372_000, killer_raw: crate::detector::UNREAD_KILLER.into(), victim_raw: "HotGerere".into(), killer_rgb: Some(pink), victim_rgb: Some(blue), ..Default::default() }],
            roster_reads: vec![RosterRead { t_ms: 10_000, rows: vec![
                row("HOTGERERE", None, true), row("DOLRCIHOHYCUULZ", Some(blue), false), row("KUURAKZAZZUH", Some(blue), false),
                row("SUTULONIM", Some(pink), false), row("ROO_ZROMPV", Some(pink), false),
            ], teams: vec![] }],
            chat: vec![], own_wipes: vec![], popup_heads: vec![], lobby: Default::default(), map: None, board_fills: vec![], objectives: vec![], through_by: None, cash: Default::default(), plates: vec![], opening_clock: None, health: Default::default(), awards: vec![], steals: vec![],
        };
        let mut next = 1;
        lobby::rebuild(&mut m, "HotGerere");
        reconcile_with_killfeed(&mut m, &mut next, true, None, &[]);
        let deaths: Vec<(i64, Option<&str>)> = m.events.iter().filter(|e| e.kind == EventKind::Death && !matches!(e.status, EventStatus::Removed | EventStatus::Duplicate)).map(|e| (e.t_ms, e.detail.as_deref())).collect();
        assert_eq!(deaths, vec![(372_000, Some(UNKNOWN_KILLER))]);

        // With the death screen read ("ELIMINATED BY: IQ"), its name stays.
        m.events.clear();
        m.events.push(Event { id: 1, t_ms: 371_000, kind: EventKind::Death, detail: Some("IQ".into()), raw_detail: Some("IQ".into()), team: None, source: Source::DeathScreen, confidence: 0.9, status: EventStatus::Confirmed, range_start_ms: None, user_locked: false, user_who: None });
        let mut next = 2;
        reconcile_with_killfeed(&mut m, &mut next, true, None, &[]);
        let deaths: Vec<(i64, Option<&str>)> = m.events.iter().filter(|e| e.kind == EventKind::Death && !matches!(e.status, EventStatus::Removed | EventStatus::Duplicate)).map(|e| (e.t_ms, e.detail.as_deref())).collect();
        assert_eq!(deaths, vec![(371_000, Some("IQ"))]);
    }

    /// A round of HotGerere's with these deaths, kill-feed rows ("killer >
    /// HotGerere") and boards (deaths so far).
    fn banner_round(events: Vec<Event>, rows: &[(i64, &str, [u8; 3])], boards: &[(i64, i64)]) -> Match {
        use crate::lobby::{RosterRead, RosterRow};
        let row = |n: &str, rgb: Option<[u8; 3]>, own| RosterRow { name: n.into(), rgb, own, stats: ScoreRow::default(), build: None, tag: None, rs: None, cells: false, drawn: None, y: None };
        let (blue, purple, pink) = ([0, 133, 187], [150, 90, 220], [230, 40, 140]);
        Match {
            index: 1, label: "Final Round".into(), started_ms: 0, ended_ms: Some(690_000), end_kind: None, end_text: None,
            events,
            scoreboards: boards.iter().map(|&(t, d)| ScoreSnapshot { t_ms: t, row: ScoreRow { deaths: Some(d), ..Default::default() }, rejected: false, final_screen: false }).collect(),
            stats: Stats::default(),
            kills: rows.iter().map(|&(t, k, c)| KillRec { t_ms: t, killer_raw: k.into(), victim_raw: "HotGerere".into(), killer_rgb: Some(c), victim_rgb: Some(blue), ..Default::default() }).collect(),
            roster_reads: vec![RosterRead { t_ms: 10_000, rows: vec![
                row("HOTGERERE", None, true), row("KUURAKZAZZUH", Some(blue), false), row("GILGOZXUSSIRZ", Some(blue), false),
                row("H.U.C.C.E", Some(purple), false), row("SOHSUPLUM", Some(purple), false), row("KUPOPUYA", Some(purple), false),
                row("OGUI", Some(pink), false), row("SOLET", Some(pink), false), row("GLIPEK", Some(pink), false),
            ], teams: vec![] }],
            chat: vec![], own_wipes: vec![], popup_heads: vec![], lobby: Default::default(), map: None, board_fills: vec![], objectives: vec![], through_by: None, cash: Default::default(), plates: vec![], opening_clock: None, health: Default::default(), awards: vec![], steals: vec![],
        }
    }

    fn my_death(id: u32, t: i64, k: &str, source: Source) -> Event {
        Event { id, t_ms: t, kind: EventKind::Death, detail: Some(k.into()), raw_detail: Some(k.into()), team: None, source, confidence: 0.8, status: EventStatus::Unverified, range_start_ms: None, user_locked: false, user_who: None }
    }

    fn banner(a: i64, b: i64) -> DeathBanner {
        DeathBanner { start_ms: a, end_ms: b, fresh: Some(true), killer: None }
    }

    fn live_deaths(m: &Match) -> Vec<i64> {
        m.events.iter().filter(|e| e.kind == EventKind::Death && !matches!(e.status, EventStatus::Removed | EventStatus::Duplicate | EventStatus::Misread | EventStatus::Inferred)).map(|e| e.t_ms).collect()
    }

    /// Monaco 2026-12-23 23:18, R3 7:56: the feed never showed the line, the
    /// death screen named MoncuZpipb. One line for it, from there, however
    /// often it's worked out; none where the board counts no such death, there
    /// is no board, or a line near it may be that death under a name unread.
    #[test]
    fn a_death_the_feed_never_showed_has_its_death_screens_line() {
        const BLUE: [u8; 3] = [26, 140, 185];
        const ORANGE: [u8; 3] = [211, 116, 28];
        let of = |boards: Vec<ScoreSnapshot>, victim: Option<&str>| {
            let mut kills = vec![row_of(100_000, "MoncuZpipb", ORANGE, "HotGerere", BLUE), row_of(300_000, "HotGerere", BLUE, "MoncuZpipb", ORANGE), row_of(320_000, "Scueedfecd", BLUE, "MoncuZpipb", ORANGE)];
            kills.extend(victim.map(|v| row_of(474_000, "MoncuZpipb", ORANGE, v, BLUE)));
            kills.sort_by_key(|k| k.t_ms);
            let events = vec![my_death(1, 100_000, "MoncuZpipb", Source::Killfeed), my_death(2, 476_000, "MoncuZpipb", Source::DeathScreen)];
            let mut m = kyoto_match();
            m.roster_reads.clear();
            (m.ended_ms, m.kills, m.events, m.scoreboards) = (Some(700_000), kills, events, boards);
            read_game(m, vec![banner(99_000, 110_000), banner(475_000, 490_000)])
        };
        let lines = |s: &Session| s.matches[0].kills.iter().filter(|k| k.from_death_screen).map(|k| (k.t_ms, k.killer.clone().unwrap(), k.victim.clone().unwrap())).collect::<Vec<_>>();
        let mut s = of(vec![board4(600_000, 1, 2, 0, 0)], None);
        for _ in 0..3 {
            assert_eq!(lines(&s), vec![(476_000, "MoncuZpipb".to_string(), "HotGerere".to_string())]);
            assert_eq!(live_deaths(&s.matches[0]), vec![100_000, 476_000]);
            s.recompute();
        }
        assert_eq!(lines(&of(vec![board4(600_000, 1, 1, 0, 0)], None)), vec![]);
        assert_eq!(lines(&of(vec![], None)), vec![]);
        assert_eq!(lines(&of(vec![board4(600_000, 1, 2, 0, 0)], Some("HotGerere"))), vec![]);
        assert_eq!(lines(&of(vec![board4(600_000, 1, 2, 0, 0)], Some("lpdhnna"))), vec![]);
    }

    /// Las Vegas 2026-12-04, Final Round: H.U.C.C.E killed HotGerere at
    /// 3:44 (row and banner), the team was wiped at 3:56, and the death
    /// screen read again at 4:06 named sohsuplum. One banner (3:43-4:08),
    /// no new one at 4:06, no row of its own: the 4:06 death is a re-read.
    #[test]
    fn a_death_with_no_new_banner_and_no_row_is_a_re_read() {
        let (purple, pink) = ([150, 90, 220], [230, 40, 140]);
        let events = vec![my_death(1, 224_000, "H.U.C.C.E", Source::Killfeed), my_death(2, 246_000, "sohsuplum", Source::DeathScreen), my_death(3, 281_000, "H.U.C.C.E", Source::Merged)];
        let rows = [(224_000, "H.U.C.C.E", purple), (281_000, "H.U.C.C.E", purple)];
        let _ = pink;
        // Board at 3:49 (0/2) and 7:54 (deaths 4): 2:21, 3:44, 4:41, 7:12.
        let boards = [(229_000, 2), (474_000, 4)];
        let mut m = banner_round(events, &rows, &boards);
        m.events.insert(0, my_death(4, 141_000, "sohsuplum", Source::Killfeed));
        m.kills.insert(0, KillRec { t_ms: 141_000, killer_raw: "sohsuplum".into(), victim_raw: "HotGerere".into(), killer_rgb: Some(purple), victim_rgb: Some([0, 133, 187]), ..Default::default() });
        m.events.push(my_death(5, 431_000, "H.U.C.C.E", Source::Merged));
        m.kills.push(KillRec { t_ms: 431_000, killer_raw: "H.U.C.C.E".into(), victim_raw: "HotGerere".into(), killer_rgb: Some(purple), victim_rgb: Some([0, 133, 187]), ..Default::default() });
        let banners = [banner(140_000, 165_100), banner(223_100, 248_300), banner(279_800, 307_300), banner(430_700, 440_900)];
        let mut next = 10;
        lobby::rebuild(&mut m, "HotGerere");
        reconcile_with_killfeed(&mut m, &mut next, true, Some(&banners), &[]);
        assert_eq!(live_deaths(&m), vec![141_000, 224_000, 281_000, 431_000]);
        assert_eq!(m.events.iter().find(|e| e.t_ms == 246_000).unwrap().status, EventStatus::Duplicate);
        // Idempotent.
        reconcile_with_killfeed(&mut m, &mut next, true, Some(&banners), &[]);
        assert_eq!(live_deaths(&m), vec![141_000, 224_000, 281_000, 431_000]);
    }

    /// Skyway 2026-12-04 20:57: the death screen read again at 9:53 during
    /// the team-wipe wait (the 9:22 banner still up, no new one), and at
    /// 6:37 inside the 6:15 death's banner. The board (8 at 10:45) once
    /// kept them as real; the banner says they're re-reads.
    #[test]
    fn re_reads_inside_one_banner_go_even_when_the_board_wants_more() {
        let pink = [230, 40, 140];
        let purple = [150, 90, 220];
        let events = vec![
            my_death(1, 375_000, "Ogui", Source::Merged),
            my_death(2, 397_000, "252", Source::DeathScreen),
            my_death(3, 562_000, "KupopuYA", Source::Merged),
            my_death(4, 593_000, "KupopuYA", Source::DeathScreen),
        ];
        let rows = [(375_000, "Ogui", pink), (562_000, "KupopuYA", purple)];
        // The slow-motion knockout ending's death shows no banner and no row.
        let boards = [(645_000, 3)];
        let mut m = banner_round(events, &rows, &boards);
        let banners = [banner(373_500, 408_600), banner(561_400, 593_300)];
        let mut next = 10;
        lobby::rebuild(&mut m, "HotGerere");
        reconcile_with_killfeed(&mut m, &mut next, true, None, &[]);
        // Before the banner check: the board keeps one of them.
        assert_eq!(live_deaths(&m).len(), 3);
        reconcile_with_killfeed(&mut m, &mut next, true, Some(&banners), &[]);
        assert_eq!(live_deaths(&m), vec![375_000, 562_000]);
    }

    /// A defib revive within ~2 s: no banner and no death card ever show.
    /// The kill-feed row is the death: a missing banner never removes it.
    #[test]
    fn a_death_the_kill_feed_shows_stays_without_a_banner() {
        let pink = [230, 40, 140];
        let events = vec![my_death(1, 100_000, "Glipek", Source::Killfeed), my_death(2, 200_000, "Solet", Source::Merged)];
        let rows = [(100_000, "Glipek", pink), (200_000, "Solet", pink)];
        let mut m = banner_round(events, &rows, &[]);
        let banners = [banner(199_500, 215_000)];
        let mut next = 10;
        lobby::rebuild(&mut m, "HotGerere");
        reconcile_with_killfeed(&mut m, &mut next, true, Some(&banners), &[]);
        assert_eq!(live_deaths(&m), vec![100_000, 200_000]);
    }

    /// Monaco 2026-12-04 17:16, round 1: the team line said 41 kills, the
    /// scoreboard 25 + 9 + 5: two teammates' self-eliminations were in it.
    #[test]
    fn a_self_elimination_is_no_kill_of_the_team() {
        let mut m = kyoto_match();
        m.kills.clear();
        m.kills.push(KillRec { t_ms: 300_000, victim_raw: "RmaaXiddj".into(), victim_rgb: Some([0, 133, 187]), second: true, ..Default::default() });
        let mut s = Session::new(0, "Al-Nugnudato");
        s.matches.push(m);
        s.recompute();
        let m = &s.matches[0];
        assert!(m.kills[0].self_kill, "{:?}", m.kills[0]);
        let own = m.lobby.teams.iter().find(|t| t.slot == lobby::OWN_SLOT).unwrap();
        assert_eq!((own.kills, own.deaths), (0, 1));
    }

    /// Quick Cash 2026-12-04 17:16, 10:04: you eliminated yourself. The row
    /// is "> HotGerere" (no killer), the death screen names you, and its
    /// banner wasn't seen as a new one. The row proves the death: the board
    /// counts it.
    #[test]
    fn a_self_elimination_row_is_a_death() {
        let events = vec![my_death(1, 100_000, "Glipek", Source::Killfeed), my_death(2, 601_000, "HotGerere", Source::DeathScreen)];
        let mut m = banner_round(events, &[(100_000, "Glipek", [230, 40, 140])], &[(650_000, 2)]);
        m.kills.push(KillRec { t_ms: 603_000, killer_raw: String::new(), victim_raw: "HotGerere".into(), victim_rgb: Some([0, 133, 187]), ..Default::default() });
        let banners = [banner(99_500, 115_000), DeathBanner { start_ms: 602_500, end_ms: 634_700, fresh: Some(false), killer: None }];
        let mut next = 10;
        lobby::rebuild(&mut m, "HotGerere");
        reconcile_with_killfeed(&mut m, &mut next, true, Some(&banners), &[]);
        assert_eq!(live_deaths(&m), vec![100_000, 601_000]);
    }

    /// Galaxy Estates 2026-12-28 22:46, 12:25: "ELIMINATED SELF" was read as
    /// the name "fillWINATfDBY". The row says it was you, or the bar does.
    #[test]
    fn a_misread_heading_is_nobodys_name() {
        let run = |raw: &str, row: bool, bar: Option<&str>| {
            let mut m = banner_round(vec![my_death(1, 100_000, "Glipek", Source::Killfeed), my_death(2, 601_000, raw, Source::DeathScreen)], &[(100_000, "Glipek", [230, 40, 140])], &[(650_000, 2)]);
            if row {
                m.kills.push(KillRec { t_ms: 600_000, killer_raw: String::new(), victim_raw: "HotGerere".into(), victim_rgb: Some([0, 133, 187]), second: true, ..Default::default() });
            }
            let banners = [banner(99_500, 115_000), DeathBanner { start_ms: 600_500, end_ms: 634_700, fresh: Some(true), killer: bar.map(String::from) }];
            lobby::rebuild(&mut m, "HotGerere");
            reconcile_with_killfeed(&mut m, &mut 10, true, Some(&banners), &[]);
            let e = m.events.iter().find(|e| e.t_ms > 590_000 && e.kind == EventKind::Death && e.status != EventStatus::Duplicate).unwrap().clone();
            (e.detail, e.team)
        };
        let me = (Some("HotGerere".to_string()), Some(lobby::OWN_SLOT.to_string()));
        assert_eq!(run("fillWINATfDBY", true, None), me);
        assert_eq!(run("fillWINATfDBY", false, Some(BAR_SELF)), me);
        // An enemy the death screen names stays the killer.
        assert_eq!(run("Glipek", true, None).0.as_deref(), Some("Glipek"));
        // The bar's lettering: its E is an "f", its S a 5. A poor read still
        // has one it is closest to; one like nobody names nobody.
        assert_eq!(run("THE", false, Some("GAPfX")).0.as_deref(), Some("Glipek"));
        assert_eq!(run("THE", false, Some("nsrn")).0, None);
        assert_eq!(run("79", false, Some("6l1Pfk")).0.as_deref(), Some("Glipek"));
    }

    /// 2026-12-27, 18:05 to 20:34: the bar said who did it, the report a teammate, the
    /// owner or nobody.
    #[test]
    fn the_bar_says_who_eliminated_you() {
        use crate::lobby::{RosterRead, RosterRow};
        let (blue, purple, pink) = ([0, 133, 187], [150, 90, 220], [230, 40, 140]);
        let round = |raw: Option<&str>, row: Option<(&str, [u8; 3])>, bar: &str| {
            let names = [("HOTGERERE", None), ("SCUEEDFECD", Some(blue)), ("GILGOZXUSSIRZ", Some(blue)), ("LAKTWSLOGU", Some(purple)), ("TEZKOP", Some(purple)), ("ALISUGANP_COBA", Some(purple)), ("YUK_KISSIAZ", Some(pink)), ("CJRH1", Some(pink)), ("KAPZSENNZ48", Some(pink))];
            let mut e = my_death(1, 100_000, "", Source::DeathScreen);
            (e.detail, e.raw_detail) = (raw.map(String::from), raw.map(String::from));
            let mut m = banner_round(vec![e], &row.map(|(k, c)| (100_000, k, c)).into_iter().collect::<Vec<_>>(), &[]);
            let own = |n: &str| n == "HOTGERERE";
            m.roster_reads = vec![RosterRead { t_ms: 10_000, rows: names.map(|(n, rgb)| RosterRow { name: n.into(), rgb, own: own(n), stats: ScoreRow::default(), build: None, tag: None, rs: None, cells: false, drawn: None, y: None }).to_vec(), teams: vec![] }];
            (m, vec![DeathBanner { killer: Some(bar.into()), ..banner(98_500, 115_000) }])
        };
        let run = |raw: Option<&str>, row: Option<(&str, [u8; 3])>, bar: &str| {
            let (m, banners) = round(raw, row, bar);
            let s = read_game(m, banners);
            let e = s.matches[0].events.iter().find(|e| e.kind == EventKind::Death).unwrap();
            assert_eq!(live_deaths(&s.matches[0]), vec![100_000]);
            (e.detail.clone().unwrap_or_default().to_uppercase(), e.team.as_deref() == Some(lobby::OWN_SLOT))
        };
        let enemy = |n: &str| (n.to_string(), false);
        // Over a teammate, the owner, a made-up name, nobody and another enemy.
        assert_eq!(run(Some("GilgoZxus"), None, "LAKTWSLOGU"), enemy("LAKTWSLOGU"));
        assert_eq!(run(Some("CJRHI"), Some(("GilgoZxussirz", blue)), "CJRHI"), enemy("CJRH1"));
        assert_eq!(run(Some("HOTZERERE"), None, "TEZKOP"), enemy("TEZKOP"));
        assert_eq!(run(Some("THE"), None, "TEZKOP"), enemy("TEZKOP"));
        assert_eq!(run(None, None, "YUK KISSIAZ"), enemy("YUK_KISSIAZ"));
        assert_eq!(run(Some("Tezkop"), Some(("Tezkop", purple)), "KAPZSENN248"), enemy("KAPZSENNZ48"));
        // Two words, and with a tag left in front.
        assert_eq!(run(Some("Scueedfecd"), Some(("Scueedfecd", blue)), "ALISUGANP COBA"), enemy("ALISUGANP_COBA"));
        assert_eq!(run(Some("Scueedfecd"), None, "VUZS TEZKOP"), enemy("TEZKOP"));
        // A teammate only where the bar names him; nobody for one like no player.
        assert_eq!(run(Some("Tezkop"), None, "SCUEEDFECD"), ("SCUEEDFECD".to_string(), true));
        assert_eq!(run(Some("Tezkop"), Some(("Tezkop", purple)), "VUZS"), enemy("TEZKOP"));
        // You, or nobody: "ELIMINATED SELF", "ELIMINATED BY A HAZARD".
        for bar in [BAR_SELF, BAR_HAZARD] {
            assert_eq!(run(Some("Unknown"), None, bar), ("HOTGERERE".to_string(), true));
        }

        // A name the owner gave stays, and one they said was right.
        let (m, banners) = round(Some("Scueedfecd"), None, "TEZKOP");
        let mut s = read_game(m, vec![]);
        let shown = |s: &Session| s.matches[0].events[0].detail.clone().unwrap_or_default().to_uppercase();
        crate::edit::set_event_who(&mut s, 1, Some("LAKTWSLOGU".into())).unwrap();
        s.death_banners = banners.clone();
        s.recompute();
        assert_eq!(shown(&s), "LAKTWSLOGU");
        let (m, _) = round(Some("LaktwSlogu"), None, "TEZKOP");
        let mut s = read_game(m, vec![]);
        crate::edit::update_event(&mut s, 1, "confirm").unwrap();
        s.death_banners = banners.clone();
        s.recompute();
        assert_eq!(shown(&s), "LAKTWSLOGU");
        // So does one the bar gave.
        let (m, _) = round(Some("LaktwSlogu"), None, "TEZKOP");
        let mut s = read_game(m, banners);
        assert_eq!(shown(&s), "TEZKOP");
        crate::edit::update_event(&mut s, 1, "confirm").unwrap();
        s.recompute();
        assert_eq!(shown(&s), "TEZKOP");
    }

    /// The same, with the self-elimination row not read at all (its icon and
    /// arrow read as nothing, 2026-12-07): the death screen 8 minutes after
    /// the last death can't be that death's screen read again, you were long
    /// back. Only a death while you were still dead can be a re-read
    /// (17:16 10:04, Skyway 22:23 3:48, Monaco 16:00 8:58: 63-142 s after).
    #[test]
    fn a_death_long_after_the_last_is_no_re_read() {
        let events = vec![my_death(1, 100_000, "Glipek", Source::Killfeed), my_death(2, 601_000, "HotGerere", Source::DeathScreen)];
        let mut m = banner_round(events, &[(100_000, "Glipek", [230, 40, 140])], &[(650_000, 2)]);
        let banners = [banner(99_500, 115_000), DeathBanner { start_ms: 602_500, end_ms: 634_700, fresh: Some(false), killer: None }];
        let mut next = 10;
        lobby::rebuild(&mut m, "HotGerere");
        reconcile_with_killfeed(&mut m, &mut next, true, Some(&banners), &[]);
        assert_eq!(live_deaths(&m), vec![100_000, 601_000]);
        // 63 s after, revived in between (Skyway 2026-12-04 22:23, 3:48).
        let events = vec![my_death(1, 167_000, "Glipek", Source::Killfeed), my_death(2, 230_000, "HotGerere", Source::DeathScreen)];
        let mut m = banner_round(events, &[(167_000, "Glipek", [230, 40, 140])], &[(260_000, 2)]);
        m.kills.push(KillRec { t_ms: 189_000, killer_raw: "KuurakZazzuh".into(), victim_raw: "HotGerere".into(), killer_rgb: Some([0, 133, 187]), victim_rgb: Some([0, 133, 187]), ..Default::default() });
        let banners = [banner(166_000, 180_000), DeathBanner { start_ms: 228_000, end_ms: 240_000, fresh: Some(false), killer: None }];
        lobby::rebuild(&mut m, "HotGerere");
        reconcile_with_killfeed(&mut m, &mut next, true, Some(&banners), &[]);
        assert_eq!(live_deaths(&m), vec![167_000, 230_000]);
    }

    /// A game whose rounds were read from the footage and checked for death
    /// banners.
    fn read_game(m: Match, banners: Vec<DeathBanner>) -> Session {
        let mut s = Session::new(0, "HotGerere");
        s.round_reading_off = true;
        s.rounds = crate::postmatch::ROUNDS_VERSION;
        s.banners = 1;
        s.death_banners = banners;
        s.ended_ms = m.ended_ms;
        s.matches.push(m);
        s.recompute();
        s
    }

    fn board4(t: i64, e: i64, d: i64, a: i64, r: i64) -> ScoreSnapshot {
        ScoreSnapshot { t_ms: t, row: ScoreRow { elims: Some(e), deaths: Some(d), assists: Some(a), revives: Some(r), ..Default::default() }, rejected: false, final_screen: false }
    }

    fn row_of(t: i64, k: &str, kc: [u8; 3], v: &str, vc: [u8; 3]) -> KillRec {
        KillRec { t_ms: t, killer_raw: k.into(), victim_raw: v.into(), killer_rgb: Some(kc), victim_rgb: Some(vc), ..Default::default() }
    }

    fn my_elim(id: u32, t: i64, v: Option<&str>, source: Source) -> Event {
        Event { id, t_ms: t, kind: EventKind::Elim, detail: v.map(Into::into), raw_detail: v.map(Into::into), team: None, source, confidence: 0.8, status: EventStatus::Unverified, range_start_ms: None, user_locked: false, user_who: None }
    }

    fn live_of(m: &Match, kind: EventKind) -> Vec<&Event> {
        m.events.iter().filter(|e| e.kind == kind && !matches!(e.status, EventStatus::Removed | EventStatus::Duplicate | EventStatus::Misread | EventStatus::Inferred)).collect()
    }

    /// Skyway 2026-12-04 20:57, Knockout Round 1: the 8th death came in the
    /// slow-motion knockout ending, which shows no kill-feed row and no
    /// banner. The board read after the end (10:45) counts it. It was an
    /// unnamed board placeholder at 10:45; it's a death at the round's end
    /// (10:42), from the board.
    #[test]
    fn the_knockout_ending_death_comes_from_the_board_at_the_round_end() {
        let (purple, pink) = ([150, 90, 220], [230, 40, 140]);
        let events = vec![my_death(1, 375_000, "Ogui", Source::Merged), my_death(2, 562_000, "KupopuYA", Source::Merged)];
        let rows = [(375_000, "Ogui", pink), (562_000, "KupopuYA", purple)];
        let mut m = banner_round(events, &rows, &[(586_000, 2), (645_000, 3)]);
        m.ended_ms = Some(642_000);
        let s = read_game(m, vec![banner(373_500, 408_600), banner(561_400, 593_300)]);
        let m = &s.matches[0];
        assert_eq!(live_deaths(m), vec![375_000, 562_000, 642_000]);
        let d = m.events.iter().find(|e| e.t_ms == 642_000).unwrap();
        assert_eq!((d.source, d.status, d.detail.as_deref(), d.range_start_ms), (Source::Scoreboard, EventStatus::Confirmed, None, None));
        assert_eq!(m.stats.deaths, 3);
        assert!(m.stats.board_check.is_empty(), "{:?}", m.stats.board_check);
        assert!(m.events.iter().all(|e| e.status != EventStatus::Inferred));
        // Worked out again each time, never twice.
        let mut s = s;
        s.recompute();
        assert_eq!(live_deaths(&s.matches[0]).len(), 3);
        // Removed by the user: it stays removed, and isn't made again.
        let e = s.matches[0].events.iter_mut().find(|e| e.source == Source::Scoreboard).unwrap();
        e.status = EventStatus::Removed;
        e.user_locked = true;
        s.recompute();
        assert_eq!(live_deaths(&s.matches[0]), vec![375_000, 562_000]);
        assert_eq!(s.matches[0].events.iter().filter(|e| e.source == Source::Scoreboard).count(), 1);
        assert_eq!(s.matches[0].stats.board_check.len(), 1);
    }

    /// The same round with its TAB up again after it (12:00.2 in the
    /// recording): the last two boards count the same, and the death was gone.
    /// However many follow, and one up just before the end changes nothing.
    #[test]
    fn more_boards_after_the_round_keep_the_knockout_ending_death() {
        let (purple, pink) = ([150, 90, 220], [230, 40, 140]);
        for boards in [&[(645_000, 3), (646_000, 3)][..], &[(645_000, 3), (646_000, 3), (652_000, 3)], &[(641_000, 2), (645_000, 3), (646_000, 3)], &[(641_000, 2), (642_500, 2), (645_000, 3)]] {
            let events = vec![my_death(1, 375_000, "Ogui", Source::Merged), my_death(2, 562_000, "KupopuYA", Source::Merged)];
            let rows = [(375_000, "Ogui", pink), (562_000, "KupopuYA", purple)];
            let all: Vec<(i64, i64)> = [(586_000, 2), (590_000, 2)].iter().chain(boards).copied().collect();
            let mut m = banner_round(events, &rows, &all);
            m.ended_ms = Some(642_000);
            let s = read_game(m, vec![banner(373_500, 408_600), banner(561_400, 593_300)]);
            assert_eq!(live_deaths(&s.matches[0]), vec![375_000, 562_000, 642_000], "{boards:?}");
        }
    }

    /// A death the board counts mid-round, with nothing read: only a note.
    /// No unnamed placeholder death.
    #[test]
    fn a_death_only_the_board_counts_mid_round_is_a_note() {
        let (purple, pink) = ([150, 90, 220], [230, 40, 140]);
        let events = vec![my_death(1, 375_000, "Ogui", Source::Merged), my_death(2, 562_000, "KupopuYA", Source::Merged)];
        let rows = [(375_000, "Ogui", pink), (562_000, "KupopuYA", purple)];
        let mut m = banner_round(events, &rows, &[(300_000, 1), (586_000, 3)]);
        m.ended_ms = Some(642_000);
        let s = read_game(m, vec![banner(373_500, 408_600), banner(561_400, 593_300)]);
        let m = &s.matches[0];
        assert_eq!(live_deaths(m), vec![375_000, 562_000]);
        assert_eq!(m.stats.deaths, 2);
        let g = |stat: &str, diff, from_ms, to_ms| BoardGap { stat: stat.into(), diff, from_ms, to_ms, before_recording: false };
        assert_eq!(m.stats.board_check, vec![g("deaths", 1, 0, 300_000)]);
        assert!(m.events.iter().all(|e| e.status != EventStatus::Inferred && e.source != Source::Scoreboard));
    }

    /// Skyway 2026-12-04 20:57: bhutdebh killed you at 3:49 (banner
    /// 3:48-4:17) and KuurakZazzuh killed Cepucm at 3:52. That assist shows
    /// no pop-up; the board counts it. It goes in the span you were dead,
    /// as a range, from the board.
    #[test]
    fn an_assist_while_dead_comes_from_the_board_as_a_range() {
        let (blue, pink, purple) = ([0, 133, 187], [230, 40, 140], [150, 90, 220]);
        let mut m = banner_round(vec![my_death(1, 229_000, "Solet", Source::Killfeed)], &[(229_000, "Solet", pink)], &[]);
        m.kills.push(row_of(232_000, "KuurakZazzuh", blue, "Solet", pink));
        // A teammate's kill while you're up: no assist of yours to give.
        m.kills.push(row_of(461_000, "KuurakZazzuh", blue, "KupopuYA", purple));
        m.scoreboards = vec![board4(59_000, 0, 0, 0, 0), board4(586_000, 0, 1, 1, 0)];
        let s = read_game(m, vec![banner(228_000, 257_000)]);
        let m = &s.matches[0];
        let a = live_of(m, EventKind::Assist);
        assert_eq!(a.len(), 1);
        assert_eq!((a[0].source, a[0].range_start_ms, a[0].t_ms), (Source::Scoreboard, Some(228_000), 257_000));
        assert_eq!(m.stats.assists, 1);
        assert!(m.stats.board_check.is_empty(), "{:?}", m.stats.board_check);
    }

    /// Las Vegas 2026-12-04, Match 2: dead 6:28-6:41, GilgoZxussirz and
    /// KuurakZazzuh both got a kill then (6:35, 6:38); the board counts one
    /// assist more than the pop-ups. Which kill is unknown: one assist over
    /// the span. A teammate's kill with a pop-up (7:52) is that pop-up's.
    #[test]
    fn two_kills_while_dead_one_assist_short_gives_one_range() {
        let (blue, pink) = ([0, 133, 187], [230, 40, 140]);
        let mut m = banner_round(vec![my_death(1, 389_000, "Ogui", Source::Merged)], &[(389_000, "Ogui", pink)], &[]);
        m.kills.push(KillRec { revive: true, ..row_of(403_000, "GilgoZxussirz", blue, "HotGerere", blue) });
        m.kills.push(row_of(395_000, "GilgoZxussirz", blue, "Ogui", pink));
        m.kills.push(row_of(398_000, "KuurakZazzuh", blue, "Solet", pink));
        m.kills.push(row_of(476_000, "KuurakZazzuh", blue, "Glipek", pink));
        m.events.push(Event { id: 9, t_ms: 472_000, kind: EventKind::Assist, detail: None, raw_detail: None, team: None, source: Source::Popup, confidence: 0.6, status: EventStatus::Unverified, range_start_ms: None, user_locked: false, user_who: None });
        m.scoreboards = vec![board4(274_000, 0, 0, 0, 0), board4(660_000, 0, 1, 2, 0)];
        let s = read_game(m, vec![banner(388_000, 401_000)]);
        let m = &s.matches[0];
        let a: Vec<(Source, Option<i64>, i64)> = live_of(m, EventKind::Assist).iter().map(|e| (e.source, e.range_start_ms, e.t_ms)).collect();
        assert_eq!(a, vec![(Source::Scoreboard, Some(388_000), 401_000), (Source::Popup, None, 472_000)]);
        assert_eq!(m.stats.assists, 2);
        assert!(m.stats.board_check.is_empty(), "{:?}", m.stats.board_check);
    }

    /// The board counts an assist no pop-up showed while you were up: no
    /// telling where. Only a note.
    #[test]
    fn an_assist_short_while_up_is_only_a_note() {
        let (blue, pink) = ([0, 133, 187], [230, 40, 140]);
        let mut m = banner_round(vec![], &[], &[]);
        m.kills.push(row_of(100_000, "KuurakZazzuh", blue, "Solet", pink));
        m.scoreboards = vec![board4(50_000, 0, 0, 0, 0), board4(200_000, 0, 0, 1, 0)];
        let s = read_game(m, vec![]);
        let m = &s.matches[0];
        assert!(live_of(m, EventKind::Assist).is_empty());
        assert_eq!(m.stats.assists, 0);
        assert_eq!(m.stats.board_check, vec![BoardGap { stat: "assists".into(), diff: 1, from_ms: 50_000, to_ms: 200_000, before_recording: false }]);
    }

    /// Monaco 2026-12-04 18:54, R1: Glipek eliminated you at 6:41 and at 7:26
    /// the death screen was read again ("TO"). An assist of yours in between
    /// would mean you were back up, and make that a second death: the one at
    /// 6:58 was the teammate's you watched, and is no event.
    #[test]
    fn a_death_screen_read_again_is_a_death_only_if_you_were_back_up() {
        let purple = [150, 90, 220];
        for (assist, deaths) in [(false, vec![400_800]), (true, vec![400_800, 446_500])] {
            let mut events = vec![my_death(1, 400_800, "Glipek", Source::Merged), my_death(2, 446_500, "TO", Source::DeathScreen)];
            if assist {
                events.push(pop_up(3, 418_400, EventKind::Assist));
            }
            let s = read_game(banner_round(events, &[(400_800, "Glipek", purple)], &[]), vec![banner(401_000, 465_000)]);
            assert_eq!(live_deaths(&s.matches[0]), deaths, "assist {assist}");
        }
    }

    /// Las Vegas 2026-12-04 21:43, R2 6:32: the read a second saw "ASSIST"
    /// with no title yet, the close look its title too, and two teammates'
    /// kills were near. One pop-up, one assist. A second title is another.
    #[test]
    fn a_second_look_at_one_pop_up_is_no_second_assist() {
        let mut s = Session::new(0, "HotGerere");
        s.matches.push(banner_round(vec![], &[], &[]));
        let look = |t: i64, n: Option<&str>| Signal::Assist { t, name: n.map(Into::into) };
        let count = |s: &Session| s.matches[0].events.iter().filter(|e| e.kind == EventKind::Assist).count();
        apply_round_signals(&mut s, &[look(392_000, None)]);
        apply_round_signals(&mut s, &[look(391_700, Some("NETSIUD2YUUC"))]);
        assert_eq!(count(&s), 1);
        apply_round_signals(&mut s, &[look(391_700, Some("NETSLUD2YUUC")), look(393_000, None)]);
        assert_eq!(count(&s), 1);
        apply_round_signals(&mut s, &[look(394_000, Some("GUNHILDA"))]);
        assert_eq!(count(&s), 2);
    }

    /// Skyway 2026-12-04 20:57 at 10:30: the pop-up said Cepucm, the one feed
    /// row a second later read "HotGerere > Cku". One kill, and the board
    /// (7 at 9:46, 8 would be one too many at 10:45) agrees.
    #[test]
    fn a_pop_up_and_a_garbled_row_of_one_kill_count_once() {
        let (blue, purple) = ([0, 133, 187], [150, 90, 220]);
        let events = vec![my_elim(1, 630_000, Some("KupopuYA"), Source::Popup), my_elim(2, 631_000, Some("Cku"), Source::Killfeed)];
        let mut m = banner_round(events, &[], &[]);
        m.kills.push(row_of(631_000, "HotGerere", blue, "Cku", purple));
        m.scoreboards = vec![board4(586_000, 0, 0, 0, 0), board4(645_000, 1, 0, 0, 0)];
        m.ended_ms = Some(642_000);
        let s = read_game(m, vec![]);
        let m = &s.matches[0];
        let e: Vec<i64> = live_of(m, EventKind::Elim).iter().map(|e| e.t_ms).collect();
        assert_eq!(e, vec![630_000]);
        assert_eq!(m.stats.elims, 1);
        assert!(m.stats.board_check.is_empty(), "{:?}", m.stats.board_check);
    }

    /// The same row read again (same killer, same colour) is no row of its
    /// own: with no new banner, that death is a re-read too.
    #[test]
    fn a_death_on_an_earlier_deaths_row_needs_its_own_banner() {
        let pink = [230, 40, 140];
        // The death screen read again 3 s later, the first row still up; the
        // board (2) would keep both.
        let events = vec![my_death(1, 100_000, "Glipek", Source::Merged), my_death(2, 103_000, "Glipek", Source::DeathScreen)];
        let rows = [(100_000, "Glipek", pink)];
        let mut m = banner_round(events, &rows, &[(200_000, 2)]);
        let mut next = 10;
        lobby::rebuild(&mut m, "HotGerere");
        reconcile_with_killfeed(&mut m, &mut next, true, None, &[]);
        assert_eq!(live_deaths(&m), vec![100_000, 103_000]);
        let banners = [banner(99_500, 141_000)];
        reconcile_with_killfeed(&mut m, &mut next, true, Some(&banners), &[]);
        assert_eq!(live_deaths(&m), vec![100_000]);
        // With its own banner it's a second death.
        let banners = [banner(99_500, 101_000), banner(102_800, 150_000)];
        reconcile_with_killfeed(&mut m, &mut next, true, Some(&banners), &[]);
        assert_eq!(live_deaths(&m), vec![100_000, 103_000]);
    }

    /// Nozomi 2026-12-04 18:31, R1: the TAB board lay over the feed as you
    /// went down, the row is first read 8 s later. The banner has the moment;
    /// the row is that death's, not one more. Worked out again, the same.
    #[test]
    fn a_row_read_late_after_the_feed_was_covered_has_the_banners_time() {
        let pink = [230, 40, 140];
        let mut m = banner_round(vec![my_death(1, 571_300, "Solet", Source::Killfeed)], &[(571_300, "Solet", pink)], &[(564_000, 1)]);
        let mut next = 10;
        for _ in 0..2 {
            lobby::rebuild(&mut m, "HotGerere");
            reconcile_with_killfeed(&mut m, &mut next, true, Some(&[banner(563_100, 567_600)]), &[]);
            assert_eq!(live_deaths(&m), vec![563_100]);
            assert_eq!(m.kills.iter().map(|k| k.t_ms).collect::<Vec<_>>(), vec![563_100]);
        }
    }

    /// A banner that came back after its death's replay ("TEAM RESPAWNING",
    /// no "ELIMINATED BY") is no new death: a re-read there still goes.
    #[test]
    fn a_banner_back_after_the_replay_is_the_same_death() {
        let pink = [230, 40, 140];
        let events = vec![my_death(1, 307_000, "Solet", Source::Merged), my_death(2, 314_500, "Solet", Source::DeathScreen)];
        let rows = [(307_000, "Solet", pink)];
        let mut m = banner_round(events, &rows, &[(400_000, 2)]);
        let banners = [banner(305_600, 309_200), DeathBanner { start_ms: 314_200, end_ms: 341_900, fresh: Some(false), killer: None }];
        let mut next = 10;
        lobby::rebuild(&mut m, "HotGerere");
        reconcile_with_killfeed(&mut m, &mut next, true, Some(&banners), &[]);
        assert_eq!(live_deaths(&m), vec![307_000]);
    }

    /// TDM 2026-12-04 at 6:21: a death banner ("ELIMINATED BY") with no
    /// death read anywhere near it is a missed death, to be looked at; a
    /// banner back after a replay, or one not read, is not.
    #[test]
    fn a_new_banner_with_no_death_is_a_missed_death() {
        let pink = [230, 40, 140];
        let mut s = Session::new(0, "HotGerere");
        s.round_reading_off = true;
        s.rounds = crate::postmatch::ROUNDS_VERSION;
        s.banners = crate::postmatch::BANNERS_VERSION;
        s.matches.push(banner_round(vec![my_death(1, 100_000, "Glipek", Source::Merged)], &[(100_000, "Glipek", pink)], &[]));
        s.death_banners = vec![
            banner(99_500, 110_000),
            DeathBanner { start_ms: 381_000, end_ms: 388_000, fresh: Some(true), killer: Some("ATUFK Seke".into()) },
            DeathBanner { start_ms: 500_000, end_ms: 520_000, fresh: Some(false), killer: None },
            DeathBanner { start_ms: 560_000, end_ms: 561_000, fresh: None, killer: None },
        ];
        s.recompute();
        let missed: Vec<i64> = unclaimed_banners(&s).iter().map(|(_, b)| b.start_ms).collect();
        assert_eq!(missed, vec![381_000]);
        // Still not in the kill feed after a close look: from the banner.
        let b = s.death_banners[1].clone();
        assert!(add_banner_death(&mut s, 0, &b));
        let d: Vec<(i64, Source)> = s.matches[0].events.iter().filter(|e| e.kind == EventKind::Death).map(|e| (e.t_ms, e.source)).collect();
        assert_eq!(d, vec![(100_000, Source::Merged), (381_000, Source::DeathBanner)]);
        assert_eq!(s.matches[0].stats.deaths, 2);
        assert!(unclaimed_banners(&s).is_empty());
        // Added once only.
        assert!(!add_banner_death(&mut s, 0, &b));
        s.recompute();
        assert_eq!(live_deaths(&s.matches[0]), vec![100_000, 381_000]);
    }

    #[test]
    fn placement_line_ends_the_round() {
        // The KNOCKED OUT banner rarely reads; "6TH PLACE IN THE TOURNAMENT" does.
        let mut m = sm();
        hud(&mut m, 0, 100_000);
        m.on_signal(&Signal::Placement { t: 101_000, place: 6 });
        let s = m.session.as_ref().unwrap();
        assert_eq!(s.matches[0].ended_ms, Some(101_000));
        assert_eq!(s.matches[0].end_kind, Some(EndKind::Out));
        assert_eq!(s.result, Some(EndKind::Out));
    }

    #[test]
    fn late_event_attaches_to_ended_match() {
        let mut m = sm();
        hud(&mut m, 0, 100_000);
        m.on_signal(&Signal::MatchEnd { t: 101_000, kind: EndKind::Advance, text: "x".into() });
        m.on_signal(&Signal::Elim { t: 99_000, victim: None, source: Source::Popup, confidence: 0.7 });
        let s = m.session.as_ref().unwrap();
        assert_eq!(s.matches.len(), 1);
        assert_eq!(s.matches[0].events.len(), 1);
    }
    fn kyoto_match() -> Match {
        // Kyoto (2026-11-29): the death screen read twice 8 s apart (the
        // first time with a garbled killer), a killfeed and a merged reading
        // of one death a second apart, and one elim read three times.
        use crate::lobby::{RosterRead, RosterRow};
        let row = |n: &str, rgb: Option<[u8; 3]>, own| RosterRow { name: n.into(), rgb, own, stats: ScoreRow::default(), build: None, tag: None, rs: None, cells: false, drawn: None, y: None };
        let kill = |t, k: &str, kc, v: &str, vc, revive| KillRec { t_ms: t, killer_raw: k.into(), victim_raw: v.into(), killer_rgb: Some(kc), victim_rgb: Some(vc), revive, ..Default::default() };
        let ev = |id, t, kind, raw: &str, source, confidence| Event { id, t_ms: t, kind, detail: Some(raw.into()), raw_detail: Some(raw.into()), team: None, source, confidence, status: EventStatus::Unverified, range_start_ms: None, user_locked: false, user_who: None };
        let (blue, orange) = ([0, 133, 187], [240, 110, 0]);
        Match {
            index: 1, label: "Match 1".into(), started_ms: 0, ended_ms: Some(600_000), end_kind: None, end_text: None,
            events: vec![
                ev(1, 102_000, EventKind::Death, "GRAVC", Source::DeathScreen, 0.8),
                ev(2, 110_000, EventKind::Death, "Taro", Source::DeathScreen, 0.8),
                ev(3, 145_300, EventKind::Death, "JmacprKucdumic", Source::Killfeed, 0.75),
                ev(4, 146_400, EventKind::Death, "JMACPRKUCDUMIC", Source::Merged, 0.95),
                ev(5, 235_400, EventKind::Elim, "JMACPRKUCDUMIC", Source::Merged, 0.95),
                ev(6, 238_500, EventKind::Elim, "JmacprKucdumic", Source::Killfeed, 0.75),
                ev(7, 239_400, EventKind::Elim, "JmacprKucdumic", Source::Killfeed, 0.75),
            ],
            scoreboards: vec![], stats: Stats::default(),
            kills: vec![
                kill(122_000, "PalupFT", blue, "Al-Nugnudato", blue, true),
                kill(146_400, "JmacprKucdumic", orange, "Al-Nugnudato", blue, false),
                kill(160_000, "RmaaXiddj", blue, "Al-Nugnudato", blue, true),
                kill(235_400, "Al-Nugnudato", blue, "JmacprKucdumic", orange, false),
                kill(500_000, "Al-Nugnudato", blue, "RmaaXiddj", blue, true),
            ],
            roster_reads: vec![RosterRead { t_ms: 10_000, rows: vec![
                row("AL-NUGNUDATO", None, true), row("PALUPFT", Some(blue), false), row("RMAAXIDDJ", Some(blue), false),
                row("TARO", Some(orange), false), row("JMACPRKUCDUMIC", Some(orange), false), row("EGZOLAHUTIXH", Some(orange), false),
                row("CONTESTANT", Some(blue), false),
            ], teams: vec![] }],
            chat: vec![], own_wipes: vec![], popup_heads: vec![], lobby: Default::default(), map: None, board_fills: vec![], objectives: vec![], through_by: None, cash: Default::default(), plates: vec![], opening_clock: None, health: Default::default(), awards: vec![], steals: vec![],
        }
    }

    #[test]
    fn one_death_or_elim_read_twice_counts_once() {
        let mut s = Session::new(0, "Al-Nugnudato");
        s.matches.push(kyoto_match());
        s.recompute();
        let m = &s.matches[0];
        let st = |id| m.events.iter().find(|e| e.id == id).unwrap().status;
        // The garbled reading gives way to the one naming a real enemy.
        assert_eq!(st(1), EventStatus::Duplicate);
        assert_ne!(st(2), EventStatus::Duplicate);
        // The confident merged reading stays, the weaker killfeed one goes.
        assert_eq!(st(3), EventStatus::Duplicate);
        assert_ne!(st(4), EventStatus::Duplicate);
        assert_eq!((st(6), st(7)), (EventStatus::Duplicate, EventStatus::Duplicate));
        assert_eq!((m.stats.deaths, m.stats.elims), (2, 1));
        // A revive you gave after the last board read still counts.
        assert_eq!(m.stats.revives, 1);
        let me = m.lobby.players.iter().find(|p| p.is_player).unwrap();
        assert_eq!(me.stats.as_ref().unwrap().deaths, Some(2));
        // "CONTESTANT" holds an empty slot; it's nobody.
        assert!(m.lobby.players.iter().all(|p| p.name != "CONTESTANT"));
        // Worked out again on every rebuild, with the same answer.
        let before: Vec<_> = m.events.iter().map(|e| e.status).collect();
        s.recompute();
        assert_eq!(before, s.matches[0].events.iter().map(|e| e.status).collect::<Vec<_>>());
    }

    #[test]
    fn old_stored_duplicate_is_worked_out_again() {
        // Older logic removed the merged reading for good and kept the weaker one.
        let mut m = kyoto_match();
        m.events[3].status = EventStatus::Removed;
        m.events[3].detail = Some("Same death read twice".into());
        let mut s = Session::new(0, "Al-Nugnudato");
        s.matches.push(m);
        s.recompute();
        let e = s.matches[0].events.iter().find(|e| e.id == 4).unwrap();
        assert_ne!(e.status, EventStatus::Removed);
        assert_ne!(e.status, EventStatus::Duplicate);
        assert_eq!(e.detail.as_deref(), Some("JmacprKucdumic"));
    }

    #[test]
    fn results_screens_dont_start_a_game() {
        let mut m = sm();
        hud(&mut m, 0, 300_000);
        m.on_signal(&Signal::MatchEnd { t: 301_000, kind: EndKind::Victory, text: "WINNERS".into() });
        // Popups and rows on the results screens.
        m.on_signal(&Signal::Elim { t: 330_000, victim: None, source: Source::Popup, confidence: 0.7 });
        m.on_signal(&Signal::Kill { t: 331_000, killer: "EXTRACTED".into(), victim: "x".into(), killer_rgb: None, victim_rgb: None, second: false, reads: vec![], seen: 0, video: 0, icon: None, at: vec![] });
        assert!(m.tick(340_000).is_empty(), "the session waits through the results screens");
        // The mode only read on the summary screen still lands on the game.
        m.on_signal(&Signal::Mode { t: 355_000, name: "Quick Cash".into(), tournament: false });
        {
            let s = m.session.as_ref().unwrap();
            assert_eq!(s.mode.as_deref(), Some("Quick Cash"));
            assert_eq!(s.matches.len(), 1);
            assert!(s.matches[0].events.is_empty());
            assert!(s.matches[0].kills.is_empty());
        }
        for t in (370_000..=380_000).step_by(1000) {
            m.on_signal(&Signal::Menu { t });
        }
        assert_eq!(m.tick(380_000), vec![Action::FinalizeRequested(FinalizeReason::BackToMenu)]);
        m.finalize(380_000, FinalizeReason::BackToMenu).unwrap();
        // A late popup right after doesn't make a new "game"...
        m.on_signal(&Signal::Elim { t: 385_000, victim: None, source: Source::Popup, confidence: 0.7 });
        assert!(m.session.is_none());
        // ...but the next game's HUD does.
        hud(&mut m, 500_000, 510_000);
        assert!(m.session.is_some());
    }

    #[test]
    fn results_echo_is_folded_into_the_game() {
        let mut real = Session::new(0, "Al-Nugnudato");
        real.ended_ms = Some(672_000);
        real.result = Some(EndKind::Victory);
        let mut echo = Session::new(697_000, "Al-Nugnudato");
        echo.ended_ms = Some(730_000);
        echo.mode = Some("Quick Cash".into());
        echo.matches.push(Match { index: 1, label: "Match 1".into(), started_ms: 697_000, ended_ms: Some(730_000), end_kind: Some(EndKind::Generic), end_text: None, events: vec![], scoreboards: vec![], stats: Stats::default(), kills: vec![], roster_reads: vec![], chat: vec![], own_wipes: vec![], popup_heads: vec![], lobby: Default::default(), map: None, board_fills: vec![], objectives: vec![], through_by: None, cash: Default::default(), plates: vec![], opening_clock: None, health: Default::default(), awards: vec![], steals: vec![] });
        assert!(is_results_echo(&real, &echo));
        absorb_echo(&mut real, &echo);
        assert_eq!(real.mode.as_deref(), Some("Quick Cash"));
        // A real next game (a full round) isn't one.
        echo.ended_ms = Some(697_000 + 600_000);
        assert!(!is_results_echo(&real, &echo));
    }

    #[test]
    fn the_loading_screen_starts_recording_again_at_once() {
        // 2026-12-04: recording came back ~15 s after the last menu read, so
        // the map's loading screen (its colour block) was never recorded.
        let mut m = sm();
        for t in (0..30_000).step_by(1000) {
            m.on_signal(&Signal::Menu { t });
        }
        assert!(!m.want_recording(31_000, 31_000));
        m.loading_screen(31_000);
        assert!(m.want_recording(31_000, 31_000));
        // Back in the menu after all: stops again after the usual wait.
        for t in (40_000..70_000).step_by(1000) {
            m.on_signal(&Signal::Menu { t });
        }
        assert!(!m.want_recording(70_000, 70_000));
    }

    #[test]
    fn menu_reads_lagging_dont_flap_recording() {
        let mut m = sm();
        for t in (0..30_000).step_by(1000) {
            m.on_signal(&Signal::Menu { t });
        }
        // OCR running a few seconds behind the clock.
        assert!(!m.want_recording(37_000, 37_000));
    }
    #[test]
    fn scoreboard_keeps_two_close_deaths_it_counts() {
        // 2026-11-26: two deaths to the same player 7 s apart, no revive row
        // read, and the scoreboard counts both.
        let mut m = kyoto_match();
        m.scoreboards = vec![ScoreSnapshot { t_ms: 130_000, row: ScoreRow { deaths: Some(2), ..Default::default() }, rejected: false, final_screen: false }];
        let mut s = Session::new(0, "Al-Nugnudato");
        s.matches.push(m);
        s.recompute();
        let m = &s.matches[0];
        let st = |id| m.events.iter().find(|e| e.id == id).unwrap().status;
        assert_ne!(st(1), EventStatus::Duplicate);
        assert_ne!(st(2), EventStatus::Duplicate);
        // After the read the rules still apply.
        assert_eq!(st(3), EventStatus::Duplicate);
    }
    #[test]
    fn a_clean_feed_row_of_your_kill_with_no_elim_becomes_one() {
        // Quick Cash 2026-12-04 16:00, 5:35: "HotGerere > Nix" read cleanly
        // in the feed, but the pop-up/feed detector made no elim of it.
        let mut m = kyoto_match();
        let (blue, orange) = ([0, 133, 187], [240, 110, 0]);
        m.kills.push(KillRec { t_ms: 300_000, killer_raw: "Al-Nugnudato".into(), victim_raw: "JmacprKucdumic".into(), killer_rgb: Some(blue), victim_rgb: Some(orange), ..Default::default() });
        let mut s = Session::new(0, "Al-Nugnudato");
        s.matches.push(m);
        s.recompute();
        let at = |t: i64| s.matches[0].events.iter().filter(|e| e.kind == EventKind::Elim && e.t_ms == t && e.status != EventStatus::Duplicate).count();
        assert_eq!(at(300_000), 1);
        // Recomputing again doesn't add it twice.
        s.recompute();
        assert_eq!(s.matches[0].events.iter().filter(|e| e.kind == EventKind::Elim && e.t_ms == 300_000).count(), 1);
    }

    #[test]
    fn your_revive_rows_in_the_feed_are_revives_on_the_timeline() {
        // Quick Cash bots 2026-12-04 17:16: "HotGerere > Billy" (revive) at
        // 1:29 and two of Max, clean in the feed, none on the timeline.
        let mut s = Session::new(0, "Al-Nugnudato");
        s.matches.push(kyoto_match()); // you revive RmaaXiddj at 500 s
        s.recompute();
        let revives = |s: &Session| s.matches[0].events.iter().filter(|e| e.kind == EventKind::Revive && e.status != EventStatus::Duplicate).map(|e| (e.t_ms, e.detail.clone())).collect::<Vec<_>>();
        assert_eq!(revives(&s), vec![(500_000, Some("RmaaXiddj".to_string()))]);
        // Counted once, and not added again.
        assert_eq!(s.matches[0].stats.revives, 1);
        s.recompute();
        assert_eq!(revives(&s).len(), 1);
    }

    /// Quick Cash 2026-12-28 02:05: the board at 3:49 had 2 assists, one of them
    /// read, and the next came at 3:52, with a board after it that counts them all.
    /// The one missed belongs before 3:49, and the only elim that fits names it.
    #[test]
    fn an_assist_missed_before_a_board_goes_before_it() {
        let (blue, orange) = ([0, 133, 187], [240, 110, 0]);
        let tk = |t: i64, k: &str, v: &str| KillRec { t_ms: t, killer_raw: k.into(), victim_raw: v.into(), killer_rgb: Some(blue), victim_rgb: Some(orange), ..Default::default() };
        for (another, name) in [(false, Some("Taro")), (true, None)] {
            let mut m = kyoto_match();
            // Down from 1:50 to 2:02.
            m.kills.push(tk(115_000, "PalupFT", "Taro"));
            if another {
                m.kills.push(tk(118_000, "RmaaXiddj", "EgzolahuTixh"));
            }
            m.kills.push(tk(232_000, "RmaaXiddj", "Taro"));
            m.events.push(pop_up(60, 232_000, EventKind::Assist));
            m.scoreboards = [(229_000, 1), (400_000, 2)].map(|(t, a)| ScoreSnapshot { t_ms: t, row: ScoreRow { assists: Some(a), ..Default::default() }, rejected: false, final_screen: false }).to_vec();
            let mut s = Session::new(0, "Al-Nugnudato");
            s.matches.push(m);
            for _ in 0..2 {
                s.recompute();
                let m = &s.matches[0];
                let a = live_of(m, EventKind::Assist);
                assert_eq!(a.iter().map(|e| (e.source, e.t_ms)).collect::<Vec<_>>(), vec![(Source::Scoreboard, 122_000), (Source::Popup, 232_000)]);
                assert_eq!(a[0].detail.as_deref().map(str::to_lowercase), name.map(str::to_lowercase));
                assert!(m.stats.board_check.is_empty() && m.board_fills.is_empty(), "{:?} {:?}", m.stats.board_check, m.board_fills);
            }
        }
    }

    /// The death banner went a second before the picture with a teammate's kill
    /// and, over it, your revive (Quick Cash 2026-12-28 02:05, 1:41).
    #[test]
    fn a_kill_under_your_revives_row_came_while_you_were_down() {
        let mut m = kyoto_match();
        m.kills.push(KillRec { t_ms: 121_990, killer_raw: "PalupFT".into(), victim_raw: "Taro".into(), killer_rgb: Some([0, 133, 187]), victim_rgb: Some([240, 110, 0]), ..Default::default() });
        m.scoreboards.push(ScoreSnapshot { t_ms: 229_000, row: ScoreRow { assists: Some(1), ..Default::default() }, rejected: false, final_screen: false });
        let mut s = Session::new(0, "Al-Nugnudato");
        (s.banners, s.death_banners) = (1, vec![banner(109_000, 121_000)]);
        s.matches.push(m);
        s.recompute();
        assert_eq!(live_of(&s.matches[0], EventKind::Assist).iter().map(|e| (e.range_start_ms, e.t_ms)).collect::<Vec<_>>(), vec![(Some(109_000), 122_000)]);
    }

    /// Tournament 2026-12-28 21:30, Final Round 13:08: a teammate took themselves
    /// out, your defib brought them back, and the board counted it. Its one pop-up
    /// was read as two. With no room on the board it's none of yours, and a board
    /// before it says nothing.
    #[test]
    fn a_revive_after_a_self_elimination_counts_where_the_board_has_room() {
        for (board, pop_ups, found) in [(1, true, 1), (1, false, 1), (0, true, 0), (0, false, 0)] {
            let mut m = kyoto_match();
            m.kills.push(KillRec { t_ms: 497_000, victim_raw: "RmaaXiddj".into(), victim_rgb: Some([0, 133, 187]), ..Default::default() });
            if pop_ups {
                for (id, t, n) in [(60, 500_200, "RMAAXIDDJ"), (61, 503_200, "RMAAXIDOJ")] {
                    m.events.push(Event { detail: Some(n.into()), raw_detail: Some(n.into()), ..pop_up(id, t, EventKind::Revive) });
                    m.popup_heads.push(crate::lobby::PopupHead { t_ms: t, kind: EventKind::Revive, name_raw: n.into(), video: false, at: Default::default() });
                }
            }
            m.scoreboards = [(450_000, 0), (590_000, board)].map(|(t, r)| ScoreSnapshot { t_ms: t, row: ScoreRow { revives: Some(r), ..Default::default() }, rejected: false, final_screen: false }).to_vec();
            let mut s = Session::new(0, "Al-Nugnudato");
            s.matches.push(m);
            for _ in 0..2 {
                s.recompute();
                let m = &s.matches[0];
                assert_eq!((m.stats.revives, live_of(m, EventKind::Revive).len()), (found, found as usize), "{board} {pop_ups} {:?}", m.events);
                assert!(m.stats.board_check.is_empty(), "{:?}", m.stats.board_check);
            }
        }
    }

    /// A teammate who took themselves out and another one, both back up within
    /// seconds: only the first may not count. Both pop-ups were taken off, the second
    /// made again from its row, and one more of them stood in the report at each count.
    #[test]
    fn counting_again_changes_nothing_with_two_revives_close_together() {
        for (board, gap) in [(1, 4_000), (2, 4_000), (1, 9_000)] {
            let (mut m, blue) = (kyoto_match(), Some([0, 133, 187]));
            m.kills.push(KillRec { t_ms: 490_000, killer_raw: "Taro".into(), killer_rgb: Some([240, 110, 0]), victim_raw: "PalupFT".into(), victim_rgb: blue, ..Default::default() });
            m.kills.push(KillRec { t_ms: 497_000, victim_raw: "RmaaXiddj".into(), victim_rgb: blue, ..Default::default() });
            for (id, t, n) in [(60, 500_000, "RmaaXiddj"), (61, 500_000 + gap, "PalupFT")] {
                m.kills.push(KillRec { t_ms: t, killer_raw: "Al-Nugnudato".into(), killer_rgb: blue, victim_raw: n.into(), victim_rgb: blue, revive: true, ..Default::default() });
                let n = n.to_uppercase();
                m.events.push(Event { detail: Some(n.clone()), raw_detail: Some(n.clone()), ..pop_up(id, t + 200, EventKind::Revive) });
                m.popup_heads.push(crate::lobby::PopupHead { t_ms: t, kind: EventKind::Revive, name_raw: n, video: false, at: Default::default() });
            }
            m.scoreboards = [(450_000, 0), (590_000, board)].map(|(t, r)| ScoreSnapshot { t_ms: t, row: ScoreRow { revives: Some(r), ..Default::default() }, rejected: false, final_screen: false }).to_vec();
            let mut s = Session::new(0, "Al-Nugnudato");
            s.matches.push(m);
            s.recompute();
            assert_eq!(live_of(&s.matches[0], EventKind::Revive).iter().map(|e| e.id).collect::<Vec<_>>(), if board == 1 { vec![61] } else { vec![60, 61] }, "{board} {gap}: its own pop-up");
            let once = serde_json::to_value(&s).unwrap();
            for _ in 0..2 {
                s.recompute();
                assert_eq!(serde_json::to_value(&s).unwrap(), once, "{board} {gap}");
            }
        }
    }

    /// A report made before that rule: the revive it took off is looked at again.
    #[test]
    fn a_revive_taken_off_before_comes_back() {
        let mut m = kyoto_match();
        m.kills.push(KillRec { t_ms: 497_000, victim_raw: "RmaaXiddj".into(), victim_rgb: Some([0, 133, 187]), ..Default::default() });
        m.events.push(Event { detail: Some(crate::lobby::NO_CREDIT.into()), raw_detail: Some("RMAAXIDDJ".into()), status: EventStatus::Removed, ..pop_up(60, 500_200, EventKind::Revive) });
        m.scoreboards.push(ScoreSnapshot { t_ms: 590_000, row: ScoreRow { revives: Some(1), ..Default::default() }, rejected: false, final_screen: false });
        let mut s = Session::new(0, "Al-Nugnudato");
        s.matches.push(m);
        s.recompute();
        let r = live_of(&s.matches[0], EventKind::Revive);
        assert_eq!(r.iter().map(|e| (e.id, e.detail.as_deref().map(str::to_lowercase))).collect::<Vec<_>>(), vec![(60, Some("rmaaxiddj".into()))]);
    }

    #[test]
    fn assists_the_board_counted_with_no_pop_up_are_filled_in_only_while_down() {
        // Quick Cash bots 2026-12-04 17:16: the board went from 1 to 4
        // assists with one pop-up read. Billy's kill at 5:43 came while you
        // were down (no pop-up then): an assist over the time you were down,
        // from the board. Max's and Billy's kills at 5:53 and 5:54 shared one
        // stacked pop-up ("ASSIST +100", then "+200"): not a gap the board
        // may fill, so a note. (No death banners here: down from the death
        // to the revive.)
        let mut m = kyoto_match();
        let (blue, orange) = ([0, 133, 187], [240, 110, 0]);
        let tk = |t: i64, k: &str, v: &str| KillRec { t_ms: t, killer_raw: k.into(), victim_raw: v.into(), killer_rgb: Some(blue), victim_rgb: Some(orange), ..Default::default() };
        m.kills.push(KillRec { t_ms: 325_000, killer_raw: "Taro".into(), victim_raw: "Al-Nugnudato".into(), killer_rgb: Some(orange), victim_rgb: Some(blue), ..Default::default() });
        m.kills.push(tk(330_000, "PalupFT", "EgzolahuTixh"));
        m.kills.push(KillRec { t_ms: 340_000, killer_raw: "PalupFT".into(), victim_raw: "Al-Nugnudato".into(), killer_rgb: Some(blue), victim_rgb: Some(blue), revive: true, ..Default::default() });
        m.kills.push(tk(353_000, "RmaaXiddj", "Taro"));
        m.kills.push(tk(354_000, "PalupFT", "JmacprKucdumic"));
        // A teammate's kill with no pop-up, you up: no telling it was yours.
        m.kills.push(tk(380_000, "RmaaXiddj", "EgzolahuTixh"));
        m.events.push(Event { id: 60, t_ms: 352_500, kind: EventKind::Assist, detail: None, raw_detail: None, team: None, source: Source::Popup, confidence: 0.6, status: EventStatus::Unverified, range_start_ms: None, user_locked: false, user_who: None });
        let board = |t: i64, a: i64| ScoreSnapshot { t_ms: t, row: ScoreRow { assists: Some(a), ..Default::default() }, rejected: false, final_screen: false };
        m.scoreboards.push(board(300_000, 0));
        m.scoreboards.push(board(400_000, 3));
        let mut s = Session::new(0, "Al-Nugnudato");
        s.matches.push(m);
        s.recompute();
        let assists = |s: &Session| s.matches[0].events.iter().filter(|e| e.kind == EventKind::Assist && !matches!(e.status, EventStatus::Duplicate | EventStatus::Inferred | EventStatus::Removed)).map(|e| (e.range_start_ms, e.t_ms, e.source)).collect::<Vec<_>>();
        assert_eq!(assists(&s), vec![(Some(325_000), 340_000, Source::Scoreboard), (None, 352_500, Source::Popup)]);
        assert_eq!(s.matches[0].stats.assists, 2);
        assert_eq!(s.matches[0].stats.board_check, vec![BoardGap { stat: "assists".into(), diff: 1, from_ms: 300_000, to_ms: 400_000, before_recording: false }]);
        s.recompute();
        assert_eq!(assists(&s).len(), 2);
    }

    #[test]
    fn teammate_kills_with_no_assist_near_are_moments_to_look_for_one() {
        // Quick Cash 2026-12-04 16:00: ASSIST pop-ups ~1 s before Billy's
        // feed rows at 192, 663 and 692 s; the read a second caught only 692.
        let mut m = kyoto_match();
        let (blue, orange) = ([0, 133, 187], [240, 110, 0]);
        m.kills.push(KillRec { t_ms: 300_000, killer_raw: "PalupFT".into(), victim_raw: "Taro".into(), killer_rgb: Some(blue), victim_rgb: Some(orange), ..Default::default() });
        m.kills.push(KillRec { t_ms: 400_000, killer_raw: "RmaaXiddj".into(), victim_raw: "EgzolahuTixh".into(), killer_rgb: Some(blue), victim_rgb: Some(orange), ..Default::default() });
        // An enemy's kill of a teammate is no moment for an assist of yours.
        m.kills.push(KillRec { t_ms: 450_000, killer_raw: "Taro".into(), victim_raw: "PalupFT".into(), killer_rgb: Some(orange), victim_rgb: Some(blue), ..Default::default() });
        m.events.push(Event { id: 50, t_ms: 399_000, kind: EventKind::Assist, detail: None, raw_detail: None, team: None, source: Source::Popup, confidence: 0.6, status: EventStatus::Unverified, range_start_ms: None, user_locked: false, user_who: None });
        let mut s = Session::new(0, "Al-Nugnudato");
        s.matches.push(m);
        s.recompute();
        // Your own kills and revives aren't either; 400 s has its assist.
        assert_eq!(assist_moments(&s), vec![300_000]);
    }

    #[test]
    fn one_assist_covers_only_one_of_two_teammate_kills() {
        // Quick Cash 2026-12-04 17:16, 5:53: two teammate kills a second
        // apart want two assists; one pop-up assist, on Taro by its title,
        // leaves one to look for. (Unnamed, it could be either's: both.)
        let mut m = kyoto_match();
        let (blue, orange) = ([0, 133, 187], [240, 110, 0]);
        m.kills.push(KillRec { t_ms: 300_000, killer_raw: "PalupFT".into(), victim_raw: "Taro".into(), killer_rgb: Some(blue), victim_rgb: Some(orange), ..Default::default() });
        m.kills.push(KillRec { t_ms: 301_000, killer_raw: "RmaaXiddj".into(), victim_raw: "EgzolahuTixh".into(), killer_rgb: Some(blue), victim_rgb: Some(orange), ..Default::default() });
        m.events.push(Event { id: 50, t_ms: 299_500, kind: EventKind::Assist, detail: None, raw_detail: Some("TARO".into()), team: None, source: Source::Popup, confidence: 0.6, status: EventStatus::Unverified, range_start_ms: None, user_locked: false, user_who: None });
        let mut s = Session::new(0, "Al-Nugnudato");
        s.matches.push(m);
        s.recompute();
        assert_eq!(assist_moments(&s).len(), 1, "{:?}", assist_moments(&s));
    }

    #[test]
    fn a_board_short_of_kills_does_not_bring_back_a_proven_reread() {
        // Quick Cash 2026-12-04: one killfeed row of Rurbeuni read twice
        // (the second time as "eud"). The board counted one more kill than
        // was seen before it, and the re-read came back to fill the gap as a
        // second Rurbeuni. The row count proves it's one kill: the gap stays
        // a missed kill instead.
        let mut m = kyoto_match();
        m.scoreboards.push(ScoreSnapshot { t_ms: 250_000, row: ScoreRow { elims: Some(3), ..Default::default() }, rejected: false, final_screen: false });
        let mut s = Session::new(0, "Al-Nugnudato");
        s.matches.push(m);
        s.recompute();
        let m = &s.matches[0];
        let st = |id| m.events.iter().find(|e| e.id == id).unwrap().status;
        assert_ne!(st(5), EventStatus::Duplicate);
        assert_eq!((st(6), st(7)), (EventStatus::Duplicate, EventStatus::Duplicate));
    }

    #[test]
    fn instant_revive_and_the_same_elim_again_counts_twice() {
        // Enemy revives never show in your killfeed: a second elim of the same
        // player 4 s later with its own row is a real second elim.
        let mut m = kyoto_match();
        let (blue, orange) = ([0, 133, 187], [240, 110, 0]);
        m.kills.push(KillRec { t_ms: 239_400, killer_raw: "Al-Nugnudato".into(), victim_raw: "JmacprKucdumic".into(), killer_rgb: Some(blue), victim_rgb: Some(orange), second: true, ..Default::default() });
        let mut s = Session::new(0, "Al-Nugnudato");
        s.matches.push(m);
        s.recompute();
        let m = &s.matches[0];
        let st = |id| m.events.iter().find(|e| e.id == id).unwrap().status;
        assert_ne!(st(7), EventStatus::Duplicate);
        assert_eq!(st(6), EventStatus::Duplicate);
        assert_eq!(m.stats.elims, 2);
    }

    #[test]
    fn misread_result_followed_by_play_reopens_the_round() {
        let mut m = sm();
        hud(&mut m, 0, 400_000);
        m.on_signal(&Signal::MatchEnd { t: 401_000, kind: EndKind::Victory, text: "VICTORY P;.".into() });
        // Play goes on: an elim during the false "results", then the HUD.
        m.on_signal(&Signal::Elim { t: 404_500, victim: Some("HORUKI".into()), source: Source::Merged, confidence: 0.95 });
        hud(&mut m, 403_000, 700_000);
        m.on_signal(&Signal::MatchEnd { t: 701_000, kind: EndKind::Out, text: "DEFEATED".into() });
        let s = m.session.as_ref().unwrap();
        assert_eq!(s.matches.len(), 1);
        assert_eq!(s.matches[0].ended_ms, Some(701_000));
        assert_eq!(s.matches[0].end_kind, Some(EndKind::Out));
        assert_eq!(s.result, Some(EndKind::Out));
        assert_eq!(s.matches[0].events.len(), 1, "the elim set aside comes back");
    }

    /// Real case (Kyoto, 2026-11-29): the clock read 13:34 left 14 s into
    /// the recording, so it began about 4:15 into the match; the first board
    /// showed 7 elims where the recording saw 3.
    #[test]
    fn what_happened_before_the_recording_is_not_a_miss() {
        let snap = |t: i64, e: i64, d: i64| ScoreSnapshot { t_ms: t, row: ScoreRow { elims: Some(e), deaths: Some(d), assists: Some(0), revives: Some(0), ..Default::default() }, rejected: false, final_screen: false };
        let elim = |id, t| Event { id, t_ms: t, kind: EventKind::Elim, detail: Some("X".into()), raw_detail: None, team: None, source: Source::Popup, confidence: 0.9, status: EventStatus::Unverified, range_start_ms: None, user_locked: false, user_who: None };
        let mut s = Session::new(0, "Al-Nugnudato");
        s.mode = Some("Quick Cash".into());
        s.ended_ms = Some(455_000);
        s.clock_marks = vec![(14_000, 814), (30_000, 798)];
        s.matches.push(Match { index: 1, label: "Match 1".into(), started_ms: 0, ended_ms: Some(455_000), end_kind: Some(EndKind::Victory), end_text: None, events: vec![elim(1, 43_000), elim(2, 109_000), elim(3, 164_000)], scoreboards: vec![snap(177_000, 7, 0), snap(400_000, 9, 0)], stats: Stats::default(), kills: vec![], roster_reads: vec![], chat: vec![], own_wipes: vec![], popup_heads: vec![], lobby: Default::default(), map: None, board_fills: vec![], objectives: vec![], through_by: None, cash: Default::default(), plates: vec![], opening_clock: None, health: Default::default(), awards: vec![], steals: vec![] });
        assert_eq!(s.joined_late_ms(), Some(255_000));
        s.recompute();
        // No placeholders: notes, the first saying it was before the
        // recording.
        assert!(s.matches[0].events.iter().all(|e| e.status != EventStatus::Inferred));
        let check: Vec<(i64, i64, bool)> = s.matches[0].stats.board_check.iter().map(|g| (g.diff, g.to_ms, g.before_recording)).collect();
        assert_eq!(check, vec![(4, 177_000, true), (2, 400_000, false)]);
        assert_eq!(s.matches[0].stats.elims, 3);
        // A recording from the start is not late.
        s.clock_marks = vec![(6_000, 1_077)];
        assert_eq!(s.joined_late_ms(), None);
    }

    #[test]
    fn split_game_is_joined_back() {
        let snap = |t: i64, e: i64, d: i64| ScoreSnapshot { t_ms: t, row: ScoreRow { elims: Some(e), deaths: Some(d), assists: Some(0), revives: Some(0), ..Default::default() }, rejected: false, final_screen: false };
        let mk = |start: i64, end: i64, reads: Vec<ScoreSnapshot>, kind| {
            let mut s = Session::new(start, "Al-Nugnudato");
            s.mode = Some("Quick Cash".into());
            s.ended_ms = Some(end);
            s.result = Some(kind);
            s.matches.push(Match { index: 1, label: "Match 1".into(), started_ms: start, ended_ms: Some(end), end_kind: Some(kind), end_text: None, events: vec![], scoreboards: reads, stats: Stats::default(), kills: vec![], roster_reads: vec![], chat: vec![], own_wipes: vec![], popup_heads: vec![], lobby: Default::default(), map: Some("Fangwai City".into()), board_fills: vec![], objectives: vec![], through_by: None, cash: Default::default(), plates: vec![], opening_clock: None, health: Default::default(), awards: vec![], steals: vec![] });
            s
        };
        let mut first = mk(0, 424_000, vec![snap(429_000, 7, 5)], EndKind::Victory);
        first.matches[0].scoreboards[0].t_ms = 420_000;
        let rest = mk(514_000, 659_000, vec![snap(520_000, 8, 5)], EndKind::Out);
        assert!(is_continuation(&first, &rest));
        // A new game starts from zero.
        let fresh = mk(514_000, 1_100_000, vec![snap(540_000, 0, 1)], EndKind::Out);
        assert!(!is_continuation(&first, &fresh));
        // The first part's rounds were read already; the rest's weren't.
        first.rounds = 1;
        let mut rest = rest;
        rest.round_reading_off = true;
        merge_continuation(&mut first, &rest);
        first.recompute();
        assert_eq!(first.rounds, 0);
        assert!(first.round_reading_off);
        assert_eq!(first.matches.len(), 1);
        assert_eq!(first.ended_ms, Some(659_000));
        assert_eq!(first.result, Some(EndKind::Out));
        assert_eq!(first.matches[0].stats.elims, 8);
    }

    #[test]
    fn match_clock_ignores_misreads_and_follows_resets() {
        let mut c = ClockTrack::default();
        assert_eq!(c.observe(0, 648), None, "one reading proves nothing");
        assert_eq!(c.observe(1_000, 647), Some(false), "two agreeing readings: a clock to follow");
        assert_eq!(c.observe(2_000, 6), None, "a misread digit is set aside");
        assert_eq!(c.observe(3_000, 645), Some(true), "and the clock carries on");
        // A new round: the clock jumps back up, and is followed once it agrees.
        assert_eq!(c.observe(200_000, 1077), None);
        assert_eq!(c.observe(201_000, 1076), Some(false));
    }

    #[test]
    fn clock_still_ticking_reopens_the_round_at_once() {
        let mut m = sm();
        let mut t = 0;
        while t <= 400_000 {
            m.on_signal(&Signal::InMatch { t, clock: Some(1080 - (t / 1000) as u32) });
            t += 1000;
        }
        m.on_signal(&Signal::MatchEnd { t: 401_000, kind: EndKind::Victory, text: "VICTORY P;.".into() });
        m.on_signal(&Signal::InMatch { t: 403_500, clock: Some(677) });
        m.on_signal(&Signal::InMatch { t: 404_500, clock: Some(676) });
        let s = m.session.as_ref().unwrap();
        assert_eq!(s.matches[0].ended_ms, None, "the clock never stopped");
        assert!(!s.clock_marks.is_empty());
    }

    #[test]
    fn clock_decides_whether_two_reports_are_one_game() {
        let mut first = Session::new(0, "Al-Nugnudato");
        first.ended_ms = Some(424_000);
        first.result = Some(EndKind::Victory);
        first.matches.push(Match { index: 1, label: "Match 1".into(), started_ms: 0, ended_ms: Some(424_000), end_kind: Some(EndKind::Victory), end_text: None, events: vec![], scoreboards: vec![], stats: Stats::default(), kills: vec![], roster_reads: vec![], chat: vec![], own_wipes: vec![], popup_heads: vec![], lobby: Default::default(), map: None, board_fills: vec![], objectives: vec![], through_by: None, cash: Default::default(), plates: vec![], opening_clock: None, health: Default::default(), awards: vec![], steals: vec![] });
        first.clock_marks = vec![(0, 1072), (420_000, 652)];
        let mut rest = first.clone();
        rest.started_ms = 514_000;
        rest.ended_ms = Some(659_000);
        rest.clock_marks = vec![(515_000, 557), (650_000, 453)];
        assert!(is_continuation(&first, &rest), "one countdown carrying on");
        rest.clock_marks = vec![(515_000, 1078)];
        assert!(!is_continuation(&first, &rest), "the clock started again: a new game");
    }

    #[test]
    fn map_is_the_one_read_most() {
        let mut m = sm();
        hud(&mut m, 0, 60_000);
        m.on_signal(&Signal::Map { t: 5_000, name: "Sys Horizon".into() });
        for t in [70_000, 140_000, 210_000] {
            m.on_signal(&Signal::Map { t, name: "Fangwai City".into() });
        }
        hud(&mut m, 60_000, 300_000);
        let s = m.session.as_ref().unwrap();
        assert_eq!(s.matches[0].map.as_deref(), Some("Fangwai City"));
        assert_eq!(s.map.as_deref(), Some("Fangwai City"));
    }

    /// Galaxy ranked, 2026-12-02: the intro card read Galaxy Estates before
    /// the round began; one stray read later must not rename it.
    #[test]
    fn intro_card_map_holds_against_one_stray_read() {
        let mut m = sm();
        m.on_signal(&Signal::Map { t: 0, name: "Galaxy Estates".into() });
        hud(&mut m, 10_000, 300_000);
        m.on_signal(&Signal::Map { t: 200_000, name: "Otk Zone".into() });
        hud(&mut m, 300_000, 400_000);
        assert_eq!(m.session.as_ref().unwrap().map.as_deref(), Some("Galaxy Estates"));
    }

    #[test]
    fn cut_off_names_and_bracketed_tags_resolve_within_the_team() {
        use crate::lobby::{RosterRead, RosterRow};
        let row = |n: &str, rgb: Option<[u8; 3]>, own, tag: Option<&str>| RosterRow { name: n.into(), rgb, own, stats: ScoreRow::default(), build: None, tag: tag.map(String::from), rs: None, cells: false, drawn: None, y: None };
        let kill = |t, k: &str, kc, v: &str, vc| KillRec { t_ms: t, killer_raw: k.into(), victim_raw: v.into(), killer_rgb: Some(kc), victim_rgb: Some(vc), ..Default::default() };
        let (blue, orange) = ([0, 133, 187], [240, 110, 0]);
        let mut m = kyoto_match();
        m.roster_reads = vec![RosterRead { t_ms: 10_000, rows: vec![
            row("AL-NUGNUDATO", None, true, Some("FFOLK")), row("PALUPFT", Some(blue), false, Some("PWHOF")), row("RMAAXIDDJ", Some(blue), false, None),
            row("TARO", Some(orange), false, None), row("JMACPRKUCDUMIC", Some(orange), false, None), row("EGZOLAHUTIXH", Some(orange), false, None),
        ], teams: vec![] }];
        m.kills = vec![
            kill(300_000, "Taro", orange, "ato", blue),
            kill(320_000, "IPWHOFI", blue, "EgzolahuTixh", orange),
            kill(340_000, "Taro", orange, "nuuato", blue),
            // Kyoto, 2026-12-01: a junk read names nobody.
            kill(360_000, "Al-Nugnudato", blue, "t�-fEtt", orange),
        ];
        let mut s = Session::new(0, "Al-Nugnudato");
        s.matches.push(m);
        s.recompute();
        let k = &s.matches[0].kills;
        assert_eq!(k[0].victim.as_deref(), Some("Al-Nugnudato"));
        assert_eq!(k[1].killer.as_deref().map(str::to_uppercase).as_deref(), Some("PALUPFT"));
        assert_eq!(k[2].victim.as_deref(), Some("Al-Nugnudato"));
        assert_eq!(k[3].victim, None);
    }

    /// Las Vegas ranked, 2026-12-02: round 2's board was read just before its
    /// start was seen; it belongs to round 2, not to round 1 (whose teams
    /// came out at six). Round 1's own board after it ended stays.
    #[test]
    fn next_rounds_board_read_early_moves_to_it() {
        use crate::lobby::{RosterRead, RosterRow};
        let row = |n: &str, rgb: Option<[u8; 3]>, own| RosterRow { name: n.into(), rgb, own, stats: ScoreRow::default(), build: None, tag: None, rs: None, cells: false, drawn: None, y: None };
        let (blue, orange, pink) = ([0, 133, 187], [240, 110, 0], [208, 58, 150]);
        let board = |t, rest: &[(&str, [u8; 3])]| {
            let mut rows = vec![row("AL-NUGNUDATO", None, true), row("ZNAUCF", Some(blue), false), row("LUSNOT_ZLEBUN", Some(blue), false), row("ZLONPDOOPIA", Some(orange), false)];
            rows.extend(rest.iter().map(|(n, c)| row(n, Some(*c), false)));
            RosterRead { t_ms: t, rows, teams: vec![] }
        };
        let r1 = [("BNAJANCARUN", pink), ("USILAJOHA", pink), ("RAIN", pink)];
        let r2 = [("ENTRO", pink), ("LAHCFZIEKM53", pink), ("LOADDEGK", pink)];
        let mut s = Session::new(0, "Al-Nugnudato");
        s.mode = Some("Ranked".into());
        for (t0, end) in [(0, 690_000), (780_000, 1_400_000)] {
            let mut m = kyoto_match();
            m.started_ms = t0; m.ended_ms = Some(end); m.events.clear(); m.kills.clear();
            s.matches.push(m);
        }
        s.matches[0].roster_reads = vec![board(100_000, &r1), board(695_000, &r1), board(775_000, &r2)];
        s.matches[1].roster_reads = vec![board(900_000, &r2)];
        s.recompute();
        let names = |i: usize| s.matches[i].lobby.players.iter().map(|p| p.name.to_uppercase()).collect::<Vec<_>>();
        assert!(!names(0).iter().any(|n| n == "ENTRO" || n == "LOADDEGK"), "{:?}", names(0));
        assert!(names(0).iter().any(|n| n == "USILAJOHA"));
        assert_eq!(s.matches[0].roster_reads.len(), 2);
        assert!(s.matches[1].roster_reads.iter().any(|r| r.t_ms == 775_000));
    }

    /// Galaxy ranked, 2026-12-02: Ca-lu-taluz was read in mixed case only in
    /// the final (and once as "Ca-lu taluz"); the board read CA-LU-TALUZ in
    /// every round. Every round shows Ca-lu-taluz; a name only ever read in
    /// capitals shows in title case, one that reads as letters stays.
    #[test]
    fn casing_comes_from_the_whole_game() {
        use crate::lobby::{RosterRead, RosterRow};
        let row = |n: &str, rgb: Option<[u8; 3]>, own| RosterRow { name: n.into(), rgb, own, stats: ScoreRow::default(), build: None, tag: None, rs: None, cells: false, drawn: None, y: None };
        let kill = |t, k: &str, kc, v: &str, vc| KillRec { t_ms: t, killer_raw: k.into(), victim_raw: v.into(), killer_rgb: Some(kc), victim_rgb: Some(vc), ..Default::default() };
        let (blue, orange) = ([0, 133, 187], [240, 110, 0]);
        let board = |t| RosterRead { t_ms: t, rows: vec![
            row("AL-NUGNUDATO", None, true), row("CAULIPX", Some(blue), false), row("GREILX", Some(blue), false),
            row("CA-LU-TALUZ", Some(orange), false), row("HKOMROZOAH", Some(orange), false), row("DCML", Some(orange), false),
        ], teams: vec![] };
        let mut s = Session::new(0, "Al-Nugnudato");
        s.mode = Some("Ranked".into());
        for (i, kills) in [vec![], vec![kill(1_100_000, "Ca-lu taluz", orange, "Caulipx", blue)], vec![kill(2_100_000, "Ca-lu-taluz", orange, "GREILX", blue), kill(2_200_000, "Ca-lu-taluz", orange, "Al-Nugnudato", blue)]].into_iter().enumerate() {
            let mut m = kyoto_match();
            let t0 = i as i64 * 1_000_000;
            m.started_ms = t0; m.ended_ms = Some(t0 + 600_000); m.events.clear();
            m.roster_reads = vec![board(t0 + 10_000), board(t0 + 300_000)];
            m.kills = kills.into_iter().map(|mut k| { k.t_ms = t0 + 100_000; k }).collect();
            s.matches.push(m);
        }
        s.recompute();
        for m in &s.matches {
            let names: Vec<&str> = m.lobby.players.iter().map(|p| p.name.as_str()).collect();
            assert!(names.contains(&"Ca-lu-taluz"), "{} {names:?}", m.label);
            assert!(names.contains(&"Hkomrozoah") && names.contains(&"DCML") && names.contains(&"Al-Nugnudato"), "{names:?}");
        }
    }

    /// Nozomi and Las Vegas, 2026-12: one round settled on DolrcihOhYcuulz, the
    /// other on Dolrcih0hYcuulz, and each rebuild of the same report showed
    /// one or the other by chance. The board's spelling settles it; with no
    /// board read of either, the letter.
    #[test]
    fn a_spelling_tie_settles_the_same_way_every_time() {
        use crate::lobby::{LobbyPlayer, RosterRead, RosterRow};
        let row = |n: &str| RosterRow { name: n.into(), rgb: None, own: false, stats: ScoreRow::default(), build: None, tag: None, rs: None, cells: false, drawn: None, y: None };
        for (spellings, board, want) in [
            (["Dolrcih0hYcuulz", "DolrcihOhYcuulz"], vec!["DOLRCIHOHYCUULZ"], "DolrcihOhYcuulz"),
            (["R00siu", "Roosiu"], vec!["R00SIU", "R00SIU", "ROOSIU"], "R00siu"),
            (["ERnebvS0d", "ERnebvSod"], vec![], "ERnebvSod"),
        ] {
            for _ in 0..20 {
                let mut s = Session::new(0, "Al-Nugnudato");
                for n in spellings {
                    let mut m = kyoto_match();
                    m.events.clear();
                    m.kills.clear();
                    m.lobby.players = vec![LobbyPlayer { name: n.into(), aliases: spellings.map(String::from).to_vec(), ..Default::default() }];
                    m.roster_reads = vec![RosterRead { t_ms: 0, rows: board.iter().map(|b| row(b)).collect(), teams: vec![] }];
                    s.matches.push(m);
                }
                s.unify_players();
                assert!(s.matches.iter().all(|m| m.lobby.players[0].name == want), "{want}: {:?}", s.matches[0].lobby.players[0].name);
            }
        }
    }

    /// Kyoto 2026-12-23 21:32: the board of round 1 read DZSKODW, the feed of
    /// round 2 DZSkodx: one player. Someone of another team, of the same round,
    /// or whom the feed reads as the board does stays who he is.
    #[test]
    fn a_name_the_board_alone_misread_is_the_one_of_another_round() {
        use crate::lobby::LobbyPlayer;
        let row = |k: &str| KillRec { t_ms: 50_000, killer_raw: k.into(), victim_raw: "Someone".into(), killer: Some(k.into()), victim: Some("Someone".into()), ..Default::default() };
        let player = |n: &str, team: &str| LobbyPlayer { name: n.into(), aliases: vec![n.into()], team: Some(team.into()), ..Default::default() };
        let named = |first: Vec<LobbyPlayer>, feed: &[&str]| {
            let mut s = Session::new(0, "Al-Nugnudato");
            for (players, kills) in [(first, feed.iter().map(|k| row(k)).collect()), (vec![player("DZSkodx", "pink")], vec![row("DZSkodx")])] {
                let mut m = kyoto_match();
                m.events.clear();
                m.roster_reads.clear();
                m.lobby.players = players;
                m.kills = kills;
                s.matches.push(m);
            }
            s.unify_players();
            assert_eq!(s.matches[1].lobby.players[0].name, "DZSkodx");
            s.matches[0].lobby.players[0].name.clone()
        };
        assert_eq!(named(vec![player("DZSKODW", "pink")], &[]), "DZSkodx");
        assert_ne!(named(vec![player("DZSKODW", "orange")], &[]), "DZSkodx");
        assert_ne!(named(vec![player("DZSKODW", "pink"), player("DZSkodx", "pink")], &[]), "DZSkodx");
        assert_ne!(named(vec![player("DZSKODW", "pink")], &["DZSkodw"]), "DZSkodx");
    }

    /// RK1 (2026-12-05): two rounds without a board that tells the letters,
    /// one with it. He is one player, and called as the board draws him.
    #[test]
    fn a_name_as_drawn_in_one_round_is_so_in_all() {
        use crate::lobby::{LobbyPlayer, RosterRead, RosterRow};
        let row = |d: Option<&str>| RosterRow { name: "RKI".into(), rgb: None, own: false, stats: ScoreRow::default(), build: None, tag: None, rs: None, cells: true, drawn: d.map(String::from), y: None };
        for (pictures, want) in [(2, "RK1"), (1, "RKI"), (0, "RKI")] {
            let mut s = Session::new(0, "Al-Nugnudato");
            for (n, told) in [("RKI", 0), ("RKI", 0), ("RK1", pictures)] {
                let mut m = kyoto_match();
                m.events.clear();
                m.kills.clear();
                m.lobby.players = vec![LobbyPlayer { name: n.into(), aliases: vec!["RKI".into()], ..Default::default() }];
                m.roster_reads = vec![RosterRead { t_ms: 0, rows: (0..2).map(|i| row((i < told).then_some("RK1"))).collect(), teams: vec![] }];
                s.matches.push(m);
            }
            s.unify_players();
            assert!(s.matches.iter().all(|m| m.lobby.players[0].name == want), "{pictures}: {:?}", s.matches[0].lobby.players[0].name);
        }
    }

    /// Las Vegas ranked, 2026-11-30: older board reads cut POLH92's "T45"
    /// off as a tag ("COL"); the killfeed read Polh92, the board POLH92 once.
    #[test]
    fn a_name_cut_short_on_the_board_is_whole_again() {
        use crate::lobby::{RosterRead, RosterRow};
        let row = |n: &str, rgb: Option<[u8; 3]>, own| RosterRow { name: n.into(), rgb, own, stats: ScoreRow::default(), build: None, tag: None, rs: None, cells: false, drawn: None, y: None };
        let (blue, orange) = ([0, 133, 187], [240, 110, 0]);
        let board = |t, n: &str| RosterRead { t_ms: t, rows: vec![
            row("AL-NUGNUDATO", None, true), row(n, Some(blue), false), row("RMAAXIDDJ", Some(blue), false),
            row("TARO", Some(orange), false), row("JMACPRKUCDUMIC", Some(orange), false), row("EGZOLAHUTIXH", Some(orange), false),
        ], teams: vec![] };
        let mut m = kyoto_match();
        m.roster_reads = vec![board(10_000, "COL"), board(20_000, "COL"), board(30_000, "POLH92")];
        let kill = |t, k: &str, kc, v: &str, vc| KillRec { t_ms: t, killer_raw: k.into(), victim_raw: v.into(), killer_rgb: Some(kc), victim_rgb: Some(vc), ..Default::default() };
        m.kills = vec![kill(300_000, "Polh92", blue, "Taro", orange), kill(320_000, "Polh92", blue, "EgzolahuTixh", orange), kill(340_000, "Taro", orange, "Polh92", blue)];
        let mut s = Session::new(0, "Al-Nugnudato");
        s.matches.push(m);
        s.recompute();
        let names: Vec<&str> = s.matches[0].lobby.players.iter().map(|p| p.name.as_str()).collect();
        assert!(names.contains(&"Polh92"), "{names:?}");
    }

    const VBLUE: [u8; 3] = [0, 133, 187];
    const VORANGE: [u8; 3] = [240, 110, 0];

    /// A round of the Las Vegas 2026-12-04 tournament, as read: you and two
    /// teammates (blue), three HAHCQ players (orange), the pop-up header
    /// reads.
    fn vegas_round(events: Vec<Event>, kills: Vec<KillRec>, heads: &[(i64, EventKind, &str)]) -> Session {
        use crate::lobby::{PopupHead, RosterRead, RosterRow};
        let row = |n: &str, rgb: Option<[u8; 3]>, own| RosterRow { name: n.into(), rgb, own, stats: ScoreRow::default(), build: None, tag: None, rs: None, cells: false, drawn: None, y: None };
        let mut m = kyoto_match();
        m.events = events;
        m.kills = kills;
        m.roster_reads = vec![RosterRead { t_ms: 10_000, rows: vec![
            row("HOTGERERE", None, true), row("KUURAKZAZZUH", Some(VBLUE), false), row("DOLRCIHOHYCUULZ", Some(VBLUE), false),
            row("GBMBPISSS", Some(VORANGE), false), row("SIZKUMDUFZ", Some(VORANGE), false), row("BOLIDZPUIK", Some(VORANGE), false),
            row("SEKE", Some([208, 58, 150]), false), row("XORPPVLFFJ", Some([208, 58, 150]), false),
        ], teams: vec![] }];
        m.popup_heads = heads.iter().map(|(t, kind, n)| PopupHead { t_ms: *t, kind: *kind, name_raw: (*n).into(), video: false, at: Default::default() }).collect();
        let mut s = Session::new(0, "HotGerere");
        s.matches.push(m);
        s.recompute();
        s
    }
    fn pop_up(id: u32, t: i64, kind: EventKind) -> Event {
        Event { id, t_ms: t, kind, detail: None, raw_detail: None, team: None, source: Source::Popup, confidence: 0.7, status: EventStatus::Unverified, range_start_ms: None, user_locked: false, user_who: None }
    }
    fn named(s: &Session, id: u32) -> (Option<String>, Option<String>, EventStatus) {
        let e = s.matches[0].events.iter().find(|e| e.id == id).unwrap();
        // Lower case: the board alone gives no casing.
        (e.detail.as_ref().map(|d| d.to_lowercase()), e.team.clone(), e.status)
    }

    /// Las Vegas 2026-12-04, Match 2, 7:59 and 8:04: both kills' rows went
    /// unread on a bright wall; each pop-up's header named its victim
    /// ("ELIMINATED [HAHCQ] GBMBPISSS", then SIZKUMDUFZ half covered).
    #[test]
    fn pop_up_kills_with_no_row_take_their_headers_name() {
        let s = vegas_round(
            vec![pop_up(1, 479_000, EventKind::Elim), pop_up(2, 484_000, EventKind::Elim)],
            vec![],
            &[(480_000, EventKind::Elim, "GRMRNBBB"), (481_000, EventKind::Elim, "GBMBPISSS"), (482_000, EventKind::Elim, "GBMBPISSS"), (485_000, EventKind::Elim, "ZOS12KUMDUF2"), (486_000, EventKind::Elim, "SIZKUMDUFZ")],
        );
        assert_eq!(named(&s, 1).0.as_deref(), Some("gbmbpisss"));
        assert_eq!(named(&s, 1).1.as_deref(), Some("orange"));
        assert_eq!(named(&s, 2).0.as_deref(), Some("sizkumdufz"));
        assert_eq!(s.matches[0].stats.elims, 2);
    }

    /// Your elims, live ones only: (time, lower-case name, source).
    fn joined(s: &Session) -> Vec<(i64, String, Source)> {
        live_of(&s.matches[0], EventKind::Elim).iter().map(|e| (e.t_ms, e.detail.clone().unwrap_or_default().to_lowercase(), e.source)).collect()
    }

    /// Las Vegas 2026-12-04 21:43 R1 3:32: the pop-up read SIZKUMEF2 and the
    /// row SizKumDufz at the same moment: one kill, joined.
    #[test]
    fn a_misread_pop_up_joins_its_row() {
        let feed = |id: u32, t: i64, v: &str| Event { detail: Some(v.into()), source: Source::Killfeed, ..pop_up(id, t, EventKind::Elim) };
        let named_pop = |id: u32, t: i64, v: &str| Event { detail: Some(v.into()), ..pop_up(id, t, EventKind::Elim) };
        let s = vegas_round(vec![named_pop(1, 212_000, "SIZKUMEF2"), feed(2, 212_000, "SIZKUMDUFZ")], vec![row_of(212_000, "HotGerere", VBLUE, "SizKumDufz", VORANGE)], &[(212_000, EventKind::Elim, "SIZKUMEF2")]);
        assert_eq!(joined(&s), vec![(212_000, "sizkumdufz".into(), Source::Merged)]);
        // Worked out again: the same.
        let mut again = s.clone();
        again.recompute();
        assert_eq!(joined(&again), joined(&s));
    }

    /// Monaco 2026-12-04 17:16 R1 0:34 and 0:35: the second pop-up came
    /// while the first still showed and gave no event of its own, only its
    /// header. Each row joins the pop-up naming its player; a row whose
    /// pop-up was never read stays a kill-feed elim.
    #[test]
    fn close_kills_each_join_the_pop_up_naming_them() {
        let feed = |id: u32, t: i64, v: &str| Event { detail: Some(v.into()), source: Source::Killfeed, ..pop_up(id, t, EventKind::Elim) };
        let events = vec![feed(1, 100_000, "SIZKUMDUFZ"), feed(2, 101_000, "GBMBPISSS"), feed(3, 104_000, "BOLIDZPUIK")];
        let rows = vec![row_of(100_000, "HotGerere", VBLUE, "SizKumDufz", VORANGE), row_of(101_000, "HotGerere", VBLUE, "GbmBpisss", VORANGE), row_of(104_000, "HotGerere", VBLUE, "BolidZpuik", VORANGE)];
        let s = vegas_round(events, rows, &[(100_000, EventKind::Elim, "SIZKUMDUFZ"), (102_000, EventKind::Elim, "6BMBPISSS")]);
        let got: Vec<(String, Source)> = joined(&s).into_iter().map(|(_, n, f)| (n, f)).collect();
        assert_eq!(got, vec![("sizkumdufz".into(), Source::Merged), ("gbmbpisss".into(), Source::Merged), ("bolidzpuik".into(), Source::Killfeed)]);
    }

    /// Las Vegas 2026-12-05 13:50, round 1, 11:07: bmavjrills's pop-up and
    /// row, then "DOUBLE ELIMINATION" with the second row never read. Two
    /// kills: the nameless one isn't taken for the first row's pop-up.
    #[test]
    fn a_second_pop_up_is_not_the_first_rows() {
        let feed = Event { detail: Some("SIZKUMDUFZ".into()), source: Source::Killfeed, ..pop_up(2, 246_500, EventKind::Elim) };
        let first = Event { detail: Some("SIZKUMDUFQ".into()), ..pop_up(1, 246_500, EventKind::Elim) };
        let s = vegas_round(vec![first, feed, pop_up(3, 247_500, EventKind::Elim)], vec![row_of(246_500, "HotGerere", VBLUE, "SizKumDufz", VORANGE)], &[]);
        let got: Vec<(String, Source)> = joined(&s).into_iter().map(|(_, n, f)| (n, f)).collect();
        assert_eq!(got, vec![("sizkumdufz".into(), Source::Merged), ("".into(), Source::Popup)]);
    }

    /// TDM 2026-12-04 18:31, 0:37 and 0:43, 9:37-9:43, 4:58-4:59: one red
    /// row "HotGerere > XorppvLFFJ" read twice as it faded in and out, the
    /// second time sometimes spelt otherwise ("dima", "Dihk.fwdeci"). Nobody is eliminated
    /// by the same player twice within a row's life.
    #[test]
    fn one_kill_row_read_twice_is_one_kill() {
        let row = |t: i64, k: &str, v: &str| KillRec { t_ms: t, killer_raw: k.into(), victim_raw: v.into(), killer_rgb: Some(VBLUE), victim_rgb: Some([208, 58, 150]), second: true, ..Default::default() };
        let feed = |id: u32, t: i64, v: &str| Event { detail: Some(v.into()), raw_detail: Some(v.into()), source: Source::Killfeed, ..pop_up(id, t, EventKind::Elim) };
        let mut s = vegas_round(vec![feed(1, 100_000, "XorppvLFFJ"), feed(2, 106_000, "XORPPVLFFJ"), feed(3, 200_000, "Seke"), feed(4, 206_000, "SEKE"), feed(5, 300_000, "XorppvLFFJ")], vec![row(100_000, "HotGerere", "XorppvLFFJ"), row(106_000, "HotGerere", "XORPPVLFFJ"), row(200_000, "HotGerere", "Seke"), row(202_000, "Hotuer", "Seke"), row(206_000, "HotGerere", "SEKE"), row(300_000, "HotGerere", "XorppvLFFJ")], &[]);
        s.mode = Some("Team Deathmatch".into());
        s.recompute();
        assert_eq!(s.matches[0].stats.elims, 3);
    }

    /// Nozomi 2026-12-04 21:11, Match 2, 1:30: the revive row "HotGerere >
    /// DolrcihOhYcuulz" a second before the revive pop-up names who.
    #[test]
    fn a_revive_pop_up_takes_its_rows_teammate() {
        let s = vegas_round(vec![pop_up(1, 90_000, EventKind::Revive)], vec![row_of(89_000, "HotGerere", VBLUE, "DolrcihOhYcuulz", VBLUE)], &[]);
        assert_eq!(named(&s, 1).0.as_deref(), Some("dolrcihohycuulz"));
        assert_eq!(named(&s, 1).1.as_deref(), Some("blue"));
        assert_eq!(s.matches[0].stats.revives, 1);
        // No row read: "REVIVE [ATUFK] DOLRCIHOHYCUULZ" names him.
        let s = vegas_round(vec![pop_up(1, 90_000, EventKind::Revive)], vec![], &[(90_500, EventKind::Revive, "DOLRCIHOHYCUULZ")]);
        assert_eq!(named(&s, 1).0.as_deref(), Some("dolrcihohycuulz"));
    }

    /// Nozomi 2026-12-27 19:30, round 2, 2:11: the row ran into the one of the elim
    /// before it and named the enemy; the title read "REVIVE SCUEEDFECD".
    #[test]
    fn a_revive_never_has_an_enemys_name() {
        let row = || KillRec { icon: Some(crate::feedicon::FeedIcon::Revive), ..row_of(89_000, "HotGerere", VBLUE, "BolidZpuik", VORANGE) };
        let s = vegas_round(vec![pop_up(1, 90_000, EventKind::Revive)], vec![row()], &[(90_500, EventKind::Revive, "DOLRCIHOHYCUULZ")]);
        assert_eq!((named(&s, 1).0.as_deref(), named(&s, 1).1.as_deref()), (Some("dolrcihohycuulz"), Some("blue")));
        assert_eq!(s.matches[0].stats.revives, 1);
        // Nothing else says who: nobody, and it still counts.
        let s = vegas_round(vec![pop_up(1, 90_000, EventKind::Revive)], vec![row()], &[]);
        assert_eq!((named(&s, 1).0, s.matches[0].stats.revives), (None, 1));
    }

    /// Monaco 2026-12-04 16:00, Round 1, 5:04 and 5:11: the revive pop-up
    /// was read 7 s before its row (the row was first read late, under the
    /// TAB board). One revive, not two. A pop-up naming another teammate
    /// is another revive (2026-12-05 18:50 R1 1:25, the board counted both).
    #[test]
    fn a_revive_row_read_after_its_pop_up_is_that_revive() {
        let s = vegas_round(vec![pop_up(1, 90_000, EventKind::Revive)], vec![row_of(97_000, "HotGerere", VBLUE, "DolrcihOhYcuulz", VBLUE)], &[]);
        assert_eq!(s.matches[0].stats.revives, 1);
        let s = vegas_round(vec![pop_up(1, 90_000, EventKind::Revive)], vec![row_of(99_000, "HotGerere", VBLUE, "DolrcihOhYcuulz", VBLUE)], &[(90_500, EventKind::Revive, "KUURAKZAZZUH")]);
        assert_eq!(s.matches[0].stats.revives, 2);
    }

    /// Monaco 2026-12-30 20:39, Round 2, 14:03 and 14:11: the revive's row was taken for
    /// the elim's before it, which nobody could read, and got its time. One revive. A
    /// teammate who went down again in between was picked up twice.
    #[test]
    fn a_revive_row_timed_before_its_pop_up_is_that_revive() {
        let row = || row_of(90_000, "HotGerere", VBLUE, "DolrcihOhYcuulz", VBLUE);
        let head = [(97_500, EventKind::Revive, "DOLRCIHOHYCUULZ")];
        let s = vegas_round(vec![pop_up(1, 97_000, EventKind::Revive)], vec![row()], &head);
        assert_eq!(s.matches[0].stats.revives, 1);
        let s = vegas_round(vec![pop_up(1, 97_000, EventKind::Revive)], vec![row(), row_of(93_000, "BolidZpuik", VORANGE, "DolrcihOhYcuulz", VBLUE)], &head);
        assert_eq!(s.matches[0].stats.revives, 2);
        let s = vegas_round(vec![pop_up(1, 97_000, EventKind::Revive)], vec![row()], &[(97_500, EventKind::Revive, "KUURAKZAZZUH")]);
        assert_eq!(s.matches[0].stats.revives, 2);
    }

    /// TDM 2026-12-04 18:31, 11:54-11:59: Seke then XorppvLFFJ ("DOUBLE
    /// ELIMINATION"). Only Xorppv's row was read. Each pop-up keeps its own
    /// kill: the row goes to the nearer one, Seke's header names the other.
    #[test]
    fn queued_pop_ups_each_keep_their_own_kill() {
        let pink = [208, 58, 150];
        let s = vegas_round(
            vec![pop_up(1, 714_000, EventKind::Elim), pop_up(2, 718_000, EventKind::Elim)],
            vec![row_of(719_000, "HotGerere", VBLUE, "XorppvLFFJ", pink)],
            &[(714_500, EventKind::Elim, "SEKE"), (716_000, EventKind::Elim, "SEKE"), (718_500, EventKind::Elim, "XORPPVLFFJ")],
        );
        assert_eq!(named(&s, 1).0.as_deref(), Some("seke"));
        assert_eq!(named(&s, 2).0.as_deref(), Some("xorppvlffj"));
        assert_eq!(s.matches[0].stats.elims, 2);
    }

    /// Las Vegas 2026-12-04, Round 1, 6:33: the game showed only
    /// "ELIMINATION +250 / FLOW STATE / HEADSHOT", no name and no row. It
    /// stays a kill with no name, looked at closely once; the next kill's
    /// header (8:40 here) is not its name.
    #[test]
    fn a_kill_the_game_never_named_stays_a_kill_with_no_name() {
        let s = vegas_round(vec![pop_up(1, 393_000, EventKind::Elim), pop_up(2, 400_000, EventKind::Elim)], vec![], &[(400_500, EventKind::Elim, "BOLIDZPUIK")]);
        assert_eq!(named(&s, 1).0, None);
        assert_eq!(named(&s, 2).0.as_deref(), Some("bolidzpuik"));
        assert_eq!(s.matches[0].stats.elims, 2);
        assert_eq!(nameless_moments(&s), vec![393_000]);
    }

    /// What still has no name is looked at closely: kills, revives and
    /// deaths, not what the board filled in, nor what the user named.
    #[test]
    fn only_events_with_no_name_are_looked_at_closely() {
        let mut board = pop_up(3, 200_000, EventKind::Assist);
        board.source = Source::Scoreboard;
        let mut death = pop_up(4, 250_000, EventKind::Death);
        death.source = Source::DeathScreen;
        let s = vegas_round(vec![pop_up(1, 100_000, EventKind::Revive), pop_up(2, 150_000, EventKind::Elim), board, death], vec![row_of(150_500, "HotGerere", VBLUE, "BolidZpuik", VORANGE)], &[]);
        assert_eq!(nameless_moments(&s), vec![100_000, 250_000]);
    }

    /// Nozomi 2026-12-04 21:11, Match 2, 8:16: My_mohitb_zumc17 killed you,
    /// a purple player the board never listed (its purple team was full).
    /// His name is right; his team is the one the kill feed shows him in.
    #[test]
    fn a_named_killer_with_no_team_takes_the_team_he_was_seen_in() {
        use crate::lobby::{RosterRead, RosterRow};
        let purple = [125, 61, 209];
        let row = |n: &str, rgb: Option<[u8; 3]>, own| RosterRow { name: n.into(), rgb, own, stats: ScoreRow::default(), build: None, tag: None, rs: None, cells: false, drawn: None, y: None };
        let mut m = kyoto_match();
        let mut death = pop_up(1, 496_000, EventKind::Death);
        death.source = Source::DeathScreen;
        death.detail = Some("MY_MOHITB_ZUMC17".into());
        death.raw_detail = death.detail.clone();
        m.events = vec![death];
        m.kills = vec![row_of(496_000, "My_mohitb_zumc17", purple, "HotGerere", VBLUE)];
        m.roster_reads = vec![RosterRead { t_ms: 10_000, rows: vec![
            row("HOTGERERE", None, true), row("KUURAKZAZZUH", Some(VBLUE), false), row("DOLRCIHOHYCUULZ", Some(VBLUE), false),
            row("IIIIULI", Some(purple), false), row("KI-RAHKMIS", Some(purple), false), row("SENSENW6", Some(purple), false),
        ], teams: vec![] }];
        let mut s = Session::new(0, "HotGerere");
        s.matches.push(m);
        s.recompute();
        assert_eq!(named(&s, 1).0.as_deref(), Some("my_mohitb_zumc17"));
        assert_eq!(named(&s, 1).1.as_deref(), Some("purple"));
    }

    /// Skyway 2026-12-04 22:23, 2:43: your teammate GilgoZxussirz took you
    /// and KuurakZazzuh down: rows blue both sides with a kill's icon. Your
    /// death, by him, whether or not the death card was read; no revives and
    /// no eliminations. A row whose icon wasn't judged is a revive, as its
    /// colours say. A clan tag alone in a row names nobody.
    #[test]
    fn a_team_kill_is_a_death_by_its_icon() {
        use crate::feedicon::FeedIcon;
        let round = |icon: Option<FeedIcon>, card: bool| {
            let mut death = pop_up(1, 167_000, EventKind::Death);
            death.source = Source::DeathScreen;
            death.raw_detail = Some("GILGOZXUSSIRZ".into());
            let rows = ["HotGerere", "KuurakZazzuh"].map(|v| KillRec { icon, ..row_of(163_000, "GilgoZxussirz", VBLUE, v, VBLUE) });
            let mut s = vegas_round(if card { vec![death] } else { vec![] }, rows.to_vec(), &[]);
            s.matches[0].roster_reads[0].rows.push(crate::lobby::RosterRow { name: "GILGOZXUSSIRZ".into(), rgb: Some(VBLUE), own: false, stats: ScoreRow::default(), build: None, tag: Some("ATUFK".into()), rs: None, cells: false, drawn: None, y: None });
            s.matches[0].kills.push(row_of(200_000, "BolidZpuik", VORANGE, "ATUFK", VBLUE));
            s.recompute();
            s
        };
        for card in [true, false] {
            let s = round(Some(FeedIcon::Kill), card);
            let m = &s.matches[0];
            let deaths = live_of(m, EventKind::Death);
            assert_eq!(deaths.len(), 1, "{deaths:?}");
            assert_eq!((deaths[0].detail.as_deref().map(str::to_lowercase).as_deref(), deaths[0].team.as_deref()), (Some("gilgozxussirz"), Some("blue")));
            assert_eq!(m.kills.iter().filter(|k| k.team_kill()).count(), 2);
            let blue = m.lobby.teams.iter().find(|t| t.own).unwrap();
            assert_eq!((m.stats.deaths, m.stats.elims, m.stats.revives, blue.kills), (1, 0, 0, 0));
            let k = m.kills.iter().find(|k| k.t_ms == 200_000).unwrap();
            assert!(!k.victim.as_deref().is_some_and(|v| v.eq_ignore_ascii_case("ATUFK")), "{:?}", k.victim);
        }
        for icon in [Some(FeedIcon::Revive), None] {
            let s = round(icon, false);
            assert!(s.matches[0].kills.iter().filter(|k| k.t_ms == 163_000).all(|k| k.revive));
            assert_eq!(s.matches[0].stats.deaths, 0);
        }
    }

    /// Made up (no game has one yet): a defibrillator elimination shows the
    /// icon of a revive made with it. Between two teams it is an elim and a
    /// death; within one, or with a colour that isn't its team's, a revive as before.
    #[test]
    fn a_defib_line_between_two_teams_is_an_elimination() {
        use crate::feedicon::FeedIcon;
        let zap = |killer: &str, k: [u8; 3], victim: &str, v: [u8; 3], made: Option<&str>| {
            let row = KillRec { icon: Some(FeedIcon::Revive), made: made.map(String::from), ..row_of(163_000, killer, k, victim, v) };
            let mut s = vegas_round(vec![], vec![row], &[]);
            s.matches[0].roster_reads[0].rows.push(crate::lobby::RosterRow { name: "GILGOZXUSSIRZ".into(), rgb: Some(VBLUE), own: false, stats: ScoreRow::default(), build: None, tag: Some("ATUFK".into()), rs: None, cells: false, drawn: None, y: None });
            s.recompute();
            let m = &s.matches[0];
            let k = m.kills.iter().find(|k| k.t_ms == 163_000).unwrap();
            (k.revive, m.stats.elims, m.stats.deaths, m.stats.revives)
        };
        let defib = Some(crate::madewith::DEFIB);
        assert_eq!(zap("HotGerere", VBLUE, "BolidZpuik", VORANGE, defib), (false, 1, 0, 0));
        assert_eq!(zap("BolidZpuik", VORANGE, "HotGerere", VBLUE, defib), (false, 0, 1, 0));
        // A teammate: picked up.
        assert_eq!(zap("HotGerere", VBLUE, "GilgoZxussirz", VBLUE, defib), (true, 0, 0, 1));
        assert_eq!(zap("GilgoZxussirz", VBLUE, "HotGerere", VBLUE, defib), (true, 0, 0, 0));
        // Its colour spoilt by the fringes of a hit: your pop-up says who it was.
        let popped = |v: &str| {
            let row = KillRec { icon: Some(FeedIcon::Revive), made: defib.map(String::from), ..row_of(163_000, "HotGerere", VBLUE, "BolidZpuik", [206, 48, 20]) };
            let mut s = vegas_round(vec![Event { id: 1, t_ms: 163_000, kind: EventKind::Elim, detail: Some(v.into()), raw_detail: Some(v.into()), team: None, source: Source::Popup, confidence: 0.7, status: EventStatus::Confirmed, range_start_ms: None, user_locked: false, user_who: None }], vec![row], &[]);
            s.recompute();
            s.matches[0].kills.iter().find(|k| k.t_ms == 163_000).unwrap().revive
        };
        assert_eq!((popped("BOLIDZPUIK"), popped("POGODV")), (false, true));
        // One colour badly read (5 of 1,052 pictures of revives), or washed out.
        assert_eq!(zap("HotGerere", VBLUE, "GilgoZxussirz", VORANGE, defib), (true, 0, 0, 1));
        assert_eq!(zap("HotGerere", [99, 130, 77], "BolidZpuik", VORANGE, defib).0, true);
        // The plus of a revive by hand, or an icon not named.
        assert_eq!(zap("HotGerere", VBLUE, "BolidZpuik", VORANGE, None).0, true);
    }

    /// Taking a teammate down between two elims makes no moment bigger.
    #[test]
    fn a_team_kill_of_yours_is_no_part_of_a_moment() {
        use crate::feedicon::FeedIcon;
        let moments = |rows: &[(i64, &str, [u8; 3])]| {
            let kills = rows.iter().map(|&(t, v, rgb)| KillRec { icon: Some(FeedIcon::Kill), ..row_of(t, "HotGerere", VBLUE, v, rgb) }).collect();
            let mut s = vegas_round(vec![], kills, &[]);
            s.ended_ms = Some(600_000);
            let elims = s.matches[0].stats.elims;
            (elims, crate::moments::find(&s, &[(0, 600_000)]).into_iter().map(|m| m.facts.line()).collect::<Vec<_>>())
        };
        let (a, b, c) = ((200_000, "GBMBPISSS", VORANGE), (204_000, "SEKE", [208, 58, 150]), (208_000, "SIZKUMDUFZ", VORANGE));
        let d = (211_000, "BOLIDZPUIK", VORANGE);
        let mate = (202_000, "KuurakZazzuh", VBLUE);
        assert_eq!(moments(&[a, mate, b, c, d]), (4, vec!["4 elims in 11 seconds".to_string()]));
        assert_eq!(moments(&[a, mate, b, c]), (3, vec!["3 elims in 8 seconds".to_string()]));
    }

    /// The real reads, titles one after the other. One title, its name read
    /// badly once: Las Vegas 2026-12-05 12:55 R1 10:18, Monaco 2026-12-04
    /// 18:54 R1 10:21. Two titles, the second another width, whether its name
    /// is matched to a player or not: Quick Cash 2026-12-04 17:16 R1 5:53,
    /// Bernal 2026-12-05 19:09 R1 2:57, Las Vegas 2026-12-06 17:48 R1 9:00.
    /// Two of one width, POPPY and SIGRID (17:16 R1 9:20): told by the names.
    #[test]
    fn a_title_read_badly_once_is_no_second_event() {
        use crate::types::TitleAt;
        type Read = (&'static str, Option<f32>, f32, f32, Option<i64>);
        let games: Vec<(Vec<Read>, &[&str], Vec<Option<&str>>)> = vec![
            (vec![("NAHJ", None, 0.5059, 0.5378, None), ("NLINTX", Some(0.4639), 0.5056, 0.5372, Some(100)), ("NLINTX", Some(0.4639), 0.5056, 0.5368, Some(100))], &["NLINTX"], vec![Some("nlintx")]),
            (vec![("NOO_GRAW", Some(0.4469), 0.4889, 0.5545, Some(100)), ("ROO_ZROMPV", Some(0.4469), 0.4889, 0.5549, Some(100))], &["ROO_ZROMPV"], vec![Some("roo_zrompv")]),
            (vec![("NLINTX", Some(0.4639), 0.5056, 0.5372, Some(100)), ("NAHJ", None, 0.5059, 0.5378, None)], &["NLINTX"], vec![Some("nlintx")]),
            (vec![("SIGRID", Some(0.4632), 0.5049, 0.5375, Some(200)), ("GUNHILDA", Some(0.4545), 0.4965, 0.5458, Some(200))], &["SIGRID", "GUNHILDA"], vec![Some("sigrid"), Some("gunhilda")]),
            (vec![("SIGRID", Some(0.4632), 0.5049, 0.5375, Some(200)), ("GUNHILDA", Some(0.4545), 0.4965, 0.5458, Some(200))], &["SIGRID"], vec![Some("sigrid"), None]),
            (vec![("MGPTB", None, 0.5170, 0.5486, Some(100)), ("MGPTB", Some(0.4521), 0.5163, 0.5479, None), ("DAANVA", None, 0.5038, 0.5437, Some(200)), ("DAANVA", Some(0.4347), 0.5038, 0.5663, Some(200))], &["MGPTB"], vec![Some("mgptb"), None]),
            (vec![("NONNWLICIU", Some(0.4326), 0.5007, 0.5681, Some(100)), ("YNAUMCAUZAL", None, 0.4958, 0.5729, Some(200))], &["NONNWLICIU"], vec![Some("nonnwliciu"), None]),
            (vec![("POPPY", Some(0.4505), 0.5182, 0.5505, Some(250)), ("SIGRID", Some(0.4505), 0.5177, 0.5505, Some(500))], &["POPPY", "SIGRID"], vec![Some("poppy"), Some("sigrid")]),
            // The nearest two, 4.7 px apart (17:16 R1 0:34), the numbers unread.
            (vec![("POPPY", Some(0.4507), 0.5177, 0.5501, None), ("OXUC", Some(0.4483), 0.5219, 0.5529, None)], &["POPPY"], vec![Some("poppy"), None]),
            // Read in part, no edge near: the clan tag alone, then the name
            // (Fortune 2026-12-05 13:09 R1 8:15); a piece of the name, then
            // tag and name, then the title word too (Las Vegas 18:26 R1 0:13).
            (vec![("ROHNT", None, 0.4903, 0.5133, Some(100)), ("OZKIYBA", None, 0.5174, 0.5544, None)], &["OZKEBA"], vec![Some("ozkeba")]),
            (vec![("MM", None, 0.5122, 0.5542, Some(750)), ("MBTVCOKIMAYAM", None, 0.4851, 0.5831, Some(750)), ("TWRCOKIMAYAM", Some(0.4181), 0.5122, 0.5822, Some(750))], &["TWRCOKIMAYAM"], vec![Some("twrcokimayam")]),
            // As wide, the name nobody's: the total went up, so a new one.
            (vec![("POPPY", Some(0.4505), 0.5182, 0.5505, Some(250)), ("QXCVB", Some(0.4505), 0.5177, 0.5505, Some(500))], &["POPPY"], vec![Some("poppy"), None]),
        ];
        for (reads, players, want) in games {
            let mut events: Vec<Event> = Vec::new();
            for (n, r) in reads.iter().enumerate() {
                if !events.iter().any(|e| e.raw_detail.as_deref() == Some(r.0)) {
                    events.push(Event { raw_detail: Some(r.0.into()), ..pop_up(n as u32 + 1, 300_000 + n as i64 * 1_000, EventKind::Assist) });
                }
            }
            let heads: Vec<_> = reads.iter().enumerate().map(|(n, r)| (300_000 + n as i64 * 1_000, EventKind::Assist, r.0)).collect();
            let mut s = vegas_round(events, vec![], &heads);
            let m = &mut s.matches[0];
            for (h, &(_, word, name, end, total)) in m.popup_heads.iter_mut().zip(&reads) {
                h.at = TitleAt { word, name: Some(name), end: Some(end), total };
            }
            let enemy = m.roster_reads[0].rows.iter().find(|r| r.name == "SEKE").unwrap().clone();
            m.roster_reads[0].rows.extend(players.iter().map(|p| crate::lobby::RosterRow { name: p.to_string(), ..enemy.clone() }));
            for _ in 0..2 {
                s.recompute();
                let got: Vec<Option<String>> = live_of(&s.matches[0], EventKind::Assist).iter().map(|e| e.detail.as_ref().map(|d| d.to_lowercase())).collect();
                assert_eq!(got.iter().map(|x| x.as_deref()).collect::<Vec<_>>(), want, "{reads:?}");
            }
        }
    }

    /// Fortune 2026-12-05 13:09, R1 8:15-8:18, with no board read: the title
    /// "ASSIST [ROHNT] OZKEBA", its score line read first and then the tag
    /// alone, the close look the title from its start. One assist, and the
    /// tag alone is not Mpvnu, whose own tag the kill feed glued on once.
    #[test]
    fn a_score_line_and_its_title_read_after_are_one_assist() {
        use crate::types::TitleAt;
        let pink = [208, 58, 150];
        let named = |id, t, n: &str| Event { raw_detail: Some(n.into()), ..pop_up(id, t, EventKind::Assist) };
        let heads = [(300_000, EventKind::Assist, "N802KEBA"), (301_800, EventKind::Assist, "ROHNT"), (302_250, EventKind::Assist, "OZKEBA")];
        let rows = vec![row_of(200_000, "GBMBPISSS", VORANGE, "Mpvnu", pink), row_of(210_000, "Mpvnu", pink, "GBMBPISSS", VORANGE), row_of(220_000, "R0h\u{bb}pMpvnu", pink, "GBMBPISSS", VORANGE), row_of(299_700, "Ozkeba", pink, "GBMBPISSS", VORANGE), row_of(300_700, "DolrcihOhYcuulz", VBLUE, "Ozkeba", pink)];
        let mut s = vegas_round(vec![named(1, 300_000, "N802KEBA"), named(2, 300_700, "ROHNT")], rows, &heads);
        let at = [TitleAt { word: Some(0.4462), name: Some(0.4871), end: Some(0.5545), total: None }, TitleAt { word: None, name: Some(0.49), end: Some(0.5129), total: Some(100) }, TitleAt { word: Some(0.4465), name: Some(0.5174), end: Some(0.5545), total: None }];
        for (h, at) in s.matches[0].popup_heads.iter_mut().zip(at) {
            h.at = at;
        }
        for _ in 0..2 {
            s.recompute();
            let got: Vec<(i64, Option<String>)> = live_of(&s.matches[0], EventKind::Assist).iter().map(|e| (e.t_ms, e.detail.clone())).collect();
            assert_eq!(got, vec![(300_000, Some("Ozkeba".to_string()))]);
        }
    }

    /// The same with the boards read: they show the tag on Mpvnu as well as on
    /// Ozkeba, so it isn't Ozkeba's alone. He was taken for Mpvnu, and the
    /// close look's OZKEBA counted as a second assist.
    #[test]
    fn a_tag_two_clubmates_wear_names_neither() {
        use crate::types::TitleAt;
        let rows = vec![row_of(290_000, "DolrcihOhYcuulz", VBLUE, "R0h\u{bb}pMpvnu", VORANGE), row_of(300_000, "KuurakZazzuh", VBLUE, "Ozkeba", VORANGE)];
        let mut s = vegas_round(vec![Event { raw_detail: Some("ROHNT".into()), ..pop_up(1, 300_000, EventKind::Assist) }], rows, &[]);
        let r = &mut s.matches[0].roster_reads[0].rows;
        let enemy = r.iter().find(|r| r.name == "GBMBPISSS").unwrap().clone();
        r.extend(["OZKEBA", "MPVNU"].map(|n| crate::lobby::RosterRow { name: n.into(), tag: Some("ROHNT".into()), ..enemy.clone() }));
        s.recompute();
        let live = |s: &Session| live_of(&s.matches[0], EventKind::Assist).iter().map(|e| e.detail.as_deref().map(str::to_lowercase)).collect::<Vec<_>>();
        assert_eq!(live(&s), vec![None]);
        let head = |t: i64, n: &str, word: Option<f32>, name: f32, end: f32, total: Option<i64>| crate::lobby::PopupHead { t_ms: t, kind: EventKind::Assist, name_raw: n.into(), video: word.is_some(), at: TitleAt { word, name: Some(name), end: Some(end), total } };
        s.matches[0].popup_heads = vec![head(299_250, "N802KEBA", Some(0.4462), 0.4871, 0.5545, None), head(301_020, "ROHNT", None, 0.49, 0.5129, Some(100)), head(301_500, "OZKEBA", Some(0.4465), 0.5174, 0.5545, None)];
        apply_round_signals(&mut s, &[Signal::Assist { t: 299_250, name: Some("N802KEBA".into()) }]);
        assert_eq!(live(&s), vec![Some("ozkeba".to_string())]);
    }

    /// Galaxy 2026-12-22 20:31, 14:16 (the real reads): the close look told
    /// the assist by its score line and read its title's name two seconds
    /// later; the read a second had the title at once, as "TOWN", a marker
    /// over it. One title in one place, one assist, from when it was first
    /// seen. Another title's, elsewhere, is another assist.
    #[test]
    fn an_event_titled_later_goes_by_its_title() {
        use crate::types::TitleAt;
        let count = |word: f32| {
            let look = |id: u32, t: i64, raw: &str| Event { raw_detail: Some(raw.into()), ..pop_up(id, t, EventKind::Assist) };
            let heads = [(317_320, EventKind::Assist, "TOWN"), (318_327, EventKind::Assist, "TOUN"), (319_233, EventKind::Assist, "IOM2USP2")];
            let mut s = vegas_round(vec![look(1, 316_983, "IOM2USP2"), look(2, 317_320, "TOWN")], vec![], &heads);
            let at = [(None, 0.5090278, 0.56006944), (Some(0.44155115), 0.5090278, 0.56006944), (Some(word), word + 0.0672, word + 0.1186)];
            for (h, (word, name, end)) in s.matches[0].popup_heads.iter_mut().zip(at) {
                h.at = TitleAt { word, name: Some(name), end: Some(end), total: Some(100) };
            }
            s.recompute();
            live_of(&s.matches[0], EventKind::Assist).iter().map(|e| e.t_ms).collect::<Vec<_>>()
        };
        assert_eq!(count(0.44165033), vec![316_983]);
        assert_eq!(count(0.4589), vec![316_983, 317_320]);
    }

    /// Seoul 2026-12-04 20:32, R2 1:23-1:26: one revive, its title read
    /// GOYCIHOHYCJJ1Z, then without the name, then DOLRC.
    #[test]
    fn a_title_whose_name_was_unread_in_between_is_one() {
        use crate::types::TitleAt;
        let heads = [(83_500, EventKind::Revive, "GOYCIHOHYCJJ1Z"), (85_500, EventKind::Revive, "DOLRC")];
        let mut s = vegas_round(vec![pop_up(1, 83_500, EventKind::Revive), pop_up(2, 85_500, EventKind::Revive)], vec![], &heads);
        let at = [TitleAt { word: Some(0.41736), name: Some(0.48368), end: Some(0.58368), total: None }, TitleAt { word: Some(0.4184), name: Some(0.48785), end: Some(0.5191), total: Some(200) }];
        for (h, at) in s.matches[0].popup_heads.iter_mut().zip(at) {
            h.at = at;
        }
        s.recompute();
        assert_eq!(live_of(&s.matches[0], EventKind::Revive).len(), 1);
    }

    /// An assist goes with your teammate's kill of the enemy its title names,
    /// not the nearest one, and an unclear title is read by it. With no title
    /// read and two such kills, it can't be told whose it was: no name. A
    /// kill with no pop-up is no assist.
    #[test]
    fn an_assist_goes_with_the_kill_its_title_names() {
        let rows = || vec![row_of(300_500, "KuurakZazzuh", VBLUE, "BolidZpuik", VORANGE), row_of(302_000, "DolrcihOhYcuulz", VBLUE, "SizKumDufz", VORANGE)];
        let titled = |n: Option<&str>| Event { raw_detail: n.map(Into::into), ..pop_up(1, 300_000, EventKind::Assist) };
        for (read, want, sure) in [(Some("SIZKUMDUFZ"), Some("sizkumdufz"), true), (Some("512KUMDFZ"), Some("sizkumdufz"), true), (Some("GBMBPISSS"), Some("gbmbpisss"), false), (None, None, false)] {
            let s = vegas_round(vec![titled(read)], rows(), &[]);
            assert_eq!(named(&s, 1).0.as_deref(), want, "{read:?}");
            assert_eq!(s.matches[0].events.iter().find(|e| e.id == 1).unwrap().confidence > 0.8, sure, "{read:?}");
            assert_eq!(s.matches[0].events.iter().filter(|e| e.kind == EventKind::Assist).count(), 1);
        }
    }

    /// What the second look read is thrown away unless it fits exactly one of
    /// those enemies: "NNUZNKL" (RRZNIBRV11, Skyway 2026-12-05 17:29, R2 4:41)
    /// fits none, "DWRUCILH" both of two others. With one enemy there, or a name read,
    /// it is never asked.
    #[test]
    fn a_second_look_that_does_not_tell_changes_nothing() {
        let same = |s: &Session| serde_json::to_string(s).unwrap();
        for (enemies, letters) in [(&[("RRZNIBRV11", 299_900), ("Nptudom39", 300_900)][..], "NNUZNKL"), (&[("DwrucoF", 299_900), ("GeruCilh", 300_900)][..], "DWRUCILH")] {
            let mut s = assist_among(enemies);
            let before = same(&s);
            assert_eq!(crate::lobby::open_assists(&s.matches[0]).len(), 1, "{letters}");
            assert_eq!(crate::lobby::choose_assist(&mut s.matches[0], 300_000, &[letters.to_string()]), None, "{letters}");
            assert_eq!(same(&s), before);
        }
        let s = assist_among(&[("RRZNIBRV11", 299_900)]);
        assert_eq!(named(&s, 1).0.as_deref(), Some("rrznibrv11"));
        assert!(crate::lobby::open_assists(&s.matches[0]).is_empty());
    }

    /// Your assist at 5:00 with no name read, and the enemies a teammate
    /// killed about then.
    fn assist_among(enemies: &[(&str, i64)]) -> Session {
        let rows = enemies.iter().map(|&(n, t)| row_of(t, "KuurakZazzuh", VBLUE, n, VORANGE)).collect();
        let mut s = vegas_round(vec![pop_up(1, 300_000, EventKind::Assist)], rows, &[]);
        let r = &mut s.matches[0].roster_reads[0].rows;
        let enemy = r.iter().find(|r| r.name == "GBMBPISSS").unwrap().clone();
        r.extend(enemies.iter().map(|(n, _)| crate::lobby::RosterRow { name: n.to_string(), ..enemy.clone() }));
        s.recompute();
        s
    }

    /// An ASSIST pop-up pairs with your teammate's kill row it was for.
    #[test]
    fn an_assist_pop_up_takes_its_teammates_kill() {
        let s = vegas_round(vec![pop_up(1, 300_000, EventKind::Assist)], vec![row_of(301_500, "KuurakZazzuh", VBLUE, "BolidZpuik", VORANGE)], &[]);
        assert_eq!(named(&s, 1).0.as_deref(), Some("bolidzpuik"));
        assert_eq!(named(&s, 1).1.as_deref(), Some("orange"));
    }

    /// Your nameless ELIMINATION pop-up at 7:30, with these rows (time,
    /// killer, its colour, victim, its colour): whom it names.
    fn nameless_elim_with(rows: &[(i64, &str, Option<[u8; 3]>, &str, [u8; 3])]) -> Option<String> {
        let mut m = kyoto_match();
        m.events.push(Event { id: 60, t_ms: 450_000, kind: EventKind::Elim, detail: None, raw_detail: None, team: None, source: Source::Popup, confidence: 0.7, status: EventStatus::Unverified, range_start_ms: None, user_locked: false, user_who: None });
        m.kills.extend(rows.iter().map(|&(t_ms, k, kc, v, vc)| KillRec { t_ms, killer_raw: k.into(), victim_raw: v.into(), killer_rgb: kc, victim_rgb: Some(vc), ..Default::default() }));
        let mut s = Session::new(0, "Al-Nugnudato");
        s.matches.push(m);
        s.recompute();
        s.matches[0].events.iter().find(|e| e.id == 60).unwrap().detail.clone()
    }

    /// Skyway ranked, 2026-12-01: your nameless popup at 1:08, then a row
    /// with no killer read ("-> Scobn.zoj.mitg") two seconds later.
    #[test]
    fn nameless_elim_popup_takes_the_one_killerless_row_of_its_moment() {
        let (blue, orange) = ([0, 133, 187], [240, 110, 0]);
        assert_eq!(nameless_elim_with(&[(452_300, "", None, "Taro", orange)]).as_deref(), Some("Taro"));
        assert_eq!(nameless_elim_with(&[(450_400, "#%&", Some(blue), "Taro", orange)]).as_deref(), Some("Taro"), "your team's colour");
        assert_eq!(nameless_elim_with(&[(450_400, "#%&", Some([220, 20, 60]), "Taro", orange)]), None, "another team's colour");
        assert_eq!(nameless_elim_with(&[(450_400, "#%&", None, "RmaaXiddj", blue)]), None, "your teammate went down");
        // A teammate's kill of the same moment is his, and names nobody else's.
        assert_eq!(nameless_elim_with(&[(450_400, "RmaaXiddj", Some(blue), "Taro", orange)]), None);
    }

    /// Ki-rahkMis, Nozomi 2026-12-04 21:11, Match 2, 2:10: a self-elimination
    /// is nobody's kill, and no second row beside the one that can be yours.
    #[test]
    fn nameless_elim_popup_never_takes_a_self_elimination() {
        let orange = Some([240, 110, 0]);
        let named = |unread_too: bool, second: bool| {
            let mut m = kyoto_match();
            m.events.push(Event { id: 60, t_ms: 450_000, kind: EventKind::Elim, detail: None, raw_detail: None, team: None, source: Source::Popup, confidence: 0.7, status: EventStatus::Unverified, range_start_ms: None, user_locked: false, user_who: None });
            m.kills.push(KillRec { t_ms: 450_400, victim_raw: "Taro".into(), victim_rgb: orange, second, ..Default::default() });
            if unread_too {
                m.kills.push(KillRec { t_ms: 451_000, killer_raw: "?".into(), victim_raw: "JmacprKucdumic".into(), victim_rgb: orange, second, ..Default::default() });
            }
            let mut s = Session::new(0, "Al-Nugnudato");
            s.matches.push(m);
            s.recompute();
            assert!(s.matches[0].kills.iter().any(|k| k.t_ms == 450_400 && k.self_kill));
            s.matches[0].events.iter().find(|e| e.id == 60).unwrap().detail.clone()
        };
        assert_eq!(named(false, true), None);
        assert_eq!(named(true, true).as_deref(), Some("JmacprKucdumic"));
        // An older report can't tell the two apart.
        assert_eq!(named(false, false).as_deref(), Some("Taro"));
        assert_eq!(named(true, false), None);
    }

    #[test]
    fn nameless_elim_popup_with_two_killerless_rows_names_nobody() {
        let orange = [240, 110, 0];
        assert_eq!(nameless_elim_with(&[(450_400, "", None, "Taro", orange), (451_000, "", None, "JmacprKucdumic", orange)]), None);
        // One up to 4 s later counts as well.
        assert_eq!(nameless_elim_with(&[(450_400, "", None, "Taro", orange), (453_000, "#%&", None, "JmacprKucdumic", orange)]), None);
    }

    fn board(t: i64, rows: &[(&str, Option<[u8; 3]>, bool, i64, i64)]) -> crate::lobby::RosterRead {
        use crate::lobby::{RosterRead, RosterRow};
        RosterRead {
            t_ms: t,
            rows: rows
                .iter()
                .map(|(n, rgb, own, e, d)| RosterRow { name: (*n).into(), rgb: *rgb, own: *own, stats: ScoreRow { elims: Some(*e), deaths: Some(*d), revives: Some(0), ..Default::default() }, build: None, tag: None, rs: None, cells: false, drawn: None, y: None })
                .collect(),
            teams: vec![],
        }
    }

    #[test]
    fn the_board_counts_drop_a_reread_but_never_name_a_player() {
        let (blue, orange) = (Some([0, 133, 187]), Some([240, 110, 0]));
        let kill = |t, k: &str, kc: Option<[u8; 3]>, v: &str, vc: Option<[u8; 3]>| KillRec { t_ms: t, killer_raw: k.into(), victim_raw: v.into(), killer_rgb: kc, victim_rgb: vc, ..Default::default() };
        let mut m = kyoto_match();
        m.events.clear();
        m.roster_reads = vec![
            board(10_000, &[("AL-NUGNUDATO", None, true, 0, 0), ("PALUPFT", blue, false, 0, 0), ("RMAAXIDDJ", blue, false, 0, 0), ("TARO", orange, false, 0, 0), ("JMACPRKUCDUMIC", orange, false, 0, 0), ("EGZOLAHUTIXH", orange, false, 0, 0)]),
            // By 200 s: you killed Taro once; EgzolahuTixh got one kill, on
            // RmaaXiddj (whose name read fine; the killer's didn't).
            board(200_000, &[("AL-NUGNUDATO", None, true, 1, 0), ("PALUPFT", blue, false, 0, 0), ("RMAAXIDDJ", blue, false, 0, 1), ("TARO", orange, false, 0, 1), ("JMACPRKUCDUMIC", orange, false, 0, 0), ("EGZOLAHUTIXH", orange, false, 1, 0)]),
        ];
        m.kills = vec![
            kill(100_000, "Al-Nugnudato", blue, "Taro", orange),
            // The same row read again with your name garbled: a re-read.
            kill(107_000, "Gcadet.or", blue, "Taro", orange),
            // A killer nobody can read. Only EgzolahuTixh's count rose, but no
            // picture shows the name: it stays unknown.
            kill(150_000, "#%&", None, "RmaaXiddj", blue),
        ];
        let mut s = Session::new(0, "Al-Nugnudato");
        s.matches.push(m);
        s.recompute();
        let k = &s.matches[0].kills;
        assert!(!k[0].duplicate);
        assert!(k[1].duplicate, "{:?}", k[1]);
        assert_eq!((k[2].duplicate, k[2].killer.as_deref()), (false, None), "{:?}", k[2]);
    }

    #[test]
    fn two_rows_the_board_counts_twice_both_stay() {
        // An instant revive: Taro eliminated twice within seconds, once by you
        // and once by a teammate whose name didn't read; the board has Taro
        // dying twice, so the second row is real.
        let (blue, orange) = (Some([0, 133, 187]), Some([240, 110, 0]));
        let kill = |t, k: &str, kc: Option<[u8; 3]>, v: &str, vc: Option<[u8; 3]>| KillRec { t_ms: t, killer_raw: k.into(), victim_raw: v.into(), killer_rgb: kc, victim_rgb: vc, ..Default::default() };
        let mut m = kyoto_match();
        m.events.clear();
        m.roster_reads = vec![
            board(10_000, &[("AL-NUGNUDATO", None, true, 0, 0), ("PALUPFT", blue, false, 0, 0), ("RMAAXIDDJ", blue, false, 0, 0), ("TARO", orange, false, 0, 0), ("JMACPRKUCDUMIC", orange, false, 0, 0), ("EGZOLAHUTIXH", orange, false, 0, 0)]),
            board(200_000, &[("AL-NUGNUDATO", None, true, 1, 0), ("PALUPFT", blue, false, 1, 0), ("RMAAXIDDJ", blue, false, 0, 0), ("TARO", orange, false, 0, 2), ("JMACPRKUCDUMIC", orange, false, 0, 0), ("EGZOLAHUTIXH", orange, false, 0, 0)]),
        ];
        m.kills = vec![kill(100_000, "Al-Nugnudato", blue, "Taro", orange), kill(104_000, "#%&", blue, "Taro", orange)];
        let mut s = Session::new(0, "Al-Nugnudato");
        s.matches.push(m);
        s.recompute();
        let k = &s.matches[0].kills;
        assert!(!k[1].duplicate, "{:?}", k[1]);
        assert_eq!(k[1].killer, None, "a count names nobody: {:?}", k[1]);
    }

    #[test]
    fn a_players_name_beside_the_board_is_not_a_team() {
        // Nozomi ranked: "Zenzol" read as a team label turned "ZenZol +
        // Al-Nugnudato" (a revive) into a team-wipe announcement.
        use crate::lobby::RosterTeam;
        let blue = Some([0, 133, 187]);
        let mut m = kyoto_match();
        m.roster_reads[0].teams = vec![
            RosterTeam { name: Some("Palupftyoy".into()), rgb: blue, cash: None },
            RosterTeam { name: Some("The Boundless".into()), rgb: blue, cash: Some(4000) },
        ];
        m.kills.push(KillRec { t_ms: 480_000, killer_raw: "PalupFT".into(), victim_raw: "Al-Nugnudato".into(), killer_rgb: blue, victim_rgb: blue, ..Default::default() });
        let mut s = Session::new(0, "Al-Nugnudato");
        s.matches.push(m);
        s.recompute();
        let k = s.matches[0].kills.iter().find(|k| k.t_ms == 480_000).unwrap();
        assert!(!k.team_wipe, "{k:?}");
        assert!(k.revive);
    }

    #[test]
    fn a_moment_of_nothing_is_not_a_game() {
        let mut s = Session::new(0, "Al-Nugnudato");
        s.ended_ms = Some(16_900);
        s.matches.push(Match { index: 1, label: "Match 1".into(), started_ms: 0, ended_ms: Some(16_900), end_kind: None, end_text: None, events: vec![], scoreboards: vec![], stats: Stats::default(), kills: vec![], roster_reads: vec![], chat: vec![], own_wipes: vec![], popup_heads: vec![], lobby: Default::default(), map: None, board_fills: vec![], objectives: vec![], through_by: None, cash: Default::default(), plates: vec![], opening_clock: None, health: Default::default(), awards: vec![], steals: vec![] });
        assert!(is_empty_game(&s));
        s.matches[0].kills.push(KillRec::default());
        assert!(!is_empty_game(&s));
    }

    /// 2026-12-22 20:08: the Contracts menu, "Eliminate 2 opponents using
    /// Quick Melee" where elim pop-ups stand.
    #[test]
    fn a_contract_in_the_menu_starts_no_game() {
        let contract = |t| Signal::Elim { t, victim: Some("OKKOMUMHZAZIMBQAITCRULUU".into()), source: Source::Popup, confidence: 0.7 };
        let mut m = sm();
        assert!(m.on_signal(&contract(1_000)).is_empty());
        assert!(m.session.is_none());
        // The clock alone is a match (a health bar that isn't seen, a game
        // joined late); what is read after it is then in a game.
        m.on_signal(&Signal::InMatch { t: 400_000, clock: Some(120) });
        m.on_signal(&elim(410_000));
        assert_eq!(m.session.as_ref().unwrap().matches[0].events.len(), 1);
        // Back in the menu, its report not closed yet: no new round either.
        for t in (420_000..=424_000).step_by(1_000) {
            m.on_signal(&Signal::Menu { t });
        }
        m.on_signal(&contract(425_000));
        let s = m.session.as_ref().unwrap();
        assert_eq!((s.matches.len(), s.matches[0].events.len()), (1, 1));
    }

    /// The report that menu left on the owner's PC.
    #[test]
    fn a_report_of_the_contracts_menu_is_empty() {
        let mut s = Session::new(1_797_988_111_060, "HotGerere");
        s.ended_ms = Some(s.started_ms);
        let e = Event { id: 1, t_ms: 1_797_988_116_060, kind: EventKind::Elim, detail: Some("OKKOMUMHZAZIMBQAITCRULUU".into()), raw_detail: Some("OKKOMUMHZAZIMBQAITCRULUU".into()), team: None, source: Source::Popup, confidence: 0.7, status: EventStatus::Unverified, range_start_ms: None, user_locked: false, user_who: None };
        s.matches.push(Match { index: 1, label: "Match 1".into(), started_ms: s.started_ms, ended_ms: Some(s.started_ms), end_kind: None, end_text: None, events: vec![e], scoreboards: vec![], stats: Stats::default(), kills: vec![], roster_reads: vec![], chat: vec![], own_wipes: vec![], popup_heads: vec![], lobby: Default::default(), map: None, board_fills: vec![], objectives: vec![], through_by: None, cash: Default::default(), plates: vec![], opening_clock: None, health: Default::default(), awards: vec![], steals: vec![] });
        close_live_reading(&mut s, false);
        assert!(is_empty_game(&s));
        // A short stay in a real round, one that saw the health bar, and one
        // with something the player put in: kept.
        let but = |f: &dyn Fn(&mut Session)| {
            let mut s = s.clone();
            f(&mut s);
            is_empty_game(&s)
        };
        assert!(!but(&|s| s.matches[0].ended_ms = Some(s.started_ms + 20_000)));
        assert!(!but(&|s| s.hud_problem = None));
        assert!(!but(&|s| s.matches[0].events[0].user_locked = true));
    }
}

/// A post-match screen for a game that's over: the overview (your numbers over
/// every round) or the scoreboard tab (every player's final row in the last
/// one). Your numbers from both are kept as one final reading. False if it
/// doesn't fit `s`.
pub fn apply_final(s: &mut Session, sig: &Signal) -> bool {
    // The card can be up before the round's end was noticed (Bernal,
    // 2026-12-27 18:16:14, its end noted 7 s later): `keep_card` has a rule of its own.
    if let Signal::TeamCard { t, row } = sig {
        let new = s.keep_card(*t, row);
        if new {
            s.add_up();
        }
        return new;
    }
    if !s.matches.last().and_then(|m| m.ended_ms).is_some_and(|e| sig.t() >= e) {
        return false;
    }
    match sig {
        Signal::FinalStats { t, row } => {
            // With rounds missing it is kept: they can still join (`merge_continuation`).
            if s.place_and_missed().1 == 0 && s.overview_less_rounds(row).is_none() {
                return false;
            }
            s.overview = Some(ScoreSnapshot { t_ms: *t, row: row.clone(), rejected: false, final_screen: true });
            s.last_round_from_overview();
        }
        Signal::FinalBoard { t, rows } => {
            let Some(m) = s.matches.last_mut() else { return false };
            m.roster_reads.push(crate::lobby::RosterRead { t_ms: *t, rows: rows.clone(), teams: Vec::new() });
            m.roster_reads.sort_by_key(|r| r.t_ms);
            if let Some(own) = rows.iter().find(|r| r.own).map(|r| &r.stats) {
                let was = m.scoreboards.iter().find(|x| x.final_screen).cloned();
                let mut row = was.as_ref().map(|x| x.row.clone()).unwrap_or_default();
                for f in ["elims", "assists", "deaths", "revives", "combat", "support", "objective", "team_cash"] {
                    if let Some(v) = own.get(f) {
                        row.set(f, v);
                    }
                }
                m.scoreboards.retain(|x| !x.final_screen);
                m.scoreboards.push(ScoreSnapshot { t_ms: was.map_or(*t, |x| x.t_ms.min(*t)), row, rejected: false, final_screen: true });
                m.scoreboards.sort_by_key(|x| x.t_ms);
                // It says the round's own number: nothing to work out for it.
                if let Some(o) = &mut s.overview {
                    let (o, n) = (&mut o.row, |v: &mut Option<i64>, said: Option<i64>| *v = v.filter(|_| said.is_none()));
                    n(&mut o.elims, own.elims);
                    n(&mut o.deaths, own.deaths);
                    n(&mut o.revives, own.revives);
                    n(&mut o.support, own.support);
                    n(&mut o.objective, own.objective);
                }
            }
        }
        _ => return false,
    }
    s.results_screen_joined();
    true
}

/// The post-tournament RS update, for a ranked game: its figures stand as
/// read (the new RS only once settled). False if it doesn't fit `s`.
pub fn apply_rs_update(s: &mut Session, sig: &Signal) -> bool {
    let Signal::RsUpdate { base, perf, rs, .. } = sig else { return false };
    let ranked = s.ranked.is_some() || s.mode.as_deref().is_some_and(|m| m.to_ascii_lowercase().contains("ranked"));
    if !ranked {
        return false;
    }
    let r = s.ranked.get_or_insert_with(Default::default);
    r.base_read = base.or(r.base_read);
    r.perf_read = perf.or(r.perf_read);
    r.rs_after_read = rs.or(r.rs_after_read);
    s.sum_up();
    true
}

/// Footage reads count as a round's when they fall inside it or this close
/// to either end.
pub const ROUND_MARGIN_MS: i64 = 20_000;
/// A footage read this close to one the live reader made of the same kind
/// is the same thing seen twice.
const SAME_READ_MS: i64 = 5_000;
/// Pictures this close together are one after the other: a pop-up without a
/// name in both is one that was up where the picture came back.
const NEXT_PICTURE_MS: i64 = 1_500;

/// An ASSIST pop-up shows about a second, a little before the teammate's kill
/// it's for reaches the feed: a read a second catches few. The footage around
/// each teammate kill is read closely for one, from `ASSIST_BEFORE_MS` before
/// the feed row to `ASSIST_AFTER_MS` after.
pub const ASSIST_BEFORE_MS: i64 = 4_000;
pub const ASSIST_AFTER_MS: i64 = 2_000;

/// The feed times of teammates' kills of enemies with no assist on the
/// timeline near them: where to look for a missed ASSIST pop-up.
pub fn assist_moments(s: &Session) -> Vec<i64> {
    let mut out = Vec::new();
    // A teammate kill is covered only by an assist of its own (the same
    // pairing as everywhere, one to one): three teammate kills close
    // together want three assists (a stacked pop-up's +300), not one.
    for m in &s.matches {
        let (rows, ..) = lobby::rows_for(m, m.lobby.me(), EventKind::Assist);
        let taken: Vec<usize> = lobby::assist_rows(m, m.lobby.me()).into_iter().flatten().collect();
        out.extend(rows.iter().filter(|j| !taken.contains(j)).map(|&j| m.kills[j].t_ms));
    }
    out
}

/// Your kills, revives and deaths with no name after the pairing
/// (`crate::pairing`): where to look closely, every frame, for the pop-up
/// header or the kill-feed row (`crate::postmatch::read_nameless`). What the
/// board filled in has nothing to read.
pub fn nameless_moments(s: &Session) -> Vec<i64> {
    let mut out: Vec<i64> = s
        .matches
        .iter()
        .flat_map(|m| m.events.iter())
        .filter(|e| matches!(e.kind, EventKind::Elim | EventKind::Revive | EventKind::Death) && e.detail.is_none() && !e.user_locked && e.source != Source::Scoreboard)
        .filter(|e| !matches!(e.status, EventStatus::Removed | EventStatus::Duplicate | EventStatus::Misread | EventStatus::Inferred))
        .map(|e| e.t_ms)
        .collect();
    out.sort();
    out
}

fn never_changed(drawn: &[crate::layout::Drawn]) -> bool {
    drawn.len() < 2
}

impl Session {
    /// The layout to read this game's pictures by.
    pub fn hud_layout(&self) -> crate::layout::HudLayout {
        self.layout.unwrap_or_else(crate::layout::current)
    }

    /// The same for a picture taken at `t`: the player can change the setting
    /// that slants the HUD in the middle of a game.
    pub fn hud_layout_at(&self, t: i64) -> crate::layout::HudLayout {
        let mut l = self.hud_layout();
        if let Some(d) = self.drawn.iter().rev().find(|d| d.from_ms <= t).or(self.drawn.first()) {
            l.slant = Some(d.slant);
        }
        l
    }

    /// The capture's last sure look at the slant. One of an earlier game says
    /// nothing about this one.
    pub fn drawn_so(&mut self, seen: Option<crate::layout::Drawn>) {
        if let Some(d) = seen.filter(|d| d.sure_ms >= self.started_ms && self.drawn.last().is_none_or(|l| l.slant != d.slant)) {
            self.drawn.push(d);
        }
    }

    /// A sharp kill feed taken at `t` was still cut the way the HUD was before.
    pub fn cut_the_old_way(&self, t: i64) -> bool {
        self.drawn.iter().skip(1).any(|d| (d.from_ms..d.sure_ms).contains(&t))
    }

    /// Whether a name read at `t` is yours, among that round's players.
    pub fn reads_as_me(&self, t: i64, raw: &str) -> bool {
        self.matches.iter().rev().find(|m| m.started_ms <= t).or(self.matches.first()).is_some_and(|m| m.lobby.reads_as_me(raw))
    }
}

/// What happens inside a round: only the after-game read of the footage
/// says.
pub fn round_content(sig: &Signal) -> bool {
    matches!(
        sig,
        Signal::Elim { .. } | Signal::Death { .. } | Signal::Assist { .. } | Signal::Revive { .. } | Signal::Scoreboard { .. } | Signal::Kill { .. } | Signal::OwnTeamWiped { .. } | Signal::Roster { .. } | Signal::Chat { .. } | Signal::PopupHead { .. } | Signal::Objective { .. } | Signal::Money { .. } | Signal::TeamsDown { .. } | Signal::Awards { .. } | Signal::Plates { .. } | Signal::RoundNo { .. } | Signal::BoardAt { .. }
    )
}

/// What the after-game read of the rounds has to say about your rank score:
/// the total on your scoreboard row, the bracket screen's table and your seed.
pub fn rank_content(sig: &Signal) -> bool {
    matches!(sig, Signal::PlayerRs { .. } | Signal::RankedTable { .. } | Signal::Seed { .. })
}

/// The card with your seed stands before a round, up to about a minute before
/// its start as noted and (that being early) after it.
pub const CARD_BEFORE_MS: i64 = 65_000;
const CARD_AFTER_MS: i64 = 60_000;

/// Your seed, the same in every round: what the cards of all rounds were read
/// as most, twice at least and more than anything else.
pub fn seed_read(s: &Session, sigs: &[Signal]) -> Option<u32> {
    let mut n = [0; 9];
    for sig in sigs {
        if let Signal::Seed { t, n: seed @ 1..=8 } = sig {
            if s.matches.iter().any(|m| (m.started_ms - CARD_BEFORE_MS..=m.started_ms + CARD_AFTER_MS).contains(t)) {
                n[*seed as usize] += 1;
            }
        }
    }
    let most = *n.iter().max()?;
    (most >= 2 && n.iter().filter(|&&x| x == most).count() == 1).then(|| n.iter().position(|&x| x == most).map(|i| i as u32))?
}

/// Said on a report whose game never showed the health bar.
pub const HUD_NEVER_SEEN: &str = "So the start and the end of each round may be off. If you changed the HUD in THE FINALS, or play on a stretched resolution, set the same in Settings, under Video, More.";

/// A game handed over for saving: its rounds are read from the recording
/// after the game, always. `hud_seen`: the health bar showed at some point;
/// when it never did, the report says so.
pub fn close_live_reading(s: &mut Session, hud_seen: bool) {
    s.round_reading_off = true;
    s.hud_problem = (!hud_seen).then(|| HUD_NEVER_SEEN.to_string());
}

/// The footage read of a game's rounds arrives: it owns everything inside
/// them. What the rounds had (from live reading or an earlier footage read)
/// is replaced, not merged: kills, deaths, assists, revives, kill-feed rows,
/// scoreboards, rosters, chat and own-team wipes. What the user did stays
/// (events they added, named, confirmed or deleted), and so do the results
/// screens' final numbers. Where the read had no picture (`Session::unread`)
/// it owns nothing: what the rounds had there stays.
pub fn take_round_signals(s: &mut Session, sigs: &[Signal]) -> bool {
    let mut changed = false;
    let mut kept = Vec::new();
    let mut hands = Vec::new();
    for m in &mut s.matches {
        kept.push(Kept::of(m, &s.unread));
        hands.push(Hand::of(m));
        let before = (m.events.len(), m.kills.len(), m.scoreboards.len(), m.roster_reads.len(), m.chat.len(), m.own_wipes.len(), m.popup_heads.len());
        m.events.retain(|e| !footage_owns(e) && !by_hand(e));
        m.kills.clear();
        m.scoreboards.retain(|x| x.final_screen);
        m.roster_reads.clear();
        m.chat.clear();
        m.own_wipes.clear();
        m.popup_heads.clear();
        changed |= before != (m.events.len(), m.kills.len(), m.scoreboards.len(), m.roster_reads.len(), m.chat.len(), m.own_wipes.len(), m.popup_heads.len());
    }
    let round_of: Vec<Option<usize>> = sigs.iter().map(|x| round_at(s, x.t())).collect();
    for (i, m) in s.matches.iter_mut().enumerate() {
        let mine = || sigs.iter().zip(&round_of).filter(|(_, r)| **r == Some(i)).map(|(x, _)| x);
        let found = crate::objectives::settle(mine(), m.end_kind);
        let plates = crate::plates::settle(mine());
        let opening = crate::objectives::opening_clock(mine(), m.started_ms);
        let awards = crate::awards::settle(mine());
        let steals: Vec<_> = mine().filter_map(|x| if let Signal::Steal { one, .. } = x { Some(one.clone()) } else { None }).collect();
        changed |= awards != m.awards || steals != m.steals || found.objectives != m.objectives || found.through_by != m.through_by || found.cash != m.cash || plates != m.plates || opening != m.opening_clock;
        (m.objectives, m.through_by, m.cash, m.plates, m.opening_clock) = (found.objectives, found.through_by, found.cash, plates, opening);
        (m.awards, m.steals) = (awards, steals);
    }
    let added = add_round_signals(s, sigs);
    changed |= take_rank_signals(s, sigs);
    for sig in sigs {
        if let Signal::TeamCard { t, row } = sig {
            changed |= s.keep_card(*t, row);
        }
    }
    let board_at: Vec<_> = sigs.iter().filter_map(|x| if let Signal::BoardAt { t, wide, moved } = x { Some((*t, *wide, *moved)) } else { None }).collect();
    changed |= board_at != s.board_at;
    s.board_at = board_at;
    // Put back after it: a new read just past such a stretch is weighed by
    // name against what was in it, not dropped for being near it.
    let mut back = false;
    for (m, k) in s.matches.iter_mut().zip(kept) {
        back |= k.put_back(m);
    }
    // What the owner changed takes the place of the same thing read again,
    // once it's known what the read says (which of its reads are one event).
    let touched: Vec<i64> = s.matches.iter().zip(&hands).filter(|(_, h)| !h.events.is_empty()).map(|(m, _)| m.started_ms).collect();
    if !touched.is_empty() {
        s.interpret_rounds(|m| touched.contains(&m.started_ms));
        for (m, h) in s.matches.iter_mut().zip(hands) {
            h.put_back(m);
        }
    }
    if back || changed || added {
        s.recompute();
    }
    changed || added
}

/// Your total from the scoreboard and the amounts per place, from the
/// after-game read. The totals replace what was read before: older reports can
/// have a teammate's.
fn take_rank_signals(s: &mut Session, sigs: &[Signal]) -> bool {
    let before = s.ranked.clone();
    let seed = seed_read(s, sigs);
    let totals: Vec<i32> = sigs.iter().filter_map(|x| if let Signal::PlayerRs { rs, .. } = x { Some(*rs) } else { None }).collect();
    // What the later pictures settled comes first, earlier reads fill in.
    let table = sigs.iter().rev().filter_map(|x| if let Signal::RankedTable { table, .. } = x { Some(table) } else { None }).fold(vec![], |t, x| crate::ranked::merge_tables(&t, x));
    if !table.is_empty() {
        let r = s.ranked.get_or_insert_with(Default::default);
        r.table = crate::ranked::merge_tables(&table, &r.table);
    }
    if !totals.is_empty() {
        s.ranked.get_or_insert_with(Default::default);
    }
    if let Some(r) = &mut s.ranked {
        r.settle_totals(totals);
        r.seed = seed.or(r.seed);
    }
    s.ranked != before
}

/// The events of a round the owner added, confirmed, named or took off, and
/// the round's events of before (theirs and the counted ones), by which a
/// new read of the round is told apart.
struct Hand {
    events: Vec<Event>,
    was: Vec<Event>,
}

/// A new read finds the same event this close to where it was, and an event
/// added by hand is put about there. A death read late has its banner's time,
/// its row a moment more.
const HAND_MS: i64 = BANNER_BEFORE_DEATH_MS + 2_000;

impl Hand {
    fn of(m: &Match) -> Self {
        Self {
            events: m.events.iter().filter(|e| by_hand(e)).cloned().collect(),
            was: m.events.iter().filter(|e| by_hand(e) || calibrate::in_totals(e)).cloned().collect(),
        }
    }

    /// Back into the round, each in the place of the one thing the read
    /// found of it. What it found pairs one to one, in order, with what was
    /// there: only a find that isn't one of the others is the owner's.
    fn put_back(self, m: &mut Match) {
        let mut gone: Vec<u32> = Vec::new();
        for kind in [EventKind::Elim, EventKind::Death, EventKind::Assist, EventKind::Revive] {
            let was: Vec<&Event> = self.was.iter().filter(|e| e.kind == kind).collect();
            if !was.iter().any(|e| by_hand(e)) {
                continue;
            }
            let found: Vec<(u32, i64)> = m.events.iter().filter(|e| e.kind == kind && e.source != Source::Scoreboard && calibrate::in_totals(e)).map(|e| (e.id, e.t_ms)).collect();
            let times: Vec<i64> = found.iter().map(|f| f.1).collect();
            let pairs = crate::pairing::pair(&was.iter().map(|e| e.t_ms).collect::<Vec<_>>(), &times, HAND_MS, HAND_MS);
            let taken: Vec<u32> = was.iter().zip(pairs).filter(|(e, _)| by_hand(e)).filter_map(|(_, p)| p.map(|j| found[j].0)).collect();
            // With it go its own re-reads (the death screen a moment later).
            for e in m.events.iter().filter(|e| e.kind == kind && e.status == EventStatus::Duplicate) {
                if found.iter().min_by_key(|f| (f.1 - e.t_ms).abs()).is_some_and(|f| taken.contains(&f.0)) {
                    gone.push(e.id);
                }
            }
            gone.extend(taken);
        }
        m.events.retain(|e| !gone.contains(&e.id));
        m.events.extend(self.events);
        m.events.sort_by_key(|e| e.t_ms);
    }
}

/// An event of the round the owner made or changed.
fn by_hand(e: &Event) -> bool {
    (e.user_locked || e.source == Source::Manual) && matches!(e.kind, EventKind::Elim | EventKind::Death | EventKind::Assist | EventKind::Revive)
}

/// Taken off by the owner.
fn off_by_hand(e: &Event) -> bool {
    e.status == EventStatus::Removed && e.user_locked
}

/// What a round had in the stretches a footage read had no picture of.
struct Kept {
    events: Vec<Event>,
    kills: Vec<KillRec>,
    scoreboards: Vec<ScoreSnapshot>,
    roster_reads: Vec<crate::lobby::RosterRead>,
    chat: Vec<crate::lobby::ChatRec>,
    own_wipes: Vec<i64>,
    popup_heads: Vec<lobby::PopupHead>,
    objectives: Vec<Objective>,
    awards: Vec<crate::awards::Award>,
    steals: Vec<crate::cashbars::Try>,
    /// Where each of those stretches ends.
    ends: Vec<i64>,
}

/// The team-wiped screen stays until you're back in: 24 s after the wipe it
/// was still up (Galaxy Estates 2026-12-05 12:55, 8:27).
const WIPED_SCREEN_MS: i64 = 30_000;

impl Kept {
    fn of(m: &Match, unread: &[(i64, i64)]) -> Self {
        fn there<T: Clone>(all: &[T], unread: &[(i64, i64)], t: impl Fn(&T) -> i64) -> Vec<T> {
            all.iter().filter(|x| unread.iter().any(|&(a, b)| (a..=b).contains(&t(x)))).cloned().collect()
        }
        let mut k = Self {
            events: there(&m.events, unread, |e| e.t_ms),
            kills: there(&m.kills, unread, |k| k.t_ms),
            scoreboards: there(&m.scoreboards, unread, |x| x.t_ms),
            roster_reads: there(&m.roster_reads, unread, |r| r.t_ms),
            chat: there(&m.chat, unread, |c| c.t_ms),
            own_wipes: there(&m.own_wipes, unread, |t| *t),
            popup_heads: there(&m.popup_heads, unread, |h| h.t_ms),
            objectives: there(&m.objectives, unread, |o| o.t_ms),
            awards: there(&m.awards, unread, |a| a.t_ms),
            steals: there(&m.steals, unread, |x| x.to_ms),
            ends: unread.iter().map(|&(_, b)| b).collect(),
        };
        k.events.retain(footage_owns);
        k.scoreboards.retain(|x| !x.final_screen);
        k
    }

    /// Back into the round, but for what the read met again at the edge (a
    /// row or pop-up still up when the picture came back). True if any was.
    fn put_back(self, m: &mut Match) -> bool {
        let near = |a: i64, b: i64| (a - b).abs() <= SAME_READ_MS;
        let alike = |a: &str, b: &str| crate::text::name_similarity(a, b) >= 0.75;
        let had = m.events.len() + m.kills.len() + m.scoreboards.len() + m.roster_reads.len() + m.chat.len() + m.own_wipes.len() + m.popup_heads.len() + m.objectives.len();
        let name = |e: &Event| e.raw_detail.clone().or_else(|| e.detail.clone());
        let again = |e: &Event, n: &Event| {
            e.kind == n.kind
                && match (name(e), name(n)) {
                    (Some(a), Some(b)) => near(e.t_ms, n.t_ms) && alike(&a, &b),
                    _ => (e.t_ms - n.t_ms).abs() <= NEXT_PICTURE_MS,
                }
        };
        let new: Vec<Event> = m.events.clone();
        m.events.extend(self.events.into_iter().filter(|e| !new.iter().any(|n| again(e, n))));
        m.events.sort_by_key(|e| e.t_ms);
        let new = m.kills.clone();
        m.kills.extend(self.kills.into_iter().filter(|k| !new.iter().any(|n| near(k.t_ms, n.t_ms) && alike(&k.victim_raw, &n.victim_raw))));
        m.kills.sort_by_key(|k| k.t_ms);
        m.scoreboards.extend(self.scoreboards);
        m.scoreboards.sort_by_key(|x| x.t_ms);
        m.roster_reads.extend(self.roster_reads);
        m.roster_reads.sort_by_key(|r| r.t_ms);
        let new = m.chat.clone();
        m.chat.extend(self.chat.into_iter().filter(|c| !new.iter().any(|n| c.kind == n.kind && near(c.t_ms, n.t_ms) && alike(&c.name_raw, &n.name_raw))));
        m.chat.sort_by_key(|c| c.t_ms);
        // The wipe before the picture came back, its screen still up.
        let was = [self.own_wipes.clone(), m.own_wipes.clone()].concat();
        let still_up = |n: i64| self.ends.iter().any(|&b| (0..=SAME_READ_MS).contains(&(n - b))) && was.iter().any(|&w| (1..=WIPED_SCREEN_MS).contains(&(n - w)));
        let gone = m.own_wipes.iter().any(|&n| still_up(n));
        m.own_wipes.retain(|&n| !still_up(n));
        let new = m.own_wipes.clone();
        m.own_wipes.extend(self.own_wipes.into_iter().filter(|w| !new.iter().any(|n| near(*w, *n))));
        m.own_wipes.sort();
        m.popup_heads.extend(self.popup_heads);
        m.popup_heads.sort_by_key(|h| h.t_ms);
        let new = m.objectives.clone();
        m.objectives.extend(self.objectives.into_iter().filter(|o| !new.iter().any(|n| n.kind == o.kind && n.team == o.team && near(o.t_ms, n.t_ms))));
        m.objectives.sort_by_key(|o| o.t_ms);
        let new = m.awards.clone();
        m.awards.extend(self.awards.into_iter().filter(|a| !new.iter().any(|n| n.line == a.line && near(a.t_ms, n.t_ms))));
        m.awards.sort_by_key(|a| a.t_ms);
        let new = m.steals.clone();
        m.steals.extend(self.steals.into_iter().filter(|x| !new.iter().any(|n| n.team == x.team && near(x.to_ms, n.to_ms))));
        m.steals.sort_by_key(|x| x.from_ms);
        gone || had != m.events.len() + m.kills.len() + m.scoreboards.len() + m.roster_reads.len() + m.chat.len() + m.own_wipes.len() + m.popup_heads.len() + m.objectives.len()
    }
}

/// An event the footage read owns: not one the user made or changed.
fn footage_owns(e: &Event) -> bool {
    !e.user_locked && e.source != Source::Manual && matches!(e.kind, EventKind::Elim | EventKind::Death | EventKind::Assist | EventKind::Revive)
}

/// Whether an assist read at `t` is one the round has: one pop-up is one
/// assist, whichever look read it. Its title tells: the same enemy's is the
/// same one, and one read with no name before (or now) is the one on screen
/// then. `before`: the round as it was before this pass, which has told its
/// own assists apart. A nameless one takes the name.
fn same_assist(m: &mut Match, before: &Match, t: i64, name: Option<&str>) -> bool {
    let near = |e: &Event| e.kind == EventKind::Assist && e.source == Source::Popup && (e.t_ms - t).abs() <= SAME_READ_MS;
    let read = |e: &Event| e.raw_detail.clone().or_else(|| e.detail.clone());
    let Some(name) = name else { return before.events.iter().any(near) };
    if m.events.iter().filter(|e| near(e)).filter_map(read).any(|r| crate::text::name_similarity(&r, name) >= 0.5) {
        return true;
    }
    let had: Vec<u32> = before.events.iter().filter(|e| near(e)).map(|e| e.id).collect();
    match m.events.iter_mut().filter(|e| had.contains(&e.id) && e.raw_detail.is_none() && !e.user_locked).min_by_key(|e| (e.t_ms - t).abs()) {
        Some(e) => {
            e.raw_detail = Some(name.to_string());
            true
        }
        None => false,
    }
}

/// The round a footage read falls in; only a read in no round goes to one
/// this close (the last one: a read in the next round's margin was in a
/// round's last seconds, Las Vegas 2026-12-06 17:48 round 1, and Bernal
/// 2026-12-05 19:29 round 1, 9-17 s before its end).
fn round_at(s: &Session, t: i64) -> Option<usize> {
    let inside = s.matches.iter().position(|m| t >= m.started_ms && m.ended_ms.is_none_or(|e| t <= e));
    inside.or_else(|| s.matches.iter().rposition(|m| t >= m.started_ms - ROUND_MARGIN_MS && m.ended_ms.is_none_or(|e| t <= e + ROUND_MARGIN_MS)))
}

/// The rounds read back from the footage: kills, deaths, assists, revives,
/// killfeed lines, scoreboards and own-team wipes go into the round they fall
/// in, and the mode when none was read live. Adds to what the report has
/// (a read it already has is not added twice): `take_round_signals` is the
/// footage read's first pass, which replaces; this one adds later passes
/// (the close look for ASSIST pop-ups).
pub fn apply_round_signals(s: &mut Session, sigs: &[Signal]) -> bool {
    let added = add_round_signals(s, sigs);
    if added {
        s.recompute();
    }
    added
}

fn add_round_signals(s: &mut Session, sigs: &[Signal]) -> bool {
    let mut changed = false;
    // What the report had before this pass: only that counts as already seen
    // (two reads in one pass, a double kill, are two).
    let live = s.matches.clone();
    for sig in sigs {
        let t = sig.t();
        if let Signal::Mode { name, tournament, .. } = sig {
            if s.mode.is_none() {
                s.mode = Some(name.clone());
                s.tournament |= *tournament;
                changed = true;
            }
            continue;
        }
        let Some(mut i) = round_at(s, t) else { continue };
        // A board with something counted on it before a round began shows the
        // round before it (Las Vegas Final 2026-12-04: Match 2's 13/2/3/1, 20 s
        // before the Final), your row and everyone else's alike.
        let counted = |r: &ScoreRow| [r.elims, r.assists, r.deaths, r.revives].iter().flatten().any(|&n| n > 0);
        let used = match sig {
            Signal::Scoreboard { row, .. } => counted(row),
            Signal::Roster { rows, .. } => rows.iter().any(|r| counted(&r.stats)),
            _ => false,
        };
        if used && t < s.matches[i].started_ms {
            match i.checked_sub(1) {
                Some(p) => i = p,
                None => continue,
            }
        }
        let near = |a: i64| (a - t).abs() <= SAME_READ_MS;
        let m = &live[i];
        let ev = |k: EventKind| m.events.iter().any(|e| e.kind == k && near(e.t_ms));
        let (kind, detail, source, conf) = match sig {
            Signal::Elim { victim, source, confidence, .. } => (EventKind::Elim, victim.clone(), *source, *confidence),
            Signal::Death { killer, source, confidence, .. } => (EventKind::Death, killer.clone(), *source, *confidence),
            Signal::Assist { name, .. } => {
                if !same_assist(&mut s.matches[i], m, t, name.as_deref()) {
                    s.push_event(i, t, EventKind::Assist, name.clone(), Source::Popup, 0.6);
                }
                changed = true;
                continue;
            }
            Signal::Revive { name, .. } => (EventKind::Revive, name.clone(), Source::Popup, 0.6),
            Signal::Scoreboard { row, .. } => {
                if !m.scoreboards.iter().any(|x| near(x.t_ms)) {
                    let m = &mut s.matches[i];
                    m.scoreboards.push(ScoreSnapshot { t_ms: t, row: row.clone(), rejected: false, final_screen: false });
                    m.scoreboards.sort_by_key(|x| x.t_ms);
                    changed = true;
                }
                continue;
            }
            Signal::Kill { killer, victim, killer_rgb, victim_rgb, second, reads, seen, video, icon, at, .. } => {
                if !m.kills.iter().any(|k| near(k.t_ms) && crate::text::name_similarity(&k.victim_raw, victim) >= 0.75) {
                    let m = &mut s.matches[i];
                    m.kills.push(KillRec { t_ms: t, killer_raw: killer.clone(), victim_raw: victim.clone(), killer_rgb: *killer_rgb, victim_rgb: *victim_rgb, second: *second, reads: reads.clone(), seen: *seen, video: *video, icon: *icon, at: at.clone(), ..Default::default() });
                    m.kills.sort_by_key(|k| k.t_ms);
                    changed = true;
                }
                continue;
            }
            Signal::Roster { rows, teams, .. } => {
                if !m.roster_reads.iter().any(|r| r.t_ms == t) && !s.matches[i].roster_reads.iter().any(|r| r.t_ms == t) {
                    let m = &mut s.matches[i];
                    m.roster_reads.push(crate::lobby::RosterRead { t_ms: t, rows: rows.clone(), teams: teams.clone() });
                    m.roster_reads.sort_by_key(|r| r.t_ms);
                    changed = true;
                }
                continue;
            }
            Signal::Chat { kind, name, .. } => {
                if !s.matches[i].chat.iter().any(|c| c.kind == *kind && near(c.t_ms) && crate::text::name_similarity(&c.name_raw, name) >= 0.75) {
                    let m = &mut s.matches[i];
                    m.chat.push(crate::lobby::ChatRec { t_ms: t, kind: *kind, name_raw: name.clone() });
                    m.chat.sort_by_key(|c| c.t_ms);
                    changed = true;
                }
                continue;
            }
            Signal::PopupHead { kind, name, video, at, .. } => {
                // Every read is kept: the reads of one header vote on its name.
                let kind = match kind.as_str() {
                    "revive" => EventKind::Revive,
                    "assist" => EventKind::Assist,
                    _ => EventKind::Elim,
                };
                if !s.matches[i].popup_heads.iter().any(|h| h.t_ms == t && h.kind == kind && h.name_raw == *name) {
                    let m = &mut s.matches[i];
                    m.popup_heads.push(lobby::PopupHead { t_ms: t, kind, name_raw: name.clone(), video: *video, at: *at });
                    m.popup_heads.sort_by_key(|h| h.t_ms);
                    changed = true;
                }
                continue;
            }
            Signal::OwnTeamWiped { .. } => {
                if !m.own_wipes.iter().any(|&w| near(w)) {
                    s.matches[i].own_wipes.push(t);
                    s.matches[i].own_wipes.sort();
                    changed = true;
                }
                continue;
            }
            _ => continue,
        };
        if !ev(kind) {
            s.push_event(i, t, kind, detail, source, conf);
            changed = true;
        }
    }
    changed
}

/// Modes that are never tournaments, even with a "Round 1" banner (Team
/// Deathmatch shows one, Nozomi 2026-12-04 18:31).
pub fn never_tournament(mode: Option<&str>) -> bool {
    mode.is_some_and(|m| m.eq_ignore_ascii_case("Team Deathmatch"))
}

/// The tournament placement, read off a results screen: the game's result,
/// and the last round's end when no better one was read.
pub fn apply_placement(s: &mut Session, place: u8) {
    s.tournament = true;
    // Only a ranked game (the game said so, or showed rank points) keeps it in
    // the ranked section; bots and unranked tournaments have the result and
    // the round's end text only.
    let ranked = s.ranked.is_some() || s.mode.as_deref().is_some_and(|m| m.to_ascii_lowercase().contains("ranked"));
    if ranked {
        s.ranked.get_or_insert_with(Default::default).placement_read = Some(place as u32);
    }
    let kind = if place == 1 { EndKind::Victory } else { EndKind::Out };
    if place == 1 {
        s.result = Some(EndKind::Victory);
    } else if s.result != Some(EndKind::Victory) {
        s.result = Some(EndKind::Out);
    }
    if let Some(m) = s.matches.last_mut() {
        if !matches!(m.end_kind, Some(EndKind::Victory) | Some(EndKind::Out)) {
            m.end_kind = Some(kind);
            m.end_text = Some(format!("{} place in the tournament", ordinal(place as u32)));
        }
    }
    s.sum_up();
}

fn ordinal(n: u32) -> String {
    let suffix = match (n % 10, n % 100) {
        (1, x) if x != 11 => "st",
        (2, x) if x != 12 => "nd",
        (3, x) if x != 13 => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}
