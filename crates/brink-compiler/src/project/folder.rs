//! A project's folder on disk.

use std::io;
use std::path::{Component, Path, PathBuf};

use brink_db::Found;
use brink_environment::is_allowed_include;
use brink_project_config::{CONFIG_FILE_NAME, ConfigWarning, find_config_with_warnings};
use brink_source_tree::{Language, Walk};

use super::{ProjectFiles, found, own_native_files};

/// The folder of a project on this computer, which is the one with the nearest
/// `brink.toml`, or the main file's if there is none.
#[derive(Debug, Clone)]
pub struct ProjectFolder {
    root: PathBuf,
    /// The folder that shown paths start at, if the program was given a
    /// relative path.
    shown_from: Option<PathBuf>,
    allowed_includes: Vec<String>,
    how_to_allow: fn(&str) -> String,
}

impl ProjectFolder {
    /// Find the folder of the project that `file` belongs to. The warnings are
    /// about a `brink.toml` that was passed over.
    #[must_use]
    pub fn of(file: &Path) -> (Self, Vec<ConfigWarning>) {
        let main = absolute(file);
        let own = main.parent().unwrap_or(&main);
        let (config, warnings) = find_config_with_warnings(own);
        let root = config.as_deref().and_then(Path::parent).unwrap_or(own);
        let folder = Self {
            root: root.to_path_buf(),
            shown_from: (!file.is_absolute()).then(|| absolute(Path::new("."))),
            allowed_includes: Vec::new(),
            how_to_allow: |folder| format!("To use it, add `--allow-include {folder}`"),
        };
        (folder, warnings)
    }

    /// The end of the error for a file that isn't [allowed](Self::allow_includes),
    /// in a program without an `--allow-include` flag. It's given the folder that
    /// has to be allowed.
    #[must_use]
    pub fn explain_refusals(mut self, how_to_allow: fn(&str) -> String) -> Self {
        self.how_to_allow = how_to_allow;
        self
    }

    /// Let the story include the `.ink` files in these folders too, which are
    /// outside the project's.
    #[must_use]
    pub fn allow_includes(mut self, folders: &[PathBuf]) -> Self {
        let keys = folders.iter().map(|folder| self.key(folder));
        self.allowed_includes = keys.collect();
        self
    }

    /// The project's name for a file: its path from the project's folder.
    #[must_use]
    pub fn key(&self, file: &Path) -> String {
        path_from(&self.root, file)
    }

    /// Where a file of the project is.
    #[must_use]
    pub fn path(&self, key: &str) -> PathBuf {
        self.root.join(key)
    }

    /// [`Self::path`], complete and without `..`.
    #[must_use]
    pub fn full_path(&self, key: &str) -> PathBuf {
        absolute(&self.path(key))
    }

    /// The folder itself.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The answer for a file that the story may not include, if it may not.
    #[must_use]
    pub fn refuse(&self, path: &str) -> Option<Found> {
        let allowed = is_allowed_include(path, &self.allowed_includes);
        (!allowed).then(|| Found::NotAllowed(self.how_to_allow(path)))
    }

    /// The folders that are searched although their name is one that is usually
    /// skipped. None if `brink.toml` can't be read, which is an error elsewhere.
    fn unprune_dirs(&self) -> Vec<String> {
        let text = std::fs::read_to_string(self.path(CONFIG_FILE_NAME)).unwrap_or_default();
        let config = brink_project_config::parse_str_at(CONFIG_FILE_NAME, &text);
        config.map_or_else(|_| Vec::new(), |(config, _)| config.unprune_dirs)
    }

    /// What to add to let the story include a file.
    fn how_to_allow(&self, path: &str) -> String {
        let folder = path.rsplit_once('/').map_or(path, |(folder, _)| folder);
        (self.how_to_allow)(&self.shown(folder))
    }
}

impl ProjectFiles for ProjectFolder {
    fn native_files(&self) -> io::Result<Vec<String>> {
        let is_listed = |path: &Path| {
            Language::of(path) == Language::Native
                || path
                    .file_name()
                    .is_some_and(|name| name == CONFIG_FILE_NAME)
        };
        let mut walk = Walk::new(&self.root)
            .allow(self.unprune_dirs())
            .warn_on_pruned_sources([Language::Native.extension()]);
        let mut paths = Vec::new();
        for entry in walk.by_ref() {
            let entry = entry?;
            if entry.is_file() && is_listed(entry.path()) {
                paths.push(from_to(&self.root, entry.path()));
            }
        }
        for skipped in walk.pruned_with_sources() {
            let name = skipped.file_name().unwrap_or_default().to_string_lossy();
            tracing::warn!(
                "the `.brink` files in {} aren't part of the story, because a folder with that \
                 name usually holds files that a program made. If they should be, add \
                 `unprune-dirs = [\"{name}\"]` under `[project]` in {CONFIG_FILE_NAME}.",
                skipped.display(),
            );
        }
        Ok(own_native_files(paths))
    }

    fn find(&self, path: &str) -> Found {
        if let Some(refusal) = self.refuse(path) {
            return refusal;
        }
        found(std::fs::read_to_string(self.path(path)))
    }

    /// From the folder the program runs in, like the path it was given.
    fn shown(&self, path: &str) -> String {
        let file = absolute(&self.path(path));
        match &self.shown_from {
            Some(folder) => from_to(folder, &file),
            None => file.to_string_lossy().into_owned(),
        }
    }
}

/// An absolute path without `.` and `..`.
fn absolute(path: &Path) -> PathBuf {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut clean = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                clean.pop();
            }
            Component::CurDir => {}
            part => clean.push(part),
        }
    }
    clean
}

