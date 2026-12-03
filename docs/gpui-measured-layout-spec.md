# Measured layout: exact text heights without building editors

Status: **specced, not built** (rulings in the decision log, 2026-12-03:
"Text heights come from one headless measurer in the kit", "The
manuscript's list is exact through cheap placeholder items", "Large-project
layout is held to a recorded budget").

## 1. The problem

The manuscript (`crates/brink-gpui/app/src/continuous.rs`) is one gpui
`List` over every file of the project. Only files near the view get a real
editor. That is what makes a large project open quickly, and it is staying.
But several features need to know where text sits in files that have no
editor:

| Consumer | What it needs | Today |
|---|---|---|
| Wheel scrolling | every item's height | gpui counts an unrendered item as **zero**, so a fast scroll skips whole files never seen |
| The scrollbar thumb | total height | the thumb resizes and jumps as files render |
| The file marks | each file's start | they slide as files render |
| Restoring the saved position at open | the y of a line in one file | a line-count estimate, then a jump once the file renders, hidden behind the open cover |
| The overview ruler (next) | the y of any line in any file | not built; would need a fourth local estimate |

Every fix so far guessed heights in its own place: `height_estimates`,
`refresh_scroll_heights`, `place_estimated` and `ManuscriptScroll`'s model.
The guess uses line counts, which ignores soft wrap, and on a real project of
long prose lines it is wrong by thousands of pixels per file. This spec
replaces those guesses with one exact source that every consumer reads.

## 2. What already exists to build on

- **The kit's editor wraps with gpui's own `LineWrapper`**
  (`gpui-kit crates/base/src/input/editor/display_map/text_wrapper.rs`:
  `TextWrapper`, `measured_wrap`, `monospace_wrap`, `fast_wrap`). Wrapping
  depends on the text, font, font size, wrap width, wrap indent and tab
  size, plus inline metrics (inlay chips). It does not depend on an editor
  existing.
- **Every row in a section is the same height**: the mono font size times
  `LINE_HEIGHT_FACTOR` (1.5). A section's height is its display rows (wrapped
  rows less folded rows) times that, plus `SEPARATOR_HEIGHT`, plus `lead`
  (the first file's head room), plus `TRAILING_ROWS` on the last file. If the
  row count is exact, the height is exact.
- **The project holds every file's text in memory from open**
  (`Project::loaded_source`), so the measurer has all its input up front.
  It never has to read from disk.
- **gpui-pre 0.3.14's `ListState` already has what exact lists need**, so
  there is no fork:
  - `measure_all()` lays out every item once, on the first layout and again
    whenever measurement is reset: on a width change, `reset`, or
    `remeasure_items`.
  - `set_item_measurement_readiness(pred)`: a measurement reported not
    ready is kept as a size hint and retried on later layouts. Hints count
    in the list's height summary, so the wheel and the thumb use them.
  - `remeasure_items(range)` re-measures items while keeping the scroll
    anchor. The manuscript's `remeasure_sections` uses `splice` today, which
    drops the measurement and needs the scroll put back by hand.
  - The kit already implements `ScrollbarHandle for ListState`
    (`gpui-kit crates/base/src/scrollbar.rs`).

## 3. Design

### 3.1 The kit: a headless measurer (kit change, pinned rev bump) — BUILT

Kit commit `bb75e698` ("input: measure wrapped text without an editor") adds,
to the kit's already-public `DisplayMap` (the editor's own wrap and fold map):

```rust
pub struct WrapSettings { pub font: Font, pub font_size: Pixels,
                          pub wrap_width: Option<Pixels>,
                          pub wrapping_indent: WrappingIndent, pub tab_size: usize }
impl DisplayMap {
    pub fn measuring(text: &Rope, settings: &WrapSettings, cx: &mut App) -> Self;
    pub fn wrap_settings(&self) -> WrapSettings;
    pub fn set_wrap_settings(&mut self, settings: &WrapSettings, cx: &mut App);
}
```

- **What the measurer is.** It is the editor's own `DisplayMap` and
  `TextWrapper`, not a reimplementation or a per-line function. So it is
  the same wrapping code by construction. It also inherits three things for
  free:
  - **Width reuse.** On a width change, only lines whose breaks move are
    re-wrapped (`set_wrap_settings`).
  - **Folds.** `set_fold_candidates` and `set_folded` are already public, so
    folds can be set on it.
  - **Positions.** `buffer_line_to_display_row` gives `line_y` directly.
- **The tests.** Two kit tests check it against real editors:
  - `a_measuring_map_wraps_as_the_editor_draws` draws a soft-wrapping,
    folding editor at three window widths. At each width it asserts that a
    measuring map built from the editor's `wrap_settings()` has the same
    rows for every line, and the same total. The corpus covers prose, an
    indented continuation, tabs, CJK, an over-long word and empty lines.
  - `a_measuring_map_rewraps_on_new_settings_as_if_built_fresh` checks that
    the width-reuse path matches a fresh build.

  Both tests fail if the measuring width is off by 20px, which shows they
  are sensitive to drift.
