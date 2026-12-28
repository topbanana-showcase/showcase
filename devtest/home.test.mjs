// The home page, the games list and the top bar (ui/home.js, ui/games.js,
// ui/app.js): node --test devtest/home.test.mjs
import { test, beforeEach } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
const need = createRequire(import.meta.url), app = readFileSync(new URL("../ui/app.js", import.meta.url), "utf8").replace(/\r\n/g, "\n");
const take = (re) => re.exec(app)[0];
globalThis.document = { addEventListener() {} };
Object.assign(globalThis, { state: { sessions: [], status: {} }, fileSrc: (p) => p, esc: (s) => String(s), when: (ms) => ({ day: "Yesterday", time: "t" + ms }), readingPct: (id) => (state.status.reading?.[0] === id ? state.status.reading[1] : null), Game: { nameOf: (s) => s.map } });
const fn = (n) => take(new RegExp(`^(?:async )?function ${n}\\([\\s\\S]*?^}`, "m")), line = (n) => take(new RegExp(`^const ${n} = .*$`, "m"));
Object.assign(globalThis, new Function(`${line("isPlaying")}\n${fn("readsNext")}\n${line("canReadNow")}\n${line("readNowBtn")}\n${line("waitsFor")}\n${fn("readingText")}\nreturn { readsNext, canReadNow, readNowBtn, readingText };`)());
const { Games } = need("../ui/games.js"), { BestMoments } = need("../ui/moments.js");
const text = (html) => html.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").trim();
beforeEach(() => (state.status = {}));

