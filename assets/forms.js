// Small reactions of the forms. No inline handler in the pages: the Content-Security-Policy refuses them.
(() => {
  const changed = {
    // data-kind on the form shows the fields of SABnzbd or of qBittorrent.
    kind: (field) => { field.form.dataset.kind = field.value; },
    theme: (field) => { document.documentElement.dataset.theme = field.value; },
    submit: (field) => { field.form.requestSubmit(); },
  };
  document.addEventListener("change", (e) => { changed[e.target.dataset?.change]?.(e.target); });

  // The page comes back from the top: go down to what it has to say of the form just sent.
  document.querySelector(".form-panel > .alert, .form-panel > .notice")?.scrollIntoView({ block: "center" });

  // Signing in hashes the password, which takes a moment: the form shows it was sent, and is not sent twice.
  document.addEventListener("submit", (e) => {
    if (!e.target.closest(".login")) return;
    if (e.target.ariaBusy) e.preventDefault(); else e.target.ariaBusy = "true";
  });
  // Back from the next page, the form is free again.
  addEventListener("pageshow", () => { for (const form of document.querySelectorAll(".login [aria-busy]")) form.ariaBusy = null; });

  // An address to copy is selected whole.
  document.addEventListener("focusin", (e) => { if (e.target.matches?.("input[data-copy]")) e.target.select(); });

  // An open menu of the queue is not taken away by an update, unless there is something to say.
  document.addEventListener("htmx:beforeSwap", (e) => {
    const queue = e.target;
    if (queue.id === "queue" && queue.querySelector(":popover-open") && !e.detail.serverResponse.includes("data-flash")) {
      e.detail.shouldSwap = false;
    }
  });
})();
