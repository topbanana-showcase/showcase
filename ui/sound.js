// How a game's footage sounds: the level of each separate track, and the
// one-click choice over them. One state for the replay, the clipper and the
// exported video, remembered between games. The main volume is only for
// listening: it changes nothing in a saved video.
const TRACKS = [["game", "Game"], ["other", "Voice chat"], ["mic", "My mic"]];
const SOUND_PICKS = [["all", "Everything", "The game, voice chat and your mic"], ["game", "Only the game", "Without voice chat and your mic"], ["comms", "Only voice chat", "Voice chat and your mic, without the game"], ["none", "No sound", "No sound here or in the clip"]];
const COMMS_NOTE = "Voice chat here is everything on your PC except the game, including music.", VOICE_NOTE = "Voice chat is what you hear from your friends, for example on Discord. Music wasn't recorded.";
// All there is where Windows couldn't give the game's sound by itself.
const WHOLE = "Everything you hear", WHOLE_NOTE = "The game, Discord and music were recorded together here. In highlights and clips this sound is off until you turn it on.";
const NOT_SPLIT = "The game and voice chat were recorded together here, so you can't pick or turn down just one of them.";

// A track can go to twice as loud as it was recorded.
const LOUDEST = 2;
// Keeps loud peaks inside full level: untouched up to 80% of it, then bent
// over smoothly. The same curve as a clip gets (`soft_limit` in tracks.rs).
function softLimit(x) { const a = Math.abs(x); return a <= 0.8 ? x : Math.sign(x) * (0.8 + 0.2 * Math.tanh((a - 0.8) / 0.2)); }

// An audio element stops at the recorded level, so from the first slider above
// that the tracks play through Web Audio: each at its own level, together
// through the limiter, then the main volume.
class Boost {
  constructor(audio) {
    const ctx = (Boost.ctx ||= new AudioContext()), gain = (v) => { const g = ctx.createGain(); g.gain.value = v; return g; };
    // The limiter's curve covers what three tracks can add up to.
    const ROOM = 8, N = 8192;
    const limit = ctx.createWaveShaper(), sum = gain(1), down = gain(1 / ROOM);
    limit.curve = Float32Array.from({ length: N + 1 }, (_, i) => softLimit(((2 * i) / N - 1) * ROOM));
    this.ctx = ctx; this.tracks = {}; this.main = gain(1); this.through = gain(1); this.past = gain(0);
    sum.connect(down).connect(limit).connect(this.through).connect(this.main).connect(ctx.destination);
    sum.connect(this.past).connect(this.main);
    this.sources = Object.entries(audio).map(([k, a]) => {
      // Web Audio only gets the sound of a file that was asked for this way.
      const src = a.getAttribute("src");
      a.crossOrigin = "anonymous"; a.volume = 1; a.muted = false;
      if (src) a.src = src;
      const s = ctx.createMediaElementSource(a);
      s.connect(this.tracks[k] = gain(0)).connect(sum);
      return s;
    });
  }
  // With nothing turned up the sound goes past the limiter.
  limited(yes) { this.through.gain.value = yes ? 1 : 0; this.past.gain.value = yes ? 0 : 1; }
  run(on) { if (on) this.ctx.resume(); else this.ctx.suspend(); }
  destroy() { for (const s of this.sources) s.disconnect(); this.main.disconnect(); this.run(false); }
}

