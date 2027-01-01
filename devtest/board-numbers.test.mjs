// The numbers in the scoreboard and lobby tables (ui/app.js): node --test devtest/board-numbers.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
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
// 26 December: "The Retros, 1 elims, 6 deaths" stood over players with 7, 5 and 4 elims.
test("a team's line is the sum of its players, and nothing where one of them isn't known", () => {
  const sum = new Function("Game", `${/^function teamSum\([^]*?^}/m.exec(app)[0]}\nreturn teamSum;`)({ num: (v, s, [k]) => (s.unsure?.includes(k) ? v + "?" : v) });
  const p = (elims, more) => ({ stats: { elims }, ...more }), m = { stats: { elims: 10 } }, me = p(8, { is_player: true });
  assert.equal(sum({}, [p(7), p(5), p(4)], {}, 0, "elims", "elim"), "16 elims"); assert.equal(sum({}, [p(1), p(0)], {}, 0, "elims", "elim"), "1 elim"); assert.equal(sum({}, [p(0)], {}, 0, "elims", "elim"), "0 elims");
  assert.equal(sum(m, [me, p(6), p(3)], {}, 0, "elims", "elim"), "19 elims", "yours as in your row"); assert.equal(sum(m, [me, p(6)], { unsure: ["elims"] }, 0, "elims", "elim"), "16? elims");
  assert.equal(sum({}, [p(7), p(undefined)], {}, 0, "elims", "elim"), ""); assert.equal(sum({}, [p(7), {}], {}, 0, "elims", "elim"), ""); assert.equal(sum({}, [], {}, 0, "elims", "elim"), ""); assert.equal(sum(m, [me], { unread: true }, 0, "elims", "elim"), "");
  assert.doesNotMatch(app, /\$\{t\.(kills|deaths|wipes)\}/, "the kill feed's own count is no team's number");
});
// 26 December: the cell of "You vs" had the class of the moving picture on Highlights, and lay far above the table.
test("no rule for something else on the page takes a cell out of the scoreboard", () => {
  const cells = /const rows = teams\.map[^]*?join\(""\);\n    \}\)/.exec(app)?.[0] || app.slice(app.indexOf("function paintBoard"), app.indexOf('<table class="stats compact sb">'));
  const names = new Set([...cells.matchAll(/<td class="([\w -]+)"/g)].flatMap((x) => x[1].split(" "))); assert.deepEqual([...names], ["nm", "sb-vs"]);
  const css = readdirSync(new URL("../ui/", import.meta.url)).filter((f) => f.endsWith(".css")).map((f) => readFileSync(new URL("../ui/" + f, import.meta.url), "utf8").replace(/\/\*[^]*?\*\//g, "")).join("\n");
  for (const n of names) assert.doesNotMatch(css, new RegExp(`(^|[},{])\\s*(\\.nl )?\\.${n}\\s*[,{]`, "m"), n);
});
