// A game that is in two folders, and the question before it is deleted: node --test devtest/copies.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
const app = readFileSync(new URL("../ui/app.js", import.meta.url), "utf8").replaceAll("\r\n", "\n");
const esc = /^const esc = .*$/m.exec(app)[0], fn = (name) => new RegExp(`^function ${name}\\([^]*?^}`, "m").exec(app)[0];
const { deleteHtml, leftText } = new Function(`${esc}\n${fn("deleteHtml")}\n${fn("leftText")}\nreturn { deleteHtml, leftText };`)();
const copiesHtml = (copies, kept) => deleteHtml(copies, { kept, footage_bytes: 1 });
const text = (html) => html.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").trim();
const at = (folder, kept = false) => ({ folder, kept });

test("the question names the other folder and offers both or only this one", () => {
  const html = copiesHtml([at("E:\\Backup")]);
  assert.equal(text(html), "Delete this game? It's also in E:\\Backup . Deleting takes its report and its video, and can't be undone. Delete both Only this one Cancel");
  // Enter without looking deletes nothing.
  assert.match(html, /value="" autofocus>Cancel/);
});
// It said "report and footage", and three saved highlights went with them.
test("saved highlights are said to go too, wherever the game is", () => {
  const game = (n, more) => ({ footage_bytes: 1, moments: [...Array(n).fill({ saved: true }), { saved: false }], ...more });
  assert.equal(text(deleteHtml([], game(0))), "Delete this game? Deleting takes its report and its video, and can't be undone. Delete Cancel");
  assert.match(text(deleteHtml([], game(1))), /takes its report, its video and the highlight you saved from it, and can't/);
  assert.match(text(deleteHtml([], game(3, { kept: true }))), /You're keeping it\. Deleting takes its report, its video and the 3 highlights you saved from it,/);
  assert.match(text(deleteHtml([at("E:\\Backup")], game(2))), /also in E:\\Backup \. Deleting takes its report, its video and the 2 highlights/);
  assert.match(text(deleteHtml([], game(0, { footage_bytes: 0 }))), /Deleting takes its report, and can't/);
  assert.match(deleteHtml([], game(0)), /value="" autofocus>Cancel/);
});
test("no question is asked in the browser's own box", () => {
  assert.doesNotMatch(app.split("var MockBackend")[0], /[^.\w](confirm|alert|prompt)\(/);
});
test("more folders are all named and counted", () => {
  assert.match(text(copiesHtml([at("D:\\A"), at("E:\\B")])), /also in D:\\A and E:\\B .*Delete all 3 Only this one/);
});
test("a kept game says so, in whichever folder it is kept", () => {
  assert.match(text(copiesHtml([at("D:\\A")], true)), /You're keeping it\. It's also/);
  assert.match(text(copiesHtml([at("D:\\A", true)])), /You're keeping it\. It's also/);
  assert.doesNotMatch(text(copiesHtml([at("D:\\A")], false)), /keeping/);
});
test("a folder that isn't there is said, and that the game is still in it", () => {
  assert.equal(leftText(["E:\\Backup"]), "Deleted here. It couldn't be deleted in E:\\Backup, so it's still there. Is that drive connected?");
});
test("a folder's name can't break the page", () => {
  for (const html of [copiesHtml([at("D:\\<img src=x>")]), leftText(["D:\\<img src=x>"])]) assert.doesNotMatch(html, /<img/);
});
