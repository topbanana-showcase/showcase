// The montage on top of the Highlights page, and its cards that play (ui/banner.js):
// node --test devtest/banner.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
Object.assign(globalThis, { document: { addEventListener() {} }, $: () => null, $$: () => [], fileSrc: (p) => p, gone: (e) => ["removed", "duplicate", "misread"].includes(e.status) });
const need = createRequire(import.meta.url), { BestMoments } = need("../ui/moments.js"); globalThis.BestMoments = BestMoments;
const { Banner } = need("../ui/banner.js"), read = (f) => readFileSync(new URL("../ui/" + f, import.meta.url), "utf8").replace(/\r\n/g, "\n");

const file = (n, start, end, exists = true) => ({ file: n, path: n, exists, start_ms: start, end_ms: end });
const chunks = [file("a", 0, 120e3), file("b", 120030, 240e3), file("c", 240030, 360e3)];
const m = { round: 0, start_ms: 150e3, at_ms: 160e3, end_ms: 190e3 }, intro = { from_ms: 60e3, tunnel_ms: 63e3, flash_ms: 66500 };
const view = (o = {}, l = chunks) => ({ chunks: l, session: { matches: [{ events: [] }], ...o } });
const told = (l) => l.map((s) => [s.src, s.look, s.into, s.from, s.to]);

test("your team, the tunnel and the logo's flash", () => {
  const [team, ...more] = Banner.team(m, view({ stage: { intros: [intro] } }));
  assert.deepEqual([more.length, ...told([team])], [0, ["a", "team", "flash", 60, 66.5]]); assert.equal(team.turn, 63);
});
test("a clip's best seconds are only the clip, whatever else the game has", () => {
  for (const stage of [undefined, { intros: [intro] }, { intros: [intro], winners: [300e3, 307500] }]) assert.deepEqual(told(Banner.seconds(m, view({ stage }))).map((s) => s.slice(0, 3)), [["b", "clip", "flash"]]);
});
test("nothing is made up: no intro found, or no video of it", () => {
  for (const stage of [undefined, { version: 1 }, { intros: [] }]) assert.deepEqual(Banner.team(m, view({ stage })), []);
  assert.deepEqual(Banner.seconds(m, view({}, [])), []);
  assert.deepEqual(Banner.team(m, view({ stage: { intros: [intro] } }, [file("a", 0, 120e3, false), chunks[1]])), []);
});
test("the intro of its own round, else one of the same game", () => {
  const second = { from_ms: 200e3, tunnel_ms: 203e3, flash_ms: 206e3 }, look = (at, intros) => Banner.team({ ...m, at_ms: at, start_ms: at - 5e3, end_ms: at + 20e3 }, view({ stage: { intros } }))[0].from;
  assert.equal(look(160e3, [intro, second]), 60); assert.equal(Math.round(look(230e3, [intro, second])), 80); assert.equal(Math.round(look(160e3, [second])), 80);
});
test("one that runs over two files goes on in the next one, and a hole in the recording is no scene", () => {
  assert.deepEqual(told(Banner.team(m, view({ stage: { intros: [{ from_ms: 117e3, tunnel_ms: 120100, flash_ms: 123500 }] } }))).slice(0, 2).map((s) => s.slice(0, 3)), [["a", "team", "flash"], ["b", "team", "cut"]]);
  const hole = [file("a", 0, 120e3), file("b", 125e3, 240e3)];
  assert.equal(BestMoments.pieces(hole, 117e3, 126e3), null); assert.equal(BestMoments.pieces(hole, 100e3, 119e3).length, 1); assert.equal(BestMoments.pieces([], 0, 1), null);
});
test("eight seconds and a bit, around as much of what happened as fits, and never outside the clip", () => {
  const ev = (...t) => ({ events: t.map((t_ms) => ({ kind: "elim", status: "confirmed", t_ms })) });
  assert.deepEqual(Banner.best(m, ev(160e3)), [157500, 165500]);
  assert.deepEqual(Banner.best(m, ev(160e3, 166e3, 168e3)), [157500, 169500]);
  assert.deepEqual(Banner.best(m, ev(160e3, 178e3, 181e3)), [175500, 183500], "most of it came later");
  assert.deepEqual(Banner.best(m, { events: [], objectives: [{ kind: "cashout_stolen", who: "you", t_ms: 166500 }, { kind: "cashout_stolen", who: "enemy", t_ms: 167e3 }] }), [157500, 168e3], "your steal too");
  assert.deepEqual(Banner.best({ ...m, end_ms: 163e3 }, ev(160e3)), [155e3, 163e3]);
  assert.deepEqual(Banner.best({ start_ms: 159e3, at_ms: 160e3, end_ms: 163e3 }), [159e3, 163e3], "a clip shorter than that");
  assert.deepEqual(Banner.best(m, { events: [{ kind: "elim", status: "removed", t_ms: 178e3 }, { kind: "death", status: "confirmed", t_ms: 179e3 }] }), [157500, 165500]);
});

// ---- the montage: the elims of the last night ----
// Evenings by how long ago they were: 1 is last night, whatever time it is now.
const evening = (ago) => { const d = new Date(Date.now() - 6 * 36e5); d.setDate(d.getDate() - ago); d.setHours(22, 0, 0, 0); return d.getTime(); };
// An elim at that time, as the app tells it.
const act = (at, o = {}) => ({ first_ms: at, at_ms: at, open_ms: at - 5e3, clear_ms: at + 9e3, elims: 1, deeds: o.elims ?? 1, ...o });
const views = {}, moment = (id, score, action, o = {}) => ({ round: 0, start_ms: 150e3, at_ms: 158e3, end_ms: 180e3, watch: true, score, title: id, action, ...o });
// A game of one highlight, in one file with the game's own sound.
const game = (id, action = [act(160e3)], { score = 50, ago = 1, n = 0, sound = true, moments } = {}) => {
  const s = { id, started_ms: evening(ago) - n * 6e5, moments: moments || [moment(id, score, action)] };
  views[id] = { moments: s.moments, session: { matches: [{ events: [] }], stage: { intros: [intro] } }, chunks: [{ ...file(id, 0, 360e3), tracks: sound ? [["mix", id + ".mix.m4a"], ["game", id + ".game.m4a"]] : null }] };
  return s;
};
const montage = async (...sessions) => { globalThis.state = { sessions }; BestMoments.view = async (s) => views[s.id]; return Banner.montage(); };
const names = (m) => m.cuts.map((c) => c.src), some = (n, o = {}) => [...Array(n)].map((_, i) => game("s" + i, undefined, { score: 40 - i, n: i, ...o }));

// Without a win every cut is this long before its elim and after it; the first and the last are longer.
const [B, A] = [1, .75], round = (n) => Math.round(n * 1000) / 1000, lens = (m) => m.cuts.map((c) => [round(c.a.first_ms / 1000 - c.from), round(c.to - c.elim)]);
// So many elims in a row, this far apart.
const row = (n, apart, from = 160e3) => [...Array(n)].map((_, i) => act(from + i * apart));

