// TEMPORARY-DIAL: "Help us make better highlights" (ui/dial.js): node --test devtest/dial.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
const { Dial } = createRequire(import.meta.url)("../ui/dial.js"), read = (f) => readFileSync(new URL("../ui/" + f, import.meta.url), "utf8").replace(/\r\n/g, "\n"), src = read("dial.js");

test("coming back goes on with the first clip without an answer", () => {
  const done = (c) => c === "x"; assert.equal(Dial.after(["x", "x", "", "x", ""], done, -1), 2); assert.equal(Dial.after(["x", "", "x", ""], done, 1), 3); assert.equal(Dial.after(["x", "x"], done, -1), -1);
});
test("every start plays to its end, and only then the next one starts by itself", () => {
  const seen = new Set([0]); assert.equal(Dial.goesOn(0, 3, seen, false), 1); seen.add(1); assert.equal(Dial.goesOn(1, 3, seen, false), 2); seen.add(2); assert.equal(Dial.goesOn(2, 3, seen, false), -1);
  assert.equal(Dial.goesOn(0, 3, seen, false), -1, "one that has played isn't played again by itself"); assert.equal(Dial.goesOn(0, 3, new Set([0]), true), -1, "nor after a pick");
  // Nothing stops one before its end: only its button, another start, and leaving it.
  const of = (f) => new RegExp("function " + f + "\\([\\s\\S]*?\\n  (?:\\}|function|const|//)").exec(src)[0];
  assert.match(src, /f\.onStop = \(\) => over\(k\)/); assert.match(src, /film\.onpause = \(\) => \{ icons\(\); if \(atEnd\(k\)\) over\(k\); \}/); for (const f of ["time", "over", "pick", "paint", "why"]) assert.doesNotMatch(of(f), /pause\(/, f); assert.doesNotMatch(of("time"), /play\(/);
  assert.equal(src.match(/\.pause\(\)/g).length, 2, "Home's own video, and another start");
});
// marks: what the app read, in seconds from the first elim.
const clip = (marks, ...starts) => ({ now: 1, marks, starts: starts.map(([same, hp], k) => ({ id: k + 1, same, hp })) }), said = (c) => c.starts.map((_, k) => Dial.starts(c, k));
test("the words over a video: only what happened there, plain and about as long as the other's", () => {
  const all = [
    [clip([["revive", -9.1]], [12.4, 249], [6.7, 249]), ["Starts 6 seconds earlier, before you revive a teammate.", "Starts right after you revive a teammate."]],
    [clip([["revived", -9.1], ["hurt", -1, 30]], [3, 124], [10.4]), ["Starts right before your first elim.", "Starts 7 seconds earlier, before you get revived."]],
    [clip([["hurt", -15, 239], ["hurt", -9.4, 24], ["mate_down", -4.1]], [3.2, 84], [8.4, 4], [19, 249]), ["Starts right before your first elim.", "Starts 5 seconds earlier, with 4 health left.", "Starts 16 seconds earlier, before you're almost taken down."]],
    [clip([["hurt", -16.7, 52], ["mate_down", -13.2], ["hurt", -11.1, 27]], [4.4, 27], [20, 65], [14, 52]), ["Starts right before your first elim.", "Starts 16 seconds earlier, before you get hit.", "Starts 10 seconds earlier, before a teammate goes down."]],
    [clip([["hurt", -12.4, 55], ["assist", -10.1]], [10, 55], [13.5, 93]), ["Starts right after you get an assist.", "Starts 4 seconds earlier, before you get an assist."]],
    [clip([], [4, 200], [9, 200]), ["Starts right before your first elim.", "Starts 5 seconds earlier."]],
    [clip([["hurt", -9.4, 24], ["hurt", -15, 239]], [8.4, 4], [19, 249]), ["Starts 8 seconds before your first elim, with 4 health left.", "Starts 11 seconds earlier, before you get hit."]],
    [clip([], [8, 200], [12, 200]), ["Starts 8 seconds before your first elim.", "Starts 4 seconds earlier."]],
  ];
  for (const [c, want] of all) assert.deepEqual(said(c), want);
  for (const l of all.flatMap(([c]) => said(c))) { assert.ok(l.length < 62, l); assert.doesNotMatch(l, /better|best|great|so you|app/i); }
});
test("blind: no page says which version the app made", () => {
  const seen = src.slice(src.indexOf("function first("), src.indexOf("function next()")).replace(/facts\(c, cur\.saw\)/, ""); assert.doesNotMatch(seen, /c\.now|\.app\b/);
  assert.doesNotMatch(JSON.stringify(Dial.TOPICS), /app('s)? (picked|pick|chose|version)|teach|learn/i);
});
test("always two versions: the app's, and the one furthest from it that really differs", () => {
  const ids = (c) => Dial.worth(c)?.starts.map((s) => s.id);
  assert.deepEqual(ids(clip([], [10], [4])), [1, 2]); assert.equal(Dial.worth(clip([], [5], [4])), null); assert.deepEqual(ids(clip([["revive", -4.5]], [5], [4])), [1, 2], "a revive between them");
  assert.deepEqual(ids({ ...clip([], [3], [8], [19]), now: 2 }), [2, 3]); assert.deepEqual(ids(clip([], [4], [20], [14])), [1, 2]); assert.equal(Dial.worth(clip([["elim", 0]], [5], [4])), null, "after the start of both");
});
test("a pick is saved with what happens between the starts, which one was the app's, and what was watched", () => {
  const c = clip([["revive", -9.1], ["hurt", -4.2, 155], ["elim", 0]], [12.4, 249], [6.7, 249]), f = Dial.facts(c, [30.2, 4]);
  assert.deepEqual(f, { shown: [1, 2], app: 1, starts: [{ id: 1, s_before_first_elim: 12.4, health: 249 }, { id: 2, s_before_first_elim: 6.7, health: 249 }], between: [{ what: "revive", s_before_first_elim: 9.1 }], watched_s: { 1: 30, 2: 4 }, met: true });
  assert.equal(Dial.facts(c, [3, 9]).met, false, "the earlier one wasn't watched to where they become the same"); assert.equal(Dial.facts(c, [12, 0]).met, false, "nor the other one at all");
});
test("not liking a clip is a vote on the clip: saved and counted apart from the starts", () => {
  const c = clip([["revive", -9.1]], [12.4, 249], [6.7, 249]), save = (p) => Dial.saved(c, p, "", ["elims"], [30.2, 4], "start"), no = save("clip");
  assert.deepEqual(no, { about: "clip", pick: "dislike", say: "", sorts: ["elims"], watched_s: { 1: 30, 2: 4 } }, "nothing about a start"); assert.equal(save(2).about, "start"); assert.equal(save(2).app, 1);
  assert.deepEqual(Dial.counts({ a: save(1), b: save(2), c: save("both"), d: no, e: no, f: { say: "only words" } }), { answers: { the_apps: 1, the_other: 1, both: 1 }, clips_not_liked: 2 });
  for (const t of Object.values(Dial.TOPICS)) assert.doesNotMatch(t.why.clip.join(), /start|end|earlier|later|sooner/i);
});
test("one thing at a time: every topic has all its words, and its own first page", () => {
  for (const [name, t] of Object.entries(Dial.TOPICS)) { assert.deepEqual(Object.keys(t).sort(), Object.keys(Dial.TOPICS.start).sort()); assert.equal(t.first("four").length, 2); assert.match(t.first("four")[1], /^Watch two versions .* Four clips/); assert.match(t.card("four"), /four of yours/); const words = JSON.stringify([t.ask, t.sub, t.first("five"), t.card("five"), t.file, t.why]); assert.doesNotMatch(words, name === "start" ? /\bends?\b|ending/ : /starts? better|where clips should start/); }
});
test("a few clips, of as many games as there are, and none at all when there are too few", () => {
  const of = (id, ...at) => at.map((at_ms) => ({ ...clip([], [10], [4]), id, at_ms })), ids = (l) => Dial.choose(l).map((c) => c.id + c.at_ms), same = { ...clip([], [4.5], [4]), id: "x", at_ms: 1 };
  assert.deepEqual(ids([...of("a", 1, 2, 3), ...of("b", 1), ...of("c", 1, 2)]), ["a1", "b1", "c1", "a2", "c2"]); assert.deepEqual(ids([...of("a", 1, 2, 3), same]), [], "two of one game, and one with a single start");
  assert.equal(Dial.choose(Array.from({ length: 9 }, (_, i) => of("g" + i, 1)).flat()).length, 5);
  // Early or late, the app's: neither of the two is always on the same side.
  for (let mix = 0; mix < 32; mix++) for (const n of [3, 4, 5]) for (const at of [1000, 8000, 23000]) {
    const l = Dial.choose(Array.from({ length: n }, (_, i) => ({ ...((mix >> i) & 1 ? clip([], [10], [4]) : clip([], [4], [10])), id: "g" + i, at_ms: at }))), left = (f) => l.filter((c) => f(c.starts[0], c.starts[1], c)).length;
    assert.equal(l.length, n); for (const k of [left((a, _, c) => a.id === c.now), left((a, b) => a.same > b.same)]) assert.ok(k > 0 && k < n, mix + " of " + n);
  }
});
test("what goes with the feedback: plain lines, without a name or a folder", () => {
  const c = clip([["mate_down", -9.1], ["hurt", -4.2, 155], ["elim", 0]], [12.4, 249], [6.7]), at = new Date(2026, 11, 26, 21, 5, 9).getTime(), key = (n) => `2026-12-26_20-59-00@C-Users-someone:${at + n * 1000}`, save = (p, say = "", saw = [30.2, 15]) => Dial.saved(c, p, say, ["elims"], saw, "start");
  const l = Dial.lines({ [key(0)]: save(2, " I was fighting there "), [key(60)]: save("both"), [key(120)]: save("clip", "not my play"), [key(180)]: { say: "only words" }, [key(240)]: save(1, "", [3, 9]) }).split("\n");
  assert.deepEqual(l, [
    "The app's start: 1. The other one: 1. Both are fine: 1. Clips they don't like: 1.",
    "1. First elim 2026-12-26 21:05:09: the other start. App's: 12.4 s before the first elim (249 health), on the left. Other: 6.7 s before the first elim. Between them: mate down 9.1 s. Watched 30 s and 15 s. They say: I was fighting there",
    "2. First elim 2026-12-26 21:06:09: both are fine. App's: 12.4 s before the first elim (249 health), on the left. Other: 6.7 s before the first elim. Between them: mate down 9.1 s. Watched 30 s and 15 s.",
    "3. First elim 2026-12-26 21:07:09: they don't like this clip. They say: not my play",
    "4. First elim 2026-12-26 21:09:09: the app's start. App's: 12.4 s before the first elim (249 health), on the left. Other: 6.7 s before the first elim. Between them: mate down 9.1 s. Watched 3 s and 9 s, not both up to where they are the same.",
  ]);
  assert.doesNotMatch(l.join(), /Users|someone/); assert.equal(Dial.lines({}), ""); assert.equal(Dial.lines({ a: { say: "x" } }), "");
});
const why = Dial.TOPICS.start.why;
test("a tap writes a reason in the line, another takes it out, and own words stay", () => {
  const own = "loved that one", r = why.long[0], a = Dial.tapped(own, r); assert.equal(a, own + ". " + r);
  assert.equal(Dial.tapped(a, r), own); assert.equal(Dial.tapped("", r), r); assert.equal(Dial.tapped(r, r), "");
  assert.equal(Dial.kept(a, "short"), own, "another pick has other reasons"); assert.equal(Dial.kept(a, "long"), a);
});
test("the reasons fit the start that was picked, three at most", () => {
  const c = { starts: [{ id: 1, same: 5 }, { id: 2, same: 19 }] }; assert.deepEqual([1, 2, "clip", "both"].map((p) => Dial.kind(c, p)), ["short", "long", "clip", "both"]);
  for (const l of Object.values(Dial.TOPICS).flatMap((t) => Object.values(t.why))) { assert.ok(l.length <= 3); assert.ok(l.every((x) => x.length <= 34 && !x.includes(". "))); }
});
test("the next clip comes by itself, but never over a video that plays, or while they write", () => {
  const f = /function soon\([\s\S]*?\n  \}/.exec(src)[0]; assert.match(f, /cur\.vids\[cur\.on\]\?\.v\.paused === false/); assert.match(f, /dl-say/); assert.match(f, /pick == null/); assert.match(f, /d\.over/); assert.match(src, /function shut\(\) \{ stay\(\);/, "leaving stops the clock");
});
// The owner, 29 December: "it should ask multiple times for multiple different sets of games".
const some = (id, n, fresh = true) => Array.from({ length: n }, (_, i) => ({ ...clip([], [10], [4]), id, at_ms: (i + 1) * 1e5, fresh })), keys = (l) => l.map((c) => `${c.id}:${c.at_ms}`), yes = () => true;
const games = (...ids) => ids.flatMap((id) => some(id, 2)), every = (l, pick = 2) => Object.fromEntries(keys(l).map((k) => [k, { pick }]));
test("after a round comes another one, with clips never asked before, those of the new games first", () => {
  const one = Dial.turn({}, games("a", "b", "c"), true, yes); assert.deepEqual([one.round, one.clips.length, one.over, one.asked], [1, 5, false, []]); assert.equal(Dial.turn({}, games("a", "b", "c"), false, yes), null, "too few games");
  const over = { ...one, over: true, read: true, picks: every(one.clips.slice(0, 4)), shown: 3 }; assert.deepEqual(Dial.turn(over, [], false, yes), over, "until then its picks are there to see");
  const all = [...games("f", "e", "d"), ...some("c", 2, false), ...some("a", 2, false)], two = Dial.turn(over, all, true, yes);
  assert.deepEqual([two.round, two.over, two.read, two.shown, two.picks], [2, false, false, 0, over.picks]); assert.deepEqual(keys(two.clips).sort(), ["d:100000", "e:100000", "e:200000", "f:100000", "f:200000"].sort()); assert.deepEqual(two.asked.sort(), keys(one.clips).sort(), "the one they skipped too");
  // One new game with clips: the ones of older games that were never asked come after it.
  const c = Dial.choose([...some("z", 2), ...some("y", 3, false), ...some("x", 1, false)], ["y:100900"]); assert.deepEqual(keys(c).sort(), ["x:100000", "y:200000", "y:300000", "z:100000", "z:200000"]);
  assert.equal(Dial.turn(over, games("f"), true, yes).over, true, "two good clips aren't a round"); assert.equal(Dial.turn(over, [], true, yes).round, 1);
  // The app was closed before they opened it: the same round, not one more.
  const { clips, ...rest } = two; assert.equal(Dial.turn({ ...rest, clips: [], shown: 2 }, all, true, yes).round, 2); assert.equal(Dial.turn({ ...rest, clips: [], shown: 2 }, all, true, yes).shown, 2);
});
test("Not now is asked again with the next round, Don't ask again never", () => {
  const no = { round: 1, ask: "later", no_on: "2026-12-28", clips: [], picks: {}, shown: 1 }, l = games("a", "b", "c"); assert.equal(Dial.turn(no, l, false, yes).ask, "later", "there to begin by hand"); assert.deepEqual([Dial.turn(no, l, true, yes).ask, Dial.turn(no, l, true, yes).round], ["", 1]);
  const never = { ...no, ask: "never", clips: l.slice(0, 3) }; assert.deepEqual([Dial.turn(never, l, true, yes).ask, Dial.turn(never, l, true, yes).clips.length], ["never", 3]); assert.equal(Dial.turn({ ...never, clips: [] }, l, true, yes), null);
  assert.match(src, /d\.ask = how; save\(true\)/); assert.match(src, /if \(!d\.over\) \{ d\.over = true; save\(true\); \}/, "looking at the picks again doesn't start the count again");
});
test("a round they began goes on, until the games of what is left are deleted", () => {
  const l = games("a", "b"), on = { round: 2, read: true, ask: "", clips: l, picks: every(l.slice(0, 2)), asked: ["q:1"] }, more = games("c", "d");
  assert.deepEqual(Dial.turn(on, more, true, yes).clips, l); assert.equal(Dial.turn({ ...on, ask: "later" }, more, false, yes).ask, "later"); assert.equal(Dial.turn({ ...on, ask: "later" }, more, true, yes).ask, "");
  const gone = (c) => c.id === "a"; assert.deepEqual([Dial.turn(on, more, true, gone).round, Object.keys(Dial.turn(on, more, true, gone).picks).length], [3, 2]); assert.equal(Dial.turn(on, [], false, gone).round, 2);
});
test("a file with a finished round from before goes on into round 2, with every pick", () => {
  const l = games("a", "b", "c").slice(0, 5), old = { topic: "start", ask: "", since: null, over: true, read: true, clips: l, picks: every(l) }, two = Dial.turn(JSON.parse(JSON.stringify(old)), games("f", "e", "d"), true, yes);
  assert.deepEqual([two.round, two.picks, two.clips.length], [2, old.picks, 5]); assert.ok(keys(two.clips).every((k) => !(k in old.picks)));
});
test("on Home it is one card with a picture, also beside another message, and never while the game runs", () => {
  const home = src.slice(src.indexOf("function home("), src.indexOf("async function page(")); assert.ok(!/others\.length|dash-mic/.test(home), "it waits for no other message"); assert.match(home, /if \(!asks\(\)\) return false/); assert.equal(home.split('class="dl-ask"').length, 2); assert.match(home, /BestMoments\.pictures/);
  assert.match(src, /const yes = [^;]*!state\.status\?\.game_running/);
});
test("the picks of every round are in the file, one round under the other", () => {
  const c = clip([], [12.4], [6.7]), of = (round) => ({ ...Dial.saved(c, 2, "", [], [9, 9], "start"), ...(round ? { round } : {}) }), l = Dial.lines({ "a:1000": of(0), "c:3000": of(2), "b:2000": of(1) }).split("\n");
  assert.deepEqual(l.filter((x) => !/^\d/.test(x)), ["Round 1", "The app's start: 0. The other one: 2. Both are fine: 0. Clips they don't like: 0.", "", "Round 2", "The app's start: 0. The other one: 1. Both are fine: 0. Clips they don't like: 0."]); assert.equal(l.filter((x) => x.startsWith("1. ")).length, 2);
});
test("it's temporary: a line of its own in each place, and without those nothing of it is left", () => {
  const files = { "app.js": 1, "showcase.js": 1, "settings.js": 1, "index.html": 2, "../app/src/main.rs": 4, "../devtest/tools/clicks/cases.mjs": 1, "../devtest/tools/clicks/backend.js": 1, "../devtest/tools/clicks/known.mjs": 1 };
  for (const [f, n] of Object.entries(files).filter(([f]) => !f.startsWith("../devtest/tools/"))) {
    const l = read(f).split("\n"), mine = l.filter((x) => x.includes("TEMPORARY-DIAL")); assert.equal(mine.length, n, f);
    assert.doesNotMatch(l.filter((x) => !mine.includes(x)).join("\n"), /\bDial\b|\bdial[_.":]|"dial[_.]/, f);
  }
  assert.match(src, /const USED = (true|false);/);
});
test("clips whose video is gone drop out, those with a pick stay to be sent", () => {
  const l = games("a", "b"), m = (c, watch) => ({ at_ms: c.at_ms, watch }), game = (id, watch, footage_deleted = false) => ({ id, footage_deleted, moments: l.filter((c) => c.id === id).map((c) => m(c, watch)) });
  const now = (sessions, picks) => new Function("state", "d", /const keyOf = .*/.exec(src)[0] + /const mine = .*/.exec(src)[0] + /const moment = .*/.exec(src)[0] + /const plays = .*/.exec(src)[0] + /const here = .*/.exec(src)[0] + "return here();")({ sessions }, { clips: l, picks });
  assert.equal(now([game("a", true), game("b", true)], {}).length, 4); assert.deepEqual(keys(now([game("a", false, true), game("b", true)], {})), ["b:100000", "b:200000"]);
  assert.deepEqual(keys(now([game("a", true, true)], { "a:100000": { pick: 2 } })), ["a:100000"], "a saved highlight has only its own start"); assert.deepEqual(now([], { "a:100000": { pick: 2 } }), [], "the whole game is gone");
  assert.match(src, /turn\(got\.state \|\| \{\}, got\.clips \|\| \[\], got\.ready, plays\)/);
});
test("endings: a new round is about them, with both versions as the app found them, and a pick changes no clip", () => {
  const c = (id, at_ms) => ({ id, at_ms, to_ms: at_ms + 10500, now: 1, fresh: true, marks: [["revive", 9]], starts: [{ id: 1, from_ms: at_ms - 3000, to_ms: at_ms + 5000, same: 5, line: "Ends before your teammate is up." }, { id: 2, from_ms: at_ms - 3000, to_ms: at_ms + 10500, same: 10.5, line: "6 seconds longer, until your teammate is up." }] });
  const all = [c("a", 1e6), c("b", 2e6), c("c", 3e6)], old = { topic: "start", round: 3, over: true, read: true, ask: "", clips: [{ ...clip([], [10], [4]), id: "z", at_ms: 5 }], picks: { "z:5": { about: "start", pick: 1, ...Dial.facts(clip([], [10], [4]), [9, 9]), round: 3 } } };
  const now = Dial.turn(old, all, true, () => true); assert.deepEqual([now.topic, now.round, now.clips.length, Object.keys(now.picks)], ["end", 4, 3, ["z:5"]]);
  assert.equal(Dial.turn({ ...old, over: false, picks: {} }, all, true, () => true).topic, "start", "a round of starts goes on to its end");
  assert.equal(new Set(now.clips.map((x) => x.starts[0].id)).size, 2, "the app's isn't always on the same side");
  const f = Dial.facts(all[0], [8, 13.5]); assert.deepEqual(f, { shown: [1, 2], app: 1, ends: [{ id: 1, s_after_first_elim: 5 }, { id: 2, s_after_first_elim: 10.5 }], between: [{ what: "revive", s_after_first_elim: 9 }], watched_s: { 1: 8, 2: 14 }, met: true }); assert.equal(Dial.facts(all[0], [8, 9]).met, false);
  const said = Dial.lines({ ...now.picks, "a:1000000": { ...Dial.saved(all[0], 2, "I want to see how it turns out", [], [8, 13.5], "end"), round: 4 } });
  assert.match(said, /Round 3\nThe app's start: 1\..*\n1\. First elim .*the app's start\. App's: 10 s before the first elim[^]*Round 4\nThe app's end: 0\. The other one: 1\.[^\n]*\n1\. First elim .*: the other end\. App's: 5 s after the first elim, on the left\. Other: 10\.5 s after the first elim\. Between them: revive 9 s\. Watched 8 s and 14 s\. They say: I want to see how it turns out$/);
  assert.match(src, /if \(!ends\(c\)\) starts_at\(/);
});
