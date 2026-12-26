"use strict";
// Highlights: every one whose video is there, to filter, and the ones you saved.
// A click plays one large, right there. On top plays a montage (ui/banner.js),
// and Watch opens that one large.
const Showcase = (() => {
  const SORTS = [["steal", "Steals"], ["wipe", "Team wipes"], ["elims", "3+ elims"], ["revive", "Revives"], ["alone", "Last alive"], ["late", "Last second"]];
  const ORDERS = [["best", "Best first"], ["new", "Newest first"], ["worst", "Worst first"]];
  const TIMES = [["week", "This week", 7], ["month", "This month", 30], ["all", "All time", 0]];
  const MORE = 60; // so many at once
  // What is picked, until the app closes. time: null until it's known which has any.
  const F = { show: "all", sort: "", map: "", ranked: false, order: "best", time: null };
  let cur = null; // what is open: { el, f, back, step }, and for a clip { x, m }
  let shown = MORE;
  const art = (s) => esc(mapVars(mapLook(s.map, s.id)));
  const day = (s) => { const w = when(s.started_ms); return `${w.day}, ${w.time}`; };
  const pressed = (el, on) => el.setAttribute("aria-pressed", on);

  // ---- one whose video goes soon ----
  const LET = "fr.letGo", letGo = () => { try { return JSON.parse(localStorage.getItem(LET)) || []; } catch { return []; } };
  const leaving = () => BestMoments.leaving(goingNext(), letGo());
  // A dot on the page's name, until it's saved or let go.
  function dot() { $('.nav [data-route="highlights"]')?.classList.toggle("wants", !!leaving()); }
  function soon() {
    const el = $("#hs-soon"), x = leaving(); if (!el) return;
    el.innerHTML = !x ? "" : `<div class="hs-soon"><i class="shot" style="${art(x.s)}"></i><div><b>Keep this one?</b><p>The video of ${esc(Game.nameOf(x.s))}, ${esc(day(x.s))}, makes room for new games soon. "${esc(x.m.title)}" is in it, and you haven't saved it.</p></div><button class="btn" data-w>Watch</button><button class="btn primary" data-k>Save</button><button class="btn" data-n>Let it go</button></div>`;
    if (!x) return;
    BestMoments.pictures([[$("i", el), x]]);
    $("[data-w]", el).onclick = () => view(x);
    Picks.wireSave($("[data-k]", el), x, () => { soon(); list(); });
    $("[data-n]", el).onclick = () => { try { localStorage.setItem(LET, JSON.stringify([...letGo(), BestMoments.idOf(x)].slice(-200))); } catch {} dot(); soon(); };
  }

  // ---- the page ----
  async function render() {
    state.openMoment = null;
    setPage(`<div class="page hs-page" id="hl"></div>`);
    if (state.sessions && state.mapArt) draw();
    const gone = pageLeft(); await loadGames(); if (!gone()) draw();
  }
  const found = (o = {}) => BestMoments.find(state.sessions || [], { saved: F.show === "saved", sort: F.sort, map: F.map, ranked: F.ranked, order: F.order, days: TIMES.find((t) => t[0] === F.time)?.[2], ...o });
  function draw() {
    const host = $("#hl"); if (!host) return;
    const all = state.sessions || [], now = JSON.stringify([all.map((s) => [s.id, s.reading, (s.moments || []).map((m) => [m.at_ms, m.title, m.watch, m.saved, m.vote])]), Object.keys(state.mapArt || {}).length]);
    if (host._key === now) return; host._key = now;
    if (!all.some((s) => (s.moments || []).some((m) => m.watch || m.saved))) { host.innerHTML = all.some((s) => s.reading) ? `<div class="hm-none"><h1>Your highlights are on their way</h1><p>Your games are still being read. The best moments show up here when that's done.</p></div>` : `<div class="hm-none"><h1>No highlights yet</h1><p>The best moments of your games show up here. Save one and it stays for good.</p></div>`; return; }
    F.time ??= TIMES.find((t) => found({ days: t[2] }).length)?.[0] || "all";
    const maps = [...new Set(all.filter((s) => s.map && s.moments?.length).map((s) => s.map))].sort(); if (!maps.includes(F.map)) F.map = "";
    // The montage on top, and what is open, play on when only the list changed.
    const keep = $("#bn", host)?.hidden === false && found({ saved: false, sort: "", map: "", ranked: false, days: 0 }).length;
    if (keep) Banner.changed(); else { close(); Banner.stop(); host.innerHTML = `<div class="hs">${Banner.html()}<div id="hs-rest"></div></div>`; Banner.wire((it) => (it.x ? view(it.x) : film(it))); }
    $("#hs-rest", host).innerHTML = `<div id="hs-soon"></div>
      <div class="hs-bar"><div class="fb-tabs" role="tablist"><button role="tab" data-show="all">All highlights</button><button role="tab" data-show="saved">Saved</button></div><p class="hs-beta"><b>Beta</b><span>Highlights and the montage are still early, so some picks and cuts will be off.</span></p><div class="hs-order"><span></span><select data-pick="order" aria-label="Order">${ORDERS.map(([k, l]) => `<option value="${k}">${l}</option>`).join("")}</select><div class="hs-time" role="group" aria-label="From when">${TIMES.map(([k, l]) => `<button data-time="${k}">${l}</button>`).join("")}</div></div></div>
      <div class="hs-sorts"><button data-sort="">Everything</button>${SORTS.map(([k, l]) => `<button data-sort="${k}">${l}</button>`).join("")}<select data-pick="map" aria-label="Map"><option value="">Any map</option>${maps.map((m) => `<option value="${esc(m)}">${esc(mapLook(m).title)}</option>`).join("")}</select><button data-ranked>Ranked only</button></div><div id="hs-list"></div>`;
    for (const k of ["show", "time", "sort"]) $$(`[data-${k}]`, host).forEach((b) => (b.onclick = () => { F[k] = b.dataset[k]; if (k === "show") F.time = F.show === "saved" ? "all" : TIMES.find((t) => found({ days: t[2] }).length)?.[0] || "all"; shown = MORE; list(); }));
    $$("[data-pick]", host).forEach((b) => (b.onchange = () => { F[b.dataset.pick] = b.value; shown = MORE; list(); }));
    $("[data-ranked]", host).onclick = () => { F.ranked = !F.ranked; shown = MORE; list(); };
    soon(); list(); dot();
  }
  function list() {
    const host = $("#hl"), out = $("#hs-list"); if (!out) return;
    const l = found(), saved = F.show === "saved", kept = saved && !F.sort && F.time === "all" ? (state.sessions || []).filter((s) => s.kept && (!F.map || s.map === F.map) && (!F.ranked || s.mode === "Ranked")) : [];
    $$("[data-show]", host).forEach((b) => b.setAttribute("aria-selected", b.dataset.show === F.show));
    for (const k of ["time", "sort"]) $$(`[data-${k}]`, host).forEach((b) => pressed(b, b.dataset[k] === F[k]));
    pressed($("[data-ranked]", host), F.ranked); $$("[data-pick]", host).forEach((b) => { b.value = F[b.dataset.pick]; b.classList.toggle("on", b.dataset.pick === "map" && !!F.map); });
    $(".hs-order span", host).textContent = l.length ? `${l.length} ${l.length === 1 ? "clip" : "clips"}` : "";
    const any = saved && found({ sort: "", map: "", ranked: false, days: 0 }).length;
    out.innerHTML = `${l.length ? `<div class="hs-shelf">${l.slice(0, shown).map((x, i) => `<div class="hs-tile" data-goes="${esc(BestMoments.idOf(x))}"><button class="hs-clip" data-i="${i}" style="${art(x.s)}"><i class="shot"></i><em>${F.order === "new" ? "" : `<u>${i + 1}</u>`}${x.s.result === "victory" ? "<s>Won</s>" : ""}</em>${goesTag("Save")}<span><b>${Picks.best(x.s.moments)?.at_ms === x.m.at_ms ? Picks.STAR : ""}${esc(x.m.title)}</b><small>${esc(Game.nameOf(x.s))}, ${esc(day(x.s))}</small></span></button>${Picks.saveBtn(x.s.id, x.m, "small")}</div>`).join("")}</div>${l.length > shown ? `<button class="btn hs-more">Show more</button>` : ""}` : `<p class="hs-none">${saved && !any ? "Nothing saved yet. Press Save on a highlight and it stays here for good, with its video." : "No clips like that. Try another filter."}</p>`}
      ${kept.length ? `<h2 class="hs-h">Whole games you kept</h2><div class="hs-kept">${kept.map((s) => `<a class="hm-card" href="#/game/${esc(s.id)}"><i class="pic" style="${art(s)}"></i>${s.reading ? "" : Game.flag(s)}${Game.plate(s)}<small>${modeOnly(s)}, ${esc(day(s))}</small></a>`).join("")}</div>` : ""}`;
    const tiles = $$(".hs-clip", out);
    BestMoments.pictures(tiles.map((b) => [$("i", b), l[Number(b.dataset.i)]]));
    tiles.forEach((b) => {
      const x = l[Number(b.dataset.i)];
      b.onclick = () => view(x); Banner.card(b, x);
      // One taken off the saved list leaves it.
      Picks.wireSave(b.nextElementSibling, x, () => { soon(); if (saved) list(); });
    });
    paintGoing();
    const more = $(".hs-more", out); if (more) more.onclick = () => { shown += MORE; list(); };
    Game.fit(out);
  }

  // ---- large: what the clip and the montage share ----
  const CONTROLS = () => `<div class="hl-c"><button class="pc-btn" data-do="pp" title="Play or pause (Space)"></button><div class="hl-bar" role="slider" tabindex="0" aria-label="Where it is" aria-valuemin="0" aria-valuemax="100"><i></i></div><span class="vol"><button class="pc-btn" data-do="mute" title="Mute (M)"></button><input type="range" min="0" max="1" step="0.05" title="Volume" aria-label="Volume"></span><button class="pc-btn" data-do="fs" title="Full screen (F)">${ICON.fs}</button></div>`;
  const buttons = (el) => { $$("[data-do]", el).forEach((b) => (b.onclick = (e) => { act[b.dataset.do](); if (e.detail) b.blur(); })); el.onclick = (e) => { if (e.target === el) close(); }; };
  // to(part): to that part of it, 0 to 1.
  function controls(el, pic, to) {
    const bar = $(".hl-bar", el), range = $(".vol input", el);
    pic.onclick = () => act.pp(); pic.ondblclick = () => act.fs();
    bar.onpointerdown = (e) => { const go = (p) => { const r = bar.getBoundingClientRect(); to(Math.max(0, Math.min(.999, (p.clientX - r.left) / r.width))); }; bar.setPointerCapture(e.pointerId); go(e); bar.onpointermove = go; bar.onpointerup = bar.onpointercancel = () => (bar.onpointermove = null); };
    range.oninput = () => { Sound.vol = Number(range.value); Sound.muted = Sound.vol === 0; loud(); };
    icons(); if (!el.contains(document.activeElement)) bar.focus({ preventScroll: true });
  }
  function far(el, part, seconds) { const bar = $(".hl-bar", el), p = Math.max(0, Math.min(100, part * 100)); $("i", bar).style.width = p + "%"; bar.setAttribute("aria-valuenow", Math.round(p)); bar.setAttribute("aria-valuetext", `${Math.max(0, Math.round(seconds))} seconds in`); }

  // ---- the montage ----
  // Its own film, not a clip: no thumbs, no Save for good. With the game's sound
  // only. It's saved as a video like a clip.
  async function film(show) {
    const { title, small } = show;
    close(); const host = $("#hl"), back = document.activeElement, el = document.createElement("div");
    Banner.hold(true); el.className = "hs-view"; el.setAttribute("role", "dialog"); el.setAttribute("aria-modal", "true"); el.setAttribute("aria-label", title); el.style.setProperty("--va", "1.7778");
    el.innerHTML = `<div class="hs-in"><div class="hl-pic"><div class="rl"><i class="bn-f"></i></div>${CONTROLS()}</div>
      <div class="hs-t"><div class="say"><h2>${esc(title)}</h2><small>${esc(small)}</small></div><div class="hs-do">${Picks.filmButtons()}<button class="btn" data-do="close">Close</button></div></div></div>`;
    host.append(el); $(".hs", host).inert = true; Sound.muted = !!viewPrefs.get("muted");
    const mine = (cur = { el, back });
    buttons(el); document.onkeydown = keys; Picks.wire(el, null, async () => Film.plan(await Film.of(show)));
    const made = await Film.of(show).catch(() => null); if (cur !== mine) return; if (!made) { close(); return toast("That didn't work. Try it again."); }
    reel(el, made, mine, () => { close(); toast("Its videos aren't there anymore."); });
  }
  // Plays a film (ui/film.js) in the large player. at: from there, in seconds.
  function reel(el, made, mine, none, at = 0) {
    const pic = $(".rl", el); let was = null;
    const f = (cur.f = Banner.reel(pic, made, {
      time: (t, all) => { if (cur !== mine) return; far(el, t / all, t); if (was !== mine.f?.v.paused) { was = mine.f?.v.paused; icons(); } },
      shape: (a) => el.style.setProperty("--va", a.toFixed(4)), none: () => { if (cur === mine) none(); },
    }));
    cur.step = (s) => f.seek(f.abs() + s); icons(); controls(el, pic, (p) => f.seek(p * f.all)); if (at) f.seek(at);
  }

  // ---- one clip ----
  async function view(x) {
    close(); const host = $("#hl"), { m, s } = x, back = document.activeElement, el = document.createElement("div");
    Banner.hold(true); const v = await BestMoments.view(s); if (!host?.isConnected || cur) return;
    const ok = Picks.there(m, v.chunks), where = v.session.matches?.length ? Game.where(v.session, m) : "";
    el.className = "hs-view"; el.setAttribute("role", "dialog"); el.setAttribute("aria-modal", "true"); el.setAttribute("aria-label", m.title);
    el.innerHTML = `<div class="hs-in"><div class="hl-pic" style="${art(s)}">${ok ? CONTROLS() : `<p>The video of this one isn't there anymore.</p>`}</div>
      <div class="hs-t"><div class="say"><input class="hs-name" value="${esc(m.title)}" maxlength="40" spellcheck="false" aria-label="Its name" title="Click to give it your own name">${m.detail ? `<p>${esc(m.detail)}</p>` : ""}<small>${[Game.nameOf(s), day(s), where].filter(Boolean).map(esc).join(", ")}</small></div>
        <div class="hs-do">${ok ? `${Picks.marks(s.id, m, v.chunks, false)}${Picks.buttons(s.id, m)}<button class="btn" data-do="game">See it in the replay</button>` : ""}${Picks.saveBtn(s.id, m)}<button class="btn" data-do="close">Close</button></div></div></div>`;
    host.append(el); $(".hs", host).inert = true;
    cur = { x, m, el, f: null, back }; const mine = cur;
    buttons(el);
    Picks.wireSave($("[data-sv]", el), x, () => (mine.stale = true));
    const name = $(".hs-name", el);
    name.onkeydown = (e) => { e.stopPropagation(); if (e.key === "Escape") name.value = m.title; if (e.key === "Enter" || e.key === "Escape") name.blur(); };
    name.onchange = async () => { const to = name.value.trim(); if (to === m.title) return; if (await Picks.rename(s.id, m, to)) { mine.stale = true; if (!to) name.value = same(x)?.title || m.title; toast(to ? "Renamed." : "It has its own name back."); } else name.value = m.title; };
    document.onkeydown = keys;
    if (!ok) return $('[data-do="close"]', el).focus();
    // With "Intro and outro" on it plays as it's saved then: your team, the clip, your celebration.
    const box = () => $("[data-intro]", el), whole = () => (box()?.checked ? box()._add() : null), voices = () => Picks.how(s.id, m.at_ms) === "all"; let turn = 0;
    Picks.wire(el, () => open(true)); Picks.wireMarks(el, s.id, m, () => { Sound.as(Picks.how(s.id, m.at_ms)); if (mine.whole) run(mine.f?.abs()); else sound(); }, v);
    Sound.muted = !!viewPrefs.get("muted"); Sound.even(v.gains); Sound.as(Picks.how(s.id, m.at_ms)); evenVoices(v, () => cur === mine);
    box()?.addEventListener("change", () => run());
    run();
    // at: seconds into the whole of it.
    async function run(at = 0) {
      const me = ++turn, w = whole(), made = w && await Film.around(v, { from: m.start_ms, to: w.after ? w.out : m.end_ms, before: w.before, after: w.after, voices: voices() }).catch(() => null); if (cur !== mine || me !== turn) return;
      cur.f?.destroy(); cur.f = null; cur.whole = !!made; $(".hl-pic > :is(video, .rl)", el)?.remove(); $(".hl-pic", el).insertAdjacentHTML("afterbegin", made ? '<div class="rl"><i class="bn-f"></i></div>' : '<video playsinline preload="auto"></video>');
      if (made) reel(el, made, mine, () => toast("Its video isn't there anymore."), at); else plain(v, mine);
    }
  }
  // The clip alone, straight from its game's video.
  function plain(v, mine) {
    const { el, m } = mine, vid = $("video", el), f = cur.f = new Footage(vid, v.chunks, (abs) => { if (cur === mine && mine.f === f) onTime(abs); }, (why) => { if (why && cur === mine) toast(esc(why)); });
    f.home = m.start_ms; f.applySound();
    vid.onplay = vid.onpause = icons; controls(el, vid, (p) => f.seek(m.start_ms + p * (m.end_ms - m.start_ms)));
    cur.step = (s) => f.seek(Math.max(m.start_ms, Math.min(m.end_ms - 500, f.abs() + s * 1000)), undefined, s > 0 ? "on" : "back"); f.seek(m.start_ms, true);
  }
  const same = (x) => (state.sessions || []).find((s) => s.id === x.s.id)?.moments?.find((m) => m.at_ms === x.m.at_ms);
  function close() {
    if (!cur) return;
    const { el, back, stale } = cur; stop(); el.remove();
    const all = $("#hl .hs"); if (all) all.inert = false;
    if (stale) { soon(); list(); }
    Banner.hold(false);
    if (back?.isConnected) back.focus({ preventScroll: true });
  }
  // Its game, with this highlight playing there, or the clip tool open on it.
  function open(trim) { const { m, x } = cur; state.openMoment = { ...m, trim }; location.hash = "#/game/" + encodeURIComponent(x.s.id); }
  const loud = () => { viewPrefs.set("muted", Sound.muted); Sound.save(); cur.f.applySound(); icons(); };
  function onTime(abs) {
    const { m, f, el } = cur; if (!f || abs == null || f.v.seeking) return;
    if (abs >= m.end_ms) { f.v.pause(); f.seek(m.start_ms, false); return; } // over: ready to watch again
    far(el, (abs - m.start_ms) / (m.end_ms - m.start_ms), (abs - m.start_ms) / 1000);
  }
  function icons() {
    if (!cur?.f) return;
    const el = cur.el, off = Sound.muted || Sound.vol === 0, r = $(".vol input", el);
    $('[data-do="pp"]', el).innerHTML = cur.f.v.paused ? ICON.play : ICON.pause; $(".hl-pic", el).classList.toggle("still", cur.f.v.paused);
    $('[data-do="mute"]', el).innerHTML = ICON.vol(off ? 0 : Sound.vol < 0.5 ? 1 : 2);
    r.value = Sound.muted ? 0 : Sound.vol; r.style.setProperty("--v", r.value * 100 + "%");
  }
  const act = {
    pp: () => cur.f.toggle(),
    mute: () => { Sound.muted = !Sound.muted; if (!Sound.muted && Sound.vol === 0) Sound.vol = 0.5; loud(); },
    fs: () => toggleFullscreen($(".hl-pic", cur.el)),
    game: () => open(false),
    close,
  };
  function keys(e) {
    if (!cur || e.ctrlKey || e.metaKey || e.altKey || e.target.matches("input:not([type=range]), select, textarea")) return;
    const k = e.key.toLowerCase();
    if (k === "escape") { if (document.fullscreenElement) return; close(); }
    else if (!cur.f) return;
    else if (k === " ") { if (e.target.closest("button")) return; act.pp(); }
    else if ((k === "arrowleft" || k === "arrowright") && !e.target.matches("[type=range]")) cur.step((k === "arrowright" ? 1 : -1) * (e.shiftKey ? 1 : 5));
    else if (k === "m") act.mute();
    else if (k === "f") act.fs();
    else return;
    e.preventDefault();
  }
  // Off the page: nothing keeps playing or loading.
  function stop() { if (cur && document.onkeydown === keys) document.onkeydown = null; cur?.f?.destroy(); cur = null; Sound.as(null); }
  const sound = () => cur?.f?.applySound();
  return { render, draw, stop, sound, dot };
})();
if (typeof module !== "undefined") module.exports = { Showcase };
