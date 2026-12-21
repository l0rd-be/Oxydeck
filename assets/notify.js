// Browser notifications when a download ends, while an Oxydeck page is open. Off until the person turns them on.
(() => {
  const KEY = "oxydeck-notify", SEEN = "oxydeck-notify-seen";
  const root = document.documentElement;
  // Translated by the page: data-text-* attributes of <html>.
  const text = root.dataset;
  // The switch is on the preferences page only; every page watches.
  const toggle = document.getElementById("notify"), note = document.getElementById("notify-note");
  // The API exists only over HTTPS or on the local machine.
  const usable = "Notification" in window && window.isSecureContext;
  const read = (k) => { try { return localStorage.getItem(k); } catch { return null; } };
  const write = (k, v) => { try { localStorage.setItem(k, v); } catch { /* without memory */ } };
  const on = () => usable && Notification.permission === "granted" && read(KEY) === "on";
  const show = () => { if (toggle) toggle.checked = on(); };
  const tell = (t) => { if (note) { note.textContent = t || ""; note.hidden = !t; } };
  // Last end this page knows of, and the server start it belongs to: null until the first answer.
  let after = null, epoch = null;

  // Several tabs: one notification per end. The lock makes them take turns, and they share the last one shown.
  async function announce(items) {
    const run = () => {
      const [was, seq] = (read(SEEN) || ":0").split(":");
      const seen = was === String(epoch) ? Number(seq) : 0;
      for (const i of items.filter((i) => i.seq > seen)) {
        const n = new Notification(i.title, { body: i.body, tag: `oxydeck-${epoch}-${i.seq}` });
        n.onclick = () => { window.focus(); location.href = i.url; n.close(); };
      }
      write(SEEN, `${epoch}:${Math.max(seen, ...items.map((i) => i.seq))}`);
    };
    if (navigator.locks) await navigator.locks.request("oxydeck-notify", run); else run();
  }

  async function poll() {
    if (!on()) { after = null; return; }
    try {
      const r = await fetch("/notifications" + (after === null ? "" : `?after=${after}`), { headers: { accept: "application/json" } });
      if (!r.ok) return;
      const answer = await r.json();
      // Oxydeck restarted: its numbering starts again, nothing to announce from the old one.
      if (answer.epoch !== epoch) { epoch = answer.epoch; after = answer.last; return; }
      if (answer.items.length) await announce(answer.items);
      after = answer.last;
    } catch { /* offline: next time */ }
  }

  toggle?.addEventListener("change", async () => {
    tell("");
    if (!toggle.checked) { write(KEY, "off"); show(); return; }
    if (!usable) { tell(text.textUnsupported); show(); return; }
    const permission = Notification.permission === "default" ? await Notification.requestPermission() : Notification.permission;
    if (permission !== "granted") { tell(text.textBlocked); show(); return; }
    write(KEY, "on");
    show();
    poll();
  });
  // Turned on or off in another tab.
  window.addEventListener("storage", (e) => { if (e.key === KEY) show(); });
  show();
  poll();
  setInterval(poll, Math.max(2, Number(text.refresh) || 5) * 1000);
})();
