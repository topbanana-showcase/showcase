// A game's header and its Stats under the video (ui/game.js, ui/rounds.js): node --test devtest/game.test.mjs
import { test, beforeEach } from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { readFileSync } from "node:fs";
const need = createRequire(import.meta.url);
const clock = (ms) => `${Math.floor(ms / 60000)}:${String(Math.floor(ms / 1000) % 60).padStart(2, "0")}`;
Object.assign(globalThis, {
  ICON: { play: "", mark: "" },
  clock, state: { sessions: [] }, srcLabel: {}, esc: (s) => String(s), money: (n) => "$" + n.toLocaleString("en-US"), fmt: (n) => n.toLocaleString("en-US"), kd: (a, b) => (a / Math.max(1, b)).toFixed(2),
  signed: (n) => (n > 0 ? "+" : "") + n.toLocaleString("en-US"), teamRgb: () => "#fff", teamLabel: (m, slot) => "Team " + slot, stillRead: (v) => (n) => (v.reading ? "…" : n), boardCheckHtml: () => "", mapLook: (map) => ({ title: map }), mapVars: () => "",
  rsAfter: (e) => e?.rs_shown ?? null, modeOnly: (s) => s.mode, when: () => ({ day: "Yesterday", time: "8:31 PM" }), readingHow: () => "Waiting its turn", readingPct: () => null, readNowBtn: () => "<button>Get stats now</button>", rsEditor: () => "", exportLabel: () => "Export video", KEPT_TIP: "", KEEP_TIP: "", rankAt: () => ({ name: "Gold 1" }), currentRs: () => null, rsTip: () => "Base +1,000", placeLabel: (p) => p + "th place", placeShort: (p) => (p > 4 ? "5th–6th" : p + "st"), ordinal: (n) => n + "th", Back: { link: () => "" },
  BestMoments: need("../ui/moments.js").BestMoments,
});
const { Game } = need("../ui/game.js"); globalThis.Game = Game;
const { Rounds } = need("../ui/rounds.js"); globalThis.Updates = { now: undefined };
const text = (html) => html.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ");
const stats = (elims, deaths) => ({ elims, deaths, assists: 2, revives: 1 });
const team = (slot, cash, own = false) => ({ slot, name: "T" + slot, cash, own, players: [] });
// The owner's Galaxy Estates game, 22 December: round 1 was 11:43, the board was
// last opened at 10:52, and their team was paid 18,000 after that.
const round1 = (more = {}) => ({ label: "Knockout Round 1", end_kind: "advance", started_ms: 0, ended_ms: 703000, events: [], stats: stats(9, 3), lobby: { teams: [team(0, 37400, true), team(1, 30325)], players: [{}] }, roster_reads: [{ t_ms: 652000, teams: [{ cash: 1 }] }], objectives: [{ kind: "cashout_complete", team: 0, cash: 18000, t_ms: 690000 }], ...more });
const game = (more = {}) => ({ id: "g", mode: "Ranked", tournament: true, result: "victory", map: "Seoul", started_ms: 0, matches: [round1()], totals: stats(9, 3), ranked: { placement: 1, total: 1187 }, ...more });
// What the app says of a round (`Shown` in progress.rs), and of the list's games.
const sure = (k, d = 5) => ({ through: true, kills: { n: k }, deaths: { n: d }, assists: { n: 1 }, revives: { n: 1 } });
const view = (s, more = {}) => ({ session: s, shown: { unread: false, unsure: s.matches.map?.(() => []), place: s.ranked?.placement ?? null, points: s.ranked?.total ?? null, by_round: s.matches.map?.((m) => sure(m.stats.elims, m.stats.deaths)) }, chunks: [{ exists: true }], live: false, reading: false, ...more });
beforeEach(() => (state.sessions = []));

