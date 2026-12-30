// The round told like the game's end screen (ui/recap.js).
import { test } from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
globalThis.gone = (e) => e.status === "removed";
const need = createRequire(import.meta.url), clock = (ms) => `${Math.floor(ms / 60000)}:${String(Math.floor(ms / 1000) % 60).padStart(2, "0")}`;
Object.assign(globalThis, { clock, esc: String, fmt: String, money: (n) => "$" + n, kd: (a, b) => (a / Math.max(1, b)).toFixed(2), teamRgb: () => "#fff", teamText: () => "#fff", teamLabel: (m, s) => "Team " + s, placeLabel: (p) => p + "th place", Motion: { off: () => true }, LEAD: () => 0 });
globalThis.BestMoments = { round: (l) => l }; globalThis.Marks = { DRAW: {} };
globalThis.Rounds = need("../ui/rounds.js").Rounds; globalThis.Game = need("../ui/game.js").Game;
const { Recap } = need("../ui/recap.js");
const text = (html) => html.replace(/<title>.*?<\/title>|<[^>]+>/g, " ").replace(/\s+/g, " ").trim();
// The recap of a round as the page has it, before it plays (or at `t`).
function drawn(m, { t = null, shown = {}, more = {}, why = [], stood } = {}) {
  const parts = {}, node = () => ({ style: {}, classList: { toggle() {} }, setAttribute() {}, hidden: true, innerHTML: "", textContent: "" });
  globalThis.$ = (q) => (parts[q] ||= node()); globalThis.$$ = () => [];
  const el = node(), s = { matches: [m], totals: m.stats, tournament: true, ...more };
  Recap.mount(el, { session: s, why, stood, shown: { unread: false, unsure: [[]], place: null, ...shown } }, 0, { seek() {} }); Recap.at(t, 0);
  return { page: text(el.innerHTML), title: parts[".rc-t"]?.textContent, table: text(parts[".rc-tb"]?.innerHTML || ""), html: el.innerHTML };
}
const player = (name, elims) => ({ name, stats: { elims } });
const round = (over = {}) => ({ started_ms: 0, ended_ms: 100e3, events: [], kills: [],
  objectives: [{ kind: "cashout_complete", team: "pink", cash: 8000, t_ms: 60e3 }],
  cash: { teams: [{ team: "blue", seen_ms: 100e3, at: [{ t_ms: 0, cash: 0 }, { t_ms: 20e3, cash: 1000, running: 8000 }, { t_ms: 40e3, cash: 1000 }] },
    { team: "pink", seen_ms: 100e3, at: [{ t_ms: 0, cash: 0 }, { t_ms: 40e3, cash: 0, running: 8000 }, { t_ms: 60e3, cash: 8000 }] }] },
  lobby: { teams: [{ slot: "blue", own: true, players: ["A", "B"], cash: 1000 }, { slot: "pink", players: ["C", "D"], cash: 8000 }], players: [player("A", 3), player("B", 2), player("C", 4), player("D", null)] }, ...over });

