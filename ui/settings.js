// Settings: a menu on the left, one short row for each setting. A change is
// saved the moment it's made. The sizes come from the app (settings.rs).
const SettingsPage = (() => {
  const CAPS = [10, 20, 30, 40, 60, 80, 100, 150, 200, 300, 400];
  const LEVELS = { low: "Low", av1: "AV1", medium: "Medium", high: "High" }; // av1: only from a PC that can make it
  const SAID = { shots: "Add pictures of what you corrected", asks: "Ask me after a night of games", catchUp: "Finish my stats when the PC starts", pics: "Save extra pictures", split: "Keep the sounds apart", same: "Match the voices", stars: "Save my gold star clips", sharp: "Keep more in full quality", saved: "Save highlights in full quality", updates: "Updates itself" };
  // d: what the page knows. s: the settings; rates: the ways to save videos;
  // status: the app's; sessions: the games; older: what could still be made
  // smaller; folder: { free_gb }; full: a folder with more videos than the limit
  // allows: { dir, loses, used_gb }, now: it's in use already;
  // update: see updates.js.
  // ui: what is open or asked right now.
  let d = {}, ui = {};
  function use(data, more) { d = data; ui = { tab: "you", lower: null, folder: false, older: false, bench: false, diff: false, name: data.s?.player_name || "", mic: null, picks: data.s?.record_filter === "custom", ...more }; }

  // ------------------------------------------------------------- the pieces
  const row = (t, sub, ctl = "", { bad, say, acts = "" } = {}) => `<div class="se-row ${bad ? "bad" : ""}"><div class="se-line"><div class="se-t"><h3>${t}</h3>${sub ? `<p>${sub}</p>` : ""}</div>${ctl}</div>${say ? `<div class="se-say" role="status"><p>${say}</p>${acts}</div>` : ""}</div>`;
  const sw = (key, on, off) => `<button class="se-sw" role="switch" aria-checked="${!!on}" aria-label="${SAID[key]}" data-f="${key}" ${off ? "disabled" : ""}></button>`;
  const btn = (key, label, main) => `<button class="btn ${main ? "primary" : ""}" data-f="${key}">${label}</button>`;
  const btns = (...list) => `<div class="se-btns">${list.join("")}</div>`;
  const pick = (key, label, now, list) => `<select data-f="${key}" aria-label="${label}">${list.map(([v, l]) => `<option value="${v}" ${String(v) === String(now) ? "selected" : ""}>${l}</option>`).join("")}</select>`;
  const several = (n, one, many = one + "s") => `${n} ${n === 1 ? one : many}`;
  const gb1 = (n) => `${n.toFixed(1)} GB`;
  const little = (b) => (b < 1e6 ? "under 1 MB" : gb(b));

  // ------------------------------------------------------------- the video
  const now = () => d.rates?.now;
  // GB of a 20 minute game once saved, with its sound tracks.
  const small20 = (v, { s, rates } = d) => (v ? (v.gb_per_hour + (s.record_audio !== false && s.split_audio !== false ? (s.mic_device === "off" ? rates.tracks_no_mic : rates.tracks) : 0)) / 3 : 0);
  // GB less for a 20 minute game made smaller. Kept sharp, its best moments stay
  // as recorded: some 30% of a game, over 18 of the owner's.
  const less20 = (v) => (v?.smaller ? ((v.recorded.bitrate / 1e6 - v.mbps) * 0.45) / 3 : 0);
  const sharp = (by) => by.s.keep_sharp !== false;
  const perGame = (v = now(), by = d) => small20(v, by) + (sharp(by) ? 0.3 * less20(v) : 0);
  // The newest games stay as recorded then too (SHARP_GAMES in shrink.rs).
  const SHARP = 3;
  // Else only the best moments of the last evening's: of some three games.
  const LAST = 0.3 * SHARP;
  const fits = (cap, by = d) => {
    const v = by.rates?.now, one = v && perGame(v, by), full = v && small20(v, by) + less20(v); if (!one) return 0;
    if (!sharp(by)) return Math.max(Math.floor((cap - LAST * less20(v)) / one), Math.min(SHARP, Math.floor(cap / (one + 0.3 * less20(v)))));
    return cap < SHARP * full ? Math.floor(cap / full) : SHARP + Math.floor((cap - SHARP * full) / one);
  };
  // How many more go into so much free space.
  const more = (gb, by = d) => { const v = by.rates?.now, one = v && perGame(v, by); return one ? Math.max(0, Math.floor(gb / one)) : null; };
  const cap = () => ui.lower ?? d.s.storage_cap_gb;
  // The drive has less room than the limit: how much. Else null.
  const tight = (c) => { const s = d.status, room = s?.limit_gb; return room != null && room < Math.min(c, s.cap_gb ?? c) * 0.99 ? room : null; };
  const uniq = (list) => [...new Set(list)];
  // The choice nearest to what was picked: that one first, then the rest as it
  // was, and of two as near the closer height.
  function nearest(key, value) {
    const v = { ...now(), [key]: value }, off = (c) => (c[key] === value ? 0 : 100) + (c.height === v.height ? 0 : 10) + (c.fps === v.fps ? 0 : 5) + (c.quality === v.quality ? 0 : 1) + Math.abs(c.height - v.height) / 1e4;
    const c = [...d.rates.choices].sort((a, b) => off(a) - off(b))[0];
    return { height: c.height, fps: c.fps, quality: c.quality };
  }
  function games() {
    const s = d.s, which = `${ui.picks ? `${s.record_filter === "custom" ? `Now only ${esc((s.record_modes || []).join(", ") || "no mode at all")}. ` : ""}Modes you leave out get no video and no stats.` : "With only ranked, other modes get no video and no stats."}`;
    const list = [["all", "Every game"], ["ranked", "Only ranked"], ...(ui.picks ? [["custom", "My own pick"]] : [])];
    return row("Which games", which, `<div class="se-two" role="radiogroup" aria-label="Which games">${list.map(([k, l]) => `<button role="radio" aria-checked="${(s.record_filter || "all") === k}" data-f="games-${k}">${l}</button>`).join("")}</div>`);
  }
  // How videos are saved. Every choice says what a game takes with it.
  function quality() {
    const v = now(); if (!v) return "";
    if (v.quality == null) return row("What you chose earlier", `${v.height}p, ${v.fps} fps, ${gb1(perGame())} a game. It stays like this until you switch to the new choices.`, btn("switch", "Switch"));
    const r = v.recorded, all = d.rates.choices, a = (c) => (c ? `, ${gb1(perGame(c))} a game` : "");
    const heights = uniq(all.map((c) => c.height)).sort((a, b) => a - b), rates = uniq(all.filter((c) => c.height === v.height).map((c) => c.fps)).sort((a, b) => a - b), levels = all.filter((c) => c.height === v.height && c.fps === v.fps);
    const is = (o) => all.find((c) => Object.entries(o).every(([k, x]) => c[k] === x)), av1 = levels.some((c) => c.quality === "av1");
    return row("Resolution", `How sharp the picture is.${heights.includes(720) ? " At 720p, small text gets harder to read." : ""}`, pick("height", "Resolution", v.height, heights.map((h) => [h, h + "p" + a(is(nearest("height", h)))])))
      + (rates.length < 2 ? "" : row("Frame rate", r.fps === 120 || (r.height === 1440 && r.fps === 60) ? `It's recorded this way too, which can slow your game. <button class="se-link" data-f="tobench">Benchmark</button> shows how much.` : "Higher looks smoother. It's recorded this way too.", pick("fps", "Frame rate", v.fps, rates.map((f) => [f, f + " fps" + a(is(nearest("fps", f)))]))))
      + row("Quality", `Higher looks cleaner in busy fights.${av1 ? " AV1 looks close to Medium and takes a third less." : ""}`, pick("quality", "Quality", v.quality, levels.map((c) => [c.quality, LEVELS[c.quality] + a(c)])))
      + difference();
  }
  // When videos shrink, and what more in full quality costs. It can't come back,
  // so it's asked before that goes.
  function best() {
    const v = now(), on = sharp(d); if (!v?.smaller) return "";
    return row("Your chance to save a clip", "The best moments from the last time you played stay in full quality until you play again on another day. Until then you can export them at their best.")
      + row(SAID.saved, `Each takes up to ${clipGb(true)}. Off: they shrink like the rest, to ${clipGb(false)} at most.`, sw("saved", savedFull()),
        ui.saved ? { say: "This shrinks the highlights you've saved too. It can't be undone.", acts: btns(btn("dosaved", "Turn it off", true), btn("nosaved", "Leave it on")) } : {})
      + row(SAID.sharp, `Your newest 3 games, whole, and the best moments of every game. ${on ? "Takes" : "It would take"} about ${gb1(SHARP * 0.7 * less20(v))} more, plus ${gb1(0.3 * less20(v))} for each game.`, sw("sharp", on),
      ui.sharp ? { say: "This shrinks your newest games and the best moments of older ones. It can't be undone.", acts: btns(btn("dosharp", "Turn it off", true), btn("nosharp", "Leave it on")) } : {});
  }
  const usual = (r) => r.height === 1080 && r.fps === 30 && r.bitrate <= 16e6 * (d.rates.wide || 1);
  const recorded = () => { const r = now()?.recorded; return !r ? "" : row("Recorded at", `Your stats are read from this. Afterwards the video is saved as you picked under Storage.${usual(r) ? "" : " It's higher than usual because of what you picked there."}`, `<b class="se-plain" role="status">${r.height}p, ${r.fps} fps, ${Math.round(r.bitrate / 1e6)} Mbps</b>`); };
  function olderGames() {
    const v = now(), n = d.older?.games || 0, frees = d.older?.bytes || 0;
    return (!v?.smaller || !n || frees < 1e8 ? "" : row("Games you already have", `${several(n, "older game is", "older games are")} still full size.`, ui.older ? "" : btn("older", "Shrink them"), ui.older ? { say: `This frees about ${gb(frees)}. It can't be undone.`, acts: btns(btn("doolder", "Shrink them", true), btn("noolder", "Leave them")) } : {})) + shrunk();
  }
  // How far the shrinking is, as long as there is something to say about it.
  function shrunk() {
    const v = d.shrinking; if (!v || !(v.left || v.done.length)) return "";
    const saved = v.saved > 1e8 ? ` That saved ${gb(v.saved)}${v.left ? " so far" : ""}.` : "", g = v.now && v.game(v.now[0]);
    if (!v.left) return row("Shrunk videos", `${several(v.done.length, "game is", "games are")} smaller now.${saved}`, btn("togames", "See them"));
    return row("Shrinking videos", `${v.done.length} done, ${v.left} to go.${saved}<br>${v.paused ? "Paused while THE FINALS is open." : g ? `Now ${esc(g.map || "Unknown map")}, ${v.now[1]}%.` : "The next one starts in a moment."}`, btn("togames", "See them"));
  }
  // Two ways side by side (compare.js): closed until it's asked for.
  function difference() {
    if (!d.rates.choices.some((c) => c.smaller)) return "";
    const t = "See the difference", sub = "The same 5 seconds of your last game, saved in two ways.";
    if (d.status?.game_running) return row(t, "You can look at this while THE FINALS is closed.");
    return row(t, ui.diff === true ? `${sub} Drag the line. Click the picture to pause it.` : sub, ui.diff === true ? btn("nodiff", "Close") : btn("diff", "Compare"), typeof ui.diff === "string" ? { say: esc(ui.diff) } : {}).replace(/<\/div>$/, `${ui.diff === true ? '<div id="se-diff"></div>' : ""}</div>`);
  }

  // ------------------------------------------------------------- sound, room
  const soundOn = () => d.s.record_audio !== false;
  const listening = () => soundOn() && d.s.split_audio !== false && d.s.mic_device !== "off";
  // No sound from the mic: here just now, or in the last game until it's heard.
  const micQuiet = () => listening() && (ui.mic === "silent" || (ui.mic !== "heard" && !!d.micQuiet));
  function sound() {
    const apart = d.s.split_audio !== false;
    return (soundOn() ? "" : row("Sound is off", "Your videos have no sound at all.", btn("soundon", "Turn it on")))
      + row("Microphone", listening() ? "Say something: the bar moves when the app hears you." : "Your mic isn't recorded.", `<div class="se-mic"><select data-f="mic" id="f-mic" aria-label="Microphone" ${soundOn() && apart ? "" : "disabled"}></select><div id="f-mic-bar"></div></div>`).replace(/<\/div>$/, `<p class="se-note" id="f-mic-note" role="status"></p></div>`)
      + row(SAID.split, apart ? "Game, mic and the rest (Discord, music) get their own volume. Off: your mic isn't recorded." : "It's all one sound now, and your mic isn't recorded.", sw("split", apart, !soundOn()))
      + (listening() ? row(SAID.same, "You and your friends sound equally loud, in the replay and in clips. Your own volume sliders still work.", sw("same", d.s.same_level !== false)) : "");
  }
  // The next step of the limit, from any number it may stand on.
  const step = (c, by) => (by > 0 ? CAPS.find((x) => x > c) ?? c + 100 : c > CAPS.at(-1) + 100 ? c - 100 : [...CAPS].reverse().find((x) => x < c) ?? c);
  // A limit that keeps all of a full folder's videos, with room for new games.
  const raised = (f) => (f.used_gb == null ? 0 : CAPS.find((x) => x >= f.used_gb + 5 && x > d.s.storage_cap_gb) ?? Math.max(Math.ceil((f.used_gb + 5) / 100) * 100, d.s.storage_cap_gb));
  // How full it is, and what that means in games: the first thing on the page.
  function used() {
    const st = d.status, c = tight(cap()) ?? cap(), n = fits(c), has = st?.footage_gb ?? 0, after = has - (st?.soon_gb ?? 0), v = now();
    if (!v) return "";
    const some = after < has - 0.5 ? ` It goes down to about ${Math.round(after)} GB once the newest games are shrunk.` : "";
    return `<div class="se-used" role="status"><b>${has < 10 ? has.toFixed(1) : Math.round(has)} GB</b> of ${Math.round(c)} GB used<i><i style="width:${Math.min(100, (100 * has) / c).toFixed(1)}%"></i></i><p>${n ? `${tight(cap()) != null ? "The drive has room for" : `${cap()} GB holds`} about <b>${several(n, "game")}</b> of 20 minutes, ${gb1(perGame())} each.` : "That's too little room for one game."}${some}</p></div>`;
  }
  const limitRow = (sub, c = cap()) => row("Space for videos", sub, `<div class="se-step"><button class="btn" data-f="less" aria-label="Less space" ${step(c, -1) === c ? "disabled" : ""}>−</button><b aria-live="polite">${c} GB</b><button class="btn" data-f="more" aria-label="More space">+</button></div>`,
    ui.lower != null && ui.lose ? { say: `This removes your ${ui.lose === 1 ? "oldest video" : `${ui.lose} oldest videos`}.`, acts: btns(btn("lower", ui.lose === 1 ? "Remove it" : "Remove them", true), btn("nolower", ui.lose === 1 ? "Keep it" : "Keep them")) } : {});
  const limit = () => { const less = tight(cap()), older = (d.s.older_dirs || []).length, v = now(); return limitRow(`When it's full, the oldest video goes first. Stats, kept games and saved highlights stay.${less != null ? ` The drive has room for only ${gb(less * 1e9)} now.` : ""}${v?.smaller ? ` A new game takes ${gb1(small20(v) + less20(v))} until its stats are ready.` : ""}${older && !d.status?.folder_waits ? `<br>Games in your old folder${older === 1 ? " stay there and don't" : "s stay there and don't"} count.` : ""}`); };
  function folder() {
    const miss = d.status?.folder_missing, waits = !!d.status?.folder_waits, full = d.full;
    const free = d.folder?.free_gb, dir = esc(d.s.recordings_dir);
    return row("Where videos go", `<span class="se-path">${dir}</span>${free == null || miss ? "" : `, ${Math.round(free)} GB free`}${waits ? `<br>This changes ${d.status.game_running ? "once your game is over" : "in a few minutes, once the app is done with a video"}.` : ""}`, ui.folder || full ? "" : btn("folder", "Change"),
        full ? { say: `There are more videos ${full.now ? "here" : "there"} than your limit allows. ${full.loses === 1 ? "The oldest one would" : `The ${full.loses} oldest would`} be removed${full.now ? ", so none is until you choose" : ""}.`, acts: btns(raised(full) ? btn("fullmore", `Raise the limit to ${raised(full)} GB`, true) : "", btn("fullgo", full.loses === 1 ? "Remove it" : "Remove them"), full.now ? "" : btn("nofull", "Cancel")) }
        : ui.folder ? { say: "New games go there. The ones you have stay where they are, and in your list.", acts: btns(btn("browse", "Pick a folder", true), btn("nofolder", "Cancel")) }
        : miss ? { bad: true, say: `This folder can't be opened. New games go to ${esc(miss[1])} until its drive is back.`, acts: btn("retry", "Try again") } : {});
  }

  // The few that may be the highlight of their match.
  const savedFull = () => d.s.saved_sharp !== false;
  // A clip's video is in two pieces of two minutes, at most.
  const clipGb = (full) => { const v = now(), one = v && (small20(v) + (full ? less20(v) : 0)) / 5; return !one || (one > 0.4 && one < 0.6) ? "half a GB" : `${Math.ceil(one * 10) / 10} GB`; };
  const stars = () => row(SAID.stars, `Your truly great moments go to Saved by themselves, so you never lose them. Each takes up to ${clipGb(savedFull())}, and you can always take one off.`, sw("stars", d.s.save_stars !== false));

  // Everything the app keeps, biggest first, until it adds up.
  function space() {
    const v = d.space; if (!v) return row("What's using the space", d.space === null ? "This couldn't be counted right now." : "Counting…");
    const p = v.parts, games = (n) => several(n, "game"), size = little;
    const list = [
      ["Full-size videos", !now()?.smaller ? games(p.full.count) : sharp(d) ? "your newest games, and the best moments of older ones" : "your last best moments, and games not shrunk yet", p.full.bytes],
      ["Shrunk videos", games(p.small.count), p.small.bytes],
      ["Kept games and saved highlights", `${games(p.kept.count)}, never removed to make room`, p.kept.bytes],
      ["Clips you made", several(p.clips.count, "clip"), p.clips.bytes],
      ["Small pictures", "for the replay's timeline and for reading your stats", p.pictures.bytes],
      ["Stats and reports", "", p.stats.bytes],
      ["Extra pictures", "for when your stats come out wrong", p.extra?.bytes],
      ["Everything else in the folder", "like a recording that isn't a game yet", p.other.bytes],
      ["Your old folders", "", v.older],
    ].filter((l) => l[2] > 0).sort((a, b) => b[2] - a[2]), most = list[0]?.[2] || 1;
    return row("What's using the space", `<b>${gb(v.total + v.older)}</b> in all. The drive has ${gb(v.free)} free of ${gb(v.drive)}.`)
      + `<ul class="se-space">${list.map(([t, sub, b]) => `<li><span>${t}${sub ? ` <small>${sub}</small>` : ""}</span><i><i style="width:${Math.max(0.5, (100 * b) / most).toFixed(1)}%"></i></i><b>${size(b)}</b></li>`).join("")}</ul>`;
  }

  // ------------------------------------------------------------- startup
  const startup = () => row("How to start the game", "Double-click this on your desktop, every time. If you start it in Steam and this app isn't open, you get no video and no stats.", Marks.shortcut())
    + row("When it runs", "It opens with the game and stays out of the way. After you stop playing it finishes your stats, and then it closes itself.")
    + row(SAID.catchUp, "Only if a game is still waiting for its stats. The app closes itself when it's done.", sw("catchUp", d.s.catch_up));

  // ------------------------------------------------------------- advanced
  // The benchmark's result in words. `sway`: how far apart the
  // two can come out by chance, so a difference below it means nothing.
  function result(b) {
    if (b.with == null || b.without == null) return "The last one couldn't read the game's speed often enough. Turn on its performance overlay and keep playing rounds for the full 6 minutes.";
    const a = Math.round(b.with), o = Math.round(b.without), less = o - a;
    // More than a twentieth of the speed: what the app costs would drown in it.
    if (b.sway > b.without / 20 && Math.abs(b.without - b.with) <= b.sway) return "Your FPS jumped around too much to tell this time. Run it again.";
    return `Your game ran at <b>${a} FPS</b> while recording and <b>${o} FPS</b> while the app only watched. ${Math.abs(b.without - b.with) <= b.sway || less === 0 ? "That's no real difference: the game goes up and down by that much on its own." : less > 0 ? `So recording costs about ${less} FPS.` : "So recording cost nothing you could measure."} Watching may cost a little too, but the app can't read your FPS without it.`;
  }
  function bench() {
    const st = d.status, run = st?.overhead_test, wait = st?.benchmark_waiting, last = st?.benchmark, t = "Benchmark", sub = "Takes 6 minutes of play. The app switches its recording on and off, and compares your FPS. The game you do it in isn't kept: no stats and no video.";
    if (run) return row(t, sub, btn("benchstop", "Stop"), { say: `${esc(run)} Keep playing as usual. The time stops between rounds.` });
    if (wait) return row(t, sub, btn("benchstop", "Stop"), { say: "Ready. It starts in your next round." });
    if (ui.bench) return row(t, sub, "", { say: "First turn on the game's performance overlay, and turn off any FPS limit. The result shows up here.", acts: btns(btn("benchgo", "Start", true), btn("benchno", "Cancel")) });
    return row(t, sub, btn("bench", last ? "Run again" : "Run"), last ? { say: `${result(last)} <span class="se-when">${esc(when(last.at_ms).day)}</span>` } : {});
  }
  // Nothing at all where the app gets no updates.
  function version() {
    const u = d.update; if (!u) return "";
    const on = d.s.auto_update !== false, ready = u.state === "ready";
    return row(`Version ${esc(u.now)}`, Updates.line(u, on, !!d.status?.game_running), ready ? (u.asked ? "" : btn("updatenow", "Update now")) : u.state === "looking" ? "" : btn("checkupdate", "Check now"))
      + row(SAID.updates, "Only while you're not playing.", sw("updates", on));
  }
  // The app's own word: its version, whose work it's based on, its license.
  let own = "";
  globalThis.__TAURI__?.app?.getVersion().then((v) => { own = v; }).catch(() => {});
  const about = () => row("About", `Showcase${own && !d.update ? ` ${esc(own)}` : ""}. Based on Finals Replay by QuentinSoftpaw. Fan-made, not affiliated with Embark Studios.<br>It never touches the game: it records the window, like any screen recorder, and reads what is on screen.<br>Free software under the GNU GPL: whoever gave you the app can give you its source code too.`);

  const advanced = () => version()
    + row(SAID.pics, `For when your stats come out wrong, so we can see why. They show the whole game window between rounds, so chat and your friends' names can be in them. Takes up to ${d.s.diagnostics_cap_gb ?? 3} GB more.${d.s.diagnostics ? "<br>They're in the folder <b>diagnostics</b>, where your videos go." : ""}`, sw("pics", d.s.diagnostics),
      ui.pics ? { say: `This also deletes the pictures saved so far, ${little(ui.pics)}.`, acts: btns(btn("picsoff", "Turn it off", true), btn("picson", "Leave it on")) } : {})
    + recorded() + bench() + row("The app's own folder", "Your settings and the app's log, for when someone helping you asks for it.", btn("cfg", "Open"))
    + about();

  // ------------------------------------------------------------- feedback
  // What they type stays while the app is open. Nothing is sent: the app puts
  // one small text file on the clipboard, and they paste it.
  let words = "", shots = false;
  const feedback = () => `<div class="se-row"><label for="f-words"><h3>What works, and what doesn't?</h3></label><textarea id="f-words" data-f="words" rows="6" placeholder="Anything helps. For a wrong number, say which game it was." spellcheck="true"></textarea><div class="se-say" role="status"><p>${ui.sent ? "Copied. Go to our chat on Discord and press <b>Ctrl+V</b>." : "This copies one small text file for you to paste on Discord."}</p>${btns(ui.sent ? btn("seesent", "Show the file") : "", btn("copysay", ui.sent ? "Copy again" : "Copy feedback", true))}</div></div>`
    + row("What's in it", "What you typed, your last 10 games' stats and highlights with your thumbs up and down, what you corrected in them, your settings, your graphics card, how full the drive is and the app's log. No video or sound. Other players' names are taken out, except where you corrected one. The app never sends anything itself.")
    + row(SAID.shots, "One from the video for each spot you fixed, 8 at most. They show the whole screen, other players' names too.", sw("shots", shots))
    + row(SAID.asks, "One line on the home page, so you don't have to think of it.", sw("asks", d.s.ask_feedback !== false));

  // ------------------------------------------------------------- the page
  const nameRow = (note = true) => row("Your name in the game", "How the app finds your elims and deaths. You can leave out the # and the numbers.", `<input type="text" data-f="name" id="f-name" value="${esc(ui.name)}" aria-label="Your name in the game" autocomplete="off" spellcheck="false">`).replace(/<\/div>$/, `<p class="se-note" id="f-name-note" role="status">${ui.name.trim() || !note ? "" : NAME}</p></div>`);
  const holds = () => fits(tight(d.s.storage_cap_gb) ?? d.s.storage_cap_gb);
  const NAME = "Type your name, so we know which elims are yours.";
  const TABS = {
    you: { t: "You", bad: () => !ui.name.trim(), now: () => ui.name.trim() || "Type your name", rows: () => nameRow() },
    rec: { t: "Recording", bad: micQuiet, now: () => (micQuiet() ? "Check your microphone" : { ranked: "Only ranked", custom: "My own pick" }[d.s.record_filter] || "Every game"), rows: () => `${games()}${sound()}` },
    room: { t: "Storage", bad: () => !!d.status?.folder_missing || !!d.full?.now, now: () => (d.status?.folder_missing ? "Videos folder is missing" : d.full?.now ? "Your videos need more space" : now() ? (holds() ? `${d.s.storage_cap_gb} GB, about ${several(holds(), "game")}` : "Too little room") : ""),
      rows: () => `${used()}${limit()}<h2 class="se-part">What a game takes</h2>${quality()}<h2 class="se-part">What stays in full quality</h2>${best()}${stars()}<h2 class="se-part">On your drive</h2>${folder()}${olderGames()}${space()}` },
    run: { t: "Startup", bad: () => false, now: () => "How to start the game", rows: startup },
    adv: { t: "Advanced", bad: () => false, now: () => (d.status?.overhead_test ? "Benchmark is running" : d.status?.benchmark_waiting ? "Benchmark is ready" : "You'll rarely need these"), rows: advanced },
    say: { t: "Feedback", bad: () => false, now: () => "Tell us how it goes", rows: feedback },
  };
  const menu = () => Object.entries(TABS).map(([k, x]) => `<button class="se-m" data-f="tab-${k}" ${ui.tab === k ? 'aria-current="page"' : ""}><b>${x.t}${x.bad() ? '<i role="img" aria-label="Needs fixing"></i>' : ""}</b><span>${esc(x.now())}</span></button>`).join("");
  const body = () => TABS[ui.tab].rows();
  const page = () => `<div class="se"><nav class="se-menu" aria-label="Settings"><h1>Settings</h1><div id="se-tabs">${menu()}</div></nav><div class="se-body"><div><div class="se-head"><h1>${TABS[ui.tab].t}</h1><span class="se-saved" id="saved" role="status"></span></div><div id="se-rows">${body()}</div></div></div></div>`;
  // Without the page's own words: there are no videos yet.
  const firstLimit = () => { const n = fits(d.s.storage_cap_gb); return limitRow(`${n ? `Room for about ${several(n, "game")}. ` : ""}When it's full, the oldest video goes first. Your stats always stay.`, d.s.storage_cap_gb); };
  const welcome = () => `<div class="se-first" role="dialog" aria-modal="true" aria-labelledby="setup-title"><h1 id="setup-title">Welcome</h1><p class="se-what">This app records your games of THE FINALS. After each one you get your stats, your best moments and the video. It never touches the game: it only records the screen and reads it. Everything stays on your PC.</p>${nameRow(false)}${row("Microphone", "Your videos also have the PC's other sound, like friends on Discord. You can turn it down in the replay and in clips.", `<div class="se-mic"><select data-f="mic" id="f-mic" aria-label="Microphone"></select><div id="f-mic-bar"></div></div>`).replace(/<\/div>$/, `<p class="se-note" id="f-mic-note" role="status"></p></div>`)}${firstLimit()}${stars()}<div class="se-end"><p id="f-need" ${ui.name.trim() ? "hidden" : ""}>Type your name first</p><button class="btn primary se-done" data-f="done" ${ui.name.trim() ? "" : "disabled"}>Next</button></div></div>`;
  // Then the one thing to remember, on a page of its own: started any other way,
  // nothing is recorded.
  const play = () => `<div class="se-first se-play" role="dialog" aria-modal="true" aria-labelledby="play-title"><h1 id="play-title">Start the game with this</h1><div class="se-how">${Marks.shortcut()}<ol>
    <li><h3>Double-click it on your desktop</h3><p>Every time you play. It opens THE FINALS through Steam, as always.</p></li>
    <li><h3>Play</h3><p>The app records by itself. You don't have to do anything.</p></li>
    <li><h3>Open Showcase</h3><p>Your stats, best moments and videos are in here a few minutes after each game.</p></li></ol></div>
    <p class="se-warn"><b>Don't start the game in Steam.</b> This app isn't on then, so you get no video and no stats.</p><button class="btn primary se-done" data-f="got">Got it</button></div>`;

  // ------------------------------------------------------------- at work
  let root = null, first = false, drawn = {}, sending = Promise.resolve(), waiting = 0, savedT, nameT;
  const here = () => !!root?.isConnected;
  const put = (id, html) => { if (drawn[id] === html) return false; drawn[id] = html; $(id, root).innerHTML = html; return true; };
  // Only what changed is drawn again; the mic's row stays the same one, as
  // the app is listening for it.
  function draw(focus) {
    if (!here() || first) return;
    const f = focus || root.ownerDocument.activeElement?.closest?.("[data-f]")?.dataset.f;
    const mic = $(".se-row:has(#f-mic)", root), html = body(), top = $(".se-body", root).scrollTop;
    put("#se-tabs", menu());
    if (put("#se-rows", html)) {
      const place = $(".se-row:has(#f-mic)", root);
      if (mic && place) { $(".se-t p", mic).textContent = $(".se-t p", place).textContent; place.replaceWith(mic); $("#f-mic", root).disabled = !soundOn() || d.s.split_audio === false; }
      else if (place) startMic(); else MicCheck.stop();
      typed(); $(".se-body", root).scrollTop = top;
    }
    // The two videos stay the same ones too.
    const hole = $("#se-diff", root);
    if (hole && Compare.box) { hole.replaceWith(Compare.box); Compare.using(now()); }
    $(".se-body .se-head h1", root).textContent = TABS[ui.tab].t;
    if (f && root.ownerDocument.activeElement?.dataset?.f !== f) $(`[data-f="${f}"]:not(:disabled)`, root)?.focus({ preventScroll: !focus });
  }
  const typed = () => { const el = $("#f-words", root); if (el) el.value = words; };
  function startMic() {
    const sel = $("#f-mic", root);
    fillMics(sel, d.s.mic_device || "");
    MicCheck.start(sel, $("#f-mic-bar", root), $("#f-mic-note", root), (heard) => {
      ui.mic = heard ? "heard" : "silent"; sel.closest(".se-row").classList.toggle("bad", !heard);
      if (!first && here()) put("#se-tabs", menu());
    });
  }
  // Saved in the order they were made; one that fails goes back to what the
  // app still has.
  function save(patch, focus, agreed = false) {
    d.s = state.settings = { ...d.s, ...patch }; draw(focus);
    const mine = ++waiting, next = d.s;
    return (sending = sending.then(async () => {
      let ok = true;
      try { const got = await invoke("save_settings", { settings: next, agreed }); if (mine === waiting) d.s = state.settings = got; }
      catch (e) { ok = false; toast(esc(e)); try { const got = await invoke("get_settings"); if (mine === waiting) d.s = state.settings = got; } catch {} }
      await loadRates(true); d.rates = state.rates;
      if (ok && here() && !first) { const el = $("#saved", root); el.textContent = "Saved"; el.classList.add("on"); clearTimeout(savedT); savedT = setTimeout(() => { el.classList.remove("on"); el.textContent = ""; }, 2000); }
      if (mine === waiting) await loadFull();
      draw(); return ok;
    }));
  }
  // The page doesn't wait: the row opens once the app said where to look, with
  // the recording's own picture.
  let opening = false;
  async function openDiff() {
    if (opening) return;
    opening = true; await Compare.closing; // the app ends the last one first
    let got, no; try { got = await invoke("compare_open"); } catch (e) { no = String(e); }
    opening = false;
    if (no) { ui.diff = no; return draw(); }
    if (!here() || ui.tab !== "room") return invoke("compare_close");
    const failed = (e) => { closeDiff(); ui.diff = e; draw(); };
    ui.diff = true; Compare.open(got, d.rates.choices, now(), perGame, failed, ({ height, fps, quality }) => save({ save_as: { height, fps, quality } }).then(loadOlder)); draw("nodiff");
  }
  const closeDiff = () => { if (Compare.box) invoke("showing_game", { id: null }).catch(() => {}); ui.diff = false; Compare.close(); };
  // The folder in use was over the limit when it was picked, and nobody said
  // yes yet: asked until then.
  async function loadFull() {
    const dir = d.s.limit_asks; if (!dir) { if (d.full?.now) d.full = null; return; }
    try { const c = await invoke("folder_check", { dir }); d.full = c.loses ? { dir, now: true, ...c } : null; } catch { d.full = null; }
  }
  const loadOlder = async () => { try { const i = await invoke("shrink_info"); d.older = { games: i.older.games, bytes: d.s.shrink === "smaller" && i.smaller ? i.older.smaller : i.older.better }; } catch {} draw(); };
  const loadSpace = async () => { try { d.space = await invoke("space_info"); } catch { d.space = null; } draw(); };
  const loadFolder = async () => { try { d.folder = await invoke("folder_info"); } catch { d.folder = null; } draw(); };
  // How many videos go when the limit is lowered to this.
  async function loses(to) {
    try { state.sessions = await invoke("list_sessions"); } catch {}
    const v = storage(), newest = (state.sessions || []).find((g) => g.footage_bytes > 0 && !g.older);
    const n = goesFor(v.used - v.soon - to * 1e9).filter((g) => !g.reading && g !== newest).length;
    // A folder still to be used gets this limit too.
    return !d.status?.folder_waits ? n : n + ((await ask("folder_check", { dir: d.s.recordings_dir, capGb: to }))?.loses ?? 0);
  }
  async function stepCap(by) {
    const to = step(cap(), by), f = by > 0 ? "more" : "less";
    if (first) { d.s = { ...d.s, storage_cap_gb: to }; $(".se-row:has(.se-step)", root).outerHTML = firstLimit(); ($(`[data-f=${f}]:not(:disabled)`, root) || $(".se-step button:not(:disabled)", root)).focus(); return; }
    if (to >= d.s.storage_cap_gb) { ui.lower = null; if (to !== d.s.storage_cap_gb) return save({ storage_cap_gb: to }, f); return draw(f); }
    ui.lower = to; ui.lose = 0; draw(f);
    const n = await loses(to);
    if (ui.lower !== to) return; // stepped on meanwhile
    if (!n) { ui.lower = null; return save({ storage_cap_gb: to }, f); }
    ui.lose = n; draw(f);
  }
  const tab = (k, focus) => { closeDiff(); ui = { ...ui, tab: k, lower: null, folder: false, older: false, bench: false, pics: 0, sharp: false, saved: false, sent: null }; history.replaceState(null, "", "#/settings/" + k); $(".se-body", root).scrollTop = 0; draw(focus || "tab-" + k); };
  const ask = async (cmd, args) => { try { return await invoke(cmd, args); } catch (e) { toast(esc(e)); } };
  const moveTo = async (dir, more, agreed) => { d.full = null; await save({ recordings_dir: dir, ...more }, "folder", agreed); loadFolder(); };
  const DO = {
    height: (el) => save({ save_as: nearest("height", Number(el.value)) }).then(loadOlder), fps: (el) => save({ save_as: nearest("fps", Number(el.value)) }).then(loadOlder), quality: (el) => save({ save_as: nearest("quality", el.value) }).then(loadOlder),
    mic: (el) => { ui.mic = null; el.closest(".se-row").classList.remove("bad"); if (first) return MicCheck.again(); save({ mic_device: el.value }); MicCheck.again(); },
    switch: () => save({ save_as: nearest("quality", "medium") }).then(() => { draw("quality"); loadOlder(); }),
    older: () => { ui.older = true; draw("doolder"); }, noolder: () => { ui.older = false; draw("older"); },
    togames: () => { location.hash = "#/games"; },
    doolder: async () => { ui.older = false; const n = await ask("shrink_older"); if (n) toast(`${several(n, "older game")} will be shrunk while THE FINALS is closed. The line at the bottom shows how far it is.`); await loadOlder(); },
    soundon: () => save({ record_audio: true }, "split").then(() => MicCheck.again()),
    split: () => { ui.mic = null; save({ split_audio: d.s.split_audio === false }); MicCheck.again(); },
    same: () => save({ same_level: d.s.same_level === false }),
    stars: (el) => { const on = d.s.save_stars === false; if (!first) return save({ save_stars: on }); d.s = { ...d.s, save_stars: on }; el.setAttribute("aria-checked", on); },
    sharp: () => { if (sharp(d)) { ui.sharp = true; return draw("nosharp"); } save({ keep_sharp: true }).then(loadOlder); },
    dosharp: () => { ui.sharp = false; return save({ keep_sharp: false }, "sharp").then(loadOlder); }, nosharp: () => { ui.sharp = false; draw("sharp"); },
    saved: () => { if (savedFull()) { ui.saved = true; return draw("nosaved"); } save({ saved_sharp: true }); },
    dosaved: () => { ui.saved = false; return save({ saved_sharp: false }, "saved"); }, nosaved: () => { ui.saved = false; draw("saved"); },
    got: begin,
    less: () => stepCap(-1), more: () => stepCap(1),
    lower: () => { const to = ui.lower; ui.lower = null; return save({ storage_cap_gb: to }, "less", true); }, nolower: () => { ui.lower = null; draw("less"); },
    folder: () => { ui.folder = true; draw("browse"); }, nofolder: () => { ui.folder = false; draw("folder"); },
    browse: async () => {
      const dir = await ask("pick_folder"); ui.folder = false;
      if (!dir || dir === d.s.recordings_dir) return draw("folder");
      const c = await ask("folder_check", { dir }); if (!c) return draw("folder");
      if (c.loses) { d.full = { dir, ...c }; return draw(raised(d.full) ? "fullmore" : "nofull"); }
      await moveTo(dir);
    },
    fullmore: () => moveTo(d.full.dir, { storage_cap_gb: raised(d.full) }), fullgo: () => moveTo(d.full.dir, {}, true), nofull: () => { d.full = null; draw("folder"); },
    retry: async () => { await save({}); setTimeout(() => { if (here() && state.status?.folder_missing) toast("Still can't open it. Is the drive connected?"); loadFolder(); }, 1500); },
    catchUp: () => save({ catch_up: !d.s.catch_up }),
    pics: async () => { if (d.s.diagnostics) { const v = await ask("space_info"); if (v?.extra) { ui.pics = v.extra; return draw("picson"); } } save({ diagnostics: !d.s.diagnostics }, "pics"); },
    picsoff: () => { ui.pics = 0; return save({ diagnostics: false }, "pics"); }, picson: () => { ui.pics = 0; draw("pics"); },
    tobench: () => tab("adv", "bench"), bench: () => { ui.bench = true; draw("benchgo"); }, benchno: () => { ui.bench = false; draw("bench"); },
    benchgo: async () => { ui.bench = false; await ask("start_overhead_test"); }, benchstop: () => ask("stop_overhead_test"),
    cfg: () => ask("open_config_dir"),
    shots: () => { shots = !shots; draw("shots"); }, asks: () => save({ ask_feedback: d.s.ask_feedback === false }),
    copysay: async () => { const at = await ask("copy_feedback", { words, pictures: shots }); if (at) { ui.sent = at; toast("Copied. Paste it on Discord."); draw("copysay"); } }, seesent: () => ask("reveal_file", { path: ui.sent }),
    updates: () => save({ auto_update: d.s.auto_update === false }), checkupdate: () => ask("check_update"), updatenow: () => ask("install_update"),
    diff: openDiff, nodiff: () => { closeDiff(); draw("diff"); },
  };
  function named(el) { // the field isn't drawn again while it's typed in
    ui.name = el.value; const name = ui.name.trim(), note = $("#f-name-note", root);
    note.textContent = name || first ? "" : NAME; el.closest(".se-row").classList.toggle("bad", !name && !first);
    if (first) { $(".se-done", root).disabled = !name; $("#f-need", root).hidden = !!name; return; }
    put("#se-tabs", menu()); clearTimeout(nameT);
  }
  // An emptied field is on its way to another name: the old one stays till then.
  const keepName = () => { clearTimeout(nameT); const name = ui.name.trim(); if (name && name !== d.s.player_name) save({ player_name: name }); };
  function wire() {
    root.addEventListener("click", (e) => {
      const el = e.target.closest("button[data-f]"); if (!el) return;
      const f = el.dataset.f;
      if (f.startsWith("tab-")) tab(f.slice(4)); else if (f.startsWith("games-")) save({ record_filter: f.slice(6) }); else if (f === "done") finish(); else DO[f]?.(el);
    });
    root.addEventListener("change", (e) => { const f = e.target.dataset.f; if (f === "name") { if (!first) keepName(); } else if (e.target.matches("select")) DO[f]?.(e.target); });
    root.addEventListener("input", (e) => { if (e.target.dataset.f === "words") words = e.target.value; if (e.target.dataset.f === "name") { named(e.target); if (!first) nameT = setTimeout(keepName, 800); } });
    root.addEventListener("keydown", (e) => {
      if (e.target.dataset.f === "name" && e.key === "Enter") { if (!first) keepName(); else if (ui.name.trim()) finish(); }
      // Arrows move within a menu or a pair, as in Windows.
      const by = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[e.key], group = by && e.target.closest("#se-tabs, .se-two");
      if (group) { const all = $$("button", group), to = all[(all.indexOf(e.target) + by + all.length) % all.length]; e.preventDefault(); to.focus(); to.click(); }
      if (e.key === "Escape" && !first) { const no = $("[data-f=noolder], [data-f=nolower], [data-f=nofolder], [data-f=nofull], [data-f=benchno], [data-f=picson], [data-f=nosharp], [data-f=nosaved], [data-f=nodiff]", root); if (no) { e.preventDefault(); no.click(); } }
    });
  }
  async function render(to) {
    const left = pageLeft();
    const s = (state.settings = await invoke("get_settings"));
    await loadRates(true);
    if (left()) return;
    let closed = null; try { closed = localStorage.getItem("fr.micClosed"); } catch {}
    use({ s, rates: state.rates, status: state.status, sessions: state.sessions, micQuiet: MicCheck.silent(state.sessions, s, closed), update: Updates.now });
    ui.tab = to in TABS ? to : ["you", "rec", "room"].find((k) => TABS[k].bad()) || "you";
    first = false; drawn = {};
    setPage(page());
    d.shrinking = Games.shrinking(); root = $(".se"); drawn = { "#se-tabs": menu(), "#se-rows": body() };
    wire(); typed(); if (ui.tab === "rec") startMic();
    if (ui.tab === "you" && TABS.you.bad()) $("#f-name", root).closest(".se-row").classList.add("bad");
    loadOlder(); loadFolder(); loadSpace(); loadFull().then(() => draw());
  }
  // The app's own news, once a second: drawn only where it says something new.
  function refresh() {
    if (!here() || first) return;
    // Videos went, or another folder is in use: what takes the space is counted again.
    const was = d.status; d.status = state.status;
    if (was && d.status && (d.status.footage_gb < was.footage_gb || d.status.folder !== was.folder)) loadSpace();
    d.shrinking = Games.shrinking(); d.update = Updates.now; if (d.status?.game_running && ui.diff === true) closeDiff();
    draw();
  }

  // ------------------------------------------------------------- first start
  function setup() {
    use({ s: state.settings, rates: state.rates });
    first = true;
    const back = document.createElement("div"); back.className = "se-back"; back.innerHTML = welcome();
    document.body.appendChild(back); document.body.classList.add("welcome"); $("main").inert = true;
    root = back; wire(); startMic();
    $("#f-name", root).focus();
  }
  async function finish() {
    const mic = $("#f-mic", root).value;
    try { state.settings = await invoke("save_settings", { settings: { ...d.s, player_name: ui.name.trim(), mic_device: mic, setup_done: true } }); }
    catch (e) { toast(esc(e)); return; }
    MicCheck.stop(); root.innerHTML = play(); root.scrollTop = 0; $("[data-f=got]", root).focus();
  }
  function begin() {
    root.remove(); root = null; first = false;
    document.body.classList.remove("welcome"); $("main").inert = false; route();
  }

  return { use, page, body, menu, welcome, play, nearest, step, result, perGame, fits, more, render, refresh, setup, TABS };
})();
if (typeof module !== "undefined") module.exports = SettingsPage;
