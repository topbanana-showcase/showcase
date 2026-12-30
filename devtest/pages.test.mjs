// What the pages say, and when (ui/app.js, ui/home.js, ui/games.js): node --test devtest/pages.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
const need = createRequire(import.meta.url), file = (f) => readFileSync(new URL("../ui/" + f, import.meta.url), "utf8").replaceAll("\r\n", "\n");
globalThis.Marks = need("../ui/marks.js").Marks;
const app = file("app.js"), css = file("pages.css");
const fn = (name) => new RegExp(`^(async )?function ${name}\\([^]*?^}`, "m").exec(app)[0], line = (name) => new RegExp(`^const ${name} = .*$`, "m").exec(app)[0];
const text = (html) => html.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").trim();
const make = (parts, out, names = [], given = []) => new Function(...names, `${parts.join("\n")}\nreturn ${out};`)(...given);

// What an empty page says (app.js), for a state.
const noGames = (state) => make([line("esc"), line("playedGames"), fn("statusWords"), fn("noGamesSays"), line("noGames")], "{ noGames, playedGames }", ["state", "Marks", "TRY_AGAIN"], [state, Marks, "<button>Try again</button>"]);

const status = (s, more = {}) => {
  const el = { contains: () => false };
  const paint = make([line("esc"), line("GAME_ID"), line("gameDay"), line("liveButtons"), fn("when"), fn("statusWords"), fn("warnings"), fn("paintStatus")], "paintStatus",
    ["state", "$", "$$", "document", "wireLive", "modeOnly", "BestMoments", "perfTitle", "perfLine", "removeDamaged"], [{ status: s }, () => el, () => [], {}, () => {}, (x) => x.mode, { round: (x) => x }, () => "", () => "Hardware, 1.2 ms", () => {}]);
  paint({ label: "Ready", note: "Note.", also: s.engine_note || null, ...more });
  return el.innerHTML;
};
const calm = { errors: [], damaged: [], ocr_ok: true, ocr_ms: 12, perf: {}, diagnostics: false };

