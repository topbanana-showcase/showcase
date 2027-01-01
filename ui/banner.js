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
  const el = () => $("#bn"); let wideFilm = false; // the last one played was recorded on an ultrawide screen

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
  const entire = (m, { chunks }) => scenes(chunks, [m.start_ms, m.end_ms], "clip", "flash"); // on Saved: to watch, all of it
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
  // The cuts of a montage and what ends them (`ending` in ui/film.js), as [cuts, ending], for
  // the picture on top and for Watch. With a win the last goes on until the doors, if it can.
  async function closed(cuts, end) {
    const { won, passed } = end || {}, l = [...cuts];
    if (won) { const c = l.pop(); l.push(toDoors(c.x, c.a, await BestMoments.view(c.x.s)) || c); l[0] = { ...l[0], into: "flash" }; }
    return [l, (won || passed)?.show || []];
  }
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
  // before end, after an elim: two steals in a row stand still. Null: it can't. go doesn't look
  // at every order: before more of a round may follow each other, the others go downwards.
  function order(l, end, crown) {
    const [first, ...rest] = l.filter((h) => h !== end), ways = first ? [[first, ...[...rest].reverse()], [first, ...rest]] : [[]], round = (h) => h.x.s.id + ":" + h.x.m.round;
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
    for (let most = 3; !crown || most <= l.flatMap((h) => h.cuts).length; most++) for (const way of ways) { const all = go(way, most, "", 0); if (all) return all; }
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
    const has = (s) => !s.reading && BestMoments.every(s).some((m) => m.watch && !(m.vote < 0)), nights = BestMoments.nights(BestMoments.mine(state.sessions || []).filter(has)).slice(skip);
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
    const cuts = list.map(({ h, c }, i) => { const [before, after] = i === n - 1 ? FINAL : pace(i / (n - 2)); return cut(h.x, c.a, h.view, [before + (i ? 0 : OUT), after]) || c; }); // the file beside it is gone: as short as the others
    return { nights: of, cuts, next: skip + nights.indexOf(of.at(-1)) + 1 }; // next: the first night none of it is from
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

  // The last ones, newest first, n at most: the next is of the nights before the one it follows,
  // and each has an ending. It doesn't go back further than so many nights without one.
  async function recent(n, far = 8) {
    const l = [];
    for (let skip = 0, none = 0; l.length < n && none < far; ) {
      const m = await montage(skip); if (!m) break;
      const end = await Film.ending(m.nights).catch(() => null);
      if (end?.won || end?.passed) { l.push({ ...m, end, old: skip > 0 }); skip = m.next; } else { skip++; none++; }
    }
    return l;
  }
  // One of them as a film: your team walks out, then its cuts, then the ending. Only a game
  // that is in it can start it: on another one your team had another name.
  async function dressed(m) {
    const intro = await opening([...new Set(m.cuts.map((c) => c.x.s))]), n = new Set(m.cuts.map((c) => c.x)).size;
    if (intro.length) m.cuts[0].into = "flash"; const [l, show] = await closed(m.cuts, m.end);
    if (m.end?.won) l.push({ ...l.pop(), shut: m.end.rules }); // the red doors close over it
    const list = [...intro, ...l, ...show];
    return { ...m, intro, list, title: called(m.nights, m.old), small: `${n} highlight${n === 1 ? "" : "s"}, ${span(m.nights)}` };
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
  // It's silent. on(n, seconds): how far it is. soft: how long the first one takes to come in, in ms.
  function player(pic, { ahead = 1, soft = 230, on: told = () => {} } = {}) {
    let run = 0, cur = null, still = false, speed = 1;
    function drop(l) { const v = $("video", l); if (v) { v.onended = v.onerror = null; v.pause(); v.removeAttribute("src"); v.load(); } l.remove(); }
    // Lets go of every video. stands: until then its last picture stays, for what is around it to fade.
    function stop(ms = 0, stands = false) {
      run++; cur = null;
      for (const l of $$(".bn-l", pic)) { if (!ms) { drop(l); continue; } $("video", l)?.pause(); if (!stands) fade(l, getComputedStyle(l).opacity, 0, ms); setTimeout(drop, ms + 20, l); }
    }
    // A scene, open and not seen yet. Null: another one was asked for meanwhile,
    // or its file can't be played.
    function open(s, me = run, at = s.from) {
      const l = document.createElement("div"), v = document.createElement("video");
      l.className = "bn-l " + s.look; v.muted = true; v.playsInline = true; v.preload = "auto"; v.tabIndex = -1; v.defaultPlaybackRate = v.playbackRate = speed;
      if (s.look === "won") v.crossOrigin = "anonymous"; // `redOf` reads it
      if (s.look === "team" || s.look === "won") { const w = document.createElement("canvas"); w.className = "bn-wide"; w.width = 32; w.height = 18; l.append(w); }
      l.append(v);
      return new Promise((done) => {
        const end = (ok) => { v.onloadedmetadata = v.onseeked = v.onerror = null; if (ok && me === run && pic.isConnected) done({ s, l, v }); else { drop(l); done(null); } };
        // Its shape: a game recorded on a wide screen is as wide here.
        v.onloadedmetadata = () => { if (v.videoWidth) { l.style.setProperty("--tall", v.videoHeight / v.videoWidth); wideFilm = v.videoWidth / v.videoHeight > 2; pic.closest(".bn")?.classList.toggle("wide-film", wideFilm); } v.currentTime = at; };
        v.onseeked = () => { if (s.look === "won") l.style.setProperty("--red", redOf(v)); end(true); }; v.onerror = () => end(false); v.src = s.src; pic.append(l);
      });
    }
    // The same picture, tiny and soft, behind a video that can't be as wide as the banner
    // (`.bn-wide`), and beside it on an ultrawide one (`.bn-side`). Only where it's seen.
    const widen = (c) => { for (const w of [$(".bn-wide", c.l), pic.parentElement && $(".bn-side canvas", pic.parentElement)]) if (w?.offsetWidth) w.getContext("2d").drawImage(c.v, 0, 0, 32, 18); };
    // Its first picture is really there.
    const shows = (c) => new Promise((r) => { c.v.play().catch(() => {}); c.v.requestVideoFrameCallback?.(() => r()); setTimeout(r, 400); });
    function enter(c, was) {
      if (was && c.s.into === "flash") $(".bn-f", pic).animate([{ opacity: .95 }, { opacity: .95, offset: .12 }, { opacity: 0 }], { duration: FLASH, easing: "ease-out" });
      widen(c); fade(c.l, 0, 1, was ? 0 : soft); if (was) drop(was.l);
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
          const t = performance.now(); if (!still) { c.at += ((t - was) / 1000) * speed; told(c.n, c.at - s.from); } was = t;
          return c.at >= s.to ? done() : requestAnimationFrame(on);
        };
        on();
      };
      const step = (now) => {
        if (me !== run) return done();
        // Nobody sees the picture move there: it's black before the tunnel, and before the winners all red.
        if (s.turn != null) l.classList.toggle("run", now >= s.turn - .05);
        widen(c);
        if (s.stay && now >= stands) return stay(now);
        told(c.n, now - s.from); if (s.shut) (c.red ||= doors(pic, l, s.shut, (r) => [r.clientWidth, r.clientHeight])).at(s.to - now);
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
    // So many times as fast, also what is ready already.
    const rate = (x) => { if (x === speed) return; speed = x; for (const v of $$("video", pic)) v.defaultPlaybackRate = v.playbackRate = x; };
    return { play, stop, hush, jump, open, rate };
  }

  // The red the winners start with. Not from the edge: a wide picture can have black there
  // (red_at in clipshow.rs). Null: it isn't open yet.
  function redOf(w) {
    if (!(w?.readyState > 1)) return null;
    try { const c = document.createElement("canvas"); c.width = c.height = 1; const x = c.getContext("2d"); const mid = Math.min((w.videoHeight * 16) / 9, w.videoWidth); x.drawImage(w, (w.videoWidth - mid) / 2 + mid / 40, w.videoHeight / 2, 1, 1, 0, 0, 1, 1); return `rgb(${[...x.getImageData(0, 0, 1, 1).data].slice(0, 3)})`; } catch { return null; }
  }
  // The red doors, as they close in a clip (doors_at in clipshow.rs), in the colour the
  // celebration shows them shut in. host: what they are in. fit: how wide and high the
  // picture is there. at(left): so many seconds until they are shut.
  function doors(pic, host, rules, fit) {
    const red = document.createElement("i"), u = document.createElement("u"); let found = null; red.className = "bn-d"; red.hidden = true; red.append(u); host.append(red);
    return { remove: () => red.remove(), at(left) {
      const long = rules.doors_ms / 1000, done = Math.min(1, (.034 - left + long) / long), shut = done > 0 && left > .001; red.hidden = !shut; if (!shut) return;
      const [w, h] = fit(red), lean = rules.doors_lean, soft = rules.doors_soft, edge = 1 - (1 + (lean * h) / w + soft) * (1 - done) + soft;
      red.style.setProperty("--red", (found ||= redOf($(".bn-l.won video", pic))) || "#c10a3e"); red.style.setProperty("--soft", (soft / 1.6) * 100 + "%"); u.style.transform = `translateX(${(edge - 1.6) * w}px) skewX(${Math.atan(lean)}rad)`;
    } };
  }

  // ---- on top of the page ----
  const LAST = "fr.opener";
  // show: what plays, and what Watch opens: { intro, cuts, nights, title, small }, or
  // { x } for one clip. lead: the clip whose pictures are there until it plays. stale: a
  // game changed since it was put together. hello: without any highlight yet your team
  // walks out alone: { games, title, small, none }, none: what to do without that either.
  // one: on Saved, what gives the next highlight to play there, each time it's asked (ui/showcase.js).
  let one = null, hello = null, top = null, eye = null, held = false, near = true, lead = null, show = null, stale = false, alive = false, turn = 0, was = "";
  const clips = () => BestMoments.find(BestMoments.mine(state.sessions || []));
  const html = (has = clips().length) => `<section class="bn${wideFilm ? " wide-film" : ""}" id="bn" aria-label="Your highlights"${has ? "" : " hidden"}><div class="bn-pic" aria-hidden="true"><i class="bn-f"></i></div><div class="bn-say"><em></em><b></b><small></small><button class="btn primary go" hidden>${ICON.play}Watch</button></div></section>`;
  // Between its two pairs of bars. sign: the logo, or what the page has as its own. ghost: what stands faint behind the words.
  function dress(sign, ghost = sign) {
    const b = el(), put = (c, of = sign) => { const m = of.cloneNode(true); m.setAttribute("class", c); return m; }; if (!b) return;
    b.classList.add("cut"); b.insertAdjacentHTML("beforeend", '<i class="bn-side" aria-hidden="true"><canvas width="32" height="18"></canvas></i><i class="bn-bar"></i><i class="bn-bar two"></i><i class="bn-bar three"></i><i class="bn-bar four"></i>');
    if (sign) { b.append(put("bn-ghost", ghost)); $(".bn-say", b).prepend(put("bn-mark")); }
  }
  // The best clip of the last night that has any.
  const newest = () => { const l = clips(); return BestMoments.find(BestMoments.nights(l.map((x) => x.s))[0]?.games || [])[0] || null; };
  // Your team, from another of those games each time, one with the game's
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
  // From the first to the last of those nights, in days.
  const apart = (l) => Math.round((new Date(l[0].key) - new Date(l.at(-1).key)) / 864e5);
  // "Last night's montage"; an older night by its date: "Montage of Dec 22".
  // old: you played since. Nights a week apart aren't your last few: the games between are deleted.
  const called = (l, old) => (l.length > 1 ? (old || apart(l) > 6 || Date.now() - new Date(l[0].key) > 7 * 864e5 ? `Montage of ${span(l)}` : "Your last few nights") : /^(Tonight|Today|Last night|Yesterday)$/.test(l[0].name) ? `${l[0].name}'s montage` : `Montage of ${l[0].date}`);
  // One that is saved is called the same: by the days it is of, as they are called now.
  const of = (days) => BestMoments.nights(days.map((started_ms) => ({ started_ms }))), named = (days, old) => called(of(days), old), dated = (days) => span(of(days));
  // "Dec 22 to 24"; two nights with others between: "Dec 22 and 29".
  function span(l) { const a = l.at(-1).date, z = l[0].date; return a === z ? a : `${a} ${l.length === 2 && apart(l) > 1 ? "and" : "to"} ${a.split(" ")[0] === z.split(" ")[0] ? z.split(" ")[1] : z}`; }
  function say(em, title, small, go) { const b = el(); if (!b) return; $("em", b).textContent = em; $("b", b).textContent = title; $("small", b).textContent = small; $(".go", b).hidden = !go; b.classList.toggle("opens", !!go); b.hidden = false; if (go) Back.ready($(".go", b)); }
  const greet = () => say(free() ? "Your team" : "", hello.title, hello.small); // while you play a map is there
  const tell = (s) => { show = s; if (one && s.x) lead = s.x; if (s.hello) greet(); else if (s.cuts) say(/montage/i.test(s.title) ? "" : "Your montage", s.title, s.small, true); else say(one ? (s.x.m.by_app ? "Saved by the app" : "") : "Your best highlight", s.x.m.title, where(s.x), true); };
  // What plays now: with too few clips for a montage the best one. first: the page just opened, or is back.
  async function build(first) {
    if (hello) { const list = await opening(hello.games); return { hello: true, list }; }
    // One after another. They are opened ahead of time, so each scene knows which one it is of. Without its video the next one.
    if (one) { for (let n = 0; n < 9; n++) { const x = first && !n ? lead : one(), of = { x }, list = x ? entire(x.m, await BestMoments.view(x.s)).map((s) => ({ ...s, of })) : []; if (list.length || !x) return { x, list }; } return null; }
    const m = await ended(); if (m) return dressed(m);
    const x = newest(); if (!x) return null;
    const v = await BestMoments.view(x.s), l = team(x.m, v); return { x, list: [...l, ...seconds(x.m, v)] };
  }
  async function start() {
    if (!el() || !lead) return;
    const me = ++turn, mine = top; was = key(); alive = false; stale = false;
    if (!free()) { mine.stop(160); if (hello) greet(); else if (!show) say("Your highlights", "They play here after your game", ""); return map(); }
    // Its video opens in a moment. If it takes longer: the small picture the app has of it.
    const soon = setTimeout(blurred, 250, lead), none = () => { clearTimeout(soon); if (me === turn) { alive = false; mine.stop(160); if (hello) hello.none(); else map(); } };
    let next = await build(true); if (me !== turn) return clearTimeout(soon); if (!next?.list.length) return none();
    if (calm()) {
      mine.stop(160); const s = next.list[0], c = await mine.open(s, undefined, Math.min(s.from + 2, s.to)); if (me !== turn) return clearTimeout(soon);
      if (!c) return none(); clearTimeout(soon); alive = true; tell(next); fade(c.l, 0, 1, 230); return bare();
    }
    // Around again: with what the games have now. What is said changes with it.
    const more = async () => { if (stale || hello || one) { stale = false; next = (await build()) || next; } return me === turn ? (next.list = next.list.map((s) => ({ ...s }))) : []; };
    const how = await mine.play(next.list, { more, at(s) { clearTimeout(soon); if (!alive) { alive = true; bare(); } const now = s.of || (s === next.list[0] ? next : show); if (show !== now) tell(now); } });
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
  async function wire(open, hi = null, pick = null) {
    stop(); hello = hi; one = pick; const b = el(); if (!b) return; top = player($(".bn-pic", b), { ahead: 2 });
    held = false; near = true; $(".go", b).onclick = () => show && open(show); $(".bn-pic", b).onclick = () => b.matches(".opens") && $(".go", b).onclick(); // a click on the picture, as everywhere
    // The film is put together while the mouse is on its way: it's ready when you click.
    $(".go", b).onpointerenter = () => { if (show?.cuts) Film.of(show).catch(() => {}); };
    eye = new IntersectionObserver(([e]) => { near = e.isIntersecting; quietly(); }, { root: $("main"), threshold: .2 }); eye.observe(b);
    const mine = top; lead = hello ? await walked(hello.games) : one ? one() : newest(); if (mine !== top) return;
    if (lead) { if (hello) greet(); else if (one) tell({ x: lead }); quietly(); start(); } else hello?.none();
  }
  // The newest of them with your team on video.
  async function walked(games) { for (const s of games) if (team(null, await BestMoments.view(s)).length) return { s }; return null; }
  // A game changed: it's in the next time around, or at once when nothing plays.
  function changed() { if (!lead || !el()) return; stale = true; lead = (!one && newest()) || lead; if (!alive && free()) start(); }
  // The list changed. hi: still no highlight; with the first one they play at once.
  function again(hi = null) { const first = hello && !hi; hello = hi; if (hello) greet(); if (first) alive = false; changed(); }
  // Out of view, under something large or with the window away it stands still.
  const quietly = () => top?.hush(!near || held || !Seen.now());
  // large: the film in the large player. stage: how far into a match you are, 1 it loads, 2 the round is on. begun: how often one began.
  let large = null, stage = 0, begun = 0;
  function look() {
    // A match begins, or its next round: what you watch would go on behind it, with its sound. Only that
    // moment stops it: whoever is out, or waits, may press play again.
    const before = stage; stage = !Home.busy() ? 0 : state.status.phase === "in_match" ? 2 : 1;
    if (stage > before) { begun++; footage?.stop(); large?.rest(); } if (!Seen.now()) large?.rest();
    if (!may()) off();
    quietly(); if (lead && el() && key() !== was) start();
  }

  // ---- in a card ----
  let on = null, timer = 0; // the one that plays. was: what it takes the picture over from, until it's there itself
  const leaves = ({ p, box }) => { box.classList.remove("in"); p.stop(150, true); setTimeout(() => box.remove(), 190); };
  function off() {
    clearTimeout(timer); if (!on) return; const { t, box, was } = on; box.parentElement?.classList.remove("pv"); t.classList.remove("up", "plays"); leaves(on); if (was) leaves(was); on = null;
  }
  // t: what is marked while it plays. under: what the video comes after, or what says so by then. make: its scenes.
  async function play(b, t, under, make) {
    if (on?.b === b) return; if (held || !may() || calm() || !b.isConnected) return off();
    const box = document.createElement("i"), at = typeof under === "function" ? under() : under; box.className = "cd-v"; box.innerHTML = `<i class="bn-f"></i>`;
    // In the same picture as the one before: that one plays on over it until this one is there, so nothing else shows in between.
    let was = null; if (on && at.parentElement && on.box.parentElement === at.parentElement) { was = on; if (on.was) { leaves(on); was = on.was; } on.t.classList.remove("up", "plays"); clearTimeout(timer); } else off();
    at.after(box); box.parentElement?.classList.add("pv"); const mine = (on = { b, t, box, was, p: player(box, { soft: 0 }) }), alone = () => { if (mine.was) leaves(mine.was); mine.was = null; }; t.classList.add("up");
    const list = await make(); if (on !== mine) return; if (!list.length) { t.classList.remove("up"); return alone(); }
    if (await mine.p.play(list, { more: async () => list, at() { t.classList.add("plays"); if (mine.was) { box.style.transition = "none"; setTimeout(() => (box.style.transition = ""), 100); } box.classList.add("in"); alone(); } }) && on === mine) off();
  }
  // The mouse resting on a clip, or the keyboard on it, plays it. x: the clip, or what
  // tells which one it is by then. t: what the mouse rests on, if that isn't all of its tile.
  function card(b, x, t = b.parentElement) {
    rests(b, t, $(".shot", b), async () => { const y = typeof x === "function" ? x() : x; return seconds(y.m, await BestMoments.view(y.s)); });
  }
  // Under its game the picture of a highlight is small, with its buttons on it: it plays in the game's
  // own picture above it. In its small one only while that is out of the window.
  function below(b, x) {
    const big = $(".gl-pic", b.closest(".gw")), seen = () => { const r = big.getBoundingClientRect(), m = $("main").getBoundingClientRect(); return Math.min(r.bottom, m.bottom) - Math.max(r.top, m.top) > r.height * .6; };
    rests(b, b.parentElement, () => (seen() ? big : $(".shot", b)), async () => { const y = x(); return seconds(y.m, await BestMoments.view(y.s)); });
  }
  // One that is a video of its own (montage.js). make: its scenes.
  const film = (b, make) => rests(b, b.parentElement, $(".shot", b), async () => make());
  // The same with its video somewhere else: after `under`. The one that plays large already doesn't.
  const over = (b, under, make) => rests(b, b, under, make);
  // Not while the page scrolls: every game that went by under the mouse opened its videos, eight at
  // once, and the page stuttered. The one the mouse is on when it stands plays.
  let rolled = -1e4; globalThis.addEventListener?.("scroll", () => (rolled = performance.now()), { capture: true, passive: true });
  function rests(b, t, under, make) {
    const now = () => { const wait = rolled + 200 - performance.now(); if (wait > 0) timer = setTimeout(now, wait); else play(b, t, under, make); };
    const go = () => { if (b.matches("[aria-current]")) return; clearTimeout(timer); timer = setTimeout(now, REST); };
    // Beside it can be the next one of the same game: what plays waits a moment for that.
    const leave = () => { clearTimeout(timer); if (!on) return; if (b.closest?.(".gw, .strip")) timer = setTimeout(off, REST * 2); else off(); };
    t.addEventListener("mouseenter", go); t.addEventListener("mouseleave", leave); b.addEventListener("focus", () => b.matches(":focus-visible") && go()); b.addEventListener("blur", () => !t.matches(":hover") && leave());
  }
  // A game plays all of its own: the cuts the montage takes from it, in the order you
  // played them. Of a steal that is its last second. Without any: its best highlight, else
  // some action of it.
  async function whole(s) {
    const view = await BestMoments.view(s), l = BestMoments.every(view).filter((m) => m.watch && !(m.vote < 0)), out = [];
    for (const m of l) for (const a of m.action || []) {
      if (out.some((c) => c.a.first_ms <= a.at_ms && a.first_ms <= c.a.at_ms)) continue; // two highlights can share one
      const c = cut({ m, s }, a, view, pace(.5)); if (c) out.push(c);
    }
    return out.length ? out.sort((p, q) => p.a.first_ms - q.a.first_ms) : l[0] ? seconds(l[0], view) : action(view);
  }
  // A game without a highlight played nothing under the mouse (the owner, 30 December: "pick a
  // moment from the game and play it. Ideally something with some action"). The eight seconds or
  // so with the most of what you did, better without your own death in them; with nothing of
  // yours the middle of a round. Not what you gave a thumbs down. How much each is worth:
  const WORTH = { elim: 3, revive: 2, assist: 1, cashout_stolen: 3, cashout_defended: 2 };
  function action(view) {
    const off = BestMoments.every(view).filter((m) => m.vote < 0), all = [];
    for (const r of view.session.matches || []) {
      if (!(r.ended_ms > r.started_ms)) continue;
      // What only the scoreboard says has no time of its own.
      const own = (r.events || []).filter((e) => !gone(e) && e.status !== "inferred" && e.source !== "scoreboard"), dies = own.filter((e) => e.kind === "death").map((e) => e.t_ms);
      const did = [...own.filter((e) => WORTH[e.kind]).map((e) => [e.t_ms, WORTH[e.kind] / (e.status === "confirmed" ? 1 : 2)]), ...(r.objectives || []).filter((o) => o.who === "you" || o.who === "teammate").map((o) => [o.t_ms, o.who === "you" ? WORTH[o.kind] || 1 : .5])];
      for (const [t] of [...did, [(r.started_ms + r.ended_ms) / 2]]) {
        const start = Math.max(r.started_ms, t - 2500), to = Math.min(r.ended_ms, start + 9500), from = Math.max(r.started_ms, Math.min(start, to - 8000));
        const worth = did.reduce((n, [u, w]) => n + (u >= from + 500 && u <= to - 1000 ? w : 0), 0) - (dies.some((u) => u > from && u < to) ? 1 : 0);
        if (!off.some((m) => m.start_ms < to && m.end_ms > from)) all.push([worth, from, to]);
      }
    }
    for (const [, from, to] of all.sort((a, b) => b[0] - a[0])) { const l = scenes(view.chunks, [from, to], "clip", "flash"); if (l.length) return l; }
    return [];
  }
  const game = (r, s, pic = $(".gl-pic", r)) => rests(r, r, pic, () => whole(s));

  // A film in the large player. asked: `matches()` as you asked for it. One that began while it was put together keeps it still.
  function reel(pic, made, to, asked = begun) { const f = Film.play(pic, made, to); large = { ...f, destroy() { large = null; f.destroy(); } }; if (asked !== begun || !Seen.now()) large.rest(); return large; }
  const matches = () => begun;

  const hold = (yes) => { held = yes; off(); quietly(); };
  function stop() { off(); turn++; eye?.disconnect(); eye = null; top?.stop(); top = null; lead = show = hello = one = null; alive = false; }
  document.addEventListener("seen", look);
  return { html, dress, wire, card, below, over, game, film, named, dated, whole, action, changed, again, look, hold, stop, now: () => show?.x, best, seconds, team, scenes, montage, ended, recent, dressed, left, closed, doors, player, reel, matches };
})();
if (typeof module !== "undefined") module.exports = { Banner };
