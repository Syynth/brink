//! The project a `brink ide` or `brink fix` command works on: finding symbols
//! and files in it, what is wrong with it, and trying out edits. Also `Loc` and
//! the small output types every handler formats through.
//!
//! A file has two names. Its key is its path from the project's folder, which
//! is what everything inside brink uses. People see and type a path from the
//! folder they are in, and [`Project::shown`] and [`Project::key`] convert.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use brink_analyzer::AnalysisResult;
use brink_compiler::project::{ProjectFiles as _, ProjectFolder};
use brink_db::{Change, Found, LiveProject, Problem, ProjectDb};
use brink_environment::OptionOverrides;
use brink_ide::LineIndex;
use brink_ide::document::DocumentSymbol;
use brink_ide::effects::EffectRowView;
use brink_ide::navigation::find_def_at_offset;
use brink_ide::rename::FileEdit;
use brink_ide::session::IdeSession;
use brink_ide::structural_result::StructuralResult;
use brink_ir::FileId;
use brink_ir::symbols::{SymbolInfo, SymbolKind};
use brink_project_config::ProjectConfig;
use rowan::TextRange;

use super::baseline::AtRevision;
use super::commands::{Address, Format, KindFilter, MutOpts, kind_name};
use super::handlers::{Mutation, emit_mutation};
use crate::open::{IncludeArgs, open_project};

/// Render a [`brink_ir::Severity`] as the lowercase string `brink ide`'s
/// `DiagEntry` JSON/text output uses (issue #1616: extends the CLI
/// renderer's `"error"`/`"warning"` two-tier rendering to the full
/// four-tier `Severity` — `Info`/`Hint` included — that #1162/#1615 added
/// to `DiagnosticCode`/the `[lints]` control plane, so a down-leveled code
/// is no longer misreported as `"warning"`).
fn severity_str(severity: brink_ir::Severity) -> &'static str {
    match severity {
        brink_ir::Severity::Error => "error",
        brink_ir::Severity::Warning => "warning",
        brink_ir::Severity::Info => "info",
        brink_ir::Severity::Hint => "hint",
    }
}

pub(crate) struct Project {
    live: LiveProject,
    folder: ProjectFolder,
    main: FileId,
}

impl Project {
    /// Open the project that `main` belongs to, as `brink compile` does. It can
    /// have errors, but its settings have to work.
    pub(crate) fn load(
        main: &Path,
        overrides: &OptionOverrides,
        includes: &IncludeArgs,
    ) -> Result<Self, String> {
        let (folder, live) = open_project(main, overrides, includes)?;
        Self::new(folder, live)
    }

    fn new(folder: ProjectFolder, live: LiveProject) -> Result<Self, String> {
        live.check_ready().map_err(|blocked| blocked.to_string())?;
        let main = live.db().entry().ok_or("the project has no main file")?;
        Ok(Self { live, folder, main })
    }

    /// The same project as it was in a git revision, with the settings it has
    /// now: a comparison is about the story. A file that wasn't there yet is
    /// missing.
    pub(super) fn at_revision(&self, rev: &str) -> Result<Self, String> {
        let files = AtRevision::of(&self.folder, rev)?;
        let main = self
            .live
            .main_file()
            .ok_or("the project has no main file")?;
        let overrides = self.live.overrides();
        let live = brink_compiler::project::open(&files, &main, overrides)
            .map_err(|error| format!("{rev}: {error}"))?;
        Self::new(self.folder.clone(), live).map_err(|error| format!("{rev}: {error}"))
    }

    pub(super) fn db(&self) -> &ProjectDb {
        self.live.db()
    }

    pub(super) fn analysis(&self) -> &AnalysisResult {
        self.db().analysis()
    }

    /// What the project's `brink.toml` says; the default when it has none.
    pub(crate) fn config(&self) -> ProjectConfig {
        self.live.settings().config.clone().unwrap_or_default()
    }

    // ── Files ────────────────────────────────────────────────────────

    /// The key of a file that the author named. That is usually its path from
    /// the folder they are in, but a key works too.
    pub(super) fn key(&self, file: &str) -> String {
        if self.is_key(file) {
            file.to_owned()
        } else {
            self.folder.key(Path::new(file))
        }
    }

    /// Whether the author gave a file's key, and not its path.
    fn is_key(&self, file: &str) -> bool {
        let is_known = |key: &str| self.db().file_id(key).is_some();
        !is_known(&self.folder.key(Path::new(file))) && is_known(file)
    }

