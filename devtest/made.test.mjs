// What an elim or death was made with, on a game's page (ui/app.js): node --test devtest/made.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
const app = readFileSync(new URL("../ui/app.js", import.meta.url), "utf8").replace(/\r\n/g, "\n");
const take = (re) => re.exec(app)[0];
const state = { report: { view: { made: { 1: "AKM", 2: "Charge 'N' Slam", 3: "<b>" } } } };
const { evLabel } = new Function("state", "clock", "nameHtml", "playerName", "assistKill", `
  ${take(/^const esc = .*$/m)}
  ${take(/^const madeHtml = .*$/m)}
  ${take(/^function evLabel[\s\S]*?^}/m)}
  return { evLabel };`)(state, String, (n) => n, () => "Me", () => null);
const ev = (id, kind, more = {}) => evLabel({ id, kind, detail: "Seke", team: "pink", status: "confirmed", ...more }, 0);

test("the name stands small beside your elims and deaths", () => {
  assert.equal(ev(1, "elim"), "You eliminated Seke <small>AKM</small>");
  assert.match(ev(2, "death"), /^Seke eliminated you <small>Charge .*N.* Slam<\/small>$/);
  assert.ok(!ev(3, "elim").includes("<b>"));
});
test("unknown: nothing is added, nor on an older app's view", () => {
  assert.equal(ev(9, "elim"), "You eliminated Seke");
  assert.equal(ev(9, "death"), "Seke eliminated you");
  assert.equal(ev(1, "revive"), "You revived Seke");
  state.report.view = {};
  assert.equal(ev(1, "elim"), "You eliminated Seke");
});
