//! Interactive queries — hover, completions, document symbols.
//!
//! These are request/response, which is what makes moving the session to a
//! worker cheap rather than invasive: `gpui-base`'s provider traits already
//! return a `Task`, so nothing on the UI side has to change shape. This is
//! how LSP works, and how Zed reaches its own analysis.
//!
//! A query is answered **after** the edits queued ahead of it, in the same
//! drain. The channel is FIFO and the editor sends its `Edit` before asking
//! (`document.rs`, `seed_edit`), so a query never sees text older than the
//! keystroke that prompted it. [`clamp_offset`] is the guard behind that
//! promise: an offset past the text is pulled back to its end rather than
//! allowed to panic the analysis thread.
//!
//! Results are plain data in **byte offsets**, like everything else crossing
//! the boundary. The mapping onto `lsp_types` lives with the editor that
//! consumes it, so it exists once.

use brink_db::LiveProject;
use brink_ide::OpenFile;
use brink_ide::passage::PassageOrigin;
use brink_ir::SymbolKind;

/// What the UI wants to know.
#[derive(Debug, Clone)]
pub enum QueryKind {
    Hover {
        path: String,
        offset: u32,
    },
    /// The call the cursor is in: its signature, and which argument it is
    /// on — parameter hints while typing a call.
    SignatureHelp {
        path: String,
        offset: u32,
    },
    Completions {
        path: String,
        offset: u32,
    },
    /// Every value the host manifest offers for the literal argument ending
    /// at `offset`, unnarrowed — what a value chip opens on.
    ArgumentValues {
        path: String,
        offset: u32,
    },
    DocumentSymbols {
        path: String,
    },
    /// A file's nested structure — knots, stitches, choices, conditionals
    /// and sequences, by source range: what the pinned lines pin.
    Scopes {
        path: String,
    },
    InlayHints {
        path: String,
    },
    /// Every knot and stitch in the project — the Conventions editor's
    /// passage picker (ruled 2026-09-02: sample lines come from a
    /// knot/stitch selector).
    PassageIndex,
    /// Every place the ⌘K go-to can take you besides a file: knots,
    /// functions, stitches and labels, across the author's files.
    GoToIndex,
    /// Every `hex_color` literal in a file, for the editor's colour
    /// swatches. Cheap and per-file, like inlay hints.
    DocumentColors {
        path: String,
    },
    /// Turn the line at `offset` into another structural element — a
    /// choice, a gather, plain narrative, a choice body. The sigil
    /// arithmetic is `brink-ide`'s (`line_convert::convert_element`),
    /// which reads the line's real structural context rather than
    /// sniffing its text.
    ConvertLine {
        path: String,
        offset: u32,
        target: ConvertTarget,
    },
    /// Lift a stitch out of its knot and make it a knot of its own.
    Promote {
        path: String,
        knot: String,
        stitch: String,
    },
    /// Fold a knot into the knot ABOVE it as a stitch. The destination is
    /// the preceding knot in the file — the place a demoted knot lands
    /// when a file is read top to bottom — and the worker resolves it,
    /// since the panel has no reason to know the file's order.
    Demote {
        path: String,
        knot: String,
        /// Into this knot instead of the one above (the menu's "Demote
        /// into ▸").
        into: Option<String>,
    },
    /// Move a stitch out of `knot` into `dest`, its references following.
    MoveStitch {
        path: String,
        knot: String,
        stitch: String,
        dest: String,
    },
    /// Move a knot — or, with `stitch`, one of its stitches — one place up
    /// or down among its siblings.
    Reorder {
        path: String,
        knot: String,
        stitch: Option<String>,
        up: bool,
    },
    /// Move a file to a new path, rewriting every `INCLUDE` that points
    /// at it and its own relative ones (#3656).
    MoveFile {
        from: String,
        to: String,
    },
    /// Move a folder, every file in it with it, rewriting the `INCLUDE`s
    /// the move affects against one pre-move snapshot.
    MoveFolder {
        from: String,
        to: String,
    },
    /// Lift the selected lines into a new knot (or function), replacing
    /// them with a call. `start`/`end` are byte offsets, snapped to whole
    /// lines by the op itself.
    Extract {
        path: String,
        start: u32,
        end: u32,
        name: String,
        /// A `=== function name() ===` rather than a knot.
        function: bool,
    },
    /// Spelling and light grammar over one file's prose. Answered in the
    /// worker loop, which holds the `[prose]` config the check needs.
    Prose {
        path: String,
    },
    /// The whole-project story graph — knots and stitches as nodes,
    /// diverts and choices as edges. Answered in the worker loop rather
    /// than in `answer`, since it needs the entry and the file list.
    StoryGraph,
    /// The content lines of `path` (`knot` or `knot.stitch`), as the
    /// author would mark them.
    Passage {
        path: String,
    },
    // ── Navigation (INVENTORY §0 item 1) ──────────────────────────────
    /// Where the symbol under `offset` is declared.
    Definition {
        path: String,
        offset: u32,
    },
    /// Every site that uses the symbol under `offset`, classified.
    References {
        path: String,
        offset: u32,
        include_declaration: bool,
    },
    /// Whether the symbol under `offset` can be renamed, and the range the
    /// editor should seed its prompt from.
    PrepareRename {
        path: String,
        offset: u32,
    },
    /// The full cross-file rename, gated: computed and re-analyzed, never
    /// applied here. Applying is the UI's act (ruled 2026-06-20, "safe-by-
    /// default with an in-place breakage report").
    Rename {
        path: String,
        offset: u32,
        new_name: String,
    },
    /// Structural fold candidates for `path`.
    FoldingRanges {
        path: String,
    },
    // ── Fixes (INVENTORY §0 item 3; `crate::fixes`) ───────────────────
    /// Every offered fix for the visible diagnostics under `offset`.
    FixesAt {
        path: String,
        offset: u32,
    },
    /// Every offered fix in the compilation, for the Problems panel.
    FixOffers,
    /// Run the safe batch to its fixpoint; the session is rolled back and
    /// the changed files answered for the host to write.
    FixAll {
        scope: crate::fixes::FixScope,
    },
    /// Whole-source refactors at `offset` (sort knots, format a knot…).
    Refactors {
        path: String,
        offset: u32,
    },
    /// The text a refactor produces.
    ResolveRefactor {
        path: String,
        data: String,
    },
    /// The file as `brink fmt` would write it (`[project] indent`
    /// honoured). Ink only: the formatter parses with the ink frontend, so
    /// a `.brink` file answers `None` rather than being fed to it.
    Format {
        path: String,
    },
    /// The compiled program, for the Program Explorer — see
    /// [`crate::program`]. Answered by the worker loop itself, which holds
    /// the entry and file list a compile needs.
    Program,
    /// The compiled program's `.inkt` dump, for Compiled Output — see
    /// [`crate::compiled`]. Answered by the worker loop for the same
    /// reason as [`Self::Program`], and off the same memoized compile.
    CompiledOutput,
    /// The story as a file to give to others, [`crate::export`]. Also off the
    /// memoized compile.
    Export(crate::export::ExportKind),
}

/// The answer. `Unavailable` is the honest result for a path the session
/// does not hold or a project that has not analyzed yet — distinct from an
/// empty answer, which means "asked, and there is nothing here".
#[derive(Debug, Clone)]
pub enum QueryResult {
    Hover(Option<HoverInfo>),
    SignatureHelp(Option<Signature>),
    Completions(Vec<Completion>),
    DocumentSymbols(Vec<Symbol>),
    Scopes(Vec<Scope>),
    InlayHints(Vec<InlayHint>),
    PassageIndex(Vec<PassageSymbol>),
    GoToIndex(Vec<GoToSymbol>),
    /// `None` when the path names nothing in the project.
    Passage(Option<Vec<PassageLine>>),
    /// `None` when nothing under the offset resolves.
    Definition(Option<Location>),
    References(Vec<Reference>),
    /// `None` when the symbol under the offset is not renameable.
    PrepareRename(Option<(u32, u32)>),
    /// `None` when the rename cannot be computed at all — distinct from a
    /// plan that is computed but unsafe, which comes back with its report.
    Rename(Option<RenamePlan>),
    FoldingRanges(Vec<Fold>),
    FixesAt(Vec<crate::fixes::FixPlan>),
    FixOffers(crate::fixes::FixOffers),
    FixAll(crate::fixes::FixAllReport),
    Refactors(Vec<crate::fixes::Refactor>),
    /// `None` when the refactor changes nothing.
    ResolvedRefactor(Option<String>),
    /// `None` when the file is native, unknown, or already formatted.
    Formatted(Option<String>),
    Program(Box<crate::program::ProgramReport>),
    StoryGraph(Box<crate::graph::StoryGraphReport>),
    Prose(Vec<crate::prose::ProseLint>),
    /// `(start, end, "#RRGGBB")` per literal, in byte offsets.
    DocumentColors(Vec<(u32, u32, String)>),
    /// A structural move — promote or demote — as a plan the studio
    /// applies, or a refusal with the reason.
    Structural(StructuralOutcome),
    /// A file or folder move as a plan the studio applies, or a refusal.
    Move(MoveOutcome),
    /// A single text edit, or `None` when the conversion makes no sense
    /// for the line asked about (a knot header, or the type it already
    /// is).
    LineEdit(Option<LineEdit>),
    CompiledOutput(Box<crate::compiled::CompiledOutput>),
    Export(Box<Result<crate::export::Exported, String>>),
    Unavailable,
}

/// What a structural move came back with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StructuralOutcome {
    Plan(Box<StructuralPlan>),
    /// The op cannot be done, and why — a name collision, a knot with
    /// stitches of its own, nothing above it to demote into. Said rather
    /// than silently skipped: an author who asked deserves the reason.
    Refused(String),
}

/// The answer to [`QueryKind::MoveFile`] / [`QueryKind::MoveFolder`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoveOutcome {
    Plan(Box<MovePlan>),
    /// The destination is taken, or nothing is there to move.
    Refused(String),
}

/// One file a move relocates: where it was, where it goes, and its text
/// there — its own relative `INCLUDE`s already rewritten for the new
/// directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovedFile {
    pub from: String,
    pub to: String,
    pub text: String,
}

