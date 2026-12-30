// "See the difference" in Settings: the same few seconds of the player's last
// game in two ways to save it, with a line to drag between them. The recording
// is there at once; the other one is made by the app (compare.rs) meanwhile.
// Under each side: "Use this one", which saves it as the setting.
const Compare = (() => {
  const LEVELS = { low: "Low", av1: "AV1", medium: "Medium", high: "High" };
  const key = (c) => `${c.height}-${c.fps}-${c.quality}`;
  const called = (c) => (c.smaller ? `${c.height}p, ${LEVELS[c.quality]}` : "As recorded");
  // What to begin with: the recording beside what is picked, or beside AV1,
  // the smallest that looks the part, while videos stay as recorded.
  function start(choices, now) {
    const full = choices.find((c) => !c.smaller), small = choices.filter((c) => c.smaller);
    return [full, small.find((c) => key(c) === key(now)) || small.find((c) => c.quality === "av1") || small[0]].map((c) => c && key(c));
  }
  // How to bring the second video back to the first, `off` seconds behind (+)
  // or ahead (-): a little faster or slower, or a jump when far off.
  const pace = (off) => (Math.abs(off) < 0.005 ? { rate: 1 } : Math.abs(off) < 0.4 ? { rate: 1 + Math.max(-0.25, Math.min(0.25, 4 * off)) } : { jump: true });

  let box = null, piece = null, sides = [], closing = null, at = 50, going = false, ready = false, turn = 0, used = null;
  const $in = (s) => box.querySelector(s);
  const seeked = (v, t) => new Promise((ok) => { const done = () => { v.removeEventListener("seeked", done); clearTimeout(late); ok(); }, late = setTimeout(done, 3000); v.addEventListener("seeked", done); v.currentTime = t; });

  function line(to) {
    at = Math.max(0, Math.min(100, to));
    const l = $in(".se-diff-line"); l.setAttribute("aria-valuenow", Math.round(at));
    $in(".se-diff-pic").style.setProperty("--at", at + "%");
  }
  function paint() {
    $in(".se-diff-pic").classList.toggle("ready", ready);
    $in(".se-diff-say").hidden = ready;
  }
  // Says at each side whether that is how videos are saved now.
  function using(now) {
    used = now && key(now);
    for (const s of sides) { const on = s.pick.value === used; s.use.textContent = on ? "\u2713 You're using this one" : "Use this one"; s.use.disabled = on; }
  }
  // `use`: the player wants this one from now on.
  function open(got, choices, now, gigs, failed, use) {
    piece = got; at = 50; going = !matchMedia("(prefers-reduced-motion: reduce)").matches; ready = false;
    const picked = start(choices, now), mine = (box = document.createElement("div"));
    const list = (i) => `<select aria-label="${i ? "Right" : "Left"} side">${choices.map((c) => `<option value="${key(c)}" ${key(c) === picked[i] ? "selected" : ""}>${called(c)}</option>`).join("")}</select>`;
    box.className = "se-diff";
    box.innerHTML = `<div class="se-diff-pic"><video muted playsinline preload="auto"></video><video muted playsinline preload="auto"></video><p class="se-diff-say" role="status"></p><i class="se-diff-line" role="slider" tabindex="0" aria-label="The line between the two" aria-valuemin="0" aria-valuemax="100"></i></div><div class="se-diff-bar">${[0, 1].map((i) => `<div>${list(i)}<b></b><button class="btn"></button></div>`).join("")}</div>`;
    sides = [...box.querySelectorAll("video")].map((v, i) => ({ v, from: 0, key: null, pick: box.querySelectorAll("select")[i], says: box.querySelectorAll("b")[i], use: box.querySelectorAll("button")[i] }));
    using(now);
    line(50); paint();
    sides.forEach((s) => { s.v.muted = true; s.pick.addEventListener("change", (e) => { e.stopPropagation(); using(choices.find((c) => key(c) === used)); load(choices, gigs, failed); }); s.use.addEventListener("click", () => use(choices.find((c) => key(c) === s.pick.value))); });
    const pic = $in(".se-diff-pic"), to = (e) => { const r = pic.getBoundingClientRect(); line(((e.clientX - r.left) / r.width) * 100); };
    let down = null;
    pic.addEventListener("pointerdown", (e) => { if (e.button) return; down = { x: e.clientX, moved: !!e.target.closest(".se-diff-line") }; pic.setPointerCapture(e.pointerId); });
    pic.addEventListener("pointermove", (e) => { if (!down) return; if (Math.abs(e.clientX - down.x) > 3) down.moved = true; if (down.moved && ready) to(e); });
    pic.addEventListener("pointerup", () => { if (down && !down.moved && ready) play(!going); down = null; });
    pic.addEventListener("pointercancel", () => { down = null; });
    $in(".se-diff-line").addEventListener("keydown", (e) => {
      const by = { ArrowLeft: -2, ArrowRight: 2, Home: -100, End: 100 }[e.key];
      if (by) { e.preventDefault(); line(at + by); } else if (e.key === " " || e.key === "Enter") { e.preventDefault(); if (ready) play(!going); }
    });
    load(choices, gigs, failed);
    const tick = setInterval(() => {
      if (box !== mine) return clearInterval(tick);
      if (!mine.isConnected) return close(); // another page
      if (!Seen.rest()) keep(); else sides.forEach((s) => s.v.pause()); // seen again, keep() plays on
    }, 40);
    return box;
  }
  // Both sides as picked. The first shows its picture as soon as it has one.
  async function load(choices, gigs, failed) {
    const mine = ++turn, here = () => mine === turn && box;
    ready = false; sides.forEach((s) => s.v.pause());
    $in(".se-diff-say").textContent = "Making the other one..."; paint();
    for (const s of sides) s.says.textContent = `${gigs(choices.find((c) => key(c) === s.pick.value)).toFixed(1)} GB a game`;
    try {
      for (const s of sides) {
        if (s.key === s.pick.value) { await seeked(s.v, s.from); if (!here()) return; continue; }
        const c = choices.find((x) => key(x) === s.pick.value), path = c.smaller ? await invoke("compare_make", { saveAs: { height: c.height, fps: c.fps, quality: c.quality } }) : null;
        if (!here()) return;
        s.from = path ? 0 : (piece.from_ms + 1) / 1000; s.key = null;
        await new Promise((ok, no) => { s.v.onloadeddata = ok; s.v.onerror = () => no("This one can't be played on this PC."); s.v.src = fileSrc(path || piece.path); });
        if (!here()) return;
        if (s.v.videoWidth) $in(".se-diff-pic").style.setProperty("--a", s.v.videoWidth / s.v.videoHeight); // as wide as the screen was
        await seeked(s.v, s.from);
        if (!here()) return;
        s.key = s.pick.value;
      }
    } catch (e) { if (here()) { $in(".se-diff-say").textContent = ""; failed(String(e)); } return; }
    ready = true; paint(); play(going);
  }
  // Paused, both are put on the same moment: a video stops a little beside the
  // one it says.
  function play(on) {
    going = on;
    if (on) return sides.forEach((s) => s.v.play().catch(() => {}));
    sides.forEach((s) => s.v.pause());
    const t = sides[0].v.currentTime - sides[0].from;
    sides.forEach((s) => seeked(s.v, s.from + t));
  }
  // From the start again at the end, and the second at the first's side.
  let again = false;
  async function keep() {
    if (!ready || !going || again) return;
    const [a, b] = sides, t = a.v.currentTime - a.from;
    if (t >= piece.len_ms / 1000 - 0.06 || a.v.ended) {
      again = true; const mine = turn;
      sides.forEach((s) => s.v.pause());
      await Promise.all(sides.map((s) => seeked(s.v, s.from)));
      again = false;
      if (box && mine === turn && going) play(true);
      return;
    }
    if (a.v.paused) a.v.play().catch(() => {}); // the page was drawn again around them
    if (b.v.paused && !b.v.ended) b.v.play().catch(() => {});
    const p = pace(t - (b.v.currentTime - b.from));
    if (p.jump && !b.v.seeking) b.v.currentTime = b.from + t; else if (p.rate) b.v.playbackRate = p.rate;
  }
  function close() {
    if (!box) return;
    turn++; for (const s of sides) { s.v.pause(); s.v.removeAttribute("src"); s.v.load(); }
    box.remove(); box = piece = null; sides = []; ready = again = false;
    closing = invoke("compare_close").catch(() => {});
  }
  return { open, close, using, start, pace, called, get box() { return box; }, get closing() { return closing; } };
})();
if (typeof module !== "undefined") module.exports = Compare;
