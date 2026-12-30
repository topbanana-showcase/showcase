// What the feed leaves out waits at its end: node --test devtest/left-out.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
const app = readFileSync(new URL("../ui/app.js", import.meta.url), "utf8").replaceAll("\r\n", "\n");
const cut = (from, to) => app.slice(app.indexOf(from), app.indexOf(to, app.indexOf(from)));
const ev = (id, status, more = {}) => ({ id, kind: "elim", status, t_ms: id * 1000, ...more });
const of = (events, ended_ms = 9e5) => { const state = { report: { filter: "key", matchIdx: -1, view: { session: { matches: [{ events, ended_ms }] } } } }; return new Function("state", `${cut("// Removed by hand, or the same event read twice.", "function playerName")}${cut("function rangeItems", "// The numbers of a game still being read")}; return { feed: rangeItems().map((x) => x.id), out: rangeItems("key", true).map((x) => x.id), says: leftSays(rangeItems("key", true)) };`)(state); };

test("doubtful, misread and removed lines are left out; one read twice is in the feed already", () => {
  const all = [ev(1, "confirmed"), ev(2, "duplicate"), ev(3, "misread"), ev(4, "removed"), ev(5, "disputed"), ev(6, "unverified"), ev(7, "inferred")], x = of(all);
  assert.deepEqual([x.feed, x.out, x.says], [[1, 6, 7], [3, 4, 5], "3 doubtful or removed lines"]);
  assert.deepEqual(of([ev(1, "confirmed"), ev(2, "duplicate")]).out, [], "then the feed says nothing about it");
});
test("it says what they are", () => {
  assert.equal(of([ev(1, "removed")]).says, "1 removed line"); assert.equal(of([ev(1, "misread"), ev(2, "removed")]).says, "2 removed lines"); assert.equal(of([ev(1, "disputed"), ev(2, "disputed")]).says, "2 doubtful lines");
});
test("in a round still played the doubtful ones stay in the feed", () => { const x = of([ev(1, "disputed"), ev(2, "removed")], null); assert.deepEqual([x.feed, x.out], [[1], [2]]); });
test("nothing is behind three dots any more, and old switches are not looked at", () => {
  assert.doesNotMatch(app, /view-menu|showAll|pref-|"joins"/); assert.match(app, /^  offerReadAgain\(s\.id\);$/m);
});
