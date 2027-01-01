//! Core library for Showcase (a fork of Finals Replay by QuentinSoftpaw).
//!
//! OCR is only the input. Everything it reads is a claim, and the logic layers
//! decide what actually happened; each layer can overrule what reached it.
//!
//! 1. **Where** (`detector::in_zone`): each kind of claim (a result, the death
//!    screen, an elim popup, the team-wipe bar, the match clock) only counts
//!    from the place and size it really appears at, measured from captures.
//!    The same words on a poster, in a tip or in rules text mean nothing.
//! 2. **Repeats** (`detector`, `feedstack`): a claim must hold across reads
//!    where one frame can lie (kill-feed rows are told apart by their place
//!    in the feed's stack, not by time; self-elims must stay killer-less;
//!    the respawn countdown separates deaths).
//! 3. **Game state** (`session::SessionManager`): claims must fit the game.
//!    The match clock (`ClockTrack`) is ground truth: one countdown is one
//!    game, and a result followed by the HUD or a still-running clock was a
//!    misread, so the round reopens and play held meanwhile is replayed.
//!    Popups after a result are results screens, not a new game. Map and
//!    mode come from votes and from where they were read.
//! 4. **Cross-checks** (`calibrate`, `lobby`, `session::reconcile_with_killfeed`):
//!    working a round out weighs the scoreboard (final say on counts), the killfeed
//!    (exact times and names) and screen reads against each other: one event
//!    read twice counts once, but only down to what the scoreboard shows.
//!    Only live play and the after-game read do it (`Session::recompute`): a
//!    round once read stays as it was read.
//! 5. **Healing** (`store::upgrade_sessions`): at startup, after a game and after its read,
//!    older reports' record and totals are brought up to date
//!    (`session::LOGIC_VERSION`, `Session::sum_up`), and
//!    mistakes that span reports are undone: a results-screen echo is folded
//!    back, a game split by a misread result is joined (clock first, then the
//!    scoreboard carrying on). Never before the recordings of both were read.
//!
//! Pure logic (testable without the game): `types`, `hud`, `text`, `detector`,
//! `session`, `calibrate`, `lobby`, `ranked`, `settings`, `store`.
//! Windows plumbing: `clock`, `ocr`, `encoder`, `audio`, `capture`, `game`,
//! `diagnostics`, `engine`. The network: `updates`, and nothing else.

pub mod accuracy;
pub mod action;
pub mod namematch;
pub mod after;
pub mod align;
pub mod audio;
pub mod avcc;
pub mod awards;
pub mod beat;
pub mod bigblocks;
pub mod calibrate;
pub mod cashbars;
pub mod cashpanel;
pub mod capture;
pub mod cardtry;
pub mod clip;
pub mod clipshow;
pub mod compare;
pub mod clock;
pub mod ctc;
pub mod desktop;
pub mod detector;
mod drawn;
pub mod diagnostics;
pub mod edit;
pub mod encoder;
pub mod encoder_hw;
pub mod health;
pub mod engine;
pub mod export;
pub mod firstdown;
pub mod folder;
pub mod fordiscord;
pub mod folders;
mod four;
pub mod game;
pub mod goback;
pub mod hp;
pub mod hud;
pub mod identity;
pub mod layout;
pub mod lifecycle;
pub mod lobby;
pub mod loudness;
pub mod objectives;
pub mod pairing;
pub mod momentnames;
pub mod montages;
pub mod moments;
pub mod logging;
pub mod ocr;
#[cfg(feature = "paddle")]
pub mod paddle;
pub mod opening;
pub mod ownsteal;
pub mod overhead;
pub mod pixelcheck;
pub mod clubtags;
pub mod plates;
pub mod crash;
pub mod feedback;
pub mod film;
pub mod feedicon;
pub mod killicon;
pub mod madewith;
pub mod slots;
pub mod loadout;
pub mod dragpics;
pub mod feedpics;
pub mod feedstack;
pub mod postmatch;
pub mod progress;
pub mod ranked;
pub mod rankpanel;
pub mod readahead;
pub mod readqueue;
pub mod scale;
pub mod session;
mod sink_tap;
pub mod shrink;
pub mod space;
pub mod settings;
pub mod shorter;
pub mod stage;
pub mod startup;
pub mod stood;
pub mod story;
pub mod store;
pub mod text;
pub mod track_writer;
pub mod tracks;
pub mod types;
pub mod updates;
mod video_file;
pub mod voice;
pub mod waits;

#[cfg(test)]
mod review_tests;
