// The language was chosen in the head of the page. English is in the page; French sits beside each text (data-fr);
// the other languages come as a table from English to them (lang/<code>.js). A text missing there stays English.
// Done first, before the title is cut into letters.
const lang = document.documentElement.lang;
const table = window.T || {};
const said = (en, fr) => (lang === "en" ? en : lang === "fr" ? fr : table[en.replace(/\s+/g, " ").trim()]);
if (lang !== "en") {
  for (const el of document.querySelectorAll("[data-fr]")) {
    const text = said(el.innerHTML, el.dataset.fr);
    if (text) el.innerHTML = text;
  }
  for (const [key, attr] of [["frLabel", "aria-label"], ["frAlt", "alt"], ["frContent", "content"], ["frTitle", "title"]]) {
    for (const el of document.querySelectorAll(`[data-${key.replace(/[A-Z]/g, (c) => "-" + c.toLowerCase())}]`)) {
      const text = said(el.getAttribute(attr), el.dataset[key]);
      if (text) el.setAttribute(attr, text);
    }
  }
}
// The screenshots of the app exist in both themes: x.webp and x-light.webp.
const themedShots = () => {
  const light = document.documentElement.dataset.theme === "light";
  for (const img of document.querySelectorAll("img[data-shot]")) {
    const src = img.getAttribute("src").replace(/(-light)?\.webp$/, "");
    const next = `${src}${light ? "-light" : ""}.webp`;
    if (img.getAttribute("src") !== next) img.src = next;
  }
};
themedShots();
// "The slash", by TheUncoder, as in the app (assets/nav.js): the new theme is cut into the page along a diagonal, from the
// corner of the button. At once where the browser has no such transition, or for those who prefer less motion.
const SLASH = 900;
const eased = (t) => (t < 0.5 ? 4 * t ** 3 : 1 - (2 - 2 * t) ** 3 / 2);
const cut = Array.from({ length: 49 }, (_, i) => ({ "--p1": `${eased(i / 48) * 101}%`, offset: i / 48 }));
let slash;
const playSlash = (apply) => {
  const root = document.documentElement;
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
  const aim = () => document.elementFromPoint(e.clientX, e.clientY)?.closest("a, button");
  slash.finished.finally(() => { const to = aim(); to?.focus(); to?.click(); });
  slash.skipTransition();
}, true);
// Light or dark, kept in the browser.
document.querySelector("[data-theme-toggle]")?.addEventListener("click", () => {
  const theme = document.documentElement.dataset.theme === "light" ? "dark" : "light";
  try { localStorage.setItem("theme", theme); } catch { /* not kept */ }
  playSlash(() => {
    document.documentElement.dataset.theme = theme;
    themedShots();
    // A screenshot on screen changes file: a short wait for it, or it would appear in the middle of the cut.
    const seen = [...document.querySelectorAll("img[data-shot]")].filter((img) => {
      const { top, bottom } = img.getBoundingClientRect();
      return bottom > 0 && top < innerHeight;
    });
    return Promise.race([Promise.allSettled(seen.map((img) => img.decode())), new Promise((r) => setTimeout(r, 300))]);
  });
});
for (const b of document.querySelectorAll("[data-lang]")) {
  b.setAttribute("aria-current", String(b.dataset.lang === lang));
  // The page is read again from the start: simpler than undoing what the scripts did to the text.
  b.addEventListener("click", () => { try { localStorage.setItem("lang", b.dataset.lang); } catch { /* nothing to keep */ } location.reload(); });
}

// The clip: one large button over its first image, the controls of the browser once it plays, and back at the end.
const clip = document.querySelector(".clip video");
if (clip) {
  const play = document.querySelector(".clip .play");
  const rest = (on) => { play.hidden = !on; clip.controls = !on; };
  play.addEventListener("click", () => { rest(false); clip.focus(); clip.play().catch(() => rest(true)); });
  clip.addEventListener("ended", () => { rest(true); clip.load(); });
  rest(true);
}

