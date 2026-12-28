# muda, our copy

muda 0.20.0 from crates.io (Apache-2.0 or MIT, LICENSE-APACHE, LICENSE-MIT and LICENSE.spdx), the menu library
Tauri uses. Here it makes the menu of the tray icon.

One change, in src/platform_impl/windows/mod.rs: `EditCommand` is gone. The ready-made menu items Copy, Cut, Paste,
Select all, Undo and Redo pressed Ctrl+C and the like with `SendInput`, and those keys went to whatever was in front,
which can be the game. Showcase never sends keys and has none of these items; one made by mistake does nothing.
app/tests/safety_guard.rs checks it, and devtest/tools/exe-imports.mjs checks the finished program.

Left out: Cargo.toml.orig, Cargo.lock. When Tauri asks for a newer muda, make this change there too.
