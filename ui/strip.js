"use strict";
// THE ROW OF HIGHLIGHTS: what a game or a montage has to watch, all of it in one place. The
// first tile is the whole of it and always in reach; its highlights follow in the order they
// happened, and go to the side when there are more. The one that plays is lit. The mouse
// resting on one shows its clip, larger, without sound.
//   Strip.draw(host, { key, first, list, on, go, again, down }) gives back set(on).
//   first  { label, says?, style?, pic?(i), make?() -> scenes, title?, go }
//   list   [{ title, x, says?, off?, star?, pic?(i), style? }], x: { s, m } or null, off: why it can't be watched
//   on     the one that plays: -1 the first tile, null none of them, else its place in the list
//   key    the same key again: it stays where it was scrolled to
//   again  a click on the one that plays counts too
//   down   the tiles stand below each other, as wide as their place: no larger picture then
// The wheel over them goes through them, a tile at a time, and leaves the page where it is.
const Strip = (() => {
  let was = { key: null, at: 0 }, page = -1e9; // page: when the wheel last moved the page
  const name = (t, says) => `<span>${esc(t)}${says ? `<small>${esc(says)}</small>` : ""}</span>`;
  const tile = (t, i) => `<button data-i="${i}" ${t.x ? `data-to="${esc(BestMoments.idOf(t.x))}"` : ""} style="${t.style ?? (t.x ? esc(mapVars(mapLook(t.x.s.map, t.x.s.id))) : "")}" ${t.off ? `class="off" title="${esc(t.off)}"` : ""}><i class="shot"></i>${t.star ? Picks.BEST : ""}${name(t.title, t.says)}</button>`;
  function draw(host, o) {
    const { first, list, down } = o, same = o.key != null && was.key === o.key, stood = was.at;
    host.innerHTML = `<div class="h-recent sp-one"><button ${first.title ? `title="${esc(first.title)}"` : ""} style="${first.style || ""}"><i class="shot"></i>${name(first.label, first.says)}</button></div><div class="sp-box"><div class="h-recent sp-row">${list.map(tile).join("")}</div>${down ? "" : '<button class="sp-more back" aria-label="Earlier highlights" tabindex="-1"></button><button class="sp-more on" aria-label="More highlights" tabindex="-1"></button>'}</div>`;
    host.classList.toggle("down", !!down);
    const one = $(".sp-one > button", host), row = $(".sp-row", host), b = $$(".sp-row > button", host); let lit;
    one.onclick = () => { if (lit !== -1 || o.again) first.go(); };
    b.forEach((e, i) => (e.onclick = () => { if (list[i].off) toast(esc(list[i].off)); else if (lit !== i || o.again) o.go(i); }));
    // Its pictures, and its clip when the mouse rests on it.
    first.pic?.($(".shot", one)); BestMoments.pictures(b.flatMap((e, i) => (list[i].x && !list[i].pic ? [[$(".shot", e), list[i].x]] : [])), $("main")); b.forEach((e, i) => list[i].pic?.($(".shot", e)));
    if (first.make) shows(host, one, down, first.make);
    b.forEach((e, i) => { const { x, off } = list[i]; if (x && !off) shows(host, e, down, async () => Banner.seconds(x.m, await BestMoments.view(x.s))); });
    // More of them than fit: they run out at the side, and the arrow there goes on.
    const step = (d) => row.scrollBy({ left: d * Math.max(row.clientWidth * .8, 160), behavior: Motion.off() ? "auto" : "smooth" }), ends = () => { const l = row.scrollLeft, r = row.scrollWidth - row.clientWidth; host.classList.toggle("more-l", l > 4); host.classList.toggle("more-r", l < r - 4); if (host.isConnected) was = { key: o.key, at: down ? row.scrollTop : l }; };
    if (!down) { $(".sp-more.back", host).onclick = () => step(-1); $(".sp-more.on", host).onclick = () => step(1); }
    if (!down) wheel(row);
    if (same) row[down ? "scrollTop" : "scrollLeft"] = stood;
    row.onscroll = ends; host._eye?.disconnect(); // Its room can change right after: the one that plays stays in sight then.
    const size = () => row.clientWidth + "," + row.clientHeight; let had = size();
    (host._eye = new ResizeObserver(() => { const is = size(); if (is !== had && b[lit] && row.clientWidth) into(row, b[lit], down, false); had = is; ends(); })).observe(row); ends();
    const set = (on, smooth = true) => {
      if (on === lit) return; lit = on; const e = on === -1 ? one : b[on]; for (const t of [one, ...b]) if (t === e) t.setAttribute("aria-current", "true"); else t.removeAttribute("aria-current");
      if (b[on]) into(row, b[on], down, smooth);
    };
    set(o.on, same); return set;
  }
  // The wheel over the row: it stays the row's at both ends, or the page would jump away there. With
  // all of them in view, or while the page itself was on its way as they came under the mouse, it's the page's.
  function wheel(row) {
    let to = null, last = 0; document.addEventListener("wheel", away, { capture: true, passive: true });
    row.addEventListener("wheel", (e) => {
      const max = row.scrollWidth - row.clientWidth, now = e.timeStamp; if (e.ctrlKey || e.shiftKey || Math.abs(e.deltaX) > Math.abs(e.deltaY)) return;
      if (max < 2 || now - page < 250) { page = now; return; }
      e.preventDefault(); const tile = row.firstElementChild.offsetWidth + 8, by = e.deltaMode ? Math.sign(e.deltaY) * tile : (e.deltaY / 100) * tile;
      to = Math.max(0, Math.min(max, (to != null && now - last < 400 ? to : row.scrollLeft) + by)); last = now; row.scrollTo({ left: to, behavior: Motion.off() ? "auto" : "smooth" });
    }, { passive: false });
  }
  const away = (e) => { if (!e.target.closest?.(".strip .sp-row")) page = e.timeStamp; };
  // In view, with a piece of the one beside it. Only the row moves, never the page.
  function into(row, e, down, smooth) {
    const [p, s, c] = down ? ["offsetTop", "offsetHeight", "clientHeight"] : ["offsetLeft", "offsetWidth", "clientWidth"], k = down ? "scrollTop" : "scrollLeft", rest = Math.min(48, Math.max(0, (row[c] - e[s]) / 2)), a = e[p] - rest, z = e[p] + e[s] + rest - row[c];
    const to = row[k] > a ? a : row[k] < z ? z : null; if (to == null) return; if (smooth && !Motion.off() && row.scrollTo) row.scrollTo({ [down ? "top" : "left"]: to, behavior: "smooth" }); else row[k] = to;
  }
  function shows(host, e, down, make) {
    if (down) { Banner.over(e, $(".shot", e), make); return; }
    const pop = document.createElement("i"); pop.className = "sp-pop"; pop.innerHTML = '<i class="sp-u"></i>'; host.append(pop);
    Banner.over(e, pop.firstChild, async () => {
      const h = host.getBoundingClientRect(), t = e.getBoundingClientRect(), w = pop.offsetWidth; pop.style.left = Math.max(0, Math.min(h.width - w, t.left - h.left + t.width / 2 - w / 2)) + "px";
      pop.firstChild.replaceChildren(...[...$(".shot", e).children].map((n) => { if (n.nodeName !== "CANVAS") return n.cloneNode(true); const c = document.createElement("canvas"); c.width = n.width; c.height = n.height; c.getContext("2d").drawImage(n, 0, 0); return c; })); // its picture until the clip is there
      return make();
    });
  }
  return { draw };
})();
if (typeof module !== "undefined") module.exports = { Strip };
