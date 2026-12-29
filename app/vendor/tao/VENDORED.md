# tao, our copy

tao 0.37.3 from crates.io (Apache-2.0, LICENSE and LICENSE.spdx), the window library Tauri uses.

One change: `force_window_active` in src/platform_impl/windows/window.rs asks Windows once to bring the window to
the front. The original pressed and released a made-up ALT key with `SendInput` if Windows said no, and that key went
to whatever was in front, which can be the game. Showcase never sends keys. app/tests/safety_guard.rs checks it.

Left out: examples, Cargo.toml.orig, Cargo.lock. When Tauri asks for a newer tao, make this change there too.
