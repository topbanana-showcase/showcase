"use strict";
// The moving pictures of the Highlights page, all of it straight from the game's own
// video. On top plays a montage of the last night you played, by itself and without
// sound: your team walking out, then the action in its highlights. Watch opens it
// large, as a film with sound (ui/film.js). Where your team and the celebration of a
// win are, the after-game look says (app/src/stage.rs).
// A clip in the list plays its best seconds in its own card while the mouse rests on
// it, and only those: you're looking for a clip there, and an intro would hide which
// one it is.
const Banner = (() => {
  const REST = 80, FLASH = 520; // ms
  const el = () => $("#bn");

  // ---- what plays ----
  // The best seconds: as many as can be of what the clip is about.
  function best(m, round) {
    const did = [...(round?.events || []).filter((e) => (e.kind === "elim" || e.kind === "revive") && !gone(e)), ...(round?.objectives || []).filter((o) => o.kind === "cashout_stolen" && o.who === "you")].map((e) => e.t_ms);
    const all = [...new Set([m.at_ms, ...did])].filter((t) => t >= m.at_ms && t < m.end_ms).sort((a, b) => a - b);
    const of = (t) => all.filter((u) => u >= t && u <= t + 8000);
    const at = all.reduce((a, t) => (of(t).length > of(a).length ? t : a), m.at_ms), last = of(at).at(-1) ?? at;
    const from = Math.max(m.start_ms, at - 2500), to = Math.min(m.end_ms, Math.max(from + 8000, last + 1500));
    return [Math.max(m.start_ms, Math.min(from, to - 8000)), to];
  }
  // One scene for each file it runs over: { src, file, game, from, to, look, into,
  // turn }, in seconds of that file. game: the file with only the game's sound.
  // into: how it comes in. turn: where the tunnel starts.
  const scenes = (chunks, [from, to], look, into, turn) => (BestMoments.pieces(chunks, from, to) || []).map((p, i) => ({ ...p, look, into: i ? "cut" : into, turn: turn == null ? null : (turn - p.start_ms) / 1000 }));
  // Your team before the round of `m`, or the first: the stage, then the tunnel.
  const team = (m, { session: s, chunks }) => { const i = BestMoments.intro(s.stage, m?.at_ms); return i ? scenes(chunks, [i.from_ms, i.flash_ms], "team", "flash", i.tunnel_ms) : []; };
  const seconds = (m, { session: s, chunks }) => scenes(chunks, best(m, s.matches?.[m.round]), "clip", "flash");

  // ---- the montage ----
  // Your elims, defib saves and steals of the last night you played, and nothing else:
  // the app says which can be seen and how far a cut round each can go
  // (app/src/action.rs). A highlight that is in shows all of its own, in order.
  // How long the cuts are, all of it: [before the first of them in it, after the last], in
  // ms. far: how far into the montage, 0 to 1. The first one comes out of the white
  // flash, and the last one has room.
  const pace = (far) => [1000, 750], OUT = 300, FINAL = [1100, 900];
  // LEAST: with fewer cuts the nights before fill it up to that. MOST: ms of all of them, about.
  // DOORS: after the last elim until the red doors of a win are shut; the announcer
  // speaks 2.8 s before that, right after it.
  const LEAST = 4, MOST = 22500, DOORS = 2900;
  const LONG = pace(.5)[0] + pace(.5)[1];
  // One of them as a scene, up to so long before and after; null: too little of it is
  // there. elim: when the last of them is, in seconds of the file.
  function cut(x, a, view, [before, after]) {
    const p = scenes(view.chunks, [Math.max(a.first_ms - before, a.open_ms), Math.min(a.at_ms + after, a.clear_ms)], "clip", "cut");
    // Where a file ends or starts it is that much shorter.
    const s = p.find((s) => s.start_ms + s.from * 1000 <= a.first_ms - 550 && s.start_ms + s.to * 1000 >= a.at_ms + 350);
    return s ? { ...s, x, a, elim: (a.at_ms - s.start_ms) / 1000 } : null;
  }
  // How much of its file comes after one, in seconds.
  const left = async (c) => { const f = (await BestMoments.view(c.x.s)).chunks.find((f) => f.file === c.file); return Math.max(0, f.end_ms - f.start_ms - c.to * 1000 - 100) / 1000; };
  // The last one until the doors; null: you go down, the round ends or something else of yours happens.
  const toDoors = (x, a, view) => { const c = cut(x, a, view, [FINAL[0], DOORS]); return c && c.to - c.elim > DOORS / 1000 - .001 ? c : null; };
  // How good a highlight is for it: the most elims with no more than 8 s from one to
  // the next, then the most with saves and steals, then how quick those were. As good: more points.
  function run(l) {
    let best = null, r = null; const more = (p, q) => p.n - q.n || p.all - q.all || q.long - p.long;
    for (const a of l) { const on = r && a.first_ms - r.at <= 8000; r = { n: (on ? r.n : 0) + a.elims, all: (on ? r.all : 0) + a.deeds, from: on ? r.from : a.first_ms, at: a.at_ms }; r.long = r.at - r.from; if (!best || more(r, best) > 0) best = r; }
    return best;
  }
  const better = (p, q) => q.run.n - p.run.n || q.run.all - p.run.all || p.run.long - q.run.long;
  // The second best opens it, and from there it goes up to end. Not more than three
  // cuts of one round in a row where another highlight can go between. crown: goes right
  // before end, after an elim: two steals in a row stand still. Null: it can't.
  function order(l, end, crown) {
    const [first, ...rest] = l.filter((h) => h !== end), round = (h) => h.x.s.id + ":" + h.x.m.round;
    const go = (left, most, was, n, last) => {
      if (!left.length && crown) return last?.cuts.at(-1).a.elims ? [crown, end] : null;
      if (!left.length) return was === round(end) && n + end.cuts.length > most ? null : [end];
      const tried = new Set();
      for (const h of left) {
        const r = round(h), m = (r === was ? n : 0) + h.cuts.length; if (tried.has(r) || (r === was && m > most)) continue;
        tried.add(r); const more = go(left.filter((o) => o !== h), most, r, m, h); if (more) return [h, ...more];
      }
      return null;
    };
    for (let most = 3; !crown || most <= l.flatMap((h) => h.cuts).length; most++) { const all = go(first ? [first, ...rest.reverse()] : [], most, "", 0); if (all) return all; }
    return null;
  }
  // You are hit in a cut: your health falls (`Health` in app/src/hp.rs), by more than the bar's own unrest.
  const HURT = 10;
  function hit({ health }, c) {
    const line = (health?.own || "").split(",").map((p) => p.split(" ")).map(([t, v]) => [health?.from_ms + t * 100, v === "-" ? null : +v]), from = c.start_ms + c.from * 1000, to = c.start_ms + c.to * 1000;
    return line.some(([t, v], i) => t > from && t < to && v != null && line[i - 1]?.[1] - v >= HURT);
  }
  // Your steal that won you a tournament, seconds before it paid (`late`), as a highlight of
  // one cut as short as any. Only with a fight in the picture: you're hit in it, or have an
  // elim in it. was: it is in already, as this one. Null: none, or in with more of its highlight. A teammate's isn't taken: when it was
  // done isn't known exactly, and it often isn't in your picture.
  async function winner(games, took) {
    for (const s of games.filter((s) => s.result === "victory")) {
      const view = await BestMoments.view(s); if (!view.session.tournament) continue;
      for (const m of BestMoments.every(view).filter((m) => m.watch && !(m.vote < 0) && m.sorts?.includes("late"))) for (const a of m.action || []) {
        const r = view.session.matches[m.round]; if (!r?.objectives?.some((o) => o.kind === "cashout_stolen" && o.who === "you" && o.decided === "won" && o.t_ms > a.at_ms - 300 && o.t_ms < a.at_ms + 2500)) continue;
        const was = took.find((h) => h.x.s === s && h.cuts.some((c) => c.a.first_ms <= a.at_ms && a.first_ms <= c.a.at_ms)); if (was?.cuts.length > 1) return null;
        const x = { m, s }, c = cut(x, a, view, pace(.5)); if (c?.game && a.at_ms - a.first_ms <= LONG && (a.elims || hit(r, c))) return { x, view, cuts: [c], was };
      }
    }
    return null;
  }
  // { nights: those it is of, cuts }, or null: too few cuts of them all. When what you
  // did really was the app finds after each game (app/src/beat.rs).
  // skip: without so many of the last nights.
  async function montage(skip = 0) {
    const has = (s) => !s.reading && BestMoments.every(s).some((m) => m.watch && !(m.vote < 0)), nights = BestMoments.nights((state.sessions || []).filter(has)).slice(skip);
    const took = [], enough = () => took.flatMap((h) => h.cuts).length >= LEAST; let left = MOST;
    for (const night of nights) {
      const l = [];
      for (const { m: { at_ms }, s } of BestMoments.find(night.games, { all: true })) {
        const view = await BestMoments.view(s), m = BestMoments.every(view).find((o) => o.at_ms === at_ms); if (!m) continue;
        // Without the file with only the game's sound it would play silent.
        const x = { m, s }, cuts = (m.action || []).map((a) => cut(x, a, view, pace(.5))).filter((c) => c?.game);
        if (cuts.length) l.push({ x, view, cuts, run: run(cuts.map((c) => c.a)) });
      }
      for (const h of l.sort(better)) {
        if (night !== nights[0] && enough()) break;
        const long = h.cuts.reduce((n, { a }) => n + LONG + a.at_ms - a.first_ms, 0);
        // Two highlights can share one.
        if (took.some((o) => o.x.s === h.x.s && o.cuts.some((c) => h.cuts.some((d) => c.a.first_ms <= d.a.at_ms && d.a.first_ms <= c.a.at_ms)))) continue;
        if (long > left && took.length) continue;
        left -= long; took.push(h);
      }
      if (enough()) break;
    }
    const all = took.sort(better).flatMap((h) => h.cuts.map((c) => ({ h, c }))); if (all.length < LEAST) return null;
    // The last: the end of a highlight with room for the doors. Of two elims or more in one, else of the best.
    const room = all.filter(({ h, c }) => c === h.cuts.at(-1) && toDoors(h.x, c.a, h.view)), size = ({ a }) => a.elims * 1e6 - (a.at_ms - a.first_ms);
    const [end] = room.filter(({ c }) => c.a.elims > 1).sort((p, q) => size(q.c) - size(p.c));
    // The steal that won it comes on top of them: nothing goes for it.
    const of = nights.filter((t) => took.some((h) => t.games.includes(h.x.s))), last = (end || room[0] || { h: took[0] }).h, crown = await winner(of.flatMap((t) => t.games), took);
    const list = ((crown && crown.was !== last && order(took.filter((h) => h !== crown.was), last, crown)) || order(took, last)).flatMap((h) => h.cuts.map((c) => ({ h, c }))), n = list.length;
    const cuts = list.map(({ h, c }, i) => { const [before, after] = i === n - 1 ? FINAL : pace(i / (n - 2)); return cut(h.x, c.a, h.view, [before + (i ? 0 : OUT), after]); });
    return { nights: of, cuts };
  }

  // The montage of the newest nights that have an ending: a win, or a round you passed
  // (`ending` in ui/film.js), as `end`. Nights without one don't get a montage, and the
  // last one stays; old: that is so. None has an ending: the newest, as it is, and so
  // is a night that is still to be looked at for one.
  async function ended() {
    let first = null;
    for (let skip = 0; ; skip++) {
      const m = await montage(skip); if (!m) return first;
      const end = await Film.ending(m.nights).catch(() => null); if (end?.won || end?.passed || end?.soon) return { ...m, end, old: skip > 0 };
      first ||= { ...m, end };
    }
  }

  // ---- playing it ----
  const calm = () => window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  // Not while the game runs: it needs the PC for itself.
  const free = () => !Home.busy() && !state.status?.game_running;
  const may = () => Seen.now() && free();
  const fade = (l, from, to, ms) => l.animate([{ opacity: from }, { opacity: to }], { duration: ms, fill: "forwards", easing: "ease-in-out" });
  const later = (f, v) => (v.requestVideoFrameCallback ? v.requestVideoFrameCallback((_, i) => f(i.mediaTime)) : requestAnimationFrame(() => f(v.currentTime)));
  // Plays scenes one after the other in `pic`. The next ones are open at their
  // first picture before they are due, and one goes only when the next shows:
  // never a dark moment in between.
  // ahead: so many are open before they are due; more for short ones.
  // It's silent. on(n, seconds): how far it is.
  function player(pic, { ahead = 1, on: told = () => {} } = {}) {
    let run = 0, cur = null, still = false;
    function drop(l) { const v = $("video", l); if (v) { v.onended = v.onerror = null; v.pause(); v.removeAttribute("src"); v.load(); } l.remove(); }
    // Lets go of every video.
    function stop(ms = 0) {
      run++; cur = null;
      for (const l of $$(".bn-l", pic)) { if (!ms) { drop(l); continue; } $("video", l)?.pause(); fade(l, getComputedStyle(l).opacity, 0, ms); setTimeout(drop, ms + 20, l); }
    }
    // A scene, open and not seen yet. Null: another one was asked for meanwhile,
    // or its file can't be played.
    function open(s, me = run, at = s.from) {
      const l = document.createElement("div"), v = document.createElement("video");
      l.className = "bn-l " + s.look; v.muted = true; v.playsInline = true; v.preload = "auto"; v.tabIndex = -1; l.append(v);
      if (s.look === "won") v.crossOrigin = "anonymous"; // the film reads the red of its doors from it
      return new Promise((done) => {
        const end = (ok) => { v.onloadedmetadata = v.onseeked = v.onerror = null; if (ok && me === run && pic.isConnected) done({ s, l, v }); else { drop(l); done(null); } };
        // Its shape: a game recorded on a wide screen is as wide here.
        v.onloadedmetadata = () => { if (v.videoWidth) l.style.setProperty("--tall", v.videoHeight / v.videoWidth); v.currentTime = at; };
        v.onseeked = () => end(true); v.onerror = () => end(false); v.src = s.src; pic.append(l);
      });
    }
    // Its first picture is really there.
    const shows = (c) => new Promise((r) => { c.v.play().catch(() => {}); c.v.requestVideoFrameCallback?.(() => r()); setTimeout(r, 400); });
    function enter(c, was) {
      if (was && c.s.into === "flash") $(".bn-f", pic).animate([{ opacity: .95 }, { opacity: .95, offset: .12 }, { opacity: 0 }], { duration: FLASH, easing: "ease-out" });
      fade(c.l, 0, 1, was ? 0 : 230); if (was) drop(was.l);
      cur = c; if (still) c.v.pause();
    }
    const over = (c, me) => new Promise((done) => {
      // Its last picture stays: from here its time goes on without the video. A frame
      // early, as the video goes on for one more when it's told to stop.
      const { s, l, v } = c, stands = s.stay - .045;
      const stay = (now) => {
        c.at = Math.max(c.at || 0, now); v.pause(); let was = performance.now();
        const on = () => {
          if (me !== run) return done();
          if (c.at < stands) { c.at = null; if (!still) v.play().catch(() => {}); return later(step, v); } // you went back
          const t = performance.now(); if (!still) { c.at += (t - was) / 1000; told(c.n, c.at - s.from); } was = t;
          return c.at >= s.to ? done() : requestAnimationFrame(on);
        };
        on();
      };
      const step = (now) => {
        if (me !== run) return done();
        // It's black there: nobody sees the picture move to where the tunnel needs it.
        if (s.turn != null) l.classList.toggle("run", now >= s.turn - .05);
        if (s.stay && now >= stands) return stay(now);
        told(c.n, now - s.from);
        return now >= s.to - .02 || v.ended ? done() : later(step, v);
      };
      // At a file's end no frame comes to say so, nor when its file is swapped for a smaller one.
      v.onended = v.onerror = () => done(); later(step, v);
    });
    // more(): the scenes after these, asked for in time; none, and it ends.
    // at(scene, video): that one shows now. from, t: from that scene on, so many seconds
    // in; what shows now stays until then. Says how it went: "end", "none" (nothing
    // of it can be played) or "" (something else plays now).
    async function play(list, { at = () => {}, more = async () => [], from = 0, t = 0 } = {}) {
      const was = cur; if (was) { run++; was.v.pause(); for (const l of $$(".bn-l", pic)) if (l !== was.l) drop(l); }
      const me = run, all = [...list], q = [];
      const load = async (n, t = 0) => {
        for (let bad = 0; bad < 30; bad++, n++, t = 0) {
          if (n >= all.length) { const l = await more(); if (me !== run || !l.length) return null; all.push(...l); }
          const s = all[n], c = await open(s, me, Math.min(s.from + t, s.stay || s.to)); if (me !== run) return null; if (c) return { ...c, n, at: s.stay && s.from + t > s.stay ? s.from + t : null };
        }
        return null;
      };
      const fill = () => { while (q.length < ahead) { const a = q.at(-1)?.p || Promise.resolve(cur), e = { p: a.then((c) => (c && me === run ? load(c.n + 1) : null)) }; e.p.then(() => (e.there = true)); q.push(e); } };
      for (let next = await load(from, t), old = was; ; old = cur) {
        if (me !== run) return ""; if (!next) return cur && cur !== was ? "end" : "none";
        await shows(next); if (me !== run) return "";
        enter(next, old); at(next.s, next.v); fill();
        await over(cur, me); if (me !== run) return "";
        const e = q.shift(); if (!e.there) cur.v.pause(); // a slow disk: the last picture stays until then
        next = await e.p;
      }
    }
    // Stands still where it is, and goes on from there.
    const hush = (on) => { if (on === still) return; still = on; if (!cur) return; if (on) cur.v.pause(); else if (!cur.at) cur.v.play().catch(() => {}); };
    // To another time of the scene that shows. False: it's another scene.
    const jump = (n, t) => { if (cur?.n !== n || cur.v.ended) return false; const c = cur, to = c.s.from + t; if (c.at || (c.s.stay && to > c.s.stay)) c.at = to; c.v.currentTime = Math.min(to, c.s.stay || to); c.v.addEventListener("seeked", () => { if (cur === c) told(n, t); }, { once: true }); return true; };
    return { play, stop, hush, jump, open };
  }

  // ---- on top of the page ----
  const LAST = "fr.opener";
  // show: what plays, and what Watch opens: { intro, cuts, nights, title, small }, or
  // { x } for one clip. lead: the clip whose pictures are there until it plays. stale: a
  // game changed since it was put together. hello: without any highlight yet your team
  // walks out alone: { games, title, small, none }, none: what to do without that either.
  let hello = null, top = null, eye = null, held = false, near = true, lead = null, show = null, stale = false, alive = false, turn = 0, was = "";
  const clips = () => BestMoments.find(state.sessions || []);
  const html = () => `<section class="bn" id="bn" aria-label="Your best moments"${clips().length ? "" : " hidden"}><div class="bn-pic" aria-hidden="true"><i class="bn-f"></i></div><div class="bn-say"><em></em><b></b><small></small><button class="btn primary go" hidden>${ICON.play}Watch</button></div></section>`;
  // The best clip of the last night that has any.
  const newest = () => { const l = clips(); return BestMoments.find(BestMoments.nights(l.map((x) => x.s))[0]?.games || [])[0] || null; };
  // Your team, from another game of those nights each time, one with the game's
  // sound if any has.
  async function opening(games) {
    let last = "", mute = null; try { last = localStorage.getItem(LAST) || ""; } catch {}
    const say = (s, t) => { try { localStorage.setItem(LAST, s.id); } catch {} return t; };
    for (const [, s] of games.map((s) => [(s.id === last) + Math.random(), s]).sort((a, b) => a[0] - b[0])) {
      const t = team(null, await BestMoments.view(s)); if (t.length && t.every((c) => c.game)) return say(s, t); if (t.length) mute ??= [s, t];
    }
    return mute ? say(...mute) : [];
  }
  const where = (y) => { const n = BestMoments.nights([y.s])[0]; return `${Game.nameOf(y.s)}, ${Date.now() - y.s.started_ms < 6 * 864e5 ? "" : n.date + ", "}${n.name}`.replace(/, (Tonight|Today|Last night|Yesterday)$/, (t) => t.toLowerCase()); };
  // "Last night's highlights"; an older night by its date: "Your night of Dec 22".
  // old: you played since.
  const called = (l, old) => (l.length > 1 ? (old ? `Your nights of ${span(l)}` : "Your last few nights") : /^(Tonight|Today|Last night|Yesterday)$/.test(l[0].name) ? `${l[0].name}'s highlights` : `Your ${/night/.test(l[0].name) ? "night" : "day"} of ${l[0].date}`);
  // "Dec 22 to 24".
  function span(l) { const a = l.at(-1).date, z = l[0].date; return a === z ? a : `${a} to ${a.split(" ")[0] === z.split(" ")[0] ? z.split(" ")[1] : z}`; }
  function say(em, title, small, go) { const b = el(); if (!b) return; $("em", b).textContent = em; $("b", b).textContent = title; $("small", b).textContent = small; $(".go", b).hidden = !go; b.hidden = false; }
  const greet = () => say(free() ? "Your team" : "", hello.title, hello.small); // while you play a map is there
  const tell = (s) => { show = s; if (s.hello) greet(); else if (s.cuts) say("Your montage", s.title, s.small, true); else say("Your best moment", s.x.m.title, where(s.x), true); };
  // What plays now: with too few clips for a montage the best one.
  async function build() {
    if (hello) { const list = await opening(hello.games); return { hello: true, list }; }
    const m = await ended(); if (m) {
      const intro = await opening(BestMoments.nights(state.sessions.filter((s) => !s.reading)).filter((n) => m.nights.some((o) => o.key === n.key)).flatMap((n) => n.games)), n = new Set(m.cuts.map((c) => c.x)).size;
      if (intro.length) m.cuts[0].into = "flash"; const list = [...intro, ...m.cuts, ...(m.end?.passed?.show || [])];
      return { ...m, intro, list, title: called(m.nights, m.old), small: `${n} highlight${n === 1 ? "" : "s"}, ${span(m.nights)}` };
    }
    const x = newest(); if (!x) return null;
    const v = await BestMoments.view(x.s), l = team(x.m, v); return { x, list: [...l, ...seconds(x.m, v)] };
  }
  async function start() {
    if (!el() || !lead) return;
    const me = ++turn, mine = top; was = key(); alive = false; stale = false;
    if (!free()) { mine.stop(160); if (hello) greet(); else if (!show) say("Your best moments", "They play here after your game", ""); return map(); }
    // Its video opens in a moment. If it takes longer: the small picture the app has of it.
    const soon = setTimeout(blurred, 250, lead), none = () => { clearTimeout(soon); if (me === turn) { alive = false; mine.stop(160); if (hello) hello.none(); else map(); } };
    let next = await build(); if (me !== turn) return clearTimeout(soon); if (!next?.list.length) return none();
    if (calm()) {
      mine.stop(160); const s = next.list[0], c = await mine.open(s, undefined, Math.min(s.from + 2, s.to)); if (me !== turn) return clearTimeout(soon);
      if (!c) return none(); clearTimeout(soon); alive = true; tell(next); fade(c.l, 0, 1, 230); return bare();
    }
    // Around again: with what the games have now. What is said changes with it.
    const more = async () => { if (stale || hello) { stale = false; next = (await build()) || next; } return me === turn ? (next.list = next.list.map((s) => ({ ...s }))) : []; };
    const how = await mine.play(next.list, { more, at(s) { clearTimeout(soon); if (!alive) { alive = true; bare(); } if (s === next.list[0] && show !== next) tell(next); } });
    if (how) none();
  }
  // One picture that stays: the map's, while you play or without video.
  function under(cls, pic) { const l = document.createElement("div"); l.className = "bn-l under " + cls; l.append(pic); $(".bn-pic", el()).prepend(l); fade(l, 0, 1, 230); }
  function map() { if (!el() || !lead) return; bare(); const i = document.createElement("i"); i.className = "shot"; i.style.cssText = mapVars(mapLook(lead.s.map, lead.s.id)); under("map", i); }
  async function blurred(y) {
    const me = turn, v = await BestMoments.view(y.s), i = BestMoments.intro(v.session.stage, y.m?.at_ms), box = document.createElement("i"); if (me !== turn || alive || !el() || !i) return;
    if (BestMoments.tile(box, { start_ms: i.from_ms, at_ms: i.from_ms + 1000, end_ms: i.flash_ms }, v.pictures)) under("soft", box);
  }
  // The video is there: what was under it goes.
  const bare = () => $$(".bn .under").forEach((l) => { fade(l, getComputedStyle(l).opacity, 0, 230); setTimeout(() => l.remove(), 250); });
  const key = () => [free(), calm()].join();
  // On the page. open: what Watch does with `show`. hi: see `hello`.
  async function wire(open, hi = null) {
    stop(); hello = hi; const b = el(); if (!b) return; top = player($(".bn-pic", b), { ahead: 2 });
    held = false; near = true; $(".go", b).onclick = () => show && open(show);
    // The film is put together while the mouse is on its way: it's ready when you click.
    $(".go", b).onpointerenter = () => { if (show?.cuts) Film.of(show).catch(() => {}); };
    eye = new IntersectionObserver(([e]) => { near = e.isIntersecting; quietly(); }, { root: $("main"), threshold: .2 }); eye.observe(b);
    const mine = top; lead = hello ? await walked(hello.games) : newest(); if (mine !== top) return;
    if (lead) { if (hello) greet(); quietly(); start(); } else hello?.none();
  }
  // The newest of them with your team on video.
  async function walked(games) { for (const s of games) if (team(null, await BestMoments.view(s)).length) return { s }; return null; }
  // A game changed: it's in the next time around, or at once when nothing plays.
  function changed() { if (!lead || !el()) return; stale = true; lead = newest() || lead; if (!alive && free()) start(); }
  // The list changed. hi: still no highlight; with the first one they play at once.
  function again(hi = null) { const first = hello && !hi; hello = hi; if (hello) greet(); if (first) alive = false; changed(); }
  // Out of view, under something large or with the window away it stands still.
  const quietly = () => top?.hush(!near || held || !Seen.now());
  let large = null; // the montage in the large player
  function look() {
    // The game in its menu: what you asked to watch may play, as a clip may.
    if (!may()) off(); if (Home.busy() || !Seen.now()) large?.rest();
    quietly(); if (lead && el() && key() !== was) start();
  }

  // ---- in a card ----
  let on = null, timer = 0; // the one that plays
  function off() {
    clearTimeout(timer); if (!on) return; const { t, p, box } = on; on = null;
    t.classList.remove("up", "plays"); p.stop(120); setTimeout(() => box.remove(), 160);
  }
  async function play(b, y) {
    if (on?.b === b || held || !may() || calm() || !b.isConnected) return; off();
    const t = b.parentElement, box = document.createElement("i"); box.className = "cd-v"; box.innerHTML = `<i class="bn-f"></i>`; $(".shot", b).after(box);
    const mine = (on = { b, t, box, p: player(box) }); t.classList.add("up");
    const list = seconds(y.m, await BestMoments.view(y.s)); if (on !== mine || !list.length) return;
    if (await mine.p.play(list, { more: async () => list, at: () => t.classList.add("plays") }) && on === mine) off();
  }
  // The mouse resting on a clip, or the keyboard on it, plays it.
  function card(b, y) {
    const t = b.parentElement, go = () => { clearTimeout(timer); timer = setTimeout(play, REST, b, y); }, leave = () => { clearTimeout(timer); if (on?.b === b) off(); };
    t.addEventListener("mouseenter", go); t.addEventListener("mouseleave", leave); b.addEventListener("focus", () => b.matches(":focus-visible") && go()); b.addEventListener("blur", () => !t.matches(":hover") && leave());
  }

  // The film of the montage in the large player: it stands still in a match.
  function reel(pic, made, to) { const f = Film.play(pic, made, to); large = { ...f, destroy() { large = null; f.destroy(); } }; look(); return large; }

  const hold = (yes) => { held = yes; off(); quietly(); };
  function stop() { off(); turn++; eye?.disconnect(); eye = null; top?.stop(); top = null; lead = show = hello = null; alive = false; }
  document.addEventListener("seen", look);
  return { html, wire, card, changed, again, look, hold, stop, best, seconds, team, scenes, montage, ended, left, toDoors, player, reel };
})();
if (typeof module !== "undefined") module.exports = { Banner };