    /// The keys of a file to move and the place to move it to, which the author
    /// gives in the same way.
    pub(super) fn move_keys(&self, old: &str, new: &str) -> Result<(String, String), String> {
        let new = if self.is_key(old) {
            new.to_owned()
        } else {
            self.folder.key(Path::new(new))
        };
        let old = self.key(old);
        if new.starts_with("../") && !old.starts_with("../") {
            let new = self.shown(&new);
            return Err(format!("`{new}` is outside the project's folder"));
        }
        Ok((old, new))
    }

    /// A key as the author should see it.
    pub(crate) fn shown(&self, key: &str) -> String {
        let id = self.db().file_id(key);
        if id.is_some_and(|id| self.db().is_library_file(id)) {
            return key.to_owned();
        }
        self.folder.shown(key)
    }

    /// Where a file is on disk.
    pub(crate) fn fs_path(&self, key: &str) -> PathBuf {
        self.folder.path(key)
    }

    /// The file that the author named.
    pub(super) fn file(&self, file: &str) -> Result<FileId, String> {
        let id = self.db().file_id(&self.key(file));
        id.ok_or_else(|| format!("file not in project: {file}"))
    }

    /// The file that the author named, or the main file if they didn't.
    pub(super) fn file_or_entry(&self, file: Option<&str>) -> Result<FileId, String> {
        file.map_or(Ok(self.main), |file| self.file(file))
    }

    pub(super) fn source(&self, file: FileId) -> String {
        self.db().source(file).unwrap_or_default().to_owned()
    }

    // ── Symbols ──────────────────────────────────────────────────────

    /// Resolve a query's target to a single symbol — by `--at FILE:LINE:COL`
    /// (cursor → the symbol there, resolving a reference to its definition) or
    /// by qualified name.
    ///
    /// B3a UFCS resolution (issue #1539): `--at` routes through the same
    /// verdict table `navigation::goto_definition`/`ufcs_hover` use before
    /// falling back to `find_def_at_offset` — without this, a cursor on a
    /// UFCS call's method segment (`recv.verb`) resolved to the *receiver*
    /// instead of the free function `.verb(...)` dispatches to, exactly the
    /// bug #1534 already fixed for hover/go-to-def. Owned, not borrowed: the
    /// UFCS path's symbol comes from `db.resolutions_index()`, a freshly
    /// computed `Arc` local to this call, not `self.analysis`.
    ///
    /// Review finding on #1539/PR #1543: this resolver is shared by `def`,
    /// `hover`, `references`, and `rename --at` (all four route through
    /// `Project::resolve`), so the UFCS override only short-circuits on a
    /// verdict that actually names a `DefinitionId`
    /// (`FreeFnDesugar`/`FreeFnAutoRef` — the case this fix targets). A
    /// field-call/prelude-intrinsic verdict (resolved, but with no
    /// `DefinitionId` to report) falls through to the generic
    /// `find_def_at_offset` lookup below exactly as if `offset` weren't on a
    /// UFCS call at all — its pre-#1539 behavior (reporting the *receiver*'s
    /// own declaration) — rather than hard-failing with `"no symbol at
    /// {at}"` for all four commands. Turning that case into a hard error
    /// would have been a new, undocumented behavior change to
    /// `hover`/`references`/`rename --at` that issue #1539 never asked for
    /// (it named only `def --at`, `find_references`, and `rename` as the
    /// three UFCS-*receiver*-target bugs to fix).
    pub(super) fn resolve(
        &self,
        addr: &Address,
        kind: Option<KindFilter>,
    ) -> Result<SymbolInfo, String> {
        if let Some(at) = &addr.at {
            let (file, line, col) = parse_at(at)?;
            let db = self.db();
            let file_id = self.file(&file)?;
            let src = db.source(file_id).unwrap_or_default();
            // `--at` is 1-based; LineIndex (like line_col) is 0-based.
            let offset = LineIndex::new(src).offset(line.saturating_sub(1), col.saturating_sub(1));

            if let Some(hir) = db.hir(file_id)
                && let Some(Some(target)) =
                    brink_ide::ufcs_hover::ufcs_goto_definition_target(db, hir, file_id, offset)
            {
                return db
                    .resolutions_index()
                    .index
                    .symbols
                    .get(&target)
                    .cloned()
                    .ok_or_else(|| format!("no symbol at {at}"));
            }

            find_def_at_offset(db, self.analysis(), file_id, offset)
                .cloned()
                .ok_or_else(|| format!("no symbol at {at}"))
        } else if let Some(name) = &addr.symbol {
            self.resolve_unique(name, kind).cloned()
        } else {
            Err("provide a symbol name or --at FILE:LINE:COL".to_string())
        }
    }

