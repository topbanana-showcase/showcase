# About Showcase

Showcase records your matches, finds your best plays and cuts them into highlights and a montage. A game's highlights are next to its video, in the order they happened. Anything you save is on the Saved page.

## Before you start

Set the game to English. Showcase reads the words on the screen, so it can't work with other languages. It tells you if Windows can't read English text yet. Names and stats are most accurate with the game's Effects setting on Low.

If you changed the size or shape of the HUD in the game, or play on a stretched resolution, set the same in Showcase. The setup asks you, and you can change it later in Settings, under Video, More.

Showcase has to be open while you play. Open it first and then start the game in Steam, or use the desktop icon that does both.

## What it records and where it goes

While the game is open, Showcase records the game's picture and sound, your microphone, and voice chat from Discord, TeamSpeak or Mumble. While you play, it also saves pictures of parts of the screen, and reads them after the match to get your stats. It doesn't record music, browsers or other programs unless you choose "Everything you hear" in Settings, under Sound. "Only the game" leaves out voice chat and your microphone too. You can turn the microphone off when you first open the app, or later in Settings.

On Windows 10 this works differently, because it can't record the game's sound separately. Your videos have everything you hear, including Discord and music, and your microphone isn't recorded.

Your videos and stats stay on your PC, in `Videos\Showcase` unless you choose another folder. Settings and the log file are in `%APPDATA%\FinalsTracker`. Showcase uploads nothing, and there is no account. If you choose a folder in OneDrive, OneDrive may upload your videos. Settings warns you about that.

You can help by sending feedback. "Give feedback" in Settings copies a small text file about your last games. Nothing is sent until you paste it somewhere yourself, and it only includes pictures if you turn that on.

If Showcase crashed, it asks you the next time you open it if you want to copy a crash note. That is a text file with technical details, without names or pictures, and it also goes nowhere until you paste it.

Showcase uses the internet for one thing: getting updates from this GitHub page while you're not playing. It sends nothing about you, and you can turn it off in Settings, under "You and the app".

## If an update goes wrong

An update needs about 300 MB of free space on your C: drive. Since version 0.7.0, Showcase keeps the previous version on your PC. You can go back to it in Settings, under "You and the app", More. Your games, videos and settings aren't affected.

If Showcase doesn't open at all, download the setup again and run it. If that doesn't help, run the setup of the previous version from the [Releases page](https://github.com/topbanana-showcase/showcase/releases). If the setup asks, choose "Do not uninstall". Your games and videos aren't deleted.

To get a new version, let Showcase update automatically or click "Check for updates" in the same place. If you run the setup over an older version yourself, choose "Do not uninstall" there too. Otherwise the previous version is deleted and you can't go back to it.

## It never touches the game

Showcase captures the game's window like any screen recorder and reads what's on the screen. It doesn't open the game's process, read its memory, change its files, press keys for you or draw over the game. Since version 0.7.2 it doesn't open any of the game's files either. Older versions read two of its settings files, without changing them.

A test in this repository, [safety_guard.rs](../app/tests/safety_guard.rs), checks the code for anything that would break these rules, and fails if it finds something.

This is how the app is built. It's not a promise about the anti-cheat. What's allowed is up to Embark, and they haven't approved Showcase. You use it at your own risk, and I can't take responsibility for bans or anything else that happens to your account.

## Build it yourself

You need [Rust](https://rustup.rs) and the Tauri tool (`cargo install tauri-cli --version "^2"`). In the `app` folder:

```powershell
cargo tauri build --no-sign             # makes the app and its installer
cargo test --release --features tools   # runs the tests
```

The pages have their own tests. Run them from the main folder with [Node](https://nodejs.org):
`node --test devtest/*.test.mjs`

If you change the libraries, `node devtest/tools/notices.mjs` updates [THIRD-PARTY-NOTICES.txt](../THIRD-PARTY-NOTICES.txt).

Since version 0.5.0, the installer on the Releases page is made from exactly this source. The source of each version is under its tag. The game has more gadgets than Showcase has shapes for, so a few gadgets have no name yet.

Player names in the code and tests are made up, except for the game's own bots and three two-letter names.

## Pictures from the game

Showcase doesn't show any artwork from the game. Its icons and rank cards are its own drawings, and the map pictures come from your own recordings. To recognize what's on the screen, it includes small grey shapes of kill feed and gadget icons, slot numbers and letters. They were made from our own recordings and screenshots, and the app only compares with them and never shows them. The tests use a few small screenshots with most of the picture blanked out. What you see in them belongs to Embark Studios, and we can't give you any rights to it.

## Thanks and license

**QuentinSoftpaw** made [Finals Replay](https://github.com/QuentinSoftpaw/finals-replay). The recording, the reading of a match and the reports all started there, and Showcase wouldn't exist without it. This is a changed version, changed since December 2026. If you like Showcase, take a look at the original or [support its author](https://ko-fi.com/quentinsoftpaw).

Showcase is free software under GPL-3.0-or-later, the same license as Finals Replay. Copyright (C) 2026 QuentinSoftpaw, with changes by the Showcase fork. It comes without any warranty, see [LICENSE](../LICENSE). Its fonts and libraries have their own licenses, listed in [THIRD-PARTY-NOTICES.txt](../THIRD-PARTY-NOTICES.txt).

The changes were written by [Claude](https://claude.com/claude-code) for someone who can't code.

Fan-made. Not affiliated with Embark Studios. THE FINALS is a trademark of Embark Studios AB.
