//! Write mode's scrollbar, and the file marks on its track (decision log
//! 2026-12-03, "Write mode gets a scrollbar with file marks").
//!
//! The manuscript is one `List` over every file, and gpui's list knows the
//! height of only the items it has laid out — an unrendered file counts as
//! nothing. Its own scrollbar handle would size the thumb from the files
//! passed so far, so a long project's thumb would shrink as it is read. This
//! handle sizes the scroll from the manuscript's own model instead: each
//! file's real height once it has laid out, and an estimate from its line
//! count before. The thumb is close from the first frame and exact as the
//! files are seen; the marks read the same model, so they never disagree
//! with the thumb.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

use gpui::{Bounds, ListOffset, ListState, Pixels, Point, Size, point, px, size};
use gpui_component::scroll::ScrollbarHandle;

/// The manuscript's scroll, as the kit's scrollbar drives it. Built afresh
/// each frame over the list and the shared heights: cheap (three handles),
/// and the list is replaced whenever the project reopens.
#[derive(Clone)]
pub(crate) struct ManuscriptScroll {
    pub(crate) list: ListState,
    /// Each file's item height, in list order — see the module doc.
    pub(crate) heights: Rc<RefCell<Vec<f32>>>,
    /// The thumb is being dragged, for the label beside it.
    pub(crate) dragging: Rc<Cell<bool>>,
}

impl ManuscriptScroll {
    /// The whole manuscript's height, as the model has it.
    pub(crate) fn total(&self) -> f32 {
        self.heights.borrow().iter().sum()
    }

    /// Where each file's item starts, in the same units.
    pub(crate) fn starts(&self) -> Vec<f32> {
        starts(&self.heights.borrow())
    }

    /// How far the view is scrolled from the top, as the model has it.
    pub(crate) fn scrolled(&self) -> f32 {
        let top = self.list.logical_scroll_top();
        let heights = self.heights.borrow();
        heights.iter().take(top.item_ix).sum::<f32>() + f32::from(top.offset_in_item)
    }
}

impl ScrollbarHandle for ManuscriptScroll {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.list.viewport_bounds()
    }

    fn offset(&self) -> Point<Pixels> {
        point(px(0.), px(-self.scrolled()))
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        let (item_ix, into) = locate(&self.heights.borrow(), -f32::from(offset.y));
        self.list.scroll_to(ListOffset {
            item_ix,
            offset_in_item: px(into),
        });
    }

    fn content_size(&self) -> Size<Pixels> {
        let viewport = self.list.viewport_bounds().size;
        size(viewport.width, px(self.total()).max(viewport.height))
    }

    fn start_drag(&self) {
        self.dragging.set(true);
        self.list.scrollbar_drag_started();
    }

    fn end_drag(&self) {
        self.dragging.set(false);
        self.list.scrollbar_drag_ended();
    }
}

/// Where each item starts, given every item's height.
pub(crate) fn starts(heights: &[f32]) -> Vec<f32> {
    heights
        .iter()
        .scan(0., |at, h| {
            let start = *at;
            *at += h;
            Some(start)
        })
        .collect()
}

/// The item a scroll of `y` lands in, and how far into it. Past the end is
/// the end of the last item; before the start, the start.
pub(crate) fn locate(heights: &[f32], y: f32) -> (usize, f32) {
    let mut at = 0.;
    for (ix, h) in heights.iter().enumerate() {
        if y < at + h {
            return (ix, (y - at).max(0.));
        }
        at += h;
    }
    match heights.len() {
        0 => (0, 0.),
        n => (n - 1, heights[n - 1]),
    }
}

/// How close two marks may sit on the track, in pixels, before
/// [`group_marks`] merges them.
pub(crate) const MERGE_WITHIN: f32 = 4.;

/// The marks to draw, as runs of files: one run per file when `merge` is
/// off; otherwise each run is the files whose marks fall within
/// [`MERGE_WITHIN`] of the run's first. `at` is each file's mark on the
/// track, in order.
pub(crate) fn group_marks(at: &[f32], merge: bool) -> Vec<Range<usize>> {
    let mut runs: Vec<Range<usize>> = Vec::new();
    for (ix, y) in at.iter().enumerate() {
        match runs.last_mut() {
            Some(run) if merge && y - at[run.start] < MERGE_WITHIN => run.end = ix + 1,
            _ => runs.push(ix..ix + 1),
        }
    }
    runs
}

