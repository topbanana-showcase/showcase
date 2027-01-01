// The film Watch opens (ui/film.js): which sounds, how loud, and the ending on a win.
// node --test devtest/film.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
const rust = readFileSync(new URL("../app/src/clipshow.rs", import.meta.url), "utf8"), num = (n) => Number(new RegExp(`const ${n}: [a-z0-9]+ = ([\\d._]+);`).exec(rust)[1].replace("_", ""));
const RULES = Object.fromEntries(["doors_ms", "doors_lean", "doors_soft", "tail_ms", "lead_ms", "come_ms", "under", "black_ms", "end_ms"].map((k) => [k, num(k.toUpperCase())]).concat([["stage", 2]]));
let level = () => -23, asked = [];
Object.assign(globalThis, { document: { addEventListener() {} }, $: () => null, $$: () => [], fileSrc: (p) => p, gone: (e) => e.status === "removed", state: { sessions: [] }, ICON: {},
  invoke: async (c, a) => (c === "show_rules" ? RULES : (asked.push(...a.parts), a.parts.map(level))) });
const need = createRequire(import.meta.url), { BestMoments } = need("../ui/moments.js"); globalThis.BestMoments = BestMoments;
const { Banner } = need("../ui/banner.js"); globalThis.Banner = Banner; const { Film } = need("../ui/film.js");

const DAY = 864e5, T0 = new Date(2026, 11, 22, 20).getTime(), views = {}, WON = [301350, 309e3]; // the doors are shut 1.35 s before the first
BestMoments.view = async (s) => views[s.id];
// A game with one highlight: an elim seen at 159.4 s, in one file with its game's sound.
function game(id, { day = 0, won = false, clear = 200e3, chunks, sound = true, quiet = false, passed } = {}) {
  const s = { id, started_ms: T0 + day * DAY, result: won ? "victory" : "out" }, m = { round: 0, start_ms: 150e3, at_ms: 158e3, end_ms: 180e3 };
  const a = { first_ms: 159400, at_ms: 159400, open_ms: 150e3, clear_ms: clear, elims: 1 };
  views[id] = { session: { matches: [{ ended_ms: 290e3, events: [] }], stage: { ...(won && !quiet ? { winners: WON } : {}), ...(passed ? { qualified: passed } : {}) } }, chunks: chunks || [{ file: id, path: id, exists: true, start_ms: 0, end_ms: 360e3, tracks: sound ? [["mix", id + ".mix"], ["game", id + ".game"], ["other", id + ".comms"], ["mic", id + ".mic"]] : null }] };
  return { s, m, a };
}
// As the montage has it: 1.1 s before the elim, 0.7 after.
const cut = (x) => ({ ...Banner.scenes(views[x.s.id].chunks, [x.a.first_ms - 1100, x.a.at_ms + 700], "clip", "cut")[0], x, a: x.a, elim: x.a.at_ms / 1000 }), make = (games, intro = []) => Film.make({ intro, cuts: games.map(cut), nights: BestMoments.nights(games.map((x) => x.s)) });
async function film(games, intro = [{ src: "t", game: "t.game", from: 60, to: 66.5, look: "team", into: "flash" }]) {
  state.sessions = games.map((x) => x.s); return make(games, intro);
}
const near = (a, b, d = .001) => assert.ok(Math.abs(a - b) <= d, `${a} is not ${b}`), of = (f, look) => f.sounds.filter((s) => s.look === look);
// The same elim was 11 dB louder in the montage than in its game: in the app that comes off again.
test("in the app it is as loud as the game", () => {
  const db = (x) => 20 * Math.log10(x), s = (gain, look = "clip", early = 0) => ({ look, early, gain: 10 ** (gain / 20) });
  near(db(Film.listen([s(14, "team"), s(6), s(8), s(12), s(20, "won")])), -11); near(db(Film.listen([s(-4)])), 1); near(db(Film.listen([])), -11);
});
const heard = (s, t) => { const c = s.curve, i = c.findIndex((p) => p[0] > t); if (i < 0) return c.at(-1)[1]; if (!i) return c[0][1]; const [[a, x], [b, y]] = [c[i - 1], c[i]]; return x + ((y - x) * (t - a)) / (b - a); };

