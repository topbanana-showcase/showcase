// The app's own updates (app/src/updates.rs). The app looks, downloads and
// decides when; the page shows how far it is (Settings, Advanced) and says when
// someone is here, so that the window isn't closed under their hands.
const Updates = (() => {
  // now: what the app says ({ now, state, version, asked }); null: no updates here.
  const me = { now: null, start, line };
  // Said at most every 20 seconds. A video that is watched counts too; the
  // silent ones on Home, Highlights and in Settings play by themselves.
  let said = 0;
  const used = () => { const t = Date.now(); if (t - said < 20e3) return; said = t; invoke("window_used").catch(() => {}); };
  const watched = () => $$("video").some((v) => !v.paused && !v.closest(".hm-hero, .hl-big:not(.on), .se-diff"));
  async function start() {
    try { me.now = await invoke("get_update"); } catch {}
    if (!me.now) return;
    listen("update", (e) => { me.now = e.payload; SettingsPage.refresh(); });
    for (const ev of ["pointermove", "pointerdown", "wheel", "keydown"]) document.addEventListener(ev, used, { capture: true, passive: true });
    setInterval(() => { if (watched()) used(); }, 30e3);
    const v = await invoke("newly_updated").catch(() => null); if (!v) return;
    // The window came back by itself: said once someone looks.
    const say = () => toast(`The app was updated to version ${esc(v)}.`);
    document.hasFocus() ? say() : window.addEventListener("focus", say, { once: true });
  }
  // The row's second line. on: "Updates itself"; playing: THE FINALS is open.
  function line(u, on, playing) {
    if (u.state === "ready") return `Version ${esc(u.version)} is ready.${u.asked ? (playing ? " It goes in once THE FINALS is closed." : " It goes in as soon as the app has finished what it's doing.") : on ? " It goes in when you're not playing." : ""}`;
    return { looking: "Looking for a new version…", newest: "This is the newest version.", failed: "That didn't work. Check your internet, then try again." }[u.state] || "";
  }
  return me;
})();
if (typeof module !== "undefined") module.exports = { Updates };
