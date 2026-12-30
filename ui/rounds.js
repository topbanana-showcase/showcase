"use strict";
// Stats, under the video of a game: every round and all of it under each other, how
// each ended and why, and your numbers against your usual ones. The cash of the round
// you're in and everyone's numbers are right under it (recap.js).
const Rounds = (() => {
  // Its name in a report, on screen, whether more is better, and its name in `Shown.by_round`.
  const KEYS = [["elims", "Elims", 1, "kills"], ["deaths", "Deaths", -1, "deaths"], ["assists", "Assists", 1, "assists"], ["revives", "Revives", 1, "revives"]];
  const ENDS = { victory: ["won", "Won"], advance: ["on", "Advanced"], out: ["out", "Out"] };
  // What you usually have in a round of this mode, from the rounds with a sure
  // number of it; null with too few to say.
  function usual(s, sessions) {
    const g = (sessions || []).filter((x) => x.id !== s.id && !x.no_stats && x.mode === s.mode && !x.private === !s.private).flatMap((x) => x.by_round || []).filter(Boolean);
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
  // Under the round's cash: what the numbers there leave open.
  const left = (m) => ((m.lobby?.teams || []).length > 1 && !cash(m) ? "The teams' final cash isn't known" : asOf(m));
  const K_D = (st) => kd(st.elims, st.deaths);
  function html(view, sessions) {
    const s = Game.of(view), known = !view.reading && !view.live && !s.unread, u = known ? usual(s, sessions) : null, all = s.matches.length > 1, end = s.matches.at(-1);
    // s: the game (`Game.of`), i: the round, else all of it.
    const cells = (st, i) => KEYS.map(([k, l, good]) => { const v = st[k], n = i == null ? null : u?.[k], sure = n != null && !(s.unsure?.[i] || []).includes(k); return `<td class="${sure && (v - Math.round(n)) * good > 0 ? "good" : ""}"><b>${Game.num(v, s, [k], i)}</b>${n != null ? `<small>Usually ${Math.round(n)}</small>` : ""}</td>`; }).join("") + `<td><b>${Game.num(K_D(st), s, ["elims", "deaths"], i)}</b></td>`;
    const row = (name, m, i) => { const [c, w] = ENDS[m?.end_kind] || ["", ""], why = i == null ? "" : Game.why(view, i); return `<tr class="${c} ${i == null ? "all" : ""}"><th scope="row">${name}</th><td class="rd-e">${w ? `<b>${w}</b>` : ""}${i == null ? "" : `<small>${m.ended_ms ? clock(m.ended_ms - m.started_ms) : "Still playing"}</small>`}</td>${cells(i == null ? s.totals : m.stats, i)}<td class="rd-w">${why}</td></tr>`; };
    return `<h2 class="h-more">Stats</h2><table class="rds"><thead><tr><th></th><th></th>${KEYS.map(([, l]) => `<th>${l}</th>`).join("")}<th>K/D</th><th></th></tr></thead><tbody>${s.matches.map((m, i) => row(all ? esc(BestMoments.round(m.label)) : "Whole game", m, i)).join("")}${all ? row("Whole game", null) : ""}</tbody></table>`;
  }
  // Where the numbers come from. The table is for whoever builds the app: only in their own
  // copy, like the other things for testing (settings.js).
  function how(view, own = Updates.now === null) {
    const s = view.session, live = view.live || view.reading, from = live || view.shown?.unread ? "" : `<p>${s.round_reading_off ? "Elims and deaths read from the recording." : "Elims and deaths read live during the game."}</p>`;
    if (!own) return from && `<div class="rd-how">${from}</div>`;
    const board = !from || (s.round_reading_off && !s.rounds) ? "" : boardCheckHtml(s);
    const log = s.matches.flatMap((m) => m.events.map((e) => `<tr class="jump" data-t="${e.status === "inferred" ? e.range_start_ms ?? e.t_ms : e.t_ms}"><td>${esc(BestMoments.round(m.label))}</td><td>${clock(e.t_ms - m.started_ms)}</td><td>${esc(e.kind)}</td><td style="text-align:left">${esc(e.detail || "")}</td><td>${esc(srcLabel[e.source] || e.source)}</td><td>${(e.confidence * 100).toFixed(0)}%</td><td>${esc(e.status)}</td></tr>`)).join("");
    return `<div class="rd-how">${from}
      <details><summary>How these numbers were worked out</summary>${board}${s.notes?.length ? `<ul>${s.notes.map((n) => `<li>${esc(n)}</li>`).join("")}</ul>` : ""}
      ${log ? `<table class="stats"><thead><tr><th>Round</th><th>Time</th><th>Event</th><th>Detail</th><th>Source</th><th>Confidence</th><th>Status</th></tr></thead><tbody>${log}</tbody></table>` : "<p>No events.</p>"}</details></div>`;
  }
  function draw(view) {
    const s = view.session, body = $("#rds"); if (!body) return;
    body.innerHTML = html(view, state.sessions); const open = $("#rd-how details")?.open; $("#rd-how").innerHTML = how(view); if (open) $("#rd-how details").open = true;
    // Opened straight from a link: your usual numbers follow when the games are in.
    if (!state.sessions) invoke("list_sessions").then((l) => { state.sessions = l; if (state.report?.view === view) draw(view); }).catch(() => {});
    // A row of the log goes to that moment of the video.
    $$(".jump", $("#rd-how")).forEach((el) => (el.onclick = () => {
      const t = Number(el.dataset.t), r = state.report;
      if (r.matchIdx >= 0) { let i = 0; s.matches.forEach((m, k) => { if (t >= m.started_ms - 5000) i = k; }); if (i !== r.matchIdx) { r.matchIdx = i; drawReport("round"); } }
      footage?.seek(t - LEAD(), true, "event"); $("#player")?.scrollIntoView({ block: "nearest", behavior: Motion.off() ? "auto" : "smooth" });
    }));
  }
  return { usual, cash, asOf, left, html, how, draw };
})();
if (typeof module !== "undefined") module.exports = { Rounds };
