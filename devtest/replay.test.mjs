// The replay's player and what a clip of it holds (ui/app.js, ui/clip.js,
// ui/picks.js, ui/sound.js): node --test devtest/replay.test.mjs
import { test, beforeEach } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
const read = (f) => readFileSync(new URL("../ui/" + f, import.meta.url), "utf8").replace(/\r\n/g, "\n"), app = read("app.js");

// ---- a page that takes everything, so the clip tool runs as it is
const els = new Map(), el = (k) => { if (!els.has(k)) els.set(k, { hidden: false, style: { setProperty() {} }, dataset: {}, textContent: "", innerHTML: "", classList: { add() {}, remove() {}, toggle() {} }, setAttribute() {}, getBoundingClientRect: () => ({ top: 60, bottom: 400, left: 0, width: 100 }), scrollTo() {}, scrollIntoView() {}, querySelectorAll: () => [], querySelector: (s) => el(k + s), get parentElement() { return el(k + "<"); } }); return els.get(k); };
const store = new Map(), sent = [];
Object.assign(globalThis, {
  document: { addEventListener() {}, querySelector: (s) => el(s), querySelectorAll: () => [], activeElement: null }, localStorage: { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => store.set(k, String(v)) },
  $: (s) => el(s), $$: () => [], clock: (ms) => `${ms}`, esc: (x) => String(x), ICON: { vol: () => "", play: "", pause: "", heard: "" }, Motion: { off: () => true, anim: () => null }, toast: (t) => said.push(t), LEAD: () => 5000,
  invoke: async (c, a) => { sent.push([c, a]); }, Reel: { clip() {}, again() {}, unclip() {}, dirty() {}, pull() {}, seen: [0, 1] },
});
const said = [], need = createRequire(import.meta.url), snd = need("../ui/sound.js");
Object.assign(globalThis, { Sound: snd.Sound, TRACKS: [["game", "Game"], ["other", "Voice chat"], ["mic", "My mic"]], COMMS_NOTE: "" });
globalThis.fileSrc ??= (p) => p; globalThis.BestMoments = need("../ui/moments.js").BestMoments;
const { Picks } = need("../ui/picks.js"); globalThis.Picks = Picks;
const { Clipper } = need("../ui/clip.js"); globalThis.Clipper = Clipper; const { One } = need("../ui/one.js"); globalThis.One = One;

const cut = (from, to) => { const a = app.indexOf(from), z = app.indexOf(to, a); assert.ok(a >= 0 && z > a, from); return app.slice(a, z); };
class Aud { constructor() { this.paused = true; } addEventListener() {} getAttribute() { return this.src; } removeAttribute() { this.src = undefined; } load() {} pause() { this.paused = true; } play() { return Promise.resolve(); } }
globalThis.requestAnimationFrame = () => 0; globalThis.cancelAnimationFrame = () => {};
const Footage = new Function("Audio", "showWhenReady", "setVideoAspect", "fileSrc", "T", "Seen", `${cut("class Footage {", "\nasync function renderReport(")}; return Footage;`)(Aud, () => {}, () => {}, (p) => p, null, { now: () => true, rest: () => false });
globalThis.Footage = Footage;

// Three files of 100 s: 0-100, 100-200, and after a hole of 60 s 260-360.
const file = (a, b, more = {}) => ({ file: `${a}.mp4`, path: `${a}.mp4`, start_ms: a * 1000, end_ms: b * 1000, exists: true, bytes: 1, tracks: [["game", "g"], ["other", "o"], ["mic", "m"]], ...more });
const files = () => [file(0, 100), file(100, 200), file(260, 360)];
function player(chunks = files(), range = null) {
  const on = {}, v = { paused: true, ended: false, seeking: false, currentTime: 0, readyState: 4, playbackRate: 1, _shown: true, videoWidth: 0, addEventListener: (k, f) => (on[k] ||= []).push(f), dispatchEvent: (e) => on[e.type]?.forEach((f) => f(e)), getAttribute: () => v.src, removeAttribute() {}, load() {}, play() { v.paused = v.ended = false; on.play?.forEach((f) => f()); return Promise.resolve(); }, pause() { v.paused = true; } };
  const f = new Footage(v, chunks, () => {}, (m) => (f_.gap = m)), f_ = { f, v, gap: null, on };
  f.range = range; f.home = range ? range[0] : 0;
  f_.ready = () => on.loadedmetadata.forEach((g) => g()); f_.fire = (k) => on[k].forEach((g) => g()); f_.at = () => f.abs() / 1000;
  return f_;
}
const place = (t, why, range = null, o = {}) => { const l = files(), p = Footage.place(l, t * 1000, why, range && range.map((x) => x * 1000), { lead: 5000, ...o }); return p && Math.round((l[p.i].start_ms + p.t) / 100) / 10; };

