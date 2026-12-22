// Small reactions of the forms. No inline handler in the pages: the Content-Security-Policy refuses them.
(() => {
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
    kind: (field) => { field.form.dataset.kind = field.value; },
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

  // An open menu of the queue is not taken away by an update, unless there is something to say.
  document.addEventListener("htmx:beforeSwap", (e) => {
    const queue = e.target;
    if (queue.id === "queue" && queue.querySelector(":popover-open") && !e.detail.serverResponse.includes("data-flash")) {
      e.detail.shouldSwap = false;
    }
  });

  // On a narrow page, a row of the queue unfolds at a touch. It stays so when the list is replaced by an update.
  const unfolded = new Set();
  const fold = (button) => {
    const open = unfolded.has(button.dataset.unfold);
    button.ariaExpanded = String(open);
    button.closest("tr").classList.toggle("unfolded", open);
  };
  document.addEventListener("click", (e) => {
    const button = e.target.closest?.("[data-unfold]");
    if (!button) return;
    const key = button.dataset.unfold;
    if (!unfolded.delete(key)) unfolded.add(key);
    fold(button);
  });
  document.addEventListener("htmx:afterSwap", () => { for (const button of document.querySelectorAll("[data-unfold]")) fold(button); });
})();