- **Not covered.** Inline metrics (inlay chips) are not inputs; §3.4 covers
  them.

### 3.2 brink: the layout cache

A new module, `crates/brink-gpui/app/src/layout_cache.rs`. One per
manuscript.

- **State.** One measuring `DisplayMap` per file, with that file's fold
  state mirrored onto it, plus its row total.
  - **Where the wrap settings come from.** The cache takes them from
    `wrap_settings()` on a section editor that has laid out. It does not use
    a brink copy of the editor's gutter arithmetic (the editor wraps at
    element width minus line numbers minus `RIGHT_MARGIN`). Every section
    has the same text column, because the gutter digits are fixed. So any
    laid-out section's settings hold for all of them, and drift is
    impossible by construction. Some section has always laid out by the
    second frame of an open.
  - **When the settings change.** A change to the settings read off a
    section (resize, font, tab size) marks every file stale.
  - **Memory.** A measuring map holds a copy of its file's text and one wrap
    record per line, the same as an editor does. That is roughly 100 bytes
    per line, about 50 MB at the bench's 500,000 lines. If the bench shows
    that is too much, maps far from the view are reduced to a row-count
    vector and rebuilt when needed. This is decided from the slice 4 numbers.
- **Queries.**
  - `file_rows(i)`.
  - `item_height(i)`: rows less folded rows, times the line height, plus the
    separator, lead and trailing rows.
  - `line_y(i, line)`: the y of a line within its item, from a prefix sum,
    built when first asked for and dropped on edit.
  - `is_exact(i)`.
- **Invalidation.**
  - *An edit* re-measures only the changed lines. The editor's change event
    already carries the range.
  - *A change to the wrap settings* re-wraps every file through
    `set_wrap_settings`. Only lines whose breaks move are re-wrapped.
  - *A fold* changes `item_height` without re-measuring. The cache reads the
    fold cell the manuscript already keeps (`folds`).
  - *A file added or removed* comes through the project's file list, as the
    list's own `reset` does today.
- **Scheduling.** Stale files are re-measured in this order: those in or
  near the view first, then outward. The work is time-sliced on the
  foreground, about 4 ms per frame, because the wrapper needs the text
  system through `App`. If gpui's text system proves usable from a
  background task, the bulk pass moves there; that is an implementation
  finding, not a ruling. Monospace ASCII lines take the kit's arithmetic
  path, so prose in a monospace font costs little more than a scan of the
  text.

### 3.3 The manuscript's list

- Built with `ListState::new(..).measure_all()`, plus a readiness predicate
  that answers `cache.is_exact(i)`.
- **The render closure** builds a real section editor when the item is
  within the overdraw distance of the view, as today. Otherwise it builds
  `div().h(cache.item_height(i))`. The predicate leaves an estimated item
  provisional, so gpui keeps retrying it, and the hint tightens as the
  cache fills in.
- **When the cache changes a height** for an item off screen, the manuscript
  calls `list.remeasure_items(i..i+1)`. The anchor holds, so the text in
  view does not move.
- **On screen, the real editor's height is what gpui measures,** as now.
  Any difference from `cache.item_height(i)` is counted. With no inlays in
  the file, a difference is a measurer bug: a debug assertion in tests and
  a log line in release builds.
- **Deleted:**
  - `height_estimates`, `refresh_scroll_heights`, `place_estimated`;
  - the estimate model in `ManuscriptScroll` (it shrinks to `ListState` plus
    the drag flag the label needs);
  - the `splice`-and-restore dance in `remeasure_sections`.
- **The wheel** goes back to gpui's own `ListState::scroll`, which is now
  right. No takeover. The scrollbar is the kit's stock `ListState` handle.
- **Open.** The saved position is a `ListOffset` from `cache.line_y`, set
  before the first frame, so it lands exactly with no jump. The bar and the
  file marks stay hidden until every file is exact: one complete measuring
  pass before they show, as the maintainer asked. The open cover drops as
  soon as the view's own files are placed. It does not wait for the
  whole-project pass.

### 3.4 Where it cannot be exact, and what happens there

- **Inlay chips** widen the text they sit in, and the cache does not know
  about them. A file's measurement is corrected when its editor renders: the
  visible item's real height wins, and the anchor holds. In a project with
  many value chips, the thumb can still settle slightly as files are seen.
  Feeding chip widths into the cache is a follow-up, worth doing only if
  this is visible in use.
- **Folds** are exact, because §3.2 reads the fold cell.
- **A resize** makes every height stale at once. Until the pass catches up,
  items keep their old-width height as a provisional hint. The view's own
  files are exact on the first frame, because they are real editors, and the
  thumb settles within the pass.

### 3.5 Who else uses it

- **The overview ruler (next):** each mark's track position is the item's
  start (prefix of `item_height`) plus `cache.line_y`. Problems,
  breakpoints, the story's NOW line and search hits all position the same
  way.
