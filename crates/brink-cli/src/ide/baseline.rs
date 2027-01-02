//! A project as it was in a git revision, for `brink ide effects-diff --rev`.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use brink_compiler::project::{ProjectFiles, ProjectFolder, found, path_from};
use brink_db::Found;
use brink_driver::GitRev;
use brink_source_tree::{Language, SourceTree as _};

/// The files of a project in a git revision, except `brink.toml` and what it
/// names, which are the current ones: both sides of a comparison have the same
/// settings.
pub(super) struct AtRevision<'a> {
    folder: &'a ProjectFolder,
    /// The top folder of the repository.
    repository: PathBuf,
    rev: &'a str,
}

impl<'a> AtRevision<'a> {
    pub(super) fn of(folder: &'a ProjectFolder, rev: &'a str) -> Result<Self, String> {
        let root = canonical(folder.root());
        let output = Command::new("git")
            .current_dir(&root)
            .args(["rev-parse", "--show-toplevel"])
            .output()
            .map_err(|error| format!("git: {error}"))?;
        if !output.status.success() {
            let reason = String::from_utf8_lossy(&output.stderr);
            return Err(format!("{}: {}", root.display(), reason.trim()));
        }
        let top = String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_owned();
        Ok(Self {
            folder,
            repository: canonical(Path::new(&top)),
            rev,
        })
    }

    /// Where a file of the project is in the repository.
    fn in_repository(&self, path: &str) -> String {
        path_from(&self.repository, &canonical(self.folder.root()).join(path))
    }

    fn git(&self, folder: &str) -> GitRev {
        GitRev::new(&self.repository, self.rev, folder)
    }
}

/// `git` answers with a path that has no links in it.
fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

impl ProjectFiles for AtRevision<'_> {
    fn native_files(&self) -> io::Result<Vec<String>> {
        self.git(&self.in_repository("")).list()
    }

    fn find(&self, path: &str) -> Found {
        if Language::from_extension(path).is_none() {
            return self.folder.find(path);
        }
        if let Some(refusal) = self.folder.refuse(path) {
            return refusal;
        }
        found(self.git(".").read(&self.in_repository(path)))
    }

    fn shown(&self, path: &str) -> String {
        self.folder.shown(path)
    }
}
