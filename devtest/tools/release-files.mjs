// The files of a release, from a built installer and its .sig: the two the app's
// updater looks for, and the same installer under the one name the page's download
// button always asks for. It uploads nothing itself.
//   node devtest/tools/release-files.mjs <installer.exe> <https://.../folder> <output folder>
// The folder is the one the app's address (plugins.updater.endpoints in
// app/tauri.conf.json) is in. Upload the installer first, latest.json last:
// from then on every app finds the new version.
import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";
import { pathToFileURL } from "node:url";

/// What the button on the page downloads (…/releases/latest/download/<this>).
export const BUTTON = "Showcase-setup.exe";

/// The version an installer was signed for, which is what the app checks.
export function signedVersion(sig) {
  const text = Buffer.from(sig.trim(), "base64").toString("utf8");
  return /^trusted comment: .*\tversion:([^\t\r\n]+)/m.exec(text)?.[1] ?? null;
}

export function releaseFiles(installer, folder, out, now = new Date()) {
  if (!existsSync(installer)) throw new Error(`There is no ${installer}`);
  if (!existsSync(installer + ".sig")) throw new Error(`There is no ${basename(installer)}.sig: the build wasn't signed (createUpdaterArtifacts and TAURI_SIGNING_PRIVATE_KEY).`);
  const base = new URL(folder.endsWith("/") ? folder : folder + "/");
  if (base.search || base.hash) throw new Error("Give the folder's address, without ? or #.");
  if (base.protocol !== "https:" && !["localhost", "127.0.0.1"].includes(base.hostname)) throw new Error("The address has to be https.");
  const signature = readFileSync(installer + ".sig", "utf8").trim(), version = signedVersion(signature);
  if (!version) throw new Error("The signature doesn't say its version: the app would refuse it.");
  const name = basename(installer).replaceAll(" ", "-");
  if (!name.includes(`_${version}_`)) throw new Error(`${basename(installer)} was signed as version ${version}.`);
  const latest = { version, notes: "", pub_date: now.toISOString().replace(/\.\d+Z$/, "Z"), platforms: { "windows-x86_64": { signature, url: new URL(encodeURIComponent(name), base).href } } };
  mkdirSync(out, { recursive: true });
  for (const as of [name, BUTTON]) copyFileSync(installer, join(out, as));
  writeFileSync(join(out, "latest.json"), JSON.stringify(latest, null, 2) + "\n");
  return { name, latest };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [installer, folder, out] = process.argv.slice(2);
  if (!out) { console.error("node release-files.mjs <installer.exe> <https://.../folder> <output folder>"); process.exit(2); }
  try {
    const { name, latest } = releaseFiles(installer, folder, out);
    console.log(`Version ${latest.version}. Upload from ${out}, in this order:\n  1. ${name}\n  2. ${BUTTON}\n  3. latest.json`);
  } catch (e) { console.error(e.message); process.exit(1); }
}
