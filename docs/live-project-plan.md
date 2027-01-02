# Plan: one live project

**Status: approved on 2027-01-02, steps 1 to 4 done, and the studios moved over (step 5).** It follows
[`frontend-split-plan.md`](frontend-split-plan.md) and
[`editor-tools-plan.md`](editor-tools-plan.md).

## Goal

Every brink program loads, updates and checks a project through the same code, so
the command line, the language server and the studios always agree.

Before this plan, four pieces of code each loaded a project their own way: one for
compiling, one for `brink ide`, one for the language server and one for the studios.
Each disagreement was a bug (#3938, #3939, #3941, #3943, #3944, #2204).

## Target

```mermaid
flowchart TD
  apps["Programs: brink-cli, brink-lsp, brink-web, brink-gpui, bevy-brink<br/>read files and report what changed"]
  apps -- changes --> db["brink-db: the live project<br/>file text, saved and unsaved, and everything worked out from it"]
  db -- answers --> apps
  db --> env["brink-environment: the rules<br/>settings, module names, INCLUDE paths; remembers nothing"]
```

- `brink-db` is the only place that holds a project. It keeps the text of the files
  and the program's own settings (`OptionOverrides`). Everything else is worked out
  from those and cached.
- `brink-environment` holds the rules. They are functions of what they are given.
- A program never works anything out for itself. It says what changed, then asks for
  errors, completion or the compiled story. `brink compile` does this once, and an
  editor does it all day.

## Rules

### Settings and flags

- **What the story means** (`dialect`, `types`, `conventions`) comes from
  `brink.toml`. A `--dialect` or `--types` flag has to match it, or the program stops
  and says where the value came from. A `brink.toml` that doesn't set one counts as
  the default. With no `brink.toml`, the flag chooses.
- **How strict this run is** (`--deny`, `--warn`, `--allow`, `-D warnings`) can be
  changed by a flag, which wins over `brink.toml`.
- **What this run produces** (the output file, `--debug-info`) is only ever a flag.
- An editor can't refuse to open. It shows a mismatch as a problem and uses
  `brink.toml`.
- A program's own settings are kept apart from `brink.toml`, in the same form in
  every program, and last as long as the program runs.

### Saved and unsaved text

- Each file has a saved version and, while it's being edited, an unsaved one.
  Closing a file without saving goes back to the saved one.
- If a file changes or is deleted on disk while there are unsaved edits, the edits
  are kept and the file is marked as conflicting.
- Errors, completion and Play use unsaved text. A release export uses saved files
  and asks to save first.

### When something is broken

- A syntax error can hide the names after it. Completion and argument help still know
  the ones from the file's last good version. Errors, compiling and export don't.
- While `brink.toml` is broken, its last valid settings stay in use, so story errors
  stay on screen and keep updating. Compiling and exporting stop until it's fixed. A
  project opened with a broken `brink.toml` shows only that error.

### Files a project needs

- `brink-db` never reads the disk. It lists the files it needs (`INCLUDE`s, the host
  manifest, the `[dialogue]` file), and the program answers each with the text,
  "doesn't exist" or "not allowed", until nothing is missing. The same list says what
  to watch.
- A missing file is an error on its `INCLUDE` line, next to the other errors.

### `INCLUDE` outside the project folder

- It's an error by default, and the error shows the flag to add:
  `--allow-include ../shared`. The flag names one folder. The language server has the
  same option. Without a `brink.toml`, the project folder is the main file's.
- A desktop studio asks the first time. It remembers the answer on that computer,
  never in the project, so that a downloaded project can't allow itself.
- Only `.ink` files in that folder can be read, and they open read-only.

### Several projects in one folder

- The nearest `brink.toml` above a file owns it, in both languages. Each project has
  its own settings and errors.
- Projects share the text of files, so an unsaved edit to a shared file reaches both.
- Adding, moving or deleting a `brink.toml` takes effect straight away.
- A `.brink` file with no `brink.toml` runs by itself. Importing another of the
  author's files needs one, and an editor offers to create it. An empty one is enough.

### Typing never waits

- What an author needs while typing (colours, outline, completion, argument help) only
  needs the project's names and where they're used. Those are worked out again within
  milliseconds of an edit, so the answers are always about the current text.
- The full check also needs everything's type, which takes longer. It starts after a
  short pause in typing (200 ms), runs in small pieces and gives way to the next
  keystroke. So errors can be a moment behind.
- Hover and the types shown in the text need some of those types. They can take longer
  right after an edit, but typing doesn't wait for them.
- Renaming and finding references are exact too. Compiling and exporting wait, because
  they have to be exactly right.

How: a question gets a snapshot of the project (`LiveProject::snapshot`) and is answered
on another thread. An edit stops the questions that are still running. If one was about
the file that changed, the editor asks again.

In the language server, every request used to wait for the check of the whole project.
Right after a keystroke that was 40 ms in a story of 113,000 words, and 330 ms in one
of 565,000 words. Now it's 5 to 25 ms in a story of 139,000 words and 25 to 65 ms in one
of 556,000 words, whether or not a check is running. Hover and types take up to 55 ms
and 230 ms (generated stories, January 2027).

## Steps

Each step is one or more pull requests and leaves everything working. There are no
new crates, and `brink-driver` is gone.

**1. Gather the rules.** What remembers nothing moves from `brink-db` to
`brink-environment`: settings, error levels, which checks run, module names and the
`INCLUDE` graph. Loading and compiling move from there to `brink-compiler`, so that
`brink-db` can use `brink-environment`. Settings are worked out in one place. Fixes
#3939 and #2332. *(Done.)*

**2. Build the live project in `brink-db`.** Saved and unsaved text, changes in
batches, `brink.toml` as an ordinary file, the list of needed files, and last good
versions. *(Done: `brink_db::LiveProject`.)*

**3. Move the command line over.** `brink compile`, `brink ide`, `brink fix` and
`bevy-brink`. *(Done: they open a project with `brink_compiler::project::open`, or in
`bevy-brink` with the same questions and answers over Bevy's assets.)*

*Behaviour:* three things that used to work become errors, and each says what to do:

- `INCLUDE ../shared/a.ink` needs the flag.
- `--dialect` or `--types` that disagrees with `brink.toml` stops the command.
- `.brink` files that import each other need a `brink.toml`.

**4. Move the language server over,** with several projects at once. Fixes #3938,
#3941, #3943, #3944 and #2204. *(Done: `brink-lsp` has a live project for every story
in the open folders, each opened like `brink compile` does, and answers from
snapshots of them.)*

**5. Move the studios over.** They went through `brink-ide`'s `IdeSession`, a
second thing that held a project. It goes away: `brink-db` holds the project, and
`brink-ide` is only functions that answer questions about one. In this order:

- The functions in `brink-ide` take a project (`ProjectDb`), and never change it. An
  operation that has to know what an edit would do tries it on `ProjectDb::copy`.
  *(Done.)*
- The studios hold a `LiveProject`, and `IdeSession` is deleted. *(Done. A studio still
  has one project open at a time.)*
- The web studio and the desktop app built on it get the question about outside folders,
  conflict marks, and saving before export. *(Done.)*
- `brink-gpui` gets the same three. *(Done.)*

Several projects at once in a studio is put off (decision log, "A studio has one
project open at a time, for now"). The command line and the language server have it.

**6. Remove the old route.** The ink test suite compiles through code that isn't
shipped. It moves to the real one. Then `brink-driver` and the old code in
`brink-compiler` go. *(Done: the library functions, such as `compile_path`, open a
project like the command line does, and so does every test. `scripts/check-layers.mjs`
stops a second way from coming back.)*

A command that watches a project would be a small addition after step 3, because
watching is only reporting changes.

## How we'd know it isn't working

- **Edits match a fresh start.** A test makes random edits, saves, closes, renames and
  changes of settings, then compares the result with opening the same files fresh. They
  must be identical, except while `brink.toml` is broken. If this can't be made to pass
  in step 2, stop there, before any program depends on it.
- **Programs agree.** The same projects run through the command line, the language
  server and the studios' session, and must give the same errors.
- **Typing doesn't wait.** A test on a large story fails if an answer takes more than
  50 ms while the project is being checked. *(For the language server:
  `answers_come_while_a_large_story_is_checked`.)*
- **Nothing drifts back.** A check in CI fails if a program works out settings or finds
  a project's files itself.
- **Ink stays the same.** The oracle episodes give the same results after step 6.

## Not in this plan

- Reworking `brink-ir` and `brink-analyzer` (#3940).
- Making the checks themselves faster. #3585 and #3586 do that in `brink-db`'s
  queries, which this plan leaves alone as far as it can.
