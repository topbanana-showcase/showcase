"use strict";
// Showcase UI (from Finals Replay by QuentinSoftpaw). Plain JS, no build step. Talks to the Rust side through
// Tauri commands (invoke) and events (listen). A mock backend kicks in when
// opened outside the app, for UI development in a normal browser.

const T = window.__TAURI__;
const send = T ? T.core.invoke : (cmd, args) => MockBackend.invoke(cmd, args);
// The app does these beside the window, where two at once could end in either
// order: each one waits for the answer before it, so the last click stands.
const IN_ORDER = new Set(["get_session", "keep_game", "mark_moment", "name_moment", "delete_session", "delete_video", "remove_damaged", "update_event", "set_event_who", "add_event", "set_ranked_rs"]);
let before = Promise.resolve();
function invoke(cmd, args) {
  if (!IN_ORDER.has(cmd)) return send(cmd, args);
  const mine = before.then(() => send(cmd, args));
  before = mine.catch(() => {});
  return mine;
}
// For what is read beside the window, several at once: asked again before the
// first answer came, everyone gets the newest one, never an older one after it.
const asked = {};
function askNewest(cmd) {
  const mine = (asked[cmd] = invoke(cmd).then((v) => (asked[cmd] === mine ? v : asked[cmd])));
  return mine;
}
const listen = T ? T.event.listen : (ev, cb) => MockBackend.listen(ev, cb);
// Whether anybody sees the window. The app says when it is minimised, put in
// the tray or back ("window-seen"), as Windows doesn't always tell the page. At
// a change the page gets "seen": what plays or draws by itself stops, or goes on.
const Seen = (() => {
  let told = true, was = !document.hidden;
  const now = () => told && !document.hidden;
  const look = () => { if (now() === was) return; was = now(); document.documentElement.classList.toggle("unseen", !was); document.dispatchEvent(new Event("seen")); };
  const tell = (yes) => { told = yes; look(); };
  document.addEventListener("visibilitychange", look);
  window.addEventListener("focus", () => tell(true)); // in use, whatever was said
  return { now, tell };
})();
const fileSrc = T ? (p) => T.core.convertFileSrc(p, "media") : (p) => p;

const state = {
  status: null,
  settings: null,
  sessions: null,
  report: null, // { view, matchIdx, filter, tab }
};

// ------------------------------------------------------------- helpers
const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
const $ = (sel, el = document) => el.querySelector(sel);
const $$ = (sel, el = document) => [...el.querySelectorAll(sel)];
const pad = (n) => String(n).padStart(2, "0");
function clock(ms) {
  if (ms == null || !isFinite(ms)) return "--:--";
  const neg = ms < 0; ms = Math.abs(ms);
  const s = Math.floor(ms / 1000), m = Math.floor(s / 60), h = Math.floor(m / 60);
  const body = h ? `${h}:${pad(m % 60)}:${pad(s % 60)}` : `${m}:${pad(s % 60)}`;
  return (neg ? "-" : "") + body;
}
function when(ms) {
  const d = new Date(ms);
  // Up to six in the morning is still the night before, as on every page.
  const night = (t) => new Date(t - 6 * 36e5).toDateString(), now = Date.now(), its = night(ms);
  // Made once: making them is most of the work, and a list asks for every game.
  when.day ??= new Intl.DateTimeFormat(undefined, { weekday: "short", day: "numeric", month: "short" });
  when.time ??= new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" });
  const day = its === night(now) ? "Today" : its === night(now - 864e5) ? "Yesterday" : when.day.format(d);
  return { day, time: when.time.format(d) };
}
const money = (v) => (v == null ? "—" : "$" + Number(v).toLocaleString());
const kd = (e, d) => (e / Math.max(d, 1)).toFixed(2);
const gb = (b) => (b < 1e9 ? Math.round(b / 1e6) + " MB" : (b / 1e9).toFixed(b > 1e10 ? 0 : 1) + " GB");

// ------------------------------------------------------------- ranked model
// Divisions are 2,500 RS wide: Bronze 4 starts at 0, Diamond 1 at 47,500.
// Ruby is the Top 500 above Diamond 1: the app can't tell who is in it.
const TIERS = ["Bronze", "Silver", "Gold", "Platinum", "Diamond"];
const DIV = 2500;
function rankAt(rs) {
  const i = Math.max(0, Math.min(19, Math.floor(rs / DIV)));
  const tier = TIERS[Math.floor(i / 4)], div = 4 - (i % 4);
  return { i, tier, div, name: `${tier} ${div}`, floor: i * DIV, icon: Marks.rank(`${tier} ${div}`) };
}
const nextRank = (r) => (r.i === 19 ? null : rankAt((r.i + 1) * DIV));
const fmt = (n) => Number(n).toLocaleString();
const signed = (v) => (v > 0 ? "+" : v < 0 ? "−" : "±") + fmt(Math.abs(v));
// RS after a ranked game: only what the game showed on screen (or typed in by
// hand), never a sum of changes, so one misread can't carry from game to game.
const rsAfter = (e) => e?.rs_shown ?? null;
async function loadRanked() {
  try { state.ranked = (await askNewest("ranked_history")) || []; } catch { state.ranked = []; }
  return state.ranked;
}
function currentRs() {
  const h = state.ranked || [];
  for (let i = h.length - 1; i >= 0; i--) { const v = rsAfter(h[i]); if (v != null) return v; }
  return null;
}
function perfLine(s) {
  const p = s.perf;
  const eng = p.engine === "hardware" ? "Hardware" : "Standard";
  const fb = s.engine_fallback ? " (fallback)" : "";
  const ms = (us) => (us / 1000).toFixed(us < 10000 ? 1 : 0);
  let t = `${eng}${fb} · ${ms(p.cb_avg_us)} ms/frame`;
  if (p.engine !== "hardware") t += ` · wait ${ms(p.wait_avg_us)} ms`;
  t += ` · queue ${p.queue_avg.toFixed(1)}`;
  if (p.dropped || p.duplicated) t += ` · ${p.dropped} dropped`;
  return t;
}
function perfTitle(p) {
  return `${p.frames} frames this chunk\ncapture callback ${p.cb_avg_us} us avg, ${p.cb_max_us} us max\nGPU copy wait ${p.wait_avg_us} us avg, ${p.wait_max_us} us max\nencoder queue ${p.queue_avg.toFixed(1)} avg, ${p.queue_max} max\n${p.dropped} dropped, ${p.duplicated} duplicated`;
}

// How videos are saved and GB an hour of them, from the app (the same figures
// everywhere): the way chosen now, and the separate sound tracks.
async function loadRates(again) { if (!state.rates || again) try { state.rates = await invoke("footage_rates"); } catch {} return state.rates; }

// Ranked: final placement replaces won/lost.
const ordinal = (n) => n + ({ 1: "st", 2: "nd", 3: "rd" }[n % 100 > 10 && n % 100 < 14 ? 0 : n % 10] || "th");
// Ranked places 5-6 and 7-8 are shared (out in knockout round 1).
const placeShort = (p) => (p === 5 || p === 6 ? "5th–6th" : p === 7 || p === 8 ? "7th–8th" : ordinal(p));
function placeLabel(p) { return `${placeShort(p)} place`; }
// Where a rank score came from: base and performance bonus, before and after.
function rsTip(r) {
  if (r?.total == null) return "";
  const sign = signed;
  const parts = [];
  if (r.base != null) parts.push(`Base ${sign(r.base)}`);
  if (r.perf_bonus != null) parts.push(`Performance ${sign(r.perf_bonus)}`);
  const start = r.rs_start ?? r.rs_before ?? r.rs_before_chained;
  if (start != null && r.rs_after != null) parts.push(`${start.toLocaleString()} → ${r.rs_after.toLocaleString()} RS`);
  return parts.join(" · ");
}
function modeOnly(s) {
  if (!s.map && s.mode === "Practice Range") return "Not a match"; // the name above says where
  return esc((s.mode || (s.tournament ? "Tournament" : "Unknown mode")) + (s.private ? " (Private)" : ""));
}

// ------------------------------------------------------------- motion
// The shared animation helpers. Everything here moves with transform and
// opacity only (nothing reflows), never holds up input, and does nothing when
// the system asks for reduced motion. Durations and easings come from the CSS
// tokens (--dur-*, --ease-*), so the stylesheet and these stay in step.
const Motion = (() => {
  const mq = window.matchMedia("(prefers-reduced-motion: reduce)");
  const css = (name, fb) => getComputedStyle(document.documentElement).getPropertyValue(name).trim() || fb;
  const ms = (name, fb) => { const v = css(name, fb); return v.endsWith("ms") ? parseFloat(v) : parseFloat(v) * 1000; };
  const off = () => mq.matches;
  const dur = (k = "") => ms(`--dur${k ? "-" + k : ""}`, "200ms");
  const ease = (k = "out") => css(`--ease-${k}`, "cubic-bezier(.2,.7,.2,1)");
  const anim = (el, frames, opts = {}) => (off() || !el?.animate ? null : el.animate(frames, { duration: dur(), easing: ease(), ...opts }));
  const keyOf = (el) => el.dataset.fk;
  // A copy goes once its animation is done (it can start late when the
  // new view is heavy to draw), or after a while regardless.
  const dropWhen = (g, a) => { const t = setTimeout(() => g.remove(), dur() + 800); a?.finished.then(() => { clearTimeout(t); g.remove(); }, () => {}); if (!a) { clearTimeout(t); g.remove(); } };

  // A copy of what a container shows now, laid over the same spot once the
  // real one has changed. It sits next to the real element, so the same CSS
  // applies; it takes no input.
  function ghostOf(cap, el) {
    const g = cap.clone;
    g.classList.add("leaving"); g.removeAttribute("id"); for (const x of g.querySelectorAll("[id]")) x.removeAttribute("id");
    Object.assign(g.style, { position: "absolute", left: el.offsetLeft + "px", top: el.offsetTop + "px", width: cap.w + "px", height: cap.h + "px", margin: "0", pointerEvents: "none", zIndex: "3", minHeight: "0", maxHeight: "none" });
    el.after(g);
    g.scrollTop = cap.scroll;
    return g;
  }

  // What a container looks like before a change: a copy of it and where
  // each keyed ([data-fk]) element sits.
  function capture(sel, root = document) {
    const el = typeof sel === "string" ? root.querySelector(sel) : sel;
    if (!el || off()) return null;
    const rects = new Map();
    for (const x of el.querySelectorAll("[data-fk]")) rects.set(keyOf(x), x.getBoundingClientRect());
    const clone = el.cloneNode(true);
    // A copied <video> or <canvas> is blank: put in a still of what it shows.
    const src = [...el.querySelectorAll("video, canvas")], dst = [...clone.querySelectorAll("video, canvas")];
    src.forEach((v, i) => {
      const w = v.videoWidth || v.width, h = v.videoHeight || v.height, d = dst[i];
      if (!d || !w || !h || (v.tagName === "VIDEO" && v.readyState < 2)) return;
      const c = document.createElement("canvas"); c.width = w; c.height = h;
      try { c.getContext("2d").drawImage(v, 0, 0); } catch { return; }
      c.className = d.className; c.style.cssText = d.style.cssText + ";width:100%;height:100%;display:block;object-fit:contain;background:#000";
      d.replaceWith(c);
    });
    return { sel, el, rects, clone, w: el.offsetWidth, h: el.offsetHeight, scroll: el.scrollTop };
  }
  const find = (cap) => (typeof cap.sel === "string" ? document.querySelector(cap.sel) : cap.el);

  // FLIP: keyed elements still there glide from where they were; new ones
  // ease in; gone ones leave from a copy of the old view.
  function flip(cap, { enter = "up", exit = "fade" } = {}) {
    if (!cap) return;
    const el = find(cap); if (!el) return;
    const now = new Map();
    for (const x of el.querySelectorAll("[data-fk]")) now.set(keyOf(x), x);
    for (const [k, x] of now) {
      const was = cap.rects.get(k);
      if (was) {
        const r = x.getBoundingClientRect(), dx = was.left - r.left, dy = was.top - r.top;
        if (Math.abs(dx) > 0.5 || Math.abs(dy) > 0.5) anim(x, [{ transform: `translate(${dx}px, ${dy}px)` }, { transform: "none" }]);
      } else if (cap.rects.size) {
        anim(x, enter === "side" ? [{ opacity: 0, transform: "translateX(18px)" }, { opacity: 1, transform: "none" }] : [{ opacity: 0, transform: "translateY(4px)" }, { opacity: 1, transform: "none" }], { easing: ease(), duration: dur() });
      }
    }
    const gone = [...cap.rects.keys()].filter((k) => !now.has(k));
    if (!gone.length) return;
    const g = ghostOf(cap, el);
    g.style.visibility = "hidden"; g.style.background = "none"; g.style.border = "0"; g.style.boxShadow = "none";
    let last = null;
    for (const x of g.querySelectorAll("[data-fk]")) {
      if (now.has(keyOf(x))) continue;
      x.style.visibility = "visible";
      last = anim(x, exit === "side" ? [{ opacity: 1, transform: "none" }, { opacity: 0, transform: "translateX(-24px)" }] : [{ opacity: 1, transform: "none" }, { opacity: 0, transform: "scaleY(.6)" }], { duration: dur("fast"), fill: "forwards" }) || last;
    }
    dropWhen(g, last);
  }

  // Crossfade: the old view fades out on top of the new one, which is
  // there in full from the start (fading both would dip to the background
  // halfway). shift: the old view's offset (a page scrolled down).
  // opaque: the copy has the page's background (a whole page; parts keep
  // their own).
  function crossfade(cap, { opaque = false } = {}) {
    if (!cap) return;
    const el = find(cap); if (!el) return;
    const g = ghostOf(cap, el);
    // The copy covers what it sits on (old and new never show through each
    // other): the background of the nearest box that has one.
    if (opaque) { g.style.background = "var(--bg)"; g.style.zIndex = "60"; }
    else {
      let bg = "", x = el;
      while (x && x !== document.documentElement) { const c = getComputedStyle(x).backgroundColor; if (c && c !== "transparent" && !/rgba\([^)]*,\s*0\)$/.test(c)) { bg = c; break; } x = x.parentElement; }
      g.style.background = bg || "var(--bg)";
    }
    dropWhen(g, anim(g, [{ opacity: 1 }, { opacity: 0 }], { duration: dur(), easing: ease("inout"), fill: "forwards" }));
  }

  // Layout change (theatre): each element glides from its old box to its
  // new one. Scaled ones (the video) also grow or shrink into place.
  function layout(sels, change, scaled = []) {
    if (off()) { change(); return; }
    const els = sels.map((s) => document.querySelector(s)).filter(Boolean);
    const before = els.map((x) => x.getBoundingClientRect());
    // Panels that change size leave a copy where they were, fading out
    // (their old spot would otherwise clear in one frame).
    const copies = els.map((x) => (scaled.some((s) => x.matches(s)) ? null : x.cloneNode(true)));
    change();
    els.forEach((x, i) => {
      const a = before[i], b = x.getBoundingClientRect();
      if (!b.width || !b.height) return;
      const dx = a.left - b.left, dy = a.top - b.top;
      const sc = scaled.some((s) => x.matches(s));
      const resized = Math.abs(a.width - b.width) > 2 || Math.abs(a.height - b.height) > 2;
      const t0 = sc ? `translate(${dx}px, ${dy}px) scale(${a.width / b.width}, ${a.height / b.height})` : `translate(${dx}px, ${dy}px)`;
      if (Math.abs(dx) < 1 && Math.abs(dy) < 1 && !sc && !resized) return;
      if (!sc && resized && copies[i]) {
        const g = copies[i], op = x.offsetParent?.getBoundingClientRect() || { left: 0, top: 0 };
        g.removeAttribute("id"); for (const y of g.querySelectorAll("[id]")) y.removeAttribute("id");
        Object.assign(g.style, { position: "absolute", left: a.left - op.left + (x.offsetParent?.scrollLeft || 0) + "px", top: a.top - op.top + (x.offsetParent?.scrollTop || 0) + "px", width: a.width + "px", height: a.height + "px", margin: "0", pointerEvents: "none", zIndex: "3", gridColumn: "auto" });
        x.after(g);
        dropWhen(g, anim(g, [{ opacity: 1 }, { opacity: 0 }], { duration: dur(), fill: "forwards" }));
        anim(x, [{ transform: t0, opacity: 0 }, { transform: "none", opacity: 1 }], { duration: dur("slow") });
        return;
      }
      // Grows from its top-left corner (set on the element itself for the run).
      x.style.transformOrigin = "0 0";
      const g = anim(x, [{ transform: t0 }, { transform: "none" }], { duration: dur("slow") });
      if (g) g.finished.then(() => (x.style.transformOrigin = ""), () => (x.style.transformOrigin = "")); else x.style.transformOrigin = "";
    });
  }

  // A page or panel arriving.
  const enter = (el, y = 6) => anim(el, [{ opacity: 0, transform: `translateY(${y}px)` }, { opacity: 1, transform: "none" }], { duration: dur("slow") });

  // Numbers: tick from the old value to the new one.
  const readTicks = (root = document) => new Map([...root.querySelectorAll("[data-tick]")].map((x) => [x.dataset.tick, x.textContent]));
  function tick(prev, root = document) {
    if (!prev || off()) return;
    for (const x of root.querySelectorAll("[data-tick]")) {
      const was = prev.get(x.dataset.tick), to = x.textContent;
      if (was == null || was === to) continue;
      const a = parseFloat(was.replace(/[^\d.-]/g, "")), b = parseFloat(to.replace(/[^\d.-]/g, ""));
      if (!isFinite(a) || !isFinite(b)) continue;
      const dp = (to.split(".")[1] || "").replace(/\D/g, "").length, d = dur("slow"), t0 = performance.now();
      const step = (t) => {
        const k = Math.min(1, (t - t0) / d), e = 1 - Math.pow(1 - k, 3);
        x.textContent = k >= 1 ? to : (a + (b - a) * e).toFixed(dp);
        if (k < 1 && x.isConnected) requestAnimationFrame(step);
      };
      requestAnimationFrame(step);
      anim(x, [{ transform: "translateY(-2px)" }, { transform: "none" }], { duration: d });
    }
  }
  return { off, dur, ease, anim, capture, flip, crossfade, layout, enter, readTicks, tick };
})();

// What was clicked last to mark something: its sign bounces once it is on.
document.addEventListener("click", (e) => { for (const x of document.querySelectorAll("[data-hit]")) delete x.dataset.hit; const b = e.target.closest?.("button[aria-pressed]"); if (b) b.dataset.hit = ""; }, true);

// The game page's export button text, following an export in progress.
function exportLabel(id) {
  const x = state.exporting;
  if (!x) return "Export video";
  if (x.id !== id) return "Export video";
  return x.stopping ? "Stopping" : x.paused ? "Paused while you play" : `Exporting ${Math.round(x.p * 100)}%`;
}
// The button with that text, and Stop beside it while it runs.
function exportBtns(id) {
  const btn = $("#export-btn"), stop = $("#export-stop"), on = state.exporting?.id === id; if (btn?.dataset.id !== id) return;
  btn.textContent = exportLabel(id); btn.disabled = on;
  if (stop) { stop.hidden = !on; stop.disabled = !!state.exporting?.stopping; }
}
// What is asked before it starts: a whole game can be some GB, on a drive that may be small.
function exportHtml({ bytes, folder }) {
  return `<h2 id="ask-t">Export the whole game?</h2>
    <p>${bytes ? `One video of about <b>${gb(bytes)}</b>.` : "One video of the whole game."} It goes in this folder:<br><b>${esc(folder)}</b></p>
    <div class="ask-btns"><button class="btn primary" value="go" autofocus>Export</button><button class="btn ghost" value="">Cancel</button></div>`;
}
function toast(html, ms = 6000) {
  const t = $("#toast");
  t.innerHTML = html; t.hidden = false; t.classList.remove("out"); toastUp();
  clearTimeout(toast._t);
  toast._t = setTimeout(() => { t.classList.add("out"); setTimeout(() => { if (t.classList.contains("out")) t.hidden = true; }, Motion.dur("fast")); }, ms);
}
// Over everything, also over a video that fills the screen.
function toastUp() {
  const t = $("#toast"); if (!t || t.hidden || !t.showPopover) return;
  if (t.matches(":popover-open")) t.hidePopover();
  t.showPopover();
}
// A page arriving: the old one stays up until the new one is ready, and then
// the new one is simply there.
function setPage(html) {
  teardownReport(); Home.stop(); Showcase.stop(); Banner.stop(); BestMoments.fresh();
  $("#app").innerHTML = html;
  document.querySelector("main").scrollTop = 0;
}

