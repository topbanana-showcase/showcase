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
test("two highlights that share an elim show it once", async () => {
  const twice = game("twice", undefined, { moments: [moment("x", 90, [act(160e3)]), moment("y", 80, [act(160e3)], { at_ms: 159e3 })] });
  assert.deepEqual((await montage(...some(4), twice)).cuts.filter((c) => c.src === "twice").map((c) => c.x.m.title), ["x"]);
});

// ---- on the page ----
test("it lets go of its videos with the page, rests under the large player, and stops while you play", () => {
  assert.match(read("app.js"), /Showcase\.stop\(\); Banner\.stop\(\);/); assert.match(read("app.js"), /listen\("status", \(e\) => \{ state\.status = e\.payload; Banner\.look\(\);/, "also with the window away");
  const page = read("showcase.js"); for (const f of [/async function show\(x\) \{[\s\S]*?Banner\.hold\(true\)/, /function close\(\) \{[\s\S]*?Banner\.hold\(false\)/]) assert.match(read("player.js"), f);
  for (const f of [/function film\([\s\S]*?Banner\.hold\(true\)/, /function close\(\) \{[\s\S]*?Banner\.hold\(false\)/]) assert.match(page, f);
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
test("the montage's own player has the game's sound only, and of what belongs to a clip only the saving", () => {
  const film = /function film\([\s\S]*?\n  \}/.exec(read("showcase.js"))[0]; assert.doesNotMatch(film, /marks|trim|Discord/i); assert.deepEqual(film.match(/Picks\.\w+/g), ["Picks.filmButtons", "Picks.wire"]);
  assert.match(read("banner.js"), /v\.muted = true/); assert.doesNotMatch(read("banner.js"), /muted = false|"comms"|"mic"/);
});
// A page that only counts what plays: every scene it brings up, by its file.
function stage(sessions, get = async ({ id }) => views[id]) {
  const shown = [], node = (tag) => ({ tag, kids: [], style: { setProperty() {} }, classList: { toggle() {}, add() {}, remove() {} }, append(...k) { for (const c of k) c.up = this; this.kids.push(...k); }, prepend(...k) { this.kids.push(...k); under.push(this.kids.at(-1).className); }, addEventListener() {}, removeAttribute() {}, load() {}, pause() { this.paused = true; }, remove() { if (this.up) this.up.kids = this.up.kids.filter((k) => k !== this); },
    animate([, to]) { if (to.opacity === 1 && this.kids[0]?.tag === "video") shown.push(this.kids[0].url); }, play: async function () { this.paused = false; }, requestVideoFrameCallback(f) { this.frame = f; if (!this.once) { this.once = true; setImmediate(() => f(0, { mediaTime: this.currentTime })); } },
    set src(u) { this.url = u; setImmediate(() => { if (get.broken?.(u)) return this.onerror?.(); this.onloadedmetadata?.(); this.onseeked?.(); }); } });
  const bn = node(), pic = node(), parts = { "#bn": bn, ".bn-pic": pic }, videos = [], under = []; bn.isConnected = pic.isConnected = true; let seen = true, seenTold = null;
  Object.assign(globalThis, { $: (sel, el) => (sel === "video" ? el.kids.find((k) => k.tag === "video") : (parts[sel] ||= node())), $$: (sel) => (sel === ".bn-l" ? [...pic.kids] : []), document: { addEventListener(_, f) { seenTold = f; }, createElement: (t) => { const n = node(t); if (t === "video") videos.push(n); return n; } }, window: { matchMedia: () => ({ matches: stage.calm }) }, IntersectionObserver: class { observe() {} disconnect() {} },
    Home: { busy: () => !!state.status?.in_play }, Seen: { now: () => seen }, state: { status: {}, sessions }, Game: { nameOf: () => "Seoul" }, getComputedStyle: () => ({ opacity: 1 }), invoke: (_, o) => get(o), localStorage: { getItem: () => null, setItem() {} }, mapVars: () => "", mapLook: () => ({}), Film: { ending: async () => ({}) } });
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
  assert.deepEqual(p.shown, [team, "w1", "w4", "w3", "w2", "w0", team]); assert.deepEqual(p.text().slice(0, 2), ["Your montage", "Last night's highlights"]); assert.match(p.text()[2], /^5 highlights, \w+ \d+$/);
  p.go().onclick(); assert.deepEqual([...opened.intro, ...opened.cuts].map((s) => [s.src, s.look]), [[team, "team"], ["w1", "clip"], ["w4", "clip"], ["w3", "clip"], ["w2", "clip"], ["w0", "clip"]], "Watch opens all of it, from the start"); p.Banner.stop();
});
test("it says honestly which night it is", async () => {
  for (const [ago, says] of [[0, /^(Tonight|Today)'s highlights$/], [1, /^Last night's highlights$/], [4, /^Your night of \w+ \d+$/]]) { const p = stage(night(4, { ago })); await p.Banner.wire(() => {}); await p.soon(); assert.match(p.text()[1], says); p.Banner.stop(); }
  const p = stage([...night(2), game("old", undefined, { ago: 2 }), game("old2", undefined, { ago: 2 })]); await p.Banner.wire(() => {}); await p.soon(); assert.equal(p.text()[1], "Your last few nights"); p.Banner.stop();
});
// Film.ending, by the games that have one.
const endings = (...ids) => ({ ending: async (nights) => ({ passed: nights.some((n) => n.games.some((s) => ids.includes(s.id))) ? { show: [{ src: "q", from: 270, to: 275.55, stay: 274.8, look: "passed", into: "cut" }] } : null }) });
test("a night without an ending gets no montage: the last one that has an ending stays, by its own date", async () => {
  const l = [...night(4), ...[...Array(4)].map((_, i) => game("old" + i, undefined, { ago: 3, n: i }))], go = async (...ids) => { const p = stage(l); let opened; globalThis.Film = endings(...ids); await p.Banner.wire((x) => (opened = x)); await p.soon(); p.go().onclick(); p.Banner.stop(); return [p.text()[1], opened]; };
  const [title, m] = await go("old2"); assert.match(title, /^Your night of \w+ \d+$/); assert.ok(m.cuts.every((c) => c.src.startsWith("old"))); assert.match(m.intro[0].src, /^old/); assert.equal(m.list.at(-1).src, "q"); assert.equal(m.end.passed.show[0].src, "q", "Watch gets the same ending");
  assert.equal((await go("w1", "old2"))[0], "Last night's highlights");
  const [none, soft] = await go(); assert.equal(none, "Last night's highlights", "no night has one: as before"); assert.ok(soft.list.at(-1).src.startsWith("w"));
  // After an update: last night still has to be looked at for one, so it isn't skipped.
  const { ending } = endings("old2"), p = stage(l); globalThis.Film = { ending: async (n) => { const e = await ending(n); return { ...e, soon: !e.passed }; } }; await p.Banner.wire(() => {}); await p.soon(); p.Banner.stop(); assert.equal(p.text()[1], "Last night's highlights");
  // Two older nights together aren't your last few.
  l.splice(6, 2, game("older", undefined, { ago: 4 }), game("older2", undefined, { ago: 4 })); assert.match((await go("older"))[0], /^Your nights of \w+ \d+ to (\w+ )?\d+$/);
});
test("the last picture of the logo stays, and the next goes on after that", async () => {
  const p = stage(night(4)), was = globalThis.requestAnimationFrame, rafs = []; globalThis.requestAnimationFrame = (f) => rafs.push(f); globalThis.Film = endings("w1"); await p.Banner.wire(() => {}); await p.soon(); for (let i = 0; i < 5; i++) await p.over();
  assert.equal(p.shown.at(-1), "q"); const v = p.videos.find((x) => x.url === "q" && x.frame), n = p.shown.length; v.frame(0, { mediaTime: 274 }); assert.ok(!v.paused); v.frame(0, { mediaTime: 274.79 }); assert.equal(v.paused, true, "stands still");
  const until = async (ms) => { const t = performance.now(); while (performance.now() - t < ms) { rafs.splice(0).forEach((f) => f()); await p.soon(); } }; await until(400); assert.equal(p.shown.length, n, "stays"); assert.equal(v.paused, true);
  p.see(false); p.see(true); assert.equal(v.paused, true, "also after the window was away"); await until(500); assert.equal(p.shown.length, n + 1); globalThis.requestAnimationFrame = was; p.Banner.stop();
});
test("your team is one of that night's games, also one without a highlight", async () => {
  const l = night(4), other = game("other", undefined, { ago: 3 }), plain = { ...game("plain", null), moments: [] }; for (const s of l) views[s.id].session.stage = {};
  const p = stage([...l, plain, other]); await p.Banner.wire(() => {}); await p.soon(); assert.equal(p.shown[0], "plain"); p.Banner.stop();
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
    assert.deepEqual([p.shown, p.text().slice(0, 2)], [["w0", "w0"], ["Your best moment", "w0"]]); p.go().onclick(); assert.equal(opened.x.s.id, "w0"); p.Banner.stop();
  }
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
  stage.calm = true; try { const p = stage(night(5)); await p.Banner.wire(() => {}); await p.soon(); assert.equal(p.shown.length, 1); assert.ok(p.videos.every((v) => v.paused !== false)); assert.equal(p.text()[1], "Last night's highlights"); p.Banner.changed("w1"); await p.soon(); assert.equal(p.shown.length, 1); p.Banner.stop(); } finally { stage.calm = false; }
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
// starts before the film is ready must not have it play with sound into it.
test("the film plays on while the game is in its menu, and stands still in a match, from its first moment, and out of view", () => {
  const p = stage(night(4)); let rests = 0; globalThis.Film = { play: () => ({ rest: () => rests++, destroy() {} }) };
  const says = (status) => { state.status = status; p.Banner.look(); }, menu = { game_running: true }, match = { game_running: true, in_play: true };
  state.status = menu; let f = p.Banner.reel({}, {}, {}); says(menu); says(menu); assert.equal(rests, 0, "in its menu");
  says(match); says(match); assert.equal(rests, 2, "every time the app tells it"); says(menu); assert.equal(rests, 2); p.see(false); assert.equal(rests, 3, "the window is away"); p.see(true); assert.equal(rests, 3); f.destroy(); says(match); assert.equal(rests, 3);
  f = p.Banner.reel({}, {}, {}); assert.equal(rests, 4, "opened as the match begins"); f.destroy(); p.Banner.stop();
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
  p.Banner.again(hi(l, { title: "Your highlights are on their way" })); await p.soon(); assert.equal(p.text()[1], "Your highlights are on their way"); assert.equal(p.shown.length, 4, "only the words change");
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
  assert.deepEqual(p.text().slice(0, 2), ["Your best moment", "first"]); assert.equal(p.go().hidden, false); assert.equal(hi.none, 0);
});
test("the page without a highlight: games that are still read say so, and Watch isn't there", () => {
  const page = read("showcase.js"), f = /function none\([\s\S]*?\n  \}/.exec(page)[0]; assert.match(page, /m\.watch \|\| m\.saved\)\)\) return none\(host, all\.some\(\(s\) => s\.reading\)\)/);
  for (const w of ["Your highlights are on their way", "No highlights yet", "Save one and it stays for good."]) assert.ok(f.includes(w)); assert.doesNotMatch(f, /—/);
});
// 26 December: at 2560x1440 the bottom edge went through the middle of "THE BOUNDLESS".
test("your team's name at the bottom of its picture is in it, or it isn't: never cut in half", () => {
  const css = readFileSync(new URL("../ui/pages.css", import.meta.url), "utf8"), rule = (s) => css.slice(css.indexOf(s + " {"), css.indexOf("}", css.indexOf(s + " {")));
  const team = rule(".bn .bn-l.team"), get = (n) => new RegExp("--" + n + ": ([^;]+);").exec(team)[1];
  for (const tall of [.5625, .4186]) for (const [w, h] of [[1000, 640], [1280, 800], [1360, 860], [1920, 1040], [1920, 1080], [2560, 1080], [2560, 1400], [2560, 1440], [3440, 1440], [3840, 2160], [5120, 1440]]) {
    // All of it in --k, as the rules above it say.
    const k = Math.min(w / 1490, (.58 * h) / 470, 1.5), W = w / k;
    const num = (x) => new Function("return " + [1, 2, 3, 4, 5].reduce((x) => x.replace(/var\(--(name|high|fit|wide|on)\)/g, (_, n) => "(" + get(n) + ")"), x).replaceAll("var(--k)", "1").replaceAll("var(--tall, .5625)", tall).replaceAll("100cqw", W).replaceAll("calc(", "(").replace(/\b(min|max)\(/g, "Math.$1(").replace(/clamp\(0px, (.*), 14 \* 1\)/, "Math.max(0, Math.min($1, 14))"))();
    const high = num(get("high")), top = Math.min(0, Math.max(470 - high, 135 - .45 * high)), name = [top + .785 * high, top + .885 * high];
    const end = num(get("end")), half = end - 24 + .65 * num(get("on")), whole = name[1] <= half + 12, none = name[0] >= end - 1; assert.ok(whole || none, [w, h, tall, name.map(Math.round), Math.round(end)].join(" "));
    // At the sizes of most screens it's all there, and nobody's head is over the edge.
    if (tall === .5625 && w / h < 1.86 && w < 3000) assert.ok(whole && top + .286 * high > 6, [w, h, top + .286 * high].join(" "));
    assert.ok(end > 330, "and it's still a high picture: " + [w, h, tall, end]);
  }
});
