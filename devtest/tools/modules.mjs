// What the scripts of the page ask each other for, and what is really there:
// for modules.test.mjs. They run here without a window: the document stands for
// anything, and nothing is started.
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import { fileURLToPath } from "node:url";
import vm from "node:vm";

const UI = new URL("../../ui/", import.meta.url);
// change: { file: (text) => text }, to put a bug back.
export const scripts = (change = {}) => [...fs.readFileSync(new URL("index.html", UI), "utf8").matchAll(/<script src="([^"]+)"/g)].map(([, file]) => {
  const was = fs.readFileSync(new URL(file, UI), "utf8").replace(/\r\n/g, "\n"), text = change[file] ? change[file](was) : was;
  if (change[file] && text === was) throw new Error(`${file} has changed: nothing to put back`);
  return { file, text };
});
// The names each script uses (names.cjs).
export function read(list) {
  const r = spawnSync(process.execPath, ["--expose-internals", "--no-warnings", fileURLToPath(new URL("names.cjs", import.meta.url))], { input: JSON.stringify(list), encoding: "utf8", maxBuffer: 1e8, windowsHide: true });
  if (r.status) throw new Error(r.stderr); return JSON.parse(r.stdout);
}

// What the window itself has, beside what node has too. A new one is added here.
const WINDOW = "window document location history navigation localStorage navigator getComputedStyle matchMedia requestAnimationFrame cancelAnimationFrame addEventListener removeEventListener ResizeObserver IntersectionObserver MutationObserver Image Audio AudioContext OfflineAudioContext CSS VideoDecoder VideoEncoder VideoFrame EncodedVideoChunk OffscreenCanvas createImageBitmap DOMMatrix Path2D KeyframeEffect Animation Element HTMLElement Node Event CustomEvent PointerEvent KeyboardEvent DOMParser XMLHttpRequest innerWidth innerHeight devicePixelRatio".split(" ");

// Stands for the window's things: whatever is asked of it, it has something.
function anything() {
  const me = new Proxy(function () {}, { get: (_, k) => (k === Symbol.toPrimitive ? () => "" : k === Symbol.iterator ? [][Symbol.iterator].bind([]) : k === "then" ? undefined : k === "length" ? 0 : me), set: () => true, apply: () => me, construct: () => me, has: () => true });
  return me;
}
// Every part of the app as it is when the page has loaded: { Picks: {...}, ... }
export function parts(list = scripts()) {
  const any = anything(), never = () => new Promise(() => {}), box = Object.fromEntries(WINDOW.map((k) => [k, any]));
  Object.assign(box, { console, URL, URLSearchParams, structuredClone, performance, setTimeout: () => 0, clearTimeout() {}, setInterval: () => 0, clearInterval() {}, addEventListener() {}, removeEventListener() {}, fetch: never,
    localStorage: { getItem: () => null, setItem() {}, removeItem() {} }, location: { hash: "", search: "", href: "http://localhost/" }, requestAnimationFrame: () => 0,
    // The app itself, that never answers: so nothing starts.
    __TAURI__: { core: { invoke: never, convertFileSrc: (x) => x }, event: { listen: never }, app: { getVersion: never }, window: any } });
  box.window = box; vm.createContext(box);
  for (const s of list) vm.runInContext(s.text, box, { filename: s.file });
  const out = {};
  for (const n of read(list).flatMap((s) => s.top)) { const v = vm.runInContext(`typeof ${n} === "undefined" ? undefined : ${n}`, box); if (v && v !== any && /object|function/.test(typeof v)) out[n] = v; }
  return out;
}
// What is asked for and isn't there: [{ what, at }]. A name alone, as `marks(...)`,
// or a part's, as `Picks.marks`.
export function gone(change) {
  const list = scripts(change), all = read(list), real = parts(list);
  const known = new Set([...WINDOW, ...Object.getOwnPropertyNames(globalThis), ...all.flatMap((s) => s.top), "undefined"].filter((n) => n !== "process" && n !== "require" && n !== "Buffer" && n !== "global"));
  const given = new Set(all.flatMap((s) => s.given.map((x) => `${x.name}.${x.thing}`))); // by another part, as Sound.onChange
  const at = (s, x) => `${s.file}:${x.line}`;
  return all.flatMap((s) => [
    ...s.free.filter((x) => !known.has(x.name) && x.name !== "module").map((x) => ({ what: x.name, at: at(s, x) })),
    ...s.things.filter((x) => Object.hasOwn(real, x.name) && !(x.thing in real[x.name]) && !given.has(`${x.name}.${x.thing}`)).map((x) => ({ what: `${x.name}.${x.thing}`, at: at(s, x) })),
  ]);
}

// ---- what the page asks of the app ----
// The commands of app/src/main.rs and of the files it's made of, with what each one needs: { get_session: { id: true } },
// true if it can't do without.
export function commands() {
  const file = (f) => fs.readFileSync(new URL("../../app/src/" + f, import.meta.url), "utf8"), main = file("main.rs"), rust = [main, ...[...main.matchAll(/^mod (\w+);/gm)].map((m) => file(m[1] + ".rs"))].join("\n"), out = {};
  const on = rust.match(/generate_handler!\[([^\]]*)\]/)[1].replace(/\/\/[^\n]*/g, "").split(",").map((x) => x.trim().replace(/^\w+::/, "")).filter(Boolean);
  for (const m of rust.matchAll(/#\[tauri::command[^\n]*\]\s*(?:#\[[^\n]*\]\s*)*(?:pub )?(?:async )?fn (\w+)(?:<[^>]*>)?\(([^{]*?)\)\s*(?:->[^{]*)?\{/g)) {
    if (!on.includes(m[1])) continue;
    let deep = 0; const params = [""]; for (const c of m[2]) { if ("<([".includes(c)) deep++; if (">)]".includes(c)) deep--; if (c === "," && !deep) params.push(""); else params[params.length - 1] += c; }
    out[m[1]] = Object.fromEntries(params.map((p) => p.trim().match(/^(\w+):\s*(.+)$/s)).filter((p) => p && !/^(tauri::)?(State|AppHandle|Window|WebviewWindow)\b/.test(p[2])).map(([, name, type]) => [name.replace(/_(\w)/g, (_, c) => c.toUpperCase()), !type.startsWith("Option<")]));
  }
  for (const n of on) if (!out[n]) throw new Error(`${n} isn't understood`);
  return out;
}
// What is asked that the app can't do: a command that isn't there, or without
// something it needs, or with something it doesn't know.
export function wrong(known, cmd, args) {
  const has = known[cmd]; if (!has) return "isn't a command"; if (!args) return "";
  const no = Object.keys(has).filter((k) => has[k] && !args.includes(k)), odd = args.filter((k) => !(k in has));
  return no.length ? `without ${no}` : odd.length ? `doesn't take ${odd}` : "";
}
export function misasked(change) {
  const known = commands();
  return read(scripts(change)).flatMap((s) => s.calls.filter((c) => c.by === "invoke" || c.by === "send" || (c.by === "ask" && s.file === "settings.js")).map((c) => ({ cmd: c.cmd, what: wrong(known, c.cmd, c.args), at: `${s.file}:${c.line}` }))).filter((x) => x.what);
}
