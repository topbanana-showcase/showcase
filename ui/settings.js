// Settings: a menu on the left, one short row for each setting. A change is
// saved the moment it's made. The sizes come from the app (settings.rs).
const SettingsPage = (() => {
  const CAPS = [10, 20, 30, 40, 60, 80, 100, 150, 200, 300, 400];
  const LEVELS = { low: "Low", av1: "AV1: small file, nearly Medium", medium: "Medium", high: "High" }; // av1: only from a PC that can make it
  const SAID = { shots: "Add pictures of what you corrected", asks: "Ask me after a night of games", catchUp: "Finish my stats when the PC starts", pics: "Save extra pictures", range: "Keep practice range games", same: "Match the voices", stars: "Save my gold star highlights", bots: "Highlights from bot matches", sharp: "Keep whole games in full quality", saved: "Saved highlights in full quality", updates: "Update by itself" };
  // d: what the page knows. s: the settings; rates: the ways to save videos;
  // status: the app's; sessions: the games; older: what could still be made
  // smaller; folder: { free_gb }; full: a folder with more videos than the limit
  // allows: { dir, loses, used_gb }, now: it's in use already;
  // update: see updates.js.
  // ui: what is open or asked right now.
  let d = {}, ui = {};
  function use(data, more) { d = data; ui = { tab: "you", lower: null, folder: false, older: false, bench: false, diff: false, name: data.s?.player_name || "", mic: null, picks: data.s?.record_filter === "custom", ...more }; }

  // ------------------------------------------------------------- the pieces
  const row = (t, sub, ctl = "", { bad, say, acts = "", steps } = {}) => `<div class="se-row ${bad ? "bad" : ""}"><div class="se-line"><div class="se-t"><h3>${t}</h3>${sub ? `<p>${sub}</p>` : ""}</div>${ctl}</div>${steps ? `<ol class="se-steps">${steps.map((x) => `<li>${x}</li>`).join("")}</ol>` : ""}${say ? `<div class="se-say" role="status"><p>${say}</p>${acts}</div>` : ""}</div>`;
  const sw = (key, on, off) => `<button class="se-sw" role="switch" aria-checked="${!!on}" aria-label="${SAID[key]}" data-f="${key}" ${off ? "disabled" : ""}></button>`;
  const btn = (key, label, main) => `<button class="btn ${main ? "primary" : ""}" data-f="${key}">${label}</button>`;
  const btns = (...list) => `<div class="se-btns">${list.join("")}</div>`;
  const pick = (key, label, now, list) => `<select data-f="${key}" aria-label="${label}">${list.map(([v, l]) => `<option value="${v}" ${String(v) === String(now) ? "selected" : ""}>${l}</option>`).join("")}</select>`;
  // A few choices side by side, one of them on.
  const side = (label, key, now, list) => `<div class="se-two" role="radiogroup" aria-label="${label}">${list.map(([k, l]) => `<button role="radio" aria-checked="${k === now}" data-f="${key}-${k}">${l}</button>`).join("")}</div>`;
  const several = (n, one, many = one + "s") => `${n} ${n === 1 ? one : many}`;
  const gb1 = (n) => `${n.toFixed(1)} GB`;
  const little = (b) => (b < 1e6 ? "under 1 MB" : gb(b));

  // ------------------------------------------------------------- the video
  const now = () => d.rates?.now;
  // GB of a 20 minute game once saved, with its sound tracks.
  const small20 = (v, { s, rates } = d) => (v ? (v.gb_per_hour + (s.record_audio !== false ? (s.mic_device === "off" ? rates.tracks_no_mic : rates.tracks) : 0)) / 3 : 0);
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
  // What the drive has room for, videos and all, in whole GB (`room` in store.rs).
  // null: not known, or another folder takes over soon.
  const SPARE = 5;
  function most() {
    const s = d.status, free = d.folder?.free_gb; if (s?.folder_waits) return null;
    return s?.limit_gb != null && s.limit_gb < s.cap_gb * 0.99 ? Math.floor(s.limit_gb) : free == null ? null : Math.max(0, Math.floor((s?.footage_gb ?? 0) + free - SPARE));
  }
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
    return row("Which games", which, side("Which games", "games", s.record_filter || "all", list))
      + row(SAID.bots, BestMoments.together() ? "Shown on Home and in the montage too. Off: only with their own game. Saved ones stay." : "Shown on Home, in Highlights and in the montage. Off: only on the game's own page. Saved ones stay.", sw("bots", s.bot_highlights !== false));
  }
  // How videos are saved. Every choice says what a game takes with it.
  function quality() {
    const v = now(); if (!v) return "";
    if (v.quality == null) return row("What you chose earlier", `${v.height}p, ${v.fps} fps, ${gb1(perGame())} a game. It stays like this until you switch to the new choices.`, btn("switch", "Switch"));
    const r = v.recorded, all = d.rates.choices, a = (c) => (c ? `, ${gb1(perGame(c))} a game` : "");
    const heights = uniq(all.map((c) => c.height)).sort((a, b) => a - b), rates = uniq(all.filter((c) => c.height === v.height).map((c) => c.fps)).sort((a, b) => a - b), levels = all.filter((c) => c.height === v.height && c.fps === v.fps);
    const is = (o) => all.find((c) => Object.entries(o).every(([k, x]) => c[k] === x));
    return row("Resolution", `How sharp the picture is.${heights.includes(720) ? " At 720p, small text gets harder to read." : ""}`, pick("height", "Resolution", v.height, heights.map((h) => [h, h + "p" + a(is(nearest("height", h)))])))
      + (rates.length < 2 ? "" : row("Frame rate", r.fps === 120 || (r.height === 1440 && r.fps === 60) ? `It's recorded this way too, which can slow your game. <button class="se-link" data-f="tobench">Benchmark</button> shows how much.` : "Higher looks smoother. It's recorded this way too.", pick("fps", "Frame rate", v.fps, rates.map((f) => [f, f + " fps" + a(is(nearest("fps", f)))]))))
      + row("Quality", `Higher looks cleaner in busy fights.`, pick("quality", "Quality", v.quality, levels.map((c) => [c.quality, LEVELS[c.quality] + a(c)])))
      + difference();
  }
  // When videos shrink, and what more in full quality costs. It can't come back,
  // so it's asked before that goes.
  function best() {
    const v = now(), on = sharp(d); if (!v?.smaller) return "";
    return `<p class="se-lead">The highlights from the last time you played stay in full quality until you play again on another day. That's your chance to export one at its best.</p>`
      + row(SAID.saved, `Each takes up to ${clipGb(true)}. Off: they shrink like the rest, to ${clipGb(false)} at most.`, sw("saved", savedFull()),
        ui.saved ? { say: "This shrinks the highlights you've saved too. It can't be undone.", acts: btns(btn("dosaved", "Turn it off", true), btn("nosaved", "Leave it on")) } : {})
      + row(SAID.sharp, `Your newest 3 games, whole, and the highlights of every game. ${on ? "Takes" : "It would take"} about ${gb1(SHARP * 0.7 * less20(v))} more, plus ${gb1(0.3 * less20(v))} for each game.`, sw("sharp", on),
      ui.sharp ? { say: "This shrinks your newest games and the highlights of older ones. It can't be undone.", acts: btns(btn("dosharp", "Turn it off", true), btn("nosharp", "Leave it on")) } : {});
  }
  const usual = (r) => r.height === 1080 && r.fps === 30 && r.bitrate <= 16e6 * (d.rates.wide || 1);
  const recorded = () => { const r = now()?.recorded; return !r ? "" : row("Recorded at", `Your stats are read from this. Afterwards the video is saved as you picked under Storage.${usual(r) ? "" : " It's higher than usual because of what you picked there."}`, `<b class="se-plain" role="status">${r.height}p, ${r.fps} fps, ${Math.round(r.bitrate / 1e6)} Mbps</b>`); };
  function olderGames() {
    const v = now(), n = d.older?.games || 0, frees = d.older?.bytes || 0;
    return (!v?.smaller || !n || frees < 1e8 ? "" : row("Games you already have", `${several(n, "older game is", "older games are")} still full size.`, ui.older ? "" : btn("older", "Shrink them"), ui.older ? { say: `This frees about ${gb(frees)}. It can't be undone.`, acts: btns(btn("doolder", "Shrink them", true), btn("noolder", "Leave them")) } : {})) + shrunk();
  }
  // How far the shrinking is, as long as there is something to say about it.
  function shrunk() {
    const v = d.shrinking; if (!v) return "";
    const not = v.failed ? row("Videos that stay full size", `This PC couldn't shrink ${several(v.failed, "game", "games")}, so the video keeps its full size.`) : "";
    if (!(v.left || v.done.length)) return not;
    const saved = v.saved > 1e8 ? ` That saved ${gb(v.saved)}${v.left ? " so far" : ""}.` : "", g = v.now && v.game(v.now[0]);
    if (!v.left) return not + row("Shrunk videos", `${several(v.done.length, "game is", "games are")} smaller now.${saved}`, btn("togames", "See them"));
    return not + row("Shrinking videos", `${v.done.length} done, ${v.left} to go.${saved}<br>${v.paused ? "Paused while THE FINALS is open." : g ? `Now ${esc(g.map || "Unknown map")}, ${v.now[1]}%.` : "The next one starts in a moment."}`, btn("togames", "See them"));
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
  // Windows doesn't give the game's sound by itself: all of it or nothing, and no mic.
  const whole = () => !!d.status?.whole_sound;
  const wholeRow = () => row("Sound", soundOn() ? "This Windows can't record the game's sound by itself. Your videos have everything you hear, Discord and music too. Your mic isn't recorded." : "Your videos have no sound at all.", side("Sound", "hear", soundOn() ? "all" : "none", [["all", "Everything you hear"], ["none", "No sound"]]));
  const voiceOnly = () => d.s.voice_only !== false;
  // What of the PC's sound is recorded, and whether there is voice chat to record.
  function hearRow() {
    const mic = d.s.mic_device !== "off" ? ", your mic" : "", apps = d.status?.voice_apps || [];
    return row("Sound", voiceOnly() ? `The game${mic} and voice chat. Music isn't recorded. Discord in a browser and Steam's own voice chat aren't either.` : `The game${mic} and everything else you hear, music too.`, side("Sound", "hear", voiceOnly() ? "voice" : "all", [["voice", "Game and voice chat"], ["all", "Everything you hear"]]))
      .replace(/<\/div>$/, voiceOnly() ? `<p class="se-note" role="status">${apps.length ? `Found ${esc(apps.join(" and "))}. Your friends will be in your videos, also music bots and streams in the call.` : "No voice chat is open right now. The app finds Discord, TeamSpeak and Mumble by itself."}</p></div>` : "</div>");
  }
  const listening = () => soundOn() && !whole() && d.s.mic_device !== "off";
  // No sound from the mic: here just now, or in the last game until it's heard.
  const micQuiet = () => listening() && (ui.mic === "silent" || (ui.mic !== "heard" && !!d.micQuiet));
  function sound() {
    if (whole()) return wholeRow();
    return (soundOn() ? hearRow() : row("Sound is off", "Your videos have no sound at all.", btn("soundon", "Turn it on")))
      + row("Microphone", listening() ? "Say something: the bar moves when the app hears you." : "Your mic isn't recorded.", `<div class="se-mic"><select data-f="mic" id="f-mic" aria-label="Microphone" ${soundOn() ? "" : "disabled"}></select><div id="f-mic-bar"></div></div>`).replace(/<\/div>$/, `<p class="se-note" id="f-mic-note" role="status"></p></div>`)
      + (listening() ? row(SAID.same, "You and your friends sound equally loud, in the replay and in clips. Your own volume sliders still work.", sw("same", d.s.same_level !== false)) : "");
  }
  // The next step of the limit, from any number it may stand on. Up ends at what fits.
  const up = (c) => { const to = step(c, 1), top = most(); return top == null || to <= top ? to : Math.max(c, top); };
  const step = (c, by) => (by > 0 ? CAPS.find((x) => x > c) ?? c + 100 : c > CAPS.at(-1) + 100 ? c - 100 : [...CAPS].reverse().find((x) => x < c) ?? c);
  // What happens when it's full (`in_line` in store.rs). Said wherever the space is shown or picked: here, on the Games page and at the first start.
  const ROOM = "<b class=\"st-self\">The app cleans up by itself.</b> <span>When it's full, the oldest videos make way for new ones. Stats, saved games and saved highlights stay.</span>";
  // A limit that keeps all of a full folder's videos, with room for new games.
  const raised = (f) => (f.used_gb == null ? 0 : CAPS.find((x) => x >= f.used_gb + 5 && x > d.s.storage_cap_gb) ?? Math.max(Math.ceil((f.used_gb + 5) / 100) * 100, d.s.storage_cap_gb));
  // How full it is, and what that means in games: the first thing on the page.
  function used() {
    const st = d.status, c = tight(cap()) ?? cap(), n = fits(c), has = st?.footage_gb ?? 0, after = has - (st?.soon_gb ?? 0), v = now();
    if (!v) return "";
    const some = after < has - 0.5 ? ` It goes down to about ${Math.round(after)} GB once the newest games are shrunk.` : "";
    return `<div class="se-used" role="status"><b>${has < 10 ? has.toFixed(1) : Math.round(has)} GB</b> of ${Math.round(c)} GB used<i><i style="width:${Math.min(100, (100 * has) / c).toFixed(1)}%"></i></i><p>${n ? `${tight(cap()) != null ? "The drive has room for" : `${cap()} GB holds`} about <b>${several(n, "game")}</b> of 20 minutes, ${gb1(perGame())} each.` : "That's too little room for one game."}${some}</p></div>`;
  }
  const limitRow = (sub, c = cap()) => row("Space for videos", sub, `<div class="se-step"><button class="btn" data-f="less" aria-label="Less space" ${step(c, -1) === c ? "disabled" : ""}>−</button><b aria-live="polite">${c} GB</b><button class="btn" data-f="more" aria-label="More space" ${up(c) === c ? "disabled" : ""}>+</button></div>`,
    ui.lower != null && ui.lose ? { say: `This removes your ${ui.lose === 1 ? "oldest video" : `${ui.lose} oldest videos`}.`, acts: btns(btn("lower", ui.lose === 1 ? "Remove it" : "Remove them", true), btn("nolower", ui.lose === 1 ? "Keep it" : "Keep them")) } : {});
  const limit = () => { const less = tight(cap()), older = (d.s.older_dirs || []).length, v = now(); return limitRow(`${ROOM}${less != null ? ` The drive has room for only ${gb(less * 1e9)} now.` : ""}${v?.smaller ? ` A new game takes ${gb1(small20(v) + less20(v))} until its stats are ready.` : ""}${older && !d.status?.folder_waits ? `<br>Games in your old folder${older === 1 ? " stay there and don't" : "s stay there and don't"} count.` : ""}`); };
  // What lies in OneDrive's folder is uploaded, and the app says that everything stays on the PC.
  const inOneDrive = (dir) => /[\\/]OneDrive( - [^\\/]+)?([\\/]|$)/i.test(dir || "");
  function folder() {
    const miss = d.status?.folder_missing, waits = !!d.status?.folder_waits, full = d.full;
    const free = d.folder?.free_gb, dir = esc(d.s.recordings_dir);
    return row("Where videos go", `<span class="se-path">${dir}</span>${free == null || miss ? "" : `, ${Math.round(free)} GB free`}${inOneDrive(d.s.recordings_dir) ? "<br>This folder is in OneDrive, so your videos may be uploaded there, also while you play. Pick one outside it if you don't want that." : ""}${waits ? `<br>This changes ${d.status.game_running ? "once your game is over" : "in a few minutes, once the app is done with a video"}.` : ""}`, ui.folder || full ? "" : btn("folder", "Change"),
        full ? { say: `There are more videos ${full.now ? "here" : "there"} than your limit allows. ${full.loses === 1 ? "The oldest one would" : `The ${full.loses} oldest would`} be removed${full.now ? ", so none is until you choose" : ""}.`, acts: btns(raised(full) ? btn("fullmore", `Raise the limit to ${raised(full)} GB`, true) : "", btn("fullgo", full.loses === 1 ? "Remove it" : "Remove them"), full.now ? "" : btn("nofull", "Cancel")) }
        : ui.folder ? { say: "New games go there. The ones you have stay where they are, and in your list. The app cleans up there by itself too.", acts: btns(btn("browse", "Pick a folder", true), btn("nofolder", "Cancel")) }
        : miss ? { bad: true, say: `This folder can't be opened. New games go to ${esc(miss[1])} until its drive is back.`, acts: btn("retry", "Try again") } : {});
  }

  // The few that may be the highlight of their match.
  const savedFull = () => d.s.saved_sharp !== false;
  // A clip's video is in two pieces of two minutes, at most.
  const clipGb = (full) => { const v = now(), one = v && (small20(v) + (full ? less20(v) : 0)) / 5; return !one || (one > 0.4 && one < 0.6) ? "half a GB" : `${Math.ceil(one * 10) / 10} GB`; };
  const stars = () => row(SAID.stars, `Truly great highlights get a gold star and are saved by themselves, so you never lose them. Each takes up to ${clipGb(savedFull())}, and you can always unsave one.`, sw("stars", d.s.save_stars !== false));

  // Everything the app keeps, biggest first, until it adds up.
  function space() {
    const v = d.space; if (!v) return row("What's using the space", d.space === null ? "This couldn't be counted right now." : "Counting…");
    const p = v.parts, games = (n) => several(n, "game"), size = little;
    const list = [
      ["Full-size videos", !now()?.smaller ? games(p.full.count) : sharp(d) ? "your newest games, and the highlights of older ones" : "your last highlights, and games not shrunk yet", p.full.bytes],
      ["Shrunk videos", games(p.small.count), p.small.bytes],
      [p.montages?.count ? "Saved games, highlights and montages" : "Saved games and highlights", `${games(p.kept.count)}${p.montages?.count ? ` and ${several(p.montages.count, "montage")}` : ""}, never removed to make room`, p.kept.bytes + (p.montages?.bytes || 0)],
      ["Clips you made", several(p.clips.count, "clip"), p.clips.bytes],
      ["Small pictures", "for the replay's timeline and for reading your stats", p.pictures.bytes],
      ["Stats and reports", "", p.stats.bytes],
      ["Extra pictures", "for when your stats come out wrong", p.extra?.bytes],
      ["Everything else in the folder", "like a recording that isn't a game yet, or a clip you just copied", p.other.bytes],
      ["Your old folders", "", v.older],
    ].filter((l) => l[2] > 0).sort((a, b) => b[2] - a[2]), most = list[0]?.[2] || 1;
    return row("What's using the space", `<b>${gb(v.total + v.older)}</b> in all. The drive has ${gb(v.free)} free of ${gb(v.drive)}.`)
      + `<ul class="se-space">${list.map(([t, sub, b]) => `<li><span>${t}${sub ? ` <small>${sub}</small>` : ""}</span><i><i style="width:${Math.max(0.5, (100 * b) / most).toFixed(1)}%"></i></i><b>${size(b)}</b></li>`).join("")}</ul>`;
  }

  // ------------------------------------------------------------- startup
  // Said at the first start too: the same words.
  const STEAM = "If you start it in Steam and this app isn't open, you get no video and no stats.";
  // The two icons, each with a button that puts it on the desktop. d.icon, d.both: whether it's there, null while that isn't known.
  const putIcon = (f, words = "Put it on my desktop") => (d[f] ? `<b class="se-there" role="status">It's on your desktop</b>` : `<button class="btn" data-f="${f}" ${d[f] == null ? "disabled" : ""}>${words}</button>`);
  const iconRow = () => row("Open only Showcase", "To look at your games, or to open it before you start the game in Steam. This icon doesn't start the game.", `${putIcon("icon")}${Marks.shortcut("Showcase")}`);
  const startup = () => row("How to start the game", `Double-click this on your desktop, or open Showcase first and then start the game in Steam. ${STEAM}`, `${putIcon("both")}${Marks.shortcut()}`)
    + iconRow()
    + row("When it runs", "It opens with the game and stays out of the way. After you stop playing it finishes your stats, and then it closes itself.")
    + row(SAID.catchUp, "Only if a game is still waiting for its stats. The app closes itself when it's done.", sw("catchUp", d.s.catch_up));

  // ------------------------------------------------------------- advanced
  // The benchmark's result in words. `sway`: how far apart the
  // two can come out by chance, so a difference below it means nothing.
  function result(b) {
    if (b.with == null || b.without == null) return "The last one couldn't read your FPS often enough, so there is no result. Set the game's performance overlay to Advanced, keep the top right of the screen clear, and play for the full 6 minutes.";
    const a = Math.round(b.with), o = Math.round(b.without), less = o - a;
    // More than a twentieth of the speed: what the app costs would drown in it.
    if (b.sway > b.without / 20 && Math.abs(b.without - b.with) <= b.sway) return "Your FPS jumped around too much to tell this time. Run it again.";
    return `Your game ran at <b>${a} FPS</b> while recording and <b>${o} FPS</b> while the app only watched. ${Math.abs(b.without - b.with) <= b.sway || less === 0 ? "That's no real difference: the game goes up and down by that much on its own." : less > 0 ? `So recording costs about ${less} FPS.` : "So recording cost nothing you could measure."} Watching may cost a little too, but the app can't read your FPS without it.`;
  }
  // What to do, in order; the first is the button.
  const STEPS = ["Press Start. The game can be open already, or you open it after.",
    "In the game's settings, turn on the performance overlay and set it to Advanced. Turn off the FPS limit and V-Sync.",
    "Go to the practice range and play for 6 minutes. Don't start a match: the app can't tell it from the range, and you'd lose that round. Keep the top right of the screen clear, so the app can read your FPS.",
    "Don't go back to the main menu before the 6 minutes are over. That ends the benchmark.",
    "Come back here for the result. Then you can put your FPS limit and V-Sync back."];
  function bench() {
    const st = d.status, run = st?.overhead_test, wait = st?.benchmark_waiting, last = st?.benchmark, t = "Benchmark", sub = "Shows what recording costs you in FPS, in 6 minutes in the practice range. The round it runs in is left out of your games, stats and video. Every other round stays.";
    if (run) return row(t, sub, btn("benchstop", "Stop"), { say: st.benchmark_unread ? `${esc(run)} <b>The app can't read your FPS right now.</b> Set the game's performance overlay to Advanced, and keep the top right of the screen clear.` : `${esc(run)} Keep playing, and don't go back to the main menu: that ends it.` });
    if (wait) return row(t, sub, btn("benchstop", "Stop"), { steps: STEPS.slice(1), say: st.benchmark_next ? "This game already has a round, so the benchmark leaves it alone. It waits for your next game." : "Ready. It starts by itself when you play. If you don't within 30 minutes, or you close the app, it switches itself off." });
    if (ui.bench) return row(t, sub, btns(btn("benchgo", "Start", true), btn("benchno", "Cancel")), { steps: STEPS });
    return row(t, sub, btn("bench", last ? "Run again" : "Run"), last ? { say: `${result(last)} <span class="se-when">${esc(when(last.at_ms).day)}</span>` } : {});
  }
  // The version and its button, under the menu whatever is open. A copy the
  // installer didn't put here gets no updates, and says so.
  let own = "";
  globalThis.__TAURI__?.app?.getVersion().then((v) => { own = v; refresh(); }).catch(() => {});
  function version() {
    const u = d.update; if (u === undefined) return "";
    const v = u?.now || own, say = (line, button = "") => `<div class="se-v"><h3>${v ? `Version ${esc(v)}` : "Showcase"}</h3><button class="se-link" data-f="tab-new" ${ui.tab === "new" ? 'aria-current="page"' : ""}>What's new</button></div><p role="status">${line}</p>${button}`;
    if (!u) return say("This copy isn't installed, so it gets no updates.");
    const playing = !!d.status?.game_running, line = Updates.line(u, d.s.auto_update !== false, playing);
    if (u.going_back) return say(line);
    const back = u.before && !u.asked ? `<button class="se-link se-back-to" data-f="goback">Go back to ${esc(u.before)}</button>` : "";
    if (u.state === "ready") return say(line, (u.asked ? "" : btn("updatenow", "Update now", true)) + back);
    return say(line, btn("checkupdate", playing ? "Close THE FINALS first" : "Look for updates").replace(">", ` aria-disabled="${!Updates.can(u, playing)}">`) + back);
  }
  // The app's own word: whose work it's based on, its license.
  const about = () => row("About", `Showcase. Based on Finals Replay by QuentinSoftpaw. Fan-made, not affiliated with Embark Studios.<br>It never touches the game: it records the window, like any screen recorder, and reads what is on screen.<br>Free software under the GNU GPL: whoever gave you the app can give you its source code too.`);

  const advanced = () => (d.update ? row(SAID.updates, "Puts new versions in while you're not playing.", sw("updates", d.s.auto_update !== false)) : "")
    + row(SAID.pics, `For when your stats come out wrong, so we can see why. They show the whole game window between rounds, so chat and your friends' names can be in them. Takes up to ${d.s.diagnostics_cap_gb ?? 3} GB more.${d.s.diagnostics ? "<br>They're in the folder <b>diagnostics</b>, where your videos go." : ""}`, sw("pics", d.s.diagnostics),
      ui.pics ? { say: `This also deletes the pictures saved so far, ${little(ui.pics)}.`, acts: btns(btn("picsoff", "Turn it off", true), btn("picson", "Leave it on")) } : {})
    // Only in a copy the installer didn't put here: for whoever builds the app.
    + (d.update === null ? row(SAID.range, "For testing, only in your copy of the app. They stay like a saved game, and never count in your stats.", sw("range", d.s.keep_range)) + recorded() : "")
    + bench() + row("The app's own folder", "Your settings and the app's log, for when someone helping you asks for it.", btn("cfg", "Open"))
    + about();

  // ------------------------------------------------------------- feedback
  // What they type stays while the app is open. Nothing is sent: the app puts
  // one small text file on the clipboard, and they paste it.
  let words = "", shots = false;
  const feedback = () => `<div class="se-row"><label for="f-words"><h3>What works, and what doesn't?</h3></label><textarea id="f-words" data-f="words" rows="6" placeholder="Anything helps. For a wrong number, say which game it was." spellcheck="true"></textarea><div class="se-say" role="status"><p>${ui.sent ? "Copied. Send it to whoever gave you the app: press <b>Ctrl+V</b> in your chat with them." : "This copies one small text file. Send it to whoever gave you the app."}</p>${btns(ui.sent ? btn("seesent", "Show the file") : "", btn("copysay", ui.sent ? "Copy again" : "Copy feedback", true))}</div></div>`
    + row("What's in it", "What you typed and your last 10 games: stats, highlights with your thumbs up and down, what you corrected, your own scoreboard row where it didn't match, gaps in the video and how loud your mic was. Also your settings, when you changed one or deleted a game, your Windows version, screens and graphics cards, how full the drive is and the app's log. No video or sound. Other players' names are taken out, except where you corrected one. The app never sends anything itself.")
    + (typeof Dial === "undefined" ? "" : Dial.row(row)) // TEMPORARY-DIAL
    + row(SAID.shots, "One from the video for each spot you fixed, 8 at most. They show the whole screen, other players' names too.", sw("shots", shots))
    + row(SAID.asks, "One line on the home page, so you don't have to think of it.", sw("asks", d.s.ask_feedback !== false));

  // ------------------------------------------------------------- the page
  const nameRow = (note = true) => row("Your name in the game", "How the app finds your elims and deaths. Leave out your club tag. The # and the numbers aren't needed either.", `<input type="text" data-f="name" id="f-name" value="${esc(ui.name)}" aria-label="Your name in the game" autocomplete="off" spellcheck="false">`).replace(/<\/div>$/, `<p class="se-note" id="f-name-note" role="status">${ui.name.trim() || !note ? "" : NAME}</p></div>`);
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
    // Not in the menu: beside the version.
    new: { t: "What's new", out: true, bad: () => false, rows: () => WhatsNew.page() },
  };
  const menu = () => Object.entries(TABS).filter(([, x]) => !x.out).map(([k, x]) => `<button class="se-m" data-f="tab-${k}" ${ui.tab === k ? 'aria-current="page"' : ""}><b>${x.t}${x.bad() ? '<i role="img" aria-label="Needs fixing"></i>' : ""}</b><span>${esc(x.now())}</span></button>`).join("");
  const body = () => TABS[ui.tab].rows();
  const page = () => `<div class="se"><nav class="se-menu" aria-label="Settings"><h1>Settings</h1><div id="se-tabs">${menu()}</div><div id="se-ver">${version()}</div></nav><div class="se-body"><div><div class="se-head"><h1>${TABS[ui.tab].t}</h1></div><div id="se-rows">${body()}</div></div></div></div>`;
  const firstLimit = () => { const top = most() ?? Infinity, n = fits(Math.min(d.s.storage_cap_gb, top)); return limitRow(`${n ? `Room for about ${several(n, "game")}. ` : ""}${ROOM}${top < d.s.storage_cap_gb ? ` The drive has room for only ${top} GB now.` : ""}`, d.s.storage_cap_gb); };
  const welcome = () => `<div class="se-first" role="dialog" aria-modal="true" aria-labelledby="setup-title"><h1 id="setup-title">Welcome</h1><p class="se-what">This app records your games of THE FINALS. After each one you get your stats, your highlights and the video. It never touches the game: it only records the screen and reads it. Everything stays on your PC.</p>${nameRow(false)}<div id="se-mic1">${firstMic()}</div>${firstLimit()}${stars()}<div class="se-end"><p id="f-need" ${ui.name.trim() ? "hidden" : ""}>Type your name first</p><button class="btn primary se-done" data-f="done" ${ui.name.trim() ? "" : "disabled"}>Next</button></div><p class="se-fan">Fan-made. Not affiliated with or endorsed by Embark Studios.</p></div>`;
  const firstMic = () => (whole() ? wholeRow() : row("Microphone", voiceOnly() ? "This records your voice. Your videos also have the game and voice chat, like friends on Discord. Music isn't recorded." : "This records your voice. Your videos also have the PC's other sound, like friends on Discord. You can turn each down later.", `<div class="se-mic"><select data-f="mic" id="f-mic" aria-label="Microphone"></select><div id="f-mic-bar"></div></div>`).replace(/<\/div>$/, `<p class="se-note" id="f-mic-note" role="status"></p></div>`));
  // Then the game's setting that matters, on a page of its own so nobody misses it. (Until
  // both kinds of display are read equally well.)
  const effects = () => `<div class="se-first se-low" role="dialog" aria-modal="true" aria-labelledby="low-title"><h1 id="low-title">${esc(WhatsNew.EFFECTS.title)}</h1>${WhatsNew.EFFECTS.pic}<p class="se-what">${esc(WhatsNew.EFFECTS.text)}</p><button class="btn primary se-done" data-f="low">Next</button></div>`;
  // Last the one thing to remember, also by itself.
  // Two ways, side by side: both record the same, so there is nothing to choose for good.
  const way = (n, title, pic, steps, more = "") => `<section class="se-way"><h2>${n}. ${title}</h2><div class="se-pics">${pic}</div><ol>${steps.map(([t, p]) => `<li><h3>${t}</h3><p>${p}</p></li>`).join("")}</ol>${more}</section>`;
  const THEN = '<svg class="se-then" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3" aria-hidden="true"><path d="M3 12h17M13 5l7 7-7 7"/></svg>';
  const STEAMS = `<span class="lnk se-steam" role="img" aria-label="THE FINALS in your Steam library"><i>Play</i><b>THE FINALS in Steam</b></span>`;
  const ICON2 = "Put the Showcase icon on my desktop"; // two pictures stand over it
  const play = () => `<div class="se-first se-play" role="dialog" aria-modal="true" aria-labelledby="play-title"><h1 id="play-title">Two ways to start</h1><p class="se-what">Both record your games the same way. Use whichever you like. Your stats and videos are in Showcase a few minutes after each game.</p><div class="se-ways">
    ${way(1, "One icon does both", Marks.shortcut(), [["Double-click it on your desktop", "It opens Showcase and starts THE FINALS through Steam."], ["Play", "The app records by itself."]], `<div class="se-put" data-put="both">${putIcon("both")}</div>`)}
    ${way(2, "Showcase first, then the game", Marks.shortcut("Showcase") + THEN + STEAMS, [["Open Showcase and leave it open", "You can minimize it."], ["Start THE FINALS in Steam", "As you always do. The app records by itself."]], `<div class="se-put" data-put="icon">${putIcon("icon", ICON2)}</div>`)}</div>
    <p class="se-warn"><b>Showcase has to be open while you play.</b> ${STEAM}</p><button class="btn primary se-done" data-f="got">Got it</button></div>`;

  // ------------------------------------------------------------- at work
  let root = null, first = false, drawn = {}, sending = Promise.resolve(), waiting = 0, nameT;
  const here = () => !!root?.isConnected;
  const put = (id, html) => { if (drawn[id] === html) return false; drawn[id] = html; $(id, root).innerHTML = html; return true; };
  // Only what changed is drawn again; the mic's row stays the same one, as
  // the app is listening for it.
  function draw(focus) {
    if (!here() || first) return;
    const f = focus || root.ownerDocument.activeElement?.closest?.("[data-f]")?.dataset.f;
    const mic = $(".se-row:has(#f-mic)", root), html = body(), top = $(".se-body", root).scrollTop;
    put("#se-tabs", menu()); put("#se-ver", version());
    if (put("#se-rows", html)) {
      const place = $(".se-row:has(#f-mic)", root);
      if (mic && place) { $(".se-t p", mic).textContent = $(".se-t p", place).textContent; place.replaceWith(mic); $("#f-mic", root).disabled = !soundOn(); }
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
    const sel = $("#f-mic", root); if (!sel) return MicCheck.stop();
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
  const drawIcon = () => { if (!here()) return; if (!first) return draw(); $$("[data-put]", root).forEach((el) => (el.innerHTML = putIcon(el.dataset.put, el.dataset.put === "icon" ? ICON2 : undefined))); };
  const loadIcon = async () => { for (const [k, game] of [["icon", false], ["both", true]]) try { d[k] = await invoke("desktop_icon", { game, add: false }); } catch { d[k] = null; } drawIcon(); };
  const loadFolder = async () => { try { d.folder = await invoke("folder_info"); } catch { d.folder = null; } draw(); };
  // How many videos go when the limit is lowered to this.
  async function loses(to) {
    try { state.sessions = await invoke("list_sessions"); } catch {}
    const v = storage(), newest = (state.sessions || []).find((g) => g.footage_bytes > 0 && !g.older);
    const n = goesFor(v.used - v.soon - to * 1e9).filter((g) => !g.reading && g !== newest).length;
    // A folder still to be used gets this limit too.
    return !d.status?.folder_waits ? n : n + ((await ask("folder_check", { dir: d.s.recordings_dir, capGb: to }))?.loses ?? 0);
  }
  const drawFirst = () => { $(".se-row:has(.se-step)", root).outerHTML = firstLimit(); };
  async function stepCap(by) {
    const to = by > 0 ? up(cap()) : step(cap(), by), f = by > 0 ? "more" : "less";
    if (first) { d.s = { ...d.s, storage_cap_gb: to }; drawFirst(); ($(`[data-f=${f}]:not(:disabled)`, root) || $(".se-step button:not(:disabled)", root)).focus(); return; }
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
  // On the first page it's kept with the rest, at the end.
  const hear = (what) => { if (!first) return save(what); d.s = { ...d.s, ...what }; $("#se-mic1", root).innerHTML = firstMic(); };
  const DO = {
    height: (el) => save({ save_as: nearest("height", Number(el.value)) }).then(loadOlder), fps: (el) => save({ save_as: nearest("fps", Number(el.value)) }).then(loadOlder), quality: (el) => save({ save_as: nearest("quality", el.value) }).then(loadOlder),
    mic: (el) => { ui.mic = null; el.closest(".se-row").classList.remove("bad"); if (first) return MicCheck.again(); save({ mic_device: el.value }); MicCheck.again(); },
    switch: () => save({ save_as: nearest("quality", "medium") }).then(() => { draw("quality"); loadOlder(); }),
    older: () => { ui.older = true; draw("doolder"); }, noolder: () => { ui.older = false; draw("older"); },
    togames: () => { location.hash = "#/games"; },
    doolder: async () => { ui.older = false; const n = await ask("shrink_older"); if (n) toast(`${several(n, "older game")} will be shrunk while THE FINALS is closed. The line at the bottom shows how far it is.`); await loadOlder(); },
    soundon: () => save({ record_audio: true }, "hear-voice").then(() => MicCheck.again()),
    "hear-voice": () => save({ voice_only: true }), "hear-all": () => hear(whole() ? { record_audio: true } : { voice_only: false }), "hear-none": () => hear({ record_audio: false }),
    same: () => save({ same_level: d.s.same_level === false }),
    stars: (el) => { const on = d.s.save_stars === false; if (!first) return save({ save_stars: on }); d.s = { ...d.s, save_stars: on }; el.setAttribute("aria-checked", on); },
    bots: () => save({ bot_highlights: d.s.bot_highlights === false }),
    sharp: () => { if (sharp(d)) { ui.sharp = true; return draw("nosharp"); } save({ keep_sharp: true }).then(loadOlder); },
    dosharp: () => { ui.sharp = false; return save({ keep_sharp: false }, "sharp").then(loadOlder); }, nosharp: () => { ui.sharp = false; draw("sharp"); },
    saved: () => { if (savedFull()) { ui.saved = true; return draw("nosaved"); } save({ saved_sharp: true }); },
    dosaved: () => { ui.saved = false; return save({ saved_sharp: false }, "saved"); }, nosaved: () => { ui.saved = false; draw("saved"); },
    low: () => { root.innerHTML = play(); loadIcon(); root.scrollTop = 0; $("[data-f=got]", root).focus(); },
    got: begin,
    icon: async () => { const on = await ask("desktop_icon", { game: false, add: true }); if (on != null) d.icon = on; drawIcon(); },
    both: async () => { const on = await ask("desktop_icon", { game: true, add: true }); if (on != null) d.both = on; drawIcon(); },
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
    range: () => save({ keep_range: !d.s.keep_range }),
    pics: async () => { if (d.s.diagnostics) { const v = await ask("space_info"); if (v?.extra) { ui.pics = v.extra; return draw("picson"); } } save({ diagnostics: !d.s.diagnostics }, "pics"); },
    picsoff: () => { ui.pics = 0; return save({ diagnostics: false }, "pics"); }, picson: () => { ui.pics = 0; draw("pics"); },
    tobench: () => tab("adv", "bench"), bench: () => { ui.bench = true; draw("benchgo"); }, benchno: () => { ui.bench = false; draw("bench"); },
    benchgo: async () => { ui.bench = false; await ask("start_overhead_test"); }, benchstop: () => ask("stop_overhead_test"),
    cfg: () => ask("open_config_dir"),
    shots: () => { shots = !shots; draw("shots"); }, asks: () => save({ ask_feedback: d.s.ask_feedback === false }),
    copysay: async () => { const at = await ask("copy_feedback", { words, pictures: shots }); if (at) { ui.sent = at; toast("Copied. Press Ctrl+V in your chat to paste it."); draw("copysay"); } }, seesent: () => ask("reveal_file", { path: ui.sent }),
    updates: () => save({ auto_update: d.s.auto_update === false }), checkupdate: () => { if (Updates.can(d.update, d.status?.game_running)) ask("check_update"); }, updatenow: () => ask("install_update"),
    goback: async () => { if ((await globalThis.ask(Updates.backHtml(d.update))) === "back") ask("go_back"); },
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
    d.shrinking = Games.shrinking(); root = $(".se"); drawn = { "#se-tabs": menu(), "#se-ver": version(), "#se-rows": body() };
    wire(); typed(); if (ui.tab === "rec") startMic();
    if (ui.tab === "you" && TABS.you.bad()) $("#f-name", root).closest(".se-row").classList.add("bad");
    loadOlder(); loadFolder(); loadSpace(); loadIcon(); loadFull().then(() => draw());
  }
  // The app's own news, once a second: drawn only where it says something new.
  function refresh() {
    if (!here()) return;
    // On the first page only what Windows can record may still come.
    if (first) { const had = whole(); d.status = state.status; if (whole() !== had && $("#se-mic1", root)) { $("#se-mic1", root).innerHTML = firstMic(); startMic(); } return; }
    // Videos went, or another folder is in use: what takes the space is counted again.
    const was = d.status; d.status = state.status;
    if (was && d.status && (d.status.footage_gb < was.footage_gb || d.status.folder !== was.folder)) loadSpace();
    d.shrinking = Games.shrinking(); d.update = Updates.now; if (d.status?.game_running && ui.diff === true) closeDiff();
    draw();
  }

  // ------------------------------------------------------------- first start
  function setup() {
    use({ s: state.settings, rates: state.rates, status: state.status });
    first = true;
    const back = document.createElement("div"); back.className = "se-back"; back.innerHTML = welcome();
    document.body.appendChild(back); document.body.classList.add("welcome"); $("main").inert = true;
    root = back; wire(); startMic();
    loadFolder().then(() => { if (first && $(".se-step", root) && !$(".se-step", root).contains(document.activeElement)) drawFirst(); });
    $("#f-name", root).focus();
  }
  async function finish() {
    const mic = $("#f-mic", root)?.value ?? d.s.mic_device;
    try { state.settings = await invoke("save_settings", { settings: { ...d.s, player_name: ui.name.trim(), mic_device: mic, setup_done: true } }); }
    catch (e) { toast(esc(e)); return; }
    MicCheck.stop(); root.innerHTML = effects(); root.scrollTop = 0; $("[data-f=low]", root).focus();
  }
  function begin() {
    root.remove(); root = null; first = false;
    document.body.classList.remove("welcome"); $("main").inert = false; route();
  }

  return { ROOM, use, page, body, menu, version, welcome, effects, play, nearest, step, up, result, perGame, fits, more, render, refresh, setup, TABS };
})();
if (typeof module !== "undefined") module.exports = SettingsPage;