test("a win: the last cut goes on until the doors are shut 2.9 s after its elim, he speaks right after it, then the winners to the end", async () => {
  const f = await film([game("a"), game("b", { won: true }), game("c")]), last = f.list[3], doors = f.list.slice(0, 4).reduce((n, s) => n + s.to - s.from, 0);
  near(f.doors, doors); assert.equal(last.src, "c"); near(last.to - last.elim, 2.9); near(last.elim, 159.4);
  const w = f.list.slice(4); assert.deepEqual(w.map((s) => [s.src, s.look, s.into, s.from, s.to]), [["b", "won", "doors", 300, 309]]); near(f.all, doors + 9);
  // His voice and the celebration are one piece of sound, that never jumps. The first word is 350 ms into it.
  const [he, ...more] = of(f, "won"); assert.equal(more.length, 0); near(he.at + he.len, f.all); near(he.at + 300 - he.from, doors); near(he.at + .35, doors - 2.9 + .1);
  near(heard(he, he.at), 0); near(heard(he, he.at + .3), 1); near(heard(he, f.all), 0);
  // The elim is heard before the last cut goes down under him, and it is gone with the doors.
  const c = of(f, "clip").at(-1); near(heard(c, doors - 2.9), 1); near(heard(c, doors - 2), RULES.under); near(heard(c, doors), 0); near(c.at + c.len, doors);
});
test("the winners say when the game's doors open again: 1 s after they are shut, also over two files", async () => {
  const f = await film([game("w", { won: true })]), l = f.list.filter((s) => s.look === "won"), at = WON[0] / 1000 - 1.35 + 1;
  assert.ok(l.length); for (const s of l) near(s.turn + s.start_ms / 1000, at);
});
test("no win on those nights: it ends softly, and nothing of a win from another day is in it", async () => {
  const old = game("old", { won: true, day: -3 }), next = game("next", { won: true, day: 2 }), cuts = [game("a"), game("b", { day: 1 })]; state.sessions = [old, next, ...cuts].map((x) => x.s);
  const f = await make(cuts);
  assert.equal(f.doors, null); assert.deepEqual(f.list.map((s) => [s.src, s.from, s.to]), [["a", 158.3, 160.1], ["b", 158.3, 160.1]], "as the silent one");
  const z = of(f, "clip").at(-1); near(heard(z, f.all), 0); near(heard(z, f.all - .6), 1); near(z.at + z.len, f.all);
});
test("a win on one of those nights counts, even without a cut of its own; the last of several", async () => {
  const cuts = [game("a"), game("b", { day: 4 })], w1 = game("w1", { won: true }), w2 = game("w2", { won: true, day: .05 }), between = game("no", { won: true, day: 2 }); state.sessions = [w1, w2, between, ...cuts].map((x) => x.s);
  const f = await make(cuts); assert.equal(f.list.at(-1).src, "w2");
  // The video of that one is gone, or it has no sound of its own: the one before it.
  // Or the scoreboard was open over the celebration, so the game tells of none.
  for (const o of [{ chunks: [{ file: "w2", path: "w2", exists: false, start_ms: 0, end_ms: 360e3, tracks: [] }] }, { sound: false }, { quiet: true }, { chunks: [{ file: "w2", path: "w2", exists: true, start_ms: 0, end_ms: 280e3, tracks: [["game", "w2.game"]] }] }]) {
    game("w2", { won: true, day: .05, ...o }); assert.equal((await make(cuts)).list.at(-1).src, "w1");
  }
  game("w1", { won: true, sound: false }); assert.equal((await make(cuts)).doors, null, "none left: no ending");
});
test("after an update a night waits for its ending until its games were looked at again; a new game, or one without video, doesn't", async () => {
  const soon = async (stage, o = {}) => { const x = game("a", { won: !!stage?.winners }); Object.assign(views.a.session, { stage, ...o }); state.sessions = [x.s]; return (await Film.ending(BestMoments.nights([x.s]))).soon; };
  assert.equal(await soon({ version: 1 }), true); assert.equal(await soon({ version: 2 }), false); assert.equal(await soon(null), false); assert.equal(await soon({ version: 1 }, { footage_deleted: true }), false);
  assert.equal(await soon({ version: 1, winners: WON }), false, "it has one");
});