// The tour: the window stays in place while the text scrolls, and shows the screenshot of the step being read.
const shots = document.querySelectorAll(".stage .shots img");
const steps = document.querySelectorAll(".step");
const dots = document.querySelectorAll(".dots li");
const watch = new IntersectionObserver(
  (entries) => {
    for (const e of entries) {
      if (!e.isIntersecting) continue;
      const n = Number(e.target.dataset.shot);
      shots.forEach((img, i) => {
        img.classList.toggle("on", i === n);
        img.classList.toggle("past", i < n);
      });
      dots.forEach((d, i) => d.classList.toggle("on", i === n));
      steps.forEach((st) => st.classList.toggle("here", st === e.target));
    }
  },
  // A step counts once it crosses the middle of the screen.
  { rootMargin: "-50% 0px -50% 0px" },
);
steps.forEach((s) => watch.observe(s));

// Blocks rise into place the first time they are seen.
const rise = new IntersectionObserver(
  (entries) => {
    for (const e of entries) {
      if (!e.isIntersecting) continue;
      e.target.classList.add("in");
      rise.unobserve(e.target);
    }
  },
  { rootMargin: "0px 0px -12% 0px" },
);
document.querySelectorAll(".reveal").forEach((el) => rise.observe(el));

// A light follows the pointer over the cards.
for (const card of document.querySelectorAll(".way, .node")) {
  card.addEventListener("pointermove", (e) => {
    const r = card.getBoundingClientRect();
    card.style.setProperty("--x", `${e.clientX - r.left}px`);
    card.style.setProperty("--y", `${e.clientY - r.top}px`);
  }, { passive: true });
  // The light goes out when the pointer leaves the card.
  card.addEventListener("pointerleave", () => { card.style.removeProperty("--x"); card.style.removeProperty("--y"); });
}

// Each command gets a button to copy it.
for (const pre of document.querySelectorAll("pre")) {
  const box = document.createElement("div");
  box.className = "code";
  pre.replaceWith(box);
  const say = (en, fr) => said(en, fr) || en;
  const b = document.createElement("button");
  b.type = "button";
  b.className = "copy";
  const show = (icon, label) => { b.innerHTML = `<svg aria-hidden="true"><use href="#${icon}"/></svg>`; b.title = label; b.setAttribute("aria-label", label); };
  show("copy", say("Copy", "Copier"));
  b.addEventListener("click", async () => {
    const text = pre.textContent;
    try { await navigator.clipboard.writeText(text); } catch {
      // No clipboard here (a page opened as a file): the old way, through a selection.
      const range = document.createRange(); range.selectNodeContents(pre);
      const sel = getSelection(); sel.removeAllRanges(); sel.addRange(range);
      document.execCommand("copy"); sel.removeAllRanges();
    }
    b.classList.add("done"); show("check", say("Copied", "Copié"));
    setTimeout(() => { b.classList.remove("done"); show("copy", say("Copy", "Copier")); }, 1600);
  });
  box.append(pre, b);
}