    /// Resolve a qualified name to exactly one symbol, honoring `--kind`.
    pub(super) fn resolve_unique(
        &self,
        name: &str,
        kind: Option<KindFilter>,
    ) -> Result<&SymbolInfo, String> {
        let ids = self.analysis().index.by_name.get(name);
        let mut hits: Vec<&SymbolInfo> = ids
            .into_iter()
            .flatten()
            .filter_map(|id| self.analysis().index.symbols.get(id))
            .filter(|s| kind.is_none_or(|k| k.matches(s.kind)))
            .collect();
        let db = self.db();
        hits.sort_by_key(|s| {
            (
                db.file_path(s.file).unwrap_or_default().to_string(),
                s.range.start(),
            )
        });

        match hits.as_slice() {
            [] => Err(format!("no symbol named '{name}' in the project")),
            [one] => Ok(one),
            many => {
                let kinds: Vec<&str> = many.iter().map(|s| kind_name(s.kind)).collect();
                Err(format!(
                    "'{name}' is ambiguous (matches: {}); disambiguate with --kind",
                    kinds.join(", ")
                ))
            }
        }
    }

    /// Every knot/stitch's inferred effect row, keyed by `"<kind> <name>"`
    /// (e.g. `"knot spend"`, `"stitch hub.market"`) — the stable identity the
    /// `effects-diff` compares across two builds. `db.effects` is `None` for
    /// any non-callable def, so only real container rows appear. Deterministic
    /// (`BTreeMap`, and `EffectRowView` sorts its members by name).
    pub(super) fn collect_effect_rows(&self) -> BTreeMap<String, EffectRowView> {
        let db = self.db();
        let mut rows = BTreeMap::new();
        for info in self.analysis().index.symbols.values() {
            if !matches!(info.kind, SymbolKind::Knot | SymbolKind::Stitch) {
                continue;
            }
            let Some(row) = db.effects(info.id) else {
                continue;
            };
            let key = format!("{} {}", kind_name(info.kind), info.name);
            rows.insert(key, EffectRowView::from_row(&row, &self.analysis().index));
        }
        rows
    }

    pub(super) fn location_of(&self, file: FileId, range: TextRange) -> Loc {
        let key = self.db().file_path(file).unwrap_or_default();
        let source = self.db().source(file).unwrap_or_default();
        Loc::new(self.shown(key), source, range)
    }

    // ── What is wrong ────────────────────────────────────────────────

    /// Everything wrong with the project, file by file.
    pub(super) fn problems(&self) -> Vec<DiagEntry> {
        let problems = self.live.all_diagnostics().into_iter();
        problems.map(|problem| self.diag_entry(&problem)).collect()
    }

    fn diag_entry(&self, problem: &Problem) -> DiagEntry {
        let diagnostic = &problem.diagnostic;
        DiagEntry {
            severity: severity_str(problem.severity).to_owned(),
            code: diagnostic.code.as_str().to_owned(),
            message: diagnostic.message.clone(),
            location: self.location_of(diagnostic.file, diagnostic.range),
        }
    }

    /// What would be wrong with the edited project that isn't wrong with it now,
    /// by code and message. A rename that makes two names the same is often only
    /// a warning, so those count. `moved` has the old and new key of a file that
    /// is moved, which can be the main file.
    pub(super) fn introduced_diagnostics(
        &self,
        edited: &BTreeMap<String, String>,
        moved: Option<(&str, &str)>,
    ) -> Vec<DiagEntry> {
        let mut changes: Vec<Change> = Vec::new();
        if let Some((old, new)) = moved {
            changes.push(Change::OnDisk {
                path: old.to_owned(),
                found: Found::Missing,
            });
            if self.live.main_file().as_deref() == Some(old) {
                changes.push(Change::MainFile(Some(new.to_owned())));
            }
        }
        changes.extend(edited.iter().map(|(path, text)| Change::OnDisk {
            path: path.clone(),
            found: Found::Text(text.clone()),
        }));
        let mut live = self.live.saved_copy();
        live.apply(changes);
        live.load(|path| self.folder.find(path));
        let after = Self {
            main: live.db().entry().unwrap_or(self.main),
            live,
            folder: self.folder.clone(),
        };

        let mut before: BTreeMap<(String, String), usize> = BTreeMap::new();
        for problem in self.problems() {
            *before.entry((problem.code, problem.message)).or_default() += 1;
        }
        let mut introduced = after.problems();
        introduced.retain(|problem| {
            match before.get_mut(&(problem.code.clone(), problem.message.clone())) {
                Some(count) if *count > 0 => {
                    *count -= 1;
                    false
                }
                _ => true,
            }
        });
        introduced
    }

