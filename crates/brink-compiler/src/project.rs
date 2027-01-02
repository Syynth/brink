//! Opening a project and compiling it.
//!
//! [`open`] gives a [`LiveProject`] everything it asks for, from a
//! [`ProjectFolder`] on disk or from any [`SourceTree`]. [`compile`] is a
//! function of that project and nothing else.

use std::io;
use std::sync::Arc;

use brink_db::{Change, Found, LiveProject, Problem};
use brink_environment::OptionOverrides;
use brink_project_config::CONFIG_FILE_NAME;
use brink_source_tree::{Language, SourceTree};

use crate::{CompileError, CompileOutput, Dialect, InkJsonOutput, ResolvedDiagnostic};

mod folder;

pub use folder::{ProjectFolder, path_from};

/// Where a project's files come from. Paths start at the project's folder, the
/// one with `brink.toml`.
pub trait ProjectFiles {
    /// The path of every `.brink` file in the folder that belongs to this
    /// project, sorted.
    fn native_files(&self) -> io::Result<Vec<String>>;

    /// What there is at a path.
    fn find(&self, path: &str) -> Found;

    /// A path as people should see it.
    fn shown(&self, path: &str) -> String {
        path.to_owned()
    }
}

impl<T: SourceTree + ?Sized> ProjectFiles for T {
    fn native_files(&self) -> io::Result<Vec<String>> {
        Ok(own_native_files(self.list()?))
    }

    fn find(&self, path: &str) -> Found {
        found(self.read(path))
    }
}

/// The `.brink` files among these that belong to the project at the top, sorted.
/// A folder with its own `brink.toml` is another project.
#[must_use]
pub fn own_native_files(mut paths: Vec<String>) -> Vec<String> {
    brink_project_config::drop_inner_projects(&mut paths);
    paths.retain(|path| Language::of(path) == Language::Native);
    paths.sort();
    paths
}

/// What the result of reading a file means.
#[must_use]
pub fn found(text: io::Result<String>) -> Found {
    match text {
        Ok(text) => Found::Text(text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Found::Missing,
        Err(error) => Found::Unreadable(error.to_string()),
    }
}

/// Open the project whose main file is `main`, with everything it needs.
///
/// A `.brink` story is every `.brink` file in the folder, or only `main` if
/// there is no `brink.toml`. An `.ink` story is `main` and what it includes, so
/// the folder isn't searched for one.
///
/// The only error is a folder that can't be searched. Whatever is wrong with
/// the files themselves, or with the settings, is in the project.
pub fn open(
    files: &(impl ProjectFiles + ?Sized),
    main: &str,
    overrides: &OptionOverrides,
) -> io::Result<LiveProject> {
    open_from(files, Some(main), overrides)
}

/// [`open`] without choosing the main file: it's the one `brink.toml` names. If
/// that isn't an `.ink` file, the project is every `.brink` file in the folder.
pub fn open_folder(
    files: &(impl ProjectFiles + ?Sized),
    overrides: &OptionOverrides,
) -> io::Result<LiveProject> {
    open_from(files, None, overrides)
}

fn open_from(
    files: &(impl ProjectFiles + ?Sized),
    main: Option<&str>,
    overrides: &OptionOverrides,
) -> io::Result<LiveProject> {
    let mut project = LiveProject::new();
    project.apply([
        Change::MainFile(main.map(str::to_owned)),
        Change::Overrides(overrides.clone()),
        Change::ConfigShownAs(files.shown(CONFIG_FILE_NAME)),
    ]);
    project.load(|path| files.find(path));
    if has_native_files(&project) {
        let on_disk = |path: String| Change::OnDisk {
            found: files.find(&path),
            path,
        };
        project.apply(files.native_files()?.into_iter().map(on_disk));
        project.load(|path| files.find(path));
    }
    Ok(project)
}

/// Whether every `.brink` file in the project's folder is part of the project.
#[must_use]
pub fn has_native_files(project: &LiveProject) -> bool {
    let main = project.main_file();
    project.settings().config.is_some()
        && main.is_none_or(|main| Language::of(&main) == Language::Native)
}

/// Compile a project, with the edits that aren't saved.
pub fn compile(project: &LiveProject) -> Result<CompileOutput, CompileError> {
    let product = project.compile()?;
    let resolve = |diagnostics| resolve_problems(project, project.with_severity(diagnostics));
    let Some(story) = product.story else {
        let mut all = product.errors;
        all.extend(product.warnings);
        return Err(CompileError::Diagnostics(resolve(all)));
    };
    Ok(CompileOutput {
        data: Arc::unwrap_or_clone(story),
        warnings: resolve(product.warnings),
    })
}

/// Compile a project to ink JSON, for an engine that plays ink's own format.
///
/// **Experimental.** The result has only been played in inkjs, and a few
/// stories play differently there. They are listed in the README of
/// `brink-codegen-json`.
///
/// Only for a story that ink itself could compile: one in `.ink`, in the
/// `strict-ink` dialect. Any other gets [`CompileError::NotStrictInk`].
pub fn compile_ink_json(project: &LiveProject) -> Result<InkJsonOutput, CompileError> {
    let product = project.ink_layout()?;
    let main = project.main_file();
    let is_ink = main.is_some_and(|main| Language::of(&main) == Language::Ink);
    if !is_ink || project.settings().options.dialect != Dialect::StrictInk {
        return Err(CompileError::NotStrictInk);
    }
    let resolve = |diagnostics| resolve_problems(project, project.with_severity(diagnostics));
    let Some(program) = product.program else {
        let mut all = product.errors;
        all.extend(product.warnings);
        return Err(CompileError::Diagnostics(resolve(all)));
    };
    let story = brink_codegen_json::emit(&program)?;
    Ok(InkJsonOutput {
        json: serde_json::to_string(&story).map_err(io::Error::from)?,
        warnings: resolve(product.warnings),
    })
}

fn resolve_problems(project: &LiveProject, problems: Vec<Problem>) -> Vec<ResolvedDiagnostic> {
    let resolve = |Problem {
                       diagnostic,
                       severity,
                   }| ResolvedDiagnostic {
        path: project
            .db()
            .file_path(diagnostic.file)
            .unwrap_or_default()
            .to_owned(),
        file: diagnostic.file,
        range: diagnostic.range,
        message: diagnostic.message,
        code: diagnostic.code,
        severity,
    };
    problems.into_iter().map(resolve).collect()
}
