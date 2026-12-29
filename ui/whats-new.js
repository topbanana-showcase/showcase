// What's new (ui/notes.js): a small pop-up the first time someone looks at the
// window after an update, and everything on a page of its own in Settings.
const WhatsNew = (() => {
  const KEY = "fr.newsSeen", MOST = 5, HURRY = 600;
  // Nothing kept yet, by someone who has used the app before: as if this was
  // the last one they saw, the version that went out before there was a pop-up.
  const BEFORE = { version: "0.4.1", build: 57 };
  const KINDS = [["new", "New"], ["changed", "Changed"], ["fixed", "Fixed"]];
  // Which of two is newer: above 0 for a. The version counts first, then the build.
  function order(a, b) {
    const [x, y] = [a, b].map((n) => String(n.version).split(".").map(Number));
    for (let i = 0; i < 3; i++) if ((x[i] || 0) !== (y[i] || 0)) return (x[i] || 0) - (y[i] || 0);
    return (a.build || 0) - (b.build || 0);
  }
  // The first entry of a version tells all since the one before it, so the builds
  // in between are left out. Those of the newest version are all there is about it.
  const told = (all) => all.filter((n, i) => n.version === all[0].version || all[i + 1]?.version !== n.version);
  const missed = (now, last, all) => (order(now, last) > 0 ? told(all).filter((n) => order(n, last) > 0) : []);
  // Of each one its most important line, then the next, as far as there is room.
  // Small updates only count when there is nothing else.
  function lines(list) {
    const own = (n) => n.big || KINDS.flatMap(([k]) => n[k] || []), some = list.filter((n) => n.big), of = (some.length ? some : list).map(own), take = of.map(() => 0);
    for (let left = MOST, more = true; left && more; ) { more = false; of.forEach((l, i) => { if (left && take[i] < l.length) { take[i]++; left--; more = true; } }); }
    return of.flatMap((l, i) => l.slice(0, take[i]));
  }

  const called = (n) => `Version ${esc(n.version)}${n.build ? `, build ${n.build}` : ""}`;
  const popup = (now, list) => `<h2 id="ask-t">What's new</h2><p>${called(now)}</p><ul>${list.map((l) => `<li>${esc(l)}</li>`).join("")}</ul><div class="ask-btns"><button class="btn primary" value="" autofocus>Got it</button><button class="btn" value="more">See more</button></div>`;
  const day = (d) => new Date(d + "T12:00").toLocaleDateString("en-US", { month: "short", day: "numeric", year: "numeric" });
  const page = (all = Notes) => told(all).map((n) => `<section class="wn-v"><h2 class="se-part">${called(n)}</h2><span>${day(n.date)}</span>${KINDS.map(([k, t]) => (n[k] ? `<h3>${t}</h3><ul>${n[k].map((l) => `<li>${esc(l)}</li>`).join("")}</ul>` : "")).join("")}${n.note ? `<p>${esc(n.note)}</p>` : ""}</section>`).join("");

  // ---- when ----
  let now = null, open = false;
  // Someone is here, and nothing else has their eyes: no game, no video, no
  // dialog, nothing being typed.
  const free = () => Seen.now() && document.hasFocus() && !!state.status && !state.status.game_running && !footage && !document.fullscreenElement
    && !$("dialog[open], [aria-modal=true], #status-pop:not([hidden]), .se-diff") && !document.activeElement?.matches("input, textarea, select");
  const kept = () => JSON.parse(localStorage.getItem(KEY)) || BEFORE;
  const seen = () => { try { localStorage.setItem(KEY, JSON.stringify(now)); } catch {} };
  async function start() {
    try {
      const version = T ? await T.app.getVersion() : MockBackend.version; if (!version) return;
      // A copy without a number is as new as its notes.
      now = { version, build: Number(await invoke("get_build")) || Notes.find((n) => n.version === version)?.build || 0 };
    } catch { return; }
    look();
  }
  // Asked at every status, once a second.
  async function look() {
    if (!now || open || !state.settings) return;
    let list; try { list = missed(now, kept(), Notes); } catch { return; }
    if (!list.length) return;
    if (state.settings.setup_done === false) return seen(); // all of it is new to them
    if (!free()) return;
    open = true;
    const answer = ask(popup(now, lines(list))), el = $("dialog.ask[open]"), at = Date.now(); el.classList.add("wn");
    // A click beside it closes it too, but not one that was already on its way.
    el.addEventListener("pointerdown", (e) => { const r = el.getBoundingClientRect(); if (Date.now() - at > HURRY && (e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom)) el.close(""); });
    el.addEventListener("keydown", (e) => e.stopPropagation()); // Esc is for this one only
    const pick = await answer; seen(); open = false;
    if (pick === "more") location.hash = "#/settings/new";
  }
  return { order, told, missed, lines, popup, page, start, look };
})();
if (typeof module !== "undefined") module.exports = { WhatsNew };
