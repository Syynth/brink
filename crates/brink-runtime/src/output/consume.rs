//! Transcript consumption: draining completed lines and flushing to text.
//!
//! These methods read from `OutputBuffer::transcript` starting at the read
//! cursor, resolve glue, and either drain a single completed line
//! (`take_first_line`, for the streaming `Line`-at-a-time API) or the whole
//! unread tail at once (`flush_lines`). Reading never rewinds the cursor
//! except via `reset_cursor` (used for locale-hot-swap re-rendering).

use alloc::collections::BTreeMap;
#[cfg(test)]
use alloc::string::String;
use alloc::vec::Vec;

use brink_format::{LineEntry, PluralResolver};

use super::{
    OutputBuffer, OutputPart, ResolvedLine, mark_glue_removals, resolve_first_line_annotated,
    resolve_lines_marked,
};
use crate::program::Program;

impl OutputBuffer {
    /// Returns true if the buffer contains at least one complete line
    /// (a Newline whose effect survived glue resolution, confirmed by
    /// subsequent non-whitespace content).
    ///
    /// A Newline is "committed" when non-whitespace text appears after it
    /// in the buffer — at that point, no future Glue can reach past the
    /// text to eat the Newline.
    ///
    /// O(1): the answer is maintained incrementally as parts are pushed
    /// (`completion.rs`). [`Self::has_completed_line_scan`] is the batch
    /// definition it is held equal to.
    pub(crate) fn has_completed_line(&self) -> bool {
        !self.has_checkpoint()
            && self.completion.is_completed()
            && self.held_from.is_none_or(|from| {
                let before = self.transcript.get(self.cursor..from);
                before.is_some_and(|parts| parts.contains(&OutputPart::Newline))
            })
    }

    /// The batch definition of [`Self::has_completed_line`]: a glue-marking
    /// pass over the unread transcript, then a walk for a committed newline.
    /// This was the production implementation until the incremental state
    /// replaced it; it stays as the reference the property test in
    /// `completion.rs` checks the incremental form against.
    #[cfg(test)]
    pub(crate) fn has_completed_line_scan(&mut self) -> bool {
        if self.has_checkpoint() {
            return false;
        }
        let unread = &self.transcript[self.cursor..];
        if unread.is_empty() {
            return false;
        }

        // Quick check: any newline at all?
        if !unread.iter().any(|p| matches!(p, OutputPart::Newline)) {
            return false;
        }

        // Run glue marking pass to determine which newlines survive.
        // The buffer is reused across calls (see `OutputBuffer::line_scan`):
        // this runs once per VM step, and allocating it here was one zeroed
        // allocation per step (#3565).
        let remove = &mut self.line_scan;
        remove.clear();
        remove.resize(unread.len(), false);
        mark_glue_removals(unread, remove);

        // Walk and find a committed newline: a surviving Newline (not removed,
        // not in after_glue state) followed by VISIBLE content or a tag, as
        // in ink (#3794). Blank content
        // (`""`, an empty list) does not commit it: a later glue still walks
        // back over that content to the newline (issue #3535), exactly as
        // ink's lookahead keeps going until non-whitespace extends the
        // output past the newline (and a blank line is not handed out on
        // the strength of more blank content after it, issue #3533).
        // `after_glue` is likewise cleared only by visible content: ink
        // drops every newline between a glue and the next non-whitespace.
        let mut after_glue = false;
        let mut found_newline = false;

        for (i, part) in unread.iter().enumerate() {
            if remove[i] {
                if matches!(part, OutputPart::Glue) {
                    after_glue = true;
                }
                continue;
            }
            if part.is_visible() {
                if found_newline {
                    return true;
                }
                after_glue = false;
            } else {
                match part {
                    OutputPart::Newline if !after_glue => found_newline = true,
                    OutputPart::Tag(_) if found_newline => return true,
                    OutputPart::Glue => after_glue = true,
                    _ => {}
                }
            }
        }

        false
    }