// ------------------------------------------------------------- status
// What the recorder is doing, in the top bar; a click tells the rest.
function statusWords(s) {
  if (!s) return { icon: "", label: "Starting…", note: "Connecting to the recorder…" };
  const stalled = !!(s.capturing && s.last_frame_age_ms >= 10000), skipped = s.skipped_mode && !s.overhead_test ? s.skipped_mode : null, lv = s.live;
  let w;
  if (!s.game_running) w = { icon: "", label: "Waiting for THE FINALS", note: "Start it with the icon on your desktop, and recording starts by itself." };
  else if (stalled) w = { icon: "warn", label: "No picture", note: "The app can't see the game right now. Is it minimized?" };
  else if (!s.capturing) w = { icon: "", label: "Game found", note: "Starting capture…" };
  else if (s.recording) w = { icon: "rec", label: s.phase === "in_match" ? "Recording · in match" : lv ? "Recording · between rounds" : "Recording", note: lv ? "Your stats are ready a few minutes after the game." : "Saving the video in the background." };
  else w = { icon: "ready", label: s.phase === "menu" ? "Ready · in menus" : "Ready", note: "Recording starts when a match begins." };
  if (s.not_recorded) w = { icon: "warn", label: "Not recording", note: s.not_recorded };
  if (s.overhead_test) w = { icon: "warn", label: "Benchmark", note: s.overhead_test };
  if (skipped) w = { icon: "", label: "Not recording", note: `${skipped} isn't recorded.`, skipped };
  return { ...w, also: s.engine_note || null, stalled };
}
function renderPill() {
  Updates.paint();
  const p = $("#status-pill"), s = state.status, w = statusWords(s), nerr = (s?.errors || []).filter((e) => e !== s.not_recorded).length;
  p.className = "pill " + ({ rec: "pill-rec", ready: "pill-ready", warn: "pill-warn" }[w.icon] || "pill-idle");
  const html = `<span class="dot"></span><span class="label">${esc(w.label)}</span>${nerr ? `<b class="st-badge" title="${nerr} thing${nerr === 1 ? "" : "s"} to look at">${nerr}</b>` : ""}`;
  if (p._html !== html) { p._html = html; p.innerHTML = html; }
  if (!$("#status-pop").hidden) paintStatus(w);
}
// Bookmark and end a game that is on: here and on the home page.
// There is nothing to put a bookmark in before the first round.
const liveButtons = (live) => `<span class="live-btns">${live.matches.length ? `<button class="btn" data-live="mark" title="Add a bookmark at the current moment">Bookmark</button>` : ""}<button class="btn" data-live="end" title="Stops recording this game and gets your stats now. THE FINALS keeps running.">End this recording</button></span>`;
function wireLive(el) {
  $$("[data-live]", el).forEach((b) => (b.onclick = () => {
    if (b.dataset.live === "mark") { invoke("add_live_bookmark"); toast("Bookmark added"); }
    else { invoke("finish_session"); toast("Recording ended. Getting your stats…"); }
  }));
}
// What is wrong now, each until it's over. The app's own names of games are
// dates. The first is about reports that can't be read, if there are any
// (`damaged`): those can be removed.
const GAME_ID = /\b(\d{4})-(\d\d)-(\d\d)_(\d\d)-(\d\d)-(\d\d)\b/g;
const gameDay = (text) => text.replace(GAME_ID, (_, y, mo, ...t) => { const w = when(new Date(y, mo - 1, ...t).getTime()); return `${/^(today|yesterday)$/i.test(w.day) ? w.day.toLowerCase() : w.day} at ${w.time}`; });
function warnings(s, w) {
  const hurt = s?.damaged || [], line = (e) => `<div>${esc(gameDay(e))}</div>`;
  const remove = hurt.length ? `<div class="ask-btns">${hurt.map((id) => `<button class="btn small" data-damaged="${esc(id)}">${hurt.length === 1 ? "Remove the report" : `Remove the one of ${esc(gameDay(id))}`}</button>`).join("")}</div>` : "";
  const all = (s?.errors || []).filter((e) => e !== s.not_recorded).map((e, i) => line(e) + (i ? "" : remove)).join("") + (w.also ? line(w.also) : "");
  return all && `<div class="st-warns">${all}</div>`;
}
function damagedHtml(id) {
  return `<h2 id="ask-t">Remove this report?</h2>
    <p>The report of ${esc(gameDay(id))} is damaged. Its stats, its video and its highlights go, and can't be brought back. Your other games stay.</p>
    <div class="ask-btns"><button class="btn" value="one">Remove</button><button class="btn ghost" value="" autofocus>Cancel</button></div>`;
}
async function removeDamaged(id) {
  if (!(await ask(damagedHtml(id)))) return;
  try { await invoke("remove_damaged", { id }); toast("The damaged report is removed."); } catch (err) { toast(esc(err)); }
}
function paintStatus(w) {
  const s = state.status, lv = s?.skipped_mode ? null : s?.live, on = (ok, label, bad) => `<li class="${bad ? "bad" : ok ? "on" : ""}">${label}</li>`;
  const el = $("#status-pop"), html = `<h2>${esc(w.label)}</h2><p>${esc(w.note)}${w.skipped ? ` <a href="#/settings/rec" class="st-link">Change</a>` : ""}</p>
    <ul class="st-ok">${on(s?.game_running, "Game")}${on(s?.capturing, "Picture", w.stalled)}${on(s?.recording, w.skipped ? "Not recorded" : "Recording")}</ul>
    ${lv ? `<div class="st-live"><b>${lv.mode || lv.tournament ? modeOnly(lv) : "Game"}</b> ${esc([lv.matches.length ? BestMoments.round(lv.matches.at(-1).label) : "Waiting for the first round", `since ${when(lv.started_ms).time}`].join(", "))}${liveButtons(lv)}</div>` : ""}
    ${warnings(s, w)}
    ${!s?.diagnostics ? "" : `<div class="kv"><span>Extra pictures</span><b>being saved</b>
      <span>Text recognition</span><b>${s.ocr_ok ? `${s.ocr_ms.toFixed(0)} ms per region` : "unavailable"}</b>
      ${s.perf ? `<span>Encoder</span><b title="${esc(perfTitle(s.perf))}">${esc(perfLine(s))}</b>` : ""}</div>`}`;
  if (el._html === html) return;
  const at = el.contains(document.activeElement) ? document.activeElement.dataset.live : null;
  el._html = html; el.innerHTML = html; wireLive(el);
  $$("[data-damaged]", el).forEach((b) => (b.onclick = () => removeDamaged(b.dataset.damaged)));
  if (at) $(`[data-live="${at}"]`, el)?.focus();
}
function showStatus(open) {
  const el = $("#status-pop"), p = $("#status-pill");
  if (open) paintStatus(statusWords(state.status));
  el.hidden = !open; p.setAttribute("aria-expanded", String(open));
}
$("#status-pill").onclick = (e) => { e.stopPropagation(); showStatus($("#status-pop").hidden); };
$("#status-pop").onclick = (e) => { if (!e.target.closest("a")) e.stopPropagation(); };
document.addEventListener("click", () => showStatus(false));
document.addEventListener("keydown", (e) => { if (e.key === "Escape" && !$("#status-pop").hidden) { e.stopPropagation(); showStatus(false); $("#status-pill").focus(); } }, true);

// ------------------------------------------------------------- routing
// Back goes where you came from, to the same spot on that page.
const Back = (() => {
  const spots = {}; let here = null, came = "#/games";
  const isGame = (h) => h.startsWith("#/game/"), name = (h) => (h.startsWith("#/progress") ? "Progress" : h.startsWith("#/games") ? "Games" : h.startsWith("#/highlights") ? "Highlights" : h.startsWith("#/settings") ? "Settings" : "Home");
  return {
    leave() {
      if (here && !isGame(here)) spots[here] = { y: $("main").scrollTop, x: $(".hm-games .row")?.scrollLeft || 0 };
      const h = location.hash || "#/";
      if (here && isGame(h) && !isGame(here)) { spots[here].id = decodeURIComponent(h.split("/")[2]); came = here; }
      return (here = h);
    },
    arrive(h) {
      const s = spots[h]; if (h !== here || !s || isGame(h)) return;
      $("main").scrollTop = s.y; const row = $(".hm-games .row"); if (row) row.scrollLeft = s.x;
      if (s.id) $(`main .gl[data-id="${CSS.escape(s.id)}"], main [href="#/game/${CSS.escape(s.id)}"]`)?.focus({ preventScroll: true });
    },
    forget: (h) => delete spots[h], // a click in the top bar starts at the top
    link: () => `<a class="gm-back" href="${esc(came)}">${name(came)}</a>`,
  };
})();
$(".nav").addEventListener("click", (e) => { const a = e.target.closest("a"); if (a) setTimeout(() => Back.forget(a.getAttribute("href"))); }, true);
function route() {
  const h = Back.leave(), m = h.match(/^#\/game\/([^/?]+)/);
  const page = h.startsWith("#/settings") ? "settings" : h.startsWith("#/progress") ? "progress" : h.startsWith("#/highlights") ? "highlights" : m || h.startsWith("#/games") ? "games" : "home";
  $$(".nav a").forEach((a) => a.classList.toggle("active", a.dataset.route === page));
  // Its files stay as they are while they may be playing.
  state.showing = invoke("showing_game", { id: m ? decodeURIComponent(m[1]) : null }).catch(() => {});
  const done = m ? renderReport(decodeURIComponent(m[1])) : page === "settings" ? SettingsPage.render(h.split("/")[2]) : page === "progress" ? Progress.render() : page === "highlights" ? Showcase.render() : page === "games" ? Games.render() : Home.render();
  Promise.resolve(done).then(() => Back.arrive(h));
  return done;
}
window.addEventListener("hashchange", () => { Player.leave(); footage?.v.pause(); route(); });
// For a page that waits for its data: whether another was opened meanwhile.
function pageLeft() { const h = location.hash; return () => location.hash !== h; }

// ------------------------------------------------------------- home and games (ui/home.js, ui/games.js)
// How far the read of a game's recording has got, while it runs.
function readingPct(id) {
  const r = state.status && state.status.reading;
  return r && r[0] === id ? r[1] : null;
}
// Its turn is next, by itself or as "Read now" was pressed. With THE FINALS open
// only that one is read; the others wait.
// THE FINALS is open, and not in its lobby: there games are read until the next match.
const isPlaying = (s) => !!s?.game_running && !s.in_lobby;
function readsNext(id) {
  const s = state.status;
  return !!s?.ocr_ok && ((s.read_now || []).includes(id) || (!isPlaying(s) && s.to_read?.[0] === id));
}
// "Read now": for a game that waits in the line, and isn't next anyway.
const canReadNow = (id) => !!state.status?.ocr_ok && !!state.status.to_read?.includes(id) && readingPct(id) === null && !readsNext(id);
const readNowBtn = (id) => `<button class="btn small" data-readnow="${esc(id)}" ${canReadNow(id) ? "" : "hidden"}>Read now</button>`;
const readNowHtml = `<h2 id="ask-t">Read it now?</h2><p>You're still playing THE FINALS. Reading now could slow down your game. If you wait, the app reads it by itself later.</p><div class="ask-btns"><button class="btn" value="now">Read now</button><button class="btn ghost" value="" autofocus>Wait</button></div>`;
async function readNow(id) {
  const playing = isPlaying(state.status);
  if (playing && (await ask(readNowHtml)) !== "now") return;
  try { await invoke("read_now", { id, inGame: playing }); } catch (e) { toast(esc(e)); return; }
  // On the page at once; the app's next status says the same.
  const s = state.status; s.to_read = [id, ...(s.to_read || []).filter((x) => x !== id)]; if (playing) s.read_now = [...(s.read_now || []), id];
  updateReadingTags(); toast(s.reading ? "This game comes next, after the one being read now." : "Reading starts in a moment.");
}
document.addEventListener("click", (e) => { const b = e.target.closest?.("[data-readnow]"); if (b) readNow(b.dataset.readnow); });
// Games are read one at a time, in the order they were played: the others wait.
const waitsFor = (id) => (readsNext(id) ? "Its stats come next" : "Waiting for its stats");
function readingText(id) {
  const p = readingPct(id);
  return p === null ? waitsFor(id) : `Getting your stats… ${p}%`;
}
// One read again keeps showing what it has until then.
function readingHow(id, again) {
  const p = readingPct(id);
  if (again) return `${p === null ? "Waiting for its new stats" : `Getting your stats again… ${p}%`} · until it's done you see the old numbers`;
  return p === null ? `${waitsFor(id)} · elims and deaths appear when it's done` : `Getting your stats… ${p}% · elims and deaths appear when it's done`;
}
function updateReadingTags() {
  document.querySelectorAll(".reading-tag[data-id]:not(.read-how)").forEach((el) => { el.textContent = readingText(el.dataset.id); });
  $$("[data-readnow]").forEach((b) => { b.hidden = !canReadNow(b.dataset.readnow); });
  Games.queue();
  const how = document.querySelector(".read-how.reading-tag[data-id]");
  if (how) how.textContent = readingHow(how.dataset.id, how.dataset.again === "1");
}

// "pt-BR" as "Brazilian Portuguese"; a code nobody knows stays as it is.
function languageName(code) {
  try { return new Intl.DisplayNames(["en"], { type: "language" }).of(code) || code; } catch { return code; }
}
// These are drawn on every status, once a second: only what
// changed is replaced, or a click that falls across it would be lost.
function redrawCard(sel, html) { const el = $(sel); if (el._html !== html) { el._html = html; el.innerHTML = html; } }
// What follows the status, on every page that has it.
function updateLive() {
  Games.queue(); Games.room(); Home.draw(); Showcase.dot(); paintGoing();
  // An empty page fills by itself, and says what goes on until then.
  if ($("#hl .hm-none, #hs-rest:empty, .pg #no-games")) { Showcase.draw(); Progress.refresh(); }
  const none = $("#no-games"); if (none) redrawCard("#no-games", noGamesSays(none.dataset.title, none.dataset.what));
  if (!$("#dash-banner")) return;
  const s = state.status;
  const banner = [];
  if (s?.player_name_missing) banner.push(`<div class="banner"><div><b>Set your in-game name.</b></div><span class="spacer"></span><a class="btn primary" href="#/settings/you">Open settings</a></div>`);
  if (s && !s.ocr_ok) banner.push(`<div class="banner err"><div><b>Windows can't read English text on this PC yet.</b> <span class="sub">Games are recorded and wait to be read. Add English (United States) in Windows Settings, Time &amp; language, Language &amp; region.</span></div></div>`);
  if (s?.game_language) banner.push(`<div class="banner err"><div><b>THE FINALS is set to ${esc(languageName(s.game_language))}.</b> <span class="sub">The app only reads English, so set the game to English before you play.</span></div></div>`);
  if (s?.game_hdr) banner.push(`<div class="banner"><div><b>HDR is on in THE FINALS.</b> <span class="sub">The app was never tried with it. If games are read wrong, turn it off.</span></div></div>`);
  if (s?.folder_missing) {
    const [chosen, used] = s.folder_missing;
    banner.push(`<div class="banner err"><div><b>Your recordings folder is missing.</b> <span class="sub">${esc(chosen)} can't be opened, so new games are saved in ${esc(used)}. Connect its drive, then click Try again in Settings.</span></div><span class="spacer"></span><a class="btn primary" href="#/settings/room">Open settings</a></div>`);
  }
  if (s?.drive_low_gb != null) banner.push(`<div class="banner err"><div><b>The recordings' drive is almost full:</b> ${gb(s.drive_low_gb * 1e9)} left. New games may not be recorded. Free some space on that drive, or stop keeping a game.</div><span class="spacer"></span><a class="btn small" href="#/settings/room">Open settings</a></div>`);
  if (s?.profile_warning) banner.push(`<div class="banner err"><div>${esc(s.profile_warning)}</div></div>`);
  if (typeof Dial !== "undefined" && Dial.home(banner)) return redrawCard("#dash-banner", banner.join("")); // TEMPORARY-DIAL
  const ask = Home.asks(state.sessions, s, state.settings);
  if (ask) banner.push(`<div class="banner ask"><div><b>${ask.text}</b> <span class="sub">Copy a small text file and send it to whoever gave you the app. <a class="st-link" href="#/settings/say">What's in it</a></span></div><span class="spacer"></span><button class="btn small" id="ask-copy">Copy feedback</button><button class="icon-btn" id="ask-no" title="Not this time" aria-label="Not this time">✕</button></div>`);
  redrawCard("#dash-banner", banner.join(""));
  if (ask) {
    const done = () => { try { localStorage.setItem("fr.asked", ask.night); } catch {} updateLive(); };
    $("#ask-no").onclick = done;
    $("#ask-copy").onclick = async () => { try { await invoke("copy_feedback", { words: "" }); } catch (e) { toast(esc(e)); return; } toast("Copied. Press Ctrl+V in your chat to paste it."); done(); };
  }

}

// What a page says while there is no game to show yet: the one being played
// doesn't count. title: the page's own; what: what shows up there, and when.
// It follows the status (updateLive).
const playedGames = () => (state.sessions || []).filter((g) => g.id !== state.status?.live?.id);
function noGamesSays(title, what) {
  const s = state.status, say = (h, p) => `<h1>${h}</h1><p>${p}</p>`;
  if (state.gamesLost && !s?.live) return say("Your games couldn't be loaded", TRY_AGAIN);
  if (s?.not_recorded) return say("Not recording", esc(s.not_recorded));
  if (s?.live && !s.skipped_mode) return say("Your first game is on", what);
  if (s?.game_running) return say(title, `${esc(statusWords(s).note)} ${what}`);
  return say(title, `Start THE FINALS with this icon on your desktop. ${what}`) + Marks.shortcut();
}
const noGames = (title, what) => `<div class="hm-none" id="no-games" data-title="${esc(title)}" data-what="${esc(what)}">${noGamesSays(title, what)}</div>`;

// Map identity for the games list: the name as the loading screen shows it,
// the loading screen's block colour, and a still of its promo picture (grabbed
// from footage after each game; colours below are for maps not seen yet).
const MAP_TITLE = { "Nozomi Citadel": "Nozomi/Citadel", "Kyoto 1568": "Kyoto" };
const MAP_COLOUR = { "Fangwai City": [186, 23, 68], "Monaco": [223, 179, 56], "Kyoto 1568": [186, 23, 68], "Galaxy Estates": [214, 127, 35], "Nozomi Citadel": [165, 99, 196] };
function mapLook(map, seed = "") {
  if (!map) return null;
  const art = state.mapArt?.[map];
  const rgb = art?.colour || MAP_COLOUR[map] || null;
  let img = null;
  if (art?.images?.length) {
    // Different games of a map show different stills (time of day, weather).
    let h = 0; for (const ch of seed) h = (h * 31 + ch.charCodeAt(0)) >>> 0;
    img = fileSrc(art.images[h % art.images.length]);
  }
  return { title: MAP_TITLE[map] || map, rgb, img };
}

// CSS variables for a map's colour and picture (drawn by the one rule in pages.css).
function mapVars(look) {
  if (!look) return "";
  return `${look.rgb ? `--mc:rgb(${look.rgb.join(",")});` : ""}${look.img ? `--art:url('${look.img.replace(/'/g, "%27")}');` : ""}`;
}

// The player takes the footage's own shape (ultrawide, 16:10, 4:3...).
function setVideoAspect(v) {
  if (!v?.videoWidth || !v.videoHeight) return;
  const a = Math.min(4, Math.max(1.2, v.videoWidth / v.videoHeight));
  const root = document.documentElement;
  if (Math.abs((parseFloat(root.style.getPropertyValue("--va")) || 16 / 9) - a) < 0.01) return;
  const go = () => root.style.setProperty("--va", a.toFixed(4));
  if ($("#player")) Motion.layout(["#player"], go, ["#player"]); else go();
}

// The games list: the last list known draws straight away (no "Loading"
// pop-in on the way back to it); a fresh list redraws only if it differs.
async function loadGames() {
  const art = askNewest("map_art").catch(() => null);
  try { state.sessions = without(await askNewest("list_sessions")); state.gamesLost = false; }
  catch (e) {
    // What was there stays; with nothing there the page itself says it.
    if (state.sessions?.length) toast("Your games couldn't be loaded just now, so this list may be out of date.");
    state.sessions ||= []; state.gamesLost = true;
  }
  paintSilentMic();
  state.mapArt = (await art) || {};
  Games.draw(); updateLive();
  statsCame();
}
const TRY_AGAIN = `<button class="btn" data-retry>Try again</button>`;
document.addEventListener("click", (e) => { if (e.target.closest?.("[data-retry]")) loadGames(); });
// The games whose stats have come in since they were last asked for. Said once,
// when no other game waits: a whole evening's games are one message. One read
// again had its stats all along.
const statsIn = (() => {
  const waiting = new Set(); let came = [];
  return (games) => {
    for (const id of waiting) if (!games.some((s) => s.id === id && s.reading)) { waiting.delete(id); came.push(id); }
    games.forEach((s) => s.reading && waiting.add(s.id));
    if (waiting.size) return [];
    const now = came.filter((id) => games.some((s) => s.id === id)); came = [];
    return now;
  };
})();
const isOpen = (id) => state.report?.view.session.id === id && location.hash.includes(encodeURIComponent(id));
async function statsCame() {
  const ids = statsIn(state.sessions), views = await Promise.all(ids.map((id) => invoke("get_session", { id }).catch(() => null)));
  // One that couldn't be read says why on its own page.
  const read = ids.filter((_, i) => views[i] && !views[i].session.read_problem), view = (to) => ` <a class="btn small primary" href="${to}">View</a>`;
  if (read.length === 1) toast(`Your stats are in.${isOpen(read[0]) ? "" : view("#/game/" + encodeURIComponent(read[0]))}`, 15000);
  else if (read.length) toast(`Your stats are in for ${read.length} games.${location.hash === "#/games" ? "" : view("#/games")}`, 15000);
}
// The mic gave no sound in the last game: said until it does, another mic is
// picked, or it's closed (muted on purpose).
function paintSilentMic() {
  const el = $("#dash-mic"); if (!el) return;
  const KEY = "fr.micClosed", mic = state.settings?.mic_device || "";
  let closed = null;
  try { closed = localStorage.getItem(KEY); if (closed !== null && closed !== mic) { localStorage.removeItem(KEY); closed = null; } } catch {}
  el.innerHTML = !MicCheck.silent(state.sessions, state.settings, closed) ? "" : `<div class="banner"><div><b>Your mic gave no sound in your last game.</b> <span class="sub">Muted, or the wrong one?</span></div><span class="spacer"></span><a class="btn primary" href="#/settings/rec">Check it</a><button class="icon-btn" title="Close, until you pick another mic">✕</button></div>`;
  if (!el.firstChild) return;
  el.querySelector("button").onclick = () => { try { localStorage.setItem(KEY, mic); } catch {} el.innerHTML = ""; };
}
// Kept games, and which games lose their video next. The limit takes them in
// the app's own order (`goes`, from the games list), never a kept one.
const NEW_GAMES = 3; // the limit is near when this many more wouldn't fit
function storage() {
  const games = (state.sessions || []).filter((s) => !s.older), st = state.status; // the limit is for the folder in use
  const set = (st?.cap_gb ?? state.settings?.storage_cap_gb ?? 15) * 1e9, used = (st?.footage_gb ?? 0) * 1e9, soon = (st?.soon_gb ?? 0) * 1e9; // soon: goes as videos are made smaller
  // The drive may have room for less than the limit.
  const cap = Math.min(set, (st?.limit_gb ?? Infinity) * 1e9), drive = cap < set * 0.99;
  const sizes = games.filter((s) => !s.footage_deleted).map((s) => s.footage_bytes).filter((b) => b > 0).slice(0, 10);
  const size = sizes.length ? sizes.reduce((a, b) => a + b) / sizes.length : 0;
  // What stays of a game whose other videos went is what its saved highlights play in.
  const kept = games.filter((s) => s.kept && s.footage_bytes > 0), saved = games.filter((s) => !s.kept && s.footage_deleted && s.footage_bytes > 0);
  return { cap, drive, used, soon, size, kept, saved, keptBytes: Math.min(used, [...kept, ...saved].reduce((a, s) => a + s.footage_bytes, 0)) }; // two games may share a file
}
// The games whose video goes to free this many bytes, first to last.
function goesFor(bytes) {
  const out = [];
  for (const s of (state.sessions || []).filter((s) => s.goes != null).sort((a, b) => a.goes - b.goes)) {
    if (bytes <= 0) break;
    bytes -= s.footage_bytes; out.push(s);
  }
  return out;
}
function goingNext() { const v = storage(); return v.size ? goesFor(v.used - v.soon + NEW_GAMES * v.size - v.cap) : []; }
// What the storage card says besides how full it is: nothing while there's room.
function storageNote() {
  const v = storage(), next = goingNext().length, waiting = (state.sessions || []).filter((s) => s.reading && !s.older).length;
  const note = (t, warn) => `<div class="note st-line ${warn ? "warn" : ""}">${t}</div>`;
  const less = v.saved.length ? "let go of some you don't need" : "stop keeping a game", what = [v.kept.length && "Kept games", v.saved.length && (v.kept.length ? "saved highlights" : "Saved highlights")].filter(Boolean).join(" and ");
  const help = v.drive ? `Free some space on the drive, or ${less}.` : `<a href="#/settings/room" class="st-link">Raise the limit</a> or ${less}.`;
  const small = v.drive ? note(`The drive has room for only ${gb(v.cap)} of that.`) : "";
  const kept = v.kept.length ? `${v.kept.length} game${v.kept.length === 1 ? "" : "s"} kept · ${gb(Math.min(v.used, v.kept.reduce((a, s) => a + s.footage_bytes, 0)))}` : "";
  if (what && v.keptBytes >= v.cap) return note(`<b>${what} fill ${v.drive ? "all the room on the drive" : "the whole limit"}</b> (${gb(v.keptBytes)}). A new game's video stays only until the next game is finished. ${help}`, true);
  if (what && v.cap - v.keptBytes < NEW_GAMES * v.size) return small + note(`<b>${what} fill ${gb(v.keptBytes)} of it.</b> New games lose their video after a game or two. ${help}`, true);
  if (v.used > v.cap && waiting) return note(`Over the limit until ${waiting === 1 ? "1 game has" : waiting + " games have"} been read.`);
  if (v.used > v.cap && v.soon) return note(`Over the limit until the newest videos have been made smaller.`);
  return small + (kept ? note(kept) : "") + (next ? note(`<button class="st-link" id="to-next">See the ${next === 1 ? "video that goes" : `${next} videos that go`} soon</button>`) : "");
}
function keepBtn(s) {
  if (s.id === state.status?.live?.id || (!s.kept && !s.footage_bytes)) return "";
  return `<button class="keep ${s.kept ? "on" : ""}" data-keep="${esc(s.id)}" aria-pressed="${!!s.kept}" title="${s.kept ? KEPT_TIP : KEEP_TIP}">${ICON.mark}${s.kept ? "Kept" : "Keep"}</button>`;
}
const KEEP_TIP = "Keep this game's video: the app won't remove it to make room", KEPT_TIP = "The app won't remove this game's video. Click to stop keeping it";
function wireKeep(el) {
  $$("[data-keep]", el).forEach((b) => (b.onclick = async (e) => {
    e.stopPropagation();
    const keep = b.getAttribute("aria-pressed") !== "true";
    b.setAttribute("aria-pressed", keep); // at once: a second click is the other choice
    if (!(await keepGame(b.dataset.keep, keep))) b.setAttribute("aria-pressed", !keep);
  }));
}
async function keepGame(id, keep) {
  try { await invoke("keep_game", { id, keep }); } catch (e) { toast(esc(e)); return false; }
  toast(keep ? "Kept. Its video stays until you delete the game." : "No longer kept. Its video can go when new games need the room. Its stats stay.");
  loadGames();
  return true;
}
// What goes soon says so on its card: a game, and each highlight of it that
// isn't saved (`data-goes`: the game's id, or `BestMoments.idOf`).
function paintGoing() {
  const on = new Set(goingNext().flatMap((s) => [s.id, ...(s.moments || []).filter((m) => !m.saved).map((m) => BestMoments.idOf({ s, m }))]));
  $$("[data-goes]").forEach((el) => el.classList.toggle("going", on.has(el.dataset.goes)));
}
const goesTag = (keep) => `<mark class="goes" title="Its video makes room for your next games. Press ${keep} and it stays.">${ICON.clock}Goes soon</mark>`;
async function deleteGame(id) {
  try {
    const [copies, frees] = await Promise.all([invoke("game_copies", { id }), invoke("video_frees", { id })]);
    const pick = await ask(deleteHtml(copies, state.sessions.find((s) => s.id === id), readingPct(id) == null ? frees : 0));
    if (!pick) return;
    const [what, all] = pick.split("+"), also = all == null ? [] : copies.map((c) => c.folder);
    going.set(id, what); loadGames();
    if (await undone()) { going.delete(id); return loadGames(); }
    const left = await invoke(what === "video" ? "delete_video" : "delete_session", { id, also });
    if (left?.length) toast(leftText(left), 12000);
  } catch (err) { toast(esc(err)); }
  going.delete(id); loadGames();
}
// Deleted on the page, and for real only when Undo is gone: nothing has to be brought back.
const going = new Map();
const without = (l) => l.flatMap((s) => (going.get(s.id) === "game" ? [] : going.has(s.id) ? [{ ...s, footage_deleted: true, footage_bytes: 0, was_bytes: null, kept: false, moments: (s.moments || []).map((m) => (m.saved ? m : { ...m, watch: false })) }] : [s]));
function undone(ms = 8000) {
  undone.last?.(false); // the one before it can't be undone anymore
  return new Promise((done) => {
    undone.last = done; setTimeout(done, ms, false);
    toast(`Deleted <span>·</span> <button class="st-link" id="undo">Undo</button>`, ms);
    $("#undo").onclick = () => { done(true); toast("It's back.", 2500); };
  });
}