/// A file or folder move, ready to apply: the files that relocate, and
/// the `INCLUDE` rewrites in files that stay put. `introduced` empty means
/// safe — anything else is the breakage report's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovePlan {
    /// "Moved acts/ to parts/" — for the notice.
    pub summary: String,
    pub moved: Vec<MovedFile>,
    pub edits: Vec<TextEdit>,
    pub introduced: Vec<Introduced>,
}

impl MovePlan {
    #[must_use]
    pub fn is_safe(&self) -> bool {
        self.introduced.is_empty()
    }
}

/// A structural move, ready to apply. `new_source` replaces the primary
/// file wholesale; `edits` are the reference rewrites that land in OTHER
/// files. `introduced` empty means safe — anything else is the breakage
/// report's content, and applying it is the author's call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructuralPlan {
    /// What happened, for the notice: "Promoted `linger` to a knot".
    pub summary: String,
    pub path: String,
    pub new_source: String,
    pub edits: Vec<TextEdit>,
    pub introduced: Vec<Introduced>,
}

impl StructuralPlan {
    #[must_use]
    pub fn is_safe(&self) -> bool {
        self.introduced.is_empty()
    }
}

/// What a line is being turned into. A plain mirror of
/// `brink_ide::line_convert::ConvertTarget`, so nothing of the engine
/// crosses to the main thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConvertTarget {
    Narrative,
    Choice { sticky: bool },
    Gather,
    ChoiceBody,
}

/// Replace `from..to` with `insert`, in bytes of one file. Distinct from
/// [`TextEdit`], which is a rename's per-file edit and carries the path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineEdit {
    pub from: u32,
    pub to: u32,
    pub insert: String,
}

/// A place in the project, in bytes of that file.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Location {
    pub path: String,
    pub start: u32,
    pub end: u32,
}

/// How a reference site uses the symbol. Mirrors `brink_ide`'s
/// `ReferenceKind` as plain data so the app never imports the engine's
/// navigation types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReferenceKind {
    Decl,
    Call,
    Divert,
    Read,
    Write,
}

impl ReferenceKind {
    /// The Search card's badge text (docs/search-results-cards-spec.md).
    #[must_use]
    pub fn badge(self) -> &'static str {
        match self {
            Self::Decl => "decl",
            Self::Call => "call",
            Self::Divert => "divert",
            Self::Read => "read",
            Self::Write => "write",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    pub location: Location,
    pub kind: ReferenceKind,
}

/// One edit of a rename, in bytes of `path` as it was when the plan was
/// computed. Ranges are disjoint per file; apply them last-to-first.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TextEdit {
    pub path: String,
    pub start: u32,
    pub end: u32,
    pub new_text: String,
}

/// A diagnostic the rename would introduce.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Introduced {
    pub severity: brink_ir::Severity,
    pub code: String,
    pub message: String,
    pub path: String,
    /// 1-based.
    pub line: u32,
    /// 1-based.
    pub col: u32,
}

/// A computed rename and its safety report. `safe` is `introduced.is_empty()`
/// AND the symbol is not an external: an `EXTERNAL`'s name is the
/// story↔engine contract, so that rename is always unsafe (ruled 2026-08-24)
/// and applies only through Force.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenamePlan {
    pub old_name: String,
    pub new_name: String,
    pub edits: Vec<TextEdit>,
    pub introduced: Vec<Introduced>,
    pub external: bool,
    /// Why the rename can't be done at all, if so.
    pub refused: Option<String>,
}

impl RenamePlan {
    #[must_use]
    pub fn is_safe(&self) -> bool {
        self.introduced.is_empty() && !self.external && self.refused.is_none()
    }

    /// Files touched, in edit order without repeats.
    #[must_use]
    pub fn files(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for e in &self.edits {
            if !out.contains(&e.path.as_str()) {
                out.push(&e.path);
            }
        }
        out
    }
}

/// What kind of block a [`Scope`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeKind {
    Knot,
    Stitch,
    /// A choice and its branch.
    Choice,
    /// A conditional: `{ cond: … }` and its branches.
    Conditional,
    /// A sequence, cycle, shuffle or once-only block.
    Sequence,
    /// One branch of a conditional or sequence, from its `- …` line.
    Branch,
}

/// A block of the file, by byte range: the scopes that nest, as the
/// structural projection's containers have them. Gathers are left out —
/// a `-` continuation is not a block anything opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scope {
    pub kind: ScopeKind,
    pub start: u32,
    pub end: u32,
}

/// A fold candidate, in 0-based lines — what the editor's gutter offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fold {
    pub start_line: u32,
    pub end_line: u32,
}

/// One entry of the passage picker: `knot` or `knot.stitch`, and the file
/// that declares it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassageSymbol {
    pub path: String,
    pub is_stitch: bool,
    pub file: String,
    /// The declaration's own name span, so a caller can reveal it rather
    /// than only open its file. Byte offsets, like everything else that
    /// crosses this boundary.
    pub span: std::ops::Range<usize>,
}

/// What a go-to place is — which decides its icon and its chip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoToKind {
    Knot,
    /// A knot declared `function`: the same construct, a different icon.
    Function,
    Stitch,
    Label,
}

/// One place the go-to can reveal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoToSymbol {
    pub kind: GoToKind,
    /// The dotted address: `knot`, `knot.stitch`, `knot.stitch.label`.
    pub qualified: String,
    pub file: String,
    /// The declaration's own name span, so going there reveals it.
    pub span: std::ops::Range<usize>,
    /// 1-based line of the name.
    pub line: u32,
}

/// One content line of a passage, with the file it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassageLine {
    pub text: String,
    pub tags: Vec<String>,
    /// Zero-based source line.
    pub line: u32,
    pub origin: PassageOrigin,
    pub file: String,
}

/// A parameter-name hint, drawn inside the line although the buffer does
/// not contain it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlayHint {
    pub offset: u32,
    /// Already carries its own `:`; `padding_right` is folded in here so the
    /// editor does not have to know the convention. A value chip's is the
    /// value's bare label.
    pub label: String,
    /// A value label after a literal argument — drawn as a chip that opens
    /// the argument's values (`QueryKind::ArgumentValues`), not as a hint.
    pub value_chip: bool,
}

/// A call's signature, for parameter hints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    /// The whole signature as shown, e.g. `greet(name, times)`.
    pub label: String,
    pub documentation: Option<String>,
    /// Each parameter's label, as it appears inside `label`.
    pub parameters: Vec<String>,
    /// Which parameter the cursor is on.
    pub active: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoverInfo {
    /// Markdown. Links are `[text](#N)`, `N` indexing [`Self::links`] —
    /// `brink_ide::hover`'s own convention, kept so a renderer can follow
    /// them; `brink_ide::hover::strip_link_refs` flattens them for one
    /// that cannot.
    pub markdown: String,
    pub range: Option<(u32, u32)>,
    /// Where each `#N` link goes: a root-relative path and a byte range.
    /// A target in a file the session has no path for is `None`, and its
    /// link renders as plain text.
    pub links: Vec<Option<HoverTarget>>,
}

/// A hover link's destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoverTarget {
    pub path: String,
    pub start: u32,
    pub end: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    pub label: String,
    pub kind: CompletionKind,
    /// Secondary text the kind does not already say (a value's detail).
    pub detail: Option<String>,
    /// What to write and over which byte range, when that is not just the
    /// label at the cursor: an argument value shows its label and inserts
    /// its literal over what was typed of it.
    pub replace: Option<(String, std::ops::Range<u32>)>,
    /// Edits made with it elsewhere in the file, as text and byte range: the
    /// `INCLUDE` a symbol from a file this one does not reach needs.
    pub extra_edits: Vec<(String, std::ops::Range<u32>)>,
}

/// Kept as brink's own kind rather than an LSP one so the LSP mapping is
/// written once, next to the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionKind {
    Symbol(SymbolKind),
    StdlibFunction,
    /// `DONE` / `END`.
    Builtin,
    /// A value from the host manifest for the argument being written: a
    /// type's static `values`, or its `enum` members.
    Value,
    /// A file an `INCLUDE` line can name (#3731).
    File,
}

/// One declaration in a file's outline — a knot (with its stitches), a
/// function, or a top-level `VAR` / `CONST` / `LIST` / `STRUCT` /
/// `EXTERNAL` — for the Binder's structure view and Writing mode's sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    /// What it declares. A function is a `Knot` with `is_function`.
    pub kind: SymbolKind,
    /// The name's own range — where "play from here" jumps to.
    pub start: u32,
    /// The whole declaration, header through body.
    pub full_start: u32,
    pub full_end: u32,
    pub is_function: bool,
    /// A global's initial value as written (`= 5`, `= (a, b)`), trimmed —
    /// shown faint beside its name. `None` for anything else.
    pub value: Option<String>,
    pub children: Vec<Symbol>,
}

/// Every `hex_color` argument literal in a file — the swatch the editor
/// draws beside it, and the value its picker edits.
fn document_colors(project: &LiveProject, path: &str) -> Vec<(u32, u32, String)> {
    let Some(id) = project.db().file_id(path) else {
        return Vec::new();
    };
    let analysis = project.db().analysis();
    let whole = rowan::TextRange::up_to(rowan::TextSize::new(u32::MAX));
    brink_ide::color::color_hints(analysis, project.db(), id, whole)
        .into_iter()
        .map(|hint| (hint.start.into(), hint.end.into(), hint.value))
        .collect()
}

