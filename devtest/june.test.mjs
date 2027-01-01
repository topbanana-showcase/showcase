// What someone who saw the player for the first time stumbled over, 29 December:
// node --test devtest/june.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
const need = createRequire(import.meta.url), read = (f) => readFileSync(new URL("../ui/" + f, import.meta.url), "utf8").replace(/\r\n/g, "\n");
Object.assign(globalThis, { $: () => null, $$: () => [], esc: String, WHOLE: "Everything you hear", CSS: { escape: String }, localStorage: { getItem: () => null }, document: { addEventListener() {}, querySelector: () => null }, Showcase: { dot() {} }, paintGoing() {}, invoke() {} });
const { BestMoments } = need("../ui/moments.js"); globalThis.BestMoments = BestMoments; const { Picks } = need("../ui/picks.js");

// Taken off the saved ones: the app may delete its video on that word, so it isn't told before Undo is gone.
function saved() {
  const m = { at_ms: 5, saved: true, vote: 1 }, x = { m, s: { id: "g" } }, told = [], said = [], b = {}; let answer, drawn = 0;
  Object.assign(globalThis, { state: { sessions: [{ id: "g", moments: [{ ...m }] }] }, invoke: async (c, a) => { told.push([c, a.saved, a.vote]); }, toast: (t) => said.push(t), undone: (what) => { said.push(what); answer?.(false); return new Promise((r) => (answer = r)); } });
  Picks.wireSave(b, x, () => drawn++);
  return { m, told, said, press: () => b.onclick({ stopPropagation() {} }), end: async (yes) => { answer(yes); await new Promise((r) => setImmediate(r)); }, now: () => [m.saved, state.sessions[0].moments[0].saved], drawn: () => drawn };
}
test("no longer saved: at once on the page, for the app only when Undo is gone", async () => {
  const s = saved(); await s.press(); assert.deepEqual([s.now(), s.told, s.said, s.drawn()], [[false, false], [], ["No longer saved"], 1]);
  const fresh = [{ at_ms: 5, saved: true }, { at_ms: 6, saved: true }]; BestMoments.taken("g", fresh); assert.deepEqual(fresh.map((m) => m.saved), [false, true], "a list loaded meanwhile says so too");
  await s.end(false); assert.deepEqual(s.told, [["mark_moment", false, 1]]); BestMoments.taken("g", fresh); assert.equal(BestMoments.letGo.size, 0);
});
test("Undo: the app never heard of it, so its video can't be gone", async () => {
  const s = saved(); await s.press(); await s.end(true); assert.deepEqual([s.now(), s.told.filter((t) => !t[1]), s.drawn()], [[true, true], [], 2]);
});
test("saved again, a thumb, or taken off twice before Undo is gone: nothing is told too early", async () => {
  let s = saved(); await s.press(); await s.press(); await s.end(false); assert.deepEqual([s.now(), s.told.filter((t) => !t[1])], [[true, true], []]);
  s = saved(); await s.press(); await s.press(); await s.press(); await new Promise((r) => setImmediate(r)); assert.deepEqual(s.told.filter((t) => !t[1]), []); await s.end(false); assert.equal(s.told.filter((t) => !t[1]).length, 1);
  assert.match(read("picks.js"), /saved: now\.saved \|\| BestMoments\.letGo\.has\(k\)/, "a thumb meanwhile keeps it");
});
test("a thumb says what it did, and never takes the place of an Undo", async () => {
  const s = saved(), tell = async (m, vote) => { s.said.length = 0; const root = {}, was = [$$, $]; globalThis.$$ = (q) => (q === "[data-vote]" ? [Object.assign(root, { dataset: { vote } })] : []); Picks.wireMarks({}, "g", m); globalThis.$$ = was[0]; await root.onclick(); return s.said; };
  const m = { at_ms: 9, saved: false, vote: 0 };
  assert.deepEqual(await tell(m, "1"), ["Marked as a good one."]); assert.deepEqual(await tell(m, "1"), ["Rating removed."]);
  assert.deepEqual(await tell(m, "-1"), ["Got it. From now on you'll only see this one in its own game."]);
  assert.deepEqual(await tell({ at_ms: 10, saved: true, vote: 0 }, "-1"), ["Marked as not a good one."], "a saved one stays where it is");
  const none = globalThis.$; globalThis.$ = (q) => (/#undo/.test(q) ? {} : null); assert.deepEqual(await tell(m, "1"), []); globalThis.$ = none;
});
test("the app can't: it is saved again, and says why", async () => {
  const s = saved(); await s.press(); globalThis.invoke = async () => { throw "no"; }; await s.end(false); assert.deepEqual([s.now(), s.said.at(-1)], [[true, true], "no"]);
});
test("a game opened by its picture plays; opened any other way it waits", () => {
  const app = read("app.js"); assert.match(app, /const plays = state\.plays === s\.id && !view\.live; state\.plays = null;/); assert.match(app, /footage\.seek\(opensAt\(r\), plays\)/);
  for (const f of ["games.js", "home.js"]) assert.match(read(f), /state\.plays = /, f); assert.match(read("showcase.js"), /Games\.wireKept\(games, kept,/, "a saved one as in Games");
});
test("the red pieces are in the small bar beside its name", () => assert.match(read("one.js"), /^    if \(!mini\) return; .*mini\.size\(x \? x\.s\.from : 0, .*tick\(r, footage\?\.abs\(\)\);$/m, "a remark had swallowed it"));
