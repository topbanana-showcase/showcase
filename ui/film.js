"use strict";
// The montage of the Highlights page as a film with sound, for the large player:
// your team, your highlights, and if you won on those nights the red doors close over
// the last one and open on your celebration, as in a clip (app/src/clipshow.rs).
// Without a win it ends on QUALIFIED, after a round you passed, and he says nothing.
// One highlight with your team before it and your celebration after it plays here too (`around`).
// Only the game is heard, never comms or your mic, but in one highlight if you want. Every elim is about as loud
// as the next, and the sound of one goes over into the next one's.
const Film = (() => {
  const VOICES = 120; // ms: how fast your team's voices go where a play runs on into the celebration (`VOICE_MS`)
  const OVER = .35; // seconds two sounds are heard at once, on each side of a cut
  // How loud each is made (dB, on the whole), and at most by how much: an elim that
  // is quiet in the game isn't blown up. The game's own shows are always quiet.
  const LOUD = { team: -23, clip: -23, won: -20, passed: -20 }, UP = { team: 20, clip: 12, won: 20, passed: 20 }, DOWN = -10;
  // The mixer's compressor turns everything up; `PRESSED` takes it back to how loud a clip is.
  const PRESS = { threshold: -18, ratio: 3, knee: 6, attack: .005, release: .12 }, PRESSED = .72;
  const MOSTLY = { team: 14, clip: 8, won: 13, passed: 17 }, times = (db) => 10 ** (db / 20);

  // In the app it is heard as loud as the game itself, so the volume is the same when you go from
  // a game to a montage: what its plays were turned up by comes off again, and the `MADE` dB that
  // the mixer adds (measured on ten elims: 8.8 to 13.2 dB louder than in the game). A file keeps all of it.
  const MADE = 3, listen = (sounds) => { const l = sounds.filter((s) => s.look === "clip" && !s.early).map((s) => s.gain).sort((a, b) => a - b); return 1 / ((l[l.length >> 1] || times(MOSTLY.clip)) * times(MADE)); };

  // ---- what is in it ----
  // OPEN: ms from where the doors are shut until the game's logo, growing, has opened them as
  // far as the left edge: 0.97 to 1.03 s in seven wins.
  const OPEN = 1000;
  // The celebration of the last game you won on those nights: its scenes, and what
  // is heard before it. Null: none, or its video or the game's own sound isn't there.
  const played = (nights) => BestMoments.nights(BestMoments.mine(state.sessions || [])).filter((n) => nights.some((o) => o.key === n.key)).flatMap((n) => n.games);
  async function victory(nights, rules) {
    for (const s of played(nights).filter((s) => s.result === "victory")) {
      const { chunks, session } = await BestMoments.view(s), at = BestMoments.won(session.stage); if (!at) continue;
      const show = Banner.scenes(chunks, at, "won", "doors", at[0] + OPEN), lead = BestMoments.pieces(chunks, at[0] - rules.lead_ms, at[0]);
      if (show.length && lead && [...show, ...lead].every((p) => p.game)) return { show, lead };
    }
    return null;
  }
  // No win: QUALIFIED after the last round you passed on those nights. Its first `SLAM`,
  // then the game's own red doors closing over the same picture from `BEFORE` they come,
  // to the lit logo; that picture stays for `STAY`. One the scoreboard was over only
  // when there's no other. Null: none, as with a win.
  // Of its sound only `HIT` is heard: the announcer starts 0.6 s after it at the
  // earliest, and he names the best team, which often isn't yours.
  const SLAM = 1200, BEFORE = 100, STAY = 750, HIT = 500;
  async function qualified(nights) {
    let second = null;
    for (const s of played(nights)) {
      const { chunks, session } = await BestMoments.view(s);
      for (const q of [...(session.stage?.qualified || [])].reverse()) {
        const part = (from, to) => Banner.scenes(chunks, [from, to], "passed", "cut"), word = part(q.from_ms, q.from_ms + SLAM), doors = part(q.red_ms - BEFORE, q.to_ms + STAY), heard = BestMoments.pieces(chunks, q.from_ms, q.from_ms + HIT), z = doors.pop(); if (!word.length || !z || !heard?.every((p) => p.game)) continue;
        const stay = (q.to_ms - z.start_ms) / 1000; if (stay <= z.from) continue; // the file ends while it stays
        const it = { show: [...word, ...doors, { ...z, stay }], heard }; if (!q.board) return it; second ||= it;
      }
    }
    return second;
  }
  // How a montage of those nights ends: { rules, won, passed }, one of the two or none.
  // soon: none yet, but after an update a game of theirs is still to be looked at for it.
  async function ending(nights) {
    const rules = await invoke("show_rules"), won = await victory(nights, rules), passed = won ? null : await qualified(nights); let soon = false;
    if (!won && !passed) for (const s of played(nights)) { const { session: { stage, footage_deleted } } = await BestMoments.view(s); soon ||= !footage_deleted && stage?.version < rules.stage; }
    return { rules, won, passed, soon };
  }
  // The sounds of a film, and how one is added to them: the pieces of one stretch of a
  // game, each where it is in the film; one that runs on in the same file is the same
  // piece. curve: how loud, [when, 0 to 1]. of: what it is measured by. heard: its file.
  function track() {
    const sounds = [];
    return { sounds, add(pieces, look, curve, of, heard = (p) => p.game) {
      const own = []; for (const p of pieces.filter(heard)) { const src = heard(p), o = own.at(-1); if (o?.src === src && Math.abs(o.from + o.len - p.from) < .001) o.len += p.to - p.from; else own.push({ src, from: p.from, at: p.at, len: p.to - p.from }); }
      // The next file of the same sound starts a moment early: starting takes a little, and that would be a hole.
      own.forEach((o, i) => sounds.push({ ...o, look, curve, of, early: i ? .04 : 0, gain: times(MOSTLY[look]) }));
    } };
  }
  // How loud each really is, one after the other. That takes no time, but on a
  // busy PC it doesn't wait: until it's known, one is as loud as they mostly are.
  async function levels(sounds) {
    const known = async () => {
      for (const s of sounds) { const p = s.of, [db] = await invoke("how_loud", { parts: [[p.game || p.path, Math.round(p.from * 1000), Math.round(p.to * 1000)]] }).catch(() => []); if (db != null) s.gain = times(Math.max(DOWN, Math.min(UP[s.look], LOUD[s.look] - db))); }
    };
    const told = known(); await Promise.race([told, new Promise((r) => setTimeout(r, 700))]);
    return { told };
  }
  const longest = (p) => p.reduce((a, b) => (b.to - b.from > a.to - a.from ? b : a));
  // { list: the scenes, sounds, all: how long, doors: when they are shut (null:
  // no win), black: it ends in black, rules, told: when every level is known }. In seconds from the start.
  async function make({ intro, cuts, nights, end: how }) {
    const its = how || await ending(nights), { rules, won, passed } = its, [l, show] = await Banner.closed(cuts, its);
    const list = [...intro, ...l, ...show], start = []; let all = 0; for (const s of list) { start.push(all); all += s.to - s.from; }
    const doors = won ? start[intro.length + l.length] : null, { sounds, add } = track();
    // Under QUALIFIED the sound of the last one runs on, as far as its file goes.
    const on = passed ? Math.min(all - start[intro.length + l.length], await Banner.left(l.at(-1))) : 0;
    const longer = (p, before, after) => { const b = Math.min(before, p.from, p.at); return { ...p, from: p.from - b, at: p.at - b, to: p.to + after }; };
    const at = list.map((s, i) => ({ ...s, at: start[i] })), tail = rules.tail_ms / 1000, come = rules.come_ms / 1000, end = rules.end_ms / 1000;
    if (intro.length) {
      const p = at.slice(0, intro.length), stop = start[intro.length]; p.push(longer(p.pop(), 0, tail));
      add(p, "team", [[0, 0], [.15, 1], [stop - .1, 1], [stop + tail - .1, 0]], at[0]);
    }
    l.forEach((c, i) => {
      const p = at[intro.length + i], z = p.at + c.to - c.from, final = i === l.length - 1, a = Math.max(0, p.at - OVER);
      const curve = [[a, 0], [Math.min(p.at, a + OVER), 1]];
      // Under him the last one goes down, but not before its elim was heard.
      if (final && won) { const from = Math.max(p.at + c.elim - c.from, doors - rules.lead_ms / 1000); curve.push([from, 1], [from + 2 * come, rules.under], [z - end, rules.under], [z, 0]); }
      else if (final && passed) curve.push([z, 1], [z + .15, rules.under], [Math.max(z + .15, z + on - end), rules.under], [z + on, 0]);
      else if (final) curve.push([z - end, 1], [z, 0]); else curve.push([z, 1], [z + OVER, 0]);
      add([longer(p, OVER, final ? on : OVER)], "clip", curve, { ...p, to: Math.min(p.to, p.from + 2) });
    });
    if (won) {
      let t = doors - rules.lead_ms / 1000; const from = t, before = won.lead.map((p) => { const o = { ...p, at: t }; t += p.to - p.from; return o; });
      const p = [...before, ...at.slice(-won.show.length)];
      add(p, "won", [[from, 0], [from + come, 1], [all - end, 1], [all, 0]], longest(p));
    }
    if (passed) {
      const z = start[intro.length + l.length]; let t = z; const p = passed.heard.map((p) => { const o = { ...p, at: t }; t += p.to - p.from; return o; });
      add(p, "passed", [[z, 0], [z + .02, 1], [z + HIT / 1000 - .15, 1], [z + HIT / 1000 - .02, 0]], longest(p));
    }
    const { told } = await levels(sounds);
    return { list, sounds, all, doors, black: !!(won || passed), rules, told };
  }
  // One highlight with what goes around it, as a saved clip has it (Show in
  // app/src/clipshow.rs). before, after: from `BestMoments.show`; one of them can be
  // null. voices: your friends and your mic are heard in the play, never around it.
  // Null: its video isn't there.
  async function around({ chunks, session }, { from, to, before, after, voices }) {
    const rules = await invoke("show_rules"), s = (ms) => ms / 1000, on = !!after && after[0] <= to, stop = on ? after[0] : to; // on: the play goes on into the celebration by itself
    const intro = before ? Banner.scenes(chunks, before, "team", "flash", BestMoments.intro(session.stage, from)?.tunnel_ms) : [], play = Banner.scenes(chunks, [from, stop], "clip", intro.length ? "flash" : "cut"), show = after ? Banner.scenes(chunks, after, "won", on ? "cut" : "doors") : [];
    if (!play.length) return null;
    let all = 0; const list = [...intro, ...play, ...show].map((p) => { const o = { ...p, at: all }; all += p.to - p.from; return o; }), starts = list[intro.length].at, z = show.length ? list[intro.length + play.length].at : all, { sounds, add } = track();
    const team = list.slice(0, intro.length), own = list.slice(intro.length, intro.length + play.length); let tail = 0;
    if (team.length) {
      // On under the play until the announcer is done, but nothing the play has itself.
      const p = [...team], l = p.pop(); tail = Math.min(s(rules.tail_ms), from >= before[1] ? s(from - before[1]) : Infinity, z - starts);
      add([...p, { ...l, to: l.to + tail }], "team", tail > .25 ? [[0, 0], [.01, 1], [starts + tail - .2, 1], [starts + tail, 0]] : [[0, 0], [.01, 1], [starts + tail, 1]], longest(team));
    }
    const curve = team.length ? [[starts, 0], [starts + .3, 1]] : [[0, 1]];
    if (show.length) {
      // He is heard before the doors shut, over the play; one that goes on only loses its voices.
      const since = on ? after[0] - VOICES : Math.max(after[0] - Math.min(rules.lead_ms, (z - starts - tail) * 1000), stop), lead = BestMoments.pieces(chunks, since, after[0]) || [];
      let t = z - lead.reduce((n, p) => n + p.to - p.from, 0); const he = t, come = s(on ? VOICES : rules.come_ms), p = [...lead.map((p) => { const o = { ...p, at: t }; t += p.to - p.from; return o; }), ...list.slice(-show.length)];
      add(p, "won", [[he, 0], [he + come, 1], [all - s(rules.end_ms), 1], [all, 0]], longest(show));
      const quiet = z - s(on ? VOICES : rules.doors_ms), down = Math.max(he, curve.at(-1)[0]);
      if (!on && down + 2 * come < quiet && lead.some((p) => p.game)) curve.push([down, 1], [down + 2 * come, rules.under], [quiet, rules.under], [z, 0]); else curve.push([Math.max(quiet, curve.at(-1)[0]), 1], [z, 0]);
    }
    add(own, "clip", curve, longest(play), (p) => (voices ? p.path : p.game || (p.whole ? null : p.path)));
    const { told } = await levels(sounds);
    return { list, sounds, all, doors: show.length && !on ? z : null, black: !!show.length, rules, told, play: starts };
  }
  // The same for the app, to save it as a file (app/src/film.rs): it puts together
  // what is said here and decides nothing itself. Every level is known by then.
  async function plan({ list, sounds, told }) {
    await told; const heard = [], stretch = (path, from, to) => ({ path, from, to });
    for (const { src, from, len, early, at, gain, curve } of sounds) { const p = stretch(src, from, from + len); if (early) heard.at(-1).parts.push(p); else heard.push({ parts: [p], at, gain, curve }); }
    // What Discord shows of it: the picture of the last highlight, its best one. Without an
    // intro it begins with a play anyway.
    const c = list[0]?.x ? null : list.findLast((s) => s.x), v = c && (await BestMoments.view(c.x.s)), t = v && (BestMoments.face(c.x.m, v.pictures) - c.start_ms) / 1000;
    const cover = t >= 0 && t < (v.chunks.find((k) => k.path === c.path)?.end_ms - c.start_ms) / 1000 ? stretch(c.path, t, t + .5) : c ? stretch(c.path, c.from, c.to) : null;
    return { cover, scenes: list.map((s) => ({ ...stretch(s.path, s.from, s.to), into: s.into, ...(s.stay ? { stay: s.stay } : {}) })), sounds: heard, press: { ...PRESS, after: PRESSED } };
  }
  // Asked for as soon as the mouse is on Watch: it's ready when you click.
  const of = (show) => (show.film ||= make(show).catch((e) => { show.film = null; throw e; }));

  // ---- the sound ----
  // All of it on the film's own time: tick(t) tells it. When nobody tells it for
  // a while the picture waits, and it waits too.
  // plain: a video that is made already, with its sound as loud as it is to be.
  function mixer(sounds, plain, told) {
    const ctx = (Boost.ctx ||= new AudioContext()), knob = (v) => { const g = ctx.createGain(); g.gain.value = v; return g; };
    const main = knob(0), press = ctx.createDynamicsCompressor(), after = knob(PRESSED), limit = ctx.createWaveShaper(), open = new Map(); let timer = 0, speed = 1;
    Object.entries(PRESS).forEach(([k, v]) => { press[k].value = v; });
    limit.curve = Float32Array.from({ length: 4097 }, (_, i) => softLimit(i / 2048 - 1));
    press.connect(after).connect(limit).connect(main).connect(ctx.destination);
    function get(s) {
      if (open.has(s)) return open.get(s);
      // Web Audio only gets the sound of a file that was asked for this way.
      const a = new Audio(), g = knob(0); a.crossOrigin = "anonymous"; a.preload = "auto"; a.src = fileSrc(s.src);
      const n = ctx.createMediaElementSource(a); n.connect(g).connect(plain ? main : press); const o = { a, g, n }; open.set(s, o); return o;
    }
    function drop(s, { a, g, n }) { a.pause(); a.removeAttribute("src"); a.load(); n.disconnect(); g.disconnect(); open.delete(s); }
    const curve = (c, t) => { const i = c.findIndex((p) => p[0] > t); if (i < 0) return c.at(-1)[1]; if (!i) return c[0][1]; const [a, x] = c[i - 1], [b, y] = c[i]; return x + ((y - x) * (t - a)) / (b - a); };
    const rest = () => { clearTimeout(timer); for (const o of open.values()) o.a.pause(); ctx.suspend(); };
    function tick(t, runs = true) {
      clearTimeout(timer); if (runs && ctx.state !== "running") ctx.resume();
      for (const s of sounds) {
        if (t < s.at - 2.5 || t >= s.at + s.len) { const o = open.get(s); if (o) drop(s, o); continue; }
        const { a, g } = get(s), on = runs && t >= s.at - s.early, to = s.from + Math.max(0, t - s.at), off = Math.abs(a.currentTime - to);
        if (!on) { a.pause(); if (off > .02 && !a.seeking) a.currentTime = to; continue; }
        // Brought back in time only when it's far off: that is heard.
        const o = open.get(s), now = performance.now(); if (a.paused) o.since = now;
        if (!a.seeking && off > (a.paused ? .02 : now - o.since < 400 ? .07 : .2)) { if (!a.paused && off < .2) o.since = 0; a.currentTime = to; }
        if (a.playbackRate !== speed) a.playbackRate = speed;
        if (a.paused && !a.ended) a.play().catch(() => {});
        g.gain.setTargetAtTime(curve(s.curve, t + .02) * s.gain, ctx.currentTime, .012);
      }
      if (runs) timer = setTimeout(rest, 300); else rest();
    }
    const louder = () => { main.gain.value = Sound.muted ? 0 : Sound.vol * listen(plain ? [] : sounds); };
    told?.then(louder);
    return { tick, rest, main, ctx, louder, rate: (x) => { speed = x; }, destroy() { rest(); for (const [s, o] of [...open]) drop(s, o); main.disconnect(); } };
  }
  // ---- the player ----
  // Plays it in `pic` with a time line: it works like the footage of a clip in
  // the large player (Footage in app.js). shape(a): so wide it is to its height.
  // none(): its videos aren't there anymore.
  function play(pic, { list, sounds, all, doors, black: dark, rules, plain, told }, { time, shape, none }) {
    const len = list.map((s) => s.to - s.from), start = len.map((_, i) => len.slice(0, i).reduce((a, b) => a + b, 0)), v = { paused: false }, mix = mixer(sounds, plain, told);
    const red = doors == null ? null : Banner.doors(pic, pic, rules, fit), black = document.createElement("i"); black.className = "bn-k"; pic.append(black);
    let t = 0, busy = false, again = false, me = 0, back = 0, hand = null, asked = 0;
    const p = Banner.player(pic, { ahead: 2, on: (n, s) => { if (busy || back) return; t = start[n] + Math.max(0, Math.min(len[n], s)); show(); mix.tick(t, !v.paused); hand?.classList.remove("on"); } }); // going back, the hand says where it is: a video lands a little before
    const show = () => { time(t, all); cover(); };
    // The red doors, and the end goes to black.
    function cover() { if (dark) black.style.opacity = Math.max(0, Math.min(1, 1 - (all - t) / (rules.black_ms / 1000))); red?.at(doors - t); }
    // They are over the picture only: in full screen it can have black beside it.
    function fit(red) {
      const s = $(".bn-l video", pic), a = s?.videoWidth ? s.videoWidth / s.videoHeight : 16 / 9, w = Math.min(pic.clientWidth, pic.clientHeight * a), h = w / a;
      Object.assign(red.style, { width: w + "px", height: h + "px", left: (pic.clientWidth - w) / 2 + "px", top: (pic.clientHeight - h) / 2 + "px" }); return [w, h];
    }
    async function go() {
      if (busy) { again = true; return; }
      mix.rest(); const n = Math.max(0, start.findLastIndex((s) => s <= t)), s = Math.min(t - start[n], len[n] - .1); if (p.jump(n, s)) return;
      busy = true; again = false; const mine = ++me;
      const how = await p.play(list, { from: n, t: s, at: (_, w) => { if (shape && w.videoWidth) { shape(w.videoWidth / w.videoHeight); shape = null; } busy = false; if (again) go(); } }); if (!how || mine !== me) return;
      busy = false; if (how === "none" && !n) return none();
      // Over: at its start again, like a clip.
      pause(true, 0); go();
    }
    const seek = (to) => { t = Math.max(0, Math.min(all - .2, to)); show(); go(); }, pause = (yes, at = t) => { v.paused = yes; p.hush(yes); t = at; if (yes) mix.rest(); show(); };
    // Held with the mouse (hold.js). x: so many times as fast, below 0 that fast back, 0: as before.
    function rush(x) {
      const was = back; cancelAnimationFrame(back); back = 0; const fast = Math.max(1, x); p.rate(fast); mix.rate(fast); if (x >= 0) { if (was) seek(t); return; }
      pause(true); let at = performance.now(); const on = () => { const now = performance.now(); t = Math.max(0, t + (x * Math.min(100, now - at)) / 1000); at = now; show(); picture(now); back = requestAnimationFrame(on); }; on();
    }
    // Going back a video can't keep up: its pictures come from Scrub, as when you drag along the timeline.
    function picture(now) {
      const n = Math.max(0, start.findLastIndex((s) => s <= t)), s = list[n], at = (s, x) => [s, Math.min(s.from + x, s.stay || s.to) * 1000], x = t - start[n], prev = list[n - 1];
      const got = Scrub.of(...at(s, x), x >= 2 ? [at(s, x - 2)] : prev ? [at(s, 0), at(prev, Math.max(0, len[n - 1] + x - 2))] : []);
      if (!got) { if (now - asked > 150) { asked = now; go(); } return; }
      if (!hand) { hand = document.createElement("canvas"); hand.className = "rl-hand"; pic.prepend(hand); }
      if (hand.width !== got.pic.width || hand.height !== got.pic.height) { hand.width = got.pic.width; hand.height = got.pic.height; }
      hand.getContext("2d").drawImage(got.pic, 0, 0); hand.classList.add("on");
    }
    mix.louder(); go();
    return { v, all, mix, seek, rush, abs: () => t, toggle: () => pause(!v.paused), rest: () => v.paused || pause(true), applySound: mix.louder, destroy() { me++; cancelAnimationFrame(back); p.stop(); mix.destroy(); red?.remove(); black.remove(); hand?.remove(); } };
  }

  return { of, ending, make, around, plan, play, listen };
})();
if (typeof module !== "undefined") module.exports = { Film };