// Two choices, and under each what goes and what stays. The same game may be
// in other folders too, as somebody copied it: those go only when ticked.
// frees: the bytes just the video would free. None while it's being read.
function deleteHtml(copies, s, frees) {
  const saved = (s?.moments || []).filter((m) => m.saved).length, many = copies.length > 1, folders = copies.map((c) => `<b>${esc(c.folder)}</b>`).join(" and ");
  const pick = (value, name, line) => `<button class="ask-pick" value="${value}"><b>${name}</b><span>${line}</span></button>`;
  const game = saved ? `Its stats leave Progress, and ${saved === 1 ? "the highlight you saved is" : `the ${saved} highlights you saved are`} gone for good.` : "Its stats leave Progress, and it's gone for good.";
  // Without a video there's only the game. Stats that weren't read yet can't stay.
  return `<h2 id="ask-t">Delete this game?</h2>
    <p>${s?.started_ms ? `${esc(Game.nameOf(s))}, ${when(s.started_ms).day.replace(/^(Today|Yesterday)$/, (d) => d.toLowerCase())} at ${when(s.started_ms).time}` : ""}${s?.kept || copies.some((c) => c.kept) ? ". You're keeping it" : ""}</p>
    ${frees && !s?.footage_deleted && !s?.reading ? pick("video", "Just the video", `Frees up ${gb(frees)}. Your stats${saved ? " and saved highlights" : ""} stay.`) : ""}
    ${pick("game", "The whole game", copies.length ? `<i>${game}</i><i>Only here. It stays in the other ${many ? "folders" : "folder"}, with its stats.</i>` : game)}
    <div class="ask-btns">${copies.length ? `<label><input type="checkbox"><span>Also the ${many ? "copies" : "copy"} in ${folders}</span></label>` : ""}<button class="btn ghost" value="" autofocus>Cancel</button></div>`;
}
function leftText(left) {
  return `Deleted here. It couldn't be deleted in ${left.map(esc).join(" and ")}, so it's still there. Is that drive connected?`;
}
// A question in the app's own look: the value of the button, or null for none.
function ask(html) {
  const el = document.createElement("dialog");
  el.className = "ask"; el.setAttribute("aria-labelledby", "ask-t");
  el.innerHTML = html;
  document.body.append(el);
  return new Promise((done) => {
    $$("button", el).forEach((b) => (b.onclick = () => el.close(b.value && b.value + ($("input:checked", el) ? "+" : ""))));
    el.onclose = () => { el.remove(); done(el.returnValue || null); }; // Esc: nothing
    el.showModal();
  });
}

// The window is being closed while something is still being done (`work`: the
// app's own count, engine.rs): finish it in the tray, or leave it for next time?
function closeHtml(work) {
  const line = (n, one, many) => (n ? `<li>${n === 1 ? one : `<b>${n}</b> ${many}`}</li>` : "");
  return `<h2 id="ask-t">The app isn't done yet</h2>
    <ul>${line(work.read, "<b>1</b> game is still being read", "games are still being read")}${line(work.shrink, "<b>1</b> video is still being made smaller", "videos are still being made smaller")}${line(work.saving ? 1 : 0, "A video is still being saved")}</ul>
    <p>In the tray, next to the clock, it finishes this out of sight and then closes by itself.</p>
    <p>${work.read || work.shrink ? "If you close it now, nothing is lost: it goes on the next time you open the app." : ""}${work.saving ? " The video being saved gets one more minute. If that isn't enough, you have to save it again." : ""}</p>
    <div class="ask-btns"><button class="btn primary" value="tray" autofocus>Keep going in the tray</button><button class="btn" value="close">Close anyway</button><button class="btn ghost" value="">Cancel</button></div>`;
}
async function askClose(work) {
  if (askClose.open) return;
  askClose.open = true; const pick = await ask(closeHtml(work)); askClose.open = false;
  if (!pick) return;
  if (pick === "tray") location.hash = "#/games"; // no replay holds a video open, and it's the page to come back to
  invoke("close_answer", { keep: pick === "tray" }).catch((e) => toast(esc(e)));
}

// ------------------------------------------------------------- report
let footage = null;
// Jumping to an event starts this long before it (`lead_in_s`).
const LEAD = () => Math.round((state.settings?.lead_in_s ?? 5) * 1000);
const svg = (d, extra = "") => `<svg viewBox="0 0 20 20" aria-hidden="true" ${extra}>${d}</svg>`;
const ICON = {
  heard: svg(`<path d="M3.6 12.5V10a6.4 6.4 0 0 1 12.8 0v2.5" fill="none" stroke="currentColor" stroke-width="2"/><rect x="2.4" y="11" width="4.2" height="6.4" rx="1.6" fill="currentColor"/><rect x="13.4" y="11" width="4.2" height="6.4" rx="1.6" fill="currentColor"/>`, 'width="19" height="19"'),
  sliders: '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2.4" aria-hidden="true"><path d="M3 7h9M18 7h3M3 17h3M12 17h9"/><circle cx="15" cy="7" r="2.8"/><circle cx="9" cy="17" r="2.8"/></svg>',
  clip: svg(`<g fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><circle cx="5" cy="5.5" r="2.3"/><circle cx="5" cy="14.5" r="2.3"/><path d="M7 6.8 17 14.5M7 13.2 17 5.5"/></g>`),
  play: svg(`<path d="M5.6 4.2v11.6a.8.8 0 0 0 1.2.7l9.3-5.8a.8.8 0 0 0 0-1.4L6.8 3.5a.8.8 0 0 0-1.2.7z" fill="currentColor"/>`),
  plus: svg(`<path d="M10 4.5v11M4.5 10h11" stroke="currentColor" stroke-width="1.9" stroke-linecap="round"/>`),
  pause: svg(`<rect x="5" y="4" width="3.6" height="12" rx="1" fill="currentColor"/><rect x="11.4" y="4" width="3.6" height="12" rx="1" fill="currentColor"/>`),
  prev: svg(`<rect x="4" y="4.5" width="2.2" height="11" rx="1" fill="currentColor"/><path d="M16 5.3v9.4a.7.7 0 0 1-1.1.6L8.4 10.6a.7.7 0 0 1 0-1.2l6.5-4.7a.7.7 0 0 1 1.1.6z" fill="currentColor"/>`),
  next: svg(`<rect x="13.8" y="4.5" width="2.2" height="11" rx="1" fill="currentColor"/><path d="M4 5.3v9.4a.7.7 0 0 0 1.1.6l6.5-4.7a.7.7 0 0 0 0-1.2L5.1 4.7a.7.7 0 0 0-1.1.6z" fill="currentColor"/>`),
  fs: svg(`<path d="M3.5 7.5v-4h4M12.5 3.5h4v4M16.5 12.5v4h-4M7.5 16.5h-4v-4" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>`),
  fsExit: svg(`<path d="M7.5 3.5v4h-4M16.5 7.5h-4v-4M12.5 16.5v-4h4M3.5 12.5h4v4" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>`),
  close: svg(`<path d="M5 5l10 10M15 5L5 15" stroke="currentColor" stroke-width="1.9" stroke-linecap="round"/>`),
  clock: svg(`<circle cx="10" cy="10" r="7.6" fill="none" stroke="currentColor" stroke-width="2.2"/><path d="M10 5.6V10l3 2.2" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"/>`),
  mark: svg(`<path d="M6 3.5h8a1 1 0 0 1 1 1v12l-5-3.2L5 16.5v-12a1 1 0 0 1 1-1z" fill="currentColor"/>`),
  pencil: svg(`<path d="M13.6 3.6a1.9 1.9 0 0 1 2.7 2.7l-8.6 8.6-3.6.9.9-3.6z" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round"/><path d="M12 5.2l2.8 2.8" stroke="currentColor" stroke-width="1.6"/>`),
  vol: (lvl) => svg(`<path d="M3 7.6h2.6L9.4 4.5a.5.5 0 0 1 .8.4v10.2a.5.5 0 0 1-.8.4L5.6 12.4H3a.6.6 0 0 1-.6-.6V8.2a.6.6 0 0 1 .6-.6z" fill="currentColor"/>${lvl === 0 ? `<path d="M13 7.5l5 5M18 7.5l-5 5" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"/>` : `<path d="M12.6 7.4a3.6 3.6 0 0 1 0 5.2" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"/>${lvl > 1 ? `<path d="M14.9 5.1a6.8 6.8 0 0 1 0 9.8" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"/>` : ""}`}`),
};

// Fullscreen the replay stage (video + timeline + controls). The Tauri window
// goes fullscreen too, so it covers the whole monitor. The element that goes
// fullscreen is the one around the page, with the stage filling it: a report
// drawn again replaces the stage, which would end its fullscreen.
let fsScroll = null; // where the page was; it's shorter while the stage fills the screen
async function toggleFullscreen(what = document.querySelector(".stage") && $("#app")) {
  if (!what) return;
  const win = T?.window?.getCurrentWindow?.();
  if (!document.fullscreenElement) {
    fsScroll = $("#app").scrollTop;
    try { await what.requestFullscreen(); } catch {}
    try { await win?.setFullscreen(true); } catch {}
  } else {
    try { await document.exitFullscreen(); } catch {}
    try { await win?.setFullscreen(false); } catch {}
  }
}
document.addEventListener("fullscreenchange", () => {
  toastUp(); // what fills the screen came over it
  Motion.anim(document.querySelector(".stage"), [{ opacity: 0.55, transform: "scale(.985)" }, { opacity: 1, transform: "none" }], { duration: Motion.dur("slow") });
  const fs = document.querySelector("#b-fs"); if (fs) fs.innerHTML = document.fullscreenElement ? ICON.fsExit : ICON.fs;
  if (!document.fullscreenElement) {
    if (fsScroll != null) $("#app").scrollTop = fsScroll;
    fsScroll = null;
    try { T?.window?.getCurrentWindow?.().setFullscreen(false); } catch {}
  }
});
// Bring a row into view inside its own list only: scrollIntoView also
// scrolls the page and every scrolling parent under the user.
function revealIn(list, row) {
  if (!list || !row) return;
  const lr = list.getBoundingClientRect(), rr = row.getBoundingClientRect();
  if (rr.top < lr.top) list.scrollTop -= lr.top - rr.top;
  else if (rr.bottom > lr.bottom) list.scrollTop += rr.bottom - lr.bottom;
}
function closeWhoPop() { document.getElementById("who-pop")?.remove(); $$("#events .ev.editing").forEach((x) => x.classList.remove("editing")); }
function teardownReport() {
  closeWhoPop();
  if (footage) { footage.destroy(); footage = null; }
  const st = state.report?._stash; if (st) { st.footage.destroy(); state.report._stash = null; }
  document.onkeydown = null;
  fsScroll = null;
  if (document.fullscreenElement) document.exitFullscreen().catch(() => {});
}

// The video is there as soon as it has the picture asked for: not black, and
// not the file's first picture on the way to it. Once, and never faded again.
function showWhenReady(video) {
  video.style.opacity = "0";
  const show = (e) => {
    if (e && video.seeking) return;
    clearTimeout(late); video._shown = true; video.style.opacity = "";
    for (const k of ["seeked", "loadeddata"]) video.removeEventListener(k, show);
  };
  const late = setTimeout(show, 3000);
  for (const k of ["seeked", "loadeddata"]) video.addEventListener(k, show);
}
class Footage {
  constructor(video, chunks, onTime, onGap) {
    this.v = video;
    this.chunks = []; this.cur = -1; this.pending = null; this.onTime = onTime; this.onGap = onGap; this.wantPlay = false;
    // Separate tracks play from their own files beside each chunk, kept in
    // step with the video (same time, speed, play and pause).
    this.audio = {}; this.bad = false; this.onTracks = null; this._lastSync = 0;
    // What is played: `range` (all of it when null), from `home` when started
    // over. `on`: got to this file by playing on. `broken`: files that can't
    // be played, taken for not recorded. `lost`: where that was found out.
    this.range = null; this.home = null; this.on = false; this.broken = new Set(); this.lost = null;
    for (const [k] of TRACKS) {
      const a = new Audio(); a.preload = "auto"; a.preservesPitch = true;
      a.addEventListener("loadedmetadata", () => this.sync(true));
      a.addEventListener("error", () => { if (a.getAttribute("src")) { this.bad = true; this.applySound(); } });
      this.audio[k] = a;
    }
    const sync = () => this.sync(true);
    this._sync = { play: sync, pause: sync, seeked: sync, ratechange: sync, waiting: sync, playing: sync };
    for (const [e, f] of Object.entries(this._sync)) video.addEventListener(e, f);
    this._h = {
      meta: () => { setVideoAspect(this.v); if (this.pending != null) { this.v.currentTime = Math.max(0, this.pending / 1000); this.pending = null; } if (this.wantPlay) this.v.play().catch(() => {}); },
      time: () => { if (!Seen.now()) this.sync(false); this.tick(); },
      ended: () => { if (!this.next()) this.onStop?.(); },
      error: () => this.broke(),
      play: () => { if (this.cur >= 0) this.onGap(null); },
    };
    if (!video._shown) showWhenReady(video);
    video.addEventListener("loadedmetadata", this._h.meta);
    video.addEventListener("timeupdate", this._h.time);
    video.addEventListener("ended", this._h.ended);
    video.addEventListener("error", this._h.error);
    video.addEventListener("play", this._h.play);
    // Every frame while it's seen; else the video's own "timeupdate" is enough.
    this.raf = () => { this._r = 0; if (!Seen.now()) return; if (!this.v.paused) { this.tick(); this.sync(false); } this._r = requestAnimationFrame(this.raf); };
    this._seen = () => { if (!this._r) this._r = requestAnimationFrame(this.raf); };
    document.addEventListener("seen", this._seen); this._seen();
    this.setChunks(chunks);
    this.applySound();
  }
  // The game's files as they are now: the last one, and sound tracks, can
  // come while the report is open. The one playing plays on.
  setChunks(chunks) {
    const file = this.chunks[this.cur]?.file, had = String(this.tracks());
    this.chunks = chunks.filter((c) => c.exists && !this.broken.has(c.file + c.bytes)).sort((a, b) => a.start_ms - b.start_ms);
    this.cur = this.chunks.findIndex((c) => c.file === file);
    if (String(this.tracks()) !== had) this.loadTracks();
  }
  destroy() {
    cancelAnimationFrame(this._r); document.removeEventListener("seen", this._seen); this._hold?.remove(); this._hold = null;
    for (const [e, f] of Object.entries(this._sync)) this.v.removeEventListener(e, f);
    for (const a of Object.values(this.audio)) { a.pause(); a.removeAttribute("src"); a.load(); }
    this.boost?.destroy(); this.boost = null;
    this.v.pause();
    this.v.removeAttribute("src"); this.v.load();
  }
  // The current chunk's separate tracks (["game", path] pairs), if they play.
  tracks() { const c = this.chunks[this.cur]; return !this.bad && c && c.tracks?.length ? c.tracks : []; }
  hasTrack(k) { return this.tracks().some(([t]) => t === k); }
  // With separate tracks the video's own (mixed) sound is silenced and each
  // track plays at its own level; without them the video plays as before.
  applySound() {
    const side = this.tracks().length > 0;
    this.v.volume = Math.max(0, Math.min(1, Sound.vol));
    // One sound with friends and music in it: a highlight and a clip are silent
    // until all of it is picked, as the saved clip is.
    const kept = !!this.chunks[this.cur]?.whole_sound && !!Sound.mode() && Sound.mode() !== "all";
    this.v.muted = Sound.muted || side || kept;
    const have = side ? this.tracks().map(([t]) => t) : [], loud = Sound.loud(have), vol = Sound.muted ? 0 : Sound.vol;
    if (loud && !this.boost) { this.boost = new Boost(this.audio); this.boost.run(!this.v.paused); }
    if (this.boost) { this.boost.main.gain.value = vol; this.boost.limited(loud); }
    for (const [k, a] of Object.entries(this.audio)) {
      const own = have.includes(k) ? Sound.plays(k) : 0;
      if (this.boost) this.boost.tracks[k].gain.value = own;
      else { a.volume = vol * own; a.muted = vol * own === 0; }
    }
    this.onTracks?.(have);
  }
  // Keeps the track files on the video's time. `hard`: after a seek, speed
  // change, play or pause. Otherwise only a drift over 0.15 s is corrected.
  sync(hard) {
    const v = this.v, now = performance.now();
    if (!hard && now - this._lastSync < 250) return;
    this._lastSync = now;
    const run = !v.paused && !v.seeking && v.readyState >= 3;
    if (hard) this.boost?.run(!v.paused);
    for (const [k, a] of Object.entries(this.audio)) {
      if (!a.getAttribute("src")) continue;
      if (a.playbackRate !== v.playbackRate) a.playbackRate = v.playbackRate;
      const t = v.currentTime;
      if (!a.seeking && (hard || Math.abs(a.currentTime - t) > 0.15)) { try { a.currentTime = t; } catch {} }
      if (!run || !this.hasTrack(k) || (a.duration && t >= a.duration)) { if (!a.paused) a.pause(); }
      else if (a.paused) a.play().catch(() => {});
    }
  }
  loadTracks() {
    this.bad = false;
    const have = Object.fromEntries(this.tracks().map(([k, p]) => [k, p]));
    for (const [k, a] of Object.entries(this.audio)) {
      a.pause();
      if (have[k]) a.src = fileSrc(have[k]);
      else if (a.getAttribute("src")) { a.removeAttribute("src"); a.load(); }
    }
    this.applySound();
  }
  // While a file opens the video says 0 and paused: where it will start, and
  // whether it will play, count instead.
  abs() { return this.cur < 0 ? this.lost : this.chunks[this.cur].start_ms + (this.pending ?? this.v.currentTime * 1000); }
  span() { return this.chunks.length ? [this.chunks[0].start_ms, this.chunks[this.chunks.length - 1].end_ms] : null; }
  // Moving to another file blanks a <video> until the new one decodes: a
  // still of the current frame covers it until then.
  hold() {
    const v = this.v;
    if (v.readyState < 2 || !v.videoWidth || !v.parentNode) return;
    this.unhold();
    const c = document.createElement("canvas");
    c.width = v.videoWidth; c.height = v.videoHeight; c.className = "hold";
    try { c.getContext("2d").drawImage(v, 0, 0); } catch { return; }
    v.after(c); this._hold = c;
    // Every file switch ends in a seek (to the offset, even 0): its frame is decoded by "seeked".
    const done = () => { v.removeEventListener("seeked", done); if (this._hold === c) this.unhold(); };
    v.addEventListener("seeked", done);
    clearTimeout(this._holdT); this._holdT = setTimeout(done, 2000);
  }
  // The still fades out over the new frame rather than cutting to it.
  unhold() {
    const c = this._hold; if (!c) return;
    this._hold = null;
    const a = Motion.anim(c, [{ opacity: 1 }, { opacity: 0 }], { duration: Motion.dur("fast"), fill: "forwards" });
    if (a) a.finished.then(() => c.remove(), () => c.remove()); else c.remove();
  }
  load(i, offsetMs, play) {
    this.wantPlay = play; this.on = false; this.lost = null;
    if (i !== this.cur) {
      if (this.cur >= 0) this.hold();
      this.cur = i; this.pending = offsetMs;
      // The size too: a file made smaller since is another video.
      this.v.src = fileSrc(this.chunks[i].path) + (T ? `?v=${this.chunks[i].bytes}` : "");
      this.loadTracks();
    } else if (this.v.readyState < 1) {
      // Still loading this file: seek once it's ready.
      this.pending = offsetMs;
    } else {
      this.v.currentTime = Math.max(0, offsetMs / 1000);
      if (play) this.v.play().catch(() => {});
    }
    this.onGap(null);
  }
  // The one place that says where in the footage a time is: { i, t }, the file
  // and the time in it, or null where there's nothing to show. What a stretch
  // that wasn't recorded does depends on why you go there:
  //   "go", "play"  on to what comes next
  //   "event"       the same, if that is in time for the event itself
  //   "back", "on"  a step: over it, with what is left of the step (`step`)
  //   "drag"        its nearer end, if that is close by
  static place(chunks, t, why = "go", range = null, { step = Infinity, lead = LEAD() } = {}) {
    const [from, to] = range || [-Infinity, Infinity], in_ = (c) => c.end_ms > from && c.start_ms < to;
    t = Math.max(from, Math.min(to, t));
    const at = (i, x) => ({ i, t: Math.max(0, Math.min(chunks[i].end_ms - chunks[i].start_ms - Footage.END, x)) });
    let i = chunks.findIndex((c) => in_(c) && t >= c.start_ms && t < c.end_ms);
    if (i >= 0) return at(i, t - chunks[i].start_ms);
    const n = chunks.findIndex((c) => in_(c) && c.start_ms > t), p = chunks.findLastIndex((c) => in_(c) && c.end_ms <= t);
    const start = () => at(n, 0), end = () => at(p, Infinity), after = n < 0 ? Infinity : chunks[n].start_ms - t, before = p < 0 ? Infinity : t - chunks[p].end_ms;
    if (n < 0 && p < 0) return null;
    if (why === "event") return after <= lead ? start() : null;
    if (why === "drag") return Math.min(after, before) > 10e3 ? null : after < before ? start() : end();
    if (why === "back") return p < 0 ? start() : n < 0 ? end() : at(p, chunks[p].end_ms - chunks[p].start_ms - Math.min(after, step));
    if (why === "on" && p >= 0 && n >= 0) return at(n, Math.min(before, step));
    return n >= 0 ? start() : end();
  }
  static END = 40; // short of a file's very end, which would start the next one
  seek(abs, play = this.pending != null ? this.wantPlay : !this.v.paused, why = "go") {
    if (!this.chunks.length) return; // the page says why (noFootage)
    const at = Footage.place(this.chunks, abs, why, this.range, { step: Math.abs(abs - (this.abs() ?? abs)) || Infinity });
    // Not recorded: it stays where it was, and says so.
    if (!at) { this.wantPlay = false; this.v.pause(); this.onTime(this.abs()); this.onGap("There's no video of this part."); return; }
    this.onSeek?.(abs);
    this.load(at.i, at.t, play);
  }
  // Plays on into the next file. False at the end.
  next(from = this.cur + 1) {
    if (!this.chunks[from] || this.chunks[from].start_ms >= (this.range?.[1] ?? Infinity)) return false;
    this.load(from, 0, true); this.on = true; return true;
  }
  // The time went on. What is played ends at the end of the range.
  tick() {
    this.onTime(this.abs());
    if (this.range && !this.v.paused && !this.v.seeking && this.pending == null && this.abs() >= this.range[1]) this.v.pause();
  }
  // This file can't be played: from now on it's as if it wasn't recorded.
  // Playing on goes over it; gone to by hand, the player stays there.
  broke() {
    const c = this.chunks[this.cur]; if (!c || !this.v.getAttribute("src")) return;
    const on = this.on || (this.pending == null && !this.v.paused), at = this.cur;
    this.lost = this.abs(); this.broken.add(c.file + c.bytes);
    this.chunks = this.chunks.filter((x) => x !== c); this.cur = -1; this.pending = null; this.unhold(); this.loadTracks();
    if (on && this.next(at)) toast("Part of this video can't be played, so it was skipped.");
    else { this.wantPlay = false; this.v.pause(); this.onGap("This part of the video can't be played."); }
  }
  // At the end of what there is to play?
  over() {
    const z = this.range?.[1] ?? Infinity, last = this.chunks.findLast((c) => c.start_ms < z);
    return this.v.ended || (!!last && this.abs() >= Math.min(z, last.end_ms) - 3 * Footage.END);
  }
  // Play goes on from here; at the end, or outside of what is played, from the start.
  play() {
    const t = this.abs();
    if (t == null || this.over() || t < (this.range?.[0] ?? -Infinity) - 1000) this.seek(this.home ?? this.chunks[0]?.start_ms, true, "play");
    else if (this.cur < 0) this.seek(t, true, "play");
    else this.v.play().catch(() => {});
  }
  toggle() { this.v.paused || this.cur < 0 ? this.play() : this.v.pause(); }
}

