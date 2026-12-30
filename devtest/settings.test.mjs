// The Settings page (ui/settings.js): node --test devtest/settings.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { readFileSync } from "node:fs";
const require = createRequire(import.meta.url), ui = new URL("../ui/", import.meta.url);
const app = readFileSync(new URL("app.js", ui), "utf8").replaceAll("\r\n", "\n"), rust = readFileSync(new URL("../app/src/settings.rs", import.meta.url), "utf8").replaceAll("\r\n", "\n");
const line = (name) => new RegExp(`^const ${name} = .*$`, "m").exec(app)[0], when = /^function when[^]*?^}/m.exec(app)[0];
Object.assign(globalThis, new Function(`${["esc", "gb"].map(line).join("\n")}\n${when}\nreturn { esc, gb, when };`)());
const { Updates } = require("../ui/updates.js"); globalThis.Updates = Updates; globalThis.Marks = require("../ui/marks.js").Marks; globalThis.WhatsNew = require("../ui/whats-new.js").WhatsNew; let together = false; globalThis.BestMoments = { together: () => together };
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
const base = { player_name: "Ranger", record_audio: true, voice_only: true, mic_device: "", storage_cap_gb: 40, recordings_dir: "D:\\Videos", record_filter: "all", record_modes: ["Ranked"], shrink: "off", diagnostics_cap_gb: 3 };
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
    const adv = text(show("adv", { now: v, choices: ALL, update: null })); assert.doesNotMatch(text(show("adv", { now: v, choices: ALL, update: { now: "0.7.0", state: "idle" } })), /Recorded at|practice range games/, "only for whoever builds the app");
    assert.ok(adv.includes(`${v.recorded.height}p, ${v.recorded.fps} fps, ${v.recorded.bitrate / 1e6} Mbps`));
    assert.equal(/higher than usual/.test(adv), v.recorded.height > 1080 || v.fps > 30 || v.mbps > 16);
    assert.equal(/can slow your game/.test(t), v.fps === 120 || (v.height === 1440 && v.fps === 60));
  }
});
test("on an ultrawide screen the same choice isn't called higher than usual", () => {
  const full = way(1080, 30, "medium"), now = { ...full, mbps: 22, recorded: { ...full.recorded, bitrate: 21.5e6 } };
  const adv = (wide) => text(show("adv", { now, update: null, rates: { choices: [now], now, tracks: 0.1728, tracks_no_mic: 0.1296, wide } }));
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
  assert.deepEqual(options(html, "quality"), [["Low, 1.2 GB a game", false], ["AV1: small file, nearly Medium, 1.4 GB a game", true], ["Medium, 1.6 GB a game", false]]);
  assert.match(text(html), /At 720p, small text gets harder to read/);
  const all = [way(720, 30, "low"), av1, way(720, 30, "medium"), ...PROVEN], at1080 = show("room", { choices: all });
  assert.doesNotMatch(at1080, /value="av1"/);
  const big = { ...av1, height: 1080, mbps: 11 }, both = show("room", { choices: [...all, big] });
  assert.match(both, /value="av1" >AV1: /);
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
  const none = { ...v, now: null, left: 0, done: [], failed: 2 }, said = /This PC couldn't shrink 2 games, so the video keeps its full size\./;
  assert.match(text(show("room", { shrinking: none })), said, "a PC without the parts for it isn't silent");
  assert.match(text(show("room", { shrinking: { ...v, failed: 2 } })), said);
});
test("space: the steps, from any number, and the question before videos go", () => {
  assert.deepEqual([P.step(40, 1), P.step(40, -1), P.step(15, 1), P.step(15, -1), P.step(400, 1), P.step(600, -1), P.step(500, -1), P.step(10, -1), P.step(7, -1), P.step(7, 1)], [60, 30, 20, 10, 500, 500, 400, 10, 7, 10]);
  assert.doesNotMatch(show("room", { ui: { lower: 20, lose: 0 } }), /This removes/);
  const html = show("room", { ui: { lower: 20, lose: 3 } });
  assert.match(text(html), /20 GB .*This removes your 3 oldest videos\. Remove them Keep them/);
  assert.match(text(show("room", { ui: { lower: 20, lose: 1 } })), /your oldest video\. Remove it Keep it/);
  assert.match(show("room", { s: { storage_cap_gb: 10 } }), /data-f="less"[^>]* disabled/);
});
// 26 December: + went on to 3400 GB with room for 48.
test("space: + ends at what the drive has room for", () => {
  const plus = (o) => /data-f="more"[^>]* disabled/.test(show("room", o)), st = { footage_gb: 30, cap_gb: 40, limit_gb: 40 };
  assert.equal(plus({}), false, "not known yet"); assert.equal(plus({ status: st, folder: { free_gb: 23.4 } }), false);
  assert.equal(P.up(40), 48, "30 there, 23 free, 5 stay free"); show("room", { status: st, folder: { free_gb: 500 } }); assert.equal(P.up(40), 60);
  assert.equal(plus({ s: { storage_cap_gb: 48 }, status: { ...st, cap_gb: 48, limit_gb: 48 }, folder: { free_gb: 23.4 } }), true);
  assert.equal(plus({ s: { storage_cap_gb: 60 }, status: { ...st, cap_gb: 60, limit_gb: 48.2 } }), true); assert.equal(P.up(60), 60, "it never goes down by itself");
  assert.equal(plus({ status: { ...st, folder_waits: true }, folder: { free_gb: 1 } }), false, "that is about the folder before");
  assert.match(readFileSync(new URL("../app/src/store.rs", import.meta.url), "utf8"), /DRIVE_SPARE_BYTES: u64 = 5_000_000_000;/);
  // The first start too.
  show("you", { folder: { free_gb: 25.5 } }); assert.match(P.welcome(), /data-f="more"[^>]* disabled/); assert.match(text(P.welcome()), /The drive has room for only 20 GB now\./);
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
  for (const s of [{ mic_device: "off" }, { record_audio: false }]) assert.doesNotMatch(menu({ micQuiet: true, s }), /Check your microphone/);
  assert.match(text(show("rec", { s: { record_audio: false } })), /Sound is off/);
  assert.match(text(show("rec")), /Microphone Say something/);
  { const t = text(show("rec", { s: { mic_device: "off" } })); assert.match(t, /Microphone Your mic isn't recorded\./); assert.doesNotMatch(t, /Say something/); }
  assert.match(show("rec", { s: { record_audio: false } }), /id="f-mic"[^>]*disabled/);
});
test("the benchmark: waiting, running, and its result in plain words", () => {
  const at = (status, ui) => text(show("adv", { status, ui }));
  assert.match(at({}), /what recording costs you in FPS, in 6 minutes in the practice range\. The round it runs in is left out of your games, stats and video\. Every other round stays\./);
  assert.match(at({}, { bench: true }), /Start Cancel Press Start\. The game can be open already, or you open it after\. .*set it to Advanced\. Turn off the FPS limit and V-Sync\. .*practice range and play for 6 minutes\. Don't start a match: .*you'd lose that round\. .*top right of the screen clear.*Don't go back to the main menu.*Come back here for the result\./);
  assert.equal((show("adv", { status: {}, ui: { bench: true } }).match(/<li>/g) || []).length, 5);
  // Start is pressed: the rest of the steps stay to be read.
  const wait = at({ benchmark_waiting: true }); assert.match(wait, /set it to Advanced.*It starts by itself when you play\. If you don't within 30 minutes, or you close the app, it switches itself off\./); assert.doesNotMatch(wait, /Press Start/);
  // Started in the middle of a game: that one is left alone.
  const next = at({ benchmark_waiting: true, benchmark_next: true }); assert.match(next, /This game already has a round, so the benchmark leaves it alone\. It waits for your next game\./); assert.doesNotMatch(next, /starts by itself/);
  assert.match(at({ overhead_test: "Benchmark running, 4:12 left." }), /Stop Benchmark running, 4:12 left\. Keep playing/);
  assert.match(at({ overhead_test: "Benchmark running, 4:12 left.", benchmark_unread: true }), /4:12 left\. The app can't read your FPS right now\. Set the game's performance overlay to Advanced/);
  const said = (w, o, sway) => text(P.result({ with: w, without: o, sway }));
  assert.match(said(140, 145.2, 2), /140 FPS while recording and 145 FPS while the app only watched\. So recording costs about 5 FPS\. Watching may cost a little too/);
  assert.match(said(144, 145, 3), /no real difference/);
  assert.match(said(130, 150, 25), /jumped around too much to tell/);
  assert.match(said(100, 150, 25), /costs about 50 FPS/, "far more than chance");
  assert.match(said(150, 145, 2), /cost nothing you could measure/);
  assert.match(said(null, null, 0), /couldn't read your FPS often enough, so there is no result\. Set .* to Advanced/);
  assert.match(at({ benchmark: { at_ms: Date.now(), with: 140, without: 145, sway: 1 } }), /Run again .*Today/);
});
test("updates: the version, what goes on and one button, under the menu whatever is open", () => {
  const u = (state, more) => ({ now: "0.3.0", state, version: state === "ready" ? "0.3.1" : null, asked: false, ...more });
  const html = (update, more) => { show("rec", { update, ...more }); return P.version(); }, at = (...a) => text(html(...a)).replace(" What's new", ""), off = (h) => /aria-disabled="true"/.test(h);
  const open = { status: { game_running: true } }, closed = /^Version 0\.3\.0 The app doesn't look for updates while you play\. Close THE FINALS first$/;
  assert.match(at(u("idle")), /^Version 0\.3\.0 Updates itself when you're not playing\. Look for updates$/);
  assert.match(at(u("idle"), { s: { auto_update: false } }), /^Version 0\.3\.0 Doesn't update by itself\. Look for updates$/);
  assert.match(at(u("looking")), /Looking for a new version… Look for updates$/); assert.ok(off(html(u("looking"))) && !off(html(u("idle"))));
  assert.match(at(u("newest")), /This is the newest version\. Look for updates$/);
  assert.match(at(u("failed")), /That didn't work\. Check your internet, or try again later\. Look for updates$/);
  for (const s of ["idle", "newest", "failed"]) { assert.match(at(u(s), open), closed); assert.ok(off(html(u(s), open))); }
  assert.match(at(u("ready")), /Version 0\.3\.1 is ready\. It goes in when you're not playing\. Update now$/);
  assert.match(at(u("ready"), { s: { auto_update: false } }), /Version 0\.3\.1 is ready\. Update now$/);
  assert.match(at(u("ready", { asked: true })), /It goes in as soon as the app has finished what it's doing\.$/);
  assert.match(at(u("ready", { asked: true }), open), /It goes in when you close THE FINALS\.$/);
  // The sign at the top: only when one is ready, and a button only when it wouldn't go in by itself.
  const sign = (...a) => text(Updates.sign(...a));
  for (const s of ["idle", "looking", "newest", "failed"]) assert.equal(sign(u(s), true, false), ""); assert.equal(sign(null, true, false), "");
  assert.equal(sign(u("ready"), true, false), "0.3.1 is ready Update now"); assert.equal(sign(u("ready"), true, true), "0.3.1 goes in when you close THE FINALS");
  assert.equal(sign(u("ready"), false, true), "0.3.1 is ready Update now"); assert.equal(sign(u("ready", { asked: true }), false, true), "0.3.1 goes in when you close THE FINALS");
  assert.doesNotMatch(at(u("ready", { version: "<b>1" })), /<b>/);
  // Not there twice: Advanced has only the switch.
  const adv = (more) => show("adv", { update: u("idle"), ...more });
  assert.match(text(adv()), /^Update by itself Puts new versions in while you're not playing\. Save extra pictures/); assert.doesNotMatch(adv(), /[Vv]ersion 0|checkupdate|updatenow/);
  assert.match(adv(), /aria-checked="true" aria-label="Update by itself"/); assert.match(adv({ s: { auto_update: false } }), /aria-checked="false" aria-label="Update by itself"/);
});
test("going back: one quiet button with the version, one question that says what stays, and what goes on then", () => {
  const u = (more) => ({ now: "0.6.4", state: "idle", version: null, asked: false, before: "0.6.3", by_hand: false, going_back: false, left: null, stuck: false, ...more });
  const at = (update, more) => { show("rec", { update, ...more }); return text(P.version()).replace(" What's new", ""); }, open = { status: { game_running: true } };
  assert.match(at(u()), /^Version 0\.6\.4 Updates itself when you're not playing\. Look for updates Go back to 0\.6\.3$/);
  assert.doesNotMatch(at(u({ before: null })), /[Gg]o back/); // the first version that keeps one, or a new player
  assert.match(at(u({ state: "ready", version: "0.6.5" })), /Update now Go back to 0\.6\.3$/); assert.doesNotMatch(at(u({ state: "ready", version: "0.6.5", asked: true })), /Go back/);
  assert.match(at(u({ going_back: true })), /Goes back to 0\.6\.3 as soon as the app has finished what it's doing\.$/); assert.match(at(u({ going_back: true }), open), /Goes back to 0\.6\.3 when you close THE FINALS\.$/);
  assert.match(at(u({ stuck: true })), /Going back didn't work\. Nothing was changed\. Look for updates Go back/);
  // In the older version: the one that was left waits for a yes, and says so.
  const left = (more) => u({ now: "0.6.3", before: null, left: "0.6.4", ...more });
  assert.match(at(left()), /^Version 0\.6\.3 You went back from 0\.6\.4\. The version after it goes in by itself\. Look for updates$/); assert.match(at(left(), { s: { auto_update: false } }), /Doesn't update by itself\./);
  assert.match(at(left({ state: "ready", version: "0.6.4" })), /Version 0\.6\.4 is ready\. You went back from it, so it only goes in if you say so\. Update now$/); assert.match(at(left({ state: "ready", version: "0.6.5" })), /It goes in when you're not playing\./);
  assert.equal(text(Updates.sign(left({ state: "ready", version: "0.6.4" }), true, true)), "0.6.4 is ready Update now"); assert.equal(Updates.sign(u({ state: "ready", version: "0.6.5", going_back: true }), true, false), "");
  // Too little room: it waits, and says for what. Nothing says it goes in now.
  const full = u({ state: "ready", version: "0.6.5", full: true, asked: true });
  assert.match(at(full), /Version 0\.6\.5 is ready, but your drive is too full for it\. Make 300 MB of room and it can go in\./); assert.equal(text(Updates.sign(full, true, false)), "0.6.5 needs more room on your drive");
  // The question.
  const ask = text(Updates.backHtml(u())), old = text(Updates.backHtml(u({ now: "0.6.3", before: "0.6.2", by_hand: true })));
  assert.match(ask, /^Go back to 0\.6\.3\? The app closes for a few seconds and opens again as 0\.6\.3\. Your games, videos and settings stay\. 0\.6\.4 doesn't go in again by itself\. The next version does\. Go back Cancel$/);
  assert.match(old, /It doesn't update by itself then\. When you want a newer version, press Look for updates here\./); assert.doesNotMatch(Updates.backHtml(u({ before: "<b>1" })), /<b>1/);
});
test("only a yes goes back", async () => {
  const src = readFileSync(new URL("settings.js", ui), "utf8"), step = /goback: async \(\) => \{[^\r\n]*\},/.exec(src)[0].slice(0, -1), was = globalThis.ask;
  const run = async (answer) => { const calls = []; globalThis.ask = async () => answer; await new Function("d", "ask", "Updates", `return {${step}}`)({ update: { before: "0.6.3" } }, (c) => calls.push(c), Updates).goback(); return calls; };
  assert.deepEqual([await run("back"), await run(""), await run(null)], [["go_back"], [], []]); globalThis.ask = was;
});
test("keeping the practice range: only a copy that isn't installed offers it", () => {
  assert.match(text(show("adv", { update: null })), /Keep practice range games For testing, only in your copy/); assert.match(show("adv", { update: null, s: { keep_range: true } }), /aria-checked="true" aria-label="Keep practice range/);
  for (const update of [undefined, { state: "none", now: "0.6.3" }]) assert.doesNotMatch(show("adv", { update }), /practice range recordings/);
});

test("a copy that isn't installed says it gets no updates; before the app answers there is nothing", () => {
  show("you", { update: null }); assert.equal(text(P.version()), "Showcase What's new This copy isn't installed, so it gets no updates."); assert.doesNotMatch(P.version(), /class="btn/);
  // The notes are beside the version, not in the menu.
  assert.match(P.version(), /<button class="se-link" data-f="tab-new" >What's new/); assert.doesNotMatch(P.menu(), /What's new/); const news = globalThis.WhatsNew; globalThis.WhatsNew = { page: () => "" }; show("new", { update: null }); globalThis.WhatsNew = news; assert.match(P.version(), /data-f="tab-new" aria-current="page"/);
  assert.doesNotMatch(show("adv", { update: null }), /Update by itself/);
  show("you"); assert.equal(P.version(), ""); assert.match(P.page(), /<div id="se-ver"><\/div>/);
});
test("looking is asked for only while it can, and a game that starts isn't a failure", async () => {
  const src = readFileSync(new URL("settings.js", ui), "utf8"), step = /checkupdate: \(\) => \{[^\r\n]*?\} \}|checkupdate: \(\) => \{.*?\}, updatenow/.exec(src)[0].replace(/, updatenow$/, "");
  const run = (state, playing) => { const calls = []; new Function("d", "ask", "Updates", `return {${step}}`)({ update: { state }, status: { game_running: playing } }, (c) => calls.push(c), Updates).checkupdate(); return calls.length; };
  assert.deepEqual([run("idle", false), run("failed", false), run("looking", false), run("idle", true)], [1, 1, 0, 0]);
  const js = readFileSync(new URL("updates.js", ui), "utf8").replace("if (typeof module", "return Updates; if (typeof module"), state = { status: { game_running: true } }; let hear;
  const U = new Function("invoke", "listen", "document", "window", "setInterval", "SettingsPage", "state", "$", js)(async (c) => (c === "get_update" ? { now: "0.3.0", state: "idle" } : null), (_, f) => (hear = f), { addEventListener() {} }, {}, () => {}, { refresh() {} }, state, () => ({}));
  await U.start(); const said = (s) => { hear({ payload: { now: "0.3.0", state: s } }); return U.now.state; };
  assert.equal(said("failed"), "idle"); assert.equal(said("ready"), "ready"); state.status.game_running = false; assert.equal(said("failed"), "failed");
});
test("use of the window is told", async () => {
  const src = readFileSync(new URL("updates.js", ui), "utf8").replace("if (typeof module", "return Updates; if (typeof module");
  const open = async (update) => {
    const calls = [], on = {}, add = (ev, f) => (on[ev] = f);
    const U = new Function("invoke", "listen", "document", "setInterval", "$$", "SettingsPage", "state", "$", src)(async (c) => { calls.push(c); return c === "get_update" ? update : null; }, () => {}, { addEventListener: add }, () => {}, () => [], { refresh() {} }, {}, () => ({}));
    await U.start();
    return { calls, on };
  };
  const same = await open({ now: "0.3.1", state: "idle" });
  same.on.pointermove(); same.on.keydown(); assert.equal(same.calls.filter((c) => c === "window_used").length, 1, "not at every move");
  const none = await open(null); assert.deepEqual([none.calls, Object.keys(none.on)], [["get_update"], []]);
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
  assert.match(text(P.welcome()), /This records your voice\. Your videos also have the game and voice chat, like friends on Discord\. Music isn't recorded\./);
  show("you", { s: { voice_only: false } }); assert.match(text(P.welcome()), /This records your voice\. Your videos also have the PC's other sound, like friends on Discord\./);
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
  const title = (status) => { let html; new Function("$", "state", "SettingsPage", "redrawCard", "storageNote", "howMany", "older", `${room}\nroom();`)((s) => s === "#dash-storage", { status, settings: base, rates }, P, (_, h) => (html = h), () => "", () => "", () => ({ ids: [] })); return /title="([^"]*)"/.exec(html)[1]; };
  show("rec", { now: rates.now }); const n = [P.fits(40), P.fits(6)];
  P.use({ s: {} }); // the Settings page isn't open
  assert.deepEqual([title({ footage_gb: 3, cap_gb: 40, limit_gb: 40 }), title({ footage_gb: 3, cap_gb: 40, limit_gb: 6 })], n.map((x) => `Room for about ${x} games of 20 minutes`));
});
// With gold stars saving themselves a new player's limit is full of them in weeks.
test("the Games page says when saved highlights fill the limit, too", () => {
  const src = readFileSync(new URL("app.js", ui), "utf8").replaceAll("\r\n", "\n"), part = src.slice(src.indexOf("const NEW_GAMES = 3"), src.indexOf("\n}", src.indexOf("function storageNote()")) + 2);
  const says = (sessions, used = 15) => text(new Function("state", "gb", `${part}\nreturn storageNote();`)({ sessions, status: { cap_gb: 15, limit_gb: 15, footage_gb: used } }, (b) => `${(b / 1e9).toFixed(1)} GB`));
  const game = (gb, more) => ({ footage_bytes: gb * 1e9, goes: null, ...more }), many = (n, g) => Array.from({ length: n }, () => g), left = game(0.5, { footage_deleted: true });
  assert.match(says(many(31, left)), /^Saved highlights fill the whole limit \(15\.0 GB\)\. A new game's video stays only until the next game is finished\. Raise the limit or unsave some you don't need\./);
  assert.match(says([...many(24, left), game(3, { kept: true })]), /^Saved games and highlights fill the whole limit/);
  assert.match(says([game(2), ...many(20, left)], 12), /^Saved highlights fill 10\.0 GB of it\./);
  assert.match(says([game(2), game(15, { kept: true })], 17), /^Saved games fill the whole limit \(15\.0 GB\).*or unsave a game\./);
  assert.equal(says([game(2), game(1, { kept: true }), left], 3.5), "1 game saved · 1.0 GB");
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
test("a videos folder in OneDrive says that it is uploaded", () => {
  const says = (recordings_dir) => /This folder is in OneDrive, so your videos may be uploaded there/.test(text(show("room", { s: { recordings_dir } })));
  for (const dir of ["C:\\Users\\you\\OneDrive\\Videos\\Showcase", "C:\\Users\\you\\OneDrive - Some School\\Showcase", "D:\\onedrive"]) assert.ok(says(dir), dir);
  for (const dir of ["C:\\Users\\you\\Videos\\Showcase", "D:\\OneDriveBackup\\Showcase", "D:\\My OneDrive\\Showcase"]) assert.ok(!says(dir), dir);
});
// The app this one comes from isn't the place to ask about it: Windows' list of apps links there.
test("Windows' list of apps links to this app's own page", () => {
  const conf = JSON.parse(readFileSync(new URL("../app/tauri.conf.json", import.meta.url), "utf8"));
  assert.ok(conf.plugins.updater.endpoints[0].startsWith(conf.bundle.homepage + "/"));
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
  for (const s of [{ mic_device: "off" }, { record_audio: false }]) assert.equal(sw(s), false);
});
test("what stays in full quality: always said, and more of it only with the switch, which asks first", async () => {
  const av1 = { ...way(720, 30, "low"), quality: "av1", mbps: 5, gb_per_hour: (16 / 3 + 0.16) * 0.45 }, at = (keep_sharp, ui) => show("room", { now: av1, s: { keep_sharp }, ui });
  const sw = (h) => h.match(/aria-checked="(\w+)"[^>]*data-f="sharp"/)?.[1];
  assert.deepEqual([undefined, true, false].map((k) => sw(at(k))), ["true", "true", "false"]);
  for (const k of [true, false]) assert.match(text(at(k)), /The highlights from the last time you played stay in full quality until you play again on another day\. That's your chance to export one at its best\. Saved highlights in full quality/);
  // A line under the heading: as a row among the switches it looked like one.
  assert.match(at(true), /<\/h2><p class="se-lead">The highlights/); assert.match(text(at(true)), /Keep whole games in full quality Your newest 3 games, whole/);
  assert.match(text(at(true)), /Takes about 3\.5 GB more, plus 0\.5 GB for each game\./); assert.match(text(at(false)), /It would take about 3\.5 GB more/);
  assert.match(text(at(true, { sharp: true })), /the highlights of older ones\. It can't be undone\. Turn it off Leave it on/);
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
  assert.match(t, /This copies one small text file\. Send it to whoever gave you the app\. Copy feedback/); assert.doesNotMatch(t, /Show the file/);
  for (const said of [/your own scoreboard row where it didn't match, gaps in the video and how loud your mic was/, /when you changed one or deleted a game/]) assert.match(t, said);
  assert.match(t, /No video or sound\. Other players' names are taken out, except where you corrected one\. The app never sends anything itself\./);
  assert.match(t, /Add pictures of what you corrected/); assert.match(show("say"), /aria-checked="false" aria-label="Add pictures/); assert.match(show("say"), /aria-checked="true" aria-label="Ask me after/); assert.match(show("say", { s: { ask_feedback: false } }), /aria-checked="false" aria-label="Ask me after/);
  assert.match(text(show("say", { ui: { sent: "C:\\x\\a.txt" } })), /Send it to whoever gave you the app: press Ctrl\+V in your chat with them\. Show the file Copy again/);
  assert.match(app, /Copy a small text file and send it to whoever gave you the app\./); for (const x of [app, readFileSync(new URL("settings.js", ui), "utf8")]) assert.doesNotMatch(x, /our chat on Discord|paste (it )?on Discord/i);
});
test("how to start the game has a page of its own, and stays findable", () => {
  show("you"); assert.match(text(P.welcome()), /Next Fan-made\. Not affiliated with or endorsed by Embark Studios\.$/);
  const t = text(P.play());
  assert.match(t, /^Two ways to start Both record your games the same way\. .*1\. One icon does both Showcase \+ THE FINALS Double-click it on your desktop .*2\. Showcase first, then the game Showcase Play THE FINALS in Steam Open Showcase and leave it open You can minimize it\. Start THE FINALS in Steam /);
  // The same words in both places: with the app open, starting it in Steam is fine.
  assert.match(t, /If you start it in Steam and this app isn't open, you get no video and no stats\. .*Got it$/);
  assert.match(text(show("run")), /How to start the game Double-click this on your desktop, or open Showcase first and then start the game in Steam\. If you start it in Steam and this app isn't open, you get no video and no stats\./); assert.doesNotMatch(show("run"), /data-f="start"/);
  assert.match(app, /Marks\.shortcut\(\)/); for (const f of ["home", "games", "showcase", "progress"]) assert.match(readFileSync(new URL(f + ".js", ui), "utf8"), /noGames\("/, f);
});
// The owner, 29 December: one button instead of a time limit for how long games stay.
test("Clear older videos: only games from before the last night, and what it says is what goes", () => {
  const src = readFileSync(new URL("games.js", ui), "utf8").replaceAll("\r\n", "\n"), part = src.slice(src.indexOf("  function older() {"), src.indexOf("  async function clearOlder("));
  const DAY = 864e5, now = Date.now(), g = (id, days, more = {}) => ({ id, started_ms: now - days * DAY, goes: 1, footage_bytes: 1e9, ...more });
  const nights = (l) => [{ name: "Tonight", games: l.filter((s) => now - s.started_ms < DAY / 2) }];
  const { older, olderHtml } = new Function("state", "BestMoments", "gb", `${part}\nreturn { older, olderHtml };`)({ sessions: [g("new", 0), g("a", 2), g("b", 3), g("kept", 4, { goes: null, kept: true }), g("reads", 5, { reading: true }), g("again", 5, { reading_again: true }), g("gone", 6, { goes: null, footage_deleted: true, footage_bytes: 0 }), g("elsewhere", 7, { older: "E:/Old" })] }, { nights }, (n) => `${n / 1e9} GB`);
  assert.deepEqual(older(), { night: "Tonight", ids: ["a", "b"], kept: 1 });
  assert.match(text(olderHtml(older(), [2e9, 2])), /The full videos of 2 games from before tonight go\. That frees 2 GB ?\.\s*Tonight's games stay\. So do all stats, every highlight and the game you saved\./);
  assert.match(text(olderHtml({ night: "Saturday night", kept: 0 }, [1e9, 1])), /The full video of 1 game from before Saturday night goes\..*Saturday night's games stay\. So do all stats, every highlight\. .*Clear it/s);
});
// The owner, 28 December: friends "did not realize that the app automatically replaces old games".
test("that the app cleans up by itself is said in the same words on Games, in Settings and at the first start", () => {
  const words = /^The app cleans up by itself\. When it's full, the oldest videos make way for new ones\. Stats, saved games and saved highlights stay\.$/;
  assert.match(text(P.ROOM), words); for (const h of [show("room"), P.welcome()]) assert.ok(h.includes(P.ROOM));
  const games = readFileSync(new URL("games.js", ui), "utf8").replaceAll("\r\n", "\n"), room = /^  function room\(\)[^]*?^  }/m.exec(games)[0];
  const card = (more) => { let html; new Function("$", "state", "SettingsPage", "redrawCard", "storageNote", "howMany", "older", `${room}\nroom();`)((s) => s === "#dash-storage", { status: {}, settings: { ...base, ...more } }, P, (_, h) => (html = h), () => "", () => "", () => ({ ids: [] })); return html; };
  assert.ok(card().includes(P.ROOM)); assert.doesNotMatch(card({ limit_asks: "D:/Videos" }), /by itself/, "a full folder asks first: nothing goes until then");
  // Where they go is asked with it.
  assert.match(text(show("room", { ui: { folder: true } })), /New games go there\. The ones you have stay where they are, and in your list\. The app cleans up there by itself too\./);
});
test("the first start: how much room videos may take, in games", () => {
  show("you", { s: { storage_cap_gb: 15 } });
  assert.match(text(P.welcome()), /Space for videos Room for about 6 games\. The app cleans up by itself\. .* saved highlights stay\. − 15 GB \+/);
});
test("gold star highlights save themselves: on unless switched off, in Settings and at the first start", () => {
  const sw = (h) => h.match(/aria-checked="(\w+)"[^>]*data-f="stars"/)?.[1];
  for (const [s, on] of [[{}, "true"], [{ save_stars: true }, "true"], [{ save_stars: false }, "false"]]) { assert.equal(sw(show("room", { s })), on); assert.equal(sw(P.welcome()), on); }
  assert.match(text(show("room")), /Save my gold star highlights Truly great highlights get a gold star and are saved by themselves, so you never lose them\. Each takes up to half a GB, and you can always unsave one\./);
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
// A player had Spotify on, 27 December: music has no business in a recording.
test("music isn't recorded unless you pick everything you hear, and it says which voice chat it found", () => {
  const at = (o = {}) => show("rec", o), on = (h) => h.match(/aria-checked="true" data-f="hear-(\w+)"/)?.[1];
  assert.match(text(at()), /Sound The game, your mic and voice chat\. Music isn't recorded\. Discord in a browser and Steam's own voice chat aren't either\./); assert.equal(on(at()), "voice"); assert.equal(on(at({ s: { voice_only: undefined } })), "voice", "whoever has the app already too");
  assert.match(text(at()), /No voice chat is open right now\. The app finds Discord, TeamSpeak and Mumble by itself\./);
  assert.match(text(at({ status: { voice_apps: ["Discord", "TeamSpeak"] } })), /Found Discord and TeamSpeak\. Your friends will be in your videos, also music bots and streams in the call\./);
  assert.match(text(at({ status: { voice_apps: ["Discord"] } })), /Found Discord\. /);
  const all = at({ s: { voice_only: false }, status: { voice_apps: ["Discord"] } }); assert.equal(on(all), "all"); assert.match(text(all), /The game, your mic and everything else you hear, music too\./); assert.doesNotMatch(text(all), /Found|isn't recorded/);
  assert.match(text(at({ s: { mic_device: "off" } })), /Sound The game and voice chat\. Music isn't recorded\./);
  const off = text(at({ s: { record_audio: false } })); assert.match(off, /Sound is off/); assert.doesNotMatch(off, /voice chat/);
});
// An older Windows 10: nothing there may promise a mic or volumes of their own.
test("where Windows can't give the game's sound by itself, Settings and Welcome say what is recorded, and nothing that isn't", () => {
  const says = "Sound This Windows can't record the game's sound by itself. Your videos have everything you hear, Discord and music too. Your mic isn't recorded.", status = { whole_sound: true };
  const all = show("rec", { status }), t = text(all); assert.ok(t.includes(says), t); assert.doesNotMatch(t, /Music isn't|Say something|voice chat|equally loud/); assert.doesNotMatch(all, /f-mic/);
  show("you", { status, micQuiet: true }); assert.doesNotMatch(text(P.menu()), /Check your microphone/);
  const first = P.welcome(); assert.ok(text(first).includes(says)); assert.doesNotMatch(first, /f-mic|records your voice|turn each down/); assert.match(first, /data-f="done"/); assert.match(text(first), /Space for videos/);
  // All of it or nothing, on both pages.
  for (const html of [all, first]) assert.match(html, /aria-checked="true" data-f="hear-all">Everything you hear<.*aria-checked="false" data-f="hear-none">No sound</);
  const off = show("rec", { status, s: { record_audio: false } }); assert.match(text(off), /Your videos have no sound at all\./); assert.match(off, /aria-checked="true" data-f="hear-none"/); assert.doesNotMatch(text(off), /This Windows/); assert.ok(!text(show("rec", { status: { whole_sound: false } })).includes(says));
});
test("highlights from bot matches: a switch beside which games are recorded, on unless switched off", () => {
  const sw = (s) => show("rec", { s }).match(/aria-checked="(\w+)" aria-label="Highlights from bot matches" data-f="bots"/)?.[1];
  assert.deepEqual([{}, { bot_highlights: true }, { bot_highlights: false }].map(sw), ["true", "true", "false"]);
  together = true; assert.match(text(show("rec")), /Highlights from bot matches Shown on Home and in the montage too\. Off: only with their own game\./); together = false;
  assert.match(text(show("rec")), /Highlights from bot matches Shown on Home, in Highlights and in the montage\. Off: only on the game's own page\. Saved ones stay\./);
});
test("the first start says with which Effects setting names are read best, that the slanted display works too, and that it's still being worked on", () => {
  assert.match(text(P.effects()), /^Results are best read with in-game Effects on Low Low Higher On Low the game&#39;s display is straight.*On Medium or higher it&#39;s slanted and glows\. That works too.*work in progress\. Next$/);
  assert.doesNotMatch(text(P.play()), /Effects/, "on a page of its own");
  const src = readFileSync(new URL("settings.js", ui), "utf8"); assert.match(/async function finish[^]*?\n  }/.exec(src.replaceAll("\r\n", "\n"))[0], /innerHTML = effects\(\)/); assert.match(src, /low: \(\) => \{ root\.innerHTML = play\(\);/);
});
test("a second icon opens only the app: asked for at the first start and in Settings", () => {
  const put = (f, words) => `<button class="btn" data-f="${f}" >${words}</button>`, set = show("run", { icon: false, both: false }), first = P.play();
  assert.ok(set.includes(put("icon", "Put it on my desktop"))); assert.ok(set.includes(put("both", "Put it on my desktop"))); assert.ok(first.includes(put("icon", "Put the Showcase icon on my desktop"))); assert.ok(first.includes(put("both", "Put it on my desktop")));
  for (const html of [set, first]) { assert.match(html, /The Showcase icon on your desktop/); assert.match(html, /The Showcase \+ THE FINALS icon on your desktop/); }
  assert.match(text(set), /Open only Showcase .*This icon doesn't start the game\./);
  for (const f of ["icon", "both"]) { assert.match(show("run", { icon: true, both: true, [f]: null }), new RegExp(`data-f="${f}" disabled`), "not known yet"); assert.match(show("run", { icon: false, both: false, [f]: true }), /It's on your desktop/); assert.doesNotMatch(show("run", { [f]: true }), new RegExp(`data-f="${f}"`)); }
});
