//! The lobby model: who is in the match, on which team, and what happened
//! between teams (kills, revives, wipes, leavers, joiners).
//!
//! Everything here is *derived* from raw reads stored on the match (killfeed
//! entries, scoreboard rosters, chat lines, own-team wipe banners) and rebuilt
//! from scratch on every update. So a name misread in a messy killfeed early
//! on is corrected as soon as a clean scoreboard read arrives, and the final
//! rebuild at the end of the match uses everything that was seen.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::clubtags::ClubTags;
use crate::session::{EventKind, Match};
use crate::text::{fold_confusables, hsv, name_similarity, norm_alnum, strip_tag};
use crate::types::{ScoreRow, Source};

fn is_zero(n: &u16) -> bool {
    *n == 0
}

/// A killfeed entry as read, plus fields resolved against the lobby.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct KillRec {
    pub t_ms: i64,
    pub killer_raw: String,
    pub victim_raw: String,
    #[serde(default)]
    pub killer_rgb: Option<[u8; 3]>,
    #[serde(default)]
    pub victim_rgb: Option<[u8; 3]>,
    /// A revive, not a kill: by the row's icon (but see `by_defib`), or, when that can't be
    /// judged, by one team's colour on both sides (`icon`).
    #[serde(default)]
    pub revive: bool,
    /// What the row's icon shows (`crate::feedicon`). None: it couldn't be
    /// judged in any picture, or an older report.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<crate::feedicon::FeedIcon>,
    /// Its own event, never a re-read: told apart from the rows around it by
    /// the kill feed's stack order (`feedstack`; an instant revive and the
    /// same kill again shows a second row). Older reports set it only for a
    /// second identical row on screen at once.
    #[serde(default)]
    pub second: bool,
    /// Each picture's read of the row (killer, victim), when kept: the board
    /// player a side names is looked for in them all.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reads: Vec<[String; 2]>,
    /// How many pictures the row was read in, and how many of those came
    /// from the video (no sharp picture then). Older reports: 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub seen: u16,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub video: u16,
    /// Where its sharp pictures show the row: (picture's time, end of the
    /// killer's name, the row's centre). Only until its icon is named
    /// (`crate::madewith`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub at: Vec<(i64, f32, f32)>,
    /// What it was made with, by the row's icon (a kind of
    /// `crate::killicon`). None: not sure, or an older report.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made: Option<String>,
    /// Proven by your slots: the same throw made this elim of yours and the
    /// one before it with that gadget.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub same_throw: bool,
    // ---- derived
    #[serde(default)]
    pub killer: Option<String>,
    #[serde(default)]
    pub victim: Option<String>,
    #[serde(default)]
    pub killer_team: Option<String>,
    #[serde(default)]
    pub victim_team: Option<String>,
    /// Your team was the killer or the victim.
    #[serde(default)]
    pub team_involved: bool,
    /// You were the killer or the victim.
    #[serde(default)]
    pub player_involved: bool,
    /// A "TEAM > TEAM" wipe announcement rather than a player kill.
    #[serde(default)]
    pub team_wipe: bool,
    /// The victim eliminated themselves (killfeed row with no killer).
    #[serde(default)]
    pub self_kill: bool,
    /// A revive of someone who eliminated themselves: shown, but it may not
    /// count for the reviver. Yours does if the board has room for it.
    #[serde(default)]
    pub no_credit: bool,
    /// Duplicate read of another entry (e.g. a club tag read as the name).
    #[serde(default)]
    pub duplicate: bool,
    /// A side was named by its letters in the sharp pictures
    /// (`postmatch::rematch_unnamed`), not by the text read.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub matched: bool,
    /// Not seen in the kill feed: a death of yours whose killer your own death
    /// screen named (`session::lines_from_death_screens`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_death_screen: bool,
}

impl KillRec {
    /// The defibrillator's icon between two teams: an elimination made with it.
    /// A revive shows the same icon and stays within a team. Only where each
    /// name's colour is its team's: one badly read colour proves nothing.
    pub fn by_defib(&self) -> bool {
        let sure = |team: &Option<String>, rgb: Option<[u8; 3]>| team.is_some() && rgb.filter(|c| crate::ocr::is_team_colour(*c)).and_then(slot_for) == team.as_deref();
        self.icon == Some(crate::feedicon::FeedIcon::Revive)
            && self.made.as_deref() == Some(crate::madewith::DEFIB)
            && self.killer_team != self.victim_team
            && sure(&self.killer_team, self.killer_rgb)
            && sure(&self.victim_team, self.victim_rgb)
    }

    /// The same by the pop-up of it: hit a moment before, the names on screen had
    /// colour fringes and an orange one was read as red (Monaco 2026-12-28 02:05, 6:24).
    fn zapped(&self, popped: &[(i64, String)]) -> bool {
        let victim = self.victim.as_deref().unwrap_or_default();
        self.made.as_deref() == Some(crate::madewith::DEFIB)
            && self.killer_team.is_some() && self.victim_team.is_some() && self.killer_team != self.victim_team
            && popped.iter().any(|(t, who)| (t - self.t_ms).abs() <= 3_000 && who == victim)
    }

    /// A player taken down by a teammate (fire, gas, a fall): the victim's
    /// death, nobody's elimination.
    pub fn team_kill(&self) -> bool {
        !self.revive && !self.self_kill && !self.team_wipe && self.killer_team.is_some() && self.killer_team == self.victim_team
    }
}

/// One player row from a scoreboard read.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RosterRow {
    pub name: String,
    /// Row background colour (team colour); None for your own white row.
    pub rgb: Option<[u8; 3]>,
    /// This is your highlighted row.
    pub own: bool,
    pub stats: ScoreRow,
    /// Build letter shown in front of the name: 'L', 'M' or 'H' (a skull
    /// replaces it while the player is dead).
    #[serde(default)]
    pub build: Option<char>,
    /// Club tag in the box before the name ("FFOLK"), if read.
    #[serde(default)]
    pub tag: Option<String>,
    /// Ranked score shown in front of the name (ranked only).
    #[serde(default)]
    pub rs: Option<i32>,
    /// Read cell by cell (`detector::parse_rows`): every number is in its own
    /// column, whatever the board.
    #[serde(default)]
    pub cells: bool,
    /// The name with its 1, I, L, 0 and O as the board draws them
    /// (`drawn::letters`): "LONM1K" where OCR reads "LONMIK".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawn: Option<String>,
    /// How far down the board it stands: tells which rows of one picture's two
    /// reads are the same (`detector::with_rough_rows`).
    #[serde(skip)]
    pub y: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RosterTeam {
    pub name: Option<String>,
    pub rgb: Option<[u8; 3]>,
    pub cash: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosterRead {
    pub t_ms: i64,
    pub rows: Vec<RosterRow>,
    #[serde(default)]
    pub teams: Vec<RosterTeam>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ChatKind {
    Left,
    Joined,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatRec {
    pub t_ms: i64,
    pub kind: ChatKind,
    pub name_raw: String,
}

/// One read of a centre pop-up's header: an elimination ("ELIMINATED [TAG]
/// NAME") or a revive ("REVIVE [TAG] NAME"), the name as read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PopupHead {
    pub t_ms: i64,
    pub kind: EventKind,
    pub name_raw: String,
    /// Read from the video, not a sharp picture.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub video: bool,
    #[serde(default)]
    pub at: crate::types::TitleAt,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LobbyPlayer {
    pub name: String,
    pub team: Option<String>,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub first_seen_ms: i64,
    pub last_seen_ms: i64,
    #[serde(default)]
    pub joined_ms: Option<i64>,
    #[serde(default)]
    pub left_ms: Option<i64>,
    /// Latest scoreboard stats for this player.
    #[serde(default)]
    pub stats: Option<ScoreRow>,
    /// A teammate's numbers ("elims", "deaths", "revives") that no board
    /// showed: counted from the kill feed (`calibrate::mates_after_board`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub from_feed: Vec<String>,
    /// Seen on at least one scoreboard (high-confidence name).
    pub confirmed: bool,
    pub is_player: bool,
    /// Build (L/M/H), the letter read most often on the scoreboard.
    #[serde(default)]
    pub build: Option<char>,
    /// Club tag(s) read in front of the name. A killfeed side read as just
    /// the tag ("FFOLK") still identifies the player.
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LobbyTeam {
    pub slot: String,
    pub rgb: [u8; 3],
    pub own: bool,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub cash: Option<i64>,
    pub players: Vec<String>,
    pub wipes: u32,
    pub kills: u32,
    pub deaths: u32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LobbyEventKind {
    Wipe,
    Left,
    Joined,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LobbyEvent {
    pub t_ms: i64,
    pub kind: LobbyEventKind,
    pub team: Option<String>,
    #[serde(default)]
    pub player: Option<String>,
    /// For wipes: the team that finished it.
    #[serde(default)]
    pub by_team: Option<String>,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Lobby {
    pub players: Vec<LobbyPlayer>,
    pub teams: Vec<LobbyTeam>,
    pub events: Vec<LobbyEvent>,
    /// Number of teams in the match (3 for Quick Cash, 4 for Cashout/Ranked).
    pub team_count: usize,
}

impl Lobby {
    /// The name you have in this lobby, as its players and rows spell it (empty: not known).
    pub fn me(&self) -> &str {
        self.players.iter().find(|p| p.is_player).map_or("", |p| p.name.as_str())
    }

    /// Your teammates, also one who left. Without a name that one picture of the board
    /// showed and nothing else ever did, while the others were there for long: it is
    /// no player ("Atufk", the club tag, in Kyoto 1568 2026-12-23 21:32, round 2).
    pub fn mates(&self) -> impl Iterator<Item = &LobbyPlayer> {
        let mate = |p: &&LobbyPlayer| !p.is_player && p.team.as_deref() == Some(OWN_SLOT);
        let once = |p: &LobbyPlayer| p.first_seen_ms == p.last_seen_ms;
        let others = self.players.iter().filter(mate).any(|p| !once(p));
        self.players.iter().filter(mate).filter(move |p| !(others && once(p)))
    }

    /// Whether a name as read is yours: like yours, and no more like another
    /// player's ("PofeHips" is not Pofe).
    pub fn reads_as_me(&self, raw: &str) -> bool {
        let mine = name_similarity(raw, self.me());
        mine >= 0.78 && self.players.iter().all(|p| p.is_player || name_similarity(raw, &p.name) <= mine)
    }
}

/// Team slots as the game colours them. Your team is always blue.
pub const OWN_SLOT: &str = "blue";

/// Fallback colours measured from 1080p captures (used until the screen gives
/// better ones). Purple only appears in 4-team modes.
pub fn default_colour(slot: &str) -> [u8; 3] {
    match slot {
        "blue" => [26, 140, 185],
        "orange" => [211, 116, 28],
        "pink" => [208, 58, 150],
        "purple" => [140, 82, 214],
        _ => [150, 150, 150],
    }
}

/// Classify a team colour by hue.
pub fn slot_for(rgb: [u8; 3]) -> Option<&'static str> {
    let (h, s, v) = hsv(rgb);
    if s < 0.3 || v < 0.3 {
        return None;
    }
    Some(match h {
        h if (170.0..=245.0).contains(&h) => "blue",
        h if (10.0..=55.0).contains(&h) => "orange",
        h if (245.0..=290.0).contains(&h) => "purple",
        h if h >= 290.0 || h < 10.0 => "pink",
        _ => return None,
    })
}

/// How long a wiped team stays down, and a second for the picture: the count
/// starts at 26 (the highest of the TEAM RESPAWNING IN numbers read in 20
/// games, and the seconds since the wipe's line plus the number shown make 26).
pub(crate) const TEAM_RESPAWN_MS: i64 = 27_000;
/// How long a line stays in the feed: it can be read that much after the banner.
const LINE_MS: i64 = 8_000;

struct Builder<'a> {
    tags: &'a ClubTags,
    players: Vec<LobbyPlayer>,
    votes: Vec<BTreeMap<String, f32>>,
    variants: Vec<BTreeMap<String, (f32, bool)>>, // name -> (weight, from scoreboard)
}

impl Builder<'_> {
    fn find(&self, name: &str, min: f32, exclude: &[usize]) -> Option<usize> {
        self.find_sim(name, min, exclude).map(|b| b.0)
    }

    fn find_sim(&self, name: &str, min: f32, exclude: &[usize]) -> Option<(usize, f32)> {
        let mut best: Option<(usize, f32)> = None;
        for (i, p) in self.players.iter().enumerate().filter(|(i, _)| !exclude.contains(i)) {
            for a in std::iter::once(&p.name).chain(p.aliases.iter()) {
                let s = name_similarity(a, name);
                if s >= min && best.map(|b| s > b.1).unwrap_or(true) {
                    best = Some((i, s));
                }
            }
        }
        best
    }

    fn add(&mut self, name: &str, slot: Option<&str>, weight: f32, scoreboard: bool, t: i64, create: bool) -> Option<usize> {
        self.add_except(name, slot, weight, scoreboard, t, create, &[])
    }

    /// `exclude`: players this name can't be (others on the same scoreboard).
    #[allow(clippy::too_many_arguments)]
    fn add_except(&mut self, name: &str, slot: Option<&str>, weight: f32, scoreboard: bool, t: i64, create: bool, exclude: &[usize]) -> Option<usize> {
        let name = if scoreboard { name } else { self.tags.behind(name) };
        let name = clean_min(name, if scoreboard { 2 } else { 3 })?;
        let min = if scoreboard { 0.72 } else { 0.6 };
        // A killfeed name in a team's colour is someone on that team: never
        // an alias of a player the board puts on another ("ZkacGn0_it_zkerp"
        // in purple isn't blue Noweb, however a junk alias of his reads). The
        // board's own name, letter for letter, is that player in any colour:
        // the colour was misread (sohsuplum in pink, Las Vegas 2026-12-04
        // 21:43, round 3, 1:22).
        let on_board = |i: usize| self.variants[i].iter().any(|(k, v)| v.1 && norm_alnum(k).eq_ignore_ascii_case(&norm_alnum(&name)));
        let other_team: Vec<usize> = match slot.filter(|_| !scoreboard) {
            Some(s) => (0..self.players.len())
                .filter(|&i| self.votes[i].iter().max_by(|a, b| a.1.partial_cmp(b.1).unwrap()).is_some_and(|(k, _)| k != s) && !on_board(i))
                .collect(),
            None => Vec::new(),
        };
        let exclude: Vec<usize> = exclude.iter().copied().chain(other_team).collect();
        let exclude = exclude.as_slice();
        // Ranked summary rows lead with RS and a club tag ("29204 510P
        // FISHCAKES"): failing the whole read, try it without leading words.
        let words: Vec<&str> = name.split_whitespace().collect();
        let mut name = name.clone();
        let found = self.find(&name, min, exclude).or_else(|| {
            // The best fit of the shorter readings, not the first: "30,5N
            // STAAF GQAIMPTUW_GHUEMG" is Gqaimptuw, not a "STAAH" read once.
            let (s, i, _) = (1..words.len())
                .map(|k| words[k..].join(" "))
                .filter(|s| s.chars().filter(|c| c.is_alphanumeric()).count() >= 5)
                .filter_map(|s| self.find_sim(&s, min, exclude).map(|(i, sim)| (s, i, sim)))
                .max_by(|a, b| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal))?;
            // Keep the name as the part that matched, not the RS and tag.
            name = s;
            Some(i)
        });
        let idx = match found {
            Some(i) => i,
            // (A club tag alone makes nobody: that name wasn't read.)
            None if create && !self.tags.alone(&name) => {
                self.players.push(LobbyPlayer { name: name.clone(), first_seen_ms: t, last_seen_ms: t, ..Default::default() });
                self.votes.push(BTreeMap::new());
                self.variants.push(BTreeMap::new());
                self.players.len() - 1
            }
            None => return None,
        };
        let p = &mut self.players[idx];
        p.first_seen_ms = p.first_seen_ms.min(t);
        p.last_seen_ms = p.last_seen_ms.max(t);
        p.confirmed |= scoreboard;
        if !p.aliases.contains(&name) {
            p.aliases.push(name.clone());
        }
        let v = self.variants[idx].entry(name).or_insert((0.0, false));
        v.0 += weight;
        v.1 |= scoreboard;
        if let Some(s) = slot {
            *self.votes[idx].entry(s.to_string()).or_insert(0.0) += weight;
        }
        Some(idx)
    }
}

/// A name cell holding only a player's "#1234" discriminator, misread
/// ("OT*8481", "T2982"): digits, at most two letters.
pub(crate) fn discriminator_only(name: &str) -> bool {
    let digits = name.chars().filter(|c| c.is_ascii_digit()).count();
    let letters = name.chars().filter(|c| c.is_alphabetic()).count();
    (3..=5).contains(&digits) && letters <= 2
}

/// The board cuts a name short where its tag starts ("YKODO" and
/// "OT*8481" for YKODO_O#8481): a killfeed spelling that is the chosen one
/// plus up to three more characters, read at least twice and at least as
/// often, is the whole name.
fn longer_ending<'a>(name: &str, reads: impl Iterator<Item = (&'a str, f32)>) -> String {
    let reads: Vec<(&str, f32)> = reads.collect();
    let w = |n: &str| reads.iter().filter(|(k, _)| *k == n).map(|(_, w)| *w).sum::<f32>();
    let up = name.to_uppercase();
    reads
        .iter()
        .filter(|(k, wk)| {
            let extra = k.chars().count().saturating_sub(name.chars().count());
            (1..=3).contains(&extra) && k.to_uppercase().starts_with(&up) && *wk >= 2.0 && *wk >= w(name) && k.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
        })
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
        .map(|(k, _)| k.to_string())
        .unwrap_or_else(|| name.to_string())
}

/// Capital I and lowercase l are one glyph in the killfeed; the board's
/// capitals can tell them apart, though it misreads both ways. Board reads of
/// the same spelling vote at each such letter: "Retsez_DihcIuza" against
/// RETSEZ_DIHCLUZA is Retsez_Dihcluza.
/// The game's team names, from the built-in HUD profile.
pub(crate) fn official_team_names() -> &'static [String] {
    static NAMES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| crate::hud::HudProfile::default_profile().def.rules.team_names)
}

/// A board name that is just a club tag in its box: opening and closing
/// brackets (OCR swaps the kinds and adds a stray mark: "(CFIJ$]", "[LRG]")
/// around 2-6 letters or digits, nothing else. Gives the tag.
pub(crate) fn tag_box_only(name: &str) -> Option<String> {
    let t = name.trim();
    let open = t.chars().next().is_some_and(|c| matches!(c, '[' | '(' | '{'));
    let close = t.chars().last().is_some_and(|c| matches!(c, ']' | ')' | '}'));
    if !open || !close || t.contains(' ') {
        return None;
    }
    let inner = norm_alnum(t);
    (2..=6).contains(&inner.chars().count()).then_some(inner)
}

/// What one board read of a name weighs, a killfeed row's being 1.
const BOARD_WEIGHT: f32 = 3.0;

/// The killfeed gives a name its small and capital letters. A letter it
/// misread ("BehhvVim", "Ritaulitb") is the board's (BELHVVIM, RITBULITB)
/// where more reads have the board's, of the killfeed and the board together:
/// a board misreads too ("TIOKIBRNMREBBLNP"). Letters that look alike in either
/// font (I, l, 1; O, 0, C; S, 5) stay as they are, except an "l" the board shows as
/// I and another killfeed read has as "i" ("WulliczVlcdnillg").
/// `reads`: every read of the name, how often, and whether the board's.
fn board_letters(kf: &str, board: &str, reads: &[(&str, f32, bool)]) -> String {
    let (k, b): (Vec<char>, Vec<char>) = (kf.chars().collect(), board.chars().collect());
    if k.len() != b.len() {
        return kf.to_string();
    }
    let look = |c: char| match c.to_ascii_uppercase() {
        'I' | 'L' | '1' | '|' => 'I',
        'O' | '0' | 'C' => 'O',
        'S' | '5' => 'S',
        'B' | '8' => 'B',
        'Z' | '2' => 'Z',
        'G' | '6' => 'G',
        c => c,
    };
    let at = |p: usize| reads.iter().filter(|r| r.0.chars().count() == k.len()).filter_map(move |r| Some((r.0.chars().nth(p)?, r.1, r.2)));
    let votes = |p: usize, c: char| at(p).filter(|r| look(r.0) == look(c)).map(|r| r.1).sum::<f32>();
    k.iter()
        .zip(&b)
        .enumerate()
        .map(|(p, (&x, &y))| {
            if x == 'l' && y == 'I' && at(p).any(|r| r.0 == 'i' && !r.2) {
                'i'
            } else if look(x) == look(y) || !x.is_ascii_alphanumeric() || !y.is_ascii_alphanumeric() || votes(p, y) <= votes(p, x) {
                x
            } else if x.is_lowercase() {
                y.to_ascii_lowercase()
            } else {
                y
            }
        })
        .collect()
}

fn settle_i_l<'a>(kf: &str, boards: impl Iterator<Item = (&'a str, f32)>) -> String {
    let k: Vec<char> = kf.chars().collect();
    let ambiguous = |c: char| matches!(c, 'I' | 'l' | '|');
    let mut votes = vec![(0.0f32, 0.0f32); k.len()];
    for (sb, w) in boards {
        let b: Vec<char> = sb.chars().collect();
        if b.len() != k.len() {
            continue;
        }
        let aligned = k.iter().zip(&b).all(|(&x, &y)| x.to_uppercase().eq(std::iter::once(y)) || (ambiguous(x) && matches!(y, 'I' | 'L')));
        if !aligned {
            continue;
        }
        for (i, &y) in b.iter().enumerate() {
            if ambiguous(k[i]) {
                match y {
                    'I' => votes[i].0 += w,
                    'L' => votes[i].1 += w,
                    _ => {}
                }
            }
        }
    }
    // The board misreads both ways ("SNUECFOADLTL" for Snuecfoaditi,
    // "RIEJUDZJ.TIPC" for rlejudzj.tipc), so it only decides where the name
    // makes one likelier: a capital I inside a word the board shows as L
    // ("DihcIuza"), and a lowercase l starting a word the board shows as I
    // ("lpGecpett" for IpGecpett).
    let starts_word = |p: usize| p == 0 || !k[p - 1].is_alphanumeric();
    k.iter()
        .enumerate()
        .zip(&votes)
        .map(|((p, &c), &(i, l))| match c {
            'I' if !starts_word(p) && l > i => 'l',
            'l' | '|' if starts_word(p) && i > l => 'I',
            _ => c,
        })
        .collect()
}

/// How alike a killfeed name must be to a player of the row's colour when
/// it read closer to someone on another team.
const TEAM_FALLBACK_SIM: f32 = 0.6;
/// How alike a name must be to a player of another team than its colour
/// says, with nobody close on that team, to be that player all the same
/// (2026-12-08: faded names 0.67-0.88 right; junk and enemies 0.55-0.60).
const WRONG_COLOUR_SIM: f32 = 0.65;

