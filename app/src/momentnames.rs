//! What a best moment is called. Two texts, both only from what the report
//! proves (`Facts`):
//!
//! * the name: a short call, as the commentators of a show would shout it, one
//!   from the lists of what it is;
//! * the line under it: dry and exact, always what happened first. About one
//!   in four has a remark behind the facts, where there is room.
//!
//! `NAMES` is the one place to change the words. All names that are true for a
//! moment stand in one order that its game's id decides, the rarest thing it is
//! first. `moments::give_names` gives it the first that no other highlight has,
//! and writes it in the report: from then on that is its name, whichever others
//! are found in the game later or go.

use crate::objectives::ObjectiveKind;

/// A steal this soon before it paid was a last-second one.
const LATE_MS: i64 = 5_000;
/// Two elims this close are quick ones, in seconds as the line gives them.
const QUICK_S: i64 = 5;
/// Facts in the line, at most, after what it was.
const FACTS: usize = 3;
/// A name is a call: this short, or it doesn't count.
const NAME_CHARS: usize = 25;
/// One of the old list.
const OLD_CHARS: usize = 26;
const NAME_WORDS: usize = 5;
/// One line in so many gets its remark, if the facts leave it this much room.
const REMARK_IN: usize = 4;
const REMARK_ROOM: usize = 62;

/// What makes a moment special, the most special first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A fight, and then your own steal just didn't go through.
    Missed,
    /// Your own steal that won it all.
    StoleTheWin,
    /// The last one alive, and the whole team was yours.
    AloneAll,
    /// The last one alive, and then you got somebody back up.
    Comeback,
    Alone,
    Solo,
    /// A late cashout that won it.
    Won,
    Stomp,
    /// Your own steal in the last seconds.
    LateSteal,
    OneThrow,
    /// A late cashout that put you through.
    Through,
    Many,
    Four,
    YourSteal,
    /// They didn't get your cashout.
    Held,
    /// All with one kind of gadget; of a specialization too.
    Gadget,
    Tool,
    /// You went down right after.
    Traded,
    /// Your team's cashout came of it.
    Cleared,
    Three,
    Several,
    Saved,
    /// Somebody back up in it.
    Raised,
    /// Hardly any health left.
    Low,
    Quick,
    Wipe,
    Two,
    /// Any elims: by what they were made with, where, how fast.
    With,
    Place,
    Timed,
}
use Kind::*;

impl Kind {
    /// From here on none is rarer than the others: their names stand together.
    fn common(self) -> bool {
        self as u8 >= Three as u8
    }

    /// What may stand behind the facts, for a name of this kind.
    fn remark(self) -> &'static str {
        match self {
            Missed => "It is not in the statistics.",
            StoleTheWin => "The rest of the round was a formality.",
            AloneAll | Alone => "Help was not available.",
            Comeback => "Headcount restored.",
            Solo => "That accounts for all of them.",
            Won => "The numbers agree.",
            Stomp => "Filed under short fights.",
            LateSteal => "There were earlier opportunities.",
            OneThrow => "One throw. That is efficient.",
            Through => "It counts the same as a comfortable one.",
            YourSteal => "Ownership has been updated.",
            Held => "The cashout stayed where it was.",
            Gadget | Tool => "Gadgets count the same.",
            Traded => "Still a good trade, on paper.",
            Cleared => "The money was the point.",
            Saved | Raised => "Revives are a statistic too.",
            Many => "The count is correct.",
            Four | Three | Several => "That needed an extra row.",
            Quick => "Barely time to write it down.",
            Wipe => "No further questions.",
            Two | With | Place | Timed | Low => "",
        }
    }
}

type When = fn(&Facts) -> bool;
const ANY: When = |_| true;

