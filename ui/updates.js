// The app's own updates (app/src/updates.rs). The app looks, downloads and
// decides when; the page shows how far it is (Settings, under the menu) and says when
// someone is here, so that the window isn't closed under their hands.
const Updates = (() => {
  // now: what the app says ({ now, state, version, asked, before, by_hand, going_back, left, stuck, full }); null: no updates here;
  // undefined: it hasn't answered yet.
  // can: whether it can look now. playing: THE FINALS is open.
  const me = { now: undefined, start, line, sign, paint, look, backHtml, can: (u, playing) => !playing && u.state !== "looking" };
  // Said at most every 20 seconds. A video that is watched counts too; the
  // silent ones on Home, Highlights and in Settings play by themselves.
  let said = 0;
  const used = () => { const t = Date.now(); if (t - said < 20e3) return; said = t; invoke("window_used").catch(() => {}); };
  const watched = () => $$("video").some((v) => !v.paused && !v.closest(".hm-hero, .hl-big:not(.on), .se-diff"));
  async function start() {
    try { me.now = await invoke("get_update"); } catch {}
    SettingsPage.refresh(); paint(); if (me.now === null && state.report) Rounds.draw(state.report.view); // a game was open before that was known
    if (!me.now) return;
    // The app gives up looking when THE FINALS starts: nothing went wrong then.
    listen("update", (e) => { const u = e.payload; me.now = u.state === "failed" && state.status?.game_running ? { ...u, state: "idle" } : u; SettingsPage.refresh(); paint(); });
    for (const ev of ["pointermove", "pointerdown", "wheel", "keydown"]) document.addEventListener(ev, used, { capture: true, passive: true });
    setInterval(() => { if (watched()) used(); }, 30e3);
  }
  // The sign at the top of every page while a new version waits. on: it goes in by itself.
  // The one they went back from never does.
  const alone = (u, on) => on && u.version !== u.left, goes = (u, on, playing) => playing && (u.asked || alone(u, on));
  function sign(u, on, playing) {
    if (u?.state !== "ready" || u.going_back) return "";
    if (u.full) return `<span><b>${esc(u.version)}</b> needs more room on your drive</span>`;
    if (goes(u, on, playing)) return `<span><b>${esc(u.version)}</b> goes in when you close THE FINALS</span>`;
    return u.asked ? `<span><b>${esc(u.version)}</b> goes in now</span>` : `<b>${esc(u.version)} is ready</b><button class="btn small primary">Update now</button>`;
  }
  function paint() {
    const el = $("#new-version"), html = sign(me.now, state.settings?.auto_update !== false, !!state.status?.game_running); if (el._html === html) return;
    el._html = html; el.innerHTML = html; el.hidden = !html;
    const b = $("button", el); if (b) b.onclick = install;
  }
  const install = () => invoke("install_update").catch((e) => toast(esc(e)));
  // Big, once for each version, as soon as nothing else has their eyes; then
  // the sign at the top is what's left of it. Asked at every status.
  const KEY = "fr.newVersion"; let open = false;
  const popup = (u, on) => `<div class="nv"><h2 id="ask-t">A new version is ready</h2><p><b>Version ${esc(u.version)}</b></p><p>Updating closes the app for a few seconds. Not now? It waits at the top of the app${on ? ", and goes in by itself when you're not playing" : ""}.</p><div class="ask-btns"><button class="btn primary" value="now">Update now</button><button class="btn" value="" autofocus>Not now</button></div></div>`;
  async function look() {
    const u = me.now;
    if (open) { if (state.status?.game_running) $("dialog.wn[open]")?.close("later"); return; }
    if (u?.state !== "ready" || u.asked || u.going_back || u.full || u.left || !WhatsNew.free()) return; // who went back did so on purpose: the sign at the top is enough
    try { if (localStorage.getItem(KEY) === u.version) return; } catch { return; }
    open = true; const pick = await WhatsNew.show(popup(u, state.settings?.auto_update !== false)); open = false;
    if (pick === "later") return; // THE FINALS started: again after it
    try { localStorage.setItem(KEY, u.version); } catch {}
    if (pick === "now") install();
  }
  // "Go back": what happens then. The version before stands in Settings under the button for updates.
  function backHtml(u) { return `<h2 id="ask-t">Go back to ${esc(u.before)}?</h2><p>The app closes for a few seconds and opens again as ${esc(u.before)}. Your games, videos and settings stay.</p><p>${u.by_hand ? `It doesn't update by itself then. When you want a newer version, press <b>Look for updates</b> here.` : `${esc(u.now)} doesn't go in again by itself. The next version does.`}</p><div class="ask-btns"><button class="btn primary" value="back">Go back</button><button class="btn ghost" value="" autofocus>Cancel</button></div>`; }
  // What it says under the version. on: it updates by itself.
  function line(u, on, playing) {
    if (u.going_back) return playing ? `Goes back to ${esc(u.before)} when you close THE FINALS.` : `Goes back to ${esc(u.before)} as soon as the app has finished what it's doing.`;
    if (u.state === "ready" && u.full) return `Version ${esc(u.version)} is ready, but your drive is too full for it. Make 300 MB of room and it can go in.`;
    if (u.state === "ready") return `Version ${esc(u.version)} is ready.${goes(u, on, playing) ? " It goes in when you close THE FINALS." : u.asked ? (" It goes in as soon as the app has finished what it's doing.") : alone(u, on) ? " It goes in when you're not playing." : u.version === u.left ? " You went back from it, so it only goes in if you say so." : ""}`;
    if (u.stuck && u.state === "idle") return "Going back didn't work. Nothing was changed.";
    if (playing) return "The app doesn't look for updates while you play.";
    if (u.left && on && u.state === "idle") return `You went back from ${esc(u.left)}. The version after it goes in by itself.`;
    return { looking: "Looking for a new version…", newest: "This is the newest version.", failed: "That didn't work. Check your internet, or try again later." }[u.state] || (on ? "Updates itself when you're not playing." : "Doesn't update by itself.");
  }
  return me;
})();
if (typeof module !== "undefined") module.exports = { Updates };