pub(crate) fn answer(project: &mut LiveProject, kind: &QueryKind) -> QueryResult {
    match kind {
        QueryKind::FixesAt { path, offset } => match crate::fixes::fixes_at(project, path, *offset)
        {
            Some(found) => QueryResult::FixesAt(found),
            None => QueryResult::Unavailable,
        },
        QueryKind::FixOffers => QueryResult::FixOffers(crate::fixes::offers(project)),
        QueryKind::FixAll { scope } => match crate::fixes::fix_all(project, scope) {
            Some(report) => QueryResult::FixAll(report),
            None => QueryResult::Unavailable,
        },
        QueryKind::Refactors { path, offset } => {
            match crate::fixes::refactors(project, path, *offset) {
                Some(found) => QueryResult::Refactors(found),
                None => QueryResult::Unavailable,
            }
        }
        QueryKind::ResolveRefactor { path, data } => {
            QueryResult::ResolvedRefactor(crate::fixes::resolve_refactor(project, path, data))
        }
        QueryKind::Format { path } => QueryResult::Formatted(format(project, path)),
        // The worker loop answers these two before reaching here.
        // Answered in the worker loop, which holds the entry and the
        // file list; reaching here means something asked out of band.
        QueryKind::DocumentColors { path } => {
            QueryResult::DocumentColors(document_colors(project, path))
        }
        QueryKind::Extract {
            path,
            start,
            end,
            name,
            function,
        } => QueryResult::Structural(extract(project, path, *start, *end, name, *function)),
        QueryKind::Promote { path, knot, stitch } => {
            QueryResult::Structural(promote(project, path, knot, stitch))
        }
        QueryKind::Demote { path, knot, into } => {
            QueryResult::Structural(demote(project, path, knot, into.as_deref()))
        }
        QueryKind::MoveStitch {
            path,
            knot,
            stitch,
            dest,
        } => QueryResult::Structural(move_stitch(project, path, knot, stitch, dest)),
        QueryKind::Reorder {
            path,
            knot,
            stitch,
            up,
        } => QueryResult::Structural(reorder(project, path, knot, stitch.as_deref(), *up)),
        QueryKind::MoveFile { from, to } => QueryResult::Move(move_file(project, from, to)),
        QueryKind::MoveFolder { from, to } => QueryResult::Move(move_folder(project, from, to)),
        QueryKind::ConvertLine {
            path,
            offset,
            target,
        } => QueryResult::LineEdit(convert_line(project, path, *offset, *target)),
        QueryKind::Program => QueryResult::Program(Box::new(crate::program::report(project))),
        QueryKind::CompiledOutput => {
            QueryResult::CompiledOutput(Box::new(crate::compiled::output(project)))
        }
        QueryKind::Export(kind) => {
            QueryResult::Export(Box::new(crate::export::export(project, *kind)))
        }
        QueryKind::StoryGraph => QueryResult::StoryGraph(Box::new(crate::graph::report(project))),
        // The worker sends these to the prose thread. What comes here is for a
        // file the project doesn't have, or one with prose checking off.
        QueryKind::Prose { .. } => QueryResult::Prose(Vec::new()),
        QueryKind::Hover { path, offset } => QueryResult::Hover(hover(project, path, *offset)),
        QueryKind::SignatureHelp { path, offset } => {
            QueryResult::SignatureHelp(signature_help(project, path, *offset))
        }
        QueryKind::Completions { path, offset } => match completions(project, path, *offset) {
            Some(items) => QueryResult::Completions(items),
            None => QueryResult::Unavailable,
        },
        QueryKind::ArgumentValues { path, offset } => {
            match argument_values_at(project, path, *offset) {
                Some(items) => QueryResult::Completions(items),
                None => QueryResult::Unavailable,
            }
        }
        QueryKind::DocumentSymbols { path } => match symbols(project, path) {
            Some(found) => QueryResult::DocumentSymbols(found),
            None => QueryResult::Unavailable,
        },
        QueryKind::Scopes { path } => match scopes(project, path) {
            Some(found) => QueryResult::Scopes(found),
            None => QueryResult::Unavailable,
        },
        QueryKind::InlayHints { path } => match inlay_hints(project, path) {
            Some(found) => QueryResult::InlayHints(found),
            None => QueryResult::Unavailable,
        },
        QueryKind::PassageIndex => QueryResult::PassageIndex(passage_index(project)),
        QueryKind::GoToIndex => QueryResult::GoToIndex(go_to_index(project)),
        QueryKind::Passage { path } => QueryResult::Passage(passage(project, path)),
        QueryKind::Definition { path, offset } => match definition(project, path, *offset) {
            Some(found) => QueryResult::Definition(found),
            None => QueryResult::Unavailable,
        },
        QueryKind::References {
            path,
            offset,
            include_declaration,
        } => match references(project, path, *offset, *include_declaration) {
            Some(found) => QueryResult::References(found),
            None => QueryResult::Unavailable,
        },
        QueryKind::PrepareRename { path, offset } => match prepare_rename(project, path, *offset) {
            Some(found) => QueryResult::PrepareRename(found),
            None => QueryResult::Unavailable,
        },
        QueryKind::Rename {
            path,
            offset,
            new_name,
        } => match rename(project, path, *offset, new_name) {
            Some(plan) => QueryResult::Rename(plan),
            None => QueryResult::Unavailable,
        },
        QueryKind::FoldingRanges { path } => match folding_ranges(project, path) {
            Some(found) => QueryResult::FoldingRanges(found),
            None => QueryResult::Unavailable,
        },
    }
}

/// `path` laid out the standard way, with the project's `[project] indent`.
/// `None` for an unknown path, a file with syntax errors, or text the formatter
/// leaves alone.
fn format(project: &LiveProject, path: &str) -> Option<String> {
    let id = project.db().file_id(path)?;
    if project.is_read_only(path) {
        return None;
    }
    let source = project.db().source(id)?;
    let formatted = brink_ide::format(path, source, project.settings().indent()).ok()?;
    (formatted != source).then_some(formatted)
}

// ── Navigation ───────────────────────────────────────────────────────

/// A `FileId`'s path and the `(start, end)` of a range in it, as one
/// `Location`. `None` for the mounted stdlib or a retired file: neither is
/// somewhere the author can be taken.
fn location(
    project: &LiveProject,
    file: brink_ir::FileId,
    range: rowan::TextRange,
) -> Option<Location> {
    if project.db().is_library_file(file) {
        return None;
    }
    Some(Location {
        path: project.db().file_path(file)?.to_owned(),
        start: range.start().into(),
        end: range.end().into(),
    })
}

/// Outer `None`: the file is not in the session. Inner `None`: nothing
/// under the offset resolves — an ordinary answer, not an error.
fn definition(project: &LiveProject, path: &str, offset: u32) -> Option<Option<Location>> {
    let id = project.db().file_id(path)?;
    let analysis = project.db().analysis();
    let source = project.db().source(id)?;
    let offset = rowan::TextSize::from(clamp_offset(source, offset));
    let found = brink_ide::navigation::goto_definition(project.db(), analysis, id, offset);
    Some(found.and_then(|loc| location(project, loc.file, loc.range)))
}

fn references(
    project: &LiveProject,
    path: &str,
    offset: u32,
    include_declaration: bool,
) -> Option<Vec<Reference>> {
    let id = project.db().file_id(path)?;
    let analysis = project.db().analysis();
    let source = project.db().source(id)?;
    let offset = rowan::TextSize::from(clamp_offset(source, offset));
    let found = brink_ide::navigation::find_references_with_kinds(
        project.db(),
        analysis,
        id,
        offset,
        include_declaration,
    );
    let mut out: Vec<Reference> = found
        .into_iter()
        .filter_map(|r| {
            Some(Reference {
                location: location(project, r.file, r.range)?,
                kind: match r.kind {
                    brink_ide::navigation::ReferenceKind::Decl => ReferenceKind::Decl,
                    brink_ide::navigation::ReferenceKind::Call => ReferenceKind::Call,
                    brink_ide::navigation::ReferenceKind::Divert => ReferenceKind::Divert,
                    brink_ide::navigation::ReferenceKind::Read => ReferenceKind::Read,
                    brink_ide::navigation::ReferenceKind::Write => ReferenceKind::Write,
                },
            })
        })
        .collect();
    // File order then offset — the order a reader expects a list of places
    // to be in, and stable across analyses that changed nothing.
    out.sort_by(|a, b| {
        (&a.location.path, a.location.start).cmp(&(&b.location.path, b.location.start))
    });
    Some(out)
}

fn prepare_rename(project: &LiveProject, path: &str, offset: u32) -> Option<Option<(u32, u32)>> {
    let id = project.db().file_id(path)?;
    let analysis = project.db().analysis();
    let source = project.db().source(id)?;
    let offset = rowan::TextSize::from(clamp_offset(source, offset));
    Some(
        brink_ide::rename::prepare_rename(project.db(), analysis, id, offset)
            .map(|r| (r.start().into(), r.end().into())),
    )
}

/// The rename, gated. `brink_ide::rename::rename` computes every edit or
/// refuses outright (a missed correlation is a refusal, never a partial edit
/// set — #1539); `structural_result::gate` then overlays the edits and
/// re-analyzes without touching the session. Both halves are the same ones
/// `brink ide rename` and the web studio use, so there is exactly one rename
/// pipeline and one safety guarantee (ruled 2026-06-20).
fn rename(
    project: &LiveProject,
    path: &str,
    offset: u32,
    new_name: &str,
) -> Option<Option<RenamePlan>> {
    let id = project.db().file_id(path)?;
    let analysis = project.db().analysis();
    let source = project.db().source(id)?;
    let offset = rowan::TextSize::from(clamp_offset(source, offset));

    let Some(range) = brink_ide::rename::prepare_rename(project.db(), analysis, id, offset) else {
        return Some(None);
    };
    let old_name = source
        .get(usize::from(range.start())..usize::from(range.end()))
        .unwrap_or_default()
        .to_owned();
    let Some(result) = brink_ide::rename::rename(project.db(), analysis, id, offset, new_name)
    else {
        return Some(None);
    };

    let introduced = brink_ide::structural_result::gate(project.db(), &result.edits)
        .into_iter()
        .map(|d| Introduced {
            severity: d.severity,
            code: d.code.as_str().to_owned(),
            message: d.message,
            path: d.path,
            line: d.line,
            col: d.col,
        })
        .collect();

    let mut edits: Vec<TextEdit> = result
        .edits
        .iter()
        .filter_map(|e| {
            let at = location(project, e.file, e.range)?;
            Some(TextEdit {
                path: at.path,
                start: at.start,
                end: at.end,
                new_text: e.new_text.clone(),
            })
        })
        .collect();
    edits.sort_by(|a, b| (&a.path, a.start).cmp(&(&b.path, b.start)));

    Some(Some(RenamePlan {
        old_name,
        new_name: new_name.to_owned(),
        refused: changes_read_only(project, &edits),
        edits,
        introduced,
        external: result.external_binding.is_some(),
    }))
}

