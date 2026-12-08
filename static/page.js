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

// Search boxes over long checkbox lists: a fabric's "Looks good with" and
// what each pet wears in a post. Which items come first (chosen, likely
// matches, the event's ideas) is decided in Rust when the page is drawn;
// this only shows and hides items by what's typed (every word must appear in
// the item's name, kind or tags), and opens the folds while searching.
// Items under .always-shown (what's already chosen) never hide. Without JS
// the search box stays hidden and the folds open by hand.
document.querySelectorAll(".search-box").forEach((box) => {
  const search = box.querySelector(".item-search");
  if (!search) return;
  const none = box.querySelector(".search-none");
  const items = [...box.querySelectorAll("[data-search]")].filter(
    (item) => !item.closest(".always-shown")
  );
  const folds = [...box.querySelectorAll("details")].map((d) => [d, d.open]);
  search.hidden = false;
  search.addEventListener("input", () => {
    const words = search.value.toLowerCase().split(/\s+/).filter(Boolean);
    let shown = 0;
    for (const item of items) {
      const hit = words.every((w) => item.dataset.search.includes(w));
      item.hidden = !hit;
      if (hit) shown++;
    }
    for (const [fold, wasOpen] of folds) {
      // While searching, open the folds that have a match; then put back.
      const hasHit = [...fold.querySelectorAll("[data-search]")].some((i) => !i.hidden);
      fold.open = words.length > 0 ? hasHit : wasOpen;
      fold.hidden = words.length > 0 && !hasHit;
    }
    if (none) none.hidden = shown > 0;
  });
  // Enter in the search box shouldn't submit the whole form.
  search.addEventListener("keydown", (e) => {
    if (e.key === "Enter") e.preventDefault();
  });
});