test("a time that was recorded is that time, whatever asks for it", () => {
  for (const why of ["go", "play", "event", "back", "on", "drag"]) assert.deepEqual([place(50, why), place(100, why), place(300, why)], [50, 100, 300]);
});
test("a stretch that wasn't recorded: an event plays only if it is in the video itself", () => {
  assert.equal(place(256, "event"), 260, "only its lead-in is missing"); assert.equal(place(230, "event"), null); assert.equal(place(254, "event"), null); assert.equal(place(400, "event"), null);
});
test("the arrows go over it in both directions, with the rest of their step", () => {
  assert.equal(place(203, "on", null, { step: 5000 }), 263); assert.equal(place(258, "back", null, { step: 5000 }), 198);
  assert.equal(place(259.97, "back", null, { step: 33 }), 200, "a picture back from the first one after it"); assert.equal(place(230, "back", null, { step: 5000 }), 195);
  assert.equal(place(-4, "back"), 0); assert.equal(place(365, "on"), 360);
});
test("dragged there it's the nearer end, if that is close", () => {
  assert.equal(place(204, "drag"), 200); assert.equal(place(255, "drag"), 260); assert.equal(place(230, "drag"), null); assert.equal(place(364, "drag"), 360);
});
test("Play and a round's start take what comes next; outside of what is played there is nothing", () => {
  assert.equal(place(230, "go"), 260); assert.equal(place(-15, "go"), 0); assert.equal(place(500, "play"), 360);
  assert.equal(place(230, "go", [0, 250]), 200, "the next file is after its end"); assert.equal(place(300, "go", [0, 150]), 150); assert.equal(place(10, "on", [40, 150]), 40);
  assert.equal(Footage.place([], 5, "go"), null);
});
test("stopped, also while its file still opens: it doesn't start by itself, and Play goes on", () => {
  const p = player(); p.f.seek(50e3, true); p.ready(); assert.equal(p.v.paused, false); p.f.stop(); assert.equal(p.v.paused, true);
  p.f.seek(300e3, true); p.f.stop(); p.ready(); assert.equal(p.v.paused, true, "it was opening"); p.f.toggle(); assert.equal(p.v.paused, false);
});
test("nothing to show: it stays where it was, says so, and Play goes on from there", () => {
  const p = player(); p.f.seek(50e3, true); p.ready(); p.v.currentTime = 50; let jumped = 0; p.f.onSeek = () => jumped++;
  p.f.seek(230e3, true, "event"); assert.deepEqual([p.at(), p.v.paused, p.gap, jumped], [50, true, "There's no video of this part.", 0]);
  p.f.toggle(); assert.deepEqual([p.at(), p.v.paused, p.gap], [50, false, null]);
});
test("it ends where the game ends, not in the next one, and Play starts over", () => {
  const p = player(files(), [10e3, 150e3]); p.f.seek(149e3, true); p.ready(); p.v.currentTime = 49; p.fire("timeupdate"); assert.equal(p.v.paused, false);
  p.v.currentTime = 50.02; p.fire("timeupdate"); assert.equal(p.v.paused, true); assert.equal(p.f.cur, 1);
  p.f.toggle(); assert.deepEqual([p.at(), p.f.wantPlay], [10, true]);
  // A range that ends with a file: not on into the one after it.
  const q = player(files(), [0, 200e3]); let over = 0; q.f.onStop = () => over++; q.f.seek(199e3, true); q.ready(); q.v.ended = q.v.paused = true; q.fire("ended"); assert.deepEqual([q.f.cur, over], [1, 1]);
  q.f.toggle(); assert.equal(q.at(), 0);
});
test("a file that can't be played is gone over; gone to by hand it says so, and Play goes on after it", () => {
  const p = player(); said.length = 0; p.f.seek(99e3, true); p.ready(); p.fire("ended"); assert.equal(p.f.cur, 1);
  p.fire("error"); assert.equal(p.at(), 260); assert.equal(p.f.chunks.length, 2); assert.deepEqual(said, ["Part of this video can't be played, so it was skipped."]);
  const q = player(); q.f.seek(150e3, true); q.fire("error"); assert.deepEqual([q.at(), q.gap, q.v.paused], [150, "This part of the video can't be played.", true]);
  q.f.toggle(); assert.equal(q.at(), 260);
  // It stays out until the file is another one.
  q.f.setChunks(files()); assert.equal(q.f.chunks.length, 2); q.f.setChunks(files().map((c) => ({ ...c, bytes: 2 }))); assert.equal(q.f.chunks.length, 3);
});

