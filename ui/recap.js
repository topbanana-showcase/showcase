"use strict";
// The round as the game's own end screen tells it: every team's cash piling up,
// what happened when, and how it stands. It goes along with the video: what is
// still to come stays dark. Only what was read is on it.
const Recap = (() => {
  const N = 40; // columns in a round, as many as the game draws
  const KIND = { vault_opened: "vault", cashout_started: "start", cashout_stolen: "steal", cashout_complete: "paid" }, SIGN = Object.fromEntries(Object.entries(KIND).map(([k, v]) => [v, k]));
  const WORD = { vault: "Vault opened", start: "Cashout deposited", steal: "Cashout stolen", paid: "Cashout paid" };
  const END = { victory: "Won", advance: "Advanced", out: "Out" };
  const sign = (k, title = "") => `<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">${title ? `<title>${esc(title)}</title>` : ""}${Marks.DRAW[SIGN[k]]}</svg>`;
  let el = null, api = null, m = null, cols = [], shown = -1, table = "", idx = -1;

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
  const own = (m, kind, at) => (m.events || []).filter((e) => e.kind === kind && !gone(e) && !["inferred", "disputed"].includes(e.status) && e.t_ms <= at).length;
  const paidAt = (m, slot, at) => (m.objectives || []).filter((o) => o.kind === "cashout_complete" && o.team === slot && o.t_ms <= at).length;
  function column(m) {
    const a = m.started_ms, z = m.ended_ms ?? a + 60e3, teams = m.lobby?.teams || [];
    const money = (m.cash?.teams?.length || 0) > 1, line = (slot) => (money ? m.cash.teams.find((c) => c.team === slot) : null);
    // Without the cash over time, what the last scoreboard said: how the round
    // ended only if it was opened then (`from`: when it was, if not). One team's
    // cash alone says nothing: the Stats tab has it as not known, too.
    const known = Rounds.cash(m), from = money ? null : known?.at ?? null;
    const val = (slot, at) => (line(slot) ? cashAt(line(slot), at) : known ? teams.find((t) => t.slot === slot)?.cash ?? null : null);
    return { a, z, money, from, stopped: money && known?.stopped ? known.at : null, final: money ? !known?.stopped : !!known && !from, look: look(m), teams: teams.map((t) => ({ ...t, end: val(t.slot, z + 5000), elims: elims(m, t) })).sort((x, y) => (y.end ?? -1) - (x.end ?? -1) || (y.elims ?? -1) - (x.elims ?? -1)), val, at: (i) => a + ((i + 1) / N) * (z - a) + (i === N - 1 ? 5000 : 0) };
  }
  // Round steps for the lines behind the columns.
  const step = (top) => { const r = top / 3, p = 10 ** Math.floor(Math.log10(Math.max(1, r))); return [1, 2, 2.5, 5, 10].map((k) => k * p).find((k) => k >= r) || p * 10; };
  const short = (v, money) => (money ? "$" + (v >= 1000 ? (v / 1000) % 1 ? (v / 1000).toFixed(1) + "K" : v / 1000 + "K" : v) : String(v));

  function mount(host, view, i, a) { el = host; api = a; api.view = view; idx = -1; round(i); }
  function round(i) {
    if (i === idx || !el) return; idx = i; shown = -1; table = "";
    const s = Game.of(api.view); m = s.matches[i];
    if (!m || (m.lobby?.teams?.length || 0) < 2 || api.view.reading || api.view.shown?.unread) { el.innerHTML = ""; m = null; return; }
    const c = cols = column(m), top = Math.max(1, c.teams.reduce((n, t) => n + (t.end || 0), 0)), st = step(top), lines = []; if (c.money) for (let v = 0; v <= top; v += st) lines.push(v);
    const best = Math.max(1, own(m, "elim", Infinity), own(m, "death", Infinity)), bar = (kind, i) => { const n = own(m, kind, c.at(i)); return `<u class="${kind}" style="height:${(n / best) * 46}%"></u>`; };
    const signs = Array.from({ length: N }, () => []);
    for (const o of m.objectives || []) { const k = KIND[o.kind]; if (!k) continue; const n = Math.max(0, Math.min(N - 1, Math.floor(((o.t_ms - c.a) / (c.z - c.a)) * N))); signs[n].push({ k, o }); }
    const you = m.stats || {}, end = END[m.end_kind] || "";
    const all = s.matches.length > 1 ? s.totals || {} : null, both = (l, f, of = []) => [l, Game.num(f(you), s, of, i), all && Game.num(f(all), s, of)], n = (k) => (a) => (a[k] == null ? null : fmt(a[k]));
    const why = Game.why(api.view, i);
    const rows = [...["elims", "deaths", "assists", "revives"].map((k) => both(k[0].toUpperCase() + k.slice(1), n(k), [k])), both("K/D", (a) => (a.elims == null ? null : kd(a.elims, a.deaths)), ["elims", "deaths"]), both("Combat", n("combat")), both("Support", n("support")), both("Objective", n("objective"))];
    el.innerHTML = `<div class="rc"><section class="rc-l"><header><h2>${esc(BestMoments.round(m.label) || "The round")}</h2><span>${c.money ? "Cash of all teams" : "Your elims up, deaths down"}</span><b class="rc-t"></b></header>${why ? `<p class="rc-w">${why}</p>` : ""}
      <div class="rc-g ${c.money ? "" : "mine"}" role="img" aria-label="How the round went">${lines.map((v) => `<i class="ln" style="bottom:${(v / top) * 100}%"><span>${short(v, c.money)}</span></i>`).join("")}
        <div class="rc-c">${Array.from({ length: N }, (_, i) => `<button tabindex="-1" data-i="${i}">${!c.money ? bar("elim", i) + bar("death", i) : c.teams.slice().reverse().map((t) => { const h = (c.val(t.slot, c.at(i)) / top) * 100; return h ? `<u style="height:${h}%;background:${teamRgb(t.slot)}"></u>` : ""; }).join("")}</button>`).join("")}</div></div>
      <div class="rc-e" ${c.money ? "" : "hidden"}>${signs.map((l) => `<div>${l.slice(0, 3).map(({ k, o }) => `<button data-t="${o.t_ms}" style="color:${teamText(o.team)}" title="${esc(`${clock(o.t_ms - c.a)}  ${WORD[k]}${o.cash ? ", " + money(o.cash) : ""}`)}">${sign(k)}</button>`).join("")}</div>`).join("")}</div>
      <div class="rc-tb"></div></section>
      <section class="rc-y"><header><span>Your numbers</span></header><h2 class="${m.end_kind || ""}">${end || "Played"}</h2><table><thead><tr><th></th><th>${esc(BestMoments.round(m.label) || "Round")}</th>${all ? "<th>Game</th>" : ""}</tr></thead><tbody>${rows.map(([l, a, b]) => `<tr><td>${l}</td><td>${a}</td>${all ? `<td>${b}</td>` : ""}</tr>`).join("")}</tbody></table><button class="btn rc-all" aria-expanded="${!$("#board").hidden}">${$("#board").hidden ? "All players" : "Hide players"}</button></section></div>`;
    $$(".rc-c button", el).forEach((b) => (b.onclick = () => api.seek(c.a + (Number(b.dataset.i) / N) * (c.z - c.a))));
    $$(".rc-e button", el).forEach((b) => (b.onclick = () => api.seek(Number(b.dataset.t) - LEAD())));
    $(".rc-all", el).onclick = (e) => { const b = $("#board"); b.hidden = !b.hidden; e.target.textContent = b.hidden ? "All players" : "Hide players"; e.target.setAttribute("aria-expanded", !b.hidden); if (!b.hidden) { api.players(); b.scrollIntoView({ block: "nearest", behavior: Motion.off() ? "auto" : "smooth" }); } };
  }
  // Before it plays: how the round ended. Without the cash of the end that is
  // only what the game's own screens said.
  function result(c) {
    const s = Game.of(api.view), place = idx === s.matches.length - 1 && m.end_kind === "out" && s.place > 1 && s.tournament && (s.ranked?.seed ? Game.seeded(s).replace("S", "s") : placeLabel(s.place));
    return c.final ? "Final result" : [END[m.end_kind], place].filter(Boolean).join(", ") || "Whole round";
  }
  // The video's time: the columns up to it are lit, the numbers are of then.
  function at(abs, i) {
    if (!el) return; round(i); if (!m) return;
    // Not begun: how it ended.
    const c = cols, whole = abs == null || abs < c.a + 1500; if (whole) abs = c.z;
    const n = abs >= c.z ? N - 1 : Math.floor(((abs - c.a) / (c.z - c.a)) * N);
    if (n !== shown) { shown = n; $$(".rc-c button", el).forEach((b, k) => { b.classList.toggle("on", k <= n); b.classList.toggle("now", k === n); }); $$(".rc-e > div", el).forEach((b, k) => b.classList.toggle("on", k <= n)); }
    const t = Math.min(abs, c.z + 5000), list = c.teams.map((x) => ({ x, v: c.val(x.slot, t), p: paidAt(m, x.slot, t) })).sort((p, q) => (q.v ?? -1) - (p.v ?? -1) || (q.x.elims ?? -1) - (p.x.elims ?? -1)), cash = list.some((r) => r.v != null);
    const mine = (kind) => (m.objectives || []).filter((o) => o.kind === kind && o.team === "blue" && o.t_ms <= t).length;
    const key = JSON.stringify([list.map((r) => [r.x.slot, r.v, r.p]), mine("vault_opened"), mine("cashout_started"), mine("cashout_stolen")]);
    const time = $(".rc-t", el), now = whole ? result(c) : clock(Math.max(0, Math.min(abs, c.z) - c.a)); if (time.textContent !== now) time.textContent = now;
    if (key === table) return; table = key;
    // Told by pop-ups, and one can be missed: none seen is not "0 steals".
    const did = [["vault", mine("vault_opened"), "vault"], ["start", mine("cashout_started"), "deposit"], ["steal", mine("cashout_stolen"), "steal"]].filter(([, v]) => v);
    $(".rc-tb", el).innerHTML = `<div class="hd"><span></span><span>${c.stopped && t >= c.stopped ? `Cash at ${clock(c.stopped - c.a)}` : c.money ? "Cash" : !cash ? "" : c.from ? `Cash at ${clock(c.from - c.a)}` : "Final cash"}</span><span>${c.money ? "Cashouts" : ""}</span><span>${c.look ? `Elims at ${clock(c.look - c.a)}` : "Final elims"}</span><span></span></div>${list.map((r) => `<div class="tm ${r.x.own ? "own" : ""}" style="--tc:${teamRgb(r.x.slot)}"><i>${c.final && list[0].v && r.v != null ? 1 + list.filter((q) => q.v > r.v).length : ""}</i><b>${esc(r.x.name || teamLabel(m, r.x.slot))}</b><span class="c">${r.v == null ? "" : money(r.v)}</span><span>${c.money ? r.p : ""}</span><span class="f">${r.x.elims ?? "–"}</span><em>${r.x.own ? (c.money && did.length ? did.map(([s, v, w]) => `<span title="${WORD[s]}">${sign(s)}${v} ${w}${v === 1 ? "" : "s"}</span>`).join("") : "Your team") : ""}</em></div>`).join("")}`;
  }
  return { mount, at, holds, cashAt, column, sign, WORD, N };
})();
if (typeof module !== "undefined") module.exports = { Recap };
