//! The layout bench's three numbers, taken from the running manuscript
//! (`docs/gpui-measured-layout-spec.md` §4; decision log 2026-12-03,
//! "Large-project layout is held to a recorded budget").
//!
//! - **Open:** from the manuscript's first frame on a list of files to the
//!   frame every file is exact. Also how much of that was measuring work,
//!   since the work is spread at [`crate::continuous`]'s budget per frame
//!   and the rest is waiting for frames.
//! - **Resize, longest frame:** the slowest manuscript frame while the
//!   view's size is changing, from the start of its `render` to its
//!   after-layout canvas (where the sections in view have re-wrapped).
//! - **Resize, settle:** from the last frame that changed the wrap settings
//!   to the frame every file is exact again.
//! - **Thumb drag, longest frame:** the slowest manuscript frame while the
//!   scrollbar's thumb is held, timed as a resize's frames are. A drag
//!   brings files into view every frame, each drawn for the first time.
//!
//! The harness bench reads [`LayoutTrace::records`]. In the real app,
//! `BRINK_GPUI_LAYOUT_TRACE=1` also writes each record to stderr as it is
//! made, which is how CoreText's numbers are taken.

use std::time::{Duration, Instant};

/// One finished measurement.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TraceRecord {
    /// The first complete layout after a list of files was opened.
    Opened {
        files: usize,
        /// First frame to complete.
        took: Duration,
        /// Of that, time spent measuring.
        work: Duration,
        frames: usize,
    },
    /// A run of frames whose size changed, through to the re-measure.
    Resized {
        /// Frames whose view size differed from the frame before.
        frames: usize,
        /// The slowest manuscript frame among them.
        longest: Duration,
        /// Last wrap-settings change to complete.
        settle: Duration,
        /// Of that, time spent measuring.
        work: Duration,
    },
    /// The frames from the thumb's press to its release.
    Dragged {
        frames: usize,
        /// The slowest manuscript frame among them.
        longest: Duration,
    },
}

impl std::fmt::Display for TraceRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let ms = |d: &Duration| d.as_secs_f64() * 1000.;
        match self {
            Self::Opened {
                files,
                took,
                work,
                frames,
            } => write!(
                f,
                "layout: open {files} files exact in {:.1}ms ({:.1}ms measuring, {frames} frames)",
                ms(took),
                ms(work)
            ),
            Self::Resized {
                frames,
                longest,
                settle,
                work,
            } => write!(
                f,
                "layout: resize over {frames} frames, longest {:.1}ms; exact {:.1}ms after the last change ({:.1}ms measuring)",
                ms(longest),
                ms(settle),
                ms(work)
            ),
            Self::Dragged { frames, longest } => write!(
                f,
                "layout: thumb drag over {frames} frames, longest {:.1}ms",
                ms(longest)
            ),
        }
    }
}

/// The manuscript's trace. Fed by the view each frame; cheap enough to
/// leave on, since it only compares instants.
#[derive(Default)]
pub(crate) struct LayoutTrace {
    /// Write each record to stderr (`BRINK_GPUI_LAYOUT_TRACE`).
    log: bool,
    records: Vec<TraceRecord>,
    /// A list of files was opened and its first complete layout is still
    /// to come; set on the first frame after.
    opening: Option<Opening>,
    awaiting_open: Option<usize>,
    /// The current resize run, if the size has changed since the layout
    /// was last complete.
    resizing: Option<Resizing>,
    /// The current thumb drag: its frames and its slowest.
    dragging: Option<(usize, Duration)>,
    /// This frame's start, from `render`.
    frame_start: Option<Instant>,
    last_size: Option<(f32, f32)>,
}

struct Opening {
    files: usize,
    started: Instant,
    work: Duration,
    frames: usize,
}

struct Resizing {
    frames: usize,
    longest: Duration,
    last_change: Option<Instant>,
    work: Duration,
}

impl LayoutTrace {
    /// A trace that logs when `BRINK_GPUI_LAYOUT_TRACE` is set.
    pub(crate) fn from_env() -> Self {
        Self {
            log: std::env::var_os("BRINK_GPUI_LAYOUT_TRACE").is_some(),
            ..Self::default()
        }
    }

    /// Everything measured so far, oldest first.
    #[cfg_attr(not(test), expect(dead_code, reason = "read by the harness bench"))]
    pub(crate) fn records(&self) -> &[TraceRecord] {
        &self.records
    }

    /// A new list of `files` files: the open is timed from its first frame.
    pub(crate) fn opened(&mut self, files: usize) {
        self.awaiting_open = Some(files);
        self.opening = None;
        self.resizing = None;
    }

    /// A manuscript frame starts (top of `render`).
    pub(crate) fn frame_started(&mut self, now: Instant) {
        self.frame_start = Some(now);
        if let Some(files) = self.awaiting_open.take() {
            self.opening = Some(Opening {
                files,
                started: now,
                work: Duration::ZERO,
                frames: 0,
            });
        }
        if let Some(opening) = &mut self.opening {
            opening.frames += 1;
        }
    }

    /// Whether the scrollbar's thumb is held this frame (top of `render`,
    /// after [`Self::frame_started`]). A release ends the drag's record.
    pub(crate) fn thumb_held(&mut self, held: bool) {
        match (held, self.dragging) {
            (true, None) => self.dragging = Some((0, Duration::ZERO)),
            (false, Some((frames, longest))) => {
                self.dragging = None;
                self.push(TraceRecord::Dragged { frames, longest });
            }
            _ => {}
        }
    }

