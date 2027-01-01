// The live bar beside a mic picker (setup and Settings): it moves when you
// talk, and says so when nothing comes. The app listens only while it shows
// and keeps nothing.
const MicCheck = (() => {
  const QUIET = 0.001, WAIT_MS = 4000; // -60 dB: a working mic's own noise is above it
  const NOTHING = "Showcase can't hear you. Unmute this mic or pick another one.";
  // Where the bar stands for a peak of 0..1: -60 dB is empty, 0 dB full.
  const width = (peak) => (peak > 0 ? Math.max(0, Math.min(100, (Math.log10(peak) * 20 + 60) / 0.6)) : 0);
  // The line under the bar: nothing heard yet, and it had its time.
  const line = (heard, ms) => (!heard && ms >= WAIT_MS ? NOTHING : "");
  let on = null;

  // sel: the picker; el gets the bar, note the line; changed is told when the
  // mic is heard (true) and when nothing came (false).
  function start(sel, el, note, changed) {
    stop();
    el.innerHTML = `<i></i>`; el.classList.add("mic-bar"); el.title = "Say something. The bar moves when this mic hears you";
    on = { sel, el, note, changed, said: null, heard: false, since: 0 };
    listenTo();
  }
  function listenTo() {
    const o = on; if (!o) return;
    const quiet = Seen.rest() || o.sel.disabled || o.sel.value === "off";
    o.heard = false; o.said = null; o.since = Date.now(); o.note.textContent = ""; o.el.firstChild.style.width = "0";
    o.el.style.visibility = quiet ? "hidden" : "";
    o.off = quiet;
    invoke("mic_listen", { mic: quiet ? null : o.sel.value }).catch(() => {});
  }
  function level(peak) {
    const o = on; if (!o || o.off) return;
    if (!o.el.isConnected) return stop();
    if (peak > QUIET) o.heard = true;
    o.el.firstChild.style.width = width(peak) + "%";
    const say = line(o.heard, Date.now() - o.since), now = o.heard || (say ? false : null);
    o.note.textContent = say;
    if (now !== null && now !== o.said) { o.said = now; o.changed?.(now); }
  }
  function stop() {
    if (!on) return;
    on = null;
    invoke("mic_listen", { mic: null }).catch(() => {});
  }
  // Was the mic picked now silent in the last game it was to be recorded in?
  // Not said again about a mic the player closed the line for.
  const silent = (sessions, s, closed) => {
    const mic = (sessions || []).find((g) => g.mic)?.mic, now = s?.game_only ? "off" : s?.mic_device || "";
    return !!mic && !mic.heard && mic.device === now && s.record_audio && now !== "off" && closed !== now;
  };
  // Heard, but so faint that nobody hears you beside the others: a mic at a good level
  // comes to 0 dB somewhere in a game (0 to -3 in every game looked at), one that a friend
  // couldn't be heard on stayed between -11 and -18. Said when the last two games are like that.
  const FAINT = -10;
  const faint = (sessions, s, closed) => {
    const now = s?.game_only ? "off" : s?.mic_device || "", last = (sessions || []).filter((g) => g.mic).slice(0, 2);
    return last.length === 2 && s.record_audio && now !== "off" && closed !== now && last.every(({ mic }) => mic.device === now && mic.heard && mic.loudest_db != null && mic.loudest_db < FAINT);
  };
  return { silent, faint, start, again: listenTo, level, stop, width, line };
})();
if (typeof module !== "undefined") module.exports = MicCheck;
