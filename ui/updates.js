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
    if (goes(u, on, playing)) return `<span><b>${esc(u.version)}</b> installs when you close THE FINALS</span>`;
    return u.asked ? `<span><b>${esc(u.version)}</b> installs soon</span>` : `<b>${esc(u.version)} is ready</b><button class="btn small primary">Update now</button>`;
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
  const popup = (u, on) => `<div class="nv"><h2 id="ask-t">A new version is ready</h2><p><b>Version ${esc(u.version)}</b></p><p>Showcase closes for a few seconds to update. If you pick Not now, you'll find the update at the top of the window${on ? ", and it installs automatically when you're not playing" : ""}.</p><div class="ask-btns"><button class="btn primary" value="now">Update now</button><button class="btn" value="" autofocus>Not now</button></div></div>`;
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
  function backHtml(u) { return `<h2 id="ask-t">Go back to ${esc(u.before)}?</h2><p>Showcase closes for a few seconds and opens again as version ${esc(u.before)}. You keep your games, videos and settings.</p><p>${u.by_hand ? `After that it won't update automatically. When you want a newer version, click <b>Check for updates</b> here.` : `${esc(u.now)} won't be installed again automatically, but the version after it will.`}</p><div class="ask-btns"><button class="btn primary" value="back">Go back</button><button class="btn ghost" value="" autofocus>Cancel</button></div>`; }
  // What it says under the version. on: it updates by itself.
  function line(u, on, playing) {
    if (u.going_back) return playing ? `Goes back to ${esc(u.before)} when you close THE FINALS.` : `Goes back to ${esc(u.before)} as soon as Showcase is done with what it's doing.`;
    if (u.state === "ready" && u.full) return `Version ${esc(u.version)} is ready, but your drive is too full. Free up 300 MB to install it.`;
    if (u.state === "ready") return `Version ${esc(u.version)} is ready.${goes(u, on, playing) ? " It installs when you close THE FINALS." : u.asked ? (" It installs as soon as Showcase is done with what it's doing.") : alone(u, on) ? " It installs when you're not playing." : u.version === u.left ? " You went back from this version, so it's only installed if you click Update now." : ""}`;
    if (u.stuck && u.state === "idle") return "Going back didn't work, so nothing changed.";
    if (playing) return "Showcase doesn't check for updates while you play.";
    if (u.left && on && u.state === "idle") return `You went back from ${esc(u.left)}. The next one will install automatically.`;
    return { looking: "Checking for updates…", newest: "You have the newest version.", failed: "Couldn't check for updates. Check your internet connection, or try again later." }[u.state] || (on ? "Updates automatically when you're not playing." : "Automatic updates are off.");
  }
  return me;
})();
if (typeof module !== "undefined") module.exports = { Updates };
