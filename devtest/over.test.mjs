// Back, Escape, Forward and links in any order (ui/over.js), with a made-up history:
// what was asked for gets there only when the test says so, like on a busy PC.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const src = readFileSync(new URL("../ui/over.js", import.meta.url), "utf8"), HOME = "#/", PAGE = "#/highlights", OTHER = "#/games";
// queue: a second Back waits for the first one (true), or takes its place and counts
// from where that one was going (false). Either way Forward does nothing on the last
// step, also while a Back is under way: tried in the browser.
function app(queue) {
  let list = [HOME, PAGE].map((hash, i) => ({ key: "k" + i, hash, state: null })), at = 1, n = 9, asked = [], open = false;
  const place = (e, i) => ({ key: e.key, index: i }), went = (was) => { if (list[at].hash !== was) open = false; Over.moved(); };
  const put = (hash, state, swap) => { const was = list[at].hash; if (!swap) list = list.slice(0, ++at); list[at] = { key: "k" + n++, hash, state }; if (hash !== was) went(was); };
  const history = { get state() { return list[at].state; }, pushState: (s) => put(list[at].hash, s) }, location = { get hash() { return list[at].hash; }, set hash(h) { if (h !== list[at].hash) put(h, null); }, replace: (h) => put(h, null, true) };
  const ask = (key, end = () => {}) => { const old = queue ? [] : asked; asked = [...(queue ? asked : []), { key, end }]; for (const a of old) a.end(); };
  const never = { then() {} }, navigation = { get currentEntry() { return place(list[at], at); }, entries: () => list.map(place), traverseTo(key) { let end; ask(key, () => end?.()); return { committed: never, finished: { then: (f) => (end = f) } }; } };
  const Over = new Function("history", "location", "navigation", "module", src + "; return Over;")(history, location, navigation, {});
  const heading = () => (asked.length ? list.findIndex((e) => e.key === asked.at(-1).key) : at), step = (d) => { const e = list[at + d] && list[heading() + d]; if (e) ask(e.key); };
  const close = () => { if (open) { Over.closed(); open = false; } }, click = (hash) => { let stopped = false; Over.link({ target: { closest: () => ({ hash }) }, preventDefault: () => (stopped = true) }); if (!stopped) location.hash = hash; };
  const arrive = () => { const a = asked.shift(); if (!a) return; const i = list.findIndex((e) => e.key === a.key), was = list[at].hash; if (i >= 0 && i !== at) { at = i; went(was); } a.end(); };
  const does = { open: () => { if (!open && list[at].hash === PAGE) { open = true; Over.open(close); } }, escape: close, back: () => step(-1), forward: () => step(1), link: () => click(OTHER), full: () => open && Over.go(OTHER), next: () => { Over.swap(OTHER); open = false; }, code: () => { if (!open) location.hash = OTHER; }, same: () => click(PAGE), arrive };
  return { do: (...l) => l.forEach((x) => does[x]()), calm() { for (let i = 0; asked.length && i < 20; i++) arrive(); assert.ok(!asked.length, "it never comes to rest"); }, get is() { return `${list[at].hash}${open ? " open" : ""}`; }, get over() { return !!list[at].state?.over; }, get behind() { return list.slice(0, at).filter((e) => e.state?.over).length; }, get open() { return open; } };
}
const after = (queue, ...l) => { const a = app(queue); a.do(...l); a.calm(); return a; };

for (const queue of [false, true]) {
  const how = queue ? "one after the other" : "the last one counts";
  test(`what a quick player presses ends where it should (${how})`, () => {
    const ends = (where, ...l) => assert.equal(after(queue, ...l).is, where, l.join(", "));
    ends(PAGE, "open", "back"); ends(HOME, "open", "back", "back"); ends(PAGE, "open", "escape"); ends(HOME, "open", "escape", "back");
    ends(PAGE, "open", "back", "escape"); // both of them only close it
    ends(PAGE + " open", "open", "escape", "open"); ends(PAGE, "open", "escape", "open", "arrive", "back");
    ends(PAGE, "open", "back", "forward"); ends(PAGE, "open", "back", "arrive", "forward"); ends(HOME, "open", "back", "arrive", "forward", "arrive", "arrive", "back");
    // A page the app sets by itself, like a click on a game: not lost while it still goes back.
    ends(OTHER, "open", "escape", "code"); ends(PAGE, "open", "escape", "code", "arrive", "back"); ends(HOME, "open", "escape", "code", "back", "back");
    // Next into another game takes the place of this one, also with its stats open or just closed.
    for (const l of [[], ["open"], ["open", "escape"], ["open", "back"], ["open", "arrive"], ["open", "escape", "arrive"]]) { ends(OTHER, ...l, "next"); ends(HOME, ...l, "next", "arrive", "arrive", "arrive", "back"); }
    ends(OTHER, "open", "link"); ends(OTHER, "open", "full"); ends(OTHER, "open", "escape", "link"); ends(PAGE, "open", "same"); ends(PAGE, "open", "full", "back"); ends(PAGE, "open", "escape", "link", "arrive", "back");
  });
  // Every order of five, and it is never on a place with nothing over the page, or
  // open without one, and there are no such places behind it.
  test(`no order of events leaves an empty step (${how})`, () => {
    const all = ["open", "escape", "back", "forward", "link", "full", "same", "code", "next", "arrive"]; let n = 0;
    const walk = (l) => { if (l.length === 5) { const a = after(queue, "open", ...l), said = `open, ${l.join(", ")}: ${a.is}`; n++; assert.equal(a.over, a.open, said); assert.equal(a.behind, 0, said); return; } for (const x of all) walk([...l, x]); };
    walk([]); assert.equal(n, 10 ** 5);
  });
}
