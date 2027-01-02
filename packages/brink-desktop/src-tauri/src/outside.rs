//! Story files outside the project's folder, which a story can only include if
//! the author allows it (`docs/live-project-plan.md`).
//!
//! The answers are kept on this computer, by project. Nothing in a project can
//! allow itself to read a folder, and one that the author allowed for a project
//! isn't open to the next one.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

/// The author's answers, by the folder of the project and then by the folder
/// that was asked about. An answer is about the folders inside it too.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Answers(BTreeMap<String, BTreeMap<String, bool>>);

/// What there is for an `INCLUDE` of a file outside the project's folder.
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum OutsideFile {
    Text {
        text: String,
    },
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

/// A folder that the author was asked about.
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct OutsideFolder {
    pub folder: String,
    pub allowed: bool,
}

impl Answers {
    /// The answers in a file. There are none in one that can't be read, so the
    /// author is asked again.
    pub fn load(file: &Path) -> Self {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        serde_json::from_str(&text).unwrap_or_default()
    }

    pub fn set(&mut self, root: &str, folder: &str, allowed: bool) {
        let project = self.0.entry(root.to_owned()).or_default();
        project.insert(folder.to_owned(), allowed);
    }

    pub fn of(&self, root: &str) -> Vec<OutsideFolder> {
        let folders = self.0.get(root).into_iter().flatten();
        let folders = folders.map(|(folder, allowed)| OutsideFolder {
            folder: folder.clone(),
            allowed: *allowed,
        });
        folders.collect()
    }

    /// The answer for a file: the one about the nearest folder that it's in.
    fn about(&self, root: &str, file: &Path) -> Option<bool> {
        let project = self.0.get(root)?;
        let mut folders = file.ancestors().skip(1);
        folders.find_map(|folder| project.get(folder.to_str()?).copied())
    }

    /// Look up what `path` leads to, which starts at the project's folder.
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
    pub fn allow(&self, root: &str, path: &str) -> bool {
        self.about(root, &full_path(root, path)) == Some(true)
    }
}

fn read(file: &Path) -> OutsideFile {
    match std::fs::read_to_string(file) {
        Ok(text) => OutsideFile::Text { text },
        Err(_) => OutsideFile::Missing,
    }
}

/// Where a path of the project leads, without `.` and `..`.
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
        let text = text.to_owned();
        OutsideFile::Text { text }
    }

    #[test]
    fn a_folder_is_closed_until_the_author_opens_it() {
        let base = folders("ask");
        let (root, shared) = (shown(&base.join("story")), shown(&base.join("shared")));
        let folder = || shared.clone();
        let mut answers = Answers::default();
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
        let mut answers = Answers::default();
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
        let answers = Answers::default();
        assert_eq!(answers.find(&root, "../story/main.ink"), text("main"));
    }

    #[test]
    fn answers_survive_a_restart_but_not_a_broken_file() {
        let base = folders("file");
        let file = base.join("answers.json");
        let mut answers = Answers::default();
        answers.set("/p", "/shared", true);
        let json = serde_json::to_string(&answers).expect("can be written");
        std::fs::write(&file, json).expect("can write");
        let shared = OutsideFolder {
            folder: "/shared".to_owned(),
            allowed: true,
        };
        assert_eq!(Answers::load(&file).of("/p"), [shared]);
        std::fs::write(&file, "{").expect("can write");
        assert_eq!(Answers::load(&file).of("/p"), []);
    }
}
