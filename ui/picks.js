"use strict";
// A game's highlights, beside its replay: a list to pick from. A click plays
// that one in the replay's own player, from its start to its end.
const Picks = (() => {
  const MAX = 60e3; // a Discord clip, as in the clip tool
  const STAR = '<svg class="star" viewBox="0 0 24 24" aria-hidden="true"><path d="M12 1.5l3.2 7 7.6.9-5.6 5.2 1.5 7.5L12 18.3l-6.7 3.8 1.5-7.5L1.2 9.4l7.6-.9z" fill="currentColor"/></svg>';
  // The highlight of the match: only a truly rare one, and not one you gave a
  // thumbs down. Most games have none.
  const best = (list) => list?.find((x) => x.star && !(x.vote < 0)) || null;
  // The whole of it is on disk, in as many pieces of the recording as it runs over.
  const there = (m, chunks) => !!m.watch && (chunks || []).some((c) => c.exists && c.start_ms < m.end_ms && c.end_ms > m.start_ms);
  // The best one first, the others as they happened. Of one round, if one is picked.
  function order(list, round = -1) {
    const top = best(list), of = (list || []).filter((m) => round < 0 || m.round === round);
    return [...of.filter((m) => m === top), ...of.filter((m) => m !== top).sort((a, b) => a.at_ms - b.at_ms)];
  }
  function none(view) {
    if (view.live) return "Highlights show up here when the game is over.";
    if (view.reading) return "Highlights show up here once this game is read.";
    return view.moments?.length ? "No highlights in this round." : "No highlights in this game.";
  }

  // ---- its sound: only the game, or with comms and your mic ----
  const voices = new Set(), key = (id, at) => `${id}:${at}`; // with comms, until the app closes
  const how = (id, at) => (voices.has(key(id, at)) ? "all" : "game");
  // Were they recorded separately there, in every piece it runs over?
  const under = (m, chunks) => (chunks || []).filter((c) => c.exists !== false && c.start_ms < m.end_ms && c.end_ms > m.start_ms);
  const apart = (m, chunks) => { const l = under(m, chunks); return l.every((c) => c.tracks?.length) && l.some((c) => c.tracks.some(([k]) => k !== "game")); };
  // Or as one sound, with friends and music in it?
  const whole = (m, chunks) => under(m, chunks).some((c) => c.whole_sound);
  // The switch for it: its name, and what it does. None: nothing to choose.
  const switched = (m, chunks) => (apart(m, chunks) ? ["Comms", "Hear your friends and your mic too, here and in the clip"] : whole(m, chunks) ? [WHOLE, "Here and in the clip: the game, Discord and music. Off, there is no sound"] : null);
  // The replay sounds like the picked highlight from its start until the game
  // goes on without it. With the clip tool open it sounds like the clip. No
  // sound picked under the replay (`quiet`) is for all of that game.
  const now = (r) => (r.quiet ? "none" : r.pick?.hear ? how(r.view.session.id, r.pick.at) : null);
  const hear = (r) => Sound.as(r.clip ? r.clip.as ?? null : now(r));
  // The replay's own sound choice, used while a highlight plays or in the clip tool.
  const byHand = (r, yes) => { const none = Sound.mode() === "none"; if (r?.clip) r.clip.as = Sound.mode(); if (r && !(none && r.clip)) r.quiet = none; if (none || !r?.pick?.hear) return; const k = key(r.view.session.id, r.pick.at); yes ? voices.add(k) : voices.delete(k); const b = $("[data-comms]"); if (b) b.checked = yes; };

  // ---- saving one: here and on the Highlights page ----
  const discord = () => { try { return localStorage.getItem("fr.clipDiscord") !== "0"; } catch { return true; } };
  const cut = (m, dc = discord()) => ({ in: Math.round(m.start_ms), out: Math.round(dc ? Math.min(m.end_ms, m.start_ms + MAX) : m.end_ms) });
  // The game's own show around it, if you want that: your team's intro first, and
  // the celebration of a game you won last. One choice for every clip.
  const ROOM = 66e3; // for Discord, all of it together: with more the picture breaks up (`FULL_HD_MIN_BITRATE` in clip.rs)
  const wanted = () => { try { return localStorage.getItem("fr.clipShow") === "1"; } catch { return false; } };
  function around(view, c, dc = discord()) {
    // The celebration can start in the clip itself: that part of it is in there anyway.
    const { before, after, out } = BestMoments.show(view, c.in, c.out), long = (x, from) => (x ? x[1] - Math.max(x[0], from) : 0), more = long(after, c.out) + out - c.out, room = dc ? ROOM - (c.out - c.in) : Infinity;
    if (!before) return null;
    const intro = long(before, 0), fits = intro <= room, both = !!after && intro + more <= room;
    return { before: fits ? before : null, after: both ? after : fits && after?.[0] < c.out ? [after[0], c.out] : null, out: both ? out : c.out, ms: (fits ? intro : 0) + (both ? more : 0), says: !fits ? "No room for intro" : both ? "Intro and outro" : "Team intro", why: !fits ? "With the intro, a Discord clip this long would look bad. Make it a little shorter, or save it in full quality." : after && !both ? "The celebration doesn't fit in a Discord clip this long." : "The game's own show of your team before the clip" + (both ? ", and your team celebrating the win after it" : "") };
  }
  // What goes in, for the app and for how big it gets.
  const added = (view, c, dc) => { const x = wanted() ? around(view, c, dc) : null; return { before: x?.before || null, after: x?.after || null, out: x?.out ?? c.out, ms: x?.ms || 0 }; };
  const showBox = () => `<label class="with-show" hidden><input type="checkbox" data-intro><span></span></label>`;
  // `clip`: the piece it's for, now.
  function wireShow(root, view, clip) {
    const b = $("[data-intro]", root); if (!b) return;
    b._add = () => added(view, clip());
    b._say = () => { const x = around(view, clip()), l = b.parentElement; l.hidden = !x || !!$("[data-save]", root)?.hidden; if (!x) return; b.disabled = !x.before; b.checked = wanted() && !!x.before; l.title = x.why; $("span", l).textContent = x.says; };
    b.onclick = (e) => { if (e.detail) b.blur(); }; // with the mouse: Space goes back to playing the video
    b.onchange = () => { try { localStorage.setItem("fr.clipShow", b.checked ? "1" : "0"); } catch {} saving(); if (Clipper.on()) Clipper.settle(); };
    b._say();
  }
  const THUMB = '<svg viewBox="0 0 24 24" width="19" height="19" aria-hidden="true"><path d="M2 10.500h4.200V21H2zM8.200 21V10.200l4-7.700c1.700 0 2.900 1.200 2.900 2.800 0 1.300-.4 2.700-.8 3.900H20c1.400 0 2.400 1.300 2.100 2.600l-1.700 7.200c-.3 1.200-1.300 2-2.500 2z" fill="currentColor"/></svg>';
  // What you think of it: for one that is picked.
  const thumbs = (id, m, more = "") => `<div class="mk" data-mk="${esc(key(id, m.at_ms))}"><button data-vote="1" aria-pressed="${m.vote > 0}" title="Good one" aria-label="Good one">${THUMB}</button><button data-vote="-1" aria-pressed="${m.vote < 0}" title="Not a good one: only its own game shows it" aria-label="Not a good one">${THUMB}</button>${more}</div>`;
  // And whether it stays, in the list beside a replay.
  const marks = (id, m, chunks) => { const sw = switched(m, chunks); return `${showBox()}${thumbs(id, m, `${sw ? `<label title="${sw[1]}"><input type="checkbox" data-comms ${how(id, m.at_ms) === "all" ? "checked" : ""}>${sw[0]}</label>` : ""}<label title="Keeps it on the Highlights page, with its video"><input type="checkbox" data-keep-it ${m.saved ? "checked" : ""}>Save</label>`)}`; };
  // Unsaved, its video goes for good: the rest of the game's went already, and
  // no other saved one plays in the same piece.
  const last = (view, m) => !!view?.session.footage_deleted && under(m, view.chunks).some((c) => !(view.moments || []).some((x) => x.saved && x.at_ms !== m.at_ms && under(x, [c]).length));
  function askLast() {
    const el = document.createElement("dialog");
    el.className = "ask"; el.setAttribute("aria-labelledby", "ask-t");
    el.innerHTML = `<h2 id="ask-t">Delete this highlight's video?</h2><p>The rest of this game's video was already removed to make room. If you stop saving this highlight, its video is gone for good too.</p><div class="ask-btns"><button class="btn" value="yes">Delete the video</button><button class="btn ghost" value="" autofocus>Keep it</button></div>`;
    document.body.append(el);
    return new Promise((done) => { $$("button", el).forEach((b) => (b.onclick = () => el.close(b.value))); el.onclose = () => { el.remove(); done(el.returnValue === "yes"); }; el.showModal(); });
  }
  // The same one wherever the pages have it.
  const every = (id, m) => [m, ...(state.sessions || []).filter((s) => s.id === id).flatMap((s) => s.moments || []), ...(state.report?.view.session.id === id ? state.report.view.moments || [] : [])].filter((x) => x.at_ms === m.at_ms);
  // Saved or not, and its thumb: at once on the page, and back if the app can't.
  async function tell(id, m, to) {
    const was = { saved: !!m.saved, vote: m.vote || 0 }, now = { ...was, ...to }, all = every(id, m);
    const put = (v) => {
      all.forEach((x) => Object.assign(x, v));
      $$(`[data-mk="${CSS.escape(key(id, m.at_ms))}"]`).forEach((el) => { $$("[data-vote]", el).forEach((b) => b.setAttribute("aria-pressed", v.vote === Number(b.dataset.vote))); const box = $("[data-keep-it]", el); if (box) box.checked = v.saved; });
      $$(`[data-sv="${CSS.escape(key(id, m.at_ms))}"]`).forEach((b) => paint(b, v.saved));
    };
    put(now); paintGoing();
    try { await invoke("mark_moment", { id, atMs: m.at_ms, ...now }); } catch (e) { put(was); paintGoing(); toast(esc(e)); return false; }
    if (now.saved !== was.saved) toast(now.saved ? "Saved for good. You find it in Highlights, under Saved." : "No longer saved.");
    Showcase.dot(); return true;
  }
  async function save(id, m, view) {
    if (m.saved && last(view, m) && !(await askLast())) return false;
    return tell(id, m, { saved: !m.saved });
  }
  // The same as a button, where the clip itself is a picture.
  const SAVE = ["Save", "Keep this one for good"], SAVED = ["Saved", "Click to take it off"];
  const saveBtn = (id, m, cls = "") => `<button class="btn sv ${cls}" data-sv="${esc(key(id, m.at_ms))}" aria-pressed="${!!m.saved}" title="${(m.saved ? SAVED : SAVE)[1]}">${(m.saved ? SAVED : SAVE)[0]}</button>`;
  const paint = (b, on) => { b.setAttribute("aria-pressed", on); [b.textContent, b.title] = on ? SAVED : SAVE; };
  function wireSave(b, x, after) {
    b.onclick = async (e) => {
      e.stopPropagation();
      // Its video could go with it only where the game's went already.
      const view = x.m.saved && x.s.footage_deleted ? await BestMoments.view(x.s) : null;
      if (await save(x.s.id, x.m, view)) after?.();
    };
  }
  function wireMarks(root, id, m, heard, view) {
    wireShow(root, view, () => cut(m));
    const comms = $("[data-comms]", root); if (comms) comms.onchange = () => { const k = key(id, m.at_ms); comms.checked ? voices.add(k) : voices.delete(k); heard(); };
    $$("[data-vote]", root).forEach((b) => (b.onclick = () => tell(id, m, { vote: m.vote === Number(b.dataset.vote) ? 0 : Number(b.dataset.vote) })));
    const box = $("[data-keep-it]", root); if (box) box.onchange = () => { box.checked = !!m.saved; save(id, m, view); };
  }
  // Your own name for it; without one it has the app's again.
  async function rename(id, m, name) {
    try { await invoke("name_moment", { id, atMs: m.at_ms, name }); } catch (e) { toast(esc(e)); return false; }
    if (name) every(id, m).forEach((x) => Object.assign(x, { title: name })); else await loadGames();
    return true;
  }

  // trim: "stop", the second one is only there to cancel, as Trim is somewhere else.
  const buttons = (id, m, trim = "") => `<button class="btn primary" data-save="${esc(id)}" data-from="${m.start_ms}" data-to="${m.end_ms}" data-at="${m.at_ms}"></button><button class="btn" data-trim="${trim}"></button>`;
  // The montage's (ui/showcase.js): the same, with nothing to trim.
  const FILM = "montage", filmButtons = () => `<button class="btn" data-save="${FILM}" data-from="0" data-to="0"></button><button class="btn" data-trim="stop"></button>`;
  const own = (b) => { const x = state.clipping; return !!x && !x.tool && x.id === b.dataset.save && x.clip?.in === Math.round(Number(b.dataset.from)); };
  // Also called by the clip tool as a clip is being made.
  function saving() {
    const x = state.clipping;
    for (const go of $$("[data-save]")) {
      const mine = own(go), trim = go.nextElementSibling;
      go.disabled = !!x; go.textContent = mine ? Clipper.making(x) : x ? "Making another clip" : discord() ? "Copy for Discord" : "Save clip";
      // With the clip tool open there's one button to copy with: the clip's. In the list
      // it's only which highlight goes in it, if that is another one.
      const c = Clipper.on() && !mine && go.closest(".pk") ? state.report.clip : null, from = Number(go.dataset.from), to = Number(go.dataset.to);
      go.hidden = !!c; trim.hidden = trim.dataset.trim === "stop" ? !mine : !!c && c.in < to && c.out > from;
      trim.textContent = mine ? "Cancel" : c ? "Clip this one instead" : "Trim"; trim.disabled = !!x && (!mine || !!x.stopping);
    }
    $$("[data-intro]").forEach((b) => b._say?.());
  }
  // film: gives what the montage is made of, and it's that one's button.
  function wire(root, trim, film) {
    const go = $("[data-save]", root); if (!go) return;
    go.onclick = async () => {
      if (state.clipping) return;
      if (film) return montage(film);
      const id = go.dataset.save, c = cut({ start_ms: Number(go.dataset.from), end_ms: Number(go.dataset.to) }), { before, after, out = c.out } = $("[data-intro]", root)?._add?.() || {};
      state.clipping = { id, p: 0, clip: c }; saving();
      const as = go.closest(".pk") && state.report.quiet ? "none" : how(id, Number(go.dataset.at));
      try { await invoke("make_clip", { id, fromMs: c.in, toMs: out, before, after, discord: discord(), levels: Sound.levelsAs(as), everything: as === "all" }); }
      catch (e) { state.clipping = null; saving(); toast(esc(e)); }
    };
    go.nextElementSibling.onclick = () => {
      if (own(go)) { state.clipping.stopping = true; saving(); invoke("cancel_clip").catch(() => {}); } else trim();
    };
    saving();
  }

  async function montage(film) {
    const mine = (state.clipping = { id: FILM, p: 0, clip: { in: 0 } }); saving();
    try {
      const plan = await film(); if (mine.stopping) { state.clipping = null; return saving(); }
      await invoke("make_film", { plan, discord: discord() });
      if (state.clipping?.stopping) invoke("cancel_clip").catch(() => {}); // pressed before the app had started on it
    } catch (e) { state.clipping = null; saving(); toast(esc(e)); }
  }

  // ---- the list ----
  // `r.pick`: the one picked, `on` while it plays. At its end the video stops;
  // Play goes on with the game from there.
  function draw(host, r) {
    const { view } = r, s = view.session, list = order(view.moments, r.matchIdx), top = best(view.moments), art = esc(mapVars(mapLook(s.map, s.id)));
    if (r.pick && !list.some((m) => m.at_ms === r.pick.at)) { r.pick = null; hear(r); }
    const row = (m) => {
      const on = r.pick?.at === m.at_ms, ok = there(m, view.chunks);
      return `<div class="pk ${m === top ? "best" : ""} ${on ? "on" : ""}" data-at="${m.at_ms}"><button class="pk-go" aria-pressed="${on}" ${ok ? "" : "disabled"} title="${ok ? "Play it" : "The video of this one isn't there anymore"}"><i style="${art}"></i><span>${m === top ? `<em>${STAR}Highlight of the match</em>` : ""}<b>${esc(r.names?.[m.at_ms] || m.title)}</b><small>${esc(Game.where(s, m))}</small></span></button>${on && ok ? `<div class="pk-more"><i class="pk-bar"><i></i></i>${m.detail ? `<p>${esc(m.detail)}</p>` : ""}${view.live ? "" : `${marks(s.id, m, view.chunks)}<div>${buttons(s.id, m)}</div>`}</div>` : ""}</div>`;
    };
    host.innerHTML = list.map(row).join("") || `<p class="pk-none">${none(view)}</p>`;
    $$(".pk", host).forEach((el) => {
      const m = list.find((x) => x.at_ms === Number(el.dataset.at)), i = $("i", el);
      if (!BestMoments.tile(i, m, view.pictures)) BestMoments.still(i, { s, m }, view.chunks, view.pictures);
      $(".pk-go", el).onclick = () => play(host, r, m);
      wire(el, () => { r.pick.hear = true; hear(r); Clipper.show(m.start_ms, m.end_ms); }); if ($(".mk", el)) wireMarks(el, s.id, m, () => { r.quiet = false; if (r.clip && r.pick?.hear) r.clip.as = now(r); hear(r); }, view);
    });
  }
  function play(host, r, m) {
    const y = host.scrollTop;
    r.pick = { at: m.at_ms, from: m.start_ms, to: m.end_ms, on: true, hear: true };
    // The clip tool stays as it is, and says so if the sound is another now. One
    // without sound stays without.
    if (r.clip) { if (r.clip.as !== "none") r.clip.as = now(r); Clipper.heard(); }
    hear(r); draw(host, r); host.scrollTop = y;
    $(`.pk[data-at="${m.at_ms}"]`, host)?.scrollIntoView({ block: "nearest" });
    footage.seek(m.start_ms, true);
  }
  // With the playhead. True when the picked one is over.
  function at(r, abs, busy) {
    const p = r.pick; if (!p || busy) return false;
    // The clip tool has its own start and end, and its own sound.
    if (r.clip) { if (p.on) { p.on = false; bar(0); } return false; }
    // Over, and the game goes on past it, or was moved elsewhere: its own sound again.
    if (!p.on) { if (p.hear && (abs > p.to + 400 || abs < p.from - 400)) { p.hear = false; hear(r); } return false; }
    // Somewhere else in the game by hand: just the game again.
    if (abs < p.from - 3000 || abs > p.to + 3000) { p.on = p.hear = false; hear(r); bar(0); return false; }
    bar(Math.max(0, Math.min(1, (abs - p.from) / (p.to - p.from))));
    if (abs < p.to) return false;
    p.on = false; return true;
  }
  const bar = (x) => { const b = $(".pk-bar i"); if (b) b.style.width = x * 100 + "%"; };
  return { STAR, best, there, order, none, how, now, apart, switched, last, hear, byHand, cut, added, showBox, wireShow, buttons, filmButtons, marks, thumbs, wireMarks, saveBtn, wireSave, rename, saving, wire, draw, play, at };
})();
if (typeof module !== "undefined") module.exports = { Picks };
