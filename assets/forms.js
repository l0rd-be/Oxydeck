// Small reactions of the forms. No inline handler in the pages: the Content-Security-Policy refuses them.
(() => {
  // On a narrow page, the speed limits of an instance unfold under their button.
  document.addEventListener("click", (e) => {
    const button = e.target.closest?.("#fold-limits");
    if (button) button.ariaExpanded = String(button.ariaExpanded !== "true");
  });

  // Long enough for the transitions of app.css to be seen.
  const SLIDE = 200;
  // A form marked data-quiet has nothing to show once saved: it is sent behind the page, which stays as it is, and no
  // icon blinks. Refused, it is sent again the plain way, to show what the server says. Any other form leaves at once.
  const quiet = async (form, button) => {
    if (!("quiet" in form.dataset)) return form.requestSubmit(button);
    const sent = await fetch(form.action, { method: "POST", body: new URLSearchParams(new FormData(form, button)) }).catch(() => null);
    if (!sent?.ok) return form.requestSubmit(button);
    form.ariaBusy = null;
    document.documentElement.classList.remove("picking");
  };
  const changed = {
    // data-kind on the form shows the fields of SABnzbd or of qBittorrent.
    kind: (field) => {
      const { address } = field.selectedOptions[0].dataset;
      field.form.dataset.kind = field.value;
      if (address) field.form.elements.url.placeholder = address;
    },
    theme: (field) => { document.documentElement.dataset.theme = field.value; },
    submit: (field) => { quiet(field.form); },
  };
  document.addEventListener("change", (e) => { changed[e.target.dataset?.change]?.(e.target); });

  // A choice sent by its button is seen first: its highlight travels to it from the one it replaces, then the form
  // leaves. Where the browser cannot draw that, the buttons fade and the form waits as long.
  document.addEventListener("click", (e) => {
    const choice = e.target.closest?.("button.choice[aria-pressed]");
    if (!choice || matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    e.preventDefault();
    if (choice.form.ariaBusy) return;
    choice.form.ariaBusy = "true";
    const pick = () => { for (const other of choice.form.querySelectorAll("button.choice")) other.ariaPressed = String(other === choice); };
    const send = () => quiet(choice.form, choice);
    if (!document.startViewTransition) { pick(); return setTimeout(send, SLIDE); }
    document.documentElement.classList.add("picking");
    document.startViewTransition(pick).finished.finally(send);
  });

  // The same for one choice among several that is sent without leaving the page: the highlight slides by itself, and
  // nothing waits for it.
  document.addEventListener("change", (e) => {
    const group = e.target.closest?.("[data-slide]");
    if (!group || e.target.type !== "radio") return;
    const from = group.querySelector("[data-was]") ?? [...group.querySelectorAll("input")].find((i) => i.defaultChecked);
    from?.removeAttribute("data-was");
    e.target.dataset.was = "";
    if (!from || matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const a = from.parentElement.getBoundingClientRect(), b = e.target.parentElement.getBoundingClientRect();
    const start = { left: `${a.left - b.left}px`, right: `${b.right - a.right}px`, top: `${a.top - b.top}px`, bottom: `${b.bottom - a.bottom}px` };
    // From the border box, which the layer covers, to its place in the style.
    for (const side in start) start[side] = `calc(${start[side]} - var(--bw))`;
    e.target.parentElement.animate([start, {}], { pseudoElement: "::before", duration: 220, easing: "cubic-bezier(.4, 0, .2, 1)" });
  });

  // The last search comes back with the page: this tab keeps its text and its filters, the server its results for a while.
  // Neither in the address nor in the history, and forgotten when signing out.
  const SEARCH = "oxydeck-search", bar = document.querySelector(".search-bar");
  const forget = () => { try { sessionStorage.removeItem(SEARCH); } catch { /* without memory */ } };
  for (const out of document.querySelectorAll("form[action='/logout']")) out.addEventListener("submit", forget);
  if (bar) {
    const found = document.getElementById("found"), fields = [...bar.querySelectorAll("[name]")];
    const ticks = (field) => ["checkbox", "radio"].includes(field.type);
    const keep = () => {
      const values = fields.filter((f) => !ticks(f) || f.checked).map((f) => [f.name, f.value]);
      const search = document.getElementById("found-search")?.value;
      try { sessionStorage.setItem(SEARCH, JSON.stringify({ account: bar.dataset.account, values, search })); } catch { /* without memory */ }
    };
    // Before the lists below write what is ticked.
    addEventListener("pageshow", (e) => {
      if (e.persisted) return;
      let last;
      try { last = JSON.parse(sessionStorage.getItem(SEARCH)); } catch { /* without memory */ }
      if (!last) return;
      // Another account signed in since.
      if (last.account !== bar.dataset.account) return forget();
      for (const field of fields) {
        const values = last.values.filter(([name]) => name === field.name).map(([, value]) => value);
        if (field.type === "radio") { if (values.includes(field.value)) { field.checked = true; field.dataset.was = ""; } }
        else if (ticks(field)) field.checked = values.includes(field.value);
        else if (field.tagName !== "SELECT" || [...field.options].some((o) => o.value === values[0])) field.value = values[0] ?? "";
      }
      if (!last.search) return;
      const number = Object.assign(document.createElement("input"), { type: "hidden", name: "search", id: "found-search", value: last.search });
      found.replaceChildren(number);
      // Gone back to, or loaded again: where it was. The browser tried too, before the results were there.
      if (last.top && performance.getEntriesByType("navigation")[0]?.type !== "navigate") {
        found.addEventListener("htmx:afterSettle", () => scrollTo({ top: last.top, behavior: "instant" }), { once: true });
      }
      // Once the lists below have put aside what does not fit the type.
      setTimeout(() => htmx.trigger(bar.querySelector(".narrow"), "change"));
    });
    for (const type of ["input", "change"]) bar.addEventListener(type, keep);
    addEventListener("pagehide", () => {
      try {
        const last = JSON.parse(sessionStorage.getItem(SEARCH));
        if (last) sessionStorage.setItem(SEARCH, JSON.stringify({ ...last, top: Math.round(scrollY) }));
      } catch { /* without memory */ }
    });
    // All but the order, which leaves nothing out.
    const reset = document.getElementById("reset-filters"), filters = fields.filter((f) => !["q", "sort"].includes(f.name));
    const ready = () => { reset.disabled = !filters.some((f) => (ticks(f) ? f.checked && f.value : f.value !== "0")); };
    bar.addEventListener("change", ready);
    addEventListener("pageshow", ready);
    reset.addEventListener("click", () => {
      for (const f of filters) if (ticks(f)) f.checked = !f.value; else f.value = "0";
      // The button turns off: the focus goes to the field, except where that opens a keyboard over the results.
      if (!matchMedia("(pointer: coarse)").matches) bar.elements.q.focus();
      // One is enough with the type, which has the lists written again.
      const all = filters.find((f) => f.type === "radio");
      for (const from of all ? [all] : bar.querySelectorAll(".rank-menu")) from.dispatchEvent(new Event("change", { bubbles: true }));
    });
    found.addEventListener("htmx:afterSwap", keep);
    // The text and its results, even those still awaited. The filters stay for the next search.
    document.getElementById("clear-search").addEventListener("click", () => {
      htmx.trigger(bar, "htmx:abort");
      for (const count of bar.querySelectorAll("[id^='found-']")) count.textContent = "";
      found.replaceChildren();
      bar.elements.q.value = "";
      bar.elements.q.focus();
      keep();
    });
  }

  // Categories and indexers of a search: what is ticked is written on the button that opens them. None is all of them.
  for (const id of ["topics", "sources"]) {
    const menu = document.getElementById(id);
    if (!menu) continue;
    const boxes = [...menu.querySelectorAll("[type=checkbox]")], untick = document.getElementById(`untick-${id}`);
    const shown = document.getElementById(`${id}-chosen`);
    const write = () => {
      const names = boxes.filter((box) => box.checked && !box.disabled).map((box) => box.parentElement.querySelector("[data-name]").textContent);
      shown.textContent = names.join(", ") || shown.dataset.none;
      shown.parentElement.title = names.length > 1 ? shown.textContent : "";
      untick.disabled = !names.length;
    };
    // Only the indexers that give the chosen type, if several do. The ticks of the others wait for their return.
    const fit = () => {
      const kind = menu.closest("form").querySelector("[name=kind]:checked")?.value;
      const gives = (box) => !kind || !box.dataset.kinds || box.dataset.kinds.split(" ").includes(kind);
      const several = boxes.filter(gives).length > 1;
      for (const box of boxes) box.disabled = !several || (box.parentElement.hidden = !gives(box));
      menu.parentElement.hidden = !several;
      write();
    };
    menu.addEventListener("change", write);
    // Before htmx, which sends what is ticked.
    document.addEventListener("change", (e) => { if (e.target.name === "kind") fit(); }, true);
    untick.addEventListener("click", () => {
      for (const box of boxes) box.checked = false;
      // The button turns off: the focus stays in the menu.
      boxes.find((box) => !box.disabled).focus();
      menu.dispatchEvent(new Event("change", { bubbles: true }));
    });
    // The browser may put back what was ticked.
    addEventListener("pageshow", fit);
  }

  // A section of the settings that one unfolds comes to the top. Once more when it has its full height: near the end of
  // the page, there was not enough below it yet.
  for (const title of document.querySelectorAll(".fold > summary")) {
    const fold = title.parentElement, panel = title.closest(".form-panel");
    title.addEventListener("click", () => fold.addEventListener("toggle", async () => {
      if (!fold.open) return;
      const behavior = matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth";
      panel.scrollIntoView({ behavior });
      await Promise.allSettled(fold.getAnimations({ subtree: true }).map((a) => a.finished));
      if (fold.open) panel.scrollIntoView({ behavior });
    }, { once: true }));
  }

  // The bar of the disk alerts follows its two fields as they are typed: red up to "critical", orange up to "warning".
  for (const zones of document.querySelectorAll(".zones")) {
    const draw = () => { for (const name of ["warning", "critical"]) zones.style.setProperty(`--${name}`, Number(zones.closest("form")[name].value) || 0); };
    zones.closest("form").addEventListener("input", draw);
    draw();
  }

  // The page comes back from the top: go down to what it has to say of the form just sent.
  document.querySelector(".form-panel > .alert, .form-panel > .notice")?.scrollIntoView({ block: "center" });

  // Signing in hashes the password, which takes a moment: the form shows it was sent, and is not sent twice.
  document.addEventListener("submit", (e) => {
    if (!e.target.closest(".login")) return;
    if (e.target.ariaBusy) e.preventDefault(); else e.target.ariaBusy = "true";
  });
  // Back from the next page, the form is free again.
  addEventListener("pageshow", () => {
    for (const form of document.querySelectorAll(".login [aria-busy], form[aria-busy]:has(button.choice)")) form.ariaBusy = null;
    document.documentElement.classList.remove("picking");
  });

  // An address to copy is selected whole.
  document.addEventListener("focusin", (e) => { if (e.target.matches?.("input[data-copy]")) e.target.select(); });

  // Priority of a download: its gauge shows what is chosen, on itself and on the button that opens it, and asks for it
  // once closed. The order of the queue does not move under the pointer.
  const aim = (gauge, to) => {
    const input = gauge.querySelector("input"), stops = [...gauge.querySelectorAll("[data-stop]")];
    input.value = to;
    const at = input.value - 1, name = gauge.querySelector("output");
    gauge.style.setProperty("--at", at);
    input.ariaValueText = name.textContent = stops[at].textContent;
    name.dataset.level = stops[at].dataset.stop;
    gauge.querySelectorAll(".track i").forEach((tick, i) => tick.toggleAttribute("data-on", i <= at));
    for (const end of gauge.querySelectorAll("[data-to]")) end.toggleAttribute("data-on", end.dataset.to === input.value);
    document.querySelectorAll(`[popovertarget="${gauge.id}"] [data-level]`).forEach((icon, i) => icon.toggleAttribute("data-on", i === at));
    return stops[at];
  };
  document.addEventListener("input", (e) => {
    const gauge = e.target.closest?.(".gauge");
    if (gauge) aim(gauge, e.target.value);
  });
  document.addEventListener("click", (e) => {
    const end = e.target.closest?.(".gauge [data-to]");
    if (end) aim(end.closest(".gauge"), end.dataset.to);
  });
  let rows = null;
  document.addEventListener("toggle", (e) => {
    const gauge = e.target;
    if (!gauge.classList?.contains("gauge")) return;
    const input = gauge.querySelector("input");
    if (e.newState === "open") return input.focus();
    if (input.value === input.defaultValue) return;
    rows = new Map();
    aim(gauge, input.value).click();
  }, true);
  // Its answer brings the new order: each row slides from where it was.
  const ranked = () => document.querySelectorAll("#queue tbody tr:has([id^='rank-'])");
  const key = (row) => row.querySelector("[id^='rank-']").id;
  document.addEventListener("htmx:beforeSwap", (e) => {
    if (rows && e.detail.requestConfig.verb === "post") for (const row of ranked()) rows.set(key(row), row.getBoundingClientRect().top);
  });
  document.addEventListener("htmx:afterSwap", () => {
    if (!rows?.size) return;
    const from = rows;
    rows = null;
    if (matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    for (const row of ranked()) {
      const by = from.get(key(row)) - row.getBoundingClientRect().top;
      if (by) row.animate([{ transform: `translateY(${by}px)` }, { transform: "none" }], { duration: 350, easing: "ease" });
    }
  });

  // Unless there is something to say, two answers are dropped: a refresh that would take away an open menu of the
  // queue, and one that comes late, for torrents that are no longer those shown.
  document.addEventListener("htmx:beforeSwap", (e) => {
    const queue = e.target;
    // The same for the list of tags open in the history.
    if (queue.id === "history" && e.detail.requestConfig.elt === queue && queue.querySelector(":popover-open")) e.detail.shouldSwap = false;
    if (queue.id !== "queue" || e.detail.serverResponse.includes("data-flash")) return;
    const { elt, parameters } = e.detail.requestConfig;
    const late = [...queue.querySelectorAll("[data-shown]")].some((now) => {
      // A search starts again from the first page.
      if (now.name === "page" && elt.id === "find-torrent") return false;
      return parameters[now.name] !== undefined && parameters[now.name] !== now.value;
    });
    if (late || (elt === queue && queue.querySelector(":popover-open"))) e.detail.shouldSwap = false;
  });

  // The field that finds a torrent opens from its magnifier, and closes once left empty. The block keeps its class when an
  // update replaces its content.
  document.addEventListener("click", (e) => {
    if (!e.target.closest?.("#open-find")) return;
    document.getElementById("queue").classList.add("finding");
    document.getElementById("find-torrent").focus();
  });
  document.addEventListener("focusin", (e) => { if (e.target.id === "find-torrent") document.getElementById("queue").classList.add("finding"); });
  document.addEventListener("focusout", (e) => {
    if (e.target.id !== "find-torrent") return;
    // An update takes the field away and gives the focus to the new one.
    setTimeout(() => {
      const field = document.getElementById("find-torrent");
      if (field && field !== document.activeElement && !field.value) document.getElementById("queue").classList.remove("finding");
    });
  });
  document.addEventListener("keydown", (e) => {
    if (e.target.id === "find-torrent" && e.key === "Escape" && !e.target.value) e.target.blur();
  });

  // What an update of the torrents would lose: how far their lists are scrolled, on a narrow page, and the filters left open
  // by a choice made in them.
  let kept;
  const paint = (el) => { const { backgroundColor, borderColor } = getComputedStyle(el); return { backgroundColor, borderColor }; };
  const filtersSeen = () => ({
    height: document.querySelector("#queue .queue-head").offsetHeight,
    drops: new Set([...document.querySelectorAll("#queue [data-in-force]")].map((a) => a.dataset.inForce)),
    options: new Map([...document.querySelectorAll("#menu-filters .option")].map((a) => [a.title + a.parentElement.getAttribute("aria-labelledby"), paint(a)])),
  });
  // A choice changes color, joins those in force under the title, and the table makes room for them: from what was there
  // before the answer replaced it.
  const slideFilters = (from) => {
    if (matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const how = { duration: 200, easing: "cubic-bezier(.4, 0, .2, 1)" };
    const head = document.querySelector("#queue .queue-head"), height = head.offsetHeight;
    if (height !== from.height) {
      const still = { overflowY: "clip", alignContent: "start" };
      head.animate([{ height: `${from.height}px`, ...still }, { height: `${height}px`, ...still }], how);
    }
    for (const a of document.querySelectorAll("#queue [data-in-force]"))
      if (!from.drops.has(a.dataset.inForce)) a.animate([{ opacity: 0, scale: 0.8 }, { opacity: 1, scale: 1 }], how);
    for (const a of document.querySelectorAll("#menu-filters .option")) {
      const was = from.options.get(a.title + a.parentElement.getAttribute("aria-labelledby")), now = paint(a);
      if (was && was.borderColor !== now.borderColor) a.animate([was, now], how);
    }
  };
  const lists = () => document.querySelector("#queue .queue-filters");
  // A shorter list makes a shorter page, which the browser scrolls up: what was clicked, and the menu of the filters, would
  // move away. The page keeps the height it needs to stay where it is, and gives it back as it is scrolled up.
  let room = 0;
  const keepRoom = (height) => { room = height; document.body.style.minHeight = `${height}px`; };
  addEventListener("scroll", () => { if (scrollY + innerHeight < room) keepRoom(scrollY + innerHeight); }, { passive: true });
  document.addEventListener("htmx:beforeSwap", (e) => {
    if (e.target.id !== "queue") return;
    keepRoom(scrollY + innerHeight);
    const menu = e.detail.requestConfig.elt.closest?.("#menu-filters:popover-open");
    // A refresh by itself moves nothing.
    const asked = e.detail.requestConfig.elt !== e.target;
    kept = { left: lists()?.scrollLeft, menu: menu && { top: menu.scrollTop, focus: document.activeElement?.id }, seen: asked && filtersSeen() };
  });
  document.addEventListener("htmx:afterSwap", () => {
    if (!kept) return;
    const { left, menu, seen } = kept, now = document.getElementById("menu-filters");
    kept = null;
    if (left && lists()) lists().scrollLeft = left;
    if (menu && now) {
      // Not in its style, which htmx puts back as it was in the answer: the menu would then open once more.
      now.dataset.reopened = "";
      now.showPopover({ source: document.getElementById("filter-by") });
      now.scrollTop = menu.top;
      now.addEventListener("toggle", (e) => { if (e.newState === "closed") delete now.dataset.reopened; });
    }
    if (seen && document.querySelector("#queue .queue-head")) slideFilters(seen);
    if (!menu || !now) return;
    if (menu.focus) document.getElementById(menu.focus)?.focus({ preventScroll: true });
  });

  // The mark of the chosen list slides, as in the other pills. It leaves at the click, without waiting for the answer. It
  // is moved and stretched from where it was: the browser does that by itself, even while the page is busy.
  const GLIDE = 220;
  const marks = (pills) => {
    const mark = getComputedStyle(pills, "::before");
    return { left: parseFloat(mark.left), width: parseFloat(mark.width) };
  };
  const slide = (pills, from) => {
    const to = marks(pills);
    // Not a number where the browser cannot anchor the mark: there, it only changes place.
    if (!(Math.abs(from.left - to.left) + Math.abs(from.width - to.width) > 0.5) || matchMedia("(prefers-reduced-motion: reduce)").matches || document.documentElement.classList.contains("calm")) return false;
    const start = `translateX(${from.left - to.left}px) scaleX(${from.width / to.width})`;
    pills.animate({ transform: [start, "none"] }, { duration: GLIDE, easing: "cubic-bezier(.4, 0, .2, 1)", pseudoElement: "::before" });
    return true;
  };
  // The time range: its buttons answer before the next image.
  document.addEventListener("click", (e) => {
    const pills = e.target.closest?.(".pills button")?.parentElement;
    if (!pills) return;
    const from = marks(pills);
    requestAnimationFrame(() => slide(pills, from));
  }, true);
  // Putting the new list in place stops everything for a moment, longer on a phone: that waits for the end of the slide.
  let still = 0;
  document.addEventListener("htmx:beforeRequest", (e) => {
    const chosen = e.detail.elt.closest(".queue-filters a");
    if (!chosen) return;
    const from = marks(lists());
    // As the page is written: with a value.
    for (const a of lists().children) if (a === chosen) a.setAttribute("aria-current", "true"); else a.removeAttribute("aria-current");
    if (slide(lists(), from)) still = performance.now() + GLIDE;
  });
  document.addEventListener("htmx:beforeSwap", (e) => {
    const left = Math.ceil(still - performance.now());
    if (e.target.id === "queue" && e.detail.shouldSwap && left > 0) e.detail.swapOverride = `innerHTML swap:${left}ms settle:0ms`;
  });

  // The rows of two pages are not as high: the page is scrolled by the difference, and the buttons stay under the finger.
  let turned;
  const pager = () => document.querySelector(turned.list)?.querySelector(".pager");
  document.addEventListener("htmx:beforeSwap", (e) => {
    const old = e.detail.requestConfig.elt.closest?.(".pager");
    turned = old && { list: old.closest("#queue") ? "#queue" : "#history", top: old.getBoundingClientRect().top };
  });
  const stay = () => {
    const now = turned && pager();
    if (now) scrollBy({ top: now.getBoundingClientRect().top - turned.top, behavior: "instant" });
  };
  document.addEventListener("htmx:afterSwap", stay);
  document.addEventListener("htmx:afterSettle", () => {
    stay();
    // The last page turns off the button that led to it: the keyboard goes on from the other one.
    if (turned && document.activeElement === document.body) pager()?.querySelector("[hx-get]")?.focus({ preventScroll: true });
    turned = null;
  });

  // A refresh leaves the page where it is. Firefox on an iPhone, which has its own way with the scroll, has been seen going
  // back up at each of them: a jump straight to the top just after one, when nobody touches the page, is undone. Any other
  // move is left alone: a screen reader, a search in the page or the browser itself may be behind it.
  let rest, moved = 0;
  const free = () => { rest = null; };
  for (const act of ["touchstart", "touchmove", "wheel", "pointerdown", "keydown"]) addEventListener(act, free, { passive: true, capture: true });
  document.addEventListener("htmx:beforeSwap", (e) => {
    // By itself, and not in the middle of a scroll.
    const now = performance.now();
    rest = e.detail.requestConfig.elt === e.target && scrollY > 200 && now - moved > 200 ? { top: scrollY, until: now + 800 } : null;
  });
  addEventListener("scroll", () => {
    moved = performance.now();
    if (!rest || Math.abs(scrollY - rest.top) < 2) return;
    if (moved < rest.until && scrollY < 100) scrollTo({ top: rest.top, behavior: "instant" });
    else free();
  }, { passive: true });

  // On a narrow page, the torrents unfold under their title. The block keeps its class when an update replaces its
  // content, the button does not.
  const folded = () => {
    const button = document.getElementById("fold-queue");
    if (button) button.ariaExpanded = String(button.closest(".foldable").classList.contains("unfolded"));
  };
  document.addEventListener("click", (e) => {
    const button = e.target.closest?.("#fold-queue");
    if (!button) return;
    button.closest(".foldable").classList.toggle("unfolded");
    folded();
  });
  document.addEventListener("htmx:afterSwap", folded);

  // A finger has no pointer to leave over a sign: a tap shows its bubble, a tap elsewhere or on it again hides it. The
  // focus holds it, which a refresh gives back. A sign that is a link is followed by the second tap only.
  const SIGN = "span.why, a.why";
  let first;
  document.addEventListener("pointerup", (e) => {
    first = null;
    if (e.pointerType === "mouse") return;
    const sign = e.target.closest?.(SIGN), open = document.activeElement?.closest(SIGN);
    if (sign && sign === open && sign.href) return;
    open?.blur();
    if (!sign || sign === open) return;
    first = sign;
    setTimeout(() => sign.focus({ preventScroll: true }));
  });
  // The click that follows the tap would take the focus again.
  document.addEventListener("mousedown", (e) => { if (e.target.closest?.("span.why") || (first && first.contains(e.target))) e.preventDefault(); });
  document.addEventListener("click", (e) => {
    const link = e.target.closest?.("a.why");
    // From the keyboard, or read out: followed at once.
    if (!link || !e.detail) return;
    if (link === first) e.preventDefault();
    else link.blur();
    first = null;
  });

  // The bell of the warnings rings once when the pointer or the keyboard reaches it. A refresh replaces it under a still
  // pointer: the new one does not ring again, and ends what the old one had begun.
  let rung;
  const RING = 900;
  const ring = (bell) => {
    const since = performance.now() - rung.at;
    if (since >= RING) return;
    bell.dataset.ringing = "";
    for (const a of bell.getAnimations({ subtree: true })) if (["ring", "clap"].includes(a.animationName)) a.currentTime = since;
  };
  const reach = (e) => {
    const bell = e.target.closest?.("[data-bell]");
    if (!bell) { if (e.type === "pointerover") rung = null; return; }
    if (rung?.id === bell.dataset.bell) return;
    rung = { id: bell.dataset.bell, at: performance.now() };
    ring(bell);
  };
  document.addEventListener("pointerover", reach);
  document.addEventListener("focusin", (e) => { if (e.target.matches(":focus-visible")) reach(e); });
  for (const left of ["focusout", "pointerout"]) document.addEventListener(left, (e) => { if (!e.relatedTarget && e.target.isConnected) rung = null; });
  document.addEventListener("animationend", (e) => { if (e.animationName === "ring") delete e.target.closest("[data-bell]").dataset.ringing; });
  document.addEventListener("htmx:afterSwap", () => {
    const bell = rung && document.querySelector(`[data-bell="${rung.id}"]:not([data-ringing])`);
    if (bell) ring(bell);
  });
})();
