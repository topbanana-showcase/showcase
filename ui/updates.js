// The app's own updates (app/src/updates.rs). The app looks, downloads and
// decides when; the page shows how far it is (Settings, under the menu) and says when
// someone is here, so that the window isn't closed under their hands.
const Updates = (() => {
  // now: what the app says ({ now, state, version, asked }); null: no updates here;
  // undefined: it hasn't answered yet.
  // can: whether it can look now. playing: THE FINALS is open.
  const me = { now: undefined, start, line, sign, paint, can: (u, playing) => !playing && u.state !== "looking" };
  // Said at most every 20 seconds. A video that is watched counts too; the
  // silent ones on Home, Highlights and in Settings play by themselves.
  let said = 0;
  const used = () => { const t = Date.now(); if (t - said < 20e3) return; said = t; invoke("window_used").catch(() => {}); };
  const watched = () => $$("video").some((v) => !v.paused && !v.closest(".hm-hero, .hl-big:not(.on), .se-diff"));
  async function start() {
    try { me.now = await invoke("get_update"); } catch {}
    SettingsPage.refresh(); paint(); if (!me.now) return;
    // The app gives up looking when THE FINALS starts: nothing went wrong then.
    listen("update", (e) => { const u = e.payload; me.now = u.state === "failed" && state.status?.game_running ? { ...u, state: "idle" } : u; SettingsPage.refresh(); paint(); });
    for (const ev of ["pointermove", "pointerdown", "wheel", "keydown"]) document.addEventListener(ev, used, { capture: true, passive: true });
    setInterval(() => { if (watched()) used(); }, 30e3);
  }
  // The sign at the top of every page while a new version waits. on: it goes in by itself.
  const goes = (u, on, playing) => playing && (u.asked || on);
  function sign(u, on, playing) {
    if (u?.state !== "ready") return "";
    if (goes(u, on, playing)) return `<span><b>${esc(u.version)}</b> goes in when you close THE FINALS</span>`;
    return u.asked ? `<span><b>${esc(u.version)}</b> goes in now</span>` : `<b>${esc(u.version)} is ready</b><button class="btn small primary">Update now</button>`;
  }
  function paint() {
    const el = $("#new-version"), html = sign(me.now, state.settings?.auto_update !== false, !!state.status?.game_running); if (el._html === html) return;
    el._html = html; el.innerHTML = html; el.hidden = !html;
    const b = $("button", el); if (b) b.onclick = () => invoke("install_update").catch((e) => toast(esc(e)));
  }
  // What it says under the version. on: it updates by itself.
  function line(u, on, playing) {
    if (u.state === "ready") return `Version ${esc(u.version)} is ready.${goes(u, on, playing) ? " It goes in when you close THE FINALS." : u.asked ? (" It goes in as soon as the app has finished what it's doing.") : on ? " It goes in when you're not playing." : ""}`;
    if (playing) return "The app doesn't look for updates while you play.";
    return { looking: "Looking for a new version…", newest: "This is the newest version.", failed: "That didn't work. Check your internet, or try again later." }[u.state] || (on ? "Updates itself when you're not playing." : "Doesn't update by itself.");
  }
  return me;
})();
if (typeof module !== "undefined") module.exports = { Updates };
