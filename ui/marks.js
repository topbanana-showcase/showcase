"use strict";
// The app's own drawings: the marks for what happened in a game, the rank
// cards and the sign in the corner. All made for this app, nothing from the game.
const Marks = (() => {
  // What happened, one sign each, 24 x 24. Picked by the owner on December 23.
  const SKULL = "M12 1.5C6.3 1.5 2.5 5.3 2.5 10.3c0 2.8 1.2 5 3.2 6.4V20c0 1.4 1 2.5 2.4 2.5h7.8c1.4 0 2.4-1.1 2.4-2.5v-3.3c2-1.4 3.2-3.6 3.2-6.4 0-5-3.8-8.8-9.5-8.8zM5.5 11a2.5 2.5 0 1 0 5 0a2.5 2.5 0 1 0 -5 0zM13.5 11a2.5 2.5 0 1 0 5 0a2.5 2.5 0 1 0 -5 0zM12 14.2l-1.3 2.6h2.6z";
  const skull = (x, y, k) => `<path transform="translate(${x} ${y}) scale(${k})" fill-rule="evenodd" d="${SKULL}"/>`;
  const DRAW = {
    elim: '<path fill-rule="evenodd" d="M3 12a9 9 0 1 0 18 0a9 9 0 1 0 -18 0zM5.8 12a6.2 6.2 0 1 0 12.4 0a6.2 6.2 0 1 0 -12.4 0z"/><path fill-rule="evenodd" d="M10.7 0h2.6v6h-2.6zM10.7 18h2.6v6h-2.6zM0 10.7h6v2.6H0zM18 10.7h6v2.6h-6zM9.9 12a2.1 2.1 0 1 0 4.2 0a2.1 2.1 0 1 0 -4.2 0z"/>',
    death: '<path fill-rule="evenodd" d="M2.5 3h6.3L12 8.2 15.2 3h6.3l-6 9 6 9h-6.3L12 15.8 8.8 21H2.5l6-9z"/>',
    assist: '<path fill-rule="evenodd" d="M4 6.8a4 4 0 1 0 8 0a4 4 0 1 0 -8 0zM1 21v-3.2c0-3.3 2.6-5.3 7-5.3s7 2 7 5.3V21z"/><path fill-rule="evenodd" d="M15.2 10.6a4 4 0 0 0 0-7.6 6.2 6.2 0 0 1 0 7.6zM17.2 21H23v-3.2c0-2.8-1.9-4.7-5.2-5.2-.4 0-.8 0-1.2 0 .8 1.4.6 3 .6 5.2z"/>',
    revive: '<path fill-rule="evenodd" d="M12 22C4.5 16.8 1.5 13 1.5 8.7 1.5 5.2 4.1 2.7 7.3 2.7c1.9 0 3.6.9 4.7 2.4 1.1-1.5 2.8-2.4 4.7-2.4 3.2 0 5.8 2.5 5.8 6 0 4.3-3 8.1-10.5 13.3zM10.6 7h2.8v2.9h2.9v2.8h-2.9v2.9h-2.8v-2.9H7.7V9.9h2.9z"/>',
    // Someone got you up: the heart inside a badge. A teammate got another up: only its outline.
    revived: '<path fill-rule="evenodd" d="M1.2 12a10.8 10.8 0 1 0 21.6 0a10.8 10.8 0 1 0 -21.6 0zM12 19C7 15.500 4.800 12.900 4.800 9.900 4.800 7.500 6.600 5.800 8.800 5.800c1.300 0 2.400.6 3.200 1.600.8-1 1.900-1.600 3.200-1.600 2.200 0 4 1.700 4 4.100 0 3-2.200 5.600-7.200 9.100z"/>',
    materevive: '<path fill-rule="evenodd" d="M12 22C4.500 16.800 1.500 13 1.500 8.700 1.500 5.200 4.100 2.700 7.300 2.700c1.900 0 3.600.9 4.700 2.400 1.100-1.500 2.800-2.400 4.700-2.400 3.200 0 5.800 2.500 5.800 6 0 4.300-3 8.100-10.500 13.300zM12 18.500c5.500-4 7.700-6.900 7.700-9.800 0-1.900-1.300-3.200-3-3.200-1.500 0-2.700.9-3.600 2.700h-2.200C10 6.400 8.800 5.500 7.300 5.500c-1.700 0-3 1.300-3 3.200 0 2.900 2.200 5.800 7.700 9.800z"/>',
    vault_opened: '<path fill-rule="evenodd" d="M2 9.5h20V20a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2zM9.5 13v5h5v-5z"/><path fill-rule="evenodd" d="M3.5 8L6 2.5h12L20.5 8h-3L16 5.2H8L6.5 8z"/>',
    cashout_started: '<path fill-rule="evenodd" d="M5 1.5h14v14l3 3v4H2v-4l3-3zM8 4.5v7h8v-7z"/><path fill-rule="evenodd" d="M11 5.3h2v5.4h-2z"/>',
    cashout_stolen: '<path fill-rule="evenodd" d="M12 8.5c3.5-2.5 7.5-3.2 11-1.5.3 6-2 11-6 11-2.3 0-3.5-1.8-5-1.8S9.3 18 7 18c-4 0-6.3-5-6-11 3.5-1.7 7.5-1 11 1.5zM4.5 10.5c.6 2.3 2 3.5 5.3 3.3-.4-2.3-2.3-3.5-5.3-3.3zM19.5 10.5c-.6 2.3-2 3.5-5.3 3.3.4-2.3 2.3-3.5 5.3-3.3z"/>',
    cashout_complete: '<path fill-rule="evenodd" d="M8 1h8l-2 4.500c4.500 1.800 8 6.300 8 11 0 4-2.500 6.500-6.500 6.500h-7C4.500 23 2 20.500 2 16.500c0-4.700 3.500-9.200 8-11zM12.17 10.44h1.63v1.29h2.24v1.81h-4.04v1.12h4.21v4.73H13.81V20.76h-1.63v-1.38H9.68v-1.81h4.64V16.46H10.11V11.73h2.06z"/>',
    cashout_defended: '<path fill-rule="evenodd" d="M12 1l9.5 3.2V11c0 5.800-3.700 9.800-9.500 12.200C6.200 20.800 2.500 16.800 2.500 11V4.200zM10.700 16.800l6.600-7.300-2.200-2-4.500 5-1.900-1.900-2.100 2.100z"/>',
    wipe: skull(-1, 0, .56) + skull(11.5, 0, .56) + skull(5.3, 11, .56),
    bookmark: '<path d="M6 2h12v20l-6-5-6 5z"/>',
  };
  const mark = (kind, color = "#e9e7ec") => (DRAW[kind] ? `<svg class="tp-m" viewBox="-1 0 26 24" width="26" height="24" fill="currentColor" style="color:${color}" aria-hidden="true"><g transform="translate(1.7) skewX(-8)">${DRAW[kind]}</g></svg>` : "");

  // A mark as a mask, for the small symbols that take the colour of their text.
  const uri = (kind) => `url("data:image/svg+xml,${encodeURIComponent(mark(kind, "#fff").replace("<svg ", '<svg xmlns="http://www.w3.org/2000/svg" '))}")`;
  // What an item of the feed is: its mark, whose colour, and whether it stands
  // above the line (you did it) or under it (it was done to you).
  // Its colour is the enemy's it was with; with two teams that says nothing, so
  // there it is the one's who got it: blue your team, red theirs.
  const two = () => typeof duel === "function" && duel();
  function what(it) {
    const w = seen(it);
    if (w && two() && ["elim", "death", "assist", "wipe"].includes(w.k)) w.team = w.up ? "blue" : "red";
    return w;
  }
  function seen(it) {
    if (it.type === "mine") {
      if (it.status === "inferred") return null;
      if (it.kind === "assist") return { k: "assist", team: assistKill(it, it.match)?.victim_team, up: true };
      return { k: it.kind, team: it.kind === "revive" ? "blue" : it.kind === "bookmark" ? "gold" : it.team, up: it.kind !== "death" };
    }
    if (it.type === "kill") {
      const k = it.k;
      if (k.revive) { const side = reviveSide(k, it.match); return { k: { you: "revive", me: "revived", mate: "materevive" }[side], team: side === "me" ? "me" : "blue", up: side !== "me", mate: side === "mate" }; }
      return k.victim_team === "blue" ? { k: "death", team: k.killer_team, up: false, mate: true } : { k: "elim", team: k.victim_team, up: true, mate: true };
    }
    if (it.type === "cash") return { k: it.o.kind, team: it.o.team, up: it.o.team === "blue" };
    return it.le.kind === "wipe" ? { k: "wipe", team: it.le.team, up: it.le.team !== "blue" } : null;
  }
  const color = (team) => (team === "gold" ? "var(--gold)" : team === "me" ? "var(--got-up)" : team ? teamRgb(team) : "#b9b4c0");
  const icon = (it) => { const w = what(it); return w ? mark(w.k, color(w.team)) : `<span class="tp-dot"></span>`; };

  // A rank: a small card in its metal, one step for each division climbed.
  const METAL = { Bronze: ["#f0b98d", "#8f4f27"], Silver: ["#f3f6fa", "#7f8a9a"], Gold: ["#ffe28a", "#b97b08"], Platinum: ["#c9fff6", "#2f8f8a"], Diamond: ["#d5e4ff", "#3f63c9"] };
  const metal = (name) => METAL[name.split(" ")[0]];
  function rank(name) {
    const [tier, div] = name.split(" "), [a, b] = METAL[tier], n = 5 - Number(div);
    const steps = [0, 1, 2, 3].map((i) => { const x = 17 + i * 8.6, h = 10 + i * 6.5, k = h * .24; return `<path d="M${x + k} ${47 - h}h6l${-k} ${h}h-6z" fill="${i < n ? a : "#4a4453"}"/>`; }).join("");
    return "data:image/svg+xml," + encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop stop-color="${a}"/><stop offset=".35" stop-color="${b}"/><stop offset=".55" stop-color="${a}"/><stop offset="1" stop-color="${b}"/></linearGradient></defs><g transform="rotate(-4 32 32)"><rect x="7" y="3" width="50" height="58" rx="8" fill="url(#g)"/><rect x="11" y="7" width="42" height="50" rx="5" fill="#17141b"/>${steps}</g></svg>`).replace(/'/g, "%27");
  }

  if (typeof document !== "undefined") for (const k of ["elim", "death"]) document.documentElement.style.setProperty(`--ic-${k}`, uri(k));
  // The shortcut that starts the game, as it looks on the desktop.
  const LOGO = '<path d="M15.00 10.07A1.20 1.20 0 0 1 16.80 9.03L23.64 12.94A1.20 1.20 0 0 1 24.20 14.29L17.36 40.06A1.20 1.20 0 0 1 15.00 39.75Z" fill="#807a8c"/><path d="M28.38 17.38A1.20 1.20 0 0 1 30.14 16.65L37.53 20.88A1.20 1.20 0 0 1 38.10 22.23L31.78 46.00A1.20 1.20 0 0 1 31.22 46.73L21.18 52.47A1.20 1.20 0 0 1 19.42 51.12Z" fill="#ffffff"/><path d="M42.27 25.32A1.20 1.20 0 0 1 44.03 24.59L55.18 30.96A1.20 1.20 0 0 1 55.18 33.04L40.04 41.69A1.20 1.20 0 0 1 38.28 40.34Z" fill="#f5c33b"/>';
  const shortcut = (name = "Showcase + THE FINALS") => `<span class="lnk" role="img" aria-label="The ${name} icon on your desktop"><svg viewBox="0 0 64 64" aria-hidden="true"><rect width="64" height="64" rx="13" fill="#1d1a22"/>${LOGO}</svg><b>${name}</b></span>`;
  return { DRAW, mark, icon, what, color, rank, metal, shortcut };
})();
if (typeof module !== "undefined") module.exports = { Marks };
