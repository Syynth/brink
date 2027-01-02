//! The compiler for brink's two languages, `.ink` and `.brink`.
//!
//! [`compile_path`] compiles a story on disk, and [`compile`] one whose text
//! comes from anywhere else. Both are short for opening a project with
//! [`project::open`] and compiling it with [`project::compile`], which is what
//! brink's own programs do, and what a program needs that keeps a project open.
//!
//! The work itself is done by other crates: parsing, `brink-analyzer`'s checks
//! and `brink-codegen-inkb`, put together in `brink-db`. The result is a
//! [`StoryData`], for `brink-runtime` to play.

pub mod project;

pub use brink_db::{AnalysisOptions, Dialect, LintLevel, LintPolicy, TypePolicy};
pub use brink_environment::{ManifestSource, OptionOverrides};
pub use brink_ir::{DiagnosticCode, FileId, Severity};

use std::io;
use std::path::Path;

use brink_db::{Change, Found, LiveProject};
use brink_format::StoryData;
use brink_project_config::CONFIG_FILE_NAME;

/// A diagnostic resolved for consumption outside the compiler.
///
/// The internal [`Diagnostic`] keys a file by [`FileId`] — an interning index
/// that is only meaningful inside the compiler instance that produced it and
/// is not stable across recompiles. A consumer (an editor, a host integration,
/// an LSP) cannot map that id back to a file on its own. `ResolvedDiagnostic`
/// carries the file's `path` — byte-identical to the string the host used as
/// the entry point / answered the `read_file` callback with — so a diagnostic
/// can always be located. `file` is retained for in-result correlation only.
///
/// `range` is left as byte offsets into the file's source. Line/column
/// resolution is deliberately not baked in: column units are consumer-specific
/// (LSP uses UTF-16 code units, a terminal uses bytes or chars), and the
/// consumer already holds the source text to resolve them in the unit it needs.
#[derive(Debug, Clone)]
pub struct ResolvedDiagnostic {
    /// The file this diagnostic belongs to, keyed by its source path.
    pub path: String,
    /// The originating file's interning id — for in-result correlation only.
    pub file: FileId,
    /// The source span this diagnostic points at, as byte offsets.
    pub range: rowan::TextRange,
    /// Human-readable message describing the problem.
    pub message: String,
    /// Structured error code for documentation and tooling.
    pub code: DiagnosticCode,
    /// The severity this diagnostic was actually resolved at
    /// (`brink_db::effective_severity`, not the raw
    /// [`DiagnosticCode::severity`] default) — a `[lints]` re-leveled code
    /// (including a down-level to `Info`/`Hint`, issue #1162) carries its
    /// overridden severity here, so a renderer never has to re-derive it
    /// (and never has to assume every `CompileOutput::warnings` entry is
    /// actually `Severity::Warning`).
    pub severity: Severity,
}

/// Successful compilation output, including any non-fatal warnings.
#[derive(Debug)]
pub struct CompileOutput {
    pub data: StoryData,
    pub warnings: Vec<ResolvedDiagnostic>,
}

/// A story as ink JSON, the format that ink's own compiler writes.
///
/// **Experimental**: see [`project::compile_ink_json`].
#[derive(Debug)]
pub struct InkJsonOutput {
    /// The text of the JSON file.
    pub json: String,
    pub warnings: Vec<ResolvedDiagnostic>,
}

/// Compile the story whose main file is at `path`, with the settings of its
/// `brink.toml` if it has one.
pub fn compile_path(path: &Path) -> Result<CompileOutput, CompileError> {
    compile_path_with_options(path, OptionOverrides::default())
}

/// [`compile_path`] with settings of your own, which go on top of the ones in
/// `brink.toml`. `dialect` and `types` can't differ from a `brink.toml`.
#[expect(clippy::needless_pass_by_value, reason = "like `compile_with_options`")]
pub fn compile_path_with_options(
    path: &Path,
    options: OptionOverrides,
) -> Result<CompileOutput, CompileError> {
    let (folder, warnings) = project::ProjectFolder::of(path);
    let project = project::open(&folder, &folder.key(path), &options)?;
    let warnings = warnings.iter().map(ToString::to_string);
    let settings = project.settings().warnings.iter().map(ToString::to_string);
    for warning in warnings.chain(settings) {
        tracing::warn!("{warning}");
    }
    project::compile(&project)
}

/// Compile a story whose files aren't on disk. `read_file` is asked for the text
/// of the main file and of everything it includes.
///
/// There is no `brink.toml`, so a `.brink` story is only its main file. To have
/// both, use [`project::open`] with a [`SourceTree`](brink_source_tree::SourceTree).
pub fn compile(
    main: &str,
    read_file: impl FnMut(&str) -> io::Result<String>,
) -> Result<CompileOutput, CompileError> {
    compile_with_options(main, read_file, OptionOverrides::default())
}

/// [`compile`] with settings of your own.
pub fn compile_with_options(
    main: &str,
    mut read_file: impl FnMut(&str) -> io::Result<String>,
    options: OptionOverrides,
) -> Result<CompileOutput, CompileError> {
    let mut project = LiveProject::new();
    project.apply([
        Change::OnDisk {
            path: CONFIG_FILE_NAME.to_owned(),
            found: Found::Missing,
        },
        Change::MainFile(Some(main.to_owned())),
        Change::Overrides(options),
    ]);
    project.load(|path| project::found(read_file(path)));
    project::compile(&project)
}

/// Errors that can occur during compilation.
#[derive(Debug, thiserror::Error)]
pub enum CompileError {
    /// File I/O error (missing file, permission denied, etc.).
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    /// There is nothing to compile yet: the settings don't work, or a file is
    /// missing.
    #[error("{0}")]
    Blocked(String),
    /// One or more diagnostics prevented compilation.
    #[error("{} diagnostic(s) prevented compilation", .0.len())]
    Diagnostics(Vec<ResolvedDiagnostic>),
    /// Codegen (`brink-codegen-inkb`) refused a `Program` that violates an
    /// invariant an earlier compiler stage is supposed to guarantee — a
    /// compiler bug, not an authoring mistake. See
    /// `brink_codegen_inkb::CodegenError` and #586.
    #[error("internal codegen error: {0}")]
    Codegen(#[from] brink_codegen_inkb::CodegenError),
    /// [`project::compile_ink_json`] is only for what ink itself could compile.
    #[error("only an `.ink` story in the `strict-ink` dialect can be written as ink JSON")]
    NotStrictInk,
    /// The story is fine, but brink can't write it as ink JSON, which is a bug
    /// in brink.
    #[error("can't write the story as ink JSON: {0}")]
    InkJson(#[from] brink_codegen_json::EmitError),
}

impl From<brink_db::Blocked<'_>> for CompileError {
    fn from(blocked: brink_db::Blocked<'_>) -> Self {
        Self::Blocked(blocked.to_string())
    }
}
