//! The **Continuous view** — the project as one manuscript.
//!
//! Every file in binder order in a single scroller, a chapter break opening each,
//! scrolling straight through the boundaries
//! (`packages/studio-shell/src/continuous-view.tsx`, ruled 2026-08-26).
//!
//! ## Stacked, not concatenated — and why that survives the port
//!
//! The studio's ruling is that the view is a STACK of per-file documents,
//! not one synthetic buffer: each file keeps its own document handle, so
//! diagnostics, semantic tokens and completion stay per-file and correct.
//! The alternative needs span translation across the entire IDE surface.
//!
//! Nothing about GPUI changes that. Zed *does* have the concatenated answer
//! — `crates/multi_buffer`, which is what its project-search and diagnostics
//! views scroll through — but that is **17,589 lines** wired into Zed's own
//! buffer/language stack, not something `gpui-component`'s editor can be
//! pointed at. Writing our own lands back on the 2026-08-26 objection.
//!
//! ## The one real problem the stack introduces
//!
//! `gpui-base`'s editor computes its visible line range from **its own
//! height** (`element.rs`: `viewport_bottom = viewport_top + input_height`).
//! An editor sized to its content therefore has no viewport smaller than
//! itself, and lays out EVERY line it holds. Stack 44 of those and the whole
//! project lays out on every frame.
//!
//! So the stack is virtualised at the FILE level: GPUI's `list` element
//! (variable-height, unlike `uniform_list`) mounts only the sections near the
//! viewport. Off-screen files cost nothing; on-screen files lay out in full,
//! which is the honest residual cost of a stacked manuscript.

use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    App, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    ListAlignment, ListState, ParentElement as _, Render, SharedString, Styled as _, Subscription,
    WeakEntity, Window, div, list, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{
        Editor, EditorState, GutterStyle, Input, InputEvent, InputState, MoveDown, MoveLeft,
        MoveRight, MoveUp,
    },
    menu::{DropdownMenu as _, PopupMenuItem},
    v_flex,
};

use brink_gpui_model::query::{QueryKind, QueryResult, Scope, ScopeKind};
use gpui::StatefulInteractiveElement as _;
use gpui::{Animation, AnimationExt as _};
use gpui_component::{scroll::Scrollbar, tooltip::Tooltip};

use crate::document::{ReadCell, ReadView, manuscript_highlighter_factory};
use crate::project::{Project, ProjectEvent};
use brink_gpui_shell::icons;

/// A mounted section: its editor, and the height its file needs.
type Section = (Entity<EditorState>, f32);

/// Each mounted section's breakpoint column marks, by path, refreshed when
/// the breakpoints change (`crate::gutter`).
type Gutters = Rc<RefCell<HashMap<String, Rc<crate::gutter::Marks>>>>;

/// Where the running story has been, as the Player last said — kept so a
/// section mounted later picks it up too.
type TrailCell = Rc<RefCell<crate::player::PlayTrail>>;

/// Each mounted section's fold candidates, by path: the cell its
/// highlighter reports them from, refreshed after each analysis.
type Folds = Rc<RefCell<HashMap<String, crate::document::FoldCell>>>;

/// The fold column the kit's gutter keeps right of the line numbers
/// (`FOLD_ICON_HITBOX_WIDTH`), now that sections fold.
const FOLD_COLUMN: f32 = 18.;

/// The kit's default gap between the line numbers and the text
/// (`GutterStyle::resolve_gap`).
const GUTTER_GAP: f32 = 6.;

/// gpui-component renders the editor at `line_height: relative(1.5)` over the
/// theme's monospace size (`input/editor.rs`), so a row is exactly
/// `mono_font_size * 1.5` — 19.5px at the default 13px. Guessing 20 cost half
/// a pixel a line, which on a 1,300-line file is 650px of blank space at the
/// end of the section: the "big gap after each one".
const LINE_HEIGHT_FACTOR: f32 = 1.5;

/// gpui-component pads a multi-line input by `Size::input_py()` — 8px top and
/// bottom at the default Medium size (`sizing.rs`). Padding AROUND a section
/// reads as half a line of dead space above every file, so sections run at
/// `XSmall`, whose `input_py()` is zero, and the section is exactly its rows.
///
/// Getting this wrong is not cosmetic. A section that can scroll at all
/// swallows the wheel: `on_scroll_wheel` stops propagation only when its own
/// offset actually moved, so only an exactly-sized section lets the event
/// through to the manuscript list.
const SECTION_SIZE: gpui_component::Size = gpui_component::Size::XSmall;

/// Line-number digits every section reserves, so sections over files of
/// different lengths share one text column. Four covers any file an
/// author would keep in one piece.
const MANUSCRIPT_GUTTER_DIGITS: usize = 4;

/// Height of the chapter break that opens each file, and the space above
/// its title. Fixed, so a reveal can count rows from a section's top.
const SEPARATOR_HEIGHT: f32 = 92.0;

/// The hover bracket: its width, how far in from the text column's right
/// edge, and how far inside the first and last line it starts and ends.
const BRACKET_WIDTH: f32 = 8.;
const BRACKET_INSET: f32 = 12.;
const BRACKET_PAD: f32 = 3.;

/// How far off the NOW line counts as out of step with the story.
const NOW_SYNC: f32 = 2.;
const SEPARATOR_SPACE_ABOVE: f32 = 36.0;

/// Frames a caret move may take to be brought on screen (`reveal_caret`).
const REVEAL_TRIES: u8 = 3;

/// Rows of scroll-past-the-end, on the LAST section only.
///
/// A code editor reserves empty space below its final line —
/// `empty_bottom_height` in gpui-base's `element.rs`, which with the default
/// `scroll_beyond_last_line: None` is **half the viewport height**. Each
/// section's viewport is its whole file, so every file in the stack got half
/// its own height of blank space after it. In a manuscript that padding
/// belongs at the END of the manuscript, not after every chapter.
const TRAILING_ROWS: usize = 8;

/// A section's height before it has laid out: its file's line count, so
/// the OUTER list is the only scroller — the same arrangement as the
/// studio's. `rows()` is textarea-only in gpui-base, so the height goes on
/// the element.
///
/// Only a first guess once soft wrap is on. A section's true height is the
/// rows it shows — wrapped, less any folded — which the fork exposes as
/// `EditorState::display_row_count` (the toolkit keeps `display_map`
/// private); [`ContinuousView::remeasure_sections`] re-sizes every mounted
/// section against it on each frame, so a resize that re-wraps is caught
/// too, and a fold asks for that frame.
/// How long the scrollbar's file marks stay after the view stops moving, and
/// how long they take to come and go — the kit's own timings for its bar,
/// so the two fade together.
const MARKS_IDLE: Duration = Duration::from_secs(2);

/// How long a frame may spend measuring files for the layout cache before it
/// leaves the rest to the next (`sync_layout`).
const LAYOUT_BUDGET: Duration = Duration::from_millis(4);
const MARKS_ENTER: Duration = Duration::from_millis(300);
const MARKS_EXIT: Duration = Duration::from_millis(500);

/// A section's height: its rows, and on the last file the trailing rows.
///
/// Undersize a section and the editor gets a viewport smaller than its
/// content and starts scrolling ITSELF — the wheel then moves one file
/// instead of the manuscript, and a revealed selection drags the section
/// sideways instead of the list down.
fn section_px(rows: usize, is_last: bool, line_height: f32) -> f32 {
    let trailing = if is_last { TRAILING_ROWS } else { 0 };
    (rows + trailing) as f32 * line_height
}

/// A file's whole list item: the head room on the first, its chapter break,
/// its section, and the room after the last while a story plays.
fn item_height(
    rows: usize,
    ix: usize,
    count: usize,
    line_height: f32,
    now_head: f32,
    now_tail: f32,
) -> f32 {
    let last = ix + 1 == count;
    (if ix == 0 { now_head } else { 0. })
        + SEPARATOR_HEIGHT
        + section_px(rows, last, line_height)
        + if last { now_tail } else { 0. }
}

/// The rows file `ix` shows: the layout cache's, exact; while it is being
/// re-measured, what it last measured; before it ever has, the line count.
fn file_rows<'a>(
    layout: &crate::layout_cache::LayoutCache,
    ix: usize,
    source: impl FnOnce() -> &'a str,
) -> usize {
    layout
        .rows(ix)
        .or_else(|| layout.rows_hint(ix))
        .unwrap_or_else(|| display_rows(source()))
        .max(1)
}

/// The manuscript's list: every item measured (`measure_all`), the files
/// far from the view as blocks of their exact height; an item is provisional
/// — kept as a hint and measured again — until the layout cache has its
/// file exact (`docs/gpui-measured-layout-spec.md` §3.3). So the list knows
/// every file's height, and its wheel, scroll and anchors are right.
fn manuscript_list(
    count: usize,
    layout: &Rc<RefCell<crate::layout_cache::LayoutCache>>,
) -> ListState {
    let list = ListState::new(count, ListAlignment::Top, px(600.)).measure_all();
    let layout = layout.clone();
    list.set_item_measurement_readiness(move |ix, _| layout.borrow().is_exact(ix));
    list
}

/// The items to draw as real sections: from a screen above the top of the
/// view to two screens below it, by the items' heights.
fn near_items(heights: &[f32], top: gpui::ListOffset, view: f32) -> (usize, usize) {
    let mut start = top.item_ix.min(heights.len());
    let mut above = f32::from(top.offset_in_item);
    while start > 0 && above < view {
        start -= 1;
        above += heights[start];
    }
    let mut end = top.item_ix.min(heights.len());
    let mut below = -f32::from(top.offset_in_item);
    while end < heights.len() && below < 2. * view {
        below += heights[end];
        end += 1;
    }
    (start, end.max(top.item_ix + 1).min(heights.len().max(1)))
}

/// Rows the editor will actually draw.
///
/// NOT `str::lines()`: that drops the empty final line a trailing newline
/// creates, while the editor renders it. One row short is enough to clip the
/// file's last line AND leave the section scrollable by that row.
fn display_rows(source: &str) -> usize {
    source.split('\n').count().max(1)
}

pub struct ContinuousView {
    project: Entity<Project>,
    /// Files in binder order.
    files: Vec<String>,
    /// One editor per file, built the first time its section is mounted. A
    /// section that has never been on screen costs nothing at all.
    editors: Rc<RefCell<HashMap<String, Section>>>,
    /// Each section's edit subscription, kept alive for as long as the view
    /// is. Sections are built inside the `list` closure, which has a bare
    /// `&mut App` rather than a `Context<Self>` — `App::subscribe` is what
    /// makes an edit in a section reach the worker from there.
    section_subs: Rc<RefCell<Vec<Subscription>>>,
    list: ListState,
    /// How many sections have ever been built, and the cost of the last one.
    mounted: Rc<RefCell<(usize, f64)>>,
    /// The editor's REAL row height, once one section has laid out.
    ///
    /// `mono_font_size * 1.5` is what gpui-component asks for, but the row
    /// height it lays out with is rounded, and being a fraction of a pixel
    /// short per row is enough — over a screenful — to leave a section
    /// scrollable, which makes it swallow the wheel again. So the constant is
    /// only a first guess: the first laid-out section reports the true value
    /// through `EditorState::line_height()` and every section is re-measured.
    measured_line_height: Option<f32>,
    /// The row height the sections reported BEFORE a theme change, while
    /// they have not yet laid out at the new size: not to be adopted as
    /// the new one (`restyle`).
    stale_line_height: Option<f32>,
    /// A `(path, span)` to select once that file's section exists. Set by
    /// [`ContinuousView::reveal_span`] when the section has not been
    /// mounted yet; the list mounts it on the way there, and the next
    /// render applies the selection.
    pending_reveal: Option<(String, std::ops::Range<usize>)>,
    /// Whether the pending reveal also puts the caret there. A Player
    /// hover's peek only scrolls (decision log 2026-10-09).
    reveal_select: bool,
    /// A Player hover is showing its source: the view left NOW for it, and
    /// goes back when the pointer leaves the Player.
    peeking: bool,
    /// The Read view (W8): whether it is on, and the prose it keeps — shared
    /// with every section's highlighter.
    read: ReadCell,
    /// A handle on this entity for the sections' navigation sink, which
    /// runs from a bare `&mut App`.
    me: WeakEntity<Self>,
    focus: gpui::FocusHandle,
    /// Where the caret is: the section that last had focus, and the byte
    /// offset in it. What Writing mode's sidebar calls the current file,
    /// and what the title bar's knot › stitch is read from.
    caret: Option<(String, usize)>,
    /// The focused section's editor, observed for caret moves. Replaced
    /// whenever another section takes focus.
    caret_watch: Option<Subscription>,
    /// Each section's prose lints, and a fingerprint of the text they were
    /// checked against (`ProseCache`).
    prose: ProseCache,
    /// Parameter hints while a call is being typed, in whichever section.
    signature: crate::signature_help::SignatureHint,
    /// The find bar, while it is open (#3729).
    find: Option<crate::manuscript_find::FindBar>,
    /// Where the title bar's crumb starts: written with the window x the
    /// text starts at, each time that moves (`set_crumb_anchor`).
    crumb_anchor: Option<Rc<std::cell::Cell<Option<gpui::Pixels>>>>,
    /// The caret moved and the view has yet to check it is on screen: how
    /// many more frames may try. Set on every caret move; zeroed after
    /// layout once it is (`render`). Bounded, so a caret that can never be
    /// placed cannot keep asking for frames.
    reveal_caret: Rc<std::cell::Cell<u8>>,
    /// This view's bounds as of the last frame, measured after layout: the
    /// frame the editors' own bounds are from (they learn them as they
    /// paint). See the crumb's measurement in `render`.
    last_view: Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    /// Each file's scopes, for the pinned structure lines; asked for when a
    /// file first reaches the top of the view, dropped on each analysis.
    outlines: HashMap<String, Vec<Scope>>,
    outline_pending: std::collections::HashSet<String>,
    /// Outlines an analysis has superseded: still drawn — carried across
    /// each edit by [`crate::sticky_lines::shift_scopes`] — until the fresh
    /// one arrives, so the pinned lines never blink out while typing.
    stale_outlines: std::collections::HashSet<String>,
    /// Bumped on every edit: an outline asked for before one may describe
    /// the text before it, so its answer is dropped and asked for again.
    outline_edits: u64,
    /// What is pinned now, and what is fading out.
    pins: crate::sticky_lines::Pins,
    /// A section to focus once it exists: an arrow key crossed into a file
    /// that had not been mounted yet (`cross_file`).
    pending_focus: Option<String>,
    /// Each section's breakpoint column.
    gutters: Gutters,
    /// The pending reveal is the Player following: it lands its line on
    /// the NOW line rather than near the top.
    reveal_now: bool,
    /// The pending reveal is a block to show whole — a hovered choice and
    /// its body (decision log 2026-10-09): centred when it fits, else from
    /// its first line at the top. Its end offset.
    reveal_block: Option<usize>,
    /// The NOW line, in window coordinates, as of the last frame.
    now_y: f32,
    /// Room after the last file while a story plays, so a line near the
    /// story's end can still come up to NOW (0 when nothing plays).
    now_tail: f32,
    /// And before the first, so a line near the story's start can come
    /// down to it — the Player's head spacer, mirrored.
    now_head: f32,
    /// The running story's trail, for the sections' gutters and bands.
    trail: TrailCell,
    /// Each section's fold candidates.
    folds: Folds,
    /// Frames a reveal may wait for its section to lay out, so it can land
    /// on the line's true place (`apply_pending_reveal`).
    reveal_retries: u8,
    /// A remembered place to put back (#3689), once its file is in the
    /// list and its section has laid out — `apply_pending_anchor`.
    pending_anchor: Option<brink_gpui_shell::settings::ManuscriptAnchor>,
    anchor_retries: u8,
    /// A project is opening onto a remembered place: the manuscript is not
    /// shown until it is there. Anything painted before is somewhere else —
    /// the top, or a place estimated before the lines above have wrapped —
    /// and the author sees it jump.
    opening: bool,
    /// Write mode's scrollbar (`manuscript_scroll`): each file's item
    /// height as best known, and whether its thumb is being dragged.
    scroll_heights: Rc<RefCell<Vec<f32>>>,
    /// The heights the bar and its marks are drawn from: `scroll_heights`
    /// as of the last frame the layout cache was complete. Held while it
    /// re-measures (after a resize, say), so the bar stays up and still
    /// rather than vanishing or creeping as files are measured. Empty until
    /// the open's first complete layout.
    bar_heights: Rc<RefCell<Vec<f32>>>,
    scroll_dragging: Rc<std::cell::Cell<bool>>,
    /// The pointer is on the scrollbar's edge: the bar and its marks show.
    edge_hovered: bool,
    /// When the view last moved, and where it was then — the bar shows for
    /// a moment after.
    last_scrolled: Option<Instant>,
    last_scroll_y: f32,
    /// The view's size as of the last frame: a resize counts as moving it,
    /// as it does for the kit's bar (decision log 2026-12-03, "Resizing
    /// the window shows the scrollbar").
    last_view_size: Option<gpui::Size<gpui::Pixels>>,
    /// Whether the marks showed last frame, and how many times they have
    /// come or gone — a fresh fade each time.
    marks_shown: bool,
    marks_flips: u64,
    /// The frame that hides the bar again once the view stops moving.
    marks_timer: Option<gpui::Task<()>>,
    /// Where the author was when the Player's following first took the
    /// view (#3689 case 5, decision log 2026-12-03): what the "back to
    /// where you were" pill returns to once the Player is away.
    before_follow: Option<brink_gpui_shell::settings::ManuscriptAnchor>,
    /// The Player is put away: following has stopped, and the manuscript
    /// is the author's.
    player_away: bool,
    /// Every file's exact rows, measured without an editor
    /// (`layout_cache`), and the wrap settings the top section laid out
    /// with as of the last frame, which the cache measures with.
    layout: Rc<RefCell<crate::layout_cache::LayoutCache>>,
    /// The items drawn as real sections this frame: the view, a screen
    /// above it and two below. The rest are blocks of their exact height.
    near: Rc<std::cell::Cell<(usize, usize)>>,
    seen_wrap: Rc<RefCell<Option<gpui_component::input::WrapSettings>>>,
    /// The layout bench's numbers (`layout_trace`), taken as the view runs.
    trace: Rc<RefCell<crate::layout_trace::LayoutTrace>>,
    _subscriptions: Vec<Subscription>,
}

