"use strict";
// The Progress page: your rank, and below it the three numbers that say how you play,
// each with whether it got better. All of it on one screen. What else there is
// has three pages, each with one line below. A click on a stat opens its large graph, by night or by game; a click on a
// dot opens what it stands for, a night or a game. The numbers are Stats' (stats.js), the drawing is Plot's (plot.js).
const Progress = (() => {
  const { LIST, plural, fixed } = Stats, KEYS = Object.keys(LIST).filter((k) => !LIST[k].within); // each has a large graph of its own
  const MAIN = ["kd", "kills", "deaths"]; // the ones on the page itself
  const ROUNDS = ["Round 1", "Round 2", "Final"], day = (ms) => new Date(ms - 6 * 36e5).toLocaleDateString("en-US", { month: "short", day: "numeric" });
  let by = "night";
  const reading = (m) => Stats.all(m).filter((g) => g.reading).length;
  const mapOf = (g) => esc(g.map || "Unknown map"), report = (id) => "#/game/" + encodeURIComponent(id);
  const per = (m) => (m.cup ? "per round" : "per game");
  const unit = (key, m) => (key === "kd" ? "" : ` ${per(m)}`);
  const ranked = (m) => !m.bots && m.has({ tournament: true, mode: "Ranked" });

  // ------------------------------------------------------- one point: what the mouse says
  // How far a game went. An end nobody saw is no way out.
  const went = (g) => (g.won ? "Won" : !g.tournament ? (g.won === false ? "Lost" : "") : Stats.ended(g) ? `Out in ${g.rounds.length === 3 ? "the final" : `round ${g.rounds.length}`}` : `Got to ${g.rounds.length === 3 ? "the final" : `round ${g.rounds.length}`}`);
  // What the number is made of: "18 elims, 13 deaths".
  const made = (key, x) => (key === "kd" ? `${plural(x.top, "elim")}, ${plural(x.under, "death")}` : plural(x.top, LIST[key].one));
  // What of these games isn't in the number, and why: its place in the line stays, but never as a
  // value. All of it: a hollow dot. Some of it: a half full one.
  const outOf = (key, games) => leftOut(games);
  const count = (l) => (l.length === 1 && !l[0].g.tournament ? "1 game" : plural(l.length, "round"));
  const whyOut = (l) => l.slice(0, 3).map(({ g, i, why }) => `<small>${mapOf(g)}${g.tournament ? `, ${i === 2 ? "the final" : `round ${i + 1}`}` : ""}: ${WHY[why]}</small>`).join("") + (l.length > 3 ? `<small>and ${plural(l.length - 3, "more round")}</small>` : "");
  // Counted, but it might be off: a "?" beside the number. The mouse says which round, and why.
  const ask = (games) => (mayBeOff(games).length ? "<sup>?</sup>" : ""), askTip = (games) => { const l = mayBeOff(games); return l.length ? `<em>${count(l)} might be off</em>${whyOut(l)}` : ""; };
  const marks = (x, l, games) => (!l.length ? (x.v != null && mayBeOff(games).length ? { said: `${count(mayBeOff(games))} might be off` } : {}) : x.v == null ? { v: null, out: true, said: "not counted", l: "Not counted" } : { part: true, said: `${count(l)} not counted` });
  const outTip = (x, l) => (l.length ? `<em>${x.v == null ? "Not counted" : `${count(l)} not counted`}</em>${whyOut(l)}` : "");
  function nightPts(key, v) {
    return v.nights.map((n) => ({ n, x: Stats.measure(key, n.games), o: outOf(key, n.games) })).filter(({ x, o }) => x.v != null || o.length).map(({ n, x, o }, i, l) => ({ v: x.v, x: n.title, l: x.v != null && (l.length <= 14 || i === l.length - 1) ? fixed(key, x.v) + ask(n.games) : "", hot: n === v.last,
      tip: `${x.v == null ? "" : `<b>${fixed(key, x.v)}</b><br>`}${n.title}, ${plural(n.games.length, "game")}${x.v != null && made(key, x) ? `<br>${made(key, x)}` : ""}${outTip(x, o)}${x.v != null ? askTip(n.games) : ""}`, go: `#/progress/${key}/${n.key}`, ...marks(x, o, n.games) }));
  }
  // A night's name stands under its last game: the last dot is the newest one, and says when.
  // One night alone: only its games, each with its number.
  function gamePts(key, v) {
    const l = (v.picked ? [v.last] : v.nights).flatMap((n) => n.games.map((g) => ({ n, g, x: Stats.measure(key, [g]), o: outOf(key, [g]) }))).filter(({ x, o }) => x.v != null || o.length);
    return l.map(({ n, g, x, o }, i) => {
      if (x.v == null) return { x: l[i + 1]?.n === n ? "" : n.title, hot: n === v.last, tip: `${mapOf(g)}, ${day(g.started_ms)}${outTip(x, o)}`, go: report(g.id), ...marks(x, o, [g]) };
      const part = x.n < g.rounds.length ? ` in ${x.n} of ${g.rounds.length} rounds` : "";
      return { v: x.v, l: v.picked && l.length <= 14 ? fixed(key, x.v) + ask([g]) : "", x: v.picked ? (l.length <= 8 ? mapOf(g) : "") : l[i + 1]?.n === n ? "" : n.title, hot: n === v.last, tip: `<b>${fixed(key, x.v)}</b><br>${mapOf(g)}, ${day(g.started_ms)}<br>${[went(g), made(key, x) + part].filter(Boolean).join(", ")}${outTip(x, o)}${askTip([g])}`, go: report(g.id), ...marks(x, o, [g]) };
    });
  }
  // The scale starts at nothing, or at half of the lowest one where that would
  // press the line flat. One game far above all others doesn't do that either.
  function scale(key, pts, was) {
    const vs = pts.map((p) => p.v).filter((x) => x != null), mid = [...vs].sort((a, b) => a - b)[Math.floor(vs.length * 0.9)] ?? 1; if (!vs.length) vs.push(1); const top = Math.max(0.5, was || 0, Math.min(Math.max(...vs), mid * 1.6)), least = Math.min(...vs, was ?? Infinity), low = least > top * 0.4 ? least * 0.5 : 0;
    const step = [0.5, 1, 2, 4, 5, 10, 20].find((s) => (top - low) / s <= 4.5) || 50, min = Math.floor(low / step) * step, max = Math.ceil((top * 1.04) / step) * step, ticks = []; for (let y = min; y <= max; y += step) ticks.push({ y, l: step < 1 ? y.toFixed(1) : String(y) });
    for (const p of pts) if (p.v > max) p.l = `▲ ${fixed(key, p.v)}`;
    return { min, max, ticks };
  }
  // A whole line has the colour of its last night: green for better, red for worse. For
  // deaths going down is better.
  function graph(key, v, big) {
    const few = v.nights.length < 2, byGame = few || v.picked || (big && by === "game"), pts = byGame ? gamePts(key, v) : nightPts(key, v);
    if (!pts.length) return `<p class="pg-no">Not enough to go on yet.</p>`;
    const tone = { 1: "good", "-1": "bad" }[v.dir] || "same";
    const before = v.was.v != null && v.nights.length > 1 ? v.was.v : null, s = scale(key, pts, before), name = `${LIST[key].name}, ${byGame ? "game by game" : "night by night"}`;
    if (!big) { pts.forEach((p) => (p.l = "")); const x = pts.map((p) => p.x); pts.forEach((p, i) => { if (i && x.slice(i + 1).some(Boolean)) p.x = ""; });
      // The latest one that isn't counted, or not all of it, says so under it.
      const m = pts.findLast((p) => p.said); if (m) m.x = m.x ? `${m.x}, ${m.said}` : m.said[0].toUpperCase() + m.said.slice(1);
      const vs = pts.map((p) => p.v).filter((x) => x != null); if (!vs.length) vs.push(1); const top = Math.max(...vs), low = Math.min(...vs); const o = (low === top ? { min: top - 1, max: top + 1 } : { min: low > top * 0.4 ? low * 0.6 : 0, max: top }); return Plot.html(pts, { name, tone, ...o, mean: before != null ? { y: before, l: "" } : null }); }
    return Plot.html(pts, { name, big: true, tone, ...s, mean: before != null ? { y: before, l: `Before<b>${fixed(key, before)}</b>` } : null });
  }
  const NO_SCORE = "The game shows your score at the very end. If you leave before that, Showcase can't read it";
  function rankGraph(r, big) {
    const at = (p) => p.at, vs = r.pts.map(at).filter((v) => v != null), lo = Math.min(...vs), hi = Math.max(...vs), pad = Math.max(200, (hi - lo) * 0.08), min = Math.max(0, lo - pad), max = Math.max(hi, r.next ? r.now + r.next.away : 0) + pad;
    const ticks = []; for (let y = Math.ceil(min / DIV) * DIV; y <= Math.min(max, 19 * DIV); y += DIV) ticks.push({ y, l: rankAt(y).name });
    const have = new Set(Stats.all().map((g) => g.id));
    const pts = r.pts.map((p, i) => { const was = r.pts[i - 1]?.v, d = p.points ?? (p.v != null && was != null ? p.v - was : null); return { v: at(p), out: at(p) == null, x: r.pts[i + 1]?.night === p.night ? "" : p.night.title, hot: p.night === r.last, l: i === r.pts.length - 1 && p.v != null ? fmt(p.v) : "",
      tip: `<b>${at(p) == null ? "Score not read" : fmt(at(p))}</b>${at(p) == null ? "" : ` ${rankAt(at(p)).name}`}<br>${mapOf(p.e)}, ${day(p.e.started_ms)}${d == null ? "" : `<br>${signed(d)} RS`}${p.v != null ? "" : `<small>${p.next != null ? "From the start of your next ranked game" : NO_SCORE}</small>`}`, go: have.has(p.e.id) ? report(p.e.id) : "" }; });
    return Plot.html(pts, { name: "Rank score, game by game", tone: "gold", big, room: 7, min, max, ticks });
  }

  // ------------------------------------------------------- the words beside a number
  const SIGN = { 1: "▲", "-1": "▼", 0: "" };
  const before = (key, v) => (v.nights.length > 1 && v.was.v != null ? `${fixed(key, v.was.v)} before` : "");
  // The same answer everywhere: a large word, and small below it what it is compared with.
  const says = (dir, up, word, small) => `<p class="pg-says"><b class="${dir > 0 ? "better" : dir < 0 ? "worse" : ""}">${up ? `<i aria-hidden="true">${SIGN[up]}</i> ` : ""}${word}</b>${small}</p>`;
  const rankHead = (r) => { const d = r.gain == null ? 0 : Math.sign(r.gain); return `<div class="pg-rank"><img src="${r.icon}" alt=""><strong>${r.name}</strong><p>${r.next ? `<b>${fmt(r.next.away)} RS</b> to ${r.next.name}` : `<b>${fmt(r.now)} RS</b>`}</p></div>${r.gain != null ? says(d, d, `${signed(r.gain)} RS`, `${r.last.at}, ${plural(r.played, "game")}`) : says(0, 0, `${fmt(r.now)} RS`, r.old ? `last read ${r.old.at}` : "now")}`; };
  const verdict = (key, v, few) => says(v.dir, v.up, v.word === few ? "" : v.word, before(key, v));

  // ------------------------------------------------------- dying first
  // The times you fell before anyone else of your team and it cost them
  // (firstdown.rs), newest first, over all the nights looked at.
  const firsts = (m) => Stats.nights(Stats.games(m)).flatMap((n) => n.games).flatMap((g) => g.rounds.flatMap((r, i) => (r?.first?.times || []).map((d) => ({ ...d, g, i, from: r.first.from_ms })))).reverse();
  const whatThen = (d) => (d.again_ms != null ? `Back up, down again ${plural(Math.max(1, Math.round(d.again_ms / 1000)), "second")} later` : d.wiped_ms != null ? "Then the whole team went down" : d.mate_ms != null ? (d.revived_ms != null ? "A teammate fell too, then you were back up" : "Then a teammate went down too") : "A teammate got you back up");
  const timeOf = (d) => `<a href="${report(d.g.id)}" data-game="${esc(d.g.id)}" data-at="${d.at_ms}"><b>${whatThen(d)}</b><span>${mapOf(d.g)}, ${day(d.g.started_ms)}${d.g.tournament ? `, ${(ROUNDS[d.i] || `Round ${d.i + 1}`).toLowerCase()}` : ""}, ${clock(d.at_ms - d.from)}</span></a>`;

  // ------------------------------------------------------- the cashouts your team had
  function stolen({ lost }) {
    const n = lost.length, all = `${n} ${n === 1 ? "was" : "were"} stolen`, sure = lost.filter(Boolean), you = sure.every((x) => x.of === 2) ? "both of you" : "all of you";
    if (!n) return "None were stolen.";
    const how = [[(x) => x.down === x.of, `with ${you} down`], [(x) => x.down > 0 && x.down < x.of, "with somebody down"], [(x) => !x.down, `with ${you} up`]].map(([f, w]) => [sure.filter(f).length, w]).filter(([k]) => k);
    if (!how.length) return `${all}.`;
    if (how[0][0] === n) return `${all}, ${n === 1 ? "" : n === 2 ? "both " : `all ${n} `}${how[0][1]}.`;
    return `${all}: ${how.map((x) => x.join(" ")).join(", ")}${sure.length < n ? `, ${n - sure.length} not sure` : ""}.`;
  }

  // ------------------------------------------------------- what you play with
  // The names of the game, as they stand on screen: Q and the gadgets around the
  // weapon. A page of its own.
  const others4 = (u) => [u.items[0], ...u.items.slice(2)].map(esc).join(", ");
  // The others are said to be left out right there: next to all your elims, 7 rounds look like a mistake.
  const usualIn = (a) => `In ${a.sets[0].n} of ${a.left ? `the ${plural(a.known, "round")} we could read` : plural(a.known, "round")}`;
  const MOST = 8;
  const rest2 = (a) => (a.sets.length < 2 ? "" : `<h3 class="also">You also played</h3>${a.sets.slice(1, 5).map((w) => `<p><b>${esc(w.items[1])}</b> ${others4(w)}, ${plural(w.n, "round")}${w.kd == null ? "" : `, K/D <b>${w.kd.toFixed(2)}</b>`}</p>`).join("")}`);
  function armsPage(a) {
    const u = a.sets[0], top = a.by[0]?.n || 1, more = a.by.slice(MOST), rest = a.sets.slice(MOST);
    const head = `<div class="pg-head"><strong>${esc(u.items[1])}</strong><p><b>Your most used loadout</b>with ${others4(u)}</p><p><b>${usualIn(a)}</b>since ${a.since}</p></div>`;
    const table = `<section class="pg-more"><h3>Your loadouts</h3><table><thead><tr><th><span class="sr">Loadout</span></th><th>Rounds</th><th>Elims per round</th><th>K/D</th></tr></thead><tbody>${a.sets.slice(0, MOST).map((w) => `<tr><th><b>${esc(w.items[1])}</b><span>${others4(w)}</span></th><td>${w.n}</td>${w.kd == null ? `<td colspan="2" class="soft">Not enough games yet</td>` : `<td>${w.kills.toFixed(1)}</td><td>${w.kd.toFixed(2)}</td>`}</tr>`).join("")}</tbody></table>${rest.length ? `<p>And ${rest.length} more in ${plural(rest.reduce((n, w) => n + w.n, 0), "round")}</p>` : ""}</section>`;
    const made = a.by.length ? `<section class="pg-more"><h3>Elims by weapon</h3>${a.by.slice(0, MOST).map((x) => `<div class="pg-bar"><span>${esc(x.name)}</span><u style="--p:${(x.n / top) * 100}%"></u><b>${x.n}</b></div>`).join("")}${more.length ? `<p>And ${more.map((x) => `${esc(x.name)} ${x.n}`).join(", ")}</p>` : ""}</section>` : "";
    const left = [a.left && `${plural(a.left, "round")} left out because the loadout is unknown or changed during the round.`, a.unread && `${plural(a.unread, "elim")} left out because the weapon is unknown.`].filter(Boolean);
    const share = a.by.length ? `<div class="pg-head"><strong>${esc(a.by[0].name)}</strong><p><b>${a.by[0].n} of your ${a.elims} elims</b>since ${a.from}</p></div>` : head;
    const usual = a.by.length ? `<section class="pg-more"><h3>Your usual loadout</h3><p class="pg-kit">${[u.items[1], u.items[0], ...u.items.slice(2)].map((x) => `<span>${esc(x)}</span>`).join("")}</p><p>${usualIn(a)}${u.kd == null ? "" : `: <b>${u.kills.toFixed(1)}</b> elims per round, K/D <b>${u.kd.toFixed(2)}</b>`}</p>${rest2(a)}</section>` : table;
    return `<section class="pg-one pg-with">${share}<div class="pg-below">${made}${usual}</div><div class="pg-foot">${left.map((x) => `<p>${x}</p>`).join("")}</div></section>`;
  }

  // ------------------------------------------------------- all of it
  const stat = (key, m, few) => { const v = Stats.look(key, m); return `<a class="pg-stat" href="#/progress/${key}"><h3>${LIST[key].name}${key !== "kd" ? `<small>${per(m)}</small>` : ""}</h3><div class="pg-now"><strong>${v.now.v == null ? "–" : fixed(key, v.now.v)}</strong>${verdict(key, v, few)}</div>${graph(key, v)}</a>`; };
  // ------------------------------------------------------- how far you get
  // Drawn as the bracket it is: eight teams, two matches of four, one of four, the final. Half
  // of a match goes on. Your team's place in it has how many of your tournaments got there.
  const PLACES = ["Round 1", "Round 2", "The final"], TEAMS = { "Quick Cash": 3, "Team Deathmatch": 2 }; // a mode of one match: the teams in it
  const cupWord = (m) => (m.cup ? "tournament" : "game");
  function ends(r) {
    const top = Math.max(...r.out), l = r.out.flatMap((n, i) => (n === top ? [i] : []));
    return r.out.length > 1 && r.n >= 3 && top && l.length === 1 ? l[0] : null; // of fewer it says nothing
  }
  const endLine = (i) => (i == null ? "" : `You get knocked out most in ${PLACES[i].replace(/^The/, "the")}`);
  // Where every team stands, from the top: in the first column yours takes the room of three.
  // From there on each stands between the two before it. [middle, height], in parts of 100.
  function places(first, cols) {
    const MINE = 2.5, GAP = 0.36, BREAK = 1, h = Array.from({ length: first }, (_, i) => (i ? 1 : MINE)), l = []; let y = 0;
    h.forEach((n, i) => { y += i ? GAP + (i === 4 ? BREAK : 0) : 0; l.push([y + n / 2, n]); y += n; });
    const out = [l]; while (out.length < cols) { const p = out.at(-1), next = []; for (let i = 0; i < p.length; i += 2) next.push([p[i + 1] ? (p[i][0] + p[i + 1][0]) / 2 : p[i][0], i ? 1 : MINE]); out.push(first === 8 ? next : [[y / 2, MINE]]); }
    return out.map((c) => c.map(([m, n]) => [(m / y) * 100, (n / y) * 100]));
  }
  function bracket(m, r) {
    const most = ends(r), last = r.at.length - 1, teams = m.cup ? 8 : TEAMS[m.name.replace(" (Private)", "")] || 1, cols = places(teams, last + 1), W = m.cup ? 19 : 30, G = m.cup ? 8 : 12, x = (i) => i * (W + G);
    const heads = m.cup ? ["Round 1", "Round 2", "Final", "Won"] : [m.name, "Won"], says = (i) => (i === last ? (r.at[i] === 1 ? "win" : "wins") : i ? "got here" : m.cup ? "started" : "played");
    const line = (d, c = "") => `<path class="${c}" d="${d}"/>`, p = (n) => n.toFixed(2);
    // The teams of a match meet in one line, and from it a line goes to each place in the next.
    const wires = cols.slice(0, -1).flatMap((c, i) => { const from = x(i) + W, mid = from + G / 2, to = x(i + 1), size = i === 0 && teams === 8 ? 4 : c.length, out = [];
      for (let k = 0; k < c.length; k += size) { const g = c.slice(k, k + size); out.push(line(g.map(([y]) => `M${p(from)} ${p(y)}H${p(mid)}`).join("") + `M${p(mid)} ${p(g[0][0])}V${p(g.at(-1)[0])}`)); }
      return [...out, line(cols[i + 1].map(([y]) => `M${p(mid)} ${p(y)}H${p(to)}`).join(""))]; });
    const mine = cols.slice(0, -1).flatMap((c, i) => (r.at[i + 1] ? [line(`M${p(x(i) + W)} ${p(c[0][0])}H${p(x(i) + W + G / 2)}V${p(cols[i + 1][0][0])}H${p(x(i + 1))}`, i + 1 === last ? "you won" : "you")] : []));
    const col = (c, i) => `<div class="bk-c ${i === last && r.at[i] ? "won" : ""} ${most === i ? "most" : ""}"><h3>${heads[i]}</h3><p>${i === last || !r.at[i] ? "" : m.cup ? `${r.out[i]} ended here` : `${r.out[i]} lost`}</p><div>${c.map(([y, h], k) => `<i class="${k ? "" : r.at[i] ? "you" : "you none"}" style="top:${p(y - h / 2)}%;height:${p(h)}%"></i>`).join("")}<p style="top:${p(c[0][0])}%"><b>${r.at[i]}</b> ${says(i)}</p></div></div>`;
    return `<div class="bk ${m.cup ? "" : "one"}">${cols.map(col).join("")}<svg viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">${wires.join("")}${mine.join("")}</svg></div>`;
  }
  function farPage(m) {
    const r = Stats.road(m), most = ends(r), v = m.cup ? Stats.look("rounds", m) : null, won = r.at.at(-1), f = m.cup ? Stats.far(m) : null, side = f?.side == null ? "" : { 1: "Further than most teams", "-1": "Not as far as most teams", 0: "About as far as most teams" }[f.side], word = cupWord(m);
    // Nothing won yet: as far as you got is the large word.
    const best = r.at.findLastIndex((n) => n), head = won || !m.cup ? [won, won === 1 ? "Win" : "Wins", `in ${plural(r.n, word)} since ${r.since}`] : [["Round 1", "Round 2", "Final"][best], "Your best yet", `in ${plural(r.n, word)} since ${r.since}`];
    return `<section class="pg-one pg-far"><div class="pg-head"><strong>${head[0]}</strong>${says(0, 0, head[1], head[2])}${most == null ? "" : `<p><b>${endLine(most)}</b>${r.out[most]} of ${plural(r.n, word)}${side ? `. ${side}.` : ""}</p>`}${!v?.word || v.thin || v.nights.length < 2 || v.was.v == null ? "" : `<p><b>${v.now.v.toFixed(1)} rounds per tournament</b>${v.last.at}, ${v.was.v.toFixed(1)} before</p>`}</div>
      ${bracket(m, r)}${r.left ? `<div class="pg-foot"><p>${plural(r.left, `more ${word}`)} not counted: we don't know how ${r.left === 1 ? "it" : "they"} ended.</p></div>` : ""}</section>${keptBox(m)}`;
  }
  // One mark for each, the good ones first.
  const pips = (ok, of) => `<div class="pg-pips" role="img" aria-label="${ok} of ${of}">${Array.from({ length: of }, (_, i) => `<i class="${i < ok ? "on" : ""}"></i>`).join("")}</div>`;
  const pipBox = (title, ok, of, was, more) => `<section class="pg-more pg-pip"><h3>${title}</h3><p class="pg-many"><strong>${ok}</strong> of the last ${of}${was == null ? "" : `<span>${was} of the ${of} before</span>`}</p>${pips(ok, of)}<p>${more}</p></section>`;
  const keptBox = (m) => { const c = Stats.cashouts(m); return c ? `<div class="pg-below">${pipBox("Cashouts you kept", c.kept, c.of, c.was, stolen(c))}</div>` : ""; };

  // ------------------------------------------------------- your team
  const SHOWN = 6;
  function teamPage(m) {
    const u = Stats.upAgain(m), l = firsts(m), down = u && u.of - u.up;
    return `<div class="pg-grid alone two">${stat("assists", m)}${stat("revives", m)}</div>${u || l.length ? `<div class="pg-below">${u ? pipBox("One goes down, all get back up", u.up, u.of, u.was, down ? `The other ${plural(down, "time")} the whole team went down.` : "The whole team never went down.") : ""}${l.length ? `<section class="pg-more"><h3>You went down first<small>${plural(l.length, "time")}</small></h3><div class="pg-times">${l.slice(0, SHOWN).map(timeOf).join("")}</div></section>` : ""}</div>` : ""}`;
  }

  // The three pages behind this one, each with when it's there.
  const PAGES = [
    ["far", (m) => (m.cup ? "Tournament progression" : "How often you win"), (m) => !m.bots && !!Stats.road(m)],
    ["team", () => "Teamwork", (m) => ["assists", "revives"].some((k) => Stats.look(k, m)?.now.v != null)],
    ["weapons", () => "Weapons", (m) => !!Stats.arms(m)],
  ];
  const WITHIN = { assists: "team", revives: "team" }; // a stat's large graph belongs to one of them
  // All the pages, on each of them in the same place (the owner, 1 January: "the bar is always there").
  const bar = (m, at = "") => { const r = Stats.rank(), l = [["", "Overview"], ...(r && (at === "rank" || ranked(m)) ? [["rank", "Rank"]] : []), ...MAIN.map((k) => [k, LIST[k].name]), ...PAGES.filter(([, , has]) => has(m)).map(([k, t]) => [k, t(m)])]; return `<nav class="pg-tabs" aria-label="Progress">${l.map(([k, t]) => `<a class="tab ${k === at ? "active" : ""}" href="#/progress${k && "/" + k}"${k === at ? ` aria-current="page"` : ""}>${t}</a>`).join("")}</nav>`; };
  const line = (m, at) => `<div class="pg-line">${bar(m, at)}${at === "rank" ? "" : modeChips(m)}</div>`; // rank is only Ranked
  const chips = (list) => `<div class="chips" role="group">${list.map(([data, name, on]) => `<button class="chip ${on ? "active" : ""}" ${data} aria-pressed="${!!on}">${esc(name)}</button>`).join("")}</div>`;
  // Bot matches have a button of their own, apart from the modes: they are in none of them.
  function modeChips(m) {
    const l = Stats.modes(), b = Stats.bots(), of = (l) => chips(l.map((x) => [`data-m="${esc(x.name)}"`, x.name, x.name === m.name]));
    return b && l.length ? `<div class="pg-modes">${of(l)}${of([b])}</div>` : l.length > 1 ? of(l) : "";
  }

  // What the "Work on" card stood on, on the page of its stat: how many a round when you get through, and when you go out.
  const splitLine = (f) => (f ? `${f.key === "empty" ? LIST.empty.name : LIST[f.key].name} per round: <b>${f.through.toFixed(1)}</b> when you got through, <b>${f.out.toFixed(1)}</b> when you went out.` : "");
  // more, fewer than the usual player, on the same scoreboard
  const SAY = { kills: ["You get more than the average player.", "You get fewer than the average player."], deaths: ["You die more than the average player.", "You die less than the average player."], assists: ["You help out more than the average player.", "You help out less than the average player."], revives: ["You revive more than the average player.", "You revive less than the average player."] };
  // Too few games for any of them: said once at the top, not on every card.
  function tooFew(m) { const [a, ...l] = MAIN.map((k) => Stats.look(k, m)); return a.thin && a.now.v != null && l.every((v) => v.thin && v.word === a.word) ? a.word : null; }
  // The rounds of the night that aren't in its numbers, and why (`left` from progress.rs; one never
  // recorded comes as nothing at all). And those that are, but might be off (`maybe`).
  const WHY = { gap: "part of its video is missing after your last look at the scoreboard", short: "too little of it was recorded", start: "its start wasn't recorded", end: "its end wasn't recorded", board: "the scoreboard says something else", none: "it wasn't recorded" };
  const leftOut = (list) => list.flatMap((g) => g.rounds.map((r, i) => ({ g, i, why: r ? r.left : "none" })).filter((x) => WHY[x.why]));
  const mayBeOff = (list) => list.flatMap((g) => g.rounds.map((r, i) => ({ g, i, why: r?.maybe, maybe: true })).filter((x) => WHY[x.why]));
  const nameOut = ({ g, i }) => `${g.tournament ? `${i === 2 ? "The final" : ROUNDS[i]} on ` : ""}${mapOf(g)}`;
  function outLine(list) {
    const out = leftOut(list), l = [...out, ...mayBeOff(list)]; if (!l.length) return "";
    if (l.length === 1) return `<a class="pg-out" href="${report(l[0].g.id)}" title="Open the game">${nameOut(l[0])} ${l[0].maybe ? "might be off" : "isn't counted"}: ${WHY[l[0].why]}.</a>`;
    return `<button class="pg-out" popovertarget="pg-out">${l.length} rounds ${!out.length ? "might be off" : out.length === l.length ? "aren't counted" : "aren't counted or might be off"}. <u>Which ones?</u></button><div id="pg-out" popover>${l.map((x) => `<a href="${report(x.g.id)}"><b>${nameOut(x)}</b>${WHY[x.why][0].toUpperCase() + WHY[x.why].slice(1)}</a>`).join("")}</div>`;
  }
  function overview(m) {
    const last = Stats.nights(Stats.games(m)).at(-1), few = m.bots ? null : tooFew(m), r = ranked(m) ? Stats.rank() : null, wait = reading(m), n = last.games.length;
    return `${line(m)}<div class="pg-top"><h1>${last.title}<small>${m.bots ? `${n} bot ${n === 1 ? "match" : "matches"}, not in your other numbers` : plural(n, "game")}${wait ? `, ${wait} more still waiting for ${wait === 1 ? "its" : "their"} stats` : ""}${few ? ", too few to compare" : ""}</small></h1>${outLine(last.games)}</div>
      <div class="pg-grid ${r ? "" : "alone"}">${r ? `<a class="pg-stat pg-climb" href="#/progress/rank"><div class="pg-top1">${rankHead(r)}</div>${rankGraph(r)}</a>` : ""}${MAIN.map((k) => stat(k, m, few)).join("")}</div>`;
  }
  function none() {
    if (!playedGames().length) return noGames("No games yet", "Your progress shows up here a few minutes after the game.");
    const [t, p] = reading() || reading({ bots: true }) ? ["Almost there", "Showcase is still getting the stats from your first games. Your progress shows up here when that's done."] : ["Nothing to show yet", "None of your games count here yet. The practice range doesn't count."];
    return `<div class="hm-none"><h1>${t}</h1><p>${p}</p></div>`;
  }

  // ------------------------------------------------------- one stat, large
  function one(key, m) {
    const r = Stats.rank(), top = line(m, WITHIN[key] || key);
    if (key === "rank") { const gone = r.pts.filter((p) => p.at == null).length; return `${top}<section class="pg-one"><div class="pg-top1">${rankHead(r)}</div>${rankGraph(r, true)}<div class="pg-foot"><p>Each dot is a ranked game. Click one to open it.${gone ? ` <i class="pg-dot out"></i>${plural(gone, "game")} whose score wasn't read. ${NO_SCORE}. The score fills in when you play your next ranked game.` : ""}</p></div></section>`; }
    if (key === "weapons") return top + armsPage(Stats.arms(m));
    if (key === "far") return top + farPage(m);
    if (key === "team") return top + teamPage(m);
    const v = Stats.look(key, m, nightAt()), many = v.nights.length > 1;
    return `${top}<section class="pg-one ${key}"><div class="pg-head"><strong>${v.now.v == null ? "–" : fixed(key, v.now.v)}</strong>${verdict(key, v)}<p><b>${v.last.title}</b>${plural(v.last.games.length, "game")}${unit(key, m) ? `, ${LIST[key].name.toLowerCase()}${unit(key, m)}` : ""}</p>${many ? `<p><b>Before</b>${plural(v.nights.slice(0, -1).flatMap((n) => n.games).length, "game")} since ${v.nights[0].date}</p>` : ""}${v.picked ? `<a class="gm-back pg-all" href="#/progress/${key}" title="Back to all nights (Esc)">All nights</a>` : many ? chips([[`data-by="night"`, "By night", by === "night"], [`data-by="game"`, "By game", by === "game"]]) : ""}</div>${graph(key, v, true)}<div class="pg-foot">${facts(key, v, m).map((x) => `<p>${x}</p>`).join("")}</div></section>`;
  }
  function facts(key, v, m) {
    const out = [], note = (pts) => { if (pts.some((p) => p.part)) out.push(`<i class="pg-dot part"></i>Some rounds don't count`); if (pts.some((p) => p.out)) out.push(`<i class="pg-dot out"></i>Not counted`); };
    if (v.picked) { if (v.now.v != null) out.push(`<b>${made(key, v.now)}</b>`); out.push("Each dot is a game. Click one to open it."); note(gamePts(key, v)); return out; }
    const least = 3, all = v.nights.map((n) => ({ n, x: Stats.measure(key, n.games) })), long = all.filter(({ x }) => x.n >= least), best = long.slice().sort((a, b) => (a.x.v - b.x.v) * (LIST[key].less ? 1 : -1))[0];
    if (best && v.nights.length > 2) out.push(`Best night: <b>${fixed(key, best.x.v)}</b> ${best.n.at}, ${plural(best.n.games.length, "game")}.${long.length < all.filter(({ x }) => x.n).length ? ` Nights with fewer than ${plural(least, m.cup ? "round" : "game")} don't count for this.` : ""}`);
    const f = m.cup ? Stats.focus(m) : null, o = !m.bots && Stats.others(m).find((x) => x.key === key && x.side != null);
    if (f?.key === key) out.push(splitLine(f));
    if (key === "deaths") { const e = Stats.measure("empty", v.nights.flatMap((n) => n.games)); if (e.n) out.push(`<b>${e.top}</b> of ${e.under} deaths came before you got an elim in that life.`); if (f?.key === "empty") out.push(splitLine(f)); }
    if (o) out.push(`When you last look at the scoreboard in a round, you have <b>${o.me.toFixed(1)}</b>, other players <b>${o.usual.toFixed(1)}</b>. ${o.more ? SAY[key][o.more > 0 ? 0 : 1] : "That's about even."}`);
    const l = v.nights.flatMap((n) => n.games), left = l.filter((g) => Stats.measure(key, [g]).v == null && !outOf(key, [g]).length).length, pts = by === "game" || v.nights.length < 2 ? gamePts(key, v) : nightPts(key, v);
    note(pts);
    if (left) out.push(`${plural(left, "game")} left out because the number might be wrong.`);
    return out;
  }

  // ------------------------------------------------------- on screen
  const here = () => location.hash.startsWith("#/progress"), keyAt = () => decodeURIComponent(location.hash.split("/")[2] || ""), nightAt = () => location.hash.split("/")[3] || "";
  // From one night to all of them: one step back where you came from there. From the overview it takes the night's place, so the next Back leads there.
  const allNights = (to) => (navigation.entries()[navigation.currentEntry.index - 1]?.url.endsWith(to) ? Back.up(to) : location.replace(to));
  // An address of a stat this mode doesn't have shows all of them.
  const open = (key, m) => (key === "rank" ? !!Stats.rank() : PAGES.some(([k]) => k === key) ? PAGES.find(([k]) => k === key)[2](m) : KEYS.includes(key)) && key;
  function page(key = "") {
    const m = Stats.picked();
    return `<div class="page pg">${!m ? none() : open(key, m) ? one(key, m) : overview(m)}</div>`;
  }
  let shown = "", came = "";
  function draw(first) {
    const key = keyAt(), html = page(key), el = $("#app");
    if (!first && html === shown) return;
    shown = html;
    if (first) setPage(html); else el.innerHTML = html;
    $$(".pt", el).forEach((p) => Plot.wire(p, (to) => (location.hash = to)));
    const all = $(".pg-all", el); if (all) all.onclick = (e) => { if (e.ctrlKey || e.shiftKey) return; e.preventDefault(); allNights(all.getAttribute("href")); };
    const again = (sel) => { const keys = !!document.activeElement?.matches(":focus-visible"); draw(); $(sel, el)?.focus({ preventScroll: true, focusVisible: keys }); };
    $$("[data-m]", el).forEach((b) => (b.onclick = () => { Stats.pick(b.dataset.m); again(`[data-m="${CSS.escape(b.dataset.m)}"]`); }));
    $$("[data-by]", el).forEach((b) => (b.onclick = () => { by = b.dataset.by; again(`[data-by="${by}"]`); }));
    // One of the times you died first: the game's page plays it.
    $$(".pg-times a", el).forEach((a) => (a.onclick = () => { state.openMoment = { game: a.dataset.game, at_ms: Number(a.dataset.at), seek: true }; }));
    // From stat to stat is one step: back leads to all of them.
    if (key) $$(".pg-tabs a", el).forEach((a, i) => (a.onclick = (e) => { if (e.ctrlKey || e.shiftKey) return; e.preventDefault(); i ? location.replace(a.href) : Back.up("#/progress"); }));
    if (!first) return;
    if (key) Motion.enter($(".pg-one", el)); else if (came) $(`.pg-grid a[href="#/progress/${CSS.escape(came)}"]`, el)?.focus({ preventScroll: true, focusVisible: false });
    came = key;
  }
  async function render() {
    const left = pageLeft();
    if (state.progress && state.ranked) draw(true); else setPage("");
    const slow = setTimeout(() => { if (!left() && !$(".pg")) setPage(`<div class="page stack"><div class="empty">Loading…</div></div>`); }, 400);
    try { await Promise.all([Stats.load(), state.sessions ? null : askNewest("list_sessions").then((l) => (state.sessions = l))]); if (!left()) draw(!$(".pg")); }
    catch (e) { if (!left() && !$(".pg")) setPage(`<div class="page"><div class="empty">Couldn't load your progress: ${esc(e)}</div></div>`); }
    clearTimeout(slow);
  }
  // A game was saved or read: the page follows.
  const refresh = () => { if (here() && $(".pg")) draw(); };
  if (typeof document !== "undefined") document.addEventListener("keydown", (e) => { if (e.key === "Escape" && here() && keyAt() && !e.defaultPrevented) { const all = $(".pg-all"); if (all) allNights(all.getAttribute("href")); else Back.up("#/progress"); } });
  return { render, refresh, page };
})();
if (typeof module !== "undefined") module.exports = Progress;
