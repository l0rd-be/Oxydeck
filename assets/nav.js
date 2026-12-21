// Oxydeck — theme toggle, and the side menu: remembered collapse on large screens, a drawer over the page on small ones.
// Loaded in <head> without `defer`: the collapsed state applies before the first paint.
(() => {
  "use strict";
  const KEY = "oxydeck-nav";
  const root = document.documentElement;
  // Translated by the page: data-text-* attributes of <html>.
  const text = root.dataset;
  // A long language list opens on the active language.
  document.addEventListener("toggle", (e) => {
    if (e.newState === "open" && e.target.matches?.(".lang-menu")) e.target.querySelector("[aria-current]")?.scrollIntoView({ block: "nearest" });
  }, true);
  const shadeText = (s, v) => text.textShade.replace("{0}", s).replace("{1}", v);
  // Storage may be refused (private browsing): the menu still works, without memory.
  const load = () => { try { return localStorage.getItem(KEY); } catch { return null; } };
  const save = (v) => { try { localStorage.setItem(KEY, v); } catch { /* without memory */ } };
  root.classList.toggle("nav-collapsed", load() === "collapsed");

  // Page transitions (app.css). Loading the page already open, a form sent or the logo on the dashboard, is not a
  // change of page: nothing moves. `pageSettled` tells the charts that the transition is over: drawing them while
  // it runs makes it stutter. Without transitions, or if one never ends, they do not wait.
  let settled;
  window.pageSettled = new Promise((done) => { settled = done; });
  if (!("onpagereveal" in window)) settled();
  addEventListener("pageswap", () => { try { sessionStorage.setItem("oxydeck-from", location.pathname); } catch { /* animated */ } });
  addEventListener("pagereveal", (e) => {
    let from = null;
    try { from = sessionStorage.getItem("oxydeck-from"); } catch { /* animated */ }
    if (e.viewTransition && from === location.pathname) e.viewTransition.skipTransition();
    (e.viewTransition ? e.viewTransition.finished : Promise.resolve()).then(settled, settled);
    setTimeout(settled, 600);
  });

  const hexOf = ([h, s, v]) => "#" + [5, 3, 1].map((n) => {
    const k = (n + h / 60) % 6;
    return Math.round(255 * v * (1 - s * Math.max(0, Math.min(k, 4 - k, 1)))).toString(16).padStart(2, "0");
  }).join("");
  const hsvOf = (hex) => {
    const [r, g, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255);
    const v = Math.max(r, g, b), d = v - Math.min(r, g, b);
    const h = d && (v === r ? (g - b) / d : v === g ? 2 + (b - r) / d : 4 + (r - g) / d);
    return [(h * 60 + 360) % 360, v && d / v, v];
  };

  // Main color: preview on every movement, sending nothing. A suggested color is saved by its form,
  // a free color when the panel closes.
  const colourPicker = (root_) => {
    const $ = (s) => root_.querySelector(s);
    const panel = $(".colour-panel"), shade = $(".shade"), knob = $("[role=slider]"), hue = $(".hue"), hex = $(".hex input");
    const radios = [...root_.querySelectorAll("[type=radio]")];
    let hsv = hsvOf(hex.value), colour = hex.value, unsaved = false;
    const draw = () => {
      const [h, s, v] = hsv;
      $(".account-item .swatch").style.setProperty("--pick", colour);
      panel.style.setProperty("--hue", h);
      knob.style.cssText = `left: ${s * 100}%; top: ${(1 - v) * 100}%; background: ${colour}`;
      const [sat, bright] = [s, v].map((x) => Math.round(x * 100));
      knob.setAttribute("aria-valuenow", sat);
      knob.setAttribute("aria-valuetext", shadeText(sat, bright));
      hue.value = Math.round(h);
    };
    const set = (next, typed) => {
      hsv = next;
      colour = typed ?? hexOf(hsv);
      unsaved = true;
      if (!typed) hex.value = colour;
      hex.removeAttribute("aria-invalid");
      for (const radio of radios) radio.checked = false;
      root.dataset.accent = "custom";
      root.style.setProperty("--pick", colour);
      draw();
    };
    const clamp = (x) => Math.min(1, Math.max(0, x));
    $("fieldset").addEventListener("input", (e) => {
      const { pick } = e.target.dataset;
      [hsv, colour, unsaved, hex.value] = [hsvOf(pick), pick, false, pick];
      hex.removeAttribute("aria-invalid");
      root.dataset.accent = e.target.value;
      root.style.setProperty("--pick", pick);
      draw();
    });
    const drag = (e) => {
      const box = shade.getBoundingClientRect();
      set([hsv[0], clamp((e.clientX - box.left) / box.width), clamp(1 - (e.clientY - box.top) / box.height)]);
    };
    shade.addEventListener("pointerdown", (e) => {
      if (e.button) return;
      e.preventDefault();
      shade.setPointerCapture(e.pointerId);
      knob.focus();
      drag(e);
    });
    shade.addEventListener("pointermove", (e) => { if (shade.hasPointerCapture(e.pointerId)) drag(e); });
    knob.addEventListener("keydown", (e) => {
      const step = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowDown: [0, -1], ArrowUp: [0, 1] }[e.key];
      if (!step) return;
      e.preventDefault();
      const by = e.shiftKey ? 0.1 : 0.01;
      set([hsv[0], clamp(hsv[1] + step[0] * by), clamp(hsv[2] + step[1] * by)]);
    });
    hue.addEventListener("input", () => set([Number(hue.value), hsv[1], hsv[2]]));
    hex.addEventListener("input", () => {
      const typed = "#" + hex.value.trim().replace(/^#/, "").toLowerCase();
      if (/^#[0-9a-f]{6}$/.test(typed)) set(hsvOf(typed), typed);
      else hex.setAttribute("aria-invalid", "true");
    });
    // Incomplete code: back to the color in place.
    hex.addEventListener("change", () => { hex.value = colour; hex.removeAttribute("aria-invalid"); });
    panel.addEventListener("beforetoggle", (e) => {
      if (e.newState !== "closed" || !unsaved) return;
      unsaved = false;
      htmx.ajax("POST", "/account/look", { source: panel, target: "#messages", values: { accent: colour } });
    });
    draw();
  };

  document.addEventListener("DOMContentLoaded", () => {
    const themeButton = document.querySelector("[data-theme-toggle]");
    themeButton.addEventListener("click", () => {
      let shown = root.dataset.theme;
      if (shown === "system") shown = matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
      const theme = shown === "dark" ? "light" : "dark";
      root.dataset.theme = theme;
      for (const radio of document.getElementsByName("theme")) radio.checked = radio.value === theme;
      htmx.ajax("POST", "/account/look", { source: themeButton, target: "#messages", values: { theme } });
    });

    colourPicker(document.querySelector("[data-colours]"));

    const scroll = document.querySelector(".side-scroll");
    scroll.addEventListener("scroll", () => scroll.style.setProperty("--scrolled", scroll.scrollTop), { passive: true });

    // Two buttons: the one in the top bar (small screens only) and the one at the head of the menu.
    const small = matchMedia("(max-width: 860px)");
    const burgers = [...document.querySelectorAll("[data-nav-toggle]")];
    const [opener, closer] = burgers;
    const behind = document.querySelectorAll(".topbar, .page");
    const sync = () => {
      const open = small.matches ? root.classList.contains("nav-open") : !root.classList.contains("nav-collapsed");
      for (const el of behind) el.inert = small.matches && open;
      for (const b of burgers) {
        b.setAttribute("aria-expanded", String(open));
        b.setAttribute("aria-label", small.matches ? (open ? text.textClose : text.textOpen) : open ? text.textCollapse : text.textExpand);
      }
    };
    const setOpen = (open) => {
      root.classList.toggle("nav-open", open);
      sync();
      (open ? closer : opener).focus();
    };
    for (const b of burgers) {
      b.addEventListener("click", () => {
        if (small.matches) return setOpen(!root.classList.contains("nav-open"));
        save(root.classList.toggle("nav-collapsed") ? "collapsed" : "open");
        sync();
      });
    }
    document.querySelector(".scrim").addEventListener("click", () => setOpen(false));
    document.addEventListener("keydown", (e) => {
      // Escape closes the language menu first, if it is open.
      if (e.key === "Escape" && small.matches && root.classList.contains("nav-open") && !document.querySelector(":popover-open")) setOpen(false);
    });
    small.addEventListener("change", () => { root.classList.remove("nav-open"); sync(); });
    sync();
  });
})();

// Menus of a button (Actions, priority, language): opening one puts the focus on its current item or its first,
// the arrows move between items, Home and End go to the ends. Escape and the keys that open it are the browser's.
(() => {
  "use strict";
  const items = (menu) => [...menu.querySelectorAll(".account-item")].filter((i) => !i.disabled && i.offsetParent);
  document.addEventListener("toggle", (e) => {
    const menu = e.target;
    if (e.newState !== "open" || !menu.classList?.contains("rank-menu")) return;
    const list = items(menu);
    (list.find((i) => i.matches("[aria-current]")) ?? list[0])?.focus();
  }, true);
  document.addEventListener("keydown", (e) => {
    const menu = e.target.closest?.(".rank-menu:popover-open");
    if (!menu || !["ArrowDown", "ArrowUp", "Home", "End"].includes(e.key)) return;
    const list = items(menu), at = list.indexOf(e.target);
    if (!list.length || e.target.closest("select, input:not([type=checkbox], [type=radio])")) return;
    e.preventDefault();
    const next = { ArrowDown: at + 1, ArrowUp: at - 1, Home: 0, End: list.length - 1 }[e.key];
    list[(next + list.length) % list.length].focus();
  });
})();