/// How long after your nameless elim popup a row with no killer read can
/// still be that elim (frames are read about every two seconds).
const KILLERLESS_ROW_MS: i64 = 4_000;

/// `frag` is what's left of `name` with its start or end cut off: a piece of
/// it (3+ letters), or 5+ of its letters in order.
fn cut_off_of(frag: &str, name: &str) -> bool {
    let f = norm_alnum(frag).to_lowercase();
    let n = norm_alnum(name).to_lowercase();
    if f.len() < 3 || f.len() >= n.len() {
        return false;
    }
    if n.contains(&f) {
        return true;
    }
    let mut it = n.chars();
    f.len() >= 5 && f.chars().all(|c| it.any(|h| h == c))
}

fn clean(name: &str) -> Option<String> {
    clean_min(name, 3)
}

/// The RS a ranked board row leads with ("25469", "*25469", "28,908"): a
/// word of digits (four or more) and punctuation, with no letters.
fn rs_word(w: &str) -> bool {
    w.chars().filter(|c| c.is_ascii_digit()).count() >= 4 && !w.chars().any(|c| c.is_alphabetic())
}

/// `clean`, keeping names down to `min` letters and digits (the board shows
/// two-letter names like "OH" whole; the killfeed's are mostly scraps).
fn clean_min(name: &str, min: usize) -> Option<String> {
    // A ranked row's RS in front of the club tag: "25469 EEP ZEAL" is
    // [JEEP] Zeal, not a player called "EEP ZEAL".
    let toks0: Vec<&str> = name.split_whitespace().collect();
    let name = if toks0.len() >= 2 && rs_word(toks0[0]) { &name[name.find(toks0[1]).unwrap_or(0)..] } else { name };
    // The board's names come without their "#1234", the kill feed and the
    // pop-ups never show it: letters and numbers at the end are the name's.
    let s = strip_tag(name).trim().trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '-').trim();
    // Drop a leading club tag glued on by OCR, e.g. "[FFOLK] Al-Nugnudato".
    let s = match s.rfind(']') {
        Some(i) => s[i + 1..].trim(),
        None => s,
    };
    // A leading club tag read as a word ("SÉÄÄI IMAZAUT", "FFOLK Al-Nugnudato").
    let toks: Vec<&str> = s.split_whitespace().collect();
    let s = if toks.len() >= 2 && toks[0].chars().count() <= 6 && toks[0].chars().all(|c| !c.is_lowercase()) && toks[1].chars().filter(|c| c.is_alphanumeric()).count() >= 3 {
        &s[s.find(toks[1]).unwrap_or(0)..]
    } else {
        s
    };
    let alnum = s.chars().filter(|c| c.is_alphanumeric()).count();
    // "CONTESTANT" fills an empty slot while a backfiller joins: not a player.
    if alnum < min || s.len() > 32 || s.eq_ignore_ascii_case("contestant") {
        return None;
    }
    Some(s.to_string())
}

/// The post-match summary greys the board; buttons and banners ("RESPAWN
/// AVAILABLE IN") can read as rows.
fn is_dim(row: &RosterRow) -> bool {
    !row.own && row.rgb.is_some_and(|c| c.iter().copied().max().unwrap_or(0) < 125)
}

/// The team a board row shows for its player.
pub(crate) fn row_slot(row: &RosterRow) -> Option<&'static str> {
    if row.own { Some(OWN_SLOT) } else if is_dim(row) { None } else { row.rgb.and_then(slot_for) }
}

/// Clean a killfeed side before resolving it: drop distance markers ("29m")
/// and your own name glued onto another player's by a neighbouring row
/// ("DadoTePE Al-Nugnudato").
fn unspill(raw: &str, player: &str) -> String {
    let toks: Vec<&str> = raw
        .split_whitespace()
        .filter(|t| !crate::text::is_distance(t))
        .collect();
    if toks.len() >= 2 && !player.trim().is_empty() {
        let mine = |t: &&str| name_similarity(t, player) >= 0.8;
        let others = toks.iter().filter(|t| !mine(t) && t.chars().filter(|c| c.is_alphanumeric()).count() >= 3).count();
        if others >= 1 && toks.iter().any(mine) {
            return toks.into_iter().filter(|t| !mine(t)).collect::<Vec<_>>().join(" ");
        }
    }
    toks.join(" ")
}

/// What a team had when it was last read, on the list on screen or on a TAB
/// board: the list goes on after the last board, but may be unreadable before.
/// Both in one picture: the list, whose reads are checked against each other;
/// a board's one read has to follow from them (1 in 25 of its amounts is
/// misread, "78,500" for 18,500).
pub(crate) fn last_cash(m: &Match, slot: &str) -> Option<i64> {
    let board = m.roster_reads.iter().max_by_key(|r| r.t_ms).and_then(|r| {
        let team = r.teams.iter().find(|t| t.rgb.and_then(slot_for) == Some(slot))?;
        Some((r.t_ms, team.cash?)).filter(|&(t, cash)| m.cash.leads_to(slot, t, cash))
    });
    board.into_iter().chain(m.cash.last(slot)).max_by_key(|x| x.0).map(|x| x.1)
}

/// Rebuild `m.lobby` and the resolved fields of kills/events from raw reads.
#[cfg(test)]
pub fn rebuild(m: &mut Match, player_name: &str) {
    let tags = ClubTags::of(std::slice::from_ref(m), player_name);
    rebuild_in(m, player_name, false, &tags);
}

