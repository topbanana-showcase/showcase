// The menu of the right mouse button and of the arrow beside Copy for Discord (ui/menu.js).
import test from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
const { Menu } = createRequire(import.meta.url)("../ui/menu.js");

// What a right click on something opens: its lines, and what each of them did.
function on(kind, el, { saved = false, kept = false, live, clipping = null, gone = false, bytes = 1e9 } = {}) {
  const did = [], m = { at_ms: 5000, title: "x", saved }, s = { id: "g:1", kept, footage_bytes: gone ? 0 : bytes, footage_deleted: gone, moments: [m] }; let items;
  const menu = { innerHTML: "", style: {}, setAttribute() {}, showPopover() {}, hidePopover() {}, remove() {} }, page = { dataset: el.data, matches: () => !!el.strip, click: () => did.push("click"), getBoundingClientRect: () => ({ left: 0, top: 0 }) };
  Object.assign(globalThis, { innerWidth: 1000, innerHeight: 600, state: { sessions: [s], status: { live: live ? { id: "g:1" } : null }, clipping }, location: { hash: "" }, $: () => (el.x ? { click: () => did.push("asks"), remove() {} } : null), $$: () => [],
    document: { createElement: () => menu, body: { append() {} }, activeElement: null }, Home: { stop: () => did.push("stop") }, One: { open: (x) => did.push("one " + x.m.at_ms) }, BestMoments: { view: async () => ({}) },
    Picks: { save: async (id) => did.push("save " + id), make: (x, dc) => did.push(dc ? "copy" : "file") }, keepGame: (id, to) => did.push("keep " + to), deleteGame: (id) => did.push("delete " + id) });
  const hit = Menu.right({ clientX: 10, clientY: 10, target: { closest: (q) => (q.includes("data-hl") === (kind === "clip") ? page : null) } });
  const lines = [...menu.innerHTML.matchAll(/data-k="(\w+)" (disabled)?\s*><b>([^<]+)/g)].map((m) => m[3] + (m[2] ? " (off)" : ""));
  const press = async (k) => { did.length = 0; menu.onclick({ stopPropagation() {}, detail: 0, target: { closest: () => ({ dataset: { k } }) } }); await new Promise((r) => setImmediate(r)); return did.join(", ") || location.hash; };
  return { hit, lines, press };
}
test("a game: open, save, delete, and each does it", async () => {
  const g = on("game", { data: { game: "g:1" } }); assert.deepEqual(g.lines, ["Open", "Save game", "Delete"]);
  assert.deepEqual([await g.press("open"), await g.press("save"), await g.press("del")], ["#/game/g%3A1", "keep true", "delete g:1"]);
  assert.deepEqual(on("game", { data: { id: "g:1" } }, { kept: true }).lines, ["Open", "Remove from Saved", "Delete"]);
  assert.deepEqual(on("game", { data: { id: "g:1" } }, { live: true }).lines, ["Open"], "the one you're playing"); assert.deepEqual(on("game", { data: { id: "g:1" } }, { gone: true }).lines, ["Open", "Delete"], "no video to save");
});
test("a highlight: its game, saved, copied, as a file", async () => {
  const c = on("clip", { data: { goes: "g:1:5000" } }); assert.deepEqual(c.lines, ["Open it in its game", "Save highlight", "Copy for Discord", "Export"]);
  assert.deepEqual([await c.press("open"), await c.press("save"), await c.press("copy"), await c.press("file")], ["stop, one 5000", "save g:1", "copy", "file"]);
  assert.equal(await on("clip", { data: { hl: "g:1:5000" }, x: true }, { saved: true }).press("save"), "asks", "on Saved it asks first, as its X does");
  assert.deepEqual(on("clip", { data: { hl: "g:1:5000" } }, { clipping: {} }).lines.slice(2), ["Copy for Discord (off)", "Export (off)"]); assert.deepEqual(on("clip", { data: { hl: "g:1:5000" } }, { gone: true }).lines.slice(2), ["Copy for Discord (off)", "Export (off)"]);
  const s = on("clip", { data: { to: "g:1:5000" }, strip: true }); assert.equal(s.lines[0], "Play it"); assert.equal(await s.press("open"), "click");
});
test("one that isn't there any more, or anything else: no menu", () => {
  assert.equal(on("clip", { data: { hl: "g:1:7" } }).hit, false); assert.equal(on("game", { data: { id: "other" } }).hit, false); assert.equal(Menu.right({ target: { closest: () => null } }), false);
});
