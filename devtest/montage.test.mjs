// The montage as a page (ui/montage.js): what is in it and when, what stays with a saved one,
// and saving with Undo. How it looks and its keys: devtest/tools/clicks.
// node --test devtest/montage.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
const asked = [], said = [], soon = []; let undo = null, fails = null, app = [], shown = [], drawn = 0;
Object.assign(globalThis, {
  mapVars: () => "", mapLook: () => ({}), ICON: { play: "", mark: "" }, UNDO: 15, document: { addEventListener() {} }, clock: (ms) => `${Math.floor(ms / 6e4)}:${String(Math.floor(ms / 1e3) % 60).padStart(2, 0)}`,
  state: { sessions: [], montages: [] }, CSS: { escape: (s) => s }, esc: String, $: () => null, $$: () => shown, gone: (e) => e.status === "removed", toast: (t) => said.push(t), fileSrc: String,
  undone: (what) => { said.push(what); return new Promise((r) => (undo = r)); }, BestMoments: { together: () => true, view: async (s) => s.view }, Banner: { named: (days, old) => `${days} ${old}`, dated: (days) => `Dec ${days}` }, Showcase: { draw: () => drawn++ },
  invoke: async (cmd, a) => { if (cmd === "delete_soon") { soon.push(a.what); return; } asked.push([cmd, a.id ?? a.about?.id]); if (fails) throw fails; if (cmd === "save_montage") return (app = [{ ...a.about, path: "one.mp4" }, ...app]); if (cmd === "drop_montage") app = app.filter((k) => k.id !== a.id); return app; },
});
const need = createRequire(import.meta.url); globalThis.Picks = need("../ui/picks.js").Picks; const { Montage } = need("../ui/montage.js"), wait = () => new Promise((r) => setTimeout(r));

const events = [{ kind: "elim", t_ms: 11000 }, { kind: "revive", t_ms: 12000 }, { kind: "elim", t_ms: 11500, status: "removed" }, { kind: "assist", t_ms: 11600 }, { kind: "elim", t_ms: 40000 }];
const s = { id: "g1", map: "bernal", view: { session: { matches: [{ events }] } } }, x = { s, m: { round: 0, at_ms: 12000, title: "Clean sweep" } }, y = { s, m: { round: 0, at_ms: 40000, title: "One more", detail: "1 elim" } };
// 5 s of your team, two cuts of the first highlight, one of the second, 8 s of the ending.
// The report has each of them .8 s after it was: that is when its name was read.
const cut = (x, from, to, at) => ({ x, from, to, start_ms: 0, a: { first_ms: at - 800, at_ms: at - 800, each: [[at, at - 800]] } });
const made = { all: 21, list: [{ from: 60, to: 65 }, cut(x, 9.5, 11, 11000), cut(x, 10.5, 12, 12000), cut(y, 38, 43, 40000), { from: 300, to: 308 }] };
const show = { nights: [{ games: [{ started_ms: 5 }] }], cuts: made.list.filter((c) => c.x) };

