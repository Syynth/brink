//! Story files outside the project's folder, which a story can only include if
//! the author allows it (`docs/live-project-plan.md`). This is how the studios
//! that run on the author's computer decide it.
//!
//! The answers are kept on this computer, by project. Nothing in a project can
//! allow itself to read a folder, and one that the author allowed for a project
//! isn't open to the next one.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

/// The author's answers, by the folder of the project and then by the folder
/// that was asked about. An answer is about the folders inside it too. Where
/// they are kept is up to the studio.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutsideAnswers(pub BTreeMap<String, BTreeMap<String, bool>>);

/// What there is for an `INCLUDE` of a file outside the project's folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutsideFile {
    Text(String),
    /// There is no such file, or it isn't a story file.
    Missing,
    /// The author hasn't said yet whether this folder may be read.
    Ask {
        folder: String,
    },
    /// The author said no.
    Refused {
        folder: String,
    },
}

impl OutsideAnswers {
    pub fn set(&mut self, root: &str, folder: &str, allowed: bool) {
        let project = self.0.entry(root.to_owned()).or_default();
        project.insert(folder.to_owned(), allowed);
    }

    /// The folders that the author answered about for a project.
    pub fn of(&self, root: &str) -> impl Iterator<Item = (&str, bool)> {
        let folders = self.0.get(root).into_iter().flatten();
        folders.map(|(folder, allowed)| (folder.as_str(), *allowed))
    }

    /// The answer for a file: the one about the nearest folder that it's in.
    fn about(&self, root: &str, file: &Path) -> Option<bool> {
        let project = self.0.get(root)?;
        let mut folders = file.ancestors().skip(1);
        folders.find_map(|folder| project.get(folder.to_str()?).copied())
    }

    /// Look up what `path` leads to, which starts at the project's folder.
    #[must_use]
    pub fn find(&self, root: &str, path: &str) -> OutsideFile {
        let file = full_path(root, path);
        let Some(folder) = file.parent().and_then(Path::to_str) else {
            return OutsideFile::Missing;
        };
        // An author who is still typing the path isn't asked about it.
        if file.extension().is_none_or(|extension| extension != "ink") || !file.is_file() {
            return OutsideFile::Missing;
        }
        let folder = folder.to_owned();
        match self.about(root, &file) {
            // `../story/main.ink` can lead back to the project.
            _ if file.starts_with(root) => read(&file),
            Some(true) => read(&file),
            Some(false) => OutsideFile::Refused { folder },
            None => OutsideFile::Ask { folder },
        }
    }

    /// Whether the author allowed the folder of a file, or the one it's in.
    #[must_use]
    pub fn allow(&self, root: &str, path: &str) -> bool {
        self.about(root, &full_path(root, path)) == Some(true)
    }
}

fn read(file: &Path) -> OutsideFile {
    match std::fs::read_to_string(file) {
        Ok(text) => OutsideFile::Text(text),
        Err(_) => OutsideFile::Missing,
    }
}

/// Where a path of the project leads, without `.` and `..`.
#[must_use]
pub fn full_path(root: &str, path: &str) -> PathBuf {
    let mut clean = PathBuf::new();
    for part in Path::new(root).join(path).components() {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A project in `story`, next to `shared` with a few files.
    fn folders(name: &str) -> PathBuf {
        let base =
            std::env::temp_dir().join(format!("brink-outside-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for (path, text) in [
            ("story/main.ink", "main"),
            ("shared/inn.ink", "inn"),
            ("shared/rooms/hall.ink", "hall"),
            ("shared/secret.txt", "secret"),
        ] {
            let path = base.join(path);
            std::fs::create_dir_all(path.parent().expect("a folder")).expect("can create");
            std::fs::write(path, text).expect("can write");
        }
        base
    }

    fn shown(path: &Path) -> String {
        path.to_str().expect("UTF-8").to_owned()
    }

    fn text(text: &str) -> OutsideFile {
        OutsideFile::Text(text.to_owned())
    }

    #[test]
    fn a_folder_is_closed_until_the_author_opens_it() {
        let base = folders("ask");
        let (root, shared) = (shown(&base.join("story")), shown(&base.join("shared")));
        let folder = || shared.clone();
        let mut answers = OutsideAnswers::default();
        let asks = OutsideFile::Ask { folder: folder() };
        assert_eq!(answers.find(&root, "../shared/inn.ink"), asks);

        answers.set(&root, &shared, false);
        let refused = OutsideFile::Refused { folder: folder() };
        assert_eq!(answers.find(&root, "../shared/inn.ink"), refused);

        answers.set(&root, &shared, true);
        assert_eq!(answers.find(&root, "../shared/inn.ink"), text("inn"));
        assert_eq!(
            answers.find(&root, "../shared/rooms/hall.ink"),
            text("hall")
        );
        // The nearest answer counts.
        answers.set(&root, &shown(&base.join("shared/rooms")), false);
        let hall = answers.find(&root, "../shared/rooms/hall.ink");
        assert!(matches!(hall, OutsideFile::Refused { .. }), "{hall:?}");

        // Another project has to ask for itself.
        let other = shown(&base.join("other"));
        assert!(matches!(
            answers.find(&other, "../shared/inn.ink"),
            OutsideFile::Ask { .. }
        ));
    }

    #[test]
    fn only_story_files_that_exist_are_asked_about() {
        let base = folders("missing");
        let root = shown(&base.join("story"));
        let mut answers = OutsideAnswers::default();
        for path in [
            "../shared/in",
            "../shared/inn.in",
            "../shared/secret.txt",
            "../shared",
        ] {
            assert_eq!(answers.find(&root, path), OutsideFile::Missing, "{path}");
        }
        answers.set(&root, &shown(&base.join("shared")), true);
        let secret = answers.find(&root, "../shared/secret.txt");
        assert_eq!(secret, OutsideFile::Missing);
    }

    #[test]
    fn a_path_back_into_the_project_needs_no_answer() {
        let base = folders("back");
        let root = shown(&base.join("story"));
        let answers = OutsideAnswers::default();
        assert_eq!(answers.find(&root, "../story/main.ink"), text("main"));
    }
}
