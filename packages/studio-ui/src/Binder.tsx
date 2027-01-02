import React, { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Overlay } from "@brink/studio-shell";
import { useStudioStore, useStudioStoreApi } from "./StoreContext.js";
import { isOutOfScope } from "./InkFileDocument.js";
import {
  BinderContextMenu,
  type ContextMenuAction,
  type ContextMenuTarget,
} from "./BinderContextMenu.js";
import { dispatchSymbolAction } from "./symbolMenuActions.js";
import type { Diagnostic, FileOutline, DocumentSymbol } from "@brink/wasm-types";
import { isOutsideFolder } from "@brink-lang/editor";
import type { TabTarget } from "@brink/studio-store";
import {
  EMPTY_BINDER_ORDER,
  orderChildIds,
  type BinderOrder,
} from "@brink/studio-store";
import {
  BrinkFileIcon,
  BrinkFileDraftIcon,
  BrinkFileEntryIcon,
  BrinkFileEntryOutlineIcon,
  BrinkFileFilledIcon,
  CollapseAllIcon,
  ExpandAllIcon,
  FilePlusIcon,
  FilesModeIcon,
  FolderPlusIcon,
  FolderFilledIcon,
  FolderIcon,
  FolderOpenIcon,
  FunctionIcon,
  DotsIcon,
  GearIcon,
  ErrorMarkIcon,
  KnotPlusIcon,
  StitchPlusIcon,
  GrabHandleIcon,
  WarningMarkIcon,
  KnotFilledIcon,
  KnotIcon,
  LibraryIcon,
  SearchIcon,
  StitchIcon,
  StructureModeIcon,
} from "./icons.js";

// ── Icons (#3037: currentColor SVGs from icons.tsx — the glyph
//    characters this section used to hold are gone by ruling) ─────────

/** Synthetic row key for the Library section's own collapse toggle \u2014 distinct
 *  from any real file/folder key (which never contain a NUL byte). */
export const LIBRARY_ROW_KEY = "\u0000library";

/** The same for the files that the story includes from outside its folder. */
export const OUTSIDE_ROW_KEY = "\u0000outside";

/** Prefix applied to a mounted folder's own key so it never collides with the
 *  identically-named real-project folder key in the shared `collapsed` set. */
function libraryFolderKey(folderKey: string): string {
  return `${LIBRARY_ROW_KEY}:${folderKey}`;
}

/** The v2 icon element for a row kind (#3037). Tinting stays with the
 *  `.brink-binder-icon-*` classes ({@link iconClass}) — these render in
 *  `currentColor`. The icon IS the expansion indicator (Zed-style, no
 *  chevrons), and the FILL carries the state (ruled 2026-08-23):
 *  **filled = collapsed with content inside; outline = expanded or a
 *  leaf.** Folders additionally switch to the open-folder silhouette
 *  when expanded. */
function iconElement(
  kind: string,
  isFunction = false,
  expandable = false,
  expanded = false,
  draft = false,
  entry = false,
): React.ReactElement | null {
  const filled = expandable && !expanded;
  switch (kind) {
    case "folder":
      if (expandable && expanded) return <FolderOpenIcon />;
      return filled ? <FolderFilledIcon /> : <FolderIcon />;
    case "file":
      // A draft is drawn provisionally rather than filled/outline
      // (decision log 2026-08-27): the fill rule encodes expansion state,
      // which a file row does not have, so the variant is free here.
      // Entry before draft: they cannot co-occur (the entry is reachable
      // from itself, and "reachability wins" makes a reachable file no
      // draft at all), but the order states which fact would win.
      //
      // The entry obeys the same fill rule as every other row — the brand
      // mark when collapsed over content, the outline-with-inlaid-divert
      // when expanded or empty.
      if (entry) return filled ? <BrinkFileEntryIcon /> : <BrinkFileEntryOutlineIcon />;
      if (draft) return <BrinkFileDraftIcon />;
      return filled ? <BrinkFileFilledIcon /> : <BrinkFileIcon />;
    case "knot":
      if (isFunction) return <FunctionIcon />;
      return filled ? <KnotFilledIcon /> : <KnotIcon />;
    case "stitch":
      return <StitchIcon />;
    case "library":
      return <LibraryIcon />;
    default:
      return null;
  }
}

function iconClass(kind: string, isFunction = false): string {
  switch (kind) {
    case "folder":
      return "brink-binder-icon-folder";
    case "file":
      return "brink-binder-icon-file";
    case "knot":
      return isFunction ? "brink-binder-icon-function" : "brink-binder-icon-knot";
    case "stitch":
      return "brink-binder-icon-stitch";
    case "library":
      return "brink-binder-icon-library";
    default:
      return "";
  }
}

function displayName(path: string): string {
  const slash = path.lastIndexOf("/");
  return slash >= 0 ? path.substring(slash + 1) : path;
}

/** Directory of a file path, with trailing slash; "" for a root-level file. */
function dirOf(path: string): string {
  const slash = path.lastIndexOf("/");
  return slash >= 0 ? path.substring(0, slash + 1) : "";
}

/** Parent directory of a folder prefix ("a/b/" → "a/", "scenes/" → ""). */
function parentOf(prefix: string): string {
  const noTrail = prefix.replace(/\/$/, "");
  const slash = noTrail.lastIndexOf("/");
  return slash >= 0 ? noTrail.substring(0, slash + 1) : "";
}

// ── Inline rename input ────────────────────────────────────────────

interface RenameInputProps {
  initial: string;
  onCommit: (value: string) => void;
  onCancel: () => void;
}

/** In-row rename field: Enter (or blur) commits, Escape cancels. A guard ref
 *  prevents the blur fired by commit-driven unmount from double-firing. */
function RenameInput({ initial, onCommit, onCancel }: RenameInputProps) {
  const ref = useRef<HTMLInputElement>(null);
  const done = useRef(false);

  useEffect(() => {
    const input = ref.current;
    if (!input) return;
    input.focus();
    // Pre-select the basename (without extension) for a quick retype.
    const dot = initial.lastIndexOf(".");
    // SELECT-INVARIANT Binder.renameInput.preSelectBasename: runs synchronously
    // in this mount effect, right after input.focus() — no deferred frame, no
    // window in which the user could have typed before this selection lands.
    // `key={editing.initial}` on the call site (Binder.tsx below) guarantees
    // this effect only ever runs on a fresh mount for a given `initial`, so a
    // same-instance `initial` change can never re-run it over user-typed text.
    input.setSelectionRange(0, dot > 0 ? dot : initial.length);
  }, [initial]);

  const commit = useCallback(() => {
    if (done.current) return;
    done.current = true;
    onCommit(ref.current?.value ?? initial);
  }, [onCommit, initial]);

  const cancel = useCallback(() => {
    if (done.current) return;
    done.current = true;
    onCancel();
  }, [onCancel]);

  return (
    <input
      ref={ref}
      className="brink-binder-rename-input"
      defaultValue={initial}
      onClick={(e) => e.stopPropagation()}
      onMouseDown={(e) => e.stopPropagation()}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === "Enter") {
          e.preventDefault();
          commit();
        } else if (e.key === "Escape") {
          e.preventDefault();
          cancel();
        }
      }}
      onBlur={commit}
    />
  );
}

// ── Drag state types ────────────────────────────────────────────────

interface DragState {
  sourceKeys: string[];
  sourceKind: "knot" | "stitch" | "file" | "folder";
  sourcePath: string;
  sourceParent?: string;
}

interface DropTarget {
  kind: "between" | "into";
  afterKey?: string;
  targetKey?: string;
}

// ── Diagnostics marks (#3041) ───────────────────────────────────────

export interface RowMarks {
  errors: number;
  warnings: number;
}

/** Per-file diagnostic counts (Error vs Warning; Info/Hint don't mark).
 *  The file's count is the SUM over the file — the roll-up rule the
 *  Structure artboard states. */
export function fileMarks(diagnostics: readonly Diagnostic[]): Map<string, RowMarks> {
  const map = new Map<string, RowMarks>();
  for (const d of diagnostics) {
    const file = d.file;
    if (file === undefined) continue;
    if (d.severity !== "Error" && d.severity !== "Warning") continue;
    const entry = map.get(file) ?? { errors: 0, warnings: 0 };
    if (d.severity === "Error") entry.errors += 1;
    else entry.warnings += 1;
    map.set(file, entry);
  }
  return map;
}

/** A symbol's own counts: diagnostics whose start falls inside its full
 *  body range. */
export function symbolMarks(
  diagnostics: readonly Diagnostic[],
  file: string,
  sym: DocumentSymbol,
): RowMarks {
  const marks: RowMarks = { errors: 0, warnings: 0 };
  for (const d of diagnostics) {
    if (d.file !== file) continue;
    if (d.start < sym.full_start || d.start >= sym.full_end) continue;
    if (d.severity === "Error") marks.errors += 1;
    else if (d.severity === "Warning") marks.warnings += 1;
  }
  return marks;
}

// ── Row component ──────────────────────────────────────────────────

