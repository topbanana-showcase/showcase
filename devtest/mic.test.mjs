// node --test devtest/mic.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
const M = createRequire(import.meta.url)("../ui/mic.js");

test("the bar: silence is empty, full level is full, talking is well in between", () => {
  assert.equal(M.width(0), 0);
  assert.equal(M.width(0.0001), 0);
  assert.equal(M.width(1), 100);
  assert.ok(M.width(0.1) > 50 && M.width(0.1) < 80);
});
test("a mic that gives nothing gets some seconds, then the question", () => {
  assert.equal(M.line(false, 3000), "");
  assert.match(M.line(false, 4000), /can't hear you/);
  assert.equal(M.line(true, 60000), "");
});
test("a silent mic is said once about the last game it was to be recorded in", () => {
  const s = { record_audio: true, mic_device: "" };
  const quiet = { mic: { device: "", heard: false } }, ok = { mic: { device: "", heard: true } }, none = { mic: null };
  assert.equal(M.silent([none, quiet, ok], s, null), true); // newest first; one too short says nothing
  assert.equal(M.silent([ok, quiet], s, null), false);
  assert.equal(M.silent([none], s, null), false);
  assert.equal(M.silent(null, s, null), false);
  assert.equal(M.silent([quiet], s, ""), false); // closed
  assert.equal(M.silent([quiet], { ...s, mic_device: "yeti" }, null), false); // another one now
  assert.equal(M.silent([quiet], { ...s, mic_device: "off" }, null), false);
  assert.equal(M.silent([{ mic: { device: "yeti", heard: false } }], { ...s, mic_device: "yeti" }, ""), true);
  assert.equal(M.silent([quiet], { ...s, record_audio: false }, null), false);
});
test("a mic so faint that nobody hears you is said after two games, one at a good level never", () => {
  const s = { record_audio: true, mic_device: "" }, g = (db, device = "") => ({ mic: { device, heard: true, loudest_db: db } }), none = { mic: null };
  // Four games of 28 December: a friend who couldn't be heard, and one who can.
  assert.equal(M.faint([g(-17.7), g(-16.2), g(-11.2), g(-16.3)], s, null), true); assert.equal(M.faint([none, g(-11.2), none, g(-16.3)], s, null), true);
  assert.equal(M.faint([g(-2.5), g(0), g(-0.7), g(-0.1)], s, null), false);
  assert.equal(M.faint([g(-2), g(-17)], s, null), false); assert.equal(M.faint([g(-17), g(-2)], s, null), false); assert.equal(M.faint([g(-17)], s, null), false); // one game says nothing
  assert.equal(M.faint([g(null), g(-17)], s, null), false); // a game from before the level was kept
  assert.equal(M.faint([g(-17), g(-17)], s, ""), false); assert.equal(M.faint([g(-17), g(-17)], { ...s, mic_device: "yeti" }, null), false); assert.equal(M.faint([g(-17), g(-17)], { ...s, record_audio: false }, null), false); assert.equal(M.faint(null, s, null), false);
});
