//! A project as it was in a git revision, for `brink ide effects-diff --rev`.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use brink_compiler::project::{ProjectFiles, ProjectFolder, found, own_native_files, path_from};
use brink_db::Found;
use brink_source_tree::Language;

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
        let top = git(&root, &["rev-parse", "--show-toplevel"])
            .map_err(|error| format!("{}: {error}", root.display()))?;
        Ok(Self {
            folder,
            repository: canonical(Path::new(top.trim_end())),
            rev,
        })
    }

    /// Where a file of the project is in the repository.
    fn in_repository(&self, path: &str) -> String {
        path_from(&self.repository, &canonical(self.folder.root()).join(path))
    }
}

/// What a `git` command prints, run in `folder`. When it fails, what it was
/// asked for isn't there.
fn git(folder: &Path, arguments: &[&str]) -> io::Result<String> {
    let output = Command::new("git")
        .current_dir(folder)
        .args(arguments)
        .output()?;
    if !output.status.success() {
        let reason = String::from_utf8_lossy(&output.stderr);
        return Err(io::Error::new(io::ErrorKind::NotFound, reason.trim()));
    }
    String::from_utf8(output.stdout).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// `git` answers with a path that has no links in it.
fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

impl ProjectFiles for AtRevision<'_> {
    fn native_files(&self) -> io::Result<Vec<String>> {
        let folder = self.in_repository("");
        let list = [
            "ls-tree",
            "-r",
            "-z",
            "--name-only",
            self.rev,
            "--",
            &folder,
        ];
        let paths = git(&self.repository, &list)?;
        let own = |path: &str| match folder.as_str() {
            "." => Some(path.to_owned()),
            folder => Some(path.strip_prefix(folder)?.strip_prefix('/')?.to_owned()),
        };
        let paths = paths.split_terminator('\0').filter_map(own);
        Ok(own_native_files(paths.collect()))
    }

    fn find(&self, path: &str) -> Found {
        if Language::from_extension(path).is_none() {
            return self.folder.find(path);
        }
        if let Some(refusal) = self.folder.refuse(path) {
            return refusal;
        }
        let object = format!("{}:{}", self.rev, self.in_repository(path));
        found(git(&self.repository, &["cat-file", "blob", &object]))
    }

    fn shown(&self, path: &str) -> String {
        self.folder.shown(path)
    }
}