// The main title under the pointer: the letters near it turn into signs, in the main colour, and shake a little.
// Each letter gets its own box, of a fixed width so that a sign of another width moves nothing.
const SIGNS = "#%{}[]<>$*+=/~0";
const letters = [];
for (const title of document.querySelectorAll("h1")) {
  title.setAttribute("aria-label", title.textContent);
  const walk = (node) => {
    for (const child of [...node.childNodes]) {
      if (child.nodeType !== Node.TEXT_NODE) { walk(child); continue; }
      const piece = document.createDocumentFragment();
      // Words stay whole: a line never breaks inside one.
      for (const word of child.textContent.split(/(\s+)/)) {
        if (!word.trim()) { piece.append(word); continue; }
        const box = document.createElement("span");
        box.className = "word";
        box.setAttribute("aria-hidden", "true");
        for (const ch of word) {
          const l = document.createElement("span");
          l.className = "ch";
          l.textContent = ch;
          l.dataset.ch = ch;
          box.append(l);
          letters.push(l);
        }
        piece.append(box);
      }
      child.replaceWith(piece);
    }
  };
  walk(title);
}
if (matchMedia("(hover: hover) and (prefers-reduced-motion: no-preference)").matches) {
  // Each letter keeps its width while signs pass through it. In em: the title changes size with the window.
  document.fonts.ready.then(() => { for (const l of letters) l.style.width = `${(l.getBoundingClientRect().width / parseFloat(getComputedStyle(l).fontSize)).toFixed(4)}em`; });
  const REACH = 95;
  const seen = new Set();
  const eye = new IntersectionObserver((entries) => {
    for (const e of entries) e.isIntersecting ? seen.add(e.target) : seen.delete(e.target);
  });
  document.querySelectorAll("h1").forEach((t) => eye.observe(t));
  let at = null, busy = false;
  const stir = () => {
    busy = false;
    for (const l of letters) {
      // Only the titles on screen are measured: the others are skipped without a look.
      if (!seen.has(l.closest("h1"))) continue;
      const r = l.getBoundingClientRect();
      const near = at && Math.hypot(at.x - (r.left + r.width / 2), at.y - (r.top + r.height / 2)) < REACH;
      if (near) {
        l.classList.add("hot");
        l.textContent = Math.random() < 0.55 ? SIGNS[Math.floor(Math.random() * SIGNS.length)] : l.dataset.ch;
        l.style.translate = `${(Math.random() * 3 - 1.5).toFixed(1)}px ${(Math.random() * 3 - 1.5).toFixed(1)}px`;
      } else if (l.classList.contains("hot")) {
        l.classList.remove("hot");
        l.textContent = l.dataset.ch;
        l.style.translate = "";
      }
    }
  };
  // Signs change about ten times a second: faster is noise. The last place of the pointer is never lost.
  let waiting = false;
  addEventListener("pointermove", (e) => {
    at = { x: e.clientX, y: e.clientY };
    if (waiting) return;
    waiting = true;
    setTimeout(() => { waiting = false; stir(); }, 90);
  }, { passive: true });
  document.documentElement.addEventListener("pointerleave", () => { at = null; stir(); });
  addEventListener("scroll", () => { if (!busy) { busy = true; requestAnimationFrame(stir); } }, { passive: true });
}


// The selector of the menu: it goes to the entry under the pointer, and back to the section being read.
const menu = document.querySelector(".top nav");
if (menu) {
  const pill = document.createElement("span");
  pill.className = "nav-pill";
  pill.setAttribute("aria-hidden", "true");
  menu.prepend(pill);
  const calm = matchMedia("(prefers-reduced-motion: reduce)").matches;
  let reading = null, shown = false;
  const go = (a) => {
    if (!a) { pill.classList.remove("on"); shown = false; return; }
    const place = () => { pill.style.setProperty("--x", `${a.offsetLeft}px`); pill.style.setProperty("--w", `${a.offsetWidth}px`); };
    if (!shown) {
      // It appears where it is wanted, without sliding in from the left.
      pill.style.transition = "opacity .2s"; place(); void pill.offsetWidth; pill.style.transition = "";
    } else if (pill.style.getPropertyValue("--x") !== `${a.offsetLeft}px`) {
      place();
      if (!calm) pill.animate([{ scale: "1 1" }, { scale: "1.16 0.82", offset: 0.35 }, { scale: "0.97 1.04", offset: 0.75 }, { scale: "1 1" }], { duration: 420, easing: "ease-out" });
    }
    pill.classList.add("on"); shown = true;
  };
  const over = (e) => { const a = e.target.closest("a"); if (a) go(a); };
  menu.addEventListener("pointerover", over);
  menu.addEventListener("focusin", over);
  menu.addEventListener("pointerleave", () => go(reading));
  menu.addEventListener("focusout", () => go(reading));
  const links = new Map([...menu.querySelectorAll('a[href^="#"]')].map((a) => [a.getAttribute("href").slice(1), a]));
  const inView = new Set();
  // A click on an entry holds the selector on it while the page scrolls there: the sections passed on the way
  // do not pull it to them.
  let held = null, release = 0;
  const read = (a) => {
    reading = a;
    for (const link of links.values()) link.classList.toggle("here", link === reading);
    if (held || !menu.matches(":hover, :focus-within")) go(reading);
  };
  const letGo = () => { clearTimeout(release); held = null; read(links.get([...inView][0]) || reading); };
  for (const a of links.values()) a.addEventListener("click", () => {
    held = a; read(a);
    clearTimeout(release); release = setTimeout(letGo, 1500);
  });
  addEventListener("scrollend", () => { if (held) letGo(); });
  const spy = new IntersectionObserver((entries) => {
    for (const e of entries) e.isIntersecting ? inView.add(e.target.id) : inView.delete(e.target.id);
    if (!held) read(links.get([...inView][0]) || null);
  }, { rootMargin: "-35% 0px -60% 0px" });
  for (const id of links.keys()) { const el = document.getElementById(id); if (el) spy.observe(el); }
}

