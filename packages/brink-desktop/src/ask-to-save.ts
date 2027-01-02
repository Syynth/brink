/**
 * The question before an export when there are unsaved files: an export is
 * made from the files on disk, so they have to be saved first.
 *
 * Resolves to whether the author agrees. Asking again while the question is
 * open answers the earlier one with no.
 */

/** Takes the open question away, as if it was cancelled. */
let cancelOpen: (() => void) | null = null;

export function askToSave(files: readonly string[]): Promise<boolean> {
  cancelOpen?.();
  return new Promise((resolve) => {
    const overlay = document.createElement("div");
    overlay.id = "ask-to-save-overlay";
    overlay.className = "np-overlay";

    const dialog = document.createElement("div");
    dialog.className = "np-dialog";
    dialog.setAttribute("role", "alertdialog");
    dialog.setAttribute("aria-modal", "true");

    const header = document.createElement("div");
    header.className = "np-header";
    const title = document.createElement("div");
    title.className = "np-title";
    title.textContent =
      files.length === 1 ? "Save this file first?" : `Save these ${files.length} files first?`;
    dialog.setAttribute("aria-label", title.textContent);
    const why = document.createElement("div");
    why.className = "np-sub";
    why.textContent = "An export is made from the saved files.";
    header.append(title, why);

    const fields = document.createElement("div");
    fields.className = "np-fields";
    const list = document.createElement("div");
    list.className = "np-panel np-panel-files";
    for (const path of files) {
      const row = document.createElement("div");
      row.className = "np-panel-row";
      const name = document.createElement("code");
      name.textContent = path;
      row.append(name);
      list.append(row);
    }
    fields.append(list);

    const footer = document.createElement("div");
    footer.className = "np-footer";
    const cancel = document.createElement("button");
    cancel.className = "np-cancel";
    cancel.textContent = "Cancel";
    const save = document.createElement("button");
    save.className = "np-create";
    save.textContent = "Save and Export";
    footer.append(cancel, save);

    const answer = (yes: boolean): void => {
      cancelOpen = null;
      document.removeEventListener("keydown", onKey, true);
      overlay.remove();
      resolve(yes);
    };
    const onKey = (e: KeyboardEvent): void => {
      if (e.key !== "Escape") return;
      e.stopPropagation();
      answer(false);
    };
    // DISMISS-NET-EXEMPT: a dialog of the shell, outside the studio's mount.
    // It listens first, so that Escape doesn't also close something behind it.
    document.addEventListener("keydown", onKey, true);
    cancel.addEventListener("click", () => answer(false));
    save.addEventListener("click", () => answer(true));
    cancelOpen = () => answer(false);

    dialog.append(header, fields, footer);
    overlay.append(dialog);
    document.body.append(overlay);
    save.focus();
  });
}