/// Why these edits can't be made, if one is in a file that the author can't
/// change. Making only the other ones would break the story.
fn changes_read_only(project: &LiveProject, edits: &[TextEdit]) -> Option<String> {
    let edit = edits.iter().find(|edit| project.is_read_only(&edit.path))?;
    let path = &edit.path;
    Some(format!(
        "This would also change {path}, which is read-only here."
    ))
}

/// Structural folds only (ruled #479, 2026-07-10): the machinery/narrative
/// run folds are opt-in view modes the native studio has not wired, and
/// offering them in the gutter is exactly the noise that ruling removed.
fn folding_ranges(project: &LiveProject, path: &str) -> Option<Vec<Fold>> {
    let id = project.db().file_id(path)?;
    let hir = project.db().hir(id)?;
    let source = project.db().source(id)?;
    let projection = project.db().projection(id)?;
    let mut ranges = brink_ide::folding::folding_ranges(hir, source, &projection);
    // `~ { … }` blocks and nested control bodies are a separate pass, as
    // brink-lsp's `folding_range` also does.
    ranges.extend(brink_ide::folding::block_folds(hir, source));
    let mut out: Vec<Fold> = ranges
        .into_iter()
        .filter(|r| r.end_line > r.start_line)
        .map(|r| Fold {
            start_line: r.start_line,
            end_line: r.end_line,
        })
        .collect();
    out.sort_by_key(|f| (f.start_line, f.end_line));
    out.dedup();
    Some(out)
}

/// The file's scopes, outermost first: the projection's knot, stitch and
/// choice containers, conditional and sequence constructs, and each of
/// their branches.
///
/// A branch container covers the branch's content, not its `- cond:`
/// line, so a branch is taken from the nearest line at or above its
/// content that opens with `-`, inside its construct — or from the
/// construct's own first line, for a first branch written on the brace
/// line (`{ x > 0:`).
pub(crate) fn scopes(project: &LiveProject, path: &str) -> Option<Vec<Scope>> {
    use brink_ide::hir_projection::SpanKind;
    let id = project.db().file_id(path)?;
    let projection = project.db().projection(id)?;
    let source = project.db().source(id)?;
    let line_start = |at: usize| {
        source[..at.min(source.len())]
            .rfind('\n')
            .map_or(0, |n| n + 1)
    };
    let constructs: Vec<(usize, usize)> = projection
        .spans
        .iter()
        .filter(|s| matches!(s.kind, SpanKind::Conditional | SpanKind::Sequence))
        .map(|s| (usize::from(s.range.start()), usize::from(s.range.end())))
        .collect();
    let branch_start = |content: usize| -> usize {
        // The innermost construct holding the branch.
        let Some(&(open, _)) = constructs
            .iter()
            .filter(|(start, end)| *start <= content && content < *end)
            .max_by_key(|(start, _)| *start)
        else {
            return line_start(content);
        };
        let mut line = line_start(content);
        loop {
            if line <= open {
                return line_start(open);
            }
            let text = source[line..].lines().next().unwrap_or_default();
            if text.trim_start().starts_with('-') {
                return line;
            }
            line = line_start(line - 1);
        }
    };
    let mut out: Vec<Scope> = projection
        .spans
        .iter()
        .filter_map(|span| {
            let (start, end) = (
                usize::from(span.range.start()),
                usize::from(span.range.end()),
            );
            let (kind, start) = match span.kind {
                // Containers only: a declaration's name is a span of the
                // same kind.
                SpanKind::Knot if span.handle.is_some() => (ScopeKind::Knot, start),
                SpanKind::Stitch if span.handle.is_some() => (ScopeKind::Stitch, start),
                SpanKind::Choice if span.handle.is_some() => (ScopeKind::Choice, start),
                SpanKind::Conditional => (ScopeKind::Conditional, start),
                SpanKind::Sequence => (ScopeKind::Sequence, start),
                SpanKind::ConditionalBranch | SpanKind::SequenceBranch => {
                    (ScopeKind::Branch, branch_start(start))
                }
                _ => return None,
            };
            Some(Scope {
                kind,
                start: u32::try_from(start).ok()?,
                end: u32::try_from(end).ok()?,
            })
        })
        .collect();
    out.sort_by_key(|s| (s.start, std::cmp::Reverse(s.end)));
    out.dedup();
    Some(out)
}

/// A HIR name's range as the plain byte range this boundary speaks in.
fn range_of(range: &brink_ir::TextRange) -> std::ops::Range<usize> {
    usize::from(range.start())..usize::from(range.end())
}

/// Every knot, function, stitch and label of the author's files, in file
/// order then kind and declaration order. Read off each file's symbol
/// manifest, which already names stitches and labels by their dotted
/// address. The mounted stdlib is not somewhere an author goes.
fn go_to_index(project: &LiveProject) -> Vec<GoToSymbol> {
    let mut files: Vec<(String, brink_db::FileId)> = project
        .db()
        .file_ids()
        .filter(|id| !project.db().is_library_file(*id))
        .filter_map(|id| Some((project.db().file_path(id)?.to_owned(), id)))
        .collect();
    files.sort();
    let mut out = Vec::new();
    for (file, id) in files {
        let (Some(manifest), Some(source)) = (project.db().manifest(id), project.db().source(id))
        else {
            continue;
        };
        let line_of = |at: usize| {
            let lines = source.get(..at).map_or(0, |b| b.matches('\n').count());
            u32::try_from(lines + 1).unwrap_or(u32::MAX)
        };
        let mut push = |kind: GoToKind, symbol: &brink_ir::symbols::DeclaredSymbol| {
            let span = range_of(&symbol.range);
            out.push(GoToSymbol {
                kind,
                qualified: symbol.name.clone(),
                file: file.clone(),
                line: line_of(span.start),
                span,
            });
        };
        for knot in &manifest.knots {
            let kind = if knot.detail.as_deref() == Some("function") {
                GoToKind::Function
            } else {
                GoToKind::Knot
            };
            push(kind, knot);
        }
        for stitch in &manifest.stitches {
            push(GoToKind::Stitch, stitch);
        }
        for label in &manifest.labels {
            push(GoToKind::Label, label);
        }
    }
    out
}

/// Every knot and stitch of the author's files, in file order then
/// declaration order — the mounted stdlib is not the author's to mark.
fn passage_index(project: &LiveProject) -> Vec<PassageSymbol> {
    let mut files: Vec<(String, brink_db::FileId)> = project
        .db()
        .file_ids()
        .filter(|id| !project.db().is_library_file(*id))
        .filter_map(|id| Some((project.db().file_path(id)?.to_owned(), id)))
        .collect();
    files.sort();
    let mut out = Vec::new();
    for (file, id) in files {
        let Some(hir) = project.db().hir(id) else {
            continue;
        };
        for knot in &hir.knots {
            out.push(PassageSymbol {
                path: knot.name.text.clone(),
                is_stitch: false,
                file: file.clone(),
                span: range_of(&knot.name.range),
            });
            for stitch in &knot.stitches {
                out.push(PassageSymbol {
                    path: format!("{}.{}", knot.name.text, stitch.name.text),
                    is_stitch: true,
                    file: file.clone(),
                    span: range_of(&stitch.name.range),
                });
            }
        }
    }
    out
}

/// The passage at `path`, found in whichever file declares it.
fn passage(project: &LiveProject, path: &str) -> Option<Vec<PassageLine>> {
    for id in project.db().file_ids() {
        if project.db().is_library_file(id) {
            continue;
        }
        let Some(hir) = project.db().hir(id) else {
            continue;
        };
        let source = project.db().source(id).unwrap_or("");
        let Some(contexts) = project.db().line_contexts(id) else {
            continue;
        };
        let Some(lines) = brink_ide::passage::passage_lines(hir, source, &contexts, path) else {
            continue;
        };
        let file = project.db().file_path(id).unwrap_or("").to_owned();
        return Some(
            lines
                .into_iter()
                .map(|l| PassageLine {
                    text: l.text,
                    tags: l.tags,
                    line: l.line,
                    origin: l.origin,
                    file: file.clone(),
                })
                .collect(),
        );
    }
    None
}

fn inlay_hints(project: &LiveProject, path: &str) -> Option<Vec<InlayHint>> {
    let id = project.db().file_id(path)?;
    let analysis = project.db().analysis();
    let source = project.db().source(id)?;
    let whole = rowan::TextRange::new(
        rowan::TextSize::from(0),
        rowan::TextSize::from(u32::try_from(source.len()).unwrap_or(u32::MAX)),
    );
    let hints = brink_ide::inlay_hints::inlay_hints(analysis, project.db(), id, whole, None);
    Some(
        hints
            .into_iter()
            .map(|h| {
                let value_chip = matches!(h.kind, brink_ide::inlay_hints::InlayHintKind::Value);
                InlayHint {
                    offset: u32::from(h.offset),
                    label: if value_chip {
                        // brink-ide decorates it as ` ⟨label⟩` for a text
                        // inlay; a chip draws its own frame.
                        h.label
                            .trim()
                            .trim_start_matches('\u{27e8}')
                            .trim_end_matches('\u{27e9}')
                            .to_owned()
                    } else if h.padding_right {
                        format!("{} ", h.label)
                    } else {
                        h.label
                    },
                    value_chip,
                }
            })
            .collect(),
    )
}

/// `offset` pulled inside `source`: at most its length, and never inside a
/// multi-byte character.
pub(crate) fn clamp_offset(source: &str, offset: u32) -> u32 {
    let mut at = usize::try_from(offset)
        .unwrap_or(usize::MAX)
        .min(source.len());
    while at > 0 && !source.is_char_boundary(at) {
        at -= 1;
    }
    u32::try_from(at).unwrap_or(u32::MAX)
}

