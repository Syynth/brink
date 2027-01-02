//! One open file: its editor, its highlighter, its providers.
//!
//! **A document owns its own path.** The spike routed everything through a
//! shared `ActiveKey` (`Rc<RefCell<String>>`) that the single editor and
//! every provider read at call time; tabs were then impossible without
//! coordinating four readers. Here each `Document` constructs providers
//! against *itself*, so a second tab is a second entity and nothing has to
//! agree about which file is current.
//!
//! Nothing in this file touches a `LiveProject`. Paint comes from the
//! per-segment [`TokenCache`]; everything else is a worker query.

use std::ops::Range;
use std::rc::Rc;

use anyhow::Result;
use brink_gpui_model::cues::CueLine;
use brink_gpui_model::query::{Completion, CompletionKind, QueryKind, QueryResult};
use brink_gpui_model::tokens::TokenCache;
use brink_ir::LineIndex;
use gpui::EntityInputHandler as _;
use gpui::prelude::*;
use gpui::{
    App, Context, Entity, EventEmitter, SharedString, Subscription, Task, WeakEntity, Window,
};
use gpui_component::ActiveTheme as _;
use gpui_component::dock::{PanelId, TabGroup};
use gpui_component::input::{
    CompletionProvider, EditorState, HoverProvider, Inlay, InputEvent, InputHighlighter,
    InputHighlighterFactory, Rope, RopeExt as _,
};
use lsp_types as lsp;

use crate::project::{Project, ProjectEvent, SourceDelta};

/// Apply another editor's change to this `EditorState` in place, keeping
/// its caret, scroll and undo history — the view following the buffer.
///
/// The delta is checked against what this editor holds; an editor that has
/// somehow fallen out of step is resynced wholesale from `fallback` (the
/// caret is lost, the text never is). Offsets are converted to UTF-16 for
/// the input handler, which speaks that unit.
pub(crate) fn apply_delta(
    state: &mut EditorState,
    delta: &SourceDelta,
    fallback: &str,
    window: &mut Window,
    cx: &mut Context<EditorState>,
) {
    // The input handler's replace puts the caret at the end of what it
    // inserted, and the editor then scrolls to it — an edit made elsewhere
    // (on disk, in another view) took the author's caret and threw their
    // view to wherever the change was. Both are read first and put back.
    let selection = state.selected_range();
    let reversed = state.is_selection_reversed();
    let scroll_y = state.scroll_y_f64();
    let top = state.visible_offset_range().map(|r| r.start);
    let line_height = state.line_height();
    let current = state.value();
    if current.get(delta.range.clone()) == Some(delta.removed.as_str()) {
        let start16 = current[..delta.range.start].encode_utf16().count();
        let end16 = start16 + delta.removed.encode_utf16().count();
        state.replace_text_in_range(Some(start16..end16), &delta.inserted, window, cx);
    } else {
        state.set_value(fallback.to_owned(), window, cx);
    }
    let len = state.value().len();
    let kept =
        shift_offset(selection.start, delta).min(len)..shift_offset(selection.end, delta).min(len);
    state.set_selected_range_with_direction(kept, reversed, cx);
    // An editor that scrolls (Script's) keeps the same text at the top: the
    // view moves by the lines the change added or took away above it. One
    // that does not (a manuscript section, laid out whole) has nothing to
    // keep.
    if scroll_y < 0.0 {
        let moved = match (top, line_height) {
            (Some(top), Some(line_height)) if delta.range.start < top => {
                let lines = delta.inserted.matches('\n').count() as f64
                    - delta.removed.matches('\n').count() as f64;
                lines * f64::from(f32::from(line_height))
            }
            _ => 0.0,
        };
        state.set_scroll_y_f64(scroll_y - moved, cx);
    }
}

/// Where a byte offset in the text before `delta` lands in the text after
/// it: past the change it moves by what the change added or took away;
/// inside it, to the change's end; before it, nowhere.
fn shift_offset(at: usize, delta: &SourceDelta) -> usize {
    let (start, end) = (delta.range.start, delta.range.end);
    if at >= end {
        at - (end - start) + delta.inserted.len()
    } else if at > start {
        start + delta.inserted.len()
    } else {
        at
    }
}

#[derive(Debug, Clone)]
pub enum DocumentEvent {
    /// The dock made this the displayed tab of its group — what Code view
    /// takes as "the active document" (`code_view.rs`).
    Activated,
    /// The tab was closed; the document has left the dock for good.
    Closed,
    /// Navigation asked to show `span` of `path` — a definition, or a
    /// reference. Raised rather than handled: only the host that holds the
    /// tabs can open one.
    Navigate { path: String, span: Range<usize> },
}

pub struct Document {
    path: SharedString,
    editor: Entity<EditorState>,
    project: Entity<Project>,
    /// The highlighter's factory, kept so a theme change can reinstall it:
    /// the highlighter snapshots the TODO band's colours when it updates.
    /// `None` for `brink.toml`, which the kit's own TOML highlighter paints.
    factory: Option<InputHighlighterFactory>,
    /// The fold candidates the highlighter reports — see [`FoldCell`].
    folds: FoldCell,
    /// The tab group holding this document, from the dock's `on_added_to`.
    /// What [`Document::activate`] selects the tab through.
    group: Option<WeakEntity<TabGroup>>,
    /// A reveal asked for before the editor had ever been laid out, kept
    /// until it has one. See [`Document::reveal`].
    pending_reveal: Option<Range<usize>>,
    /// Whether a frame has been rendered — which is what gives the editor
    /// the layout a scroll-into-view is computed against.
    laid_out: bool,
    /// Parameter hints while a call is being typed.
    signature: crate::signature_help::SignatureHint,
    /// The gutter's breakpoint column, for a brink file.
    gutter: Option<Rc<crate::gutter::Marks>>,
    /// The file's outline, for the pinned structure lines: asked for on
    /// the first frame after each analysis.
    outline: Option<Vec<brink_gpui_model::query::Scope>>,
    outline_pending: bool,
    /// An analysis superseded `outline`: still drawn — carried across each
    /// edit — until the fresh one arrives, so the pins never blink out.
    outline_stale: bool,
    /// Bumped on every edit to this file: an outline asked for before one
    /// is dropped and asked for again.
    outline_edits: u64,
    /// What is pinned at the top now, and what is fading out.
    pins: crate::sticky_lines::Pins,
    /// This view's bounds in the window, after layout: the editor sits
    /// inset in it, so the pinned lines measure from here, not from it.
    bounds: Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    /// Where the cursor was when last looked at, so only a move of it is
    /// kept clear of the pinned lines — never a scroll by the wheel.
    last_cursor: Option<usize>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<DocumentEvent> for Document {}

/// The language name for brink's own files — the one the [`BrinkHighlighter`]
/// answers to, and the only one with providers behind it.
pub const BRINK: &str = "brink";

/// Which highlighter paints a file, by extension.
///
/// **A language name is only half the wiring**: the kit resolves it against
/// the tree-sitter grammars compiled into the binary, and an unresolved name
/// is SILENT — the editor paints plain text and says nothing. So a name
/// added here needs its grammar enabled in `crates/brink-gpui/Cargo.toml`'s
/// `gpui-component` features too. `brink.toml` read as unhighlighted for
/// exactly that reason until 2026-09-06.
///
/// Anything not listed is brink's own surface: `.ink` and `.brink` are the
/// only extensions the worker collects as sources, so the fallback is the
/// common case rather than a guess.
#[must_use]
pub fn language_of(path: &str) -> &'static str {
    match path.rsplit_once('.').map(|(_, ext)| ext) {
        Some("toml") => "toml",
        Some("json") => "json",
        _ => BRINK,
    }
}

