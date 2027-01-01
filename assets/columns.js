// Oxydeck — columns that can be moved: their titles are dragged, or moved with the left and right arrows.
// A table takes part with `data-columns`, its name, and its titles come from the `column` macro. The others stay where
// they are, on either side: the name, the buttons. This browser remembers the order of each table.
// Loaded in <head> without `defer`: the columns are in their place before the first paint.
(() => {
  "use strict";
  const KEY = "oxydeck-columns";
  const kept = (() => { try { return JSON.parse(localStorage.getItem(KEY)) ?? {}; } catch { return {}; } })();
  const titles = (table) => [...table.tHead.rows[0].cells].filter((th) => th.dataset.col);

  const place = (table) => {
    const wanted = kept[table.dataset.columns];
    if (!Array.isArray(wanted)) return;
    const heads = titles(table), now = heads.map((th) => th.dataset.col), known = wanted.filter((col) => now.includes(col));
    // One that came since goes last.
    const order = [...known, ...now.filter((col) => !known.includes(col))];
    if (order.every((col, i) => col === now[i])) return;
    const first = heads[0].cellIndex, focused = document.activeElement;
    for (const row of table.rows) {
      const cells = [...row.cells].slice(first, first + now.length), after = cells.at(-1).nextSibling;
      for (const col of order) row.insertBefore(cells[now.indexOf(col)], after);
    }
    // Moved in the page, the one that had the focus loses it.
    if (table.contains(focused)) focused.focus({ preventScroll: true });
  };
  const placeAll = () => { for (const table of document.querySelectorAll("table[data-columns]")) if (table.nextSibling || document.readyState !== "loading") place(table); };

  // As soon as a table is read, then at each refresh.
  const reading = new MutationObserver(placeAll);
  reading.observe(document, { childList: true, subtree: true });
  document.addEventListener("DOMContentLoaded", () => { reading.disconnect(); placeAll(); });
  let dragged;
  const hold = (th) => { dragged = th; if (th) th.dataset.moving = ""; };
  document.addEventListener("htmx:afterSwap", () => {
    placeAll();
    // The refresh replaced the title under the pointer.
    if (dragged && !dragged.isConnected) hold(document.getElementById(dragged.firstElementChild.id)?.parentElement);
  });

  // `th` takes the place of `other`, and the columns between them shift.
  const move = (th, other) => {
    const table = th.closest("table"), heads = titles(table), was = heads.map((h) => h.offsetLeft);
    const order = heads.map((h) => h.dataset.col), to = heads.indexOf(other);
    order.splice(heads.indexOf(th), 1);
    order.splice(to, 0, th.dataset.col);
    kept[table.dataset.columns] = order;
    try { localStorage.setItem(KEY, JSON.stringify(kept)); } catch { /* without memory */ }
    // The same rows: nothing to read out again.
    const live = table.closest("[aria-live]"), how = live?.getAttribute("aria-live");
    if (live && how !== "off") {
      live.setAttribute("aria-live", "off");
      setTimeout(() => live.setAttribute("aria-live", how), 100);
    }
    place(table);
    if (matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const rows = [...table.rows].filter((row) => { const { top, bottom } = row.getBoundingClientRect(); return bottom > 0 && top < innerHeight; });
    const slides = heads.flatMap((h, i) => {
      const gone = was[i] - h.offsetLeft;
      // Those that make way are faint at first: the one that moves passes over them.
      const from = { transform: `translateX(${gone}px)`, opacity: h === th ? 1 : 0.2 };
      return gone ? rows.map((row) => row.cells[h.cellIndex].animate([from, { transform: "none", opacity: 1 }], { duration: 180, easing: "ease-out" })) : [];
    });
    // The last move under way ends it.
    const turn = table.dataset.sliding = String(Number(table.dataset.sliding ?? 0) + 1);
    Promise.allSettled(slides.map((a) => a.finished)).then(() => { if (table.dataset.sliding === turn) delete table.dataset.sliding; });
  };
  // Without those that a narrow page hides.
  const shown = (th) => titles(th.closest("table")).filter((h) => h.offsetWidth);

  const title = (e) => e.target.closest?.("[data-col] > .move")?.parentElement;
  document.addEventListener("pointerdown", (e) => { if (e.button === 0) hold(title(e)); });
  document.addEventListener("pointermove", (e) => {
    if (!dragged?.isConnected) return;
    // Once it would stay under the pointer: two columns of different widths would trade places without end. Where they
    // are laid out, whatever the animation under way.
    const x = e.clientX - dragged.closest("table").getBoundingClientRect().left, width = dragged.offsetWidth;
    const heads = shown(dragged), at = heads.indexOf(dragged);
    const right = heads.findLast((h, i) => i > at && x > Math.max(h.offsetLeft, h.offsetLeft + h.offsetWidth - width));
    const left = heads.find((h, i) => i < at && x < Math.min(h.offsetLeft + h.offsetWidth, h.offsetLeft + width));
    if (right ?? left) move(dragged, right ?? left);
  });
  for (const end of ["pointerup", "pointercancel"]) document.addEventListener(end, () => { if (dragged) delete dragged.dataset.moving; dragged = null; });
  document.addEventListener("keydown", (e) => {
    const th = title(e), step = { ArrowLeft: -1, ArrowRight: 1 }[e.key];
    if (!th || !step || e.altKey || e.ctrlKey || e.metaKey) return;
    e.preventDefault();
    const heads = shown(th), other = heads[heads.indexOf(th) + step];
    if (other) move(th, other);
  });
})();