/// `rebuild`, knowing whether the mode has no revives (Team Deathmatch:
/// the eliminated only respawn, so nobody goes down twice in seconds).
/// `tags`: the club tags worn in the game.
/// Returns the player each pop-up header read (`popup_heads`) names.
pub fn rebuild_in(m: &mut Match, player_name: &str, no_revives: bool, tags: &ClubTags) -> Vec<Option<String>> {
    for k in m.kills.iter_mut() {
        k.killer_raw = unspill(&k.killer_raw, player_name);
        k.victim_raw = unspill(&k.victim_raw, player_name);
    }
    let mut b = Builder { tags, players: Vec::new(), votes: Vec::new(), variants: Vec::new() };

    // 1. Scoreboard rows define the roster (clean, full names).
    let mut reads = m.roster_reads.clone();
    reads.sort_by_key(|r| r.t_ms);
    let mut build_votes: Vec<(usize, char)> = Vec::new();
    let mut drawn: Vec<(usize, String)> = Vec::new();
    // The row reader can take part of a name for a club tag: the first part
    // of "EKIN_THE" (the underscore read as a gap), or a short name that it
    // left with only its "#8481" ("OT*8481" behind "YKODO"). Other reads of
    // the same player (the full-screen read, the killfeed) settle it.
    let whole_names: Vec<String> = reads
        .iter()
        .flat_map(|r| r.rows.iter())
        .filter(|row| row.tag.is_none())
        .map(|row| row.name.clone())
        .chain(m.kills.iter().flat_map(|k| [k.killer_raw.clone(), k.victim_raw.clone()]))
        .collect();
    for r in &mut reads {
        for row in &mut r.rows {
            let Some(tg) = row.tag.clone() else { continue };
            // Only a name with a separator where the reader cut it ("EKIN_THE"):
            // "NYPLS DEE" is a real tag read glued on.
            let joined = fold_confusables(&format!("{}{}", norm_alnum(&tg), norm_alnum(&row.name)));
            let cut_at_separator = |w: &str| {
                let n = norm_alnum(&tg).chars().count();
                let mut seen = 0;
                let mut it = w.chars().peekable();
                while let Some(c) = it.next() {
                    if c.is_alphanumeric() {
                        seen += 1;
                        if seen == n {
                            return it.peek().is_some_and(|c| matches!(c, '_' | '-' | '.'));
                        }
                    }
                }
                false
            };
            if let Some(w) = whole_names.iter().filter(|w| !w.trim().contains(' ')).filter_map(|w| clean(w)).find(|w| fold_confusables(&norm_alnum(w)) == joined && cut_at_separator(w)) {
                // In the board's own spelling, with the name's separator.
                let sep = w.chars().filter(|c| !c.is_alphanumeric()).next().unwrap_or('_');
                row.name = format!("{tg}{sep}{}", row.name);
                row.tag = None;
            } else if discriminator_only(&row.name) && tg.chars().filter(|c| c.is_alphabetic()).count() >= 3 {
                row.name = tg;
                row.tag = None;
            }
        }
    }
    // The same on the full-screen read, which keeps no tag apart: the
    // underscores of "NMUKA_TAUN_VIBN#0076" read as gaps ("NMUKA TAUN
    // VIBNR0076"), and its first word then passes for a club tag (Skyway
    // 2026-12-04 20:57, 3:35: "Taun Vibnr0043"). The kill feed shows the name
    // whole ("Nmuka_taun_vibn"): a board name that is that name's words, cut
    // where its separators are, plus at most its "#0076", is that name.
    for r in &mut reads {
        for row in &mut r.rows {
            if row.tag.is_some() || row.name.split_whitespace().count() < 2 {
                continue;
            }
            let joined = fold_confusables(&norm_alnum(&row.name));
            let first = fold_confusables(&norm_alnum(row.name.split_whitespace().next().unwrap_or_default()));
            let whole = whole_names.iter().filter(|w| !w.trim().contains(' ')).filter_map(|w| clean(w)).find(|w| {
                let f = fold_confusables(&norm_alnum(w));
                let head = w.split(['_', '-', '.']).next().map(|h| fold_confusables(&norm_alnum(h))).unwrap_or_default();
                let rest = joined.strip_prefix(f.as_str());
                w.contains(['_', '-', '.']) && head == first && rest.is_some_and(|x| x.is_empty() || (x.len() <= 6 && x.chars().filter(|c| c.is_ascii_digit() || *c == 'O' || *c == 'I').count() >= 3))
            });
            if let Some(w) = whole {
                row.name = w.to_uppercase();
            }
        }
    }
    // A row read as only its club tag box ("LRG", the name missed) is the
    // player another read showed behind that tag.
    let mut tag_names: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for row in reads.iter().flat_map(|r| r.rows.iter()) {
        if let (Some(tg), Some(n)) = (&row.tag, clean(&row.name)) {
            let v = tag_names.entry(tg.clone()).or_default();
            // "GLURMOO" (a name read in parts) and "USAKP_GLURMOO" are one
            // name: keep the longer.
            let (a, bn) = (norm_alnum(&n), n.clone());
            let same = |x: &String| {
                let nx = norm_alnum(x);
                nx == a || (a.len().min(nx.len()) >= 4 && (nx.contains(&a) || a.contains(&nx))) || name_similarity(x, &bn) >= 0.72
            };
            match v.iter().position(same) {
                Some(i) if norm_alnum(&v[i]).len() < a.len() => v[i] = n,
                Some(_) => {}
                None => v.push(n),
            }
        }
    }
    // OCR also clips the box's ends ("TIR" for "9T1RB"): a short name that is
    // the middle of exactly one tag (1/I and 0/O alike).
    let fold = |s: &str| norm_alnum(s).to_uppercase().replace('1', "I").replace('0', "O");
    let behind_tag = |name: &str| -> Option<String> {
        if let Some(v) = tag_names.get(&norm_alnum(name).to_uppercase()) {
            return (v.len() == 1).then(|| v[0].clone());
        }
        let n = fold(name);
        if !(3..=5).contains(&n.len()) {
            return None;
        }
        let hits: Vec<&Vec<String>> = tag_names.iter().filter(|(t, _)| t.len() > n.len() && t.len() - n.len() <= 2 && fold(t).contains(&n)).map(|(_, v)| v).collect();
        (hits.len() == 1 && hits[0].len() == 1).then(|| hits[0][0].clone())
    };
    for r in &mut reads {
        // The players this board shows behind their tag: another row of it
        // with that tag's letters is someone else, called that.
        let tagged: Vec<(String, bool)> = r.rows.iter().filter(|x| x.tag.is_some()).filter_map(|x| clean(&x.name).map(|n| (n, x.cells))).collect();
        for row in &mut r.rows {
            // A row read as only its club tag box, brackets and all ("(CFIJ$]"
            // for [CFIJ] Jjjdahok130jjJ, Galaxy ranked 2026-12-02): the name
            // wasn't read. It's the player behind that tag if another read
            // shows one, else nobody (never a player called CFIJ).
            if row.tag.is_none() {
                if let Some(tg) = tag_box_only(&row.name) {
                    row.name = behind_tag(&tg).unwrap_or_default();
                    row.tag = Some(tg);
                    continue;
                }
            }
            if row.tag.is_none() && !tags.is_player(&row.name) {
                if let Some(n) = behind_tag(&row.name).filter(|n| !tagged.iter().any(|(t, cells)| *cells == row.cells && name_similarity(t, n) >= 0.72)) {
                    row.tag = Some(norm_alnum(&row.name).to_uppercase());
                    row.name = n;
                } else if !row.own && tags.alone(&row.name) {
                    row.tag = Some(norm_alnum(&row.name).to_uppercase());
                    row.name.clear();
                }
            }
        }
    }
    // Your own row is always you, however its name reads ("28,043.1_AL-NUGNUDA-TO").
    let me_idx = if player_name.trim().is_empty() { None } else { b.add(player_name, Some(OWN_SLOT), 5.0, true, m.started_ms, true) };
    for r in &reads {
        // The post-match summary (the board greyed out) has no revives
        // column, so its deaths are read as revives. It's the final word on
        // the rest, except objective, which it counts differently.
        let greyed = r.rows.iter().filter(|x| !x.own && x.rgb.is_some()).fold((0, 0), |(d, n), x| {
            (d + x.rgb.is_some_and(|c| c.iter().copied().max().unwrap_or(0) < 125) as usize, n + 1)
        });
        let summary = m.ended_ms.is_some_and(|e| r.t_ms > e) && greyed.1 > 0 && greyed.0 * 2 > greyed.1;
        // Two rows on one scoreboard are two people (ZtilludLamt and Ztilluw).
        // (A read can hold the same row twice, from the full-screen read and
        // the row-by-row read: only rows of one reader are different people.)
        let mut on_board: Vec<(usize, bool)> = Vec::new();
        for row in &r.rows {
            // A dim row still updates stats, but doesn't add anyone or vote for a team.
            let dim = is_dim(row);
            let slot = row_slot(row);
            let found = match me_idx.filter(|_| row.own) {
                Some(i) => {
                    let p = &mut b.players[i];
                    p.first_seen_ms = p.first_seen_ms.min(r.t_ms);
                    p.last_seen_ms = p.last_seen_ms.max(r.t_ms);
                    Some(i)
                }
                // Every board row has its team's colour (yours is white): text
                // off another screen ("YIKES", "SPACE NEXT SCOREBOARD") has none
                // and adds nobody.
                None => {
                    let others: Vec<usize> = on_board.iter().filter(|(_, c)| *c == row.cells).map(|(i, _)| *i).collect();
                    b.add_except(&row.name, slot, BOARD_WEIGHT, true, r.t_ms, !dim && (row.own || row.rgb.is_some()), &others)
                }
            };
            if let Some(i) = found {
                on_board.push((i, row.cells));
                // Latest value of each field across reads (single reads are often partial).
                let mut st = b.players[i].stats.clone().unwrap_or_default();
                // Read cell by cell, the numbers are already in their columns.
                let summary = summary && !row.cells;
                for f in ["elims", "assists", "deaths", "revives", "combat", "support", "objective"] {
                    let read = match (summary, f) {
                        (true, "deaths") => row.stats.get("revives"),
                        (true, "revives") => None,
                        _ => row.stats.get(f),
                    };
                    if let Some(v) = read {
                        // Two numbers read as one ("11 10" as 1110).
                        let counting = matches!(f, "elims" | "assists" | "deaths" | "revives");
                        // Points only go up; a lower read lost a digit (C856 for C3856).
                        let lower = !counting && st.get(f).is_some_and(|cur| v < cur);
                        if (counting && v > 99) || lower || (summary && f == "objective" && st.get(f).is_some()) {
                            continue;
                        }
                        st.set(f, v);
                    }
                }
                b.players[i].stats = Some(st);
                if let Some(c) = row.build {
                    build_votes.push((i, c));
                }
                drawn.extend(row.drawn.iter().map(|d| (i, d.clone())));
                if let Some(tg) = &row.tag {
                    if !b.players[i].tags.contains(tg) {
                        b.players[i].tags.push(tg.clone());
                    }
                }
                if row.own {
                    b.players[i].is_player = true;
                }
            }
        }
    }
    for i in 0..b.players.len() {
        let best = ['L', 'M', 'H'].into_iter().map(|c| (build_votes.iter().filter(|v| v.0 == i && v.1 == c).count(), c)).max();
        b.players[i].build = best.filter(|(n, _)| *n > 0).map(|(_, c)| c);
    }
    // 2. The player always exists, on the own team.
    if !player_name.trim().is_empty() {
        if let Some(i) = b.add(player_name, Some(OWN_SLOT), 5.0, true, m.started_ms, true) {
            b.players[i].is_player = true;
        }
    }
    // Team labels from the scoreboard: killfeed rows naming two teams are
    // team-wipe announcements, not kills.
    let team_labels: Vec<(String, Option<&'static str>)> = reads
        .iter()
        .flat_map(|r| r.teams.iter())
        .filter_map(|t| t.name.clone().map(|n| (n, t.rgb.and_then(slot_for))))
        // Every team is "The ...": a label that isn't (a player's name read
        // beside the board, "Zenzol") would turn their rows into wipes.
        .filter(|(n, _)| {
            let u = n.trim().to_uppercase();
            u.starts_with("THE ") || u.starts_with("TE ")
        })
        .collect();
    let is_team_name = |s: &str| -> Option<Option<&'static str>> {
        let u = s.to_uppercase();
        // The killfeed's team rows drop "The" and clip words ("Hi Notes").
        let bare = |n: &str| {
            let t = n.trim();
            t.get(..4).filter(|p| p.eq_ignore_ascii_case("THE ")).map(|_| t[4..].to_string()).unwrap_or_else(|| t.to_string())
        };
        // The label most like it: two teams' names share letters ("The Lers",
        // read for The Steamrollers, is close to The Jet Setters). Two teams'
        // about as close: not told by the name (its colour may).
        let mut like: Vec<(f32, Option<&'static str>)> = team_labels
            .iter()
            .filter_map(|(n, slot)| {
                let short = if s.chars().filter(|c| c.is_alphabetic()).count() >= 5 { name_similarity(&bare(n), s) } else { 0.0 };
                let whole = name_similarity(n, s);
                (whole >= 0.6 || short >= 0.75).then_some((whole.max(short), *slot))
            })
            .collect();
        like.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        if let Some(&(best, slot)) = like.first() {
            let told = !like.iter().any(|&(l, other)| other != slot && best - l < 0.05);
            return Some(slot.filter(|_| told));
        }
        if u.starts_with("THE ") || u.starts_with("TE ") || u.starts_with("HE ") {
            return Some(None);
        }
        None
    };
    // Raw reads are never modified or removed here: only derived flags, so
    // every rebuild sees the same evidence.
    // Someone on the scoreboard (or you): a side naming them is a player.
    let board: Vec<String> = reads.iter().flat_map(|r| r.rows.iter()).map(|r| r.name.split('#').next().unwrap_or("").to_string()).chain(std::iter::once(player_name.to_string())).filter(|n| !n.trim().is_empty()).collect();
    let on_board = |s: &str| board.iter().any(|n| name_similarity(n, s) >= 0.75);
    let mut team_wipes: Vec<(i64, Option<String>, Option<String>)> = Vec::new();
    for k in &mut m.kills {
        k.team_wipe = false;
        k.duplicate = false;
        // A wipe row read only in part ("The Kingfish > The"): one side a
        // team, the other no one on the board.
        let half = |a: &str, b: &str| is_team_name(a).is_some() && !on_board(b);
        let sides = match (is_team_name(&k.killer_raw), is_team_name(&k.victim_raw)) {
            (Some(ks), Some(vs)) => Some((ks, vs)),
            (Some(ks), None) if half(&k.killer_raw, &k.victim_raw) => Some((ks, None)),
            (None, Some(vs)) if half(&k.victim_raw, &k.killer_raw) => Some((None, vs)),
            _ => None,
        };
        if let Some((ks, vs)) = sides {
            let by = ks.map(String::from).or_else(|| k.killer_rgb.and_then(slot_for).map(String::from));
            let team = vs.map(String::from).or_else(|| k.victim_rgb.and_then(slot_for).map(String::from));
            team_wipes.push((k.t_ms, team, by));
            k.team_wipe = true;
        }
    }

    // 3. Killfeed names (lower confidence): attach to known players or add.
    let mut kills: Vec<KillRec> = m.kills.iter().filter(|k| !k.team_wipe).cloned().collect();
    kills.sort_by_key(|k| k.t_ms);
    // A killfeed name that is only a club tag ("LRG" for "[LRG] Usakp_Glurm00")
    // is the one player the scoreboard showed with that tag.
    let tag_owner = |b: &Builder, raw: &str| -> Option<usize> {
        let n = norm_alnum(raw).to_uppercase();
        // A player the board shows under that very name goes first.
        if n.len() < 3 || b.players.iter().any(|p| p.confirmed && norm_alnum(&p.name).to_uppercase() == n) {
            return None;
        }
        // The brackets read as I or L ("IFFOLKI").
        let inner = n.strip_prefix(['I', 'L']).and_then(|s| s.strip_suffix(['I', 'L'])).filter(|s| s.len() >= 3);
        let owners: Vec<usize> = (0..b.players.len()).filter(|&i| b.players[i].tags.iter().any(|t| *t == n || Some(t.as_str()) == inner)).collect();
        (owners.len() == 1).then(|| owners[0])
    };
    for k in &kills {
        let ks = k.killer_rgb.and_then(slot_for);
        let vs = k.victim_rgb.and_then(slot_for);
        for (raw, slot) in [(&k.killer_raw, ks), (&k.victim_raw, vs)] {
            if let Some(i) = tag_owner(&b, raw) {
                if !b.players[i].aliases.contains(raw) {
                    b.players[i].aliases.push(raw.clone());
                }
                continue;
            }
            b.add(raw, slot, 1.0, false, k.t_ms, true);
        }
    }
    // 4. Chat names only attach to people we know.
    for c in &m.chat {
        b.add(&c.name_raw, None, 0.5, false, c.t_ms, true);
    }

    // Display names and teams.
    for i in 0..b.players.len() {
        let vars = &b.variants[i];
        // A board spelling the killfeed agrees with beats one with a club
        // tag glued on ("LUHIIXIAPMACUN" read as "ËOXLAPMACUN").
        // Its end alone may be the name, after a tag the board glued on.
        let tail = |k: &str, sb: &str| {
            let n = k.chars().count();
            let c = sb.chars().count();
            n >= 5 && c > n && name_similarity(k, &sb.chars().skip(c - n).collect::<String>()) >= 0.85
        };
        let backed = |sb: &str| vars.iter().any(|(k, v)| !v.1 && k.chars().count() >= 4 && (name_similarity(k, sb) >= 0.85 || tail(k, sb)));
        let best_sb = vars
            .iter()
            .filter(|(_, v)| v.1)
            // Names have no spaces: one with a space ran into something
            // ("ZXAUKWECDIAZ Al-N").
            // Then fewer scraps ("Z_C_UL_VUKC" against "ZCULVUKCYUZPIOR").
            .max_by(|a, b| {
                let scraps = |k: &str| k.split(|c: char| c == '_' || c == ' ').filter(|p| p.chars().count() <= 2).count();
                (!a.0.trim().contains(' '), backed(a.0), a.1.0, std::cmp::Reverse(scraps(a.0))).partial_cmp(&(!b.0.trim().contains(' '), backed(b.0), b.1.0, std::cmp::Reverse(scraps(b.0)))).unwrap()
            })
            .map(|(k, _)| k.clone());
        let best_any = vars.iter().filter(|(k, _)| !tags.alone(k)).max_by(|a, b| a.1.0.partial_cmp(&b.1.0).unwrap()).map(|(k, _)| k.clone());
        let mut display = best_sb.clone().or(best_any).unwrap_or_else(|| b.players[i].name.clone());
        // Prefer the killfeed's mixed-case spelling when it matches exactly.
        if let Some(sb) = &best_sb {
            if let Some((k, _)) = vars
                .iter()
                // Names have no spaces: a killfeed read with one is two names
                // run together ("UERWMOHR WiggvBhu").
                .filter(|(k, _)| !k.trim().contains(' ') || sb.contains(' '))
                // Only characters a name can have ("RoghUboDuehn•u" is a
                // misread), and a plain spelling beats one with an accent
                // OCR put in ("ErztarhádTurdla" against "ErztarhadTurdla").
                .filter(|(k, _)| k.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ' ')))
                // The end of the name alone only from a spelling read twice
                // or a long one: one read of "anine" doesn't rename LIL_NURIRA.
                .filter(|(k, v)| !v.1 && k.chars().any(|c| c.is_lowercase()) && ((k.chars().count() + 1 >= sb.chars().count() && name_similarity(k, sb) >= 0.85) || ((v.0 >= 2.0 || norm_alnum(k).len() >= 6) && tail(k, sb))))
                // A spelling of the whole name beats one of its end
                // ("anine" for LIL_NURIRA).
                // Then the spelling closest to the board's (the killfeed is
                // read two ways and misspells more than the board does), then
                // the most read.
                .max_by(|a, b| {
                    let whole = |k: &str| k.chars().count() + 1 >= sb.chars().count() && name_similarity(k, sb) >= 0.85;
                    // In tiers: a misspelling ("Rcepliu_Bqapk") against the
                    // board's own spelling, not a hair's difference.
                    let close = |k: &str| match name_similarity(k, sb) {
                        x if x >= 0.965 => 2,
                        x if x >= 0.9 => 1,
                        _ => 0,
                    };
                    (a.0.is_ascii(), whole(a.0), close(a.0)).cmp(&(b.0.is_ascii(), whole(b.0), close(b.0))).then(a.1.0.partial_cmp(&b.1.0).unwrap())
                })
            {
                // One vote a picture, the board's and the killfeed's alike.
                let mut reads: Vec<(&str, f32, bool)> = vars.iter().filter(|(_, v)| v.1).map(|(k, v)| (k.as_str(), v.0 / BOARD_WEIGHT, true)).collect();
                for x in &kills {
                    for (s, raw) in [&x.killer_raw, &x.victim_raw].into_iter().enumerate() {
                        if !clean(raw).is_some_and(|n| vars.get(&n).is_some_and(|v| !v.1)) {
                            continue;
                        }
                        if x.reads.is_empty() {
                            reads.push((raw, 1.0, false));
                        }
                        reads.extend(x.reads.iter().map(|p| (p[s].as_str(), 1.0, false)));
                    }
                }
                let spelt = board_letters(k, sb, &reads);
                display = settle_i_l(&spelt, vars.iter().filter(|(_, v)| v.1).map(|(sb, v)| (sb.as_str(), v.0)));
                display = longer_ending(&display, vars.iter().filter(|(_, v)| !v.1).map(|(k, v)| (k.as_str(), v.0)));
            }
        }
        // Also when the board's spelling stands alone ("COL" from older reads
        // that cut POLH92's "T45" off as a tag; the killfeed has Polh92).
        if display.chars().all(|c| !c.is_lowercase()) {
            display = longer_ending(&display, vars.iter().filter(|(_, v)| !v.1).map(|(k, v)| (k.as_str(), v.0)));
        }
        // Its look-alike letters as the board draws them, which OCR can't tell.
        let as_drawn: Vec<String> = drawn.iter().filter(|d| d.0 == i).map(|d| d.1.clone()).collect();
        display = crate::drawn::settle(&display, &as_drawn, &vars.iter().filter(|(_, v)| !v.1).map(|(k, _)| k.as_str()).collect::<Vec<_>>());
        if b.players[i].is_player && !player_name.trim().is_empty() {
            display = clean(player_name).unwrap_or(display);
        }
        b.players[i].name = display;
        let team = b.votes[i].iter().max_by(|a, b| a.1.partial_cmp(b.1).unwrap()).map(|(k, _)| k.clone());
        b.players[i].team = if b.players[i].is_player { Some(OWN_SLOT.into()) } else { team };
    }
    // Merge killfeed-only ghosts into confirmed players when they're close
    // (e.g. a truncated "Lahc" next to "Lahcf_4"), on the ghost's own team
    // when its colour gives one: an orange "Iceman" is no pink ImaZaut, and
    // as his alias it would name him in every orange row (2026-12-08; the
    // junk aliases COMB, bombflat, Luni came this way).
    let confirmed_any = b.players.iter().any(|p| p.confirmed && !p.is_player);
    if confirmed_any {
        let mut keep = vec![true; b.players.len()];
        for i in 0..b.players.len() {
            if b.players[i].confirmed {
                continue;
            }
            let ki = norm_alnum(&b.players[i].name);
            let same_team = |j: usize| b.players[i].team.is_none() || b.players[j].team == b.players[i].team;
            let target = (0..b.players.len()).filter(|&j| j != i && b.players[j].confirmed && same_team(j)).find(|&j| {
                let kj = norm_alnum(&b.players[j].name);
                (ki.len() >= 4 && (kj.starts_with(&ki) || kj.ends_with(&ki))) || name_similarity(&b.players[i].name, &b.players[j].name) >= 0.5
            });
            if let Some(j) = target {
                let aliases = b.players[i].aliases.clone();
                let (fs, ls) = (b.players[i].first_seen_ms, b.players[i].last_seen_ms);
                let pj = &mut b.players[j];
                pj.aliases.extend(aliases);
                pj.first_seen_ms = pj.first_seen_ms.min(fs);
                pj.last_seen_ms = pj.last_seen_ms.max(ls);
                keep[i] = false;
            }
        }
        let mut it = keep.iter();
        b.players.retain(|_| *it.next().unwrap());
    }
    let mut players = b.players;

    // Every team has the same size. When OCR splits one player into several
    // names, a team shows too many: keep the names seen in the most scoreboard
    // reads and fold the rest into their closest match. More reads -> more
    // reliable roster.
    let present_in = |p: &LobbyPlayer| reads.iter().filter(|r| r.rows.iter().any(|row| p.aliases.iter().any(|a| name_similarity(a, &row.name) >= 0.72))).count();
    let expected_size = {
        let mut per_slot: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for r in &reads {
            let mut c: BTreeMap<String, usize> = BTreeMap::new();
            for row in &r.rows {
                if let Some(s) = row_slot(row) {
                    *c.entry(s.to_string()).or_default() += 1;
                }
            }
            for (k, v) in c {
                per_slot.entry(k).or_default().push(v);
            }
        }
        per_slot
            .values_mut()
            .map(|v| {
                v.sort();
                v[v.len() / 2]
            })
            .max()
            .unwrap_or(0)
    };
    if expected_size >= 2 {
        let slots: Vec<String> = players.iter().filter_map(|p| p.team.clone()).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        for slot in slots {
            let mut members: Vec<(usize, usize)> = players
                .iter()
                .enumerate()
                .filter(|(_, p)| p.team.as_deref() == Some(slot.as_str()) && (p.confirmed || p.is_player))
                .map(|(i, p)| (i, if p.is_player { usize::MAX } else { present_in(p) }))
                .collect();
            if members.len() <= expected_size {
                continue;
            }
            // A name that is a piece of a teammate's ("Zecr" of YefZecr, its
            // first letters unread on some boards: 2026-12-05 19:29, R1) is
            // looked at last: it may be that teammate, however often seen.
            let piece = |i: usize| !players[i].is_player && members.iter().any(|&(k, _)| k != i && cut_off_of(&players[i].name, &players[k].name));
            let pieces: Vec<usize> = members.iter().map(|m| m.0).filter(|&i| piece(i)).collect();
            members.sort_by_key(|&(i, seen)| (pieces.contains(&i), std::cmp::Reverse(seen)));
            // Quick Cash has leavers and backfillers, so a team can really
            // have had more players than fit at once. An OCR split of one
            // player never shows on the same scoreboard as that player, and
            // looks like their name; a substitute fails one or the other.
            // (Two rows: one row alone can look like both, "EFZECR".)
            let rows_in = |p: &LobbyPlayer, r: &RosterRead, cells: bool| -> Vec<usize> { (0..r.rows.len()).filter(|&n| r.rows[n].cells == cells && p.aliases.iter().any(|a| name_similarity(a, &r.rows[n].name) >= 0.72)).collect() };
            let together = |a: &LobbyPlayer, b: &LobbyPlayer| {
                reads.iter().any(|r| {
                    [false, true].into_iter().any(|c| {
                        let theirs = rows_in(b, r, c);
                        rows_in(a, r, c).iter().any(|n| theirs.iter().any(|o| o != n))
                    })
                })
            };
            let feed_rows = |p: &LobbyPlayer| {
                m.kills
                    .iter()
                    .filter(|k| [&k.killer_raw, &k.victim_raw].iter().any(|s| p.aliases.iter().any(|a| name_similarity(a, s) >= 0.85)))
                    .count()
            };
            // One player's row read under two names a few seconds apart shows
            // the same E/A/D/R ("STAAH", a club tag read as the name, and
            // GQAIMPTUW_GHUEMG): the same person, however unlike the names.
            let rows_of = |p: &LobbyPlayer| -> Vec<(i64, [i64; 4])> {
                reads
                    .iter()
                    .flat_map(|r| r.rows.iter().map(move |row| (r.t_ms, row)))
                    .filter(|(_, row)| p.aliases.iter().any(|a| name_similarity(a, &row.name) >= 0.72))
                    .filter_map(|(t, row)| Some((t, [row.stats.get("elims")?, row.stats.get("assists")?, row.stats.get("deaths")?, row.stats.get("revives")?])))
                    .filter(|(_, v)| v.iter().sum::<i64>() >= 3)
                    .collect()
            };
            let same_stats = |a: &LobbyPlayer, b: &LobbyPlayer| {
                let rb = rows_of(b);
                rows_of(a).iter().any(|(ta, va)| rb.iter().any(|(tb, vb)| (ta - tb).abs() <= 10_000 && va == vb))
            };
            let mut kept: Vec<usize> = members[..expected_size].iter().map(|m| m.0).collect();
            let extra: Vec<(usize, usize)> = members[expected_size..].to_vec();
            for &(x, seen) in &extra {
                let target = kept
                    .iter()
                    .copied()
                    .filter(|&k| !players[k].is_player)
                    .filter(|&k| !together(&players[x], &players[k]))
                    // A club tag read glued on in front, with a space ("NYPLS
                    // DEE" for DEE): its last word is the name.
                    .map(|k| {
                        let last_word = players[x].aliases.iter().any(|al| al.split_whitespace().count() >= 2 && al.split_whitespace().last().is_some_and(|w| norm_alnum(w) == norm_alnum(&players[k].name)));
                        (k, if last_word || same_stats(&players[x], &players[k]) { 1.0 } else { players[x].aliases.iter().map(|al| name_similarity(al, &players[k].name)).fold(0.0f32, f32::max) })
                    })
                    .filter(|(_, sim)| *sim >= 0.45)
                    .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
                    .map(|(k, _)| k);
                match target {
                    Some(t) => {
                        let aliases = players[x].aliases.clone();
                        players[t].aliases.extend(aliases);
                    }
                    // A teammate's club tag read as a name ("STAAH"): the
                    // same word sits in front of another of the team's names
                    // ("30,5N STAAF GQAIMPTUW_GHUEMG"). Nobody.
                    None if reads.iter().flat_map(|r| r.rows.iter()).any(|row| {
                        let ws: Vec<&str> = row.name.split_whitespace().collect();
                        ws.len() >= 2
                            && ws[..ws.len() - 1].iter().any(|w| norm_alnum(w).len() >= 3 && name_similarity(w, &players[x].name) >= 0.8)
                            && kept.iter().any(|&k| std::iter::once(&players[k].name).chain(players[k].aliases.iter()).any(|a| name_similarity(a, ws[ws.len() - 1]) >= 0.85))
                    }) => {}
                    // A different person: a leaver or backfiller (seen on 2+
                    // scoreboards, or on one and in killfeed rows: a late
                    // backfiller may only make one board read).
                    None if seen >= 2 || (seen >= 1 && feed_rows(&players[x]) >= 2) => {
                        kept.push(x);
                        continue;
                    }
                    None => {}
                }
                players[x].team = None;
                players[x].confirmed = false;
                players[x].name.clear();
            }
        }
        players.retain(|p| !p.name.is_empty());
    }
    // Team labels ("The Jet Setters") leaking in from killfeed wipe rows.
    players.retain(|p| p.confirmed || p.is_player || is_team_name(&p.name).is_none());

    // Once the scoreboard shows full teams, killfeed-only names on those teams
    // are misreads (club tags, fragments): drop them from the roster.
    // (The usual team size, not the largest: leavers and backfillers can
    // push one team past it.)
    let team_size = expected_size;
    if team_size >= 2 {
        let full: Vec<String> = {
            let mut counts: BTreeMap<String, usize> = BTreeMap::new();
            for p in players.iter().filter(|p| p.confirmed) {
                if let Some(t) = &p.team {
                    *counts.entry(t.clone()).or_default() += 1;
                }
            }
            counts.into_iter().filter(|(_, n)| *n >= team_size).map(|(t, _)| t).collect()
        };
        players.retain(|p| p.confirmed || p.is_player || p.team.as_ref().map(|t| !full.contains(t)).unwrap_or(false));
        // A team the board never showed in full (OCR keeps missing one row):
        // its open places go to killfeed names, but a team has `team_size`
        // players. Fragments of one name are that name ("hv_hum" in
        // "Kcukg_hv_hut"), and a name read only once is a misread, not a
        // player; its rows are left for the scoreboard to sort out.
        let sightings = |p: &LobbyPlayer| {
            m.kills.iter().filter(|k| [&k.killer_raw, &k.victim_raw].iter().any(|s| p.aliases.iter().any(|a| name_similarity(a, s) >= 0.85))).count()
        };
        let slots: Vec<String> = players.iter().filter_map(|p| p.team.clone()).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        let mut drop = vec![false; players.len()];
        for slot in slots {
            let confirmed = players.iter().filter(|p| p.team.as_deref() == Some(slot.as_str()) && (p.confirmed || p.is_player)).count();
            let mut ghosts: Vec<(usize, usize)> = players
                .iter()
                .enumerate()
                .filter(|(_, p)| p.team.as_deref() == Some(slot.as_str()) && !p.confirmed && !p.is_player)
                .map(|(i, p)| (i, sightings(p)))
                .collect();
            if ghosts.is_empty() {
                continue;
            }
            ghosts.sort_by(|a, b| b.1.cmp(&a.1));
            let mut kept: Vec<usize> = Vec::new();
            for &(i, seen) in &ghosts {
                let low = |s: &str| norm_alnum(s).to_lowercase();
                let gi = low(&players[i].name);
                let part_of = kept.iter().copied().find(|&k| {
                    let gk = low(&players[k].name);
                    gi.chars().count() >= 4 && (gk.contains(&gi) || name_similarity(&players[i].name, &players[k].name) >= 0.6 || {
                        // A fragment with one letter misread: most of it
                        // inside the longer name, in order.
                        let mut it = gk.chars();
                        gi.chars().filter(|c| it.any(|h| h == *c)).count() + 1 >= gi.chars().count()
                    })
                });
                if let Some(k) = part_of {
                    let al = players[i].aliases.clone();
                    players[k].aliases.extend(al);
                    drop[i] = true;
                } else if seen >= 2 && confirmed + kept.len() < team_size {
                    kept.push(i);
                } else {
                    drop[i] = true;
                }
            }
        }
        let mut it = drop.iter();
        players.retain(|_| !*it.next().unwrap());
    }

    // A name cut short ("COL", from reads that took POLH92's "T45" for a
    // tag) whose whole spelling both the killfeed and the board read
    // ("Polh92", "POLH92"), once players were folded together.
    for p in players.iter_mut().filter(|p| !p.is_player) {
        let up = p.name.to_uppercase();
        let whole = p
            .aliases
            .iter()
            .filter(|a| {
                let extra = a.chars().count().saturating_sub(p.name.chars().count());
                (1..=3).contains(&extra) && a.chars().any(|c| c.is_lowercase()) && a.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.')) && a.to_uppercase().starts_with(&up) && p.aliases.iter().any(|b| *b == a.to_uppercase())
            })
            .max_by_key(|a| a.chars().count())
            .cloned();
        if let Some(w) = whole {
            p.name = w;
        }
    }

    // A spelling with a club tag glued on in front ("R0hpMpvnu") is no reason
    // to take a read of the tag alone for him: a clubmate's tag starts it as
    // well ("ROHNT" of [ROHNT] OZKEBA, Fortune 2026-12-05 13:09 R1 8:16).
    let tag_alone = |alias: &str, name: &str, read: &str| {
        let (a, n) = (norm_alnum(alias).to_lowercase(), norm_alnum(name).to_lowercase());
        a.strip_suffix(n.as_str()).is_some_and(|tag| tag.chars().count() >= 2 && norm_alnum(read).chars().count() <= tag.chars().count() + 1)
    };
    let resolve = |raw: &str, players: &[LobbyPlayer]| -> Option<usize> {
        // Just a club tag: the one player wearing it, if nobody on the board
        // is called that.
        let as_tag = norm_alnum(raw).to_uppercase();
        if (3..=5).contains(&as_tag.len()) && !players.iter().any(|p| p.confirmed && norm_alnum(&p.name).to_uppercase() == as_tag) {
            let owners: Vec<usize> = players.iter().enumerate().filter(|(_, p)| p.tags.iter().any(|t| *t == as_tag)).map(|(i, _)| i).collect();
            if owners.len() == 1 {
                return Some(owners[0]);
            }
        }
        let best_for = |c: &str| {
            let mut best: Option<(usize, f32)> = None;
            for (i, p) in players.iter().enumerate() {
                for a in std::iter::once(&p.name).chain(p.aliases.iter().filter(|a| !tag_alone(a, &p.name, c))) {
                    let s = name_similarity(a, c);
                    if s >= 0.55 && best.map(|b| s > b.1).unwrap_or(true) {
                        best = Some((i, s));
                    }
                }
            }
            best.map(|b| b.0)
        };
        // A two-letter name ("JO") is only ever the player called just that.
        let short = norm_alnum(raw);
        if short.chars().count() == 2 {
            return players.iter().position(|p| norm_alnum(&p.name).eq_ignore_ascii_case(&short));
        }
        let raw = tags.behind(raw);
        if let Some(i) = best_for(&clean(raw)?) {
            return Some(i);
        }
        // Junk in front of the name (a club tag or icon misread: "FFOLK
        // Al- ugnu ato"): try it without the leading words.
        let words: Vec<&str> = raw.split_whitespace().collect();
        (1..words.len()).find_map(|k| clean(&words[k..].join(" ")).filter(|c| c.chars().filter(|ch| ch.is_alphanumeric()).count() >= 5).and_then(|c| best_for(&c)))
    };

    // A killfeed name is drawn in its team's colour: only a player on that
    // team can be it ("Stut*y" in pink is Znercj, never orange bpumhillam).
    // Last resorts, within the team the colour says: a club tag whose
    // brackets read as letters ("IFFOLKI" for [FFOLK]), then a name cut off
    // or half read ("ato", "gnudat", "nuuato" for Al-Nugnudato) that fits
    // exactly one player.
    let partial = |raw: &str, slot: Option<&str>, players: &[LobbyPlayer]| -> Option<usize> {
        let low = |s: &str| norm_alnum(s).to_lowercase();
        let pool: Vec<usize> = players
            .iter()
            .enumerate()
            .filter(|(_, p)| (p.confirmed || p.is_player) && slot.map_or(true, |s| p.team.as_deref() == Some(s)))
            .map(|(i, _)| i)
            .collect();
        let words: Vec<&str> = raw.split_whitespace().filter(|w| !crate::text::is_distance(w)).collect();
        if let Some(first) = words.first() {
            let u = norm_alnum(first).to_uppercase();
            let inner = u.strip_prefix(['I', 'L', '1']).and_then(|x| x.strip_suffix(['I', 'L', '1'])).unwrap_or(&u).to_string();
            if (3..=5).contains(&inner.len()) {
                let rest = low(&words[1..].join(""));
                let owners: Vec<usize> = pool
                    .iter()
                    .copied()
                    .filter(|&i| players[i].tags.iter().any(|t| *t == inner))
                    .filter(|&i| rest.chars().count() < 3 || low(&players[i].name).contains(&rest))
                    .collect();
                if owners.len() == 1 {
                    return Some(owners[0]);
                }
            }
        }
        let frag = low(&words.join(""));
        let n = frag.chars().count();
        if n < if slot.is_some() { 3 } else { 5 } {
            return None;
        }
        let in_order = |hay: &str| {
            let mut it = hay.chars();
            frag.chars().all(|c| it.any(|h| h == c))
        };
        let hits: Vec<usize> = pool
            .iter()
            .copied()
            .filter(|&i| std::iter::once(&players[i].name).chain(players[i].aliases.iter()).any(|a| {
                let a = low(a);
                a.contains(&frag) || (n >= 5 && in_order(&a))
            }))
            .collect();
        (hits.len() == 1).then(|| hits[0])
    };

    let resolve_coloured = |raw: &str, rgb: Option<[u8; 3]>, players: &[LobbyPlayer], guess: bool| -> Option<usize> {
        let slot = rgb.and_then(slot_for);
        let Some(i) = resolve(raw, players) else { return if guess { partial(raw, slot, players) } else { None } };
        match slot {
            Some(s) if players[i].team.as_deref().is_some_and(|t| t != s) => {
                // Best match within the right team instead, if any is close.
                // A loose likeness ("HILL" for YlizprlaggCamd, 0.47) is not
                // close. With nobody close there, the colour was misread (a
                // faded name sampled off the sky or a wall, 2026-12-07: 8
                // rows): the name's own match stands.
                let c = clean(raw)?;
                players
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.team.as_deref() == Some(s))
                    .map(|(j, p)| {
                        // A cut-off read ("ato", "nuuato") is a piece of the
                        // name, or its letters in the name's order.
                        let piece = std::iter::once(&p.name).chain(p.aliases.iter()).any(|a| cut_off_of(&c, a));
                        let sim = std::iter::once(&p.name).chain(p.aliases.iter()).map(|a| name_similarity(a, &c)).fold(0.0f32, f32::max);
                        (j, if piece { sim.max(TEAM_FALLBACK_SIM) } else { sim })
                    })
                    .filter(|(_, sim)| *sim >= TEAM_FALLBACK_SIM)
                    .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
                    .map(|(j, _)| j)
                    .or_else(|| {
                        let p = &players[i];
                        let sim = std::iter::once(&p.name).chain(p.aliases.iter()).map(|a| name_similarity(a, &c)).fold(0.0f32, f32::max);
                        (sim >= WRONG_COLOUR_SIM).then_some(i)
                    })
            }
            _ => Some(i),
        }
    };

    let my_deaths: Vec<i64> = m.events.iter().filter(|e| e.kind == EventKind::Death && !matches!(e.status, crate::session::EventStatus::Removed | crate::session::EventStatus::Duplicate | crate::session::EventStatus::Misread)).map(|e| e.t_ms).collect();
    // Resolve kills.
    // Your eliminations as the pop-ups say them ("ELIMINATED GUNHILDA").
    let popped: Vec<(i64, String)> = m.events.iter().filter(|e| e.kind == EventKind::Elim && !matches!(e.source, Source::Scoreboard | Source::Killfeed)).filter_map(|e| Some((e.t_ms, e.detail.clone()?))).collect();
    for k in m.kills.iter_mut().filter(|k| !k.team_wipe) {
        let selfish = k.killer_raw.trim().is_empty();
        let mut ki = if selfish { None } else { resolve_coloured(&k.killer_raw, k.killer_rgb, &players, true) };
        let mut vi = resolve_coloured(&k.victim_raw, k.victim_rgb, &players, true);
        // The board is the answer key: a side the best read names nobody on
        // it for is the player most of the row's other pictures read (Nozomi
        // 2026-12-04 18:31, 9:45: "fzzuh" in one, KuurakZazzuh in others).
        let voted = |side: usize, rgb: Option<[u8; 3]>| -> Option<usize> {
            let mut n: Vec<(usize, usize)> = Vec::new();
            for i in k.reads.iter().filter_map(|r| resolve_coloured(&r[side], rgb, &players, false)) {
                match n.iter_mut().find(|x| x.0 == i) {
                    Some(x) => x.1 += 1,
                    None => n.push((i, 1)),
                }
            }
            n.into_iter().max_by_key(|x| x.1).map(|x| x.0)
        };
        if ki.is_none() && !selfish {
            ki = voted(0, k.killer_rgb);
        }
        if vi.is_none() {
            vi = voted(1, k.victim_rgb);
        }
        // A fragment guess may fill in one side, never make both sides the
        // same person ("gnu + gnudat": someone unread picked you up).
        if ki.is_some() && ki == vi {
            let strict_k = if selfish { None } else { resolve_coloured(&k.killer_raw, k.killer_rgb, &players, false) };
            let strict_v = resolve_coloured(&k.victim_raw, k.victim_rgb, &players, false);
            if strict_k != strict_v || strict_k.is_none() {
                (ki, vi) = (strict_k, strict_v.or(vi));
                if ki == vi {
                    ki = None;
                }
            }
        }
        // A name no player has stays raw; one with characters no name can
        // have ("t�-fEtt") names nobody.
        // Two-letter names ("JO") only in a team colour: the reader takes no
        // other two-letter text from the kill feed.
        let spelt = |raw: &str, rgb: Option<[u8; 3]>| clean_min(raw, if rgb.is_some() { 2 } else { 3 }).filter(|n| n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')));
        // A side read as only a clan tag ("ATUFK", "IATUFKI" with its box's
        // edges) is a player whose name wasn't read, never a player called
        // that (Monaco 18:54, Match 2, 9:17: "BlofCSDBnuud9 > ATUFK").
        // Once the board is known, a name that is no player on it stands only
        // read the same in two of the row's pictures (a player the board
        // read missed: My_mohitb_zumc17, Nozomi 2026-12-04 21:11). Read once,
        // it's a misread ("diliie", "Brcenz"): nobody. Before the board, or
        // with no pictures kept, the name stays as read.
        let board_known = players.iter().filter(|p| p.confirmed).count() >= 6;
        let twice = |side: usize, raw: &str| k.reads.is_empty() || k.reads.iter().filter(|r| name_similarity(&r[side], raw) >= 0.8).count() >= 2;
        let spelt = |side: usize, raw: &str, rgb: Option<[u8; 3]>| spelt(raw, rgb).filter(|_| !board_known || twice(side, raw));
        k.killer = ki.map(|i| players[i].name.clone()).or_else(|| spelt(0, &k.killer_raw, k.killer_rgb).filter(|_| !tags.alone(&k.killer_raw)));
        k.victim = vi.map(|i| players[i].name.clone()).or_else(|| spelt(1, &k.victim_raw, k.victim_rgb).filter(|_| !tags.alone(&k.victim_raw)));
        k.killer_team = ki.and_then(|i| players[i].team.clone()).or_else(|| k.killer_rgb.and_then(slot_for).map(String::from));
        k.victim_team = vi.and_then(|i| players[i].team.clone()).or_else(|| k.victim_rgb.and_then(slot_for).map(String::from));
        // The icon says a revive or a kill. Where it couldn't be judged, one
        // team on both sides is taken as a revive: a team kill there is
        // still read as one.
        if let Some(icon) = k.icon {
            k.revive = icon == crate::feedicon::FeedIcon::Revive && !(ki.is_some() && vi.is_some() && (k.by_defib() || k.zapped(&popped) && players[ki.unwrap()].is_player));
        } else if let (Some(a), Some(b2)) = (&k.killer_team, &k.victim_team) {
            k.revive = a == b2;
        }
        k.player_involved = ki.map(|i| players[i].is_player).unwrap_or(false) || vi.map(|i| players[i].is_player).unwrap_or(false);
        k.team_involved = k.killer_team.as_deref() == Some(OWN_SLOT) || k.victim_team.as_deref() == Some(OWN_SLOT);
        // Junk: HUD text read as a killfeed row ("STANDARD ISSUE > SUNNY" on a
        // round intro) names nobody in a known lobby; nobody kills or revives
        // themselves either.
        let lobby_known = players.iter().filter(|p| p.confirmed).count() >= 6;
        if (lobby_known && ki.is_none() && vi.is_none() && !k.team_wipe) || (ki.is_some() && ki == vi) {
            k.duplicate = true;
        }
        // So does a teammate's name over his head with stripes behind it,
        // read in one picture ("UmipKopc > wwww", Fortune 2026-12-05 13:09,
        // R1 1:22): one name, one picture and no icon are no kill-feed row.
        if lobby_known && k.seen == 1 && k.icon.is_none() && !selfish && (ki.is_none() || vi.is_none()) {
            k.duplicate = true;
        }
        // Revives stay within a team. Once its full roster is known, a revive
        // naming someone outside it is a misread (a row half faded in, an
        // icon read as letters) — unless it's you being picked up shortly
        // after a death, where only the reviver's name is unreadable.
        if k.revive && !selfish && (ki.is_none() || vi.is_none()) {
            let roster = players.iter().filter(|p| p.confirmed && p.team.is_some() && p.team == k.killer_team).count();
            let you_down = vi.is_some_and(|i| players[i].is_player) && my_deaths.iter().any(|d| k.t_ms > *d && k.t_ms - d <= 60_000);
            if roster >= 3 && !you_down {
                k.duplicate = true;
            }
        }
        k.self_kill = false;
        k.no_credit = false;
        if selfish {
            // Victim only: a self-elimination, coloured as the victim's team.
            k.self_kill = vi.is_some();
            k.duplicate |= vi.is_none();
            k.killer = k.victim.clone();
            k.killer_team = k.victim_team.clone();
            k.revive = false;
            k.team_involved = k.victim_team.as_deref() == Some(OWN_SLOT);
        }
    }
    m.kills.sort_by_key(|k| k.t_ms);
    // One kill row read twice as it faded in and out, the victim spelt
    // differently the second time (TDM 2026-12-04 18:31: dark red rows,
    // "HotGerere > XorppvLFFJ" at 0:37 and 0:43, "Seke" then "dima"). With
    // no revives nobody is eliminated by the same player twice within a
    // row's life, so even rows the stack order told apart are one here.
    // (Elsewhere an enemy picked up at once can be: Kyoto, 4 s apart.)
    for i in 0..m.kills.len() {
        let k = &m.kills[i];
        if !no_revives || k.revive || k.duplicate || k.team_wipe || k.self_kill || k.killer.is_none() {
            continue;
        }
        let again = (0..i).any(|j| {
            let o = &m.kills[j];
            !o.revive && !o.duplicate && !o.team_wipe && !o.self_kill && o.killer == k.killer && k.t_ms - o.t_ms <= KILL_ROW_MS && (o.victim == k.victim || loosely_same(o.victim.as_deref().unwrap_or(""), k.victim.as_deref().unwrap_or("")))
        });
        if again {
            m.kills[i].duplicate = true;
        }
    }
    // One revive row read again with the revived player spelt differently
    // ("limu-cahclu-roh", "u-cahclu- oh", "limu-padu-roh"): the same reviver
    // can't pick the same person up twice in a few seconds. Rows told apart
    // by the kill feed's stack order (`second`) are two rows, whatever the time.
    for i in 0..m.kills.len() {
        let k = &m.kills[i];
        if !k.revive || k.duplicate || k.team_wipe || k.killer.is_none() {
            continue;
        }
        let again = (0..i).any(|j| {
            let o = &m.kills[j];
            !(o.second && k.second) && o.revive && !o.duplicate && !o.team_wipe && (o.killer == k.killer || loosely_same(o.killer.as_deref().unwrap_or(""), k.killer.as_deref().unwrap_or(""))) && k.t_ms - o.t_ms <= REVIVE_ROW_MS && loosely_same(o.victim.as_deref().unwrap_or(""), k.victim.as_deref().unwrap_or(""))
        });
        if again {
            m.kills[i].duplicate = true;
        }
    }
    // A "self-elimination" another read shows with a killer was just a missed
    // name; one of a line the stack told apart was seen to have no killer, and
    // stays. Then: revives of someone who eliminated themselves earn no credit.
    for i in 0..m.kills.len() {
        if !m.kills[i].self_kill || m.kills[i].second {
            continue;
        }
        let (t, v) = (m.kills[i].t_ms, m.kills[i].victim.clone());
        let named = m.kills.iter().any(|o| !o.self_kill && !o.revive && !o.duplicate && o.victim == v && (o.t_ms - t).abs() <= 20_000);
        if named {
            m.kills[i].self_kill = false;
            m.kills[i].duplicate = true;
        }
    }
    let mut self_kills: Vec<(i64, Option<String>)> = m.kills.iter().filter(|k| k.self_kill && !k.duplicate).map(|k| (k.t_ms, k.victim.clone())).collect();
    // Your own self-eliminations (death screen names you or a hazard).
    let me = players.iter().find(|p| p.is_player).map(|p| p.name.clone());
    // Your own name on the death screen. Rows name their players by now: there
    // you are your exact name, however much a teammate's is like it.
    let reads_as_me = |r: &str| !player_name.is_empty() && name_similarity(&norm_alnum(r), &norm_alnum(player_name)) >= 0.78 && resolve(r, &players).is_none_or(|i| players[i].is_player);
    for e in m.events.iter().filter(|e| e.kind == EventKind::Death && !matches!(e.status, crate::session::EventStatus::Removed | crate::session::EventStatus::Duplicate | crate::session::EventStatus::Misread)) {
        let r = e.raw_detail.as_deref().or(e.detail.as_deref()).unwrap_or("");
        let selfish = r.eq_ignore_ascii_case("hazard") || reads_as_me(r);
        if selfish {
            self_kills.push((e.t_ms, me.clone()));
        }
    }
    for k in m.kills.iter_mut().filter(|k| k.revive) {
        k.no_credit = self_kills.iter().any(|(t, v)| *v == k.victim && k.t_ms > *t && k.t_ms - t < 60_000);
    }
    // The same kill read twice with one side unresolvable (a club tag read as
    // the name) a few seconds apart: keep the resolved one.
    let known = |n: &Option<String>| n.as_ref().map(|n| players.iter().any(|p| &p.name == n)).unwrap_or(false);
    for i in 0..m.kills.len() {
        // One side readable: the board pass below decides (it checks the
        // scoreboard before calling a row a re-read).
        if m.kills[i].team_wipe || known(&m.kills[i].killer) || known(&m.kills[i].victim) {
            continue;
        }
        let dup = (0..m.kills.len()).any(|j| {
            j != i
                && !(m.kills[i].second && m.kills[j].second)
                && !m.kills[j].team_wipe
                && (m.kills[j].t_ms - m.kills[i].t_ms).abs() <= 6_000
                && known(&m.kills[j].killer)
                && known(&m.kills[j].victim)
                && m.kills[j].killer_team == m.kills[i].killer_team
                && m.kills[j].victim_team == m.kills[i].victim_team
                && (m.kills[j].killer == m.kills[i].killer || m.kills[j].victim == m.kills[i].victim)
        });
        m.kills[i].duplicate |= dup;
    }
    // The same entry re-read after it scrolled or the feed redrew: identical
    // killer and victim within a few seconds. Nobody is eliminated (or
    // revived) twice by the same player that fast, so keep the first.
    // The stack's order can tell two lines apart (`second`): an enemy picked up
    // at once and taken down again is two, as the feed never shows their revive.
    // It shows your team's: a teammate (or you) down twice with no revive line
    // between is one line, read as others for a picture or two (Monaco
    // 2026-12-23 23:18, R1 4:54, "WulliczVicdnillg > HotGerere").
    let one_life = |k: &KillRec, o: &KillRec| {
        !k.revive && k.t_ms - o.t_ms <= KILL_ROW_MS && k.victim_team.as_deref() == Some(OWN_SLOT) && !m.kills.iter().any(|r| r.revive && !r.duplicate && (r.victim.is_none() || r.victim == k.victim) && r.t_ms >= o.t_ms && r.t_ms <= k.t_ms)
    };
    let one_life: Vec<Vec<usize>> = (0..m.kills.len()).map(|i| (0..i).filter(|&j| one_life(&m.kills[i], &m.kills[j])).collect()).collect();
    for i in 0..m.kills.len() {
        if m.kills[i].duplicate || m.kills[i].team_wipe || m.kills[i].killer.is_none() || m.kills[i].victim.is_none() {
            continue;
        }
        let again = (0..i).any(|j| {
            ((!m.kills[i].second && !m.kills[j].second) || one_life[i].contains(&j))
                && !m.kills[j].duplicate
                && !m.kills[j].team_wipe
                && m.kills[i].t_ms - m.kills[j].t_ms <= 10_000
                && m.kills[j].killer == m.kills[i].killer
                && m.kills[j].victim == m.kills[i].victim
                && m.kills[j].revive == m.kills[i].revive
        });
        m.kills[i].duplicate |= again;
    }
    // The same entry re-read with the victim misspelt ("Paul" then "P.ur",
    // "lunjie" then "lurvie"): same killer, victim of the same team, a few
    // seconds apart, and the two victim names alike or one of them a
    // one-off spelling no other row or player has. Keep the better name.
    let uses = |n: &str| m.kills.iter().filter(|k| k.killer.as_deref() == Some(n) || k.victim.as_deref() == Some(n)).count();
    let one_off: Vec<bool> = m.kills.iter().map(|k| k.victim.as_deref().is_some_and(|v| uses(v) == 1 && !players.iter().any(|p| p.name == v && p.confirmed))).collect();
    for i in 0..m.kills.len() {
        if m.kills[i].second || m.kills[i].duplicate || m.kills[i].team_wipe || m.kills[i].killer.is_none() || m.kills[i].victim.is_none() {
            continue;
        }
        let twin = (0..m.kills.len()).find(|&j| {
            j != i
                && !m.kills[j].second
                && !m.kills[j].duplicate
                && !m.kills[j].team_wipe
                && (m.kills[i].t_ms - m.kills[j].t_ms).abs() <= 6_000
                && m.kills[j].killer == m.kills[i].killer
                && m.kills[j].victim != m.kills[i].victim
                && m.kills[j].revive == m.kills[i].revive
                && m.kills[j].victim_team.is_some()
                && m.kills[j].victim_team == m.kills[i].victim_team
                && (one_off[i] || one_off[j] || loosely_same(m.kills[j].victim.as_deref().unwrap_or(""), m.kills[i].victim.as_deref().unwrap_or("")))
        });
        if let Some(j) = twin {
            // Drop the one-off spelling; between two real names, the later row.
            let drop = if one_off[i] != one_off[j] { if one_off[i] { i } else { j } } else { i.max(j) };
            m.kills[drop].duplicate = true;
        }
    }

    // Rows with a side no name fits ("Gcadet.or", "����"): a readable row a
    // few seconds away with the same other side is the same event read again,
    // unless the board's counts have room for both (an instant revive and the
    // same kill again). Between two board reads (the match start counts as all
    // zeros, the summary board as the final read) a player's count shows how
    // many kills, deaths or revives they really had. The counts never say who
    // the unread name was: that side stays unknown.
    drop_unnamed_rereads(m, &players, &reads);

    // Your revive of a teammate who had eliminated themselves may not count:
    // the board says. Only where it has no room for it is it none of yours
    // (Tournament 2026-12-28 21:30, Final Round 13:08: a defib of one, the
    // board went from 2 to 3).
    uncredited_revives(m, me.as_deref());

    // One rule for your kill-feed rows and the centre pop-ups
    // (`crate::pairing`), for kills, revives and assists: each event pairs
    // with one row, one to one, in the order they came; one with no row of
    // its own takes the name its pop-up's header reads agree on.
    let own = pop_up_pairs(m, me.as_deref().unwrap_or(""));

    // Every place of every team is filled, by names the board showed.
    let everybody_known = {
        let mut sizes: BTreeMap<&str, usize> = BTreeMap::new();
        for p in players.iter().filter(|p| p.confirmed) {
            *sizes.entry(p.team.as_deref().unwrap_or("")).or_default() += 1;
        }
        let own = sizes.get(OWN_SLOT).copied().unwrap_or(0);
        own > 0 && sizes.len() > 1 && !sizes.contains_key("") && sizes.values().all(|n| *n >= own)
    };

    // Resolve the player's own events (victim/killer names) and fill in
    // victims for popup-only elims from the killfeed.
    for (ei, e) in m.events.iter_mut().enumerate() {
        if !matches!(e.kind, EventKind::Elim | EventKind::Death) {
            continue;
        }
        if e.raw_detail.is_none() {
            e.raw_detail = e.detail.clone().filter(|d| !d.starts_with("Missed") && !d.starts_with("Added"));
        }
        // Named by the user: theirs stands, whatever the reads say.
        if let Some(n) = e.user_who.clone() {
            let p = players.iter().find(|p| p.name.eq_ignore_ascii_case(&n));
            e.team = p.and_then(|p| p.team.clone());
            e.detail = Some(p.map(|p| p.name.clone()).unwrap_or(n));
            continue;
        }
        // You as your own killer (zipline into the void, own explosives): a
        // self-elimination, shown in your team's colour.
        if e.kind == EventKind::Death {
            if let Some(r) = e.raw_detail.as_deref() {
                // "Eliminated by a hazard" (walking off the map, the void) is
                // a self-elimination too.
                let hazard = r.eq_ignore_ascii_case("hazard");
                if hazard || reads_as_me(r) {
                    e.detail = players.iter().find(|p| p.is_player).map(|p| p.name.clone()).or_else(|| Some(player_name.to_string()));
                    e.team = Some(OWN_SLOT.to_string());
                    continue;
                }
            }
        }
        // The colour of your row of it says the other side's team: a name
        // read on the death screen that resolves to another team is a
        // misread ("JOLIN" for Goblin is not John).
        let row = m
            .kills
            .iter()
            .filter(|k| !k.revive && !k.team_wipe && !k.duplicate && (k.t_ms - e.t_ms).abs() <= 7_000)
            .filter(|k| {
                let mine = |n: &Option<String>| n.is_some() && *n == me;
                if e.kind == EventKind::Elim { mine(&k.killer) && !k.team_kill() } else { mine(&k.victim) }
            })
            .min_by_key(|k| (k.t_ms - e.t_ms).abs());
        let row_team = row.and_then(|k| if e.kind == EventKind::Elim { k.victim_team.clone() } else { k.killer_team.clone() });
        // A teammate is your killer only where the row's icon shows a team
        // kill, and never your victim (that is no elimination): any other
        // name resolving to your own team is a misread.
        let by_mate = e.kind == EventKind::Death && row.is_some_and(|k| k.team_kill());
        let enemy = |i: &usize| !players[*i].is_player && (by_mate || players[*i].team.as_deref() != Some(OWN_SLOT));
        let fits_row = |i: &usize| row_team.is_none() || players[*i].team == row_team;
        // Whole read first, then each word (a club tag or stray text can ride along).
        let mut name = e
            .raw_detail
            .as_deref()
            .and_then(|r| resolve(r, &players).filter(enemy).filter(fits_row).or_else(|| r.split_whitespace().filter_map(|w| resolve(w, &players)).filter(fits_row).find(enemy)))
            .map(|i| players[i].name.clone());
        if name.is_none() && e.kind == EventKind::Elim {
            // Its own row of you eliminating them, then its pop-up's header.
            name = own.row[ei].and_then(|j| m.kills[j].victim.clone()).filter(|n| players.iter().find(|p| &p.name == n).is_none_or(|p| p.team.as_deref() != Some(OWN_SLOT) && !p.is_player));
            if name.is_none() {
                let reads: Vec<(i64, &str)> = own.heads[ei].iter().map(|&h| (m.popup_heads[h].t_ms, m.popup_heads[h].name_raw.as_str())).collect();
                name = crate::pairing::head_name_at(&reads, e.t_ms, |r| resolve(r, &players).filter(enemy).filter(fits_row)).map(|i| players[i].name.clone());
            }
        }
        // Your row shows no killer: you did it yourself, unless the death
        // screen names an enemy.
        if name.is_none() && e.kind == EventKind::Death && row.is_some_and(|k| k.self_kill) {
            let who = e.raw_detail.as_deref().and_then(|r| resolve(r, &players)).filter(enemy);
            e.detail = who.map(|i| players[i].name.clone()).or_else(|| me.clone());
            e.team = who.map_or(Some(OWN_SLOT.to_string()), |i| players[i].team.clone());
            continue;
        }
        // (An elim's row is the one paired with it above, or none: the nearest
        // may be another elim's.)
        if name.is_none() && e.kind == EventKind::Death {
            name = m
                .kills
                .iter()
                .filter(|k| !k.revive && !k.team_wipe && !k.duplicate && (k.t_ms - e.t_ms).abs() <= 7_000)
                .filter(|k| k.victim.is_some() && k.victim == me)
                .min_by_key(|k| (k.t_ms - e.t_ms).abs())
                .and_then(|k| k.killer.clone())
                .filter(|n| players.iter().position(|p| &p.name == n).is_none_or(|i| enemy(&i)));
        }
        if name.is_none() && e.kind == EventKind::Elim && e.raw_detail.is_none() {
            // An "ELIMINATION" popup with no name and no row of yours (OCR
            // missed it): the enemy in the one row of that moment whose killer
            // wasn't read, unless its colour is another team's. It can be
            // read a frame later: Skyway, 2026-12-01, your popup at 1:08 and
            // "-> Scobn.zoj.mitg" at 1:10. With two such rows nothing says
            // which is yours; one that names its killer is that player's, and
            // a self-elimination is nobody's. Rows without the stack's mark
            // (`second`, older reports) are called that for an unread killer too.
            let mut rows = m.kills.iter().filter(|k| !k.revive && !k.team_wipe && !k.duplicate && (k.killer.is_none() || k.self_kill && !k.second) && (-1_500..=KILLERLESS_ROW_MS).contains(&(k.t_ms - e.t_ms)));
            if let (Some(k), None) = (rows.next(), rows.next()) {
                let own_colour = k.killer_rgb.and_then(slot_for).is_none_or(|c| c == OWN_SLOT);
                name = k.victim.clone().filter(|v| own_colour && players.iter().any(|p| &p.name == v && p.team.as_deref().is_some_and(|t| t != OWN_SLOT)));
            }
        }
        if let Some(n) = name {
            e.team = players.iter().find(|p| p.name == n).and_then(|p| p.team.clone());
            e.detail = Some(n);
        } else if e.kind == EventKind::Elim
            && e.source == crate::types::Source::Killfeed
            && !e.user_locked
            && e.raw_detail.as_deref().and_then(|r| resolve(r, &players)).is_some_and(|i| players[i].team.as_deref() == Some(OWN_SLOT) && !players[i].is_player)
        {
            // "You > teammate" in the killfeed is a revive or a team kill, not an elim.
            e.status = crate::session::EventStatus::Removed;
            e.detail = None;
        } else if e.status != crate::session::EventStatus::Inferred {
            let teammate = e.raw_detail.as_deref().and_then(|r| resolve(r, &players)).is_some_and(|i| !enemy(&i));
            // A name no player has shows as read, unless it has characters
            // no name can have ("T�-FETT"): then it names nobody.
            let junk = e.raw_detail.as_deref().is_some_and(|r| !r.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ' ')));
            // Nor does what the death screen seemed to say, where the board has
            // everybody ("THE", "79", its own heading): the board is never wrong.
            let nobody = e.kind == EventKind::Death && e.source != crate::types::Source::Killfeed && everybody_known;
            e.detail = if teammate || junk || nobody { None } else { e.raw_detail.clone() };
            e.team = None;
        }
    }

    // Your revives: the teammate from its row of you reviving them, else from
    // the pop-up's header (Nozomi 2026-12-04 21:11, Match 2, 1:30: the row
    // "HotGerere > DolrcihOhYcuulz" a second before the pop-up). Your
    // assists: the enemy the title names.
    for (ei, e) in m.events.iter_mut().enumerate() {
        // Pop-up events are named again each time (a close look may have
        // found their row since); the rest keep what they have.
        if !matches!(e.kind, EventKind::Revive | EventKind::Assist) || e.user_locked || e.user_who.is_some() || e.source != crate::types::Source::Popup || e.status == crate::session::EventStatus::Removed {
            continue;
        }
        e.detail = None;
        e.team = None;
        match e.kind {
            EventKind::Revive => {
                let mate = |i: &usize| players[*i].team.as_deref() == Some(OWN_SLOT) && !players[*i].is_player;
                let mut reads: Vec<(i64, &str)> = own.heads[ei].iter().map(|&h| (m.popup_heads[h].t_ms, m.popup_heads[h].name_raw.as_str())).collect();
                // (Told by its score line, its title came too late for those.)
                if reads.is_empty() {
                    reads.extend(e.raw_detail.as_deref().map(|r| (e.t_ms, r)));
                }
                // (Never an enemy: two rows that ran together read "HotGerere > Snobhhlw"
                // under the title "REVIVE SCUEEDFECD", Nozomi 2026-12-27 19:30, round 2.)
                let name = own.row[ei]
                    .and_then(|j| m.kills[j].victim.clone())
                    .filter(|n| !players.iter().any(|p| &p.name == n && p.team.as_deref() != Some(OWN_SLOT)))
                    .or_else(|| crate::pairing::head_name_at(&reads, e.t_ms, |r| resolve(r, &players).filter(mate)).map(|i| players[i].name.clone()));
                if let Some(n) = name {
                    e.detail = Some(n);
                    e.team = Some(OWN_SLOT.to_string());
                }
            }
            EventKind::Assist => {
                // Its title names the enemy (`assist_rows` reads an unclear
                // one).
                let mut reads: Vec<(i64, &str)> = own.heads[ei].iter().map(|&h| (m.popup_heads[h].t_ms, m.popup_heads[h].name_raw.as_str())).collect();
                reads.extend(e.raw_detail.as_deref().map(|r| (e.t_ms, r)));
                if let Some(i) = crate::pairing::head_name_at(&reads, e.t_ms, |r| resolve(r, &players).filter(|&i| players[i].team.as_deref() != Some(OWN_SLOT))) {
                    e.detail = Some(players[i].name.clone());
                    e.team = players[i].team.clone();
                }
            }
            _ => {}
        }
    }

    // A tag alone names nobody: that name wasn't read.
    for e in m.events.iter_mut().filter(|e| !e.user_locked && e.user_who.is_none() && e.detail.as_deref().is_some_and(|n| tags.alone(n))) {
        e.detail = None;
    }

    // The teammate's kill of the same enemy confirms your assist, and names
    // him where the title was unclear.
    for (ei, row) in assist_rows(m, me.as_deref().unwrap_or("")).into_iter().enumerate() {
        let e = &mut m.events[ei];
        if e.kind != EventKind::Assist || e.user_locked || e.user_who.is_some() || e.source != crate::types::Source::Popup {
            continue;
        }
        e.confidence = if row.is_some() { ASSIST_CONFIRMED } else { ASSIST_ALONE };
        if let (None, Some(k)) = (&e.detail, row.map(|j| &m.kills[j])) {
            e.detail = k.victim.clone();
            e.team = k.victim_team.clone();
        }
    }

    // Leavers / joiners from scoreboard presence.
    let mut events: Vec<LobbyEvent> = Vec::new();
    // Join candidates: (player index, first read they're in). Decided after
    // every leaver is known, since a missed OCR row looks just like a joiner.
    let mut join_candidates: Vec<(usize, i64)> = Vec::new();
    // Only boards read during play: the post-match summary shows a partial,
    // greyed-out list, so someone missing from it hasn't left.
    let live_reads: Vec<&RosterRead> = reads.iter().filter(|r| m.ended_ms.is_none_or(|e| r.t_ms <= e)).collect();
    if live_reads.len() >= 3 {
        // Each row belongs to the one player it matches best ("ZTILLUW" is
        // Ztilluw, not ZtilludLamt, though the names are close).
        let owner = |row: &RosterRow, players: &[LobbyPlayer]| -> Option<usize> {
            players
                .iter()
                .enumerate()
                .map(|(i, p)| (i, p.aliases.iter().chain(std::iter::once(&p.name)).map(|a| name_similarity(a, &row.name)).fold(0.0f32, f32::max)))
                .filter(|(_, s)| *s >= 0.72)
                .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
                .map(|(i, _)| i)
        };
        let owners: Vec<Vec<Option<usize>>> = live_reads.iter().map(|r| r.rows.iter().map(|row| owner(row, &players)).collect()).collect();
        for (pi, p) in players.iter_mut().enumerate().filter(|(_, p)| p.confirmed && !p.is_player) {
            let present: Vec<(i64, bool, usize)> = live_reads
                .iter()
                .zip(&owners)
                .map(|(r, own)| {
                    let here = own.contains(&Some(pi));
                    let mates = r.rows.iter().zip(own).filter(|(row, o)| {
                        let s = if row.own { Some(OWN_SLOT) } else { row.rgb.and_then(slot_for) };
                        s.map(String::from) == p.team && **o != Some(pi)
                    }).count();
                    (r.t_ms, here, mates)
                })
                .collect();
            let first_here = present.iter().position(|x| x.1);
            let last_here = present.iter().rposition(|x| x.1);
            if let (Some(f), Some(l)) = (first_here, last_here) {
                // Absent from the last 2+ reads in which teammates were read.
                let tail: Vec<&(i64, bool, usize)> = present[l + 1..].iter().filter(|x| x.2 >= 1).collect();
                if tail.len() >= 3 {
                    p.left_ms = Some(tail[0].0);
                    events.push(LobbyEvent { t_ms: tail[0].0, kind: LobbyEventKind::Left, team: p.team.clone(), player: Some(p.name.clone()), by_team: None, source: "scoreboard".into() });
                }
                // Missing from 2+ earlier reads in which the team was listed.
                let before: Vec<&(i64, bool, usize)> = present[..f].iter().filter(|x| x.2 >= 2).collect();
                if before.len() >= 3 {
                    join_candidates.push((pi, present[f].0));
                }
            }
        }
    }
    // A joiner fills a slot someone on that team left (a missed OCR row has
    // no leaver to replace). They arrived after the leaver went, and by the
    // time they first showed up anywhere (killfeed or scoreboard).
    let chat_left: Vec<(i64, String)> = m.chat.iter().filter(|c| c.kind == ChatKind::Left).filter_map(|c| clean(&c.name_raw).map(|n| (c.t_ms, n))).collect();
    let left_at = |q: &LobbyPlayer| {
        let chat = chat_left.iter().filter(|(_, n)| q.aliases.iter().any(|a| name_similarity(a, n) >= 0.6) || name_similarity(&q.name, n) >= 0.6).map(|(t, _)| *t).min();
        chat.or(q.left_ms)
    };
    for (pi, t) in join_candidates {
        let team = players[pi].team.clone();
        let freed = players.iter().enumerate().filter(|(j, q)| *j != pi && q.team == team).filter_map(|(_, q)| left_at(q)).filter(|l| *l <= t).min();
        if let Some(lt) = freed {
            let p = &mut players[pi];
            let at = p.first_seen_ms.max(lt).min(t);
            p.joined_ms = Some(at);
            events.push(LobbyEvent { t_ms: at, kind: LobbyEventKind::Joined, team: p.team.clone(), player: Some(p.name.clone()), by_team: None, source: "scoreboard".into() });
        }
    }
    // Chat is authoritative and precise in time.
    for c in &m.chat {
        let who = resolve(&c.name_raw, &players);
        let name = who.map(|i| players[i].name.clone()).or_else(|| clean(&c.name_raw).filter(|n| !tags.alone(n)));
        let team = who.and_then(|i| players[i].team.clone());
        let kind = match c.kind {
            ChatKind::Left => LobbyEventKind::Left,
            ChatKind::Joined => LobbyEventKind::Joined,
        };
        events.retain(|e| !(e.kind == kind && e.player == name && e.source == "scoreboard"));
        // The same chat line read again while it's still on screen.
        if events.iter().any(|e| e.kind == kind && e.player == name && e.source == "chat" && (c.t_ms - e.t_ms).abs() <= 30_000) {
            continue;
        }
        if let Some(i) = who {
            match c.kind {
                ChatKind::Left => players[i].left_ms = Some(c.t_ms),
                ChatKind::Joined => players[i].joined_ms = Some(c.t_ms),
            }
        }
        events.push(LobbyEvent { t_ms: c.t_ms, kind, team, player: name, by_team: None, source: "chat".into() });
    }

    // Teams: a player of it read, or its cash on the list (no TAB board opened
    // and none of it in the feed: Galaxy 2026-12-05 19:09, R1, first with 51,650).
    let mut slots: Vec<String> = players.iter().filter_map(|p| p.team.clone()).chain(m.cash.teams.iter().map(|t| t.team.clone())).collect();
    slots.sort();
    slots.dedup();
    let latest_teams: Vec<RosterTeam> = reads.last().map(|r| r.teams.clone()).unwrap_or_default();
    let mut teams: Vec<LobbyTeam> = slots
        .iter()
        .map(|s| {
            // Team colours are fixed in the game; a measured average can be
            // thrown off by a misread banner (yellow "EXTRACTED" as orange).
            let rgb = default_colour(s);
            let label = latest_teams.iter().find(|t| t.rgb.and_then(slot_for) == Some(s.as_str()));
            LobbyTeam {
                slot: s.clone(),
                rgb,
                own: s == OWN_SLOT,
                // The name read most often for this colour (one bad read can't win).
                name: {
                    let mut votes: BTreeMap<String, usize> = BTreeMap::new();
                    for t in reads.iter().flat_map(|r| r.teams.iter()).filter(|t| t.rgb.and_then(slot_for) == Some(s.as_str())) {
                        if let Some(n) = &t.name {
                            *votes.entry(n.clone()).or_default() += 1;
                        }
                    }
                    votes.into_iter().max_by_key(|(_, c)| *c).map(|(n, _)| n).or_else(|| label.and_then(|t| t.name.clone()))
                        // No board read named it ("THESHOCK&AWE" glued past
                        // reading, Galaxy ranked 2026-12-02): the killfeed's
                        // team-wipe rows in its colour, as an official name.
                        .or_else(|| {
                            m.kills
                                .iter()
                                .filter(|k| k.team_wipe)
                                .flat_map(|k| [(&k.killer_raw, k.killer_rgb), (&k.victim_raw, k.victim_rgb)])
                                .filter(|(_, rgb)| rgb.and_then(slot_for) == Some(s.as_str()))
                                .find_map(|(raw, _)| crate::detector::snap_team(official_team_names(), raw))
                        })
                },
                cash: last_cash(m, s),
                // Whoever finished the match first, then anyone who left.
                players: {
                    let mut ps: Vec<&LobbyPlayer> = players.iter().filter(|p| p.team.as_deref() == Some(s)).collect();
                    ps.sort_by_key(|p| (p.left_ms.is_some(), p.left_ms.unwrap_or(0)));
                    ps.into_iter().map(|p| p.name.clone()).collect()
                },
                ..Default::default()
            }
        })
        .collect();
    for k in m.kills.iter().filter(|k| !k.revive && !k.team_wipe && !k.duplicate) {
        if let Some(t) = teams.iter_mut().find(|t| Some(&t.slot) == k.killer_team.as_ref()).filter(|_| !k.team_kill() && !k.self_kill) {
            t.kills += 1;
        }
        if let Some(t) = teams.iter_mut().find(|t| Some(&t.slot) == k.victim_team.as_ref()) {
            t.deaths += 1;
        }
    }

    // A team is wiped when the feed says so: a line of its own, up like any
    // other (179 in 20 games, 2026-12-22). Everyone of a team down at once
    // without that line was never a wipe: 12 of 12 there, all with the feed
    // in view, half of them in Team Deathmatch, which has none. With no team
    // on the left the last one up took themselves down (Skyway 2026-12-04
    // 20:57, R1 3:51, "> The High Notes").
    for (t_ms, team, by) in &team_wipes {
        let dup = events.iter().any(|e| e.kind == LobbyEventKind::Wipe && e.team == *team && (e.t_ms - t_ms).abs() <= 20_000);
        if dup {
            if let Some(e) = events.iter_mut().find(|e| e.kind == LobbyEventKind::Wipe && e.team == *team && (e.t_ms - t_ms).abs() <= 20_000) {
                e.source = "killfeed".into();
                if e.by_team.is_none() {
                    e.by_team = by.clone();
                }
            }
            continue;
        }
        if let Some(t) = teams.iter_mut().find(|t| Some(&t.slot) == team.as_ref()) {
            t.wipes += 1;
        }
        events.push(LobbyEvent { t_ms: *t_ms, kind: LobbyEventKind::Wipe, team: team.clone(), player: None, by_team: by.clone(), source: "killfeed".into() });
    }
    // Own-team wipe banners ("TEAM RESPAWNING IN") confirm or add own wipes:
    // a team still down can't be wiped again, so a banner read before your
    // team is back belongs to the wipe the feed showed.
    for &w in &m.own_wipes {
        let known = events.iter().any(|e| e.kind == LobbyEventKind::Wipe && e.team.as_deref() == Some(OWN_SLOT) && (-LINE_MS..=TEAM_RESPAWN_MS).contains(&(w - e.t_ms)));
        if !known {
            // By whom only the feed's line says: the last kill read may be an
            // older one (Monaco 2026-12-04 17:16, R1 2:14: The Socialites, not
            // The Steamrollers, who took one of them down before).
            events.push(LobbyEvent { t_ms: w - 3_000, kind: LobbyEventKind::Wipe, team: Some(OWN_SLOT.into()), player: None, by_team: None, source: "screen".into() });
            if let Some(t) = teams.iter_mut().find(|t| t.own) {
                t.wipes += 1;
            }
        }
    }
    events.sort_by_key(|e| e.t_ms);
    teams.sort_by_key(|t| (!t.own, t.slot.clone()));
    let team_count = teams.len().max(if teams.iter().any(|t| t.slot == "purple") { 4 } else { 0 });
    let head_names = m.popup_heads.iter().map(|h| resolve(&h.name_raw, &players).map(|i| players[i].name.clone())).collect();
    m.lobby = Lobby { players, teams, events, team_count };
    head_names
}

