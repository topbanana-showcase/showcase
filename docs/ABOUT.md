# About Showcase

Showcase records your matches, finds your best plays and cuts them into highlights and a montage. A game's highlights sit under its video in the order they happened. What you want to keep is on the Saved page.

## Before you start

The game has to be set to English, as the app reads the words on the screen. It says so if the game is in another language, or if
Windows can't read English text yet. Names and stats are read best with the game's Effects setting on Low.

Showcase has to be open while you play. Open it first and then start the game in Steam, or use the app's desktop icon
that does both: it opens the app and asks Steam to start the game.

## What it records, and where that stays

While the game is open, it records the game's picture and sound, your microphone, and voice chat from Discord, TeamSpeak
or Mumble, so your friends can be heard in your videos. While you play it also saves still pictures of parts of the screen, to read after the match. Music, browsers and other programs are left out, unless you choose
"Everything you hear" in Settings, Recording, Sound. You can turn the microphone off when you first start the app, and later
in Settings.

The videos and the stats stay on your PC, in `Videos\Showcase` unless you pick another folder. Settings and
the app's log are in `%APPDATA%\FinalsTracker`. The app uploads nothing and there is no account. If you pick a folder in OneDrive,
OneDrive may upload the videos. Settings, Storage tells you then.

If you want to help, Settings, Feedback copies a small text file about your last games. It goes nowhere until you paste it
somewhere yourself, and it has pictures in it only if you turn that on.

The app uses the internet for one thing: it can look for new versions of itself while you're not playing. It asks this
page on GitHub, sends nothing about you, and you can turn it off in Settings, Advanced.

## If an update goes wrong

An update needs about 300 MB free on your C: drive. From version 0.7.0 on, the app keeps the version before on your PC, and Settings can go
back to it, under "Look for updates". Your games, videos and settings stay.

If Showcase doesn't open at all, download the setup again and run it. If it still doesn't open, run the setup of the version before from the
[Releases page](https://github.com/topbanana-showcase/showcase/releases). If the setup asks, pick "Do not uninstall". Your games and videos stay.

To get a new version, let the app update itself or press "Look for updates" in Settings. If you run the setup over an older version yourself,
pick "Do not uninstall" too. Otherwise the version before is gone, and Settings can't go back to it.

## It never touches the game

It records the game's window like any screen capture, and reads what is on the screen. It doesn't open the
game's process, read its memory, change its files, press keys for you or draw over the game. It does read two
of the game's settings files, and never changes them, to know the language, whether HDR is on, and the size and layout of
the screen elements. A test in this repository,
[safety_guard.rs](../app/tests/safety_guard.rs), looks through the code for anything of that kind and fails if it finds it.

That is how it is built, not a promise about the anti-cheat. Only Embark decides what is allowed.

## Build it

You need [Rust](https://rustup.rs) and the Tauri tool (`cargo install tauri-cli --version "^2"`). In the `app` folder:

```powershell
cargo tauri build --no-sign             # makes the app and its installer
cargo test --release --features tools   # runs the tests
```

The game has more gadgets than there are shapes here, so a few of them get no name yet. From version 0.5.0 on, the installer on the page is made from exactly this source. The source of each version is under its tag.

The pages have tests of their own, run from the main folder with [Node](https://nodejs.org):
`node --test devtest/*.test.mjs`

After a change to the libraries, `node devtest/tools/notices.mjs` writes
[THIRD-PARTY-NOTICES.txt](../THIRD-PARTY-NOTICES.txt) again.

Player names in the code and its tests are made up, except for the game's own bots and three names of two letters.

## Pictures from the game

The app shows no artwork from the game: its marks and rank cards are its own drawings, and the map pictures come from
your own recordings. To tell what it sees, it carries small grey shapes of kill-feed and gadget icons, slot numbers and letters,
made from our own recordings and screenshots and only compared with, never shown. The tests use a few small, mostly blanked out
screenshots. What is seen in them is the work of Embark Studios, and we can't give you any rights to it.

## Thanks, and the license

**QuentinSoftpaw** wrote [Finals Replay](https://github.com/QuentinSoftpaw/finals-replay): the recording, the reading of a
match and the reports this app grew from. This is a changed version, changed since December 2026, and it wouldn't exist without it. If you like this app, have a look at the original, or
[support its author](https://ko-fi.com/quentinsoftpaw).

Free software: GPL-3.0-or-later, the same as Finals Replay. Copyright (C) 2026 QuentinSoftpaw, with changes by the
Showcase fork. It comes without any warranty, see [LICENSE](../LICENSE). Its fonts and libraries have
licenses of their own: [THIRD-PARTY-NOTICES.txt](../THIRD-PARTY-NOTICES.txt).

The changes were written by [Claude](https://claude.com/claude-code) for somebody who can't code.

Fan-made. Not affiliated with Embark Studios. THE FINALS is a trademark of Embark Studios AB.