// For fun: the screws of the cards are real. A click undoes one: it falls and leaves its hole. With its four screws
// gone the card falls off the page too, and is put back ten seconds later.
const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
const drop = (card) => {
  const section = card.closest(".run");
  // The section is painted within its box (content-visibility): let the card out of it while it falls.
  section.style.contentVisibility = "visible";
  card.style.zIndex = "5";
  const far = innerHeight - card.getBoundingClientRect().top + 80;
  const fall = card.animate(
    [
      { translate: "0 0", rotate: "0deg", opacity: 1 },
      { translate: "0 0.75rem", rotate: "-1.5deg", opacity: 1, offset: 0.2 },
      { translate: `0 ${far}px`, rotate: "8deg", opacity: 1, offset: 0.92 },
      { translate: `0 ${far}px`, rotate: "8deg", opacity: 0 },
    ],
    { duration: still ? 1 : 1200, easing: "cubic-bezier(.5, 0, .9, .5)", fill: "forwards" },
  );
  fall.finished.then(() => setTimeout(() => {
    for (const screw of card.querySelectorAll(".screw")) { screw.append(document.createElement("i")); delete screw.dataset.out; }
    fall.cancel();
    card.animate([{ translate: "0 -2.5rem", opacity: 0 }, { translate: "0 0", opacity: 1 }], { duration: still ? 1 : 600, easing: "cubic-bezier(.2, 1.4, .4, 1)" })
      .finished.then(() => { card.style.zIndex = ""; section.style.contentVisibility = ""; });
  }, 10000));
};
for (const card of document.querySelectorAll(".way")) {
  card.classList.add("screwed");
  for (const corner of ["tl", "tr", "bl", "br"]) {
    const screw = document.createElement("span");
    screw.className = `screw ${corner}`;
    screw.setAttribute("aria-hidden", "true");
    screw.append(document.createElement("i"));
    screw.addEventListener("click", () => {
      const head = screw.firstElementChild;
      if (!head || screw.dataset.out) return;
      screw.dataset.out = "1";
      const turn = head.animate([{ rotate: "0turn", scale: "1" }, { rotate: "-3turn", scale: "1.35" }], { duration: still ? 1 : 650, easing: "ease-in", fill: "forwards" });
      turn.finished.then(() => head.animate(
        [{ translate: "0 0", rotate: "-3turn", scale: "1.35" }, { translate: "1.5rem 110vh", rotate: "-4.4turn", scale: "1.35" }],
        { duration: still ? 1 : 900, easing: "cubic-bezier(.5, 0, 1, .6)", fill: "forwards" },
      ).finished).then(() => {
        head.remove();
        if (!card.querySelector(".screw i")) drop(card);
      });
    });
    card.append(screw);
  }
}

// The mark plays as on the sign-in page: in the header when the pointer comes over the name, in the diagram again and
// again while it is on screen.
function playMark(mark) {
  mark.classList.remove("play");
  mark.getBoundingClientRect(); // without this the browser sees no change, and the animation does not start again
  mark.classList.add("play");
}
const topMark = document.querySelector(".mark-hover");
for (const event of ["pointerenter", "focus"]) topMark.closest("a").addEventListener(event, () => playMark(topMark));
const coreMark = document.querySelector(".mark-live");
let coreTimer;
new IntersectionObserver(([seen]) => {
  clearInterval(coreTimer);
  if (!seen.isIntersecting) return;
  playMark(coreMark);
  coreTimer = setInterval(playMark, 5000, coreMark);
}).observe(coreMark);