/// One player's counts on one board read: (time, elims, deaths, revives).
type BoardCounts = (i64, Option<i64>, Option<i64>, Option<i64>);

/// Each player's counts across the round's board reads, in time order: the
/// match start (all zeros, first round only), every live read, and the
/// summary board (whose deaths sit in the revives column).
fn board_timeline(m: &Match, players: &[LobbyPlayer], reads: &[RosterRead]) -> Vec<Vec<BoardCounts>> {
    let end = m.ended_ms.unwrap_or(i64::MAX);
    let summary = reads.iter().filter(|r| r.t_ms >= end).last();
    players
        .iter()
        .map(|p| {
            let mut v: Vec<BoardCounts> = Vec::new();
            if m.index <= 1 {
                v.push((m.started_ms, Some(0), Some(0), Some(0)));
            }
            let row_of = |r: &RosterRead| r.rows.iter().find(|row| std::iter::once(&p.name).chain(p.aliases.iter()).any(|a| name_similarity(a, &row.name) >= 0.72)).cloned();
            for r in reads.iter().filter(|r| r.t_ms < end) {
                if let Some(row) = row_of(r) {
                    v.push((r.t_ms, row.stats.elims, row.stats.deaths, row.stats.revives));
                }
            }
            if let Some(r) = summary {
                if let Some(row) = row_of(r) {
                    v.push((r.t_ms, row.stats.elims, row.stats.revives, None));
                }
            }
            v
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq)]
enum Role {
    Killer,
    Victim,
    Reviver,
}

fn drop_unnamed_rereads(m: &mut Match, players: &[LobbyPlayer], reads: &[RosterRead]) {
    let timeline = board_timeline(m, players, reads);
    let idx_of = |n: &Option<String>| n.as_ref().and_then(|n| players.iter().position(|p| &p.name == n));
    // How much a player's count rose across the reads around `t`, and the
    // window: None when there's no read on one side or a value is missing.
    let rise = |pi: usize, role: Role, t: i64| -> Option<(i64, i64, i64)> {
        let tl = &timeline[pi];
        let a = tl.iter().filter(|c| c.0 <= t).last()?;
        let b = tl.iter().find(|c| c.0 >= t)?;
        let pick = |c: &BoardCounts| match role {
            Role::Killer => c.1,
            Role::Victim => c.2,
            Role::Reviver => c.3,
        };
        Some((pick(b)? - pick(a)?, a.0, b.0))
    };
    let usable = |k: &KillRec| !k.duplicate && !k.team_wipe;
    let n = m.kills.len();
    for i in 0..n {
        let k = m.kills[i].clone();
        if !usable(&k) {
            continue;
        }
        let (ki, vi) = (idx_of(&k.killer), idx_of(&k.victim));
        // Exactly one side unreadable, and not your own self-elimination.
        let (role, known, slot) = match (ki, vi) {
            // (Nor a team kill: no one's count shows who did it.)
            (None, Some(v)) if !k.self_kill && !k.team_kill() => (if k.revive { Role::Reviver } else { Role::Killer }, v, k.killer_team.clone()),
            (Some(kk), None) if !k.revive => (Role::Victim, kk, k.victim_team.clone()),
            _ => continue,
        };
        let known_role = if role == Role::Victim { Role::Killer } else { Role::Victim };
        let same_known = |j: &KillRec| j.revive == k.revive && idx_of(if known_role == Role::Victim { &j.victim } else { &j.killer }) == Some(known);
        // Readable rows with this side named, for the same known player.
        let twin = (0..n).find(|&j| {
            let r = &m.kills[j];
            let side = idx_of(if role == Role::Victim { &r.victim } else { &r.killer });
            // A readable row with this side named, or an earlier unreadable
            // one ("oss" then "oss LVI"): the same event read again. (A
            // self-elimination has no killer whose colour could differ.)
            j != i && !(r.second && k.second) && usable(r) && (r.t_ms - k.t_ms).abs() <= 10_000 && same_known(r) && (side.is_some_and(|x| slot.is_none() || r.self_kill || players[x].team == slot) || (side.is_none() && r.t_ms < k.t_ms))
        });
        if twin.is_some() {
            // Same event read again, unless the known player's count over the
            // whole board window covers every row of them in it, this one too.
            let check = match known_role {
                Role::Victim if !k.revive => Some(Role::Victim),
                Role::Killer => Some(Role::Killer),
                _ => None,
            };
            let enough = check.and_then(|r| rise(known, r, k.t_ms)).is_some_and(|(r, a, b)| {
                let rows = (0..n).filter(|&j| usable(&m.kills[j]) && m.kills[j].t_ms > a && m.kills[j].t_ms <= b && same_known(&m.kills[j])).count() as i64;
                r >= rows
            });
            if !enough {
                m.kills[i].duplicate = true;
            }
        }
    }
}

/// Your pop-up events (by index into the round's events) with their
/// kill-feed rows and pop-up header reads (`crate::pairing`).
pub(crate) struct OwnPairs {
    /// The row (index into the round's kill-feed rows) each event pairs with.
    pub row: Vec<Option<usize>>,
    /// The header reads (index into `popup_heads`) each event has.
    pub heads: Vec<Vec<usize>>,
}

/// The kill-feed rows each kind of your events pairs with, and how far apart
/// (`row - event`, before and after) they can be. `me`: your name in the
/// lobby (`Lobby::me`), here and below.
pub(crate) fn rows_for(m: &Match, me: &str, kind: EventKind) -> (Vec<usize>, i64, i64) {
    let me = |n: &Option<String>| !me.is_empty() && n.as_deref() == Some(me);
    let usable = |k: &KillRec| !k.duplicate && !k.team_wipe;
    let rows = |f: &dyn Fn(&KillRec) -> bool| m.kills.iter().enumerate().filter(|(_, k)| usable(k) && f(k)).map(|(j, _)| j).collect::<Vec<usize>>();
    match kind {
        EventKind::Elim => (rows(&|k| !k.revive && !k.team_kill() && me(&k.killer) && !me(&k.victim)), 7_000, 7_000),
        EventKind::Revive => (rows(&|k| k.revive && me(&k.killer) && !me(&k.victim)), 6_000, 6_000),
        // The ASSIST pop-up shows a little before your teammate's row.
        EventKind::Assist => (
            rows(&|k| !k.revive && !k.self_kill && k.killer_team.as_deref() == Some(OWN_SLOT) && !me(&k.killer) && !k.player_involved && k.victim_team.as_deref().is_some_and(|v| v != OWN_SLOT)),
            crate::session::ASSIST_AFTER_MS + 1_000,
            crate::session::ASSIST_BEFORE_MS + 1_000,
        ),
        _ => (Vec::new(), 0, 0),
    }
}

/// How sure an assist is: its pop-up alone, or with your teammate's kill of
/// the same enemy in the kill feed.
const ASSIST_ALONE: f32 = 0.6;
const ASSIST_CONFIRMED: f32 = 0.9;

/// The kill-feed row each of your assists goes with (by index into the
/// round's events and rows): your teammate's kill of the enemy the pop-up
/// named, at that moment, one row to one pop-up. A title that was unclear
/// takes the one row its letters fit, one not read at all the only row
/// there; if more than one fits, none. A kill with no pop-up is no assist.
pub(crate) fn assist_rows(m: &Match, me: &str) -> Vec<Option<usize>> {
    assist_choices(m, me).0
}

/// How much alike an unclear title and the enemy it names are, at least.
const ASSIST_FITS: f32 = 0.5;

/// What a revive the board has no room for says.
pub(crate) const NO_CREDIT: &str = "No credit: they eliminated themselves";

/// Your revives of someone who had eliminated themselves (`KillRec::no_credit`).
/// One counts unless a board after it is full without it (without any of the
/// readings of its pop-up, that is).
fn uncredited_revives(m: &mut Match, me: Option<&str>) {
    use crate::session::{Event, EventStatus};
    const POP_UP_MS: i64 = 6_000;
    let rows: Vec<usize> = (0..m.kills.len()).filter(|&i| {
        let k = &m.kills[i];
        k.revive && k.no_credit && !k.duplicate && me.is_some() && k.killer.as_deref() == me
    }).collect();
    let mine: Vec<(i64, String)> = m.kills.iter().filter(|k| k.revive && !k.duplicate && me.is_some() && k.killer.as_deref() == me).filter_map(|k| Some((k.t_ms, k.victim.clone()?))).collect();
    for i in rows {
        let (t, who) = (m.kills[i].t_ms, m.kills[i].victim.clone().unwrap_or_default());
        let live = |e: &Event| e.kind == EventKind::Revive && !matches!(e.status, EventStatus::Removed | EventStatus::Duplicate | EventStatus::Misread);
        let near = |e: &Event| live(e) && (e.t_ms - t).abs() <= POP_UP_MS;
        let its = |e: &Event| near(e) && e.raw_detail.as_deref().or(e.detail.as_deref()).is_none_or(|n| name_similarity(n, &who) >= 0.6);
        let room = m.scoreboards.iter().filter(|s| !s.rejected && s.t_ms >= t).filter_map(|s| Some((s.t_ms, s.row.revives?))).all(|(at, n)| n > m.events.iter().filter(|e| live(e) && !its(e) && e.t_ms <= at).count() as i64);
        if room {
            m.kills[i].no_credit = false;
            continue;
        }
        // The pop-up of another one you brought back at that moment stays.
        let others = |e: &Event| !its(e) && e.raw_detail.as_deref().or(e.detail.as_deref()).is_some_and(|n| mine.iter().any(|(at, v)| *v != who && (e.t_ms - at).abs() <= POP_UP_MS && name_similarity(n, v) >= 0.6));
        for e in m.events.iter_mut().filter(|e| near(e) && !others(e) && !e.user_locked) {
            e.status = EventStatus::Removed;
            e.detail = Some(NO_CREDIT.into());
        }
    }
}

/// `assist_rows`, and the assists it left open because nothing was read of
/// their name and more than one enemy could be it: each with those rows.
fn assist_choices(m: &Match, me: &str) -> (Vec<Option<usize>>, Vec<(usize, Vec<usize>)>) {
    use crate::session::EventStatus;
    let (rows, before, after) = rows_for(m, me, EventKind::Assist);
    let heads = pop_up_pairs(m, me).heads;
    let mut out: Vec<Option<usize>> = vec![None; m.events.len()];
    let mut open = Vec::new();
    let mut order: Vec<usize> = (0..m.events.len())
        .filter(|&i| m.events[i].kind == EventKind::Assist && m.events[i].source != crate::types::Source::Scoreboard && !matches!(m.events[i].status, EventStatus::Removed | EventStatus::Inferred | EventStatus::Duplicate))
        .collect();
    // The named ones choose first, so that they leave a nameless one its row.
    order.sort_by_key(|&i| (m.events[i].detail.is_none(), m.events[i].t_ms));
    for i in order {
        let e = &m.events[i];
        let reads: Vec<&str> = heads[i].iter().map(|&h| m.popup_heads[h].name_raw.as_str()).chain(e.raw_detail.as_deref()).collect();
        let fits = |v: &str| match &e.detail {
            Some(d) => d == v,
            None => reads.is_empty() || reads.iter().any(|r| name_similarity(r, v) >= ASSIST_FITS),
        };
        let mut near: Vec<(&str, i64, usize)> = rows
            .iter()
            .filter(|j| !out.contains(&Some(**j)))
            .filter_map(|&j| m.kills[j].victim.as_deref().map(|v| (v, m.kills[j].t_ms - e.t_ms, j)))
            .filter(|(v, d, _)| (-before..=after).contains(d) && fits(v))
            .collect();
        near.sort_by_key(|(_, d, _)| d.abs());
        if near.iter().all(|(v, ..)| *v == near[0].0) {
            out[i] = near.first().map(|x| x.2);
        } else if e.detail.is_none() && reads.is_empty() && !e.user_locked {
            open.push((i, near.iter().map(|x| x.2).collect()));
        }
    }
    (out, open)
}

/// When your assists were whose name nothing was read of, with more than one
/// enemy a teammate killed at that moment.
pub(crate) fn open_assists(m: &Match) -> Vec<i64> {
    assist_choices(m, m.lobby.me()).1.into_iter().map(|(i, _)| m.events[i].t_ms).collect()
}

/// Chooses between those enemies for the assist at `t` by its title's letters,
/// each picture's as read: the one enemy they fit names it, and it goes with
/// his row from then on (`assist_rows`). None, or more than one: nothing
/// changes. The letters themselves are not kept.
pub(crate) fn choose_assist(m: &mut Match, t: i64, letters: &[String]) -> Option<String> {
    let (i, rows) = assist_choices(m, m.lobby.me()).1.into_iter().find(|(i, _)| m.events[*i].t_ms == t)?;
    let mut fit: Vec<String> = rows.iter().filter_map(|&j| m.kills[j].victim.clone()).filter(|v| letters.iter().any(|l| name_similarity(l, v) >= ASSIST_FITS)).collect();
    fit.sort();
    fit.dedup();
    let [name] = &fit[..] else { return None };
    m.events[i].raw_detail = Some(name.clone());
    Some(name.clone())
}

/// Your events that a pop-up shows (kills, revives, assists), each paired
/// with its kill-feed row, and the pop-up header reads that are theirs: one
/// rule for all of them (`crate::pairing`).
pub(crate) fn pop_up_pairs(m: &Match, me: &str) -> OwnPairs {
    use crate::session::EventStatus;
    let mut out = OwnPairs { row: vec![None; m.events.len()], heads: vec![Vec::new(); m.events.len()] };
    // An elim is there twice, from its pop-up and from its row
    // (`session::join_pop_ups` makes them one): each kind of reading pairs
    // with the rows on its own.
    let of_row = |s: crate::types::Source| matches!(s, crate::types::Source::Killfeed | crate::types::Source::Merged);
    for (kind, rowed) in [(EventKind::Elim, false), (EventKind::Elim, true), (EventKind::Revive, false), (EventKind::Assist, false)] {
        let ev: Vec<usize> = (0..m.events.len())
            .filter(|&i| {
                let e = &m.events[i];
                e.kind == kind && (kind != EventKind::Elim || of_row(e.source) == rowed) && e.source != crate::types::Source::Scoreboard && !matches!(e.status, EventStatus::Removed | EventStatus::Inferred)
            })
            .collect();
        let times: Vec<i64> = ev.iter().map(|&i| m.events[i].t_ms).collect();
        let (rows, before, after) = rows_for(m, me, kind);
        let row_times: Vec<i64> = rows.iter().map(|&j| m.kills[j].t_ms).collect();
        for (n, r) in crate::pairing::pair(&times, &row_times, before, after).into_iter().enumerate() {
            out.row[ev[n]] = r.map(|r| rows[r]);
        }
        let heads: Vec<usize> = (0..m.popup_heads.len()).filter(|&h| m.popup_heads[h].kind == kind).collect();
        let head_times: Vec<i64> = heads.iter().map(|&h| m.popup_heads[h].t_ms).collect();
        // Each event's own title, first seen at its time (none: the event came
        // from its row, or from a score line alone). A header before it, or
        // in another place, is another title's.
        let own: Vec<_> = times.iter().map(|t| heads.iter().map(|&h| &m.popup_heads[h]).find(|h| h.t_ms == *t).map(|h| h.at)).collect();
        let other = |e: usize, h: usize| own[e].is_some_and(|at| head_times[h] < times[e] || at.same_place(&m.popup_heads[heads[h]].at) == Some(false));
        for (n, e) in crate::pairing::heads_of(&times, &head_times, other).into_iter().enumerate() {
            if let Some(e) = e {
                out.heads[ev[e]].push(heads[n]);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    /// Skyway ranked, 2026-12-01: the killfeed read "Retsez_DihcIuza", the
    /// board RETSEZ_DIHCLUZA (and once RETSEZ_DLHCLUZA).
    /// Fangwai ranked, 2026-12-01: the board read YKODO (its tag after);
    /// the killfeed read "Ykodo_O" four times and "Ykodo" twice.
    #[test]
    fn a_name_the_board_cut_short_takes_its_ending() {
        let r = [("Ykodo_O", 4.0), ("Ykodo", 2.0), ("Ykod0LO", 1.0)];
        assert_eq!(super::longer_ending("Ykodo", r.into_iter()), "Ykodo_O");
        // A single read of a longer one is a run-on, not the name.
        assert_eq!(super::longer_ending("Ykodo", [("Ykodo", 3.0), ("Ykodog", 1.0)].into_iter()), "Ykodo");
        assert_eq!(super::longer_ending("Ykodo", [("Ykodo", 3.0), ("YkodoWW", 2.0)].into_iter()), "Ykodo");
    }

    /// Fortune ranked R2, 2026-12-01: your elim's row read once as
    /// "Al-Nugnudato -> HILL" (yigm, read right a second later). HILL is no
    /// cut of YlizprlaggCamd; "ato" and "nuuato" are cuts of Al-Nugnudato.
    #[test]
    fn a_loose_likeness_is_no_cut_off_name() {
        assert!(!super::cut_off_of("HILL", "YlizprlaggCamd"));
        assert!(super::cut_off_of("ato", "Al-Nugnudato") && super::cut_off_of("nuuato", "Al-Nugnudato"));
        assert!(!super::cut_off_of("Al-Nugnudato", "Al-Nugnudato"));
    }

    /// Galaxy ranked, 2026-12-02: ranked board rows lead with the RS, then
    /// the club tag ("25469 EEP ZEAL" is [JEEP] Zeal); "OH" is a whole name.
    #[test]
    fn a_letter_the_killfeed_misread_is_the_boards() {
        let spelt = |kf: &str, board: &str, reads: &[(&str, f32)]| super::board_letters(kf, board, &reads.iter().map(|&(r, n)| (r, n, r == board)).collect::<Vec<_>>());
        // Fangwai 2026-12-26 00:21, read once each way; Fortune 2026-12-04 20:57.
        assert_eq!(spelt("BehhvVim", "BELHVVIM", &[("BELHVVIM", 1.0), ("BehhvVim", 1.0), ("BelhvVim", 1.0)]), "BelhvVim");
        assert_eq!(spelt("Ritaulitb", "RITBULITB", &[("RITBULITB", 14.0), ("Ritaulitb", 2.0)]), "Ritbulitb");
        assert_eq!(spelt("WulliczVlcdnillg", "WULLICZVICDNILLG", &[("WULLICZVICDNILLG", 11.0), ("WulliczVlcdnillg", 2.0), ("WulliczVicdnillg", 3.0)]), "WulliczVicdnillg");
        // The board's own misread, against what the killfeed read more often.
        assert_eq!(spelt("TidkibrnMrebblap", "TIOKIBRNMREBBLNP", &[("TIOKIBRNMREBBLNP", 2.0), ("TidkibrnMrebblap", 9.0)]), "TidkibrnMrebblap");
        // Look-alikes and other lengths stay.
        assert_eq!(spelt("6nilogov_vuth", "GNILOGOV_VUTH", &[("GNILOGOV_VUTH", 9.0), ("6nilogov_vuth", 2.0)]), "6nilogov_vuth");
        assert_eq!(spelt("Ikkorukm_lT01", "IKKORUKM_ITOI", &[("IKKORUKM_ITOI", 8.0)]), "Ikkorukm_lT01");
        assert_eq!(spelt("Toze-717-lHEQ", "TCZE-717-IHEQ", &[("TCZE-717-IHEQ", 7.0), ("Toze-717-lHEQ", 3.0)]), "Toze-717-lHEQ");
        assert_eq!(spelt("Ykodo", "YKODO_O", &[("YKODO_O", 8.0)]), "Ykodo");
    }

    #[test]
    fn rs_then_club_tag_then_name() {
        assert_eq!(super::clean("25469 EEP ZEAL").as_deref(), Some("ZEAL"));
        assert_eq!(super::clean("*25469 EEP ZEAL").as_deref(), Some("ZEAL"));
        assert_eq!(super::clean("28,908 ZNHER POLDXRMAAZA").as_deref(), Some("POLDXRMAAZA"));
        assert_eq!(super::clean_min("OH#4770", 2).as_deref(), Some("OH"));
        assert_eq!(super::clean("OH"), None);
    }

    #[test]
    fn board_capitals_settle_i_and_l() {
        let b = [("RETSEZ_DIHCLUZA", 3.0), ("RETSEZ_DLHCLUZA", 1.0), ("RETSEZ DIHCLUZA", 1.0)];
        assert_eq!(super::settle_i_l("Retsez_DihcIuza", b.into_iter()), "Retsez_Dihcluza");
        // Not inside a word towards a capital I: the board read
        // rlejudzj.tipc as RIEJUDZJ.TIPC ten times.
        assert_eq!(super::settle_i_l("rlejudzj.tlpc", [("RIEJUDZJ.TIPC", 10.0)].into_iter()), "rlejudzj.tlpc");
        assert_eq!(super::settle_i_l("lpGecpett", [("IPGECPETT", 3.0)].into_iter()), "IpGecpett");
        assert_eq!(super::settle_i_l("leiasubh", [("LEIASUBH", 3.0)].into_iter()), "leiasubh");
        // No board read of the same spelling: left alone.
        assert_eq!(super::settle_i_l("Ilya", [("ISOT", 1.0)].into_iter()), "Ilya");
    }

    use super::*;

    use crate::session::{Event, EventStatus, Stats};
    use crate::types::Source;

    const BLUE: [u8; 3] = [32, 121, 158];
    const ORANGE: [u8; 3] = [213, 114, 28];
    const PINK: [u8; 3] = [200, 52, 132];

    fn kill(t: i64, k: &str, kc: [u8; 3], v: &str, vc: [u8; 3]) -> KillRec {
        KillRec { t_ms: t, killer_raw: k.into(), victim_raw: v.into(), killer_rgb: Some(kc), victim_rgb: Some(vc), ..Default::default() }
    }
    fn row(name: &str, rgb: Option<[u8; 3]>, own: bool) -> RosterRow {
        RosterRow { name: name.into(), rgb, own, stats: ScoreRow::default(), build: None, tag: None, rs: None, cells: false, drawn: None, y: None }
    }
    fn base() -> Match {
        Match {
            index: 1,
            label: "Match 1".into(),
            started_ms: 0,
            ended_ms: Some(600_000),
            end_kind: None,
            end_text: None,
            events: vec![],
            scoreboards: vec![],
            stats: Stats::default(),
            kills: vec![],
            roster_reads: vec![],
            chat: vec![],
            own_wipes: vec![], popup_heads: vec![],
            lobby: Lobby::default(),
            map: None, board_fills: vec![], objectives: vec![], through_by: None, cash: Default::default(), plates: vec![], opening_clock: None, health: Default::default(), awards: vec![], steals: vec![],
        }
    }
    fn scoreboard_read(t: i64) -> RosterRead {
        RosterRead {
            t_ms: t,
            rows: vec![
                row("AL-NUGNUDATO#8465", None, true),
                row("SIZTOLA#2013", Some([21, 146, 191]), false),
                row("ZTILLUDENLEZ#2731", Some([21, 146, 191]), false),
                row("NTC9V#8774", Some([209, 117, 28]), false),
                row("LAHCF_4#8618", Some([209, 117, 28]), false),
                row("BOL1DBRUS_W_ERD#1660", Some([209, 117, 28]), false),
                row("MODUMIEZTUMPALL#7160", Some([211, 62, 157]), false),
                row("IMAZAUT#5644", Some([211, 62, 157]), false),
                row("SNUECFOADITI#7977", Some([211, 62, 157]), false),
            ],
            teams: vec![],
        }
    }

    /// A killer the reader saw but couldn't read ("?", IQ on 2026-12-04):
    /// an enemy of that colour killed them, not a self-elimination. A
    /// two-letter name (JO) is kept as read.
    #[test]
    fn unread_and_two_letter_killers_are_enemies() {
        let mut m = base();
        m.roster_reads.push(scoreboard_read(5_000));
        m.kills.push(kill(70_000, crate::detector::UNREAD_KILLER, PINK, "SIZTOLA", BLUE));
        m.kills.push(kill(90_000, "JO", PINK, "Al-Nugnudato", BLUE));
        rebuild(&mut m, "Al-Nugnudato");
        for (k, killer) in m.kills.iter().zip([None, Some("JO")]) {
            assert!(!k.self_kill && !k.duplicate && !k.revive, "{k:?}");
            assert_eq!(k.killer.as_deref(), killer, "{k:?}");
            assert_eq!(k.killer_team.as_deref(), slot_for(PINK), "{k:?}");
        }
    }

    /// A round read by an older version and by this one (an update, a crash): the
    /// place left of the icon was seen empty here, so the older "?" for the
    /// same line is the one that goes.
    #[test]
    fn a_self_elimination_seen_stays_beside_an_older_unread_killer() {
        for older in [68_000, 74_000] {
            let mut m = base();
            m.roster_reads.push(scoreboard_read(5_000));
            m.kills.push(kill(older, crate::detector::UNREAD_KILLER, PINK, "SIZTOLA", BLUE));
            let seen = KillRec { second: true, killer_rgb: None, ..kill(71_000, "", PINK, "SIZTOLA", BLUE) };
            m.kills.push(seen);
            rebuild(&mut m, "Al-Nugnudato");
            let left: Vec<(i64, bool)> = m.kills.iter().filter(|k| !k.duplicate).map(|k| (k.t_ms, k.self_kill)).collect();
            assert_eq!(left, vec![(71_000, true)], "{:?}", m.kills);
        }
    }

    /// Monaco 2026-12-23 23:18, R1: the board read MoncuZpipb with a C twice and
    /// right once, the killfeed right in four pictures of one row. Fangwai
    /// 2026-12-26: BelhvVim, one board and two pictures.
    #[test]
    fn a_letter_goes_by_the_pictures_that_read_it() {
        let shown = |boards: &[&str], feed: &[&str]| {
            let mut m = base();
            for (i, n) in boards.iter().enumerate() {
                let mut r = scoreboard_read(5_000 + i as i64 * 30_000);
                r.rows.iter_mut().filter(|x| x.name == "LAHCF_4#8618").for_each(|x| x.name = n.to_string());
                m.roster_reads.push(r);
            }
            let reads = feed.iter().map(|n| ["SIZTOLA".to_string(), n.to_string()]).collect();
            m.kills.push(KillRec { reads, ..kill(24_000, "SIZTOLA", BLUE, feed[0], ORANGE) });
            rebuild(&mut m, "Al-Nugnudato");
            m.kills[0].victim.clone().unwrap_or_default()
        };
        assert_eq!(shown(&["MTNCUZPIPB", "MONCUZPIPB", "MTNCUZPIPB"], &["MoncuZpipb", "MoncuZpipb", "MoncuZpipb", "MoncuZpipb"]), "MoncuZpipb");
        assert_eq!(shown(&["BELHVVIM"], &["BehhvVim", "BelhvVim"]), "BelhvVim");
    }

    /// Kyoto 1568 2026-12-23 21:32, round 2: "RESPAWN AVAILABLE IN" over the board of
    /// a wiped team read as a dim pink row. Teams of four, so the club tag, read once
    /// as a name, was a fourth player of yours.
    #[test]
    fn a_banner_over_the_board_makes_no_team_larger() {
        let mut m = base();
        for t in [5_000, 60_000, 120_000, 180_000] {
            let mut r = scoreboard_read(t);
            if t > 5_000 {
                r.rows.push(row("RESPAWN AVAILABLE IN", Some([106, 50, 70]), false));
            }
            if t == 120_000 {
                r.rows.push(row("12,351 ATUFK", Some([21, 146, 191]), false));
            }
            m.roster_reads.push(r);
        }
        assert_eq!(slot_for([106, 50, 70]), slot_for(PINK));
        rebuild(&mut m, "Al-Nugnudato");
        let mut names: Vec<&str> = m.lobby.players.iter().map(|p| p.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names.len(), 9, "{names:?}");
        assert!(!names.iter().any(|n| n.eq_ignore_ascii_case("atufk")));
    }

    /// 2026-12-05 19:29, R1: YefZecr's first letters weren't read on some
    /// boards, and a teammate had left: he was two players, "Zecr" and "YefZecr".
    #[test]
    fn a_name_cut_short_on_some_boards_is_no_second_player() {
        let mut m = base();
        for (t, second, third) in [(5_000, "WCUILIR", "ZECR"), (9_000, "WCUILIR", "ZECR"), (60_000, "ZKUUCUKZOSLICG", "YEFZECR"), (90_000, "ZKUUCUKZOSLICG", "YEFZECR"), (120_000, "ZKUUCUKZOSLICG", "FZECR"), (150_000, "ZKUUCUKZOSLICG", "EFZECR")] {
            let mut r = scoreboard_read(t);
            for row in &mut r.rows {
                match row.name.as_str() {
                    "LAHCF_4#8618" => row.name = second.into(),
                    "BOL1DBRUS_W_ERD#1660" => row.name = third.into(),
                    _ => {}
                }
            }
            m.roster_reads.push(r);
        }
        m.kills.push(kill(24_000, "SIZTOLA", BLUE, "YefZecr", ORANGE));
        rebuild(&mut m, "Al-Nugnudato");
        let lobby = &m.lobby;
        let mut orange: Vec<&str> = lobby.players.iter().filter(|p| p.team.as_deref() == slot_for(ORANGE)).map(|p| p.name.as_str()).collect();
        orange.sort();
        assert_eq!(orange, ["NTC9V", "WCUILIR", "YefZecr", "ZKUUCUKZOSLICG"]);
    }

    /// Monaco 2026-12-23 23:18, R1 4:54 and 4:59: one line, "WulliczVicdnillg >
    /// HotGerere", its killer read "VpNniCg" over orange and "WulkczNcdnillg"
    /// after it, taken for two. Nobody on your team goes down twice without a
    /// revive the feed shows; an enemy can (their revives aren't shown).
    #[test]
    fn a_teammate_goes_down_once_unless_a_revive_came_between() {
        let rows = |by: [u8; 3], victim: &str, of: [u8; 3], revive: bool| {
            let mut m = base();
            m.roster_reads.push(scoreboard_read(5_000));
            let killer = if of == BLUE { "MODUMIEZTUMPALL" } else { "SIZTOLA" };
            for t in [70_000, 75_000] {
                m.kills.push(KillRec { second: true, ..kill(t, killer, by, victim, of) });
            }
            if revive {
                m.kills.push(KillRec { second: true, revive: true, ..kill(73_000, "ZTILLUDENLEZ", BLUE, victim, BLUE) });
            }
            rebuild(&mut m, "Al-Nugnudato");
            m.kills.iter().filter(|k| !k.duplicate && !k.revive).count()
        };
        assert_eq!(rows(PINK, "SIZTOLA", BLUE, false), 1);
        assert_eq!(rows(PINK, "SIZTOLA", BLUE, true), 2);
        assert_eq!(rows(BLUE, "IMAZAUT", PINK, false), 2);
    }

    /// The same, but the board shows two deaths: they were two lines.
    #[test]
    fn a_self_elimination_and_an_older_unread_killer_are_two_if_the_board_says_so() {
        let mut m = base();
        for (t, deaths) in [(5_000, 0), (90_000, 2)] {
            let mut r = scoreboard_read(t);
            r.rows.iter_mut().for_each(|row| row.stats = ScoreRow { elims: Some(0), deaths: Some(deaths), revives: Some(0), ..Default::default() });
            m.roster_reads.push(r);
        }
        m.kills.push(kill(64_000, crate::detector::UNREAD_KILLER, PINK, "SIZTOLA", BLUE));
        m.kills.push(KillRec { second: true, killer_rgb: None, ..kill(71_000, "", PINK, "SIZTOLA", BLUE) });
        rebuild(&mut m, "Al-Nugnudato");
        assert!(m.kills.iter().all(|k| !k.duplicate), "{:?}", m.kills);
    }

    #[test]
    fn own_row_is_you_and_uncoloured_rows_add_nobody() {
        let mut m = base();
        let mut r = scoreboard_read(5_000);
        r.rows[0].name = "28,043.1_AL-NUGNUDA-TO".into();
        r.rows.push(row("YIKES", None, false));
        r.rows.push(row("SPACE NEXT SCOREBOARD", None, false));
        m.roster_reads.push(r);
        rebuild(&mut m, "Al-Nugnudato");
        let names: Vec<&str> = m.lobby.players.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(m.lobby.players.iter().filter(|p| p.is_player).count(), 1, "{names:?}");
        assert!(!names.iter().any(|n| n.contains("YIKES") || n.contains("SCOREBOARD")), "{names:?}");
        assert_eq!(names.len(), 9, "{names:?}");
    }

    /// Real cases (2026-12-01): the row reader split "EKIN_THE" at its
    /// underscore into tag EKIN and name THE (Kyoto), and kept only the
    /// "#8481" of "YKODO_O" behind a tag YKODO (Fangwai). The other reads of
    /// the row settle both.
    #[test]
    fn row_reader_tags_that_were_names() {
        let mut m = base();
        let mut a = scoreboard_read(5_000);
        a.rows[7].name = "THE".into();
        a.rows[7].tag = Some("EKIN".into());
        a.rows[7].cells = true;
        a.rows[4].name = "OT*8481".into();
        a.rows[4].tag = Some("YKODO".into());
        a.rows[4].cells = true;
        let mut b = scoreboard_read(60_000);
        b.rows[7].name = "EKIN_THE".into();
        b.rows[4].name = "YKODO_O".into();
        m.roster_reads = vec![a, b];
        m.kills.push(kill(70_000, "Ykodo_O", ORANGE, "Al-Nugnudato", BLUE));
        m.kills.push(kill(90_000, "Ykodo_O", ORANGE, "SIZTOLA", BLUE));
        rebuild(&mut m, "Al-Nugnudato");
        let names: Vec<&str> = m.lobby.players.iter().map(|p| p.name.as_str()).collect();
        assert!(names.contains(&"EKIN_THE") && !names.contains(&"THE"), "{names:?}");
        assert!(names.iter().any(|n| n.starts_with("Ykodo")) && !names.iter().any(|n| n.contains("8481")), "{names:?}");
        assert_eq!(names.len(), 9, "{names:?}");
    }

    /// Real cases (2026-12-01): a club tag glued on in front of a name
    /// ("ÖÖNUZRPY", Skyway), and a row read as only its club tag ("STAAH",
    /// Kyoto) with the same E/A/D/R as the player's own row a second later.
    #[test]
    fn glued_tags_and_tag_only_rows_are_their_player() {
        assert!(crate::text::name_similarity("ÖÖNUZRPY", "NUZRPY") >= 0.72);
        let mut m = base();
        let stats = |e: i64, a: i64, d: i64, r: i64| ScoreRow { elims: Some(e), assists: Some(a), deaths: Some(d), revives: Some(r), ..Default::default() };
        let mut reads = Vec::new();
        for (t, name, st) in [(5_000, "IMAZAUT#5644", stats(1, 2, 1, 0)), (455_000, "STAAH.'", stats(4, 6, 2, 2)), (456_000, "IMAZAUT#5644", stats(4, 6, 2, 2)), (500_000, "STAAH", stats(5, 6, 2, 2)), (501_000, "IMAZAUT#5644", stats(5, 6, 2, 2))] {
            let mut r = scoreboard_read(t);
            r.rows[7].name = name.into();
            r.rows[7].stats = st;
            r.rows[3].name = if t == 455_000 { "ÖÖNTC9V".into() } else { "NTC9V#8774".into() };
            reads.push(r);
        }
        m.roster_reads = reads;
        rebuild(&mut m, "Al-Nugnudato");
        let names: Vec<&str> = m.lobby.players.iter().map(|p| p.name.as_str()).collect();
        assert!(!names.iter().any(|n| n.contains("STAAH") || n.contains("ÖÖ")), "{names:?}");
        assert_eq!(names.len(), 9, "{names:?}");
    }

    /// Real case (Kyoto, 2026-12-01): a pink row read twice as only its club
    /// tag ("STAAH"), never with the same numbers as anyone, while another
    /// read showed that tag in front of a teammate's name.
    #[test]
    fn a_board_name_read_in_another_teams_colour_is_no_second_player() {
        let tags = ClubTags::default();
        let mut b = Builder { tags: &tags, players: Vec::new(), votes: Vec::new(), variants: Vec::new() };
        let i = b.add("SOHSUPLUM", Some("purple"), 3.0, true, 1_000, true);
        assert_eq!(b.add("sohsuplum", Some("pink"), 1.0, false, 82_000, true), i);
        // Only the name itself: another in that colour is someone else.
        assert_ne!(b.add("bombadil", Some("pink"), 1.0, false, 90_000, true), i);
    }

    #[test]
    fn a_tag_seen_in_front_of_a_teammate_is_nobody() {
        let mut m = base();
        let mut reads = vec![scoreboard_read(5_000), scoreboard_read(200_000)];
        for (r, name) in reads.iter_mut().zip(["STAAH.'", "29,250 STAAH"]) {
            r.rows[7].name = name.into();
        }
        let mut c = scoreboard_read(600_000);
        c.rows[7].name = "30,5N STAAF IMAZAUT".into();
        c.rows.push(row("IMAZAUT#5644", Some([211, 62, 157]), false));
        reads.push(c);
        reads.extend([400_000, 450_000, 500_000].map(scoreboard_read));
        m.roster_reads = reads;
        rebuild(&mut m, "Al-Nugnudato");
        let names: Vec<String> = m.lobby.players.iter().map(|p| format!("{} {:?} {} {:?}", p.name, p.team, p.confirmed, p.aliases)).collect();
        assert!(!names.iter().any(|n| n.starts_with("STAAH")), "{names:#?}");
    }

    #[test]
    fn two_names_run_together_in_the_killfeed_name_nobody() {
        let mut m = base();
        let mut r = scoreboard_read(5_000);
        r.rows[1].name = "UERWMOHR".into();
        m.roster_reads.push(r);
        m.kills.push(kill(10_000, "LAHCF_4", ORANGE, "UERWMOHR WiggvBhu", BLUE));
        m.kills.push(kill(20_000, "LAHCF_4", ORANGE, "UERWMOHR WiggvBhu", BLUE));
        rebuild(&mut m, "Al-Nugnudato");
        assert!(m.lobby.players.iter().any(|p| p.name == "UERWMOHR"), "{:?}", m.lobby.players.iter().map(|p| &p.name).collect::<Vec<_>>());
    }

    #[test]
    fn a_clipped_tag_read_as_a_name_is_its_player() {
        let mut m = base();
        let mut r = scoreboard_read(5_000);
        r.rows[7].name = "PICDLAZZLXPUJ".into();
        r.rows[7].tag = Some("9T1RB".into());
        m.roster_reads.push(r);
        let mut r2 = scoreboard_read(9_000);
        r2.rows[7].name = "TIR".into();
        m.roster_reads.push(r2);
        rebuild(&mut m, "Al-Nugnudato");
        let names: Vec<&str> = m.lobby.players.iter().map(|p| p.name.as_str()).collect();
        assert!(!names.contains(&"TIR") && names.len() == 9, "{names:?}");
    }

    #[test]
    fn one_revive_row_read_three_ways_counts_once() {
        let mut m = base();
        // A teammate who left right after: never on a board read.
        m.kills.push(kill(10_000, "Al-Nugnudato", BLUE, "limu-cahclu-roh", BLUE));
        m.kills.push(kill(10_340, "Al-Nugnudato", BLUE, "u-cahclu- oh", BLUE));
        m.kills.push(kill(16_700, "ugnudato", BLUE, "limu-padu-roh", BLUE));
        // A different revive later is its own.
        m.kills.push(kill(40_000, "Al-Nugnudato", BLUE, "limu-cahclu-roh", BLUE));
        rebuild(&mut m, "Al-Nugnudato");
        let real: Vec<i64> = m.kills.iter().filter(|k| k.revive && !k.duplicate).map(|k| k.t_ms).collect();
        assert_eq!(real, vec![10_000, 40_000]);
        assert!(loosely_same("limu-padu-roh", "u-cahclu- oh") || loosely_same("limu-cahclu-roh", "limu-padu-roh"));
        assert!(!loosely_same("ItratgaYauhot", "pirpor-lihzpir"));
    }

    /// A faded name's colour reads wrong (Las Vegas 2026-12-04 21:43 R3
    /// 4:42: "Kuurak&az'pfuh" sampled [162,106,104], pink, for blue
    /// KuurakZazzuh). The colour picks between close names of different
    /// teams; with nobody close on the colour's team, the name's match stands.
    #[test]
    fn a_wrong_colour_never_throws_away_a_names_only_match() {
        let mut m = base();
        m.roster_reads.push(scoreboard_read(5_000));
        m.kills.push(kill(10_000, "ModumiezTumpall", PINK, "Ztil1udEn1ez", [162, 106, 104]));
        // Only a close likeness outweighs the colour: an orange "Iceman"
        // (0.57) is no pink ImaZaut ("Villi" for Billy, "EXTRACTED" for
        // Brcero, 0.56-0.60, when tried on 2026-12-08).
        m.kills.push(kill(20_000, "Iceman", ORANGE, "Siztola", BLUE));
        rebuild(&mut m, "Al-Nugnudato");
        assert_ne!(m.kills[1].killer.as_deref().map(str::to_uppercase).as_deref(), Some("IMAZAUT"));
        // The board gives no casing.
        assert_eq!(m.kills[0].victim.as_deref().map(str::to_uppercase).as_deref(), Some("ZTILLUDENLEZ"));
        assert_eq!(m.kills[0].victim_team.as_deref(), Some("blue"));
    }

    /// The board is the answer key (2026-12-07): a side whose best read
    /// names nobody on it ("fzzuh", Nozomi 2026-12-04 18:31, 9:45, for
    /// KuurakZazzuh) is the board player another picture of the row read;
    /// read as nobody in any picture, it's nobody, not a new name.
    #[test]
    fn a_row_names_the_board_player_its_other_pictures_read() {
        let mut m = base();
        m.roster_reads.push(scoreboard_read(5_000));
        let mut k = kill(10_000, "fzzuh", BLUE, "Lahcf_4", ORANGE);
        k.reads = vec![["fzzuh".into(), "Lahcf_4".into()], ["Siztola".into(), "Lahcf_4".into()], ["Sizto1a".into(), "Lahcf_4".into()]];
        m.kills.push(k);
        let mut k = kill(20_000, "Siztola", BLUE, "Tqzxwv", ORANGE);
        k.reads = vec![["Siztola".into(), "Tqzxwv".into()], ["Siztola".into(), "Wqp3".into()]];
        m.kills.push(k);
        // A player the board read missed, read the same in two pictures.
        let mut k = kill(30_000, "My_mohitb_zumc17", ORANGE, "Siztola", BLUE);
        k.reads = vec![["My_mohitb_zumc17".into(), "Siztola".into()], ["My_mohitb_zumc17".into(), "Siztola".into()]];
        m.kills.push(k);
        rebuild(&mut m, "Al-Nugnudato");
        assert_eq!(m.kills[0].killer.as_deref(), Some("Siztola"));
        assert_eq!(m.kills[1].killer.as_deref(), Some("Siztola"));
        assert_eq!(m.kills[1].victim, None);
        assert_eq!(m.kills[2].killer.as_deref(), Some("My_mohitb_zumc17"));
    }

    #[test]
    fn scoreboard_corrects_messy_killfeed_names() {
        let mut m = base();
        m.kills.push(kill(10_000, "Al-Nugnudato", BLUE, "LCcf_4", ORANGE));
        // Before any scoreboard: the misread stands.
        rebuild(&mut m, "Al-Nugnudato");
        assert_eq!(m.kills[0].victim.as_deref(), Some("LCcf_4"));
        // After a clean scoreboard read, the name is corrected (killfeed casing kept when exact).
        m.kills.push(kill(20_000, "Lahcf_4", ORANGE, "Siztola", BLUE));
        m.roster_reads.push(scoreboard_read(30_000));
        rebuild(&mut m, "Al-Nugnudato");
        assert_eq!(m.kills[0].victim.as_deref(), Some("Lahcf_4"));
        assert_eq!(m.kills[0].victim_team.as_deref(), Some("orange"));
        assert!(m.kills[0].player_involved && m.kills[0].team_involved);
        assert_eq!(m.lobby.teams.len(), 3);
        assert!(m.lobby.teams[0].own);
        let orange = m.lobby.teams.iter().find(|t| t.slot == "orange").unwrap();
        assert_eq!(orange.players.len(), 3);
        // A killfeed spelling with a misread glyph never names anyone.
        m.kills.push(kill(40_000, "Lahc\u{2022}_4", ORANGE, "Siztola", BLUE));
        m.kills.push(kill(50_000, "Lucky\u{e9}7", ORANGE, "Siztola", BLUE));
        m.kills.push(kill(55_000, "Lucky\u{e9}7", ORANGE, "Siztola", BLUE));
        rebuild(&mut m, "Al-Nugnudato");
        assert_eq!(m.kills[0].victim.as_deref(), Some("Lahcf_4"));
    }

    /// Club tags (Nozomi, 2026-11-30): the killfeed can read only a tag for
    /// the name, the board can glue a tag onto a name, and the killfeed's
    /// team-wipe rows drop "The".
    #[test]
    fn club_tags_and_short_team_names() {
        let mut m = base();
        let tagged = |name: &str, rgb: Option<[u8; 3]>, own: bool, tag: Option<&str>| RosterRow { tag: tag.map(String::from), ..row(name, rgb, own) };
        m.roster_reads.push(RosterRead {
            t_ms: 1_000,
            rows: vec![
                tagged("AL-NUGNUDATO", None, true, Some("FFOLK")),
                tagged("USAKP_GLURM00", Some(BLUE), false, Some("LRG")),
                tagged("IPROGICBGCIRAN", Some(BLUE), false, Some("DEEFM")),
                tagged("KUIM77H", Some(ORANGE), false, Some("NSERT")),
                tagged("FIRE", Some(ORANGE), false, Some("CALI6")),
                tagged("AMIRMOIPN", Some(PINK), false, None),
                tagged("KTECOEF", Some(PINK), false, None),
                tagged("EOXLAPMACUN", Some(PINK), false, None),
            ],
            teams: vec![
                RosterTeam { name: Some("The High Notes".into()), rgb: Some(BLUE), cash: Some(0) },
                RosterTeam { name: Some("The Ultra-Rares".into()), rgb: Some(PINK), cash: Some(0) },
            ],
        });
        // Another read has the name in parts, behind the same tag.
        m.roster_reads.push(RosterRead { t_ms: 1_500, rows: vec![row("AL-NUGNUDATO", None, true), tagged("USAKP GLURM00", Some(BLUE), false, Some("LRG"))], teams: vec![] });
        // A later read caught only the tag box of Agent's row.
        m.roster_reads.push(RosterRead { t_ms: 2_000, rows: vec![row("AL-NUGNUDATO", None, true), row("LRG", Some(BLUE), false), row("IPROGICBGCIRAN", Some(BLUE), false)], teams: vec![] });
        m.kills.push(kill(10_000, "LRG", BLUE, "KuiM77h", ORANGE));
        m.kills.push(kill(20_000, "XiapmaCun", PINK, "IprogicbGciran", BLUE));
        m.kills.push(kill(30_000, "Hi Notes", BLUE, "Ultra-Rares", PINK));
        rebuild(&mut m, "Al-Nugnudato");
        let names: Vec<&str> = m.lobby.players.iter().map(|p| p.name.as_str()).collect();
        assert!(!names.contains(&"LRG"), "{names:?}");
        let agent = m.lobby.players.iter().find(|p| p.tags.iter().any(|t| t == "LRG")).unwrap();
        assert_eq!(m.kills[0].killer.as_deref(), Some(agent.name.as_str()));
        assert!(names.contains(&"XiapmaCun"), "{names:?}");
        assert!(m.kills[2].team_wipe);
    }

    #[test]
    fn revive_detected_by_team_and_a_wipe_needs_its_line() {
        let mut m = base();
        m.roster_reads.push(scoreboard_read(1_000));
        m.kills.push(kill(10_000, "ZtilludEnlez", BLUE, "Al-Nugnudato", BLUE));
        m.kills.push(kill(20_000, "Al-Nugnudato", BLUE, "Modumieztumpall", PINK));
        m.kills.push(kill(22_000, "Siztola", BLUE, "Imazaut", PINK));
        m.kills.push(kill(25_000, "Al-Nugnudato", BLUE, "Snuecfoaditi", PINK));
        rebuild(&mut m, "Al-Nugnudato");
        assert!(m.kills[0].revive);
        // All three pinks down at once, and no "The X > The Y": no wipe.
        assert!(m.lobby.events.iter().all(|e| e.kind != LobbyEventKind::Wipe), "{:?}", m.lobby.events);
    }

    #[test]
    fn post_match_summary_columns() {
        // The greyed summary has no revives column: deaths read as revives.
        // Points never go down (a short read lost a digit).
        let mut m = base();
        m.ended_ms = Some(300_000);
        let mut live = scoreboard_read(100_000);
        let st = |e, d, r, o| ScoreRow { elims: Some(e), deaths: Some(d), revives: r, objective: Some(o), ..Default::default() };
        live.rows[3].stats = st(5, 7, Some(2), 2200);
        let mut short = scoreboard_read(200_000);
        short.rows[3].stats = st(6, 1110, None, 200);
        let mut summary = scoreboard_read(320_000);
        for r in summary.rows.iter_mut().filter(|r| !r.own) {
            r.rgb = Some([45, 89, 110]);
        }
        summary.rows[3].stats = ScoreRow { elims: Some(7), revives: Some(9), objective: Some(1900), ..Default::default() };
        m.roster_reads = vec![live, short, summary];
        rebuild(&mut m, "Al-Nugnudato");
        let p = m.lobby.players.iter().find(|p| p.name.starts_with("NTC9V")).unwrap();
        let s = p.stats.clone().unwrap();
        assert_eq!((s.elims, s.deaths, s.revives, s.objective), (Some(7), Some(9), Some(2), Some(2200)));
    }

    #[test]
    fn post_match_rows_read_cell_by_cell_keep_their_columns() {
        let mut m = base();
        m.ended_ms = Some(300_000);
        m.roster_reads.push(scoreboard_read(100_000));
        let mut post = scoreboard_read(320_000);
        for r in post.rows.iter_mut() {
            r.cells = true;
            if !r.own {
                r.rgb = Some([45, 89, 110]);
            }
        }
        post.rows[3].stats = ScoreRow { elims: Some(7), assists: Some(4), deaths: Some(9), revives: Some(2), objective: Some(1_900), ..Default::default() };
        m.roster_reads.push(post);
        rebuild(&mut m, "Al-Nugnudato");
        let p = m.lobby.players.iter().find(|p| p.name.starts_with("NTC9V")).unwrap();
        let s = p.stats.clone().unwrap();
        assert_eq!((s.elims, s.deaths, s.revives, s.objective), (Some(7), Some(9), Some(2), Some(1_900)));
    }

    #[test]
    fn leavers_and_backfillers_stay_on_the_team() {
        // Quick Cash: IMAZAUT leaves pink and ZTILLUDLAMT (a name close to
        // nobody) fills in; SNUECFOADITI's misread "SNUECFOADlTI" is one person.
        let mut m = base();
        for t in [10_000, 60_000, 90_000] {
            m.roster_reads.push(scoreboard_read(t));
        }
        m.chat.push(ChatRec { t_ms: 100_000, kind: ChatKind::Left, name_raw: "IMAZAUT".into() });
        m.chat.push(ChatRec { t_ms: 103_000, kind: ChatKind::Left, name_raw: "IMAZAUT".into() });
        for t in [200_000, 260_000, 320_000] {
            let mut r = scoreboard_read(t);
            r.rows.retain(|x| !x.name.starts_with("IMAZAUT"));
            r.rows.push(row("ZTILLUDLAMT#4444", Some([211, 62, 157]), false));
            if t == 260_000 {
                for x in r.rows.iter_mut().filter(|x| x.name.starts_with("SNUEC")) {
                    x.name = "SNUECFOADlTI#7977".into();
                }
            }
            m.roster_reads.push(r);
        }
        m.ended_ms = Some(400_000);
        rebuild(&mut m, "Al-Nugnudato");
        let pink = m.lobby.teams.iter().find(|t| t.slot == "pink").unwrap();
        assert_eq!(pink.players.len(), 4, "{:?}", pink.players);
        assert_eq!(pink.players.last().map(String::as_str), Some("IMAZAUT"), "leaver listed last");
        let ev = |k: LobbyEventKind| m.lobby.events.iter().filter(|e| e.kind == k).map(|e| e.player.clone().unwrap_or_default()).collect::<Vec<_>>();
        assert_eq!(ev(LobbyEventKind::Left), vec!["IMAZAUT"]);
        assert_eq!(ev(LobbyEventKind::Joined), vec!["ZTILLUDLAMT"]);
    }

    #[test]
    fn misread_revives_are_dropped() {
        // Fangwai: one real revive (you on a teammate) read several ways as
        // the row faded in, plus a "revived you" while you were alive.
        let mut m = base();
        m.roster_reads.push(scoreboard_read(1_000));
        m.kills.push(kill(42_000, "FFOLK Al- ugnu ato", BLUE, "Siztola", BLUE));
        m.kills.push(kill(43_000, "FFOL", BLUE, "Nugnudato", BLUE));
        m.kills.push(kill(49_000, "Al-Nugnudato", BLUE, "Siztola", BLUE));
        // A death, then picked up by a teammate whose name didn't read.
        m.events.push(Event { id: 1, t_ms: 113_000, kind: EventKind::Death, detail: None, raw_detail: None, team: None, source: Source::Popup, confidence: 0.9, status: EventStatus::Confirmed, range_start_ms: None, user_locked: false, user_who: None });
        m.kills.push(kill(119_000, "gnu", BLUE, "gnudat", BLUE));
        rebuild(&mut m, "Al-Nugnudato");
        let shown: Vec<(i64, &str, &str)> = m.kills.iter().filter(|k| !k.duplicate).map(|k| (k.t_ms, k.killer.as_deref().unwrap_or(""), k.victim.as_deref().unwrap_or(""))).collect();
        assert_eq!(shown.len(), 2, "{shown:?}");
        assert_eq!(shown[0], (42_000, "Al-Nugnudato", "Siztola"));
        assert_eq!((shown[1].0, shown[1].2), (119_000, "Al-Nugnudato"));
    }

    #[test]
    fn no_wipe_when_deaths_are_spread_out() {
        let mut m = base();
        m.roster_reads.push(scoreboard_read(1_000));
        m.kills.push(kill(20_000, "Al-Nugnudato", BLUE, "Modumieztumpall", PINK));
        m.kills.push(kill(60_000, "Siztola", BLUE, "Imazaut", PINK));
        m.kills.push(kill(100_000, "Al-Nugnudato", BLUE, "Snuecfoaditi", PINK));
        rebuild(&mut m, "Al-Nugnudato");
        assert!(m.lobby.events.iter().all(|e| e.kind != LobbyEventKind::Wipe));
    }

    #[test]
    fn leaver_from_scoreboard_and_chat() {
        let mut m = base();
        for t in [10_000, 60_000] {
            m.roster_reads.push(scoreboard_read(t));
        }
        for t in [120_000, 180_000, 240_000] {
            let mut r = scoreboard_read(t);
            r.rows.retain(|x| !x.name.starts_with("IMAZAUT"));
            m.roster_reads.push(r);
        }
        rebuild(&mut m, "Al-Nugnudato");
        let left: Vec<&LobbyEvent> = m.lobby.events.iter().filter(|e| e.kind == LobbyEventKind::Left).collect();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].player.as_deref(), Some("IMAZAUT"));
        assert_eq!(left[0].t_ms, 120_000);
        // Chat gives the precise time and replaces the scoreboard guess.
        m.chat.push(ChatRec { t_ms: 95_000, kind: ChatKind::Left, name_raw: "Imazaut".into() });
        rebuild(&mut m, "Al-Nugnudato");
        let left: Vec<&LobbyEvent> = m.lobby.events.iter().filter(|e| e.kind == LobbyEventKind::Left).collect();
        assert_eq!(left.len(), 1);
        assert_eq!((left[0].t_ms, left[0].source.as_str()), (95_000, "chat"));
    }

    /// Skyway 2026-12-04 20:57, 3:35: "HotGerere > Nmuka_taun_vibn". The
    /// board's full-screen read gave "NMUKA TAUN VIBNR0043" (underscores as
    /// gaps, "#0076" misread), the row reader "[NMUKA] TAUN_VIBN": the first
    /// word was taken for a club tag, and the kill named "Taun Vibnr0043".
    #[test]
    fn a_name_whose_first_part_looks_like_a_tag_stays_whole() {
        let mut m = base();
        let mut rd = scoreboard_read(1_000);
        rd.rows.push(row("NMUKA TAUN VIBNR0043", Some([193, 106, 25]), false));
        let mut tagged = row("TAUN_VIBN", Some([189, 102, 21]), false);
        tagged.tag = Some("NMUKA".into());
        let mut rd2 = scoreboard_read(2_000);
        rd2.rows.push(tagged);
        rd2.rows.push(row("NMUKA TAUN VIBN", Some([195, 107, 24]), false));
        m.roster_reads.extend([rd, rd2]);
        m.kills.push(kill(50_000, "Al-Nugnudato", BLUE, "Nmuka_taun_vibn", ORANGE));
        m.kills.push(kill(90_000, "Nmuka_taun_vibn", ORANGE, "Siztola", BLUE));
        rebuild(&mut m, "Al-Nugnudato");
        let names: Vec<&str> = m.lobby.players.iter().map(|p| p.name.as_str()).collect();
        assert!(names.iter().any(|n| n.eq_ignore_ascii_case("Nmuka_taun_vibn")), "{names:?}");
        assert!(!names.iter().any(|n| n.to_uppercase().starts_with("TAUN")), "{names:?}");
        assert!(m.kills[0].victim.as_deref().is_some_and(|v| v.eq_ignore_ascii_case("Nmuka_taun_vibn")), "{:?}", m.kills[0].victim);
    }

    #[test]
    fn popup_elim_gets_victim_from_killfeed() {
        let mut m = base();
        m.roster_reads.push(scoreboard_read(1_000));
        m.events.push(Event { id: 1, t_ms: 50_000, kind: EventKind::Elim, detail: None, raw_detail: None, team: None, source: Source::Popup, confidence: 0.7, status: EventStatus::Unverified, range_start_ms: None, user_locked: false, user_who: None });
        m.kills.push(kill(52_000, "Al-Nugnudato", BLUE, "Lahcf_4", ORANGE));
        rebuild(&mut m, "Al-Nugnudato");
        assert_eq!(m.events[0].detail.as_deref(), Some("Lahcf_4"));
        assert_eq!(m.events[0].team.as_deref(), Some("orange"));
    }

    /// Galaxy ranked, 2026-12-02: purple's label never read on the board
    /// ("THESHOCK&AWE"); its team-wipe row in the killfeed names it.
    #[test]
    fn a_team_unnamed_on_the_board_takes_its_wipe_row_name() {
        let mut m = base();
        m.roster_reads.push(scoreboard_read(1_000));
        m.kills.push(KillRec { t_ms: 300_000, killer_raw: "The Shock Awe".into(), victim_raw: "The Overdogs".into(), killer_rgb: Some([151, 69, 252]), victim_rgb: Some([0, 140, 196]), ..Default::default() });
        m.roster_reads[0].rows.push(row("TURBO", Some([140, 82, 214]), false));
        rebuild(&mut m, "Al-Nugnudato");
        assert_eq!(m.lobby.teams.iter().find(|t| t.slot == "purple").and_then(|t| t.name.as_deref()), Some("The Shock & Awe"));
    }

    /// Galaxy ranked, 2026-12-02: the third pink row read twice as only its
    /// club tag box, "(CFIJ$]". It names nobody; the team stays three.
    #[test]
    fn a_tag_box_alone_is_no_player() {
        assert_eq!(super::tag_box_only("(CFIJ$]").as_deref(), Some("CFIJ"));
        assert_eq!(super::tag_box_only("[LRG]").as_deref(), Some("LRG"));
        assert_eq!(super::tag_box_only("[LRG] AGENT"), None);
        assert_eq!(super::tag_box_only("CFIJ"), None);
        let mut m = base();
        let mut r = scoreboard_read(1_000);
        r.rows.push(row("(CFIJ$]", Some([211, 62, 157]), false));
        m.roster_reads.push(r);
        rebuild(&mut m, "Al-Nugnudato");
        assert!(!m.lobby.players.iter().any(|p| norm_alnum(&p.name).contains("CFIJ")), "{:?}", m.lobby.players.iter().map(|p| &p.name).collect::<Vec<_>>());
        assert_eq!(m.lobby.teams.iter().find(|t| t.slot == "pink").map(|t| t.players.len()), Some(3));
    }

    /// A name the user gave while watching stands over every read, and
    /// handing it back lets the reads name it again.
    #[test]
    fn a_name_given_by_hand_stands() {
        let mut m = base();
        m.roster_reads.push(scoreboard_read(1_000));
        m.events.push(Event { id: 1, t_ms: 50_000, kind: EventKind::Elim, detail: None, raw_detail: None, team: None, source: Source::Popup, confidence: 0.7, status: EventStatus::Unverified, range_start_ms: None, user_locked: true, user_who: Some("IMAZAUT".into()) });
        m.kills.push(kill(52_000, "Al-Nugnudato", BLUE, "Lahcf_4", ORANGE));
        rebuild(&mut m, "Al-Nugnudato");
        assert_eq!((m.events[0].detail.as_deref(), m.events[0].team.as_deref()), (Some("IMAZAUT"), Some("pink")));
        m.events[0].user_who = None;
        rebuild(&mut m, "Al-Nugnudato");
        assert_eq!(m.events[0].detail.as_deref(), Some("Lahcf_4"));
    }

    #[test]
    fn a_half_read_team_wipe_row_makes_no_player() {
        // Quick Cash 2026-12-04 16:00: no team names read off the board, and
        // wipe rows read only in part ("The Kingfish > The", "The KJhgfuish >
        // Awe") made players "The" and "Awe". One side a team, the other no
        // one on the board: a wipe.
        let mut m = base();
        m.roster_reads.push(scoreboard_read(1_000));
        m.kills.push(kill(50_000, "The Kingfish", BLUE, "The", [219, 110, 7]));
        m.kills.push(kill(60_000, "The KJhgfuish", BLUE, "Awe", PINK));
        m.kills.push(kill(70_000, "ihéå", [220, 112, 7], "The Kingfish", BLUE));
        // A real kill next to a team-like name stays a kill.
        m.kills.push(kill(80_000, "The Kingfish", BLUE, "Imazaut", PINK));
        rebuild(&mut m, "Al-Nugnudato");
        let wipes: Vec<bool> = m.kills.iter().map(|k| k.team_wipe).collect();
        assert_eq!(wipes, vec![true, true, true, false]);
        assert!(m.lobby.players.iter().all(|p| !["The", "Awe"].contains(&p.name.as_str())), "{:?}", m.lobby.players.iter().map(|p| &p.name).collect::<Vec<_>>());
    }

    #[test]
    fn killfeed_team_wipe_row_becomes_a_wipe() {
        let mut m = base();
        let mut r = scoreboard_read(1_000);
        r.teams = vec![
            RosterTeam { name: Some("The Jet Setters".into()), rgb: Some([21, 146, 191]), cash: Some(0) },
            RosterTeam { name: Some("The Overdogs".into()), rgb: Some([211, 62, 157]), cash: Some(0) },
        ];
        m.roster_reads.push(r);
        m.kills.push(kill(50_000, "te Jet Setters", BLUE, "The Overdogs", PINK));
        rebuild(&mut m, "Al-Nugnudato");
        rebuild(&mut m, "Al-Nugnudato"); // rebuilding must not lose evidence
        assert!(m.kills.iter().all(|k| k.team_wipe));
        assert!(m.lobby.players.iter().all(|p| !p.name.to_uppercase().contains("OVERDOGS")));
        let w: Vec<&LobbyEvent> = m.lobby.events.iter().filter(|e| e.kind == LobbyEventKind::Wipe).collect();
        assert_eq!(w.len(), 1);
        assert_eq!((w[0].team.as_deref(), w[0].by_team.as_deref()), (Some("pink"), Some("blue")));
    }

    /// Galaxy ranked 2026-12-22, R1: 37,400 on the last board, 51,915 on the
    /// list after it. Had the list not been read since, the board is newer.
    #[test]
    fn a_team_ends_with_the_cash_read_last_on_the_list_or_a_board() {
        use crate::cashpanel::{CashAt, CashPanel, Cashout, Holder, TeamCash};
        let mut m = base();
        let mut r = scoreboard_read(100_000);
        r.teams = vec![
            RosterTeam { name: Some("The Mighty".into()), rgb: Some([37, 154, 186]), cash: Some(37_400) },
            RosterTeam { name: Some("The Jet Setters".into()), rgb: Some([211, 62, 157]), cash: Some(31_825) },
        ];
        m.roster_reads.push(r);
        // It last changed before the board either way.
        let mut end = |cash, seen_ms| {
            let at = vec![CashAt { t_ms: 50_000, cash, running: None }];
            let ran = Cashout { cash: 18_000, holders: vec![Holder { team: "blue".into(), t_ms: 50_000, to_ms: 99_000 }], paid_ms: None };
            m.cash = CashPanel { teams: vec![TeamCash { team: "blue".into(), at, seen_ms, down: vec![] }], cashouts: vec![ran] };
            rebuild(&mut m, "Al-Nugnudato");
            crate::calibrate::recalibrate(&mut m);
            let cash = |slot: &str| m.lobby.teams.iter().find(|t| t.slot == slot).and_then(|t| t.cash);
            (cash("blue"), cash("pink"), m.stats.team_cash)
        };
        assert_eq!(end(51_915, 200_000), (Some(51_915), Some(31_825), Some(51_915)));
        assert_eq!(end(51_915, 100_000), (Some(51_915), Some(31_825), Some(51_915)));
        assert_eq!(end(19_400, 99_000), (Some(37_400), Some(31_825), Some(37_400)));
        // The board's number can't come of the list's: misread.
        assert_eq!(end(37_460, 99_000), (Some(37_460), Some(31_825), Some(37_460)));
    }

    /// Galaxy 2026-12-05 19:09, R1: no TAB board opened, nobody of orange in the
    /// feed, and orange first on the list.
    #[test]
    fn a_team_only_the_list_shows_is_in_the_recap() {
        use crate::cashpanel::{CashAt, CashPanel, TeamCash};
        let mut m = base();
        let at = vec![CashAt { t_ms: 50_000, cash: 51_650, running: None }];
        m.cash = CashPanel { teams: vec![TeamCash { team: "orange".into(), at, seen_ms: 60_000, down: vec![] }], cashouts: vec![] };
        rebuild(&mut m, "Al-Nugnudato");
        let orange = m.lobby.teams.iter().find(|t| t.slot == "orange").unwrap();
        assert_eq!((orange.cash, orange.name.as_deref(), orange.players.len()), (Some(51_650), None, 0));
    }

    /// A banner first read late in the wait to respawn is the wipe the feed
    /// showed (Las Vegas 2026-12-04 21:43, R3 4:52, 21 s; 2026-12-05 18:26, R2
    /// 1:31, 22 s). Back and wiped again 47 s after the line (the shortest seen,
    /// 2026-12-05 13:50, R2 0:33), it is another wipe.
    #[test]
    fn a_banner_read_late_is_the_wipe_the_feed_showed() {
        for (after, wipes) in [(21_300, 1), (22_200, 1), (46_600, 2)] {
            let mut m = base();
            let mut r = scoreboard_read(1_000);
            r.teams = vec![
                RosterTeam { name: Some("The Steamrollers".into()), rgb: Some([37, 154, 186]), cash: Some(0) },
                RosterTeam { name: Some("The Jet Setters".into()), rgb: Some([211, 62, 157]), cash: Some(0) },
            ];
            m.roster_reads.push(r);
            m.kills.push(kill(50_000, "The Jet Setters", PINK, "The Steamrollers", BLUE));
            m.own_wipes.push(50_000 + after);
            rebuild(&mut m, "Al-Nugnudato");
            assert_eq!(m.lobby.events.iter().filter(|e| e.kind == LobbyEventKind::Wipe).count(), wipes, "{after}: {:?}", m.lobby.events);
        }
    }

    /// Dec 4 21:43, R3: the board's "The Steamrollers" was read "The Lers"
    /// four times of five, which is close to "The Jet Setters" too. That
    /// team's wipes stay its own.
    #[test]
    fn a_wipe_goes_to_the_team_whose_name_it_is() {
        let mut m = base();
        let mut r = scoreboard_read(1_000);
        r.teams = vec![
            RosterTeam { name: Some("The Lers".into()), rgb: Some([37, 154, 186]), cash: Some(0) },
            RosterTeam { name: Some("The Jet Setters".into()), rgb: Some([211, 62, 157]), cash: Some(0) },
        ];
        m.roster_reads.push(r);
        m.kills.push(kill(50_000, "The Lers", BLUE, "The Jet Setters", PINK));
        rebuild(&mut m, "Al-Nugnudato");
        let w: Vec<_> = m.lobby.events.iter().filter(|e| e.kind == LobbyEventKind::Wipe).map(|e| (e.team.as_deref(), e.by_team.as_deref())).collect();
        assert_eq!(w, vec![(Some("pink"), Some("blue"))]);
    }

    /// Quick Cash 2026-12-04, 16 Mbps footage: one "HotGerere > Junjie" row
    /// read as "lurvie" then "lunjie", and one "> Paul" row as "Paul" then
    /// "P.ur". Each is one kill. A real double kill on two different players
    /// of one team stays two.
    #[test]
    fn a_kill_reread_with_a_misspelt_victim_counts_once() {
        let mut m = base();
        // No scoreboard names were read that game: only the feed names players.
        m.kills.push(kill(100_000, "Esme", PINK, "Max", BLUE));
        m.kills.push(kill(259_000, "HotGerere", BLUE, "Paul", ORANGE));
        m.kills.push(kill(260_000, "HotGerere", BLUE, "P.ur", ORANGE));
        m.kills.push(kill(683_000, "HotGerere", BLUE, "lurvie", PINK));
        m.kills.push(kill(685_000, "HotGerere", BLUE, "lunjie", PINK));
        m.kills.push(kill(686_000, "HotGerere", BLUE, "Esme", PINK));
        rebuild(&mut m, "HotGerere");
        let kept: Vec<&str> = m.kills.iter().filter(|k| !k.duplicate && !k.revive && !k.team_wipe).map(|k| k.victim.as_deref().unwrap_or("")).collect();
        assert_eq!(kept.len(), 4, "kept {kept:?}");
        assert!(kept.contains(&"Paul") && kept.contains(&"Esme"), "kept {kept:?}");
    }

    #[test]
    fn slots_from_real_colours() {
        assert_eq!(slot_for(BLUE), Some("blue"));
        assert_eq!(slot_for(ORANGE), Some("orange"));
        assert_eq!(slot_for(PINK), Some("pink"));
        assert_eq!(slot_for([140, 82, 214]), Some("purple"));
        assert_eq!(slot_for([200, 200, 200]), None);
    }
}

/// How long one killfeed row stays up: a second revive row by the same
/// reviver of a similar name within this is the same row read again.
const REVIVE_ROW_MS: i64 = 10_000;
/// About how long one kill-feed row stays up.
pub(crate) const KILL_ROW_MS: i64 = 9_000;

/// Two OCR spellings that may be one name: similar, or sharing a run of four
/// or more letters/digits.
fn loosely_same(a: &str, b: &str) -> bool {
    let (a, b) = (norm_alnum(a).to_lowercase(), norm_alnum(b).to_lowercase());
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if name_similarity(&a, &b) >= 0.6 {
        return true;
    }
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut best = 0;
    let mut prev = vec![0usize; b.len() + 1];
    for i in 1..=a.len() {
        let mut cur = vec![0usize; b.len() + 1];
        for j in 1..=b.len() {
            if a[i - 1] == b[j - 1] {
                cur[j] = prev[j - 1] + 1;
                best = best.max(cur[j]);
            }
        }
        prev = cur;
    }
    best >= 4
}
