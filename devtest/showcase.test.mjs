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
const { Sound } = need("../ui/sound.js"); globalThis.Sound = Sound;
const read = (f) => readFileSync(new URL("../ui/" + f, import.meta.url), "utf8").replace(/\r\n/g, "\n"), app = read("app.js");

// Seoul, 22 December, "Last one alive": it runs over two pieces of the
// recording, as 28 of the 96 real ones do.
const m = { start_ms: 1000, at_ms: 14000, end_ms: 28000, watch: true, great: true, star: true }, two = [{ exists: true, start_ms: -100000, end_ms: 13553 }, { exists: true, start_ms: 13588, end_ms: 133000 }];
test("one that runs over two pieces of the recording can be watched", () => {
  assert.ok(Picks.there(m, two)); assert.ok(!Picks.there({ ...m, watch: false }, two)); assert.ok(!Picks.there(m, [])); assert.ok(!Picks.there(m, two.map((c) => ({ ...c, exists: false }))));
  // ... because it plays in the replay's own player, which goes on to the next piece.
  assert.match(read("player.js"), /new Footage\(vid, cur\.v\.chunks/); assert.match(read("picks.js"), /footage\.seek\(m\.start_ms, true\)/);
});
test("the voices are as loud as each other on both pages", () => {
  const draw = /^function drawReport\([\s\S]*?^\}/m.exec(app)[0], page = read("player.js");
  assert.ok(draw.indexOf("Sound.even(view.gains)") > 0 && draw.indexOf("Sound.even(view.gains)") < draw.indexOf("drawReplay("));
  assert.ok(page.indexOf("Sound.even(v.gains)") > 0 && page.indexOf("Sound.even(v.gains)") < page.indexOf("await play(0, true)"));
  assert.match(/^async function evenVoices[\s\S]*?^\}/m.exec(app)[0], /footage\?\.applySound\(\)/); assert.match(page, /evenVoices\(v, /);
});
test("one click saves the highlight, a minute at most for Discord", () => {
  assert.deepEqual(Picks.cut(m), { in: 1000, out: 28000 });
  assert.deepEqual(Picks.cut({ start_ms: 0, end_ms: 90000 }), { in: 0, out: 60000 });
  ticked = "0"; assert.deepEqual(Picks.cut({ start_ms: 0, end_ms: 90000 }), { in: 0, out: 90000 });
});
test("a Highlight of the match only when it is one of the rare ones, and not one you gave a thumbs down", () => {
  const great = { ...m, star: false }; // most games have nothing better
  assert.equal(Picks.best([m]), m); assert.equal(Picks.best([great]), null); assert.equal(Picks.best([]), null); assert.equal(Picks.best(undefined), null);
  assert.equal(Picks.best([{ ...m, vote: -1 }, m]), m); assert.equal(Picks.best([{ ...m, vote: -1 }, great]), null);
  assert.equal(Picks.best([great, m]), m, "a rare one below a great one still is one");
});
test("the best one first, the others as they happened; of the round that is picked", () => {
  const [a, b, c] = [[30, 2], [20, 1], [10, 0]].map(([at_ms, round], i) => ({ at_ms, round, star: !i }));
  assert.deepEqual(Picks.order([a, b, c]), [a, c, b]); assert.deepEqual(Picks.order([a, b, c], 1), [b]); assert.deepEqual(Picks.order(undefined), []);
  const flat = { ...a, star: false }; assert.deepEqual(Picks.order([flat, b, c]), [c, b, flat]);
});
test("a picked one plays to its end and stops there; elsewhere in the game it's just the game", () => {
  const r = { pick: { from: 10000, to: 30000, on: true } };
  assert.equal(Picks.at(r, 29000), false); assert.equal(Picks.at(r, 31000, true), false, "still looking for the place"); assert.equal(Picks.at(r, 30010), true);
  assert.equal(Picks.at(r, 30500), false, "Play goes on with the game");
  r.pick.on = true; assert.equal(Picks.at(r, 90000), false); assert.equal(r.pick.on, false); assert.equal(Picks.at({}, 5), false);
});
test("a highlight has only the game's sound until its Comms is ticked, and the game after it has its own again", () => {
  const r = { view: { session: { id: "g" } }, pick: { at: 5, from: 10000, to: 30000, on: true, hear: true } }, voices = () => Sound.level("other");
  Picks.hear(r); assert.equal(voices(), 0); assert.equal(Sound.level("game"), 1);
  assert.equal(Picks.at(r, 30010), true); assert.equal(voices(), 0, "stopped at its end: a clip of it still sounds like it");
  Picks.at(r, 30600); assert.equal(voices(), 1, "the game went on");
  r.pick.hear = true; Picks.byHand(r, true); assert.equal(Picks.how("g", 5), "all"); Picks.hear(r); assert.equal(voices(), 1); assert.equal(Picks.how("g", 6), "game", "the next one starts without");
  Object.assign(r.pick, { on: true, hear: true }); Picks.byHand(r, false); Picks.hear(r); assert.equal(voices(), 0);
  Picks.at(r, 90000); assert.equal(voices(), 1, "moved elsewhere in the game");
  Object.assign(r.pick, { on: false, hear: true }); r.clip = { as: Picks.now(r) }; Picks.hear(r); Picks.at(r, 90000); assert.equal(voices(), 0, "the clip tool is open on it"); Sound.as(null);
  // No tick where it was all recorded as one sound.
  const c = { ...two[0], tracks: [["game", "x"], ["other", "y"]] };
  assert.ok(Picks.apart(m, [c])); assert.ok(!Picks.apart(m, two)); assert.ok(!Picks.apart(m, [{ ...c, tracks: [["game", "x"]] }])); assert.ok(!Picks.apart(m, [{ ...c, end_ms: 0 }]));
});
test("nothing to show: it says why", () => {
  assert.match(Picks.none({ live: true }), /game is over/); assert.match(Picks.none({ reading: true }), /is read/); assert.equal(Picks.none({}), "No highlights in this game."); assert.equal(Picks.none({ moments: [m] }), "No highlights in this round.");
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
// 26 December: a clean-up took its row's switches away, and picking one there did nothing.
const page = () => { const el = () => ({ dataset: {}, style: {}, classList: { toggle() {} }, setAttribute() {} }); Object.assign(globalThis, { $$: () => [], esc: String, mapVars: () => "", mapLook: () => "", Game: { where: () => "Round 1" }, WHOLE: "Everything you hear" }); return { el, draw(chunks, saved) { const host = { innerHTML: "" }, mine = { ...m, title: "Last one alive", saved }; Picks.draw(host, { view: { session: { id: "g" }, moments: [mine], chunks }, matchIdx: -1, pick: { at: m.at_ms, on: true } }); return host.innerHTML; } }; };
test("the one picked beside a replay has its sound, its thumbs and Save", () => {
  const { draw } = page(), split = two.map((c) => ({ ...c, tracks: [["game", "x"], ["other", "y"]] }));
  let html = draw(split, true); assert.match(html, /data-comms >Comms</); assert.match(html, /data-keep-it checked>Save/); assert.match(html, /data-vote="1"/);
  assert.doesNotMatch(draw(two), /data-comms/, "recorded as one sound by choice: nothing to pick");
  html = draw(two.map((c) => ({ ...c, tracks: [], whole_sound: true }))); assert.match(html, /Off, there is no sound"><input type="checkbox" data-comms >Everything you hear</);
});
test("a clip gets everything that was heard only where that was picked for it", async () => {
  page(); ticked = null; const sent = [], went = { discord: 0 }; globalThis.invoke = async (name, args) => { sent.push([name, args]); }; globalThis.state = { report: {} }; globalThis.toast = () => {}; globalThis.Clipper = { on: () => false, making: () => "", settle() {} };
  const boxes = { comms: {}, save: { dataset: { save: "g", from: 1000, to: 28000, at: 14000 }, closest: () => null, nextElementSibling: { dataset: {} } } }, root = {};
  const was = globalThis.$; globalThis.$ = (q) => (q === "[data-save]" ? boxes.save : q === "[data-comms]" ? boxes.comms : null);
  try {
    Picks.wire(root); Picks.wireMarks(root, "g", m, () => went.discord++, { session: {}, chunks: [] });
    await boxes.save.onclick(); state.clipping = null; boxes.comms.checked = true; boxes.comms.onchange(); await boxes.save.onclick(); state.clipping = null; boxes.comms.checked = false; boxes.comms.onchange(); await boxes.save.onclick();
  } finally { globalThis.$ = was; }
  assert.deepEqual(sent.map(([n, a]) => [n, a.everything]), [["make_clip", false], ["make_clip", true], ["make_clip", false]]); assert.equal(went.discord, 2);
});
test("in the player such a recording is silent for a highlight or a clip, and plays as ever in its game", () => {
  const body = /^  applySound\(\) \{([\s\S]*?)^  \}/m.exec(app)[1], apply = new Function(body), f = (whole_sound, tracks = []) => { const v = {}; apply.call({ v, cur: 0, chunks: [{ whole_sound }], audio: {}, tracks: () => tracks }); return !v.muted; };
  try {
    assert.ok(f(true), "its game"); Sound.as("game"); assert.ok(!f(true)); assert.ok(f(false), "mixed by choice"); Sound.as("all"); assert.ok(f(true)); Sound.as("none"); assert.ok(!f(true));
  } finally { Sound.as(null); }
});
