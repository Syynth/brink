//! File ▸ Export Story… and File ▸ Export XLIFF….
//!
//! An export is made from the saved files, so what is given to an engine or a
//! translator is never something that exists only in an editor. With unsaved
//! edits the author is asked to save first.

use std::path::{Path, PathBuf};

use brink_gpui_model::export::{ExportKind, Exported};
use brink_gpui_model::query::{QueryKind, QueryResult};
use brink_gpui_shell::notify::{Severity, notify};
use gpui::{
    App, AppContext as _, AsyncWindowContext, Context, PromptButton, PromptLevel, Task, WeakEntity,
    Window,
};

use crate::Studio;
use crate::closing;

/// Where an export goes, asked with a file name to start from. `None` if the
/// author changed their mind.
type Chosen = Task<Option<PathBuf>>;

fn label(kind: ExportKind) -> &'static str {
    match kind {
        ExportKind::Story => "Export Story",
        ExportKind::Xliff => "Export XLIFF",
    }
}

fn default_name(kind: ExportKind, root: &Path, entry: &str) -> String {
    match kind {
        ExportKind::Story => {
            let folder = root.file_name().unwrap_or("story".as_ref());
            format!("{}.inkb", folder.to_string_lossy())
        }
        ExportKind::Xliff => {
            let entry = Path::new(entry).file_stem().unwrap_or("story".as_ref());
            format!("{}.xlf", entry.to_string_lossy())
        }
    }
}

fn write(path: &Path, exported: &Exported) -> std::io::Result<()> {
    std::fs::write(path, &exported.bytes)?;
    if let Some(dialect) = &exported.dialect {
        std::fs::write(path.with_extension("dialect.json"), dialect)?;
    }
    Ok(())
}

impl Studio {
    /// Export, with the system's dialog for where to put it.
    pub(crate) fn export(&mut self, kind: ExportKind, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.project.read(cx).root().to_path_buf();
        let choose = move |name: &str, cx: &mut App| {
            let chosen = cx.prompt_for_new_path(&root, Some(name));
            cx.background_spawn(async move { chosen.await.ok()?.ok()? })
        };
        self.export_to(kind, choose, window, cx);
    }

    fn export_to(
        &mut self,
        kind: ExportKind,
        choose: impl FnOnce(&str, &mut App) -> Chosen + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let outcome = run(kind, choose, &this, cx).await;
            let (severity, message) = match outcome {
                Ok(None) => return,
                Ok(Some(path)) => (Severity::Success, format!("Exported to {}", path.display())),
                Err(why) => (Severity::Error, format!("{} failed: {why}", label(kind))),
            };
            let _ = cx.update(|window, cx| notify(severity, "export", message, window, cx));
        })
        .detach();
    }

    fn compile_export(&self, kind: ExportKind, cx: &App) -> Task<Result<Exported, String>> {
        let query = self.project.read(cx).query(QueryKind::Export(kind), cx);
        cx.background_spawn(async move {
            match query.await {
                Ok(QueryResult::Export(exported)) => *exported,
                _ => Err("the project isn't open any more".to_owned()),
            }
        })
    }
}

/// Export, and return the file it went to, or nothing if the author called it
/// off.
async fn run(
    kind: ExportKind,
    choose: impl FnOnce(&str, &mut App) -> Chosen,
    studio: &WeakEntity<Studio>,
    cx: &mut AsyncWindowContext,
) -> Result<Option<PathBuf>, String> {
    let closed = |_| "the project was closed".to_owned();
    // First, because nobody needs to save for a story that doesn't compile.
    let compiling = studio.update(cx, |studio, cx| studio.compile_export(kind, cx));
    let mut exported = compiling.map_err(closed)?.await?;

    let unsaved = studio.update(cx, |studio, cx| studio.project.read(cx).dirty_paths());
    let unsaved = unsaved.map_err(closed)?;
    if !unsaved.is_empty() {
        let conflicts = studio.update(cx, |studio, cx| {
            let conflicts = studio.project.read(cx).conflicts();
            conflicts.map(str::to_owned).collect::<Vec<_>>()
        });
        let conflicts = conflicts.map_err(closed)?;
        if !conflicts.is_empty() {
            return Err(format!(
                "{} also changed on disk. Choose which version to keep, then try again",
                conflicts.join(", ")
            ));
        }
        let answer = cx.update(|window, cx| {
            window.prompt(
                PromptLevel::Info,
                &save_first(&unsaved),
                Some(&format!(
                    "{}\n\nAn export is made from the saved files.",
                    closing::listed(&unsaved)
                )),
                &[
                    PromptButton::ok("Save and Export"),
                    PromptButton::cancel("Cancel"),
                ],
                cx,
            )
        });
        if answer.map_err(closed)?.await != Ok(0) {
            return Ok(None);
        }
        let saving = studio.update_in(cx, |studio, window, cx| studio.save_dirty(window, cx));
        let failed = saving.map_err(closed)?.await;
        if let Some((path, why)) = failed.first() {
            return Err(format!("{path} could not be saved: {why}"));
        }
        // Saving can change a file, by fixing or formatting it.
        let compiling = studio.update(cx, |studio, cx| studio.compile_export(kind, cx));
        exported = compiling.map_err(closed)?.await?;
    }

    let chosen = studio.update(cx, |studio, cx| {
        let root = studio.project.read(cx).root().to_path_buf();
        choose(&default_name(kind, &root, &exported.entry), cx)
    });
    let Some(path) = chosen.map_err(closed)?.await else {
        return Ok(None);
    };
    write(&path, &exported).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Some(path))
}

