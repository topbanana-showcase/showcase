// Your numbers (ui/stats.js), the Progress page (ui/progress.js) and the card on
// the home page (ui/card.js): node --test devtest/progress.test.mjs
import { test, beforeEach } from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { readFileSync } from "node:fs";
const need = createRequire(import.meta.url), ui = new URL("../ui/", import.meta.url);
// The few helpers they share with app.js, taken from there.
const app = readFileSync(new URL("app.js", ui), "utf8").replace(/\r\n/g, "\n"), line = (name) => new RegExp(`^const ${name} = .*$`, "m").exec(app)[0];
const kept = {};
Object.assign(globalThis, { Marks: need("../ui/marks.js").Marks, BestMoments: need("../ui/moments.js").BestMoments, state: {}, location: { hash: "#/progress" }, localStorage: { getItem: (k) => kept[k] ?? null, setItem: (k, v) => (kept[k] = v) } });
Object.assign(globalThis, new Function(`${["esc", "pad", "TIERS", "DIV", "nextRank", "fmt", "signed", "rsAfter"].map(line).join("\n")}\n${/^function rankAt[^]*?^}/m.exec(app)[0]}\n${/^function clock[^]*?^}/m.exec(app)[0]}\nreturn { esc, clock, DIV, nextRank, fmt, signed, rsAfter, rankAt };`)());
globalThis.Gear = need("../ui/gear.js").Gear; globalThis.Stats = need("../ui/stats.js").Stats; globalThis.Plot = need("../ui/plot.js").Plot;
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
  const f = Stats.focus(); assert.deepEqual([f.key, f.goal, f.through, f.out, f.hit, f.of], ["empty", 3, 2, 5, 5, 10]);
  const t = text(P.page()); assert.match(t, /Work on Deaths without an elim Lives where you got nobody, per round You got through 2\.0 You went out 5\.0 Goal: 3 or fewer per round\. You did it in 5 of your last 10\./);
  assert.doesNotMatch(t, /Dying less/); assert.match(P.page(), /pg-fix" href="#\/progress\/deaths"/);
  assert.ok(!has("empty"));
  assert.match(text(P.page("deaths")), /70 of 130 deaths ended a life where you got nobody\./);
  // The same in both: all your deaths are what is left to say.
  id = 0; use(many(20, (i) => game([r(i % 2 === 0, 2, i % 2 ? 8 : 5)]))); assert.equal(Stats.focus().key, "deaths");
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
  Stats.pick("Ranked"); assert.equal(Stats.look("kills").nights.length, 1);
  Stats.pick("Quick Cash"); const v = text(P.page()); assert.match(v, /Elims per game 40\.0/); assert.doesNotMatch(v, /Rounds per game|How far you get|Work on/);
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
  assert.match(text(P.page()), /Died first per round 1\.0/); assert.equal((P.page().match(/#\/progress\/first/g) || []).length, 1, "one line, no card");
  location.hash = "#/progress/first"; const html = P.page("first"), t = text(html); location.hash = "#/progress";
  assert.match(t, /3 of your 15 deaths/); assert.match(t, /got you back up 2 times , and you were down again right after in 1 of them/); assert.match(t, /fell after you 1 time , the whole team in 1 of them/);
  // The newest first, with the game's own times.
  assert.match(t, /When it happened A teammate got you back up Seoul, Dec 2, final, 21:00 Back up, down again 4 seconds later Seoul, Dec 2, round 1, 5:00 Then the whole team went down Seoul, Dec 2, round 1, 2:00/);
  assert.match(html, new RegExp(`data-game="g1" data-at="${START + 21 * 6e4}"`)); assert.match(t, /1 game left out/);
  // Older games say nothing of it: no zero.
  id = 0; use([game([round(true)])]); assert.match(text(P.page()), /Died first per round – No sure number/); assert.match(text(P.page("first")), /No sure number yet/); assert.doesNotMatch(text(P.page("first")), /When it happened|undefined|NaN/);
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
  assert.deepEqual([r.name, r.next, r.gain], ["Gold 1", { name: "Platinum 4", away: 2400 }, null]); assert.match(text(P.page()), /Gold 1 2,400 RS to Platinum 4 The last score read is from Dec 7/);
  const p = P.page("rank"); assert.equal((p.match(/class="none"/g) || []).length, 2); assert.match(p, /class="gap" d="M/); assert.match(p, /2 games whose score wasn&#39;t|2 games whose score wasn't read/);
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
  const p = P.page("kills"); assert.equal((p.match(/data-go="game"/g) || []).length, 2); assert.match(text(p), /All stats .*By night By game/); assert.match(p, /aria-current="page">Elims/);
  assert.doesNotMatch(p + P.page(), /<b>"x/);
  // One night: there is nothing to see by night, so it's the games.
  id = 0; use([game([round(true, 6), round(false, 2)])]); const one = P.page("kills"); assert.match(one, /data-go="#\/game\/g0"/); assert.doesNotMatch(one, /data-by/); assert.match(one, /Out in round 2, 8 elims/);
  assert.match(P.page("nonsense"), /pg-grid/);
});
test("few games: a sentence, not a shaky verdict", () => {
  use([]); state.sessions = []; assert.match(text(P.page()), /No games yet/); assert.equal(Card.html(), "");
  state.sessions = [{ id: "b", mode: "Cashout (Bots)" }]; assert.match(text(P.page()), /None of your games count here yet/);
  use([game([round(false)], { reading: true })]); assert.match(text(P.page()), /still being read/);
  id = 0; use([game([round(false, 9, 1)])]); const v = text(P.page()); assert.match(v, /Only 1 round/); assert.doesNotMatch(v, /Better|Worse|NaN/); assert.match(v, /Too early to compare\. Play 9 more\./); assert.match(v, /Work on Too early to say/);
  id = 0; use([game([round(true), round(true), round(false)])]); assert.equal(Stats.look("kd").word, "Your first night");
});
test("only the last 30 nights", () => {
  use(many(40, (i) => game([round(true, i < 10 ? 50 : 5), round(false, i < 10 ? 50 : 5)])));
  assert.equal(Stats.look("kills").was.v, 5); assert.equal(Stats.far().n, 30);
});

test("against others: far enough from the usual player, and not by luck", () => {
  use(many(12, (i) => game([round(i % 2 === 0, 9 + (i % 3), 5 + (i % 2), 3, 0)])));
  assert.deepEqual(Stats.others().map((x) => x.side), [1, 0, 0, -1]); assert.match(text(P.page()), /Elims 10\.0 5\.0 More Deaths 5\.5 5\.0 Even .*Revives 0\.0 1\.0 Fewer/);
  // One huge game doesn't make elims a strength.
  id = 0; use(many(12, (i) => game([round(false, i ? 5 : 60)]))); assert.equal(Stats.others()[0].side, 0);
  // More deaths is worse.
  id = 0; use(many(12, (i) => game([round(false, 5, 8 + (i % 2))]))); assert.equal(Stats.others()[1].side, -1); assert.match(text(P.page()), /Work on Dying less You die more than the usual player\./);
});
test("what to work on: the number that sets the rounds you win apart, with a goal halfway", () => {
  // Ten rounds got through with 3 or 4 deaths, ten lost with 7 or 8; the rest is the same.
  use(many(20, (i) => game([round(i % 2 === 0, 5, i % 2 ? 7 + (i % 4 > 1) : 3 + (i % 4 > 1))])));
  const f = Stats.focus(); assert.equal(f.key, "deaths"); assert.equal(f.goal, 5); assert.deepEqual([f.yes, f.no], [{ n: 10, ok: 10 }, { n: 10, ok: 0 }]);
  const v = text(P.page()); assert.match(v, /Work on Dying less/); assert.match(v, /5 deaths or fewer 10 of 10 6 deaths or more 0 of 10/); assert.match(v, /Goal: 5 deaths or fewer per round\. You did it in 5 of your last 10\./);
  assert.match(text(P.page("deaths")), /Goal: 5 deaths or fewer per round\./);
  // More elims in the rounds got through: the goal is a floor.
  id = 0; use(many(20, (i) => game([round(i % 2 === 0, i % 2 ? 4 : 9)]))); assert.match(text(P.page()), /More elims .*7 elims or more 10 of 10 6 elims or fewer 0 of 10/);
});
test("nothing to work on is made up", () => {
  use(many(20, (i) => game([round(i % 2 === 0, 6, 3 + (i % 5))]))); assert.equal(Stats.focus(), null);
  // More deaths in the rounds got through isn't advice to die more.
  id = 0; use(many(20, (i) => game([round(i % 2 === 0, 5, i % 2 ? 2 : 9)]))); assert.equal(Stats.focus(), null);
  // Round 2 is harder and has more deaths: that alone is no reason.
  id = 0; use(many(40, (i) => (i % 2 ? game([round(true, 5, 3 + (i % 4 > 1)), round(false, 5, 7 + (i % 4 > 1))]) : game([round(false, 5, 3 + (i % 4 > 1))])))); assert.equal(Stats.focus(), null); assert.match(text(P.page()), /Nothing stands out/);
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
  // One round last time: the number from before, and it says so.
  id = 0; use([game([round(true, 8, 4), round(true, 8, 4), round(false, 8, 4)]), game([round(false, 0, 9)])]); n = Card.number("kd", Stats.main());
  assert.equal(n.v, "2.00"); assert.match(n.em, /^Before /); assert.match(text(Card.html()), /, only 1 round /);
  id = 0; use([game([round(false, 0, 9)])]); n = Card.number("kd", Stats.main()); assert.deepEqual([n.v, n.em], ["–", "Too few rounds yet"]);
});

test("what you play with: the loadout of most rounds, how each goes, what got your elims", () => {
  const akm = ["Dematerializer", "AKM", "Pyro Grenade", "Jump Pad", "Defibrillator"], light = ["Grappling Hook", "XP-54", "Pyro Grenade", "Translocator", "Vanishing Bomb"], sonar = akm.with(2, "Sonar Grenade");
  const r = (arms, k = 6, d = 4) => ({ ...round(true, k, d), arms });
  // Nothing known, as in every report from before: neither the line nor the page.
  use([game([round(true), { ...round(true), arms: {} }])]); assert.equal(Stats.arms(), null); assert.equal(has("weapons"), false);
  location.hash = "#/progress/weapons"; assert.match(text(P.page("weapons")), /K\/D/, "all the stats instead"); location.hash = "#/progress";
  id = 0; use([game([r({ with: akm, by: [["AKM", 5], ["Pyro Grenade", 1]] }), r({ with: akm, by: [["AKM", 4]] }), r({ with: sonar, by: [["AKM", 6]] })]), game([r({ with: akm, by: [["AKM", 6]] }), r({ with: akm, by: [["AKM", 6]] })]), game([r({ with: light, by: [["XP-54", 6]] }, 6, 9), r({ by: [["AKM", 6]] }), null])]);
  const a = Stats.arms(); assert.deepEqual([a.known, a.left, a.elims, a.unread], [6, 1, 40, 2]);
  assert.deepEqual(a.sets.map((w) => [w.items, w.n, w.kd]), [[akm, 4, 1.5], [sonar, 1, null], [light, 1, null]]);
  assert.match(text(P.page()), /Loadout most used AKM In 4 of 6 rounds 1\.50 K\/D Dematerializer Pyro Grenade Jump Pad Defibrillator K\/D/, "one round with another one says nothing");
  // Beside the rank, before the graphs; the next one by what is different about it.
  id = 0; use([game([r({ with: akm }), r({ with: akm }), r({ with: akm }), r({ with: sonar }), r({ with: sonar }), r({ with: light })])]); assert.match(text(P.page()), /Defibrillator Next: the same with Sonar Grenade, 2 rounds K\/D/);
  id = 0; use([game([r({ with: akm }), r({ with: akm }), r({ with: akm }), r({ with: light }, 6, 3), r({ with: light }, 6, 3), r({ with: light }, 6, 3)])]); assert.match(text(P.page()), /Next: XP-54, 3 rounds, 2\.00 K\/D/);
  id = 0; use([game([r({ with: akm, by: [["AKM", 5], ["Pyro Grenade", 1]] }), r({ with: akm, by: [["AKM", 4]] }), r({ with: sonar, by: [["AKM", 6]] })]), game([r({ with: akm, by: [["AKM", 6]] }), r({ with: akm, by: [["AKM", 6]] })]), game([r({ with: light, by: [["XP-54", 6]] }, 6, 9), r({ by: [["AKM", 6]] }), null])]);
  const t = text(P.page("weapons")); assert.match(t, /AKM Dematerializer, Pyro Grenade, Jump Pad, Defibrillator 4 6\.0 1\.50 AKM Dematerializer, Sonar Grenade, Jump Pad, Defibrillator 1 Too early to say XP-54/); assert.match(t, /What got your elims AKM 33 XP-54 6 Pyro Grenade 1/); assert.match(t, /1 round left out.* 2 elims left out/); assert.doesNotMatch(t, /undefined|NaN|\u2014/);
  // Two rounds are no habit yet.
  id = 0; use([game([r({ with: akm }), r({ with: akm })])]); assert.equal(Stats.arms(), null);
  // A round whose elims aren't sure counts for neither.
  const unsure = { ...r({ with: akm, by: [["AKM", 5]] }), kills: { n: null, versus: null } };
  id = 0; use([game([unsure, unsure, unsure])]); assert.equal(Stats.arms().elims, 0); assert.doesNotMatch(text(P.page("weapons")), /What got|undefined|NaN/);
});
