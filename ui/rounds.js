"use strict";
// The Stats tab: each round as a short story. How it ended, your numbers
// against your usual ones, team against team. Everyone's numbers on a click.
const Rounds = (() => {
  // Its name in a report, on screen, whether more is better, and its name in `Shown.by_round`.
  const KEYS = [["elims", "Elims", 1, "kills"], ["deaths", "Deaths", -1, "deaths"], ["assists", "Assists", 1, "assists"], ["revives", "Revives", 1, "revives"]];
  const ENDS = { victory: ["won", "Won"], advance: ["on", "Advanced"], out: ["out", "Out"] };
  // What you usually have in a round of this mode, from the rounds with a sure
  // number of it; null with too few to say.
  function usual(s, sessions) {
    const g = (sessions || []).filter((x) => x.id !== s.id && x.mode === s.mode && !x.private === !s.private).flatMap((x) => x.by_round || []).filter(Boolean);
    return Object.fromEntries(KEYS.map(([k, , , as]) => { const l = g.map((r) => r[as].n).filter((n) => n != null); return [k, l.length < 5 ? null : l.reduce((a, n) => a + n, 0) / l.length]; }));
  }
  // The teams' money, and when it is from: the scoreboard's is as old as the last
  // time it was opened (`at`), and says nothing of the end once a cashout was
  // paid after it. Without `at` it is what the round ended on: cash that was
  // followed all the way (m.cash) has it all in it, unless the recording stopped
  // before the round did (`stopped`). null: not known, never a guess.
  function cash(m) {
    const list = (m.lobby?.teams || []).filter((x) => x.cash != null), own = list.find((x) => x.own);
    if (list.length < 2 || !own) return null;
    const t = Math.max(0, ...(m.roster_reads || []).filter((x) => x.teams?.some((y) => y.cash != null)).map((x) => x.t_ms));
    const seen = m.end_kind ? 0 : Math.max(0, ...(m.cash?.teams || []).map((x) => x.seen_ms || 0));
    if (seen) return { list, own, at: seen, stopped: true };
    if (m.cash?.teams?.length || !t || !m.ended_ms) return { list, own };
    const paid = (m.objectives || []).filter((o) => o.kind === "cashout_complete" && o.cash && o.t_ms > t);
    if (m.ended_ms - t < 15000 && !paid.length) return { list, own };
    return { list, own, at: t, later: paid.filter((o) => o.team === own.slot).reduce((a, o) => a + o.cash, 0) };
  }
  const asOf = (m, c = cash(m)) => (c?.stopped ? `Cash at ${clock(c.at - m.started_ms)}, the last the recording shows` : c?.at ? `Cash at ${clock(c.at - m.started_ms)}, your last look at the scoreboard${c.later ? `. Your team got ${money(c.later)} more after that` : ""}` : "");
  function teams(m, known) {
    const all = m.lobby?.teams || [], c = cash(m), { list, own } = c || {};
    if (!c) return known && all.length > 1 ? `<div class="rd-t"><p>The teams' final cash isn't known.</p></div>` : "";
    const top = Math.max(1, ...list.map((x) => x.cash)), n = (kind) => (m.objectives || []).filter((o) => o.kind === kind && o.team === own?.slot).length;
    const did = [["cashout_complete", "cashout"], ["cashout_stolen", "steal"]].map(([k, w]) => [n(k), w]).filter(([c]) => c).map(([c, w]) => `${c} ${w}${c === 1 ? "" : "s"}`).join(", ");
    const say = [did && `Your team: ${did}`, asOf(m, c)].filter(Boolean).join(". ");
    return `<div class="rd-t">${list.slice().sort((a, b) => b.cash - a.cash).map((x) => `<div class="${x.own ? "own" : ""}" style="--tc:${teamRgb(x.slot)}"><span>${esc(x.name || teamLabel(m, x.slot))}</span><i><u style="width:${Math.max(1, (x.cash / top) * 100)}%"></u></i><b>${money(x.cash)}</b></div>`).join("")}${say ? `<p>${say}.</p>` : ""}</div>`;
  }
  // s: the game (`Game.of`), i: the round, else all of it.
  const four = (st, s, i, usually) => `<div class="rd-y">${KEYS.map(([k, l, good]) => { const v = st[k], u = usually?.[k], sure = u != null && !(s.unsure?.[i] || []).includes(k); return `<div class="${sure && (v - Math.round(u)) * good > 0 ? "good" : ""}"><b>${Game.num(v, s, [k], i)}</b><span>${l}</span>${u != null ? `<small>Usually ${Math.round(u)}</small>` : ""}</div>`; }).join("")}</div>`;
  function html(view, sessions) {
    const s = Game.of(view), known = !view.reading && !view.live && !s.unread, u = known ? usual(s, sessions) : null;
    // How it ended is how its last round did.
    const end = s.matches.length - 1, why = Game.why(view, end);
    const whole = s.matches.length < 2 ? "" : `<section class="rd all"><div class="rd-h"><h2>Whole game</h2></div>${four(s.totals, s)}<div class="rd-y"><div><b>${Game.num(kd(s.totals.elims, s.totals.deaths), s, ["elims", "deaths"])}</b><span>K/D</span></div>${why ? `<p>${esc(BestMoments.round(s.matches[end].label))}: ${why}</p>` : ""}</div></section>`;
    return `<div class="rds">${whole}${s.matches.map((m, i) => {
      const [c, w] = ENDS[m.end_kind] || ["", ""];
      return `<section class="rd ${c}"><div class="rd-h"><h2>${esc(BestMoments.round(m.label))}</h2>${w ? `<b>${w}</b>` : ""}<small>${m.ended_ms ? clock(m.ended_ms - m.started_ms) : "Still playing"}</small></div>
        ${four(m.stats, s, i, u)}${teams(m, known)}${m.lobby?.players?.length ? `<button class="rd-all" aria-expanded="false" data-i="${i}">All players</button><div class="rd-l" hidden></div>` : ""}</section>`;
    }).join("")}</div>${how(view)}`;
  }
  // Where the numbers come from. The log is for looking something up, so it waits behind a click.
  function how(view) {
    const s = view.session, live = view.live || view.reading;
    const log = s.matches.flatMap((m) => m.events.map((e) => `<tr class="jump" data-t="${e.status === "inferred" ? e.range_start_ms ?? e.t_ms : e.t_ms}"><td>${esc(BestMoments.round(m.label))}</td><td>${clock(e.t_ms - m.started_ms)}</td><td>${esc(e.kind)}</td><td style="text-align:left">${esc(e.detail || "")}</td><td>${esc(srcLabel[e.source] || e.source)}</td><td>${(e.confidence * 100).toFixed(0)}%</td><td>${esc(e.status)}</td></tr>`)).join("");
    return `<div class="rd-how">${live || view.shown?.unread ? "" : `<p>${s.round_reading_off ? "Elims and deaths read from the recording." : "Elims and deaths read live during the game."}</p>${s.round_reading_off && !s.rounds ? "" : boardCheckHtml(s)}`}
      <details><summary>How these numbers were worked out</summary>${s.notes?.length ? `<ul>${s.notes.map((n) => `<li>${esc(n)}</li>`).join("")}</ul>` : ""}
      ${log ? `<table class="stats"><thead><tr><th>Round</th><th>Time</th><th>Event</th><th>Detail</th><th>Source</th><th>Confidence</th><th>Status</th></tr></thead><tbody>${log}</tbody></table>` : "<p>No events.</p>"}</details></div>`;
  }
  function draw(view) {
    const s = view.session, body = $("#tab-body");
    body.innerHTML = html(view, state.sessions);
    // Opened straight from a link: your usual numbers follow when the games are in.
    if (!state.sessions) invoke("list_sessions").then((l) => { state.sessions = l; if (state.report?.view === view && state.report.tab === "stats" && !$(".rd-all[aria-expanded=true]", body)) draw(view); }).catch(() => {});
    $$(".rd-all", body).forEach((b) => (b.onclick = () => {
      const l = b.nextElementSibling, open = l.hidden;
      if (open && !l.innerHTML) l.innerHTML = lobbyPanel(Game.of(view), Number(b.dataset.i));
      l.hidden = !open; b.setAttribute("aria-expanded", open); b.textContent = open ? "Hide players" : "All players";
    }));
    // A row of the log opens the replay at that moment.
    $$(".jump", body).forEach((el) => (el.onclick = () => {
      const t = Number(el.dataset.t), r = state.report;
      if (r.matchIdx >= 0) { let i = 0; s.matches.forEach((m, k) => { if (t >= m.started_ms - 5000) i = k; }); r.matchIdx = i; }
      r.tab = "replay"; drawReport("tab");
      footage?.seek(t - LEAD(), true, "event");
    }));
  }
  return { usual, cash, asOf, html, draw };
})();
if (typeof module !== "undefined") module.exports = { Rounds };
