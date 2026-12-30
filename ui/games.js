"use strict";
// The Games page: every game by night, how full the storage is, and what goes
// soon. And the games that wait to be read, at the bottom of every page.
const Games = (() => {
  // Its best moment on top, by name and with the star if it's the highlight of
  // the match; the map where there is none.
  function card(s, live, v) {
    const w = when(s.started_ms), t = s.totals, id = esc(s.id), x = pictured(s), star = !BestMoments.together() && Picks.best(s.moments), n = (s.moments || []).filter((m) => m.watch).length;
    const nums = s.unread && !s.reading ? (s.no_stats ? `<div class="gl-n">Stats deleted</div>` : `<div class="gl-n" title="Open the game to see why">Stats not read</div>`) : s.reading ? `<div class="gl-n"><span class="reading-tag" data-id="${id}">${readingText(s.id)}</span>${live ? "" : readNowBtn(s.id)}</div>`
      : `<div class="gl-n">${[[t.elims, "elims"], [t.deaths, "deaths"], [t.assists, "assists"]].map(([v, l]) => `<span><b>${Game.num(v, s, [l])}</b> ${v === 1 ? l.slice(0, -1) : l}</span>`).join("")}</div>`;
    const size = s.footage_deleted ? `<span class="gl-size" title="The video was removed to make room. The stats stay.">No video</span>` : `<span class="gl-size">${s.footage_bytes ? gb(s.footage_bytes) : ""} <i class="vid-tag ${v.now?.[0] === s.id ? "on" : ""}" data-id="${id}">${small(s, v)}</i></span>${keepBtn(s)}`;
    return `<div class="game gl" role="link" tabindex="0" data-id="${id}" data-goes="${id}" style="${esc(mapVars(mapLook(s.map, s.id)))}">
      <i class="gl-pic"></i>${BestMoments.sign(s)}${s.reading && !live ? "" : Game.flag(s, live)}${n ? `<em>${n} ${n === 1 ? "highlight" : "highlights"}</em>` : ""}${star ? `<strong title="Highlight of the match">${Picks.STAR}${esc(star.title)}</strong>` : ""}
      ${Game.plate(s)}${goesTag("Save game")}${nums}
      <div class="gl-foot"><span class="gl-when">${modeOnly(s)}, ${w.time}${s.points != null ? ` <b class="${(s.points ?? -1) >= 0 ? "up" : ""}" title="${Game.rsWhy(s)}">${Game.rs(s)}</b>` : ""}</span>${size}</div>${s.copy_in ? `<small title="${esc(s.copy_in)}">Copy in ${esc(s.copy_in)}</small>` : ""}<button class="del" title="Delete" aria-label="Delete this game">✕</button></div>`;
  }
  // The game with its best three (BestMoments.way): under it, or beside it. A bot match
  // has its own too, whatever the switch in Settings says: there they fill up no list.
  const three = (s) => (s.reading ? [] : BestMoments.top(s));
  function block(s, live, v) {
    const l = three(s);
    return `<div class="gw" data-gw="${esc(s.id)}" style="--n:${l.length};${esc(mapVars(mapLook(s.map, s.id)))}">${card(s, live, v)}${l.length ? `<div class="gw-l">${l.map((x, i) => Showcase.tile(x, i, { goes: true, what: true })).join("")}</div>` : ""}</div>`;
  }
  // What a game shows and plays under the mouse, on Home too: the highlight of its
  // match, else the first of its highlights, which is the one with the most points.
  const pictured = (s) => { const l = (s.moments || []).filter((m) => m.watch && !(m.vote < 0)), m = Picks.best(l) || l[0]; return m ? { m, s } : null; };
  // Something of it plays under the mouse, a highlight or not (`whole` in ui/banner.js): its video is there and nobody reads in it.
  const plays = (s) => !!pictured(s) || !(s.footage_deleted || s.reading || s.id === state.status?.live?.id);
  // A night in one line. Its rank score only when every ranked game's is known, without those
  // still being read, as on Home (Stats.rank), and no win against bots.
  function head(n) {
    const c = n.games.length, won = n.games.filter((s) => !s.reading && !s.bots && Game.went(s).c === "won").length, rk = n.games.filter((s) => s.mode === "Ranked" && !s.reading && !s.no_stats), rs = rk.length && rk.every((s) => s.points != null) ? rk.reduce((a, s) => a + s.points, 0) : null;
    return `<h2 class="gl-night"><b>${n.name}</b><span>${n.date}</span><span>${c} ${c === 1 ? "game" : "games"}${won ? `, ${won} ${won === 1 ? "win" : "wins"}` : ""}</span>${rs == null ? "" : `<span class="${rs > 0 ? "up" : ""}">${signed(rs)} RS</span>`}</h2>`;
  }
  // Videos made smaller once their stats are in: which one now, which wait,
  // which are done.
  function shrinking() {
    const s = state.status, all = state.sessions || [], now = s?.shrinking || null, wait = (s?.to_shrink || []).filter((id) => id !== now?.[0]);
    const done = all.filter((g) => g.was_bytes);
    return { now, wait, failed: s?.shrink_failed || 0, left: wait.length + (now ? 1 : 0), done, saved: done.reduce((a, g) => a + Math.max(0, g.was_bytes - g.footage_bytes), 0), paused: !!s?.game_running, game: (id) => all.find((g) => g.id === id) };
  }
  // The second line under a video's size. `v`: shrinking(), once for them all.
  function small(s, v) {
    return v.now?.[0] === s.id ? `shrinking ${v.now[1]}%` : s.was_bytes ? `was ${gb(s.was_bytes)}` : v.wait.includes(s.id) ? "to shrink" : "";
  }
  function draw() {
    const el = $("#dash-games"); if (!el || !state.sessions) return;
    const liveId = state.status?.live?.id, key = JSON.stringify([state.sessions, Object.keys(state.mapArt || {}), liveId, state.gamesLost]);
    if (el._key === key) return; el._key = key;
    if (!state.sessions.length) { el.innerHTML = noGames("No games yet", "Your game shows up here when it's over."); montage(); return; }
    const v = shrinking(), at = document.activeElement?.closest?.(".gl")?.dataset.id, games = new Map(state.sessions.map((s) => [s.id, s])), nights = BestMoments.nights(state.sessions);
    const way = BestMoments.together() ? "with " + BestMoments.way() : "", html = new Map(nights.flatMap((n) => n.games).map((s) => [s.id, (way ? block : card)(s, s.id === liveId, v)]));
    const fresh = put(el, nights, way, html), shown = [];
    Game.fit(el); wireKeep(el);
    $$(".gl", el).forEach((r) => {
      const go = () => { state.plays = r.dataset.id; location.hash = "#/game/" + encodeURIComponent(r.dataset.id); }, x = pictured(games.get(r.dataset.id)), i = $(".gl-pic", r);
      r.onclick = (e) => { if (!e.target.closest(".del, .keep, [data-readnow]")) go(); };
      r.onkeydown = (e) => { if (e.key === "Enter" && e.target === r) go(); };
      $(".del", r).onclick = (e) => { e.stopPropagation(); deleteGame(r.dataset.id); };
      if (way ? plays(games.get(r.dataset.id)) && fresh(r) : x && fresh(r)) { if (way) Banner.game(r, games.get(r.dataset.id)); else { shown.push([i, x]); BestMoments.hover(r, i, x); } }
      if (r.dataset.id === at && document.activeElement !== r && !r.contains(document.activeElement)) r.focus({ preventScroll: true });
    });
    // Next in the player goes on through the night's, as they stand here.
    if (way) for (const sec of $$("section", el)) {
      const order = [], tiles = $$(".gw", sec).flatMap((g) => { const l = three(games.get(g.dataset.gw)); return $$(".hs-clip", g).map((b, i) => { order.push(l[i]); return [b, l[i]]; }); });
      for (const [b, x] of tiles) { b._x = x; if (fresh(b)) { shown.push([$("i", b), x]); Banner.below(b, () => b._x); } b.onclick = () => One.open(x, order); Picks.wireSave(b.nextElementSibling, x); }
    }
    BestMoments.pictures(shown); paintGoing(); Showcase.dot(); montage(); // (the first highlight there is brings it)
  }
  // On the page only what changed is drawn anew: a game that plays under your mouse plays on
  // while the app looks through another one, or while you keep it. What comes back says
  // whether a part of the page is new.
  const BUTTON = /<button class="(?:keep|btn sv)[^]*?<\/button>/g;
  function put(el, nights, way, html) {
    const shape = JSON.stringify([way, nights.map((n) => n.games.map((s) => s.id))]), was = el._html, made = new Set();
    el._html = html;
    if (el._shape !== shape || !$(".gl-night", el)) {
      el._shape = shape; el.innerHTML = nights.map((n) => `<section>${head(n)}<div class="games ${way}">${n.games.map((s) => html.get(s.id)).join("")}</div></section>`).join("");
      return () => true;
    }
    const anew = (old, text) => { const t = document.createElement("div"); t.innerHTML = text; const now = t.children[0]; old.after(now); old.remove(); return now; };
    $$("section", el).forEach((sec, i) => { const h = $(".gl-night", sec), text = head(nights[i]); if (sec._head !== text) { sec._head = text; anew(h, text); } });
    for (const one of $$(way ? ".gw" : ".gl", el)) {
      const id = one.dataset.gw || one.dataset.id, a = was.get(id), b = html.get(id); if (a === b) continue;
      if (a.replace(BUTTON, "") !== b.replace(BUTTON, "")) { made.add(anew(one, b)); continue; }
      // Only Keep or Save changed.
      const to = b.match(BUTTON) || []; $$(".keep, .sv", one).forEach((k, i) => { const on = document.activeElement === k, now = anew(k, to[i]); if (on) now.focus({ preventScroll: true }); });
    }
    return (e) => [...made].some((m) => m.contains(e));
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
    redrawCard("#dash-storage", `<b>${gb(used * 1e9)}</b> of ${cap} GB used<span class="gl-all">${howMany(state.sessions, left)}</span><div class="meter" title="${n ? `Room for about ${n} ${n === 1 ? "game" : "games"} of 20 minutes` : ""}"><div style="width:${Math.min(100, (used / cap) * 100).toFixed(1)}%"></div></div>${storageNote()}${older().ids.length ? `<button class="btn small" id="clear-old">Clear older videos</button>` : ""}${state.settings?.limit_asks ? "" : `<p class="gl-room">${SettingsPage.ROOM}</p>`}`);
    const c = $("#clear-old"); if (c) c.onclick = () => clearOlder(c);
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
    return `<b class="q-tag">${now ? "Getting your stats" : "Waiting for its stats"}</b>${now ? `${name(now)}<i class="q-bar"><i style="width:${p}%"></i></i><span class="pct">${p}%</span>` : ""}${rest.length ? `${now ? `<span class="then">Then</span>` : ""}${rest.slice(0, shown()).map((s) => name(s) + (canReadNow(s.id) ? readNowBtn(s.id) : "")).join("")}${rest.length > shown() ? `<a class="more" href="#/games">and ${rest.length - shown()} more</a>` : ""}` : ""}`;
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
  }
  async function render() {
    state.openMoment = null;
    setPage(`<div class="page gl-page" id="gl"><div id="gl-top"></div>${BestMoments.together() ? `<div class="gl-side"><div id="dash-storage"></div><p class="hs-beta"><b>Beta</b><span>Highlights and the montage are still early, so some picks and cuts will be off.</span></p></div>` : `<div id="dash-storage"></div>`}<div id="dash-games"></div></div>`);
    if (BestMoments.together()) { const g = $("#gl"), o = new ResizeObserver(() => (g.isConnected ? requestAnimationFrame(fit) : o.disconnect())); /* in the next picture: it changes what is watched here */ o.observe(g); o.observe(g.closest("main")); }
    updateLive(); draw(); montage();
    const gone = pageLeft(); await loadGames(); if (gone()) return; montage();
    if (typeof Dial !== "undefined" && BestMoments.together()) Dial.page(); // TEMPORARY-DIAL
  }
  // The first row of games is in the window with its highlights: the montage gets smaller
  // for it (--f), all of it alike, so what's in it (a Heavy, your team's name) stays in it.
  // A game's picture always has the shape of a video, for the montage it plays.
  const LARGE = .8, LEAST = .56, LOW = 262;
  function fit() {
    const page = $("#gl"), main = page?.closest("main"), games = $$("#gl .gw"); if (!main || !games.length) return;
    const full = 456 * Math.min(main.clientWidth / 1490, (innerHeight * .58) / 470, 1.5), is = parseFloat(page.style.getPropertyValue("--f")) || LARGE;
    // As it would be at its largest, told from how it is now: to try that first is two layouts more.
    const at = games.map((g) => g.getBoundingClientRect()), row = Math.max(...at.filter((r) => Math.abs(r.top - at[0].top) < 4).map((r) => r.bottom)), over = row + main.scrollTop - main.getBoundingClientRect().top - main.clientHeight + 8 + full * (LARGE - is);
    const f = Math.max(LEAST, Math.min(LARGE, LARGE - over / full)); if (f.toFixed(3) !== is.toFixed(3) || !page.style.getPropertyValue("--f")) page.style.setProperty("--f", f.toFixed(3)); page.classList.toggle("low", full * f < LOW);
  }
  // The montage, on top of the games it is made of. With one of its highlights gone it's made
  // anew at once: it played on with a game you had just deleted. A new one is in it the next
  // time around, the first one there is brings it, and without any game it goes. With the
  // video of every game deleted a line says why nothing plays, and what to do about it.
  function montage() {
    const el = $("#gl-top"); if (!el || !BestMoments.together() || !state.sessions || !state.mapArt) return;
    const now = BestMoments.find(BestMoments.mine(state.sessions), { all: true }).map(BestMoments.idOf), was = el._of || [];
    if (el.firstChild) {
      if (state.sessions.length && was.every((id) => now.includes(id)) && (was.length || !now.length)) { if (now.length > was.length) { el._of = now; Banner.again(); } return; }
      Banner.stop(); el.innerHTML = "";
    }
    if (!state.sessions.length) return;
    el._of = now; el.innerHTML = Banner.html(); Banner.dress($(".brand-mark")); fit(); Banner.wire((it) => (it.x ? One.open(it.x, [it.x]) : Montage.open(it)));
    if (!now.length && BestMoments.mine(state.sessions).some((s) => s.footage_deleted && s.moments?.length)) el.insertAdjacentHTML("beforeend", `<p class="hs-none">No montage right now. It's made from the videos still here. Saved highlights stay.</p>`);
  }
  // "Clear older videos": the games from before the last night played, but for those that
  // are kept, still to be read or in another folder.
  function older() {
    const all = (state.sessions || []).filter((s) => !s.older), night = BestMoments.nights(all)[0], last = new Set(night?.games.map((s) => s.id));
    return { night: night?.name || "", ids: all.filter((s) => s.goes != null && !last.has(s.id) && !s.reading && !s.reading_again).map((s) => s.id), kept: all.filter((s) => s.kept && s.footage_bytes > 0).length };
  }
  function olderHtml(o, [bytes, n]) {
    const night = o.night.replace(/^(Tonight|Today|Last night|Yesterday)$/, (t) => t.toLowerCase());
    return `<h2 id="ask-t">Clear older videos?</h2><p>The full ${n === 1 ? "video of 1 game" : `videos of ${n} games`} from before ${night} ${n === 1 ? "goes" : "go"}. That frees <b>${gb(bytes)}</b>.</p>
      <p>${o.night}'s games stay. So do all stats, every highlight${o.kept ? ` and the ${o.kept === 1 ? "game" : `${o.kept} games`} you saved` : ""}. Highlights you gave a thumbs down go.</p>
      <div class="ask-btns"><button class="btn primary" value="1">Clear ${n === 1 ? "it" : "them"}</button><button class="btn ghost" value="" autofocus>Cancel</button></div>`;
  }
  async function clearOlder(b) {
    const o = older(); b.disabled = true;
    try {
      const frees = await invoke("clear_frees", { ids: o.ids });
      if (!frees[1]) toast("Nothing to clear right now.");
      else if (await ask(olderHtml(o, frees))) {
        toast("Setting the highlights aside, then the videos go.", 60000);
        const n = await invoke("clear_videos", { ids: o.ids });
        toast(`Cleared. ${n === 1 ? "1 game keeps" : `${n} games keep`} ${n === 1 ? "its" : "their"} stats and highlights.`);
        await loadGames();
      }
    } catch (e) { toast(esc(e)); }
    b.disabled = false;
  }
  return { render, draw, room, older, olderHtml, queue, line, shrinking, howMany, pictured, plays };
})();
if (typeof module !== "undefined") module.exports = { Games };
