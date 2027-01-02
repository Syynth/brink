//! The story that the Player, the Program Explorer and Compiled Output show.

use std::collections::BTreeMap;
use std::sync::Arc;

use brink_db::{Change, FileId, LiveProject};
use brink_environment::{ManifestSource, OptionOverrides};
use brink_format::StoryData;

/// Why there is no story.
#[derive(Debug)]
pub(crate) enum NoStory {
    /// Nothing names the story's start (see [`start_file`]).
    NoEntry,
    /// What stops the file from compiling, one line each.
    Errors {
        entry: String,
        messages: Vec<String>,
    },
}

/// A project with no files in it, set up the way the native studio needs.
///
/// A compile always has debug info (ruled 2026-12-02). The Player's breakpoints
/// and the source lines in the Program Explorer come from it.
pub(crate) fn new_project() -> LiveProject {
    let mut project = LiveProject::new();
    project.apply([Change::Overrides(OptionOverrides {
        debug_info: true,
        host_manifest: ManifestSource::FromConfigIfLoadable,
        ..OptionOverrides::default()
    })]);
    project
}

/// Compile the project's story, and return the file it starts in with it.
///
/// A project that hasn't changed since the last time costs nothing to compile.
pub(crate) fn compile(project: &mut LiveProject) -> Result<(String, Arc<StoryData>), NoStory> {
    let entry = start_file(project).ok_or(NoStory::NoEntry)?;
    // Playing a story doesn't make a file the project's main one.
    let is_stand_in = project.main_file().is_none();
    if is_stand_in {
        project.apply([Change::MainFile(Some(entry.clone()))]);
    }
    let story = match project.compile() {
        Ok(product) => product.story.ok_or_else(|| {
            let errors = product.errors.iter();
            errors
                .map(|d| format!("{}: {}", d.code.as_str(), d.message))
                .collect()
        }),
        Err(blocked) => Err(vec![blocked.to_string()]),
    };
    if is_stand_in {
        project.apply([Change::MainFile(None)]);
    }
    match story {
        Ok(story) => Ok((entry, story)),
        Err(messages) => Err(NoStory::Errors { entry, messages }),
    }
}

/// The file the story starts in: the project's main file, else its only file,
/// else a `main.*` in its folder.
pub(crate) fn start_file(project: &LiveProject) -> Option<String> {
    project.main_file().or_else(|| {
        let mut files = own_files(project);
        files.retain(|path, _| !project.is_read_only(path));
        let mut paths = files.into_keys();
        if paths.len() == 1 {
            return paths.next();
        }
        paths.find(|path| matches!(path.as_str(), "main.ink" | "main.brink"))
    })
}

/// The files the author writes, without the standard library.
pub(crate) fn own_files(project: &LiveProject) -> BTreeMap<String, FileId> {
    let db = project.db();
    let own = db.file_ids().filter(|id| !db.is_library_file(*id));
    own.filter_map(|id| Some((db.file_path(id)?.to_owned(), id)))
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A project that has these files.
    pub(crate) fn project_of(files: &[(&str, &str)]) -> LiveProject {
        let mut project = new_project();
        for (path, text) in files {
            write(&mut project, path, text);
        }
        project
    }

    pub(crate) fn write(project: &mut LiveProject, path: &str, text: &str) {
        project.apply([Change::OnDisk {
            path: path.to_owned(),
            found: brink_db::Found::Text(text.to_owned()),
        }]);
        project.load(|_| brink_db::Found::Missing);
    }

    #[test]
    fn a_story_starts_in_the_main_file_or_the_lone_file_or_main() {
        let start = |files: &[(&str, &str)]| start_file(&project_of(files));
        let (a, b, main) = (("a.ink", ""), ("b.ink", ""), ("main.ink", ""));
        let config = ("brink.toml", "[project]\nentry = \"b.ink\"\n");
        assert_eq!(start(&[a, b, main, config]).as_deref(), Some("b.ink"));
        assert_eq!(start(&[a]).as_deref(), Some("a.ink"));
        assert_eq!(start(&[a, main]).as_deref(), Some("main.ink"));
        assert_eq!(start(&[a, b]), None);
    }

    #[test]
    fn compiling_a_stand_in_does_not_make_it_the_main_file() {
        let mut project = project_of(&[("main.ink", "Hello.\n-> DONE\n")]);
        let (entry, _) = compile(&mut project).expect("it compiles");
        assert_eq!(entry, "main.ink");
        assert_eq!(project.main_file(), None);
    }
}
