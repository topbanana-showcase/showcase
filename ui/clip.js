// The clipper on the replay screen: pick a start and an end right on the
// timeline (ui/reel.js), which goes in close for it and back out after, then
// save that part of the game as a video. Its buttons take the place of the
// player's; the video only gets smaller where the window has no room for it.
// The clip lives on the open report (state.report.clip), so redrawing keeps it.
const Clipper = (() => {
  const START = 30e3, MIN = 1e3;
  // Discord clips, as app/src/clip.rs makes them.
  const DC = { max: 60e3, bits: 156e6, audio: 128e3, mb: 19.5 };
  const STOP = 3000;
  const EDGE = 50; // the end handle shows the clip's last frame, not the next one
  let rg = null; // { a, b, origin } of the round on screen, and closed(): told when the tool closes
  let last = null, said = ""; // its sound, in words
  let went = null; // { page, from, to }: how far the page moved up for the tool

  const clip = () => state.report?.clip;
  const on = () => !!clip() && !!$("#cl-go"); // picked, and its buttons are on screen
  const len = () => clip().out - clip().in;
  // How much of a stretch was recorded: gaps are closed up in the clip.
  const filmed = (a, b) => chunks().reduce((t, f) => t + Math.max(0, Math.min(f.end_ms, b) - Math.max(f.start_ms, a)), 0);
  const long = () => len() > DC.max + EDGE; // for Discord: then it can only be a file
  const clamp = (v, lo, hi) => Math.max(lo, Math.min(hi, v));
  const lenText = (ms) => { const t = Math.round(ms / 100); return `${Math.floor(t / 600)}:${String(Math.floor(t / 10) % 60).padStart(2, "0")}.${t % 10}`; };
  const chunks = () => state.report.view.chunks.filter((c) => c.exists);
  // The one place its ends are set. The mouse and the video are between two
  // milliseconds; the app takes whole ones, and so does everything here.
  const set = (a, z) => { quit(); return Object.assign(clip(), { in: Math.round(a), out: Math.round(z) }); };
  // The clip in here is the one being made. Another one, from the highlights or
  // another game, doesn't hold this one up: only its button waits.
  const busy = () => { const x = state.clipping, c = clip(); return !!(x?.tool && c && x.id === state.report.view.session.id && x.clip.in === c.in && x.clip.out === c.out); };
  // It starts with the sound you hear: a highlight's own while one plays, or the replay's.
  // Where friends and music can't be taken out, it has none until you pick it.
  const oneSound = () => chunks().some((c) => c.whole_sound);
  const fresh = (c) => { state.report.clip = { view: null, as: Picks.now(state.report) ?? (oneSound() ? "game" : null) }; set(c.in, c.out); Picks.hear(state.report); };

  function mount(range) {
    quit(); rg = range; last = null;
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
    const t = footage.abs() ?? rg.origin, l = Math.min(START, rg.b - rg.a), m = inside(state.report.view.moments, t);
    // The highlight you're in, or what's around you.
    if (m) fresh(whole(m));
    else { fresh({ in: 0, out: 0 }); place(t - l / 2, l); }
    open(); reveal();
  }
  // The highlight at a time; one just over still counts.
  const inside = (list, t) => (list || []).find((m) => t >= m.start_ms - 1500 && t <= m.end_ms + 1500);
  const whole = (m) => { const a = clamp(m.start_ms, rg.a, rg.b - MIN); return { in: a, out: clamp(m.end_ms, a + MIN, Math.min(rg.b, a + DC.max)), view: null }; };
  // A suggested moment: its part of the game, picked and playing.
  function show(from, to) {
    if (!rg || $("#b-clip").hidden) return;
    if (busy()) { footage.seek(from, true); return; } // just watch it
    fresh(whole({ start_ms: from, end_ms: to }));
    open(); reveal(); footage.seek(clip().in, true);
  }
  function shut() {
    quit(); const had = !!clip(); if (state.report) state.report.clip = null;
    if (had) Picks.hear(state.report);
    const p = $("#clipper"); clear(); if (p) { p.hidden = true; p.innerHTML = ""; }
    $(".replay")?.classList.remove("clipping");
    Reel.unclip(); Picks.saving(); settled(); if (had) rg.closed?.();
  }
  function open() {
    const p = $("#clipper"); clear();
    p.hidden = false; $(".replay").classList.add("clipping");
    p.innerHTML = `<div class="cl-row"><button class="pc-btn" id="cl-play" title="Play or pause (Space)">${footage.v.paused ? ICON.play : ICON.pause}</button>
        <span class="cl-time"><b class="cl-len" id="cl-len"></b><span class="cl-max" id="cl-max"></span></span>
        ${Picks.showBox(true)}<span class="spacer"></span>
        <span class="menu-wrap"><button class="pc-btn pc-snd" id="cl-sound" title="What the clip will sound like"></button><div class="cl-pop" id="cl-pop" hidden><div class="snd" id="cl-snd"></div></div></span>
        <button class="btn ghost" id="cl-x">Cancel</button><span class="cp"><button class="btn primary" id="cl-go"></button>${Picks.sizeBtn()}</span></div>`;
    Picks.wireSize(p, (dc) => big(dc, clip()), make, long);
    $("#cl-play").onclick = () => footage.toggle();
    $("#cl-sound").onclick = (e) => { e.stopPropagation(); $("#cl-pop").hidden = !$("#cl-pop").hidden; };
    $("#cl-pop").onclick = (e) => e.stopPropagation();
    $("#cl-x").onclick = () => { if (!busy()) { shut(); return; } state.clipping.stopping = true; progress(); invoke("cancel_clip").catch(() => {}); };
    $("#cl-go").onclick = () => make(!long());
    Picks.wireShow(p, state.report.view, clip, true);
    for (const b of $$(".rl-sel .h-cap")) b.onclick = (e) => { if (e?.detail) b.blur(); return watch(isIn(b)); };
    seat();
    if (!clip().view) frame();
    paint(); progress();
  }
  // "Whenever we go into trim, all of the settings and everything to stay in the same location"
  // (the owner, 2026-12-30): a highlight has them beside its video, and there they stay, each on
  // the one it stands for. Without that place (a whole game, full screen) they have a row of their own.
  function seat() {
    const [row] = $$("#clipper .cl-row"), card = document.fullscreenElement ? null : $(".replay.clipping #h-do"); if (!row) return;
    const at = (q) => $(`.replay ${q}`), [time, show, snd, x, cp] = ["#cl-len", "#clip-show-box", "#cl-sound", "#cl-x", "#cl-go"].map(at), of = (e, q) => e.closest(q), l = [of(time, ".cl-time"), show, $(".spacer", row), of(snd, ".menu-wrap"), x, of(cp, ".cp")];
    $(".replay").classList.toggle("carded", !!card); for (const e of l) e.classList.add("cl-set");
    if (!card) { row.append(...l); return; }
    card.before(l[0]); $(".se", card).append(show); $("#snd-box").after(l[3]); $("#b-clip").after(x); $(".cp:not(:has(#cl-go))", card).after(l[5]);
    for (const b of $$(":is(.sv, .mk button)", card)) { b.disabled = true; b.title = "You can use this again when you're done trimming"; }
  }
  // Those of them that stand elsewhere go with the tool.
  const clear = () => { for (const e of $$(".carded .cl-set")) e.remove(); $(".replay")?.classList.remove("carded"); };
  // The whole tool in view, and the picture above it. Opened with both there,
  // as from the button it takes the place of, the page stays where it is.
  function reveal() {
    if (document.fullscreenElement) return;
    Reel.again(); // as high as it is with the tool on it
    const m = $("main"), box = m.getBoundingClientRect();
    const dy = scrollBy($("#player").getBoundingClientRect(), $("#reel").getBoundingClientRect(), box.top, box.bottom);
    if (!dy) return;
    went = { page: location.hash, from: went?.page === location.hash ? went.from : m.scrollTop, to: m.scrollTop + dy };
    m.scrollTo({ top: went.to, behavior: Motion.off() ? "auto" : "smooth" });
  }
  // Closed: the page goes back to where it was, unless you scrolled on yourself. At once:
  // it may be drawn again right after this, which keeps where it stands.
  function settled() {
    const w = went, m = $("main"); went = null; if (!w || !m || w.page !== location.hash || document.fullscreenElement) return;
    if (m.scrollTop >= Math.min(w.from, w.to) - 4 && m.scrollTop <= Math.max(w.from, w.to) + 4) m.scrollTop = w.from;
  }
  // How far to scroll so the tool `t` ends inside the window (`top` to
  // `bottom`), then, with room left, so the picture `v` over it shows: not for
  // a tenth of it or less.
  function scrollBy(v, t, top, bottom) {
    const down = t.bottom - bottom;
    if (down > 4) return down; // less is only its own bottom edge
    return top - v.top <= (v.bottom - v.top) / 10 ? 0 : Math.max(v.top - top, down);
  }

  // ---- the clip and the timeline around it ----
  function place(start, l) { const a = clamp(start, rg.a, rg.b - l); set(a, a + l); frame(); }
  function frame() { const c = clip(); c.view = near(c, rg); Reel.clip(c.view); }
  // How close the timeline goes in: enough to drag an edge, with what was going
  // on before and after still there to see.
  function near(c, { a, b }) {
    const l = c.out - c.in, w = Math.min(b - a, Math.max(60e3, l * 6)), s = clamp((c.in + c.out) / 2 - w / 2, a, b - w);
    return [s, s + w];
  }
  // Is a clip a good size to drag, in what you see of the timeline?
  const fits = (c, [s, e]) => c.in >= s && c.out <= e && c.out - c.in <= (e - s) * .8 && c.out - c.in >= (e - s) * .06;
  // After a change the timeline stays as it is for as long as the clip can be
  // seen and dragged there.
  function settle() { quit(); if (!fits(clip(), Reel.seen)) frame(); paint(); }
  // A file's bits per second in a clip: one made smaller gets more (`own_bits` in clip.rs).
  const clipBits = (bits, smaller) => (smaller ? Math.max(bits, 2 * Math.min(bits, 8e6)) : bits);
  function quality(dc, c) {
    const s = Math.max(0.1, (filmed(c.in, c.out) + Picks.added(state.report.view, c, dc).ms) / 1000), saved = state.report.view.session.chunks || [];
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
  // The same in words, for the choice at the button.
  function big(dc, c) {
    const q = quality(dc, c), mb = `${q.mb < 100 ? q.mb.toFixed(q.mb < 10 ? 1 : 0) : Math.round(q.mb)} MB`;
    return `${mb}, ${!dc ? "full quality" : q.label === "Softer" ? "a bit softer" : "paste it in any chat"}`;
  }
  function paint() {
    const c = clip(), atMax = len() >= DC.max - EDGE;
    $("#cl-len").textContent = lenText(filmed(c.in, c.out)); $("#cl-len").classList.toggle("max", atMax);
    $("#cl-max").textContent = long() ? "too long for Discord" : atMax ? "the longest Discord clip" : "up to 1:00 for Discord";
    for (const h of ["in", "out"]) for (const el of $$(`.rl-h.${h}`)) {
      const sec = (t) => Math.round((t - rg.origin) / 1000);
      for (const [k, v] of [["min", sec(rg.a)], ["max", sec(rg.b)], ["now", sec(c[h])], ["text", clock(c[h] - rg.origin)]]) el.setAttribute("aria-value" + k, v);
    }
    $("#clip-show-box [data-intro]")?._say?.(); ends();
    sound(); Reel.dirty(); if (!state.clipping) label();
  }
  // What the clip will sound like: the replay's own choice, for the tracks of
  // the footage it covers.
  function sound() {
    const c = clip(), under = chunks().filter((f) => f.end_ms > c.in && f.start_ms < c.out), split = under.filter((f) => f.tracks?.length);
    const have = TRACKS.map(([k]) => k).filter((k) => split.some((f) => f.tracks.some(([t]) => t === k)));
    const one = under.filter((f) => f.whole_sound).length, mixed = split.length + one < under.length;
    Sound.show($("#cl-snd"), under.length ? have : null, one ? (have.length ? "For part of this clip, the game, Discord and music were recorded together. You only hear that part if you pick Everything." : WHOLE_NOTE) : mixed ? "For part of this clip, all sound was recorded together, so that part can't be split up." : Sound.missing(under) || Sound.comms(under), oneSound(), Sound.comms(under));
    // Which sounds go in is there to read, not only behind the button. For a
    // clip being made it's what went in.
    const b = $("#cl-sound"); if (!b) return;
    said = busy() ? state.clipping.clip.says : under.length ? Sound.words(have, mixed, one > 0) : "Sound"; const html = `${/^(No sound|Off)$/.test(said) ? ICON.vol(0) : ICON.heard}<span>${Sound.label(said)}</span>`;
    if (b._html !== html) { b._html = html; b.innerHTML = html; }
  }
  const heard = () => { quit(); if (on()) sound(); };

  // ---- your team's intro and outro, at its ends ----
  // The highlight player's red pieces. Grey: the game has it, but it's not in the
  // clip. Pressed, the clip plays with it, as it will be saved.
  const caps = () => `<button class="h-cap in" tabindex="-1" hidden>Intro<i></i></button><button class="h-cap out" tabindex="-1" hidden>Outro<i></i></button>`;
  const isIn = (b) => b.classList.contains("in"), each = (f) => { for (const b of $$(".rl-sel .h-cap")) f(b, isIn(b)); };
  function ends() {
    const c = clip(), view = state.report.view, all = Picks.around(view, c, false), now = Picks.around(view, c), put = Picks.added(view, c), on = (x) => !!x?.after && x.after[1] > c.out;
    each((b, first) => {
      const fits = first ? now?.before : on(now), is = !!(first ? put.before : on(put)); b.hidden = !(first ? all?.before : on(all)); if (b.hidden) return;
      b.classList.toggle("off", !is);
      b.title = `${first ? "Your team's intro" : "Your team celebrating the win"}. Click to play it.${is ? "" : !fits ? ` It doesn't fit in a Discord clip this long.` : " Turn on the switch to add it to the clip."}`;
    });
  }
  // Where they go, with the clip from `a` to `z` px of `w`: beside its ends, over them
  // where there's no room for that, and nowhere where you can't see them.
  const WIDE = 86, room = (a, z, w) => [a < -2 || (a < WIDE && z - a < 80) ? "no-in" : a < WIDE ? "on-in" : "", z > w + 2 || (z > w - WIDE && z - a < 80) ? "no-out" : z > w - WIDE ? "on-out" : ""].join(" ").trim();
  // While it plays `footage` is that film. It knows the times of the game, and
  // going anywhere else gives the replay its own video back.
  let film = null, asked = 0;
  async function watch(first) {
    if (!on() || busy() || !footage) return; quit();
    const me = asked, matches = Banner.matches(), c = { ...clip() }, view = state.report.view, all = Picks.around(view, c, false), put = Picks.added(view, c), l = Sound.levels(); if (!all) return;
    const w = first ? { before: all.before, after: put.after, out: put.out } : { before: put.before, after: all.after, out: all.out };
    footage.v.pause();
    const made = await Film.around(view, { from: c.in, to: w.after ? w.out : c.out, before: w.before, after: w.after, voices: !l || l.other > 0 || l.mic > 0 }).catch(() => null);
    if (me !== asked || !on() || !footage) return; if (!made) { toast("Its video is no longer available."); return; }
    if (l?.game === 0) made.sounds = made.sounds.filter((s) => s.look === "clip" && (l.other > 0 || l.mic > 0)); // as the clip will be
    const own = footage, s = One.scale({ start_ms: c.in, end_ms: c.out }, made, w), pic = document.createElement("div"); pic.className = "rl"; pic.innerHTML = '<i class="bn-f"></i>'; $("#vid").after(pic);
    own.seek(c.in, false); let far = 0, was = null;
    // A match that began meanwhile keeps it still from the start: it says so before it is here.
    let f = null; f = Banner.reel(pic, made, { none: () => { if (film?.f === f) { quit(); toast("Its video is no longer available."); } }, time: (t, long) => {
      if (film?.f !== f) return; far = Math.max(far, t);
      if (!t && f.v.paused && far > long - 1) { Promise.resolve().then(() => film?.f === f && quit(c.in)); return; } // over: at the clip's start again
      const part = (p) => Math.max(0, Math.min(1, p)) * 100 + "%"; each((b, first) => { $("i", b).style.width = part(first ? t / s.from : (t - s.end) / (long - s.end)); });
      own.onTime(s.game(t)); if (was !== f.v.paused) { was = f.v.paused; icon(); }
    } }, matches);
    const run = (yes) => { if (f.v.paused === yes) f.toggle(); };
    film = { f, own, pic, at: () => s.game(f.abs()) };
    footage = Object.assign(Object.create(own), {
      abs: film.at, toggle: () => f.toggle(), play: () => run(true), rush: (x) => f.rush(x), applySound() { f.applySound(); own.applySound(); }, destroy() { quit(null); own.destroy(); },
      seek(abs, play = !f.v.paused, why) { quit(null); own.seek(abs, play, why); },
      v: { get paused() { return f.v.paused; }, seeking: false, playbackRate: 1, videoWidth: own.v.videoWidth, videoHeight: own.v.videoHeight, pause: () => run(false), play: () => { run(true); return Promise.resolve(); } },
    });
    if (!first) f.seek(s.end); icon();
  }
  const icon = () => { for (const b of $$("#b-play, #cl-play")) b.innerHTML = footage.v.paused ? ICON.play : ICON.pause; };
  // at: where the replay goes on from; null: somewhere else sees to that.
  function quit(at = film?.at()) {
    asked++; if (!film) return; const { f, own, pic } = film; film = null; footage = own; f.destroy(); pic.remove();
    each((b) => { $("i", b).style.width = 0; }); icon(); if (at != null) own.seek(at, false);
  }
  function setEdge(which, t) {
    // It stops at a minute, the longest for Discord; pulled further, it goes on as a file.
    const c = clip(), at = (l) => (l > DC.max && l < DC.max + STOP ? DC.max : l);
    if (which === "in") set(clamp(c.out - at(c.out - t), rg.a, c.out - MIN), c.out);
    else set(c.in, clamp(c.in + at(t - c.in), c.in + MIN, rg.b));
  }

  // Dragged on the timeline: an edge, or all of it. The picture to show then.
  function edge(h, t) { setEdge(h, t); paint(); return h === "in" ? clip().in : clip().out - EDGE; }
  function slide(t) { const l = len(), a = clamp(t, rg.a, rg.b - l); set(a, a + l); paint(); return clip().in; }

  // ---- keys: C clip, I start here, O end here, Esc close ----
  function key(e) {
    if (e.ctrlKey || e.metaKey || e.altKey || !rg) return false;
    const k = e.key.toLowerCase();
    if (k === "c") { if (!$("#b-clip").hidden && !busy()) toggle(); return true; }
    if (busy()) return false;
    // I or O without a clip: one starts or ends right here.
    if (!on() && (k === "i" || k === "o") && !$("#b-clip").hidden) {
      const t = footage.abs(), l = Math.min(START, rg.b - rg.a); if (t == null) return true;
      fresh({ in: 0, out: 0 }); place(k === "i" ? t : t - l, l); open(); reveal(); return true;
    }
    if (!on()) return false;
    const c = clip(), h = e.target.dataset?.h;
    // The sound choices first, if they are open: the clip under them stays.
    if (k === "escape") { const pop = $("#cl-pop"); if (pop && !pop.hidden) pop.hidden = true; else shut(); return true; }
    if (h && (k === "arrowleft" || k === "arrowright")) {
      e.preventDefault(); setEdge(h, c[h] + (k === "arrowright" ? 1 : -1) * (e.shiftKey ? 1000 : 100));
      settle(); Reel.pull(h === "in" ? c.in : c.out - EDGE); paint(); return true;
    }
    if (k !== "i" && k !== "o") return false;
    const t = footage.abs(); if (t == null) return true;
    // Past the other end, or too far from it: the clip moves, same length.
    const l = len(), far = k === "i" ? c.out - t : t - c.in;
    if (far < MIN) place(k === "i" ? t : t - l, l);
    else { set(k === "i" ? t : c.in, k === "i" ? c.out : t); settle(); }
    paint(); return true;
  }

  // Called as the video plays. Playing over the end goes back to the start;
  // jumping past it doesn't, so the rest of the game can still be watched.
  function playhead(abs) {
    if (!on()) return;
    const c = clip();
    if (film) return; // it ends by itself
    if (!footage.v.paused && !footage.v.seeking && last != null && last < c.out && abs >= c.out && (abs - last < 1000 || footage.on)) { last = null; footage.seek(c.in, true); return; }
    last = abs;
  }

  // The video ended with the clip.
  function over() { if (on() && last != null && last < clip().out && clip().out - last < 1000) { last = null; footage.seek(clip().in, true); } }

  // ---- saving ----
  function label() {
    const c = clip(), some = filmed(c.in, c.out) >= MIN / 2;
    $("#cl-go").disabled = !some;
    $("#cl-go").textContent = !some ? "Not recorded" : long() ? Picks.FILE : Picks.COPY;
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
    $("#cl-x").disabled = mine && !!x.stopping; $("#cl-x").textContent = mine ? "Stop" : "Cancel";
  }
  async function make(dc) {
    if (state.clipping) return; quit();
    const c = clip(), id = state.report.view.session.id, { before, after, out } = Picks.added(state.report.view, c, dc);
    state.clipping = { id, p: 0, tool: true, clip: { in: c.in, out: c.out, as: c.as, says: said } }; footage.v.pause(); progress();
    try { await invoke("make_clip", { id, fromMs: c.in, toMs: out, before, after, discord: dc, levels: Sound.levels(), everything: Sound.mode() === "all", cover: dc && before ? BestMoments.cover(state.report.view, c.in, c.out) : null }); }
    catch (e) { state.clipping = null; progress(); toast(esc(e)); }
  }
  // "clip" events from the app.
  function event(ev) {
    const done = ev.path != null || ev.error != null || ev.cancelled, mine = busy(), x = state.clipping, short = x?.tool && x.clip.out ? clock(Math.round((x.clip.out - x.clip.in) / 1000) * 1000) : ""; // short: cut by you, and how long it is
    state.clipping = done ? null : { ...state.clipping, id: ev.id, p: ev.progress, paused: ev.paused };
    progress();
    // Done: the timeline goes back out to where it was. Not for a clip that was
    // made somewhere else: the one being picked here stays.
    if (ev.path && mine) shut();
    if (ev.path) {
      toast(`${ev.copied ? `${short ? `Clip copied, ${short}` : ev.id === "montage" ? "Montage copied" : "Clip copied"}. Press Ctrl+V in Discord.` : ev.discord ? `The ${ev.id === "montage" ? "montage" : "clip"} couldn't be copied. You can find it here for a day:` : short ? `Clip saved as a file, ${short}.` : ev.id === "montage" ? "Montage saved as a file." : "Clip saved as a file."} <button class="btn small primary" id="clip-show"${ev.discord ? ` title="The copy is kept for a day"` : ""}>Show in folder</button>`, ev.copied ? 6000 : 15000);
      const b = $("#clip-show"); if (b) b.onclick = () => invoke("reveal_file", { path: ev.path });
    } else if (ev.error) toast(`Couldn't make the ${ev.id === "montage" ? "montage" : "clip"}: ${esc(ev.error)}`, 10000);
  }
  return { mount, show, seat, on, busy, heard, clipBits, big, key, playhead, event, scrollBy, making, near, fits, inside, edge, slide, settle, over, caps, room, quit };
})();
if (typeof module !== "undefined") module.exports = { Clipper };
