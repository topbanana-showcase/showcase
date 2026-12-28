// The app's own drawings and words (ui/marks.js, ui/moments.js): node --test devtest/look.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { createRequire } from "node:module";
const need = createRequire(import.meta.url);
const { Marks } = need("../ui/marks.js");
const { BestMoments } = need("../ui/moments.js");
const ui = new URL("../ui/", import.meta.url);

test("nothing of the game's artwork is in the app", () => {
  const pictures = readdirSync(ui, { recursive: true }).filter((f) => /\.(png|jpe?g|webp|gif)$/i.test(f));
  assert.deepEqual(pictures, []);
  for (const f of readdirSync(ui).filter((f) => /\.(css|js|html)$/.test(f))) assert.doesNotMatch(readFileSync(new URL(f, ui), "utf8"), /img\/ranks|-symbol\.png|logo\.png/, f);
});
test("every kind of event has a mark, and an unknown one draws nothing", () => {
  for (const k of ["elim", "death", "assist", "revive", "revived", "materevive", "vault_opened", "cashout_started", "cashout_stolen", "cashout_complete", "cashout_defended", "wipe", "bookmark"]) assert.match(Marks.mark(k), /^<svg .*<path/, k);
  assert.equal(Marks.mark("joined"), "");
  assert.equal(new Set(Object.values(Marks.DRAW)).size, Object.keys(Marks.DRAW).length, "a sign each");
});
test("a rank's card has a step for every division climbed", () => {
  const lit = (name) => decodeURIComponent(Marks.rank(name)).split("#4a4453").length - 1;
  assert.deepEqual(["Gold 4", "Gold 3", "Gold 2", "Gold 1"].map(lit), [3, 2, 1, 0]);
});
// The names in the owner's own reports, December 2026.
test("a round has one name", () => {
  assert.deepEqual(["Knockout Round 1", "Knockout Round 2", "Final Round", "Match 1", "Match 2", "Match 3", "Round 2", undefined].map(BestMoments.round), ["Round 1", "Round 2", "Final", "Round 1", "Round 2", "Final", "Round 2", ""]);
});
test("a map's picture is drawn by one rule, that keeps the loading screen's cards and name out of it", () => {
  const used = readdirSync(ui).filter((f) => f.endsWith(".css")).flatMap((f) => readFileSync(new URL(f, ui), "utf8").match(/var\(--art\b/g) || []);
  assert.equal(used.length, 1);
});
test("everything you can play with has a drawing of its own, and one the app doesn't know has none", () => {
  const { Gear } = need("../ui/gear.js"), names = [...readFileSync(new URL("../app/assets/kill_icons.names", import.meta.url), "utf8").matchAll(/\("\w+", "([^"]+)"/g)].map((m) => m[1]).filter((n) => !["Skull", "Fall"].includes(n));
  assert.ok(names.length > 30); assert.deepEqual([...names, "Defibrillator", "Glitch Trap"].filter((n) => !Gear.has(n)), []);
  for (const n of names) assert.doesNotMatch(Gear.icon(n), /NaN|undefined/); assert.equal(Gear.icon("New Gun"), ""); assert.equal(Gear.icon("constructor"), "");
});
test("Home's slanted highlights and the clips on Highlights grow under the mouse and the keyboard, and stay still with less motion", () => {
  const css = readFileSync(new URL("../ui/styles.css", import.meta.url), "utf8");
  assert.match(css, /@media \(prefers-reduced-motion: no-preference\) \{ \.hm-pick button:is\(:hover, :focus-visible\), \.hs-tile\.up \{ scale: 1\.05; z-index: 1; \} \}/);
  // Pressed comes after it: a click still answers.
  assert.ok(css.indexOf(".hm-pick button:is(:hover") < css.indexOf(".hm-pick button, .pk-go, .cd-s):active"));
});

// In Team Deathmatch elims and deaths had one colour, that of the only other team.
test("with two teams the colour says who got it: blue yours, red theirs; with more it's the enemy's", () => {
  const app = readFileSync(new URL("../ui/app.js", import.meta.url), "utf8"), src = /const DEFAULT_TEAM[^]*?function teamRgb\(.*/.exec(app)[0];
  const elim = { type: "mine", kind: "elim", team: "pink" }, death = { type: "mine", kind: "death", team: "pink" }, mate = { type: "kill", k: { killer_team: "blue", victim_team: "pink" } }, lost = { type: "kill", k: { killer_team: "pink", victim_team: "blue" } };
  const colours = (mode) => { const t = new Function("state", src + "\nreturn { duel, teamRgb };")({ report: { view: { session: { mode } } } }); Object.assign(globalThis, t); try { return [elim, death, mate, lost].map((it) => Marks.color(Marks.what(it).team)); } finally { delete globalThis.duel; } };
  const blue = "rgb(26,140,185)", red = "rgb(226,48,76)", pink = "rgb(208,58,150)";
  for (const m of ["Team Deathmatch", "Power Shift", "Terminal Attack", "Head 2 Head", "Point Break", "Team Deathmatch (Private)"]) assert.deepEqual(colours(m), [blue, red, blue, red], m);
  for (const m of ["Ranked", "Quick Cash", "World Tour", "Bank It", null]) assert.deepEqual(colours(m), [pink, pink, pink, pink], String(m));
});
