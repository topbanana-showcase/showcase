// What's new (ui/notes.js, ui/whats-new.js): node --test devtest/whats-new.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
const need = createRequire(import.meta.url), read = (f) => readFileSync(new URL("../" + f, import.meta.url), "utf8").replaceAll("\r\n", "\n");
const { Notes } = need("../ui/notes.js"), version = JSON.parse(read("app/tauri.conf.json")).version, KINDS = ["new", "changed", "fixed"];
const text = (html) => html.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").trim(), soon = () => new Promise((r) => setImmediate(r));
const FITS = 66; // letters of a line in the pop-up

// The page's own code, with the app stood in for. kept: what was seen last. way: where the
// highlights are (ui/moments.js). notes: what there is to tell.
function app({ kept, build = "1000", ver = version, notes = Notes, setup = true, playing = false, focus = true, visible = true, footage = null, dialog = false, typing = false, way = "apart", sessions = [], art = {} } = {}) {
  const w = { store: { ...(kept && { "fr.newsSeen": JSON.stringify(kept) }), "fr.way": way }, shown: [], hash: "", playing, focus, visible, footage, dialog, typing, on: {}, at: 0 };
  const el = { classList: { add() {} }, addEventListener: (ev, f) => (w.on[ev] = f), getBoundingClientRect: () => ({ left: 100, right: 600, top: 100, bottom: 400 }), close: (v) => w.answer(v) };
  // The one with steps writes itself again at each of them. press: its button with that name.
  const box = { set innerHTML(h) { w.steps.push(text(h)); w.html = h; }, close: (v) => w.answer(v) }; w.steps = []; w.press = (t) => w.buttons.find((b) => b.t === t).onclick();
  const state = { settings: { setup_done: setup }, sessions, mapArt: art, status: { get game_running() { return w.playing; } } }; w.state = state;
  const src = read("ui/whats-new.js").replaceAll("!footage", "!footageNow()").replace("if (typeof module", "return WhatsNew; if (typeof module");
  const store = { getItem: (k) => w.store[k] ?? null, setItem: (k, v) => (w.store[k] = v) }, BestMoments = new Function("localStorage", "state", read("ui/moments.js").replace("if (typeof module", "return BestMoments; if (typeof module"))(store, state); BestMoments.pictures = () => {};
  w.it = new Function("BestMoments", "$$", "MutationObserver", "mapVars", "mapLook", "Game", "T", "invoke", "Notes", "Seen", "document", "state", "footageNow", "$", "localStorage", "ask", "esc", "location", "Date", src)(BestMoments, (s) => (s === "button" ? (w.buttons = [...w.html.matchAll(/<button([^>]*)>([^<]*)</g)].map((b) => ({ t: b[2], value: /value="([^"]*)"/.exec(b[1])?.[1] ?? "", dataset: { go: /data-go="([^"]*)"/.exec(b[1])?.[1] } }))) : []), class { observe() {} disconnect() {} }, () => "", () => ({}), { nameOf: (s) => s.map },
    { app: { getVersion: async () => ver } }, async (c) => ({ get_build: build })[c], notes, { now: () => w.visible },
    { hasFocus: () => w.focus, get activeElement() { return { matches: () => w.typing }; } }, state, () => w.footage,
    (s, at) => (s === "dialog.ask[open]" ? el : s === "dialog.wn" ? box : at === box ? { focus() {} } : w.dialog ? {} : null), store,
    (html) => { w.shown.push(text(html)); w.html = html; return new Promise((r) => (w.answer = (v) => r(v || null))); }, (s) => String(s), { get hash() { return w.hash; }, set hash(h) { w.hash = h; } }, class extends Date { static now() { return w.at; } });
  w.close = async (v) => { w.answer(v); await soon(); };
  w.seen = () => JSON.parse(w.store["fr.newsSeen"] ?? "null");
  return w;
}
const started = async (o) => { const w = app(o); await w.it.start(); return w; };
const OLD = { version: "0.4.1", build: 57 };