/// The names: a kind's, some of them only where more is true. The show's own
/// commentator calling the play (the owner, 28 December): who reads only this knows
/// what happened. All of them must be true for every moment they can stand on, be
/// ours and never a line of the game, and be kind to everybody in it. Filled in: {n}
/// elims, {L} the seconds from
/// the steal to the payout and {P} the same with its word, {cash}, {map}, {w} what
/// all were made with, {g} the gadget, {k} how many one throw got, {a} the x of a
/// 1vx. One that nothing fills, or that gets too long, isn't used.
#[rustfmt::skip]
pub const NAMES: &[(Kind, When, &[&str])] = &[
    (Missed, ANY, &["Oh, so close!", "And it slips away!", "The one that got away!", "Fingertips on the cash!", "Nearly robbed them blind!"]),
    (Missed, |f| f.missed == Some(true), &["Caught red-handed!"]),
    (StoleTheWin, ANY, &["Stole the whole thing!", "Stolen for the win"]),
    (StoleTheWin, |f| f.tournament, &["That steal wins it all!", "The title is stolen!", "Champions on a steal!"]),
    (StoleTheWin, |f| late(f) && !last_second(f), &["Won with {P} left"]),
    (StoleTheWin, last_second, &["At the very last second!"]),
    (AloneAll, ANY, &["Last one up, team wiped!", "Alone, and still a wipe!", "What a solo stand!"]),
    (Comeback, ANY, &["What a comeback!", "The team lives on!", "What a rescue", "They're back in it!", "The comeback is on"]),
    (Alone, ANY, &["Still standing!", "The last one delivers!", "All alone, and it works!", "The last one hangs on!", "It's not over yet!", "What nerves!"]),
    (Alone, against, &["What a 1v{a}!", "And the 1v{a} is won!"]),
    (Alone, |f| f.on("Seoul"), &["Seoul survivor"]),
    (Solo, ANY, &["The entire team, solo!", "What a solo wipe!", "One player did that!", "Every last one of them!", "A solo wipe in {map}!", "Taking on a whole team!", "They all fall to one!", "All three, all yours", "Clean sweep"]),
    (Solo, |f| f.elims == 3, &["Three up, three down!", "Unbelievable, all three!"]),
    (Won, ANY, &["And that's the game", "That's how you win it", "Cue the confetti"]),
    (Won, |f| f.tournament && stolen(f), &["That steal wins it all!", "The title is stolen!", "Champions on a steal!"]),
    (Won, |f| !f.tournament, &["That wins the match!"]),
    (Won, |f| f.tournament, &["That's the tournament!", "Champions, right there"]),
    (Stomp, ANY, &["There goes the team!", "Gone before you know it!", "All three, that fast!", "What teamwork!", "Swept in {map}!", "Flattened", "Steamrolled", "What just hit them", "Over before it started"]),
    (Stomp, |f| f.stomp_ms.is_some_and(|t| secs(t) <= 5), &["Too fast to follow!"]),
    (LateSteal, ANY, &["Stolen, {L} seconds left!", "Right before it pays!", "What timing!", "Snatched at the buzzer", "{P} to spare", "Down to the wire", "Just in time", "Buzzer beater"]),
    (OneThrow, ANY, &["{g} for {k}", "One {g}, {k} gone"]),
    (Through, ANY, &["And they're through!", "That sends them through!", "The run goes on"]),
    (Many, ANY, &["They just keep falling!", "Chaos in {map}!", "{n}! Count them", "Wreaking havoc", "Somebody stop this player", "On a tear", "And another, and another"]),
    (Many, |f| !f.went_down, &["What a run!"]),
    (Many, |f| f.elims == 5, &["High five"]),
    (Four, ANY, &["They just keep falling!", "Chaos in {map}!", "Wreaking havoc", "Somebody stop this player", "Four down!", "On a tear", "And another, and another"]),
    (Four, |f| !f.went_down, &["What a run!"]),
    (YourSteal, ANY, &["{cash} stolen!", "And that's a steal!", "The steal is good!", "Stolen in {map}!", "Stolen!", "Daylight robbery", "Right from under them", "{cash} changes hands", "Snatched away"]),
    (YourSteal, |f| f.elims > 0, &["What a steal!", "Fought for, and stolen!"]),
    (YourSteal, paid, &["Crime pays {cash}"]),
    (YourSteal, |f| f.on("Skyway"), &["Skyway robbery"]),
    (YourSteal, |f| f.on("Fortune"), &["A small fortune"]),
    (Held, ANY, &["Hands off", "Not on your watch"]),
    (Held, |f| f.held && f.elims > 1, &["The money is safe!", "The cashout holds!", "What a defense!", "The cashout goes through!", "Held to the end!", "Nobody takes this one!", "And it pays out!", "Locked down"]),
    (Held, defended, &["The steal falls apart!", "No steal this time!", "Broken up in time!", "That steal is off!"]),
    (Tool, ANY, &["The {g} does the job!", "That {g} worked!", "The {g} pays off!", "Taken out by the {g}!", "All thanks to the {g}!", "Courtesy of the {g}"]),
    (Tool, |f| f.used("Pyro Grenade"), &["Caught in the fire!", "The fire does the rest!", "Too hot to handle", "Playing with fire"]),
    (Tool, |f| f.used("RPG-7"), &["The rocket lands!", "What a rocket!", "Straight from the RPG!", "Rocket science!", "Air mail"]),
    (Tool, |f| f.used("Charge 'N' Slam"), &["Charge, slam, gone!", "The charge connects!", "Fully charged!"]),
    (Tool, |f| f.used("Explosive Mine"), &["The mine was waiting!", "The mine goes off!"]),
    (Tool, |f| f.used("Frag Grenade"), &["That frag lands!"]),
    (Tool, |f| f.elims > 1 && f.used("Frag Grenade"), &["The frag clears it out!"]),
    (Tool, |f| f.used("Guardian Turret"), &["That turret is working!", "The turret has it covered", "On guard!"]),
    (Tool, |f| f.used("Pyro Mine"), &["The pyro mine goes up!"]),
    (Tool, |f| f.used("C4"), &["That's the C4 going off!", "What a blast!"]),
    (Tool, |f| f.used("Shockwave"), &["What a shockwave!", "Making waves!"]),
    (Tool, |f| f.elims > 1 && f.used("Gas Grenade"), &["The gas gets them!"]),
    (Tool, |f| f.used("Breach Charge"), &["The breach charge blows!"]),
    (Tool, |f| f.elims == 1 && f.used("Defibrillator"), &["The defib takes one out!"]),
    (Tool, |f| f.used("Defibrillator"), &["A shock to the system!"]),
    (Tool, threw, &["What an arm", "What a throw", "Bullseye", "Right on target", "Heads up!"]),
    (Tool, |f| f.elims > 1 && f.used("Pyro Grenade"), &["Turning up the heat"]),
    (Tool, |f| f.used("Gas Grenade"), &["Something in the air"]),
    (Traded, ANY, &["Down, but not cheaply", "What a trade!", "Not without a fight", "{n} down, at a price", "Went down swinging", "Took some with you", "Out with a bang", "One heck of an exit"]),
    (Traded, |f| ![8, 11].contains(&f.elims), &["A {n} for one trade"]),
    (Traded, |f| [8, 11].contains(&f.elims), &["An {n} for one trade"]),
    (Traded, |f| f.wipe, &["Gone, but so are they"]),
    (Cleared, ANY, &["That clears the way!"]),
    (Cleared, paid, &["{cash} in the bank!", "There's the money!", "And the money follows!", "The team gets paid!", "{cash} richer!", "Cha-ching!", "{cash} for the team", "Money well earned", "Payday!", "That paid off"]),
    (Cleared, |f| !stolen(f), &["And now the cashout!"]),
    (Cleared, |f| f.elims > 1, &["Fight first, money after"]),
    (Cleared, |f| f.elims > 1 && paid(f), &["A fight worth {cash}!"]),
    (Cleared, stolen, &["The cashout is taken!"]),
    (Several, ANY, &["That makes {n} elims!", "Look at them drop!", "Elim after elim!", "Lighting up {map}"]),
    (Several, |f| f.elims == 3, &["Number three is out!", "Three of them, gone!", "Hat trick!", "Three down!", "That's a triple"]),
    (Several, |f| !f.went_down, &["No slowing down!", "On a roll"]),
    (Raised, ANY, &["Back in the fight", "To the rescue"]),
    (Raised, |f| f.revive_between, &["That revive pays off!", "Right back into it!", "A save in the middle!", "Fight, revive, fight"]),
    (Low, ANY, &["That was close!"]),
    (Low, |f| f.elims == 2, &["Two down on low health!"]),
    (Low, |f| low(f, 10) && f.health.is_some_and(|h| h.1), &["Barely standing!"]),
    (Low, |f| low(f, 10), &["Almost out of health!"]),
    (Quick, ANY, &["Two quick ones!", "Quick work!", "Right after the first!", "One, two, done", "Two, just like that", "Back to back", "Two in a heartbeat"]),
    (Quick, |f| secs(f.over_ms) <= 3, &["Two down in a flash!"]),
    (Quick, |f| secs(f.over_ms) <= 1, &["Two, almost at once!"]),
    (Quick, |f| secs(f.over_ms) <= 2, &["Blink once, miss both"]),
    (Wipe, ANY, &["And the team is wiped!", "That's everybody!", "Lights out in {map}!", "That finishes the team!", "Not one of them left!", "The whole team is out!", "The last one falls!", "Wiped out in {map}!", "That team is done!", "What a finish!", "All of them, gone!", "And down goes the team!", "No one gets away!", "And that's a wipe!", "Good night, everybody", "Send the next team"]),
    (Wipe, |f| (2..=4).contains(&f.elims), &["{n} down, team down!"]),
    (Wipe, |f| f.elims == 2, &["Two elims, one full wipe!"]),
    (Wipe, |f| f.revives > 0, &["A save and a wipe!"]),
    (Two, ANY, &["And the second falls!", "One after the other!", "That's two of them!", "And there's number two!", "Another one falls!", "{map}, two down!", "And one more!", "And both are down!", "Two down!", "That's a double", "And the other one", "There goes another", "Down they go", "One wasn't enough"]),
    (Two, |f| secs(f.over_ms) > QUICK_S, &["One down, then another"]),
    (Two, |f| f.revives > 0, &["And a teammate is up!", "Back on their feet!"]),
    (Two, |f| f.revives == 1, &["Two down, one back up!"]),
    (With, ANY, &["Watch that {w}!", "The {w} gets {n}!", "Here comes the {w}!", "One more for the {w}!", "That's the {w} at work", "Courtesy of the {w}", "The {w} strikes again"]),
    (With, |f| f.elims > 2, &["The {w} did all that!", "Make room for the {w}!", "Every one with the {w}"]),
    (With, |f| f.wipe && !f.went_down, &["The {w} settles it!"]),
    (With, |f| f.elims > 2 && !f.went_down, &["The {w} keeps going!"]),
    (With, |f| f.wipe, &["The {w} cleans up!"]),
    (With, |f| f.made("Sledgehammer"), &["Down comes the hammer!", "What a swing!", "The hammer hits again!", "Big swings, big hits!", "Hammered home!", "Hammer time", "Batter up!"]),
    (With, |f| f.made("Spear"), &["The spear reaches {n}!", "Straight to the point!"]),
    (With, |f| f.elims == 2 && f.made("Spear"), &["The spear strikes twice!"]),
    (With, |f| f.made("Sword"), &["Cut down by the sword!", "The sword does the work!", "A cut above!"]),
    (With, |f| f.made("Dagger"), &["Up close with the dagger", "Dagger out, {n} down!", "Sharp work!"]),
    (With, |f| f.elims == 2 && f.made("Dual Blades"), &["Both blades, both down!"]),
    (With, |f| f.made("Dual Blades"), &["Look at those blades!", "Twice as sharp!"]),
    (With, |f| f.made("Riot Shield"), &["The shield hits back!", "What a shield fight!", "Order is restored!", "Shields up!"]),
    (With, |f| f.made("Recurve Bow"), &["Straight off the bow!", "Another arrow lands!", "Straight as an arrow!", "Take a bow", "Arrow after arrow"]),
    (With, |f| f.made("Throwing Knives"), &["The knives find {n}!", "Knife after knife!"]),
    (With, |f| f.made("M134 Minigun"), &["The minigun opens up!", "Listen to that minigun!", "Nothing mini about it!"]),
    (With, |f| f.made("Flamethrower"), &["Up in flames!", "Out come the flames!", "Turning up the heat"]),
    (With, |f| f.made("Model 1887"), &["Party like it's 1887"]),
];