const range = (view, matchIdx = -1, more = {}, all = false) => new Function("state", "One", "all", `${cut("const INTROS = 11e3;", "\n// Team colours are fixed")}; return all === "opens" ? opensAt(state.report) : reportRange(all);`)({ report: { view, matchIdx, ...more } }, { now: (r) => r.hl || null, lead: (r) => r.lead || 0 }, all);
// The owner, 29 December: "I want to record all the team intros for the full replay".
test("a game and a round open where the teams come on, also long after the round began", () => {
  const own = (t) => ({ from_ms: t, tunnel_ms: t + 3e3, flash_ms: t + 7e3 }), s = (intros, starts = 0) => ({ started_ms: starts, ended_ms: 300e3, matches: [{ started_ms: starts, ended_ms: 100e3 }, { started_ms: 120e3, ended_ms: 295e3 }], ...(intros ? { stage: { intros: intros.map(own) } } : {}) });
  const at = (session, i, chunks = [file(-60, 400)]) => range({ session, chunks, span: [-15e3, 325e3] }, i, {}, "opens"), from = (session, i, chunks = [file(-60, 400)]) => range({ session, chunks, span: [-15e3, 325e3] }, i);
  const usual = s([-2800, 176e3]); assert.deepEqual([at(usual, -1), at(usual, 0), at(usual, 1)], [-13800, -13800, 165e3], "round 2: not at the results before it");
  assert.deepEqual([from(usual, -1), from(usual, 0), from(usual, 1)], [[-15e3, 325e3, 0], [-15e3, 110e3, 0], [105e3, 325e3, 120e3]], "nothing is cut, and the clock is as it was");
  // Your team long before the round: the range reaches back to the show.
  const early = s([-14800]); assert.equal(at(early, -1), -25800); assert.deepEqual([from(early, -1), from(early, 0)], [[-25800, 325e3, 0], [-25800, 110e3, 0]]); assert.equal(at(early, 1), 105e3, "that one isn't round 2's");
  // Not seen: as before the round. Not before there is video.
  assert.deepEqual([at(s(), -1), at(s([]), 1)], [-15e3, 105e3]); assert.equal(at(early, -1, [file(-20, 400)]), -20e3); assert.equal(at(s(), -1, [file(50, 400)]), -15e3, "recorded from later on: Footage finds the first picture");
  assert.deepEqual([...app.matchAll(/footage\.seek\(opensAt\(r\)|footage\.home = hl \? hl\.start_ms : opensAt\(r\)/g)].length, 3); assert.doesNotMatch(app, /origin - 5000/);
});
test("the clock ends where the video does: the game with its last screens, not the menu and the next game", () => {
  const s = { started_ms: 0, ended_ms: 300e3, matches: [{ started_ms: 0, ended_ms: 100e3 }, { started_ms: 120e3, ended_ms: 295e3 }] }, view = { session: s, chunks: files(), span: [-15e3, 325e3] };
  assert.deepEqual(range(view), [-15e3, 325e3, 0]); assert.deepEqual(range(view, 0), [-15e3, 110e3, 0]); assert.deepEqual(range(view, 1), [105e3, 325e3, 120e3], "the last round has the last screens");
  assert.equal(range({ ...view, chunks: [file(0, 310)] })[1], 310e3, "the video ends before that");
  assert.equal(range({ ...view, chunks: [file(0, 100)] })[1], 325e3, "the end wasn't recorded: the timeline still has all of the game");
  assert.equal(range({ session: { ...s, ended_ms: null }, chunks: files(), shown: null })[1], 360e3);
  // A highlight plays in its game: the timeline and the clock stay the game's, or its round's.
  const at = { hl: { start_ms: 130e3, end_ms: 150e3 } }; assert.deepEqual(range(view, -1, at), range(view)); assert.deepEqual(range(view, 1, { ...at, lead: 8e3 }), range(view, 1));
  assert.match(app, /\[at0, long\] = One\.said\(abs, origin, b\), time = `<b>\$\{clock\(Math\.max\(0, at0\)\)\}<\/b><span> \/ \$\{clock\(long\)\}<\/span>`/); assert.deepEqual(One.said(400e3, 0, 325e3), [325e3, 325e3]); assert.deepEqual(One.said(20e3, 5e3, 325e3), [15e3, 320e3]); assert.match(app, /footage\.range = clip && s\.footage_deleted \? \[clip\.start_ms, clip\.end_ms\] : \[a, b\]/);
});

// ---- what goes into a clip
const hl = { start_ms: 20e3, at_ms: 30e3, end_ms: 40e3, title: "x", saved: true };
function game(chunks = files(), more = {}) {
  globalThis.state = { sessions: [], clipping: null, report: { matchIdx: -1, view: { session: { id: "g", matches: [], chunks, ...more }, chunks, moments: [hl] } } };
  globalThis.footage = { v: { paused: true, pause() {} }, abs: () => 30e3, seek() {} };
  Sound.onHand = (yes) => Picks.byHand(state.report, yes); Clipper.mount({ a: 0, b: 360e3, origin: 0 }); sent.length = 0;
}
const pickIt = () => { state.report.pick = { at: hl.at_ms, from: hl.start_ms, to: hl.end_ms, on: true, hear: true }; Picks.hear(state.report); };
const says = () => el("#cl-sound").innerHTML.replace(/<[^>]*>/g, "").replace("Sound: ", ""), voices = (l) => (l ? l.other > 0 || l.mic > 0 : true);
async function make() { await el("#cl-go").onclick(); const l = sent.filter((x) => x[0] === "make_clip").at(-1)[1].levels; return l; }
const key = (k, on = {}) => Clipper.key({ key: k, target: { dataset: on }, preventDefault() {} });
beforeEach(() => { store.clear(); Sound.pick("all"); Sound.as(null); els.clear(); game(); Picks.byHand({ view: { session: { id: "g" } }, pick: { at: hl.at_ms, hear: true } }, false); });

test("a highlight's clip stays Only the game: made longer, moved, played past its old end, closed and opened again", async () => {
  pickIt(); Clipper.show(hl.start_ms, hl.end_ms); assert.equal(says(), "Only the game");
  for (let i = 0; i < 9; i++) key("ArrowRight", { h: "out" });
  Clipper.edge("out", 58e3);
  assert.deepEqual([says(), voices(Sound.levels()), state.report.clip.out], ["Only the game", false, 58e3]);
  assert.equal(voices(await make()), false);
  // To another page and back while it's made: the tool, its sound and its words.
  state.report.clip = null; Sound.as(null); Clipper.mount({ a: 0, b: 360e3, origin: 0 });
  assert.deepEqual([says(), voices(Sound.levels()), Clipper.busy()], ["Only the game", false, true]);
  // Not made after all: once more.
  Clipper.event({ id: "g", error: "no" }); assert.equal(says(), "Only the game"); assert.equal(voices(await make()), false);
});
test("opened with C while a highlight plays it's the same; on the game itself it's the replay's own sound", async () => {
  pickIt(); key("c"); assert.equal(says(), "Only the game"); assert.equal(voices(await make()), false);
  game(); key("c"); assert.equal(says(), "Everything"); assert.equal(await make(), null);
  Clipper.event({ id: "g", cancelled: true }); Sound.pick("comms"); Clipper.heard(); assert.equal(says(), "Only voice chat"); assert.deepEqual(await make(), { game: 0, other: 1, mic: 1 });
});
test("changed by hand in the clip tool, that is what it says and what goes in", async () => {
  pickIt(); Clipper.show(hl.start_ms, hl.end_ms); Sound.pick("all"); Clipper.heard(); assert.equal(says(), "Everything"); assert.equal(Picks.how("g", hl.at_ms), "all"); assert.equal(await make(), null);
  Clipper.event({ id: "g", cancelled: true }); Sound.pick("game"); Clipper.heard(); assert.equal(says(), "Only the game"); assert.equal(Picks.how("g", hl.at_ms), "game"); assert.equal(voices(await make()), false);
});
// Your team's intro in front and the celebration behind, only if you want that.
test("the game's own show goes into the clip only when the switch is on, with what the game has of it", async () => {
  const intro = { from_ms: 1e3, tunnel_ms: 4e3, flash_ms: 7500 }, box = () => el("[data-intro]"), sentNow = async () => { await make(); const { before, after } = sent.filter((x) => x[0] === "make_clip").at(-1)[1]; Clipper.event({ id: "g", cancelled: true }); return [before, after]; };
  const open = (stage, chunks) => { els.clear(); game(chunks, { stage }); Clipper.show(hl.start_ms, hl.end_ms); return box().parentElement.hidden ? null : el("span").textContent; };
  assert.equal(open(undefined), null); assert.deepEqual(await sentNow(), [null, null]);
  assert.equal(open({ intros: [intro] }), "Intro"); assert.equal(box().checked, false, "off until you want it"); assert.deepEqual(await sentNow(), [null, null]);
  box().checked = true; box().onchange(); assert.deepEqual(await sentNow(), [[1e3, 7500], null]);
  assert.equal(open({ intros: [intro], winners: [270e3, 277e3] }), "Intro and outro"); assert.equal(box().checked, true, "it stays on"); assert.deepEqual(await sentNow(), [[1e3, 7500], [268650, 277e3]]); assert.equal(sent.filter((x) => x[0] === "make_clip").at(-1)[1].toMs, hl.end_ms + 300, "his first word is on the last of it");
  // The intro's video is gone: the celebration alone. The owner's "That wins it" of December 22 had that and no switch for it. Without one too: nothing to add.
  assert.equal(open({ intros: [intro], winners: [270e3, 277e3] }, [{ ...files()[0], start_ms: 15e3 }, ...files().slice(1)]), "Outro"); assert.equal(box().disabled, false); assert.equal(box().checked, true); assert.deepEqual(await sentNow(), [null, [268650, 277e3]]);
  assert.equal(open({ intros: [intro] }, [{ ...files()[0], start_ms: 15e3 }, ...files().slice(1)]), "Your team's intro wasn't recorded"); assert.equal(box().disabled, true); assert.equal(box().checked, false); assert.deepEqual(await sentNow(), [null, null]);
  // In the clip itself: that isn't missing.
  els.clear(); game(undefined, { stage: { intros: [intro] } }); Clipper.show(500, 40e3); assert.equal(el("span").textContent, "The intro is in your clip"); assert.equal(box().disabled, true);
});
// Owner, 28 December: "I can't see a way to have the intro and outro slapped on
// top of it, like our highlights tab does". The same pieces, at both ends of the clip.
const shown = { stage: { intros: [{ from_ms: 1e3, tunnel_ms: 4e3, flash_ms: 7500 }], winners: [270e3, 277e3] } };
function pieces(more = shown, from = hl.start_ms, to = hl.end_ms) {
  const cap = (k) => { const has = new Set(["h-cap", k]), bar = { style: {} }; return { hidden: false, title: "", bar, classList: { contains: (c) => has.has(c), toggle: (c, on) => (on ? has.add(c) : has.delete(c)) }, get is() { return this.hidden ? null : has.has("off") ? "off" : "on"; } }; };
  const caps = [cap("in"), cap("out")]; globalThis.$$ = (q) => (q.includes("h-cap") ? caps : []); globalThis.$ = (q, root) => (root?.bar ? root.bar : el(q));
  els.clear(); game(undefined, more); Clipper.show(from, to); return caps;
}
const plainPage = () => { globalThis.$$ = () => []; globalThis.$ = (q) => el(q); };
test("the red pieces are at both ends of the clip: grey while they're not in it, gone where the game has none", (t) => {
  t.after(plainPage); const is = (caps) => caps.map((c) => c.is), b = () => el("[data-intro]");
  const caps = pieces(); assert.deepEqual(is(caps), ["off", "off"]); b().checked = true; b().onchange(); assert.deepEqual(is(caps), ["on", "on"]);
  // Longer, for Discord: first the outro doesn't fit, then the intro. Past a minute it can only be a file, and there both do.
  Clipper.edge("out", 74e3); assert.deepEqual(is(caps), ["on", "off"]); assert.match(caps[1].title, /doesn't fit in a Discord clip/); Clipper.edge("out", 80e3); assert.deepEqual(is(caps), ["off", "off"]); assert.match(caps[0].title, /Discord clip this long/);
  Clipper.edge("out", 82e3); assert.deepEqual([state.report.clip.out, el("#cl-go").textContent], [80e3, "Copy for Discord"], "it holds at a minute"); Clipper.edge("out", 90e3); assert.deepEqual(is(caps), ["on", "on"]); assert.equal(el("#cl-go").textContent, "Export");
  assert.deepEqual(is(pieces({ stage: { intros: shown.stage.intros } })), ["on", null], "not won"); assert.deepEqual(is(pieces({ stage: {} })), [null, null]); assert.deepEqual(is(pieces({})), [null, null]);
  assert.deepEqual(is(pieces(shown, 240e3, 280e3)), ["on", null], "all of the celebration is in the clip already"); assert.equal(el("span").textContent, "Intro");
});
test("pressed, a piece plays with the clip as it will be; anything else gives the replay its own video back", async (t) => {
  t.after(plainPage); const asked = [], log = []; let tell, say, film;
  globalThis.Film = { around: async (v, o) => (asked.push(o), { play: 6.5, all: 45, sounds: [{ look: "team" }, { look: "clip" }, { look: "won" }] }) };
  globalThis.Banner = { matches: () => 0, reel: (pic, made, o) => { tell = o.time; say = made.sounds.map((x) => x.look); film = { t: 0, v: { paused: false }, abs: () => film.t, seek: (x) => { film.t = x; log.push("film " + x); }, toggle() { film.v.paused = !film.v.paused; }, applySound() {}, destroy: () => log.push("gone") }; return film; } };
  const was = globalThis.document.createElement; globalThis.document.createElement = () => ({ remove() {} }); t.after(() => { globalThis.document.createElement = was; });
  const caps = pieces(), own = Object.assign(globalThis.footage, { seek: (abs, play) => log.push(`${abs} ${play}`), onTime: (abs) => log.push("at " + abs), toggle: () => log.push("own") }); el("#vid").after = () => {}; log.length = 0;
  await caps[0].onclick(); assert.deepEqual([asked[0].from, asked[0].to, asked[0].before, asked[0].after], [20e3, 40e3, [1e3, 7500], null], "grey: it plays, the other one stays out");
  assert.notEqual(footage, own); assert.equal(footage.v.paused, false); assert.ok(own.isPrototypeOf(footage));
  log.length = 0; film.t = 3.25; tell(3.25, 45); film.t = 16.5; tell(16.5, 45); assert.deepEqual(log, ["at 20000", "at 30000"]); assert.equal(caps[0].bar.style.width, "100%");
  footage.toggle(); assert.equal(footage.v.paused, true); footage.toggle(); assert.equal(log.includes("own"), false);
  log.length = 0; footage.seek(90e3); assert.equal(footage, own); assert.deepEqual(log, ["gone", "90000 true"]); assert.equal(caps[0].bar.style.width, 0);
  // Red, both: the outro plays from where the doors are shut.
  const b = el("[data-intro]"); b.checked = true; b.onchange(); log.length = 0; await caps[1].onclick(); assert.deepEqual([asked[1].to, asked[1].before, asked[1].after], [40300, [1e3, 7500], [268650, 277e3]]); assert.ok(log.includes("film 26.8"));
  // At its end it's back at the clip's start.
  film.t = 44.9; tell(44.9, 45); film.t = 0; film.v.paused = true; log.length = 0; tell(0, 45); await null; assert.equal(footage, own); assert.deepEqual(log.at(-1), "20000 false");
  // The clip changed, made or closed: over.
  for (const end of [() => Clipper.edge("out", 50e3), () => { el("#cl-pop").hidden = true; key("escape"); }]) { await caps[0].onclick(); assert.notEqual(footage, own); end(); assert.equal(footage, own); if (!Clipper.on()) pieces(), Object.assign(globalThis.footage, own); }
  // As the clip sounds: without the game's own sound its show is silent too.
  const last = pieces(); Sound.pick("none"); Object.assign(globalThis.footage, { onTime() {} }); el("#vid").after = () => {}; await last[0].onclick(); assert.deepEqual(say, []); Clipper.quit();
});
// Dragged by hand it ends between two milliseconds, and the app takes whole ones only.
test("a clip dragged into the celebration is sent in whole milliseconds", async () => {
  store.set("fr.clipShow", "1"); els.clear(); game(undefined, { stage: { intros: [{ from_ms: 1e3, tunnel_ms: 4e3, flash_ms: 7500 }], winners: [270e3, 277e3] } });
  Clipper.show(214000.37, 269000.37); await make(); const c = sent.filter((x) => x[0] === "make_clip").at(-1)[1]; Clipper.event({ id: "g", cancelled: true });
  assert.deepEqual([c.before, c.after, c.fromMs, c.toMs], [[1e3, 7500], [268650, 269e3], 214e3, 269e3]);
});
test("a Discord clip takes as much of the show as still looks good, and says so", () => {
  const view = { session: { stage: { intros: [{ from_ms: 1e3, tunnel_ms: 4e3, flash_ms: 7500 }], winners: [270e3, 277e3] } }, chunks: files() }, of = (s, dc) => Picks.added(view, { in: 20e3, out: 20e3 + s * 1e3 }, dc);
  store.set("fr.clipShow", "1");
  assert.deepEqual([of(30, true).ms, of(51, true).ms, of(52, true).ms, of(59, true).ms, of(60, true).ms], [14850, 14850, 6500, 6500, 0]);
  assert.equal(of(60, false).ms, 14850, "in full quality there is always room");
  // The part you clip already has the intro in it.
  assert.deepEqual(Picks.added(view, { in: 5e3, out: 40e3 }, false).before, null);
});
// The last steal of a game you win ends while the announcer already speaks before
// the red doors, in the middle of them, or in the celebration.
test("a play that ends about where the celebration starts goes on into it, and nothing comes twice", () => {
  const view = { session: { stage: { intros: [{ from_ms: 1e3, tunnel_ms: 4e3, flash_ms: 7500 }], winners: [270e3, 277e3] } }, chunks: files() }, after = (to, from = 240e3) => BestMoments.show(view, from, to).after;
  assert.deepEqual([after(258e3), after(265500)], [[268650, 277e3], [268650, 277e3]], "the doors close over it");
  assert.deepEqual([after(265501), after(268e3), after(268650)], [[265501, 277e3], [268e3, 277e3], [268650, 277e3]], "he speaks already: it goes on");
  assert.deepEqual([after(269500.4), after(272e3), after(277e3)], [[268650, 277e3], [268650, 277e3], [268650, 277e3]], "it is in the piece itself, and only the game is heard in it");
  assert.deepEqual(after(280e3), [268650, 280e3], "nothing you picked is left out");
  assert.equal(after(276e3, 266e3), null, "a piece of the celebration itself");
});
// Owner, 25 December: "he starts talking pretty much right as the action is
// ending". A highlight ends 2 s after the last of it; his first word is 2.8 s
// before the doors are shut.
test("a highlight with the celebration runs on until his first word is on the last of it", () => {
  const stage = { intros: [{ from_ms: 1e3, tunnel_ms: 4e3, flash_ms: 7500 }], winners: [270e3, 277e3] }, film = [file(0, 200), file(200, 360)];
  const of = (out, { end = out, ended = 280e3, chunks = film, won = true, dc = false, from = 230e3, outro } = {}) => { const { out: to, after, ms } = Picks.added({ session: { stage: won ? stage : { intros: stage.intros }, matches: [{ started_ms: 9e3, ended_ms: ended }] }, chunks, moments: [{ round: 0, start_ms: 230e3, end_ms: end, outro_ms: outro }] }, { in: from, out }, dc); return [to, after?.[0] ?? null, ms]; };
  store.set("fr.clipShow", "1");
  assert.deepEqual(of(250e3), [250300, 268650, 15150]); assert.deepEqual(of(250e3, { from: 240e3 }), [250300, 268650, 15150], "only its start is another one");
  assert.deepEqual(of(249e3, { end: 250e3 }), [249e3, 268650, 14850], "the end you set stays the end");
  assert.deepEqual(of(250e3, { ended: 250200 }), [250e3, 268650, 14850], "the round is over before that");
  assert.deepEqual(of(250e3, { chunks: [file(0, 250.1), file(260, 360)] }), [250e3, 268650, 14850], "the recording is");
  assert.deepEqual([of(265200), of(265201)], [[265500, 268650, 15150], [265201, 268650, 14850]], "never into what he says");
  assert.deepEqual(of(269550), [269550, 268650, 13950], "the celebration is in it: nothing to run on for");
  assert.deepEqual(of(250e3, { won: false }), [250e3, null, 6500]);
  assert.deepEqual([of(250850, { from: 200e3, dc: true }), of(250851, { from: 200e3, dc: true })], [[251150, 268650, 15150], [250851, null, 6500]], "for Discord it counts too");
  // It goes out on getting somebody up: with him behind it, it ends before that.
  const up = (out, more = {}) => of(out, { outro: 246e3, ...more });
  assert.deepEqual([up(250e3), up(250e3, { dc: true })], [[246300, 268650, 11150], [246300, 268650, 11150]]);
  assert.deepEqual(up(249e3, { end: 250e3 }), [249e3, 268650, 14850], "the end you set stays the end");
  assert.deepEqual(up(250e3, { won: false }), [250e3, null, 6500], "nobody speaks over it");
  assert.deepEqual(up(250e3, { from: 247e3 }), [250300, 268650, 15150], "it begins after that");
  store.delete("fr.clipShow"); assert.deepEqual([of(250e3), up(250e3)], [[250e3, null, 0], [250e3, null, 0]]);
});
test("a celebration that is in the clip already makes it only as much longer as it goes on", () => {
  const view = { session: { stage: { intros: [{ from_ms: 1e3, tunnel_ms: 4e3, flash_ms: 7500 }], winners: [270e3, 277e3] } }, chunks: files() }, of = (from, to, dc) => Picks.added(view, { in: from, out: to }, dc);
  store.set("fr.clipShow", "1");
  assert.deepEqual(of(240e3, 272e3, false), { before: [1e3, 7500], after: [268650, 277e3], out: 272e3, ms: 11500 });
  assert.deepEqual(of(240e3, 280e3, false), { before: [1e3, 7500], after: [268650, 280e3], out: 280e3, ms: 6500 });
  // No room for the rest of it: what is in the clip has only the game's sound all the same.
  assert.deepEqual(of(214e3, 272e3, true), { before: [1e3, 7500], after: [268650, 272e3], out: 272e3, ms: 6500 });
});
// 25 December: a friend couldn't find how to mute a clip.
test("No sound in the clip tool is that clip's: no sound goes in, and the replay has its own again after it", async () => {
  key("c"); Sound.pick("none"); Clipper.heard(); assert.equal(says(), "No sound"); assert.deepEqual(await make(), { game: 0, other: 0, mic: 0 });
  assert.equal(says(), "No sound", "while it's made"); Clipper.event({ id: "g", path: "x.mp4", copied: true }); assert.equal(state.report.clip, null); assert.equal(Sound.levels(), null);
  key("c"); assert.equal(says(), "Everything", "the next one has sound");
});
test("No sound under the replay stays while this game is open, also in a clip and in a highlight", async () => {
  Sound.pick("none"); Picks.hear(state.report); assert.equal(Sound.mode(), "none", "another round, or the page drawn again");
  key("c"); assert.equal(says(), "No sound"); assert.deepEqual(await make(), { game: 0, other: 0, mic: 0 }); Clipper.event({ id: "g", path: "x.mp4", copied: true });
  pickIt(); assert.equal(Sound.mode(), "none"); assert.equal(Picks.how("g", hl.at_ms), "game", "it isn't the highlight's own");
  Sound.pick("all"); Picks.hear(state.report); assert.equal(Sound.mode(), "all"); game(); assert.equal(Sound.levels(), null);
  assert.match(app, /quiet: prev\?\.quiet/);
});
test("in words: also for part of the voices, no sound, and what was recorded as one", () => {
  const all = ["game", "other", "mic"]; assert.equal(Sound.words([]), "Mixed sound"); assert.equal(Sound.words(all), "Everything"); assert.equal(Sound.words(all, true), "Everything");
  Sound.as("game"); assert.equal(Sound.words(all), "Only the game"); assert.equal(Sound.words(all, true), "Partly mixed", "never Only the game with voices in there");
  Sound.as(null); Sound.pick("comms"); assert.equal(Sound.words(all), "Only voice chat"); assert.equal(Sound.words(["game"]), "No sound");
  // A highlight over a piece with one mixed sound has no Comms tick to promise anything with.
  assert.ok(!Picks.apart(hl, [file(0, 30, { tracks: [] }), file(30, 100)])); assert.ok(Picks.apart(hl, files()));
});
test("the whole game's video has the sound its own choice shows", () => {
  assert.match(app, /const levels = Sound\.levels\(\);[^]{0,400}export_game", \{ id: s\.id, levels \}/);
});

test("another clip being made doesn't hold up the one being picked, and can't be cancelled from it", async () => {
  Clipper.show(hl.start_ms, hl.end_ms); state.clipping = { id: "g", p: .5, clip: { in: 20000, out: 40000 } }; // the highlight's own button
  assert.equal(Clipper.busy(), false); Clipper.edge("out", 50e3); el("#cl-x").onclick(); assert.equal(state.report.clip, null); assert.deepEqual(sent, []);
  Clipper.show(hl.start_ms, hl.end_ms); Clipper.event({ id: "g", path: "x.mp4", copied: true }); assert.ok(state.report.clip, "that one is done, this one stays open");
  await make(); assert.equal(Clipper.busy(), true); Clipper.event({ id: "g", path: "y.mp4", copied: true }); assert.equal(state.report.clip, null);
});
// Dragged or set to where the video stands, an end lies between two milliseconds.
test("however its ends are set they are whole milliseconds, and the one being made is still the one in the tool", async () => {
  const ways = { edge: () => Clipper.edge("in", 21000.4), "the other edge": () => Clipper.edge("out", 38000.6), "all of it": () => Clipper.slide(21000.4),
    I: () => key("i"), O: () => key("o"), "I far off": () => { footage.abs = () => 90000.7; key("i"); }, "O far off": () => { footage.abs = () => 150000.7; key("o"); }, arrow: () => { Clipper.edge("in", 21000.4); key("ArrowRight", { h: "in" }); },
    "I without a clip": () => { el("#cl-x").onclick(); els.clear(); key("i"); }, C: () => { el("#cl-x").onclick(); key("c"); } };
  for (const [how, set] of Object.entries(ways)) {
    els.clear(); game(); footage.abs = () => 30000.4; Clipper.show(hl.start_ms, hl.end_ms); set(); assert.ok(state.report.clip, how); const { in: a, out: z } = state.report.clip;
    assert.ok(Number.isInteger(a) && Number.isInteger(z), `${how}: ${a} to ${z}`); await make(); assert.equal(Clipper.busy(), true, how);
    const { fromMs, toMs } = sent.filter((x) => x[0] === "make_clip").at(-1)[1]; assert.deepEqual([fromMs, toMs], [a, z], how);
    sent.length = 0; el("#cl-x").onclick(); assert.deepEqual([sent.map((x) => x[0]), !!state.report.clip], [["cancel_clip"], true], how + ": the X cancels it");
    Clipper.event({ id: "g", cancelled: true }); await make(); Clipper.event({ id: "g", path: "x.mp4", copied: true }); assert.equal(state.report.clip, null, how + ": done, the tool closes");
  }
});
test("who opened the clip tool is told once when it closes: by its X, by Esc, and when the clip is made", async () => {
  let told = 0; Clipper.mount({ a: 0, b: 360e3, origin: 0, closed: () => told++ }); assert.equal(told, 0, "it wasn't open yet");
  Clipper.show(hl.start_ms, hl.end_ms); assert.equal(told, 0); el("#cl-x").onclick(); assert.equal(told, 1);
  Clipper.show(hl.start_ms, hl.end_ms); el("#cl-pop").hidden = true; key("Escape"); assert.deepEqual([told, state.report.clip], [2, null]);
  Clipper.show(hl.start_ms, hl.end_ms); await make(); assert.equal(told, 2); Clipper.event({ id: "g", path: "x.mp4", copied: true }); assert.equal(told, 3);
});
test("unsaving asks only when the video of that highlight would go for good", () => {
  const view = (gone, moments = [hl]) => ({ session: { footage_deleted: gone }, chunks: files(), moments });
  assert.equal(Picks.last(view(false), hl), false); assert.equal(Picks.last(view(true), hl), true);
  assert.equal(Picks.last(view(true, [hl, { start_ms: 60e3, end_ms: 80e3, at_ms: 7, saved: true }]), hl), false, "another saved one keeps that piece");
  assert.equal(Picks.last(view(true, [hl, { start_ms: 60e3, end_ms: 80e3, at_ms: 7 }]), hl), true); assert.equal(Picks.last(undefined, hl), false);
  assert.match(read("picks.js"), /if \(m\.saved && last\(view, m\) && !\(await askLast\(m\)\)\) return false;/);
  assert.match(read("one.js"), /Picks\.wireMarks\(host, g\.id, m, view\);/);
});
test("how big a clip gets is worked out as the app makes it", () => {
  const rs = readFileSync(new URL("../app/src/clip.rs", import.meta.url), "utf8"); assert.match(rs, /if smaller \{ bits\.max\(2 \* bits\.min\(8_000_000\)\) \} else \{ bits \}/);
  assert.deepEqual([Clipper.clipBits(3e6, true), Clipper.clipBits(12e6, true), Clipper.clipBits(3e6, false)], [6e6, 16e6, 3e6]);
});
test("small things: the speed after 4x, the keys after a click, Discord or full quality, the message's place", () => {
  const speeds = [0.5, 1, 1.5, 2], keys = cut('case "]": case "[": {', "}\n    }"), go = (key, x) => { let to = x; new Function("e", "speeds", "video", "setSpeed", `switch (e.key) { ${keys} } }`)({ key }, speeds, { playbackRate: x }, (v) => (to = v)); return to; };
  assert.deepEqual([go("]", 4), go("[", 4), go("]", 1), go("[", 1), go("[", .5), go("]", 2)], [4, 2, 1.5, .5, .5, 2]);
  assert.match(read("picks.js"), /wireSize\(root, words, run, long = \(\) => false\)/);
  assert.match(read("index.html"), /id="toast" popover="manual"/); assert.match(app, /addEventListener\("fullscreenchange", \(\) => \{\n  toastUp\(\)/);
  assert.match(read("pages.css"), /body:has\(#player, \.hl-pic\) \.toast \{ position-anchor: --picture;/); assert.doesNotMatch(read("styles.css") + read("pages.css"), /\.reel\) \.toast/);
});

// ---- the montage, made into a file like a clip (ui/montage.js) ----
// Its two buttons, as the page finds them: the second one only stops it.
function filmButtons(film) {
  const go = { dataset: { save: "montage", from: "0", to: "0" } }, stop = {}; go.nextElementSibling = stop; go.closest = () => null;
  game(); const was = [globalThis.$, globalThis.$$]; globalThis.$ = (q) => (q === "[data-save]" ? go : null); globalThis.$$ = (q) => (q === "[data-save]" ? [go] : []); state.clipping = null; said.length = 0;
  const run = Picks.wire({}, async () => { const plan = await film(); return (discord) => globalThis.invoke("make_film", { plan, discord }); });
  return { go, stop, run, back: () => { [globalThis.$, globalThis.$$] = was; } };
}
const filmed = () => sent.filter((x) => x[0] === "make_film");
test("the montage has the clips' one button: made, it says how far, and Stop is only there meanwhile", async () => {
  const page = filmButtons(async () => ({ scenes: [1] })); const { go, stop } = page;
  assert.deepEqual([go.textContent, go.disabled, stop.hidden], ["Copy for Discord", false, true]);
  await go.onclick(); assert.deepEqual(filmed(), [["make_film", { plan: { scenes: [1] }, discord: true }]]); assert.deepEqual([go.textContent, go.disabled, stop.hidden], ["Getting ready", true, false]); assert.match(Picks.filmButtons(), /hidden>Stop</);
  Clipper.event({ id: "montage", progress: .4 }); assert.equal(go.textContent, "Making clip 40%"); Clipper.event({ id: "montage", progress: .4, paused: true }); assert.equal(go.textContent, "Paused while you play");
  stop.onclick(); assert.equal(sent.at(-1)[0], "cancel_clip"); assert.equal(go.textContent, "Stopping"); Clipper.event({ id: "montage", cancelled: true }); assert.deepEqual([go.textContent, go.disabled, stop.hidden], ["Copy for Discord", false, true]);
  // As a file, from the arrow beside it.
  await page.run(false); assert.equal(filmed().at(-1)[1].discord, false); Clipper.event({ id: "montage", path: "x.mp4" }); assert.match(said.at(-1), /^Montage saved as a file\./);
  // One for Discord goes after a day (app/src/fordiscord.rs): it is never called saved.
  Clipper.event({ id: "montage", path: "x.mp4", discord: true, copied: true }); assert.match(said.at(-1), /^Montage copied\. Press Ctrl\+V in Discord\. <button[^>]*title="The copy is kept for a day">Show in folder/);
  Clipper.event({ id: "montage", path: "x.mp4", discord: true }); assert.match(said.at(-1), /^The montage couldn't be copied\. You can find it here for a day: </);
  // A clip of a game is being made: this one waits.
  state.clipping = { id: "g", p: 0, clip: { in: 0 } }; Picks.saving(); assert.deepEqual([go.textContent, go.disabled, stop.hidden], ["Making another clip", true, true]);
  page.back();
});
test("Stop before the app has started on the montage: nothing is made; and what goes wrong is said", async () => {
  let give; const a = filmButtons(() => new Promise((r) => (give = r))), run = a.go.onclick();
  a.stop.onclick(); give({}); await run; assert.equal(filmed().length, 0); assert.equal(state.clipping, null); a.back();
  // Pressed while the app looks for the games: told once more, when it can hear it.
  const was = globalThis.invoke; let started; const b = filmButtons(async () => ({})); globalThis.invoke = (c, x) => { sent.push([c, x]); return c === "make_film" ? new Promise((r) => (started = r)) : Promise.resolve(); };
  const going = b.go.onclick(); await new Promise((r) => setImmediate(r)); b.stop.onclick(); started(); await going; assert.deepEqual(sent.map((x) => x[0]), ["make_film", "cancel_clip", "cancel_clip"]);
  Clipper.event({ id: "montage", cancelled: true }); globalThis.invoke = async () => { throw "Another video is still being saved."; }; await b.go.onclick(); assert.deepEqual([said.at(-1), state.clipping], ["Another video is still being saved.", null]); globalThis.invoke = was; b.back();
});
// 26 December: one click on Export video put 2.4 GB on the drive, without a word and with no way back.
test("a whole game is exported only after a yes to its size and folder, and can be stopped", async () => {
  const part = (a, b) => app.slice(app.indexOf(a), app.indexOf(b, app.indexOf(a))), did = [], said = [], btn = (id) => ({ id, dataset: id === "export-btn" ? { id: "g1" } : {}, hidden: id !== "export-btn", disabled: false, textContent: "Export video" }), els = { "#export-btn": btn("export-btn"), "#export-stop": btn("export-stop") };
  let answer = null, html = "", info = { bytes: 2.44e9, folder: "D:\\Games & more\\exports" }, hear;
  const run = new Function("state", "$", "invoke", "ask", "toast", "Sound", "esc", "listen", `${/^const gb = .*$/m.exec(app)[0]}
    ${part("function exportLabel", "function toast(")}
    const s = { id: "g1" };
    ${part('  const exp = $("#export-btn");', "}\n// Redraws the report")}
    ${part('  listen("export"', '  listen("clip"')}`), state = {};
  run(state, (q) => els[q] || null, async (cmd, args) => { did.push([cmd, args]); if (cmd === "export_info") { if (typeof info === "string") throw info; return info; } }, async (h) => ((html = h), answer), (x) => said.push(x), { levels: () => ({ mic: 0 }) }, (x) => String(x).replace(/&/g, "&amp;"), (_, f) => (hear = (x) => f({ payload: { id: "g1", progress: 0, path: null, error: null, paused: false, note: null, cancelled: false, ...x } })));
  const [go, stop] = Object.values(els), text = () => html.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").trim();
  // No: nothing happens.
  await go.onclick(); assert.equal(text(), "Export the whole game? One video of about 2.4 GB . It goes in this folder: D:\\Games &amp; more\\exports Export Cancel"); assert.deepEqual(did.map((d) => d[0]), ["export_info"]);
  assert.deepEqual([go.textContent, go.disabled, stop.hidden, state.exporting], ["Export video", false, true, undefined]);
  // Yes: it runs, and Stop is there for as long.
  answer = "go"; await go.onclick(); assert.deepEqual(did.at(-1), ["export_game", { id: "g1", levels: { mic: 0 } }]); assert.deepEqual([go.textContent, go.disabled, stop.hidden], ["Exporting 0%", true, false]);
  hear({ progress: .43 }); assert.equal(go.textContent, "Exporting 43%"); hear({ progress: .43, paused: true }); assert.deepEqual([go.textContent, stop.hidden], ["Paused while you play", false]);
  stop.onclick(); assert.equal(did.at(-1)[0], "cancel_clip"); hear({ progress: .44 }); assert.deepEqual([go.textContent, stop.disabled], ["Stopping", true]);
  hear({ cancelled: true }); assert.deepEqual([go.textContent, go.disabled, stop.hidden, state.exporting, said], ["Export video", false, true, null, ["Export stopped. No file was made."]]);
  // To its end; and no size where it can't be told.
  info = { bytes: null, folder: "D:\\x" }; await go.onclick(); assert.match(text(), /^Export the whole game\? One video of the whole game\. It goes in this folder: D:\\x /); hear({ progress: 1, path: "D:\\x\\a.mp4" }); assert.match(said.at(-1), /^Video exported\. /); assert.deepEqual([go.textContent, stop.hidden], ["Export video", true]);
  info = "gone"; await go.onclick(); assert.deepEqual([said.at(-1), go.disabled, state.exporting], ["gone", false, null]);
  // The page is drawn again meanwhile: both are as they were.
  const game = readFileSync(new URL("../ui/game.js", import.meta.url), "utf8"); assert.match(game, /exporting\?\.id === s\.id \? "disabled" : ""\}[^\n]*id="export-stop" \$\{state\.exporting\?\.id === s\.id \? "" : "hidden"\}/);
});
