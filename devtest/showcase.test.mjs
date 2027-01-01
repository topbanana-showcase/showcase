// A game's highlights beside its replay (ui/picks.js) and the page with the
// best of all games (ui/showcase.js): node --test devtest/showcase.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
globalThis.document = { addEventListener() {}, querySelector: () => null, querySelectorAll: () => [] };
globalThis.$ = () => null;
let ticked = "1"; globalThis.localStorage = { getItem: () => ticked };
const need = createRequire(import.meta.url), { Showcase } = need("../ui/showcase.js"), { Picks } = need("../ui/picks.js");
const { Sound } = need("../ui/sound.js"); globalThis.Sound = Sound; globalThis.BestMoments ??= { together: () => false };
const read = (f) => readFileSync(new URL("../ui/" + f, import.meta.url), "utf8").replace(/\r\n/g, "\n"), app = read("app.js");

// Seoul, 22 December, "Last one alive": it runs over two pieces of the
// recording, as 28 of the 96 real ones do.
const m = { start_ms: 1000, at_ms: 14000, end_ms: 28000, watch: true, great: true, star: true }, two = [{ exists: true, start_ms: -100000, end_ms: 13553 }, { exists: true, start_ms: 13588, end_ms: 133000 }];
test("one that runs over two pieces of the recording can be watched", () => {
  assert.ok(Picks.there(m, two)); assert.ok(!Picks.there({ ...m, watch: false }, two)); assert.ok(!Picks.there(m, [])); assert.ok(!Picks.there(m, two.map((c) => ({ ...c, exists: false }))));
  // ... because it plays in the replay's own player, which goes on to the next piece.
  assert.match(read("one.js"), /footage\.seek\(typeof at === "number" \? at : m\.start_ms, go\)/);
});
test("the voices are as loud as each other", () => {
  const draw = /^function drawReport\([\s\S]*?^\}/m.exec(app)[0];
  assert.ok(draw.indexOf("Sound.even(view.gains)") > 0 && draw.indexOf("Sound.even(view.gains)") < draw.indexOf("drawReplay("));
  assert.match(/^async function evenVoices[\s\S]*?^\}/m.exec(app)[0], /footage\?\.applySound\(\)/); assert.match(draw, /evenVoices\(view/);
});
test("one click saves the highlight, a minute at most for Discord", () => {
  assert.deepEqual(Picks.cut(m), { in: 1000, out: 28000 });
  assert.deepEqual(Picks.cut({ start_ms: 0, end_ms: 90000 }), { in: 0, out: 60000 });
  assert.deepEqual(Picks.cut({ start_ms: 0, end_ms: 90000 }, false), { in: 0, out: 90000 }, "all of it as a file");
});
test("a Highlight of the match only when it is one of the rare ones, and not one you gave a thumbs down", () => {
  const great = { ...m, star: false }; // most games have nothing better
  assert.equal(Picks.best([m]), m); assert.equal(Picks.best([great]), null); assert.equal(Picks.best([]), null); assert.equal(Picks.best(undefined), null);
  assert.equal(Picks.best([{ ...m, vote: -1 }, m]), m); assert.equal(Picks.best([{ ...m, vote: -1 }, great]), null);
  assert.equal(Picks.best([great, m]), m, "a rare one below a great one still is one");
});
test("a highlight has only the game's sound until you pick more, and its game has its own", () => {
  const r = { view: { session: { id: "g" } }, pick: { at: 5, hear: true } }, voices = () => Sound.level("other");
  Picks.hear(r); assert.equal(voices(), 0); assert.equal(Sound.level("game"), 1);
  r.pick = null; Picks.hear(r); assert.equal(voices(), 1, "out in the whole game"); r.pick = { at: 5, hear: true };
  Picks.byHand(r, true); assert.equal(Picks.how("g", 5), "all"); Picks.hear(r); assert.equal(voices(), 1); assert.equal(Picks.how("g", 6), "game", "the next one starts without");
  Picks.byHand(r, false); Picks.hear(r); assert.equal(voices(), 0);
  // Picked under the video: for this one only. The game has what it had.
  Sound.onHand = (yes) => Picks.byHand(r, yes); const kept = () => { Sound.as(null); return ["game", "other", "mic"].map((k) => Sound.level(k)); }, had = kept(); Picks.hear(r);
  for (const [p, l] of [["comms", [0, 1, 1]], ["all", [1, 1, 1]], ["game", [1, 0, 0]]]) { Sound.pick(p, true); assert.equal(Picks.how("g", 5), p); Picks.hear(r); assert.deepEqual(["game", "other", "mic"].map((k) => Sound.level(k)), l, p); assert.deepEqual(kept(), had); Picks.hear(r); }
  Sound.onHand = null;
  r.clip = { as: Picks.now(r) }; r.pick = null; Picks.hear(r); assert.equal(voices(), 0, "the clip tool is open on it"); Sound.as(null);
  // No tick where it was all recorded as one sound.
  const c = { ...two[0], tracks: [["game", "x"], ["other", "y"]] };
  assert.ok(Picks.apart(m, [c])); assert.ok(!Picks.apart(m, two)); assert.ok(!Picks.apart(m, [{ ...c, tracks: [["game", "x"]] }])); assert.ok(!Picks.apart(m, [{ ...c, end_ms: 0 }]));
});
test("nothing to show: it says why", () => {
  assert.match(Picks.none({ live: true }), /game is over/); assert.match(Picks.none({ reading: true }), /stats are ready/); assert.equal(Picks.none({}), "", "never that a game has none"); 
});
test("the picked one on the home page plays when it's clicked again", () => {
  const home = read("home.js"); assert.match(home, /watch\(x\)/); assert.match(home, /state\.openMoment = /);
});
test("your own name goes to the app, everywhere at once, and none gives back the app's", async () => {
  const sent = [], a = { at_ms: 5, title: "Yoink" }, b = { at_ms: 5, title: "Yoink" }; let again = 0, fails = false;
  Object.assign(globalThis, { state: { sessions: [{ id: "g", moments: [b] }] }, invoke: async (c, o) => { if (fails) throw "no"; sent.push([c, o]); }, loadGames: async () => { again++; }, toast() {}, esc: String });
  assert.equal(await Picks.rename("g", a, "Mine"), true); assert.deepEqual([a.title, b.title, sent[0]], ["Mine", "Mine", ["name_moment", { id: "g", atMs: 5, name: "Mine" }]]);
  await Picks.rename("g", a, ""); assert.equal(again, 1);
  fails = true; assert.equal(await Picks.rename("g", a, "Other"), false); assert.equal(a.title, "Mine");
});
// Every filter button finds what the app says of a moment (Facts::sorts), and
// what is picked stays picked, on the other tab and when you come back.
test("the Highlights page's filters are the app's own kinds, and the order stays with them", () => {
  const page = read("showcase.js"), kinds = [.../const SORTS = (\[.*\]);/.exec(page)[1].matchAll(/\["(\w+)",/g)].map((x) => x[1]);
  const rust = readFileSync(new URL("../app/src/momentnames.rs", import.meta.url), "utf8"), said = [.../pub fn sorts[\s\S]*?\.into_iter/.exec(rust)[0].matchAll(/\("(\w+)",/g)].map((x) => x[1]);
  assert.deepEqual(kinds, said);
  assert.match(page, /const F = \{[^}]*ranked: false, order: "best"/); assert.match(page, /ranked: F\.ranked, order: F\.order/);
  assert.deepEqual([...page.matchAll(/F\.order = /g)].length, 0, "only the menu changes it");
});
test("what a highlight's sound can be: each voice that was recorded on its own, or all of it where it was recorded as one", () => {
  globalThis.TRACKS = [["game"], ["other"], ["mic"]]; const as = (o) => Picks.sounds(m, two.map((c) => ({ ...c, ...o })));
  assert.deepEqual(as({ tracks: [["game", "x"], ["other", "y"]] }), { have: ["game", "other"], one: false }); assert.equal(as({}), null, "recorded as one sound by choice: nothing to pick"); assert.deepEqual(as({ tracks: [], whole_sound: true }), { have: [], one: true });
  assert.match(app, /x = m && Picks\.sounds\(m, view\.chunks\)/); assert.doesNotMatch(read("one.js") + read("picks.js"), /data-comms/, "one control for it: the button under the video");
});
test("a clip gets everything that was heard only where that was picked for it", async () => {
  Object.assign(globalThis, { $$: () => [], esc: String }); ticked = null; const sent = []; globalThis.invoke = async (name, args) => { sent.push([name, args]); }; globalThis.state = { report: {} }; globalThis.toast = () => {}; globalThis.Clipper = { on: () => false, making: () => "", settle() {} };
  const boxes = { save: { dataset: { save: "g", from: 1000, to: 28000, at: 14000 }, closest: () => null, nextElementSibling: { dataset: {} } } }, root = {};
  const was = globalThis.$; globalThis.$ = (q) => (q === "[data-save]" ? boxes.save : null);
  try {
    Picks.wire(root); for (const p of ["game", "all", "comms", "none"]) { Sound.as(p); await boxes.save.onclick(); state.clipping = null; } Sound.as(null);
  } finally { globalThis.$ = was; }
  assert.deepEqual(sent.map(([n, a]) => [n, a.everything]), [["make_clip", false], ["make_clip", true], ["make_clip", false], ["make_clip", false]]); assert.deepEqual(sent.map(([, a]) => a.levels && [a.levels.game, a.levels.other]), [[1, 0], null, [0, 1], [0, 0]], "as you hear it");
});
test("in the player such a recording is silent for a highlight or a clip, and plays as ever in its game", () => {
  const body = /^  applySound\(\) \{([\s\S]*?)^  \}/m.exec(app)[1], apply = new Function(body), f = (whole_sound, tracks = []) => { const v = {}; apply.call({ v, cur: 0, chunks: [{ whole_sound }], audio: {}, tracks: () => tracks }); return !v.muted; };
  try {
    assert.ok(f(true), "its game"); Sound.as("game"); assert.ok(!f(true)); assert.ok(f(false), "mixed by choice"); Sound.as("all"); assert.ok(f(true)); Sound.as("none"); assert.ok(!f(true));
  } finally { Sound.as(null); }
});
