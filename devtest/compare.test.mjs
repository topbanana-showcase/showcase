// "See the difference" (ui/compare.js): node --test devtest/compare.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
const C = createRequire(import.meta.url)("../ui/compare.js");
const way = (height, quality) => ({ height, fps: 30, quality, smaller: height !== 1080 || quality !== "medium" });
const some = [way(720, "low"), way(720, "medium"), way(1080, "low"), way(1080, "medium")], all = [some[0], way(720, "av1"), some[1], some[2], way(1080, "av1"), some[3]];

test("it begins with the recording beside what is picked, or beside AV1", () => {
  assert.deepEqual(C.start(all, way(1080, "low")), ["1080-30-medium", "1080-30-low"]);
  assert.deepEqual(C.start(all, way(1080, "medium")), ["1080-30-medium", "720-30-av1"]);
  assert.deepEqual(C.start(some, way(1080, "medium")), ["1080-30-medium", "720-30-low"], "a PC without AV1");
});
test("each side says what it is", () => {
  assert.deepEqual(all.map(C.called), ["720p, Low", "720p, AV1", "720p, Medium", "1080p, Low", "1080p, AV1", "As recorded"]);
});
test("the second video is brought back beside the first", () => {
  assert.deepEqual(C.pace(0.004), { rate: 1 });
  assert.ok(C.pace(0.1).rate > 1, "behind: faster"); assert.ok(C.pace(-0.038).rate < 0.9, "a frame apart is made up at once"); assert.ok(C.pace(-0.1).rate < 1);
  assert.deepEqual([C.pace(1), C.pace(-1)], [{ jump: true }, { jump: true }]);
});