test("every cut is as long before its elim and after it; the first out of the flash and the last have a little more", async () => {
  const m = await montage(...some(5)); assert.deepEqual(lens(m), [[B + .3, A], [B, A], [B, A], [B, A], [1.1, .9]]);
  const [c] = m.cuts; assert.deepEqual([c.from, c.to, c.elim, c.into, c.look, c.file, c.game], [158.7, 160.75, 160, "cut", "clip", c.src, c.src + ".game.m4a"]);
  const two = await montage(...some(4), game("two", [act(161200, { first_ms: 160e3, elims: 2 })])), z = two.cuts.at(-1); assert.deepEqual([z.src, z.from, z.to], ["two", 158.9, 162.1], "those that belong together stay whole");
});
test("how long they are is in one place", () => {
  const js = read("banner.js"); assert.equal(js.match(/const pace = /g).length, 1); assert.equal(js.match(/\b(1000, 750|1100, 900)\b/g).length, 2);
});
test("never past where the app says something else happens, nor past the end of a file", async () => {
  const m = await montage(...some(4), game("x", [act(160e3, { open_ms: 159300, clear_ms: 160500 })], { score: 1 })), x = m.cuts.find((c) => c.src === "x"); assert.deepEqual([x.from, x.to], [159.3, 160.5]);
  const split = (at) => { const g = game("split", [act(at)]); views.split.chunks = [file("p", 0, 160e3), file("q", 160010, 360e3)].map((c) => ({ ...c, tracks: views.split.chunks[0].tracks })); return g; };
  const ends = (await montage(...some(4), split(159580))).cuts.find((c) => c.src === "p"); assert.equal(ends.to, 160, "the file ends .42 s after it");
  for (const at of [159800, 160300]) assert.ok(!names(await montage(...some(4), split(at))).some((n) => "pq".includes(n)), "too little of it is there");
});
test("a clip without the file with only the game's sound stays out: it would play silent", async () => {
  const m = await montage(...some(5), game("mute", [act(160e3)], { score: 99, sound: false }));
  assert.ok(!names(m).includes("mute")); assert.equal(m.cuts.length, 5); assert.ok(m.cuts.every((c) => c.game));
});
test("the most elims close together are the best, however many points; then the quicker ones; then points", async () => {
  // Best last, the second best first, the rest upwards.
  const m = await montage(game("points", [act(160e3)], { score: 99 }), game("one", [act(160e3)], { score: 40 }), game("three", row(3, 8e3), { score: 10 }), game("slow", row(2, 7e3), { score: 50 }), game("quick", row(2, 3e3), { score: 20 }));
  assert.deepEqual([...new Set(names(m))], ["quick", "one", "points", "slow", "three"]);
});
// A save or a steal alone, and one right after an elim.
test("one that is no highlight by itself is on no list, and the montage still takes what is in it", async () => {
  const l = some(5), as = (l) => l.map((s, i) => { if (i !== 1) return s; const { moments, ...o } = s, v = views[s.id]; views[s.id] = { ...v, moments: [], rest: v.moments }; return { ...o, moments: [], rest: moments }; });
  const before = await montage(...l), after = await montage(...as(l)); assert.deepEqual(lens(after), lens(before)); assert.deepEqual(names(after), names(before)); assert.ok(names(after).includes("s1"));
  assert.ok(!BestMoments.find(globalThis.state.sessions).some((x) => x.s.id === "s1")); assert.ok(!BestMoments.latest(globalThis.state.sessions).some((x) => x.s.id === "s1"));
});
const alone = (at, o) => act(at, { elims: 0, deeds: 1, ...o }), after = (at, o) => act(at + 2e3, { first_ms: at, elims: 1, deeds: 2, ...o });
test("with as many elims the one with a save or a steal in it is better, but no save is worth an elim", async () => {
  const m = await montage(game("two", row(2, 2e3), { score: 99 }), game("save", [act(160e3), after(164e3)]), game("saves", [act(160e3), alone(163e3), alone(166e3)]), game("one", undefined, { score: 99 }));
  assert.deepEqual([...new Set(names(m))], ["two", "one", "saves", "save"]);
});
test("a play is shown with all it led to, in order", async () => {
  const double = act(161e3, { first_ms: 160e3, elims: 2 }), play = game("play", [act(155e3), double, alone(169e3)]), m = await montage(...some(4), play);
  assert.deepEqual(m.cuts.filter((c) => c.src === "play").map((c) => c.elim), [155, 161, 169]); assert.equal(m.cuts.at(-1).elim, 169);
  const other = await montage(...some(4), play, game("two", [act(161200, { first_ms: 160e3, elims: 2 })])); assert.equal(other.cuts.at(-1).src, "two"); assert.deepEqual(other.cuts.filter((c) => c.src === "play").map((c) => c.elim), [155, 161, 169]);
});
test("only elims within 8 seconds of each other belong together: three far apart are as good as one", async () => {
  const m = await montage(game("far", row(3, 8001), { score: 99 }), game("near", row(2, 8e3), { score: 1 }), game("a", undefined, { score: 98 })); assert.equal(m.cuts.at(-1).src, "near");
  // Its best run counts, not all of it: also when that isn't the last.
  for (const l of [[152e3, 165e3, 168e3], [152e3, 155e3, 170e3]]) assert.equal((await montage(game("part", l.map((t) => act(t))), game("two", row(2, 4e3), { score: 99 }))).cuts.at(-1).src, "part");
});
test("the last one is two elims or more in one cut, when there is one with room for the doors of a win", async () => {
  const double = (o) => act(161e3, { first_ms: 160e3, elims: 2, ...o }), ends = async (...l) => (await montage(...l)).cuts.at(-1);
  const three = game("three", row(3, 5e3)), z = await ends(three, game("d", [act(152e3), double()])); assert.deepEqual([z.src, z.a.elims], ["d", 2]); assert.equal((await ends(three, game("d", [double(), act(172e3)]))).src, "three", "not when more of its highlight comes after it");
  assert.equal((await ends(three, game("d", [double()]), game("e", [double({ first_ms: 160500 })]))).src, "e", "the quicker one");
  assert.equal((await ends(three, game("d", [double({ clear_ms: 163800 })]))).src, "three", "no room for them"); assert.equal((await ends(three, game("d", [double({ clear_ms: 163900 })]))).src, "d");
  assert.equal((await ends(three, game("d", [double()]), game("t", [act(162e3, { first_ms: 160e3, elims: 3 })]))).src, "t", "three are more");
});
test("without such a one it ends on the best highlight that has room for the doors, and none cuts the end short", async () => {
  const full = (at) => act(at, { clear_ms: at + 2e3 }), m = await montage(game("best", [act(160e3), full(165e3)]), game("no", [full(160e3), full(166e3)]), game("a"), game("b"));
  assert.deepEqual([names(m).at(-1), m.cuts.filter((c) => c.src === "best").map((c) => c.elim).join()], ["a", "160,165"], "in order");
  assert.equal((await montage(game("no", [full(160e3), full(166e3)]), game("a", [full(160e3)]), game("b", undefined, { score: 1 }), game("c", [full(160e3)], { score: 9 }))).cuts.at(-1).src, "b");
  const none = await montage(game("no", [full(160e3), full(166e3)]), game("a", [full(160e3)]), game("b", [full(160e3)])); assert.equal(none.cuts.at(-1).src, "no", "none has room: the best");
});
test("never four cuts of one round in a row when another highlight can go between", async () => {
  // One round: two highlights of two and one of two; another round between them.
  const one = game("one", undefined, { moments: [0, 1, 2].map((i) => moment("m" + i, 50, row(2, 2e3 + i, 100e3 + i * 30e3), { at_ms: 100e3 + i * 30e3 })) });
  const runs = (m) => m.cuts.reduce((l, c) => { const k = c.x.s.id + c.x.m.round; if (l.at(-1)?.k === k) l.at(-1).n++; else l.push({ k, n: 1 }); return l; }, []).map((r) => r.n);
  const m = await montage(one, game("a", row(2, 5e3)), game("b", row(2, 6e3))); assert.deepEqual(runs(m), [2, 2, 2, 2, 2]); assert.deepEqual([m.cuts[0].x.m.title, m.cuts.at(-1).x.m.title], ["m1", "m0"], "the first and the last stay");
  assert.deepEqual(runs(await montage(one)), [6], "nothing else is there");
  const long = await montage(game("four", row(4, 5e3)), game("a"), game("b")); assert.deepEqual(names(long), ["a", "b", ...Array(4).fill("four")], "one highlight isn't taken apart");
});
test("no thumbs down, none without elims and none without its video", async () => {
  const down = game("down", undefined, { moments: [moment("down", 99, [act(160e3)], { vote: -1 })] }), none = game("none", null, { score: 98 }), lost = game("lost", undefined, { score: 97 }); views.lost.chunks[0].exists = false;
  assert.deepEqual(names(await montage(...some(4), down, none, lost)).sort(), ["s0", "s1", "s2", "s3"]);
});
test("the last night only, however old it is; and never more nights than it needs", async () => {
  const last = some(4, { ago: 3 }), before = [game("b0", row(3, 2e3), { score: 99, ago: 4 }), game("b1", undefined, { score: 98, ago: 5 })];
  let m = await montage(...last, ...before); assert.equal(m.nights.length, 1); assert.deepEqual(names(m).sort(), ["s0", "s1", "s2", "s3"]);
  m = await montage(...last.slice(0, 3), ...before); assert.equal(m.nights.length, 2, "three are too few: the night before too"); assert.deepEqual([...new Set(names(m))].sort(), ["b0", "s0", "s1", "s2"], "with all of the last one");
  m = await montage(...last.slice(0, 3), ...[1, 2, 3].map((i) => game("o" + i, undefined, { score: 90 + i, ago: 4 }))); assert.deepEqual(names(m).sort(), ["o3", "s0", "s1", "s2"], "only what is missing comes from before");
  assert.equal(await montage(...last.slice(0, 2), before[1]), null, "too few of all");
  assert.equal((await montage(game("four", row(4, 9e3)))).cuts.length, 4, "one highlight can be enough");
});
test("a full last night leaves nothing for the one before, however good that was", async () => {
  const m = await montage(...some(20), game("old", row(3, 2e3), { score: 99, ago: 2 })); assert.ok(!names(m).includes("old"));
});
test("about 22 seconds: one that doesn't fit is left out, a shorter one after it can still go in", async () => {
  const m = await montage(...some(20)); assert.equal(m.cuts.length, 12); assert.ok(!names(m).includes("s12"));
  const g = [game("best", row(5, 2e3)), game("next", row(4, 2e3)), game("three", row(3, 2e3)), game("two", row(2, 2e3))]; // 5 + 4 + 3 are 12 cuts
  assert.deepEqual([...new Set(names(await montage(...g)))].sort(), ["best", "next", "three"]);
  const h = await montage(g[0], g[1], game("four", row(4, 2100)), g[3]); assert.deepEqual([...new Set(names(h))].sort(), ["best", "next", "two"]);
});
test("the best one is always in it, however long it is", async () => {
  const m = await montage(game("long", row(14, 2e3)), ...some(4)); assert.deepEqual([...new Set(names(m))], ["long"]); assert.equal(m.cuts.length, 14);
});
// So many highlights of one elim in one game.
const several = (id, n, o) => game(id, null, { ...o, moments: [...Array(n)].map((_, i) => moment(id + i, 60 - i, [act(100e3 + i * 45e3)], { at_ms: 98e3 + i * 45e3, start_ms: 95e3 + i * 45e3, end_ms: 115e3 + i * 45e3 })) });
// Each time it looked again, with one more of a round allowed in a row, it turned the rest around.
test("it goes up to the last one however often it looks for an order: also with four, five or six cuts of one round", async () => {
  const titles = (m) => m.cuts.map((c) => c.x.m.title).join(" ");
  for (const [n, order] of [[4, "k1 k3 k2 k0"], [5, "k1 k4 k3 k2 k0"], [6, "k1 k5 k4 k3 k2 k0"]]) assert.equal(titles(await montage(several("k", n))), order);
});
test("a fourth cut of one round in a row only when neither way round does without: here the better one goes first", async () => {
  const two = (at, long) => [act(at, { first_ms: at - long, elims: 2 })], at = (id, round, t, score, action) => moment(id, score, action, { round, start_ms: t - 5e3, at_ms: t, end_ms: t + 35e3 });
  const m = await montage(game("g", null, { moments: [at("end", 1, 60e3, 90, two(61e3, 500)), at("other", 0, 110e3, 80, two(111e3, 900)), at("three", 1, 160e3, 70, row(3, 9e3, 161e3)), at("one", 1, 210e3, 60, row(1, 0, 211e3))] }));
  assert.equal(m.cuts.map((c) => c.x.m.title).join(" "), "three three three other one end");
});
test("the file beside a cut is deleted: it's as short as the others, not missing", async () => {
  const l = some(4); views.s1.chunks[0].start_ms = 159400; const m = await montage(...l); assert.deepEqual(m.cuts.map((c) => c?.src), ["s1", "s3", "s2", "s0"]); assert.deepEqual([m.cuts[0].from, m.cuts[0].to], [0, 1.35]);
});
// The lists it gave before a cut whose file ends stayed in (from b3688bb),
// but for the last: there the one-elim highlights of one round went from best to worst.
const BEFORE = [
  "a1 158.7-160.75, a4 159-160.75, a2 159-160.75, a3 159-160.75, a3 161.9-163.9 | 1",
  "b1 158.7-160.75, b1 165-166.75, a1 159-160.75, a1 161-162.75, a1 162.9-164.9 | 2",
  "a1 158.7-160.75, b1 159-160.75, a2 159-160.75, c2 158.9-162.1 | 3",
  "a 98.7-100.75, a 324-325.75, a 279-280.75, a 234-235.75, a 189-190.75, a 144-145.75, a7 159-160.75, a7 161.5-163.25, a7 164-165.75, a7 166.5-168.25, a7 168.9-170.9 | 1",
];
test("it's the very same montage as before", async () => {
  const said = (m) => m.cuts.map((c) => `${c.src} ${round(c.from)}-${round(c.to)}`).join(", ") + " | " + m.nights.length, n = (i, ago, action) => game(i, action, { score: 50 - i.charCodeAt(1), ago, n: i.charCodeAt(1) - 48 });
  const nights = [
    () => [n("a1", 1), n("a2", 1), n("a3", 1, row(2, 3e3)), n("a4", 1)],
    () => [n("a1", 1, row(3, 2e3)), n("b1", 3, row(2, 6e3)), n("b2", 3), n("c1", 9, row(4, 1500))],
    () => [n("a1", 1), n("a2", 1), n("b1", 2), n("c1", 12), n("c2", 12, [act(161200, { first_ms: 160e3, elims: 2 })])],
    () => [several("a", 6), n("a7", 1, row(5, 2500)), n("b1", 2, row(5, 1e3))],
  ];
  const l = []; for (const s of nights) l.push(said(await montage(...s()))); assert.deepEqual(l, BEFORE);
});
test("two highlights that share an elim show it once", async () => {
  const twice = game("twice", undefined, { moments: [moment("x", 90, [act(160e3)]), moment("y", 80, [act(160e3)], { at_ms: 159e3 })] });
  assert.deepEqual((await montage(...some(4), twice)).cuts.filter((c) => c.src === "twice").map((c) => c.x.m.title), ["x"]);
});

