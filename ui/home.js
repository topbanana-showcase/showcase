"use strict";
// The home page: the best of the last time you played, one of them large and the others beside it,
// how you're doing at the left, your games below.
const Home = (() => {
  const ARROW = `<svg viewBox="0 0 12 20" width="9" height="15" aria-hidden="true"><path d="M2 2l8 8-8 8" fill="none" stroke="currentColor" stroke-width="3"/></svg>`;
  let at = 0, list = [], v = null;
  const calm = () => window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  const day = (ms) => { const w = when(ms); return `${w.day} at ${w.time}`; };
  // While you play, nothing here plays: the maps' pictures stand in.
  const busy = () => !!(state.status?.in_play ?? state.status?.live);

  // All of it, in each file it runs over; where a part is missing, the moment itself.
  async function film(x) {
    if (busy()) return [];
    const { chunks } = await BestMoments.view(x.s), p = BestMoments.pieces(chunks, x.m.start_ms, x.m.end_ms) || [BestMoments.piece(x.m, chunks)];
    return p.filter(Boolean);
  }

  const art = (s) => esc(mapVars(mapLook(s.map, s.id)));
  function hero() {
    const x = list[at];
    if (!x) return `<section class="hm-hero none"><div class="fr" style="${art(state.sessions[0])}"><i></i><div class="say"><h1>${state.sessions.some((g) => g.reading) ? "Your highlights are almost ready" : BestMoments.off(state.sessions) ? (BestMoments.together() ? "Highlights from your bot matches are in Games" : "Highlights from bot matches are off") : "No highlights yet"}</h1></div></div></section>`;
    return `<section class="hm-hero"><div class="fr" data-goes="${esc(BestMoments.idOf(x))}" style="${art(x.s)}"><i></i>${goesTag("Save")}<video muted playsinline preload="auto" hidden></video>
      <div class="say"><div class="hm-map">${Game.plate(x.s)}${x.m.star ? `<em class="hm-gold" title="Gold star highlight">${Picks.STAR}</em>` : ""}<span>${day(x.m.at_ms)}</span></div><h1>${esc(x.m.title)}</h1><p><b>${esc(x.m.detail || "")}</b></p><div class="hm-go"><button class="btn primary go" title="Open it in its game">${ICON.play}Watch</button>${Picks.saveBtn(x.s.id, x.m, "go")}<button class="btn hm-snd"></button></div></div></div></section>`;
  }
  // As on Games (the owner, 1 January: "one specific rule for the entire app"): pointing at one plays it in the
  // large picture, and a click on it, large or small, opens it in its game.
  const picks = () => `<div class="hm-pick" style="--n:${list.length}" role="group" aria-label="Recent highlights">${list.length > 1 ? list.map((y, i) => `<button data-at="${i}" data-goes="${esc(BestMoments.idOf(y))}" style="--i:${i};${art(y.s)}" ${i === at ? 'aria-current="true"' : ""} title="Open it in its game"><i></i>${goesTag("Save")}<span>${y.m.star ? `<b class="hm-gold" title="Gold star highlight">${Picks.STAR}${i + 1}</b>` : `<b>${i + 1}</b>`}${esc(y.m.title)}</span></button>`).join("") : ""}</div>`;
  function you() {
    const rs = currentRs(), r = rs != null ? rankAt(rs) : null, metal = r && Marks.metal(r.name);
    return `<section class="hm-you" aria-label="You"${metal ? ` style="--m1:${metal[0]};--m2:${metal[1]}"` : ""}><div class="face"><h1>${esc((state.settings?.player_name || "You").replace(/#.*/, ""))}</h1>${r ? `<a class="hm-rank" href="#/progress/rank" title="See how your rank went"><img src="${r.icon}" alt=""><b>${esc(r.name)}</b></a>` : ""}${Card.html() || `<p class="need">${state.sessions.some((g) => g.reading) ? "Your first stats are almost ready." : "None of your games count here yet. The practice range and bot matches don't count."}</p>`}</div></section>`;
  }
  const card = (s, foot, flag = Game.flag(s)) => `<a class="hm-card" href="#/game/${esc(s.id)}" data-game="${esc(s.id)}" draggable="false"><i class="pic" style="${art(s)}">${BestMoments.sign(s)}</i>${s.reading ? "" : flag}${Game.plate(s)}${foot}<button class="del" title="Delete" aria-label="Delete this game">✕</button></a>`;
  const small = (s) => card(s, `<small${s.reading ? ` class="reading-tag" data-id="${esc(s.id)}"` : ""}>${s.reading ? readingText(s.id) : `${modeOnly(s)}, ${when(s.started_ms).time}`}</small>`);
  // What just happened: the same card, large, with what it brought. A game that
  // is on stands here until it's over.
  const lastGame = (s) => `<section class="hm-last"><h2>Last game</h2>${card(s, `<p${s.reading ? ` class="reading-tag" data-id="${esc(s.id)}"` : ""}>${s.reading ? readingText(s.id) : `${s.points != null ? `<b class="${s.points >= 0 ? "up" : ""}">${Game.rs(s)}</b>` : ""}<b>${s.no_stats ? "Stats deleted" : s.unread ? "No stats yet" : `${Game.num(s.totals.elims, s, ["elims"])} elims`}</b>`}</p>`)}</section>`;
  const nowOn = (l) => `<section class="hm-last"><h2>Playing now</h2><div class="hm-card live"><b>${esc(l.mode || (l.tournament ? "Tournament" : "Game"))}</b><span>${[l.matches.length ? BestMoments.round(l.matches.at(-1).label) : "Waiting for round 1", `since ${when(l.started_ms).time}`].map(esc).join(", ")}</span><span class="spacer"></span>${liveButtons(l)}</div></section>`;
  const byNight = (games) => BestMoments.nights(games).map((n) => `<div class="hm-day"><h3>${n.name}, ${n.date}</h3><div>${n.games.map(small).join("")}</div></div>`).join("");

  // Under the mouse a game plays what the Games page plays: all of its own, or its best moment.
  function preview(el, games) {
    $$(".hm-card[data-game]", el).forEach((c) => { c.onclick = () => { state.plays = c.dataset.game; }; $(".del", c).onclick = (e) => { e.preventDefault(); e.stopPropagation(); deleteGame(c.dataset.game); }; });
    const by = new Map((BestMoments.together() ? games : BestMoments.mine(games)).map((s) => [s.id, s]));
    $$(".hm-card[data-game]", el).forEach((c) => { const s = by.get(c.dataset.game), x = s && Games.pictured(s); if (s && BestMoments.together()) { if (Games.plays(s)) Banner.game(c, s, $(".pic", c).appendChild(document.createElement("b"))); } else if (x) BestMoments.hover(c, $(".pic", c), x); });
  }

  function draw() {
    if (song && busy() && !song.busy) stop(); // a match starts
    const el = $("#hm"); if (song || !el || !state.sessions || !state.mapArt || !state.ranked || !state.progress) return;
    const live = state.status?.skipped_mode ? null : state.status?.live, games = state.sessions.filter((s) => s.id !== live?.id);
    const up = list[at] && BestMoments.idOf(list[at]); list = BestMoments.latest(games); at = Math.max(0, list.findIndex((x) => BestMoments.idOf(x) === up));
    const key = JSON.stringify([games.map((s) => [s.id, s.reading, s.unread, (s.moments || []).filter((m) => m.watch && !(m.vote < 0)).map((m) => m.at_ms), s.points]), list.map((x) => [BestMoments.idOf(x), x.m.title, x.m.detail]), live && [live.id, live.mode, live.matches.length], busy(), state.gamesLost, currentRs(), Card.html(), state.settings?.player_name, Object.keys(state.mapArt).length]);
    if (el._key === key) return; el._key = key;
    stop();
    if (!games.length) { el.innerHTML = noGames("Play a game", "Your stats and highlights show up here a few minutes after the game."); return; }
    const quiet = viewPrefs.get("quiet"), older = live ? games : games.slice(1), row = $(".row", el)?.scrollLeft || 0;
    el.innerHTML = `<div class="hm ${quiet ? "" : "lit"}">${quiet ? "" : `<i class="light" style="${lamp()}"></i>`}${you()}<h2 class="hm-t">${list.length ? `Recent ${list.length === 1 ? "highlight" : "highlights"}` : ""}</h2>${hero()}${picks()}${live ? nowOn(live) : lastGame(games[0])}${older.length ? `<section class="hm-games"><h2>Previous games <span><button class="btn" data-go="-1" title="Newer games" aria-label="Newer games">${ARROW}</button><button class="btn" data-go="1" title="Older games" aria-label="Older games">${ARROW}</button></span></h2><div class="row">${byNight(older.slice(0, 15))}<a class="hm-more" href="#/games">${games.length === 1 ? "Your game" : `All ${games.length} games`}</a></div></section>` : ""}</div>`;
    slide(el); Card.wire(el); if (row) $(".row", el).scrollLeft = row; Game.fit(el); wireLive(el); preview(el, games);
    $$(".hm-pick button", el).forEach((b) => point(el, b, Number(b.dataset.at)));
    BestMoments.pictures($$(".hm-pick button", el).map((b) => [$("i", b), list[Number(b.dataset.at)]]));
    paintGoing(); wire(el); loop(el);
  }
  function bring(el, i) { lay(el, i); loop(el); slideIn(el); }
  // The mouse resting on a small one, or the keyboard on it, makes it the large one, and it stays that. With
  // the sound on you hear it too. Just passing over one on the way to another changes nothing.
  let rests = 0;
  function point(el, b, i) {
    const show = () => { if (at === i || !b.isConnected || Seen.rest()) return; loud && !busy() ? play(el, i) : bring(el, i); };
    const go = () => { clearTimeout(rests); rests = setTimeout(show, 120); }, leave = () => clearTimeout(rests);
    b.onmouseenter = go; b.onmouseleave = leave; b.onfocus = () => { if (b.matches(":focus-visible")) go(); }; b.onblur = leave;
    b.onclick = () => { leave(); watch(list[i]); };
  }
  const slideIn = (el) => Motion.anim($(".hm-hero .say", el), [{ translate: "22px 0", opacity: 0 }, { translate: "0 0", opacity: 1 }], { duration: 355, easing: Motion.ease("come") }); // as the pages do, but it answers the mouse: less time, less way
  // That one large, with what was there before over it until it has its picture.
  function lay(el, i) {
    at = i; $$(".hm-pick button", el).forEach((x, k) => { k === i ? x.setAttribute("aria-current", "true") : x.removeAttribute("aria-current"); x.style.removeProperty("--p"); });
    const was = held(); stop(); $(".hm-hero", el).outerHTML = hero(); if (was) $(".hm-hero video", el)?.before(was); paintGoing(); wire(el);
  }
  function wire(el) {
    const x = list[at]; if (!x) return;
    $(".hm-hero .fr", el).onclick = () => watch(x); $(".hm-hero button.go", el).onclick = (e) => { e.stopPropagation(); watch(x); }; Picks.wireSave($(".hm-hero [data-sv]", el), x);
    sign(el); $(".hm-snd", el).onclick = (e) => { e.stopPropagation(); mute(); };
  }
  // ---- the one you hear: in the large picture, to its end ----
  // Without sound until you ask for it ("it should start muted, and then you should be able to
  // unmute it", 30 December). Then the next ones have it too, until the app is closed. It's Home's
  // own: a game or the montage you open sounds as you left it there.
  let song = null, loud = false;
  function sign(el) { const b = $(".hm-snd", el); if (!b) return; b.innerHTML = ICON.vol(loud ? 2 : 0); b.title = loud ? "Sound off (M)" : "Sound on (M)"; b.setAttribute("aria-label", "Sound"); b.setAttribute("aria-pressed", loud); }
  async function play(el, i) {
    const x = list[i], other = at !== i, me = { x, f: null, busy: busy() }; lay(el, i); if (other) slideIn(el); song = me; v = $(".hm-hero video", el);
    const mine = v, on = $(".hm-pick [aria-current]", el); const page = $(".hm", el), { chunks, gains } = await BestMoments.view(x.s); if (song !== me || !mine.isConnected) return;
    if (!Picks.there(x.m, chunks)) { toast("This video is no longer available."); over(el); return; }
    // Recorded as one sound: all of it. Only the game's isn't there, and the speaker would do nothing.
    Sound.muted = !loud; Sound.even(gains); Sound.as(Picks.sounds(x.m, chunks)?.one ? "all" : Picks.how(x.s.id, x.m.at_ms));
    const { start_ms: a, end_ms: z } = x.m, end = () => setTimeout(() => song === me && over(el)); mine._shown = true;
    mine.onplaying = () => { mine.hidden = false; $(".hm-hero canvas:not(.hold)", el)?.remove(); }; mine.onplay = mine.onpause = () => page.classList.toggle("plays", !mine.paused);
    const f = (me.f = new Footage(mine, chunks, (t) => {
      if (!me.f || song !== me || t == null) return; on?.style.setProperty("--p", `${Math.max(0, Math.min(100, ((t - a) / (z - a)) * 100)).toFixed(1)}%`);
      if (t >= z - 30 && me.f.pending == null && !mine.seeking) end();
    }, (gap) => gap && end()));
    f.range = [a, z]; f.home = a; f.onStop = end; f.seek(a, true);
  }
  // Over, or Escape: all as before.
  function over(el) { const inside = $(".hm-hero", el)?.contains(document.activeElement); lay(el, at); loop(el); if (inside) $(".hm-hero button.go", el)?.focus({ preventScroll: true }); draw(); }
  // Turned on while none plays: the one that's large plays, with sound.
  function mute() { const el = $("#hm"); loud = !loud; Sound.muted = !loud; if (loud && Sound.vol === 0) { Sound.vol = .5; Sound.save(); } sign(el); if (song) song.f?.applySound(); else if (loud) play(el, at); }
  // The keys of every video in the app.
  document.addEventListener("keydown", (e) => {
    if (!song || e.ctrlKey || e.metaKey || e.altKey || taken(e)) return;
    if (e.key === "Escape") { e.preventDefault(); over($("#hm")); } else if (/^m$/i.test(e.key)) mute(); else if (e.key === " " && !e.target.matches("button, a, summary")) { e.preventDefault(); song.f?.toggle(); }
  });
  // What the large one shows now stays there until the next one has its picture: no empty moment in between.
  function held() {
    if (!v?.videoWidth || v.hidden || v.readyState < 2) return $(".hm-hero canvas");
    const c = document.createElement("canvas"); c.width = v.videoWidth; c.height = v.videoHeight; try { c.getContext("2d").drawImage(v, 0, 0); } catch { return null; } return c;
  }
  // The room behind it all has the colour of the map you played last (the owner, 1 January), whichever highlight is large.
  const lamp = () => art(state.sessions.find((s) => s.id !== state.status?.live?.id) || state.sessions[0]);
  // The games slide sideways: wheel, drag, arrows, or Tab and the arrow keys.
  function slide(el) {
    const row = $(".hm-games .row", el), main = $("main"); if (!row) return;
    const btn = $$(".hm-games [data-go]", el), max = () => row.scrollWidth - row.clientWidth;
    const mark = () => { btn[0].disabled = row.scrollLeft < 2; btn[1].disabled = row.scrollLeft > max() - 2; };
    btn.forEach((b) => (b.onclick = () => row.scrollBy({ left: Number(b.dataset.go) * row.clientWidth * .8, behavior: calm() ? "auto" : "smooth" }))); row.onscroll = mark; mark();
    // The wheel slides them only while the page itself has nowhere to scroll.
    row.addEventListener("wheel", (e) => { if (main.scrollHeight > main.clientHeight + 2 || Math.abs(e.deltaX) > Math.abs(e.deltaY)) return; e.preventDefault(); row.scrollLeft += e.deltaY; }, { passive: false });
    let x = null, moved = false;
    row.onpointerdown = (e) => { moved = false; if (!e.button && e.pointerType !== "touch") x = [e.clientX, row.scrollLeft]; };
    row.onpointermove = (e) => { if (!x) return; const d = e.clientX - x[0]; if (!moved && Math.abs(d) < 6) return; if (!moved) { moved = true; row.setPointerCapture(e.pointerId); } row.scrollLeft = x[1] - d; };
    row.onpointerup = row.onpointercancel = () => { x = null; };
    row.addEventListener("click", (e) => { if (moved) { e.preventDefault(); e.stopPropagation(); moved = false; } }, true);
    row.onkeydown = (e) => { const d = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : 0, c = $$("a", row), i = c.indexOf(document.activeElement); if (!d || i < 0) return; e.preventDefault(); c[i + d]?.focus(); };
  }
  // Once a night's games are read and the game is closed: how did the app do?
  // Once a night, never about old ones. Null: nothing to ask.
  function asks(all, s, set, now = Date.now()) {
    if (!all?.length || !s || s.game_running || s.live || set?.ask_feedback === false) return null;
    const n = BestMoments.nights(all, now)[0], last = Math.max(...n.games.map((g) => g.started_ms)); let asked = null; try { asked = localStorage.getItem("fr.asked"); } catch {}
    if (n.games.some((g) => g.reading) || now - last > 36 * 36e5 || asked === n.date) return null;
    return { night: n.date, text: `How did Showcase do${/^(tonight|last night|today|yesterday)$/i.test(n.name) ? " " + n.name.toLowerCase() : ""}?` };
  }
  // The newest game that says so had another name on its boards than the one in
  // Settings: were you renamed? Asked once for each name.
  const plain = (n) => String(n || "").replace(/#.*/, "").trim();
  function renamed(all, s, set) {
    if (!set?.player_name || !s || s.player_name_missing || s.game_running || s.live) return null;
    const byNew = (all || []).filter((x) => !x.reading).sort((a, b) => b.started_ms - a.started_ms), g = byNew.find((x) => x.name_seen && x.name_set);
    // Played under another setting: it says nothing about the one of now.
    if (!g || plain(g.name_set) !== plain(set.player_name) || plain(g.name_seen) === plain(g.name_set)) return null;
    let no = null; try { no = localStorage.getItem("fr.nameNo"); } catch {}
    const key = `${plain(set.player_name)}>${g.name_seen}`;
    return no === key ? null : { name: g.name_seen, was: plain(set.player_name), last: g === byNew[0], key };
  }
  // The one that plays goes on there, at the same moment.
  const watch = (x) => { const f = song?.x === x && song.f, t = f ? f.abs() : null, pic = f ? held() : null; stop(); One.open(x, [], list, t, pic); };
  // Lets go of the video. Off the page it would stay open for as long as Home knew it.
  function stop() { const f = song?.f; song = null; if (f) { v.onplaying = v.onplay = v.onpause = null; f.destroy(); $(".hm.plays")?.classList.remove("plays"); } if (!v) return; v.onloadedmetadata = v.onseeked = v.ontimeupdate = v.onerror = null; v.pause(); v.removeAttribute("src"); v.load(); v = null; }
  const go = () => { if (!song && v?.isConnected && v.src && !calm() && !busy() && !Seen.rest()) v.play().catch(() => {}); };
  async function loop(el) {
    v = $(".hm-hero video", el); if (!v) return;
    const mine = v, x = list[at];
    const l = await film(x), bare = () => mine.isConnected && $(".hm-hero canvas", el)?.remove(); if (!mine.isConnected) return; if (!l.length) return bare();
    mine.onerror = bare;
    const all = l.reduce((a, p) => a + p.to - p.from, 0), on = $(".hm-pick [aria-current]", el); let k = 0, was = 0;
    const from = (i) => { k = i; was = l.slice(0, i).reduce((a, p) => a + p.to - p.from, 0); if (mine.getAttribute("src") === l[i].src) mine.currentTime = l[i].from; else mine.src = l[i].src; go(); };
    mine.onloadedmetadata = () => { mine.currentTime = l[k].from; };
    mine.onseeked = () => {
      if (!mine.hidden) return; mine.hidden = false;
      const a = $(".hm-hero canvas", el) && Motion.anim(mine, [{ opacity: 0 }, { opacity: 1 }], { duration: Motion.dur("slow") }); a ? a.finished.then(bare, () => {}) : bare();
    };
    // To its end, and on to the next one. Not under your mouse or your keys: then it starts over.
    mine.ontimeupdate = () => {
      on?.style.setProperty("--p", `${Math.max(0, Math.min(100, ((was + mine.currentTime - l[k].from) / all) * 100)).toFixed(1)}%`);
      if (mine.currentTime < l[k].to && !mine.ended) return;
      if (k < l.length - 1) from(k + 1); else if (list.length > 1 && !$(":is(.hm-hero, .hm-pick):is(:hover, :has(:focus-visible))", el)) bring(el, (at + 1) % list.length); else from(0);
    };
    from(0);
  }
  document.addEventListener("seen", () => (song ? Seen.now() || song.f?.stop() : Seen.rest() ? v?.pause() : go()));
  async function render() {
    state.openMoment = null;
    setPage(`<div id="home"><div id="dash-banner"></div><div id="dash-mic"></div><div id="hm"></div></div>`);
    updateLive(); draw(); // what's known already, at once
    await Promise.all([loadGames(), Stats.load().catch(() => (state.progress ||= { games: [] }))]); draw(); updateLive();
  }
  return { render, draw, busy, asks, renamed, stop, preview };
})();
if (typeof module !== "undefined") module.exports = { Home };
