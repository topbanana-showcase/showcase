"use strict";
// One game, told the same way on every page: its name plate in the map's
// colour, how far it went, its rank score. And the top of the game's own page.
const Game = (() => {
  // s, here and below: a game of the list, or a report with what the app says
  // of its numbers (`of`): both have `Shown` of progress.rs in them.
  const of = (view) => ({ ...view.session, ...view.shown, reading: view.reading });
  const ROUNDS = ["Round 1", "Round 2", "Final"];
  // The last round it got to, also when the recording began after round 1.
  const last = (s) => ROUNDS[Math.max(1, Math.min(3, s.by_round?.length ?? s.matches?.length ?? s.matches)) - 1];
  // How far a game went, in the words of the Progress page. An end nobody saw is no way out.
  function went(s) {
    if (s.result === "victory" || s.ranked?.placement === 1) return { t: "Won", c: "won" };
    if (!s.tournament) return { t: s.result === "out" ? "Lost" : "Played", c: "low" };
    const t = last(s);
    return s.result === "out" || s.ranked?.placement ? { t, c: t === "Round 1" ? "low" : "mid" } : { t: "Played", c: "low" };
  }
  // One of your numbers: "–" when nobody knows it, "14?" when the report isn't
  // sure of it. keys: what it is made of; i: the round, else the whole game.
  const unsure = (s, keys, i) => (i == null ? (s.unsure || []).flat() : s.unsure?.[i] || []).some((k) => keys.includes(k));
  const num = (v, s, keys = [], i) => (s.reading ? "…" : s.unread || v == null ? "–" : unsure(s, keys, i) ? `<span class="unsure" title="Not sure: the scoreboard says something else, or part of the round wasn't recorded. Click to see where">${v}?</span>` : v);
  const flag = (s, live) => { const w = live ? { t: "Playing", c: "live" } : went(s); return `<span class="gm-res ${w.c}"${!live && s.ranked?.placement ? ` title="${placeLabel(s.ranked.placement)}"` : ""}>${w.t}</span>`; };
  const nameOf = (s) => (s.map ? mapLook(s.map, s.id).title : "Unknown map");
  const plate = (s, tag = "b") => `<div class="gm-map" style="${esc(mapVars(mapLook(s.map, s.id)))}"><${tag} class="mapname">${esc(nameOf(s))}</${tag}></div>`;
  // A long map name gets smaller until it fits its plate.
  function fit(el) {
    // All reset, then all measured, then all set: one layout, not one a name.
    const go = () => {
      const all = $$(".gm-map", el).map((m) => [m, m.lastElementChild]);
      all.forEach(([, b]) => { b.style.fontSize = ""; });
      const size = all.map(([m, b]) => {
        const c = getComputedStyle(m), room = m.clientWidth - parseFloat(c.paddingLeft) - parseFloat(c.paddingRight);
        return b.scrollWidth > room && room > 0 ? Math.floor(parseFloat(getComputedStyle(b).fontSize) * room / b.scrollWidth) + "px" : "";
      });
      all.forEach(([, b], i) => { if (size[i]) b.style.fontSize = size[i]; });
    };
    go(); document.fonts.ready.then(go);
  }
  // The rank points it brought. Readings that don't add up are no number.
  const rs = (s) => (s.points != null ? `${signed(s.points)} RS` : s.ranked?.total != null ? "–" : "");
  const rsWhy = (s) => (s.points != null ? rsTip(s.ranked) : s.ranked?.total == null ? "" : s.ranked.check === "conflict" ? "Not sure: the score before and after doesn't add up" : "Not sure: the performance bonus wasn't read");
  // What the seed was worth: only when it was read off the card before a round.
  const seeded = (s) => (!s.ranked?.seed ? "" : `Seeded ${ordinal(s.ranked.seed)}${s.place ? `, finished ${placeShort(s.place)}` : ""}`);
  // Where something happened: "Round 2 at 13:50", or "At 9:20" in a game of one round.
  const where = (s, m) => `${BestMoments.roundName(s, m)} at ${clock(m.at_ms - s.started_ms)}`.replace(/^ a/, "A");

  const TABS = [["replay", "Replay"], ["stats", "Stats"]];
  // What the owner has to know before trusting the page.
  function warnings(view) {
    const s = view.session, line = (html) => `<p class="gm-warn">${html}</p>`;
    return ((view.reading || view.reading_again) && !view.live ? `<p class="gm-note"><span class="read-how reading-tag" data-id="${esc(s.id)}" data-again="${view.reading_again ? 1 : 0}">${readingHow(s.id, view.reading_again)}</span>${view.reading && readingPct(s.id) === null ? `<button class="btn small" id="read-next">Do this one first</button>` : ""}</p>` : "")
      + (s.read_problem ? line(esc(s.read_problem)) : "")
      + (s.unread_parts?.length ? line(`<b>Part of the video couldn't be read:</b> ${esc(s.unread_parts.join(", "))}. What was already known there was kept.`) : "")
      + (s.hud_problem ? line(`<b>Health bar never seen.</b> ${esc(s.hud_problem)}`) : "");
  }
  function top(s, live, buttons = "") {
    const w = when(s.started_ms), up = (s.points ?? -1) >= 0 ? "up" : "";
    const score = !s.ranked ? "" : live ? (s.points == null ? "" : `<span class="gm-rs ${up}">${rs(s)}</span>`) : `<button class="rs-edit gm-rs ${up}" id="rs-edit" title="${[rsWhy(s), "Click to change it"].filter(Boolean).join(". ")}">${{ "": "Add RS", "–": "– RS" }[rs(s)] ?? rs(s)}</button>`;
    return `<div class="gm-top">${Back.link()}${plate(s, "h1")}${flag(s, live)}${score}<span class="gm-meta">${modeOnly(s)} · ${w.day}, ${w.time}${!live && seeded(s) ? ` · ${seeded(s)}` : ""}</span><span class="spacer"></span>${buttons}</div>`;
  }
  function head(view, tab) {
    const s = of(view), kept = !!s.kept, video = !view.live && !s.footage_deleted && view.chunks.some((c) => c.exists);
    const buttons = video ? `<button class="btn keep-btn ${kept ? "on" : ""}" id="keep-btn" aria-pressed="${kept}" title="${kept ? KEPT_TIP : KEEP_TIP}">${kept ? "Kept" : "Keep game"}</button><button class="btn export-btn" id="export-btn" data-id="${esc(s.id)}" title="Saves the whole game as one video, with the sound picked under the replay">${exportLabel(s.id)}</button>` : "";
    return `<div class="report-head gm-head">${top(s, view.live, buttons)}${s.ranked && !view.live ? rsEditor(s) : ""}
      <div class="gm-bar"><div class="tabs" role="tablist">${TABS.map(([k, l]) => `<button class="tab ${tab === k ? "active" : ""}" role="tab" aria-selected="${tab === k}" data-tab="${k}">${l}</button>`).join("")}<span class="tab-ind"></span></div><span class="spacer"></span><div id="gm-rounds"></div></div>${warnings(view)}</div>`;
  }
  return { of, last, went, num, flag, nameOf, plate, fit, rs, rsWhy, seeded, where, head };
})();
if (typeof module !== "undefined") module.exports = { Game };