/// What the manuscript tells its host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManuscriptEvent {
    /// The caret moved to `offset` in `path` — or into another file.
    Caret { path: String, offset: usize },
    /// A file separator's `⋯` menu asked for something.
    File { path: String, action: FileAction },
    /// A file operation from the same menu — the Binder's, run by the
    /// studio the same way.
    Outline(crate::binder::BinderEvent),
    /// The NOW pill was pressed: back to the line the story is on, and
    /// follow it again.
    BackToNow,
}

impl gpui::EventEmitter<ManuscriptEvent> for ContinuousView {}

impl ContinuousView {
    pub fn new(project: Entity<Project>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let files = project.read(cx).files().to_vec();
        let watch = cx.subscribe_in(
            &project,
            window,
            |this, _, event: &ProjectEvent, window, cx| match event {
                ProjectEvent::Opened { .. } => {
                    this.before_follow = None;
                    this.reload(cx);
                }
                ProjectEvent::Analyzed => {
                    this.apply_tab_size(cx);
                    this.refresh_diagnostics(cx);
                    this.refresh_play_lines(cx);
                    if this.read.on.get() {
                        this.sync_prose(cx);
                    }
                    // Draft status is read off the analysis, and the
                    // outlines the pinned lines come from are now stale:
                    // kept, and asked for afresh as they are drawn.
                    this.stale_outlines = this.outlines.keys().cloned().collect();
                    cx.notify();
                }
                // The kept lints are keyed by text, which did not move, so
                // they go before every section is checked again.
                ProjectEvent::ProseOptionsChanged => {
                    this.prose.0.borrow_mut().clear();
                    this.refresh_diagnostics(cx);
                }
                // The same, for the one file the model read: its text did
                // not move, so its kept lints would otherwise stand.
                ProjectEvent::GrammarChecked { path, .. } => {
                    this.prose.0.borrow_mut().remove(path);
                    this.refresh_diagnostics(cx);
                }
                // The separators' unsaved dots.
                ProjectEvent::Saved => cx.notify(),
                ProjectEvent::BreakpointsChanged => this.refresh_gutters(cx),
                ProjectEvent::SourceChanged {
                    path,
                    origin,
                    delta,
                } => {
                    // The config holds the prose dictionary and dialect: a
                    // change there (an "Add to dictionary") moves every
                    // file's lints, though no file's text moved. The next
                    // analysis checks them all again.
                    if this.project.read(cx).is_config(path) {
                        this.prose.0.borrow_mut().clear();
                    }
                    this.outline_edits += 1;
                    if let Some(scopes) = this.outlines.get_mut(path) {
                        crate::sticky_lines::shift_scopes(scopes, delta);
                    }
                    // Writing with the Player away: the author has settled
                    // where they are, so the way back goes.
                    if this.player_away {
                        this.before_follow = None;
                    }
                    let text = gpui_component::input::Rope::from(
                        this.project
                            .read(cx)
                            .loaded_source(path)
                            .unwrap_or_default(),
                    );
                    this.layout
                        .borrow_mut()
                        .edited(path, &text, &delta.range, &delta.inserted, cx);
                    this.on_source_changed(path, *origin, delta, window, cx);
                }
                _ => {}
            },
        );
        // A theme or font-size change re-sizes every row and recolours the
        // band — in place (`restyle`), never by rebuilding the sections.
        cx.observe_global::<gpui_component::Theme>(|this, cx| this.restyle(cx))
            .detach();
        // The column's width is a setting; a change re-lays the sections,
        // and `remeasure_sections` follows their new wrapped heights.
        cx.observe_global::<brink_gpui_shell::settings::AppSettings>(|_, cx| cx.notify())
            .detach();
        let layout = Rc::new(RefCell::new(crate::layout_cache::LayoutCache::default()));
        layout.borrow_mut().reset(&files);
        let trace = Rc::new(RefCell::new({
            let mut trace = crate::layout_trace::LayoutTrace::from_env();
            trace.opened(files.len());
            trace
        }));
        Self {
            list: manuscript_list(files.len(), &layout),
            project,
            files,
            editors: Rc::new(RefCell::new(HashMap::new())),
            section_subs: Rc::new(RefCell::new(Vec::new())),
            mounted: Rc::new(RefCell::new((0, 0.0))),
            measured_line_height: None,
            stale_line_height: None,
            pending_reveal: None,
            find: None,
            reveal_select: true,
            peeking: false,
            read: std::rc::Rc::new(ReadView::default()),
            me: cx.weak_entity(),
            focus: cx.focus_handle(),
            caret: None,
            caret_watch: None,
            prose: ProseCache::default(),
            signature: crate::signature_help::SignatureHint::default(),
            crumb_anchor: None,
            reveal_caret: Rc::default(),
            last_view: Rc::default(),
            outlines: HashMap::new(),
            outline_pending: std::collections::HashSet::new(),
            stale_outlines: std::collections::HashSet::new(),
            outline_edits: 0,
            pins: crate::sticky_lines::Pins::default(),
            pending_focus: None,
            gutters: Rc::default(),
            reveal_now: false,
            reveal_block: None,
            now_y: 0.,
            now_tail: 0.,
            now_head: 0.,
            trail: Rc::default(),
            folds: Rc::default(),
            reveal_retries: 0,
            pending_anchor: None,
            anchor_retries: 0,
            opening: false,
            scroll_heights: Rc::default(),
            bar_heights: Rc::default(),
            scroll_dragging: Rc::default(),
            edge_hovered: false,
            last_scrolled: None,
            last_scroll_y: 0.,
            last_view_size: None,
            marks_shown: false,
            marks_flips: 0,
            marks_timer: None,
            before_follow: None,
            player_away: true,
            layout,
            near: Rc::default(),
            seen_wrap: Rc::default(),
            trace,
            _subscriptions: vec![watch],
        }
    }

    /// A new project invalidates every section: different files, different
    /// text, different count.
    fn reload(&mut self, cx: &mut Context<Self>) {
        self.files = self.project.read(cx).files().to_vec();
        // Each file's outline came with the files: the pins are there from
        // the first frame, not faded in once a query has waited out the
        // first analysis.
        let project = self.project.read(cx);
        self.outlines = self
            .files
            .iter()
            .filter_map(|path| Some((path.clone(), project.opened_outline(path)?.to_vec())))
            .collect();
        self.stale_outlines.clear();
        self.editors.borrow_mut().clear();
        self.section_subs.borrow_mut().clear();
        self.measured_line_height = None;
        self.stale_line_height = None;
        self.layout.borrow_mut().reset(&self.files);
        self.bar_heights.borrow_mut().clear();
        self.trace.borrow_mut().opened(self.files.len());
        self.list = manuscript_list(self.files.len(), &self.layout);
        cx.notify();
    }

    /// A theme or font-size change, applied to the sections that exist.
    ///
    /// It used to be a [`ContinuousView::reload`]: every section's editor
    /// thrown away and rebuilt. That took the caret and the focus of the one
    /// being typed in with it — ⌘= unfocused the text — and the scroll
    /// position too. Now the highlighters are reinstalled (they snapshot
    /// the theme's colours) and the row height is re-measured, so nothing
    /// the author is holding moves.
    fn restyle(&mut self, cx: &mut Context<Self>) {
        // The place, read while the sections still hold the old layout
        // (#3689): a new font size re-wraps and re-heights every row, and
        // the list's pixel offset would then point at another line.
        if self.pending_anchor.is_none()
            && let Some(place) = self.anchor(cx)
        {
            self.pending_anchor = Some(place);
            self.anchor_retries = REVEAL_TRIES;
        }
        // The gutter's red is the theme's.
        self.refresh_gutters(cx);
        let project = self.project.downgrade();
        let mut stale = None;
        for (path, (editor, _)) in self.editors.borrow().iter() {
            let fold_cell = self.folds.borrow().get(path).cloned().unwrap_or_default();
            let factory = manuscript_highlighter_factory(
                project.clone(),
                SharedString::from(path.clone()),
                fold_cell,
                self.read.clone(),
            );
            editor.update(cx, |state, cx| {
                stale = stale.or_else(|| state.line_height().map(f32::from));
                state.set_highlighter_factory(factory, cx);
            });
        }
        // Until the sections lay out at the new size they still report the
        // old row height; the guess from the theme stands in meanwhile.
        self.stale_line_height = stale;
        self.measured_line_height = None;
        cx.notify();
    }

    /// A file's text moved — in another editor, or in this section itself.
    /// Either way the section's height follows the new line count; only a
    /// change from elsewhere is applied to the section's buffer.
    fn on_source_changed(
        &mut self,
        path: &str,
        origin: Option<gpui::EntityId>,
        delta: &crate::project::SourceDelta,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((editor, _)) = self.editors.borrow().get(path).cloned() else {
            return;
        };
        // The place, read before the text moves (#3689): the item's height
        // is about to be dropped, which puts the list at the item's top, so
        // a change in the file at the top of the view would otherwise throw
        // the author back to its chapter break.
        let at_top =
            self.files.get(self.list.logical_scroll_top().item_ix) == Some(&path.to_owned());
        let mut place = if at_top { self.anchor(cx) } else { None };
        let external = origin != Some(editor.entity_id());
        if external
            && let Some(place) = place.as_mut()
            && !place.on_break
        {
            // A change from elsewhere arrives in the old text's terms: the
            // line at the top moves by what was inserted and removed above
            // it, and a line swallowed by the change lands where it was.
            let grown = delta.inserted.len() as isize - delta.removed.len() as isize;
            if delta.range.end <= place.offset {
                place.offset = place.offset.saturating_add_signed(grown);
            } else if delta.range.start < place.offset {
                place.offset = delta.range.start;
            }
        }
        if external {
            let fallback = self
                .project
                .read(cx)
                .loaded_source(path)
                .unwrap_or_default()
                .to_owned();
            editor.update(cx, |state, cx| {
                crate::document::apply_delta(state, delta, &fallback, window, cx);
            });
        }
        let Some(index) = self.files.iter().position(|f| f == path) else {
            return;
        };
        let line_height = self
            .measured_line_height
            .unwrap_or_else(|| f32::from(cx.theme().mono_font_size) * LINE_HEIGHT_FACTOR);
        let trailing = if index + 1 == self.files.len() {
            TRAILING_ROWS
        } else {
            0
        };
        let rows = editor.read(cx).display_map().display_row_count().max(1);
        let height = (rows + trailing) as f32 * line_height;
        if let Some(section) = self.editors.borrow_mut().get_mut(path) {
            section.1 = height;
        }
        // Drop the list's cached height for this one item. The place read
        // above is put back: the text above the top line may have moved.
        self.list.remeasure_items(index..index + 1);
        if let Some(place) = place {
            self.restore_anchor(place, cx);
        }
        cx.notify();
    }

    /// Scroll the manuscript to a file — what every navigation surface
    /// (binder, search, problems) ends up doing in this view, because the
    /// per-file editors do not scroll: this list does.
    pub fn reveal(&mut self, path: &str, cx: &mut Context<Self>) {
        if let Some(index) = self.files.iter().position(|f| f == path) {
            // The file's START, its chapter break. `scroll_to_reveal_
            // item` would do the least scrolling that shows any of the item,
            // which for a long file below the viewport is its last screen —
            // a Binder click then landed on the file's end.
            self.list.scroll_to(gpui::ListOffset {
                item_ix: index,
                offset_in_item: px(0.),
            });
            cx.notify();
        }
    }

    /// Scroll to a file AND select a span inside it — a definition or a
    /// reference. If the section is not mounted yet the selection is
    /// parked; the scroll mounts it and the next render applies it.
    pub fn reveal_span(
        &mut self,
        path: &str,
        span: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) {
        self.reveal(path, cx);
        // Applied from `render`, AFTER `remeasure_sections`: a section whose
        // wrapped height differs from its estimate is spliced there, and
        // `ListState::splice` zeroes the scroll offset inside the spliced
        // item — a scroll applied before that pass was thrown away by it.
        self.pending_reveal = Some((path.to_owned(), span));
        self.reveal_select = true;
        self.reveal_retries = REVEAL_TRIES;
        cx.notify();
    }

    /// Reveal a span for the Player: as [`Self::reveal_span`], with the
    /// line's top on the NOW line, level with the Player's current row.
    pub fn follow_span(
        &mut self,
        path: &str,
        span: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) {
        // The caret goes to where the followed span starts. Selecting the
        // whole span put it at the span's END, and keeping the caret in view
        // then scrolled there — for a choice point's span (first choice to
        // last, bodies between) a long way from the choices.
        self.reveal_span(path, span.start..span.start, cx);
        self.reveal_now = true;
        // Its outline, so a hover there can show a choice whole.
        self.request_outline(path, cx);
    }

    /// The Player's following: as [`Self::follow_span`], remembering where
    /// the author was the first time it takes the view.
    pub fn player_follow(
        &mut self,
        path: &str,
        span: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) {
        if self.before_follow.is_none() {
            self.before_follow = self.anchor(cx);
        }
        self.follow_span(path, span, cx);
    }

    /// The Player was put away, or brought back. Away, the manuscript stays
    /// where following left it — it does not jump back (decision log
    /// 2026-12-03) — and the "back to where you were" pill offers the
    /// author's own place.
    pub fn set_player_away(&mut self, away: bool, cx: &mut Context<Self>) {
        if self.player_away != away {
            self.player_away = away;
            cx.notify();
        }
    }

    /// The pill: back to where the author was before following took the
    /// view.
    pub fn back_to_where_you_were(&mut self, cx: &mut Context<Self>) {
        if let Some(place) = self.before_follow.take() {
            self.restore_anchor(place, cx);
        }
    }

    /// Whether the "back to where you were" pill shows, and which way the
    /// place lies: `Some(true)` below the view. Only with the Player away
    /// and the view somewhere else.
    pub(crate) fn where_you_were_is_below(&self, cx: &App) -> Option<bool> {
        if !self.player_away || self.pending_anchor.is_some() {
            return None;
        }
        let place = self.before_follow.as_ref()?;
        let here = self.anchor(cx)?;
        if here.path == place.path
            && here.on_break == place.on_break
            && (here.on_break || here.offset == place.offset)
            && (here.into - place.into).abs() < 2.
        {
            return None;
        }
        let ix = |path: &str| self.files.iter().position(|f| f == path);
        Some(match (ix(&place.path), ix(&here.path)) {
            (Some(a), Some(b)) if a != b => a > b,
            _ => (place.offset, !place.on_break) > (here.offset, !here.on_break),
        })
    }

