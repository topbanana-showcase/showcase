// Your numbers (ui/stats.js), the Progress page (ui/progress.js) and the card on
// the home page (ui/card.js): node --test devtest/progress.test.mjs
import { test, beforeEach } from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { readFileSync } from "node:fs";
const need = createRequire(import.meta.url), ui = new URL("../ui/", import.meta.url);
// The few helpers they share with app.js, taken from there.
const app = readFileSync(new URL("app.js", ui), "utf8").replace(/\r\n/g, "\n"), line = (name) => new RegExp(`^const ${name} = .*$`, "m").exec(app)[0];
const kept = {}, read = (f) => readFileSync(new URL(f, ui), "utf8").replace(/\r\n/g, "\n");
Object.assign(globalThis, { Marks: need("../ui/marks.js").Marks, BestMoments: need("../ui/moments.js").BestMoments, state: {}, location: { hash: "#/progress" }, localStorage: { getItem: (k) => kept[k] ?? null, setItem: (k, v) => (kept[k] = v) } });
Object.assign(globalThis, new Function(`${["esc", "pad", "TIERS", "DIV", "nextRank", "fmt", "signed", "rsAfter"].map(line).join("\n")}\n${/^function rankAt[^]*?^}/m.exec(app)[0]}\n${/^function clock[^]*?^}/m.exec(app)[0]}\nreturn { esc, clock, DIV, nextRank, fmt, signed, rsAfter, rankAt };`)());
globalThis.Gear = need("../ui/gear.js").Gear; globalThis.Stats = need("../ui/stats.js").Stats; globalThis.Plot = need("../ui/plot.js").Plot;
globalThis.playedGames = () => state.sessions; globalThis.noGames = (title) => title; // pages.test.mjs has these
const P = need("../ui/progress.js"), { Card } = need("../ui/card.js");