/// The names of before: no new highlight gets one that isn't above too, but one
/// that has it keeps it. {s}, {t} and {p} are times in words.
#[rustfmt::skip]
const OLD: &[(Kind, When, &[&str])] = &[
    (StoleTheWin, ANY, &["Stole the whole thing!", "Stolen at the end", "Stolen for the win", "The steal that won it", "They had it won", "What a time to steal", "The heist of the night", "Grand theft cashout"]),
    (StoleTheWin, late, &["Won with {p} left", "Snatched at the buzzer"]),

    (AloneAll, ANY, &["All on you, all done", "Who needs backup", "One player, whole team", "All alone, all of them", "Down to one, then none", "Nobody can stop this one", "Last one up, wiped them"]),
    (AloneAll, against, &["You won the 1v{a}!", "1v{a}, and it's yours", "Outnumbered? Hardly"]),

    (Comeback, ANY, &["Told you it wasn't over", "Never count you out", "Back from the brink", "What a rescue", "You kept them in it", "Still in this fight", "They're back in it!", "The comeback is on"]),

    (Alone, ANY, &["Last one up, no problem", "All eyes on you", "One left, still fighting", "It's all on you", "Last hope, and it delivers", "One left, one is enough", "You against the rest", "Don't count them out yet"]),
    (Alone, against, &["You won the 1v{a}!", "1v{a}, no problem", "Outnumbered, briefly"]),
    (Alone, |f| f.on("Seoul"), &["Seoul survivor"]),

    (Solo, ANY, &["You got everybody", "All three, all yours", "Leave some for the others", "One player, whole team", "That was all you", "They sent all three", "Clean sweep", "A one-player wrecking crew", "Somebody stop this player", "You took the lot"]),
    (Solo, |f| f.elims == 3 && secs(f.over_ms) <= 10, &["Whole team, {s}", "One, two, three, gone"]),

    (Won, ANY, &["That wins it!", "And that's the game", "That's how you win it", "It's all over", "Cue the confetti", "Game over, and it's yours"]),
    (Won, |f| f.tournament, &["That's the tournament!", "Champions, right there"]),

    (Stomp, ANY, &["Flattened", "Gone in {t}", "A whole team in {t}", "Rolled right over them", "Steamrolled", "What just hit them", "Hello, goodbye", "They never saw it coming", "Now that's teamwork"]),
    (Stomp, short, &["Blink and you missed it", "Over before it started", "That was quick", "Knockout, just like that"]),

    (LateSteal, ANY, &["Right at the buzzer", "Cutting it close", "{p} to spare", "With {p} left", "Down to the wire", "Just in time", "They nearly had it", "Buzzer beater", "Always steal late"]),

    (OneThrow, ANY, &["{g} for {k}", "What an arm", "What a throw", "One {g}, {k} gone", "Bullseye", "Special delivery", "Heads up!", "Right on target"]),

    (Through, ANY, &["You're still in this", "You're going through", "On to the next one", "The run goes on", "Not going home yet", "See you next round"]),

    (Many, ANY, &["{n}! Count them", "Lost count there", "Kept on going", "Wreaking havoc", "They keep on coming", "Somebody stop this player", "On a rampage", "Save some for the rest", "Can't stop, won't stop"]),
    (Many, |f| f.elims == 5, &["High five"]),

    (Four, ANY, &["Make that four", "Four down!", "On a tear", "And another, and another", "Somebody stop this player", "They keep on coming", "More than a team's worth", "Four in one go", "Table for four"]),

    (YourSteal, ANY, &["Yoink", "Stolen!", "That's yours now", "Finders keepers", "Daylight robbery", "Right from under them", "Sticky fingers", "Change of ownership", "Don't mind if you do", "Thanks for holding it", "{cash}, gone", "Say goodbye to {cash}", "{cash} changes hands", "Snatched away"]),
    (YourSteal, paid, &["Crime pays", "Crime pays {cash}"]),
    (YourSteal, |f| f.on("Skyway"), &["Skyway robbery"]),
    (YourSteal, |f| f.on("Fortune"), &["A small fortune"]),

    (Held, ANY, &["Hands off", "Not on your watch", "Nope, not today", "Back off", "Locked down", "Denied!", "No entry", "They wanted that one", "{cash} stays put", "Hold the line", "Look, don't touch", "Try the next one", "Security!"]),

    (Gadget, ANY, &["The right tool", "Straight off the belt", "Everything's a weapon", "Courtesy of the {g}", "Say hello to the {g}"]),
    (Gadget, threw, &["What an arm", "What a throw", "Bullseye", "Special delivery", "Right on target", "Heads up!", "Think fast!", "Here, catch!", "Delivered by hand"]),
    (Gadget, |f| f.used("Pyro Grenade"), &["Turning up the heat", "Too hot to handle", "Some like it hot", "Playing with fire"]),
    (Gadget, |f| f.used("Gas Grenade"), &["Something in the air"]),
    (Gadget, |f| f.used("RPG-7"), &["Air mail", "Right on target", "Special delivery"]),

    (Traded, ANY, &["Worth it", "Went down swinging", "Took some with you", "What a way to go", "Out with a bang", "{n} for one", "Going down fighting", "Good trade", "The last word", "One heck of an exit"]),
    (Traded, |f| f.wipe, &["Gone, but so are they"]),

    (Cleared, ANY, &["Follow the money", "Cha-ching!", "And the money, too", "{cash} for the team", "Fight first, money after", "Worth the trouble", "Big money", "Money well earned"]),
    (Cleared, paid, &["Payday!", "That paid off"]),

    (Three, ANY, &["Make that three", "Hat trick!", "And another one", "Three in a row", "Three down!", "Rack them up", "On a roll", "Down goes another", "That's a triple", "Three's a crowd", "They come in threes"]),
    (Saved, ANY, &["Back in the fight", "Up you get", "Fight, revive, fight", "Got your back", "Medic!", "Somebody owes you one", "To the rescue", "Off the bench"]),
    (Saved, |f| f.revives > 1, &["Everybody up!"]),
    (Quick, ANY, &["One, two, done", "Two, just like that", "Quick hands", "Back to back", "Double trouble", "Bang, bang", "Two in a heartbeat", "Next, please", "That was fast"]),
    (Quick, |f| secs(f.over_ms) <= 2, &["Don't blink", "Blink once, miss both"]),
    (Wipe, ANY, &["Lights out", "That's all of them", "Clear the floor", "Another team gone", "And that's the lot", "Nobody left to fight", "Good night, everybody", "Send the next team", "Team down!"]),
    (Two, ANY, &["Make that two", "Two down!", "That's a double", "Both of them", "And the other one", "There goes another", "Down they go", "Two for you", "One wasn't enough"]),
    (Two, |f| secs(f.over_ms) >= 8, &["Found the other one", "Here comes number two", "One down, one to go", "And you're next", "Not done yet"]),

    (With, ANY, &["{n} with the {w}", "Courtesy of the {w}", "The {w} strikes again", "Say hello to the {w}"]),
    (With, |f| f.made("Recurve Bow"), &["Take a bow", "Arrow after arrow"]),
    (With, |f| f.made("Model 1887"), &["Party like it's 1887"]),
    (With, |f| f.made("Sledgehammer"), &["Hammer time", "Batter up!", "Nailed it"]),
    (With, |f| ["Spear", "Dagger", "Sword"].iter().any(|w| f.made(w)), &["They got the point"]),
    (With, |f| f.made("Throwing Knives"), &["Knives out"]),
    (With, |f| f.made("CB-01 Repeater"), &["On repeat"]),
    (With, |f| f.made("Flamethrower"), &["Turning up the heat", "Getting warm in here"]),
    (With, |f| f.made("RPG-7"), &["Air mail"]),
    (With, |f| f.made("Riot Shield"), &["Shields up!"]),
    (Place, ANY, &["Live from {map}!", "Hello, {map}!", "{map} goes wild", "Lighting up {map}"]),
    (Place, |f| f.on("Vegas"), &["What happens in Vegas", "Jackpot!", "The house loses"]),
    (Timed, ANY, &["{n} in {s}", "{n}, {s}, done"]),
];

/// Rare names, each only for its moment. They are in neither list above, so no highlight gets one
/// by the way: `moments::give_names` keeps them apart.
#[rustfmt::skip]
const HIDDEN: &[(When, &str)] = &[
    (|f| !f.payback.is_empty(), "Revenge is a fool's game"),
    (|f| f.brother, "You're my brother"),
    // Two or more of them with both teammates down, and then that team was out.
    (|f| f.alone > 1 && f.wipe && !f.went_down, "Yeah, just me."),
    (|f| f.kinds().contains(&LateSteal), "Have some goddamn faith"),
    (|f| f.missed.is_some(), "I gave you all I had"),
    (|f| f.tournament && f.cash.as_ref().is_some_and(|c| c.yours && c.won), "One more score"),
    (|f| f.slammed, "Outta the damn way!"),
    // Never where the line under it speaks of your health.
    (|f| f.elims > 4 && f.carried && f.health.is_none(), "Lumbago"),
];
/// One game in so many may have one at all ...
const HIDDEN_IN: usize = 4;

/// Whether a game may have one of those lines. Its id alone says so, so a new read changes nothing.
pub fn hides(game: &str) -> bool {
    number(game, b"hidden").is_multiple_of(HIDDEN_IN)
}

/// Whether a name is one of them.
pub fn is_hidden(name: &str) -> bool {
    HIDDEN.iter().any(|h| h.1 == name)
}