test("a cashout reaches from when a team had it to when it was paid, or taken", () => {
  assert.deepEqual(Recap.holds(round()).map((h) => [h.team, h.t, h.z, h.cash]), [["blue", 20e3, 40e3, undefined], ["pink", 40e3, 60e3, 8000]]);
});
test("a paid cashout nobody was seen holding is still there, once", () => {
  const m = round(); m.cash = null;
  assert.deepEqual(Recap.holds(m).map((h) => [h.team, h.t, h.z]), [["pink", 60e3, 60e3]]);
});
test("the cash is what a team had at that moment", () => {
  const t = round().cash.teams[1];
  assert.deepEqual([0, 59e3, 60e3, 99e3].map((x) => Recap.cashAt(t, x)), [0, 0, 8000, 8000]);
});
// The kill feed doesn't show everything the others do: on 2026-12-23 it agreed
// with the scoreboard for 38 of 191 teams only.
test("a team's elims are the scoreboard's, never counted from the feed; one not read leaves them open", () => {
  const m = round({ kills: [{ killer_team: "blue", victim_team: "pink", t_ms: 1 }] }), c = Recap.column(m);
  assert.deepEqual(c.teams.map((t) => [t.slot, t.end, t.elims]), [["pink", 8000, null], ["blue", 1000, 5]]);
});
test("a recording that stopped before the round did says when its cash is from", () => {
  const stopped = drawn(round({ end_kind: null, ended_ms: 100e3 })), whole = drawn(round({ end_kind: "out" }));
  assert.match(stopped.table, /^Cash at 1:40 /); assert.equal(stopped.title, "Whole round");
  assert.match(whole.table, /^Cash Cashouts/); assert.equal(whole.title, "Final result");
});
test("your vaults, deposits and steals are the ones that were seen, and none seen isn't 0", () => {
  const m = round({ end_kind: "out" }); assert.doesNotMatch(drawn(m).table, /\b0 (vaults|deposits|steals)/); assert.match(drawn(m).table, /Your team/);
  m.objectives.push({ kind: "cashout_stolen", team: "blue", t_ms: 20e3 });
  assert.match(drawn(m).table, /1 steal\b/); assert.doesNotMatch(drawn(m).table, /vault|deposit|Your team/);
});
test("without the cash over time, the scoreboard's final cash", () => {
  const c = Recap.column(round({ cash: null }));
  assert.equal(c.money, false); assert.deepEqual(c.teams.map((t) => t.end), [8000, 1000]);
});
// 5 December, Seoul: "Final", "1st" to "4th" over the cash of the 6:30 scoreboard, in
// a round of 11 minutes that was won.
const old = (over = {}) => round({ cash: null, ended_ms: 660e3, end_kind: "out", stats: { elims: 9, deaths: 3 }, roster_reads: [{ t_ms: 390e3, teams: [{ cash: 1000 }], rows: [{ name: "a", own: true, stats: { elims: 1 } }, { name: "B", stats: { elims: 2 } }] }], ...over });
test("an old look at the scoreboard isn't the final result, and gives no places", () => {
  const m = old(); m.lobby.players[0].is_player = true;
  const r = drawn(m); assert.match(r.table, /^Cash at 6:30 Elims at 6:30 Team pink/); assert.doesNotMatch(r.table, /Final| 1 Team| 2 Team/); assert.equal(r.title, "Out");
  // Your team's elims are of the same moment as the others'.
  assert.match(r.table, /Team blue \$1000 3/);
  assert.equal(drawn(m, { shown: { place: 5 } }).title, "Out, 5th place"); assert.equal(drawn(old({ end_kind: null })).title, "Whole round");
  assert.equal(drawn(m, { shown: { place: 5 }, t: 60e3 }).title, "1:00");
});
test("cash followed to the end is the final result; the same cash is the same place", () => {
  const w = round({ end_kind: "out" }); assert.equal(drawn(w).title, "Final result"); assert.match(drawn(w).table, /1 Team pink \$8000 .*2 Team blue \$1000/);
  const m = round({ cash: null }); m.lobby.teams[0].cash = 8000; m.lobby.teams.push({ slot: "red", players: [], cash: 500 });
  assert.match(drawn(m).table, /^Final cash Final elims 1 Team \w+ \$8000 [^$]*?1 Team \w+ \$8000 [^$]*?3 Team red \$500/);
  // Only your own was read: not known.
  const o = round({ cash: null }); o.lobby.teams[1].cash = null; assert.doesNotMatch(drawn(o).table, /\$|cash/);
  // Nobody had any: no places.
  const z = round({ cash: null }); z.lobby.teams.forEach((t) => (t.cash = 0)); assert.doesNotMatch(drawn(z).table, /[12] Team/);
});
// Your numbers and why it ended so stand over it, for every round (rounds.js): not here again.
test("the round's cash has no numbers of its own beside it, and none when nobody read it", () => {
  const m = round({ stats: { elims: 9, deaths: 3, assists: 1, revives: 0, combat: 4871, support: null } }); m.lobby.players[0].stats.combat = 1559;
  const r = drawn(m, { shown: { unsure: [["deaths"]] } }); assert.doesNotMatch(r.page, /Your numbers|K\/D|Deaths/); assert.match(r.page, /All players/);
  assert.equal(drawn(m, { shown: { unread: true } }).html, "");
});
// Players leave before the end screens and look at the scoreboard when they like, so these three are never sure.
test("combat, support and objective scores are nowhere", () => {
  const m = round({ started_ms: 10e3, stats: { elims: 8, deaths: 5, assists: 1, revives: 1, combat: 2360, support: 323, objective: 4000 } });
  assert.doesNotMatch(drawn(m, { shown: { as_of: [{ combat: 70e3 }], as_of_game: ["combat"] } }).html, /combat|support|2,?360|4,?000/i);
});
const told = (m, more) => text(Game.why({ session: { matches: [m] }, ...more }, 0));
test("it says why a round ended so, and nothing when that isn't sure", () => {
  const four = { teams: ["blue", "pink", "red", "green"].map((team) => ({ team, at: [{ t_ms: 0, cash: 0 }] })) };
  const line = (end_kind, w, over = {}) => told(round({ started_ms: 10e3, end_kind, cash: four, ...over }), { why: [w] });
  const paid = { cash: 18000, t_ms: 624e3, started: true }, stolen = (stolen_from) => ({ paid: { ...paid, stolen_from } });
  assert.equal(line("advance", { team: "red", cash: 500, ...stolen("pink") }), "The $18000 you stole from Team pink at 10:14 got you through. Without it you were out.");
  assert.equal(line("advance", { team: "red", cash: 500, paid }), "The $18000 you started at 10:14 got you through. Without it you were out.");
  assert.equal(line("advance", { team: "red", cash: 500, paid: { ...paid, started: false } }), "The $18000 you cashed out at 10:14 got you through. Without it you were out.");
  assert.equal(line("advance", { team: "red", cash: 25500 }), "You didn't need any single cashout. You were $25500 ahead of 3rd.");
  assert.equal(line("victory", { team: "pink", cash: 25000, ...stolen("pink") }), "The $18000 you stole from Team pink at 10:14 won it for you.");
  assert.equal(line("out", { team: "pink", cash: 1000, paid }), "You were $1000 short of Team pink . They got there with the $18000 they started at 10:14.");
  assert.equal(line("out", { team: "pink", cash: 25000, ...stolen("blue") }, { cash: { teams: four.teams.slice(0, 2) } }), "You were $25000 short of Team pink . They won with the $18000 they stole from you at 10:14.");
  assert.equal(line("out", { team: "pink", cash: 1000 }), "You were $1000 short of Team pink .");
  for (const none of [null, undefined]) assert.equal(line("out", none), "");
});
test("how you stood: in the line over a lost round, never as the reason, and nothing where it isn't known", () => {
  const four = { teams: ["blue", "pink", "red", "green"].map((team) => ({ team, at: [{ t_ms: 0, cash: 0 }] })) }, w = (from) => ({ team: "pink", cash: 1000, paid: { cash: 18000, t_ms: 654e3, started: !from, stolen_from: from } });
  const line = (stood, why = w("blue"), end_kind = "out") => told(round({ end_kind, cash: four }), { why: [why], stood: stood && [stood] });
  const lost = (down, of = 3, more = {}) => ({ lost: [{ t_ms: 652e3, team: "pink", down, of, ...more }] }), plain = "You were $1000 short of Team pink . They got there with the $18000 they stole from you at 10:54";
  assert.equal(line(lost(3)), `${plain}, while all of you were down.`); assert.equal(line(lost(2)), `${plain}, while two of you were down.`); assert.equal(line(lost(1)), `${plain}, while one of you was down.`); assert.equal(line(lost(0)), `${plain}, while all of you were up.`);
  assert.equal(line(lost(2, 2)), `${plain}, while both of you were down.`); assert.equal(line(lost(1, 2)), `${plain}, while one of you was down.`); assert.equal(line(lost(0, 2)), `${plain}, while both of you were up.`);
  // Not the same from its first moment to its last.
  assert.equal(line(lost(1, 3, { most: 2 })), `${plain}, while one or two of you were down.`); assert.equal(line(lost(2, 3, { most: 3 })), `${plain}, while two or all of you were down.`); assert.equal(line(lost(1, 2, { most: 2 })), `${plain}, while one or both of you were down.`);
  // Another team's steal, or one long before: not this one.
  for (const no of [undefined, { lost: [] }, lost(3, 3, { team: "red" }), lost(3, 3, { t_ms: 600e3 })]) assert.equal(line(no), `${plain}.`);
  // One of you down, then all: a second sentence, only when the first has said nothing.
  const f = (first, wiped, of = 3) => ({ first, wiped, of }), started = "You were $1000 short of Team pink . They got there with the $18000 they started at 10:54.";
  assert.equal(line({ lost: [], followed: f(8, 7) }, w()), `${started} 8 times one of you went down first, and 7 times the whole team followed.`); assert.equal(line({ lost: [], followed: f(4, 4, 2) }, w()), `${started} 4 times one of you went down first, and every time the other one followed.`);
  assert.equal(line({ ...lost(3), followed: f(8, 7) }), `${plain}, while all of you were down.`); assert.match(line({ lost: [], followed: f(8, 7) }), /10:54\. 8 times/);
  assert.equal(line({ ...lost(3), followed: f(8, 7) }, w("red"), "advance"), "The $18000 you stole from Team red at 10:54 got you through. Without it you were out.");
});
test("cash before the first look at it isn't known, unless it was still 0", () => {
  assert.equal(Recap.cashAt({ at: [{ t_ms: 30e3, cash: 12000 }] }, 10e3), null); assert.equal(Recap.cashAt({ at: [{ t_ms: 30e3, cash: 0 }] }, 10e3), 0);
});
