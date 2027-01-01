// Which best moments the pages show (ui/moments.js): node --test devtest/moments.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
const { BestMoments } = createRequire(import.meta.url)("../ui/moments.js");
// Played on a day of December 2026, at an hour of this PC's own clock.
const on = (day, hour = 20) => new Date(2026, 11, day, hour).getTime(), NOW = on(24, 12);
const mom = (score, more = {}) => ({ title: `m${score}`, score, great: score >= 45, watch: true, at_ms: score, round: 0, ...more });
const game = (id, day, ...moments) => ({ id, started_ms: on(day), moments });
const ids = (l) => l.map((x) => `${x.s.id} ${x.m.score}`), latest = (...games) => ids(BestMoments.latest(games));

test("the home page has the three best of the last time you played, and of the nights before when there are fewer", () => {
  assert.deepEqual(latest(game("a", 23, mom(80), mom(24)), game("b", 22, mom(90), mom(70)), game("c", 22, mom(50)), game("d", 21, mom(99))), ["a 80", "b 90", "c 50"]);
  assert.deepEqual(latest(game("a", 23, mom(80), mom(24)), game("b", 3, mom(40))), ["a 80", "b 40"], "there are no more");
  assert.deepEqual(latest(game("a", 23, mom(90), mom(80), mom(70)), game("b", 23, mom(50))), ["a 90", "b 50", "a 80"], "one from each game first");
  assert.deepEqual(latest(), []);
});
test("a night without any, or still being read, doesn't empty the home page; they stay until you play again", () => {
  assert.deepEqual(latest(game("quiet", 23, mom(12)), game("none", 22), game("b", 3, mom(40))), ["b 40"]);
  assert.deepEqual(latest({ ...game("now", 24), reading: true }, game("b", 23, mom(40))), ["b 40"]);
});
// 29 December: "No highlights yet", with saved ones there. One saved in an older version and not found again has 0 points.
test("with nothing that good the home page has the saved ones, else what there is", () => {
  const saved = mom(0, { saved: true });
  assert.deepEqual(latest(game("a", 23, mom(12)), game("s", 3, saved, mom(9))), ["s 0"]);
  assert.deepEqual(latest(game("a", 23, mom(12)), game("b", 3, mom(24))), ["a 12", "b 24"]);
  assert.deepEqual(latest(game("a", 23, saved), game("b", 3, mom(40))), ["b 40"], "a good one goes first");
  assert.deepEqual(latest(game("a", 23, mom(12, { vote: -1 }))), []);
});
test("one whose video is gone is not on the home page", () => {
  assert.deepEqual(latest(game("a", 10, mom(90, { watch: false }), mom(50))), ["a 50"]);
});
test("a list without moments, or from an older version, is no error", () => {
  assert.deepEqual(latest({ id: "a", started_ms: on(1) }, game("b", 1, { title: "old", score: 70, at_ms: 1 })), []);
});
test("after midnight is still the same night, and each has the name you'd give it", () => {
  const at = (id, day, hour) => ({ id, started_ms: on(day, hour) }), n = (l, now) => BestMoments.nights(l, now).map((x) => [x.name, x.date, x.games.map((g) => g.id).join("")]);
  assert.deepEqual(n([at("a", 22, 21), at("b", 24, 1), at("c", 23, 22), at("d", 20, 14), at("e", 24, 11)], NOW), [["Today", "Dec 24", "e"], ["Last night", "Dec 23", "bc"], ["Tuesday night", "Dec 22", "a"], ["Sunday", "Dec 20", "d"]]);
  assert.equal(n([at("a", 24, 1)], on(24, 2))[0][0], "Tonight"); assert.equal(n([at("a", 23, 13)], NOW)[0][0], "Yesterday"); assert.deepEqual(n([], NOW), []);
});
test("the round goes by the name on its button, and not in a game of one", () => {
  const s = { matches: [{ label: "Knockout Round 1" }, { label: "Final Round" }] };
  assert.equal(BestMoments.roundName(s, mom(1, { round: 1 })), "Final");
  assert.equal(BestMoments.roundName({ matches: [{ label: "Match 1" }] }, mom(1)), "");
  assert.equal(BestMoments.roundName(s, mom(1, { round: 7 })), "");
});

