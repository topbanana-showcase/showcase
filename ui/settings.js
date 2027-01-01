// Settings: four cards on one page, and Feedback under them. What few people
// need is a page further, behind a card's "More". A change is saved the moment
// it's made. The sizes come from the app (settings.rs).
const SettingsPage = (() => {
  const CAPS = [10, 20, 30, 40, 60, 80, 100, 150, 200, 300, 400];
  const LEVELS = { low: "Low", av1: "AV1", medium: "Medium", high: "High" }; // av1: only from a PC that can make it
  const SAID = { shots: "Add pictures of what you corrected", asks: "Ask me how it went after I play", catchUp: "Finish my stats when the PC starts", pics: "Save extra pictures", range: "Keep practice range games", same: "Make all voices equally loud", stars: "Save my gold star highlights", bots: "Highlights from bot matches", sharp: "Keep whole games in full quality", saved: "Saved highlights in full quality", updates: "Update automatically" };
  // d: what the page knows. s: the settings; rates: the ways to save videos;
  // status: the app's; sessions: the games; older: what could still be made
  // smaller; folder: { free_gb }; full: a folder with more videos than the limit
  // allows: { dir, loses, used_gb }, now: it's in use already;
  // update: see updates.js.
  // ui: what is open or asked right now. tab: "all" is the page with the cards,
  // the others are behind them (VIEWS).
  let d = {}, ui = {};
  function use(data, more) { d = data; ui = { tab: "all", lower: null, folder: false, older: false, bench: false, diff: false, name: data.s?.player_name || "", mic: null, test: false, picks: data.s?.record_filter === "custom", ...more }; }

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
  const small20 = (v, { s, rates } = d) => (v ? (v.gb_per_hour + (s.record_audio !== false ? (s.game_only || s.mic_device === "off" ? rates.tracks_no_mic : rates.tracks) : 0)) / 3 : 0);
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
  // The three most people need, by the size they come to. Normal is what a new
  // install saves (NEW in settings.rs), High the recording as it is. The rest
  // is behind "More".
  function presets() {
    const fps = Math.min(...d.rates.choices.map((c) => c.fps)), all = d.rates.choices.filter((c) => c.fps === fps), low = Math.min(...all.map((c) => c.height));
    const at = (q) => all.find((c) => c.height === low && c.quality === q), list = [["small", "Small", at("low")], ["normal", "Normal", at("av1") || at("medium")], ["high", "High", all.find((c) => !c.smaller)]];
    return list.filter(([, , c], i) => c && list.findIndex((x) => x[2] === c) === i);
  }
  const size = (c) => `${gb1(perGame(c))} a game`;
  function games() {
    const s = d.s, now = s.record_filter || "all", none = "Other modes aren't recorded and get no stats.";
    const list = [["all", "Every game"], ["ranked", "Only ranked"], ...(ui.picks ? [["custom", "My own pick"]] : [])];
    return row("Which games", now === "all" ? "The games Showcase records" : now === "custom" ? `Only ${esc((s.record_modes || []).join(", ") || "no mode at all")}. ${none}` : none, side("Which games", "games", now, list));
  }
  const bots = () => row(SAID.bots, `Show them on Home${BestMoments.together() ? "" : ", in Highlights"} and in the montage too`, sw("bots", d.s.bot_highlights !== false));
  // Said right where the quality is picked: what you pick here comes after the recording (the owner missed it, 1 January).
  const shot = (v) => (v.recorded ? `Games are recorded in ${v.recorded.height}p. ` : "");
  function quality() {
    const v = now(); if (!v) return "";
    const list = presets(), on = list.find(([, , c]) => c.height === v.height && c.fps === v.fps && c.quality === v.quality);
    return row("Quality", `${shot(v)}Pick what they're saved in after that. Higher looks better, but takes more space.`, pick("preset", "Quality", on?.[0] || "own", [...list.map(([k, t, c]) => [k, `${t}, ${size(c)}`]), ...(on ? [] : [["own", `My own pick, ${size(v)}`]])]));
  }
  // The same, picked piece by piece. Every choice says what a game takes with it.
  function exact() {
    const v = now(); if (!v) return "";
    const lead = `<p class="se-lead">${shot(v)}Pick what they're saved in after that. Your stats stay the same.</p>`;
    if (v.quality == null) return lead + row("Your current setting", `${v.height}p, ${v.fps} fps, ${size(v)}. This is from an older version of Showcase. You can keep it, or switch to one of the new ones.`, btn("switch", "Switch"));
    const r = v.recorded, all = d.rates.choices, a = (c) => (c ? `, ${size(c)}` : "");
    const heights = uniq(all.map((c) => c.height)).sort((a, b) => a - b), rates = uniq(all.filter((c) => c.height === v.height).map((c) => c.fps)).sort((a, b) => a - b), levels = all.filter((c) => c.height === v.height && c.fps === v.fps);
    const is = (o) => all.find((c) => Object.entries(o).every(([k, x]) => c[k] === x));
    return lead + row("Resolution", `Higher means a sharper picture.${heights.includes(720) ? " At 720p, small text gets harder to read." : ""}`, pick("height", "Resolution", v.height, heights.map((h) => [h, h + "p" + a(is(nearest("height", h)))])))
      + (rates.length < 2 ? "" : row("Frame rate", r.fps === 120 || (r.height === 1440 && r.fps === 60) ? `Higher looks smoother, but it can slow your game down. <button class="se-link" data-f="tobench">Benchmark</button> shows by how much.` : "Higher looks smoother", pick("fps", "Frame rate", v.fps, rates.map((f) => [f, f + " fps" + a(is(nearest("fps", f)))]))))
      + row("Detail", `Higher looks clearer when a lot is happening.${levels.some((c) => c.quality === "av1") ? " AV1 looks nearly as good as Medium in a smaller file." : ""}`, pick("quality", "Detail", v.quality, levels.map((c) => [c.quality, LEVELS[c.quality] + a(c)])));
  }
  // Where the game draws its HUD. The app reads your stats off the screen and never looks into the
  // game's files, so whoever changed it there says so here. The names are the game's own.
  const SHAPES = ["4:3", "16:10", "16:9", "21:9", "32:9"];
  const shapes = (key, label, now, none) => pick(key, label, now, [none, ...SHAPES.map((x) => [x, x]), ...(now === none[0] || SHAPES.includes(now) ? [] : [[now, String(now).replace(/^(\d+\.\d\d)\d+/, "$1")]])]);
  const hudRows = (s = d.s) => row("In-game HUD Scale", "How big the HUD is", `<span class="se-pct"><input type="text" inputmode="numeric" data-f="hudsize" aria-label="HUD scale in percent" value="${Math.round(s.hud_size ?? 100)}" maxlength="3" spellcheck="false"><i>%</i></span>`)
    + row("Aspect Ratio (In-game HUD)", "The shape of the HUD", shapes("hudshape", "Aspect Ratio (In-game HUD)", s.hud_shape || "fill", ["fill", "Fill Screen"]))
    + row("Menu aspect ratio", "The shape of the menus, on an ultrawide screen", shapes("menushape", "Menu aspect ratio", s.menu_shape || "16:9", ["fill", "Fill Screen"]))
    + row("Stretched resolution", "Only if you play stretched. Pick the shape you stretch from.", shapes("stretched", "Stretched resolution", s.stretched_from || "", ["", "Not stretched"]));
  const inGame = () => `<p class="se-lead">In THE FINALS, these are under <b>Settings, Gameplay, Interface</b>. If you changed one there, set it the same here, or your stats may come out wrong.</p>${hudRows()}${d.status?.game_hdr ? row("HDR is on in Windows", "Showcase hasn't been tested with HDR yet. If your stats look wrong, try turning it off.") : ""}`;
  // When videos shrink, and what more in full quality costs. It can't come back,
  // so it's asked before that goes.
  function best() {
    const v = now(), on = sharp(d); if (!v?.smaller) return "";
    return `<p class="se-lead">Highlights from the last day you played stay in full quality until you play on another day. If you want to export one, it looks best before then.</p>`
      + row(SAID.saved, `Highlights you save aren't compressed. Each takes up to ${clipGb(true)}.`, sw("saved", savedFull()),
        ui.saved ? { say: "This also compresses the highlights you've already saved. It can't be undone.", acts: btns(btn("dosaved", "Turn it off", true), btn("nosaved", "Leave it on")) } : {})
      + row(SAID.sharp, `Your newest 3 games and all highlights aren't compressed. ${on ? "Takes" : "It would take"} about ${gb1(SHARP * 0.7 * less20(v))} more, plus ${gb1(0.3 * less20(v))} for each game.`, sw("sharp", on),
      ui.sharp ? { say: "This compresses your newest games and the highlights of older ones. It can't be undone.", acts: btns(btn("dosharp", "Turn it off", true), btn("nosharp", "Leave it on")) } : {});
  }
  const usual = (r) => r.height === 1080 && r.fps === 30 && r.bitrate <= 16e6 * (d.rates.wide || 1);
  const recorded = () => { const r = now()?.recorded; return !r ? "" : row("Recording quality", `Showcase uses this recording to get your stats. After that, the video is saved with the quality you picked.${usual(r) ? "" : " It's higher than usual because of what you picked."}`, `<b class="se-plain" role="status">${r.height}p, ${r.fps} fps, ${Math.round(r.bitrate / 1e6)} Mbps</b>`); };
  function olderGames() {
    const v = now(), n = d.older?.games || 0, frees = d.older?.bytes || 0;
    return (!v?.smaller || !n || frees < 1e8 ? "" : row("Games you already have", `${several(n, "older game is", "older games are")} not compressed yet.`, ui.older ? "" : btn("older", "Compress them"), ui.older ? { say: `This frees about ${gb(frees)}. It can't be undone.`, acts: btns(btn("doolder", "Compress them", true), btn("noolder", "Leave them")) } : {})) + shrunk();
  }
  // How far the shrinking is, as long as there is something to say about it.
  function shrunk() {
    const v = d.shrinking; if (!v) return "";
    const not = v.failed ? row("Videos that couldn't be compressed", `This PC couldn't compress ${several(v.failed, "game", "games")}, so the file stays large.`) : "";
    if (!(v.left || v.done.length)) return not;
    const saved = v.saved > 1e8 ? ` That saved ${gb(v.saved)}${v.left ? " so far" : ""}.` : "", g = v.now && v.game(v.now[0]);
    if (!v.left) return not + row("Compressed videos", `${several(v.done.length, "game is", "games are")} smaller now.${saved}`, btn("togames", "See them"));
    return not + row("Compressing videos", `${v.done.length} done, ${v.left} to go.${saved}<br>${v.paused ? "Paused while THE FINALS is open." : g ? `Now ${esc(g.map || "Unknown map")}, ${v.now[1]}%.` : "The next one starts in a moment."}`, btn("togames", "See them"));
  }
  // Two ways side by side (compare.js): closed until it's asked for, then over
  // the cards, as wide as the page.
  const canCompare = () => !!d.rates?.choices.some((c) => c.smaller);
  function difference() {
    if (!canCompare()) return "";
    const t = "See the difference";
    if (d.status?.game_running) return row(t, "Close THE FINALS to see this.");
    return row(t, "Compare two qualities on your last game", ui.diff === true ? "" : btn("diff", "Compare"), typeof ui.diff === "string" ? { say: esc(ui.diff) } : {});
  }
  const compared = () => (ui.diff === true && canCompare() && !d.status?.game_running ? `<section class="se-card se-wide"><div class="se-top"><h2>See the difference</h2>${btn("nodiff", "Close")}</div><p class="se-lead">The same 5 seconds of your last game, saved in two ways. Drag the line. Click the picture to pause it.</p><div id="se-diff"></div></section>` : "");

  // ------------------------------------------------------------- sound, room
  const soundOn = () => d.s.record_audio !== false;
  // Windows doesn't give the game's sound by itself: all of it or nothing, and no mic.
  const whole = () => !!d.status?.whole_sound;
  const wholeRow = () => row("Sound", soundOn() ? "Your version of Windows can't record the game's sound separately. Your videos have everything you hear, including Discord and music. Your mic isn't recorded." : "Your videos have no sound at all.", side("Sound", "hear", soundOn() ? "all" : "none", [["all", "Everything you hear"], ["none", "No sound"]]));
  const voiceOnly = () => d.s.voice_only !== false, gameOnly = () => !!d.s.game_only, micOn = () => d.s.mic_device !== "off";
  // What of the PC's sound is recorded: what you pick, what it says under it, and in full behind "More".
  const HEAR = { game: "Only the game", voice: "Game and voice chat", all: "Everything you hear", none: "No sound" };
  const hears = () => (!soundOn() ? "none" : gameOnly() ? "game" : voiceOnly() ? "voice" : "all");
  function hearRow() {
    const sub = { game: "No mic, no voice chat and no music", voice: micOn() ? "Your mic too, but no music" : "Without music", all: micOn() ? "Your mic and your music too" : "Your music too", none: "Your videos have no sound at all" };
    return row("What you hear in your videos", sub[hears()], pick("hear", "What you hear in your videos", hears(), Object.entries(HEAR)));
  }
  const listening = () => soundOn() && !whole() && !gameOnly() && micOn();
  // No sound from the mic: here just now, or in the last game until it's heard.
  const micQuiet = () => listening() && (ui.mic === "silent" || (ui.mic !== "heard" && !!d.micQuiet));
  // The app listens only once "Test" is pressed, another mic is picked, or the last game had nothing of it.
  const testing = () => listening() && !!ui.test;
  const micRow = () => row("Microphone", micQuiet() && ui.mic !== "silent" ? "Showcase didn't hear you in your last game. Say something." : testing() ? "Say something. The bar moves when Showcase hears you." : micOn() ? "Records your voice" : "Your voice isn't recorded", `<div class="se-mic"><select data-f="mic" id="f-mic" aria-label="Microphone"></select>${testing() ? `<div id="f-mic-bar"></div>${btn("stop", "Stop")}` : listening() ? btn("test", "Test") : ""}</div>`, { bad: micQuiet() }).replace(/<\/div>$/, `<p class="se-note" id="f-mic-note" role="status"></p></div>`);
  const sound = () => (whole() ? wholeRow() : hearRow() + (soundOn() && !gameOnly() ? micRow() : "") + (listening() ? row(SAID.same, "So you and your friends are easy to hear", sw("same", d.s.same_level !== false)) : ""));
  // Whether there is voice chat to record, and which.
  function voiceChat() {
    const apps = d.status?.voice_apps || [];
    return row("Right now", apps.length ? `Found ${esc(apps.join(" and "))}. Everyone in the call will be in your videos, including music bots and streams.` : "No voice chat is open right now. Showcase finds Discord, TeamSpeak and Mumble automatically.")
      + row("Discord in a browser, or Steam's own voice chat", `Showcase can't record these separately. If you use one of them, pick "${HEAR.all}".`);
  }
  const hearAll = () => row(HEAR.game, "No mic, no voice chat and no music.") + row(HEAR.voice, "The game, your mic and voice chat. Music isn't recorded.") + row(HEAR.all, "The game, your mic and everything else you hear, including music.") + row(HEAR.none, "Your videos have no sound at all.");
  const voices = () => row(SAID.same, "You and your friends sound equally loud, in your games and in clips. You can still change each volume yourself.");
  // The next step of the limit, from any number it may stand on. Up ends at what fits.
  const up = (c) => { const to = step(c, 1), top = most(); return top == null || to <= top ? to : Math.max(c, top); };
  const step = (c, by) => (by > 0 ? CAPS.find((x) => x > c) ?? c + 100 : c > CAPS.at(-1) + 100 ? c - 100 : [...CAPS].reverse().find((x) => x < c) ?? c);
  // What happens when it's full (`in_line` in store.rs). Said wherever the space is shown or picked: here, on the Games page and at the first start.
  const ROOM = "<b class=\"st-self\">Showcase deletes old videos automatically.</b> <span>When it's full, the oldest are deleted first. Your stats and everything you saved are always kept.</span>";
  // A limit that keeps all of a full folder's videos, with room for new games.
  const raised = (f) => (f.used_gb == null ? 0 : CAPS.find((x) => x >= f.used_gb + 5 && x > d.s.storage_cap_gb) ?? Math.max(Math.ceil((f.used_gb + 5) / 100) * 100, d.s.storage_cap_gb));
  // How full it is, and what that means in games: the first thing on its card.
  function used() {
    const st = d.status, less = tight(cap()), c = less ?? cap(), n = fits(c), has = st?.footage_gb ?? 0;
    if (!now()) return "";
    const room = !n ? `That's too little room for one game.${less != null ? ` The drive has room for only ${gb(less * 1e9)} now.` : ""}` : less != null ? `The drive has room for only ${gb(less * 1e9)} now, about <b>${several(n, "game")}</b>.` : `${cap()} GB fits about <b>${several(n, "game")}</b>.`;
    return `<div class="se-used" role="status"><b>${has < 10 ? has.toFixed(1) : Math.round(has)} GB</b> of ${Math.round(c)} GB used<i><i style="width:${Math.min(100, (100 * has) / c).toFixed(1)}%"></i></i><p>${room} ${ROOM}</p></div>`;
  }
  const limitRow = (sub, c = cap()) => row("Space for videos", sub, `<div class="se-step"><button class="btn" data-f="less" aria-label="Less space" ${step(c, -1) === c ? "disabled" : ""}>−</button><b aria-live="polite">${c} GB</b><button class="btn" data-f="more" aria-label="More space" ${up(c) === c ? "disabled" : ""}>+</button></div>`,
    ui.lower != null && ui.lose ? { say: `This deletes your ${ui.lose === 1 ? "oldest video" : `${ui.lose} oldest videos`}.`, acts: btns(btn("lower", ui.lose === 1 ? "Delete it" : "Delete them", true), btn("nolower", ui.lose === 1 ? "Keep it" : "Keep them")) } : {});
  // What one game takes, and what changes by itself.
  function oneGame() {
    const v = now(), st = d.status; if (!v) return "";
    const has = st?.footage_gb ?? 0, after = has - (st?.soon_gb ?? 0);
    return row("Size of a game", `A 20-minute game takes about ${gb1(perGame())}.${v.smaller ? ` Right after you play it's about ${gb1(small20(v) + less20(v))}, until its stats are ready.` : ""}${after < has - 0.5 ? ` Your videos will go from ${Math.round(has)} GB to about ${Math.round(after)} GB once the newest games are compressed.` : ""}`);
  }
  // What lies in OneDrive's folder is uploaded, and the app says that everything stays on the PC.
  const inOneDrive = (dir) => /[\\/]OneDrive( - [^\\/]+)?([\\/]|$)/i.test(dir || "");
  // On the card only while there is something about it to know or to answer.
  const folderAsks = () => !!(d.status?.folder_missing || d.status?.folder_waits || d.full || inOneDrive(d.s.recordings_dir));
  function folder() {
    const miss = d.status?.folder_missing, waits = !!d.status?.folder_waits, full = d.full, older = (d.s.older_dirs || []).length;
    const free = d.folder?.free_gb, dir = esc(d.s.recordings_dir);
    return row("Videos folder", `<span class="se-path">${dir}</span>${free == null || miss ? "" : `, ${Math.round(free)} GB free`}${inOneDrive(d.s.recordings_dir) ? "<br>This folder is in OneDrive, so your videos may be uploaded there, even while you play. If you don't want that, pick a folder outside OneDrive." : ""}${waits ? `<br>Showcase switches to it ${d.status.game_running ? "once your game is over" : "in a few minutes, once it's done with a video"}.` : older ? `<br>Games in your old folder${older === 1 ? " stay there and don't" : "s stay there and don't"} count toward the limit.` : ""}`, ui.folder || full ? "" : btn("folder", "Change"),
        full ? { say: `There are more videos ${full.now ? "here" : "there"} than your limit allows. ${full.loses === 1 ? "The oldest one would" : `The ${full.loses} oldest would`} be deleted${full.now ? ", but not until you choose" : ""}.`, acts: btns(raised(full) ? btn("fullmore", `Raise the limit to ${raised(full)} GB`, true) : "", btn("fullgo", full.loses === 1 ? "Delete it" : "Delete them"), full.now ? "" : btn("nofull", "Cancel")) }
        : ui.folder ? { say: "New games will go to the new folder. The games you already have stay where they are and stay in your list. Old videos in the new folder are deleted automatically too.", acts: btns(btn("browse", "Pick a folder", true), btn("nofolder", "Cancel")) }
        : miss ? { bad: true, say: `This folder can't be opened. New games go to ${esc(miss[1])} until its drive is back.`, acts: btn("retry", "Try again") } : {});
  }

  // The few that may be the highlight of their match.
  const savedFull = () => d.s.saved_sharp !== false;
  // A clip's video is in two pieces of two minutes, at most.
  const clipGb = (full) => { const v = now(), one = v && (small20(v) + (full ? less20(v) : 0)) / 5; return !one || (one > 0.4 && one < 0.6) ? "half a GB" : `${Math.ceil(one * 10) / 10} GB`; };
  const stars = (sub = `Your very best highlights get a gold star and are always kept. Each takes up to ${clipGb(savedFull())}.`) => row(SAID.stars, sub, sw("stars", d.s.save_stars !== false));

  // Everything the app keeps, biggest first, until it adds up.
  function space() {
    const v = d.space; if (!v) return `<p class="se-lead">${d.space === null ? "Couldn't check this right now." : "Counting…"}</p>`;
    const p = v.parts, games = (n) => several(n, "game");
    const list = [
      ["Full-size videos", !now()?.smaller ? games(p.full.count) : sharp(d) ? "your newest games, and the highlights of older ones" : "your latest highlights, and games that aren't compressed yet", p.full.bytes],
      ["Compressed videos", games(p.small.count), p.small.bytes],
      [p.montages?.count ? "Saved games, highlights and montages" : "Saved games and highlights", `${games(p.kept.count)}${p.montages?.count ? ` and ${several(p.montages.count, "montage")}` : ""}, never deleted automatically`, p.kept.bytes + (p.montages?.bytes || 0)],
      ["Clips you made", several(p.clips.count, "clip"), p.clips.bytes],
      ["Small pictures", "for the timeline and for getting your stats", p.pictures.bytes],
      ["Stats and reports", "", p.stats.bytes],
      ["Extra pictures", "for when your stats come out wrong", p.extra?.bytes],
      ["Everything else in the folder", "like a recording that isn't a game yet, or a clip you just copied", p.other.bytes],
      ["Your old folders", "", v.older],
    ].filter((l) => l[2] > 0).sort((a, b) => b[2] - a[2]), most = list[0]?.[2] || 1;
    return `<p class="se-lead"><b>${gb(v.total + v.older)}</b> in all. The drive has ${gb(v.free)} free of ${gb(v.drive)}.</p>`
      + `<ul class="se-space">${list.map(([t, sub, b]) => `<li><span>${t}${sub ? ` <small>${sub}</small>` : ""}</span><i><i style="width:${Math.max(0.5, (100 * b) / most).toFixed(1)}%"></i></i><b>${little(b)}</b></li>`).join("")}</ul>`;
  }

  // ------------------------------------------------------------- startup
  // Said at the first start too: the same words.
  const STEAM = "If you start the game in Steam while Showcase is closed, nothing gets recorded and you won't get stats.";
  // The two icons, each with a button that puts it on the desktop. d.icon, d.both: whether it's there, null while that isn't known.
  const putIcon = (f, words = "Put it on my desktop") => (d[f] ? `<b class="se-there" role="status">It's on your desktop</b>` : `<button class="btn" data-f="${f}" ${d[f] == null ? "disabled" : ""}>${words}</button>`);
  const iconRow = () => row("Open only Showcase", "This icon opens Showcase without starting the game", `<div class="se-icon">${Marks.shortcut("Showcase")}${putIcon("icon")}</div>`);
  const startup = () => row("How to start the game", "This icon opens Showcase and THE FINALS together. If you start the game while Showcase is closed, nothing gets recorded.", `<div class="se-icon">${Marks.shortcut()}${putIcon("both")}</div>`)
    + iconRow()
    + row("When it runs", "Showcase keeps running in the background while you play. When you stop, it finishes your stats and closes automatically.");

  // ------------------------------------------------------------- the app
  // The benchmark's result in words. `sway`: how far apart the
  // two can come out by chance, so a difference below it means nothing.
  function result(b) {
    if (b.with == null || b.without == null) return "Showcase couldn't see your FPS often enough last time, so there's no result. Set the game's In-Game Performance Overlay to Advanced, keep the top right of the screen clear, and play for the full 6 minutes.";
    const a = Math.round(b.with), o = Math.round(b.without), less = o - a;
    // More than a twentieth of the speed: what the app costs would drown in it.
    if (b.sway > b.without / 20 && Math.abs(b.without - b.with) <= b.sway) return "Your FPS changed too much to give a result this time. Try running it again.";
    return `Your game ran at <b>${a} FPS</b> while recording and <b>${o} FPS</b> without recording. ${Math.abs(b.without - b.with) <= b.sway || less === 0 ? "That's no real difference: the game goes up and down by that much on its own." : less > 0 ? `So recording costs about ${less} FPS.` : "So recording made no difference."} Checking your FPS may use a little performance too, but the test doesn't work without it.`;
  }
  // What to do, in order; the first is the button.
  const STEPS = ["Press Start. You can open the game before or after.",
    "In THE FINALS, go to <b>Settings, Video</b>. Set In-Game Performance Overlay to Advanced, turn VSync off and set Frame Rate Limit as high as it goes.",
    "Go to the practice range and play for 6 minutes. Don't start a match, because it wouldn't be saved. Keep the top right of the screen clear, so Showcase can see your FPS.",
    "Don't go back to the main menu before the 6 minutes are over. That ends the benchmark.",
    "Come back here for the result. Then you can set VSync and Frame Rate Limit back to what you had."];
  function bench() {
    const st = d.status, run = st?.overhead_test, wait = st?.benchmark_waiting, last = st?.benchmark, t = "Benchmark", sub = "Shows how many FPS recording costs you. You play in the practice range for 6 minutes, and that round isn't saved.";
    if (run) return row(t, sub, btn("benchstop", "Stop"), { say: st.benchmark_unread ? `${esc(run)} <b>Showcase can't see your FPS right now.</b> Set the game's In-Game Performance Overlay to Advanced, and keep the top right of the screen clear.` : `${esc(run)} Keep playing, and don't go back to the main menu: that ends it.` });
    if (wait) return row(t, sub, btn("benchstop", "Stop"), { steps: STEPS.slice(1), say: st.benchmark_next ? "You already have a round in this game, so the benchmark waits for your next one." : "Ready. It starts automatically when you play. It turns off after 30 minutes without a game, or when you close Showcase." });
    if (ui.bench) return row(t, sub, btns(btn("benchgo", "Start", true), btn("benchno", "Cancel")), { steps: STEPS });
    return row(t, sub, btn("bench", last ? "Run again" : "Run"), last ? { say: `${result(last)} <span class="se-when">${esc(when(last.at_ms).day)}</span>` } : {});
  }
  // The version and its button. A copy the installer didn't put here gets no
  // updates, and says so.
  let own = "";
  globalThis.__TAURI__?.app?.getVersion().then((v) => { own = v; refresh(); }).catch(() => {});
  const called = () => { const v = d.update?.now || own; return v ? `Version ${esc(v)}` : "Showcase"; };
  const NEWS = `<a class="se-link" href="#/settings/new">What's new</a>`;
  function version() {
    const u = d.update; if (u === undefined) return "";
    const say = (line, button = "") => `<div class="se-v"><h2>${called()}</h2>${NEWS}</div><p class="se-lead" role="status">${line}</p>${button ? btns(button) : ""}`;
    if (!u) return say("This copy of Showcase can't update. To get updates, install it with the installer.");
    const playing = !!d.status?.game_running, line = Updates.line(u, d.s.auto_update !== false, playing);
    if (u.going_back) return say(line);
    const back = u.before && !u.asked ? btn("goback", `Go back to ${esc(u.before)}`) : "";
    if (u.state === "ready") return say(line, (u.asked ? "" : btn("updatenow", "Update now", true)) + back);
    return say(line, btn("checkupdate", playing ? "Close THE FINALS first" : "Check for updates").replace(">", ` aria-disabled="${!Updates.can(u, playing)}">`) + back);
  }
  // On the card: which one it is, and a word only when there is news about it.
  function versionRow() {
    const u = d.update; if (u === undefined) return "";
    const news = u && (u.state === "ready" || u.going_back || u.stuck);
    return row(called(), !u ? "This copy can't update" : news ? Updates.line(u, d.s.auto_update !== false, !!d.status?.game_running) : "", news && u.state === "ready" && !u.asked && !u.going_back ? btn("updatenow", "Update now", true) : NEWS);
  }
  // The app's own word: whose work it's based on, its license.
  const about = () => `<p class="se-lead">Showcase. Based on Finals Replay by QuentinSoftpaw. Fan-made, not affiliated with Embark Studios.</p><p class="se-lead">It never touches the game. It records the game window like any screen recorder, and gets your stats from what's on screen.</p><p class="se-lead">Free and open source, under the GNU GPL license. The source code is on GitHub.</p>`;
  const help = () => row(SAID.pics, `Helps us fix wrong stats. They can show chat and your friends' names, and take up to ${d.s.diagnostics_cap_gb ?? 3} GB.${d.s.diagnostics ? "<br>They're in the folder <b>diagnostics</b>, where your videos go." : ""}`, sw("pics", d.s.diagnostics),
      ui.pics ? { say: `This also deletes the pictures saved so far, ${little(ui.pics)}.`, acts: btns(btn("picsoff", "Turn it off", true), btn("picson", "Leave it on")) } : {})
    + row("App data folder", "Your settings and the log file, if someone helping you asks for them", btn("cfg", "Open"));
  // Only in a copy the installer didn't put here: for whoever builds the app.
  const builder = () => (d.update === null ? row(SAID.range, "For testing. They're kept like saved games and never count in your stats.", sw("range", d.s.keep_range)) + recorded() : "");

  // ------------------------------------------------------------- feedback
  // What they type stays while the app is open. Nothing is sent: the app puts
  // one small text file on the clipboard, and they paste it.
  let words = "", shots = false;
  const tell = () => `<div class="se-row"><label for="f-words"><h3>What works well, and what doesn't?</h3></label><textarea id="f-words" data-f="words" rows="8" placeholder="Anything helps. If a number is wrong, tell us which game it was." spellcheck="true"></textarea><div class="se-say" role="status"><p>${ui.sent ? "Copied. Send it to the developer: press <b>Ctrl+V</b> in your chat with them." : "This copies a small file. Paste it in your chat with the developer."}</p>${btns(ui.sent ? btn("seesent", "Show the file") : "", btn("copysay", ui.sent ? "Copy again" : "Copy feedback", true))}</div></div>`;
  const inside = () => `<ul class="se-in">${["What you typed", "Your last 10 games: stats, highlights, your thumbs up and down, and what you corrected", "Your scoreboard row, if our stats didn't match it", "Where the video has gaps, and how loud your mic was", "Your settings, and when you changed one or deleted a game", "Your Windows version, screens, graphics cards and how full your drive is", "The log file"].map((t) => `<li>${t}</li>`).join("")}</ul>
      <h3>What's not in it</h3><ul class="se-in"><li>Video or sound</li><li>Other players' names, unless you corrected one</li></ul><p class="se-lead">Showcase never sends anything on its own.</p>`
    + (typeof Dial === "undefined" ? "" : Dial.row(row)) // TEMPORARY-DIAL
    + row(SAID.shots, "Up to 8 pictures from your videos. They can show other players' names.", sw("shots", shots))
    + row(SAID.asks, "Shows a small reminder on the home page.", sw("asks", d.s.ask_feedback !== false));

  // ------------------------------------------------------------- the page
  const NAME = "Type your name so Showcase knows which elims are yours.";
  const nameRow = (note = true, sub = "So Showcase can find your elims. Leave out your club tag.") => row("Your name in the game", sub, `<input type="text" data-f="name" id="f-name" value="${esc(ui.name)}" aria-label="Your name in the game" autocomplete="off" spellcheck="false">`, { bad: note && !ui.name.trim() }).replace(/<\/div>$/, `<p class="se-note" id="f-name-note" role="status">${ui.name.trim() || !note ? "" : NAME}</p></div>`);
  // The four cards: what most people may want to change, and what needs them right now.
  const CARDS = {
    video: { t: "Video", more: () => (d.status?.overhead_test ? "Benchmark is running" : d.status?.benchmark_waiting ? "Benchmark is ready" : "More"), rows: () => games() + quality() + difference() },
    sound: { t: "Sound", more: () => (whole() ? "" : "More"), rows: sound },
    storage: { t: "Storage", more: () => "More", rows: () => `${used()}${folderAsks() ? folder() : ""}${limitRow("The most your videos can take up")}${stars(`Your very best ones are always kept, up to ${clipGb(savedFull())} each`)}` },
    app: { t: "You and the app", more: () => "More", rows: () => `${nameRow()}${row(SAID.catchUp, "Opens Showcase only if a game still needs its stats", sw("catchUp", d.s.catch_up))}${d.update ? row(SAID.updates, "Installs new versions when you're not playing", sw("updates", d.s.auto_update !== false)) : ""}${versionRow()}` },
  };
  const onCard = (k) => { const c = CARDS[k], m = c.more(); return `<div class="se-top"><h2>${c.t}</h2>${m ? `<a class="se-more" href="#/settings/${k}"${m === "More" ? ` aria-label="More about: ${c.t}"` : ""}>${m}</a>` : ""}</div>${c.rows()}`; };
  const card = (t, html, id = "") => (html ? `<section class="se-card"${id && ` id="${id}"`}>${t ? `<h2>${t}</h2>` : ""}${html}</section>` : "");
  const two = (left, right) => `<div class="se-cards se-far"><div>${left.join("")}</div><div>${right.join("")}</div></div>`;
  // Behind "More", and what has a page of its own.
  const VIEWS = {
    video: { t: "Video", rows: () => two([card("Quality", exact()), card("Bot matches", bots()), card("For testing", builder())], [card("Your settings in THE FINALS", inGame(), "se-hud"), card("What stays in full quality", best()), card("Speed", bench())]) },
    sound: { t: "Sound", rows: () => (whole() ? two([card("", wholeRow())], []) : two([card("What you can pick", hearAll())], [card("Voice chat", voiceChat() + voices())])) },
    storage: { t: "Storage", rows: () => two([card("Your videos", folder() + oneGame() + olderGames())], [card("What's using the space", space())]) },
    app: { t: "You and the app", rows: () => two([card("Starting it", startup(), "se-start")], [card("", version(), "se-ver"), card("If something is wrong", help()), card("About", about())]) },
    say: { t: "Feedback", rows: () => two([card("", tell())], [card("What's in the file", inside())]) },
    new: { t: "What's new", rows: () => `<div class="se-news">${WhatsNew.page()}</div>` },
  };
  // The addresses from when Settings was a menu, which the app's messages still lead to.
  const WAS = { you: "all", rec: "all", room: "all", run: "app", adv: "app" }, SPOT = { you: "#se-app", rec: "#se-video", room: "#se-storage", run: "#se-start" };
  const cards = () => `<div id="se-over">${compared()}</div><div class="se-cards">${Object.keys(CARDS).map((k) => `<section class="se-card" id="se-${k}">${onCard(k)}</section>`).join("")}</div><div class="se-foot"><a class="btn primary" href="#/settings/say">Give feedback</a></div>`;
  const body = () => (ui.tab === "all" ? cards() : VIEWS[ui.tab].rows());
  const page = () => `<div class="page se"><div class="se-head">${ui.tab === "all" ? "<h1>Settings</h1>" : `<a class="gm-back" href="#/settings">Settings</a><h1>${VIEWS[ui.tab].t}</h1>`}</div><div id="se-rows">${body()}</div></div>`;
  const firstLimit = () => { const top = most() ?? Infinity, n = fits(Math.min(d.s.storage_cap_gb, top)); return limitRow(`${n ? `Room for about ${several(n, "game")}. ` : ""}${ROOM}${top < d.s.storage_cap_gb ? ` The drive has room for only ${top} GB now.` : ""}`, d.s.storage_cap_gb); };
  const firstHud = () => (ui.hud ? `<p class="se-lead">In THE FINALS, these are under <b>Settings, Gameplay, Interface</b>. Set them the same here.</p>${hudRows()}` : row("Did you change the HUD in THE FINALS?", "Like its size or shape, or if you play on a stretched resolution. If not, skip this.", btn("hudopen", "Yes, set it here")));
  const welcome = () => `<div class="se-first" role="dialog" aria-modal="true" aria-labelledby="setup-title"><h1 id="setup-title">Welcome</h1><p class="se-what">This app records your games of THE FINALS. After each one you get your stats, your highlights and the video. It never touches the game. It only records your screen and gets everything from the video. Everything stays on your PC.</p><p class="se-what">Showcase only reads English, so set THE FINALS to English before you play.</p>${nameRow(false)}<div id="se-mic1">${firstMic()}</div>${firstLimit()}${stars()}<div id="se-hud1">${firstHud()}</div><div class="se-end"><p id="f-need" ${ui.name.trim() ? "hidden" : ""}>Type your name first</p><button class="btn primary se-done" data-f="done" ${ui.name.trim() ? "" : "disabled"}>Next</button></div><p class="se-fan">Fan-made. Not affiliated with or endorsed by Embark Studios.</p></div>`;
  const firstMic = () => (whole() ? wholeRow() : row("Microphone", voiceOnly() ? "Records your voice. Your videos also have the game and voice chat, but no music." : "Records your voice. Your videos also have everything else you hear, including music.", `<div class="se-mic"><select data-f="mic" id="f-mic" aria-label="Microphone"></select><div id="f-mic-bar"></div></div>`).replace(/<\/div>$/, `<p class="se-note" id="f-mic-note" role="status"></p></div>`));
  // Then the game's setting that matters, on a page of its own so nobody misses it. (Until
  // both kinds of display are read equally well.)
  const effects = () => `<div class="se-first se-low" role="dialog" aria-modal="true" aria-labelledby="low-title"><h1 id="low-title">${esc(WhatsNew.EFFECTS.title)}</h1>${WhatsNew.EFFECTS.pic}<p class="se-what">${esc(WhatsNew.EFFECTS.text)}</p><button class="btn primary se-done" data-f="low">Next</button></div>`;
  // Last the one thing to remember, also by itself.
  // Two ways, side by side: both record the same, so there is nothing to choose for good.
  const way = (n, title, pic, steps, more = "") => `<section class="se-way"><h2>${n}. ${title}</h2><div class="se-pics">${pic}</div><ol>${steps.map(([t, p]) => `<li><h3>${t}</h3><p>${p}</p></li>`).join("")}</ol>${more}</section>`;
  const THEN = '<svg class="se-then" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3" aria-hidden="true"><path d="M3 12h17M13 5l7 7-7 7"/></svg>';
  const STEAMS = `<span class="lnk se-steam" role="img" aria-label="THE FINALS in your Steam library"><i>Play</i><b>THE FINALS in Steam</b></span>`;
  const ICON2 = "Put the Showcase icon on my desktop"; // two pictures stand over it
  const play = () => `<div class="se-first se-play" role="dialog" aria-modal="true" aria-labelledby="play-title"><h1 id="play-title">Two ways to start</h1><p class="se-what">Both work the same, so use whichever you like. Your stats and videos are in Showcase a few minutes after each game.</p><div class="se-ways">
    ${way(1, "One icon does both", Marks.shortcut(), [["Double-click it on your desktop", "It opens Showcase and starts THE FINALS through Steam."], ["Play", "Showcase records automatically."]], `<div class="se-put" data-put="both">${putIcon("both")}</div>`)}
    ${way(2, "Showcase first, then the game", Marks.shortcut("Showcase") + THEN + STEAMS, [["Open Showcase and leave it open", "You can minimize it."], ["Start THE FINALS in Steam", "Just like you always do. Showcase records automatically."]], `<div class="se-put" data-put="icon">${putIcon("icon", ICON2)}</div>`)}</div>
    <p class="se-warn"><b>Showcase has to be open while you play.</b> ${STEAM}</p><button class="btn primary se-done" data-f="got">Got it</button></div>`;

  // ------------------------------------------------------------- at work
  let root = null, first = false, drawn = {}, sending = Promise.resolve(), waiting = 0, nameT;
  const here = () => !!root?.isConnected;
  const put = (id, html) => { if (drawn[id] === html) return false; drawn[id] = html; $(id, root).innerHTML = html; return true; };
  // What is drawn by itself: on the page with the cards each card, else the page.
  const pieces = () => (ui.tab === "all" ? [["#se-over", compared()], ...Object.keys(CARDS).map((k) => ["#se-" + k, onCard(k)])] : [["#se-rows", body()]]);
  // Only what changed is drawn again. The mic's row stays the same one while the
  // app is listening for it, and so does the field that is typed in.
  function draw(focus) {
    if (!here() || first) return;
    const at = root.ownerDocument.activeElement, f = focus || at?.closest?.("[data-f]")?.dataset.f, caret = at?.id === "f-name" && root.contains(at) ? [at.selectionStart, at.selectionEnd] : null;
    const mic = $(".se-row:has(#f-mic)", root), main = root.parentElement, top = main.scrollTop;
    if (pieces().map(([id, html]) => put(id, html)).includes(true)) {
      if (!mic?.isConnected) {
        const place = $(".se-row:has(#f-mic)", root), bar = (r) => !!r && !!$("#f-mic-bar", r);
        if (place && mic && bar(mic) === bar(place)) { $(".se-t", mic).innerHTML = $(".se-t", place).innerHTML; mic.className = place.className; place.replaceWith(mic); } else startMic();
      }
      typed(); main.scrollTop = top;
    }
    // The two videos stay the same ones too.
    const hole = $("#se-diff", root);
    if (hole && Compare.box) { hole.replaceWith(Compare.box); Compare.using(now()); }
    if (f && root.ownerDocument.activeElement?.dataset?.f !== f) { const el = $(`[data-f="${f}"]:not(:disabled)`, root); el?.focus({ preventScroll: !focus }); if (caret && el?.id === "f-name") el.setSelectionRange(...caret); }
  }
  const typed = () => { const el = $("#f-words", root); if (el) el.value = words; };
  // The mics to pick from, and the bar if it is there.
  function startMic() {
    const sel = $("#f-mic", root), bar = $("#f-mic-bar", root); if (!sel) return MicCheck.stop();
    fillMics(sel, d.s.mic_device || ""); if (!bar) return MicCheck.stop();
    MicCheck.start(sel, bar, $("#f-mic-note", root), (heard) => {
      ui.mic = heard ? "heard" : "silent"; if (first) sel.closest(".se-row").classList.toggle("bad", !heard); else draw();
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
    if (!here() || ui.tab !== "all") return invoke("compare_close");
    const failed = (e) => { closeDiff(); ui.diff = e; draw(); };
    ui.diff = true; Compare.open(got, d.rates.choices, now(), perGame, failed, ({ height, fps, quality }) => save({ save_as: { height, fps, quality } }).then(loadOlder)); draw("nodiff"); root.parentElement.scrollTop = 0;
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
  const ask = async (cmd, args) => { try { return await invoke(cmd, args); } catch (e) { toast(esc(e)); } };
  const moveTo = async (dir, more, agreed) => { d.full = null; await save({ recordings_dir: dir, ...more }, "folder", agreed); loadFolder(); };
  // On the first page it's kept with the rest, at the end.
  const hear = (what) => { if (!first) return save(what); d.s = { ...d.s, ...what }; $("#se-mic1", root).innerHTML = firstMic(); };
  const hud = (what) => { if (!first) return save(what); d.s = { ...d.s, ...what }; const at = document.activeElement?.dataset.f; $("#se-hud1", root).innerHTML = firstHud(); $(`[data-f=${at}]`, root)?.focus(); };
  const DO = {
    height: (el) => save({ save_as: nearest("height", Number(el.value)) }).then(loadOlder), fps: (el) => save({ save_as: nearest("fps", Number(el.value)) }).then(loadOlder), quality: (el) => save({ save_as: nearest("quality", el.value) }).then(loadOlder),
    preset: (el) => { const c = presets().find(([k]) => k === el.value)?.[2]; if (c) return save({ save_as: { height: c.height, fps: c.fps, quality: c.quality } }).then(loadOlder); },
    mic: (el) => { ui.mic = null; if (first) { el.closest(".se-row").classList.remove("bad"); return MicCheck.again(); } const bar = $("#f-mic-bar", root); ui.test = true; save({ mic_device: el.value }); if (bar?.isConnected) MicCheck.again(); },
    test: () => { ui.test = true; draw("mic"); },
    stop: () => { ui.test = false; ui.mic = null; draw("test"); }, // what a page of its own opened with goes too
    hear: (el) => DO["hear-" + el.value]?.(),
    switch: () => save({ save_as: nearest("quality", "medium") }).then(() => { draw("quality"); loadOlder(); }),
    older: () => { ui.older = true; draw("doolder"); }, noolder: () => { ui.older = false; draw("older"); },
    togames: () => { location.hash = "#/games"; },
    doolder: async () => { ui.older = false; const n = await ask("shrink_older"); if (n) toast(`${several(n, "older game")} will be compressed while THE FINALS is closed. You can follow it at the bottom of the window.`); await loadOlder(); },
    "hear-game": () => save({ record_audio: true, voice_only: true, game_only: true }), "hear-voice": () => save({ record_audio: true, voice_only: true, game_only: false }), "hear-all": () => hear(whole() ? { record_audio: true } : { record_audio: true, voice_only: false, game_only: false }), "hear-none": () => hear({ record_audio: false }),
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
    retry: async () => { await save({}); setTimeout(() => { if (here() && state.status?.folder_missing) toast("Showcase still can't open it. Is the drive connected?"); loadFolder(); }, 1500); },
    catchUp: () => save({ catch_up: !d.s.catch_up }),
    range: () => save({ keep_range: !d.s.keep_range }),
    pics: async () => { if (d.s.diagnostics) { const v = await ask("space_info"); if (v?.extra) { ui.pics = v.extra; return draw("picson"); } } save({ diagnostics: !d.s.diagnostics }, "pics"); },
    picsoff: () => { ui.pics = 0; return save({ diagnostics: false }, "pics"); }, picson: () => { ui.pics = 0; draw("pics"); },
    hudsize: (el) => { const n = parseInt(el.value, 10); hud({ hud_size: n >= 30 && n <= 300 ? n : d.s.hud_size ?? 100 }); }, hudshape: (el) => hud({ hud_shape: el.value }), menushape: (el) => hud({ menu_shape: el.value }), stretched: (el) => hud({ stretched_from: el.value }),
    hudopen: () => { ui.hud = true; $("#se-hud1", root).innerHTML = firstHud(); $("[data-f=hudsize]", root).focus(); },
    tobench: () => { const b = $("[data-f=bench], [data-f=benchstop], [data-f=benchgo]", root); b?.scrollIntoView({ block: "center" }); b?.focus(); }, bench: () => { ui.bench = true; draw("benchgo"); }, benchno: () => { ui.bench = false; draw("bench"); },
    benchgo: async () => { ui.bench = false; await ask("start_overhead_test"); }, benchstop: () => ask("stop_overhead_test"),
    cfg: () => ask("open_config_dir"),
    shots: () => { shots = !shots; draw("shots"); }, asks: () => save({ ask_feedback: d.s.ask_feedback === false }),
    copysay: async () => { const at = await ask("copy_feedback", { words, pictures: shots }); if (at) { ui.sent = at; toast("Copied. Press Ctrl+V in your chat to send it."); draw("copysay"); } }, seesent: () => ask("reveal_file", { path: ui.sent }),
    updates: () => save({ auto_update: d.s.auto_update === false }), checkupdate: () => { if (Updates.can(d.update, d.status?.game_running)) ask("check_update"); }, updatenow: () => ask("install_update"),
    goback: async () => { if ((await globalThis.ask(Updates.backHtml(d.update))) === "back") ask("go_back"); },
    diff: openDiff, nodiff: () => { closeDiff(); draw("diff"); },
  };
  function named(el) { // the field isn't drawn again while it's typed in
    ui.name = el.value; const name = ui.name.trim(), note = $("#f-name-note", root);
    note.textContent = name || first ? "" : NAME; el.closest(".se-row").classList.toggle("bad", !name && !first);
    if (first) { $(".se-done", root).disabled = !name; $("#f-need", root).hidden = !!name; return; }
    drawn["#se-app"] = onCard("app"); clearTimeout(nameT);
  }
  // An emptied field is on its way to another name: the old one stays till then.
  const keepName = () => { clearTimeout(nameT); const name = ui.name.trim(); if (name && name !== d.s.player_name) save({ player_name: name }); };
  function wire() {
    root.addEventListener("click", (e) => {
      const el = e.target.closest("button[data-f]"); if (!el) return;
      const f = el.dataset.f;
      if (f.startsWith("games-")) save({ record_filter: f.slice(6) }); else if (f === "done") finish(); else DO[f]?.(el);
    });
    root.addEventListener("change", (e) => { const f = e.target.dataset.f; if (f === "name") { if (!first) keepName(); } else if (e.target.matches("select, [data-f=hudsize]")) DO[f]?.(e.target); });
    root.addEventListener("input", (e) => { if (e.target.dataset.f === "words") words = e.target.value; if (e.target.dataset.f === "name") { named(e.target); if (!first) nameT = setTimeout(keepName, 800); } });
    root.addEventListener("keydown", (e) => {
      if (e.target.dataset.f === "name" && e.key === "Enter") { if (!first) keepName(); else if (ui.name.trim()) finish(); }
      // Arrows move within a pair, as in Windows.
      const by = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[e.key], group = by && e.target.closest(".se-two");
      if (group) { const all = $$("button", group), to = all[(all.indexOf(e.target) + by + all.length) % all.length]; e.preventDefault(); to.focus(); to.click(); }
      if (e.key === "Escape" && !first) { const no = $("[data-f=noolder], [data-f=nolower], [data-f=nofolder], [data-f=nofull], [data-f=benchno], [data-f=picson], [data-f=nosharp], [data-f=nosaved], [data-f=nodiff]", root); if (no) { e.preventDefault(); no.click(); } }
    });
  }
  const before = () => { const p = globalThis.navigation?.entries()[navigation.currentEntry.index - 1]; return p ? new URL(p.url).hash : ""; };
  let came = ""; // the page behind a card that was open last
  async function render(to) {
    const left = pageLeft(); await sending; // what was just changed is saved first
    const s = (state.settings = await invoke("get_settings"));
    await loadRates(true);
    if (left()) return;
    let closed = null; try { closed = localStorage.getItem("fr.micClosed"); } catch {}
    const quiet = MicCheck.silent(state.sessions, s, closed);
    use({ s, rates: state.rates, status: state.status, sessions: state.sessions, micQuiet: quiet, update: Updates.now, shrinking: Games.shrinking() });
    ui.tab = to in VIEWS ? to : WAS[to] || "all"; ui.test = quiet || (to === "rec" && MicCheck.faint(state.sessions, s, closed));
    first = false; setPage(page()); root = $(".se"); drawn = Object.fromEntries(pieces());
    wire(); typed(); startMic();
    const spot = $(to === "rec" && ui.test ? "#se-sound" : SPOT[to], root), back = $(".se-head .gm-back", root);
    if (back) back.onclick = (e) => { if (!e.ctrlKey && !e.shiftKey) { e.preventDefault(); const h = before(); Back.up(h.startsWith("#/settings") ? h : "#/settings"); } };
    if (ui.tab !== "all") Motion.enter($("#se-rows", root)); else if (came) $(`.se-more[href="#/settings/${came}"]`, root)?.focus({ preventScroll: true, focusVisible: false });
    came = ui.tab === "all" ? "" : ui.tab;
    spot?.scrollIntoView({ block: "nearest" }); if (to === "you") $("#f-name", root).focus({ preventScroll: true });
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

  return { ROOM, use, page, body, version, welcome, effects, play, nearest, step, up, result, perGame, fits, more, render, refresh, setup, VIEWS };
})();
if (typeof module !== "undefined") module.exports = SettingsPage;