- **The file marks** read item starts from the list (now exact), not a model
  of their own.
- **Not now:**
  - Search-result cards and the Player transcript get the same placeholder
    pattern only if they show the same symptom.
  - Script's single editor measures itself and needs none of this.

## 4. Verification

- **Kit (done):** the two tests in §3.1.
- **brink, cache against editors:** for every file of a multi-file fixture,
  at three window widths, `cache.item_height(i)` equals the height of a
  real section in the headless harness. This test keeps the two from
  drifting.
- **brink, behaviour:**
  - `the_wheel_does_not_skip_a_file_never_seen` (in the worktree today,
    failing) passes.
  - Opening at a saved position deep in a long file shows that line on the
    first frame, with no later jump.
  - The thumb's size and the marks' positions do not change between the
    first frame after the pass and a frame after scrolling through every
    file.
  - A resize keeps the line at the top of the view in place.
- **Budget (decision log, "held to a recorded budget"):**
  - The fixture is a synthetic project of 1,000 files and 500,000 lines,
    generated with invented prose and no real project's text.
  - The bench records three numbers: open to complete exact layout; the
    longest frame during a live resize; and resize to complete
    re-measurement.
  - The first run's numbers are recorded here, and the budget is set from
    them.

## 5. Slices

1. **Kit:** `DisplayMap::measuring` and `WrapSettings` plus the agreement
   tests. Done in kit commit `bb75e698`, which is not pushed yet. Bump the
   pinned rev in `crates/brink-gpui/Cargo.toml` once it is pushed.
2. **Layout cache (done):** `app/src/layout_cache.rs`, driven from
   `ContinuousView::sync_layout`, with the settings read after layout off
   the top section. Its test, `the_layout_cache_matches_every_section`,
   compares every file against its drawn section at three column widths,
   after an outside edit to a file never drawn, and with a fold. A width
   drift, ignored edits or unmirrored folds each fail it. What the slice
   was to build: the module, settings read off a laid-out section, the
   edit/fold/width invalidation, the scheduler, and the cache-against-editors
   test.
3. **Manuscript on placeholders (done).** `manuscript_list` builds the
   list with `measure_all` and a readiness check against the cache. Files
   outside `near_items` draw as blocks of their exact height, and so does
   the caret's file, which is always a real section. `the_wheel_does_not_skip_a_file_never_seen`
   and `the_scrollbar_marks_do_not_move_as_files_are_drawn` pass. As built:
   - **One hidden bug.** The wheel skip was not only the list's
     zero-height items. `remeasure_sections` read rows off a section built
     in the overdraw that had never laid out. Such a map holds no wrapped
     text, so it reported one row and the item measured 113px. A section's
     rows now come from its editor only when the editor has laid out with
     the cache's settings, and from the cache otherwise.
   - **The marks** read the same per-item heights the placeholders use.
     gpui exposes no per-item start, and these heights are the list's.
   - **`place_estimated` stays** as the first-frame bootstrap at open.
     Before any section has laid out there are no wrap settings to measure
     with. It only ever runs under the opening cover, and the place is
     corrected from the cache's `line_row` within a frame or two.
   - **A kit performance bug** surfaced (its fix is §6). The kit's
     monospace table was all-or-nothing, and CoreText's Menlo at 14px
     drifts 2px from it at 4,096 mixed characters while matching exactly at
     1,023. So every wrap probe was shaped: about 0.9s per 300-line file in
     a debug build, for the editor as much as for the cache.

   What the slice was to build:
   - `measure_all` plus readiness, the placeholder render, and
     `remeasure_items`;
   - delete the estimate model;
   - the wheel test passes;
   - bar and marks gated on a complete pass;
   - open placement through `line_y`.

   The scrollbar branch (`bronch/gpui-write-scrollbar`) lands after this
   slice, on top of it, rather than shipping the estimate model first.
4. **Bench:** the synthetic project generator and the three numbers,
   recorded.
5. **Overview ruler:** separate, on the same marks layer (decision log,
   "Write mode gets a scrollbar with file marks").

## 6. Kit fix: the monospace table keeps the lengths that match

Kit change (local, not yet pushed or pinned). Font detection now keeps the
table up to the longest checked length where shaping matches it exactly,
with a floor of 256 characters, and shapes longer prefixes. Before, a
mismatch at any length dropped the table altogether. Menlo at 14px keeps
1,023 characters, which is far more than a wrapped row needs. Measuring the
same 300-line file goes from about 920ms to about 4ms in a debug build,
with identical rows. Every soft-wrapping editor gains the same.

## 7. Open, for the implementer to report rather than decide

- Whether gpui's text system can be used from a background task. If it can,
  the bulk pass moves off the foreground (§3.2).
- Whether Read view's prose face changes the wrap inputs (font, width). If
  it does, the cache's key includes the view's face and the view change
  marks every file stale, like a font change.
- How large the inlay correction is on a real project with chips showing
  (§3.4). It decides whether feeding chip widths into the cache is worth a
  follow-up.
