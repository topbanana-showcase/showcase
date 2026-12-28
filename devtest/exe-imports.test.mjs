// What the finished program can ask of Windows (devtest/tools/exe-imports.mjs).
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { imports, never } from "./tools/exe-imports.mjs";

test("a program's own list is read, here node's", () => {
  const l = imports(readFileSync(process.execPath));
  assert.ok(l.length > 200 && l.includes("kernel32.dll CreateFileW"), String(l.length));
  assert.throws(() => imports(Buffer.from("MZ".padEnd(2000, "\0"))));
});

test("what gets at another program or presses keys is found, with Windows' endings, and nothing that only sounds like it", () => {
  const bad = ["user32.dll SendInput", "kernel32.dll OpenProcess", "user32.dll SetWindowsHookExW", "advapi32.dll StartTraceW", "kernel32.dll CreateRemoteThreadEx", "user32.dll RegisterHotKey"];
  assert.deepEqual(never([...bad, "advapi32.dll OpenProcessToken", "user32.dll SetForegroundWindow", "comctl32.dll #410", "kernel32.dll Process32FirstW"]), bad);
});
