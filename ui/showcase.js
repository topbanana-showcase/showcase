"use strict";
// Highlights: every one whose video is there, to filter, and the ones you saved.
// A click opens the player on one (ui/player.js). On top plays a montage
// (ui/banner.js), and Watch opens that one large.
const Showcase = (() => {
  const SORTS = [["steal", "Steals"], ["wipe", "Team wipes"], ["elims", "3+ elims"], ["revive", "Revives"], ["alone", "Last alive"], ["late", "Last second"]];
  const ORDERS = [["best", "Best first"], ["new", "Newest first"], ["worst", "Worst first"]];
  const TIMES = [["week", "This week", 7], ["month", "This month", 30], ["all", "All time", 0]];
  const MORE = 60; // so many at once
  // What is picked, until the app closes. time: null until it's known which has any.
  const F = { show: "all", sort: "", map: "", ranked: false, order: "best", time: null };
  let cur = null; // the montage, while it is open: { el, f, back }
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

  // A highlight as a card, here and in the player. rank: its place. goes: it says so when its video goes soon.
  const tile = (x, i, { rank = "", goes = false, what = false } = {}) => `<div class="hs-tile"${goes ? ` data-goes="${esc(BestMoments.idOf(x))}"` : ""}><button class="hs-clip" data-i="${i}" style="${art(x.s)}"><i class="shot"></i><em>${rank && `<u>${rank}</u>`}${x.s.result === "victory" ? "<s>Won</s>" : ""}</em>${goes ? goesTag("Save") : ""}<span><b>${Picks.best(x.s.moments)?.at_ms === x.m.at_ms ? Picks.STAR : ""}${esc(x.m.title)}</b><small>${what && x.m.detail ? esc(x.m.detail) : `${esc(Game.nameOf(x.s))}, ${esc(day(x.s))}`}</small></span></button>${Picks.saveBtn(x.s.id, x.m, "small")}</div>`;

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
    const all = state.sessions || [], now = JSON.stringify([all.map((s) => [s.id, s.reading, (s.moments || []).map((m) => [m.at_ms, m.title, m.watch, m.saved, m.vote])]), Object.keys(state.mapArt || {}).length, playedGames().length]);
    if (host._key === now) return; host._key = now;
    if (!playedGames().length) { host.innerHTML = noGames("No highlights yet", "Your best moments show up here a few minutes after the game."); return; }
    if (!all.some((s) => (s.moments || []).some((m) => m.watch || m.saved))) return none(host, all.some((s) => s.reading));
    F.time ??= TIMES.find((t) => found({ days: t[2] }).length)?.[0] || "all";
    const maps = [...new Set(all.filter((s) => s.map && s.moments?.length).map((s) => s.map))].sort(); if (!maps.includes(F.map)) F.map = "";
    // The montage on top, and what is open, play on when only the list changed.
    const keep = $("#bn", host)?.hidden === false && found({ saved: false, sort: "", map: "", ranked: false, days: 0 }).length;
    if (keep) Banner.again(); else top(host);
    $("#hs-rest", host).innerHTML = `<div id="hs-soon"></div>
      <div class="hs-bar"><div class="fb-tabs" role="tablist"><button role="tab" data-show="all">All highlights</button><button role="tab" data-show="saved">Saved</button></div><p class="hs-beta"><b>Beta</b><span>Highlights and the montage are still early, so some picks and cuts will be off.</span></p><div class="hs-order"><span></span><button id="hs-filter" popovertarget="hs-pop" aria-haspopup="true" title="Pick what shows here"></button>
        <div id="hs-pop" popover><div class="hs-kinds" role="group" aria-label="Kind"><button data-sort="">Everything</button>${SORTS.map(([k, l]) => `<button data-sort="${k}">${l}</button>`).join("")}</div><label>Map<select data-pick="map"><option value="">Any map</option>${maps.map((m) => `<option value="${esc(m)}">${esc(mapLook(m).title)}</option>`).join("")}</select></label><label>Ranked only<input type="checkbox" role="switch" class="se-sw" data-ranked></label></div><select data-pick="order" aria-label="Order">${ORDERS.map(([k, l]) => `<option value="${k}">${l}</option>`).join("")}</select><div class="hs-time" role="group" aria-label="From when">${TIMES.map(([k, l]) => `<button data-time="${k}">${l}</button>`).join("")}</div></div></div><div id="hs-list"></div>`;
    for (const k of ["show", "time", "sort"]) $$(`[data-${k}]`, host).forEach((b) => (b.onclick = () => { F[k] = b.dataset[k]; if (k === "show") F.time = F.show === "saved" ? "all" : TIMES.find((t) => found({ days: t[2] }).length)?.[0] || "all"; shown = MORE; list(); }));
    $$("[data-pick]", host).forEach((b) => (b.onchange = () => { F[b.dataset.pick] = b.value; shown = MORE; list(); }));
    $("[data-ranked]", host).onchange = (e) => { F.ranked = e.target.checked; shown = MORE; list(); };
    soon(); list(); dot();
    if (typeof Dial !== "undefined") Dial.page(); // TEMPORARY-DIAL
  }
  function top(host, hello) { close(); Player.close(); Banner.stop(); host.innerHTML = `<div class="hs">${Banner.html()}<div id="hs-rest"></div></div>`; Banner.wire((it) => (it.x ? view(it.x) : film(it)), hello); }
  // Games, but no highlight yet: your team walks out on top (ui/banner.js). Without
  // that on video it's only said.
  function none(host, reading) {
    const [title, small, more] = reading ? ["Your highlights are on their way", "Your games are still being read", "Your games are still being read. The best moments show up here when that's done."] : ["No highlights yet", "Your first one shows up here after a game", "The best moments of your games show up here. Save one and it stays for good."];
    const hello = { games: playedGames(), title, small, none() { Banner.stop(); host.innerHTML = `<div class="hm-none"><h1>${title}</h1><p>${more}</p></div>`; } };
    if ($("#bn", host)?.hidden === false && !$("#hs-list", host)) Banner.again(hello); else top(host, hello);
  }
  function list() {
    const host = $("#hl"), out = $("#hs-list"); if (!out) return;
    const l = found(), saved = F.show === "saved", kept = saved && !F.sort && F.time === "all" ? (state.sessions || []).filter((s) => s.kept && (!F.map || s.map === F.map) && (!F.ranked || s.mode === "Ranked")) : [];
    $$("[data-show]", host).forEach((b) => b.setAttribute("aria-selected", b.dataset.show === F.show));
    for (const k of ["time", "sort"]) $$(`[data-${k}]`, host).forEach((b) => pressed(b, b.dataset[k] === F[k]));
    $("[data-ranked]", host).checked = F.ranked;
    // What is picked in it stands on the button.
    const behind = [SORTS.find(([k]) => k === F.sort)?.[1], F.map && mapLook(F.map).title, F.ranked && "Ranked"].filter(Boolean), fb = $("#hs-filter", host);
    fb.innerHTML = `<b>${esc(behind.join(", ") || "Everything")}</b><svg viewBox="0 0 12 8" width="11" height="8" aria-hidden="true"><path d="M1 1.5l5 5 5-5" fill="none" stroke="currentColor" stroke-width="2"/></svg>`; pressed(fb, !!behind.length);
    $$("[data-pick]", host).forEach((b) => { b.value = F[b.dataset.pick]; b.classList.toggle("on", b.dataset.pick === "map" && !!F.map); });
    $(".hs-order span", host).textContent = l.length ? `${l.length} ${l.length === 1 ? "clip" : "clips"}` : "";
    const any = saved && found({ sort: "", map: "", ranked: false, days: 0 }).length;
    out.innerHTML = `${l.length ? `<div class="hs-shelf">${l.slice(0, shown).map((x, i) => tile(x, i, { rank: F.order === "new" ? "" : i + 1, goes: true })).join("")}</div>${l.length > shown ? `<button class="btn hs-more">Show more</button>` : ""}` : `<p class="hs-none">${saved && !any ? "Nothing saved yet. Press Save on a highlight and it stays here for good, with its video." : "No clips like that. Try another filter."}</p>`}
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

  // Opens the player on one: Next goes on through the list as it is here, or, from a
  // picture that isn't in it, nowhere. Closed again, the page shows what was changed.
  function view(x) { const l = found(), id = BestMoments.idOf(x); Player.open(x, l.some((y) => BestMoments.idOf(y) === id) ? l : [x], draw); }

  // ---- the montage, large ----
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

  // Its own film, not a clip: no thumbs, no Save for good. With the game's sound
  // only. It's saved as a video like a clip.
  async function film(show) {
    const { title, small } = show;
    close(); const host = $("#hl"), back = document.activeElement, el = document.createElement("div");
    Banner.hold(true); el.className = "hs-view"; el.setAttribute("role", "dialog"); el.setAttribute("aria-modal", "true"); el.setAttribute("aria-label", title); el.style.setProperty("--va", "1.7778");
    el.innerHTML = `<div class="hs-in"><div class="hl-pic"><div class="rl"><i class="bn-f"></i></div>${CONTROLS()}</div>
      <div class="hs-t"><div class="say"><h2>${esc(title)}</h2><small>${esc(small)}</small></div><div class="hs-do">${Picks.filmButtons()}<button class="btn" data-do="close">Close</button></div></div></div>`;
    host.append(el); $(".hs", host).inert = true; Sound.muted = !!viewPrefs.get("muted");
    const mine = (cur = { el, back }); Over.open(close);
    buttons(el); document.onkeydown = keys; Picks.wire(el, null, async () => Film.plan(await Film.of(show)));
    const made = await Film.of(show).catch(() => null); if (cur !== mine) return; if (!made) { close(); return toast("That didn't work. Try it again."); }
    // Plays it (ui/film.js).
    const pic = $(".rl", el); let was = null;
    const f = (cur.f = Banner.reel(pic, made, {
      time: (t, all) => { if (cur !== mine) return; far(el, t / all, t); if (was !== mine.f?.v.paused) { was = mine.f?.v.paused; icons(); } },
      shape: (a) => el.style.setProperty("--va", a.toFixed(4)), none: () => { if (cur === mine) { close(); toast("Its videos aren't there anymore."); } },
    }));
    icons(); controls(el, pic, (p) => f.seek(p * f.all));
  }

  function close() {
    if (!cur) return;
    const { el, back } = cur; Over.closed(); shut(); el.remove();
    const all = $("#hl .hs"); if (all) all.inert = false;
    Banner.hold(false);
    if (back?.isConnected) back.focus({ preventScroll: true });
  }
  const loud = () => { viewPrefs.set("muted", Sound.muted); Sound.save(); cur.f.applySound(); icons(); };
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
    close,
  };
  function keys(e) {
    if (!cur || e.ctrlKey || e.metaKey || e.altKey || e.target.matches("input:not([type=range]), select, textarea")) return;
    const k = e.key.toLowerCase();
    if (k === "escape") { if (document.fullscreenElement) return; close(); }
    else if (!cur.f) return;
    else if (k === " ") { if (e.target.closest("button")) return; act.pp(); }
    else if ((k === "arrowleft" || k === "arrowright") && !e.target.matches("[type=range]")) cur.f.seek(cur.f.abs() + (k === "arrowright" ? 1 : -1) * (e.shiftKey ? 1 : 5));
    else if (k === "m") act.mute();
    else if (k === "f") act.fs();
    else return;
    e.preventDefault();
  }
  function shut() { if (cur && document.onkeydown === keys) document.onkeydown = null; cur?.f?.destroy(); cur = null; }
  // Off the page: nothing keeps playing or loading.
  function stop() { shut(); Player.leave(); }
  return { render, draw, stop, dot, tile, day };
})();
if (typeof module !== "undefined") module.exports = { Showcase };
