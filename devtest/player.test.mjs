// The highlight player (ui/player.js): node --test devtest/player.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
Object.assign(globalThis, { esc: String, $: () => null, $$: () => [], localStorage: { getItem: () => null, setItem() {} }, document: { activeElement: null }, state: { sessions: [], mapArt: {} }, Over: { open() {}, closed() {} } });
const need = createRequire(import.meta.url), { Player } = need("../ui/player.js"), { Showcase } = need("../ui/showcase.js");
globalThis.BestMoments = need("../ui/moments.js").BestMoments;
const read = (f) => readFileSync(new URL("../ui/" + f, import.meta.url), "utf8").replace(/\r\n/g, "\n");
const at = (id, at_ms = 1) => ({ s: { id }, m: { at_ms } }), names = (l) => l.map((x) => `${x.s.id}${x.m.at_ms}`);

test("previous, next and what is up next go by the list it was opened from, in its order", () => {
  const list = [at("c"), at("a", 7), at("a", 3), at("b")], l = Player.around(list, at("a", 3)); // read again meanwhile: another object, the same highlight
  assert.deepEqual([l.prev, l.next].map((x) => names([x])[0]), ["a7", "b1"]); assert.deepEqual(names(l.coming), ["b1"]);
  assert.equal(Player.around(list, list[0]).prev, undefined); assert.equal(Player.around(list, list[3]).next, undefined); assert.deepEqual(Player.around(list, list[3]).coming, []);
  const many = Array.from({ length: 40 }, (_, i) => at("g", i)); assert.deepEqual(names(Player.around(many, many[20]).coming), names(many.slice(21, 33)));
});
test("one that isn't in the list has nothing before or after it", () => {
  assert.deepEqual(Player.around([at("a"), at("b")], at("z")), { prev: undefined, next: undefined, coming: [] });
});
test("the page gives it the list as it stands there, with its filters; one from elsewhere stands alone", () => {
  const src = /  function view\(x\) \{[^\n]*/.exec(read("showcase.js"))[0], opened = [], shown = [at("a"), at("b")];
  const view = new Function("found", "BestMoments", "Player", "draw", src + "; return view;")(() => shown, BestMoments, { open: (...a) => opened.push(a) }, "draw");
  view(at("b")); view(at("z")); assert.deepEqual(opened.map(([x, l, d]) => [names([x])[0], names(l), d]), [["b1", ["a1", "b1"], "draw"], ["z1", ["z1"], "draw"]]);
  assert.match(read("showcase.js"), /const l = found\(\), saved = /, "the same list the page draws"); assert.ok(Showcase.tile);
});

// A highlight of 20 s, 100 s into its game, with 8 s of intro and 6 s of celebration.
const m = { start_ms: 100e3, at_ms: 110e3, end_ms: 120e3 }, made = (all, play) => ({ all, play });
test("with an intro and an outro: every time of the film is one of the game, and back", () => {
  const s = Player.scale(m, made(34, 8), { before: [0, 8e3], after: [300e3, 306e3], out: 120e3 });
  assert.deepEqual([s.from, s.end], [8, 28]); assert.deepEqual([0, 7.9, 8, 18, 28, 33].map(s.game), [100e3, 100e3, 100e3, 110e3, 120e3, 120e3]);
  assert.deepEqual([90e3, 100e3, 110e3, 120e3, 200e3].map(s.film), [8, 8, 18, 28, 28]);
});
test("a team's intro alone, or a celebration that begins before the highlight is over", () => {
  const intro = Player.scale(m, made(28, 8), { before: [0, 8e3], after: null, out: 120e3 }); assert.deepEqual([intro.from, intro.end, intro.film(115e3)], [8, 28, 23]);
  const early = Player.scale(m, made(30, 8), { before: [0, 8e3], after: [114e3, 122e3], out: 120e3 }); assert.deepEqual([early.end, early.game(22)], [22, 114e3]);
});
test("closed or left while the next one is still coming, nothing opens any more", async () => {
  let give; const page = { isConnected: true, append: () => assert.fail("it opened") }; Object.assign(globalThis, { $: (q) => (q === "#hl, #home" ? page : null), invoke: async () => {}, Banner: { hold() {} } });
  const was = BestMoments.view; BestMoments.view = () => new Promise((r) => (give = r)); const open = Player.open(at("a"), [at("a")], () => {});
  await new Promise((r) => setImmediate(r)); Player.leave(); give({ chunks: [], moments: [], session: {} }); await open; BestMoments.view = was;
});
test("leaving the page lets go of it before the next page is made", () => {
  assert.match(read("app.js"), /"hashchange", \(\) => \{ Player\.leave\(\);[^\n]*route\(\);/); assert.match(read("showcase.js"), /function stop\(\) \{ shut\(\); Player\.leave\(\); \}/);
  assert.match(read("index.html"), /showcase\.js"><\/script>\n  <script src="player\.js">/);
});
test("the rest of its game comes next, then what the page showed, each once", () => {
  const s = { id: "g", started_ms: 1, moments: [9, 2, 5].map((t) => ({ at_ms: t, watch: true, score: 1 })) }, of = (t) => ({ s, m: s.moments.find((m) => m.at_ms === t) }), other = at("b");
  const ids = (l) => l.map((x) => `${x.s.id}${x.m.at_ms}`), b = `b${other.m.at_ms}`;
  assert.deepEqual(ids(Player.following(of(5))), ["g5", "g2", "g9"], "on its own");
  assert.deepEqual(ids(Player.following(of(5), [of(9), other, of(5), of(2)])), ["g5", "g2", "g9", b], "from Highlights");
  assert.deepEqual(ids(Player.following(of(5), [], [other, of(5)])), [b, "g5", "g2", "g9"], "Home's own first, in their order, then the rest of the game, each once");
});