fn late(f: &Facts) -> bool {
    f.cash.as_ref().and_then(|c| c.paid_after_ms).is_some_and(|t| t <= LATE_MS)
}
fn last_second(f: &Facts) -> bool {
    f.cash.as_ref().and_then(|c| c.paid_after_ms).is_some_and(|t| secs(t) == 1)
}
fn paid(f: &Facts) -> bool {
    f.cash.as_ref().is_some_and(|c| c.paid_after_ms.is_some())
}
fn against(f: &Facts) -> bool {
    f.one_team && f.alone > 1
}
fn stolen(f: &Facts) -> bool {
    f.cash.as_ref().is_some_and(|c| c.kind == ObjectiveKind::CashoutStolen)
}
fn defended(f: &Facts) -> bool {
    f.cash.as_ref().is_some_and(|c| c.kind == ObjectiveKind::CashoutDefended)
}
fn low(f: &Facts, most: i16) -> bool {
    !f.went_down && f.health.is_some_and(|h| h.0 <= most)
}
fn threw(f: &Facts) -> bool {
    ["Pyro Grenade", "Frag Grenade", "Gas Grenade"].iter().any(|g| f.used(g))
}
fn short(f: &Facts) -> bool {
    f.elims < 2 || secs(f.over_ms) <= 10
}

/// Weapons half of whose elims say it in the name; of any other one in four.
const UNUSUAL: [&str; 11] = ["Sledgehammer", "Spear", "Sword", "Dagger", "Dual Blades", "Riot Shield", "Recurve Bow", "Throwing Knives", "M134 Minigun", "Flamethrower", "Model 1887"];
/// Specializations that make elims themselves. One is enough for a name.
const SPECIAL: [&str; 4] = ["Charge 'N' Slam", "Guardian Turret", "Shockwave", "Winch Claw"];
/// As players say it, always behind "the". What isn't here (a fall) gives no name.
#[rustfmt::skip]
const WEAPONS: &[(&str, &str)] = &[
    ("AKM", "AKM"), ("M134 Minigun", "minigun"), ("Cerberus 12GA", "Cerberus"), ("Sledgehammer", "sledgehammer"), ("R .357", "revolver"), ("P90", "P90"), ("Spear", "spear"),
    ("M60", "M60"), ("KS-23", "KS-23"), ("Model 1887", "1887"), ("ShAK-50", "ShAK"), ("M26 Matter", "M26"), ("RPG-7", "RPG"), ("Chimera-XB", "Chimera"), ("XP-54", "XP-54"),
    ("Recurve Bow", "bow"), ("Flamethrower", "flamethrower"), (".50 Akimbo", "Akimbo"), ("Sword", "sword"), ("SR-84", "SR-84"), ("M11", "M11"), ("Lewis Gun", "Lewis gun"),
    ("ARN-220", "ARN"), ("V9S", "V9S"), ("FCAR", "FCAR"), ("BFR Titan", "Titan"), ("LH1", "LH1"), ("MGL32", "MGL32"), ("93R", "93R"), ("Dagger", "dagger"), ("CB-01 Repeater", "repeater"),
    ("CL-40", "CL-40"), ("Pike-556", "Pike"), ("FAMAS", "FAMAS"), ("SA1216", "SA1216"), ("SH1900", "SH1900"), ("Riot Shield", "riot shield"),
];
const GADGETS: &[(&str, &str)] = &[("Pyro Grenade", "pyro"), ("Frag Grenade", "frag"), ("Gas Grenade", "gas grenade"), ("RPG-7", "RPG"), ("C4", "C4"), ("Breach Charge", "breach charge"), ("Defibrillator", "defib"), ("Explosive Mine", "mine"), ("Pyro Mine", "pyro mine"), ("Gas Mine", "gas mine"), ("Charge 'N' Slam", "charge"), ("Guardian Turret", "turret"), ("Shockwave", "shockwave"), ("Winch Claw", "winch claw")];
/// Part of a map's name, and how it's called.
#[rustfmt::skip]
const MAPS: &[(&str, &str)] = &[
    ("Vegas", "Vegas"), ("Skyway", "Skyway"), ("Fortune", "Fortune"), ("Galaxy", "Galaxy Estates"), ("Fangwai", "Fangwai"), ("Nozomi", "Nozomi"),
    ("Kyoto", "Kyoto"), ("Monaco", "Monaco"), ("Seoul", "Seoul"), ("Bernal", "Bernal"), ("Horizon", "Horizon"), ("Starlight", "Starlight"),
];

/// The cashout of a moment.
#[derive(Debug, Clone, PartialEq)]
pub struct Cashed {
    pub kind: ObjectiveKind,
    pub yours: bool,
    /// Late, and it won it all or put you through.
    pub won: bool,
    pub through: bool,
    pub paid_after_ms: Option<i64>,
    pub amount: Option<i64>,
}

/// What surely happened.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    pub elims: usize,
    /// From the first to the last.
    pub over_ms: i64,
    /// So many of them as the last one alive, and whether all of one team.
    pub alone: usize,
    pub one_team: bool,
    /// A whole team, all yours.
    pub solo: bool,
    /// A whole team, your team's together, in this time.
    pub stomp_ms: Option<i64>,
    pub wipe: bool,
    /// Teammates you got back up after the first elim; whether between two.
    pub revives: usize,
    pub revive_between: bool,
    /// Around the cashout or the stomp.
    pub assists: usize,
    pub cash: Option<Cashed>,
    /// Your cashout ran, and paid.
    pub held: bool,
    pub went_down: bool,
    /// Only for a steal of yours that just failed (`Moment::missed`): whether you went down at the box.
    pub missed: Option<bool>,
    /// Won here means the tournament.
    pub tournament: bool,
    /// The gadget behind two or more of them, all one throw, and how many.
    pub one_throw: Option<(String, usize)>,
    /// So little health was left in it, and whether that was all you had at the end.
    pub health: Option<(i16, bool)>,
    /// All of them were made with this.
    pub with: Option<String>,
    /// The first gadget of yours in it, and how many elims were made with such.
    pub gadget: Option<(String, usize)>,
    pub map: Option<String>,
    /// The teammates an enemy had just taken down when you turned to that one and got them.
    pub payback: Vec<String>,
    /// And you got one of those teammates back up.
    pub brother: bool,
    /// One of them was with Charge 'N' Slam.
    pub slammed: bool,
    /// More of your team's elims in that time were yours than your teammates'.
    pub carried: bool,
}

impl Facts {
    /// What the player can look for on the Highlights page.
    pub fn sorts(&self) -> Vec<String> {
        [
            ("steal", self.cash.as_ref().is_some_and(|c| c.kind == ObjectiveKind::CashoutStolen)),
            ("wipe", self.solo || self.wipe || self.stomp_ms.is_some()),
            ("elims", self.elims > 2),
            ("revive", self.revives > 0),
            ("alone", self.alone > 0 && !self.went_down),
            ("late", late(self)),
        ]
        .into_iter()
        .filter_map(|(name, is)| is.then(|| name.to_string()))
        .collect()
    }

    /// Every kind it is, the most special first.
    fn kinds(&self) -> Vec<Kind> {
        let c = self.cash.as_ref();
        let yours = c.is_some_and(|c| c.yours && c.kind == ObjectiveKind::CashoutStolen);
        let won = c.is_some_and(|c| c.won);
        let defended = c.is_some_and(|c| c.kind == ObjectiveKind::CashoutDefended);
        let alone = self.alone > 0 && !self.went_down;
        let n = self.elims;
        let all = [
            (Missed, self.missed.is_some()),
            (StoleTheWin, yours && won),
            (AloneAll, alone && self.solo),
            (Comeback, alone && self.revives > 0),
            (Alone, alone),
            (Solo, self.solo),
            (Won, won),
            (Stomp, self.stomp_ms.is_some()),
            (LateSteal, yours && c.and_then(|c| c.paid_after_ms).is_some_and(|t| t <= LATE_MS)),
            (OneThrow, self.one_throw.is_some()),
            (Through, c.is_some_and(|c| c.through)),
            (Many, n > 4),
            (Four, n == 4),
            (YourSteal, yours),
            (Held, self.held || defended),
            (Gadget, n > 0 && self.one_throw.is_none() && self.gadget.as_ref().is_some_and(|g| g.1 == n)),
            (Tool, n > 0 && (self.gadget.as_ref().is_some_and(|g| g.1 == n) || self.special().is_some())),
            (Traded, self.went_down && n > 1),
            (Cleared, c.is_some() && !defended && n > 0),
            (Three, n == 3),
            (Several, n > 2),
            (Saved, self.revive_between || self.revives > 1),
            (Raised, self.revives > 0 && n > 1),
            (Low, n > 0 && low(self, 25)),
            (Quick, n == 2 && secs(self.over_ms) <= QUICK_S),
            (Wipe, self.wipe),
            (Two, n == 2),
            (With, n > 1),
            (Place, n > 1),
            (Timed, n > 1 && n < 4 && secs(self.over_ms) <= 12),
        ];
        all.into_iter().filter_map(|(k, is)| is.then_some(k)).collect()
    }