fn signature_help(project: &LiveProject, path: &str, offset: u32) -> Option<Signature> {
    let id = project.db().file_id(path)?;
    let analysis = project.db().analysis();
    let source = project.db().source(id)?;
    let offset = clamp_offset(source, offset);
    let info = brink_ide::signature::signature_help_with_builtins(
        analysis,
        source,
        offset as usize,
        project.db().rules(id)?,
    )?;
    Some(Signature {
        label: info.label,
        documentation: info.documentation,
        parameters: info.parameters.into_iter().map(|p| p.label).collect(),
        active: info.active_parameter,
    })
}

fn hover(project: &LiveProject, path: &str, offset: u32) -> Option<HoverInfo> {
    let id = project.db().file_id(path)?;
    let analysis = project.db().analysis();
    let source = project.db().source(id)?;
    let offset = clamp_offset(source, offset);
    let info = brink_ide::hover::hover(
        analysis,
        project.db(),
        id,
        source,
        offset.into(),
        &project.db().file_metadata(),
    )?;
    let links = info
        .links
        .iter()
        .map(|link| {
            let path = project.db().file_path(link.file)?.to_owned();
            Some(HoverTarget {
                path,
                start: link.range.start().into(),
                end: link.range.end().into(),
            })
        })
        .collect();
    Some(HoverInfo {
        markdown: info.content,
        range: info.range.map(|r| (r.start().into(), r.end().into())),
        links,
    })
}

fn completions(project: &LiveProject, path: &str, offset: u32) -> Option<Vec<Completion>> {
    use brink_ide::{
        CompletionContext, completion_position, include_path_completions, ref_arg_root_prefix,
        stdlib_completions, visible_symbols,
    };

    let id = project.db().file_id(path)?;
    let analysis = project.db().analysis();
    let source = project.db().source(id)?;
    let offset = clamp_offset(source, offset) as usize;

    let (ctx, scope) = completion_position(project.db(), id, offset)?;
    // An `INCLUDE` path completes the files it can name, each replacing the
    // whole path typed so far (#3731).
    if let CompletionContext::IncludePath { start } = ctx {
        let files = project
            .db()
            .file_ids()
            .filter(|&file| !project.db().is_library_file(file))
            .filter_map(|file| project.db().file_path(file));
        let main = project.db().main_path(id).unwrap_or(path);
        let range =
            u32::try_from(start).unwrap_or(u32::MAX)..u32::try_from(offset).unwrap_or(u32::MAX);
        return Some(
            include_path_completions(path, main, source, start, offset, files)
                .into_iter()
                .map(|file| Completion {
                    label: file.clone(),
                    kind: CompletionKind::File,
                    detail: None,
                    replace: Some((file, range.clone())),
                    extra_edits: Vec::new(),
                })
                .collect(),
        );
    }
    let ref_root = ref_arg_root_prefix(source, offset);
    let mut items = Vec::new();

    // An argument with values in the host manifest offers them first: the
    // label shown, the literal written over what was typed of it. A value
    // literal is never a legal `ref` root.
    if matches!(ctx, CompletionContext::FunctionArgs) && ref_root.is_none() {
        items.extend(argument_values(analysis, source, offset, true));
    }
    // Punctuation and spaces open the menu only for argument values (`(`,
    // `,`, `"` and a space are triggers for exactly that) and for an
    // `INCLUDE` path (answered above; `/` is a trigger for that alone);
    // everything else waits for an identifier character, as it always did.
    if source[..offset]
        .chars()
        .next_back()
        .is_some_and(|c| matches!(c, '(' | ',' | '"' | '/') || c.is_whitespace())
    {
        return Some(items);
    }

    // The kit's menu shows items in the order given and narrows nothing, so
    // the list is narrowed and ranked here: by how well each matches what
    // is typed, then by how near its file is, then by name.
    let typed = brink_ide::typed_word(source, offset);
    let reachable = project.db().reachable_from(id);
    let main = project.db().main_path(id).unwrap_or(path);
    let near = |file| {
        if file == id {
            0
        } else if reachable.contains(&file) {
            1
        } else {
            2
        }
    };
    // A symbol declared in a file this one does not reach: that file, and
    // its path in an `INCLUDE`. A parameter or temp is never imported.
    let from = |info: &brink_ir::SymbolInfo| {
        (near(info.file) == 2 && !matches!(info.kind, SymbolKind::Param | SymbolKind::Temp))
            .then(|| project.db().file_path(info.file))
            .flatten()
            .map(|target| (info.file, brink_db::compute_relative_path(main, target)))
    };
    let mut ranked: Vec<Ranked> = Vec::new();

    // A dotted path is exhaustive: only that knot's members can complete,
    // so this returns rather than falling through to the general sweep.
    if let CompletionContext::DottedPath { ref knot } = ctx {
        let prefix = format!("{knot}.");
        for (name, ids) in &analysis.index.by_name {
            let Some(suffix) = name.strip_prefix(&*prefix) else {
                continue;
            };
            for def_id in ids {
                if let Some(info) = analysis.index.symbols.get(def_id) {
                    let kind = CompletionKind::Symbol(info.kind);
                    let candidate = (near(info.file), from(info));
                    offer(&mut ranked, typed, suffix, kind, candidate);
                }
            }
        }
        items.extend(best(project, path, ranked));
        return Some(items);
    }

    let native = project.db().is_native(id);
    for info in visible_symbols(&analysis.index, &ctx, &scope) {
        // `.ink` and `.brink` files can't use each other (#3864).
        if project.db().is_native(info.file) != native {
            continue;
        }
        // A `ref` argument can only take a variable, so nothing else is a
        // legal completion there however visible it is.
        if ref_root.is_some() && info.kind != SymbolKind::Variable {
            continue;
        }
        let kind = CompletionKind::Symbol(info.kind);
        let candidate = (near(info.file), from(info));
        offer(&mut ranked, typed, &info.name, kind, candidate);
    }
    for f in stdlib_completions(&ctx, project.db().rules(id)?) {
        offer(
            &mut ranked,
            typed,
            f.name,
            CompletionKind::StdlibFunction,
            (1, None),
        );
    }
    if matches!(
        ctx,
        CompletionContext::Divert | CompletionContext::InlineExpr
    ) {
        for label in ["DONE", "END"] {
            offer(
                &mut ranked,
                typed,
                label,
                CompletionKind::Builtin,
                (0, None),
            );
        }
    }
    items.extend(best(project, path, ranked));
    Some(items)
}

/// Most completions offered at once. A 1,000-file project holds thousands
/// of knots; past this many, typing another letter is quicker than reading.
const COMPLETION_CAP: usize = 200;

/// For a symbol in a file this one does not reach: that file, and its path
/// relative to this one.
type From = Option<(brink_ir::FileId, String)>;

/// A candidate with what it is sorted by: its match (`brink_ide::match_rank`),
/// how near its file is (`0` this one, `1` one it includes, `2` any other),
/// and for a file out of reach, which one (a nearer declaration wins).
struct Ranked {
    rank: u8,
    near: u8,
    from: From,
    item: Completion,
}

/// Offer `label` if it matches `typed`. `candidate` is how near its file is,
/// and which file when it is out of reach.
fn offer(
    ranked: &mut Vec<Ranked>,
    typed: &str,
    label: &str,
    kind: CompletionKind,
    (near, from): (u8, From),
) {
    if let Some(rank) = brink_ide::match_rank(typed, label) {
        ranked.push(Ranked {
            rank,
            near,
            from,
            item: Completion {
                label: label.to_owned(),
                kind,
                detail: None,
                replace: None,
                extra_edits: Vec::new(),
            },
        });
    }
}

/// The candidates in the order the menu shows them: best match, nearest
/// file, shortest name, then by name. One row per name and kind (the
/// nearest declaration's), at most [`COMPLETION_CAP`] of them.
///
/// A symbol from a file `path` does not reach says where it is from, and
/// carries the `INCLUDE` that accepting it adds (decision log 2026-12-04,
/// "GPUI completion marks a symbol it cannot reach and adds the INCLUDE";
/// the web's auto-import, #312 F).
fn best(project: &LiveProject, path: &str, mut ranked: Vec<Ranked>) -> Vec<Completion> {
    let distance = |from: &From| {
        from.as_ref().map(|(_, rel)| {
            (
                rel.split('/').filter(|part| *part == "..").count(),
                rel.split('/').count(),
                rel.clone(),
            )
        })
    };
    ranked.sort_by(|a, b| {
        (
            a.rank,
            a.near,
            a.item.label.len(),
            &a.item.label,
            distance(&a.from),
        )
            .cmp(&(
                b.rank,
                b.near,
                b.item.label.len(),
                &b.item.label,
                distance(&b.from),
            ))
    });
    let mut items: Vec<Completion> = Vec::new();
    for Ranked { mut item, from, .. } in ranked {
        if items
            .iter()
            .any(|seen| seen.label == item.label && seen.kind == item.kind)
        {
            continue;
        }
        if let Some((file, _)) = from
            && let Some(target) = project.db().file_path(file)
        {
            item.detail = Some(format!("from {target}"));
            if let Ok(brink_ide::auto_import::AutoImport {
                edit: Some(edit), ..
            }) = brink_ide::auto_import::ensure_include(project.db(), path, target)
            {
                item.extra_edits = vec![(edit.insert, edit.from..edit.to)];
            }
        }
        items.push(item);
        if items.len() == COMPLETION_CAP {
            break;
        }
    }
    items
}

/// The host manifest's values for the argument at `offset`, narrowed to
/// what has been typed of one (its label or its literal, case aside), each
/// replacing that typed part.
fn argument_values(
    analysis: &brink_analyzer::AnalysisResult,
    source: &str,
    offset: usize,
    narrow: bool,
) -> Vec<Completion> {
    let start = source[..offset]
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_alphanumeric() || matches!(c, '_' | '-' | '"'))
        .last()
        .map_or(offset, |(i, _)| i);
    // The whole literal the caret is in is replaced — `"thea|ter"` included
    // — while only the part before the caret narrows the list.
    let end = offset
        + source[offset..]
            .char_indices()
            .take_while(|(_, c)| c.is_alphanumeric() || matches!(c, '_' | '-' | '"'))
            .last()
            .map_or(0, |(i, c)| i + c.len_utf8());
    let typed = source[start..offset].trim_start_matches('"').to_lowercase();
    let range = u32::try_from(start).unwrap_or(u32::MAX)..u32::try_from(end).unwrap_or(u32::MAX);
    brink_ide::signature::argument_value_completions(analysis, source, offset, None)
        .into_iter()
        .filter(|v| {
            !narrow
                || v.label.to_lowercase().starts_with(&typed)
                || v.value.trim_matches('"').to_lowercase().starts_with(&typed)
        })
        .map(|v| Completion {
            label: v.label,
            kind: CompletionKind::Value,
            detail: v.detail,
            replace: Some((v.value, range.clone())),
            extra_edits: Vec::new(),
        })
        .collect()
}

