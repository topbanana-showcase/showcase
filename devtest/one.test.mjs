// A highlight on the page of its game (ui/one.js): how it lies in the film with your team's
// intro and the celebration, and what the page needs for it. What stands beside it, Next and
// the way back are in together.test.mjs. node --test devtest/one.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
Object.assign(globalThis, { esc: String, $: () => null, $$: () => [], localStorage: { getItem: () => null, setItem() {} }, state: { sessions: [], mapArt: {} } });
const need = createRequire(import.meta.url); globalThis.BestMoments = need("../ui/moments.js").BestMoments;
const { One } = need("../ui/one.js"), { Showcase } = need("../ui/showcase.js");
const read = (f) => readFileSync(new URL("../ui/" + f, import.meta.url), "utf8").replace(/\r\n/g, "\n");
const at = (id, at_ms = 1) => ({ s: { id }, m: { at_ms } }), names = (l) => l.map((x) => `${x.s.id}${x.m.at_ms}`);

test("the page gives it the list as it stands there, with its filters; one from elsewhere stands alone", () => {
  const src = /  function view\(x\) \{[^\n]*/.exec(read("showcase.js"))[0], opened = [], shown = [at("a"), at("b")];
  const view = new Function("found", "BestMoments", "One", src + "; return view;")(() => shown, BestMoments, { open: (...a) => opened.push(a) });
  view(at("b")); view(at("z")); assert.deepEqual(opened.map(([x, l]) => [names([x])[0], names(l)]), [["b1", ["a1", "b1"]], ["z1", ["z1"]]]);
  assert.match(read("showcase.js"), /const l = found\(\), days = [^\n]*saved = /, "the same list the page draws"); assert.ok(Showcase.tile);
});

// A highlight of 20 s, 100 s into its game, with 8 s of intro and 6 s of celebration.
const m = { start_ms: 100e3, at_ms: 110e3, end_ms: 120e3 }, made = (all, play) => ({ all, play });
test("with an intro and an outro: every time of the film is one of the game, and back", () => {
  const s = One.scale(m, made(34, 8), { before: [0, 8e3], after: [300e3, 306e3], out: 120e3 });
  assert.deepEqual([s.from, s.end], [8, 28]); assert.deepEqual([0, 7.9, 8, 18, 28, 33].map(s.game), [100e3, 100e3, 100e3, 110e3, 120e3, 120e3]);
  assert.deepEqual([90e3, 100e3, 110e3, 120e3, 200e3].map(s.film), [8, 8, 18, 28, 28]);
});
test("a team's intro alone, or a celebration that begins before the highlight is over", () => {
  const intro = One.scale(m, made(28, 8), { before: [0, 8e3], after: null, out: 120e3 }); assert.deepEqual([intro.from, intro.end, intro.film(115e3)], [8, 28, 23]);
  const early = One.scale(m, made(30, 8), { before: [0, 8e3], after: [114e3, 122e3], out: 120e3 }); assert.deepEqual([early.end, early.game(22)], [22, 114e3]);
});
test("its file and its look are part of the app, after what they build on", () => {
  const html = read("index.html"), of = (f) => html.indexOf(`"${f}"`); assert.ok(of("one.css") > of("with.css") && of("one.css") < of("narrow.css")); for (const f of ["moments.js", "picks.js", "clip.js", "showcase.js"]) assert.ok(of(f) > 0 && of(f) < of("one.js"), f);
  assert.match(read("app.js"), /"hashchange", \(\) => \{ [^\n]*route\(\);/);
});