test("cash says how old it is, and what your team got after it", () => {
  assert.equal(Rounds.asOf(round1()), "Cash at 10:52, your last look at the scoreboard. Your team got $18,000 more after that");
  assert.equal(Rounds.asOf(round1({ objectives: [], roster_reads: [{ t_ms: 700000, teams: [{ cash: 1 }] }] })), "");
  // Followed to the end of the round, the money already has those 18,000 in it.
  assert.equal(Rounds.asOf(round1({ cash: { teams: [{ team: "blue", at: [] }] } })), "");
  // Paid after a look in the last seconds: that isn't what it ended on either.
  assert.match(Rounds.asOf(round1({ roster_reads: [{ t_ms: 695000, teams: [{ cash: 1 }] }], objectives: [{ kind: "cashout_complete", team: 1, cash: 9000, t_ms: 699000 }] })), /^Cash at 11:35, your last look at the scoreboard$/);
});
// 3 December, Bernal: the final's cash was never sure.
test("cash that isn't known says so, and shows no number", () => {
  const m = round1({ lobby: { teams: [team(0, null, true), team(1, null)], players: [{}] }, stats: { ...stats(13, 2), team_cash: 4000 } });
  assert.equal(Rounds.left(m), "The final cash of the teams is unknown"); assert.doesNotMatch(text(Rounds.html(view(game({ matches: [m] })), [])), /\$/);
  assert.match(Rounds.left(round1()), /^Cash at 10:52, .* \$18,000 more after that$/); assert.equal(Rounds.left(round1({ cash: { teams: [{ team: "blue", at: [] }] } })), ""); assert.equal(Rounds.left(round1({ lobby: null })), "");
});
test("your usual numbers need five rounds of the same mode", () => {
  const past = (n, mode = "Ranked", more = {}) => ({ id: "p" + n + mode, mode, matches: n, by_round: Array.from({ length: n }, () => sure(7)), ...more });
  assert.equal(Rounds.usual(game(), [past(4), past(9, "Quick Cash")]).elims, null);
  assert.equal(Rounds.usual(game(), [past(3), past(2), past(9, "Quick Cash")]).elims, 7);
  assert.equal(Rounds.usual(game(), [past(5), past(5, "Ranked", { no_stats: true })].slice(1)).elims, null, "its stats were deleted"); assert.equal(Game.rsWhy({ no_stats: true, points: null, ranked: { total: 40 } }), "You deleted this game's stats");
  assert.equal(Rounds.usual(game(), [past(5, "Ranked", { private: true })]).elims, null); assert.equal(Rounds.usual(game({ private: true }), [past(5, "Ranked", { private: true })]).elims, 7);
  assert.match(text(Rounds.html(view(game()), [past(5)])), /Whole game Advanced 11:43 9 Usually 7 3 Usually 5 2 Usually 1 1 Usually 1 3\.00/);
  // A game nobody read has no numbers, and a round not sure of one is left out of that one.
  const none = { through: null, kills: { n: null }, deaths: { n: null }, assists: { n: null }, revives: { n: null } }, unread = past(1, "Ranked", { unread: true, by_round: [none], totals: stats(0, 0) });
  assert.equal(Rounds.usual(game(), [past(5), unread, { ...unread, id: "u2" }]).elims, 7);
  const five = [...past(4).by_round, { ...sure(0), kills: { n: null } }], u = Rounds.usual(game(), [past(5, "Ranked", { by_round: five })]);
  assert.deepEqual([u.elims, u.deaths], [null, 5]);
});
test("a game still being read shows no numbers and no verdict", () => {
  const v = text(Rounds.html(view(game(), { reading: true }), [])); assert.match(v, /11:43( …){5} /); assert.doesNotMatch(v, /Usually|isn't known/);
});
test("the header says how far it went", () => {
  assert.deepEqual([game(), game({ result: "out", ranked: null }), game({ result: "out", ranked: { placement: 2 }, matches: 3 }), game({ result: "out", tournament: false, ranked: null }), { mode: null, tournament: false, result: null, matches: 1 }].map((s) => Game.went(s).t), ["Won", "Round 1", "Final", "Lost", "Played"]);
  // An end nobody saw is no way out, and a recording begun in round 2 was in round 2.
  assert.deepEqual([game({ result: null, ranked: null, matches: 2 }), game({ result: "advance", ranked: null, matches: 1 }), game({ result: "out", ranked: null, by_round: [null, sure(3)], matches: 1 })].map((s) => Game.went(s).t), ["Played", "Played", "Round 2"]);
});
// The owner's words: "seeded 6th, finished 6th". 5th and 6th are one place in the game.
test("the header has the seed next to the finish, only when it was read", () => {
  const top = (ranked, more = {}) => text(Game.head(view(game({ ranked }), more), "replay"));
  assert.match(top({ seed: 6, placement: 1, total: 1187 }), /8:31 PM · Seeded 6th, finished 1st /); assert.match(top({ seed: 6, placement: 6 }), /Seeded 6th, finished 5th–6th/);
  assert.match(top({ seed: 6 }), /Seeded 6th (?!,)/); assert.doesNotMatch(top({ seed: null, placement: 1 }) + top({ placement: 1 }) + top(null) + top({ seed: 6, placement: 1 }, { live: true }), /Seeded/);
});
// 23 December: the game being played and one that couldn't be read had 0 elims,
// 0 deaths and a K/D of 0.00.
test("a game nobody read has no numbers on any page", () => {
  const v = view(game({ totals: stats(0, 0), matches: [round1({ stats: stats(0, 0), lobby: null })] })); v.shown.unread = true;
  const t = text(Rounds.html(v, [])); assert.match(t, /11:43( –){5} /); assert.doesNotMatch(t + text(Rounds.how(v)) + text(Rounds.how(v, true)), /\b0\b|Usually|read from the recording|isn't known/);
  assert.equal(Game.num(0, Game.of(v)), "–"); assert.equal(Game.flag(Game.of(v), true).includes("Playing"), true);
});
test("nor in the list: it says so, and the game that's on says Playing", () => {
  const src = readFileSync(new URL("../ui/games.js", import.meta.url), "utf8").replace(/\r\n/g, "\n");
  const card = new Function("small", "keepBtn", "goesTag", "gb", "Picks", "ICON", `${/^  function card[^]*?^  }/m.exec(src)[0]}\n${/^  const pictured = .*$/m.exec(src)[0]}\nreturn card;`)(() => "", () => "", () => "", String, { best: (l) => l?.find((m) => m.star), STAR: "*" }, { play: "" });
  const s = { ...game({ totals: stats(0, 0), matches: 1, result: null, ranked: null }), unread: true, unsure: [[]], points: null };
  globalThis.ICON = { play: "" }; assert.match(text(card(s, false, {})), /Played .*No stats yet/); assert.match(text(card(s, true, {})), /Playing/); assert.doesNotMatch(card(s, true, {}), /class="up"/);
  const read = { ...s, unread: false, totals: stats(9, 3), points: 1187, ranked: { total: 1187 } }; assert.match(text(card(read, false, {})), /9 elims 3 deaths 2 assists .*\+1,187 RS/);
  // Pointed at, its picture says that a click opens the whole game, where there is one to play.
  assert.match(card(read, false, {}), /class="way">Whole game</); assert.doesNotMatch(card({ ...read, footage_deleted: true }, false, {}), /class="way"/);
  // The highlight of the match is on its card, the best of the others isn't named. Where its
  // best three stand under it, they have their names there.
  const m = (star, title) => ({ watch: true, star, title }), had = globalThis.localStorage, two = { ...read, moments: [m(false, "Fine"), m(true, "Stolen at the end")] };
  try {
    globalThis.localStorage = { getItem: () => "apart" }; assert.match(text(card(two, false, {})), /2 highlights \*Stolen at the end/); assert.doesNotMatch(text(card({ ...read, moments: [m(false, "Fine")] }, false, {})), /Fine|\*/);
    globalThis.localStorage = { getItem: () => "under" }; assert.match(text(card(two, false, {})), /2 highlights/); assert.doesNotMatch(text(card(two, false, {})), /Fine|Stolen|\*/);
  } finally { globalThis.localStorage = had; }
});
test("a win against bots is no win of the night", () => {
  const src = readFileSync(new URL("../ui/games.js", import.meta.url), "utf8").replace(/\r\n/g, "\n");
  const head = new Function("Game", "signed", `${/^  function head[^]*?^  }/m.exec(src)[0]}\nreturn head;`)({ went: (s) => ({ c: s.c }) }, String);
  const night = (...games) => text(head({ name: "Tonight", date: "Dec 29", games }));
  assert.match(night({ c: "won" }, { c: "won", bots: true }, { c: "lost" }), /3 games, 1 win $/);
  assert.match(night({ c: "won", bots: true }), /1 game $/);
});
// 5 December, Galaxy Estates: your own row in "All players" said 1,559 combat, your numbers 4,871.
// Combat, support and objective are only known up to the last look at the board, so no page shows them.
test("your row among all players has your numbers, the others the scoreboard's", () => {
  const src = readFileSync(new URL("../ui/app.js", import.meta.url), "utf8").replace(/\r\n/g, "\n");
  const cells = new Function("boardNum", `${/^const boardCells = .*$/m.exec(src)[0]}\nreturn boardCells;`)((v) => v ?? "–");
  const m = { stats: { elims: 9, deaths: 3, assists: 2, revives: 1, combat: 4871 } }, s = { unsure: [["deaths"]] };
  assert.match(text(cells(m, { is_player: true, stats: { elims: 8, combat: 1559 } }, s, 0)), /^ 9 2 3 \? 1 $/); assert.match(text(cells(m, { stats: { elims: 8, combat: 1559 } }, s, 0)), /^ 8 – – – $/);
});
// 26 December, a look at the app like a stranger: "7? assists" read as 77.
test("the question mark stands small and raised, apart from the number", () => {
  assert.match(Game.num(7, { unsure: [["assists"]] }, ["assists"], 0), />7<sup>\?<\/sup><\/span>$/); assert.equal(Game.num(7, { unsure: [[]] }, ["assists"], 0), 7);
  assert.match(readFileSync(new URL("../ui/pages.css", import.meta.url), "utf8"), /\.unsure sup \{[^}]*margin-left/);
});
test("a number the report isn't sure of has a question mark, where it is and in the whole game", () => {
  const v = view(game({ matches: [round1(), round1({ label: "Final Round", stats: stats(4, 1) })], totals: stats(13, 4) })); v.shown.unsure = [[], ["elims"]];
  const t = text(Rounds.html(v, [])); assert.match(t, /Elims Deaths Assists Revives K\/D .*Round 1 Advanced 11:43 9 3 2 1 3\.00 .*Final Advanced 11:43 4 \? 1 2 1 4\.00 \? .*Whole game 13 \? 4 2 1 3\.25 \?/);
});
// 5 December, Galaxy Estates: "+395 RS" stood there though the score after it said otherwise.
test("every round says why it ended so, once", () => {
  const v = view(game({ matches: [round1(), round1({ label: "Final Round", end_kind: "out" })] }), { why: [{ team: "red", cash: 1 }, { team: "red", cash: 9000 }] }); Object.assign(globalThis, { teamText: () => "#fff" });
  assert.match(text(Rounds.html(v, [])), /Final Out .*You were \$9,000 short of Team red ?\. .*Whole game/); assert.equal(text(Rounds.html(v, [])).match(/\$9,000/g).length, 1);
  assert.doesNotMatch(text(Rounds.html({ ...v, reading: true }, [])), /short of/); assert.doesNotMatch(text(Rounds.html({ ...v, why: v.why.map(() => null) }, [])), /short of/);
  const one = view(game({ matches: [round1({ end_kind: "out" })] }), { why: [{ team: "red", cash: 9000 }] }); assert.match(text(Rounds.html(one, [])), /Whole game Out .*\$9,000 short of/);
});
test("rank points that don't add up are no number, and the tooltip says why", () => {
  const s = (check) => ({ points: null, ranked: { total: 395, check } });
  assert.equal(Game.rs(s("conflict")), "–"); assert.match(Game.rsWhy(s("conflict")), /Might be wrong: .*doesn't add up/); assert.match(Game.rsWhy(s(null)), /couldn't see the performance bonus/);
  assert.equal(Game.rs({ points: 1187, ranked: { total: 1187 } }), "+1,187 RS"); assert.equal(Game.rs({ points: null, ranked: null }), "");
  const v = view(game()); v.shown.points = null; const h = Game.head(v, "stats"); assert.match(text(h), /– RS/); assert.doesNotMatch(h, /1,187|gm-rs up/);
});
test("the header keeps every warning the old one had", () => {
  const h = text(Game.head(view(game({ read_problem: "The file is broken", unread_parts: ["Round 2"], hud_problem: "Look at Settings" }), { reading: true }), "replay"));
  for (const x of [/The file is broken/, /stats from part of the video: ?Round 2/, /couldn't find your health bar/, /Get stats now/, /\+1,187 RS/]) assert.match(h, x);
  assert.match(text(Game.tools(view(game()))), /Export video.*Save game.*Delete/);
  assert.doesNotMatch(text(Game.tools(view(game(), { chunks: [] }))), /Save game|Export/);
  // One that couldn't be read: what to do, not the reader's own words (they are in its tooltip).
  const failed = Game.head(view(game({ read_problem: "The recording couldn't be read after 5 tries: 0x80004005" })), "replay");
  assert.match(text(failed), /couldn't get this game's stats\. The video is still here\. You can try once more with "Redo stats"/); assert.doesNotMatch(text(failed), /0x8/); assert.match(failed, /title="[^"]*0x80004005"/);
});
// The owner, 29 December: out for friends, stays in their own copy.
test("how the numbers were worked out is only in the copy of whoever builds the app", () => {
  const was = globalThis.boardCheckHtml; globalThis.boardCheckHtml = () => "<b>Where the scoreboard says something else</b>";
  try {
    const v = view(game()), t = (now) => { Updates.now = now; return text(Rounds.how(v)); }, more = /How these numbers were worked out|scoreboard/;
    assert.match(t(null), /while you played\. How these numbers were worked out .*scoreboard/); for (const now of [undefined, { now: "0.7.0", state: "idle" }]) { assert.doesNotMatch(t(now), more); assert.match(t(now), /Elims and deaths were counted/); }
  } finally { globalThis.boardCheckHtml = was; Updates.now = undefined; }
});
