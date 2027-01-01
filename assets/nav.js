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

  // ---- Instances of the menu ----
  // The class is on the page, not on the list: the refresh of the dashboard brings another list.
  const FOLD = "oxydeck-instances", FOLDED = "instances-folded";
  try { root.classList.toggle(FOLDED, localStorage.getItem(FOLD) === "folded"); } catch { /* without memory */ }
  const told = () => document.getElementById("fold-instances")?.setAttribute("aria-expanded", String(!root.classList.contains(FOLDED)));
  document.addEventListener("click", (e) => {
    if (!e.target.closest?.("#fold-instances")) return;
    const folded = root.classList.toggle(FOLDED);
    try { localStorage.setItem(FOLD, folded ? "folded" : "open"); } catch { /* without memory */ }
    told();
  });
  document.addEventListener("DOMContentLoaded", told);
  document.addEventListener("htmx:oobAfterSwap", told);

  // ---- Theme ----
  // The page comes with the theme of the account. One made before the last change (fetched ahead by the browser, or
  // found again with Back) has the old one: the last choice is kept here, with the time the server saved it.
  const THEME = "oxydeck-theme";
  const chosen = () => { try { return JSON.parse(localStorage.getItem(THEME)) ?? {}; } catch { return {}; } };
  const keep = (choice) => { try { localStorage.setItem(THEME, JSON.stringify(choice)); } catch { /* without memory */ } };
  const show = (theme) => {
    root.dataset.theme = theme;
    for (const radio of document.getElementsByName("theme")) radio.checked = radio.value === theme;
  };
  // One request at a time, always for the last choice: sent together, the older one could be saved last.
  let sending = false;
  const send = async (theme) => {
    // Not confirmed yet: the next page, if it comes first, shows it and sends it again.
    keep({ theme, until: Date.now() + 10000 });
    if (sending) return;
    sending = true;
    let said = "", ok = false;
    try {
      const r = await fetch("/account/look", { method: "POST", body: new URLSearchParams({ theme }), headers: { "HX-Request": "true" }, keepalive: true });
      if (r.status === 401) return location.reload();
      const at = Number(r.headers.get("x-at"));
      ok = at > 0;
      if (ok && chosen().theme === theme) keep({ theme, at });
      said = r.status < 500 ? await r.text() : text.textFailed;
    } catch {
      said = text.textDown;
    } finally {
      sending = false;
    }
    const last = chosen();
    if (last.theme !== theme && last.until) return send(last.theme);
    if (ok) return;
    keep({});
    const box = document.getElementById("messages");
    // The server answers with its message ready to show; the texts of the page are plain.
    if (box && said.startsWith("<")) box.innerHTML = said;
    else box?.replaceChildren(Object.assign(document.createElement("p"), { className: "result alert", role: "alert", textContent: said }));
  };
  const catchUp = () => {
    const { theme, at, until } = chosen();
    // Only the pages of an account say when they were made.
    if (!theme || !text.at) return;
    if (at > Number(text.at)) return show(theme);
    if (until > Date.now()) { show(theme); send(theme); }
  };
  catchUp();
  addEventListener("pageshow", (e) => { if (e.persisted) catchUp(); });
  // "The slash", by TheUncoder: the new theme is cut into the page along a diagonal, from the corner of the button.
  // At once where the browser has no such transition, or for those who prefer less motion.
  const SLASH = 900;
  const eased = (t) => (t < 0.5 ? 4 * t ** 3 : 1 - (2 - 2 * t) ** 3 / 2);
  const cut = Array.from({ length: 49 }, (_, i) => ({ "--p1": `${eased(i / 48) * 101}%`, offset: i / 48 }));
  let slash;
  const play = (apply) => {
    if (!document.startViewTransition || matchMedia("(prefers-reduced-motion: reduce)").matches) return apply();
    root.classList.add("vt-slash");
    const run = slash = document.startViewTransition(apply);
    run.ready.then(() => root.animate(cut, { duration: SLASH, easing: "linear", fill: "both", pseudoElement: "::view-transition-new(root)" }), () => {});
    const done = () => { if (slash === run) { slash = null; root.classList.remove("vt-slash"); } };
    run.finished.then(done, done);
  };
  // While the page is being cut, nothing in it takes a click: the cut ends at once, and the click goes where it was meant.
  document.addEventListener("click", (e) => {
    if (!slash || !e.isTrusted || !e.detail) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    const aim = () => document.elementFromPoint(e.clientX, e.clientY)?.closest("a, button, input, select, textarea, label, summary");
    slash.finished.finally(() => { const to = aim(); to?.focus(); to?.click(); });
    slash.skipTransition();
  }, true);

  // Heard from the first moment, not once every script is there: a click made before was lost.
  document.addEventListener("click", (e) => {
    if (!e.target.closest?.("[data-theme-toggle]")) return;
    let shown = root.dataset.theme;
    if (shown === "system") shown = matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
    const theme = shown === "dark" ? "light" : "dark";
    play(() => show(theme));
    send(theme);
  });
  // Chosen in the preferences, whose form sends it.
  document.addEventListener("htmx:afterRequest", ({ detail }) => {
    const at = Number(detail.xhr.getResponseHeader("x-at")), { theme } = detail.requestConfig.parameters;
    if (at && theme) keep({ theme, at });
  });

  // Page transitions (app.css). Loading the page already open, a form sent or the logo on the dashboard, is not a
  // change of page: nothing moves.
  addEventListener("pagereveal", (e) => {
    const from = window.navigation?.activation?.from?.url;
    if (!e.viewTransition || !from || new URL(from).pathname !== location.pathname) return;
    // Skipping rejects its promise, which nobody waits for: without this, an error in the console at each form sent.
    e.viewTransition.ready.catch(() => {});
    e.viewTransition.skipTransition();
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
      $("[popovertarget] .swatch").style.setProperty("--pick", colour);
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
    // The script ran before the body was there: only now can the choice of the preferences follow.
    for (const radio of document.getElementsByName("theme")) radio.checked = radio.value === root.dataset.theme;

    // Only on the page of the preferences.
    const colours = document.querySelector("[data-colours]");
    if (colours) colourPicker(colours);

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
  const items = (menu) => [...menu.querySelectorAll(".account-item, .option, :is(#topics, #sources) input")].filter((i) => !i.disabled && i.offsetParent);
  document.addEventListener("toggle", (e) => {
    const menu = e.target;
    if (e.newState !== "open" || !menu.classList?.contains("rank-menu") || menu.contains(document.activeElement)) return;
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

// A button gives a little under the finger or the pointer. Not for those who prefer less motion, nor where it would cost
// too much: a slow network, a small device, or one seen to miss its images. The class `calm` of the page says so.
(() => {
  "use strict";
  const KEY = "oxydeck-calm", PRESS = 220, root = document.documentElement;
  const calm = (why) => {
    root.classList.add("calm");
    try { if (why) sessionStorage.setItem(KEY, why); } catch { /* without memory */ }
  };
  const less = matchMedia("(prefers-reduced-motion: reduce)");
  // What the browser tells: Safari keeps the network and the memory to itself.
  const { connection: net, deviceMemory: memory = 8, hardwareConcurrency: cores = 8 } = navigator;
  const slowNet = () => net?.saveData || /2g|3g/.test(net?.effectiveType ?? "");
  let seen;
  try { seen = sessionStorage.getItem(KEY); } catch { /* without memory */ }
  if (seen || memory <= 2 || cores <= 2 || slowNet()) calm();
  net?.addEventListener?.("change", () => { if (slowNet()) calm(); });
  // The time the page itself took to answer, which every browser gives.
  addEventListener("load", () => {
    const page = performance.getEntriesByType("navigation")[0];
    if (page && page.responseStart - page.requestStart > 1000) calm();
  });

  // Under 20 images a second, three times in a row: off until the tab is closed.
  let poor = 0;
  const watch = () => {
    const end = performance.now() + PRESS;
    let images = 0;
    const count = (now) => {
      images++;
      if (now < end) return requestAnimationFrame(count);
      poor = images < 5 ? poor + 1 : 0;
      if (poor === 3) calm("images");
    };
    requestAnimationFrame(count);
  };
  const press = (e) => {
    const button = e.target.closest?.(".btn, .icon-btn, .burger");
    if (!button || button.matches(":disabled, [aria-busy=true] *") || less.matches || root.classList.contains("calm")) return;
    button.animate({ scale: [1, 0.95, 1], offset: [0, 0.35, 1] }, { duration: PRESS, easing: "ease-out" });
    watch();
  };
  document.addEventListener("pointerdown", (e) => { if (!e.button) press(e); });
  // From the keyboard.
  document.addEventListener("click", (e) => { if (e.isTrusted && !e.detail) press(e); }, true);
})();