interface RowProps {
  rowKey: string;
  depth: number;
  kind: string;
  /** For knot rows: whether the knot is declared as a function. */
  isFunction?: boolean;
  label: string;
  expandable: boolean;
  isExpanded: boolean;
  isActive: boolean;
  isSelected: boolean;
  isFocused: boolean;
  isDragging: boolean;
  isDropInto: boolean;
  dropLinePosition: "before" | "after" | null;
  draggable: boolean;
  /** When set, the row renders an inline rename field instead of its label. */
  editing?: RenameInputProps;
  /** Scope badge after the label (#3014/#3021 — Binder.dc.html): the entry
   *  mark or the "not included" mark. */
  badge?: { text: string; tone: "entry" | "muted" };
  /** Draw the file icon in its DRAFT variant (#3145). */
  draft?: boolean;
  /** Draw the file icon in its ENTRY variant — the drop with a divert
   *  through it, which replaced the "entry" text badge. */
  entry?: boolean;
  /** Dim the row (a file on disk that nothing INCLUDEs — outside the
   *  compile closure). */
  dimmed?: boolean;
  /** Diagnostics marks (#3041): error/warning counts, zero-suppressed. */
  marks?: RowMarks;
  /** Hover-revealed ⋯ menu (the mockup's row-actions affordance) —
   *  opens the same menu as right-click. */
  onMenuClick?: (e: React.MouseEvent) => void;
  /** Hover-revealed extra action buttons (Structure mode's +knot /
   *  +stitch), rendered before the ⋯. */
  extraActions?: React.ReactNode;
  onChevronClick: () => void;
  onClick: (e: React.MouseEvent) => void;
  onDoubleClick: () => void;
  onContextMenu: (e: React.MouseEvent) => void;
  onDragStart: (e: React.DragEvent) => void;
  onDragEnd: () => void;
  /** WebKit (Tauri/Safari, #3351) requires `preventDefault()` on BOTH
   *  `dragenter` and `dragover` for an element to remain a valid drop
   *  target — Chromium tolerates `dragover` alone. Callers wire this to
   *  the same accept/reject logic as `onDragOver`. */
  onDragEnter: (e: React.DragEvent) => void;
  onDragOver: (e: React.DragEvent) => void;
  onDrop: (e: React.DragEvent) => void;
}

/**
 * Exported for `binder-seed-race.test.tsx` (#2571): the `key={editing.initial}`
 * remount below is only observable at this level. Inside the full `Binder` a
 * row's key and its `editing.initial` are both derived from the same path, so
 * they cannot diverge there — the row that would prove the guard works can
 * only be rendered directly.
 */
export function BinderRow({
  rowKey,
  depth,
  kind,
  isFunction = false,
  label,
  expandable,
  isExpanded,
  isActive,
  isSelected,
  isFocused,
  isDragging,
  isDropInto,
  dropLinePosition,
  draggable,
  editing,
  badge,
  draft = false,
  entry = false,
  dimmed = false,
  marks,
  onMenuClick,
  extraActions,
  onChevronClick,
  onClick,
  onDoubleClick,
  onContextMenu,
  onDragStart,
  onDragEnd,
  onDragEnter,
  onDragOver,
  onDrop,
}: RowProps) {
  const clickTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  // Cancel the pending single-click timer if the row unmounts (e.g. a
  // reorder/reparent drops it) so it can't fire onClick after teardown.
  useEffect(
    () => () => {
      if (clickTimer.current) clearTimeout(clickTimer.current);
    },
    [],
  );

  const handleClick = useCallback(
    (e: React.MouseEvent) => {
      if (clickTimer.current) clearTimeout(clickTimer.current);
      clickTimer.current = setTimeout(() => {
        clickTimer.current = null;
        onClick(e);
      }, 200);
    },
    [onClick],
  );

  const handleDoubleClick = useCallback(
    (e: React.MouseEvent) => {
      e.preventDefault();
      if (clickTimer.current) {
        clearTimeout(clickTimer.current);
        clickTimer.current = null;
      }
      onDoubleClick();
    },
    [onDoubleClick],
  );

  const handleChevronClick = useCallback(
    (e: React.MouseEvent) => {
      e.stopPropagation();
      onChevronClick();
    },
    [onChevronClick],
  );

  const rowClass =
    "brink-binder-row" +
    (kind === "folder" ? " brink-binder-folder-row" : "") +
    (kind === "file" ? " brink-binder-file-row" : "") +
    (kind === "knot" ? " brink-binder-knot" : "") +
    (kind === "stitch" ? " brink-binder-stitch" : "") +
    (isActive ? " brink-binder-active" : "") +
    (isSelected ? " brink-binder-selected" : "") +
    (isFocused ? " brink-binder-focused" : "") +
    (isDragging ? " brink-binder-dragging" : "") +
    (isDropInto ? " brink-binder-drop-into" : "") +
    (dimmed ? " brink-binder-dimmed" : "") +
    (badge?.tone === "entry" ? " brink-binder-entry" : "");


  return (
    <>
      {dropLinePosition === "before" && <div className="brink-binder-drop-line" />}
      <div
        className={rowClass}
        data-binder-row-key={rowKey}
        onClick={handleClick}
        onDoubleClick={handleDoubleClick}
        onContextMenu={onContextMenu}
        draggable={draggable}
        onDragStart={onDragStart}
        onDragEnd={onDragEnd}
        onDragEnter={onDragEnter}
        onDragOver={onDragOver}
        onDrop={onDrop}
      >
        <div className="brink-binder-guides">
          {Array.from({ length: depth }, (_, i) => (
            <div key={i} className="brink-binder-guide" />
          ))}
        </div>
        {depth > 0 && (
          <span
            className="brink-binder-guide-lines"
            aria-hidden
            style={{ width: `calc(${depth} * var(--binder-indent))` }}
          />
        )}
        <span
          className={
            "brink-binder-icon " +
            iconClass(kind, isFunction) +
            (expandable ? " toggle" : "")
          }
          onClick={expandable ? handleChevronClick : undefined}
        >
          {iconElement(kind, isFunction, expandable, isExpanded, draft, entry)}
        </span>
        {editing ? (
          // `key={editing.initial}` forces a fresh RenameInput instance (and
          // thus a fresh mount effect) whenever `initial` changes, so the
          // SELECT-INVARIANT justification below — "no window in which the
          // user could have typed before this selection lands" — is true by
          // construction rather than merely true today: without the key, a
          // same-instance `initial` change would re-run the effect over
          // whatever the user had already typed into the uncontrolled
          // `defaultValue` input (React does not re-apply `defaultValue` on
          // rerender).
          <RenameInput key={editing.initial} {...editing} />
        ) : (
          <span className="brink-binder-label">{label}</span>
        )}
        {marks !== undefined && !editing && (marks.errors > 0 || marks.warnings > 0) && (
          <span className="brink-binder-marks">
            {marks.errors > 0 && (
              <span className="brink-mark brink-mark-error">
                <ErrorMarkIcon />
                {marks.errors}
              </span>
            )}
            {marks.warnings > 0 && (
              <span className="brink-mark brink-mark-warning">
                <WarningMarkIcon />
                {marks.warnings}
              </span>
            )}
          </span>
        )}
        {badge !== undefined && !editing && (
          <span className={"brink-binder-badge brink-binder-badge-" + badge.tone}>
            {badge.text}
          </span>
        )}
        {extraActions}
        {onMenuClick !== undefined && (
          <button
            type="button"
            className="brink-binder-row-action"
            title="Actions"
            onClick={(e) => {
              e.stopPropagation();
              onMenuClick(e);
            }}
          >
            <DotsIcon />
          </button>
        )}
        {draggable && (
          <span className="brink-binder-handle" aria-hidden>
            <GrabHandleIcon />
          </span>
        )}
      </div>
      {dropLinePosition === "after" && <div className="brink-binder-drop-line" />}
    </>
  );
}

// ── Flat row key list builder ───────────────────────────────────────

interface FlatRow {
  key: string;
  kind: "folder" | "file" | "knot" | "stitch";
  path: string;
  knot?: string;
  stitch?: string;
  index: number;
  siblingCount: number;
}

/** A folder in the binder tree, derived from `/`-separated file paths. `key` is
 *  the directory path with a trailing slash (e.g. `"scenes/act1/"`) — distinct
 *  from any file path and used as the collapse key. */
export interface FolderNode {
  name: string;
  key: string;
  folders: FolderNode[];
  files: FileOutline[];
  /** The level's children in DISPLAY order (#3038): the `.binder.json`
   *  sidecar's authored order first, then the fallback (entry first,
   *  folders before files, alphabetical). Folders and files interleave —
   *  placement is authorship. */
  children: TreeChild[];
}

export type TreeChild =
  | { kind: "folder"; folder: FolderNode }
  | { kind: "file"; file: FileOutline };

interface TreeLevel {
  folders: FolderNode[];
  files: FileOutline[];
  /** See {@link FolderNode.children}. */
  children: TreeChild[];
}

/** Group files into a collapsible folder tree by splitting their paths on `/`.
 *  Purely presentational (no new data model); files with no `/` sit at root.
 *  Folders and files are sorted by name within each level for determinism. */
export interface BuildTreeOptions {
  /** The `.binder.json` sidecar (#3038); absent = pure fallback order. */
  order?: BinderOrder;
  /** The entry file — the fallback rule puts it first in its container. */
  entry?: string | null;
}

export function buildBinderTree(
  outline: FileOutline[],
  options: BuildTreeOptions = {},
): TreeLevel {
  const root: TreeLevel = { folders: [], files: [], children: [] };
  const ensureFolder = (dirPath: string): TreeLevel => {
    let level: TreeLevel = root;
    let prefix = "";
    for (const segment of dirPath.split("/")) {
      if (segment === "") continue;
      prefix += `${segment}/`;
      let child = level.folders.find((f) => f.key === prefix);
      if (!child) {
        child = { name: segment, key: prefix, folders: [], files: [], children: [] };
        level.folders.push(child);
      }
      level = child;
    }
    return level;
  };
  for (const file of outline) {
    const slash = file.path.lastIndexOf("/");
    if (slash < 0) {
      root.files.push(file);
      continue;
    }
    ensureFolder(file.path.substring(0, slash)).files.push(file);
  }
  // Registered empty folders (#3038): a file-derived tree cannot represent
  // them, so the sidecar's `folders` list materializes them here.
  for (const folderId of options.order?.folders ?? []) {
    ensureFolder(folderId.slice(0, -1));
  }
  const order = options.order ?? EMPTY_BINDER_ORDER;
  const entry = options.entry ?? null;
  const orderLevel = (lvl: TreeLevel, containerId: string): void => {
    lvl.folders.sort((a, b) => a.name.localeCompare(b.name));
    lvl.files.sort((a, b) => a.path.localeCompare(b.path));
    const byId = new Map<string, TreeChild>();
    for (const folder of lvl.folders) byId.set(folder.key, { kind: "folder", folder });
    for (const file of lvl.files) byId.set(file.path, { kind: "file", file });
    lvl.children = orderChildIds(containerId, [...byId.keys()], order, entry)
      .map((id) => byId.get(id))
      .filter((c): c is TreeChild => c !== undefined);
    lvl.folders.forEach((f) => orderLevel(f, f.key));
  };
  orderLevel(root, "");
  return root;
}

