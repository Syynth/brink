//! What the studio asks the author while they work: whether the story may
//! include files from a folder outside the project's, and which version to keep
//! of a file that was edited here and also changed on disk.
//!
//! A bar under the title bar rather than a dialog, because neither has to be
//! answered now. Until it is, such an `INCLUDE` is an error, and the author's
//! own text stays in the editor.

use brink_gpui_shell::settings::AppSettings;
use brink_gpui_shell::settings_modal::{Segment, setting_row, setting_segments};
use gpui::prelude::*;
use gpui::{App, Context, Entity, IntoElement, Render, SharedString, Window, div, px};
use gpui_component::button::Button;
use gpui_component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};

use crate::project::Project;

/// The questions that aren't answered yet. It takes no room if there are none.
pub struct QuestionBar {
    project: Entity<Project>,
}

impl QuestionBar {
    pub fn new(project: Entity<Project>, cx: &mut Context<Self>) -> Self {
        cx.observe(&project, |_, _, cx| cx.notify()).detach();
        Self { project }
    }
}

type Answer = Box<dyn Fn(&mut Project, &mut Context<Project>)>;

/// One question, with its answers from left to right.
fn question(
    id: &str,
    text: String,
    hint: &'static str,
    answers: [(&'static str, Answer); 2],
    project: &Entity<Project>,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    let buttons = answers.into_iter().enumerate().map(|(i, (label, answer))| {
        let project = project.clone();
        let id = SharedString::from(format!("answer-{i}-{id}"));
        Button::new(id)
            .label(label)
            .small()
            .outline()
            .on_click(move |_, _, cx| project.update(cx, |project, cx| answer(project, cx)))
    });
    h_flex()
        .w_full()
        .px_3()
        .py_2()
        .gap_4()
        .border_b_1()
        .border_color(theme.border)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().text_sm().text_color(theme.foreground).child(text))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(hint),
                ),
        )
        .child(h_flex().flex_shrink_0().gap_2().children(buttons))
}

impl Render for QuestionBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let project = self.project.read(cx);
        let folders = project.asked_folders().map(|folder| {
            let answer = |allowed: bool| -> Answer {
                let folder = folder.to_owned();
                Box::new(move |project, cx| project.answer_outside_folder(&folder, allowed, cx))
            };
            question(
                folder,
                format!("This story includes files from another folder: {folder}"),
                "If you allow it, this project can read the .ink files in it, but not change them.",
                [("Allow", answer(true)), ("Don't Allow", answer(false))],
                &self.project,
                cx,
            )
        });
        let conflicts = project.conflicts().map(|path| {
            let (mine, disk) = (path.to_owned(), path.to_owned());
            let mine: Answer = Box::new(move |project, cx| project.keep_mine(&mine, cx));
            let disk: Answer = Box::new(move |project, cx| project.revert(&disk, cx));
            question(
                path,
                format!("{path} changed on disk while you had unsaved edits."),
                "Your text is still in the editor. Keep Mine replaces the version on disk when you save; Use Disk drops your edits.",
                [("Keep Mine", mine), ("Use Disk", disk)],
                &self.project,
                cx,
            )
        });
        let questions: Vec<_> = folders
            .map(IntoElement::into_any_element)
            .chain(conflicts.map(IntoElement::into_any_element))
            .collect();
        // Many files can change at once, and the editor still needs room.
        v_flex()
            .id("questions")
            .w_full()
            .flex_shrink_0()
            .max_h(px(180.))
            .overflow_y_scroll()
            .bg(cx.theme().secondary)
            .children(questions)
    }
}

/// Settings ▸ Outside Folders: the answers about the open project's folders.
/// They are kept on this computer, so a downloaded project can't allow itself.
pub struct OutsideFoldersSection {
    project: Entity<Project>,
}

impl OutsideFoldersSection {
    pub fn new(project: Entity<Project>, cx: &mut Context<Self>) -> Self {
        cx.observe(&project, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<AppSettings>(|_, cx| cx.notify())
            .detach();
        Self { project }
    }
}

impl Render for OutsideFoldersSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let folders = self.project.read(cx).outside_folders(cx);
        let none = folders.is_empty().then(|| {
            div().text_xs().text_color(cx.theme().muted_foreground).child(
                "A folder is listed here once this story includes an .ink file from outside its own folder.",
            )
        });
        let rows: Vec<_> = folders
            .into_iter()
            .map(|(folder, answer)| {
                let segment = |label: &'static str, allowed: bool| {
                    let (project, name) = (self.project.clone(), folder.clone());
                    Segment {
                        id: format!("outside-{allowed}-{folder}").into(),
                        label: label.into(),
                        on: answer == Some(allowed),
                        choose: Box::new(move |_, _, cx| {
                            project.update(cx, |project, cx| {
                                project.answer_outside_folder(&name, allowed, cx);
                            });
                        }),
                    }
                };
                let segments = vec![segment("Allow", true), segment("Don't Allow", false)];
                setting_row(
                    folder.clone(),
                    "Whether this project can read the .ink files in this folder. It can't change them.",
                    setting_segments(segments, cx),
                    cx,
                )
                .into_any_element()
            })
            .collect();
        v_flex().w_full().children(none).children(rows)
    }
}

