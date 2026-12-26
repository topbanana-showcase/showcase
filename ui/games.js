"use strict";
// The Games page: every game by night, how full the storage is, and what goes
// soon. And the games that wait to be read, at the bottom of every page.
const Games = (() => {
  // Its best moment on top, by name and with the star if it's the highlight of
  // the match; the map where there is none.
  function card(s, live, v) {
    const w = when(s.started_ms), t = s.totals, id = esc(s.id), x = pictured(s), star = Picks.best(s.moments), n = (s.moments || []).filter((m) => m.watch).length;
    const nums = s.unread && !s.reading ? `<div class="gl-n" title="Open the game to see why">Stats not read</div>` : s.reading ? `<div class="gl-n reading-tag" data-id="${id}">${readingText(s.id)}</div>`
      : `<div class="gl-n">${[[t.elims, "elims"], [t.deaths, "deaths"], [t.assists, "assists"]].map(([v, l]) => `<span><b>${Game.num(v, s, [l])}</b> ${v === 1 ? l.slice(0, -1) : l}</span>`).join("")}</div>`;
    const size = s.footage_deleted ? `<span class="gl-size" title="The video was removed to make room. The stats stay.">No video</span>` : `<span class="gl-size">${s.footage_bytes ? gb(s.footage_bytes) : ""} <i class="vid-tag ${v.now?.[0] === s.id ? "on" : ""}" data-id="${id}">${small(s, v)}</i></span>${keepBtn(s)}`;
    return `<div class="game gl" role="link" tabindex="0" data-id="${id}" data-goes="${id}" style="${esc(mapVars(mapLook(s.map, s.id)))}">
      <i class="gl-pic"></i>${s.reading && !live ? "" : Game.flag(s, live)}${n ? `<em>${n} ${n === 1 ? "highlight" : "highlights"}</em>` : ""}${star ? `<strong title="Highlight of the match">${Picks.STAR}${esc(star.title)}</strong>` : ""}
      ${Game.plate(s)}${goesTag("Keep")}${nums}
      <div class="gl-foot"><span class="gl-when">${modeOnly(s)}, ${w.time}${s.points != null ? ` <b class="${(s.points ?? -1) >= 0 ? "up" : ""}" title="${Game.rsWhy(s)}">${Game.rs(s)}</b>` : ""}</span>${size}</div>${s.copy_in ? `<small title="${esc(s.copy_in)}">Copy in ${esc(s.copy_in)}</small>` : ""}<button class="del" title="Delete this game" aria-label="Delete this game">✕</button></div>`;
  }
  const pictured = (s) => { const l = (s.moments || []).filter((m) => m.watch && !(m.vote < 0)), m = Picks.best(l) || l[0]; return m ? { m, s } : null; };
  // A night in one line. Its rank score only when every ranked game's is known.
  function head(n) {
    const c = n.games.length, won = n.games.filter((s) => !s.reading && Game.went(s).c === "won").length, rk = n.games.filter((s) => s.mode === "Ranked"), rs = rk.length && rk.every((s) => s.points != null) ? rk.reduce((a, s) => a + s.points, 0) : null;
    return `<h2 class="gl-night"><b>${n.name}</b><span>${n.date}</span><span>${c} ${c === 1 ? "game" : "games"}${won ? `, ${won} ${won === 1 ? "win" : "wins"}` : ""}</span>${rs == null ? "" : `<span class="${rs > 0 ? "up" : ""}">${signed(rs)} RS</span>`}</h2>`;
  }
  // Videos made smaller once their stats are in: which one now, which wait,
  // which are done.
  function shrinking() {
    const s = state.status, all = state.sessions || [], now = s?.shrinking || null, wait = (s?.to_shrink || []).filter((id) => id !== now?.[0]);
    const done = all.filter((g) => g.was_bytes);
    return { now, wait, left: wait.length + (now ? 1 : 0), done, saved: done.reduce((a, g) => a + Math.max(0, g.was_bytes - g.footage_bytes), 0), paused: !!s?.game_running, game: (id) => all.find((g) => g.id === id) };
  }
  // The second line under a video's size. `v`: shrinking(), once for them all.
  function small(s, v) {
    return v.now?.[0] === s.id ? `shrinking ${v.now[1]}%` : s.was_bytes ? `was ${gb(s.was_bytes)}` : v.wait.includes(s.id) ? "to shrink" : "";
  }
  function draw() {
    const el = $("#dash-games"); if (!el || !state.sessions) return;
    const liveId = state.status?.live?.id, key = JSON.stringify([state.sessions, Object.keys(state.mapArt || {}), liveId, state.gamesLost]);
    if (el._key === key) return; el._key = key;
    if (!state.sessions.length) { el.innerHTML = `<div class="hm-none"><h1>${state.gamesLost ? "Your games couldn't be loaded" : "No games yet"}</h1><p>${state.gamesLost ? TRY_AGAIN : "Start THE FINALS with this icon on your desktop. Your game shows up here when it's over."}</p>${state.gamesLost ? "" : Marks.shortcut()}</div>`; return; }
    const v = shrinking(), at = document.activeElement?.closest?.(".gl")?.dataset.id, games = new Map(state.sessions.map((s) => [s.id, s]));
    el.innerHTML = BestMoments.nights(state.sessions).map((n) => `<section>${head(n)}<div class="games">${n.games.map((s) => card(s, s.id === liveId, v)).join("")}</div></section>`).join("");
    Game.fit(el); wireKeep(el);
    const shown = [];
    $$(".gl", el).forEach((r) => {
      const go = () => (location.hash = "#/game/" + encodeURIComponent(r.dataset.id)), x = pictured(games.get(r.dataset.id)), i = $(".gl-pic", r);
      r.onclick = (e) => { if (!e.target.closest(".del, .keep")) go(); };
      r.onkeydown = (e) => { if (e.key === "Enter" && e.target === r) go(); };
      $(".del", r).onclick = (e) => { e.stopPropagation(); deleteGame(r.dataset.id); };
      if (x) { shown.push([i, x]); BestMoments.hover(r, i, x); }
      if (r.dataset.id === at) r.focus({ preventScroll: true });
    });
    BestMoments.pictures(shown); paintGoing();
  }
  // All of them in one line, and how many more have room for their video
  // (null: not known yet).
  function howMany(all, left) {
    if (!all?.length) return "";
    const n = all.length, film = all.filter((g) => !g.footage_deleted && g.footage_bytes).length;
    return [`<b>${n}</b> ${n === 1 ? "game" : "games"}`, film === n ? (n === 1 ? "with video" : "all with video") : `<b>${film}</b> with video`, left == null ? "" : left ? `room for about <b>${left}</b> more` : "a new one takes the oldest one's place"].filter(Boolean).join(", ");
  }
  // How full it is, and what helps when it's nearly full.
  function room() {
    const el = $("#dash-storage"); if (!el) return;
    const s = state.status, used = s?.footage_gb ?? 0, cap = s?.cap_gb ?? state.settings?.storage_cap_gb ?? 15, n = state.settings ? SettingsPage.fits(Math.min(cap, s?.limit_gb ?? cap), { s: state.settings, rates: state.rates }) : 0;
    const left = state.settings && n ? SettingsPage.more(Math.min(cap, s?.limit_gb ?? cap) - used, { s: state.settings, rates: state.rates }) : null;
    redrawCard("#dash-storage", `<b>${gb(used * 1e9)}</b> of ${cap} GB used<span class="gl-all">${howMany(state.sessions, left)}</span><div class="meter" title="${n ? `Room for about ${n} ${n === 1 ? "game" : "games"} of 20 minutes` : ""}"><div style="width:${Math.min(100, (used / cap) * 100).toFixed(1)}%"></div></div>${storageNote()}`);
    const b = $("#to-next"); if (b) b.onclick = () => $(".gl.going")?.scrollIntoView({ behavior: Motion.off() ? "auto" : "smooth", block: "center" });
  }

  // The games that wait for their stats, first to last: the app reads one at a
  // time, and any of them can go first.
  const shown = () => (globalThis.innerWidth < 1280 ? 2 : 3);
  function line() {
    // The app's own order: one asked for goes first.
    const order = state.status?.to_read || [], place = (s) => (order.includes(s.id) ? order.indexOf(s.id) : order.length);
    const live = state.status?.live?.id, wait = (state.sessions || []).filter((s) => (s.reading || s.reading_again) && s.id !== live).sort((a, b) => place(a) - place(b) || a.started_ms - b.started_ms);
    if (!wait.length) return shrinkLine();
    const now = wait.find((s) => readingPct(s.id) != null), rest = wait.filter((s) => s !== now), p = now && readingPct(now.id);
    const name = (s) => `<a href="#/game/${esc(s.id)}"><b>${esc(Game.nameOf(s))}</b> <span>${when(s.started_ms).time}</span></a>`;
    return `<b class="q-tag">${now ? "Getting your stats" : "Waiting for its stats"}</b>${now ? `${name(now)}<i class="q-bar"><i style="width:${p}%"></i></i><span class="pct">${p}%</span>` : ""}${rest.length ? `${now ? `<span class="then">Then</span>` : ""}${rest.slice(0, shown()).map((s, i) => name(s) + (i ? `<button class="btn small" data-first="${esc(s.id)}">Do this one first</button>` : "")).join("")}${rest.length > shown() ? `<a class="more" href="#/games">and ${rest.length - shown()} more</a>` : ""}` : ""}`;
  }
  // With nothing left to read: the videos being made smaller.
  function shrinkLine() {
    const v = shrinking(), g = v.now && v.game(v.now[0]);
    if (!v.left || v.paused) return "";
    return `<b class="q-tag">Shrinking videos</b>${g ? `<a href="#/game/${esc(g.id)}"><b>${esc(Game.nameOf(g))}</b> <span>${when(g.started_ms).day}, ${when(g.started_ms).time}</span></a><i class="q-bar"><i style="width:${v.now[1]}%"></i></i><span class="pct">${v.now[1]}%</span>` : ""}<a class="more" href="#/games">${v.done.length} done, ${v.left} to go</a>`;
  }
  function queue() {
    const tags = $$(".vid-tag"), v = tags.length && shrinking(), games = new Map(tags.length ? (state.sessions || []).map((s) => [s.id, s]) : []);
    tags.forEach((el) => { const g = games.get(el.dataset.id), t = g ? small(g, v) : ""; if (el.textContent !== t) el.textContent = t; el.classList.toggle("on", v.now?.[0] === el.dataset.id); });
    let el = $("#queue"); const html = line();
    if (!html) { el?.remove(); return; }
    if (!el) { el = document.createElement("footer"); el.id = "queue"; document.body.append(el); }
    if (el._html === html) return; el._html = html; el.innerHTML = html;
    $$("[data-first]", el).forEach((b) => (b.onclick = () => { invoke("read_next", { id: b.dataset.first }); toast("This game will be read next"); }));
  }
  async function render() {
    state.openMoment = null;
    setPage(`<div class="page gl-page"><div id="dash-storage"></div><div id="dash-games"></div></div>`);
    updateLive(); draw();
    await loadGames();
  }
  return { render, draw, room, queue, line, shrinking, howMany };
})();
if (typeof module !== "undefined") module.exports = { Games };
