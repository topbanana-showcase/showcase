"use strict";
// Your numbers, worked out in one place: the Progress page and the card on the
// home page both take them from here. They come from progress.rs, which leaves
// out what a report isn't sure of (null): nothing is made up here.
const Stats = (() => {
  const NIGHTS = 30;      // everything looks back this many nights you played
  const CLOSE = 0.1;      // a night this near to before is about the same
  const MIN = 3;          // rounds before a night is compared
  const MIN_GAMES = 10;   // games before a win rate says anything
  const MIN_ROUNDS = 8;   // rounds before you are held against other players
  const FAR = 0.15;       // a gap must be worth mentioning, not only certain
  const FOUR = ["kills", "deaths", "assists", "revives"];
  // of: what it is made of. less: fewer is better.
  // within: said on another page, without a graph of its own.
  const LIST = {
    kd: { name: "K/D", one: "elim", of: ["kills", "deaths"], dec: 2 },
    kills: { name: "Elims", one: "elim", of: ["kills"], dec: 1 },
    deaths: { name: "Deaths", one: "death", of: ["deaths"], dec: 1, less: true },
    assists: { name: "Assists", one: "assist", of: ["assists"], dec: 1 },
    revives: { name: "Revives", one: "revive", of: ["revives"], dec: 1 },
    empty: { name: "Deaths without an elim", one: "death", of: ["empty"], dec: 1, less: true, within: "deaths" },
    rounds: { name: "Rounds per game", dec: 1, min: 2, within: "far" },
  };
  const sum = (a, f = (x) => x) => a.reduce((t, x) => t + f(x), 0);
  const plural = (n, w) => `${n} ${w}${n === 1 ? "" : "s"}`;
  const fixed = (key, v) => v.toFixed(LIST[key].dec);

  // ------------------------------------------------------- which games
  // Ranked and other tournaments are the same game, so they can stand together.
  // A Quick Cash or a Team Deathmatch is one long round: always on its own.
  const modeOf = (g) => (g.mode || (g.tournament ? "Tournament" : "Other games")) + (g.private ? " (Private)" : "");
  // Bot matches come in a list of their own (progress.rs): only who asks for them, by
  // the mode `bots()` gives, gets them. No other number can have one in it.
  const all = (m) => (m?.bots ? state.progress?.bots : state.progress?.games) || [], read = (m) => all(m).filter((g) => !g.reading);
  let mode = null;
  function modes() {
    const names = (cup) => { const n = {}; for (const g of read()) if (!!g.tournament === cup) n[modeOf(g)] = (n[modeOf(g)] || 0) + 1; return Object.keys(n).sort((a, b) => (cup ? a.localeCompare(b) : n[b] - n[a])); };
    const cups = names(true), both = cups.length === 2 ? cups.join(" + ") : "All tournaments";
    return [...(cups.length > 1 ? [{ name: both, cup: true, has: (g) => !!g.tournament }] : []), ...cups.map((name) => ({ name, cup: true, has: (g) => !!g.tournament && modeOf(g) === name })), ...names(false).map((name) => ({ name, cup: false, has: (g) => !g.tournament && modeOf(g) === name }))];
  }
  // All of them together, once one has a number. A tournament among them: by the round.
  function bots() {
    const m = { name: "Bot matches", bots: true, has: () => true }, l = read(m);
    return FOUR.some((k) => measure(k, l).n) ? { ...m, cup: l.some((g) => g.tournament) } : null;
  }
  // The one picked on the page; the home page always takes the first. Bot matches only
  // when picked, or when there is nothing else.
  const main = () => modes()[0] || null, picked = () => [...modes(), bots()].find((m) => m?.name === mode) || main() || bots(), pick = (name) => (mode = name);

  // ------------------------------------------------------- night by night
  // Oldest first. `at` is how a sentence says it: "tonight", "on Dec 6".
  const nights = (list) => BestMoments.nights(list).slice(0, NIGHTS).reverse().map((n) => { const near = /^(tonight|today|last night|yesterday)$/i.test(n.name); return { date: n.date, key: new Date(n.games[0].started_ms - 6 * 36e5).toLocaleDateString("sv"), title: near ? n.name : n.date, at: near ? n.name.toLowerCase() : `on ${n.date}`, games: [...n.games].reverse() }; });
  const games = (m) => (m ? read(m).filter(m.has) : []);
  // A tournament's end was seen: only then is it known how far it went.
  const ended = (g) => !!g.tournament && g.rounds.at(-1)?.through != null;
  // Won is its last round, also when a misread cut one in two and there are four.
  const through = (g, i) => (i < 2 ? g.rounds.length > i + 1 || g.rounds[i]?.through === true : g.rounds.length > 2 && g.rounds.at(-1)?.through === true);
  // One stat over some games, of the rounds that are sure. n: how many those are.
  function measure(key, list) {
    if (key === "rounds") { const l = list.filter(ended), top = sum(l, (g) => g.rounds.length); return { top, n: l.length, v: l.length ? top / l.length : null }; }
    const of = LIST[key].of, r = list.flatMap((g) => g.rounds).filter((x) => x && of.every((k) => x[k]?.n != null)), top = sum(r, (x) => x[of[0]].n), under = sum(r, (x) => x.deaths.n);
    return { top, under, n: r.length, v: !r.length ? null : top / (key === "kd" ? Math.max(1, under) : r.length) };
  }
  // The last night you played against all the nights before it, or the one with the key `night` against those before that one.
  // dir: 1 better, -1 worse, 0 about the same, null when it can't be said.
  function look(key, m = picked(), night = "") {
    const all = nights(games(m)), i = all.findIndex((n) => n.key === night), ns = i < 0 ? all : all.slice(0, i + 1), last = ns.at(-1), s = LIST[key];
    if (!last) return null;
    const now = measure(key, last.games), was = measure(key, ns.slice(0, -1).flatMap((n) => n.games)), min = s.min || MIN;
    const out = { key, nights: ns, last, picked: i >= 0, now, was, dir: null, up: 0, thin: now.n < min };
    if (now.v == null) out.word = `Not counted ${last.at}`;
    else if (out.thin) out.word = `Only ${plural(now.n, key !== "rounds" && m.cup ? "round" : "game")} ${last.at}`;
    else if (ns.length < 2) out.word = "Your first night";
    else if (was.n < min) out.word = "Too early to compare";
    else {
      const same = fixed(key, now.v) === fixed(key, was.v) || Math.abs(now.v - was.v) < CLOSE * was.v;
      out.up = same ? 0 : Math.sign(now.v - was.v); out.dir = out.up * (s.less ? -1 : 1) || 0;
      out.word = !out.dir ? "About the same" : out.dir > 0 ? "Better" : "Worse";
    }
    return out;
  }

  // ------------------------------------------------------- rank
  // Your score after each ranked game, as the game showed it. One that wasn't
  // read keeps its place: where your next ranked game started is where it left you (`next`).
  // Without one either, it has no number. `at` is the score to draw, for every line of it.
  function rank() {
    const ns = nights(state.ranked || []), pts = ns.flatMap((n) => n.games.map((e) => ({ v: rsAfter(e), e, night: n, points: all().find((g) => g.id === e.id)?.points }))), a = pts.findIndex((p) => p.v != null);
    if (a < 0) return null;
    // Before a game: as the game showed it, or its result taken off the score after it.
    const before = (p) => p.e.rs_before ?? (p.v != null && p.e.total != null ? p.v - p.e.total : null);
    pts.forEach((p, i) => { if (p.v == null && pts[i + 1]) p.next = before(pts[i + 1]); p.at = p.v ?? p.next ?? null; });
    const known = pts.filter((p) => p.v != null), now = known.at(-1).v, r = rankAt(now), next = nextRank(r), last = ns.at(-1), of = pts.filter((p) => p.night === last), from = pts[pts.length - of.length - 1]?.v;
    // What the night brought: the points of the games on Games, the sum it says there. With one
    // that isn't sure, from the score before the night to the one after it, unless the first
    // game started from another one: then you played some without the app, and not that night.
    const left = of.filter((p) => p.e.has_report !== false && !(state.sessions || []).find((s) => s.id === p.e.id)?.no_stats), end = of.at(-1).v, start = of[0].e.rs_before;
    const gain = left.length && left.every((p) => p.points != null) ? sum(left, (p) => p.points) : from != null && end != null && (start == null || Math.abs(start - from) < 3) ? end - from : null;
    return { pts: pts.slice(a), now, name: r.name, icon: r.icon, next: next && { name: next.name, away: next.floor - now }, last, gain, played: of.length, old: end == null ? known.at(-1).night : null };
  }

  // ------------------------------------------------------- how far you get
  // The chance that a coin flip gets through this few times, or fewer.
  const coin = (n, k) => { let p = 0.5 ** n, t = p; for (let i = 0; i < k; i++) { p *= (n - i) / (i + 1); t += p; } return t; };
  // Half the teams get through each round. steps: past round 1, past round 2, won.
  function far(m = picked()) {
    const list = nights(games(m)).flatMap((n) => n.games).filter(ended), n = list.length;
    if (!n) return null;
    const steps = [0, 1, 2].map((i) => list.filter((g) => through(g, i)).length), tries = sum(list, (g) => g.rounds.length), ok = sum(steps);
    const side = n < MIN_GAMES ? null : coin(tries, tries - ok) < 0.05 && ok / tries >= 0.6 ? 1 : coin(tries, ok) < 0.05 && ok / tries <= 0.4 ? -1 : 0;
    return { n, steps, side };
  }
  // The same as a road: at[i] of your games got to round i, the last of at are the ones you
  // won, out[i] ended there. A mode of one match is only that match. left: games nobody saw
  // the end of, in neither.
  function road(m = picked()) {
    const ns = nights(games(m)), all = ns.flatMap((n) => n.games), list = all.filter((g) => (m.cup ? ended(g) : g.won != null)), n = list.length;
    if (!n) return null;
    const at = [n, ...(m.cup ? far(m).steps : [list.filter((g) => g.won).length])];
    return { n, at, out: at.slice(1).map((x, i) => at[i] - x), left: all.length - n, since: ns.find((x) => x.games.some((g) => list.includes(g))).date };
  }
  // A win rate counts all the games looked at, not one night.
  function wins(m = picked()) {
    const f = m?.cup ? far(m) : null, ns = m ? nights(games(m)) : [], known = (g) => (m.cup ? ended(g) : g.won != null), l = f ? [] : ns.flatMap((n) => n.games).filter(known), n = f?.n ?? l.length, ok = f ? f.steps[2] : l.filter((g) => g.won).length;
    return { ok, n, since: ns.find((x) => x.games.some(known))?.date, v: n < MIN_GAMES ? null : ok / n, need: Math.max(0, MIN_GAMES - n) };
  }

  // ------------------------------------------------------- you and the others
  // Is a gap bigger than the swings from round to round explain?
  function clearGap(pairs) {
    const n = pairs.length, gap = sum(pairs, ([a, b]) => a - b) / n, swing = Math.sqrt(sum(pairs, ([a, b]) => (a - b - gap) ** 2) / (n - 1));
    return Math.abs(gap) > (2 * swing) / Math.sqrt(n) ? Math.sign(gap) : 0;
  }
  // You and the usual player on the same scoreboard, at your last TAB of a round.
  function others(m = picked()) {
    const r = nights(games(m)).flatMap((n) => n.games).flatMap((g) => g.rounds).filter(Boolean);
    return FOUR.map((key) => {
      const v = r.map((x) => x[key].versus).filter(Boolean), n = v.length, me = sum(v, (x) => x[0]) / n, usual = sum(v, (x) => x[1]) / n;
      if (n < MIN_ROUNDS) return { key, n, side: null };
      const more = me >= usual * (1 + FAR) || me <= usual / (1 + FAR) ? clearGap(v) : 0;
      return { key, n, me, usual, more, side: more * (LIST[key].less ? -1 : 1) || 0 };
    });
  }
  // Which one of your numbers is different in the rounds you get through and the
  // rounds you go out in? Round 1 is only compared with round 1, and round 2 with round 2. Mixing the rounds up must give such a gap
  // less than 1 time in 100: five stats are tried, so each has to be that sure.
  // Lives in which you got nobody come first: when they tell the rounds apart,
  // they say more than all your deaths together.
  function focus(m = picked()) {
    const cups = nights(games(m)).flatMap((n) => n.games).filter((g) => g.tournament), rounds = cups.flatMap((g) => g.rounds.slice(0, 2).map((r, i) => ({ i, r }))).filter((x) => x.r?.through != null);
    const ok = rounds.filter((x) => x.r.through).length;
    if (ok < MIN_ROUNDS || rounds.length - ok < MIN_ROUNDS) return null;
    const mean = (a) => sum(a) / a.length, gapOf = (sets) => { let t = 0, w = 0; for (const s of sets) { const a = s.filter((x) => x[0]).map((x) => x[1]), b = s.filter((x) => !x[0]).map((x) => x[1]); if (!a.length || !b.length) continue; const k = (a.length * b.length) / s.length; t += k * (mean(a) - mean(b)); w += k; } return w ? t / w : 0; };
    let best = null;
    for (const key of ["empty", ...FOUR]) {
      if (key === "deaths" && best?.key === "empty") continue;
      const mine = rounds.filter((x) => x.r[key]?.n != null), sets = [0, 1].map((i) => mine.filter((x) => x.i === i).map((x) => [x.r.through, x.r[key].n])), gap = gapOf(sets), less = !!LIST[key].less;
      if (mine.length < 2 * MIN_ROUNDS || (less ? gap >= 0 : gap <= 0)) continue;
      let seed = 99, as = 0; const rnd = () => (seed = (seed * 16807) % 2147483647) / 2147483647, N = 2000;
      for (let k = 0; k < N; k++) if (Math.abs(gapOf(sets.map((s) => { const v = s.map((x) => x[1]); for (let i = v.length - 1; i > 0; i--) { const j = Math.floor(rnd() * (i + 1)); [v[i], v[j]] = [v[j], v[i]]; } return s.map((x, i) => [x[0], v[i]]); }))) >= Math.abs(gap) - 1e-9) as++;
      if (as / N >= 1 / 100 || (best && best.odds <= as / N)) continue;
      const usual = (yes) => mean(mine.filter((x) => x.r.through === yes).map((x) => x.r[key].n));
      best = { key, odds: as / N, through: usual(true), out: usual(false) };
    }
    return best;
  }

  // ------------------------------------------------------- the cashouts your team had
  // A night has only a few, so the last 20 stand against the 20 before them.
  // null: too few to say. was: null, too few before. lost: how you stood while the
  // others were stolen (stood.rs), null where that isn't sure.
  const LAST = 20;
  function cashouts(m = picked()) {
    const l = nights(games(m)).flatMap((n) => n.games).flatMap((g) => g.rounds).flatMap((r) => r?.cashouts || []), now = l.slice(-LAST), was = l.slice(-2 * LAST, -LAST), kept = (a) => a.filter((c) => c.kept).length;
    if (now.length < LAST) return null;
    return { of: LAST, kept: kept(now), was: was.length < LAST ? null : kept(was), lost: now.filter((c) => !c.kept).map((c) => c.stood || null) };
  }
  // One of you went down first: how often all of you were up again, else the team
  // was wiped. A round has about 8 of them, so the last 50 against the 50 before.
  const DOWNS = 50;
  function upAgain(m = picked()) {
    const l = nights(games(m)).flatMap((n) => n.games).flatMap((g) => g.rounds).flatMap((r) => r?.up_again || []), now = l.slice(-DOWNS), was = l.slice(-2 * DOWNS, -DOWNS), up = (a) => a.filter(Boolean).length;
    return now.length < DOWNS ? null : { of: DOWNS, up: up(now), was: was.length < DOWNS ? null : up(was) };
  }

  // ------------------------------------------------------- what you play with
  // Over all the nights looked at. sets: your loadouts (Q, 1, 2, 3, 4), the most
  // used first, and how the rounds with each went. by: what your elims were made
  // with. left, unread: rounds and elims it isn't known of. null: no
  // loadout played often enough to call it the most used.
  function arms(m = picked()) {
    const ns = nights(games(m)), rounds = ns.flatMap((n) => n.games).flatMap((g) => g.rounds).filter(Boolean), known = rounds.filter((r) => r.arms?.with?.every(Boolean));
    const same = new Map(); for (const r of known) { const k = r.arms.with.join("|"); same.set(k, [...(same.get(k) || []), r]); }
    const sets = [...same.values()].sort((a, b) => b.length - a.length).map((l) => { const sure = l.filter((r) => r.kills?.n != null && r.deaths?.n != null), kills = sum(sure, (r) => r.kills.n), deaths = sum(sure, (r) => r.deaths.n);
      return { items: l[0].arms.with, n: l.length, kills: sure.length < MIN ? null : kills / sure.length, kd: sure.length < MIN ? null : kills / Math.max(1, deaths) }; });
    if (!(sets[0]?.n >= MIN)) return null;
    // A round where no weapon was read at all was recorded before Showcase could: it says nothing here.
    const counted = rounds.filter((r) => r.kills?.n != null && r.arms?.by?.length), by = new Map(); for (const [name, n] of counted.flatMap((r) => r.arms.by || [])) by.set(name, (by.get(name) || 0) + n);
    const elims = sum([...by.values()]);
    const from = ns.find((n) => n.games.some((g) => g.rounds.some((r) => counted.includes(r))));
    return { since: ns[0].date, from: (from || ns[0]).date, known: known.length, left: rounds.length - known.length, sets, by: [...by].map(([name, n]) => ({ name, n })).sort((a, b) => b.n - a.n), elims, unread: Math.max(0, sum(counted, (r) => r.kills.n) - elims) };
  }

  // Everything both pages need, loaded together.
  async function load() {
    const [p] = await Promise.all([askNewest("progress"), loadRanked()]);
    return (state.progress = p);
  }
  return { LIST, plural, fixed, modes, bots, main, picked, pick, nights, games, all, ended, through, measure, look, rank, far, road, wins, others, focus, cashouts, upAgain, arms, load };
})();
if (typeof module !== "undefined") module.exports = { Stats };