test("a highlight has the same name on every page", () => {
  const l = [["a", 90, "Yoink"], ["b", 80, "Hands off"]].map(([id, score, title]) => game(id, 1, mom(score, { title })));
  assert.deepEqual(BestMoments.latest(l).map((x) => x.m.title), ["Yoink", "Hands off"]); assert.deepEqual(BestMoments.find(l).map((x) => x.m.title), ["Yoink", "Hands off"]);
});
test("the Highlights page has every one there is, best first, of the kind, map and time you pick", () => {
  const l = [{ ...game("a", 23, mom(50, { sorts: ["steal", "wipe"] }), mom(12)), map: "Kyoto" }, { ...game("b", 10, mom(80, { sorts: ["wipe"] }), mom(30, { watch: false })), map: "Seoul" }], f = (o) => ids(BestMoments.find(l, o, NOW));
  assert.deepEqual(f(), ["b 80", "a 50", "a 12"]); assert.deepEqual(f({ days: 7 }), ["a 50", "a 12"]);
  assert.deepEqual(f({ sort: "wipe" }), ["b 80", "a 50"]); assert.deepEqual(f({ sort: "steal" }), ["a 50"]); assert.deepEqual(f({ map: "Seoul" }), ["b 80"]); assert.deepEqual(f({ sort: "revive" }), []);
});
// "Worst first" was there too, until 29 December: the owner took it out.
test("two orders, with every filter and among the saved ones; a gold star goes before more points", () => {
  const l = [{ ...game("a", 23, mom(47, { star: true, at_ms: 5, saved: true }), mom(12, { at_ms: 9 })), mode: "Ranked" }, { ...game("b", 10, mom(57, { at_ms: 1, sorts: ["alone"], saved: true })), mode: "Quick Cash" }], f = (o) => ids(BestMoments.find(l, o, NOW));
  assert.deepEqual(f(), ["a 47", "b 57", "a 12"]); assert.deepEqual(f({ order: "new" }), ["a 12", "a 47", "b 57"]);
  assert.deepEqual(f({ ranked: true }), ["a 47", "a 12"]); assert.deepEqual(f({ order: "new", sort: "alone" }), ["b 57"]); assert.deepEqual(f({ saved: true }), ["a 47", "b 57"]);
});
test("a thumbs down takes one off every list; a thumbs up moves nothing", () => {
  const g = (vote) => [game("a", 10, mom(80, { vote })), game("b", 10, mom(75)), game("c", 10, mom(40, { vote }))], find = (v) => ids(BestMoments.find(g(v)));
  assert.deepEqual(latest(...g(-1)), ["b 75"]); assert.deepEqual(find(-1), ["b 75"]);
  assert.deepEqual(latest(...g(1)), latest(...g(0))); assert.deepEqual(find(1), ["a 80", "b 75", "c 40"]);
});
test("saved ones stay, best first, even with a thumbs down or without video", () => {
  assert.deepEqual(ids(BestMoments.find([game("a", 1, mom(10, { saved: true, vote: -1 }), mom(90)), game("b", 20, mom(20, { saved: true, watch: false }))], { saved: true })), ["b 20", "a 10"]);
});
test("asked about before its video goes: a great one, not saved, not let go", () => {
  const go = game("a", 1, mom(80, { saved: true }), mom(60), mom(50), mom(20)), l = (let_ = []) => BestMoments.leaving([go], let_)?.m.score;
  assert.equal(l(), 60); assert.equal(l(["a:60"]), 50); assert.equal(l(["a:60", "a:50"]), undefined); assert.equal(BestMoments.leaving([]), null);
});
// Without them the list showed the same loading screen on every line while a
// game was on, and six videos were opened otherwise.
test("a highlight's picture comes from the sheet of small ones, if it has that moment", () => {
  global.Reel = { near: (l, t) => Math.max(0, l.findLastIndex((x) => x <= t)) }; global.fileSrc = (x) => x;
  global.document = { createElement: () => ({ style: {} }) };
  const times = Array.from({ length: 100 }, (_, i) => i * 2000), p = { times, cols: 40, w: 160, h: 90, sheet: "s.jpg" }, put = [];
  assert.equal(BestMoments.tile({ append: (e) => put.push(e) }, { start_ms: 80e3, at_ms: 103e3 }, p), true);
  // Number 51: the second row of three, eleven to the right.
  assert.match(put[0].style.cssText, /url\("s\.jpg"\) 28\.2\d*% 50% \/ 4000% 300%/);
  for (const none of [null, undefined, { ...p, times: [] }]) assert.equal(BestMoments.tile({}, { start_ms: 0, at_ms: 10e3 }, none), false);
  // A flash there (seen on 2026-12-23: an all white picture): the closest other one of the moment.
  BestMoments.tile({ append: (e) => put.push(e) }, { start_ms: 80e3, end_ms: 110e3, at_ms: 103e3 }, { ...p, plain: [51, 52] });
  assert.match(put[1].style.cssText, /url\("s\.jpg"\) 25\.6\d*% 50%/); // number 50
  // The sharp one laid over it is of that same time (2026-12-25: it was still white).
  const m = { start_ms: 80e3, end_ms: 110e3, at_ms: 103e3 }, film = [{ exists: true, path: "a", start_ms: 60e3, end_ms: 180e3 }];
  assert.equal(BestMoments.piece(m, film, BestMoments.clear(m, { ...p, plain: [51, 52] })).at, 40); assert.equal(BestMoments.piece(m, film, BestMoments.clear(m, p)).at, 42); assert.equal(BestMoments.piece(m, film, BestMoments.clear(m, null)).at, 42);
  assert.equal(BestMoments.tile({}, { start_ms: 280e3, at_ms: 300e3 }, p), false); // not of that part of the game
});
// Pictures of an ultrawide game were pressed into a 16:9 box (2026-12-25).
test("a small picture keeps the shape of the recording", () => {
  const css = ["pages", "look2"].map((f) => readFileSync(new URL(`../ui/${f}.css`, import.meta.url), "utf8")).join("\n"), put = [];
  for (const h of [90, 67, 45, 100]) BestMoments.tile({ append: (e) => put.push(e) }, { start_ms: 0, at_ms: 1e3 }, { times: [0, 2000], cols: 40, w: 160, h, sheet: "s.jpg" });
  assert.deepEqual(put.map((e) => +/--sa: ([\d.]+)/.exec(e.style.cssText)[1]), [160 / 90, 160 / 67, 160 / 45, 1.6]);
  assert.match(css, /\.hm-pick i\) > u \{[^}]*width: max\(100cqw, 100cqh \* var\(--sa\)\); aspect-ratio: var\(--sa\)/);
});
test("highlights from bot matches: in unless switched off, then only what is saved and the game's own page have them", () => {
  const bot = { ...game("bot", 23, mom(90), mom(60, { saved: true })), bots: true }, real = game("real", 22, mom(50)), all = [bot, real];
  try {
    for (const settings of [undefined, {}, { bot_highlights: true }]) { globalThis.state = { settings }; assert.deepEqual(latest(...all), ["bot 90", "bot 60", "real 50"]); assert.equal(BestMoments.mine(all), all); assert.equal(BestMoments.off(all), false); }
    globalThis.state = { settings: { bot_highlights: false } };
    assert.deepEqual(latest(...all), ["real 50"]); assert.deepEqual(BestMoments.mine(all), [real]); assert.equal(BestMoments.leaving([bot]), null); assert.equal(BestMoments.leaving(all).s, real);
    assert.deepEqual(ids(BestMoments.find(all, { saved: true })), ["bot 60"], "a saved one stays saved"); assert.deepEqual(ids(BestMoments.find([bot])), ["bot 90", "bot 60"], "beside the one that plays: its own game's");
    assert.equal(BestMoments.off(all), true); assert.equal(BestMoments.off([real]), false); assert.equal(BestMoments.off([game("b", 1)].map((s) => ({ ...s, bots: true }))), false, "nothing is left out");
  } finally { delete globalThis.state; }
});