// ---- on the page ----
test("it lets go of its videos with the page, and stops while you play", () => {
  assert.match(read("app.js"), /Home\.stop\(\); Banner\.stop\(\);/); assert.match(read("app.js"), /listen\("status", \(e\) => \{ state\.status = e\.payload; Seen\.playing\([^;]+\); Banner\.look\(\);/, "also with the window away");
  assert.match(/^function drawReport\([\s\S]*?^\}/m.exec(read("app.js"))[0], /if \(!same\) \{ Home\.stop\(\); Banner\.stop\(\); \}/, "a game's page, a highlight's too, has nothing playing behind it");
  assert.match(read("banner.js"), /!Home\.busy\(\) && !state\.status\?\.game_running/);
});
test("the app tells the page of every game that changed", () => {
  assert.match(read("app.js"), /const refresh = async \(id\) => \{\n    BestMoments\.forget\(id\); Banner\.changed\(id\);/);
});
// A tournament you won with your own steal, seconds before it paid. You're shot at .5 s after it.
const won = (id, { action = [act(160e3, { elims: 0, deeds: 1 })], own = "0 250,1605 205", sorts = ["steal", "late"], who = "you", decided = "won", tournament = true, result = "victory", score = 1, ...o } = {}) => {
  const s = game(id, action, { ...o, moments: [moment(id, score, action, { sorts })] }); s.result = result;
  Object.assign(views[id].session, { tournament, matches: [{ events: [], health: { from_ms: 0, own }, objectives: [{ kind: "cashout_stolen", who, decided, t_ms: 160900 }] }] }); return s;
};
// The best of the night fill it up; the steal alone never gets in by its points.
const full = () => [game("best", row(5, 2e3), { score: 90 }), game("next", row(4, 2e3), { score: 80, n: 1 }), game("two", row(3, 2500), { score: 70, n: 2 })];
test("your steal that won the tournament comes on top, right before the last highlight, as short as any cut", async () => {
  const without = await montage(...full()), m = await montage(...full(), won("steal")), i = names(m).indexOf("steal");
  assert.deepEqual(names(m).filter((n) => n !== "steal"), names(without), "nothing goes for it, and nothing moves"); assert.deepEqual(new Set(names(m).slice(i + 1)), new Set([names(without).at(-1)]));
  assert.equal(names(m).filter((n) => n === "steal").length, 1); assert.deepEqual([m.cuts[i].from, m.cuts[i].to], [159, 160.75]);
});
test("only a steal of yours that won a tournament, with a fight in the picture", async () => {
  const has = async (o) => names(await montage(...full(), won("steal", o))).includes("steal"); assert.ok(await has({}));
  for (const o of [{ who: "teammate" }, { decided: "through" }, { decided: "nothing" }, { tournament: false }, { result: "out" }, { sorts: ["steal"] }, { sound: false }]) assert.ok(!(await has(o)), JSON.stringify(o));
  for (const own of ["", "0 250", "0 250,1605 247", "0 250,1580 100", "0 250,1620 100", "0 250,1604 -,1606 205", "0 100,1595 180"]) assert.ok(!(await has({ own })), "nobody shoots at you in it: " + own);
  assert.ok(await has({ own: "", action: [act(160e3, { first_ms: 158800, deeds: 2 })] }), "an elim of yours in it is a fight too"); assert.ok(!(await has({ action: [act(160e3, { first_ms: 157e3, deeds: 2 })] })), "that one is long");
});
test("two steals never follow each other, one that is in already isn't shown twice, and there is only one", async () => {
  const other = () => game("other", [act(160e3), act(163e3), act(166e3, { elims: 0, deeds: 1 })], { score: 60, n: 3 }), three = [game("best", row(2, 1500), { score: 90 }), game("next", row(2, 2e3), { score: 80, n: 1 })];
  const m = names(await montage(...three, other(), won("steal"))); assert.ok(m.includes("steal") && m.includes("other")); assert.notEqual(m[m.indexOf("steal") - 1], "other");
  const all = [act(160e3), ...row(9, 1e3, 163e3), act(175e3, { elims: 0, deeds: 1 })], only = await montage(game("other", all, { n: 3 }), game("end", [act(161e3, { first_ms: 160e3, elims: 2 })], { n: 1 }), won("steal"));
  assert.deepEqual([...new Set(names(only))], ["other", "end"], "only a steal could go before it: it stays out");
  const alone = names(await montage(...some(4), won("steal"))); assert.deepEqual([alone.length, alone.indexOf("steal")], [5, 3], "it was in by itself: it goes there too");
  assert.equal(names(await montage(...full(), won("steal"), won("again", { n: 1 }))).filter((n) => ["steal", "again"].includes(n)).length, 1);
});
// ---- what a game plays under the mouse, on Games and on Home ----
const whole = async (s) => { globalThis.state = { sessions: [s] }; BestMoments.view = async (o) => views[o.id]; return (await Banner.whole(s)).map((c) => [round(c.from), round(c.to)]); };
test("a game plays all that is in its highlights, in the order you played it, each as long as in the montage", async () => {
  const s = game("w", null, { moments: [moment("best", 90, [act(200e3), act(204e3)]), moment("first", 20, [act(100e3)]), moment("last", 50, [act(300e3)])] });
  assert.deepEqual(await whole(s), [100, 200, 204, 300].map((t) => [t - B, t + A])); assert.ok((await Banner.whole(s)).every((c) => c.src === "w" && c.look === "clip"));
});
test("what two highlights share plays once, also from one that is no highlight by itself; a thumbs down and one without video stay out", async () => {
  const s = game("w", null, { moments: [moment("a", 90, [act(200e3)]), moment("b", 80, [act(200e3), act(220e3)]), moment("no", 70, [act(100e3)], { vote: -1 }), moment("gone", 60, [act(120e3)], { watch: false })] });
  views.w.rest = [moment("small", 5, [act(40e3)])]; assert.deepEqual(await whole(s), [40, 200, 220].map((t) => [t - B, t + A]));
});
test("a game with nothing for the montage plays the best seconds of its highlight, and one of which nothing is known nothing", async () => {
  const s = game("w", null, { moments: [moment("a", 90, [])] }); assert.deepEqual(await whole(s), [[155.5, 163.5]]);
  assert.deepEqual(await whole(game("w", null, { moments: [] })), []); assert.deepEqual(await whole(game("w", null, { moments: [moment("a", 90, [act(160e3)], { vote: -1 })] })), []);
});
// The owner, 30 December, of a game without a highlight: "nothing ever gets played. So we should pick a moment from the game and play it. Ideally something with some action."
test("a game without a highlight plays the stretch with the most of what you did in it, else the middle of a round", async () => {
  const ev = (kind, s, o) => ({ kind, t_ms: s * 1e3, status: "confirmed", ...o }), play = async (events, o = {}, moments = []) => { const s = game("w", null, { moments }); views.w.session.matches = [{ started_ms: 10e3, ended_ms: 350e3, events, objectives: [], ...o }]; const [c, ...more] = await whole(s); assert.ok(!more.length); return c; };
  assert.deepEqual(await play([ev("assist", 40), ev("elim", 100), ev("elim", 104), ev("elim", 200)]), [97.5, 107], "two elims in a row");
  assert.deepEqual(await play([ev("elim", 100), ev("death", 102), ev("elim", 200)]), [197.5, 207], "better without your own death");
  assert.deepEqual(await play([ev("assist", 40), ev("revive", 100)]), [97.5, 107], "a revive before an assist");
  assert.deepEqual(await play([ev("revive", 40)], { objectives: [{ kind: "cashout_stolen", who: "you", t_ms: 120e3 }, { kind: "cashout_stolen", who: "enemy", t_ms: 300e3 }] }), [117.5, 127], "a steal of yours, not theirs");
  assert.deepEqual(await play([ev("elim", 100, { status: "unverified" }), ev("elim", 200)]), [197.5, 207], "the one that is sure"); assert.deepEqual(await play([ev("elim", 100, { status: "unverified" })]), [97.5, 107]);
  assert.deepEqual(await play([ev("elim", 100, { status: "duplicate" }), ev("elim", 120, { status: "inferred" }), ev("assist", 140, { source: "scoreboard" })]), [177.5, 187], "none of these has a time that is sure: the middle");
  assert.deepEqual(await play([ev("elim", 349)]), [342, 350], "up to the end of the round, eight seconds all the same");
  assert.deepEqual(await play([ev("elim", 100), ev("assist", 40)], {}, [moment("no", 70, [act(100e3)], { vote: -1, start_ms: 90e3, end_ms: 110e3 })]), [37.5, 47], "not what got a thumbs down");
  views.w.chunks[0].exists = false; assert.deepEqual(await whole({ id: "w", moments: [] }), [], "without a video nothing");
});
test("the montage's own player has the game's sound only, and of a highlight it only finds it and whether its video is there", () => {
  const page = read("montage.js"); assert.doesNotMatch(page, /thumbs|b-clip|b-snd|b-add|b-show|Clipper/); assert.deepEqual([...new Set(page.match(/Picks\.\w+/g))].sort(), ["Picks.best", "Picks.filmButtons", "Picks.offHtml", "Picks.paint", "Picks.saveBtn", "Picks.savedMark", "Picks.there", "Picks.wire", "Picks.wireSize"]);
  assert.match(read("banner.js"), /v\.muted = true/); assert.doesNotMatch(read("banner.js"), /muted = false|"comms"|"mic"/);
});
// A page that only counts what plays: every scene it brings up, by its file.
function stage(sessions, get = async ({ id }) => views[id]) {
  const shown = [], node = (tag) => ({ tag, kids: [], style: { setProperty() {} }, classList: { toggle() {}, add() {}, remove() {} }, append(...k) { for (const c of k) c.up = this; this.kids.push(...k); }, prepend(...k) { this.kids.push(...k); under.push(this.kids.at(-1).className); }, addEventListener() {}, removeAttribute() {}, load() {}, pause() { this.paused = true; }, remove() { if (this.up) this.up.kids = this.up.kids.filter((k) => k !== this); },
    animate([, to]) { const v = this.kids.find((k) => k.tag === "video"); if (to.opacity === 1 && v) shown.push(v.url); }, play: async function () { this.paused = false; }, requestVideoFrameCallback(f) { this.frame = f; if (!this.once) { this.once = true; setImmediate(() => f(0, { mediaTime: this.currentTime })); } },
    set src(u) { this.url = u; setImmediate(() => { if (get.broken?.(u)) return this.onerror?.(); this.onloadedmetadata?.(); this.onseeked?.(); }); } });
  const bn = node(), pic = node(), parts = { "#bn": bn, ".bn-pic": pic }, videos = [], under = []; bn.isConnected = pic.isConnected = true; let seen = true, seenTold = null;
  Object.assign(globalThis, { $: (sel, el) => (sel === "video" ? el.kids.find((k) => k.tag === "video") : (parts[sel] ||= node())), $$: (sel) => (sel === ".bn-l" ? [...pic.kids] : []), document: { addEventListener(_, f) { seenTold = f; }, createElement: (t) => { const n = node(t); if (t === "video") videos.push(n); return n; } }, window: { matchMedia: () => ({ matches: stage.calm }) }, IntersectionObserver: class { observe() {} disconnect() {} },
    Home: { busy: () => !!state.status?.in_play }, Seen: { now: () => seen }, state: { status: {}, sessions }, Game: { nameOf: () => "Seoul" }, getComputedStyle: () => ({ opacity: 1 }), invoke: (_, o) => get(o), localStorage: { getItem: () => null, setItem() {} }, mapVars: () => "", mapLook: () => ({}), Film: { ending: async () => ({}) }, Back: { ready() {} }, footage: null });
  delete need.cache[need.resolve("../ui/moments.js")]; delete need.cache[need.resolve("../ui/banner.js")]; globalThis.BestMoments = need("../ui/moments.js").BestMoments; const { Banner } = need("../ui/banner.js");
  // Everything here answers in the next turns, so a busy PC doesn't change it.
  const soon = async () => { for (let i = 0; i < 80; i++) await new Promise((r) => setImmediate(r)); }, text = () => [parts.em, parts.b, parts.small].map((e) => e?.textContent);
  // The one that shows is over: its last picture has come.
  const over = async () => { const v = videos.find((x) => x.url === shown.at(-1) && x.onended && x.frame && !x.done); v.done = true; v.frame(0, { mediaTime: 1e9 }); await soon(); };
  return { Banner, shown, videos, under, soon, text, over, see: (yes) => { seen = yes; seenTold(); }, go: () => parts[".go"] };
}
const night = (n, o) => [...Array(n)].map((_, i) => game("w" + i, undefined, { score: 90 - i, n: i, ...o }));
test("your team, then the highlights of last night, and around again", async () => {
  const p = stage(night(5)); let opened; await p.Banner.wire((x) => (opened = x)); await p.soon();
  assert.equal(p.shown.length, 1); const team = p.shown[0]; for (let i = 0; i < 6; i++) await p.over();
  assert.deepEqual(p.shown, [team, "w1", "w4", "w3", "w2", "w0", team]); assert.deepEqual(p.text().slice(0, 2), ["", "Last night's montage"]); assert.match(p.text()[2], /^5 highlights, \w+ \d+$/);
  p.go().onclick(); assert.deepEqual([...opened.intro, ...opened.cuts].map((s) => [s.src, s.look]), [[team, "team"], ["w1", "clip"], ["w4", "clip"], ["w3", "clip"], ["w2", "clip"], ["w0", "clip"]], "Watch opens all of it, from the start"); p.Banner.stop();
});
test("it says honestly which night it is", async () => {
  for (const [ago, says] of [[0, /^(Tonight|Today)'s montage$/], [1, /^Last night's montage$/], [4, /^Montage of \w+ \d+$/]]) { const p = stage(night(4, { ago })); await p.Banner.wire(() => {}); await p.soon(); assert.match(p.text()[1], says); p.Banner.stop(); }
  const p = stage([...night(2), game("old", undefined, { ago: 2 }), game("old2", undefined, { ago: 2 })]); await p.Banner.wire(() => {}); await p.soon(); assert.equal(p.text()[1], "Your last few nights"); p.Banner.stop();
});
// Film.ending, by the games that have one.
const endings = (...ids) => ({ ending: async (nights) => ({ passed: nights.some((n) => n.games.some((s) => ids.includes(s.id))) ? { show: [{ src: "q", from: 270, to: 275.55, stay: 274.8, look: "passed", into: "cut" }] } : null }) });
test("a night without an ending gets no montage: the last one that has an ending stays, by its own date", async () => {
  const l = [...night(4), ...[...Array(4)].map((_, i) => game("old" + i, undefined, { ago: 3, n: i }))], go = async (...ids) => { const p = stage(l); let opened; globalThis.Film = endings(...ids); await p.Banner.wire((x) => (opened = x)); await p.soon(); p.go().onclick(); p.Banner.stop(); return [p.text()[1], opened]; };
  const [title, m] = await go("old2"); assert.match(title, /^Montage of \w+ \d+$/); assert.ok(m.cuts.every((c) => c.src.startsWith("old"))); assert.match(m.intro[0].src, /^old/); assert.equal(m.list.at(-1).src, "q"); assert.equal(m.end.passed.show[0].src, "q", "Watch gets the same ending");
  assert.equal((await go("w1", "old2"))[0], "Last night's montage");
  const [none, soft] = await go(); assert.equal(none, "Last night's montage", "no night has one: as before"); assert.ok(soft.list.at(-1).src.startsWith("w"));
  // After an update: last night still has to be looked at for one, so it isn't skipped.
  const { ending } = endings("old2"), p = stage(l); globalThis.Film = { ending: async (n) => { const e = await ending(n); return { ...e, soon: !e.passed }; } }; await p.Banner.wire(() => {}); await p.soon(); p.Banner.stop(); assert.equal(p.text()[1], "Last night's montage");
  // Two older nights together aren't your last few.
  l.splice(6, 2, game("older", undefined, { ago: 4 }), game("older2", undefined, { ago: 4 })); assert.match((await go("older"))[0], /^Montage of \w+ \d+ to (\w+ )?\d+$/);
});
// It ended after the last elim there, and only Watch had the celebration (Dec 28 2026).
test("after a win the red doors close over the last one on top too, and open on your celebration, as in Watch", async () => {
  const rules = { doors_ms: 240, doors_lean: .443, doors_soft: .026 }, won = { show: [{ src: "win", from: 300, to: 308, look: "won", into: "doors" }], lead: [] }, p = stage(night(5)); let opened;
  globalThis.Film = { ending: async () => ({ rules, won, passed: null }) }; await p.Banner.wire((x) => (opened = x)); await p.soon(); const team = p.shown[0]; for (let i = 0; i < 5; i++) await p.over();
  const v = p.videos.find((x) => x.url === "w0" && x.frame && !x.done), red = () => v.up.kids.find((k) => k.className === "bn-d"), z = opened?.list ?? (p.go().onclick(), opened.list), last = z.at(-2);
  assert.deepEqual([last.src, +(last.to - last.elim).toFixed(3), last.shut], ["w0", 2.9, rules], "it goes on until they are shut");
  v.frame(0, { mediaTime: last.to - .5 }); assert.ok(!red() || red().hidden, "still open"); v.frame(0, { mediaTime: last.to - .1 }); assert.equal(red()?.hidden, false, "closing");
  await p.over(); await p.over(); assert.deepEqual(p.shown, [team, "w1", "w4", "w3", "w2", "w0", "win", team], "and around again"); p.Banner.stop();
});
test("a win the app finds while the page is open ends it the next time around", async () => {
  const won = { show: [{ src: "win", from: 300, to: 308, look: "won", into: "doors" }], lead: [] }, p = stage(night(5)); let found = false; globalThis.Film = { ending: async () => ({ rules: {}, won: found ? won : null, passed: null }) };
  await p.Banner.wire(() => {}); await p.soon(); await p.over(); found = true; p.Banner.changed(); await p.soon(); for (let i = 0; i < 5; i++) await p.over(); assert.deepEqual(p.shown.slice(1, 6), ["w1", "w4", "w3", "w2", "w0"], "nothing jumps");
  for (let i = 0; i < 6; i++) await p.over(); assert.deepEqual(p.shown.slice(7), ["w1", "w4", "w3", "w2", "w0", "win"], "after a team of that night"); p.Banner.stop();
});
test("the last picture of the logo stays, and the next goes on after that", async () => {
  const p = stage(night(4)), was = globalThis.requestAnimationFrame, rafs = []; globalThis.requestAnimationFrame = (f) => rafs.push(f); globalThis.Film = endings("w1"); await p.Banner.wire(() => {}); await p.soon(); for (let i = 0; i < 5; i++) await p.over();
  assert.equal(p.shown.at(-1), "q"); const v = p.videos.find((x) => x.url === "q" && x.frame), n = p.shown.length; v.frame(0, { mediaTime: 274 }); assert.ok(!v.paused); v.frame(0, { mediaTime: 274.79 }); assert.equal(v.paused, true, "stands still");
  const until = async (ms) => { const t = performance.now(); while (performance.now() - t < ms) { rafs.splice(0).forEach((f) => f()); await p.soon(); } }; await until(400); assert.equal(p.shown.length, n, "stays"); assert.equal(v.paused, true);
  p.see(false); p.see(true); assert.equal(v.paused, true, "also after the window was away"); await until(500); assert.equal(p.shown.length, n + 1); globalThis.requestAnimationFrame = was; p.Banner.stop();
});
// The owner, 1 January: last night's montage began with "The Big Splash", and both its highlights were of "The Powerhouses".
test("your team is of a game that is in the montage, never of another one that night", async () => {
  const l = night(4), plain = { ...game("plain", null), moments: [] }; for (const s of l.filter((s) => s.id !== "w2")) views[s.id].session.stage = {};
  for (let i = 0; i < 6; i++) { const p = stage([plain, ...l]); await p.Banner.wire(() => {}); await p.soon(); assert.equal(p.shown[0], "w2"); p.Banner.stop(); }
});
test("what the app found meanwhile is in it the next time around", async () => {
  const l = night(4); Object.assign(l[1].moments[0], { rough: true, action: [act(160300, { first_ms: 158800 })] });
  const p = stage(l); await p.Banner.wire(() => {}); await p.soon(); const at = () => p.videos.filter((v) => v.url === "w1" && v.currentTime !== 60).at(-1).currentTime; // not its intro
  views.w1 = { ...views.w1, moments: [moment("w1", 89, [act(160e3)])] }; globalThis.BestMoments.forget("w1"); p.Banner.changed("w1"); await p.soon(); assert.equal(p.shown.length, 1, "nothing jumps");
  for (let i = 0; i < 4; i++) await p.over(); for (let i = 0; i < 4; i++) await p.over(); assert.equal(at(), 158.7); p.Banner.stop();
});
test("one to three clips: the best one, by its own name, and Watch opens that one", async () => {
  for (const n of [1, 3]) {
    const p = stage(night(n)); let opened; await p.Banner.wire((x) => (opened = x)); await p.soon(); await p.over();
    assert.deepEqual([p.shown, p.text().slice(0, 2)], [["w0", "w0"], ["Your best highlight", "w0"]]); p.go().onclick(); assert.equal(opened.x.s.id, "w0"); p.Banner.stop();
  }
});
// Somebody who deletes nearly every game: what plays on top, and what it says of it.
const left = async (sessions, f) => { const p = stage(sessions); let opened = null; await p.Banner.wire((x) => (opened = x)); await p.soon(); p.go().onclick?.(); p.Banner.stop(); f(opened, p.text(), p); };
// One whose video is deleted: only the files its saved highlights play in are there, and none has your team.
const deleted = (id, saves, o = {}) => { const s = game(id, null, { ...o, moments: [0, 1, 2, 3, 4, 5].slice(0, Math.max(saves, 2)).map((i) => moment(id + i, 60 - i, [act(20e3 + i * 45e3)], { at_ms: 18e3 + i * 45e3, start_ms: 15e3 + i * 45e3, end_ms: 35e3 + i * 45e3, watch: i < saves, saved: i < saves })) }); s.footage_deleted = true; views[id].session.footage_deleted = true; views[id].session.stage = {}; views[id].chunks[0].exists = saves > 0; return s; };
// The opener, the last and how many.
const cutsOf = ({ cuts: l }) => [l[0].x.m.title, l.at(-1).x.m.title, l.length];
test("one game kept: its best moment with up to three, a montage from four on", async () => {
  for (const n of [1, 3]) await left([several("k", n)], (x, says) => { assert.equal(x.x.m.title, "k0"); assert.deepEqual(says.slice(0, 2), ["Your best highlight", "k0"]); });
  await left([several("k", 4)], (x, says) => { assert.deepEqual(cutsOf(x), ["k1", "k0", 4], "the second best opens it, the best ends it"); assert.deepEqual(says.slice(0, 2), ["", "Last night's montage"]); assert.match(says[2], /^4 highlights, \w+ \d+$/); assert.equal(x.list[0].look, "team", "your team first"); });
});
test("two games kept from nights a week apart make one montage, and it says which nights", async () => {
  await left([several("new", 2), several("old", 2, { ago: 8 })], (x, says) => { assert.equal(x.cuts.length, 4); assert.match(says[1], /^Montage of \w+ \d+ and (\w+ )?\d+$/); assert.match(says[2], /^4 highlights, \w+ \d+ and (\w+ )?\d+$/); });
  await left([several("new", 2), several("old", 1, { ago: 8 })], (x, says) => assert.deepEqual([x.x.m.title, says[0]], ["new0", "Your best highlight"]));
  await left([several("new", 2), several("old", 2, { ago: 3 })], (_, says) => assert.equal(says[1], "Your last few nights"));
});
test("the videos of all games deleted: what you saved makes the montage, without your team where that isn't there", async () => {
  await left([deleted("d", 0)], (x, says, p) => { assert.equal(x, null); assert.deepEqual(p.shown, []); });
  for (const n of [1, 3]) await left([deleted("d", n)], (x) => assert.equal(x.x.m.title, "d0"));
  await left([deleted("d", 4)], (x, says) => { assert.deepEqual(cutsOf(x), ["d1", "d0", 4]); assert.match(says[1], /montage|few nights/i); assert.ok(x.cuts.every((c) => c.game)); assert.deepEqual(x.intro, []); });
  await left([deleted("d", 6)], (x) => assert.equal(x.cuts.length, 6));
});
test("no clips: no banner at all", async () => {
  const p = stage([]); globalThis.ICON = { play: "" }; assert.match(p.Banner.html(), /id="bn"[^>]* hidden>/); await p.Banner.wire(() => {}); await p.soon(); assert.deepEqual(p.shown, []);
  state.sessions = night(1); assert.doesNotMatch(p.Banner.html(), /id="bn"[^>]* hidden>/, "its place is there from the start");
});
test("a game starts: it lets go of everything at once, and comes back after it", async () => {
  const p = stage(night(5)); await p.Banner.wire(() => {}); await p.soon(); const n = p.shown.length;
  state.status = { game_running: true }; p.Banner.look(); assert.ok(p.videos.every((v) => v.paused !== false), "at once"); await new Promise((r) => setTimeout(r, 250)); assert.ok(p.videos.every((v) => !v.up.up.kids.includes(v.up)), "and let go"); assert.equal(p.shown.length, n); assert.deepEqual(p.under, ["bn-l under map"], "the map stays");
  p.Banner.look(); state.status = {}; p.Banner.look(); await p.soon(); assert.equal(p.shown.length, n + 1); p.Banner.stop();
});
test("the window goes away: it stands still, and goes on from there", async () => {
  const p = stage(night(5)); await p.Banner.wire(() => {}); await p.soon(); const v = p.videos.find((x) => x.url === p.shown[0]);
  p.see(false); assert.equal(v.paused, true); p.see(true); assert.equal(v.paused, false); assert.equal(p.shown.length, 1, "the same scene"); p.Banner.stop();
});
test("less motion: one picture, and nothing moves", async () => {
  stage.calm = true; try { const p = stage(night(5)); await p.Banner.wire(() => {}); await p.soon(); assert.equal(p.shown.length, 1); assert.ok(p.videos.every((v) => v.paused !== false)); assert.equal(p.text()[1], "Last night's montage"); p.Banner.changed("w1"); await p.soon(); assert.equal(p.shown.length, 1); p.Banner.stop(); } finally { stage.calm = false; }
});
// Making a game's video smaller puts another file in its place, also while the
// banner plays it: the browser then gives up on the one it was reading.
test("a video that breaks off while it plays doesn't freeze it, and one that can't be opened is left out", async () => {
  const get = async ({ id }) => views[id]; get.broken = (u) => u === "w3"; const l = night(5); views.w3.session.stage = {}; const p = stage(l, get); await p.Banner.wire(() => {}); await p.soon();
  p.videos.find((x) => x.url === p.shown[0] && x.onerror).onerror(); await p.soon(); assert.deepEqual(p.shown.slice(1), ["w1"]); await p.over(); assert.equal(p.shown.at(-1), "w4"); await p.over(); assert.equal(p.shown.at(-1), "w2"); p.Banner.stop();
});
test("none of the videos can be opened: the map, and it tries again when a game changes", async () => {
  let no = true; const get = async ({ id }) => views[id]; get.broken = () => no; const p = stage(night(5), get); await p.Banner.wire(() => {}); await p.soon(); await p.soon();
  assert.deepEqual([p.shown, p.under.at(-1)], [[], "bn-l under map"]); no = false; p.Banner.changed("w1"); await p.soon(); assert.equal(p.shown.length, 1); p.Banner.stop();
});
test("a game that changed is in it the next time around, without a jump", async () => {
  const p = stage(night(4)); await p.Banner.wire(() => {}); await p.soon(); await p.over();
  state.sessions = [game("new", undefined, { score: 99 }), ...state.sessions]; p.Banner.changed("new"); await p.soon(); assert.equal(p.shown.length, 2, "it plays on");
  for (let i = 0; i < 9; i++) await p.over(); assert.ok(p.shown.includes("new"), p.shown.join()); p.Banner.stop();
});
// December 25: at the first start of a version the app looks for the intros of old
// games, while you may be on this page already.
test("your team, found while the page is open, is in it the next time around", async () => {
  const l = night(4); for (const s of l) views[s.id].session.stage = {}; const p = stage(l); await p.Banner.wire(() => {}); await p.soon(); assert.deepEqual(p.shown, ["w1"]);
  views.w2 = { ...views.w2, session: { ...views.w2.session, stage: { intros: [intro] } } }; globalThis.BestMoments.forget("w2"); p.Banner.changed("w2"); await p.soon(); assert.equal(p.shown.length, 1, "it plays on");
  for (let i = 0; i < 4; i++) await p.over(); assert.equal(p.shown[4], "w2"); assert.ok(p.videos.some((v) => v.url === "w2" && v.currentTime === 60), "its intro"); p.Banner.stop();
});
// The app tells how things are once a second. Watch is there while the game is in its
// menu, as for a clip: stopping it then let every press play one second. A match that
// starts before the film is ready must not have it play with sound into it. Played again
// while you are out, or wait for the next round, it plays, as a replay does.
test("the film plays on while the game is in its menu, stops as a match begins, also while it is put together, and out of view", () => {
  const p = stage(night(4)); let rests = 0; globalThis.Film = { play: () => ({ rest: () => rests++, destroy() {} }) };
  const says = (status) => { state.status = status; p.Banner.look(); }, menu = { game_running: true }, match = { game_running: true, in_play: true };
  state.status = menu; let f = p.Banner.reel({}, {}, {}); says(menu); says(menu); assert.equal(rests, 0, "in its menu");
  says(match); says(match); assert.equal(rests, 1, "once, not every time the app tells it"); says({ ...match, phase: "in_match" }); says({ ...match, phase: "in_match" }); assert.equal(rests, 2, "the round is on");
  says({ ...match, phase: "post_match" }); assert.equal(rests, 2, "between rounds"); says({ ...match, phase: "in_match" }); assert.equal(rests, 3, "the next round"); says(menu); assert.equal(rests, 3);
  p.see(false); assert.equal(rests, 4, "the window is away"); p.see(true); assert.equal(rests, 4); f.destroy(); const asked = p.Banner.matches(); says(match); assert.equal(rests, 4, "closed");
  f = p.Banner.reel({}, {}, {}, asked); assert.equal(rests, 5, "the match began while it was put together"); f.destroy(); f = p.Banner.reel({}, {}, {}, p.Banner.matches()); assert.equal(rests, 5, "opened by you in a match: it plays"); f.destroy(); p.Banner.stop();
});
// A click on a game plays all of it: that went on behind the match that began, with sound.
test("a replay stops as a match begins, and as its next round does; pressed again while you wait, it plays on", () => {
  const p = stage(night(4)); let stops = 0; globalThis.footage = { stop: () => stops++ }; const says = (in_play, phase, n, why) => { for (let i = 0; i < 3; i++) { state.status = { game_running: true, in_play, phase }; p.Banner.look(); } assert.equal(stops, n, why); };
  says(false, "menu", 0, "in the game's menu"); says(true, "menu", 1, "the match loads"); says(true, "in_match", 2, "the round is on"); says(true, "in_match", 2, "out, and watching");
  says(true, "post_match", 2, "between rounds"); says(true, "in_match", 3, "the next round"); says(false, "menu", 3, "over: nothing starts or stops"); says(true, "in_match", 4, "another one");
  globalThis.footage = null; says(false, "menu", 4); says(true, "in_match", 4, "nothing open"); p.Banner.stop();
});
// Something to point at: a game's card, with its picture.
const spot = () => { const heard = {}, up = new Set(), b = { isConnected: true, classList: { add: (c) => up.add(c), remove: (...c) => c.forEach((x) => up.delete(x)) }, addEventListener: (k, f) => (heard[k] = f), matches: () => false }; return { b, up, pic: { after(box) { box.isConnected = true; } }, on: (k) => heard[k](), rest: () => new Promise((r) => setTimeout(r, 120)) }; };
test("the mouse resting on a game plays its montage, over and over; gone again, or passing by, it doesn't", async () => {
  const s = game("w", null, { moments: [moment("a", 90, [act(100e3)]), moment("b", 80, [act(200e3)])] }), p = stage([s]), at = spot(); p.Banner.game(at.b, s, at.pic);
  at.on("mouseenter"); at.on("mouseleave"); await at.rest(); await p.soon(); assert.deepEqual(p.shown, [], "only passing by");
  at.on("mouseenter"); await at.rest(); await p.soon(); assert.equal(p.shown.length, 1); assert.deepEqual([...at.up], ["up", "plays"]); const from = () => p.videos.filter((v) => v.frame && v.kept !== 1).map((v) => v.currentTime);
  assert.equal(from()[0], 99); await p.over(); await p.over(); assert.deepEqual([p.shown.length, from()[1]], [3, 199]); at.on("mouseleave"); assert.deepEqual([...at.up], []); await p.over().catch(() => {}); assert.equal(p.shown.length, 3); p.Banner.stop();
});
test("nothing plays under the mouse in a match, under the player or with less motion", async () => {
  const s = game("w", null, { moments: [moment("a", 90, [act(100e3)])] }), p = stage([s]), at = spot(), tries = async () => { at.on("mouseenter"); await at.rest(); await p.soon(); at.on("mouseleave"); return p.shown.length; }; p.Banner.game(at.b, s, at.pic);
  state.status = { game_running: true, in_play: true }; assert.equal(await tries(), 0, "in a match"); state.status = {}; p.Banner.hold(true); assert.equal(await tries(), 0, "under the player"); p.Banner.hold(false);
  stage.calm = true; assert.equal(await tries(), 0, "less motion"); stage.calm = false; assert.equal(await tries(), 1); p.Banner.stop();
});
test("a report that couldn't be read is asked for again", async () => {
  let n = 0; stage([], async () => { if (!n++) throw "busy"; return view(); });
  assert.equal((await globalThis.BestMoments.view({ id: "g" })).chunks.length, 0); assert.equal((await globalThis.BestMoments.view({ id: "g" })).chunks.length, 3);
});
test("a file made smaller since is another video for the browser", () => {
  assert.equal(globalThis.BestMoments.pieces([{ ...chunks[0], bytes: 7 }], 1, 2)[0].src, "a?v=7"); assert.equal(globalThis.BestMoments.piece({ ...m, at_ms: 5e3, start_ms: 0 }, [{ ...chunks[0], bytes: 7 }]).src, "a?v=7");
});
// Games without a highlight: your team walks out alone, from each game in turn.
const plain = (n, o) => [...Array(n)].map((_, i) => game("p" + i, undefined, { n: i, moments: [], ...o })), hi = (games, o = {}) => ({ games, title: "No highlights yet", small: "Your first one shows up here after a game", none() { hi.none++; }, ...o });
test("no highlight yet: your team walks out, again and again, and each time from another game", async () => {
  hi.none = 0; const l = plain(2), p = stage(l), kept = {}; localStorage = { getItem: (k) => kept[k], setItem: (k, v) => (kept[k] = v) };
  await p.Banner.wire(() => {}, hi(l)); await p.soon(); for (let i = 0; i < 3; i++) await p.over();
  assert.equal(p.shown.length, 4); assert.deepEqual([...new Set(p.shown)].sort(), ["p0", "p1"]); for (let i = 1; i < 4; i++) assert.notEqual(p.shown[i], p.shown[i - 1]);
  assert.deepEqual(p.text(), ["Your team", "No highlights yet", "Your first one shows up here after a game"]); assert.equal(p.go().hidden, true, "nothing to open"); assert.equal(hi.none, 0);
  p.Banner.again(hi(l, { title: "Your highlights are almost ready" })); await p.soon(); assert.equal(p.text()[1], "Your highlights are almost ready"); assert.equal(p.shown.length, 4, "only the words change");
});
test("without your team on video it's only said, also when its file can't be played", async () => {
  hi.none = 0; const l = plain(2); for (const s of l) views[s.id].session.stage = {}; let p = stage(l); await p.Banner.wire(() => {}, hi(l)); await p.soon(); assert.deepEqual([hi.none, p.shown.length], [1, 0]);
  const lost = plain(1); views.p0.chunks[0].exists = false; p = stage(lost); await p.Banner.wire(() => {}, hi(lost)); await p.soon(); assert.deepEqual([hi.none, p.shown.length], [2, 0]);
  const bad = plain(1), get = async ({ id }) => views[id]; get.broken = () => true; p = stage(bad, get); await p.Banner.wire(() => {}, hi(bad)); await p.soon(); assert.deepEqual([hi.none, p.shown.length], [3, 0]);
});
test("your team waits while you play and stands still if you want that; with the first highlight it plays at once", async () => {
  hi.none = 0; const l = plain(2); let p = stage(l); state.status = { in_play: true }; await p.Banner.wire(() => {}, hi(l)); await p.soon(); assert.deepEqual(p.shown, []); assert.deepEqual(p.text().slice(0, 2), ["", "No highlights yet"]); assert.deepEqual(p.under, ["bn-l under map"]);
  state.status = {}; p.Banner.look(); await p.soon(); assert.equal(p.shown.length, 1); assert.equal(p.text()[0], "Your team");
  const one = plain(1); p = stage(one); await p.Banner.wire(() => {}, hi(one)); await p.soon(); await p.over(); await p.over(); assert.deepEqual(p.shown, ["p0", "p0", "p0"], "a single game goes around too");
  stage.calm = true; p = stage(l); await p.Banner.wire(() => {}, hi(l)); await p.soon(); stage.calm = false; assert.equal(p.shown.length, 1); assert.equal(p.videos.filter((v) => v.paused === false).length, 0);
  p = stage(l); await p.Banner.wire(() => {}, hi(l)); await p.soon(); const first = game("first"); state.sessions = [first, ...l]; p.Banner.again(); await p.soon();
  assert.deepEqual(p.text().slice(0, 2), ["Your best highlight", "first"]); assert.equal(p.go().hidden, false); assert.equal(hi.none, 0);
});
test("the page without a highlight: games that are still read say so, and Watch isn't there", () => {
  const page = read("showcase.js"), f = /function none\([\s\S]*?\n  \}/.exec(page)[0]; assert.match(page, /m\.saved\)\) && !BestMoments\.together\(\)\) return none\(host, all\.some\(\(s\) => s\.reading\)\)/, "Saved says its own (together.test.mjs)");
  for (const w of ["Your highlights are almost ready", "No highlights yet", "Save the ones you want to keep."]) assert.ok(f.includes(w)); assert.doesNotMatch(f, /—/);
});
// 26 December: at 2560x1440 the bottom edge went through the middle of "THE BOUNDLESS".
// 28 December: the top edge took the head of every Heavy who stands.
test("your team's name and everyone's head are in the banner, walking out and as the winners, in every window", () => {
  const css = readFileSync(new URL("../ui/pages.css", import.meta.url), "utf8"), rule = (s) => css.slice(css.indexOf(s + " {"), css.indexOf("}", css.indexOf(s + " {")));
  const team = rule(".bn .bn-l:is(.team, .won)"), fade = rule(".bn .bn-l:is(.team, .won.run)"), its = rule(".bn .bn-l:is(.team, .won) > *"), get = (n, r = team) => new RegExp("--" + n + ": ([^;]+);").exec(r)[1];
  for (const tall of [.5625, .4186]) for (const [w, h] of [[1000, 640], [1280, 800], [1360, 860], [1920, 1040], [1920, 1080], [2560, 1080], [2560, 1400], [2560, 1440], [3440, 1440], [3840, 2160], [5120, 1440]]) {
    // All of it in --k, as the rules above it say.
    const k = Math.min(w / 1490, (.58 * h) / 470, 1.5), W = w / k;
    const num = (x) => new Function("return " + [1, 2].reduce((x) => x.replace(/var\(--(fit|wide)\)/g, (_, n) => "(" + get(n) + ")"), x).replaceAll("var(--k)", "1").replaceAll("var(--tall, .5625)", tall).replaceAll("100cqw", W).replaceAll("calc(", "(").replace(/\b(min|max)\(/g, "Math.$1("))();
    const high = num(get("fit")) * tall, top = Math.min(0, Math.max(470 - high, Number(get("at", its)) - Number(get("face", its)) * high)), foot = /#000 (calc.*?\)\)), #0006 (calc.*?\)\))/.exec(get("foot", fade)).slice(1).map(num);
    // A standing Heavy's hair, or one who jumps, is at .085 of the picture; the name ends at .885.
    const at = [w, h, tall, Math.round(high)].join(" "); assert.ok(top + .085 * high > -.5, "a head is cut off: " + at);
    assert.ok(top + .885 * high < (foot[0] + foot[1]) / 2 + .5, "the name goes in the fade: " + at); assert.ok(high >= 480, "and it's still a high picture: " + at);
  }
});
// The red lost its left third when the winners' own red came, most of all in a large window.
test("the red of the shut doors stays as wide as over the last one, until the winners are seen", () => {
  const css = readFileSync(new URL("../ui/pages.css", import.meta.url), "utf8"), cut = readFileSync(new URL("../ui/with.css", import.meta.url), "utf8");
  assert.match(css, /\.bn \.bn-l\.won:not\(\.run\) \{ background: var\(--red, #c10a3e\); \}/); assert.match(css, /\.bn \.bn-l:is\(\.team, \.won\.run\) \{ --side: [^}]*--foot: /, "till then it has the fade of a clip");
  assert.match(cut, /:is\(\.bn-l, \.bn-f\) \{ --side: #000 0, #000 100%; \}/); assert.match(css, /\.bn \.bn-l\.team\.run > \* \{ --face/, "the tunnel's place is only the tunnel's");
  assert.match(read("banner.js"), /l\.style\.setProperty\("--red", redOf\(v\)\)/);
});
// On an ultrawide the team's intro and the winners left a dark hole beside the bars.
test("where the intro and the winners can't fill the banner, a soft copy of the same picture does", () => {
  const cut = readFileSync(new URL("../ui/with.css", import.meta.url), "utf8"), b = read("banner.js");
  assert.match(b, /if \(s\.look === "team" \|\| s\.look === "won"\) \{ const w = document\.createElement\("canvas"\)/); assert.match(b, /if \(w\?\.offsetWidth\)/, "drawn only where it's seen");
  assert.match(cut, /\.bn-wide \{ display: none; \}/); assert.match(cut, /\.bn-l:is\(\.team:not\(\.run\), \.won\.run\) > \.bn-wide \{ display: block;/, "not in the red, nor in the tunnel");
});
// Between two pairs of bars at every size: at the window's edge in a normal one, in the middle in a wide one.
test("the montage's right side opens as the window gets wider, and both sides open from the video's middle", () => {
  const css = readFileSync(new URL("../ui/with.css", import.meta.url), "utf8").replace(/\r/g, ""), app = read("app.js");
  const [, film] = /--film: calc\((\d+) \* var\(--k\)\)/.exec(css), [, edge, grow, open] = /--right: clamp\((\d+) \* var\(--k\), \1 \* var\(--k\) \+ ([\d.]+) \* \(100vw - (\d+)vh\), max\(var\(--mid\)/.exec(css);
  const at = (w, h) => { const k = .8 * Math.min(w / 1490, (.58 * h) / 470, 1.5), mid = (w - 10 - film * k) / 2, right = Math.min(Math.max(edge * k, edge * k + grow * (w - (open * h) / 100)), Math.max(mid, edge * k)); return { shut: right === edge * k, middle: right === mid, left: w - 10 - right - film * k }; };
  for (const [w, h] of [[1376, 860], [1152, 1000], [1000, 640], [1920, 1040], [2560, 1400], [3840, 2080]]) { const r = at(w, h); assert.ok(r.shut, `${w}x${h}: the video goes to the edge`); assert.ok(r.left > 330, `${w}x${h}: room for the words, ${r.left}`); }
  for (const [w, h] of [[2560, 1040], [3440, 1400], [3440, 700]]) assert.ok(at(w, h).middle, `${w}x${h}: in the middle`);
  assert.match(css, /--far: calc\(\(var\(--film\) - var\(--lean\)\) \/ 2\);/); assert.ok(css.includes("clip-path: polygon(calc(var(--far) + var(--lean)) 0, 100% 0, 100% 100%, var(--far) 100%)"), "the soft copy goes with the bars");
  assert.match(css, /\.bn-side canvas \{ display: none;/, "and it's only there, and only drawn, in a wide window"); assert.match(app, /const open = e\.matches\("\.bn"\) && doors\(e\)/);
});
// In full screen on a wide screen the large player took a piece off the top and the bottom.
test("the large player shows all of the picture, also in a place of another shape", () => {
  const css = readFileSync(new URL("../ui/pages.css", import.meta.url), "utf8"), fits = [...css.matchAll(/([^{}]*)\{([^{}]*)\}/g)].filter(([, s, r]) => /\.rl\)? video/.test(s) && /object-fit/.test(r)).map(([, , r]) => /object-fit: (\w+)/.exec(r)[1]);
  assert.equal(fits.at(-1), "contain");
});
test("the montage, its intro and its ending leave bot matches out when they are switched off", () => {
  const b = read("banner.js"), f = read("film.js"), s = read("showcase.js");
  for (const line of [/const has = .*BestMoments\.nights\(BestMoments\.mine\(state\.sessions \|\| \[\]\)\.filter\(has\)\)/, /const clips = \(\) => BestMoments\.find\(BestMoments\.mine\(state\.sessions \|\| \[\]\)\)/, /opening\(\[\.\.\.new Set\(m\.cuts\.map\(\(c\) => c\.x\.s\)\)\]\)/]) assert.match(b, line);
  assert.match(f, /const played = .*BestMoments\.nights\(BestMoments\.mine\(state\.sessions \|\| \[\]\)\)/); assert.match(s, /const from = \(saved\) => \(saved \? state\.sessions \|\| \[\] : BestMoments\.mine\(state\.sessions \|\| \[\]\)\)/); assert.match(s, /games: BestMoments\.mine\(playedGames\(\)\)/);
});

// The owner, 30 December, of the empty part beside the montage: the last ones stand there.
test("the last montages: each of the nights before the one it follows, and only with an ending", async () => {
  const night = (ago) => [...Array(4)].map((_, i) => game(`n${ago}-${i}`, undefined, { score: 40 - i, n: i, ago })), key = (m) => m.nights.map((n) => n.key), was = globalThis.Film;
  const ends = (...lost) => { globalThis.Film = { ending: async (nights) => (nights.some((n) => lost.some((ago) => new Date(n.games[0].started_ms).getDate() === new Date(evening(ago)).getDate())) ? { won: null, passed: null } : { won: {} }) }; };
  await montage(...[1, 2, 3, 4].flatMap(night)); ends();
  const all = await Banner.recent(4); assert.equal(all.length, 4); assert.equal(new Set(all.flatMap(key)).size, 4, "no night twice"); assert.deepEqual(all.map((m) => m.old), [false, true, true, true]);
  assert.equal((await Banner.recent(2)).length, 2, "no more than asked for");
  ends(2); assert.deepEqual((await Banner.recent(4)).flatMap(key), all.flatMap(key).filter((_, i) => i !== 1), "one without an ending isn't there");
  ends(1, 2, 3, 4); assert.deepEqual(await Banner.recent(4), []); globalThis.Film = was;
});
