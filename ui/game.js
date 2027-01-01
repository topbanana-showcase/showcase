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
  const num = (v, s, keys = [], i) => (s.reading ? "…" : s.unread || v == null ? "–" : unsure(s, keys, i) ? `<span class="unsure" title="This might be off. Part of the round wasn't recorded after your last look at the scoreboard. Click to see where">${v}<sup>?</sup></span>` : v);
  const flag = (s, live) => { const w = live ? { t: "Playing", c: "live" } : went(s); return `<span class="gm-res ${w.c}"${!live && s.ranked?.placement ? ` title="${placeLabel(s.ranked.placement)}"` : ""}>${w.t}</span>`; };
  const nameOf = (s) => (s.map ? mapLook(s.map, s.id).title : s.mode === "Practice Range" ? "Practice range" : "Unknown map");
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
  const rsWhy = (s) => (s.no_stats ? "You deleted this game's stats" : s.points != null ? rsTip(s.ranked) : s.ranked?.total == null ? "" : s.ranked.check === "conflict" ? "Might be wrong: your score before and after doesn't add up" : "Might be wrong: Showcase couldn't see the performance bonus");
  // What the seed was worth: only when it was read off the card before a round.
  const seeded = (s) => (!s.ranked?.seed ? "" : `Seeded ${ordinal(s.ranked.seed)}${s.place ? `, finished ${placeShort(s.place)}` : ""}`);
  // Where something happened: "Round 2 at 13:50", or "At 9:20" in a game of one round.
  const where = (s, m) => `${BestMoments.roundName(s, m)} at ${clock(m.at_ms - s.started_ms)}`.replace(/^ a/, "A");

  // The steal from you at about `t`, by `team` if that is known, and how you stood
  // then (stood.rs). Undefined when that isn't sure. While you are down your own
  // line in the cash list is hard to read: it may be up to `early` before `t`.
  const LOST_MS = 10e3;
  const lost = (view, t, team, early = LOST_MS) => (view.stood || []).flatMap((r) => r.lost).filter((l) => (!team || l.team === team) && l.t_ms > t - early && l.t_ms < t + LOST_MS).sort((a, b) => Math.abs(a.t_ms - t) - Math.abs(b.t_ms - t))[0];
  // Told as it was, never as the reason.
  function stood(x) {
    if (!x) return "";
    const n = (k) => (k === x.of ? (k === 2 ? "both" : "all") : ["", "one", "two"][k]), { down, most = down } = x;
    return ` while ${!down ? `${n(x.of)} of you were up` : `${down < most ? `${n(down)} or ${n(most)}` : n(down)} of you ${most === 1 ? "was" : "were"} down`}`;
  }
  // One of you down, and how often it didn't stay at one: only in a round you went
  // out in where that was at least half of the times.
  const followed = (f) => (!f ? "" : ` ${f.first} times one of you went down first, and ${f.wiped === f.first ? "every time" : `${f.wiped} times`} the ${f.of === 2 ? "other one" : "whole team"} followed.`);

  // Why a round ended as it did: the payout that decided it, or how far apart
  // you were (`Why` in story.rs). Nothing when the app isn't sure.
  function why(view, i) {
    const m = view.session.matches[i], w = view.reading || view.shown?.unread ? null : view.why?.[i];
    if (!w) return "";
    const team = (t) => (t === "blue" ? "you" : `<b class="tn" style="color:${teamText(t)}">${esc(teamLabel(m, t))}</b>`);
    const paid = (who) => `${money(w.paid.cash)} ${who} ${w.paid.stolen_from ? `stole from ${team(w.paid.stolen_from)}` : w.paid.started ? "started" : "cashed out"} at ${clock(w.paid.t_ms - m.started_ms)}`;
    if (m.end_kind === "out") {
      const how = w.paid?.stolen_from === "blue" ? stood(lost(view, w.paid.t_ms, w.team)) : "";
      return `You were ${money(w.cash)} short of ${team(w.team)}.${w.paid ? ` They ${m.cash.teams.length === 4 ? "got there" : "won"} with the ${paid("they")}${how && `,${how}`}.` : ""}${how ? "" : followed(view.stood?.[i]?.followed)}`;
    }
    if (!w.paid) return `No single cashout decided it. You were ${money(w.cash)} ahead of 3rd.`;
    return `The ${paid("you")} ${m.end_kind === "victory" ? "won it for you" : "got you through. Without it you were out"}.`;
  }

  // Why a game has no stats. The reader's own words are for whoever looks into it
  // (the feedback file has them too), and its video is still there.
  const unread = ({ read_problem: why, footage_deleted: gone }) => (/^The recording couldn't be read/.test(why) ? `<span title="${esc(why)}"><b>Showcase couldn't get this game's stats.</b> ${gone ? "Tell us" : 'The video is still here. You can try once more with "Redo stats" under the stats, or tell us'} with <a class="st-link" href="#/settings/say">Feedback</a>.</span>` : esc(why));
  // What the owner has to know before trusting the page.
  function warnings(view) {
    const s = view.session, line = (html) => `<p class="gm-warn">${html}</p>`;
    return ((view.reading || view.reading_again) && !view.live ? `<p class="gm-note"><span class="read-how reading-tag" data-id="${esc(s.id)}" data-again="${view.reading_again ? 1 : 0}">${readingHow(s.id, view.reading_again)}</span>${readNowBtn(s.id)}</p>` : "")
      + (s.no_stats ? line("<b>You deleted this game's stats.</b> It isn't counted in Progress.") : "")
      + (s.read_problem ? line(unread(s)) : "")
      + (s.unread_parts?.length ? line(`<b>Showcase couldn't get the stats from part of the video:</b> ${esc(s.unread_parts.join(", "))}. The numbers you already had there were kept.`) : "")
      + (s.hud_problem ? line(`<b>Showcase couldn't find your health bar.</b> ${esc(s.hud_problem)}`) : "");
  }
  function top(s, live, buttons = "") {
    const up = (s.points ?? -1) >= 0 ? "up" : "";
    const score = !s.ranked ? "" : live ? (s.points == null ? "" : `<span class="gm-rs ${up}">${rs(s)}</span>`) : `<button class="rs-edit gm-rs ${up}" id="rs-edit" title="${[rsWhy(s), "Click to change it"].filter(Boolean).join(". ")}">${{ "": "Add RS", "–": "– RS" }[rs(s)] ?? rs(s)}</button>`;
    return `<div class="gm-top">${Back.link()}${plate(s, "h1")}${flag(s, live)}${score}</div>`;
  }
  const KEPT = ["Save game", "Saved"], keptBtn = (b, on) => { b.classList.toggle("on", on); b.setAttribute("aria-pressed", String(on)); b.innerHTML = ICON.mark + KEPT[+on]; b.title = on ? KEPT_TIP : KEEP_TIP; };
  function head(view) {
    const s = of(view), w = when(s.started_ms);
    return `<div class="report-head gm-head">${top(s, view.live)}${s.ranked && !view.live ? rsEditor(s) : ""}
      <div class="gm-bar"><span class="gm-meta">${modeOnly(s)} · ${w.day}, ${w.time}${!view.live && seeded(s) ? `<i> · </i><span>${seeded(s)}</span>` : ""}</span></div>${warnings(view)}</div>`;
  }
  // What you can do with the whole game, in the place where a highlight has its buttons.
  function tools(view) {
    if (view.live) return "";
    const s = of(view), kept = !!s.kept, video = !view.live && !s.footage_deleted && view.chunks.some((c) => c.exists);
    return `<div class="gm-own"><div class="h-say"><h2 class="hs-name">Whole game</h2></div><div class="pk-more"><div>${video ? `<button class="btn primary export-btn" id="export-btn" data-id="${esc(s.id)}" ${state.exporting?.id === s.id ? "disabled" : ""} title="Saves the whole game as one video file, with the sound you picked under the video">${exportLabel(s.id)}</button><button class="btn" id="export-stop" ${state.exporting?.id === s.id ? "" : "hidden"}>Stop</button><button class="btn keep-btn ${kept ? "on" : ""}" id="keep-btn" aria-pressed="${kept}" title="${kept ? KEPT_TIP : KEEP_TIP}">${ICON.mark}${KEPT[+kept]}</button>` : ""}<button class="btn" id="del-btn" title="Delete this game">Delete</button></div></div></div>`;
  }
  return { of, last, went, why, lost, stood, num, flag, nameOf, plate, fit, rs, rsWhy, seeded, where, head, tools, keptBtn };
})();
if (typeof module !== "undefined") module.exports = { Game };