test("pictures of a page that is gone are no longer waited for", () => {
  const eyes = [], had = globalThis.IntersectionObserver;
  globalThis.IntersectionObserver = class { constructor() { this.on = true; eyes.push(this); } observe() {} unobserve() {} disconnect() { this.on = false; } };
  try {
    const page = (n) => Array.from({ length: n }, () => ({ isConnected: true })), ask = (l) => BestMoments.pictures(l.map((h) => [h, {}]), { addEventListener() {} });
    const one = page(3), two = page(2); ask(one); ask(two); assert.deepEqual(eyes.map((e) => e.on), [true, true]); // both are on the page
    one[0].isConnected = one[1].isConnected = false; ask(page(1)); assert.equal(eyes[0].on, true); // one of its pictures is still there
    one[2].isConnected = false; ask(page(1)); assert.deepEqual(eyes.map((e) => e.on), [false, true, true, true]);
  } finally { globalThis.IntersectionObserver = had; }
});
// Discord shows the first picture of a file, and with the intro that was a black one.
test("the thumbnail is the picture of the highlight in the piece, never one from outside it", () => {
  const m = (at, over = {}) => ({ watch: true, start_ms: at - 8e3, at_ms: at, end_ms: at + 6e3, ...over }), cover = (moments, from, to, pictures = null) => BestMoments.cover({ moments, pictures }, from, to);
  assert.equal(cover([m(50e3), m(100e3)], 92e3, 106e3), 99e3); // a second before its moment
  assert.equal(cover([m(50e3)], 92e3, 106e3), 92e3); // none in it: where it starts
  assert.equal(cover([m(100e3, { watch: false })], 92e3, 106e3), 92e3);
  assert.equal(cover(undefined, 92000.4, 106e3), 92e3);
  // Cut so that its picture is before the piece: again where it starts.
  assert.equal(cover([m(100e3)], 99500, 106e3), 99500);
  // A flash there: the closest picture that shows something.
  assert.equal(cover([m(100e3)], 92e3, 106e3, { times: [97e3, 98e3, 99e3, 1e5, 101e3], plain: [2] }), 1e5);
});
