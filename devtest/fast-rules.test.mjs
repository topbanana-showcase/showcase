// A rule with :has() whose last part names nothing (`.a:has(.b) > :not(button)`) makes the browser
// go through the whole page after every small change: 5.5 ms on Games instead of 0.04, every time
// a card lit up or a video came in. One of them made Build 91 stutter (30 December 2026).
import test from "node:test"; import assert from "node:assert/strict"; import fs from "node:fs";
const ui = new URL("../ui/", import.meta.url);
// At the commas or spaces that aren't in brackets.
const cut = (s, by) => { const out = [""]; let deep = 0; for (const c of s) { if ("([".includes(c)) deep++; if (")]".includes(c)) deep--; if (!deep && by.test(c)) out.push(""); else out[out.length - 1] += c; } return out.map((x) => x.trim()).filter(Boolean); };
// Without what it may not be, or has in it: is a name left?
const names = (s) => { for (let i; (i = s.search(/:(not|has)\(/)) >= 0;) { let deep = 0, j = s.indexOf("(", i); do { if (s[j] === "(") deep++; if (s[j] === ")") deep--; j++; } while (deep); s = s.slice(0, i) + s.slice(j); } return /[.#[]|(^|[\s(,])[a-z]/i.test(s.replace(/::?[a-z-]+/gi, " ")); };
const loose = (css) => [...css.replace(/\/\*[^]*?\*\//g, "").matchAll(/([^{};]+)\{/g)].flatMap(([, l]) => cut(l, /,/)).filter((s) => s.includes(":has(") && !names(cut(s, /[\s>+~]/).at(-1)));

test("no rule with :has() is about just anything", () => {
  assert.deepEqual(loose(".a:has(> .in) .f > :not(button) {} .a:has(.b) > * {} .a:has(.b) .c {} .a:has(.b) :is(h1, .x) {} .a > .b:not(:has(.c)) {} .a:hover > * {}"), [".a:has(> .in) .f > :not(button)", ".a:has(.b) > *"]);
  for (const f of fs.readdirSync(ui).filter((f) => f.endsWith(".css"))) assert.deepEqual(loose(fs.readFileSync(new URL(f, ui), "utf8")), [], f);
});