// 23 December, Bernal: three seconds after a game was opened its video went
// black and faded in again, while it was playing.
test("the video shows once, with the picture asked for, and never goes black again", (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const show = new Function(`${take(/^function showWhenReady[\s\S]*?^}/m)}\nreturn showWhenReady;`)();
  const on = {}, video = { style: {}, seeking: true, addEventListener: (k, f) => (on[k] = f), removeEventListener: (k) => delete on[k] };
  show(video);
  on.loadeddata({}); assert.equal(video.style.opacity, "0"); // the file's first picture
  video.seeking = false; on.seeked({}); assert.equal(video.style.opacity, "");
  video.style.opacity = "mine"; t.mock.timers.tick(5000); assert.equal(video.style.opacity, "mine"); assert.deepEqual(on, {});
});
test("a video that never says it's ready is shown all the same", (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const show = new Function(`${take(/^function showWhenReady[\s\S]*?^}/m)}\nreturn showWhenReady;`)();
  const video = { style: {}, seeking: true, addEventListener() {}, removeEventListener() {} }; show(video);
  t.mock.timers.tick(3000); assert.equal(video.style.opacity, "");
});
test("a moment plays from the piece of the recording it's in, a few seconds before it", () => {
  const m = { start_ms: 118000, at_ms: 131000, end_ms: 150000 }, chunks = [{ exists: true, path: "a", start_ms: 0, end_ms: 120000 }, { exists: true, path: "b", start_ms: 120000, end_ms: 240000 }];
  assert.deepEqual(BestMoments.piece(m, chunks), { src: "b", at: 10, from: 4, to: 15 });
  assert.equal(BestMoments.piece({ ...m, at_ms: 121000 }, chunks).from, 0);
  assert.equal(BestMoments.piece(m, [chunks[0], { ...chunks[1], exists: false }]), null);
});
const waits = (n) => Array.from({ length: n }, (_, i) => ({ id: "g" + i, map: "Map" + i, started_ms: i, reading: true }));
test("the line at the bottom: the one being read, then the rest, oldest first", () => {
  state.sessions = waits(3).reverse(); state.status = { ocr_ok: true, reading: ["g0", 62], to_read: ["g1", "g2"] };
  assert.equal(text(Games.line()), "Getting your stats Map0 t0 62% Then Map1 t1 Map2 t2 Read now"); // g1 is next anyway
});
// "Read now": the button is there for a game that waits, and only then.
test("Read now stands at every game that waits, not at the one being read or next", () => {
  const has = (id) => !readNowBtn(id).includes("hidden");
  state.status = { ocr_ok: true, reading: ["g0", 62], to_read: ["g1", "g2"] };
  assert.deepEqual(["g0", "g1", "g2", "read long ago"].map(has), [false, false, true, false]);
  assert.deepEqual(["g0", "g1", "g2"].map(readingText).slice(1), ["Its stats come next", "Waiting for its stats"]);
  // With THE FINALS open the first one waits too, until it's asked for.
  state.status = { ocr_ok: true, game_running: true, to_read: ["g1", "g2"], read_now: [] };
  assert.deepEqual(["g1", "g2"].map(has), [true, true]); assert.equal(readingText("g1"), "Waiting for its stats");
  // In its lobby it is read without that.
  state.status.in_lobby = true; assert.deepEqual(["g1", "g2"].map(has), [false, true]); assert.equal(readingText("g1"), "Its stats come next");
  state.status.in_lobby = false; state.status.read_now = ["g2"];
  assert.deepEqual(["g1", "g2"].map(has), [true, false]); assert.equal(readingText("g2"), "Its stats come next");
  state.status.ocr_ok = false; assert.equal(has("g1"), false); // Windows can't read text here
});
test("Read now asks first while THE FINALS is open, and only its own button reads then", async () => {
  const run = async (status, answer) => {
    const calls = [], asked = [], said = [];
    state.status = status;
    const go = new Function("ask", "invoke", "toast", "updateReadingTags", "esc", `${line("isPlaying")}\n${line("readNowHtml")}\n${fn("readNow")}\nreturn readNow;`)(
      async (h) => (asked.push(text(h)), answer), async (c, a) => calls.push([c, a]), (t) => said.push(t), () => {}, String);
    await go("g2"); return { calls, asked, said };
  };
  const closed = await run({ to_read: ["g1", "g2"] }, "");
  assert.deepEqual(closed, { calls: [["read_now", { id: "g2", inGame: false }]], asked: [], said: ["Reading starts in a moment."] });
  assert.deepEqual(state.status.to_read, ["g2", "g1"]);
  const open = () => ({ game_running: true, to_read: ["g1", "g2"], read_now: [] });
  for (const answer of ["", undefined, null]) assert.deepEqual((await run(open(), answer)).calls, [], "Wait, Esc or a click beside it");
  assert.deepEqual(state.status.read_now, []);
  const yes = await run(open(), "now");
  assert.match(yes.asked[0], /still playing THE FINALS\. Reading now could slow down your game\..* Read now Wait$/);
  assert.deepEqual(yes.calls, [["read_now", { id: "g2", inGame: true }]]); assert.deepEqual(state.status.read_now, ["g2"]);
  // In the lobby there is nothing to slow down, and it stops for the next match.
  const lobby = await run({ ...open(), in_lobby: true }, "");
  assert.deepEqual([lobby.asked, lobby.calls, state.status.read_now, state.status.to_read], [[], [["read_now", { id: "g2", inGame: false }]], [], ["g2", "g1"]]);
  // The one being read isn't thrown away for it.
  assert.match((await run({ reading: ["g0", 5], to_read: ["g1", "g2"] }, "")).said[0], /comes next, after the one being read/);
});
// The one asked for worked, but the line went on by when they were played.
test("the one asked for stands first in the line", () => {
  state.sessions = waits(4); state.status = { reading: ["g0", 62], to_read: ["g3", "g1", "g2"] };
  assert.match(text(Games.line()), /^Getting your stats Map0 t0 62% Then Map3 t3 Map1 t1 /);
  // One the app hasn't put in line yet comes after them.
  state.status.to_read = ["g2"]; assert.match(text(Games.line()), /Then Map2 t2 Map1 t1 /);
});
test("nothing is being read: it says they wait, without a number", () => {
  state.sessions = waits(5); const v = text(Games.line());
  assert.match(v, /^Waiting for its stats Map0/); assert.match(v, /and 2 more$/); assert.doesNotMatch(v, /%/);
});
test("no games wait: no line, and a game that is on isn't in it", () => {
  assert.equal((state.sessions = [], Games.line()), ""); state.sessions = waits(1); state.status = { live: { id: "g0" } }; assert.equal(Games.line(), "");
});
// 23 December: after "make them smaller" nothing on screen said which games were
// done, or that it was still at it.
test("shrinking: which video now, how many are done and how many are left", () => {
  Object.assign(globalThis, { gb: (b) => (b / 1e9).toFixed(1) + " GB" });
  state.sessions = [0, 1, 2, 3].map((i) => ({ id: "s" + i, map: "Map" + i, started_ms: i, footage_bytes: i ? 2e9 : 7e8, ...(i ? {} : { was_bytes: 2e9 }) }));
  state.status = { shrinking: ["s1", 40], to_shrink: ["s2", "s3"] };
  assert.equal(text(Games.line()), "Shrinking videos Map1 Yesterday, t1 40% 1 done, 3 to go");
  const v = Games.shrinking(); assert.deepEqual([v.left, v.done.length, v.saved], [3, 1, 1.3e9]);
  state.status.shrinking = null; assert.equal(text(Games.line()), "Shrinking videos 1 done, 2 to go"); // between two games
  state.status.game_running = true; assert.equal(Games.line(), ""); // it waits while the game is open
  state.status = { to_shrink: [] }; assert.equal(Games.line(), "");
  state.sessions[2].reading = true; state.status = { shrinking: ["s1", 40], to_shrink: [] }; assert.match(text(Games.line()), /^Waiting for its stats/); // a game to read comes first
});
test("the top bar says when the game gives no picture or isn't recorded", () => {
  const { statusWords } = new Function(`${take(/^function statusWords[\s\S]*?^}/m)}\nreturn { statusWords };`)();
  const s = { game_running: true, capturing: true, recording: true, phase: "in_match", last_frame_age_ms: 10 };
  assert.equal(statusWords(s).label, "Recording · in match");
  assert.equal(statusWords({ ...s, last_frame_age_ms: 20000 }).label, "No picture");
  assert.equal(statusWords({ ...s, skipped_mode: "Quick Cash" }).note, "Quick Cash isn't recorded.");
  assert.equal(statusWords(null).label, "Starting…");
  // It said "Game found, starting capture" for as long as it couldn't record.
  const not = statusWords({ ...s, capturing: false, recording: false, not_recorded: "It can't." }); assert.deepEqual([not.icon, not.label, not.note], ["warn", "Not recording", "It can't."]);
  // The video card that can't record: said once, not at every start after it.
  const why = statusWords({ ...s, engine_fallback: true, engine_note: "Switched to Standard." });
  assert.deepEqual([why.label, why.also], ["Recording · in match", "Switched to Standard."]);
  assert.equal(statusWords({ ...s, engine_fallback: true, engine_note: null }).also, null);
  // It stood in the place of what helps.
  assert.match(statusWords({ ...s, last_frame_age_ms: 20000, engine_note: "Switched to Standard." }).note, /minimized/);
});
// A friend's PC: what the app isn't made for is said before a game comes out empty.
test("another language, HDR and a missing text pack are said, and nothing on a PC that has none of them", () => {
  let shown;
  const live = new Function("$", "Games", "Home", "Showcase", "Banner", "paintGoing", "redrawCard", `${take(/^function languageName[\s\S]*?^}/m)}\n${take(/^function updateLive[\s\S]*?^}/m)}\nreturn updateLive;`)((s) => (/no-games/.test(s) ? null : {}), { queue() {}, room() {} }, { draw() {}, asks: () => null }, { dot() {} }, { look() {} }, () => {}, (_, html) => (shown = text(html)));
  const say = (s) => { state.status = { ocr_ok: true, game_hdr: false, game_language: null, ...s }; live(); return shown; };
  assert.equal(say({}), "");
  assert.match(say({ game_language: "pt-BR" }), /^THE FINALS is set to Brazilian Portuguese\. The app only reads English/);
  assert.match(say({ game_language: "??" }), /^THE FINALS is set to \?\?\./);
  assert.match(say({ game_hdr: true }), /^HDR is on in THE FINALS\./);
  assert.match(say({ ocr_ok: false }), /^Windows can't read English text on this PC yet\. Games are recorded and wait to be read\./);
});
// Asked for on 2026-12-24: a reminder after each night of play.
test("the home page asks how the app did once a night, when all of it is read and the game is closed", () => {
  const { Home } = need("../ui/home.js"), at = (day, hour) => new Date(2026, 11, day, hour).getTime(), now = at(24, 1), kept = {};
  Object.assign(globalThis, { BestMoments, localStorage: { getItem: (k) => kept[k] ?? null } });
  const l = [{ id: "a", started_ms: at(23, 21) }, { id: "b", started_ms: at(23, 23) }], ask = (all = l, s = {}, set = {}, n = now) => Home.asks(all, s, set, n)?.text ?? null;
  assert.equal(ask(), "How did the app do tonight?"); assert.equal(ask(l, {}, {}, at(24, 11)), "How did the app do last night?");
  assert.equal(ask([...l, { id: "c", started_ms: now, reading: true }]), null); assert.equal(ask(l, { game_running: true }), null); assert.equal(ask(l, { live: { id: "x" } }), null);
  assert.equal(ask(l, {}, { ask_feedback: false }), null); assert.equal(ask([]), null); assert.equal(ask(l, {}, {}, at(26, 12)), null);
  kept["fr.asked"] = Home.asks(l, {}, {}, now).night; assert.equal(ask(), null);
});
test("the Games page says how many games there are, how many have video and how many more fit", () => {
  const g = (n, film) => Array.from({ length: n }, (_, i) => ({ footage_deleted: i >= film, footage_bytes: i < film ? 1 : 0 })), say = (...a) => text(Games.howMany(...a)).replace(/ ,/g, ",");
  assert.equal(say(g(35, 24), 12), "35 games, 24 with video, room for about 12 more"); assert.equal(say(g(1, 1), null), "1 game, with video");
  assert.equal(say(g(3, 3), 0), "3 games, all with video, a new one takes the oldest one's place"); assert.equal(say([], 5), "");
});
// Asked about on 2026-12-24 ("22?", and nothing in the replay said where).
test("where a number is off is said in the feed, with what to do about it", () => {
  const words = new Function("clock", `${take(/^const STAT_WORDS = .*/m)}\n${take(/^function gapWords[\s\S]*?^}/m)}\nreturn gapWords;`)((ms) => ms / 1000 + "s"), g = (stat, diff, more) => words({ stat, diff, from_ms: 5000, to_ms: 9000, ...more }, 0);
  assert.equal(g("elims", 1).short, "1 elim missed before 9s"); assert.match(g("elims", 1).long, /^Between 5s and 9s the TAB board counts 1 elim more than the app\. If you spot it, add it with the \+ button\.$/);
  assert.equal(g("deaths", -2).short, "2 deaths too many before 9s"); assert.match(g("deaths", -2).long, /Take the wrong one off/);
  assert.equal(g(undefined).short, "No picture until 9s"); assert.match(g("assists", 1).long, /than the app\.$/); assert.equal(g("elims", 3, { before_recording: true }).short, "3 elims from before the recording");
});
test("a stretch without a picture between two rounds doesn't count, and one in a round does, also where the numbers are off", () => {
  const of = new Function(`${take(/^const gapsOf = [\s\S]*?;$/m)}\nreturn gapsOf;`)(), off = { stat: "elims", diff: 1, from_ms: 10, to_ms: 20 };
  const s = { matches: [{ started_ms: 0, ended_ms: 100, stats: { board_check: [off] } }, { started_ms: 200, ended_ms: 300, stats: {} }], unread: [[110, 190], [250, 260]] };
  assert.deepEqual(of({ session: s }).map((x) => [x.t_ms, x.g.stat]), [[10, "elims"], [250, undefined]]); assert.equal(of({ session: s }, 0).length, 1);
  assert.deepEqual(of({ session: s, reading: true }), []); assert.deepEqual(of({ session: s, shown: { unread: true } }), []);
});
test("every page the old one had something on still has it", () => {
  const all = ["home.js", "games.js", "app.js"].map((f) => readFileSync(new URL("../ui/" + f, import.meta.url), "utf8")).join("\n").split("var MockBackend")[0];
  for (const x of ["player_name_missing", "ocr_ok", "folder_missing", "drive_low_gb", "profile_warning", "add_live_bookmark", "finish_session", "game_copies", "delete_session", "keep_game", "read_now", "storageNote()", "copy_in", "footage_deleted", "diagnostics"]) assert.ok(all.includes(x), x);
});
// Seen with a real click: the size, only made see-through, lay over "Keep" and
// took its click, so the game opened instead of being kept.
test("the video's size makes way for Keep, it doesn't lie over it", () => {
  const css = readFileSync(new URL("../ui/pages.css", import.meta.url), "utf8");
  assert.match(css, /\.gl:is\(:hover, :focus-within\) \.gl-size:has\(\+ \.keep\)[^{]*\{ display: none; \}/);
});
// The owner, 25 December: "it's pretty small and it's right next to the delete button".
test("Keep is a real button with a mark and a word, and Delete is in another corner", () => {
  const css = readFileSync(new URL("../ui/pages.css", import.meta.url), "utf8"), games = readFileSync(new URL("../ui/games.js", import.meta.url), "utf8");
  const btn = new Function("state", "ICON", `${take(/^function keepBtn[\s\S]*?^}/m)}\n${take(/^const KEEP_TIP = .*$/m)}\nreturn keepBtn;`)({ status: {} }, { mark: "<svg></svg>" });
  assert.match(btn({ id: "a", footage_bytes: 1 }), /aria-pressed="false"[^>]*><svg><\/svg>Keep</); assert.match(btn({ id: "a", kept: true }), /class="keep on"[^>]*aria-pressed="true"[^>]*><svg><\/svg>Kept</); assert.equal(btn({ id: "a", footage_bytes: 0 }), "");
  assert.ok(Number(/\.keep \{[^}]*height: (\d+)px/.exec(css)[1]) >= 30);
  const foot = /<div class="gl-foot">.*?<\/div>/.exec(games)[0]; assert.match(foot, /\$\{size\}/); assert.doesNotMatch(foot, /del/); assert.match(css, /\.gl \.del \{ position: absolute;[^}]*right: 8px; top: 7px;/);
  // Hidden until the mouse or the keyboard is on the card; "Kept" always shows.
  assert.match(css, /\.gl:not\(:hover, :focus-within, \.going\) \.keep:not\(\.on\), \.gl:not\(:hover, :focus-within\) \.del,[^{]*\{ display: none; \}/);
});
// The owner, 25 December: "I can't see what the list really means, because it's
// just names". What goes soon is marked on its own card instead.
test("the games whose video goes soon are marked, and what isn't saved of them; kept or saved it's off again", () => {
  const el = (goes) => ({ dataset: { goes }, on: null, classList: { toggle(k, v) { assert.equal(k, "going"); this.of.on = v; } } }), cards = ["a", "b", "c", "a:1", "a:2", "c:1"].map((g) => { const e = el(g); e.classList.of = e; return e; });
  const GB = 1e9, g = (id, goes, more) => ({ id, goes, footage_bytes: GB, moments: [{ at_ms: 1 }, { at_ms: 2, saved: true }], ...more }), st = { status: { footage_gb: 10, cap_gb: 11 }, sessions: [g("c", 2), g("b", 1), g("a", 0)] };
  const paint = new Function("state", "$$", "BestMoments", `const NEW_GAMES = 3;\n${["storage", "goesFor", "goingNext", "paintGoing"].map((n) => take(new RegExp(`^function ${n}\\((?:.*\\}$|[\\s\\S]*?^\\})`, "m"))).join("\n")}\nreturn paintGoing;`)(st, () => cards, BestMoments);
  const on = () => { paint(); return cards.filter((c) => c.on).map((c) => c.dataset.goes); };
  assert.deepEqual(on(), ["a", "b", "a:1"], "room for one more, and three games are looked ahead");
  st.sessions[2] = g("a", null, { kept: true }); assert.deepEqual(on(), ["b", "c", "c:1"], "the next in line takes its place");
  st.sessions[0].moments[0].saved = true; assert.deepEqual(on(), ["b", "c"]);
  st.status.cap_gb = 40; assert.deepEqual(on(), []);
});
test("a marked card: Keep or Save without the mouse, and nothing moves with less motion", () => {
  const css = readFileSync(new URL("../ui/pages.css", import.meta.url), "utf8");
  assert.match(css, /\.gl\.going \.keep:not\(\.on\) \{ display: flex;/); assert.match(css, /\.hs-tile\.going \.sv \{ opacity: 1; \}/);
  assert.match(css, /@media \(prefers-reduced-motion: reduce\) \{ \.going::before \{ animation: none/); assert.match(css, /\.unseen \.going::before \{ animation: none; \}/);
});
// 27 December: the last video of Home stayed open on every other page, for as
// long as you were there: 55 to 95 MB of the video card's memory.
test("Home lets go of its video when you leave or pick another moment", async () => {
  let under = false; const style = { removeProperty() {} };
  const made = [], el = {}, any = () => new Proxy({}, { get: (_, k) => (k === "style" ? {} : k === "clientWidth" ? 0 : () => {}), set: () => true }), picks = [{ dataset: { at: "0" }, setAttribute() {}, style }, { dataset: { at: "1" }, setAttribute() {}, style }];
  const video = () => { const v = { isConnected: true, src: "", open: false, getAttribute() { return this.src; }, play: async () => {}, pause() { this.paused = true; }, load() { this.open = !!this.src; }, removeAttribute(k) { if (k === "src") this.src = ""; } }; made.push(v); return v; };
  const x = (id) => ({ s: { id, started_ms: 1 }, m: { at_ms: 1, title: id } }); let now = "a";
  Object.assign(globalThis, { state: { sessions: [{ id: "a", totals: {}, started_ms: 1 }], mapArt: {}, ranked: [], progress: { games: [] }, status: {} },
    $: (q) => (q === "#hm" ? el : q === ".hm-hero video" ? video() : /hover/.test(q) ? (under ? {} : null) : /row|light|aria-pressed/.test(q) ? null : any()), $$: (q) => (q === ".hm-pick button" ? picks : []), viewPrefs: { get: () => true }, esc: String, ICON: {}, goesTag: () => "", paintGoing() {}, mapLook: () => ({}), mapVars: () => "", rankAt: () => null, currentRs: () => null, window: { matchMedia: () => ({ matches: false }) }, Seen: { now: () => true }, Player: { on: () => false }, Motion: { anim() {} }, wireLive() {},
    Game: { num: () => "", flag: () => "", plate: () => "", rs: () => "", fit() {} }, Card: { html: () => "", wire() {} }, Picks: { saveBtn: () => "", wireSave() {} },
    BestMoments: { latest: () => [x("a"), x("b")], idOf: (y) => y.s.id, nights: () => [], pictures() {}, view: async () => ({ chunks: [] }), pieces: (c, from, to) => [{ src: "a.mp4", from: 5, to: 9 }, { src: "b.mp4", from: 0, to: 6 }].filter((p) => p.src[0] === now), piece: () => null, fresh() {} } });
  const { Home } = need("../ui/home.js"), settle = () => new Promise((ok) => setTimeout(ok, 5)), open = () => made.filter((v) => v.src).map((v) => v.src);
  Home.draw(); await settle(); assert.deepEqual(open(), ["a.mp4"]);
  // It plays to its end, then the next one plays, but not while your mouse is on it.
  const on = (t) => { const v = made.find((x) => x.src); v.currentTime = t; v.ontimeupdate(); return v; };
  on(8.9); await settle(); assert.deepEqual(open(), ["a.mp4"], "not over yet");
  under = true; assert.equal(on(9.1).currentTime, 5, "again, under your mouse"); await settle(); assert.deepEqual(open(), ["a.mp4"]);
  under = false; now = "b"; on(9.1); await settle(); assert.deepEqual(open(), ["b.mp4"], "on to the next");
  now = "a"; on(6.1); await settle(); assert.deepEqual(open(), ["a.mp4"], "and round again");
  now = "b"; picks[1].onclick(); await settle(); assert.deepEqual(open(), ["b.mp4"], "another moment");
  // Another page: the app's own setPage.
  const page = {}, set = new Function("$", "Home", "teardownReport", "Showcase", "Banner", "document", take(/^function setPage[^]*?^}/m) + "\nreturn setPage;")(() => page, Home, () => {}, { stop() {} }, { stop() {} }, { querySelector: () => ({}) });
  set("<p>Progress</p>"); assert.equal(page.innerHTML, "<p>Progress</p>"); assert.deepEqual(open(), [], "left");
  el._key = null; Home.draw(); await settle(); assert.deepEqual(open(), ["b.mp4"], "back again");
});
