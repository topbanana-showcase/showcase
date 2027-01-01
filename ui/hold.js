"use strict";
// Held down on the video: on its right half it plays at 2x, on its left half it goes back
// as fast, for as long as you hold it. Then it goes on as before. A short click still plays
// or stops it. The same in every player: a game, a highlight and the montage.
const Hold = (() => {
  const LONG = 350, FAST = 2, FAR = 12; // ms until a press is held; how fast; px the mouse may move meanwhile
  const ARROWS = '<svg viewBox="0 0 24 24" width="24" height="24" fill="currentColor" aria-hidden="true"><path d="M2 4.5 12 12 2 19.5zM12 4.5 22 12 12 19.5z"/></svg>';
  // side: 1 on, -1 back. Gives back what ends it.
  function begin(box, side) {
    const f = footage, v = f.v, was = v.paused, match = Banner.matches(), rate = f.rush ? 1 : v.playbackRate || 1, fast = side < 0 || rate < FAST ? FAST : Math.min(4, rate * 2);
    const sign = document.createElement("div"); sign.className = "held" + (side < 0 ? " back" : ""); sign.innerHTML = `${ARROWS}<b>${fast}x</b>`; box.append(sign);
    // A film has its own way to do it (film.js); a game's video only has its speed.
    if (f.rush) f.rush(side * fast); else if (side < 0) Reel.back(fast); else v.playbackRate = fast;
    if (side > 0 && was) f.play();
    return () => {
      sign.remove(); const here = footage === f, go = here && !was && match === Banner.matches(); // a match that began meanwhile keeps it still
      if (f.rush) { f.rush(0); if (here && side < 0 && go) f.play(); } else if (side < 0) Reel.back(0, go); else v.playbackRate = rate;
      if (here && side > 0 && was) v.pause();
    };
  }
  function wire(box) {
    let timer = 0, end = null, held = false;
    const stop = () => { clearTimeout(timer); for (const k of ["pointerup", "pointercancel"]) document.removeEventListener(k, stop, true); removeEventListener("blur", stop); box.onpointermove = null; const e = end; end = null; e?.(); };
    box.onpointerdown = (e) => {
      stop(); held = false; if (e.button || e.target.closest("button, a") || !footage?.chunks.length) return;
      const r = box.getBoundingClientRect(), side = e.clientX < r.left + r.width / 2 ? -1 : 1, x = e.clientX, y = e.clientY;
      timer = setTimeout(() => { if (!box.isConnected || !footage?.chunks.length) return stop(); held = true; end = begin(box, side); }, LONG);
      box.onpointermove = (m) => { if (!end && Math.hypot(m.clientX - x, m.clientY - y) > FAR) stop(); };
      for (const k of ["pointerup", "pointercancel"]) document.addEventListener(k, stop, true); addEventListener("blur", stop);
    };
    // Letting go is no click.
    if (!box._hold) { box._hold = true; box.addEventListener("click", (e) => { if (held) { held = false; e.stopImmediatePropagation(); } }, true); }
  }
  return { wire };
})();
if (typeof module !== "undefined") module.exports = { Hold };