async function renderReport(id) {
  const left = pageLeft();
  // "Loading" only if it's slow; otherwise the last page holds until the report is ready.
  const slow = setTimeout(() => { if (!left()) setPage(`<div class="page"><div class="empty">Loading report…</div></div>`); }, 400);
  let view;
  if (!state.mapArt) { try { state.mapArt = (await invoke("map_art")) || {}; } catch { state.mapArt = {}; } }
  await state.showing;
  try { view = await invoke("get_session", { id }); }
  catch (e) { clearTimeout(slow); if (!left()) setPage(`<div class="page"><div class="empty">Couldn't load this game: ${esc(e)}</div></div>`); return; }
  clearTimeout(slow);
  if (left()) return;
  const prev = state.report && state.report.view.session.id === id ? state.report : null;
  // Opened from a moment on another page: that highlight, playing.
  const spot = state.openMoment?.game === id, pick = spot && !state.openMoment.seek;
  state.report = { view, matchIdx: prev && !spot ? prev.matchIdx : (view.session.matches.length === 1 ? 0 : -1), filter: prev && prev.filter === "team" ? "team" : "key", tab: prev && !spot ? prev.tab : "replay", side: pick ? "picks" : prev?.side, pick: spot ? null : prev?.pick, names: prev?.names, quiet: prev?.quiet };
  drawReport();
}

// A game from before the app measured how loud its mic and comms are: done
// the first time it's opened, and heard as soon as it's known.
async function evenVoices(view, still = () => state.report?.view === view) {
  const has = (c, k) => c.tracks?.some(([t]) => t === k);
  if (view.live || view.session.voices || view.evening || !view.chunks.some((c) => has(c, "mic") && has(c, "other"))) return;
  view.evening = true;
  try { view.gains = await invoke("even_voices", { id: view.session.id }); } catch { return; }
  if (!still()) return;
  Sound.even(view.gains); footage?.applySound();
}

// "Read again" in the game's menu, only where it can make the numbers better
// (the app looks for the game's video and sharp pictures when it's opened).
async function offerReadAgain(id) {
  let can = false; try { can = await invoke("can_read_again", { id }); } catch { /* not offered */ }
  const box = $("#again-box"), r = state.report;
  if (!box || r?.view.session.id !== id) return;
  box.hidden = !can;
  $("#read-again").onclick = async () => {
    let v; try { v = await invoke("read_again", { id }); } catch (e) { toast(esc(e)); return; }
    if (state.report !== r || r.view.session.id !== id) return;
    const t = footage?.abs(), playing = footage && !footage.v.paused;
    r.view = v;
    if (!drawReport("edit") && t != null) footage.seek(t, playing);
  };
}

// What the replay plays and shows: [from, to, where its clock starts]. The app
// says where the game ends in its footage (`Session::shown`, the same for an
// exported video); one round goes on for ten seconds after it. Never past the
// end of the video, so its clock ends where the video does.
function reportRange() {
  const { view, matchIdx } = state.report, s = view.session, m = s.matches[matchIdx], shown = view.span;
  const chunkEnd = view.chunks.length ? view.chunks[view.chunks.length - 1].end_ms : null, from = (m || s).started_ms;
  const over = m && matchIdx < s.matches.length - 1 ? m.ended_ms ?? s.ended_ms : (m?.ended_ms ?? s.ended_ms) && (shown?.[1] - 10000 || m?.ended_ms || s.ended_ms);
  if (over == null) return [from - 15000, chunkEnd ?? Date.now(), from]; // still going on
  const end = over + 10000, last = Math.max(...view.chunks.filter((c) => c.exists && c.start_ms < end).map((c) => c.end_ms));
  return [from - 15000, last > (m?.ended_ms ?? s.ended_ms ?? over) ? Math.min(end, last) : end, from];
}

// Team colours are fixed in THE FINALS (your team is always blue), so the
// palette is too; a colour measured off the screen can be thrown by lighting.
const DEFAULT_TEAM = { blue: [26, 140, 185], orange: [211, 116, 28], pink: [208, 58, 150], purple: [140, 82, 214] };
// With only two teams the game draws the other one red, and what counts is who got it.
const RED = [226, 48, 76], DUEL = /^(Team Deathmatch|Power Shift|Terminal Attack|Head 2 Head|Point Break)\b/;
function duel() { return DUEL.test(state.report?.view?.session?.mode || ""); }
function teamRgbArr(slot) { return slot && slot !== "blue" && duel() ? RED : DEFAULT_TEAM[slot] || null; }
function teamRgb(slot) { const c = teamRgbArr(slot); return c ? `rgb(${c[0]},${c[1]},${c[2]})` : "#9a96a1"; }
// Lighter variant for text on the dark background.
function teamText(slot) {
  const c = teamRgbArr(slot); if (!c) return "var(--text)";
  const m = (v) => Math.round(v + (255 - v) * 0.28);
  return `rgb(${m(c[0])},${m(c[1])},${m(c[2])})`;
}
const nameHtml = (n, slot) => (n ? `<b class="tn" style="color:${teamText(slot)}">${esc(n)}</b>` : `<span class="note">someone</span>`);
const tIcon = (kind, slot, cls = "") => `<span class="ti ${kind} ${cls}" style="color:${teamRgb(slot)}"></span>`;
const teamLabel = (m, slot) => {
  const t = m?.lobby?.teams?.find((x) => x.slot === slot);
  return t?.name || (slot ? slot[0].toUpperCase() + slot.slice(1) + " team" : "A team");
};

// Replay view options, remembered between games.
const viewPrefs = {
  get(k) { try { return localStorage.getItem("fr." + k) === "1"; } catch { return false; } },
  set(k, v) { try { localStorage.setItem("fr." + k, v ? "1" : "0"); } catch {} },
};
// Removed by hand, or the same event read twice.
const gone = (e) => e.status === "removed" || e.status === "duplicate" || e.status === "misread";

// After a match ends the scoreboard has settled every reading: doubtful and
// removed ones are hidden unless "show everything" is on. During a live match
// they stay visible so they can be corrected as you go.
function solid(e) {
  if (viewPrefs.get("showAll")) return true;
  return !(gone(e) || (e.status === "disputed" && e.match.ended_ms));
}
function playerName(m) { return m.lobby?.players?.find((p) => p.is_player)?.name || state.report.view.session.player_name || ""; }
// Who a revive involves, from your side: "you" revived someone, someone
// revived "me", or two teammates ("mate"), also when one of them wasn't read.
function reviveSide(k, m) {
  const me = playerName(m);
  if (k.killer && k.killer === me) return "you";
  if (k.victim && k.victim === me) return "me";
  return "mate";
}

// The teammate kill an assist belongs to: the one the report paired it with
// (its victim is the assist's name), else the closest within a few seconds.
function assistKill(e, m) {
  if (!m) return null;
  const near = (m.kills || [])
    .filter((k) => !k.revive && !k.team_wipe && !k.duplicate && k.killer_team === "blue" && k.victim_team !== "blue" && !k.player_involved && Math.abs(k.t_ms - e.t_ms) <= 6000)
    .sort((x, y) => Math.abs(x.t_ms - e.t_ms) - Math.abs(y.t_ms - e.t_ms));
  return (e.detail && near.find((k) => k.victim === e.detail)) || near[0] || null;
}
// Stat-bar keys an item answers to (hovering a stat highlights these).
function itemStats(it) {
  if (it.type === "mine") return it.status === "inferred" ? [] : it.kind === "elim" ? ["elim"] : it.kind === "death" ? ["death"] : it.kind === "assist" ? ["assist"] : [];
  if (it.type === "kill") {
    const out = [];
    if (it.k.revive && !it.k.no_credit && reviveSide(it.k, it.match) === "you") out.push("revive");
    if (!it.k.revive && it.match.events.some((e) => e.kind === "assist" && solid({ ...e, match: it.match }) && assistKill(e, it.match) === it.k)) out.push("assist");
    return out;
  }
  return [];
}
// What can be hidden: the rows of the timeline, and who joined or left (hidden
// until ticked in the feed's menu).
const legendOn = (k) => { let v = null; try { v = localStorage.getItem("fr.lg." + k); } catch {} return v == null ? k === "elim" || k === "death" : v === "1"; };
const setLegendOn = (k, v) => viewPrefs.set("lg." + k, v);
// All revives had one switch before: the new ones start out as it was left.
try { for (const k of ["fr.lg.revived", "fr.lg.materevive"]) if (localStorage.getItem(k) == null) localStorage.setItem(k, localStorage.getItem("fr.lg.revive") === "1" ? "1" : "0"); } catch {}
// What the timeline can show, in the rows of its menu: [its switch, its name, its sign, the sign's colour].
const SHOW = [
  ["You", [["elim", "Elims", "elim"], ["death", "Deaths", "death"], ["revive", "Revives", "revive", "blue"], ["revived", "Got revived", "revived", "me"], ["assist", "Assists", "assist"]]],
  ["Teammates", [["mateelim", "Elims", "elim"], ["matedeath", "Deaths", "death"], ["materevive", "Revives", "materevive", "blue"]]],
  ["Game", [["cash", "Cashouts", "cashout_complete"], ["gold", "Highlights"]]],
];
const showMenu = () => SHOW.map(([name, l]) => `<div role="group" aria-label="${name}"><b>${name}</b>${l.map(([k, label, sign, team]) => `<label><input type="checkbox" data-k="${k}" ${legendOn(k) ? "checked" : ""}>${sign ? Marks.mark(sign, Marks.color(team)) : Picks.STAR}${label}</label>`).join("")}</div>`).join("");

// Everything listed for the selected range: your own events, team fights and
// lobby changes, as one time-ordered list.
function rangeItems(filter = state.report.filter) {
  const { view, matchIdx } = state.report; const s = view.session;
  const ms = matchIdx >= 0 ? [s.matches[matchIdx]] : s.matches;
  const out = [];
  for (const m of ms) {
    for (const e of m.events) {
      const key = e.kind === "elim" || e.kind === "death" || e.kind === "bookmark" || e.kind === "assist";
      if (!key) continue;
      const it = { type: "mine", ...e, match: m };
      if (!solid(it)) continue;
      out.push(it);
    }
    for (const k of m.kills || []) {
      if (k.team_wipe || k.duplicate) continue;
      // Your own kills/deaths are already listed as your events (taking a
      // teammate down is no elimination, so it isn't). Revives come from here:
      // under You the ones you gave and got.
      const mateDown = k.killer_team === "blue" && k.victim_team === "blue" && k.killer === playerName(m) && !k.self_kill;
      if (k.player_involved && !k.revive && !mateDown) continue;
      const show = k.team_involved && (filter === "team" || (k.revive && reviveSide(k, m) !== "mate"));
      if (!show) continue;
      out.push({ type: "kill", t_ms: k.t_ms, k, match: m });
    }
    // Vaults and cashouts: under You only what you did yourself.
    for (const o of m.objectives || []) {
      if ((filter === "team" || o.who === "you")) out.push({ type: "cash", t_ms: o.t_ms, o, match: m });
    }
    for (const le of m.lobby?.events || []) {
      // Who joined or left only when ticked in the feed's menu.
      const show = filter === "team" && (le.kind === "wipe" || legendOn("joins"));
      if (!show) continue;
      out.push({ type: "lobby", t_ms: le.t_ms, le, match: m });
    }
  }
  return out.sort((a, b) => a.t_ms - b.t_ms);
}

// The numbers of a game still being read aren't known yet.
const stillRead = (view) => (v) => (view.reading ? "…" : view.shown?.unread ? "–" : v);
function rangeStats() {
  const { view, matchIdx } = state.report; const s = view.session;
  return matchIdx >= 0 ? s.matches[matchIdx].stats : s.totals;
}

// The per-game check on the report: where the TAB board and the reads
// disagree (only a note: the totals are what was found), deaths only the
// death banner showed, and what the board filled in.
const STAT_WORDS = { elims: ["elim", "elims"], deaths: ["death", "deaths"], assists: ["assist", "assists"], revives: ["revive", "revives"] };
function boardCheckHtml(s) {
  const out = [];
  for (const m of s.matches) {
    const at = (t) => clock(t - m.started_ms);
    const lines = [];
    for (const g of m.stats?.board_check || []) {
      const n = Math.abs(g.diff), w = STAT_WORDS[g.stat] || [g.stat, g.stat];
      const span = g.before_recording ? `before the recording started (up to ${at(g.to_ms)})` : `between ${at(g.from_ms)} and ${at(g.to_ms)}`;
      lines.push([g.to_ms, `the board shows ${n} ${n === 1 ? w[0] : w[1]} ${g.diff > 0 ? "more" : "fewer"} than the app saw, ${span}`]);
    }
    for (const e of m.events) {
      if (gone(e)) continue;
      if (e.kind === "death" && e.source === "death_banner") lines.push([e.t_ms, `death at ${at(e.t_ms)} from the death banner only`]);
      else if (e.source === "scoreboard" && e.status !== "inferred") {
        if (e.kind === "death") lines.push([e.t_ms, `death at ${at(e.t_ms)} (knockout ending) from the board`]);
        else if (e.kind === "assist") lines.push([e.t_ms, `assist while you were down, ${e.range_start_ms != null ? at(e.range_start_ms) + "–" : ""}${at(e.t_ms)}, from the board`]);
      }
    }
    const round = s.matches.length > 1 ? `${esc(BestMoments.round(m.label))}: ` : "";
    for (const [, text] of lines.sort((a, b) => a[0] - b[0])) out.push(round + text);
  }
  if (!out.length) return s.matches.some((m) => m.stats?.calibrated) ? `<div class="read-check ok">Matches the TAB board.</div>` : "";
  return `<div class="read-check"><b>Where the TAB board says something else</b><ul>${out.map((x) => `<li>${x[0].toUpperCase() + x.slice(1)}</li>`).join("")}</ul></div>`;
}

// Where a number is off: between two looks at the TAB board, the app found more
// or fewer than it says. Short for the feed, whole when pointed at.
function gapWords(g, origin) {
  if (!g.stat) return { short: `No picture until ${clock(g.to_ms - origin)}`, long: "The recording has a hole here, so this round's counts may be off." };
  const n = Math.abs(g.diff), w = STAT_WORDS[g.stat]?.[n === 1 ? 0 : 1] || g.stat, till = clock(g.to_ms - origin);
  if (g.before_recording) return { short: `${n} ${w} from before the recording`, long: `The TAB board already had ${n} ${w} when the recording started.` };
  const fix = g.diff < 0 ? "Take the wrong one off with ✕ if you find it." : ["elims", "deaths"].includes(g.stat) ? `If you spot ${n === 1 ? "it" : "them"}, add ${n === 1 ? "it" : "them"} with the + button.` : "";
  return { short: `${n} ${w} ${g.diff > 0 ? "missed" : "too many"} before ${till}`, long: `Between ${clock(g.from_ms - origin)} and ${till} the TAB board counts ${n} ${w} ${g.diff > 0 ? "more" : "fewer"} than the app. ${fix}`.trim() };
}
// A click on a number with a "?" goes to where it's off, also from another page.
document.addEventListener("click", (e) => { if (!e.target.closest?.(".unsure")) return; state.toGap = Date.now(); state.report?.toGap?.(); }, true);
// Also a stretch of a round the recording has no picture of.
const gapsOf = ({ session: s, live, reading, shown }, i = -1) => (live || reading || shown?.unread ? [] : i >= 0 ? [s.matches[i]] : s.matches).flatMap((m) => [...(m.stats?.board_check || []),
  ...(s.unread || []).filter(([a, b]) => b > m.started_ms && a < (m.ended_ms ?? b)).map(([a, b]) => ({ from_ms: Math.max(a, m.started_ms), to_ms: Math.min(b, m.ended_ms ?? b) }))].map((g) => ({ type: "gap", t_ms: g.from_ms, g: { ...g, to_ms: Math.min(g.to_ms, m.ended_ms ?? g.to_ms) }, match: m })));