/// Whether the crowded marks are stacked rather than merged — an internal
/// toggle (View ▸ Stack Crowded Scrollbar Marks) while the choice is made
/// by seeing both (decision log 2026-12-03).
#[derive(Default)]
pub(crate) struct StackMarks(pub(crate) bool);

impl gpui::Global for StackMarks {}

/// Whether the marks show this frame — the kit's rule for its own bar, so
/// they come and go with it: always, in `Always` mode; otherwise while the
/// thumb is dragged, while the pointer is on the bar's edge (`Hover`), and
/// for `idle` after the last scroll.
pub(crate) fn marks_visible(
    mode: gpui_component::scroll::ScrollbarMode,
    hovered: bool,
    dragging: bool,
    scrolled_ago: Option<std::time::Duration>,
    idle: std::time::Duration,
) -> bool {
    use gpui_component::scroll::ScrollbarMode;
    mode == ScrollbarMode::Always
        || dragging
        || (mode == ScrollbarMode::Hover && hovered)
        || scrolled_ago.is_some_and(|ago| ago < idle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scroll_lands_in_the_item_that_holds_it() {
        let heights = [100., 50., 200.];
        assert_eq!(starts(&heights), [0., 100., 150.]);
        assert_eq!(locate(&heights, 0.), (0, 0.));
        assert_eq!(locate(&heights, 120.), (1, 20.));
        assert_eq!(locate(&heights, 150.), (2, 0.));
        assert_eq!(locate(&heights, 999.), (2, 200.), "clamped to the end");
        assert_eq!(locate(&heights, -5.), (0, 0.), "and to the start");
        assert_eq!(locate(&[], 10.), (0, 0.));
    }

    #[test]
    fn crowded_marks_merge_or_stack() {
        let at = [0., 2., 3., 40., 41., 90.];
        assert_eq!(group_marks(&at, true), [0..3, 3..5, 5..6]);
        assert_eq!(
            group_marks(&at, false),
            [0..1, 1..2, 2..3, 3..4, 4..5, 5..6]
        );
        // A run is measured from its first mark, so a long chain of close
        // marks does not swallow the whole track.
        let chain = [0., 3., 6., 9.];
        assert_eq!(group_marks(&chain, true), [0..2, 2..4]);
    }

    #[test]
    fn the_marks_come_and_go_with_the_bar() {
        use gpui_component::scroll::ScrollbarMode::{Always, Hover};
        use std::time::Duration;
        let idle = Duration::from_secs(2);
        assert!(marks_visible(Always, false, false, None, idle));
        assert!(!marks_visible(Hover, false, false, None, idle));
        assert!(marks_visible(Hover, true, false, None, idle), "pointed at");
        assert!(marks_visible(Hover, false, true, None, idle), "dragged");
        assert!(marks_visible(
            Hover,
            false,
            false,
            Some(Duration::from_millis(500)),
            idle
        ));
        assert!(!marks_visible(
            Hover,
            false,
            false,
            Some(Duration::from_secs(3)),
            idle
        ));
    }

    #[test]
    fn the_handle_reports_the_scroll_the_model_has() {
        let list = ListState::new(3, gpui::ListAlignment::Top, px(100.));
        let scroll = ManuscriptScroll {
            list,
            heights: Rc::new(RefCell::new(vec![100., 50., 200.])),
            dragging: Rc::default(),
        };
        assert_eq!(scroll.total(), 350.);
        scroll.set_offset(point(px(0.), px(-120.)));
        let top = scroll.list.logical_scroll_top();
        assert_eq!((top.item_ix, f32::from(top.offset_in_item)), (1, 20.));
        assert_eq!(scroll.scrolled(), 120.);
        assert_eq!(scroll.offset(), point(px(0.), px(-120.)));
    }
}
