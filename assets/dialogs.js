// Oxydeck — adding by link or file, deletion, retrying a failure, and accounts.
// Buttons carry their target; the server answers with a message, 200 if done.
(() => {
  "use strict";
  // Translated by the page: data-text-* attributes of <html>.
  const text = document.documentElement.dataset;
  const $ = (id) => document.getElementById(id);

  // A message at the bottom right: a circled check, or a circled cross for a failure. It slides out after 6 s.
  const sprite = document.querySelector('use[href*="icons.svg"]')?.getAttribute("href").split("#")[0];
  let timer;
  const say = (text, failed) => {
    const p = document.createElement("p");
    p.className = failed ? "alert" : "notice";
    p.setAttribute("role", failed ? "alert" : "status");
    const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    svg.setAttribute("class", "i");
    svg.setAttribute("aria-hidden", "true");
    const use = document.createElementNS("http://www.w3.org/2000/svg", "use");
    use.setAttribute("href", `${sprite}#${failed ? "circle-x" : "circle-check"}`);
    svg.append(use);
    const span = document.createElement("span");
    span.textContent = text;
    p.append(svg, span);
    $("messages").replaceChildren(p);
    clearTimeout(timer);
    timer = setTimeout(() => {
      p.classList.add("leaving");
      // Removed after its 250 ms exit, even where the animation does not run (tab in the background).
      setTimeout(() => p.remove(), 300);
    }, 6000);
  };

  // Session expired, or page now forbidden: the server redirects elsewhere, so we follow.
  // X-Dialog: the server answers with a message, or with a form without the page around it.
  const ask = async (url, options) => {
    try {
      const r = await fetch(url, { ...options, headers: { "X-Dialog": "1" } });
      if (r.redirected) { location.assign(r.url); return new Promise(() => {}); }
      return { ok: r.ok, text: r.status < 500 ? await r.text() : text.textFailed };
    } catch {
      return { ok: false, text: text.textDown };
    }
  };
  const send = (url, fields) => ask(url, { method: "POST", body: new URLSearchParams(fields) });

  const refresh = () => {
    // Its own address carries the page and the search.
    const ended = $("history");
    if (ended) htmx.ajax("GET", ended.getAttribute("hx-get"), { source: ended, target: ended, swap: "outerHTML" });
    if ($("users")) return htmx.ajax("GET", "/users", { source: "#users", target: "#users", select: "#users", swap: "outerHTML" });
    // The results of a search: nothing of them changes.
    if (!$("queue") && !$("fleet")) return;
    const [target, select, swap] = $("queue") ? ["#queue", "#queue > *", "innerHTML settle:0ms"] : ["#fleet", "#fleet", "outerHTML"];
    return htmx.ajax("GET", location.pathname, { source: target, target, select, swap });
  };

  const refreshStats = (stats) => htmx.ajax("GET", stats.getAttribute("hx-get"), { source: stats, target: stats, swap: "innerHTML" });

  // Dialog: `url` gives the address at send time. It does not close while sending, and stays open on failure.
  // `submit` replaces the plain sending of the form; it returns the same answer, without text if the page already shows why.
  // Its content may come from the server at each opening: its parts are looked up when needed.
  const modal = (dialog, url, submit) => {
    const form = () => dialog.querySelector("form");
    let busy = false, opener, outside = false;
    const show = (text) => {
      const error = dialog.querySelector("[data-error]");
      error.textContent = text;
      error.hidden = !text;
    };
    // The button may have been replaced meanwhile by a refresh: we find it again by its ID.
    const back = () => {
      let button = $(opener) ?? document.querySelector("main h1");
      // In a menu closed since: the button of the menu.
      const menu = button.closest("[popover]");
      if (menu && !button.checkVisibility()) button = document.querySelector(`[popovertarget="${menu.id}"]`) ?? button;
      if (button.tagName === "H1") button.tabIndex = -1;
      button.focus();
    };
    const close = () => { if (!busy) dialog.close(); };
    dialog.addEventListener("cancel", (e) => { if (busy) e.preventDefault(); });
    // A click on the backdrop closes it, unless it began inside, as a selection that slipped out does.
    const off = ({ clientX: x, clientY: y }) => {
      const r = dialog.getBoundingClientRect();
      return x < r.left || x > r.right || y < r.top || y > r.bottom;
    };
    dialog.addEventListener("pointerdown", (e) => { outside = e.target === dialog && off(e); });
    dialog.addEventListener("click", (e) => {
      if (e.target.closest("[data-close]") || (outside && e.target === dialog && off(e))) close();
      outside = false;
    });
    // A link often contains a key: it does not stay in the closed form.
    dialog.addEventListener("close", () => { form()?.reset(); back(); });
    dialog.addEventListener("submit", async (e) => {
      const form = e.target;
      e.preventDefault();
      if (busy) return;
      busy = true;
      show("");
      form.setAttribute("aria-busy", "true");
      const { ok, text } = await (submit?.() ?? send(url(form), new FormData(form)));
      busy = false;
      form.removeAttribute("aria-busy");
      if (!ok) {
        for (const secret of form.querySelectorAll("[type=password]:not([data-keep])")) secret.value = "";
        return show(text);
      }
      dialog.close();
      form.reset();
      // An instance added, changed or deleted also shows in the menu, the totals and the buttons: the whole page again.
      if (dialog.id.startsWith("instance-")) return location.reload();
      // Unfolded, and with "Search" in the menu or no longer.
      if (dialog.id.startsWith("source-")) {
        history.replaceState(null, "", "/settings?open=indexers#indexers");
        return location.reload();
      }
      say(text);
      const stats = ["warnings-dialog", "alt-limits-dialog"].includes(dialog.id) && document.querySelector(".stats");
      await (stats ? refreshStats(stats) : refresh());
      back();
    });
    // `data-warning`: what the server already has to say about the form it sent.
    return {
      get form() { return form(); },
      show,
      isBusy: () => busy,
      open(id) { opener = id; show(form().dataset.warning ?? ""); dialog.showModal(); },
    };
  };

  // The eye of a password shows it or hides it; a form emptied or closed hides it again.
  const reveal = (eye, on) => {
    eye.setAttribute("aria-pressed", on);
    $(eye.dataset.reveal).type = on ? "text" : "password";
  };
  document.addEventListener("click", (e) => {
    const eye = e.target.closest?.("[data-reveal]");
    if (eye) reveal(eye, eye.getAttribute("aria-pressed") !== "true");
  });
  document.addEventListener("reset", (e) => { for (const eye of e.target.querySelectorAll("[data-reveal]")) reveal(eye, false); });

  const addDialog = $("add-dialog") && (() => {
    const picked = [];
    const box = modal($("add-dialog"), (form) => `/instances/${form.instance.value}/add`, () => picked.length ? sendFiles() : undefined);
    const { instance, link, category, password } = box.form;
    const targets = [...instance.options], none = category.options[0];
    const titles = [...box.form.querySelectorAll("h2")];
    let kind, asked = 0;

    const part = (name) => box.form.querySelector(`[data-${name}]`);
    const drop = part("drop"), input = drop.querySelector("input"), list = part("files");
    const rules = () => drop.querySelector(`[data-kind="${kind}"]`).dataset;
    // A link or files, never both: the link field is closed as soon as a file is there.
    const sync = () => {
      list.hidden = !picked.length;
      link.disabled = !!picked.length;
      link.required = !picked.length;
    };
    const drops = (item) => {
      picked.splice(picked.indexOf(item), 1);
      item.row.remove();
      sync();
    };
    const clear = () => { for (const item of [...picked]) drops(item); };
    const take = (files) => {
      if (box.isBusy() || !files.length) return;
      if (link.value.trim()) return box.show(drop.dataset.both);
      box.show("");
      const { extensions, size: max, wrong, tooBig } = rules();
      for (const file of files) {
        if (picked.some((p) => !p.sent && p.file.name === file.name && p.file.size === file.size)) continue;
        if (picked.length >= drop.dataset.max) { box.show(drop.dataset.tooMany); break; }
        const row = part("file").content.firstElementChild.cloneNode(true);
        const remove = row.querySelector("[data-remove]");
        const item = { file, row, sent: false };
        item.refused = !extensions.split(" ").some((e) => file.name.toLowerCase().endsWith(e)) ? wrong : file.size > max ? tooBig : "";
        row.querySelector("[data-name]").textContent = file.name;
        remove.setAttribute("aria-label", remove.dataset.remove.replace("{0}", file.name));
        remove.addEventListener("click", () => { if (!box.isBusy()) { drops(item); input.focus(); } });
        note(item, item.refused || window.oxydeck.bytes(file.size), !!item.refused);
        list.append(row);
        picked.push(item);
      }
      sync();
    };
    const note = ({ row }, text, bad) => {
      const line = row.querySelector("[data-note]");
      line.textContent = text;
      line.classList.toggle("bad", bad);
    };
    // One request per file, in order. What was accepted is marked and never sent again.
    const sendFiles = async () => {
      const url = `/instances/${instance.value}/add-file`;
      const waiting = picked.filter((p) => !p.sent && !p.refused);
      let last = { ok: true, text: "" };
      for (const item of waiting) {
        const form = new FormData();
        form.append("category", category.value);
        if (!password.disabled) form.append("password", password.value);
        form.append("sent", picked.filter((p) => p.sent).length);
        if (item !== waiting.at(-1)) form.append("more", "1");
        form.append("file", item.file);
        item.row.setAttribute("aria-busy", "true");
        const { ok, text } = await ask(url, { method: "POST", body: form });
        item.row.removeAttribute("aria-busy");
        item.sent = ok;
        item.row.querySelector("[data-sent]").toggleAttribute("hidden", !ok);
        note(item, ok ? window.oxydeck.bytes(item.file.size) : text, !ok);
        if (ok) last = { ok, text };
      }
      if (picked.every((p) => p.sent)) return last;
      if (last.text) refresh();
      return { ok: false, text: "" };
    };
    input.addEventListener("change", () => { take([...input.files]); input.value = ""; });
    const over = (e, on) => { if (e.dataTransfer?.types.includes("Files")) drop.classList.toggle("over", on); };
    drop.addEventListener("dragover", (e) => over(e, true));
    drop.addEventListener("dragleave", (e) => over(e, false));
    drop.addEventListener("drop", (e) => { over(e, false); take([...e.dataTransfer.files]); });
    box.form.addEventListener("reset", clear);
    const loadCategories = async () => {
      const turn = ++asked;
      category.replaceChildren(none);
      const { ok, text } = await ask(`/instances/${instance.value}/categories`);
      if (turn !== asked) return;
      if (!ok) return box.show(text);
      category.append(...JSON.parse(text).map((name) => new Option(name, name)));
    };
    const setKind = (wanted) => {
      kind = wanted;
      for (const h of titles) { h.hidden = h.dataset.kind !== kind; h.id = h.hidden ? "" : "add-title"; }
      instance.replaceChildren(...targets.filter((o) => o.dataset.kind === kind));
      instance.selectedIndex = 0;
      for (const span of drop.querySelectorAll("[data-kind]")) span.hidden = span.dataset.kind !== kind;
      // On a phone, an extension its system does not know would grey out every file.
      if (matchMedia("(pointer: fine)").matches) input.accept = rules().extensions.split(" ").join(",");
      // qBittorrent unpacks nothing.
      part("archive").hidden = password.disabled = kind !== "sabnzbd";
      link.placeholder = kind === "qbittorrent" ? "magnet: / https://" : "https://";
      loadCategories();
    };
    instance.addEventListener("change", () => { box.show(""); loadCategories(); });
    // A magnet link only goes to qBittorrent.
    link.addEventListener("input", () => {
      if (kind === "sabnzbd" && /^\s*magnet:/i.test(link.value) && targets.some((o) => o.dataset.kind === "qbittorrent")) setKind("qbittorrent");
    });
    return (wanted) => { box.open("add-btn"); setKind(wanted); };
  })();

  const removal = (id, url, submit) => {
    const box = modal($(id), url, submit);
    const part = (name) => box.form.querySelector(`[data-${name}]`);
    const warn = () => { part("warning").hidden = !box.form.data.checked; };
    box.form.data.addEventListener("change", warn);
    return { ...box, part, reset() { box.form.reset(); warn(); } };
  };

  const deleteDialog = $("delete-dialog") && (() => {
    let url;
    const { form, part, reset, open } = removal("delete-dialog", () => url);
    return (button) => {
      url = button.dataset.url;
      reset();
      form.item.value = button.dataset.delete;
      part("name").textContent = button.dataset.name;
      part("instance").textContent = button.dataset.instance;
      open(button.id);
    };
  })();

  // About one download, which its button names: `key` is the attribute that holds its identifier.
  const itemDialog = (key) => $(`${key}-dialog`) && (() => {
    let url;
    const box = modal($(`${key}-dialog`), () => url);
    return (button) => {
      url = button.dataset.url;
      box.form.reset();
      box.form.item.value = button.dataset[key];
      for (const line of box.form.querySelectorAll("[data-name], [data-instance]")) line.textContent = button.dataset["name" in line.dataset ? "name" : "instance"];
      box.open(button.id);
    };
  })();
  const recheckDialog = itemDialog("recheck"), unlockDialog = itemDialog("unlock");

  // Only what the queue holds at opening time is deleted: Sonarr or Radarr may add to it meanwhile.
  const clearDialog = $("clear-dialog") && (() => {
    let url;
    const { form, part, reset, open } = removal("clear-dialog", null, async () => {
      const answer = await send(`${url}/clear`, new FormData(form));
      if (!answer.ok) refresh();
      return answer;
    });
    return async (button) => {
      url = button.dataset.clear;
      button.disabled = true;
      const { ok, text } = await ask(`${url}/ids`);
      button.disabled = false;
      if (!ok) return say(text, true);
      const { ids, count } = JSON.parse(text);
      if (!ids.length) return refresh();
      reset();
      form.items.value = ids.join(",");
      part("count").textContent = count;
      open(button.id);
    };
  })();

  // The ticked rows of the queue. Only those on the page: what is no longer shown is no longer picked, so that nothing
  // out of sight gets deleted.
  const picked = new Set();
  const ticks = () => [...document.querySelectorAll("#queue [data-pick]")];
  const showPicked = () => {
    const rows = ticks(), all = $("pick-all"), button = $("delete-picked");
    const there = new Set(rows.map((row) => row.dataset.pick));
    for (const id of picked) if (!there.has(id)) picked.delete(id);
    if (!all) return;
    for (const row of rows) row.checked = picked.has(row.dataset.pick);
    all.checked = rows.length > 0 && picked.size === rows.length;
    all.indeterminate = picked.size > 0 && !all.checked;
    button.hidden = !picked.size;
    button.querySelector("[data-picked-count]").textContent = picked.size;
    const count = document.querySelector("#queue .picked-count");
    count.textContent = count.dataset.count.replace("{0}", picked.size);
  };
  // Shift and a click take every row from the last one ticked. By its id: a refresh replaces the rows.
  let from, range = false;
  document.addEventListener("mousedown", (e) => { if (e.shiftKey && e.target.closest?.("#queue .pick")) e.preventDefault(); });
  document.addEventListener("click", (e) => {
    if (e.target.dataset?.pick) range = e.shiftKey;
  }, true);
  const between = (target) => {
    const rows = ticks(), start = rows.findIndex((row) => row.dataset.pick === from), end = rows.indexOf(target);
    from = target.dataset.pick;
    if (!range || start < 0) return [target];
    return rows.slice(Math.min(start, end), Math.max(start, end) + 1);
  };
  document.addEventListener("change", ({ target }) => {
    if (target.id === "pick-all") for (const row of ticks()) picked[target.checked ? "add" : "delete"](row.dataset.pick);
    else if (target.dataset.pick) for (const row of between(target)) picked[target.checked ? "add" : "delete"](row.dataset.pick);
    else return;
    showPicked();
  });
  document.addEventListener("click", (e) => {
    if (!e.target.closest?.("#unpick")) return;
    picked.clear();
    showPicked();
    $("pick-all").focus();
  });
  document.addEventListener("htmx:afterSwap", showPicked);
  // Back to this page, the browser may tick again what was: the script knows nothing of it.
  addEventListener("pageshow", showPicked);

  const pickedDialog = $("picked-dialog") && (() => {
    let url;
    const { form, part, reset, open } = removal("picked-dialog", null, async () => {
      const answer = await send(url, new FormData(form));
      if (!answer.ok) refresh();
      return answer;
    });
    return (button) => {
      url = button.dataset.picked;
      const rows = ticks().filter((row) => picked.has(row.dataset.pick));
      reset();
      form.items.value = rows.map((row) => row.dataset.pick).join(",");
      part("count").textContent = part("count").dataset.count.replace("{0}", rows.length);
      part("names").replaceChildren(...rows.map((row) => {
        const name = document.createElement("li");
        name.textContent = row.dataset.name;
        return name;
      }));
      open("pick-all");
    };
  })();

  // The cross of a limit badge: that limit goes, without asking. If it fails, the badge stays and says why.
  addEventListener("click", async (e) => {
    const button = e.target.closest?.("[data-unlimit]");
    if (!button || button.hasAttribute("aria-busy")) return;
    // Not `disabled`: the button would lose the focus.
    button.setAttribute("aria-busy", "true");
    const { id, dir } = button.dataset, focused = document.activeElement === button;
    const { ok, text } = await send(button.dataset.unlimit, { dir, remove: "1" });
    say(text, !ok);
    if (!ok) return button.removeAttribute("aria-busy");
    const stats = button.closest(".stats");
    await (stats ? refreshStats(stats) : refresh());
    if (focused && !document.contains(button)) $(stats ? `limit-${id}-${dir}` : `name-${id}`)?.focus();
  });

  // A file dropped beside the zone would otherwise replace the page.
  for (const type of ["dragover", "drop"]) {
    addEventListener(type, (e) => {
      if (!e.dataTransfer?.types.includes("Files")) return;
      e.preventDefault();
      e.dataTransfer.dropEffect = e.target.closest?.("[data-drop]") ? "copy" : "none";
    });
  }

  // The dialogs opened by a [data-dialog] button or link, which names it. Its form is copied from the page's
  // `data-template`, or comes filled in from the server's `data-src`; otherwise it is sent to `data-url`. The row's menu gives the name, and an account's access.
  const boxes = {};
  const openDialog = async (opener) => {
    const id = opener.dataset.dialog, dialog = $(id), menu = opener.closest("[popover]");
    const box = boxes[id] ??= modal(dialog, (form) => form.dataset.url);
    if (menu?.matches(":popover-open")) menu.hidePopover();
    if (opener.dataset.template) {
      dialog.replaceChildren($(opener.dataset.template).content.cloneNode(true));
      htmx.process(dialog);
    } else if (opener.dataset.src) {
      if (opener.hasAttribute("aria-busy")) return;
      opener.setAttribute("aria-busy", "true");
      const { ok, text } = await ask(opener.dataset.src);
      opener.removeAttribute("aria-busy");
      if (!ok) return say(text, true);
      dialog.innerHTML = text;
      htmx.process(dialog);
      // charts.js writes its dates.
      dialog.dispatchEvent(new Event("dialog:filled", { bubbles: true }));
    } else {
      box.form.reset();
      box.form.dataset.url = opener.dataset.url;
    }
    // The menu of a person; that of a download holds nothing for the dialog.
    const person = menu?.id.startsWith("menu-");
    if (person) {
      const { name, role, instances } = menu.dataset;
      for (const line of box.form.querySelectorAll("[data-name]")) line.textContent = name;
      for (const radio of box.form.querySelectorAll("[name=role]")) radio.checked = radio.value === role;
      for (const check of box.form.querySelectorAll("[name=instances]")) check.checked = instances.split(" ").includes(check.value);
    }
    box.open(person ? menu.id.replace("menu-", "act-") : opener.id);
    if (id === "access-dialog") box.form.querySelector(":checked").focus();
  };

  const retry = async (button) => {
    // Its menu, if any: open, it would hold back the refresh.
    button.closest(":popover-open")?.hidePopover();
    button.disabled = true;
    const { ok, text } = await send(button.dataset.url, { item: button.dataset.retry });
    say(text, !ok);
    if (ok) await refresh();
    else { button.disabled = false; button.focus(); }
  };

  document.addEventListener("click", (e) => {
    const button = e.target.closest("[data-add], [data-delete], [data-recheck], [data-unlock], [data-picked], [data-clear], [data-retry], [data-dialog]");
    if (!button) return;
    if (button.dataset.dialog) {
      // A link still opens in a new tab, as a page of its own.
      if (button.tagName === "A") {
        if (e.ctrlKey || e.metaKey || e.shiftKey || e.button) return;
        e.preventDefault();
      }
      openDialog(button);
    } else if (button.dataset.add) addDialog(button.dataset.add);
    else if (button.dataset.delete) deleteDialog(button);
    else if (button.dataset.recheck) recheckDialog(button);
    else if (button.dataset.unlock) unlockDialog(button);
    else if (button.dataset.picked) pickedDialog(button);
    else if (button.dataset.clear) clearDialog(button);
    else retry(button);
  });
})();
