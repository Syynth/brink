//! Every manuscript file's exact layout, whether or not it has an editor
//! (`docs/gpui-measured-layout-spec.md` §3.2; decision log 2026-12-03,
//! "Text heights come from one headless measurer in the kit").
//!
//! Each file gets a kit `DisplayMap` built with no editor
//! (`DisplayMap::measuring`): the editor's own wrap and fold map, run over
//! the file's text with the settings a laid-out section wraps with. So a
//! file's rows here are the rows its section would draw, row for row, and
//! where any of its lines sits, before the section exists.
//!
//! The settings are never derived here. They are read off a section that
//! has laid out ([`LayoutCache::set_settings`]), so nothing in brink copies
//! the editor's gutter arithmetic and drifts from it. Every section has the
//! same text column, so one section's settings hold for all of them.
//!
//! What it does not know: an inlay chip widens the text it sits in, and
//! the cache is not told about chips. A section with chips can wrap sooner
//! than its file's rows here. Its drawn height wins on screen (§3.4).

use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

use gpui::App;
use gpui_component::input::{DisplayMap, FoldRange, Rope, WrapSettings};

/// One file's layout.
struct FileLayout {
    path: String,
    /// `None` until the file is first measured.
    map: Option<DisplayMap>,
    /// Whether `map` wraps with the current settings and holds the file's
    /// current text.
    exact: bool,
    /// The folds mirrored onto `map` from the file's section.
    folded: Vec<FoldRange>,
}

/// The layout of every file in the manuscript, in list order.
#[derive(Default)]
pub(crate) struct LayoutCache {
    settings: Option<WrapSettings>,
    files: Vec<FileLayout>,
    index: HashMap<String, usize>,
    /// Files whose rows may have moved since [`Self::take_changed`] last
    /// ran, or every file: the list re-measures exactly these.
    changed: BTreeSet<usize>,
    all_changed: bool,
}

impl LayoutCache {
    /// Start over for a new list of files: every file unmeasured. The
    /// settings are kept, since they belong to the sections, not the files.
    pub(crate) fn reset(&mut self, paths: &[String]) {
        self.files = paths
            .iter()
            .map(|path| FileLayout {
                path: path.clone(),
                map: None,
                exact: false,
                folded: Vec::new(),
            })
            .collect();
        self.index = paths
            .iter()
            .enumerate()
            .map(|(ix, path)| (path.clone(), ix))
            .collect();
        self.changed.clear();
        self.all_changed = true;
    }

    /// The files whose rows may have moved since the last call, or `None`
    /// for every file.
    pub(crate) fn take_changed(&mut self) -> Option<Vec<usize>> {
        let changed = std::mem::take(&mut self.changed);
        if std::mem::take(&mut self.all_changed) {
            return None;
        }
        Some(changed.into_iter().collect())
    }

    /// The settings the sections wrap with now, read off one that has laid
    /// out. A change makes every file stale; it is re-wrapped by [`Self::step`].
    /// Answers whether they changed.
    pub(crate) fn set_settings(&mut self, settings: WrapSettings) -> bool {
        if self.settings.as_ref() == Some(&settings) {
            return false;
        }
        self.settings = Some(settings);
        for file in &mut self.files {
            file.exact = false;
        }
        self.all_changed = true;
        true
    }

    /// The settings files are measured with, once a section has reported
    /// them.
    pub(crate) fn settings(&self) -> Option<&WrapSettings> {
        self.settings.as_ref()
    }

    /// Whether every file is measured with the current settings.
    pub(crate) fn is_complete(&self) -> bool {
        self.settings.is_some() && self.files.iter().all(|file| file.exact)
    }

    /// Whether file `ix` is measured with the current settings.
    pub(crate) fn is_exact(&self, ix: usize) -> bool {
        self.files.get(ix).is_some_and(|file| file.exact)
    }

    /// The rows file `ix` shows (wrapped, less folded), once it is exact.
    pub(crate) fn rows(&self, ix: usize) -> Option<usize> {
        let file = self.files.get(ix).filter(|file| file.exact)?;
        file.map.as_ref().map(DisplayMap::display_row_count)
    }

    /// File `ix`'s rows as last measured, whatever the settings were then:
    /// close until it is exact again. `None` before it is first measured.
    pub(crate) fn rows_hint(&self, ix: usize) -> Option<usize> {
        let file = self.files.get(ix)?;
        file.map.as_ref().map(DisplayMap::display_row_count)
    }

