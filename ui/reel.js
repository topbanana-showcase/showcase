"use strict";
// The replay's timeline: as wide as the page, the rounds with everything you
// did over them and what was done to you under them. Dragging takes the picture
// along, Ctrl and the wheel zoom where you point, the bar under it moves what
// you see, and a highlight is a gold piece with its name.
const Reel = (() => {
  const MIN = 6e3; // the closest look, ms from edge to edge
  // From top to bottom, yours first, in the order of the numbers under the video. The menu (`SHOW`) has the same.
  const ROWS = [["elim", "Elims", "up"], ["death", "Deaths", "down"], ["assist", "Assists", "assist"], ["revive", "Revives", "revive"], ["mateelim", "Team elims", "mateelim"], ["matedeath", "Team deaths", "matedeath"], ["materevive", "Team revives", "materevive"], ["cash", "Cashouts", "cash"]];
  const STATS = ["elim", "death", "assist", "revive"]; // what Previous and Next can be told to go through alone (`soloFilter`)
  const clamp = (v, a, b) => Math.max(a, Math.min(b, v)), calm = () => Motion.off();
  const plain = (h) => h.replace(/<small>.*?<\/small>/g, "").replace(/<[^>]*>/g, "").replace(/\s+/g, " ").trim();
  // The bar has your elims over it and your deaths under it. A clip being made
  // shows the pictures in it.
  const cutting = () => Clipper.on();
  let el = null, box, cv, g, font, api = null, W = 0, sharp = 1, Y, id = null, s, sel = [0, 1], origin = 0, view = [0, 1], goal = [0, 1];
  let marks = [], pics = null, film = null, dirty = true, moved = true, head = 0, drag = null, want = null, resume = false, rev = 0, hover = null, lit = null, rest = 0, t0 = 0, loop = 0, hand = null, seen = 0, led = 0, way = 0, pulled = false, run = null, picked = null, faint = null, before = null, cutShown = false, called = []; // called: where the names of a film's pieces stand
  const X = (t) => ((t - view[0]) / (view[1] - view[0])) * W, T = (x) => view[0] + (x / W) * (view[1] - view[0]);
  const ends = (m) => m.ended_ms ?? sel[1];
  const rounds = () => (s.matches.length ? s.matches : [{ started_ms: origin }]); // nothing read yet: the whole recording

  // ---------------------------------------------------------------- on the page
  // tools: what else belongs to the timeline, at the end of its last line.
  // show: the button for what it shows, over the names of its rows. tools: what stands at the end of its last line.
  const html = (tools = "", show = "") => `<div class="reel" id="reel">${show}<div class="rl-side">${ROWS.map(([k, l, c]) => `<span class="${c}" data-k="${k}"${STATS.includes(k) ? ` title="Right-click to jump from one to the next"` : ""}>${l}</span>`).join("")}</div>
      <div class="rl-view" id="tl"><canvas></canvas><div class="rl-now" hidden><b></b></div><div class="rl-marks"></div><div class="rl-dim a" hidden></div><div class="rl-dim b" hidden></div><div class="rl-sel" hidden><div class="rl-grip" title="Drag to move the clip"></div><span class="rl-h in" data-h="in" tabindex="0" role="slider" aria-label="Start of the clip" title="Drag to set the start (or press I)"></span><span class="rl-h out" data-h="out" tabindex="0" role="slider" aria-label="End of the clip" title="Drag to set the end (or press O)"></span>${Clipper.caps()}</div><button class="rl-back" hidden></button><div class="rl-ghost" hidden></div><div class="rl-head"><i></i></div><div class="rl-tip" hidden><canvas width="352" height="198" hidden></canvas><span></span></div><div class="rl-say" hidden>Hold Ctrl and scroll to zoom</div></div>
      <div class="rl-zoom" role="group" aria-label="Zoom"><button data-z="1" title="Zoom out on the timeline (-)" aria-label="Zoom out on the timeline">${ICON.zoomOut}</button><button data-z="-1" title="Zoom in on the timeline (+), or hold Ctrl and scroll" aria-label="Zoom in on the timeline">${ICON.zoomIn}</button><button class="rl-all" title="Show the whole timeline (0)" aria-label="Show the whole timeline">${ICON.all}</button></div><div class="rl-foot"><div class="rl-over" title="Drag to move along the timeline"><i></i><u hidden></u><b></b></div>${tools ? `<div class="rl-tools">${tools}</div>` : ""}</div></div>`;
  // `api`: { range: [a, b, origin], items(), drop(bookmark) } from the replay.
  // now: the highlight that plays: its stretch is lit, with its name. done(t, play): the timeline is let go of.
  // only: the kinds it shows, whatever the replay's menu says.
  function mount(v, a) {
    const same = id === v.session.id, was = same ? view.slice() : null, all = same && goal[1] - goal[0] >= sel[1] - sel[0] - 1;
    if (!same || before && (before[0] < a.range[0] || before[1] > a.range[1])) before = null;
    api = a; s = v.session; id = s.id; sel = a.range.slice(0, 2); origin = a.range[2];
    el = $("#reel"); box = $(".rl-view", el); cv = $("canvas", box); g = cv.getContext("2d"); font = getComputedStyle(el).fontFamily;
    $(".rl-all", el).onclick = () => to(sel);
    $$(".rl-zoom [data-z]", el).forEach((b) => (b.onclick = () => zoom(b.dataset.z > 0 ? 1 / .55 : .55, here())));
    drag = hover = lit = null; want = null; pulled = false; rev = 0; resume = false; faint = null;
    pictures(v); size();
    // An edit leaves you where you were zoomed in; another round shows all of it.
    goal = was && !all && was[0] >= sel[0] && was[1] <= sel[1] ? was : sel.slice(); view = was && !calm() ? was : goal.slice();
    // Another highlight: zoomed in, the timeline goes to where it is.
    if (a.now && a.now.start_ms !== shown) bring(a.now.start_ms, a.now.end_ms); shown = a.now?.start_ms ?? null;
    head = footage?.abs() ?? sel[0];
    const e = $(".rl-now", box); e.hidden = !a.now; if (a.now) $("b", e).textContent = a.now.title;
    build(v); wire(); document.fonts?.ready.then(measure);
    new ResizeObserver(() => { if (box.clientWidth !== W) requestAnimationFrame(size); }).observe(box); // in the next picture: its height changes the video's
    // Drawing can ask for the next one itself (a time run through by hand): never two at once.
    cancelAnimationFrame(loop); const mine = el; run = (n) => {
      loop = 0; if (mine.isConnected) { frame(n); if (!Seen.rest() || !still()) { wake(); return; } }
      if (want == null) Scrub.rest();
    }; loop = requestAnimationFrame(run);
  }
  // Behind the game (`Seen.rest`) it draws only what is new, and then rests: the first
  // picture of it, and each new time of a video that plays on.
  const still = () => !dirty && view[0] === goal[0] && view[1] === goal[1];
  // Something is new, or it's seen again.
  const wake = () => { if (run && !loop) loop = requestAnimationFrame(run); }, fresh = () => { dirty = true; wake(); };
  // Small pictures of the whole game, if the app has made them: a sheet for the
  // strip and the tips, and a film with one every two seconds to drag through.
  function pictures(v) {
    const p = v.pictures; if (film && !(film.isConnected && film._of === p?.film)) { film.remove(); film = null; }
    if (!p) { pics = null; return; }
    if (pics?.src !== p.sheet) { const im = new Image(), mine = (pics = { ...p, src: p.sheet, im }); im.onload = () => { if (pics === mine) fresh(); }; im.src = fileSrc(p.sheet); }
    if (film) return; // the same game drawn again
    film = document.createElement("video"); film._of = p.film; film.className = "rl-film"; film.muted = true; film.preload = "auto"; film.playsInline = true; film.tabIndex = -1; film.src = fileSrc(p.film); $("#player").append(film);
  }
  // The last picture at or before a time.
  function near(times, t) { let a = 0, b = times.length - 1; while (a < b) { const m = (a + b + 1) >> 1; if (times[m] <= t) a = m; else b = m - 1; } return a; }
  function size() { if (!box.isConnected) return; resize(); measure(); wake(); }
  function resize() {
    W = box.clientWidth; const small = innerHeight < 740 || innerWidth < 1280, d = (sharp = devicePixelRatio);
    const pic = (cutShown = cutting()), has = (k) => marks.some((m) => m.row === k), cashOn = has("cash"), two = marks.some((m) => m.lane === 1);
    const up = small ? 21 : 24, ico = 18 - (small ? 2 : 0), th = pic ? (small || innerHeight < 1000 ? 34 : 46) : 6, tr = up + ico + (pic ? 17 : 6), dn = tr + th + (pic ? 3 : 6), rows = {}; let y = dn + ico + 5, team = small;
    for (const k of LANES) if (has(k)) { if (!team && k.startsWith("mate")) { y += 6; team = true; } rows[k] = y; y += ico + 5; } // the team's a little apart, where there is room
    const cash = y + 4;
    Y = { ico, up, tr, th, dn, ...rows, cash, bar: 19, step: 21, h: cashOn ? cash + (two ? 40 : 19) + 4 : y + 2 };
    el.classList.toggle("pics", pic);
    for (const [k, v] of Object.entries(Y)) (el.closest("#h-line") || el).style.setProperty("--" + k, v + "px"); $(".replay").style.setProperty("--reel", Y.h + "px"); $(".replay").style.setProperty("--more", (pic ? th + 2 : 0) + "px"); // with a clip it's higher: the row of highlights gives that room, so nothing else moves
    el.classList.toggle("small", small);
    cv.width = W * d; cv.height = Y.h * d; g.setTransform(d, 0, 0, d, 0, 0); dirty = moved = true;
  }
  // How wide each highlight's name is, in its own letters, and the name of the one that's lit (`lights`):
  // asked for in every picture, it laid the page out again each time.
  let nowWide = 0;
  const measure = () => { if (api.now) nowWide = $(".rl-now b", box).offsetWidth; for (const m of marks) if (m.hl) { g.font = getComputedStyle(m.e.firstElementChild).font; const wide = (s) => g.measureText(s.toUpperCase()).width + 3, l = split(m.hl.title); m.need = wide(m.hl.title); m.two = l.length > 1 ? Math.max(...l.map(wide)) : 0; } dirty = moved = true; };
  // A name on two lines, as even as its words allow.
  function split(name) { const w = name.split(" "); let best = [name], n = name.length; for (let i = 1; i < w.length; i++) { const l = [w.slice(0, i).join(" "), w.slice(i).join(" ")], k = Math.max(l[0].length, l[1].length); if (k < n) { n = k; best = l; } } return best; }

  // ---------------------------------------------------------------- what's on it
  function build(v) {
    const host = $(".rl-marks", box); $$(".rl-side span", el).forEach((b) => (b.hidden = !kindsIn(b.dataset.k).some(wanted)));
    marks = []; host.innerHTML = ""; lit = null; if (hover) hide();
    const add = (m, inner, cls) => { const e = document.createElement("div"); e.className = "rl-k off " + cls; e.innerHTML = inner; host.append(e); m.e = e; m.on = false; /* shown once it has its place */ marks.push(m); };
    const say = (it) => `${clock(it.t_ms - origin)}  ${plain(itemLabel(it, origin))}`;
    if (wanted("gold")) (v.moments || []).forEach((h, i) => { if (h.end_ms > sel[0] && h.start_ms < sel[1]) add({ hl: h, i, t: h.start_ms, z: h.end_ms, go: h.start_ms, say: [h.title, h.detail].filter(Boolean).join(". ") }, `<b><span>${split(h.title).map(esc).join(" <br>")}</span></b>`, "gold"); });
    for (const it of api.items()) {
      if (it.type === "mine" && gone(it)) continue;
      if (it.type === "cash") continue;
      if (!shows(it)) continue;
      const w = Marks.what(it), k = kind(it, w), row = LANES.find((l) => kindsIn(l).includes(k)) || (w.up ? "up" : "dn");
      const mine = it.kind === "bookmark" && api.drop;
      add({ it, t: it.t_ms, go: it.t_ms - LEAD(), row, say: say(it) }, Marks.mark(w.k, Marks.color(w.team)) + (mine ? `<button class="rl-x" title="Remove this bookmark" aria-label="Remove this bookmark">&times;</button>` : ""), `${row} ${w.mate ? "mate" : "main"} ${it.status === "disputed" ? "doubt" : ""}`);
    }
    // Where a count is off: a dotted stretch with a "?", between the two looks at
    // the TAB board it lies between. Elims over the bar, deaths under it.
    for (const q of api.gaps?.() || []) if ((q.g.stat === "elims" || q.g.stat === "deaths") && !q.g.before_recording && q.g.to_ms > sel[0] && q.g.from_ms < sel[1]) add({ gap: q, t: q.g.from_ms, z: q.g.to_ms, go: q.g.from_ms, say: gapWords(q.g, origin).long }, "<b>?</b>", `gap ${q.g.stat === "deaths" ? "under" : "over"}`);
    // Who had a cashout, from when to when: in their colour, with what it paid.
    if (wanted("cash")) { for (const { r, h, lane } of holds(...sel)) { const name = r.lobby?.teams?.find((t) => t.slot === h.team)?.name || teamLabel(r, h.team), got = (r.objectives || []).some((o) => o.kind === "cashout_stolen" && o.team === h.team && Math.abs(o.t_ms - h.t) < 6000), steal = h.team === "blue" && !h.cash && Game.lost(v, h.z, null, Math.min(20e3, h.z - h.t));
      add({ t: h.t, z: h.z, lane, row: "cash", paid: h.cash, go: h.t - LEAD(), /* where it began: that's when it was stolen (the owner, 1 January) */ it: h.o ? { type: "cash", t_ms: h.o.t_ms, o: h.o, match: r } : null, say: held(h, name, got, steal, origin) }, `<b>${h.cash ? "$" + (h.cash >= 1000 ? Math.round(h.cash / 1000) + "K" : h.cash) : ""}</b>`, `cash ${h.cash ? "paid" : "lost"}`); marks.at(-1).e.style.setProperty("--tc", teamRgb(h.team)); marks.at(-1).e.style.setProperty("--lane", lane); } }
    for (const k of [...LANES, "cash"]) $(".rl-side ." + k, el).hidden = !marks.some((m) => m.row === k); if (cv) { const h = Y?.h; resize(); if (h !== Y.h) dirty = true; }
    marks.sort((a, b) => a.t - b.t); measure(); sift(faint);
  }
  // The cashouts between two times, each in the first of two lanes that is free by then.
  function holds(a, b) { const lanes = [0, 0], l = []; for (const r of s.matches) for (const h of Recap.holds(r, ends(r))) { if (h.z < a || h.t > b) continue; const lane = h.t >= lanes[0] - 1500 ? 0 : 1; lanes[lane] = h.z; l.push({ r, h, lane }); } return l; }
  // Is it on the timeline, going by the rows that are shown?
  // Each kind has its own switch, your teammates' too, and beyond your elims and
  // deaths its own row. The revives you gave and the ones you got share one.
  const LANES = ROWS.slice(2, -1).map(([k]) => k), kindsIn = (row) => (row === "revive" ? ["revive", "revived"] : [row]), OWN = LANES.flatMap(kindsIn);
  const kind = (it, w) => (w.k === "wipe" ? (w.up ? "mateelim" : "matedeath") : OWN.includes(w.k) ? w.k : w.mate ? "mate" + w.k : w.k === "death" ? "death" : "elim");
  const wanted = (k) => (api?.only ? api.only.includes(k) : legendOn(k));
  const shows = (it) => { if (it.type === "cash") return wanted("cash"); const w = Marks.what(it); return !!w && wanted(kind(it, w)); };
  // Only what `f` picks stays bright (a filter, a player pointed at); null: all.
  function sift(f) { faint = f; for (const m of marks) if (m.it) m.e.classList.toggle("faint", !!f && !f(m.it)); }
  // Where a closer look goes in: the clip being made, else the playhead if it's in sight.
  // The clip on it. Not every timeline is a game's: a montage has no report.
  const its = () => state.report?.clip || null;
  const here = () => { const c = cutting() ? its() : null, p = ((c ? (c.in + c.out) / 2 : head) - goal[0]) / (goal[1] - goal[0]); return p >= 0 && p <= 1 ? p : .5; };

  // A cashout a team had: when, what it paid, or how you stood while it was stolen from you.
  const held = (h, name, got, steal, origin) => `${clock(h.t - origin)}  ${name} ${got ? "stole it" : "had the cashout"}${h.cash ? `, ${money(h.cash)} paid at ${clock(h.z - origin)}` : steal ? `, stolen at ${clock(steal.t_ms - origin)}${Game.stood(steal)}` : ", no payout"}`;

  // As much of a name as there's room for, in the font of the ruler. All of it is in the tip.
  const short = (n, room, w = (t) => g.measureText(t).width) => { if (w(n) <= room) return n; let k = n.length, t = ""; while (--k && w((t = n.slice(0, k).trimEnd() + "\u2026")) > room); return k ? t : ""; };
  // Where each highlight's name goes: in its piece, or beside it in one of two
  // lines, the best first, or on both where there is no room for all of it in
  // one. None covers another's name or piece, or runs into another round (at
  // `walls`), if it can be helped. One that would is left out: its piece is
  // still there, and says it when pointed at. `l`: [{ x, w, need, two }], best
  // first; back: [{ x, line, in, two, left, out }].
  function names(l, wide, walls = []) {
    const GAP = 7, used = [[], []], out = [];
    const shared = (a, b, p, q) => Math.max(0, Math.min(b, q) - Math.max(a, p));
    const onNames = (a, b, line) => used[line].reduce((n, [p, q]) => n + shared(a, b, p, q), 0), onPieces = (a, b, j) => l.reduce((n, o, k) => n + (k === j ? 0 : shared(a, b, o.x, o.x + o.w)), 0);
    const hit = (a, b, j, line) => onNames(a, b, line) + onPieces(a, b, j) * .6;
    l.forEach((o, j) => {
      let best = null;
      if (o.w >= o.need + 18) best = { x: Math.min(Math.max(0, -o.x), o.w - o.need - 18), a: 0, line: 0, in: true };
      else for (const [lines, need] of o.two ? [[[0], o.need], [[1], o.need], [[0, 1], o.two]] : [[[0], o.need], [[1], o.need]]) for (const a of [o.x + o.w + GAP, o.x - GAP - need, clamp(o.x + o.w / 2 - need / 2, 0, wide - need)]) {
        const z = a + need, over = a < o.x + o.w && z > o.x, line = lines[0]; // over its own piece: the last thing to try
        if (a < -2 || z > wide + 2) continue;
        const c = Math.max(...lines.map((n) => hit(a - 4, z + 4, j, n))) + (over ? 30 : 0) + (walls.some((q) => q > a && q < z && !(q > o.x && q < o.x + o.w)) ? 20 : 0) + line * .1 + (lines[1] ? 1 : 0);
        if (!best || c < best.c - .01) best = { x: a - o.x, a, z, line, c, two: !!lines[1], left: z <= o.x };
      }
      best ||= { x: 0, a: o.x, z: o.x + o.need, line: 0 };
      if (!best.in) {
        const on = best.two ? [0, 1] : [best.line];
        if (on.some((n) => onNames(best.a, best.z, n) > 2) || l.some((o, k) => k !== j && shared(best.a, best.z, o.x, o.x + o.w) > o.w / 2)) best.out = true;
        else for (const n of on) used[n].push([best.a, best.z]);
      }
      out.push(best);
    });
    return out;
  }
  // The stretch that's lit: never so short that it can't be seen, and its name stays inside. at, wide: the name.
  function lights() { const x = X(api.now.start_ms), z = X(api.now.end_ms), w = Math.max(10, z - x), l = (x + z - w) / 2, wide = nowWide; return { l, w, on: l + w > 0 && l < W, wide, at: clamp(l + w / 2 - wide / 2, 0, W - wide) }; }
  function place() {
    if (api.now) { const e = $(".rl-now", box), t = lights(); e.classList.toggle("off", !t.on); if (t.on) { e.style.transform = `translateX(${t.l.toFixed(1)}px)`; e.style.width = t.w.toFixed(1) + "px"; e.firstElementChild.style.left = (t.at - t.l).toFixed(1) + "px"; } }
    const put = (m, x, on) => { const o = on && x > -40 && x < W + 40; if (m.on !== o) { m.on = o; m.e.classList.toggle("off", !o); } if (o) m.e.style.transform = `translateX(${x.toFixed(1)}px)`; };
    // Yours move apart where they are close, a few pixels at most: rather overlap
    // than stand at a wrong time. Zooming in does the rest.
    for (const row of ["up", "dn", ...LANES]) {
      const l = marks.filter((m) => m.row === row); for (const m of l) m.x = X(m.t);
      for (let n = 0; n < 6; n++) for (let j = 1; j < l.length; j++) { const p = l[j - 1], q = l[j], miss = Y.ico - (q.x - p.x); if (miss > 0) { p.x = Math.max(X(p.t) - 6, p.x - miss / 2); q.x = Math.min(X(q.t) + 6, q.x + miss / 2); } }
      for (const m of l) put(m, m.x, true);
    }
    // A cashout reaches from where it began to where it ended, however short:
    // that is how long they had it. What it paid stands in it, or beside it
    // where it's too short for that.
    const cash = marks.filter((m) => m.row === "cash"), said = [[], []];
    // An amount never stands on another, nor over the edge, where it was cut in two: the one
    // that has no room is only told when pointed at.
    const free = (m, a) => { const l = said[m.lane], ok = a > -6 && a < W - 35 && !l.some((p) => a < p + 40 && a + 40 > p); if (ok) l.push(a); return ok; };
    for (const m of cash) { const e = X(m.z), w = Math.max(3, e - X(m.t) - 2), out = !!m.paid && w < 42, next = out ? cash.find((q) => q.lane === m.lane && q.t > m.t) : null, side = !out ? "" : e + 44 <= Math.min(W, next ? X(next.t) : W) ? "after" : "before", mute = !!m.paid && !free(m, side === "after" ? e + 5 : side ? e - w - 45 : e - 42); if (m.mute !== mute) { m.mute = mute; m.e.classList.toggle("mute", mute); } if (m.side !== side) { m.side = side; m.e.classList.toggle("after", side === "after"); m.e.classList.toggle("before", side === "before"); } const on = e > 0 && e - w < W; if (m.on !== on) { m.on = on; m.e.classList.toggle("off", !on); } if (on) { m.e.style.transform = `translateX(${(e - w).toFixed(1)}px)`; m.e.style.width = w.toFixed(1) + "px"; } }
    for (const m of marks) if (m.hl || m.gap) { const x = X(m.t), w = Math.max(5, X(m.z) - x), on = x + w > 0 && x < W; m.on = on; m.e.classList.toggle("off", !on); m.e.style.transform = `translateX(${x.toFixed(1)}px)`; m.e.style.width = w.toFixed(1) + "px"; }
  }
  // One round of the bar: what's behind you light, what's to come dark.
  function bar(x0, x1, hx) {
    const w = x1 - x0 - 2, box = (a, b, c) => { if (b <= a) return; g.fillStyle = c; g.beginPath(); g.roundRect(a, Y.tr, b - a, Y.th, 3); g.fill(); };
    box(x0, x0 + w, "#4a4453"); if (hx > x0) box(x0, Math.min(x0 + w, hx), "#e9e7ec");
  }
  function paint() {
    const [a, z] = view, span = z - a, hx = X(head); g.clearRect(0, 0, W, Y.h);
    // The rounds as blocks, full of pictures: bright up to where you are.
    const im = pics?.im.complete && pics.im.naturalWidth ? pics.im : null, per = ((span / W) * Y.th * (pics?.w || 16)) / (pics?.h || 9); let step = 2e3; while (step < per) step *= 2;
    // For a clip, also what was filmed just before the first of them.
    const first = rounds()[0], filmed = (m) => (cutShown && m === first ? Math.min(m.started_ms, Math.max(sel[0], footage?.chunks[0]?.start_ms ?? m.started_ms)) : m.started_ms);
    for (const m of rounds()) {
      const s0 = filmed(m), x0 = Math.max(0, X(s0)), x1 = Math.min(W, X(ends(m)) - 2); if (x1 <= x0) continue;
      if (!cutShown) { bar(x0, x1, hx); continue; }
      g.save(); g.beginPath(); g.rect(x0, Y.tr, x1 - x0, Y.th); g.clip(); g.fillStyle = "#4a4453"; g.fillRect(x0, Y.tr, x1 - x0, Y.th);
      if (im) for (let t = s0 + Math.floor((Math.max(a, s0) - s0) / step) * step; t < Math.min(z, ends(m)); t += step) {
        const k = near(pics.times, t + 1000), p = X(t), w = X(t + step) - p, n = clamp(pics.w * Y.th / w, pics.h * .3, pics.h);
        g.drawImage(im, (k % pics.cols) * pics.w, Math.floor(k / pics.cols) * pics.h + (pics.h - n) / 2, pics.w, n, p, Y.tr, w + .5, Y.th);
      }
      g.globalAlpha = .5; g.fillStyle = "#1a171d"; if (hx < x1) g.fillRect(Math.max(x0, hx), Y.tr, x1, Y.th); g.globalAlpha = .1; if (hx > x0) g.fillRect(x0, Y.tr, Math.min(hx, x1) - x0, Y.th); g.restore();
    }
    // Where nothing was recorded.
    let from = sel[0]; for (const c of [...(footage?.chunks || []), { start_ms: sel[1], end_ms: sel[1] }]) { if (footage?.chunks.length && c.start_ms - from > 20e3) { const p = X(from), q = X(c.start_ms); g.fillStyle = "#1a171d"; g.fillRect(p, Y.tr + Y.th / 2 - 3, q - p, 6); } from = Math.max(from, c.end_ms); }
    // The ruler.
    g.textBaseline = "alphabetic"; const st = [1e3, 2e3, 5e3, 10e3, 15e3, 30e3, 60e3, 120e3, 300e3, 600e3].find((q) => (q / span) * W >= 92) || 12e5, taken = []; called = [];
    if (s.matches.length > 1) for (const m of s.matches) { const x = X(m.started_ms), e = X(ends(m)); if ((e < 60 && !m.film) || x > W) continue; g.font = "700 16px " + font; const n = m.film ? short(m.label, Math.min(e, W) - Math.max(x, 0) - 16) : BestMoments.round(m.label), w = g.measureText(n).width; if (!n) continue; const p = Math.min(Math.max(x, 0) + 9, e - w - 6); g.fillStyle = m.film && !(head >= m.started_ms && head < ends(m)) ? "#a39dac" : "#fff"; g.fillText(n, p, 15); taken.push([p - 8, p + w + 12]); if (m.film) called.push([p - 6, p + w + 6, m.started_ms, m.label]); g.fillStyle = "#6a6473"; if (x > 0 && cutShown) g.fillRect(x, 0, 1.5, Y.h - 22); }
    g.font = "500 14.5px " + font; const lit = api.now && lights(); if (lit?.on) taken.push([lit.at - 2, lit.at + lit.wide]);
    for (let t = origin + Math.ceil((Math.max(a, sel[0], origin) - origin) / st) * st; t < Math.min(z, sel[1]); t += st) { const x = X(t), q = clock(t - origin), w = g.measureText(q).width; if (!taken.some(([p, r]) => x > p + 3 && x < r - 7)) { g.fillStyle = "#6a6473"; g.fillRect(x, 0, 1, 6); } if (taken.some(([p, r]) => x - 2 < r && x + w + 6 > p) || x + w + 6 > W) continue; g.fillStyle = "#a39dac"; g.fillText(q, x + 5, 15); }
    const c = Clipper.on() ? its() : null;
    if (moved) { moved = false; place(); }
    const hd = $(".rl-head", box); hd.style.transform = `translateX(${hx}px)`; hd.hidden = hx < -2 || hx > W + 2;
    // The clip, right over its place in it.
    const cut = $(".rl-sel", box), dim = $$(".rl-dim", box); for (const e of [cut, ...dim]) e.hidden = !c?.view;
    if (c?.view) { const x = X(c.in); cut.style.transform = `translateX(${x}px)`; cut.style.width = Math.max(3, X(c.out) - x) + "px"; cut.dataset.ends = Clipper.room(X(c.in), X(c.out), W); dim[0].style.width = clamp(X(c.in), 0, W) + "px"; dim[1].style.left = clamp(X(c.out), 0, W) + "px"; }
    const all = sel[1] - sel[0], zoomed = span < all * .985, o = $(".rl-over", el), i = $("i", o); o.classList.toggle("on", zoomed); i.style.left = ((a - sel[0]) / all) * 100 + "%"; i.style.width = (span / all) * 100 + "%"; for (const b of $$(".rl-zoom [data-z='1'], .rl-all", el)) b.disabled = !zoomed;
    const on = (e, t) => (e.style.left = ((t - sel[0]) / all) * 100 + "%"), own = $("u", o); on($("b", o), clamp(head, sel[0], sel[1])); own.hidden = !c?.view; if (c?.view) { on(own, c.in); own.style.width = ((c.out - c.in) / all) * 100 + "%"; }
    // The clip out of sight: the way back to it.
    const bk = $(".rl-back", box), side = !c?.view ? 0 : X(c.out) < 8 ? -1 : X(c.in) > W - 8 ? 1 : 0; if (bk._side !== side) { bk._side = side; bk.hidden = !side; bk.className = "rl-back " + (side < 0 ? "l" : "r"); bk.textContent = side < 0 ? "\u2039 Back to your clip" : "Back to your clip \u203a"; }
    if (hover) ghost();
  }

  // ---------------------------------------------------------------- every frame
  function frame(n) {
    const dt = Math.min(60, n - (t0 || n)); t0 = n; if (cutting() !== cutShown || devicePixelRatio !== sharp) size(); // full screen changes how sharp, not how wide
    const d = Math.abs(goal[0] - view[0]) + Math.abs(goal[1] - view[1]), span = view[1] - view[0], zoomed = goal[1] - goal[0] < sel[1] - sel[0] - 1;
    if (d > 0) { const k = calm() || d < span / W / 4 ? 1 : 1 - Math.exp(-dt / 70); view = [view[0] + (goal[0] - view[0]) * k, view[1] + (goal[1] - view[1]) * k]; dirty = moved = true; }
    // Dragging to the edge of what you see carries the view along.
    if (drag && drag.x != null && zoomed) { const p = drag.x < 24 ? drag.x - 24 : drag.x > W - 24 ? drag.x - W + 24 : 0; if (p) { pan((p / W) * span * dt / 160); view = goal.slice(); drag.move(drag.x); dirty = moved = true; } }
    if (rev && footage) { const t = clamp((want ?? footage.abs()) - dt * rev, sel[0], sel[1]), p = Footage.place(footage.chunks, t, "back", footage.range, { step: dt * rev }), to = p ? footage.chunks[p.i].start_ms + p.t : t; seek(Math.min(t, to), "back"); if (t <= sel[0] || to > t + 1) rev = 0; }
    // Zoomed in and playing: the timeline moves on with the picture.
    if (footage && !footage.v.paused && want == null && !drag && zoomed && !Clipper.on()) { const x = (head - goal[0]) / (goal[1] - goal[0]); if (x > .92 || (x < 0 && x > -.5)) { const w = goal[1] - goal[0]; to([head - w * .15, head + w * .85]); } }
    chase(n);
    if (dirty) { dirty = false; paint(); }
  }
  // The picture under the hand: a small one at once, the real one as soon as it's there.
  function chase(n) {
    if (want == null || !footage) { bare(); if (Scrub.size && n - Scrub.used > 3000) Scrub.rest(); return; }
    if (!footage.chunks.length) { want = null; return; }
    const v = footage.v, l = footage.chunks, i = l.findIndex((c) => want >= c.start_ms && want < c.end_ms), busy = () => v.seeking || footage.pending != null, held = !!drag || !!rev || pulled; let real = busy() ? null : footage.abs();
    if (i < 0) { if (!held) { const t = want; want = null; go(t, resume); resume = false; head = footage.abs() ?? head; dirty = true; } return; } // not recorded: the player finds the nearest, or says so
    // Its pictures unpacked: any of them at once, and the real one when the hand
    // rests or lets go. Until they are: the real one, as fast as it comes.
    if (want !== led) { way = want - led; led = want; }
    const p = Scrub.at(l, i, want - l[i].start_ms, way);
    if (!busy() && asked !== want && Math.abs(real - want) > 12 && (p && held ? n - rest > 140 : i === footage.cur || !film || n - rest > 130)) { go(want, false); if (busy()) real = null; }
    if (real != null && (asked === want || Math.abs(real - want) <= 12)) {
      bare(); seen = real; if (!held) { head = want; want = null; if (resume) { resume = false; v.play().catch(() => {}); } }
    } else if (p) { show(p.pic); seen = l[i].start_ms + p.t; film?.classList.remove("on"); }
    else {
      // The small one, one for every two seconds, only where it's nearer than what is there.
      if (real != null && (!hand?.classList.contains("on") || Math.abs(real - want) < Math.abs(seen - want))) { hand?.classList.remove("on"); seen = real; }
      const k = film ? near(pics.times, want) : 0;
      if (film && Math.abs(pics.times[k] - want) + 300 < Math.abs(seen - want)) { const t = k / 10 + .05; if (!film.seeking && Math.abs(film.currentTime - t) > .02) film.currentTime = t; if (!film.seeking && film.readyState >= 2) { film.classList.add("on"); hand?.classList.remove("on"); } }
      else film?.classList.remove("on");
    }
  }
  const bare = () => { film?.classList.remove("on"); hand?.classList.remove("on"); };
  // One of the unpacked pictures, over the video.
  function show(pic) {
    if (!hand?.isConnected) { hand = document.createElement("canvas"); hand.className = "rl-hand"; $("#player").append(hand); }
    if (hand.width !== pic.width || hand.height !== pic.height) { hand.width = pic.width; hand.height = pic.height; hand._pic = null; }
    if (hand._pic !== pic) { hand._pic = pic; hand.getContext("2d").drawImage(pic, 0, 0); } hand.classList.add("on");
  }
  // Taken hold of: what's around there is unpacked before it moves.
  function ready(t) { const l = footage.chunks, i = l.findIndex((c) => t >= c.start_ms && t < c.end_ms); if (i >= 0) Scrub.at(l, i, t - l[i].start_ms, 0); }
  let shown = null; // the highlight it was last drawn for
  let own = false, asked = null, why = "drag", speed = 0; // this seek is the timeline's own; the speed before L
  const go = (t, play) => { own = true; asked = t; footage.seek(t, play, why); own = false; };
  // From the clip's edges; `held`: the mouse still has it.
  function pull(t, held = false) { pulled = held; if (t != null) seek(t); }
  // Dragged, stepped or run backwards: the time is there at once, the picture follows.
  function seek(t, w = "drag") {
    why = w; if (want == null) asked = null;
    if (want == null || Math.abs(t - want) > 1) rest = performance.now();
    want = head = t; picked = null; if (footage && !footage.v.paused) footage.v.pause();
    footage?.onTime(t); follow(); dirty = true;
  }
  // Somewhere else in the app jumped: whatever was going on here ends. Jumped to
  // a line of the feed, that line is the one lit, not the one before it.
  function jumped(t) { if (own) return; if (Clipper.on() && (t < goal[0] || t > goal[1])) { const c = its(), a = Math.min(t, c.in), z = Math.max(t, c.out), p = (z - a) * .08; to([a - p, z + p]); } else if (!Clipper.on()) bring(t, t); want = null; resume = false; rev = 0; const e = t + LEAD(); picked = $$("#events .ev").some((r) => Math.abs(Number(r.dataset.t) - e) < 2) ? e : null; }
  const upto = (abs) => { if (picked != null && (abs > picked || abs < picked - LEAD() - 1500)) picked = null; return picked ?? abs + 500; };
  // The player's time. While something is being dragged, that is the time.
  function at(abs) { if (want != null) abs = want; const jump = Math.abs(abs - head) > 1200; head = abs; fresh(); if (jump) requestAnimationFrame(follow); return abs; }
  // The feed goes along, also while dragging.
  // Not while the mouse is on it: a line clicked stays where it is.
  function follow() { const f = $("#events"), r = $("#events .ev.now"); if (!f || r === follow.last || (!drag && f.matches(":hover"))) return; follow.last = r; f.scrollTop = r ? Math.max(0, r.offsetTop - f.clientHeight / 2 + r.offsetHeight / 2) : 0; }

  // ---------------------------------------------------------------- moving about
  function fit([a, z]) { const all = sel[1] - sel[0], w = clamp(z - a, Math.min(MIN, all), all); a = clamp(a, sel[0], sel[1] - w); return [a, a + w]; }
  const to = (v) => { goal = fit(v); fresh(); };
  // Zoomed in, and this is out of sight: as close, but there.
  const bring = (a, z) => { if (a >= goal[0] && z <= goal[1]) return; const w = Math.max(goal[1] - goal[0], (z - a) * 1.3), m = (a + z) / 2; to([m - w / 2, m + w / 2]); };
  // A clip opens: the timeline goes in there by itself, and back out after.
  function clip(v) { before ||= goal.slice(); to(v); }
  function unclip() { if (before && head >= before[0] && head <= before[1]) to(before); before = null; fresh(); }
  const pan = (d) => { const w = goal[1] - goal[0], a = clamp(goal[0] + d, sel[0], sel[1] - w); goal = [a, a + w]; fresh(); };
  function zoom(k, p = .5) { const w = goal[1] - goal[0], t = goal[0] + w * p, all = sel[1] - sel[0], n = clamp(w * k, Math.min(MIN, all), all); to([t - n * p, t + n * (1 - p)]); }

  // The highlight at a time, also under the name of one beside it.
  const piece = (l, t, px = 0) => l.find((q) => t >= q.t && t <= Math.max(q.z, q.t + 9 * px));
  function wire() {
    const left = () => box.getBoundingClientRect().left, find = (e) => { const m = marks.find((m) => m.e === e.target.closest(".rl-k")), x = e.clientX - left(); return m?.hl ? piece(marks.filter((q) => q.hl), T(x), T(x + 1) - T(x)) || m : m; };
    // The wheel alone is the page's: it scrolls on over the timeline. Where the
    // page can't (the video fills the screen), it zooms.
    box.addEventListener("wheel", (e) => { const u = e.deltaMode ? 30 : 1, side = e.shiftKey || Math.abs(e.deltaX) > Math.abs(e.deltaY); if (!side && !e.ctrlKey && !document.fullscreenElement) { tell(); return; } e.preventDefault(); if (side) pan(((e.deltaX || e.deltaY) * u / W) * (goal[1] - goal[0])); else zoom(Math.exp(clamp(e.deltaY * u, -240, 240) * .0022), clamp((e.clientX - left()) / W, 0, 1)); }, { passive: false });
    box.ondblclick = (e) => { if (find(e) || e.target.closest(".rl-sel")) return; if (goal[1] - goal[0] < (sel[1] - sel[0]) * .98) to(sel); else { const t = T(e.clientX - left()); to([t - 45e3, t + 45e3]); } };
    // Held with the middle or right button, the timeline itself moves along.
    const hold = (e) => {
      let x = e.clientX; box.setPointerCapture(e.pointerId); box.classList.add("pan"); hide();
      box.onpointermove = (v) => { pan(((x - v.clientX) / W) * (goal[1] - goal[0])); view = goal.slice(); moved = true; x = v.clientX; };
      box.onpointerup = box.onpointercancel = () => { box.onpointerup = box.onpointercancel = null; box.onpointermove = point; box.classList.remove("pan"); };
    };
    box.onmousedown = (e) => { if (e.button === 1) e.preventDefault(); }; box.oncontextmenu = (e) => e.preventDefault();
    $(".rl-back", box).onclick = () => { const c = its(); if (c) to(Clipper.near(c, { a: sel[0], b: sel[1] })); };
    $(".rl-marks", box).onclick = (e) => { const m = e.target.closest(".rl-x") && marks.find((q) => q.e.contains(e.target)); if (m) api.drop(m.it); };
    const name = (e) => (e.clientY - box.getBoundingClientRect().top < 22 && called.find(([p, q]) => e.clientX - left() >= p && e.clientX - left() <= q)) || null;
    const point = (e) => { if (drag) return; box.style.cursor = name(e) ? "pointer" : ""; if (e.target.closest(".h-cap")) { hide(); return; } const n = name(e), m = n ? null : find(e); hover = { x: clamp(e.clientX - left(), 0, W), m, name: n?.[3], cut: !!e.target.closest(".rl-sel") }; light(m); fresh(); };
    box.onpointermove = point; box.onpointerleave = () => { if (!drag) hide(); };
    box.onpointerdown = (e) => {
      if (e.target.closest(".rl-back, .rl-x, .h-cap")) return;
      if (e.button) { if (e.button < 3 && !drag) hold(e); return; }
      if (!footage?.chunks.length) return; e.preventDefault();
      const piece = name(e); if (piece) { footage.seek(piece[2], true); return; } // as its card does
      const L = left(), x0 = e.clientX - L, m = find(e), playing = !footage.v.paused || resume, onIt = Clipper.on(); let far = false;
      // An edge of the clip, or its grip, held where it was taken.
      const h = e.target.closest("[data-h]")?.dataset.h, grip = !!e.target.closest(".rl-grip"), c = its(), off = h ? c[h] - T(x0) : grip ? c.in - T(x0) : 0;
      if ((h || grip) && Clipper.busy()) return; rev = 0;
      if (h) e.target.closest("[data-h]").focus({ preventScroll: true }); // the arrows move it on from there
      drag = { x: null, move: (x) => seek(h ? Clipper.edge(h, T(x) + off) : grip ? Clipper.slide(T(x) + off) : clamp(T(x), sel[0], sel[1])) };
      box.setPointerCapture(e.pointerId); box.classList.add("drag"); hide(); ready(h ? c[h] : grip ? c.in : T(x0));
      if (!m && !h && !grip) { far = true; drag.x = clamp(x0, 25, W - 25); drag.move(x0); }
      box.onpointermove = (ev) => { const x = ev.clientX - L; if (!far && Math.abs(x - x0) < 3) return; far = true; drag.x = clamp(x, 0, W); drag.move(drag.x); };
      box.onpointerup = box.onpointercancel = () => {
        box.onpointerup = box.onpointercancel = null; box.onpointermove = point; box.classList.remove("drag"); drag = null; fresh();
        if (far) { resume = playing; if (h || grip) Clipper.settle(); else api.done?.(want, playing); return; }
        if (h || grip) return;
        if (onIt) footage.seek(m.hl ? m.go : m.t, playing, m.hl || m.gap ? "go" : "event"); // to the moment itself: the clip stays as it is
        else footage.seek(m.go, true, m.hl || m.gap ? "go" : "event");
        if (m) Motion.anim(m.e.firstElementChild, [{ scale: 1.6 }, { scale: 1 }], { duration: 260 });
      };
    };
    // The bar under it: held where it was taken; clicked beside it, it comes there first.
    const o = $(".rl-over", el); o.onpointerdown = (e) => {
      if (e.button) return; e.preventDefault(); const r = o.getBoundingClientRect(), all = sel[1] - sel[0], w = goal[1] - goal[0], t = (x) => sel[0] + ((x.clientX - r.left) / r.width) * all;
      let off = t(e) - goal[0]; if (off < 0 || off > w) { off = w / 2; to([t(e) - off, t(e) + off]); }
      o.setPointerCapture(e.pointerId); o.classList.add("held"); o.onpointermove = (x) => { to([t(x) - off, t(x) - off + w]); view = goal.slice(); moved = true; }; o.onpointerup = o.onpointercancel = () => { o.onpointermove = null; o.classList.remove("held"); };
    };
    // Pointing at a line of the feed lights its mark here; one only the
    // scoreboard knew of, the stretch it was in.
    const f = $("#events"), gh = $(".rl-ghost", box); if (!f) return; // the highlight player has none
    f.addEventListener("mouseover", (e) => { const r = e.target.closest(".ev"); if (!r) return; const t = Number(r.dataset.t), z = X(t), x = r.dataset.from ? X(Number(r.dataset.from)) : z; light(marks.find((m) => !m.hl && m.t === t), true); gh.hidden = z < 0 || x > W; gh.style.transform = `translateX(${x}px)`; gh.style.width = r.dataset.from ? z - x + "px" : ""; });
    f.addEventListener("mouseleave", () => { light(null); gh.hidden = true; });
  }
  // How to zoom, for who turns the wheel on it: a few times, then you know.
  function tell() {
    const e = $(".rl-say", box), now = performance.now(), was = tell.t || 0; tell.t = now; if (now - was < 1200 && was) return;
    let n = 0; try { n = Number(localStorage.getItem("fr.wheelTold")) || 0; if (n >= 4) return; localStorage.setItem("fr.wheelTold", n + 1); } catch {}
    e.hidden = false; clearTimeout(tell.h); tell.h = setTimeout(() => (e.hidden = true), 1800);
  }
  // One mark lit, and its line in the feed with it.
  function light(m, fromFeed) {
    if (lit === (m || null)) return; lit?.e.classList.remove("lit"); lit = m || null; lit?.e.classList.add("lit"); if (fromFeed) return;
    $$("#events .ev.pointed").forEach((r) => r.classList.remove("pointed")); clearTimeout(light.t);
    const r = m && !m.hl && $(`#events .ev[data-t="${m.t}"]`); if (!r) return;
    r.classList.add("pointed"); light.t = setTimeout(() => { const f = $("#events"); if (r.isConnected && (r.offsetTop < f.scrollTop || r.offsetTop + r.offsetHeight > f.scrollTop + f.clientHeight)) f.scrollTo({ top: r.offsetTop - f.clientHeight / 2, behavior: calm() ? "auto" : "smooth" }); }, 140);
  }
  function hide() { hover = null; light(null); $(".rl-tip", box).hidden = $(".rl-ghost", box).hidden = true; }
  // What's there: a picture, the time, and what happened.
  function ghost() {
    if (hover.cut) { $(".rl-tip", box).hidden = $(".rl-ghost", box).hidden = true; return; }
    const tip = $(".rl-tip", box), m = hover.m, wide = m && (m.hl || m.gap || m.row === "cash"), x = m && !wide ? clamp(X(m.t), 0, W) : hover.x, t = m && !wide ? m.t : T(x), c = $("canvas", tip), gh = $(".rl-ghost", box);
    c.hidden = !pics?.im.naturalWidth;
    if (!c.hidden) { const k = near(pics.times, t); if (ghost.k !== k || ghost.p !== pics) { ghost.k = k; ghost.p = pics; const high = Math.round((352 * pics.h) / pics.w); if (c.height !== high) { c.height = high; c.style.height = high / 2 + "px"; } c.getContext("2d").drawImage(pics.im, (k % pics.cols) * pics.w, Math.floor(k / pics.cols) * pics.h, pics.w, pics.h, 0, 0, 352, high); } }
    $("span", tip).textContent = m ? m.say : hover.name || clock(Math.max(0, t - origin)); tip.hidden = false; const w = tip.offsetWidth / 2; tip.style.transform = `translate(${clamp(x, w, W - w) - w}px, ${hover.name ? -18 : 0}px)`; // over the names, not on them
    gh.hidden = !!hover.name || (!!m && !wide); gh.style.width = ""; gh.style.transform = `translateX(${x}px)`;
  }

  // ---------------------------------------------------------------- keys, as in a video editor
  // J K L back, stop, on (again: faster), arrows a picture at a time when it
  // stands still, up and down through what happened, + - 0 for a closer look.
  function key(e) {
    if (!el?.isConnected || !footage?.chunks.length || e.ctrlKey || e.metaKey || e.altKey || Clipper.busy()) return false;
    const k = e.key.toLowerCase(), v = footage.v, now = want ?? footage.abs() ?? sel[0], p = clamp((head - goal[0]) / (goal[1] - goal[0]), 0, 1), side = k === "arrowleft" ? -1 : k === "arrowright" ? 1 : 0;
    if (e.target.matches("[type=range]") && k.startsWith("arrow")) return true;
    if (k === "j") { v.pause(); rev = rev ? Math.min(8, rev * 2) : 1; }
    else if (k === "k") { rev = 0; resume = false; v.pause(); if (speed) v.playbackRate = speed; speed = 0; }
    else if (k === "l") { if (rev) { rev = 0; resume = true; } else if (v.paused) footage.play(); else { speed ||= v.playbackRate; v.playbackRate = Math.min(4, v.playbackRate * 2); } }
    else if (k === "arrowup" || k === "arrowdown") $(k === "arrowup" ? "#b-prev" : "#b-next").click();
    else if (side && v.paused && !rev) seek(clamp(now + side * (e.shiftKey ? 1000 : 1000 / 30), sel[0], sel[1] - 100), side < 0 ? "back" : "on");
    else if (k === "+" || k === "=") zoom(.6, p); else if (k === "-") zoom(1 / .6, p); else if (k === "0") to(sel);
    else { if (rev) { rev = 0; if (k === " ") { e.preventDefault(); return true; } } return false; }
    e.preventDefault(); return true;
  }
  // Held on the left of the video (hold.js): back at that speed until 0. play: it goes on then.
  function back(x, play) {
    if (!el?.isConnected || !footage) return; if (x) { footage.v.pause(); rev = x; resume = false; wake(); return; }
    rev = 0; if (!play) return; if (want == null) footage.play(); else resume = true;
  }
  const again = () => { size(); };
  return { busy: () => !!drag || !!rev || pulled || want != null, html, mount, wake, again, clip, unclip, piece, build, shows, sift, at, upto, jumped, pull, back, key, names, short, near, held, renamed: () => { measure(); wake(); }, dirty: () => { dirty = moved = true; wake(); }, get seen() { return goal.slice(); }, get now() { return { view: view.slice(), goal: goal.slice(), head, want, shown: seen, rev, film: !!film?.classList.contains("on"), hand: !!hand?.classList.contains("on"), names: marks.filter((m) => m.hl).map((m) => m.hl.title), called }; } };
})();
if (typeof module !== "undefined") module.exports = { Reel };