    fn on(&self, map: &str) -> bool {
        self.map.as_ref().is_some_and(|m| m.contains(map))
    }
    fn made(&self, with: &str) -> bool {
        self.with.as_deref() == Some(with)
    }

    fn used(&self, gadget: &str) -> bool {
        self.gadget.as_ref().is_some_and(|g| g.0 == gadget) || self.special() == Some(gadget)
    }
    /// All of them made with a specialization: which.
    fn special(&self) -> Option<&str> {
        self.with.as_deref().filter(|w| SPECIAL.contains(w))
    }
    /// Whether the weapon has its turn in the name: not every time, so it stays special.
    fn says_the_weapon(&self, game: &str) -> bool {
        let Some(w) = &self.with else { return false };
        let one_in = if UNUSUAL.contains(&w.as_str()) { 2 } else { 4 };
        number(game, format!("{w} {} {}", self.elims, self.over_ms / 1000).as_bytes()).is_multiple_of(one_in)
    }

    /// What a name has to fill in. None: this moment has no such thing.
    fn slot(&self, name: &str) -> Option<String> {
        let c = self.cash.as_ref();
        let known = |list: &[(&str, &str)], x: &str| list.iter().find(|w| w.0 == x).map(|w| w.1.to_string());
        // "1 seconds" is none.
        let digits = |ms: i64| Some(secs(ms)).filter(|&s| s > 1).map(|s| s.to_string());
        let left = c.and_then(|c| c.paid_after_ms);
        let time = |ms: i64| if secs(ms) == 1 { "one second".into() } else { format!("{} seconds", number_word(secs(ms))) };
        match name {
            "n" => Some(number_word(self.elims as i64)),
            "s" => Some(time(self.over_ms)),
            "t" => self.stomp_ms.map(time),
            "p" => left.map(time),
            "L" => left.and_then(digits),
            "P" => left.map(|ms| several(secs(ms), "second")),
            "cash" => c.and_then(|c| c.amount).map(money),
            "map" => MAPS.iter().find(|m| self.on(m.0)).map(|m| m.1.into()),
            "w" => self.with.as_ref().and_then(|w| known(WEAPONS, w)),
            "g" => self.one_throw.as_ref().or(self.gadget.as_ref()).map(|(g, _)| g.as_str()).or(self.special()).and_then(|g| known(GADGETS, g)),
            "k" => self.one_throw.as_ref().map(|(_, n)| number_word(*n as i64)),
            "a" => Some(self.alone.to_string()),
            _ => None,
        }
    }

    /// A name with everything in it, or none.
    fn filled(&self, name: &str, chars: usize) -> Option<String> {
        let mut out = String::new();
        let mut rest = name;
        while let Some((before, after)) = rest.split_once('{') {
            let (slot, end) = after.split_once('}')?;
            out = out + before + &self.slot(slot)?;
            rest = end;
        }
        out += rest;
        let out = out[..1].to_uppercase() + &out[1..];
        (out.chars().count() <= chars && out.split(' ').count() <= NAME_WORDS).then_some(out)
    }

    /// Every name that is true for it, each with its kind's remark: the rarest
    /// thing it is first, and within that as `game` has them. Where the
    /// weapon has its turn, an unusual one comes right behind what won it all, any
    /// other before the names of plain elims; otherwise it comes last.
    pub fn names(&self, game: &str) -> Vec<(String, &'static str)> {
        let kinds = self.kinds();
        let top = kinds.iter().filter(|k| matches!(k, StoleTheWin | AloneAll | Won)).count();
        let weapon = self.says_the_weapon(game);
        let unusual = self.with.as_deref().is_some_and(|w| UNUSUAL.contains(&w));
        let plain = top + kinds.len() + 1;
        let mut out: Vec<((usize, usize), String, &'static str)> = Vec::new();
        for (kind, when, list) in NAMES {
            let Some(rare) = kinds.iter().position(|k| k == kind).filter(|_| when(self)) else { continue };
            let rare = match kind {
                With if weapon && unusual => top,
                With if weapon => plain,
                With => usize::MAX,
                // Those three in their own order, all of them before the weapon.
                StoleTheWin | AloneAll | Won => kinds.iter().filter(|k| matches!(k, StoleTheWin | AloneAll | Won)).position(|k| k == kind).unwrap_or(0),
                // A team down, a revive or how close it was says more than two elims.
                Two => plain + 2,
                _ if kind.common() => plain + 1,
                _ => top + rare + 1,
            };
            for (text, name) in list.iter().filter_map(|t| self.filled(t, NAME_CHARS).map(|n| (t, n))) {
                if out.iter().all(|x| x.1 != name) {
                    out.push(((rare, number(game, text.as_bytes())), name, kind.remark()));
                }
            }
        }
        out.sort_by_key(|x| x.0);
        out.into_iter().map(|(_, name, remark)| (name, remark)).collect()
    }

    /// The hidden lines that are true for it, each with its place among all of them in this game.
    pub fn hidden(&self, game: &str) -> Vec<(usize, &'static str)> {
        HIDDEN.iter().filter(|h| h.0(self)).map(|h| (number(game, h.1.as_bytes()), h.1)).collect()
    }

    /// Whether a name it was given is still true, one of the old list too, and its remark.
    pub fn is_called(&self, name: &str) -> Option<&'static str> {
        if HIDDEN.iter().any(|h| h.1 == name && h.0(self)) {
            return Some("");
        }
        let kinds = self.kinds();
        [(NAMES, NAME_CHARS), (OLD, OLD_CHARS)].iter().flat_map(|(l, most)| l.iter().map(move |x| (x, *most))).filter(|(x, _)| kinds.contains(&x.0) && x.1(self)).find(|(x, most)| x.2.iter().any(|t| self.filled(t, *most).as_deref() == Some(name))).map(|(x, _)| x.0.remark())
    }

    /// Whether this name of its is about a cashout: stolen, held, won by or paid for.
    pub fn about_cash(&self, name: &str) -> bool {
        let kinds = self.kinds();
        let about = |k: Kind| matches!(k, Missed | StoleTheWin | Won | LateSteal | Through | YourSteal | Held | Cleared) && kinds.contains(&k);
        NAMES.iter().chain(OLD).any(|x| about(x.0) && x.1(self) && x.2.iter().any(|t| self.filled(t, OLD_CHARS).as_deref() == Some(name))) || ["Have some goddamn faith", "I gave you all I had", "One more score"].contains(&name)
    }

