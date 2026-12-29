"use strict";
// The Progress page: your rank, and below it the three numbers that say how you play,
// each with whether it got better. All of it on one screen. Every other stat is a name
// in the last line. A click on a stat opens its large graph, by night or by game. The numbers are Stats' (stats.js), the drawing is Plot's (plot.js).
const Progress = (() => {
  const { LIST, plural, fixed } = Stats, KEYS = Object.keys(LIST).filter((k) => !LIST[k].within);
  const MAIN = ["kd", "kills", "deaths"]; // the ones on the page itself
  const ROUNDS = ["Round 1", "Round 2", "Final"], day = (ms) => new Date(ms - 6 * 36e5).toLocaleDateString("en-US", { month: "short", day: "numeric" });
  let by = "night";
  const reading = () => Stats.all().filter((g) => g.reading).length;
  const mapOf = (g) => esc(g.map || "Unknown map"), report = (id) => "#/game/" + encodeURIComponent(id);
  const per = (m) => (m.cup ? "per round" : "per game");
  const unit = (key, m) => (key === "kd" || key === "rounds" ? "" : ` ${per(m)}`);
  const ranked = (m) => m.has({ tournament: true, mode: "Ranked" });
  const keysOf = (m) => (m.cup ? KEYS : KEYS.filter((k) => k !== "rounds")); // the others are one round

  // ------------------------------------------------------- one point: what the mouse says
  // How far a game went. An end nobody saw is no way out.
  const went = (g) => (g.won ? "Won" : !g.tournament ? (g.won === false ? "Lost" : "") : Stats.ended(g) ? `Out in ${g.rounds.length === 3 ? "the final" : `round ${g.rounds.length}`}` : `Got to ${g.rounds.length === 3 ? "the final" : `round ${g.rounds.length}`}`);
  // What the number is made of: "18 elims, 13 deaths".
  const made = (key, x) => (key === "rounds" ? "" : key === "kd" ? `${plural(x.top, "elim")}, ${plural(x.under, "death")}` : plural(x.top, LIST[key].one));
  // What of these games isn't in the number, and why: its place in the line stays, but never as a
  // value. All of it: a hollow dot. Some of it: a half full one.
  const outOf = (key, games) => (key === "rounds" ? [] : leftOut(games).filter((x) => x.why !== "board" || Stats.measure(key, [{ ...x.g, rounds: [x.g.rounds[x.i]] }]).v == null));
  const count = (l) => (l.length === 1 && !l[0].g.tournament ? "1 game" : plural(l.length, "round"));
  const whyOut = (l) => l.slice(0, 3).map(({ g, i, why }) => `<small>${mapOf(g)}${g.tournament ? `, ${i === 2 ? "the final" : `round ${i + 1}`}` : ""}: ${WHY[why]}</small>`).join("") + (l.length > 3 ? `<small>and ${plural(l.length - 3, "more round")}</small>` : "");
  const marks = (x, l) => (!l.length ? {} : x.v == null ? { v: null, out: true, said: "not counted", l: "Not counted" } : { part: true, said: `${count(l)} not counted` });
  const outTip = (x, l) => (l.length ? `<em>${x.v == null ? "Not counted" : `${count(l)} not counted`}</em>${whyOut(l)}` : "");
  function nightPts(key, v) {
    return v.nights.map((n) => ({ n, x: Stats.measure(key, n.games), o: outOf(key, n.games) })).filter(({ x, o }) => x.v != null || o.length).map(({ n, x, o }, i, l) => ({ v: x.v, x: n.title, l: x.v != null && (l.length <= 14 || i === l.length - 1) ? fixed(key, x.v) : "", hot: n === v.last,
      tip: `${x.v == null ? "" : `<b>${fixed(key, x.v)}</b><br>`}${n.title}, ${plural(n.games.length, "game")}${x.v != null && made(key, x) ? `<br>${made(key, x)}` : ""}${outTip(x, o)}`, go: "game", ...marks(x, o) }));
  }
  function gamePts(key, v) {
    const l = v.nights.flatMap((n) => n.games.map((g) => ({ n, g, x: Stats.measure(key, [g]), o: outOf(key, [g]) }))).filter(({ x, o }) => x.v != null || o.length);
    return l.map(({ n, g, x, o }, i) => {
      if (x.v == null) return { x: l[i - 1]?.n === n ? "" : n.title, hot: n === v.last, tip: `${mapOf(g)}, ${day(g.started_ms)}${outTip(x, o)}`, go: report(g.id), ...marks(x, o) };
      const part = key !== "rounds" && x.n < g.rounds.length ? ` in ${x.n} of ${g.rounds.length} rounds` : "";
      return { v: x.v, x: l[i - 1]?.n === n ? "" : n.title, hot: n === v.last, won: key === "rounds" && g.won, tip: `<b>${key === "rounds" ? went(g) : fixed(key, x.v)}</b><br>${mapOf(g)}, ${day(g.started_ms)}<br>${[key !== "rounds" && went(g), made(key, x) + part].filter(Boolean).join(", ")}${outTip(x, o)}`, go: report(g.id), ...marks(x, o) };
    });
  }
  // The scale starts at nothing, or at half of the lowest one where that would
  // press the line flat. One game far above all others doesn't do that either.
  function scale(key, pts, was) {
    if (key === "rounds") return { min: 0.4, max: 3.15, ticks: [1, 2, 3].map((y) => ({ y, l: ROUNDS[y - 1] })) };
    const vs = pts.map((p) => p.v).filter((x) => x != null), mid = [...vs].sort((a, b) => a - b)[Math.floor(vs.length * 0.9)] ?? 1; if (!vs.length) vs.push(1); const top = Math.max(0.5, was || 0, Math.min(Math.max(...vs), mid * 1.6)), least = Math.min(...vs, was ?? Infinity), low = least > top * 0.4 ? least * 0.5 : 0;
    const step = [0.5, 1, 2, 4, 5, 10, 20].find((s) => (top - low) / s <= 4.5) || 50, min = Math.floor(low / step) * step, max = Math.ceil((top * 1.04) / step) * step, ticks = []; for (let y = min; y <= max; y += step) ticks.push({ y, l: step < 1 ? y.toFixed(1) : String(y) });
    for (const p of pts) if (p.v > max) p.l = `▲ ${fixed(key, p.v)}`;
    return { min, max, ticks };
  }
  // A whole line has the colour of its last night: green for better, red for worse. For
  // deaths going down is better.
  function graph(key, v, big) {
    const few = v.nights.length < 2, pts = few || (big && by === "game") ? gamePts(key, v) : nightPts(key, v);
    if (!pts.length) return `<p class="pg-no">No sure number yet.</p>`;
    const tone = { 1: "good", "-1": "bad" }[v.dir] || "same";
    const before = v.was.v != null && v.nights.length > 1 ? v.was.v : null, s = scale(key, pts, before), name = `${LIST[key].name}, ${few || (big && by === "game") ? "game by game" : "night by night"}`;
    if (!big) { pts.forEach((p) => (p.l = "")); const x = pts.map((p) => p.x); pts.forEach((p, i) => { if (i && x.slice(i + 1).some(Boolean)) p.x = ""; });
      // The latest one that isn't counted, or not all of it, says so under it.
      const m = pts.findLast((p) => p.said); if (m) m.x = m.x ? `${m.x}, ${m.said}` : m.said[0].toUpperCase() + m.said.slice(1);
      const vs = pts.map((p) => p.v).filter((x) => x != null); if (!vs.length) vs.push(1); const top = Math.max(...vs), low = Math.min(...vs); const o = (key === "rounds" ? { min: 0.75, max: 3 } : low === top ? { min: top - 1, max: top + 1 } : { min: low > top * 0.4 ? low * 0.6 : 0, max: top }); return Plot.html(pts, { name, tone, ...o, mean: before != null ? { y: before, l: "" } : null }); }
    return Plot.html(pts, { name, big: true, tone, ...s, mean: before != null ? { y: before, l: `Before<b>${fixed(key, before)}</b>` } : null });
  }
  function rankGraph(r, big) {
    const vs = r.pts.map((p) => p.v).filter((v) => v != null), lo = Math.min(...vs), hi = Math.max(...vs), pad = Math.max(200, (hi - lo) * 0.08), min = Math.max(0, lo - pad), max = Math.max(hi, r.next ? r.now + r.next.away : 0) + pad;
    const ticks = []; for (let y = Math.ceil(min / DIV) * DIV; y <= Math.min(max, 19 * DIV); y += DIV) ticks.push({ y, l: rankAt(y).name });
    const have = new Set(Stats.all().map((g) => g.id));
    const pts = r.pts.map((p, i) => { const was = r.pts[i - 1]?.v, d = p.v != null && was != null ? p.v - was : null; return { v: p.v, out: p.v == null, x: r.pts[i - 1]?.night === p.night ? "" : p.night.title, hot: p.night === r.last, l: i === r.pts.length - 1 && p.v != null ? fmt(p.v) : "",
      tip: `<b>${p.v == null ? "Score not read" : fmt(p.v)}</b>${p.v == null ? "" : ` ${rankAt(p.v).name}`}<br>${mapOf(p.e)}, ${day(p.e.started_ms)}${d == null ? "" : `<br>${signed(d)} RS`}`, go: have.has(p.e.id) ? report(p.e.id) : "" }; });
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
  const LATEST = 24;
  const firsts = (v) => v.nights.flatMap((n) => n.games).flatMap((g) => g.rounds.flatMap((r, i) => (r?.first?.times || []).map((d) => ({ ...d, g, i, from: r.first.from_ms })))).reverse();
  const whatThen = (d) => (d.again_ms != null ? `Back up, down again ${plural(Math.max(1, Math.round(d.again_ms / 1000)), "second")} later` : d.wiped_ms != null ? "Then the whole team went down" : d.mate_ms != null ? (d.revived_ms != null ? "A teammate fell too, then you were back up" : "Then a teammate went down too") : "A teammate got you back up");
  function firstFacts(v) {
    const l = firsts(v), all = Stats.measure("first", v.nights.flatMap((n) => n.games)), n = (k) => l.filter((d) => d[k] != null).length, back = n("revived_ms"), again = n("again_ms"), mate = n("mate_ms"), team = n("wiped_ms");
    return [`${l.length ? `<b>${l.length}</b> of your ${plural(all.under, "death")}: you fell first` : "First of your team to fall"}, then a teammate fell too or came to get you.`,
      back && `A teammate got you back up <b>${plural(back, "time")}</b>${again ? `, down again right after in <b>${again}</b>` : ""}.`,
      mate && `A teammate fell after you <b>${plural(mate, "time")}</b>${team ? `, the whole team in <b>${team}</b>` : ""}.`].filter(Boolean);
  }
  // Not about you alone: whoever of the team it was. A line like "Cashouts kept".
  const upLine = (m) => { const u = Stats.upAgain(m), down = u && u.of - u.up; return u ? `<section class="pg-more pg-first"><h3>All up again</h3><strong>${u.up}</strong><p><b>of the last ${u.of} times one of you went down first</b>${u.was == null ? "" : `${u.was} of the ${u.of} before`}</p><p>${down ? `The whole team went down the other ${plural(down, "time")}` : "The whole team never went down"}</p></section>` : ""; };
  function firstList(v) {
    const l = firsts(v); if (!l.length) return "";
    return `<h3>${l.length > LATEST ? `The latest ${LATEST}` : "When it happened"}</h3><div class="pg-times">${l.slice(0, LATEST).map((d) => `<a href="${report(d.g.id)}" data-game="${esc(d.g.id)}" data-at="${d.at_ms}"><b>${whatThen(d)}</b><span>${mapOf(d.g)}, ${day(d.g.started_ms)}${d.g.tournament ? `, ${(ROUNDS[d.i] || `Round ${d.i + 1}`).toLowerCase()}` : ""}, ${clock(d.at_ms - d.from)}</span></a>`).join("")}</div>`;
  }

  // ------------------------------------------------------- the cashouts your team had
  function stolen({ lost }) {
    const n = lost.length, all = `${n} ${n === 1 ? "was" : "were"} stolen`, sure = lost.filter(Boolean), you = sure.every((x) => x.of === 2) ? "both of you" : "all of you";
    if (!n) return "None were stolen.";
    const how = [[(x) => x.down === x.of, `with ${you} down`], [(x) => x.down > 0 && x.down < x.of, "with somebody down"], [(x) => !x.down, `with ${you} up`]].map(([f, w]) => [sure.filter(f).length, w]).filter(([k]) => k);
    if (!how.length) return `${all}.`;
    if (how[0][0] === n) return `${all}, ${n === 1 ? "" : n === 2 ? "both " : `all ${n} `}${how[0][1]}.`;
    return `${all}: ${how.map((x) => x.join(" ")).join(", ")}${sure.length < n ? `, ${n - sure.length} not sure` : ""}.`;
  }
  const keptLine = (m) => { const c = Stats.cashouts(m); return c ? `<section class="pg-more pg-first"><h3>Cashouts kept</h3><strong>${c.kept}</strong><p><b>of your last ${c.of}</b>${c.was == null ? "" : `${c.was} of the ${c.of} before`}</p><p>${stolen(c)}</p></section>` : ""; };

  // ------------------------------------------------------- what you play with
  // The names of the game, as they stand on screen: Q and the gadgets around the
  // weapon. A page of its own.
  const others4 = (u) => [u.items[0], ...u.items.slice(2)].map(esc).join(", ");
  // The others are said to be left out right there: next to all your elims, 7 rounds look like a mistake.
  const usualIn = (a) => `In ${a.sets[0].n} of ${a.left ? `the ${plural(a.known, "round")} we could read` : plural(a.known, "round")}`;
  const MOST = 8;
  function armsPage(a) {
    const u = a.sets[0], top = a.by[0]?.n || 1, more = a.by.slice(MOST), rest = a.sets.slice(MOST);
    const head = `<div class="pg-head"><strong>${esc(u.items[1])}</strong><p><b>Your most used loadout</b>with ${others4(u)}</p><p><b>${usualIn(a)}</b>since ${a.since}</p></div>`;
    const table = `<section class="pg-more"><h3>Your loadouts</h3><table><thead><tr><th><span class="sr">Loadout</span></th><th>Rounds</th><th>Elims per round</th><th>K/D</th></tr></thead><tbody>${a.sets.slice(0, MOST).map((w) => `<tr><th><b>${esc(w.items[1])}</b><span>${others4(w)}</span></th><td>${w.n}</td>${w.kd == null ? `<td colspan="2" class="soft">Too early to say</td>` : `<td>${w.kills.toFixed(1)}</td><td>${w.kd.toFixed(2)}</td>`}</tr>`).join("")}</tbody></table>${rest.length ? `<p>And ${rest.length} more in ${plural(rest.reduce((n, w) => n + w.n, 0), "round")}</p>` : ""}</section>`;
    const made = a.by.length ? `<section class="pg-more"><h3>What got your elims</h3>${a.by.slice(0, MOST).map((x) => `<div class="pg-bar"><span>${esc(x.name)}</span><u style="--p:${(x.n / top) * 100}%"></u><b>${x.n}</b></div>`).join("")}${more.length ? `<p>And ${more.map((x) => `${esc(x.name)} ${x.n}`).join(", ")}</p>` : ""}</section>` : "";
    const left = [a.left && `${plural(a.left, "round")} left out: the loadout isn't known, or it changed halfway.`, a.unread && `${plural(a.unread, "elim")} left out: the weapon wasn't read.`].filter(Boolean);
    return `<section class="pg-one pg-with">${head}<div class="pg-below">${table}${made}</div><div class="pg-foot">${left.map((x) => `<p>${x}</p>`).join("")}</div></section>`;
  }

  // ------------------------------------------------------- all of it
  const stat = (key, m, few) => { const v = Stats.look(key, m); return `<a class="pg-stat" href="#/progress/${key}"><h3>${LIST[key].name}${key !== "kd" ? `<small>${per(m)}</small>` : ""}</h3><div class="pg-now"><strong>${v.now.v == null ? "–" : fixed(key, v.now.v)}</strong>${verdict(key, v, few)}</div>${graph(key, v)}</a>`; };
  // The pages behind this one, each with its number now.
  const more = (m) => `<nav class="pg-else" aria-label="More">${[...keysOf(m).filter((k) => !MAIN.includes(k)).map((k) => [k, LIST[k].name, Stats.look(k, m).now.v]), ...(Stats.arms(m) ? [["weapons", "Weapons"]] : [])].map(([k, t, v]) => `<a href="#/progress/${k}"><b>${t}</b>${v == null ? "" : `<span>${fixed(k, v)}</span>`}<svg viewBox="0 0 8 12" aria-hidden="true"><path d="M1.5 1l5 5-5 5"/></svg></a>`).join("")}</nav>`;
  const chips = (list) => `<div class="chips" role="group">${list.map(([data, name, on]) => `<button class="chip ${on ? "active" : ""}" ${data} aria-pressed="${!!on}">${esc(name)}</button>`).join("")}</div>`;
  const modeChips = (m) => { const l = Stats.modes(); return l.length > 1 ? chips(l.map((x) => [`data-m="${esc(x.name)}"`, x.name, x.name === m.name])) : ""; };

  // What the "Work on" card stood on, on the page of its stat: how many a round when you get through, and when you go out.
  const splitLine = (f) => (f ? `${f.key === "empty" ? LIST.empty.name : LIST[f.key].name} per round: <b>${f.through.toFixed(1)}</b> when you got through, <b>${f.out.toFixed(1)}</b> when you went out.` : "");
  const bar = (name, ok, n, mark) => `<div class="pg-bar"><span>${name}</span><u style="--p:${n ? (ok / n) * 100 : 0}%"><s style="left:${mark}%"></s></u><b>${ok} of ${n}</b></div>`;
  function far(m) {
    const f = Stats.far(m); if (!f) return "";
    const say = f.side == null ? `Too early to compare. Play ${f.need} more.` : { 1: "You get further than most teams.", "-1": "You go out earlier than most teams.", 0: "About as far as most teams." }[f.side];
    return `<section class="pg-more"><h3>How far you get</h3><p>${say}</p>${["Past round 1", "Past round 2", "Won it"].map((t, i) => bar(t, f.steps[i], f.n, [50, 25, 12.5][i])).join("")}<p class="pg-key"><s></s>The usual team</p></section>`;
  }
  // more, fewer than the usual player, on the same scoreboard
  const SAY = { kills: ["You get more than the usual player.", "You get fewer than the usual player."], deaths: ["You die more than the usual player.", "You die less than the usual player."], assists: ["You help out more than the usual player.", "You help out less than the usual player."], revives: ["You revive more than the usual player.", "You revive less than the usual player."] };
  // Too few games for any of them: said once at the top, not on every card.
  function tooFew(m) { const [a, ...l] = MAIN.map((k) => Stats.look(k, m)); return a.thin && a.now.v != null && l.every((v) => v.thin && v.word === a.word) ? a.word : null; }
  // The rounds of the night that aren't in its numbers, and why (`left` from progress.rs; one never
  // recorded comes as nothing at all).
  const WHY = { gap: "part of its video is missing", short: "too little of it was recorded", start: "its start wasn't recorded", end: "its end wasn't recorded", board: "the scoreboard says something else", none: "it wasn't recorded" };
  const leftOut = (list) => list.flatMap((g) => g.rounds.map((r, i) => ({ g, i, why: r ? r.left : "none" })).filter((x) => WHY[x.why]));
  const nameOut = ({ g, i }) => `${g.tournament ? `${i === 2 ? "The final" : ROUNDS[i]} on ` : ""}${mapOf(g)}`;
  function outLine(list) {
    const l = leftOut(list); if (!l.length) return "";
    if (l.length === 1) return `<a class="pg-out" href="${report(l[0].g.id)}" title="Open the game">${nameOut(l[0])} isn't counted: ${WHY[l[0].why]}.</a>`;
    return `<button class="pg-out" popovertarget="pg-out">${l.length} rounds aren't counted. <u>Which ones?</u></button><div id="pg-out" popover>${l.map((x) => `<a href="${report(x.g.id)}"><b>${nameOut(x)}</b>${WHY[x.why][0].toUpperCase() + WHY[x.why].slice(1)}</a>`).join("")}</div>`;
  }
  function overview(m) {
    const last = Stats.nights(Stats.games(m)).at(-1), few = tooFew(m), r = ranked(m) ? Stats.rank() : null, wait = reading();
    return `<div class="pg-top"><h1>${last.title}<small>${plural(last.games.length, "game")}${wait ? `, ${wait} still being read` : ""}${few ? ", too few to compare" : ""}</small></h1>${outLine(last.games)}${modeChips(m)}</div>
      <div class="pg-grid ${r ? "" : "alone"}">${r ? `<a class="pg-stat pg-climb" href="#/progress/rank"><div class="pg-top1">${rankHead(r)}</div>${rankGraph(r)}</a>` : ""}${MAIN.map((k) => stat(k, m, few)).join("")}</div>${more(m)}`;
  }
  function none() {
    if (!playedGames().length) return noGames("No games yet", "Your progress shows up here a few minutes after the game.");
    const [t, p] = reading() ? ["Almost there", "Your first games are still being read. Your progress shows up here when they're done."] : ["Nothing to show yet", "None of your games count here yet. Practice and games against bots are left out."];
    return `<div class="hm-none"><h1>${t}</h1><p>${p}</p></div>`;
  }

  // ------------------------------------------------------- one stat, large
  function one(key, m) {
    const r = Stats.rank(), tabs = [...(r && (key === "rank" || ranked(m)) ? [["rank", "Rank"]] : []), ...keysOf(m).map((k) => [k, LIST[k].name]), ...(Stats.arms(m) ? [["weapons", "Weapons"]] : [])];
    const top = `<div class="pg-top"><a class="gm-back" href="#/progress">Progress</a><nav class="pg-tabs" aria-label="Stats">${tabs.map(([k, t]) => `<a class="tab ${k === key ? "active" : ""}" href="#/progress/${k}"${k === key ? ` aria-current="page"` : ""}>${t}</a>`).join("")}</nav>${key === "rank" ? "" : modeChips(m)}</div>`;
    if (key === "rank") { const gone = r.pts.filter((p) => p.v == null).length; return `${top}<section class="pg-one"><div class="pg-top1">${rankHead(r)}</div>${rankGraph(r, true)}<div class="pg-foot"><p>Each dot is a ranked game. Click one to open it.${gone ? ` <i class="pg-dot out"></i>${plural(gone, "game")} whose score wasn't read.` : ""}</p></div></section>`; }
    if (key === "weapons") return top + armsPage(Stats.arms(m));
    const v = Stats.look(key, m), many = v.nights.length > 1;
    return `${top}<section class="pg-one ${key}"><div class="pg-head"><strong>${v.now.v == null ? "–" : fixed(key, v.now.v)}</strong>${verdict(key, v)}<p><b>${v.last.title}</b>${plural(v.last.games.length, "game")}${unit(key, m) ? `, ${key === "first" ? "times" : LIST[key].name.toLowerCase()}${unit(key, m)}` : ""}</p>${many ? `<p><b>Before</b>${plural(v.nights.slice(0, -1).flatMap((n) => n.games).length, "game")} since ${v.nights[0].date}</p>` : ""}${many ? chips([[`data-by="night"`, "By night", by === "night"], [`data-by="game"`, "By game", by === "game"]]) : ""}</div>${graph(key, v, true)}<div class="pg-foot">${facts(key, v, m).map((x) => `<p>${x}</p>`).join("")}</div>${key === "first" ? upLine(m) + firstList(v) : ""}</section>${key === "rounds" ? `<div class="pg-below">${far(m)}${keptLine(m)}</div>` : ""}`;
  }
  function facts(key, v, m) {
    const out = key === "first" ? firstFacts(v) : [], best = v.nights.map((n) => ({ n, x: Stats.measure(key, n.games) })).filter(({ x }) => x.n >= (LIST[key].min || 3)).sort((a, b) => (a.x.v - b.x.v) * (LIST[key].less ? 1 : -1))[0];
    if (best && v.nights.length > 2 && !LIST[key].rare) out.push(`Best night: <b>${fixed(key, best.x.v)}</b> ${best.n.at}, ${plural(best.n.games.length, "game")}.`);
    const f = m.cup ? Stats.focus(m) : null, o = Stats.others(m).find((x) => x.key === key && x.side != null);
    if (f?.key === key) out.push(splitLine(f));
    if (key === "deaths") { const e = Stats.measure("empty", v.nights.flatMap((n) => n.games)); if (e.n) out.push(`<b>${e.top}</b> of ${e.under} deaths ended a life where you got nobody.`); if (f?.key === "empty") out.push(splitLine(f)); }
    if (o) out.push(`At your last TAB you have <b>${o.me.toFixed(1)}</b>, other players <b>${o.usual.toFixed(1)}</b>. ${o.more ? SAY[key][o.more > 0 ? 0 : 1] : "That's about even."}`);
    const l = v.nights.flatMap((n) => n.games), left = l.filter((g) => Stats.measure(key, [g]).v == null && !outOf(key, [g]).length).length, pts = by === "game" || v.nights.length < 2 ? gamePts(key, v) : nightPts(key, v);
    if (pts.some((p) => p.part)) out.push(`<i class="pg-dot part"></i>Some rounds aren't counted`); if (pts.some((p) => p.out)) out.push(`<i class="pg-dot out"></i>Not counted`);
    if (key === "rounds" && (by === "game" || v.nights.length < 2) && l.some((g) => g.won)) out.push(`<i class="pg-dot"></i>You won`);
    if (left) out.push(`${plural(left, "game")} left out: the number isn't sure.`);
    return out;
  }

  // ------------------------------------------------------- on screen
  const here = () => location.hash.startsWith("#/progress"), keyAt = () => decodeURIComponent(location.hash.split("/")[2] || "");
  // An address of a stat this mode doesn't have shows all of them.
  const open = (key, m) => (key === "rank" ? !!Stats.rank() : key === "weapons" ? !!Stats.arms(m) : keysOf(m).includes(key)) && key;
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
    $$(".pt", el).forEach((p) => Plot.wire(p, (to) => { if (to === "game") { by = "game"; draw(); } else location.hash = to; }));
    const again = (sel) => { const keys = !!document.activeElement?.matches(":focus-visible"); draw(); $(sel, el)?.focus({ preventScroll: true, focusVisible: keys }); };
    $$("[data-m]", el).forEach((b) => (b.onclick = () => { Stats.pick(b.dataset.m); again(`[data-m="${CSS.escape(b.dataset.m)}"]`); }));
    $$("[data-by]", el).forEach((b) => (b.onclick = () => { by = b.dataset.by; again(`[data-by="${by}"]`); }));
    // One of the times you died first: the game's page plays it.
    $$(".pg-times a", el).forEach((a) => (a.onclick = () => { state.openMoment = { game: a.dataset.game, at_ms: Number(a.dataset.at), seek: true }; }));
    // From stat to stat is one step: back leads to all of them.
    $$(".pg-tabs a", el).forEach((a) => (a.onclick = (e) => { e.preventDefault(); location.replace(a.href); }));
    if (!first) return;
    if (key) Motion.enter($(".pg-one", el)); else if (came) $(`a[href="#/progress/${CSS.escape(came)}"]`, el)?.focus({ preventScroll: true, focusVisible: false });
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
  if (typeof document !== "undefined") document.addEventListener("keydown", (e) => { if (e.key === "Escape" && here() && keyAt() && !e.defaultPrevented) location.hash = "#/progress"; });
  return { render, refresh, page };
})();
if (typeof module !== "undefined") module.exports = Progress;
