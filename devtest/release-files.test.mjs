// The files for an update (devtest/tools/release-files.mjs): node --test devtest/release-files.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, mkdtempSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { BUTTON, releaseFiles, signedVersion } from "./tools/release-files.mjs";
const sig = (version) => Buffer.from(`untrusted comment: signature from tauri secret key\nRUTx\ntrusted comment: timestamp:1\tfile:a.exe${version ? `\tversion:${version}` : ""}\nabc==\n`).toString("base64");
const made = (name, s) => { const dir = mkdtempSync(join(tmpdir(), "release-files-")), exe = join(dir, name); writeFileSync(exe, "MZ"); if (s) writeFileSync(exe + ".sig", s + "\n"); return { exe, out: join(dir, "out") }; };
const NAME = "THE FINALS Showcase_0.3.1_x64-setup.exe", AT = "https://example.com/p/abc";

test("latest.json says the version, the signature and where the installer is", () => {
  assert.equal(signedVersion(sig("0.3.1")), "0.3.1"); assert.equal(signedVersion(sig()), null);
  const { exe, out } = made(NAME, sig("0.3.1"));
  releaseFiles(exe, AT, out, new Date("2026-12-24T10:00:00.123Z"));
  assert.deepEqual(readdirSync(out).sort(), ["Showcase-setup.exe", "THE-FINALS-Showcase_0.3.1_x64-setup.exe", "latest.json"]);
  assert.deepEqual(JSON.parse(readFileSync(join(out, "latest.json"), "utf8")), { version: "0.3.1", notes: "", pub_date: "2026-12-24T10:00:00Z", platforms: { "windows-x86_64": { signature: sig("0.3.1"), url: AT + "/THE-FINALS-Showcase_0.3.1_x64-setup.exe" } } });
});
test("the page's button asks for a file that every release has", { skip: !existsSync("README.md") }, () => {
  const asked = [...readFileSync("README.md", "utf8").matchAll(/releases\/latest\/download\/([^)\s]+)/g)].map((m) => m[1]);
  for (const f of asked) assert.equal(f, BUTTON);
});
test("what the app would refuse is refused here", () => {
  const no = (name, s, at, why) => { const { exe, out } = made(name, s); assert.throws(() => releaseFiles(exe, at, out), why); };
  no(NAME, null, AT, /wasn't signed/);
  no(NAME, sig(), AT, /doesn't say its version/);
  no(NAME, sig("0.3.0"), AT, /was signed as version 0\.3\.0/);
  no(NAME, sig("0.3.1"), "http://example.com/p", /has to be https/);
  no(NAME, sig("0.3.1"), AT + "?key=1", /without \?/);
});
