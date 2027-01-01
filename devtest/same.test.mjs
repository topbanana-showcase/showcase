// "Once you learn how something in the app works, it should work the same way everywhere"
// (the owner, 29 December): node --test devtest/same.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { createRequire } from "node:module";
const need = createRequire(import.meta.url), ui = new URL("../ui/", import.meta.url), read = (f) => readFileSync(new URL(f, ui), "utf8").replace(/\r\n/g, "\n");
const app = read("app.js").split("var MockBackend")[0], fn = (n) => new RegExp(`^(?:async )?function ${n}\\([^]*?^}`, "m").exec(app)[0], line = (n) => new RegExp(`^const ${n} = .*$`, "m").exec(app)[0];
const { BestMoments } = need("../ui/moments.js"), nap = () => new Promise((r) => setImmediate(r));

// ---- a game is saved like a highlight, and taken off with the same Undo ----
function game(kept) {
  const disk = { kept }, told = [], said = [], state = { sessions: [] }; let answer;
  const world = { BestMoments, state, esc: String, invoke: async (c, a) => { told.push([c, a.keep]); disk.kept = a.keep; }, toast: (t) => said.push(t), undone: (what) => { said.push(what); answer?.(false); return new Promise((r) => (answer = r)); }, $: () => null, Home: { draw() {} }, Showcase: { draw() {} }, going: new Map() };
  world.loadGames = async () => { state.sessions = world.without([{ id: "g", kept: disk.kept, moments: [] }]); };
  const made = new Function(...Object.keys(world), `${[line("redrawn"), fn("keepGame"), fn("unsave"), fn("without")].join("\n")}\nreturn { keepGame, without };`); Object.assign(world, { without: null });
  const all = made(...Object.keys(world).map((k) => (k === "loadGames" ? () => world.loadGames() : world[k]))); world.without = all.without;
  return { told, said, keep: async (yes) => { const ok = await all.keepGame("g", yes); await nap(); return ok; }, end: async (yes) => { answer(yes); await nap(); await nap(); }, now: () => state.sessions[0]?.kept };
}
test("a game no longer saved: at once on the page, for the app only when Undo is gone", async () => {
  const s = game(true); assert.equal(await s.keep(false), true); assert.deepEqual([s.now(), s.told, s.said], [false, [], ["No longer saved"]]);
  await s.end(false); assert.deepEqual([s.now(), s.told], [false, [["keep_game", false]]]); assert.equal(BestMoments.unsaved.size, 0);
});
test("Undo: the app never heard of it, so the game's video can't be gone", async () => {
  const s = game(true); await s.keep(false); await s.end(true); assert.deepEqual([s.now(), s.told], [true, []]);
});
test("saved again before Undo is gone, it stays saved", async () => {
  const s = game(true); await s.keep(false); await s.keep(true); assert.match(s.said.at(-1), /^Saved\. You'll find it .*under Saved\.$/); await s.end(false); assert.deepEqual([s.now(), s.told], [true, [["keep_game", true]]]);
});
test("whatever is taken off with one click is said and undone in one way", () => {
  for (const [f, what] of [["app.js", /undone\("No longer saved"\)/], ["picks.js", /undone\("No longer saved"\)/], ["app.js", /await undone\(\)/], ["app.js", /undone\(`\$\{kind\[0\]\.toUpperCase\(\)\}\$\{kind\.slice\(1\)\} removed`\)/], ["showcase.js", /undone\("Let go"\)/]]) assert.match(read(f), what);
  assert.equal(app.match(/>Undo</g).length, 1, "one Undo, one look");
});

// ---- delete, on the game's own page too ----
test("a game can be deleted on its own page: back to where you came from, with Undo there", async () => {
  Object.assign(globalThis, { state: { status: {} }, esc: String, KEPT_TIP: "", KEEP_TIP: "", exportLabel: () => "Export video", Back: { link: () => "" }, when: () => ({ day: "Today", time: "9 PM" }), modeOnly: () => "Ranked", mapLook: () => ({ title: "Kyoto" }), mapVars: () => "", readNowBtn: () => "" });
  const { Game } = need("../ui/game.js"), view = (more) => ({ session: { id: "g", matches: [], totals: {}, started_ms: 1 }, chunks: [], ...more }), has = (v) => /id="del-btn"/.test(Game.tools(v));
  assert.ok(has(view()), "also without its video"); assert.ok(!has(view({ live: true })), "not while you play it");
  assert.match(read("app.js"), /db = \$\("#del-btn"\); if \(db\) db\.onclick = \(\) => deleteGame\(s\.id\)/);
  const did = [], run = (open, undo) => new Function("invoke", "state", "ask", "deleteHtml", "readingPct", "noNeed", "delMenu", "going", "isOpen", "Back", "redrawn", "undone", "leftText", "toast", "esc", "BestMoments", `${fn("deleteGame")}\nreturn deleteGame;`)(
    async (c, a) => { did.push(c + (a.what === null ? " no" : "")); return c === "game_copies" || c === "delete_session" ? [] : [1, 1]; }, { sessions: [] }, async () => "game", () => "", () => null, () => "", null, new Map(), () => open, { out: () => did.push("back") }, async () => did.push("drawn"), async () => undo, String, () => {}, String, { forget() {} })("g");
  await run(true, false); assert.deepEqual(did, ["game_copies", "video_frees", "delete_soon", "back", "drawn", "delete_session", "drawn"]);
  did.length = 0; await run(false, true); assert.deepEqual(did, ["game_copies", "video_frees", "delete_soon", "drawn", "delete_soon no", "drawn"], "from its card nothing is left, and Undo tells the app");
});

// ---- questions, buttons, words ----
const pages = readdirSync(ui).filter((f) => f.endsWith(".js") && !["notes.js", "dial.js"].includes(f)).map((f) => [f, f === "app.js" ? app : read(f)]); // notes.js: what was said back then. dial.js goes again
test("a question has what it does first and Cancel last, and Enter never deletes", () => {
  let n = 0;
  for (const [f, t] of pages) for (const [, b] of t.matchAll(/ask-btns">((?:<button[^]*?<\/button>)+)<\/div>/g)) {
    const l = [...b.matchAll(/<button([^]*?)>([^<]*)<\/button>/g)].map((x) => ({ how: x[1], says: x[2] })); if (l.length < 2 || f === "whats-new.js") continue; n++;
    assert.match(l.at(-1).how, /value=""/, `${f}: ${l.map((x) => x.says)}`); assert.doesNotMatch(l[0].how, /value=""( |$)/);
    if (/Delete|Clear|Remove/.test(l[0].says)) { assert.equal(l.at(-1).says, "Cancel"); assert.match(l.at(-1).how, /autofocus/); }
  }
  assert.ok(n >= 7, String(n));
});
test("one word for each thing", () => {
  const old = /Keep game|"Kept|>Kept|Kept games|games you kept|No footage|Fullscreen \(|recordings folder|[Bb]est moments?\b|Save clip|Save short clip|No clips|Nothing was saved/;
  const shown = (t) => t.replace(/^\s*\/\/.*$/gm, "").replace(/\s\/\/ .*$/gm, "");
  for (const [f, t] of pages) { const m = old.exec(shown(t)); assert.ok(!m, `${f}: ${m && shown(t).slice(m.index - 60, m.index + 60)}`); }
});
// Taken out on 29 December and put back the same day: nothing people could do goes away unasked.
test("the right button does one thing, in the feed and the scoreboard, and what has it says so; Settings don't say Saved", () => {
  for (const [f, t] of pages) if (!["reel.js", "app.js"].includes(f)) assert.doesNotMatch(t, /\.oncontextmenu/, f); // reel.js: it moves the timeline
  const app = read("app.js"); assert.equal(app.match(/\.oncontextmenu = [^;]*soloFilter/g).length, 4); assert.equal(app.match(/title="[^"]*[Rr]ight-click|\.title = "[^"]*Right-click/g).length, 5); assert.match(read("reel.js"), /Right-click to jump from one to the next/);
  assert.doesNotMatch(read("settings.js"), /textContent = "Saved"/);
});
test("numbers only where the first is the best", () => assert.match(read("showcase.js"), /rank: F\.order === "best" \? i \+ 1 : ""/));