    // ── Edits ────────────────────────────────────────────────────────

    /// Apply rename edits in-memory, returning the new source per touched file.
    pub(super) fn apply_edits(
        &self,
        edits: &[FileEdit],
    ) -> Result<BTreeMap<String, String>, String> {
        let db = self.db();
        let mut by_file: HashMap<FileId, Vec<&FileEdit>> = HashMap::new();
        for e in edits {
            by_file.entry(e.file).or_default().push(e);
        }
        let mut out = BTreeMap::new();
        for (file, mut es) in by_file {
            let path = db
                .file_path(file)
                .ok_or("edit targets an unknown file")?
                .to_string();
            let mut src = db.source(file).unwrap_or_default().to_string();
            // Splice from the end so earlier offsets stay valid.
            es.sort_by_key(|e| std::cmp::Reverse(e.range.start()));
            for e in es {
                src.replace_range(
                    usize::from(e.range.start())..usize::from(e.range.end()),
                    &e.new_text,
                );
            }
            out.insert(path, src);
        }
        Ok(out)
    }

    /// One preview entry per edit: where, and the old → new text.
    pub(super) fn edit_entries(&self, edits: &[FileEdit]) -> Vec<EditEntry> {
        let db = self.db();
        let mut v: Vec<EditEntry> = edits
            .iter()
            .map(|e| {
                let src = db.source(e.file).unwrap_or_default();
                let old = src
                    .get(usize::from(e.range.start())..usize::from(e.range.end()))
                    .unwrap_or_default()
                    .to_string();
                EditEntry {
                    location: self.location_of(e.file, e.range),
                    old,
                    new: e.new_text.clone(),
                }
            })
            .collect();
        v.sort_by(|a, b| {
            (&a.location.path, a.location.byte_start)
                .cmp(&(&b.location.path, b.location.byte_start))
        });
        v
    }

    /// A `git apply`-able patch for the edited files (whole-file hunks).
    pub(crate) fn unified_diff(&self, edited: &BTreeMap<String, String>) -> Result<String, String> {
        let db = self.db();
        let mut out = String::new();
        for (path, new_src) in edited {
            let file = db.file_id(path).ok_or("diff targets an unknown file")?;
            let old = db.source(file).unwrap_or_default();
            file_diff(&mut out, &self.shown(path), old, new_src);
        }
        Ok(out)
    }

    /// An editor session with this project's files and settings, for the
    /// operations that take one. The settings go in last, which analyzes the
    /// files that are there by then.
    pub(crate) fn ide_session(&self) -> IdeSession {
        let db = self.db();
        let mut session = IdeSession::new();
        for id in db.file_ids().filter(|&id| !db.is_library_file(id)) {
            if let (Some(path), Some(src)) = (db.file_path(id), db.source(id)) {
                session.update_source(path, src.to_string());
            }
        }
        session.set_library(brink_environment::stdlib_library(None));
        session.set_analysis_options(db.analysis_options().clone());
        session
    }

