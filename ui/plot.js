"use strict";
// A line over time, small or large. Nothing is measured before it's drawn: all
// places are in percent, so it follows the window by itself.
const Plot = (() => {
  // pts: { v (null: not known, its place stays empty), x (the words under it),
  // l (the words over it), tip, go (where a click leads), hot (the last night),
  // out (not counted: hollow, on the dotted line, no value of its own), part (only some of it counts: half full) }
  // o: { tone: its colour, with a soft one under it ("good", "bad", "same", "gold"), name, min, max, ticks: [{ y, l }], mean: { y, l }, big, room (percent between two words) }
  const at = (pts, o) => { const n = pts.length, lo = o.min || 0; return { X: (i) => (n < 2 ? 50 : (i / (n - 1)) * 100), Y: (v) => 100 - ((Math.min(v, o.max) - lo) / (o.max - lo)) * 100 }; };
  // Where one that isn't counted stands: on the way between those that are, level with the last at an end.
  function stand(pts, i) {
    let a = i, b = i; while (a >= 0 && pts[a].v == null) a--; while (b < pts.length && pts[b].v == null) b++;
    const l = pts[a], r = pts[b]; return l && r ? l.v + ((r.v - l.v) * (i - a)) / (b - a) : (l || r)?.v ?? null;
  }
  // The full line joins neighbours, the dotted one goes over what isn't known.
  function line(pts, o) {
    const { X, Y } = at(pts, o); let full = "", gap = "", was = null, area = "";
    pts.forEach((p, i) => {
      if (p.v == null) return;
      const to = `${X(i).toFixed(2)} ${Y(p.v).toFixed(2)}`;
      if (was != null) { const d = `M${X(was).toFixed(2)} ${Y(pts[was].v).toFixed(2)}L${to}`; if (was === i - 1) full += d; else gap += d; }
      if (was == null && pts[0].out) gap += `M0 ${Y(p.v).toFixed(2)}L${to}`;
      area += (area ? "L" : `M${X(i).toFixed(2)} 100L`) + to; was = i;
    });
    if (was != null && was < pts.length - 1 && pts.at(-1).out) gap += `M${X(was).toFixed(2)} ${Y(pts[was].v).toFixed(2)}L100 ${Y(pts[was].v).toFixed(2)}`;
    return `<svg viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">${o.tone && was != null ? `<defs><linearGradient id="pt-${o.tone}" x1="0" x2="0" y1="0" y2="1"><stop offset="0" stop-color="currentColor" stop-opacity=".22"/><stop offset="1" stop-color="currentColor" stop-opacity="0"/></linearGradient></defs><path class="fade" fill="url(#pt-${o.tone})" d="${area}L${X(was).toFixed(2)} 100Z"/>` : ""}<path d="${full}"/>${gap ? `<path class="gap" d="${gap}"/>` : ""}</svg>`;
  }
  function html(pts, o) {
    const { X, Y } = at(pts, o), n = pts.length;
    // Words under it that would touch the ones before them, or the last ones, are left out.
    const room = o.room || (o.big ? 6 : 22), words = pts.map((p, i) => (p.x ? i : -1)).filter((i) => i >= 0), end = words.at(-1); let last = -99;
    const under = words.filter((i) => { if (i !== end && (X(i) - last < room || X(end) - X(i) < room)) return false; last = X(i); return true; });
    const side = (i) => (n > 1 && X(i) < 4 ? "l" : n > 1 && X(i) > 96 ? "r" : "");
    // The last one's words stay clear of the line they are compared with, below it
    // where there is room: near the bottom they would be on the words under it.
    // The others stand on the side of their dot the line leaves free.
    const ROOM = 80, next = (i) => [pts[i - 1], pts[i + 1]].filter((x) => x?.v != null).map((x) => x.v - pts[i].v), below = (i) => { const l = next(i); const up = Math.max(...l), down = Math.min(...l), dashed = o.mean ? Y(o.mean.y) - Y(pts[i].v) : 0; return l.length > 1 && up > 0 && up > -down && (down >= 0 || !(dashed > 0 && dashed < 12)); };
    const low = (p, i) => (p.v != null && Y(p.v) <= ROOM && (i === n - 1 ? o.mean && p.v < o.mean.y : o.big && below(i)) ? "low" : "");
    return `<div class="pt ${o.tone || ""} ${o.big ? "big" : ""} ${n > (o.big ? 60 : o.room ? 30 : 16) ? "many" : ""}" ${o.big ? `tabindex="0" role="slider" aria-label="${esc(o.name)}" aria-valuemin="1" aria-valuemax="${n}"` : `role="img" aria-label="${esc(o.name)}"`}>
      ${(o.ticks || []).map((t) => `<hr style="top:${Y(t.y)}%">${t.l ? `<span class="pt-y" style="top:${Y(t.y)}%">${t.l}</span>` : ""}`).join("")}
      ${o.mean ? `<hr class="mean" style="top:${Y(o.mean.y)}%"><span class="pt-m" style="top:${Y(o.mean.y)}%">${o.mean.l}</span>` : ""}
      ${line(pts, o)}<u hidden></u>
      ${pts.map((p, i) => ({ p, i, y: p.v == null ? (p.out ? stand(pts, i) : null) : p.v })).map(({ p, i, y }) => `<i class="${p.v == null ? (y == null && !p.out ? "none" : `out ${p.hot ? "hot" : ""}`) : `${p.hot ? "hot" : ""} ${p.part ? "part" : ""}`}" style="left:${X(i)}%;top:${y == null ? (p.out ? 50 : 100) : Y(y)}%" data-tip="${esc(p.tip || "")}"${p.go ? ` data-go="${esc(p.go)}"` : ""}>${p.l ? `<b class="${side(i)} ${low(p, i)}">${p.l}</b>` : ""}</i>`).join("")}
      ${under.map((i) => `<span class="pt-x ${side(i)}" style="left:${X(i)}%">${pts[i].x}</span>`).join("")}<div class="pt-tip" hidden></div></div>`;
  }
  // Which of the words under it stay when they would touch: every second, every third
  // and so on, always the first and the last. at: [left, right] of each, in pixels.
  function keep(at, gap = 8) {
    const end = at.length - 1, clear = (l) => l.every((k, j) => !j || at[l[j - 1]][1] + gap <= at[k][0]);
    for (let k = 1; k < end; k++) {
      const l = at.map((_, i) => i).filter((i) => i < end && i % k === 0); if (!clear(l)) continue;
      while (l.length > 1 && !clear([l.at(-1), end])) l.pop();
      return [...l, end];
    }
    return end > 0 ? [0, end] : [0];
  }
  // Only how wide they come out says it: another window, other letters.
  function fit(el) {
    const l = [...el.querySelectorAll(".pt-x")]; if (l.length < 3) return;
    for (const w of l) w.hidden = false; const at = l.map((w) => { const r = w.getBoundingClientRect(); return [r.left, r.right]; }); if (!at[0][1]) return;
    const k = keep(at); l.forEach((w, i) => (w.hidden = !k.includes(i)));
  }
  // The mouse anywhere over it takes the nearest one, and a click goes there. On a
  // small one, which is part of a link, only where that one leads somewhere. The
  // arrow keys and Enter do the same on a large one.
  function wire(el, go) {
    const dots = [...el.querySelectorAll("i[data-tip]")], tip = el.querySelector(".pt-tip"), bar = el.querySelector("u"), big = el.classList.contains("big"); let on = -1;
    if (el.querySelectorAll(".pt-x").length > 2) { fit(el); new ResizeObserver(() => fit(el)).observe(el); document.fonts.ready.then(() => fit(el)); }
    function show(i) {
      i = Math.max(0, Math.min(dots.length - 1, i));
      if (i === on) return;
      dots[on]?.classList.remove("on"); on = i;
      const d = dots[i], w = el.clientWidth, x = (parseFloat(d.style.left) / 100) * w, y = (parseFloat(d.style.top) / 100) * el.clientHeight;
      d.classList.add("on"); tip.innerHTML = d.dataset.tip; tip.hidden = bar.hidden = false; bar.style.left = d.style.left;
      el.style.cursor = big ? (d.dataset.go ? "pointer" : "default") : "";
      tip.style.left = Math.max(-14, Math.min(w - tip.offsetWidth + 14, x - tip.offsetWidth / 2)) + "px";
      tip.style.top = y - tip.offsetHeight - 14 + "px";
      if (big) { el.setAttribute("aria-valuenow", i + 1); el.setAttribute("aria-valuetext", tip.innerText); }
    }
    const hide = () => { dots[on]?.classList.remove("on"); on = -1; tip.hidden = bar.hidden = true; };
    el.addEventListener("pointermove", (e) => { const b = el.getBoundingClientRect(); show(Math.round(((e.clientX - b.left) / b.width) * (dots.length - 1))); });
    el.addEventListener("pointerleave", hide);
    if (!big) { el.addEventListener("click", (e) => { const to = dots[on]?.dataset.go; if (!to || e.ctrlKey || e.shiftKey) return; e.preventDefault(); go(to); }); return; }
    const open = () => { const to = dots[on]?.dataset.go; if (to) go(to); };
    el.onclick = open; el.onblur = hide; el.onfocus = () => el.matches(":focus-visible") && show(dots.length - 1);
    el.onkeydown = (e) => { const to = { ArrowLeft: (on < 0 ? dots.length : on) - 1, ArrowRight: on < 0 ? dots.length - 1 : on + 1, Home: 0, End: dots.length - 1 }[e.key]; if (to != null) show(to); else if (e.key === "Enter") open(); else return; e.preventDefault(); };
  }
  return { html, line, wire, keep };
})();
if (typeof module !== "undefined") module.exports = { Plot };
