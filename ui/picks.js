"use strict";
// What a highlight has wherever it shows: its star, its sound, its buttons, its thumbs.
// What plays it is in one.js.
const Picks = (() => {
  const MAX = 60e3; // a Discord clip, as in the clip tool
  const STAR = '<svg class="star" viewBox="0 0 24 24" aria-hidden="true"><path d="M12 1.5l3.2 7 7.6.9-5.6 5.2 1.5 7.5L12 18.3l-6.7 3.8 1.5-7.5L1.2 9.4l7.6-.9z" fill="currentColor"/></svg>';
  const BEST = `<span class="rare" title="Highlight of the match">${STAR}</span>`;
  // The highlight of the match: only a truly rare one, and not one you gave a
  // thumbs down. Most games have none.
  const best = (list) => list?.find((x) => x.star && !(x.vote < 0)) || null;
  // The whole of it is on disk, in as many pieces of the recording as it runs over.
  const there = (m, chunks) => !!m.watch && (chunks || []).some((c) => c.exists && c.start_ms < m.end_ms && c.end_ms > m.start_ms);
  function none(view) {
    // A game without one says nothing about it: the feed just comes first.
    const t = view.live ? "Highlights show up here when the game is over." : view.reading ? "Highlights show up here once this game's stats are ready." : "";
    return t && `<p class="pk-none">${t}</p>`;
  }

  // ---- its sound: only the game, or with comms and your mic ----
  const voices = new Map(), key = (id, at) => `${id}:${at}`; // the ones with more, until the app closes
  const how = (id, at) => voices.get(key(id, at)) || "game";
  // Were they recorded separately there, in every piece it runs over?
  const under = (m, chunks) => (chunks || []).filter((c) => c.exists !== false && c.start_ms < m.end_ms && c.end_ms > m.start_ms);
  const apart = (m, chunks) => { const l = under(m, chunks); return l.every((c) => c.tracks?.length) && l.some((c) => c.tracks.some(([k]) => k !== "game")); };
  // Or as one sound, with friends and music in it?
  const whole = (m, chunks) => under(m, chunks).some((c) => c.whole_sound);
  // What there is to choose from for it: its tracks, or all of it as `one` sound. null: nothing.
  const sounds = (m, chunks) => { const u = under(m, chunks); return apart(m, chunks) ? { have: TRACKS.map(([k]) => k).filter((k) => u.some((c) => c.tracks.some(([t]) => t === k))), one: false } : whole(m, chunks) ? { have: [], one: true } : null; };
  const switched = (m, chunks) => (apart(m, chunks) ? ["Voice chat", [["other", "Your friends' voices"], ["mic", "your mic"]].filter(([k]) => under(m, chunks).some((c) => c.tracks.some(([t]) => t === k))).map(([, w]) => w).join(" and ").replace(/^y/, "Y")] : whole(m, chunks) ? [WHOLE, "Plays the game, Discord and music here and in the clip. If it's off, there's no sound"] : null);
  // The replay sounds like the picked highlight from its start until the game
  // goes on without it. With the clip tool open it sounds like the clip. No
  // sound picked under the replay (`quiet`) is for all of that game.
  const now = (r) => (r.quiet ? "none" : r.pick?.hear ? how(r.view.session.id, r.pick.at) : null);
  const hear = (r) => Sound.as(r.clip ? r.clip.as ?? null : now(r));
  // The Sound button, used while a highlight plays or in the clip tool.
  const byHand = (r, yes) => { const none = Sound.mode() === "none"; if (r?.clip) r.clip.as = Sound.mode(); if (r && !(none && r.clip)) r.quiet = none; if (none || !r?.pick?.hear) return; voices.set(key(r.view.session.id, r.pick.at), !yes ? "game" : Sound.mode() === "comms" ? "comms" : "all"); };

  // ---- saving one: here and on the Highlights page ----
  const cut = (m, dc = true) => ({ in: Math.round(m.start_ms), out: Math.round(dc ? Math.min(m.end_ms, m.start_ms + MAX) : m.end_ms) });
  // The game's own show around it, if you want that: your team's intro first, and
  // the celebration of a game you won last. One choice for every clip.
  const ROOM = 66e3; // for Discord, all of it together: with more the picture breaks up (`FULL_HD_MIN_BITRATE` in clip.rs)
  const wanted = () => { try { return localStorage.getItem("fr.clipShow") === "1"; } catch { return false; } };
  const short = (c) => c.out - c.in <= MAX + 50; // one for Discord
  function around(view, c, dc = short(c)) {
    // The celebration can start in the clip itself: that part of it is in there anyway.
    const { before, after, out } = BestMoments.show(view, c.in, c.out), long = (x, from) => (x ? x[1] - Math.max(x[0], from) : 0), more = long(after, c.out) + out - c.out, room = dc ? ROOM - (c.out - c.in) : Infinity;
    const ends = !!after && after[1] > c.out; if (!before && !ends) return null; // one of them alone is worth having too: of an older game the other's video can be gone
    const intro = long(before, 0), fits = intro <= room, both = !!after && intro + more <= room, on = both && ends; // on: some of it comes after the clip
    return { before: fits ? before : null, after: both ? after : fits && after?.[0] < c.out ? [after[0], c.out] : null, out: both ? out : c.out, ms: (fits ? intro : 0) + (both ? more : 0), ok: on || (!!before && fits), says: !before ? (on ? "Outro" : "No room for outro") : !fits ? "No room for intro" : on ? "Intro and outro" : "Intro", why: !before && on ? "Your team celebrating the win, after the clip" : !fits ? "Too long for Discord with the intro: it would look blurry. Make the clip a little shorter, or save it as a file." : after && !both ? "Your team's intro from the start of the match, before the clip. The celebration doesn't fit in a Discord clip as well, but a file gets both." : "Your team's intro from the start of the match, before the clip" + (on ? ", and your team celebrating the win after it" : "") };
  }
  // What goes in, for the app and for how big it gets.
  const added = (view, c, dc) => { const x = wanted() ? around(view, c, dc) : null; return { before: x?.before || null, after: x?.after || null, out: x?.out ?? c.out, ms: x?.ms || 0 }; };
  // sw: as the switch of the highlight player, for the clip tool.
  const showBox = (sw = "") => `<label class="with-show" ${sw && 'id="clip-show-box"'} hidden><input type="checkbox" ${sw && 'role="switch" class="se-sw" '}data-intro><span></span></label>`;
  // Why a game has none, for the clip tool. "": not looked at yet, or not ours to say.
  const without = ({ session: { stage } }, c) => { const i = BestMoments.intro(stage, c.in); return !stage ? "" : i && i.flash_ms > c.in && i.from_ms < c.out ? "The intro is in your clip" : "Your team's intro wasn't recorded"; };
  // `clip`: the piece it's for, now, for Discord or not.
  // tool: the clip tool, which also says it when there is none.
  function wireShow(root, view, clip, tool = false) {
    const b = $("[data-intro]", root); if (!b) return;
    b._add = (dc) => added(view, clip(dc), dc);
    b._say = () => { const d = around(view, clip()), f = d && !d.ok ? around(view, clip(false), false) : null, x = (f?.ok ? { ...f, says: f.says + " (file only)", why: d.why } : d) || (tool && without(view, clip()) ? { says: without(view, clip()), why: "" } : null), l = b.parentElement; l.hidden = !x || !!$("[data-save]", root)?.hidden; if (!x) return; b.disabled = !x.ok; b.checked = wanted() && !!x.ok; l.title = x.ok ? `You'll only see it when you copy or save the clip. ${x.why}` : x.why; $("span", l).textContent = x.says; };
    b.onclick = (e) => { if (e.detail) b.blur(); }; // with the mouse: Space goes back to playing the video
    b.onchange = () => { try { localStorage.setItem("fr.clipShow", b.checked ? "1" : "0"); } catch {} saving(); if (Clipper.on()) Clipper.settle(); };
    b._say();
  }
  const THUMB = '<svg viewBox="0 0 24 24" width="19" height="19" aria-hidden="true"><path d="M2 10.500h4.200V21H2zM8.200 21V10.200l4-7.700c1.700 0 2.900 1.200 2.900 2.800 0 1.300-.4 2.700-.8 3.900H20c1.400 0 2.400 1.300 2.100 2.600l-1.700 7.200c-.3 1.200-1.300 2-2.500 2z" fill="currentColor"/></svg>';
  // What you think of it: for one that is picked.
  const thumbs = (id, m, more = "") => `<div class="mk" data-mk="${esc(key(id, m.at_ms))}"><span class="mk-t">Good one?</span><button data-vote="1" aria-pressed="${m.vote > 0}" title="A good highlight. It goes in your feedback file, and nothing else changes" aria-label="A good highlight">${THUMB}</button><button data-vote="-1" aria-pressed="${m.vote < 0}" title="Not a good highlight. You'll only see it in its own game from now on" aria-label="Not a good highlight">${THUMB}</button>${more}</div>`;
  // Unsaved, its video goes for good: the rest of the game's went already, and
  // no other saved one plays in the same piece.
  const last = (view, m) => !!view?.session.footage_deleted && under(m, view.chunks).some((c) => !(view.moments || []).some((x) => x.saved && x.at_ms !== m.at_ms && under(x, [c]).length));
  // The question before something saved goes. gone: for good, not only off the page Saved.
  const offHtml = (what, name, says, gone) => `<h2 id="ask-t">${gone ? `Delete this ${what} for good?` : `Remove this ${what} from Saved?`}</h2><p>${name}</p><p>${says}</p><p>You can undo it for ${UNDO} seconds${gone ? ", then it's gone for good" : ""}.</p><div class="ask-btns"><button class="btn primary" value="yes">${gone ? "Delete" : "Remove"}</button><button class="btn ghost" value="" autofocus>Cancel</button></div>`;
  const lastHtml = (name) => offHtml("highlight", name, "The rest of that game's video is already deleted. This part was only kept because you saved the highlight, so it will be deleted too.", true);
  const askLast = async (m) => (await ask(lastHtml(`<b>${esc(m.title)}</b>`))) === "yes";
  // The same one wherever the pages have it.
  const every = (id, m) => [m, ...(state.sessions || []).filter((s) => s.id === id).flatMap((s) => s.moments || []), ...(state.report?.view.session.id === id ? state.report.view.moments || [] : [])].filter((x) => x.at_ms === m.at_ms);
  // Saved or not, and its thumb: at once on the page, and back if the app can't.
  // Taken off the saved ones it is so on the page at once, and for the app only when Undo is
  // gone: its video can go with that, and this way nothing has to be brought back.
  async function letGo(id, m, after) {
    const off = BestMoments.letGo, k = id + ":" + m.at_ms, mine = {}; off.set(k, mine); Showcase.dot();
    const back = await undone("No longer saved"); if (off.get(k) !== mine) return; // saved again meanwhile
    if (back) { await tell(id, m, { saved: true }, null, true); after?.(); return; }
    try { await invoke("mark_moment", { id, atMs: m.at_ms, saved: false, vote: every(id, m).at(-1).vote || 0 }); off.delete(k); every(id, m).forEach((x) => (x.by_app = false)); }
    catch (e) { off.delete(k); every(id, m).forEach((x) => (x.saved = true)); $$(`[data-sv="${CSS.escape(key(id, m.at_ms))}"]`).forEach((b) => paint(b, true)); paintGoing(); after?.(); toast(esc(e)); }
  }
  async function tell(id, m, to, after, quiet) {
    const was = { saved: !!m.saved, vote: m.vote || 0 }, now = { ...was, ...to }, all = every(id, m), mine = now.saved && !was.saved && !quiet, app = m.by_app; // Undo leaves it whose it was
    const put = (v) => {
      all.forEach((x) => Object.assign(x, v));
      $$(`[data-mk="${CSS.escape(key(id, m.at_ms))}"]`).forEach((el) => { $$("[data-vote]", el).forEach((b) => b.setAttribute("aria-pressed", v.vote === Number(b.dataset.vote))); });
      $$(`[data-sv="${CSS.escape(key(id, m.at_ms))}"]`).forEach((b) => paint(b, v.saved));
    };
    put(now); paintGoing(); const k = id + ":" + m.at_ms;
    if (was.saved && !now.saved) { letGo(id, m, after); return true; }
    if (now.saved) BestMoments.letGo.delete(k); if (mine) all.forEach((x) => (x.by_app = false));
    try { await invoke("mark_moment", { id, atMs: m.at_ms, ...now, saved: now.saved || BestMoments.letGo.has(k), mine }); } catch (e) { put({ ...was, by_app: app }); paintGoing(); toast(esc(e)); return false; }
    if (now.saved !== was.saved && !quiet) toast(BestMoments.together() ? "Saved. You'll find it under Saved." : "Saved. You'll find it in Highlights, under Saved.");
    else if (now.vote !== was.vote && !quiet && !$("#toast:not([hidden]) #undo")) toast(now.vote > 0 ? "Marked as a good one." : !now.vote ? "Rating removed." : now.saved ? "Marked as not a good one." : "Got it. From now on you'll only see this one in its own game.");
    Showcase.dot(); return true;
  }
  async function save(id, m, view, after) {
    if (m.saved && last(view, m) && !(await askLast(m))) return false;
    return tell(id, m, { saved: !m.saved }, after);
  }
  // From the page Saved, where it was asked already.
  const off = (x, after) => { tell(x.s.id, x.m, { saved: false }, after); after?.(); };
  // The same as a button, where the clip itself is a picture. The bookmark means saved on every
  // page: an outline before, filled once it is.
  const SAVE = ["Save", "Keep this highlight. Showcase won't delete it to free up space"], SAVED = ["Saved", "Saved. Click to unsave it"];
  const face = (on) => ICON.mark + (on ? SAVED : SAVE)[0];
  const saveBtn = (id, m, cls = "") => `<button class="btn sv ${cls}" data-sv="${esc(key(id, m.at_ms))}" aria-pressed="${!!m.saved}" title="${(m.saved ? SAVED : SAVE)[1]}">${face(m.saved)}</button>`;
  const paint = (b, on) => { b.setAttribute("aria-pressed", on); b.innerHTML = face(on); b.title = (on ? SAVED : SAVE)[1]; };
  // On the page Saved all of it is saved: the bookmark only says so, and the X takes it off.
  const savedMark = (k, what) => `<span class="hs-mark" role="img" aria-label="Saved">${ICON.mark}</span><button class="hs-x" data-rm="${esc(k)}" title="Remove from Saved" aria-label="Remove this ${what} from Saved">✕</button>`;
  function wireSave(b, x, after) {
    b.onclick = async (e) => {
      e.stopPropagation();
      // Its video could go with it only where the game's went already.
      const view = x.m.saved && x.s.footage_deleted ? await BestMoments.view(x.s) : null;
      if (await save(x.s.id, x.m, view, after)) after?.();
    };
  }
  function wireMarks(root, id, m, view) {
    wireShow(root, view, (dc) => cut(m, dc));
    $$("[data-vote]", root).forEach((b) => (b.onclick = () => tell(id, m, { vote: m.vote === Number(b.dataset.vote) ? 0 : Number(b.dataset.vote) })));
  }
  // Your own name for it; without one it has the app's again.
  async function rename(id, m, name) {
    try { await invoke("name_moment", { id, atMs: m.at_ms, name }); } catch (e) { toast(esc(e)); return false; }
    if (name) every(id, m).forEach((x) => Object.assign(x, { title: name })); else await loadGames();
    return true;
  }

  // trim: "stop", the second one is only there to cancel, as Trim is somewhere else.
  const buttons = (id, m) => `<span class="cp"><button class="btn primary" data-save="${esc(id)}" data-from="${m.start_ms}" data-to="${m.end_ms}" data-at="${m.at_ms}"></button><button class="btn" hidden>Stop</button>${sizeBtn()}</span>`;
  // ---- how big the file gets: right at the button that makes it, the same in every place ----
  const sizeBtn = () => `<button class="btn primary cp-v" data-size aria-haspopup="menu" title="Copy it, or save it as a file" aria-label="Copy it, or save it as a file"><svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true"><path d="m6 9.500 6 6 6-6" fill="none" stroke="currentColor" stroke-width="2.600"/></svg></button>`;
  // words: what the file gets, for Discord or not. run: makes it. long: too long for Discord now?
  function wireSize(root, words, run, long = () => false) {
    const b = $("[data-size]", root); if (!b) return;
    b.onclick = (e) => { e.stopPropagation(); const no = long(); Menu.open(b, [{ k: "1", label: COPY, small: no ? "1 minute at most" : words(true), off: no, act: () => run(true) }, { k: "0", label: FILE, small: words(false), act: () => run(false) }], !e.detail); };
  }
  // What the button that makes one is called, wherever it stands.
  const COPY = "Copy for Discord", FILE = "Export";
  // The montage's (montage.js): the same.
  const FILM = "montage", filmButtons = () => `<span class="cp"><button class="btn primary" data-save="${FILM}" data-from="0" data-to="0"></button><button class="btn" hidden>Stop</button>${sizeBtn()}</span>`;
  const own = (b) => { const x = state.clipping; return !!x && !x.tool && x.id === b.dataset.save && x.clip?.in === Math.round(Number(b.dataset.from)); };
  // Also called by the clip tool as a clip is being made.
  function saving() {
    const x = state.clipping;
    for (const go of $$("[data-save]")) {
      const mine = own(go), stop = go.nextElementSibling;
      go.disabled = !!x; go.textContent = mine ? Clipper.making(x) : x ? "Making another clip" : COPY;
      stop.hidden = !mine; stop.disabled = !!x?.stopping;
    }
    $$("[data-size]").forEach((b) => (b.disabled = !!x)); $$("[data-intro]").forEach((b) => b._say?.());
  }
  // film: gives what makes the montage, for Discord or not, and it's that one's button. Comes back with what makes one: for Discord or not.
  function wire(root, film) {
    const go = $("[data-save]", root); if (!go) return;
    const run = async (dc) => {
      if (state.clipping) return;
      if (film) return montage(film, dc);
      const c = cut({ start_ms: Number(go.dataset.from), end_ms: Number(go.dataset.to) }, dc);
      await send(go.dataset.save, c, dc, $("[data-intro]", root)?._add?.(dc), Sound.levels(), Sound.mode() === "all"); // as they are at the click
    };
    go.onclick = () => run(true);
    go.nextElementSibling.onclick = () => { if (own(go)) { state.clipping.stopping = true; saving(); invoke("cancel_clip").catch(() => {}); } };
    saving(); return run;
  }
  async function send(id, c, dc, { before, after, out = c.out } = {}, levels, everything) {
    state.clipping = { id, p: 0, clip: c }; saving();
    try { await invoke("make_clip", { id, fromMs: c.in, toMs: out, before, after, discord: dc, levels, everything, cover: dc && before ? BestMoments.cover(await BestMoments.view({ id }), c.in, c.out) : null }); }
    catch (e) { state.clipping = null; saving(); toast(esc(e)); }
  }
  // From its card, with the sound it has on its page.
  async function make({ s, m }, dc) {
    if (state.clipping) return; const view = await BestMoments.view(s), c = cut(m, dc), as = how(s.id, m.at_ms);
    if (!there(m, view.chunks)) { toast("This video is no longer available."); return; }
    toast(dc ? "Making your clip. We'll tell you when you can paste it." : "Making your clip."); await send(s.id, c, dc, added(view, c, dc), Sound.levelsAs(as), as === "all");
  }

  async function montage(plan, dc) {
    const mine = (state.clipping = { id: FILM, p: 0, clip: { in: 0 } }); saving();
    try {
      const film = await plan(); if (mine.stopping) { state.clipping = null; return saving(); }
      await film(dc);
      if (state.clipping?.stopping) invoke("cancel_clip").catch(() => {}); // pressed before the app had started on it
    } catch (e) { state.clipping = null; saving(); toast(esc(e)); }
  }

  return { STAR, BEST, best, there, none, how, now, apart, under, sounds, last, hear, byHand, cut, around, added, showBox, wireShow, buttons, sizeBtn, wireSize, filmButtons, thumbs, wireMarks, save, make, COPY, FILE, key, face, paint, saveBtn, savedMark, wireSave, offHtml, lastHtml, off, rename, saving, wire };
})();
if (typeof module !== "undefined") module.exports = { Picks };
