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

  // Unless there is something to say, two answers are dropped: a refresh that would take away an open menu of the
  // queue, and one that comes late, for torrents that are no longer those shown.
  document.addEventListener("htmx:beforeSwap", (e) => {
    const queue = e.target;
    // The same for the list of tags open in the history.
    if (queue.id === "history" && e.detail.requestConfig.elt === queue && queue.querySelector(":popover-open")) e.detail.shouldSwap = false;
    if (queue.id !== "queue" || e.detail.serverResponse.includes("data-flash")) return;
    const { elt, parameters } = e.detail.requestConfig;
    const late = [...queue.querySelectorAll("[data-shown]")].some((now) => parameters[now.name] && parameters[now.name] !== now.value);
    if (late || (elt === queue && queue.querySelector(":popover-open"))) e.detail.shouldSwap = false;
  });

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
})();
