// The mouse held on a video (ui/hold.js): node --test devtest/hold.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
const { Hold } = createRequire(import.meta.url)("../ui/hold.js"), read = (f) => readFileSync(new URL("../ui/" + f, import.meta.url), "utf8").replace(/\r\n/g, "\n"), wait = (ms) => new Promise((r) => setTimeout(r, ms));

// A player 100 wide, and what it is told.
function stage({ film = false, paused = false, rate = 1 } = {}) {
  const log = [], on = {}, clicks = [], v = { playbackRate: rate, get paused() { return paused; }, pause() { paused = true; log.push("stop"); } };
  const box = { isConnected: true, getBoundingClientRect: () => ({ left: 0, width: 100 }), addEventListener: (k, f) => clicks.push(f), append: (e) => { box.sign = e; } };
  Object.assign(globalThis, {
    document: { addEventListener: (k, f) => (on[k] = f), removeEventListener: (k) => delete on[k], createElement: () => ({ remove() { box.sign = null; } }) }, addEventListener: (k, f) => (on[k] = f), removeEventListener: (k) => delete on[k],
    Banner: { matches: () => stage.match }, Reel: { back: (...a) => log.push("back " + a.join(" ")) },
    footage: { v, chunks: [{}], play() { paused = false; log.push("play"); }, hold() { log.push("froze"); }, /* a game's own hold() freezes its picture: never this one */ ...(film ? { rush: (x) => { if (x < 0) paused = true; log.push("rush " + x); } } : {}) },
  });
  Hold.wire(box);
  const down = (x, more) => box.onpointerdown({ button: 0, clientX: x, clientY: 0, target: { closest: () => null }, ...more }), up = () => on.pointerup?.();
  const click = () => { let passes = true; clicks[0]({ stopImmediatePropagation() { passes = false; } }); return passes; };
  return { box, v, log, down, up, click, on };
}
test("held on the right it plays at 2x until you let go, and that is no click", async () => {
  const p = stage(); p.down(80); await wait(380); assert.equal(p.v.playbackRate, 2); assert.match(p.box.sign.innerHTML, /2x/); p.up(); assert.deepEqual([p.v.playbackRate, p.log, p.box.sign], [1, [], null]); assert.equal(p.click(), false);
  p.down(80); p.up(); await wait(380); assert.equal(p.v.playbackRate, 1, "a short one holds nothing"); assert.equal(p.click(), true);
});
test("held on the left it goes back as fast, and then goes on", async () => {
  const p = stage(); p.down(20); await wait(380); p.up(); assert.deepEqual(p.log, ["back 2", "back 0 true"]);
  const f = stage({ film: true }); f.down(20); await wait(380); f.up(); assert.deepEqual(f.log, ["rush -2", "rush 0", "play"]);
});
test("one that stood still stands still after it", async () => {
  const p = stage({ paused: true }); p.down(80); await wait(380); p.up(); assert.deepEqual(p.log, ["play", "stop"]); const l = stage({ paused: true }); l.down(20); await wait(380); l.up(); assert.deepEqual(l.log, ["back 2", "back 0 false"]);
  const f = stage({ film: true, paused: true }); f.down(20); await wait(380); f.up(); assert.deepEqual(f.log, ["rush -2", "rush 0"]);
});
test("already at 2x it goes at 4x, and a match that began keeps it still", async () => {
  const p = stage({ rate: 2 }); p.down(80); await wait(380); assert.equal(p.v.playbackRate, 4); p.up(); assert.equal(p.v.playbackRate, 2);
  const f = stage({ film: true }); stage.match = 0; f.down(20); await wait(380); stage.match = 1; f.up(); assert.deepEqual(f.log, ["rush -2", "rush 0"]);
});
test("the mouse moved on, another button and a button on the video hold nothing", async () => {
  const p = stage(); p.down(80); p.box.onpointermove({ clientX: 60, clientY: 0 }); p.down(80, { button: 2 }); p.down(80, { target: { closest: () => ({}) } }); await wait(380); assert.deepEqual([p.v.playbackRate, p.log], [1, []]); assert.deepEqual(Object.keys(p.on), []);
});
test("every player has it", () => {
  assert.match(read("app.js"), /Hold\.wire\(\$\("#player"\)\)/); assert.match(read("montage.js"), /Hold\.wire\(box\)/); for (const f of ["one.js", "clip.js", "montage.js"]) assert.match(read(f), /rush: \(x\) => f\.rush\(x\)/, f);
  assert.match(read("index.html"), /reel\.js"><\/script>\n  <script src="hold\.js">/);
});