// What an elim or death was made with, where the reader is sure of it.
const madeHtml = (name) => (name ? ` <small>${esc(name)}</small>` : "");
function evLabel(e, origin) {
  const who = e.detail && !/^(Missed|Added|Manual)/.test(e.detail) ? e.detail : "";
  const range = e.range_start_ms != null ? `${clock(e.range_start_ms - origin)}–${clock(e.t_ms - origin)}` : "";
  // The two gaps the TAB board may fill: no read showed them.
  if (e.source === "scoreboard" && e.status !== "inferred") {
    if (e.kind === "death") return `Eliminated in the knockout ending <small>from the board</small>`;
    if (e.kind === "assist") return `Assist while you were down <small>from the board${range ? `, ${range}` : ""}</small>`;
  }
  const banner = e.source === "death_banner" ? ` <small>from the death banner</small>` : "";
  const made = madeHtml(state.report?.view?.made?.[e.id]);
  switch (e.kind) {
    case "elim": return e.status === "inferred" ? `Missed elim <small>Scoreboard shows one between ${range}</small>` : `You eliminated ${who ? nameHtml(who, e.team) : "someone"}${made}${state.report?.view?.stops?.includes(e.id) ? ' <span class="late">stopped a steal</span>' : ""}`;
    case "death":
      if (e.status === "inferred") return `Missed death <small>Scoreboard shows one between ${range}</small>`;
      if (banner) return `${who ? nameHtml(who, e.team) : "Someone"} eliminated you${banner}`;
      if (e.team === "blue" && who && who === playerName(e.match || state.report?.view?.session?.matches?.[0] || {})) return `You eliminated yourself`;
      return `${who ? nameHtml(who, e.team) : "Someone"} eliminated you${made}`;
    case "assist": { const k = assistKill(e, e.match); return k ? `Assist <span class="arrow">·</span> ${nameHtml(k.killer, k.killer_team)} <span class="arrow">›</span> ${nameHtml(k.victim, k.victim_team)}` : "Assist"; }
    case "revive": return who ? `You revived ${nameHtml(who, e.team)}` : "Revive";
    case "bookmark": return esc(e.detail && e.detail !== "Added manually" ? e.detail : "Bookmark");
    default: return esc(e.kind);
  }
}
// A vault or cashout in words.
const OBJ_DID = { vault_opened: "opened a vault", cashout_started: "started a cashout", cashout_stolen: "stole a cashout", cashout_complete: "cashed out", cashout_defended: "held off a steal" };
function cashLabel(it) {
  const o = it.o;
  const who = o.who === "you" ? "You" : o.who === "teammate" ? "A teammate" : o.who === "team" ? "Your team"
    : o.team ? `<b class="tn" style="color:${teamText(o.team)}">${esc(teamLabel(it.match, o.team))}</b>` : o.who === "enemy" ? "Another team" : "A team";
  // How late it was, and what the money changed: only where it counts.
  const more = [];
  if (o.team === "blue" && o.left_ms != null && o.left_ms < 30000) more.push(clock(o.left_ms) + (o.overtime ? " of overtime left" : " left"));
  if (o.kind === "cashout_complete" && o.decided === "through") more.push("put your team through");
  if (o.kind === "cashout_complete" && o.decided === "won") more.push("won it");
  const late = more.length ? ` <span class="late">${more.join(", ")}</span>` : "";
  return `${who} ${OBJ_DID[o.kind]}${o.cash ? ` <b class="tn">$${o.cash.toLocaleString("en-US")}</b>` : ""}${late}`;
}
function itemIcon(it) {
  if (it.type === "mine" && it.status === "inferred") return `<span class="ico inferred"></span>`;
  if (it.type === "lobby" && it.le.kind !== "wipe") return `<span class="lv">${it.le.kind === "left" ? "⇠" : "⇢"}</span>`;
  return Marks.icon(it);
}
function itemLabel(it, origin) {
  if (it.type === "mine") return evLabel(it, origin);
  if (it.type === "kill") {
    const k = it.k;
    if (k.revive) {
      const side = reviveSide(k, it.match);
      const nc = "";
      if (side === "me") return `${nameHtml(k.killer, k.killer_team)} revived you${nc}`;
      if (side === "you") return `You revived ${nameHtml(k.victim, k.victim_team)}${nc}`;
      return `${nameHtml(k.killer, k.killer_team)} revived ${nameHtml(k.victim, k.victim_team)}${nc}`;
    }
    if (k.self_kill) return `${nameHtml(k.victim, k.victim_team)} eliminated themselves`;
    return `${nameHtml(k.killer, k.killer_team)} <span class="arrow">›</span> ${nameHtml(k.victim, k.victim_team)}`;
  }
  if (it.type === "cash") return cashLabel(it);
  const le = it.le;
  if (le.kind === "wipe") {
    const wiped = `<b class="tn" style="color:${teamText(le.team)}">${esc(teamLabel(it.match, le.team))}</b>`;
    const by = le.by_team ? ` by <b class="tn" style="color:${teamText(le.by_team)}">${esc(teamLabel(it.match, le.by_team))}</b>` : "";
    return `${le.team === "blue" ? "Your team" : wiped} ${le.team === "blue" ? "was" : "was"} wiped${by}`;
  }
  return `${nameHtml(le.player, le.team)} ${le.kind === "left" ? "left the match" : "joined the match"} <small>from ${esc(le.source)}</small>`;
}
// A feed row's identity across redraws (for its motion).
function evKey(it) {
  if (it.type === "mine") return "m" + it.id;
  if (it.type === "kill") return `k${it.k.t_ms}${it.k.killer || ""}>${it.k.victim || ""}`;
  if (it.type === "cash") return `o${it.t_ms}${it.o.kind}${it.o.team || ""}`;
  return `l${it.le.t_ms}${it.le.kind}${it.le.player || it.le.team || ""}`;
}
// Player names an item involves (for hover highlighting).
function itemPlayers(it) {
  if (it.type === "mine") return it.detail && !/^(Missed|Added|Manual)/.test(it.detail) ? [it.detail] : [];
  if (it.type === "kill") return [it.k.killer, it.k.victim].filter(Boolean);
  return it.le?.player ? [it.le.player] : [];
}
const srcLabel = { popup: "the pop-up", killfeed: "the kill feed", death_screen: "the death screen", merged: "more than one place", scoreboard: "the TAB board", manual: "you", death_banner: "the bar when you died" };

// Redraws the report. Within the same game on the Replay tab, the <video>
// and its Footage carry over untouched (no black frame, no lost position):
// only what changed is redrawn, and it moves or crossfades into place.
// hint: "round" (round chips), "tab", "edit" (a change to the data), or none.
// Returns true when the player carried over.
function drawReport(hint) {
  const r = state.report; const { view, tab } = r; const s = view.session;
  if (!s.matches[r.matchIdx]) r.matchIdx = -1; // the reading can take a round out
  const same = r._drawnId === s.id && $("#app .report-head");
  // Replay to Stats: the player is set aside (paused) and comes back as it
  // was, frame and all, on the way back.
  if (same && tab !== "replay" && r._drawnTab === "replay" && footage && $("#player")) {
    footage.v.pause(); r._stash = { player: $("#player"), footage }; footage = null;
  }
  const back = same && tab === "replay" && r._drawnTab !== "replay" && r._stash ? r._stash : null;
  if (back) r._stash = null;
  const keep = back || (same && tab === "replay" && r._drawnTab === "replay" && footage && $("#player") ? { player: $("#player"), footage, chips: hint === "round" ? $("#gm-rounds .chips") : null } : null);
  // Before: what's on screen, for the motion afterwards.
  const main = document.querySelector("main"), scroll = main.scrollTop;
  const evScroll = $("#events")?.scrollTop ?? 0;
  const ticks = same ? Motion.readTicks() : null;
  // The RS box stays open, with what's typed in it so far.
  const rsBox = same && $("#rs-pop")?.hidden === false ? ["rs-b", "rs-a"].map((id) => [id, $("#" + id).value, document.activeElement?.id === id]) : null;
  const caps = {};
  if (keep && !back && hint === "round") { for (const k of ["#events", "#side-stats"]) caps[k] = Motion.capture(k); caps.board = Motion.capture("#board"); }
  else if (keep && !back) { caps.events = Motion.capture("#events"); caps.board = Motion.capture("#board"); }
  else if (same && hint === "tab") caps.body = Motion.capture("#tab-body");
  const ind = $(".tabs .tab-ind")?.style.transform;
  if (keep) { closeWhoPop(); document.onkeydown = null; }
  else if (same && r._stash) { const st = r._stash; r._stash = null; teardownReport(); r._stash = st; } // the set-aside player stays
  else teardownReport();
  $("#app").innerHTML = `<div class="page game-page">${Game.head(view, tab)}<div id="tab-body"></div></div>`;
  Game.fit($(".gm-top"));
  $$(".tab").forEach((b) => (b.onclick = () => { if (state.report.tab === b.dataset.tab) return; state.report.tab = b.dataset.tab; drawReport("tab"); }));
  const kb = $("#keep-btn");
  if (kb) kb.onclick = async () => {
    const keep = !s.kept, put = (on) => {
      s.kept = on;
      kb.classList.toggle("on", on); kb.setAttribute("aria-pressed", String(on));
      kb.textContent = on ? "Kept" : "Keep game"; kb.title = on ? KEPT_TIP : KEEP_TIP;
    };
    put(keep); // at once: a second click is the other choice
    if (!(await keepGame(s.id, keep))) put(!keep);
  };
  const exp = $("#export-btn");
  if (exp) exp.onclick = async () => {
    if (state.exporting) { if (state.exporting.id !== s.id) toast("Another video is still being saved."); return; }
    const levels = Sound.levels(); // as the choice under the replay says
    exp.disabled = true; let pick = null;
    try { pick = await ask(exportHtml(await invoke("export_info", { id: s.id }))); } catch (e) { toast(esc(e)); }
    if (!pick || state.exporting) return exportBtns(s.id);
    state.exporting = { id: s.id, p: 0 }; exportBtns(s.id);
    try { await invoke("export_game", { id: s.id, levels }); }
    catch (e) { state.exporting = null; exportBtns(s.id); toast(esc(e)); }
  };
  const halt = $("#export-stop");
  if (halt) halt.onclick = () => { if (!state.exporting) return; state.exporting.stopping = true; exportBtns(s.id); invoke("cancel_clip").catch(() => {}); };
  const spot = state.openMoment?.game === s.id ? state.openMoment : null; state.openMoment = null;
  Sound.even(view.gains); evenVoices(view);
  if (tab === "replay") drawReplay(keep, hint, spot); else { Sound.as(null); Rounds.draw(view); }
  if (s.ranked && !view.live) wireRsEditor(s);
  if (rsBox && $("#rs-pop")) { $("#rs-pop").hidden = false; for (const [id, v, on] of rsBox) { $("#" + id).value = v; if (on) $("#" + id).focus(); } }
  // After: put things back where they were and move them on.
  main.scrollTop = scroll;
  placeTabInd(same ? ind : null);
  if (keep && !back) {
    const ev = $("#events"); if (ev && hint !== "round") ev.scrollTop = evScroll;
    if (hint === "round") { for (const k of ["#events", "#side-stats"]) Motion.crossfade(caps[k]); Motion.flip(caps.board, { enter: "side", exit: "side" }); }
    else { Motion.flip(caps.events); Motion.flip(caps.board, { enter: "side", exit: "side" }); }
  } else if (caps.body) Motion.crossfade(caps.body, { opaque: true });
  else if (!same) main.scrollTop = 0;
  Motion.tick(ticks);
  r._drawnId = s.id; r._drawnTab = tab;
  return !!keep;
}
// The bar under the active tab slides between tabs.
function placeTabInd(from) {
  const bar = $(".tabs"), ind = $(".tabs .tab-ind"), act = $(".tabs .tab.active");
  if (!bar || !ind || !act) return;
  const to = `translateX(${act.offsetLeft}px) scaleX(${act.offsetWidth / 100})`;
  if (from && from !== to && !Motion.off()) {
    ind.style.transition = "none"; ind.style.transform = from;
    void ind.offsetWidth;
    ind.style.transition = "";
  }
  ind.style.transform = to;
}

// A click anywhere else closes the replay's menus.
const MENUS = ["#view-menu", "#speed-menu", "#add-menu", "#show-menu", "#cl-pop", "#snd-pop"];
document.addEventListener("click", () => { for (const id of MENUS) { const m = $(id); if (m) m.hidden = true; } });
// Opening one closes the others, also where the click never gets to the page.
document.addEventListener("click", (e) => {
  for (const id of MENUS) { const m = $(id); if (m && !m.parentElement.contains(e.target)) m.hidden = true; }
  if (!e.target.closest?.("#who-pop")) closeWhoPop();
}, true);

