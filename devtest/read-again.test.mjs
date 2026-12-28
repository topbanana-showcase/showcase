// "Read again" on a game's page: node --test devtest/read-again.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
const app = readFileSync(new URL("../ui/app.js", import.meta.url), "utf8").replaceAll("\r\n", "\n");
const fn = (name) => new RegExp(`^(async )?function ${name}\\([^]*?^}`, "m").exec(app)[0];

// The page as far as this needs it: the menu's box, the open game, the app.
function page(answers) {
  const els = { "#again-box": { hidden: true }, "#read-again": {} }, calls = [], toasts = [], drawn = [];
  const state = { report: { view: { session: { id: "g" }, numbers: "old" } }, status: null };
  const invoke = async (cmd, args) => { calls.push([cmd, args.id]); const a = answers[cmd]; if (a instanceof Error) throw a.message; return a; };
  const made = new Function("state", "invoke", "$", "toast", "esc", "drawReport", "footage", `${fn("readingPct")}\n${fn("readingHow")}\n${fn("offerReadAgain")}\nreturn { readingHow, offerReadAgain };`)(
    state, invoke, (k) => els[k], (t) => toasts.push(t), (x) => x, () => drawn.push(state.report.view), null);
  return { ...made, els, calls, toasts, drawn, state };
}

test("it is offered only when the app says it can make the numbers better", async () => {
  for (const [can, hidden] of [[true, false], [false, true], [new Error("gone"), true]]) {
    const p = page({ can_read_again: can });
    await p.offerReadAgain("g");
    assert.equal(p.els["#again-box"].hidden, hidden);
    assert.deepEqual(p.calls, [["can_read_again", "g"]], "looking starts nothing");
  }
});
test("one click asks for it, and the page shows what the app says then", async () => {
  const now = { session: { id: "g" }, reading_again: true }, p = page({ can_read_again: true, read_again: now });
  await p.offerReadAgain("g");
  await p.els["#read-again"].onclick();
  assert.deepEqual([p.calls.at(-1), p.drawn, p.toasts], [["read_again", "g"], [now], []]);
});
test("refused, the page stays as it is and says why", async () => {
  const p = page({ can_read_again: true, read_again: new Error("This game can't be read again.") });
  await p.offerReadAgain("g");
  await p.els["#read-again"].onclick();
  assert.deepEqual([p.toasts, p.drawn, p.state.report.view.numbers], [["This game can't be read again."], [], "old"]);
});
test("another game opened meanwhile gets no offer of this one", async () => {
  const p = page({ can_read_again: true });
  const asked = p.offerReadAgain("g");
  p.state.report = { view: { session: { id: "h" } } };
  await asked;
  assert.equal(p.els["#again-box"].hidden, true);
});
test("waiting and being read are said, and that the old numbers stand", () => {
  const p = page({});
  assert.equal(p.readingHow("g", true), "Waiting for its new stats · until it's done you see the old numbers");
  p.state.status = { reading: ["g", 42] };
  assert.equal(p.readingHow("g", true), "Getting your stats again… 42% · until it's done you see the old numbers");
  assert.equal(p.readingHow("g", false), "Getting your stats… 42% · elims and deaths appear when it's done");
});
test("the old numbers are not hidden while it is read again", () => {
  // The dots in place of numbers are for a first read alone.
  assert.doesNotMatch(app, /reading_again[^`\n]{0,20}\? "…"/);
  assert.match(app, /const stillRead = \(view\) => \(v\) => \(view\.reading \? "…" : view\.shown\?\.unread \? "–" : v\);/);
});