    /// The file `id`, for an editor tool to work on.
    pub(super) fn open_file(&self, id: FileId) -> brink_ide::OpenFile<'_> {
        brink_ide::OpenFile {
            db: self.db(),
            file: id,
            indent: self.config().indent,
        }
    }

    /// Resolve a knot name to the file that declares it (and that file's source).
    pub(super) fn knot_file(&self, knot: &str) -> Result<(FileId, String), String> {
        let sym = self.resolve_unique(knot, Some(KindFilter::Knot))?;
        let file = sym.file;
        Ok((file, self.source(file)))
    }

    /// Emit a single-file refactor result (`old_source` → `new_source`) through
    /// the requested mode. Reports "no change" if the refactor is a no-op.
    pub(super) fn emit_single(
        &self,
        id: FileId,
        old_source: &str,
        new_source: String,
        mode: &MutOpts,
    ) -> Result<ExitCode, String> {
        if new_source == old_source {
            let mut out = io::stdout().lock();
            match mode.format {
                Format::Text => writeln!(out, "no change").map_err(|e| e.to_string())?,
                Format::Json => writeln!(
                    out,
                    "{}",
                    to_json(&serde_json::json!({
                        "changed": false,
                        "diff": "",
                        "files": Vec::<String>::new(),
                        "introducedDiagnostics": Vec::<DiagEntry>::new(),
                        "safe": true,
                    }))?
                )
                .map_err(|e| e.to_string())?,
            }
            return Ok(ExitCode::SUCCESS);
        }
        let path = self
            .db()
            .file_path(id)
            .ok_or("refactor targets an unknown file")?
            .to_string();
        let mut edited = BTreeMap::new();
        edited.insert(path, new_source);
        let mutation = Mutation {
            edited,
            edits: None,
        };
        let m = mode.flags.mode();
        emit_mutation(self, &mutation, &m, mode.format, mode.flags.unsafe_mode)
    }

    /// Emit a cross-file [`StructuralResult`] (primary `new_source` + reference
    /// edits in other files) through the requested mode. The primary file is
    /// covered by `new_source`, so any cross-file edit landing on it is overridden.
    pub(super) fn emit_move_result(
        &self,
        primary: FileId,
        result: StructuralResult,
        mode: &MutOpts,
    ) -> Result<ExitCode, String> {
        let primary_path = self
            .db()
            .file_path(primary)
            .ok_or("move targets an unknown file")?
            .to_string();
        let new_source = result
            .new_source
            .ok_or("structural move produced no primary source")?;
        let mut edited = self.apply_edits(&result.cross_file_edits)?;
        edited.insert(primary_path, new_source);
        let mutation = Mutation {
            edited,
            edits: None,
        };
        let m = mode.flags.mode();
        emit_mutation(self, &mutation, &m, mode.format, mode.flags.unsafe_mode)
    }
}

/// Append a whole-file unified-diff hunk for `path` (old → new) to `out`.
pub(super) fn file_diff(out: &mut String, path: &str, old: &str, new: &str) {
    let old_lines: Vec<&str> = old.split_inclusive('\n').collect();
    let new_lines: Vec<&str> = new.split_inclusive('\n').collect();
    let _ = write!(
        out,
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,{} +1,{} @@\n",
        old_lines.len(),
        new_lines.len()
    );
    for l in &old_lines {
        push_diff_line(out, '-', l);
    }
    for l in &new_lines {
        push_diff_line(out, '+', l);
    }
}

pub(super) fn push_diff_line(out: &mut String, sign: char, line: &str) {
    out.push(sign);
    out.push_str(line.strip_suffix('\n').unwrap_or(line));
    out.push('\n');
    if !line.ends_with('\n') {
        out.push_str("\\ No newline at end of file\n");
    }
}

/// Recursively convert a `brink-ide` outline node into an output entry.
pub(super) fn doc_to_entry(project: &Project, file: FileId, d: &DocumentSymbol) -> SymEntry {
    SymEntry {
        name: d.name.clone(),
        kind: kind_name(d.kind).into(),
        detail: d.detail.clone(),
        location: project.location_of(file, d.range),
        children: d
            .children
            .iter()
            .map(|c| doc_to_entry(project, file, c))
            .collect(),
    }
}

pub(super) fn print_tree(
    out: &mut impl Write,
    entries: &[SymEntry],
    depth: usize,
) -> Result<(), String> {
    for e in entries {
        let indent = "  ".repeat(depth);
        let detail = e.detail.as_deref().map_or_default(|d| format!(" [{d}]"));
        writeln!(
            out,
            "{indent}{} {}{}  {}",
            e.kind,
            e.name,
            detail,
            e.location.display()
        )
        .map_err(|x| x.to_string())?;
        print_tree(out, &e.children, depth + 1)?;
    }
    Ok(())
}

pub(super) fn to_json<T: serde::Serialize>(v: &T) -> Result<String, String> {
    serde_json::to_string(v).map_err(|e| e.to_string())
}

