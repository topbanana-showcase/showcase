"use strict";
// THE MONTAGE, opened: the page of the one player (one.js), with the same things at the same
// places and the same keys. What plays is a film (film.js) with a time of its own. The bar of
// the timeline has a piece for each highlight in it, and the red ones at its ends are your
// team and the ending. What a montage can't do isn't there.
// Under the video are its highlights (strip.js). One of them plays whole, right there: the page
// around it stays the montage's, its piece on the timeline is lit, and what belongs to it is
// where the montage's name and buttons are.
// Two kinds: the one that plays on Games and is made anew as you play (#/montage), and one
// you saved (#/montage/<id>), which is a video of its own: it needs none of its games' any more.
// Beside the video are your last ones (`recent`): the saved ones, and those of earlier nights as
// long as their games' videos are there. They open here too, by the same address.
const Montage = (() => {
  const HASH = "#/montage";
  // now: what the page is of. at: where it was as you left it for the game of one of its
  // highlights, on: which one played, s: how far that was.
  let now = null, cur = null, turn = 0, at = { id: "" };
  const sum = (l) => l.reduce((n, s) => n + s.to - s.from, 0), long = (it) => clock(it.all * 1000);

  // ---- the saved ones ----
  let asked = null; const going = new Set(); // going: taken off, and Undo is still there
  const load = () => (asked ||= invoke("saved_montages").then((l) => { state.montages = l || []; }, () => { state.montages ||= []; asked = null; }));
  const saved = () => (state.montages || []).filter((k) => !going.has(k.id)), name = (k) => Banner.named(k.days, k.old), small = (k) => [k.small, Banner.dated(k.days)].filter(Boolean).join(", ");
  // One that couldn't be made is on the page Saved, which says so, and can be saved once more.
  const isSaved = (id) => saved().some((k) => k.id === id && !k.failed);
  // The app says when one's video is there, or why it can't be. The page Saved shows it.
  function told(l) {
    const was = new Map((state.montages || []).map((k) => [k.id, k])); state.montages = l;
    for (const k of l) { if (k.failed && was.has(k.id) && !was.get(k.id).failed) toast(`Your montage couldn't be saved: ${esc(k.failed)}`, 10000); paint(k.id); }
    if ($("#hl")) Showcase.draw();
  }
  const paint = (id) => $$(`[data-sv="${CSS.escape("montage:" + id)}"]`).forEach((b) => Picks.paint(b, isSaved(id)));
  // Like saving a highlight: it is so at once, and Undo is there before anything goes.
  // film: { plan, about } of one that isn't saved yet.
  // The page Saved is drawn anew, also when Undo was pressed there for one taken off elsewhere.
  async function toggle(id, film, after = Showcase.draw) {
    // Closed before Undo is gone, the app takes it off.
    const soon = (what) => invoke("delete_soon", { id, what, also: [] }).catch(() => {});
    if (isSaved(id) || !film) {
      const off = isSaved(id) ? "No longer saved" : "Removed"; going.add(id); paint(id); after?.(); soon("montage");
      const back = await undone(off); if (!going.delete(id)) return; // saved again meanwhile
      if (back) { soon(null); paint(id); after?.(); return; }
      try { await invoke("drop_montage", { id }); state.montages = saved().filter((k) => k.id !== id); } catch (e) { toast(esc(e)); }
      paint(id); after?.(); return;
    }
    const later = () => state.montages.find((k) => k.id === id)?.later, said = () => toast(later() ? "Saved. The video is made when you close the game." : BestMoments.together() ? "Saved. You'll find it under Saved." : "Saved. You'll find it in Highlights, under Saved.");
    if (going.delete(id)) soon(null);
    if (isSaved(id)) { paint(id); after?.(); return said(); }
    const { plan, about } = await film(); if (isSaved(id)) return;
    const were = (state.montages || []).filter((k) => k.id !== id); state.montages = [about, ...were]; paint(id); after?.();
    try { state.montages = await invoke("save_montage", { plan, about }); said(); }
    catch (e) { state.montages = were; toast(`Your montage wasn't saved: ${esc(e)}`, 10000); }
    paint(id); after?.();
  }

  // ---- what is in it ----
  // The film the banner put together, as the page needs it: each highlight with where its
  // cuts are in the film, in seconds, and what you did in them.
  async function pieces(show, made) {
    const l = []; let t = 0, from = null, end = 0;
    for (const c of made.list) {
      const len = c.to - c.from; if (c.x) {
        from ??= t; end = t + len; const view = await BestMoments.view(c.x.s), m = view.session.matches[c.x.m.round], ms = (abs) => (t + (abs - c.start_ms) / 1000 - c.from) * 1000;
        // By its time in the report: its name is read after the cut is over, more often than not.
        const did = (c.a.each || []).flatMap(([said, at]) => (m?.events || []).filter((e) => e.t_ms === said && (e.kind === "elim" || e.kind === "revive") && !gone(e)).map((e) => ({ kind: e.kind, detail: e.detail, team: e.team, status: e.status, t_ms: ms(at) })));
        let p = l.at(-1); if (p?.x !== c.x) l.push((p = { x: c.x, title: c.x.m.title, detail: c.x.m.detail || "", from: t, did: [] })); p.to = end; p.did.push(...did);
      } t += len;
    }
    return { l, from: from ?? 0, end };
  }
  // What makes it this one: its cuts. The team that walks out is another one each time.
  function idOf(show) { let h = 5381; for (const c of show.cuts.map((c) => `${c.x.s.id}:${c.a.at_ms}`).join()) h = (h * 33 + c.charCodeAt(0)) >>> 0; return "m" + h.toString(36); }
  async function fresh(show) {
    const made = await Film.of(show), { l, from, end } = await pieces(show, made);
    return { id: idOf(show), title: show.title, small: show.small, all: made.all, from, end, how: show.end?.won ? "won" : show.end?.passed ? "passed" : "", pieces: l, made };
  }
  // What stays with a saved one. days: what it is of, as its name goes by them (Banner.named).
  const about = (it, show) => ({ id: it.id, days: show.nights.map((n) => n.games[0].started_ms), old: !!show.old, small: it.small.replace(/,.*/, ""), at_ms: show.nights[0].games[0].started_ms, all: it.all, from: it.from, end: it.end, how: it.how, map: it.pieces.at(-1).x.s.map, pieces: it.pieces.map(({ x, ...p }) => ({ ...p, game: x.s.id, at_ms: x.m.at_ms })) });
  // A saved one plays from its own file, with the sound it was made with: `plain`.
  const alone = (k) => ({ list: scenes(k), sounds: [{ src: k.path, from: 0, at: 0, len: k.all, early: 0, gain: 1, look: "clip", curve: [[0, 1]] }], all: k.all, doors: null, black: false, plain: true });
  const scenes = (k, from = 0, to = k.all) => [{ src: fileSrc(k.path), path: k.path, from, to, look: "clip", into: "cut" }];
  // Its highlights, where they are still there to open.
  const found = (p) => { if (p.x) return p.x; const s = (state.sessions || []).find((s) => s.id === p.game), m = s?.moments?.find((m) => m.at_ms === p.at_ms); return s && m?.watch ? { s, m } : null; };

  // ---- the page ----
  function open(show) { now = { show }; at.id = ""; Back.from("montage"); Over.go(HASH); }
  // One of the last ones, from beside the one that plays. shows: those that aren't saved, by their id.
  const shows = new Map(), began = (show) => show.nights[0].games[0].started_ms;
  function openShow(show) { const id = idOf(show); if (!shows.has(id)) shows.set(id, { m: show }); at.id = ""; Over.go(`${HASH}/${id}`); }
  function openSaved(k) { at.id = ""; Back.from("montage:" + k.id); Over.go(`${HASH}/${k.id}`); }
  async function render(id) {
    const me = ++turn, asked = Banner.matches(), left = pageLeft(), away = (why) => { if (why) toast(why); Back.out(); }; let it;
    if (id) { await load(); if (!state.sessions) await loadGames(); if (left() || me !== turn) return; }
    const own = id ? shows.get(id) : now, k = id && saved().find((k) => k.id === id);
    if (id && (k?.path || !own)) {
      if (!k) return away(); if (!k.path) return away(waits(k)); it = { ...k, title: name(k), small: small(k), made: alone(k) }; draw(it, me, left, asked);
    } else {
      const show = own && (own.show ||= await Banner.dressed(own.m)); if (left() || me !== turn) return; if (!show) return away();
      setPage(shell({ title: show.title, small: show.small })); wireBack(); load();
      try { it = own.it ||= await fresh(show); } catch { it = null; } if (left() || me !== turn) return;
      if (!it) return away("That didn't work. Try it again."); it.show = show; draw(it, me, left, asked);
    }
  }
  const wireBack = () => ($(".gm-back").onclick = (e) => { if (!e.ctrlKey && !e.shiftKey) Back.out(e); });
  // Volume and full screen stand where a highlight has them, with the room of its speed between.
  const shell = (it) => `<div class="page game-page mt-page"><div class="report-head gm-head"><div class="gm-top">${Back.link()}<div class="gm-map"><h1 class="mapname">Montage</h1></div></div><div class="gm-bar"><span class="gm-meta">${esc(it.small || "")}</span></div></div>
    <div id="tab-body"><div class="replay one-hl has-strip"><div class="stage">
      <div class="pwrap"><div class="player" id="player"><div class="rl"><i class="bn-f"></i></div><div class="flash" id="flash" hidden></div></div></div>
      <section class="strip" id="strip"></section>
      <div class="hud" id="hud"><div class="controls"><div class="pc-l">
        <button class="pc-btn ev-step" id="b-prev" title="Previous highlight (P)" disabled>${ICON.prev}</button>
        <button class="pc-play" id="b-play" title="Play/pause (Space)">${ICON.play}</button>
        <button class="pc-btn ev-step" id="b-next" title="Next highlight (N)" disabled>${ICON.next}</button>
        <span class="pc-time" id="time"><b>--:--</b></span><span class="spacer"></span>
        <span class="vol"><button class="pc-btn" id="b-mute" title="Mute (M)"></button><input type="range" id="vol" min="0" max="1" step="0.05" title="How loud it is here. Videos you save stay the same" aria-label="Volume"></span>
        <button class="pc-btn" id="b-fs" title="Full screen (F, or double-click the video)">${ICON.fs}</button>
      </div></div><div id="h-line">${One.CAPS}<div id="h-reel">${Reel.html()}</div></div></div>
    </div><div class="side panel feedbox"><div class="fb-card"><div class="row fb-head"><h2 class="h-more">Feed</h2></div><div class="events" id="events"></div></div><section class="mt-recent" id="mt-recent" hidden></section><div class="picks" id="picks"></div></div></div></div></div>`;

  // Beside it: its name, and what you can do with it.
  function side(host, it) {
    host.innerHTML = `<div class="h-say"><h2 class="hs-name">${esc(it.title)}</h2></div>
      <div class="pk-more" id="h-do"><div>${Picks.filmButtons()}${Picks.saveBtn("montage", { at_ms: it.id, saved: isSaved(it.id) })}</div></div>`;
    // The app makes the file from the same film; one that is saved is one already.
    const run = Picks.wire(host, async () => { if (!it.show) { const p = it.pieces?.at(-1), cover = p && it.from > 0 ? Math.round(p.from * 1000 + 300) : null; return (discord) => invoke("copy_montage", { id: it.id, discord, cover }); } const plan = await Film.plan(it.made); return (discord) => invoke("make_film", { plan, discord }); });
    Picks.wireSize(host, (discord) => (discord ? "Under 20 MB, paste it in any chat" : "Full quality"), run);
    $("[data-sv]", host).onclick = () => toggle(it.id, async () => ({ plan: await Film.plan(it.made), about: about(it, it.show) }));
  }
  // Your last ones, without the one that plays: four, or two where there's less room (one.css). A
  // night with a saved one isn't there a second time. The mouse on one plays it, as everywhere.
  async function recent(it, left) {
    await load(); const night = (ms) => BestMoments.nights([{ started_ms: ms }])[0].key, own = saved().filter((k) => k.path && k.id !== it.id), has = new Set([it, ...own].map((k) => night(k.show ? began(k.show) : k.at_ms)));
    const made = (await Banner.recent(5)).filter((m) => !has.has(night(began(m)))), host = $("#mt-recent"); if (left() || !host || cur?.it !== it) return;
    const l = [...own.map((k) => ({ k, at: k.at_ms, days: k.days, n: k.pieces.length, won: k.how === "won" })), ...made.map((m) => ({ m, at: began(m), days: m.nights.map((n) => n.games[0].started_ms), n: new Set(m.cuts.map((c) => c.x)).size, won: !!m.end.won }))].sort((a, b) => b.at - a.at).slice(0, 4);
    if (!(host.hidden = !l.length)) host.innerHTML = `<h2 class="h-more">Recent montages</h2><div class="h-recent">${l.map(({ k, m, days, n, won }) => { const s = m?.cuts.at(-1).x.s; return `<button style="${esc(mapVars(mapLook(k ? k.map : s.map, k ? k.pieces[0].game : s.id)))}"><i class="shot"></i><span>${esc(Banner.dated(days))}<small>${n} highlight${n === 1 ? "" : "s"}${won ? ", won" : ""}</small></span></button>`; }).join("")}</div>`;
    $$("button", host).forEach((b, i) => {
      const { k, m } = l[i], pic = $(".shot", b); b.onclick = () => (k ? openSaved(k) : openShow(m)); Banner.over(b, pic, () => (k ? scenes(k, k.from, k.end) : m.cuts));
      if (!k) return BestMoments.pictures([[pic, m.cuts.at(-1).x]]); const p = k.pieces.at(-1); BestMoments.frame(pic, "montage:" + k.id, fileSrc(k.path), (p.from + p.to) / 2);
    });
  }
  // What you did in it, under the name of each highlight; a click goes there. Gives back what
  // follows the video: s, how far the montage is, i: which highlight plays whole, that one is lit then.
  function feed(host, l, go) {
    const row = (e) => { const it = { type: "mine", ...e }; return `<div class="ev mine" data-t="${e.t_ms}"><span class="t">${clock(e.t_ms)}</span><span class="icw">${Marks.icon(it)}</span><span class="what">${itemLabel(it, 0)}</span><span class="acts"></span></div>`; };
    host.innerHTML = l.map((p, i) => `<div class="ev-round" data-i="${i}">${esc(p.title)}</div>${p.did.map(row).join("")}`).join("") + '<div class="now-ind" hidden></div>';
    const rows = $$(".ev", host), heads = $$(".ev-round", host), ind = $(".now-ind", host); let was; rows.forEach((r) => (r.onclick = () => go(Number(r.dataset.t) / 1000)));
    return (s, i) => { const r = i == null ? rows.findLast((r) => Number(r.dataset.t) <= s * 1000 + 50) : heads[i].offsetHeight ? heads[i] : heads[i].nextElementSibling.matches(".ev") ? heads[i].nextElementSibling : undefined; if (r === was) return; was?.classList.remove("now"); was = r; ind.hidden = !r; if (!r) return; r.classList.add("now"); ind.style.height = r.offsetHeight + "px"; ind.style.transform = `translateY(${r.offsetTop}px)`; if (!host.matches(":hover")) revealIn(host, r); };
  }
  // Under the video, as with a game: the montage, then its highlights in the order they play.
  // go(i): a click on one, -1 for the montage.
  function strip(it, on, go) {
    const l = it.pieces.map(found), last = it.pieces.at(-1), x = l.at(-1), frame = (i, key, p) => BestMoments.frame(i, key, fileSrc(it.path), (p.from + p.to) / 2);
    return Strip.draw($("#strip"), { key: "montage:" + it.id, on, go,
      first: { label: "Montage", says: long(it), style: mapVars(mapLook(it.map || x?.s.map, last.game || x?.s.id)), pic: (i) => (it.path ? frame(i, "montage:" + it.id, last) : BestMoments.pictures([[i, x]])), make: () => (it.path ? scenes(it, it.from, it.end) : it.made.list.filter((c) => c.x)), go: () => go(-1) },
      list: it.pieces.map((p, i) => (l[i] ? { title: p.title, x: l[i], star: Picks.best(l[i].s.moments)?.at_ms === l[i].m.at_ms } : { title: p.title, off: GONE, pic: it.path && ((e) => frame(e, `montage:${it.id}:${i}`, p)) })) });
  }
  const GONE = "Its video is no longer available.";
  // All of a highlight, as its own game plays it. Null: its video isn't there.
  async function whole(x) {
    const view = await BestMoments.view(x.s), m = view.moments?.find((m) => m.at_ms === x.m.at_ms); if (!m || !Picks.there(m, view.chunks)) return null;
    const film = await One.film(view, m); return film && { x, view, m, ...film };
  }

  function draw(it, me, left, asked) { // asked: a match that began since then keeps it still
    if (!$(".mt-page")) { setPage(shell(it)); wireBack(); }
    const { from, end, pieces: l } = it, len = (end - from) * 1000, abs = (t) => Math.max(0, Math.min(len, (t - from) * 1000)), film = (ms) => from + Math.max(0, Math.min(len, ms)) / 1000;
    // f: what plays. one: the highlight that does (`whole`), i: its place, s: how it lies in its
    // film. Null: the montage. rest: how far that was, for the way back. asks: the last click counts.
    let f = null, pic = null, one = null, rest = 0, was = null, asks = 0, follow, set = null, bar = null;
    const run = (yes) => { if (f.v.paused === yes) f.toggle(); }, box = $("#h-line"), part = (k, p) => { $(`.h-cap.${k} i`, box).style.width = Math.max(0, Math.min(1, p)) * 100 + "%"; };
    const icon = () => { $("#b-play").innerHTML = f.v.paused ? ICON.play : ICON.pause; if (!f.v.paused) $(".stage")._wake?.(); };
    // How far the montage is, in seconds. While a highlight plays, that goes through its piece at the same rate.
    const where = () => { const t = f.abs(); if (!one) return t; const { s, i } = one, p = l[i]; return p.from + Math.max(0, Math.min(1, (t - s.from) / (s.end - s.from))) * (p.to - p.from - .02); };
    const beside = (d) => { for (let i = one.i + d; l[i]; i += d) if (found(l[i])) return i; return -1; };
    // The clock, the timeline and the feed.
    const tell = (ms, t = from + ms / 1000) => {
      const x = Reel.at(ms), s = Math.abs(x - ms) < 1 ? t : from + x / 1000, time = `<b>${clock(s * 1000)}</b><span> / ${clock(it.all * 1000)}</span>`, el = $("#time"); if (el._html !== time) el.innerHTML = el._html = time;
      part("in", s / from); part("out", (s - end) / (it.all - end)); follow(s, one?.i); if (one) bar?.at(f.abs(), f.all);
      $("#b-prev").disabled = one ? beside(-1) < 0 : l[0].from >= s - 1.5; $("#b-next").disabled = one ? beside(1) < 0 : l.at(-1).from <= s;
    };
    // Puts a film in the player. t: where it starts.
    function put(made, t, go = true) {
      const old = pic || $(".rl", $("#player")), c = f && One.picture(); One.hide(); f?.destroy(); pic = document.createElement("div"); pic.className = "rl"; pic.innerHTML = '<i class="bn-f"></i>'; old.replaceWith(pic);
      let last = false; const mine = (f = Banner.reel(pic, made, {
        time: (t, all) => {
          if (me !== turn || f !== mine || footage !== page) return; const s = where(); tell(abs(s), s); if (was !== f.v.paused) { was = f.v.paused; icon(); }
          if (t > all - .3) last = true; else if (last) { last = false; if (one && f.v.paused && t < .3) { if (!Seen.rest()) run(true); else if (beside(1) >= 0) One.sign(() => play(beside(1))); } }
        },
        shape: (a) => document.documentElement.style.setProperty("--va", a.toFixed(4)), none: () => { if (me !== turn || left() || f !== mine) return; if (one) { toast(GONE); back(rest); } else { toast("Its videos are no longer available."); Back.out(); } },
      }, asked)); asked = Banner.matches(); was = null;
      f.applySound(); if (c) One.cover(c); if (t) f.seek(t); if (!go) run(false);
    }
    // held: from the timeline itself, which stays as it is until it's let go of.
    function back(t, go = true, held = false) { asks++; one = null; put(it.made, t, go); dress(held); }
    // i: which one, all of it, -1: the montage, where you left it. t: where in its film.
    async function play(i, t = 0, go = true) {
      if (i < 0) { if (one) back(rest); return; }
      const mine = ++asks, x = found(l[i]), r = x && (await whole(x).catch(() => null)); if (mine !== asks || me !== turn || left()) return;
      if (!r) { toast(GONE); return; }
      if (!one) rest = f.abs(); one = { ...r, i }; put(r.made, typeof t === "function" ? t(r.s) : t, go); dress();
    }
    // What is on the page beside the film: which one plays, on the strip, on the timeline and beside the video.
    function dress(held) {
      if (set) set(one ? one.i : -1); else set = strip(it, one ? one.i : -1, play); lay(held); bar = null; const host = $("#picks"); if (!one) { side(host, it); return; }
      const { x, m, view, made, s, i } = one, gone = x.s.footage_deleted;
      One.box(host, x, view, m, {
        place: esc(Game.nameOf(x.s)), more: `<button class="btn small" id="h-game" title="${gone ? "Open the game this is from" : "Go to the game this is from, a little before it"}">${gone ? "Its game" : ICON.play + "Whole game"}</button>`,
        named: () => { l[i].title = m.title; follow = feed($("#events"), l, to); set = strip(it, i, play); lay(); },
      });
      bar = One.bar($(".h-play", host), (p) => f.seek(p * f.all)); bar.size(s.from, s.end, made.all); bar.at(f.abs(), made.all);
      $("#h-game", host).onclick = () => { at = { id: it.id, t: rest, on: i, s: f.abs() }; One.game(x); };
    }
    const to = (t) => { const s = Math.max(l.findLast((p) => p.from <= t)?.from || 0, t - 1); if (one) back(s); else { footage.onSeek?.(0); f.seek(s); run(true); } };
    // The rest of the app knows it as its `footage`: the timeline, and what stops it as a match
    // begins. Its times are the montage's: gone to one by hand, the montage plays from there.
    const page = (footage = {
      chunks: [{ start_ms: 0, end_ms: len }], range: [0, len], home: 0, cur: 0, pending: null, onTime: (ms) => tell(ms), abs: () => abs(where()), toggle: () => f.toggle(), play: () => run(true), rush: (x) => f.rush(x), stop: () => run(false), rest: () => f.rest(), applySound: () => f.applySound(), setChunks() {},
      seek(ms, play) { this.onSeek?.(ms); if (one) { back(film(ms), play ?? !f.v.paused, true); return; } f.seek(film(ms)); if (play != null) run(play); }, destroy() { asks++; f.destroy(); if (cur?.page === page) cur = null; },
      v: { get paused() { return f.v.paused; }, seeking: false, playbackRate: 1, pause: () => run(false), play: () => { run(true); return Promise.resolve(); } },
    });
    let later = 0;
    const lay = (held) => {
      cancelAnimationFrame(later); if (me !== turn || left()) return; if (held && Reel.busy()) { later = requestAnimationFrame(() => lay(true)); return; }
      const p = one && l[one.i]; $("#h-reel").innerHTML = Reel.html();
      Reel.mount({ session: { id: "montage:" + it.id, matches: l.map((p) => ({ label: p.title, film: true, started_ms: abs(p.from), ended_ms: abs(p.to) })) }, chunks: [] },
        { range: [0, len, -from * 1000], now: p ? { start_ms: abs(p.from), end_ms: abs(p.to), title: p.title } : null, only: ["elim", "revive"], items: () => l.flatMap((p) => p.did.map((e) => ({ type: "mine", ...e, t_ms: e.t_ms - from * 1000 }))) });
      footage.onSeek = Reel.jumped;
    };
    cur = { get f() { return f; }, get on() { return one; }, it, page }; state.report = null; follow = feed($("#events"), l, to);
    box.classList.toggle("has-in", from > .1); box.classList.toggle("has-out", it.all - end > .1);
    const cap = (t) => () => { if (one) back(t); else { f.seek(t); run(true); } }; $(".h-cap.in", box).onclick = cap(0); $(".h-cap.out", box).onclick = cap(end);
    $(".h-cap.out", box).title = it.how === "won" ? "Your team celebrating the win. Click to play it" : "You got through. Click to play it";
    const step = (d) => { if (one) { const i = beside(d); if (i >= 0) play(i); return; } const t = f.abs(), p = d > 0 ? l.find((p) => p.from > t + .05) : l.findLast((p) => p.from < t - 1.5); if (p) { footage.onSeek?.(0); f.seek(p.from + .001); run(true); } };
    const again = at.id === it.id ? at : null; at = { id: "" }; put(it.made, again?.t < it.all - 1 ? again.t : 0); dress();
    wire({ get v() { return f.v; }, abs: () => f.abs(), seek: (t) => f.seek(t), toggle: () => f.toggle(), applySound: () => f.applySound() }, step, () => !!one); icon(); if (again?.on != null) play(again.on, again.s); recent(it, left);
  }

  // ---- buttons and keys, as the replay has them ----
  // whole: whether one of its highlights plays.
  function wire(f, step, whole) {
    const sound = () => { const off = Sound.muted || Sound.vol === 0, v = Sound.muted ? 0 : Sound.vol; $("#b-mute").innerHTML = ICON.vol(off ? 0 : v < .5 ? 1 : 2); $("#vol").value = v; $("#vol").style.setProperty("--v", v * 100 + "%"); };
    const heard = () => { viewPrefs.set("muted", Sound.muted); Sound.save(); f.applySound(); sound(); };
    Sound.muted = !!viewPrefs.get("muted"); f.applySound(); sound();
    $("#b-mute").onclick = () => { Sound.muted = !Sound.muted; if (!Sound.muted && Sound.vol === 0) Sound.vol = .5; heard(); };
    $("#vol").oninput = (e) => { Sound.vol = Number(e.target.value); Sound.muted = Sound.vol === 0; heard(); };
    $("#b-play").onclick = () => f.toggle();
    $("#b-prev").onclick = () => step(-1); $("#b-next").onclick = () => step(1);
    const box = $("#player"), stage = $(".stage"), sign = () => { const e = $("#flash"); e.innerHTML = f.v.paused ? ICON.pause : ICON.play; e.hidden = false; e.classList.remove("go"); void e.offsetWidth; e.classList.add("go"); clearTimeout(sign.t); sign.t = setTimeout(() => (e.hidden = true), 600); };
    let click = 0, idle = 0; box.onclick = (e) => { if (e.detail > 1) return; clearTimeout(click); click = setTimeout(() => { if (!box.isConnected) return; f.toggle(); sign(); }, 220); };
    Hold.wire(box); box.ondblclick = () => { clearTimeout(click); toggleFullscreen(); }; $("#b-fs").onclick = () => toggleFullscreen();
    stage._wake = () => { stage.classList.remove("idle"); clearTimeout(idle); idle = setTimeout(() => { if (document.fullscreenElement && !f.v.paused && !$(".hud:hover")) stage.classList.add("idle"); }, 2500); }; stage.onmousemove = stage._wake;
    document.onkeydown = (e) => {
      if (taken(e) || leaves(e) || e.ctrlKey || e.metaKey || e.altKey) return;
      if (e.key === " " && e.target.matches("button, a, summary, [role=button]")) return; // that one is pressed
      const k = e.key.toLowerCase(), way = k === "arrowleft" ? -1 : k === "arrowright" ? 1 : 0;
      if (way && e.target.matches("[type=range]")) return;
      // Stopped, it stands at the start of a picture: 2 ms more, or the step can end on that same one.
      if (way) { footage.onSeek?.(0); f.seek(f.abs() + (e.shiftKey ? way : f.v.paused ? way / 30 + .002 : way * 5)); }
      else if (k === "j" && whole()) f.seek(f.abs() - 5); // the timeline's own way back is the montage's
      else if (k === " ") f.toggle();
      else if (k === "n" || k === "p") step(k === "n" ? 1 : -1);
      else if (k === "f") toggleFullscreen(); else if (k === "m") $("#b-mute").click();
      else { Reel.key(e); return; }
      e.preventDefault();
    };
  }

  // ---- a saved one as a card, on the page Saved ----
  // Until its video is there, the card says why.
  const waits = (k) => (k.failed ? `It couldn't be saved: ${k.failed}` : k.later ? "The video is made when you close the game." : "It's still being made. Try again in a moment.");
  const tile = (k) => `<div class="hs-tile"><button class="hs-clip mt-clip" data-montage="${esc(k.id)}" style="${esc(mapVars(mapLook(k.map, k.pieces[0].game)))}"><i class="shot"></i><i class="way">${k.path ? `${ICON.play}Montage, ${long(k)}` : k.failed ? "Couldn't be saved" : k.later ? "Made when you close the game" : "Being made"}</i><em></em><span><b>${esc(name(k))}</b><small>${k.failed ? esc(k.failed) : esc(small(k))}</small></span></button>${Picks.savedMark("montage:" + k.id, "montage")}</div>`;
  // What its question on the page Saved says: its video goes with it, where there is one.
  function offHtml(k) {
    const rest = "The highlights in it aren't affected.";
    return Picks.offHtml("montage", `<b>${esc(name(k))}</b>`, k.path ? `This also deletes its video. ${rest}` : k.failed ? "It couldn't be saved, so it has no video." : `Its video hasn't been made yet, so you won't get one. ${rest}`, !!k.path);
  }
  function wireTiles(root) {
    $$("[data-montage]", root).forEach((b) => {
      const k = state.montages.find((k) => k.id === b.dataset.montage); b.onclick = () => (k.path ? openSaved(k) : toast(esc(waits(k))));
      if (!k.path) return; Banner.film(b, () => scenes(k, k.from, k.end)); const p = k.pieces.at(-1), src = fileSrc(k.path);
      BestMoments.frame($("i", b), "montage:" + k.id, src, (p.from + p.to) / 2);
    });
  }
  return { open, openSaved, told, render, load, saved, tile, wireTiles, offHtml, pieces, idOf, about, toggle, now: () => cur };
})();
if (typeof module !== "undefined") module.exports = { Montage };