    /// What happened, in plain words: what it was, then its facts, always in
    /// this order.
    pub(crate) fn line(&self) -> String {
        let cash = self.cash.as_ref();
        let ending = match cash {
            Some(c) if c.won && self.tournament => " to win the tournament",
            Some(c) if c.won => " to win the match",
            Some(c) if c.through => " to get through",
            _ => "",
        };
        let what = cash.map(|c| match (c.kind, c.yours) {
            (ObjectiveKind::CashoutStolen, true) => "your steal",
            (ObjectiveKind::CashoutStolen, false) => "team steal",
            (ObjectiveKind::CashoutDefended, _) => "cashout defended",
            (_, true) => "your cashout",
            (_, false) => "team cashout",
        });
        let alone = self.alone > 0 && !self.went_down;
        let fight = if alone && self.solo {
            Some("solo team wipe as the last one alive".to_string())
        } else if alone && self.one_team {
            Some(format!("1v{}", self.alone))
        } else if alone {
            Some("last one alive".into())
        } else if self.solo {
            Some("solo team wipe".into())
        } else {
            self.stomp_ms.map(|t| format!("whole team down in {}", several(secs(t), "second")))
        };
        // The cashout is what it was, where the fight has no name of its own.
        let by_cash = fight.is_none() && !ending.is_empty();
        let mut parts: Vec<String> = fight.or(what.filter(|_| by_cash).map(String::from)).map(|lead| lead + ending).into_iter().collect();
        let lead = parts.len();
        match self.elims {
            0 => {}
            1 => parts.push("1 elim".into()),
            n => parts.push(format!("{n} elims in {}", several(secs(self.over_ms), "second"))),
        }
        let money = cash.and_then(|c| c.amount).map(money);
        let paid = match (what.filter(|_| !by_cash), money) {
            (Some(w), Some(m)) if cash.is_some_and(|c| c.kind == ObjectiveKind::CashoutDefended) => Some(format!("{m} {w}")),
            (Some(w), Some(m)) => Some(format!("{w} for {m}")),
            (Some(w), None) => Some(w.into()),
            (None, Some(m)) => Some(match cash.and_then(|c| c.paid_after_ms).filter(|&t| t <= LATE_MS) {
                Some(t) => format!("{m} paid {} later", several(secs(t), "second")),
                None => format!("{m} paid"),
            }),
            (None, None) if self.missed.is_some() => Some("your steal just missed".into()),
            (None, None) => self.held.then(|| "your cashout held".into()),
        };
        // Too much for one line: the assists go first, then the wipe. What came
        // of it always has its place.
        // By the length of a bar, a few points off.
        let health = self.health.filter(|_| !self.went_down).map(|(n, still)| match ((n + 2) / 5 * 5, still) {
            (..=5, true) => "with almost no health left".into(),
            (..=5, false) => "down to almost no health".into(),
            (n, true) => format!("with about {n} health left"),
            (n, false) => format!("down to about {n} health"),
        });
        let mut more = [
            (self.wipe && !self.solo && self.stomp_ms.is_none()).then(|| "team wipe".to_string()),
            (self.revives > 0).then(|| several(self.revives as i64, "revive")),
            (self.assists > 0).then(|| several(self.assists as i64, "assist")),
            self.went_down.then(|| "then down".into()),
        ];
        let room = FACTS - (parts.len() - lead) - usize::from(paid.is_some());
        let room = room - usize::from(health.is_some()).min(room);
        parts.extend(health);
        for gives_way in [2, 0, 1] {
            if more.iter().flatten().count() > room {
                more[gives_way] = None;
            }
        }
        parts.extend(more.into_iter().flatten());
        parts.extend(paid);
        // What it was made with is news only where there is little else, a
        // gadget wherever there is room.
        let gadget = self.one_throw.as_ref().map(|(g, _)| format!("one {g}")).or(self.gadget.as_ref().map(|(g, n)| if *n == self.elims { format!("with the {g}") } else { format!("{} with the {g}", number_word(*n as i64)) }));
        let with = self.with.as_ref().filter(|_| parts.len() < lead + 2).map(|w| format!("with the {w}"));
        parts.extend(gadget.filter(|_| parts.len() < lead + FACTS).or(with));
        // With nothing before it, there is no "then".
        if let Some(first) = parts.first_mut().filter(|p| *p == "then down") {
            *first = "you went down".into();
        }
        let line = parts.join(", ");
        line[..1].to_uppercase() + &line[1..]
    }
}

/// The end of the line for those you paid somebody back for (the owner, 29 December: "you still
/// get the little story, but it never makes a highlight and never changes a name").
const PAYBACK: &str = ", payback for ";

/// A line with no teammate's name in it, for what leaves this PC.
pub fn nameless(line: &str) -> &str {
    line.split(PAYBACK).next().unwrap_or(line)
}

fn secs(ms: i64) -> i64 {
    ((ms + 500) / 1000).max(1)
}

