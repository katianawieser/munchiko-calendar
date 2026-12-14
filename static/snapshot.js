// Added to every page of the static snapshot (tools/snapshot.py).
// There's no server behind these pages, so a form can't save or filter:
// stop the submit and say so next to the form instead of showing a 404.
function snapshotNote(form) {
  let note = form.querySelector(".snapshot-note");
  if (!note) {
    note = document.createElement("small");
    note.className = "snapshot-note";
    form.append(note);
  }
  note.textContent =
    "This is a read-only snapshot, so nothing is saved. The real app runs on a laptop.";
}

document.addEventListener("submit", (event) => {
  event.preventDefault();
  snapshotNote(event.target);
}, true);

// Scripts that submit a form themselves (photo auto-upload) skip the submit
// event, so catch those too.
HTMLFormElement.prototype.submit = function () {
  snapshotNote(this);
};