const Sound = (() => {
  const s = { vol: 1, muted: false, t: { game: { v: 1, m: false }, other: { v: 1, m: false }, mic: { v: 1, m: false } }, onChange: null };
  try { const v = parseFloat(localStorage.getItem("fr.volume")); if (!isNaN(v)) s.vol = v; } catch {}
  try { const t = JSON.parse(localStorage.getItem("fr.tracks") || "null"); if (t) for (const [k] of TRACKS) if (t[k]) s.t[k] = { v: Number(t[k].v ?? 1), m: !!t[k].m }; } catch {}
  s.save = () => { try { localStorage.setItem("fr.volume", String(s.vol)); localStorage.setItem("fr.tracks", JSON.stringify(s.t)); } catch {} };

  const wants = (pick, k) => pick === "all" || (pick !== "none" && (pick === "game") === (k === "game"));
  const own = (k) => !s.t[k].m && s.t[k].v > 0;
  // A highlight has its own choice for as long as it plays, over the one for
  // games and without changing it: "game", "comms", or "all" with comms and your mic.
  // `extra`: what that takes that is off for games. "none" is such a choice too,
  // for a clip or for the game that is open: the next one has sound again.
  let mode = null, extra = new Set();
  const on = (k) => (mode === "none" || (mode === "game" && k !== "game") || (mode === "comms" && k === "game") ? false : own(k) || extra.has(k));
  function choose(m) {
    mode = m; extra = new Set((m === "game" || m === "all") && !own("game") ? ["game"] : []);
    if ((m === "all" || m === "comms") && !own("other") && !own("mic")) extra.add("other").add("mic");
  }
  s.mode = () => mode;
  s.as = (m) => { if (m === mode) return; choose(m); s.onChange?.(); document.querySelectorAll(".snd").forEach(paint); };
  // What a clip gets with that choice.
  s.levelsAs = (m) => { const was = [mode, extra]; choose(m); const l = s.levels(); [mode, extra] = was; return l; };
  // Comms or your mic changed by hand during a highlight: they're on for it.
  // One turned on from no sound at all is the only one.
  function touch(k) {
    if (!mode) return;
    if (mode === "none") { choose(null); for (const [t] of TRACKS) turn(t, false); return; }
    if (extra.has(k)) { for (const e of extra) turn(e, true); extra.clear(); }
    if (mode === (k === "game" ? "comms" : "game")) mode = "all";
  }
  // Turned off, a track keeps its level for when it's turned on again.
  const turn = (k, yes) => { const t = s.t[k]; t.m = !yes; if (yes && t.v === 0) t.v = 1; };
  // A track's own slider: 1, the middle, is as recorded (the mic and comms: the same level).
  s.level = (k) => (on(k) ? s.t[k].v || 1 : 0);
  // Under the sliders the mic and comms of a game are the same level: what
  // each is turned by for that is worked out in loudness.rs, for clips too.
  // Sliders kept from before that (the mic of one player at 40%) came on top in
  // every game and clip, 8 dB too quiet: once, they go to the middle. What is off
  // stays off, and what is set by hand after that is kept.
  s.even = (gains) => {
    s.gains = gains || {}; if (!Object.keys(s.gains).length) return;
    try { if (localStorage.getItem("fr.evened")) return; localStorage.setItem("fr.evened", "1"); } catch { return; }
    if (["mic", "other"].filter((k) => s.t[k].v > 0 && s.t[k].v !== 1).map((k) => (s.t[k].v = 1)).length) s.save();
  };
  // What Comms is in these files: old ones have everything but the game in it.
  s.comms = (chunks) => (chunks?.length && chunks.every((c) => c.voice_only) ? VOICE_NOTE : COMMS_NOTE);
  // Why it's silent there although the game wasn't. Nothing to say nearly always.
  s.missing = (chunks) => (chunks?.some((c) => c.sound_missing) ? "Windows didn't share the game's sound for part of this, so that part is silent." : "");
  s.plays = (k) => s.level(k) * (s.gains?.[k] ?? 1);
  // Any of them louder than recorded?
  s.loud = (have) => have.some((k) => s.plays(k) > 1);
  // The choice the tracks amount to ("all", "game", "comms", "none"), or null.
  s.picked = (have) => (!have.length ? null : have.some(on) ? SOUND_PICKS.find(([p]) => have.every((k) => on(k) === wants(p, k)))?.[0] ?? null : "none");
  // mine: for this highlight or clip only, never the choice kept for games. Also where
  // some of the game has one sound with friends and music in it: only "all" brings that in.
  s.pick = (p, mine = false) => { choose(p === "none" || mine ? p : null); if (mode && p !== "none") for (const [k] of TRACKS) if (wants(p, k) && !own(k)) extra.add(k); if (!mode) for (const [k] of TRACKS) turn(k, wants(p, k)); changed(); };
  // The sliders for a saved video; null: all in the middle. The same level is
  // put under them there (loudness.rs).
  s.levels = () => (TRACKS.every(([k]) => s.level(k) === 1) ? null : Object.fromEntries(TRACKS.map(([k]) => [k, s.level(k)])));

  function changed() { s.save(); s.onHand?.(on("other") || on("mic")); s.onChange?.(); document.querySelectorAll(".snd").forEach(paint); }
  // Puts the choice and the sliders in `el`, for the tracks there are. None:
  // it says why there's nothing to choose. Null: nothing to show at all.
  // All of it in a few words, for a clip. `mixed`: some of it has one sound
  // that can't be taken apart, so what's off here can still be in there.
  s.words = (have, mixed = false, whole = false) => {
    const yes = have.filter(on), plain = have.every((k) => s.level(k) === 1);
    if (!have.length) return !whole ? "Mixed sound" : mode === "all" ? WHOLE : "Off"; // by itself, and not because something is missing
    if (mixed) return plain ? "Everything" : "Partly mixed";
    if (!yes.length) return "No sound";
    if (yes.length === 1 && yes[0] === "game") return "Only the game";
    if (yes.length === have.length) return yes.includes("game") ? "Everything" : "Only voice chat";
    return !yes.includes("game") && have.every((k) => k === "game" || on(k)) ? "Only voice chat" : "Your mix";
  };
  // Those words on a button: "Sound: Only the game", or "No sound" by itself.
  s.label = (words) => (/sound$/i.test(words) ? `<b>${words}</b>` : `<i>Sound: </i><b>${words}</b>`);
  s.show = (el, have, note = "", whole = false, comms = COMMS_NOTE) => {
    if (!el) return;
    el.hidden = !have;
    if (!have) return;
    el._have = have; el._note = note; el._whole = whole; el._comms = comms;
    if (!el.firstChild) build(el);
    paint(el);
  };
  function build(el) {
    el.innerHTML = `<div class="seg small">${SOUND_PICKS.map(([p, l, tip]) => `<button data-p="${p}" title="${tip}">${l}</button>`).join("")}</div>
      ${TRACKS.map(([k, l]) => `<div class="mix-row" data-k="${k}"><button class="pc-btn mix-mute" title="Turn ${l.replace("My", "my").toLowerCase()} on or off"></button><span class="mix-name">${l}</span><input type="range" min="0" max="${LOUDEST}" step="0.1" aria-label="${l} volume"></div>`).join("")}
      <span class="snd-note"></span>`;
    el.querySelectorAll("[data-p]").forEach((b) => (b.onclick = () => s.pick(b.dataset.p, el._whole)));
    el.querySelectorAll(".mix-row").forEach((row) => {
      const k = row.dataset.k, sl = row.querySelector("input");
      row.querySelector("button").onclick = () => { const to = !on(k); touch(k); turn(k, to); changed(); };
      sl.oninput = () => { const v = Number(sl.value); touch(k); s.t[k] = { v, m: v === 0 }; changed(); };
      // The name shows the level while it's dragged. Let go with the mouse,
      // the keys are the player's again.
      sl.onpointerdown = () => { row._drag = true; paint(el); };
      sl.onpointerup = sl.onpointercancel = () => { row._drag = false; sl.blur(); paint(el); };
    });
  }
  function paint(el) {
    if (!el._have) return;
    const have = el._have, one = el._whole && !have.length, p = one ? (mode === "all" ? "all" : "none") : s.picked(have);
    el.classList.toggle("none", !have.length && !one);
    el.querySelectorAll("[data-p]").forEach((b) => { const all = b.dataset.p === "all"; b.hidden = one && !all && b.dataset.p !== "none"; if (all) { b.textContent = one ? WHOLE : SOUND_PICKS[0][1]; b.title = one ? "The game, Discord and music" : SOUND_PICKS[0][2]; } b.classList.toggle("active", b.dataset.p === p); b.setAttribute("aria-pressed", b.dataset.p === p); });
    el.querySelectorAll(".mix-row").forEach((row) => {
      const k = row.dataset.k, v = s.level(k), sl = row.querySelector("input");
      row.hidden = !have.includes(k);
      row.querySelector("button").innerHTML = ICON.vol(v === 0 ? 0 : v < 0.5 ? 1 : 2);
      sl.value = v; sl.style.setProperty("--v", (v / sl.max) * 100 + "%");
      sl.title = `${Math.round(v * 100)}%`;
      const name = row.querySelector(".mix-name"); name.textContent = row._drag ? sl.title : TRACKS.find(([x]) => x === k)[1]; name.title = k === "other" ? el._comms : "";
    });
    el.querySelector(".snd-note").textContent = have.length || one ? el._note : NOT_SPLIT;
  }
  return s;
})();
if (typeof module !== "undefined") module.exports = { Sound, softLimit };
