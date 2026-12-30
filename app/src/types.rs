//! Shared data types passed between OCR, detector, session manager and UI.

use serde::{Deserialize, Serialize};

/// A recognised word. Coordinates are fractions (0..1) of the full game frame,
/// so rules are resolution independent.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OcrWord {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Dominant text colour (saturated, bright pixels) if the word is coloured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rgb: Option<[u8; 3]>,
    /// The reader's letter likelihoods over the word (PaddleOCR only), for
    /// telling which known name it is (`crate::ctc`). Not saved.
    #[serde(skip)]
    pub letters: Option<std::sync::Arc<Letters>>,
    /// How clearly the word stands out from what's behind it: its colour's
    /// distance from the mean of the box's other pixels (kill feed only;
    /// `crate::ocr::name_grade`). None: not measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clear: Option<f32>,
    /// Kill feed only: the icon right of the word (`crate::feedicon`). None:
    /// none there, or it can't be judged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<crate::feedicon::FeedIcon>,
    /// Kill feed only: read on the second look (`crate::ocr`), where the first
    /// read nothing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub again: bool,
}

/// Where a pop-up's title stood, and the yellow number under it. A title is
/// centred, so its width sets where it starts: it stands still for as long
/// as it shows, and one of another width starts somewhere else.
#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct TitleAt {
    /// The left edge of the title word, the left and the right of the name
    /// (parts of the picture's width), as far as they were read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<f32>,
    /// The running total on the score line: it goes up with each event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<i64>,
}

/// How far a title's edges move between two pictures of it, at most: 4 px of
/// 1920. In 751 pairs of pictures of one title (20 games, 2026-12-22) an edge
/// came within it in 718, and in the other 33 the title was only read in
/// part. Of 23 pairs of titles one after the other an edge did in 2, and the
/// next nearest was 4.7 px.
const TITLE_STEADY: f32 = 0.0021;
/// Where a title starts and where it ends add up to this, at most: it is
/// centred. Of 1,005 titles read whole in 24 games 994 did, and the other 11
/// were read with something behind them. (Team Deathmatch's add up to 0.97.)
const TITLE_ENDS: f32 = 1.001 + 0.0025;

impl TitleAt {
    /// Whether two pictures show a title in one place. Not, only where the
    /// title word was read in both, or by `past`: of a name a picture can read any part, or
    /// its clan tag alone (Fortune 2026-12-05 13:09 R1 8:15: "ROHNT", then
    /// OZKEBA). `None`: they don't tell.
    pub fn same_place(&self, o: &TitleAt) -> Option<bool> {
        let near = |a: Option<f32>, b: Option<f32>| Some((a? - b?).abs() <= TITLE_STEADY);
        let word = near(self.word, o.word);
        if [word, near(self.name, o.name), near(self.end, o.end)].contains(&Some(true)) { Some(true) } else { word.or(self.past(o)).or(o.past(self)) }
    }

    /// Not in one place, where only this one's word was read and only the
    /// other's name: that ends further right than a title that starts here
    /// can. Ending too early says nothing: a name can be read in part.
    fn past(&self, o: &TitleAt) -> Option<bool> {
        (self.word? + o.end? > TITLE_ENDS).then_some(false)
    }

    /// Whether the number went up from `o` to this one: something new.
    pub fn more_than(&self, o: &TitleAt) -> bool {
        matches!((self.total, o.total), (Some(a), Some(b)) if a > b)
    }

    /// What this picture read and the ones before had not.
    pub fn add(&mut self, o: &TitleAt) {
        self.word = self.word.or(o.word);
        self.name = self.name.or(o.name);
        self.end = self.end.or(o.end);
        self.total = self.total.max(o.total);
    }
}

/// A reader's letter likelihoods, one step per slice of the word left to
/// right: ln p of "no letter here" (blank, punctuation folded in) and of the
/// likeliest letters and digits (upper case, both cases summed).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Letters {
    pub steps: Vec<LetterStep>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LetterStep {
    pub blank: f32,
    pub top: Vec<(char, f32)>,
}