interface FlatRowOptions extends BuildTreeOptions {
  /** Files mode (#3036) omits symbol rows — keyboard nav and drag must
   *  see exactly what renders. */
  structureMode?: boolean;
}

/**
 * The project's files in Binder DISPLAY order — the `.binder.json` sidecar's
 * authored order, with the same fallback the tree uses (decision log
 * 2026-08-26, "Continuous view orders files by binder order").
 *
 * Built on `buildFlatRows` rather than re-deriving the order, so Continuous
 * view and the Binder can never disagree about what "in order" means. Folders
 * and symbol rows are dropped; collapse state is ignored, because a collapsed
 * folder still contributes its files to the manuscript.
 *
 * The outline is filtered to the same set the Binder TREE shows — mounted
 * library files (`std/…`) and `brink.toml` are not part of the manuscript.
 * Filtering here rather than at each call site is deliberate: the first
 * version took the raw outline and Continuous view duly stacked
 * `std/conventions/screenplay.brink` between the author's two files.
 */
export function binderOrderedFiles(
  outline: FileOutline[],
  order: BinderOrder,
  entry: string | null,
): string[] {
  const manuscript = outline.filter((f) => !f.mounted && f.path !== "brink.toml");
  return buildFlatRows(manuscript, new Set<string>(), {
    order,
    entry,
    structureMode: false,
  })
    .filter((row) => row.kind === "file")
    .map((row) => row.path);
}

function buildFlatRows(
  outline: FileOutline[],
  collapsed: Set<string>,
  options: FlatRowOptions = {},
): FlatRow[] {
  const rows: FlatRow[] = [];
  const pushFile = (file: FileOutline): void => {
    rows.push({ key: file.path, kind: "file", path: file.path, index: 0, siblingCount: 1 });
    if (options.structureMode !== true) return;
    if (collapsed.has(file.path)) return;
    const knots = file.symbols.filter((s) => s.kind === "knot");
    knots.forEach((knot, ki) => {
      const knotKey = `${file.path}::${knot.name}`;
      rows.push({
        key: knotKey,
        kind: "knot",
        path: file.path,
        knot: knot.name,
        index: ki,
        siblingCount: knots.length,
      });
      if (collapsed.has(knotKey)) return;
      const stitches = knot.children.filter((c) => c.kind === "stitch");
      stitches.forEach((stitch, si) => {
        rows.push({
          key: `${file.path}::${knot.name}::${stitch.name}`,
          kind: "stitch",
          path: file.path,
          knot: knot.name,
          stitch: stitch.name,
          index: si,
          siblingCount: stitches.length,
        });
      });
    });
  };
  const walk = (level: TreeLevel): void => {
    for (const child of level.children) {
      if (child.kind === "folder") {
        rows.push({
          key: child.folder.key,
          kind: "folder",
          path: child.folder.key,
          index: 0,
          siblingCount: 1,
        });
        if (!collapsed.has(child.folder.key)) walk(child.folder);
      } else {
        pushFile(child.file);
      }
    }
  };
  walk(buildBinderTree(outline, options));
  return rows;
}

// ── Drag-reorder helpers ────────────────────────────────────────────

/** The container id a file/folder id lives directly in (#3038): a file
 *  `"a/b/c.ink"` → `"a/b/"`; a folder `"a/b/"` → `"a/"`; root → `""`. */
export function containerOf(id: string): string {
  const body = id.endsWith("/") ? id.slice(0, -1) : id;
  const cut = body.lastIndexOf("/");
  return cut >= 0 ? body.slice(0, cut + 1) : "";
}

/** Last `::`-separated segment of a row key (the knot or stitch name). */
function lastSegment(key: string): string {
  const parts = key.split("::");
  return parts[parts.length - 1]!;
}

/** Stitch names in a knot, in document order, from the outline. */
function stitchNamesIn(outline: FileOutline[], path: string, knot: string): string[] {
  const file = outline.find((f) => f.path === path);
  const k = file?.symbols.find((s) => s.kind === "knot" && s.name === knot);
  return (k?.children ?? []).filter((c) => c.kind === "stitch").map((c) => c.name);
}

/** Top-level knot names in a file, in document order. */
function knotNamesIn(outline: FileOutline[], path: string): string[] {
  const file = outline.find((f) => f.path === path);
  return (file?.symbols ?? []).filter((s) => s.kind === "knot").map((s) => s.name);
}

/**
 * Compute the new sibling order after dropping `dragged` (kept in their current
 * relative order) just before/after `refName`. Returns the order unchanged if
 * `refName` is itself dragged (drop onto self) or not found.
 */
export function computeReorder(
  siblings: string[],
  dragged: string[],
  refName: string,
  side: "before" | "after",
): string[] {
  const draggedSet = new Set(dragged);
  const orderedDragged = siblings.filter((n) => draggedSet.has(n));
  const without = siblings.filter((n) => !draggedSet.has(n));
  let idx = without.indexOf(refName);
  if (idx === -1) return siblings;
  if (side === "after") idx += 1;
  return [...without.slice(0, idx), ...orderedDragged, ...without.slice(idx)];
}

// ── Search filter (#3040) ───────────────────────────────────────────

/**
 * Filter the outline for one query (case-insensitive substring): a file
 * stays when its basename matches OR it contains a matching symbol; its
 * symbol list narrows to the matching subtree (a knot whose stitch
 * matches survives as the stitch's context). Tag matching is #474's
 * scope — the tag data does not exist at any layer yet.
 */
export function filterOutline(outline: FileOutline[], query: string): FileOutline[] {
  const q = query.trim().toLowerCase();
  if (q === "") return outline;
  const matches = (name: string): boolean => name.toLowerCase().includes(q);
  const out: FileOutline[] = [];
  for (const file of outline) {
    const base = file.path.slice(file.path.lastIndexOf("/") + 1);
    const symbols: DocumentSymbol[] = [];
    for (const sym of file.symbols) {
      const childHits = sym.children.filter((c) => matches(c.name));
      if (matches(sym.name)) {
        symbols.push(sym);
      } else if (childHits.length > 0) {
        symbols.push({ ...sym, children: childHits });
      }
    }
    if (matches(base) || matches(file.path) || symbols.length > 0) {
      out.push(matches(base) || matches(file.path) ? file : { ...file, symbols });
    }
  }
  return out;
}

// ── Main Binder component ──────────────────────────────────────────

