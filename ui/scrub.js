"use strict";
// The picture under the hand while you drag along the timeline. A <video>
// can't do it: for each place it starts over at the last whole picture, two
// seconds back at most, so it trails behind and going backwards stutters. Here
// the two seconds around your hand are unpacked once and kept, small, so any of
// their pictures is there at once, whichever way you go. Where a PC can't, the
// timeline drags as it did (`ok` is false).
const Scrub = (() => {
  const WIDE = 768, KEEP = 190, STEP = 30; // a kept picture's width, how many at most, ms between two at least
  const files = new Map(), got = new Map(); // by path; by path and piece: { t: [ms], pic: [], from, to, used }
  let ok = typeof VideoDecoder === "function" && typeof createImageBitmap === "function", busy = false, wish = [], turn = 0, used = 0; // used: when it was last asked for one

  // ---- the file: where each picture lies in it (ISO 14496-12) ----
  const u32 = (d, p) => d.getUint32(p), u64 = (d, p) => d.getUint32(p) * 4294967296 + d.getUint32(p + 4);
  const name = (d, p) => String.fromCharCode(d.getUint8(p), d.getUint8(p + 1), d.getUint8(p + 2), d.getUint8(p + 3));
  // The boxes from `a` to `b`: [name, where its content starts, where it ends].
  function boxes(d, a, b) {
    const out = [];
    while (a + 8 <= b) { let n = u32(d, a), h = 8; if (n === 1) { n = u64(d, a + 8); h = 16; } if (n === 0) n = b - a; if (n < h) break; out.push([name(d, a + 4), a + h, Math.min(b, a + n)]); a += n; }
    return out;
  }
  const into = (d, at, ...path) => { let l = at; for (const k of path) { l = l && boxes(d, l[1], l[2]).find((x) => x[0] === k); } return l || null; };
  const hex = (n) => n.toString(16).padStart(2, "0"), two = (n) => String(n).padStart(2, "0");
  // The codec by its full name, from its own box in the sample entry.
  function codec(d, [k, a, b]) {
    const u = (i) => d.getUint8(a + i), description = new Uint8Array(d.buffer.slice(d.byteOffset + a, d.byteOffset + b));
    if (k === "avcC") return { codec: `avc1.${hex(u(1))}${hex(u(2))}${hex(u(3))}`, description };
    if (k === "av1C") return { codec: `av01.${u(1) >> 5}.${two(u(1) & 31)}${u(2) & 128 ? "H" : "M"}.${u(2) & 64 ? "10" : "08"}` };
    if (k === "hvcC") {
      let flags = 0; for (let i = 0, f = u32(d, a + 2); i < 32; i++) flags = (flags * 2 + ((f >>> i) & 1)) >>> 0;
      const more = [6, 7, 8, 9, 10, 11].map(u); while (more.length && !more.at(-1)) more.pop();
      return { codec: ["hvc1", ["", "A", "B", "C"][u(1) >> 6] + (u(1) & 31), flags.toString(16), (u(1) & 32 ? "H" : "L") + u(12), ...more.map((n) => n.toString(16))].join("."), description };
    }
    return null;
  }
  // `moov`: the box's content. { config, off, size, t (ms), key: [first picture of each piece] }
  function table(moov) {
    const d = new DataView(moov.buffer, moov.byteOffset, moov.byteLength), all = ["", 0, d.byteLength];
    for (const trak of boxes(d, 0, d.byteLength).filter((x) => x[0] === "trak")) {
      const mdia = into(d, trak, "mdia"), hdlr = into(d, mdia, "hdlr"); if (!hdlr || name(d, hdlr[1] + 8) !== "vide") continue;
      const mdhd = into(d, mdia, "mdhd"), scale = u32(d, mdhd[1] + (d.getUint8(mdhd[1]) ? 20 : 12)), stbl = into(d, mdia, "minf", "stbl"), of = (k) => into(d, stbl, k);
      const stsd = of("stsd"), entry = boxes(d, stsd[1] + 8, stsd[2])[0], c = boxes(d, entry[1] + 78, entry[2]).map((x) => codec(d, x)).find(Boolean); if (!c) return null;
      const config = { ...c, codedWidth: d.getUint16(entry[1] + 24), codedHeight: d.getUint16(entry[1] + 26) };
      const sz = of("stsz"), same = u32(d, sz[1] + 4), n = u32(d, sz[1] + 8), size = [], off = [], t = [], key = [];
      for (let i = 0; i < n; i++) size.push(same || u32(d, sz[1] + 12 + i * 4));
      const tt = of("stts"); let at = 0; for (let i = 0, m = u32(d, tt[1] + 4); i < m; i++) { const k = u32(d, tt[1] + 8 + i * 8), l = u32(d, tt[1] + 12 + i * 8); for (let j = 0; j < k && t.length < n; j++) { t.push((at * 1000) / scale); at += l; } }
      const co = of("co64") || of("stco"), wide = co[0] === "co64", chunk = (i) => (wide ? u64(d, co[1] + 8 + i * 8) : u32(d, co[1] + 8 + i * 4)), chunks = u32(d, co[1] + 4), sc = of("stsc"), runs = u32(d, sc[1] + 4);
      for (let r = 0, i = 0; r < runs; r++) { const p = sc[1] + 8 + r * 12, last = r + 1 < runs ? u32(d, p + 12) - 1 : chunks, per = u32(d, p + 4); for (let q = u32(d, p) - 1; q < last && i < n; q++) { let o = chunk(q); for (let j = 0; j < per && i < n; j++) { off.push(o); o += size[i++]; } } }
      const ss = of("stss"); if (ss) for (let i = 0, m = u32(d, ss[1] + 4); i < m; i++) key.push(u32(d, ss[1] + 8 + i * 4) - 1); else for (let i = 0; i < n; i++) key.push(i);
      return off.length === n && t.length === n && key[0] === 0 ? { config, off, size, t, key } : null;
    }
    return null;
  }
  // A stretch of a file. The app hands out 2 MB at a time.
  // all.n: how large the whole file is, where nobody knew.
  async function bytes(src, a, b, all) {
    const out = new Uint8Array(b - a);
    for (let p = a; p < b; ) { const r = await fetch(src, { headers: { range: `bytes=${p}-${Math.min(b, p + 2097152) - 1}` } }); if (r.status !== 206) throw new Error("no such part: " + r.status); if (all) all.n ??= Number(/\/(\d+)$/.exec(r.headers.get("content-range"))?.[1]) || 0; const x = new Uint8Array(await r.arrayBuffer()); if (!x.length) throw new Error("empty"); out.set(x.subarray(0, b - p), p - a); p += x.length; }
    return out;
  }
  // Its table lies behind the pictures: found by going from box to box.
  async function open(c) {
    const src = fileSrc(c.path) + (T && c.bytes ? `?v=${c.bytes}` : ""), all = { n: c.bytes }; if (!all.n) await bytes(src, 0, 16, all);
    for (let p = 0; p + 16 <= all.n; ) {
      const h = await bytes(src, p, p + 16), d = new DataView(h.buffer); let n = u32(d, 0), head = 8; if (n === 1) { n = u64(d, 8); head = 16; } if (!n) n = all.n - p;
      if (name(d, 4) === "moov") { const f = table(await bytes(src, p + head, p + n)); if (!f || !(await VideoDecoder.isConfigSupported(f.config)).supported) return null; return { ...f, src }; }
      if (n < head) return null; p += n;
    }
    return null;
  }
  const key = (c) => c.path + "|" + c.bytes;
  const file = (c) => { const k = key(c); if (!files.has(k)) files.set(k, open(c).then((f) => { files.get(k).f = f; return f; }).catch(() => null)); return files.get(k); };

  // ---- a piece of it, unpacked ----
  // The piece a time is in: the last whole picture at or before it.
  function piece(f, ms) { let a = 0, b = f.key.length - 1; while (a < b) { const m = (a + b + 1) >> 1; if (f.t[f.key[m]] <= ms + 1) a = m; else b = m - 1; } return a; }
  async function unpack(f, i) {
    const a = f.key[i], z = f.key[i + 1] ?? f.t.length, from = f.off[a], till = f.off[z - 1] + f.size[z - 1];
    // Sound lies between the pictures: one stretch holds them all.
    const data = await bytes(f.src, from, till), pics = []; let bad = null, last = -Infinity;
    const high = Math.round((WIDE * f.config.codedHeight) / f.config.codedWidth);
    const dec = new VideoDecoder({ error: (e) => { bad = e; }, output: (v) => {
      const t = v.timestamp / 1000; if (t - last < STEP - 1) { v.close(); return; } last = t;
      pics.push(createImageBitmap(v, { resizeWidth: WIDE, resizeHeight: high, resizeQuality: "low" }).then((p) => ({ t, p }), () => null).finally(() => v.close()));
    } });
    try {
      dec.configure({ ...f.config, optimizeForLatency: true });
      for (let n = a; n < z; n++) dec.decode(new EncodedVideoChunk({ type: n === a ? "key" : "delta", timestamp: Math.round(f.t[n] * 1000), data: data.subarray(f.off[n] - from, f.off[n] - from + f.size[n]) }));
      await dec.flush();
    } finally { if (dec.state !== "closed") dec.close(); }
    const l = (await Promise.all(pics)).filter(Boolean); if (bad || !l.length) throw bad || new Error("no pictures");
    return { t: l.map((x) => x.t), pic: l.map((x) => x.p), from: f.t[a], to: f.t[z] ?? Infinity, used: ++turn };
  }
  const drop = (k) => { for (const p of got.get(k)?.pic || []) p.close(); got.delete(k); };
  function tidy(need) { let n = 0; for (const x of got.values()) n += x.pic.length; for (const [k, x] of [...got].sort((a, b) => a[1].used - b[1].used)) { if (n <= KEEP) break; if (need.has(k)) continue; n -= x.pic.length; drop(k); } }
  // One piece at a time, the one under the hand first. What was wished for
  // before the hand moved on is not unpacked any more.
  async function work() {
    if (busy) return; busy = true; let misses = 0;
    try {
      for (let next; ok && (next = wish.find((w) => !w.done)); ) {
        const f = await file(next.c); if (!f) { next.done = true; continue; }
        const i = piece(f, next.ms), k = key(next.c) + "#" + i;
        if (got.has(k)) { next.done = true; got.get(k).used = ++turn; continue; }
        try { got.set(k, await unpack(f, i)); misses = 0; tidy(new Set([k])); } catch { next.done = true; files.set(key(next.c), Promise.resolve(null)); if (++misses > 2) ok = false; }
      }
    } finally { busy = false; }
  }
  // The picture at `ms` of a file, if it's unpacked: { pic, t }. `way`: which
  // way the hand goes, for what to have ready next. `chunks`, `n`: the files,
  // and which one it is.
  function at(chunks, n, ms, way = 0) {
    if (!ok) return null;
    const near = [[n, ms]]; for (const d of way < 0 ? [-2000, 2000] : [2000, -2000]) { const c = chunks[n], t = ms + d, len = c.end_ms - c.start_ms; if (t < 0) { const p = chunks[n - 1]; if (p) near.push([n - 1, p.end_ms - p.start_ms + t]); } else if (t >= len) { if (chunks[n + 1]) near.push([n + 1, t - len]); } else near.push([n, t]); }
    const [now, ...next] = near.map(([i, t]) => [chunks[i], t]); return of(...now, next);
  }
  // The same of one file. next: [file, ms] of what to have ready after it.
  function of(file, ms, next = []) {
    if (!ok) return null; used = performance.now();
    wish = [[file, ms], ...next].map(([c, ms]) => ({ c, ms })); work();
    const f = files.get(key(file))?.f, x = f && got.get(key(file) + "#" + piece(f, ms)); if (!x) return null;
    x.used = ++turn; let i = x.t.findLastIndex((t) => t <= ms + 1); if (i < 0) i = 0;
    return { pic: x.pic[i], t: x.t[i] };
  }
  // Nothing is dragged any more: the memory goes back.
  function rest() { wish = []; for (const k of [...got.keys()]) drop(k); }
  return { at, of, rest, table, piece, get used() { return used; }, get ok() { return ok; }, get size() { return got.size; } };
})();
if (typeof module !== "undefined") module.exports = { Scrub };