    /// Drain the first complete line from the buffer, resolving glue
    /// on the drained segment. Returns `(text, tags, element_data)` — the
    /// third element is issue #2108's per-line element-attachment snapshot
    /// (see [`super::OutputPart::ElementAttach`]'s doc for why this is
    /// correct despite the buffer's deferred-commit glue handling: the
    /// resolved slice below stops at THIS line's own completing `Newline`,
    /// so a later run's `ElementAttach`/`ElementAttachEnd` — which live
    /// strictly after that point in the transcript — can never contaminate
    /// it, even though the VM may already have executed them by the time
    /// this method runs). The remainder stays in the buffer for future
    /// calls.
    ///
    /// The returned text includes a trailing `\n` to indicate a complete
    /// line. This matches the convention that `continue_maximally` joins
    /// all single-line results with empty string to produce the same
    /// output as the original `flush_lines` + `finalize_lines`.
    ///
    /// A completed segment that `super::drive_lines` marks
    /// suppressed (issue #2091 — an empty `content`/Fragment capture) is
    /// never handed back as a `Line::Text` of its own: the cursor still
    /// advances past it, but the loop keeps scanning for the next real
    /// completed line instead of yielding a blank one.
    ///
    /// Returns `None` if there is no completed (non-suppressed) line.
    pub(crate) fn take_first_line(
        &mut self,
        program: &Program,
        line_tables: &[Vec<LineEntry>],
        resolver: Option<&dyn PluralResolver>,
    ) -> Option<ResolvedLine> {
        if self.has_checkpoint() {
            return None;
        }

        loop {
            let unread = &self.transcript[self.cursor..];
            if unread.is_empty() {
                return None;
            }

            // Same reused buffer as `has_completed_line` (#3565) — this is
            // the identical glue scan, one line further along.
            let remove = &mut self.line_scan;
            remove.clear();
            remove.resize(unread.len(), false);
            mark_glue_removals(unread, remove);

            // Find the split point: the first surviving Newline (not removed,
            // not in after_glue state) that has visible content or a tag
            // after it — the same walk as `has_completed_line` (#3533, #3535,
            // #3794).
            let mut after_glue = false;
            let mut candidate_newline: Option<usize> = None;

            for (i, part) in unread.iter().enumerate() {
                if remove[i] {
                    if matches!(part, OutputPart::Glue) {
                        after_glue = true;
                    }
                    continue;
                }
                if part.is_visible() {
                    if candidate_newline.is_some() {
                        break;
                    }
                    after_glue = false;
                } else {
                    match part {
                        OutputPart::Newline if !after_glue && candidate_newline.is_none() => {
                            candidate_newline = Some(i);
                        }
                        OutputPart::Tag(_) if candidate_newline.is_some() => break,
                        OutputPart::Glue => after_glue = true,
                        _ => {}
                    }
                }
            }

            let split_at = candidate_newline?;
            if self
                .held_from
                .is_some_and(|from| self.cursor + split_at >= from)
            {
                return None;
            }

            // Resolve the slice through the newline (inclusive). No drain.
            // Seeded with `pending_element` (issue #2108) — the element-
            // attachment state already accumulated before this slice, so a
            // multi-line attach run's second-and-later lines still see it
            // even though the `ElementAttach` part(s) that produced it live
            // before `self.cursor` now (consumed by an earlier call).
            // The slice is a prefix of `unread`, and the marks `line_scan`
            // holds for that prefix are exactly the marks a fresh scan of the
            // slice alone would produce: a glue marks only backwards, and a
            // glue *after* `split_at` could reach into the prefix only by
            // passing over the newline at `split_at` — which it would have
            // marked, and the scan above chose `split_at` precisely because
            // it is unmarked. So the marks are reused rather than recomputed
            // (and re-allocated) per delivered line.
            let slice = &self.transcript[self.cursor..=self.cursor + split_at];
            let ((mut text, tags, suppressed, element, source), next_element) =
                resolve_first_line_annotated(
                    slice,
                    &self.line_scan[..=split_at],
                    self.pending_element.clone(),
                    program,
                    line_tables,
                    resolver,
                    &self.fragments,
                );

            // Advance cursor past the consumed newline — unconditionally: a
            // suppressed line still consumed real transcript space and must
            // not be re-scanned on the next loop iteration.
            self.cursor += split_at + 1;
            self.rescan_completion();

            // The trailing filler entry carries the element-attachment state
            // as of the END of this slice (past this line's own `Newline`, so
            // it reflects any `ElementAttachEnd` that immediately followed it
            // too). Carry that forward for whatever line the next call
            // resolves, whether or not this one is suppressed.
            self.pending_element = next_element;
            if suppressed {
                continue;
            }
            text.push('\n');
            return Some((text, tags, element, source));
        }
    }