/// On the real `Studio` (see `crate::harness`).
#[cfg(test)]
mod driven {
    use std::path::Path;
    use std::time::Duration;

    use super::*;
    use crate::harness::{Harness, scratch_dir};

    const WAIT: Duration = Duration::from_secs(30);

    fn open(h: &mut Harness, root: &Path) -> Entity<Project> {
        let window = h.open(root);
        let studio = h.studio(window).expect("open");
        let project = h.read(|cx| studio.read(cx).project.clone());
        let ready = h.settle_until(WAIT, |h| h.read(|cx| project.read(cx).has_analyzed()));
        assert!(ready, "the project never analyzed");
        project
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().expect("in a folder")).expect("can make folders");
        std::fs::write(path, text).expect("can write");
    }

    #[test]
    fn a_story_reads_an_outside_folder_once_the_author_allows_it() {
        const SHARED: &str = "../shared/a.ink";
        let mut h = Harness::new();
        // The studio opens the real folder, and a Mac's temporary one is a link.
        let base = scratch_dir("outside-folder");
        let base = base.canonicalize().expect("the folder exists");
        let root = base.join("story");
        write(
            &root.join("brink.toml"),
            "[project]\nentry = \"main.ink\"\n",
        );
        write(
            &root.join("main.ink"),
            "INCLUDE ../shared/a.ink\n-> shared\n",
        );
        write(
            &base.join("shared/a.ink"),
            "=== shared ===\nOne.\n-> DONE\n",
        );
        let project = open(&mut h, &root);
        let errors =
            |h: &mut Harness| h.read(|cx| project.read(cx).diagnostics_for("main.ink").len());
        let asked: Vec<String> = h.read(|cx| {
            project
                .read(cx)
                .asked_folders()
                .map(str::to_owned)
                .collect()
        });
        let folder = base.join("shared").to_string_lossy().into_owned();
        assert_eq!(asked, std::slice::from_ref(&folder));
        assert!(errors(&mut h) > 0);

        h.update(|cx| {
            project.update(cx, |project, cx| {
                project.answer_outside_folder(&folder, true, cx);
            });
        });
        assert!(h.settle_until(WAIT, |h| errors(h) == 0));
        h.read(|cx| {
            let project = project.read(cx);
            assert_eq!(project.asked_folders().count(), 0);
            assert_eq!(project.outside_files().collect::<Vec<_>>(), [SHARED]);
            assert_eq!(project.outside_folders(cx), [(folder.clone(), Some(true))]);
            // It isn't one of the project's files, so nothing can write to it.
            assert!(project.is_read_only(SHARED));
            assert!(!project.files().contains(&SHARED.to_owned()));
        });
        h.update(|cx| {
            project.update(cx, |project, cx| {
                assert!(!project.edit(SHARED, "Mine.\n".to_owned(), None, cx));
            });
        });

        // Another program can change it, and the story follows.
        write(
            &base.join("shared/a.ink"),
            "=== renamed ===\nTwo.\n-> DONE\n",
        );
        let followed = h.settle_until(WAIT, |h| {
            h.advance(Duration::from_millis(250));
            errors(h) > 0
        });
        assert!(followed, "the change on disk never arrived");
    }

    #[test]
    fn a_file_changed_on_both_sides_keeps_the_version_the_author_picks() {
        let mut h = Harness::new();
        let root = scratch_dir("both-sides");
        write(
            &root.join("brink.toml"),
            "[project]\nentry = \"main.ink\"\n",
        );
        write(&root.join("main.ink"), "Old.\n");
        let project = open(&mut h, &root);
        // Both sides change, and the watcher is told by hand.
        let clash = |h: &mut Harness, mine: &str, theirs: &str| {
            write(&root.join("main.ink"), theirs);
            h.update(|cx| {
                project.update(cx, |project, cx| {
                    assert!(project.edit("main.ink", mine.to_owned(), None, cx));
                    project.disk_changed(&["main.ink".to_owned()], cx);
                    assert_eq!(project.conflicts().collect::<Vec<_>>(), ["main.ink"]);
                });
            });
        };
        let on_disk = || std::fs::read_to_string(root.join("main.ink")).expect("the story");

        clash(&mut h, "Mine.\n", "Theirs.\n");
        h.update(|cx| {
            project.update(cx, |project, cx| {
                project.keep_mine("main.ink", cx);
                assert_eq!(project.conflicts().count(), 0);
                assert!(project.is_dirty("main.ink"));
                assert!(project.save("main.ink", cx).is_empty());
            });
        });
        assert_eq!(on_disk(), "Mine.\n");

        clash(&mut h, "Mine again.\n", "Theirs again.\n");
        h.update(|cx| {
            project.update(cx, |project, cx| {
                project.revert("main.ink", cx);
                assert_eq!(project.conflicts().count(), 0);
                assert!(!project.is_dirty("main.ink"));
                assert_eq!(project.loaded_source("main.ink"), Some("Theirs again.\n"));
            });
        });
        assert_eq!(on_disk(), "Theirs again.\n");
    }
}