impl Letters {
    /// Words' likelihoods one after another (a name read as two words).
    pub fn join<'a>(parts: impl IntoIterator<Item = Option<&'a Letters>>) -> Option<Letters> {
        let mut out = Letters::default();
        for p in parts {
            out.steps.extend(p?.steps.iter().cloned());
        }
        (!out.steps.is_empty()).then_some(out)
    }
}

impl OcrWord {
    pub fn cx(&self) -> f32 {
        self.x + self.w / 2.0
    }
    pub fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OcrLine {
    pub text: String,
    pub words: Vec<OcrWord>,
    /// On the title of a centre pop-up: its yellow score line ("ELIMINATION
    /// +250") is drawn under it. The game pays only your own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paid: Option<bool>,
}

impl OcrLine {
    pub fn from_words(words: Vec<OcrWord>) -> Self {
        let text = words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
        Self { text, words, paid: None }
    }
    pub fn bbox(&self) -> (f32, f32, f32, f32) {
        let mut x0 = f32::MAX;
        let mut y0 = f32::MAX;
        let mut x1 = f32::MIN;
        let mut y1 = f32::MIN;
        for w in &self.words {
            x0 = x0.min(w.x);
            y0 = y0.min(w.y);
            x1 = x1.max(w.x + w.w);
            y1 = y1.max(w.y + w.h);
        }
        if self.words.is_empty() {
            (0.0, 0.0, 0.0, 0.0)
        } else {
            (x0, y0, x1 - x0, y1 - y0)
        }
    }
    pub fn cy(&self) -> f32 {
        let (_, y, _, h) = self.bbox();
        y + h / 2.0
    }
}

/// One OCR pass over one HUD region at one instant.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Observation {
    /// Read from the video, not from a sharp picture of the kill feed /
    /// pop-up (only the after-game read sets it).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub video: bool,
    /// Wall-clock time of the frame, unix epoch milliseconds.
    pub t_ms: i64,
    pub region: String,
    pub lines: Vec<OcrLine>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// Centre-screen elimination / death popup.
    Popup,
    /// Kill feed line containing the player's name.
    Killfeed,
    /// Death / respawn screen.
    DeathScreen,
    /// Multiple sources agreed.
    Merged,
    /// Inferred from a scoreboard delta (no exact timestamp).
    Scoreboard,
    /// Added by the user.
    Manual,
    /// Only the red death banner showed it (no kill-feed row was found,
    /// even on a close look): "from the death banner".
    DeathBanner,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EndKind {
    /// Won the match / tournament final.
    Victory,
    /// Knocked out of the tournament (or lost a single match).
    Out,
    /// Advanced to the next tournament round.
    Advance,
    /// A match ended but the outcome text wasn't recognised.
    Generic,
}

/// Values read from the player's scoreboard row.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ScoreRow {
    pub elims: Option<i64>,
    pub assists: Option<i64>,
    pub deaths: Option<i64>,
    pub revives: Option<i64>,
    pub combat: Option<i64>,
    pub support: Option<i64>,
    pub objective: Option<i64>,
    pub team_cash: Option<i64>,
}

impl ScoreRow {
    pub fn get(&self, stat: &str) -> Option<i64> {
        match stat {
            "elims" => self.elims,
            "assists" => self.assists,
            "deaths" => self.deaths,
            "revives" => self.revives,
            "combat" => self.combat,
            "support" => self.support,
            "objective" => self.objective,
            "team_cash" => self.team_cash,
            _ => None,
        }
    }
    pub fn set(&mut self, stat: &str, v: i64) {
        match stat {
            "elims" => self.elims = Some(v),
            "assists" => self.assists = Some(v),
            "deaths" => self.deaths = Some(v),
            "revives" => self.revives = Some(v),
            "combat" => self.combat = Some(v),
            "support" => self.support = Some(v),
            "objective" => self.objective = Some(v),
            "team_cash" => self.team_cash = Some(v),
            _ => {}
        }
    }
    /// Number of the core K/A/D/R fields present.
    pub fn core_count(&self) -> usize {
        [self.elims, self.assists, self.deaths, self.revives].iter().filter(|v| v.is_some()).count()
    }
}

