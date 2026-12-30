"use strict";
// ONE PLAYER. A highlight is its game, zoomed in, on the page of that game. The video, its
// buttons, the timeline and the way back are the ones of the game's page, and stay where they
// are. Under the video is what there is to watch (strip.js): the whole game first, then its
// highlights in the order they happened. One thing on the page is lit: what plays, a tile there
// or a round over the video. Beside the video is the feed, and a highlight's name and buttons.
const One = (() => {
  const id = BestMoments.idOf, same = (x, y) => id(x) === id(y), good = (y) => left(y) && (!(y.m.vote < 0) || y.m.saved), once = (l) => { const seen = new Set(); return l.filter((y) => !seen.has(id(y)) && seen.add(id(y))); };
  // Still there to watch: its game or its video can go while you go through the others.
  const left = (y) => !state.sessions || !!state.sessions.find((s) => s.id === y.s.id)?.moments?.some((m) => m.at_ms === y.m.at_ms && m.watch);
  const art = (s) => esc(mapVars(mapLook(s.map, s.id)));
  // page: what the page showed that you came from. order: what Next goes through, made as it opens,
  // and again for one that isn't in it: its game came in after that.
  let page = [], home = false, order = null, own = [], three = [], below = [], still = null, goes = null;
  const now = (r) => (r?.hl == null ? null : r.view.moments?.find((m) => m.at_ms === r.hl) || null);
  const xOf = (r, m) => ({ m, s: (state.sessions || []).find((s) => s.id === r.view.session.id) || r.view.session });
  // Its video was deleted, all but the saved highlights: the whole game has its stats and feed left.
  const gone = (r) => !!r.view.session.footage_deleted, ONLY = "The rest of this game's video was deleted";

  // ---- getting there ----
  // t: where it goes on, pic: what is on screen until it does (Home plays it too).
  function open(x, l, first = null, t = null, pic = null) { goes = t; if (pic) still = pic; page = first?.length ? first : l; home = !!first?.length; order = null; to(x); }
  // From a montage: the whole game its highlight is from, a little before it. With its video deleted, what is left of it.
  function game(x) {
    if (x.s.footage_deleted) { open(x, [x]); return; } page = [x]; home = false; order = null;
    state.openMoment = { game: x.s.id, at_ms: x.m.start_ms, seek: true }; Back.from(id(x)); Over.go("#/game/" + encodeURIComponent(x.s.id));
  }
  function to(x) {
    state.openMoment = { ...x.m, game: x.s.id, hl: true };
    const r = state.report, h = "#/game/" + encodeURIComponent(x.s.id);
    if (!location.hash.startsWith("#/game/")) { Back.from(id(x)); Over.go(h); return; }
    if (r?.view.session.id === x.s.id) { const m = r.view.moments?.find((m) => m.at_ms === x.m.at_ms); if (!m) { BestMoments.forget(x.s.id); renderReport(x.s.id); return; } state.openMoment = null; pick(r, m); return; } // not in it: the game was read again meanwhile
    still = picture(); Over.swap(h); // the next one is another game's: Back still leads to where you came from
  }
  // What is on screen now, over the next video until that has its picture.
  function picture() {
    const v = $$("#player video").filter((v) => v.videoWidth && v.readyState > 1 && !v.classList.contains("rl-film")).at(-1); if (!v) return null;
    const c = document.createElement("canvas"); c.className = "hold"; c.width = v.videoWidth; c.height = v.videoHeight; try { c.getContext("2d").drawImage(v, 0, 0); } catch { return null; } return c;
  }
  function cover(c) {
    if (!c || !$("#player")) return; $$("#player > .hold.mine").forEach((x) => x.remove()); c.classList.add("mine"); $("#player").append(c); const t0 = performance.now();
    const there = () => $$("#player video").some((v) => v.readyState > 1 && !v.seeking && !v.classList.contains("rl-film") && (!worn || v.closest(".rl"))), off = () => c.remove();
    const look = () => { if (!c.isConnected) return; if (performance.now() - t0 < 2000 && !(performance.now() - t0 > 60 && there())) { requestAnimationFrame(look); return; } const a = Motion.anim(c, [{ opacity: 1 }, { opacity: 0 }], { duration: Motion.dur("slow"), fill: "forwards" }); a ? a.finished.then(off, off) : off(); };
    requestAnimationFrame(look);
  }
  // Back to this page from another one: on the same highlight again.
  const mark = (at) => history.replaceState({ ...history.state, hl: at }, "");
  function pick(r, m) { quit(null, picture()); r.clip = null; const out = r.matchIdx >= 0 && r.matchIdx !== m.round && r.view.session.matches.length > 1; Object.assign(r, { matchIdx: out ? -1 : r.matchIdx, hl: m.at_ms, wide: false, pick: { at: m.at_ms, hear: true }, cue: { go: true } }); mark(m.at_ms); drawReport(out ? "round" : "clip"); }
  // Out to the whole game, or one round: at the same moment of the video.
  function whole(r, i, t = null, play = true) {
    if (gone(r) && now(r) && t != null) { r.off = null; toast(ONLY + "."); return; } if (t != null) quit(null, picture()); r.clip = null; mark(null);
    const was = r.matchIdx, to = r.view.session.matches.length === 1 ? 0 : i; Object.assign(r, { hl: null, wide: false, pick: null, matchIdx: to }); drawReport(was === to ? "clip" : "round"); if (t != null) footage?.seek(t, play, "event");
  }
  // Somewhere else in the game than the highlight that plays: on from there, on the same page.
  const leave = (r, t, play = null) => { const m = now(r); setTimeout(() => { if (state.report === r && m && now(r) === m && !r.wide) whole(r, r.matchIdx, t, play ?? !footage?.v.paused); }); };

  // ---- what comes next ----
  // All of a game's, in the order they happened. l: some that aren't among them any more.
  const line = (s, l = []) => once([...l, ...BestMoments.top(s, Infinity)]).sort((a, b) => a.m.start_ms - b.m.start_ms);
  function apart(x) {
    const i = page.findIndex((y) => y.s.id === x.s.id), turned = [...page.slice(i + 1), ...page.slice(0, i + 1)];
    const games = BestMoments.mine(state.sessions || []).map((s) => BestMoments.top(s, 1)[0]).filter(Boolean).sort((a, b) => b.s.started_ms - a.s.started_ms);
    own = line(x.s, x.m.at_ms == null ? [] : [x]); three = home ? page : [];
    below = once([...turned, ...games].filter((y) => y.s.id !== x.s.id && good(y)));
    if (x.m.at_ms != null && !order?.some((y) => same(y, x))) order = once([...own, ...below.flatMap((y) => line(y.s, page.filter((z) => z.s.id === y.s.id && good(z))))]);
  }
  function around(r) { const m = now(r); if (!m || !order) return {}; const x = xOf(r, m), l = order.filter((y) => good(y) || same(y, x)), i = l.findIndex((y) => same(y, x)); return { prev: l[i - 1], next: l[i + 1] }; }
  const step = (r, d) => { const n = around(r), x = d > 0 ? n.next : n.prev; if (x) to(x); };

  // ---- the switch over the video ----
  function chips(r) {
    const l = r.view.session.matches; if (l.length < 2) return "";
    return `<div class="chips">${BestMoments.top(xOf(r, {}).s, 1).length ? "" : '<button class="chip" data-m="-1">Whole game</button>'}${l.map((m, i) => `<button class="chip" data-m="${i}">${esc(BestMoments.round(m.label))}</button>`).join("")}</div>`;
  }
  const on = (r, k) => !now(r) && (r.matchIdx === Number(k) || (k === "-1" && r.view.session.matches.length === 1));

  // ---- under the video ----
  function strip(host, r) {
    const { view } = r, g = view.session, m = now(r), x = m && xOf(r, m), { s } = xOf(r, {}); apart(x || { s, m: {} }); host.hidden = !own.length; if (!own.length) { host.innerHTML = ""; return; }
    const best = Picks.best(view.moments), film = view.chunks.some((c) => c.exists) && !gone(r);
    Strip.draw(host, { key: g.id, on: m ? own.findIndex((y) => same(y, x)) : r.matchIdx < 0 || g.matches.length === 1 ? -1 : null, go: (i) => to(own[i]),
      first: { label: "Whole game", says: gone(r) ? "Video deleted" : "", title: gone(r) ? ONLY : "", style: art(s), make: film ? () => Banner.whole(s) : null, go: () => whole(r, -1) },
      list: own.map((y) => ({ title: y.m.title, x: y, star: best?.at_ms === y.m.at_ms })) });
  }

  // ---- beside the video ----
  function side(host, r) {
    const { view } = r, m = now(r); mini = null; if (!m) { host.innerHTML = Picks.none(view); return; }
    box(host, xOf(r, m), view, m, { named() { const tile = $("#strip .sp-row [aria-current] span:not(.rare)")?.firstChild, lit = $(".rl-now b"); if (tile && now(r) === m) tile.data = m.title; if (lit && now(r) === m) { lit.textContent = m.title; Reel.renamed(); } } });
    if ($(".h-play", host)) mini = bar($(".h-play", host), (p) => { if (stays(r)) worn.f.seek(p * worn.all); else footage?.seek(m.start_ms + p * (m.end_ms - m.start_ms), undefined, "drag"); });
  }
  // The highlight that plays: its name and what you can do with it, here and in a montage.
  // named: it has another name. place: said before when it was. more: a button beside that.
  function box(host, x, view, m, { named, place = "", more = "" }) {
    const g = view.session, ok = Picks.there(m, view.chunks), at = Game.where(g, m);
    host.innerHTML = `<div class="h-say"><textarea class="hs-name" rows="1" maxlength="40" spellcheck="false" aria-label="Its name" title="Click to give it your own name">${esc(m.title)}</textarea><p>${place && place + (/^At /.test(at) ? " " : ", ")}${esc([place ? at.replace(/^At /, "at ") : at, m.detail].filter(Boolean).join(". "))}</p>${more}</div>
      ${ok ? '<div class="h-play"></div>' : ""}
      <div class="pk-more" id="h-do"><div>${ok ? Picks.buttons(g.id, m) : ""}${Picks.saveBtn(g.id, m)}${Picks.thumbs(g.id, m)}
        <div class="se"><label class="se-line" hidden><span class="se-t"></span><input type="checkbox" role="switch" class="se-sw" data-intro></label></div></div></div>`;
    Picks.wire(host); Picks.wireSave($("[data-sv]", host), x); Picks.wireMarks(host, g.id, m, view); Picks.wireSize(host, (dc) => Clipper.big(dc, Picks.cut(m, dc)), () => { for (const b of $$("[data-intro]", host)) b._say?.(); });
    $("[data-intro]", host)?.addEventListener("change", (e) => { if (e.target.checked) toast("Added when you copy or export it."); });
    const name = $(".hs-name", host); name.onkeydown = (e) => { e.stopPropagation(); if (e.key === "Escape") name.value = m.title; if (e.key === "Enter" || e.key === "Escape") { e.preventDefault(); name.blur(); } };
    name.onchange = async () => { const t = name.value.replace(/\s+/g, " ").trim(); if (t !== m.title && (await Picks.rename(g.id, m, t))) toast(t ? "Renamed." : "It has its own name back."); name.value = m.title; named?.(); };
  }
  // Under the timeline, where a whole game has its rounds: the best of the other games, those of Home first if you came from there.
  function more(host, r) {
    const l = once([...three.filter((y) => y.s.id !== r.view.session.id && good(y)), ...below]); host.innerHTML = l.length ? `<h2 class="h-more">More highlights</h2><div class="hs-shelf">${l.map((x, i) => Showcase.tile(x, i)).join("")}</div>` : "";
    const t = $$(".hs-clip", host); BestMoments.pictures(t.map((b, i) => [$("i", b), l[i]]), $("main")); t.forEach((b, i) => { b.onclick = () => to(l[i]); Banner.card(b, l[i]); Picks.wireSave(b.nextElementSibling, l[i]); });
  }

  // ---- with your team's intro before it and the celebration after it ----
  // Then what plays is a film (`Film.around`) with a time of its own, over the replay's
  // video, which lets go of its file meanwhile. The page knows it as its `footage`: that
  // has the times of the game. worn: the one that plays now. turn: the last one asked for counts.
  let worn = null, turn = 0;
  // Never, since 30 December: "it gets a little annoying to see it every single time". The switch is for
  // what you copy or export (`Picks.added`); in the clip tool a click on the red ends still plays them.
  const added = () => null;
  const framed = (r) => { const w = added(r); return !!(w?.before || w?.after); };
  const stays = (r) => !!worn && worn.id === r.view.session.id && worn.at === r.hl && !r.wide;
  // How a highlight lies in its film, in seconds. from, end: where it starts and ends in it.
  function scale(m, made, w) {
    const start = m.start_ms, inside = (t) => Math.max(start, Math.min(m.end_ms, t)), stop = w.after ? Math.min(w.after[0], w.out) : m.end_ms;
    return { from: made.play, end: Math.min(made.all, made.play + (stop - start) / 1000), game: (t) => inside(start + (t - made.play) * 1000), film: (abs) => made.play + (inside(abs) - start) / 1000 };
  }
  // What of its sound is in the film: the game's, and the voices. Another choice there makes it again.
  const loud = () => { const l = Sound.levels(); return { game: l?.game !== 0, voices: !l || l.other > 0 || l.mic > 0 }; }, sameLoud = (a, b) => a.game === b.game && a.voices === b.voices;
  function heard(r) { if (worn && stays(r) && !sameLoud(worn.loud, loud())) start(r, { t: worn.f.abs() }, !worn.f.v.paused); }
  async function shot(view, m, w, is) {
    const made = await Film.around(view, { from: m.start_ms, to: w.after ? w.out : m.end_ms, before: w.before, after: w.after, voices: is.voices }).catch(() => null);
    if (made && !is.game) made.sounds = made.sounds.filter((s) => s.look === "clip" && is.voices); // as the clip will be
    return made;
  }
  // The same for the montage's page, also without anything around it: { made, s }, s as `scale` has it.
  async function film(view, m) { const w = {}, made = await shot(view, m, w, loud()); return made && { made, s: scale(m, made, w) }; }
  // Plays the highlight. at: a time of the game, { t }: seconds into the film, null: from its start.
  async function start(r, at = null, go = true) {
    const me = ++turn, m = now(r), w = added(r), asked = Banner.matches(); if (!m || !footage) return;
    const alone = () => { quit(null, worn && picture()); r.lay?.(); /* measured with the film gone: the red ends go with it */ if (typeof at === "number" && footage.cur >= 0 && Math.abs(footage.abs() - at) < 300) return; footage.seek(typeof at === "number" ? at : m.start_ms, go); };
    if (!w?.before && !w?.after) return alone();
    const is = loud(), made = await shot(r.view, m, w, is);
    if (me !== turn || state.report !== r || r.hl !== m.at_ms || r.wide || !footage) return; if (!sameLoud(is, loud())) return start(r, at, go);
    if (!made) { r.bare = m.at_ms; r.lay?.(); return alone(); }
    wear(r, m, w, made, at, go, asked);
  }
  function wear(r, m, w, made, at, go, asked) {
    const c = picture(); quit(null); const own = footage, s = scale(m, made, w), pic = document.createElement("div"); pic.className = "rl"; pic.innerHTML = '<i class="bn-f"></i>';
    own.rest(); $("#vid").after(pic); let was = null, f = null; 
    const mine = (worn = { id: r.view.session.id, at: m.at_ms, own, s, t: 0, all: made.all, loud: loud() });
    f = mine.f = Banner.reel(pic, made, { shape: (a) => document.documentElement.style.setProperty("--va", a.toFixed(4)), none: () => { if (worn !== mine) return; quit(null); toast("Its video isn't there anymore."); },
      time: (t, all) => {
        mine.t = t; if (worn !== mine || !f || footage !== mine.footage) return;
        if (t > all - .3) mine.last = true; else if (mine.last) { mine.last = false; if (f.v.paused && t < .3) over(r); }
        footage.onTime(s.game(t)); if (was !== f.v.paused) { was = f.v.paused; footage.onRun?.(); }
      } }, asked);
    const run = (yes) => { if (f.v.paused === yes) f.toggle(); };
    mine.footage = footage = Object.assign(Object.create(own), {
      pending: null, abs: () => s.game(f.abs()), toggle: () => f.toggle(), play: () => run(true), applySound: () => f.applySound(), setChunks: (l) => own.setChunks(l),
      destroy() { drop(mine); own.destroy(); }, seek(abs, play, why) { this.onSeek?.(abs); if (footage !== mine.footage) return; if (away(m, abs)) { quit(null, picture()); own.seek(abs, play ?? !f.v.paused, why); return; } f.seek(s.film(abs)); if (play != null) run(play); },
      v: { get paused() { return f.v.paused; }, seeking: false, playbackRate: 1, videoWidth: 1920, videoHeight: 1080, pause: () => run(false), play: () => { run(true); return Promise.resolve(); } },
    });
    mine.pic = pic; cover(c); footage.onTracks?.([]); if (at != null) f.seek(typeof at === "number" ? s.film(at) : at.t); if (!go) run(false); footage.onRun?.(); r.lay?.();
  }
  function drop(x) { if (worn === x) worn = null; if (footage === x.footage) footage = x.own; x.f.destroy(); x.pic?.remove(); }
  // The replay's own video again. at: where it goes on; null: whoever asks sees to that.
  function quit(at, c = null) {
    turn++; if (worn) { const x = worn, g = x.footage, go = !g.v.paused; at = at === undefined ? g.abs() : at; for (const k of ["onTime", "onGap", "onStop", "onTracks", "onSeek", "onRun", "range", "home"]) x.own[k] = g[k]; c ||= at != null && picture(); drop(x); if (at != null) x.own.seek(at, go); }
    if (c) cover(c);
  }
  // Before the page is drawn again: only the same highlight keeps its film.
  function redrawn(r) { hide(); if (worn && !stays(r)) quit(); }
  // The page is there: what plays now.
  function begin(r, keep) {
    const c = still, q = r.cue, t = goes; still = r.cue = goes = null; if (c) cover(c);
    if (q) start(r, null, q.go); else if (!keep) start(r, t); else if (!stays(r) && framed(r)) start(r, footage.abs(), !footage.v.paused); else footage.onTime(footage.abs());
  }
  // It's over and stands at its start again: on to the next one, if you want that. Nothing starts by itself.
  function over(r) {
    hide(); if (around(r).next && !Clipper.on()) sign(() => step(r, 1));
  }
  function sign(go) {
    const b = document.createElement("button"); b.className = "btn primary"; b.id = "h-on"; b.innerHTML = `Next highlight${ICON.next}`;
    b.onclick = (e) => { e.stopPropagation(); go(); }; b.ondblclick = (e) => e.stopPropagation(); $("#player").append(b);
  }
  const hide = () => $("#h-on")?.remove();
  // The red pieces at the ends of the timeline, and room for them.
  const CAPS = `<button class="h-cap in" tabindex="-1" title="Your team's intro. Click to play it">Intro<i></i></button><button class="h-cap out" tabindex="-1" title="Your team celebrating the win. Click to play it">Outro<i></i></button>`;
  function ends(r) {
    if (!mini) return; const w = added(r), x = stays(r) ? worn : null, has = [!!w?.before, !!w?.after]; mini.size(x ? x.s.from : 0, x ? x.s.end : 1, x ? x.all : 1, has); tick(r, footage?.abs());
    if ($("#speed")) { $("#speed").disabled = has[0] || has[1]; $("#speed").title = $("#speed").disabled ? "Not with the intro and outro on" : "Playback speed ([ and ])"; }
  }
  // Where in the highlight it is, with the intro and the outro: the small bar beside its name.
  function tick(r, abs) {
    const m = now(r); if (!mini || !m) return; const x = stays(r) ? worn : null, all = x ? x.all : (m.end_ms - m.start_ms) / 1000, t = Math.max(0, Math.min(all, x ? x.t : ((abs ?? m.start_ms) - m.start_ms) / 1000));
    mini.at(t, all);
  }
  // The small bar itself, also for the montage. seek(p): the mouse asks for that part of it, 0 to 1.
  // Gives back size(from, end, all, [intro, outro]) and at(t, all), in seconds.
  let mini = null;
  function bar(host, seek) {
    host.innerHTML = `<div id="h-bar" title="The highlight: click to go there"><i class="in" title="Your team's intro"></i><i class="mid"></i><i class="out" title="Your team celebrating the win"></i><b></b></div><span id="h-time"></span>`;
    const box = $("#h-bar", host), time = $("#h-time", host), grow = (k, v) => ($("." + k, box).style.flexGrow = v), to = (e) => { const b = box.getBoundingClientRect(); seek(Math.max(0, Math.min(.995, (e.clientX - b.left) / b.width))); };
    box.onpointerdown = (e) => { if (e.button) return; e.preventDefault(); box.setPointerCapture(e.pointerId); to(e); box.onpointermove = to; }; box.onpointerup = box.onpointercancel = () => (box.onpointermove = null);
    return {
      size(from, end, all, has = [from > 0, all > end]) { box.classList.toggle("has-in", has[0]); box.classList.toggle("has-out", has[1]); grow("in", from); grow("mid", end - from); grow("out", all - end); },
      at(t, all) { $("b", box).style.width = (t / all) * 100 + "%"; const says = clock(t * 1000) + " / " + clock(Math.round(all) * 1000); if (time.textContent !== says) time.textContent = says; },
    };
  }
  const away = (m, t) => t < m.start_ms - 50 || t > m.end_ms + 50;
  // What the clock says: [now, all of it].
  const said = (x, a, b) => [Math.min(x, b) - a, b - a];
  // Inside the intro or the outro the timeline has nothing to say: small steps go through the film.
  function key(e) {
    const side = e.key === "ArrowLeft" ? -1 : e.key === "ArrowRight" ? 1 : 0; if (!worn || !side || e.ctrlKey || e.metaKey || e.altKey || e.target.matches?.("[type=range]")) return false; const { f, s } = worn;
    if (f.v.paused && !(f.abs() < s.from - .01 || f.abs() > s.end || (side < 0 && f.abs() < s.from + .02))) return false;
    e.preventDefault(); f.seek(f.abs() + side * (f.v.paused ? (e.shiftKey ? 1 : 1 / 30) : e.shiftKey ? 1 : 5)); return true;
  }

  // ---- trimming: on the timeline of its round, and back to the highlight after ----
  function trim(r) { const m = now(r); if (!m || Clipper.on()) return; r.wide = true; drawReport("clip"); Clipper.show(m.start_ms, m.end_ms); }
  function untrim(r) { const m = now(r); if (!m || !r.wide) return; r.wide = false; r.cue = { go: false }; setTimeout(() => { if (state.report === r && r.cue) drawReport("clip"); }); }
  return { heard, tick, leave, open, game, mark, now, chips, on, whole, step, around, strip, side, box, bar, film, sign, picture, cover, more, trim, untrim, redrawn, begin, ends, said, key, scale, over, hide, CAPS, playing: () => !!worn };
})();
if (typeof module !== "undefined") module.exports = { One };