/// Parse `FILE:LINE:COL` (line/col 1-based). The file may itself contain `:`,
/// so split the two numeric fields off the right.
pub(super) fn parse_at(s: &str) -> Result<(String, u32, u32), String> {
    let mut parts = s.rsplitn(3, ':');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(col), Some(line), Some(file)) if !file.is_empty() => {
            let line = line
                .parse::<u32>()
                .map_err(|_| format!("bad line in --at '{s}'"))?;
            let col = col
                .parse::<u32>()
                .map_err(|_| format!("bad column in --at '{s}'"))?;
            Ok((file.to_string(), line, col))
        }
        _ => Err(format!("--at must be FILE:LINE:COL, got '{s}'")),
    }
}

// ── Output location ─────────────────────────────────────────────────

#[derive(serde::Serialize)]
pub(super) struct Loc {
    pub(super) path: String,
    pub(super) line: u32,
    pub(super) col: u32,
    pub(super) byte_start: u32,
    pub(super) byte_end: u32,
}

impl Loc {
    fn new(path: String, source: &str, range: TextRange) -> Self {
        let (line, col) = LineIndex::new(source).line_col(range.start());
        Self {
            path,
            line: line + 1,
            col: col + 1,
            byte_start: u32::from(range.start()),
            byte_end: u32::from(range.end()),
        }
    }

    pub(super) fn display(&self) -> String {
        format!("{}:{}:{}", self.path, self.line, self.col)
    }
}

/// An outline / search / unused entry (a symbol with an optional child list).
#[derive(serde::Serialize)]
pub(super) struct SymEntry {
    pub(super) name: String,
    pub(super) kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) detail: Option<String>,
    pub(super) location: Loc,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) children: Vec<SymEntry>,
}

/// A diagnostic entry for `brink ide check`.
#[derive(serde::Serialize)]
pub(super) struct DiagEntry {
    pub(super) severity: String,
    pub(super) code: String,
    pub(super) message: String,
    pub(super) location: Loc,
}

/// One edit in a rename preview: where, and the old → new text.
#[derive(serde::Serialize)]
pub(super) struct EditEntry {
    pub(super) location: Loc,
    pub(super) old: String,
    pub(super) new: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(name: &str, files: &[(&str, &str)], overrides: &OptionOverrides) -> Project {
        let folder = format!("brink-ide-unit-{}-{name}", std::process::id());
        let dir = std::env::temp_dir().join(folder);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("folder");
        for (path, text) in files {
            std::fs::write(dir.join(path), text).expect("file");
        }
        let main = dir.join(files[0].0);
        let project = Project::load(&main, overrides, &IncludeArgs::default());
        std::fs::remove_dir_all(&dir).expect("clean up");
        project.expect("opens")
    }

    /// What `brink.toml` says reaches every command that goes through a session
    /// (#1393, #2317), and so do settings that `brink.toml` has no key for
    /// (#2757).
    #[test]
    fn a_session_has_the_settings_of_the_project() {
        let config = "[project]\ndialect = \"brink\"\ntypes = \"gradual\"\n\
                      conventions = \"conventions.brink\"\n\n[lints]\nE014 = \"deny\"\n";
        let overrides = OptionOverrides {
            host_manifest: brink_environment::ManifestSource::Registered(
                brink_ir::HostManifest::default(),
            ),
            ..OptionOverrides::default()
        };
        let files = [("story.ink", "Hello.\n-> END\n"), ("brink.toml", config)];
        let project = open("session-settings", &files, &overrides);
        let options = project.db().analysis_options();
        assert_eq!(options.dialect, brink_db::Dialect::Brink);
        assert!(options.host_manifest.is_some());
        assert_eq!(&project.ide_session().analysis_options(), options);
    }

    /// Without an analysis, every `structural_result::gate*` helper acts as if
    /// there were nothing to check (#2334).
    #[test]
    fn a_session_is_analyzed_without_a_brink_toml_too() {
        let files = [("story.ink", "Hello.\n-> END\n")];
        let project = open("session-defaults", &files, &OptionOverrides::default());
        let session = project.ide_session();
        assert!(session.analysis().is_some());
        assert_eq!(session.type_policy(), brink_db::TypePolicy::Gradual);
    }

    /// Issue #2198: what the library declares can be found by name.
    #[test]
    fn the_library_is_part_of_a_native_project() {
        let files = [("main.brink", "flow main() {\n  Hello. -> END\n}\n")];
        let project = open("library", &files, &OptionOverrides::default());
        let heading = project.resolve_unique("heading", None).expect("found");
        let location = project.location_of(heading.file, heading.range);
        assert_eq!(location.path, "std/conventions/screenplay.brink");
    }
}
