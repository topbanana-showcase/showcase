// What's new (ui/notes.js, ui/whats-new.js): node --test devtest/whats-new.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
const need = createRequire(import.meta.url), read = (f) => readFileSync(new URL("../" + f, import.meta.url), "utf8").replaceAll("\r\n", "\n");
const { Notes } = need("../ui/notes.js"), version = JSON.parse(read("app/tauri.conf.json")).version, KINDS = ["new", "changed", "fixed"];
const text = (html) => html.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").trim(), soon = () => new Promise((r) => setImmediate(r));
const FITS = 66; // letters of a line in the pop-up

// The page's own code, with the app stood in for. kept: what was seen last.
function app({ kept, build = "1000", ver = version, notes = Notes, setup = true, playing = false, focus = true, visible = true, footage = null, dialog = false, typing = false } = {}) {
  const w = { store: kept ? { "fr.newsSeen": JSON.stringify(kept) } : {}, shown: [], hash: "", playing, focus, visible, footage, dialog, typing, on: {}, at: 0 };
  const el = { classList: { add() {} }, addEventListener: (ev, f) => (w.on[ev] = f), getBoundingClientRect: () => ({ left: 100, right: 600, top: 100, bottom: 400 }), close: (v) => w.answer(v) };
  const state = { settings: { setup_done: setup }, status: { get game_running() { return w.playing; } } }; w.state = state;
  const src = read("ui/whats-new.js").replaceAll("!footage", "!footageNow()").replace("if (typeof module", "return WhatsNew; if (typeof module");
  w.it = new Function("T", "invoke", "Notes", "Seen", "document", "state", "footageNow", "$", "localStorage", "ask", "esc", "location", "Date", src)(
    { app: { getVersion: async () => ver } }, async (c) => ({ get_build: build })[c], notes, { now: () => w.visible },
    { hasFocus: () => w.focus, get activeElement() { return { matches: () => w.typing }; } }, state, () => w.footage,
    (s) => (s === "dialog.ask[open]" ? el : w.dialog ? {} : null), { getItem: (k) => w.store[k] ?? null, setItem: (k, v) => (w.store[k] = v) },
    (html) => { w.shown.push(text(html)); return new Promise((r) => (w.answer = (v) => r(v || null))); }, (s) => String(s), { set hash(h) { w.hash = h; } }, class extends Date { static now() { return w.at; } });
  w.close = async (v) => { w.answer(v); await soon(); };
  w.seen = () => JSON.parse(w.store["fr.newsSeen"] ?? "null");
  return w;
}
const started = async (o) => { const w = app(o); await w.it.start(); return w; };
const OLD = { version: "0.4.1", build: 57 };

