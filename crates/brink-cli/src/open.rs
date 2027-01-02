//! Opening the project that a command was given the main file of.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use brink_compiler::project::{self, ProjectFolder};
use brink_db::LiveProject;
use brink_environment::OptionOverrides;

/// The option of every command that reads a story's source.
#[derive(clap::Args, Debug, Clone, Default)]
pub(crate) struct IncludeArgs {
    /// Let the story `INCLUDE` the `.ink` files in this folder, which is outside
    /// the project's. Repeatable. By default only files in the project's folder
    /// can be included, so that a story you downloaded can't read others.
    #[arg(long, value_name = "FOLDER")]
    pub(crate) allow_include: Vec<PathBuf>,
}

/// Open the project that `main` belongs to, and print the warnings about its
/// settings.
pub(crate) fn open_project(
    main: &Path,
    overrides: &OptionOverrides,
    includes: &IncludeArgs,
) -> Result<(ProjectFolder, LiveProject), String> {
    let (folder, warnings) = ProjectFolder::of(main);
    let folder = folder.allow_includes(&includes.allow_include);
    let project = project::open(&folder, &folder.key(main), overrides)
        .map_err(|error| format!("{}: {error}", folder.root().display()))?;
    let mut stderr = std::io::stderr().lock();
    for warning in &warnings {
        let _ = writeln!(stderr, "warning: {warning}");
    }
    for warning in &project.settings().warnings {
        let _ = writeln!(stderr, "warning: {warning}");
    }
    Ok((folder, project))
}
