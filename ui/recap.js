"use strict";
// How the teams stand in a round: each one's cash, cashouts and elims. It goes
// along with the video. Only what was read is on it.
// It had a graph of everyone's cash over it, close to the game's own Timeline
// screen, until December 31: the owner took it out.
const Recap = (() => {
  const SIGN = { vault: "vault_opened", start: "cashout_started", steal: "cashout_stolen" };
  const WORD = { vault: "Vault opened", start: "Cashout deposited", steal: "Cashout stolen" };
  const END = { victory: "Won", advance: "Advanced", out: "Out" };
  const sign = (k) => `<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">${Marks.DRAW[SIGN[k]]}</svg>`;
  let el = null, api = null, m = null, cols = null, table = "", idx = -1;

  // Who had a cashout running, from when to when, and what it paid. From the
  // teams' cash in the corner of the screen.
  function holds(m, end = m.ended_ms ?? Infinity) {
    const out = [], paid = (m.objectives || []).filter((o) => o.kind === "cashout_complete" && o.cash), used = new Set();
    for (const t of m.cash?.teams || []) {
      const l = []; let c = null;
      for (const a of t.at) { if (a.running) c ||= { team: t.team, t: a.t_ms }; else if (c) { l.push({ ...c, z: a.t_ms }); c = null; } }
      if (c) l.push({ ...c, z: Math.min(end, t.seen_ms ?? end) });
      for (const h of l) {
        let from = h.t;
        for (const o of paid.filter((o) => o.team === h.team && !used.has(o) && o.t_ms > h.t && o.t_ms < h.z + 8000).sort((a, b) => a.t_ms - b.t_ms)) { used.add(o); out.push({ team: h.team, t: from, z: o.t_ms, cash: o.cash, o }); from = o.t_ms; }
        if (h.z - from > 4000) out.push({ team: h.team, t: from, z: h.z });
      }
    }
    for (const o of paid) if (!used.has(o)) out.push({ team: o.team, t: o.t_ms, z: o.t_ms, cash: o.cash, o });
    return out.sort((a, b) => a.t - b.t);
  }
  // Before the first read it's only known when that was still 0.
  const cashAt = (t, at) => { let v = t.at[0]?.cash ? null : 0; for (const a of t.at) { if (a.t_ms > at) break; v = a.cash; } return v; };
  // A team's elims are only known from the last scoreboard: the kill feed doesn't
  // show everything the others do. When that wasn't at the end of the round, all
  // teams' are as of then, yours too.
  function look(m) { const t = Math.max(0, ...(m.roster_reads || []).map((r) => r.t_ms)); return t && m.ended_ms && m.ended_ms - t >= 15000 ? t : null; }
  function elims(m, t) {
    const at = t.own && look(m), rows = at && m.roster_reads.find((r) => r.t_ms === at).rows, up = (n) => String(n).toUpperCase();
    const one = (n) => { const p = m.lobby.players.find((p) => p.name === n); return !rows ? p?.stats?.elims : rows.find((r) => (r.own ? p?.is_player : p && [n, ...(p.aliases || [])].map(up).includes(up(r.name))))?.stats?.elims; }, l = t.players.map(one);
    return !l.length || l.some((v) => v == null) ? null : l.reduce((a, b) => a + b, 0);
  }
  const paidAt = (m, slot, at) => (m.objectives || []).filter((o) => o.kind === "cashout_complete" && o.team === slot && o.t_ms <= at).length;
  function column(m) {
    const a = m.started_ms, z = m.ended_ms ?? a + 60e3, teams = m.lobby?.teams || [];
    const money = (m.cash?.teams?.length || 0) > 1, line = (slot) => (money ? m.cash.teams.find((c) => c.team === slot) : null);
    // Without the cash over time, what the last scoreboard said: how the round
    // ended only if it was opened then (`from`: when it was, if not). One team's
    // cash alone says nothing: it isn't known then (`Rounds.left`).
    const known = Rounds.cash(m), from = money ? null : known?.at ?? null;
    const val = (slot, at) => (line(slot) ? cashAt(line(slot), at) : known ? teams.find((t) => t.slot === slot)?.cash ?? null : null);
    return { a, z, money, from, stopped: money && known?.stopped ? known.at : null, final: money ? !known?.stopped : !!known && !from, look: look(m), teams: teams.map((t) => ({ ...t, end: val(t.slot, z + 5000), elims: elims(m, t) })).sort((x, y) => (y.end ?? -1) - (x.end ?? -1) || (y.elims ?? -1) - (x.elims ?? -1)), val };
  }
  function mount(host, view, i, a) { el = host; api = a; api.view = view; idx = -1; round(i); }
  function round(i) {
    if (i === idx || !el) return; idx = i; table = "";
    const s = Game.of(api.view); m = s.matches[i];
    const teams = (x) => (x?.lobby?.teams?.length || 0) > 1, none = !teams(m);
    if (api.view.reading || api.view.shown?.unread || !s.matches.some(teams)) { el.innerHTML = ""; m = null; return; }
    // The rounds, to look at one without going there in the video.
    const name = s.matches.length < 2 ? `<h2>${esc(BestMoments.round(m.label) || "The round")}</h2>` : `<div class="chips" role="group" aria-label="Scoreboard of">${s.matches.map((x, k) => `<button class="chip ${k === i ? "active" : ""}" data-r="${k}" aria-pressed="${k === i}">${esc(BestMoments.round(x.label))}</button>`).join("")}</div>`;
    const pick = () => $$(".chip", el).forEach((b) => (b.onclick = () => { const k = Number(b.dataset.r); if (k === idx) return; api.pick(k); $(`.chip[data-r="${k}"]`, el)?.focus({ preventScroll: true }); }));
    if (none) { el.innerHTML = `<div class="rc"><section class="rc-l"><header>${name}</header><div class="rc-w rc-no"><p>Showcase has no scoreboard of this round.</p></div></section></div>`; m = null; pick(); return; }
    const c = cols = column(m);
    const left = Rounds.left(m), open = !$("#board").hidden;
    el.innerHTML = `<div class="rc"><section class="rc-l"><header>${name}<b class="rc-t"></b></header>
      <div class="rc-tb"></div><div class="rc-w"><p>${left ? esc(left) + "." : ""}</p><button class="btn rc-all" aria-expanded="${open}">${open ? "Hide players" : "All players"}</button></div></section></div>`;
    pick();
    $(".rc-all", el).onclick = (e) => { const b = $("#board"); b.hidden = !b.hidden; e.target.textContent = b.hidden ? "All players" : "Hide players"; e.target.setAttribute("aria-expanded", !b.hidden); if (!b.hidden) { api.players(); b.scrollIntoView({ block: "nearest", behavior: Motion.off() ? "auto" : "smooth" }); } };
  }
  // Before it plays: how the round ended. Without the cash of the end that is
  // only what the game's own screens said.
  function result(c) {
    const s = Game.of(api.view), place = idx === s.matches.length - 1 && m.end_kind === "out" && s.place > 1 && s.tournament && (s.ranked?.seed ? Game.seeded(s).replace("S", "s") : placeLabel(s.place));
    return c.final ? "Final result" : [END[m.end_kind], place].filter(Boolean).join(", ") || "Whole round";
  }
  // The numbers are of the video's time.
  function at(abs, i) {
    if (!el) return; round(i); if (!m) return;
    // Not begun, or long over: how it ended.
    const c = cols, whole = abs == null || abs < c.a + 1500 || abs > c.z + 30e3; if (whole) abs = c.z;
    const t = Math.min(abs, c.z + 5000), list = c.teams.map((x) => ({ x, v: c.val(x.slot, t), p: paidAt(m, x.slot, t) })).sort((p, q) => (q.v ?? -1) - (p.v ?? -1) || (q.x.elims ?? -1) - (p.x.elims ?? -1)), cash = list.some((r) => r.v != null);
    const mine = (kind) => (m.objectives || []).filter((o) => o.kind === kind && o.team === "blue" && o.t_ms <= t).length;
    const key = JSON.stringify([list.map((r) => [r.x.slot, r.v, r.p]), mine("vault_opened"), mine("cashout_started"), mine("cashout_stolen")]);
    const time = $(".rc-t", el), now = whole ? result(c) : clock(Math.max(0, Math.min(abs, c.z) - c.a)); if (time.textContent !== now) time.textContent = now;
    if (key === table) return; table = key;
    // Told by pop-ups, and one can be missed: none seen is not "0 steals".
    const did = [["vault", mine("vault_opened"), "vault"], ["start", mine("cashout_started"), "deposit"], ["steal", mine("cashout_stolen"), "steal"]].filter(([, v]) => v);
    $(".rc-tb", el).innerHTML = `<div class="hd"><span></span><span>${c.stopped && t >= c.stopped ? `Cash at ${clock(c.stopped - c.a)}` : c.money ? "Cash" : !cash ? "" : c.from ? `Cash at ${clock(c.from - c.a)}` : "Final cash"}</span><span>${c.money ? "Cashouts" : ""}</span><span>${c.look ? `Elims at ${clock(c.look - c.a)}` : "Final elims"}</span><span></span></div>${list.map((r) => `<div class="tm ${r.x.own ? "own" : ""}" style="--tc:${teamRgb(r.x.slot)}"><i>${c.final && list[0].v && r.v != null ? 1 + list.filter((q) => q.v > r.v).length : ""}</i><b>${esc(r.x.name || teamLabel(m, r.x.slot))}${r.x.own ? "<small>Your team</small>" : ""}</b><span class="c">${r.v == null ? "" : money(r.v)}</span><span>${c.money ? r.p : ""}</span><span class="f">${r.x.elims ?? "–"}</span><em>${r.x.own && c.money ? did.map(([s, v, w]) => `<span title="${WORD[s]}">${sign(s)}${v} ${w}${v === 1 ? "" : "s"}</span>`).join("") : ""}</em></div>`).join("")}`;
  }
  return { mount, at, holds, cashAt, column };
})();
if (typeof module !== "undefined") module.exports = { Recap };