const DAY = 864e5, START = new Date(2026, 11, 1, 20).getTime(), none = { n: null, versus: null };
// A round: elims, deaths, assists, revives; the usual player has 5, 5, 3 and 1.
const round = (through, k = 5, d = 5, a = 3, r = 1) => ({ through, kills: { n: k, versus: [k, 5] }, deaths: { n: d, versus: [d, 5] }, assists: { n: a, versus: [a, 3] }, revives: { n: r, versus: [r, 1] } });
let id = 0;
// One game a night, unless its hour is given.
const game = (rounds, more = {}) => { const i = id++, end = rounds.at(-1)?.through; return { id: "g" + i, started_ms: START + i * DAY, mode: "Tournament", map: "Seoul", tournament: true, reading: false, won: end == null ? null : rounds.length === 3 && end, place: null, rounds, points: null, foe: null, ...more }; };
const cash = (won, k, d, more) => game([round(won, k, d)], { mode: "Quick Cash", tournament: false, won, ...more });
const many = (n, f) => Array.from({ length: n }, (_, i) => f(i));
const use = (games, hist = []) => { state.progress = { player: "Ranger", games }; state.ranked = hist; state.sessions = games; };
const scores = (vs) => vs.map((v, i) => ({ id: "g" + i, started_ms: START + i * DAY, map: "Seoul", rs_shown: v }));
const text = (html) => html.replace(/<svg[^]*?<\/svg>/g, "").replace(/<[^>]+>/g, " ").replace(/&#39;/g, "'").replace(/\s+/g, " ").trim();
const on = (key) => text(P.page(key)); // the words of a stat's own page
const has = (key) => new RegExp(`href="#/progress/${key}"`).test(P.page());
beforeEach(() => { id = 0; Stats.pick(null); delete kept["fr.card"]; });

// A round cut in two by a misread leaves a tournament with four of them.
test("a tournament with more rounds than there are doesn't break the page", () => {
  const r = { ...round(true), first: { n: 1, from_ms: START, times: [{ at_ms: START + 6e4, mate_ms: 6000 }] } };
  use([game([r, r, r, { ...r, through: false }])]); location.hash = "#/progress/first"; const t = text(P.page("first")); location.hash = "#/progress";
  assert.match(t, /final, 1:00/); assert.match(t, /round 4, 1:00/);
});
// Lives without an elim tell won and lost rounds apart: they come before all deaths.
test("which deaths cost rounds", () => {
  const r = (through, empty, d) => ({ ...round(through, 8, d), empty: { n: empty, versus: null } });
  use(many(20, (i) => game([r(i % 2 === 0, i % 2 ? 5 : 2, i % 2 ? 8 : 5)])));
  const f = Stats.focus(); assert.deepEqual([f.key, f.through, f.out], ["empty", 2, 5]);
  assert.match(on("deaths"), /Deaths without an elim per round: 2\.0 when you got through, 5\.0 when you went out\./);
  assert.doesNotMatch(on("deaths"), /Deaths per round: /); for (const k of ["kd", "kills", "assists"]) assert.doesNotMatch(on(k), /when you got through/, k);
  assert.ok(!has("empty"));
  assert.match(text(P.page("deaths")), /70 of 130 deaths ended a life where you got nobody\./);
  // The same in both: all your deaths are what is left to say.
  id = 0; use(many(20, (i) => game([r(i % 2 === 0, 2, i % 2 ? 8 : 5)]))); assert.equal(Stats.focus().key, "deaths"); assert.match(on("deaths"), /Deaths per round: 5\.0 when you got through, 8\.0 when you went out\./);
});
test("the home page asks every second: the nights cost next to nothing", (t) => {
  use(many(50, () => game([round(true), round(false)])));
  const made = t.mock.method(Intl, "DateTimeFormat"); Stats.look("kd"); BestMoments.nights(state.sessions);
  assert.equal(made.mock.callCount(), 0);
});

test("the last night against all the nights before it, over whole rounds", () => {
  use([game([round(true, 6, 3), round(false, 2, 5)]), game([round(true, 4, 4), round(false, 4, 4)]), game([round(true, 10, 2), round(true, 9, 2), round(false, 11, 4)])]);
  const kd = Stats.look("kd"), k = Stats.look("kills"), d = Stats.look("deaths"), far = Stats.look("rounds");
  assert.deepEqual([kd.now.v, kd.was.v, kd.word], [30 / 8, 1, "Better"]); assert.deepEqual([k.now.v, k.was.v, k.dir], [10, 4, 1]);
  assert.deepEqual([d.now.v.toFixed(1), d.was.v, d.up, d.dir], ["2.7", 4, -1, 1], "fewer deaths is better");
  assert.deepEqual([far.now.v, far.was.v, far.word], [3, 2, `Only 1 game on ${far.last.date}`]);
  assert.match(text(P.page()), /K\/D 3\.75 ▲ Better 1\.00 before .*Deaths per round 2\.7 ▼ Better 4\.0 before/);
});
test("under 10% is about the same, and so is a gap the numbers don't show", () => {
  const night = (k) => game([round(true, k), round(true, k), round(false, k)]);
  use([night(20), night(21.9)]); assert.equal(Stats.look("kills").word, "About the same");
  id = 0; use([night(20), night(22.1)]); assert.equal(Stats.look("kills").word, "Better");
  id = 0; use([night(20), night(17.9)]); assert.equal(Stats.look("kills").word, "Worse");
  id = 0; use([night(0.46), night(0.54)]); assert.equal(Stats.look("kills").word, "About the same"); // both 0.5
  id = 0; use([night(0), night(2)]); assert.equal(Stats.look("kills").word, "Better");
});
test("a game after midnight belongs to the evening before", () => {
  const at = (d, h) => ({ started_ms: new Date(2026, 11, d, h).getTime() });
  use([game([round(false)], at(3, 22)), game([round(false)], at(4, 2)), game([round(false)], at(4, 20))]);
  assert.deepEqual(Stats.look("kd").nights.map((n) => n.games.length), [2, 1]);
});
test("Quick Cash is never mixed into tournaments, and has its own numbers", () => {
  use([game([round(true, 5), round(false, 5)]), cash(true, 40, 1), game([round(true, 5), round(false, 5)], { mode: "Ranked" })]);
  assert.deepEqual(Stats.modes().map((m) => m.name), ["Ranked + Tournament", "Ranked", "Tournament", "Quick Cash"]);
  assert.equal(Stats.look("kills").was.v, 5); assert.doesNotMatch(P.page(), /40/);
  // One played against friends in a private match stands apart as well.
  use([cash(true, 4, 1), cash(true, 40, 1, { private: true })]); assert.deepEqual(Stats.modes().map((m) => m.name).sort(), ["Quick Cash", "Quick Cash (Private)"]);
  use([game([round(true, 5), round(false, 5)]), cash(true, 40, 1), game([round(true, 5), round(false, 5)], { mode: "Ranked" })]);
  Stats.pick("Ranked"); assert.equal(Stats.look("kills").nights.length, 1);
  Stats.pick("Quick Cash"); const v = text(P.page()); assert.match(v, /Elims per game 40\.0/); assert.doesNotMatch(v, /Rounds per game/); assert.ok(!has("rounds"));
  // The card stays with the tournaments, whatever the page shows.
  assert.doesNotMatch(Card.html(), /40/);
  // One kind only: nothing to pick.
  id = 0; Stats.pick(null); use([game([round(false)])]); assert.doesNotMatch(P.page(), /data-m=/);
});
test("a number that isn't sure is left out, never a zero", () => {
  const g = game([round(true, 9, 4), { ...round(true), deaths: none }, round(false, 3, 1)]);
  use([g, game([{ ...round(false), kills: none }])]);
  const v = Stats.look("kd"); assert.equal(v.was.v, 12 / 5); assert.equal(v.now.v, null); assert.match(v.word, /^No sure number/);
  location.hash = "#/progress/kd"; const p = P.page("kd"); location.hash = "#/progress";
  assert.match(p, /1 game left out: the number isn't sure/); assert.doesNotMatch(p, /NaN|undefined|null/);
  assert.equal((p.match(/data-tip/g) || []).length, 1); assert.match(P.page(), /<strong>–<\/strong>/);
});
test("dying first: how often, what it cost, and a way to each of them", () => {
  const first = (...times) => ({ first: { n: times.length, from_ms: START, times } }), at = (min, more) => ({ at_ms: START + min * 6e4, ...more });
  use([game([{ ...round(true), first: { n: null, from_ms: 0 } }]),
    game([{ ...round(true), ...first(at(2, { mate_ms: 6000, wiped_ms: 8000 }), at(5, { revived_ms: 5000, again_ms: 4200 })) }, { ...round(false), ...first() }, { ...round(false), ...first(at(21, { revived_ms: 9000 })) }])]);
  assert.match(on("first"), /1\.0 .* 3 games, times per round|1\.0 .* 1 game, times per round/); assert.equal((P.page().match(/#\/progress\/first/g) || []).length, 1, "a name in the last line, no card");
  location.hash = "#/progress/first"; const html = P.page("first"), t = text(html); location.hash = "#/progress";
  assert.match(t, /3 of your 15 deaths/); assert.match(t, /got you back up 2 times , down again right after in 1 ?\./); assert.match(t, /fell after you 1 time , the whole team in 1 ?\./);
  // The newest first, with the game's own times.
  assert.match(t, /When it happened A teammate got you back up Seoul, Dec 2, final, 21:00 Back up, down again 4 seconds later Seoul, Dec 2, round 1, 5:00 Then the whole team went down Seoul, Dec 2, round 1, 2:00/);
  assert.match(html, new RegExp(`data-game="g1" data-at="${START + 21 * 6e4}"`)); assert.match(t, /1 game left out/);
  // Older games say nothing of it: no zero.
  id = 0; use([game([round(true)])]); assert.match(on("first"), /– No sure number/); assert.match(text(P.page("first")), /No sure number yet/); assert.doesNotMatch(text(P.page("first")), /When it happened|undefined|NaN/);
});
test("the cashouts your team kept: the last 20 against the 20 before, and how the others went", () => {
  const had = (...l) => ({ ...round(true), cashouts: l }), K = { kept: true }, S = { kept: false }, W = { kept: false, stood: { down: 3, of: 3 } }, D = (down, of = 3) => ({ kept: false, stood: { down, of } }), times = (n, c) => many(n, () => c);
  const line = () => /Cashouts kept (.*)$/.exec(on("rounds"))?.[1], last = (...l) => { id = 0; use([game([had(...times(20 - l.length, K), ...l)])]); return line(); };
  use([game([had(...times(19, K)), round(false)])]); assert.equal(Stats.cashouts(), null); assert.doesNotMatch(on("rounds"), /Cashouts kept/);
  assert.equal(last(), "20 of your last 20 None were stolen.");
  assert.equal(last(S), "19 of your last 20 1 was stolen."); assert.equal(last(W), "19 of your last 20 1 was stolen, with all of you down.");
  assert.equal(last(S, S), "18 of your last 20 2 were stolen."); assert.equal(last(W, W), "18 of your last 20 2 were stolen, both with all of you down.");
  assert.equal(last(W, W, W), "17 of your last 20 3 were stolen, all 3 with all of you down.");
  assert.equal(last(W, S), "18 of your last 20 2 were stolen: 1 with all of you down, 1 not sure.");
  assert.equal(last(W, W, W, S, S, S), "14 of your last 20 6 were stolen: 3 with all of you down, 3 not sure.");
  assert.equal(last(W, W, W, D(1), D(2), D(0)), "14 of your last 20 6 were stolen: 3 with all of you down, 2 with somebody down, 1 with all of you up.");
  assert.equal(last(D(2, 2), D(2, 2), D(1, 2)), "17 of your last 20 3 were stolen: 2 with both of you down, 1 with somebody down."); assert.equal(last(D(0)), "19 of your last 20 1 was stolen, with all of you up.");
  // Over the games, the newest last; the buttons go for this line too, and a report without them doesn't count.
  id = 0; use([game([had(...times(5, W))]), game([had(...times(13, K), ...times(7, W))]), game([round(false)]), game([had(...times(15, K)), had(...times(5, S))], { mode: "Ranked" })]);
  assert.equal(line(), "15 of your last 20 13 of the 20 before 5 were stolen.");
  Stats.pick("Ranked"); assert.equal(line(), "15 of your last 20 5 were stolen.");
  Stats.pick("Tournament"); assert.match(line(), /^13 of your last 20 7 were stolen, all/);
  id = 0; Stats.pick(null); use([cash(true, 9, 5)]); assert.doesNotMatch(on("rounds"), /Cashouts kept/);
});
test("one of you down: how often all of you were up again, the last 50 against the 50 before", () => {
  const downs = (up, wiped) => ({ ...round(true), first: { n: 0, from_ms: 0, times: [] }, up_again: [...many(up, () => true), ...many(wiped, () => false)] });
  const page = (...l) => { id = 0; use([game(l)]); location.hash = "#/progress/first"; const t = text(P.page("first")); location.hash = "#/progress"; return t; };
  assert.doesNotMatch(page(downs(30, 19)), /one of you went down first/, "too few to say");
  assert.match(page(downs(33, 17)), /All up again 33 of the last 50 times one of you went down first The whole team went down the other 17 times/);
  assert.match(page(downs(29, 21), downs(33, 17)), /All up again 33 of the last 50 times one of you went down first 29 of the 50 before The whole team went down the other 17 times/);
  assert.match(page(downs(49, 1)), /the other 1 time/); assert.match(page(downs(50, 0)), /The whole team never went down/);
  assert.doesNotMatch(page(round(true)), /undefined|NaN|one of you went down/);
});
test("the last number of a large graph is never on the words under it", () => {
  const last = (v, mean = 0.7, max = 2.5) => /<b class="([^"]*)">x<\/b>/.exec(Plot.html([{ v: 2, x: "Dec 4", l: "2.0" }, { v, x: "Today", l: "x" }], { name: "", big: true, min: 0, max, mean: { y: mean, l: "" } }))[1].trim();
  // At 170 px, the lowest it gets, it takes 28 px under its dot.
  for (let v = 0; v <= 2.5; v += 0.05) if (/low/.test(last(v, 2.5))) assert.ok((v / 2.5) * 170 >= 28, `${v}`);
  assert.equal(last(0), "r"); assert.equal(last(0.2), "r"); assert.equal(last(1, 1.5), "r low"); assert.equal(last(2), "r");
});
test("an end nobody saw says nothing of how far it went", () => {
  use([game([round(true), { ...round(null), through: null }]), game([round(true), round(false)])]);
  assert.equal(Stats.look("rounds").was.v, null); assert.deepEqual([Stats.far().n, Stats.far().steps], [1, [1, 0, 0]]);
  // A recording begun after round 1: that round was passed.
  id = 0; use([game([null, round(true), round(true)])]); assert.deepEqual(Stats.far().steps, [1, 1, 1]);
});

test("rank: only scores the game showed, a gap where one wasn't read", () => {
  use(many(8, () => game([round(false)], { mode: "Ranked" })), scores([null, 24000, 24500, null, 25600, 26000, 27600, null]));
  const r = Stats.rank(); assert.deepEqual(r.pts.map((p) => p.v), [24000, 24500, null, 25600, 26000, 27600, null]);
  assert.deepEqual([r.name, r.next, r.gain], ["Gold 1", { name: "Platinum 4", away: 2400 }, null]); assert.match(text(P.page()), /Gold 1 2,400 RS to Platinum 4 27,600 RS last read on Dec 7/);
  const p = P.page("rank"); assert.equal((p.match(/<i class="out [^"]*" style/g) || []).length, 2); assert.match(p, /class="gap" d="M/); assert.match(p, /2 games whose score wasn&#39;t|2 games whose score wasn't read/);
  // What the last night brought: from the score before it to the one after.
  state.ranked = scores([24000, 24500, 25600]); assert.equal(Stats.rank().gain, 1100); assert.match(text(P.page()), /\+1,100 RS (on Dec 3|tonight|last night)/);
  // Diamond 1 is the last one it can tell: nothing comes after it.
  state.ranked = scores([47600, 48000]); assert.equal(Stats.rank().next, null); assert.doesNotMatch(P.page("rank"), /Ruby|undefined|null|NaN/);
  // No score read, or no ranked game: no rank at all, and its address shows the page.
  state.ranked = scores([null]); assert.ok(!has("rank")); assert.match(P.page("rank"), /pg-grid/);
  // A game whose report is gone keeps its dot, with nothing to open.
  state.ranked = [...scores([24000]), { id: "gone", started_ms: START + 9 * DAY, map: null, rs_shown: 24400 }]; assert.doesNotMatch(P.page("rank"), /game\/gone/); assert.match(P.page("rank"), /game\/g0/);
});
test("a stat's own page: every night, or every game with where a click leads", () => {
  use([game([round(true, 6, 3), round(false, 2, 5)]), game([round(true, 10, 2), round(false, 9, 2)], { map: "<b>\"x" })]);
  const p = P.page("kills"); assert.equal((p.match(/data-go="game"/g) || []).length, 2); assert.match(text(p), /^Progress .*By night By game/); assert.match(p, /aria-current="page">Elims/);
  assert.doesNotMatch(p + P.page(), /<b>"x/);
  // One night: there is nothing to see by night, so it's the games.
  id = 0; use([game([round(true, 6), round(false, 2)])]); const one = P.page("kills"); assert.match(one, /data-go="#\/game\/g0"/); assert.doesNotMatch(one, /data-by/); assert.match(one, /Out in round 2, 8 elims/);
  assert.match(P.page("nonsense"), /pg-grid/);
});
test("few games: a sentence, not a shaky verdict", () => {
  use([]); state.sessions = []; assert.match(text(P.page()), /No games yet/); assert.equal(Card.html(), "");
  state.sessions = [{ id: "b", mode: "Cashout (Bots)" }]; assert.match(text(P.page()), /None of your games count here yet/);
  use([game([round(false)], { reading: true })]); assert.match(text(P.page()), /still being read/);
  id = 0; use([game([round(false, 9, 1)])]); const v = text(P.page()); assert.match(v, /1 game, too few to compare/); for (const k of ["kd", "kills", "deaths"]) { assert.match(on(k), /Only 1 round/, k); assert.doesNotMatch(on(k), /Better|Worse|NaN/, k); } assert.doesNotMatch(v, /Better|Worse|NaN/); assert.match(on("rounds"), /How far you get Too early to compare\. Play 9 more\./); for (const k of ["kills", "deaths"]) assert.doesNotMatch(on(k), /usual player|other players|when you got through/, k);
  id = 0; use([game([round(true), round(true), round(false)])]); assert.equal(Stats.look("kd").word, "Your first night");
});
test("only the last 30 nights", () => {
  use(many(40, (i) => game([round(true, i < 10 ? 50 : 5), round(false, i < 10 ? 50 : 5)])));
  assert.equal(Stats.look("kills").was.v, 5); assert.equal(Stats.far().n, 30);
});

test("against others: far enough from the usual player, and not by luck", () => {
  use(many(12, (i) => game([round(i % 2 === 0, 9 + (i % 3), 5 + (i % 2), 3, 0)])));
  assert.deepEqual(Stats.others().map((x) => x.side), [1, 0, 0, -1]); assert.match(on("kills"), /At your last TAB you have 10\.0 , other players 5\.0 \. You get more than the usual player\./);
  assert.match(on("deaths"), /you have 5\.5 , other players 5\.0 \. That's about even\./); assert.match(on("revives"), /you have 0\.0 , other players 1\.0 \. You revive less than the usual player\./);
  // One huge game doesn't make elims a strength.
  id = 0; use(many(12, (i) => game([round(false, i ? 5 : 60)]))); assert.equal(Stats.others()[0].side, 0);
  // More deaths is worse.
  id = 0; use(many(12, (i) => game([round(false, 5, 8 + (i % 2))]))); assert.equal(Stats.others()[1].side, -1); assert.match(on("deaths"), /You die more than the usual player\./);
});
test("the number that sets the rounds you win apart stands on its own page", () => {
  // Ten rounds got through with 3 or 4 deaths, ten lost with 7 or 8; the rest is the same.
  use(many(20, (i) => game([round(i % 2 === 0, 5, i % 2 ? 7 + (i % 4 > 1) : 3 + (i % 4 > 1))])));
  const f = Stats.focus(); assert.deepEqual([f.key, f.through, f.out], ["deaths", 3.5, 7.5]);
  assert.match(on("deaths"), /Deaths per round: 3\.5 when you got through, 7\.5 when you went out\./); assert.doesNotMatch(text(P.page()), /when you got through/);
  id = 0; use(many(20, (i) => game([round(i % 2 === 0, i % 2 ? 4 : 9)]))); assert.match(on("kills"), /Elims per round: 9\.0 when you got through, 4\.0 when you went out\./); assert.doesNotMatch(on("deaths"), /when you got through/);
});
test("nothing that sets them apart is made up", () => {
  use(many(20, (i) => game([round(i % 2 === 0, 6, 3 + (i % 5))]))); assert.equal(Stats.focus(), null);
  // More deaths in the rounds got through isn't advice to die more.
  id = 0; use(many(20, (i) => game([round(i % 2 === 0, 5, i % 2 ? 2 : 9)]))); assert.equal(Stats.focus(), null);
  // Round 2 is harder and has more deaths: that alone is no reason.
  id = 0; use(many(40, (i) => (i % 2 ? game([round(true, 5, 3 + (i % 4 > 1)), round(false, 5, 7 + (i % 4 > 1))]) : game([round(false, 5, 3 + (i % 4 > 1))])))); assert.equal(Stats.focus(), null); for (const k of ["kd", "kills", "deaths", "assists", "revives"]) assert.doesNotMatch(on(k), /when you got through/, k);
});

// Asked for on 2026-12-25: K/D and elims per round say the same thing twice, and
// the player decides what stands on the card.
test("the card: rank score, K/D and revives, with the numbers of the Progress page", () => {
  use(many(4, (i) => game([round(true, 6 + i, 4), round(true, 6 + i, 4), round(false, 6, 4, 3, 2)], { mode: "Ranked" })), scores([26000, 26500, 26400, 26900]));
  assert.deepEqual(Card.slots(Stats.main()), ["rank", "kd", "revives"]);
  const c = text(Card.html()), p = text(P.page()), kd = Stats.look("kd").now.v.toFixed(2); assert.match(c, /Rank score 26,900 \+500 /); assert.match(c, new RegExp(`K/D ${kd} Better, `)); assert.match(p, new RegExp(`K/D ${kd} ▲ Better`));
});
test("the card: a pick is kept, and no stat stands there twice", () => {
  use(many(4, () => game([round(true), round(true), round(false)])), scores([26000, 26500])); const m = Stats.main();
  Card.put(m, 1, "wins"); assert.deepEqual(Card.slots(m), ["rank", "wins", "revives"]); assert.equal(kept["fr.card"], '["rank","wins","revives"]');
  Card.put(m, 0, "revives"); assert.deepEqual(Card.slots(m), ["revives", "wins", "rank"], "the two swap");
  for (const bad of ["{", '"x"', '["kd","kd","nope"]', "null"]) { kept["fr.card"] = bad; const l = Card.slots(m); assert.equal(new Set(l).size, 3, bad); assert.ok(l.includes("kd")); }
  // Without a ranked game there is no rank score to pick; the next one stands there.
  delete kept["fr.card"]; state.ranked = []; assert.deepEqual(Card.slots(m), ["kd", "revives", "wins"]); assert.ok(!Card.can(m).includes("rank"));
});
test("the card: a win rate says over how many games, and too few is said plainly", () => {
  const won = (i) => game(i % 6 ? [round(false)] : [round(true), round(true), round(true)]);
  use(many(12, won)); let n = Card.number("wins", Stats.main()); assert.deepEqual([n.v, n.em], ["17%", "2 wins in 12 games"]);
  id = 0; use(many(9, won)); n = Card.number("wins", Stats.main()); assert.deepEqual([n.v, n.em], ["–", "Too early, play 1 more"]);
  // One round last time: that number, as on Progress, and it says so. On 26 December the
  // card had the one from before, or a dash, where Progress had 1.80.
  id = 0; use([game([round(true, 8, 4), round(true, 8, 4), round(false, 8, 4)]), game([round(false, 0, 9)])]); n = Card.number("kd", Stats.main());
  assert.deepEqual([n.v, n.em, n.dir], ["0.00", "Only 1 round, 2.00 before", null]); assert.match(text(Card.html()), /, only 1 round /);
  id = 0; use([game([round(false, 0, 9)])]); n = Card.number("kd", Stats.main()); assert.deepEqual([n.v, n.em], ["0.00", "Only 1 round"]);
  id = 0; use([game([round(true, 8, 4), round(true, 8, 4), round(false, 8, 4)]), game([null])]); n = Card.number("kd", Stats.main()); assert.deepEqual([n.v, n.em], ["–", "No sure number, 2.00 before"]);
  // Whatever was played, the two pages have the same number.
  for (const l of [[game([round(false, 9, 5)])], [game([round(true, 8, 4)]), game([round(false, 3, 5)])], many(9, won)]) { id = 0; use(l); const m = Stats.main(), page = text(P.page()); for (const k of ["kd", "kills", "deaths", "revives"]) { const v = " " + Card.number(k, m).v + " "; assert.ok(on(k).includes(v), k + v); if (k !== "revives") assert.ok(page.includes(v), k + v); } }
});

test("what you play with: the loadout of most rounds, how each goes, what got your elims", () => {
  const akm = ["Dematerializer", "AKM", "Pyro Grenade", "Jump Pad", "Defibrillator"], light = ["Grappling Hook", "XP-54", "Pyro Grenade", "Translocator", "Vanishing Bomb"], sonar = akm.with(2, "Sonar Grenade");
  const r = (arms, k = 6, d = 4) => ({ ...round(true, k, d), arms });
  // Nothing known, as in every report from before: neither its name nor the page.
  use([game([round(true), { ...round(true), arms: {} }])]); assert.equal(Stats.arms(), null); assert.equal(has("weapons"), false);
  location.hash = "#/progress/weapons"; assert.match(text(P.page("weapons")), /K\/D/, "all the stats instead"); location.hash = "#/progress";
  id = 0; use([game([r({ with: akm, by: [["AKM", 5], ["Pyro Grenade", 1]] }), r({ with: akm, by: [["AKM", 4]] }), r({ with: sonar, by: [["AKM", 6]] })]), game([r({ with: akm, by: [["AKM", 6]] }), r({ with: akm, by: [["AKM", 6]] })]), game([r({ with: light, by: [["XP-54", 6]] }, 6, 9), r({ by: [["AKM", 6]] }), null])]);
  const a = Stats.arms(); assert.deepEqual([a.known, a.left, a.elims, a.unread], [6, 1, 40, 2]);
  assert.deepEqual(a.sets.map((w) => [w.items, w.n, w.kd]), [[akm, 4, 1.5], [sonar, 1, null], [light, 1, null]]);
  assert.ok(has("weapons")); assert.match(on("weapons"), /AKM Your most used loadout with Dematerializer, Pyro Grenade, Jump Pad, Defibrillator In 4 of the 6 rounds we could read since/);
  // Every loadout, the most used first, with how it went.
  id = 0; use([game([r({ with: akm }), r({ with: akm }), r({ with: akm }), r({ with: sonar }), r({ with: sonar }), r({ with: light })])]); assert.match(on("weapons"), /Pyro Grenade, Jump Pad, Defibrillator 3 6\.0 1\.50 AKM Dematerializer, Sonar Grenade, Jump Pad, Defibrillator 2 Too early to say XP-54/);
  id = 0; use([game([r({ with: akm }), r({ with: akm }), r({ with: akm }), r({ with: light }, 6, 3), r({ with: light }, 6, 3), r({ with: light }, 6, 3)])]); assert.match(on("weapons"), /XP-54 Grappling Hook, Pyro Grenade, Translocator, Vanishing Bomb 3 6\.0 2\.00/);
  id = 0; use([game([r({ with: akm, by: [["AKM", 5], ["Pyro Grenade", 1]] }), r({ with: akm, by: [["AKM", 4]] }), r({ with: sonar, by: [["AKM", 6]] })]), game([r({ with: akm, by: [["AKM", 6]] }), r({ with: akm, by: [["AKM", 6]] })]), game([r({ with: light, by: [["XP-54", 6]] }, 6, 9), r({ by: [["AKM", 6]] }), null])]);
  const t = text(P.page("weapons")); assert.match(t, /AKM Dematerializer, Pyro Grenade, Jump Pad, Defibrillator 4 6\.0 1\.50 AKM Dematerializer, Sonar Grenade, Jump Pad, Defibrillator 1 Too early to say XP-54/); assert.match(t, /What got your elims AKM 33 XP-54 6 Pyro Grenade 1/); assert.match(t, /1 round left out.* 2 elims left out/); assert.doesNotMatch(t, /undefined|NaN|\u2014/);
  // Two rounds are no habit yet.
  id = 0; use([game([r({ with: akm }), r({ with: akm })])]); assert.equal(Stats.arms(), null);
  // A round whose elims aren't sure counts for neither.
  const unsure = { ...r({ with: akm, by: [["AKM", 5]] }), kills: { n: null, versus: null } };
  id = 0; use([game([unsure, unsure, unsure])]); assert.equal(Stats.arms().elims, 0); assert.doesNotMatch(text(P.page("weapons")), /What got|undefined|NaN/);
});
// 26 December: at 1360x860, the size the app opens at, Quick Cash lay outside the window.
test("the kinds of games go to a second line where they don't fit, at any size", () => {
  const css = readFileSync(new URL("../ui/progress.css", import.meta.url), "utf8").replace(/@media[^{]*\{(?:[^{}]*\{[^{}]*\})*[^{}]*\}/g, "");
  assert.match(css, /\.pg-top:has\(\.pg-tabs\) \{ flex-wrap: wrap; \}/, "not only below a width");
});

test("the days under a line: every second, third and so on when they would touch, always the first and the last", () => {
  const words = (step, wide, last = wide) => Array.from({ length: 11 }, (_, i) => [i * step - (i === 10 ? last : wide) / 2, i * step + (i === 10 ? last : wide) / 2]);
  assert.deepEqual(Plot.keep(words(60, 40)), [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10]); // room for all: nothing changes
  assert.deepEqual(Plot.keep(words(40, 40)), [0, 2, 4, 6, 8, 10]);
  assert.deepEqual(Plot.keep(words(40, 40, 120)), [0, 2, 4, 6, 10]); // the last one is wide: its neighbour goes
  assert.deepEqual(Plot.keep(words(20, 40)), [0, 3, 6, 10]);
  assert.deepEqual(Plot.keep(words(2, 40)), [0, 10]); assert.deepEqual(Plot.keep([[0, 40]]), [0]); assert.deepEqual(Plot.keep([[0, 40], [20, 60]]), [0, 1]);
});
test("a number of a large graph stands where the line leaves room, and not on the dashed one", () => {
  const sides = (vs, mean = 9.9) => [...Plot.html(vs.map((v) => ({ v, x: "", l: "n" })), { name: "", big: true, min: 0, max: 10, mean: { y: mean, l: "" } }).matchAll(/<b class="([^"]*)">n<\/b>/g)].map((m) => /low/.test(m[1])).slice(1, -1);
  assert.deepEqual(sides([5, 8, 5]), [false]); assert.deepEqual(sides([8, 5, 8]), [true]); // a peak, a dip
  assert.deepEqual(sides([9, 5, 4]), [true]); assert.deepEqual(sides([5, 4, 1]), [false]); // steep down to it, steep down from it
  assert.deepEqual(sides([5, 5, 5]), [false]); assert.deepEqual(sides([8, 1, 8]), [false]); // the days stand right under that one
  assert.deepEqual(sides([4.5, 5, 7], 4.3), [false]);
});
test("too few games for every number: said once, at the top", () => {
  id = 0; use([game([round(true)], { mode: "Quick Cash", tournament: false })]); Stats.pick("Quick Cash"); const t = text(P.page());
  assert.match(t, /1 game, too few to compare/); assert.doesNotMatch(t, /Only 1 game/); Stats.pick(null);
});
test("numbers that are all the same, also all 0, draw a line through the middle", () => {
  id = 0; use(many(3, () => game([round(true, 0, 3)]))); const kills = /href="#\/progress\/kills".*?<\/a>/s.exec(P.page())?.[0]; assert.match(kills, /top:50%/); assert.doesNotMatch(kills, /top:100%/);
});

// The page asked for on 2026-12-27: a quick look at whether it got better, the rank first,
// and fewer things. Green and red say it, gold is only for the rank.
const boxes = () => [...P.page().matchAll(/<a class="(pg-stat[^"]*)" href="#\/progress\/(\w+)">([^]*?)<\/a>/g)].map((m) => [m[2], m[3], m[1]]), tone = (html) => /class="pt (\w*) /.exec(html)[1];
test("the page: your rank and three stats, all others a small tile below that opens", () => {
  const akm = ["Dematerializer", "AKM", "Pyro Grenade", "Jump Pad", "Defibrillator"], r = { ...round(true), arms: { with: akm } };
  use(many(3, () => game([r, r, round(false)], { mode: "Ranked" })), scores([26000, 26500, 26900]));
  assert.deepEqual(boxes().map(([k]) => k), ["rank", "kd", "kills", "deaths"]); assert.match(boxes()[0][2], /pg-climb/);
  const last = /<nav class="pg-else"[^]*?<\/nav>/.exec(P.page())[0]; assert.match(text(last), /^Died first (?:[\d.]+ )?Assists [\d.]+ Revives [\d.]+ Rounds per game 3\.0 Weapons$/);
  // Each opens its own page, and all of them stand in the tabs there.
  for (const [, k, name] of last.matchAll(/href="#\/progress\/(\w+)"><b>([^<]+)/g)) { const p = P.page(k); assert.match(p, new RegExp(`aria-current="page">${name}<`), k); assert.equal((p.match(/class="tab /g) || []).length, 9, k); }
  // How far you get and the cashouts are with the rounds.
  assert.match(on("rounds"), /How far you get/);
  // No ranked game, or a game of one round: no rank, no rounds.
  Stats.pick(null); use(many(3, () => cash(true, 9, 5))); assert.deepEqual(boxes().map(([k]) => k), ["kd", "kills", "deaths"]); assert.match(P.page(), /pg-grid alone/); assert.match(text(P.page()), /Died first (?:[\d.]+ )?Assists [\d.]+ Revives [\d.]+$/);
});
test("on Home's card better is green and worse is red as on Progress, gold is only the rank score's", () => {
  const night = (k, d) => game([round(true, k, d), round(true, k, d), round(false, k, d)], { mode: "Ranked" }), of = (rs, ...l) => { id = 0; use(l, scores(rs)); return [...Card.html().matchAll(/<em class="(\w*)"/g)].map((m) => m[1]); };
  assert.deepEqual(of([26000, 26500], night(5, 5), night(9, 3)).slice(0, 2), ["up", "better"]); assert.deepEqual(of([26500, 26000], night(9, 3), night(5, 5)).slice(0, 2), ["worse", "worse"]);
  const css = (f) => readFileSync(new URL("../ui/" + f, import.meta.url), "utf8"), [, up, down] = /--up: (#\w+); --down: (#\w+);/.exec(css("progress.css"));
  assert.ok(css("pages.css").includes(`.cd-s em.up { color: var(--gold); } .cd-s em.better { color: ${up}; } .cd-s em.worse { color: ${down}; }`));
});
test("a line is green when the last night was better, red when it was worse, and for deaths fewer is better", () => {
  const night = (k, d) => game([round(true, k, d), round(true, k, d), round(false, k, d)]), of = (...l) => { id = 0; use(l); return Object.fromEntries(boxes().map(([k, html]) => [k, tone(html)])); };
  assert.deepEqual(of(night(5, 5), night(9, 3)), { kd: "good", kills: "good", deaths: "good" });
  assert.match(text(P.page()), /Deaths per round 3\.0 ▼ Better 5\.0 before/, "the arrow and the word stay"); assert.match(P.page(), /<b class="better"><i aria-hidden="true">▼<\/i> Better<\/b>/);
  assert.deepEqual(of(night(5, 5), night(3, 9)), { kd: "bad", kills: "bad", deaths: "bad" }); assert.match(P.page(), /<b class="worse"><i aria-hidden="true">▲<\/i> Worse<\/b>/);
  assert.deepEqual(of(night(5, 5), night(5, 5)), { kd: "same", kills: "same", deaths: "same" }); assert.doesNotMatch(P.page(), /class="(better|worse)"/);
  assert.equal(of(night(5, 5)).kd, "same", "nothing to compare with"); assert.equal(of(night(5, 5), game([round(false, 9, 1)])).kd, "same", "too few rounds");
  // Its own page has the same colour and the same large word; how often you died first is never good or bad.
  of(night(5, 5), night(3, 9)); assert.equal(tone(P.page("deaths")), "bad"); assert.match(P.page("deaths"), /<p class="pg-says"><b class="worse">/); assert.doesNotMatch(P.page("first"), /class="pt (good|bad) /);
});
test("the rank's line is always gold; less score is said in red, with the arrow down", () => {
  const play = (...vs) => { id = 0; use(many(vs.length, () => game([round(true), round(false)], { mode: "Ranked" })), scores(vs)); return boxes()[0][1]; };
  let r = play(26000, 26500); assert.equal(tone(r), "gold"); assert.match(r, /<b class="better"><i aria-hidden="true">▲<\/i> \+500 RS<\/b>/);
  r = play(26500, 26080); assert.equal(tone(r), "gold"); assert.match(r, /<b class="worse"><i aria-hidden="true">▼<\/i> .420 RS<\/b>/); assert.equal(tone(P.page("rank")), "gold"); assert.match(P.page("rank"), /<b class="worse">/);
});
test("the green and the red are read on every card, apart for who sees them alike, and gold is the rank's", () => {
  const css = read("progress.css"), v = (n, from = css) => new RegExp(`${n}: (#[0-9a-f]{6})`, "i").exec(from)[1], light = (h) => { const [r, g, b] = [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16) / 255).map((x) => (x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4)); return 0.2126 * r + 0.7152 * g + 0.0722 * b; }, ratio = (a, b) => { const [x, y] = [light(a), light(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
  const up = v("--up"), down = v("--down");
  for (const p of ["--panel", "--panel-2"]) for (const c of [up, down]) assert.ok(ratio(c, v(p, read("styles.css"))) >= 3, `${c} on ${p}`); // large letters and lines
  assert.ok(ratio(up, down) >= 1.8, "not only another hue");
  // That is enough for large letters only: the word is never small, on a small window either.
  const sizes = [...css.matchAll(/\.pg-says b \{[^}]*?(?:font-size: |800 )(\d+)px/g)].map((m) => Number(m[1])); assert.ok(sizes.length >= 3 && sizes.every((n) => n >= 24), sizes.join());
  assert.deepEqual([...css.matchAll(/([^{}]*\.better[^{}]*)\{ color: var\(--gold\)/g)].map((m) => m[1].trim().split("\n").at(-1)), [".better", ".pg .pg-top1 .pg-says b.better"], "the card on Home, and the rank");
});
test("what isn't counted has its place in the lines, hollow or half full, never as a value", () => {
  const out = { ...round(true), kills: { n: null }, deaths: { n: null }, left: "gap" }, of = (l) => { id = 0; use(l); return Object.fromEntries(boxes())["kills"]; }, dots = (h) => [...h.matchAll(/<i class="([^"]*)" style="left:([\d.]+)%;top:([\d.]+)%" data-tip="([^"]*)"/g)].map((m) => ({ c: m[1].trim().split(/\s+/), top: Number(m[3]), tip: m[4] }));
  const full = (k) => game([round(true, k), round(true, k)], { map: "Kyoto" });
  const mid = of([full(4), game([out, out], { map: "Seoul" }), full(8)]), [a, b, c] = dots(mid);
  assert.ok(b.c.includes("out") && b.top === (a.top + c.top) / 2, "on the way between the two"); assert.match(b.tip, /Seoul, round 1: part of its video is missing/); assert.doesNotMatch(b.tip, /<b|&lt;b/); assert.match(mid, /class="gap"/); assert.match(mid, /Not counted</);
  const some = of([full(4), game([out, round(true, 8)], { map: "Seoul" })]); assert.ok(dots(some)[1].c.includes("part")); assert.match(some, /, 1 round not counted</); assert.match(dots(some)[1].tip, /Seoul, round 1: part/);
  const end = dots(of([full(4), game([out, null], { map: "Seoul" })])); assert.ok(end[1].c.includes("out") && end[1].top === end[0].top); assert.match(end[1].tip, /round 2: it wasn(&#39;|')t recorded/);
  assert.doesNotMatch(of([game([out, out])]), /NaN|undefined|Infinity/); assert.doesNotMatch(of([full(4), full(8)]), /class="[^"]*(out|part)/);
});
test("the rounds a night leaves out are named, with why; more than one behind a click", () => {
  const out = { ...round(true), kills: { n: null }, deaths: { n: null }, left: "gap" };
  use([game([round(true), round(true)], { map: "Kyoto" })]); assert.doesNotMatch(P.page(), /pg-out/);
  use([game([out, round(true)], { map: "Kyoto" })]); assert.match(text(P.page()), /Round 1 on Kyoto isn't counted: part of its video is missing\./);
  use([game([out, null], { map: "Kyoto" })]); assert.match(text(P.page()), /2 rounds aren't counted\. Which ones\? Round 1 on Kyoto Part of its video is missing Round 2 on Kyoto It wasn't recorded/);
});
