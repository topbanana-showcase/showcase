"use strict";
// The three numbers on your card on the home page. A click on one picks what
// stands there; the numbers are the ones of the Progress page (stats.js).
const Card = (() => {
  const { LIST, fixed, plural } = Stats, KEY = "fr.card";
  const ALL = ["rank", "kd", "kills", "deaths", "assists", "revives", "rounds", "wins"];
  const nameOf = (k, m) => (k === "rank" ? "Rank score" : k === "wins" ? "Win rate" : LIST[k].name + (["kills", "deaths", "assists", "revives"].includes(k) ? (m.cup ? " per round" : " per game") : ""));
  // What this player can have: no rank score without a ranked game, no rounds in a game of one.
  const can = (m) => ALL.filter((k) => (k !== "rank" || Stats.rank()) && (k !== "rounds" || m.cup));
  // Three different ones, whatever was kept. What isn't there (yet) makes way for the next.
  function slots(m) {
    let kept = []; try { kept = JSON.parse(localStorage.getItem(KEY)) || []; } catch {}
    const ok = can(m); return [...new Set([...(Array.isArray(kept) ? kept : []), "rank", "kd", "revives", "wins", "kills"])].filter((k) => ok.includes(k)).slice(0, 3);
  }
  // Picking one that already stands on the card swaps the two.
  function put(m, i, key) { const l = slots(m), j = l.indexOf(key); if (j >= 0) l[j] = l[i]; l[i] = key; try { localStorage.setItem(KEY, JSON.stringify(l)); } catch {} }

  // One number: v on the card, em the words under its name.
  function number(k, m) {
    if (k === "rank") { const r = Stats.rank(); const up = Math.sign(r.gain || 0); return { v: fmt(r.now), dir: up, up, em: r.gain != null ? signed(r.gain) : r.old ? `From ${r.old.date}` : "", at: r.gain != null ? r.last.at : "", pts: r.pts.map((p) => ({ v: p.at })) }; }
    if (k === "wins") { const w = Stats.wins(m); return { v: w.v == null ? "–" : Math.round(w.v * 100) + "%", em: w.v == null ? `Too early, play ${w.need} more` : `${plural(w.ok, "win")} in ${w.n} games since ${w.since}`, bar: w.v }; }
    const x = Stats.look(k, m), night = x.nights.map((n) => ({ v: Stats.measure(k, n.games).v })), line = night.length > 1 ? night : x.last.games.map((g) => ({ v: Stats.measure(k, [g]).v }));
    // Few rounds last time, or none that is sure: the same number and words as on Progress.
    // The day is said above the numbers, what it was before only there.
    return { v: x.now.v == null ? "–" : fixed(k, x.now.v), dir: x.dir, up: x.up, em: x.dir == null && !x.thin ? "" : x.word.replace(` ${x.last.at}`, ""), pts: line };
  }
  function spark(pts, tone) {
    const l = pts.slice(pts.findIndex((p) => p.v != null)), vs = l.map((p) => p.v).filter((v) => v != null); if (vs.length < 2) return "";
    const lo = Math.min(...vs), r = Math.max(...vs) - lo || 1; return Plot.line(l, { tone, min: lo - r * 0.15, max: lo + r * 1.15 });
  }
  function row(k, i, m) {
    const n = number(k, m), way = n.dir > 0 ? (k === "rank" ? "up" : "better") : n.dir < 0 ? "worse" : "", short = way || n.dir === 0;
    return `<button class="cd-s${k === "rank" ? " rs" : ""}" data-i="${i}" aria-haspopup="menu" title="Pick what's shown here"><span>${nameOf(k, m)}</span><b>${n.v}</b><em class="${short ? way : "say"}">${n.up ? `<i aria-hidden="true">${n.up > 0 ? "▲" : "▼"}</i>` : ""}${n.em}${n.at ? `<small>${n.at}</small>` : ""}</em>${n.bar != null ? `<u style="--p:${n.bar * 100}%"></u>` : spark(n.pts || [], k === "rank" ? "rs" : "card" + way)}</button>`;
  }
  function html() {
    const m = Stats.main(); if (!m) return "";
    const last = Stats.nights(Stats.games(m)).at(-1), r = last.games.flatMap((g) => g.rounds).filter(Boolean).length;
    const cup = m.name === "Ranked" ? "ranked " : / \+ |^All |^Tournament$/.test(m.name) ? "tournament " : esc(m.name) + " "; // all games of the night are on Games
    return `<div class="cd"><p class="scope">${last.title}, ${m.cup && r < 3 ? `only ${plural(r, "round")}` : plural(last.games.length, m.cup ? cup + "game" : "game")}${m.cup ? "" : ` of ${esc(m.name)}`}</p>${slots(m).map((k, i) => row(k, i, m)).join("")}</div>`;
  }

  // ------------------------------------------------------- the menu
  function menu(b) {
    const m = Stats.main(), i = Number(b.dataset.i), l = slots(m), el = document.createElement("div");
    el.className = "cd-menu"; el.popover = "auto"; el.setAttribute("role", "menu"); el.setAttribute("aria-label", "What's shown here");
    el.innerHTML = `${can(m).map((k) => `<button role="menuitemradio" aria-checked="${k === l[i]}" data-k="${k}"><span>${nameOf(k, m)}${k !== l[i] && l.includes(k) ? "<small>on your card, they swap places</small>" : k === "wins" && k !== l[i] && Stats.wins(m).since ? `<small>since ${Stats.wins(m).since}</small>` : ""}</span><b>${number(k, m).v}</b></button>`).join("")}<a role="menuitem" href="#/progress/${["wins", "rounds"].includes(l[i]) ? "far" : l[i]}">See it on Progress</a>`;
    const card = b.closest(".cd"), done = () => { b.removeAttribute("aria-expanded"); el.remove(); };
    card.after(el); el.showPopover(); b.setAttribute("aria-expanded", "true");
    const a = b.getBoundingClientRect(), right = b.closest(".hm-you").getBoundingClientRect().right;
    el.style.left = right + 8 + "px"; el.style.top = Math.max(60, Math.min(innerHeight - el.offsetHeight - 10, a.top)) + "px";
    const items = [...el.children]; el.querySelector("[aria-checked=true]").focus({ focusVisible: false });
    el.addEventListener("toggle", (e) => { if (e.newState !== "closed") return; const back = el.contains(document.activeElement) || document.activeElement === document.body; done(); if (back) card.isConnected && b.focus({ preventScroll: true, focusVisible: false }); });
    el.onkeydown = (e) => { const d = { ArrowDown: 1, ArrowUp: -1 }[e.key]; if (!d) return; e.preventDefault(); items[(items.indexOf(document.activeElement) + d + items.length) % items.length].focus(); };
    el.querySelector("a").onclick = () => { Stats.pick(null); el.hidePopover(); }; // the page then has these same numbers
    el.querySelectorAll("[data-k]").forEach((x) => (x.onclick = () => {
      put(m, i, x.dataset.k); el.hidePopover();
      const box = card.parentElement; card.outerHTML = html(); wire(box);
      const now = $(`.cd-s[data-i="${i}"]`, box); now.focus({ focusVisible: false }); Motion.enter(now);
    }));
  }
  const wire = (el) => el.querySelectorAll(".cd-s").forEach((b) => (b.onclick = () => menu(b)));
  return { html, wire, slots, put, number, can };
})();
if (typeof module !== "undefined") module.exports = { Card };