/// The path that leads from a folder to a file, whichever way the two were
/// written.
#[must_use]
pub fn path_from(folder: &Path, file: &Path) -> String {
    from_to(&absolute(folder), &absolute(file))
}

/// The path that leads from a folder to a file, with `/` on every system. Both
/// have to be absolute. On another drive the file's own path is the answer.
fn from_to(folder: &Path, file: &Path) -> String {
    let (folder, file): (Vec<_>, Vec<_>) =
        (folder.components().collect(), file.components().collect());
    let same = (folder.iter().zip(&file))
        .take_while(|(a, b)| a == b)
        .count();
    let up = if same == 0 { 0 } else { folder.len() - same };
    let down = file[same..]
        .iter()
        .map(|part| part.as_os_str().to_string_lossy());
    let parts: Vec<_> = std::iter::repeat_n("..".into(), up).chain(down).collect();
    if parts.is_empty() {
        ".".to_owned()
    } else {
        parts.join("/")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_from_one_folder_to_another() {
        let path = |from: &str, to: &str| from_to(&absolute(Path::new(from)), Path::new(to));
        assert_eq!(path("/game", "/game/main.ink"), "main.ink");
        assert_eq!(path("/game/./a/..", "/game/town/inn.ink"), "town/inn.ink");
        assert_eq!(path("/game", "/shared/inn.ink"), "../shared/inn.ink");
        assert_eq!(path("/work/game", "/"), "../..");
        assert_eq!(path("/game", "/game"), ".");
    }

    /// A new folder with these files in it.
    fn folder_with(name: &str, files: &[(&str, &[u8])]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("brink-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (path, text) in files {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().expect("in the folder")).expect("folder");
            std::fs::write(path, text).expect("file");
        }
        dir
    }

    #[test]
    fn a_projects_files_are_the_brink_files_in_its_folder() {
        let files: [(&str, &[u8]); 12] = [
            ("brink.toml", b"[project]\nunprune-dirs = [\"target\"]\n"),
            ("main.brink", b""),
            ("rooms/inn.brink", b""),
            // Listing doesn't read a file, so this one is an error only if the
            // story needs it.
            ("rooms/broken.brink", &[0xff, 0xfe]),
            ("rooms/inn.ink", b""),
            ("notes.md", b""),
            ("demo/brink.toml", b""),
            ("demo/main.brink", b""),
            ("target/made.brink", b""),
            ("node_modules/a/a.brink", b""),
            (".git/a.brink", b""),
            ("rooms/node_modules/a.brink", b""),
        ];
        let dir = folder_with("files", &files);
        let listed = || {
            let (folder, warnings) = ProjectFolder::of(&dir.join("rooms/inn.brink"));
            assert!(warnings.is_empty(), "{warnings:?}");
            assert_eq!(folder.root(), dir);
            folder.native_files().expect("can be listed")
        };
        let usual = ["main.brink", "rooms/broken.brink", "rooms/inn.brink"];
        assert_eq!(listed(), [&usual[..], &["target/made.brink"]].concat());

        // The error in `brink.toml` is reported when the project is opened.
        std::fs::write(dir.join("brink.toml"), "[project").expect("write");
        assert_eq!(listed(), usual);
        std::fs::remove_dir_all(&dir).expect("clean up");
    }

    #[test]
    fn a_projects_folder_is_the_one_with_the_nearest_brink_toml() {
        let files: [(&str, &[u8]); 5] = [
            ("brink.toml", b""),
            ("a/game/brink.toml", b""),
            ("a/game/rooms/inn.ink", b""),
            ("other/.git/HEAD", b""),
            ("other/rooms/inn.ink", b""),
        ];
        let dir = folder_with("nearest", &files);
        let root_of = |file: &str| {
            let (folder, warnings) = ProjectFolder::of(&dir.join(file));
            (folder.root().to_path_buf(), warnings.len())
        };
        assert_eq!(root_of("a/game/rooms/inn.ink"), (dir.join("a/game"), 0));
        assert_eq!(root_of("a/main.ink"), (dir.clone(), 0));
        // A `brink.toml` outside the file's repository isn't used, and there is a
        // warning about it.
        let other = dir.join("other/rooms");
        assert_eq!(root_of("other/rooms/inn.ink"), (other, 1));
        std::fs::remove_dir_all(&dir).expect("clean up");
    }

    #[test]
    fn files_outside_need_permission_and_the_error_says_how() {
        let files: [(&str, &[u8]); 3] = [
            ("game/main.ink", b"Hello.\n"),
            ("shared/rooms/inn.ink", b"Hello.\n"),
            ("private/a.ink", b"Hello.\n"),
        ];
        let dir = folder_with("outside", &files);
        let (folder, _) = ProjectFolder::of(&dir.join("game/main.ink"));
        assert!(matches!(folder.find("main.ink"), Found::Text(_)));
        assert_eq!(folder.find("gone.ink"), Found::Missing);
        let inn = "../shared/rooms/inn.ink";
        let shown = dir.join("shared/rooms");
        assert_eq!(
            folder.find(inn),
            Found::NotAllowed(format!(
                "To use it, add `--allow-include {}`",
                shown.display()
            ))
        );

        let folder = folder.allow_includes(&[dir.join("shared")]);
        assert!(matches!(folder.find(inn), Found::Text(_)));
        assert!(matches!(
            folder.find("../private/a.ink"),
            Found::NotAllowed(_)
        ));
        std::fs::remove_dir_all(&dir).expect("clean up");
    }
}