function drawReplay(keep = null, hint = null, spot = null) {
  closeWhoPop();
  const r = state.report; const { view } = r; const s = view.session;
  const body = $("#tab-body"), film = view.chunks.some((c) => c.exists);
  const roundChips = s.matches.length > 1 ? [`<button class="chip ${r.matchIdx === -1 ? "active" : ""}" data-m="-1">Whole game</button>`, ...s.matches.map((m, i) => `<button class="chip ${r.matchIdx === i ? "active" : ""}" data-m="${i}">${esc(BestMoments.round(m.label))}</button>`)].join("") : "";
  $("#gm-rounds").innerHTML = roundChips ? `<div class="chips">${roundChips}</div>` : "";
  body.innerHTML = `<div class="replay ${Clipper.strip() ? "stripped" : ""} ${film ? "" : "no-film"}">
    <div class="stage">
      <div class="pwrap"><div class="player" id="player"><video id="vid" preload="metadata"></video><div class="overlay" id="gap" hidden></div><div class="flash" id="flash" hidden></div></div>
      </div>
      <div class="hud" id="hud">
      <div class="controls">
        <button class="pc-btn ev-step" id="b-prev" title="Previous event (P)">${ICON.prev}</button>
        <button class="pc-play" id="b-play" title="Play/pause (Space)">${ICON.play}</button>
        <button class="pc-btn ev-step" id="b-next" title="Next event (N)">${ICON.next}</button>
        <span class="pc-time" id="time"><b>--:--</b></span>
        <div class="filters" id="filters" hidden></div>
        <span class="spacer"></span>
        <button class="btn small rl-all" hidden title="Back to the whole timeline (0)">Show it all</button>
        <span class="menu-wrap"><button class="pc-btn pc-show" id="b-show" title="What the timeline shows" aria-expanded="false">${ICON.sliders}Show on timeline</button>
          <div class="pc-menu show-menu" id="show-menu" hidden>${showMenu()}</div></span>
        <button class="pc-btn pc-clip" id="b-clip" title="Make a clip (C)" hidden>${ICON.clip}Clip</button>
        <span class="menu-wrap"><button class="pc-btn" id="b-add" title="Add a bookmark, or something the app missed" ${view.live ? "disabled" : ""}>${ICON.plus}</button>
          <div class="pc-menu pc-adds" id="add-menu" hidden>
            <button id="a-elim"><span class="ti elim" style="color:var(--elim)"></span>Add elim</button>
            <button id="a-death"><span class="ti death" style="color:var(--death)"></span>Add death</button>
            <button id="a-mark">${ICON.mark}Bookmark</button>
          </div></span>
        <span class="vol"><button class="pc-btn" id="b-mute" title="Mute (M)"></button><input type="range" id="vol" min="0" max="1" step="0.05" title="Volume"></span>
        <span class="menu-wrap snd-box" id="snd-box" hidden><button class="pc-btn pc-snd" id="b-snd" title="What you hear: the game, comms and your mic" aria-expanded="false"></button><div class="cl-pop" id="snd-pop" hidden><div class="snd" id="snd"></div></div></span>
        <span class="menu-wrap"><button class="pc-btn pc-speed" id="speed" title="Playback speed ([ and ])">1x</button>
          <div class="pc-menu" id="speed-menu" hidden>${[2, 1.5, 1, 0.5].map((x) => `<button data-v="${x}">${x}x</button>`).join("")}</div></span>
        <button class="pc-btn" id="b-fs" title="Fullscreen (F, or double-click the video)">${ICON.fs}</button>
      </div>
      ${Reel.html()}
      <section class="clipper" id="clipper" aria-label="Your clip" hidden></section>
      </div>
      <section id="recap"></section>
      <div id="board" hidden></div>
    </div>
    <div class="side panel feedbox">
      <div class="row fb-head"><div class="fb-tabs" role="tablist">${[["feed", "Feed"], ["picks", `${Picks.best(view.moments) ? Picks.STAR : ""}Highlights`]].map(([k, l]) => `<button role="tab" data-side="${k}">${l}</button>`).join("")}</div>
        <span class="chips viewbar">${["key:You", "team:Team"].map((x) => { const [k, l] = x.split(":"); return `<button class="chip ${r.filter === k ? "active" : ""}" data-f="${k}">${l}</button>`; }).join("")}</span>
        <span class="spacer"></span>
        <span class="menu-wrap"><button class="icon-btn" id="view-menu-btn" title="More options">⋯</button>
          <div class="menu" id="view-menu" hidden>
            <label><input type="checkbox" id="pref-showall" ${viewPrefs.get("showAll") ? "checked" : ""}> Show doubtful and removed readings</label>
            <label title="Pick a clip's start and end there instead of on the timeline"><input type="checkbox" id="pref-strip" ${Clipper.strip() ? "checked" : ""}> Clip on its own strip below</label>
            <label title="In the feed, under Team"><input type="checkbox" id="pref-joins" ${legendOn("joins") ? "checked" : ""}> Show who joined and left</label>
            <div class="menu-more" id="again-box" hidden><button class="btn small ghost" id="read-again">Read again</button>
              <div class="note">Goes through this game's video once more, for better numbers if the app was updated since. Usually takes a minute or two. Your own changes stay.</div></div>
          </div></span>
      </div>
      <div class="side-stats" id="side-stats"></div>
      <div class="events" id="events"></div>
      <div class="picks" id="picks"></div>
    </div>
  </div>`;

  // The same <video> goes back in, in the same task, so it never pauses or blanks.
  if (keep) $("#player").replaceWith(keep.player);
  if (keep?.chips && $("#gm-rounds .chips")) {
    $("#gm-rounds .chips").replaceWith(keep.chips);
    void keep.chips.offsetWidth; // its current look first, so the change animates
    $$(".chip[data-m]", keep.chips).forEach((c) => c.classList.toggle("active", Number(c.dataset.m) === r.matchIdx));
  }
  const [a, b, origin] = reportRange();
  const video = $("#vid"); const gap = $("#gap");
  video._off?.(); // listeners from the last draw
  // Volume and mute, remembered between games.
  // The main volume covers everything; the separate tracks' own levels are
  // behind the button beside it (see `Sound`).
  {
    Sound.muted = !!viewPrefs.get("muted");
    const apply = () => { if (footage && footage.v === video) footage.applySound(); else { video.volume = Sound.vol; video.muted = Sound.muted; } };
    const icon = () => {
      const m = Sound.muted || Sound.vol === 0;
      $("#b-mute").innerHTML = ICON.vol(m ? 0 : Sound.vol < 0.5 ? 1 : 2);
      const v = Sound.muted ? 0 : Sound.vol;
      $("#vol").value = v; $("#vol").style.setProperty("--v", v * 100 + "%");
    };
    $("#b-mute").onclick = () => { Sound.muted = !Sound.muted; if (!Sound.muted && Sound.vol === 0) Sound.vol = 0.5; viewPrefs.set("muted", Sound.muted); Sound.save(); apply(); icon(); };
    $("#vol").oninput = (e) => { Sound.vol = Number(e.target.value); Sound.muted = Sound.vol === 0; viewPrefs.set("muted", Sound.muted); Sound.save(); apply(); icon(); };
    apply(); icon();
  }
  for (const ev of ["wheel", "pointerdown", "touchstart"]) $("#events").addEventListener(ev, () => ($("#events")._touched = Date.now()), { passive: true });
  const items = () => rangeItems();
  // What the timeline shows has its own switches, whatever the feed shows.
  const onLine = () => rangeItems("team");
  // Filters pick what Prev/Next step through: an event that matches any of
  // them. The feed shows only matches; the timeline dims the rest.
  // Two kinds: the feed's stat buttons (Elims, Deaths...) and picks from the
  // scoreboard (a team, a player, your elims on / deaths to a player).
  // Clicking adds to the same kind and replaces the other kind; right-click
  // keeps only that one.
  r.filters ||= [];
  const match1 = (f, it) =>
    f.type === "stat" ? itemStats(it).includes(f.val)
    : f.type === "player" ? itemPlayers(it).includes(f.val)
    : f.type === "team" ? itemPlayers(it).some((p) => f.members.includes(p))
      || (it.type === "cash" && it.match === s.matches[f.mi] && it.o.team === f.slot)
      || (it.type === "lobby" && it.le.kind === "wipe" && it.match === s.matches[f.mi] && (it.le.team === f.slot || it.le.by_team === f.slot))
    : it.type === "mine" && it.kind === f.kind && it.detail === f.val && it.status !== "inferred";
  // No filter: everything in the current view (You or Team) passes.
  const passes = (it) => !r.filters.length || r.filters.some((f) => match1(f, it));
  const feedItems = () => items().filter(passes);
  const sameFilter = (x, y) => x.type === y.type && x.val === y.val && x.kind === y.kind;
  const tier = (x) => (x.type === "stat" ? "stat" : "who");
  const whoOf = (x) => (x.type === "team" ? x.members : [x.val]);
  // A pick that covers the same player as another replaces it (a player's
  // row vs their elim count, a team vs one of its players). Your elims on and
  // deaths to the same player sit side by side.
  const overlaps = (x, f) => tier(x) === "who" && tier(f) === "who"
    && !(x.type === "vs" && f.type === "vs")
    && whoOf(x).some((p) => whoOf(f).includes(p));
  function toggleFilter(f) {
    const had = r.filters.some((x) => sameFilter(x, f));
    if (had) r.filters = r.filters.filter((x) => !sameFilter(x, f));
    else r.filters = [...r.filters.filter((x) => tier(x) === tier(f) && !overlaps(x, f)), f];
    refilter();
  }
  function soloFilter(f) {
    const only = r.filters.length === 1 && sameFilter(r.filters[0], f);
    r.filters = only ? [] : [f];
    refilter();
  }
  const filterOn = (f) => r.filters.some((x) => sameFilter(x, f));
  function refilter() {
    markPinned(); drawFilters();
    const cap = Motion.capture("#events");
    drawEvents(); drawTimeline(); applyFocus(); restoreSpot();
    Motion.flip(cap);
    $("#events").scrollTop = 0;
    drawBoard();
  }
  const STAT_NAME = { elim: "Elims", death: "Deaths", assist: "Assists", revive: "Revives" };
  function filterLabel(f) {
    if (f.type === "stat") return STAT_NAME[f.val] || f.val;
    if (f.type === "player") return esc(f.val);
    if (f.type === "team") return `Team ${esc(f.val)}`;
    return `${f.kind === "elim" ? "Your elims on" : "Deaths to"} ${esc(f.val)}`;
  }
  function drawFilters() {
    const el = $("#filters"); if (!el) return;
    if (!r.filters.length) { el.hidden = true; el.innerHTML = ""; $("#b-prev").title = "Previous event (P)"; $("#b-next").title = "Next event (N)"; return; }
    el.hidden = false;
    el.innerHTML = `<span class="fl-lab">Prev / Next through</span>${r.filters.map((f, i) => `<button class="fchip" data-i="${i}" title="Click to remove. Right-click to keep only this one">${filterLabel(f)}<span>✕</span></button>`).join("")}<button class="fclear" title="Back to stepping through everything shown">Clear</button>`;
    $$(".fchip", el).forEach((b) => {
      b.onclick = () => { r.filters.splice(Number(b.dataset.i), 1); refilter(); };
      b.oncontextmenu = (ev) => { ev.preventDefault(); soloFilter(r.filters[Number(b.dataset.i)]); };
    });
    $(".fclear", el).onclick = () => { r.filters = []; refilter(); };
    $("#b-prev").title = "Previous filtered event (P)"; $("#b-next").title = "Next filtered event (N)";
  }
  let nowAbs = keep ? keep.footage.abs() : null;
  const onTime = (abs) => { nowAbs = abs; updatePlayhead(abs); if (abs != null && footage && Picks.at(r, abs, footage.v.seeking || footage.pending != null)) footage.v.pause(); };
  const onGap = (msg) => { gap.hidden = !msg; gap.textContent = msg || ""; };
  if (keep) { footage = keep.footage; footage.onTime = onTime; footage.onGap = onGap; footage.setChunks(view.chunks); }
  else footage = new Footage(video, view.chunks, onTime, onGap);
  // The sound choice, for the tracks of the footage at the playhead (old
  // recordings have none, and it says so).
  footage.range = [a, b]; footage.home = origin - 5000; footage.onStop = Clipper.over;
  const heard = (have) => { const none = footage.cur < 0 || !have.length; $("#snd-box").hidden = none; if (none) { $("#snd-pop").hidden = true; return; } Sound.show($("#snd"), have, Sound.missing(footage.chunks), false, Sound.comms(footage.chunks)); $("#b-snd").innerHTML = `${ICON.heard}<span>${Sound.label(Sound.words(have))}</span>`; };
  footage.onTracks = heard;
  $("#b-snd").onclick = (ev) => { ev.stopPropagation(); const p = $("#snd-pop"), open = p.hidden; document.body.click(); p.hidden = !open; $("#b-snd").setAttribute("aria-expanded", open); };
  $("#snd-pop").onclick = (ev) => ev.stopPropagation();
  Sound.onChange = () => { footage?.applySound(); Clipper.heard(); }; Sound.onHand = (yes) => Picks.byHand(state.report, yes); Picks.hear(r);
  footage.applySound();
  const playIcon = () => { for (const b of $$("#b-play, #cl-play")) b.innerHTML = video.paused ? ICON.play : ICON.pause; };
  video.onplay = playIcon; video.onpause = playIcon; playIcon();
  // Played for a while: somebody looked at this one (for the feedback file).
  if (!s.watched && !view.live) video.ontimeupdate = () => { if ((r.played = (r.played || 0) + 1) < 40 || s.watched) return; s.watched = true; video.ontimeupdate = null; invoke("replay_watched", { id: s.id }).catch(() => {}); };

  // side stats
  const st = rangeStats(), num = stillRead(view);
  $("#side-stats").innerHTML = [["elim", "Elims", st.elims, "s-e"], ["death", "Deaths", st.deaths, "s-d"], ["assist", "Assists", st.assists, "s-a"], ["revive", "Revives", st.revives, "s-r"]].map(([k, l, n, t]) => `<div data-s="${k}"><b data-tick="${t}">${num(n)}</b><small>${Marks.mark(k)}${l}</small></div>`).join("");
  // With a filter on, or a player pointed at, the timeline dims the rest.
  const sift = (f = null) => Reel.sift(f || (r.filters.length ? passes : null));
  function restoreSpot() { sift(); $("#events").classList.remove("spot"); for (const el of $$("#events .ev")) el.classList.remove("lit"); }
  const markPinned = () => $$("#side-stats [data-s]").forEach((cell) => cell.classList.toggle("pinned", filterOn({ type: "stat", val: cell.dataset.s })));
  $$("#side-stats [data-s]").forEach((el) => {
    el.title = "Click to step through these. Right-click to step through only these";
    el.onmouseenter = () => spotlight("s", el.dataset.s, !r.filters.length);
    el.onmouseleave = restoreSpot;
    el.onclick = () => toggleFilter({ type: "stat", val: el.dataset.s });
    el.oncontextmenu = (ev) => { ev.preventDefault(); soloFilter({ type: "stat", val: el.dataset.s }); };
  });
  const drawTimeline = () => Reel.build(view);
  const hideRow = (kinds) => { for (const k of kinds) { setLegendOn(k, false); $(`#show-menu [data-k="${k}"]`).checked = false; } redraw(); };

  // The feed's rows with their times, found again when the feed is redrawn.
  let evRows = null;
  // Your numbers up to where the video is, from its first second on: before
  // that, and without a video, all of them. The full ones are in the recap.
  const mine = (r.matchIdx >= 0 ? [s.matches[r.matchIdx]] : s.matches).flatMap((m) => m.events).filter((e) => !gone(e));
  const count = (upto) => { if (view.live || view.reading || view.shown?.unread || !film || (!r.begun && video.paused && upto < origin)) return; r.begun = true; for (const c of $$("#side-stats [data-s]")) { const n = String(mine.filter((e) => e.kind === c.dataset.s && e.t_ms <= upto).length), b = $("b", c); if (b.textContent !== n) b.textContent = n; } };
  function updatePlayhead(abs) {
    if (abs == null || !$("#time")) return; // another tab was opened while the video was on its way
    abs = Reel.at(abs);
    Recap.at(abs, boardRound(abs));
    if (boardRound(abs) !== boardShown) { const cap = Motion.capture("#board"); drawBoard(abs); Motion.flip(cap, { enter: "side", exit: "side" }); }
    // This runs on every frame of a playing video: what is on screen is read
    // before anything is changed, and only what differs is changed.
    // The latest event at/just before the playhead is highlighted.
    const feed = $("#events");
    if (evRows?.feed !== feed.firstChild) evRows = { feed: feed.firstChild, now: null, rows: $$(".ev", feed).map((row) => [Number(row.dataset.t), row]) };
    const upto = Reel.upto(abs); count(upto);
    const best = evRows.rows.findLast(([t]) => t <= upto)?.[1] ?? null;
    const at = best && [best.offsetHeight, best.offsetTop];
    Clipper.playhead(abs);
    const time = `<b>${clock(Math.max(0, Math.min(abs, b) - origin))}</b> / ${clock(b - origin)}`, timeEl = $("#time");
    if (timeEl._html !== time) { timeEl._html = time; timeEl.innerHTML = time; }
    // Follow playback in the feed, but leave it alone while the mouse is on it
    // or it was just scrolled by hand.
    if (best && best !== updatePlayhead._last && !footage.v.paused && !document.getElementById("who-pop") && !feed.matches(":hover") && Date.now() - (feed._touched || 0) > 8000) revealIn(feed, best);
    updatePlayhead._last = best;
    if (evRows.now !== best) { evRows.now?.classList.remove("now"); best?.classList.add("now"); evRows.now = best; }
    // The highlight glides to the current row.
    const ind = $("#events .now-ind");
    if (ind) {
      ind.hidden = !best;
      if (best) { ind.style.height = at[0] + "px"; ind.style.transform = `translateY(${at[1]}px)`; }
    }
  }

  // events list
  const gapStat = { elims: "elim", deaths: "death", assists: "assist", revives: "revive" };
  function drawEvents() {
    const off = gapsOf(view, r.matchIdx).filter((x) => !r.filters.length || r.filters.some((f) => f.type === "stat" && f.val === gapStat[x.g.stat]));
    const list = off.length ? [...feedItems(), ...off].sort((x, y) => s.matches.indexOf(x.match) - s.matches.indexOf(y.match) || x.t_ms - y.t_ms) : feedItems(); const el = $("#events");
    if (!list.length) { el.innerHTML = `<div class="empty" style="border:0">${r.filters.length ? "Nothing matches these filters." : "Nothing here for this view."}</div>`; return; }
    let html = ""; let lastMatch = null;
    list.forEach((it, idx) => {
      if (r.matchIdx === -1 && it.match !== lastMatch) { html += `<div class="ev-round">${esc(BestMoments.round(it.match.label))}</div>`; lastMatch = it.match; }
      let stTag = "", acts = "", cls = it.type, title = "", whoBtn = "";
      if (it.type === "gap") { const w = gapWords(it.g, origin); html += `<div class="ev gap" data-fk="g${it.match.index}${it.g.stat}${it.t_ms}" data-t="${it.t_ms}" data-i="${idx}" data-p="" data-s="${gapStat[it.g.stat] || ""}" title="${esc(w.long)}"><span class="t">${clock(it.t_ms - origin)}</span><span class="icw"><i>?</i></span><span class="what">${esc(w.short)}</span><span class="acts"></span></div>`; return; }
      if (it.type === "mine") {
        const e = it;
        stTag = e.status === "confirmed" ? "" : e.status === "inferred" ? `<span class="st inferred">scoreboard</span>` : e.status === "disputed" ? `<span class="st disputed" title="The scoreboard shows fewer than detected; this one probably isn't real">doubtful</span>` : gone(e) ? (e.status === "duplicate" ? `<span class="st removed" title="The same one read twice">duplicate</span>` : e.status === "misread" ? `<span class="st removed" title="Not yours: a teammate's revive or kill read as yours">misread</span>` : `<span class="st removed">removed</span>`) : "";
        acts = e.status === "inferred" ? "" : gone(e) ? `<button class="icon-btn" data-act="restore" title="Restore">↺</button>` : `<button class="icon-btn" data-act="remove" title="${e.kind === "bookmark" ? "Remove this bookmark" : "Not real: remove"}">✕</button>`;
        // Elims and deaths: name the other player by hand. Always shown when
        // nobody is named; on hover otherwise (to correct a name).
        if ((e.kind === "elim" || e.kind === "death") && e.status !== "inferred" && !gone(e) && !view.live) {
          if (!e.team) whoBtn = `<button class="who-btn" data-who="1" title="Who was it?">${ICON.pencil}</button>`;
          else acts = `<button class="icon-btn pen" data-who="1" title="Change who it was">${ICON.pencil}</button>` + acts;
        }
        cls += " " + e.status;
        title = e.source === "manual" ? "Added by you" : `Seen in ${srcLabel[e.source] || e.source}`;
      }
      if (it.type === "cash" && !it.o.sure) stTag = `<span class="st" title="Read in one picture only">not sure</span>`;
      html += `<div class="ev ${cls}" data-fk="${esc(evKey(it))}" data-t="${it.t_ms}" data-i="${idx}" data-p="${esc(itemPlayers(it).join("|"))}" ${it.status === "inferred" && it.range_start_ms ? `data-from="${it.range_start_ms}"` : ""} data-s="${itemStats(it).join(" ")}" ${it.type === "mine" ? `data-id="${it.id}"` : ""} title="${esc(title)}">
        <span class="t">${clock(it.t_ms - origin)}</span><span class="icw">${itemIcon(it)}</span>
        <span class="what">${itemLabel(it, origin)}${whoBtn}${stTag}</span><span class="acts">${view.live ? "" : acts}</span></div>`;
    });
    el.innerHTML = html + `<div class="now-ind" hidden></div>`;
    updatePlayhead._last = null;
    $$(".ev", el).forEach((row) => {
      row.onclick = async (ev) => {
        const who = ev.target.closest("[data-who]");
        if (who) { ev.stopPropagation(); openWho(row, list[Number(row.dataset.i)]); return; }
        const act = ev.target.closest("[data-act]");
        if (act) {
          ev.stopPropagation();
          try { r.view = await invoke("update_event", { sessionId: s.id, eventId: Number(row.dataset.id), action: act.dataset.act }); }
          catch (err) { toast(esc(err)); return; }
          const t = footage?.abs(); if (!drawReport("edit") && t) footage.seek(t, false);
          return;
        }
        const it = list[Number(row.dataset.i)];
        if (it.type === "gap") { footage.seek(it.t_ms, true, "event"); return; }
        const t = it.type === "mine" && it.range_start_ms ? it.range_start_ms : it.t_ms;
        footage.seek(t - LEAD(), true, "event");
      };
    });
  }
  // Who-was-it picker: the players it can have been (the other teams; for a
  // death, also yourself: the map, your own explosives). Opening it plays the
  // moment so it can be watched.
  function openWho(row, e) {
    closeWhoPop();
    const m = e.match || s.matches.find((x) => x.events.some((y) => y.id === e.id));
    const me = playerName(m);
    const teams = (m?.lobby?.teams || []).filter((t) => !t.own);
    const isCur = (n) => e.detail === n && !!e.team;
    const pick = (n, slot) => `<button class="wp-p ${isCur(n) ? "cur" : ""}" data-n="${esc(n)}"><i style="background:${teamRgb(slot)}"></i>${esc(n)}</button>`;
    let html = teams.map((t) => `<div class="wp-team"><div class="wp-th" style="color:${teamText(t.slot)}">${esc(t.name || teamLabel(m, t.slot))}</div>${t.players.map((n) => pick(n, t.slot)).join("")}</div>`).join("");
    if (!teams.length) html = `<div class="note" style="padding:8px">No players were read for this round.</div>`;
    const self = e.kind === "death" && me ? `<button class="wp-p wp-self ${isCur(me) ? "cur" : ""}" data-n="${esc(me)}"><i style="background:${teamRgb("blue")}"></i>Myself</button>` : "";
    const auto = e.user_who ? `<button class="wp-auto" data-auto="1">Back to automatic</button>` : "";
    const pop = document.createElement("div");
    pop.className = "who-pop"; pop.id = "who-pop";
    pop.innerHTML = `<div class="wp-head">${e.kind === "elim" ? "Who did you eliminate?" : "Who eliminated you?"}</div><div class="wp-grid">${html}</div>${self || auto ? `<div class="wp-foot">${self}<span class="spacer"></span>${auto}</div>` : ""}`;
    document.body.appendChild(pop);
    const rb = row.getBoundingClientRect(), pw = pop.offsetWidth, ph = pop.offsetHeight;
    pop.style.left = Math.max(8, Math.min(innerWidth - pw - 8, rb.right - pw)) + "px";
    pop.style.top = (rb.bottom + ph + 8 < innerHeight ? rb.bottom + 4 : Math.max(8, rb.top - ph - 4)) + "px";
    row.classList.add("editing");
    pop.onclick = async (ev) => {
      ev.stopPropagation();
      const b = ev.target.closest("[data-n], [data-auto]"); if (!b) return;
      const name = b.dataset.auto ? null : b.dataset.n;
      closeWhoPop();
      try { r.view = await invoke("set_event_who", { sessionId: s.id, eventId: e.id, who: name }); }
      catch (err) { toast(esc(err)); return; }
      const t = footage?.abs(); const playing = footage && !footage.v.paused;
      if (!drawReport("edit") && t != null) footage.seek(t, playing);
    };
    // It's placed against the row: anything scrolling under it closes it.
    const onScroll = (ev) => { if (!pop.contains(ev.target)) { closeWhoPop(); removeEventListener("scroll", onScroll, true); } };
    addEventListener("scroll", onScroll, true);
    footage.seek(e.t_ms - LEAD(), true, "event");
  }
  Reel.mount(view, { range: [a, b, origin], items: onLine, gaps: () => gapsOf(view), hide: hideRow, drop: view.live ? null : (it) => setMark(it.id, "remove") });
  footage.onSeek = Reel.jumped;
  Recap.mount($("#recap"), view, boardRound(footage.abs?.()), { seek: (t) => footage.seek(t, !footage.v.paused, "event"), players: () => { boardMinH = null; drawBoard(); } }); Recap.at(footage.abs?.() ?? null, boardRound(footage.abs?.()));
  drawEvents();
  r.toGap = () => {
    const l = gapsOf(view, r.matchIdx), q = l.find((x) => !x.g.before_recording) || l[0]; state.toGap = 0; if (!q || !$("#events")) return false;
    if (r.side === "picks") $('.fb-tabs [data-side="feed"]')?.click();
    footage.seek(q.t_ms, true, "go"); const row = $(`#events .ev.gap[data-t="${q.t_ms}"]`); if (row) { revealIn($("#events"), row); row.classList.remove("ping"); void row.offsetWidth; row.classList.add("ping"); }
    return true;
  };
  updatePlayhead(nowAbs);
  drawBoard();
  markPinned(); drawFilters(); restoreSpot();

  // Post-match scoreboard for the selected round (the last one for the whole
  // game). Hovering a player highlights everything involving them.
  let focus = null;
  function spotlight(attr, val, scroll = true) {
    const on = (el) => attr && (el.dataset[attr] || "").split(" ").includes(val);
    $("#events").classList.toggle("spot", !!attr); sift(attr ? (it) => itemStats(it).includes(val) : null);
    for (const el of $$("#events .ev")) el.classList.toggle("lit", !!attr && on(el));
    if (attr && scroll) { const first = $("#events .ev.lit"); if (first) revealIn($("#events"), first); }
  }
  function applyFocus() {
    const on = (el) => focus != null && (el.dataset.p || "").split("|").includes(focus);
    sift(focus != null ? (it) => itemPlayers(it).includes(focus) : null);
    $("#events").classList.toggle("focus", focus != null);
    for (const el of $$("#events .ev")) el.classList.toggle("hl", on(el));
  }
  // The round shown in the scoreboard: the selected one, or in "Whole game"
  // the round under the playhead (the last round before playback starts).
  function boardRound(abs) {
    if (r.matchIdx >= 0) return r.matchIdx;
    if (abs == null) return s.matches.length - 1;
    let i = 0;
    s.matches.forEach((m, k) => { if (abs >= m.started_ms - 5000) i = k; });
    return i;
  }
  var boardShown = -1; // var: read by updatePlayhead before this line runs
  // Rounds have different numbers of teams (4 in knockouts, 2 in a final):
  // the panel keeps the height of the largest round so the page doesn't jump.
  var boardMinH = null;
  function drawBoard(abs = footage?.abs?.()) {
    const el = $("#board"); if (!el) return;
    if (boardMinH == null && s.matches.length > 1) {
      boardMinH = 0;
      el.style.minHeight = "";
      s.matches.forEach((_, k) => { paintBoard(k); boardMinH = Math.max(boardMinH, el.offsetHeight); });
    }
    paintBoard(boardRound(abs));
    if (boardMinH) el.style.minHeight = boardMinH + "px";
  }
  function paintBoard(idx) {
    boardShown = idx;
    const m = s.matches[boardShown];
    const el = $("#board");
    if (!m || !m.lobby?.teams?.length) { el.innerHTML = ""; return; }
    const mine = m.events.filter((e) => !gone(e) && e.status !== "inferred" && e.status !== "disputed");
    const vs = (n) => ({ e: mine.filter((e) => e.kind === "elim" && e.detail === n).length, d: mine.filter((e) => e.kind === "death" && e.detail === n).length });
    // Like the in-game scoreboard: your team first, then the rest by cash.
    const teams = [...m.lobby.teams].sort((x, y) => (y.own - x.own) || ((y.cash ?? -1) - (x.cash ?? -1)));
    const teamF = (t) => ({ type: "team", val: t.name || teamLabel(m, t.slot), slot: t.slot, mi: idx, members: [...t.players] });
    const rows = teams.map((t, ti) => {
      // Builds can't change mid-match in Ranked and World Tour, so they're worth showing there.
      const fixedBuilds = /rank|world tour|cashout/i.test(s.mode || "") && !/quick/i.test(s.mode || "");
      const head = `<tr class="bt ${filterOn(teamF(t)) ? "picked" : ""}" data-fk="t:${esc(t.name || t.slot)}" data-ti="${ti}" title="Click to step through everything involving this team. Right-click for only this team" style="--tc:${teamRgb(t.slot)}"><td colspan="6"><b style="color:${teamText(t.slot)}">${esc(t.name || teamLabel(m, t.slot))}</b>${t.own ? ' <span class="note">your team</span>' : ""}<span class="bt-r">${t.cash != null ? money(t.cash) : ""}</span></td></tr>`;
      const ps = t.players.map((n) => {
        const p = m.lobby.players.find((x) => x.name === n) || {};
        const c = vs(n);
        const relOn = (kind) => filterOn({ type: "vs", kind, val: n }) ? " on" : "";
        const rel = p.is_player ? "" : `${c.e ? `<span class="rel${relOn("elim")}" data-vs="elim" title="You eliminated them ${c.e}×. Click to step through these, right-click for only these">${tIcon("elim", t.slot)}${c.e}</span>` : ""}${c.d ? `<span class="rel${relOn("death")}" data-vs="death" title="They eliminated you ${c.d}×. Click to step through these, right-click for only these">${tIcon("death", t.slot)}${c.d}</span>` : ""}`;
        const picked = filterOn({ type: "player", val: n });
        const flags = `${p.left_ms ? `<span class="st removed">left ${clock(p.left_ms - m.started_ms)}</span>` : ""}${p.joined_ms ? `<span class="st inferred">joined ${clock(p.joined_ms - m.started_ms)}</span>` : ""}`;
        return `<tr class="bp ${p.is_player ? "you" : ""} ${picked ? "picked" : ""} ${p.left_ms ? "gone" : ""}" data-fk="p:${esc(n)}" data-p="${esc(n)}" title="Click to step through everything involving ${esc(n)}. Right-click for only them" style="--tc:${teamRgb(t.slot)}"><td class="nm">${fixedBuilds && p.build ? `<span class="bld" title="${{ L: "Light", M: "Medium", H: "Heavy" }[p.build]}">${p.build}</span>` : ""}${nameHtml(n, t.slot)}${p.is_player ? ' <span class="note">you</span>' : ""} ${flags}</td><td class="sb-vs">${rel}</td>${boardCells(m, p, Game.of(view), idx)}</tr>`;
      }).join("");
      return head + ps;
    }).join("");
    el.innerHTML = `<div class="panel board"><div class="row"><h2 style="margin:0">Scoreboard</h2><span class="note">${[s.matches.length > 1 && BestMoments.round(m.label), m.map].filter(Boolean).map(esc).join(" · ")}</span><span class="spacer"></span><span class="note">${lastTabNote(m)}</span></div>
      <table class="stats compact sb"><colgroup><col class="c-nm"><col class="c-vs"><col span="4" class="c-n"></colgroup><thead><tr><th>Player</th><th title="Your elims on / deaths to this player">You vs</th><th>E</th><th>A</th><th>D</th><th>R</th></tr></thead><tbody>${rows}</tbody></table></div>`;
    $$(".bp", el).forEach((row) => {
      row.onmouseenter = () => { focus = row.dataset.p; row.classList.add("on"); applyFocus(); };
      row.onmouseleave = () => { focus = null; row.classList.remove("on"); applyFocus(); };
      const pick = (ev) => {
        const vs = ev.target.closest("[data-vs]");
        return vs ? { type: "vs", kind: vs.dataset.vs, val: row.dataset.p } : { type: "player", val: row.dataset.p };
      };
      row.onclick = (ev) => toggleFilter(pick(ev));
      row.oncontextmenu = (ev) => { ev.preventDefault(); soloFilter(pick(ev)); };
    });
    $$(".bt", el).forEach((row) => {
      const f = teamF(teams[Number(row.dataset.ti)]);
      row.onmouseenter = () => { for (const r2 of $$(".bp", el)) if (f.members.includes(r2.dataset.p)) r2.classList.add("on"); };
      row.onmouseleave = () => { for (const r2 of $$(".bp.on", el)) r2.classList.remove("on"); };
      row.onclick = () => toggleFilter(f);
      row.oncontextmenu = (ev) => { ev.preventDefault(); soloFilter(f); };
    });
  }

  const jumpEvent = (dir, kind) => {
    const cur = footage.abs() ?? a;
    // Only what's showing on the timeline: not a hidden row, nor what the
    // scoreboard alone knew of.
    const at = (e) => (e.type === "mine" && e.status === "inferred" && e.range_start_ms ? e.range_start_ms : e.t_ms);
    const list = (kind ? rangeItems("key").filter((e) => e.kind === kind) : onLine().filter((it) => Reel.shows(it) && passes(it)))
      .filter((e) => !gone(e))
      .sort((x, y) => at(x) - at(y));
    const target = dir > 0 ? list.find((e) => at(e) - LEAD() > cur + 800) : [...list].reverse().find((e) => at(e) - LEAD() < cur - 1500);
    if (target) footage.seek(at(target) - LEAD(), true, "event");
  };
  $("#b-play").onclick = () => footage.toggle();
  $("#b-next").onclick = () => jumpEvent(1);
  $("#b-prev").onclick = () => jumpEvent(-1);
  // Speed: a small menu above the button.
  const setSpeed = (x) => {
    video.playbackRate = video.defaultPlaybackRate = x; $("#speed").textContent = `${x}x`; $("#speed").classList.toggle("on", x !== 1);
    $$("#speed-menu button").forEach((b) => b.classList.toggle("active", Number(b.dataset.v) === x));
  };
  setSpeed(video.playbackRate || 1);
  video.onratechange = () => { if (video.playbackRate !== video.defaultPlaybackRate) setSpeed(video.playbackRate); }; // J K L
  $("#b-show").onclick = (ev) => { ev.stopPropagation(); const p = $("#show-menu"), open = p.hidden; document.body.click(); p.hidden = !open; $("#b-show").setAttribute("aria-expanded", open); };
  $("#show-menu").onclick = (ev) => ev.stopPropagation();
  $$("#show-menu input").forEach((c) => (c.onchange = () => { setLegendOn(c.dataset.k, c.checked); drawTimeline(); Reel.again(); }));
  $("#speed").onclick = (ev) => { ev.stopPropagation(); $("#add-menu").hidden = true; $("#speed-menu").hidden = !$("#speed-menu").hidden; };
  $$("#speed-menu button").forEach((b) => (b.onclick = (ev) => { ev.stopPropagation(); setSpeed(Number(b.dataset.v)); $("#speed-menu").hidden = true; }));
  // Click the video to play/pause (single click waits briefly so a double
  // click can mean fullscreen instead).
  let clickTimer = null;
  const flash = (txt) => { const f = $("#flash"); f.innerHTML = txt; f.hidden = false; f.classList.remove("go"); void f.offsetWidth; f.classList.add("go"); clearTimeout(flash._t); flash._t = setTimeout(() => (f.hidden = true), 600); };
  $("#player").onclick = (ev) => {
    if (ev.detail > 1 || !film) return;
    clearTimeout(clickTimer);
    clickTimer = setTimeout(() => { $("#b-play").click(); flash(video.paused ? ICON.pause : ICON.play); }, 220);
  };
  $("#player").ondblclick = () => { clearTimeout(clickTimer); if (film) toggleFullscreen(); };
  $("#b-fs").onclick = () => toggleFullscreen();
  $("#b-fs").innerHTML = document.fullscreenElement ? ICON.fsExit : ICON.fs;
  // Fullscreen: the timeline and controls float over the video and fade out
  // after a moment without the mouse moving (while playing).
  {
    const stage = $(".stage"); let idleT = null;
    const wake = () => {
      stage.classList.remove("idle"); clearTimeout(idleT);
      idleT = setTimeout(() => { if (document.fullscreenElement && !video.paused && !$(".hud:hover")) stage.classList.add("idle"); }, 2500);
    };
    stage.addEventListener("mousemove", wake);
    video.addEventListener("pause", wake);
    video.addEventListener("play", wake);
    video._off = () => { video.removeEventListener("pause", wake); video.removeEventListener("play", wake); clearTimeout(idleT); };
    wake();
  }
  // The game's page with this change on it, if it is still open, or again.
  const changed = async (what, args) => {
    let view; try { view = await invoke(what, { sessionId: s.id, ...args }); } catch (err) { toast(esc(err)); return false; }
    r.view = view; if (!isOpen(s.id)) return false;
    state.report.view = view; return true;
  };
  // A bookmark taken off the timeline, and back again.
  const setMark = async (id, action) => {
    if (!(await changed("update_event", { eventId: id, action }))) return;
    const t = footage?.abs(), playing = footage && !footage.v.paused; if (!drawReport("edit") && t != null) footage.seek(t, playing);
    if (action !== "remove") return;
    toast(`Bookmark removed. <button class="btn small" id="mark-back">Undo</button>`, 8000); const b = $("#mark-back"); if (b) b.onclick = () => { $("#toast").hidden = true; setMark(id, "restore"); };
  };
  const addAt = async (kind) => {
    const t = footage.abs(); if (t == null) { toast("Play the video first, then add it at that spot."); return; }
    if (!(await changed("add_event", { tMs: Math.round(t), kind }))) return;
    if (!drawReport("edit")) footage.seek(t, false);
  };
  $("#b-add").onclick = (ev) => { ev.stopPropagation(); $("#speed-menu").hidden = true; $("#add-menu").hidden = !$("#add-menu").hidden; };
  for (const [id, kind] of [["#a-elim", "elim"], ["#a-death", "death"], ["#a-mark", "bookmark"]]) $(id).onclick = (ev) => { ev.stopPropagation(); $("#add-menu").hidden = true; addAt(kind); };
  $$(".chip[data-m]").forEach((c) => (c.onclick = () => { const i = Number(c.dataset.m); if (i === r.matchIdx) return; r.matchIdx = i; drawReport("round"); }));
  const redraw = () => { const cap = Motion.capture("#events"); drawEvents(); drawTimeline(); applyFocus(); Motion.flip(cap); };
  $$(".chip[data-f]").forEach((c) => (c.onclick = () => { r.filter = c.dataset.f; $$(".chip[data-f]").forEach((x) => x.classList.toggle("active", x === c)); redraw(); }));
  $("#view-menu-btn").onclick = (ev) => {
    ev.stopPropagation(); $("#view-menu").hidden = !$("#view-menu").hidden;
    if (!$("#view-menu").hidden) offerReadAgain(s.id);
  };
  $("#view-menu").onclick = (ev) => ev.stopPropagation();
  $("#pref-strip").onchange = (ev) => { Clipper.pick(ev.target.checked); $(".replay").classList.toggle("stripped", ev.target.checked); };
  $("#pref-joins").onchange = (ev) => { setLegendOn("joins", ev.target.checked); redraw(); };
  $("#pref-showall").onchange = (ev) => { viewPrefs.set("showAll", ev.target.checked); redraw(); };

  document.onkeydown = (e) => {
    if (e.target.matches("input:not([type=checkbox], [type=range]), select, textarea")) return;
    if (e.key === " " && e.target.matches("[type=checkbox], button, a, summary, [role=button]")) return; // that one is pressed
    const open = e.key === "Escape" && $$(".pc-menu:not([hidden]), #snd-pop:not([hidden]), #view-menu:not([hidden]), #who-pop").length;
    if (open) { e.preventDefault(); document.body.click(); return; }
    if (!film || Clipper.key(e) || Reel.key(e)) return;
    const step = e.shiftKey ? 1000 : 5000;
    const speeds = [0.5, 1, 1.5, 2];
    switch (e.key) {
      case " ": e.preventDefault(); $("#b-play").click(); break;
      case "ArrowRight": e.preventDefault(); footage.seek((footage.abs() ?? a) + step, undefined, "on"); break;
      case "ArrowLeft": e.preventDefault(); footage.seek((footage.abs() ?? a) - step, undefined, "back"); break;
      case "n": case "N": jumpEvent(1); break;
      case "p": case "P": jumpEvent(-1); break;
      case "e": case "E": jumpEvent(1, "elim"); break;
      case "d": case "D": jumpEvent(1, "death"); break;
      case "f": case "F": toggleFullscreen(); break;
      case "m": case "M": $("#b-mute").click(); break;
      case "]": case "[": {
        const x = video.playbackRate, to = e.key === "]" ? speeds.find((v) => v > x) : speeds.findLast((v) => v < x);
        if (to) setSpeed(to); break;
      }
    }
  };

  // Beside the video: the feed, or this game's highlights to pick from.
  const beside = (k) => { r.side = k; $(".feedbox").dataset.side = k; $$(".fb-tabs [data-side]").forEach((x) => x.setAttribute("aria-selected", x.dataset.side === k)); if (k === "picks") Picks.draw($("#picks"), r); };
  $$(".fb-tabs [data-side]").forEach((x) => (x.onclick = () => { if (r.side !== x.dataset.side) beside(x.dataset.side); }));
  beside(r.side || "feed");

  Clipper.mount({ a, b, origin });
  // Opened for a highlight: that one plays, whatever the player was at.
  const m = spot && view.moments?.find((x) => x.at_ms === spot.at_ms);
  if (m && Picks.there(m, view.chunks)) {
    if (spot.title !== m.title) (r.names ||= {})[m.at_ms] = spot.title; // by the name it was picked by
    Picks.play($("#picks"), r, m);
    return;
  }
  // Opened for a time in it (Progress): what led to it is in view first.
  if (spot?.seek && film) { footage.seek(Math.max(a, spot.at_ms - 10000), true, "event"); return; }
  // Opened by a click on a "?", a moment ago: where that number is off.
  if (Date.now() - (state.toGap || 0) < 5000 && r.toGap()) return;
  // Initial position: start of the selected range (or first event). A kept
  // player stays put unless the new round doesn't include where it is.
  if (keep && footage.abs() != null) {
    const t = footage.abs();
    if (hint === "round" && (t == null || t < a || t > b)) footage.seek(origin - 5000, !video.paused);
    else if (t != null) updatePlayhead(t);
  } else if (film) footage.seek(origin - 5000, false);
  else gap.hidden = false, gap.textContent = noFootage(view);
}

