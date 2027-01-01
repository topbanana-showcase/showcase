"use strict";
// TEMPORARY-DIAL, for feedback only: not a feature of the app. "Help us make better highlights":
// a few of the player's own clips, each in two versions side by side, and they pick the
// one that ends better (`end`; the first rounds asked where clips start, and a round of that goes on
// to its end). Their picks go in the feedback file and help us make a later version
// better: the app learns nothing from them by itself. Only a pick of a start changed the clip
// itself, an end doesn't. A card asks for it on Home and on Highlights.
//
// It comes in rounds: a new one after five more finished games with highlights, with clips never
// asked before (`turn`). The app counts the games when they are there (dial.rs), so deleted ones
// count too. "Not now" waits for the next round, "Don't ask again" is for good. One line in the
// feedback file says how far it got, also when it never asked.
//
// Off, all of it: USED below is false.
// Out: delete ui/dial.js, ui/dial.css, app/src/dial.rs and devtest/dial.test.mjs, and every line
// that says TEMPORARY-DIAL (git grep TEMPORARY-DIAL shows them all). Nothing else knows of it.
// Where a clip starts by the player's pick is in the game's report (Mark::from_ms) and stays.
//
// It asks about one thing at a time, never two: TOPICS has all the words of each. Every topic
// has its own first page, picks and end. A new round is about where clips end.
//
// Blind: nothing on the page says which version the app made, and that one isn't always on the
// same side. The words over a video say what is there and nothing about which is better. With a
// pick is saved what was shown where, which one was the app's, how much of each was watched,
// and what happens between the two (`facts`): "earlier" or "longer" alone says nothing about when.
//
// "I don't like this clip" is a vote on the clip, not an answer to the question: it's saved and
// counted by itself (`about`, `counts`), so it never says anything about where a clip starts or ends.
//
// Both versions play from the recording, one after the other, each to its end: no video is made.
const Dial = (() => {
  const USED = true; // the one switch
  const CLIPS = 5, FEW = 3, OF_A_GAME = 2; // so many are asked, not for fewer than FEW, and so many of one game
  const WORDS = ["", "one", "two", "three", "four", "five"], num = (n) => WORDS[n] || n;
  const secs = (n) => `${n} second${n === 1 ? "" : "s"}`, cap = (w) => w[0].toUpperCase() + w.slice(1);
  const CLIP = ["Nothing special happens", "It's not really my play", "Hard to tell what's going on"]; // why they don't like a clip, whatever the topic
  // Every topic: the card, its first page, the question, what one version is (`line`), the
  // reasons to tap, and what a pick is called at the end. n: how many clips.
  const TOPICS = {
    start: {
      card: (n) => `We're still working out where clips should start. Help us with ${n} of yours, then send us your picks.`,
      more: (n) => `Thanks for your last picks. There are ${n} new clips of yours to pick from.`,
      first: (n) => ["The app decides where each clip starts, and it doesn't always get it right.", `Watch two versions and pick the better start. ${cap(n)} clips, a few minutes.`],
      ask: "Which one starts better?", sub: "Same fight, different start. Some people like the build-up, others want to get straight to the action.",
      line: starts, told: (s) => `Starts ${Math.round(s.same)} s before your first elim`,
      why: {
        long: ["I was already fighting there", "Makes no sense without it", "Later feels too sudden"],
        short: ["I wasn't fighting before that", "I'm just running before that", "It gets going faster"],
        clip: CLIP, both: [],
      },
      file: "It also includes which starts you liked better, and why.",
    },
    // The versions have the same start here, and an end each (to_ms). same: seconds after the last thing they did.
    end: {
      card: (n) => `We're working out where clips should end. Help us with ${n} of yours, then send us your picks.`,
      more: (n) => `Thanks for your picks last time. This time it's about where clips should end. We picked ${n} of yours.`,
      first: (n) => ["Showcase decides where each clip ends, and it doesn't always get it right.", `Watch two versions of each clip and pick the better ending. ${cap(n)} clips, it takes a few minutes.`],
      ask: "Which one ends better?", sub: "It's the same clip with two endings. You only see the last few seconds, and there's no wrong answer.",
      line: (c, k) => c.starts[k].line, told: (s) => s.line.replace(/\.$/, ""),
      why: {
        long: ["I want to see how it turns out", "It was still going on", "The other one stops too suddenly"],
        short: ["Nothing happens after that", "The rest is too slow", "The best part is over by then"],
        clip: CLIP, both: [],
      },
      file: "It also includes which endings you liked better, and why.",
    },
  };
  const LOW = 30, FELL = 100, NEARLY = 10; // health: down to LOW, and by FELL, is nearly taken down; at NEARLY a start has almost none
  const APART = 3; // versions so many seconds apart differ
  // What is there between an earlier start and the next one, the one to name first.
  // marks: [kind, seconds from the first elim, health after a hit], all from what the app read.
  const SEEN = [["revived", "you get revived"], ["revive", "you revive a teammate"], ["assist", "you get an assist"], ["nearly", "you're almost taken down"], ["mate_down", "a teammate goes down"], ["hurt", "you get hit"]];
  const order = (c) => c.starts.map((x) => x.same).sort((a, b) => a - b);
  const ends = (c) => c.starts.every((s) => s.to_ms != null); // versions with an end each
  const inside = (c, from, to) => c.marks.filter(([, t]) => t >= -from && t < -to);
  // One start in words: plain facts, about as long as the other one, and nothing about which is
  // better, or they'd pick the words. The latest start by itself, the others by how much earlier.
  function starts(c, k) {
    const s = c.starts[k], all = order(c), last = all[0];
    if (s.same === last) {
      const just = c.marks.find(([m, t]) => (m === "revive" || m === "assist") && t <= .5 - last && t >= -last - 4)?.[0];
      return s.hp <= NEARLY && last > 5 ? `Starts ${secs(Math.round(last))} before your first elim, with ${s.hp} health left.` : last <= 5 ? "Starts right before your first elim." : just ? `Starts right after you ${just === "revive" ? "revive a teammate" : "get an assist"}.` : `Starts ${secs(Math.round(last))} before your first elim.`;
    }
    const near = inside(c, s.same, all[all.indexOf(s.same) - 1]), hits = near.filter(([m]) => m === "hurt").map(([, , hp]) => hp), here = near.map(([m]) => m);
    if (Math.min(...hits) <= LOW && hits[0] - Math.min(...hits) >= FELL) here.push("nearly");
    const what = SEEN.find(([m]) => here.includes(m))?.[1];
    return `Starts ${secs(Math.round(s.same - last))} earlier${s.hp <= NEARLY ? `, with ${s.hp} health left` : what ? `, before ${what}` : ""}.`;
  }
  // Two versions: the app's own, and of the others the one furthest from it. Only if they really
  // differ: something happens between the two, or they are APART. Null: nothing to ask about this clip.
  function worth(c) {
    if (ends(c)) return c; // the app looked for two that differ
    const own = c.starts.find((s) => s.id === c.now), far = (s) => Math.abs(s.same - own.same); if (!own) return null;
    const other = c.starts.filter((s) => s !== own && (far(s) >= APART || inside(c, Math.max(s.same, own.same), Math.min(s.same, own.same)).length)).sort((a, b) => far(b) - far(a))[0];
    return other ? { ...c, starts: c.starts.filter((s) => s === own || s === other) } : null;
  }
  // The ones to ask about, of all that could be (the newest game first, its best clip first): of
  // as many games as there are, then a second one of each, and those of games since the last
  // round before any older one. had: the keys of the ones asked before. None at all when there are too few.
  function choose(all, had = []) {
    const old = had.map((k) => [k.slice(0, k.lastIndexOf(":")), Number(k.slice(k.lastIndexOf(":") + 1))]), was = (c) => old.some(([id, at]) => id === c.id && Math.abs(at - c.at_ms) < 2000);
    const nth = {}, late = (c) => c.fresh === false, plain = (c) => ends(c) && !c.marks.length, // endings: where something happens between the two before a few seconds more or less
      l = all.filter((c) => !was(c)).map(worth).filter(Boolean).map((c) => [(nth[c.id] = (nth[c.id] || 0) + 1), c]).filter(([n]) => n <= OF_A_GAME).sort((a, b) => late(a[1]) - late(b[1]) || plain(a[1]) - plain(b[1]) || a[0] - b[0]).slice(0, CLIPS).map(([, c]) => c);
    return l.length < FEW ? [] : sides(l);
  }
  // What goes on from what the app kept (s, see `d`): the round they are in, or a new one with
  // clips never asked before. all: the clips there could be, ready: enough games since the last
  // round, there: can it still be watched? Null: nothing to ask, and nothing picked before.
  function turn(s, all, ready, there) {
    const l = s.clips || [], left = !s.over && l.some((c) => there(c) && s.picks?.[keyOf(c)]?.pick == null), as = (more) => ({ topic: "start", round: 1, ask: "", no_on: null, over: false, read: false, shown: 0, asked: [], ...s, picks: s.picks || {}, clips: l, ...more });
    if (s.ask !== "never") {
      if (left) return as(ready && s.ask === "later" ? { ask: "" } : {});
      const asked = [...new Set([...(s.asked || []), ...Object.keys(s.picks || {}), ...l.map(keyOf)])], clips = ready || (s.ask === "later" && !l.length) ? choose(all, asked) : [];
      if (clips.length) return as({ topic: "end", clips, asked, over: false, read: false, ask: ready ? "" : s.ask, ...(l.length ? { round: (s.round || 1) + 1, shown: 0, no_on: null } : {}) });
    }
    return l.length ? as() : null;
  }
  // Who just likes the left one better says nothing about starts: so the app's is about as often
  // on the left as on the right, and the earlier one too.
  function sides(l) {
    const from = Math.floor(l[0].at_ms / 1000), all = 1 << l.length, off = (n) => Math.abs(n - l.length / 2);
    const put = (way) => l.map((c, i) => { const [a, b] = c.starts, own = a.id === c.now ? [a, b] : [b, a]; return { ...c, starts: (way >> i) & 1 ? own : own.reverse() }; });
    const uneven = (x) => off(x.filter((c) => c.starts[0].id === c.now).length) + off(x.filter((c) => c.starts[0].same > c.starts[1].same).length);
    return Array.from({ length: all }, (_, i) => put((from + i) % all)).reduce((a, b) => (uneven(b) < uneven(a) ? b : a));
  }
  // What goes in the file with a pick, beside the pick: enough to see when an earlier start is
  // better. saw: seconds watched of each version. met: every one was watched up to where they become the same.
  function facts(c, saw) {
    const all = order(c), n = all.length, r1 = (x) => Math.round(x * 10) / 10;
    if (ends(c)) return {
      shown: c.starts.map((s) => s.id), app: c.now, ends: c.starts.map((s) => ({ id: s.id, s_after_first_elim: r1(s.same) })),
      between: c.marks.map(([what, t]) => ({ what, s_after_first_elim: r1(t) })),
      watched_s: watched(c, saw), met: c.starts.every((s, k) => (saw[k] || 0) >= (s.to_ms - s.from_ms) / 1000 - .5),
    };
    return {
      shown: c.starts.map((s) => s.id), app: c.now, starts: c.starts.map((s) => ({ id: s.id, s_before_first_elim: r1(s.same), health: s.hp ?? null })),
      between: inside(c, all[n - 1], all[0]).map(([what, t, hp]) => ({ what, s_before_first_elim: r1(-t), ...(hp == null ? {} : { health: hp }) })),
      watched_s: watched(c, saw), met: c.starts.every((s, k) => (saw[k] || 0) >= Math.max(1, s.same - all[0] - .5)),
    };
  }
  const watched = (c, saw) => Object.fromEntries(c.starts.map((s, k) => [s.id, Math.round(saw[k] || 0)]));
  // One pick as it goes in the file. A vote on the clip has nothing about its starts beside it.
  const saved = (c, pick, say, sorts, saw, of) => (pick === "clip" ? { about: "clip", pick: "dislike", say, sorts, watched_s: watched(c, saw) } : { about: of, pick, say, sorts, ...facts(c, saw) });
  // What the picks say, on top of the file: the answers to the question, and the clips they don't like, apart.
  function counts(picks) {
    const l = Object.values(picks), said = l.filter((p) => p.pick != null && p.about !== "clip"), n = (f) => said.filter(f).length;
    return { answers: { the_apps: n((p) => p.pick === p.app), the_other: n((p) => p.pick !== "both" && p.pick !== p.app), both: n((p) => p.pick === "both") }, clips_not_liked: l.filter((p) => p.about === "clip").length };
  }
  // All of it as it goes with the feedback: plain lines, made of numbers and what they typed.
  // No names, no folders: a game by when it was played, a clip by when its first elim was.
  // One round under the other.
  function lines(picks) {
    const l = Object.entries(picks).filter(([, p]) => p.pick != null), of = (p) => p.round || 1, all = [...new Set(l.map(([, p]) => of(p)))].sort((a, b) => a - b);
    return all.map((n) => (all.at(-1) > 1 ? `Round ${n}\n` : "") + round(Object.fromEntries(l.filter(([, p]) => of(p) === n)))).join("\n\n");
  }
  function round(picks) {
    const l = Object.entries(picks);
    const { answers: a, clips_not_liked: no } = counts(picks), two = (n) => String(n).padStart(2, "0"), day = (t) => { const x = new Date(t); return `${x.getFullYear()}-${two(x.getMonth() + 1)}-${two(x.getDate())} ${two(x.getHours())}:${two(x.getMinutes())}:${two(x.getSeconds())}`; };
    const end = l.some(([, p]) => p.about === "end"), which = end ? "end" : "start";
    const of = (p, id) => { if (p.ends) return `${p.ends.find((x) => x.id === id).s_after_first_elim} s after the first elim`; const s = p.starts.find((x) => x.id === id); return `${s.s_before_first_elim} s before the first elim${s.health == null ? "" : ` (${s.health} health)`}`; };
    return [`The app's ${which}: ${a.the_apps}. The other one: ${a.the_other}. Both are fine: ${a.both}. Clips they don't like: ${no}.`, ...l.map(([key, p], i) => {
      const at = `${i + 1}. First elim ${day(Number(key.slice(key.lastIndexOf(":") + 1)))}: `, said = p.say?.trim() ? ` They say: ${p.say.trim()}` : "";
      if (p.about === "clip") return `${at}they don't like this clip.${said}`;
      const saw = p.shown.map((id) => p.watched_s[id] + " s").join(" and "), other = p.shown.find((id) => id !== p.app), left = p.shown[0] === p.app;
      return `${at}${p.pick === "both" ? "both are fine" : p.pick === p.app ? `the app's ${which}` : `the other ${which}`}. App's: ${of(p, p.app)}, on the ${left ? "left" : "right"}. Other: ${of(p, other)}. Between them: ${p.between.map((b) => `${b.what.replace("_", " ")} ${b.s_before_first_elim ?? b.s_after_first_elim} s${b.health == null ? "" : ` (${b.health} left)`}`).join(", ") || "nothing known"}. Watched ${saw}${p.met ? "" : p.ends ? ", not both to the end" : ", not both up to where they are the same"}.${said}`;
    })].join("\n");
  }
  const kind = (c, pick) => { const l = order(c), at = c.starts.find((s) => s.id === pick)?.same; return at == null ? pick : at === l[0] ? "short" : "long"; };
  // Another pick has other reasons: the ones tapped for the last one go, their own words stay.
  const kept = (line, of, why = topic().why) => line.split(". ").filter((x) => why[of].includes(x) || !Object.values(why).flat().includes(x)).join(". ");
  const tapped = (line, t) => { const l = line.split(". ").map((x) => x.trim()).filter(Boolean); return (l.includes(t) ? l.filter((x) => x !== t) : [...l, t]).join(". "); };
  // d: { topic, clips: [{ id, at_ms, to_ms, now, marks, starts: [{ id, from_ms, same, hp }] }], ask: "" | "later" | "never", no_on: the day of "Not now", round, over, shown: how often the card was there, asked: [key] of earlier rounds, read, picks: { key: { pick, say, round, ...facts } } }
  // read: its first page was shown. same: seconds before the first elim. now: the version the app
  // made. asked: the clips are being fetched, with which games there were then. up: the card is on screen, and counted.
  let d = null, asked = null, up = false, saving = Promise.resolve();
  let cur = null; // while it's open: { el, page, hero, back, i, vids, on, seen, saw, at, going }: vids: the players of the versions (Footage), seen: which have played, saw: how many seconds of each, going: the clock to the next clip
  const topic = () => TOPICS[d?.topic || "start"];
  const keyOf = (c) => `${c.id}:${c.at_ms}`;

  // ---- what is known without a page ----
  const mine = (c) => { const p = d.picks[keyOf(c)]; return p?.about === "clip" ? { ...p, pick: "clip" } : p; }, done = (c) => mine(c)?.pick != null;
  const count = () => d.clips.filter(done).length;
  const moment = (c) => { const s = (state.sessions || []).find((x) => x.id === c.id), m = s?.moments?.find((x) => Math.abs(x.at_ms - c.at_ms) < 2000); return m ? { s, m } : null; };
  // Can both of its starts be watched? A saved highlight has only its own.
  const plays = (c) => { const x = moment(c); return !!x?.m.watch && !x.s.footage_deleted; };
  // Those whose game is still there: with a pick, or with a video to pick from.
  const here = () => d.clips.filter((c) => moment(c) && (done(c) || plays(c)));
  // The clip that is next: the first without an answer after `i`, or the end.
  function after(clips, picked, i) { for (let k = i + 1; k < clips.length; k++) if (!picked(clips[k])) return k; return -1; }
  // What plays by itself when start `k` of `n` has come to its end: the next one, once, while nothing is picked. -1: none.
  const goesOn = (k, n, seen, picked) => (!picked && k + 1 < n && !seen.has(k + 1) ? k + 1 : -1);
  const NAMES = { both: "Both are fine", clip: "I don't like this clip" };
  // A pick at the end. Not how it is beside the app's: that would be a hint for the next one.
  const told = (c, pick) => (pick == null ? "Skipped" : NAMES[pick] || topic().told(c.starts.find((s) => s.id === pick)));
  // Once they began, or said never, the clips stay the ones they are; after "Not now" it asks about newer ones.
  // counted: from now on the games count for the next round.
  const save = (counted = false) => (saving = invoke("dial_save", { asked: { topic: d.topic, round: d.round, ask: d.ask, no_on: d.no_on, over: !!d.over, read: !!d.read, shown: d.shown, asked: d.asked, clips: d.read || d.ask === "never" ? d.clips : [], picks: d.picks }, lines: lines(d.picks), counted }).catch((e) => toast(esc(e))));
  // From now on the clip starts where they picked, on every page. Null: where the app says.
  async function starts_at(c, from) {
    try { await invoke("dial_pick", { id: c.id, atMs: c.at_ms, fromMs: from }); } catch (e) { return toast(esc(e)); }
    const to = from ?? c.starts.find((s) => s.id === c.now).from_ms, same = (id, l) => id === c.id && (l || []).forEach((m) => { if (Math.abs(m.at_ms - c.at_ms) < 2000) m.start_ms = to; });
    (state.sessions || []).forEach((s) => same(s.id, s.moments)); BestMoments.forget(c.id);
  }

  // ---- the card, on Home and on Highlights, and the line beside "Beta" ----
  const load = () => {
    const n = (state.sessions || []).filter((s) => !s.reading && !s.reading_again).map((s) => s.id + (s.footage_deleted ? "-" : "")).join(); if (!USED || cur || !n || state.status?.game_running) return Promise.resolve();
    if (asked?.n !== n) { const mine = (asked = { n, got: saving.then(() => invoke("dial_in")).catch(() => null).then((got) => {
      if (asked !== mine) return; if (!got || cur) { if (cur) asked = null; return; } const to = turn(got.state || {}, got.clips || [], got.ready, plays); if (!to) return;
      d = to; setTimeout(updateLive);
    }) }); }
    return asked.got;
  };
  // Whether it asks. The same on both pages, so an answer on one counts on the other.
  function asks() { const yes = !!d && !!state.sessions && !!state.mapArt && !state.status?.game_running && !d.over && !d.ask && here().length > 0; if (!yes) up = false; return yes; }
  // The card is drawn: once more, every time they come to a page with it.
  function showed() { if (!Seen.now()) up = false; else if (!up) { up = true; d.shown++; save(); } }
  function words() {
    const l = here(), rest = l.filter((c) => !done(c)), all = l.length, n = all - rest.length;
    return { n, title: "Help us make better highlights", text: n ? `${n} of ${all} are done. ${rest.length > 1 ? "Pick up where you left off?" : rest.length ? "There's one left." : "All that's left is to send them."}` : topic()[Object.values(d.picks).some((p) => p.pick != null) ? "more" : "card"](num(all)), x: moment(rest.at(-1) || l[0]) }; // the first one is mostly the large highlight on Home already
  }
  const art = (x) => esc(mapVars(mapLook(x.s.map, x.s.id)));
  const buttons = (n) => `<button class="btn primary" data-dial="go">${n ? "Carry on" : "Help out"}</button><button class="btn" data-dial="later">Not now</button><button class="btn" data-dial="never">Don't ask again</button>`;
  // Home: under its messages, with a picture of the clip it asks about. It goes before "How did
  // the app do?", which comes back every night.
  function home(others) {
    load(); if (!asks()) return false;
    showed(); const { n, title, text, x } = words();
    others.push(`<div class="dl-ask"><i class="shot" style="${art(x)}"></i><div><h2>${title}</h2><p>${text}</p><div class="hm-go">${buttons(n)}</div></div></div>`);
    setTimeout(() => { const i = $(".dl-ask .shot:not([data-has])"); if (i) { i.dataset.has = ""; BestMoments.pictures([[i, x]]); } });
    return true;
  }
  const LINE = () => ` <button class="st-link" id="hs-help" data-dial="go">${d.over ? "See your picks" : "Help us get them right"}</button>`;
  // Highlights: above the list, and not beside "Keep this one?".
  async function page() {
    await load(); const top = $("#hs-soon"), beta = $(".hs-beta span"); if (!d || !beta) return;
    // With the highlights under each game there is only the line, on Games: Home asks.
    if (BestMoments.together()) { $("#hs-help")?.remove(); if (here().length) beta.insertAdjacentHTML("beforeend", LINE()); return; }
    if (!top) return;
    const shows = asks() && !top.firstChild; $("#hs-dial")?.remove(); $("#hs-help")?.remove(); if (!here().length) return;
    if (!shows) { beta.insertAdjacentHTML("beforeend", LINE()); return; }
    showed(); const { n, title, text, x } = words();
    top.insertAdjacentHTML("afterend", `<div id="hs-dial" class="hs-soon"><i class="shot" style="${art(x)}"></i><div><b>${title}</b><p>${text}</p></div>${buttons(n)}</div>`);
    BestMoments.pictures([[$("#hs-dial i"), x]]);
  }
  const again = () => { page(); updateLive(); };
  // Enough asked for tonight, also about how the app did.
  const enough = () => { try { localStorage.setItem("fr.asked", BestMoments.nights(state.sessions)[0].date); } catch {} };
  function answer(how) {
    if (how === "go") return open();
    const x = new Date(), two = (n) => String(n).padStart(2, "0"); d.no_on = how === "later" ? `${x.getFullYear()}-${two(x.getMonth() + 1)}-${two(x.getDate())}` : null; d.ask = how; save(true); enough(); again();
    toast(`OK. If you change your mind, you'll find it next to "Beta" on the ${BestMoments.together() ? "Games" : "Highlights"} page.`);
  }
  if (USED && typeof window !== "undefined") {
    document.addEventListener("click", (e) => { const b = e.target.closest?.("[data-dial]"); if (b) answer(b.dataset.dial); });
    window.addEventListener("hashchange", () => { up = false; leave(); });
  }
  // Settings, Feedback: what's in the file.
  const row = (make) => (d && Object.values(d.picks).some((p) => p.pick != null) ? make("Your picks", topic().file) : make("Help us make better highlights", "It also includes how often you were asked, and whether you did it."));
  // ---- open ----
  function open() {
    if (cur || !here().length) return; d.clips = here(); Over.open(close); const host = $("#app"), page = host.firstElementChild, el = document.createElement("div"), hero = $(".hm-hero video"); Banner.hold(true); hero?.pause();
    cur = { el, page, hero, back: document.activeElement, i: -1, vids: [], on: 0, seen: new Set() };
    el.className = "hl-play"; el.tabIndex = -1; el.setAttribute("role", "dialog"); el.setAttribute("aria-modal", "true"); el.setAttribute("aria-label", "Help us make better highlights");
    host.append(el); page.inert = true; Motion.anim(el, [{ opacity: 0 }, { opacity: 1 }]);
    Sound.muted = !!viewPrefs.get("muted"); Sound.onChange = heard; document.onkeydown = keys;
    const i = d.over ? -1 : after(d.clips, done, -1); i < 0 ? end() : d.read ? show(i) : first(i);
  }
  const shutter = () => `<button class="pc-btn" id="dl-x" title="Close (Esc)" aria-label="Close">${ICON.close}</button>`;
  // Once per topic: what a highlight is for, why we ask, and what there is to do.
  function first(i) {
    const { el } = cur, x = moment(d.clips[i]); cur.i = -1;
    el.innerHTML = `<div class="page dl first"><div class="dl-x"><span></span>${shutter()}</div><div class="dl-first"><div><h1>Help us make better highlights</h1><p>A highlight should show your best moments, with just enough around them to make sense.</p>${topic().first(num(d.clips.length)).map((p) => `<p>${p}</p>`).join("")}<button class="btn primary" id="dl-go">Let's go</button></div><i class="shot" style="${art(x)}"></i></div></div>`;
    BestMoments.pictures([[$(".shot", el), x]], el); $("#dl-x", el).onclick = close; $("#dl-go", el).onclick = () => { d.read = true; if (d.ask === "later") d.ask = ""; save(); show(i); }; $("#dl-go", el).focus({ preventScroll: true });
  }
  function shut() { stay(); for (const f of cur?.vids || []) { f.v.onplay = f.v.onpause = f.onStop = null; f.onTime = f.onGap = () => {}; f.destroy(); } if (cur) cur.vids = []; }

  // One clip, its versions side by side.
  async function show(i) {
    shut(); const { el } = cur, c = d.clips[i], x = moment(c); cur.i = i; cur.seen = new Set(); cur.saw = c.starts.map(() => 0);
    el.innerHTML = `<div class="page dl"><div class="dl-x"><small>Feedback, clip ${i + 1} of ${d.clips.length}</small><button class="pc-btn" id="dl-prev" title="Previous clip" aria-label="Previous clip" ${i ? "" : "hidden"}>${ICON.prev}</button><span></span>${shutter()}</div>
      <h1 title="${esc(x.m.title)}, ${esc(Game.nameOf(x.s))}, ${esc(Showcase.day(x.s))}">${topic().ask}</h1><p class="dl-sub">${topic().sub}</p>
      <div class="dl-two">${c.starts.map((s, k) => `<div class="dl-c"><p>${esc(topic().line(c, k))}</p><div class="hl-pic"><div class="rl"><video preload="auto" playsinline></video></div><button class="dl-t" title="Play this one (${k + 1})" aria-label="Play version ${k + 1}">${ICON.play}</button></div><button class="btn" data-pick="${s.id}"></button></div>`).join("")}</div>
      <div class="dl-do"><button class="btn" data-pick="both"></button><button class="btn" data-pick="clip"></button><p>Your picks help us make better clips in a future update.</p><input type="text" id="dl-say" maxlength="300" autocomplete="off" aria-label="Why?"><button class="btn" id="dl-next"></button></div>
      <div class="dl-why"></div></div>`;
    $$("[data-pick]", el).forEach((b) => (b.onclick = () => pick(NAMES[b.dataset.pick] ? b.dataset.pick : Number(b.dataset.pick))));
    const line = $("#dl-say", el), more = $(".dl-why", el); line.value = mine(c)?.say || "";
    line.oninput = () => { stay(); d.picks[keyOf(c)] = { ...d.picks[keyOf(c)], say: line.value }; save(); why(); }; line.onfocus = more.onpointerenter = stay; more.onpointerleave = () => soon(3000);
    $("#dl-next", el).onclick = next; $("#dl-prev", el).onclick = () => show(i - 1); $("#dl-x", el).onclick = close;
    cur.on = 0; controls(); paint(); el.scrollTop = 0; el.focus({ preventScroll: true });
    // Its files stay as they are while they play.
    await invoke("showing_game", { id: c.id }).catch(() => {}); const v = await BestMoments.view(x.s); if (cur?.el !== el || cur.i !== i || cur.vids.length) return;
    // Only the game, unless it was all recorded as one sound.
    Sound.even(v.gains); Sound.as(v.chunks.some((f) => f.whole_sound) ? "all" : "game");
    cur.vids = $$("video", el).map((film, k) => {
      const { from_ms: from } = c.starts[k], pic = film.closest(".hl-pic"), f = new Footage(film, v.chunks, (abs) => time(k, abs), (why) => { $(".rl-say", pic)?.remove(); if (why) pic.insertAdjacentHTML("beforeend", `<p class="rl-say">${why}</p>`); });
      const to = c.starts[k].to_ms ?? c.to_ms; f.range = [from, to]; f.home = from; f.onStop = () => over(k); film.onplay = icons; film.onpause = () => { icons(); if (atEnd(k)) over(k); };
      const press = () => { stay(); k === cur.on && cur.seen.size ? toggle() : play(k); }; film.parentNode.onclick = $(".dl-t", pic).onclick = press; film.parentNode.ondblclick = full;
      if (f.chunks.some((x) => x.start_ms < to && x.end_ms > from)) f.seek(from, false); else f.onGap("This video is no longer available.");
      return f;
    });
    front(0);
    if (!calm()) play(0); // one after the other, by themselves, each to its end
  }
  // The reasons, once something is picked.
  function why() {
    const c = d.clips[cur.i], p = mine(c)?.pick ?? null, row = $(".dl-why", cur.el), line = $("#dl-say", cur.el), on = line.value.split(". ");
    row.innerHTML = p == null ? "" : topic().why[kind(c, p)].map((t) => `<button aria-pressed="${on.includes(t)}">${esc(t)}</button>`).join("");
    $$("button", row).forEach((b, k) => (b.onclick = () => { line.value = tapped(line.value, b.textContent); line.oninput(); $$("button", row)[k].focus({ preventScroll: true }); soon(1800); }));
  }
  // The next clip by itself, once there is a pick, nothing plays, and they aren't writing: a clip
  // takes one click. Pressing play, writing or going to the reasons stops the clock.
  function soon(ms) {
    stay(); if (!cur || calm() || d.over || mine(d.clips[cur.i])?.pick == null || cur.vids[cur.on]?.v.paused === false || document.activeElement?.id === "dl-say") return;
    const b = $("#dl-next", cur.el); b.style.setProperty("--ms", ms + "ms"); b.classList.add("goes"); cur.going = setTimeout(next, ms);
  }
  function stay() { if (!cur) return; clearTimeout(cur.going); $("#dl-next", cur.el)?.classList.remove("goes"); }
  function front(k) { cur.on = k; cur.vids.forEach((f, j) => { if (j !== k) f.v.pause(); }); $$(".hl-pic", cur.el)[k].append($(".hl-c", cur.el)); heard(); icons(); }
  function play(k) { const f = cur.vids[k]; if (!f?.chunks.length) return; if (document.fullscreenElement && k !== cur.on) document.exitFullscreen().catch(() => {}); front(k); cur.seen.add(k); cur.at = f.home; f.seek(f.home, true); time(k, f.home); }
  const calm = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
  function toggle() { const f = cur.vids[cur.on]; if (!f) return; cur.seen.add(cur.on); f.toggle(); }
  function time(k, abs) {
    if (!cur || k !== cur.on || abs == null) return; const [from, to] = cur.vids[k].range, by = (abs - cur.at) / 1000; if (by > 0 && by < 1.5) cur.saw[k] += by; cur.at = abs; // a jump on its line isn't watching
    $(".hl-bar i", cur.el).style.width = Math.max(0, Math.min(1, (abs - from) / (to - from))) * 100 + "%";
  }
  // Its video is over there, not only one file of it.
  const atEnd = (k) => { const f = cur?.vids[k], last = f?.chunks.findLast((x) => x.start_ms < f.range[1]); return !!last && f.abs() >= Math.min(f.range[1], last.end_ms) - 120; };
  // One has come to its end, and only then the next one starts, or the next clip.
  function over(k) { if (!cur || k !== cur.on) return; const next = calm() ? -1 : goesOn(k, cur.vids.length, cur.seen, mine(d.clips[cur.i])?.pick != null); if (next >= 0) return play(next); icons(); soon(3500); }

  // What is picked, on the page.
  function paint() {
    const { el, i } = cur, c = d.clips[i], p = mine(c)?.pick ?? null;
    $$("[data-pick]", el).forEach((b) => { const id = b.dataset.pick, on = String(p) === id; b.textContent = (on ? "✓ " : "") + (NAMES[id] || "This one"); b.classList.toggle("primary", on); b.setAttribute("aria-pressed", on); });
    const go = $("#dl-next", el); go.textContent = d.over ? "Back" : p == null ? "Skip" : i + 1 < d.clips.length ? "Next clip" : "Finish"; go.classList.toggle("go", p != null);
    $("#dl-say", el).placeholder = p === "both" ? "Anything to add? You can leave it empty." : "Why? Click one or write your own, if you like.";
    $(".dl-do", el).classList.toggle("done", p != null); $$(".dl-c", el).forEach((e, k) => e.classList.toggle("mine", c.starts[k].id === p)); why();
  }
  function pick(p) {
    const c = d.clips[cur.i], line = $("#dl-say", cur.el); line.value = kept(line.value, kind(c, p)); // what plays, plays on
    d.picks[keyOf(c)] = { ...saved(c, p, line.value, moment(c)?.m.sorts || [], cur.saw, d.topic), round: d.round }; save(); paint(); soon(5000);
    if (!ends(c)) starts_at(c, c.starts.find((s) => s.id === p)?.from_ms ?? null);
  }
  function next() { const i = cur.i + 1; !d.over && i < d.clips.length ? show(i) : end(); }

  // The end: what they picked, and how it gets to us.
  function end() {
    shut(); const { el } = cur, n = count(), all = d.clips.length; cur.i = all; if (!d.over) { d.over = true; save(true); } let copied = false;
    el.innerHTML = `<div class="page dl end"><div class="dl-x"><small>Feedback</small><span></span>${shutter()}</div>
      ${n ? `<h1>Last step: send us your picks</h1><p class="dl-sub" role="status"></p><div class="dl-send"><button class="btn" id="dl-copy"></button><button class="btn" id="dl-done">Done</button></div><small>In the file: your picks, what you wrote and what happened in those fights. No video, no player names. Showcase sends nothing on its own. <a class="st-link" href="#/settings/say">What else is in it</a></small>` : `<h1>You skipped them all</h1><p class="dl-sub">Click one to look at it again.</p><div class="dl-send"><button class="btn primary" id="dl-done">Done</button></div>`}
      <h2>${n ? "Your picks" : "Your clips"}</h2><div class="hs-shelf">${d.clips.map((c, i) => { const x = moment(c); return `<div class="hs-tile"><button class="hs-clip" data-i="${i}" style="${art(x)}" title="Change it"><i class="shot"></i><span><b>${esc(x.m.title)}</b><small>${told(c, mine(c)?.pick)}</small></span></button></div>`; }).join("")}</div></div>`;
    const tiles = $$(".hs-clip", el); BestMoments.pictures(tiles.map((b, i) => [$("i", b), moment(d.clips[i])]), el); tiles.forEach((b, i) => (b.onclick = () => show(i)));
    const words = () => { if (!n) return; $(".dl-sub", el).innerHTML = copied ? "Copied. Now press <b>Ctrl+V</b> in your chat with the developer. Thank you!" : "This copies one small file. Paste it in your chat with the developer."; const b = $("#dl-copy", el); b.textContent = copied ? "Copy again" : "Copy feedback"; b.classList.toggle("primary", !copied); const f = $("#dl-done", el); f.hidden = !copied; f.classList.add("primary"); };
    words(); if (n) $("#dl-copy", el).onclick = async () => { try { await invoke("copy_feedback", { words: "" }); } catch (e) { return toast(esc(e)); } copied = true; enough(); words(); };
    $("#dl-done", el).onclick = $("#dl-x", el).onclick = close; el.scrollTop = 0; el.focus({ preventScroll: true });
  }

  function close() {
    if (!cur) return; Over.closed(); const { el, back, page: under, hero } = cur; if (document.fullscreenElement) document.exitFullscreen().catch(() => {}); leave();
    under.inert = false; Banner.hold(false); if (hero?.isConnected && hero.src) hero.play().catch(() => {}); again();
    const a = Motion.anim(el, [{ opacity: 1 }, { opacity: 0 }], { duration: Motion.dur("fast"), fill: "forwards" }), off = () => el.remove(); a ? a.finished.then(off, off) : off();
    if (back?.isConnected) back.focus({ preventScroll: true });
  }
  function leave() { if (!cur) return; shut(); Sound.onChange = null; Sound.as(null); invoke("showing_game", { id: null }).catch(() => {}); cur.el.inert = true; if (document.onkeydown === keys) document.onkeydown = null; cur = null; }

  // ---- the picture's buttons, and the keys ----
  function heard() { for (const f of cur?.vids || []) f.applySound(); }
  const loud = () => { viewPrefs.set("muted", Sound.muted); Sound.save(); heard(); icons(); };
  const mute = () => { Sound.muted = !Sound.muted; if (!Sound.muted && Sound.vol === 0) Sound.vol = .5; loud(); };
  const full = () => toggleFullscreen($$(".hl-pic", cur.el)[cur.on]);
  // The look of the montage's (ui/showcase.js), for the picture here.
  const CONTROLS = () => `<div class="hl-c"><button class="pc-btn" data-do="pp" title="Play or pause (Space)"></button><div class="hl-bar"><i></i></div><span class="vol"><button class="pc-btn" data-do="mute" title="Mute (M)"></button><input type="range" min="0" max="1" step="0.05" title="Volume" aria-label="Volume"></span><button class="pc-btn" data-do="fs" title="Full screen (F)">${ICON.fs}</button></div>`;
  function controls() {
    const { el } = cur; $(".hl-pic", el).insertAdjacentHTML("beforeend", CONTROLS());
    const bar = $(".hl-bar", el), range = $(".vol input", el), act = { pp: toggle, mute, fs: full };
    $$("[data-do]", el).forEach((b) => (b.onclick = (e) => { stay(); act[b.dataset.do](); if (e.detail) b.blur(); }));
    const seek = (e) => { const f = cur.vids[cur.on], r = bar.getBoundingClientRect(); stay(); if (!f) return; const [from, to] = f.range; f.seek(from + Math.max(0, Math.min(.99, (e.clientX - r.left) / r.width)) * (to - from), undefined, "drag"); };
    bar.onpointerdown = (e) => { bar.setPointerCapture(e.pointerId); seek(e); bar.onpointermove = seek; bar.onpointerup = bar.onpointercancel = () => (bar.onpointermove = null); };
    range.oninput = () => { Sound.vol = Number(range.value); Sound.muted = Sound.vol === 0; loud(); };
  }
  function drawn(still) {
    const { el } = cur, off = Sound.muted || Sound.vol === 0, r = $(".vol input", el);
    $('[data-do="pp"]', el).innerHTML = still ? ICON.play : ICON.pause; $$(".hl-pic", el).forEach((e, k) => e.classList.toggle("still", still && k === cur.on));
    $('[data-do="mute"]', el).innerHTML = ICON.vol(off ? 0 : Sound.vol < .5 ? 1 : 2); r.value = Sound.muted ? 0 : Sound.vol; r.style.setProperty("--v", r.value * 100 + "%");
  }
  function icons() { if (!cur?.vids.length) return; const still = cur.vids[cur.on].v.paused; drawn(still); $$(".dl-c", cur.el).forEach((e, k) => e.classList.toggle("plays", k === cur.on && !still)); $(".dl-two", cur.el).classList.toggle("busy", !still); }
  function keys(e) {
    if (!cur || e.ctrlKey || e.metaKey || e.altKey) return; const k = e.key.toLowerCase(), f = cur.vids[cur.on];
    if (e.target.id === "dl-say") { if (k === "escape" || k === "enter") { e.preventDefault(); e.target.blur(); } return; }
    if (k === "escape") { if (document.fullscreenElement) return; close(); }
    else if (!f) return;
    else if (k === " ") { if (e.target.closest("button")) return; stay(); toggle(); }
    else if (k === "enter") { if (e.target.closest("button") || mine(d.clips[cur.i])?.pick == null) return; next(); }
    else if (cur.vids[Number(k) - 1]) { stay(); play(Number(k) - 1); }
    else if ((k === "arrowleft" || k === "arrowright") && !e.target.matches("[type=range]")) { stay(); const on = k === "arrowright"; f.seek(Math.max(f.home, Math.min(f.range[1] - 200, f.abs() + (on ? 5000 : -5000))), undefined, on ? "on" : "back"); }
    else if (k === "m") mute(); else if (k === "f") full(); else return;
    e.preventDefault();
  }
  return { home, page, row, after, told, tapped, goesOn, kind, kept, turn, starts, worth, choose, facts, saved, counts, lines, TOPICS };
})();
if (typeof module !== "undefined") module.exports = { Dial };