test("a piece for each highlight in it, with what you did at the time of the film", async () => {
  const p = await Montage.pieces(show, made);
  assert.deepEqual([p.from, p.end], [5, 13]); assert.deepEqual(p.l.map((q) => [q.title, q.from, q.to]), [["Clean sweep", 5, 8], ["One more", 8, 13]]);
  assert.deepEqual(p.l.map((q) => q.did.map((e) => [e.kind, Math.round(e.t_ms)])), [[["elim", 5700], ["revive", 7200]], [["elim", 9200]]], "not the one taken off, nor an assist");
});
test("the same cuts are the same montage, others another one", () => {
  assert.equal(Montage.idOf(show), Montage.idOf({ cuts: [...show.cuts] })); assert.notEqual(Montage.idOf(show), Montage.idOf({ cuts: show.cuts.slice(1) })); assert.match(Montage.idOf(show), /^m[a-z0-9]+$/);
});
test("what stays with a saved one: its days, which it is called by, and nothing of the games themselves", async () => {
  const { l, from, end } = await Montage.pieces(show, made), k = Montage.about({ id: "m1", title: "Last night's montage", small: "2 highlights, Dec 28", all: 21, from, end, how: "won", pieces: l }, show);
  assert.deepEqual([k.title, k.days, k.old, k.small, k.at_ms, k.all, k.map], [undefined, [5], false, "2 highlights", 5, 21, "bernal"]);
  assert.deepEqual(k.pieces.map((p) => [p.game, p.at_ms, p.title, "x" in p]), [["g1", 12000, "Clean sweep", false], ["g1", 40000, "One more", false]]);
});
const film = async () => ({ plan: {}, about: { id: "m1", pieces: [] } }), button = () => (shown = [{ setAttribute(_, on) { this.on = on; } }])[0], clean = () => { asked.length = said.length = 0; app = []; state.montages = []; fails = null; return button(); };
test("Save is Saved at once, and it is on the list", async () => {
  const b = clean(), p = Montage.toggle("m1", film); await wait(); assert.deepEqual([b.innerHTML, b.on], ["Saved", true]); await p;
  assert.deepEqual(asked, [["save_montage", "m1"]]); assert.deepEqual(Montage.saved().map((k) => k.path), ["one.mp4"]); assert.equal(said.at(-1), "Saved. You'll find it under Saved.");
});
test("taken off: the app is told only when Undo is gone, and Undo brings it back", async () => {
  asked.length = soon.length = 0; const b = button(); let p = Montage.toggle("m1"); await wait(); assert.deepEqual([b.innerHTML, Montage.saved().length, asked.length, said.at(-1)], ["Save", 0, 0, "No longer saved"]);
  const was = drawn; undo(true); await p; assert.ok(drawn > was, "and the page Saved has it again"); assert.deepEqual([b.innerHTML, Montage.saved().length, asked.length], ["Saved", 1, 0]);
  p = Montage.toggle("m1"); await wait(); undo(false); await p; assert.deepEqual(asked, [["drop_montage", "m1"]]); assert.equal(Montage.saved().length, 0); assert.deepEqual(soon, ["montage", null, "montage"], "and it knows of it if it's closed before that");
});
test("saved again while Undo is there: nothing is dropped, and nothing is made twice", async () => {
  clean(); await Montage.toggle("m1", film); asked.length = 0; const p = Montage.toggle("m1"); await wait(); await Montage.toggle("m1", film); undo(false); await p;
  assert.deepEqual(asked, []); assert.equal(Montage.saved().length, 1);
});
test("the app couldn't make it: that is said, its card can be removed, and it can be saved once more", async () => {
  const b = clean(); await Montage.toggle("m1", film); const [k] = state.montages; Montage.told([{ ...k, path: null, failed: "A video is gone." }]);
  assert.match(said.at(-1), /couldn't be saved: A video is gone\./); assert.equal(b.innerHTML, "Save"); assert.match(Montage.tile({ ...state.montages[0], pieces: [{ game: "g1" }], small: "", days: [5] }), /A video is gone\..*Remove this montage from Saved/s);
  Montage.told(state.montages); assert.equal(said.length, 2, "said once"); asked.length = 0; await Montage.toggle("m1", film); assert.deepEqual([asked[0][0], b.innerHTML], ["save_montage", "Saved"]);
  Montage.told([{ ...k, failed: "A video is gone." }]); const p = Montage.toggle("m1"); await wait(); assert.equal(said.at(-1), "Removed"); undo(false); await p; assert.deepEqual(asked.at(-1), ["drop_montage", "m1"]);
});
test("its question on the page Saved says what goes: a video only where there is one", () => {
  const k = { id: "m1", days: [5], small: "", all: 40, pieces: [{ game: "g1" }] }, ask = (o) => Montage.offHtml({ ...k, ...o }).replace(/<[^>]*>/g, " ");
  assert.match(ask({ path: "a.mp4" }), /Delete this montage for good\?.*This also deletes its video\. The highlights in it aren't affected.*undo it for 15 seconds, then it's gone for good.*Delete +Cancel/);
  assert.match(ask({ later: true }), /Remove this montage from Saved\?.*hasn't been made yet, so you won't get one\..*undo it for 15 seconds\. .*Remove +Cancel/); assert.match(ask({ failed: "A video is gone." }), /couldn't be saved, so it has no video/);
});
test("while the game is open its card says when it's made", () => {
  const k = { id: "m1", days: [5], small: "", all: 40, pieces: [{ game: "g1" }] }, says = (o) => Montage.tile({ ...k, ...o });
  assert.match(says({ later: true }), /Made when you close the game/); assert.match(says({}), /Being made/); assert.match(says({ path: "a.mp4" }), /Montage, 0:40/);
  assert.match(says({ path: "a.mp4", small: "2 highlights" }), /<small>2 highlights, Dec 5<\/small>/); // its name says Tonight only today
});
test("it couldn't be saved: it isn't called Saved, and the reason is said", async () => {
  const b = clean(); fails = "The drive is full."; await Montage.toggle("m1", film); assert.deepEqual([b.innerHTML, Montage.saved().length, said.at(-1)], ["Save", 0, "Your montage wasn't saved: The drive is full."]);
});
