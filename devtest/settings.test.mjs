// The Settings page (ui/settings.js): node --test devtest/settings.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { readFileSync } from "node:fs";
const require = createRequire(import.meta.url), ui = new URL("../ui/", import.meta.url);
const app = readFileSync(new URL("app.js", ui), "utf8").replaceAll("\r\n", "\n"), rust = readFileSync(new URL("../app/src/settings.rs", import.meta.url), "utf8").replaceAll("\r\n", "\n");
const line = (name) => new RegExp(`^const ${name} = .*$`, "m").exec(app)[0], when = /^function when[^]*?^}/m.exec(app)[0];
Object.assign(globalThis, new Function(`${["esc", "gb"].map(line).join("\n")}\n${when}\nreturn { esc, gb, when };`)());
const { Updates } = require("../ui/updates.js"); globalThis.Updates = Updates; globalThis.Marks = require("../ui/marks.js").Marks;
const P = require("../ui/settings.js");
const text = (html) => html.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").trim();

// The table of settings.rs, and what it makes of it.
const MBPS = Object.fromEntries([...rust.matchAll(/^    \((\d+), (\d+), \[(\d+), (\d+), (\d+)\]\),$/gm)].map((m) => [m[1] + "/" + m[2], m.slice(3).map(Number)]));
const way = (height, fps, quality) => {
  const at = (h, q) => MBPS[h + "/" + fps][["low", "medium", "high"].indexOf(q)], mbps = at(height, quality), rh = Math.max(1080, height), bits = Math.max(at(rh, "medium"), mbps);
  return { height, fps, quality, mbps, recorded: { height: rh, fps, bitrate: bits * 1e6 }, smaller: rh !== height || mbps < bits, gb_per_hour: (mbps + 0.16) * 0.45 };
};
const ALL = [720, 1080, 1440].flatMap((h) => [30, 60, 120].flatMap((f) => ["low", "medium", "high"].map((q) => way(h, f, q))));
const PROVEN = [way(1080, 30, "low"), way(1080, 30, "medium")];
const base = { player_name: "Ranger", record_audio: true, split_audio: true, mic_device: "", storage_cap_gb: 40, recordings_dir: "D:\\Videos", record_filter: "all", record_modes: ["Ranked"], shrink: "off", diagnostics_cap_gb: 3 };
const show = (tab, { now = way(1080, 30, "medium"), choices = PROVEN, s, ui: more, ...data } = {}) => { P.use({ s: { ...base, ...s }, rates: { choices, now, tracks: 0.1728, tracks_no_mic: 0.1296 }, ...data }, { tab, ...more }); return P.body(); };
const options = (html, f) => [...new RegExp(`<select data-f="${f}"[^]*?</select>`).exec(html)[0].matchAll(/<option value="([^"]*)" (selected)?>([^<]*)/g)].map((m) => [m[3], !!m[2]]);

