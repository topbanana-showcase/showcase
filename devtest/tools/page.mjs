// A page without a browser: just enough of one that the app's own pages draw themselves
// in it and their buttons can be pressed. Nothing is laid out, and no video plays.
const VOID = /^(input|img|br|hr)$/, dashed = (k) => k.replace(/[A-Z]/g, (c) => "-" + c.toLowerCase());
const plain = (s) => s.replaceAll("&quot;", '"').replaceAll("&#39;", "'").replaceAll("&lt;", "<").replaceAll("&gt;", ">").replaceAll("&amp;", "&");

// One part of a selector, like `button.on[data-i="2"]:not(.x)`.
const KNOWS = [
  [/^(\w+|\*)/, (e, t) => t === "*" || e.tag === t], [/^#([\w-]+)/, (e, t) => e.id === t], [/^\.([\w-]+)/, (e, t) => e.classList.contains(t)],
  [/^\[([\w-]+)(?:=["']?([^\]"']*)["']?)?\]/, (e, k, v) => e.hasAttribute(k) && (v === undefined || e.getAttribute(k) === v)],
  [/^:(not|is)\(([^()]*)\)/, (e, how, of) => e.matches(of) === (how === "is")], [/^:first-child/, (e) => !e.previousElementSibling],
  [/^:[\w-]+(\([^()]*(\([^()]*\))?[^()]*\))?/, () => false], // the mouse and the keys are nowhere
];
function fits(e, one) {
  for (let s = one, m; s; s = s.slice(m[0].length)) {
    const [re, ok] = KNOWS.find(([re]) => re.test(s)) || []; if (!re) throw new Error(`page.mjs doesn't know "${s}" of "${one}"`);
    m = re.exec(s); if (!ok(e, m[1], m[2])) return false;
  }
  return true;
}
const parts = (sel, by) => { const out = [""]; let deep = 0; for (const c of sel) { if (c === "(" || c === "[") deep++; if (c === ")" || c === "]") deep--; if (!deep && by.test(c)) out.push(""); else out[out.length - 1] += c; } return out.map((x) => x.trim()).filter(Boolean); };
function under(e, l) {
  if (!fits(e, l.at(-1))) return false; if (l.length === 1) return true;
  if (l.at(-2) === ">") return !!e.parentElement && under(e.parentElement, l.slice(0, -2));
  for (let p = e.parentElement; p; p = p.parentElement) if (under(p, l.slice(0, -1))) return true;
  return false;
}

class El {
  constructor(tag, doc) {
    Object.assign(this, { tag, at: {}, value: "", checked: false, inert: false, tabIndex: 0, scrollTop: 0 });
    // Not to be seen from outside: a failed check prints what it compared with all that hangs
    // on it, and by these that is the whole page, over and over (25 GB on 29 December).
    for (const [k, value] of Object.entries({ doc, childNodes: [], parentElement: null, heard: {}, vars: {}, html: "" })) Object.defineProperty(this, k, { value, writable: true, enumerable: false });
  }
  get children() { return this.childNodes.filter((n) => n instanceof El); }
  get firstChild() { return this.childNodes[0] || null; }
  get isConnected() { return this === this.doc.root || !!this.parentElement?.isConnected; }
  near(d) { const l = this.parentElement?.children || []; return l[l.indexOf(this) + d] || null; }
  get nextElementSibling() { return this.near(1); }
  get previousElementSibling() { return this.near(-1); }
  getAttribute(k) { return this.at[k] ?? null; } hasAttribute(k) { return k in this.at; } setAttribute(k, v) { this.at[k] = String(v); } removeAttribute(k) { delete this.at[k]; }
  get id() { return this.at.id || ""; } set id(v) { this.at.id = v; }
  get className() { return this.at.class || ""; } set className(v) { this.at.class = v; }
  get hidden() { return "hidden" in this.at; } set hidden(v) { if (v) this.at.hidden = ""; else delete this.at.hidden; }
  get disabled() { return "disabled" in this.at; } set disabled(v) { if (v) this.at.disabled = ""; else delete this.at.disabled; }
  get classList() {
    const l = () => this.className.split(/\s+/).filter(Boolean), put = (x) => (this.className = [...new Set(x)].join(" "));
    return { contains: (c) => l().includes(c), add: (...c) => put([...l(), ...c]), remove: (...c) => put(l().filter((x) => !c.includes(x))), toggle: (c, on = !l().includes(c)) => { put(on ? [...l(), c] : l().filter((x) => x !== c)); return on; } };
  }
  get dataset() { return new Proxy({}, { get: (_, k) => this.at["data-" + dashed(String(k))], set: (_, k, v) => { this.at["data-" + dashed(k)] = String(v); return true; }, has: (_, k) => "data-" + dashed(k) in this.at }); }
  get style() { const v = this.vars; return new Proxy({}, { get: (_, k) => ({ setProperty: (n, x) => (v[n] = x), getPropertyValue: (n) => v[n] || "", removeProperty: (n) => delete v[n] })[k] ?? v[k], set: (_, k, x) => { v[k] = x; return true; } }); }
  take(n) { n.remove?.(); n.parentElement = this; return n; }
  append(...l) { this.childNodes.push(...l.map((n) => this.take(n))); }
  appendChild(n) { this.append(n); return n; }
  prepend(...l) { this.childNodes.unshift(...l.map((n) => this.take(n))); }
  after(n) { const p = this.parentElement; p.take(n); p.childNodes.splice(p.childNodes.indexOf(this) + 1, 0, n); }
  insertAdjacentHTML(at, html) { const box = new El("div", this.doc); read(html, box); const l = [...box.childNodes]; if (at === "beforeend") this.append(...l); else if (at === "afterbegin") this.prepend(...l); else if (at === "afterend") l.reverse().forEach((n) => this.after(n)); else throw new Error("page.mjs doesn't know " + at); }
  cloneNode(deep) { const e = new El(this.tag, this.doc); e.at = { ...this.at }; if (deep) for (const n of this.childNodes) e.append(n instanceof El ? n.cloneNode(true) : { ...n }); return e; }
  remove() { const p = this.parentElement; if (!p) return; p.childNodes = p.childNodes.filter((n) => n !== this); this.parentElement = null; }
  contains(e) { for (; e; e = e.parentElement) if (e === this) return true; return false; }
  get textContent() { return this.childNodes.map((n) => n.textContent).join(""); }
  set textContent(t) { this.empty(); this.childNodes = [{ textContent: String(t) }]; }
  empty() { for (const c of this.children) c.parentElement = null; this.childNodes = []; }
  set innerHTML(html) { this.empty(); this.html = html; read(html, this); }
  get innerHTML() { return this.html || ""; }
  set outerHTML(html) { const box = new El("div", this.doc); read(html, box); let last = this; for (const n of [...box.childNodes]) { last.after(n); last = n; } this.remove(); }
  matches(sel) { return parts(sel, /,/).some((s) => under(this, parts(s.replace(/\s*>\s*/g, " > "), /\s/))); }
  closest(sel) { for (let e = this; e; e = e.parentElement) if (e.matches(sel)) return e; return null; }
  querySelectorAll(sel) { return this.children.flatMap((c) => [...(c.matches(sel) ? [c] : []), ...c.querySelectorAll(sel)]); }
  querySelector(sel) { return this.querySelectorAll(sel)[0] || null; }
  addEventListener(k, f) { (this.heard[k] ||= []).push(f); } removeEventListener() {}
  focus() { this.doc.activeElement = this; } blur() { if (this.doc.activeElement === this) this.doc.activeElement = this.doc.root; }
  scrollIntoView() {} setPointerCapture() {} pause() {} load() {} async play() {} getBoundingClientRect() { return { left: 0, right: 0, top: 0, bottom: 0, width: 0, height: 0 }; }
  // As if it was pressed, or the mouse came: here, and for a press on what it is in too.
  fire(k, more = {}) {
    let on = true; const e = { type: k, target: this, detail: 1, key: "", preventDefault() {}, stopPropagation: () => (on = false), ...more }, out = [];
    for (let n = this; n && on; n = k === "click" ? n.parentElement : null) { out.push(n["on" + k]?.(e)); for (const f of n.heard[k] || []) out.push(f(e)); }
    return Promise.all(out);
  }
  click() { return this.disabled ? Promise.resolve() : this.fire("click"); }
}
function read(html, root) {
  let on = root;
  for (const [all, note, end, tag, more, text] of html.matchAll(/(<!--[^]*?-->)|<\/([\w-]+)\s*>|<([\w-]+)((?:\s+[^\s=>/]+(?:\s*=\s*(?:"[^"]*"|'[^']*'|[^\s>]+))?)*)\s*\/?>|([^<]+)/g)) {
    if (note) continue;
    if (text) { on.childNodes.push({ textContent: plain(text) }); continue; }
    if (end) { for (let e = on; e && e !== root; e = e.parentElement) if (e.tag === end) { on = e.parentElement; break; } continue; }
    const e = new El(tag, root.doc); for (const [, k, a, b, c] of more.matchAll(/([^\s=>/]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+)))?/g)) e.at[k] = plain(a ?? b ?? c ?? "");
    e.checked = "checked" in e.at; e.value = e.at.value ?? ""; e.parentElement = on; on.childNodes.push(e); if (!VOID.test(tag) && !all.endsWith("/>")) on = e;
  }
}
// The page: `document`, and the app's own `$` and `$$`.
export function page(html = "") {
  const doc = { heard: {}, fullscreenElement: null, addEventListener(k, f) { (this.heard[k] ||= []).push(f); }, createElement: (t) => new El(t, doc), querySelector: (s) => doc.root.querySelector(s), querySelectorAll: (s) => doc.root.querySelectorAll(s) };
  doc.root = doc.body = doc.documentElement = new El("body", doc); doc.activeElement = doc.root; doc.root.innerHTML = html;
  return { document: doc, $: (s, e = doc) => e.querySelector(s), $$: (s, e = doc) => e.querySelectorAll(s) };
}
export const text = (e) => (typeof e === "string" ? e.replace(/<[^>]+>/g, " ") : e?.textContent || "").replace(/\s+/g, " ").trim();
