// Every game with its highlights under it, the Saved tab, a highlight on the page of its game
// (ui/one.js) with what stands beside it, and the way back to the old pages. The pages here are
// the app's own, drawn and pressed: node --test devtest/together.test.mjs
import { test, beforeEach } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { page, text } from "./tools/page.mjs";
const need = createRequire(import.meta.url), read = (f) => readFileSync(new URL("../ui/" + f, import.meta.url), "utf8").replace(/\r\n/g, "\n"), app = read("app.js");
const fn = (n) => new RegExp(`^(?:async )?function ${n}\\([^]*?^}`, "m").exec(app)[0], line = (n) => new RegExp(`^const ${n} = .*$`, "m").exec(app)[0];

// ---- the app stood in for ----
let kept = {}, played = [], calls = [], ways = ["under", "beside"], seeks = [];
// Where the page is, with its way back: a page set is a new step, one replaced isn't.
const steps = [], step = (hash) => ({ hash, state: null }), at = { get hash() { return steps.at(-1).hash; }, set hash(h) { if (h === at.hash) return; steps.push(step(h)); came(); }, replace(h) { steps[steps.length - 1] = step(h); came(); } };
globalThis.history = { get state() { return steps.at(-1).state; }, replaceState: (s) => (steps.at(-1).state = s) };
globalThis.navigation = { entries: () => steps.map((s, key) => ({ url: "http://app/" + s.hash, key })), get currentEntry() { return { index: steps.length - 1 }; }, traverseTo(key) { steps.length = key + 1; came(); return { committed: Promise.resolve(), finished: Promise.resolve() }; } };
const came = () => setImmediate(() => route()), back = async () => { steps.pop(); came(); await settle(); }, opens = async (h) => { if (at.hash !== h) at.hash = h; else route(); await settle(); };
// A game's video: whole, or gone but for its saved highlights.
const film = (s) => (s.footage_deleted ? s.moments.filter((m) => m.saved && m.watch).map((m) => ({ exists: true, start_ms: m.start_ms - 15e3, end_ms: m.end_ms + 15e3 })) : s.footage_bytes ? [{ exists: true, start_ms: s.started_ms, end_ms: s.started_ms + 9e5 }] : []);
const report = (id) => { const s = state.sessions.find((s) => s.id === id); return { session: { id, map: s.map, started_ms: s.started_ms, footage_deleted: !!s.footage_deleted, matches: s.rounds || [] }, chunks: film(s), moments: JSON.parse(JSON.stringify(s.moments)) }; };
Object.assign(globalThis, page(), {
  localStorage: { getItem: (k) => kept[k] ?? null, setItem: (k, v) => (kept[k] = v) }, location: at, footage: null, WHOLE: "Everything you hear", CSS: { escape: String }, window: { matchMedia: () => ({ matches: false }) },
  innerWidth: 1376, innerHeight: 860, IntersectionObserver: class { observe() {} unobserve() {} disconnect() {} }, ResizeObserver: class { observe() {} disconnect() {} }, invoke: async (c, o) => { calls.push([c, o]); return c === "get_session" ? report(o.id) : null; },
  mapVars: () => "", mapLook: (m) => ({ title: m }), when: () => ({ day: "Yesterday", time: "9:00 PM" }), modeOnly: (s) => s.mode || "", gb: String, signed: String, readNowBtn: () => "", readingText: () => "Waiting", readingPct: () => null, keepBtn: () => "", wireKeep() {}, wireLive() {}, liveButtons: () => "", paintGoing() {}, updateLive() {}, toast() {}, pageLeft: () => () => false, loadGames: async () => {}, goingNext: () => [], currentRs: () => null, rankAt: () => null,
  ICON: new Proxy({}, { get: (_, k) => (k === "vol" ? () => "" : "") }), Motion: { anim: () => null, off: () => true }, Seen: { rest: () => false, now: () => true }, Over: { open() {}, closed() {}, go: (h) => (at.hash = h), swap: (h) => at.replace(h), drop() {} }, viewPrefs: { get: () => true, set() {} }, Stats: { load: async () => {} }, Card: { html: () => "", wire() {} },
  Game: { plate: (s, t = "b") => `<${t}>${s.map}</${t}>`, flag: () => "", num: String, nameOf: (s) => s.map, of: (v) => state.sessions.find((s) => s.id === v.session.id), where: () => "", fit() {}, tools: () => "Whole game", went: () => ({ c: "" }), rs: () => "", rsWhy: () => "" },
  Banner: { named: () => "Tonight", dated: () => "Dec 5", film() {}, matches: () => 0, hold() {}, stop() {}, html: () => `<section id="bn"><div class="bn-say"></div></section>`, dress() {}, now: () => Banner.one, wire: (open, _, pick) => { Banner.open = open; Banner.pick = pick; Banner.one = pick?.(); }, over() {}, seconds: () => [], whole: () => [], card: (b, x) => played.push(["clip", b, id(typeof x === "function" ? x() : x)]), below: (b, x) => played.push(["clip", b, id(x())]), game: (el, s, pic) => played.push(["game", el, s.id, pic]) },
  Clipper: { on: () => false, show() {}, quit() {}, mount() {}, seat() {} }, clock: String, SettingsPage: {}, Progress: { render: () => setPage("") }, fileSrc: String,
  setPage: (html) => { BestMoments.fresh(); footage = null; if (!$("#app")) document.root.innerHTML = '<nav class="nav"></nav><main><div id="app"></div></main>'; $("#app").innerHTML = html; $("main").scrollTop = 0; },
});
for (const f of ["moments", "marks", "picks", "sound", "showcase", "strip", "one", "montage", "games", "home"]) Object.assign(globalThis, need(`../ui/${f}.js`));
Object.assign(globalThis, new Function(`const TRY_AGAIN = "";\n${[line("esc"), line("goesTag"), line("playedGames"), fn("statusWords"), fn("noGamesSays"), line("noGames")].join("\n")}\nreturn { esc, goesTag, playedGames, noGames };`)());
// The page of a game: how it is got to and left, and what a highlight does there, are the app's
// own lines (app.js). What it has besides is left out: no video plays here, and there is no feed.
const own = (what, re) => { const m = re.exec(app); assert.ok(m, "not in app.js any more: " + what); return m[0]; };
globalThis.Lower = { up: () => false, left() {} }; // the way up from the stats: the click checks
globalThis.Come = { in: (h, draws) => draws(), back() {} }; // how a page slides in is for the click checks: nothing moves here
globalThis.going = new Map(); // deleted, Undo still there
Object.assign(globalThis, new Function([own("Back", /^const Back = [^]*?^}\)\(\);/m), fn("pageLeft"), fn("route"), fn("renderReport"), own("Escape on the page of a game", /^const TYPED = [^]*?\nconst leaves = .*$/m), "return { Back, route, pageLeft, renderReport, leaves, taken };"].join("\n"))());
const PAGE = (hl, r) => '<div class="page game-page">' + Back.link() + '<div id="gap" hidden></div><button id="b-prev"></button><button id="b-next"></button><button id="b-clip"></button>' + (hl ? '<section class="h-other"></section>' : "") + '<section class="strip" id="strip"></section><div class="feedbox"><section class="picks" id="picks"></section></div></div>';
globalThis.drawReport = new Function("PAGE", "seeks", "return function drawReport() {\n" + [
  String.raw`const r = state.report, { view } = r, s = view.session, keep = !!r._drawn, hl = One.now(r), jumpEvent = () => {}, [a, b, origin] = reportRange(), clip = hl; r._drawn = true; One.redrawn(r); const at = footage; if (!keep) setPage(""); $("#app").innerHTML = PAGE(hl, r); state.openMoment = null; const gap = $("#gap");`,
  String.raw`footage = keep && at || { cur: 0, onTime() {}, abs: () => footage.t ?? null, seek: (t, play) => { footage.t = t; seeks.push([s.id, t, !!play]); }, applySound() {}, v: { paused: false, pause() {} } };`,
  own("Next", /^  const go = .*One\.step.*$/m), own("the button for Next", /^  \$\("#b-next"\)\.onclick = .*$/m), own("the button for Previous", /^  \$\("#b-prev"\)\.onclick = .*$/m), own("what is beside the video", /^  One\.strip\(\$\("#strip"\), r\); One\.side\(.*$/m),
  "document.onkeydown = (e) => {", own("Escape", /^    if \(leaves\(e\) \|\| !film\) return;$/m).replace(" || !film", ""), own("N and P of a highlight", /^    if \(hl && !r\.wide && \/\^\[np\].*$/m), "switch (e.key) {", own("the key N", /^      case "n".*$/m), own("the key P", /^      case "p".*$/m), "} };",
  own("a highlight's own", /^  if \(hl\) \{ if \(!r\.wide\).*$/m), 'if (!hl && !keep) footage.seek(origin - 5000, false);'].join("\n") + "\n}")(PAGE, seeks);
globalThis.reportRange = new Function([line("INTROS"), fn("opensAt"), fn("reportRange")].join("\n") + "\nreturn reportRange;")();
const id = (x) => x.m.title, way = (w) => { if (w) kept["fr.way"] = w; else delete kept["fr.way"]; };
// The evening of some days ago; each highlight is called by its game and its place: A1, A2.
const evening = (ago) => { const d = new Date(Date.now() - 6 * 36e5); d.setDate(d.getDate() - ago); d.setHours(21, 0, 0, 0); return d.getTime(); };
const game = (name, ago, scores, more = {}) => { const at = evening(ago) - name.charCodeAt(0) * 1000; return { id: name.toLowerCase(), map: "Map " + name, started_ms: at, totals: { elims: 1, deaths: 1, assists: 1 }, footage_bytes: 1, matches: [], moments: scores.map((score, i) => ({ title: name + (i + 1), score, watch: true, round: 0, at_ms: at + 3e5 + i * 1e5, start_ms: at + 28e4 + i * 1e5, end_ms: at + 31e4 + i * 1e5 })), ...more }; };
// Home has A1, B1 and A2: the best of last night, one from each game first.
const usual = () => [game("A", 1, [90, 60, 40, 12]), game("B", 1, [80]), game("C", 2, [70, 30]), game("D", 4, [50]), game("E", 6, [45, 20])];
const of = (t) => state.sessions.flatMap((s) => s.moments.map((m) => ({ m, s }))).find((x) => id(x) === t);
const settle = async () => { for (let i = 0; i < 12; i++) await new Promise((r) => setImmediate(r)); };
beforeEach(() => { kept = {}; played = []; calls = []; way("under"); globalThis.state = { sessions: usual(), status: {}, settings: {}, mapArt: {}, ranked: [], progress: { games: [] } }; document.root.innerHTML = ""; setPage(""); steps.splice(0, 99, step("")); seeks.length = 0; });

// What a highlight has on screen: its groups with what is marked in them, and its two buttons.
function seen() {
  const el = $(".game-page"), out = {};
  $$(".h-more", el).forEach((h) => { if (h.hidden || h.closest("[hidden]")) return; const l = h.nextElementSibling; out[text(h)] = $$("button", l).filter((b) => !b.matches(".sv")).map((b) => (b.getAttribute("aria-current") ? "*" : "") + (b.matches(".hs-clip") ? text($("span b", b)) : text($("span:not(.rare)", b)))).join(", "); });
  out.Highlights = $$(".sp-row button", el).map((b) => (b.getAttribute("aria-current") ? "*" : "") + text($("span:not(.rare)", b))).join(", ");
  return { on: $(".hs-name", el).textContent, prev: !$("#b-prev").disabled, next: !$("#b-next").disabled, ...out };
}
const press = async (k) => { document.onkeydown({ key: k, target: document.root, preventDefault() {} }); await settle(); return seen().on; };
// All that Next brings up, until it has no more or goes round.
const through = async () => { const out = [seen().on]; while (seen().next && out.length < 30) { await $("#b-next").click(); await settle(); if (out.includes(seen().on)) { out.push(seen().on, "again"); break; } out.push(seen().on); } return out.join(" "); };
const home = async (n = 0) => { await opens("#/"); const b = $$(".hm-pick button")[n]; await (b ? b.onclick({ target: { closest: (q) => q === "em" } }) : $(".hm-hero .go").click()); await settle(); };
const games = async (t) => { await opens("#/games"); await $$(".hs-clip").find((b) => text($("span b", b)) === t).click(); await settle(); };
const saved = async (t, ...l) => { l.forEach((s) => (of(s).m.saved = true)); await opens("#/highlights"); await $$(".hs-clip").find((b) => text($("span b", b)) === t).click(); await settle(); };

// ---- a highlight, on the page of its game ----
const card = async (t) => { await $$(".sp-row button").find((b) => text($("span:not(.rare)", b)) === t).click(); await settle(); };
test("opened from Home: all of its game under the video, as they happened, and below Home's other ones first, then other games", async () => {
  await home(); assert.deepEqual(seen(), { on: "A1", prev: false, next: true, Highlights: "*A1, A2, A3, A4", "More highlights": "B1, C1, D1, E1" });
  await home(1); assert.deepEqual(seen(), { on: "B1", prev: false, next: true, Highlights: "*B1", "More highlights": "A1, A2, C1, D1, E1" }, "the only one of its game stands there too: what plays is always lit");
});
test("the three best of a game say so where they stand, the highlight of the match in gold, and the only one of a game has no number", async () => {
  const marks = () => $$(".sp-row button").map((b) => text($("span:not(.rare)", b)) + ":" + ($(".rk", b) ? text($(".rk", b)) : "") + (b.className === "gold" ? " gold" : "")).join(", ");
  state.sessions = [game("A", 1, [60, 12, 90, 40]), game("B", 1, [80])]; const m = of("A3").m; m.star = true; await games("A1"); assert.equal(marks(), "A1:2, A2:, A3:1 gold, A4:3");
  m.star = false; await games("A1"); assert.equal(marks(), "A1:2, A2:, A3:1, A4:3"); await games("B1"); assert.equal(marks(), "B1:");
});
test("the highlight of the match looks the same on every card: a star in a gold tag, before its place, and a gold frame", async () => {
  const s = game("A", 1, [60, 90]), cards = (o) => s.moments.map((m, i) => Showcase.tile({ m, s }, i, o)); s.moments[1].star = true;
  for (const o of [{}, { rank: 2 }, { goes: true, what: true }, { saved: true, rank: 1 }]) { const [plain, gold] = cards(o); assert.doesNotMatch(plain, /class="(hs-clip gold|star|g)"/); assert.match(gold, /class="hs-clip gold"/); assert.match(gold, new RegExp(`<em><u class="g" title="Gold star highlight"><svg class="star".*?</svg>${o.rank || ""}</u>`)); assert.equal(gold.split("class=\"star\"").length, 2, "once"); }
});
test("the one that plays is lit, and a click on another one opens that", async () => {
  await home(); const row = () => $$(".sp-row")[0]; await $$("button", row())[2].click(); await settle();
  assert.deepEqual([seen().on, seen().Highlights], ["A3", "A1, A2, *A3, A4"]);
  const was = [calls.length, seeks.length]; await $$("button", row())[2].click(); await settle(); assert.deepEqual([calls.length, seeks.length], was, "the one that plays stays as it is");
  await $$(".h-other .hs-clip")[2].click(); await settle(); assert.deepEqual([seen().on, seen().Highlights], ["D1", "*D1"]);
});
test("no highlight stands twice in a group, nor below when it is beside the video already", async () => {
  for (const go of [() => home(), () => home(1), () => home(2), () => games("A2"), () => games("C1"), () => saved("C2", "C2", "A3", "C1")]) {
    await go(); const s = seen(), l = (k) => (s[k] || "").replace(/\*/g, "").split(", ").filter(Boolean), below = l("More highlights");
    for (const k of ["Highlights", "More highlights"]) assert.equal(new Set(l(k)).size, l(k).length, `${s.on}: ${k}`);
    assert.deepEqual(below.filter((x) => l("Highlights").includes(x)), [], s.on); assert.ok(below.length);
  }
});
test("Next goes along the row under the video, then on to Home's other games, from the first of each", async () => {
  of("A1").m.start_ms += 9e5; of("A1").m.end_ms += 9e5; await home(); assert.equal(seen().Highlights, "A2, A3, A4, *A1", "the best one happened last");
  assert.deepEqual([await press("n"), await press("n")], ["B1", "C1"]);
  assert.deepEqual([await press("p"), await press("p"), await press("p"), await press("p"), await press("p"), await press("p")], ["B1", "A1", "A4", "A3", "A2", "A2"], "nothing before the first");
});
test("opened from Games: its game first, then the night's others as they stand there, then other nights", async () => {
  await games("A2"); assert.deepEqual(seen(), { on: "A2", prev: true, next: true, Highlights: "A1, *A2, A3, A4", "More highlights": "B1, C1, D1, E1" });
  assert.deepEqual([await press("n"), await press("n"), await press("n")], ["A3", "A4", "B1"], "A4 isn't under its game, and the player has it");
  await games("C2"); assert.deepEqual([seen().Highlights, seen()["More highlights"], seen().next], ["C1, *C2", "A1, B1, D1, E1", true]);
});
test("opened from Saved: its game, also what isn't saved of it, then the other saved ones", async () => {
  await saved("C2", "C2", "E2", "A4"); assert.deepEqual(seen(), { on: "C2", prev: true, next: true, Highlights: "C1, *C2", "More highlights": "E2, A4, A1, B1, D1, E1" });
  assert.equal(await press("n"), "E1", "its row begins there");
});
test("both ends: nothing before the first and nothing after the last, by button and by key", async () => {
  state.sessions = [game("A", 1, [90, 60])]; await games("A1"); assert.deepEqual(seen(), { on: "A1", prev: false, next: true, Highlights: "*A1, A2" }); assert.equal(await press("p"), "A1");
  assert.equal(await press("n"), "A2"); assert.deepEqual([seen().prev, seen().next], [true, false]); assert.equal(await press("n"), "A2");
  state.sessions = [game("A", 1, [90])]; for (const go of [home, () => games("A1")]) { await go(); assert.deepEqual(seen(), { on: "A1", prev: false, next: false, Highlights: "*A1" }, "the only one there is"); }
});
test("one with a thumbs down is in no group; the saved one you open all the same is, alone", async () => {
  for (const t of ["A2", "B1", "D1"]) of(t).m.vote = -1; await home(); assert.deepEqual([seen().Highlights, seen()["More highlights"]], ["*A1, A3, A4", "C1, E1"]);
  await saved("D1", "D1"); assert.deepEqual([seen().on, seen().Highlights], ["D1", "*D1"]); of("A4").m.vote = -1;
  await saved("A4", "A4"); assert.equal(seen().Highlights, "A1, A3, *A4");
});
test("highlights of bot matches, switched off, are only beside their own game's", async () => {
  Object.assign(state.sessions[1], { bots: true }); Object.assign(state.sessions[3], { bots: true }); await home(); assert.equal(seen()["More highlights"], "B1, C1, D1, E1");
  state.settings.bot_highlights = false; await home(); assert.equal(seen()["More highlights"], "C1, E1");
});
test("one step back, however many you went through: the page you came from, at the height it had", async () => {
  await opens("#/games"); $("main").scrollTop = 432; await $$(".hs-clip").find((b) => text($("span b", b)) === "A2").click(); await settle(); assert.ok(!$("#gl"));
  assert.deepEqual([await press("n"), await press("n"), await press("n"), await press("n")], ["A3", "A4", "B1", "C1"]); assert.deepEqual([text($(".gm-back")), $(".gm-back").getAttribute("href")], ["Games", "#/games"]);
  await back(); assert.ok($("#gl")); assert.ok(!$(".h-say")); assert.equal($("main").scrollTop, 432); assert.deepEqual(calls.filter(([c]) => c === "showing_game").at(-1), ["showing_game", { id: null }], "its files may go again");
  await home(); await press("n"); assert.equal(text($(".gm-back")), "Home"); await saved("C2", "C2"); assert.equal(text($(".gm-back")), "Saved");
});
test("Escape goes back as the button does", async () => {
  const was = steps.length; for (const how of [() => document.onkeydown({ key: "Escape", target: document.root, preventDefault() {} }), () => Back.out({ preventDefault() {} })]) { await games("A1"); await press("n"); await how(); await settle(); assert.ok($("#gl")); assert.ok(steps.length <= was + 1, "no place of the highlight is left before the page"); }
});
test("Escape does what the way back does without a video too, but not while something else has the keys", () => {
  assert.match(app, /    if \(film && \(Clipper\.key\(e\) \|\| One\.key\(e\) \|\| Reel\.key\(e\)\)\) return;\n    if \(leaves\(e\) \|\| !film\) return;/, "without a video: Escape comes first");
  let out = 0; const was = Back.out, e = (o = {}) => ({ key: "Escape", target: document.root, preventDefault() {}, ...o }); Back.out = () => out++;
  try { assert.ok(!taken(e())); assert.ok(leaves(e())); assert.equal(out, 1); assert.ok(!leaves(e({ key: "n" }))); assert.ok(taken(e({ target: { matches: (q) => q.includes("textarea") } })), "typing"); assert.equal(out, 1); } finally { Back.out = was; }
});
test("left again while it is still on its way, it doesn't come over the page you are on", async () => {
  await opens("#/games"); const was = invoke; let give; globalThis.invoke = (c, o) => (c === "get_session" ? new Promise((r) => (give = () => r(report(o.id)))) : was(c, o)); BestMoments.fresh();
  try { const b = $$(".hs-clip")[0]; b.click(); await settle(); assert.ok($("#gl"), "the page stays until it is there"); await back(); give(); await settle(); assert.ok($("#gl")); assert.ok(!$(".h-say")); assert.deepEqual(seeks, []); } finally { globalThis.invoke = was; }
});
// ---- the whole game is the first tile of the row, and its rounds are over the video ----
const whole = async () => { await $(".sp-one button").click(); await settle(); }, lit = () => $$("[aria-current]").map((b) => text($("span:not(.rare)", b))).join(", ");
const rounds = (g) => Object.assign(g, { rounds: [0, 1].map((i) => ({ label: "Round " + (i + 1), started_ms: g.started_ms + i * 45e4, ended_ms: g.started_ms + 45e4 + i * 45e4, events: [] })) });
test("one thing is lit: the highlight's card, or the whole game; and it's all one page", async () => {
  rounds(state.sessions[0]); await games("A2"); assert.equal(lit(), "A2"); assert.deepEqual(seeks.at(-1), ["a", of("A2").m.start_ms, true], "it plays from its start");
  const was = steps.length, n = seeks.length; await whole(); assert.ok(!$(".h-say") && !$(".h-other")); assert.deepEqual([$$(".sp-row button").length, lit()], [4, "Whole game"], "its highlights stay where they are"); assert.equal(seeks.length, n, "the video stays where it is");
  footage.t = 0; await card("A2"); assert.deepEqual([seen().on, lit()], ["A2", "A2"]); assert.deepEqual(seeks.at(-1), ["a", of("A2").m.start_ms, true]); assert.equal(steps.length, was, "one step back to where you came from");
});
test("from a highlight to another one and out: the whole game again", async () => {
  rounds(state.sessions[0]); await games("A2"); await card("A3"); assert.deepEqual([seen().on, state.report.matchIdx, lit()], ["A3", -1, "A3"]); await whole(); assert.deepEqual([state.report.matchIdx, lit()], [-1, "Whole game"]);
});
test("a click on the timeline outside of the highlight goes on in the game from there; what is left of a deleted one stays", async () => {
  rounds(state.sessions[0]); await games("A2"); One.leave(state.report, 77, false); await new Promise((r) => setTimeout(r, 5)); await settle(); assert.deepEqual([lit(), seeks.at(-1)], ["Whole game", ["a", 77, false]]);
});
test("a game of one round has no round to pick, and the way to all of it all the same", async () => {
  await games("A2"); await whole(); assert.equal(lit(), "Whole game"); await card("A3"); assert.equal(seen().on, "A3");
});
test("another page and back again: on the highlight you were at, or in the whole game if you were there", async () => {
  await games("A2"); await press("n"); await opens("#/progress/kd"); assert.ok(!$(".h-say")); await back(); assert.equal(seen().on, "A3"); await whole(); await opens("#/progress/kd"); await back(); assert.ok(!$(".h-say") && $$(".sp-row button").length === 4);
});
test("a game opened by its picture is the whole game, also right after one of its highlights", async () => {
  await games("A2"); await back(); await $(".gl[data-id=a]").click(); await settle(); assert.ok(!$(".h-say")); assert.equal(lit(), "Whole game");
  state.sessions.push(game("F", 1, [])); await opens("#/game/f"); assert.ok($("#strip").hidden && !$(".sp-one"), "no empty row"); assert.equal(text($("#picks")), "Whole game", "and nothing about having none");
});
// ---- only the saved ones are left of its video ----
const cleared = (g, ...keep) => { Object.assign(g, { footage_deleted: true, footage_bytes: 1 }); g.moments.forEach((m) => (m.watch = m.saved = keep.includes(m.title))); return g; };
test("the video deleted, a saved highlight left: it plays, and the whole game says that it has no video", async () => {
  rounds(cleared(state.sessions[0], "A2")); await games("A2"); assert.equal(seen().on, "A2"); assert.equal(text($(".sp-one span")), "Whole gameVideo deleted"); assert.equal(seen().Highlights, "*A2");
  const said = [], was = toast, n = seeks.length; globalThis.toast = (t) => said.push(t); One.whole(state.report, -1, 5); globalThis.toast = was; assert.equal(seen().on, "A2"); assert.deepEqual([said, seeks.length], [["The rest of this game's video was deleted."], n], "a line of the feed pressed that has no video");
  await back(); await $(".gl[data-id=a]").click(); await settle(); await card("A2"); assert.equal(seen().on, "A2"); await whole(); assert.equal(lit(), "Whole gameVideo deleted"); await card("A2"); assert.equal(seen().on, "A2", "there and back");
});
test("Next goes past games without a video, and past one that went while you watch", async () => {
  cleared(state.sessions[1]); cleared(state.sessions[2], "C2"); await games("A3"); assert.deepEqual([await press("n"), await press("n"), await press("n")], ["A4", "C2", "D1"]);
  state.sessions = JSON.parse(JSON.stringify(state.sessions)).filter((s) => s.id !== "e"); cleared(state.sessions[2]); assert.equal(await press("p"), "A4"); assert.doesNotMatch(seen()["More highlights"], /C|E/); assert.equal(await press("n"), "D1"); assert.equal(seen().next, false); assert.equal(await press("n"), "D1");
});
// Its game can be deleted, or drop out of the list, while you watch.
test("a highlight whose game isn't in the list any more plays on, and Next, Whole game and Back work", async () => {
  rounds(state.sessions[0]); await games("A2"); state.sessions = state.sessions.filter((s) => s.id !== "a"); drawReport("edit"); assert.deepEqual([seen().on, seen().Highlights], ["A2", "A1, *A2, A3, A4"]);
  await whole(); assert.equal(lit(), "Whole game"); await card("A3"); assert.equal(seen().on, "A3"); assert.equal(await press("n"), "B1"); await back(); assert.ok($("#gl"));
});
test("a game read again meanwhile, its highlight at another time: Next gets there all the same", async () => {
  await games("A1"); state.sessions = JSON.parse(JSON.stringify(state.sessions)); const m = of("A2").m; for (const k of ["at_ms", "start_ms", "end_ms"]) m[k] += 700; assert.equal(await press("n"), "A3", "the old one isn't there any more"); await $$(".sp-row button").find((b) => /A2/.test(text(b))).click(); await settle(); assert.equal(seen().on, "A2");
});
test("no video at all any more, and nobody knew: Next and Previous still work, by button and by key", () => {
  const css = read("one.css"), keys = fn("drawReplay"); assert.match(css, /\.one-hl\.no-film :is\(#b-prev, #b-next\) \{ display: grid; \}/); assert.ok(keys.indexOf("if (hl && !r.wide && /^[np]$/i.test(e.key))") > 0 && keys.indexOf("if (hl && !r.wide && /^[np]$/i.test(e.key))") < keys.indexOf("if (film && (Clipper.key(e)"));
});

// ---- the Games page ----
// The owner, 29 December, on a steal that just failed: "they shouldnt ever pop up as a gold star
// or on the home page". Here with more points than any other, so only the rule can keep it back.
test("a steal that just failed is only with its own game, last, and nowhere else", async () => {
  const miss = (s, title) => { const m = game("X", 1, [99]).moments[0]; s.moments.push({ ...m, title, at_ms: s.started_ms + 95e4, start_ms: s.started_ms + 949e3, end_ms: s.started_ms + 956e3, missed: true }); };
  const [a, b] = state.sessions, f = game("F", 0, []); miss(b, "oh B"); miss(f, "oh F"); state.sessions.unshift(f);
  await Home.render(); assert.equal($$(".hm-pick button").map((x) => text($("span", x)).slice(-2)).join(" "), "A1 B1 A2"); assert.equal(text($(".hm-hero h1")), "A1");
  assert.ok(!JSON.stringify(played.filter((p) => p[0] === "game").map((p) => p[3] ?? null)).includes("oh"), "no game's picture plays it"); assert.equal(Games.pictured(f), null); assert.equal(Games.pictured(b).m.title, "B1");
  way("under"); await Games.render(); assert.deepEqual($$(".gw").map((g) => $$(".hs-clip", g).map((x) => text($("span b", x))).join(" ")).slice(0, 3), ["oh F", "A1 A2 A3", "B1 oh B"]);
  await games("oh B"); let now = seen(); assert.equal(now.Highlights, "B1, *oh B"); assert.equal($$(".sp-row .rk").length, 0, "B1 is still the only real one: no numbers"); assert.doesNotMatch(now["More highlights"], /oh/);
  await games("A1"); assert.doesNotMatch(JSON.stringify(seen()), /oh/); assert.doesNotMatch(await through(), /oh/);
  // The montage, what the banner plays, and all the lists; only one the player saved is with the saved ones.
  assert.doesNotMatch([BestMoments.find(state.sessions, { all: true }), BestMoments.find(state.sessions), BestMoments.latest(state.sessions), BestMoments.top(b, 9)].flat().map(id).join(" ") + BestMoments.every(b).map((m) => m.title), /oh/);
  assert.equal(BestMoments.find(state.sessions, { saved: true }).length, 0); b.moments.at(-1).saved = true; assert.deepEqual(BestMoments.find(state.sessions, { saved: true }).map(id), ["oh B"]); assert.deepEqual(BestMoments.latest(state.sessions).map(id), ["A1", "B1", "A2"]);
});
test("every game has its best three under it, best first, and none twice", async () => {
  for (const w of ways) {
    way(w); await Games.render(); const under = $$(".gw").map((g) => `${g.dataset.gw}: ${$$(".hs-clip", g).map((b) => text($("span b", b))).join(" ")}`);
    assert.deepEqual(under, ["a: A1 A2 A3", "b: B1", "c: C1 C2", "d: D1", "e: E1 E2"]); assert.ok($$(".games").every((e) => e.matches(`.with.${w}`))); assert.match(text($("[data-id=a]")), /4 highlights/);
  }
});
test("the star goes first, a thumbs down goes, and a game without highlights or still being read has none under it; only the one that is read plays nothing", async () => {
  of("A3").m.star = true; of("A1").m.vote = -1; state.sessions.push({ ...game("F", 1, []) }, { ...game("G", 1, []), reading: true }, game("H", 1, [70], { moments: [{ title: "H1", score: 70, watch: false, at_ms: 1 }] }));
  await Games.render(); const l = (g) => $$(`[data-gw=${g}] .hs-clip span b`).map(text).join(" "); assert.deepEqual(["a", "f", "g", "h"].map(l), ["A3 A2 A4", "", "", ""]); assert.ok(["f", "g", "h"].every((g) => !$(`[data-gw=${g}] .gw-l`)));
  assert.deepEqual(played.filter(([k]) => k === "game").map((p) => p[2]).sort(), ["a", "b", "c", "d", "e", "f", "h"], "some action of the ones without a highlight");
});
test("pointing at a game plays that game, pointing at a highlight plays that one", async () => {
  await Games.render(); const [a] = played.filter(([k]) => k === "game"); assert.ok(a[1] === $(".gl[data-id=a]")); assert.ok(!$(".hs-clip", a[1]), "its highlights are beside it, not in it: only one of the two plays");
  assert.deepEqual(played.filter(([k]) => k === "clip").map(([, b, t]) => [text($("span b", b)), t]), ["A1", "A2", "A3", "B1", "C1", "C2", "D1", "E1", "E2"].map((t) => [t, t]));
});
// 29 December: each older game the new version was done with drew the whole page anew, over what played.
test("a game that changed is drawn anew alone, and what it says of its clips is new for the others too", async () => {
  const all = () => $$(".gw"), again = () => { state.sessions = JSON.parse(JSON.stringify(state.sessions)); played = []; Games.draw(); };
  await Games.render(); const was = all(); Object.assign(of("A1").m, { action: [1] }); again(); assert.ok(all().every((e, i) => e === was[i])); assert.deepEqual(played, [], "nothing asks for the mouse twice"); assert.deepEqual($("[data-gw=a] .hs-clip")._x.m.action, [1]);
  of("B1").m.title = "B9"; again(); assert.deepEqual(all().map((e, i) => e === was[i]), [true, false, true, true, true]); assert.deepEqual(played.map((p) => p[2]), ["b", "B9"]);
  state.sessions.shift(); again(); assert.deepEqual(all().map((e) => e.dataset.gw), ["b", "c", "d", "e"]); assert.equal(played.length, 10);
});
test("saving a clip, or keeping its game, leaves what plays there alone", async () => {
  await Games.render(); const g = $("[data-gw=a]"), clip = $(".hs-clip", g); of("A1").m.saved = true; played = []; Games.draw();
  assert.ok($("[data-gw=a]") === g && $(".hs-clip", g) === clip); assert.deepEqual(played, []); assert.deepEqual($$(".sv", g).map((b) => [text(b), !!b.onclick]), [["Saved", true], ["Save", true], ["Save", true]]);
});
test("on Home a game plays by the same code as on Games, on its own picture", async () => {
  state.sessions.push(game("F", 3, []), { ...game("G", 3, []), footage_deleted: true }); await Home.render(); assert.deepEqual(played.map(([k, el, s, pic]) => [k, el.dataset.game, s, pic.parentElement === $(".pic", el)]).sort((a, b) => (a[1] < b[1] ? -1 : 1)), ["a", "b", "c", "d", "e", "f"].map((g) => ["game", g, g, true]));
});
// The room was needed while Home was open: its card stayed, and played nothing.
test("on Home a highlight whose video was just removed goes, whichever it was, and the next one comes up", async () => {
  await Home.render(); const up = () => $$(".hm-pick button").map((b) => text($("span", b))).join(", "); assert.equal(up(), "1A1, 2B1, 3A2");
  of("A2").m.watch = false; Home.draw(); assert.equal(up(), "1A1, 2B1, 3A3"); played.length = 0;
  for (const s of state.sessions.slice(2)) { s.footage_deleted = true; for (const m of s.moments) m.watch = false; } Home.draw(); assert.deepEqual(played.map((p) => p[2]), ["a", "b"], "and its game has nothing to play under the mouse");
});
test("the montage is on top of Games: Watch opens it there, or a single clip in its game", async () => {
  await opens("#/games"); assert.ok($("#gl-top #bn")); const x = of("C1"); Banner.open({ x }); await settle(); assert.equal(seen().on, "C1"); await back(); assert.ok($("#gl-top #bn"));
  const film = []; const was = Montage.open; Montage.open = (it) => film.push(it); try { Banner.open({ cuts: [] }); } finally { Montage.open = was; } assert.equal(film.length, 1);
  state.sessions = []; await Games.render(); assert.ok(!$("#bn"));
});
// Somebody who deletes every game after playing it: the montage played on, with its button, over "No games yet".
test("the montage goes with the last game, is made anew without a deleted one, and the first highlight brings it", async () => {
  const did = [], was = { ...Banner }; Object.assign(Banner, { stop: () => did.push("stop"), again: () => did.push("again"), wire: () => did.push("wire") }); const now = (l) => { did.length = 0; state.sessions = l; Games.draw(); return did.join(" "); };
  try {
    const l = usual(); await Games.render(); assert.equal(now(l.slice(1)), "stop wire"); assert.equal(now([...l.slice(1)]), "", "nothing changed: it plays on"); assert.equal(now(l), "again", "Undo: in it the next time around");
    assert.equal(now([]), "stop"); assert.ok(!$("#bn")); assert.equal(now([game("F", 1, [])]), "wire"); assert.equal(now([game("F", 1, []), game("G", 1, [])]), ""); assert.equal(now([game("F", 1, [50])]), "stop wire");
  } finally { Object.assign(Banner, was); }
});
test("every video deleted and nothing saved: a line says why nothing plays; without a highlight ever, or with one that plays, there is none", async () => {
  const says = async (...l) => { state.sessions = l; await Games.render(); return text($("#gl-top .hs-none") || { textContent: "" }); }, gone = (g) => { g.footage_deleted = true; g.moments.forEach((m) => (m.watch = false)); return g; };
  assert.match(await says(gone(game("A", 1, [90])), gone(game("B", 2, [80]))), /^There's no montage right now, because it needs games that still have their video\. Your saved highlights are safe\.$/);
  assert.equal(await says(gone(game("A", 1, [])), game("B", 2, [])), ""); assert.equal(await says(gone(game("A", 1, [90])), game("B", 2, [80])), ""); assert.equal(await says(), "");
});

// ---- Saved ----
test("Saved has only the saved ones, newest first, and says how it fills", async () => {
  await Showcase.render(); assert.match(text($("#hl")), /^Highlights ?Beta.*Nothing saved yet\. Click Save on a highlight to keep it here, along with its video\. Gold star highlights are saved automatically\.$/);
  state.settings.save_stars = false; $("#hl")._key = null; Showcase.draw(); assert.doesNotMatch(text($("#hl")), /by themselves/, "switched off they aren't"); state.settings = {};
  ["A4", "C1", "E2"].forEach((t) => (of(t).m.saved = true)); of("E2").m.vote = -1; await Showcase.render(); assert.deepEqual($$(".hs-clip span b").map(text), ["A4", "C1", "E2"]);
  assert.ok(!$("[data-show]"), "no second tab in it");
  // While the first game is being read too: this page is only for what you save.
  state.sessions = [{ ...game("A", 1, []), reading: true }]; await Showcase.render(); assert.match(text($("#hl")), /Nothing saved yet/);
});
// The owner, 30 December: "I'd want it to be a random highlight each time", turned around so nobody takes it for Games.
test("on top of Saved plays one you saved, another one each time, and never one that isn't there", async () => {
  await Showcase.render(); assert.ok(!$("#bn"), "nothing saved, nothing on top");
  ["A4", "C1", "E2"].forEach((t) => { of(t).m.saved = true; of(t).m.watch = true; }); const seen = []; for (let i = 0; i < 12; i++) { await Showcase.render(); seen.push(Banner.one.m.title); }
  assert.ok(seen.every((t) => ["A4", "C1", "E2"].includes(t))); assert.ok(seen.every((t, i) => !i || t !== seen[i - 1]), "never the same twice in a row: " + seen); assert.ok(new Set(seen).size > 1);
  const at = Banner.one; Showcase.draw(); $("#hl")._key = null; Showcase.draw(); assert.equal(Banner.one, at, "it stays while the list is drawn anew");
  at.m.saved = false; $("#hl")._key = null; Showcase.draw(); assert.notEqual(Banner.one.m.title, at.m.title, "taken off, and the next one plays"); assert.equal($$("#bn").length, 1);
  ["A4", "C1", "E2"].forEach((t) => (of(t).m.saved = t === "C1")); await Showcase.render(); await Showcase.render(); assert.equal(Banner.one.m.title, "C1", "the only one there is");
  // It goes on by itself through all of them before one comes again.
  assert.equal(Banner.pick().m.title, "C1", "around again"); ["A4", "C1", "E2"].forEach((t) => (of(t).m.saved = true)); await Showcase.render();
  const first = [Banner.one, Banner.pick(), Banner.pick()].map((x) => x.m.title), more = [1, 2, 3].map(() => Banner.pick().m.title); assert.deepEqual([...first].sort(), ["A4", "C1", "E2"]); assert.deepEqual([...more].sort(), ["A4", "C1", "E2"]); assert.notEqual(first[2], more[0]);
  // One that is opened already is taken off: the one that plays stays.
  const on = Banner.one.m.title, next = Banner.pick().m.title === on ? Banner.pick() : of(first.find((t) => t !== on)); next.m.saved = false; $("#hl")._key = null; Showcase.draw(); assert.equal(Banner.one.m.title, on); for (let i = 0; i < 4; i++) assert.notEqual(Banner.pick().m.title, next.m.title); next.m.saved = true;
  ["A4", "E2"].forEach((t) => (of(t).m.saved = false)); of("C1").m.watch = false; await Showcase.render(); assert.ok(!$("#bn"), "its video is gone");
});
// Not after every game: it said your best moments show up a few minutes after the game.
// The owner, 29 December: "I don't remember saving a lot of them."
test("only Saved says which ones the app saved, and one you save yourself is yours", async () => {
  const says = () => $$(".hs-clip small").map((e) => /, saved by the app$/.test(text(e)));
  Object.assign(of("A1").m, { saved: true, by_app: true }); of("C1").m.saved = true;
  await Games.render(); assert.ok(says().length && !says().includes(true), "not on Games"); await opens("#/game/a"); assert.ok(!/saved by the app/.test(text(document.root)), "nor in its game");
  await Showcase.render(); assert.deepEqual(says(), [true, false], "nothing of one that isn't noted");
  // Off and on again before the app is told: Undo leaves it the app's, Save makes it yours.
  const m = of("A1").m, b = {}, press = () => b.onclick({ stopPropagation() {} }), told = () => calls.filter((c) => c[0] === "mark_moment").map((c) => [c[1].saved, c[1].mine]), was = globalThis.undone; let end; Picks.wireSave(b, { s: of("A1").s, m }); globalThis.undone = () => new Promise((r) => (end = r));
  try {
    await press(); end(true); await settle(); assert.deepEqual([m.saved, m.by_app, told()], [true, true, [[true, false]]]);
    await press(); await press(); end(false); await settle(); assert.deepEqual([m.saved, m.by_app, told().at(-1)], [true, false, [true, true]]);
    m.by_app = true; await press(); end(false); await settle(); assert.deepEqual([m.saved, m.by_app, told().at(-1)], [false, false, [false, undefined]]);
  } finally { globalThis.undone = was; }
});
// The owner, 30 December: "saved tab just kind of fills up". Weeks, then months, each with how many it has.
test("Saved highlights stand in weeks, older ones in months, and montages and games have their own tab", async () => {
  const back = (d) => new Date().setHours(12, 0, 0, 0) - d * 864e5, day = (new Date().getDay() + 6) % 7, old = new Date(back(day + 40)).toLocaleDateString("en-US", { month: "long", ...(new Date(back(day + 40)).getFullYear() === new Date().getFullYear() ? {} : { year: "numeric" }) });
  for (const t of ["A1", "A2", "C1", "E1"]) of(t).m.saved = true; of("A1").s.started_ms = back(0); of("C1").s.started_ms = back(day + 3); of("E1").s.started_ms = back(day + 40); state.sessions.sort((a, b) => b.started_ms - a.started_ms);
  await Showcase.render(); assert.deepEqual($$(".hs-week").map(text), ["This week 2", "Last week 1", `${old} 1`]); assert.deepEqual($$("[data-kind]").map(text), ["Highlights 4"], "nothing else is saved");
});
test("on Saved the X asks first and says what goes, and only a yes takes it off", async () => {
  // A1: its game's video is there. C1: that game is saved too. D1: only the saved piece is left. E1 and E2: the same piece.
  for (const t of ["A1", "C1", "D1", "E1", "E2"]) of(t).m.saved = true; of("C1").s.kept = true; for (const t of ["D1", "E1"]) of(t).s.footage_deleted = true; of("E2").m.start_ms = of("E1").m.start_ms - 5e3; of("E2").m.end_ms = of("E1").m.start_ms - 1e3;
  state.montages = [{ id: "m1", path: "a.mp4", at_ms: 1, all: 40, days: [5], small: "", from: 0, end: 40, pieces: [{ game: "a", from: 0, to: 9 }] }];
  const was = { ask: globalThis.ask, undone: globalThis.undone, keepGame: globalThis.keepGame }, asked = [], off = []; let yes = null;
  Object.assign(globalThis, { UNDO: 15, ask: async (h) => { asked.push(text(h)); return yes; }, undone: async (t) => { off.push(t); return true; }, keepGame: async (...a) => off.push(a) });
  try {
    await Showcase.render(); const tab = (k) => $(`[data-kind="${k}"]`).onclick(), cards = () => $$(".hs-kept .gw").length ? $$(".hs-kept .gw") : $$(".hs-tile"), x = (t) => $(".hs-x", cards().find((c) => text(c).includes(t))), press = async (t) => { await x(t).onclick({ stopPropagation() {} }); await settle(); return asked.at(-1); };
    assert.deepEqual($$("[data-kind]").map(text), ["Highlights 5", "Montages 1", "Games 1"]); for (const [k, n] of [["films", 1], ["games", 1], ["clips", 5]]) { tab(k); assert.equal(cards().length, n, k); for (const c of cards()) { assert.equal($$(".hs-mark", c).length, 1); assert.equal($$(k === "games" ? ".keep, .del" : ".sv", c).length, 0, "no word Saved, and nothing else to press"); if (k === "games") assert.deepEqual($$(".hs-tile", c).map((e) => e.dataset.goes).length, BestMoments.own(state.sessions.find((s) => s.id === "c")).length, "with its highlights under it"); assert.match($(".hs-x", c).getAttribute("title"), /^Remove from Saved$/); } }
    assert.match(await press("A1"), /^Remove this highlight from Saved\? A1 , Map A, yesterday at 9:00 PM Its game still has the video, so nothing is deleted now\. It may be deleted later to make room for new games\. You can undo it for 15 seconds\. Remove Cancel$/);
    assert.match(await press("C1"), /still has the video and is saved too, so nothing is deleted\./); assert.match(await press("D1"), /^Delete this highlight for good\?.*already deleted.*be deleted too.*then it's gone for good\. Delete Cancel$/);
    assert.match(await press("E1"), /^Remove this highlight from Saved\?.*Another saved highlight uses the same part/);
    of("A1").m.watch = false; assert.match(await press("A1"), /already gone, so there's nothing left to watch/); of("A1").m.watch = true;
    tab("games"); assert.match(asked[0] && await (async () => { await $(".hs-x", $(".hs-kept .gw")).onclick({ stopPropagation() {} }); return asked.at(-1); })(), /^Remove this game from Saved\? Map C ?, .*still in Games\. Its video may be deleted later.*Its saved highlight stays on this page/);
    tab("clips"); assert.deepEqual([off.length, cards().length, calls.filter((c) => c[0] === "mark_moment").length], [0, 5, 0], "Cancel changes nothing");
    yes = "yes"; const n = asked.length; await press("D1"); assert.deepEqual([asked.length - n, off], [1, ["No longer saved"]], "asked once, and Undo is there"); assert.deepEqual([of("D1").m.saved, cards().length], [true, 5], "Undo was pressed: its card is back");
    tab("games"); await $(".hs-x", $(".hs-kept .gw")).onclick({ stopPropagation() {} }); assert.deepEqual(off.at(-1), ["c", false]);
  } finally { Object.assign(globalThis, { ask: was.ask, undone: was.undone, keepGame: was.keepGame }); }
});
test("Saved without any game yet says how it fills too", async () => {
  state.sessions = []; await Showcase.render(); const says = text($("#hl")); assert.match(says, /^Nothing saved yet/); assert.match(says, /Click Save on a highlight to keep it here, along with its video\./); assert.doesNotMatch(says, /after the game/);
  way("apart"); await Showcase.render(); assert.match(text($("#hl")), /^No highlights yet.*a few minutes after the game\./);
});
test("the tab, the way back and the message after Save call it what it is", async () => {
  const nav = /^if \(BestMoments\.together\(\)\).*data-route="highlights".*$/m.exec(app)[0], name = new Function("BestMoments", `${/^  const deep = .*$/m.exec(app)[0]}\nreturn name;`), named = (h) => name(BestMoments)(h), said = [], was = toast; globalThis.toast = (t) => said.push(t);
  const tab = () => { document.root.innerHTML = /<nav class="nav">[^]*?<\/nav>/.exec(read("index.html"))[0]; new Function(nav)(); return $$(".nav a").map(text).join(", "); };
  for (const w of [...ways, "apart"]) {
    way(w); const old = w === "apart", x = of("A1"); x.m.saved = false; assert.equal(tab(), `Home, Games, ${old ? "Highlights" : "Saved"}, Progress, Settings`); assert.equal(named("#/highlights"), old ? "Highlights" : "Saved");
    const b = document.createElement("button"); Picks.wireSave(b, x); await b.click(); assert.equal(said.at(-1), old ? "Saved. You'll find it in Highlights, under Saved." : "Saved. You'll find it under Saved.");
  }
  globalThis.toast = was;
});

// ---- found while these were written, and not right yet ----
test("Next gets to every highlight there is once, and then it's over", async () => {
  const all = {}; await games("A1"); all["from a night of two games"] = await through(); await games("D1"); all["from a night of one"] = await through(); await home(); all["from Home"] = await through(); await saved("A4", "A4"); all["from Saved"] = await through();
  assert.deepEqual(Object.entries(all).filter(([, l]) => / again$/.test(l) || !["A", "B", "C", "D", "E"].every((g) => l.includes(g))), [], "round and round, and some games never come");
});
test("Previous goes back to the one Next came from, also in the game before", async () => {
  await games("A3"); assert.deepEqual([await press("n"), await press("n")], ["A4", "B1"]); assert.equal(seen().prev, true); assert.equal(await press("p"), "A4");
});
test("the only recent highlight there is shows somewhere", async () => {
  state.sessions = [game("A", 1, [90]), game("B", 1, [12])]; await games("B1"); assert.match(Object.values(seen()).join(), /A1/);
});
test("one of another game that got a thumbs down while you watch is gone from below", async () => {
  const below = async (t) => { await $$(".h-other .hs-clip").find((b) => text($("span b", b)) === t).click(); await settle(); return seen()["More highlights"]; };
  await games("A3"); assert.match(await below("C1"), /A3/); of("A3").m.vote = -1; assert.doesNotMatch(await below("D1"), /A3/);
});
// The owner, 29 December: they were left out because they filled the Highlights tab. Under their own game they fill nothing.
test("a bot match has its highlights under it, whatever the switch says; only Home and the lists go by it", async () => {
  state.sessions[1].bots = true; for (const on of [true, false]) { state.settings.bot_highlights = on; await Games.render(); assert.ok($("[data-gw=b] .hs-clip"), String(on)); }
  await games("B1"); assert.equal(seen().on, "B1"); assert.equal(seen().Highlights, "*B1");
});
test("back on Games, the keys are on the highlight that was opened", async () => {
  await opens("#/games"); const b = $$(".hs-clip").find((e) => text($("span b", e)) === "C1"); b.focus(); await b.click(); await settle(); await back(); assert.equal(document.activeElement.matches(".hs-clip") && text($("span b", document.activeElement)), "C1");
});

// ---- the way back ----
test("one word in the code goes back to the old pages, and an unknown one kept on a PC changes nothing", () => {
  const src = read("moments.js").replace("if (typeof module", "return BestMoments; if (typeof module"), made = (usual) => new Function("localStorage", src.replace(/USUAL = "\w+"/, `USUAL = "${usual}"`))(localStorage);
  assert.equal(src.match(/USUAL = "/g).length, 1); assert.doesNotMatch(["app", "banner", "games", "home", "picks", "one", "showcase", "whats-new"].map((f) => read(f + ".js")).join(), /fr\.way/, "nobody else decides it");
  for (const w of ["apart", "under", "beside"]) { const it = made(w); way(null); assert.deepEqual([it.way(), it.together()], [w, w !== "apart"]); way("sideways"); assert.equal(it.way(), w); way("apart"); assert.equal(it.together(), false); }
});
test("back on the old pages: Games as it was, without a montage and without highlights under a game", async () => {
  way("apart"); of("A3").m.star = true; const hovered = [], was = BestMoments.hover; BestMoments.hover = (el, pic, x) => hovered.push([el.dataset.id || el.dataset.game, id(x)]);
  try {
    await Games.render(); assert.deepEqual([$$(".gw").length, $$(".hs-clip").length, !!$("#bn"), !!$(".hs-beta"), $$(".games > .gl").length], [0, 0, false, false, 5]); assert.equal(text($("[data-id=a] strong")), "A3");
    const each = [["a", "A3"], ["b", "B1"], ["c", "C1"], ["d", "D1"], ["e", "E1"]]; assert.deepEqual([hovered, played], [each, []]); hovered.length = 0; await Home.render(); assert.deepEqual([hovered, played], [each, []]);
  } finally { BestMoments.hover = was; }
});
test("back on the old pages: Highlights has them all, with the montage and its Saved tab", async () => {
  way("apart"); const m = {}; new Function("module", read("showcase.js"))(m); const { Showcase } = m.exports; // as after a start: nothing picked yet
  of("C2").m.saved = true; await Showcase.render(); assert.deepEqual($$("[data-show]").map(text), ["All highlights", "Saved"]); assert.ok($("#bn")); assert.ok(!$("#hl h1"));
  await $("[data-time=all]").click(); assert.deepEqual($$(".hs-clip span b").map(text), ["A1", "B1", "C1", "A2", "D1", "E1", "A3", "C2", "E2", "A4"]); await $("[data-show=saved]").click(); assert.deepEqual($$(".hs-clip span b").map(text), ["C2"]);
});
test("back on the old pages: a highlight opens on the page of its game there too", async () => {
  way("apart"); await home(); assert.deepEqual(seen(), { on: "A1", prev: false, next: true, Highlights: "*A1, A2, A3, A4", "More highlights": "B1, C1, D1, E1" }); assert.equal(await press("n"), "A2");
  await opens("#/highlights"); One.open(of("C1"), [of("C1"), of("D1")]); await settle(); assert.equal(seen().on, "C1"); assert.equal(text($(".gm-back")), "Highlights"); assert.match(await through(), /^C1 C2 D1 /);
});
