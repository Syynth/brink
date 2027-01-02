/**
 * The question whether a story may include files from outside its folder: a bar
 * above the studio, and not a dialog, because the author can go on working and
 * answer it later.
 */

export type AnswerFolder = (folder: string, allowed: boolean) => Promise<void>;

/** Show a question for each folder, in place of the ones that were there. */
export function renderOutsideFoldersBar(
  host: HTMLElement,
  folders: readonly string[],
  answer: AnswerFolder,
): void {
  host.replaceChildren(...folders.map((folder) => question(folder, answer)));
}

function question(folder: string, answer: AnswerFolder): HTMLElement {
  const bar = document.createElement("div");
  bar.className = "conflict-banner";
  bar.setAttribute("role", "region");
  bar.setAttribute("aria-label", "Folder outside the project");
  const body = document.createElement("div");
  body.className = "conflict-body";

  const message = document.createElement("div");
  message.className = "conflict-msg";
  const path = document.createElement("code");
  path.textContent = folder;
  message.append("This story includes files from another folder: ", path);
  const meaning = document.createElement("div");
  meaning.className = "conflict-msg";
  meaning.textContent =
    "If you allow it, this project can read the .ink files in it, but not change them.";

  const error = document.createElement("div");
  error.className = "conflict-warning";
  error.hidden = true;

  const buttons = document.createElement("div");
  buttons.className = "conflict-actions";
  const button = (label: string, className: string, allowed: boolean): HTMLButtonElement => {
    const element = document.createElement("button");
    element.className = className;
    element.textContent = label;
    element.addEventListener("click", () => {
      answer(folder, allowed).catch((e: unknown) => {
        error.hidden = false;
        error.textContent = `The answer could not be saved: ${e instanceof Error ? e.message : String(e)}`;
      });
    });
    return element;
  };
  buttons.append(
    button("Allow", "conflict-switch", true),
    button("Don't allow", "conflict-keep", false),
  );

  body.append(message, meaning, error, buttons);
  bar.append(body);
  return bar;
}
