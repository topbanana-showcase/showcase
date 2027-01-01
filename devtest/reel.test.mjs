// The replay's timeline (ui/reel.js): node --test devtest/reel.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
const off = new Set();
Object.assign(globalThis, { legendOn: (k) => !off.has(k), teamRgb: (t) => t, reviveSide: (k) => k.side, assistKill: () => null, document: undefined, localStorage: { getItem: () => null } });
const need = createRequire(import.meta.url); globalThis.Marks = need("../ui/marks.js").Marks;
const { Reel } = need("../ui/reel.js"), read = (f) => readFileSync(new URL(`../ui/${f}`, import.meta.url), "utf8").replace(/\r\n/g, "\n"), app = read("app.js");

// Galaxy Estates, 22 December, the whole game: [name, x, width, width of the name],
// best first, as wide as it is at 1360 x 860 and at 1000 x 640. On the first
// version three of the six gold pieces had no name.
const wide = [["Last-second steal", 1204, 13, 108], ["Solo team wipe", 877, 17, 95], ["Double elim", 478, 9, 74], ["Triple elim", 621, 27, 69], ["Steal and an elim", 749, 13, 107], ["Double elim", 98, 17, 74]];
const small = [["Last-second steal", 859, 9, 92], ["Solo team wipe", 626, 12, 81], ["Double elim", 341, 9, 62], ["Triple elim", 443, 19, 58], ["Steal and an elim", 534, 9, 91], ["Double elim", 70, 12, 62]];
const lay = (l, w) => { const g = l.map(([, x, wd, n]) => ({ x, w: wd, need: n })); return Reel.names(g, w).map((n, i) => ({ ...n, from: g[i].x + n.x, to: g[i].x + n.x + g[i].need })); };
test("every highlight has its name on the whole game, inside the timeline, and none is written over another", () => {
  for (const [l, w] of [[wide, 1228], [small, 876]]) {
    const n = lay(l, w); assert.equal(n.length, 6);
    n.forEach((a, i) => { assert.ok(a.from >= -2 && a.to <= w + 2, l[i][0]); n.forEach((b, j) => { if (i < j && a.line === b.line) assert.ok(a.to <= b.from || b.to <= a.from, `${l[i][0]} over ${l[j][0]}`); }); });
  }
});
test("a piece wide enough carries its name inside, also when it starts left of the view", () => {
  assert.deepEqual(Reel.names([{ x: 100, w: 300, need: 80 }], 1228)[0], { x: 0, a: 0, line: 0, in: true });
  assert.equal(Reel.names([{ x: -120, w: 300, need: 80 }], 1228)[0].x, 120); // still readable
});
test("a cashout stolen from you says how you stood, when that is sure", () => {
  Object.assign(globalThis, { clock: (ms) => `${Math.floor(ms / 60000)}:${String(Math.floor(ms / 1000) % 60).padStart(2, "0")}`, money: (n) => "$" + n });
  const { Game } = need("../ui/game.js"); globalThis.Game = Game;
  const v = { stood: [{ lost: [] }, { lost: [{ t_ms: 200e3, team: "pink", down: 3, of: 3 }] }] }, h = { t: 100e3, z: 201e3 };
  assert.equal(Reel.held(h, "You", false, Game.lost(v, h.z), 0), "1:40  You had the cashout, stolen at 3:20 while all of you were down");
  assert.equal(Reel.held(h, "You", true, Game.lost(v, 150e3), 0), "1:40  You stole it, no payout"); assert.equal(Reel.held({ ...h, cash: 9000 }, "You", false, false, 0), "1:40  You had the cashout, $9000 paid at 3:21");
  for (const x of [{}, { stood: [] }]) assert.equal(Game.lost(x, 200e3), undefined);
  // Your line in the list was read late: the steal was 15 s before.
  assert.equal(Game.lost(v, 215e3), undefined); assert.equal(Game.lost(v, 215e3, null, 20e3).t_ms, 200e3); assert.equal(Game.lost(v, 201e3, "red"), undefined);
});
test("the small picture for a time is the last one at or before it", () => {
  assert.equal(Reel.near([0, 2000, 4000], 3999), 1); assert.equal(Reel.near([0, 2000, 4000], 4000), 2); assert.equal(Reel.near([0, 2000, 4000], -5), 0);
});
test("each kind has its own switch; what only the scoreboard knew of has no place on it", () => {
  const mine = (kind, status = "confirmed") => ({ type: "mine", kind, status, match: {} });
  assert.ok(Reel.shows(mine("elim"))); assert.ok(Reel.shows(mine("assist"))); assert.ok(!Reel.shows(mine("elim", "inferred")));
  off.add("elim"); assert.ok(!Reel.shows(mine("elim"))); assert.ok(Reel.shows(mine("assist"))); assert.ok(Reel.shows(mine("death"))); off.clear();
  off.add("assist"); assert.ok(!Reel.shows(mine("assist"))); assert.ok(Reel.shows(mine("elim"))); off.clear();
  assert.ok(!Reel.shows({ type: "lobby", le: { kind: "left" } })); assert.ok(Reel.shows({ type: "lobby", le: { kind: "wipe", team: "blue" } }));
  off.add("mateelim"); assert.ok(!Reel.shows({ type: "lobby", le: { kind: "wipe", team: "pink" } })); assert.ok(Reel.shows({ type: "lobby", le: { kind: "wipe", team: "blue" } })); off.clear(); // your own team wiped goes with its deaths
  const mate = (killer_team, victim_team) => ({ type: "kill", k: { killer: "X", victim: "Y", killer_team, victim_team }, match: {} });
  off.add("matedeath"); assert.ok(!Reel.shows(mate("pink", "blue"))); assert.ok(Reel.shows(mate("blue", "pink"))); assert.ok(Reel.shows(mine("death"))); off.clear();
});
// A highlight has the replay's menu since it is on the page of its game; a timeline of its own can still say what it shows.
test("told which kinds to show it shows those, whatever is switched off in the replay", () => {
  const src = read("reel.js"), shows = new Function("api", "legendOn", "Marks", "kind", `${/  const wanted = [^\n]*\n  const shows = [^\n]*/.exec(src)[0]}; return shows;`);
  const kind = (it) => it.kind, mine = (k) => ({ type: "mine", kind: k, status: "confirmed", match: {} }), off = () => false, marks = { what: () => ({}) };
  const some = shows({ only: ["elim", "death", "cash"] }, off, marks, kind); assert.deepEqual([mine("elim"), mine("death"), mine("assist"), { type: "cash" }].map(some), [true, true, false, true]);
  assert.equal(shows({ only: ["elim"] }, () => true, marks, kind)({ type: "cash" }), false); assert.equal(shows({}, off, marks, kind)(mine("elim")), false, "the replay goes by its menu"); assert.equal(shows(null, () => true, marks, kind)(mine("assist")), true);
  assert.equal((src.replace(/^.*need = new Set\(\); if \(api\.room\).*$/m, "").match(/legendOn/g) || []).length, 1, "nothing of it asks the menu another way, but for how high the whole game's is");
});
test("a highlight that plays changes nothing on the timeline but its own stretch, which is lit", () => assert.match(read("app.js"), /Reel\.mount\(view, \{ range: \[a, b, origin\], now: clip, .*items: onLine, gaps: \(\) => gapsOf\(view\), drop:/));
const revive = (side) => ({ type: "kill", k: { revive: true, side, killer: "X", victim: "Y", killer_team: "blue", victim_team: "blue" }, match: {} });
// Asked for on 2026-12-25: yours and your teammates' apart, and who got revived.
test("the revives you gave, the ones you got and your teammates' each have their own switch", () => {
  for (const [side, own] of [["you", "revive"], ["me", "revived"], ["mate", "materevive"]]) {
    for (const k of ["revive", "revived", "materevive"]) { off.add(k); assert.equal(Reel.shows(revive(side)), k !== own, `${side} with ${k} off`); off.clear(); }
  }
});
test("they look different: another sign each, and another colour for the one you got", () => {
  const w = ["you", "me", "mate"].map((s) => Marks.what(revive(s)));
  assert.equal(new Set(w.map((x) => Marks.DRAW[x.k])).size, 3); assert.deepEqual(w.map((x) => x.mate), [false, false, true]);
  const [gave, got, mates] = w.map((x) => Marks.color(x.team)); assert.notEqual(got, gave); assert.equal(mates, gave);
});
test("a revive nobody read the names of claims nobody, least of all you", () => {
  const side = new Function("playerName", `${/function reviveSide[^]*?\n}/.exec(app)[0]}; return reviveSide;`)(() => "Me");
  assert.deepEqual([{ killer: "Me", victim: null }, { killer: null, victim: "Me" }, { killer: "X", victim: "Y" }, { killer: "X", victim: null }, { killer: null, victim: null }].map((k) => side(k, {})), ["you", "me", "mate", "mate", "mate"]);
});
test("the feed under You has the revives you gave and got, not your teammates'", () => {
  const rows = new Function("state", "playerName", "solid", "legendOn", `${/function reviveSide[^]*?\n}/.exec(app)[0]}\n${/function rangeItems[^]*?\n}/.exec(app)[0]}; return rangeItems;`);
  const k = (killer, victim, t_ms) => ({ killer, victim, t_ms, revive: true, team_involved: true, player_involved: killer === "Me" || victim === "Me" });
  const list = (filter) => rows({ report: { matchIdx: 0, view: { session: { matches: [{ events: [], kills: [k("Me", "X", 1), k("X", "Me", 2), k("X", "Y", 3)] }] } } } }, () => "Me", () => true, () => true)(filter).map((x) => x.t_ms);
  assert.deepEqual([list("you"), list("team")], [[1, 2], [1, 2, 3]]);
});
test("what to show stands in a row for you and one for your teammates", () => {
  const rows = new Function(`${/const SHOW = [^]*?\n\];/.exec(app)[0]}; return SHOW;`)();
  assert.deepEqual(rows.map(([name, l]) => [name, l.map(([k]) => k)]), [["You", ["elim", "death", "assist", "revive", "revived"]], ["Teammates", ["mateelim", "matedeath", "materevive"]], ["Game", ["cash", "gold"]]]);
  // The timeline has them in the same order from top to bottom ("Got revived" is in the row of Revives).
  assert.deepEqual([...(globalThis.ICON = {}, globalThis.Clipper = { caps: () => "" }, Reel.html()).matchAll(/data-k="([^"]+)"/g)].map((x) => x[1]), rows.flatMap(([, l]) => l.map(([k]) => k)).filter((k) => k !== "revived" && k !== "gold"));
});
// One switch had all the revives until 2026-12-25.
test("who had revives on the timeline still has all of them, and a choice made since stays", () => {
  const src = /^try \{ for \(const k of \["fr\.lg\.revived".*$/m.exec(app)[0], start = (was) => { const m = new Map(Object.entries(was)); new Function("localStorage", src)({ getItem: (k) => m.get(k) ?? null, setItem: (k, v) => m.set(k, v) }); return [m.get("fr.lg.revive"), m.get("fr.lg.revived"), m.get("fr.lg.materevive")]; };
  assert.deepEqual(start({ "fr.lg.revive": "1" }), ["1", "1", "1"]); assert.deepEqual(start({ "fr.lg.revive": "0" }), ["0", "0", "0"]); assert.deepEqual(start({}), [undefined, "0", "0"]);
  assert.deepEqual(start({ "fr.lg.revive": "1", "fr.lg.revived": "0", "fr.lg.materevive": "0" }), ["1", "0", "0"]);
});
// Asked for on 2026-12-25: only the thin bar.
test("the bar has one look", () => {
  for (const f of ["app.js", "reel.js", "look2.css", "pages.css"]) assert.doesNotMatch(read(f), /\bthick\b|data-bar|\.reel\.one|show-menu \.bars/i, f);
});
// Asked for on 2026-12-23: calm until you ask for more.
test("a timeline never touched shows your elims and deaths, nothing else", () => {
  const src = app.match(/const legendOn = .*/)[0], on = new Function("localStorage", src + " return legendOn;")({ getItem: () => null });
  assert.deepEqual(["elim", "death", "cash", "assist", "revive", "revived", "matedeath", "mateelim", "materevive", "gold"].filter(on), ["elim", "death"]);
});
// Seen on 2026-12-23: an error when Highlights opened before the video was there.
test("the player's time leaves a page alone that has no player", () => {
  assert.match(app, /function updatePlayhead\(abs\) \{\s*if \(abs == null \|\| !\$\("#time"\)\) return;/);
});
// Seen on 2026-12-23: half a pink skull at 0:00 for 0.2 s after a game opened.
test("a mark isn't shown before it has its place", () => {
  assert.match(read("reel.js"), /e\.className = "rl-k off " \+ cls;[^\n]*m\.on = false/);
  assert.match(read("pages.css"), /\.rl-k\.off \{ opacity: 0; pointer-events: none; \}/);
});
test("team wipes can't stay hidden by a button that's gone", () => {
  // Who joined or left isn't in the feed: the scoreboard says it, with the time.
  assert.match(app, /filter !== "team" \|\| le\.kind !== "wipe"/); assert.match(app, /const flags = .*>left \$\{clock\(p\.left_ms - m\.started_ms\)\}<.*>joined \$\{clock\(p\.joined_ms - m\.started_ms\)\}</);
});
test("the feed stands beside the video, the timeline under both", () => {
  assert.match(app, /id="player"[\s\S]*?<div class="hud" id="hud">\s*<div class="controls">[\s\S]*?\$\{Reel\.html\([\s\S]*?<section id="under"><button class="gm-back" id="to-up"[\s\S]*?<\/button><div id="rds"><\/div><div id="recap"><\/div><div id="board" hidden>[\s\S]*?<div class="side panel feedbox">/);
  assert.match(read("pages.css"), /\.nl \.replay \{[^}]*grid-template: "pic side" auto "bar side" auto "hud hud" auto "board board" auto/);
});
test("a jump from elsewhere in the app ends a drag's search for its picture", () => {
  assert.match(app, /  seek\(abs, play[\s\S]{0,700}this\.onSeek\?\.\(abs\)/); assert.match(app, /const onSeek = \(t\) => \{ Reel\.jumped\(t\);/); assert.match(app, /footage\.onSeek = onSeek;/);
});
// Seen on 2026-12-23 at 1000 x 640: a click on "Solo team wipe" played "Steal and an elim".
test("a click on a highlight's piece is that one, also with a neighbour's name over it", () => {
  const steal = { t: 1301e3, z: 1324e3 }, wipe = { t: 1527e3, z: 1557e3 };
  assert.equal(Reel.piece([steal, wipe], 1540e3), wipe); assert.equal(Reel.piece([steal, wipe], 1400e3), undefined);
  assert.equal(Reel.piece([steal, wipe], 1333e3, 4e3), steal); // drawn 9 pixels wide at least
});
// The seven of 2026-12-22, 8:31 PM, on the whole game at 1360 x 860 and at
// 1000 x 640: "Two, just like that" lay over another's piece and in Round 1.
test("longer names go on two lines, each right beside its own piece and none over another name", () => {
  const need = [["All three, all yours", 192, 97], ["Hands off", 95, 58], ["Two, just like that", 180, 91], ["Nope, not today", 152, 92], ["They wanted that one", 207, 125], ["Back in the fight", 159, 89], ["Went down swinging", 207, 110]];
  const at = [1528, 158, 826, 1077, 667, 961, 1301], long = [29, 29, 15, 41, 31, 41, 23];
  for (const [W, k] of [[1228, 1 / 1.6], [876, .84 / 1.6]]) {
    const X = (t) => ((t + 15) / 2158.7) * W, l = need.map(([, a, b], i) => ({ x: X(at[i]), w: Math.max(9, (long[i] / 2158.7) * W), need: a * k, two: b * k })), walls = [X(747), X(1457)];
    const out = Reel.names(l, W, walls), box = out.map((n, i) => ({ a: l[i].x + n.x, z: l[i].x + n.x + (n.two ? l[i].two : l[i].need), n }));
    assert.deepEqual(out.flatMap((n, i) => (n.out ? [need[i][0]] : [])), W > 1000 ? ["Back in the fight"] : ["Two, just like that", "Back in the fight"]);
    box.forEach((p, i) => {
      if (p.n.out) return;
      const o = l[i]; assert.ok(Math.abs(p.a - o.x - o.w) < 8 || Math.abs(p.z - o.x) < 8, `${need[i][0]} isn't beside its piece at ${W}`);
      assert.ok(!walls.some((q) => q > p.a + 12 && q < p.z - 12), `${need[i][0]} runs into another round at ${W}`);
      box.forEach((q, j) => assert.ok(j <= i || q.n.out || p.z <= q.a || p.a >= q.z || !(p.n.two || q.n.two || p.n.line === q.n.line), `${need[i][0]} over ${need[j][0]} at ${W}`));
    });
  }
  assert.ok(!Reel.names([{ x: 100, w: 9, need: 90, two: 50 }], 1228)[0].two); // with room it stays on one
});
// The same game read again on 2026-12-23, as measured in the browser: in Round
// 2 three names lay over each other. What has no room is left out, the best stay.
test("a name without room is left out, never put over another's name or piece", () => {
  const w = [["Stolen at the end", 105, 58, 1208, 12], ["All three, all yours", 122, 62, 878, 17], ["Hands off", 61, 40, 99, 17], ["That's yours now", 109, 69, 749, 13], ["Two, just like that", 115, 60, 478, 9], ["Nope, not today", 97, 62, 621, 24], ["They wanted that one", 133, 79, 388, 18], ["Back in the fight", 101, 56, 555, 24]];
  const l = w.map(([, need, two, x, w]) => ({ x, w, need, two })), out = Reel.names(l, 1222, [441, 833]);
  const seen = out.flatMap((n, i) => (n.out ? [] : [{ i, a: l[i].x + n.x, z: l[i].x + n.x + (n.two ? l[i].two : l[i].need), n }]));
  assert.deepEqual(out.flatMap((n, i) => (n.out ? [w[i][0]] : [])), ["Nope, not today", "Back in the fight"]);
  for (const p of seen) {
    l.forEach((o, j) => assert.ok(j === p.i || Math.min(p.z, o.x + o.w) - Math.max(p.a, o.x) <= o.w / 2, `${w[p.i][0]} over ${w[j][0]}'s piece`));
    for (const q of seen) assert.ok(q.i <= p.i || p.z <= q.a + 2 || p.a >= q.z - 2 || !(p.n.two || q.n.two || p.n.line === q.n.line), `${w[p.i][0]} over ${w[q.i][0]}`);
  }
});
// The owner's screenshot, 29 December: pointing at a mark drew its row in the feed over itself.
// The row's class was also that of the graphs on Progress.
test("the feed's row that is pointed at has a class of its own", () => {
  const reel = read("reel.js"), cls = /\$\$\("#events \.ev\.([a-z-]+)"\)/.exec(reel)[1];
  assert.ok(reel.includes(`r.classList.add("${cls}")`) && read("pages.css").includes(`.nl .ev.${cls} {`));
  for (const f of ["styles.css", "look.css", "look2.css", "pages.css", "progress.css", "settings.css"]) assert.doesNotMatch(read(f), new RegExp(`(^|[\\s,}])\\.${cls}[^\\w-]`), f);
});
// The montage's timeline left "Snatched at the buzzer" out, for it didn't fit in its piece.
test("a name too long for its piece is shortened, and stays whole where it fits", () => {
  const w = (t) => t.length * 8, n = "Snatched at the buzzer";
  assert.equal(Reel.short(n, 176, w), n); assert.equal(Reel.short(n, 100, w), "Snatched at\u2026"); assert.equal(Reel.short(n, 60, w), "Snatch\u2026"); assert.equal(Reel.short(n, 5, w), "");
});
