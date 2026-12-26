// The numbers in the scoreboard and lobby tables (ui/app.js): node --test devtest/board-numbers.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
const app = readFileSync(new URL("../ui/app.js", import.meta.url), "utf8").replace(/\r\n/g, "\n");
const line = (name) => new RegExp(`^const ${name} = .*$`, "m").exec(app)[0];
const cells = new Function(`${line("boardNum")}\n${line("boardCells")}\nreturn boardCells;`)();
const row = (p) => cells({}, p, null, 0).match(/<td.*?<\/td>/g);

test("a number the kill feed gave looks like any other and says so when pointed at", () => {
  const [elims, , deaths, revives] = row({ stats: { elims: 3, deaths: 7, revives: 0 }, from_feed: ["elims", "revives"] });
  assert.match(elims, /^<td title="[^"]*kill feed[^"]*">3<\/td>$/);
  assert.match(revives, /^<td title="[^"]*kill feed[^"]*">0<\/td>$/);
  assert.equal(deaths, "<td>7</td>");
});
test("a number nothing showed is a dash, without a hint", () => {
  assert.equal(row({ stats: { elims: 3 }, from_feed: ["elims"] })[1], "<td>—</td>");
  assert.equal(row({})[0], "<td>—</td>");
});
