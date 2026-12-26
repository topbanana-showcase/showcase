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
test("it lies right under the timeline, its strip as wide as the timeline, its buttons in the place of the player's", () => {
  assert.match(app, /\$\{Reel\.html\(\)\}\n\s*<section class="clipper" id="clipper"[^>]*><\/section>/);
  assert.equal(app.split('id="clipper"').length, 2);
  const of = (sel) => rules.filter(([s]) => s.split(",").some((x) => x.trim() === sel)).map(([, b]) => b).join(";");
  for (const sel of [".nl .cl-lens", ".nl .cl-strip"]) assert.match(of(sel), /margin-left: 74px/); // the timeline starts after its row names
  assert.match(of(".reel"), /grid-template-columns: 74px minmax\(0, 1fr\)/);
  assert.match(of(".nl .cl-row"), /position: absolute;[\s\S]*top: 0/);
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
test("the clip lies under its own place on the timeline, with room to drag it longer", () => {
  const rg = { a: 0, b: 1200e3 };
  for (const [from, to] of [[0, 30e3], [40e3, 70e3], [585e3, 615e3], [900e3, 960e3], [1170e3, 1200e3], [100e3, 1100e3]]) {
    const [s, e] = clipper().around({ in: from, out: to }, rg), w = e - s, mid = (from + to) / 2;
    assert.ok(s >= -1e-6 && e <= rg.b + 1e-6 && s <= from && e >= to, `${from}: ${s} to ${e}`);
    const off = Math.abs((mid - s) / w - mid / rg.b), room = Math.min(from - s, e - to) / w;
    assert.ok(off < 0.001 || room < 0.1001, `${from}: ${off} beside its place, though there is room (${room})`);
  }
  assert.deepEqual(clipper().around({ in: 10e3, out: 40e3 }, { a: 0, b: 60e3 }), [0, 60e3]); // all of a short round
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
test("the strip has room only for who chose it, and the sound note isn't one line", () => {
  assert.match(css, /\.nl \.on-reel :is\(\.cl-strip, \.cl-lens\) \{ display: none; \}/);
  const vh = (sel) => rules.filter(([s]) => s === sel).map(([, b]) => Number(/--vh: calc\(100vh - (\d+)px\)/.exec(b)?.[1])).filter(Boolean);
  const [line, strip] = [vh(".nl .replay"), vh(".nl .replay.stripped")];
  assert.equal(line.length, 2); strip.forEach((h, i) => assert.ok(h >= line[i] + 48, `${h} beside ${line[i]}`));
  assert.match(css, /\.nl \.cl-pop \{[^}]*white-space: normal/); // seen on 2026-12-23: cut off at the window's edge
});

// Seen on 2026-12-23: Esc to leave the sound choices threw the clip away.
test("Esc closes the open sound choices before the clip tool", () => {
  assert.match(read("clip.js"), /k === "escape"\) \{ const pop = \$\("#cl-pop"\); if \(pop && !pop\.hidden\) pop\.hidden = true; else shut\(\); return true; \}/);
});
