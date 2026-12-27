// A game's video is shown once (ui/app.js): node --test devtest/video-shown.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
const app = readFileSync(new URL("../ui/app.js", import.meta.url), "utf8").replace(/\r\n/g, "\n");
const take = (re) => re.exec(app)[0];

// 23 December, Bernal: three seconds after a game was opened its video went
// black and faded in again, while it was playing.
test("the video shows once, with the picture asked for, and never goes black again", (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const show = new Function(`${take(/^function showWhenReady[\s\S]*?^}/m)}\nreturn showWhenReady;`)();
  const on = {}, video = { style: {}, seeking: true, addEventListener: (k, f) => (on[k] = f), removeEventListener: (k) => delete on[k] };
  show(video);
  on.loadeddata({}); assert.equal(video.style.opacity, "0"); // the file's first picture
  video.seeking = false; on.seeked({}); assert.equal(video.style.opacity, "");
  video.style.opacity = "mine"; t.mock.timers.tick(5000); assert.equal(video.style.opacity, "mine"); assert.deepEqual(on, {});
});
test("a video that never says it's ready is shown all the same", (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const show = new Function(`${take(/^function showWhenReady[\s\S]*?^}/m)}\nreturn showWhenReady;`)();
  const video = { style: {}, seeking: true, addEventListener() {}, removeEventListener() {} }; show(video);
  t.mock.timers.tick(3000); assert.equal(video.style.opacity, "");
});