fn several(n: i64, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

fn money(x: i64) -> String {
    format!("${},{:03}", x / 1000, x % 1000)
}

fn number_word(n: i64) -> String {
    const WORDS: [&str; 13] = ["no", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve"];
    usize::try_from(n).ok().and_then(|i| WORDS.get(i)).map_or(n.to_string(), |w| w.to_string())
}

/// Always the same for the same game and thing (FNV-1a with a last stir; the
/// standard hash may change with the compiler).
fn number(game: &str, of: &[u8]) -> usize {
    let h = game.bytes().chain(of.iter().copied()).fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    let h = (h ^ (h >> 16)).wrapping_mul(0x85eb_ca6b);
    let h = (h ^ (h >> 13)).wrapping_mul(0xc2b2_ae35);
    (h ^ (h >> 16)) as usize
}

/// The first of its names that nobody has; where all are taken, the one that was
/// used the longest ago. `ago`: how long that is, 0 where it can't be used again
/// (in the same game), None where nobody has it.
pub fn free(names: &[(String, &str)], ago: impl Fn(&str) -> Option<usize>) -> Option<String> {
    let first = &names.first()?.0;
    let known: Vec<(&String, Option<usize>)> = names.iter().map(|n| (&n.0, ago(&n.0))).collect();
    let unused = known.iter().find(|n| n.1.is_none()).map(|n| n.0.clone());
    // The first of those equally long ago.
    let oldest = || known.iter().rev().filter(|n| n.1 != Some(0)).max_by_key(|n| n.1).map(|n| n.0.clone());
    unused.or_else(oldest).or_else(|| [format!("{first}, again")].into_iter().chain((3..).map(|n| format!("{first}, take {n}"))).find(|n| ago(n).is_none()))
}

/// What a moment is called.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Words {
    pub name: String,
    pub line: String,
}

/// The words for a game's moments, best first, each with the name it was given,
/// if it has one.
pub fn words(game: &str, moments: &[(Facts, Option<String>)]) -> Vec<Words> {
    let mut out: Vec<Words> = Vec::new();
    let mut remarks = Vec::new();
    for (f, given) in moments {
        let mut line = f.line();
        let names = f.names(game);
        let taken = |n: &str| out.iter().any(|w| w.name == n) || moments.iter().any(|m| m.1.as_deref() == Some(n));
        let name = given.clone().or_else(|| free(&names, |n| taken(n).then_some(0))).unwrap_or_else(|| line.clone());
        let remark = names.iter().find(|n| n.0 == name).map(|n| n.1).or_else(|| f.is_called(&name)).unwrap_or("");
        if !remark.is_empty() && !remarks.contains(&remark) && line.len() <= REMARK_ROOM && number(game, name.as_bytes()).is_multiple_of(REMARK_IN) {
            remarks.push(remark);
            // The payback has its place; the other lines stay as they are either way.
            if f.payback.is_empty() {
                line = format!("{line}. {remark}");
            }
        }
        if !f.payback.is_empty() {
            line = line + PAYBACK + &f.payback.join(" and ");
        }
        out.push(Words { name, line });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn elims(n: usize, over_s: i64) -> Facts {
        Facts { elims: n, over_ms: over_s * 1000, ..Default::default() }
    }
    fn steal(yours: bool) -> Cashed {
        Cashed { kind: ObjectiveKind::CashoutStolen, yours, won: false, through: false, paid_after_ms: None, amount: Some(12_000) }
    }

    fn unnamed(l: &[Facts]) -> Vec<(Facts, Option<String>)> {
        l.iter().map(|f| (f.clone(), None)).collect()
    }

    /// The payback stands at the end of the line, in a remark's place, and nothing else changes for it.
    #[test]
    fn a_payback_is_only_the_end_of_the_line() {
        let wipe = |payback: &[&str]| Facts { wipe: true, payback: payback.iter().map(|n| n.to_string()).collect(), ..elims(3, 28) };
        assert_eq!(wipe(&["Ann"]).line(), "3 elims in 28 seconds, team wipe");
        let mut remarks = 0;
        for g in (0..40).map(|g| format!("game {g}")) {
            let other = Facts { solo: true, wipe: true, ..elims(3, 9) };
            let was = words(&g, &unnamed(&[wipe(&[]), other.clone(), wipe(&[])]));
            let now = words(&g, &unnamed(&[wipe(&["Ann"]), other, wipe(&["Ann", "Bob"])]));
            assert_eq!([&now[0].line, &now[2].line], ["3 elims in 28 seconds, team wipe, payback for Ann", "3 elims in 28 seconds, team wipe, payback for Ann and Bob"]);
            assert_eq!((&now[1], now.iter().map(|w| &w.name).collect::<Vec<_>>()), (&was[1], was.iter().map(|w| &w.name).collect::<Vec<_>>()));
            assert!(now.iter().zip(&was).all(|(n, w)| w.line.starts_with(nameless(&n.line))));
            remarks += usize::from(was[0].line.contains(". "));
        }
        assert!(remarks > 0, "some of them had one");
    }

    /// Each of the hidden lines only for its own moment, and never by the way.
    #[test]
    fn a_hidden_line_is_true_and_spelt_as_it_is() {
        let lines = |f: &Facts| { let mut l: Vec<_> = f.hidden("g").into_iter().map(|h| h.1).collect(); l.sort(); l };
        let avenged = Facts { payback: vec!["Ann".into()], ..elims(2, 4) };
        assert_eq!(lines(&elims(2, 4)), [""; 0]);
        assert_eq!(lines(&avenged), ["Revenge is a fool's game"]);
        assert_eq!(lines(&Facts { brother: true, ..avenged.clone() }), ["Revenge is a fool's game", "You're my brother"]);
        let alone = Facts { alone: 2, wipe: true, ..elims(2, 9) };
        assert_eq!(lines(&alone), ["Yeah, just me."]);
        for not in [Facts { alone: 1, ..alone.clone() }, Facts { wipe: false, ..alone.clone() }, Facts { went_down: true, ..alone.clone() }] {
            assert_eq!(lines(&not), [""; 0]);
        }
        let own = |yours, after| Facts { cash: Some(Cashed { paid_after_ms: Some(after), ..steal(yours) }), ..elims(1, 0) };
        assert_eq!([lines(&own(true, LATE_MS)), lines(&own(true, LATE_MS + 1)), lines(&own(false, 1_000))], [vec!["Have some goddamn faith"], vec![], vec![]]);
        assert_eq!(lines(&Facts { missed: Some(false), ..elims(1, 0) }), ["I gave you all I had"]);
        let won = |yours, tournament| Facts { tournament, cash: Some(Cashed { kind: ObjectiveKind::CashoutStarted, yours, won: true, ..steal(true) }), ..Default::default() };
        assert_eq!([lines(&won(true, true)), lines(&won(true, false)), lines(&won(false, true))], [vec!["One more score"], vec![], vec![]]);
        assert_eq!(lines(&Facts { slammed: true, ..elims(1, 0) }), ["Outta the damn way!"]);
        let five = Facts { carried: true, ..elims(5, 20) };
        assert_eq!(lines(&five), ["Lumbago"]);
        for not in [Facts { elims: 4, ..five.clone() }, Facts { carried: false, ..five.clone() }, Facts { health: Some((9, false)), ..five.clone() }] {
            assert_eq!(lines(&not), [""; 0]);
        }
        // No list has one of them, so nothing but `moments::give_names` can give it.
        assert!(HIDDEN.iter().all(|h| h.1.chars().count() <= NAME_CHARS && !NAMES.iter().chain(OLD).any(|x| x.2.contains(&h.1))));
        // Given to one, it is its name, without a remark, as long as it is true.
        assert_eq!((five.is_called("Lumbago"), elims(5, 20).is_called("Lumbago")), (Some(""), None));
        let n = (0..4_000).filter(|i| hides(&format!("2026-12-04_17-{i}"))).count();
        assert!((900..1_100).contains(&n), "{n}");
    }

    #[test]
    fn the_words_are_short_and_plain() {
        for (kind, _, names) in NAMES {
            let any = Facts { health: Some((9, true)), missed: Some(false), ..Default::default() };
            assert!(!names.is_empty() && NAMES.iter().any(|x| x.0 == *kind && x.1(&any)), "{kind:?} always has one");
            assert!(names.iter().all(|n| n.contains('{') || (n.split(' ').count() <= NAME_WORDS && n.len() <= NAME_CHARS)), "{names:?}");
            assert!(kind.remark().len() <= 40 && !kind.remark().contains('!'));
        }
        let all: String = NAMES.iter().flat_map(|x| x.2.iter().copied().chain([x.0.remark()])).map(|w| w.to_lowercase() + "|").collect();
        for out in ["epic", "unstoppable", "masterclass", "legend", "dominat", "insane", "scotty", "june", "\u{2014}"] {
            assert!(!all.contains(out), "{out}");
        }
    }

    #[test]
    fn a_game_has_no_name_twice_and_a_given_one_stays() {
        let many: Vec<Facts> = (0..60).map(|i| elims(2, 3 + i)).collect();
        for game in ["2026-12-04_17-16-42", "2026-12-22_20-31-38"] {
            let w = words(game, &unnamed(&many));
            let all: std::collections::BTreeSet<&String> = w.iter().map(|w| &w.name).collect();
            assert_eq!(all.len(), many.len(), "{all:?}");
            // Behind another one now, times a little off: still called that.
            let mut again = unnamed(&[elims(3, 9)]);
            again.extend(many.iter().zip(&w).map(|(f, w)| (Facts { over_ms: f.over_ms + 90, ..f.clone() }, Some(w.name.clone()))));
            let again = words(game, &again);
            assert!(again[1..].iter().zip(&w).all(|(a, b)| a.name == b.name) && !all.contains(&again[0].name));
        }
        // Games differ.
        let first: std::collections::BTreeSet<String> = (0..20).map(|g| words(&format!("game {g}"), &unnamed(&many))[0].name.clone()).collect();
        assert!(first.len() > 5);
    }

    #[test]
    fn a_free_name_is_one_nobody_has() {
        let two = [("Yoink".to_string(), ""), ("Stolen!".to_string(), "")];
        let without = |t: &[&str]| free(&two, |n| t.contains(&n).then_some(0)).unwrap();
        assert_eq!((without(&[]), without(&["Yoink"])), ("Yoink".into(), "Stolen!".into()));
        assert_eq!(without(&["Yoink", "Stolen!"]), "Yoink, again");
        assert_eq!(without(&["Yoink", "Stolen!", "Yoink, again"]), "Yoink, take 3");
        assert_eq!(free(&[], |_| None), None);
        // All used before: the one the longest ago, never one of the same game.
        let ago = |a: usize, b: usize| free(&two, |n| Some(if n == "Yoink" { a } else { b })).unwrap();
        assert_eq!((ago(2, 9), ago(9, 2), ago(3, 3), ago(0, 1)), ("Stolen!".into(), "Yoink".into(), "Yoink".into(), "Stolen!".into()));
    }

    /// The filters of the Highlights page.
    #[test]
    fn what_it_can_be_found_by() {
        assert_eq!(elims(2, 4).sorts(), [""; 0]);
        assert_eq!(Facts { alone: 2, ..elims(3, 4) }.sorts(), ["elims", "alone"]);
        assert!(Facts { alone: 2, went_down: true, ..elims(2, 4) }.sorts().is_empty(), "down right after");
        let paid = |ms| Facts { cash: Some(Cashed { paid_after_ms: Some(ms), ..steal(true) }), ..elims(2, 4) }.sorts();
        assert_eq!((paid(LATE_MS), paid(LATE_MS + 1)), (vec!["steal".to_string(), "late".into()], vec!["steal".to_string()]));
    }

    #[test]
    fn a_name_never_claims_what_did_not_happen() {
        // Down right after: not the last one standing.
        let f = Facts { alone: 2, one_team: true, went_down: true, ..elims(2, 4) };
        assert_eq!((f.kinds()[0], f.line().as_str()), (Traded, "2 elims in 4 seconds, then down"));
        // A teammate's steal isn't yours, one long before the end not late.
        assert_eq!(Facts { cash: Some(steal(false)), ..elims(2, 9) }.kinds()[..2], [Cleared, Two]);
        assert_eq!(Facts { cash: Some(steal(true)), ..elims(2, 9) }.kinds()[..3], [YourSteal, Cleared, Two]);
        let late = Cashed { paid_after_ms: Some(1_000), ..steal(true) };
        assert_eq!(Facts { cash: Some(late), ..elims(2, 9) }.kinds()[0], LateSteal);
        // 9 s apart: nothing quick about it.
        assert!(!elims(2, 9).kinds().contains(&Quick) && elims(2, 4).kinds().contains(&Quick));
    }

    #[test]
    fn a_name_counts_right_and_reads_right() {
        let names = |f: Facts| f.names("game").into_iter().map(|n| n.0).collect::<Vec<_>>();
        let threw = |n: usize| names(Facts { one_throw: Some(("Pyro Grenade".into(), n)), ..elims(n, 2) });
        assert!(threw(2).contains(&"Pyro for two".to_string()) && threw(2).contains(&"One pyro, two gone".to_string()));
        assert!(threw(3).contains(&"Pyro for three".to_string()) && !threw(3).contains(&"Pyro for two".to_string()));
        // The line under a name says the seconds; the name calls the play.
        assert!([(2, 1), (2, 4), (3, 9)].iter().all(|&(n, s)| names(elims(n, s)).iter().all(|x| !x.contains("seconds"))));
        assert!([0, 1].iter().all(|&n| names(elims(n, 1)).is_empty()));
        // Only what is known is spoken of.
        assert!(names(elims(3, 4)).iter().all(|n| !n.contains(['{', '}', '$'])));
        let f = Facts { with: Some("Recurve Bow".into()), map: Some("Las Vegas Stadium".into()), ..elims(3, 4) };
        assert!(["Take a bow", "Lighting up Vegas"].iter().all(|n| names(f.clone()).contains(&n.to_string())), "{:?}", names(f));
        // The rarest first: the last one alive before three elims.
        let f = Facts { alone: 3, one_team: true, ..elims(3, 4) };
        let l = names(f);
        assert!(l.iter().position(|n| n == "What a 1v3!") < l.iter().position(|n| n == "Hat trick!"));
    }

    #[test]
    fn the_line_says_what_happened_in_one_order() {
        let c = Cashed { won: true, paid_after_ms: Some(32_000), ..steal(false) };
        let f = Facts { alone: 3, one_team: true, wipe: true, revives: 2, assists: 1, tournament: true, cash: Some(c), ..elims(3, 16) };
        assert_eq!(f.line(), "1v3 to win the tournament, 3 elims in 16 seconds, 2 revives, team steal for $12,000");
        // What it was made with only where there is room.
        let f = Facts { with: Some("Sledgehammer".into()), ..elims(2, 1) };
        assert_eq!(f.line(), "2 elims in 1 second, with the Sledgehammer");
        assert_eq!(Facts { wipe: true, ..f }.line(), "2 elims in 1 second, team wipe");
        // How close it was takes the place of a wipe or an assist.
        let f = Facts { wipe: true, health: Some((14, true)), revives: 1, ..elims(3, 9) };
        assert_eq!(f.line(), "3 elims in 9 seconds, with about 15 health left, 1 revive");
        assert_eq!(Facts { health: Some((14, false)), ..elims(2, 9) }.line(), "2 elims in 9 seconds, down to about 15 health");
        assert_eq!(Facts { health: Some((3, true)), ..elims(2, 9) }.line(), "2 elims in 9 seconds, with almost no health left");
        // Down in the end is never left out.
        let f = Facts { wipe: true, revives: 1, assists: 2, went_down: true, held: true, ..elims(2, 9) };
        assert_eq!(f.line(), "2 elims in 9 seconds, then down, your cashout held");
    }

    /// A gadget: named where it was all of it, said in the line where it was a
    /// part, and never mentioned where its icon wasn't read.
    #[test]
    fn a_gadget_is_said_where_it_was_read() {
        let pyro = |n: usize, all: usize| Facts { gadget: Some(("Pyro Grenade".into(), n)), ..elims(all, 4) };
        let names = |f: &Facts| f.names("game").into_iter().map(|n| n.0).collect::<Vec<_>>();
        assert_eq!((pyro(1, 1).line().as_str(), pyro(1, 3).line().as_str()), ("1 elim, with the Pyro Grenade", "3 elims in 4 seconds, one with the Pyro Grenade"));
        assert_eq!((pyro(1, 1).kinds(), pyro(1, 3).kinds().contains(&Gadget)), (vec![Gadget, Tool], false));
        assert!(names(&pyro(1, 1)).contains(&"Courtesy of the pyro".to_string()) && names(&pyro(1, 1)).contains(&"What a throw".to_string()) && names(&pyro(1, 1)).contains(&"Playing with fire".to_string()));
        // Set, not thrown; and one the list has no word for.
        let set = |g: &str| Facts { gadget: Some((g.into(), 1)), ..elims(1, 1) };
        assert!(names(&set("C4")).iter().all(|n| !n.contains("throw") && !n.contains("pyro")) && names(&set("C4")).contains(&"The C4 pays off!".to_string()));
        assert!(names(&set("Glitch Trap")).is_empty());
        // The gas mine makes elims like the other two, and had no word: its clip was
        // called "1 elim, with the Gas Mine" twice, as its name and in the line under it.
        assert!(names(&set("Gas Mine")).contains(&"Courtesy of the gas mine".to_string()));
        // A mine or a turret works while you are elsewhere: no throw, no aim.
        let turret = Facts { with: Some("Guardian Turret".into()), ..elims(1, 1) };
        for f in [set("Explosive Mine"), set("Gas Mine"), turret] {
            assert!(!names(&f).is_empty() && names(&f).iter().all(|n| !n.contains("throw") && !["What an arm", "Bullseye", "Right on target"].contains(&n.as_str())), "{:?}", names(&f));
        }
        assert!(names(&elims(1, 1)).is_empty() && !names(&elims(3, 4)).contains(&"What a throw".to_string()));
    }

    /// The owner, 28 December, on two elims, a revive and a cashout that was missed: "great clip.
    /// except for the fact that theres a negative payoff at the end".
    #[test]
    fn a_steal_that_just_fails_is_said_before_all_else() {
        let own: Vec<&str> = NAMES.iter().filter(|x| x.0 == Missed).flat_map(|x| x.2.iter().copied()).collect();
        let first = |f: &Facts, i: i32| f.names(&format!("game {i}")).remove(0).0;
        let f = Facts { missed: Some(false), ..elims(3, 19) };
        assert!((0..100).all(|i| own.contains(&first(&f, i).as_str()) && first(&f, i) != "Caught red-handed!"));
        assert!((0..100).any(|i| first(&Facts { missed: Some(true), ..f.clone() }, i) == "Caught red-handed!"));
        assert_eq!(Facts { missed: Some(true), went_down: true, ..elims(1, 0) }.line(), "1 elim, then down, your steal just missed");
        assert_eq!(Facts { missed: Some(true), went_down: true, ..Default::default() }.line(), "You went down, your steal just missed");
    }

    #[test]
    fn a_trade_of_eight_is_an_eight() {
        let trade = |n: usize| Facts { went_down: true, ..elims(n, 40) }.names("game").into_iter().map(|x| x.0).find(|x| x.ends_with(" for one trade"));
        assert_eq!([2, 7, 8, 9, 11, 12].map(trade), ["A two", "A seven", "An eight", "A nine", "An eleven", "A twelve"].map(|n| Some(format!("{n} for one trade"))));
    }

    // The owner, 28 December: "sometimes mention the name of the weapon used".
    #[test]
    fn the_weapon_is_in_the_name_now_and_then() {
        let first = |w: &str, i: i64, more: fn(&mut Facts)| {
            let mut f = Facts { with: Some(w.into()), ..elims(2, i % 9) };
            more(&mut f);
            f.names(&format!("game {i}")).remove(0).0
        };
        let own = |w: &str, n: &str| NAMES.iter().filter(|x| x.0 == With).any(|x| x.2.iter().any(|t| t.replace("{n}", "two").replace("{w}", w).eq_ignore_ascii_case(n)));
        let share = |w: &str| (0..400).filter(|&i| own(&w.replace("Sl", "sl"), &first(w, i, |_| ()))).count();
        assert!((70..=130).contains(&share("AKM")) && (160..=240).contains(&share("Sledgehammer")), "{} {}", share("AKM"), share("Sledgehammer"));
        // Of a common one only where nothing bigger happened, an unusual one there too.
        let alone = |w: &str| (0..200).filter(|&i| own(&w.replace("Sl", "sl"), &first(w, i, |f| f.alone = 1))).count();
        assert!(alone("AKM") == 0 && alone("Sledgehammer") > 60);
        // A team down says more than two elims.
        let two: Vec<&str> = NAMES.iter().filter(|x| x.0 == Two).flat_map(|x| x.2.iter().copied()).collect();
        assert!((0..100).all(|i| !two.contains(&Facts { wipe: true, ..elims(2, 9) }.names(&format!("game {i}"))[0].0.as_str())));
        // What won it all goes first.
        assert!((0..100).all(|i| !own("AKM", &first("AKM", i, |f| f.cash = Some(Cashed { won: true, ..steal(true) })))));
    }

    // A clip keeps the name it has, also one that is given no more.
    #[test]
    fn a_name_of_the_old_list_is_still_known() {
        assert!(elims(2, 4).is_called("Double trouble").is_some() && elims(3, 4).is_called("Double trouble").is_none());
        assert!(!elims(2, 4).names("game").iter().any(|n| n.0 == "Double trouble"));
        assert!(elims(2, 4).is_called("And both are down!").is_some() && elims(2, 4).is_called("Nobody knows this one").is_none());
        let late = Cashed { won: true, paid_after_ms: Some(4_000), ..steal(true) };
        assert!(Facts { cash: Some(late), ..elims(2, 4) }.is_called("Won with four seconds left").is_some());
    }

    #[test]
    fn a_remark_comes_seldom_and_behind_the_facts() {
        let said = |n: usize| {
            let f = elims(3, 3);
            let w = words(&format!("game {n}"), &unnamed(std::slice::from_ref(&f))).remove(0);
            assert!(w.line.starts_with(&f.line()));
            w.line != f.line()
        };
        let n = (0..400).filter(|&n| said(n)).count();
        assert!((60..=140).contains(&n), "{n} of 400");
        // No room behind a long line.
        let c = Cashed { won: true, ..steal(false) };
        let f = Facts { alone: 3, one_team: true, revives: 2, tournament: true, cash: Some(c), ..elims(3, 16) };
        assert!((0..40).all(|n| words(&format!("game {n}"), &unnamed(std::slice::from_ref(&f)))[0].line == f.line()));
    }
}
