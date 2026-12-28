// A game that is in two folders, and the question before it is deleted: node --test devtest/copies.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
const app = readFileSync(new URL("../ui/app.js", import.meta.url), "utf8").replaceAll("\r\n", "\n");
const esc = /^const esc = .*$/m.exec(app)[0], fn = (name) => new RegExp(`^function ${name}\\([^]*?^}`, "m").exec(app)[0];
const gb = /^const gb = .*$/m.exec(app)[0];
const { deleteHtml, leftText } = new Function(`${esc}\n${gb}\n${fn("deleteHtml")}\n${fn("leftText")}\nreturn { deleteHtml, leftText };`)();
const copiesHtml = (copies, kept) => deleteHtml(copies, { kept }, 1e9);
// As it is read with the box for the copies ticked or not.
const text = (html, also) => html.replace(/<i>([^<]*)<\/i><i>([^<]*)<\/i>/, also ? "$1" : "$2").replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").trim();
const at = (folder, kept = false) => ({ folder, kept });

test("the question names the other folder, and its copy goes only when ticked", () => {
  const html = copiesHtml([at("E:\\Backup")]), video = "Delete this game? Just the video Frees up 1.0 GB. Your stats stay. The whole game";
  assert.equal(text(html), video + " Only here. It stays in the other folder, with its stats. Also the copy in E:\\Backup Cancel");
  assert.equal(text(html, true), video + " Its stats leave Progress, and it's gone for good. Also the copy in E:\\Backup Cancel"); assert.doesNotMatch(html, /checked/);
  // Enter without looking deletes nothing.
  assert.match(html, /value="" autofocus>Cancel/);
});
// It said "report and footage", and three saved highlights went with them.
test("saved highlights are said to go too, wherever the game is", () => {
  const game = (n, more) => ({ footage_bytes: 1.4e9, moments: [...Array(n).fill({ saved: true }), { saved: false }], ...more });
  assert.equal(text(deleteHtml([], game(0), 1.4e9)), "Delete this game? Just the video Frees up 1.4 GB. Your stats stay. The whole game Its stats leave Progress, and it's gone for good. Cancel");
  assert.match(text(deleteHtml([], game(1), 1e9)), /Your stats and saved highlights stay\. .*and the highlight you saved is gone for good\./);
  assert.match(text(deleteHtml([at("E:\\Backup")], game(2), 1e9), true), /and the 2 highlights you saved are gone for good\./);
  // Nothing to choose when nothing is freed: the video is gone, still needed for the stats, or a saved highlight plays in all of it.
  for (const [more, frees] of [[{}, 0], [{ footage_deleted: true }, 1e9], [{ reading: true }, 1e9]]) assert.doesNotMatch(text(deleteHtml([], game(2, more), frees)), /Just the video/);
  assert.match(deleteHtml([], game(0)), /value="" autofocus>Cancel/);
});
test("no question is asked in the browser's own box", () => {
  assert.doesNotMatch(app.split("var MockBackend")[0], /[^.\w](confirm|alert|prompt)\(/);
});
test("more folders are all named and counted", () => {
  assert.match(text(copiesHtml([at("D:\\A"), at("E:\\B")])), /stays in the other folders, .*Also the copies in D:\\A and E:\\B Cancel/);
});
test("a kept game says so, in whichever folder it is kept", () => {
  assert.match(text(copiesHtml([at("D:\\A")], true)), /You're keeping it/);
  assert.match(text(copiesHtml([at("D:\\A", true)])), /You're keeping it/);
  assert.doesNotMatch(text(copiesHtml([at("D:\\A")], false)), /keeping/);
});
test("a folder that isn't there is said, and that the game is still in it", () => {
  assert.equal(leftText(["E:\\Backup"]), "Deleted here. It couldn't be deleted in E:\\Backup, so it's still there. Is that drive connected?");
});
test("a folder's name can't break the page", () => {
  for (const html of [copiesHtml([at("D:\\<img src=x>")]), leftText(["D:\\<img src=x>"])]) assert.doesNotMatch(html, /<img/);
});
