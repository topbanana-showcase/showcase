// node devtest/tools/exe-imports.mjs <app.exe> [--save]: what the finished program can ask of Windows.
// Reads the list in the file itself and starts nothing. Stops the build (exit code 1) at anything that
// gets at another program, listens to its keys or presses some, whichever library brought it in:
// app/tests/safety_guard.rs only sees our own code and our copies of libraries. What wasn't in the
// program last time (exe-imports.txt beside this file) is shown, to be looked at; --save writes the list anew.
import { readFileSync, writeFileSync, existsSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";

/// Also with the A, W, Ex, ExA or ExW behind it that Windows gives some of them.
export const NEVER = [
  // Another program's memory, threads and insides.
  "OpenProcess", "NtOpenProcess", "ZwOpenProcess", "ReadProcessMemory", "WriteProcessMemory", "NtReadVirtualMemory", "ZwReadVirtualMemory",
  "NtWriteVirtualMemory", "ZwWriteVirtualMemory", "VirtualAllocEx", "VirtualProtectEx", "VirtualQueryEx", "CreateRemoteThread", "NtCreateThread",
  "OpenThread", "SuspendThread", "NtSuspendProcess", "SetThreadContext", "QueueUserAPC", "DebugActiveProcess", "MiniDumpWriteDump",
  "Module32First", "EnumProcessModules", "K32EnumProcessModules", "GetModuleBaseName", "K32GetModuleBaseName", "PssCaptureSnapshot",
  // Hooks, tracing, and keys and mouse, pressed or listened to.
  "SetWindowsHook", "SetWinEventHook", "StartTrace", "EnableTrace", "EnableTraceEx2", "OpenTrace", "ProcessTrace",
  "SendInput", "keybd_event", "mouse_event", "InjectTouchInput", "InjectSyntheticPointerInput", "BlockInput", "AttachThreadInput", "RegisterHotKey",
];
const bad = new RegExp(`^(${NEVER.join("|")})(A|W|Ex|ExA|ExW)?$`);

/// "dll name" for each function in the program's import lists (the ones looked up late too). By number: "dll #12".
export function imports(b) {
  const pe = b.readUInt32LE(0x3c);
  if (b.toString("latin1", 0, 2) !== "MZ" || b.readUInt32LE(pe) !== 0x4550 || b.readUInt16LE(pe + 24) !== 0x20b) throw new Error("not a 64-bit Windows program");
  const opt = pe + 24, first = opt + b.readUInt16LE(pe + 20), parts = [...Array(b.readUInt16LE(pe + 6)).keys()].map((i) => first + i * 40);
  const at = (rva) => {
    for (const s of parts) { const from = b.readUInt32LE(s + 12); if (rva >= from && rva < from + b.readUInt32LE(s + 16)) return rva - from + b.readUInt32LE(s + 20); }
    throw new Error("a broken import list");
  };
  const text = (rva) => { const p = at(rva); return b.toString("latin1", p, b.indexOf(0, p)); };
  const out = [], dirs = b.readUInt32LE(opt + 108), list = (n) => (n < dirs ? b.readUInt32LE(opt + 112 + n * 8) : 0);
  const names = (dll, rva) => {
    for (let p = at(rva); b.readBigUInt64LE(p); p += 8) { const v = b.readBigUInt64LE(p); out.push(`${dll} ${v >> 63n ? "#" + (v & 0xffffn) : text(Number(v) + 2)}`); }
  };
  // The usual list (its names, or the addresses where it has none), and the late one.
  if (list(1)) for (let p = at(list(1)); b.readUInt32LE(p + 12); p += 20) names(text(b.readUInt32LE(p + 12)).toLowerCase(), b.readUInt32LE(p) || b.readUInt32LE(p + 16));
  if (list(13)) for (let p = at(list(13)); b.readUInt32LE(p + 4); p += 32) names(text(b.readUInt32LE(p + 4)).toLowerCase(), b.readUInt32LE(p + 16));
  return [...new Set(out)].sort();
}

export const never = (list) => list.filter((l) => bad.test(l.split(" ")[1]));

/// The game's own files: the program has no business with any of them, so their names aren't in it (as plain or as Windows text).
export const GAME_FILES = ["GameUserSettings", "EmbarkOption", "SaveGames"];
export const gameFiles = (b) => GAME_FILES.filter((n) => b.includes(n) || b.includes(Buffer.from(n, "utf16le")));

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const file = process.argv[2], known = fileURLToPath(new URL("exe-imports.txt", import.meta.url));
  if (!file) { console.error("usage: node exe-imports.mjs <app.exe> [--save]"); process.exit(2); }
  const all = readFileSync(file), now = imports(all), hits = [...never(now), ...gameFiles(all).map((n) => `the game's file ${n}`)];
  if (!now.length) throw new Error("no import list found");
  if (hits.length) { console.error(`${file} must never have:\n  ${hits.join("\n  ")}`); process.exit(1); }
  if (process.argv.includes("--save")) writeFileSync(known, now.join("\n") + "\n");
  const was = existsSync(known) ? readFileSync(known, "utf8").split(/\r?\n/).filter(Boolean) : [], fresh = now.filter((l) => !was.includes(l));
  console.log(`${now.length} Windows functions, none that gets at the game or presses keys, and no name of a file of the game`);
  if (fresh.length) console.log(`NEW since last time, look at them (then --save):\n  ${fresh.join("\n  ")}`);
}
