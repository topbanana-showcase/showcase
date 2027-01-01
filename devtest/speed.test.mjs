// What keeps the pages light, and clicks in order (ui/app.js and the pages it
// calls): node --test devtest/speed.test.mjs
import { test, beforeEach } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
const read = (f) => readFileSync(new URL("../" + f, import.meta.url), "utf8").replace(/\r\n/g, "\n"), app = read("ui/app.js"), need = createRequire(import.meta.url);
const take = (re, src = app) => { const m = re.exec(src); assert.ok(m, String(re)); return m[0]; };
class Page extends EventTarget { hidden = false; front = true; hasFocus() { return this.front; } classes = new Set(); documentElement = { classList: { toggle: (c, on) => (on ? this.classes.add(c) : this.classes.delete(c)) } }; }
let page, win, Seen;
beforeEach(() => { page = new Page(); win = new EventTarget(); Seen = new Function("document", "window", take(/^const Seen = [^]*?^\}\)\(\);/m) + "\nreturn Seen;")(page, win); });

test("the page knows it isn't seen from Windows or from the app, and hears of a change once", () => {
  const heard = []; page.addEventListener("seen", () => heard.push(Seen.now()));
  Seen.tell(true); assert.deepEqual(heard, []);
  Seen.tell(false); page.hidden = true; page.dispatchEvent(new Event("visibilitychange")); Seen.tell(false); // both say it
  assert.deepEqual(heard, [false]); assert.ok(page.classes.has("unseen"));
  Seen.tell(true); assert.deepEqual(heard, [false]); // Windows still says hidden
  page.hidden = false; page.dispatchEvent(new Event("visibilitychange")); assert.deepEqual(heard, [false, true]); assert.ok(!page.classes.has("unseen"));
});
test("a window in use is seen, even if the app's word got lost", () => {
  Seen.tell(false); assert.equal(Seen.now(), false);
  win.dispatchEvent(new Event("focus")); assert.equal(Seen.now(), true);
});
test("behind the running game nothing moves by itself, and it goes on in front or after the game", () => {
  const heard = [], put = (front) => { page.front = front; win.dispatchEvent(new Event(front ? "focus" : "blur")); }; page.addEventListener("seen", () => heard.push(Seen.rest()));
  put(false); assert.equal(Seen.rest(), false); // beside another program it plays on
  Seen.playing(true); assert.equal(Seen.rest(), true); assert.equal(Seen.now(), true); assert.ok(page.classes.has("unseen"));
  Seen.playing(true); assert.deepEqual(heard, [true]); // the app says it over and over
  put(true); assert.equal(Seen.rest(), false); assert.ok(!page.classes.has("unseen"));
  put(false); Seen.playing(false); assert.equal(Seen.rest(), false); assert.deepEqual(heard, [true, false, true, false]);
});
test("no page asks the browser alone whether it's hidden, and the app says it wherever that changes", () => {
  for (const f of ["home", "showcase", "mic", "compare", "reel", "clip", "picks", "settings"]) assert.doesNotMatch(read(`ui/${f}.js`), /document\.hidden|visibilitychange/, f);
  assert.equal(app.split("document.hidden").length, 3); // both in Seen
  assert.equal(read("app/src/main.rs").match(/^ +tell_seen\(/gm).length, 3);
});
test("a silent preview starts only under the mouse, with no match on, seen, and not with less motion", async () => {
  const made = [], el = {}, host = { isConnected: true, append() {} }; let busy = false, seen = true, calm = false;
  Object.assign(globalThis, { Home: { busy: () => busy }, Seen: { rest: () => !seen }, window: { matchMedia: () => ({ matches: calm }) }, fileSrc: (x) => x, invoke: async () => ({ chunks: [{ exists: true, start_ms: 0, end_ms: 1e5, path: "v.mp4" }] }),
    document: { createElement: () => { const v = { isConnected: true, play: async () => {}, load() {}, remove() { this.isConnected = false; }, removeAttribute() { this.src = null; }, classList: { add() {} } }; made.push(v); return v; } } });
  const { BestMoments } = need("../ui/moments.js"); BestMoments.hover(el, host, { m: { at_ms: 2e4, start_ms: 1e4, end_ms: 3e4 }, s: { id: "g" } });
  el.onmouseenter(); el.onmouseleave(); await nap(200); assert.equal(made.length, 0, "only passing over it");
  for (const no of [() => (busy = true), () => ((busy = false), (seen = false)), () => ((seen = true), (calm = true))]) { no(); el.onmouseenter(); await nap(200); assert.equal(made.length, 0); el.onmouseleave(); }
  calm = false; el.onmouseenter(); await nap(220); const v = made[0]; assert.deepEqual([v.muted, v.src], [true, "v.mp4"]);
  v.onloadedmetadata(); assert.equal(v.currentTime, 13); v.currentTime = 25; v.ontimeupdate(); assert.equal(v.currentTime, 13, "around again");
  busy = true; v.ontimeupdate(); assert.equal(v.isConnected, false, "a match begins: its video is let go");
});

// ---- commands that work beside the window ----
const sender = (send) => new Function("send", take(/^const IN_ORDER = [^]*?^\}/m) + "\nreturn { invoke, IN_ORDER };")(send);
const nap = (ms) => new Promise((ok) => setTimeout(ok, ms));
test("changes to a report reach the app in the order of the clicks, whatever each one takes", async () => {
  const done = [], took = [30, 1, 10];
  const { invoke } = sender(async (cmd, a) => { await nap(took[a.n]); done.push(a.n); if (a.n === 1) throw "no"; return a.n; });
  const all = await Promise.allSettled([invoke("keep_game", { n: 0 }), invoke("mark_moment", { n: 1 }), invoke("get_session", { n: 2 })]);
  assert.deepEqual(done, [0, 1, 2]); assert.deepEqual(all.map((x) => x.value ?? x.reason), [0, "no", 2]); // one refused doesn't stop the next
});
test("everything else goes out at once", async () => {
  const sent = [], { invoke } = sender((cmd) => { sent.push(cmd); return new Promise(() => {}); });
  invoke("get_session", {}); invoke("get_status"); invoke("make_clip"); await nap(0);
  assert.deepEqual(sent.sort(), ["get_session", "get_status", "make_clip"]);
});
test("every command that changes a report beside the window is one of those in order", () => {
  const { IN_ORDER } = sender(() => {}), rust = read("app/src/main.rs");
  const beside = new Set([...rust.matchAll(/^#\[tauri::command\(async\)\]\nfn (\w+)/gm)].map((m) => m[1]));
  for (const c of IN_ORDER) assert.ok(beside.has(c), c);
  for (const m of rust.matchAll(/^fn (\w+)\(state: State<AppState>[^]*?^\}/gm)) if (/edit_report\(|\.set_kept\(|\.mark_moment\(|\.delete\(/.test(m[0])) assert.ok(IN_ORDER.has(m[1]), m[1]);
});
test("a double click on Save game ends as it began, on the list and on the game's page", async () => {
  const button = (v) => ({ dataset: { keep: "g" }, v, getAttribute() { return String(this.v); }, setAttribute(k, x) { this.v = String(x); }, classList: { toggle() {} } });
  const said = [], keepGame = async (id, keep) => { said.push(keep); await nap(5); return true; }, no = async () => false, e = { stopPropagation() {} };
  const wire = (b, keep) => new Function("$$", "keepGame", take(/^function wireKeep[^]*?^\}/m) + "\nreturn wireKeep;")(() => [b], keep)({});
  const b = button("false"); wire(b, keepGame); await Promise.all([b.onclick(e), b.onclick(e)]);
  assert.deepEqual(said, [true, false]); assert.equal(b.v, "false");
  wire(b, no); await b.onclick(e); assert.equal(b.v, "false"); // refused: as it was
  const kb = button("false"), s = { id: "g", kept: false }, src = take(/^  if \(kb\) kb\.onclick = [^]*?^  \};/m); said.length = 0;
  const own = (keep) => new Function("kb", "s", "keepGame", "Game", src)(kb, s, keep, { keptBtn: (b, on) => { b.v = String(on); b.textContent = on ? "Saved" : "Save game"; } });
  own(keepGame); await Promise.all([kb.onclick(), kb.onclick()]); assert.deepEqual(said, [true, false]); assert.equal(s.kept, false); assert.equal(kb.textContent, "Save game");
  own(no); await kb.onclick(); assert.equal(s.kept, false); assert.equal(kb.v, "false");
});

// ---- long lists ----
test("days and times read as before, from one formatter each", () => {
  const when = new Function(take(/^function when[^]*?^\}/m) + "\nreturn when;")(), day = { weekday: "short", day: "numeric", month: "short" }, time = { hour: "numeric", minute: "2-digit" };
  for (const ms of [Date.UTC(2026, 11, 4, 0, 5), Date.UTC(2026, 6, 31, 12), Date.UTC(2025, 0, 1, 23, 59), 0]) { const d = new Date(ms); assert.deepEqual(when(ms), { day: d.toLocaleDateString(undefined, day), time: d.toLocaleTimeString(undefined, time) }); }
  assert.equal(when(Date.now()).day, "Today"); assert.equal(when(Date.now() - 864e5).day, "Yesterday");
  const one = when.day; when(1e12); assert.equal(when.day, one);
});
test("map names are measured together, after all were reset and before any is set", async () => {
  const log = [], plate = (wide) => { let size = "9px"; const style = { get fontSize() { return size; }, set fontSize(v) { log.push("w"); size = v; } }, b = { style, get scrollWidth() { log.push("r"); return wide; } }; return { clientWidth: 120, lastElementChild: b, style }; };
  const all = [plate(200), plate(80), plate(150)];
  Object.assign(globalThis, { $$: () => all, getComputedStyle: () => ({ paddingLeft: "10px", paddingRight: "10px", fontSize: "20px" }), document: { fonts: { ready: Promise.resolve() } } });
  const { Game } = need("../ui/game.js"); Game.fit({}); const once = log.join("");
  assert.match(once, /^w+r+w+$/); assert.deepEqual(all.map((m) => m.style.fontSize), ["10px", "", "13px"]);
  await nap(0); assert.equal(log.join(""), once + once); // again with the page's own letters
});
test("the videos' tags follow the status, from one look at the list", () => {
  const tag = (id) => ({ dataset: { id }, textContent: "", on: false, classList: { toggle(c, x) { this.on = x; } } }), tags = ["a", "b", "c", "gone"].map(tag);
  let reads = 0; const games = [{ id: "a" }, { id: "b" }, { id: "c", was_bytes: 5e9, footage_bytes: 1e9 }];
  Object.assign(globalThis, { $$: (q) => (q === ".vid-tag" ? tags : []), $: () => null, gb: (n) => n / 1e9 + " GB", state: { status: { game_running: true, shrinking: ["a", 40], to_shrink: ["a", "b"] }, get sessions() { reads++; return games; } } });
  const { Games } = need("../ui/games.js"); Games.queue();
  assert.deepEqual(tags.map((t) => t.textContent), ["compressing 40%", "to compress", "was 5 GB", ""]); assert.deepEqual(tags.map((t) => t.classList.on), [true, false, false, false]);
  assert.ok(reads <= 4, `${reads} looks`);
});
// Alt+F4, the taskbar and the tray's Quit left a replay playing, with its sound: only the X stopped it.
test("a replay stops with the window, however that was closed", () => {
  const rust = read("app/src/main.rs").replaceAll("\r\n", "\n"), away = /^fn put_away\([^]*?^}/m.exec(rust)[0];
  assert.match(away, /window\.hide\(\);[^]*SW_HIDE[^]*emit\("window-away", \(\)\)/);
  assert.equal(rust.match(/\.hide\(\)/g).length, 1); assert.equal(rust.match(/put_away\(app, /g).length, 2);
  assert.match(read("ui/app.js"), /listen\("window-away", \(\) => footage\?\.v\.pause\(\)\)/);
});