fn save_first(unsaved: &[String]) -> String {
    match unsaved {
        [one] => format!("Save {one} first?"),
        many => format!("Save these {} files first?", many.len()),
    }
}

/// On the real [`Studio`] (see `crate::harness`).
#[cfg(test)]
mod driven {
    use std::time::Duration;

    use gpui::{AnyWindowHandle, Entity};

    use super::*;
    use crate::harness::{Harness, scratch_dir};

    fn open(h: &mut Harness, name: &str, text: &str) -> (PathBuf, AnyWindowHandle, Entity<Studio>) {
        let root = scratch_dir(name);
        std::fs::write(
            root.join("brink.toml"),
            "[project]\nentry = \"story.ink\"\n",
        )
        .expect("config");
        std::fs::write(root.join("story.ink"), text).expect("story");
        let window = h.open(&root);
        let studio = h.studio(window).expect("open");
        let ready = h.settle_until(Duration::from_secs(30), |h| {
            h.read(|cx| studio.read(cx).project.read(cx).has_analyzed())
        });
        assert!(ready, "the project never analyzed");
        (root, window, studio)
    }

    fn edit(h: &mut Harness, studio: &Entity<Studio>, text: &str) {
        h.update(|cx| {
            let project = studio.read(cx).project.clone();
            project.update(cx, |project, cx| {
                assert!(project.edit("story.ink", text.to_owned(), None, cx));
            });
        });
    }

    /// Export to `to`, and wait for `done`.
    fn export(
        h: &mut Harness,
        (window, studio): (AnyWindowHandle, &Entity<Studio>),
        (kind, to): (ExportKind, &Path),
        mut done: impl FnMut(&mut Harness) -> bool,
    ) {
        let to = to.to_path_buf();
        h.update(|cx| {
            let choose = move |_: &str, _: &mut App| Task::ready(Some(to));
            let started = window.update(cx, |_, window, cx| {
                studio.update(cx, |studio, cx| studio.export_to(kind, choose, window, cx));
            });
            started.expect("the window is open");
        });
        assert!(h.settle_until(Duration::from_secs(30), |h| done(h)));
    }

    fn last_notice(h: &mut Harness) -> String {
        let notices = h.read(|cx| brink_gpui_shell::notify::Notifications::get(cx));
        notices
            .last()
            .map(|n| n.message.to_string())
            .unwrap_or_default()
    }

    #[test]
    fn an_export_saves_first_and_only_when_allowed() {
        let mut h = Harness::new();
        let (root, window, studio) = open(&mut h, "export-saves", "Old.\n");
        edit(&mut h, &studio, "New.\n");
        let to = root.join("out.xlf");
        let job = (ExportKind::Xliff, to.as_path());

        export(&mut h, (window, &studio), job, |h| h.prompt().is_some());
        let prompt = h.prompt().expect("just seen");
        assert_eq!(prompt.message, "Save story.ink first?");
        h.answer("Cancel");
        assert!(!to.exists());
        let on_disk = || std::fs::read_to_string(root.join("story.ink")).expect("the story");
        assert_eq!(on_disk(), "Old.\n");

        export(&mut h, (window, &studio), job, |h| h.prompt().is_some());
        h.answer("Save and Export");
        assert!(h.settle_until(Duration::from_secs(30), |_| to.exists()));
        assert_eq!(on_disk(), "New.\n");
        let text = std::fs::read_to_string(&to).expect("the export");
        assert!(text.contains("New.") && !text.contains("Old."), "{text}");
    }

    #[test]
    fn a_story_that_does_not_compile_is_not_exported_or_saved() {
        let mut h = Harness::new();
        let (root, window, studio) = open(&mut h, "export-broken", "Old.\n");
        edit(&mut h, &studio, "-> nowhere\n");
        let to = root.join("out.inkb");
        let job = (ExportKind::Story, to.as_path());
        export(&mut h, (window, &studio), job, |h| {
            last_notice(h).contains("doesn't compile")
        });
        assert!(h.prompt().is_none(), "there is nothing to save for");
        assert!(!to.exists());

        edit(&mut h, &studio, "Old.\n");
        export(&mut h, (window, &studio), job, |_| to.exists());
        let story = std::fs::read(&to).expect("the export");
        brink_format::read_inkb(&story).expect("a compiled story");
    }

    #[test]
    fn a_file_that_also_changed_on_disk_is_settled_first() {
        let mut h = Harness::new();
        let (root, window, studio) = open(&mut h, "export-conflict", "Old.\n");
        edit(&mut h, &studio, "Mine.\n");
        std::fs::write(root.join("story.ink"), "Theirs.\n").expect("rewrite");
        let project = h.read(|cx| studio.read(cx).project.clone());
        let changed = ["story.ink".to_owned()];
        h.update(|cx| project.update(cx, |project, cx| project.disk_changed(&changed, cx)));
        let to = root.join("out.inkb");
        let job = (ExportKind::Story, to.as_path());
        export(&mut h, (window, &studio), job, |h| {
            last_notice(h).contains("Choose which version to keep")
        });
        assert!(!to.exists());
    }
}
