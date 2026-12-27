// Every script of the page is loaded the way the page loads it, in its order.
// Then every name in them has to be there: one alone, and what one part of the app
// asks of another (`Picks.draw`). In Build 64 `marks` was taken out of ui/picks.js
// while the list beside a replay still used it, and a click on a highlight there
// did nothing at all.
import test from "node:test";
import assert from "node:assert/strict";
import { commands, gone, misasked, parts, read, scripts } from "./tools/modules.mjs";

const what = (l) => [...new Set(l.map((x) => x.what))];

test("every name the app uses is there", () => assert.deepEqual(gone(), []));
test("the check sees every part of the app", () => {
  const real = parts();
  for (const name of ["Picks", "Reel", "Sound", "Updates", "Back", "Player", "Clipper", "Showcase", "Banner", "Film", "BestMoments", "SettingsPage", "Games", "Home", "Progress", "Game", "MockBackend"]) assert.ok(real[name], `${name} isn't seen`);
  assert.ok(scripts().length > 25);
});
test("the bug of Build 64, put back, is found", () => {
  const l = gone({ "picks.js": (t) => t.replace(/^ {2}const marks = .*\n/m, "").replace("filmButtons, marks,", "filmButtons,") });
  assert.deepEqual(what(l), ["marks"]); assert.match(l[0].at, /^picks\.js:\d+$/);
});
test("something another part still asks for is found when it goes", () => {
  assert.deepEqual(what(gone({ "picks.js": (t) => t.replace("saveBtn, wireSave,", "wireSave,") })), ["Picks.saveBtn"]);
});
test("also in the parts that are put together somewhere else", () => {
  const some = ["Reel", "Sound", "Updates", "Back"];
  assert.deepEqual(what(gone({ "app.js": (t) => `${t}\nfunction x1() { return [${some.map((n) => `${n}.isNotThere`)}]; }` })), some.map((n) => `${n}.isNotThere`));
});
test("remarks, texts and a function's own names aren't taken for missing ones", () => {
  const [s] = read([{ file: "x.js", text: '// Picks.a\n"Picks.b" + `Picks.c ${Picks.d(`${Picks.e}`)}` + /Picks.f/.test(g); const { h, i: j = k } = Picks; Picks.l = 1; ((Picks, m) => Picks.n + m + { o: 1 }.o)(); try { p() } catch (q) { q; for (const r of []) r; } r; function u() { return typeof v; }' }]);
  assert.deepEqual(s.things.map((x) => x.thing), ["d", "e", "h", "l"]);
  assert.deepEqual([...new Set(s.free.map((x) => x.name))].sort(), ["Picks", "g", "k", "p", "r"]);
});
test("the page only asks the app what it can do, and gives all that takes", () => {
  assert.deepEqual(misasked(), []); assert.ok(Object.keys(commands()).length > 40); assert.deepEqual(commands().mark_moment, { id: true, atMs: true, saved: true, vote: true });
  assert.deepEqual(misasked({ "picks.js": (t) => t.replace('invoke("mark_moment", { id, atMs: m.at_ms,', 'invoke("mark_moments", { id, at: m.at_ms,').replace('invoke("name_moment", { id, atMs', 'invoke("name_moment", { id, at') }).map((x) => [x.cmd, x.what]), [["mark_moments", "isn't a command"], ["name_moment", "without atMs"]]);
});
