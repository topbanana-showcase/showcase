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
  const s = { record_audio: true, split_audio: true, mic_device: "" };
  const quiet = { mic: { device: "", heard: false } }, ok = { mic: { device: "", heard: true } }, none = { mic: null };
  assert.equal(M.silent([none, quiet, ok], s, null), true); // newest first; one too short says nothing
  assert.equal(M.silent([ok, quiet], s, null), false);
  assert.equal(M.silent([none], s, null), false);
  assert.equal(M.silent(null, s, null), false);
  assert.equal(M.silent([quiet], s, ""), false); // closed
  assert.equal(M.silent([quiet], { ...s, mic_device: "yeti" }, null), false); // another one now
  assert.equal(M.silent([quiet], { ...s, mic_device: "off" }, null), false);
  assert.equal(M.silent([{ mic: { device: "yeti", heard: false } }], { ...s, mic_device: "yeti" }, ""), true);
  assert.equal(M.silent([quiet], { ...s, split_audio: false }, null), false);
});
