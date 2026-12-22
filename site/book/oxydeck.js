// The two palettes of Oxydeck take the place of mdBook's "Coal" and "Light": the menu says so, Oxydeck first.
for (const [id, name] of [["mdbook-theme-light", "Oxydeck light"], ["mdbook-theme-coal", "Oxydeck dark"]]) {
  const button = document.getElementById(id);
  if (!button) continue;
  button.textContent = name;
  button.closest("ul")?.prepend(button.closest("li"));
}
