"use strict";
// The highlight player: the replay page for one highlight. Its video, buttons,
// timeline (ui/reel.js), clip tool (ui/clip.js), choices (ui/picks.js) and cards
// are the app's own. What stands here is how they are put together, and the red
// pieces at the ends of the timeline for your team's intro and the celebration.
const Player = (() => {
  // What the timeline shows here, whatever the replay's own menu says.
  const ONLY = ["elim", "death", "revive", "revived", "cash"], NEXT = 12; // so many come up next
  // list: what the page showed when it was opened, in its order. after(): told when it
  // closes. back: what had the keys before. asked, turn: the last one asked for counts.
  const art = (s) => esc(mapVars(mapLook(s.map, s.id)));
  let cur = null, list = [], after = null, back = null, asked = 0, turn = 0; // cur: { x, m, v, el, r, was, w, film, scale, trim }

  // What comes after `x`: the rest of its game in the order it was played, then the page's own list.
  // From Home, Home's own come first (`first`), in their order, and then the rest of its game.
  let recent = null;
  function following(x, l = [], first = null) {
    const rest = BestMoments.find([x.s], { order: "new" }).reverse(), id = BestMoments.idOf, seen = new Set(first ? [] : [id(x)]);
    return [...(first ? [] : [x]), ...[...(first || []), ...rest, ...l].filter((y) => !seen.has(id(y)) && seen.add(id(y)))];
  }
  // The ones around `x` in a list.
  function around(l, x) { const i = l.findIndex((o) => BestMoments.idOf(o) === BestMoments.idOf(x)); return { prev: l[i - 1], next: i < 0 ? undefined : l[i + 1], coming: i < 0 ? [] : l.slice(i + 1, i + 1 + NEXT) }; }
  // A highlight with something around it is a film (`Film.around`) with a time of its
  // own, in seconds. from, end: where the highlight itself starts and ends in it.
  function scale(m, made, w) {
    const start = m.start_ms, inside = (t) => Math.max(start, Math.min(m.end_ms, t)), stop = w.after ? Math.min(w.after[0], w.out) : m.end_ms;
    return { from: made.play, end: Math.min(made.all, made.play + (stop - start) / 1000), game: (t) => inside(start + (t - made.play) * 1000), film: (abs) => made.play + (inside(abs) - start) / 1000 };
  }

  // ---- opening ----
  function open(x, l, closed, first = null) { [list, after, back, recent] = [following(x, l, first), closed, document.activeElement, first]; Over.open(() => (cur ? close() : giveUp())); return show(x); }
  function giveUp() { asked++; Banner.hold(false); invoke("showing_game", { id: null }).catch(() => {}); } // Back while it's still opening
  async function show(x) {
    const host = $("#hl, #home"), me = ++asked; Banner.hold(true);
    await invoke("showing_game", { id: x.s.id }).catch(() => {}); // its files stay as they are meanwhile
    const v = await BestMoments.view(x.s); if (me !== asked || !host?.isConnected) return;
    const inside = cur?.el, still = inside && picture(); drop();
    if (recent) list = following(x, [], recent);
    const { m } = x, ok = Picks.there(m, v.chunks), el = inside || document.createElement("div");
    const r = { view: v, matchIdx: m.round, filter: "team", tab: "replay", pick: { at: m.at_ms, from: m.start_ms, to: m.end_ms, on: false, hear: true } };
    cur = { x, m, v, el, r, was: state.report, w: null, film: null, scale: null, trim: false }; state.report = r;
    el.className = "hl-play"; el.tabIndex = -1; el.setAttribute("role", "dialog"); el.setAttribute("aria-modal", "true"); el.setAttribute("aria-label", m.title);
    el.innerHTML = html(x, v, ok); if (!inside) { [...host.children].forEach((c) => (c.inert = true)); host.append(el); Motion.anim(el, [{ opacity: 0 }, { opacity: 1 }]); }
    el.scrollTop = 0; Game.fit($(".gm-top", el)); document.onkeydown = keys; if (still) $("#player").append(still);
    next(); wire(ok); el.focus({ preventScroll: true });
    if (!ok) { $("#gap").hidden = false; $("#gap").textContent = "The video of this one isn't there anymore."; return; }
    Sound.even(v.gains); Picks.hear(r); evenVoices(v, () => cur?.r === r); Sound.onChange = () => { footage?.applySound(); Clipper.heard(); }; Sound.onHand = (yes) => Picks.byHand(state.report, yes);
    line(); await play(0, true);
    if (still) setTimeout(() => { const a = Motion.anim(still, [{ opacity: 1 }, { opacity: 0 }], { duration: 180, fill: "forwards" }), off = () => still.remove(); a ? a.finished.then(off, off) : off(); }, 350);
  }
  // What is on screen now, over the next one until that has its picture.
  function picture() {
    const v = $$("#player video", cur.el).filter((v) => v.videoWidth && v.readyState > 1 && !v.classList.contains("rl-film")).at(-1); if (!v) return null;
    const c = document.createElement("canvas"); c.className = "hold"; c.width = v.videoWidth; c.height = v.videoHeight; try { c.getContext("2d").drawImage(v, 0, 0); } catch { return null; } return c;
  }
  function html(x, v, ok) {
    const sw = ok && Picks.switched(x.m, v.chunks), silent = sw?.[0] === WHOLE;
    const { m, s: g } = x, s = Game.of(v), l = around(list, x), where = v.session.matches?.length ? Game.where(v.session, m) : "";
    return `<div class="page game-page"><div class="report-head gm-head"><div class="gm-top">${Game.plate(s, "h1")}${s.result === "victory" ? Game.flag(s) : ""}<span class="gm-meta">${[modeOnly(s), esc(Showcase.day(s)), esc(where)].filter(Boolean).join(" · ")}</span><span class="spacer"></span>${Picks.saveBtn(g.id, m, "keep-btn")}<button class="btn" id="h-game" title="Opens the replay of its game, at this highlight">Full game</button><button class="pc-btn" id="h-x" title="Close (Esc)" aria-label="Close">${ICON.close}</button></div></div>
    <div class="replay ${ok ? "" : "no-film"}">
      <div class="stage"><div class="pwrap"><div class="player" id="player"><video id="vid" preload="auto" playsinline></video><div class="overlay" id="gap" hidden></div><div class="flash" id="flash" hidden></div></div></div>
        <div class="hud" id="hud"><div class="controls">
          <button class="pc-btn ev-step" id="b-prev" title="Previous highlight (P)" ${l.prev ? "" : "disabled"}>${ICON.prev}</button>
          <button class="pc-play" id="b-play" title="Play/pause (Space)">${ICON.pause}</button>
          <button class="pc-btn ev-step" id="b-next" title="Next highlight (N)" ${l.next ? "" : "disabled"}>${ICON.next}</button>
          <span class="pc-time" id="time"><b>0:00</b></span><span class="spacer"></span>
          <button class="btn small rl-all" hidden title="Back to the whole timeline (0)">Show it all</button>
          <button class="pc-btn pc-clip" id="b-clip" title="Trim it (C)" ${ok ? "" : "hidden"}>${ICON.clip}Trim</button>
          <span class="vol"><button class="pc-btn" id="b-mute" title="Mute (M)"></button><input type="range" id="vol" min="0" max="1" step="0.05" title="Volume" aria-label="Volume"></span>
          <button class="pc-btn" id="b-fs" title="Fullscreen (F, or double-click the video)">${ICON.fs}</button></div>
          <div id="h-line"><button class="h-cap in" tabindex="-1" title="Your team's intro. Click to play it">Intro<i></i></button><button class="h-cap out" tabindex="-1" title="Your team celebrating the win. Click to play it">Outro<i></i></button><div id="h-reel"></div></div>
          <section class="clipper" id="clipper" aria-label="Your clip" hidden></section></div></div>
      <div class="side panel feedbox"><div class="h-say"><div class="h-name">${Picks.best(v.moments)?.at_ms === m.at_ms ? Picks.STAR : ""}<textarea class="hs-name" rows="1" maxlength="40" spellcheck="false" aria-label="Its name" title="Click to give it your own name">${esc(m.title)}</textarea></div>${m.detail ? `<p>${esc(m.detail)}</p>` : ""}</div>
        ${ok ? `<div class="pk-more" id="h-do"><div>${Picks.buttons(g.id, m, "stop")}${Picks.thumbs(g.id, m)}</div>
          <div class="se"><label class="se-line" hidden><span class="se-t"></span><input type="checkbox" role="switch" class="se-sw" data-intro></label>${sw ? `<label class="se-line" title="${sw[1]}"><span class="se-t">${sw[0]}${silent ? "<p>Discord and music too. Off, there is no sound.</p>" : ""}</span><input type="checkbox" role="switch" class="se-sw" data-comms ${Picks.how(g.id, m.at_ms) === "all" ? "checked" : ""}></label>` : ""}</div></div>` : ""}
        ${recent ? `<h2 class="h-more">Recent highlights</h2><div class="h-recent">${recent.map((y, i) => `<button data-i="${i}" style="${art(y.s)}" ${one(y, x) ? 'aria-current="true"' : ""}><i class="shot"></i><span><b>${i + 1}</b>${esc(y.m.title)}</span></button>`).join("")}</div>` : ""}<h2 class="h-more" ${beside(x).length ? "" : "hidden"}>${recent ? "More from this game" : "Up next"}</h2><div class="events hs-shelf ${recent ? "two" : ""}" id="h-next"></div></div></div></div>`;
  }

  // ---- the ones after it: the cards of the Highlights page ----
  // Under Home's own: all others of its game, whichever of them plays.
  const one = (a, b) => BestMoments.idOf(a) === BestMoments.idOf(b);
  const beside = (x) => (recent ? list.slice(recent.length).filter((y) => !one(x, y)) : around(list, x).coming);
  function next() {
    let three = [];
    if (recent) {
      three = $$(".h-recent button", cur.el);
      three.forEach((e, i) => { e.onclick = () => { if (!one(recent[i], cur.x)) show(recent[i]); }; });
    }
    const l = beside(cur.x), out = $("#h-next"); out.innerHTML = l.map((x, i) => Showcase.tile(x, i, { what: x.s.id === cur.x.s.id })).join("");
    const tiles = $$(".hs-clip", out); BestMoments.pictures([...three.map((b, i) => [$("i", b), recent[i]]), ...tiles.map((b, i) => [$("i", b), l[i]])], recent ? out.parentElement : out);
    tiles.forEach((b, i) => { b.onclick = () => show(l[i]); Picks.wireSave(b.nextElementSibling, l[i]); });
  }
  const step = (d) => { const l = around(list, cur.x), x = d > 0 ? l.next : l.prev; if (x) show(x); };

  // ---- what every button does ----
  function wire(ok) {
    const { el, x, m, v } = cur, id = x.s.id, mine = cur;
    $("#h-x").onclick = close; $("#h-game").onclick = () => { state.openMoment = m; Over.go("#/game/" + encodeURIComponent(id)); };
    Picks.wireSave($(".gm-top [data-sv]", el), x);
    $("#b-prev").onclick = () => step(-1); $("#b-next").onclick = () => step(1);
    const name = $(".hs-name", el);
    name.onkeydown = (e) => { e.stopPropagation(); if (e.key === "Escape") name.value = m.title; if (e.key === "Enter" || e.key === "Escape") { e.preventDefault(); name.blur(); } };
    name.onchange = async () => {
      const to = name.value.replace(/\s+/g, " ").trim(); if (to === m.title) return;
      if (await Picks.rename(id, m, to)) { if (!to) m.title = same(x)?.title || m.title; toast(to ? "Renamed." : "It has its own name back."); } name.value = m.title;
    };
    if (!ok) return;
    $("#b-play").onclick = () => footage?.toggle(); $("#b-clip").onclick = trim;
    $("#b-fs").onclick = () => toggleFullscreen(); $("#b-fs").innerHTML = document.fullscreenElement ? ICON.fsExit : ICON.fs;
    Picks.wire(el); Picks.wireMarks(el, id, m, () => { Picks.hear(mine.r); if (mine.film) play(mine.film.abs()); else footage?.applySound(); }, v);
    $("[data-intro]", el).addEventListener("change", () => { const t = clipAt(); line(true); play(t < 1 ? 0 : t + before() / 1000); });
    $(".h-cap.in", el).onclick = () => mine.film?.seek(0); $(".h-cap.out", el).onclick = () => mine.film?.seek(mine.scale.end);
    // The volume, as under the replay.
    Sound.muted = !!viewPrefs.get("muted");
    const loud = () => { const off = Sound.muted || Sound.vol === 0, n = Sound.muted ? 0 : Sound.vol; $("#b-mute").innerHTML = ICON.vol(off ? 0 : Sound.vol < .5 ? 1 : 2); $("#vol").value = n; $("#vol").style.setProperty("--v", n * 100 + "%"); };
    const set = () => { viewPrefs.set("muted", Sound.muted); Sound.save(); footage?.applySound(); loud(); };
    $("#b-mute").onclick = () => { Sound.muted = !Sound.muted; if (!Sound.muted && Sound.vol === 0) Sound.vol = .5; set(); }; $("#vol").oninput = (e) => { Sound.vol = Number(e.target.value); Sound.muted = Sound.vol === 0; set(); }; loud();
    // The picture: a click plays or pauses, two go full screen.
    let late = 0; const flash = () => { const f = $("#flash"); f.innerHTML = footage.v.paused ? ICON.pause : ICON.play; f.hidden = false; f.classList.remove("go"); void f.offsetWidth; f.classList.add("go"); clearTimeout(flash.t); flash.t = setTimeout(() => (f.hidden = true), 600); };
    $("#player").onclick = (e) => { if (e.detail > 1) return; clearTimeout(late); late = setTimeout(() => { if (cur !== mine || !footage) return; footage.toggle(); flash(); }, 220); };
    $("#player").ondblclick = () => { clearTimeout(late); toggleFullscreen(); };
    const stage = $(".stage", el); let idle = 0; mine.wake = () => { stage.classList.remove("idle"); clearTimeout(idle); idle = setTimeout(() => { if (document.fullscreenElement && footage && !footage.v.paused && !$(".hud:hover")) stage.classList.add("idle"); }, 2500); };
    stage.addEventListener("mousemove", mine.wake);
  }
  const same = (x) => (state.sessions || []).find((s) => s.id === x.s.id)?.moments?.find((o) => o.at_ms === x.m.at_ms);

  // ---- the timeline ----
  // cur.w: what goes around it, if that is on. The clip tool has its own choice for that.
  const added = () => { const b = $("[data-intro]", cur.el); return b?.checked && !cur.trim ? b._add() : null; };
  const before = () => (cur.w?.before ? cur.w.before[1] - cur.w.before[0] : 0);
  // What is played and shows on the timeline: [from, to, where its clock starts].
  const range = () => (cur.trim ? reportRange() : [cur.m.start_ms, cur.m.end_ms, cur.m.start_ms - before()]);
  // moves: the red pieces slide in or out, and the timeline makes room for them.
  function line(moves) {
    const { m, v, el } = cur, box = $("#h-line"), edges = () => { const c = getComputedStyle($(".rl-view", el)); return { marginLeft: c.marginLeft, marginRight: c.marginRight }; }, was = moves && edges(), w = (cur.w = added()), [a, b, origin] = range();
    $("#h-reel").innerHTML = Reel.html(); box.classList.toggle("has-in", !!w?.before); box.classList.toggle("has-out", !!w?.after);
    if (moves) Motion.anim($(".rl-view", el), [was, edges()], { duration: 320 });
    Reel.mount(cur.trim ? v : { ...v, session: { ...v.session, matches: [v.session.matches[m.round]] } }, { range: [a, b, origin], items: () => rangeItems("team").filter((it) => it.t_ms >= a && it.t_ms <= b), only: ONLY, steals: true });
    if (footage) footage.onSeek = Reel.jumped;
    // Where the bar is, for the red pieces beside it.
    for (const k of ["--tr", "--th"]) box.style.setProperty(k, $("#reel").style.getPropertyValue(k));
  }

  // ---- playing ----
  // at: seconds into the whole of it, with the intro if that is on.
  async function play(at = 0, go = !footage || !footage.v.paused) {
    const me = ++turn, mine = cur, { m, v, x, w } = cur;
    const made = w?.before || w?.after ? await Film.around(v, { from: m.start_ms, to: w.after ? w.out : m.end_ms, before: w.before, after: w.after, voices: Picks.how(x.s.id, m.at_ms) === "all" }).catch(() => null) : null;
    if (cur !== mine || me !== turn) return; unload();
    if (made) film(made, w, at, go); else plain(m.start_ms + at * 1000, go);
    footage.onSeek = Reel.jumped; icon();
  }
  function unload() { cur.film = cur.scale = null; footage?.destroy(); footage = null; $("#player > .rl", cur.el)?.remove(); }
  // The highlight alone, or all of its round while it's trimmed: straight from the video.
  function plain(t, go) {
    const mine = cur, vid = $("#vid"), [a, b] = range(); vid.hidden = false;
    const own = footage = new Footage(vid, cur.v.chunks, (abs) => { if (footage === own) time(abs); }, (why) => { const g = $("#gap"); if (g && cur === mine && !cur.film) { g.hidden = !why; g.textContent = why || ""; } });
    footage.range = [a, b]; footage.home = cur.m.start_ms; footage.onStop = Clipper.over; vid.onplay = vid.onpause = () => { icon(); mine.wake(); }; footage.seek(t, go);
  }
  // With what goes around it, as a saved clip has it. The timeline knows it as a
  // `Footage`: its times are those of the game.
  function film(made, w, at, go) {
    const { m, v } = cur, pic = document.createElement("div"), mine = cur, s = scale(m, made, w); pic.className = "rl"; pic.innerHTML = '<i class="bn-f"></i>'; $("#vid").hidden = true; $("#vid").after(pic); let was = null;
    const f = Banner.reel(pic, made, { shape: (a) => document.documentElement.style.setProperty("--va", a.toFixed(4)), none: () => cur === mine && toast("Its video isn't there anymore."),
      time: (t, all) => {
        if (cur !== mine || !cur.film) return;
        const part = (e, p) => ($("i", $(e)).style.width = Math.max(0, Math.min(1, p)) * 100 + "%"); part(".h-cap.in", t / s.from); part(".h-cap.out", (t - s.end) / (all - s.end));
        time(s.game(t), t); if (was !== f.v.paused) { was = f.v.paused; icon(); mine.wake(); }
      } });
    const put = (on) => { if (f.v.paused === on) f.toggle(); };
    cur.film = f; cur.scale = s; footage = { chunks: v.chunks.filter((c) => c.exists).sort((a, b) => a.start_ms - b.start_ms), cur: 0, pending: null, range: [m.start_ms, m.end_ms], abs: () => s.game(f.abs()), applySound: f.applySound, destroy: f.destroy, toggle: f.toggle, play: () => put(true), onTime: (abs) => time(abs),
      v: { get paused() { return f.v.paused; }, seeking: false, playbackRate: 1, pause: () => put(false), play: () => { put(true); return Promise.resolve(); } },
      seek(abs, play) { this.onSeek?.(abs); f.seek(s.film(abs)); if (play != null) put(play); } };
    if (at) f.seek(at); if (!go) put(false);
  }
  // Seconds into the highlight itself.
  const clipAt = () => ((footage?.abs() ?? cur.m.start_ms) - cur.m.start_ms) / 1000;
  // t: how far the film is, if one plays.
  function time(abs, t) {
    if (!cur || abs == null) return; const { m, film } = cur, x = Reel.at(abs), [, b, origin] = range();
    if (cur.trim) Clipper.playhead(x);
    else if (!film && footage && !footage.v.paused && !footage.v.seeking && footage.pending == null && x >= m.end_ms - 30) { footage.v.pause(); footage.seek(m.start_ms, false); } // over: ready to watch again
    // Dragged, the timeline is ahead of the picture: its time counts.
    const now = t != null && Math.abs(x - abs) < 1 ? t * 1000 : x - origin, said = `<b>${clock(Math.max(0, now))}</b> / ${clock(film ? film.all * 1000 : b - origin)}`, e = $("#time"); if (e._html !== said) { e._html = said; e.innerHTML = said; }
  }
  const icon = () => { for (const b of $$("#b-play, #cl-play")) b.innerHTML = !footage || footage.v.paused ? ICON.play : ICON.pause; };

  // ---- trimming: the replay's own clip tool, on the timeline of its round ----
  async function trim() {
    if (cur.trim) return; const { m, el } = cur, mine = cur; cur.trim = true; $("#h-do").inert = true; // the tool has its own of these
    line(true); await play(clipAt(), true); if (cur !== mine || !cur.trim) return;
    const [a, b, origin] = range(); Clipper.mount({ a, b, origin, closed: untrim }); $("#b-clip").onclick = trim; Clipper.show(m.start_ms, m.end_ms); fit(el);
  }
  // All of the tool in view, as on the replay page.
  const roll = (el, to) => el.scrollTo({ top: to, behavior: Motion.off() ? "auto" : "smooth" });
  function fit(el) { requestAnimationFrame(() => { const d = $("#hud") ? $("#hud").getBoundingClientRect().bottom + 6 - el.getBoundingClientRect().bottom : 0; if (d > 0 && !document.fullscreenElement) roll(el, el.scrollTop + d); }); }
  // The tool closed, by itself or by hand: just the highlight again.
  function untrim() { if (!cur?.trim) return; cur.trim = false; $("#h-do").inert = false; line(true); play(0, false); roll(cur.el, 0); }

  // ---- keys ----
  function keys(e) {
    if (!cur || document.querySelector("dialog[open]") || e.target.matches("input:not([type=checkbox], [type=range]), select, textarea") || e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.key === " " && e.target.matches("[type=checkbox], button, a, [role=button]")) return;
    const k = e.key.toLowerCase(), side = k === "arrowleft" ? -1 : k === "arrowright" ? 1 : 0;
    if (cur.trim && Clipper.key(e)) return;
    if (k === "escape") { if (!document.fullscreenElement && !cur.trim) { e.preventDefault(); close(); } return; }
    if (k === "n" || k === "p") return step(k === "n" ? 1 : -1);
    if (!footage) return;
    if (k === "c") return void trim();
    // Inside the intro or the outro the timeline has nothing to say: the same small steps there.
    const f = cur.film, s = cur.scale;
    if (f && side && f.v.paused && !e.target.matches("[type=range]") && (f.abs() < s.from - .01 || f.abs() > s.end || (side < 0 && f.abs() < s.from + .02))) { e.preventDefault(); return f.seek(f.abs() + side * (e.shiftKey ? 1 : 1 / 30)); }
    if (Reel.key(e)) return;
    if (k === " ") footage.toggle();
    else if (side) { const d = side * (e.shiftKey ? 1 : 5); if (f) f.seek(f.abs() + d); else footage.seek(footage.abs() + d * 1000, undefined, d > 0 ? "on" : "back"); }
    else if (k === "f") toggleFullscreen(); else if (k === "m") $("#b-mute").click(); else return;
    e.preventDefault();
  }

  // ---- closing ----
  // Everything of it that plays stops, and its videos are let go of.
  function drop() { asked++; if (!cur) return; turn++; footage?.destroy(); footage = null; if (document.onkeydown === keys) document.onkeydown = null; Sound.as(null); state.report = cur.was; cur = null; }
  // Another page was asked for: the last picture stays until that is there.
  function leave() { const still = cur && picture(); if (still) $("#player").append(still); if (cur) cur.el.inert = true; drop(); }
  function close() {
    if (!cur) return; const { el } = cur; Over.closed(); drop(); invoke("showing_game", { id: null }).catch(() => {}); if (document.fullscreenElement) document.exitFullscreen().catch(() => {});
    $$("#hl > *, #home > *").forEach((c) => (c.inert = false)); el.remove(); Banner.hold(false); after?.(); if (back?.isConnected) back.focus({ preventScroll: true });
  }
  return { open, close, leave, around, following, on: () => !!cur, scale };
})();
if (typeof module !== "undefined") module.exports = { Player };