    fn apply_pending_reveal(&mut self, cx: &mut Context<Self>) {
        let Some((path, span)) = self.pending_reveal.clone() else {
            return;
        };
        let Some((editor, _)) = self.editors.borrow().get(&path).cloned() else {
            return;
        };
        let Some(index) = self.files.iter().position(|f| f == &path) else {
            self.pending_reveal = None;
            return;
        };
        // The section does not scroll — the list does — so "show this span"
        // is a list offset: the chapter break, then the span's line as the
        // section laid it out (prose wraps, so counting newlines lands a
        // far line well short), backed off past the rows that will pin
        // above it, and one more.
        let line_height = self
            .measured_line_height
            .unwrap_or_else(|| f32::from(cx.theme().mono_font_size) * LINE_HEIGHT_FACTOR);
        let (text, y) = {
            let state = editor.read(cx);
            let text = state.value().to_string();
            let line = text
                .get(..span.start)
                .map_or(0, |before| before.matches('\n').count());
            // Its display row, wrapping and folds counted, whether or not
            // the section has laid that far — once it has laid out at all,
            // which is what gives the wrap map its width.
            let y = state
                .line_height()
                .map(|_| state.display_map().buffer_line_to_display_row(line) as f32 * line_height);
            (text, y)
        };
        let Some(y) = y else {
            // Never laid out: get it on screen, and place the line on the
            // next frame.
            if self.reveal_retries > 0 {
                self.reveal_retries -= 1;
                self.list.scroll_to(gpui::ListOffset {
                    item_ix: index,
                    offset_in_item: px(0.),
                });
                cx.notify();
            } else {
                self.pending_reveal = None;
            }
            return;
        };
        self.pending_reveal = None;
        let pinned = (self.pinned_rows_at(&path, &text, span.start) + 1) as f32 * line_height;
        let block = self.reveal_block.take();
        let reserve = match self.last_view.get() {
            // A block (a hovered choice and its body): centred in the view
            // when it fits below the pinned rows; else its first line at the
            // top, so the choice itself always stays in sight.
            Some(view) if block.is_some() => {
                self.reveal_now = false;
                let end = block.unwrap_or(span.start);
                let state = editor.read(cx);
                let last = text
                    .get(..end.min(text.len()))
                    .map_or(0, |before| before.matches('\n').count());
                let lines = text.matches('\n').count() + 1;
                let end_row = if last + 1 < lines {
                    state.display_map().buffer_line_to_display_row(last + 1)
                } else {
                    state.display_map().display_row_count()
                };
                let first = text
                    .get(..span.start)
                    .map_or(0, |before| before.matches('\n').count());
                let rows = end_row
                    .saturating_sub(state.display_map().buffer_line_to_display_row(first))
                    .max(1);
                let height = rows as f32 * line_height;
                let room = f32::from(view.size.height) - pinned;
                if height <= room {
                    pinned + (room - height) / 2.
                } else {
                    pinned
                }
            }
            Some(view) if std::mem::take(&mut self.reveal_now) => {
                self.now_y - f32::from(view.origin.y)
            }
            _ => pinned,
        };
        let offset = (self.lead(index) + SEPARATOR_HEIGHT + y - reserve).max(0.0);
        self.list.scroll_to(gpui::ListOffset {
            item_ix: index,
            offset_in_item: px(offset),
        });
        if std::mem::replace(&mut self.reveal_select, true) {
            editor.update(cx, |state, cx| {
                state.set_selected_range(span, cx);
                cx.notify();
            });
            // The caret is where the reveal put it, focused or not: the
            // sidebar and the title bar's knot › stitch follow from here.
            self.mark_find_target(&editor, cx);
            self.follow_caret(path, editor, cx);
        }
        cx.notify();
    }