impl Document {
    pub fn new(
        project: Entity<Project>,
        path: impl Into<SharedString>,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let path = path.into();
        // `brink.toml` is a document like any other (the maintainer's call
        // for the native studio, 2026-09-05 — unlike the web studio, which
        // routes it to Settings): the same tab, the same shared buffer, the
        // worker re-applying the config on each edit. What differs is the
        // language: it is TOML, so the kit's own highlighter paints it and
        // brink's hover, completion and inlays stay out of it.
        let language = language_of(&path);
        let brink = language == BRINK;
        let folds: FoldCell = Rc::default();
        let factory = brink.then(|| {
            highlighter_factory_with_folds(project.downgrade(), path.clone(), Some(folds.clone()))
        });
        let this_document = cx.weak_entity();
        let mut gutter = None;
        let editor = cx.new(|cx| {
            let mut state = EditorState::new(window, cx)
                .line_number(brink_gpui_shell::settings::AppSettings::get(cx).show_gutters)
                .language(language)
                // Structural folds land in the gutter from `refresh_folds`;
                // explicit rather than trusting the layout mode's default.
                .folding(brink)
                .tab_size(project.read(cx).tab_size())
                // Prose wraps (maintainer, 2026-09-05): a line of narrative
                // is a paragraph, and scrolling sideways to read one is
                // wrong in every view.
                .soft_wrap(true);

            if let Some(factory) = &factory {
                // The breakpoint column (decision log 2026-10-08).
                gutter = Some(crate::gutter::install(
                    &mut state,
                    project.downgrade(),
                    path.clone(),
                    cx,
                ));
                // Installed BEFORE gpui-component's Input render, whose
                // `ensure_highlighter_factory` only fills an empty slot — so
                // this wins and the tree-sitter path is never consulted.
                state.set_highlighter_factory(factory.clone(), cx);
                // Which brackets and quotes close as they are typed.
                crate::auto_close::attach(&mut state, &path);

                let origin = cx.entity().entity_id();
                let lsp = state.lsp_mut();
                lsp.completion_menu.max_width = gpui::px(COMPLETION_MENU_WIDTH);
                lsp.set_completion_highlighter(Rc::new(
                    gpui_component::input::highlight_characters,
                ));
                lsp.hover_provider = Some(Rc::new(BrinkHover {
                    project: project.downgrade(),
                    path: path.clone(),
                    origin,
                }));
                lsp.completion_provider = Some(Rc::new(BrinkCompletion {
                    project: project.downgrade(),
                    path: path.clone(),
                    origin,
                }));
                lsp.document_color_provider = Some(Rc::new(BrinkColors {
                    project: project.downgrade(),
                    path: path.clone(),
                    origin,
                }));
                install_value_picker(&mut state, project.downgrade(), path.clone(), cx);
                // Navigation shows a target by raising an event: a tab is
                // the host's to open, not the document's.
                let me = this_document.clone();
                let navigate: crate::navigation::Navigate =
                    Rc::new(move |path, span, _window, cx| {
                        let _ = me.update(cx, |_, cx| {
                            cx.emit(DocumentEvent::Navigate {
                                path: path.to_owned(),
                                span,
                            });
                        });
                    });
                crate::navigation::install(&mut state, &project, path.clone(), origin, navigate);
            }
            state.set_value(text, window, cx);
            state
        });

        let on_change = cx.subscribe(
            &editor,
            |this, editor, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    this.on_edited(&editor, cx);
                    let (project, path) = (this.project.clone(), this.path.clone());
                    crate::signature_help::SignatureHint::edited(
                        this,
                        |doc: &mut Document| &mut doc.signature,
                        &project,
                        &path,
                        &editor,
                        cx,
                    );
                }
                InputEvent::Blur if this.signature.dismiss() => cx.notify(),
                _ => {}
            },
        );
        let on_project = cx.subscribe_in(
            &project,
            window,
            |this, _, event: &ProjectEvent, window, cx| match event {
                // Diagnostics and inlays are analysis products, so they
                // arrive with the analysis rather than being pulled on a
                // timer.
                ProjectEvent::Analyzed => {
                    // `brink.toml` may have changed the indent.
                    let tab = this.project.read(cx).tab_size();
                    this.editor
                        .update(cx, |state, cx| state.set_tab_size(tab, cx));
                    this.outline_stale = true;
                    this.refresh(cx);
                }
                // Prose squiggles are added on top of the compiler's, so a
                // re-check under new options goes through the full
                // refresh, which clears them first.
                ProjectEvent::ProseOptionsChanged => this.refresh(cx),
                // The model's findings are in this file's prose lints now.
                ProjectEvent::GrammarChecked { path, .. }
                    if path.as_str() == this.path.as_ref() =>
                {
                    this.refresh(cx);
                }
                // A mark is drawn by the highlighter, and the highlighter
                // only runs on an edit — so a toggle has to ask for one.
                ProjectEvent::BreakpointsChanged => this.refresh_gutter(cx),
                // This file's text moved: the held outline follows it, and
                // another editor's change is applied here.
                ProjectEvent::SourceChanged {
                    path,
                    origin,
                    delta,
                } if path.as_str() == this.path.as_ref() => {
                    this.outline_edits += 1;
                    if let Some(scopes) = this.outline.as_mut() {
                        crate::sticky_lines::shift_scopes(scopes, delta);
                    }
                    if *origin == Some(this.editor.entity_id()) {
                        return;
                    }
                    let fallback = this
                        .project
                        .read(cx)
                        .loaded_source(path)
                        .unwrap_or_default()
                        .to_owned();
                    this.editor.update(cx, |state, cx| {
                        apply_delta(state, delta, &fallback, window, cx);
                    });
                }
                // The tab's unsaved marker reads the project.
                ProjectEvent::Saved => cx.notify(),
                _ => {}
            },
        );

        // The highlighter snapshots the theme's TODO-band colours when it
        // updates, so a theme switch reinstalls it (one reparse of the file,
        // on a switch — nothing per keystroke).
        let on_theme = cx.observe_global::<gpui_component::Theme>(|this, cx| {
            this.reinstall_highlighter(cx);
            // The gutter's red is the theme's.
            this.refresh_gutter(cx);
        });

        // The gutter and inlay toggles are settings; every open editor
        // follows them live.
        let on_settings = cx.observe_global_in::<brink_gpui_shell::settings::AppSettings>(
            window,
            |this, window, cx| {
                let show = brink_gpui_shell::settings::AppSettings::get(cx).show_gutters;
                this.editor.update(cx, |state, cx| {
                    state.set_line_number(show, window, cx);
                });
                this.refresh(cx);
            },
        );

        // The pinned lines follow the editor's scroll, which the editor
        // notifies of and this view would not otherwise hear.
        let on_scroll = cx.observe(&editor, |this, editor, cx| {
            this.keep_cursor_clear(&editor, cx);
            cx.notify();
        });

        let mut this = Self {
            path,
            editor,
            project,
            factory,
            folds,
            group: None,
            pending_reveal: None,
            laid_out: false,
            signature: crate::signature_help::SignatureHint::default(),
            gutter,
            outline: None,
            outline_pending: false,
            outline_stale: false,
            outline_edits: 0,
            pins: crate::sticky_lines::Pins::default(),
            bounds: Rc::default(),
            last_cursor: None,
            _subscriptions: vec![on_change, on_project, on_theme, on_settings, on_scroll],
        };
        // The editor may normalise what it was given (line endings); if it
        // did, that is an edit like any other.
        let seed = this.editor.read(cx).value().to_string();
        let path = this.path.clone();
        let origin = this.editor.entity_id();
        this.project.update(cx, |project, cx| {
            project.edit(&path, seed, Some(origin), cx);
        });
        // A file opened after the project analyzed gets no `Analyzed` of its
        // own — the seed above is a no-op when the text is unchanged — so
        // its diagnostics, inlays and folds are pulled once here rather
        // than waiting for the first keystroke.
        if this.project.read(cx).has_analyzed() {
            this.refresh(cx);
        }
        this
    }

    #[must_use]
    pub fn path(&self) -> &SharedString {
        &self.path
    }

    /// The editor behind this document. Handed out so a host can OBSERVE
    /// it — the caret has no event of its own (the kit's `InputEvent` is
    /// Change/Enter/Focus/Blur), but moving it notifies, which is what the
    /// status bar's cursor cell rides on.
    #[must_use]
    pub fn editor(&self) -> &Entity<EditorState> {
        &self.editor
    }

    /// How far this document is scrolled, in logical pixels from the top.
    /// Negative in the toolkit's convention; kept as it comes so a restore
    /// is a straight put-back rather than a sign to get right twice.
    #[must_use]
    pub fn scroll_top(&self, cx: &App) -> f32 {
        f32::from(self.editor.read(cx).scroll_offset().y)
    }

    /// Put a remembered scroll back.
    pub fn set_scroll_top(&self, top: f32, cx: &mut App) {
        self.editor.update(cx, |state, cx| {
            let mut offset = state.scroll_offset();
            offset.y = gpui::px(top);
            state.set_scroll_offset(offset, cx);
        });
    }

    /// The caret as 1-based line and column, for the status bar.
    #[must_use]
    pub fn cursor_line_column(&self, cx: &App) -> (usize, usize) {
        let position = self.editor.read(cx).cursor_position();
        (position.line as usize + 1, position.character as usize + 1)
    }

    /// Whether the file differs from disk — a fact about the file, read from
    /// the project, so every editor over it agrees.
    #[must_use]
    pub fn is_dirty(&self, cx: &App) -> bool {
        self.project.read(cx).is_dirty(&self.path)
    }

    /// Put the caret at a span's start, select the span, and focus the
    /// editor — `docs/studio-shell-spec.md` §6.1's `editor.reveal`, with the
    /// selection standing in for the studio's flash-highlight. An empty
    /// span (what a Binder row emits) just places the caret.
    /// Put the caret on `span` and bring it into view.
    ///
    /// The caret always lands. The SCROLL to it does not: the kit's
    /// scroll-into-view opens with `let Some(last_layout) = … else {
    /// return; }` and the same for `last_bounds`, so a reveal issued
    /// before the editor's first frame moves the caret and silently
    /// leaves the viewport where it was. That is every reveal into a file
    /// the click itself opened — from the Player, Problems, the Binder —
    /// and it is why clicking such a row twice used to work when clicking
    /// it once did not.
    ///
    /// So a reveal with no layout behind it is kept and re-run once there
    /// is one ([`Render::render`] below). Deferred rather than looped: the
    /// frame that hands the editor its layout is the frame we are asking
    /// about, so the earliest honest moment is the one after it.
    pub fn reveal(&mut self, span: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.laid_out {
            self.pending_reveal = Some(span.clone());
        }
        self.editor.update(cx, |state, cx| {
            let position = state.text().offset_to_position(span.start);
            state.set_cursor_position(position, window, cx);
            if span.end > span.start {
                state.set_selected_range(span, cx);
            }
        });
    }

    /// Make this the displayed tab of its group — opening a file that is
    /// already open. A no-op until the dock has placed it.
    ///
    /// Not a method run inside the document's own `update`: selecting the
    /// tab makes the dock read the panel back (`PanelView::visible`, on
    /// the way to focusing it), and a read during the entity's own update
    /// is a panic. It went unnoticed while every reveal landed on the tab
    /// already showing — `select_tab` returns early then — and surfaced
    /// the first time a Binder click reached a tab behind another.
    pub fn activate(this: &Entity<Self>, window: &mut Window, cx: &mut App) {
        let Some(group) = this.read(cx).group.clone() else {
            return;
        };
        let me = PanelId::from(this.entity_id());
        _ = group.update(cx, |group, cx| {
            let ix = group
                .panels()
                .iter()
                .position(|panel| panel.panel_id(cx) == me);
            if let Some(ix) = ix {
                group.select_tab(ix, window, cx);
            }
        });
    }

    fn on_edited(&mut self, editor: &Entity<EditorState>, cx: &mut Context<Self>) {
        let text = editor.read(cx).value().to_string();
        let path = self.path.clone();
        let origin = editor.entity_id();
        self.project.update(cx, |project, cx| {
            project.edit(&path, text, Some(origin), cx);
        });
        // Dirty is the project's to say; the tab reads it when it draws.
        cx.notify();
    }

    /// The site a keyboard navigation command acts on: this editor over
    /// this file.
    #[must_use]
    pub fn site(&self) -> crate::navigation::EditorSite {
        crate::navigation::EditorSite {
            editor: self.editor.clone(),
            project: self.project.clone(),
            path: self.path.clone(),
        }
    }

    /// Structural fold candidates (ruled #479: never the run folds) into the
    /// gutter. A query, like inlays, and for the same reason; `brink.toml`
    /// has none.
    fn refresh_folds(&mut self, cx: &mut Context<Self>) {
        if self.factory.is_none() {
            return;
        }
        request_folds(&self.project, &self.path, &self.editor, &self.folds, cx);
    }

    /// Ask for this file's prose lints and add them to the editor's
    /// diagnostics.
    ///
    /// A separate pass from the analysis broadcast, and asked per OPEN
    /// file rather than per project: the checker walks a dictionary and a
    /// POS tagger, which is worth doing for the file someone is reading
    /// and not for forty they are not.
    ///
    /// The lints are added on TOP of the compiler's diagnostics rather
    /// than replacing them — a spelling mistake and an unresolved divert
    /// are both true at once — and they come back as HINTs, the quietest
    /// severity the editor draws: a misspelling in a draft is not an
    /// error, and marking it like one is how a checker gets turned off.
    fn refresh_prose(&mut self, cx: &mut Context<Self>) {
        let query = self.project.read(cx).query(
            QueryKind::Prose {
                path: self.path.to_string(),
            },
            cx,
        );
        let editor = self.editor.clone();
        let project = self.project.clone();
        let path = self.path.to_string();
        // The text the lints will be about. The checker answers later, and
        // anything typed meanwhile moves every offset after it: applied to
        // the new text, a lint marks the wrong words — or lands inside a
        // multi-byte character and takes the window down. The next
        // analysis asks again for the text as it is then.
        let asked = self.editor.read(cx).value().to_string();
        cx.spawn(async move |_, cx| {
            let Ok(QueryResult::Prose(lints)) = query.await else {
                return;
            };
            // Problems lists them beside the compiler's, so the panel is
            // told as well as the editor. Reported by PATH rather than
            // held here, because a file can be open in three editors at
            // once and one list of its lints is what a panel wants.
            project.update(cx, |project, cx| {
                report_prose(project, &path, &lints, cx);
            });
            editor.update(cx, |state, cx| {
                let source = state.value().to_string();
                if source != asked {
                    return;
                }
                let diagnostics = prose_diagnostics(&lints, &source);
                if diagnostics.is_empty() {
                    return;
                }
                if let Some(set) = state.diagnostics_mut() {
                    // `reset` is the analysis pass's; this one only adds,
                    // or it would wipe the compiler's diagnostics every
                    // time the checker answered second.
                    set.extend(diagnostics);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Fold the analysis the worker just published into the editor.
    /// Rebuild the highlighter from its factory, which is how anything it
    /// SNAPSHOTS — the theme's band colours, the file's cues — gets
    /// redrawn without an edit. Installing a factory clears the existing
    /// highlighter, so the next paint builds a fresh one and its `update`
    /// re-reads everything.
    /// Read this file's breakpoints afresh and redraw the gutter's column.
    fn refresh_gutter(&mut self, cx: &mut Context<Self>) {
        if let Some(marks) = &self.gutter {
            marks.refresh(self.project.read(cx), &self.path, cx);
        }
        self.editor.update(cx, |_, cx| cx.notify());
    }

    fn reinstall_highlighter(&mut self, cx: &mut Context<Self>) {
        let Some(factory) = self.factory.clone() else {
            return;
        };
        self.editor.update(cx, |state, cx| {
            state.set_highlighter_factory(factory, cx);
        });
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        // The gutter's ▶ lines follow the knots and stitches as they move.
        if let Some(marks) = &self.gutter {
            crate::gutter::refresh_headers(marks, &self.editor, &self.project, &self.path, cx);
        }
        let (rope, source) = {
            let state = self.editor.read(cx);
            (state.text().clone(), state.value().to_string())
        };
        let index = LineIndex::new(&source);
        let diagnostics: Vec<lsp::Diagnostic> = self
            .project
            .read(cx)
            .diagnostics_for(&self.path)
            .iter()
            // A TODO note's band IS its presentation in the editor; a
            // squiggle under it would double-mark it (the studio does the
            // same). It still reaches Problems and TODOs.
            .filter(|d| d.code != crate::todos::TODO_CODE)
            .map(|d| to_lsp_diagnostic(d, &index, &source))
            .collect();

        self.editor.update(cx, |state, cx| {
            if let Some(set) = state.diagnostics_mut() {
                set.reset(&rope);
                set.extend(diagnostics);
            }
            cx.notify();
        });

        self.refresh_folds(cx);
        self.refresh_prose(cx);

        // Inlays are a query rather than part of the analysis broadcast:
        // computing them for every file on every keystroke would be
        // O(project) for the sake of files nobody has open. The config has
        // none to ask for.
        if self.factory.is_none() {
            self.editor
                .update(cx, |state, cx| state.set_inlays(Vec::new(), cx));
            return;
        }
        let hints = brink_gpui_shell::settings::AppSettings::get(cx).show_inlay_hints;
        request_inlays(&self.project, &self.path, &self.editor, hints, cx);
    }
}

/// Ask for `path`'s inlays and put them on `editor`: a value chip on each
/// literal argument the host manifest labels — always, since it is a
/// widget — and, when `hints` is on, the parameter and type hints.
pub(crate) fn request_inlays(
    project: &Entity<Project>,
    path: &str,
    editor: &Entity<EditorState>,
    hints: bool,
    cx: &mut App,
) {
    let query = project.read(cx).query(
        QueryKind::InlayHints {
            path: path.to_owned(),
        },
        cx,
    );
    let editor = editor.clone();
    // Both as the web draws them (`editor.css`): muted text on a faint
    // tint of it, which the kit rounds. A chip is the same object a hint
    // is, there to be clicked rather than read.
    let muted = cx.theme().muted_foreground;
    let hint_style = gpui::HighlightStyle {
        color: Some(muted),
        background_color: Some(muted.opacity(0.12)),
        ..Default::default()
    };
    let chip_bg = muted.opacity(0.18);
    let chip_style = gpui::HighlightStyle {
        color: Some(muted),
        background_color: Some(chip_bg),
        ..Default::default()
    };
    // An outline in the chip's own colour, five points darker — barely
    // there, drawn inside it (maintainer, 2026-10-09).
    let chip_border = gpui::Hsla {
        l: (chip_bg.l - 0.05).max(0.),
        ..chip_bg
    };
    // A gap outside the rounded background: the kit's inlay has no margin.
    let gap = |offset: usize| Inlay {
        offset,
        text: " ".into(),
        style: gpui::HighlightStyle::default(),
        swatch: None,
        border: None,
    };
    cx.spawn(async move |cx| {
        let Ok(QueryResult::InlayHints(found)) = query.await else {
            return;
        };
        let mut inlays = Vec::new();
        for h in found {
            let offset = h.offset as usize;
            if h.value_chip {
                // After its literal, with a gap either side.
                inlays.push(gap(offset));
                inlays.push(Inlay {
                    offset,
                    text: format!(" {} \u{25be} ", h.label).into(),
                    style: chip_style,
                    swatch: None,
                    border: Some(chip_border),
                });
                inlays.push(gap(offset));
            } else if hints {
                // Padded inside its background, and a gap after when the
                // hint wants one (`mode:` before its argument).
                let spaced = h.label.ends_with(' ');
                inlays.push(Inlay {
                    offset,
                    text: format!(" {} ", h.label.trim_end()).into(),
                    style: hint_style,
                    swatch: None,
                    border: None,
                });
                if spaced {
                    inlays.push(gap(offset));
                }
            }
        }
        editor.update(cx, |state, cx| state.set_inlays(inlays, cx));
    })
    .detach();
}

/// A click on an inlay opens the values the host manifest offers for the
/// argument it sits on (`QueryKind::ArgumentValues`) in the completion
/// menu, at that argument; picking one replaces the whole literal. An
/// argument with no values answers nothing, and the click does nothing.
pub(crate) fn install_value_picker(
    state: &mut EditorState,
    project: WeakEntity<Project>,
    path: SharedString,
    cx: &mut Context<EditorState>,
) {
    let editor = cx.weak_entity();
    state.on_inlay_click(move |offset, window, cx| {
        let Some(project) = project.upgrade() else {
            return;
        };
        let query = project.read(cx).query(
            QueryKind::ArgumentValues {
                path: path.to_string(),
                offset: u32::try_from(offset).unwrap_or(u32::MAX),
            },
            cx,
        );
        let editor = editor.clone();
        window
            .spawn(cx, async move |cx| {
                let Ok(QueryResult::Completions(values)) = query.await else {
                    return;
                };
                if values.is_empty() {
                    return;
                }
                let _ = editor.update_in(cx, |state, window, cx| {
                    let text = state.value().to_string();
                    let index = LineIndex::new(&text);
                    let range = values[0]
                        .replace
                        .as_ref()
                        .map_or(offset..offset, |(_, r)| r.start as usize..r.end as usize);
                    // Open on the value already written, as the web marks it.
                    let written = text.get(range.clone()).unwrap_or_default();
                    let current = values.iter().position(|v| {
                        v.replace
                            .as_ref()
                            .is_some_and(|(literal, _)| literal == written)
                    });
                    // Hung from the literal's start — under the text a pick
                    // replaces — and the caret left where the author had it.
                    state.focus(window, cx);
                    let items = values.iter().map(|v| completion_item(v, &index)).collect();
                    state.present_completion_items_anchored(
                        range.start,
                        "",
                        items,
                        current,
                        Some(range.start),
                        cx,
                    );
                });
            })
            .detach();
    });
}

/// Tell the project a file's prose lints, so Problems lists them beside
/// the compiler's. By PATH rather than held by an editor, because a file
/// can be open in several at once and one list of its lints is what a
/// panel wants.
pub(crate) fn report_prose(
    project: &mut Project,
    path: &str,
    lints: &[brink_gpui_model::prose::ProseLint],
    cx: &mut Context<Project>,
) {
    let reported: Vec<brink_gpui_model::worker::Diagnostic> = lints
        .iter()
        .map(|lint| brink_gpui_model::worker::Diagnostic {
            start: lint.start,
            end: lint.end,
            severity: brink_ir::Severity::Hint,
            // The same `prose.<kind>` code the editor's own squiggle
            // carries, which is how Problems tells a prose lint from a
            // compiler diagnostic.
            code: format!("prose.{}", lint.kind),
            message: lint.message.clone(),
        })
        .collect();
    project.set_prose(path, reported, cx);
}

/// A file's prose lints as the editor's squiggles, against `source`. A
/// lint whose range no longer fits the text is about text that has since
/// changed: dropped, not clamped onto whatever now sits there.
pub(crate) fn prose_diagnostics(
    lints: &[brink_gpui_model::prose::ProseLint],
    source: &str,
) -> Vec<lsp::Diagnostic> {
    let index = LineIndex::new(source);
    let at = |offset: u32| {
        let (line, character) = index.line_col(rowan::TextSize::from(offset));
        lsp::Position { line, character }
    };
    lints
        .iter()
        // Within the text and on character boundaries: anything else is a
        // lint about some other text, and slicing at it would panic.
        .filter(|lint| {
            lint.end > lint.start
                && source.is_char_boundary(lint.start as usize)
                && source.is_char_boundary(lint.end as usize)
        })
        .map(|lint| lsp::Diagnostic {
            range: lsp::Range {
                start: at(lint.start),
                end: at(lint.end),
            },
            severity: Some(lsp::DiagnosticSeverity::HINT),
            code: Some(lsp::NumberOrString::String(format!("prose.{}", lint.kind))),
            message: lint.message.clone(),
            // The fixes ride in `data`, where the hover card reads them
            // back (`hover_card::prose_fixes`).
            data: (!lint.fixes.is_empty()).then(|| crate::hover_card::fixes_to_data(&lint.fixes)),
            ..Default::default()
        })
        .collect()
}

/// `offset` as a byte offset `source` can be sliced at: within it, and
/// moved back to the start of the character it falls inside.
fn on_boundary(source: &str, offset: u32) -> u32 {
    let mut at = (offset as usize).min(source.len());
    while !source.is_char_boundary(at) {
        at -= 1;
    }
    u32::try_from(at).unwrap_or(offset)
}

/// `LineIndex::line_col` for an offset from an ANALYSIS, which can be a
/// keystroke behind `source` (the text `index` was built from): brought
/// onto `source` first, since `line_col` slices and a slice inside a
/// multi-byte character panics. A row or squiggle a character out until
/// the next analysis is harmless; a crash is not.
pub(crate) fn line_col_in(index: &LineIndex, source: &str, offset: u32) -> (u32, u32) {
    index.line_col(rowan::TextSize::from(on_boundary(source, offset)))
}

/// A compiler diagnostic as the editor's squiggle, against `source`.
///
/// The analysis it came from can be a keystroke behind the editor, so its
/// offsets are brought onto `source` first: a squiggle a character out for
/// the moment before the next analysis lands is harmless, and slicing in
/// the middle of a character is a crash.
pub(crate) fn to_lsp_diagnostic(
    d: &brink_gpui_model::worker::Diagnostic,
    index: &LineIndex,
    source: &str,
) -> lsp::Diagnostic {
    let at = |offset: u32| {
        let (line, character) = line_col_in(index, source, offset);
        lsp::Position { line, character }
    };
    lsp::Diagnostic {
        range: lsp::Range {
            start: at(d.start),
            end: at(d.end),
        },
        severity: Some(match d.severity {
            brink_ir::Severity::Error => lsp::DiagnosticSeverity::ERROR,
            brink_ir::Severity::Warning => lsp::DiagnosticSeverity::WARNING,
            brink_ir::Severity::Info => lsp::DiagnosticSeverity::INFORMATION,
            brink_ir::Severity::Hint => lsp::DiagnosticSeverity::HINT,
        }),
        code: Some(lsp::NumberOrString::String(d.code.clone())),
        message: d.message.clone(),
        ..Default::default()
    }
}

// ── Paint ────────────────────────────────────────────────────────────

/// The paint seam. `gpui-base` computes semantic tokens through an
/// LSP-shaped provider and then paints *nothing* with them: the paint pass
/// returns early when the editor has no `InputHighlighter`, and
/// `gpui-component` only ever builds one from tree-sitter. Semantic tokens
/// layer over a highlighter; they cannot be the only source.
///
/// So this is the real seam — driven by brink's own CST, with no
/// tree-sitter grammar anywhere. `styles` must return ordered,
/// non-overlapping runs that FULLY COVER the asked range, with
/// `HighlightStyle::default()` in the gaps.
pub struct BrinkHighlighter {
    project: WeakEntity<Project>,
    path: SharedString,
    cache: TokenCache,
    /// The structural folds the worker answered, or `None` for a host that
    /// does not fold (a manuscript section, a search card).
    folds: Option<FoldCell>,
    /// Absolute byte ranges + theme token-type names, sorted, disjoint.
    runs: Vec<(std::ops::Range<usize>, SharedString)>,
    /// Every `TODO:` line — the studio's `.brink-todo` band (ruled
    /// 2026-08-23, "Inky-grade visibility"): the whole line in the theme's
    /// `todo_band` with `todo_ink` text, its keyword bold. Laid here, over
    /// the token colours, because the two would otherwise race: the
    /// editor composes decoration and syntax colours through an unordered
    /// set, and the band must win on every word.
    todo_lines: Vec<TodoLine>,
    /// Lines faded rather than painted at full strength: `INCLUDE` /
    /// `EXTERNAL` and whole-line comments (`muted_lines`).
    muted_lines: Vec<Range<usize>>,
    /// The dialect-classified lines the last analysis found, with the
    /// theme's cue colour and weight resolved for them.
    cue_lines: Vec<CueLine>,
    cue_style: CueStyle,
    band: (gpui::Hsla, gpui::Hsla),
    /// The theme's text colour — what an unstyled run is painted in, and
    /// so what a passed-by choice's prose fades from.
    ink: gpui::Hsla,
    /// Writing mode's Read view, for a manuscript section; `None` for every
    /// other host, which never reads.
    read: Option<ReadCell>,
    /// What everything but the prose recedes to while Read is on.
    faint: gpui::Hsla,
}

/// Writing mode's Read view (`docs/gpui-writing-scripting-modes.md` W8),
/// shared by the manuscript and every one of its section highlighters.
///
/// Read in `styles`, which the editor calls on every paint, so turning it
/// on is a repaint — no highlighter is rebuilt. The prose is copied in by
/// the manuscript as analyses land, rather than read off the project in
/// `update`: `update` runs on an edit, and a section mounted before the
/// first analysis would otherwise read as all markup until it was typed in.
#[derive(Default)]
pub(crate) struct ReadView {
    pub on: std::cell::Cell<bool>,
    /// Each file's prose, byte ranges, from the last analysis.
    pub prose: std::cell::RefCell<std::collections::BTreeMap<String, Vec<Range<usize>>>>,
    /// While a story plays: each file's choice lines the reader passed by
    /// (offered, not taken), whole lines as byte ranges — faded like the
    /// canvas's "not taken" (decision log 2026-10-09).
    pub not_taken: std::cell::RefCell<std::collections::BTreeMap<String, Vec<Range<usize>>>>,
}

pub(crate) type ReadCell = Rc<ReadView>;

/// How much of the muted colour the Read view's markup keeps: very faint
/// (W8), but there when looked for — a divert still has to be findable.
pub(crate) const READ_FADE: f32 = 0.45;

/// How much of a passed-by choice line's colour survives (the canvas's
/// `.skip { opacity: .38 }`).
pub(crate) const NOT_TAKEN_KEEP: f32 = 0.38;

/// What the Read view fades to — the markup's colour, and the line
/// numbers'.
pub(crate) fn read_faint(cx: &App) -> gpui::Hsla {
    let tokens = brink_gpui_shell::theme::current(cx).tokens;
    fade(
        brink_gpui_shell::theme::hsla(tokens.fg_muted),
        brink_gpui_shell::theme::hsla(tokens.editor_bg),
        READ_FADE,
    )
}

/// What a dialect-classified line is painted with. Mirrors the studio's
/// `editor.css` rules for `.brink-character` / `.brink-parenthetical` —
/// theme-tunable cue colour and weight (ruling 2026-08-25: Manuscript
/// renders a cue as plain prose), an italic muted parenthetical, and
/// nothing of its own for `dialogue`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CueStyle {
    pub cue: gpui::Hsla,
    pub cue_weight: gpui::FontWeight,
    pub muted: gpui::Hsla,
    /// The editor's own background — what a hidden sigil fades toward.
    pub bg: gpui::Hsla,
}

/// How far a hidden sigil is faded. The web studio removes `@` and `:<>`
/// from the flow outright (`.brink-hidden-sigil`, `font-size: 0`); a gpui
/// highlighter styles ranges and cannot replace text, so the sigils stay
/// where the author typed them and recede instead. The cue still reads as
/// a name, and — unlike the web — what is on screen is what is in the
/// file, which the "literal whitespace" ruling already prefers elsewhere.
pub(crate) const SIGIL_FADE: f32 = 0.3;

/// How much of a muted line's own colour survives the fade. Enough to
/// fall behind the prose, not so far that it cannot be read when looked
/// at.
pub(crate) const MUTED_FADE: f32 = 0.55;

/// Fade `colour` toward `bg`, keeping `keep` of it, and return an OPAQUE
/// colour.
///
/// Not `Hsla::opacity`: gpui composites a highlight colour over the run's
/// base text colour rather than over the background, so cutting the alpha
/// pulls a colour toward the FOREGROUND — it brightens a comment instead
/// of dimming it, which is the opposite of a fade. Measured on the
/// headless rig at alphas 0.3 and 0.0: the glyphs got *brighter* as the
/// alpha fell. Blending toward the background here says what was meant
/// and leaves nothing for the renderer to interpret.
pub(crate) fn fade(colour: gpui::Hsla, bg: gpui::Hsla, keep: f32) -> gpui::Hsla {
    let keep = keep.clamp(0.0, 1.0);
    let (fg, bg) = (gpui::Rgba::from(colour), gpui::Rgba::from(bg));
    let mix = |a: f32, b: f32| b + (a - b) * keep;
    gpui::Hsla::from(gpui::Rgba {
        r: mix(fg.r, bg.r),
        g: mix(fg.g, bg.g),
        b: mix(fg.b, bg.b),
        a: 1.0,
    })
}

/// One `TODO:` line: its full extent and its `TODO:` keyword.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TodoLine {
    pub line: Range<usize>,
    pub keyword: Range<usize>,
}

/// The highlighter every editor over a file installs — Code view's tab,
/// a manuscript section, a Search card. One place, so a change to what a
/// highlighter needs (today: the theme's band colours) reaches all three.
pub(crate) fn highlighter_factory(
    project: WeakEntity<Project>,
    path: SharedString,
) -> InputHighlighterFactory {
    highlighter_factory_with_folds(project, path, None)
}

/// Ask the worker for a file's fold candidates and hand them to its
/// editor's highlighter through `cell` — Script's tabs and Write's
/// sections alike.
pub(crate) fn request_folds(
    project: &Entity<Project>,
    path: &str,
    editor: &Entity<EditorState>,
    cell: &FoldCell,
    cx: &mut App,
) {
    let query = project.read(cx).query(
        QueryKind::FoldingRanges {
            path: path.to_owned(),
        },
        cx,
    );
    let editor = editor.clone();
    let cell = cell.clone();
    cx.spawn(async move |cx| {
        let Ok(QueryResult::FoldingRanges(folds)) = query.await else {
            return;
        };
        let candidates = folds
            .into_iter()
            // brink-ide's fold ENDS on its last line (inclusive, as the web
            // editor folds); the kit hides only the lines BETWEEN start and
            // end, leaving the end line showing — a brace language's
            // closing `}`. One past ours, so the last line folds too.
            .map(|f| {
                gpui_component::input::FoldRange::new(
                    f.start_line as usize,
                    f.end_line as usize + 1,
                )
            })
            .collect();
        // The cell is what the highlighter reports from now on; the
        // push makes this frame show them rather than the next edit.
        *cell.borrow_mut() = candidates;
        let candidates = cell.borrow().clone();
        editor.update(cx, |state, cx| {
            state.apply_highlighter_fold_candidates(candidates, cx);
        });
    })
    .detach();
}

/// Structural fold candidates, shared between a document and its
/// highlighter. gpui-base takes fold candidates FROM the highlighter
/// (`EditorMode::drive_highlighter` → `InputHighlighter::fold_ranges`) on
/// every highlight pass, replacing whatever was pushed in from outside —
/// so candidates pushed through `apply_highlighter_fold_candidates` alone
/// vanished on the next paint. The highlighter is the toolkit's source of
/// folds; this cell is how the worker's answer becomes the highlighter's.
pub(crate) type FoldCell = Rc<std::cell::RefCell<Vec<gpui_component::input::FoldRange>>>;

pub(crate) fn highlighter_factory_with_folds(
    project: WeakEntity<Project>,
    path: SharedString,
    folds: Option<FoldCell>,
) -> InputHighlighterFactory {
    factory(project, path, folds, None)
}

/// A manuscript section's highlighter: the same, and it follows `read`.
pub(crate) fn manuscript_highlighter_factory(
    project: WeakEntity<Project>,
    path: SharedString,
    folds: FoldCell,
    read: ReadCell,
) -> InputHighlighterFactory {
    factory(project, path, Some(folds), Some(read))
}

fn factory(
    project: WeakEntity<Project>,
    path: SharedString,
    folds: Option<FoldCell>,
    read: Option<ReadCell>,
) -> InputHighlighterFactory {
    Rc::new(move |language| {
        (language == "brink").then(|| {
            let mut highlighter =
                BrinkHighlighter::new(project.clone(), path.clone(), folds.clone());
            highlighter.read.clone_from(&read);
            Box::new(highlighter) as Box<dyn InputHighlighter>
        })
    })
}

/// The Read view over already-styled runs: outside `prose`, every run takes
/// `faint`; inside, it keeps what it had. Runs are split at the prose
/// edges, and `prose` is sorted and disjoint.
///
/// Positive about prose rather than negative about markup: punctuation
/// in a code line (`{`, `(`) carries no token at all, so "fade the tokens"
/// left every brace at full strength.
pub(crate) fn overlay_read(
    runs: Vec<(Range<usize>, gpui::HighlightStyle)>,
    prose: &[Range<usize>],
    faint: gpui::Hsla,
) -> Vec<(Range<usize>, gpui::HighlightStyle)> {
    let mut out = Vec::with_capacity(runs.len());
    for (range, style) in runs {
        let mut at = range.start;
        let first = prose.partition_point(|p| p.end <= range.start);
        for span in &prose[first..] {
            if span.start >= range.end {
                break;
            }
            let (from, to) = (span.start.max(range.start), span.end.min(range.end));
            if from > at {
                out.push((at..from, faded(style, faint)));
            }
            out.push((from..to, style));
            at = to;
        }
        if at < range.end {
            out.push((at..range.end, faded(style, faint)));
        }
    }
    out
}

fn faded(mut style: gpui::HighlightStyle, faint: gpui::Hsla) -> gpui::HighlightStyle {
    style.color = Some(faint);
    style.font_weight = None;
    style
}

/// The lines holding `TODO:` notes, from the notes' byte ranges: each
/// widened to its whole line, with the `TODO` keyword (and the colon that
/// follows it) located for the bold.
pub(crate) fn todo_lines(source: &str, notes: &[Range<usize>]) -> Vec<TodoLine> {
    let mut out: Vec<TodoLine> = Vec::new();
    for note in notes {
        let start = note.start.min(source.len());
        let line_start = source[..start].rfind('\n').map_or(0, |i| i + 1);
        let line_end = source[start..]
            .find('\n')
            .map_or(source.len(), |i| start + i);
        if line_start >= line_end || out.last().is_some_and(|l| l.line.start == line_start) {
            continue;
        }
        let line = &source[line_start..line_end];
        let keyword = match line.find("TODO") {
            Some(at) => {
                let word = line_start + at;
                let mut end = word + 4;
                let trimmed = source[end..line_end].trim_start();
                if trimmed.starts_with(':') {
                    end = line_end - trimmed.len() + 1;
                }
                word..end
            }
            None => line_start..line_start,
        };
        out.push(TodoLine {
            line: line_start..line_end,
            keyword,
        });
    }
    out
}

/// The lines a manuscript reads past rather than reads: an `INCLUDE`
/// (structure, not story) and a line that is only a comment.
///
/// Derived from the SOURCE with the parse's own line boundaries rather
/// than from the analysis: both shapes are decidable from the text, and a
/// worker round-trip would make the paint lag the keystroke. The dialect
/// classifications the studio also styles per line — cue, dialogue,
/// action — are NOT decidable here: they need the analysis, and they are
/// left out rather than guessed at (`INVENTORY.md`, per-LINE styles).
#[must_use]
pub(crate) fn muted_lines(source: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut at = 0usize;
    for line in source.split_inclusive('\n') {
        let start = at;
        at += line.len();
        let end = start + line.trim_end_matches(['\n', '\r']).len();
        let text = line.trim();
        if text.is_empty() {
            continue;
        }
        // `INCLUDE x` and `EXTERNAL f(...)`: the file's plumbing. A line
        // that merely CONTAINS the word is not one — the keyword opens
        // the line or it is prose about including something.
        let plumbing = text.starts_with("INCLUDE ") || text.starts_with("EXTERNAL ");
        let comment = text.starts_with("//") || text.starts_with("/*");
        if plumbing || comment {
            out.push(start..end);
        }
    }
    out
}

/// Fade every run on a muted line. The colour is kept and its alpha cut,
/// so a comment stays comment-coloured and an `INCLUDE` stays a keyword —
/// they simply stop competing with the prose beside them.
pub(crate) fn overlay_muted(
    runs: Vec<(Range<usize>, gpui::HighlightStyle)>,
    muted: &[Range<usize>],
    bg: gpui::Hsla,
    keep: f32,
) -> Vec<(Range<usize>, gpui::HighlightStyle)> {
    if muted.is_empty() {
        return runs;
    }
    runs.into_iter()
        .map(|(range, mut style)| {
            let on = muted
                .iter()
                .any(|line| line.start <= range.start && range.end <= line.end);
            if on && let Some(colour) = style.color {
                style.color = Some(fade(colour, bg, keep));
            }
            (range, style)
        })
        .collect()
}

/// Fade every run on these lines — its own colour, or the text colour for
/// a run with none (prose carries no token), so the whole line recedes,
/// not just its markup.
pub(crate) fn overlay_faded(
    runs: Vec<(Range<usize>, gpui::HighlightStyle)>,
    lines: &[Range<usize>],
    (ink, bg): (gpui::Hsla, gpui::Hsla),
    keep: f32,
) -> Vec<(Range<usize>, gpui::HighlightStyle)> {
    if lines.is_empty() {
        return runs;
    }
    runs.into_iter()
        .map(|(range, mut style)| {
            let on = lines
                .iter()
                .any(|line| line.start <= range.start && range.end <= line.end);
            if on {
                style.color = Some(fade(style.color.unwrap_or(ink), bg, keep));
            }
            (range, style)
        })
        .collect()
}

/// Lay the band over already-styled runs: inside a TODO line every run
/// takes the ink colour on the band background, and the keyword goes bold.
/// Runs are split at the band's and the keyword's edges; nothing outside
/// a TODO line is touched.
pub(crate) fn overlay_todo(
    runs: Vec<(Range<usize>, gpui::HighlightStyle)>,
    todos: &[TodoLine],
    (band_bg, ink): (gpui::Hsla, gpui::Hsla),
) -> Vec<(Range<usize>, gpui::HighlightStyle)> {
    if todos.is_empty() {
        return runs;
    }
    let mut out = Vec::with_capacity(runs.len());
    for (range, style) in runs {
        let mut cuts: Vec<usize> = vec![range.start, range.end];
        for t in todos {
            for at in [t.line.start, t.line.end, t.keyword.start, t.keyword.end] {
                if at > range.start && at < range.end {
                    cuts.push(at);
                }
            }
        }
        cuts.sort_unstable();
        cuts.dedup();
        for pair in cuts.windows(2) {
            let piece = pair[0]..pair[1];
            let on = todos
                .iter()
                .find(|t| t.line.start <= piece.start && piece.end <= t.line.end);
            let mut style = style;
            if let Some(t) = on {
                style.color = Some(ink);
                style.background_color = Some(band_bg);
                if t.keyword.start <= piece.start && piece.end <= t.keyword.end {
                    style.font_weight = Some(gpui::FontWeight::BOLD);
                }
            }
            out.push((piece, style));
        }
    }
    out
}

/// Lay the dialect's per-line styling over already-styled runs: a cue
/// takes the theme's cue colour and weight, a parenthetical goes italic
/// and muted, a sigil inside either fades. A `dialogue` line — and any
/// kind a project's own dialect declares that the studio has no rule for —
/// is left exactly as the syntax painted it, which is what the web does
/// too (`.brink-dialogue` carries no declarations).
///
/// Runs are split at every line and sigil edge, so a token that straddles
/// one is not styled whole.
pub(crate) fn overlay_cues(
    runs: Vec<(Range<usize>, gpui::HighlightStyle)>,
    cues: &[CueLine],
    style: CueStyle,
) -> Vec<(Range<usize>, gpui::HighlightStyle)> {
    if cues.is_empty() {
        return runs;
    }
    let mut out = Vec::with_capacity(runs.len());
    for (range, base) in runs {
        let mut cuts: Vec<usize> = vec![range.start, range.end];
        for cue in cues {
            let edges = [cue.start as usize, cue.end as usize];
            for at in edges.into_iter().chain(
                cue.hidden
                    .iter()
                    .flat_map(|(s, e)| [*s as usize, *e as usize]),
            ) {
                if at > range.start && at < range.end {
                    cuts.push(at);
                }
            }
        }
        cuts.sort_unstable();
        cuts.dedup();
        for pair in cuts.windows(2) {
            let piece = pair[0]..pair[1];
            let mut styled = base;
            if let Some(cue) = cues
                .iter()
                .find(|c| c.start as usize <= piece.start && piece.end <= c.end as usize)
            {
                match cue.kind.as_str() {
                    "character" => {
                        styled.color = Some(style.cue);
                        styled.font_weight = Some(style.cue_weight);
                    }
                    "parenthetical" => {
                        styled.color = Some(style.muted);
                        styled.font_style = Some(gpui::FontStyle::Italic);
                    }
                    _ => {}
                }
                let hidden = cue
                    .hidden
                    .iter()
                    .any(|(s, e)| *s as usize <= piece.start && piece.end <= *e as usize);
                if hidden {
                    let colour = styled.color.unwrap_or(style.cue);
                    styled.color = Some(fade(colour, style.bg, SIGIL_FADE));
                }
            }
            out.push((piece, styled));
        }
    }
    out
}

impl BrinkHighlighter {
    /// One highlighter per open view of a file. The Continuous view builds
    /// its own per section, which is why this is not private: every section
    /// is a different file on screen at once, so a highlighter that followed
    /// "the active file" would paint them all the same.
    pub fn new(project: WeakEntity<Project>, path: SharedString, folds: Option<FoldCell>) -> Self {
        let cache = TokenCache::new(&path);
        Self {
            project,
            path,
            cache,
            folds,
            runs: Vec::new(),
            todo_lines: Vec::new(),
            muted_lines: Vec::new(),
            cue_lines: Vec::new(),
            cue_style: CueStyle {
                cue: gpui::Hsla::default(),
                cue_weight: gpui::FontWeight::BOLD,
                muted: gpui::Hsla::default(),
                bg: gpui::Hsla::default(),
            },
            band: (gpui::Hsla::default(), gpui::Hsla::default()),
            ink: gpui::Hsla::default(),
            read: None,
            faint: gpui::Hsla::default(),
        }
    }
}

impl InputHighlighter for BrinkHighlighter {
    fn language(&self) -> SharedString {
        SharedString::from("brink")
    }

    fn update(
        &mut self,
        _edit: Option<gpui_component::input::InputEdit>,
        text: &Rope,
        _folding: bool,
        _window: &mut Window,
        cx: &mut Context<EditorState>,
    ) {
        let source = text.to_string();
        let Some(project) = self.project.upgrade() else {
            self.runs.clear();
            return;
        };
        // The `kinds` join may lag the source by an analysis. That is the
        // one staleness this design permits, and it costs refinement only:
        // an identifier not yet known to name a knot still paints as an
        // identifier, and every structural token is decided by the parse
        // that just ran.
        let raw = {
            let project = project.read(cx);
            self.cache.update(&source, project.kinds_for(&self.path))
        };
        self.todo_lines = todo_lines(&source, &self.cache.todo_ranges());
        self.muted_lines = muted_lines(&source);
        // Analysed against the text as it was; placed on the text as it is
        // (an edit above a cue line would otherwise fade the wrong bytes).
        self.cue_lines =
            brink_gpui_model::cues::rebase(project.read(cx).cues_for(&self.path), &source);
        let tokens = brink_gpui_shell::theme::current(cx).tokens;
        self.ink = brink_gpui_shell::theme::hsla(tokens.fg);
        self.cue_style = CueStyle {
            cue: brink_gpui_shell::theme::hsla(tokens.cue.unwrap_or(tokens.accent)),
            cue_weight: gpui::FontWeight(f32::from(tokens.cue_weight)),
            muted: brink_gpui_shell::theme::hsla(tokens.fg_muted),
            bg: brink_gpui_shell::theme::hsla(tokens.editor_bg),
        };
        self.band = (
            brink_gpui_shell::theme::hsla(tokens.todo_band),
            brink_gpui_shell::theme::hsla(tokens.todo_ink),
        );
        self.faint = read_faint(cx);

        let names = brink_source_info::semantic_tokens::token_type_names();
        let index = LineIndex::new(&source);
        let mut runs: Vec<(std::ops::Range<usize>, SharedString)> = Vec::with_capacity(raw.len());
        for token in &raw {
            let Some(name) = names.get(token.token_type as usize) else {
                continue;
            };
            let start = usize::from(index.offset(token.line, token.start_char));
            let end = usize::from(index.offset(token.line, token.start_char + token.length));
            if start < end {
                runs.push((start..end, SharedString::from(*name)));
            }
        }
        runs.sort_by_key(|(range, _)| range.start);
        // Keep the runs disjoint: a later token overlapping the previous one
        // is dropped rather than allowed to split a run.
        let mut disjoint: Vec<(std::ops::Range<usize>, SharedString)> =
            Vec::with_capacity(runs.len());
        for (range, name) in runs {
            if disjoint
                .last()
                .is_some_and(|(prev, _)| prev.end > range.start)
            {
                continue;
            }
            disjoint.push((range, name));
        }
        self.runs = disjoint;
    }

    fn styles(
        &self,
        range: &std::ops::Range<usize>,
        resolver: &dyn gpui_component::input::HighlightStyleResolver,
    ) -> Vec<(std::ops::Range<usize>, gpui::HighlightStyle)> {
        let mut out: Vec<(std::ops::Range<usize>, gpui::HighlightStyle)> = Vec::new();
        let mut cursor = range.start;
        let lo = self.runs.partition_point(|(r, _)| r.end <= range.start);
        for (token, name) in &self.runs[lo..] {
            if token.start >= range.end {
                break;
            }
            let start = token.start.max(range.start);
            let end = token.end.min(range.end);
            if start > cursor {
                out.push((cursor..start, gpui::HighlightStyle::default()));
            }
            // Brink's roles ride Zed's names in the theme's table — the
            // mapping is the shell's (`theme::syntax_key`), one place.
            let style = brink_gpui_shell::theme::syntax_key(name)
                .and_then(|key| resolver.style(key))
                .unwrap_or_default();
            out.push((start..end, style));
            cursor = end;
        }
        if cursor < range.end {
            out.push((cursor..range.end, gpui::HighlightStyle::default()));
        }
        // Muting first, the band second: a TODO line is never muted, and
        // the band must win on every word it covers.
        let out = overlay_muted(out, &self.muted_lines, self.cue_style.bg, MUTED_FADE);
        // A choice the reader passed by, while the story plays.
        let out = match self.read.as_ref() {
            Some(read) => {
                let passed = read.not_taken.borrow();
                match passed.get(self.path.as_ref()) {
                    Some(lines) => {
                        overlay_faded(out, lines, (self.ink, self.cue_style.bg), NOT_TAKEN_KEEP)
                    }
                    None => out,
                }
            }
            None => out,
        };
        // Read before the dialect: a cue is how a line of prose is
        // presented, and the band and the marks must still win.
        let out = match self.read.as_ref().filter(|read| read.on.get()) {
            Some(read) => {
                let prose = read.prose.borrow();
                let spans = prose.get(self.path.as_ref()).map_or(&[][..], Vec::as_slice);
                overlay_read(out, spans, self.faint)
            }
            None => out,
        };
        // The dialect before the band: a TODO note inside a dialogue run
        // is still a note, and the band must win on every word it covers.
        let out = overlay_cues(out, &self.cue_lines, self.cue_style);
        // Breakpoints are the gutter's (`crate::gutter`), not the text's.
        overlay_todo(out, &self.todo_lines, self.band)
    }

    fn fold_ranges(&self, _text: &Rope) -> Vec<gpui_component::input::FoldRange> {
        self.folds
            .as_ref()
            .map(|cell| cell.borrow().clone())
            .unwrap_or_default()
    }
}

// ── Providers ────────────────────────────────────────────────────────

/// Put the editor's text in front of the query it is about to send.
///
/// `query.rs` relies on the channel's order: an `Edit` ahead of a query
/// means the query never sees text older than the keystroke that prompted
/// it. But the editor asks its providers **synchronously, inside the
/// keystroke**, while `Document::on_edited` runs from the `Change` event,
/// which gpui delivers after the current update — so without this the
/// query overtook the edit and reached the worker with an offset past the
/// text it held (a completion at the end of the file panicked the analysis
/// thread with `end byte index 199 is out of bounds for string of length
/// 198`). An identical text is a no-op in `Project::edit`, so the seed
/// costs nothing when the document is already current.
/// Hover and completion on an editor over `path` — the half of "a brink
/// editor" that predates `navigation::install`; the manuscript's sections
/// call both.
/// The widest the completion menu grows, in points.
const COMPLETION_MENU_WIDTH: f32 = 480.;

pub(crate) fn install_language_providers(
    state: &mut EditorState,
    project: &WeakEntity<Project>,
    path: SharedString,
    origin: gpui::EntityId,
) {
    let lsp = state.lsp_mut();
    // Room for a value's detail beside its label (a host's descriptions run
    // long); the kit's default truncates them.
    lsp.completion_menu.max_width = gpui::px(COMPLETION_MENU_WIDTH);
    // The worker offers names holding the typed letters in order, not only
    // those starting with them, so the menu paints those letters.
    lsp.set_completion_highlighter(Rc::new(gpui_component::input::highlight_characters));
    lsp.hover_provider = Some(Rc::new(BrinkHover {
        project: project.clone(),
        path: path.clone(),
        origin,
    }));
    lsp.completion_provider = Some(Rc::new(BrinkCompletion {
        project: project.clone(),
        path: path.clone(),
        origin,
    }));
    lsp.document_color_provider = Some(Rc::new(BrinkColors {
        project: project.clone(),
        path,
        origin,
    }));
}

pub(crate) fn seed_edit(
    project: &Entity<Project>,
    path: &SharedString,
    text: &Rope,
    origin: gpui::EntityId,
    cx: &mut App,
) {
    let text = text.to_string();
    project.update(cx, |project, cx| {
        project.edit(path, text, Some(origin), cx);
    });
}

struct BrinkHover {
    project: WeakEntity<Project>,
    path: SharedString,
    /// The editor this provider belongs to — the origin of the seed edit.
    origin: gpui::EntityId,
}

/// The editor's colour swatches: every `hex_color` argument literal gets
/// a chip beside it, and the kit's own picker edits it.
///
/// In-text chips were ruled good enough for this (the chip ruling), and
/// the kit already draws and edits them — what was missing was a provider
/// telling it where the colours are.
pub(crate) struct BrinkColors {
    project: WeakEntity<Project>,
    path: SharedString,
    origin: gpui::EntityId,
}

impl gpui_component::input::DocumentColorProvider for BrinkColors {
    fn document_colors(
        &self,
        text: &Rope,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Vec<lsp::ColorInformation>>> {
        let Some(project) = self.project.upgrade() else {
            return Task::ready(Ok(Vec::new()));
        };
        seed_edit(&project, &self.path, text, self.origin, cx);
        let source = text.to_string();
        let query = project.read(cx).query(
            QueryKind::DocumentColors {
                path: self.path.to_string(),
            },
            cx,
        );
        cx.background_spawn(async move {
            let QueryResult::DocumentColors(hints) = query.await? else {
                return Ok(Vec::new());
            };
            let index = LineIndex::new(&source);
            let at = |offset: u32| {
                let (line, character) = index.line_col(rowan::TextSize::from(offset));
                lsp::Position { line, character }
            };
            Ok(hints
                .into_iter()
                .filter_map(|(start, end, value)| {
                    let colour = parse_hex(&value)?;
                    Some(lsp::ColorInformation {
                        range: lsp::Range {
                            start: at(start),
                            end: at(end),
                        },
                        color: colour,
                    })
                })
                .collect())
        })
    }
}

/// `#RGB`, `#RRGGBB` or `#RRGGBBAA` to an LSP colour. Anything else is
/// dropped: a swatch of the wrong colour is worse than no swatch.
#[must_use]
pub(crate) fn parse_hex(value: &str) -> Option<lsp::Color> {
    let hex = value.trim().trim_start_matches('#');
    let byte = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).ok();
    let (r, g, b, a) = match hex.len() {
        3 => {
            let one = |at: usize| {
                u8::from_str_radix(&hex[at..=at], 16)
                    .ok()
                    // `#abc` is `#aabbcc`, not `#0a0b0c`.
                    .map(|v| v * 17)
            };
            (one(0)?, one(1)?, one(2)?, 255)
        }
        6 => (byte(0)?, byte(2)?, byte(4)?, 255),
        8 => (byte(0)?, byte(2)?, byte(4)?, byte(6)?),
        _ => return None,
    };
    Some(lsp::Color {
        red: f32::from(r) / 255.,
        green: f32::from(g) / 255.,
        blue: f32::from(b) / 255.,
        alpha: f32::from(a) / 255.,
    })
}

impl HoverProvider for BrinkHover {
    fn hover(
        &self,
        text: &Rope,
        offset: usize,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Option<lsp::Hover>>> {
        let Some(project) = self.project.upgrade() else {
            return Task::ready(Ok(None));
        };
        seed_edit(&project, &self.path, text, self.origin, cx);
        let source = text.to_string();
        let query = project.read(cx).query(
            QueryKind::Hover {
                path: self.path.to_string(),
                offset: u32::try_from(offset).unwrap_or(u32::MAX),
            },
            cx,
        );
        // On the foreground, unlike the other providers: the card's link
        // targets travel beside the markdown (`hover_card::remember`), and
        // recording them needs the app.
        cx.spawn(async move |cx| {
            let info = match query.await? {
                QueryResult::Hover(info) => info,
                _ => None,
            };
            let index = LineIndex::new(&source);
            // While a story runs, the variable's value right now — appended
            // to the hover, or alone when the word has none (the web's
            // `augmentHoverWithRuntimeValue`).
            let word = crate::hover_card::identifier_at(&source, offset);
            let note = cx.update(|cx| {
                word.as_ref()
                    .and_then(|(name, _)| crate::hover_card::runtime_note(name, cx))
            });
            let (markdown, links, range) = match (info, note) {
                (Some(info), note) => {
                    let markdown = match note {
                        Some(note) => format!("{}\n\n{note}", info.markdown),
                        None => info.markdown,
                    };
                    (markdown, info.links, info.range)
                }
                (None, Some(note)) => {
                    let range = word.map(|(_, r)| {
                        (
                            u32::try_from(r.start).unwrap_or(u32::MAX),
                            u32::try_from(r.end).unwrap_or(u32::MAX),
                        )
                    });
                    (note, Vec::new(), range)
                }
                (None, None) => return Ok(None),
            };
            cx.update(|cx| crate::hover_card::remember(&markdown, links, cx));
            Ok(Some(lsp::Hover {
                contents: lsp::HoverContents::Markup(lsp::MarkupContent {
                    kind: lsp::MarkupKind::Markdown,
                    value: markdown,
                }),
                range: range.map(|(start, end)| lsp::Range {
                    start: position(&index, start),
                    end: position(&index, end),
                }),
            }))
        })
    }
}

struct BrinkCompletion {
    project: WeakEntity<Project>,
    path: SharedString,
    origin: gpui::EntityId,
}

impl CompletionProvider for BrinkCompletion {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        _trigger: lsp::CompletionContext,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<lsp::CompletionResponse>> {
        let Some(project) = self.project.upgrade() else {
            return Task::ready(Ok(lsp::CompletionResponse::Array(Vec::new())));
        };
        seed_edit(&project, &self.path, text, self.origin, cx);
        let query = project.read(cx).query(
            QueryKind::Completions {
                path: self.path.to_string(),
                offset: u32::try_from(offset).unwrap_or(u32::MAX),
            },
            cx,
        );
        let text = text.to_string();
        cx.background_spawn(async move {
            let QueryResult::Completions(items) = query.await? else {
                return Ok(lsp::CompletionResponse::Array(Vec::new()));
            };
            let index = LineIndex::new(&text);
            Ok(lsp::CompletionResponse::Array(
                items
                    .iter()
                    .map(|item| completion_item(item, &index))
                    .collect(),
            ))
        })
    }

    /// Identifier characters, `.`, `>` and `@` as ever; and `(`, `,`, `"`
    /// and whitespace, which open the menu only where an argument has
    /// values in the host manifest (the query answers nothing elsewhere).
    fn is_completion_trigger(&self, _offset: usize, new_text: &str, _cx: &mut App) -> bool {
        new_text.chars().last().is_some_and(|c| {
            c.is_alphanumeric()
                || c.is_whitespace()
                || matches!(c, '_' | '.' | '>' | '@' | '(' | ',' | '"' | '/')
        })
    }
}

#[cfg(test)]
mod stale_offsets {
    use super::*;

    /// The crash (2026-10-08): prose lints taken before an edit, applied
    /// after it, with an offset that now falls inside a multi-byte
    /// character. Dropped, not sliced.
    #[test]
    fn a_prose_lint_inside_a_character_is_dropped_not_sliced() {
        let source = "The tide\u{2014}out.\n";
        let inside = u32::try_from(source.find('\u{2014}').expect("dash") + 1).expect("small");
        let lint = brink_gpui_model::prose::ProseLint {
            start: inside,
            end: inside + 2,
            kind: "Spelling".to_owned(),
            message: "stale".to_owned(),
            fixes: Vec::new(),
        };
        assert!(prose_diagnostics(&[lint], source).is_empty());
    }

    /// A compiler diagnostic a keystroke behind lands at the nearest
    /// character rather than panicking — or off the end of the text.
    #[test]
    fn a_stale_compiler_offset_is_brought_onto_the_text() {
        let source = "a\u{2014}b\n";
        let index = LineIndex::new(source);
        assert_eq!(line_col_in(&index, source, 2), (0, 1), "inside the dash");
        assert_eq!(line_col_in(&index, source, 999), (1, 0), "past the end");
    }
}

pub(crate) fn position(index: &LineIndex, offset: u32) -> lsp::Position {
    let (line, character) = index.line_col(rowan::TextSize::from(offset));
    lsp::Position { line, character }
}

/// The one place brink's kinds are mapped onto LSP's, so the two vocabularies
/// meet exactly once.
fn completion_item(item: &Completion, index: &LineIndex) -> lsp::CompletionItem {
    use brink_ir::SymbolKind as K;
    let (kind, detail) = match item.kind {
        CompletionKind::Symbol(symbol) => (
            match symbol {
                K::Knot => lsp::CompletionItemKind::MODULE,
                K::Stitch => lsp::CompletionItemKind::METHOD,
                K::Variable | K::Param | K::Temp => lsp::CompletionItemKind::VARIABLE,
                K::Constant => lsp::CompletionItemKind::CONSTANT,
                K::List | K::ListItem => lsp::CompletionItemKind::ENUM,
                K::External => lsp::CompletionItemKind::FUNCTION,
                K::Label => lsp::CompletionItemKind::REFERENCE,
                K::Struct => lsp::CompletionItemKind::STRUCT,
            },
            format!("{symbol:?}").to_lowercase(),
        ),
        CompletionKind::StdlibFunction => (lsp::CompletionItemKind::FUNCTION, "stdlib".to_owned()),
        CompletionKind::Builtin => (lsp::CompletionItemKind::KEYWORD, "built-in".to_owned()),
        // A value's detail is the host's own text, or nothing: its kind is
        // plain from where the menu opened.
        CompletionKind::Value => (lsp::CompletionItemKind::VALUE, String::new()),
        CompletionKind::File => (lsp::CompletionItemKind::FILE, "file".to_owned()),
    };
    let detail = match (item.kind, &item.detail) {
        (CompletionKind::Value, _) => item.detail.clone(),
        // A symbol from a file this one does not reach says so beside its
        // kind: "knot · from f0020.ink".
        (_, Some(from)) => Some(format!("{detail} \u{b7} {from}")),
        _ => Some(detail),
    };
    // A value writes its literal over what was typed of it, not its label
    // at the cursor.
    let text_edit = item.replace.as_ref().map(|(new_text, range)| {
        lsp::CompletionTextEdit::Edit(lsp::TextEdit {
            range: lsp::Range {
                start: position(index, range.start),
                end: position(index, range.end),
            },
            new_text: new_text.clone(),
        })
    });
    // The INCLUDE a symbol from a file out of reach adds when accepted.
    let additional_text_edits = (!item.extra_edits.is_empty()).then(|| {
        item.extra_edits
            .iter()
            .map(|(new_text, range)| lsp::TextEdit {
                range: lsp::Range {
                    start: position(index, range.start),
                    end: position(index, range.end),
                },
                new_text: new_text.clone(),
            })
            .collect()
    });
    lsp::CompletionItem {
        label: item.label.clone(),
        kind: Some(kind),
        detail,
        text_edit,
        additional_text_edits,
        ..Default::default()
    }
}

// ── The document as a dock panel ─────────────────────────────────────
//
// A `Document` IS the panel, rather than being hosted by an editor panel
// that owns a tab strip of its own. The dock's `TabPanel` already gives
// tabs, drag-between-groups and splits, so a second open file is simply a
// second panel in the centre — which is Zed's `Item` model, and the reason
// the document had to own its path first.

impl gpui::Focusable for Document {
    fn focus_handle(&self, cx: &App) -> gpui::FocusHandle {
        self.editor.focus_handle(cx)
    }
}

impl EventEmitter<gpui_component::dock::PanelEvent> for Document {}

impl gpui_component::dock::BasePanel for Document {
    fn panel_name(&self) -> &'static str {
        "Document"
    }

    /// Not the kit's to close: its `…` → Close would skip the
    /// unsaved-edits prompt. The tab's own ✕ (`crate::tab_title`) closes it,
    /// through the studio; removal from the dock does not ask this.
    fn closable(&self, _cx: &App) -> bool {
        false
    }

    fn set_active(&mut self, active: bool, _window: &mut Window, cx: &mut Context<Self>) {
        if active {
            cx.emit(DocumentEvent::Activated);
        }
    }

    fn on_added_to(
        &mut self,
        group: WeakEntity<TabGroup>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        self.group = Some(group);
    }

    fn on_removed(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.group = None;
        cx.emit(DocumentEvent::Closed);
    }
}

impl gpui_component::dock::Panel for Document {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let name = self
            .path
            .rsplit('/')
            .next()
            .unwrap_or(self.path.as_ref())
            .to_owned();
        // The unsaved marker is the tab's own affordance; a separate dot
        // elsewhere would be a second place to keep in step.
        let label = crate::tab_title::document_label(&name, self.is_dirty(cx));
        crate::tab_title::closable_tab(cx.entity_id(), label, cx)
    }

    /// The editor runs edge to edge under its tab, as an editor does.
    fn inner_padding(&self, _cx: &App) -> bool {
        false
    }
}

impl Document {
    /// The knot and stitch lines to pin at the top of the editor, from its
    /// scroll and the file's outline (asked for here when there is none).
    fn pinned_lines(
        &mut self,
        cx: &mut Context<Self>,
    ) -> (Vec<crate::sticky_lines::PinnedLine>, Vec<gpui::Pixels>) {
        if language_of(&self.path) != BRINK {
            return (Vec::new(), Vec::new());
        }
        // The outline that came with the files, until a query can answer.
        if self.outline.is_none()
            && let Some(seed) = self.project.read(cx).opened_outline(&self.path)
        {
            self.outline = Some(seed.to_vec());
        }
        if (self.outline.is_none() || self.outline_stale) && !self.outline_pending {
            self.outline_pending = true;
            let edits = self.outline_edits;
            let query = self.project.read(cx).query(
                QueryKind::Scopes {
                    path: self.path.to_string(),
                },
                cx,
            );
            cx.spawn(async move |this, cx| {
                let answer = query.await;
                let _ = this.update(cx, |this, cx| {
                    this.outline_pending = false;
                    if let Ok(QueryResult::Scopes(found)) = answer {
                        if this.outline_edits != edits && this.outline.is_some() {
                            // Overtaken by an edit: keep the shifted one.
                            this.outline_stale = true;
                            cx.notify();
                            return;
                        }
                        this.outline = Some(found);
                        this.outline_stale = false;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        let Some(outline) = &self.outline else {
            return (Vec::new(), Vec::new());
        };
        let state = self.editor.read(cx);
        let Some(within) = state.visible_offset_range() else {
            return (Vec::new(), Vec::new());
        };
        let top = -state.scroll_offset().y;
        crate::sticky_lines::pin(state, outline, top, within, None).unwrap_or_default()
    }

    /// The pinned lines' text, for the tests.
    #[cfg(test)]
    pub(crate) fn pinned_texts(&mut self, cx: &mut Context<Self>) -> Vec<String> {
        self.pinned_lines(cx)
            .0
            .into_iter()
            .map(|l| l.text)
            .collect()
    }

    /// The editor keeps its cursor in view, but knows nothing of the pinned
    /// lines over its top: a cursor moved under them is scrolled down clear
    /// of them, as it would be off the edge.
    fn keep_cursor_clear(&mut self, editor: &Entity<EditorState>, cx: &mut Context<Self>) {
        let state = editor.read(cx);
        let cursor = state.cursor();
        if self.last_cursor.replace(cursor) == Some(cursor) {
            return;
        }
        let rows = self.pins.shown_rows();
        let Some(row) = state.line_height() else {
            return;
        };
        if rows == 0 {
            return;
        }
        // In the editor's content, by display rows (soft wrap and folds
        // counted): the cursor's line may not be in the layout the editor
        // last drew, and bounds from that layout put it a screen away.
        let value = state.value();
        let line = value
            .get(..cursor)
            .map_or(0, |before| before.matches('\n').count());
        let cursor_y = row * state.display_map().buffer_line_to_display_row(line) as f32;
        let scroll = state.scroll_offset();
        // The strip covers `rows` rows from the top of the view. (The
        // editor's few pixels of inset above its text are left out: they
        // only keep the cursor that much further clear.)
        let floor = -scroll.y + row * rows as f32;
        if cursor_y < floor {
            let to = gpui::point(scroll.x, scroll.y + (floor - cursor_y));
            editor.update(cx, |state, cx| state.set_scroll_offset(to, cx));
        }
    }

    /// The pinned lines' overlay, over the top of the editor.
    fn render_pinned(&mut self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let (lines, pushes) = self.pinned_lines(cx);
        let path = self.path.to_string();
        let row = self.editor.read(cx).line_height().unwrap_or(gpui::px(20.));
        if self.pins.update(Some(&path), lines, pushes, row) {
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(crate::sticky_lines::PIN_OUT)
                    .await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
        let state = self.editor.read(cx);
        let first = state.visible_offset_range()?.start;
        let geometry = crate::sticky_lines::Geometry {
            text_left: state.range_to_bounds(&(first..first))?.left() - self.bounds.get()?.left(),
            line_height: state.line_height()?,
            font: cx.theme().mono_font_family.clone(),
            font_size: cx.theme().mono_font_size,
            folds: true,
            // Script pins no file row: the tab names the file.
            column: (gpui::px(0.), gpui::px(0.)),
        };
        let me = cx.weak_entity();
        crate::sticky_lines::render(
            &self.pins,
            &geometry,
            move |pin, window, cx| {
                let at = pin.offset;
                let _ = me.update(cx, |this, cx| this.reveal(at..at, window, cx));
            },
            &|_| gpui::Empty.into_any_element(),
            cx,
        )
    }
}

impl gpui::Render for Document {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        // This frame is what gives the editor its layout, so a reveal that
        // arrived before it had one can only be honoured on the NEXT one.
        if self.laid_out {
            if let Some(span) = self.pending_reveal.take() {
                cx.defer_in(window, move |this, window, cx| {
                    this.reveal(span, window, cx);
                });
            }
        } else {
            self.laid_out = true;
            // Ask for that next frame; nothing else here would.
            if self.pending_reveal.is_some() {
                cx.notify();
            }
        }
        // A mounted library file is not the author's to change. Read-only
        // belongs on the ELEMENT (the `Editor` pushes its own flag into
        // the state every render — see `compiled_output.rs`, where a
        // construction-time flag was overwritten on the first frame).
        let readonly = self.project.read(cx).is_read_only(&self.path);
        let pinned = self.render_pinned(cx);
        gpui_component::v_flex()
            .size_full()
            .relative()
            // Escape puts the parameter hint away, as the web's does.
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && this.signature.dismiss() {
                    cx.notify();
                }
            }))
            .child(crate::editor_menu::install(
                gpui_component::input::Editor::new(&self.editor)
                    .readonly(readonly)
                    .flex_1()
                    .bordered(false),
                self.site(),
            ))
            .children(pinned)
            // This view's left edge, for the next frame's pinned lines; a
            // move asks for that frame.
            .child({
                let cell = self.bounds.clone();
                gpui::canvas(
                    move |bounds, window, _| {
                        if cell.get() != Some(bounds) {
                            cell.set(Some(bounds));
                            window.refresh();
                        }
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .size_full()
            })
            .children(self.signature.render(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INK: &str = "TODO: at the top\n=== k ===\nHello.\n  TODO (art) sketch\nTODO\n-> DONE\n";

    #[test]
    fn a_file_is_painted_by_its_extension() {
        assert_eq!(language_of("story.ink"), BRINK);
        assert_eq!(language_of("scenes/act1.brink"), BRINK);
        assert_eq!(language_of("brink.toml"), "toml");
        assert_eq!(language_of("dialect.json"), "json");
        // Not by name: a config is a config wherever it sits, and a file
        // with no extension is brink's rather than unpainted.
        assert_eq!(language_of("nested/dir/brink.toml"), "toml");
        assert_eq!(language_of("README"), BRINK);
        // The dot has to be in the last segment, not the directory.
        assert_eq!(language_of("v1.0/story"), BRINK);
    }

    fn notes() -> Vec<Range<usize>> {
        ["TODO: at the top", "TODO (art) sketch", "TODO\n"]
            .iter()
            .map(|s| {
                let at = INK.find(s).unwrap();
                at..at + s.trim_end().len()
            })
            .collect()
    }

    #[test]
    fn a_note_widens_to_its_line_and_finds_its_keyword() {
        let lines = todo_lines(INK, &notes());
        assert_eq!(lines.len(), 3);
        assert_eq!(&INK[lines[0].line.clone()], "TODO: at the top");
        assert_eq!(
            &INK[lines[0].keyword.clone()],
            "TODO:",
            "the colon rides along"
        );
        assert_eq!(&INK[lines[1].line.clone()], "  TODO (art) sketch");
        assert_eq!(
            &INK[lines[1].keyword.clone()],
            "TODO",
            "no colon, none taken"
        );
        assert_eq!(&INK[lines[2].line.clone()], "TODO");
        // Two notes on one line collapse to one band.
        let twice = [notes()[0].clone(), notes()[0].clone()];
        assert_eq!(todo_lines(INK, &twice).len(), 1);
    }

    #[test]
    fn a_hex_literal_becomes_a_colour_and_junk_becomes_nothing() {
        let red = parse_hex("#FF0000").expect("six digits");
        assert!((red.red - 1.0).abs() < 0.001 && red.green == 0. && red.blue == 0.);
        assert!(
            (red.alpha - 1.0).abs() < 0.001,
            "opaque unless told otherwise"
        );

        // `#abc` is `#aabbcc` — the short form repeats each digit rather
        // than padding it, which is the difference between a light blue
        // and a nearly-black one.
        let short = parse_hex("#abc").expect("three digits");
        let long = parse_hex("#aabbcc").expect("six digits");
        assert!((short.red - long.red).abs() < 0.001);
        assert!((short.green - long.green).abs() < 0.001);
        assert!((short.blue - long.blue).abs() < 0.001);

        let alpha = parse_hex("#00000080").expect("eight digits");
        assert!((alpha.alpha - 0.502).abs() < 0.01);

        // A swatch of the WRONG colour is worse than no swatch.
        assert!(parse_hex("#ff00").is_none());
        assert!(parse_hex("#gggggg").is_none());
        assert!(parse_hex("").is_none());
        assert!(parse_hex("red").is_none());
    }

    fn cue_style() -> super::CueStyle {
        super::CueStyle {
            cue: gpui::hsla(0.1, 1.0, 0.5, 1.0),
            cue_weight: gpui::FontWeight(700.0),
            muted: gpui::hsla(0.5, 0.1, 0.5, 1.0),
            bg: gpui::hsla(0.0, 0.0, 0.1, 1.0),
        }
    }

    #[test]
    fn a_cue_takes_the_themes_colour_and_weight_and_its_sigils_recede() {
        // `@Alice:<>` on line one (bytes 0..9), `hello` on line two.
        let cue = CueLine {
            start: 0,
            end: 9,
            kind: "character".to_owned(),
            hidden: vec![(0, 1), (6, 9)],
            line: 0,
            text: String::new(),
        };
        let runs = vec![
            (0..9, gpui::HighlightStyle::default()),
            (10..15, gpui::HighlightStyle::default()),
        ];
        let out = super::overlay_cues(runs, &[cue], cue_style());
        // The name, the two sigils, and the untouched line beyond.
        let name = out
            .iter()
            .find(|(r, _)| *r == (1..6))
            .expect("the speaker's own run");
        assert_eq!(name.1.color, Some(cue_style().cue));
        assert_eq!(name.1.font_weight, Some(gpui::FontWeight(700.0)));
        let style = cue_style();
        for sigil in [0..1, 6..9] {
            let piece = out
                .iter()
                .find(|(r, _)| *r == sigil)
                .unwrap_or_else(|| panic!("a run for {sigil:?} in {out:?}"));
            let faded = piece.1.color.expect("a sigil is coloured then faded");
            assert!(
                faded.l < style.cue.l && faded.l > style.bg.l,
                "{sigil:?} recedes toward the page: {faded:?}"
            );
        }
        let after = out.iter().find(|(r, _)| *r == (10..15)).expect("line two");
        assert_eq!(after.1.color, None, "nothing outside a cue line is touched");
    }

    #[test]
    fn a_parenthetical_is_italic_and_muted_and_a_dialogue_line_is_left_alone() {
        let paren = CueLine {
            start: 0,
            end: 5,
            kind: "parenthetical".to_owned(),
            hidden: vec![],
            line: 0,
            text: String::new(),
        };
        let dialogue = CueLine {
            start: 6,
            end: 10,
            kind: "dialogue".to_owned(),
            hidden: vec![],
            line: 0,
            text: String::new(),
        };
        let unknown = CueLine {
            start: 11,
            end: 15,
            kind: "scene_heading".to_owned(),
            hidden: vec![],
            line: 0,
            text: String::new(),
        };
        let runs = vec![
            (0..5, gpui::HighlightStyle::default()),
            (6..10, gpui::HighlightStyle::default()),
            (11..15, gpui::HighlightStyle::default()),
        ];
        let out = super::overlay_cues(runs, &[paren, dialogue, unknown], cue_style());
        assert_eq!(out[0].1.color, Some(cue_style().muted));
        assert_eq!(out[0].1.font_style, Some(gpui::FontStyle::Italic));
        // `dialogue` and a kind the studio has no rule for are both left
        // exactly as the syntax painted them — the web's `.brink-dialogue`
        // and `brink-<kind>` carry no declarations either.
        assert_eq!(out[1].1.color, None);
        assert_eq!(out[1].1.font_style, None);
        assert_eq!(out[2].1.color, None);
        assert_eq!(out[2].1.font_style, None);
    }

    #[test]
    fn no_cue_lines_leaves_every_run_untouched() {
        let runs = vec![(0..5, gpui::HighlightStyle::default())];
        assert_eq!(super::overlay_cues(runs.clone(), &[], cue_style()), runs);
    }

    #[test]
    fn plumbing_and_whole_line_comments_are_the_muted_lines() {
        let source = "INCLUDE harbour.ink\n// a note\nThe tide was out.\nEXTERNAL ring(x)\n\n  // indented\nAn INCLUDE inside prose is not one.\n";
        let muted = muted_lines(source);
        let text: Vec<&str> = muted.iter().map(|r| &source[r.clone()]).collect();
        assert_eq!(
            text,
            vec![
                "INCLUDE harbour.ink",
                "// a note",
                "EXTERNAL ring(x)",
                "  // indented",
            ],
            "prose that merely mentions INCLUDE is prose"
        );
    }

    #[test]
    fn a_fade_moves_a_colour_toward_the_background_and_stays_opaque() {
        // The renderer composites a highlight colour over the run's base
        // TEXT colour, so cutting the alpha brightens rather than dims —
        // a fade has to be computed, not asked for.
        let bg = gpui::hsla(0.0, 0.0, 0.1, 1.0);
        let fg = gpui::hsla(0.6, 0.8, 0.7, 1.0);
        let half = super::fade(fg, bg, 0.5);
        assert!((half.a - 1.0).abs() < 0.001, "a faded colour is opaque");
        assert!(half.l < fg.l && half.l > bg.l, "{half:?} sits between");
        assert_eq!(super::fade(fg, bg, 1.0), fg, "keeping all of it is a no-op");
        let gone = super::fade(fg, bg, 0.0);
        assert!(
            (gone.l - bg.l).abs() < 0.01,
            "keeping none of it is the background: {gone:?}"
        );
    }

    #[test]
    fn muting_fades_a_colour_and_leaves_everything_else_alone() {
        let source = "INCLUDE a.ink\nHello.\n";
        let muted = muted_lines(source);
        let colour = gpui::hsla(0.6, 0.5, 0.5, 1.0);
        let bg = gpui::hsla(0.0, 0.0, 0.1, 1.0);
        let style = |color| gpui::HighlightStyle {
            color: Some(color),
            ..gpui::HighlightStyle::default()
        };
        let runs = vec![(0..7, style(colour)), (14..19, style(colour))];
        let out = overlay_muted(runs, &muted, bg, MUTED_FADE);
        let faded = out[0].1.color.unwrap();
        assert!(
            faded.l < colour.l && faded.l > bg.l,
            "the INCLUDE keyword falls back toward the page: {faded:?}"
        );
        assert!(
            (faded.h - colour.h).abs() < 0.02,
            "and keeps its own colour: a comment stays comment-coloured"
        );
        assert_eq!(out[1].1.color.unwrap(), colour, "the prose is untouched");
    }

    #[test]
    fn read_fades_everything_but_the_prose_and_splits_at_its_edges() {
        // `* [Run] Away.` — the bullet and brackets are markup, `Run` and
        // `Away.` are prose; the runs below do NOT line up with the prose,
        // which is the point: an untokened gap holds both.
        let colour = gpui::hsla(0.6, 0.5, 0.5, 1.0);
        let faint = gpui::hsla(0.0, 0.0, 0.3, 1.0);
        let styled = gpui::HighlightStyle {
            color: Some(colour),
            font_weight: Some(gpui::FontWeight::BOLD),
            ..gpui::HighlightStyle::default()
        };
        let runs = vec![
            (0..3, styled),                           // `* [`
            (3..13, gpui::HighlightStyle::default()), // `Run] Away.`
        ];
        let prose = [3..6, 8..13];
        let out = overlay_read(runs, &prose, faint);
        let spans: Vec<(Range<usize>, Option<gpui::Hsla>)> =
            out.iter().map(|(r, s)| (r.clone(), s.color)).collect();
        assert_eq!(
            spans,
            vec![
                (0..3, Some(faint)),
                (3..6, None),
                (6..8, Some(faint)),
                (8..13, None),
            ],
            "markup faint, prose as it was, cut exactly at the prose edges"
        );
        assert_eq!(out[0].1.font_weight, None, "faded markup is not bold");
        let covered: usize = out.iter().map(|(r, _)| r.len()).sum();
        assert_eq!(covered, 13, "the runs still cover the asked range");
    }

    #[test]
    fn the_band_overrides_every_colour_inside_and_nothing_outside() {
        let lines = todo_lines(INK, &notes());
        let peach = gpui::Hsla {
            h: 0.1,
            s: 0.9,
            l: 0.7,
            a: 1.,
        };
        let band = (gpui::Hsla::default(), gpui::Hsla::default());
        let runs = vec![
            (
                0..5,
                gpui::HighlightStyle {
                    color: Some(peach),
                    ..Default::default()
                },
            ),
            (5..INK.len(), gpui::HighlightStyle::default()),
        ];
        let out = overlay_todo(runs, &lines, band);
        // Pieces inside the first line: "TODO:" bold, " at the top" plain ink.
        let keyword = out.iter().find(|(r, _)| *r == (0..5)).unwrap();
        assert_eq!(keyword.1.font_weight, Some(gpui::FontWeight::BOLD));
        assert_eq!(keyword.1.color, Some(band.1));
        assert_eq!(keyword.1.background_color, Some(band.0));
        let rest = out.iter().find(|(r, _)| r.start == 5).unwrap();
        assert_eq!(rest.0.end, 16, "cut at the line's end");
        assert_eq!(rest.1.font_weight, None);
        assert_eq!(rest.1.color, Some(band.1));
        // The knot header after it is untouched.
        let header = out.iter().find(|(r, _)| r.start == 16).unwrap();
        assert_eq!(header.1.background_color, None);
        assert_eq!(header.1.color, None);
        // Every byte is covered exactly once, in order.
        let mut at = 0;
        for (r, _) in &out {
            assert_eq!(r.start, at);
            at = r.end;
        }
        assert_eq!(at, INK.len());
    }
}
