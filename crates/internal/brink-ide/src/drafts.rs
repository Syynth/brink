//! Draft files — `[project] drafts` globs against the files in the story.
//!
//! The rule (decision log 2026-08-27, "reachability wins"):
//!
//! ```text
//! draft(file) := matches(file, [project] drafts) && !reachable_from_entry(file)
//! ```
//!
//! While the story has no main file, nothing is known to be unreachable, so no
//! file is a draft. Reporting every match would mark files that turn out to be
//! part of the story.

use std::collections::BTreeSet;

use brink_db::LiveProject;
use brink_environment::root_relative_key;
use brink_project_config::globs;

/// What one authored glob is actually doing.
///
/// A bare list of glob strings hides two ordinary author mistakes: a glob
/// that matches **nothing** (a typo, or a folder since renamed) looks
/// identical to one that is working, and a glob matching a file the entry
/// still reaches did not make it a draft — "reachability wins" — which
/// without this split would read as though the glob had taken effect.
///
/// Attribution, not a partition: a file matching two globs is listed under
/// both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftGlob {
    /// The glob as the author wrote it.
    pub glob: String,
    /// Matched, and outside the compile closure — actually drafts.
    pub drafts: Vec<String>,
    /// Matched, but the entry still reaches them, so they are not drafts.
    pub in_story: Vec<String>,
}

/// Per-glob attribution for the Drafts settings view (#3145).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftGlobReport {
    /// False while the story has no main file, so that nothing is known to be
    /// unreachable. Every list is then empty too, and a caller should say "not
    /// known yet" rather than "matches nothing" — those look identical in the
    /// data and mean opposite things.
    pub compiled: bool,
    /// In the order the author wrote them.
    pub globs: Vec<DraftGlob>,
}

/// The project's draft files, sorted.
#[must_use]
pub fn draft_paths(project: &LiveProject) -> Vec<String> {
    let globs = draft_glob_report(project).globs;
    let drafts: BTreeSet<String> = globs.into_iter().flat_map(|glob| glob.drafts).collect();
    drafts.into_iter().collect()
}

/// What each glob does — see [`DraftGlobReport`].
#[must_use]
pub fn draft_glob_report(project: &LiveProject) -> DraftGlobReport {
    let config = project.settings().config.as_ref();
    let globs = config.map_or(&[][..], |config| &config.drafts);
    let in_story: BTreeSet<&str> = project.story_files().collect();
    let compiled = !in_story.is_empty();
    let mut files: BTreeSet<&str> = BTreeSet::new();
    if compiled && !globs.is_empty() {
        let db = project.db();
        let own = db.file_ids().filter(|id| !db.is_library_file(*id));
        files.extend(own.filter_map(|id| db.file_path(id)));
    }
    let globs = globs.iter().map(|glob| {
        let root = project.db().native_root();
        let matched = files
            .iter()
            .filter(|path| globs::matches(&root_relative_key(root, path), glob));
        let (in_story, drafts): (Vec<&str>, Vec<&str>) =
            matched.partition(|path| in_story.contains(*path));
        let owned = |paths: Vec<&str>| paths.into_iter().map(str::to_owned).collect();
        DraftGlob {
            glob: glob.clone(),
            drafts: owned(drafts),
            in_story: owned(in_story),
        }
    });
    DraftGlobReport {
        compiled,
        globs: globs.collect(),
    }
}