    /// ⌘F in Write (#3729): open the find bar over the manuscript, or put
    /// the caret back in it. A selection on one line in the caret's section
    /// becomes the query, as a code editor's find takes it.
    fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self
            .caret
            .as_ref()
            .and_then(|(path, _)| self.section_editor(path))
            .map(|editor| editor.read(cx).selected_value().to_string())
            .filter(|text| !text.is_empty() && !text.contains('\n'));
        if self.find.is_none() {
            let input =
                cx.new(|cx| InputState::new(window, cx).placeholder("Find in manuscript\u{2026}"));
            let subscription = cx.subscribe(
                &input,
                |this: &mut Self, _, event: &InputEvent, cx| match event {
                    InputEvent::Change => this.refind(cx),
                    InputEvent::PressEnter { shift, .. } => this.step_find(*shift, cx),
                    _ => {}
                },
            );
            self.find = Some(crate::manuscript_find::FindBar {
                input,
                matches: Vec::new(),
                capped: false,
                current: None,
                error: None,
                target: None,
                _subscription: subscription,
            });
        }
        let Some(input) = self.find.as_ref().map(|find| find.input.clone()) else {
            return;
        };
        input.update(cx, |state, cx| {
            if let Some(text) = selected {
                state.set_value(text, window, cx);
            }
            state.focus(window, cx);
            state.select_all(window, cx);
        });
        self.refind(cx);
        cx.notify();
    }

    /// Run the bar's query over every file, in manuscript order, and select
    /// the first match at or after the caret.
    fn refind(&mut self, cx: &mut Context<Self>) {
        let from = self
            .caret
            .as_ref()
            .map_or((self.list.logical_scroll_top().item_ix, 0), |(path, at)| {
                (self.files.iter().position(|p| p == path).unwrap_or(0), *at)
            });
        let Some(find) = self.find.as_mut() else {
            return;
        };
        let query = find.input.read(cx).value().to_string();
        find.error = None;
        find.current = None;
        (find.matches, find.capped) = (Vec::new(), false);
        if !query.is_empty() {
            match crate::search::build_pattern(&query, crate::search::SearchOptions::default()) {
                Ok(pattern) => {
                    let project = self.project.read(cx);
                    let files = self
                        .files
                        .iter()
                        .filter_map(|path| project.loaded_source(path).map(|s| (path.as_str(), s)));
                    (find.matches, find.capped) = crate::manuscript_find::find_all(
                        files,
                        &pattern,
                        crate::search::RESULT_CAP,
                    );
                    find.current =
                        crate::manuscript_find::first_from(&find.matches, &self.files, from);
                }
                Err(error) => find.error = Some(error),
            }
        }
        self.show_find_match(cx);
        cx.notify();
    }

    /// Enter: the next match. ⇧Enter: the one before. Both wrap.
    fn step_find(&mut self, back: bool, cx: &mut Context<Self>) {
        let Some(find) = self.find.as_mut() else {
            return;
        };
        find.current = crate::manuscript_find::step(find.current, find.matches.len(), back);
        self.show_find_match(cx);
        cx.notify();
    }

    /// Select the current match in its section and scroll to it, leaving
    /// the caret in the bar.
    fn show_find_match(&mut self, cx: &mut Context<Self>) {
        let Some((path, range)) = self
            .find
            .as_ref()
            .and_then(|find| find.matches.get(find.current?))
            .cloned()
        else {
            return;
        };
        self.reveal_span(&path, range, cx);
    }

    /// While the bar is open, the section a reveal selected in draws its
    /// selection though the bar has focus.
    fn mark_find_target(&mut self, editor: &Entity<EditorState>, cx: &mut Context<Self>) {
        let Some(find) = self.find.as_mut() else {
            return;
        };
        let bar = find.input.read(cx).focus_handle(cx);
        if let Some(old) = find.target.take().filter(|old| old != editor) {
            old.update(cx, |state, cx| state.set_selection_focus(None, cx));
        }
        editor.update(cx, |state, cx| state.set_selection_focus(Some(bar), cx));
        find.target = Some(editor.clone());
    }

    /// Escape, or the bar's ×: close it, leaving the caret on the match.
    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(find) = self.find.take() else {
            return;
        };
        if let Some(target) = find.target {
            target.update(cx, |state, cx| {
                state.set_selection_focus(None, cx);
                if find.current.is_some() {
                    state.focus(window, cx);
                }
            });
        }
        cx.notify();
    }

    /// The find bar, drawn over the manuscript's top-right corner.
    fn render_find(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let find = self.find.as_ref()?;
        let theme = cx.theme();
        let (label, colour) = match &find.error {
            Some(error) => (error.clone(), theme.danger),
            None if find.input.read(cx).value().is_empty() => {
                (String::new(), theme.muted_foreground)
            }
            None => (
                crate::manuscript_find::count_label(find.current, find.matches.len(), find.capped),
                theme.muted_foreground,
            ),
        };
        Some(
            h_flex()
                .id("manuscript-find")
                .absolute()
                .top_2()
                .right(px(24.))
                .w(px(380.))
                .gap_1()
                .p_1()
                .bg(theme.popover)
                .border_1()
                .border_color(theme.border)
                .rounded(px(8.))
                .shadow_lg()
                .child(div().flex_1().child(Input::new(&find.input).small()))
                .child(div().text_xs().text_color(colour).child(label))
                .child(
                    Button::new("manuscript-find-previous")
                        .ghost()
                        .xsmall()
                        .icon(IconName::ArrowUp)
                        .tooltip("Previous match (\u{21e7}Enter)")
                        .on_click(cx.listener(|this, _, _, cx| this.step_find(true, cx))),
                )
                .child(
                    Button::new("manuscript-find-next")
                        .ghost()
                        .xsmall()
                        .icon(IconName::ArrowDown)
                        .tooltip("Next match (Enter)")
                        .on_click(cx.listener(|this, _, _, cx| this.step_find(false, cx))),
                )
                .child(
                    Button::new("manuscript-find-close")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Close)
                        .tooltip("Close (Escape)")
                        .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))),
                )
                .into_any_element(),
        )
    }

    /// Where the view is scrolled, as text (#3689): the file at the top,
    /// the line there and how far into it. Read from the laid-out section
    /// at the top, so it says what the author is looking at however the
    /// heights above it later change.
    pub fn anchor(&self, cx: &App) -> Option<brink_gpui_shell::settings::ManuscriptAnchor> {
        // A remembered place not yet put back — a session spent in Script
        // mode never lays the manuscript out — is still the place.
        if let Some(pending) = &self.pending_anchor {
            return Some(pending.clone());
        }
        let top = self.list.logical_scroll_top();
        let path = self.files.get(top.item_ix)?.clone();
        let into_item = f32::from(top.offset_in_item);
        let into_text = into_item - (self.lead(top.item_ix) + SEPARATOR_HEIGHT);
        if into_text <= 0. {
            return Some(brink_gpui_shell::settings::ManuscriptAnchor {
                path,
                offset: 0,
                into: into_item.max(0.),
                on_break: true,
            });
        }
        let (editor, _) = self.editors.borrow().get(&path).cloned()?;
        let state = editor.read(cx);
        let len = state.value().len();
        let offset = crate::sticky_lines::line_at(state, px(into_text), 0..len)?;
        let line_top = crate::sticky_lines::content_top(state, offset)?;
        Some(brink_gpui_shell::settings::ManuscriptAnchor {
            path,
            offset,
            into: (into_text - f32::from(line_top)).max(0.),
            on_break: false,
        })
    }

    /// [`Self::restore_anchor`] as a project opens: nothing of the
    /// manuscript is shown until the place is reached, so it appears there
    /// rather than at the top and then jumping.
    pub fn restore_anchor_at_open(
        &mut self,
        anchor: brink_gpui_shell::settings::ManuscriptAnchor,
        cx: &mut Context<Self>,
    ) {
        self.opening = true;
        self.restore_anchor(anchor, cx);
    }

    /// Whether the pins showing appeared with the view, unfaded, for the
    /// tests.
    #[cfg(test)]
    pub(crate) fn pins_appeared_with_the_view(&self) -> bool {
        self.pins.all_instant()
    }

    /// Whether the manuscript is held back while a project opens onto its
    /// remembered place, for the tests.
    #[cfg(test)]
    pub(crate) fn is_opening(&self) -> bool {
        self.opening
    }

    /// Put the view back on a remembered place (#3689) — on the next frames,
    /// once the file is listed and its section has laid out.
    pub fn restore_anchor(
        &mut self,
        anchor: brink_gpui_shell::settings::ManuscriptAnchor,
        cx: &mut Context<Self>,
    ) {
        self.pending_anchor = Some(anchor);
        self.anchor_retries = REVEAL_TRIES;
        cx.notify();
    }

    fn apply_pending_anchor(&mut self, cx: &mut Context<Self>) {
        let Some(anchor) = self.pending_anchor.clone() else {
            return;
        };
        // The project's files have not arrived yet: keep waiting, without
        // spending a try — this is a restore at open.
        if self.files.is_empty() {
            return;
        }
        // A restyle in flight, or nothing laid out yet to measure: the
        // sections do not report the row height a place needs. Meanwhile
        // the view goes to the place as estimated — never shown at the
        // top first and then thrown to the place a moment later.
        if self.stale_line_height.is_some() || self.measured_line_height.is_none() {
            self.place_estimated(&anchor, cx);
            cx.notify();
            return;
        }
        let Some(index) = self.files.iter().position(|f| *f == anchor.path) else {
            // The file has gone: the top is as good a place as any.
            self.pending_anchor = None;
            return;
        };
        if anchor.on_break {
            self.pending_anchor = None;
            self.list.scroll_to(gpui::ListOffset {
                item_ix: index,
                offset_in_item: px(anchor.into),
            });
            cx.notify();
            return;
        }
        let line_height = self
            .measured_line_height
            .unwrap_or_else(|| f32::from(cx.theme().mono_font_size) * LINE_HEIGHT_FACTOR);
        // The line's display row: from the layout cache once it has the
        // file exact — so the place is exact before its section has ever
        // laid out — else from the section, if it has.
        let line = self
            .project
            .read(cx)
            .loaded_source(&anchor.path)
            .and_then(|text| text.get(..anchor.offset.min(text.len())))
            .map_or(0, |before| before.matches('\n').count());
        let y = self
            .layout
            .borrow()
            .line_row(index, line)
            .or_else(|| {
                let (editor, _) = self.editors.borrow().get(&anchor.path).cloned()?;
                let state = editor.read(cx);
                state.line_height()?;
                Some(state.display_map().buffer_line_to_display_row(line))
            })
            .map(|row| row as f32 * line_height);
        let Some(y) = y else {
            // Not measured yet: bring the place on screen as estimated, so
            // the file is measured first, and place the line exactly once it is.
            if self.anchor_retries > 0 {
                self.anchor_retries -= 1;
                self.place_estimated(&anchor, cx);
                cx.notify();
            } else {
                self.pending_anchor = None;
            }
            return;
        };
        self.pending_anchor = None;
        self.list.scroll_to(gpui::ListOffset {
            item_ix: index,
            offset_in_item: px(self.lead(index) + SEPARATOR_HEIGHT + y + anchor.into),
        });
        cx.notify();
    }

    /// Scroll to a remembered place as estimated from its file's text: its
    /// line's index at the row height known so far, before the lines above
    /// it have laid out to say how they wrap. Close, and corrected to the
    /// exact place once the section has laid out.
    fn place_estimated(
        &mut self,
        anchor: &brink_gpui_shell::settings::ManuscriptAnchor,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.files.iter().position(|f| *f == anchor.path) else {
            return;
        };
        let line_height = self
            .measured_line_height
            .unwrap_or_else(|| f32::from(cx.theme().mono_font_size) * LINE_HEIGHT_FACTOR);
        let into = if anchor.on_break {
            anchor.into
        } else {
            let line = self
                .project
                .read(cx)
                .loaded_source(&anchor.path)
                .and_then(|text| text.get(..anchor.offset.min(text.len())))
                .map_or(0, |before| before.matches('\n').count());
            self.lead(index) + SEPARATOR_HEIGHT + line as f32 * line_height + anchor.into
        };
        self.list.scroll_to(gpui::ListOffset {
            item_ix: index,
            offset_in_item: px(into),
        });
    }

    /// A Player hover's peek (decision log 2026-10-09): while the view is at
    /// NOW — following, not scrolled away — show the hovered line's source
    /// on the NOW line, without moving the caret. Once peeking, further
    /// hovers follow the pointer; [`Self::end_peek`] goes back.
    pub fn peek_span(
        &mut self,
        path: &str,
        span: std::ops::Range<usize>,
        choice: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.peeking {
            if self.now_is_below(cx).is_some() {
                return;
            }
            self.peeking = true;
        }
        self.follow_span(path, span.clone(), cx);
        self.reveal_select = false;
        // A choice shows with its body (decision log 2026-10-09): the
        // outline's choice block holding its line.
        if choice {
            let text = self
                .editors
                .borrow()
                .get(path)
                .map(|(editor, _)| editor.read(cx).value().to_string());
            self.reveal_block =
                text.and_then(|text| self.choice_block_end(path, span.start, &text));
        }
    }

    /// Where the choice block holding `at` ends: the outline's innermost
    /// choice scope around it — the choice and everything downstream of it
    /// — with the blank lines after it left off. `None` before the outline
    /// arrives.
    fn choice_block_end(&self, path: &str, at: usize, text: &str) -> Option<usize> {
        let end = self
            .outlines
            .get(path)?
            .iter()
            .filter(|s| s.kind == ScopeKind::Choice)
            .filter(|s| (s.start as usize) <= at && at < s.end as usize)
            .max_by_key(|s| s.start)
            .map(|s| s.end as usize)?;
        let trimmed = text.get(..end.min(text.len()))?.trim_end().len();
        Some(trimmed.max(at + 1))
    }

    /// The pointer left the Player: back to NOW (`now`), if a peek had
    /// taken the view away.
    pub fn end_peek(
        &mut self,
        now: Option<(String, std::ops::Range<usize>)>,
        cx: &mut Context<Self>,
    ) {
        if !std::mem::take(&mut self.peeking) {
            return;
        }
        if let Some((path, span)) = now {
            self.follow_span(&path, span, cx);
            self.reveal_select = false;
        }
    }

    /// How many rows will pin above `offset` once it is near the top of
    /// the view: the file's own row, and one for each block it is inside
    /// that opened on an earlier line — a knot, a stitch and a block when
    /// the scopes have not arrived.
    fn pinned_rows_at(&self, path: &str, text: &str, offset: usize) -> usize {
        // Before the scopes arrive: room for a knot, a stitch and a block,
        // not the whole cap, or a first jump lands half a screen down.
        let Some(scopes) = self.outlines.get(path) else {
            return 1 + 3;
        };
        1 + crate::sticky_lines::rows_over(scopes, text, offset)
    }

    /// Keep the title bar's crumb over the text: `cell` gets the window x
    /// the text starts at, whenever that moves.
    pub fn set_crumb_anchor(&mut self, cell: Rc<std::cell::Cell<Option<gpui::Pixels>>>) {
        self.crumb_anchor = Some(cell);
    }

    /// Scroll the list to `y` px into the manuscript, for the tests.
    #[cfg(test)]
    pub fn scroll_list_to(&mut self, y: f32, cx: &mut Context<Self>) {
        self.list.scroll_to(gpui::ListOffset {
            item_ix: 0,
            offset_in_item: px(y),
        });
        cx.notify();
    }

    /// The pinned lines' text, for the tests.
    #[cfg(test)]
    pub fn pinned_texts(&mut self, cx: &mut Context<Self>) -> Vec<String> {
        self.pinned_lines(cx)
            .map(|(_, lines, _)| lines.into_iter().map(|l| l.text).collect())
            .unwrap_or_default()
    }

    /// Whether every pinned line but the file's carries the editor's
    /// highlighting of it, for the tests.
    #[cfg(test)]
    pub fn pinned_lines_highlighted(&mut self, cx: &mut Context<Self>) -> bool {
        self.pinned_lines(cx).is_some_and(|(_, lines, _)| {
            lines
                .iter()
                .filter(|l| l.kind != crate::sticky_lines::PinKind::File)
                .all(|l| l.styles.iter().any(|(_, style)| style.color.is_some()))
        })
    }

    /// The pinned rows' pushes, for the tests.
    #[cfg(test)]
    pub fn pinned_pushes(&mut self, cx: &mut Context<Self>) -> Vec<f32> {
        self.pinned_lines(cx)
            .map(|(_, _, pushes)| pushes.into_iter().map(f32::from).collect())
            .unwrap_or_default()
    }

    /// A section's laid-out row height, for the tests.
    #[cfg(test)]
    pub fn row_height(&self, path: &str, cx: &App) -> Option<f32> {
        let (editor, _) = self.editors.borrow().get(path).cloned()?;
        editor.read(cx).line_height().map(f32::from)
    }

    /// The file at the top of the view, for the tests.
    #[cfg(test)]
    pub fn current_or_top_file(&self) -> Option<String> {
        self.files
            .get(self.list.logical_scroll_top().item_ix)
            .cloned()
    }

    /// The list's visible area in window coordinates, for the tests.
    #[cfg(test)]
    pub fn viewport(&self) -> gpui::Bounds<gpui::Pixels> {
        self.list.viewport_bounds()
    }

    /// An arrow key at the edge of a file: off its first or last row, or
    /// past its first or last character, the caret carries on into the
    /// neighbouring file — the manuscript reads as one text, so it moves as
    /// one (maintainer, 2026-10-07). Keeps its column across Up and Down.
    /// `false` when the key is the section's own business: not at an edge,
    /// a selection to collapse, a completion or code-action menu open, or
    /// no file beyond.
    fn cross_file(&mut self, dir: Cross, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((path, editor)) = self
            .editors
            .borrow()
            .iter()
            .find(|(_, (editor, _))| editor.read(cx).focus_handle(cx).is_focused(window))
            .map(|(path, (editor, _))| (path.clone(), editor.clone()))
        else {
            return false;
        };
        let state = editor.read(cx);
        if !state.selected_range().is_empty()
            || state.completion_menu_state().open
            || state.code_action_menu_state().open
        {
            return false;
        }
        let text = state.value();
        let (cursor, len) = (state.cursor(), text.len());
        let row = |offset: usize| state.range_to_bounds(&(offset..offset)).map(|b| b.top());
        let at_edge = match dir {
            Cross::Left => cursor == 0,
            Cross::Right => cursor == len,
            Cross::Up => row(cursor).is_some() && row(cursor) == row(0),
            Cross::Down => row(cursor).is_some() && row(cursor) == row(len),
        };
        if !at_edge {
            return false;
        }
        let Some(index) = self.files.iter().position(|f| *f == path) else {
            return false;
        };
        let target = match dir {
            Cross::Up | Cross::Left => index.checked_sub(1),
            Cross::Down | Cross::Right => Some(index + 1),
        };
        let Some(target) = target.and_then(|i| self.files.get(i)).cloned() else {
            return false;
        };
        let column = text[crate::sticky_lines::line_start(&text, cursor)..cursor]
            .chars()
            .count();
        let mounted = self.editors.borrow().get(&target).map(|(e, _)| e.clone());
        let target_text = match &mounted {
            Some(editor) => editor.read(cx).value().to_string(),
            None => self
                .project
                .read(cx)
                .loaded_source(&target)
                .unwrap_or_default()
                .to_owned(),
        };
        // The same column on the line it lands on, or that line's end.
        let on_line = |start: usize| {
            let line = &target_text[start..];
            let line = &line[..line.find('\n').unwrap_or(line.len())];
            start
                + line
                    .char_indices()
                    .nth(column)
                    .map_or(line.len(), |(at, _)| at)
        };
        let offset = match dir {
            Cross::Left => target_text.len(),
            Cross::Right => 0,
            Cross::Up => on_line(crate::sticky_lines::line_start(
                &target_text,
                target_text.len(),
            )),
            Cross::Down => on_line(0),
        };
        match mounted {
            Some(editor) => {
                let handle = editor.read(cx).focus_handle(cx);
                editor.update(cx, |state, cx| state.set_selected_range(offset..offset, cx));
                window.focus(&handle, cx);
                self.follow_caret(target, editor, cx);
            }
            None => {
                self.pending_focus = Some(target.clone());
                self.reveal_span(&target, offset..offset, cx);
            }
        }
        true
    }

    /// Re-read every section's knot and stitch lines for its gutter's ▶,
    /// its fold candidates and its value chips.
    fn refresh_play_lines(&mut self, cx: &mut Context<Self>) {
        let editors: Vec<(String, Entity<EditorState>)> = self
            .editors
            .borrow()
            .iter()
            .map(|(path, (editor, _))| (path.clone(), editor.clone()))
            .collect();
        for (path, editor) in editors {
            if let Some(marks) = self.gutters.borrow().get(&path).cloned() {
                crate::gutter::refresh_headers(&marks, &editor, &self.project, &path, cx);
            }
            if let Some(cell) = self.folds.borrow().get(&path).cloned() {
                crate::document::request_folds(&self.project, &path, &editor, &cell, cx);
            }
            crate::document::request_inlays(&self.project, &path, &editor, false, cx);
        }
    }

    /// Take the running story's trail, and redraw each mounted section
    /// whose part of it changed.
    pub(crate) fn set_trail(&mut self, trail: crate::player::PlayTrail, cx: &mut Context<Self>) {
        if *self.trail.borrow() == trail {
            return;
        }
        *self.trail.borrow_mut() = trail;
        let editors: Vec<(String, Entity<EditorState>)> = self
            .editors
            .borrow()
            .iter()
            .map(|(path, (editor, _))| (path.clone(), editor.clone()))
            .collect();
        for (path, editor) in editors {
            let Some(marks) = self.gutters.borrow().get(&path).cloned() else {
                continue;
            };
            let lines = crate::gutter::trail_in(
                &self.trail.borrow(),
                &path,
                editor.read(cx).value().as_ref(),
            );
            if marks.set_trail(lines) {
                editor.update(cx, |_, cx| cx.notify());
            }
        }
        // Passed-by choices fade through the sections' highlighters, which
        // read them from the Read cell they already share.
        {
            let trail = self.trail.borrow();
            let mut passed: std::collections::BTreeMap<String, Vec<std::ops::Range<usize>>> =
                std::collections::BTreeMap::new();
            for loc in &trail.not_taken {
                let Some(text) = self.project.read(cx).loaded_source(&loc.path) else {
                    continue;
                };
                let start = text
                    .get(..(loc.start as usize).min(text.len()))
                    .and_then(|before| before.rfind('\n'))
                    .map_or(0, |at| at + 1);
                let end = text
                    .get(loc.start as usize..)
                    .and_then(|after| after.find('\n'))
                    .map_or(text.len(), |at| loc.start as usize + at);
                passed.entry(loc.path.clone()).or_default().push(start..end);
            }
            *self.read.not_taken.borrow_mut() = passed;
        }
        for (editor, _) in self.editors.borrow().values() {
            editor.update(cx, |_, cx| cx.notify());
        }
        // The hover bracket and the `chosen` labels are drawn here, over
        // the sections.
        cx.notify();
    }

    /// What sits above a section's separator inside its list item: the
    /// head room, for the first file while a story plays; nothing else.
    fn lead(&self, index: usize) -> f32 {
        if index == 0 { self.now_head } else { 0. }
    }

    /// Whether the manuscript has drifted off NOW — the line the story is
    /// on, or the choices it is offering — and which way it lies:
    /// `Some(true)` below the NOW line, `Some(false)` above, `None` in
    /// sync (or nothing playing). Any scroll at all desyncs it (decision
    /// log 2026-10-09); a hover's peek or a reveal in flight does not
    /// count.
    pub(crate) fn now_is_below(&self, cx: &App) -> Option<bool> {
        if self.peeking || self.pending_reveal.is_some() {
            return None;
        }
        let loc = self.trail.borrow().now.clone()?;
        let index = self.files.iter().position(|f| *f == loc.path)?;
        match self.list.bounds_for_item(index) {
            Some(item) => {
                let (editor, _) = self.editors.borrow().get(&loc.path).cloned()?;
                let state = editor.read(cx);
                let line_height = f32::from(state.line_height()?);
                let text = state.value();
                let line = text
                    .get(..(loc.start as usize).min(text.len()))
                    .map_or(0, |before| before.matches('\n').count());
                let top = f32::from(item.top())
                    + self.lead(index)
                    + SEPARATOR_HEIGHT
                    + state.display_map().buffer_line_to_display_row(line) as f32 * line_height;
                let off = top - self.now_y;
                (off.abs() > NOW_SYNC).then_some(off > 0.)
            }
            None => Some(index > self.list.logical_scroll_top().item_ix),
        }
    }

    /// The top of the line the story is on, in window coordinates, where
    /// its section is laid out.
    #[cfg(test)]
    pub(crate) fn active_line_top(&self, cx: &App) -> Option<f32> {
        let loc = self.trail.borrow().active.clone()?;
        self.offset_top(&loc.path, loc.start, cx)
    }

    /// The top of the line holding `offset` in `path`, in window
    /// coordinates, where its section is laid out.
    #[cfg(test)]
    pub(crate) fn offset_top(&self, path: &str, offset: u32, cx: &App) -> Option<f32> {
        let loc = brink_gpui_model::query::Location {
            path: path.to_owned(),
            start: offset,
            end: offset,
        };
        let index = self.files.iter().position(|f| *f == loc.path)?;
        let item = self.list.bounds_for_item(index)?;
        let (editor, _) = self.editors.borrow().get(&loc.path).cloned()?;
        let state = editor.read(cx);
        let line_height = f32::from(state.line_height()?);
        let text = state.value();
        let line = text
            .get(..(loc.start as usize).min(text.len()))
            .map_or(0, |before| before.matches('\n').count());
        Some(
            f32::from(item.top())
                + self.lead(index)
                + SEPARATOR_HEIGHT
                + state.display_map().buffer_line_to_display_row(line) as f32 * line_height,
        )
    }

    /// Whether `path`'s outline (its scopes) has arrived.
    #[cfg(test)]
    pub(crate) fn has_outline_for_test(&self, path: &str) -> bool {
        self.outlines.contains_key(path)
    }

    /// This view's top and bottom, in window coordinates, as last laid out.
    #[cfg(test)]
    pub(crate) fn view_bounds_for_test(&self) -> Option<(f32, f32)> {
        self.last_view
            .get()
            .map(|v| (f32::from(v.top()), f32::from(v.bottom())))
    }

    /// `path`'s section editor, once mounted.
    #[cfg(test)]
    pub(crate) fn editor_for_test(&self, path: &str) -> Option<Entity<EditorState>> {
        self.editors
            .borrow()
            .get(path)
            .map(|(editor, _)| editor.clone())
    }

    /// Where the caret is in `path`'s section.
    #[cfg(test)]
    pub(crate) fn caret_in(&self, path: &str, cx: &App) -> Option<usize> {
        let (editor, _) = self.editors.borrow().get(path).cloned()?;
        Some(editor.read(cx).cursor())
    }

    /// Scroll the manuscript by `by` pixels — the test's stand-in for the
    /// author scrolling away.
    #[cfg(test)]
    pub(crate) fn scroll_by(&mut self, by: f32, cx: &mut Context<Self>) {
        self.list.scroll_by(px(by));
        cx.notify();
    }

    /// The canvas's "next" line state: a dashed outline round the line ▶
    /// plays next — a promise, not a fact, so drawn and not filled. Across
    /// the text column, over the line's rows (wrapped ones counted). In
    /// this view's own coordinates.
    fn next_outline(&self, column: Option<gpui::Pixels>, cx: &App) -> Option<gpui::AnyElement> {
        let (path, line1) = self.trail.borrow().next.clone()?;
        let index = self.files.iter().position(|f| *f == path)?;
        let (editor, _) = self.editors.borrow().get(&path).cloned()?;
        let state = editor.read(cx);
        let line_height = f32::from(state.line_height()?);
        let line = (line1 as usize).checked_sub(1)?;
        let lines = state.value().matches('\n').count() + 1;
        let top_row = state.display_map().buffer_line_to_display_row(line);
        let end_row = if line + 1 < lines {
            state.display_map().buffer_line_to_display_row(line + 1)
        } else {
            state.display_map().display_row_count()
        };
        let item = self.list.bounds_for_item(index)?;
        let view = self.last_view.get()?;
        let top = f32::from(item.top() - view.top())
            + self.lead(index)
            + SEPARATOR_HEIGHT
            + top_row as f32 * line_height;
        let height = end_row.saturating_sub(top_row).max(1) as f32 * line_height;
        let width = f32::from(view.size.width);
        let (left, right) = match column {
            Some(c) if f32::from(c) < width => {
                ((width - f32::from(c)) / 2., (width + f32::from(c)) / 2.)
            }
            _ => (0., width),
        };
        let tokens = brink_gpui_shell::theme::current(cx).tokens;
        let colour = brink_gpui_shell::theme::hsla(tokens.accent).opacity(0.55);
        Some(
            div()
                .absolute()
                .left(px(left + 2.))
                .top(px(top + 1.))
                .w(px((right - left - 4.).max(0.)))
                .h(px((height - 2.).max(2.)))
                .border_1()
                .border_dashed()
                .rounded(px(3.))
                .border_color(colour)
                .into_any_element(),
        )
    }

    /// The canvas's Away frame, from the first pixel of drift: once the
    /// manuscript is off NOW, following is out of step, so a pill at the
    /// bottom names where NOW is — the arrow says which way — and takes you
    /// back (`BackToNow`).
    fn now_pill(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let below = self.now_is_below(cx)?;
        let loc = self.trail.borrow().now.clone()?;
        // Where it is: the file, and the knot or stitch around the line.
        let name = self.outlines.get(&loc.path).and_then(|scopes| {
            let around = scopes
                .iter()
                .filter(|s| matches!(s.kind, ScopeKind::Knot | ScopeKind::Stitch))
                .filter(|s| s.start <= loc.start && loc.start < s.end)
                .max_by_key(|s| s.start)?;
            let source = self.project.read(cx).loaded_source(&loc.path)?;
            let header = source.get(around.start as usize..)?.lines().next()?;
            let name = header.trim().trim_matches('=').trim();
            Some(name.split_whitespace().next().unwrap_or(name).to_owned())
        });
        let file = loc.path.rsplit('/').next().unwrap_or(&loc.path).to_owned();
        let label = match name {
            Some(name) => format!("{file} · {name}"),
            None => file,
        };
        let theme = cx.theme();
        let (accent, fg, card, on_accent) = (
            theme.primary,
            theme.foreground,
            theme.secondary,
            theme.background,
        );
        Some(
            h_flex()
                .absolute()
                .left_0()
                .right_0()
                .bottom(px(22.))
                .justify_center()
                .child(
                    h_flex()
                        .id("manuscript-now")
                        .h(px(34.))
                        .px(px(14.))
                        .gap(px(10.))
                        .items_center()
                        .rounded_full()
                        .border_1()
                        .border_color(accent)
                        .bg(card)
                        .shadow_lg()
                        .text_sm()
                        .text_color(fg)
                        .cursor_pointer()
                        .child(
                            div()
                                .h(px(18.))
                                .px(px(6.))
                                .rounded_full()
                                .bg(accent)
                                .text_color(on_accent)
                                .text_size(px(10.))
                                .font_weight(gpui::FontWeight::BOLD)
                                .flex()
                                .items_center()
                                .child("NOW"),
                        )
                        .child(label)
                        .child(
                            gpui_component::Icon::new(if below {
                                gpui_component::IconName::ArrowDown
                            } else {
                                gpui_component::IconName::ArrowUp
                            })
                            .size(px(14.))
                            .text_color(accent),
                        )
                        .on_click(cx.listener(|_, _: &gpui::ClickEvent, _, cx| {
                            cx.emit(ManuscriptEvent::BackToNow);
                        })),
                )
                .into_any_element(),
        )
    }

    /// Each file's item height, for the scrollbar (`manuscript_scroll`)
    /// and for which files are drawn as sections (`near`): laid out this
    /// frame, its real height; otherwise the height its placeholder takes,
    /// which is the list's own measurement of it — exact once the layout
    /// cache is. Then the files near the view, from those heights.
    fn refresh_scroll_heights(&self, cx: &App) {
        let line_height = self
            .measured_line_height
            .unwrap_or_else(|| f32::from(cx.theme().mono_font_size) * LINE_HEIGHT_FACTOR);
        let count = self.files.len();
        let project = self.project.read(cx);
        let layout = self.layout.borrow();
        let heights: Vec<f32> = self
            .files
            .iter()
            .enumerate()
            .map(|(ix, path)| {
                if let Some(bounds) = self.list.bounds_for_item(ix) {
                    return f32::from(bounds.size.height);
                }
                let rows = file_rows(&layout, ix, || {
                    project.loaded_source(path).unwrap_or_default()
                });
                item_height(rows, ix, count, line_height, self.now_head, self.now_tail)
            })
            .collect();
        let view = self
            .last_view
            .get()
            .map_or(800., |v| f32::from(v.size.height));
        self.near
            .set(near_items(&heights, self.list.logical_scroll_top(), view));
        let mut bar = self.bar_heights.borrow_mut();
        if layout.is_complete() {
            bar.clone_from(&heights);
        } else if bar.len() != count {
            bar.clear();
        }
        *self.scroll_heights.borrow_mut() = heights;
    }

    /// Bring the layout cache up to date: the wrap settings and folds the
    /// sections have, then a frame's share of measuring, nearest the view
    /// first. Another frame is asked for while files remain.
    fn sync_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut layout = self.layout.borrow_mut();
        let mut trace = self.trace.borrow_mut();
        if let Some(settings) = self.seen_wrap.borrow().clone()
            && layout.set_settings(settings)
        {
            trace.settings_changed(Instant::now());
        }
        for (path, (editor, _)) in self.editors.borrow().iter() {
            layout.set_folds(path, editor.read(cx).display_map().folded_ranges());
        }
        if !layout.is_complete() {
            let order = crate::layout_cache::nearest_first(
                self.list.logical_scroll_top().item_ix,
                self.files.len(),
            );
            let project = self.project.clone();
            let started = Instant::now();
            let remaining = layout.step(
                order,
                LAYOUT_BUDGET,
                |path, cx| {
                    gpui_component::input::Rope::from(
                        project.read(cx).loaded_source(path).unwrap_or_default(),
                    )
                },
                cx,
            );
            trace.measured(started.elapsed());
            if remaining {
                window.request_animation_frame();
            }
        }
        trace.complete(layout.is_complete(), Instant::now());
        // The list re-measures exactly the files whose rows moved, keeping
        // its place (the offset into the top item included).
        match layout.take_changed() {
            None => self.list.remeasure_items(0..self.files.len()),
            Some(changed) => {
                for ix in changed {
                    self.list.remeasure_items(ix..ix + 1);
                }
            }
        }
    }

    /// Hold the scrollbar's thumb at `fraction` of the way down, or let it
    /// go with `None`, as a drag on it does, for the tests.
    #[cfg(test)]
    pub(crate) fn thumb_drag_for_test(&self, fraction: Option<f32>) {
        use gpui_component::scroll::ScrollbarHandle as _;
        let scroll = crate::manuscript_scroll::ManuscriptScroll {
            list: self.list.clone(),
            heights: self.bar_heights.clone(),
            dragging: self.scroll_dragging.clone(),
        };
        match fraction {
            Some(fraction) => {
                if !self.scroll_dragging.get() {
                    scroll.start_drag();
                }
                let y = scroll.total() * fraction;
                scroll.set_offset(gpui::point(gpui::px(0.), gpui::px(-y)));
            }
            None => scroll.end_drag(),
        }
    }

    /// The layout bench's records so far, for the tests.
    #[cfg(test)]
    pub(crate) fn layout_trace_for_test(&self) -> Vec<crate::layout_trace::TraceRecord> {
        self.trace.borrow().records().to_vec()
    }

    /// When the marks last counted the view as moving, for the tests.
    #[cfg(test)]
    pub(crate) fn last_scrolled_for_test(&self) -> Option<Instant> {
        self.last_scrolled
    }

    /// The layout cache, for the tests: whether it is complete, and each
    /// file's rows.
    #[cfg(test)]
    pub(crate) fn layout_for_test(&self) -> (bool, Vec<Option<usize>>) {
        let rows = (0..self.files.len())
            .map(|ix| self.layout.borrow().rows(ix))
            .collect();
        (self.layout.borrow().is_complete(), rows)
    }

    /// A mounted, laid-out section's rows, and the display row each of
    /// `lines` starts on, as its editor has them, for the tests.
    #[cfg(test)]
    pub(crate) fn section_rows_for_test(
        &self,
        path: &str,
        lines: &[usize],
        cx: &App,
    ) -> Option<(usize, Vec<usize>)> {
        let (editor, _) = self.editors.borrow().get(path).cloned()?;
        let state = editor.read(cx);
        state.line_height()?;
        let map = state.display_map();
        let starts = lines
            .iter()
            .map(|&line| map.buffer_line_to_display_row(line))
            .collect();
        Some((map.display_row_count(), starts))
    }

    /// Fold or unfold the section of `path` at `line`, for the tests: the
    /// fold's candidate must have arrived.
    #[cfg(test)]
    pub(crate) fn fold_for_test(
        &self,
        path: &str,
        line: usize,
        folded: bool,
        cx: &mut App,
    ) -> bool {
        let Some((editor, _)) = self.editors.borrow().get(path).cloned() else {
            return false;
        };
        editor.update(cx, |state, cx| state.set_folded(line, folded, cx))
    }

    /// The display row `line` of file `ix` starts on, as the layout cache
    /// has it, for the tests.
    #[cfg(test)]
    pub(crate) fn layout_line_row_for_test(&self, ix: usize, line: usize) -> Option<usize> {
        self.layout.borrow().line_row(ix, line)
    }

    /// The scrollbar's marks as drawn: each run's files and the window
    /// point at its middle, for the tests.
    #[cfg(test)]
    pub(crate) fn scroll_marks_for_test(&self, cx: &App) -> Vec<(Vec<String>, (f32, f32))> {
        let viewport = self.list.viewport_bounds();
        let track = f32::from(viewport.size.height);
        let heights = self.bar_heights.borrow();
        let total = heights.iter().sum::<f32>().max(track);
        let at: Vec<f32> = crate::manuscript_scroll::starts(&heights)
            .iter()
            .map(|s| s / total * track)
            .collect();
        let stack = cx
            .try_global::<crate::manuscript_scroll::StackMarks>()
            .is_some_and(|s| s.0);
        crate::manuscript_scroll::group_marks(&at, !stack)
            .into_iter()
            .map(|run| {
                let point = (
                    f32::from(viewport.right()) - 8.,
                    f32::from(viewport.top()) + at[run.start],
                );
                (self.files[run].to_vec(), point)
            })
            .collect()
    }

    /// The name of the knot or stitch around `offset` in `path`, from its
    /// outline — what the scrollbar's drag label adds to the file.
    fn scope_name_at(&self, path: &str, offset: usize, cx: &App) -> Option<String> {
        let around = self
            .outlines
            .get(path)?
            .iter()
            .filter(|s| matches!(s.kind, ScopeKind::Knot | ScopeKind::Stitch))
            .filter(|s| (s.start as usize) <= offset && offset < s.end as usize)
            .max_by_key(|s| s.start)?;
        let source = self.project.read(cx).loaded_source(path)?;
        let header = source.get(around.start as usize..)?.lines().next()?;
        let name = header.trim().trim_matches('=').trim();
        Some(name.split_whitespace().next().unwrap_or(name).to_owned())
    }

    /// Write mode's scrollbar and the file marks on its track (decision log
    /// 2026-12-03). The bar is the kit's, driven through
    /// [`crate::manuscript_scroll::ManuscriptScroll`]; the marks are drawn
    /// over its track and come and go with it. A mark names its file on
    /// hover and goes to the file's chapter break on a press; while the
    /// thumb is dragged, a label beside it names the file (and knot) under
    /// it.
    fn scrollbar(&mut self, opening: bool, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        use crate::manuscript_scroll::{ManuscriptScroll, StackMarks, group_marks, marks_visible};
        // Shown once every file is measured, so neither the thumb nor the
        // marks move as files are measured (decision log 2026-12-03); and
        // through a re-measure, on the last complete layout's heights.
        if opening || self.files.is_empty() || self.bar_heights.borrow().is_empty() {
            return Vec::new();
        }
        let scroll = ManuscriptScroll {
            list: self.list.clone(),
            heights: self.bar_heights.clone(),
            dragging: self.scroll_dragging.clone(),
        };
        // The view moved: the marks show, and a frame after the idle hold
        // puts them away again.
        let y = scroll.scrolled();
        let view_size = self.list.viewport_bounds().size;
        let resized = self
            .last_view_size
            .replace(view_size)
            .is_some_and(|last| last != view_size);
        if resized || (y - self.last_scroll_y).abs() > 0.5 {
            self.last_scroll_y = y;
            self.last_scrolled = Some(Instant::now());
            self.marks_timer = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(MARKS_IDLE + Duration::from_millis(20))
                    .await;
                let _ = this.update(cx, |_, cx| cx.notify());
            }));
        }
        let dragging = self.scroll_dragging.get();
        let visible = marks_visible(
            cx.theme().scrollbar_mode,
            self.edge_hovered,
            dragging,
            self.last_scrolled.map(|at| at.elapsed()),
            MARKS_IDLE,
        );
        if visible != self.marks_shown {
            self.marks_shown = visible;
            self.marks_flips += 1;
        }

        let track = f32::from(self.list.viewport_bounds().size.height);
        let total = scroll.total().max(track);
        let at: Vec<f32> = scroll.starts().iter().map(|s| s / total * track).collect();
        let stack = cx.try_global::<StackMarks>().is_some_and(|s| s.0);
        let top = self.list.logical_scroll_top().item_ix;
        // Where the kit draws the thumb: a mark under it does not take the
        // press meant for the thumb.
        let thumb = (track / total * track).clamp(48f32.min(track), track);
        let thumb_top = if total > track {
            y / (total - track) * (track - thumb)
        } else {
            0.
        };
        let theme = cx.theme();
        let (muted, accent, card, border, fg) = (
            theme.muted_foreground,
            theme.primary,
            theme.secondary,
            theme.border,
            theme.foreground,
        );
        // Never shown yet: nothing to fade out.
        let marks = (visible || self.marks_flips > 0).then(|| {
            let ticks: Vec<gpui::AnyElement> = group_marks(&at, !stack)
                .into_iter()
                .map(|run| {
                    let y_mark = at[run.start];
                    let current = run.contains(&top);
                    let first = self.files[run.start].clone();
                    let label: SharedString = self.files[run.clone()].join("\n").into();
                    let tick = div()
                        .id(("manuscript-mark", run.start))
                        .absolute()
                        // Inside the track: a file at the very top or
                        // bottom keeps its whole mark.
                        .top(px((y_mark - 3.).clamp(0., (track - 6.).max(0.))))
                        .right(px(2.))
                        .w(px(12.))
                        .h(px(6.))
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .w_full()
                                .h(px(if current { 3. } else { 2. }))
                                .bg(if current { accent } else { muted }),
                        );
                    if visible && !(thumb_top..thumb_top + thumb).contains(&y_mark) {
                        tick.cursor_pointer()
                            .tooltip(move |window, cx| {
                                Tooltip::new(label.clone()).build(window, cx)
                            })
                            .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
                                this.reveal(&first, cx);
                            }))
                            .into_any_element()
                    } else {
                        tick.into_any_element()
                    }
                })
                .collect();
            let (length, showing) = if visible {
                (MARKS_ENTER, true)
            } else {
                (MARKS_EXIT, false)
            };
            div()
                .size_full()
                .children(ticks)
                .with_animation(
                    SharedString::from(format!("manuscript-marks-{}", self.marks_flips)),
                    Animation::new(length),
                    move |el, delta| el.opacity(if showing { delta } else { 1. - delta }),
                )
                .into_any_element()
        });
        let column = div()
            .id("manuscript-marks")
            .absolute()
            .top_0()
            .right_0()
            .bottom_0()
            .w(px(16.))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if this.edge_hovered != *hovered {
                    this.edge_hovered = *hovered;
                    cx.notify();
                }
            }))
            .children(marks);
        // While dragging: the file (and knot) under the thumb.
        let label = dragging
            .then(|| {
                let path = self.files.get(top)?.clone();
                let knot = self
                    .anchor(cx)
                    .filter(|a| !a.on_break && a.path == path)
                    .and_then(|a| self.scope_name_at(&path, a.offset, cx));
                let text = match knot {
                    Some(knot) => format!("{path} · {knot}"),
                    None => path,
                };
                Some(
                    div()
                        .absolute()
                        .right(px(22.))
                        .top(px(thumb_top + thumb / 2. - 12.))
                        .px(px(8.))
                        .py(px(3.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(border)
                        .bg(card)
                        .text_xs()
                        .text_color(fg)
                        .child(text)
                        .into_any_element(),
                )
            })
            .flatten();
        let mut out = vec![
            div()
                .absolute()
                .inset_0()
                .child(Scrollbar::vertical(&scroll).id("manuscript-scrollbar"))
                .into_any_element(),
            column.into_any_element(),
        ];
        out.extend(label);
        out
    }

    /// The "back to where you were" pill (#3689 case 5): with the Player
    /// away, the place the author was before following took the view, one
    /// click off. Styled as the NOW pill is.
    fn back_pill(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let below = self.where_you_were_is_below(cx)?;
        let theme = cx.theme();
        let (accent, fg, card) = (theme.primary, theme.foreground, theme.secondary);
        Some(
            h_flex()
                .absolute()
                .left_0()
                .right_0()
                .bottom(px(22.))
                .justify_center()
                .child(
                    h_flex()
                        .id("manuscript-back")
                        .h(px(34.))
                        .px(px(14.))
                        .gap(px(10.))
                        .items_center()
                        .rounded_full()
                        .border_1()
                        .border_color(accent)
                        .bg(card)
                        .shadow_lg()
                        .text_sm()
                        .text_color(fg)
                        .cursor_pointer()
                        .child("Back to where you were")
                        .child(
                            gpui_component::Icon::new(if below {
                                gpui_component::IconName::ArrowDown
                            } else {
                                gpui_component::IconName::ArrowUp
                            })
                            .size(px(14.))
                            .text_color(accent),
                        )
                        .on_click(cx.listener(|this, _: &gpui::ClickEvent, _, cx| {
                            this.back_to_where_you_were(cx);
                        })),
                )
                .into_any_element(),
        )
    }

    /// A small `chosen` label just after each taken choice's line (the
    /// canvas's Choices and Across frames), where its section is laid out.
    /// In this view's own coordinates.
    fn chosen_labels(&self, cx: &App) -> Vec<gpui::AnyElement> {
        let Some(view) = self.last_view.get() else {
            return Vec::new();
        };
        let tokens = brink_gpui_shell::theme::current(cx).tokens;
        let colour = brink_gpui_shell::theme::hsla(tokens.symbol_knot);
        let trail = self.trail.borrow();
        let mut seen = std::collections::BTreeSet::new();
        trail
            .chosen
            .iter()
            .filter(|loc| seen.insert((loc.path.clone(), loc.start)))
            .filter_map(|loc| {
                let (editor, _) = self.editors.borrow().get(&loc.path).cloned()?;
                let state = editor.read(cx);
                let text = state.value();
                let end = text
                    .get(loc.start as usize..)
                    .and_then(|after| after.find('\n'))
                    .map_or(text.len(), |at| loc.start as usize + at);
                let at = state.range_to_bounds(&(end..end))?;
                if at.bottom() < view.top() || at.top() > view.bottom() {
                    return None;
                }
                Some(
                    div()
                        .absolute()
                        .left(at.left() - view.left() + px(12.))
                        .top(at.top() - view.top())
                        .h(at.size.height)
                        .flex()
                        .items_center()
                        .text_size(px(11.))
                        .text_color(colour)
                        .child("chosen")
                        .into_any_element(),
                )
            })
            .collect()
    }

    /// The buffer lines, first and last, the bracket for `loc` spans. A
    /// choice brackets its whole block — the choice and what follows it
    /// (decision log 2026-10-09) — a story line just its own lines.
    fn bracket_lines(
        &self,
        loc: &brink_gpui_model::query::Location,
        choice: bool,
        text: &str,
    ) -> (usize, usize) {
        let line_of = |at: usize| {
            text.get(..at.min(text.len()))
                .map_or(0, |before| before.matches('\n').count())
        };
        let start = loc.start as usize;
        let end = if choice {
            self.choice_block_end(&loc.path, start, text)
                .unwrap_or(loc.end as usize)
        } else {
            loc.end as usize
        };
        (line_of(start), line_of(end.saturating_sub(1).max(start)))
    }

    /// [`Self::bracket_lines`] for the row under the pointer, if any.
    #[cfg(test)]
    pub(crate) fn bracket_lines_for_test(&self, cx: &App) -> Option<(usize, usize)> {
        let (loc, choice) = self.trail.borrow().hover.clone()?;
        let (editor, _) = self.editors.borrow().get(&loc.path).cloned()?;
        let text = editor.read(cx).value().to_string();
        Some(self.bracket_lines(&loc, choice, &text))
    }

    /// The bracket beside the source lines of the Player row under the
    /// pointer (decision log 2026-10-09, the canvas's glue bracket put to a
    /// wider use): on the text column's right edge, from the first line's
    /// top to the last line's bottom (wrapped rows counted), in the accent —
    /// or the choice colour for a choice. In this view's own coordinates.
    fn hover_bracket(&self, column: Option<gpui::Pixels>, cx: &App) -> Option<gpui::AnyElement> {
        let (loc, choice) = self.trail.borrow().hover.clone()?;
        let index = self.files.iter().position(|f| *f == loc.path)?;
        let (editor, _) = self.editors.borrow().get(&loc.path).cloned()?;
        let state = editor.read(cx);
        let line_height = f32::from(state.line_height()?);
        let text = state.value();
        let (first, last) = self.bracket_lines(&loc, choice, &text);
        let top_row = state.display_map().buffer_line_to_display_row(first);
        let lines = text.matches('\n').count() + 1;
        let end_row = if last + 1 < lines {
            state.display_map().buffer_line_to_display_row(last + 1)
        } else {
            state.display_map().display_row_count()
        };
        let item = self.list.bounds_for_item(index)?;
        let view = self.last_view.get()?;
        let top = f32::from(item.top() - view.top())
            + self.lead(index)
            + SEPARATOR_HEIGHT
            + top_row as f32 * line_height;
        let height = (end_row.saturating_sub(top_row)).max(1) as f32 * line_height;
        let width = f32::from(view.size.width);
        let right = match column {
            Some(c) if f32::from(c) < width => (width + f32::from(c)) / 2.,
            _ => width,
        };
        let tokens = brink_gpui_shell::theme::current(cx).tokens;
        let colour = brink_gpui_shell::theme::hsla(if choice {
            tokens.symbol_knot
        } else {
            tokens.accent
        });
        Some(
            div()
                .absolute()
                .left(px(right - BRACKET_INSET - BRACKET_WIDTH))
                .top(px(top + BRACKET_PAD))
                .h(px((height - 2. * BRACKET_PAD).max(4.)))
                .w(px(BRACKET_WIDTH))
                .border_2()
                .border_l_0()
                .rounded_r(px(6.))
                .border_color(colour)
                .into_any_element(),
        )
    }

    /// Read every section's breakpoints afresh and redraw its gutter.
    fn refresh_gutters(&mut self, cx: &mut Context<Self>) {
        let editors: Vec<(String, Entity<EditorState>)> = self
            .editors
            .borrow()
            .iter()
            .map(|(path, (editor, _))| (path.clone(), editor.clone()))
            .collect();
        for (path, editor) in editors {
            if let Some(marks) = self.gutters.borrow().get(&path) {
                marks.refresh(self.project.read(cx), &path, cx);
            }
            editor.update(cx, |_, cx| cx.notify());
        }
    }

    /// Ask the worker for a file's outline, unless it is held or asked for.
    fn request_outline(&mut self, path: &str, cx: &mut Context<Self>) {
        let fresh = self.outlines.contains_key(path) && !self.stale_outlines.contains(path);
        if fresh || !self.outline_pending.insert(path.to_owned()) {
            return;
        }
        let query = self.project.read(cx).query(
            QueryKind::Scopes {
                path: path.to_owned(),
            },
            cx,
        );
        let path = path.to_owned();
        let edits = self.outline_edits;
        cx.spawn(async move |this, cx| {
            let answer = query.await;
            let _ = this.update(cx, |this, cx| {
                this.outline_pending.remove(&path);
                if let Ok(QueryResult::Scopes(found)) = answer {
                    if this.outline_edits != edits && this.outlines.contains_key(&path) {
                        // Overtaken by an edit: keep the shifted one.
                        this.stale_outlines.insert(path);
                        cx.notify();
                        return;
                    }
                    this.stale_outlines.remove(&path);
                    this.outlines.insert(path, found);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The knot and stitch lines to pin at the top of the view: the file
    /// whose section is there, and the headers above its top line. `None`
    /// while that file's chapter break is still on screen.
    fn pinned_lines(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<(
        String,
        Vec<crate::sticky_lines::PinnedLine>,
        Vec<gpui::Pixels>,
    )> {
        let top = self.list.logical_scroll_top();
        let path = self.files.get(top.item_ix)?.clone();
        let into_text = top.offset_in_item - px(self.lead(top.item_ix) + SEPARATOR_HEIGHT);
        if into_text <= px(0.) {
            return None;
        }
        self.request_outline(&path, cx);
        let symbols = self.outlines.get(&path).map_or(&[][..], Vec::as_slice);
        let (editor, _) = self.editors.borrow().get(&path).cloned()?;
        let state = editor.read(cx);
        let len = state.value().len();
        // The file's own row, on top: its chapter break, pinned once that
        // has scrolled away, and pushed off by the next file's.
        let file = crate::sticky_lines::PinnedLine {
            offset: 0,
            line: 0,
            text: path.clone(),
            kind: crate::sticky_lines::PinKind::File,
            styles: Vec::new(),
            end: len,
        };
        let (pinned, pushes) =
            crate::sticky_lines::pin(state, symbols, into_text, 0..len, Some(file))?;
        Some((path, pinned, pushes))
    }

    /// Where the pinned lines sit and in what face: over the text column,
    /// in the sections' own rows.
    fn pinned_geometry(&self, path: &str, cx: &App) -> Option<crate::sticky_lines::Geometry> {
        let (editor, _) = self.editors.borrow().get(path).cloned()?;
        let state = editor.read(cx);
        // The start of any line drawn this frame is at the text's left
        // edge; the file's first line may be above the view, and not laid
        // out. The first visible offset itself need not start a line
        // (#3726), so its line's start.
        let first = state.visible_offset_range()?.start;
        let first = crate::sticky_lines::line_start(&state.value(), first);
        let text_left = state.range_to_bounds(&(first..first))?.left();
        let column = state.input_bounds();
        let view_left = self.list.viewport_bounds().left();
        let theme = cx.theme();
        Some(crate::sticky_lines::Geometry {
            text_left: text_left - view_left,
            column: (column.left() - view_left, column.size.width),
            line_height: px(self
                .measured_line_height
                .unwrap_or_else(|| f32::from(theme.mono_font_size) * LINE_HEIGHT_FACTOR)),
            font: if self.read.on.get() {
                theme.font_family.clone()
            } else {
                theme.mono_font_family.clone()
            },
            font_size: theme.mono_font_size,
            folds: true,
        })
    }

    /// The parameter hint, for the tests.
    #[cfg(test)]
    pub fn signature_hint(&self) -> &crate::signature_help::SignatureHint {
        &self.signature
    }

    /// `path`'s section's editor.
    #[cfg(test)]
    /// The find bar's query, how many matches it found and which is
    /// current, for the tests. `None` while it is closed.
    #[cfg(test)]
    pub(crate) fn find_for_test(&self, cx: &App) -> Option<(String, usize, Option<usize>)> {
        self.find.as_ref().map(|find| {
            (
                find.input.read(cx).value().to_string(),
                find.matches.len(),
                find.current,
            )
        })
    }

    pub fn section_editor(&self, path: &str) -> Option<Entity<EditorState>> {
        self.editors
            .borrow()
            .get(path)
            .map(|(editor, _)| editor.clone())
    }

    /// `path`'s section's focus handle — where a click puts the keyboard.
    #[cfg(test)]
    pub fn section_focus(&self, path: &str, cx: &App) -> Option<gpui::FocusHandle> {
        let (editor, _) = self.editors.borrow().get(path).cloned()?;
        Some(editor.read(cx).focus_handle(cx))
    }

    /// `path`'s section as the tests see it: its editor, whether that has
    /// the keyboard, the height it was given, and the height its rows need.
    #[cfg(test)]
    pub fn probe_section(
        &self,
        path: &str,
        window: &Window,
        cx: &App,
    ) -> Option<(gpui::EntityId, bool, f32, f32)> {
        let (editor, height) = self.editors.borrow().get(path).cloned()?;
        let state = editor.read(cx);
        let rows = state.display_map().display_row_count().max(1) as f32;
        let line = f32::from(state.line_height()?);
        let focused = state.focus_handle(cx).is_focused(window);
        let trailing = if self.files.last().is_some_and(|f| f == path) {
            TRAILING_ROWS as f32
        } else {
            0.
        };
        Some((
            editor.entity_id(),
            focused,
            height,
            (rows + trailing) * line,
        ))
    }

    /// Whether the manuscript holds `path` — the story's own files; not
    /// `std`, not `brink.toml`.
    #[must_use]
    pub fn holds(&self, path: &str) -> bool {
        self.files.iter().any(|f| f == path)
    }

    /// The file the author is in: where the caret is, or — before any
    /// section has had focus — the file at the top of the scroller.
    #[must_use]
    pub fn current_file(&self) -> Option<&str> {
        self.caret
            .as_ref()
            .map(|(path, _)| path.as_str())
            .or_else(|| {
                self.files
                    .get(self.list.logical_scroll_top().item_ix)
                    .map(String::as_str)
            })
    }

    /// Where the caret is, if a section has had focus.
    #[must_use]
    pub fn caret(&self) -> Option<(&str, usize)> {
        self.caret.as_ref().map(|(path, at)| (path.as_str(), *at))
    }

    /// A section took focus: follow its caret from now on. Its editor is
    /// observed rather than polled, and the event goes out only when the
    /// caret actually moved — the editor also notifies to blink.
    fn follow_caret(&mut self, path: String, editor: Entity<EditorState>, cx: &mut Context<Self>) {
        let offset = editor.read(cx).cursor();
        self.set_caret(&path, offset, cx);
        self.caret_watch = Some(cx.observe(&editor, move |this, editor, cx| {
            let offset = editor.read(cx).cursor();
            this.set_caret(&path, offset, cx);
        }));
    }

    fn set_caret(&mut self, path: &str, offset: usize, cx: &mut Context<Self>) {
        if self
            .caret
            .as_ref()
            .is_some_and(|(p, o)| p == path && *o == offset)
        {
            return;
        }
        self.caret = Some((path.to_owned(), offset));
        // The arrow keys move it off screen as readily as typing does; the
        // view follows after layout (decision log 2026-10-07).
        self.reveal_caret.set(REVEAL_TRIES);
        cx.notify();
        cx.emit(ManuscriptEvent::Caret {
            path: path.to_owned(),
            offset,
        });
    }

    /// Put the last analysis's problems on every section that exists —
    /// the squiggles Script mode's tabs already draw. The Write view never
    /// had them: a bad reference raised the problem count and nothing in
    /// the text said where.
    fn refresh_diagnostics(&mut self, cx: &mut Context<Self>) {
        let sections: Vec<(String, Entity<EditorState>)> = self
            .editors
            .borrow()
            .iter()
            .map(|(path, (editor, _))| (path.clone(), editor.clone()))
            .collect();
        for (path, editor) in sections {
            apply_diagnostics(&self.project, &path, &editor, &self.prose, cx);
        }
    }

    /// Every section indents by `[project] indent`, which an edit to
    /// `brink.toml` can change between analyses.
    fn apply_tab_size(&mut self, cx: &mut Context<Self>) {
        let tab = self.project.read(cx).tab_size();
        let sections: Vec<Entity<EditorState>> = self
            .editors
            .borrow()
            .values()
            .map(|(editor, _)| editor.clone())
            .collect();
        for editor in sections {
            editor.update(cx, |state, cx| state.set_tab_size(tab, cx));
        }
    }

    /// Whether the Read view is on.
    #[must_use]
    pub fn is_read(&self) -> bool {
        self.read.on.get()
    }

    /// Turn the Read view on or off. A repaint, not a rebuild: the
    /// highlighters read the flag on every paint, and the font is set where
    /// each section's editor is drawn.
    pub fn set_read(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.read.on.replace(on) == on {
            return;
        }
        if on {
            self.sync_prose(cx);
        }
        let faint = on.then(|| crate::document::read_faint(cx));
        for (editor, _) in self.editors.borrow().values() {
            editor.update(cx, |state, cx| apply_read_chrome(state, faint, cx));
        }
        cx.notify();
    }

    /// Copy the last analysis's prose into the shared Read state. Only
    /// while Read is on: off, nothing reads it.
    fn sync_prose(&mut self, cx: &mut Context<Self>) {
        let prose = self
            .project
            .read(cx)
            .prose_spans()
            .iter()
            .map(|(path, spans)| {
                let spans = spans.iter().map(|&(a, b)| a as usize..b as usize).collect();
                (path.clone(), spans)
            })
            .collect();
        *self.read.prose.borrow_mut() = prose;
        cx.notify();
    }

    /// The section whose editor has focus, as a navigation site — what a
    /// keyboard command acts on in this view.
    #[must_use]
    pub fn focused_section(
        &self,
        window: &Window,
        cx: &App,
    ) -> Option<crate::navigation::EditorSite> {
        let editors = self.editors.borrow();
        let (path, (editor, _)) = editors
            .iter()
            .find(|(_, (editor, _))| editor.read(cx).focus_handle(cx).is_focused(window))?;
        Some(crate::navigation::EditorSite {
            editor: editor.clone(),
            project: self.project.clone(),
            path: path.clone().into(),
        })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "a section is built from the list closure with everything it needs in hand"
    )]
    fn build_editor(
        project: &Entity<Project>,
        me: &WeakEntity<Self>,
        section_subs: &Rc<RefCell<Vec<Subscription>>>,
        read: &ReadCell,
        prose: &ProseCache,
        gutters: &Gutters,
        trail: &TrailCell,
        folds: &Folds,
        path: &str,
        is_last: bool,
        line_height_override: Option<f32>,
        rows: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> Section {
        let source = project
            .read(cx)
            .loaded_source(path)
            .unwrap_or_default()
            .to_owned();
        let line_height = line_height_override
            .unwrap_or_else(|| f32::from(cx.theme().mono_font_size) * LINE_HEIGHT_FACTOR);
        let trailing = if is_last { TRAILING_ROWS } else { 0 };
        let height = section_px(rows, is_last, line_height);

        let key: SharedString = path.to_owned().into();
        let weak = project.downgrade();
        let manuscript = me.clone();
        let state = cx.new(|cx| {
            let mut state = EditorState::new(window, cx)
                .line_number(true)
                // Every section gets the same gutter (maintainer, 2026-09-05):
                // a 40-line file beside a 2,000-line one would otherwise
                // start its text two digits further left, and the manuscript
                // reads as one column or it does not read at all.
                .min_line_number_digits(MANUSCRIPT_GUTTER_DIGITS)
                .tab_size(project.read(cx).tab_size())
                .language("brink")
                // Prose wraps (maintainer, 2026-09-05); the section is
                // re-sized to its wrapped rows — see `section_height`.
                .soft_wrap(true)
                // Sections fold as tabs do (maintainer, 2026-10-08): a
                // fold hides rows, so a section is sized by the rows it
                // SHOWS (`display_row_count`), and re-measured whenever
                // that count moves.
                .folding(true)
                // See `TRAILING_ROWS`.
                .scroll_beyond_last_line(Some(trailing));
            let fold_cell = crate::document::FoldCell::default();
            folds
                .borrow_mut()
                .insert(key.to_string(), fold_cell.clone());
            state.set_highlighter_factory(
                manuscript_highlighter_factory(weak.clone(), key.clone(), fold_cell, read.clone()),
                cx,
            );
            crate::auto_close::attach(&mut state, &key);
            // A section mounted while Read is on starts in its chrome.
            let faint = read.on.get().then(|| crate::document::read_faint(cx));
            apply_read_chrome(&mut state, faint, cx);

            // The same providers a tab's editor gets — navigation must not
            // depend on which view a file is read in. What differs is the
            // sink: a target is shown by scrolling the manuscript to it.
            let origin = cx.entity().entity_id();
            crate::document::install_language_providers(&mut state, &weak, key.clone(), origin);
            crate::document::install_value_picker(&mut state, weak.clone(), key.clone(), cx);
            let navigate: crate::navigation::Navigate = Rc::new(move |path, span, _window, cx| {
                let _ = manuscript.update(cx, |this, cx| this.reveal_span(path, span, cx));
            });
            crate::navigation::install(&mut state, project, key.clone(), origin, navigate);
            // The breakpoint column, as a tab's editor has it.
            let marks = crate::gutter::install(&mut state, weak.clone(), key.clone(), cx);
            marks.set_trail(crate::gutter::trail_in(&trail.borrow(), &key, &source));
            gutters.borrow_mut().insert(key.to_string(), marks);

            state.set_value(source, window, cx);
            state
        });
        // Its ▶ lines and its folds, from the analysis the project has.
        if let Some(marks) = gutters.borrow().get(path).cloned() {
            crate::gutter::refresh_headers(&marks, &state, project, path, cx);
        }
        if let Some(cell) = folds.borrow().get(path).cloned() {
            crate::document::request_folds(project, path, &state, &cell, cx);
        }
        // Its value chips; the manuscript is prose, so no parameter hints.
        crate::document::request_inlays(project, path, &state, false, cx);
        // A fold or an unfold changes the rows the section shows, and its
        // height has to follow; watched as a count, so a caret blink or a
        // keystroke that moves no row costs the manuscript nothing.
        {
            let shown = Rc::new(std::cell::Cell::new(0usize));
            let me = me.clone();
            section_subs
                .borrow_mut()
                .push(cx.observe(&state, move |state, cx| {
                    let now = state.read(cx).display_map().display_row_count();
                    if shown.replace(now) != now {
                        let _ = me.update(cx, |_, cx| cx.notify());
                    }
                }));
        }

        // The spike got re-analysis as a side effect of the highlighter,
        // which called `sync` on every paint. That is exactly the
        // instrumentation-in-the-hot-path shape the design forbids, so the
        // edit is pushed explicitly instead.
        let edited_project = project.clone();
        let edited_path = path.to_owned();
        let following = me.clone();
        let focused_path = path.to_owned();
        section_subs.borrow_mut().push(cx.subscribe(
            &state,
            move |state, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Focus) {
                    let _ = following.update(cx, |this, cx| {
                        this.follow_caret(focused_path.clone(), state.clone(), cx);
                    });
                }
                if matches!(event, InputEvent::Blur) {
                    let _ = following.update(cx, |this, cx| {
                        if this.signature.dismiss() {
                            cx.notify();
                        }
                    });
                }
                if matches!(event, InputEvent::Change) {
                    let text = state.read(cx).value().to_string();
                    let origin = state.entity_id();
                    edited_project.update(cx, |project, cx| {
                        project.edit(&edited_path, text, Some(origin), cx);
                    });
                    // After the edit has gone to the worker: the hint asks
                    // about the text as it now is, and the worker answers
                    // in order.
                    let _ = following.update(cx, |this, cx| {
                        let project = this.project.clone();
                        crate::signature_help::SignatureHint::edited(
                            this,
                            |view: &mut ContinuousView| &mut view.signature,
                            &project,
                            &focused_path,
                            &state,
                            cx,
                        );
                    });
                }
            },
        ));

        // A section built after the analysis landed starts with its
        // problems; later analyses reach it through `refresh_diagnostics`.
        apply_diagnostics(project, path, &state, prose, cx);

        (state, height)
    }

    /// Adopt the real row height as soon as any section has laid out, and
    /// re-measure every section against it. Runs once.
    fn adopt_measured_line_height(&mut self, cx: &mut Context<Self>) {
        if self.measured_line_height.is_some() {
            return;
        }
        let Some(real) = self
            .editors
            .borrow()
            .values()
            .find_map(|(editor, _)| editor.read(cx).line_height())
            .map(f32::from)
        else {
            return;
        };
        // The first frame after a theme change still reads the height from
        // before it: the sections have not drawn at the new size yet. Skip
        // that one frame, once — `take`, so a theme that leaves the height
        // unchanged adopts it next frame rather than waiting forever.
        if let Some(stale) = self.stale_line_height.take()
            && (stale - real).abs() < 0.01
        {
            cx.notify();
            return;
        }
        self.measured_line_height = Some(real);
        self.remeasure_sections(cx);
        self.list.remeasure();
        cx.notify();
    }

    /// Size every mounted section to the rows its editor will actually draw
    /// — the wrapped count, once it has laid out. Runs every frame; it is a
    /// read per mounted section, and it is what keeps a section exact across
    /// a resize that re-wraps its lines.
    fn remeasure_sections(&mut self, cx: &mut Context<Self>) {
        let line_height = self
            .measured_line_height
            .unwrap_or_else(|| f32::from(cx.theme().mono_font_size) * LINE_HEIGHT_FACTOR);
        let last = self.files.len().saturating_sub(1);
        let mut changed: Vec<usize> = Vec::new();
        let layout = self.layout.borrow();
        let project = self.project.read(cx);
        for (path, section) in self.editors.borrow_mut().iter_mut() {
            let Some(index) = self.files.iter().position(|f| f == path) else {
                continue;
            };
            // The editor's own rows once it has laid out with the settings
            // the cache measures with: they count what the cache cannot
            // (inlay chips). An editor built but not yet laid out holds no
            // wrapped text — one row — and one laid out before a resize holds
            // the old width's; for those, the cache's.
            let state = section.0.read(cx);
            let current = state.line_height().is_some()
                && layout.settings() == Some(&state.display_map().wrap_settings());
            let rows = if current {
                state.display_map().display_row_count().max(1)
            } else {
                file_rows(&layout, index, || {
                    project.loaded_source(path).unwrap_or_default()
                })
            };
            let height = section_px(rows, index == last, line_height);
            if (section.1 - height).abs() > 0.5 {
                section.1 = height;
                changed.push(index);
            }
        }
        if changed.is_empty() {
            return;
        }
        // `remeasure_items` keeps the scroll position, the offset into the
        // top item included.
        for index in changed {
            self.list.remeasure_items(index..index + 1);
        }
        cx.notify();
    }
}

impl gpui::Focusable for ContinuousView {
    fn focus_handle(&self, _cx: &App) -> gpui::FocusHandle {
        self.focus.clone()
    }
}

impl Render for ContinuousView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        {
            let mut trace = self.trace.borrow_mut();
            trace.frame_started(Instant::now());
            trace.thumb_held(self.scroll_dragging.get());
        }
        self.now_y = crate::player::now_line(window);
        // While a story plays, the manuscript's end needs room for its last
        // lines to come up to NOW; the eight trailing rows are not enough.
        let playing = {
            let trail = self.trail.borrow();
            trail.active.is_some() || !trail.played.is_empty()
        };
        let tail = match self.last_view.get() {
            Some(view) if playing => (f32::from(view.bottom()) - self.now_y).max(0.),
            _ => 0.,
        };
        if (tail - self.now_tail).abs() > 0.5 {
            self.now_tail = tail;
            let n = self.files.len();
            if n > 0 {
                self.list.remeasure_items(n - 1..n);
            }
        }
        let head = match self.last_view.get() {
            Some(view) if playing => (self.now_y - f32::from(view.top())).max(0.),
            _ => 0.,
        };
        if (head - self.now_head).abs() > 0.5 {
            self.now_head = head;
            if !self.files.is_empty() {
                self.list.remeasure_items(0..1);
            }
        }
        self.adopt_measured_line_height(cx);
        self.sync_layout(window, cx);
        self.remeasure_sections(cx);
        self.apply_pending_reveal(cx);
        self.apply_pending_anchor(cx);
        // After anything above moved the view: which files are near it.
        self.refresh_scroll_heights(cx);
        // The place is reached (or given up on): the manuscript shows, this
        // frame, already there.
        let shown_now = self.opening && self.pending_anchor.is_none();
        if shown_now {
            self.opening = false;
        }
        let opening = self.opening;
        if let Some(path) = self.pending_focus.clone()
            && let Some((editor, _)) = self.editors.borrow().get(&path).cloned()
        {
            self.pending_focus = None;
            let handle = editor.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }

        let surface = cx.theme().background;
        let files = self.files.clone();
        let count = files.len();
        let now_tail = self.now_tail;
        let now_head = self.now_head;
        let project = self.project.clone();
        let me = self.me.clone();
        let editors = self.editors.clone();
        let section_subs = self.section_subs.clone();
        let mounted = self.mounted.clone();
        let read = self.read.clone();
        let prose = self.prose.clone();
        let gutters = self.gutters.clone();
        let trail = self.trail.clone();
        let folds = self.folds.clone();
        let layout = self.layout.clone();
        let near = self.near.get();
        // The section being typed in is always a real section, wherever it
        // is: a placeholder would take its focus.
        let caret_ix = self
            .caret
            .as_ref()
            .and_then(|(path, _)| self.files.iter().position(|f| f == path));
        let line_height = self
            .measured_line_height
            .unwrap_or_else(|| f32::from(cx.theme().mono_font_size) * LINE_HEIGHT_FACTOR);
        // The Read view's face: the UI's proportional font, at the editor's
        // own size — so a row is the same height either way and only the
        // wrapping moves, which `remeasure_sections` already follows.
        let read_font = self.read.on.get().then(|| cx.theme().font_family.clone());
        // Read's line numbers, in `read_faint`, the caret's line's included.
        let read_gutter = self.read.on.get().then(|| {
            let faint = crate::document::read_faint(cx);
            GutterStyle::default()
                .with_line_number_color(faint)
                .with_active_line_number_color(faint)
        });
        let measured = self.measured_line_height;
        let column = column_width(window, cx);
        let bracket = self.hover_bracket(column, cx);
        let chosen = self.chosen_labels(cx);
        let now_pill = self.now_pill(cx);
        let back_pill = self.back_pill(cx);
        let scrollbar = self.scrollbar(opening, cx);
        let next_outline = self.next_outline(column, cx);
        // The knot and stitch the top of the view is inside, pinned there.
        let pinned = {
            let (path, lines, pushes) = self
                .pinned_lines(cx)
                .map_or((None, Vec::new(), Vec::new()), |(path, lines, pushes)| {
                    (Some(path), lines, pushes)
                });
            let row = px(self
                .measured_line_height
                .unwrap_or_else(|| f32::from(cx.theme().mono_font_size) * LINE_HEIGHT_FACTOR));
            let released = self.pins.update(path.as_deref(), lines, pushes, row);
            // The pins computed under the opening cover are part of the view
            // that appears: they show with it rather than fading in after.
            if shown_now {
                self.pins.appear_now();
            }
            if released {
                // Lines let go are drawn while they fade; a frame after
                // that stops drawing them.
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(crate::sticky_lines::PIN_OUT)
                        .await;
                    let _ = this.update(cx, |_, cx| cx.notify());
                })
                .detach();
            }
            let top = self
                .files
                .get(self.list.logical_scroll_top().item_ix)
                .cloned();
            top.and_then(|top| {
                let geometry = self.pinned_geometry(&top, cx)?;
                let me = self.me.clone();
                let app: &App = cx;
                let file_row = |pin: &crate::sticky_lines::PinnedLine| {
                    let project = self.project.read(app);
                    let marks = FileMarks {
                        draft: project.is_draft(&pin.text),
                        entry: project.entry() == Some(pin.text.as_str()),
                        dirty: project.is_dirty(&pin.text),
                    };
                    title_row(&pin.text, marks, app).into_any_element()
                };
                crate::sticky_lines::render(
                    &self.pins,
                    &geometry,
                    move |pin, _, cx| {
                        let top = top.clone();
                        let at = pin.offset;
                        let file = pin.kind == crate::sticky_lines::PinKind::File;
                        let _ = me.update(cx, |this, cx| {
                            // The file's row goes to its chapter break.
                            if file {
                                this.reveal(&top, cx);
                            } else {
                                this.reveal_span(&top, at..at, cx);
                            }
                        });
                    },
                    &file_row,
                    app,
                )
            })
        };

        v_flex()
            .id("continuous")
            // The view's focus handle must be in the tree: the shell moves
            // focus here on a switch, and a handle nothing tracks is a dead
            // end for every shortcut.
            .track_focus(&self.focus)
            .size_full()
            .bg(surface)
            .relative()
            .child(
                list(self.list.clone(), move |index, window, cx| {
                    let Some(path) = files.get(index).cloned() else {
                        return div().into_any_element();
                    };
                    let rows = file_rows(&layout.borrow(), index, || {
                        project.read(cx).loaded_source(&path).unwrap_or_default()
                    });
                    // Far from the view: a block exactly the section's
                    // height, which is what lets the list measure every
                    // file without building an editor for each.
                    if !(near.0..near.1).contains(&index) && caret_ix != Some(index) {
                        let height =
                            item_height(rows, index, count, line_height, now_head, now_tail);
                        return div().w_full().h(px(height)).into_any_element();
                    }
                    let started = Instant::now();
                    let fresh = !editors.borrow().contains_key(&path);
                    let (editor, height) = editors
                        .borrow_mut()
                        .entry(path.clone())
                        .or_insert_with(|| {
                            ContinuousView::build_editor(
                                &project,
                                &me,
                                &section_subs,
                                &read,
                                &prose,
                                &gutters,
                                &trail,
                                &folds,
                                &path,
                                index + 1 == count,
                                measured,
                                rows,
                                window,
                                cx,
                            )
                        })
                        .clone();
                    if fresh {
                        let mut stats = mounted.borrow_mut();
                        stats.0 += 1;
                        stats.1 = started.elapsed().as_secs_f64() * 1e3;
                    }
                    let marks = {
                        let project = project.read(cx);
                        FileMarks {
                            draft: project.is_draft(&path),
                            entry: project.entry() == Some(path.as_str()),
                            dirty: project.is_dirty(&path),
                        }
                    };
                    v_flex()
                        .w_full()
                        .when(index == 0 && now_head > 0., |el| {
                            el.child(div().h(px(now_head)))
                        })
                        .child(separator(&path, column, marks, &me, cx))
                        .child(
                            // The column: centred in the room there is,
                            // never wider than the window allows.
                            h_flex()
                                .w_full()
                                .justify_center()
                                .child(crate::editor_menu::install(
                                    Editor::new(&editor)
                                        .bordered(false)
                                        .appearance(false)
                                        .with_size(SECTION_SIZE)
                                        .when_some(read_font.clone(), |editor, font| {
                                            editor.font_family(font)
                                        })
                                        .when_some(read_gutter.clone(), |editor, style| {
                                            editor.gutter_style(style)
                                        })
                                        .when_some(column, |editor, width| {
                                            editor.w(width).max_w_full()
                                        })
                                        .when(column.is_none(), |editor| editor.w_full())
                                        .h(px(height)),
                                    crate::navigation::EditorSite {
                                        editor: editor.clone(),
                                        project: project.clone(),
                                        path: path.clone().into(),
                                    },
                                )),
                        )
                        .when(index + 1 == count && now_tail > 0., |el| {
                            el.child(div().h(px(now_tail)))
                        })
                        .into_any_element()
                })
                .flex_1(),
            )
            // Laid out and painted under it, so the sections measure as
            // they would shown; only the author does not see them yet.
            .children(opening.then(|| div().absolute().inset_0().bg(surface)))
            .children(next_outline)
            .children(bracket)
            .children(chosen)
            .children(now_pill)
            .children(back_pill)
            // After layout: where the text starts, for the title bar's
            // crumb, and whether the caret is still on screen.
            .child({
                let editors = self.editors.clone();
                let anchor = self.crumb_anchor.clone();
                let last_view = self.last_view.clone();
                let reveal = self.reveal_caret.clone();
                // The rows pinned over the top of the view, which a caret
                // under them is as hidden by as by the edge.
                let covered = self.pins.shown_rows();
                let caret = self.caret.clone();
                let files = self.files.clone();
                let list = self.list.clone();
                let seen_wrap = self.seen_wrap.clone();
                let trace = self.trace.clone();
                let line_height = self
                    .measured_line_height
                    .unwrap_or_else(|| f32::from(cx.theme().mono_font_size) * LINE_HEIGHT_FACTOR);
                gpui::canvas(
                    move |bounds, window, cx| {
                        trace.borrow_mut().laid_out(
                            (f32::from(bounds.size.width), f32::from(bounds.size.height)),
                            Instant::now(),
                        );
                        // The wrap settings the sections lay out with, read
                        // off the top one — drawn this frame, so a resize or
                        // a new face shows here first. A change is measured
                        // with next frame (`sync_layout`).
                        if let Some(path) = files.get(list.logical_scroll_top().item_ix)
                            && let Some((editor, _)) = editors.borrow().get(path).cloned()
                        {
                            let state = editor.read(cx);
                            if state.line_height().is_some() {
                                let settings = state.display_map().wrap_settings();
                                if seen_wrap.borrow().as_ref() != Some(&settings) {
                                    *seen_wrap.borrow_mut() = Some(settings);
                                    window.refresh();
                                }
                            }
                        }
                        // Where the text starts, this frame: the column is
                        // centred in this view (as the sections lay it out)
                        // and the text sits the gutter's width into it. The
                        // editors only learn their bounds as they paint —
                        // after this — so theirs are a frame old, which
                        // would leave the crumb trailing a sliding column;
                        // but the gutter they give is the same either way.
                        // The column's left edge in a view of these bounds.
                        let column_left = |view: gpui::Bounds<gpui::Pixels>| match column {
                            Some(width) if width < view.size.width => {
                                view.left() + (view.size.width - width) / 2.
                            }
                            _ => view.left(),
                        };
                        // Last frame's view, the frame the editors' bounds
                        // are from: the text's offset into the column is
                        // read against it, and holds for this one.
                        let last = last_view.replace(Some(bounds));
                        if let Some(cell) = &anchor {
                            let top = files.get(list.logical_scroll_top().item_ix);
                            let into = top.zip(last).and_then(|(path, last)| {
                                let (editor, _) = editors.borrow().get(path).cloned()?;
                                let state = editor.read(cx);
                                let at = state.visible_offset_range()?.start;
                                let text = state.range_to_bounds(&(at..at))?.left();
                                Some(text - column_left(last))
                            });
                            let left = into.map(|into| column_left(bounds) + into);
                            if left.is_some() && cell.get() != left {
                                cell.set(left);
                                window.refresh();
                            }
                        }
                        let tries = reveal.get();
                        if tries > 0 {
                            let placed = caret.as_ref().is_none_or(|(path, offset)| {
                                keep_caret_on_screen(
                                    &list,
                                    &files,
                                    &editors.borrow(),
                                    path,
                                    *offset,
                                    (line_height, now_head),
                                    covered,
                                    cx,
                                )
                            });
                            if placed {
                                reveal.set(0);
                            } else {
                                // Scrolled to the file; the next frame lays it
                                // out and places the caret exactly.
                                reveal.set(tries - 1);
                                window.refresh();
                            }
                        }
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full()
            })
            .children(pinned.filter(|_| !opening))
            // Over the pinned rows: the bar and its marks run the full
            // height of the view, the strip included.
            .children(scrollbar)
            .children(self.render_find(cx))
            .children(self.signature.render(cx))
            // Escape puts the parameter hint away, as the web's does.
            // The arrow keys at a file's edge carry on into the next file.
            // Captured: the section's own handler would move nowhere.
            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                if this.cross_file(Cross::Up, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                if this.cross_file(Cross::Down, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveLeft, window, cx| {
                if this.cross_file(Cross::Left, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveRight, window, cx| {
                if this.cross_file(Cross::Right, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key != "escape" {
                    return;
                }
                if this.signature.dismiss() {
                    cx.notify();
                } else if this
                    .find
                    .as_ref()
                    .is_some_and(|find| find.input.read(cx).focus_handle(cx).is_focused(window))
                {
                    this.close_find(window, cx);
                    cx.stop_propagation();
                }
            }))
            // ⌘F in Write: the manuscript's find bar, never a section's own
            // find panel, which opened inside the section (#3729).
            .capture_action(
                cx.listener(|this, _: &gpui_component::input::Search, window, cx| {
                    this.open_find(window, cx);
                    cx.stop_propagation();
                }),
            )
    }
}

/// Each section's prose lints, keyed by path, with a fingerprint of the
/// text they were checked against.
///
/// A Script tab re-checks its prose on every analysis; the manuscript holds
/// every file it has ever scrolled past, and doing that for all of them on
/// every keystroke would spell-check the whole story per character. So a
/// file is checked again only when its text has changed since its lints
/// were taken, and the lints it already has are put back after each
/// analysis replaces the compiler's squiggles.
#[derive(Clone, Default)]
struct ProseCache(Rc<RefCell<HashMap<String, CheckedProse>>>);

/// A section's prose lints, and the fingerprint of the text they fit.
type CheckedProse = (u64, Vec<brink_gpui_model::prose::ProseLint>);

/// A fingerprint of a section's text, to tell whether its lints still fit.
#[expect(
    clippy::disallowed_types,
    reason = "compared only with fingerprints this process made, never stored"
)]
fn fingerprint(source: &str) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut hasher);
    hasher.finish()
}

/// Give `editor` the problems the last analysis found in `path`, replacing
/// what it had — as a Script tab does (`Document::refresh`) — and its prose
/// lints with them: the ones it has when its text is unchanged, a fresh
/// check when it has moved. A TODO note's band is its presentation, so it
/// gets no squiggle here either.
fn apply_diagnostics(
    project: &Entity<Project>,
    path: &str,
    editor: &Entity<EditorState>,
    prose: &ProseCache,
    cx: &mut App,
) {
    let (rope, source) = {
        let state = editor.read(cx);
        (state.text().clone(), state.value().to_string())
    };
    let index = brink_ir::LineIndex::new(&source);
    let mut diagnostics: Vec<lsp_types::Diagnostic> = project
        .read(cx)
        .diagnostics_for(path)
        .iter()
        .filter(|d| d.code != crate::todos::TODO_CODE)
        .map(|d| crate::document::to_lsp_diagnostic(d, &index, &source))
        .collect();
    let print = fingerprint(&source);
    let cached = prose
        .0
        .borrow()
        .get(path)
        .filter(|(at, _)| *at == print)
        .map(|(_, lints)| crate::document::prose_diagnostics(lints, &source));
    let fresh = cached.is_some();
    diagnostics.extend(cached.unwrap_or_default());
    editor.update(cx, |state, cx| {
        if let Some(set) = state.diagnostics_mut() {
            set.reset(&rope);
            set.extend(diagnostics);
        }
        cx.notify();
    });
    if !fresh {
        check_prose(project, path, editor, prose, print, cx);
    }
}

/// Ask the worker for `path`'s prose lints, against text whose fingerprint
/// is `print`; keep them, report them to Problems, and put the section's
/// squiggles back together with them — unless the text has moved on again
/// meanwhile, when the next check is the one that counts.
fn check_prose(
    project: &Entity<Project>,
    path: &str,
    editor: &Entity<EditorState>,
    prose: &ProseCache,
    print: u64,
    cx: &mut App,
) {
    let query = project.read(cx).query(
        brink_gpui_model::query::QueryKind::Prose {
            path: path.to_owned(),
        },
        cx,
    );
    let (project, editor, prose, path) = (
        project.clone(),
        editor.clone(),
        prose.clone(),
        path.to_owned(),
    );
    cx.spawn(async move |cx| {
        let Ok(brink_gpui_model::query::QueryResult::Prose(lints)) = query.await else {
            return;
        };
        cx.update(|cx| {
            if fingerprint(editor.read(cx).value().as_ref()) != print {
                return;
            }
            project.update(cx, |project, cx| {
                crate::document::report_prose(project, &path, &lints, cx);
            });
            prose.0.borrow_mut().insert(path.clone(), (print, lints));
            apply_diagnostics(&project, &path, &editor, &prose, cx);
        });
    })
    .detach();
}

/// The editor-state chrome Read changes (W8): no current-line band. `None`
/// puts it back. Read's faint line numbers are the render's: a
/// `GutterStyle` on the section's `Editor`.
fn apply_read_chrome(
    state: &mut EditorState,
    faint: Option<gpui::Hsla>,
    cx: &mut Context<EditorState>,
) {
    state.set_active_line_highlight(faint.is_none(), cx);
}

/// The manuscript column's width (Settings ▸ Appearance ▸ Manuscript
/// width), or `None` for full width.
///
/// In characters of the editor's MONOSPACE face, the CSS `ch` — so it
/// follows ⌘= / ⌘-, and stays put when Read swaps in the proportional face
/// (which then fits more words in the same column). The gutter's digits
/// and its margin come on top, so the setting counts text, not chrome.
fn column_width(window: &Window, cx: &App) -> Option<gpui::Pixels> {
    let chars = brink_gpui_shell::settings::AppSettings::get(cx).manuscript_width;
    if chars <= 0. {
        return None;
    }
    let theme = cx.theme();
    let font = gpui::font(theme.mono_font_family.clone());
    let text = window.text_system();
    let ch = text
        .ch_advance(text.resolve_font(&font), theme.mono_font_size)
        .map_or(f32::from(theme.mono_font_size) * 0.6, f32::from);
    // The gutter: the breakpoint column, its digits, the kit's gap before
    // the text (`GutterStyle`'s default 6px), and the margins the kit sets
    // either side of the text.
    let gutter = crate::gutter::COLUMN_WIDTH
        + MANUSCRIPT_GUTTER_DIGITS as f32 * ch
        + GUTTER_GAP
        + FOLD_COLUMN
        + 24.;
    Some(px(chars * ch + gutter))
}

/// Scroll so the caret at `offset` in `path` is on screen: below the
/// pinned rows covering the top (`covered`, plus one to spare) and a couple
/// of rows clear of the bottom. `true` once it is; `false` when its section
/// has never laid out, in which case the list is scrolled to it for the
/// next frame to settle.
///
/// Where the caret sits is counted in display rows — soft wrap and folds
/// included — from where the list put its section this frame: a line the
/// section has not laid out has no bounds, or stale ones, and acting on
/// those scrolled the view far past the caret.
#[expect(
    clippy::too_many_arguments,
    reason = "the canvas closure's captures, passed through"
)]
fn keep_caret_on_screen(
    list: &ListState,
    files: &[String],
    editors: &HashMap<String, Section>,
    path: &str,
    offset: usize,
    (line_height, head): (f32, f32),
    covered: usize,
    cx: &App,
) -> bool {
    let Some(index) = files.iter().position(|f| f == path) else {
        return true;
    };
    let Some((editor, _)) = editors.get(path) else {
        return true;
    };
    let state = editor.read(cx);
    if state.line_height().is_none() {
        list.scroll_to(gpui::ListOffset {
            item_ix: index,
            offset_in_item: px(0.),
        });
        return false;
    }
    let text = state.value();
    let line = text
        .get(..offset)
        .map_or(0, |before| before.matches('\n').count());
    let start = crate::sticky_lines::line_start(&text, offset.min(text.len()));
    // Which wrapped row of its line the caret is on, when the line is laid
    // out (both bounds from the same layout, so their difference holds).
    let within = match (
        state.range_to_bounds(&(offset..offset)),
        state.range_to_bounds(&(start..start)),
    ) {
        (Some(at), Some(line_top)) => f32::from(at.top() - line_top.top()).max(0.),
        _ => 0.,
    };
    // The first file carries the head room above its separator.
    let lead = if index == 0 { head } else { 0. };
    let in_item = lead
        + SEPARATOR_HEIGHT
        + state.display_map().buffer_line_to_display_row(line) as f32 * line_height
        + within;
    let Some(item) = list.bounds_for_item(index) else {
        list.scroll_to(gpui::ListOffset {
            item_ix: index,
            offset_in_item: px((in_item - (covered + 1) as f32 * line_height).max(0.)),
        });
        return false;
    };
    let top = item.top() + px(in_item);
    let bottom = top + px(line_height);
    let view = list.viewport_bounds();
    let margin_top = px((covered + 1) as f32 * line_height);
    let margin_bottom = px(2. * line_height);
    if top < view.top() + margin_top {
        list.scroll_by(top - view.top() - margin_top);
    } else if bottom > view.bottom() - margin_bottom {
        list.scroll_by(bottom - view.bottom() + margin_bottom);
    }
    true
}