/// Every value for the literal argument ending at `offset` — a value
/// chip's picker. The whole literal is what a pick replaces.
fn argument_values_at(project: &LiveProject, path: &str, offset: u32) -> Option<Vec<Completion>> {
    let id = project.db().file_id(path)?;
    let analysis = project.db().analysis();
    let source = project.db().source(id)?;
    let offset = clamp_offset(source, offset) as usize;
    Some(argument_values(analysis, source, offset, false))
}

/// Lift the selected lines into a new knot or function.
fn extract(
    project: &LiveProject,
    path: &str,
    start: u32,
    end: u32,
    name: &str,
    function: bool,
) -> StructuralOutcome {
    let Some(file) = OpenFile::at(project, path) else {
        return StructuralOutcome::Refused(format!("{path} is not in this project."));
    };
    let (start, end) = (start as usize, end as usize);
    let result = if function {
        brink_ide::extract::extract_to_function(file, start, end, name)
    } else {
        brink_ide::extract::extract_to_knot(file, start, end, name)
    };
    let what = if function { "function" } else { "knot" };
    match result {
        // Extraction gates ITSELF (`extract::gated`), so `plan` finds the
        // introduced list already filled and its own gate re-runs over the
        // same source — same answer, one extra analysis. Cheap enough at
        // author speed, and it keeps one packaging path.
        Ok(result) => plan(
            project,
            path,
            format!("Extracted `{name}` as a {what}"),
            result,
        ),
        Err(e) => StructuralOutcome::Refused(format!("Can't extract: {e}.")),
    }
}

/// Lift `stitch` out of `knot` and make it a knot of its own.
fn promote(project: &LiveProject, path: &str, knot: &str, stitch: &str) -> StructuralOutcome {
    let Some(file) = OpenFile::at(project, path) else {
        return StructuralOutcome::Refused(format!("{path} is not in this project."));
    };
    match brink_ide::structural_move::promote_stitch_to_knot(file, knot, stitch) {
        Ok(result) => plan(
            project,
            path,
            format!("Promoted `{stitch}` to a knot"),
            result,
        ),
        Err(e) => StructuralOutcome::Refused(e.to_string()),
    }
}

/// Fold `knot` into `into`, or the knot above it — resolved here.
fn demote(project: &LiveProject, path: &str, knot: &str, into: Option<&str>) -> StructuralOutcome {
    let Some(file) = OpenFile::at(project, path) else {
        return StructuralOutcome::Refused(format!("{path} is not in this project."));
    };
    let Some(dest) = into
        .map(str::to_owned)
        .or_else(|| brink_ide::structural_move::preceding_knot(file, knot))
    else {
        return StructuralOutcome::Refused(format!(
            "`{knot}` is the first knot in {path} — there is nothing above it to demote into."
        ));
    };
    match brink_ide::structural_move::demote_knot_to_stitch(file, knot, &dest) {
        Ok(result) => plan(
            project,
            path,
            format!("Demoted `{knot}` into `{dest}`"),
            result,
        ),
        Err(e) => StructuralOutcome::Refused(e.to_string()),
    }
}

/// The IDE's edits as the studio's: paths rather than file ids.
fn text_edits(project: &LiveProject, edits: &[brink_ide::file_edit::FileEdit]) -> Vec<TextEdit> {
    edits
        .iter()
        .filter_map(|e| {
            Some(TextEdit {
                path: project.db().file_path(e.file)?.to_owned(),
                start: e.range.start().into(),
                end: e.range.end().into(),
                new_text: e.new_text.clone(),
            })
        })
        .collect()
}

fn introduced(found: Vec<brink_ide::structural_result::IntroducedDiagnostic>) -> Vec<Introduced> {
    found
        .into_iter()
        .map(|d| Introduced {
            severity: d.severity,
            code: d.code.as_str().to_owned(),
            message: d.message,
            path: d.path,
            line: d.line,
            col: d.col,
        })
        .collect()
}

/// Move one file: `brink_ide::file_rename`, which rewrites the inbound
/// `INCLUDE`s and the file's own relative ones, and gates the result.
fn move_file(project: &LiveProject, from: &str, to: &str) -> MoveOutcome {
    match brink_ide::file_rename::rename_file(project.db(), from, to) {
        Ok(result) => {
            let Some(text) = result.new_source else {
                return MoveOutcome::Refused(format!("{from} could not be read"));
            };
            let edits = text_edits(project, &result.cross_file_edits);
            if let Some(refused) = changes_read_only(project, &edits) {
                return MoveOutcome::Refused(refused);
            }
            MoveOutcome::Plan(Box::new(MovePlan {
                summary: format!("Moved {from} to {to}"),
                moved: vec![MovedFile {
                    from: from.to_owned(),
                    to: to.to_owned(),
                    text,
                }],
                edits,
                introduced: introduced(result.introduced),
            }))
        }
        Err(e) => MoveOutcome::Refused(e.to_string()),
    }
}

/// Move a folder: `brink_ide::dir_rename`, every rewrite computed against
/// one pre-move snapshot so sibling `INCLUDE`s stay consistent.
fn move_folder(project: &LiveProject, from: &str, to: &str) -> MoveOutcome {
    match brink_ide::dir_rename::rename_dir(project.db(), from, to) {
        Ok(result) => {
            let from = from.trim_end_matches('/');
            let to = to.trim_end_matches('/');
            let edits = text_edits(project, &result.cross_file_edits);
            if let Some(refused) = changes_read_only(project, &edits) {
                return MoveOutcome::Refused(refused);
            }
            MoveOutcome::Plan(Box::new(MovePlan {
                summary: format!("Moved {from}/ to {to}/"),
                moved: result
                    .moved_files
                    .into_iter()
                    .map(|m| MovedFile {
                        from: m.old_path,
                        to: m.new_path,
                        text: m.new_source,
                    })
                    .collect(),
                edits,
                introduced: introduced(result.introduced),
            }))
        }
        Err(e) => MoveOutcome::Refused(e.to_string()),
    }
}

/// Move `knot.stitch` into `dest`, its references rewritten.
fn move_stitch(
    project: &LiveProject,
    path: &str,
    knot: &str,
    stitch: &str,
    dest: &str,
) -> StructuralOutcome {
    let Some(file) = OpenFile::at(project, path) else {
        return StructuralOutcome::Refused(format!("{path} is not in this project."));
    };
    match brink_ide::structural_move::move_stitch(file, knot, stitch, dest) {
        Ok(result) => plan(
            project,
            path,
            format!("Moved `{stitch}` into `{dest}`"),
            result,
        ),
        Err(e) => StructuralOutcome::Refused(e.to_string()),
    }
}

/// Move a knot, or one of its stitches, one place up or down. A reorder
/// changes no qualified name, so nothing else moves with it.
fn reorder(
    project: &LiveProject,
    path: &str,
    knot: &str,
    stitch: Option<&str>,
    up: bool,
) -> StructuralOutcome {
    use brink_ide::structural_move::{Direction, reorder_knot, reorder_stitch};
    let Some(file) = OpenFile::at(project, path) else {
        return StructuralOutcome::Refused(format!("{path} is not in this project."));
    };
    let direction = if up { Direction::Up } else { Direction::Down };
    let moved = match stitch {
        Some(stitch) => reorder_stitch(file, knot, stitch, direction),
        None => reorder_knot(file, knot, direction),
    };
    let what = stitch.unwrap_or(knot);
    match moved {
        Ok(new_source) => plan(
            project,
            path,
            format!("Moved `{what}` {}", if up { "up" } else { "down" }),
            brink_ide::structural_result::StructuralResult::safe_source(new_source),
        ),
        Err(e) => StructuralOutcome::Refused(e.to_string()),
    }
}

/// Run the safe-by-default gate over a structural result and package it.
fn plan(
    project: &LiveProject,
    path: &str,
    summary: String,
    result: brink_ide::structural_result::StructuralResult,
) -> StructuralOutcome {
    let Some(new_source) = result.new_source else {
        return StructuralOutcome::Refused("that move produced no text".to_owned());
    };
    let edits = text_edits(project, &result.cross_file_edits);
    if let Some(refused) = changes_read_only(project, &edits) {
        return StructuralOutcome::Refused(refused);
    }
    // The op does NOT gate itself — `move_result` returns `safe: true`
    // with nothing introduced, because the gate needs the session and the
    // op has only the text. So it is run here, on the whole-source shape
    // (`gate_with_source`), which is what a structural move produces.
    let introduced = brink_ide::structural_result::gate_with_source(
        project.db(),
        path,
        &new_source,
        &result.cross_file_edits,
    )
    .into_iter()
    .map(|d| Introduced {
        severity: d.severity,
        code: d.code.as_str().to_owned(),
        message: d.message,
        path: d.path,
        line: d.line,
        col: d.col,
    })
    .collect();
    StructuralOutcome::Plan(Box::new(StructuralPlan {
        summary,
        path: path.to_owned(),
        new_source,
        edits,
        introduced,
    }))
}