test("the dropdowns offer only what the app says it can do", () => {
  const html = show("room");
  assert.deepEqual(options(html, "height"), [["1080p, 2.5 GB a game", true]]);
  assert.doesNotMatch(html, /Frame rate/, "one rate is no choice");
  assert.deepEqual(options(show("room", { choices: [...PROVEN, way(1080, 60, "medium")] }), "fps"), [["30 fps, 2.5 GB a game", true], ["60 fps, 3.7 GB a game", false]]);
  assert.deepEqual(options(html, "quality"), [["Low, 1.6 GB a game", false], ["Medium, 2.5 GB a game", true]]);
  assert.doesNotMatch(html, /720p|1440p|tested/);
});
test("every way to save, once proven, is offered with its own numbers", () => {
  assert.equal(Object.keys(MBPS).length, 9);
  for (const v of ALL) {
    const html = show("room", { now: v, choices: ALL }), t = text(html);
    assert.deepEqual(options(html, "height").map((o) => o[0].split(",")[0]), ["720p", "1080p", "1440p"]);
    // Smaller: but for its best moments, and the newest 3 games not at all.
    const small = ((v.mbps + 0.16) * 0.45 + 0.1728) / 3, less = v.smaller ? ((v.recorded.bitrate / 1e6 - v.mbps) * 0.45) / 3 : 0, gigs = small + 0.3 * less, full = small + less;
    const n = 40 < 3 * full ? Math.floor(40 / full) : 3 + Math.floor((40 - 3 * full) / gigs);
    assert.equal(options(html, "quality").find((o) => o[1])[0], `${{ low: "Low", medium: "Medium", high: "High" }[v.quality]}, ${gigs.toFixed(1)} GB a game`);
    assert.equal(options(html, "height").find((o) => o[1])[0], `${v.height}p, ${gigs.toFixed(1)} GB a game`);
    assert.ok(n < 1 ? t.includes("too little room for one game") : t.replace(/ +/g, " ").includes(`40 GB holds about ${n} game`) && t.includes(`${gigs.toFixed(1)} GB each`), t);
    assert.equal(/stays? in full quality until you play again/.test(t), v.smaller);
    // Only the last evening's best moments: some three games'.
    const few = Math.max(Math.floor((40 - 0.9 * less) / small), Math.min(3, Math.floor(40 / (small + 0.3 * less))));
    const plain = text(show("room", { now: v, choices: ALL, s: { keep_sharp: false } }));
    assert.ok(few < 1 || (plain.includes(`about ${few} game`) && plain.includes(`${small.toFixed(1)} GB each`)), plain);
    const adv = text(show("adv", { now: v, choices: ALL }));
    assert.ok(adv.includes(`${v.recorded.height}p, ${v.recorded.fps} fps, ${v.recorded.bitrate / 1e6} Mbps`));
    assert.equal(/higher than usual/.test(adv), v.recorded.height > 1080 || v.fps > 30 || v.mbps > 16);
    assert.equal(/can slow your game/.test(t), v.fps === 120 || (v.height === 1440 && v.fps === 60));
  }
});
test("on an ultrawide screen the same choice isn't called higher than usual", () => {
  const full = way(1080, 30, "medium"), now = { ...full, mbps: 22, recorded: { ...full.recorded, bitrate: 21.5e6 } };
  const adv = (wide) => text(show("adv", { now, rates: { choices: [now], now, tracks: 0.1728, tracks_no_mic: 0.1296, wide } }));
  assert.ok(adv(1.34375).includes("1080p, 30 fps, 22 Mbps") && !/higher than usual/.test(adv(1.34375)));
  assert.match(adv(1), /higher than usual/);
});
test("a pick keeps the rest as it was, or goes to the nearest there is", () => {
  show("room", { choices: ALL, now: way(1080, 60, "low") });
  assert.deepEqual(P.nearest("height", 720), { height: 720, fps: 60, quality: "low" });
  assert.deepEqual(P.nearest("quality", "high"), { height: 1080, fps: 60, quality: "high" });
  show("room", { choices: [...PROVEN, way(720, 30, "medium")], now: way(1080, 30, "low") });
  assert.deepEqual(P.nearest("height", 720), { height: 720, fps: 30, quality: "medium" });
});
test("AV1 is offered and explained only where the app lists it", () => {
  const av1 = { ...way(720, 30, "low"), quality: "av1", mbps: 5, gb_per_hour: (16 / 3 + 0.16) * 0.45 };
  const html = show("room", { now: av1, choices: [way(720, 30, "low"), av1, way(720, 30, "medium"), ...PROVEN] });
  assert.deepEqual(options(html, "quality"), [["Low, 1.2 GB a game", false], ["AV1, 1.4 GB a game", true], ["Medium, 1.6 GB a game", false]]);
  assert.match(text(html), /AV1 looks close to Medium and takes a third less\./);
  assert.match(text(html), /At 720p, small text gets harder to read/);
  const all = [way(720, 30, "low"), av1, way(720, 30, "medium"), ...PROVEN], at1080 = show("room", { choices: all });
  assert.doesNotMatch(at1080, /value="av1"/);
  const big = { ...av1, height: 1080, mbps: 11 }, both = show("room", { choices: [...all, big] });
  assert.match(both, /value="av1" >AV1, /);
  assert.doesNotMatch(show("room"), /AV1/); // a PC that can't make it
});
test("a choice from an older version is shown as it is, and stays until switched", () => {
  const now = { height: 1440, fps: 120, quality: null, mbps: 40, recorded: { height: 1440, fps: 120, bitrate: 40e6 }, smaller: false, gb_per_hour: 18.07 };
  const html = show("room", { now });
  assert.match(text(html), /What you chose earlier 1440p, 120 fps, 6\.\d GB a game\. It stays like this until you switch/);
  assert.doesNotMatch(html, /data-f="(height|fps|quality)"/);
  assert.deepEqual(P.nearest("quality", "medium"), { height: 1080, fps: 30, quality: "medium" });
  // As the app lists them, 720p first: it was as near, and older games would be shrunk to it.
  show("room", { now, choices: [way(720, 30, "low"), way(720, 30, "medium"), ...PROVEN] });
  assert.deepEqual(P.nearest("quality", "medium"), { height: 1080, fps: 30, quality: "medium" });
});
test("modes picked by hand in an older version stay, and are named", () => {
  const html = show("rec", { s: { record_filter: "custom", record_modes: ["Ranked", "Quick Cash"] } });
  assert.match(text(html), /Now only Ranked, Quick Cash\./);
  assert.match(html, /aria-checked="true" data-f="games-custom"/);
  assert.doesNotMatch(show("rec"), /games-custom/);
});
test("older games are offered only when they would get smaller, and asked first", () => {
  const older = { games: 8, bytes: 9.7e9 }, low = { now: way(1080, 30, "low") };
  assert.doesNotMatch(show("room", { older }), /Games you already have/);
  assert.doesNotMatch(show("room", { ...low, older: { games: 0, bytes: 0 } }), /Games you already have/);
  assert.match(text(show("room", { ...low, older })), /8 older games are still full size\. Shrink them/);
  assert.match(text(show("room", { ...low, older: { games: 1, bytes: 1.2e9 } })), /1 older game is still full size/);
  assert.match(text(show("room", { ...low, older, ui: { older: true } })), /This frees about 9\.7 GB\. It can't be undone\./);
});
test("shrinking stays in Settings: how far it is, that it waits for the game, and what it saved", () => {
  const v = { now: ["a", 45], left: 14, done: Array(8).fill({}), saved: 11.3e9, paused: false, game: () => ({ map: "Seoul" }) };
  assert.match(text(show("room", { shrinking: v })), /Shrinking videos 8 done, 14 to go\. That saved 11(\.3)? GB so far\. Now Seoul, 45%\. See them/);
  assert.match(text(show("room", { shrinking: { ...v, now: null, paused: true } })), /Paused while THE FINALS is open\./);
  assert.match(text(show("room", { shrinking: { ...v, now: null, left: 0 } })), /Shrunk videos 8 games are smaller now\. That saved 11(\.3)? GB\. See them/);
  assert.doesNotMatch(text(show("room", { shrinking: { ...v, now: null, left: 0, done: [] } })), /[Ss]hr[iu]nk/);
});
test("space: the steps, from any number, and the question before videos go", () => {
  assert.deepEqual([P.step(40, 1), P.step(40, -1), P.step(15, 1), P.step(15, -1), P.step(400, 1), P.step(600, -1), P.step(500, -1), P.step(10, -1), P.step(7, -1), P.step(7, 1)], [60, 30, 20, 10, 500, 500, 400, 10, 7, 10]);
  assert.doesNotMatch(show("room", { ui: { lower: 20, lose: 0 } }), /This removes/);
  const html = show("room", { ui: { lower: 20, lose: 3 } });
  assert.match(text(html), /20 GB .*This removes your 3 oldest videos\. Remove them Keep them/);
  assert.match(text(show("room", { ui: { lower: 20, lose: 1 } })), /your oldest video\. Remove it Keep it/);
  assert.match(show("room", { s: { storage_cap_gb: 10 } }), /data-f="less"[^>]* disabled/);
});
test("a full drive and a missing folder are said", () => {
  assert.match(text(show("room", { status: { limit_gb: 12 } })), /The drive has room for only 12 GB now/);
  // The games are counted for the room there is, on the page and in the menu.
  const low = text(show("room", { status: { limit_gb: 6, cap_gb: 40 } })), n = P.fits(6);
  assert.ok(n < P.fits(40)); assert.ok(low.includes(`The drive has room for about ${n} game`), low); assert.doesNotMatch(low, /holds about/);
  assert.ok(text(P.menu()).includes(`Storage 40 GB, about ${n} game`));
  // Just raised: what the app says is still for the limit before.
  assert.match(text(show("room", { s: { storage_cap_gb: 60 }, status: { limit_gb: 40, cap_gb: 40 } })), /60 GB holds about/);
  const html = show("room", { status: { folder_missing: ["D:\\Videos", "C:\\Users\\me"] } });
  assert.match(text(html), /This folder can't be opened\. New games go to C:\\Users\\me until its drive is back\. Try again/);
  assert.match(text(P.menu()), /Videos folder is missing/);
});
test("the mic: red only when it should be heard and isn't", () => {
  const menu = (o) => { show("you", o); return text(P.menu()); };
  assert.match(menu({ micQuiet: true }), /Check your microphone/);
  assert.match(menu({ ui: { mic: "silent" } }), /Check your microphone/);
  assert.doesNotMatch(menu({ micQuiet: true, ui: { mic: "heard" } }), /Check your microphone/);
  for (const s of [{ mic_device: "off" }, { split_audio: false }, { record_audio: false }]) assert.doesNotMatch(menu({ micQuiet: true, s }), /Check your microphone/);
  assert.match(text(show("rec", { s: { record_audio: false } })), /Sound is off/);
  assert.match(text(show("rec")), /Microphone Say something/);
  for (const s of [{ mic_device: "off" }, { split_audio: false }]) { const t = text(show("rec", { s })); assert.match(t, /Microphone Your mic isn't recorded\./); assert.doesNotMatch(t, /Say something/); }
});
test("the benchmark: waiting, running, and its result in plain words", () => {
  const at = (status, ui) => text(show("adv", { status, ui }));
  assert.match(at({}), /Takes 6 minutes of play.*compares your FPS\. The game you do it in isn't kept: no stats and no video\./);
  assert.match(at({}, { bench: true }), /First turn on the game's performance overlay, and turn off any FPS limit\. The result shows up here\. Start Cancel/);
  assert.match(at({ benchmark_waiting: true }), /It starts in your next round\./);
  assert.match(at({ overhead_test: "Benchmark running, 4:12 left." }), /Stop Benchmark running, 4:12 left\. Keep playing/);
  const said = (w, o, sway) => text(P.result({ with: w, without: o, sway }));
  assert.match(said(140, 145.2, 2), /140 FPS while recording and 145 FPS while the app only watched\. So recording costs about 5 FPS\. Watching may cost a little too/);
  assert.match(said(144, 145, 3), /no real difference/);
  assert.match(said(130, 150, 25), /jumped around too much to tell/);
  assert.match(said(100, 150, 25), /costs about 50 FPS/, "far more than chance");
  assert.match(said(150, 145, 2), /cost nothing you could measure/);
  assert.match(said(null, null, 0), /couldn't read the game's speed/);
  assert.match(at({ benchmark: { at_ms: Date.now(), with: 140, without: 145, sway: 1 } }), /Run again .*Today/);
});
test("updates: nothing where there are none, else the version, the switch and one button", () => {
  const u = (state, more) => ({ now: "0.3.0", state, version: state === "ready" ? "0.3.1" : null, asked: false, ...more });
  const at = (update, more) => text(show("adv", { update, ...more }));
  for (const none of [undefined, null]) assert.doesNotMatch(at(none), /[Vv]ersion|[Uu]pdate/);
  assert.match(at(u("idle")), /^Version 0\.3\.0 Check now Updates itself Only while you're not playing\./);
  assert.match(at(u("looking")), /^Version 0\.3\.0 Looking for a new version… Updates itself/);
  assert.match(at(u("newest")), /This is the newest version\. Check now/);
  assert.match(at(u("failed")), /That didn't work\. Check your internet, then try again\. Check now/);
  assert.match(at(u("ready")), /Version 0\.3\.1 is ready\. It goes in when you're not playing\. Update now/);
  assert.match(at(u("ready"), { s: { auto_update: false } }), /Version 0\.3\.1 is ready\. Update now/);
  assert.match(at(u("ready", { asked: true })), /It goes in as soon as the app has finished what it's doing\. Updates itself/);
  assert.match(at(u("ready", { asked: true }), { status: { game_running: true } }), /It goes in once THE FINALS is closed\. Updates itself/);
  assert.match(show("adv", { update: u("idle") }), /aria-checked="true" aria-label="Updates itself"/);
  assert.match(show("adv", { update: u("idle"), s: { auto_update: false } }), /aria-checked="false" aria-label="Updates itself"/);
  assert.doesNotMatch(at(u("ready", { version: "<b>1" })), /<b>/);
});
test("the app was updated: said once someone looks, and use of the window is told", async () => {
  const src = readFileSync(new URL("updates.js", ui), "utf8").replace("if (typeof module", "return Updates; if (typeof module");
  const open = async ({ update = { now: "0.3.1", state: "idle" }, updated = "0.3.1", focus = false }) => {
    const calls = [], toasts = [], on = {}, add = (ev, f) => (on[ev] = f);
    const answers = { get_update: update, newly_updated: updated };
    const U = new Function("invoke", "listen", "toast", "esc", "document", "window", "setInterval", "$$", "SettingsPage", src)(async (c) => { calls.push(c); return answers[c]; }, () => {}, (t) => toasts.push(t), (x) => x, { hasFocus: () => focus, addEventListener: add }, { addEventListener: add }, () => {}, () => [], {});
    await U.start();
    return { calls, toasts, on };
  };
  const away = await open({}); assert.deepEqual(away.toasts, []);
  away.on.focus(); assert.deepEqual(away.toasts, ["The app was updated to version 0.3.1."]);
  assert.equal((await open({ focus: true })).toasts.length, 1);
  const same = await open({ updated: null, focus: true }); assert.deepEqual(same.toasts, []);
  same.on.pointermove(); same.on.keydown(); assert.equal(same.calls.filter((c) => c === "window_used").length, 1, "not at every move");
  const none = await open({ update: null }); assert.deepEqual([none.calls, Object.keys(none.on)], [["get_update"], []]);
});
test("extra pictures: what is in them, where they are, and that switching off deletes them", async () => {
  const at = (s, ui) => text(show("adv", { s, ui }));
  assert.match(at({}), /the whole game window between rounds, so chat and your friends' names can be in them/); assert.doesNotMatch(at({}), /where your videos go/);
  assert.match(at({ diagnostics: true }), /They're in the folder diagnostics ?, where your videos go\./);
  assert.match(at({ diagnostics: true }, { pics: 1.2e9 }), /This also deletes the pictures saved so far, 1\.2 GB\. Turn it off Leave it on/);
  const src = readFileSync(new URL("settings.js", ui), "utf8").replaceAll("\r\n", "\n"), steps = src.slice(src.indexOf("    pics: async"), src.indexOf("    tobench:"));
  const run = async (on, extra, press) => {
    const saved = [], DO = new Function("d", "ui", "ask", "save", "draw", `return {${steps}};`)({ s: { diagnostics: on } }, {}, async () => ({ extra }), (p) => saved.push(p.diagnostics), () => {});
    await DO.pics(); if (press) { assert.equal(saved.length, 0); await DO[press](); }
    return saved;
  };
  assert.deepEqual([await run(false, 0), await run(true, 0), await run(true, 5, "picsoff"), await run(true, 5, "picson")], [[true], [false], [false], []]);
  assert.match(text(show("room", { space: { parts: Object.fromEntries(["full", "small", "kept", "clips", "pictures", "stats", "other"].map((k) => [k, { bytes: 1, count: 0 }]).concat([["extra", { bytes: 1.2e9, count: 0 }]])), total: 2e9, older: 0, free: 1e9, drive: 2e9 } })), /Extra pictures for when your stats come out wrong 1\.2 GB/);
});
test("the first start: Done waits for a name", () => {
  show("you", { s: { player_name: "" } });
  assert.match(P.welcome(), /data-f="done" disabled/); assert.match(text(P.menu()), /You Type your name/);
  show("you"); assert.doesNotMatch(P.welcome(), /disabled/);
  assert.match(text(P.welcome()), /Your videos also have the PC's other sound, like friends on Discord\./);
});
test("another folder keeps the games in the list, and says when it's used", () => {
  assert.match(text(show("room", { ui: { folder: true } })), /New games go there\. The ones you have stay where they are, and in your list\./);
  const s = { older_dirs: ["C:\\Old"] }, old = /Games in your old folder stay there and don't count\./, wait = /This changes /;
  const moved = text(show("room", { s })), waits = text(show("room", { s, status: { folder_waits: true } })), never = text(show("room"));
  assert.match(moved, old); assert.doesNotMatch(moved, wait);
  assert.match(waits, wait); assert.doesNotMatch(waits, old);
  assert.match(waits, /This changes in a few minutes, once the app is done with a video\./, "the game is closed: a video is being shrunk");
  assert.match(text(show("room", { s, status: { folder_waits: true, game_running: true } })), /This changes once your game is over\./);
  assert.doesNotMatch(never, old); assert.doesNotMatch(never, wait);
  assert.match(text(show("room", { s: { older_dirs: ["C:\\Old", "E:\\Older"] } })), /Games in your old folders stay there and don't count\./);
});
test("a folder with more videos than the limit allows asks before any of them goes", () => {
  const at = (full, s) => text(show("room", { full, s }));
  assert.match(at({ loses: 12, used_gb: 62 }), /There are more videos there than your limit allows\. The 12 oldest would be removed\. Raise the limit to 80 GB Remove them Cancel/);
  assert.match(at({ loses: 1, used_gb: 398 }), /The oldest one would be removed\. Raise the limit to 500 GB Remove it Cancel/);
  assert.doesNotMatch(at({ loses: 3, used_gb: null }), /Raise/, "the drive itself is full");
  assert.match(at({ loses: 12, used_gb: 62, now: true }), /more videos here than your limit allows\. The 12 oldest would be removed, so none is until you choose\. Raise the limit to 80 GB Remove them(?! Cancel)/);
  // The question can be out of sight: the menu says so.
  assert.match(P.menu(), /Storage<i[^>]*><\/i><\/b><span>Your videos need more space/);
  at({ loses: 12, used_gb: 62 }); assert.doesNotMatch(P.menu(), /Storage<i/);
});
test("what takes the space is counted again when videos went or the folder changed", () => {
  const src = readFileSync(new URL("settings.js", ui), "utf8").replaceAll("\r\n", "\n"), body = /^  function refresh\(\)[^]*?^  }/m.exec(src)[0];
  const counts = (was, now) => { let n = 0; new Function("here", "first", "d", "state", "Games", "ui", "closeDiff", "draw", "loadSpace", `${body}\nrefresh();`)(() => true, false, { status: was }, { status: now }, { shrinking() {} }, {}, () => {}, () => {}, () => n++); return n; };
  const at = (footage_gb, folder = "A") => ({ footage_gb, folder });
  assert.deepEqual([counts(at(30), at(20)), counts(at(30), at(30, "B")), counts(at(30), at(30)), counts(at(30), at(30.1)), counts(null, at(30))], [1, 1, 0, 0, 0]);
});
test("the Games page counts what fits as Settings does", () => {
  const src = readFileSync(new URL("games.js", ui), "utf8").replaceAll("\r\n", "\n"), room = /^  function room\(\)[^]*?^  }/m.exec(src)[0], rates = { now: { ...way(720, 30, "low") }, tracks: 0.1728, tracks_no_mic: 0.1296 };
  const title = (status) => { let html; new Function("$", "state", "SettingsPage", "redrawCard", "storageNote", "howMany", `${room}\nroom();`)((s) => s === "#dash-storage", { status, settings: base, rates }, P, (_, h) => (html = h), () => "", () => ""); return /title="([^"]*)"/.exec(html)[1]; };
  show("rec", { now: rates.now }); const n = [P.fits(40), P.fits(6)];
  P.use({ s: {} }); // the Settings page isn't open
  assert.deepEqual([title({ footage_gb: 3, cap_gb: 40, limit_gb: 40 }), title({ footage_gb: 3, cap_gb: 40, limit_gb: 6 })], n.map((x) => `Room for about ${x} games of 20 minutes`));
});
// The page's own steps, with the app stood in for.
test("picking a full folder saves nothing before the answer", async () => {
  const src = readFileSync(new URL("settings.js", ui), "utf8").replaceAll("\r\n", "\n");
  const from = src.indexOf("  const moveTo ="), browse = src.slice(src.indexOf("    browse:"), src.indexOf("    retry:"));
  assert.ok(from > 0 && browse.includes("folder_check"));
  const run = async (loses, press) => {
    const saved = [], d = { s: { recordings_dir: "A", storage_cap_gb: 40 } };
    const raised = () => 80, ask = async (cmd) => (cmd === "pick_folder" ? "B" : { loses, used_gb: 62 });
    const DO = new Function("d", "ui", "ask", "save", "draw", "loadFolder", "raised", `${src.slice(from, src.indexOf("  const DO = {"))}\nreturn {${browse}};`)(d, {}, ask, async (p, f, yes) => saved.push([p, !!yes]), () => {}, () => {}, raised);
    await DO.browse(); if (press) { assert.equal(saved.length, 0); await DO[press](); }
    return saved;
  };
  assert.deepEqual(await run(0), [[{ recordings_dir: "B" }, false]]);
  assert.deepEqual(await run(3, "nofull"), []);
  assert.deepEqual(await run(3, "fullgo"), [[{ recordings_dir: "B" }, true]]);
  assert.deepEqual(await run(3, "fullmore"), [[{ recordings_dir: "B", storage_cap_gb: 80 }, false]]);
});
test("the storage line counts only the folder in use", () => {
  const storage = new Function("state", `${/^function storage\(\)[^]*?^}/m.exec(app)[0]}\nreturn storage();`);
  const g = (footage_bytes, older) => ({ kept: true, footage_bytes, older });
  const v = storage({ status: { footage_gb: 5, cap_gb: 40 }, sessions: [g(2e9, false), g(8e9, true), g(3e9, false)] });
  assert.deepEqual([v.kept.length, v.keptBytes, v.size], [2, 5e9, 2.5e9]);
});
test("names and folders can't break the page", () => {
  const html = show("you", { s: { player_name: `"><b>x` } });
  assert.match(html, /value="&quot;&gt;&lt;b&gt;x"/); assert.doesNotMatch(P.menu(), /<b>x/);
  assert.doesNotMatch(show("rec", { s: { recordings_dir: "D:\\<i>a" } }), /<i>a/);
});
test("plain words, no dashes", () => {
  for (const tab of ["you", "rec", "room", "run", "adv"]) assert.doesNotMatch(text(show(tab)), /[–—]|bitrate|OCR|encoder|overhead|diagnostic/i);
});
test("see the difference: one closed row, only where something gets smaller", () => {
  assert.match(text(show("room")), /See the difference The same 5 seconds of your last game, saved in two ways\. Compare/);
  assert.doesNotMatch(show("room"), /se-diff/);
  assert.doesNotMatch(show("room", { choices: [way(1080, 30, "medium")] }), /See the difference/);
  const open = show("room", { ui: { diff: true } });
  assert.match(open, /<div id="se-diff"><\/div><\/div>/); assert.match(text(open), /Drag the line\. Click the picture to pause it\. Close/);
  assert.match(text(show("room", { ui: { diff: "None <b> left" } })), /None &lt;b&gt; left/);
  assert.match(text(show("room", { status: { game_running: true }, ui: { diff: true } })), /You can look at this while THE FINALS is closed\./);
  assert.doesNotMatch(show("room", { status: { game_running: true }, ui: { diff: true } }), /se-diff|data-f="diff"/);
});
test("matching the voices: on unless switched off, and only there with two voices recorded", () => {
  const sw = (s) => /data-f="same"/.test(show("rec", { s })) && show("rec", { s }).match(/aria-checked="(\w+)"[^>]*data-f="same"/)[1];
  assert.equal(sw({}), "true"); assert.equal(sw({ same_level: true }), "true"); assert.equal(sw({ same_level: false }), "false");
  for (const s of [{ mic_device: "off" }, { split_audio: false }, { record_audio: false }]) assert.equal(sw(s), false);
});
test("what stays in full quality: always said, and more of it only with the switch, which asks first", async () => {
  const av1 = { ...way(720, 30, "low"), quality: "av1", mbps: 5, gb_per_hour: (16 / 3 + 0.16) * 0.45 }, at = (keep_sharp, ui) => show("room", { now: av1, s: { keep_sharp }, ui });
  const sw = (h) => h.match(/aria-checked="(\w+)"[^>]*data-f="sharp"/)?.[1];
  assert.deepEqual([undefined, true, false].map((k) => sw(at(k))), ["true", "true", "false"]);
  for (const k of [true, false]) assert.match(text(at(k)), /The best moments from the last time you played stay in full quality until you play again on another day\. Until then you can export them at their best\./);
  assert.match(text(at(true)), /Takes about 3\.5 GB more, plus 0\.5 GB for each game\./); assert.match(text(at(false)), /It would take about 3\.5 GB more/);
  assert.match(text(at(true, { sharp: true })), /the best moments of older ones\. It can't be undone\. Turn it off Leave it on/);
  assert.equal(sw(show("room")), undefined, "nothing shrinks, so there is nothing to keep");
  // The saved ones: their own switch, with both sizes.
  const own = (saved_sharp, ui) => show("room", { now: av1, s: { saved_sharp }, ui }), on = (h) => h.match(/aria-checked="(\w+)"[^>]*data-f="saved"/)[1];
  assert.deepEqual([undefined, true, false].map((k) => on(own(k))), ["true", "true", "false"]);
  assert.match(text(own(true)), /Each takes up to half a GB\. Off: they shrink like the rest, to 0\.2 GB at most\./);
  assert.match(text(own(false)), /so you never lose them\. Each takes up to 0\.2 GB/); assert.match(text(own(true)), /so you never lose them\. Each takes up to half a GB/);
  assert.match(text(own(true, { saved: true })), /shrinks the highlights you've saved too\. It can't be undone\. Turn it off Leave it on/);
  // Off holds more games, also with little room.
  const holds = (k, cap) => { at(k); return P.fits(cap); };
  assert.ok(holds(false, 10) >= 9 && holds(true, 10) <= 5 && holds(false, 40) > holds(true, 40));
});
test("feedback: their words, what goes with them, and nothing sent", () => {
  show("say"); assert.match(text(P.menu()), /Feedback Tell us how it goes/);
  const t = text(show("say"));
  assert.match(t, /This copies one small text file for you to paste on Discord\. Copy feedback/); assert.doesNotMatch(t, /Show the file/);
  assert.match(t, /No video or sound\. Other players' names are taken out, except where you corrected one\. The app never sends anything itself\./);
  assert.match(t, /Add pictures of what you corrected/); assert.match(show("say"), /aria-checked="false" aria-label="Add pictures/); assert.match(show("say"), /aria-checked="true" aria-label="Ask me after/); assert.match(show("say", { s: { ask_feedback: false } }), /aria-checked="false" aria-label="Ask me after/);
  assert.match(text(show("say", { ui: { sent: "C:\\x\\a.txt" } })), /press Ctrl\+V \. Show the file Copy again/);
});
test("how to start the game has a page of its own, and stays findable", () => {
  show("you"); assert.match(text(P.welcome()), /Next$/);
  const t = text(P.play());
  assert.match(t, /Start the game with this Play THE FINALS Double-click it on your desktop Every time you play\./);
  assert.match(t, /Don't start the game in Steam\. This app isn't on then, so you get no video and no stats\. Got it$/);
  assert.match(text(show("run")), /How to start the game Double-click this on your desktop, every time\. If you start it in Steam and this app isn't open, you get no video and no stats\./); assert.doesNotMatch(show("run"), /data-f="start"/);
  for (const f of ["home", "games"]) assert.match(readFileSync(new URL(f + ".js", ui), "utf8"), /Marks\.shortcut\(\)/, f);
});
test("the first start: how much room videos may take, in games", () => {
  show("you", { s: { storage_cap_gb: 15 } });
  assert.match(text(P.welcome()), /Space for videos Room for about 6 games\. When it's full, the oldest video goes first\. Your stats always stay\. − 15 GB \+/);
});
test("gold star clips save themselves: on unless switched off, in Settings and at the first start", () => {
  const sw = (h) => h.match(/aria-checked="(\w+)"[^>]*data-f="stars"/)?.[1];
  for (const [s, on] of [[{}, "true"], [{ save_stars: true }, "true"], [{ save_stars: false }, "false"]]) { assert.equal(sw(show("room", { s })), on); assert.equal(sw(P.welcome()), on); }
  assert.match(text(show("room")), /Save my gold star clips Your truly great moments go to Saved by themselves, so you never lose them\. Each takes up to half a GB, and you can always take one off\./);
});
test("About says whose work it is and that it's free software", () => {
  const t = text(show("adv"));
  assert.match(t, /About Showcase\. Based on Finals Replay by QuentinSoftpaw\. Fan-made, not affiliated with Embark Studios\. It never touches the game: it records the window, like any screen recorder, and reads what is on screen\. Free software under the GNU GPL/);
});
test("the installer brings the licenses and not the developer's tool", () => {
  const read = (f) => readFileSync(new URL(`../${f}`, import.meta.url), "utf8").replaceAll("\r\n", "\n");
  assert.match(read("app/Cargo.toml"), /name = "hud-replay"\npath = .*\nrequired-features = \["tools"\]/);
  assert.deepEqual(Object.keys(JSON.parse(read("app/tauri.conf.json")).bundle.resources), ["../LICENSE", "../THIRD-PARTY-NOTICES.txt"]);
  // The one an older version put there goes, from the app's own folders only.
  assert.deepEqual(read("app/installer-hooks.nsh").match(/Delete .*hud-replay.*/g), ['Delete "$INSTDIR\\hud-replay.exe"', 'Delete "$OldDir\\hud-replay.exe"']);
  assert.match(read("LICENSE"), /GNU GENERAL PUBLIC LICENSE/);
});