test("what isn't news has a box of its own, in the pop-up and on the page", () => {
  const { popup, page, tip, EFFECTS } = app().it, l = Object.assign(["One."], { tip: EFFECTS });
  assert.match(popup({ version: "1.0.0" }, l), /<\/ul><aside class="wn-tip"><i class="wn-hud".*<h3>Your stats come out best with in-game Effects on Low<\/h3>/); assert.doesNotMatch(popup({ version: "1.0.0" }, ["One."]), /wn-tip/); assert.equal(tip(undefined), "");
  assert.equal(page([{ version: "1.0.0", date: "2026-12-29", tip: "effects", new: ["One."] }]).split("wn-tip").length, 2);
});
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
    assert.deepEqual(Object.keys(x).filter((k) => !["version", "build", "date", "big", "note", "tip", "move", ...KINDS].includes(k)), [], at);
    if (x.big) assert.ok(x.big.length > 0 && x.big.length <= 5, `${at}: 1 to 5 big things`);
    // The very first version is never news to anyone.
    if (i < Notes.length - 1) for (const l of lines([x])) assert.ok(l.length <= FITS, `${at}: too long for the pop-up (${l.length}, at most ${FITS}): ${l}`);
    for (const l of [...(x.big || []), ...KINDS.flatMap((k) => x[k] || []), x.note || "Ok."]) { assert.doesNotMatch(l, /[–—<>]|\b[0-9a-f]{7}\b|https?:|your friend/, l); assert.match(l, /^["A-Z].*[.!?]$/, l); }
  });
});
test("after an update it shows, says what changed, and closing it any way is for good", async () => {
  for (const way of ["apart", "under"]) for (const how of ["", "more", "beside"]) {
    const w = await started({ kept: OLD, way });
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
  assert.match(read("ui/settings.js"), /class="se-first" role="dialog" aria-modal="true"/);
  assert.match(read("ui/app.js"), /listen\("status", .*if \(Seen\.now\(\)\) \{.* WhatsNew\.look\(\); Updates\.look\(\); \}/);
});
// ---- what moved, a step at a time: in the same pop-up, large, for those who knew the Highlights tab ----
const at = Date.now(), mom = (title, score, more) => ({ title, score, watch: true, at_ms: score, ...more }), played = (map, ago, ...moments) => ({ id: map, map, started_ms: at - ago * 36e5, moments });
const GAMES = [played("Kyoto", 1, mom("Only one", 90)), played("Seoul", 30, mom("Best", 80), mom("Fourth", 10), mom("Third", 20), mom("Second", 50), mom("Not this", 99, { vote: -1 }))], big = (o) => started({ way: "under", sessions: GAMES, ...o });
const BIG = /^What's new in [^ ]+ ✕ Before: two tabs .* Highlights moved into Games All highlights .* Next$/, SMALL = /^What's new Version [^ ]+, build \d+ /;
test("what moved comes a step at a time, once: Next, Back, and closing it on any step is for good", async () => {
  for (const way of ["under", "beside"]) for (const how of ["Got it", "See more", "✕", "Esc"]) {
    const w = await big({ kept: OLD, way }); assert.equal(w.shown.length, 1); assert.match(w.shown[0], BIG);
    if (how !== "✕") { w.press("Next"); assert.match(w.steps.at(-1), /Game and highlights on one page .* Back Next$/); w.press("Back"); assert.match(w.steps.at(-1), BIG); for (let i = 0; i < 3; i++) w.press("Next"); assert.match(w.steps.at(-1), /Saved has its own page .* Back Next$/); w.press("Next"); assert.match(w.steps.at(-1), /Your stats come out best with in-game Effects on Low .*slanted.* See more Back Got it$/); assert.equal(w.steps.length, 6); }
    await w.it.look(); assert.equal(w.shown.length, 1, "not twice while it's open"); assert.deepEqual(w.seen(), OLD);
    if (how === "Esc") await w.close(""); else { w.press(how); await soon(); } assert.equal(w.hash, how === "See more" ? "#/settings/new" : "");
    await w.it.look(); assert.equal(w.shown.length, 1); assert.deepEqual(w.seen(), { version, build: 1000 });
    const next = app({ way, sessions: GAMES }); next.store = w.store; await next.it.start(); await next.it.look(); assert.equal(next.shown.length, 0, "nor at the next start");
  }
  assert.equal((await big({ kept: { version, build: 1000 } })).shown.length, 0, "nothing new");
});
test("every step has its words, says why, and shows nobody else's games: one highlight is enough for all of them", async () => {
  for (const sessions of [GAMES, [GAMES[0]]]) { const w = await big({ kept: OLD, sessions }), all = [w.shown[0]]; for (let i = 0; i < 3; i++) { w.press("Next"); all.push(w.steps.at(-1)); }
    all.forEach((t) => { assert.match(t, /used to/); assert.doesNotMatch(t, /undefined|null|NaN|[–—]/); assert.match(t, sessions.length > 1 ? /Best/ : /Only one/); });
    assert.equal(all[2].split("Feed ")[1].split(" The montage has")[0], sessions.length > 1 ? "Best Second Third Only one Fourth" : "Only one", "each once"); }
});
test("who skipped that version gets the steps too, and nobody after it", async () => {
  const notes = [{ version: "2.0.0", build: 5, move: true, big: ["Moved.", "Two.", "Three."] }, { version: "1.0.0", build: 4, big: ["Old."] }], o = { kept: { version: "1.0.0", build: 4 }, ver: "2.0.0", build: "5", notes };
  assert.match((await big(o)).shown[0], BIG); assert.match((await big({ ...o, sessions: [] })).shown[0], /Moved\. Two\. Three\. Got it See more$/);
  assert.match((await big({ ...o, notes: [{ version: "2.0.1", build: 6, big: ["Next."] }, notes[0], notes[1]], ver: "2.0.1", build: "6" })).shown[0], BIG, "also for who skipped that version");
  assert.match((await big({ ...o, notes: [{ version: "2.0.1", build: 6, big: ["Next."] }, ...notes], ver: "2.0.1", build: "6", kept: { version: "2.0.0", build: 5 } })).shown[0], SMALL, "and not after it");
});
test("it shows both ways with a game of your own: the last one with three highlights, best first", async () => {
  const w = await big({ kept: OLD }), l = "Best Second Third "; assert.ok(w.shown[0].includes(`Before: two tabs Now: one tab Home Games Highlights Progress Seoul Home Games Highlights Progress Only one ${l}Home Games Saved Progress Seoul ${l}`), w.shown[0]); assert.doesNotMatch(w.shown[0], /Not this|Fourth|[–—]/);
  assert.match((await big({ kept: OLD, sessions: [GAMES[0]] })).shown[0], /Kyoto Only one/, "none has three: one with fewer");
  assert.match((await big({ kept: OLD, sessions: [{ ...GAMES[1], reading: true }, GAMES[0]] })).shown[0], /Kyoto Only one/);
});
test("the old tab in it is as full as it was: those of all games, 16 at most, and all three of the game among them", async () => {
  const many = Array.from({ length: 9 }, (_, i) => ({ ...GAMES[0], id: "x" + i, moments: [1, 2].map((n) => ({ ...GAMES[0].moments[0], at_ms: n * 1000, title: "Other" })) }));
  const w = await big({ kept: OLD, sessions: [...many, ...GAMES] }), was = w.shown[0].split("Home Games Highlights Progress ").at(-1).split(" Home Games Saved")[0].split(" "); assert.equal(was.length, 16); assert.equal(was.filter((t) => t === "Other").length, 13); assert.deepEqual(was.filter((t) => t !== "Other"), ["Best", "Second", "Third"]);
});
test("someone new never sees it, nor after the welcome, nor with their first highlights", async () => {
  const w = await big({ setup: false, sessions: [] }); assert.equal(w.shown.length, 0); w.state.settings.setup_done = true; w.state.sessions = GAMES; await w.it.look(); assert.equal(w.shown.length, 0);
  const again = app({ way: "under", sessions: GAMES }); again.store = w.store; await again.it.start(); assert.equal(again.shown.length, 0);
});
test("without a highlight there is nothing to show, and on the old pages nothing moved: the small one", async () => {
  for (const o of [{ sessions: [played("Kyoto", 1)] }, { way: "apart" }]) { const w = await big({ kept: OLD, ...o }); assert.equal(w.shown.length, 1); assert.match(w.shown[0], SMALL); await w.close(""); await w.it.look(); assert.equal(w.shown.length, 1); }
});
test("the large one waits for the game, a video, a dialog, typing, for someone to look, and for the games to load", async () => {
  for (const [k, busy] of [["playing", true], ["footage", {}], ["dialog", true], ["typing", true], ["focus", false], ["visible", false]]) {
    const w = await big({ kept: OLD, [k]: busy }); assert.equal(w.shown.length, 0, k); assert.deepEqual(w.seen(), OLD, k); w[k] = typeof busy === "boolean" ? !busy : null; w.it.look(); assert.match(w.shown[0], BIG, k);
  }
  const w = await big({ kept: OLD, sessions: null, art: null }); assert.equal(w.shown.length, 0); w.state.sessions = GAMES; w.state.mapArt = {}; w.it.look(); assert.match(w.shown[0], BIG);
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
// 0.6.3 went out as a small version of its own, build 86. Our builds 81 to 85 had the same number, and the page showed 81.
test("the page tells of 0.6.3 what went out as 0.6.3", () => {
  const { told, missed } = app().it, of = (l) => l.filter((n) => n.version === "0.6.3").map((n) => n.build);
  assert.deepEqual(of(told(Notes)), [86]); assert.deepEqual(of(missed({ version, build: 1000 }, { version: "0.6.2", build: 76 }, Notes)), [86]);
  for (const build of [84, 86]) assert.deepEqual(of(missed({ version, build: 1000 }, { version: "0.6.3", build }, Notes)), [], `from build ${build}`);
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
// The owner, 28 December: "at first, I'd like a big pop-up that says, hey, new version is available".
function news({ u, seen, playing = false, free = true, on = true } = {}) {
  const w = { store: seen ? { "fr.newVersion": seen } : {}, shown: [], calls: [], free }, state = { settings: { auto_update: on }, status: { game_running: playing } }; w.state = state;
  const el = { close: (v) => w.answer(v) }, src = read("ui/updates.js").replace("if (typeof module", "return Updates; if (typeof module");
  w.it = new Function("invoke", "state", "WhatsNew", "localStorage", "$", "esc", "toast", "document", src)(async (c) => { w.calls.push(c); }, state,
    { free: () => w.free && !state.status.game_running, show: (html) => { w.shown.push(text(html)); return new Promise((r) => (w.answer = (v) => r(v || null))); } },
    { getItem: (k) => w.store[k] ?? null, setItem: (k, v) => (w.store[k] = v) }, () => el, String, () => {}, {});
  w.it.now = { now: "0.6.3", state: "ready", version: "0.7.0", asked: false, ...u };
  w.close = async (v) => { w.answer(v); await soon(); }; return w;
}
test("a new version shows big, once, with two choices", async () => {
  const w = news(); w.it.look(); w.it.look(); assert.equal(w.shown.length, 1);
  assert.equal(w.shown[0], "A new version is ready Version 0.7.0 Showcase closes for a few seconds to update. If you pick Not now, you'll find the update at the top of the window, and it installs automatically when you're not playing. Update now Not now");
  assert.deepEqual(w.store, {}, "not seen before it's closed"); await w.close("");
  assert.deepEqual(w.calls, [], "made small: nothing goes in"); w.it.look(); assert.equal(w.shown.length, 1); assert.equal(w.store["fr.newVersion"], "0.7.0");
  w.it.now = { ...w.it.now, version: "0.8.0" }; w.it.look(); assert.equal(w.shown.length, 2, "the next one shows again");
  await w.close("now"); assert.deepEqual(w.calls, ["install_update"]);
  const off = news({ on: false }); off.it.look(); assert.match(off.shown[0], /find the update at the top of the window\. Update now/);
});
test("it is there only when one is ready and nobody asked for it, and it waits for the game and all that is open", async () => {
  for (const u of [{ state: "idle" }, { state: "looking" }, { state: "newest" }, { asked: true }]) { const w = news({ u }); w.it.look(); assert.equal(w.shown.length, 0, JSON.stringify(u)); }
  const none = news(); none.it.now = null; none.it.look(); assert.equal(none.shown.length, 0);
  const old = news({ seen: "0.7.0" }); old.it.look(); assert.equal(old.shown.length, 0);
  const w = news({ free: false }); w.it.look(); assert.equal(w.shown.length, 0); w.free = true; w.state.status.game_running = true; w.it.look(); assert.equal(w.shown.length, 0);
  // THE FINALS starts while it's open: gone, and there again after the game.
  w.state.status.game_running = false; w.it.look(); assert.equal(w.shown.length, 1); w.state.status.game_running = true; w.it.look(); await soon(); assert.deepEqual([w.store, w.calls], [{}, []]);
  w.it.look(); assert.equal(w.shown.length, 1); w.state.status.game_running = false; w.it.look(); assert.equal(w.shown.length, 2);
});
// The owner, 29 December: "I don't want it to be constantly popping up with that for the user who rolled it back intentionally."
test("who went back is never asked big, for no version: the sign at the top and Settings stay", () => {
  for (const version of ["0.6.4", "0.6.5", "0.7.0"]) { const w = news({ u: { left: "0.6.4", version } }); for (let i = 0; i < 5; i++) w.it.look(); assert.equal(w.shown.length, 0, version); assert.deepEqual(w.calls, []); assert.match(text(w.it.sign(w.it.now, true, false)), /is ready\s*Update now/); }
  const w = news({ u: { left: null } }); w.it.look(); assert.equal(w.shown.length, 1, "updated again: as for everyone");
});
test("both pop-ups are the same one, and a click on its way doesn't answer either", async () => {
  const w = await started({ kept: OLD }); let stopped = 0; const e = { preventDefault() {}, stopPropagation: () => stopped++ };
  w.at = 300; w.on.click(e); assert.equal(stopped, 1); w.at = 5000; w.on.click(e); assert.equal(stopped, 1);
  assert.equal(typeof w.it.show, "function"); assert.equal(typeof w.it.free, "function");
});
test("the version stands at the top, beside the name", () => {
  assert.match(read("ui/index.html"), /<b>Showcase<\/b><\/span><small id="version"><\/small>/); assert.match(read("ui/app.js"), /getVersion\(\).*\$\("#version"\)\.textContent = "Version " \+ v/);
});
test("the page has every version, newest first, with all of it", () => {
  const { page } = app().it, t = text(page(Notes));
  assert.ok(t.startsWith(`Version ${version}`), t.slice(0, 40)); assert.match(t, /Version 0\.3\.0 Dec 24, 2026 New The first version\./);
  for (const k of KINDS) for (const l of Notes[0][k] || []) assert.ok(t.includes(l), l);
});
