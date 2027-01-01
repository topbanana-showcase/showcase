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
// One card of the page, and the line of a setting.
const card = (k, more) => new RegExp(`<section class="se-card" id="se-${k}">[^]*?</section>`).exec(show("all", more))[0], line1 = (html, t) => text(html.split('<div class="se-row ').find((r) => r.includes(`<h3>${t}</h3>`)) || "");
const options = (html, f) => [...new RegExp(`<select data-f="${f}"[^]*?</select>`).exec(html)[0].matchAll(/<option value="([^"]*)" (selected)?>([^<]*)/g)].map((m) => [m[3], !!m[2]]);

test("the HUD as it is in the game: said by whoever changed it, asked once at the start, and a shape from an older version stays", () => {
  const t = text(show("video")); assert.match(t, /Your settings in THE FINALS In THE FINALS, these are under Settings, Gameplay, Interface ?\. If you changed one there, set it the same here, or your stats may come out wrong\./); assert.match(t, /In-game HUD Scale .*Aspect Ratio \(In-game HUD\) .*Menu aspect ratio .*Stretched resolution/); assert.doesNotMatch(t, /HDR/);
  assert.match(text(show("video", { status: { game_hdr: true } })), /HDR is on in Windows/);
  const html = show("video", { s: { hud_size: 85, hud_shape: "2.3889:1", menu_shape: "21:9", stretched_from: "4:3" } });
  assert.match(html, /data-f="hudsize"[^>]*value="85"/); assert.equal(options(html, "hudshape").find((o) => o[1])[0], "2.38:1"); assert.equal(options(html, "menushape").find((o) => o[1])[0], "21:9"); assert.equal(options(html, "stretched").find((o) => o[1])[0], "4:3");
  const plain = show("video"); assert.deepEqual(["hudshape", "menushape", "stretched"].map((f) => options(plain, f).find((o) => o[1])[0]), ["Fill Screen", "16:9", "Not stretched"]);
  P.use({ s: base, rates: { choices: PROVEN, now: PROVEN[1], tracks: 0.1728, tracks_no_mic: 0.1296 } }); const first = text(P.welcome());
  assert.match(first, /set THE FINALS to English/); assert.match(first, /Did you change the HUD in THE FINALS\?/); assert.doesNotMatch(first, /HUD Scale/);
});
test("the dropdowns offer only what the app says it can do", () => {
  const html = show("video");
  assert.deepEqual(options(html, "height"), [["1080p, 2.5 GB a game", true]]);
  assert.doesNotMatch(html, /Frame rate/, "one rate is no choice");
  assert.deepEqual(options(show("video", { choices: [...PROVEN, way(1080, 60, "medium")] }), "fps"), [["30 fps, 2.5 GB a game", true], ["60 fps, 3.7 GB a game", false]]);
  assert.deepEqual(options(html, "quality"), [["Low, 1.6 GB a game", false], ["Medium, 2.5 GB a game", true]]);
  assert.doesNotMatch(html, /720p|1440p|tested/);
});
test("every way to save, once proven, is offered with its own numbers", () => {
  assert.equal(Object.keys(MBPS).length, 9);
  for (const v of ALL) {
    const html = show("video", { now: v, choices: ALL }), used = text(card("storage", { now: v, choices: ALL })), one = text(show("storage", { now: v, choices: ALL })), t = text(html);
    assert.deepEqual(options(html, "height").map((o) => o[0].split(",")[0]), ["720p", "1080p", "1440p"]);
    // Smaller: but for its best moments, and the newest 3 games not at all.
    const small = ((v.mbps + 0.16) * 0.45 + 0.1728) / 3, less = v.smaller ? ((v.recorded.bitrate / 1e6 - v.mbps) * 0.45) / 3 : 0, gigs = small + 0.3 * less, full = small + less;
    const n = 40 < 3 * full ? Math.floor(40 / full) : 3 + Math.floor((40 - 3 * full) / gigs);
    assert.equal(options(html, "quality").find((o) => o[1])[0], `${{ low: "Low", medium: "Medium", high: "High" }[v.quality]}, ${gigs.toFixed(1)} GB a game`);
    assert.equal(options(html, "height").find((o) => o[1])[0], `${v.height}p, ${gigs.toFixed(1)} GB a game`);
    assert.ok(n < 1 ? used.includes("too little room for one game") : used.includes(`40 GB fits about ${n} game`), used); assert.ok(one.includes(`A 20-minute game takes about ${gigs.toFixed(1)} GB.`), one); assert.equal(one.includes(`Right after you play it's about ${full.toFixed(1)} GB, until its stats are ready.`), v.smaller);
    assert.equal(/stay in full quality until you play on another day/.test(t), v.smaller);
    // Only the last evening's best moments: some three games'.
    const few = Math.max(Math.floor((40 - 0.9 * less) / small), Math.min(3, Math.floor(40 / (small + 0.3 * less))));
    const off = { now: v, choices: ALL, s: { keep_sharp: false } }, plain = text(card("storage", off)); assert.ok(few < 1 || plain.includes(`about ${few} game`), plain); assert.ok(text(show("storage", off)).includes(`A 20-minute game takes about ${small.toFixed(1)} GB.`));
    const adv = text(show("video", { now: v, choices: ALL, update: null })); assert.doesNotMatch(text(show("video", { now: v, choices: ALL, update: { now: "0.7.0", state: "idle" } })), /Recording quality|practice range games|For testing/, "only for whoever builds the app");
    assert.ok(adv.includes(`${v.recorded.height}p, ${v.recorded.fps} fps, ${v.recorded.bitrate / 1e6} Mbps`));
    assert.equal(/higher than usual/.test(adv), v.recorded.height > 1080 || v.fps > 30 || v.mbps > 16);
    assert.equal(/it can slow your game down/.test(t), v.fps === 120 || (v.height === 1440 && v.fps === 60));
  }
});
test("on an ultrawide screen the same choice isn't called higher than usual", () => {
  const full = way(1080, 30, "medium"), now = { ...full, mbps: 22, recorded: { ...full.recorded, bitrate: 21.5e6 } };
  const adv = (wide) => text(show("video", { now, update: null, rates: { choices: [now], now, tracks: 0.1728, tracks_no_mic: 0.1296, wide } }));
  assert.ok(adv(1.34375).includes("1080p, 30 fps, 22 Mbps") && !/higher than usual/.test(adv(1.34375)));
  assert.match(adv(1), /higher than usual/);
});
test("a pick keeps the rest as it was, or goes to the nearest there is", () => {
  show("all", { choices: ALL, now: way(1080, 60, "low") });
  assert.deepEqual(P.nearest("height", 720), { height: 720, fps: 60, quality: "low" });
  assert.deepEqual(P.nearest("quality", "high"), { height: 1080, fps: 60, quality: "high" });
  show("all", { choices: [...PROVEN, way(720, 30, "medium")], now: way(1080, 30, "low") });
  assert.deepEqual(P.nearest("height", 720), { height: 720, fps: 30, quality: "medium" });
});
test("AV1 is offered and explained only where the app lists it", () => {
  const av1 = { ...way(720, 30, "low"), quality: "av1", mbps: 5, gb_per_hour: (16 / 3 + 0.16) * 0.45 };
  const html = show("video", { now: av1, choices: [way(720, 30, "low"), av1, way(720, 30, "medium"), ...PROVEN] });
  assert.deepEqual(options(html, "quality"), [["Low, 1.2 GB a game", false], ["AV1, 1.4 GB a game", true], ["Medium, 1.6 GB a game", false]]);
  assert.match(text(html), /At 720p, small text gets harder to read/); assert.match(text(html), /AV1 looks nearly as good as Medium in a smaller file\./);
  const all = [way(720, 30, "low"), av1, way(720, 30, "medium"), ...PROVEN], at1080 = show("video", { choices: all });
  assert.doesNotMatch(at1080, /value="av1"|AV1/);
  const big = { ...av1, height: 1080, mbps: 11 }, both = show("video", { choices: [...all, big] });
  assert.match(both, /value="av1" >AV1, /);
  assert.doesNotMatch(show("video"), /AV1/); // a PC that can't make it
});
test("Quality on the card: three by size, or your own pick, and what it's recorded and saved in", () => {
  const av1 = { ...way(720, 30, "low"), quality: "av1", mbps: 5, gb_per_hour: (16 / 3 + 0.16) * 0.45 }, big = { ...av1, height: 1080, mbps: 11, gb_per_hour: (32 / 3 + 0.16) * 0.45 };
  const six = [way(720, 30, "low"), av1, way(720, 30, "medium"), PROVEN[0], big, PROVEN[1]], at = (now, choices = six) => card("video", { now, choices }), names = (h) => options(h, "preset").map((o) => o[0].split(",")[0] + (o[1] ? "!" : ""));
  // Normal is what a new install saves, on a PC with AV1 and on one without.
  assert.match(rust, /pub const NEW: SaveAs = small\(Level::Av1\);/);
  assert.deepEqual(names(at(av1)), ["Small", "Normal!", "High"]); assert.deepEqual(names(at(way(720, 30, "medium"), six.filter((c) => c.quality !== "av1"))), ["Small", "Normal!", "High"]);
  assert.deepEqual(names(at(PROVEN[1])), ["Small", "Normal", "High!"]); assert.deepEqual(names(at(big)), ["Small", "Normal", "High", "My own pick!"]); assert.deepEqual(names(at(PROVEN[1], [PROVEN[1]])), ["Normal!"]);
  assert.match(text(at(av1)), /Quality Games are recorded in \d+p\. Pick what they.re saved in after that\. Higher looks better, but takes more space\. Small, 1\.2 GB a game Normal, 1\.4 GB a game High, 2\.5 GB a game/);
  // That it's true is settings.rs': nothing is recorded below.
  assert.match(rust, /let height = self\.height\.max\(FULL\.height\);/); assert.match(rust, /pub const FULL: SaveAs = SaveAs \{ height: 1080,/);
  assert.match(text(show("video")), /Quality Games are recorded in \d+p\. Pick what they.re saved in after that\. Your stats stay the same\./);
});
test("a choice from an older version is shown as it is, and stays until switched", () => {
  const now = { height: 1440, fps: 120, quality: null, mbps: 40, recorded: { height: 1440, fps: 120, bitrate: 40e6 }, smaller: false, gb_per_hour: 18.07 };
  const html = show("video", { now });
  assert.match(text(html), /Your current setting 1440p, 120 fps, 6\.\d GB a game\. This is from an older version of Showcase\./);
  assert.doesNotMatch(html, /data-f="(height|fps|quality)"/);
  assert.match(card("video", { now }), /<option value="own" selected>My own pick, 6\.\d GB a game</);
  assert.deepEqual(P.nearest("quality", "medium"), { height: 1080, fps: 30, quality: "medium" });
  // As the app lists them, 720p first: it was as near, and older games would be shrunk to it.
  show("all", { now, choices: [way(720, 30, "low"), way(720, 30, "medium"), ...PROVEN] });
  assert.deepEqual(P.nearest("quality", "medium"), { height: 1080, fps: 30, quality: "medium" });
});
test("modes picked by hand in an older version stay, and are named", () => {
  const html = card("video", { s: { record_filter: "custom", record_modes: ["Ranked", "Quick Cash"] } });
  assert.match(text(html), /Which games Only Ranked, Quick Cash\. Other modes aren't recorded and get no stats\./);
  assert.match(html, /aria-checked="true" data-f="games-custom"/);
  assert.doesNotMatch(show("all"), /games-custom|Other modes/);
  assert.match(text(card("video", { s: { record_filter: "ranked" } })), /Other modes aren't recorded and get no stats\./, "said to whoever picks it");
});
test("older games are offered only when they would get smaller, and asked first", () => {
  const older = { games: 8, bytes: 9.7e9 }, low = { now: way(1080, 30, "low") };
  assert.doesNotMatch(show("storage", { older }), /Games you already have/);
  assert.doesNotMatch(show("storage", { ...low, older: { games: 0, bytes: 0 } }), /Games you already have/);
  assert.match(text(show("storage", { ...low, older })), /8 older games are not compressed yet\. Compress them/);
  assert.match(text(show("storage", { ...low, older: { games: 1, bytes: 1.2e9 } })), /1 older game is not compressed yet/);
  assert.match(text(show("storage", { ...low, older, ui: { older: true } })), /This frees about 9\.7 GB\. It can't be undone\./);
});
test("shrinking stays in Settings: how far it is, that it waits for the game, and what it saved", () => {
  const v = { now: ["a", 45], left: 14, done: Array(8).fill({}), saved: 11.3e9, paused: false, game: () => ({ map: "Seoul" }) };
  assert.match(text(show("storage", { shrinking: v })), /Compressing videos 8 done, 14 to go\. That saved 11(\.3)? GB so far\. Now Seoul, 45%\. See them/);
  assert.match(text(show("storage", { shrinking: { ...v, now: null, paused: true } })), /Paused while THE FINALS is open\./);
  assert.match(text(show("storage", { shrinking: { ...v, now: null, left: 0 } })), /Compressed videos 8 games are smaller now\. That saved 11(\.3)? GB\. See them/);
  assert.doesNotMatch(text(show("storage", { shrinking: { ...v, now: null, left: 0, done: [] } })), /[Ss]hr[iu]nk/);
  const none = { ...v, now: null, left: 0, done: [], failed: 2 }, said = /This PC couldn't compress 2 games, so the file stays large\./;
  assert.match(text(show("storage", { shrinking: none })), said, "a PC without the parts for it isn't silent");
  assert.match(text(show("storage", { shrinking: { ...v, failed: 2 } })), said);
});
test("space: the steps, from any number, and the question before videos go", () => {
  assert.deepEqual([P.step(40, 1), P.step(40, -1), P.step(15, 1), P.step(15, -1), P.step(400, 1), P.step(600, -1), P.step(500, -1), P.step(10, -1), P.step(7, -1), P.step(7, 1)], [60, 30, 20, 10, 500, 500, 400, 10, 7, 10]);
  assert.doesNotMatch(show("all", { ui: { lower: 20, lose: 0 } }), /This removes/);
  const html = show("all", { ui: { lower: 20, lose: 3 } });
  assert.match(text(html), /20 GB .*This deletes your 3 oldest videos\. Delete them Keep them/);
  assert.match(text(show("all", { ui: { lower: 20, lose: 1 } })), /your oldest video\. Delete it Keep it/);
  assert.match(show("all", { s: { storage_cap_gb: 10 } }), /data-f="less"[^>]* disabled/);
});
// 26 December: + went on to 3400 GB with room for 48.
test("space: + ends at what the drive has room for", () => {
  const plus = (o) => /data-f="more"[^>]* disabled/.test(show("all", o)), st = { footage_gb: 30, cap_gb: 40, limit_gb: 40 };
  assert.equal(plus({}), false, "not known yet"); assert.equal(plus({ status: st, folder: { free_gb: 23.4 } }), false);
  assert.equal(P.up(40), 48, "30 there, 23 free, 5 stay free"); show("all", { status: st, folder: { free_gb: 500 } }); assert.equal(P.up(40), 60);
  assert.equal(plus({ s: { storage_cap_gb: 48 }, status: { ...st, cap_gb: 48, limit_gb: 48 }, folder: { free_gb: 23.4 } }), true);
  assert.equal(plus({ s: { storage_cap_gb: 60 }, status: { ...st, cap_gb: 60, limit_gb: 48.2 } }), true); assert.equal(P.up(60), 60, "it never goes down by itself");
  assert.equal(plus({ status: { ...st, folder_waits: true }, folder: { free_gb: 1 } }), false, "that is about the folder before");
  assert.match(readFileSync(new URL("../app/src/store.rs", import.meta.url), "utf8"), /DRIVE_SPARE_BYTES: u64 = 5_000_000_000;/);
  // The first start too.
  show("all", { folder: { free_gb: 25.5 } }); assert.match(P.welcome(), /data-f="more"[^>]* disabled/); assert.match(text(P.welcome()), /The drive has room for only 20 GB now\./);
});
test("a full drive and a missing folder are said", () => {
  assert.match(text(show("all", { status: { limit_gb: 12 } })), /The drive has room for only 12 GB now/);
  // The games are counted for the room there is.
  const low = text(show("all", { status: { limit_gb: 6, cap_gb: 40 } })), n = P.fits(6);
  assert.ok(n < P.fits(40)); assert.ok(low.includes(`The drive has room for only 6.0 GB now, about ${n} game`), low); assert.doesNotMatch(low, /fits about/);
  // Just raised: what the app says is still for the limit before.
  assert.match(text(show("all", { s: { storage_cap_gb: 60 }, status: { limit_gb: 40, cap_gb: 40 } })), /60 GB fits about/);
  const html = show("all", { status: { folder_missing: ["D:\\Videos", "C:\\Users\\me"] } });
  assert.match(text(html), /This folder can't be opened\. New games go to C:\\Users\\me until its drive is back\. Try again/);
  // The card itself says so, in red; without trouble the folder is a page further.
  assert.match(html, /<div class="se-row bad"><div class="se-line"><div class="se-t"><h3>Videos folder/); assert.doesNotMatch(show("all"), /Videos folder/); assert.match(show("storage"), /Videos folder/);
});
test("the mic: red only when it should be heard and isn't", () => {
  const mic = (o) => { const h = card("sound", o); return [/se-row bad"><div class="se-line"><div class="se-t"><h3>Microphone/.test(h), line1(h, "Microphone")]; };
  const quiet = mic({ micQuiet: true }); assert.equal(quiet[0], true); assert.match(quiet[1], /Showcase didn't hear you in your last game\. Say something\./);
  assert.equal(mic({ ui: { mic: "silent", test: true } })[0], true);
  assert.equal(mic({ micQuiet: true, ui: { mic: "heard" } })[0], false);
  for (const s of [{ mic_device: "off" }, { record_audio: false }, { game_only: true }]) assert.equal(mic({ micQuiet: true, s })[0], false);
  // The app listens only when it's asked to: until then there is a button, and no bar.
  assert.match(show("all"), /data-f="test">Test</); assert.doesNotMatch(show("all"), /f-mic-bar/);
  const on = show("all", { ui: { test: true } }); assert.match(on, /id="f-mic-bar"/); assert.match(text(on), /Microphone Say something\. The bar moves when Showcase hears you\./); assert.doesNotMatch(on, /data-f="test"/); assert.match(on, /id="f-mic-bar"[^]*data-f="stop">Stop</, "and a way back out");
  const off = show("all", { s: { mic_device: "off" }, ui: { test: true } }); assert.match(off, /id="f-mic"/); assert.doesNotMatch(off, /f-mic-bar|data-f="test"|Say something/);
  assert.doesNotMatch(show("all", { s: { record_audio: false } }), /id="f-mic"/);
});
test("the benchmark: waiting, running, and its result in plain words", () => {
  const at = (status, ui) => text(show("video", { status, ui }));
  assert.match(at({}), /how many FPS recording costs you\. You play in the practice range for 6 minutes, and that round isn't saved\./);
  assert.match(at({}, { bench: true }), /Start Cancel Press Start\. You can open the game before or after\. .*Settings, Video ?\. Set In-Game Performance Overlay to Advanced, turn VSync off and set Frame Rate Limit as high as it goes\. .*practice range and play for 6 minutes\. Don't start a match, because it wouldn't be saved\. .*top right of the screen clear.*Don't go back to the main menu.*Come back here for the result\./);
  assert.equal((show("video", { status: {}, ui: { bench: true } }).match(/<li>/g) || []).length, 5);
  // Start is pressed: the rest of the steps stay to be read.
  const wait = at({ benchmark_waiting: true }); assert.match(wait, /to Advanced.*It starts automatically when you play\. It turns off after 30 minutes without a game, or when you close Showcase\./); assert.doesNotMatch(wait, /Press Start/);
  // Started in the middle of a game: that one is left alone.
  const next = at({ benchmark_waiting: true, benchmark_next: true }); assert.match(next, /You already have a round in this game, so the benchmark waits for your next one\./); assert.doesNotMatch(next, /starts automatically/);
  assert.match(at({ overhead_test: "Benchmark running, 4:12 left." }), /Stop Benchmark running, 4:12 left\. Keep playing/);
  assert.match(at({ overhead_test: "Benchmark running, 4:12 left.", benchmark_unread: true }), /4:12 left\. Showcase can't see your FPS right now\. Set the game's In-Game Performance Overlay to Advanced/);
  const said = (w, o, sway) => text(P.result({ with: w, without: o, sway }));
  assert.match(said(140, 145.2, 2), /140 FPS while recording and 145 FPS without recording\. So recording costs about 5 FPS\. Checking your FPS may use a little performance too/);
  assert.match(said(144, 145, 3), /no real difference/);
  assert.match(said(130, 150, 25), /changed too much to give a result/);
  assert.match(said(100, 150, 25), /costs about 50 FPS/, "far more than chance");
  assert.match(said(150, 145, 2), /made no difference/);
  assert.match(said(null, null, 0), /couldn't see your FPS often enough last time, so there's no result\. Set .* to Advanced/);
  assert.match(at({ benchmark: { at_ms: Date.now(), with: 140, without: 145, sway: 1 } }), /Run again .*Today/);
});
test("updates: the version, what goes on and one button, behind You and the app", () => {
  const u = (state, more) => ({ now: "0.3.0", state, version: state === "ready" ? "0.3.1" : null, asked: false, ...more });
  const html = (update, more) => { show("app", { update, ...more }); return P.version(); }, at = (...a) => text(html(...a)).replace(" What's new", ""), off = (h) => /aria-disabled="true"/.test(h);
  const open = { status: { game_running: true } }, closed = /^Version 0\.3\.0 Showcase doesn't check for updates while you play\. Close THE FINALS first$/;
  assert.match(at(u("idle")), /^Version 0\.3\.0 Updates automatically when you're not playing\. Check for updates$/);
  assert.match(at(u("idle"), { s: { auto_update: false } }), /^Version 0\.3\.0 Automatic updates are off\. Check for updates$/);
  assert.match(at(u("looking")), /Checking for updates… Check for updates$/); assert.ok(off(html(u("looking"))) && !off(html(u("idle"))));
  assert.match(at(u("newest")), /You have the newest version\. Check for updates$/);
  assert.match(at(u("failed")), /Couldn't check for updates\. Check your internet connection, or try again later\. Check for updates$/);
  for (const s of ["idle", "newest", "failed"]) { assert.match(at(u(s), open), closed); assert.ok(off(html(u(s), open))); }
  assert.match(at(u("ready")), /Version 0\.3\.1 is ready\. It installs when you're not playing\. Update now$/);
  assert.match(at(u("ready"), { s: { auto_update: false } }), /Version 0\.3\.1 is ready\. Update now$/);
  assert.match(at(u("ready", { asked: true })), /It installs as soon as Showcase is done with what it's doing\.$/);
  assert.match(at(u("ready", { asked: true }), open), /It installs when you close THE FINALS\.$/);
  // The sign at the top: only when one is ready, and a button only when it wouldn't go in by itself.
  const sign = (...a) => text(Updates.sign(...a));
  for (const s of ["idle", "looking", "newest", "failed"]) assert.equal(sign(u(s), true, false), ""); assert.equal(sign(null, true, false), "");
  assert.equal(sign(u("ready"), true, false), "0.3.1 is ready Update now"); assert.equal(sign(u("ready"), true, true), "0.3.1 installs when you close THE FINALS");
  assert.equal(sign(u("ready"), false, true), "0.3.1 is ready Update now"); assert.equal(sign(u("ready", { asked: true }), false, true), "0.3.1 installs when you close THE FINALS");
  assert.doesNotMatch(at(u("ready", { version: "<b>1" })), /<b>/);
  // The card has the switch and the version, and a word only when there is news.
  const own = (update, more) => card("app", { update, ...more });
  assert.match(text(own(u("idle"))), /Update automatically Installs new versions when you're not playing Version 0\.3\.0 What's new$/); assert.doesNotMatch(own(u("idle")), /checkupdate|updatenow/);
  assert.match(text(own(u("ready"))), /Version 0\.3\.0 Version 0\.3\.1 is ready\. It installs when you're not playing\. Update now$/); assert.doesNotMatch(own(u("ready", { asked: true })), /updatenow/);
  assert.match(own(u("idle")), /aria-checked="true" aria-label="Update automatically"/); assert.match(own(u("idle"), { s: { auto_update: false } }), /aria-checked="false" aria-label="Update automatically"/);
  assert.match(text(show("app", { update: u("idle") })), /Version 0\.3\.0 What's new Updates automatically when you're not playing\. Check for updates If something is wrong/);
});
test("going back: one quiet button with the version, one question that says what stays, and what goes on then", () => {
  const u = (more) => ({ now: "0.6.4", state: "idle", version: null, asked: false, before: "0.6.3", by_hand: false, going_back: false, left: null, stuck: false, ...more });
  const at = (update, more) => { show("app", { update, ...more }); return text(P.version()).replace(" What's new", ""); }, open = { status: { game_running: true } };
  assert.match(at(u()), /^Version 0\.6\.4 Updates automatically when you're not playing\. Check for updates Go back to 0\.6\.3$/);
  assert.doesNotMatch(at(u({ before: null })), /[Gg]o back/); // the first version that keeps one, or a new player
  assert.match(at(u({ state: "ready", version: "0.6.5" })), /Update now Go back to 0\.6\.3$/); assert.doesNotMatch(at(u({ state: "ready", version: "0.6.5", asked: true })), /Go back/);
  assert.match(at(u({ going_back: true })), /Goes back to 0\.6\.3 as soon as Showcase is done with what it's doing\.$/); assert.match(at(u({ going_back: true }), open), /Goes back to 0\.6\.3 when you close THE FINALS\.$/);
  assert.match(at(u({ stuck: true })), /Going back didn't work, so nothing changed\. Check for updates Go back/);
  // In the older version: the one that was left waits for a yes, and says so.
  const left = (more) => u({ now: "0.6.3", before: null, left: "0.6.4", ...more });
  assert.match(at(left()), /^Version 0\.6\.3 You went back from 0\.6\.4\. The next one will install automatically\. Check for updates$/); assert.match(at(left(), { s: { auto_update: false } }), /Automatic updates are off\./);
  assert.match(at(left({ state: "ready", version: "0.6.4" })), /Version 0\.6\.4 is ready\. You went back from this version, so it's only installed if you click Update now\. Update now$/); assert.match(at(left({ state: "ready", version: "0.6.5" })), /It installs when you're not playing\./);
  assert.equal(text(Updates.sign(left({ state: "ready", version: "0.6.4" }), true, true)), "0.6.4 is ready Update now"); assert.equal(Updates.sign(u({ state: "ready", version: "0.6.5", going_back: true }), true, false), "");
  // Too little room: it waits, and says for what. Nothing says it installs soon.
  const full = u({ state: "ready", version: "0.6.5", full: true, asked: true });
  assert.match(at(full), /Version 0\.6\.5 is ready, but your drive is too full\. Free up 300 MB to install it\./); assert.equal(text(Updates.sign(full, true, false)), "0.6.5 needs more room on your drive");
  // The question.
  const ask = text(Updates.backHtml(u())), old = text(Updates.backHtml(u({ now: "0.6.3", before: "0.6.2", by_hand: true })));
  assert.match(ask, /^Go back to 0\.6\.3\? Showcase closes for a few seconds and opens again as version 0\.6\.3\. You keep your games, videos and settings\. 0\.6\.4 won't be installed again automatically, but the version after it will\. Go back Cancel$/);
  assert.match(old, /After that it won't update automatically\. When you want a newer version, click Check for updates here\./); assert.doesNotMatch(Updates.backHtml(u({ before: "<b>1" })), /<b>1/);
});
test("only a yes goes back", async () => {
  const src = readFileSync(new URL("settings.js", ui), "utf8"), step = /goback: async \(\) => \{[^\r\n]*\},/.exec(src)[0].slice(0, -1), was = globalThis.ask;
  const run = async (answer) => { const calls = []; globalThis.ask = async () => answer; await new Function("d", "ask", "Updates", `return {${step}}`)({ update: { before: "0.6.3" } }, (c) => calls.push(c), Updates).goback(); return calls; };
  assert.deepEqual([await run("back"), await run(""), await run(null)], [["go_back"], [], []]); globalThis.ask = was;
});
test("keeping the practice range: only a copy that isn't installed offers it", () => {
  assert.match(text(show("video", { update: null })), /Keep practice range games For testing\./); assert.match(show("video", { update: null, s: { keep_range: true } }), /aria-checked="true" aria-label="Keep practice range/);
  for (const update of [undefined, { state: "none", now: "0.6.3" }]) assert.doesNotMatch(show("video", { update }), /practice range games/);
});

test("a copy that isn't installed says it gets no updates; before the app answers there is nothing", () => {
  show("all", { update: null }); assert.equal(text(P.version()), "Showcase What's new This copy of Showcase can't update. To get updates, install it with the installer."); assert.doesNotMatch(P.version(), /class="btn/);
  // The notes are beside the version.
  assert.match(P.version(), /<a class="se-link" href="#\/settings\/new">What's new<\/a>/); assert.match(text(card("app", { update: null })), /This copy can't update What's new$/);
  assert.doesNotMatch(card("app", { update: null }), /Update automatically/);
  show("app"); assert.equal(P.version(), ""); assert.doesNotMatch(P.page(), /se-ver/); assert.doesNotMatch(card("app"), /Version|Update/);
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
  const at = (s, ui) => text(show("app", { s, ui }));
  assert.match(at({}), /They can show chat and your friends' names, and take up to 3 GB\./); assert.doesNotMatch(at({}), /where your videos go/);
  assert.match(at({ diagnostics: true }), /They're in the folder diagnostics ?, where your videos go\./);
  assert.match(at({ diagnostics: true }, { pics: 1.2e9 }), /This also deletes the pictures saved so far, 1\.2 GB\. Turn it off Leave it on/);
  const src = readFileSync(new URL("settings.js", ui), "utf8").replaceAll("\r\n", "\n"), steps = src.slice(src.indexOf("    pics: async"), src.indexOf("    tobench:"));
  const run = async (on, extra, press) => {
    const saved = [], DO = new Function("d", "ui", "ask", "save", "draw", `return {${steps}};`)({ s: { diagnostics: on } }, {}, async () => ({ extra }), (p) => saved.push(p.diagnostics), () => {});
    await DO.pics(); if (press) { assert.equal(saved.length, 0); await DO[press](); }
    return saved;
  };
  assert.deepEqual([await run(false, 0), await run(true, 0), await run(true, 5, "picsoff"), await run(true, 5, "picson")], [[true], [false], [false], []]);
  assert.match(text(show("storage", { space: { parts: Object.fromEntries(["full", "small", "kept", "clips", "pictures", "stats", "other"].map((k) => [k, { bytes: 1, count: 0 }]).concat([["extra", { bytes: 1.2e9, count: 0 }]])), total: 2e9, older: 0, free: 1e9, drive: 2e9 } })), /Extra pictures for when your stats come out wrong 1\.2 GB/);
});
test("the first start: Done waits for a name", () => {
  show("all", { s: { player_name: "" } });
  assert.match(P.welcome(), /data-f="done" disabled/); assert.match(card("app", { s: { player_name: "" } }), /se-row bad"><div class="se-line"><div class="se-t"><h3>Your name in the game[^]*Type your name so Showcase knows which elims are yours\./);
  show("all"); assert.doesNotMatch(P.welcome(), /disabled/);
  assert.match(text(P.welcome()), /Records your voice\. Your videos also have the game and voice chat, but no music\./);
  show("all", { s: { voice_only: false } }); assert.match(text(P.welcome()), /Records your voice\. Your videos also have everything else you hear, including music\./);
});
test("another folder keeps the games in the list, and says when it's used", () => {
  assert.match(text(show("storage", { ui: { folder: true } })), /New games will go to the new folder\. The games you already have stay where they are and stay in your list\./);
  const s = { older_dirs: ["C:\\Old"] }, old = /Games in your old folder stay there and don't count toward the limit\./, wait = /Showcase switches to it /;
  const moved = text(show("storage", { s })), waits = text(show("storage", { s, status: { folder_waits: true } })), never = text(show("storage"));
  assert.match(moved, old); assert.doesNotMatch(moved, wait);
  assert.match(waits, wait); assert.doesNotMatch(waits, old);
  assert.match(waits, /Showcase switches to it in a few minutes, once it's done with a video\./, "the game is closed: a video is being shrunk");
  assert.match(text(show("storage", { s, status: { folder_waits: true, game_running: true } })), /Showcase switches to it once your game is over\./);
  assert.doesNotMatch(never, old); assert.doesNotMatch(never, wait);
  assert.match(text(show("storage", { s: { older_dirs: ["C:\\Old", "E:\\Older"] } })), /Games in your old folders stay there and don't count toward the limit\./);
});
test("a folder with more videos than the limit allows asks before any of them goes", () => {
  const at = (full, s) => text(card("storage", { full, s }));
  assert.match(at({ loses: 12, used_gb: 62 }), /There are more videos there than your limit allows\. The 12 oldest would be deleted\. Raise the limit to 80 GB Delete them Cancel/);
  assert.match(at({ loses: 1, used_gb: 398 }), /The oldest one would be deleted\. Raise the limit to 500 GB Delete it Cancel/);
  assert.doesNotMatch(at({ loses: 3, used_gb: null }), /Raise/, "the drive itself is full");
  assert.match(at({ loses: 12, used_gb: 62, now: true }), /more videos here than your limit allows\. The 12 oldest would be deleted, but not until you choose\. Raise the limit to 80 GB Delete them(?! Cancel)/);
  // It stands on the card itself, so it's never out of sight; and where the folder is.
  assert.match(text(show("storage", { full: { loses: 12, used_gb: 62, now: true } })), /but not until you choose/);
});
test("what takes the space is counted again when videos went or the folder changed", () => {
  const src = readFileSync(new URL("settings.js", ui), "utf8").replaceAll("\r\n", "\n"), body = /^  function refresh\(\)[^]*?^  }/m.exec(src)[0];
  const counts = (was, now) => { let n = 0; new Function("here", "first", "d", "state", "Games", "ui", "closeDiff", "draw", "loadSpace", `${body}\nrefresh();`)(() => true, false, { status: was }, { status: now }, { shrinking() {} }, {}, () => {}, () => {}, () => n++); return n; };
  const at = (footage_gb, folder = "A") => ({ footage_gb, folder });
  assert.deepEqual([counts(at(30), at(20)), counts(at(30), at(30, "B")), counts(at(30), at(30)), counts(at(30), at(30.1)), counts(null, at(30))], [1, 1, 0, 0, 0]);
});
test("the Games page counts what fits as Settings does", () => {
  const src = readFileSync(new URL("games.js", ui), "utf8").replaceAll("\r\n", "\n"), room = /^  function room\(\)[^]*?^  }/m.exec(src)[0], rates = { now: { ...way(720, 30, "low") }, tracks: 0.1728, tracks_no_mic: 0.1296 };
  const title = (status) => { let html; new Function("$", "state", "SettingsPage", "redrawCard", "storageNote", "howMany", "roomFor", "older", `${room}\nroom();`)((s) => s === "#dash-storage", { status, settings: base, rates }, P, (_, h) => (html = h), () => "", () => "", () => "", () => ({ ids: [] })); return /title="([^"]*)"/.exec(html)[1]; };
  show("app", { now: rates.now }); const n = [P.fits(40), P.fits(6)];
  P.use({ s: {} }); // the Settings page isn't open
  assert.deepEqual([title({ footage_gb: 3, cap_gb: 40, limit_gb: 40 }), title({ footage_gb: 3, cap_gb: 40, limit_gb: 6 })], n.map((x) => `Room for about ${x} games of 20 minutes`));
});
// With gold stars saving themselves a new player's limit is full of them in weeks.
test("the Games page says when saved highlights fill the limit, too", () => {
  const src = readFileSync(new URL("app.js", ui), "utf8").replaceAll("\r\n", "\n"), part = src.slice(src.indexOf("const NEW_GAMES = 3"), src.indexOf("\n}", src.indexOf("function storageNote()")) + 2);
  const says = (sessions, used = 15) => text(new Function("state", "gb", `${part}\nreturn storageNote();`)({ sessions, status: { cap_gb: 15, limit_gb: 15, footage_gb: used } }, (b) => `${(b / 1e9).toFixed(1)} GB`));
  const game = (gb, more) => ({ footage_bytes: gb * 1e9, goes: null, ...more }), many = (n, g) => Array.from({ length: n }, () => g), left = game(0.5, { footage_deleted: true });
  assert.match(says(many(31, left)), /^Saved highlights fill the whole limit \(15\.0 GB\)\. Until there's more room, each new game replaces the video of the one before\. Raise the limit or remove some you don't need from Saved\./);
  assert.match(says([...many(24, left), game(3, { kept: true })]), /^Saved games and highlights fill the whole limit/);
  assert.match(says([game(2), ...many(20, left)], 12), /^Saved highlights fill 10\.0 GB of it\./);
  assert.match(says([game(2), game(15, { kept: true })], 17), /^Saved games fill the whole limit \(15\.0 GB\).*or remove a game from Saved\./);
  assert.equal(says([game(2), game(1, { kept: true }), left], 3.5), "", "with room left there is nothing to say");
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
  const says = (recordings_dir) => /This folder is in OneDrive, so your videos may be uploaded there/.test(text(show("storage", { s: { recordings_dir } }))) && /This folder is in OneDrive/.test(text(show("all", { s: { recordings_dir } })));
  for (const dir of ["C:\\Users\\you\\OneDrive\\Videos\\Showcase", "C:\\Users\\you\\OneDrive - Some School\\Showcase", "D:\\onedrive"]) assert.ok(says(dir), dir);
  for (const dir of ["C:\\Users\\you\\Videos\\Showcase", "D:\\OneDriveBackup\\Showcase", "D:\\My OneDrive\\Showcase"]) assert.ok(!says(dir) && !/OneDrive, so/.test(text(show("all", { s: { recordings_dir: dir } }))), dir);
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
  const html = show("all", { s: { player_name: `"><b>x` } });
  assert.match(html, /value="&quot;&gt;&lt;b&gt;x"/); assert.doesNotMatch(html, /<b>x/);
  assert.doesNotMatch(show("storage", { s: { recordings_dir: "D:\\<i>a" } }), /<i>a/);
});
test("plain words, no dashes", () => {
  for (const tab of ["all", "video", "sound", "storage", "app", "say"]) assert.doesNotMatch(text(show(tab)), /[–—]|bitrate|OCR|encoder|overhead|diagnostic/i);
});
test("see the difference: one closed row, only where something gets smaller", () => {
  assert.match(text(show("all")), /See the difference Compare/);
  assert.doesNotMatch(show("all"), /se-diff/);
  assert.doesNotMatch(show("all", { choices: [way(1080, 30, "medium")] }), /See the difference/);
  const open = show("all", { ui: { diff: true } }), over = open.slice(0, open.indexOf('<div class="se-cards">'));
  assert.match(over, /<div id="se-diff"><\/div>/, "over the cards"); assert.match(text(over), /^See the difference Close The same 5 seconds of your last game, saved in two ways\. Drag the line\. Click the picture to pause it\.$/); assert.doesNotMatch(open, /data-f="diff"/);
  assert.match(text(show("all", { ui: { diff: "None <b> left" } })), /None &lt;b&gt; left/);
  assert.match(text(show("all", { status: { game_running: true }, ui: { diff: true } })), /Close THE FINALS to see this\./);
  assert.doesNotMatch(show("all", { status: { game_running: true }, ui: { diff: true } }), /se-diff|data-f="diff"/);
});
test("matching the voices: on unless switched off, and only there with two voices recorded", () => {
  const sw = (s) => /data-f="same"/.test(show("all", { s })) && show("all", { s }).match(/aria-checked="(\w+)"[^>]*data-f="same"/)[1];
  assert.equal(sw({}), "true"); assert.equal(sw({ same_level: true }), "true"); assert.equal(sw({ same_level: false }), "false");
  for (const s of [{ mic_device: "off" }, { record_audio: false }]) assert.equal(sw(s), false);
});
test("what stays in full quality: always said, and more of it only with the switch, which asks first", async () => {
  const av1 = { ...way(720, 30, "low"), quality: "av1", mbps: 5, gb_per_hour: (16 / 3 + 0.16) * 0.45 }, at = (keep_sharp, ui) => show("video", { now: av1, s: { keep_sharp }, ui });
  const sw = (h) => h.match(/aria-checked="(\w+)"[^>]*data-f="sharp"/)?.[1];
  assert.deepEqual([undefined, true, false].map((k) => sw(at(k))), ["true", "true", "false"]);
  for (const k of [true, false]) assert.match(text(at(k)), /Highlights from the last day you played stay in full quality until you play on another day\. If you want to export one, it looks best before then\. Saved highlights in full quality/);
  // A line under the heading: as a row among the switches it looked like one.
  assert.match(at(true), /<\/h2><p class="se-lead">Highlights from/); assert.match(text(at(true)), /Keep whole games in full quality Your newest 3 games and all highlights aren't compressed\./);
  assert.match(text(at(true)), /Takes about 3\.5 GB more, plus 0\.5 GB for each game\./); assert.match(text(at(false)), /It would take about 3\.5 GB more/);
  assert.match(text(at(true, { sharp: true })), /the highlights of older ones\. It can't be undone\. Turn it off Leave it on/);
  assert.equal(sw(show("video")), undefined, "nothing shrinks, so there is nothing to keep");
  // The saved ones: their own switch, with both sizes.
  const own = (saved_sharp, ui) => show("video", { now: av1, s: { saved_sharp }, ui }), on = (h) => h.match(/aria-checked="(\w+)"[^>]*data-f="saved"/)[1];
  assert.deepEqual([undefined, true, false].map((k) => on(own(k))), ["true", "true", "false"]);
  assert.match(text(own(true)), /Highlights you save aren't compressed\. Each takes up to half a GB\./);
  for (const [k, size] of [[false, "0.2 GB"], [true, "half a GB"]]) { const o = { now: av1, s: { saved_sharp: k } }; assert.ok(text(card("storage", o)).includes(`Your very best ones are always kept, up to ${size} each`)); assert.ok(text(P.welcome()).includes(`and are always kept. Each takes up to ${size}`)); }
  assert.match(text(own(true, { saved: true })), /also compresses the highlights you've already saved\. It can't be undone\. Turn it off Leave it on/);
  // Off holds more games, also with little room.
  const holds = (k, cap) => { at(k); return P.fits(cap); };
  assert.ok(holds(false, 10) >= 9 && holds(true, 10) <= 5 && holds(false, 40) > holds(true, 40));
});
test("feedback: their words, what goes with them, and nothing sent", () => {
  // A button of its own, last on the page.
  assert.match(show("all"), /<\/section><\/div><div class="se-foot"><a class="btn primary" href="#\/settings\/say">Give feedback<\/a><\/div>$/);
  const t = text(show("say"));
  assert.match(t, /This copies a small file\. Paste it in your chat with the developer\. Copy feedback/); assert.doesNotMatch(t, /Show the file/);
  for (const said of [/<li>Your scoreboard row, if our stats didn't match it<\/li>/, /<li>Where the video has gaps, and how loud your mic was<\/li>/, /<li>Your settings, and when you changed one or deleted a game<\/li>/]) assert.match(show("say"), said);
  assert.match(t, /What's not in it Video or sound Other players' names, unless you corrected one Showcase never sends anything on its own\./);
  assert.match(t, /Add pictures of what you corrected/); assert.match(show("say"), /aria-checked="false" aria-label="Add pictures/); assert.match(show("say"), /aria-checked="true" aria-label="Ask me how it went after/); assert.match(show("say", { s: { ask_feedback: false } }), /aria-checked="false" aria-label="Ask me how it went after/);
  assert.match(text(show("say", { ui: { sent: "C:\\x\\a.txt" } })), /Send it to the developer: press Ctrl\+V in your chat with them\. Show the file Copy again/);
  assert.match(app, /This copies a small text file that you can send to the developer\./); for (const x of [app, readFileSync(new URL("settings.js", ui), "utf8")]) assert.doesNotMatch(x, /our chat on Discord|paste (it )?on Discord/i);
});
test("how to start the game has a page of its own, and stays findable", () => {
  show("all"); assert.match(text(P.welcome()), /Next Fan-made\. Not affiliated with or endorsed by Embark Studios\.$/);
  const t = text(P.play());
  assert.match(t, /^Two ways to start Both work the same, so use whichever you like\. .*1\. One icon does both Showcase \+ THE FINALS Double-click it on your desktop .*2\. Showcase first, then the game Showcase Play THE FINALS in Steam Open Showcase and leave it open You can minimize it\. Start THE FINALS in Steam /);
  // The same words in both places: with the app open, starting it in Steam is fine.
  assert.match(t, /If you start the game in Steam while Showcase is closed, nothing gets recorded and you won't get stats\. .*Got it$/);
  assert.match(text(show("app")), /How to start the game This icon opens Showcase and THE FINALS together\. If you start the game while Showcase is closed, nothing gets recorded\./); assert.doesNotMatch(show("app"), /data-f="start"/);
  assert.match(app, /Marks\.shortcut\(\)/); for (const f of ["home", "games", "showcase", "progress"]) assert.match(readFileSync(new URL(f + ".js", ui), "utf8"), /noGames\("/, f);
});
// The owner, 29 December: one button instead of a time limit for how long games stay.
test("Clear older videos: only games from before the last night, and what it says is what goes", () => {
  const src = readFileSync(new URL("games.js", ui), "utf8").replaceAll("\r\n", "\n"), part = src.slice(src.indexOf("  function older() {"), src.indexOf("  async function clearOlder("));
  const DAY = 864e5, now = Date.now(), g = (id, days, more = {}) => ({ id, started_ms: now - days * DAY, goes: 1, footage_bytes: 1e9, ...more });
  const nights = (l) => [{ name: "Tonight", games: l.filter((s) => now - s.started_ms < DAY / 2) }];
  const { older, olderHtml } = new Function("state", "BestMoments", "gb", `${part}\nreturn { older, olderHtml };`)({ sessions: [g("new", 0), g("a", 2), g("b", 3), g("kept", 4, { goes: null, kept: true }), g("reads", 5, { reading: true }), g("again", 5, { reading_again: true }), g("gone", 6, { goes: null, footage_deleted: true, footage_bytes: 0 }), g("elsewhere", 7, { older: "E:/Old" })] }, { nights }, (n) => `${n / 1e9} GB`);
  assert.deepEqual(older(), { night: "Tonight", ids: ["a", "b"], kept: 1, close: false });
  assert.match(text(olderHtml(older(), [2e9, 2])), /This deletes the full videos of 2 games from before tonight\. That frees 2 GB ?\.\s*Tonight's games stay\. So do all stats, your highlights and the game you saved\./);
  assert.match(text(olderHtml({ night: "Saturday night", kept: 0 }, [1e9, 1])), /This deletes the full video of 1 game from before Saturday night\..*Saturday night's games stay\. So do all stats and your highlights\. .*Clear it/s);
});
// The owner, 28 December: friends "did not realize that the app automatically replaces old games".
test("that the app deletes old videos by itself is said in the same words on Games, in Settings and at the first start", () => {
  const words = /^Showcase deletes old videos automatically\. When it's full, the oldest are deleted first\. Your stats and everything you saved are always kept\.$/;
  assert.match(text(P.ROOM), words); for (const h of [show("all"), P.welcome()]) assert.ok(h.includes(P.ROOM));
  const games = readFileSync(new URL("games.js", ui), "utf8").replaceAll("\r\n", "\n"), room = /^  function room\(\)[^]*?^  }/m.exec(games)[0];
  const card = (more) => { let html; new Function("$", "state", "SettingsPage", "redrawCard", "storageNote", "howMany", "roomFor", "older", `${room}\nroom();`)((s) => s === "#dash-storage", { status: {}, settings: { ...base, ...more } }, P, (_, h) => (html = h), () => "", () => "", () => "", () => ({ ids: [] })); return html; };
  assert.ok(card().includes(P.ROOM)); assert.doesNotMatch(card({ limit_asks: "D:/Videos" }), /by itself/, "a full folder asks first: nothing goes until then");
  // Where they go is asked with it.
  assert.match(text(show("storage", { ui: { folder: true } })), /New games will go to the new folder\. The games you already have stay where they are and stay in your list\. Old videos in the new folder are deleted automatically too\./);
});
test("the first start: how much room videos may take, in games", () => {
  show("all", { s: { storage_cap_gb: 15 } });
  assert.match(text(P.welcome()), /Space for videos Room for about 6 games\. Showcase deletes old videos automatically\. .* everything you saved are always kept\. − 15 GB \+/);
});
test("gold star highlights save themselves: on unless switched off, in Settings and at the first start", () => {
  const sw = (h) => h.match(/aria-checked="(\w+)"[^>]*data-f="stars"/)?.[1];
  for (const [s, on] of [[{}, "true"], [{ save_stars: true }, "true"], [{ save_stars: false }, "false"]]) { assert.equal(sw(show("all", { s })), on); assert.equal(sw(P.welcome()), on); }
  assert.match(text(show("all")), /Save my gold star highlights Your very best ones are always kept, up to half a GB each/); assert.match(text(P.welcome()), /Save my gold star highlights Your very best highlights get a gold star and are always kept\. Each takes up to half a GB\./);
});
test("About says whose work it is and that it's free software", () => {
  const t = text(show("app"));
  assert.match(t, /About Showcase\. Based on Finals Replay by QuentinSoftpaw\. Fan-made, not affiliated with Embark Studios\. It never touches the game\. It records the game window like any screen recorder, and gets your stats from what's on screen\. Free and open source, under the GNU GPL license\./);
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
  const at = (s, status) => card("sound", { s, status }), on = (h) => options(h, "hear").find((o) => o[1])[0], more = (status) => text(show("sound", { status }));
  assert.deepEqual(options(at(), "hear").map((o) => o[0]), ["Only the game", "Game and voice chat", "Everything you hear", "No sound"]);
  assert.match(text(at()), /What you hear in your videos Your mic too, but no music/); assert.equal(on(at()), "Game and voice chat"); assert.equal(on(at({ voice_only: undefined })), "Game and voice chat", "whoever has the app already too");
  assert.match(more(), /No voice chat is open right now\. Showcase finds Discord, TeamSpeak and Mumble automatically\. Discord in a browser, or Steam's own voice chat Showcase can't record these separately\. If you use one of them, pick "Everything you hear"\./);
  assert.match(more(), /Game and voice chat The game, your mic and voice chat\. Music isn't recorded\. Everything you hear The game, your mic and everything else you hear, including music\./);
  assert.match(more({ voice_apps: ["Discord", "TeamSpeak"] }), /Found Discord and TeamSpeak\. Everyone in the call will be in your videos, including music bots and streams\./);
  assert.match(more({ voice_apps: ["Discord"] }), /Found Discord\. /);
  const all = at({ voice_only: false }); assert.equal(on(all), "Everything you hear"); assert.match(text(all), /Your mic and your music too/);
  assert.match(text(at({ mic_device: "off" })), /What you hear in your videos Without music/); assert.match(text(at({ mic_device: "off", voice_only: false })), /What you hear in your videos Your music too/);
  // "We should have an option to only record game audio and nothing more" (January 1).
  const game = card("sound", { s: { game_only: true }, micQuiet: true }); assert.equal(on(game), "Only the game"); assert.match(text(game), /No mic, no voice chat and no music/); assert.doesNotMatch(game, /f-mic|equally loud|se-row bad/);
  const off = at({ record_audio: false, game_only: true }); assert.equal(on(off), "No sound"); assert.match(text(off), /Your videos have no sound at all/); assert.doesNotMatch(off, /f-mic|equally loud/);
  // Each pick is all there is to it: after No sound the sound is back.
  const src = readFileSync(new URL("settings.js", ui), "utf8"), steps = /"hear-game": .*?"hear-none": \(\) => hear\(\{ record_audio: false \}\)/.exec(src)[0], saved = [], DO = new Function("save", "hear", "whole", `return {${steps}}`)((p) => saved.push(p), (p) => saved.push(p), () => false);
  for (const k of ["game", "voice", "all", "none"]) DO["hear-" + k]();
  assert.deepEqual(saved, [{ record_audio: true, voice_only: true, game_only: true }, { record_audio: true, voice_only: true, game_only: false }, { record_audio: true, voice_only: false, game_only: false }, { record_audio: false }]);
});
// An older Windows 10: nothing there may promise a mic or volumes of their own.
test("where Windows can't give the game's sound by itself, Settings and Welcome say what is recorded, and nothing that isn't", () => {
  const says = "Sound Your version of Windows can't record the game's sound separately. Your videos have everything you hear, including Discord and music. Your mic isn't recorded.", status = { whole_sound: true };
  const all = card("sound", { status }), t = text(all); assert.ok(t.includes(says), t); assert.doesNotMatch(t, /Music isn't|Say something|voice chat|equally loud/); assert.doesNotMatch(all, /f-mic/);
  const own = card("sound", { status, micQuiet: true }); assert.doesNotMatch(own, /f-mic|se-row bad|se-more/); assert.doesNotMatch(text(show("sound", { status })), /your mic and|voice chat/);
  const first = P.welcome(); assert.ok(text(first).includes(says)); assert.doesNotMatch(first, /f-mic|records your voice|turn each down/); assert.match(first, /data-f="done"/); assert.match(text(first), /Space for videos/);
  // All of it or nothing, on both pages.
  for (const html of [all, first]) assert.match(html, /aria-checked="true" data-f="hear-all">Everything you hear<.*aria-checked="false" data-f="hear-none">No sound</);
  const off = show("all", { status, s: { record_audio: false } }); assert.match(text(off), /Your videos have no sound at all\./); assert.match(off, /aria-checked="true" data-f="hear-none"/); assert.doesNotMatch(text(off), /This Windows/); assert.ok(!text(show("all", { status: { whole_sound: false } })).includes(says));
});
test("highlights from bot matches: a switch beside which games are recorded, on unless switched off", () => {
  const sw = (s) => show("video", { s }).match(/aria-checked="(\w+)" aria-label="Highlights from bot matches" data-f="bots"/)?.[1];
  assert.deepEqual([{}, { bot_highlights: true }, { bot_highlights: false }].map(sw), ["true", "true", "false"]);
  together = true; assert.match(text(show("video")), /Highlights from bot matches Show them on Home and in the montage too/); together = false;
  assert.match(text(show("video")), /Highlights from bot matches Show them on Home, in Highlights and in the montage too(?! If)/);
});
test("the first start says with which Effects setting names are read best, that the slanted display works too, and that it's still being worked on", () => {
  assert.match(text(P.effects()), /^Your stats come out best with in-game Effects on Low Low Higher In THE FINALS, it&#39;s under Settings, Video\. On Low, the text in the game is straight.*Medium or higher works too, but the text is slanted.*still working on that\. Next$/);
  assert.doesNotMatch(text(P.play()), /Effects/, "on a page of its own");
  const src = readFileSync(new URL("settings.js", ui), "utf8"); assert.match(/async function finish[^]*?\n  }/.exec(src.replaceAll("\r\n", "\n"))[0], /innerHTML = effects\(\)/); assert.match(src, /low: \(\) => \{ root\.innerHTML = play\(\);/);
});
test("a second icon opens only the app: asked for at the first start and in Settings", () => {
  const put = (f, words) => `<button class="btn" data-f="${f}" >${words}</button>`, set = show("app", { icon: false, both: false }), first = P.play();
  assert.ok(set.includes(put("icon", "Put it on my desktop"))); assert.ok(set.includes(put("both", "Put it on my desktop"))); assert.ok(first.includes(put("icon", "Put the Showcase icon on my desktop"))); assert.ok(first.includes(put("both", "Put it on my desktop")));
  for (const html of [set, first]) { assert.match(html, /The Showcase icon on your desktop/); assert.match(html, /The Showcase \+ THE FINALS icon on your desktop/); }
  assert.match(text(set), /Open only Showcase This icon opens Showcase without starting the game/);
  for (const f of ["icon", "both"]) { assert.match(show("app", { icon: true, both: true, [f]: null }), new RegExp(`data-f="${f}" disabled`), "not known yet"); assert.match(show("app", { icon: false, both: false, [f]: true }), /It's on your desktop/); assert.doesNotMatch(show("app", { [f]: true }), new RegExp(`data-f="${f}"`)); }
});