    /// The line ink would still deliver when the VM faults: the first
    /// newline that survived glue, whether or not visible content has
    /// followed it yet.
    ///
    /// ink evaluates past a finished line inside the same `Continue`, to
    /// see whether glue reaches back over its newline. A fault in that
    /// lookahead is rolled back with the state snapshot taken at the
    /// newline: the finished line is delivered, and the fault happens
    /// again on the next `Continue`. [`Self::take_first_line`] will not
    /// hand this line out, since it waits for visible content to commit
    /// the newline; at a fault nothing more is coming, so the newline is
    /// as final as it will get. Content after it is the line the fault
    /// interrupted, and ink drops it.
    ///
    /// Reads the transcript even while a capture is open: a fault inside
    /// a function called from an interpolation leaves its capture
    /// unclosed, but the line before it is already in the transcript.
    ///
    /// Returns `None` when no newline survives (a fault mid-line, or after
    /// glue that swallowed the newline), which delivers nothing.
    pub(crate) fn take_line_before_fault(
        &mut self,
        program: &Program,
        line_tables: &[Vec<LineEntry>],
        resolver: Option<&dyn PluralResolver>,
    ) -> Option<ResolvedLine> {
        loop {
            let unread = &self.transcript[self.cursor..];
            if unread.is_empty() {
                return None;
            }
            let remove = &mut self.line_scan;
            remove.clear();
            remove.resize(unread.len(), false);
            mark_glue_removals(unread, remove);

            let mut after_glue = false;
            let mut split: Option<usize> = None;
            for (i, part) in unread.iter().enumerate() {
                if remove[i] {
                    if matches!(part, OutputPart::Glue) {
                        after_glue = true;
                    }
                    continue;
                }
                if part.is_visible() {
                    after_glue = false;
                } else {
                    match part {
                        OutputPart::Newline if !after_glue => {
                            split = Some(i);
                            break;
                        }
                        OutputPart::Glue => after_glue = true,
                        _ => {}
                    }
                }
            }
            let split_at = split?;

            let slice = &self.transcript[self.cursor..=self.cursor + split_at];
            let ((mut text, tags, suppressed, element, source), next_element) =
                resolve_first_line_annotated(
                    slice,
                    &self.line_scan[..=split_at],
                    self.pending_element.clone(),
                    program,
                    line_tables,
                    resolver,
                    &self.fragments,
                );
            self.cursor += split_at + 1;
            self.rescan_completion();
            self.pending_element = next_element;
            if suppressed {
                continue;
            }
            text.push('\n');
            return Some((text, tags, element, source));
        }
    }

    /// Resolve glue and flush to a string (ignoring tags).
    ///
    /// Glue removes the newline immediately before it and any leading
    /// whitespace on the text immediately after it, stitching text together.
    /// Resolve glue and flush to a string. Test-only — only works with
    /// `Text`/`Newline`/`Glue` parts (no `LineRef`/`ValueRef`).
    #[cfg(test)]
    pub fn flush(&mut self) -> String {
        debug_assert!(
            !self.has_checkpoint(),
            "flush() called with active checkpoints"
        );
        let unread = &self.transcript[self.cursor..];
        let program = super::test_dummy_program();
        let result = super::resolve_parts(
            unread,
            &program,
            &[],
            None,
            &self.fragments,
            super::Spaces::Join,
        );
        self.cursor = self.transcript.len();
        self.rescan_completion();
        result
    }

