// Which best moments a page shows, and what it says about them. The app finds
// and scores them (app/src/moments.rs).
const BestMoments = (() => {
  // WHERE HIGHLIGHTS ARE, and the one place to go back:
  //   apart    the Highlights page has them all, with a Saved tab (as until 0.6.3)
  //   under, beside   the best three stand with their game on the Games page, the montage is on
  //            top of it, and the Highlights page has only the ones you saved
  const WAYS = ["apart", "under", "beside"], USUAL = "under";
  const way = () => { let w = null; try { w = localStorage.getItem("fr.way"); } catch {} return WAYS.includes(w) ? w : USUAL; };
  const together = () => way() !== "apart";
  // A game's best ones, best first.
  const top = (s, n = 3) => watchable([s]).sort(byScore).slice(0, n);
  // The same with a steal of yours that just failed (`missed` in app/src/moments.rs), last: only
  // its own game shows that one. Every other list here is without it.
  const own = (s, n = 3) => [...top(s, Infinity), ...watchable([s], (g) => g.moments || []).filter((x) => x.m.missed)].slice(0, n);
  const sound = (l) => (l || []).filter((m) => !m.missed);
  const GOOD = 25, DAY = 864e5, HOUR = 36e5; // GOOD: the fewest points for the front page
  // The games by the evening they were played on, newest first. Up to six in the
  // morning is still the night before.
  const evening = (ms) => new Date(ms - 6 * HOUR).toDateString();
  // Made once: making them is most of the work, and the home page asks every second.
  const WEEKDAY = new Intl.DateTimeFormat("en-US", { weekday: "long" }), DATE = new Intl.DateTimeFormat("en-US", { month: "short", day: "numeric" });
  function nights(sessions, now = Date.now()) {
    const out = [];
    for (const s of [...sessions].sort((a, b) => b.started_ms - a.started_ms)) { const key = evening(s.started_ms); if (out.at(-1)?.key !== key) out.push({ key, games: [] }); out.at(-1).games.push(s); }
    for (const n of out) {
      const d = new Date(n.key), ago = Math.round((new Date(evening(now)) - d) / DAY), h = new Date(n.games[0].started_ms).getHours(), late = h >= 17 || h < 6;
      const day = WEEKDAY.format(d);
      n.name = ago === 0 ? (late ? "Tonight" : "Today") : ago === 1 ? (late ? "Last night" : "Yesterday") : day + (late ? " night" : "");
      n.date = DATE.format(d);
    }
    return out;
  }
  // The games whose highlights are shown: without the bot matches when those are switched
  // off in Settings. What you saved, the game's own page and, with the highlights under each
  // game, what is under it and plays on it don't go by this.
  const botsToo = () => typeof state === "undefined" || state.settings?.bot_highlights !== false;
  const mine = (sessions) => (botsToo() ? sessions : sessions.filter((s) => !s.bots));
  // The switch leaves some out.
  const off = (sessions) => !botsToo() && watchable(sessions.filter((s) => s.bots)).length > 0;
  // Home page: the three best of the last time you played, and of the nights before
  // it while there are fewer: always a full row. They stay until you play again,
  // however long that takes. One from each game of a night first, so a great game
  // doesn't fill all three. A thumbs down keeps one off every list but
  // the saved one; a thumbs up only says it was a good one, and moves nothing.
  // With none that good: the ones you saved (one saved long ago can have no points at all),
  // else whatever there is. "No highlights yet" is only said when there are none.
  function latest(sessions) {
    const all = nights(mine(sessions).filter((s) => !s.reading)).map((n) => watchable(n.games));
    for (const good of [(m) => m.score >= GOOD, (m) => m.saved, () => true]) {
      const l = [];
      for (const n of all) {
        if (l.length >= 3) break;
        l.push(...n.filter((x) => good(x.m)).sort((x, y) => (x.i > 0) - (y.i > 0) || byScore(x, y)));
      }
      if (l.length) return l.slice(0, 3);
    }
    return [];
  }
  // With those that are no highlight by themselves, for the montage (`rest` in app/src/moments.rs).
  const every = (of) => [...sound(of.moments), ...(of.rest || [])];
  // The Highlights page: all there are, or the ones you saved, in one of three orders.
  const ORDER = { best: (x, y) => byScore(x, y), new: (x, y) => y.m.at_ms - x.m.at_ms };
  function find(sessions, { saved, sort, map, days, ranked, order = "best", all } = {}, now = Date.now()) {
    const games = sessions.filter((s) => (!map || s.map === map) && (!ranked || s.mode === "Ranked") && (!days || now - s.started_ms < days * DAY));
    return (saved ? games.flatMap((s) => (s.moments || []).filter((m) => m.saved).map((m) => ({ m, s }))) : watchable(games, all ? every : undefined)).filter((x) => !sort || x.m.sorts?.includes(sort)).sort(ORDER[order]);
  }
  // The first great one that isn't saved, of the games whose video goes next.
  const leaving = (games, letGo = []) => watchable(mine(games)).find((x) => x.m.great && !x.m.saved && !letGo.includes(idOf(x))) || null;
  const idOf = (x) => `${x.s.id}:${x.m.at_ms}`;
  const watchable = (sessions, of = (s) => sound(s.moments)) => sessions.flatMap((s) => of(s).filter((m) => m.watch && !(m.vote < 0)).map((m, i) => ({ m, s, i })));
  // The gold stars first: a few of them have fewer points than the best of the others.
  const byScore = (x, y) => !!y.m.star - !!x.m.star || y.m.score - x.m.score || y.m.at_ms - x.m.at_ms;
  // One name for a round, everywhere: Round 1, Round 2, Final. Older reports call
  // them "Knockout Round 1", "Match 2", "Final Round".
  const round = (label = "") => label.replace(/^(Knockout Round|Match) (?=\d)/, "Round ").replace(/^(Final Round|Round 3)$/, "Final");
  // Its round, by the name on the round buttons. A game of one round has none.
  const roundName = (session, m) => (session.matches.length > 1 && round(session.matches[m.round]?.label)) || "";
  // The size too: a file made smaller since is another video.
  const film = (c) => fileSrc(c.path) + (c.bytes ? `?v=${c.bytes}` : "");
  // The few seconds around a moment, in the piece of the recording it's in. Its
  // picture (`at`) is from a second before: the fight is on, and nothing has
  // blown up in your face yet.
  function piece(m, chunks, pic = m.at_ms - 1000) {
    const c = (chunks || []).find((x) => x.exists && m.at_ms >= x.start_ms && m.at_ms <= x.end_ms);
    if (!c) return null;
    const s = (ms) => Math.max(0, ms - c.start_ms) / 1000;
    return { src: film(c), at: s(Math.min(Math.max(m.start_ms, pic), c.end_ms - 100)), from: s(Math.max(m.start_ms, m.at_ms - 7000)), to: s(Math.min(m.end_ms, m.at_ms + 4000, c.end_ms)) };
  }
  // A stretch of the recording, in each file it runs over: { src, path, start_ms
  // (the file's), file, game (the one with only the game's sound), whole (its one sound
  // has everything in it), from, to }. Null when
  // part of it isn't there.
  function pieces(chunks, from, to) {
    const l = (chunks || []).filter((c) => c.exists && c.end_ms > from && c.start_ms < to).sort((a, b) => a.start_ms - b.start_ms), GAP = 500;
    if (!l.length || l[0].start_ms > from + GAP || l.at(-1).end_ms < to - GAP || l.some((c, i) => i && c.start_ms - l[i - 1].end_ms > GAP)) return null;
    return l.map((c) => ({ src: film(c), path: c.path, bytes: c.bytes, file: c.file, game: c.tracks?.find(([k]) => k === "game")?.[1], whole: !!c.whole_sound, start_ms: c.start_ms, from: Math.max(0, from - c.start_ms) / 1000, to: (Math.min(to, c.end_ms) - c.start_ms) / 1000 }));
  }
  // ---- the game's own show of your team (app/src/stage.rs) ----
  // The intro of the round that is on at that time, else another one of the game:
  // the same team.
  const intro = (stage, at) => stage?.intros?.filter((i) => i.flash_ms <= at).at(-1) || stage?.intros?.[0];
  // What of it can go around a piece of the game, as [from, to]: the intro, and
  // for a won game the celebration. Only what is on video, and nothing twice.
  // The celebration starts where the red doors are shut before it, and they close
  // over the piece (app/src/clipshow.rs). One that ends later than he is heard
  // before that (`LEAD_MS`) just goes on into it, and it starts there, or in the
  // piece where the doors are shut.
  const SHUT = 1350, HEARD = 3150;
  // From where they are shut to the end of it. What the game tells starts where they are open again.
  const won = (stage) => (stage?.winners ? [stage.winners[0] - SHUT, stage.winners[1]] : null);
  // The announcer's first word is 2.8 s before the doors are shut, in every ending
  // seen. A highlight ends 2 s after the last of it and runs on by this under his
  // voice, so that word is on the last of it. An end you set yourself stays. One that
  // goes out on getting somebody up by hand, or on a steal it isn't about, ends before
  // that (`outro_ms`, moments.rs): under his voice and the doors only half of it was seen.
  const ON = 300;
  // `out`: where the piece ends then.
  function show({ session: { stage, matches }, chunks, moments }, from, to) {
    const i = intro(stage, from), out = Math.round(to), has = (a, b) => (pieces(chunks, a, b) ? [a, b] : null);
    const before = i && (i.flash_ms <= from || i.from_ms >= out) ? has(i.from_ms, i.flash_ms) : null;
    const [shut, end] = won(stage) || [], speaks = shut - HEARD;
    const after = shut && from < speaks ? has(out > speaks ? Math.min(out, shut) : shut, Math.max(end, out)) : null;
    const m = after && (moments || []).find((x) => Math.round(x.end_ms) === out), short = out <= speaks && m?.outro_ms > from && m.outro_ms < out, ends = short ? Math.round(m.outro_ms) : out, on = ends + ON;
    const room = m && on <= speaks && on <= (matches?.[m.round]?.ended_ms ?? on) && has(ends, on) && chunks.some((c) => c.exists && c.start_ms < on && c.end_ms >= on);
    return { before, after, out: room ? on : ends };
  }

  // Taken off the saved ones, while Undo is still there (Picks.tell): the app isn't told yet, the pages show it.
  // A game the same: `unsaved`, by its id (keepGame in app.js).
  const unsaved = new Map(), stands = (s) => (unsaved.has(s.id) ? { ...s, kept: false } : s);
  const letGo = new Map(), taken = (id, l) => { if (letGo.size) for (const m of l || []) if (letGo.has(id + ":" + m.at_ms)) m.saved = false; };

  // On a game's picture under the mouse: what the click gives. Nothing where there's no video.
  const sign = (s) => (s.reading || s.footage_deleted ? "" : `<span class="way">${ICON.play}Whole game</span>`);

  // ---- pictures ----
  const views = new Map(); // a game's report, asked for once a page, and again when it changed
  function view(s) {
    if (!views.has(s.id)) { const mine = invoke("get_session", { id: s.id }).then((v) => { taken(s.id, v.moments); return v; }).catch(() => { if (views.get(s.id) === mine) views.delete(s.id); return { session: s, chunks: [], moments: [] }; }); views.set(s.id, mine); }
    return views.get(s.id);
  }
  const forget = (id) => views.delete(id);
  const fresh = () => views.clear();
  // Of each in the list its picture, once it is nearly in view in what scrolls. What
  // waits for the pictures of a page that is gone would hold on to all of that page.
  const eyes = new Map();
  function pictures(list, root = $("main")) {
    if (!list.length) return;
    const of = new Map(list), io = new IntersectionObserver((seen) => seen.forEach((e) => { if (e.isIntersecting) { io.unobserve(e.target); picture(e.target, of.get(e.target)); } }), { root, rootMargin: "300px" });
    for (const [eye, on] of eyes) if (![...on.keys()].some((host) => host.isConnected)) { eye.disconnect(); eyes.delete(eye); }
    eyes.set(io, of); of.forEach((_, host) => io.observe(host));
    if (root && !heard.has(root)) { heard.add(root); root.addEventListener("scroll", () => { moving = true; clearTimeout(calm); calm = setTimeout(() => { moving = false; next(); }, 180); }, { passive: true }); }
  }
  // The small one is there at once, and the sharp one comes over it.
  async function picture(host, x) {
    if (stills.has(idOf(x))) return put(host, stills.get(idOf(x)));
    const v = await view(x.s); if (!host.isConnected) return;
    tile(host, x.m, v.pictures); still(host, x, v.chunks, v.pictures);
  }
  // One picture of the moment itself, from its video. Two at a time, none while a
  // match is on, and the last ones are kept: a page drawn again has them at once.
  // Nor while the page scrolls: opening videos then made every third frame late. After
  // it the ones you look at go first.
  const KEEP = 80, stills = new Map(), want = [], heard = new WeakSet(); let open = 0, moving = false, calm = 0;
  const seen = (w) => { const r = w.host.getBoundingClientRect(); return r.bottom > 0 && r.top < innerHeight; };
  function still(host, x, chunks, small) { const p = piece(x.m, chunks, clear(x.m, small)); if (p) { want.push({ host, p, id: idOf(x) }); next(); } }
  function next() {
    while (open < 2 && want.length && !moving) {
      const [w] = want.splice(Math.max(0, want.findIndex(seen)), 1); if (!w.host.isConnected || Home.busy()) continue;
      open++; grab(w).then(() => { open--; next(); });
    }
  }
  // The same of any video: src, at so many seconds.
  function frame(host, id, src, at) { if (stills.has(id)) { put(host, stills.get(id)); return; } want.push({ host, p: { src, at }, id }); next(); }
  const grab = ({ host, p, id }) => new Promise((done) => {
    const v = document.createElement("video"), end = () => { clearTimeout(t); v.onloadedmetadata = v.onseeked = v.onerror = null; v.removeAttribute("src"); v.load(); done(); }, t = setTimeout(end, 8000);
    v.muted = true; v.preload = "auto"; v.onerror = end; v.onloadedmetadata = () => { v.currentTime = p.at; };
    v.onseeked = () => {
      const c = document.createElement("canvas"); c.width = 640; c.height = Math.round((640 * v.videoHeight) / v.videoWidth) || 360; c.getContext("2d").drawImage(v, 0, 0, c.width, c.height);
      stills.set(id, c); if (stills.size > KEEP) stills.delete(stills.keys().next().value);
      put(host, c); end();
    };
    v.src = p.src;
  });
  // One picture can only be in one place: a second one is a copy.
  function put(host, c) {
    if (c.isConnected) { const d = document.createElement("canvas"); d.width = c.width; d.height = c.height; d.getContext("2d").drawImage(c, 0, 0); c = d; }
    host.append(c);
  }
  // While the mouse is on `el`, the moment plays over its picture, without sound.
  function hover(el, host, x) {
    let v = null, t = 0;
    const off = () => { clearTimeout(t); t = 0; if (v) { v.ontimeupdate = v.onplaying = null; v.removeAttribute("src"); v.load(); v.remove(); v = null; } };
    const may = () => !Home.busy() && !Seen.rest() && !window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    el.onmouseenter = () => {
      if (!may()) return;
      const mine = (t = setTimeout(async () => {
        const p = piece(x.m, (await view(x.s)).chunks); if (!p || t !== mine || v || !host.isConnected) return;
        v = document.createElement("video"); v.muted = true; v.playsInline = true; v.tabIndex = -1;
        v.onloadedmetadata = () => { v.currentTime = p.from; }; v.onplaying = () => v.classList.add("on");
        v.ontimeupdate = () => { if (!v.isConnected || !may()) off(); else if (v.currentTime >= p.to) v.currentTime = p.from; };
        v.src = p.src; host.append(v); v.play().catch(() => {});
      }, 160));
    };
    el.onmouseleave = off;
  }
  // Which of the small pictures of the whole game (`p`) shows the moment, -1: none.
  // A flash or a black screen shows nothing: the closest one that does.
  function which(m, p) {
    const k = p?.times.length ? Reel.near(p.times, Math.max(m.start_ms, m.at_ms - 1000)) : -1;
    if (k < 0 || Math.abs(p.times[k] - m.at_ms) > 4000) return -1;
    return !p.plain?.includes(k) ? k : [1, -1, 2, -2, 3, -3, 4, -4].map((d) => k + d).find((n) => p.times[n] >= m.start_ms && p.times[n] <= m.end_ms && !p.plain.includes(n)) ?? k;
  }
  // The time of the sharp picture: moved only where the usual one shows nothing.
  const clear = (m, p) => { const k = which(m, p), usual = which(m, p && { ...p, plain: null }); return k === usual ? undefined : p.times[k]; };
  // When it is, as its picture: a second before the moment, or where that one shows nothing.
  const face = (m, p) => Math.round(Math.max(m.start_ms, clear(m, p) ?? m.at_ms - 1000));
  // The picture Discord shows of a piece of the game before it's played: that of the
  // highlight in it, or the first one of the piece where there's none.
  function cover({ moments, pictures: p }, from, to) {
    return (moments || []).filter((m) => m.watch && m.at_ms >= from && m.at_ms <= to).map((m) => face(m, p)).find((t) => t >= from && t < to) ?? Math.round(from);
  }
  // The same picture from the small ones, if the app has made them: there at
  // once, and no video to open. False if they have none of it.
  function tile(host, m, p) {
    const k = which(m, p); if (k < 0) return false;
    const e = document.createElement("u"), rows = Math.ceil(p.times.length / p.cols), at = (n, of) => (of > 1 ? (n / (of - 1)) * 100 : 0);
    // It fills its box like the video does, in the recording's own shape.
    e.style.cssText = `--sa: ${p.w / p.h}; background: url("${fileSrc(p.sheet)}") ${at(k % p.cols, p.cols)}% ${at(Math.floor(k / p.cols), rows)}% / ${p.cols * 100}% ${rows * 100}%`;
    host.append(e); return true;
  }
  return { letGo, taken, unsaved, stands, sign, way, together, top, own, nights, mine, off, latest, every, find, leaving, idOf, round, roundName, piece, pieces, intro, won, show, view, forget, fresh, pictures, frame, still, hover, tile, clear, face, cover };
})();
if (typeof module !== "undefined") module.exports = { BestMoments };