function BinderInner() {
  const rawOutline = useStudioStore((s) => s.outline);
  // The Binder's own file tree only ever shows real project files (issue
  // #2306/#2343): `outline` now lists mounted stdlib files alongside them
  // (flagged `mounted`, #2343's flag flip on `list_files`/`project_outline`/
  // `story_graph`), so every existing tree/drag/search/rename/delete code
  // path below keeps operating on exactly the same file set it always did —
  // the Library section (below) is the only new consumer of the mounted half.
  // The pinned config row (#3042) owns brink.toml — it leaves the tree.
  const outline = useMemo(
    () => rawOutline.filter((f) => !f.mounted && f.path !== "brink.toml"),
    [rawOutline],
  );
  const hasConfig = useMemo(
    () => rawOutline.some((f) => !f.mounted && f.path === "brink.toml"),
    [rawOutline],
  );
  const diagnosticsList = useStudioStore((s) => s.diagnosticsList);
  const marksByFile = useMemo(() => fileMarks(diagnosticsList), [diagnosticsList]);
  const libraryFiles = useMemo(
    () => rawOutline.filter((f) => f.mounted && !isOutsideFolder(f.path)),
    [rawOutline],
  );
  const outsideFiles = useMemo(
    () => rawOutline.filter((f) => f.mounted && isOutsideFolder(f.path)),
    [rawOutline],
  );
  const closureFiles = useStudioStore((s) => s.closureFiles);
  const draftFiles = useStudioStore((s) => s.draftFiles);
  const entryFile = useStudioStore((s) => s.entryFile);
  // #3014: an ink project provably cannot reach the mounted `.brink`
  // stdlib — `compilation_closure_files` never includes it — so the
  // Library section is hidden entirely rather than listing files that
  // are, by construction, not part of the story. A `.brink` entry (or no
  // compile yet, entryFile null) keeps the section.
  const projectIsInk = entryFile !== null && entryFile.endsWith(".ink");
  const activeDocKey = useStudioStore((s) => s.activeDocKey);
  const collapsed = useStudioStore((s) => s.collapsed);
  const structureMode = useStudioStore((s) => s.structureMode);
  const toggleStructureMode = useStudioStore((s) => s.toggleStructureMode);
  const setAllCollapsed = useStudioStore((s) => s.setAllCollapsed);
  const reorderBinderSiblings = useStudioStore((s) => s.reorderBinderSiblings);
  const registerBinderFolder = useStudioStore((s) => s.registerBinderFolder);
  const selectedKeys = useStudioStore((s) => s.selectedKeys);
  const focusedKey = useStudioStore((s) => s.focusedKey);
  const openTarget = useStudioStore((s) => s.openTarget);
  const toggleCollapsed = useStudioStore((s) => s.toggleCollapsed);
  const libraryExpanded = useStudioStore((s) => s.libraryExpanded);
  const toggleLibraryExpanded = useStudioStore((s) => s.toggleLibraryExpanded);
  const selectKey = useStudioStore((s) => s.selectKey);
  const clearSelection = useStudioStore((s) => s.clearSelection);
  const setFocusedKey = useStudioStore((s) => s.setFocusedKey);
  const applyMoveResult = useStudioStore((s) => s.applyMoveResult);
  const deleteFile = useStudioStore((s) => s.deleteFile);
  const deleteFolder = useStudioStore((s) => s.deleteFolder);
  const renameFile = useStudioStore((s) => s.renameFile);
  const moveFiles = useStudioStore((s) => s.moveFiles);
  const renameFolder = useStudioStore((s) => s.renameFolder);
  const undo = useStudioStore((s) => s.undo);
  const undoStack = useStudioStore((s) => s.undoStack);
  const addFile = useStudioStore((s) => s.addFile);
  const storeApi = useStudioStoreApi();

  /** The one open inline-create input (#3039): which container, and
   *  whether it creates a file or a folder. */
  const [creating, setCreating] = useState<{
    container: string;
    kind: "file" | "folder" | "knot" | "stitch";
  } | null>(null);
  const [createError, setCreateError] = useState<string | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const containerRef = useRef<HTMLDivElement>(null);

  // Context menu state
  const [contextMenu, setContextMenu] = useState<{
    x: number;
    y: number;
    target: ContextMenuTarget;
  } | null>(null);

  // Pending delete confirmation (file or folder).
  const [pendingDelete, setPendingDelete] = useState<{
    message: string;
    run: () => void;
  } | null>(null);

  // The row (file path or folder prefix) currently being inline-renamed.
  const [renaming, setRenaming] = useState<{ key: string; isFolder: boolean } | null>(null);

  // Drag state
  const [dragState, setDragState] = useState<DragState | null>(null);
  const [dropTarget, setDropTarget] = useState<DropTarget | null>(null);
  // Whether the "move to project root" drop zone is currently hovered.
  const [rootDropActive, setRootDropActive] = useState(false);

  const binderOrder = useStudioStore((s) => s.binderOrder);
  // Search (#3040): a live query narrows the tree; matches keep their
  // file context, everything else filters away. While searching, the
  // collapsed set is ignored (matches must be visible) and symbol rows
  // for matches show in BOTH modes ("Files mode reveals matching
  // symbols' files" — and their symbols, which are the evidence).
  const [searchOpen, setSearchOpen] = useState(false);
  const [query, setQuery] = useState("");
  const searchRef = useRef<HTMLInputElement>(null);
  const searching = searchOpen && query.trim() !== "";
  const visibleOutline = useMemo(
    () => (searching ? filterOutline(outline, query) : outline),
    [searching, outline, query],
  );
  const effectiveCollapsed = searching ? new Set<string>() : collapsed;
  const treeOptions: FlatRowOptions = {
    order: binderOrder,
    entry: entryFile,
    structureMode: structureMode || searching,
  };
  const flatRows = buildFlatRows(visibleOutline, effectiveCollapsed, treeOptions);

  // ── Helpers ─────────────────────────────────────────────────────

  // Whether file rename/move is available (gates file dragging). Read
  // non-reactively — the project is bound once and outline updates re-render.
  const canRenameFiles = storeApi.getState()._project?.canRenameFiles() ?? false;

  // The shared symbol-action dispatcher (play-from-here + structural refactors),
  // used here for both the context menu and the drag-drop reorder/move handlers.
  // File/folder lifecycle actions are handled in handleContextMenuAction.
  const executeAction = useCallback(
    (action: ContextMenuAction) =>
      dispatchSymbolAction(storeApi.getState(), applyMoveResult, action),
    [storeApi, applyMoveResult],
  );

  // ── Tab open helpers ────────────────────────────────────────────

  const handleOpenUnpinned = useCallback(
    (target: TabTarget) => {
      openTarget(target, false);
    },
    [openTarget],
  );

  const handleOpenPinned = useCallback(
    (target: TabTarget) => {
      openTarget(target, true);
    },
    [openTarget],
  );

  // ── Click handler ───────────────────────────────────────────────

  const handleRowClick = useCallback(
    (key: string, target: TabTarget, e: React.MouseEvent) => {
      const isMulti = e.ctrlKey || e.metaKey;
      if (isMulti) {
        selectKey(key, true);
        return; // Do NOT open tab on ctrl/cmd+click
      }
      selectKey(key, false);
      handleOpenUnpinned(target);
    },
    [selectKey, handleOpenUnpinned],
  );

  // Library rows (mounted std/ files) never join `selectedKeys`: they have
  // no drag/rename/delete/move affordances, so there is nothing a
  // multi-select could do with one, and routing them through `selectKey`
  // would silently co-select a mounted path into an otherwise-ordinary
  // project-file drag/move — `handleDragStart` expands a drag to every
  // selected key, and that path has no visual indicator here (`isSelected`
  // is always `false` for a Library row) so the user would never see it
  // happen (issue #2343 review finding). A click here only opens the file
  // and clears any existing project-file selection instead.
  const handleLibraryFileClick = useCallback(
    (target: TabTarget) => {
      clearSelection();
      handleOpenUnpinned(target);
    },
    [clearSelection, handleOpenUnpinned],
  );

  // ── Inline creation (#3039 — CreateRow.dc.html) ─────────────────

  /** Open the inline create input for one container (#3039). The caret
   *  discipline is unchanged from the old New File input (#2571,
   *  SELECT-INVARIANT Binder.newFileInput.cursorToEnd): the deferred
   *  frame reads `input.value` fresh and places a zero-width caret at its
   *  end, so text typed during the frame is never clobbered or selected. */
  const openCreateInput = useCallback(
    (container: string, kind: "file" | "folder" | "knot" | "stitch") => {
      if (creating !== null) return;
      setCreating({ container, kind });
      setCreateError(null);
      requestAnimationFrame(() => {
        const input = inputRef.current;
        if (!input) return;
        input.focus();
        const end = input.value.length;
        // SELECT-INVARIANT Binder.newFileInput.cursorToEnd: a zero-width
        // range (start === end) places the caret, it does not select any
        // text — text typed during this deferred frame is never clobbered
        // even though it runs after the frame, and `end` is read fresh
        // from `input.value` at fire time, not captured before the frame.
        input.setSelectionRange(end, end);
      });
    },
    [creating],
  );

  const cancelInput = useCallback(() => {
    setCreating(null);
    setCreateError(null);
  }, []);

  /** Sibling ids already taken in `container` — files keyed by their
   *  extension-normalized basename (celeris's `dedupName`), folders by
   *  name. */
  const takenIn = useCallback(
    (container: string): Set<string> => {
      const taken = new Set<string>();
      for (const f of outline) {
        const slash = f.path.lastIndexOf("/");
        const dir = slash < 0 ? "" : f.path.slice(0, slash + 1);
        if (dir === container) {
          const base = f.path.slice(container.length);
          taken.add(base);
          taken.add(base.replace(/\.ink$/, ""));
        }
      }
      for (const id of binderOrder.folders) {
        if (id.startsWith(container) && !id.slice(container.length, -1).includes("/")) {
          taken.add(id.slice(container.length, -1));
        }
      }
      // Folders that exist through files:
      for (const f of outline) {
        if (f.path.startsWith(container)) {
          const rest = f.path.slice(container.length);
          const cut = rest.indexOf("/");
          if (cut > 0) taken.add(rest.slice(0, cut));
        }
      }
      return taken;
    },
    [outline, binderOrder],
  );

  const confirmInput = useCallback(() => {
    const input = inputRef.current;
    const spec = creating;
    if (!input || spec === null) return;
    const raw = input.value.trim();
    if (!raw) {
      cancelInput();
      return;
    }
    if (raw.includes("/") || raw.includes("\\")) {
      setCreateError("must be a bare name, not a path");
      return;
    }
    // Structure-mode creation (#3043 follow-up): a knot appends to its
    // file; a stitch appends inside its knot's body. Both are ordinary
    // session edits — the recompile refreshes the outline.
    if (spec.kind === "knot" || spec.kind === "stitch") {
      if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(raw)) {
        setCreateError("must be a plain identifier (letters, digits, _)");
        return;
      }
      const project = storeApi.getState()._project;
      const docs = storeApi.getState()._documents;
      if (project === null) return;
      if (spec.kind === "knot") {
        const filePath = spec.container;
        const file = outline.find((f) => f.path === filePath);
        if (file?.symbols.some((sym) => sym.name === raw)) {
          setCreateError(`a knot named ${raw} already exists in this file`);
          return;
        }
        const src = project.getSession().getFileSource(filePath);
        if (src === null) return;
        const sep = src.endsWith("\n") ? "\n" : "\n\n";
        project.applyEdit(filePath, `${src}${sep}=== ${raw} ===\n`);
        docs?.refreshExternal(filePath);
        docs?.triggerCompile();
      } else {
        const [filePath, knotName] = spec.container.split("::");
        const file = outline.find((f) => f.path === filePath);
        const knot = file?.symbols.find((sym) => sym.name === knotName);
        if (filePath === undefined || knot === undefined) return;
        if (knot.children.some((c) => c.name === raw)) {
          setCreateError(`a stitch named ${raw} already exists in this knot`);
          return;
        }
        const src = project.getSession().getFileSource(filePath);
        if (src === null) return;
        const at = Math.min(knot.full_end, src.length);
        const before = src.slice(0, at);
        const lead = before.endsWith("\n") ? "" : "\n";
        project.applyEdit(filePath, `${before}${lead}= ${raw}\n${src.slice(at)}`);
        docs?.refreshExternal(filePath);
        docs?.triggerCompile();
      }
      cancelInput();
      return;
    }
    const taken = takenIn(spec.container);
    if (spec.kind === "folder") {
      if (taken.has(raw)) {
        setCreateError(`${raw} already exists here`);
        return;
      }
      registerBinderFolder(`${spec.container}${raw}/`);
      cancelInput();
      return;
    }
    const name = raw.includes(".") ? raw : `${raw}.ink`;
    if (taken.has(name) || taken.has(name.replace(/\.ink$/, ""))) {
      setCreateError(`a file named ${name} already exists here`);
      return;
    }
    cancelInput();
    void addFile(`${spec.container}${name}`);
  }, [creating, cancelInput, takenIn, addFile, registerBinderFolder, outline, storeApi]);

  const handleInputKeyDown = useCallback(
    (e: React.KeyboardEvent) => {
      if (e.key === "Enter") {
        e.preventDefault();
        confirmInput();
      } else if (e.key === "Escape") {
        e.preventDefault();
        cancelInput();
      }
    },
    [confirmInput, cancelInput],
  );

  /** One container's create affordance (#3039 — CreateRow.dc.html): the
   *  50/50 icon-button pair, expanding in place to a full-width name
   *  input with inline validation. `big` is the root group at the foot. */
  function renderCreateGroup(container: string, depth: number, big = false) {
    const active = creating !== null && creating.container === container;
    // Per-container idle buttons were ruled OUT after live use (maintainer,
    // 2026-08-23: "kind of obnoxious/noisy") — only the root group renders
    // idle affordances; a folder's input opens via its context menu and
    // renders here, in place, while active.
    if (!active && !big) return null;
    if (active) {
      return (
        <div
          className="brink-create-editing"
          style={{ paddingLeft: `calc(var(--binder-pad-x, 12px) + ${depth} * var(--binder-indent, 18px))` }}
          data-create-container={container}
        >
          <input
            ref={inputRef}
            className="brink-create-input"
            type="text"
            placeholder={
              creating.kind === "file"
                ? "name (.ink implied)"
                : creating.kind === "folder"
                  ? "folder name"
                  : creating.kind === "knot"
                    ? "knot name"
                    : "stitch name"
            }
            onKeyDown={handleInputKeyDown}
            onChange={() => setCreateError(null)}
            onBlur={cancelInput}
          />
          {createError !== null && <div className="brink-create-error">{createError}</div>}
        </div>
      );
    }
    return (
      <div
        className={"brink-create-group" + (big ? " big" : "")}
        style={
          big
            ? undefined
            : { paddingLeft: `calc(var(--binder-pad-x, 12px) + ${depth} * var(--binder-indent, 18px))` }
        }
        data-create-container={container}
      >
        <button
          type="button"
          className="brink-create-btn"
          title="New file"
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => openCreateInput(container, "file")}
        >
          <FilePlusIcon />
        </button>
        <button
          type="button"
          className="brink-create-btn"
          title="New folder"
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => openCreateInput(container, "folder")}
        >
          <FolderPlusIcon />
        </button>
      </div>
    );
  }

  // ── Inline rename commit ────────────────────────────────────────

  const commitRename = useCallback(
    (value: string) => {
      const target = renaming;
      setRenaming(null);
      if (!target) return;
      const trimmed = value.trim();
      if (!trimmed) return;

      if (target.isFolder) {
        const oldPrefix = target.key; // e.g. "scenes/act1/"
        const newPrefix = parentOf(oldPrefix) + trimmed.replace(/\/$/, "") + "/";
        if (newPrefix === oldPrefix) return;
        const paths = outline.map((f) => f.path).filter((p) => p.startsWith(oldPrefix));
        void renameFolder(oldPrefix, newPrefix, paths);
      } else {
        const oldPath = target.key;
        let name = trimmed;
        if (!name.includes(".")) name += ".ink";
        const newPath = dirOf(oldPath) + name;
        if (newPath === oldPath) return;
        void renameFile(oldPath, newPath);
      }
    },
    [renaming, outline, renameFile, renameFolder],
  );

  const cancelRename = useCallback(() => setRenaming(null), []);

  // ── Context menu handler ────────────────────────────────────────

  const handleContextMenu = useCallback(
    (e: React.MouseEvent, row: FlatRow) => {
      e.preventDefault();
      e.stopPropagation();

      let target: ContextMenuTarget;
      if (row.kind === "file") {
        const project = storeApi.getState()._project;
        target = {
          kind: "file",
          path: row.path,
          canDelete: project?.canDeleteFiles() ?? false,
          canRename: project?.canRenameFiles() ?? false,
        };
      } else if (row.kind === "folder") {
        // Every file under the folder prefix (recursive); the folder row's
        // `path` is the directory key with a trailing slash.
        const paths = outline
          .map((f) => f.path)
          .filter((p) => p.startsWith(row.path));
        const project = storeApi.getState()._project;
        target = {
          kind: "folder",
          prefix: row.path,
          paths,
          canDelete: project?.canDeleteFiles() ?? false,
          canRename: project?.canRenameFiles() ?? false,
        };
      } else {
        target = {
          kind: row.kind,
          path: row.path,
          knot: row.knot!,
          stitch: row.stitch,
          index: row.index,
          siblingCount: row.siblingCount,
        };
      }
      setContextMenu({ x: e.clientX, y: e.clientY, target });
    },
    [storeApi, outline],
  );

  const handleContextMenuAction = useCallback(
    (action: ContextMenuAction) => {
      setContextMenu(null);
      switch (action.type) {
        case "newFileInFolder":
          openCreateInput(action.dir, "file");
          break;
        case "newFolderInFolder":
          openCreateInput(action.dir, "folder");
          return;
        case "renameFile":
          setRenaming({ key: action.path, isFolder: false });
          return;
        case "renameFolder":
          setRenaming({ key: action.prefix, isFolder: true });
          return;
        case "deleteFile":
          setPendingDelete({
            message: `Delete ${action.path}?`,
            run: () => void deleteFile(action.path),
          });
          return;
        case "deleteFolder": {
          const n = action.paths.length;
          setPendingDelete({
            message: `Delete ${action.prefix.replace(/\/$/, "")}/ and its ${n} file${n === 1 ? "" : "s"}?`,
            run: () => void deleteFolder(action.prefix, action.paths),
          });
          return;
        }
        default:
          void executeAction(action);
      }
    },
    [executeAction, openCreateInput, deleteFile, deleteFolder, storeApi],
  );

  // ── Keyboard handler ────────────────────────────────────────────

  const handleKeyDown = useCallback(
    (e: React.KeyboardEvent) => {
      if (e.key === "Escape") {
        clearSelection();
        setContextMenu(null);
        return;
      }

      // Undo: Ctrl/Cmd+Z
      if ((e.ctrlKey || e.metaKey) && e.key === "z" && undoStack.length > 0) {
        e.preventDefault();
        void undo();
        return;
      }

      // F2: rename the focused file/folder row.
      if (e.key === "F2" && focusedKey) {
        const row = flatRows.find((r) => r.key === focusedKey);
        if (row && (row.kind === "file" || row.kind === "folder")) {
          e.preventDefault();
          setRenaming({ key: row.key, isFolder: row.kind === "folder" });
        }
        return;
      }

      const focusIdx = focusedKey ? flatRows.findIndex((r) => r.key === focusedKey) : -1;

      if (e.key === "ArrowDown" && !e.altKey) {
        e.preventDefault();
        const next = focusIdx + 1 < flatRows.length ? focusIdx + 1 : 0;
        setFocusedKey(flatRows[next]!.key);
        return;
      }

      if (e.key === "ArrowUp" && !e.altKey) {
        e.preventDefault();
        const prev = focusIdx > 0 ? focusIdx - 1 : flatRows.length - 1;
        setFocusedKey(flatRows[prev]!.key);
        return;
      }

      if (e.key === "Enter" && focusedKey) {
        e.preventDefault();
        const row = flatRows.find((r) => r.key === focusedKey);
        if (row?.kind === "folder") {
          toggleCollapsed(row.key);
        } else if (row) {
          const target = buildTarget(row, outline);
          if (target) handleOpenUnpinned(target);
        }
        return;
      }

      // Alt+Arrow: reorder focused item
      if (e.altKey && (e.key === "ArrowUp" || e.key === "ArrowDown")) {
        e.preventDefault();
        if (!focusedKey) return;
        const row = flatRows.find((r) => r.key === focusedKey);
        if (!row || row.kind === "file" || row.kind === "folder") return;
        const direction = e.key === "ArrowDown" ? 1 : -1;

        if (row.kind === "stitch") {
          void executeAction({
            type: "reorderStitch",
            path: row.path,
            knot: row.knot!,
            stitch: row.stitch!,
            direction,
          });
        } else if (row.kind === "knot") {
          void executeAction({
            type: "reorderKnot",
            path: row.path,
            knot: row.knot!,
            direction,
          });
        }
      }
    },
    [
      clearSelection,
      undoStack,
      undo,
      focusedKey,
      flatRows,
      setFocusedKey,
      handleOpenUnpinned,
      outline,
      executeAction,
      toggleCollapsed,
    ],
  );

  // ── Drag handlers ───────────────────────────────────────────────

  const handleDragStart = useCallback(
    (e: React.DragEvent, row: FlatRow) => {
      if (row.kind === "folder") {
        // Folder drag = same-container REORDER only (#3038; celeris's
        // `move: false` for folders — a cross-folder dir-move is #314's
        // unsupported atomic op). Placement is authorship, always on.
        setDragState({ sourceKeys: [row.key], sourceKind: "folder", sourcePath: row.key });
        e.dataTransfer.effectAllowed = "move";
        e.dataTransfer.setData("text/plain", row.key);
        return;
      }
      if (row.kind === "file") {
        // Dragging a file moves it (into a folder); when the dragged row is
        // part of a multi-selection, the whole selection moves together.
        // Knot/stitch reorder is unaffected (handlers branch on sourceKind).
        const keys = selectedKeys.has(row.key) ? [...selectedKeys] : [row.key];
        setDragState({ sourceKeys: keys, sourceKind: "file", sourcePath: row.path });
        e.dataTransfer.effectAllowed = "move";
        e.dataTransfer.setData("text/plain", row.key);
        return;
      }
      const keys = selectedKeys.has(row.key) ? [...selectedKeys] : [row.key];
      setDragState({
        sourceKeys: keys,
        sourceKind: row.kind,
        sourcePath: row.path,
        sourceParent: row.knot,
      });
      e.dataTransfer.effectAllowed = "move";
      e.dataTransfer.setData("text/plain", row.key);
    },
    [selectedKeys],
  );

  const handleDragEnd = useCallback(() => {
    setDragState(null);
    setDropTarget(null);
    setRootDropActive(false);
  }, []);

  // ── Root drop zone (move a nested file out to the project root) ──

  const handleRootDragOver = useCallback(
    (e: React.DragEvent) => {
      if (dragState?.sourceKind !== "file") return;
      e.preventDefault();
      e.dataTransfer.dropEffect = "move";
      setRootDropActive(true);
    },
    [dragState],
  );

  const handleRootDrop = useCallback(
    (e: React.DragEvent) => {
      e.preventDefault();
      const ds = dragState;
      setDragState(null);
      setDropTarget(null);
      setRootDropActive(false);
      if (ds?.sourceKind !== "file") return;
      // Move every selected file out to the root; moveFiles skips ones already
      // there.
      void moveFiles(ds.sourceKeys, "");
    },
    [dragState, moveFiles],
  );

  const handleDragOver = useCallback(
    (e: React.DragEvent, row: FlatRow) => {
      if (!dragState) return;
      e.preventDefault();

      const rect = (e.currentTarget as HTMLElement).getBoundingClientRect();
      const y = e.clientY - rect.top;
      const isTop = y < rect.height * 0.3;
      const isBottom = y > rect.height * 0.7;

      // File drag (#3038): same-container siblings reorder (edge zones →
      // between); a folder's middle keeps the existing move-into. A file
      // over a DIFFERENT container's file is not a target.
      if (dragState.sourceKind === "file") {
        const sameContainer =
          (row.kind === "file" || row.kind === "folder") &&
          containerOf(row.key) === containerOf(dragState.sourceKeys[0] ?? "") &&
          !dragState.sourceKeys.includes(row.key);
        if (sameContainer && (isTop || isBottom || row.kind === "file")) {
          e.dataTransfer.dropEffect = "move";
          setDropTarget({
            kind: "between",
            afterKey: row.key,
            targetKey: isTop || (row.kind === "file" && y < rect.height / 2) ? "before" : "after",
          });
        } else if (row.kind === "folder") {
          e.dataTransfer.dropEffect = "move";
          setDropTarget({ kind: "into", targetKey: row.key });
        } else {
          e.dataTransfer.dropEffect = "none";
          setDropTarget(null);
        }
        return;
      }

      // Folder drag (#3038): same-container reorder only.
      if (dragState.sourceKind === "folder") {
        const sameContainer =
          (row.kind === "file" || row.kind === "folder") &&
          containerOf(row.key) === containerOf(dragState.sourceKeys[0] ?? "") &&
          !dragState.sourceKeys.includes(row.key);
        if (sameContainer) {
          e.dataTransfer.dropEffect = "move";
          setDropTarget({
            kind: "between",
            afterKey: row.key,
            targetKey: y < rect.height / 2 ? "before" : "after",
          });
        } else {
          e.dataTransfer.dropEffect = "none";
          setDropTarget(null);
        }
        return;
      }

      // Symbol drags below never target file rows.
      if (row.kind === "file") {
        e.dataTransfer.dropEffect = "none";
        setDropTarget(null);
        return;
      }

      if (dragState.sourceKind === "stitch") {
        if (row.kind === "knot") {
          // Dropping stitch onto knot = reparent (drop into)
          e.dataTransfer.dropEffect = "move";
          setDropTarget({ kind: "into", targetKey: row.key });
        } else if (row.kind === "stitch") {
          // Dropping stitch onto stitch = reorder or reparent
          if (row.knot === dragState.sourceParent) {
            // Same knot: reorder
            e.dataTransfer.dropEffect = "move";
            if (isTop) {
              setDropTarget({ kind: "between", afterKey: row.key, targetKey: "before" });
            } else {
              setDropTarget({ kind: "between", afterKey: row.key, targetKey: "after" });
            }
          } else {
            // Different knot: reparent into that knot
            e.dataTransfer.dropEffect = "move";
            setDropTarget({ kind: "into", targetKey: `${row.path}::${row.knot}` });
          }
        }
      } else if (dragState.sourceKind === "knot") {
        if (row.kind === "knot") {
          if (isTop || isBottom) {
            // Reorder between knots
            e.dataTransfer.dropEffect = "move";
            setDropTarget({ kind: "between", afterKey: row.key, targetKey: isTop ? "before" : "after" });
          } else {
            // Demote into this knot
            e.dataTransfer.dropEffect = "move";
            setDropTarget({ kind: "into", targetKey: row.key });
          }
        } else {
          e.dataTransfer.dropEffect = "none";
          setDropTarget(null);
        }
      }
    },
    [dragState],
  );

  const handleDrop = useCallback(
    (e: React.DragEvent, _row: FlatRow) => {
      e.preventDefault();
      if (!dragState || !dropTarget) return;

      // File/folder drag (#3038): a BETWEEN drop is a same-container
      // sidecar reorder; a file's INTO drop on a folder stays the move.
      if (dragState.sourceKind === "file" || dragState.sourceKind === "folder") {
        if (dropTarget.kind === "between" && dropTarget.afterKey) {
          const container = containerOf(dragState.sourceKeys[0] ?? "");
          const siblings = flatRows
            .filter(
              (r) =>
                (r.kind === "file" || r.kind === "folder") && containerOf(r.key) === container,
            )
            .map((r) => r.key);
          const side = dropTarget.targetKey === "after" ? "after" : "before";
          const ordered = computeReorder(
            siblings,
            dragState.sourceKeys,
            dropTarget.afterKey,
            side,
          );
          reorderBinderSiblings(container, ordered);
        } else if (
          dragState.sourceKind === "file" &&
          dropTarget.kind === "into" &&
          dropTarget.targetKey
        ) {
          void moveFiles(dragState.sourceKeys, dropTarget.targetKey); // "folder/"
        }
        setDragState(null);
        setDropTarget(null);
        return;
      }

      const path = dragState.sourcePath;
      // All selected items move together (in their current relative order).
      const draggedNames = dragState.sourceKeys.map(lastSegment);
      const side = dropTarget.targetKey === "after" ? "after" : "before";

      if (dragState.sourceKind === "stitch") {
        const srcKnot = dragState.sourceParent!;

        if (dropTarget.kind === "into") {
          // Reparent every selected stitch into the target knot. Sequential so
          // each move sees the source updated by the previous one.
          const destParts = dropTarget.targetKey!.split("::");
          const destKnot = destParts[1] ?? destParts[0]!;
          if (destKnot !== srcKnot) {
            void (async () => {
              for (const stitch of draggedNames) {
                await executeAction({ type: "moveStitch", path, srcKnot, stitch, destKnot });
              }
            })();
          }
        } else if (dropTarget.afterKey) {
          // Reorder within the knot to the exact dropped position.
          const siblings = stitchNamesIn(outline, path, srcKnot);
          const order = computeReorder(siblings, draggedNames, lastSegment(dropTarget.afterKey), side);
          void executeAction({ type: "reorderStitches", path, knot: srcKnot, order });
        }
      } else if (dragState.sourceKind === "knot") {
        if (dropTarget.kind === "into") {
          // Demote every selected knot into the target knot.
          const destParts = dropTarget.targetKey!.split("::");
          const destKnot = destParts[1] ?? destParts[0]!;
          void (async () => {
            for (const knot of draggedNames) {
              if (knot !== destKnot) {
                await executeAction({ type: "demoteKnot", path, knot, destKnot });
              }
            }
          })();
        } else if (dropTarget.afterKey) {
          const siblings = knotNamesIn(outline, path);
          const order = computeReorder(siblings, draggedNames, lastSegment(dropTarget.afterKey), side);
          void executeAction({ type: "reorderKnots", path, order });
        }
      }

      setDragState(null);
      setDropTarget(null);
    },
    [dragState, dropTarget, executeAction, outline, moveFiles, flatRows, reorderBinderSiblings],
  );

  // ── Drop line helper ───────────────────────────────────────────

  function dropLineFor(rowKey: string): "before" | "after" | null {
    if (!dropTarget || dropTarget.kind !== "between") return null;
    if (dropTarget.afterKey !== rowKey) return null;
    return dropTarget.targetKey === "before" ? "before" : "after";
  }

  // ── Render helpers ──────────────────────────────────────────────

  function renderStitch(
    path: string,
    knot: DocumentSymbol,
    stitch: DocumentSymbol,
    row: FlatRow,
    depth: number,
  ) {
    const stitchId = row.key;
    const isActive = activeDocKey === stitchId;
    const target: TabTarget = {
      kind: "symbol",
      path,
      name: stitch.name,
      start: stitch.full_start,
      end: stitch.full_end,
    };

    return (
      <BinderRow
        key={stitchId}
        rowKey={stitchId}
        depth={depth}
        kind="stitch"
        label={stitch.name}
        expandable={false}
        isExpanded={false}
        isActive={isActive}
        isSelected={selectedKeys.has(stitchId)}
        isFocused={focusedKey === stitchId}
        isDragging={dragState?.sourceKeys.includes(stitchId) ?? false}
        isDropInto={dropTarget?.kind === "into" && dropTarget.targetKey === stitchId}
        dropLinePosition={dropLineFor(stitchId)}
        draggable={true}
        onChevronClick={() => {}}
        onClick={(e) => handleRowClick(stitchId, target, e)}
        onDoubleClick={() => handleOpenPinned(target)}
        onContextMenu={(e) => handleContextMenu(e, row)}
        onDragStart={(e) => handleDragStart(e, row)}
        onDragEnd={handleDragEnd}
        onDragEnter={(e) => handleDragOver(e, row)}
        onDragOver={(e) => handleDragOver(e, row)}
        onDrop={(e) => handleDrop(e, row)}
      />
    );
  }

  function renderKnot(path: string, knot: DocumentSymbol, row: FlatRow, depth: number) {
    const knotKey = row.key;
    const stitches = knot.children.filter((c) => c.kind === "stitch");
    const hasStitches = stitches.length > 0;
    const isExpanded = !effectiveCollapsed.has(knotKey);
    const isActive = activeDocKey === knotKey;
    const target: TabTarget = {
      kind: "symbol",
      path,
      name: knot.name,
      start: knot.full_start,
      end: knot.full_end,
    };

    return (
      <div key={knotKey}>
        <BinderRow
          rowKey={knotKey}
          depth={depth}
          kind="knot"
          marks={symbolMarks(diagnosticsList, path, knot)}
          extraActions={
            <button
              type="button"
              className="brink-binder-row-action"
              title="New stitch"
              onClick={(e) => {
                e.stopPropagation();
                openCreateInput(knotKey, "stitch");
              }}
            >
              <StitchPlusIcon />
            </button>
          }
          isFunction={knot.detail === "function"}
          label={knot.name}
          expandable={hasStitches}
          isExpanded={isExpanded}
          isActive={isActive}
          isSelected={selectedKeys.has(knotKey)}
          isFocused={focusedKey === knotKey}
          isDragging={dragState?.sourceKeys.includes(knotKey) ?? false}
          isDropInto={dropTarget?.kind === "into" && dropTarget.targetKey === knotKey}
          dropLinePosition={dropLineFor(knotKey)}
          draggable={true}
          onChevronClick={() => toggleCollapsed(knotKey)}
          onClick={(e) => handleRowClick(knotKey, target, e)}
          onDoubleClick={() => handleOpenPinned(target)}
          onContextMenu={(e) => handleContextMenu(e, row)}
          onDragStart={(e) => handleDragStart(e, row)}
          onDragEnd={handleDragEnd}
          onDragEnter={(e) => handleDragOver(e, row)}
          onDragOver={(e) => handleDragOver(e, row)}
          onDrop={(e) => handleDrop(e, row)}
        />
        {hasStitches &&
          isExpanded &&
          stitches.map((s) => {
            const sRow = flatRows.find((r) => r.key === `${path}::${knot.name}::${s.name}`);
            if (!sRow) return null;
            return renderStitch(path, knot, s, sRow, depth + 1);
          })}
        {creating !== null &&
          creating.kind === "stitch" &&
          creating.container === knotKey &&
          renderCreateGroup(knotKey, depth + 1)}
      </div>
    );
  }

  function renderFile(file: FileOutline, depth: number) {
    const knots = file.symbols.filter((s) => s.kind === "knot");
    // Files mode (#3036, the ruled default): symbol rows exist only in
    // Structure mode — a file is a leaf, and the whole knot/stitch layer
    // (with every structural op) reveals behind the toggle. A live search
    // (#3040) overrides both gates: matches must be visible.
    const hasChildren = (structureMode || searching) && knots.length > 0;
    const fileKey = file.path;
    const isExpanded = !effectiveCollapsed.has(fileKey);
    const isActive = activeDocKey === fileKey;
    const target: TabTarget = { kind: "file", path: file.path };
    const fileRow = flatRows.find((r) => r.key === fileKey);
    // Scope marks (#3021 — Binder.dc.html): the entry is the project's
    // anchor; a source file outside the compile closure is on disk, not
    // in the story ("not included"), and renders dimmed with a badge.
    const isEntry = entryFile !== null && file.path === entryFile;
    // A draft (#3145) is out of scope by declaration, so it suppresses the
    // "not included" badge — that badge states a problem, and a draft is
    // not one. The status moves into the row's ICON instead (decision log
    // 2026-08-27), which is why nothing takes the badge slot here.
    const isDraft = draftFiles.includes(file.path);
    const notIncluded =
      !isEntry && !isDraft && isOutOfScope(file.path, closureFiles, rawOutline);

    return (
      <div key={fileKey}>
        <BinderRow
          rowKey={fileKey}
          depth={depth}
          kind="file"
          label={displayName(file.path)}
          // The entry, like a draft, carries its status in its ICON rather
          // than a text badge — a word competing with the filename for the
          // row's width, in a column where every row is otherwise the same
          // drop.
          badge={notIncluded ? { text: "not included", tone: "muted" } : undefined}
          entry={isEntry}
          // A draft carries its status in its ICON (decision log
          // 2026-08-27), so it takes no badge and no dimming: dimming
          // reads as "lesser", and a draft is deliberate, not degraded.
          draft={isDraft}
          dimmed={notIncluded}
          marks={marksByFile.get(file.path)}
          onMenuClick={(e) => fileRow && handleContextMenu(e, fileRow)}
          extraActions={
            // Rendered in BOTH modes (inert outside Structure): a slot that
            // appears only sometimes shifts the badge on every mode toggle —
            // the same reserved-width disease the left-side handle had.
            structureMode ? (
              <button
                type="button"
                className="brink-binder-row-action"
                title="New knot"
                onClick={(e) => {
                  e.stopPropagation();
                  openCreateInput(file.path, "knot");
                }}
              >
                <KnotPlusIcon />
              </button>
            ) : (
              <span className="brink-binder-row-action placeholder" aria-hidden>
                <KnotPlusIcon />
              </span>
            )
          }
          expandable={hasChildren}
          isExpanded={isExpanded}
          isActive={isActive}
          isSelected={selectedKeys.has(fileKey)}
          isFocused={focusedKey === fileKey}
          isDragging={dragState?.sourceKind === "file" && dragState.sourceKeys.includes(fileKey)}
          isDropInto={false}
          dropLinePosition={dropLineFor(fileKey)}
          draggable={canRenameFiles}
          editing={
            renaming && !renaming.isFolder && renaming.key === fileKey
              ? { initial: displayName(file.path), onCommit: commitRename, onCancel: cancelRename }
              : undefined
          }
          onChevronClick={() => toggleCollapsed(fileKey)}
          onClick={(e) => handleRowClick(fileKey, target, e)}
          onDoubleClick={() => handleOpenPinned(target)}
          onContextMenu={(e) => (fileRow ? handleContextMenu(e, fileRow) : e.preventDefault())}
          onDragStart={(e) => fileRow && handleDragStart(e, fileRow)}
          onDragEnd={handleDragEnd}
          onDragEnter={(e) => fileRow && handleDragOver(e, fileRow)}
          onDragOver={(e) => fileRow && handleDragOver(e, fileRow)}
          onDrop={(e) => fileRow && handleDrop(e, fileRow)}
        />
        {creating !== null &&
          creating.kind === "knot" &&
          creating.container === file.path &&
          renderCreateGroup(file.path, depth + 1)}
        {isExpanded &&
          hasChildren &&
          knots.map((k) => {
            const kRow = flatRows.find((r) => r.key === `${file.path}::${k.name}`);
            if (!kRow) return null;
            return renderKnot(file.path, k, kRow, depth + 1);
          })}
      </div>
    );
  }

  function renderFolder(folder: FolderNode, depth: number) {
    const isExpanded = !effectiveCollapsed.has(folder.key);
    const folderRow = flatRows.find((r) => r.key === folder.key);
    return (
      <div key={folder.key}>
        <BinderRow
          rowKey={folder.key}
          depth={depth}
          kind="folder"
          label={folder.name}
          expandable={folder.children.length > 0}
          isExpanded={isExpanded}
          isActive={false}
          isSelected={selectedKeys.has(folder.key)}
          isFocused={focusedKey === folder.key}
          isDragging={dragState?.sourceKind === "folder" && dragState.sourceKeys.includes(folder.key)}
          isDropInto={dropTarget?.kind === "into" && dropTarget.targetKey === folder.key}
          dropLinePosition={dropLineFor(folder.key)}
          draggable={canRenameFiles}
          editing={
            renaming?.isFolder && renaming.key === folder.key
              ? { initial: folder.name, onCommit: commitRename, onCancel: cancelRename }
              : undefined
          }
          onMenuClick={(e) => folderRow && handleContextMenu(e, folderRow)}
          onChevronClick={() => toggleCollapsed(folder.key)}
          onClick={() => {
            setFocusedKey(folder.key);
            toggleCollapsed(folder.key);
          }}
          onDoubleClick={() => {}}
          onContextMenu={(e) => (folderRow ? handleContextMenu(e, folderRow) : e.preventDefault())}
          onDragStart={(e) => folderRow && handleDragStart(e, folderRow)}
          onDragEnd={handleDragEnd}
          onDragEnter={(e) => folderRow && handleDragOver(e, folderRow)}
          onDragOver={(e) => folderRow && handleDragOver(e, folderRow)}
          onDrop={(e) => folderRow && handleDrop(e, folderRow)}
        />
        {isExpanded && renderTree(folder, depth + 1)}
        {creating !== null && creating.container === folder.key && renderCreateGroup(folder.key, depth + 1)}
      </div>
    );
  }

  function renderTree(level: TreeLevel, depth: number) {
    return (
      <>
        {level.children.map((child) =>
          child.kind === "folder"
            ? renderFolder(child.folder, depth)
            : renderFile(child.file, depth),
        )}
      </>
    );
  }

  // ── Library section (mounted std/ files, issue #2306/#2343) ──────
  //
  // A visually distinct, read-only counterpart to the project's own file
  // tree: browsable (folders expand/collapse) and openable (click/double-
  // click opens the file exactly like a project file — reads work through
  // the normal `openTarget` path), but no drag, no context menu, and no
  // inline rename/new-file affordances. Files render at folder granularity
  // only (no knot/stitch drill-down): opening a file shows its full
  // contents, including every knot/stitch, in the same read-only editor
  // view — see `DocumentSessions.slotExtensions` (`EditorState.readOnly`).
  // Actual edit refusal lives at the wasm/session layer regardless of what
  // this component renders; this section exists so a mounted file is
  // discoverable at all instead of the pre-#2343 "hidden entirely".

  function renderLibraryFolder(folder: FolderNode, depth: number) {
    const key = libraryFolderKey(folder.key);
    const isExpanded = !collapsed.has(key);
    return (
      <div key={key}>
        <BinderRow
          rowKey={key}
          depth={depth}
          kind="folder"
          label={folder.name}
          expandable
          isExpanded={isExpanded}
          isActive={false}
          isSelected={false}
          isFocused={false}
          isDragging={false}
          isDropInto={false}
          dropLinePosition={null}
          draggable={false}
          onChevronClick={() => toggleCollapsed(key)}
          onClick={() => toggleCollapsed(key)}
          onDoubleClick={() => {}}
          onContextMenu={(e) => e.preventDefault()}
          onDragStart={(e) => e.preventDefault()}
          onDragEnd={() => {}}
          onDragEnter={(e) => e.preventDefault()}
          onDragOver={(e) => e.preventDefault()}
          onDrop={(e) => e.preventDefault()}
        />
        {isExpanded && renderLibraryTree(folder, depth + 1)}
      </div>
    );
  }

  function renderLibraryFile(file: FileOutline, depth: number, label = displayName(file.path)) {
    const fileKey = file.path;
    const isActive = activeDocKey === fileKey;
    const target: TabTarget = { kind: "file", path: file.path };
    return (
      <BinderRow
        key={fileKey}
        rowKey={fileKey}
        depth={depth}
        kind="file"
        label={label}
        expandable={false}
        isExpanded={false}
        isActive={isActive}
        isSelected={false}
        isFocused={false}
        isDragging={false}
        isDropInto={false}
        dropLinePosition={null}
        draggable={false}
        onChevronClick={() => {}}
        onClick={() => handleLibraryFileClick(target)}
        onDoubleClick={() => handleOpenPinned(target)}
        onContextMenu={(e) => e.preventDefault()}
        onDragStart={(e) => e.preventDefault()}
        onDragEnd={() => {}}
        onDragEnter={(e) => e.preventDefault()}
        onDragOver={(e) => e.preventDefault()}
        onDrop={(e) => e.preventDefault()}
      />
    );
  }

  function renderLibraryTree(level: TreeLevel, depth: number) {
    return (
      <>
        {level.children.map((child) =>
          child.kind === "folder"
            ? renderLibraryFolder(child.folder, depth)
            : renderLibraryFile(child.file, depth),
        )}
      </>
    );
  }

  function renderReadOnlySection(
    key: string,
    label: string,
    isExpanded: boolean,
    toggle: () => void,
  ) {
    return (
      <BinderRow
        rowKey={key}
        depth={0}
        kind="library"
        label={label}
        expandable
        isExpanded={isExpanded}
        isActive={false}
        isSelected={false}
        isFocused={false}
        isDragging={false}
        isDropInto={false}
        dropLinePosition={null}
        draggable={false}
        onChevronClick={toggle}
        onClick={toggle}
        onDoubleClick={() => {}}
        onContextMenu={(e) => e.preventDefault()}
        onDragStart={(e) => e.preventDefault()}
        onDragEnd={() => {}}
        onDragEnter={(e) => e.preventDefault()}
        onDragOver={(e) => e.preventDefault()}
        onDrop={(e) => e.preventDefault()}
      />
    );
  }

  const libraryTree = buildBinderTree(libraryFiles);
  const outsideExpanded = !collapsed.has(OUTSIDE_ROW_KEY);

  // Every expandable key, for collapse-all (#3036): folders, files with
  // symbol children (Structure mode only), knots with stitches, and the
  // Library's folders. Cheap to recompute per render; only used on click.
  const collapseAllKeys = (): string[] => {
    const keys: string[] = [];
    const walkFolders = (level: TreeLevel, toKey: (k: string) => string): void => {
      for (const folder of level.folders) {
        keys.push(toKey(folder.key));
        walkFolders(folder, toKey);
      }
      if (structureMode) {
        for (const file of level.files) {
          const knots = file.symbols.filter((sym) => sym.kind === "knot");
          if (knots.length > 0) keys.push(toKey(file.path));
          for (const k of knots) {
            if (k.children.some((c) => c.kind === "stitch")) {
              keys.push(toKey(`${file.path}::${k.name}`));
            }
          }
        }
      }
    };
    walkFolders(buildBinderTree(outline), (k) => k);
    walkFolders(buildBinderTree(libraryFiles), (k) => libraryFolderKey(k));
    return keys;
  };

  return (
    <div
      ref={containerRef}
      className="brink-binder"
      tabIndex={0}
      onKeyDown={handleKeyDown}
    >
      <div className="brink-binder-toolbar">
        <div className="brink-binder-mode-toggle" role="tablist" aria-label="Binder mode">
          <button
            title="Files"
            className={structureMode ? "" : "active"}
            onClick={() => structureMode && toggleStructureMode()}
          >
            <FilesModeIcon />
          </button>
          <button
            title="Structure"
            className={structureMode ? "active" : ""}
            onClick={() => !structureMode && toggleStructureMode()}
          >
            <StructureModeIcon />
          </button>
        </div>
        <div className="spacer" />
        <button
          className={"brink-binder-tool" + (searchOpen ? " active" : "")}
          title="Search binder"
          onClick={() => {
            const next = !searchOpen;
            setSearchOpen(next);
            if (!next) setQuery("");
            else requestAnimationFrame(() => searchRef.current?.focus());
          }}
        >
          <SearchIcon />
        </button>
        <button
          className="brink-binder-tool"
          title="Expand all"
          onClick={() => setAllCollapsed([])}
        >
          <ExpandAllIcon />
        </button>
        <button
          className="brink-binder-tool"
          title="Collapse all"
          onClick={() => setAllCollapsed(collapseAllKeys())}
        >
          <CollapseAllIcon />
        </button>
      </div>
      {searchOpen && (
        <div className="brink-binder-search">
          <input
            ref={searchRef}
            className="brink-binder-search-input"
            type="text"
            placeholder="file or knot/stitch name…"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                e.preventDefault();
                setQuery("");
                setSearchOpen(false);
              }
            }}
          />
          {query !== "" && (
            <button
              className="brink-binder-search-clear"
              title="Clear"
              onClick={() => setQuery("")}
            >
              ×
            </button>
          )}
        </div>
      )}
      {renderTree(buildBinderTree(visibleOutline, treeOptions), 0)}
      {renderCreateGroup("", 0, true)}
      {outsideFiles.length > 0 && (
        <div className="brink-binder-library-section">
          {renderReadOnlySection(OUTSIDE_ROW_KEY, "Outside this folder", outsideExpanded, () =>
            toggleCollapsed(OUTSIDE_ROW_KEY),
          )}
          {outsideExpanded && outsideFiles.map((file) => renderLibraryFile(file, 1, file.path))}
        </div>
      )}
      {libraryFiles.length > 0 && !projectIsInk && (
        <div className="brink-binder-library-section">
          {renderReadOnlySection(
            LIBRARY_ROW_KEY,
            "Library",
            libraryExpanded,
            toggleLibraryExpanded,
          )}
          {libraryExpanded && renderLibraryTree(libraryTree, 1)}
        </div>
      )}
      {dragState?.sourceKind === "file" && dragState.sourceKeys.some((k) => k.includes("/")) && (
        <div
          className={"brink-binder-root-drop" + (rootDropActive ? " active" : "")}
          onDragEnter={handleRootDragOver}
          onDragOver={handleRootDragOver}
          onDragLeave={() => setRootDropActive(false)}
          onDrop={handleRootDrop}
        >
          Move to project root
        </div>
      )}
      {hasConfig && (
        <div className="brink-binder-config-slot">
          <div
            className="brink-binder-row brink-binder-config-row"
            data-binder-row-key="brink.toml"
            onClick={() => openTarget({ kind: "file", path: "brink.toml" }, false)}
          >
            <span className="brink-binder-icon brink-binder-icon-config">
              <GearIcon />
            </span>
            <span className="brink-binder-config-name">brink.toml</span>
          </div>
        </div>
      )}
      {contextMenu && (
        <BinderContextMenu
          x={contextMenu.x}
          y={contextMenu.y}
          target={contextMenu.target}
          outline={outline}
          onAction={handleContextMenuAction}
          onClose={() => setContextMenu(null)}
        />
      )}
      <Overlay
        open={pendingDelete !== null}
        onClose={() => setPendingDelete(null)}
        className="brink-binder-confirm"
      >
        <div className="brink-binder-confirm-message">{pendingDelete?.message}</div>
        <div className="brink-binder-confirm-actions">
          <button
            type="button"
            className="brink-binder-confirm-cancel"
            onClick={() => setPendingDelete(null)}
          >
            Cancel
          </button>
          <button
            type="button"
            className="brink-binder-confirm-delete"
            onClick={() => {
              pendingDelete?.run();
              setPendingDelete(null);
            }}
          >
            Delete
          </button>
        </div>
      </Overlay>
    </div>
  );
}

// ── Helper: build TabTarget from flat row ───────────────────────────

function buildTarget(row: FlatRow, outline: FileOutline[]): TabTarget | null {
  if (row.kind === "file") {
    return { kind: "file", path: row.path };
  }
  const file = outline.find((f) => f.path === row.path);
  if (!file) return null;

  if (row.kind === "knot") {
    const knot = file.symbols.find((s) => s.kind === "knot" && s.name === row.knot);
    if (!knot) return null;
    return {
      kind: "symbol",
      path: row.path,
      name: knot.name,
      start: knot.full_start,
      end: knot.full_end,
    };
  }

  if (row.kind === "stitch") {
    const knot = file.symbols.find((s) => s.kind === "knot" && s.name === row.knot);
    const stitch = knot?.children.find((c) => c.kind === "stitch" && c.name === row.stitch);
    if (!stitch) return null;
    return {
      kind: "symbol",
      path: row.path,
      name: stitch.name,
      start: stitch.full_start,
      end: stitch.full_end,
    };
  }

  return null;
}

export const Binder = memo(BinderInner);
