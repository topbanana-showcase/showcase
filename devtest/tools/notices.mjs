// node devtest/tools/notices.mjs [--check]: writes THIRD-PARTY-NOTICES.txt, the licenses of
// what is inside the app: its fonts, Microsoft's WebView2 loader, Rust's own library and
// every Rust library linked into it (for Windows, without the optional parts). Run it again
// after Cargo.lock changed; it stops at a license it doesn't know to fit GPL-3.
// --check: only says whether the file is up to date. Needs cargo and the downloaded libraries.
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../../", import.meta.url)), app = join(root, "app"), out = join(root, "THIRD-PARTY-NOTICES.txt");
const cargo = (...args) => execFileSync("cargo", args, { cwd: app, encoding: "utf8", maxBuffer: 1 << 28, stdio: ["ignore", "pipe", "inherit"] });
const read = (f) => readFileSync(f, "utf8").replaceAll("\r\n", "\n").replace(/^\uFEFF/, "").replace(/[ \t]+$/gm, "").replace(/^\n+|\n+$/g, "");

// All of these may be part of a program under the GPL, version 3 or later.
const FITS = ["MIT", "MIT-0", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib", "Unicode-3.0", "Unlicense", "CC0-1.0", "0BSD", "MPL-2.0", "BSL-1.0", "CDLA-Permissive-2.0"];
const STANDARD = {
  "MIT": (who) => `MIT License

Copyright (c) ${who}

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.`,
};
// Of the static WebView2Loader inside webview2-com-sys, which brings no text of its own:
// https://www.nuget.org/packages/Microsoft.Web.WebView2 (License).
const WEBVIEW2 = `Copyright (C) Microsoft Corporation. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

   * Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
   * Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following disclaimer
in the documentation and/or other materials provided with the
distribution.
   * The name of Microsoft Corporation, or the names of its contributors
may not be used to endorse or promote products derived from this
software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.`;

// The libraries in the app: not the ones that only build it.
const TARGET = "x86_64-pc-windows-msvc";
const inside = new Set(cargo("tree", "--locked", "-e", "normal,no-proc-macro", "--target", TARGET, "--prefix", "none", "-f", "{p}").split(/\r?\n/).filter(Boolean).map((l) => l.split(" ").slice(0, 2).join(" ")));
const all = JSON.parse(cargo("metadata", "--locked", "--format-version", "1", "--filter-platform", TARGET)).packages;
const libs = all.filter((p) => p.name !== "finals-tracker" && inside.has(`${p.name} v${p.version}`)).sort((a, b) => (a.name + a.version < b.name + b.version ? -1 : 1));
if (libs.length !== inside.size - 1) throw new Error(`${inside.size - 1} libraries in the tree, ${libs.length} found`);

const texts = new Map(); // text -> who uses it
const use = (text, who) => { const key = text.replace(/\s+/g, " "); const t = texts.get(key) || { text, who: [] }; texts.set(key, t); if (!t.who.includes(who)) t.who.push(who); };
for (const p of libs) {
  const ids = (p.license || "").split(/\s+(?:OR|AND)\s+|\s*\/\s*|[()]/).filter(Boolean), me = `${p.name} ${p.version}`;
  const wrong = ids.filter((i) => !FITS.includes(i));
  // Any one of an OR is enough.
  if (!ids.length || (/ AND /.test(p.license) ? wrong.length : wrong.length === ids.length)) throw new Error(`${me}: is "${p.license}" fine with GPL-3?`);
  const dir = dirname(p.manifest_path);
  let files = readdirSync(dir, { withFileTypes: true }).filter((f) => f.isFile() && /^(licen[cs]e|copying|unlicense|notice|copyright)/i.test(f.name) && !/\.spdx$/i.test(f.name)).map((f) => ({ name: f.name, text: read(join(dir, f.name)) }));
  // Where MIT is one of the choices, that's the one taken.
  const mit = files.filter((f) => /Permission is hereby granted, free of\s+charge/.test(f.text));
  if (!/ AND /.test(p.license) && ids.includes("MIT") && mit.length) files = [...mit, ...files.filter((f) => /^notice/i.test(f.name))];
  if (files.length) for (const f of files) use(f.text, me);
  // None in the download: a sister library's text, or the standard one.
  else if (p.name === "alloc-stdlib") use(read(join(dirname(all.find((x) => x.name === "alloc-no-stdlib").manifest_path), "LICENSE")), me);
  else if (ids.includes("MIT")) use(STANDARD.MIT(p.authors.join(", ") || `the authors of ${p.repository}`), me);
  else throw new Error(`${me}: no license text`);
}

const line = "=".repeat(78), list = (a) => a.join(", ").replace(/(.{1,76})(?:, |$)/g, "$1,\n").replace(/,\n$/, "");
const part = (t, body) => `${line}\n${t}\n${line}\n\n${body}\n`;
const text = [
  `Showcase: licenses of the parts made by others\n
The app itself is free software under the GNU General Public License, version 3
or later (LICENSE.txt). It is based on Finals Replay by QuentinSoftpaw
(https://github.com/QuentinSoftpaw/finals-replay), under the same license.\n
Inside it are the parts below, each under its own license. Made by
devtest/tools/notices.mjs.\n`,
  part("Fonts: Saira Condensed, Saira Extra Condensed", read(join(root, "ui/fonts/OFL.txt"))),
  part("Microsoft WebView2 loader", WEBVIEW2),
  part("The Rust standard library (MIT or Apache-2.0; https://github.com/rust-lang/rust)", STANDARD.MIT("The Rust Project Contributors")),
  part(`Rust libraries (${libs.length})`, libs.map((p) => `${p.name} ${p.version} (${p.license})${p.repository ? `\n    ${p.repository}` : ""}${p.source ? "" : "\n    our copy, changed: see app/vendor/windows-capture/VENDORED.md in the source"}`).join("\n")),
  ...[...texts.values()].map((t) => part(`License of:\n${list(t.who)}`, t.text)),
].join("\n");

if (process.argv.includes("--check")) {
  const now = existsSync(out) && read(out) === read0(text);
  console.log(now ? `up to date: ${libs.length} libraries` : "THIRD-PARTY-NOTICES.txt is not up to date: run node devtest/tools/notices.mjs");
  process.exit(now ? 0 : 1);
}
writeFileSync(out, text);
console.log(`${libs.length} libraries, ${texts.size} license texts, ${text.length} characters`);
function read0(t) { return t.replace(/[ \t]+$/gm, "").replace(/^\n+|\n+$/g, ""); }
