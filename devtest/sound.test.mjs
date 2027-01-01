// The sound choice as one state (ui/sound.js): node --test devtest/sound.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
const file = createRequire(import.meta.url).resolve("../ui/sound.js");
const store = new Map();
globalThis.localStorage = { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => store.set(k, v) };
globalThis.document = { querySelectorAll: () => [] };
const fresh = () => { const r = createRequire(import.meta.url); delete r.cache[file]; return r(file).Sound; };
const { softLimit } = createRequire(import.meta.url)(file);
const ALL = ["game", "other", "mic"];

test("each pick turns its tracks on and the others off", () => {
  store.clear(); const s = fresh();
  assert.equal(s.picked(ALL), "all"); assert.equal(s.levels(), null);
  s.pick("game"); assert.equal(s.picked(ALL), "game"); assert.deepEqual(s.levels(), { game: 1, other: 0, mic: 0 });
  s.pick("comms"); assert.equal(s.picked(ALL), "comms"); assert.deepEqual(s.levels(), { game: 0, other: 1, mic: 1 });
  s.pick("all"); assert.equal(s.levels(), null);
});
test("a level set by hand is there again after Game only and back", () => {
  store.clear(); const s = fresh();
  s.t.mic.v = 0.4; s.t.other.v = 0.7;
  s.pick("game"); s.pick("all");
  assert.deepEqual(s.levels(), { game: 1, other: 0.7, mic: 0.4 }); assert.equal(s.picked(ALL), "all");
  assert.deepEqual(fresh().levels(), s.levels()); // and the next time the app runs
});
test("none is picked when the tracks match none", () => {
  store.clear(); const s = fresh();
  s.t.mic.m = true; assert.equal(s.picked(ALL), null);
  assert.equal(s.picked(["game", "other"]), "all"); // recorded without a mic
  assert.equal(s.picked([]), null);
  s.t.mic = { v: 0, m: true }; s.pick("comms"); assert.equal(s.t.mic.v, 1);
});
test("a track can be louder than recorded", () => {
  store.clear(); const s = fresh();
  assert.equal(s.loud(ALL), false);
  s.t.mic.v = 1.8; assert.equal(s.loud(ALL), true); assert.equal(s.loud(["game", "other"]), false);
  assert.deepEqual(s.levels(), { game: 1, other: 1, mic: 1.8 }); assert.equal(s.picked(ALL), "all");
  s.pick("game"); assert.equal(s.loud(ALL), false);
});
test("a highlight's own choice never changes the one for games", () => {
  store.clear(); const s = fresh(), kept = () => store.get("fr.tracks");
  s.t.mic.v = 0.4; s.save(); const before = kept();
  s.as("game"); assert.equal(s.picked(ALL), "game"); assert.deepEqual(s.levels(), { game: 1, other: 0, mic: 0 });
  assert.deepEqual(s.levelsAs("all"), { game: 1, other: 1, mic: 0.4 }); assert.deepEqual(s.levelsAs(null), { game: 1, other: 1, mic: 0.4 });
  assert.equal(s.level("mic"), 0, "asking for a clip's levels changes nothing");
  s.as("all"); assert.equal(s.level("mic"), 0.4); s.as(null); assert.equal(s.picked(ALL), "all"); assert.equal(kept(), before);
  // Games without comms: a highlight can still have them, and a game heard as comms only has its sound in one.
  s.pick("game"); s.as("all"); assert.equal(s.picked(ALL), "all"); s.as(null); assert.equal(s.picked(ALL), "game");
  s.pick("comms"); s.as("game"); assert.equal(s.picked(ALL), "game"); s.as(null); assert.equal(s.picked(ALL), "comms");
  // Picked by hand during one: that's for games too, and the highlight is told.
  let told = null; s.onHand = (yes) => (told = yes); s.as("game"); s.pick("game"); assert.equal(told, false); s.pick("all"); assert.equal(told, true); assert.equal(s.picked(ALL), "all");
});
// 25 December: a friend looked for "mute" beside Everything, Game only and Comms only.
test("No sound is one of the choices, and never becomes the sound of other games", () => {
  store.clear(); const s = fresh(); s.t.mic.v = 0.4; s.save(); const before = store.get("fr.tracks");
  s.pick("none"); assert.equal(s.picked(ALL), "none"); assert.equal(s.words(ALL), "No sound"); assert.deepEqual(s.levels(), { game: 0, other: 0, mic: 0 });
  assert.equal(store.get("fr.tracks"), before); s.as(null); assert.equal(s.picked(ALL), "all"); assert.equal(s.level("mic"), 0.4);
  s.pick("none"); s.pick("game"); assert.equal(s.picked(ALL), "game"); assert.equal(s.mode(), null);
  s.pick("comms"); s.as("none"); assert.equal(s.words(ALL), "No sound", "also over Comms only"); s.as(null);
  // Each of them turned off by hand is the same.
  for (const k of ALL) s.t[k].m = true; assert.equal(s.picked(ALL), "none");
  assert.deepEqual(["No sound", "Mixed sound", "Only the game"].map(s.label), ["<b>No sound</b>", "<b>Mixed sound</b>", "<i>Sound: </i><b>Only the game</b>"]);
});
test("from No sound, one turned on by hand is the only one", () => {
  store.clear(); const s = fresh(), rows = {}, row = (k) => (rows[k] ||= { dataset: { k }, b: {}, sl: { style: { setProperty() {} } }, n: {}, querySelector: (q) => (q === "button" ? rows[k].b : q === "input" ? rows[k].sl : rows[k].n) });
  globalThis.ICON = { vol: () => "" };
  const box = { firstChild: null, classList: { toggle() {} }, querySelector: () => ({}), querySelectorAll: (q) => (q === ".mix-row" ? ALL.map(row) : []) };
  s.show(box, ALL); s.pick("none"); rows.game.b.onclick(); assert.equal(s.picked(ALL), "game"); assert.equal(s.mode(), null);
  s.pick("all"); s.pick("none"); rows.mic.sl.value = "0.5"; rows.mic.sl.oninput(); assert.deepEqual(s.levels(), { game: 0, other: 0, mic: 0.5 });
});
test("the limiter is the clip's own (tracks.rs has the same numbers)", () => {
  for (const x of [0, 0.3, -0.8]) assert.equal(softLimit(x), x);
  for (const [x, y] of [[0.9, 0.892423], [1, 0.952319], [-1.5, -0.999635], [6, 1]]) assert.ok(Math.abs(softLimit(x) - y) < 1e-5, `${x}: ${softLimit(x)}`);
});
test("the same level sits under the sliders, and never reaches the saved ones", () => {
  store.clear(); const s = fresh();
  s.even({ mic: 0.5, other: 2 }); s.t.mic.v = 0.4; s.even({ mic: 0.5, other: 2 });
  assert.equal(s.plays("mic"), 0.2); assert.equal(s.plays("other"), 2); assert.equal(s.plays("game"), 1);
  assert.equal(s.loud(ALL), true); assert.equal(s.level("other"), 1);
  assert.deepEqual(s.levels(), { game: 1, other: 1, mic: 0.4 }); // clips put it under them in loudness.rs
  s.pick("game"); assert.equal(s.plays("other"), 0); assert.equal(s.loud(ALL), false);
  s.even(undefined); s.pick("all"); assert.equal(s.plays("mic"), 0.4); // the next game has its own, or none
});
// 28 December: the owner's newest clip had the comms as the app wants them and
// the mic at 0.4 of that, from a slider saved for all games.
test("a slider from before the same level goes to the middle once, and only once", () => {
  store.clear(); store.set("fr.tracks", JSON.stringify({ game: { v: 0.6, m: false }, other: { v: 1, m: true }, mic: { v: 0.4, m: false } }));
  let s = fresh(); s.even({}); assert.equal(s.level("mic"), 0.4, "nothing is made even in this game: as it was set");
  s.even({ mic: 0.75, other: 1.3 }); assert.equal(s.plays("mic"), 0.75); assert.equal(s.level("game"), 0.6); assert.equal(s.level("other"), 0, "off stays off");
  s = fresh(); assert.equal(s.level("mic"), 1, "kept"); s.t.mic.v = 0.5; s.save(); s = fresh(); s.even({ mic: 0.75, other: 1.3 }); assert.equal(s.level("mic"), 0.5, "set by hand since: it stays");
});
test("what Comms is said to be is what the files have in it", () => {
  const s = fresh(), old = s.comms([{}]); assert.match(old, /including music/); assert.match(s.comms([{ voice_only: true }, { voice_only: true }]), /Music wasn't recorded/); assert.equal(s.comms([{ voice_only: true }, {}]), old); assert.equal(s.comms([]), old);
});
test("sound that Windows didn't give is said, and only then", () => {
  const s = fresh(); assert.equal(s.missing([{}, {}]), ""); assert.equal(s.missing(null), ""); assert.match(s.missing([{}, { sound_missing: true }]), /that part is silent/);
});
// An older Windows 10 can't give the game's sound by itself: friends and music are in it.
test("recorded as one sound with everything in it, there is all of it or nothing, and nothing until you pick it", () => {
  store.clear(); const s = fresh(), before = s.levels(), seg = SOUND.map((p) => ({ dataset: { p }, classList: { toggle(c, y) { this.on = y; } }, setAttribute() {} })), note = {};
  const box = { firstChild: {}, classList: { toggle() {} }, querySelector: () => note, querySelectorAll: (q) => (q === "[data-p]" ? seg : []) }, now = () => seg.filter((b) => !b.hidden).map((b) => [b.textContent ?? b.dataset.p, b.classList.on]);
  s.as("game"); s.show(box, [], "why", true); assert.deepEqual(now(), [["Everything you hear", false], ["none", true]]); assert.equal(note.textContent, "why"); assert.equal(s.words([], false, true), "Off");
  s.pick("all", true); s.show(box, [], "why", true); assert.deepEqual(now(), [["Everything you hear", true], ["none", false]]); assert.equal(s.mode(), "all"); assert.equal(s.words([], false, true), "Everything you hear");
  s.as(null); assert.deepEqual(s.levels(), before, "only for that clip"); assert.equal(s.words([], false, true), "Off");
  // Another recording has its four again, and one that was mixed by choice says so as ever.
  s.show(box, ALL); assert.deepEqual(now().map((x) => x[0]), ["Everything", "game", "comms", "none"]); assert.equal(s.words([]), "Mixed sound"); s.pick("all"); assert.equal(s.mode(), null);
});
const SOUND = ["all", "game", "comms", "none"];
