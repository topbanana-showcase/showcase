"use strict";
// A line over time, small or large. Nothing is measured before it's drawn: all
// places are in percent, so it follows the window by itself.
const Plot = (() => {
  // pts: { v (null: not known, its place stays empty), x (the words under it),
  // l (the words over it), tip, go (where a click leads), hot (the last night), won }
  // o: { name, min, max, ticks: [{ y, l }], mean: { y, l }, big, room (percent between two words) }
  const at = (pts, o) => { const n = pts.length, lo = o.min || 0; return { X: (i) => (n < 2 ? 50 : (i / (n - 1)) * 100), Y: (v) => 100 - ((Math.min(v, o.max) - lo) / (o.max - lo)) * 100 }; };
  // The full line joins neighbours, the dotted one goes over what isn't known.
  function line(pts, o) {
    const { X, Y } = at(pts, o); let full = "", gap = "", was = null;
    pts.forEach((p, i) => {
      if (p.v == null) return;
      const to = `${X(i).toFixed(2)} ${Y(p.v).toFixed(2)}`;
      if (was != null) { const d = `M${X(was).toFixed(2)} ${Y(pts[was].v).toFixed(2)}L${to}`; if (was === i - 1) full += d; else gap += d; }
      was = i;
    });
    return `<svg viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true"><path d="${full}"/>${gap ? `<path class="gap" d="${gap}"/>` : ""}</svg>`;
  }
  function html(pts, o) {
    const { X, Y } = at(pts, o), n = pts.length;
    // Words under it that would touch the ones before them, or the last ones, are left out.
    const room = o.room || (o.big ? 6 : 22), words = pts.map((p, i) => (p.x ? i : -1)).filter((i) => i >= 0), end = words.at(-1); let last = -99;
    const under = words.filter((i) => { if (i !== end && (X(i) - last < room || X(end) - X(i) < room)) return false; last = X(i); return true; });
    const side = (i) => (n > 1 && X(i) < 4 ? "l" : n > 1 && X(i) > 96 ? "r" : "");
    // The last one's words stay clear of the line they are compared with.
    const low = (p, i) => (o.mean && i === n - 1 && p.v < o.mean.y ? "low" : "");
    return `<div class="pt ${o.big ? "big" : ""} ${n > (o.big ? 60 : o.room ? 30 : 16) ? "many" : ""}" ${o.big ? `tabindex="0" role="slider" aria-label="${esc(o.name)}" aria-valuemin="1" aria-valuemax="${n}"` : `role="img" aria-label="${esc(o.name)}"`}>
      ${(o.ticks || []).map((t) => `<hr style="top:${Y(t.y)}%">${t.l ? `<span class="pt-y" style="top:${Y(t.y)}%">${t.l}</span>` : ""}`).join("")}
      ${o.mean ? `<hr class="mean" style="top:${Y(o.mean.y)}%"><span class="pt-m" style="top:${Y(o.mean.y)}%">${o.mean.l}</span>` : ""}
      ${line(pts, o)}<u hidden></u>
      ${pts.map((p, i) => `<i class="${p.v == null ? "none" : `${p.hot ? "hot" : ""} ${p.won ? "won" : ""}`}" style="left:${X(i)}%;top:${p.v == null ? 100 : Y(p.v)}%" data-tip="${esc(p.tip || "")}"${p.go ? ` data-go="${esc(p.go)}"` : ""}>${p.l ? `<b class="${side(i)} ${low(p, i)}">${p.l}</b>` : ""}</i>`).join("")}
      ${under.map((i) => `<span class="pt-x ${side(i)}" style="left:${X(i)}%">${pts[i].x}</span>`).join("")}<div class="pt-tip" hidden></div></div>`;
  }
  // The mouse anywhere over it takes the nearest one. On a large one a click goes
  // there; the arrow keys and Enter do the same.
  function wire(el, go) {
    const dots = [...el.querySelectorAll("i[data-tip]")], tip = el.querySelector(".pt-tip"), bar = el.querySelector("u"), big = el.classList.contains("big"); let on = -1;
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
    if (!big) return;
    const open = () => { const to = dots[on]?.dataset.go; if (to) go(to); };
    el.onclick = open; el.onblur = hide; el.onfocus = () => el.matches(":focus-visible") && show(dots.length - 1);
    el.onkeydown = (e) => { const to = { ArrowLeft: (on < 0 ? dots.length : on) - 1, ArrowRight: on < 0 ? dots.length - 1 : on + 1, Home: 0, End: dots.length - 1 }[e.key]; if (to != null) show(to); else if (e.key === "Enter") open(); else return; e.preventDefault(); };
  }
  return { html, line, wire };
})();
if (typeof module !== "undefined") module.exports = { Plot };
