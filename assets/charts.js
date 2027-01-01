// Oxydeck — charts (uPlot): speed of all instances combined, and speed of one instance.
(() => {
  "use strict";

  // Period chosen in the settings, the same as the polling one.
  const POLL_MS = Number(document.documentElement.dataset.refresh) * 1000;
  const KEEP_MS = 2 * 3600 * 1000;
  // The canvas understands neither var() nor light-dark(): a probe element gives the final color, re-read on every draw.
  const probe = document.body.appendChild(Object.assign(document.createElement("i"), { hidden: true }));
  const color = (value) => { probe.style.color = value; return getComputedStyle(probe).color; };
  const css = (name) => color(`var(${name})`);
  const tint = (name) => color(`color-mix(in srgb, var(${name}) 14%, transparent)`);
  const COLORS = { speed: "--accent", up: "--up" };
  const KEYS = ["ts", "speed", "up", "every"];

  // ---- Formatting ----
  const LANG = document.documentElement.lang;
  const { UNITS, BASE, DECIMAL, bytes } = window.oxydeck;
  // The browser's regional variant (en-GB, fr-BE) if it is the same language.
  const LOCALE = navigator.languages.find((l) => l.split("-")[0] === LANG) ?? LANG;
  const speed = (b) => `${bytes(b)}/s`;
  const clock = new Intl.DateTimeFormat(LOCALE, { hour: "2-digit", minute: "2-digit", second: "2-digit" });
  const dateTime = new Intl.DateTimeFormat(LOCALE, { dateStyle: "medium", timeStyle: "short" });

  // An end of downloads is nearly always for today: the hour says it all. Otherwise the day comes with it.
  const hour = new Intl.DateTimeFormat(LOCALE, { hour: "2-digit", minute: "2-digit" });
  const dayHour = new Intl.DateTimeFormat(LOCALE, { weekday: "short", hour: "2-digit", minute: "2-digit" });
  const soon = (ms) => {
    if (new Date(ms).toDateString() === new Date().toDateString()) return hour.format(ms);
    return (ms - Date.now() < 6 * 86400000 ? dayHour : dateTime).format(ms);
  };

  function formatTimes(root) {
    root.querySelectorAll("time[data-ts]").forEach((el) => {
      const ms = Number(el.dataset.ts);
      if (ms > 0) { el.textContent = "soon" in el.dataset ? soon(ms) : dateTime.format(ms); el.dateTime = new Date(ms).toISOString(); }
    });
  }

  // ---- Data: one cache per instance, fed by /api/instances/{id}/metrics?since= ----
  const caches = new Map();
  function cache(id) {
    if (!caches.has(id)) caches.set(id, { epoch: null, ts: [], speed: [], up: [], every: [], pending: null });
    return caches.get(id);
  }
  async function refresh(id) {
    const c = cache(id);
    if (c.pending) return c.pending;
    const since = c.ts.length ? `?since=${c.ts[c.ts.length - 1]}` : "";
    c.pending = fetch(`/api/instances/${id}/metrics${since}`, { headers: { accept: "application/json" } })
      .then((r) => (r.ok ? r.json() : null))
      .then((d) => {
        if (!d) return c;
        if (c.epoch !== null && d.epoch !== c.epoch) { for (const k of KEYS) c[k] = []; }
        c.epoch = d.epoch;
        for (const k of KEYS) c[k].push(...(d[k] ?? d.ts.map(() => null)));
        const cut = Date.now() - KEEP_MS;
        let drop = 0;
        while (drop < c.ts.length && c.ts[drop] < cut) drop++;
        if (drop) for (const k of KEYS) c[k].splice(0, drop);
        return c;
      })
      .catch(() => c)
      .finally(() => { c.pending = null; });
    return c.pending;
  }

  // Gap beyond which readings are missing, based on the period in force at that time: changing it creates no hole.
  const reach = (c, i) => c.every[i] * 2.5;
  const broken = (c, i) => c.ts[i] - c.ts[i - 1] > Math.max(reach(c, i - 1), reach(c, i));

  // 15 min: raw points, with a hole when two readings are too far apart.
  // 2 h: average per 30 s slot, empty = hole.
  function shape(c, keys, rangeMs) {
    const now = Date.now(), from = now - rangeMs;
    const xs = [], ys = keys.map(() => []);
    if (rangeMs <= 15 * 60 * 1000) {
      let first = true;
      for (let i = 0; i < c.ts.length; i++) {
        const t = c.ts[i];
        if (t < from) continue;
        if (!first && broken(c, i)) { xs.push((c.ts[i - 1] + 1) / 1000); ys.forEach((y) => y.push(null)); }
        xs.push(t / 1000); keys.forEach((k, j) => ys[j].push(c[k][i]));
        first = false;
      }
    } else {
      return total([c], keys, rangeMs);
    }
    return { data: [xs, ...ys], from: from / 1000, to: now / 1000 };
  }

  // Sum of several instances, polled at different moments: each is reduced to its average per slot.
  // A slot shorter than the period may stay empty without a break: it then takes a value between its neighbors.
  function total(list, keys, rangeMs) {
    const now = Date.now(), from = now - rangeMs;
    const slot = rangeMs <= 15 * 60 * 1000 ? 10000 : 30000;
    const start = Math.floor(from / slot) * slot, n = Math.ceil((now - start) / slot);
    // The middle of each slot, without leaving the period: the curve ends on a rounded tip, not on a cut.
    const xs = Array.from({ length: n }, (_, i) => Math.min(Math.max(start + i * slot + slot / 2, from), now) / 1000);
    const ys = keys.map((k) => {
      const out = new Array(n).fill(null);
      for (const c of list) {
        const sum = new Array(n).fill(0), cnt = new Array(n).fill(0);
        for (let i = 0; i < c.ts.length; i++) {
          const v = c[k][i], idx = Math.floor((c.ts[i] - start) / slot);
          if (idx < 0 || idx >= n || v == null) continue;
          sum[idx] += v; cnt[idx]++;
        }
        const mean = sum.map((s, i) => (cnt[i] ? s / cnt[i] : null));
        const at = (ms) => Math.floor((ms - start) / slot);
        for (let i = 0; i < c.ts.length; i++) {
          const v = c[k][i], last = i + 1 === c.ts.length;
          if (v == null || (!last && (broken(c, i + 1) || c[k][i + 1] == null))) continue;
          const end = last ? at(Math.min(now, c.ts[i] + reach(c, i))) + 1 : at(c.ts[i + 1]);
          for (let j = Math.max(at(c.ts[i]) + 1, 0); j < Math.min(end, n); j++) {
            const share = last ? 0 : (start + (j + 0.5) * slot - c.ts[i]) / (c.ts[i + 1] - c.ts[i]);
            mean[j] ??= v + (last ? 0 : c[k][i + 1] - v) * share;
          }
        }
        for (let i = 0; i < n; i++) if (mean[i] != null) out[i] = (out[i] ?? 0) + mean[i];
      }
      return out;
    });
    return { data: [xs, ...ys], from: from / 1000, to: now / 1000 };
  }

  // ---- Graduated scale ----
  // Marks from 0 to the maximum, at round values in the chosen unit: steps of 1, 2 or 5, at most `steps`.
  // Never less than 1 MB/s at the top: at rest, the scale stays meaningful and does not blow up three bytes.
  function graduate(max, steps) {
    max = Math.max(max, BASE ** 2);
    let unit = 2;
    while (unit < UNITS.length - 1 && max >= BASE ** (unit + 1)) unit++;
    for (; ; unit++) {
      const value = max / BASE ** unit, ten = 10 ** Math.floor(Math.log10(value / steps));
      const step = [1, 2, 5, 10].map((m) => m * ten).find((s) => Math.ceil(value / s) <= steps);
      const count = Math.ceil(value / step);
      // "1 GB/s" rather than "1000 MB/s", whether the unit is 1000 or 1024.
      if (count * step >= 1000 && unit < UNITS.length - 1) continue;
      return Array.from({ length: count + 1 }, (_, i) => ({
        at: i * step * BASE ** unit,
        label: i ? `${String(+(i * step).toFixed(2)).replace(".", DECIMAL)} ${UNITS[unit]}/s` : "0",
      }));
    }
  }

  // ---- uPlot ----
  // One curve per hole-free piece: otherwise uPlot cuts the rounded tips flat at the edge of each hole.
  const spline = uPlot.paths.spline();
  function curve(u, series, first, last) {
    const ys = u.data[series], stroke = new Path2D(), fill = new Path2D();
    for (let a = first; a <= last; a++) {
      if (ys[a] == null) continue;
      let b = a;
      while (b < last && ys[b + 1] != null) b++;
      if (a === b) {
        // Isolated reading: uPlot draws no curve for it. A tiny stroke, which its rounded tips turn into a dot.
        const x = u.valToPos(u.data[0][a], "x", true), y = u.valToPos(ys[a], "y", true);
        stroke.moveTo(x, y);
        stroke.lineTo(x + 0.01, y);
        continue;
      }
      const part = spline(u, series, a, b);
      stroke.addPath(part.stroke);
      if (part.fill) fill.addPath(part.fill);
      a = b;
    }
    return { stroke, fill, clip: null, band: null, gaps: null, flags: 1 };
  }

  // Where the two curves run together, the one drawn last hides the other, which is drawn again over it, in dashes.
  function showBoth(u, width, color) {
    const [xs, under, over] = u.data, path = u.series[1]._paths?.stroke;
    if (!over || !path) return;
    const { ctx, bbox } = u, thick = width * devicePixelRatio;
    const y = (v) => u.valToPos(v, "y", true), x = (i) => u.valToPos(xs[i], "x", true);
    const together = (i) => under[i] != null && over[i] != null && Math.abs(y(under[i]) - y(over[i])) < thick / 2;
    const shared = new Path2D();
    for (let a = 0; a < xs.length; a++) {
      if (!together(a)) continue;
      let b = a;
      while (b + 1 < xs.length && together(b + 1)) b++;
      const from = Math.max(x(a), bbox.left), to = Math.min(x(b), bbox.left + bbox.width);
      if (to > from) shared.rect(from, 0, to - from, ctx.canvas.height);
      a = b;
    }
    ctx.save();
    ctx.clip(shared);
    ctx.strokeStyle = color;
    ctx.lineWidth = thick;
    ctx.lineCap = "butt";
    ctx.setLineDash([3 * thick, 3 * thick]);
    ctx.stroke(path);
    ctx.restore();
  }

  function tooltipPlugin() {
    let tip;
    return {
      hooks: {
        init: (u) => { tip = document.createElement("div"); tip.className = "tip"; u.over.appendChild(tip); },
        setCursor: (u) => {
          const i = u.cursor.idx;
          const vals = i == null ? [] : u.data.slice(1).map((s) => s[i]);
          const v = vals.find((x) => x != null);
          if (v == null) { tip.style.display = "none"; return; }
          const multi = vals.length > 1 && vals[1] != null;
          const lines = vals.map((x, j) => (x == null ? "" : `<div class="v">${multi ? (j ? "↑ " : "↓ ") : ""}${speed(x)}</div>`)).join("");
          tip.innerHTML = `<div class="t">${clock.format(u.data[0][i] * 1000)}</div>${lines}`;
          tip.style.display = "block";
          const x = u.valToPos(u.data[0][i], "x"), y = u.valToPos(v, "y");
          const w = tip.offsetWidth, ow = u.over.clientWidth;
          tip.style.left = `${Math.min(Math.max(x - w / 2, 0), ow - w)}px`;
          tip.style.top = `${Math.max(y - tip.offsetHeight - 10, 0)}px`;
        },
      },
    };
  }

  // Sets up a chart and returns the function that draws it: `fresh` recomputes the scale ignoring the old one.
  function makePlot(el, keys, width) {
    // Until the first readings are in, app.css draws a placeholder in the empty chart.
    el.classList.add("loading");
    const colors = keys.map((k) => COLORS[k]);
    let marks = [], steps = 0;
    // Size and font from the stylesheet; in whole pixels, since uPlot does not read decimals.
    const { fontSize, fontFamily } = getComputedStyle(el);
    const font = `${Math.round(parseFloat(fontSize))}px ${fontFamily}`;
    // Room for the labels reserved in advance, for the longest one (4 is the widest digit): the chart does not move when the figures change.
    const pen = document.createElement("canvas").getContext("2d");
    const gap = 8;
    let axis;
    const reserve = () => {
      pen.font = font;
      axis = gap + Math.ceil(Math.max(...UNITS.slice(2, 4).map((unit) => pen.measureText(`444 ${unit}/s`).width)));
      el.parentElement.style.setProperty("--axis", `${axis}px`);
    };
    reserve();
    const opts = {
      width: el.clientWidth || 300,
      height: el.clientHeight || 100,
      // Room for half the stroke, and half of the top and bottom labels.
      padding: [8, Math.ceil(width / 2) + 1, 8, 0],
      legend: { show: false },
      cursor: { y: false, drag: { x: true, y: false, dist: 8 }, points: { size: 2 * width + 3, width: 2, fill: () => css("--card"), stroke: (u, s) => css(colors[s - 1]) } },
      scales: {
        x: { time: true },
        y: { range: () => [0, marks.at(-1).at] },
      },
      axes: [
        { show: false },
        {
          size: () => axis, gap, font,
          stroke: () => css("--muted"),
          splits: () => marks.map((m) => m.at),
          values: () => marks.map((m) => m.label),
          ticks: { show: false },
          grid: { stroke: () => css("--border"), width: 1 },
        },
      ],
      series: [
        {},
        ...colors.map((name) => ({ stroke: () => css(name), fill: () => tint(name), width, cap: "round", paths: curve, points: { show: false } })),
      ],
      plugins: [tooltipPlugin()],
      // A stretch of time dragged over is zoomed into: any span that is not the one drawn last comes from the pointer.
      hooks: { drawSeries: [(u, i) => { if (i === 2) showBoth(u, width, css(colors[0])); }], setScale: [(u, key) => { const { min, max } = u.scales.x; if (key === "x" && live && min != null && (min !== live.min || max !== live.max)) hold({ min, max }); }] },
    };
    // Zoomed in, the chart holds still: the readings keep coming but wait for a double click, or for the other
    // range, to be drawn. Under it, the two ends say which stretch is shown.
    let live, held = false, last;
    const ends = [...el.parentElement.querySelectorAll(".axis-foot span")], said = [];
    const hold = ({ min, max }) => {
      if (!held) ends.forEach((end, i) => { said[i] = end.textContent; });
      held = true;
      ends.forEach((end, i) => { end.textContent = clock.format((i ? max : min) * 1000); });
      el.classList.add("held");
      // The scale fits what is left in view: its highest point decides, not a peak left outside.
      const seen = u.data[0].flatMap((t, i) => (t >= min && t <= max ? u.data.slice(1).map((ys) => ys[i] ?? 0) : []));
      rescale(Math.max(0, ...seen), true);
      // Once uPlot is done with the span being set: asked for from inside it, the new height is dropped.
      queueMicrotask(() => u.setScale("y", { min: 0, max: marks.at(-1).at }));
    };
    // `from`: only the end that says "now" is put back, the range just chosen has already renamed the start.
    const release = (from) => {
      if (held) ends.slice(from).forEach((end, i) => { end.textContent = said[from + i]; });
      held = false;
      el.classList.remove("held");
    };
    rescale(0, true);
    const u = new uPlot(opts, [[], ...colors.map(() => [])], el);
    // Font arrived after the first draw: labels measured and drawn again.
    document.fonts.load(font).then(() => { reserve(); u.redraw(false, true); }, () => {});
    new ResizeObserver(() => u.setSize({ width: el.clientWidth, height: el.clientHeight })).observe(el);
    // Theme or color changed from the top bar: redraw right away.
    new MutationObserver(() => u.redraw()).observe(document.documentElement, { attributeFilter: ["data-theme", "data-accent", "style"] });

    // The scale grows as soon as needed, and only shrinks if it is clearly too tall: it does not jitter.
    function rescale(max, fresh) {
      const wanted = el.clientHeight < 180 ? 3 : 4;
      if (fresh || wanted !== steps || max > marks.at(-1).at) marks = graduate(max, wanted);
      else {
        const lower = graduate(max * 1.2, wanted);
        if (lower.at(-1).at < marks.at(-1).at) marks = lower;
      }
      steps = wanted;
    }
    const draw = (shaped, fresh = false) => {
      el.classList.remove("loading");
      last = shaped;
      if (fresh) release(1);
      if (held) return;
      rescale(Math.max(0, ...shaped.data.slice(1).flat()), fresh);
      u.setData(shaped.data, false);
      live = { min: shaped.from, max: shaped.to };
      u.setScale("x", live);
    };
    const back = () => { release(0); if (last) draw(last, true); };
    el.addEventListener("dblclick", back);
    // A finger slid sideways zooms too. uPlot only listens to a mouse: it is told what the finger does. Up and down, the
    // browser takes the finger to scroll the page, and says so.
    let finger;
    const tell = (type, x, y) => (type === "mouseup" ? document : u.over).dispatchEvent(new MouseEvent(type, { bubbles: true, clientX: x, clientY: y, movementX: 1 }));
    u.over.addEventListener("pointerdown", (e) => { if (e.pointerType !== "mouse" && e.isPrimary) finger = { id: e.pointerId, x: e.clientX, y: e.clientY, on: false }; });
    u.over.addEventListener("pointermove", (e) => {
      if (finger?.id !== e.pointerId) return;
      if (!finger.on) {
        if (Math.abs(e.clientX - finger.x) < 8) return;
        finger.on = true;
        tell("mousemove", finger.x, finger.y);
        tell("mousedown", finger.x, finger.y);
      }
      tell("mousemove", e.clientX, e.clientY);
    });
    for (const end of ["pointerup", "pointercancel"]) u.over.addEventListener(end, (e) => {
      if (finger?.id !== e.pointerId) return;
      const { on, x, y } = finger;
      finger = null;
      if (!on) return;
      // Taken by the browser: back to where it began, for nothing to be zoomed into.
      if (end === "pointercancel") tell("mousemove", x, y);
      tell("mouseup", end === "pointercancel" ? x : e.clientX, e.clientY);
    });
    // Where there is no pointer to double-click with: shown once zoomed.
    const out = Object.assign(document.createElement("button"), { type: "button", className: "btn small unzoom", textContent: el.dataset.back });
    out.addEventListener("click", back);
    el.append(out);
    return draw;
  }

  // ---- 15 min / 2 h toggle, shared by both screens ----
  function onRange(root, apply) {
    const buttons = root.querySelectorAll("[data-range]");
    buttons.forEach((btn) =>
      btn.addEventListener("click", () => {
        buttons.forEach((b) => b.setAttribute("aria-selected", String(b === btn)));
        root.querySelector("[data-start]").textContent = btn.dataset.ago;
        apply(Number(btn.dataset.range));
      }),
    );
  }

  // ---- Dashboard: speed of all instances combined ----
  function initTotal() {
    const root = document.querySelector("[data-total]");
    if (!root) return;
    const ids = root.dataset.total.split(",").filter(Boolean);
    const keys = ["speed", "up"];
    const draw = makePlot(root.querySelector(".plot"), keys, 4.5);
    let range = 15 * 60 * 1000;
    const render = (fresh) => {
      const shaped = total(ids.map(cache), keys, range);
      // Nothing moved over the whole period: a flat line does not need that much room.
      root.classList.toggle("quiet", !shaped.data.slice(1).flat().some(Boolean));
      draw(shaped, fresh);
    };
    const tick = () => Promise.all(ids.map(refresh)).then(() => render());
    onRange(root, (r) => { range = r; render(true); });
    tick();
    setInterval(tick, POLL_MS);
  }

  // ---- Instance page: only the curves it can have (SABnzbd uploads nothing) ----
  function initChart() {
    const root = document.querySelector("[data-chart]");
    if (!root) return;
    const id = root.dataset.chart, keys = root.dataset.keys.split(" ");
    const draw = makePlot(root.querySelector(".plot"), keys, 3.5);
    let range = 15 * 60 * 1000;
    const render = (fresh) => draw(shape(cache(id), keys, range), fresh);
    const tick = () => refresh(id).then(() => render());
    onRange(root, (r) => { range = r; render(true); });
    tick();
    setInterval(tick, POLL_MS);
  }

  document.addEventListener("DOMContentLoaded", () => {
    formatTimes(document);
    initTotal();
    initChart();
  });
  for (const swap of ["htmx:afterSwap", "htmx:oobAfterSwap", "dialog:filled"]) document.addEventListener(swap, (e) => formatTimes(e.target));
})();
