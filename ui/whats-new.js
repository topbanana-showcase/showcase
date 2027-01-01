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
  // Who had a build of a version isn't told of that one again once there is a newer: its first entry has it all.
  const missed = (now, last, all) => (order(now, last) > 0 ? told(all).filter((n) => order(n, last) > 0 && (n.version !== last.version || n.version === now.version)) : []);
  // Of each one its most important line, then the next, as far as there is room.
  // Small updates only count when there is nothing else.
  function lines(list) {
    const own = (n) => n.big || KINDS.flatMap(([k]) => n[k] || []), some = list.filter((n) => n.big), of = (some.length ? some : list).map(own), take = of.map(() => 0);
    for (let left = MOST, more = true; left && more; ) { more = false; of.forEach((l, i) => { if (left && take[i] < l.length) { take[i]++; left--; more = true; } }); }
    return of.flatMap((l, i) => l.slice(0, take[i]));
  }

  // Something to know that isn't news: a box of its own, under the lines.
  const tip = (t) => (t ? `<aside class="wn-tip">${t.pic || ""}<div><h3>${esc(t.title)}</h3><p>${esc(t.text)}</p></div></aside>` : "");
  // The game's display as it is on either setting: straight, or leaning with a glow.
  const HUD = `<i class="wn-hud" aria-hidden="true">${[["Low", ""], ["Higher", "lean"]].map(([t, c]) => `<span class="${c}"><i><u></u><u></u><u></u></i><b>${t}</b></span>`).join("")}</i>`;
  const EFFECTS = { title: "Your stats come out best with in-game Effects on Low", pic: HUD, text: "In THE FINALS, it's under Settings, Video. On Low, the text in the game is straight and easy for Showcase to read. Medium or higher works too, but the text is slanted and now and then a name is missing. We're still working on that." };
  const called = (n) => `Version ${esc(n.version)}${n.build ? `, build ${n.build}` : ""}`;
  const popup = (now, list) => `<h2 id="ask-t">What's new</h2><p>${called(now)}</p><ul>${list.map((l) => `<li>${esc(l)}</li>`).join("")}</ul>${tip(list.tip)}<div class="ask-btns"><button class="btn primary" value="" autofocus>Got it</button><button class="btn" value="more">See more</button></div>`;
  const day = (d) => new Date(d + "T12:00").toLocaleDateString("en-US", { month: "short", day: "numeric", year: "numeric" });
  const tipOf = (n) => (n?.tip === "effects" ? EFFECTS : null);
  const page = (all = Notes) => told(all).map((n) => `<section class="wn-v"><h2 class="se-part">${called(n)}</h2><span>${day(n.date)}</span>${KINDS.map(([k, t]) => (n[k] ? `<h3>${t}</h3><ul>${n[k].map((l) => `<li>${esc(l)}</li>`).join("")}</ul>` : "")).join("")}${n.note ? `<p>${esc(n.note)}</p>` : ""}${tip(tipOf(n))}</section>`).join("");

  // ---- when ----
  let now = null, open = false;
  // Someone is here, and nothing else has their eyes: no game, no video, no
  // dialog, nothing being typed.
  const free = () => Seen.now() && document.hasFocus() && !!state.status && !state.status.game_running && !footage && !document.fullscreenElement
    && !$("#start, dialog[open], [aria-modal=true], #status-pop:not([hidden]), .se-diff") && !document.activeElement?.matches("input, textarea, select");
  const kept = () => JSON.parse(localStorage.getItem(KEY)) || BEFORE;
  const seen = () => { try { localStorage.setItem(KEY, JSON.stringify(now)); } catch {} };
  // The pop-up itself, also for a version that is ready (updates.js).
  function show(html) {
    const answer = ask(html), el = $("dialog.ask[open]"), at = Date.now(), early = () => Date.now() - at <= HURRY; el.classList.add("wn");
    // A click beside it closes it too, but none counts that was already on its way.
    el.addEventListener("click", (e) => { if (early()) { e.preventDefault(); e.stopPropagation(); } }, true);
    el.addEventListener("pointerdown", (e) => { const r = el.getBoundingClientRect(); if (!early() && (e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom)) el.close(""); });
    el.addEventListener("keydown", (e) => e.stopPropagation()); // Esc is for this one only
    return answer;
  }
  // ---- things moved: one at a time, each with a picture and why ----
  // With `move` in the notes. All of it is drawn with their own last game, its best three and the
  // highlights of all games: no picture of the game comes with the app.
  const example = () => { const s = BestMoments.nights(BestMoments.mine(state.sessions || []).filter((g) => !g.reading)).flatMap((n) => n.games), g = s.find((g) => BestMoments.top(g).length === 3) || s.find((g) => BestMoments.top(g).length); return g ? { s: g, l: BestMoments.top(g), all: s.flatMap((o) => BestMoments.top(o, Infinity)) } : null; };
  const WALL = 16; // so many of all games stand in the small copy of the old tab
  // The game's own three stand among them, as they did.
  function wall({ s, l, all }) {
    const others = all.filter((x) => x.s.id !== s.id).slice(0, WALL - l.length), out = [...others];
    l.forEach((x, i) => out.splice(Math.min(1 + i * 5, out.length), 0, x)); return out;
  }
  // p: the picture of a highlight, its map until that is there. pics keeps whose each one is, in the order they stand.
  const look = (s) => esc(mapVars(mapLook(s.map, s.id))), drawing = () => { const pics = []; return { pics, p: (x) => { pics.push(x); return `<i class="shot" data-p style="${look(x.s)}"></i>`; } }; };
  const names = (l, p) => l.map((x) => `<div>${p(x)}<span>${esc(x.m.title)}</span></div>`).join("");
  // Under a video: a first box for all of it, then the highlights. on: which one plays, 0 is the first.
  const row = (first, s, l, on, p) => `<div class="ns-row"><div${on ? "" : ' class="on"'}><i class="shot" style="${look(s)}"></i><span>${first}</span></div>${l.map((x, i) => `<div${on === i + 1 ? ' class="on"' : ""}>${p(x)}<span>${esc(x.m.title)}</span></div>`).join("")}</div>`;
  // Those of the game first, then the others, each once.
  const mixed = ({ l, all }) => [...new Map([...l, ...all].map((x) => [x.s.id + ":" + x.m.at_ms, x])).values()];
  const STEPS = [
    { title: "Highlights moved into Games", text: "All highlights of all games used to be on one page, and it filled up fast. Now each game has its own highlights right under it.", art: (x, p) => {
      const { s, l } = x, card = (more = "") => `<div class="mv-c" style="${look(s)}"><i class="shot"></i><b>${esc(Game.nameOf(s))}</b>${more}</div>`;
      // A small copy of the app's window, on one of its tabs.
      const win = (tabs, on, body) => `<div class="mv-w"><nav>${tabs.map((t) => `<i${t === on ? ' class="on"' : ""}>${t}</i>`).join("")}</nav><div>${body}</div></div>`, was = ["Home", "Games", "Highlights", "Progress"], now = ["Home", "Games", "Saved", "Progress"];
      return `<div class="mv-g"><h3 class="was">Before: two tabs</h3><h3 class="now">Now: one tab</h3>${win(was, "Games", card())}${win(was, "Highlights", `<div class="mv-all">${names(wall(x), p)}</div>`)}
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3" aria-hidden="true"><path d="M3 12h17M13 5l7 7-7 7"/></svg>${win(now, "Games", card(`<div class="mv-l">${names(l, p)}</div>`))}</div>`; } },
    { title: "Game and highlights on one page", text: "A highlight used to open on a page of its own. Now the whole game and its highlights are in one row under the video. Click one, and it plays right there.", art: ({ s, l }, p) => `<div class="ns-film">${p(l[0])}</div>${row("Whole game", s, l, 1, p)}` },
    { title: "The montage has its own page", text: "The best plays of your night, cut into one video. It used to sit on top of the Highlights tab. On its own page you can jump to any play, and save the whole thing.", art: (x, p) => {
      const all = mixed(x), l = all.slice(0, 3); return `<div class="ns-mt"><div><div class="ns-film">${p(l[0])}</div>${row("Montage", l[0].s, l, 0, p)}</div><div class="ns-feed"><h3>Feed</h3>${all.slice(0, 6).map((y) => `<b>${esc(y.m.title)}</b><span>${esc(y.m.detail || "")}</span>`).join("")}</div></div>`; } },
    { title: "Saved has its own page", text: "Your saved highlights used to be behind a button in the Highlights tab. Now everything you save is in one place: highlights, montages and games.", art: (x, p) => {
      const l = mixed(x).slice(0, 3), card = (y, t) => `<div class="ns-card">${p(y)}<svg viewBox="0 0 20 20" aria-hidden="true"><path d="M6 3.5h8a1 1 0 0 1 1 1v12l-5-3.2L5 16.5v-12a1 1 0 0 1 1-1z" fill="currentColor"/></svg><b>${esc(t)}</b></div>`;
      return `<div class="ns-saved"><h3>Saved highlights</h3>${l.map((y) => card(y, y.m.title)).join("")}<h3>Saved montages</h3>${card(l.at(-1), "Tonight's montage")}</div>`; } },
    // The box of the page "What's new", with its own words.
    { ...EFFECTS, art: () => `<div class="ns-hud">${HUD}</div>` },
  ];
  const ALSO = "<b>Also:</b> the mic and voice chat sliders go back to the middle, once.";
  function step(n, x) {
    const { pics, p } = drawing(), t = STEPS[n], last = n === STEPS.length - 1;
    return { pics, html: `<div class="ns"><header>What's new in ${esc(now.version)}<button class="icon-btn" value="" title="Close" aria-label="Close">✕</button></header><div class="ns-art s${n + 1}" aria-hidden="true">${t.art(x, p)}</div>
      <div class="ns-t" aria-live="polite"><h2 id="ask-t">${t.title}</h2><p>${t.text}</p>${last ? `<p class="ns-also">${ALSO}</p>` : ""}</div>
      <div class="ns-b"><i class="ns-n" role="img" aria-label="${n + 1} of ${STEPS.length}">${STEPS.map((_, i) => `<i${i === n ? ' class="on"' : ""}></i>`).join("")}</i>${last ? '<button class="btn" value="more">See more</button>' : ""}${n ? '<button class="btn" data-go="-1">Back</button>' : ""}<button class="btn primary" ${last ? 'value=""' : 'data-go="1"'} autofocus>${last ? "Got it" : "Next"}</button></div></div>` };
  }
  function showSteps(x) {
    let n = 0, at = step(0, x); const answer = show(at.html), box = $("dialog.wn");
    const wire = () => {
      // A picture is made once: another place with the same one gets a copy when it is there.
      const hosts = $$("[data-p]", box), first = new Map(); at.pics.forEach((y, i) => { const h = first.get(y); if (!h) return void first.set(y, hosts[i]); const o = new MutationObserver(() => { if (!$("canvas", h)) return; o.disconnect(); BestMoments.pictures([[hosts[i], y]], box); }); if (h) o.observe(h, { childList: true, subtree: true }); });
      BestMoments.pictures([...first].map(([y, h]) => [h, y]), box);
      $$("button", box).forEach((b) => (b.onclick = () => { const by = Number(b.dataset.go); if (!by) return box.close(b.value); n += by; at = step(n, x); box.innerHTML = at.html; wire(); $(`[data-go="${by}"]`, box)?.focus() ?? $(".btn.primary", box).focus(); }));
    };
    wire(); return answer;
  }
  async function start() {
    try {
      const version = T ? await T.app.getVersion() : MockBackend.version; if (!version) return;
      // A copy without a number is as new as its notes.
      now = { version, build: Number(await invoke("get_build")) || Notes.find((n) => n.version === version)?.build || 0 };
    } catch { return; }
    ready();
  }
  // Asked at every status, once a second.
  async function ready() {
    if (!now || open || !state.settings) return;
    let list; try { list = missed(now, kept(), Notes); } catch { return; }
    if (!list.length) return;
    if (state.settings.setup_done === false) return seen(); // all of it is new to them
    const move = BestMoments.together() && list.some((n) => n.move);
    if (!free() || (move && !(state.sessions && state.mapArt))) return;
    open = true;
    const x = move ? example() : null, l = Object.assign(lines(list), { tip: tipOf(list.find((n) => n.tip)) });
    const pick = await (x ? showSteps(x) : show(popup(now, l))); seen(); open = false;
    if (pick) location.hash = "#/settings/new";
  }
  return { EFFECTS, tip, order, told, missed, lines, popup, page, free, show, start, look: ready };
})();
if (typeof module !== "undefined") module.exports = { WhatsNew };