/// What the detector concluded from the screen.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Signal {
    /// The in-match HUD (match timer) is visible.
    /// `clock`: the match clock in seconds, when it read at its own place.
    InMatch {
        t: i64,
        #[serde(default)]
        clock: Option<u32>,
    },
    RoundBanner { t: i64, label: String, number: Option<u8> },
    Mode { t: i64, name: String, tournament: bool },
    Elim { t: i64, victim: Option<String>, source: Source, confidence: f32 },
    Death { t: i64, killer: Option<String>, source: Source, confidence: f32 },
    /// `name`: the enemy its title named ("ASSIST [TAG] NAME"), as read.
    Assist { t: i64, #[serde(default, skip_serializing_if = "Option::is_none")] name: Option<String> },
    /// `name`: the teammate its title named ("REVIVE [TAG] NAME"), as read.
    Revive { t: i64, #[serde(default, skip_serializing_if = "Option::is_none")] name: Option<String> },
    Scoreboard { t: i64, row: ScoreRow },
    MatchEnd { t: i64, kind: EndKind, text: String },
    Menu { t: i64 },
    /// Of those reads, the lobby of a private match.
    Lobby { t: i64 },
    /// Any killfeed entry (all players): one per row, at its first sight,
    /// with its names as read best (sent once the row has left the feed).
    /// `second`: told apart from other rows by the feed's stack order
    /// (`feedstack`), so its own event, never a re-read.
    Kill {
        t: i64,
        killer: String,
        victim: String,
        killer_rgb: Option<[u8; 3]>,
        victim_rgb: Option<[u8; 3]>,
        #[serde(default)]
        second: bool,
        /// Each picture's read of the row (killer, victim): the names the
        /// board is checked against when the best read names nobody on it.
        #[serde(default)]
        reads: Vec<[String; 2]>,
        /// How many pictures the row was read in, and how many of those
        /// came from the video (no sharp picture then): a wrong row can be
        /// traced to the video.
        #[serde(default)]
        seen: u16,
        #[serde(default)]
        video: u16,
        /// What the row's icon shows (`crate::feedicon`). None: not judged.
        #[serde(default)]
        icon: Option<crate::feedicon::FeedIcon>,
        /// Where its sharp pictures show it (`crate::lobby::KillRec::at`).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        at: Vec<(i64, f32, f32)>,
    },
    /// Every player row read from a scoreboard.
    Roster { t: i64, rows: Vec<crate::lobby::RosterRow>, teams: Vec<crate::lobby::RosterTeam> },
    /// A player left or joined (chat box).
    Chat { t: i64, kind: crate::lobby::ChatKind, name: String },
    /// "TEAM RESPAWN IN": your whole team is down.
    OwnTeamWiped { t: i64 },
    /// A centre pop-up's header, as read: "ELIMINATED [TAG] NAME" (
    /// "elim") or "REVIVE [TAG] NAME" ("revive"), the name without its tag.
    PopupHead {
        t: i64,
        kind: String,
        name: String,
        /// The header's team-coloured words' letter likelihoods, tag
        /// included (PaddleOCR only). Not saved.
        #[serde(skip)]
        letters: Option<std::sync::Arc<Letters>>,
        /// Read from the video, not a sharp picture.
        #[serde(default)]
        video: bool,
        #[serde(default)]
        at: TitleAt,
    },
    /// The map, from the intro card or the post-match "WINNERS <MODE> / <MAP>" line.
    Map { t: i64, name: String },
    /// Final tournament placement ("2ND PLACE IN THE TOURNAMENT").
    Placement { t: i64, place: u8 },
    /// Ranked round-intro table: RS change by final placement (index 0 = 1st;
    /// None for a row that wasn't read).
    RankedTable { t: i64, table: Vec<Option<i32>>, skill: Option<String> },
    /// The post-tournament "RANK SCORE UPDATE": RS for the finishing
    /// position, the performance bonus, and the new RS (read once settled).
    RsUpdate { t: i64, base: Option<i32>, perf: Option<i32>, rs: Option<i32> },
    /// Your RS, read off your scoreboard row (ranked).
    PlayerRs { t: i64, rs: i32 },
    /// One picture's read of your team's seed, on the card before a ranked
    /// round ("THE RETROS (6)").
    Seed { t: i64, n: u32 },
    /// The menu's "RANK SCORE n / 2,499": RS within the current division.
    MenuRs { t: i64, within: i32 },
    /// The post-match "PERSONAL PERFORMANCE" overview: your final
    /// eliminations, revives, support and objective, and deaths worked out
    /// from its K/D where only one count fits.
    FinalStats { t: i64, row: ScoreRow },
    /// One picture's read of your own card on the post-match "TEAM
    /// PERFORMANCE" page: your combat, support and objective scores over every
    /// round. The only end screen that has the combat score.
    TeamCard { t: i64, row: ScoreRow },
    /// Where the TAB scoreboard stood in one picture (`detector::BoardLayout`):
    /// its columns' width against a full-width board's, and how far its left
    /// part has moved, in percent of the screen.
    BoardAt { t: i64, wide: i32, moved: i32 },
    /// The post-match scoreboard tab: every player's final row (yours marked
    /// own), read cell by cell.
    FinalBoard { t: i64, rows: Vec<crate::lobby::RosterRow> },
    /// One picture's read of your team's vault / cashout pop-up; `cash`:
    /// what a completed cashout paid (`crate::objectives`).
    Objective { t: i64, kind: crate::objectives::ObjectiveKind, who: crate::objectives::Who, cash: Option<i64> },
    /// One picture's read of the money list, every team's row, and of the
    /// round's clock with the overtime beside it (seconds).
    Money { t: i64, rows: Vec<crate::objectives::MoneyRow>, clock: Option<i32>, extra: Option<i32> },
    /// The wiped teams in one picture of that list, and the seconds until
    /// each is back.
    TeamsDown { t: i64, teams: Vec<(String, u8)> },
    /// One picture's lines under your pop-up (`crate::awards`).
    Awards { t: i64, lines: Vec<crate::awards::Shown> },
    /// One picture's teammate plates, bottom left: each one's words, the
    /// name last (`crate::plates`).
    Plates { t: i64, rows: Vec<Vec<String>> },
    /// One picture's "ROUND 2" under the clock (Team Deathmatch, whose clock
    /// starts again for each).
    RoundNo { t: i64, n: u8 },
    /// Your cashout's bar in the money list was up from `t` to `to`: red
    /// while another team is stealing it.
    OwnBar { t: i64, to: i64, red: bool },
    /// Somebody at a team's cashout, stealing it, until `t` (`crate::cashbars`).
    Steal { t: i64, one: crate::cashbars::Try },
}

impl Signal {
    pub fn t(&self) -> i64 {
        match self {
            Signal::InMatch { t, .. }
            | Signal::RoundBanner { t, .. }
            | Signal::Mode { t, .. }
            | Signal::Elim { t, .. }
            | Signal::Death { t, .. }
            | Signal::Assist { t, .. }
            | Signal::Revive { t, .. }
            | Signal::Scoreboard { t, .. }
            | Signal::MatchEnd { t, .. }
            | Signal::Menu { t }
            | Signal::Lobby { t }
            | Signal::Kill { t, .. }
            | Signal::Roster { t, .. }
            | Signal::Chat { t, .. }
            | Signal::OwnTeamWiped { t }
            | Signal::PopupHead { t, .. }
            | Signal::Map { t, .. }
            | Signal::Placement { t, .. }
            | Signal::RankedTable { t, .. }
            | Signal::RsUpdate { t, .. }
            | Signal::PlayerRs { t, .. }
            | Signal::Seed { t, .. }
            | Signal::MenuRs { t, .. }
            | Signal::FinalStats { t, .. }
            | Signal::TeamCard { t, .. }
            | Signal::BoardAt { t, .. }
            | Signal::FinalBoard { t, .. }
            | Signal::Objective { t, .. }
            | Signal::Money { t, .. }
            | Signal::TeamsDown { t, .. }
            | Signal::Awards { t, .. }
            | Signal::Plates { t, .. }
            | Signal::RoundNo { t, .. }
            | Signal::OwnBar { t, .. }
            | Signal::Steal { t, .. } => *t,
        }
    }
}