    /// The display row `line` of file `ix` starts on, once the file is
    /// exact. A line inside a fold gives the fold's row.
    pub(crate) fn line_row(&self, ix: usize, line: usize) -> Option<usize> {
        let file = self.files.get(ix).filter(|file| file.exact)?;
        file.map
            .as_ref()
            .map(|map| map.buffer_line_to_display_row(line))
    }

    /// A file's text changed: `range` of its old text became `inserted`,
    /// and `text` is the whole of it now. Applied in place when the file is
    /// exact (only the touched lines are re-wrapped); a file that is not is
    /// measured afresh by [`Self::step`] anyway.
    pub(crate) fn edited(
        &mut self,
        path: &str,
        text: &Rope,
        range: &std::ops::Range<usize>,
        inserted: &str,
        cx: &mut App,
    ) {
        let Some(&ix) = self.index.get(path) else {
            return;
        };
        self.changed.insert(ix);
        let file = &mut self.files[ix];
        match file.map.as_mut() {
            Some(map) if file.exact => {
                let old = map.text().clone();
                // The section's map moves its folds with the text the same
                // way; mirroring them again next frame then finds them equal.
                map.adjust_folds_for_edit(&old, range, inserted);
                map.on_text_changed(text, range, &Rope::from(inserted), cx);
                file.folded = map.folded_ranges().to_vec();
            }
            _ => {
                file.map = None;
                file.exact = false;
            }
        }
    }

    /// Mirror a section's folds onto its file. Cheap when they are unchanged,
    /// which is every frame but the one after a fold or unfold.
    pub(crate) fn set_folds(&mut self, path: &str, folded: &[FoldRange]) {
        let Some(&ix) = self.index.get(path) else {
            return;
        };
        let file = &mut self.files[ix];
        if file.folded == folded {
            return;
        }
        file.folded = folded.to_vec();
        if let Some(map) = file.map.as_mut() {
            apply_folds(map, folded);
        }
        self.changed.insert(ix);
    }

    /// Measure stale files in the order `order` gives (nearest the view
    /// first), for at most `budget`, taking each file's text from `text`.
    /// At least one file is measured per call, so a single file larger than
    /// the budget still gets done. Returns whether stale files remain.
    pub(crate) fn step(
        &mut self,
        order: impl IntoIterator<Item = usize>,
        budget: Duration,
        text: impl Fn(&str, &App) -> Rope,
        cx: &mut App,
    ) -> bool {
        let Some(settings) = self.settings.clone() else {
            return true;
        };
        let started = Instant::now();
        let mut measured_any = false;
        for ix in order {
            let Some(file) = self.files.get_mut(ix) else {
                continue;
            };
            if file.exact {
                continue;
            }
            if measured_any && started.elapsed() >= budget {
                return true;
            }
            match file.map.as_mut() {
                // Text unchanged, settings moved: re-wrap in place, which
                // keeps every line a width change does not move.
                Some(map) => map.set_wrap_settings(&settings, cx),
                None => {
                    let source = text(&file.path, cx);
                    let mut map = DisplayMap::measuring(&source, &settings, cx);
                    apply_folds(&mut map, &file.folded);
                    file.map = Some(map);
                }
            }
            file.exact = true;
            measured_any = true;
            self.changed.insert(ix);
        }
        !self.is_complete()
    }
}

/// Fold exactly `folded` on `map`: they become its candidates, and each is
/// folded.
fn apply_folds(map: &mut DisplayMap, folded: &[FoldRange]) {
    map.set_fold_candidates(folded.to_vec());
    for range in folded {
        map.set_folded(range.start_line, true);
    }
}

/// The files to measure first: outward from `center`, alternating below
/// and above, so the files nearest the view are exact soonest.
pub(crate) fn nearest_first(center: usize, count: usize) -> impl Iterator<Item = usize> {
    let center = center.min(count.saturating_sub(1));
    (0..count)
        .flat_map(move |step| {
            let below = center + step;
            let above = center.checked_sub(step + 1);
            [Some(below).filter(|&ix| ix < count), above]
                .into_iter()
                .flatten()
        })
        .take(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_files_come_first() {
        assert_eq!(nearest_first(2, 6).collect::<Vec<_>>(), [2, 1, 3, 0, 4, 5]);
        assert_eq!(nearest_first(0, 3).collect::<Vec<_>>(), [0, 1, 2]);
        assert_eq!(nearest_first(9, 3).collect::<Vec<_>>(), [2, 1, 0]);
        assert_eq!(nearest_first(0, 0).count(), 0);
    }
}