    /// Resolve glue and flush to structured per-line output.
    ///
    /// Each returned element is `(line_text, line_tags, element_data)`. Tags
    /// are associated with the line they appear on in the output stream;
    /// `element_data` (issue #2108) accumulates across lines the same way
    /// `take_first_line` does. Seeded with `pending_element` for the same
    /// reason `take_first_line` seeds it: a run's `ElementAttach` part(s)
    /// may already be behind the cursor if an earlier `take_first_line` call
    /// drained the run's first line(s) before this flush drains the rest.
    pub fn flush_lines(
        &mut self,
        program: &Program,
        line_tables: &[Vec<LineEntry>],
        resolver: Option<&dyn PluralResolver>,
    ) -> Vec<ResolvedLine> {
        debug_assert!(
            !self.has_checkpoint(),
            "flush_lines() called with active checkpoints"
        );
        self.held_from = None;
        let unread = &self.transcript[self.cursor..];
        let remove = &mut self.line_scan;
        remove.clear();
        remove.resize(unread.len(), false);
        mark_glue_removals(unread, remove);
        let (result, carried) = resolve_lines_marked(
            unread,
            remove,
            self.pending_element.clone(),
            program,
            line_tables,
            resolver,
            &self.fragments,
        );
        // Carry the end-of-slice element-attachment state forward, mirroring
        // `take_first_line` — otherwise an `ElementAttachEnd` consumed by this
        // flush is lost and the attach data stays live on every later line
        // (issue #2108 review finding).
        self.pending_element = carried;
        self.cursor = self.transcript.len();
        self.rescan_completion();
        result
    }

    /// The yield-time flush (issue #3533): [`Self::flush_lines`] with ink's
    /// treatment of blank lines at a turn boundary. ink evaluates the lines
    /// after a delivered one inside the same `Continue`, where a blank
    /// line's newline is dropped because the stream still ends in the
    /// delivered newline; it comes back only if non-whitespace content
    /// follows (the state snapshot rewinds and the next `Continue` starts
    /// fresh on it). At `END`, `DONE`, a choice point or running out of
    /// content nothing follows, so trailing blank lines vanish — unless
    /// nothing was delivered this turn yet, in which case the turn's
    /// first `Continue` keeps exactly one of them.
    ///
    /// `flush_lines`' last entry is the trailing filler (content after the
    /// last newline); the rule applies only when that filler is itself
    /// blank, and a line carrying tags is never blank (a tag extends the
    /// line in ink's lookahead).
    pub(crate) fn flush_lines_at_yield(
        &mut self,
        program: &Program,
        line_tables: &[Vec<LineEntry>],
        resolver: Option<&dyn PluralResolver>,
        line_delivered_this_turn: bool,
    ) -> Vec<ResolvedLine> {
        let mut lines = self.flush_lines(program, line_tables, resolver);
        let blank = |line: &ResolvedLine| brink_format::is_blank(&line.0) && line.1.is_empty();
        if lines.last().is_some_and(blank) {
            while lines.len() >= 2
                && blank(&lines[lines.len() - 2])
                && (line_delivered_this_turn || lines.len() > 2)
            {
                let filler = lines.len() - 1;
                lines.remove(filler - 1);
            }
        }
        lines
    }

    /// Returns true if there are unread parts in the transcript.
    pub(crate) fn has_unread(&self) -> bool {
        self.cursor < self.transcript.len()
    }

    /// Returns the full append-only transcript.
    pub fn transcript(&self) -> &[OutputPart] {
        &self.transcript
    }

    /// Reset the read cursor to the beginning for re-rendering.
    pub fn reset_cursor(&mut self) {
        self.cursor = 0;
        self.rescan_completion();
        // At index 0 no attach run has accumulated yet — without this, a
        // locale hot-swap re-render (issue #2108 review finding) would carry
        // the previous pass's element data onto the newly re-drained leading
        // lines.
        self.pending_element = BTreeMap::new();
    }

    /// Returns the number of parts in the transcript.
    pub fn transcript_len(&self) -> usize {
        self.transcript.len()
    }
}
