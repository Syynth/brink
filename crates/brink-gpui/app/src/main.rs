//! The GPUI-native brink studio — `docs/gpui-studio-spec.md`.
//!
//! Tier 3: the features, and the wiring. This file is the one place that
//! knows a Binder is a thing that goes in the left rail and that the two
//! modes are the manuscript (Write) and the tabbed editor (Script) — the
//! shell does not, and must not.

mod auto_close;
mod binder;
mod closing;
mod code_view;
mod compiled_output;
mod continuous;
mod document;
mod editor_menu;
mod export;
mod file_menu;
mod files;
mod fixes;
mod graph_layout;
mod gutter;
#[cfg(test)]
mod harness;
mod hover_card;
mod inkt_highlight;
mod knots;
mod landing;
mod layout_cache;
mod layout_trace;
mod manuscript_find;
mod manuscript_scroll;
mod navigation;
mod output_log;
#[cfg(feature = "perf-hud")]
mod perf_hud;
mod player;
mod player_stage;
mod problems;
mod program;
mod project;
mod questions;
mod quick_open;
mod rename;
mod saves;
mod search;
mod settings_cast;
mod settings_config;
mod settings_conventions;
mod settings_diagnostics;
mod settings_formatting;
mod settings_general;
mod settings_prose;
mod signature_help;
mod state_view;
mod sticky_lines;
mod story_graph;
mod structural;
mod symbol_menu;
#[cfg(test)]
mod synthetic;
mod tab_title;
mod todos;
mod treemap;
mod watch;
mod write_view;

use std::ops::Range;
use std::path::PathBuf;

use brink_gpui_model::export::ExportKind;
use brink_gpui_model::play::PlayCommand;
use brink_gpui_model::query::{ConvertTarget, QueryKind, QueryResult};
use brink_gpui_shell::editor_view::EditorView;
use brink_gpui_shell::icons;
use brink_gpui_shell::menus::MenuSpec;
use brink_gpui_shell::menus::Quit;
use brink_gpui_shell::region::RailSlot;
use brink_gpui_shell::settings_modal::{Scope, Section, SectionMeta};
use brink_gpui_shell::tool_window::ToolWindowSpec;
use brink_gpui_shell::workspace::{StatusCell, Workspace, WritingButton};
use gpui::{
    AnyWindowHandle, App, AppContext as _, Application, Bounds, Context, Entity, Focusable as _,
    Global, IntoElement, PromptLevel, Render, Subscription, Task, WeakEntity, Window, WindowBounds,
    WindowOptions, actions, prelude::*, px, size,
};
use gpui_component::input::RopeExt as _;
use gpui_component::{Root, TitleBar};

use crate::binder::{Binder, BinderEvent};
use crate::code_view::CodeView;
use crate::code_view::CodeViewEvent;
use crate::compiled_output::{CompiledOutputEvent, CompiledOutputView};
use crate::continuous::ContinuousView;
use crate::output_log::OutputLog;
use crate::player::{Player, PlayerEvent};
use crate::problems::{OpenProblem, Problems, ProblemsMenu};
use crate::program::{ProgramEvent, ProgramExplorer};
use crate::project::{Project, ProjectEvent};
use crate::quick_open::{QuickOpen, QuickOpenEvent};
use crate::search::{SearchEvent, SearchView};
use crate::settings_conventions::ConventionsSection;
use crate::settings_diagnostics::DiagnosticsSection;
use crate::settings_formatting::FormattingSection;
use crate::settings_general::{GeneralSection, OpenConfig};
use crate::settings_prose::ProseSection;
use crate::state_view::StateView;
use crate::todos::{OpenTodo, Todos};
use brink_gpui_shell::commands::CloseWindow;
use brink_gpui_shell::notify::{Severity, notify};

actions!(
    brink,
    [
        Save,
        /// Write the compiled story to a file, for an engine.
        ExportStory,
        /// Write the story's text to a file, for a translator.
        ExportXliff,
        /// `search.focus`: show the Search window and put the caret in it.
        SearchFocus,
        /// Jump to the declaration of the symbol under the caret.
        GoToDefinition,
        /// Every use of the symbol under the caret, as Search cards.
        FindReferences,
        /// Rename the symbol under the caret, cross-file and safe-by-default.
        RenameSymbol,
        /// The active file as `brink fmt` would write it.
        FormatDocument,
        /// Every Safe fix in the active file, to a fixpoint.
        FixAllInFile,
        /// Every Safe fix in the compilation, to a fixpoint.
        FixAllInProject,
        /// Run the story from its entry, in the Player.
        Play,
        /// Run the story again from where the last Play began.
        PlayRestart,
        /// Writing mode's sidebar: the files, and the current file's
        /// structure. From Script, go to Write with it open.
        ToggleWritingSidebar,
        /// The sidebar's second column, the current file's structure.
        ToggleStructureColumn,
        /// Show or hide the Player. In Write mode it slides in beside the
        /// manuscript and out again; in Script it is a tab, so this shows it.
        TogglePlayer,
        /// Writing mode's Read view: prose in a proportional face at full
        /// strength, the markup faded. From Script, go to Write with it on.
        ToggleReadView,
        /// Internal, while the choice is made by seeing both (decision log
        /// 2026-12-03): the manuscript scrollbar's crowded file marks
        /// stacked, or merged.
        ToggleStackedScrollbarMarks,
        /// Mark or unmark the caret's line as a breakpoint.
        ToggleBreakpoint,
        /// Forget every breakpoint in the project.
        ClearBreakpoints,
        /// Run on to the next breakpoint, choice point, or the end.
        DebugContinue,
        /// Advance one source line.
        DebugStepLine,
        /// Advance one VM instruction — the other granularity, not a
        /// finer setting of the same one (RULED 2026-08-28).
        DebugStepInstruction,
        /// Lift the selection into a new knot, leaving a tunnel call.
        ExtractToKnot,
        /// The same, as a function, leaving a call to it.
        ExtractToFunction,
        /// Turn the caret's line into plain narrative, a choice, a sticky
        /// choice, a gather, or a choice body. The five structural
        /// element types a weave line can be.
        MakeNarrative,
        MakeChoice,
        MakeStickyChoice,
        MakeGather,
        MakeChoiceBody,
        /// The compiled story's `.inkt` dump, as a read-only tab.
        OpenCompiledOutput,
        /// The story graph — knots and diverts as a picture.
        OpenStoryGraph,
        /// Go to a file, knot, stitch or label by name — `cmd-k`.
        QuickOpenGoTo,
        /// Choose a story file or a `brink.toml` and open its project in a
        /// new window (the two doors: `landing::anchor_for`).
        OpenProject,
        /// Choose a folder, scaffold `main.ink` + `brink.toml`, open it.
        NewProject,
        /// Give the editor the whole window, and give it back.
        MaximizeEditor,
        /// Take back the last file operation — a create, a rename, a
        /// delete. Not the editor's undo, which is per-document text.
        UndoFileOp,
        /// Leave a tool window and put the keyboard back in the editor.
        /// Bound to `escape` INSIDE a tool window only — every overlay
        /// means something by that key too, and each has its own context.
        FocusEditor,
        /// Close the tab you are in: the focused centre tab, else the
        /// active document. Asks first when the file has unsaved edits.
        CloseTab,
    ]
);

/// Reopen a project from the recents. Data-carrying, so each recent is
/// its own command — a palette entry, and an item in the menu bar's
/// "Open Recent" submenu — `no_json` because the path is the whole payload
/// and nothing outside the app builds one.
#[derive(Clone, PartialEq, Eq, gpui::Action)]
#[action(namespace = brink, no_json)]
struct OpenRecentProject {
    path: String,
}

/// The application root: it owns the model and the features, and hands the
/// shell its panels and views.
struct Studio {
    project: Entity<Project>,
    workspace: Entity<Workspace>,
    /// Script mode's tabbed editor — and with it the open documents.
    /// Opening a file always lands here, whichever mode is showing: in
    /// Write mode the manuscript reveals the file in place.
    code: Entity<CodeView>,
    /// Write mode's manuscript — the whole project as one scroller.
    manuscript: Entity<ContinuousView>,
    /// Write mode's occupant: the manuscript, and the Player beside it.
    write: Entity<crate::write_view::WriteView>,
    search: Entity<SearchView>,
    /// The Player: a centre tab in Script mode (made once; docked on the
    /// first Play, re-docked if its tab was closed), and a panel beside
    /// the manuscript in Write mode (`write`).
    player: Entity<Player>,
    /// The Story Graph — a centre tab on the Player's terms, made once.
    graph: Entity<crate::story_graph::StoryGraphView>,
    /// Compiled Output — the `.inkt` dump, a read-only Code-view tab on
    /// the same terms as the Player: made once, docked on first ask.
    compiled: Entity<CompiledOutputView>,
    /// The Program tool window's explorer — kept to reveal a source line's
    /// instructions in it from the editor menu.
    program: Entity<ProgramExplorer>,
    /// Quick-open while it is up. Made per opening: its items are read
    /// when it opens, so there is nothing to keep alive between times.
    quick_open: Option<(Entity<QuickOpen>, Subscription)>,
    /// An observation of the ACTIVE document's editor, for the status
    /// bar's cursor cell. The caret has no event of its own, but moving it
    /// notifies — so this is an `observe`, replaced whenever the active
    /// document changes and dropped when there is none.
    caret: Option<Subscription>,
    /// The filesystem watch, held for the window's lifetime: dropping the
    /// task stops the pump and the watcher with it.
    _watching: watch::Watching,
    /// Where this window is in closing (see [`closing`]).
    close: CloseState,
    _subscriptions: Vec<Subscription>,
}

impl Studio {
    /// `entry` is an explicit entry from the story-file door; `None` lets
    /// the project's config name it.
    fn new(
        root: PathBuf,
        entry: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let project = cx.new(Project::new);
        let workspace = cx.new(|cx| Workspace::new(window, cx));

        let binder = cx.new(|cx| Binder::new(project.clone(), window, cx));
        let problems = cx.new(|cx| Problems::new(project.clone(), window, cx));
        let todos = cx.new(|cx| Todos::new(project.clone(), window, cx));
        let search = cx.new(|cx| SearchView::new(project.clone(), window, cx));
        let code = cx.new(|cx| CodeView::new(project.clone(), window, cx));
        let player = cx.new(|cx| Player::new(project.clone(), cx));
        let program = cx.new(|cx| ProgramExplorer::new(project.clone(), cx));
        let compiled = cx.new(|cx| CompiledOutputView::new(project.clone(), window, cx));
        let graph = cx.new(|cx| crate::story_graph::StoryGraphView::new(project.clone(), cx));
        let output = cx.new(|cx| OutputLog::new(project.clone(), cx));
        let state = cx.new(|cx| StateView::new(project.clone(), player.clone(), cx));
        // The log keeps what the transcript throws away on a Restart.
        output.update(cx, |log, cx| log.watch_player(&player, cx));
        // And the Program Explorer says when the running story is on an
        // older program than the one it is showing.
        program.update(cx, |explorer, cx| explorer.watch_player(&player, cx));
        let manuscript = cx.new(|cx| ContinuousView::new(project.clone(), window, cx));
        // Write mode's crumb sits over the manuscript's text.
        let anchor = workspace.read(cx).writing_crumb_anchor();
        manuscript.update(cx, |m, _| m.set_crumb_anchor(anchor));
        // Write mode's Files column: a second Binder, files only, with its
        // own expansion and selection — every file interaction the Binder
        // has, rather than a list that behaves differently.
        let write_files = cx.new(|cx| Binder::new(project.clone(), window, cx).files_only("FILES"));
        let write = cx.new(|cx| {
            crate::write_view::WriteView::new(
                project.clone(),
                manuscript.clone(),
                player.clone(),
                write_files.clone(),
                cx,
            )
        });
        // W5: the structure column's toggle lives in the Files header.
        {
            use gpui_component::{Sizable as _, button::ButtonVariants as _};
            let write = write.downgrade();
            write_files.update(cx, |files, cx| {
                files.set_header_accessory(
                    std::rc::Rc::new(move |_, cx| {
                        let open = write
                            .upgrade()
                            .is_some_and(|w| w.read(cx).is_structure_open());
                        let write = write.clone();
                        gpui_component::button::Button::new("write-structure-toggle")
                            .ghost()
                            .xsmall()
                            .icon(if open {
                                gpui_component::IconName::PanelRightClose
                            } else {
                                gpui_component::IconName::PanelRightOpen
                            })
                            .tooltip(if open {
                                "Hide the file's structure"
                            } else {
                                "Show the file's structure"
                            })
                            .on_click(move |_, _, cx| {
                                let _ = write.update(cx, |w, cx| w.toggle_structure(cx));
                            })
                            .into_any_element()
                    }),
                    cx,
                );
            });
        }
        let general = cx.new(|cx| GeneralSection::new(project.clone(), window, cx));
        let formatting = cx.new(|cx| FormattingSection::new(project.clone(), cx));
        let diagnostics = cx.new(|cx| DiagnosticsSection::new(project.clone(), window, cx));
        let prose = cx.new(|cx| ProseSection::new(project.clone(), window, cx));
        let outside_folders =
            cx.new(|cx| questions::OutsideFoldersSection::new(project.clone(), cx));
        let questions = cx.new(|cx| questions::QuestionBar::new(project.clone(), cx));
        let conventions = cx.new(|cx| ConventionsSection::new(project.clone(), window, cx));
        let cast = cx.new(|cx| settings_cast::CastSection::new(project.clone(), window, cx));

        workspace.update(cx, |workspace, cx| {
            workspace.set_banner(questions);
            // The Project scope: the shell owns the App sections, and this
            // crate owns `brink.toml` — the studio's sections, in its order.
            workspace.add_settings_section(Section::new(
                SectionMeta::new(
                    "general",
                    Scope::Project,
                    "General",
                    &[
                        "brink.toml",
                        "entry",
                        "conventions",
                        "dialect",
                        "types",
                        "drafts",
                        "config",
                    ],
                ),
                general.clone(),
            ));
            workspace.add_settings_section(Section::new(
                SectionMeta::new(
                    "outside-folders",
                    Scope::App,
                    "Outside Folders",
                    &["include", "shared", "allow", "permission", "read-only"],
                ),
                outside_folders,
            ));
            workspace.add_settings_section(Section::new(
                SectionMeta::new(
                    "formatting",
                    Scope::Project,
                    "Formatting",
                    &[
                        "indent",
                        "spaces",
                        "tabs",
                        "width",
                        "fmt",
                        "format",
                        "whitespace",
                    ],
                ),
                formatting.clone(),
            ));
            workspace.add_settings_section(Section::new(
                SectionMeta::new(
                    "diagnostics",
                    Scope::Project,
                    "Diagnostics",
                    &[
                        "lints", "warnings", "errors", "todo", "suppress", "allow", "deny", "fix",
                    ],
                ),
                diagnostics.clone(),
            ));
            workspace.add_settings_section(Section::new(
                SectionMeta::new(
                    "prose",
                    Scope::Project,
                    "Prose",
                    &[
                        "spelling",
                        "spellcheck",
                        "grammar",
                        "dictionary",
                        "dialect",
                        "british",
                        "american",
                        "typo",
                    ],
                ),
                prose.clone(),
            ));
            workspace.add_settings_section(Section::new(
                SectionMeta::new(
                    "conventions",
                    Scope::Project,
                    "Conventions",
                    &[
                        "dialogue",
                        "dialect",
                        "cue",
                        "speaker",
                        "screenplay",
                        "teach",
                        "rules",
                        "character",
                    ],
                ),
                conventions.clone(),
            ));
            workspace.add_settings_section(Section::new(
                SectionMeta::new(
                    "cast",
                    Scope::Project,
                    "Cast",
                    &[
                        "speaker",
                        "character",
                        "colour",
                        "color",
                        "player",
                        "cue",
                        "name",
                    ],
                ),
                cast.clone(),
            ));
            workspace.add_tool_window(
                ToolWindowSpec::new("binder", "Binder", RailSlot::LEFT_UPPER)
                    .icon(icons::BrinkIcon::TreeFolder)
                    .size(px(260.))
                    .open(),
                binder.clone(),
                window,
                cx,
            );
            // Beside the Binder in the left dock — the second tab there,
            // which is what made the rail tab-aware.
            workspace.add_tool_window(
                ToolWindowSpec::new("search", "Search", RailSlot::LEFT_UPPER)
                    .icon(icons::BrinkIcon::Find)
                    .size(px(320.)),
                search.clone(),
                window,
                cx,
            );
            workspace.add_tool_window(
                // Lower-left: with no bottom rail, this is what addresses
                // the bottom dock (`docs/gpui-studio-spec.md` §4.1).
                ToolWindowSpec::new("problems", "Problems", RailSlot::LEFT_LOWER)
                    .icon(icons::BrinkIcon::WarningMark)
                    .size(px(160.))
                    .open(),
                problems.clone(),
                window,
                cx,
            );
            // Beside Problems in the lower-left dock: the second tab there.
            workspace.add_tool_window(
                ToolWindowSpec::new("todos", "TODOs", RailSlot::LEFT_LOWER)
                    .icon(icons::BrinkIcon::Todo)
                    .size(px(160.)),
                todos.clone(),
                window,
                cx,
            );
            // Third tab in the lower-left dock: the studio's Output /
            // compile log (`docs/studio-shell-spec.md` §4) — the timings
            // and the errors that have no file and span to sit on.
            workspace.add_tool_window(
                ToolWindowSpec::new("output", "Output", RailSlot::LEFT_LOWER)
                    .icon(icons::BrinkIcon::Doc)
                    .size(px(160.)),
                output.clone(),
                window,
                cx,
            );
            // The right dock's first occupant: the compiled program, a tall
            // tree that wants the side rather than the bottom.
            workspace.add_tool_window(
                ToolWindowSpec::new("program", "Program", RailSlot::RIGHT_UPPER)
                    .icon(icons::BrinkIcon::Doc)
                    .size(px(380.)),
                program.clone(),
                window,
                cx,
            );
            // Under the Program Explorer in the right dock: the debugger
            // pane, which reads the same session the Player runs.
            workspace.add_tool_window(
                ToolWindowSpec::new("state", "State", RailSlot::RIGHT_UPPER)
                    .icon(icons::BrinkIcon::Knot)
                    .size(px(380.)),
                state.clone(),
                window,
                cx,
            );
            // The two modes (decision log 2026-10-03). Registered before
            // the project opens so the manuscript is subscribed when the
            // files land.
            let code_focus = code.read(cx).focus_handle(cx);
            let manuscript_focus = manuscript.read(cx).focus_handle(cx);
            workspace.set_view_occupant(EditorView::Script, code.clone().into(), code_focus, cx);
            workspace.set_view_occupant(
                EditorView::Write,
                write.clone().into(),
                manuscript_focus,
                cx,
            );
            // The app's own commands go through the same registry as the
            // shell's, so the palette and the menu list them.
            workspace.register_command("File", "Save", Save, Some("cmd-s"), cx);
            workspace.register_command("File", "Close Tab", CloseTab, Some("cmd-w"), cx);
            // Studio: "Search: Find in Files", Mod-Shift-F (VS Code precedent).
            workspace.register_command(
                "Search",
                "Find in Files",
                SearchFocus,
                Some("cmd-shift-f"),
                cx,
            );
            // Navigation (INVENTORY §0 item 1). Cmd-click goes through the
            // editor's own provider + `show_document` hook; the keyboard
            // commands resolve the focused editor here, because gpui-base's
            // `GoToDefinition` action only follows a target a Cmd-hover has
            // already resolved.
            workspace.register_command("Go", "Go to Definition", GoToDefinition, Some("f12"), cx);
            workspace.register_command(
                "Go",
                "Find References",
                FindReferences,
                Some("shift-f12"),
                cx,
            );
            workspace.register_command("Refactor", "Rename Symbol", RenameSymbol, Some("f2"), cx);
            workspace.register_command(
                "Refactor",
                "Code Actions",
                gpui_component::input::ToggleCodeActions,
                Some("cmd-."),
                cx,
            );
            workspace.register_command(
                "Refactor",
                "Format Document",
                FormatDocument,
                Some("alt-shift-f"),
                cx,
            );
            // Structural line conversion. Under "Line" rather than
            // "Refactor": these change what a line IS, and an author
            // reaches for them while writing, not while tidying.
            workspace.register_command("Line", "Make Narrative", MakeNarrative, None, cx);
            workspace.register_command("Line", "Make Choice", MakeChoice, Some("alt-1"), cx);
            workspace.register_command(
                "Line",
                "Make Sticky Choice",
                MakeStickyChoice,
                Some("alt-2"),
                cx,
            );
            workspace.register_command("Line", "Make Gather", MakeGather, Some("alt-3"), cx);
            workspace.register_command("Line", "Make Choice Body", MakeChoiceBody, None, cx);
            // The kit's own action, so the editor does the edit (one undo
            // step, every selection carried); bound where an editor has
            // focus, as the kit binds it.
            workspace.register_command_in(
                "Line",
                "Toggle Comment",
                gpui_component::input::ToggleComment,
                Some("cmd-/"),
                Some("Input"),
                cx,
            );
            workspace.register_command(
                "Refactor",
                "Extract to Knot\u{2026}",
                ExtractToKnot,
                None,
                cx,
            );
            workspace.register_command(
                "Refactor",
                "Extract to Function\u{2026}",
                ExtractToFunction,
                None,
                cx,
            );
            workspace.register_command("Fix", "Fix All Safe in File", FixAllInFile, None, cx);
            workspace.register_command("Fix", "Fix All Safe in Project", FixAllInProject, None, cx);
            // The find panel is the TOOLKIT's, not ours: `EditorState::new`
            // sets `searchable`, so every brink editor already carries it —
            // what was missing was a key to open it. Registering the kit's
            // own actions rather than wrapping them keeps one implementation
            // and puts them in the palette like everything else.
            workspace.register_command(
                "Find",
                "Find in File",
                gpui_component::input::Search,
                Some("cmd-f"),
                cx,
            );
            workspace.register_command(
                "Find",
                "Replace in File",
                gpui_component::input::Replace,
                Some("cmd-alt-f"),
                cx,
            );
            workspace.register_command("Play", "Play", Play, Some("cmd-r"), cx);
            workspace.register_command("Play", "Restart", PlayRestart, Some("cmd-shift-r"), cx);
            // ⌘P: bring the Player out — running the story when nothing has
            // run — and put it away again (decision log 2026-10-09). Free
            // since go-to moved to ⌘K.
            workspace.register_command("Play", "Show/Hide Player", TogglePlayer, Some("cmd-p"), cx);
            // Bindable, with no default key yet (R4).
            workspace.register_command("View", "Read View", ToggleReadView, None, cx);
            workspace.register_command(
                "View",
                "Stack Crowded Scrollbar Marks (internal)",
                ToggleStackedScrollbarMarks,
                None,
                cx,
            );
            #[cfg(feature = "perf-hud")]
            workspace.register_command(
                "View",
                "Performance Overlay",
                perf_hud::TogglePerformanceOverlay,
                None,
                cx,
            );
            workspace.register_command("View", "Writing Sidebar", ToggleWritingSidebar, None, cx);
            workspace.register_command(
                "View",
                "Writing Sidebar: Structure Column",
                ToggleStructureColumn,
                None,
                cx,
            );
            // Write mode's title bar: Read, then Play — the same actions
            // the palette and the keys run. (The story's name is set once
            // the project has opened and has a root.)
            let reading = manuscript.downgrade();
            let playing = write.downgrade();
            let sidebar = write.downgrade();
            workspace.set_writing_buttons(
                vec![
                    // W4: right of the traffic lights, on the bare page too.
                    WritingButton {
                        id: "writing-sidebar",
                        label: "Sidebar".into(),
                        icon: gpui_component::IconName::PanelLeft,
                        action: Box::new(ToggleWritingSidebar),
                        primary: false,
                        leading: true,
                        lit: Some(std::rc::Rc::new(move |cx: &App| {
                            sidebar
                                .upgrade()
                                .is_some_and(|w| w.read(cx).is_sidebar_open())
                        })),
                    },
                    WritingButton {
                        id: "writing-read",
                        label: "Read View".into(),
                        icon: gpui_component::IconName::BookOpen,
                        action: Box::new(ToggleReadView),
                        primary: false,
                        leading: false,
                        lit: Some(std::rc::Rc::new(move |cx: &App| {
                            reading.upgrade().is_some_and(|m| m.read(cx).is_read())
                        })),
                    },
                    // The Player's toggle, as the sidebar's is: out, it
                    // is filled; a second click puts it away. `cmd-r` is
                    // still Play, which also brings it out.
                    WritingButton {
                        id: "writing-play",
                        label: "Player".into(),
                        icon: gpui_component::IconName::Play,
                        action: Box::new(TogglePlayer),
                        primary: true,
                        leading: false,
                        lit: Some(std::rc::Rc::new(move |cx: &App| {
                            playing
                                .upgrade()
                                .is_some_and(|w| w.read(cx).is_player_open())
                        })),
                    },
                ],
                cx,
            );
            workspace.register_command(
                "Debug",
                "Toggle Breakpoint",
                ToggleBreakpoint,
                Some("f9"),
                cx,
            );
            workspace.register_command(
                "Debug",
                "Clear All Breakpoints",
                ClearBreakpoints,
                None,
                cx,
            );
            workspace.register_command("Debug", "Continue", DebugContinue, Some("f5"), cx);
            workspace.register_command("Debug", "Step", DebugStepLine, Some("f10"), cx);
            workspace.register_command(
                "Debug",
                "Step Instruction",
                DebugStepInstruction,
                Some(STEP_INSTRUCTION_KEY),
                cx,
            );
            workspace.register_command("Program", "Compiled Output", OpenCompiledOutput, None, cx);
            workspace.register_command("Program", "Story Graph", OpenStoryGraph, None, cx);
            // ⌘K, not cmd-p (decision log 2026-10-08): one go-to over
            // files, knots, stitches and labels.
            workspace.register_command("Go", "Go to\u{2026}", QuickOpenGoTo, Some("cmd-k"), cx);
            workspace.register_command(
                "View",
                "Maximize Editor",
                MaximizeEditor,
                Some("cmd-shift-e"),
                cx,
            );
            workspace.register_command("File", "New Project\u{2026}", NewProject, None, cx);
            workspace.register_command(
                "File",
                "Open Project\u{2026}",
                OpenProject,
                Some("cmd-shift-o"),
                cx,
            );
            // One entry per remembered project, listed newest first. The
            // project THIS window opened is not among them: it is
            // remembered after this runs, so a window never offers to
            // reopen itself.
            //
            // Their own group, so the menu bar can make them a submenu; the
            // palette reads them as "Open Recent: harbour (stories)" just as
            // it did when the prefix was in the title.
            for path in brink_gpui_shell::settings::AppSettings::get(cx).recents {
                let title = recent_label(&path);
                let action = OpenRecentProject { path };
                workspace.register_command("Open Recent", title, action, None, cx);
            }
            workspace.register_command_in(
                "Go",
                "Back to the Editor",
                FocusEditor,
                Some("escape"),
                Some(brink_gpui_shell::tool_window::TOOL_WINDOW_CONTEXT),
                cx,
            );
            workspace.register_command("File", "Export Story\u{2026}", ExportStory, None, cx);
            workspace.register_command("File", "Export XLIFF\u{2026}", ExportXliff, None, cx);
            workspace.register_command("File", "Undo File Operation", UndoFileOp, None, cx);
            workspace.register_command(
                "File",
                "Close Project",
                CloseWindow,
                Some("cmd-shift-w"),
                cx,
            );
            workspace.register_command("File", "Quit", Quit, Some("cmd-q"), cx);
            // The menu bar (`brink_gpui_shell::menus`): which of the groups
            // above go in which menu. Groups, never commands — a command
            // registered into a group is in the bar with no edit here, and
            // a group left out still gets a menu of its own. The shell adds
            // the App, Window and Help menus around these.
            workspace.set_menu_layout(
                vec![
                    MenuSpec::new("File").group("File").submenu("Open Recent"),
                    // Line conversion is writing, not tidying (see its
                    // registration), so it stays with the text.
                    MenuSpec::new("Edit")
                        .text_editing()
                        .group("Find")
                        .group("Search")
                        .submenu("Line"),
                    MenuSpec::new("View").group("View").submenu("Theme"),
                    MenuSpec::new("Go").group("Go"),
                    MenuSpec::new("Refactor").group("Refactor").group("Fix"),
                    MenuSpec::new("Story")
                        .group("Play")
                        .group("Debug")
                        .group("Program"),
                ],
                cx,
            );
            // After every tool window is registered: their `open()`
            // defaults decide the first run, and a saved shape overrides
            // them (`Workspace::apply_layout`).
            let saved = brink_gpui_shell::settings::AppSettings::get(cx).layout;
            workspace.apply_layout(&saved, window, cx);
        });

        // The remembered scrolls and open tabs, but only if they belong
        // to THIS project:
        // a scroll is per-file, and a path means a different place in a
        // different tree. Restored before the project opens, so the first
        // document to appear already lands where it was left.
        {
            let saved = brink_gpui_shell::settings::AppSettings::get(cx).layout;
            let root = root.display().to_string();
            if saved.scroll_root.as_deref() == Some(root.as_str()) {
                code.update(cx, |code, _| code.set_scroll_state(saved.scroll));
                // And Write mode's place (#3689), put back once the files
                // have arrived and the section there has laid out.
                if let Some(anchor) = saved.manuscript {
                    manuscript.update(cx, |m, cx| m.restore_anchor_at_open(anchor, cx));
                }
            }
        }

        // Persist the shape on quit. The toolkit fires `LayoutChanged` on
        // every step of a drag and asks subscribers to debounce; a quit
        // hook needs no timer and no debounce, and the shape a person
        // wants back is the one they left, not each frame of getting
        // there. Toggling a tool window or switching view writes too (see
        // `save_layout` in the handlers), so a crash loses at most an
        // unfinished drag.
        //
        // The hook reads the studio it is handed rather than capturing its
        // parts: a detached quit hook lives as long as the app, so a captured
        // `Entity` would keep a closed window's project, editors and worker
        // thread alive until quit (found by the headless harness's leak
        // check).
        cx.on_app_quit(|this: &mut Studio, cx: &mut Context<Studio>| {
            let documents = document_state(&this.project, &this.code, &this.manuscript, cx);
            Workspace::save_layout(&this.workspace, Some(documents), cx);
            async move {}
        })
        .detach();

        let on_project = cx.subscribe_in(
            &project,
            window,
            |this, _, event: &ProjectEvent, window, cx| match event {
                // The open timing, the load warnings and an open failure
                // all land in the Output log, which subscribes to the same
                // events — this handler is only the window's own reaction.
                ProjectEvent::Opened { .. } => {
                    this.open_initial(window, cx);
                    this.refresh_status(cx);
                    this.refresh_title(window, cx);
                }
                // An edit to `brink.toml` can rename the project.
                ProjectEvent::Analyzed => {
                    this.refresh_status(cx);
                    this.refresh_title(window, cx);
                }
                // The file set moving changes the status bar's file count.
                ProjectEvent::FilesChanged => this.refresh_status(cx),
                // A change nobody in the studio made: said out loud, and
                // kept in the Output log, which subscribes to the same
                // event. A conflict is a warning because it is the one
                // case where the author has work the disk disagrees with.
                ProjectEvent::DiskChanged(reports) => {
                    for report in reports {
                        let (severity, text) = match report {
                            crate::project::DiskReport::Reloaded(path) => (
                                Severity::Info,
                                format!("{path} changed on disk \u{2014} reloaded."),
                            ),
                            crate::project::DiskReport::Conflicted(path) => (
                                Severity::Warning,
                                format!(
                                    "{path} changed on disk while you had unsaved edits. \
                                     Your text was kept; choose a version above."
                                ),
                            ),
                            crate::project::DiskReport::Vanished { path, dirty } => (
                                if *dirty {
                                    Severity::Warning
                                } else {
                                    Severity::Info
                                },
                                if *dirty {
                                    format!(
                                        "{path} was deleted on disk, and you had unsaved edits."
                                    )
                                } else {
                                    format!("{path} was deleted on disk.")
                                },
                            ),
                            crate::project::DiskReport::Appeared(path) => {
                                (Severity::Info, format!("{path} appeared on disk."))
                            }
                        };
                        notify(severity, "project", text, window, cx);
                    }
                }
                ProjectEvent::GrammarChecked { outcome, .. } => {
                    let (severity, text) = grammar_checked_notice(outcome);
                    notify(severity, "prose", text, window, cx);
                }
                ProjectEvent::OpenFailed(_)
                | ProjectEvent::SourceChanged { .. }
                | ProjectEvent::BreakpointsChanged
                | ProjectEvent::ProseChanged
                | ProjectEvent::ProseOptionsChanged
                | ProjectEvent::Saved
                | ProjectEvent::SaveFailed { .. } => {}
            },
        );
        let on_binder = cx.subscribe_in(
            &binder,
            window,
            |this, binder, event: &BinderEvent, window, cx| {
                let BinderEvent::Open { path, offset } = event else {
                    this.on_outline(event, window, cx);
                    return;
                };
                this.open(path, offset.map(|o| o..o), window, cx);
                // The manuscript's per-file editors do not scroll — its list
                // does — so revealing a file there is a separate move from
                // opening its document.
                this.manuscript.update(cx, |manuscript, cx| {
                    manuscript.reveal(path, cx);
                });
                // Revealing an offset focuses the editor, which would kill
                // the Binder's own arrow-key navigation after the first
                // click. A panel click opens the document but keeps focus in
                // the panel — Zed's project-panel behaviour, and the
                // studio's.
                let handle = binder.read(cx).focus_handle(cx);
                window.focus(&handle, cx);
            },
        );
        let on_player = cx.subscribe_in(
            &player,
            window,
            |this, _, event: &PlayerEvent, window, cx| {
                match event {
                    PlayerEvent::Navigate { path, span } => {
                        this.show(path, span.clone(), window, cx);
                    }
                    // Following never opens or selects a tab: the Player
                    // is a centre tab beside the documents, so doing
                    // either would hide the Player behind the source it
                    // is following. In the manuscript it scrolls, which
                    // is where following shows best; in Code view it
                    // moves the caret of an already-open document, which
                    // lands in view when the group is split.
                    PlayerEvent::Follow { path, span } => {
                        this.follow(path, span.clone(), window, cx);
                    }
                    // A debug stop: put the author's eye on the line the
                    // story is halted on. Follow rather than navigate —
                    // the keyboard stays where it was, so F10 keeps
                    // stepping instead of typing into the source.
                    PlayerEvent::Stopped { path, line } => {
                        if let Some(span) = this.line_span(path, *line, cx) {
                            this.follow(path, span, window, cx);
                        }
                    }
                    // `Log` is the Output window's business.
                    PlayerEvent::Log { .. } => {}
                    // Write mode's pane listens for its own close.
                    PlayerEvent::Close => {}
                    // A hover's peek, in the manuscript only: Code view's
                    // tabs have no NOW to come back to.
                    PlayerEvent::Peek { path, span, choice } => {
                        if this.workspace.read(cx).editor_view(cx) == EditorView::Write {
                            this.manuscript
                                .update(cx, |m, cx| m.peek_span(path, span.clone(), *choice, cx));
                        }
                    }
                    PlayerEvent::PeekEnd { now } => {
                        let now = now.clone();
                        this.manuscript.update(cx, |m, cx| m.end_peek(now, cx));
                    }
                    PlayerEvent::OpenSettings => {
                        this.workspace.update(cx, |workspace, cx| {
                            workspace.open_settings(Some("player"), window, cx);
                        });
                    }
                }
            },
        );
        // The status bar carries the story state, and the Player changes it
        // without an event of its own — so observe the entity.
        let on_player_state = cx.observe(&player, |this: &mut Self, player, cx| {
            this.refresh_status(cx);
            // The manuscript marks where the story has been.
            let trail = player.read(cx).trail();
            this.manuscript
                .update(cx, |manuscript, cx| manuscript.set_trail(trail, cx));
        });
        // The Player's strip drops Step and Step Instruction in Write mode
        // (line breakpoints only, ruled 2026-10-09), so it tracks the view.
        let on_view = cx.observe(&workspace, {
            let player = player.clone();
            move |_: &mut Self, workspace, cx| {
                let writing = workspace.read(cx).editor_view(cx) == EditorView::Write;
                player.update(cx, |player, cx| player.set_write_mode(writing, cx));
            }
        });
        let on_compiled = cx.subscribe_in(
            &compiled,
            window,
            |this, _, event: &CompiledOutputEvent, window, cx| match event {
                CompiledOutputEvent::Navigate { path, span } => {
                    this.show(path, span.clone(), window, cx);
                }
                CompiledOutputEvent::NoSource => {
                    notify(
                        Severity::Info,
                        "studio",
                        "That row carries no source location.",
                        window,
                        cx,
                    );
                }
            },
        );
        // A node click opens its declaration, on the same road every
        // other panel's navigation takes.
        let on_graph = cx.subscribe_in(
            &graph,
            window,
            |this, _, event: &crate::story_graph::StoryGraphEvent, window, cx| match event {
                crate::story_graph::StoryGraphEvent::Navigate { path, span } => {
                    this.show(path, span.clone(), window, cx);
                }
                crate::story_graph::StoryGraphEvent::Outline(event) => {
                    this.on_outline(event, window, cx);
                }
            },
        );
        let on_program = cx.subscribe_in(
            &program,
            window,
            |this, _, event: &ProgramEvent, window, cx| match event {
                ProgramEvent::Navigate { path, span } => {
                    this.show(path, span.clone(), window, cx);
                }
                ProgramEvent::OpenCompiledOutput => {
                    this.open_compiled_output(&OpenCompiledOutput, window, cx);
                }
                ProgramEvent::NoInstructions { path, line } => {
                    notify(
                        Severity::Info,
                        "program",
                        format!("No compiled instructions for {path}:{}.", line + 1),
                        window,
                        cx,
                    );
                }
            },
        );
        let on_problem = cx.subscribe_in(
            &problems,
            window,
            |this, _, event: &OpenProblem, window, cx| {
                this.open(&event.path, Some(event.span.clone()), window, cx);
            },
        );
        let on_problem_menu = cx.subscribe_in(
            &problems,
            window,
            |this, _, event: &ProblemsMenu, window, cx| match event {
                ProblemsMenu::Suppress { path, scope, code } => {
                    this.suppress(path, *scope, code, window, cx);
                }
                ProblemsMenu::Configure { prose } => {
                    let section = if *prose { "prose" } else { "diagnostics" };
                    this.workspace.update(cx, |workspace, cx| {
                        workspace.open_settings(Some(section), window, cx);
                    });
                }
            },
        );
        // An Output row that names a file opens it — a failed save, a
        // config warning. A row that names no place is not clickable.
        let on_log_row = cx.subscribe_in(
            &output,
            window,
            |this, _, event: &crate::output_log::OpenLogRow, window, cx| {
                this.open(&event.path, None, window, cx);
            },
        );
        let on_todo = cx.subscribe_in(&todos, window, |this, _, event: &OpenTodo, window, cx| {
            this.open(&event.path, Some(event.span.clone()), window, cx);
        });
        let on_search = cx.subscribe_in(
            &search,
            window,
            |this, _, event: &SearchEvent, window, cx| {
                let SearchEvent::Reveal { path, span } = event;
                this.open(path, Some(span.clone()), window, cx);
            },
        );
        // A document's navigation raises where to go; the tabs are this
        // view's to open.
        let on_code = cx.subscribe_in(
            &code,
            window,
            |this, _, event: &CodeViewEvent, window, cx| match event {
                CodeViewEvent::Navigate { path, span } => {
                    this.open(path, Some(span.clone()), window, cx);
                }
                CodeViewEvent::ActiveChanged => {
                    this.watch_caret(cx);
                    this.refresh_status(cx);
                    // The tabs moved: opened, closed, or a different one
                    // showing. Written now rather than only on quit, so a
                    // kill loses nothing — `settings::update` compares
                    // before writing, so this is cheap to say often.
                    this.save_documents(cx);
                }
            },
        );
        // "Open brink.toml" in the General section: the text is a
        // document, so the section hands over to Code view.
        let on_general = cx.subscribe_in(
            &general,
            window,
            |this, _, event: &OpenConfig, window, cx| {
                this.workspace
                    .update(cx, |workspace, cx| workspace.close_settings(window, cx));
                this.open(&event.0, None, window, cx);
            },
        );

        // Watching starts with the project: a change made outside the
        // studio between opening a file and saving it was invisible, and
        // the next save simply overwrote it.
        let watching = watch::start(project.clone(), root.clone(), cx);
        project.update(cx, |project, _| project.open(root, entry));

        // Keys have somewhere to land from the first frame.
        let workspace_focus = workspace.read(cx).focus_handle(cx);
        window.focus(&workspace_focus, cx);

        // The platform's close (the red button, a Windows caption) asks
        // here first; `false` keeps the window while the prompt is up.
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            this.update(cx, |studio, cx| studio.should_close(window, cx))
                .unwrap_or(true)
        });
        // Quit asks every project window, so it needs to find them all.
        let me = (window.window_handle(), cx.weak_entity());
        cx.default_global::<OpenStudios>().0.push(me);
        // The title bar's Play is ringed while the Player is out; the
        // panel's own close button changes that, so the bar is redrawn.
        // The title bar draws three things off Write mode's state: the ring
        // on Play, the sidebar's strip under the traffic lights, and the
        // caret's knot › stitch. All three move without a title-bar event
        // of their own, so the bar is told whenever the view changes.
        let on_write = cx.observe(&write, |this, write, cx| {
            let (strip, crumb) = {
                let write = write.read(cx);
                (write.sidebar_strip(), write.crumb(cx))
            };
            this.workspace.update(cx, |workspace, cx| {
                workspace.set_writing_sidebar(strip, cx);
                workspace.set_writing_crumb(crumb, cx);
                cx.notify();
            });
        });
        let on_write_event = cx.subscribe_in(
            &write,
            window,
            |this, _, event: &crate::write_view::WriteEvent, window, cx| match event {
                crate::write_view::WriteEvent::Outline(event) => {
                    this.on_outline(event, window, cx);
                }
                crate::write_view::WriteEvent::OpenInScript { path } => {
                    this.workspace.update(cx, |workspace, cx| {
                        workspace.require_editor_view(EditorView::Script, cx);
                    });
                    this.open(path, None, window, cx);
                }
            },
        );
        // The Files column's own events. Everything but Open is what the
        // Binder asks for anywhere; Open is Write mode's: a file the
        // manuscript holds is revealed in it, and anything else (`std`,
        // `brink.toml`) can only be shown by Script mode, so it goes there.
        let on_write_files = cx.subscribe_in(
            &write_files,
            window,
            |this, files, event: &BinderEvent, window, cx| {
                let BinderEvent::Open { path, offset } = event else {
                    this.on_outline(event, window, cx);
                    return;
                };
                if this.manuscript.read(cx).holds(path) {
                    this.manuscript.update(cx, |m, cx| match offset {
                        Some(at) => m.reveal_span(path, *at..*at, cx),
                        None => m.reveal(path, cx),
                    });
                } else {
                    this.workspace.update(cx, |workspace, cx| {
                        workspace.require_editor_view(EditorView::Script, cx);
                    });
                    this.open(path, offset.map(|o| o..o), window, cx);
                }
                // A click keeps the keyboard in the tree, as the Binder's do.
                let handle = files.read(cx).focus_handle(cx);
                window.focus(&handle, cx);
            },
        );

        Self {
            project,
            workspace,
            code,
            manuscript,
            write,
            search,
            player,
            compiled,
            program: program.clone(),
            graph,
            quick_open: None,
            caret: None,
            _watching: watching,
            close: CloseState::default(),
            _subscriptions: vec![
                on_write,
                on_write_event,
                on_write_files,
                on_project,
                on_binder,
                on_player,
                on_player_state,
                on_view,
                on_program,
                on_compiled,
                on_graph,
                on_problem,
                on_problem_menu,
                on_todo,
                on_log_row,
                on_search,
                on_code,
                on_general,
            ],
        }
    }

    /// Open the project's entry, or its first file when it names none.
    fn open_initial(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The tabs that were open last time, if they were this project's
        // and they still exist. A file that has since been deleted or
        // renamed is SKIPPED, not opened empty: the studio would be
        // showing a document for something that is not there.
        let restored = self.restore_tabs(window, cx);
        if restored {
            return;
        }
        let first = {
            let project = self.project.read(cx);
            project
                .entry()
                .map(str::to_owned)
                .or_else(|| project.files().first().cloned())
        };
        if let Some(path) = first {
            self.open(&path, None, window, cx);
        }
    }

    /// Write the open tabs and their scrolls into the settings.
    fn save_documents(&self, cx: &mut App) {
        let documents = document_state(&self.project, &self.code, &self.manuscript, cx);
        Workspace::save_layout(&self.workspace, Some(documents), cx);
    }

    /// Reopen the remembered tabs. Returns whether any opened — `false`
    /// falls back to the entry, which is also what a first run gets.
    fn restore_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let saved = brink_gpui_shell::settings::AppSettings::get(cx).layout;
        let root = self.project.read(cx).root().display().to_string();
        if saved.scroll_root.as_deref() != Some(root.as_str()) {
            return false;
        }
        let known: Vec<String> = {
            let project = self.project.read(cx);
            saved
                .open_files
                .iter()
                .filter(|path| project.loaded_source(path).is_some())
                .cloned()
                .collect()
        };
        if known.is_empty() {
            return false;
        }
        for path in &known {
            self.open(path, None, window, cx);
        }
        // Last, so it ends up showing: opening a tab selects it.
        if let Some(active) = saved.active_file.filter(|a| known.contains(a)) {
            self.open(&active, None, window, cx);
        }
        true
    }

    /// Open a file in Code view, or select it if it is already open, and
    /// optionally reveal a span inside it. `brink.toml` included: it is a
    /// document like any other here (unlike the web studio, which routes
    /// it to Settings — the maintainer's call for the native one,
    /// 2026-09-05); its form lives in Settings ▸ General.
    /// `Studio::open`, packaged for a module that writes text and then
    /// wants the author looking at it — `knots`, today. The studio owns
    /// how a document is opened; the writer owns what was written.
    fn reveal_fn(&self, cx: &mut Context<Self>) -> knots::Reveal {
        let studio = cx.entity();
        std::rc::Rc::new(
            move |path: &str, at: usize, window: &mut Window, cx: &mut App| {
                let path = path.to_owned();
                studio.update(cx, |this, cx| {
                    this.open(&path, Some(at..at), window, cx);
                });
            },
        )
    }

    fn open(
        &mut self,
        path: &str,
        span: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.code
            .update(cx, |code, cx| code.open(path, span, window, cx));
    }

    /// `search.focus`: show the window (open, never toggle) and focus the
    /// query — the studio's `ensureToolWindowOpen` + `requestSearchFocus`.
    fn search_focus(&mut self, _: &SearchFocus, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace.update(cx, |workspace, cx| {
            workspace.open_tool_window("search", window, cx)
        });
        self.search
            .update(cx, |search, cx| search.focus_query(window, cx));
    }

    /// The editor a navigation command acts on: the manuscript's focused
    /// section in Write mode, else Script mode's active document.
    /// The editor menu's "Check Grammar with Apple Intelligence": the
    /// worker reads the focused editor's text as it is now, and asks the
    /// model about the prose its selection touches. The answer arrives as
    /// `ProjectEvent::GrammarChecked`, seconds later.
    fn check_grammar(
        &mut self,
        _: &editor_menu::CheckGrammar,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(site) = self.focused_site(window, cx) else {
            return;
        };
        let (rope, selection) = {
            let state = site.editor.read(cx);
            (state.text().clone(), state.selected_range())
        };
        crate::document::seed_edit(
            &site.project,
            &site.path,
            &rope,
            site.editor.entity_id(),
            cx,
        );
        site.project.update(cx, |project, _| {
            project.check_grammar(&site.path, selection.start, selection.end);
        });
        notify(
            Severity::Info,
            "prose",
            "Checking grammar with Apple Intelligence\u{2026}",
            window,
            cx,
        );
    }

    fn focused_site(&self, window: &Window, cx: &gpui::App) -> Option<navigation::EditorSite> {
        let view = self.workspace.read(cx).editor_root().read(cx).view();
        if view == EditorView::Write {
            return self.manuscript.read(cx).focused_section(window, cx);
        }
        self.code
            .read(cx)
            .active_document()
            .map(|doc| doc.read(cx).site())
    }

    /// Show `span` of `path` the way the current mode shows things: a tab
    /// in Script, a scroll in the manuscript.
    fn show(
        &mut self,
        path: &str,
        span: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = self.workspace.read(cx).editor_root().read(cx).view();
        if view == EditorView::Write {
            self.manuscript
                .update(cx, |manuscript, cx| manuscript.reveal_span(path, span, cx));
        } else {
            self.open(path, Some(span), window, cx);
        }
    }

    /// Follow-in-editor's reveal — see `CodeView::reveal_if_open` for why
    /// it is deliberately quieter than `show`.
    fn follow(
        &mut self,
        path: &str,
        span: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = self.workspace.read(cx).editor_root().read(cx).view();
        if view == EditorView::Write {
            self.manuscript.update(cx, |manuscript, cx| {
                manuscript.player_follow(path, span, cx)
            });
        } else {
            self.code.update(cx, |code, cx| {
                code.reveal_if_open(path, span, window, cx);
            });
        }
    }

    fn go_to_definition(
        &mut self,
        _: &GoToDefinition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(site) = self.focused_site(window, cx) else {
            return;
        };
        let found = navigation::definition(&site, cx);
        cx.spawn_in(window, async move |this, cx| {
            let Some(loc) = found.await else {
                let _ = cx.update(|window, cx| {
                    notify(
                        Severity::Info,
                        "studio",
                        "No definition for the symbol under the caret.",
                        window,
                        cx,
                    );
                });
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.show(&loc.path, loc.start as usize..loc.end as usize, window, cx);
            });
        })
        .detach();
    }

    fn find_references(&mut self, _: &FindReferences, window: &mut Window, cx: &mut Context<Self>) {
        let Some(site) = self.focused_site(window, cx) else {
            return;
        };
        let found = navigation::find_references(&site, cx);
        let search = self.search.clone();
        let workspace = self.workspace.clone();
        cx.spawn_in(window, async move |_, cx| {
            let Some((name, refs)) = found.await else {
                let _ = cx.update(|window, cx| {
                    notify(
                        Severity::Info,
                        "studio",
                        "No references for the symbol under the caret.",
                        window,
                        cx,
                    );
                });
                return;
            };
            let _ = cx.update(|window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.open_tool_window("search", window, cx);
                });
                search.update(cx, |search, cx| search.show_references(name, &refs, cx));
            });
        })
        .detach();
    }

    fn rename_symbol(&mut self, _: &RenameSymbol, window: &mut Window, cx: &mut Context<Self>) {
        let Some(site) = self.focused_site(window, cx) else {
            return;
        };
        let prepared = navigation::prepare_rename(&site, cx);
        cx.spawn_in(window, async move |_, cx| {
            let prepared = prepared.await;
            let Some((range, current)) = prepared else {
                let _ = cx.update(|window, cx| {
                    notify(
                        Severity::Info,
                        "studio",
                        "Nothing renameable under the caret.",
                        window,
                        cx,
                    );
                });
                return;
            };
            let _ = cx.update(|window, cx| {
                rename::prompt(site.project, site.path, range.start, current, window, cx);
            });
        })
        .detach();
    }

    fn fix_all_in_file(&mut self, _: &FixAllInFile, window: &mut Window, cx: &mut Context<Self>) {
        let Some(site) = self.focused_site(window, cx) else {
            return;
        };
        fixes::fix_all(
            &self.project,
            brink_gpui_model::fixes::FixScope::File(site.path.to_string()),
            window,
            cx,
        );
    }

    fn fix_all_in_project(
        &mut self,
        _: &FixAllInProject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        fixes::fix_all(
            &self.project,
            brink_gpui_model::fixes::FixScope::Project,
            window,
            cx,
        );
    }

    fn extract_to_knot(&mut self, _: &ExtractToKnot, window: &mut Window, cx: &mut Context<Self>) {
        self.extract(false, window, cx);
    }

    fn extract_to_function(
        &mut self,
        _: &ExtractToFunction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.extract(true, window, cx);
    }

    /// Lift the focused editor's SELECTION into a knot or a function. The
    /// op snaps to whole lines itself, so a partial selection is fine; an
    /// empty one is not, and says so rather than extracting nothing.
    fn extract(&mut self, function: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(site) = self.focused_site(window, cx) else {
            return;
        };
        let span: std::ops::Range<usize> = site.editor.read(cx).selected_range();
        if span.is_empty() {
            notify(
                Severity::Info,
                "refactor",
                "Select the lines to extract first.",
                window,
                cx,
            );
            return;
        }
        structural::extract(
            self.project.clone(),
            site.path.to_string(),
            span,
            function,
            window,
            cx,
        );
    }

    fn make_narrative(&mut self, _: &MakeNarrative, window: &mut Window, cx: &mut Context<Self>) {
        self.convert_line(ConvertTarget::Narrative, window, cx);
    }

    fn make_choice(&mut self, _: &MakeChoice, window: &mut Window, cx: &mut Context<Self>) {
        self.convert_line(ConvertTarget::Choice { sticky: false }, window, cx);
    }

    fn make_sticky_choice(
        &mut self,
        _: &MakeStickyChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.convert_line(ConvertTarget::Choice { sticky: true }, window, cx);
    }

    fn make_gather(&mut self, _: &MakeGather, window: &mut Window, cx: &mut Context<Self>) {
        self.convert_line(ConvertTarget::Gather, window, cx);
    }

    fn make_choice_body(
        &mut self,
        _: &MakeChoiceBody,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.convert_line(ConvertTarget::ChoiceBody, window, cx);
    }

    /// Turn the focused editor's caret line into `target`. The sigil
    /// arithmetic is the worker's (`brink-ide`'s `convert_element`), which
    /// reads the line's real structural context; this only asks, applies
    /// and reports.
    fn convert_line(&mut self, target: ConvertTarget, window: &mut Window, cx: &mut Context<Self>) {
        let Some(site) = self.focused_site(window, cx) else {
            return;
        };
        let path = site.path.to_string();
        let offset = {
            let state = site.editor.read(cx);
            let position = state.cursor_position();
            u32::try_from(state.text().position_to_offset(&position)).unwrap_or(0)
        };
        let query = self.project.read(cx).query(
            QueryKind::ConvertLine {
                path: path.clone(),
                offset,
                target,
            },
            cx,
        );
        let project = self.project.clone();
        cx.spawn_in(window, async move |_, cx| {
            let edit = match query.await {
                Ok(QueryResult::LineEdit(Some(edit))) => edit,
                _ => {
                    let _ = cx.update(|window, cx| {
                        notify(
                            Severity::Info,
                            "studio",
                            "This line cannot become that.",
                            window,
                            cx,
                        );
                    });
                    return;
                }
            };
            let _ = cx.update(|_window, cx| {
                project.update(cx, |project, cx| {
                    let Some(source) = project.loaded_source(&path).map(str::to_owned) else {
                        return;
                    };
                    let from = (edit.from as usize).min(source.len());
                    let to = (edit.to as usize).clamp(from, source.len());
                    let next = format!("{}{}{}", &source[..from], edit.insert, &source[to..]);
                    project.edit(&path, next, None, cx);
                });
            });
        })
        .detach();
    }

    fn format_document(&mut self, _: &FormatDocument, window: &mut Window, cx: &mut Context<Self>) {
        let Some(site) = self.focused_site(window, cx) else {
            return;
        };
        let project = self.project.clone();
        let format = Self::format_files(&project, vec![site.path.to_string()], cx);
        cx.spawn_in(window, async move |_, cx| {
            let formatted = format.await;
            let _ = cx.update(|window, cx| {
                if formatted == 0 {
                    notify(Severity::Info, "studio", "Already formatted.", window, cx);
                }
            });
        })
        .detach();
    }

    /// Format each of `paths` in turn and write the result into the
    /// project; resolves to how many files changed. Formatting is a worker
    /// query, so this is sequential and asynchronous — a save that formats
    /// first waits on it.
    fn format_files(project: &Entity<Project>, paths: Vec<String>, cx: &mut App) -> Task<usize> {
        let queries: Vec<(String, Task<anyhow::Result<QueryResult>>)> = paths
            .into_iter()
            .map(|path| {
                let query = project
                    .read(cx)
                    .query(QueryKind::Format { path: path.clone() }, cx);
                (path, query)
            })
            .collect();
        let project = project.clone();
        cx.spawn(async move |cx| {
            let mut changed = 0;
            for (path, query) in queries {
                if let Ok(QueryResult::Formatted(Some(text))) = query.await {
                    project.update(cx, |project, cx| {
                        if project.edit(&path, text, None, cx) {
                            changed += 1;
                        }
                    });
                }
            }
            changed
        })
    }

    /// Save every dirty file — whichever editor it was changed in. With
    /// "Format on save" on, every dirty file is formatted first, so what is
    /// written is what the editors then show.
    fn save(&mut self, _: &Save, window: &mut Window, cx: &mut Context<Self>) {
        // A failure is already reported: `save_all` emits `SaveFailed`,
        // which the Output log shows. Only closing needs the list back.
        self.save_dirty(window, cx).detach();
    }

    /// What `Save` does, answering which writes failed — the close and
    /// quit prompts' "Save" must not close over a file it could not write.
    fn save_dirty(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Vec<(String, std::io::Error)>> {
        self.save_dirty_in(None, window, cx)
    }

    /// [`Self::save_dirty`], for every dirty file or for `only` that one —
    /// closing a tab saves its file and nothing else.
    fn save_dirty_in(
        &mut self,
        only: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Vec<(String, std::io::Error)>> {
        let settings = brink_gpui_shell::settings::AppSettings::get(cx);
        let project = self.project.clone();
        // Both are per-FILE and scoped to what is dirty: saving must not
        // rewrite a file the author has not touched.
        let dirty = match only {
            Some(path) if project.read(cx).is_dirty(path) => vec![path.to_owned()],
            Some(_) => Vec::new(),
            None => project.read(cx).dirty_paths(),
        };
        let only = only.map(str::to_owned);
        let write = move |project: &Entity<Project>, cx: &mut App| match &only {
            Some(path) => project.update(cx, |project, cx| project.save(path, cx)),
            None => write_all(project, cx),
        };
        if !settings.format_on_save && !settings.fix_on_save {
            return Task::ready(write(&project, cx));
        }
        // Fixes first, then the formatter — so what is laid out is what
        // the fixes wrote, rather than a fix landing on formatted text and
        // leaving it unformatted again.
        let fixes: Vec<gpui::Task<usize>> = if settings.fix_on_save {
            dirty
                .iter()
                .map(|path| {
                    fixes::fix_all_quietly(
                        &project,
                        brink_gpui_model::fixes::FixScope::File(path.clone()),
                        cx,
                    )
                })
                .collect()
        } else {
            Vec::new()
        };
        let format_on_save = settings.format_on_save;
        cx.spawn_in(window, async move |_, cx| {
            for fix in fixes {
                fix.await;
            }
            if format_on_save {
                let format = cx.update(|_, cx| Self::format_files(&project, dirty, cx));
                if let Ok(format) = format {
                    format.await;
                }
            }
            cx.update(|_, cx| write(&project, cx)).unwrap_or_default()
        })
    }

    /// What the Binder and Write mode's sidebar ask of the studio, other
    /// than opening a file: each surface opens files its own way.
    fn on_outline(&mut self, event: &BinderEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            BinderEvent::Play { path } => {
                self.play_at(Some(path.clone()), window, cx);
            }
            // The file operations live in the studio, not the
            // panel: they open dialogs and they change the
            // project, and the Binder's business is the rows.
            BinderEvent::NewFile { folder } => {
                files::new_file(self.project.clone(), folder.clone(), window, cx);
            }
            BinderEvent::RenameFile { path } => {
                files::rename_file(self.project.clone(), path.clone(), window, cx);
            }
            BinderEvent::DeleteFile { paths } => {
                // Before the dialog: their editors would write
                // the files straight back on the next `cmd-s`.
                self.code.update(cx, |code, cx| {
                    for path in paths {
                        code.close_document(path, window, cx);
                    }
                });
                files::delete_files(self.project.clone(), paths.clone(), window, cx);
            }
            BinderEvent::NewFolder { folder } => {
                files::new_folder(self.project.clone(), folder.clone(), window, cx);
            }
            BinderEvent::RenameFolder { folder } => {
                files::rename_folder(self.project.clone(), folder.clone(), window, cx);
            }
            BinderEvent::DeleteFolder { folder, paths } => {
                // As for a file: their editors would write them back.
                self.code.update(cx, |code, cx| {
                    for path in paths {
                        code.close_document(path, window, cx);
                    }
                });
                files::delete_folder(self.project.clone(), folder, paths.clone(), window, cx);
            }
            BinderEvent::NewKnot { path } => {
                let reveal = self.reveal_fn(cx);
                knots::new_knot(self.project.clone(), path.clone(), reveal, window, cx);
            }
            BinderEvent::NewStitch { path, full_end } => {
                let reveal = self.reveal_fn(cx);
                knots::new_stitch(
                    self.project.clone(),
                    path.clone(),
                    *full_end,
                    reveal,
                    window,
                    cx,
                );
            }
            BinderEvent::Promote { path, knot, stitch } => {
                structural::promote(
                    self.project.clone(),
                    path.clone(),
                    knot.clone(),
                    stitch.clone(),
                    window,
                    cx,
                );
            }
            BinderEvent::Demote { path, knot, into } => {
                structural::demote(
                    self.project.clone(),
                    path.clone(),
                    knot.clone(),
                    into.clone(),
                    window,
                    cx,
                );
            }
            BinderEvent::MoveStitch {
                path,
                knot,
                stitch,
                dest,
            } => {
                structural::move_stitch(
                    self.project.clone(),
                    path.clone(),
                    knot.clone(),
                    stitch.clone(),
                    dest.clone(),
                    window,
                    cx,
                );
            }
            BinderEvent::Reorder {
                path,
                knot,
                stitch,
                up,
            } => {
                structural::reorder(
                    self.project.clone(),
                    path.clone(),
                    knot.clone(),
                    stitch.clone(),
                    *up,
                    window,
                    cx,
                );
            }
            // From a row, not a caret: the rename pipeline asks the worker
            // at the name's own offset, so no editor needs to be open.
            BinderEvent::RenameSymbol { path, offset, name } => {
                rename::prompt(
                    self.project.clone(),
                    path.clone().into(),
                    *offset,
                    name.clone(),
                    window,
                    cx,
                );
            }
            BinderEvent::Open { .. } => {}
        }
    }

    /// Put the Player on screen where the current mode keeps it: beside
    /// the manuscript in Write (W7), a centre tab in Script.
    fn show_player(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.read(cx).editor_view(cx) == EditorView::Write {
            self.write.update(cx, |write, cx| write.open_player(cx));
        } else {
            let player = self.player.clone();
            self.code
                .update(cx, |code, cx| code.show_player(&player, window, cx));
        }
    }

    /// Run the story in the Player — from the entry, or from `at` — shown
    /// where the current mode keeps it.
    fn play_at(&mut self, at: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.show_player(window, cx);
        let player = self.player.clone();
        player.update(cx, |player, cx| player.start(at, cx));
        // Play is an explicit "run it now", and the choices are numbered so
        // they can be picked by key — which needs the Player to have focus.
        // Without this the numbers were dead until you clicked the panel,
        // which is the friction the numbering exists to remove.
        let handle = player.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// Show the `.inkt` dump: dock the tab if it is not docked, then select
    /// it. Like the Player, it is a Code-view tab, so the manuscript gives
    /// way to Code first.
    fn open_compiled_output(
        &mut self,
        _: &OpenCompiledOutput,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.workspace.update(cx, |workspace, cx| {
            workspace.require_editor_view(EditorView::Script, cx);
        });
        let compiled = self.compiled.clone();
        self.code
            .update(cx, |code, cx| code.show_compiled(&compiled, window, cx));
    }

    /// Open quick-open, or close it if it is already up — the palette's
    /// own toggle behaviour, so the key that opened it also dismisses it.
    fn quick_open(&mut self, _: &QuickOpenGoTo, window: &mut Window, cx: &mut Context<Self>) {
        if self.quick_open.take().is_some() {
            cx.notify();
            return;
        }
        let project = self.project.clone();
        let picker = cx.new(|cx| QuickOpen::new(project, window, cx));
        // Where the keys were, to give them back on a dismiss: closing the
        // overlay otherwise leaves nothing focused, and the next ⌘K — or
        // any key — goes nowhere until something is clicked.
        let before = window.focused(cx);
        let subscription = cx.subscribe_in(
            &picker,
            window,
            move |this, _, event: &QuickOpenEvent, window, cx| {
                match event {
                    QuickOpenEvent::Open { path, span } => {
                        this.show(path, span.clone().unwrap_or(0..0), window, cx);
                    }
                    QuickOpenEvent::Dismiss => {
                        if let Some(before) = &before {
                            before.focus(window, cx);
                        }
                    }
                }
                this.quick_open = None;
                cx.notify();
            },
        );
        picker.update(cx, |picker, cx| picker.focus(window, cx));
        self.quick_open = Some((picker, subscription));
        cx.notify();
    }

    /// Follow the active document's caret. Dropped and remade rather than
    /// kept per document: only one document is active, and an observation
    /// of a closed one would keep it alive.
    fn watch_caret(&mut self, cx: &mut Context<Self>) {
        self.caret = None;
        let Some(document) = self.code.read(cx).active_document().cloned() else {
            return;
        };
        let editor = document.read(cx).editor().clone();
        self.caret = Some(cx.observe(&editor, |this, _, cx| this.refresh_status(cx)));
    }

    /// Write a suppression directive: on the diagnostic's line, or for the
    /// whole file. Through `Project::edit` like every other change, so the
    /// tab, the manuscript and any Search card over that file all follow
    /// it, and the worker re-analyzes — which is what makes the row leave.
    fn suppress(
        &mut self,
        path: &str,
        scope: crate::problems::Scope,
        code: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::problems::Scope;
        // The project scope is a `brink.toml` key, not a comment: written
        // through the config editor Settings uses, so it lands as Settings
        // would write it.
        if scope == Scope::Project {
            crate::settings_config::edit_config(&self.project, cx, |doc| {
                crate::settings_config::set_or_remove(doc, "lints", code, Some("allow"))
            });
            return;
        }
        let Some(source) = self.project.read(cx).loaded_source(path).map(str::to_owned) else {
            return;
        };
        let next = match scope {
            Scope::Line(line) => {
                crate::problems::suppress_line_edit(&source, line, code).map(|(at, text)| {
                    let mut out = source.clone();
                    out.insert_str(at, &text);
                    out
                })
            }
            Scope::File => crate::problems::suppress_file_source(&source, code),
            Scope::AllInFile => crate::problems::suppress_all_file_source(&source),
            Scope::Project => None,
        };
        let Some(next) = next else {
            // Already covered, or a line that is no longer there: doing
            // nothing is the honest answer, not a duplicate directive.
            return;
        };
        self.project
            .update(cx, |project, cx| project.edit(path, next, None, cx));
        // Show what was written: a silenced diagnostic that leaves without
        // a visible cause reads as the panel losing track.
        self.open(path, None, window, cx);
    }

    /// Ask for a story file or a config, then open its project in a new
    /// window.
    ///
    /// A new window rather than this one: every panel here is built around
    /// one root — the documents, the Binder's tree, the worker's session —
    /// so swapping the root under them would mean tearing all of it down
    /// and building it again, which is what opening a window does anyway.
    fn open_project(&mut self, _: &OpenProject, _: &mut Window, cx: &mut Context<Self>) {
        landing::choose_and_open(cx);
    }

    fn new_project(&mut self, _: &NewProject, _: &mut Window, cx: &mut Context<Self>) {
        landing::new_project(cx);
    }

    fn open_recent(
        &mut self,
        action: &OpenRecentProject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A recent outlives the file it names: `open_recent` drops it from
        // the list, and the reason is said here rather than nowhere.
        if let Err(error) = landing::open_recent(&action.path, cx) {
            notify(Severity::Error, "studio", error, window, cx);
        }
    }

    /// Read is a view of Write mode (W8), so from Script the gesture can
    /// only mean "show me it": go to Write, with Read on.
    fn toggle_stacked_scrollbar_marks(
        &mut self,
        _: &ToggleStackedScrollbarMarks,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let stacked = cx
            .try_global::<manuscript_scroll::StackMarks>()
            .is_some_and(|s| s.0);
        cx.set_global(manuscript_scroll::StackMarks(!stacked));
        self.manuscript.update(cx, |_, cx| cx.notify());
    }

    fn toggle_read_view(
        &mut self,
        _: &ToggleReadView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let writing = self.workspace.read(cx).editor_view(cx) == EditorView::Write;
        let on = !writing || !self.manuscript.read(cx).is_read();
        self.manuscript.update(cx, |m, cx| m.set_read(on, cx));
        if !writing {
            self.workspace
                .update(cx, |w, cx| w.set_editor_view(EditorView::Write, window, cx));
        }
        // The title bar's Read button is lit from this.
        self.workspace.update(cx, |_, cx| cx.notify());
    }

    fn maximize_editor(&mut self, _: &MaximizeEditor, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| workspace.toggle_maximize(window, cx));
    }

    /// Show the story graph — a centre tab, so the manuscript gives way
    /// to Code first, exactly as the Player and the dump do.
    fn open_story_graph(
        &mut self,
        _: &OpenStoryGraph,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.workspace.update(cx, |workspace, cx| {
            workspace.require_editor_view(EditorView::Script, cx);
        });
        let graph = self.graph.clone();
        self.code
            .update(cx, |code, cx| code.show_graph(&graph, window, cx));
    }

    /// Put the keyboard back where the writing happens. The active
    /// document if there is one, and the editor region itself if there is
    /// not — a tool window that swallowed `escape` and gave focus to
    /// nothing would be worse than not binding it.
    fn focus_editor(&mut self, _: &FocusEditor, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(document) = self.code.read(cx).active_document().cloned() {
            let handle = document.read(cx).editor().read(cx).focus_handle(cx);
            window.focus(&handle, cx);
            return;
        }
        let handle = self
            .workspace
            .read(cx)
            .editor_root()
            .read(cx)
            .focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// Take back the last create, rename or delete. Deliberately without
    /// a key: `cmd-z` is the editor's, and a chord that sometimes undid a
    /// word and sometimes brought a deleted file back would be worse than
    /// a palette entry that says what it does.
    fn undo_file_op(&mut self, _: &UndoFileOp, window: &mut Window, cx: &mut Context<Self>) {
        // The file an undo may reopen or close is the studio's business:
        // a recreated file should not be reopened behind the author's
        // back, and a file being un-created must have its tab closed
        // first or the next `cmd-s` writes it straight back.
        if let Some(crate::project::FileOp::Created { path }) =
            self.project.read(cx).undoable_file_op().cloned()
        {
            self.code
                .update(cx, |code, cx| code.close_document(&path, window, cx));
        }
        let undone = self
            .project
            .update(cx, |project, cx| project.undo_file_op(cx));
        match undone {
            Ok(done) => notify(
                Severity::Success,
                "files",
                format!("Undid {done}."),
                window,
                cx,
            ),
            Err(err) => notify(Severity::Warning, "files", format!("{err}"), window, cx),
        }
    }

    /// `cmd-w`. The tab holding the keyboard first — the Player, Compiled
    /// Output and the Story Graph are tabs too — then the active document.
    /// The manuscript has no tabs,
    /// and closing a file it cannot show would be closing something out of
    /// sight, so there it does nothing.
    fn close_tab(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.read(cx).editor_view(cx) == EditorView::Write {
            return;
        }
        let singletons = [
            (
                self.player.entity_id(),
                self.player.read(cx).is_docked(),
                self.player.read(cx).focus_handle(cx),
            ),
            (
                self.compiled.entity_id(),
                self.compiled.read(cx).is_docked(),
                self.compiled.read(cx).focus_handle(cx),
            ),
            (
                self.graph.entity_id(),
                self.graph.read(cx).is_docked(),
                self.graph.read(cx).focus_handle(cx),
            ),
        ];
        let code = self.code.read(cx);
        let target = code
            .focused_document(window, cx)
            .map(gpui::Entity::entity_id)
            .or_else(|| {
                singletons
                    .iter()
                    .find(|(_, docked, focus)| *docked && focus.contains_focused(window, cx))
                    .map(|(id, _, _)| *id)
            })
            .or_else(|| code.active_document().map(gpui::Entity::entity_id));
        if let Some(id) = target {
            self.close_tab_id(id, window, cx);
        }
    }

    fn close_tab_by_id(
        &mut self,
        action: &tab_title::CloseTabById,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_tab_id(action.id, window, cx);
    }

    /// The one way a centre tab closes, whichever affordance asked.
    fn close_tab_id(&mut self, id: gpui::EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let code = self.code.clone();
        if id == self.player.entity_id() {
            let player = self.player.clone();
            code.update(cx, |code, cx| code.close_panel(player, window, cx));
        } else if id == self.compiled.entity_id() {
            let compiled = self.compiled.clone();
            code.update(cx, |code, cx| code.close_panel(compiled, window, cx));
        } else if id == self.graph.entity_id() {
            let graph = self.graph.clone();
            code.update(cx, |code, cx| code.close_panel(graph, window, cx));
        } else if let Some(path) = self.code.read(cx).document_path(id, cx) {
            self.close_document_asking(path, window, cx);
        }
    }

    /// Close a document's tab, asking first when its file has unsaved
    /// edits: the window-close prompt's wording and answers (`closing`),
    /// for the one file. The edits would survive a silent close — the
    /// buffer is the project's, not the tab's — but as unsaved edits in a
    /// file with no tab, which the author has no reason to go looking for.
    ///
    /// Save is `cmd-s`'s save scoped to the file (fix/format on save
    /// included), and closes only once the write has landed. Don't Save
    /// puts the buffer back to the disk's text before closing, since the
    /// manuscript shows the same buffer and would go on showing the edits.
    fn close_document_asking(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let close = |studio: &mut Self, path: &str, window: &mut Window, cx: &mut Context<Self>| {
            studio
                .code
                .update(cx, |code, cx| code.close_document(path, window, cx));
        };
        if !self.project.read(cx).is_dirty(&path) {
            close(self, &path, window, cx);
            return;
        }
        if self.close.asking {
            // gpui cannot hold two prompts on one window.
            return;
        }
        let name = self.project_name(cx);
        let (message, detail) = closing::prompt_text(&name, std::slice::from_ref(&path));
        self.close.asking = true;
        let answer = window.prompt(
            PromptLevel::Warning,
            &message,
            Some(&detail),
            &closing::answers(),
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let choice = answer
                .await
                .map_or(closing::Choice::Cancel, closing::choice);
            let closing = match choice {
                closing::Choice::Cancel => false,
                closing::Choice::Discard => this
                    .update(cx, |studio, cx| {
                        studio
                            .project
                            .update(cx, |project, cx| project.revert(&path, cx));
                    })
                    .is_ok(),
                closing::Choice::Save => {
                    let saving = this.update_in(cx, |studio, window, cx| {
                        studio.save_dirty_in(Some(&path), window, cx)
                    });
                    match saving {
                        Ok(saving) => saving.await.is_empty(),
                        Err(_) => false,
                    }
                }
            };
            let _ = this.update_in(cx, |studio, window, cx| {
                studio.close.asking = false;
                if closing {
                    close(studio, &path, window, cx);
                } else if choice == closing::Choice::Save {
                    studio.report_unsaved(window, cx);
                }
            });
        })
        .detach();
    }

    fn quit(&mut self, _: &Quit, _window: &mut Window, cx: &mut Context<Self>) {
        // `on_app_quit` saves the layout; the unsaved FILES are asked
        // about first, window by window, because that hook cannot cancel.
        quit_asking(cx);
    }

    fn close_window(&mut self, _: &CloseWindow, window: &mut Window, cx: &mut Context<Self>) {
        if self.should_close(window, cx) {
            self.close.confirmed = true;
            window.remove_window();
        }
    }

    /// May this window close now? Yes when nothing is dirty or the author
    /// has already answered; otherwise the prompt goes up and the answer
    /// closes the window itself, so this says no.
    fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.close.confirmed {
            self.save_documents(cx);
            return true;
        }
        if self.close.asking {
            // gpui cannot hold two prompts on one window; the one up
            // already answers this.
            return false;
        }
        let Some(answer) = self.ask_about_unsaved(window, cx) else {
            // Where the author was — the tabs, their scrolls, Write mode's
            // place (#3689) — goes with the window, not only with a quit:
            // closing a project and opening it again is a restart too.
            self.save_documents(cx);
            return true;
        };
        cx.spawn_in(window, async move |this, cx| {
            let choice = answer
                .await
                .map_or(closing::Choice::Cancel, closing::choice);
            let close = match choice {
                closing::Choice::Cancel => false,
                closing::Choice::Discard => true,
                closing::Choice::Save => {
                    let saving =
                        this.update_in(cx, |studio, window, cx| studio.save_dirty(window, cx));
                    match saving {
                        Ok(saving) => saving.await.is_empty(),
                        Err(_) => false,
                    }
                }
            };
            let _ = this.update_in(cx, |studio, window, cx| {
                studio.close.asking = false;
                if close {
                    studio.close.confirmed = true;
                    studio.save_documents(cx);
                    window.remove_window();
                } else if choice == closing::Choice::Save {
                    studio.report_unsaved(window, cx);
                }
            });
        })
        .detach();
        false
    }

    /// What the unsaved-work prompts and Write mode's title bar call this
    /// project: its `[project] name`, or its folder's name.
    fn project_name(&self, cx: &App) -> String {
        self.project.read(cx).display_name()
    }

    /// Name the project in the window's title and Write mode's title bar,
    /// when the name moved.
    fn refresh_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.project_name(cx);
        if self.workspace.read(cx).story_title().as_ref() != title {
            window.set_window_title(&title);
            self.workspace
                .update(cx, |workspace, cx| workspace.set_story_title(title, cx));
        }
    }

    /// Put the unsaved-work prompt up if anything is dirty, answering the
    /// button index; `None` when there is nothing to ask about.
    fn ask_about_unsaved(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl std::future::Future<Output = Option<usize>> + use<>> {
        let dirty = self.project.read(cx).dirty_paths();
        if dirty.is_empty() {
            return None;
        }
        let name = self.project_name(cx);
        let (message, detail) = closing::prompt_text(&name, &dirty);
        self.close.asking = true;
        window.activate_window();
        let answer = window.prompt(
            PromptLevel::Warning,
            &message,
            Some(&detail),
            &closing::answers(),
            cx,
        );
        Some(async move { answer.await.ok() })
    }

    /// "Save" was answered and a write failed: the window stays, and says
    /// why. The Output log already has the row per file.
    fn report_unsaved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let still = self.project.read(cx).dirty_paths();
        notify(
            Severity::Error,
            "files",
            format!(
                "Could not save {} — nothing was closed. See the Output log.",
                still.join(", ")
            ),
            window,
            cx,
        );
    }

    fn play(&mut self, _: &Play, window: &mut Window, cx: &mut Context<Self>) {
        self.play_at(None, window, cx);
    }

    /// A hover card's "Defined in" link. Where it goes is the mode's
    /// business: the manuscript holds every story file in Write; Script
    /// opens a tab — and anything the manuscript does not hold (`std`)
    /// can only be shown there.
    fn go_to_hover_target(
        &mut self,
        target: &crate::hover_card::GoToHoverTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let span = target.start..target.end;
        let writing = self.workspace.read(cx).editor_view(cx) == EditorView::Write;
        if writing && self.manuscript.read(cx).holds(&target.path) {
            self.manuscript
                .update(cx, |m, cx| m.reveal_span(&target.path, span, cx));
            return;
        }
        if writing {
            self.workspace.update(cx, |workspace, cx| {
                workspace.require_editor_view(EditorView::Script, cx);
            });
        }
        self.open(&target.path, Some(span), window, cx);
    }

    /// The spelling card's "Add to dictionary": the word goes into
    /// `[prose] dictionary` in `brink.toml`, as Settings ▸ Prose adds one.
    /// A project with no `brink.toml` has nowhere to keep it, so nothing
    /// happens — the web's behaviour.
    fn add_to_dictionary(
        &mut self,
        action: &crate::hover_card::AddToDictionary,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let word = action.word.trim().to_owned();
        if word.is_empty() {
            return;
        }
        crate::settings_config::edit_config(&self.project, cx, |doc| {
            doc.add_to_string_array("prose", "dictionary", &word)
        });
    }

    /// The sidebar is Write mode's (W4); from Script the gesture can only
    /// mean "show me it".
    fn toggle_writing_sidebar(
        &mut self,
        _: &ToggleWritingSidebar,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workspace.read(cx).editor_view(cx) == EditorView::Write {
            self.write.update(cx, |write, cx| write.toggle_sidebar(cx));
            return;
        }
        if !self.write.read(cx).is_sidebar_open() {
            self.write.update(cx, |write, cx| write.toggle_sidebar(cx));
        }
        self.workspace
            .update(cx, |w, cx| w.set_editor_view(EditorView::Write, window, cx));
    }

    fn toggle_structure_column(
        &mut self,
        _: &ToggleStructureColumn,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.write
            .update(cx, |write, cx| write.toggle_structure(cx));
    }

    /// In Write, slide the Player out or back in without touching the
    /// session; in Script it is a tab, so show it.
    fn toggle_player(&mut self, _: &TogglePlayer, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.read(cx).editor_view(cx) == EditorView::Write
            && self.write.read(cx).is_player_open()
        {
            self.write.update(cx, |write, cx| write.close_player(cx));
            // Back to the text: the Player had the keys.
            let handle = self.manuscript.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
            return;
        }
        self.show_player(window, cx);
        // Brought out with nothing ever run, it runs the story: a Player
        // that opens onto "Nothing is running" is a second click to make.
        if self.player.read(cx).state() == crate::player::SessionState::Idle {
            self.player.update(cx, |player, cx| player.start(None, cx));
        }
        let handle = self.player.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// Mark the caret's line, or unmark it. The line is the EDITOR's,
    /// because a breakpoint is set where you are looking; with no
    /// document open there is no line to mark and the command says so
    /// rather than marking line 1 of something.
    fn toggle_breakpoint(
        &mut self,
        _: &ToggleBreakpoint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((path, line)) = self.code.read(cx).caret_line(cx) else {
            notify(
                Severity::Info,
                "debug",
                "Open a file and put the caret on a line to mark it.",
                window,
                cx,
            );
            return;
        };
        let on = self
            .project
            .update(cx, |project, cx| project.toggle_breakpoint(&path, line, cx));
        let what = if on { "Breakpoint at" } else { "Cleared" };
        notify(
            Severity::Info,
            "debug",
            format!("{what} {path}:{line}."),
            window,
            cx,
        );
    }

    fn clear_breakpoints(
        &mut self,
        _: &ClearBreakpoints,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.project
            .update(cx, |project, cx| project.clear_breakpoints(cx));
    }

    /// F5: with a story running, on to the next stop (`>|`); with none,
    /// start one — a debugger's F5 starts the program it has nothing to
    /// continue (decision log 2026-10-09).
    fn debug_continue(&mut self, _: &DebugContinue, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.player.read(cx).state();
        if matches!(
            state,
            crate::player::SessionState::Idle | crate::player::SessionState::Over
        ) {
            self.play(&Play, window, cx);
        } else {
            self.debug(PlayCommand::Continue, window, cx);
        }
    }

    fn debug_step_line(&mut self, _: &DebugStepLine, window: &mut Window, cx: &mut Context<Self>) {
        self.debug(PlayCommand::StepLine, window, cx);
    }

    fn debug_step_instruction(
        &mut self,
        _: &DebugStepInstruction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.debug(PlayCommand::StepInstruction, window, cx);
    }

    /// Send a debug verb to the running session, showing the Player first
    /// — the transcript is where its output lands.
    fn debug(&mut self, command: PlayCommand, window: &mut Window, cx: &mut Context<Self>) {
        self.show_player(window, cx);
        self.player
            .update(cx, |player, cx| player.debug(command, cx));
    }

    fn play_restart(&mut self, _: &PlayRestart, window: &mut Window, cx: &mut Context<Self>) {
        self.show_player(window, cx);
        let player = self.player.clone();
        player.update(cx, |player, cx| player.restart(cx));
        let handle = player.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// The byte span of a file's 1-based line, from the mirror's text.
    /// `None` for a file the project does not hold, or a line past its
    /// end — which an edit since the stop can produce.
    fn line_span(&self, path: &str, line: u32, cx: &App) -> Option<Range<usize>> {
        let project = self.project.read(cx);
        let source = project.loaded_source(path)?;
        let mut at = 0usize;
        for (i, text) in source.split_inclusive('\n').enumerate() {
            if u32::try_from(i + 1).ok()? == line {
                let end = at + text.trim_end_matches(['\n', '\r']).len();
                return Some(at..end);
            }
            at += text.len();
        }
        None
    }

    fn refresh_status(&mut self, cx: &mut Context<Self>) {
        // Lean (decision log 2026-10-03, S1): no absolute path — the window
        // already names the project — and no analysis timings, which are
        // diagnostics rather than something an author reads while working.
        // The Output log carries both timings.
        let cells = {
            let project = self.project.read(cx);
            vec![
                StatusCell::new(counted(project.files().len(), "file")),
                // "N errors — click → Problems" (spec §4 status bar).
                StatusCell::new(counted(project.problem_count(), "problem")).opens("problems"),
            ]
        };
        // The story state (§7.3's left group) — said once here rather than
        // read off the Player's own header, which is not on screen unless
        // its tab is.
        let mut cells = cells;
        let state = self.player.read(cx).state();
        if state != crate::player::SessionState::Idle {
            cells.push(StatusCell::new(state.label()));
        }
        // The right-hand group (§7.3): where the caret is, and in what.
        if let Some(document) = self.code.read(cx).active_document() {
            let document = document.read(cx);
            let (line, column) = document.cursor_line_column(cx);
            let name = document
                .path()
                .rsplit('/')
                .next()
                .unwrap_or(document.path())
                .to_owned();
            cells.push(StatusCell::new(name).align_end());
            cells.push(StatusCell::new(format!("Ln {line}, Col {column}")).align_end());
        }
        self.workspace
            .update(cx, |workspace, cx| workspace.set_status(cells, cx));
    }
}

/// `1 file`, `3 files`.
fn counted(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

/// What the layout remembers about the documents: which project they
/// belong to, where each is scrolled, which are open and which is
/// showing. Assembled here because the app owns the documents; the shell
/// only stores it.
fn document_state(
    project: &Entity<Project>,
    code: &Entity<CodeView>,
    manuscript: &Entity<ContinuousView>,
    cx: &App,
) -> brink_gpui_shell::settings::Documents {
    let code = code.read(cx);
    brink_gpui_shell::settings::Documents {
        root: project.read(cx).root().display().to_string(),
        scroll: code.scroll_state(cx),
        open: code.open_paths(cx),
        active: code.active_path(cx),
        // Write mode's place, as text (#3689). Kept when the manuscript has
        // none to give (a project not yet laid out), so a quick close does
        // not forget where the author was.
        manuscript: manuscript.read(cx).anchor(cx).or_else(|| {
            let saved = brink_gpui_shell::settings::AppSettings::get(cx).layout;
            (saved.scroll_root.as_deref()
                == Some(project.read(cx).root().display().to_string().as_str()))
            .then_some(saved.manuscript)
            .flatten()
        }),
    }
}

fn write_all(project: &Entity<Project>, cx: &mut App) -> Vec<(String, std::io::Error)> {
    // `save_all` emits `ProjectEvent::SaveFailed` per failure, which the
    // Output log turns into an error row — so a failed write is visible in
    // the window rather than only on a stderr nobody is reading.
    project.update(cx, |project, cx| project.save_all(cx))
}

/// Where one project window is in closing.
#[derive(Default)]
struct CloseState {
    /// The author has answered (or there was nothing to ask): the next
    /// close goes straight through.
    confirmed: bool,
    /// The unsaved-work prompt is up on this window.
    asking: bool,
}

/// Every project window, so Quit can ask each one. Dead entries (a closed
/// window) are skipped when read rather than tracked on close.
#[derive(Default)]
struct OpenStudios(Vec<(AnyWindowHandle, WeakEntity<Studio>)>);

impl Global for OpenStudios {}

/// A quit is being asked about; a second `cmd-q` meanwhile is the same quit.
#[derive(Default)]
struct Quitting(bool);

impl Global for Quitting {}

/// Quit, asking first in each project window with unsaved files — one
/// prompt at a time, in that window, brought to the front. Cancel in any
/// window, or a Save that cannot write, stops the whole quit.
fn quit_asking(cx: &mut App) {
    if std::mem::replace(&mut cx.default_global::<Quitting>().0, true) {
        return;
    }
    let studios: Vec<(AnyWindowHandle, WeakEntity<Studio>)> = cx
        .default_global::<OpenStudios>()
        .0
        .iter()
        .filter(|(_, studio)| studio.upgrade().is_some())
        .cloned()
        .collect();
    cx.spawn(async move |cx| {
        let mut go = true;
        for (handle, studio) in &studios {
            let asked = cx.update_window(*handle, |_, window, cx| {
                studio.update(cx, |studio, cx| {
                    if studio.close.asking {
                        // A close prompt is already up here; answer that.
                        window.activate_window();
                        Err(())
                    } else {
                        Ok(studio.ask_about_unsaved(window, cx))
                    }
                })
            });
            let answer = match asked {
                Ok(Ok(Ok(Some(answer)))) => answer,
                // Nothing dirty, or the window went away meanwhile.
                Ok(Ok(Ok(None))) | Err(_) | Ok(Err(_)) => continue,
                Ok(Ok(Err(()))) => {
                    go = false;
                    break;
                }
            };
            let choice = answer
                .await
                .map_or(closing::Choice::Cancel, closing::choice);
            let _ = studio.update(cx, |studio, _| studio.close.asking = false);
            match choice {
                closing::Choice::Discard => {}
                closing::Choice::Cancel => {
                    go = false;
                    break;
                }
                closing::Choice::Save => {
                    let saving = cx.update_window(*handle, |_, window, cx| {
                        studio.update(cx, |studio, cx| studio.save_dirty(window, cx))
                    });
                    let saved = match saving {
                        Ok(Ok(saving)) => saving.await.is_empty(),
                        _ => false,
                    };
                    if !saved {
                        let _ = cx.update_window(*handle, |_, window, cx| {
                            studio.update(cx, |studio, cx| studio.report_unsaved(window, cx))
                        });
                        go = false;
                        break;
                    }
                }
            }
        }
        cx.update(|cx| {
            cx.default_global::<Quitting>().0 = false;
            if go {
                for (_, studio) in &studios {
                    let _ = studio.update(cx, |studio, _| studio.close.confirmed = true);
                }
                landing::begin_shutdown(cx);
                cx.quit();
            }
        });
    })
    .detach();
}

/// The performance overlay's toggle and, when shown, the overlay itself
/// (`perf_hud`); nothing without the `perf-hud` feature.
#[cfg(feature = "perf-hud")]
fn perf_hud_layer(root: gpui::Div, window: &mut Window, cx: &mut App) -> gpui::Div {
    root.on_action(|_: &perf_hud::TogglePerformanceOverlay, _, cx| perf_hud::toggle(cx))
        .children(perf_hud::overlay(window, cx))
}

#[cfg(not(feature = "perf-hud"))]
fn perf_hud_layer(root: gpui::Div, _: &mut Window, _: &mut App) -> gpui::Div {
    root
}

impl Render for Studio {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The window's `Root` draws the dialog, sheet and notification
        // layers itself (gpui-kit 0.7, `RootPlugin`): this view only composes
        // its own content.
        gpui::div()
            .size_full()
            .relative()
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(|this, _: &ExportStory, window, cx| {
                this.export(ExportKind::Story, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ExportXliff, window, cx| {
                this.export(ExportKind::Xliff, window, cx);
            }))
            .on_action(cx.listener(Self::search_focus))
            .on_action(cx.listener(Self::go_to_definition))
            .on_action(cx.listener(Self::find_references))
            .on_action(cx.listener(Self::rename_symbol))
            .on_action(cx.listener(Self::format_document))
            .on_action(cx.listener(Self::fix_all_in_file))
            .on_action(cx.listener(Self::fix_all_in_project))
            .on_action(cx.listener(Self::extract_to_knot))
            .on_action(cx.listener(Self::extract_to_function))
            .on_action(cx.listener(Self::make_narrative))
            .on_action(cx.listener(Self::make_choice))
            .on_action(cx.listener(Self::make_sticky_choice))
            .on_action(cx.listener(Self::make_gather))
            .on_action(cx.listener(Self::make_choice_body))
            .on_action(cx.listener(Self::play))
            .on_action(cx.listener(Self::toggle_player))
            .on_action(cx.listener(Self::go_to_hover_target))
            .on_action(cx.listener(Self::add_to_dictionary))
            .on_action(cx.listener(Self::toggle_writing_sidebar))
            .on_action(cx.listener(Self::toggle_structure_column))
            .on_action(cx.listener(Self::toggle_breakpoint))
            // The gutter's ▶ (and any surface's "Play from here" that lets
            // the action reach the root): a session entered at that path.
            .on_action(
                cx.listener(|this, action: &crate::binder::PlayFromHere, window, cx| {
                    this.play_at(Some(action.path.clone()), window, cx);
                }),
            )
            // The editor menu's items (`editor_menu`).
            .on_action(
                cx.listener(|this, action: &editor_menu::Outline, window, cx| {
                    this.on_outline(&action.event, window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, action: &editor_menu::ApplyFix, window, cx| {
                    let site = this.focused_site(window, cx);
                    fixes::apply_fix(
                        &this.project,
                        &action.plan,
                        site.as_ref().map(|s| (&s.editor, &s.path)),
                        window,
                        cx,
                    );
                }),
            )
            .on_action(
                cx.listener(|this, action: &editor_menu::OpenFile, window, cx| {
                    this.open(&action.path, None, window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, action: &editor_menu::ToggleFold, window, cx| {
                    if let Some(site) = this.focused_site(window, cx) {
                        site.editor.update(cx, |state, cx| {
                            let folded = state.display_map().is_folded_at(action.line);
                            state.set_folded(action.line, !folded, cx);
                        });
                    }
                }),
            )
            .on_action(
                cx.listener(|this, action: &editor_menu::ToggleWatch, _, cx| {
                    this.project.update(cx, |project, cx| {
                        project.toggle_watch(&action.name, cx);
                    });
                }),
            )
            .on_action(cx.listener(Self::check_grammar))
            .on_action(cx.listener(
                |this, action: &editor_menu::RevealInstructions, window, cx| {
                    this.workspace.update(cx, |workspace, cx| {
                        workspace.open_tool_window("program", window, cx);
                    });
                    this.program.update(cx, |explorer, cx| {
                        explorer.reveal_source(
                            &action.path,
                            action.start,
                            action.end,
                            action.line,
                            cx,
                        );
                    });
                },
            ))
            .on_action(cx.listener(|this, _: &editor_menu::ShowTodos, window, cx| {
                this.workspace.update(cx, |workspace, cx| {
                    workspace.open_tool_window("todos", window, cx);
                });
            }))
            .on_action(cx.listener(|_, _: &editor_menu::ToggleGutters, _, cx| {
                brink_gpui_shell::settings::update(cx, |s| s.show_gutters = !s.show_gutters);
            }))
            .on_action(cx.listener(Self::clear_breakpoints))
            .on_action(cx.listener(Self::debug_continue))
            .on_action(cx.listener(Self::debug_step_line))
            .on_action(cx.listener(Self::debug_step_instruction))
            .on_action(cx.listener(Self::play_restart))
            .on_action(cx.listener(Self::open_compiled_output))
            .on_action(cx.listener(Self::open_story_graph))
            .on_action(cx.listener(Self::quick_open))
            .on_action(cx.listener(Self::open_project))
            .on_action(cx.listener(Self::new_project))
            .on_action(cx.listener(Self::maximize_editor))
            .on_action(cx.listener(Self::toggle_read_view))
            .on_action(cx.listener(Self::toggle_stacked_scrollbar_marks))
            .on_action(cx.listener(Self::open_recent))
            .on_action(cx.listener(Self::undo_file_op))
            .on_action(cx.listener(Self::focus_editor))
            .on_action(cx.listener(Self::close_tab))
            .on_action(cx.listener(Self::close_tab_by_id))
            .on_action(cx.listener(Self::quit))
            .on_action(cx.listener(Self::close_window))
            .child(self.workspace.clone())
            // After the workspace: later children paint on top, and a
            // dialog under the window it belongs to is no dialog at all.
            .children(self.quick_open.as_ref().map(|(p, _)| p.clone()))
            // Last, so it paints over everything, dialogs included.
            .map(|el| perf_hud_layer(el, window, cx))
    }
}

/// A recent's label: the landing row's name (a config's `[project] name`,
/// else its folder; a story file's own name), with the folder it sits in
/// for context — a list of `story`, `story`, `story` names nothing.
fn recent_label(path: &str) -> String {
    let row = landing::recent_display(path, None);
    match std::path::Path::new(&row.detail).file_name() {
        Some(parent) => format!("{} ({})", row.name, parent.to_string_lossy()),
        None => row.name,
    }
}

/// Open a studio window on `root`, answering its handle.
///
/// The one place a project window is made: `landing::open_anchor` is the
/// one caller, so the rem size, the title bar options and the recents
/// bookkeeping cannot drift apart between the first window and the rest.
/// The recent is remembered there, after this, because `Studio::new`
/// registers one command per recent and a window must not offer to reopen
/// itself.
/// What the studio says when a model check ends.
fn grammar_checked_notice(outcome: &brink_gpui_model::prose::ModelCheck) -> (Severity, String) {
    use brink_gpui_model::prose::ModelCheck;
    match outcome {
        ModelCheck::Checked { found, timed_out } => {
            let said = match found {
                0 => "Apple Intelligence found no grammar issues in the selection.".to_owned(),
                1 => "Apple Intelligence found 1 grammar suggestion.".to_owned(),
                n => format!("Apple Intelligence found {n} grammar suggestions."),
            };
            if *timed_out {
                (
                    Severity::Warning,
                    format!("{said} Part of the selection got no answer and was not checked."),
                )
            } else if *found == 0 {
                (Severity::Success, said)
            } else {
                (Severity::Info, said)
            }
        }
        ModelCheck::NoProse => (
            Severity::Info,
            "There is no prose in the selection to check.".to_owned(),
        ),
        ModelCheck::ProseOff => (
            Severity::Info,
            "Prose checking is off for this project ([prose] enable).".to_owned(),
        ),
        ModelCheck::Unavailable => (
            Severity::Warning,
            "Apple Intelligence grammar is not available on this Mac.".to_owned(),
        ),
    }
}

fn open_project_window(
    root: PathBuf,
    entry: Option<String>,
    cx: &mut App,
) -> Option<AnyWindowHandle> {
    let root = root.canonicalize().unwrap_or(root);
    let bounds = Bounds::centered(None, size(px(1280.), px(840.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        ..TitleBar::window_options()
    };
    let opened = cx.open_window(options, move |window, cx| {
        // The app font size scales the window's rem.
        let rem = brink_gpui_shell::settings::AppSettings::get(cx).rem_size();
        window.set_rem_size(px(rem));
        let view = cx.new(|cx| Studio::new(root, entry, window, cx));
        cx.new(|cx| Root::new(view, window, cx))
    });
    match opened {
        Ok(window) => Some(window.into()),
        Err(err) => {
            eprintln!("failed to open window: {err:#}");
            None
        }
    }
}

/// Step Instruction's default key. Elsewhere it is F11, VS Code's step-into
/// key, but macOS takes F11 for Show Desktop before the app sees it, so the
/// Mac uses F7, Xcode's step-into key (#3594, decision log 2026-12-02).
pub(crate) const STEP_INSTRUCTION_KEY: &str = if cfg!(target_os = "macos") {
    "f7"
} else {
    "f11"
};

/// [`STEP_INSTRUCTION_KEY`] as the buttons' tooltips spell it.
pub(crate) const STEP_INSTRUCTION_LABEL: &str = if cfg!(target_os = "macos") {
    "F7"
} else {
    "F11"
};

fn main() {
    // First, so a panic anywhere after leaves its message on disk.
    brink_gpui_shell::crash_log::install();
    // A path on the command line is opened by its door (`landing::anchor_for`):
    // a `.ink`, a `brink.toml`, or a folder.
    let arg = std::env::args().nth(1).map(PathBuf::from);

    // gpui-pre publishes the core without a platform backend; the macOS/
    // Windows/Linux implementations live in `gpui-pre-platform`.
    // The kit's icons (`IconName`) are assets the application has to
    // register; a `Button::icon(IconName::ChevronDown)` with no asset
    // source silently draws nothing.
    let app = Application::with_platform(gpui_platform::current_platform(false))
        .with_assets(brink_gpui_shell::icons::Assets);
    // The Dock icon with nothing open brings the landing back.
    app.on_reopen(|cx| {
        if cx.windows().is_empty() {
            landing::open_landing_window(None, cx);
        }
    });
    app.run(move |cx| {
        gpui_component::init(cx);
        // The editor's hover card, drawn as the web studio draws it.
        hover_card::install(cx);
        // Hide and the platform's own chords — before any window, since
        // the menu bar is the application's.
        brink_gpui_shell::menus::init(cx);
        // The persisted settings and their theme, before the first paint.
        brink_gpui_shell::settings::init(cx);
        brink_gpui_shell::theme::init(cx);
        brink_gpui_shell::theme::init_scrollbars(cx);
        auto_close::install(cx);
        landing::install(cx);
        let previous_was_clean = brink_gpui_shell::settings::begin_session(cx);
        let settings = brink_gpui_shell::settings::AppSettings::get(cx);
        match landing::launch(
            arg,
            settings.reopen_last,
            previous_was_clean,
            &settings.recents,
        ) {
            landing::Launch::Open(path) => {
                if let Err(error) = landing::open_anchor(&path, cx) {
                    landing::open_landing_window(Some(error), cx);
                }
            }
            landing::Launch::Landing => landing::open_landing_window(None, cx),
        }
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::{counted, recent_label};

    #[test]
    fn a_count_of_one_is_singular() {
        assert_eq!(counted(1, "file"), "1 file");
        assert_eq!(counted(0, "problem"), "0 problems");
        assert_eq!(counted(3, "file"), "3 files");
    }

    #[test]
    fn a_recent_is_labelled_by_its_folder_and_its_parent() {
        assert_eq!(
            recent_label("/home/me/stories/harbour"),
            "harbour (stories)"
        );
        // Two projects both called `story` are told apart by the parent —
        // which is why the parent is there at all.
        assert_eq!(recent_label("/a/one/story"), "story (one)");
        assert_eq!(recent_label("/a/two/story"), "story (two)");
        // A config is labelled like its landing row: by its folder when it
        // has no name (this one does not exist), never as `brink.toml`.
        assert_eq!(
            recent_label("/home/me/stories/harbour/brink.toml"),
            "harbour (stories)"
        );
        assert_eq!(
            recent_label("/home/me/drafts/prologue.ink"),
            "prologue.ink (drafts)"
        );
        assert_eq!(
            recent_label("/"),
            "/",
            "no name and no parent: say the path"
        );
    }
}

/// The two modes, driven on the real `Studio` (see `crate::harness`).
#[cfg(test)]
mod modes_driven {
    use brink_gpui_shell::commands::ToggleToolWindow;
    use brink_gpui_shell::editor_view::{EditorView, ModeScript, ModeWrite};
    use brink_gpui_shell::settings;
    use gpui::AnyWindowHandle;

    use crate::harness::{Harness, scratch_dir, scratch_project};

    const FIXTURE: &str = "tests/tier1-native/conventions-cross-file";

    fn mode(h: &mut Harness, window: AnyWindowHandle) -> EditorView {
        let studio = h.studio(window).expect("open");
        h.read(|cx| studio.read(cx).workspace.read(cx).editor_view(cx))
    }

    /// `[cast]` colours a speaker in the Player, matched ignoring case;
    /// a speaker it does not list keeps the automatic colour.
    #[test]
    fn the_player_draws_a_cast_speaker_in_the_cast_colour() {
        let dir = scratch_dir("cast");
        std::fs::write(
            dir.join("brink.toml"),
            "[project]\nentry = \"main.ink\"\n\n[cast.Mara]\ncolor = \"#d97757\"\n",
        )
        .expect("writing the config");
        std::fs::write(dir.join("main.ink"), "Hello.\n-> END\n").expect("writing the story");
        let mut h = Harness::new();
        let window = h.open(&dir.join("brink.toml"));
        let studio = h.studio(window).expect("open");
        let (mara, jonah, automatic) = h.read(|cx| {
            let player = studio.read(cx).player.read(cx);
            (
                player.speaker_colour("MARA", cx),
                player.speaker_colour("Jonah", cx),
                super::player::Player::automatic_colour("Jonah", cx),
            )
        });
        assert_eq!(
            mara,
            gpui::Hsla::from(gpui::Rgba::try_from("#d97757").expect("a colour"))
        );
        assert_eq!(jonah, automatic, "not in the cast: the automatic colour");
    }

    /// `[project] name` titles the window, an edit to `brink.toml`
    /// renames it live, and removing the key brings the folder back.
    #[test]
    fn the_title_bar_names_the_project_by_its_config() {
        let dir = scratch_dir("named");
        std::fs::write(
            dir.join("brink.toml"),
            "[project]\nname = \"Harbour Lights\"\nentry = \"main.ink\"\n",
        )
        .expect("writing the config");
        std::fs::write(dir.join("main.ink"), "Hello.\n-> END\n").expect("writing the story");
        let mut h = Harness::new();
        let window = h.open(&dir.join("brink.toml"));
        let studio = h.studio(window).expect("open");
        let title = |h: &mut Harness| {
            h.read(|cx| studio.read(cx).workspace.read(cx).story_title().to_string())
        };
        assert_eq!(title(&mut h), "Harbour Lights");

        // The rename lands with the analysis the edit sets off, on the
        // worker's own thread.
        let renamed = |h: &mut Harness, text: &str, to: &str| {
            h.update(|cx| {
                let project = studio.read(cx).project.clone();
                project.update(cx, |project, cx| {
                    project.edit("brink.toml", text.to_owned(), None, cx);
                });
            });
            h.settle_until(std::time::Duration::from_secs(10), |h| title(h) == to)
        };
        assert!(
            renamed(
                &mut h,
                "[project]\nname = \"Lanterns\"\nentry = \"main.ink\"\n",
                "Lanterns"
            ),
            "renamed live, but the title says {:?}",
            title(&mut h)
        );
        let folder = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .expect("a named folder");
        assert!(
            renamed(&mut h, "[project]\nentry = \"main.ink\"\n", &folder),
            "no name: the folder, but the title says {:?}",
            title(&mut h)
        );
    }

    #[test]
    fn the_mode_actions_switch_between_write_and_script() {
        let mut h = Harness::new();
        let window = h.open(&scratch_project(FIXTURE));
        h.dispatch(window, ModeWrite);
        assert_eq!(mode(&mut h, window), EditorView::Write);
        h.dispatch(window, ModeScript);
        assert_eq!(mode(&mut h, window), EditorView::Script);
    }

    #[test]
    fn a_layout_saved_in_a_removed_or_renamed_view_reopens_in_its_mode() {
        for (saved, expected) in [
            ("single", EditorView::Script),
            ("code", EditorView::Script),
            ("continuous", EditorView::Write),
        ] {
            let mut h = Harness::new();
            h.update(|cx| {
                settings::update(cx, |s| s.layout.editor_view = Some(saved.to_owned()));
            });
            let window = h.open(&scratch_project(FIXTURE));
            assert_eq!(mode(&mut h, window), expected, "saved as {saved:?}");
        }
    }

    /// Write mode draws no docks, but must not CLOSE them: Script comes
    /// back exactly as it was, and the saved layout never sees Write.
    #[test]
    fn write_mode_hides_the_docks_without_closing_them() {
        let mut h = Harness::new();
        let window = h.open(&scratch_project(FIXTURE));
        let studio = h.studio(window).expect("open");
        let docks = |h: &mut Harness| {
            h.read(|cx| {
                let workspace = studio.read(cx).workspace.read(cx);
                workspace.layout(cx).docks
            })
        };
        let before = docks(&mut h);
        assert!(
            before.values().any(|d| d.open),
            "the fixture opens with a dock, or this proves nothing"
        );
        h.dispatch(window, ModeWrite);
        assert_eq!(docks(&mut h), before, "entering Write closed a dock");
        // Maximize is meaningless with no docks drawn; it must not
        // quietly close Script's.
        h.dispatch(window, super::MaximizeEditor);
        assert_eq!(docks(&mut h), before, "maximize in Write closed a dock");
        h.dispatch(window, ModeScript);
        assert_eq!(docks(&mut h), before);
    }

    /// Tool windows live in Script's docks, so asking for one from Write
    /// shows it there — without changing the mode the author chose.
    #[test]
    fn a_tool_window_asked_for_in_write_opens_in_script() {
        let mut h = Harness::new();
        let window = h.open(&scratch_project(FIXTURE));
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        h.dispatch(
            window,
            ToggleToolWindow {
                id: "search".into(),
            },
        );
        assert_eq!(mode(&mut h, window), EditorView::Script);
        let (search_open, chosen) = h.read(|cx| {
            let workspace = studio.read(cx).workspace.read(cx);
            let layout = workspace.layout(cx);
            (layout.docks["left"].open, layout.editor_view)
        });
        assert!(
            search_open,
            "the toggle closed the dock instead of showing it"
        );
        assert_eq!(
            chosen.as_deref(),
            Some("write"),
            "the studio's switch is not the author's choice"
        );
    }

    fn reading(h: &mut Harness, window: AnyWindowHandle) -> bool {
        let studio = h.studio(window).expect("open");
        h.read(|cx| studio.read(cx).manuscript.read(cx).is_read())
    }

    #[test]
    fn read_toggles_inside_write_and_from_script_goes_to_write_reading() {
        let mut h = Harness::new();
        let window = h.open(&scratch_project(FIXTURE));
        h.dispatch(window, ModeWrite);
        h.dispatch(window, super::ToggleReadView);
        assert!(reading(&mut h, window));
        h.dispatch(window, super::ToggleReadView);
        assert!(!reading(&mut h, window));

        h.dispatch(window, ModeScript);
        h.dispatch(window, super::ToggleReadView);
        assert_eq!(mode(&mut h, window), EditorView::Write);
        assert!(
            reading(&mut h, window),
            "from Script it shows Read, never hides it"
        );
        // And staying in Script never left Read on behind the author's back.
        h.dispatch(window, ModeScript);
        h.dispatch(window, ModeWrite);
        assert!(
            reading(&mut h, window),
            "Read survives a trip through Script"
        );
    }

    fn player_open(h: &mut Harness, window: AnyWindowHandle) -> bool {
        let studio = h.studio(window).expect("open");
        h.read(|cx| studio.read(cx).write.read(cx).is_player_open())
    }

    /// W7: in Write, Play slides the Player in beside the manuscript and
    /// stays in Write — it used to switch to Script and dock a tab.
    #[test]
    fn play_in_write_opens_the_player_beside_the_text_and_stays() {
        let mut h = Harness::new();
        let window = h.open(&scratch_project(FIXTURE));
        h.dispatch(window, ModeWrite);
        h.dispatch(window, super::Play);
        assert_eq!(mode(&mut h, window), EditorView::Write);
        assert!(player_open(&mut h, window));
        let studio = h.studio(window).expect("open");
        let docked = h.read(|cx| studio.read(cx).player.read(cx).is_docked());
        assert!(!docked, "Write's Player is not also a Script tab");
    }

    /// Script keeps the Player as a centre tab (S3).
    #[test]
    fn play_in_script_docks_the_player_tab() {
        let mut h = Harness::new();
        let window = h.open(&scratch_project(FIXTURE));
        h.dispatch(window, ModeScript);
        h.dispatch(window, super::Play);
        assert_eq!(mode(&mut h, window), EditorView::Script);
        let studio = h.studio(window).expect("open");
        let docked = h.read(|cx| studio.read(cx).player.read(cx).is_docked());
        assert!(docked);
        assert!(!player_open(&mut h, window));
    }

    /// The toggle hides and shows the panel without touching the session.
    #[test]
    fn the_player_toggle_slides_it_away_and_back_keeping_the_session() {
        let mut h = Harness::new();
        let window = h.open(&scratch_project(FIXTURE));
        h.dispatch(window, ModeWrite);
        h.dispatch(window, super::Play);
        let studio = h.studio(window).expect("open");
        let started = h.settle_until(std::time::Duration::from_secs(10), |h| {
            h.read(|cx| studio.read(cx).player.read(cx).state())
                != crate::player::SessionState::Idle
        });
        assert!(started, "the story never started");
        let state = |h: &mut Harness| h.read(|cx| studio.read(cx).player.read(cx).state());
        let running = state(&mut h);
        assert_ne!(
            running,
            crate::player::SessionState::Idle,
            "the story started"
        );

        h.dispatch(window, super::TogglePlayer);
        assert!(!player_open(&mut h, window));
        assert_eq!(state(&mut h), running, "hiding the panel ends nothing");

        h.dispatch(window, super::TogglePlayer);
        assert!(player_open(&mut h, window));
        assert_eq!(state(&mut h), running);
    }

    /// The title bar's Player button (TogglePlayer) is a toggle, as the
    /// sidebar's is: the first press brings the Player out AND runs the
    /// story when nothing has run; the second puts it away.
    #[test]
    fn the_player_button_opens_and_runs_then_dismisses() {
        let mut h = Harness::new();
        let window = h.open(&scratch_project(FIXTURE));
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        h.dispatch(window, super::TogglePlayer);
        assert!(player_open(&mut h, window));
        let started = h.settle_until(std::time::Duration::from_secs(10), |h| {
            h.read(|cx| studio.read(cx).player.read(cx).state())
                != crate::player::SessionState::Idle
        });
        assert!(started, "opening an idle Player runs the story");
        h.dispatch(window, super::TogglePlayer);
        assert!(!player_open(&mut h, window), "a second press puts it away");
    }

    /// The picture: Write with the Player out, for checking by eye.
    #[test]
    fn the_player_beside_the_text_picture() {
        let mut h = Harness::new();
        let window = h.open(&scratch_project(FIXTURE));
        h.dispatch(window, ModeWrite);
        h.dispatch(window, super::Play);
        let studio = h.studio(window).expect("open");
        let started = h.settle_until(std::time::Duration::from_secs(10), |h| {
            h.read(|cx| studio.read(cx).player.read(cx).state())
                != crate::player::SessionState::Idle
        });
        assert!(started, "the story never started");
        let shot = scratch_dir("shot").join("player.png");
        h.screenshot(window, &shot);
        eprintln!("player screenshot: {}", shot.display());
    }

    /// A story with speakers, action, a tag and a choice, in the at-cue
    /// dialect — what the Player's Stage surface is for.
    const STAGE_STORY: &str = "-> harbour\n\n=== harbour ===\nThe fog sits low on the water. #scene:harbour\n@MARA:<>\nYou came back.\nI didn't think you would.\n@JONAH:<>\n(quietly)<>\nI said I would.\nThe boats knock against the pier.\n* [Ask about the lamp] -> lamp\n+ [Say nothing] -> harbour\n\n=== lamp ===\n@MARA:<>\nIt hasn't been lit in years.\n@JONAH:<>\nWho's meant to keep it lit?\n* [Climb the tower] -> DONE\n* [Go home] -> DONE\n";

    fn stage_project() -> std::path::PathBuf {
        let dir = scratch_dir("stage");
        std::fs::write(
            dir.join("brink.toml"),
            "[project]\nentry = \"tower.ink\"\n\n[dialogue]\npreset = \"at-cue\"\n",
        )
        .expect("writing the config");
        std::fs::write(dir.join("tower.ink"), STAGE_STORY).expect("writing the story");
        dir
    }

    /// Wait, up to ten seconds, for the Player to satisfy `done`.
    fn player_until(
        h: &mut Harness,
        player: &gpui::Entity<crate::player::Player>,
        done: impl Fn(&crate::player::Player) -> bool,
    ) -> bool {
        h.settle_until(std::time::Duration::from_secs(10), |h| {
            h.read(|cx| done(player.read(cx)))
        })
    }

    /// Autoplay runs on timers, and the harness's clock is simulated: move
    /// it on a pace at a time until the Player satisfies `done`.
    fn autoplay_until(
        h: &mut Harness,
        player: &gpui::Entity<crate::player::Player>,
        done: impl Fn(&crate::player::Player) -> bool,
    ) -> bool {
        let pace =
            std::time::Duration::from_secs_f32(brink_gpui_shell::settings::MIN_AUTOPLAY_MS / 1000.);
        for _ in 0..40 {
            h.advance(pace);
            if player_until(h, player, |p| !p.is_busy()) && h.read(|cx| done(player.read(cx))) {
                return true;
            }
        }
        false
    }

    /// Open the Stage story in Write and press Play: one line, no more.
    fn stage_started(h: &mut Harness) -> (AnyWindowHandle, gpui::Entity<crate::player::Player>) {
        let window = h.open(&stage_project());
        let studio = h.studio(window).expect("open");
        let player = h.read(|cx| studio.read(cx).player.clone());
        h.dispatch(window, ModeWrite);
        h.dispatch(window, super::Play);
        assert!(
            player_until(h, &player, |p| p.line_count() == 1 && !p.is_busy()),
            "Play delivers the first line"
        );
        // Animations run on the simulated clock: let the stage's opening
        // slide and the first row's entrance finish, so geometry read next
        // is where they land rather than mid-slide.
        h.advance(std::time::Duration::from_millis(600));
        (window, player)
    }

    /// ▶ plays one line — never a whole turn (decision log 2026-10-09).
    #[test]
    fn play_advances_one_line_per_press() {
        let mut h = Harness::new();
        let (_, player) = stage_started(&mut h);
        h.update(|cx| player.update(cx, |p, cx| p.primary(cx)));
        assert!(player_until(&mut h, &player, |p| !p.is_busy()));
        let lines = h.read(|cx| player.read(cx).line_count());
        assert_eq!(lines, 2, "one press, one more line");
    }

    /// Tags on a line of their own (#3794) have a row while the transcript's
    /// tags are shown, and take no room while they are hidden.
    #[test]
    fn a_line_of_only_tags_has_a_row_while_tags_are_shown() {
        let dir = scratch_dir("tag-only");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"tale.ink\"\n")
            .expect("writing the config");
        std::fs::write(
            dir.join("tale.ink"),
            "Hello.\n# later\n* [Go] There.\n- -> END\n",
        )
        .expect("writing the story");
        let mut h = Harness::new();
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        let player = h.read(|cx| studio.read(cx).player.clone());
        h.dispatch(window, ModeWrite);
        h.dispatch(window, super::Play);
        assert!(player_until(&mut h, &player, |p| p.line_count() == 1 && !p.is_busy()));
        h.update(|cx| player.update(cx, |p, cx| p.primary(cx)));
        assert!(player_until(&mut h, &player, |p| p.state()
            == crate::player::SessionState::AwaitingChoice));
        let height = |h: &mut Harness| {
            h.advance(std::time::Duration::from_millis(600));
            h.redraw(window);
            let row = h
                .read(|cx| player.read(cx).row_bounds(1))
                .expect("laid out");
            f32::from(row.size.height)
        };
        assert_eq!(h.read(|cx| player.read(cx).line_count()), 2);
        assert!(height(&mut h) < 1., "no row while tags are hidden");
        h.update(|cx| player.update(cx, |p, cx| p.toggle_tags(cx)));
        assert!(height(&mut h) > 10., "and one with the tags once shown");
    }

    /// Beside the manuscript, the current line's top sits on the NOW line
    /// — from the first line on, and as the transcript grows past it.
    #[test]
    fn the_current_line_sits_on_now() {
        let mut h = Harness::new();
        let (window, player) = stage_started(&mut h);
        let studio = h.studio(window).expect("open");
        let manuscript = h.read(|cx| studio.read(cx).manuscript.clone());
        for press in 0..4 {
            if press > 0 {
                h.update(|cx| player.update(cx, |p, cx| p.primary(cx)));
                assert!(player_until(&mut h, &player, |p| !p.is_busy()));
            }
            // Let the slide run, a frame per redraw.
            let _ = h.settle_until(std::time::Duration::from_secs(3), |h| {
                h.redraw(window);
                h.read(|cx| player.read(cx).now_gap())
                    .is_some_and(|(top, now)| (top - now).abs() <= 2.)
            });
            let (top, now) = h
                .read(|cx| player.read(cx).now_gap())
                .expect("the current row is laid out");
            assert!(
                (top - now).abs() <= 2.,
                "line {press}: its top is at {top}, NOW at {now}"
            );
            // Level with it in the manuscript — from the first line, which
            // needs room above the first file to come down to NOW.
            let source = h
                .read(|cx| manuscript.read(cx).active_line_top(cx))
                .expect("its source is laid out");
            assert!(
                (source - now).abs() <= 2.,
                "line {press}: its source's top is at {source}, NOW at {now}"
            );
        }
        // The choice cards take room from the transcript; the line before
        // them still sits on NOW.
        h.update(|cx| player.update(cx, |p, cx| p.skip(cx)));
        assert!(player_until(&mut h, &player, |p| p.state()
            == crate::player::SessionState::AwaitingChoice));
        let _ = h.settle_until(std::time::Duration::from_secs(3), |h| {
            h.redraw(window);
            h.read(|cx| player.read(cx).now_gap())
                .is_some_and(|(top, now)| (top - now).abs() <= 2.)
        });
        let (top, now) = h
            .read(|cx| player.read(cx).now_gap())
            .expect("the current row is laid out");
        assert!(
            (top - now).abs() <= 2.,
            "with choices: its top is at {top}, NOW at {now}"
        );
    }

    /// A transcript row links back to its source (#3436, ruled 2026-09-02):
    /// hovering shows a go-to-source button in its top-right corner, and
    /// it — or ⌘-click on the row — opens the line; a plain click does
    /// not, so reading never jumps the manuscript.
    #[test]
    fn a_row_opens_its_source_from_its_chip_or_a_cmd_click() {
        use std::{cell::Cell, rc::Rc};
        let mut h = Harness::new();
        let (window, player) = stage_started(&mut h);
        h.advance(std::time::Duration::from_millis(600));
        let opened = Rc::new(Cell::new(0));
        let _watch = {
            let opened = opened.clone();
            h.update(|cx| {
                cx.subscribe(&player, move |_, event: &crate::player::PlayerEvent, _| {
                    if matches!(event, crate::player::PlayerEvent::Navigate { .. }) {
                        opened.set(opened.get() + 1);
                    }
                })
            })
        };
        // Where the row is now — measured again before each click, since a
        // frame of NOW correction or the arrival's rise can still move it.
        let row_at = |h: &mut Harness| {
            // Settled on NOW: nothing still sliding under the pointer.
            let _ = h.settle_until(std::time::Duration::from_secs(3), |h| {
                h.redraw(window);
                h.read(|cx| player.read(cx).now_gap())
                    .is_some_and(|(top, now)| (top - now).abs() <= 1.)
            });
            h.read(|cx| player.read(cx).active_row_bounds())
                .expect("the first line is laid out")
        };
        let middle = |row: gpui::Bounds<gpui::Pixels>| {
            (
                f32::from(row.left() + row.size.width / 3.),
                f32::from(row.center().y),
            )
        };

        let (x, y) = middle(row_at(&mut h));
        h.click_with(window, x, y, gpui::Modifiers::default());
        assert_eq!(opened.get(), 0, "a plain click only reads");

        let (x, y) = middle(row_at(&mut h));
        h.click_with(window, x, y, gpui::Modifiers::command());
        assert_eq!(opened.get(), 1, "⌘-click opens the line's source");

        // The chip: 22px in the row's top-right corner, 6px in and 4px down.
        let row = row_at(&mut h);
        let (x, y) = middle(row);
        let (cx_, cy) = (
            f32::from(row.right()) - 6. - 11.,
            f32::from(row.top()) + 4. + 11.,
        );
        h.hover(window, x, y);
        let shot = scratch_dir("shot").join("provenance.png");
        h.screenshot(window, &shot);
        eprintln!("provenance screenshot: {}", shot.display());
        h.click_with(window, cx_, cy, gpui::Modifiers::default());
        assert_eq!(opened.get(), 2, "the chip opens it too");
    }

    /// Hovering a Player row brackets its source lines in the manuscript
    /// (decision log 2026-10-09) — a story line in the accent, a choice in
    /// the choice colour — and only while the pointer is on it.
    #[test]
    fn hovering_a_row_or_choice_brackets_its_source() {
        let mut h = Harness::new();
        let (window, player) = stage_started(&mut h);
        h.advance(std::time::Duration::from_millis(600));
        let hover = |h: &mut Harness| h.read(|cx| player.read(cx).trail().hover);

        let row = h
            .read(|cx| player.read(cx).active_row_bounds())
            .expect("the first line is laid out");
        h.hover(window, f32::from(row.center().x), f32::from(row.center().y));
        let (loc, choice) = hover(&mut h).expect("the hovered row's source");
        assert!(!choice, "a story line");
        assert_eq!(loc.path, "tower.ink");
        let shot = scratch_dir("shot").join("bracket-line.png");
        h.screenshot(window, &shot);
        eprintln!("bracket screenshot: {}", shot.display());

        // Off the row: nothing bracketed.
        h.hover(window, 5., 5.);
        assert_eq!(hover(&mut h), None, "the bracket goes with the pointer");

        // A choice card, in the choice colour.
        h.update(|cx| player.update(cx, |p, cx| p.skip(cx)));
        assert!(player_until(&mut h, &player, |p| p.state()
            == crate::player::SessionState::AwaitingChoice));
        h.advance(std::time::Duration::from_millis(800));
        let bounds = h.read(|cx| {
            let window = cx
                .windows()
                .into_iter()
                .find(|w| w.window_id() == window.window_id())
                .expect("the window");
            window
                .update(cx, |_, w, _| w.viewport_size())
                .expect("open")
        });
        // The first card sits just above the 58px strip and the second card.
        let card_y = f32::from(bounds.height) - 58. - 10. - 40. - 8. - 20.;
        h.hover(window, f32::from(bounds.width) * 0.75, card_y);
        let shot = scratch_dir("shot").join("bracket-choice.png");
        h.screenshot(window, &shot);
        eprintln!("bracket screenshot: {}", shot.display());
        let (_, choice) = hover(&mut h).expect("the hovered card's source");
        assert!(choice, "a choice is bracketed as one");
    }

    /// Taking a choice marks it in the manuscript — the played rail and a
    /// `chosen` label — and dims the options passed by (the canvas's
    /// Choices and Across frames).
    #[test]
    fn a_taken_choice_is_marked_and_the_rest_are_dimmed() {
        let mut h = Harness::new();
        let (window, player) = stage_started(&mut h);
        h.update(|cx| player.update(cx, |p, cx| p.skip(cx)));
        assert!(player_until(&mut h, &player, |p| p.state()
            == crate::player::SessionState::AwaitingChoice));
        h.update(|cx| player.update(cx, |p, cx| p.choose(0, cx)));
        assert!(player_until(&mut h, &player, |p| !p.is_busy()));
        h.advance(std::time::Duration::from_millis(600));

        let trail = h.read(|cx| player.read(cx).trail());
        let line = |offset: u32| STAGE_STORY[..offset as usize].matches('\n').count() + 1;
        let chosen: Vec<usize> = trail.chosen.iter().map(|l| line(l.start)).collect();
        let passed: Vec<usize> = trail.not_taken.iter().map(|l| line(l.start)).collect();
        assert_eq!(chosen, [12], "`* [Ask about the lamp]` was taken");
        assert_eq!(passed, [13], "`+ [Say nothing]` was passed by");
        assert!(
            trail.played.iter().any(|l| line(l.start) == 12),
            "a taken choice is played: it gets the rail"
        );
        let shot = scratch_dir("shot").join("choice-marks.png");
        h.screenshot(window, &shot);
        eprintln!("choice marks screenshot: {}", shot.display());
    }

    /// The canvas's Away frame: scroll the manuscript away from the line
    /// the story is on and a NOW pill says which way it is; pressing it
    /// goes back.
    #[test]
    fn scrolled_away_the_now_pill_brings_you_back() {
        let dir = scratch_dir("away");
        let mut story = String::from("-> tale\n=== tale ===\nThe first line.\n");
        for n in 0..120 {
            story.push_str(&format!("Line {n} of a long walk.\n"));
        }
        story.push_str("-> END\n");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"tale.ink\"\n")
            .expect("writing the config");
        std::fs::write(dir.join("tale.ink"), story).expect("writing the story");

        let mut h = Harness::new();
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        let (player, manuscript, write) = h.read(|cx| {
            let s = studio.read(cx);
            (s.player.clone(), s.manuscript.clone(), s.write.clone())
        });
        h.dispatch(window, ModeWrite);
        h.dispatch(window, super::Play);
        assert!(player_until(&mut h, &player, |p| p.line_count() == 1 && !p.is_busy()));
        h.advance(std::time::Duration::from_millis(600));
        let away = |h: &mut Harness| h.read(|cx| manuscript.read(cx).now_is_below(cx));
        let synced = h.settle_until(std::time::Duration::from_secs(3), |h| {
            h.redraw(window);
            h.read(|cx| manuscript.read(cx).now_is_below(cx)).is_none()
        });
        assert!(synced, "the playing line starts on NOW: {:?}", away(&mut h));

        // Even a nudge puts the manuscript out of step with the story.
        h.update(|cx| manuscript.update(cx, |m, cx| m.scroll_by(30., cx)));
        h.redraw(window);
        assert_eq!(away(&mut h), Some(false), "a nudge down: NOW is above");
        h.update(|cx| manuscript.update(cx, |m, cx| m.scroll_by(3000., cx)));
        h.advance(std::time::Duration::from_millis(100));
        assert_eq!(
            away(&mut h),
            Some(false),
            "scrolled down past it: it is above"
        );
        let shot = scratch_dir("shot").join("now-pill.png");
        h.screenshot(window, &shot);
        eprintln!("now pill screenshot: {}", shot.display());

        h.update(|cx| {
            manuscript.update(cx, |_, cx| {
                cx.emit(crate::continuous::ManuscriptEvent::BackToNow)
            });
        });
        let _ = write;
        let back = h.settle_until(std::time::Duration::from_secs(3), |h| {
            h.redraw(window);
            h.read(|cx| manuscript.read(cx).now_is_below(cx)).is_none()
        });
        assert!(back, "the pill brought it back: {:?}", away(&mut h));
    }

    /// #3689 case 5 (decision log 2026-12-03): closing the Player leaves
    /// the manuscript where following put it; a pill takes the author back
    /// to where they were before Play.
    #[test]
    fn closing_the_player_stays_and_a_pill_goes_back_to_where_you_were() {
        let dir = scratch_dir("where-you-were");
        let mut story = String::from("-> tale\n=== tale ===\nThe first line.\n");
        for n in 0..120 {
            story.push_str(&format!("Line {n} of a long walk.\n"));
        }
        story.push_str("-> END\n");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"tale.ink\"\n")
            .expect("writing the config");
        std::fs::write(dir.join("tale.ink"), story).expect("writing the story");

        let mut h = Harness::new();
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        let (player, manuscript, write) = h.read(|cx| {
            let s = studio.read(cx);
            (s.player.clone(), s.manuscript.clone(), s.write.clone())
        });
        h.dispatch(window, ModeWrite);
        h.redraw(window);
        // The author is far down the file.
        h.update(|cx| manuscript.update(cx, |m, cx| m.scroll_by(1800., cx)));
        h.redraw(window);
        h.redraw(window);
        let mine = h
            .read(|cx| manuscript.read(cx).anchor(cx))
            .expect("a place");
        assert!(mine.offset > 0, "{mine:?}");

        // Play: following takes the view to the story's first line.
        h.dispatch(window, super::Play);
        assert!(player_until(&mut h, &player, |p| p.line_count() == 1 && !p.is_busy()));
        let followed = h.settle_until(std::time::Duration::from_secs(3), |h| {
            h.redraw(window);
            h.read(|cx| manuscript.read(cx).anchor(cx))
                .is_some_and(|a| a.offset < mine.offset)
        });
        assert!(followed, "following moved the view");
        assert!(
            h.read(|cx| manuscript.read(cx).where_you_were_is_below(cx))
                .is_none(),
            "no pill while the Player is out"
        );
        let at_story = h.read(|cx| manuscript.read(cx).anchor(cx));

        // Close the Player: the view stays, and the pill offers the way back.
        h.update(|cx| write.update(cx, |w, cx| w.close_player(cx)));
        h.advance(std::time::Duration::from_millis(600));
        h.redraw(window);
        assert_eq!(
            h.read(|cx| manuscript.read(cx).anchor(cx)),
            at_story,
            "closing did not move the text"
        );
        assert_eq!(
            h.read(|cx| manuscript.read(cx).where_you_were_is_below(cx)),
            Some(true),
            "the pill points down, to where the author was"
        );
        let shot = scratch_dir("shot").join("where-you-were-pill.png");
        h.screenshot(window, &shot);
        eprintln!("back pill screenshot: {}", shot.display());

        h.update(|cx| manuscript.update(cx, |m, cx| m.back_to_where_you_were(cx)));
        let back = h.settle_until(std::time::Duration::from_secs(3), |h| {
            h.redraw(window);
            h.read(|cx| manuscript.read(cx).anchor(cx))
                .is_some_and(|a| a.path == mine.path && a.offset == mine.offset)
        });
        let now = h.read(|cx| manuscript.read(cx).anchor(cx));
        assert!(back, "back at {mine:?}, not {now:?}");
        assert!(
            h.read(|cx| manuscript.read(cx).where_you_were_is_below(cx))
                .is_none(),
            "and the pill is gone"
        );
    }

    /// Save state end to end (W14, decision log 2026-10-09): a save lands
    /// in the project's `.brink/saves/`; Load restores the story so far and
    /// resumes, attached — saving again writes back, no new slot; Fork
    /// starts unattached, so its save is a new slot; Delete removes one.
    #[test]
    fn save_state_saves_loads_writes_back_forks_and_deletes() {
        let mut h = Harness::new();
        let (window, player) = stage_started(&mut h);
        let studio = h.studio(window).expect("open");
        let root = h.read(|cx| studio.read(cx).project.read(cx).root().to_path_buf());
        h.update(|cx| player.update(cx, |p, cx| p.skip(cx)));
        assert!(player_until(&mut h, &player, |p| p.state()
            == crate::player::SessionState::AwaitingChoice));

        h.update(|cx| player.update(cx, |p, cx| p.save_state(cx)));
        assert!(player_until(&mut h, &player, |p| p.save_ids() == ["save-1"]));
        assert!(
            root.join(".brink/saves/save-1.json").is_file(),
            "in the project"
        );

        // Load it: the story so far comes back, and play resumes.
        h.update(|cx| player.update(cx, |p, cx| p.stop(cx)));
        h.update(|cx| {
            player.update(cx, |p, cx| {
                p.load_save(crate::saves::Store::Project, "save-1", false, cx)
            });
        });
        assert!(player_until(&mut h, &player, |p| !p.is_busy()
            && p.has_line("The fog sits")));
        // Attached: saving again writes back.
        h.update(|cx| player.update(cx, |p, cx| p.save_state(cx)));
        h.advance(std::time::Duration::from_millis(100));
        assert!(player_until(&mut h, &player, |p| !p.is_busy()));
        assert_eq!(
            h.read(|cx| player.read(cx).save_ids()),
            ["save-1"],
            "written back"
        );

        // Fork: unattached, so its save is a new slot.
        h.update(|cx| {
            player.update(cx, |p, cx| {
                p.load_save(crate::saves::Store::Project, "save-1", true, cx)
            });
        });
        assert!(player_until(&mut h, &player, |p| !p.is_busy()));
        h.update(|cx| player.update(cx, |p, cx| p.save_state(cx)));
        assert!(player_until(&mut h, &player, |p| p.save_ids() == ["save-1", "save-2"]));

        h.update(|cx| {
            player.update(cx, |p, cx| {
                p.delete_save(crate::saves::Store::Project, "save-2", cx)
            });
        });
        assert_eq!(
            h.read(|cx| player.read(cx).save_ids()),
            ["save-1"],
            "deleted"
        );
    }

    /// Rewind (#3665): `<<` steps one line back per press, marking it
    /// undone until the story moves on; `|<` goes back to just before the
    /// last choice — the cards again, the echo gone.
    #[test]
    fn rewind_steps_back_and_returns_to_the_choice() {
        let mut h = Harness::new();
        h.update(|cx| {
            brink_gpui_shell::settings::update(cx, |s| {
                s.autoplay_ms = brink_gpui_shell::settings::MIN_AUTOPLAY_MS;
            });
        });
        let (_, player) = stage_started(&mut h);
        for _ in 0..3 {
            h.update(|cx| player.update(cx, |p, cx| p.primary(cx)));
            assert!(player_until(&mut h, &player, |p| !p.is_busy()));
        }
        let lines = |h: &mut Harness| h.read(|cx| player.read(cx).line_count());
        let before = lines(&mut h);
        assert!(before >= 3, "{before} lines");

        // << goes back one line per press — no timer.
        for _ in 0..2 {
            h.update(|cx| player.update(cx, |p, cx| p.back_one_line(cx)));
            assert!(player_until(&mut h, &player, |p| !p.is_busy()));
        }
        assert_eq!(lines(&mut h), before - 2, "two presses, two lines back");
        h.advance(std::time::Duration::from_millis(1000));
        assert_eq!(lines(&mut h), before - 2, "and nothing more on its own");
        assert!(
            !h.read(|cx| player.read(cx).trail().undone).is_empty(),
            "the lines rewound past are marked undone"
        );
        // Playing on settles them.
        h.update(|cx| player.update(cx, |p, cx| p.primary(cx)));
        assert!(player_until(&mut h, &player, |p| !p.is_busy()));
        assert!(
            h.read(|cx| player.read(cx).trail().undone).is_empty(),
            "moved on"
        );

        // Take a choice, then |< back to it.
        h.update(|cx| player.update(cx, |p, cx| p.skip(cx)));
        assert!(player_until(&mut h, &player, |p| p.state()
            == crate::player::SessionState::AwaitingChoice));
        h.update(|cx| player.update(cx, |p, cx| p.choose(0, cx)));
        assert!(player_until(&mut h, &player, |p| !p.is_busy()));
        h.update(|cx| player.update(cx, |p, cx| p.back_to_choice(cx)));
        assert!(player_until(&mut h, &player, |p| p.state()
            == crate::player::SessionState::AwaitingChoice));
        let trail = h.read(|cx| player.read(cx).trail());
        assert!(
            trail.chosen.is_empty(),
            "the choice is untaken again: {:?}",
            trail.chosen
        );
        assert!(trail.not_taken.is_empty(), "and nothing is dimmed");
    }

    /// Replay on recompile (decision log 2026-12-01): an edit to a line
    /// already played shows up in the running story, which is back where
    /// it was — the same choice taken, as many lines past it — and rewind
    /// reaches back across the edit (2026-12-03).
    #[test]
    fn an_edit_replays_the_running_story_and_rewind_crosses_it() {
        let mut h = Harness::new();
        let (window, player) = stage_started(&mut h);
        let studio = h.studio(window).expect("open");
        h.update(|cx| player.update(cx, |p, cx| p.skip(cx)));
        assert!(player_until(&mut h, &player, |p| p.state()
            == crate::player::SessionState::AwaitingChoice));
        h.update(|cx| player.update(cx, |p, cx| p.choose(0, cx)));
        assert!(player_until(&mut h, &player, |p| !p.is_busy()));
        h.update(|cx| player.update(cx, |p, cx| p.primary(cx)));
        assert!(player_until(&mut h, &player, |p| !p.is_busy()));
        let lines = h.read(|cx| player.read(cx).line_count());
        let chosen = h.read(|cx| player.read(cx).trail().chosen.len());
        assert_eq!(chosen, 1);

        h.update(|cx| {
            let project = studio.read(cx).project.clone();
            project.update(cx, |p, cx| {
                p.edit(
                    "tower.ink",
                    STAGE_STORY.replace("knock against the pier", "knock, edited"),
                    None,
                    cx,
                );
            });
        });
        assert!(
            player_until(&mut h, &player, |p| !p.is_busy()
                && !p.is_stale()
                && p.has_line("knock, edited")),
            "the edit reached the running story"
        );
        assert!(!h.read(|cx| player.read(cx).has_line("against the pier")));
        assert_eq!(
            h.read(|cx| player.read(cx).line_count()),
            lines,
            "same place"
        );
        assert_eq!(
            h.read(|cx| player.read(cx).trail().chosen.len()),
            1,
            "the choice echoed again"
        );

        // |< reaches the choice taken before the edit.
        h.update(|cx| player.update(cx, |p, cx| p.back_to_choice(cx)));
        assert!(player_until(&mut h, &player, |p| p.state()
            == crate::player::SessionState::AwaitingChoice));
        assert!(h.read(|cx| player.read(cx).has_line("knock, edited")));
    }

    /// A new line arrives without a jump: it lays out under the one
    /// before and the transcript slides up until it meets NOW — never
    /// snapped to the top and back, never past NOW, settling on it. Sampled
    /// a frame at a time (each redraw is a frame later).
    #[test]
    fn a_new_line_slides_up_to_now_without_jumping() {
        let mut h = Harness::new();
        let (window, player) = stage_started(&mut h);
        for _ in 0..2 {
            h.update(|cx| player.update(cx, |p, cx| p.primary(cx)));
            assert!(player_until(&mut h, &player, |p| !p.is_busy()));
            h.advance(std::time::Duration::from_millis(800));
        }
        let now = h
            .read(|cx| player.read(cx).now_gap())
            .map(|(_, now)| now)
            .expect("laid out");
        h.update(|cx| player.update(cx, |p, cx| p.primary(cx)));
        let mut tops = Vec::new();
        for _ in 0..30 {
            h.redraw(window);
            if let Some((top, _)) = h.read(|cx| player.read(cx).now_gap()) {
                tops.push(top);
            }
            std::thread::sleep(std::time::Duration::from_millis(12));
        }
        assert!(
            tops.iter().all(|&t| t >= now - 1.),
            "never above NOW (no snap to the top): {tops:?}"
        );
        assert!(
            tops.windows(2).all(|w| w[1] <= w[0] + 0.5),
            "only ever moving up onto it: {tops:?}"
        );
        assert!(
            tops.last().is_some_and(|t| (t - now).abs() <= 2.),
            "settling on NOW: {tops:?}"
        );
    }

    /// F5 with nothing running starts the story — a debugger's F5 starts
    /// what it has nothing to continue.
    #[test]
    fn f5_starts_an_idle_story() {
        let mut h = Harness::new();
        let window = h.open(&stage_project());
        let studio = h.studio(window).expect("open");
        let player = h.read(|cx| studio.read(cx).player.clone());
        h.dispatch(window, ModeWrite);
        h.dispatch(window, super::DebugContinue);
        assert!(
            player_until(&mut h, &player, |p| p.line_count() >= 1),
            "F5 started it"
        );
    }

    /// At a choice point NOW is where the choices are offered; hovering a
    /// Player row brings its source to NOW without moving the caret, and
    /// the pointer leaving the Player goes back (decision log 2026-10-09).
    #[test]
    fn choices_sit_on_now_and_hovers_peek_and_come_back() {
        let mut h = Harness::new();
        let (window, player) = stage_started(&mut h);
        let studio = h.studio(window).expect("open");
        let manuscript = h.read(|cx| studio.read(cx).manuscript.clone());
        h.update(|cx| player.update(cx, |p, cx| p.skip(cx)));
        assert!(player_until(&mut h, &player, |p| p.state()
            == crate::player::SessionState::AwaitingChoice));
        let now = h.read(|cx| crate::player::now_line_for_test(cx, window));
        let offset_of = |needle: &str| {
            u32::try_from(STAGE_STORY.find(needle).expect("in the story")).expect("small")
        };
        let top_of = |h: &mut Harness, needle: &str| {
            h.read(|cx| {
                manuscript
                    .read(cx)
                    .offset_top("tower.ink", offset_of(needle), cx)
            })
        };
        let settled = |h: &mut Harness, needle: &str| {
            h.settle_until(std::time::Duration::from_secs(3), |h| {
                h.redraw(window);
                top_of(h, needle).is_some_and(|t| (t - now).abs() <= 2.)
            })
        };
        assert!(
            settled(&mut h, "* [Ask about the lamp]"),
            "the choices sit on NOW: {:?} vs {now}",
            top_of(&mut h, "* [Ask about the lamp]")
        );
        let caret = h.read(|cx| manuscript.read(cx).caret_in("tower.ink", cx));

        // Hover the first row: its source comes to NOW; the caret stays.
        let first = h
            .read(|cx| player.read(cx).row_bounds(0))
            .expect("the first row");
        h.hover(
            window,
            f32::from(first.center().x),
            f32::from(first.center().y),
        );
        assert!(
            settled(&mut h, "The fog sits"),
            "the hovered line peeks at NOW"
        );
        assert_eq!(
            h.read(|cx| manuscript.read(cx).caret_in("tower.ink", cx)),
            caret,
            "a peek never moves the caret"
        );

        // Off the Player: back to the choices.
        h.hover(window, 10., 600.);
        assert!(settled(&mut h, "* [Ask about the lamp]"), "back at NOW");
    }

    /// Closing Write mode's Player stops following — the manuscript is the
    /// author's while it is away, and there is no NOW — and opening it
    /// again resumes at NOW (decision log 2026-10-09).
    #[test]
    fn closing_the_player_stops_following_and_opening_resumes() {
        let mut h = Harness::new();
        let (window, player) = stage_started(&mut h);
        let studio = h.studio(window).expect("open");
        let manuscript = h.read(|cx| studio.read(cx).manuscript.clone());
        h.update(|cx| player.update(cx, |p, cx| p.primary(cx)));
        assert!(player_until(&mut h, &player, |p| !p.is_busy()));

        h.dispatch(window, super::TogglePlayer);
        assert!(!player_open(&mut h, window));
        assert!(
            h.read(|cx| player.read(cx).is_follow_paused()),
            "following stopped"
        );
        assert!(
            h.read(|cx| player.read(cx).trail().now.is_none()),
            "no NOW while away"
        );
        h.update(|cx| manuscript.update(cx, |m, cx| m.scroll_by(200., cx)));
        h.redraw(window);
        assert_eq!(
            h.read(|cx| manuscript.read(cx).now_is_below(cx)),
            None,
            "no pill: scrolling is just writing"
        );

        h.dispatch(window, super::TogglePlayer);
        assert!(player_open(&mut h, window));
        assert!(
            !h.read(|cx| player.read(cx).is_follow_paused()),
            "following again"
        );
        let synced = h.settle_until(std::time::Duration::from_secs(3), |h| {
            h.redraw(window);
            h.read(|cx| manuscript.read(cx).now_is_below(cx)).is_none()
        });
        assert!(synced, "and back at NOW");
    }

    /// A choice point whose choices lie far apart (long bodies between
    /// them) still puts the first choice on NOW — following used to select
    /// the whole span and chase the caret to its far end — and hovering a
    /// choice card centres that choice and its body (decision log
    /// 2026-10-09).
    #[test]
    fn spread_out_choices_stay_on_now_and_a_hovered_choice_centres_its_block() {
        let dir = scratch_dir("spread");
        let mut story = String::from(
            "-> pick\n=== pick ===\nWhich way?\n+ [Left]\n    You go left.\n    It is cold.\n    -> pick\n",
        );
        story.push_str("+ [Right]\n");
        for n in 0..80 {
            story.push_str(&format!("    Step {n} to the right.\n"));
        }
        story.push_str("    -> END\n");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"way.ink\"\n").expect("config");
        std::fs::write(dir.join("way.ink"), &story).expect("story");

        let mut h = Harness::new();
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        let (player, manuscript) = h.read(|cx| {
            (
                studio.read(cx).player.clone(),
                studio.read(cx).manuscript.clone(),
            )
        });
        h.dispatch(window, ModeWrite);
        h.dispatch(window, super::Play);
        assert!(player_until(&mut h, &player, |p| p.state()
            == crate::player::SessionState::AwaitingChoice
            || p.line_count() > 0));
        h.update(|cx| player.update(cx, |p, cx| p.skip(cx)));
        assert!(player_until(&mut h, &player, |p| p.state()
            == crate::player::SessionState::AwaitingChoice));
        let synced = h.settle_until(std::time::Duration::from_secs(3), |h| {
            h.redraw(window);
            h.read(|cx| manuscript.read(cx).now_is_below(cx)).is_none()
        });
        assert!(
            synced,
            "the choices sit on NOW, the caret not chasing their far end"
        );
        let left = u32::try_from(story.find("+ [Left]").expect("left")).expect("small");
        let caret = h.read(|cx| manuscript.read(cx).caret_in("way.ink", cx));
        assert!(
            caret.is_some_and(|c| (left as usize..left as usize + "+ [Left]".len()).contains(&c)),
            "the caret is on the first choice's line: {caret:?}"
        );

        // The choice point asked for the file's outline; let it arrive.
        assert!(h.settle_until(std::time::Duration::from_secs(5), |h| {
            h.read(|cx| manuscript.read(cx).has_outline_for_test("way.ink"))
        }));
        // Hover the first card: `+ [Left]` and its body, centred.
        let (w, hh) = h.read(|cx| {
            let win = cx
                .windows()
                .into_iter()
                .find(|x| x.window_id() == window.window_id())
                .expect("the window");
            win.update(cx, |_, w, _| {
                let s = w.viewport_size();
                (f32::from(s.width), f32::from(s.height))
            })
            .expect("open")
        });
        let first_card = hh - 58. - 10. - 40. - 8. - 20.;
        h.hover(window, w * 0.75, first_card);
        let body = u32::try_from(story.find("It is cold.").expect("body")).expect("small");
        let centred = h.settle_until(std::time::Duration::from_secs(3), |h| {
            h.redraw(window);
            let (top, bottom, view) = h.read(|cx| {
                let m = manuscript.read(cx);
                (
                    m.offset_top("way.ink", left, cx),
                    m.offset_top("way.ink", body, cx),
                    m.view_bounds_for_test(),
                )
            });
            match (top, bottom, view) {
                (Some(top), Some(bottom), Some((vt, vb))) => {
                    let above = top - vt;
                    let below = vb - bottom;
                    top > vt && bottom < vb && (above - below).abs() < 120.
                }
                _ => false,
            }
        });
        let dbg = h.read(|cx| {
            let m = manuscript.read(cx);
            (
                m.offset_top("way.ink", left, cx),
                m.offset_top("way.ink", body, cx),
                m.view_bounds_for_test(),
                m.has_outline_for_test("way.ink"),
                player.read(cx).trail().hover,
            )
        });
        assert!(
            centred,
            "the hovered choice and its body sit in the middle: {dbg:?}"
        );

        // Its bracket runs the whole block: `+ [Left]` down to `-> pick`,
        // not the choice line alone (decision log 2026-10-09).
        let line = |needle: &str| {
            story[..story.find(needle).expect("in the story")]
                .matches('\n')
                .count()
        };
        assert_eq!(
            h.read(|cx| manuscript.read(cx).bracket_lines_for_test(cx)),
            Some((line("+ [Left]"), line("    -> pick"))),
        );
    }

    /// A long list of choices takes at most half the Player and scrolls in
    /// place; the transcript keeps the other half (decision log 2026-10-09).
    #[test]
    fn many_choices_take_at_most_half_the_player() {
        let dir = scratch_dir("many");
        let mut story = String::from("-> room\n=== room ===\nYou look around the room.\n");
        for n in 1..=15 {
            story.push_str(&format!(
                "+ [Thing {n}]\n    You look at thing {n}.\n    -> room\n"
            ));
        }
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"room.ink\"\n")
            .expect("config");
        std::fs::write(dir.join("room.ink"), &story).expect("story");

        let mut h = Harness::new();
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        let player = h.read(|cx| studio.read(cx).player.clone());
        h.dispatch(window, ModeWrite);
        h.dispatch(window, super::Play);
        assert!(player_until(&mut h, &player, |p| p.line_count() > 0 && !p.is_busy()));
        h.update(|cx| player.update(cx, |p, cx| p.skip(cx)));
        assert!(player_until(&mut h, &player, |p| p.state()
            == crate::player::SessionState::AwaitingChoice));
        h.advance(std::time::Duration::from_millis(1500));
        let shot = scratch_dir("shot").join("many-choices.png");
        h.screenshot(window, &shot);
        eprintln!("many choices screenshot: {}", shot.display());
        let (transcript, window_h) = h.read(|cx| {
            let height = crate::player::now_line_for_test(cx, window) / 0.4;
            (player.read(cx).transcript_height(), height)
        });
        assert!(
            transcript > window_h * 0.35,
            "15 cards leave the transcript its room: {transcript} of {window_h}"
        );
    }

    /// `>|` runs straight to the next stop — here, the first choice.
    #[test]
    fn skip_runs_to_the_choice() {
        let mut h = Harness::new();
        let (_, player) = stage_started(&mut h);
        h.update(|cx| player.update(cx, |p, cx| p.skip(cx)));
        assert!(
            player_until(&mut h, &player, |p| p.state()
                == crate::player::SessionState::AwaitingChoice),
            "skip stops at the choice"
        );
    }

    /// `>>` plays on at the Settings pace and stops itself at a choice.
    #[test]
    fn autoplay_plays_on_and_stops_at_the_choice() {
        let mut h = Harness::new();
        h.update(|cx| {
            brink_gpui_shell::settings::update(cx, |s| {
                s.autoplay_ms = brink_gpui_shell::settings::MIN_AUTOPLAY_MS;
            });
        });
        let (_, player) = stage_started(&mut h);
        h.update(|cx| player.update(cx, |p, cx| p.toggle_autoplay(cx)));
        assert!(h.read(|cx| player.read(cx).is_autoplaying()));
        assert!(
            autoplay_until(&mut h, &player, |p| p.state()
                == crate::player::SessionState::AwaitingChoice),
            "autoplay reaches the choice"
        );
        let (autoplaying, lines) = h.read(|cx| {
            (
                player.read(cx).is_autoplaying(),
                player.read(cx).line_count(),
            )
        });
        assert!(!autoplaying, "a choice ends autoplay");
        assert!(lines >= 4, "it played the run on its own: {lines} lines");
    }

    /// A breakpoint on the line after a line of text: the stop shows that
    /// text as provisional (ink has not finished it — the next line might
    /// glue on), and one ▶ confirms it and plays the held line, so the view
    /// never goes back up to it (decision log 2026-12-03).
    #[test]
    fn a_hold_shows_the_unfinished_line_and_one_press_plays_on() {
        let dir = scratch_dir("provisional");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"tale.ink\"\n")
            .expect("writing the config");
        std::fs::write(
            dir.join("tale.ink"),
            "-> tale\n=== tale ===\n~ temp x = 1\nOpening.\n\nThe rain begins.\nMore.\n-> END\n",
        )
        .expect("writing the story");
        let mut h = Harness::new();
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        let (player, project) = h.read(|cx| {
            let s = studio.read(cx);
            (s.player.clone(), s.project.clone())
        });
        h.dispatch(window, ModeWrite);
        h.update(|cx| project.update(cx, |p, cx| p.toggle_breakpoint("tale.ink", 6, cx)));
        h.settle();
        h.dispatch(window, super::Play);
        assert!(player_until(&mut h, &player, |p| p.held().is_some() && !p.is_busy()));
        let (lines, provisional) = h.read(|cx| {
            let p = player.read(cx);
            (p.line_count(), p.provisional())
        });
        assert_eq!(lines, 0, "nothing delivered yet");
        assert_eq!(provisional, ["Opening."]);
        h.advance(std::time::Duration::from_millis(600));
        let shot = scratch_dir("shot").join("provisional.png");
        h.screenshot(window, &shot);
        eprintln!("provisional screenshot: {}", shot.display());

        h.update(|cx| player.update(cx, |p, cx| p.primary(cx)));
        assert!(player_until(&mut h, &player, |p| !p.is_busy()));
        let (lines, provisional, rain) = h.read(|cx| {
            let p = player.read(cx);
            (
                p.line_count(),
                p.provisional(),
                p.has_line("The rain begins"),
            )
        });
        assert_eq!(lines, 2, "the provisional line and the held one");
        assert!(rain);
        assert!(provisional.is_empty());
    }

    /// Autoplay holds BEFORE a breakpoint's line — not after it played.
    #[test]
    fn autoplay_holds_before_a_breakpoint_line() {
        let mut h = Harness::new();
        h.update(|cx| {
            brink_gpui_shell::settings::update(cx, |s| {
                s.autoplay_ms = brink_gpui_shell::settings::MIN_AUTOPLAY_MS;
            });
        });
        let (window, player) = stage_started(&mut h);
        let studio = h.studio(window).expect("open");
        let project = h.read(|cx| studio.read(cx).project.clone());
        // tower.ink line 11: "The boats knock against the pier."
        h.update(|cx| {
            project.update(cx, |p, cx| {
                p.toggle_breakpoint("tower.ink", 11, cx);
            });
        });
        // The marks reach the worker on their own; give them a frame.
        h.settle();
        h.update(|cx| player.update(cx, |p, cx| p.toggle_autoplay(cx)));
        // The status names where it will stop, looked ahead on a copy.
        let said = h.settle_until(std::time::Duration::from_secs(5), |h| {
            h.read(|cx| player.read(cx).status_label(cx))
                .contains("stops at ● tower.ink 11")
        });
        assert!(
            said,
            "status: {}",
            h.read(|cx| player.read(cx).status_label(cx))
        );
        assert!(
            autoplay_until(&mut h, &player, |p| p.held().is_some()),
            "the breakpoint holds the story"
        );
        let (held, autoplaying, has_boats) = h.read(|cx| {
            let p = player.read(cx);
            (p.held().cloned(), p.is_autoplaying(), p.has_line("boats"))
        });
        assert_eq!(held, Some(("tower.ink".to_owned(), 11)));
        assert!(!autoplaying, "a hold ends autoplay");
        assert!(!has_boats, "held before the line, not after it played");
    }

    /// The Stage pictures: the same session in Write (beside the
    /// manuscript, no Step) and Script (a centre tab, with Step), past
    /// one choice so the echo shows, for checking by eye.
    #[test]
    fn the_stage_player_pictures() {
        let mut h = Harness::new();
        let (window, player) = stage_started(&mut h);
        let waiting = |h: &mut Harness| {
            h.update(|cx| player.update(cx, |p, cx| p.skip(cx)));
            player_until(h, &player, |p| {
                p.state() == crate::player::SessionState::AwaitingChoice
            })
        };
        assert!(waiting(&mut h), "the story never reached its first choice");
        h.update(|cx| player.update(cx, |p, cx| p.choose(0, cx)));
        assert!(player_until(&mut h, &player, |p| !p.is_busy()));
        // One line of the lamp scene, so a "next" line is marked.
        h.update(|cx| player.update(cx, |p, cx| p.primary(cx)));
        assert!(player_until(&mut h, &player, |p| !p.is_busy()));
        // Mid-arrival first: the newest row on its way in.
        h.advance(std::time::Duration::from_millis(120));
        let shot = scratch_dir("shot").join("stage-arriving.png");
        h.screenshot(window, &shot);
        eprintln!("stage screenshot: {}", shot.display());
        // Arrivals run on the harness's simulated clock: let them finish.
        h.advance(std::time::Duration::from_millis(600));
        let shot = scratch_dir("shot").join("stage-write.png");
        h.screenshot(window, &shot);
        eprintln!("stage screenshot: {}", shot.display());
        h.dispatch(window, ModeScript);
        h.dispatch(window, super::Play);
        let shot = scratch_dir("shot").join("stage-script.png");
        h.screenshot(window, &shot);
        eprintln!("stage screenshot: {}", shot.display());
    }

    /// A small ink story with every row kind the sidebar draws.
    const OUTLINE_STORY: &str = "VAR gold = 5\nCONST NAME = \"Ada\"\n\n-> start\n\n=== start ===\nThe lamp gutters.\n* [Run] -> start.second\n\n= second\nYou run.\n-> DONE\n\n=== market ===\nStalls everywhere.\n-> DONE\n\n=== function twice(x) ===\n~ return x * 2\n";

    fn outline_project() -> std::path::PathBuf {
        let dir = scratch_dir("outline");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"story.ink\"\n")
            .expect("writing the config");
        std::fs::write(dir.join("story.ink"), OUTLINE_STORY).expect("writing the story");
        dir
    }

    /// #3657: Reveal in Program Explorer, on a narrative line, opens the
    /// Program view on the instructions that line compiled to; on a line
    /// that compiled to nothing it says so instead.
    #[test]
    fn reveal_in_program_explorer_lands_on_the_lines_instructions() {
        let mut h = Harness::new();
        let window = h.open(&outline_project());
        let studio = h.studio(window).expect("open");
        let text = "Stalls everywhere.";
        let start = OUTLINE_STORY.find(text).expect("the line");
        let end = start + text.len();
        let line = OUTLINE_STORY[..start].matches('\n').count();
        let reveal =
            |start: usize, end: usize, line: usize| crate::editor_menu::RevealInstructions {
                path: "story.ink".to_owned(),
                start: u32::try_from(start).expect("small"),
                end: u32::try_from(end).expect("small"),
                line: u32::try_from(line).expect("small"),
            };
        h.dispatch(window, reveal(start, end, line));
        let landed =
            |h: &mut Harness| h.read(|cx| studio.read(cx).program.read(cx).highlighted_source());
        assert!(
            h.settle_until(std::time::Duration::from_secs(30), |h| landed(h).is_some()),
            "the Program view landed on an instruction"
        );
        let (path, at) = landed(&mut h).expect("just waited for it");
        assert_eq!(path, "story.ink");
        assert!(
            (start..end).contains(&(at as usize)),
            "the instruction came from the line: {at} not in {start}..{end}"
        );

        // A blank line compiled to nothing: a notice, not a jump.
        let blank = OUTLINE_STORY.find("\n\n").expect("a blank line") + 1;
        let blank_line = OUTLINE_STORY[..blank].matches('\n').count();
        h.dispatch(window, reveal(blank, blank, blank_line));
        assert!(
            h.settle_until(std::time::Duration::from_secs(10), |h| {
                notices(h).iter().any(|n| {
                    n == &format!("No compiled instructions for story.ink:{}.", blank_line + 1)
                })
            }),
            "{:?}",
            notices(&mut h)
        );
    }

    /// W4–W6: the sidebar opens from its toggle, and the caret's place —
    /// here, put there by a sidebar click — is the title bar's crumb.
    #[test]
    fn the_writing_sidebar_follows_the_caret_into_its_stitch() {
        let mut h = Harness::new();
        let window = h.open(&outline_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        h.dispatch(window, super::ToggleWritingSidebar);
        let open = h.read(|cx| studio.read(cx).write.read(cx).is_sidebar_open());
        assert!(open);

        let second = OUTLINE_STORY.find("= second").expect("the stitch") + 2;
        h.update(|cx| {
            let write = studio.read(cx).write.clone();
            write.update(cx, |w, cx| w.reveal_at("story.ink", second, cx));
        });
        let crumb = |h: &mut Harness| {
            h.read(|cx| {
                let s = studio.read(cx);
                s.write.read(cx).crumb(cx).map(|c| c.text())
            })
        };
        // The file shows at once; the knot and stitch once the outline lands.
        let found = h.settle_until(std::time::Duration::from_secs(10), |h| {
            crumb(h).is_some_and(|c| c.contains('\u{203a}'))
        });
        assert!(found, "the outline never arrived");
        assert_eq!(
            crumb(&mut h).as_deref(),
            Some("story \u{203a} start \u{203a} second")
        );

        // The structure column starts off, and its toggle widens the
        // sidebar — and the title bar's strip, which is told the width.
        let width = |h: &mut Harness| {
            h.read(|cx| studio.read(cx).write.read(cx).sidebar_strip().map(|s| s.to))
        };
        assert_eq!(width(&mut h), Some(gpui::px(240.)), "Files alone, at first");
        h.dispatch(window, super::ToggleStructureColumn);
        assert_eq!(
            width(&mut h),
            Some(gpui::px(480.)),
            "and Structure beside it"
        );
        // It slides there from the width the sidebar had: the strip and
        // the sidebar run from one to the other, not jump.
        let from = h.read(|cx| {
            studio
                .read(cx)
                .write
                .read(cx)
                .sidebar_strip()
                .map(|s| s.from)
        });
        assert_eq!(from, Some(gpui::px(240.)), "from Files alone");

        // Closing slides it away: sliding OUT, then gone.
        h.dispatch(window, super::ToggleWritingSidebar);
        let sliding = h.read(|cx| studio.read(cx).write.read(cx).sidebar_strip());
        assert!(
            sliding.is_none() || sliding.is_some_and(|s| s.to == gpui::px(0.)),
            "a closing sidebar slides out: {sliding:?}"
        );
        h.advance(brink_gpui_shell::workspace::SLIDE);
        let gone = h.read(|cx| studio.read(cx).write.read(cx).sidebar_strip());
        assert_eq!(
            gone, None,
            "the slide out finishes, and the sidebar is gone"
        );
    }

    /// The Files column is a Binder: a story file opens in the manuscript,
    /// anything else — here `brink.toml` — in Script, which can show it.
    #[test]
    fn the_files_column_opens_story_files_in_write_and_the_rest_in_script() {
        let mut h = Harness::new();
        let window = h.open(&outline_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        h.dispatch(window, super::ToggleWritingSidebar);
        let emit = |h: &mut Harness, path: &str| {
            let path = path.to_owned();
            h.update(|cx| {
                let files = studio.read(cx).write.read(cx).files().clone();
                files.update(cx, |_, cx| {
                    cx.emit(crate::binder::BinderEvent::Open { path, offset: None });
                });
            });
        };
        emit(&mut h, "story.ink");
        assert_eq!(mode(&mut h, window), EditorView::Write);
        emit(&mut h, "brink.toml");
        assert_eq!(mode(&mut h, window), EditorView::Script);
    }

    /// From Script, the sidebar's gesture goes to Write with it open.
    #[test]
    fn the_sidebar_toggle_from_script_goes_to_write_with_it_open() {
        let mut h = Harness::new();
        let window = h.open(&outline_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeScript);
        h.dispatch(window, super::ToggleWritingSidebar);
        assert_eq!(mode(&mut h, window), EditorView::Write);
        assert!(h.read(|cx| studio.read(cx).write.read(cx).is_sidebar_open()));
    }

    /// W9: the chip counts the story's prose, not its markup.
    #[test]
    fn the_chip_counts_the_prose_words() {
        let mut h = Harness::new();
        let window = h.open(&outline_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        let words = |h: &mut Harness| h.read(|cx| studio.read(cx).write.read(cx).counts(cx).0);
        // "The lamp gutters." "Run" "You run." "Stalls everywhere."
        let counted = h.settle_until(std::time::Duration::from_secs(10), |h| words(h) == 8);
        assert!(counted, "counted {} words, not 8", words(&mut h));
    }

    /// The picture: Script mode's lean status bar (S1).
    #[test]
    fn the_lean_status_bar_picture() {
        let mut h = Harness::new();
        let window = h.open(&outline_project());
        h.dispatch(window, ModeScript);
        let shot = scratch_dir("shot").join("script.png");
        h.screenshot(window, &shot);
        eprintln!("script screenshot: {}", shot.display());
    }

    /// ⌘= / ⌘- / ⌘0 size the editor's text — the setting, and what every
    /// editor reads (the theme's mono size) — through the real keymap.
    #[test]
    fn the_zoom_keys_size_the_editor_text() {
        let mut h = Harness::new();
        let window = h.open(&outline_project());
        h.dispatch(window, ModeWrite);
        let size = |h: &mut Harness| {
            h.read(|cx| {
                use gpui_component::ActiveTheme as _;
                (
                    brink_gpui_shell::settings::AppSettings::get(cx).editor_font_size,
                    f32::from(cx.theme().mono_font_size),
                )
            })
        };
        let start = size(&mut h).0;
        assert_eq!(start, brink_gpui_shell::settings::DEFAULT_EDITOR_FONT_SIZE);

        h.press(window, "cmd-=");
        assert_eq!(size(&mut h), (start + 1., start + 1.), "⌘= grows it");
        h.press(window, "cmd--");
        h.press(window, "cmd--");
        assert_eq!(size(&mut h), (start - 1., start - 1.), "⌘- shrinks it");
        for _ in 0..40 {
            h.press(window, "cmd--");
        }
        assert_eq!(
            size(&mut h).0,
            brink_gpui_shell::settings::MIN_EDITOR_FONT_SIZE,
            "and stops at the floor"
        );
        h.press(window, "cmd-0");
        assert_eq!(size(&mut h), (start, start), "⌘0 puts it back");
    }

    /// ⌘= while typing in the manuscript keeps the keyboard where it was:
    /// the section's editor is the same one, still focused, and its height
    /// follows the new row height. (It used to rebuild every section,
    /// which took the focus — and the caret — with it.)
    #[test]
    fn zooming_keeps_the_manuscripts_focus_and_remeasures() {
        let mut h = Harness::new();
        let window = h.open(&outline_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        let probe = |h: &mut Harness| {
            h.app_window(window, |window, cx| {
                let manuscript = studio.read(cx).manuscript.clone();
                manuscript.read(cx).probe_section("story.ink", window, cx)
            })
        };
        let handle = h.read(|cx| {
            let manuscript = studio.read(cx).manuscript.clone();
            manuscript.read(cx).section_focus("story.ink", cx)
        });
        assert!(handle.is_some(), "the section is mounted");
        let handle = handle.expect("just asserted above");
        h.app_window(window, |window, cx| window.focus(&handle, cx));
        h.settle();
        let (before, has_focus, _, _) = probe(&mut h).expect("a laid-out section");
        assert!(has_focus);

        h.press(window, "cmd-=");
        h.press(window, "cmd-=");
        let (after, has_focus, height, needs) = probe(&mut h).expect("still there");
        assert_eq!(after, before, "the same editor, not a rebuilt one");
        assert!(has_focus, "and the keyboard is still in it");
        assert!(
            (height - needs).abs() < 0.5,
            "the section follows the new row height: given {height}, needs {needs}"
        );
    }

    /// Write mode's panes take a drag, within their range, and keep it:
    /// a drop saves every width with the layout, and an unrelated layout
    /// save (a mode switch) carries them through.
    #[test]
    fn write_panes_resize_clamp_and_are_saved() {
        use crate::write_view::Pane;
        let mut h = Harness::new();
        let window = h.open(&outline_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        h.dispatch(window, super::ToggleWritingSidebar);
        let write = h.read(|cx| studio.read(cx).write.clone());
        h.update(|cx| {
            write.update(cx, |w, cx| {
                w.drag_pane(Pane::Files, 300., 1200., cx);
                w.drag_pane(Pane::Player, 1200. - 50., 1200., cx);
            });
        });
        let (files, player, strip) = h.read(|cx| {
            let w = write.read(cx);
            (
                w.width_of(Pane::Files),
                w.width_of(Pane::Player),
                w.sidebar_strip().map(|s| s.to),
            )
        });
        assert_eq!(files, 300.);
        assert!(
            (player - 0.3).abs() < f32::EPSILON,
            "a drag past the Player's minimum share stops there: {player}"
        );
        assert_eq!(strip, Some(gpui::px(300.)), "the title bar's strip follows");

        h.update(|cx| write.update(cx, |w, cx| w.save_panes(cx)));
        h.dispatch(window, ModeScript);
        let saved = h.read(|cx| {
            brink_gpui_shell::settings::AppSettings::get(cx)
                .layout
                .panes
                .get("write.files")
                .copied()
        });
        assert_eq!(
            saved,
            Some(300.),
            "saved, and carried through a mode switch"
        );
    }

    /// The picture: the manuscript's centred column, at the default width,
    /// between the sidebar and the Player.
    #[test]
    fn the_manuscript_column_picture() {
        let mut h = Harness::new();
        let window = h.open(&outline_project());
        h.dispatch(window, ModeWrite);
        let shot = scratch_dir("shot").join("column.png");
        h.screenshot(window, &shot);
        eprintln!("column screenshot: {}", shot.display());
        h.dispatch(window, super::ToggleWritingSidebar);
        h.dispatch(window, super::ToggleStructureColumn);
        h.dispatch(window, super::TogglePlayer);
        let shot = scratch_dir("shot").join("column-panes.png");
        h.screenshot(window, &shot);
        eprintln!("column screenshot: {}", shot.display());
    }

    /// A hover pop-up must not take room from the text. The kit mounted
    /// its floating pop-ups as children of the editor's flex row, so each
    /// one added a gap and narrowed the column; lines near the edge
    /// re-wrapped whenever a hover appeared.
    #[test]
    fn a_hover_popup_does_not_narrow_the_editor() {
        let mut h = Harness::new();
        let window = h.open(&outline_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        let editor = h.read(|cx| {
            let manuscript = studio.read(cx).manuscript.clone();
            manuscript.read(cx).section_editor("story.ink")
        });
        assert!(editor.is_some(), "the section is mounted");
        let editor = editor.expect("just asserted above");
        let width =
            |h: &mut Harness| h.read(|cx| f32::from(editor.read(cx).input_bounds().size.width));
        let before = width(&mut h);
        assert!(before > 0., "laid out");
        h.update(|cx| {
            editor.update(cx, |state, cx| {
                state.present_hover(
                    0..3,
                    lsp_types::Hover {
                        contents: lsp_types::HoverContents::Scalar(
                            lsp_types::MarkedString::String("**VAR** gold".to_owned()),
                        ),
                        range: None,
                    },
                    cx,
                );
            });
        });
        h.settle();
        let with_hover = width(&mut h);
        assert_eq!(
            with_hover,
            before,
            "the pop-up took {} px from the text",
            before - with_hover
        );
    }

    /// The hover card's "Defined in" link goes where the mode keeps the
    /// file: a story file in place in the manuscript; anything the
    /// manuscript doesn't hold, in Script.
    #[test]
    fn a_hover_link_goes_to_its_target_by_mode() {
        let mut h = Harness::new();
        let window = h.open(&outline_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        let second = OUTLINE_STORY.find("= second").expect("the stitch") + 2;
        h.dispatch(
            window,
            crate::hover_card::GoToHoverTarget {
                path: "story.ink".to_owned(),
                start: second,
                end: second + 6,
            },
        );
        assert_eq!(
            mode(&mut h, window),
            EditorView::Write,
            "a story file stays in Write"
        );
        let caret = h.read(|cx| {
            studio
                .read(cx)
                .manuscript
                .read(cx)
                .caret()
                .map(|(p, o)| (p.to_owned(), o))
        });
        assert_eq!(
            caret,
            Some(("story.ink".to_owned(), second + 6)),
            "revealed in place"
        );

        h.dispatch(
            window,
            crate::hover_card::GoToHoverTarget {
                path: "brink.toml".to_owned(),
                start: 0,
                end: 0,
            },
        );
        assert_eq!(
            mode(&mut h, window),
            EditorView::Script,
            "the rest opens in Script"
        );
    }

    /// The picture: a hover card, as `brink_ide` writes one.
    #[test]
    fn the_hover_card_picture() {
        let mut h = Harness::new();
        let window = h.open(&outline_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        let editor = h
            .read(|cx| {
                studio
                    .read(cx)
                    .manuscript
                    .read(cx)
                    .section_editor("story.ink")
            })
            .expect("mounted");
        let content = "**list item** `clues.case_file`\n\n**LIST** `clues` — **`case_file = 1`**, `parents_letter = 2`, `birthday_card = 3`\n\n*Defined in* [`lib/lists.ink`](#0)".to_owned();
        h.update(|cx| {
            crate::hover_card::remember(
                &content,
                vec![Some(brink_gpui_model::query::HoverTarget {
                    path: "story.ink".to_owned(),
                    start: 0,
                    end: 3,
                })],
                cx,
            );
            editor.update(cx, |state, cx| {
                state.present_hover(
                    4..8,
                    lsp_types::Hover {
                        contents: lsp_types::HoverContents::Markup(lsp_types::MarkupContent {
                            kind: lsp_types::MarkupKind::Markdown,
                            value: content.clone(),
                        }),
                        range: None,
                    },
                    cx,
                );
            });
        });
        h.settle();
        let shot = scratch_dir("shot").join("hover-card.png");
        h.screenshot(window, &shot);
        eprintln!("hover screenshot: {}", shot.display());
    }

    /// #3666: a host manifest the host generates after the project opened
    /// is picked up from disk — as the config's file, not a new story
    /// source — and its markup vocabulary reaches analysis.
    #[test]
    fn a_host_manifest_written_after_open_reaches_analysis() {
        let mut h = Harness::new();
        let dir = scratch_dir("host-manifest");
        std::fs::write(
            dir.join("brink.toml"),
            "[project]\ndialect = \"brink\"\nentry = \"story.brink\"\n\n[host]\nmanifest = \"build/host.json\"\n",
        )
        .expect("config");
        std::fs::write(
            dir.join("story.brink"),
            "flow a() {\n  <shake power=\"9\">whoa</shake>\n}\n",
        )
        .expect("story");
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        let project = h.read(|cx| studio.read(cx).project.clone());
        let codes = |h: &mut Harness| {
            h.read(|cx| {
                project
                    .read(cx)
                    .diagnostics_for("story.brink")
                    .iter()
                    .map(|d| d.code.clone())
                    .collect::<Vec<_>>()
            })
        };
        let wait = std::time::Duration::from_secs(30);
        let warned = h.settle_until(wait, |h| {
            h.read(|cx| {
                project
                    .read(cx)
                    .diagnostics_for("brink.toml")
                    .iter()
                    .any(|d| d.message.contains("build/host.json"))
            })
        });
        assert!(warned, "a missing manifest is a warning on brink.toml");
        assert!(
            !codes(&mut h).contains(&"E164".to_owned()),
            "freeform until then"
        );

        // The host writes it; the watcher reports the path.
        std::fs::create_dir_all(dir.join("build")).expect("mkdir");
        std::fs::write(
            dir.join("build/host.json"),
            r#"{ "markup": [{ "name": "b" }] }"#,
        )
        .expect("manifest");
        // Through the window: `Harness::update` does not flush the effects
        // it pushes (#3663).
        h.app_window(window, |_, cx| {
            project.update(cx, |project, cx| {
                assert!(
                    project.reads_config("build/host.json"),
                    "the watcher follows it"
                );
                project.disk_changed(&["build/host.json".to_owned()], cx);
            });
        });
        let checked = h.settle_until(wait, |h| codes(h).contains(&"E164".to_owned()));
        assert!(checked, "its vocabulary applies: {:?}", codes(&mut h));
        let not_a_source = h.read(|cx| {
            !project
                .read(cx)
                .files()
                .iter()
                .any(|f| f == "build/host.json")
        });
        assert!(not_a_source, "the config's file, never a story source");
    }

    /// A host manifest outside the project root — in a build folder beside
    /// it — is followed on disk like one inside (#3687): written after the
    /// project opened, then rewritten, through the real watcher.
    #[test]
    fn a_host_manifest_outside_the_root_is_followed_on_disk() {
        let mut h = Harness::new();
        let base = scratch_dir("host-manifest-outside");
        let root = base.join("ink");
        std::fs::create_dir_all(&root).expect("ink");
        std::fs::create_dir_all(base.join("build")).expect("build");
        std::fs::write(
            root.join("brink.toml"),
            "[project]\ndialect = \"brink\"\nentry = \"story.brink\"\n\n[host]\nmanifest = \"../build/host.json\"\n",
        )
        .expect("config");
        std::fs::write(
            root.join("story.brink"),
            "flow a() {\n  <shake power=\"9\">whoa</shake>\n}\n",
        )
        .expect("story");
        let window = h.open(&root);
        let studio = h.studio(window).expect("open");
        let project = h.read(|cx| studio.read(cx).project.clone());
        let codes = |h: &mut Harness| {
            h.read(|cx| {
                project
                    .read(cx)
                    .diagnostics_for("story.brink")
                    .iter()
                    .map(|d| d.code.clone())
                    .collect::<Vec<_>>()
            })
        };
        let wait = std::time::Duration::from_secs(30);
        let ready = h.settle_until(wait, |h| h.read(|cx| project.read(cx).has_analyzed()));
        assert!(ready, "the project never analyzed");
        assert!(
            !codes(&mut h).contains(&"E164".to_owned()),
            "freeform until then"
        );

        // The host writes it: a vocabulary without `<shake>`.
        std::fs::write(
            base.join("build/host.json"),
            r#"{ "markup": [{ "name": "b" }] }"#,
        )
        .expect("manifest");
        let applied = h.settle_until(wait, |h| {
            h.advance(std::time::Duration::from_millis(250));
            codes(h).contains(&"E164".to_owned())
        });
        assert!(applied, "the new manifest applies: {:?}", codes(&mut h));

        // And rewrites it: now `<shake>` is declared.
        std::fs::write(
            base.join("build/host.json"),
            r#"{ "markup": [{ "name": "b" }, { "name": "shake" }] }"#,
        )
        .expect("rewrite");
        let followed = h.settle_until(wait, |h| {
            h.advance(std::time::Duration::from_millis(250));
            !codes(h).contains(&"E164".to_owned())
        });
        assert!(followed, "the rewrite applies too: {:?}", codes(&mut h));
    }

    /// The grammar setting reaches the checker and both kinds of editor,
    /// with no edit to prompt them: the manuscript drops the grammar it was
    /// keeping by text when grammar goes off, and a Script tab brings it
    /// back when it comes on. The misspelling stays throughout — the
    /// setting is about grammar only.
    #[test]
    fn the_grammar_setting_moves_the_squiggles_and_spares_the_misspellings() {
        use brink_gpui_model::prose::Grammar;
        let mut h = Harness::new();
        let dir = scratch_dir("grammar");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"story.ink\"\n")
            .expect("config");
        std::fs::write(
            dir.join("story.ink"),
            "-> start\n=== start ===\nShe recieve the letter. He opened the the door.\n-> DONE\n",
        )
        .expect("story");
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        let codes_of = |h: &mut Harness, write: bool| {
            h.read(|cx| {
                let s = studio.read(cx);
                let editor = if write {
                    s.manuscript.read(cx).section_editor("story.ink")
                } else {
                    s.code
                        .read(cx)
                        .active_document()
                        .map(|d| d.read(cx).editor().clone())
                };
                editor
                    .and_then(|e| {
                        e.read(cx).diagnostics().map(|set| {
                            set.iter()
                                .filter_map(|d| d.code.as_ref().map(|c| c.to_string()))
                                .filter(|c| c.starts_with("prose."))
                                .collect::<Vec<_>>()
                        })
                    })
                    .unwrap_or_default()
            })
        };
        let has = |codes: &[String], code: &str| codes.iter().any(|c| c == code);
        // Through the window, as the Settings UI does: `Harness::update`
        // runs on the app outside an update cycle, so the global's
        // observers would not hear of the change until something else
        // flushed it.
        let set = |h: &mut Harness, grammar: Grammar| {
            h.app_window(window, |_, cx| {
                brink_gpui_shell::settings::update(cx, |s| s.prose_grammar = grammar);
            });
        };
        // Harper builds its dictionary on a worker's first check, which
        // takes seconds in an unoptimized test build.
        let wait = std::time::Duration::from_secs(30);

        // Write, with Harper's grammar: both halves.
        h.dispatch(window, ModeWrite);
        let both = h.settle_until(wait, |h| {
            let codes = codes_of(h, true);
            has(&codes, "prose.Spelling") && has(&codes, "prose.Repetition")
        });
        assert!(both, "spelling and grammar: {:?}", codes_of(&mut h, true));

        // Off: the manuscript checks again although its text did not move.
        set(&mut h, Grammar::Off);
        let spelling_only = h.settle_until(wait, |h| {
            let codes = codes_of(h, true);
            has(&codes, "prose.Spelling") && !has(&codes, "prose.Repetition")
        });
        assert!(
            spelling_only,
            "the manuscript drops its kept grammar: {:?}",
            codes_of(&mut h, true)
        );

        // A Script tab opened under Off checks under Off…
        h.dispatch(window, ModeScript);
        let tab_off = h.settle_until(wait, |h| {
            let codes = codes_of(h, false);
            has(&codes, "prose.Spelling") && !has(&codes, "prose.Repetition")
        });
        assert!(
            tab_off,
            "the tab checks under Off: {:?}",
            codes_of(&mut h, false)
        );

        // …and brings the grammar back when it is switched on again.
        set(&mut h, Grammar::Harper);
        let tab_on = h.settle_until(wait, |h| {
            let codes = codes_of(h, false);
            has(&codes, "prose.Spelling") && has(&codes, "prose.Repetition")
        });
        assert!(tab_on, "the tab re-checks: {:?}", codes_of(&mut h, false));
    }

    /// macOS's own grammar replaces Harper's when it is picked: the doubled
    /// word is still marked, by the OS's rule instead of Harper's.
    #[cfg(target_os = "macos")]
    #[test]
    fn picking_macos_grammar_swaps_the_checker_not_the_finding() {
        use brink_gpui_model::prose::Grammar;
        let mut h = Harness::new();
        let dir = scratch_dir("os-grammar");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"story.ink\"\n")
            .expect("config");
        std::fs::write(
            dir.join("story.ink"),
            "-> start\n=== start ===\nHe opened the the door.\n-> DONE\n",
        )
        .expect("story");
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeScript);
        let codes = |h: &mut Harness| {
            h.read(|cx| {
                studio
                    .read(cx)
                    .code
                    .read(cx)
                    .active_document()
                    .map(|d| d.read(cx).editor().clone())
                    .and_then(|e| {
                        e.read(cx).diagnostics().map(|set| {
                            set.iter()
                                .filter_map(|d| d.code.as_ref().map(|c| c.to_string()))
                                .filter(|c| c.starts_with("prose."))
                                .collect::<Vec<_>>()
                        })
                    })
                    .unwrap_or_default()
            })
        };
        let wait = std::time::Duration::from_secs(30);
        let harper = h.settle_until(wait, |h| codes(h).contains(&"prose.Repetition".to_owned()));
        assert!(harper, "Harper's by default: {:?}", codes(&mut h));

        h.app_window(window, |_, cx| {
            brink_gpui_shell::settings::update(cx, |s| s.prose_grammar = Grammar::MacOs);
        });
        let swapped = h.settle_until(wait, |h| {
            let codes = codes(h);
            !codes.contains(&"prose.Repetition".to_owned())
                && codes.iter().any(|c| c != "prose.Spelling")
        });
        assert!(swapped, "the OS's rule instead: {:?}", codes(&mut h));
    }

    /// A story whose one prose line only the grammar model objects to.
    fn model_grammar_project() -> std::path::PathBuf {
        let dir = scratch_dir("model-grammar");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"story.ink\"\n")
            .expect("config");
        std::fs::write(dir.join("story.ink"), MODEL_GRAMMAR_STORY).expect("story");
        dir
    }

    const MODEL_GRAMMAR_STORY: &str =
        "-> start\n=== start ===\nThere is three apples on the table.\n-> DONE\n";

    /// Focus the Script tab's editor, select `range` in it, and run the
    /// menu's "Check Grammar with Apple Intelligence".
    fn check_grammar_over(
        h: &mut Harness,
        window: gpui::AnyWindowHandle,
        studio: &gpui::Entity<crate::Studio>,
        range: std::ops::Range<usize>,
    ) -> gpui::Entity<gpui_component::input::EditorState> {
        let editor = h
            .read(|cx| {
                studio
                    .read(cx)
                    .code
                    .read(cx)
                    .active_document()
                    .map(|d| d.read(cx).editor().clone())
            })
            .expect("a Script tab");
        h.app_window(window, |window, cx| {
            editor.update(cx, |state, cx| {
                state.focus(window, cx);
                state.set_selected_range(range, cx);
            });
        });
        h.dispatch(window, crate::editor_menu::CheckGrammar);
        editor
    }

    fn notices(h: &mut Harness) -> Vec<String> {
        h.read(|cx| {
            brink_gpui_shell::notify::Notifications::get(cx)
                .iter()
                .map(|n| n.message.to_string())
                .collect()
        })
    }

    /// A selection with no prose in it — a knot header — is answered at
    /// once, without asking any model, on every Mac.
    #[test]
    fn checking_grammar_over_machinery_says_there_is_no_prose() {
        let mut h = Harness::new();
        let window = h.open(&model_grammar_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeScript);
        let header = MODEL_GRAMMAR_STORY.find("=== start").expect("the header");
        check_grammar_over(&mut h, window, &studio, header..header + 13);
        let said = h.settle_until(std::time::Duration::from_secs(30), |h| {
            notices(h)
                .iter()
                .any(|n| n.contains("no prose in the selection"))
        });
        assert!(said, "{:?}", notices(&mut h));
    }

    /// The whole road, against the real model: run by hand on a Mac with
    /// Apple Intelligence (`cargo test -p brink-gpui -- --ignored
    /// model_grammar`). Ignored by default because its answer depends on
    /// the machine, the OS, and what the system's grammar cache holds.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "needs Apple Intelligence; run by hand"]
    fn model_grammar_marks_the_selection_until_it_is_edited() {
        use brink_gpui_model::prose::{Grammar, ModelState, model_state};
        let mut h = Harness::new();
        let window = h.open(&model_grammar_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeScript);
        // No grammar while typing, so any grammar code is the model's.
        h.app_window(window, |_, cx| {
            brink_gpui_shell::settings::update(cx, |s| s.prose_grammar = Grammar::Off);
        });
        let known = h.settle_until(std::time::Duration::from_secs(60), |_| {
            model_state() != ModelState::Unknown
        });
        assert!(
            known && model_state() == ModelState::Available,
            "{:?}",
            model_state()
        );

        let line = MODEL_GRAMMAR_STORY.find("There is").expect("the line");
        let editor = check_grammar_over(&mut h, window, &studio, line..line + 10);
        let grammar_codes = |h: &mut Harness| {
            h.read(|cx| {
                editor
                    .read(cx)
                    .diagnostics()
                    .map(|set| {
                        set.iter()
                            .filter_map(|d| d.code.as_ref().map(|c| c.to_string()))
                            .filter(|c| c.starts_with("prose.") && c != "prose.Spelling")
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            })
        };
        let marked = h.settle_until(std::time::Duration::from_secs(90), |h| {
            !grammar_codes(h).is_empty()
        });
        assert!(
            marked,
            "the model's finding is marked: {:?}",
            notices(&mut h)
        );
        assert!(
            notices(&mut h)
                .iter()
                .any(|n| n.contains("grammar suggestion")),
            "{:?}",
            notices(&mut h)
        );

        // An edit to the sentence: the finding was about the old text.
        h.app_window(window, |window, cx| {
            editor.update(cx, |state, cx| {
                let at = line + "There is three apples".len();
                state.set_selected_range(at..at, cx);
                state.replace(" and pears", window, cx);
            });
        });
        let gone = h.settle_until(std::time::Duration::from_secs(30), |h| {
            grammar_codes(h).is_empty()
        });
        assert!(
            gone,
            "an edited sentence drops it: {:?}",
            grammar_codes(&mut h)
        );
    }

    /// Settings ▸ Spelling & Grammar: the grammar choice follows the
    /// setting, and on macOS the model's availability is said once known.
    /// Screenshots for a reviewer's eye; the assertions are on the state
    /// the section reads.
    #[test]
    fn the_spelling_settings_show_the_choice_and_the_model() {
        #[cfg(target_os = "macos")]
        use brink_gpui_model::prose::Grammar;
        use brink_gpui_model::prose::{ModelState, model_state};
        let mut h = Harness::new();
        let window = h.open(&outline_project());
        let studio = h.studio(window).expect("open");
        let open_on = |h: &mut Harness, section: &'static str| {
            h.app_window(window, |window, cx| {
                let workspace = studio.read(cx).workspace.clone();
                workspace.update(cx, |w, cx| {
                    w.close_settings(window, cx);
                    w.open_settings(Some(section), window, cx);
                });
            });
        };
        let known = h.settle_until(std::time::Duration::from_secs(60), |_| {
            model_state() != ModelState::Unknown
        });
        assert!(known, "the model's availability is found out at launch");
        open_on(&mut h, "spelling");
        let shot = scratch_dir("shot").join("settings-spelling.png");
        h.screenshot(window, &shot);
        eprintln!("spelling settings: {}", shot.display());

        #[cfg(target_os = "macos")]
        {
            h.app_window(window, |_, cx| {
                brink_gpui_shell::settings::update(cx, |s| s.prose_grammar = Grammar::MacOs);
            });
            let shot = scratch_dir("shot").join("settings-spelling-macos.png");
            h.screenshot(window, &shot);
            eprintln!("spelling settings, macOS grammar: {}", shot.display());
        }
        // A click on "Off", where the screenshot draws it: the last of the
        // three segments at the right of the "While typing" row (macOS has
        // three; elsewhere there are two, and "Off" sits elsewhere).
        #[cfg(target_os = "macos")]
        {
            h.mouse_down(window, 1060., 274.);
            h.mouse_up(window, 1060., 274.);
            let chosen =
                h.read(|cx| brink_gpui_shell::settings::AppSettings::get(cx).prose_grammar);
            assert_eq!(chosen, Grammar::Off, "the segment sets the setting");
        }

        open_on(&mut h, "prose");
        let shot = scratch_dir("shot").join("settings-prose.png");
        h.screenshot(window, &shot);
        eprintln!("prose settings: {}", shot.display());
    }

    /// Write mode draws the same squiggles as Script: a bad reference is
    /// marked where it is, not only counted. (The manuscript's sections
    /// never received the analysis's diagnostics at all.)
    #[test]
    fn write_mode_squiggles_a_bad_reference() {
        let mut h = Harness::new();
        let dir = scratch_dir("bad");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"story.ink\"\n")
            .expect("config");
        std::fs::write(
            dir.join("story.ink"),
            "-> start\n=== start ===\nYou have {nonexistent} coins. Teh lamp gutters.\n-> DONE\n",
        )
        .expect("story");
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        let squiggles = |h: &mut Harness| {
            h.read(|cx| {
                studio
                    .read(cx)
                    .manuscript
                    .read(cx)
                    .section_editor("story.ink")
                    .and_then(|e| {
                        e.read(cx).diagnostics().map(|set| {
                            set.iter()
                                .map(|d| d.message.to_string())
                                .collect::<Vec<_>>()
                        })
                    })
                    .unwrap_or_default()
            })
        };
        let codes = |h: &mut Harness| {
            h.read(|cx| {
                studio
                    .read(cx)
                    .manuscript
                    .read(cx)
                    .section_editor("story.ink")
                    .and_then(|e| {
                        e.read(cx).diagnostics().map(|set| {
                            set.iter()
                                .filter_map(|d| d.code.as_ref().map(|c| c.to_string()))
                                .collect::<Vec<_>>()
                        })
                    })
                    .unwrap_or_default()
            })
        };
        let prose = |h: &mut Harness| codes(h).iter().filter(|c| c.starts_with("prose.")).count();
        let marked = h.settle_until(std::time::Duration::from_secs(10), |h| {
            squiggles(h).iter().any(|m| m.contains("nonexistent")) && prose(h) > 0
        });
        assert!(
            marked,
            "the bad reference AND the misspelling are marked: {:?}",
            squiggles(&mut h)
        );

        // And a new one, typed in the manuscript, after the next analysis.
        let editor = h
            .read(|cx| {
                studio
                    .read(cx)
                    .manuscript
                    .read(cx)
                    .section_editor("story.ink")
            })
            .expect("mounted");
        h.app_window(window, |window, cx| {
            editor.update(cx, |state, cx| {
                let end = state.value().len();
                state.set_selected_range(end..end, cx);
                state.replace("{missing_too}\n", window, cx);
            });
        });
        let both = h.settle_until(std::time::Duration::from_secs(10), |h| {
            squiggles(h).iter().any(|m| m.contains("missing_too")) && prose(h) > 0
        });
        assert!(
            both,
            "a typed one is marked too, and the prose lint survived the re-analysis: {:?}",
            squiggles(&mut h)
        );
        let shot = scratch_dir("shot").join("write-squiggles.png");
        h.screenshot(window, &shot);
        eprintln!("squiggles screenshot: {}", shot.display());
    }

    /// Put the pointer over `needle` in the Write view's `path` section,
    /// as a mouse would — the editor works out where the text is drawn.
    fn hover_text(h: &mut Harness, window: AnyWindowHandle, path: &str, needle: &str) {
        let studio = h.studio(window).expect("open");
        let editor = h
            .read(|cx| studio.read(cx).manuscript.read(cx).section_editor(path))
            .expect("mounted");
        let at = h.read(|cx| {
            let state = editor.read(cx);
            let start = state.value().find(needle).expect("the text is there");
            state.range_to_bounds(&(start..start + needle.len()))
        });
        let bounds = at.expect("the text is on screen");
        let centre = bounds.center();
        h.hover(window, f32::from(centre.x), f32::from(centre.y));
        h.advance(std::time::Duration::from_millis(400));
    }

    /// A project of two files, the first including the second and diverting
    /// to a knot defined there (#3730).
    fn included_knot_project() -> std::path::PathBuf {
        let dir = scratch_dir("included_knot");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"a.ink\"\n").expect("config");
        std::fs::write(
            dir.join("a.ink"),
            "INCLUDE b.ink\nIn the first file.\n-> b_knot\n",
        )
        .expect("a");
        std::fs::write(
            dir.join("b.ink"),
            "=== b_knot ===\nIn the second file.\n-> END\n",
        )
        .expect("b");
        dir
    }

    /// Where `needle` is drawn in the Write view's `path` section.
    fn text_centre(
        h: &mut Harness,
        window: AnyWindowHandle,
        path: &str,
        needle: &str,
    ) -> (f32, f32) {
        let studio = h.studio(window).expect("open");
        let editor = h
            .read(|cx| studio.read(cx).manuscript.read(cx).section_editor(path))
            .expect("mounted");
        let at = h.read(|cx| {
            let state = editor.read(cx);
            let start = state.value().find(needle).expect("the text is there");
            state.range_to_bounds(&(start..start + needle.len()))
        });
        let centre = at.expect("the text is on screen").center();
        (f32::from(centre.x), f32::from(centre.y))
    }

    /// The selected text in the Write view's `path` section.
    fn section_selection(h: &mut Harness, window: AnyWindowHandle, path: &str) -> String {
        let studio = h.studio(window).expect("open");
        let editor = h
            .read(|cx| studio.read(cx).manuscript.read(cx).section_editor(path))
            .expect("mounted");
        h.read(|cx| {
            let state = editor.read(cx);
            let range = state.selected_range();
            state.value()[range].to_string()
        })
    }

    /// Wait for the first analysis, so the session has the project's files.
    fn analysed(h: &mut Harness, window: AnyWindowHandle) {
        let studio = h.studio(window).expect("open");
        let done = h.settle_until(std::time::Duration::from_secs(20), |h| {
            h.read(|cx| studio.read(cx).project.read(cx).has_analyzed())
        });
        assert!(done, "the first analysis finished");
    }

    /// ⌘-click on a divert to a knot in an INCLUDEd file goes there, in
    /// Write: the knot's name is selected in its own section (#3730). The
    /// click comes straight after the ⌘-hover, before the hover's answer,
    /// and the first prose check (seconds, on macOS) is running meanwhile;
    /// neither may drop it.
    #[test]
    fn a_cmd_click_follows_a_divert_into_an_included_file() {
        let mut h = Harness::new();
        let window = h.open(&included_knot_project());
        h.dispatch(window, ModeWrite);
        analysed(&mut h, window);
        let (x, y) = text_centre(&mut h, window, "a.ink", "b_knot");
        let held = h.read(|cx| gpui::Modifiers::secondary_key(cx));
        h.hover_with(window, x, y, held);
        h.click_with(window, x, y, held);
        let arrived = h.settle_until(std::time::Duration::from_secs(2), |h| {
            h.redraw(window);
            section_selection(h, window, "b.ink") == "b_knot"
        });
        assert!(
            arrived,
            "the knot is selected in b.ink; selected there: {:?}",
            section_selection(&mut h, window, "b.ink")
        );
    }

    /// ⌘F in Write opens the manuscript's find bar, not a section's own
    /// find panel, and its matches span every file in manuscript order:
    /// Enter steps from one file into the next, ⇧Enter steps back, Escape
    /// closes it and leaves the caret on the match (#3729).
    #[test]
    fn cmd_f_in_write_finds_across_the_whole_manuscript() {
        let dir = scratch_dir("manuscript_find");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"a.ink\"\n").expect("config");
        std::fs::write(
            dir.join("a.ink"),
            "INCLUDE b.ink\nThe lamp is lit.\n-> b_knot\n",
        )
        .expect("a");
        std::fs::write(
            dir.join("b.ink"),
            "=== b_knot ===\nA second Lamp.\n-> END\n",
        )
        .expect("b");
        let mut h = Harness::new();
        let window = h.open(&dir);
        h.dispatch(window, ModeWrite);
        analysed(&mut h, window);
        let studio = h.studio(window).expect("open");
        let manuscript = h.read(|cx| studio.read(cx).manuscript.clone());
        let (x, y) = text_centre(&mut h, window, "a.ink", "INCLUDE");
        h.click_with(window, x, y, gpui::Modifiers::default());

        h.press(window, "cmd-f");
        let find = |h: &mut Harness| h.read(|cx| manuscript.read(cx).find_for_test(cx));
        assert_eq!(
            find(&mut h),
            Some((String::new(), 0, None)),
            "the bar opened"
        );
        h.type_text(window, "lamp");
        assert_eq!(
            find(&mut h),
            Some(("lamp".to_owned(), 2, Some(0))),
            "both files' lamps, case aside, the first after the caret current"
        );
        let selected = |h: &mut Harness, path: &str| section_selection(h, window, path);
        let shown = h.settle_until(std::time::Duration::from_secs(2), |h| {
            h.redraw(window);
            selected(h, "a.ink") == "lamp"
        });
        assert!(
            shown,
            "a.ink's lamp is selected: {:?}",
            selected(&mut h, "a.ink")
        );

        h.press(window, "enter");
        let next = h.settle_until(std::time::Duration::from_secs(2), |h| {
            h.redraw(window);
            selected(h, "b.ink") == "Lamp"
        });
        assert!(
            next,
            "Enter goes on into b.ink: {:?}",
            selected(&mut h, "b.ink")
        );
        assert_eq!(find(&mut h).map(|f| f.2), Some(Some(1)));
        h.press(window, "shift-enter");
        assert_eq!(
            find(&mut h).map(|f| f.2),
            Some(Some(0)),
            "⇧Enter steps back"
        );
        h.press(window, "enter");

        let shot = scratch_dir("shot").join("manuscript-find.png");
        h.screenshot(window, &shot);
        eprintln!("manuscript find screenshot: {}", shot.display());
        h.press(window, "escape");
        assert_eq!(find(&mut h), None, "Escape closes the bar");
        h.type_text(window, "!");
        let text = h.read(|cx| {
            manuscript
                .read(cx)
                .section_editor("b.ink")
                .expect("mounted")
                .read(cx)
                .value()
                .to_string()
        });
        assert!(
            text.contains("A second !."),
            "the caret was left on the match in b.ink, which typing replaces: {text:?}"
        );
    }

    /// A knot from a file this one does not reach says so on its row, and
    /// accepting it adds the INCLUDE as well as the name (decision log
    /// 2026-12-04, "GPUI completion marks a symbol it cannot reach and adds
    /// the INCLUDE").
    #[test]
    fn accepting_a_knot_out_of_reach_adds_its_include() {
        let dir = scratch_dir("auto_include");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"main.ink\"\n")
            .expect("config");
        std::fs::write(dir.join("main.ink"), "INCLUDE b.ink\nStart.\n-> DONE\n").expect("main");
        std::fs::write(dir.join("b.ink"), "=== near_knot ===\nB.\n-> DONE\n").expect("b");
        std::fs::write(dir.join("c.ink"), "=== far_knot ===\nC.\n-> DONE\n").expect("c");
        let mut h = Harness::new();
        let window = h.open(&dir);
        h.dispatch(window, ModeWrite);
        analysed(&mut h, window);
        let studio = h.studio(window).expect("open");
        let editor = h
            .read(|cx| {
                studio
                    .read(cx)
                    .manuscript
                    .read(cx)
                    .section_editor("main.ink")
            })
            .expect("mounted");
        h.app_window(window, |window, cx| {
            editor.update(cx, |state, cx| {
                state.focus(window, cx);
                let at = "INCLUDE b.ink\nStart.\n".len();
                state.set_selected_range(at..at, cx);
            });
        });
        let menu = |h: &mut Harness| {
            h.read(|cx| {
                let state = editor.read(cx).completion_menu_state();
                state.open.then(|| {
                    state
                        .items
                        .iter()
                        .map(|i| (i.label.clone(), i.detail.clone().unwrap_or_default()))
                        .collect::<Vec<_>>()
                })
            })
        };
        h.type_text(window, "-> far_k");
        let offered = h.settle_until(std::time::Duration::from_secs(5), |h| {
            h.redraw(window);
            menu(h).is_some_and(|items| items.first().is_some_and(|(l, _)| l == "far_knot"))
        });
        assert!(offered, "far_knot is offered: {:?}", menu(&mut h));
        assert_eq!(
            menu(&mut h)
                .and_then(|items| items.into_iter().next())
                .map(|(_, d)| d),
            Some("knot \u{b7} from c.ink".to_owned()),
            "its row says where it is from"
        );
        h.press(window, "enter");
        let text = h.read(|cx| editor.read(cx).value().to_string());
        assert_eq!(
            text, "INCLUDE b.ink\nINCLUDE c.ink\nStart.\n-> far_knot-> DONE\n",
            "the name where it was typed, and the INCLUDE after the block"
        );
    }

    /// Typing an `INCLUDE` path in Write offers the project's files, and
    /// accepting one writes the whole path over what was typed (#3731).
    #[test]
    fn an_include_line_completes_the_file_to_include() {
        let dir = scratch_dir("include_completion");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"main.ink\"\n")
            .expect("config");
        std::fs::write(
            dir.join("main.ink"),
            "INCLUDE parts/a.ink\nStart.\n-> DONE\n",
        )
        .expect("main");
        std::fs::create_dir_all(dir.join("parts")).expect("folder");
        std::fs::write(dir.join("parts/a.ink"), "A.\n").expect("a");
        std::fs::write(dir.join("parts/b.ink"), "B.\n").expect("b");
        std::fs::write(dir.join("other.ink"), "O.\n").expect("other");
        let mut h = Harness::new();
        let window = h.open(&dir);
        h.dispatch(window, ModeWrite);
        analysed(&mut h, window);
        let studio = h.studio(window).expect("open");
        let editor = h
            .read(|cx| {
                studio
                    .read(cx)
                    .manuscript
                    .read(cx)
                    .section_editor("main.ink")
            })
            .expect("mounted");
        // A new line after the existing INCLUDE.
        h.app_window(window, |window, cx| {
            editor.update(cx, |state, cx| {
                state.focus(window, cx);
                let at = "INCLUDE parts/a.ink\n".len();
                state.set_selected_range(at..at, cx);
            });
        });
        let menu = |h: &mut Harness| {
            h.read(|cx| {
                let state = editor.read(cx).completion_menu_state();
                state.open.then(|| {
                    state
                        .items
                        .iter()
                        .map(|i| i.label.clone())
                        .collect::<Vec<_>>()
                })
            })
        };
        h.type_text(window, "INCLUDE pa");
        let offered = h.settle_until(std::time::Duration::from_secs(5), |h| {
            h.redraw(window);
            menu(h).is_some_and(|items| items.contains(&"parts/b.ink".to_owned()))
        });
        assert!(offered, "the files are offered: {:?}", menu(&mut h));
        assert!(
            !menu(&mut h)
                .unwrap_or_default()
                .contains(&"parts/a.ink".to_owned()),
            "not the file already included"
        );
        h.type_text(window, "rts/b");
        let still = h.settle_until(std::time::Duration::from_secs(5), |h| {
            h.redraw(window);
            menu(h).is_some_and(|items| items.first().is_some_and(|l| l == "parts/b.ink"))
        });
        assert!(
            still,
            "a `/` keeps the menu, on the file: {:?}",
            menu(&mut h)
        );
        h.press(window, "enter");
        let text = h.read(|cx| editor.read(cx).value().to_string());
        assert!(
            text.contains("\nINCLUDE parts/b.ink\n")
                || text.contains("\nINCLUDE parts/b.inkStart."),
            "the whole path is written once: {text:?}"
        );
        assert!(!text.contains("parts/parts"), "{text:?}");
    }

    /// F12 on the same divert goes there too: it asks the worker itself
    /// rather than following a ⌘-hover.
    #[test]
    fn go_to_definition_follows_a_divert_into_an_included_file() {
        let mut h = Harness::new();
        let window = h.open(&included_knot_project());
        h.dispatch(window, ModeWrite);
        analysed(&mut h, window);
        let (x, y) = text_centre(&mut h, window, "a.ink", "b_knot");
        h.click_with(window, x, y, gpui::Modifiers::default());
        h.press(window, "f12");
        let arrived = h.settle_until(std::time::Duration::from_secs(5), |h| {
            h.redraw(window);
            section_selection(h, window, "b.ink") == "b_knot"
        });
        assert!(
            arrived,
            "the knot is selected in b.ink; selected there: {:?}",
            section_selection(&mut h, window, "b.ink")
        );
    }

    // `wierd` is a typo to every checker; a word one dictionary merely
    // lacks (`noir` is missing from Harper's, present in macOS's) makes
    // the test about the dictionary instead of the card.
    const LINTED: &str = "VAR gold = 5\n-> start\n=== start ===\nIt's a wierd themed card. You have {nonexistent} coins.\nThe the lamp gutters.\n-> DONE\n";

    fn linted_project() -> std::path::PathBuf {
        let dir = scratch_dir("linted");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"story.ink\"\n")
            .expect("config");
        std::fs::write(dir.join("story.ink"), LINTED).expect("story");
        dir
    }

    /// The hover card lists every problem under the pointer, the way the
    /// web does: label, message, code — and for a misspelling, its fixes
    /// and "Add to dictionary", which writes `brink.toml`.
    #[test]
    fn the_hover_card_lists_problems_and_adds_to_the_dictionary() {
        let mut h = Harness::new();
        let window = h.open(&linted_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        let editor = h
            .read(|cx| {
                studio
                    .read(cx)
                    .manuscript
                    .read(cx)
                    .section_editor("story.ink")
            })
            .expect("mounted");
        let prose_ready = h.settle_until(std::time::Duration::from_secs(10), |h| {
            h.read(|cx| {
                editor
                    .read(cx)
                    .diagnostics()
                    .is_some_and(|set| set.iter().any(|d| d.message.contains("wierd")))
            })
        });
        assert!(prose_ready, "the misspelling is linted");

        hover_text(&mut h, window, "story.ink", "wierd");
        let under = h.read(|cx| {
            editor
                .read(cx)
                .pointer_diagnostics()
                .iter()
                .map(|d| d.message.to_string())
                .collect::<Vec<_>>()
        });
        assert!(
            under.iter().any(|m| m.contains("wierd")),
            "the card has the lint under the pointer: {under:?}"
        );
        let shot = scratch_dir("shot").join("card-spelling.png");
        h.screenshot(window, &shot);
        eprintln!("card screenshot: {}", shot.display());

        hover_text(&mut h, window, "story.ink", "nonexistent");
        let shot = scratch_dir("shot").join("card-error.png");
        h.screenshot(window, &shot);
        eprintln!("card screenshot: {}", shot.display());

        h.dispatch(
            window,
            crate::hover_card::AddToDictionary {
                word: "wierd".to_owned(),
            },
        );
        let config = h.read(|cx| {
            let project = studio.read(cx).project.read(cx);
            project
                .config_path()
                .and_then(|p| project.loaded_source(p))
                .map(str::to_owned)
        });
        assert!(
            config
                .as_deref()
                .is_some_and(|c| c.contains("dictionary") && c.contains("wierd")),
            "the word is in brink.toml: {config:?}"
        );
        let gone = h.settle_until(std::time::Duration::from_secs(10), |h| {
            h.read(|cx| {
                editor
                    .read(cx)
                    .diagnostics()
                    .is_some_and(|set| !set.iter().any(|d| d.message.contains("wierd")))
            })
        });
        assert!(gone, "and once it is a word, the lint is gone");
    }

    /// A prose fix from the card replaces the misspelled word, as an edit.
    #[test]
    fn a_prose_fix_replaces_the_word() {
        let mut h = Harness::new();
        let window = h.open(&linted_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        let editor = h
            .read(|cx| {
                studio
                    .read(cx)
                    .manuscript
                    .read(cx)
                    .section_editor("story.ink")
            })
            .expect("mounted");
        let start = LINTED.find("wierd").expect("the word");
        h.app_window(window, |window, cx| {
            crate::hover_card::apply_fix(&editor, start..start + 5, "weird", window, cx);
        });
        let text = h.read(|cx| editor.read(cx).value().to_string());
        assert!(text.contains("It's a weird themed card."), "{text}");
        let saved_in_project = h.read(|cx| {
            studio
                .read(cx)
                .project
                .read(cx)
                .loaded_source("story.ink")
                .is_some_and(|s| s.contains("a weird themed"))
        });
        assert!(
            saved_in_project,
            "the edit reached the project like any keystroke"
        );
    }

    /// While a story runs, a hover over a variable can say what it holds
    /// — and stops saying so while the sources have moved under the
    /// session: an edit that does not compile leaves it on the older
    /// program. One that does replays it (decision log 2026-12-01), and the
    /// values are current again.
    #[test]
    fn a_running_storys_values_reach_the_hover_until_it_goes_stale() {
        let mut h = Harness::new();
        let window = h.open(&outline_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        h.dispatch(window, super::Play);
        let note = |h: &mut Harness| h.read(|cx| crate::hover_card::runtime_note("gold", cx));
        let live = h.settle_until(std::time::Duration::from_secs(10), |h| note(h).is_some());
        assert!(live, "the global's value is published while the story runs");
        assert_eq!(
            note(&mut h).as_deref(),
            Some("`gold = 5` \u{2014} global, runtime")
        );
        assert_eq!(
            h.read(|cx| crate::hover_card::runtime_note("nobody", cx)),
            None,
            "a name the story doesn't hold says nothing"
        );

        // An edit that does not compile leaves the session on an older
        // program: no value then.
        let editor = h
            .read(|cx| {
                studio
                    .read(cx)
                    .manuscript
                    .read(cx)
                    .section_editor("story.ink")
            })
            .expect("mounted");
        h.app_window(window, |window, cx| {
            editor.update(cx, |state, cx| {
                let end = state.value().len();
                state.set_selected_range(end..end, cx);
                state.replace("-> nowhere_at_all\n", window, cx);
            });
        });
        let quiet = h.settle_until(std::time::Duration::from_secs(10), |h| note(h).is_none());
        assert!(
            quiet,
            "a stale session's values aren't offered as the truth"
        );

        // Fixed, it compiles: the story is replayed on it, current again.
        h.app_window(window, |window, cx| {
            editor.update(cx, |state, cx| {
                let text = state.value().to_string();
                let at = text.find("-> nowhere_at_all").expect("the bad line");
                state.set_selected_range(at..at + "-> nowhere_at_all".len(), cx);
                state.replace("// edited", window, cx);
            });
        });
        let back = h.settle_until(std::time::Duration::from_secs(10), |h| note(h).is_some());
        assert!(back, "replayed on the edit, the values are current again");
    }

    /// Paused, a frame's local shadows the global of the same name.
    #[test]
    fn a_paused_frames_local_shadows_the_global() {
        let mut h = Harness::new();
        h.update(|cx| {
            crate::hover_card::publish_runtime(
                crate::hover_card::RuntimeValues {
                    globals: vec![("x".to_owned(), "1".to_owned())],
                    locals: vec![("x".to_owned(), "2".to_owned())],
                },
                cx,
            );
        });
        assert_eq!(
            h.read(|cx| crate::hover_card::runtime_note("x", cx))
                .as_deref(),
            Some("`x = 2` \u{2014} local, runtime")
        );
    }

    /// Typing a call shows its parameters: `(` opens the hint on the
    /// first, `,` moves it on, and leaving the call puts it away.
    #[test]
    fn typing_a_call_shows_its_parameters() {
        let mut h = Harness::new();
        let dir = scratch_dir("sig");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"story.ink\"\n")
            .expect("config");
        std::fs::write(
            dir.join("story.ink"),
            "-> start\n=== start ===\nHello.\n-> DONE\n=== function greet(name, times) ===\n~ return name\n",
        )
        .expect("story");
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        let editor = h
            .read(|cx| {
                studio
                    .read(cx)
                    .manuscript
                    .read(cx)
                    .section_editor("story.ink")
            })
            .expect("mounted");
        let after_hello = "-> start\n=== start ===\nHello.".len();
        let type_at_caret = |h: &mut Harness, text: &str| {
            let text = text.to_owned();
            h.app_window(window, |window, cx| {
                editor.update(cx, |state, cx| state.replace(&text, window, cx));
            });
        };
        h.app_window(window, |_, cx| {
            editor.update(cx, |state, cx| {
                state.set_selected_range(after_hello..after_hello, cx)
            });
        });
        let hint = |h: &mut Harness| {
            h.read(|cx| {
                studio
                    .read(cx)
                    .manuscript
                    .read(cx)
                    .signature_hint()
                    .showing()
                    .map(|s| (s.label.clone(), s.active))
            })
        };

        type_at_caret(&mut h, " {greet(");
        let shown = h.settle_until(std::time::Duration::from_secs(10), |h| hint(h).is_some());
        assert!(shown, "`(` opens the hint");
        let (label, active) = hint(&mut h).expect("showing");
        assert!(label.contains("name") && label.contains("times"), "{label}");
        assert_eq!(active, 0);

        type_at_caret(&mut h, "\"Ada\", ");
        let moved = h.settle_until(std::time::Duration::from_secs(10), |h| {
            hint(h).is_some_and(|(_, active)| active == 1)
        });
        assert!(
            moved,
            "`,` moves it to the next parameter: {:?}",
            hint(&mut h)
        );
        let shot = scratch_dir("shot").join("signature.png");
        h.screenshot(window, &shot);
        eprintln!("signature screenshot: {}", shot.display());

        type_at_caret(&mut h, "2)}");
        let gone = h.settle_until(std::time::Duration::from_secs(10), |h| hint(h).is_none());
        assert!(gone, "leaving the call puts it away: {:?}", hint(&mut h));
    }

    /// The picture: the bare page, with its chip.
    #[test]
    fn the_bare_page_chip_picture() {
        let mut h = Harness::new();
        let window = h.open(&outline_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        h.settle_until(std::time::Duration::from_secs(10), |h| {
            h.read(|cx| studio.read(cx).write.read(cx).counts(cx).0) > 0
        });
        let shot = scratch_dir("shot").join("chip.png");
        h.screenshot(window, &shot);
        eprintln!("chip screenshot: {}", shot.display());
    }

    /// The physical rows, from just above the title bar's edge (its buttons
    /// end higher) down past the header band, where column `x` is exactly
    /// the theme's border colour.
    fn edge_rows(h: &mut Harness, image: &image::RgbaImage, x: u32) -> Vec<u32> {
        let border = h.read(|cx| brink_gpui_shell::theme::current(cx).tokens.border);
        let want = [(border >> 16) as u8, (border >> 8) as u8, border as u8];
        (60..image.height().min(300))
            .filter(|y| image.get_pixel(x, *y).0[..3] == want)
            .collect()
    }

    /// The header rows across the window end on one line: Script's Binder
    /// header, editor tab strip and dock header; Write's Files header. Each
    /// is 1px of edge under the title bar's 1px, never 2px, and never a
    /// step between columns. The x positions are blank stretches of each header in the
    /// harness's 1280-wide window (2x).
    #[test]
    fn the_header_rows_end_on_one_line() {
        let mut h = Harness::new();
        let window = h.open(&outline_project());
        let script = h.capture(window);
        let binder = edge_rows(&mut h, &script, 240);
        assert_eq!(
            binder.len(),
            4,
            "title edge + header edge, 2px each: {binder:?}"
        );
        for (what, x) in [("editor tab strip", 1000), ("right dock header", 1950)] {
            assert_eq!(
                edge_rows(&mut h, &script, x),
                binder,
                "Script: {what} vs Binder"
            );
        }

        h.dispatch(window, ModeWrite);
        h.dispatch(window, super::ToggleWritingSidebar);
        h.dispatch(window, super::ToggleStructureColumn);
        h.advance(std::time::Duration::from_secs(1));
        let write = h.capture(window);
        let files = edge_rows(&mut h, &write, 192);
        assert_eq!(files, binder, "Write's Files header vs Script's Binder");
        // The Structure column's header and the manuscript (whose file
        // breaks are chapter titles, not bands) draw no edge of their own;
        // only the title bar's crosses them.
        assert_eq!(
            edge_rows(&mut h, &write, 768),
            files[..2],
            "Write: structure header"
        );
        assert_eq!(
            edge_rows(&mut h, &write, 1920),
            files[..2],
            "Write: manuscript"
        );
    }

    /// Three files for the chapter breaks: the entry, a chapter it
    /// includes, and a draft nothing includes.
    fn chapters_project() -> std::path::PathBuf {
        let dir = scratch_dir("chapters");
        std::fs::write(
            dir.join("brink.toml"),
            "[project]\nentry = \"story.ink\"\ndrafts = [\"alternate_*.ink\"]\n",
        )
        .expect("writing the config");
        std::fs::write(
            dir.join("story.ink"),
            "INCLUDE chapter_two.ink\n-> start\n=== start ===\nThe lamp gutters.\nThe rain keeps on.\n-> chapter_two\n",
        )
        .expect("writing the story");
        std::fs::write(
            dir.join("chapter_two.ink"),
            "=== chapter_two ===\nMorning comes grey.\nSomeone knocks, twice.\n-> DONE\n",
        )
        .expect("writing the chapter");
        std::fs::write(
            dir.join("alternate_ending.ink"),
            "=== alternate_ending ===\nThe door stays shut.\n-> END\n",
        )
        .expect("writing the draft");
        dir
    }

    /// The picture: the chapter breaks — the entry, an unsaved chapter and
    /// a draft.
    #[test]
    fn the_chapter_break_picture() {
        let mut h = Harness::new();
        let window = h.open(&chapters_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        h.update(|cx| {
            let project = studio.read(cx).project.clone();
            project.update(cx, |p, cx| {
                p.edit(
                    "chapter_two.ink",
                    "=== chapter_two ===\nMorning comes grey.\nSomeone knocks, twice.\n-> DONE\n\n"
                        .into(),
                    None,
                    cx,
                );
            });
        });
        h.settle_until(std::time::Duration::from_secs(10), |h| {
            h.read(|cx| {
                studio
                    .read(cx)
                    .project
                    .read(cx)
                    .is_draft("alternate_ending.ink")
            })
        });
        // Over chapter_two's title, so its `⋯` shows.
        h.hover(window, 640., 256.);
        let shot = scratch_dir("shot").join("chapters.png");
        h.screenshot(window, &shot);
        eprintln!("chapters screenshot: {}", shot.display());
    }

    /// A separator's "Reveal in Files" opens the sidebar on that file.
    #[test]
    fn a_separator_reveals_its_file_in_the_sidebar() {
        let mut h = Harness::new();
        let window = h.open(&chapters_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        h.update(|cx| {
            let manuscript = studio.read(cx).manuscript.clone();
            manuscript.update(cx, |_, cx| {
                cx.emit(crate::continuous::ManuscriptEvent::File {
                    path: "chapter_two.ink".into(),
                    action: crate::continuous::FileAction::RevealInFiles,
                });
            });
        });
        h.settle();
        let (open, selected) = h.read(|cx| {
            let write = studio.read(cx).write.read(cx);
            (
                write.is_sidebar_open(),
                write.files_selected(cx).map(|k| k.to_string()),
            )
        });
        assert!(open, "the sidebar opened");
        assert_eq!(selected.as_deref(), Some("chapter_two.ink"));
    }

    /// The arrow keys bring the caret back on screen: the manuscript's
    /// sections do not scroll, its list does, so the list has to follow.
    #[test]
    fn the_arrow_keys_bring_the_caret_back_into_view() {
        let mut h = Harness::new();
        let dir = scratch_dir("long");
        let long: String = (0..300)
            .map(|i| format!("Line {i} of the story.\n"))
            .collect();
        std::fs::write(dir.join("story.ink"), long).expect("writing the story");
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        h.settle();
        let (manuscript, editor, handle) = h.read(|cx| {
            let manuscript = studio.read(cx).manuscript.clone();
            let m = manuscript.read(cx);
            (
                manuscript.clone(),
                m.section_editor("story.ink").expect("mounted"),
                m.section_focus("story.ink", cx).expect("mounted"),
            )
        });
        h.app_window(window, |window, cx| window.focus(&handle, cx));
        // The caret on line 5, put there as navigation does, then the view
        // scrolled far below it.
        h.update(|cx| manuscript.update(cx, |m, cx| m.reveal_span("story.ink", 100..100, cx)));
        h.capture(window);
        h.update(|cx| manuscript.update(cx, |m, cx| m.scroll_list_to(4000., cx)));
        h.capture(window);
        let on_screen = |h: &mut Harness| {
            h.read(|cx| {
                let m = manuscript.read(cx);
                let at = editor.read(cx).range_to_bounds(&{
                    let c = editor.read(cx).cursor();
                    c..c
                });
                let view = m.viewport();
                at.is_some_and(|at| at.top() >= view.top() && at.bottom() <= view.bottom())
            })
        };
        assert!(!on_screen(&mut h), "scrolled away from the caret first");
        h.press(window, "down");
        // The view follows after layout: a frame to see the caret moved,
        // one to draw where the list went.
        h.capture(window);
        h.capture(window);
        assert!(on_screen(&mut h), "the caret is back in view");
    }

    /// How long a pinned-lines test waits for the worker's scopes: its first
    /// analysis of a project is seconds in a debug build, more under a
    /// loaded parallel run. Only a failure waits it out.
    const PINS_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

    /// A long knot with a long stitch, then another knot: room to scroll
    /// past each header.
    fn long_outline_project() -> std::path::PathBuf {
        let dir = scratch_dir("long-outline");
        let lines =
            |what: &str| -> String { (0..60).map(|i| format!("{what} line {i}.\n")).collect() };
        let story = format!(
            "-> start\n=== start ===\n{}= second\n{}=== market ===\n{}",
            lines("Start"),
            lines("Second"),
            lines("Market"),
        );
        std::fs::write(dir.join("story.ink"), story).expect("writing the story");
        dir
    }

    /// #3689 case 1: Write mode's place survives closing and reopening the
    /// project — the same line at the top, as text, not as pixels.
    #[test]
    fn write_modes_place_survives_a_reopen() {
        let mut h = Harness::new();
        let root = long_outline_project();
        let window = h.open(&root);
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        let manuscript = h.read(|cx| studio.read(cx).manuscript.clone());
        // Line ~80, a few pixels into it.
        h.update(|cx| manuscript.update(cx, |m, cx| m.scroll_list_to(92. + 80. * 19.5 + 7., cx)));
        h.redraw(window);
        h.redraw(window);
        let before = h
            .read(|cx| manuscript.read(cx).anchor(cx))
            .expect("a place to remember");
        assert!(!before.on_break, "scrolled into the text: {before:?}");
        assert!(before.offset > 0, "{before:?}");

        h.dispatch(window, brink_gpui_shell::commands::CloseWindow);
        assert!(!h.is_open(window));
        let window = h.open(&root);
        let studio = h.studio(window).expect("reopened");
        let manuscript = h.read(|cx| studio.read(cx).manuscript.clone());
        let back = h.settle_until(std::time::Duration::from_secs(20), |h| {
            h.redraw(window);
            let now = h.read(|cx| manuscript.read(cx).anchor(cx));
            now.as_ref()
                .is_some_and(|a| a.path == before.path && a.offset == before.offset)
        });
        let now = h.read(|cx| manuscript.read(cx).anchor(cx));
        assert!(back, "reopened at {now:?}, not {before:?}");
        // Held back until it got there, and shown once it did — its pinned
        // lines with it, not fading in after.
        h.redraw(window);
        assert!(!h.read(|cx| manuscript.read(cx).is_opening()));
        assert_eq!(
            h.update(|cx| manuscript.update(cx, |m, cx| m.pinned_texts(cx))),
            ["story.ink", "=== start ===", "= second"]
        );
        assert!(h.read(|cx| manuscript.read(cx).pins_appeared_with_the_view()));
    }

    /// The text of the line a manuscript anchor names, for the #3689 tests.
    fn anchored_line(h: &mut Harness, studio: &gpui::Entity<crate::Studio>) -> Option<String> {
        h.read(|cx| {
            let m = studio.read(cx).manuscript.read(cx);
            let anchor = m.anchor(cx)?;
            let editor = m.section_editor(&anchor.path)?;
            let text = editor.read(cx).value().to_string();
            let rest = text.get(anchor.offset..)?;
            Some(rest.lines().next().unwrap_or("").to_owned())
        })
    }

    /// #3689 case 2: a mode switch out of Write and back leaves the place
    /// alone.
    #[test]
    fn write_modes_place_survives_a_mode_switch() {
        let mut h = Harness::new();
        let window = h.open(&long_outline_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        let manuscript = h.read(|cx| studio.read(cx).manuscript.clone());
        h.update(|cx| manuscript.update(cx, |m, cx| m.scroll_list_to(92. + 80. * 19.5 + 7., cx)));
        h.redraw(window);
        h.redraw(window);
        let before = anchored_line(&mut h, &studio).expect("a line at the top");
        h.dispatch(window, ModeScript);
        h.redraw(window);
        h.dispatch(window, ModeWrite);
        h.redraw(window);
        h.redraw(window);
        assert_eq!(
            anchored_line(&mut h, &studio).as_deref(),
            Some(before.as_str())
        );
    }

    /// #3689 case 3: the file changing on disk above the view keeps the
    /// same text at the top of it.
    #[test]
    fn an_edit_above_the_view_keeps_the_line_at_the_top() {
        let mut h = Harness::new();
        let root = long_outline_project();
        let window = h.open(&root);
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        let manuscript = h.read(|cx| studio.read(cx).manuscript.clone());
        h.update(|cx| manuscript.update(cx, |m, cx| m.scroll_list_to(92. + 80. * 19.5 + 7., cx)));
        h.redraw(window);
        h.redraw(window);
        let before = anchored_line(&mut h, &studio).expect("a line at the top");
        let path = root.join("story.ink");
        let text = std::fs::read_to_string(&path).expect("the story");
        std::fs::write(
            &path,
            format!("Added one.\nAdded two.\nAdded three.\n{text}"),
        )
        .expect("rewriting the story");
        // What the watcher would report; the harness does not watch disk.
        h.update(|cx| {
            let project = studio.read(cx).project.clone();
            project.update(cx, |p, cx| p.disk_changed(&["story.ink".to_owned()], cx));
        });
        let reloaded = h.settle_until(std::time::Duration::from_secs(20), |h| {
            h.redraw(window);
            h.read(|cx| {
                manuscript
                    .read(cx)
                    .section_editor("story.ink")
                    .is_some_and(|e| e.read(cx).value().starts_with("Added one."))
            })
        });
        assert!(reloaded, "the change on disk reached the manuscript");
        h.redraw(window);
        h.redraw(window);
        assert_eq!(
            anchored_line(&mut h, &studio).as_deref(),
            Some(before.as_str())
        );
    }

    /// #3689 case 4: a resize, and a font-size change that re-wraps and
    /// re-heights every row, keep the same line at the top.
    #[test]
    fn a_resize_or_a_zoom_keeps_the_line_at_the_top() {
        let mut h = Harness::new();
        let window = h.open(&long_outline_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        let manuscript = h.read(|cx| studio.read(cx).manuscript.clone());
        h.update(|cx| manuscript.update(cx, |m, cx| m.scroll_list_to(92. + 80. * 19.5 + 7., cx)));
        h.redraw(window);
        h.redraw(window);
        let before = anchored_line(&mut h, &studio).expect("a line at the top");

        h.app_window(window, |window, _| {
            window.resize(gpui::size(gpui::px(900.), gpui::px(500.)));
        });
        h.redraw(window);
        h.redraw(window);
        assert_eq!(
            anchored_line(&mut h, &studio).as_deref(),
            Some(before.as_str()),
            "after a resize"
        );

        h.press(window, "cmd-=");
        h.press(window, "cmd-=");
        h.redraw(window);
        h.redraw(window);
        h.redraw(window);
        assert_eq!(
            anchored_line(&mut h, &studio).as_deref(),
            Some(before.as_str()),
            "after a zoom"
        );
    }

    /// Scrolled into a stitch, its knot's header and its own stay pinned at
    /// the top of the manuscript; back at the top, nothing is.
    #[test]
    fn the_knot_and_stitch_lines_pin_as_they_scroll_past() {
        let mut h = Harness::new();
        let window = h.open(&long_outline_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        let manuscript = h.read(|cx| studio.read(cx).manuscript.clone());
        let pinned = |h: &mut Harness| {
            h.capture(window);
            h.update(|cx| manuscript.update(cx, |m, cx| m.pinned_texts(cx)))
        };
        // Line ~80 of the file: inside `second`.
        h.update(|cx| manuscript.update(cx, |m, cx| m.scroll_list_to(92. + 80. * 19.5, cx)));
        h.capture(window);
        // The file's row comes at once; its knot and stitch once the
        // outline lands.
        let found = h.settle_until(PINS_WAIT, |h| pinned(h).len() == 3);
        assert!(found, "the knot and stitch never pinned");
        assert_eq!(pinned(&mut h), ["story.ink", "=== start ===", "= second"]);
        // Hovered, a pinned row still covers the text under it.
        h.hover(window, 600., 45.);
        let shot = scratch_dir("shot").join("pinned.png");
        h.screenshot(window, &shot);
        eprintln!("pinned screenshot: {}", shot.display());

        h.update(|cx| manuscript.update(cx, |m, cx| m.scroll_list_to(0., cx)));
        assert!(pinned(&mut h).is_empty(), "the chapter break is in view");
        // Past the break but above the first knot: the file's row alone.
        h.update(|cx| manuscript.update(cx, |m, cx| m.scroll_list_to(92. + 1., cx)));
        assert_eq!(pinned(&mut h), ["story.ink"]);
    }

    /// The next knot's header pushes the pinned strip up as it arrives,
    /// rather than replacing it outright.
    #[test]
    fn the_next_knot_pushes_the_pinned_lines_up() {
        let mut h = Harness::new();
        let window = h.open(&long_outline_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        h.capture(window);
        let manuscript = h.read(|cx| studio.read(cx).manuscript.clone());
        let row = h
            .read(|cx| manuscript.read(cx).row_height("story.ink", cx))
            .expect("laid out");
        // `=== market ===` is line 123 (from zero); put it a row and a half
        // below the top, under the two pinned rows.
        let into = 92. + (123. - 1.5) * row;
        h.update(|cx| manuscript.update(cx, |m, cx| m.scroll_list_to(into, cx)));
        let settled = h.settle_until(PINS_WAIT, |h| {
            h.capture(window);
            h.update(|cx| manuscript.update(cx, |m, cx| m.pinned_texts(cx)))
                .len()
                == 3
        });
        assert!(settled, "the file, knot and stitch pin");
        let pushes = h.update(|cx| manuscript.update(cx, |m, cx| m.pinned_pushes(cx)));
        assert_eq!(pushes.len(), 3);
        // The file's row stays — the file goes on — while its knot and
        // stitch slide up behind it, clear of the header coming up.
        assert!(pushes[0].abs() < 1., "the file's row stays: {pushes:?}");
        assert!(
            (pushes[1] + 1.5 * row).abs() < 1. && (pushes[2] + 1.5 * row).abs() < 1.,
            "the knot and stitch are a row and a half up: {pushes:?}"
        );
        let shot = scratch_dir("shot").join("pushed.png");
        h.screenshot(window, &shot);
        eprintln!("pushed screenshot: {}", shot.display());
    }

    /// A click on a pinned row goes to its header and nowhere else: the
    /// press must not reach the text under the row first.
    #[test]
    fn a_click_on_a_pinned_row_goes_only_to_its_header() {
        let mut h = Harness::new();
        let window = h.open(&long_outline_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        h.capture(window);
        let manuscript = h.read(|cx| studio.read(cx).manuscript.clone());
        let row = h
            .read(|cx| manuscript.read(cx).row_height("story.ink", cx))
            .expect("laid out");
        h.update(|cx| manuscript.update(cx, |m, cx| m.scroll_list_to(92. + 80. * row, cx)));
        let pinned = h.settle_until(PINS_WAIT, |h| {
            h.capture(window);
            h.update(|cx| manuscript.update(cx, |m, cx| m.pinned_texts(cx)))
                .len()
                == 3
        });
        assert!(pinned, "the file, knot and stitch pin");
        let caret = |h: &mut Harness| {
            h.read(|cx| manuscript.read(cx).caret().map(|(p, o)| (p.to_owned(), o)))
        };
        let editor = h
            .read(|cx| manuscript.read(cx).section_editor("story.ink"))
            .expect("mounted");
        let cursor = |h: &mut Harness| h.read(|cx| editor.read(cx).cursor());
        let before = (caret(&mut h), cursor(&mut h));
        // The knot's row: the second, under the file's.
        let (x, y) = h.read(|cx| {
            let view = manuscript.read(cx).viewport();
            (
                f32::from(view.center().x),
                f32::from(view.top()) + row * 1.5,
            )
        });
        h.hover(window, x, y);
        h.mouse_down(window, x, y);
        h.capture(window);
        assert_eq!(
            (caret(&mut h), cursor(&mut h)),
            before,
            "the press stays on the row"
        );
        h.mouse_up(window, x, y);
        h.capture(window);
        let header = "-> start\n".len();
        assert_eq!(caret(&mut h), Some(("story.ink".to_owned(), header)));
    }

    /// A jump lands where the line really is: prose wraps, so counting
    /// newlines puts a far line well above its true place.
    #[test]
    fn a_reveal_finds_its_line_through_wrapped_prose() {
        let mut h = Harness::new();
        let dir = scratch_dir("wrapped");
        let long = "The rain keeps on, and the lamp gutters, and nobody comes; ".repeat(6);
        let prose: String = (0..80).map(|i| format!("{i} {long}\n")).collect();
        // Room after it, so the list can scroll it to the top.
        let story = format!("-> start\n=== start ===\n{prose}=== market ===\n{prose}");
        std::fs::write(dir.join("story.ink"), &story).expect("writing the story");
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        h.capture(window);
        let manuscript = h.read(|cx| studio.read(cx).manuscript.clone());
        let market = story.find("=== market").expect("the knot");
        h.update(|cx| {
            manuscript.update(cx, |m, cx| m.reveal_span("story.ink", market..market, cx))
        });
        h.capture(window);
        h.capture(window);
        let (at, view) = h.read(|cx| {
            let m = manuscript.read(cx);
            let editor = m.section_editor("story.ink").expect("mounted");
            (
                editor.read(cx).range_to_bounds(&(market..market)),
                m.viewport(),
            )
        });
        let at = at.expect("the line is laid out");
        // Near the top, where a reveal puts it (a few rows down, clear of
        // the pinned lines) — not dragged in at the bottom edge after
        // landing a screen short.
        let rows_down = f32::from(at.top() - view.top()) / f32::from(at.size.height);
        assert!(
            (2.0..8.0).contains(&rows_down),
            "the knot's header is near the top: {rows_down} rows down"
        );
    }

    /// Inside a choice, inside a conditional's branch: each block pins,
    /// knot first, under the file's row — all but the conditional's bare
    /// `{`, which says nothing its branch doesn't.
    #[test]
    fn choices_and_conditional_branches_pin_too() {
        let mut h = Harness::new();
        let dir = scratch_dir("nested");
        let body: String = (0..40)
            .map(|i| format!("        Near line {i}.\n"))
            .collect();
        let story = format!(
            "VAR x = 2\n-> start\n=== start ===\nIntro.\n* [Hide]\n    Dark.\n    {{\n    - x > 1:\n{body}    - else:\n        Far.\n    }}\n    -> DONE\n"
        );
        std::fs::write(dir.join("story.ink"), &story).expect("writing the story");
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        h.capture(window);
        let manuscript = h.read(|cx| studio.read(cx).manuscript.clone());
        let row = h
            .read(|cx| manuscript.read(cx).row_height("story.ink", cx))
            .expect("laid out");
        // Line 30 of the branch body at the top.
        let line = story[..story.find("Near line 30").expect("the line")]
            .matches('\n')
            .count();
        h.update(|cx| manuscript.update(cx, |m, cx| m.scroll_list_to(92. + line as f32 * row, cx)));
        let pinned = |h: &mut Harness| {
            h.capture(window);
            h.update(|cx| manuscript.update(cx, |m, cx| m.pinned_texts(cx)))
        };
        let found = h.settle_until(PINS_WAIT, |h| pinned(h).len() == 4);
        assert!(found, "pinned: {:?}", pinned(&mut h));
        let texts: Vec<String> = pinned(&mut h).iter().map(|t| t.trim().to_owned()).collect();
        assert_eq!(
            texts,
            // The conditional's bare `{` takes no row: its branch says it.
            ["story.ink", "=== start ===", "* [Hide]", "- x > 1:"]
        );
        // Each line in the editor's own colours, not one per kind.
        assert!(h.update(|cx| manuscript.update(cx, |m, cx| m.pinned_lines_highlighted(cx))));
        let shot = scratch_dir("shot").join("nested.png");
        h.screenshot(window, &shot);
        eprintln!("nested screenshot: {}", shot.display());
    }

    /// The pins hold through typing: an edit and the analysis it causes
    /// never leave a frame with the knot and stitch missing, in Write's
    /// manuscript or Script's editor — the held outline is carried across
    /// the edit until the fresh one lands.
    #[test]
    fn the_pinned_lines_do_not_flash_while_typing() {
        let mut h = Harness::new();
        let window = h.open(&long_outline_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        let (manuscript, project) = h.read(|cx| {
            let s = studio.read(cx);
            (s.manuscript.clone(), s.project.clone())
        });
        let pinned = |h: &mut Harness| {
            h.capture(window);
            h.update(|cx| manuscript.update(cx, |m, cx| m.pinned_texts(cx)))
        };
        h.update(|cx| manuscript.update(cx, |m, cx| m.scroll_list_to(92. + 80. * 19.5, cx)));
        assert!(h.settle_until(PINS_WAIT, |h| pinned(h).len() == 3));
        let expected = pinned(&mut h);
        let mut text = h.read(|cx| {
            project
                .read(cx)
                .loaded_source("story.ink")
                .expect("loaded")
                .to_owned()
        });
        for n in 0..4 {
            // Above the view, so every header below moves.
            let (was, now) = ("x".repeat(n), "x".repeat(n + 1));
            text = text.replacen(
                &format!("Start line 1{was}."),
                &format!("Start line 1{now}."),
                1,
            );
            let next = text.clone();
            h.update(|cx| {
                project.update(cx, |p, cx| {
                    p.edit("story.ink", next, None, cx);
                });
            });
            for frame in 0..12 {
                h.advance(std::time::Duration::from_millis(5));
                assert_eq!(pinned(&mut h), expected, "edit {n}, frame {frame}");
            }
        }

        // Script's editor, the same.
        h.dispatch(window, ModeScript);
        h.capture(window);
        let document = h
            .read(|cx| studio.read(cx).code.read(cx).active_document().cloned())
            .expect("the entry is open");
        let editor = h.read(|cx| document.read(cx).editor().clone());
        let row = h
            .read(|cx| editor.read(cx).line_height())
            .expect("laid out");
        h.app_window(window, |_, cx| {
            editor.update(cx, |e, cx| {
                e.set_scroll_offset(gpui::point(gpui::px(0.), -row * 80.), cx)
            });
        });
        let pinned = |h: &mut Harness| {
            h.capture(window);
            h.update(|cx| document.update(cx, |d, cx| d.pinned_texts(cx)))
        };
        assert!(h.settle_until(PINS_WAIT, |h| !pinned(h).is_empty()));
        let expected = pinned(&mut h);
        // Typed in the editor itself, in view, as an author types.
        for n in 0..4 {
            h.app_window(window, |window, cx| {
                editor.update(cx, |state, cx| {
                    let at = state.value().find("Second line 25").expect("in the file")
                        + "Second line 25".len();
                    state.set_selected_range(at..at, cx);
                    state.replace("x", window, cx);
                });
            });
            for frame in 0..12 {
                h.advance(std::time::Duration::from_millis(5));
                assert_eq!(pinned(&mut h), expected, "script, edit {n}, frame {frame}");
            }
        }
        let _ = text;
    }

    /// An edit from outside Script's editor — on disk, or in another view
    /// — keeps the author's caret and view: the same text stays at the top,
    /// moved only by the lines the change added above it, and the caret
    /// stays on its own text. (It used to jump the caret to the change and
    /// scroll there, back to the top of a file edited near its start.)
    #[test]
    fn an_edit_from_elsewhere_keeps_scripts_caret_and_view() {
        let mut h = Harness::new();
        let window = h.open(&long_outline_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeScript);
        h.capture(window);
        let (document, project) = h.read(|cx| {
            let s = studio.read(cx);
            (
                s.code.read(cx).active_document().cloned().expect("open"),
                s.project.clone(),
            )
        });
        let editor = h.read(|cx| document.read(cx).editor().clone());
        let row = h
            .read(|cx| editor.read(cx).line_height())
            .expect("laid out");
        h.app_window(window, |_, cx| {
            editor.update(cx, |e, cx| {
                e.set_scroll_offset(gpui::point(gpui::px(0.), -row * 80.), cx)
            });
        });
        h.capture(window);
        let caret_at = |h: &mut Harness| {
            h.read(|cx| {
                let e = editor.read(cx);
                let text = e.value().to_string();
                let at = e.selected_range().start;
                text[at..].lines().next().unwrap_or("").to_owned()
            })
        };
        h.app_window(window, |_, cx| {
            editor.update(cx, |e, cx| {
                let at = e
                    .value()
                    .to_string()
                    .find("Second line 25.")
                    .expect("there");
                e.set_selected_range(at..at, cx);
            });
        });
        h.capture(window);
        let top = |h: &mut Harness| {
            h.read(|cx| {
                let e = editor.read(cx);
                let text = e.value().to_string();
                let at = e.visible_offset_range().expect("laid out").start;
                text[at..].lines().next().unwrap_or("").to_owned()
            })
        };
        let before = top(&mut h);
        assert_eq!(caret_at(&mut h), "Second line 25.");

        let edit = |h: &mut Harness, from: &str, to: &str| {
            let next = h.read(|cx| {
                project
                    .read(cx)
                    .loaded_source("story.ink")
                    .expect("loaded")
                    .replacen(from, to, 1)
            });
            h.update(|cx| {
                project.update(cx, |p, cx| {
                    p.edit("story.ink", next, None, cx);
                });
            });
            for _ in 0..4 {
                h.capture(window);
            }
        };
        // Within a line, above the view.
        edit(&mut h, "Start line 2.", "Start line 2, edited.");
        assert_eq!(top(&mut h), before, "the view stays");
        assert_eq!(caret_at(&mut h), "Second line 25.", "the caret stays");
        // Three lines added above the view: still the same text at the top.
        edit(&mut h, "Start line 3.", "Start line 3.\nOne.\nTwo.\nThree.");
        assert_eq!(top(&mut h), before, "the view follows its text");
        assert_eq!(caret_at(&mut h), "Second line 25.");
    }

    /// Bring `window` to the front, as the platform does when the author
    /// switches back to the app.
    fn activate(h: &mut Harness, window: AnyWindowHandle) {
        h.app_window(window, |window, _| window.activate_window());
        h.settle();
        h.redraw(window);
    }

    /// Switching to another app and back leaves Write's view where the
    /// author scrolled it. The return used to count as the caret's editor
    /// gaining focus, and the kit asked the manuscript to scroll back to
    /// the caret.
    #[test]
    fn returning_to_the_window_keeps_writes_scroll() {
        let mut h = Harness::new();
        let window = h.open(&long_outline_project());
        activate(&mut h, window);
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        h.capture(window);
        let manuscript = h.read(|cx| studio.read(cx).manuscript.clone());
        let editor = h
            .read(|cx| manuscript.read(cx).section_editor("story.ink"))
            .expect("mounted");
        h.app_window(window, |window, cx| {
            editor.update(cx, |e, cx| {
                let at = e.value().to_string().find("Start line 17.").expect("there");
                e.set_selected_range(at..at, cx);
                window.focus(&gpui::Focusable::focus_handle(&*e, cx), cx);
            });
        });
        h.capture(window);
        h.capture(window);
        h.update(|cx| manuscript.update(cx, |m, cx| m.scroll_list_to(92. + 100. * 19.5, cx)));
        h.capture(window);
        h.capture(window);
        let before = h.read(|cx| manuscript.read(cx).anchor(cx));
        let other = h.open(&long_outline_project());
        activate(&mut h, other);
        activate(&mut h, window);
        h.capture(window);
        h.capture(window);
        let after = h.read(|cx| manuscript.read(cx).anchor(cx));
        assert_eq!(before, after, "the view stayed where it was scrolled");
    }

    /// Write mode's scrollbar carries a mark where each file starts
    /// (decision log 2026-12-03): crowded marks merge by default and stack
    /// under the internal toggle; a press on a mark goes to its file.
    #[test]
    fn the_manuscript_scrollbar_marks_each_file() {
        let dir = scratch_dir("marks");
        std::fs::write(
            dir.join("brink.toml"),
            "[project]\nentry = \"a_long.ink\"\n",
        )
        .expect("writing the config");
        let long =
            |what: &str| -> String { (0..1500).map(|i| format!("{what} line {i}.\n")).collect() };
        std::fs::write(dir.join("a_long.ink"), format!("-> END\n{}", long("First")))
            .expect("writing");
        for n in 1..=5 {
            std::fs::write(dir.join(format!("b{n}.ink")), "A short file.\n").expect("writing");
        }
        std::fs::write(dir.join("c_long.ink"), long("Middle")).expect("writing");
        std::fs::write(dir.join("d_long.ink"), long("Last")).expect("writing");

        let mut h = Harness::new();
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        let manuscript = h.read(|cx| studio.read(cx).manuscript.clone());
        h.update(|cx| manuscript.update(cx, |m, cx| m.scroll_by(40., cx)));
        h.redraw(window);
        h.redraw(window);
        let marks = |h: &mut Harness| h.read(|cx| manuscript.read(cx).scroll_marks_for_test(cx));

        // Merged: the five short files, a couple of pixels apart on the
        // track, take fewer marks than files; the long ones keep their own.
        let merged = marks(&mut h);
        let names: Vec<Vec<String>> = merged.iter().map(|(files, _)| files.clone()).collect();
        assert!(names.len() < 8, "{names:?}");
        assert_eq!(
            names.first().map(Vec::as_slice),
            Some(&["a_long.ink".to_owned()][..])
        );
        assert_eq!(
            names.last().map(Vec::as_slice),
            Some(&["d_long.ink".to_owned()][..])
        );
        assert!(names.iter().any(|run| run.len() > 1), "{names:?}");
        // Past the marks' fade-in, which runs on the simulated clock.
        h.advance(std::time::Duration::from_millis(400));
        let shot = scratch_dir("shot").join("scrollbar-marks.png");
        h.screenshot(window, &shot);
        eprintln!("scrollbar marks screenshot: {}", shot.display());

        // Stacked: one mark per file.
        h.dispatch(window, super::ToggleStackedScrollbarMarks);
        h.redraw(window);
        assert_eq!(marks(&mut h).len(), 8);
        h.dispatch(window, super::ToggleStackedScrollbarMarks);
        h.redraw(window);

        // A press on the last file's mark goes to its chapter break.
        let (_, (x, y)) = marks(&mut h).last().cloned().expect("a mark");
        h.click_with(window, x, y, gpui::Modifiers::default());
        let there = h.settle_until(std::time::Duration::from_secs(3), |h| {
            h.redraw(window);
            h.read(|cx| manuscript.read(cx).anchor(cx))
                .is_some_and(|a| a.path == "d_long.ink")
        });
        let now = h.read(|cx| manuscript.read(cx).anchor(cx));
        assert!(there, "went to the file: {now:?}");
    }

    /// The layout cache's rows for every file are the rows that file's
    /// section draws (`docs/gpui-measured-layout-spec.md` §4): at three
    /// column widths, with a fold, and after an edit to a file never shown
    /// (applied to the cache in place). Lines long enough to wrap, so the
    /// comparison can fail.
    #[test]
    fn the_layout_cache_matches_every_section() {
        let dir = scratch_dir("layout_cache");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"a.ink\"\n")
            .expect("writing the config");
        let prose = |what: &str, n: usize| -> String {
            (0..n)
                .map(|i| match i % 4 {
                    0 => format!("{what} {i}: the rain keeps on against the long windows of the station, and nobody on the platform looks up.\n"),
                    1 => format!("Short {i}.\n"),
                    2 => "\n".to_owned(),
                    _ => format!("* [{what} {i}, a choice long enough to wrap onto a second row at a narrow column] It does.\n"),
                })
                .collect()
        };
        let a = format!(
            "-> opening\n=== opening ===\n{}-> next\n=== next ===\n{}-> END\n",
            prose("Opening", 40),
            prose("Next", 40)
        );
        std::fs::write(dir.join("a.ink"), &a).expect("writing");
        for name in ["b.ink", "c.ink", "d.ink"] {
            std::fs::write(dir.join(name), prose(name, 160)).expect("writing");
        }
        let files = ["a.ink", "b.ink", "c.ink", "d.ink"];

        let mut h = Harness::new();
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        let manuscript = h.read(|cx| studio.read(cx).manuscript.clone());
        let complete = |h: &mut Harness| {
            h.settle_until(std::time::Duration::from_secs(5), |h| {
                h.redraw(window);
                h.read(|cx| manuscript.read(cx).layout_for_test().0)
            })
        };
        assert!(complete(&mut h), "the cache measured every file");

        // An outside edit to the last file, which has never been drawn: a
        // long line into the middle, and a line out.
        h.update(|cx| {
            let project = studio.read(cx).project.clone();
            let old = project.read(cx).loaded_source("d.ink").expect("d").to_owned();
            let mut lines: Vec<&str> = old.lines().collect();
            lines.insert(50, "An inserted line, long enough to wrap onto several rows at any of the widths this test uses, and then some more after that.");
            lines.remove(10);
            let new = lines.join("\n") + "\n";
            project.update(cx, |p, cx| p.edit("d.ink", new, None, cx));
        });
        assert!(complete(&mut h));

        for width in [40., 64., 0.] {
            h.update(|cx| brink_gpui_shell::settings::update(cx, |s| s.manuscript_width = width));
            for (ix, path) in files.iter().enumerate() {
                h.update(|cx| manuscript.update(cx, |m, cx| m.reveal(path, cx)));
                h.redraw(window);
                h.redraw(window);
                assert!(complete(&mut h), "at {width}: re-measured");
                let lines = [0, 7, 41, 90];
                let drawn = h
                    .read(|cx| manuscript.read(cx).section_rows_for_test(path, &lines, cx))
                    .expect("the section laid out");
                let (_, rows) = h.read(|cx| manuscript.read(cx).layout_for_test());
                let starts: Vec<usize> = lines
                    .iter()
                    .map(|&line| {
                        h.read(|cx| manuscript.read(cx).layout_line_row_for_test(ix, line))
                            .expect("exact")
                    })
                    .collect();
                assert!(
                    drawn.0
                        > h.read(|cx| studio
                            .read(cx)
                            .project
                            .read(cx)
                            .loaded_source(path)
                            .expect("text")
                            .lines()
                            .count()),
                    "at {width}, {path}: something wraps"
                );
                assert_eq!(
                    (rows[ix].expect("exact"), starts),
                    drawn,
                    "at {width}, {path}"
                );
            }
        }

        // A fold in the first file: the cache mirrors it.
        h.update(|cx| manuscript.update(cx, |m, cx| m.reveal("a.ink", cx)));
        let folded = h.settle_until(std::time::Duration::from_secs(5), |h| {
            h.redraw(window);
            h.update(|cx| manuscript.update(cx, |m, cx| m.fold_for_test("a.ink", 1, true, cx)))
        });
        assert!(folded, "the knot folded");
        h.redraw(window);
        h.redraw(window);
        let drawn = h
            .read(|cx| {
                manuscript
                    .read(cx)
                    .section_rows_for_test("a.ink", &[0, 50], cx)
            })
            .expect("laid out");
        let rows = h.read(|cx| manuscript.read(cx).layout_for_test().1[0]);
        let start = h.read(|cx| manuscript.read(cx).layout_line_row_for_test(0, 50));
        assert_eq!((rows, start), (Some(drawn.0), Some(drawn.1[1])), "folded");
    }

    /// The scrollbar's marks are where they will stay from the moment they
    /// show: the measuring pass comes first, so drawing each file later
    /// moves none of them (`docs/gpui-measured-layout-spec.md` §4). The
    /// lines wrap, so a height from line counts would be far off.
    #[test]
    fn the_scrollbar_marks_do_not_move_as_files_are_drawn() {
        let dir = scratch_dir("marks_stable");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"a.ink\"\n")
            .expect("writing the config");
        let prose = |what: &str| -> String {
            (0..300)
                .map(|i| format!("{what} {i}: a sentence that runs on well past the width of the column, so that it wraps at least once.\n"))
                .collect()
        };
        std::fs::write(dir.join("a.ink"), format!("-> END\n{}", prose("First"))).expect("writing");
        for name in ["b.ink", "c.ink", "d.ink", "e.ink"] {
            std::fs::write(dir.join(name), prose(name)).expect("writing");
        }

        let mut h = Harness::new();
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        let manuscript = h.read(|cx| studio.read(cx).manuscript.clone());
        let measured = h.settle_until(std::time::Duration::from_secs(5), |h| {
            h.redraw(window);
            h.read(|cx| manuscript.read(cx).layout_for_test().0)
        });
        assert!(measured, "every file measured");
        h.redraw(window);
        let marks = |h: &mut Harness| {
            h.read(|cx| manuscript.read(cx).scroll_marks_for_test(cx))
                .into_iter()
                .map(|(files, (_, y))| (files, y))
                .collect::<Vec<_>>()
        };
        let first = marks(&mut h);
        assert_eq!(first.len(), 5, "{first:?}");
        for name in ["c.ink", "e.ink", "b.ink", "d.ink", "a.ink"] {
            h.update(|cx| manuscript.update(cx, |m, cx| m.reveal(name, cx)));
            h.redraw(window);
            h.redraw(window);
        }
        let after = marks(&mut h);
        for ((files, y), (_, y2)) in first.iter().zip(&after) {
            assert!((y - y2).abs() < 0.5, "{files:?} moved from {y} to {y2}");
        }
    }

    /// Resizing the window counts as moving the view, for the file marks as
    /// for the kit's bar (decision log 2026-12-03, "Resizing the window
    /// shows the scrollbar"): they show for the whole drag, rather than
    /// coming and going as the pointer dragging the edge slips on and off
    /// them. The window stays wider than the column, so nothing re-wraps.
    #[test]
    fn resizing_the_window_shows_the_scrollbar_marks() {
        let dir = scratch_dir("resize_marks");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"a.ink\"\n")
            .expect("writing the config");
        let prose =
            |what: &str| -> String { (0..300).map(|i| format!("{what} line {i}.\n")).collect() };
        std::fs::write(dir.join("a.ink"), format!("-> END\n{}", prose("First"))).expect("writing");
        std::fs::write(dir.join("b.ink"), prose("Second")).expect("writing");
        let mut h = Harness::new();
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        let manuscript = h.read(|cx| studio.read(cx).manuscript.clone());
        let measured = h.settle_until(std::time::Duration::from_secs(5), |h| {
            h.redraw(window);
            h.read(|cx| manuscript.read(cx).layout_for_test().0)
        });
        assert!(measured);
        h.resize(window, 1600., 900.);
        h.redraw(window);
        let mut last = h.read(|cx| manuscript.read(cx).last_scrolled_for_test());
        for step in 1..=4 {
            h.resize(window, 1600. - step as f32 * 30., 900.);
            let now = h.read(|cx| manuscript.read(cx).last_scrolled_for_test());
            assert!(
                now.is_some() && now > last,
                "step {step}: the resize counted"
            );
            last = now;
        }
        // A frame at the same size is not a resize.
        h.redraw(window);
        assert_eq!(
            h.read(|cx| manuscript.read(cx).last_scrolled_for_test()),
            last
        );
    }

    /// View ▸ Performance Overlay shows the kit's HUD over the window and
    /// hides it again (decision log 2026-12-04, "The studio's performance
    /// overlay is a build feature").
    #[cfg(feature = "perf-hud")]
    #[test]
    fn the_performance_overlay_comes_and_goes() {
        let dir = scratch_dir("perf_hud");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"a.ink\"\n")
            .expect("writing the config");
        std::fs::write(dir.join("a.ink"), "Hello.\n-> END\n").expect("writing");
        let mut h = Harness::new();
        let window = h.open(&dir);
        h.studio(window).expect("open");
        assert!(!h.read(|cx| crate::perf_hud::shown(cx)));
        h.dispatch(window, crate::perf_hud::TogglePerformanceOverlay);
        h.redraw(window);
        h.redraw(window);
        assert!(h.read(|cx| crate::perf_hud::shown(cx)));
        let shot = scratch_dir("shot").join("perf-hud.png");
        h.screenshot(window, &shot);
        eprintln!("performance overlay screenshot: {}", shot.display());
        h.dispatch(window, crate::perf_hud::TogglePerformanceOverlay);
        h.redraw(window);
        assert!(!h.read(|cx| crate::perf_hud::shown(cx)));
    }

    /// A resize that re-wraps the text leaves the layout cache re-measuring
    /// for many frames on a large project. The bar holds the last complete
    /// layout through them: its marks stay drawn, where they were, until
    /// every file is exact again (decision log 2026-12-03, "The scrollbar
    /// holds the last complete layout while files re-measure").
    #[test]
    fn the_scrollbar_holds_its_marks_while_files_re_measure() {
        const FILES: usize = 16;
        let dir = scratch_dir("marks_held");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"f0.ink\"\n")
            .expect("writing the config");
        let prose = |what: usize| -> String {
            (0..300)
                .map(|i| format!("File {what}, line {i}: a sentence that runs on well past the width of the column, so that it wraps at least once.\n"))
                .collect()
        };
        for ix in 0..FILES {
            let end = if ix == 0 { "-> END\n" } else { "" };
            std::fs::write(
                dir.join(format!("f{ix}.ink")),
                format!("{end}{}", prose(ix)),
            )
            .expect("writing");
        }
        let mut h = Harness::new();
        let window = h.open(&dir);
        h.resize(window, 1400., 900.);
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        let manuscript = h.read(|cx| studio.read(cx).manuscript.clone());
        let measured = h.settle_until(std::time::Duration::from_secs(60), |h| {
            h.redraw(window);
            h.read(|cx| manuscript.read(cx).layout_for_test().0)
        });
        assert!(measured, "every file measured");
        let marks = |h: &mut Harness| {
            h.read(|cx| manuscript.read(cx).scroll_marks_for_test(cx))
                .into_iter()
                .map(|(files, (_, y))| (files, y))
                .collect::<Vec<_>>()
        };
        let before = marks(&mut h);
        assert!(!before.is_empty());

        // Narrower than the column, so every file re-wraps.
        h.resize(window, 600., 900.);
        let mut held = 0;
        let complete = h.settle_until(std::time::Duration::from_secs(60), |h| {
            h.redraw(window);
            let complete = h.read(|cx| manuscript.read(cx).layout_for_test().0);
            let now = marks(h);
            if !complete {
                held += 1;
                assert_eq!(now.len(), before.len(), "the marks are drawn");
                for ((files, y), (files2, y2)) in before.iter().zip(&now) {
                    assert!(
                        files == files2 && (y - y2).abs() < 0.5,
                        "{files:?} at {y} became {files2:?} at {y2}"
                    );
                }
            }
            complete
        });
        assert!(complete, "the re-measure completed");
        assert!(held > 0, "the re-measure took more than a frame");
        // Done: the bar moves to the new layout, every file still marked.
        let after = marks(&mut h);
        assert_eq!(
            after.iter().map(|(files, _)| files.len()).sum::<usize>(),
            FILES
        );
    }

    /// The layout bench on the synthetic project (decision log 2026-12-03,
    /// "Large-project layout is held to a recorded budget";
    /// `docs/gpui-measured-layout-spec.md` §4): open to every file exact,
    /// then a stepped resize, its slowest frame and its re-measure, then a
    /// drag of the scrollbar's thumb down and back and its slowest frame.
    /// Prints the numbers; asserts only that each was taken, since the
    /// budget is read against a release build:
    ///
    /// ```sh
    /// cargo test --release -p brink-gpui layout_bench -- --ignored --nocapture
    /// ```
    ///
    /// The frames here are drawn back to back, so "open" is measuring plus
    /// drawing with no wait for the display; the real app measures 4ms a
    /// frame at the display's rate (`BRINK_GPUI_LAYOUT_TRACE`,
    /// `layout_trace`), and the budget is read off it. Text is shaped by
    /// cosmic-text, not CoreText. `BRINK_BENCH_FILES`, `BRINK_BENCH_LINES`
    /// and `BRINK_BENCH_TIMEOUT` (seconds) shrink it for trying it out.
    #[test]
    #[ignore = "a bench: run in release with --ignored --nocapture"]
    fn layout_bench() {
        use crate::layout_trace::TraceRecord;
        /// Steps of the thumb drag, each way.
        const DRAG_STEPS: usize = 240;
        use crate::synthetic::{BENCH_FILES, BENCH_LINES, write_project};
        let dir = scratch_dir("layout_bench");
        let started = std::time::Instant::now();
        let size = |var: &str, default: usize| {
            std::env::var(var)
                .ok()
                .and_then(|n| n.parse().ok())
                .unwrap_or(default)
        };
        let files = size("BRINK_BENCH_FILES", BENCH_FILES);
        let lines =
            write_project(&dir, files, size("BRINK_BENCH_LINES", BENCH_LINES), 1).expect("writing");
        eprintln!(
            "bench: {files} files, {lines} lines, written in {:?}",
            started.elapsed()
        );

        let mut h = Harness::new();
        let started = std::time::Instant::now();
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        eprintln!("bench: project open in {:?}", started.elapsed());
        h.resize(window, 1400., 900.);
        h.dispatch(window, ModeWrite);
        let manuscript = h.read(|cx| studio.read(cx).manuscript.clone());
        let records = |h: &mut Harness| h.read(|cx| manuscript.read(cx).layout_trace_for_test());
        let deadline = std::time::Instant::now()
            + std::time::Duration::from_secs(size("BRINK_BENCH_TIMEOUT", 900) as u64);
        while !records(&mut h)
            .iter()
            .any(|r| matches!(r, TraceRecord::Opened { .. }))
        {
            let late = std::time::Instant::now() > deadline;
            let state = if late {
                let (complete, rows) = h.read(|cx| manuscript.read(cx).layout_for_test());
                let exact = rows.iter().filter(|r| r.is_some()).count();
                format!("complete {complete}, {exact} of {} files exact", rows.len())
            } else {
                String::new()
            };
            assert!(!late, "the open never completed: {state}");
            h.redraw(window);
        }
        // A drag narrower, a step a frame, as a live resize draws it, from
        // wider than the manuscript's column to well inside it, so the
        // text re-wraps.
        for step in 0..=12 {
            h.resize(window, 1000. - step as f32 * 40., 900.);
        }
        while !records(&mut h)
            .iter()
            .any(|r| matches!(r, TraceRecord::Resized { .. }))
        {
            assert!(
                std::time::Instant::now() < deadline,
                "the resize re-wrapped, and the re-measure completed"
            );
            h.redraw(window);
        }
        // A drag of the thumb from the top to the bottom and back, a step a
        // frame: every frame brings files into view, the first time down
        // each drawn for the first time.
        for step in (0..=DRAG_STEPS).chain((0..=DRAG_STEPS).rev()) {
            let fraction = step as f32 / DRAG_STEPS as f32;
            h.update(|cx| manuscript.read(cx).thumb_drag_for_test(Some(fraction)));
            h.redraw(window);
        }
        h.update(|cx| manuscript.read(cx).thumb_drag_for_test(None));
        h.redraw(window);
        assert!(
            records(&mut h)
                .iter()
                .any(|r| matches!(r, TraceRecord::Dragged { .. })),
            "the drag was recorded"
        );
        for record in records(&mut h) {
            eprintln!("bench: {record}");
        }
    }

    /// Scrolling up from a file at the end of the project — reopened there,
    /// the files above it never laid out — goes into the file directly
    /// above, not past it: the list counts an unseen file as nothing, so its
    /// own wheel scroll skipped such files whole. With every item's height
    /// exact (`docs/gpui-measured-layout-spec.md` §3.3), gpui's own wheel
    /// scroll is right.
    #[test]
    fn the_wheel_does_not_skip_a_file_never_seen() {
        let dir = scratch_dir("wheel");
        std::fs::write(
            dir.join("brink.toml"),
            "[project]\nentry = \"a_first.ink\"\n",
        )
        .expect("writing the config");
        let long =
            |what: &str| -> String { (0..800).map(|i| format!("{what} line {i}.\n")).collect() };
        std::fs::write(
            dir.join("a_first.ink"),
            format!("-> END\n{}", long("First")),
        )
        .expect("writing");
        std::fs::write(dir.join("b_middle.ink"), long("Middle")).expect("writing");
        std::fs::write(dir.join("c_last.ink"), long("Last")).expect("writing");

        let mut h = Harness::new();
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        h.redraw(window);
        let manuscript = h.read(|cx| studio.read(cx).manuscript.clone());
        // Straight to the last file: the middle one is never laid out.
        h.update(|cx| manuscript.update(cx, |m, cx| m.reveal("c_last.ink", cx)));
        h.redraw(window);
        h.redraw(window);
        let top = |h: &mut Harness| {
            h.read(|cx| manuscript.read(cx).anchor(cx))
                .map(|a| a.path)
                .unwrap_or_default()
        };
        assert_eq!(top(&mut h), "c_last.ink");
        let (_, (x, _)) = h
            .read(|cx| manuscript.read(cx).scroll_marks_for_test(cx))
            .first()
            .cloned()
            .expect("a mark");
        // A few ticks up, from over the text.
        for _ in 0..3 {
            h.scroll_wheel(window, x - 400., 400., 60.);
            h.redraw(window);
        }
        assert_eq!(top(&mut h), "b_middle.ink", "the file directly above");
    }

    /// Script's editors pin the same lines, from their own scroll.
    #[test]
    fn script_pins_the_knot_and_stitch_lines_too() {
        let mut h = Harness::new();
        let window = h.open(&long_outline_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeScript);
        h.capture(window);
        let document = h
            .read(|cx| studio.read(cx).code.read(cx).active_document().cloned())
            .expect("the entry is open");
        let editor = h.read(|cx| document.read(cx).editor().clone());
        let row = h
            .read(|cx| editor.read(cx).line_height())
            .expect("laid out");
        // Line 80 of the file at the top: inside `second`.
        h.app_window(window, |_, cx| {
            editor.update(cx, |e, cx| {
                e.set_scroll_offset(gpui::point(gpui::px(0.), -row * 80.), cx)
            });
        });
        let pinned = |h: &mut Harness| {
            h.capture(window);
            h.update(|cx| document.update(cx, |d, cx| d.pinned_texts(cx)))
        };
        let found = h.settle_until(PINS_WAIT, |h| !pinned(h).is_empty());
        assert!(found, "nothing pinned");
        assert_eq!(pinned(&mut h), ["=== start ===", "= second"]);
        let shot = scratch_dir("shot").join("script-pinned.png");
        h.screenshot(window, &shot);
        eprintln!("script pinned screenshot: {}", shot.display());
    }

    /// The arrow keys carry the caret out of one file and into the next:
    /// the manuscript moves as one text.
    #[test]
    fn the_arrow_keys_cross_between_files() {
        let mut h = Harness::new();
        let window = h.open(&chapters_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        h.capture(window);
        let manuscript = h.read(|cx| studio.read(cx).manuscript.clone());
        let caret = |h: &mut Harness| {
            h.read(|cx| manuscript.read(cx).caret().map(|(p, o)| (p.to_owned(), o)))
        };
        let focus = |h: &mut Harness, path: &str| {
            let handle = h
                .read(|cx| manuscript.read(cx).section_focus(path, cx))
                .expect("mounted");
            h.app_window(window, |window, cx| window.focus(&handle, cx));
        };
        // `chapter_two`'s first line, column 4.
        h.update(|cx| manuscript.update(cx, |m, cx| m.reveal_span("chapter_two.ink", 4..4, cx)));
        focus(&mut h, "chapter_two.ink");
        h.capture(window);

        // Up from its first line: the last line of the file above, which
        // ends with an empty line after `-> END`.
        h.press(window, "up");
        h.capture(window);
        let draft = "=== alternate_ending ===\nThe door stays shut.\n-> END\n";
        assert_eq!(
            caret(&mut h),
            Some(("alternate_ending.ink".to_owned(), draft.len()))
        );
        // Up again stays in that file, as any editor would.
        h.press(window, "up");
        h.capture(window);
        assert_eq!(
            caret(&mut h).map(|(p, _)| p).as_deref(),
            Some("alternate_ending.ink")
        );

        // Down twice: off its last line, into `chapter_two`'s first.
        h.press(window, "down");
        h.press(window, "down");
        h.capture(window);
        assert_eq!(caret(&mut h), Some(("chapter_two.ink".to_owned(), 0)));

        // Left from the very start: the end of the file above.
        h.press(window, "left");
        h.capture(window);
        assert_eq!(
            caret(&mut h),
            Some(("alternate_ending.ink".to_owned(), draft.len()))
        );
        // Right from its very end: back to the start.
        h.press(window, "right");
        h.capture(window);
        assert_eq!(caret(&mut h), Some(("chapter_two.ink".to_owned(), 0)));
    }

    /// In Script, a cursor that moves under the pinned lines is scrolled
    /// clear of them, as it would be off the edge.
    #[test]
    fn script_keeps_the_cursor_clear_of_the_pinned_lines() {
        let mut h = Harness::new();
        let dir = long_outline_project();
        let story = std::fs::read_to_string(dir.join("story.ink")).expect("the story");
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeScript);
        h.capture(window);
        let document = h
            .read(|cx| studio.read(cx).code.read(cx).active_document().cloned())
            .expect("the entry is open");
        let editor = h.read(|cx| document.read(cx).editor().clone());
        let row = h
            .read(|cx| editor.read(cx).line_height())
            .expect("laid out");
        h.app_window(window, |_, cx| {
            editor.update(cx, |e, cx| {
                e.set_scroll_offset(gpui::point(gpui::px(0.), -row * 80.), cx)
            });
        });
        let pinned = h.settle_until(PINS_WAIT, |h| {
            h.capture(window);
            h.update(|cx| document.update(cx, |d, cx| d.pinned_texts(cx)))
                .len()
                == 2
        });
        assert!(pinned, "the knot and stitch pin");
        // The cursor onto line 81, the first in view: under the strip.
        let line_81: usize = story.split_inclusive('\n').take(80).map(str::len).sum();
        h.app_window(window, |_, cx| {
            editor.update(cx, |e, cx| e.set_selected_range(line_81..line_81, cx));
        });
        h.capture(window);
        h.capture(window);
        // Measured as the editor counts it — its line's display row, less
        // how far it has scrolled — not through bounds from its last layout.
        let rows_down = h.read(|cx| {
            let state = editor.read(cx);
            let y = row * state.display_map().buffer_line_to_display_row(80) as f32
                + state.scroll_offset().y;
            f32::from(y) / f32::from(row)
        });
        assert!(
            rows_down >= 2. - 0.05,
            "the cursor is below the two pinned rows: {rows_down} rows down"
        );
    }

    /// The title bar's crumb stays over the manuscript's text as the
    /// structure column slides in and pushes the column across.
    #[test]
    fn the_crumb_follows_the_text_as_the_structure_column_opens() {
        let mut h = Harness::new();
        let window = h.open(&chapters_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        h.dispatch(window, super::ToggleWritingSidebar);
        h.advance(brink_gpui_shell::workspace::SLIDE);
        h.capture(window);
        h.capture(window);
        let (anchor, manuscript) = h.read(|cx| {
            let s = studio.read(cx);
            (
                s.workspace.read(cx).writing_crumb_anchor(),
                s.manuscript.clone(),
            )
        });
        // Where the text starts in the section at the top of the view.
        let text_left = |h: &mut Harness| {
            h.read(|cx| {
                let m = manuscript.read(cx);
                let path = m.current_or_top_file().expect("a file");
                let editor = m.section_editor(&path).expect("mounted");
                let state = editor.read(cx);
                let at = state.visible_offset_range().expect("laid out").start;
                state.range_to_bounds(&(at..at)).map(|b| b.left())
            })
        };
        let before = anchor.get();
        assert_eq!(before, text_left(&mut h), "over the text, to begin with");
        h.dispatch(window, super::ToggleStructureColumn);
        // Halfway: the sidebar is between its two widths, not at either.
        h.advance(brink_gpui_shell::workspace::SLIDE / 2);
        let shot = scratch_dir("shot").join("structure-mid.png");
        h.screenshot(window, &shot);
        eprintln!("structure mid-slide screenshot: {}", shot.display());
        h.advance(brink_gpui_shell::workspace::SLIDE);
        h.capture(window);
        h.capture(window);
        let after = anchor.get();
        assert_ne!(after, before, "the column moved");
        assert_eq!(after, text_left(&mut h), "and the crumb with it");
    }

    /// The gutter's breakpoint column: a press there sets a breakpoint on
    /// that line, and another takes it away.
    #[test]
    fn a_press_in_the_gutter_toggles_a_breakpoint() {
        let mut h = Harness::new();
        let window = h.open(&outline_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeScript);
        h.capture(window);
        let (project, document) = h.read(|cx| {
            let s = studio.read(cx);
            (
                s.project.clone(),
                s.code.read(cx).active_document().cloned(),
            )
        });
        let editor = h.read(|cx| {
            document
                .expect("the entry is open")
                .read(cx)
                .editor()
                .clone()
        });
        // Line 7, "The lamp gutters.": the column's middle, the row's middle.
        let (x, y) = h.read(|cx| {
            let state = editor.read(cx);
            let row = f32::from(state.line_height().expect("laid out"));
            let at = state.range_to_bounds(&(0..0)).expect("laid out");
            (
                f32::from(state.input_bounds().left()) + 8.,
                f32::from(at.top()) + row * 6.5,
            )
        });
        let marks = |h: &mut Harness| h.read(|cx| project.read(cx).breakpoints_in("story.ink"));
        assert!(marks(&mut h).is_empty());
        h.hover(window, x, y);
        h.mouse_down(window, x, y);
        h.mouse_up(window, x, y);
        assert_eq!(
            marks(&mut h)
                .iter()
                .map(|(line, _)| *line)
                .collect::<Vec<_>>(),
            [7],
            "set on the line pressed"
        );
        // Over line 6's fold button, just left of the text: the ghost
        // button lights under the pointer.
        let (fx, fy) = h.read(|cx| {
            let state = editor.read(cx);
            let row = f32::from(state.line_height().expect("laid out"));
            let at = state.range_to_bounds(&(0..0)).expect("laid out");
            (f32::from(at.left()) - 19., f32::from(at.top()) + row * 5.5)
        });
        h.hover(window, fx, fy);
        let shot = scratch_dir("shot").join("gutter.png");
        h.screenshot(window, &shot);
        eprintln!("gutter screenshot: {}", shot.display());
        h.mouse_down(window, x, y);
        h.mouse_up(window, x, y);
        assert!(marks(&mut h).is_empty(), "and taken away again");
    }

    /// A knot's header line plays from there: its gutter cell starts a
    /// session at the knot, and sets no breakpoint.
    #[test]
    fn a_press_on_a_knots_gutter_plays_from_there() {
        let mut h = Harness::new();
        let window = h.open(&outline_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeScript);
        h.capture(window);
        let (project, player, editor) = h.read(|cx| {
            let s = studio.read(cx);
            let document = s.code.read(cx).active_document().cloned().expect("open");
            (
                s.project.clone(),
                s.player.clone(),
                document.read(cx).editor().clone(),
            )
        });
        // Line 6, "=== start ===", once the outline has marked it.
        let (x, y) = h.read(|cx| {
            let state = editor.read(cx);
            let row = f32::from(state.line_height().expect("laid out"));
            let at = state.range_to_bounds(&(0..0)).expect("laid out");
            (
                f32::from(state.input_bounds().left()) + 8.,
                f32::from(at.top()) + row * 5.5,
            )
        });
        let started = h.settle_until(PINS_WAIT, |h| {
            h.capture(window);
            h.hover(window, x, y);
            h.mouse_down(window, x, y);
            h.mouse_up(window, x, y);
            h.read(|cx| player.read(cx).started_at().is_some())
        });
        assert!(started, "the press started a session");
        assert_eq!(
            h.read(|cx| player.read(cx).started_at().map(str::to_owned))
                .as_deref(),
            Some("start")
        );
        assert!(
            h.read(|cx| project.read(cx).breakpoints_in("story.ink"))
                .is_empty(),
            "a header line plays, it does not take a breakpoint"
        );
    }

    /// The folder menu's operations: a new folder exists on disk and in
    /// the sidecar; a folder move takes every file in it and rewrites the
    /// `INCLUDE`s that pointed into it (#3656); and one undo puts the
    /// paths and the text back.
    #[test]
    fn a_folder_is_made_moved_with_its_includes_and_put_back() {
        let dir = scratch_dir("folders");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"story.ink\"\n")
            .expect("writing the config");
        let story = "INCLUDE acts/one.ink\nINCLUDE acts/two.ink\n-> one\n";
        std::fs::write(dir.join("story.ink"), story).expect("writing the story");
        std::fs::create_dir_all(dir.join("acts")).expect("the folder");
        std::fs::write(
            dir.join("acts/one.ink"),
            "INCLUDE two.ink\n=== one ===\nOne.\n-> two\n",
        )
        .expect("writing one");
        std::fs::write(dir.join("acts/two.ink"), "=== two ===\nTwo.\n-> END\n")
            .expect("writing two");
        let mut h = Harness::new();
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        let project = h.read(|cx| studio.read(cx).project.clone());
        let ready = h.settle_until(PINS_WAIT, |h| h.read(|cx| project.read(cx).has_analyzed()));
        assert!(ready, "the project never analyzed");

        let made = h.update(|cx| project.update(cx, |p, cx| p.create_folder("acts/drafts", cx)));
        assert!(made.is_ok(), "{made:?}");
        assert!(dir.join("acts/drafts").is_dir(), "made on disk");

        h.app_window(window, |window, cx| {
            crate::files::move_path(
                project.clone(),
                "acts".to_owned(),
                "parts".to_owned(),
                true,
                window,
                cx,
            );
        });
        let moved = h.settle_until(PINS_WAIT, |h| {
            h.read(|cx| {
                project
                    .read(cx)
                    .files()
                    .contains(&"parts/one.ink".to_owned())
            })
        });
        assert!(moved, "the folder never moved");
        let files = h.read(|cx| project.read(cx).files().to_vec());
        assert!(
            files.contains(&"parts/two.ink".to_owned())
                && !files.iter().any(|f| f.starts_with("acts/")),
            "{files:?}"
        );
        let written = std::fs::read_to_string(dir.join("story.ink")).expect("story on disk");
        assert_eq!(
            written, "INCLUDE parts/one.ink\nINCLUDE parts/two.ink\n-> one\n",
            "the includer is rewritten, and saved — it had no unsaved edits"
        );
        assert!(
            h.read(|cx| project.read(cx).binder_order().folders.clone())
                .contains(&"parts/drafts/".to_owned()),
            "the empty sub-folder came along"
        );

        let undone = h.update(|cx| project.update(cx, |p, cx| p.undo_file_op(cx)));
        assert!(undone.is_ok(), "{undone:?}");
        let files = h.read(|cx| project.read(cx).files().to_vec());
        assert!(
            files.contains(&"acts/one.ink".to_owned())
                && files.contains(&"acts/two.ink".to_owned())
                && !files.iter().any(|f| f.starts_with("parts/")),
            "one undo put the whole folder back: {files:?}"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("story.ink")).expect("story on disk"),
            story,
            "and the includes with it"
        );
    }

    /// A file move re-points what includes it. An includer with unsaved
    /// edits is rewritten but left unsaved: saving it would save the
    /// author's work for them.
    #[test]
    fn a_file_move_rewrites_what_includes_it() {
        let dir = scratch_dir("file-move");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"story.ink\"\n")
            .expect("writing the config");
        std::fs::write(dir.join("story.ink"), "INCLUDE two.ink\n-> two\n")
            .expect("writing the story");
        std::fs::write(dir.join("two.ink"), "=== two ===\nTwo.\n-> END\n").expect("writing two");
        let mut h = Harness::new();
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        let project = h.read(|cx| studio.read(cx).project.clone());
        let ready = h.settle_until(PINS_WAIT, |h| h.read(|cx| project.read(cx).has_analyzed()));
        assert!(ready, "the project never analyzed");
        // Unsaved work in the includer.
        h.update(|cx| {
            project.update(cx, |p, cx| {
                p.edit(
                    "story.ink",
                    "INCLUDE two.ink\n-> two\n// note\n".to_owned(),
                    None,
                    cx,
                );
            });
        });

        h.app_window(window, |window, cx| {
            crate::files::move_path(
                project.clone(),
                "two.ink".to_owned(),
                "chapters/two.ink".to_owned(),
                false,
                window,
                cx,
            );
        });
        let moved = h.settle_until(PINS_WAIT, |h| {
            h.read(|cx| {
                project
                    .read(cx)
                    .files()
                    .contains(&"chapters/two.ink".to_owned())
            })
        });
        assert!(moved, "the file never moved");
        assert_eq!(
            h.read(|cx| project
                .read(cx)
                .loaded_source("story.ink")
                .map(str::to_owned)),
            Some("INCLUDE chapters/two.ink\n-> two\n// note\n".to_owned())
        );
        assert!(
            h.read(|cx| project.read(cx).is_dirty("story.ink")),
            "still unsaved"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("story.ink")).expect("story on disk"),
            "INCLUDE two.ink\n-> two\n",
            "the author's unsaved work was not saved for them"
        );
        assert!(!dir.join("two.ink").exists(), "gone from its old path");
    }

    /// In Write, ⌘K works from inside the manuscript — the keys reach it
    /// past a section's editor — and going somewhere puts the
    /// manuscript's caret on the place, in whichever file it is.
    #[test]
    fn cmd_k_goes_to_a_label_in_write() {
        let dir = scratch_dir("goto-write");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"story.ink\"\n")
            .expect("writing the config");
        std::fs::write(
            dir.join("story.ink"),
            "INCLUDE harbour.ink\n-> start\n=== start ===\nThe lamp gutters.\n-> harbour\n",
        )
        .expect("writing the story");
        let harbour = "=== harbour ===\nThe boats.\n= night_watch\nSomebody keeps the lamp.\n- (oath) You promise.\n-> END\n";
        std::fs::write(dir.join("harbour.ink"), harbour).expect("writing harbour");
        let mut h = Harness::new();
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        let project = h.read(|cx| studio.read(cx).project.clone());
        let ready = h.settle_until(PINS_WAIT, |h| h.read(|cx| project.read(cx).has_analyzed()));
        assert!(ready, "the project never analyzed");
        h.dispatch(window, ModeWrite);
        // The caret in story.ink's section, so a section's editor has the
        // keys when ⌘K is pressed.
        let manuscript = h.read(|cx| studio.read(cx).manuscript.clone());
        h.update(|cx| {
            manuscript.update(cx, |m, cx| m.reveal_span("story.ink", 30..30, cx));
        });
        let placed = h.settle_until(PINS_WAIT, |h| {
            h.capture(window);
            h.read(|cx| manuscript.read(cx).caret().map(|(p, _)| p.to_owned()))
                .is_some_and(|p| p == "story.ink")
        });
        assert!(placed, "the caret never reached story.ink");

        h.press(window, "cmd-k");
        let picker = h
            .read(|cx| studio.read(cx).quick_open.as_ref().map(|(p, _)| p.clone()))
            .expect("cmd-k opened the go-to from inside the manuscript");
        h.type_text(window, "oath");
        let found = h.settle_until(PINS_WAIT, |h| {
            h.read(|cx| picker.read(cx).ranked_titles().first().cloned())
                .is_some_and(|t| t == "harbour.night_watch.oath")
        });
        assert!(found, "{:?}", h.read(|cx| picker.read(cx).ranked_titles()));
        h.press(window, "enter");
        let oath = harbour.find("oath").expect("the label");
        let arrived = h.settle_until(PINS_WAIT, |h| {
            h.capture(window);
            h.read(|cx| manuscript.read(cx).caret().map(|(p, o)| (p.to_owned(), o)))
                .is_some_and(|(p, o)| p == "harbour.ink" && (oath..=oath + 4).contains(&o))
        });
        assert!(
            arrived,
            "the manuscript caret is at {:?}",
            h.read(|cx| manuscript.read(cx).caret().map(|(p, o)| (p.to_owned(), o)))
        );
        assert!(
            h.read(|cx| studio.read(cx).quick_open.is_none()),
            "and it closed"
        );
        assert_eq!(
            h.read(|cx| studio.read(cx).workspace.read(cx).editor_view(cx)),
            EditorView::Write,
            "still in Write"
        );
    }

    /// ⌘K opens from a fresh Write window, before anything has been
    /// clicked — and again after Escape, which hands the keys back.
    #[test]
    fn cmd_k_opens_in_write_with_nothing_clicked_and_again_after_escape() {
        let mut h = Harness::new();
        let window = h.open(&outline_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        h.capture(window);
        let open = |h: &mut Harness| h.read(|cx| studio.read(cx).quick_open.is_some());
        h.press(window, "cmd-k");
        assert!(open(&mut h), "cmd-k did nothing in a fresh Write window");
        h.press(window, "escape");
        assert!(!open(&mut h), "escape closes it");
        h.press(window, "cmd-k");
        assert!(open(&mut h), "and cmd-k opens it again");
    }

    /// The go-to as drawn — direction B — for a look against the design.
    #[test]
    fn the_go_to_picture() {
        let dir = scratch_dir("goto-picture");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"story.ink\"\n")
            .expect("writing the config");
        std::fs::create_dir_all(dir.join("chapters")).expect("chapters");
        std::fs::create_dir_all(dir.join("side")).expect("side");
        std::fs::write(
            dir.join("story.ink"),
            "INCLUDE chapters/harbour.ink\nINCLUDE chapters/coast.ink\nINCLUDE side/watchers.ink\n-> harbour\n",
        )
        .expect("story");
        std::fs::write(
            dir.join("chapters/harbour.ink"),
            "=== harbour ===\nThe boats knock against the pier.\n* [Walk to the end] -> harbour.night_watch\n\n= night_watch\nSomebody has to keep the lamp.\n- (oath) You promise the old keeper.\n-> watchtower\n\n= flood\n- (water_rising) The sea comes in.\n-> END\n",
        )
        .expect("harbour");
        std::fs::write(
            dir.join("chapters/coast.ink"),
            "=== watchtower ===\nThe stairs turn and turn.\n= keep_watch\n- (watched) Nothing moves.\n-> END\n",
        )
        .expect("coast");
        std::fs::write(
            dir.join("side/watchers.ink"),
            "=== the_watchers ===\nThey wait.\n-> END\n",
        )
        .expect("watchers");
        let mut h = Harness::new();
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        let project = h.read(|cx| studio.read(cx).project.clone());
        let ready = h.settle_until(PINS_WAIT, |h| h.read(|cx| project.read(cx).has_analyzed()));
        assert!(ready, "the project never analyzed");
        h.dispatch(window, ModeScript);
        h.press(window, "cmd-k");
        h.type_text(window, "wat");
        let picker = h
            .read(|cx| studio.read(cx).quick_open.as_ref().map(|(p, _)| p.clone()))
            .expect("open");
        let labels = h.settle_until(PINS_WAIT, |h| {
            h.read(|cx| {
                picker
                    .read(cx)
                    .ranked_titles()
                    .iter()
                    .any(|t| t.ends_with(".watched"))
            })
        });
        assert!(labels, "the places never arrived");
        let shot = scratch_dir("shot").join("go-to.png");
        h.screenshot(window, &shot);
        eprintln!("go-to screenshot: {}", shot.display());

        // And over Write's manuscript.
        h.press(window, "escape");
        h.dispatch(window, ModeWrite);
        h.capture(window);
        h.press(window, "cmd-k");
        h.type_text(window, "wat");
        let picker = h
            .read(|cx| studio.read(cx).quick_open.as_ref().map(|(p, _)| p.clone()))
            .expect("open in Write");
        let labels = h.settle_until(PINS_WAIT, |h| {
            h.read(|cx| {
                picker
                    .read(cx)
                    .ranked_titles()
                    .iter()
                    .any(|t| t.ends_with(".watched"))
            })
        });
        assert!(labels, "the places never arrived in Write");
        let shot = scratch_dir("shot").join("go-to-write.png");
        h.screenshot(window, &shot);
        eprintln!("go-to write screenshot: {}", shot.display());
    }

    /// ⌘K finds a label by its own name, ranks it first, and Enter goes
    /// to its declaration — the go-to's whole job, through the keys.
    #[test]
    fn cmd_k_finds_a_label_and_goes_there() {
        let dir = scratch_dir("goto");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"story.ink\"\n")
            .expect("writing the config");
        let story = "-> harbour\n=== harbour ===\nThe boats.\n= night_watch\nSomebody keeps the lamp.\n- (oath) You promise.\n-> END\n";
        std::fs::write(dir.join("story.ink"), story).expect("writing the story");
        let mut h = Harness::new();
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        let project = h.read(|cx| studio.read(cx).project.clone());
        let ready = h.settle_until(PINS_WAIT, |h| h.read(|cx| project.read(cx).has_analyzed()));
        assert!(ready, "the project never analyzed");
        h.dispatch(window, ModeScript);

        h.press(window, "cmd-k");
        let picker = h
            .read(|cx| studio.read(cx).quick_open.as_ref().map(|(p, _)| p.clone()))
            .expect("cmd-k opened the go-to");
        h.type_text(window, "oath");
        let found = h.settle_until(PINS_WAIT, |h| {
            h.read(|cx| picker.read(cx).ranked_titles().first().cloned())
                .is_some_and(|t| t == "harbour.night_watch.oath")
        });
        assert!(found, "{:?}", h.read(|cx| picker.read(cx).ranked_titles()));

        h.press(window, "enter");
        h.settle();
        assert!(
            h.read(|cx| studio.read(cx).quick_open.is_none()),
            "going closes it"
        );
        let caret = h.read(|cx| {
            let s = studio.read(cx);
            let doc = s.code.read(cx).active_document().cloned()?;
            let state = doc.read(cx).editor().read(cx);
            Some((doc.read(cx).site().path.to_string(), state.selected_range()))
        });
        let oath = story.find("oath").expect("the label");
        assert_eq!(
            caret,
            Some(("story.ink".to_owned(), oath..oath + 4)),
            "the label's name, revealed"
        );
    }

    /// The symbol menu's moves, run the way a click on one runs them:
    /// a reorder, a stitch moved into another knot, a knot demoted into a
    /// chosen one. Each one's text is what the move says.
    #[test]
    fn the_symbol_menus_moves_reshape_the_file() {
        let mut h = Harness::new();
        let window = h.open(&outline_project());
        let studio = h.studio(window).expect("open");
        let project = h.read(|cx| studio.read(cx).project.clone());
        let ready = h.settle_until(PINS_WAIT, |h| h.read(|cx| project.read(cx).has_analyzed()));
        assert!(ready, "the project never analyzed");
        let source = |h: &mut Harness| {
            h.read(|cx| {
                project
                    .read(cx)
                    .loaded_source("story.ink")
                    .unwrap_or_default()
                    .to_owned()
            })
        };
        let run = |h: &mut Harness, event: crate::binder::BinderEvent| {
            h.app_window(window, |window, cx| {
                studio.update(cx, |studio, cx| studio.on_outline(&event, window, cx));
            });
        };
        let moved = |h: &mut Harness, check: &dyn Fn(&str) -> bool| {
            h.settle_until(PINS_WAIT, |h| check(&source(h)))
        };

        // `market` up above `start`.
        run(
            &mut h,
            crate::binder::BinderEvent::Reorder {
                path: "story.ink".to_owned(),
                knot: "market".to_owned(),
                stitch: None,
                up: true,
            },
        );
        assert!(
            moved(&mut h, &|s| s.find("=== market").unwrap_or(usize::MAX)
                < s.find("=== start").unwrap_or(0)),
            "market moved up:\n{}",
            source(&mut h)
        );

        // `start.second` into `market`, its divert following it.
        run(
            &mut h,
            crate::binder::BinderEvent::MoveStitch {
                path: "story.ink".to_owned(),
                knot: "start".to_owned(),
                stitch: "second".to_owned(),
                dest: "market".to_owned(),
            },
        );
        assert!(
            moved(&mut h, &|s| s.contains("-> market.second")),
            "second moved into market:\n{}",
            source(&mut h)
        );

        // `start` — stitchless now — demoted into `market`.
        run(
            &mut h,
            crate::binder::BinderEvent::Demote {
                path: "story.ink".to_owned(),
                knot: "start".to_owned(),
                into: Some("market".to_owned()),
            },
        );
        assert!(
            moved(&mut h, &|s| !s.contains("=== start")
                && s.contains("= start")),
            "start demoted into market:\n{}",
            source(&mut h)
        );
    }

    /// The Problems menu's wider scopes: everything in a file is one
    /// comment at its top; a project-wide allow is a `[lints]` key.
    #[test]
    fn the_problems_menus_wider_suppressions_write_where_they_say() {
        use crate::problems::Scope;
        let mut h = Harness::new();
        let window = h.open(&outline_project());
        let studio = h.studio(window).expect("open");
        let project = h.read(|cx| studio.read(cx).project.clone());
        let source = |h: &mut Harness, path: &str| {
            h.read(|cx| {
                project
                    .read(cx)
                    .loaded_source(path)
                    .unwrap_or_default()
                    .to_owned()
            })
        };
        let suppress = |h: &mut Harness, scope: Scope, code: &str| {
            h.app_window(window, |window, cx| {
                studio.update(cx, |studio, cx| {
                    studio.suppress("story.ink", scope, code, window, cx);
                });
            });
            h.settle();
        };

        suppress(&mut h, Scope::AllInFile, "E001");
        assert!(
            source(&mut h, "story.ink").starts_with("// brink-disable-file-all\n"),
            "{}",
            source(&mut h, "story.ink")
        );

        suppress(&mut h, Scope::Project, "E027");
        let config = source(&mut h, "brink.toml");
        assert!(
            config.contains("[lints]") && config.contains("E027 = \"allow\""),
            "{config}"
        );
    }

    /// Break on write, from the menus' action: the watched global pauses
    /// Play at its write, as a breakpoint would.
    #[test]
    fn a_watched_global_pauses_play_at_its_write() {
        let dir = scratch_dir("watch");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"story.ink\"\n")
            .expect("writing the config");
        std::fs::write(
            dir.join("story.ink"),
            "VAR gold = 0\n-> shore\n=== shore ===\nThe tide was out.\n~ gold = 5\nThe lamp was lit.\n-> END\n",
        )
        .expect("writing the story");
        let mut h = Harness::new();
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        let (project, player) = h.read(|cx| {
            let s = studio.read(cx);
            (s.project.clone(), s.player.clone())
        });
        let ready = h.settle_until(PINS_WAIT, |h| h.read(|cx| project.read(cx).has_analyzed()));
        assert!(ready, "the project never analyzed");

        h.dispatch(
            window,
            crate::editor_menu::ToggleWatch {
                name: "gold".to_owned(),
            },
        );
        assert!(h.read(|cx| project.read(cx).is_watched("gold")));

        h.dispatch(window, super::Play);
        let paused = h.settle_until(PINS_WAIT, |h| h.read(|cx| player.read(cx).is_paused()));
        assert!(paused, "Play ran past the write to gold");
    }

    /// A right-click in the editor opens our menu without taking the
    /// window down. The kit asks for the menu while it still holds the
    /// editor, and the first version read and focused that same editor
    /// there — a double lease, and a crash on every right-click.
    #[test]
    fn a_right_click_in_the_editor_does_not_crash() {
        let mut h = Harness::new();
        let window = h.open(&outline_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeScript);
        h.capture(window);
        let editor = h.read(|cx| {
            let s = studio.read(cx);
            let document = s.code.read(cx).active_document().cloned().expect("open");
            document.read(cx).editor().clone()
        });
        // Line 7, "The lamp gutters.", a little way in.
        let (x, y) = h.read(|cx| {
            let state = editor.read(cx);
            let row = f32::from(state.line_height().expect("laid out"));
            let at = state.range_to_bounds(&(0..0)).expect("laid out");
            (f32::from(at.left()) + 40., f32::from(at.top()) + row * 6.5)
        });
        h.right_click(window, x, y);
        h.settle();
        h.capture(window);
        // And again on a header line, which takes the symbol menu's road.
        let header_y = h.read(|cx| {
            let state = editor.read(cx);
            let row = f32::from(state.line_height().expect("laid out"));
            let at = state.range_to_bounds(&(0..0)).expect("laid out");
            f32::from(at.top()) + row * 5.5
        });
        h.right_click(window, x, header_y);
        h.settle();
        h.capture(window);
    }

    /// The crash (2026-10-08): typing newlines into prose full of
    /// em-dashes while the prose checker answers for older text. Every
    /// newline moves the offsets after it; a stale lint inside a dash used
    /// to be sliced and take the window down.
    #[test]
    fn typing_newlines_while_prose_is_checked_does_not_crash() {
        let dir = scratch_dir("newlines");
        std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"story.ink\"\n")
            .expect("writing the config");
        let line = "The tide\u{2014}out\u{2014}was teh lowest\u{2014}in yeers.\n";
        let story = format!("-> shore\n=== shore ===\n{}-> END\n", line.repeat(12));
        std::fs::write(dir.join("story.ink"), &story).expect("writing the story");
        let mut h = Harness::new();
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeScript);
        h.capture(window);
        let editor = h.read(|cx| {
            let s = studio.read(cx);
            let document = s.code.read(cx).active_document().cloned().expect("open");
            document.read(cx).editor().clone()
        });
        // The caret just after `=== shore ===`, then newline after newline,
        // each one before the last check has answered.
        h.app_window(window, |window, cx| {
            editor.update(cx, |state, cx| {
                state.focus(window, cx);
                state.set_cursor_position(gpui_component::input::Position::new(2, 0), window, cx);
            });
        });
        for _ in 0..40 {
            h.press(window, "enter");
            h.advance(std::time::Duration::from_millis(7));
        }
        let settled = h.settle_until(PINS_WAIT, |h| {
            h.capture(window);
            h.read(|cx| editor.read(cx).value().matches('\n').count())
                >= story.matches('\n').count() + 40
        });
        assert!(settled, "the newlines never all landed");
        // A few more rounds of analysis and prose, against the final text.
        h.advance(std::time::Duration::from_millis(500));
        h.capture(window);
    }

    /// An external's argument offers the values the host manifest named
    /// in `brink.toml` gives its type: `(` opens the menu on them, typing
    /// narrows it, and picking one writes its literal, not its label.
    #[test]
    fn an_argument_offers_the_host_manifests_values() {
        let dir = scratch_dir("argument-values");
        std::fs::write(
            dir.join("brink.toml"),
            "[project]\nentry = \"story.ink\"\n\n[host]\nmanifest = \"host.json\"\n",
        )
        .expect("config");
        std::fs::write(
            dir.join("host.json"),
            r#"{
  "externals": [{ "name": "set_switch", "params": [{ "name": "id", "ty": "switch_id" }] }],
  "types": [{
    "name": "switch_id", "base": "int",
    "values": { "source": "static", "items": [
      { "value": "5", "label": "HarborGate", "detail": "Switch #5" },
      { "value": "9", "label": "Vault" }
    ] }
  }]
}"#,
        )
        .expect("manifest");
        std::fs::write(
            dir.join("story.ink"),
            "EXTERNAL set_switch(id)\n-> start\n=== start ===\n~ set_switch\n-> END\n",
        )
        .expect("story");
        let mut h = Harness::new();
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        let project = h.read(|cx| studio.read(cx).project.clone());
        let ready = h.settle_until(PINS_WAIT, |h| h.read(|cx| project.read(cx).has_analyzed()));
        assert!(ready, "the project never analyzed");
        h.dispatch(window, ModeScript);
        h.capture(window);
        let editor = h.read(|cx| {
            let s = studio.read(cx);
            let document = s.code.read(cx).active_document().cloned().expect("open");
            document.read(cx).editor().clone()
        });
        // The caret at the end of `~ set_switch`.
        h.app_window(window, |window, cx| {
            editor.update(cx, |state, cx| {
                state.focus(window, cx);
                state.set_cursor_position(gpui_component::input::Position::new(3, 12), window, cx);
            });
        });
        let menu = |h: &mut Harness| {
            h.read(|cx| {
                let state = editor.read(cx).completion_menu_state();
                state.open.then(|| {
                    state
                        .items
                        .iter()
                        .map(|i| i.label.clone())
                        .collect::<Vec<_>>()
                })
            })
        };
        h.type_text(window, "(");
        let opened = h.settle_until(PINS_WAIT, |h| {
            h.capture(window);
            menu(h).is_some()
        });
        assert!(opened, "`(` never opened the menu");
        assert_eq!(
            menu(&mut h),
            Some(vec!["HarborGate".to_owned(), "Vault".to_owned()]),
            "the values alone, labelled"
        );
        let shot = scratch_dir("shot").join("argument-values.png");
        h.screenshot(window, &shot);
        eprintln!("argument values screenshot: {}", shot.display());

        h.type_text(window, "Va");
        let narrowed = h.settle_until(PINS_WAIT, |h| {
            h.capture(window);
            menu(h).is_some_and(|items| items.first().is_some_and(|l| l == "Vault"))
        });
        assert!(narrowed, "typing narrows to `Vault`: {:?}", menu(&mut h));
        h.press(window, "enter");
        // The kit closes the `(` as it is typed (gpui-kit 0.11's
        // auto-closing pairs), so the literal lands inside `()`.
        let written = h.settle_until(PINS_WAIT, |h| {
            h.capture(window);
            h.read(|cx| editor.read(cx).value().contains("~ set_switch(9)\n-> END"))
        });
        assert!(
            written,
            "the literal replaces what was typed: {:?}",
            h.read(|cx| editor.read(cx).value().to_string())
        );
    }

    /// `cmd-/` comments the selected lines with `//` and uncomments them
    /// again, through the key the palette's Line: Toggle Comment shows.
    #[test]
    fn cmd_slash_toggles_comments_on_the_selected_lines() {
        let dir = scratch_dir("toggle-comment");
        let story = "-> start\n=== start ===\nHello\n  * Pick\n~ x = 1\n-> END\n";
        std::fs::write(dir.join("story.ink"), story).expect("story");
        let mut h = Harness::new();
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeScript);
        h.capture(window);
        let editor = h.read(|cx| {
            let s = studio.read(cx);
            let document = s.code.read(cx).active_document().cloned().expect("open");
            document.read(cx).editor().clone()
        });
        let text = |h: &mut Harness| h.read(|cx| editor.read(cx).value().to_string());
        // `Hello` through `~ x = 1`.
        let from = story.find("Hello").expect("Hello");
        let to = story.find("-> END").expect("END");
        h.app_window(window, |window, cx| {
            editor.update(cx, |state, cx| {
                state.focus(window, cx);
                state.set_selected_range(from..to, cx);
            });
        });
        h.press(window, "cmd-/");
        assert_eq!(
            text(&mut h),
            "-> start\n=== start ===\n// Hello\n//   * Pick\n// ~ x = 1\n-> END\n"
        );
        h.press(window, "cmd-/");
        assert_eq!(text(&mut h), story, "toggled back");
    }

    /// Brackets and quotes close as they are typed in code and not in prose
    /// (decision log 2026-11-28): only `{` closes in prose, and `[` in a
    /// choice's text until it has one. The setting widens or turns it off,
    /// live, in an editor already open.
    #[test]
    fn brackets_and_quotes_close_in_code_and_not_in_prose() {
        use brink_gpui_shell::settings::AutoClose;
        use gpui_component::input::Position;
        let dir = scratch_dir("auto-close");
        std::fs::write(
            dir.join("story.ink"),
            "-> start\n=== start ===\nHello\n* Pick\n~ x = 1\n-> END\n",
        )
        .expect("story");
        let mut h = Harness::new();
        let window = h.open(&dir);
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeScript);
        h.capture(window);
        let editor = h.read(|cx| {
            let s = studio.read(cx);
            let document = s.code.read(cx).active_document().cloned().expect("open");
            document.read(cx).editor().clone()
        });
        let line = |h: &mut Harness, row: u32| {
            h.read(|cx| {
                editor
                    .read(cx)
                    .value()
                    .lines()
                    .nth(row as usize)
                    .unwrap_or_default()
                    .to_owned()
            })
        };
        let type_at = |h: &mut Harness, row: u32, text: &str| {
            let column = u32::try_from(line(h, row).len()).expect("short line");
            h.app_window(window, |window, cx| {
                editor.update(cx, |state, cx| {
                    state.focus(window, cx);
                    state.set_cursor_position(Position::new(row, column), window, cx);
                });
            });
            h.type_text(window, text);
            h.capture(window);
            line(h, row)
        };

        // Prose: a quote and a parenthesis are just characters; `{` opens
        // inline logic, and a quote inside it is code again.
        assert_eq!(type_at(&mut h, 2, " \"Hi (x"), "Hello \"Hi (x");
        assert_eq!(type_at(&mut h, 2, " {"), "Hello \"Hi (x {}");
        // Choice text: `[` closes once, `]` steps over it, and a second
        // `[` is a character.
        assert_eq!(type_at(&mut h, 3, "["), "* Pick[]");
        h.app_window(window, |window, cx| {
            editor.update(cx, |state, cx| {
                state.set_cursor_position(Position::new(3, 7), window, cx);
            });
        });
        h.type_text(window, ".]");
        assert_eq!(line(&mut h, 3), "* Pick[.]");
        assert_eq!(type_at(&mut h, 3, " ["), "* Pick[.] [");
        // Code: everything closes.
        assert_eq!(type_at(&mut h, 4, " + f("), "~ x = 1 + f()");

        // Everywhere: prose pairs too, in the editor already open.
        h.update(|cx| settings::update(cx, |s| s.auto_close = AutoClose::Everywhere));
        assert_eq!(type_at(&mut h, 2, " ("), "Hello \"Hi (x {} ()");
        // Off: nothing closes, code included.
        h.update(|cx| settings::update(cx, |s| s.auto_close = AutoClose::Off));
        assert_eq!(type_at(&mut h, 4, " {"), "~ x = 1 + f() {");

        // The choice, as Settings ▸ Editor shows it (for a reviewer's eye).
        h.update(|cx| settings::update(cx, |s| s.auto_close = AutoClose::InCode));
        h.app_window(window, |window, cx| {
            let workspace = studio.read(cx).workspace.clone();
            workspace.update(cx, |w, cx| w.open_settings(Some("editor"), window, cx));
        });
        let shot = scratch_dir("shot").join("settings-auto-close.png");
        h.screenshot(window, &shot);
        eprintln!("auto-close setting: {}", shot.display());
    }

    /// A project whose one external takes a host-manifest type with two
    /// labelled values, called once with `9` (`Vault`).
    fn value_chip_project(what: &str) -> std::path::PathBuf {
        let dir = scratch_dir(what);
        std::fs::write(
            dir.join("brink.toml"),
            "[project]\nentry = \"story.ink\"\n\n[host]\nmanifest = \"host.json\"\n",
        )
        .expect("config");
        std::fs::write(
            dir.join("host.json"),
            r#"{
  "externals": [{ "name": "set_switch", "params": [{ "name": "id", "ty": "switch_id" }] }],
  "types": [{
    "name": "switch_id", "base": "int",
    "values": { "source": "static", "items": [
      { "value": "5", "label": "HarborGate", "detail": "The harbour gate, east pier — opens at dawn" },
      { "value": "9", "label": "Vault" }
    ] }
  }]
}"#,
        )
        .expect("manifest");
        std::fs::write(
            dir.join("story.ink"),
            "EXTERNAL set_switch(id)\n-> start\n=== start ===\n~ set_switch(9)\n-> END\n",
        )
        .expect("story");
        dir
    }

    /// A literal argument the host manifest labels carries a value chip;
    /// clicking it opens every value for that argument, and picking one
    /// replaces the literal (#3645, the value-list half).
    #[test]
    fn a_value_chip_opens_the_arguments_values() {
        let mut h = Harness::new();
        let window = h.open(&value_chip_project("value-chip"));
        let studio = h.studio(window).expect("open");
        let project = h.read(|cx| studio.read(cx).project.clone());
        let ready = h.settle_until(PINS_WAIT, |h| h.read(|cx| project.read(cx).has_analyzed()));
        assert!(ready, "the project never analyzed");
        h.dispatch(window, ModeScript);
        h.capture(window);
        let editor = h.read(|cx| {
            let s = studio.read(cx);
            let document = s.code.read(cx).active_document().cloned().expect("open");
            document.read(cx).editor().clone()
        });
        pick_through_the_value_chip(&mut h, window, &project, &editor, "value-chip");
    }

    /// The same chip in Write's manuscript.
    #[test]
    fn a_value_chip_works_in_the_manuscript() {
        let mut h = Harness::new();
        let window = h.open(&value_chip_project("value-chip-write"));
        let studio = h.studio(window).expect("open");
        let (project, manuscript) = h.read(|cx| {
            (
                studio.read(cx).project.clone(),
                studio.read(cx).manuscript.clone(),
            )
        });
        let ready = h.settle_until(PINS_WAIT, |h| h.read(|cx| project.read(cx).has_analyzed()));
        assert!(ready, "the project never analyzed");
        h.dispatch(window, ModeWrite);
        let mounted = h.settle_until(PINS_WAIT, |h| {
            h.capture(window);
            h.read(|cx| manuscript.read(cx).editor_for_test("story.ink").is_some())
        });
        assert!(mounted, "the manuscript never mounted the file");
        let editor = h
            .read(|cx| manuscript.read(cx).editor_for_test("story.ink"))
            .expect("mounted");
        pick_through_the_value_chip(&mut h, window, &project, &editor, "value-chip-write");
    }

    /// Find the chip as what the inlays add to the frame, click it, and pick
    /// the first value.
    fn pick_through_the_value_chip(
        h: &mut Harness,
        window: gpui::AnyWindowHandle,
        project: &gpui::Entity<crate::project::Project>,
        editor: &gpui::Entity<gpui_component::input::EditorState>,
        name: &str,
    ) {
        // The frame without inlays, then with them: the chip is what changed.
        h.update(|cx| editor.update(cx, |state, cx| state.set_inlays(Vec::new(), cx)));
        let bare = h.capture(window);
        h.update(|cx| {
            crate::document::request_inlays(project, "story.ink", editor, false, cx);
        });
        let mut chip = None;
        let found = h.settle_until(PINS_WAIT, |h| {
            let now = h.capture(window);
            let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
            for (x, y, p) in now.enumerate_pixels() {
                if bare.get_pixel(x, y) != p {
                    (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                }
            }
            if x0 <= x1 {
                chip = Some((x0, y0, x1, y1));
            }
            chip.is_some()
        });
        assert!(found, "no chip was drawn");
        let (x0, y0, x1, y1) = chip.expect("found above");
        let shot = scratch_dir("shot").join(format!("{name}.png"));
        h.screenshot(window, &shot);
        eprintln!("value chip screenshot: {}", shot.display());

        // The capture is 2x; a click is in window points.
        #[expect(clippy::cast_precision_loss, reason = "screen pixels")]
        let (x, y) = ((x0 + x1) as f32 / 4. + 4., (y0 + y1) as f32 / 4.);
        let caret_before = h.read(|cx| editor.read(cx).cursor());
        // A real click: press, a hair of movement, release. Nothing between
        // the press and the release may drag the caret off the literal.
        h.mouse_down(window, x, y);
        h.drag(window, x + 3., y);
        h.mouse_up(window, x + 3., y);
        let menu = |h: &mut Harness| {
            h.read(|cx| {
                let state = editor.read(cx).completion_menu_state();
                state.open.then(|| {
                    state
                        .items
                        .iter()
                        .map(|i| i.label.clone())
                        .collect::<Vec<_>>()
                })
            })
        };
        let opened = h.settle_until(PINS_WAIT, |h| {
            h.capture(window);
            menu(h).is_some()
        });
        assert!(opened, "clicking the chip never opened the values");
        assert_eq!(
            menu(h),
            Some(vec!["HarborGate".to_owned(), "Vault".to_owned()]),
            "every value, not just those matching the literal"
        );
        assert_eq!(
            h.read(|cx| editor.read(cx).cursor()),
            caret_before,
            "the chip opens its menu without moving the caret"
        );
        // The menu hangs from the literal's start, and stays there frame to
        // frame: the click must not leave it to follow anything else.
        let (anchor, literal) = h.read(|cx| {
            let state = editor.read(cx);
            let text = state.value().to_string();
            let at = text.find("set_switch(9").expect("the call") + "set_switch(".len();
            (state.completion_menu_state().anchor, at)
        });
        assert_eq!(anchor, Some(literal), "anchored at the literal");
        let selected = h.read(|cx| editor.read(cx).completion_menu_state().selected);
        assert_eq!(selected, Some(1), "it opens on the value written, `Vault`");
        let shot = scratch_dir("shot").join(format!("{name}-open.png"));
        h.screenshot(window, &shot);
        eprintln!("value chip menu screenshot: {}", shot.display());

        h.press(window, "up");
        h.press(window, "enter");
        let written = h.settle_until(PINS_WAIT, |h| {
            h.capture(window);
            h.read(|cx| editor.read(cx).value().contains("~ set_switch(5)\n"))
        });
        assert!(
            written,
            "the pick replaces the literal: {:?}",
            h.read(|cx| editor.read(cx).value().to_string())
        );
    }

    /// The editor menu's Fold and Unfold reach the editor they were asked
    /// from, as the gutter's chevron does.
    #[test]
    fn the_editor_menus_fold_folds_the_knot() {
        let mut h = Harness::new();
        let window = h.open(&outline_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeScript);
        h.capture(window);
        let editor = h.read(|cx| {
            let s = studio.read(cx);
            let document = s.code.read(cx).active_document().cloned().expect("open");
            document.read(cx).editor().clone()
        });
        // Line 6 (0-based 5), "=== start ===", once its fold is known.
        let foldable = h.settle_until(PINS_WAIT, |h| {
            h.capture(window);
            h.read(|cx| crate::editor_menu::fold_at(editor.read(cx), 5).is_some())
        });
        assert!(foldable, "the knot's fold never arrived");
        h.app_window(window, |window, cx| {
            editor.update(cx, |state, cx| state.focus(window, cx));
        });
        h.dispatch(window, crate::editor_menu::ToggleFold { line: 5 });
        h.settle();
        assert_eq!(
            h.read(|cx| crate::editor_menu::fold_at(editor.read(cx), 5)),
            Some(true)
        );
        h.dispatch(window, crate::editor_menu::ToggleFold { line: 5 });
        h.settle();
        assert_eq!(
            h.read(|cx| crate::editor_menu::fold_at(editor.read(cx), 5)),
            Some(false)
        );
    }

    /// The fold button folds: a press on line 6's chevron folds the knot.
    #[test]
    fn a_press_on_the_fold_button_folds() {
        let mut h = Harness::new();
        let window = h.open(&outline_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeScript);
        h.capture(window);
        let editor = h.read(|cx| {
            let s = studio.read(cx);
            let document = s.code.read(cx).active_document().cloned().expect("open");
            document.read(cx).editor().clone()
        });
        let (x, y) = h.read(|cx| {
            let state = editor.read(cx);
            let row = f32::from(state.line_height().expect("laid out"));
            let at = state.range_to_bounds(&(0..0)).expect("laid out");
            (f32::from(at.left()) - 19., f32::from(at.top()) + row * 5.5)
        });
        let folded = h.settle_until(PINS_WAIT, |h| {
            h.capture(window);
            h.hover(window, x, y);
            h.capture(window);
            h.mouse_down(window, x, y);
            h.mouse_up(window, x, y);
            h.capture(window);
            // Line 14, "=== market ===", moves up once the knot above it
            // is folded away.
            h.read(|cx| editor.read(cx).display_map().buffer_line_to_display_row(13) < 13)
        });
        assert!(folded, "the knot folded");
        // All of it: lines 7–12 hidden, through its last, "-> DONE" — the
        // knot's header stays (row 5), the blank after it is row 6, and
        // the next knot comes straight after.
        assert_eq!(
            h.read(|cx| editor.read(cx).display_map().buffer_line_to_display_row(13)),
            7,
            "the fold hides the knot through its last line"
        );
    }

    /// Write's sections fold too, and a folded section shrinks to the rows
    /// it still shows, so no gap is left where the folded text was.
    #[test]
    fn a_section_folds_and_shrinks_to_fit() {
        let mut h = Harness::new();
        let window = h.open(&outline_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        h.capture(window);
        let manuscript = h.read(|cx| studio.read(cx).manuscript.clone());
        let editor = h
            .read(|cx| manuscript.read(cx).section_editor("story.ink"))
            .expect("mounted");
        let height = |h: &mut Harness| {
            h.read(|cx| {
                let state = editor.read(cx);
                f32::from(state.input_bounds().size.height)
            })
        };
        let before = height(&mut h);
        let (x, y) = h.read(|cx| {
            let state = editor.read(cx);
            let row = f32::from(state.line_height().expect("laid out"));
            let at = state.range_to_bounds(&(0..0)).expect("laid out");
            (f32::from(at.left()) - 19., f32::from(at.top()) + row * 5.5)
        });
        let folded = h.settle_until(PINS_WAIT, |h| {
            h.capture(window);
            h.hover(window, x, y);
            h.capture(window);
            h.mouse_down(window, x, y);
            h.mouse_up(window, x, y);
            h.capture(window);
            h.read(|cx| editor.read(cx).display_map().buffer_line_to_display_row(13) < 13)
        });
        assert!(folded, "the knot folded");
        h.capture(window);
        h.capture(window);
        let after = height(&mut h);
        assert!(after < before, "the section shrank: {before} -> {after}");
        let shown = h.read(|cx| editor.read(cx).display_map().display_row_count());
        let row = h.read(|cx| f32::from(editor.read(cx).line_height().expect("laid out")));
        // The last section carries its scroll-past-the-end rows.
        let trailing = 8.;
        assert!(
            (after - (shown as f32 + trailing) * row).abs() < 1.,
            "sized to the rows it shows: {after} for {shown} rows"
        );
    }

    /// The picture: the sidebar open, the caret in a stitch.
    #[test]
    fn the_writing_sidebar_picture() {
        let mut h = Harness::new();
        let window = h.open(&outline_project());
        let studio = h.studio(window).expect("open");
        h.dispatch(window, ModeWrite);
        h.dispatch(window, super::ToggleWritingSidebar);
        h.dispatch(window, super::ToggleStructureColumn);
        let second = OUTLINE_STORY.find("= second").expect("the stitch") + 2;
        h.update(|cx| {
            let write = studio.read(cx).write.clone();
            write.update(cx, |w, cx| w.reveal_at("story.ink", second, cx));
        });
        h.settle_until(std::time::Duration::from_secs(10), |h| {
            h.read(|cx| studio.read(cx).write.read(cx).crumb(cx))
                .is_some()
        });
        let shot = scratch_dir("shot").join("sidebar.png");
        h.screenshot(window, &shot);
        eprintln!("sidebar screenshot: {}", shot.display());
    }

    /// The picture: Write mode with Read on, for checking by eye.
    #[test]
    fn the_read_view_picture() {
        let mut h = Harness::new();
        let window = h.open(&scratch_project(FIXTURE));
        h.dispatch(window, super::ToggleReadView);
        let shot = scratch_dir("shot").join("read.png");
        h.screenshot(window, &shot);
        eprintln!("read screenshot: {}", shot.display());
    }

    /// The picture: the title bar's two-mode switch, for checking by eye.
    #[test]
    fn the_title_bar_shows_the_two_mode_switch() {
        let mut h = Harness::new();
        let window = h.open(&scratch_project(FIXTURE));
        h.dispatch(window, ModeWrite);
        let shot = scratch_dir("shot").join("modes.png");
        h.screenshot(window, &shot);
        eprintln!("modes screenshot: {}", shot.display());
    }
}
