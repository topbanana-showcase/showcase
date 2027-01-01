// Every slant in the app has the same angle: node --test devtest/slants.test.mjs
// "All of the slants should be the same angle, for anything that we have" (the owner, 1 January).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
const ui = new URL("../ui/", import.meta.url), css = readdirSync(ui).filter((f) => f.endsWith(".css")).map((f) => [f, readFileSync(new URL(f, ui), "utf8").replace(/\/\*[^]*?\*\//g, "")]);

test("the three slanted shapes are at 15 degrees", () => {
  const look = css.find(([f]) => f === "look.css")[1], [, over, down] = /--flag: polygon\(0 0, 100% 0, calc\(100% - ([\d.]+)px\) (\d+)px/.exec(look);
  assert.ok(Math.abs(Math.atan(over / down) * 180 / Math.PI - 15) < 0.01);
  for (const name of ["flag", "flag-left", "slab"]) { const s = new RegExp(`--${name}: (polygon\\(.*?\\));`).exec(look)[1]; assert.deepEqual(new Set(s.match(/[\d.]+px/g)), new Set([over + "px", down + "px"]), name); }
});
test("nothing has a slant typed in for its own height", () => {
  // What is slanted by more than one edge, each worked out from its height: the large one on Games, the frame of a tile on Home, the tag beside another.
  const known = /var\(--lean\)|var\(--far\)|evenodd|1071\.8px/;
  for (const [f, t] of css) {
    for (const [s] of t.matchAll(/polygon\((?:[^()]|\([^()]*(?:\([^()]*\))?[^()]*\))*\)/g)) if (/100%/.test(s) && /px|cqh|vh/.test(s)) assert.match(s, known, `${f}: ${s}`);
    for (const [, by] of t.matchAll(/skewX?\(([^)]*)\)/g)) if (!/^-?15deg$|^0/.test(by)) assert.fail(`${f}: skewX(${by})`);
  }
  const [, lean, high] = /--lean: calc\(([\d.]+) \* var\(--k\)\)[^]*?height: calc\((\d+) \* var\(--k\)\)/.exec(css.find(([f]) => f === "with.css")[1]); assert.ok(Math.abs(Math.atan(lean / high) * 180 / Math.PI - 15) < 0.05);
});