test("the technical rows are only there with extra pictures on", () => {
  assert.doesNotMatch(text(status(calm)), /Encoder|region|Text recognition|tuning/);
  assert.match(text(status({ ...calm, diagnostics: true })), /Extra pictures being saved Text recognition 12 ms per region Encoder Hardware/);
});
test("a report that can't be read is said by its day, and can be removed", () => {
  const id = "2026-12-06_18-54-42", html = status({ ...calm, errors: [`The report of ${id} can't be read.`], damaged: [id] });
  assert.doesNotMatch(text(html), /2026-12-06_/); assert.match(text(html), /The report of .* at .* can&#39;t be read\. Remove the report/);
  assert.match(html, /data-damaged="2026-12-06_18-54-42"/);
  // Any other text is shown as it is, with nothing to press.
  assert.match(status({ ...calm, errors: ["2.1 GB of video <b>"] }), /<div class="st-warns"><div>2\.1 GB of video &lt;b&gt;<\/div><\/div>/);
  const ask = text(make([line("esc"), line("GAME_ID"), line("gameDay"), fn("when"), fn("damagedHtml")], "damagedHtml")(id));
  assert.match(ask, /Its stats, its video and its highlights go, and can't be brought back\. Your other games stay\. Remove Cancel/);
});
test("no bookmark before the first round: there was nothing to put it in", () => {
  const buttons = make([line("liveButtons")], "liveButtons");
  assert.equal(text(buttons({ matches: [] })), "End this recording"); assert.equal(text(buttons({ matches: [{}] })), "Bookmark End this recording");
});

const came = () => make([/^const statsIn = [^]*?^}\)\(\);/m.exec(app)[0]], "statsIn");
test("stats are said to be in once they are, and never twice", () => {
  const look = came(), g = (id, reading, more) => ({ id, reading, ...more });
  assert.deepEqual(look([g("a", true), g("old", false)]), []); // the first look: nothing came
  assert.deepEqual(look([g("a", false), g("old", false)]), ["a"]);
  assert.deepEqual(look([g("a", false), g("old", false)]), []);
  assert.deepEqual(look([g("a", false, { reading_again: true })]), []); assert.deepEqual(look([g("a", false)]), []); // read again
  // Several wait: one message, at the end. One deleted meanwhile isn't in it.
  assert.deepEqual(look([g("b", true), g("c", true), g("d", true)]), []);
  assert.deepEqual(look([g("b", false), g("c", true), g("d", true)]), []);
  assert.deepEqual(look([g("b", false), g("c", false)]), ["b", "c"]);
});
const says = async (games, bad = []) => {
  const said = [], run = make([fn("statsCame")], "statsCame", ["statsIn", "state", "invoke", "isOpen", "toast", "location"],
    [() => games, {}, async (_, { id }) => ({ session: { read_problem: bad.includes(id) ? "why" : null } }), () => false, (h) => said.push(h), { hash: "#/" }]);
  await run(); return said;
};
test("one message for the stats, with the way to them", async () => {
  assert.deepEqual(await says([]), []); assert.deepEqual(await says(["a"], ["a"]), []);
  const [one] = await says(["a"]); assert.equal(text(one), "Your stats are in. View"); assert.match(one, /#\/game\/a"/);
  const many = await says(["a", "b", "c"], ["b"]); assert.equal(many.length, 1); assert.equal(text(many[0]), "Your stats are in for 2 games. View"); assert.match(many[0], /#\/games"/);
  // It said "Game report ready" while the numbers were still to come.
  const saved = /listen\("session-saved"[^]*?\n  }\);/.exec(app)[0]; assert.match(saved, /Game recorded\. Your stats come next\./); assert.doesNotMatch(saved, /View/);
});

const load = async (sessions, fails) => {
  const state = { sessions, status: null }, said = [];
  await make([fn("loadGames")], "loadGames", ["askNewest", "state", "toast", "paintSilentMic", "Games", "updateLive", "statsCame", "without"],
    [async (c) => { if (c === "list_sessions" && fails) throw "no"; return c === "map_art" ? {} : [{ id: "new" }]; }, state, (t) => said.push(t), () => {}, { draw() {} }, () => {}, () => {}, (l) => l])();
  return { state, said };
};
test("a list that can't be loaded isn't an empty one", async () => {
  const kept = await load([{ id: "a" }], true); assert.deepEqual([kept.state.sessions.length, kept.said.length], [1, 1]);
  const none = await load(null, true); assert.deepEqual([none.state.sessions, none.state.gamesLost, none.said], [[], true, []]);
  const fine = await load(null, false); assert.deepEqual([fine.state.gamesLost, fine.said], [false, []]);
  // What the two pages say then.
  const page = (home, s) => {
    const el = {}; Object.assign(globalThis, { state: { status: null, mapArt: {}, ranked: [], progress: { games: [] }, sessions: [], ...s }, $: () => el, $$: () => [], TRY_AGAIN: "<button>Try again</button>", currentRs: () => null, document: { addEventListener() {} } });
    Object.assign(globalThis, { BestMoments: { together: () => false, mine: (l) => l, off: () => false, latest: () => [], nights: () => [], pictures() {} }, Card: { html: () => "", wire() {} } }, noGames(state));
    (home ? need("../ui/home.js").Home : need("../ui/games.js").Games).draw(); return text(el.innerHTML);
  };
  assert.equal(page(true, { gamesLost: true }), "Your games couldn't be loaded Try again"); assert.match(page(true, {}), /^Play a game/);
  assert.equal(page(false, { gamesLost: true }), "Your games couldn't be loaded Try again"); assert.match(page(false, {}), /^No games yet/);
});

// Someone who has just installed it. Highlights and Progress didn't show how to
// start, and all but Home still said to start THE FINALS in the first game.
// Where the highlights are makes no difference to that (`BestMoments.way`): `together` is either.
let together = false; const WAYS = [false, true];
const empty = (page, more) => {
  const el = {}, state = { status: null, mapArt: {}, ranked: [], progress: { games: [] }, sessions: [], ...more };
  const $ = (s) => (s === { home: "#hm", games: "#dash-games", highlights: "#hl" }[page] ? el : null);
  Object.assign(globalThis, { Montage: { load: async () => {}, saved: () => [], wireTiles() {}, tile: () => "" }, state, $, $$: () => [], currentRs: () => null, document: { addEventListener() {} }, BestMoments: { together: () => together, mine: (l) => l, off: () => false, latest: () => [], nights: () => [], pictures() {} }, Card: { html: () => "", wire() {} }, Stats: { picked: () => null, all: () => state.sessions, LIST: {} }, mapLook: () => ({}), mapVars: () => "" }, noGames(state));
  if (page === "progress") return need("../ui/progress.js").page();
  if (page === "highlights") { const src = file("showcase.js"); make([/^  const fills = .*$/m.exec(src)[0], /^  function draw\(\) \{[^]*?\n    if \(!all\.some.*\n/m.exec(src)[0] + "}", /^  function none\([^]*?\n  \}/m.exec(src)[0], "let up = null; const F = {}, Banner = { stop() {} }, top = (_, hello) => hello.none();"], "draw")(); return el.innerHTML; }
  need(`../ui/${page}.js`)[page === "home" ? "Home" : "Games"].draw(); return el.innerHTML;
};
const plain = (html) => text(html).replaceAll("&#39;", "'");
const PAGES = { home: "Play a game", games: "No games yet", highlights: "No highlights yet", progress: "No games yet" }, titled = (page) => (page === "highlights" && together ? "Nothing saved yet" : PAGES[page]);
test("no games: every page says how to start, with the icon", () => {
  for (together of WAYS) for (const page of Object.keys(PAGES)) {
    const title = titled(page);
    const html = empty(page); assert.ok(plain(html).startsWith(`${title} Start THE FINALS with this icon on your desktop. `), page); assert.match(html, /class="lnk"/, page);
    // The game is open: what it waits for, and nothing to start.
    const open = empty(page, { status: { game_running: true, capturing: true, phase: "menu" } }); assert.ok(plain(open).startsWith(`${title} Recording starts when a match begins. `), plain(open)); assert.doesNotMatch(open, /class="lnk"/);
  }
});
test("the first game being recorded: no page says to start one", () => {
  const live = { id: "a", mode: "Quick Cash", started_ms: 1, matches: [] }, on = { status: { game_running: true, capturing: true, recording: true, live } };
  for (together of WAYS) for (const page of Object.keys(PAGES)) assert.match(plain(empty(page, on)), page === "highlights" && together ? /^Your first game is on Press Save on a highlight and it stays here for good, with its video\. Gold star highlights are saved by themselves\.$/ : /^Your first game is on Your .* (after the game|when it's over)\.$/, page);
  // Its report is there from round 1 on: still not one to be read.
  for (together of WAYS) for (const page of ["home", "highlights", "progress"]) assert.match(plain(empty(page, { ...on, sessions: [{ id: "a", reading: true }] })), /^Your first game is on/, page);
});
test("a game that isn't being recorded: no page promises its stats", () => {
  const live = { id: "a", mode: null, started_ms: 1, matches: [] }, on = { status: { game_running: true, capturing: true, recording: false, not_recorded: "The drive is full.", live } };
  for (together of WAYS) for (const page of Object.keys(PAGES)) assert.equal(plain(empty(page, on)), "Not recording The drive is full.", page);
  // The mode isn't known until round 1: it isn't an "unknown" one.
  const now = text(status({ ...calm, live })); assert.match(now, /Game/); assert.doesNotMatch(now, /Unknown/);
  // Said once in the little window too.
  assert.equal(text(status({ ...calm, not_recorded: "The drive is full.", errors: ["The drive is full."] })).match(/The drive is full/g), null);
});
test("the first game being read: Highlights and Progress say it's on its way", () => {
  const sessions = [{ id: "a", reading: true, started_ms: 1 }]; together = false; // the Saved page is in together.test.mjs
  assert.match(plain(empty("highlights", { sessions })), /^Your highlights are on their way/); assert.match(plain(empty("progress", { sessions })), /^Almost there/);
});
test("an empty page follows the status, and Highlights fills once the first game is read", () => {
  assert.match(fn("updateLive"), /redrawCard\("#no-games", noGamesSays\(none\.dataset\.title, none\.dataset\.what\)\)/);
  assert.match(fn("updateLive"), /if \(\$\("#hl \.hm-none, #hs-rest:empty, \.pg #no-games"\)\) \{ Showcase\.draw\(\); Progress\.refresh\(\); \}/);
});

// Something to do stood there while the first game was being read.
test("the first game still being read: its stats are on their way", () => {
  const you = (g) => {
    const el = {}; Object.assign(globalThis, { state: { status: null, mapArt: {}, ranked: [], progress: { games: [] }, sessions: [{ id: "a", totals: {}, started_ms: 1, ...g }] }, $: (s) => (s === "#hm" ? el : null), viewPrefs: { get: () => true }, esc: String, mapLook: () => ({}), mapVars: () => "", rankAt: () => null, readingText: () => "Waiting", readingPct: () => null, modeOnly: () => "", paintGoing() {}, when: () => ({ day: "Today", time: "1 PM" }), wireLive() {},
      Game: { num: () => "", flag: () => "", plate: () => "", rs: () => "", fit() {} }, Card: { html: () => "", wire() {} }, BestMoments: { together: () => false, sign: () => "", mine: (l) => l, off: () => false, latest: () => [], nights: () => [], pictures() {} } });
    need("../ui/home.js").Home.draw(); return text(el.innerHTML);
  };
  assert.match(you({ tournament: true, reading: true }), /You Your first stats are on their way\./);
  assert.match(you({ tournament: false, reading: true }), /You Your first stats are on their way\./);
  assert.match(you({ mode: "Cashout (Bots)" }), /You None of your games count here yet\./);
});
// At 1000 wide "Team Deathmatch, 1:09 PM" lost its last letters (measured).
test("a game's card has room for the mode and the time", () => {
  assert.match(css, /\.gl-when \{ flex: 1; min-width: 0;/);
});

test("a game without its video has all its numbers, and nothing to press that does nothing", () => {
  // The numbers beside the feed follow the video; without one they were 0.
  const cell = { dataset: { s: "elim" }, b: { textContent: "14" } };
  const r = {}, count = (film, paused = false) => make([/^  const count = .*$/m.exec(app)[0]], "count", ["view", "s", "film", "mine", "$", "$$", "r", "video", "began"], [{}, {}, film, [{ kind: "elim", t_ms: 5 }], (_, c) => c.b, () => [cell], r, { paused }, 3]);
  // Just opened, before the round's first second: the whole game's, not four times 0.
  count(false)(0); assert.equal(cell.b.textContent, "14"); count(true, true)(0); assert.equal(cell.b.textContent, "14"); count(true)(9); assert.equal(cell.b.textContent, "1");
  count(true, true)(0); assert.equal(cell.b.textContent, "0"); assert.match(app, /data-tick="\$\{t\}">\$\{num\(n\)\}/);
  const hidden = /\.no-film :is\((.*)\) \{ display: none; \}/.exec(css)[1];
  for (const id of ["b-prev", "b-play", "b-next", "time", "b-add", "speed", "b-fs"]) assert.ok(hidden.includes("#" + id), id);
  assert.ok(hidden.includes(".vol")); assert.ok(!hidden.includes("b-show"), "the timeline can still be read");
  const rs = (exists) => make([fn("rsEditor")], "rsEditor", ["state"], [{ report: { view: { chunks: [{ exists }] } } }])({ ranked: {} });
  assert.match(rs(true), /data-find/); assert.doesNotMatch(rs(false), /data-find/);
});
// Found on 2026-12-24: Undo took the message box itself away, and drew the game over another page.
test("Undo puts a bookmark back, messages still come, and another page stays as it is", async () => {
  const r = {}, shown = { report: r }, calls = [], asked = [], page = { open: true }, nap = () => new Promise((done) => setImmediate(done)); let drawn = 0, answer;
  const undone = (what) => (asked.push(what), new Promise((done) => (answer = done)));
  const setMark = make([/^  const changed = [^]*?^  };\n[^]*?^  };/m.exec(app)[0]], "setMark", ["r", "s", "state", "isOpen", "invoke", "toast", "esc", "footage", "drawReport", "undone"],
    [r, { id: "g" }, shown, () => page.open, async (_, o) => { calls.push(o.action); return { after: calls.length }; }, () => {}, String, null, () => ++drawn, undone]);
  setMark(1, "remove"); await nap(); assert.deepEqual(asked, ["Bookmark removed"]); assert.equal(drawn, 1);
  answer(true); await nap(); assert.deepEqual(calls, ["remove", "restore"]); assert.equal(drawn, 2);
  setMark(1, "remove", "elim"); await nap(); assert.equal(asked.at(-1), "Elim removed", "one that isn't an elim the same"); answer(false); await nap(); assert.deepEqual(calls.slice(2), ["remove"]); assert.equal(drawn, 3);
  setMark(1, "remove"); await nap(); page.open = false; answer(true); await nap(); assert.deepEqual(calls.slice(3), ["remove", "restore"]); assert.equal(drawn, 4);
  // Left and opened again: the page there now shows it.
  page.open = true; setMark(1, "remove"); await nap(); shown.report = {}; answer(true); await nap(); assert.equal(drawn, 6); assert.deepEqual(shown.report.view, { after: 7 });
});

// The X while games are read or videos made smaller: the app asks, with its own
// count, and does what is picked.
test("closing while something is still being done says what, and what each answer does", () => {
  const html = make([fn("closeHtml")], "closeHtml"), say = (read, shrink, saving) => text(html({ read, shrink, saving: !!saving }));
  assert.match(say(2, 3), /isn't done yet 2 games are still being read 3 videos are still being made smaller In the tray, .* then closes by itself\. If you close it now, nothing is lost: it goes on the next time you open the app\. Keep going in the tray Close anyway Cancel$/);
  assert.match(say(1, 0), /yet 1 game is still being read In the tray/); assert.match(say(0, 1), /yet 1 video is still being made smaller In/);
  const save = say(0, 0, true); assert.match(save, /A video is still being exported .*one more minute\. If that isn't enough, you have to export it again\./); assert.doesNotMatch(save, /nothing is lost/);
  assert.match(html({ read: 1 }), /class="btn primary" value="tray" autofocus/); assert.doesNotMatch(say(2, 3, true), /[–—]/);
});
test("the answer goes to the app once: tray, close, or nothing", async () => {
  const run = async (pick) => {
    const sent = [], place = { hash: "#/game/a" }; let asked = 0, done;
    const askClose = make([fn("askClose")], "askClose", ["ask", "closeHtml", "invoke", "location", "toast", "esc"], [() => { asked++; return new Promise((r) => (done = r)); }, () => "", async (c, o) => { sent.push([c, o.keep]); }, place, () => {}, String]);
    const first = askClose({ read: 1 }); await askClose({ read: 1 }); done(pick); await first;
    return [asked, sent, place.hash];
  };
  assert.deepEqual(await run("tray"), [1, [["close_answer", true]], "#/games"]);
  assert.deepEqual(await run("close"), [1, [["close_answer", false]], "#/game/a"]);
  assert.deepEqual(await run(null), [1, [], "#/game/a"]);
  assert.match(app, /listen\("close-asks", \(e\) => askClose\(e\.payload\)\)/);
});
test("Quit in the tray asks in a window that was only made for it", async () => {
  const line = /invoke\("close_asked"\)\.then\([^\n]*;/.exec(app)[0], asked = async (work) => { const got = []; new Function("invoke", "askClose", "Start", line)(async () => work, (w) => got.push(w), { skip() {} }); await new Promise((r) => setTimeout(r)); return got; };
  assert.deepEqual(await asked({ read: 1, shrink: 0, saving: false }), [{ read: 1, shrink: 0, saving: false }]); assert.deepEqual(await asked(null), []);
});