/// What a file's separator shows about it, read off the project.
#[derive(Clone, Copy, Default)]
struct FileMarks {
    /// Matched a `[project] drafts` glob (decision log: drafts are marked
    /// in their heading, never left out).
    draft: bool,
    /// The story's entry file, drawn with the entry drop as in the Binder.
    entry: bool,
    /// Edits not yet saved.
    dirty: bool,
}

/// Which way an arrow key would carry the caret out of its file.
#[derive(Clone, Copy)]
enum Cross {
    Up,
    Down,
    Left,
    Right,
}

/// What a separator's `⋯` menu asks of the manuscript's host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileAction {
    Play,
    OpenInScript,
    RevealInFiles,
}

/// The file's name as a chapter title: its path without the extension, in
/// capitals, tracked with thin spaces (GPUI text has no letter-spacing).
fn chapter_title(path: &str) -> String {
    let stem = path
        .rsplit_once('.')
        .map_or(path, |(stem, _)| stem)
        .to_uppercase();
    let mut out = String::with_capacity(stem.len() * 4);
    for (i, c) in stem.chars().enumerate() {
        if i > 0 {
            out.push('\u{2009}');
        }
        out.push(c);
    }
    out
}

/// A file's title as its chapter break draws it — its icon, its name in
/// tracked capitals, a DRAFT badge, an unsaved dot — and as its pinned row
/// repeats it.
fn title_row(path: &str, marks: FileMarks, cx: &App) -> gpui::Div {
    let theme = cx.theme();
    let tokens = brink_gpui_shell::theme::current(cx).tokens;
    let draft_colour = brink_gpui_shell::theme::hsla(tokens.draft);
    let (icon, icon_colour) = if marks.draft {
        (icons::BrinkIcon::DropDraft, draft_colour)
    } else if marks.entry {
        (icons::BrinkIcon::DropEntryOutline, theme.primary)
    } else {
        (icons::BrinkIcon::Drop, theme.muted_foreground)
    };
    let name_colour = if marks.draft {
        draft_colour
    } else {
        theme.foreground.opacity(0.8)
    };
    h_flex()
        .relative()
        .items_center()
        .gap(px(8.))
        .font_family(theme.font_family.clone())
        .child(icons::icon(icon, px(13.), icon_colour))
        .child(
            div()
                .text_xs()
                .text_color(name_colour)
                .child(chapter_title(path)),
        )
        .when(marks.draft, |el| {
            el.child(
                div()
                    .px(px(4.))
                    .rounded(px(3.))
                    .bg(draft_colour.opacity(0.14))
                    .text_size(px(8.5))
                    .text_color(draft_colour)
                    .child("D\u{2009}R\u{2009}A\u{2009}F\u{2009}T"),
            )
        })
        .when(marks.dirty, |el| {
            el.child(
                div()
                    .size(px(5.))
                    .rounded_full()
                    .bg(theme.foreground.opacity(0.7)),
            )
        })
}

