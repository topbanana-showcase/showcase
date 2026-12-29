// The clipper on the replay screen: pick a start and an end right on the
// timeline (ui/reel.js), which goes in close for it and back out after, then
// save that part of the game as a video. Who likes it better picks them on a
// strip under the timeline instead. Its buttons take the place of the
// player's, so nothing moves or changes size for it. The clip lives on the
// open report (state.report.clip), so redrawing keeps it.
const Clipper = (() => {
  const START = 30e3, MIN = 1e3;
  // Discord clips, as app/src/clip.rs makes them.
  const DC = { max: 60e3, bits: 156e6, audio: 128e3, mb: 19.5 };
  const EDGE = 50; // the end handle shows the clip's last frame, not the next one
  let rg = null; // { a, b, origin } of the round on screen, and closed(): told when the tool closes
  let last = null, said = ""; // its sound, in words

  const clip = () => state.report?.clip;
  const strip = () => { try { return localStorage.getItem("fr.clipStrip") === "1"; } catch { return false; } };
  const on = () => !!clip() && !!$("#cl-box"); // picked, and its strip is on screen
  const len = () => clip().out - clip().in;
  // How much of a stretch was recorded: gaps are closed up in the clip.
  const filmed = (a, b) => chunks().reduce((t, f) => t + Math.max(0, Math.min(f.end_ms, b) - Math.max(f.start_ms, a)), 0);
  const discord = () => { try { return localStorage.getItem("fr.clipDiscord") !== "0"; } catch { return true; } };
  const maxLen = () => (discord() ? DC.max : Infinity);
  const clamp = (v, lo, hi) => Math.max(lo, Math.min(hi, v));
  const lenText = (ms) => { const t = Math.round(ms / 100); return `${Math.floor(t / 600)}:${String(Math.floor(t / 10) % 60).padStart(2, "0")}.${t % 10}`; };
  const chunks = () => state.report.view.chunks.filter((c) => c.exists);
  // The one place its ends are set. The mouse and the video are between two
  // milliseconds; the app takes whole ones, and so does everything here.
  const set = (a, z) => Object.assign(clip(), { in: Math.round(a), out: Math.round(z) });
  // The clip in here is the one being made. Another one, from the highlights or
  // another game, doesn't hold this one up: only its button waits.
  const busy = () => { const x = state.clipping, c = clip(); return !!(x?.tool && c && x.id === state.report.view.session.id && x.clip.in === c.in && x.clip.out === c.out); };
  // It starts with the sound you hear: a highlight's own while one plays, or the replay's.
  // Where friends and music can't be taken out, it has none until you pick it.
  const oneSound = () => chunks().some((c) => c.whole_sound);
  const fresh = (c) => { state.report.clip = { view: null, as: Picks.now(state.report) ?? (oneSound() ? "game" : null) }; set(c.in, c.out); Picks.hear(state.report); };

  function mount(range) {
    rg = range; last = null;
    const can = !state.report.view.live && chunks().length > 0;
    const b = $("#b-clip"); b.hidden = !can; b.onclick = toggle;
    // A clip being made comes back with its page, and its sound.
    const x = state.clipping;
    if (!clip() && x?.tool && x.id === state.report.view.session.id) state.report.clip = { ...x.clip, view: null };
    const c = clip();
    // Another round picked: the clip stays only if it's in it.
    if (c && (!can || c.in < rg.a || c.out > rg.b)) state.report.clip = null;
    if (clip()) open(); else shut();
    Picks.hear(state.report);
  }

  // ---- opening and closing ----
  function toggle() {
    if (busy()) return; // Cancel is the way out of that
    if (clip()) { shut(); return; }
    const t = footage.abs() ?? rg.origin, l = Math.min(START, rg.b - rg.a), m = strip() ? null : inside(state.report.view.moments, t);
    // On the timeline: the highlight you're in, or what's around you.
    if (m) fresh(whole(m));
    else { fresh({ in: 0, out: 0 }); place(strip() ? t : t - l / 2, l); }
    open(); reveal();
  }
  // The highlight at a time; one just over still counts.
  const inside = (list, t) => (list || []).find((m) => t >= m.start_ms - 1500 && t <= m.end_ms + 1500);
  const whole = (m) => { const a = clamp(m.start_ms, rg.a, rg.b - MIN); return { in: a, out: clamp(m.end_ms, a + MIN, Math.min(rg.b, a + maxLen())), view: null }; };
  // Another way to clip chosen: what's picked stays picked.
  function pick(on) { try { localStorage.setItem("fr.clipStrip", on ? "1" : "0"); } catch {} Reel.unclip(); if (clip()) { clip().view = null; open(); } }
  // A suggested moment: its part of the game, picked and playing.
  function show(from, to) {
    if (!rg || $("#b-clip").hidden) return;
    if (busy()) { footage.seek(from, true); return; } // just watch it
    fresh(whole({ start_ms: from, end_ms: to }));
    open(); reveal(); footage.seek(clip().in, true);
  }
  function shut() {
    const had = !!clip(); if (state.report) state.report.clip = null;
    if (had) Picks.hear(state.report);
    const p = $("#clipper"); if (p) { p.hidden = true; p.innerHTML = ""; }
    $("#b-clip")?.classList.remove("on"); $(".replay")?.classList.remove("clipping");
    Reel.unclip(); Picks.saving(); if (had) rg.closed?.();
  }
  function open() {
    const p = $("#clipper");
    p.hidden = false; $("#b-clip").classList.add("on"); $(".replay").classList.add("clipping");
    p.innerHTML = `<svg class="cl-lens" viewBox="0 0 100 10" preserveAspectRatio="none" aria-hidden="true"><polygon id="cl-lens"/></svg>
      <div class="cl-strip" id="cl-strip"><div id="cl-marks"></div>
        <div class="cl-box" id="cl-box"><span class="cl-h in" data-h="in" tabindex="0" role="slider" aria-label="Start of the clip" title="Drag to set the start (or press I)"></span><span class="cl-h out" data-h="out" tabindex="0" role="slider" aria-label="End of the clip" title="Drag to set the end (or press O)"></span></div>
        <div class="cl-head" id="cl-head"></div></div>
      <div class="cl-row"><button class="pc-btn" id="cl-play" title="Play or pause (Space)">${footage.v.paused ? ICON.play : ICON.pause}</button>
        <span class="cl-time"><b class="cl-len" id="cl-len"></b><span class="cl-max" id="cl-max"></span></span>
        <div class="cl-for" role="group" aria-label="How big the file gets"><button data-dc="1"><b>Fits on Discord</b><small></small></button><button data-dc="0"><b>Full quality</b><small></small></button></div>${Picks.showBox()}<span class="spacer"></span>
        <span class="menu-wrap"><button class="pc-btn pc-snd" id="cl-sound" title="What the clip will sound like"></button><div class="cl-pop" id="cl-pop" hidden><div class="snd" id="cl-snd"></div></div></span>
        <button class="btn ghost" id="cl-x">Cancel</button><button class="btn primary" id="cl-go"></button></div>`;
    for (const b of $$(".cl-for button", p)) b.onclick = (e) => {
      if (e.detail) b.blur(); // clicked with the mouse, Space goes back to playing the video
      try { localStorage.setItem("fr.clipDiscord", b.dataset.dc); } catch {}
      const c = clip(); if (len() > maxLen()) set(c.in, c.in + maxLen());
      settle(); Picks.saving(); // the highlights' own button says the same
    };
    $("#cl-play").onclick = () => footage.toggle();
    $("#cl-sound").onclick = (e) => { e.stopPropagation(); $("#cl-pop").hidden = !$("#cl-pop").hidden; };
    $("#cl-pop").onclick = (e) => e.stopPropagation();
    $("#cl-strip").onpointerdown = drag;
    $("#cl-x").onclick = () => { if (!busy()) { shut(); return; } state.clipping.stopping = true; progress(); invoke("cancel_clip").catch(() => {}); };
    $("#cl-go").onclick = make;
    Picks.wireShow(p, state.report.view, clip);
    p.classList.toggle("on-reel", !strip());
    if (!clip().view) frame(); else if (strip()) marks();
    paint(); progress();
  }
  // The whole tool in view, and the picture above it. Opened with both there,
  // as from the button it takes the place of, the page stays where it is.
  function reveal() {
    if (document.fullscreenElement) return;
    const m = $("main"), box = m.getBoundingClientRect();
    const dy = scrollBy($("#player").getBoundingClientRect(), $("#hud").getBoundingClientRect(), box.top, box.bottom);
    if (dy) m.scrollTo({ top: m.scrollTop + dy, behavior: Motion.off() ? "auto" : "smooth" });
  }
  // How far to scroll so the tool `t` ends inside the window (`top` to
  // `bottom`), then, with room left, so the picture `v` over it shows: not for
  // a tenth of it or less.
  function scrollBy(v, t, top, bottom) {
    const down = t.bottom - bottom;
    if (down > 4) return down; // less is only its own bottom edge
    return top - v.top <= (v.bottom - v.top) / 10 ? 0 : Math.max(v.top - top, down);
  }

  // ---- the clip and the strip around it ----
  function place(start, l) { const a = clamp(start, rg.a, rg.b - l); set(a, a + l); frame(); }
  function frame() {
    const c = clip();
    c.view = strip() ? around(c, rg) : near(c, rg);
    if (!strip()) Reel.clip(c.view); else if ($("#cl-marks")) marks();
  }
  // How close the timeline goes in: enough to drag an edge, with what was going
  // on before and after still there to see.
  function near(c, { a, b }) {
    const l = c.out - c.in, w = Math.min(b - a, Math.max(60e3, l * 6)), s = clamp((c.in + c.out) / 2 - w / 2, a, b - w);
    return [s, s + w];
  }
  // Is a clip a good size to drag, in what you see of the timeline?
  const fits = (c, [s, e]) => c.in >= s && c.out <= e && c.out - c.in <= (e - s) * .8 && c.out - c.in >= (e - s) * .06;
  // After a change: the strip always comes along, the timeline stays as it is
  // for as long as the clip can be seen and dragged there.
  function settle() { if (strip() || !fits(clip(), Reel.seen)) frame(); paint(); }
  // The piece of the round the strip shows: the clip lies right under its own
  // place on the timeline, as long as there's room either side to drag it longer.
  function around(c, { a, b }) {
    const l = c.out - c.in, w = Math.min(b - a, Math.max(100e3, l * 1.7)), room = w / 10, mid = (c.in + c.out) / 2;
    const s = clamp(mid - ((mid - a) / (b - a)) * w, c.out + Math.min(room, b - c.out) - w, c.in - Math.min(room, c.in - a));
    return [s, s + w];
  }
  const X = (t) => { const [s, e] = clip().view; return ((t - s) / (e - s)) * 100; };
  function marks() {
    const [s, e] = clip().view, w = e - s;
    const step = [5e3, 10e3, 15e3, 30e3, 60e3, 120e3, 300e3].find((x) => w / x <= 11) || 600e3;
    let h = "";
    for (let t = rg.origin + Math.ceil((s - rg.origin) / step) * step; t < e; t += step) if (X(t) > 3 && X(t) < 97) h += `<span class="cl-tick" style="left:${X(t)}%">${clock(t - rg.origin)}</span>`;
    let from = s;
    for (const f of [...chunks(), { start_ms: e, end_ms: e }]) {
      if (f.start_ms - from > 1000 && from < e) h += `<span class="cl-gap" title="Not recorded" style="left:${X(from)}%;width:${X(Math.min(e, f.start_ms)) - X(from)}%"></span>`;
      from = Math.max(from, f.end_ms);
    }
    for (const m of state.report.view.session.matches) for (const ev of m.events || []) {
      if (ev.t_ms < s || ev.t_ms > e || gone(ev) || ev.status === "inferred") continue;
      const at = `left:${X(ev.t_ms)}%`;
      if (ev.kind === "elim" || ev.kind === "death") h += `<span class="cl-ev ti ${ev.kind}" style="${at};color:${teamRgb(duel() ? (ev.kind === "elim" ? "blue" : "red") : ev.team)}"></span>`;
      else if (ev.kind === "revive" || ev.kind === "assist") h += `<span class="cl-ev dot" style="${at};background:${ev.kind === "revive" ? teamRgb("blue") : "var(--assist)"}"></span>`;
    }
    $("#cl-marks").innerHTML = h;
  }
  // A file's bits per second in a clip: one made smaller gets more (`own_bits` in clip.rs).
  const clipBits = (bits, smaller) => (smaller ? Math.max(bits, 2 * Math.min(bits, 8e6)) : bits);
  function quality(dc) {
    const c = clip(), s = Math.max(0.1, (filmed(c.in, c.out) + Picks.added(state.report.view, c, dc).ms) / 1000), saved = state.report.view.session.chunks || [];
    // The clip gets the most that one of its files has.
    const own = chunks().filter((f) => f.end_ms > c.in && f.start_ms < c.out && f.bytes).map((f) => clipBits((f.bytes * 8000) / (f.end_ms - f.start_ms), !!saved.find((x) => x.file === f.file)?.shrunk));
    const rate = own.length ? Math.max(...own) : 16e6;
    if (!dc) return { label: "Full quality", w: 100, col: "elim", mb: (rate * s) / 8e6 };
    const bits = DC.bits / s - DC.audio;
    if (bits >= rate) return { label: "Same as recording", w: 100, col: "elim", mb: Math.min(DC.mb, (rate * s) / 8e6) };
    // Bigger recordings than 1080p spread the same bits thinner.
    const v = footage.v, thin = Math.max(1, (v.videoWidth * v.videoHeight) / (1920 * 1080) || 1) * s;
    const [label, col] = thin <= 30 ? ["Sharp", "elim"] : thin <= 45 ? ["Good", "bookmark"] : ["Softer", "inferred"];
    return { label, col, mb: DC.mb, w: clamp(100 * Math.sqrt(bits / rate), 15, 100) };
  }
  function paint() {
    const c = clip(), dc = discord(), atMax = dc && len() >= DC.max - EDGE;
    const box = $("#cl-box"); box.style.left = X(c.in) + "%"; box.style.width = X(c.out) - X(c.in) + "%"; box.style.setProperty("--l", X(c.in)); box.style.setProperty("--r", 100 - X(c.out));
    $("#cl-len").textContent = lenText(filmed(c.in, c.out)); $("#cl-len").classList.toggle("max", atMax);
    $("#cl-max").textContent = !dc ? "" : atMax ? "the longest Discord clip" : "of 1:00 max";
    for (const b of $$(".cl-for button")) {
      const to = b.dataset.dc === "1", q = quality(to), mb = `${q.mb < 100 ? q.mb.toFixed(q.mb < 10 ? 1 : 0) : Math.round(q.mb)} MB`;
      b.setAttribute("aria-pressed", to === dc); $("small", b).innerHTML = to ? `${mb}, ${{ Sharp: "sharp", Good: "good", Softer: "a bit softer" }[q.label] || "like the recording"}` : `${mb}${q.mb > DC.mb ? "<i>, too big for Discord</i>" : ""}`;
    }
    for (const h of ["in", "out"]) for (const el of $$(`.cl-h.${h}, .rl-h.${h}`)) {
      const sec = (t) => Math.round((t - rg.origin) / 1000);
      for (const [k, v] of [["min", sec(rg.a)], ["max", sec(rg.b)], ["now", sec(c[h])], ["text", clock(c[h] - rg.origin)]]) el.setAttribute("aria-value" + k, v);
    }
    $("#clipper [data-intro]")?._say?.(); sound(); Reel.dirty(); head(footage?.abs()); if (!state.clipping) label();
  }
  // What the clip will sound like: the replay's own choice, for the tracks of
  // the footage it covers.
  function sound() {
    const c = clip(), under = chunks().filter((f) => f.end_ms > c.in && f.start_ms < c.out), split = under.filter((f) => f.tracks?.length);
    const have = TRACKS.map(([k]) => k).filter((k) => split.some((f) => f.tracks.some(([t]) => t === k)));
    const one = under.filter((f) => f.whole_sound).length, mixed = split.length + one < under.length;
    Sound.show($("#cl-snd"), under.length ? have : null, one ? (have.length ? "Part of this clip was recorded as one sound, with Discord and music. It's only heard with Everything." : WHOLE_NOTE) : mixed ? "Part of this clip has one mixed sound, and keeps it whole." : Sound.missing(under) || Sound.comms(under), oneSound(), Sound.comms(under));
    // Which sounds go in is there to read, not only behind the button. For a
    // clip being made it's what went in.
    const b = $("#cl-sound"); if (!b) return;
    said = busy() ? state.clipping.clip.says : under.length ? Sound.words(have, mixed, one > 0) : "Sound"; const html = `${ICON.vol(said === "No sound" ? 0 : 2)}<span>${Sound.label(said)}</span>`;
    if (b._html !== html) { b._html = html; b.innerHTML = html; }
  }
  const heard = () => { if (on()) sound(); };
  // From the piece's place on the timeline (0 to 1) down to the strip.
  function lens(s, e) { $("#cl-lens")?.setAttribute("points", `${s * 100},0 ${e * 100},0 100,10 0,10`); }
  function setEdge(which, t) {
    const c = clip();
    if (which === "in") set(clamp(t, Math.max(rg.a, c.out - maxLen()), c.out - MIN), c.out);
    else set(c.in, clamp(t, c.in + MIN, Math.min(rg.b, c.in + maxLen())));
  }

  // Dragged on the timeline: an edge, or all of it. The picture to show then.
  function edge(h, t) { setEdge(h, t); paint(); return h === "in" ? clip().in : clip().out - EDGE; }
  function move(t) { const l = len(), a = clamp(t, rg.a, rg.b - l); set(a, a + l); return clip().in; }
  function slide(t) { move(t); paint(); return clip().in; }

  // ---- mouse ----
  function drag(ev) {
    if (ev.button !== 0 || busy()) return;
    ev.preventDefault();
    const st = $("#cl-strip"), rc = st.getBoundingClientRect(), c = clip(), [s, e] = c.view;
    const at = (x) => s + ((x.clientX - rc.left) / rc.width) * (e - s);
    const h = ev.target.closest(".cl-h")?.dataset.h, box = !h && ev.target.closest(".cl-box");
    const t0 = at(ev), grab = h ? c[h] - t0 : c.in - t0, playing = !footage.v.paused;
    let moved = false;
    st.setPointerCapture(ev.pointerId);
    st.onpointermove = (x) => {
      if (!moved && Math.abs(x.clientX - ev.clientX) < 3) return;
      if (!moved && (h || box)) footage.v.pause();
      moved = true;
      if (h) { setEdge(h, at(x) + grab); Reel.pull(h === "in" ? c.in : c.out - EDGE, true); }
      else if (box) Reel.pull(move(at(x) + grab), true);
      else return;
      paint();
    };
    st.onpointerup = st.onpointercancel = () => {
      st.onpointermove = st.onpointerup = st.onpointercancel = null;
      Reel.pull(null);
      if (moved && (h || box)) { frame(); paint(); } else if (!h) footage.seek(t0, playing);
    };
  }
  // A click on the big timeline moves the clip there, centred on it.
  function moveTo(t) {
    if (busy()) { footage.seek(t); return; }
    const l = len(); place(t - l / 2, l); paint(); footage.seek(clip().in, !footage.v.paused);
  }

  // ---- keys: C clip, I start here, O end here, Esc close ----
  function key(e) {
    if (e.ctrlKey || e.metaKey || e.altKey || !rg) return false;
    const k = e.key.toLowerCase();
    if (k === "c") { if (!$("#b-clip").hidden && !busy()) toggle(); return true; }
    if (busy()) return false;
    // I or O without a clip: one starts or ends right here.
    if (!on() && !strip() && (k === "i" || k === "o") && !$("#b-clip").hidden) {
      const t = footage.abs(), l = Math.min(START, rg.b - rg.a); if (t == null) return true;
      fresh({ in: 0, out: 0 }); place(k === "i" ? t : t - l, l); open(); reveal(); return true;
    }
    if (!on()) return false;
    const c = clip(), h = e.target.dataset?.h;
    // The sound choices first, if they are open: the clip under them stays.
    if (k === "escape") { const pop = $("#cl-pop"); if (pop && !pop.hidden) pop.hidden = true; else shut(); return true; }
    if (h && (k === "arrowleft" || k === "arrowright")) {
      e.preventDefault(); setEdge(h, c[h] + (k === "arrowright" ? 1 : -1) * (e.shiftKey ? 1000 : 100));
      if (!strip()) settle(); else if (c.in < c.view[0] || c.out > c.view[1]) frame();
      Reel.pull(h === "in" ? c.in : c.out - EDGE); paint(); return true;
    }
    if (k !== "i" && k !== "o") return false;
    const t = footage.abs(); if (t == null) return true;
    // Past the other end, or too far from it: the clip moves, same length.
    const l = len(), far = k === "i" ? c.out - t : t - c.in;
    if (far < MIN || far > maxLen()) place(k === "i" ? t : t - l, l);
    else { set(k === "i" ? t : c.in, k === "i" ? c.out : t); settle(); }
    paint(); return true;
  }

  function head(abs) {
    const x = abs == null ? -1 : X(abs), hd = $("#cl-head");
    hd.hidden = x < 0 || x > 100; hd.style.left = x + "%";
  }
  // Called as the video plays. Playing over the end goes back to the start;
  // jumping past it doesn't, so the rest of the game can still be watched.
  function playhead(abs) {
    if (!on()) return;
    const c = clip();
    head(abs);
    if (!footage.v.paused && !footage.v.seeking && last != null && last < c.out && abs >= c.out && (abs - last < 1000 || footage.on)) { last = null; footage.seek(c.in, true); return; }
    last = abs;
  }

  // The video ended with the clip.
  function over() { if (on() && last != null && last < clip().out && clip().out - last < 1000) { last = null; footage.seek(clip().in, true); } }

  // ---- saving ----
  function label() {
    const c = clip(), some = filmed(c.in, c.out) >= MIN / 2;
    $("#cl-go").disabled = !some;
    $("#cl-go").textContent = !some ? "Not recorded" : discord() ? "Copy for Discord" : "Save clip";
  }
  const making = (x) => (x.stopping ? "Stopping" : x.paused ? "Paused while you play" : x.p > 0 ? `Making clip ${Math.round(x.p * 100)}%` : "Getting ready");
  function progress() {
    Picks.saving();
    const go = $("#cl-go"); if (!go) return;
    const x = state.clipping, mine = busy();
    go.disabled = !!x; $("#clipper").classList.toggle("busy", mine);
    // Windows takes a few seconds to start the video encoder, and can't be
    // interrupted while it does.
    if (x) go.textContent = mine ? making(x) : "Making another clip"; else { label(); sound(); }
    $("#cl-x").disabled = mine && !!x.stopping;
  }
  async function make() {
    if (state.clipping) return;
    const c = clip(), id = state.report.view.session.id, { before, after, out } = Picks.added(state.report.view, c);
    state.clipping = { id, p: 0, tool: true, clip: { in: c.in, out: c.out, as: c.as, says: said } }; footage.v.pause(); progress();
    try { await invoke("make_clip", { id, fromMs: c.in, toMs: out, before, after, discord: discord(), levels: Sound.levels(), everything: Sound.mode() === "all" }); }
    catch (e) { state.clipping = null; progress(); toast(esc(e)); }
  }
  // "clip" events from the app.
  function event(ev) {
    const done = ev.path != null || ev.error != null || ev.cancelled, mine = busy();
    state.clipping = done ? null : { ...state.clipping, id: ev.id, p: ev.progress, paused: ev.paused };
    progress();
    // Done: the timeline goes back out to where it was. Not for a clip that was
    // made somewhere else: the one being picked here stays.
    if (ev.path && !strip() && mine) shut();
    if (ev.path) {
      toast(`${ev.copied ? "Clip copied. Press Ctrl+V in Discord." : ev.discord ? "The clip couldn't be copied. For a day it's in this folder:" : "Clip saved."} <button class="btn small primary" id="clip-show"${ev.discord ? ` title="It's there for a day"` : ""}>Show in folder</button>`, 15000);
      const b = $("#clip-show"); if (b) b.onclick = () => invoke("reveal_file", { path: ev.path });
    } else if (ev.error) toast(`Couldn't make the clip: ${esc(ev.error)}`, 10000);
  }
  return { mount, show, on, busy, heard, clipBits, moveTo, key, playhead, lens, event, scrollBy, around, making, strip, pick, near, fits, inside, edge, slide, settle, over };
})();
if (typeof module !== "undefined") module.exports = { Clipper };
