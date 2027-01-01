// The start (the owner, 30 December): the logo comes up, all of it is pressed like a button, and
// you fly in through its white bar, where Home is, and Home comes towards you.
// Only when someone launches the app (the owner: "for nothing else"): the page is loaded once, and
// closing the window only hides it. Not when it comes back by itself after an update (main.rs,
// `come_back`), for a window nobody sees, during a match or with reduced motion. Nothing is kept waiting for it: a click or a key ends it at once, and it
// opens after WAIT even if Home isn't drawn yet.
const Start = (() => {
  const WAIT = 2000, COME = 260, REST = 200, ZOOM = 130, OPEN = 890, HOME = [250, 1070]; // ms, the last three from the press on
  // The logo of the top bar (index.html), its middle, and the middle and the corners of its white bar.
  const GRAY = "M15.00 10.07A1.20 1.20 0 0 1 16.80 9.03L23.64 12.94A1.20 1.20 0 0 1 24.20 14.29L17.36 40.06A1.20 1.20 0 0 1 15.00 39.75Z", WHITE = "M28.38 17.38A1.20 1.20 0 0 1 30.14 16.65L37.53 20.88A1.20 1.20 0 0 1 38.10 22.23L31.78 46.00A1.20 1.20 0 0 1 31.22 46.73L21.18 52.47A1.20 1.20 0 0 1 19.42 51.12Z", GOLD = "M42.27 25.32A1.20 1.20 0 0 1 44.03 24.59L55.18 30.96A1.20 1.20 0 0 1 55.18 33.04L40.04 41.69A1.20 1.20 0 0 1 38.28 40.34Z";
  const MID = [35.25, 30.75], BAR = [28.75, 34.6], CORNERS = [[29.5, 16.4], [38.2, 21.3], [31.5, 46.6], [19.6, 53]];
  let end; const done = new Promise((r) => (end = r));
  if (window.cameBack || !/^(#\/?)?$/.test(location.hash) || document.hidden || !document.body.animate || !innerWidth || matchMedia("(prefers-reduced-motion: reduce)").matches) { end(); return { done, open() {}, skip() {} }; }

  const W = innerWidth, H = innerHeight, S = Math.max(4.4, Math.min(8, H * .00605)); // S: pixels to one of the logo's units
  const box = document.createElement("div"); box.id = "start"; box.setAttribute("aria-hidden", "true");
  const put = (x, y, s) => `translate(${x} ${y}) scale(${s}) translate(${-BAR[0]} ${-BAR[1]})`, spot = (s) => [W / 2 + (BAR[0] - MID[0]) * S * s, H / 2 + (BAR[1] - MID[1]) * S * s];
  box.innerHTML = `<i></i><svg viewBox="0 0 ${W} ${H}"><g transform="${put(...spot(1), S)}"><path fill="#807a8c" d="${GRAY}"/><path fill="#ffffff" d="${WHITE}"/><path fill="#f5c33b" d="${GOLD}"/></g></svg>`;
  document.body.prepend(box);
  const [page, svg] = box.children, logo = svg.firstChild, white = logo.children[1];
  const part = (t, a, b) => Math.max(0, Math.min(1, (t - a) / (b - a))), soft = (p) => 1 - (1 - p) ** 3, both = (p) => (p < .5 ? 2 * p * p : 1 - 2 * (1 - p) ** 2);
  const full = Math.log((W + H * .3) * 1.22 / (8.6 * S)); // this large, the white bar is past every edge of the window
  const come = svg.animate([{ opacity: 0, transform: "scale(.86)" }, { opacity: 1, transform: "none" }], { duration: COME, easing: "cubic-bezier(.2,.7,.2,1)", fill: "both" });

  let gone = false, opens = false, home = [];
  const plain = () => { for (const e of home) e.style.transform = e.style.transformOrigin = e.style.willChange = ""; home = []; };
  const off = () => { if (gone) return; gone = true; box.remove(); for (const k of ["pointerdown", "keydown"]) window.removeEventListener(k, skip, true); end(); };
  function skip() { off(); plain(); }
  // How it looks t ms after the press began.
  function show(t) {
    if (!gone) {
      const s = 1 - .14 * (t < 110 ? soft(part(t, 0, 110)) : 1 - soft(part(t, 110, 230))), z = s * Math.exp(full * both(part(t, ZOOM, OPEN))), [x, y] = spot(s);
      logo.setAttribute("transform", put(x, y, z * S)); white.setAttribute("opacity", 1 - part(z, 1.25, 2.6));
      const hole = CORNERS.map(([a, b]) => `${x + (a - BAR[0]) * z * S}px ${y + (b - BAR[1]) * z * S}px`);
      if (z > 1.25) page.style.clipPath = `polygon(evenodd, 0 0, 100% 0, 100% 100%, 0 100%, 0 0, ${hole.join(", ")}, ${hole[0]})`;
    }
    for (const e of home) e.style.transform = `scale(${.8 + .2 * soft(part(t, ...HOME))})`;
  }
  function open() {
    if (gone || opens) return; opens = true;
    home = [...document.querySelectorAll("body > header, body > main")];
    for (const e of home) { e.style.willChange = "transform"; e.style.transformOrigin = `${W / 2 - e.offsetLeft}px ${H / 2 - e.offsetTop}px`; }
    // A picture that took long doesn't make it jump: it goes on from where it was.
    let t = 0, last = performance.now();
    const step = (now) => { if (gone && !home.length) return; t += Math.min(34, Math.max(0, now - last)); last = now; show(t); if (t >= OPEN) off(); if (t >= HOME[1]) return plain(); requestAnimationFrame(step); };
    requestAnimationFrame(step);
  }
  for (const k of ["pointerdown", "keydown"]) window.addEventListener(k, skip, true);
  const rested = come.finished.then(() => new Promise((r) => setTimeout(r, REST)));
  setTimeout(open, WAIT);
  // `drawn`: the first page. Two pictures later it's really there, and what drew it is out of the way.
  return { done, skip, open: (drawn) => Promise.all([rested, drawn]).catch(() => {}).then(() => requestAnimationFrame(() => requestAnimationFrame(open))) };
})();