    /// This frame measured files for `took`.
    pub(crate) fn measured(&mut self, took: Duration) {
        if let Some(opening) = &mut self.opening {
            opening.work += took;
        }
        if let Some(resizing) = &mut self.resizing {
            resizing.work += took;
        }
    }

    /// The wrap settings changed this frame.
    pub(crate) fn settings_changed(&mut self, now: Instant) {
        if self.opening.is_some() {
            return;
        }
        let resizing = self.resizing.get_or_insert_with(Resizing::new);
        resizing.last_change = Some(now);
        resizing.work = Duration::ZERO;
    }

    /// The frame is laid out (the after-layout canvas): `size` is the
    /// view's this frame.
    pub(crate) fn laid_out(&mut self, size: (f32, f32), now: Instant) {
        let changed = self
            .last_size
            .replace(size)
            .is_some_and(|last| last != size);
        let took = self.frame_start.map_or(Duration::ZERO, |at| now - at);
        if let Some((frames, longest)) = &mut self.dragging {
            *frames += 1;
            *longest = (*longest).max(took);
        }
        if changed && self.opening.is_none() {
            let resizing = self.resizing.get_or_insert_with(Resizing::new);
            resizing.frames += 1;
            resizing.longest = resizing.longest.max(took);
        }
    }

    /// Whether every file is exact, checked each frame after measuring.
    pub(crate) fn complete(&mut self, complete: bool, now: Instant) {
        if !complete {
            return;
        }
        if let Some(opening) = self.opening.take() {
            self.push(TraceRecord::Opened {
                files: opening.files,
                took: now - opening.started,
                work: opening.work,
                frames: opening.frames,
            });
        }
        // A size change that moved no wrap (a taller window) has nothing to
        // settle; its run ends when the size stops changing, at the next
        // settings change or open.
        if let Some(Resizing {
            frames,
            longest,
            last_change: Some(last_change),
            work,
        }) = self.resizing.take_if(|r| r.last_change.is_some())
        {
            self.push(TraceRecord::Resized {
                frames,
                longest,
                settle: now - last_change,
                work,
            });
        }
    }

    fn push(&mut self, record: TraceRecord) {
        if self.log {
            eprintln!("{record}");
        }
        self.records.push(record);
    }
}

impl Resizing {
    fn new() -> Self {
        Self {
            frames: 0,
            longest: Duration::ZERO,
            last_change: None,
            work: Duration::ZERO,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn the_open_is_timed_from_its_first_frame_to_complete() {
        let mut trace = LayoutTrace::default();
        let t0 = Instant::now();
        trace.opened(3);
        trace.frame_started(t0 + ms(100));
        trace.laid_out((800., 600.), t0 + ms(105));
        trace.measured(ms(4));
        trace.complete(false, t0 + ms(110));
        trace.frame_started(t0 + ms(116));
        trace.measured(ms(3));
        trace.complete(true, t0 + ms(120));
        assert_eq!(
            trace.records(),
            [TraceRecord::Opened {
                files: 3,
                took: ms(20),
                work: ms(7),
                frames: 2,
            }]
        );
    }

    #[test]
    fn a_resize_records_its_slowest_frame_and_its_settle() {
        let mut trace = LayoutTrace::default();
        let t0 = Instant::now();
        trace.opened(1);
        trace.frame_started(t0);
        trace.laid_out((800., 600.), t0 + ms(1));
        trace.complete(true, t0 + ms(2));
        // Two frames of a drag: the second is the slow one.
        trace.frame_started(t0 + ms(10));
        trace.settings_changed(t0 + ms(10));
        trace.laid_out((780., 600.), t0 + ms(13));
        trace.measured(ms(4));
        trace.complete(false, t0 + ms(14));
        trace.frame_started(t0 + ms(20));
        trace.settings_changed(t0 + ms(20));
        trace.laid_out((760., 600.), t0 + ms(29));
        trace.measured(ms(4));
        trace.complete(false, t0 + ms(30));
        // Still, and measuring to the end.
        trace.frame_started(t0 + ms(40));
        trace.laid_out((760., 600.), t0 + ms(41));
        trace.measured(ms(2));
        trace.complete(true, t0 + ms(45));
        assert_eq!(
            trace.records()[1],
            TraceRecord::Resized {
                frames: 2,
                longest: ms(9),
                settle: ms(25),
                work: ms(6),
            }
        );
    }

    #[test]
    fn a_thumb_drag_records_its_slowest_frame_on_release() {
        let mut trace = LayoutTrace::default();
        let t0 = Instant::now();
        for (at, took, held) in [(0, 2, false), (10, 5, true), (20, 30, true), (60, 4, true)] {
            trace.frame_started(t0 + ms(at));
            trace.thumb_held(held);
            trace.laid_out((800., 600.), t0 + ms(at + took));
        }
        assert!(trace.records().is_empty(), "still held");
        trace.frame_started(t0 + ms(70));
        trace.thumb_held(false);
        assert_eq!(
            trace.records(),
            [TraceRecord::Dragged {
                frames: 3,
                longest: ms(30),
            }]
        );
    }

    #[test]
    fn a_resize_that_moves_no_wrap_records_nothing_yet() {
        let mut trace = LayoutTrace::default();
        let t0 = Instant::now();
        trace.opened(1);
        trace.frame_started(t0);
        trace.laid_out((800., 600.), t0);
        trace.complete(true, t0);
        trace.frame_started(t0 + ms(10));
        trace.laid_out((800., 640.), t0 + ms(12));
        trace.complete(true, t0 + ms(12));
        assert_eq!(trace.records().len(), 1);
    }
}