// ---- no win: QUALIFIED ----
const Q = (at, o = {}) => ({ from_ms: at, red_ms: at + 4100, to_ms: at + 4800, ...o }), ends = (f) => { const z = f.list.at(-2); return z.look === "passed" ? [z.src, z.from] : null; };
test("no win: straight after the last elim QUALIFIED slams in, then the doors close over it; the logo stays, then black", async () => {
  const f = await film([game("a"), game("b", { passed: [Q(270e3)] }), game("c")]), [z, q, d] = f.list.slice(-3); assert.equal(f.doors, null, "no doors are drawn"); assert.equal(f.black, true);
  assert.deepEqual([z.src, z.from, z.to], ["c", 158.3, 160.1], "the last elim as it was"); assert.deepEqual([q.src, q.look, q.into, q.from, q.stay, q.to], ["b", "passed", "cut", 270, undefined, 271.2]); assert.deepEqual([d.src, d.look, d.into, d.from, d.stay, d.to], ["b", "passed", "cut", 274, 274.8, 275.55]);
  // Of its sound only the slam: the announcer speaks from 0.6 s after it on.
  const at = f.all - 2.75, [hit, ...more] = of(f, "passed"); assert.equal(more.length, 0); near(hit.at, at); near(hit.from, 270); near(hit.len, .5); near(heard(hit, at + .02), 1); near(heard(hit, at + .35), 1); near(heard(hit, at + .48), 0); near(20 * Math.log10(hit.gain), 3, .01);
  // Under it the last elim's own sound runs on, and out.
  const c = of(f, "clip").at(-1); near(heard(c, at), 1); near(heard(c, at + .15), RULES.under); near(heard(c, f.all), 0); near(c.at + c.len, f.all); near(heard(c, f.all - .6), RULES.under);
  const p = await Film.plan(f); assert.deepEqual(p.scenes.map((s) => s.stay), [undefined, undefined, undefined, undefined, undefined, 274.8]); assert.ok(p.scenes.slice(0, 5).every((s) => !("stay" in s)));
});
test("the last round you passed on those nights; one the scoreboard was over only when there's no other", async () => {
  const cuts = [game("a", { passed: [Q(100e3), Q(200e3)] }), game("b", { day: .05, passed: [Q(150e3)] })], at = async (...l) => ends(await film(l)), covered = { board: true };
  assert.deepEqual(await at(...cuts), ["b", 150]); game("b", { day: .05, passed: [Q(150e3, covered)] }); assert.deepEqual(await at(...cuts), ["a", 200]);
  game("a", { passed: [Q(200e3, covered)] }); assert.deepEqual(await at(...cuts), ["b", 150], "better than none"); game("b", { day: .05, passed: [Q(150e3)], sound: false }); assert.deepEqual(await at(...cuts), ["a", 200], "without the game's sound: not that one");
  // Its video breaks off in it, or while the logo stays.
  for (const [end, next] of [[150300, 9e5], [154500, 9e5], [154900, 154900]]) { const c = (n, a, z) => ({ file: n, path: n, exists: true, start_ms: a, end_ms: z, tracks: [["game", n + ".game"]] }); game("b", { day: .05, passed: [Q(150e3)], chunks: [c("b", 0, end), c("b2", next, 1e6)] }); assert.equal(await Film.ending(BestMoments.nights(cuts.map((x) => x.s))).then((e) => e.passed.show[0].src), "a"); }
  const old = game("old", { day: -3, passed: [Q(100e3)] }); game("a"); game("b", { day: .05 }); state.sessions = [old, ...cuts].map((x) => x.s); assert.equal((await Film.ending(BestMoments.nights(cuts.map((x) => x.s)))).passed, null, "never another night's");
});
test("over two files it is still one", async () => {
  const c = (n, a, z) => ({ file: n, path: n, exists: true, start_ms: a, end_ms: z, tracks: [["game", n + ".game"]] }), f = await film([game("a"), game("b", { chunks: [c("b1", 0, 274300), c("b2", 274330, 360e3)], passed: [Q(270e3)] })]);
  assert.deepEqual(f.list.slice(-3).map((s) => [s.src, s.from, s.to, s.stay]), [["b1", 270, 271.2, undefined], ["b1", 274, 274.3, undefined], ["b2", 0, 1.22, .47]]);
});
test("the file of the last elim ends soon: its sound runs out by then", async () => {
  const f = await film([game("a", { passed: [Q(270e3)] }), game("b", { chunks: [{ file: "b", path: "b", exists: true, start_ms: 0, end_ms: 161200, tracks: [["game", "b.game"]] }] })]), c = of(f, "clip").at(-1); near(c.at + c.len, f.all - 2.75 + 1); near(heard(c, c.at + c.len), 0);
});
test("what the app looks at for the scoreboard is what is shown", () => {
  const app = readFileSync(new URL("../app/src/stage.rs", import.meta.url), "utf8"), js = readFileSync(new URL("../ui/film.js", import.meta.url), "utf8"), [, slam, before] = /const SLAM = (\d+), BEFORE = (\d+)/.exec(js);
  assert.equal(/const SLAM_MS: i64 = ([\d_]+)/.exec(app)[1].replace("_", ""), slam); assert.equal(/const BEFORE_RED_MS: i64 = (\d+)/.exec(app)[1], before);
});
test("a win ends as it did, whatever rounds you passed", async () => {
  const go = async (passed) => { const f = await film([game("a", { won: true, passed }), game("b", { passed })]); return JSON.stringify([f.list, f.sounds, f.all, f.doors, await Film.plan(f)], (k, v) => (k === "x" ? undefined : v)); };
  assert.equal(await go([Q(100e3)]), await go());
  const f = await film([game("a", { won: true, quiet: true, passed: [Q(100e3)] })]); assert.deepEqual(ends(f), ["a", 100], "won, but the celebration isn't there");
});
test("a last cut that can't go on that long stays as it is, and he still doesn't speak before its elim", async () => {
  for (const o of [{ clear: 162200 }, { chunks: [{ file: "b", path: "b", exists: true, start_ms: 0, end_ms: 162e3, tracks: [["game", "b.game"]] }] }]) {
    const f = await film([game("a", { won: true }), game("b", o)]), c = of(f, "clip").at(-1); assert.deepEqual(f.list.slice(1, 3).map((s) => [s.src, s.to]), [["a", 160.1], ["b", 160.1]]); near(heard(c, f.doors - .7), 1);
  }
});
test("the red of the doors is taken from the 16:9 middle, as in a clip: a wide picture can have black beside it", () => {
  const js = readFileSync(new URL("../ui/banner.js", import.meta.url), "utf8"), [, mid, x] = /const mid = (.+?); x\.drawImage\(w, (.+?), w\.videoHeight \/ 2/.exec(js), at = (videoWidth, videoHeight) => { const w = { videoWidth, videoHeight }; return new Function("w", `const mid = ${mid}; return ${x}`)(w); };
  assert.match(rust, /let mid = \(h \* 16 \/ 9\)\.min\(w\);\s+\(w - mid\) \/ 2 \+ mid \/ 40/); near(at(1920, 1080), 48); near(at(3440, 1440), 440 + 64); near(at(1440, 1080), 36);
});
test("two sounds at once on both sides of a cut, each over .35 s", async () => {
  const f = await film([game("a"), game("b"), game("c")]), [a, b] = of(f, "clip"), at = 6.5 + 1.8;
  near(heard(a, at), 1); near(heard(a, at + .35), 0); near(heard(b, at - .35), 0); near(heard(b, at), 1);
  near(a.at + a.len, at + .35); near(b.at, at - .35); near(b.from - b.at, 158.3 - at, .001);
  const [t] = of(f, "team"); near(heard(t, 6.4), 1); near(t.at + t.len, 7.4); near(heard(t, 7.3), 0);
});
test("each is made about as loud as the others, a quiet one not blown up, and only the game is heard", async () => {
  const by = { "t.game": -30, "a.game": -13, "b.game": -60, "c.game": null }; level = ([p]) => by[p]; const f = await film([game("a"), game("b"), game("c")]); level = () => -23;
  assert.deepEqual(f.sounds.map((s) => [s.src, +(20 * Math.log10(s.gain)).toFixed(1)]), [["t.game", 7], ["a.game", -10], ["b.game", 12], ["c.game", 8]]);
  assert.ok(asked.every(([p, from, to]) => p.endsWith(".game") && Number.isInteger(from) && to > from));
  const mute = await film([game("a", { sound: false }), game("b")]); assert.deepEqual(mute.sounds.map((s) => s.src), ["t.game", "b.game"], "without the game's own sound: silent");
});
test("a busy PC: it starts before every level is known, and takes it over when it is", async () => {
  const was = globalThis.invoke; let tell; globalThis.invoke = async (c, a) => (c === "show_rules" ? RULES : a.parts[0][0] === "t.game" ? [-30] : new Promise((r) => (tell = r)));
  const f = await film([game("a"), game("b")]), db = () => f.sounds.map((s) => Math.round(20 * Math.log10(s.gain))); assert.deepEqual(db(), [7, 8, 8]);
  tell([-26]); await new Promise((r) => setImmediate(r)); assert.deepEqual(db(), [7, 3, 8]); globalThis.invoke = was;
});
test("when the app can't put it together, Watch asks again the next time", async () => {
  const was = globalThis.invoke, show = { intro: [], cuts: [cut(game("a"))], nights: [] }; globalThis.invoke = async () => { throw new Error("no"); };
  await assert.rejects(Film.of(show)); globalThis.invoke = was; assert.equal((await Film.of(show)).list.length, 1); assert.equal(Film.of(show), show.film);
});
// ---- saved as a file (app/src/film.rs) ----
test("the app gets what Watch plays: the same scenes, sounds and levels, as files of the recording", async () => {
  globalThis.fileSrc = (p) => "media:" + p; level = ([p]) => (p === "a.game" ? -13 : -23); const f = await film([game("a"), game("b", { won: true }), game("c")], [{ src: "media:t", path: "t", game: "t.game", from: 60, to: 66.5, look: "team", into: "flash" }]), p = await Film.plan(f); level = () => -23; globalThis.fileSrc = (p) => p;
  assert.deepEqual(p.scenes, f.list.map((s) => ({ path: s.src.replace("media:", ""), from: s.from, to: s.to, into: s.into })));
  assert.deepEqual(p.scenes.map((s) => s.into), ["flash", "flash", "cut", "cut", "doors"]); near(p.scenes.slice(0, 4).reduce((n, s) => n + s.to - s.from, 0), f.doors);
  assert.deepEqual(p.sounds, f.sounds.map((s) => ({ parts: [{ path: s.src, from: s.from, to: s.from + s.len }], at: s.at, gain: s.gain, curve: s.curve })));
  assert.deepEqual(Object.keys(p.press).sort(), ["after", "attack", "knee", "ratio", "release", "threshold"]);
  // As it goes over to the app: nothing in it is lost on the way.
  assert.deepEqual(JSON.parse(JSON.stringify(p)), p);
});
test("a sound that runs on into the next recorded file is one, so nothing is missing between the two", async () => {
  const chunks = [["b1", 0, 303e3], ["b2", 303030, 360e3]].map(([n, a, z]) => ({ file: n, path: n, exists: true, start_ms: a, end_ms: z, tracks: [["game", n + ".game"]] }));
  const p = await Film.plan(await film([game("a"), game("b", { won: true, chunks }), game("c")])), he = p.sounds.at(-1);
  assert.deepEqual(he.parts.map((x) => [x.path, +x.from.toFixed(3), +x.to.toFixed(3)]), [["b1.game", 296.85, 303], ["b2.game", 0, 5.97]]); assert.deepEqual(p.scenes.slice(-2).map((s) => [s.path, s.into]), [["b1", "doors"], ["b2", "cut"]]);
});
test("saving waits until every level is known, also on a busy PC", async () => {
  const was = globalThis.invoke; let tell; globalThis.invoke = async (c, a) => (c === "show_rules" ? RULES : a.parts[0][0] === "t.game" ? [-30] : new Promise((r) => (tell = r)));
  const f = await film([game("a")]); let p = null; const soon = Film.plan(f).then((x) => (p = x)); await new Promise((r) => setImmediate(r)); assert.equal(p, null);
  tell([-26]); await soon; globalThis.invoke = was; assert.deepEqual(p.sounds.map((s) => Math.round(20 * Math.log10(s.gain))), [7, 3]);
});

// One highlight with your team before it and your celebration after it, as a saved clip has it.
const INTRO = { from_ms: 60e3, tunnel_ms: 63e3, flash_ms: 66500 };
async function whole(end, { won = true, voices = false, sound = true } = {}) {
  const x = game("w", { won, sound }), v = views.w; v.session.stage.intros = [INTRO]; const show = BestMoments.show(v, 150e3, end);
  return { show, f: await Film.around(v, { from: 150e3, to: show.after ? show.out : end, before: show.before, after: show.after, voices }) };
}
test("a highlight with intro and outro: your team, the flash into the clip, the doors, and he is heard before they shut", async () => {
  const { f } = await whole(180e3); assert.deepEqual(f.list.map((s) => [s.look, s.into, s.from, s.to]), [["team", "flash", 60, 66.5], ["clip", "flash", 150, 180], ["won", "doors", 300, 309]]);
  near(f.play, 6.5); near(f.doors, 36.5); near(f.all, 45.5); assert.equal(f.list[0].turn, 63);
  const [he] = of(f, "won"), [c] = of(f, "clip"), [t] = of(f, "team"); near(he.at, 36.5 - 3.15); near(he.from, 300 - 3.15); near(he.at + he.len, f.all);
  near(heard(c, 6.5), 0); near(heard(c, 6.8), 1); near(heard(c, he.at), 1); near(heard(c, he.at + .6), RULES.under); near(heard(c, f.doors), 0);
  near(t.len, 6.5 + .9); near(heard(t, 6.5 + .9), 0); near(heard(t, 6.5 + .7), 1);
});
test("a highlight without a win has only the intro and ends as it is; without its own sound of the game it is heard as recorded", async () => {
  const { show, f } = await whole(180e3, { won: false }); assert.equal(show.after, null); assert.equal(f.doors, null); assert.equal(f.black, false); near(f.all, 36.5); near(heard(of(f, "clip")[0], f.all), 1);
  assert.deepEqual(of((await whole(180e3, { won: false, sound: false })).f, "clip").map((s) => s.src), ["w"]);
});
test("a highlight that goes on into the celebration has no doors, no cut in the sound, and nothing twice", async () => {
  const { show, f } = await whole(299e3); assert.equal(show.after[0], 299e3); assert.equal(f.doors, null); assert.equal(f.black, true);
  assert.deepEqual(f.list.slice(1).map((s) => [s.look, s.into, s.from, s.to]), [["clip", "flash", 150, 299], ["won", "cut", 299, 309]]);
  const [he] = of(f, "won"), [c] = of(f, "clip"), z = 6.5 + 149; near(he.at, z - .12); near(he.from, 299 - .12); near(heard(c, z - .12), 1); near(heard(c, z), 0); near(heard(he, z), 1);
});
test("comms are heard only in the highlight itself, never around it", async () => {
  const { f } = await whole(180e3, { voices: true }); assert.deepEqual(of(f, "clip").map((s) => s.src), ["w"]); assert.ok([...of(f, "team"), ...of(f, "won")].every((s) => s.src === "w.game"));
});
// Friends and music are in its one sound.
test("a highlight recorded as one sound with everything in it is silent until that is picked", async () => {
  const of1 = async (voices) => { const x = game("w", { won: false, sound: false }), v = views.w; v.session.stage.intros = [INTRO]; v.chunks.forEach((c) => (c.whole_sound = true)); const show = BestMoments.show(v, 150e3, 180e3); return (await Film.around(v, { from: 150e3, to: 180e3, before: show.before, after: null, voices })).sounds.map((s) => s.src); };
  assert.deepEqual(await of1(false), []); assert.deepEqual(await of1(true), ["w"]);
});
