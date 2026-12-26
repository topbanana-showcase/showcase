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
function drawn(m, { t = null, shown = {}, more = {} } = {}) {
  const parts = {}, node = () => ({ style: {}, classList: { toggle() {} }, setAttribute() {}, hidden: true, innerHTML: "", textContent: "" });
  globalThis.$ = (q) => (parts[q] ||= node()); globalThis.$$ = () => [];
  const el = node(), s = { matches: [m], totals: m.stats, tournament: true, ...more };
  Recap.mount(el, { session: s, shown: { unread: false, unsure: [[]], place: null, ...shown } }, 0, { seek() {} }); Recap.at(t, 0);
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
  assert.equal(drawn(round()).title, "Final result"); assert.match(drawn(round()).table, /1 Team pink \$8000 .*2 Team blue \$1000/);
  const m = round({ cash: null }); m.lobby.teams[0].cash = 8000; m.lobby.teams.push({ slot: "red", players: [], cash: 500 });
  assert.match(drawn(m).table, /^Final cash Final elims 1 Team \w+ \$8000 [^$]*?1 Team \w+ \$8000 [^$]*?3 Team red \$500/);
  // Only your own was read: not known.
  const o = round({ cash: null }); o.lobby.teams[1].cash = null; assert.doesNotMatch(drawn(o).table, /\$|cash/);
  // Nobody had any: no places.
  const z = round({ cash: null }); z.lobby.teams.forEach((t) => (t.cash = 0)); assert.doesNotMatch(drawn(z).table, /[12] Team/);
});
test("your numbers are the report's own, unsure ones marked, and none when nobody read it", () => {
  const m = round({ stats: { elims: 9, deaths: 3, assists: 1, revives: 0, combat: 4871, support: null } }); m.lobby.players[0].stats.combat = 1559;
  const r = drawn(m, { shown: { unsure: [["deaths"]] } }); assert.match(r.page, /Elims 9 Deaths 3\? Assists 1 Revives 0 K\/D 3\.00\? Combat 4871 Support –/);
  assert.equal(drawn(m, { shown: { unread: true } }).html, "");
});
test("cash before the first look at it isn't known, unless it was still 0", () => {
  assert.equal(Recap.cashAt({ at: [{ t_ms: 30e3, cash: 12000 }] }, 10e3), null); assert.equal(Recap.cashAt({ at: [{ t_ms: 30e3, cash: 0 }] }, 10e3), 0);
});
