"use strict";
// What lies over a page, like the highlight player: Back closes it, and the next Back
// leaves the page. So it has a place of its own in the history as long as it's open.
// The browser takes its time to get anywhere, and on a busy PC the next key comes
// before that. So nothing here is counted or goes "one back": it always names the place
// it wants, and looks where it is once it got there.
const Over = (() => {
  const mine = () => !!history.state?.over;
  // shut: closes what's open. page: the page under it. to: the place it is on its way to
  // by itself. after: a page asked for meanwhile. over: that one takes the place of the page under it.
  let shut = null, page = "", to = null, after = null, over = false;
  // Its place is taken away again: back to the page under it.
  function leave() {
    const under = navigation.entries()[navigation.currentEntry.index - 1]; if (!under) return;
    const key = (to = under.key), t = navigation.traverseTo(key), done = () => { if (to === key) { to = null; there(); } };
    t.committed.then(() => {}, () => {}); t.finished.then(done, done);
  }
  // Where it is now, and what belongs there.
  function there() {
    if (after != null) { const h = after, r = over; after = null; over = false; shut = null; if (r || mine()) location.replace(h); else location.hash = h; }
    else if (shut && location.hash !== page) shut = null; // another page: what lay over this one ended with it
    else if (shut && !mine()) history.pushState({ over: true }, "");
  }
  function moved() {
    if (to != null) {
      const at = navigation.currentEntry; if (at.key === to || mine()) return;
      // A page set meanwhile: the browser still goes back from it, so it's set again then.
      if (at.index > navigation.entries().find((e) => e.key === to)?.index) { after = location.hash; over = false; return; }
      to = after = null; over = false; // you went elsewhere meanwhile
    }
    if (shut && location.hash !== page) shut = null;
    if (shut && !mine()) { const f = shut; shut = null; f(); }
    if (!shut && mine()) leave(); // it's long closed: on to its page
  }
  function go(h) { over = false; if (to != null) after = h; else if (mine()) location.replace(h); else location.hash = h; }
  // Another page instead of this one, whatever lies over it: Back leads to where you came from.
  function swap(h) { if (to == null && !mine()) { location.replace(h); return; } after = h; over = true; shut = null; if (to == null) leave(); }
  // You leave by the way back meanwhile: a page asked for before that isn't wanted any more.
  function drop() { after = null; over = false; }
  // A link while its place is there takes that, and one to the page under it closes it. The way back at the top finds its place itself (Back.out).
  function link(e) {
    const a = (shut || to != null || mine()) && !e.ctrlKey && !e.shiftKey && !e.altKey && !e.metaKey && e.target.closest?.('a[href^="#"]:not(.gm-back)'); if (!a) return;
    e.preventDefault(); if (a.hash !== page) go(a.hash); else { after = null; shut?.(); }
  }
  return {
    open(f) { shut = f; page = location.hash; if (to == null) there(); },
    closed() { if (!shut) return; shut = null; if (mine() && to == null) leave(); },
    go, swap, drop, moved, link,
  };
})();
if (typeof module !== "undefined") module.exports = { Over };
else { addEventListener("popstate", Over.moved); document.addEventListener("click", Over.link, true); }