/// One line's conversion, as a text edit. `None` for a line that cannot
/// be converted (a knot header, an `INCLUDE`) or is already the target.
fn convert_line(
    project: &LiveProject,
    path: &str,
    offset: u32,
    target: ConvertTarget,
) -> Option<LineEdit> {
    let file = OpenFile::at(project, path)?;
    let target = match target {
        ConvertTarget::Narrative => brink_ide::line_convert::ConvertTarget::Narrative,
        ConvertTarget::Choice { sticky } => {
            brink_ide::line_convert::ConvertTarget::Choice { sticky }
        }
        ConvertTarget::Gather => brink_ide::line_convert::ConvertTarget::Gather,
        ConvertTarget::ChoiceBody => brink_ide::line_convert::ConvertTarget::ChoiceBody,
    };
    let edit = brink_ide::line_convert::convert_element(file, offset, target)?;
    Some(LineEdit {
        from: edit.from,
        to: edit.to,
        insert: edit.insert,
    })
}

fn symbols(project: &LiveProject, path: &str) -> Option<Vec<Symbol>> {
    let id = project.db().file_id(path)?;
    let hir = project.db().hir(id)?;
    let manifest = project.db().manifest(id)?;
    let source = project.db().source(id)?;
    Some(
        brink_ide::document::document_symbols(hir, manifest, source)
            .iter()
            .map(|symbol| convert(symbol, source))
            .collect(),
    )
}

fn convert(symbol: &brink_ide::document::DocumentSymbol, source: &str) -> Symbol {
    let value = matches!(
        symbol.kind,
        SymbolKind::Variable | SymbolKind::Constant | SymbolKind::List
    )
    .then(|| initial_value(source, symbol.range.end().into()))
    .flatten();
    Symbol {
        name: symbol.name.clone(),
        kind: symbol.kind,
        start: symbol.range.start().into(),
        full_start: symbol.full_range.start().into(),
        full_end: symbol.full_range.end().into(),
        is_function: symbol
            .detail
            .as_deref()
            .is_some_and(|d| d.contains("function")),
        value,
        children: symbol
            .children
            .iter()
            .map(|child| convert(child, source))
            .collect(),
    }
}

/// What follows a global's name up to the end of its line: `= 5` →
/// `5`. For display only — the outline shows what the author wrote, not
/// an evaluated value — so a trailing comment is dropped and nothing is
/// parsed.
fn initial_value(source: &str, name_end: usize) -> Option<String> {
    let rest = source.get(name_end..)?;
    let line = rest.split('\n').next()?;
    let line = line.split("//").next()?;
    let (_, value) = line.split_once('=')?;
    let value = value.trim().trim_end_matches(';').trim();
    (!value.is_empty()).then(|| value.to_owned())
}

#[cfg(test)]
mod tests {
    use brink_db::{Change, LiveProject};
    use brink_environment::{ManifestSource, OptionOverrides};
    use brink_ir::host_manifest::HostManifest;

    use crate::story::tests::write;

    fn set_host_manifest(project: &mut LiveProject, manifest: HostManifest) {
        project.apply([Change::Overrides(OptionOverrides {
            host_manifest: ManifestSource::Registered(manifest),
            ..OptionOverrides::default()
        })]);
    }

    use super::{ScopeKind, clamp_offset, document_colors, scopes};

    /// The scopes the pinned lines pin: each block by the line it opens on,
    /// nested as the source nests them.
    #[test]
    fn a_files_scopes_are_its_knots_stitches_choices_and_conditionals() {
        let source = "=== start ===\n\
                      = second\n\
                      * [Run]\n    \
                      Fast.\n    \
                      {\n    \
                      - here:\n        \
                      Near.\n        \
                      Nearer.\n    \
                      - else:\n        \
                      Far.\n    \
                      }\n    \
                      -> DONE\n\
                      * [Wait] -> DONE\n";
        let mut project = LiveProject::new();
        write(&mut project, "main.ink", source);
        let found = scopes(&project, "main.ink").expect("the file is known");
        let opening = |kind: ScopeKind| -> Vec<&str> {
            found
                .iter()
                .filter(|s| s.kind == kind)
                .map(|s| {
                    let at = s.start as usize;
                    let line = source[..at].rfind('\n').map_or(0, |n| n + 1);
                    source[line..].lines().next().unwrap_or_default().trim()
                })
                .collect()
        };
        assert_eq!(opening(ScopeKind::Knot), ["=== start ==="]);
        assert_eq!(opening(ScopeKind::Stitch), ["= second"]);
        assert!(opening(ScopeKind::Choice).contains(&"* [Run]"), "{found:?}");
        assert_eq!(opening(ScopeKind::Conditional), ["{"]);
        // Each branch from its own `- …` line, not its first line of text.
        assert_eq!(opening(ScopeKind::Branch), ["- here:", "- else:"]);
        // Outermost first.
        assert!(found.windows(2).all(|w| w[0].start <= w[1].start));
    }

    /// Whether a colour swatch can appear at all in this studio, and where
    /// from. The answer decides whether the provider is dead plumbing.
    #[test]
    fn a_colour_swatch_needs_a_host_manifest_to_declare_the_type() {
        let mut project = LiveProject::new();
        write(
            &mut project,
            "main.ink",
            "EXTERNAL tint(c)\n=== start ===\n~ tint(\"#ff0000\")\n-> DONE\n",
        );
        // With no manifest, nothing says `c` is a colour — so there is no
        // swatch to draw, however the literal is written.
        assert!(document_colors(&project, "main.ink").is_empty());

        // With one, the same call site carries a swatch. This is the whole
        // dependency: colours come from a HOST's vocabulary, and the
        // studio has no way to register one yet (`docs/studio-shell-spec.md`
        // §8) — the provider is ready for the day it does.
        set_host_manifest(
            &mut project,
            brink_ir::host_manifest::HostManifest {
                externals: vec![brink_ir::host_manifest::ManifestExternal {
                    name: "tint".to_owned(),
                    params: vec![brink_ir::host_manifest::ManifestParam {
                        name: "c".to_owned(),
                        ty: brink_ir::host_manifest::TypeRef("hex_color".to_owned()),
                    }],
                    returns: brink_ir::host_manifest::TypeRef::default(),
                    kind: brink_ir::host_manifest::ExternalKind::default(),
                    doc: None,
                    widgets: Vec::new(),
                    path: Vec::new(),
                }],
                types: vec![brink_ir::host_manifest::SemanticTypeDef {
                    name: "hex_color".to_owned(),
                    base: brink_ir::host_manifest::BaseType::String,
                    constraint: None,
                    values: None,
                    widget: Some(brink_ir::host_manifest::WidgetDecl {
                        kind: "color".to_owned(),
                    }),
                }],
                ..Default::default()
            },
        );
        let colours = document_colors(&project, "main.ink");
        assert_eq!(
            colours.len(),
            1,
            "the literal carries a swatch: {colours:?}"
        );
        assert_eq!(colours[0].2, "#ff0000");

        // A call in a `fn` is only a call when the file is read as `.brink`.
        write(
            &mut project,
            "code.brink",
            "extern tint(c)\nfn go() {\n  tint(\"#00ff00\");\n}\n",
        );
        let colours = document_colors(&project, "code.brink");
        assert_eq!(colours.len(), 1, "{colours:?}");
        assert_eq!(colours[0].2, "#00ff00");
    }

    /// An argument whose type has values in the host manifest completes
    /// them: label shown, literal written over what was typed. `(`, `,` and
    /// a space open the menu only there — in prose they offer nothing.
    #[test]
    fn an_argument_completes_the_host_manifests_values() {
        use super::{CompletionKind, completions};
        use brink_ir::host_manifest as m;

        let mut project = LiveProject::new();
        set_host_manifest(
            &mut project,
            m::HostManifest {
                externals: vec![m::ManifestExternal {
                    name: "set_switch".to_owned(),
                    params: vec![m::ManifestParam {
                        name: "id".to_owned(),
                        ty: m::TypeRef("switch_id".to_owned()),
                    }],
                    returns: m::TypeRef::default(),
                    kind: m::ExternalKind::default(),
                    doc: None,
                    widgets: Vec::new(),
                    path: Vec::new(),
                }],
                types: vec![m::SemanticTypeDef {
                    name: "switch_id".to_owned(),
                    base: m::BaseType::Int,
                    constraint: None,
                    values: Some(m::ValueSource::Static {
                        items: vec![
                            m::ValueItem {
                                value: "5".to_owned(),
                                label: "HarborGate".to_owned(),
                                detail: Some("Switch #5".to_owned()),
                            },
                            m::ValueItem {
                                value: "9".to_owned(),
                                label: "Vault".to_owned(),
                                detail: None,
                            },
                        ],
                    }),
                    widget: None,
                }],
                ..Default::default()
            },
        );
        // `|` marks the cursor and is not part of the source.
        let complete = |project: &mut LiveProject, marked: &str| {
            let offset = u32::try_from(marked.find('|').expect("a cursor")).expect("small");
            write(project, "main.ink", &marked.replace('|', ""));
            completions(project, "main.ink", offset).expect("an answer")
        };
        let head = "EXTERNAL set_switch(id)\n=== start ===\nThe gate, the vault.\n";

        // Straight after `(`: only the values.
        let items = complete(&mut project, &format!("{head}~ set_switch(|)\n-> DONE\n"));
        let labels: Vec<&str> = items.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["HarborGate", "Vault"], "values alone after `(`");
        assert_eq!(items[0].kind, CompletionKind::Value);
        assert_eq!(items[0].detail.as_deref(), Some("Switch #5"));
        // As typed: the `(` not yet closed.
        let items = complete(&mut project, &format!("{head}~ set_switch(|\n-> DONE\n"));
        assert_eq!(items.len(), 2, "an unclosed `(` too: {items:?}");

        // Part of a label typed: narrowed, and the literal replaces it.
        let source = format!("{head}~ set_switch(Har|)\n-> DONE\n");
        let items = complete(&mut project, &source);
        let value = items
            .iter()
            .find(|c| c.kind == CompletionKind::Value)
            .expect("a value");
        assert_eq!(value.label, "HarborGate");
        assert!(
            items
                .iter()
                .filter(|c| c.kind == CompletionKind::Value)
                .count()
                == 1,
            "`Vault` does not start with `Har`"
        );
        let (literal, range) = value.replace.clone().expect("a replacement");
        assert_eq!(literal, "5");
        let at = u32::try_from(source.find("Har|").expect("typed")).expect("small");
        assert_eq!(range, at..at + 3, "over the typed `Har`");