// Why there is nothing to play: the report still names the files it had,
// unless the storage limit took them.
function noFootage(view) {
  if (view.session.footage_deleted) return "The video of this game was removed to make room. Your stats are still here.";
  if (view.chunks.length) return "The video of this game can't be found. It may have been moved or deleted, or the recordings folder has changed. Your stats are still here.";
  return view.live ? "No video to play yet." : "No video was recorded for this game.";
}

// A number on the scoreboard. "—": never read, or not on the board (Ranked
// shows "–" for the other teams' scores).
const boardNum = (x) => x ?? "—";
// A player's cells. Your own row has the round's own numbers, as everywhere else.
// A teammate's number no TAB board showed is the kill feed's, and says so when pointed at.
const boardCells = (m, p, s, i) => ["elims", "assists", "deaths", "revives"].map((k) => `<td${p.from_feed?.includes(k) ? ' title="Counted from the kill feed, not read from the TAB board"' : ""}>${p.is_player && m.stats?.[k] != null ? Game.num(m.stats[k], s, [k], i) : boardNum(p.is_player && m.stats ? null : p.stats?.[k])}</td>`).join("");
// A team's sum of the cells below it, so the two always agree. None when one of
// them isn't known; unsure when your own number is.
function teamSum(m, players, s, i, k, one) {
  const own = players.some((p) => p.is_player), of = players.map((p) => (p.is_player && m.stats ? m.stats[k] : p.stats?.[k])), n = of.reduce((a, v) => a + v, 0);
  if (!of.length || of.some((v) => v == null) || (own && (s.reading || s.unread))) return "";
  return `${own ? Game.num(n, s, [k], i) : n} ${one}${n === 1 ? "" : "s"}`;
}
// What only the TAB board shows stops at the last one read; your own numbers
// and your teammates' elims, deaths and revives go on to the round's end.
function lastTabNote(m) {
  const last = Math.max(...(m.roster_reads || []).map((r) => r.t_ms));
  return m.ended_ms && last >= m.started_ms && last < m.ended_ms ? `Teammates' assists and the other teams: as of your last TAB at ${clock(last - m.started_ms)}` : "";
}

// s: the game (`Game.of`), i: the round.
function lobbyPanel(s, i) {
  const blocks = [s.matches[i]].filter((m) => m.lobby && m.lobby.teams && m.lobby.teams.length).map((m) => {
    const teams = m.lobby.teams.map((t) => {
      const of = t.players.map((n) => m.lobby.players.find((x) => x.name === n) || {}), sums = [t.cash != null && money(t.cash), teamSum(m, of, s, i, "elims", "elim"), teamSum(m, of, s, i, "deaths", "death")].filter(Boolean);
      const players = t.players.map((n, j) => {
        const p = of[j];
        const badges = `${p.left_ms ? `<span class="st removed" title="Left at ${clock(p.left_ms - m.started_ms)}">left ${clock(p.left_ms - m.started_ms)}</span>` : ""}${p.joined_ms ? `<span class="st inferred" title="Joined at ${clock(p.joined_ms - m.started_ms)}">joined ${clock(p.joined_ms - m.started_ms)}</span>` : ""}${p.confirmed ? "" : `<span class="st" title="Only seen in the killfeed so far">unconfirmed</span>`}`;
        return `<tr><td style="text-align:left">${nameHtml(n, t.slot)}${p.is_player ? ' <span class="note">(you)</span>' : ""} ${badges}</td>${boardCells(m, p, s, i)}</tr>`;
      }).join("");
      return `<div class="team-card" style="border-left-color:${teamRgb(t.slot)}">
        <div class="row"><b style="color:${teamText(t.slot)}">${esc(t.name || teamLabel(m, t.slot))}</b>${t.own ? '<span class="note">your team</span>' : ""}<span class="spacer"></span>
          <span class="note">${sums.join(" · ")}</span></div>
        <table class="stats compact"><thead><tr><th>Player</th><th>E</th><th>A</th><th>D</th><th>R</th></tr></thead><tbody>${players}</tbody></table>
      </div>`;
    }).join("");
    const about = lastTabNote(m);
    return `${about ? `<div class="note" style="margin:6px 0">${about}</div>` : ""}<div class="teams-grid">${teams}</div>`;
  }).join("");
  if (!blocks) return "";
  return `<div class="panel"><h2>Lobby</h2>${blocks}</div>`;
}

// ------------------------------------------------------------- mics (Settings and the first start)
// What a mic picker offers: Windows' default, no mic, and each input device.
// A saved mic that's unplugged stays chosen (it's used again when it's back).
const MIC_CHOICES = (saved, name = "Saved mic (not plugged in)") => `<option value="">Windows default</option><option value="off">Don't record my mic</option>${saved ? `<option value="${esc(saved)}">${name}</option>` : ""}`;
function fillMics(sel, cur) {
  sel.innerHTML = MIC_CHOICES(cur !== "off" && cur, "Saved mic"); sel.value = cur;
  return invoke("list_mics").then((mics) => {
    const now = sel.value; // may have been changed meanwhile
    sel.innerHTML = MIC_CHOICES(now !== "off" && !mics.some((m) => m.id === now) && now)
      + mics.map((m) => `<option value="${esc(m.id)}">${esc(m.name)}</option>`).join("");
    sel.value = now;
  }).catch(() => {});
}
// ------------------------------------------------------------- boot

async function boot() {
  try { state.settings = await invoke("get_settings"); } catch {}
  await loadRates();
  try { state.status = await invoke("get_status"); } catch {}
  renderPill();
  route();
  if (state.settings && state.settings.setup_done === false) SettingsPage.setup();
  // While tucked away in the tray, keep the status but draw nothing.
  listen("status", (e) => { state.status = e.payload; Banner.look(); if (Seen.now()) { renderPill(); updateLive(); updateReadingTags(); SettingsPage.refresh(); WhatsNew.look(); } });
  listen("window-seen", (e) => Seen.tell(e.payload));
  // Closed, however that was done, and the app goes on without its window: a replay
  // stops with it. Not when it's only minimised.
  listen("window-away", () => footage?.v.pause());
  listen("close-asks", (e) => askClose(e.payload));
  // "Quit" in the tray, and there was no window yet.
  invoke("close_asked").then((work) => work && askClose(work), () => {});
  document.addEventListener("seen", () => { if (Seen.now()) { renderPill(); updateLive(); } Reel.wake(); MicCheck.again(); });
  // Exporting a game as one video: progress on its button, then a toast.
  listen("export", (e) => {
    const ev = e.payload, done = ev.path != null || ev.error != null || ev.cancelled;
    state.exporting = done ? null : { id: ev.id, p: ev.progress, paused: ev.paused, stopping: state.exporting?.stopping };
    exportBtns(ev.id);
    if (ev.path) {
      toast(`Video saved. ${ev.note ? esc(ev.note) + " " : ""}<button class="btn small primary" id="export-show">Show in folder</button>`, 15000);
      const b = $("#export-show"); if (b) b.onclick = () => invoke("reveal_file", { path: ev.path });
    } else if (ev.error) toast(`Couldn't export the video: ${esc(ev.error)}`, 10000);
    else if (ev.cancelled) toast("Export stopped. Nothing was saved.");
  });
  listen("clip", (e) => Clipper.event(e.payload));
  listen("mic-level", (e) => MicCheck.level(e.payload));
  (T ? T.app.getVersion() : Promise.resolve(MockBackend.version)).then((v) => { if (v) $("#version").textContent = "Version " + v; }).catch(() => {});
  Updates.start(); WhatsNew.start();
  // A game's report changed: the list and, if it's the open one, its page.
  const refresh = async (id) => {
    BestMoments.forget(id); Banner.changed(id); loadGames();
    // Every report is read for it: only where they are on screen.
    if ($("#hm, .pg")) Stats.load().then(() => { Progress.refresh(); Home.draw(); }, () => {});
    if (isOpen(id)) {
      const r = state.report, left = pageLeft();
      let v; try { v = await invoke("get_session", { id }); } catch { return; }
      if (left()) return;
      const t = footage?.abs(); const playing = footage && !footage.v.paused;
      r.view = v;
      if (!drawReport("edit") && t != null) footage.seek(t, playing);
    }
  };
  listen("session-saved", (e) => {
    toast("Game saved. Your stats come next.");
    refresh(e.payload);
  });
  // Post-match work finished (deaths lined up, map art saved).
  listen("session-updated", (e) => refresh(e.payload));
}

