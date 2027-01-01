// The clipper leaves the page as it is and lies under the timeline (ui/clip.js, ui/styles.css): node --test devtest/clip-bar.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
const read = (f) => readFileSync(new URL(`../ui/${f}`, import.meta.url), "utf8").replace(/\r\n/g, "\n");
const css = (read("styles.css") + read("pages.css")).replace(/\/\*[\s\S]*?\*\//g, ""), app = read("app.js");
const rules = [...css.matchAll(/([^{};]+)\{([^{}]*)\}/g)].map(([, sel, body]) => [sel.trim(), body]);

// Seen on 2026-12-22: at 1360 x 860 the video went from 1056 to 711 pixels wide.
test("opening the clipper gives nothing on the page another size or place", () => {
  // The sound choice under the timeline gives way: the clip has its own.
  const moved = rules.filter(([sel, body]) => sel.includes(".clipping") && !sel.includes(".snd")
    && /(^|;|\s)(display|position|(min-|max-)?(width|height)|margin|padding|flex|grid|transform)[\w-]*\s*:/.test(body));
  assert.deepEqual(moved, []);
});
// As a bar along the window it was wider than the timeline: "I now have to
// search for where it's going to be".
test("it lies on the timeline, its buttons in the place of the player's", () => {
  assert.match(app, /\$\{Reel\.html\([\s\S]*?\)\}\n\s*<section class="clipper" id="clipper"[^>]*><\/section>/);
  assert.equal(app.split('id="clipper"').length, 2);
  const of = (sel) => rules.filter(([s]) => s.split(",").some((x) => x.trim() === sel)).map(([, b]) => b).join(";");
  assert.match(of(".reel"), /grid-template-columns: 86px minmax\(0, 1fr\)/);
  assert.match(read("pages.css"), /\.cl-row \{[^}]*grid-area: bar/);
});

globalThis.document = {};
const clipper = () => createRequire(import.meta.url)("../ui/clip.js").Clipper;
const box = (top, height) => ({ top, bottom: top + height });
test("opened with the picture and the tool in the window, the page stays", () => {
  assert.equal(clipper().scrollBy(box(100, 392), box(592, 120), 52, 860), 0);
  assert.equal(clipper().scrollBy(box(47, 594), box(749, 112), 52, 860), 0); // 1360 x 860, wide view
  assert.equal(clipper().scrollBy(box(47, 374), box(529, 112), 52, 640), 0); // 1000 x 640
});
test("otherwise it scrolls just enough: the whole tool, then the picture", () => {
  assert.equal(clipper().scrollBy(box(257, 392), box(760, 120), 52, 860), 20);
  assert.equal(clipper().scrollBy(box(-300, 392), box(192, 120), 52, 860), -352);
  assert.equal(clipper().scrollBy(box(-300, 594), box(394, 120), 52, 560), -46); // not both: the tool stays
});
// "It doesn't feel one-to-one with the actual timeline": the clip is picked on
// the timeline itself, which goes in close enough to drag it.
test("on the timeline you see the clip and plenty around it, also at either end of the game", () => {
  const C = clipper(), rg = { a: 0, b: 1200e3 };
  for (const [from, to] of [[0, 30e3], [585e3, 615e3], [1170e3, 1200e3], [100e3, 160e3], [50e3, 55e3]]) {
    const [s, e] = C.near({ in: from, out: to }, rg), part = (to - from) / (e - s);
    assert.ok(s >= 0 && e <= rg.b && s <= from && e >= to && part > .08 && part < .25, `${from}: ${s} to ${e}`);
    assert.ok(C.fits({ in: from, out: to }, [s, e]), "it wouldn't stay as it is after a drag");
  }
  assert.deepEqual(C.near({ in: 10e3, out: 40e3 }, { a: 0, b: 60e3 }), [0, 60e3]); // all of a short round
  // Dragged out of sight, too long or too small to take hold of: it looks again.
  for (const c of [{ in: 90e3, out: 130e3 }, { in: 5e3, out: 95e3 }, { in: 50e3, out: 52e3 }]) assert.equal(C.fits(c, [0, 100e3]), false);
});
test("Clip takes the highlight you are in, also just after it", () => {
  const l = [{ start_ms: 10e3, end_ms: 30e3 }, { start_ms: 60e3, end_ms: 80e3 }], C = clipper();
  assert.equal(C.inside(l, 20e3), l[0]); assert.equal(C.inside(l, 81e3), l[1]);
  assert.equal(C.inside(l, 45e3), undefined); assert.equal(C.inside(undefined, 45e3), undefined);
});
test("one way to trim: no strip of its own is left, also for who had it switched on; the sound note isn't one line", () => {
  for (const f of ["app.js", "clip.js", "reel.js", "look.css", "look2.css", "pages.css", "styles.css"]) assert.doesNotMatch(readFileSync(new URL("../ui/" + f, import.meta.url), "utf8"), /clipStrip|cl-strip|cl-box|rl-lens|stripped/, f);
  // The bar at the bottom ("Compressing videos") lay over the timeline at 1280x800: the video makes room for it.
  assert.match(css, /body:has\(#queue\) \{ --queued: 44px; \}/); assert.match(css, /#queue \{[^}]*height: 44px/);
  const all = rules.filter(([s]) => /^\.nl \.replay$/.test(s)).flatMap(([, b]) => b.match(/--vh:[^;]*/g) || []); assert.ok(all.length >= 2); for (const v of all) assert.match(v, /- var\(--queued, 0px\)/);
  assert.match(css, /\.nl \.cl-pop \{[^}]*white-space: normal/); // seen on 2026-12-23: cut off at the window's edge
});

// Seen on 2026-12-23: Esc to leave the sound choices threw the clip away.
test("Esc closes the open sound choices before the clip tool", () => {
  assert.match(read("clip.js"), /k === "escape"\) \{ const pop = \$\("#cl-pop"\); if \(pop && !pop\.hidden\) pop\.hidden = true; else shut\(\); return true; \}/);
});
// Friends and music are in a recording's one sound: a clip has none until you pick it.
test("the clip tool starts without sound where only everything was recorded, and says so", async () => {
  const need = createRequire(import.meta.url), { Sound } = need("../ui/sound.js"), S = need("../ui/sound.js"), { Picks } = need("../ui/picks.js"), sent = [], els = {};
  const el = (q) => (els[q] ||= { dataset: {}, style: { setProperty() {} }, classList: { add() {}, remove() {}, toggle() {}, contains: () => false }, setAttribute() {}, getBoundingClientRect: () => box(0, 10), querySelector: () => el("in"), querySelectorAll: () => [], firstChild: {}, scrollTo() {}, scrollTop: 0, innerHTML: "" });
  const kept = { TRACKS: [["game"], ["other"], ["mic"]], WHOLE_NOTE: "one", COMMS_NOTE: "comms", ICON: { vol: () => "", play: "", pause: "" }, Sound, Picks, $: (q) => (/data-intro|data-save/.test(q) ? null : el(q)), $$: () => [], localStorage: { getItem: () => null, setItem() {} }, Motion: { off: () => true }, Reel: { clip() {}, again() {}, unclip() {}, dirty() {}, pull() {}, seen: [0, 1e9] }, footage: { v: { paused: true, pause() {} }, abs: () => 50e3, seek() {}, applySound() {} }, teamRgb: () => "", gone: () => false, esc: String, toast() {}, clock: String, invoke: async (n, a) => { sent.push(a); }, BestMoments: { show: () => ({}) } };
  Object.assign(globalThis, kept); document.querySelectorAll = () => [];
  const C = clipper(), open = (whole_sound) => { globalThis.state = { report: { view: { session: { id: "g", chunks: [], matches: [] }, chunks: [{ exists: true, start_ms: 0, end_ms: 200e3, file: "a", bytes: 1e6, whole_sound, tracks: [] }], moments: [] } } }; C.mount({ a: 0, b: 200e3, origin: 0 }); C.show(20e3, 40e3); };
  const made = async () => { await els["#cl-go"].onclick(); state.clipping = null; return sent.at(-1).everything; };
  open(true); assert.equal(Sound.mode(), "game"); assert.match(els["#cl-sound"].innerHTML, /Sound: <\/i><b>Off/); assert.equal(await made(), false);
  Sound.onHand = (yes) => Picks.byHand(state.report, yes); Sound.pick("all", true); C.heard(); assert.match(els["#cl-sound"].innerHTML, /Everything you hear/); assert.equal(await made(), true); assert.equal(state.report.clip.as, "all");
  open(true); assert.equal(await made(), false, "the next clip starts without again");
  open(false); assert.equal(Sound.mode(), null, "any other recording as ever"); assert.match(els["#cl-sound"].innerHTML, /Mixed sound/); Sound.onHand = null; assert.ok(S);
});
