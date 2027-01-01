"use strict";
// Highlights: every one whose video is there, to filter, and the ones you saved.
// A click opens the player on one (ui/one.js). On top plays a montage
// (ui/banner.js), and Watch opens that one (ui/montage.js).
const Showcase = (() => {
  const SORTS = [["steal", "Steals"], ["wipe", "Team wipes"], ["elims", "3+ elims"], ["revive", "Revives"], ["alone", "Last alive"], ["late", "Last second"]];
  const ORDERS = [["best", "Best first"], ["new", "Newest first"]];
  const TIMES = [["week", "This week", 7], ["month", "This month", 30], ["all", "All time", 0]];
  const MORE = 60; // so many at once
  const OFF = "Highlights from bot matches are off", HOW = OFF + ". You can turn them on in Settings, under Video, More.";
  // What is picked, until the app closes. time: null until it's known which has any.
  const F = { show: "all", sort: "", map: "", ranked: false, order: "best", time: null };
  let shown = MORE, kind = "clips"; // kind: what of the page Saved is open, highlights, montages or games
  // Saved highlights stand in weeks, and what is older in months.
  function since(ms) {
    const t = new Date(), monday = new Date(t.getFullYear(), t.getMonth(), t.getDate() - ((t.getDay() + 6) % 7)).getTime(), d = new Date(ms); if (ms >= monday) return "This week"; if (ms >= monday - 7 * 864e5) return "Last week";
    return d.toLocaleDateString("en-US", { month: "long", ...(d.getFullYear() === t.getFullYear() ? {} : { year: "numeric" }) });
  }
  const art = (s) => esc(mapVars(mapLook(s.map, s.id)));
  const day = (s) => { const w = when(s.started_ms); return `${w.day.replace(/^(Today|Yesterday)$/, (d) => d.toLowerCase())} at ${w.time}`; }; // always after a name
  const pressed = (el, on) => el.setAttribute("aria-pressed", on);

  // ---- one whose video goes soon ----
  const LET = "fr.letGo", letGo = () => { try { return JSON.parse(localStorage.getItem(LET)) || []; } catch { return []; } };
  const leaving = () => BestMoments.leaving(goingNext(), letGo());
  const keepLet = (l) => { try { localStorage.setItem(LET, JSON.stringify(l.slice(-200))); } catch {} };
  // A dot on Games: there it says Goes soon and has Save on it. Once you were there you know, and the dot is gone.
  function dot() {
    const nav = $(`.nav [data-route="${BestMoments.together() ? "games" : "highlights"}"]`); let x = leaving();
    if (BestMoments.together() && location.hash === "#/games") for (let n = 0; x && n < 50; n++) { keepLet([...letGo(), BestMoments.idOf(x)]); x = leaving(); }
    if (!nav) return; nav.classList.toggle("wants", !!x); nav.title = x ? "A highlight you haven't saved will be deleted soon" : "";
  }
  function soon() {
    const el = $("#hs-soon"), x = BestMoments.together() ? null : leaving(); if (!el) return; // on Saved it had no place: what goes isn't saved
    el.innerHTML = !x ? "" : `<div class="hs-soon"><i class="shot" style="${art(x.s)}"></i><div><b>Save this one?</b><p>The video of ${esc(Game.nameOf(x.s))}, ${esc(day(x.s))}, will soon be deleted to make room for new games. "${esc(x.m.title)}" is from that game, and you haven't saved it.</p></div><button class="btn" data-w>Watch</button><button class="btn primary" data-k>Save</button><button class="btn" data-n>Let it go</button></div>`;
    if (!x) return;
    BestMoments.pictures([[$("i", el), x]]);
    $("[data-w]", el).onclick = () => view(x);
    Picks.wireSave($("[data-k]", el), x, () => { soon(); list(); });
    const put = (l) => { keepLet(l); dot(); soon(); }, id = BestMoments.idOf(x);
    $("[data-n]", el).onclick = async () => { put([...letGo(), id]); if (await undone("Let go")) put(letGo().filter((y) => y !== id)); };
  }

  // A highlight as a card, here and in the player. rank: its place. goes: it says so when its video goes soon.
  // saved: on the page Saved, which says so when the app saved it, not you, and has the way out.
  // The highlight of the match has its star in a gold tag, with its place if it has one, and a gold frame.
  const tile = (x, i, { rank = "", goes = false, what = false, saved = false } = {}) => { const star = Picks.best(x.s.moments)?.at_ms === x.m.at_ms; return `<div class="hs-tile" data-hl="${esc(BestMoments.idOf(x))}"${goes ? ` data-goes="${esc(BestMoments.idOf(x))}"` : ""}><button class="hs-clip${star ? " gold" : ""}" data-i="${i}" style="${art(x.s)}"><i class="shot"></i><em>${star ? `<u class="g" title="Gold star highlight">${Picks.STAR}${rank}</u>` : rank && `<u>${rank}</u>`}${x.s.result === "victory" ? "<s>Won</s>" : ""}</em>${goes ? goesTag("Save") : ""}<span><b>${esc(x.m.title)}</b><small>${what && x.m.detail ? esc(x.m.detail) : `${esc(Game.nameOf(x.s))}, ${esc(day(x.s))}`}${saved && x.m.by_app ? ", <i>saved by the app</i>" : ""}</small></span></button>${saved ? Picks.savedMark(Picks.key(x.s.id, x.m.at_ms), "highlight") : Picks.saveBtn(x.s.id, x.m, "small")}</div>`; };

  // ---- on top of Saved ----
  // The ones you saved, one after another and by chance, another one first each time the page opens (the
  // owner, 30 December and 1 January: "so you can just keep watching different highlights"). None comes
  // again before all of them had their turn. Turned around, so nobody takes the page for Games: the video left, the words right, its bars and doors
  // the other way, and the Saved sign for the logo. Gone from Saved, and the next one plays.
  const TOP = "fr.savedTop"; let up = null; // up: the last few that were handed out, the newest at the end
  function crown() {
    const host = $("#hs-top"); if (!host) return;
    const l = found({ saved: true, sort: "", map: "", ranked: false, days: 0 }).filter((x) => x.m.watch && !x.m.missed), id = BestMoments.idOf; if (up && host.firstChild && up.every((u) => l.some((x) => id(x) === u))) return (all = l);
    // One of those is off Saved: on with the one that plays, if that isn't it.
    const on = up && Banner.now(), stays = on && l.find((x) => id(x) === id(on));
    Banner.stop(); host.innerHTML = ""; up = null; if (!l.length) return; all = l; up = [];
    let was = ""; try { was = localStorage.getItem(TOP); } catch {}
    let left = stays ? [id(stays)] : [], first = true;
    const next = () => {
      left = left.filter((u) => all.some((x) => id(x) === u));
      if (!left.length) { left = all.map((x) => [Math.random(), id(x)]).sort((a, b) => a[0] - b[0]).map((x) => x[1]); if (left[0] === was) left.push(left.shift()); }
      was = left.shift(); up = [...up, was].slice(-4); if (first) try { localStorage.setItem(TOP, was); } catch {} first = false;
      return all.find((x) => id(x) === was);
    };
    const sign = document.createElement("i"); sign.innerHTML = ICON.mark; host.innerHTML = Banner.html(true); Banner.dress(sign.firstElementChild, $(".brand-mark")); $("#bn").classList.add("turn");
    Banner.wire((it) => view(it.x), null, next);
  }
  let all = []; // what is saved now

  // ---- the page ----
  async function render() {
    state.openMoment = null; up = null;
    setPage(`<div class="page hs-page" id="hl"></div>`);
    if (state.sessions && state.mapArt) draw();
    const gone = pageLeft(); await Promise.all([loadGames(), Montage.load()]); if (!gone()) draw();
  }
  const fills = () => `Click Save on a highlight to keep it here, along with its video.${state.settings?.save_stars === false ? "" : " Gold star highlights are saved automatically."}`;
  // A saved one is always in Saved, whatever game it is from.
  const from = (saved) => (saved ? state.sessions || [] : BestMoments.mine(state.sessions || []));
  const found = (o = {}) => BestMoments.find(from(o.saved ?? F.show === "saved"), { saved: F.show === "saved", sort: F.sort, map: F.map, ranked: F.ranked, order: F.order, days: TIMES.find((t) => t[0] === F.time)?.[2], ...o });
  function draw() {
    const host = $("#hl"); if (!host) return;
    if (BestMoments.together() && F.show !== "saved") Object.assign(F, { show: "saved", time: "all", order: "new" });
    const all = state.sessions || [], mine = BestMoments.mine(all), now = JSON.stringify([all.map((s) => [s.id, s.reading, s.kept, (s.moments || []).map((m) => [m.at_ms, m.title, m.watch, m.saved, m.by_app, m.vote])]), Object.keys(state.mapArt || {}).length, playedGames().length, Montage.saved().map((k) => [k.id, k.path, k.failed, k.later])]);
    if (host._key === now) return; host._key = now;
    if (!playedGames().length && !(BestMoments.together() && Montage.saved().length)) { if (up) { Banner.stop(); up = null; } host.innerHTML = BestMoments.together() ? noGames("Nothing saved yet", fills()) : noGames("No highlights yet", "Your highlights show up here a few minutes after the game."); return; }
    if (!all.some((s) => (s.moments || []).some((m) => (m.watch && mine.includes(s)) || m.saved)) && !BestMoments.together()) return none(host, all.some((s) => s.reading));
    F.time ??= TIMES.find((t) => found({ days: t[2] }).length)?.[0] || "all";
    const maps = [...new Set(all.filter((s) => s.map && (mine.includes(s) ? s.moments?.length : s.moments?.some((m) => m.saved))).map((s) => s.map))].sort(); if (!maps.includes(F.map)) F.map = "";
    // The montage on top, and what is open, play on when only the list changed.
    const keep = $("#bn", host)?.hidden === false && found({ saved: false, sort: "", map: "", ranked: false, days: 0 }).length;
    if (BestMoments.together()) { if (!$("#hs-top", host)) host.innerHTML = `<div class="hs own"><div id="hs-top"></div><div id="hs-rest"></div></div>`; crown(); } else if (keep) Banner.again(); else top(host);
    $("#hs-rest", host).innerHTML = `<div id="hs-soon"></div>
      <div class="hs-bar">${BestMoments.together() ? `<div class="fb-tabs" role="tablist" id="hs-kind"></div>` : `<div class="fb-tabs" role="tablist"><button role="tab" data-show="all">All highlights</button><button role="tab" data-show="saved">Saved</button></div>`}<p class="hs-beta"><b>Beta</b><span>Highlights and the montage are still being worked on, so some of them won't be great yet.</span></p><div class="hs-order"><span></span><div class="hs-at"><button id="hs-filter" popovertarget="hs-pop" aria-haspopup="true" title="Pick what shows here"></button></div>
        <div id="hs-pop" popover><div class="hs-kinds" role="group" aria-label="Kind"><button data-sort="">Everything</button>${SORTS.map(([k, l]) => `<button data-sort="${k}">${l}</button>`).join("")}</div><label>Map<select data-pick="map"><option value="">Any map</option>${maps.map((m) => `<option value="${esc(m)}">${esc(mapLook(m).title)}</option>`).join("")}</select></label><label>Ranked only<input type="checkbox" role="switch" class="se-sw" data-ranked></label></div><select data-pick="order" aria-label="Order">${ORDERS.map(([k, l]) => `<option value="${k}">${l}</option>`).join("")}</select><div class="hs-time" role="group" aria-label="From when">${TIMES.map(([k, l]) => `<button data-time="${k}">${l}</button>`).join("")}</div></div></div><div id="hs-list"></div>`;
    for (const k of ["show", "time", "sort"]) $$(`[data-${k}]`, host).forEach((b) => (b.onclick = () => { F[k] = b.dataset[k]; if (k === "show") F.time = F.show === "saved" ? "all" : TIMES.find((t) => found({ days: t[2] }).length)?.[0] || "all"; shown = MORE; list(); }));
    $$("[data-pick]", host).forEach((b) => (b.onchange = () => { F[b.dataset.pick] = b.value; shown = MORE; list(); }));
    $("[data-ranked]", host).onchange = (e) => { F.ranked = e.target.checked; shown = MORE; list(); };
    soon(); list(); dot();
    if (typeof Dial !== "undefined" && !BestMoments.together()) Dial.page(); // TEMPORARY-DIAL
  }
  function top(host, hello) { Banner.stop(); host.innerHTML = `<div class="hs">${Banner.html()}<div id="hs-rest"></div></div>`; Banner.wire((it) => (it.x ? view(it.x) : Montage.open(it)), hello); }
  // Games, but no highlight yet: your team walks out on top (ui/banner.js). Without
  // that on video it's only said.
  function none(host, reading) {
    const off = BestMoments.off(state.sessions || []) && OFF;
    const [title, small, more] = reading ? ["Your highlights are almost ready", "Showcase is still going through your games", "Showcase is still going through your games. The highlights show up here when that's done."] : off ? ["No highlights yet", off, HOW] : ["No highlights yet", "Your first one shows up here after a game", "The highlights of your games show up here. Save the ones you want to keep."];
    const hello = { games: BestMoments.mine(playedGames()), title, small, none() { Banner.stop(); host.innerHTML = `<div class="hm-none"><h1>${title}</h1><p>${more}</p></div>`; } };
    if ($("#bn", host)?.hidden === false && !$("#hs-list", host)) Banner.again(hello); else top(host, hello);
  }
  // What the X does to this one, said before it does: a highlight has its video with its game,
  // unless that went and only the saved piece is left (Picks.last).
  async function offHtml({ s, m }) {
    const name = `<b>${esc(m.title)}</b>, ${esc(Game.nameOf(s))}, ${esc(day(s))}`, now = (state.sessions || []).find((x) => x.id === s.id) || s;
    if (!m.watch) return Picks.offHtml("highlight", name, "Its video is already gone, so there's nothing left to watch.");
    if (!now.footage_deleted) return Picks.offHtml("highlight", name, `Its game still has the video${now.kept ? " and is saved too" : ""}, so nothing is deleted${now.kept || now.older ? "" : " now. It may be deleted later to make room for new games"}.`);
    const view = await BestMoments.view(s), shared = view.chunks.length && !Picks.last(view, m);
    return shared ? Picks.offHtml("highlight", name, "Another saved highlight uses the same part of the video, so that part is kept until you remove both.") : Picks.lastHtml(name);
  }
  function gameOffHtml(s) {
    const n = (s.moments || []).filter((m) => m.saved).length, stay = n ? ` Its saved ${n === 1 ? "highlight stays" : "highlights stay"} on this page.` : "";
    return Picks.offHtml("game", `<b>${esc(Game.nameOf(s))}</b>, ${esc(day(s))}`, `The game and its stats are still in Games. ${s.footage_deleted ? "Its video is already gone." : s.older ? "Its video is kept too." : "Its video may be deleted later to make room for new games."}${stay}`);
  }
  function list() {
    const host = $("#hl"), out = $("#hs-list"); if (!out) return;
    crown();
    const l = found(), days = TIMES.find((t) => t[0] === F.time)?.[2], saved = F.show === "saved", kept = saved ? (state.sessions || []).filter((s) => s.kept) : [];
    $$("[data-show]", host).forEach((b) => b.setAttribute("aria-selected", b.dataset.show === F.show));
    for (const k of ["time", "sort"]) $$(`[data-${k}]`, host).forEach((b) => pressed(b, b.dataset[k] === F[k]));
    $("[data-ranked]", host).checked = F.ranked;
    // What is picked in it stands on the button.
    const behind = [SORTS.find(([k]) => k === F.sort)?.[1], F.map && mapLook(F.map).title, F.ranked && "Ranked"].filter(Boolean), fb = $("#hs-filter", host);
    fb.innerHTML = `<b>${esc(behind.join(", ") || "Everything")}</b><svg viewBox="0 0 12 8" width="11" height="8" aria-hidden="true"><path d="M1 1.5l5 5 5-5" fill="none" stroke="currentColor" stroke-width="2"/></svg>`; pressed(fb, !!behind.length);
    $$("[data-pick]", host).forEach((b) => { b.value = F[b.dataset.pick]; b.classList.toggle("on", b.dataset.pick === "map" && !!F.map); });
    // Highlights, montages and games you saved are apart, each only there when there is one. What is
    // picked is for the highlights; from when goes for the montages too: they have no kind and no map.
    const films = saved ? [...Montage.saved()].sort((a, b) => b.at_ms - a.at_ms) : [], cards = l.slice(0, shown).map((x, i) => tile(x, i, { rank: F.order === "best" ? i + 1 : "", goes: true, saved }));
    const many = (n, one) => `${n} ${one}${n === 1 ? "" : "s"}`; $(".hs-order span", host).textContent = l.length && (!BestMoments.together() || l.length < found({ sort: "", map: "", ranked: false, days: 0 }).length) ? many(l.length, "highlight") : "";
    const any = found({ sort: "", map: "", ranked: false, days: 0 }).length;
    // What there is of each. One that has nothing isn't there, and with only highlights it is their heading.
    const have = [["clips", "Highlights", any], ["films", "Montages", films.length], ["games", "Games", kept.length]].filter(([k, , n]) => n || (k === "clips" && !films.length && !kept.length)); const open = have.some(([k]) => k === kind) ? kind : have[0][0]; // Undo leads back to the one that was open
    const tabs = $("#hs-kind", host); if (tabs) { tabs.innerHTML = have.map(([k, says, n]) => `<button role="tab" data-kind="${k}" aria-selected="${k === open}">${says}${n ? ` <small>${n}</small>` : ""}</button>`).join(""); $$("button", tabs).forEach((b) => (b.onclick = () => { kind = b.dataset.kind; list(); $("#hs-kind [aria-selected=true]")?.focus({ preventScroll: true }); })); $(".hs-order", host).hidden = open !== "clips"; }
    const heaps = []; cards.forEach((c, i) => { const at = F.order === "best" ? "" : since(l[i].s.started_ms); if (heaps.at(-1)?.at !== at) heaps.push({ at, l: [] }); heaps.at(-1).l.push(c); });
    const all = (at) => l.filter((x) => since(x.s.started_ms) === at).length; // also those behind Show more
    const shelf = heaps.map((h) => `${h.at && heaps.length > 1 ? `<h2 class="hs-week">${h.at} <small>${all(h.at)}</small></h2>` : ""}<div class="hs-shelf">${h.l.join("")}</div>`).join("");
    out.innerHTML = `${saved && open !== "clips" ? "" : cards.length ? `${shelf}${l.length > shown ? `<button class="btn hs-more">Show more</button>` : ""}` : `<p class="hs-none">${any ? "No highlights like that. Try another filter." : saved ? `Nothing saved yet. ${fills()}` : `${BestMoments.off(state.sessions || []) ? HOW : "Nothing here yet."} The ones you saved are under Saved.`}</p>`}
      ${films.length && open === "films" ? `<div class="hs-shelf">${films.map(Montage.tile).join("")}</div>` : ""}
      ${kept.length && open === "games" ? `${Games.kept(kept)}` : ""}`;
    Montage.wireTiles(out); const games = $(".hs-kept", out), tiles = games ? [] : $$(".hs-clip[data-i]", out);
    BestMoments.pictures(tiles.map((b) => [$("i", b), l[Number(b.dataset.i)]]));
    tiles.forEach((b) => {
      const x = l[Number(b.dataset.i)];
      b.onclick = () => view(x); Banner.card(b, x);
      if (!saved) Picks.wireSave(b.nextElementSibling, x, soon);
    });
    // The X asks first, whatever it is of, and its card leaves with a yes.
    const wayOut = (tile, html, off) => ($(".hs-x", tile).onclick = async (e) => { e.stopPropagation(); if ((await ask(await html())) === "yes") off(); });
    if (saved) {
      tiles.forEach((b) => { const x = l[Number(b.dataset.i)]; wayOut(b.parentElement, () => offHtml(x), () => Picks.off(x, () => { soon(); list(); })); });
      $$("[data-montage]", out).forEach((b) => { const k = films.find((k) => k.id === b.dataset.montage); wayOut(b.parentElement, () => Montage.offHtml(k), () => Montage.toggle(k.id, null, () => list())); });
      if (games) Games.wireKept(games, kept, async (s) => { if ((await ask(await gameOffHtml(s))) === "yes") keepGame(s.id, false); });
    }
    paintGoing();
    const more = $(".hs-more", out); if (more) more.onclick = () => { shown += MORE; list(); };
    Game.fit(out);
  }

  // Opens the player on one: Next goes on through the list as it is here, or, from a
  // picture that isn't in it, nowhere.
  function view(x) { const l = found(), id = BestMoments.idOf(x); One.open(x, l.some((y) => BestMoments.idOf(y) === id) ? l : [x]); }

  return { render, draw, dot, tile, day };
})();
if (typeof module !== "undefined") module.exports = { Showcase };