test("the version that is built has notes, and they fit", () => {
  assert.equal(Notes[0].version, version, "a new version needs an entry on top of ui/notes.js");
  // Written before the build is made, it has the number that one will get. It may
  // stay behind: a build without notes shows nothing.
  const made = Number(read("app/build-number.txt")); assert.ok(Notes[0].build <= made + 1, `the next build is ${made + 1}, not ${Notes[0].build}`);
  const { order, lines } = app().it;
  Notes.forEach((x, i) => {
    const at = `${x.version} ${x.build ?? ""}`;
    if (i) assert.ok(order(Notes[i - 1], x) > 0, `${at}: newest first`);
    assert.match(x.date, /^\d{4}-\d\d-\d\d$/, at); assert.ok(KINDS.some((k) => x[k]?.length), `${at}: nothing in it`);
    assert.deepEqual(Object.keys(x).filter((k) => !["version", "build", "date", "big", "note", ...KINDS].includes(k)), [], at);
    if (x.big) assert.ok(x.big.length > 0 && x.big.length <= 5, `${at}: 1 to 5 big things`);
    // The very first version is never news to anyone.
    if (i < Notes.length - 1) for (const l of lines([x])) assert.ok(l.length <= FITS, `${at}: too long for the pop-up (${l.length}, at most ${FITS}): ${l}`);
    for (const l of [...(x.big || []), ...KINDS.flatMap((k) => x[k] || []), x.note || "Ok."]) { assert.doesNotMatch(l, /[–—<>]|\b[0-9a-f]{7}\b|https?:|your friend/, l); assert.match(l, /^["A-Z].*[.!?]$/, l); }
  });
});
test("after an update it shows, says what changed, and closing it any way is for good", async () => {
  for (const how of ["", "more", "beside"]) {
    const w = await started({ kept: OLD });
    assert.equal(w.shown.length, 1); assert.match(w.shown[0], new RegExp(`^What's new Version ${version}, build 1000 .* Got it See more$`));
    await w.it.look(); assert.equal(w.shown.length, 1, "not twice while it's open"); assert.deepEqual(w.seen(), OLD, "not seen before it's closed");
    if (how === "beside") { w.at = 5000; w.on.pointerdown({ clientX: 300, clientY: 200 }); await soon(); assert.deepEqual(w.seen(), OLD, "a click in it"); w.on.pointerdown({ clientX: 20, clientY: 200 }); await soon(); } else await w.close(how);
    assert.deepEqual(w.seen(), { version, build: 1000 }); assert.equal(w.hash, how === "more" ? "#/settings/new" : "");
    await w.it.look(); assert.equal(w.shown.length, 1);
    assert.equal((await started({ kept: w.seen() })).shown.length, 0, "nor at the next start");
  }
});
test("the click that brought the window up doesn't close it", async () => {
  const w = await started({ kept: OLD }); w.at = 300; w.on.pointerdown({ clientX: 20, clientY: 20 }); await soon();
  assert.deepEqual(w.seen(), OLD);
});
test("a fresh install, the same build and an older one show nothing", async () => {
  const fresh = await started({ setup: false }); assert.equal(fresh.shown.length, 0); assert.deepEqual(fresh.seen(), { version, build: 1000 });
  fresh.state.settings.setup_done = true; await fresh.it.look(); assert.equal(fresh.shown.length, 0, "nor after the welcome");
  assert.equal((await started({ kept: { version, build: 1000 } })).shown.length, 0);
  const back = await started({ kept: { version, build: 1000 }, build: "900" }); assert.equal(back.shown.length, 0); assert.equal(back.seen().build, 1000);
  assert.equal((await started({ kept: { version: "0.10.0", build: 5 } })).shown.length, 0, "0.4 is older than 0.10");
});
test("someone who had the app before the pop-up existed gets it once", async () => {
  // Whatever number their copy showed: none was kept then.
  const w = await started({ build: "63" }); assert.equal(w.shown.length, 1); await w.close(""); await w.it.look(); assert.equal(w.shown.length, 1);
});
test("a copy without a build number is as new as its notes", async () => {
  const w = await started({ kept: OLD, build: "" }); assert.equal(w.shown.length, 1); await w.close("");
  assert.deepEqual(w.seen(), { version, build: Notes[0].build }); assert.equal((await started({ kept: w.seen(), build: "" })).shown.length, 0);
});
test("it waits for the game, a video, a dialog, typing, and for someone to look", async () => {
  for (const [k, busy] of [["playing", true], ["footage", {}], ["dialog", true], ["typing", true], ["focus", false], ["visible", false]]) {
    const w = await started({ kept: OLD, [k]: busy }); await w.it.look(); assert.equal(w.shown.length, 0, k); assert.deepEqual(w.seen(), OLD, k);
    w[k] = typeof busy === "boolean" ? !busy : null; w.it.look(); assert.equal(w.shown.length, 1, `${k}: then after it`);
  }
  // What it looks for is what the app has: its players, its dialogs, the welcome.
  assert.match(read("ui/whats-new.js"), /dialog\[open\], \[aria-modal=true\], #status-pop:not\(\[hidden\]\), \.se-diff/);
  for (const f of ["player.js", "showcase.js"]) assert.match(read("ui/" + f), /"aria-modal", "true"/); assert.match(read("ui/settings.js"), /class="se-first" role="dialog" aria-modal="true"/);
  assert.match(read("ui/app.js"), /listen\("status", .*if \(Seen\.now\(\)\) \{.* WhatsNew\.look\(\); \}/);
});
const N = (version, build, big, more) => ({ version, build, date: "2026-01-01", big, new: ["All."], ...more });
test("skipped versions: the big things of each, five at most", () => {
  const { missed, lines } = app().it, all = [N("0.6.0", 30, ["f1", "f2", "f3", "f4"]), N("0.5.0", 20, ["e1", "e2", "e3"]), N("0.4.1", 10, ["d1", "d2"])];
  const at = (last, list = all) => lines(missed({ version: list[0].version, build: list[0].build }, last, list));
  assert.deepEqual(at({ version: "0.5.0", build: 20 }), ["f1", "f2", "f3", "f4"]);
  assert.deepEqual(at({ version: "0.4.1", build: 10 }), ["f1", "f2", "f3", "e1", "e2"]);
  assert.deepEqual(at({ version: "0.3.0", build: 0 }), ["f1", "f2", "e1", "e2", "d1"]);
  // A small update has only its own lines, and gives way to a big one.
  const small = N("0.6.0", 31, undefined, { new: undefined, changed: ["c"], fixed: ["x", "y"] });
  assert.deepEqual(at({ version: "0.6.0", build: 30 }, [small, ...all]), ["c", "x", "y"]);
  assert.deepEqual(at({ version: "0.5.0", build: 20 }, [small, ...all]), ["f1", "f2", "f3", "f4"]);
});
test("a version tells what the builds before it brought, so those go", () => {
  const { missed, told } = app().it, all = [N("0.5.0", 21), N("0.5.0", 20), N("0.4.1", 15), N("0.4.1", 12), N("0.4.1", 10), N("0.3.0")], builds = (l) => l.map((n) => n.build);
  assert.deepEqual(builds(told(all)), [21, 20, 10, undefined]);
  assert.deepEqual(builds(missed(all[0], all[4], all)), [21, 20]);
  assert.deepEqual(builds(missed(all[2], all[4], all.slice(2))), [15, 12]);
});
// What the first entry of a version is short of. The builds of the version before
// it, after its first, went out to nobody and are left out from then on (`told`).
const short = (all) => all.flatMap((n, i) => {
  const was = all[i + 1]?.version; if (!was || was === n.version) return [];
  const gone = all.filter((x) => x.version === was).slice(0, -1);
  return ["big", ...KINDS.filter((k) => gone.some((x) => x[k]?.length))].filter((k) => !n[k]?.length).map((k) => `${n.version} needs "${k}"`);
});
test("a new version's first entry tells all since the last published one", () => {
  assert.deepEqual(short(Notes), [], "see the top of ui/notes.js");
  const next = (more) => short([{ version: "9.0.0", build: 999, date: "2026-01-01", ...more }, N("0.4.1", 12, undefined, { fixed: ["x"] }), N("0.4.1", 11, undefined, { changed: ["c"] }), N("0.4.1", 10, ["d"])]);
  assert.deepEqual(next({ fixed: ["One."] }), ['9.0.0 needs "big"', '9.0.0 needs "new"', '9.0.0 needs "changed"']);
  assert.deepEqual(next({ big: ["B."], new: ["N."], changed: ["C."], fixed: ["F."] }), []);
  // The next version made of today's notes, told as if it was one more build.
  assert.ok(short([{ version: "9.0.0", build: 999, fixed: ["One."] }, ...Notes]).length);
});
test("the version stands at the top, beside the name", () => {
  assert.match(read("ui/index.html"), /<b>Showcase<\/b><\/span><small id="version"><\/small>/); assert.match(read("ui/app.js"), /getVersion\(\).*\$\("#version"\)\.textContent = "Version " \+ v/);
});
test("the page has every version, newest first, with all of it", () => {
  const { page } = app().it, t = text(page(Notes));
  assert.ok(t.startsWith(`Version ${version}`), t.slice(0, 40)); assert.match(t, /Version 0\.3\.0 Dec 24, 2026 New The first version\./);
  for (const k of KINDS) for (const l of Notes[0][k] || []) assert.ok(t.includes(l), l);
});