        // Inside a literal already written: all of it is replaced.
        let source = format!("{head}~ set_switch(Har|bor)\n-> DONE\n");
        let items = complete(&mut project, &source);
        let (_, range) = items[0].replace.clone().expect("a replacement");
        let at = u32::try_from(source.find("Har|").expect("typed")).expect("small");
        assert_eq!(range, at..at + 6, "over `Harbor`, not just `Har`");

        // A comma or a space in prose: nothing.
        let items = complete(&mut project, "=== start ===\nThe gate, |the vault.\n");
        assert!(items.is_empty(), "prose offers nothing: {items:?}");
    }

    #[test]
    fn a_selection_extracts_into_a_knot_and_leaves_a_tunnel_call_behind() {
        use super::{StructuralOutcome, extract};
        let source = "=== shore ===\nThe tide.\nGulls argued.\n-> DONE\n";
        let mut project = LiveProject::new();
        write(&mut project, "main.ink", source);
        // `Gulls argued.` — offsets inside the line; the op snaps to whole
        // lines itself, which is what makes a partial selection usable.
        let start = source.find("Gulls").expect("the line") as u32;
        let end = start + 5;
        let StructuralOutcome::Plan(plan) =
            extract(&project, "main.ink", start, end, "gulls", false)
        else {
            panic!("extract refused");
        };
        assert!(
            plan.new_source.contains("=== gulls ==="),
            "{}",
            plan.new_source
        );
        assert!(
            plan.new_source.contains("-> gulls ->"),
            "{}",
            plan.new_source
        );
        assert_eq!(plan.summary, "Extracted `gulls` as a knot");

        // A selection that crosses a knot header is refused rather than
        // relocating the declaration.
        let StructuralOutcome::Refused(_) = extract(&project, "main.ink", 0, end, "x", false)
        else {
            panic!("crossing a header must refuse");
        };
    }

    #[test]
    fn a_selection_in_a_native_file_extracts_into_a_flow_or_a_function() {
        use super::{StructuralOutcome, extract};
        let source = "flow main() {\n  The tide.\n  Gulls argued.\n  -> END\n}\n";
        let mut project = LiveProject::new();
        write(&mut project, "main.brink", source);
        let start = source.find("Gulls").expect("the line") as u32;
        for (function, call, declaration) in [
            (false, "  -> gulls ->\n", "flow gulls() {\n"),
            (true, "  {gulls()}\n", "fn gulls() >{\n"),
        ] {
            let StructuralOutcome::Plan(plan) =
                extract(&project, "main.brink", start, start + 5, "gulls", function)
            else {
                panic!("extract refused");
            };
            assert!(plan.new_source.contains(call), "{}", plan.new_source);
            assert!(plan.new_source.contains(declaration), "{}", plan.new_source);
        }

        // A refusal says why in words.
        let StructuralOutcome::Refused(why) = extract(&project, "main.brink", 0, start, "x", false)
        else {
            panic!("crossing a header must refuse");
        };
        assert_eq!(why, "Can't extract: selection cuts through a block.");
    }

    #[test]
    fn a_stitch_promotes_to_a_knot_and_a_knot_demotes_into_the_one_above_it() {
        use super::{StructuralOutcome, demote, promote};
        let source = "=== shore ===\nThe tide.\n= linger\nGulls.\n\n\
                      === lighthouse ===\nThe door.\n-> DONE\n";
        let mut project = LiveProject::new();
        write(&mut project, "main.ink", source);

        let StructuralOutcome::Plan(plan) = promote(&project, "main.ink", "shore", "linger") else {
            panic!("promote refused");
        };
        assert!(
            plan.new_source.contains("=== linger ==="),
            "{}",
            plan.new_source
        );
        assert_eq!(plan.summary, "Promoted `linger` to a knot");

        let StructuralOutcome::Plan(plan) = demote(&project, "main.ink", "lighthouse", None) else {
            panic!("demote refused");
        };
        assert!(
            plan.new_source.contains("= lighthouse"),
            "{}",
            plan.new_source
        );
        assert_eq!(plan.summary, "Demoted `lighthouse` into `shore`");

        // The FIRST knot has nothing above it, and is told so rather than
        // silently doing nothing.
        let StructuralOutcome::Refused(why) = demote(&project, "main.ink", "shore", None) else {
            panic!("the first knot must refuse");
        };
        assert!(why.contains("nothing above it"), "{why}");
    }

    /// #3656: a move rewrites the INCLUDEs that point at what moved, and
    /// the moved files' own — a folder's against one snapshot, so a
    /// sibling include stays sibling-relative.
    #[test]
    fn a_move_rewrites_the_includes_it_affects() {
        use super::{MoveOutcome, move_file, move_folder};
        let mut project = LiveProject::new();
        write(
            &mut project,
            "story.ink",
            "INCLUDE acts/one.ink\nINCLUDE acts/two.ink\n-> one\n",
        );
        write(
            &mut project,
            "acts/one.ink",
            "INCLUDE acts/two.ink\n=== one ===\nOne.\n-> two\n",
        );
        write(&mut project, "acts/two.ink", "=== two ===\nTwo.\n-> END\n");

        let MoveOutcome::Plan(plan) = move_file(&project, "acts/two.ink", "acts/2.ink") else {
            panic!("the file move refused");
        };
        assert!(plan.is_safe(), "{:?}", plan.introduced);
        assert_eq!(plan.moved.len(), 1);
        let mut targets: Vec<(&str, &str)> = plan
            .edits
            .iter()
            .map(|e| (e.path.as_str(), e.new_text.as_str()))
            .collect();
        targets.sort_unstable();
        assert_eq!(
            targets,
            [("acts/one.ink", "acts/2.ink"), ("story.ink", "acts/2.ink")],
            "both includers re-pointed, from the main file's folder"
        );

        let MoveOutcome::Plan(plan) = move_folder(&project, "acts", "parts") else {
            panic!("the folder move refused");
        };
        assert!(plan.is_safe(), "{:?}", plan.introduced);
        assert_eq!(plan.summary, "Moved acts/ to parts/");
        let one = plan
            .moved
            .iter()
            .find(|m| m.from == "acts/one.ink")
            .expect("one moved");
        assert_eq!(one.to, "parts/one.ink");
        assert!(
            one.text.starts_with("INCLUDE parts/two.ink"),
            "its own include is re-pointed too: {}",
            one.text
        );
        let rewritten: Vec<&str> = plan.edits.iter().map(|e| e.new_text.as_str()).collect();
        assert!(rewritten.contains(&"parts/one.ink"), "{rewritten:?}");
        assert!(rewritten.contains(&"parts/two.ink"), "{rewritten:?}");

        let MoveOutcome::Refused(why) = move_file(&project, "acts/one.ink", "story.ink") else {
            panic!("moving onto a file must refuse");
        };
        assert!(why.contains("already exists"), "{why}");
    }

    /// The ⌘K index: knots, functions, stitches and labels, each by its
    /// dotted address, with the line its name is on.
    #[test]
    fn the_go_to_index_holds_every_place_and_its_line() {
        use super::{GoToKind, go_to_index};
        let mut project = LiveProject::new();
        write(
            &mut project,
            "main.ink",
            "-> harbour\n=== harbour ===\nThe boats.\n- (dock) The pier.\n= night_watch\n* (oath) [Promise] Kept.\n-> END\n=== function twice(x) ===\n~ return x * 2\n",
        );
        let mut found: Vec<(GoToKind, String, u32)> = go_to_index(&project)
            .into_iter()
            .map(|s| (s.kind, s.qualified, s.line))
            .collect();
        found.sort_by(|a, b| a.1.cmp(&b.1));
        assert_eq!(
            found,
            [
                (GoToKind::Knot, "harbour".to_owned(), 2),
                (GoToKind::Label, "harbour.dock".to_owned(), 4),
                (GoToKind::Stitch, "harbour.night_watch".to_owned(), 5),
                (GoToKind::Label, "harbour.night_watch.oath".to_owned(), 6),
                (GoToKind::Function, "twice".to_owned(), 8),
            ]
        );
    }

    #[test]
    fn a_line_converts_between_narrative_choice_and_gather() {
        use super::{ConvertTarget, convert_line};
        let source = "=== shore ===\nThe tide was out.\n-> DONE\n";
        let mut project = LiveProject::new();
        write(&mut project, "main.ink", source);
        // Byte 14 is the start of `The tide was out.`
        let at = 14;
        let edit = convert_line(
            &project,
            "main.ink",
            at,
            ConvertTarget::Choice { sticky: false },
        )
        .expect("narrative converts to a choice");
        let out = format!(
            "{}{}{}",
            &source[..edit.from as usize],
            edit.insert,
            &source[edit.to as usize..]
        );
        assert_eq!(out, "=== shore ===\n* The tide was out.\n-> DONE\n");

        let gather =
            convert_line(&project, "main.ink", at, ConvertTarget::Gather).expect("and to a gather");
        assert!(gather.insert.starts_with('-'), "{gather:?}");

        // A knot header is not a weave element and converts to nothing —
        // returned as `None` rather than as an edit that mangles it.
        assert!(convert_line(&project, "main.ink", 0, ConvertTarget::Gather).is_none());
        // Neither does a file the project does not hold.
        assert!(convert_line(&project, "nope.ink", 0, ConvertTarget::Gather).is_none());
        // Nor a line of `.brink`, which has no such markers (#3907).
        let source = "flow main() {\n  The tide was out.\n}\n";
        write(&mut project, "main.brink", source);
        for target in [
            ConvertTarget::Choice { sticky: false },
            ConvertTarget::Gather,
        ] {
            assert!(convert_line(&project, "main.brink", 16, target).is_none());
        }
    }

    #[test]
    fn an_offset_past_the_text_lands_on_its_end_at_a_char_boundary() {
        assert_eq!(clamp_offset("hello", 3), 3);
        assert_eq!(clamp_offset("hello", 5), 5);
        assert_eq!(clamp_offset("hello", 199), 5);
        // "é" is two bytes; an offset inside it steps back to its start.
        assert_eq!(clamp_offset("caf\u{e9}", 4), 3);
        assert_eq!(clamp_offset("", 7), 0);
    }
}
