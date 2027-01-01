// A game that is in two folders, and the question before it is deleted: node --test devtest/copies.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
const app = readFileSync(new URL("../ui/app.js", import.meta.url), "utf8").replaceAll("\r\n", "\n");
const esc = /^const esc = .*$/m.exec(app)[0], fn = (name) => new RegExp(`^function ${name}\\([^]*?^}`, "m").exec(app)[0];
const gb = /^const gb = .*$/m.exec(app)[0];
const { deleteHtml, leftText, delMenu } = new Function(`${esc}\n${gb}\n${/^const UNDO = .*$/m.exec(app)[0]}\nconst $ = (s, el) => el.$(s), $$ = (s, el) => el.$$(s);\n${fn("deleteHtml")}\n${fn("leftText")}\n${fn("delMenu")}\nreturn { deleteHtml, leftText, delMenu };`)();
const copiesHtml = (copies, kept) => deleteHtml(copies, { kept }, [1e9, 1e9]), text = (html) => html.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").trim();
const at = (folder, kept = false) => ({ folder, kept }), values = (html) => [...html.matchAll(/checkbox" value="([^"]*)"/g)].map((m) => m[1]);

test("a list to tick, with nothing ticked, and Enter without looking deletes nothing", () => {
  const html = copiesHtml([at("E:\\Backup")]);
  assert.equal(text(html), "What do you want to delete? Everything The game is removed from your list 1.0 GB Video 1.0 GB Stats The game stays on your list and keeps its video, but it won't count in Progress anymore. Also the copy in E:\\Backup If you don't tick this, it stays in that folder You can undo it for 15 seconds, then it's gone for good. Delete Cancel");
  assert.deepEqual(values(html), ["all", "video", "stats", "+"]); assert.doesNotMatch(html, /checked/); assert.match(html, / disabled>Delete.*value="" autofocus>Cancel/);
});
// Friends deleted game after game to make room, which the app does by itself.
test("that nobody has to clean up is said there in the app's own words, quietly, and only where it's so", () => {
  const ROOM = "<b>Showcase deletes old videos automatically.</b> <span>And so on.</span>", note = (s, settings = {}) => new Function("state", "SettingsPage", `${/^const noNeed = .*$/m.exec(app)[0]}\nreturn noNeed;`)({ settings }, { ROOM })(s);
  assert.equal(text(note({ footage_bytes: 1 })), "Showcase deletes old videos automatically. And so on. Your montage only uses games that still have their video."); assert.match(app, /deleteHtml\(copies, s, [^;]*, noNeed\(s\)\)/);
  for (const [s, settings] of [[null], [{ footage_deleted: true }], [{ older: true }], [{}, { limit_asks: "D:/Videos" }]]) assert.equal(note(s, settings), "");
  const html = deleteHtml([at("E:\\Backup")], {}, [1e9, 1e9], note({})); assert.match(html, /<\/label>\s*<p>You can undo it for 15 seconds, then it's gone for good\.<\/p>\s*<p class="ask-note">.*<\/p>\s*<div class="ask-btns">/); assert.equal(html.replace(note({}), ""), deleteHtml([at("E:\\Backup")], {}, [1e9, 1e9]), "nothing else in it changes");
});
// It said "report and footage", and three saved highlights went with them.
test("saved highlights have a box of their own, and the others are said to go with the video", () => {
  const game = (n, more) => ({ footage_bytes: 1.4e9, moments: [...Array(n).fill({ saved: true, watch: true }), { watch: true }, { watch: true }, { watch: false }], ...more });
  assert.equal(text(deleteHtml([], game(1), [1.4e9, 1.5e9])), "What do you want to delete? Everything The game is removed from your list 1.5 GB Video The 2 highlights you didn't save are deleted too 1.4 GB 1 saved highlight 100 MB Stats The game stays on your list and keeps its video, but it won't count in Progress anymore. You can undo it for 15 seconds, then it's gone for good. Delete Cancel");
  assert.match(text(deleteHtml([], game(3), [1e9, 1.2e9])), /3 saved highlights 200 MB/); assert.deepEqual(values(deleteHtml([], game(0), [1e9, 1e9])), ["all", "video", "stats"]);
  // Its video is gone, or its stats are deleted already: only what is left is said.
  assert.match(text(deleteHtml([], game(1, { footage_deleted: true }), [0, 1e8])), /Stats The game stays on your list, but/); assert.deepEqual(values(deleteHtml([], game(1, { no_stats: true }), [1e9, 1.2e9])), ["all", "video", "saved", "game"]);
  assert.match(deleteHtml([], game(1), [1e9, 1.2e9]), /ask-tick bad"><input type="checkbox" value="stats">/); assert.equal(deleteHtml([], game(1), [1e9, 1.2e9]).split("ask-tick bad").length, 2, "only the stats are red");
  // The saved ones play in all of it, or all else is gone already: then they are what there is to tick.
  assert.match(text(deleteHtml([], game(2), [0, 1e9])), /delete\? Everything The game is removed from your list 1\.0 GB Video and 2 saved highlights 1\.0 GB Stats/); assert.match(text(deleteHtml([], game(2, { footage_deleted: true }), [0, 1e8])), /delete\? Everything The game is removed from your list 100 MB 2 saved highlights 100 MB Stats/);
  // Nothing to choose from: only the game. Its video is gone, or still needed for the stats.
  for (const [more, frees] of [[{ footage_deleted: true, moments: [] }, [0, 0]], [{ reading: true }, [1e9, 1e9]], [{}, null]]) {
    const html = deleteHtml([], game(2, more), frees); assert.equal(text(html), "Delete this game? The game is removed from your list, so everything is deleted, including its stats. You can undo it for 15 seconds, then it's gone for good. Delete Cancel"); assert.match(html, /value="game">Delete.*value="" autofocus>Cancel/);
  }
});
test("a tick takes along what can't stay without it", () => {
  const menu = (...v) => { const boxes = v.map((value) => ({ value, checked: false })), go = { value: "", disabled: true }, line = { textContent: "It stays and keeps its video, but" }, el = { $: (s) => (/bad/.test(s) ? line : go), $$: () => boxes }; delMenu(el); menu.line = line;
    return (value, checked = true) => { const b = boxes.find((x) => x.value === value); b.checked = checked; el.onchange({ target: b }); return [boxes.filter((x) => x.checked).map((x) => x.value).join(" "), go.disabled ? null : go.value]; }; };
  let tick = menu("video", "saved", "game", "+");
  assert.deepEqual(tick("video"), ["video", "video"]); assert.deepEqual(tick("saved"), ["video saved", "saved"]); assert.deepEqual(tick("saved", false), ["video", "video"]);
  assert.deepEqual(tick("game"), ["video saved game", "game"]); assert.deepEqual(tick("+"), ["video saved game +", "game+"]); assert.deepEqual(tick("video", false), ["+", null], "only the copies: nothing is deleted");
  // The stats go by themselves; with all of it the game goes.
  tick = menu("video", "saved", "stats", "+"); assert.deepEqual(tick("stats"), ["stats", "stats"]); assert.equal(menu.line.textContent, "It stays and keeps its video, but"); assert.deepEqual(tick("video"), ["video stats", "video_stats"]); assert.equal(menu.line.textContent, "It stays, but");
  assert.deepEqual(tick("saved"), ["video saved stats", "game"]); assert.match(menu.line.textContent, /disappears from your list/); assert.deepEqual(tick("stats", false), ["video saved", "saved"]); assert.deepEqual(tick("video", false), ["", null]); assert.deepEqual(tick("stats"), ["stats", "stats"]); assert.deepEqual(tick("+"), ["stats +", "stats+"]);
  tick = menu("video", "stats"); assert.deepEqual(tick("video"), ["video", "video"]); assert.deepEqual(tick("stats"), ["video stats", "game"]);
  // Everything is all of them at once, the stats too, and its tick goes with any of them. The copies stay a question of their own.
  tick = menu("all", "video", "saved", "stats", "+"); assert.deepEqual(tick("all"), ["all video saved stats", "game"]); assert.match(menu.line.textContent, /disappears from your list/); assert.deepEqual(tick("stats", false), ["video saved", "saved"]); assert.deepEqual(tick("stats"), ["all video saved stats", "game"]); assert.deepEqual(tick("+"), ["all video saved stats +", "game+"]); assert.deepEqual(tick("all", false), ["+", null]);
  tick = menu("+"); assert.deepEqual(tick("+"), ["+", "game+"]); assert.deepEqual(tick("+", false), ["", "game"]);
});
test("no question is asked in the browser's own box", () => {
  assert.doesNotMatch(app.split("var MockBackend")[0], /[^.\w](confirm|alert|prompt)\(/);
});
test("more folders are all named and counted", () => {
  assert.match(text(copiesHtml([at("D:\\A"), at("E:\\B")])), /Also the copies in D:\\A and E:\\B If you don't tick this, it stays in those folders You can undo it for 15 seconds/);
});
test("a kept game says so, in whichever folder it is kept", () => {
  assert.match(text(copiesHtml([at("D:\\A")], true)), /It's one of your saved games/);
  assert.match(text(copiesHtml([at("D:\\A", true)])), /It's one of your saved games/);
  assert.doesNotMatch(text(copiesHtml([at("D:\\A")], false)), /saved games/);
});
test("a folder that isn't there is said, and that the game is still in it", () => {
  assert.equal(leftText(["E:\\Backup"]), "Deleted here. It couldn't be deleted in E:\\Backup, so it's still there. Is that drive connected?");
});
test("a folder's name can't break the page", () => {
  for (const html of [copiesHtml([at("D:\\<img src=x>")]), leftText(["D:\\<img src=x>"])]) assert.doesNotMatch(html, /<img/);
});
