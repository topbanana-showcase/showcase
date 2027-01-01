import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";

const ui = (f) => fs.readFileSync(new URL("../ui/" + f, import.meta.url), "utf8");

test("the start shows the logo of the top bar", () => {
  const top = /<svg class="brand-mark".*?<\/svg>/s.exec(ui("index.html"))[0], of = (s) => [...s.matchAll(/"(M[\d.]+ [^"]*Z)"/g)].map((m) => m[1]);
  assert.equal(of(top).length, 3);
  assert.deepEqual(of(ui("start.js").replace("`", "")).slice(0, 3), of(top));
});

test("it comes before anything else on the page, and nothing pops up over it", () => {
  assert.match(ui("index.html"), /<body>\s*<script src="start\.js">/);
  assert.match(ui("app.js"), /Start\.done\.then\(\(\) => \{ Updates\.start\(\); WhatsNew\.start\(\); \}\)/);
  assert.match(ui("app.js"), /setup_done === false\) Start\.done\.then/);
});

test("only when someone launches the app", () => {
  assert.match(fs.readFileSync(new URL("../app/src/main.rs", import.meta.url), "utf8"), /initialization_script\("window\.cameBack = true;"\)/);
  assert.match(ui("start.js"), /if \(window\.cameBack \|\|/);
  assert.match(ui("app.js"), /close_asked"\)\.then\(\(work\) => \{ if \(work\) \{ Start\.skip\(\)/);
  assert.doesNotMatch(ui("app.js") + ui("home.js"), /location\.reload/);
});

test("not during a match", () => assert.match(ui("app.js"), /if \(Seen\.rest\(\) \|\| state\.status\?\.in_play\) Start\.skip\(\)/));