/// The boundary between two files: a chapter break (decision log
/// 2026-10-07). Space, then the file's icon and its name in tracked
/// capitals, centred over the column, over a short rule. An unsaved file
/// shows a dot; a draft is drawn in the draft colour with a small badge.
/// The `⋯` file menu shows on hover.
///
/// Nothing is pinned: the title bar's crumb names the cursor's file, and
/// the knot and stitch at the top of the view pin as their own lines.
fn separator(
    path: &str,
    column: Option<gpui::Pixels>,
    marks: FileMarks,
    me: &WeakEntity<ContinuousView>,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    let tokens = brink_gpui_shell::theme::current(cx).tokens;
    let draft_colour = brink_gpui_shell::theme::hsla(tokens.draft);
    let rule = if marks.draft {
        draft_colour.opacity(0.45)
    } else {
        theme.border
    };
    let group = SharedString::from(format!("separator-{path}"));
    let menu = {
        let me = me.clone();
        let path = path.to_owned();
        Button::new(SharedString::from(format!("separator-menu-{path}")))
            .ghost()
            .xsmall()
            .icon(IconName::Ellipsis)
            .dropdown_menu(move |menu, _, _| {
                let emit: crate::symbol_menu::Emit = {
                    let me = me.clone();
                    std::rc::Rc::new(move |event, _, cx| {
                        let _ = me.update(cx, |_, cx| cx.emit(ManuscriptEvent::Outline(event)));
                    })
                };
                let act = |action: FileAction| {
                    let me = me.clone();
                    let path = path.clone();
                    move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                        let path = path.clone();
                        let _ = me.update(cx, |_, cx| {
                            cx.emit(ManuscriptEvent::File { path, action });
                        });
                    }
                };
                let copy = {
                    let path = path.clone();
                    move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(path.clone()));
                    }
                };
                let menu = menu
                    .item(PopupMenuItem::new("Play from here").on_click(act(FileAction::Play)))
                    .item(
                        PopupMenuItem::new("Open in Script")
                            .on_click(act(FileAction::OpenInScript)),
                    )
                    .item(
                        PopupMenuItem::new("Reveal in Files")
                            .on_click(act(FileAction::RevealInFiles)),
                    )
                    .item(PopupMenuItem::new("Copy path").on_click(copy))
                    .separator();
                // Then what the Binder offers on the same file.
                crate::file_menu::build(
                    menu,
                    &crate::file_menu::Target::File { path: path.clone() },
                    &emit,
                )
            })
    };
    v_flex()
        .id(group.clone())
        .group(group.clone())
        .w_full()
        .h(px(SEPARATOR_HEIGHT))
        .pt(px(SEPARATOR_SPACE_ABOVE))
        .items_center()
        .gap(px(9.))
        .child(
            // The column, so the title centres over the text rather than
            // the window.
            h_flex()
                .when_some(column, |el, width| el.w(width).max_w_full())
                .when(column.is_none(), |el| el.w_full())
                .h(px(22.))
                .justify_center()
                .child(
                    // The title itself, and the menu hung off its right end
                    // out of the flow, so the title centres on its own.
                    title_row(path, marks, cx)
                        .h_full()
                        // Shown on hover, so a resting break is only its name.
                        .child(
                            div()
                                .absolute()
                                .left_full()
                                .top(px(1.))
                                .pl(px(6.))
                                .invisible()
                                .group_hover(group, |s| s.visible())
                                .child(menu),
                        ),
                ),
        )
        .child(div().w(px(36.)).h(px(1.)).bg(rule))
}
