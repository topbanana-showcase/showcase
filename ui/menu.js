"use strict";
// The app's small menu: under the arrow beside Copy for Discord, and where you right-click a game or
// a highlight. Every line does what it says at once.
const Menu = (() => {
  // at: a button it hangs under, or { x, y }. items: { k, label, small, off, act }, null: a line between two.
  function open(at, items, keys) {
    $(".cp-menu")?.remove(); const el = document.createElement("div"); el.className = "cp-menu"; el.popover = "auto"; el.setAttribute("role", "menu");
    el.innerHTML = items.map((x) => (x ? `<button role="menuitem" data-k="${x.k}" ${x.off ? "disabled" : ""}><b>${x.label}</b>${x.small ? `<small>${x.small}</small>` : ""}</button>` : '<i role="separator"></i>')).join("");
    const b = at.getBoundingClientRect ? at : null; b ? b.after(el) : document.body.append(el); el.showPopover();
    const r = b ? b.getBoundingClientRect() : null, w = el.offsetWidth, h = el.offsetHeight, over = (y, up) => (y + h > innerHeight - 8 ? Math.max(8, up) : y);
    el.style.left = Math.max(8, Math.min(innerWidth - w - 8, b ? r.right - w : at.x)) + "px"; el.style.top = (b ? over(r.bottom + 6, r.top - 6 - h) : over(at.y, at.y - h)) + "px";
    el.ontoggle = (e) => { if (e.newState === "closed") el.remove(); };
    const list = $$("button", el), by = (d) => { const l = list.filter((x) => !x.disabled), i = l.indexOf(document.activeElement); l.at(i < 0 ? (d > 0 ? 0 : -1) : (i + d) % l.length)?.focus(); };
    el.onkeydown = (e) => { if (e.key === "ArrowDown" || e.key === "ArrowUp") { e.preventDefault(); by(e.key === "ArrowDown" ? 1 : -1); } if (e.key !== "Escape" && e.key !== "Tab") e.stopPropagation(); };
    el.onclick = (e) => { e.stopPropagation(); const x = items.find((x) => x && x.k === e.target.closest("button")?.dataset.k); if (!x || x.off) return; el.hidePopover(); el.remove(); if (e.detail) document.activeElement?.blur(); x.act(); };
    if (keys) by(1);
    return el;
  }

  // ---- the right mouse button ----
  const GAME = ".hm-card[data-game], .gl[data-id]", CLIP = "[data-hl], .hm-pick [data-goes], .hm-hero [data-goes], .strip [data-to]";
  const session = (id) => (state.sessions || []).find((s) => s.id === id);
  function clip(el) {
    const id = el.dataset.hl || el.dataset.goes || el.dataset.to, k = id.lastIndexOf(":"), s = session(id.slice(0, k)), m = s?.moments?.find((m) => m.at_ms === Number(id.slice(k + 1))); if (!m) return null;
    const x = { s, m }, off = !!state.clipping || (s.footage_deleted && !m.saved), rm = $(".hs-x", el); // on Saved its X asks first
    return [
      // On its game's page it's a click.
      el.matches(".strip *") ? { k: "open", label: "Play it", act: () => el.click() } : { k: "open", label: "Open it in its game", act: () => { Home.stop(); One.open(x, [x]); } },
      { k: "save", label: m.saved ? "Remove from Saved" : "Save highlight", act: async () => (rm ? rm.click() : Picks.save(s.id, m, m.saved && s.footage_deleted ? await BestMoments.view(s) : null)) },
      { k: "copy", label: "Copy for Discord", off, act: () => Picks.make(x, true) }, { k: "file", label: "Export", off, act: () => Picks.make(x, false) },
    ];
  }
  function game(el) {
    const id = el.dataset.game || el.dataset.id, s = session(id), live = id === state.status?.live?.id, rm = $(".hs-x", el); if (!s) return null;
    return [
      { k: "open", label: "Open", act: () => { state.plays = id; location.hash = "#/game/" + encodeURIComponent(id); } },
      !live && (s.kept || s.footage_bytes) ? { k: "save", label: s.kept ? "Remove from Saved" : "Save game", act: () => (rm ? rm.click() : keepGame(id, !s.kept)) } : undefined,
      ...(live ? [] : [null, { k: "del", label: "Delete", act: () => deleteGame(id) }]),
    ].filter((x) => x !== undefined);
  }
  // True: a menu of ours came up.
  function right(e) {
    const on = (q) => e.target.closest?.(q), c = on(CLIP), g = !c && on(GAME), items = c ? clip(c) : g ? game(g) : null; if (!items) return false;
    // From the keyboard it comes up over what it is for.
    const keys = !e.clientX && !e.clientY, r = (c || g).getBoundingClientRect(); open(keys ? { x: r.left + 20, y: r.top + 20 } : { x: e.clientX, y: e.clientY }, items, keys); return true;
  }
  return { open, right };
})();
if (typeof module !== "undefined") module.exports = { Menu };
