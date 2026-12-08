// Small things for every page. The app works without this file.
//
// "Tick all" boxes: a checkbox with class "toggle-all" and data-boxes="from"
// ticks or unticks every checkbox named "from" in its form, and shows a dash
// (indeterminate) when only some are ticked. Hidden until this script runs.
//
// "↑ Top" is a plain link to the top of the page. It starts hidden (so it
// doesn't flash and fade out on every page load), and this shows it once the
// page has been scrolled down a screen, so short pages never show it.
(function () {
  "use strict";
  const button = document.querySelector(".back-to-top");
  if (!button) return;
  const update = () => {
    button.classList.toggle("hidden", window.scrollY < window.innerHeight);
  };
  update();
  window.addEventListener("scroll", update, { passive: true });
})();

(function () {
  "use strict";
  document.querySelectorAll("input.toggle-all").forEach((all) => {
    const form = all.closest("form");
    const boxes = () => [...form.querySelectorAll(`input[type="checkbox"][name="${all.dataset.boxes}"]`)];
    const sync = () => {
      const ticked = boxes().filter((b) => b.checked).length;
      all.checked = ticked === boxes().length;
      all.indeterminate = ticked > 0 && ticked < boxes().length;
    };
    all.hidden = false;
    all.addEventListener("change", () => {
      boxes().forEach((b) => (b.checked = all.checked));
      all.indeterminate = false;
    });
    boxes().forEach((b) => b.addEventListener("change", sync));
    sync();
  });
})();

// Fabric form, "Looks good with": a search box over the likely matches and
// the folded list of all other fabrics (chosen ones always stay in view).
// Which fabrics are likely matches is decided in Rust; this only shows and
// hides tiles by what's typed (name or tag; every word must match), and
// opens the fold while searching. Without JS the box stays hidden.
document.querySelectorAll(".pairings").forEach((box) => {
  const search = box.querySelector(".pair-search");
  const fold = box.querySelector(".pair-all");
  const none = box.querySelector(".pair-none");
  const tiles = [...box.querySelectorAll(".pair-heading + .pair-tiles .pair-tile, .pair-all .pair-tile")];
  const foldWasOpen = fold.open;
  search.hidden = false;
  search.addEventListener("input", () => {
    const words = search.value.toLowerCase().split(/\s+/).filter(Boolean);
    let shown = 0;
    for (const tile of tiles) {
      const hit = words.every((w) => tile.dataset.search.includes(w));
      tile.hidden = !hit;
      if (hit) shown++;
    }
    fold.open = words.length > 0 || foldWasOpen;
    none.hidden = shown > 0;
  });
  // Enter in the search box shouldn't submit the whole form.
  search.addEventListener("keydown", (e) => {
    if (e.key === "Enter") e.preventDefault();
  });
});
