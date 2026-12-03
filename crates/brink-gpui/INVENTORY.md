# brink-gpui — surface inventory

**Written:** 2026-09-05 · **Last trued up:** 2026-11-28 (full parity audit
against the web studio and the Tauri desktop app) · **Branch:**
`bronch/gpui-parity-audit`

What the native studio leaves out, surface by surface, against **two
baselines**. By the 2026-09-04 ruling ("The GPUI-native app is the
destination; the web studio is transitional") the native app has to cover
both before it can replace them:

1. **The web studio** — `docs/studio-shell-spec.md` §4 is its surface list;
   the code is `packages/{brink-studio,studio-shell,studio-ui,ink-editor,studio-store}`.
2. **The Tauri desktop app** — `packages/brink-desktop/`,
   `docs/desktop-shell-spec.md` (Stages, Menus, Entry flow) and
   `docs/desktop-ota-spec.md`. It runs the web studio inside a shell, so it
   has every web surface plus the shell's own: export, file associations,
   the updater and web-bundle channel, autosave and the backup ring, and the
   release pipeline.

`HANDOFF.md` says how to work here and `docs/gpui-studio-spec.md` /
`docs/gpui-writing-scripting-modes.md` say how it is designed. This file
is only the ledger of gaps, so a slice can be picked without re-reading
every module doc. What *is* built is summarised per surface. The long
"built on …" write-ups the earlier versions carried are in git history
(`git log -p -- crates/brink-gpui/INVENTORY.md`).

**Keep it current.** A slice that closes an item removes its row in the
same commit; a slice that consciously leaves something out adds one. The
module docs (`//! ## Not ported yet`, `//! ## Held back`, "Deliberately
skipped") are meant to be the primary record, and where they disagree with
this file the module doc wins. **As of this audit several module docs are
stale** (listed in §7). Where a module doc says something is missing and
the code has it, this file follows the code.

Legend — **kind**:
**parity gap** = a baseline has it and nothing stops a port;
**worker query** = `brink-ide` has the concept and the worker does not yet
expose it (a `QueryKind` plus the UI);
**engine gap** = the shared layer lacks the concept, so the port needs
engine work first (and by the layering ruling, that work goes below
`IdeSession`, never into `app/`). Toolkit work in the `gpui-kit` fork
counts here too ("Per-editor presentation goes into the gpui-kit fork, not
around it", 2026-10-03);
**open ruling** = blocked on a decision an agent must not make (§6);
**ruled drop** = a maintainer ruling puts it out of scope (§4);
**distribution** = something Tauri's bundler and release pipeline provided
for free (§3).

Legend — **source**: **web** = a studio-frontend surface (the Tauri app runs
the same frontend, so the native app lacks it against both baselines);
**Tauri** = the desktop shell around the frontend, absent from the browser
studio; **both** = it takes a frontend surface *and* shell plumbing.

**`.brink` only** marks items that do not apply to an `.ink` author.

## 0. Priority — `.ink` first

The maintainer's standing priority (2026-09-05): **the `.ink`-specific gaps
matter most; the `.brink`-specific ones less.** The native studio's first
job is to be the place the maintainer writes strict ink. So an item tagged
**`.brink` only** is lower priority than anything untagged. Every untagged
item applies to an `.ink` author: most of the editor and the tool windows
are surface-neutral, and conventions are included, since a `[dialogue]`
dialect runs over `.ink` sources too.

Everything the 2026-09-06 list put first has landed: navigation, the
Player, fixes, find/replace, go-to (⌘K), layout persistence, the
open-project flow, Compiled Output, the Output log, the `.inkt`
highlighter, the State View, the Story Graph. So have Write/Script modes,
the debugger verbs, context menus, value chips, signature help, the hover
card, sticky lines, save state, rewind, the landing window, the unsaved-
work prompt, macOS spelling and toggle comment.

**In `.ink`-author order, what bites first now (2026-11-28):**

| # | Gap | Kind | Source | Issue |
|---|---|---|---|---|
| 1 | **Resolving an external-edit conflict.** A disk change under a dirty buffer is detected and reported, but there is no Keep mine / Use disk / merge surface. | parity gap | both | no issue |
| 2 | **Export Story (`.inkb`) and Export XLIFF.** Shipping or translating a story needs the CLI. | parity gap | Tauri | no issue |
| 3 | **Crash protection for unsaved work.** Tauri autosaves every 2 min and keeps a backup ring; the native app has neither, only the close/quit prompt. Ruled 2026-12-01: autosave on by default, ring plus a restore UI, prompt only with autosave off. | parity gap | Tauri | no issue |
| 4 | **Out-of-closure files.** No "not in the story" banner with *Add INCLUDE*, and completions do not offer out-of-scope symbols with an auto-`INCLUDE`. This is the most `.ink`-shaped gap here. | parity gap + engine gap | web | no issue (#3242 is the web banner's `.brink` wording) |
| 5 | **The debug keys on macOS.** F5/F10/F11 (and shift-F12) were reported not to fire. Tried 2026-12-02: all work but F11, which macOS takes for Show Desktop; Step Instruction moves to F7 on macOS. | done | — | #3594 |
| 6 | **The Binder's `+`** always makes a file at the root; the web's `+` acts on the selection, and the web rows carry a `+` for a new stitch. | parity gap | web | #3590 |
| 7 | **Debugger depth.** Step Over / Step Out (the runtime has both), Pause, breakpoints that survive a relaunch (ruled per-project on the web), enable/disable checkboxes, frame selection with per-frame locals, the step diff, watch expressions, editing a value. | parity gap (+ engine gap for watch) | web | no issue |
| 8 | **Fold All / Unfold All.** Only per-fold toggles exist. | engine gap (kit) | web | no issue |
| 9 | **Story Graph while a story runs.** No current-node highlight or visit badges, no knot→stitch clusters, no legend or wheel zoom, and an edge does not open its divert site. | parity gap | web | no issue (#3199/#3139 are the web graph's own rebuild) |
| 10 | **Structural rails** in the gutter, with their tooltip. | parity gap | web | #3646 |
| 11 | **Edit Arguments** (the argument form, ⌘⇧A, and the hover card's button). Value chips have landed. | parity gap | web | #3645 |
| 12 | **The caret line's element type** in the status bar, with the conversion dropdown, plus the inline element picker (⌥↩). The Line ▸ Make … commands exist. | worker query + parity gap | web | no issue |

**Suggested next order**, cheapest first against what the worker already
holds: 4's banner (the closure is already in the mirror) → 8 (a kit-fork
patch) → 7's Step Over/Out and breakpoint persistence (runtime and
settings both ready) → 2 (the compile is memoized on the worker;
`brink_intl` is already a dependency) → 9's overlay (the State View
already reads the position) → 1 (needs a merge widget, the largest piece).

## 1. Surfaces built, and what each leaves out

### The frame — rails, docks, status bar (`shell/src/workspace.rs`, `rail.rs`, `region.rs`, `tool_window.rs`, `notify.rs`)

Built: the ruled rail→dock mapping (no bottom rail), two rails with
start/end groups, tab groups per dock, badges, responsive tiers,
Maximize Editor (⌘⇧E), dock open/width persistence, the notification
service (severities, history, bell), the status bar's lean Script-mode
cells (files, problems → Problems, story state, file, `Ln, Col`), and
Escape from a tool window back to the editor.

| Left out | Kind | Source | Issue | Note |
|---|---|---|---|---|
| Strip drag to re-dock | parity gap | web | #3591 | **The web has it** (`studio-shell/src/strip-drag.ts`, #87). The old inventory row and #3591's body both say "Phase 3 in the web too", which is stale. |
| Per-tool-window maximize (`view.maximize`) | parity gap | web | no issue | Only the editor-wide maximize exists. |
| Panel arrangement persistence | parity gap | web | no issue | Open files, the active file, scrolls and pane widths persist. Script mode's splits and which group a tab sits in do not (the kit's `PanelRegistry`). The web persists groups (`studio-shell/src/editor-persistence.ts`). |
| Status bar: element type + conversion dropdown | worker query | web | no issue | The web reads the caret line's `LineContext` (`ink-editor/src/element-type.ts`, `studio-ui/src/ElementDropdown.tsx`). The worker ships only dialect-classified lines (`Analyzed.cues`). **The old note calling this an engine gap behind #1683 was wrong**: #1683 is the *runtime's* `OutputLine.element.kind`, not the editor's line classification. |
| Status bar: key hints, "file not analyzed" scope note, structural-op indicator | parity gap | web | no issue | `status.keyhints`, `status.scope-note`, `status.structural-op` in `brink-studio/src/mount.tsx`. |
| Notification actions (buttons that dispatch commands) | parity gap | both | no issue | `notify.rs` holds them back because "the Binder's undo stack is not built". That is stale: File ▸ Undo File Operation exists. The Tauri updater's offer is the first real consumer (Install and Restart / Later). |

### Script mode — the Code view (`app/src/code_view.rs`, `document.rs`, `tab_title.rs`)

Built: an inner `DockArea` of documents (tabs, drag between groups,
splits); ✕, middle-click and ⌘W close through one path and the unsaved-
work prompt; `brink.toml`, `dialect.json` and Library files open here;
the Player, Compiled Output and the Story Graph dock as centre tabs.

| Left out | Kind | Source | Issue | Note |
|---|---|---|---|---|
| Group commands: split, focus next group, move tab left/right | parity gap | web | no issue | `studio-shell/src/editor-commands.ts`. The kit does splits by drag; nothing registers them as commands. |
| Execution highlight in Script tabs | parity gap | web | no issue | Write's manuscript paints the played/current/held lines. A Script tab only *follows* (reveals the line), and nothing stays banded (`ink-editor/src/execution-highlight.ts`). |

### Write mode — the manuscript (`app/src/continuous.rs`, `write_view.rs`, `sticky_lines.rs`)

Built: every file in Binder order, virtualised per file, editable on the
shared buffer; chapter-break headers with a file menu; the Files column
(the Binder) and the Structure column, which slide; the crumb; pinned
structure lines; folding; the Read view; the bare-page word/problem
chip; a centred, resizable column; the scroll position kept across
restarts, mode switches and edits (#3689); closing the Player leaves
the view on the story's line, with a "back to where you were" pill
(#3689 case 5, ruled 2026-12-03); the Player beside it (§1, Player).

Nothing in Write mode is a gap against either baseline: the web's
Continuous view is a subset of it. Native-spec residue, not counted
(`docs/gpui-writing-scripting-modes.md` §4): a `+` for Functions and
Globals, back/forward and search in the bar, remembering the sidebar open
across launches, a problems *list* in the sidebar, the sidebar replacing
the Binder in Script mode (W11, ruled "later"), and default keybindings
for the mode switch, Read, Play and the sidebar (R4, deferred).

### The editor itself (`app/src/document.rs`, `navigation.rs`, `rename.rs`, `fixes.rs`, `hover_card.rs`, `signature_help.rs`, `gutter.rs`, `editor_menu.rs`, `auto_close.rs`, `model/src/{tokens,query,scope,cues}.rs`)

Built: per-segment incremental paint for `.ink`; hover (the web's card,
with diagnostics, fixes, Add to dictionary and a running story's
variable values); completions; inlay hints; value chips with the host
manifest's values (#3645, part); colour swatches over `hex_color`
arguments; signature help; diagnostics and prose squiggles; the TODO
band; cue/parenthetical styling and dimmed `INCLUDE`/comment lines; go to
definition, references and rename (F2, with the breakage report and
Force); folding (gutter, editor menu); `cmd-.` code actions (every tier,
whole-source refactors, Extract to Knot/Function); find/replace (the
kit's panel); Line ▸ Make Narrative/Choice/Sticky Choice/Gather/Choice
Body; Toggle Comment (⌘/); Format Document; the Zed-style gutter
(breakpoints, ▶ play-from-here on headers, ghost fold buttons); the web's
right-click menu; sticky lines; auto-close by scope; `[project] indent`;
smart Home; paste re-indent; text zoom (⌘= ⌘- ⌘0).

| Left out | Kind | Source | Issue | Note |
|---|---|---|---|---|
| Fold All / Unfold All | engine gap (kit) | web | no issue | The web has CodeMirror's `foldKeymap` (`ink-editor/src/setup.ts`). The fork now exposes `fold_at`/`toggle_fold_at` but no whole-document fold. |
| Edit Arguments — the argument form (⌘⇧A) and the hover card's "Edit arguments" button | parity gap | web | #3645 | `ink-editor/src/argument-form.ts`, `widget-popover.ts`. Value chips and their value menu landed 2026-10-09. |
| Colour swatch picker | **unverified** | web | #3645 | The 2026-09-07 row said clicking a swatch opens the kit's picker; #3645 says the kit paints the literal with no clickable swatch or tooltip. Not driven in this audit. |
| Structural rails (HIR overlay) and the rail tooltip | parity gap | web | #3646 | `ink-editor/src/hir-overlay.ts`. Styling only (no widgets), per `EDITOR-SWEEP.md`. |
| Out-of-scope banner with *Add INCLUDE*, and the "file not analyzed" note | parity gap | web | no issue | `studio-ui/src/InkFileDocument.tsx` (`isOutOfScope`, per-file dismissal ruled 2026-08-28). The Binder dims such files; the editor says nothing. |
| Out-of-scope completions that insert the `INCLUDE` | engine gap | web | no issue | Lives in `crates/brink-web/src/editor/completion.rs`, i.e. ABOVE `IdeSession`: another member of the stranded set (layering ruling 2026-09-04). It has to move down before the native worker can offer it. |
| Screenplay editing keys (Enter/Backspace/Delete on `@Name:<>` cue lines) | parity gap | web | no issue | `ink-editor/src/keybindings.ts` `handleKey`. Applies wherever the at-cue dialect is on, so `.ink` too. |
| Inline element picker (⌥↩, `editor.insertElement`) | parity gap | web | no issue | The conversion itself is built (`QueryKind::ConvertLine`); the picker is not. |
| Screenplay depth widgets; hanging indent past a sigil | engine gap (kit) | web | no issue | The web uses replace/widget decorations; the kit's wrap indent is whitespace-only. Sigil *hiding* is a ruled drop (§4). |
| Inline rename and inline new-name input | parity gap (shape) | web | no issue | Native uses a dialog. Behaviour is the same; the shape differs. |
| Conflict merge surface (Keep mine / Use disk, side by side) | parity gap | both | no issue | `ink-editor/src/conflict-view.ts`, `studio-ui/src/ConflictMergeView.tsx`, Tauri's `conflict-banner.ts`. The precondition is built (`app/src/watch.rs` adopts a clean buffer and reports a dirty one). There is no merge widget in the kit. |
| Structural moves on the `cmd-.` menu | engine gap | web | no issue | Rechecked 2026-11-28: `brink_ide::code_actions` matches `MoveStitch`/`PromoteStitch`/`DemoteKnot` and never constructs one. The moves are in the symbol menu. |
| `.brink` incremental paint | open ruling | — | #3562 | **`.brink` only.** The segmentation boundary is a language ruling. |

### Player (`model/src/play.rs`, `app/src/player.rs`, `player_stage.rs`, `saves.rs`)

Built: the runtime on the worker, on the debugger's road (ruled
2026-10-09); a line at a time (▶), autoplay (`>>`) with a lookahead status,
skip (`>|`), rewind (`<<`, `|<`; #3665), Stop; the Stage reading (speaker
runs, `[cast]` colours, directions set apart); animated rows; choice cards
(at most half the Player); provenance chips and hover brackets in the
manuscript; NOW-following with the NOW pill; save, load, fork and delete
checkpoints in `.brink/saves/` and the local store; number keys; Play from
here from the gutter, the editor menu, the Binder, Write's Structure
column and the Story Graph (#3627). It sits as a centre tab in Script and
beside the manuscript in Write.

| Left out | Kind | Source | Issue | Note |
|---|---|---|---|---|
| Recompile-while-running replay | done (ruled 2026-12-01; rewind across it ruled 2026-12-03) | web | #3665 | An analysis landing while a story runs on stale sources sends `PlayCommand::Reload`: restart from the same origin, retake the logged choices by index, play on to as many lines past the last one. A failed compile keeps the old story; a lost choice stops the replay with the web's divergence warning. The replay records rewind points, so `<<`/`|<` cross the edit. Native's replay is its own line-level log, not the runtime's turn-level `StorySession` journal the web uses. |
| Several sessions / flows (`story.openSession`, `story.openFlow`, #182/#200) | parity gap | web | no issue | One session per project on the worker. |
| Settings ▸ Player ▸ Reading: font family, line height, measure; Reading aids: show provenance, show choice markers | parity gap | both | no issue | `studio-ui/src/PlayerStyling.tsx`. The font list comes from the Tauri shell (`list_system_fonts`, #3439); a browser cannot enumerate fonts. |
| Settings ▸ Player ▸ External functions (error / off) | parity gap | web | no issue | The web's `set_external_check`. |
| Waking an `await` park | engine gap | — | — | Not reachable: the E052 fence keeps `await` from lowering and `Story::wake_check` is a stub until FS-3r. Neither studio has it. |
| Visual scope for Script mode's Player | open ruling | web | #3592 | The Write-mode revamp is ruled and built. #3592's Script-mode question is unanswered. |

Not gaps: external-function *binding* (neither studio binds externals for a
standalone project; both run fallback bodies), hot-swapping the VM, and
paced auto-reveal (a ruled drop, §4).

### State View — the debugger (`app/src/state_view.rs`, `gutter.rs`)

Built: Where, Globals (with Break on write), Call stack, innermost-frame
locals while paused, Choices, Visits, the RNG, and Breakpoints (F9, the
gutter column, bound/unbound marks, Clear All). Continue (F5, which starts
an idle story), Step (F10) and Step Instruction (F11). A breakpoint on a
choice line holds when that choice is taken. A fault names its site and
leaves its state readable.

| Left out | Kind | Source | Issue | Note |
|---|---|---|---|---|
| Step Over, Step Out, debug Pause | parity gap | web | no issue | `brink-studio/src/debug-commands.ts`. The runtime has the granularities (`brink-runtime/src/debug_control.rs`); `PlayCommand` wires only line and instruction. |
| Breakpoints persist per project across launches | parity gap | web | no issue | Ruled 2026-08-29 ("breakpoints persist per project"; `brink-studio/src/breakpoint-persistence.ts`). Native breakpoints live on `Project` and die with the window. |
| Breakpoint enable/disable checkbox; disable-all | parity gap | web | no issue | `studio-ui/src/DebuggerPanel.tsx`. |
| Flows section, interactive frames (select a frame, scope its locals, band it in the editor), step-diff highlight | parity gap | web | no issue | Same panel (W8/#3301). |
| Live value editing (W16, paused, scalars only) | parity gap | web | no issue | |
| Watch expressions (W17) | engine gap | web | no issue | The web evaluates through `crates/brink-web/src/speculation.rs`, named in the 2026-09-04 stranded set. It must move below `IdeSession` first. |
| F5/F10/F11 on a real macOS keyboard | done | — | #3594 | Tried 2026-12-02 with standard F-keys on: F5, F9, F10, shift-F12 work. F11 is macOS's Show Desktop, so Step Instruction is F7 on macOS (ruled 2026-12-02). |

### Program Explorer (`model/src/program.rs`, `app/src/program.rs`, `treemap.rs`)

Built: Structure, Lines, Disasm (coloured by the `.inkt` lexer), Size with
the squarified treemap, cross-view jumps, the executing-container mark,
Reveal in Program Explorer from the editor (#3657), "open .inkt", and the
stale-program banner.

| Left out | Kind | Source | Issue | Note |
|---|---|---|---|---|
| Row-level executing-instruction mark at rest | — | — | — | A story at rest sits one past its container's last instruction, so the container is marked, not a row. `stepi` exists now, so the row mark shows while stepping. Not a gap against the web. |
| A pop-out window, and the visual scope | open ruling | — | #3592 | |

### Compiled Output (`app/src/compiled_output.rs`, `model/src/compiled.rs`) and Output log (`app/src/output_log.rs`)

Built: the read-only `.inkt` tab with highlighting, find and Go to
Source; the log with timestamps, severity filters, Copy, rows that open
their file, and the timings the lean status bar dropped.

| Left out | Kind | Source | Issue | Note |
|---|---|---|---|---|
| Output rows for a config write, a format run, a fix-all | parity gap | web | no issue | Still silent; #2935 is the web's coalescing policy. |

### Story Graph (`model/src/graph.rs`, `app/src/graph_layout.rs`, `story_graph.rs`)

Built: the worker query over `brink_ide::story_graph`, a layered layout
that keeps unreachable knots, painted edges coloured by kind, pan by drag,
zoom by buttons, a click that opens the declaration, and the shared
knot/stitch menu on nodes.

| Left out | Kind | Source | Issue | Note |
|---|---|---|---|---|
| Live overlay: the current node and visit-count badges | parity gap | web | no issue | Studio-shell-spec §4.1. The State View already reads the position and the visits. |
| Knots collapsed by default, expanding into stitch clusters, ×N folded edges | parity gap | web | no issue | Native draws every knot and stitch flat. The web's collapse is also its unbounded-growth cap. |
| Legend, wheel zoom | parity gap | web | no issue | |
| Following an edge to its divert site | parity gap | — | no issue | The edge carries its first site. **The web does not have this either**; listed because the module doc names it as next. |

### Binder (`app/src/binder.rs`, `file_menu.rs`, `symbol_menu.rs`, `files.rs`, `knots.rs`, `structural.rs`, `model/src/binder_order.rs`)

Built: Files and Structure modes, the fill rule, the entry mark, closure
dimming, diagnostic marks, drag to reorder and move (`.binder.json`),
multi-select, filter, keyboard, the Library (`std/`, read-only); the web's
file/folder menu and knot/stitch menu, one builder each; new file and
folder, rename and delete (with `INCLUDE` rewrites behind the breakage
gate, #3656), New Knot/Stitch, promote/demote, Undo File Operation; Play
from here.

| Left out | Kind | Source | Issue | Note |
|---|---|---|---|---|
| The header `+` acts on the selection; rows carry a `+` for New Stitch | parity gap | web | #3590 | Native's `+` always emits `NewFile { folder: "" }`. |

### Problems, TODOs, Search (`app/src/problems.rs`, `todos.rs`, `search.rs`)

Built, all three, to the web's rulings: Problems with canonical order,
grouping, severity buckets, the prose bucket, per-row Fix, Fix all safe,
and the web's row menu (every fix with its tier, four suppression scopes,
Configure); TODOs with grouping, tag chips, the leaving row and the band;
Search with the 1000-match cap, editable cards, the frozen snapshot,
Replace / Replace All, references mode (shift-F12) and the context knob.

Nothing found missing against either baseline. `problems.rs`'s "Not
ported yet" and `search.rs`'s "Held back" sections are both stale (§7).

### Commands — palette, menus, keymap (`shell/src/commands.rs`, `palette.rs`, `menus.rs`)

Built: one registry; the palette; the menu bar generated from it (native
on macOS with the App and Window menus, in-window elsewhere); rebinding
with displacement; per-theme commands; Open Recent as a submenu.

| Left out | Kind | Source | Issue | Note |
|---|---|---|---|---|
| Help ▸ Brink Documentation, Report an Issue… | parity gap | Tauri | no issue | Native Help holds Keyboard Shortcuts (and About off the Mac). |
| View ▸ Enter Full Screen | **unverified** | Tauri | no issue | Tauri adds the predefined item. Not in `menus.rs`; whether AppKit inserts one on its own under gpui was not checked. |
| `cmd-shift-<digit>` chords | platform | — | — | Cannot match on Linux; do not bind them. |

Shape note, not a gap: ⌘S saves every dirty file. The web splits
`file.save` (focused) from `file.saveAll`; closing a tab saves just that
file.

### Settings (`shell/src/settings*.rs`, `app/src/settings_*.rs`)

Built — App: Appearance (themes, font sizes, gutters, inlay hints, format
on save), Editor (open-in mode, auto-close, fix on save), Player (follow,
autoplay pace, save location, font size), Spelling & Grammar, Keymap. Project: General (name, entry, conventions,
dialect, types, drafts), Formatting, Diagnostics (with `[fix]`), Prose,
Conventions, Cast. Creating `brink.toml` from a notice.

| Left out | Kind | Source | Issue | Note |
|---|---|---|---|---|
| Player ▸ Reading / Reading aids / External functions | parity gap | both / web | no issue | See the Player table. |
| Formatting: tabs vs spaces | ruled drop (2026-12-01) | — | no issue | Spaces only; the disabled row is removed. |
| Diagnostics: prose codes | open ruling | — | no issue | A prose lint has no code and `[prose]` has no per-rule key; listing them needs a config schema. The web does not list them either. |
| Settings ▸ Updates | distribution | Tauri | — | §3. |

### Themes, the shared buffer, the disk (`shell/src/theme.rs`, `app/src/project.rs`, `watch.rs`)

Built: the five studio themes from the same tokens; one canonical text
per file; dirty tracking and save; watching the disk (clean buffers adopt
a change, dirty ones keep the buffer and report it); the host manifest
followed on disk, inside or outside the root (#3687).

Gaps: only the conflict merge surface (see the editor table).

### Landing, windows, lifecycle (`app/src/landing.rs`, `closing.rs`, `shell/src/settings.rs`, `crash_log.rs`)

Built: the landing window (New Project…, Open… a `.ink` or `brink.toml`,
recents with badges, reopen-last honoured only after a clean exit); one
window per project, so several projects can be open at once; Close Project
(⌘⇧W), which brings the landing back after the last window; the Dock
icon's reopen; Save / Don't Save / Cancel on close and quit; the window
named by `[project] name`; a panic log under the settings folder; a path
on the command line opened by its door.

The Tauri-shell surfaces this does not cover are §2.

## 2. The Tauri desktop app — shell surfaces

Everything `packages/brink-desktop/` adds around the studio frontend.

| Tauri has | Native | Kind | Issue | Note |
|---|---|---|---|---|
| **Export Story (`.inkb`)…** (D3, #2391): compile, then a save dialog | missing | parity gap | no issue | `src/export.ts`. The worker's memoized compile already produces the bytes. |
| **Export XLIFF…** (D3, #2392): the compiled artifact through `exportXliff`, then a save dialog | missing | parity gap | no issue | `src/export-xliff.ts`. `brink_intl` is already linked (the Program Explorer's Lines view). Locale compile and regenerate are future work in Tauri too. Never from `.ink.json` (house rule). |
| **File associations** `.ink`/`.brink` (`bundle.fileAssociations`, D3, #2393), plus the OS open-file event: focus the file in place when it is inside the open project, else open its project | missing | distribution | no issue | Needs a bundle (§3) and gpui's open-URLs hook. `main.rs` reads only `argv[1]`. |
| **Autosave**: a 2-minute ticker saves all dirty files (#2403) | missing | parity gap | no issue | Ruled 2026-12-01: a real save every 2 minutes, on by default, behind a setting. With autosave on, close and quit save silently; the 2026-10-03 prompt appears only with it off. |
| **Backup ring**: crash-protection snapshots of dirty buffers every ~500 ms into app data (#154, `append_backups`) | missing | parity gap | no issue | Write-only in Tauri too: nothing restores from it in the UI. Ruled 2026-12-01: the native app builds the restore UI. |
| **Updater** (`tauri-plugin-updater`, minisign key, `desktop-latest/latest.json`), "Check for Updates" in the App menu, the update offer as a notification with actions | missing | distribution | no issue | §3. |
| **Web-bundle OTA channel**, Settings ▸ Updates (policy enum, version picker, pinned), Help ▸ Revert to Previous Editor Version | n/a | ruled drop (OTA) + open ruling (policy) | #3686 is Tauri's own | The channel carries web assets only, by construction (`desktop-ota-spec.md`: "OTA for anything native" is out of scope); a native app has no web bundle to ship. Whether the native updater needs the *policy* half (channels, pinning, rollback) is unruled. |
| **macOS Dock Quit** bypasses the guarded quit | same hole | parity gap | #2400 | gpui's macOS backend implements only `applicationWillTerminate`, so Dock Quit skips the prompt (`closing.rs`). Both apps share the gap and the fix shape (`applicationShouldTerminate:` → `NSTerminateLater`). |
| Help ▸ Brink Documentation, Report an Issue… | missing | parity gap | no issue | |
| View ▸ Enter Full Screen | unverified | parity gap | no issue | |
| System-font list for the Player's reading face | missing | parity gap | no issue | See the Player table. |
| Recents (capped, deduplicated, pruned on a failed open), New Project, the file-anchored Open, reopen-last after a clean exit, the window titled by `[project] name`, a host manifest outside the folder (#3693), the macOS spellchecker | **built** | — | — | Native equivalents in `landing.rs`, `settings.rs`, `watch.rs`, `model/src/prose/macos.rs`. |
| One window, one project | native allows several | — | — | The native app exceeds the baseline. |

## 3. Distribution — what Tauri's bundler and pipeline gave for free

`crates/brink-gpui` builds one cargo binary (`brink-gpui`, version
`0.0.0`, `publish = false`). Nothing packages it.

| Item | Tauri today | Native | Issue |
|---|---|---|---|
| App bundle: `.app` with `Info.plist`, bundle identifier, icons, product name | `tauri.conf.json` (`dev.brink.studio`, "Brink Studio", `icons/`) | none; the menus say "brink" (`APP_NAME`) | no issue |
| Document types / UTIs for `.ink`, `.brink` (`CFBundleDocumentTypes`, the Windows and Linux equivalents) | `bundle.fileAssociations` | none | no issue |
| macOS signing + notarization; Windows ships unsigned | `desktop-release.yml`, `scripts/release-desktop-local.sh` | none | no issue |
| Release workflow and versioning (`desktop-v*` tags; `tauri.conf.json` `version` is the source of truth) | yes | none | no issue |
| Updater with a signed manifest | `tauri-plugin-updater` | none; ruled 2026-12-01: `cargo-packager-updater` first, a Zed-style updater as the fallback, and the first native release arrives through the Tauri updater in place | no issue |
| Multi-OS artifacts (macOS-arm64, Windows, Linux) | yes | built and run only on macOS, plus headless Linux early on; Windows never tried | no issue |
| A CI lane that builds and tests the app | `desktop-smoke.yml`, `desktop-bundle-smoke.yml` | **none** (§5) | no issue |
| Migrating an existing Tauri install: identity, settings, recents, local saves | n/a | settings live in `…/Application Support/brink-studio`; Tauri's app data is `…/dev.brink.studio`. Nothing carries recents, theme or keymap over | no issue |
| Headless screenshots off macOS | n/a | the harness renders only through Metal | #3692 |

## 4. Ruled drops — out of scope by a maintainer ruling

| Dropped | Ruling | Note |
|---|---|---|
| Embedding-host APIs: `StudioApi`, the embedder extension API (studio-shell-spec §8), host panels, host gutter markers (`host-gutter.ts`, #343), host-registered inline-markup rules (`inline-markup.ts`), `set_host_manifest` from an embedder | "Nothing embeds the native (gpui) studio", 2026-10-08 | A standalone studio gets its host vocabulary from `[host] manifest` in `brink.toml` (2026-10-09) instead. `inline-markup.ts` ships zero rules of its own. |
| Mobile (iOS/Android) | "The GPUI-native app is the destination", 2026-09-04, consequences accepted | GPUI forecloses it; the 2026-08-06 Tauri ruling kept Tauri partly for this. |
| The web-bundle OTA channel | `docs/desktop-ota-spec.md` ("OTA for anything native" out of scope) | No web bundle exists to update. The policy question is §6. |
| Single File view | 2026-10-03, two modes | |
| The hamburger menu | 2026-10-03, a real menu bar on every platform | |
| Settings as a document tab; `brink.toml`'s raw text inside Settings | 2026-08-27 (modal), 2026-09-05 (the file opens in the editor) | |
| Silent save on close/quit when autosave is off (Tauri D2, #2444) | 2026-10-03, Save / Don't Save / Cancel; narrowed 2026-12-01 | With autosave on (the default) close and quit save silently, as Tauri does; with it off, the prompt. |
| Paced auto-reveal (whole turns at a cadence) | 2026-10-09, "The native player advances a line at a time" | `>>` is the pacing. |
| Settings ▸ Debugging (the debug-info toggle) | 2026-12-02, "The native studio always compiles with debug info" (confirming what was inferred from 2026-10-09) | The play compile sets `emit_debug_info: true` unconditionally. |
| Hiding screenplay sigils (`@`, `:<>`) | 2026-09-04 (`EDITOR-SWEEP.md`: "that hiding can go") | Sigils recede instead. |
| The bottom rail; two sections per dock | 2026-09-04, region model | |
| Tab cycling element types | 2026-08-24 (stripped on the web too) | |

Also not gaps: `OverlayPersistence` (no production instance on the web,
#2483), `doc-string.ts` (a per-state document-string memo for perf, not a
feature; the old "doc strings" row misread it), and `explain_match` (no
studio UI on the web either, #2377).

## 5. Cross-cutting

- **No CI lane** builds, tests, lints or formats this workspace. It is in the
  root `exclude`, and every PR gates by hand. Ruled 2026-12-01: Linux
  tests on every PR touching it, plus a required macOS lane that opens a
  real Metal window (§6, item 3).
- **The editor acceptance gate has not moved down** onto `IdeSession`, which
  the 2026-09-04 layering ruling requires. It still lives in
  `crates/brink-web/src/editor/acceptance_gate.rs`.
- **The stranded set is not empty.** Above `IdeSession`, in `brink-web`:
  `speculation.rs` (blocks watch expressions) and out-of-scope completion
  in `editor/completion.rs` (blocks auto-`INCLUDE`). `program_model` and
  drafts have moved down.
- **The dialect golden corpus is still mirrored by hand** between
  `brink-ide::dialect_infer` `tests::CORPUS` and
  `packages/dialect/src/__tests__/infer-corpus.ts`. The ruling allows the
  mirror, but a case added to one must be added to the other.
- **The spec's benches are not in the repo** (HANDOFF "Things that will
  bite you").
- **The headless harness is the verification road** (2026-10-03).
  Screenshots are macOS-only (#3692). The leak canary is live again (#3628
  closed).
- **Prose**: casing in the project dictionary is unruled for Harper (#3253;
  macOS's case-insensitive match is ruled acceptable, 2026-10-08), and cue
  names are not harvested on the native surface (#3252, **`.brink`
  only**, engine gap).

## 6. Open rulings this inventory waits on

1. **#3562**: where a `.brink` file's segment boundary falls (**`.brink`
   only**).
2. ~~**Formatting: tabs vs spaces.**~~ — ruled 2026-12-01: spaces, no setting; the disabled row is removed.
3. ~~**CI**~~ — ruled 2026-12-01: Linux tests (`model`, `shell`, format,
   clippy) on every PR touching the crate, plus a required macOS lane
   that builds the app and opens a real Metal window.
4. **#3592**: the Script-mode Player's visual scope, and whether the
   Program Explorer pops out into its own window.
5. ~~**#3594**~~ — ruled 2026-12-02: Step Instruction is F7 on macOS; the other debug keys stand.
6. ~~**Recompile while a story runs**~~ — ruled 2026-12-01: replay the
   choice log on the new program, as the web does (§1 row). Built
   2026-12-03, with rewind reaching back across it.
7. ~~**Crash protection**~~ — ruled 2026-12-01: autosave as a real save
   every 2 minutes (a setting, on by default), a backup ring with a
   restore UI, and the close prompt only when autosave is off.
8. **Distribution**: whether the OTA's policy half (channels, pinning,
   rollback) carries over, and migrating Tauri users' settings, recents
   and saves (copy on first launch, or nothing). Ruled: platforms (macOS
   first, all three at cutover, 2026-11-28); identity and the updater
   (take over "Brink Studio" in place via the Tauri updater, then
   `cargo-packager-updater`, falling back to a Zed-style updater of our
   own, 2026-12-01).
9. **Diagnostics ▸ prose codes**: whether `[prose]` grows per-rule keys.
10. **#3664**: keeping Apple Intelligence grammar off intentional dialect.
11. **#3253**: dictionary casing for Harper.

Ruled since the last true-up, and closed here: Player placement (W7,
2026-10-03); the host vocabulary for a standalone studio (`[host] manifest`,
2026-10-09), which lit up value chips and swatches.

## 7. Issue ledger and stale records

**Built, issue still open** (candidates to close; verify first):
#3645 is part-built (value chips). #3627 and #3687 were verified and
closed 2026-12-03; #3665 and #3689 close with their last rulings (rewind
across an edit, and case 5), built 2026-12-03.

**Gaps with no issue**: every "no issue" row above. The largest are the
conflict merge surface, export (`.inkb`/XLIFF), crash protection, the
out-of-closure banner and completions, the debugger depth items,
breakpoint persistence, Fold All, the Story Graph overlay and clusters,
the element-type status cell and picker, and the whole of §3.

**Stale records found in this audit** (the code wins):

- `app/src/problems.rs` "Not ported yet" lists the prose bucket, Fix
  buttons and the suppress menu; all three are built.
- `app/src/search.rs` "Held back" lists references mode and the context
  knob; both are built.
- `app/src/program.rs` says the executing-instruction overlay and `stepi`
  "wait on the debugger"; both are built.
- `app/src/state_view.rs` says "It reads; it does not step"; stepping,
  breakpoints and break-on-write are built.
- `shell/src/notify.rs` says "the Binder's undo stack is not built"; it is.
- `HANDOFF.md`: "Open-project is a CLI argument only. No file dialog, no
  recents"; "Story graph, debugger, Output/Compiled Output/Program Explorer
  — all out of the ruled first slice"; the branch, draft PR and "23 tests"
  figures. All superseded.
- #3591's body and the old inventory say strip drag is "Phase 3 in the web
  too". The web has it (`studio-shell/src/strip-drag.ts`).
- The old inventory's element-type row cited #1683 (the runtime's line
  kind) as the blocker; the editor's element type comes from `LineContext`.
- The old inventory's "Argument widgets, doc strings" row: `doc-string.ts`
  is a perf memo, not a feature.
- The old inventory's header said "trued up 2026-09-06" while its rows ran
  to 2026-10-03.
