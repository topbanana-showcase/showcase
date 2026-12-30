# Our copy of windows-capture 2.0.1

Copied from crates.io (MIT licence, see LICENCE) on 2026-12-04, with two
changes:

- `Window::process_name` is deleted, with its imports (`OpenProcess`,
  `GetModuleBaseNameW`). It opened a window's process with memory-read rights.
  Finals Tracker never called it, but anti-cheat software watches for exactly
  that kind of access to the game, so it's gone and can't be used by mistake.
- `d3d11.rs`, `create_d3d_device`: the device is made with video support
  (`D3D11_CREATE_DEVICE_VIDEO_SUPPORT`), or as before where the card can't.
  Without it AMD cards recorded black or green. From Finals Replay 0.3.2 by
  QuentinSoftpaw.

The example programs are left out. Nothing else differs.

Updating: copy the new version's `src`, `Cargo.toml`, `LICENCE` and
`README.md` over this folder, make both changes again, and check with:

    grep -rn "OpenProcess\|PROCESS_VM_READ\|ReadProcessMemory\|GetModuleBaseName" src

which must find nothing.