// ------------------------------------------------------------- mock backend (browser-only UI dev)
var MockBackend = (() => {
  const now = Date.now();
  const mockListeners = {};
  const mkEv = (id, t, kind, status, detail, source = "killfeed", extra = {}) => ({ id, t_ms: t, kind, status, detail, source, confidence: 0.8, range_start_ms: null, user_locked: false, ...extra });
  const s0 = now - 3 * 3600e3;
  const st = (e, d, a, r, cal, cash) => ({ elims: e, deaths: d, assists: a, revives: r, combat: cal ? 3120 : null, support: cal ? 900 : null, objective: cal ? 1500 : null, team_cash: cash, calibrated: cal, ocr_elims: e, ocr_deaths: d, scoreboard_reads: cal ? 2 : 0 });
  const session = {
    schema: 1, id: "2026-11-26_11-00-00", started_ms: s0, ended_ms: s0 + 26 * 60e3, mode: "Ranked", tournament: true, result: "out", player_name: "Ranger", footage_deleted: false, notes: [], next_event_id: 20,
    matches: [
      { index: 1, label: "Round 1", started_ms: s0, ended_ms: s0 + 12 * 60e3, end_kind: "advance", events: [mkEv(1, s0 + 60e3, "elim", "confirmed", "VICTIM99"), mkEv(2, s0 + 150e3, "death", "confirmed", "BADGUY", "merged"), mkEv(3, s0 + 300e3, "elim", "inferred", "Missed", "scoreboard", { range_start_ms: s0 + 200e3 }), mkEv(4, s0 + 420e3, "elim", "disputed", "GHOST", "popup"), mkEv(5, s0 + 500e3, "assist", "unverified", null, "popup")], scoreboards: [], stats: st(4, 1, 2, 1, true, 18500) },
      { index: 2, label: "Round 2", started_ms: s0 + 13 * 60e3, ended_ms: s0 + 26 * 60e3, end_kind: "out", events: [mkEv(6, s0 + 14 * 60e3, "elim", "unverified", "SOMEONE"), mkEv(7, s0 + 20 * 60e3, "death", "unverified", null, "death_screen"), mkEv(8, s0 + 21 * 60e3, "bookmark", "confirmed", "Manual bookmark", "manual")], scoreboards: [], stats: st(1, 1, 0, 0, false, null) },
    ],
    chunks: [{ file: "none.mp4", start_ms: s0 - 20e3, end_ms: s0 + 27 * 60e3 }], totals: st(5, 2, 2, 1, true, 18500),
  };
  const mkMoment = (game, round, at, len, title, detail, score) => ({ game, round, start_ms: at - 5e3, end_ms: at + len + 8e3, at_ms: at, title, detail, score, great: score >= 45, watch: true });
  const moments = [mkMoment(session.id, 1, s0 + 21 * 60e3, 14e3, "Solo team wipe", "3 elims in 14 s", 80), mkMoment(session.id, 0, s0 + 420e3, 5e3, "1v2 clutch", "2 elims in 5 s as the last one alive", 48), mkMoment(session.id, 0, s0 + 60e3, 8e3, "Double elim", "2 elims in 8 s, 1 revive", 16)];
  const rk = (placement, perf, table = [1200, 800, -100, -400], before = 21000) => ({ table, placement, base: table[placement - 1], perf_bonus: perf, total: table[placement - 1] + (perf || 0), rs_before: before, rs_after: perf == null ? null : before + table[placement - 1] + perf });
  const mockStart = Number(new URLSearchParams(location.search).get("rs")) || 27300;
  session.ranked = rk(2, 45, undefined, mockStart);
  // A run of earlier ranked games for the dashboard graph.
  const history = [];
  { let v = mockStart - 2600; const seq = [2, 3, 1, 4, 2, 2, 3, 1, 2, 4, 3, 2, 1, 3, 2, 2, 4, 1];
    seq.forEach((p, i) => { const t = [1200, 800, -100, -400][p - 1] + (p <= 2 ? 30 + (i * 37) % 90 : 0); history.push({ id: "h" + i, started_ms: s0 - (seq.length - i) * 5 * 3600e3, map: ["Monaco", "Kyoto 1568", "Seoul", "Galaxy Estates", "Las Vegas"][i % 5], mode: "Ranked", placement: p, rs_before: v, total: t, base: [1200, 800, -100, -400][p - 1], perf_bonus: p <= 2 ? t - [1200, 800, -100, -400][p - 1] : null, rs_after: v + t, rs_shown: v + t, has_report: false }); v += t; });
    const last = history[history.length - 1].rs_after; session.ranked.rs_before = last; session.ranked.rs_after = last + session.ranked.total;
    history.push({ id: session.id, started_ms: s0, map: "Monaco", mode: "Ranked", placement: 2, rs_before: last, total: session.ranked.total, base: 800, perf_bonus: 45, rs_after: last + session.ranked.total, rs_shown: last + session.ranked.total, has_report: true }); }
  session.map = "Monaco";
  // The same games for the Progress page, as progress.rs sends them.
  const played = history.map((h, i) => {
    const went = h.placement < 3 ? 3 : 2, n = (k) => (i * 7 + k * 5) % 9, count = (v, usual) => ({ n: v, versus: [v, usual] });
    const rounds = Array.from({ length: went }, (_, k) => ({ through: k < went - 1 || h.placement === 1, kills: count(5 + n(k), 5), deaths: count(2 + (n(k) % 5), 5), assists: count(1 + (n(k) % 4), 3), revives: count(n(k) % 4, 1) }));
    return { id: h.id, started_ms: h.started_ms, mode: "Ranked", map: h.map, tournament: true, reading: false, won: h.placement === 1, place: h.placement, rounds, points: h.total, foe: null };
  });
  const summaries = [{ id: session.id, started_ms: s0, ended_ms: session.ended_ms, mode: "Ranked", tournament: true, result: "out", matches: 2, totals: session.totals, footage_deleted: false, footage_bytes: 7.3e8, ranked: session.ranked, map: "Nozomi Citadel", moments },
    { id: "2026-11-26_10-10-00", started_ms: s0 - 1 * 3600e3, ended_ms: s0 - 1 * 3600e3 + 14 * 60e3, mode: "Quick Cash", tournament: false, result: "defeat", matches: 1, totals: st(10, 13, 2, 1, true, 12000), footage_deleted: false, footage_bytes: 4.1e8, map: "Fangwai City" },
    { id: "2026-11-26_10-40-00", started_ms: s0 - 1.5 * 3600e3, ended_ms: s0 - 1.5 * 3600e3 + 16 * 60e3, mode: "Quick Cash", tournament: false, result: "victory", matches: 1, totals: st(12, 8, 5, 3, true, 20000), footage_deleted: false, footage_bytes: 4.9e8, map: "Galaxy Estates" },
    { id: "2026-11-26_09-30-00", started_ms: s0 - 2 * 3600e3, ended_ms: s0 - 2 * 3600e3 + 31 * 60e3, mode: "Ranked", tournament: true, result: "victory", matches: 3, totals: st(14, 6, 5, 3, true, 41000), footage_deleted: false, footage_bytes: 9.1e8, ranked: rk(1, 120), map: "Kyoto 1568", moments: [mkMoment("2026-11-26_09-30-00", 0, s0 - 2 * 3600e3 + 200e3, 12e3, "Quad elim", "4 elims in 12 s, team wipe", 106)] },
    { id: "2026-11-26_08-50-00", started_ms: s0 - 3 * 3600e3, ended_ms: s0 - 3 * 3600e3 + 18 * 60e3, mode: "Ranked", tournament: true, result: "out", matches: 2, totals: st(6, 7, 1, 0, true, 9000), footage_deleted: false, footage_bytes: 5.2e8, ranked: rk(3, null), map: "Seoul" },
    { id: "2026-11-25_20-00-00", started_ms: now - 30 * 3600e3, ended_ms: now - 30 * 3600e3 + 14 * 60e3, mode: "Quick Cash", tournament: false, result: "victory", matches: 1, totals: st(9, 3, 4, 2, true, 7000), footage_deleted: true, footage_bytes: 0 }];
  // What progress.rs says of their numbers: here every one is sure.
  for (const s of summaries) {
    const part = (v, i) => ({ n: Math.floor(v / s.matches) + (i < v % s.matches), versus: null }), t = s.totals, r = s.ranked;
    Object.assign(s, { unread: false, unsure: [], place: r?.placement ?? null, points: r?.perf_bonus != null ? r.total : null, by_round: Array.from({ length: s.matches }, (_, i) => ({ through: i < s.matches - 1 || s.result === "victory", kills: part(t.elims, i), deaths: part(t.deaths, i), assists: part(t.assists ?? 0, i), revives: part(t.revives ?? 0, i) })) });
  }
  const shownOf = (s) => (s ? { unread: !!s.unread, unsure: s.unsure || [], place: s.place, points: s.points, by_round: s.by_round || [] } : undefined);
  let settings = { player_name: "", quality: "hd30", record_audio: true, recordings_dir: "C:\\Users\\you\\Videos\\Showcase", storage_cap_gb: 40, game_process: "Discovery*.exe", diagnostics: false, diagnostics_cap_gb: 3, chunk_seconds: 120, shrink: "off", voice_only: true, mic_device: "", catch_up: false, auto_update: true, record_filter: "all", record_modes: ["Ranked", "World Tour"], save_as: { height: 1080, fps: 30, quality: "medium" }, setup_done: !new URLSearchParams(location.search).has("setup") };
  // ?before=high, max or smaller: a way to save videos from before save_as.
  const before = new URLSearchParams(location.search).get("before");
  if (before) settings = { ...settings, save_as: null, quality: before === "smaller" ? "hd30" : before, shrink: before === "smaller" ? "smaller" : "off" };
  let olderGames = 14, micT;
  const tell = () => (mockListeners.status || []).forEach((cb) => cb({ payload: { ...status } }));
  // The made-up storage limit: ?cap=4 (GB), nearly full with the games below.
  const mockCap = Number(new URLSearchParams(location.search).get("cap")) || 40;
  const line = (list) => { // as `in_line` in store.rs
    const has = list.filter((s) => !s.footage_deleted), newest = Math.max(...has.map((s) => s.started_ms));
    const order = has.filter((s) => !s.kept).sort((a, b) => (a.started_ms === newest) - (b.started_ms === newest) || !!a.reading - !!b.reading || a.started_ms - b.started_ms);
    for (const s of list) s.goes = order.includes(s) ? order.indexOf(s) : null;
    return list;
  };
  const idle = new URLSearchParams(location.search).has("idle"); // no game open
  const status = { voice_apps: ["Discord"], game_running: !idle, capturing: true, recording: true, phase: "in_match", errors: [], footage_gb: 3.05, cap_gb: mockCap, frames_encoded: 1000, perf: { engine: "hardware", frames: 3600, cb_avg_us: 210, cb_max_us: 1900, wait_avg_us: 0, wait_max_us: 0, queue_avg: 0.4, queue_max: 3, duplicated: 0, dropped: 0 }, engine_fallback: false, engine_note: null, ocr_ms: 22, ocr_ok: true, player_name_missing: !idle, diagnostics: true, last_frame_age_ms: 30, profile_warning: null,
    live: idle ? null : { id: "live", started_ms: now - 9 * 60e3, mode: "World Tour", tournament: true, matches: [{ label: "Round 1", ended: true, stats: st(3, 1, 1, 0, true, 12000) }, { label: "Round 2", ended: false, stats: st(1, 0, 0, 1, false, null) }], totals: st(4, 1, 1, 1, true, 12000), recent: [[now - 60e3, "elim", "VICTIM99"], [now - 200e3, "death", "BADGUY"]] } };
  // ?real=: the games with their moments, as app/src/moments.rs lists them
  // (MOMENTS_OUT), served beside the recordings. Without it: none.
  let realGames = null;
  const marked = (l) => { const kept = JSON.parse(localStorage.getItem("mock.marks") || "{}"); for (const s of l) for (const m of s.moments || []) Object.assign(m, kept[s.id + m.at_ms]); return l; };
  const realSummaries = (real) => (realGames ||= fetch(`${real}/summaries.json`).then((r) => (r.ok ? r.json() : [])).then(marked).catch(() => []));
  return {
    version: new URLSearchParams(location.search).get("new"), // ?new=0.4.1: that version was just put in
    invoke: async (cmd, args) => {
      switch (cmd) {
        case "get_settings": return settings;
        case "shrink_info": return { smaller: !new URLSearchParams(location.search).has("noav1"), older: { games: olderGames, better: olderGames * 1.21e9, smaller: olderGames * 1.65e9 } }; // ?noav1: a video card without it
        case "shrink_older": { const n = olderGames; olderGames = 0; return n; }
        // As settings.rs makes them; ?small: with 720p and AV1; ?all: those that still wait for their tests too.
        case "footage_rates": {
          const MBPS = { 720: { 30: [4, 8, 12], 60: [6, 12, 18], 120: [9, 18, 27] }, 1080: { 30: [8, 16, 24], 60: [12, 24, 36], 120: [18, 36, 54] }, 1440: { 30: [14, 28, 42], 60: [21, 42, 64], 120: [32, 64, 96] } };
          const all = Object.entries(MBPS).flatMap(([h, by]) => Object.entries(by).flatMap(([f, m]) => m.map((mbps, i) => {
            const height = Number(h), fps = Number(f), rh = Math.max(1080, height), bits = Math.max(MBPS[rh][fps][1], mbps);
            return { height, fps, quality: ["low", "medium", "high"][i], mbps, recorded: { height: rh, fps, bitrate: bits * 1e6 }, smaller: rh !== height || mbps < bits, gb_per_hour: (mbps + 0.16) * 0.45 };
          })));
          const q = new URLSearchParams(location.search);
          if (q.has("small")) for (const [h, bits] of [[720, 16 / 3], [1080, 32 / 3]]) {
            const i = all.findIndex((c) => c.height === h && c.fps === 30);
            all.splice(i + 1, 0, { ...all[i], quality: "av1", mbps: Math.round(bits), gb_per_hour: (bits + 0.16) * 0.45 });
          }
          const v = settings.save_as, old = { high: [60, 10, 10], max: [120, 40, 40], smaller: [30, 16, 5] }[settings.shrink === "smaller" ? "smaller" : settings.quality];
          const now = v ? all.find((c) => c.height === v.height && c.fps === v.fps && c.quality === v.quality) : { height: settings.quality === "max" ? 1440 : 1080, fps: old[0], quality: null, mbps: old[2], recorded: { height: settings.quality === "max" ? 1440 : 1080, fps: old[0], bitrate: old[1] * 1e6 }, smaller: old[1] !== old[2], gb_per_hour: (old[2] + 0.16) * 0.45 };
          return { choices: q.has("all") ? all : all.filter((c) => (c.height === 1080 || (q.has("small") && c.height === 720)) && c.fps === 30 && c.quality !== "high"), now, tracks: 0.1728, tracks_no_mic: 0.1296 };
        }
        // ?copies=1 or 2: every game is in that many other folders too.
        case "game_copies": return ["C:\\Users\\you\\Videos\\Showcase", "E:\\Backup\\Showcase"].slice(0, Number(new URLSearchParams(location.search).get("copies"))).map((folder) => ({ folder, kept: false }));
        // ?pulled: the drive of those folders is gone by then. __del: what was asked, for the click test.
        case "video_frees": return summaries.find((s) => s.id === args.id)?.footage_bytes || 0;
        case "delete_video": case "delete_session": (window.__del ||= []).push(args.also.length); return new URLSearchParams(location.search).has("pulled") ? args.also : [];
        case "folder_info": return { free_gb: 640 };
        case "copy_feedback": return "C:\\Users\\you\\AppData\\Roaming\\FinalsTracker\\showcase-feedback.txt";
        case "space_info": return { parts: { full: { bytes: 38.1e9, count: 17 }, small: { bytes: 7.4e9, count: 10 }, kept: { bytes: 2.9e9, count: 2 }, clips: { bytes: 9.2e7, count: 6 }, pictures: { bytes: 2.4e9, count: 0 }, stats: { bytes: 1.4e7, count: 0 }, extra: { bytes: settings.diagnostics ? 1.2e9 : 0, count: 0 }, other: { bytes: 0, count: 0 } }, total: 50.9e9, older: 0, extra: settings.diagnostics ? 1.2e9 : 0, free: 65e9, drive: 233e9 };
        // ?full: the picked folder has more videos than the limit allows.
        case "folder_check": return new URLSearchParams(location.search).has("full") ? { loses: 12, used_gb: 62 } : { loses: 0, used_gb: 0 };
        // Put a recording and its smaller copies in ui/compare to see it move.
        case "compare_open": if (new URLSearchParams(location.search).has("nofull")) throw "None of your games is still in full quality. Look here again right after your next one."; return { id: "x", path: "compare/recorded.mp4", from_ms: 0, len_ms: 5000 };
        case "compare_make": await new Promise((r) => setTimeout(r, 1200)); return args.saveAs.height === 1080 && args.saveAs.quality === "medium" ? null : `compare/${args.saveAs.height}-${args.saveAs.quality}.mp4`;
        case "compare_close": return null;
        case "pick_folder": return "D:\\Videos\\Showcase";
        case "start_overhead_test": status.benchmark_waiting = !status.game_running; if (status.game_running) status.overhead_test = "Benchmark running, 6:00 left."; tell(); return null;
        case "stop_overhead_test": status.benchmark_waiting = false; status.overhead_test = null; tell(); return null;
        case "list_mics": return [{ id: "headset", name: "Headset" }, { id: "webcam", name: "Webcam microphone" }];
        case "mic_listen": clearInterval(micT); if (args.mic != null) micT = setInterval(() => (mockListeners["mic-level"] || []).forEach((cb) => cb({ payload: args.mic === "webcam" ? 0 : 0.02 + Math.random() * 0.2 })), 100); return null; // the webcam's is muted
        case "save_settings": // ?waits: another folder is used only later
          if (args.settings.recordings_dir !== settings.recordings_dir) { args.settings.older_dirs = [settings.recordings_dir]; status.folder_waits = new URLSearchParams(location.search).has("waits"); }
          settings = args.settings; status.player_name_missing = !settings.player_name; return settings;
        case "get_status": return status;
        // ?update: a new version is there.
        case "get_build": return "62";
        case "get_update": return new URLSearchParams(location.search).has("update") ? { now: "0.3.0", state: "idle", version: null, asked: false } : null;
        case "check_update": case "install_update": {
          const say = (x) => (mockListeners.update || []).forEach((cb) => cb({ payload: { now: "0.3.0", version: null, asked: false, ...x } }));
          if (cmd === "install_update") say({ state: "ready", version: "0.3.1", asked: true });
          else { say({ state: "looking" }); setTimeout(() => say({ state: "ready", version: "0.3.1" }), 1500); }
          return null;
        }
        case "window_used": return null;
        // ?work: games are read and videos made as the window is closed. __closed: the answer.
        case "close_window": if (new URLSearchParams(location.search).has("work")) (mockListeners["close-asks"] || []).forEach((cb) => cb({ payload: { read: 2, shrink: 3, saving: false } })); return null;
        case "close_answer": window.__closed = args.keep; return null;
        case "close_asked": return null;
        case "export_info": return { bytes: 2.4e9, folder: settings.recordings_dir + "\\exports" };
        case "export_game": {
          let p = 0;
          const emit = (payload) => (mockListeners.export || []).forEach((cb) => cb({ payload }));
          window.__mockClipStop = () => { clearInterval(t); emit({ id: args.id, progress: 0, path: null, error: null, cancelled: true }); };
          const t = setInterval(() => {
            p = Math.min(1, p + 0.2);
            if (p < 1) emit({ id: args.id, progress: p, path: null, error: null });
            else { clearInterval(t); emit({ id: args.id, progress: 1, path: `C:\\Users\\you\\Videos\\Showcase\\exports\\${args.id}.mp4`, error: null }); }
          }, 300);
          return null;
        }
        case "make_film":
        case "make_clip": {
          let p = 0;
          const emit = (x) => (mockListeners.clip || []).forEach((cb) => cb({ payload: { id: args.id || "montage", progress: p, path: null, error: null, copied: false, cancelled: false, discord: args.discord, ...x } }));
          window.__mockClip = args;
          const t = (window.__mockClipT = setInterval(() => { p += 0.1; if (p < 1) emit({}); else { clearInterval(t); emit({ path: "C:\\\\Videos\\\\clip.mp4", copied: args.discord }); } }, 100));
          window.__mockClipStop = () => { clearInterval(t); emit({ cancelled: true }); };
          return null;
        }
        case "cancel_clip": window.__mockClipStop?.(); return null;
        case "list_sessions": {
          const real = new URLSearchParams(location.search).get("real");
          const list = real ? await realSummaries(real) : [];
          return line(list.length ? list : summaries).map((s) => ({ ...s }));
        }
        case "mark_moment": {
          const kept = JSON.parse(localStorage.getItem("mock.marks") || "{}"); kept[args.id + args.atMs] = { ...kept[args.id + args.atMs], saved: args.saved, vote: args.vote }; localStorage.setItem("mock.marks", JSON.stringify(kept));
          return null;
        }
        case "name_moment": {
          const kept = JSON.parse(localStorage.getItem("mock.marks") || "{}"), k = args.id + args.atMs; kept[k] = { ...kept[k], ...(args.name ? { title: args.name } : {}) }; if (!args.name) delete kept[k].title;
          localStorage.setItem("mock.marks", JSON.stringify(kept)); realGames = null;
          return null;
        }
        case "keep_game": for (const s of [session, ...(realGames ? await realGames : []), ...summaries]) if (s.id === args.id) s.kept = args.keep; return null;
        // ?real= too: what progress.rs lists (PROGRESS_OUT) and the saved history.
        case "ranked_history": { const real = new URLSearchParams(location.search).get("real"); return real ? fetch(`${real}/ranked_history.json`).then((r) => r.json()) : history; }
        case "progress": { const real = new URLSearchParams(location.search).get("real"); return real ? fetch(`${real}/progress.json`).then((r) => r.json()) : { player: "Ranger", games: played }; }
        case "map_art": { const real = new URLSearchParams(location.search).get("real"); if (real) return fetch(`${real}/maps.json`).then((r) => r.json()); } return Object.fromEntries([["Fangwai City", "2026-11-27_19-08-07", [186, 23, 68]], ["Galaxy Estates", "2026-11-26_16-06-38", [214, 127, 35]], ["Kyoto 1568", "2026-11-26_15-31-37", [186, 23, 68]], ["Nozomi Citadel", "2026-11-27_11-40-48", [165, 99, 196]]]
          .map(([m, f, c]) => [m, { images: [`/devtest/maps/${m}/${f}.jpg`], colour: c }]));
        case "get_session": {
          // Dev hook: ?real=<served recordings dir> loads a real report + chunks over HTTP.
          const real = new URLSearchParams(location.search).get("real");
          if (real) {
            const s = await fetch(`${real}/sessions/${args.id}.json`).then((r) => r.json());
            // &tracks=1: each chunk's separate tracks sit beside it (X.game.m4a ...).
            const tr = new URLSearchParams(location.search).has("tracks");
            const mine = { session: s, chunks: s.chunks.map((c) => ({ ...c, path: `${real}/chunks/${c.file}`, exists: true, tracks: tr ? TRACKS.map(([k]) => [k, `${real}/chunks/${c.file.replace(/\.mp4$/, `.${k}.m4a`)}`]) : [] })), live: false };
            const drag = `${real}/drag/${args.id}`, pics = await fetch(`${drag}.json`).then((r) => (r.ok ? r.json() : null)).catch(() => null);
            if (pics) mine.pictures = { ...pics, film: `${drag}.mp4`, sheet: `${drag}.jpg` };
            const known = (await realSummaries(real)).find((x) => x.id === args.id);
            mine.moments = known?.moments || []; mine.shown = shownOf(known); mine.why = known?.why;
            return (window.__mockView = mine);
          }
          return (window.__mockView = { session, chunks: session.chunks.map((c) => ({ ...c, path: c.file, exists: true, tracks: [] })), live: false, moments, shown: shownOf(summaries[0]) });
        }
        case "even_voices": return window.__gains || {};
        case "show_rules": return { doors_ms: 240, doors_lean: 0.443, doors_soft: 0.026, tail_ms: 900, lead_ms: 3150, come_ms: 300, under: 0.35, black_ms: 230, end_ms: 600 }; // RULES in clipshow.rs
        case "how_loud": return window.__loud?.(args.parts) || [];
        case "can_read_again": return !window.__mockView.reading_again;
        case "read_again": window.__mockView.reading_again = true; return window.__mockView;
        case "update_event": {
          const v = window.__mockView;
          for (const m of v.session.matches) for (const e of m.events) if (e.id === args.eventId) e.status = args.action === "remove" ? "removed" : "unverified";
          return v;
        }
        case "add_event": {
          const v = window.__mockView, m = [...v.session.matches].reverse().find((x) => x.started_ms <= args.tMs) || v.session.matches[0];
          m.events.push({ id: Date.now() % 1e9, t_ms: args.tMs, kind: args.kind, detail: "Added manually", source: "manual", confidence: 1, status: "unverified", range_start_ms: null, user_locked: true });
          m.events.sort((a, b) => a.t_ms - b.t_ms);
          return v;
        }
        case "set_event_who": {
          const v = window.__mockView;
          for (const m of v.session.matches) for (const e of m.events) if (e.id === args.eventId) {
            e.user_who = args.who || undefined;
            if (args.who) { e.detail = args.who; e.team = m.lobby?.players?.find((p) => p.name === args.who)?.team || null; }
          }
          return v;
        }
        case "set_ranked_rs": {
          const v = window.__mockView, r = (v.session.ranked ||= {});
          r.rs_before_manual = args.before; r.rs_after_manual = args.after;
          const st = r.rs_before_manual ?? r.rs_start ?? r.rs_before, en = r.rs_after_manual ?? r.rs_after;
          r.rs_start = st; r.rs_after = en; if (st != null && en != null) r.total = en - st;
          return v;
        }
        default: return null;
      }
    },
    listen: (ev, cb) => { (mockListeners[ev] ||= []).push(cb); },
  };
})();

// Native-feeling window: our top bar is the title bar (drag to move,
// double-click to maximise), with our own window buttons. No browser
// context menu or browser shortcuts.
(() => {
  const win = T?.window?.getCurrentWindow?.();
  const b = (id, f) => { const el = document.getElementById(id); if (el) el.onclick = f; };
  b("w-min", () => win?.minimize());
  b("w-max", () => win?.toggleMaximize());
  b("w-close", () => { footage?.v.pause(); invoke("close_window").catch(() => win?.close()); });
  document.addEventListener("contextmenu", (e) => { if (!e.target.closest("input, textarea, [contenteditable]")) e.preventDefault(); });
  document.addEventListener("keydown", (e) => {
    const k = e.key.toLowerCase();
    if (e.key === "F5" || e.key === "F7" || ((e.ctrlKey || e.metaKey) && ["r", "p", "f", "g", "j", "u", "s"].includes(k))) e.preventDefault();
  }, true);
})();

boot();

// ------------------------------------------------------- RS entered by hand
// Where the RS going in can be seen in the footage: your row on the first
// scoreboard read that showed it (any scoreboard read otherwise).
function rsMoments(s) {
  const reads = s.matches.flatMap((m) => m.roster_reads || []);
  const withRs = reads.filter((r) => r.rows.some((x) => x.own && x.rs != null)).map((r) => r.t_ms);
  const boards = [...reads.map((r) => r.t_ms), ...s.matches.flatMap((m) => (m.scoreboards || []).map((x) => x.t_ms))].sort((a, b) => a - b);
  const before = withRs[0] ?? boards[0] ?? (s.matches[0] ? s.matches[0].started_ms + 30000 : null);
  return { before };
}
function rsEditor(s) {
  const r = s.ranked;
  const start = r.rs_start ?? r.rs_before ?? r.rs_before_chained;
  // Only the RS going in is on screen during the game (your scoreboard row).
  const field = (id, label, manual, shown, find) => `<label>${label}
      <input type="number" id="${id}" min="0" max="200000" step="1" value="${manual ?? ""}" placeholder="${shown != null ? shown : "?"}">
      ${find ? `<button class="btn small" data-find="${id}" title="Show it in the video">▶</button>` : ""}</label>`;
  return `<div class="rs-pop panel" id="rs-pop" hidden>
    ${field("rs-b", "RS before", r.rs_before_manual, start, state.report.view.chunks.some((c) => c.exists))}
    ${field("rs-a", "RS after", r.rs_after_manual, r.rs_after, false)}
    <button class="btn small primary" id="rs-save">Save</button>
    <button class="btn small ghost" id="rs-cancel">Cancel</button>
  </div>`;
}
function wireRsEditor(s) {
  const pop = $("#rs-pop"), btn = $("#rs-edit"); if (!pop || !btn) return;
  btn.onclick = () => { pop.hidden = !pop.hidden; if (!pop.hidden) $("#rs-b").focus(); };
  $("#rs-cancel").onclick = () => (pop.hidden = true);
  const at = rsMoments(s);
  $$("[data-find]", pop).forEach((b) => {
    b.onclick = (ev) => {
      ev.preventDefault();
      const t = at.before;
      if (t == null) { toast("No footage for this game."); return; }
      const go = () => { footage?.seek(t, false); };
      if (state.report.tab !== "replay") { state.report.tab = "replay"; drawReport(); $("#rs-pop").hidden = false; setTimeout(go, 50); } else go();
    };
  });
  const num = (id) => { const v = $(id).value.trim(); return v === "" ? null : Math.round(Number(v)); };
  $("#rs-save").onclick = async () => {
    const before = num("#rs-b"), after = num("#rs-a");
    if ([before, after].some((v) => v != null && (isNaN(v) || v < 0 || v > 200000))) { toast("RS must be a number from 0 to 200,000."); return; }
    try { state.report.view = await invoke("set_ranked_rs", { sessionId: s.id, before, after }); } catch (err) { toast(esc(err)); return; }
    state.ranked = null; pop.hidden = true;
    const t = footage?.abs?.();
    if (!drawReport("edit") && t != null) footage?.seek(t, false);
  };
  for (const id of ["#rs-b", "#rs-a"]) $(id).onkeydown = (e) => { e.stopPropagation(); if (e.key === "Enter") $("#rs-save").click(); if (e.key === "Escape") pop.hidden = true; };
}
