//! Find in the manuscript (#3729, decision log 2026-12-04, "⌘F in Write
//! opens a find bar for the whole manuscript").
//!
//! In Write, ⌘F opens a bar over the manuscript's top edge, outside every
//! section, and searches every file in manuscript order. Enter and ⇧Enter
//! step through the matches; each is selected in its section and scrolled
//! to, as any reveal is. A section's own find panel, which is what ⌘F
//! opened before, never opens inside it.
//!
//! The matching is the Search tool's ([`crate::search::build_pattern`]),
//! run live on every keystroke against the files as the project holds
//! them, as that tool runs it (no debounce, ruled), and capped the same
//! way. What this module adds is the order and the stepping; the view
//! ([`crate::continuous`]) owns the bar and does the revealing.

use std::ops::Range;

use gpui::{Entity, Subscription};
use gpui_component::input::{EditorState, InputState};
use regex::Regex;

/// The open find bar: its query field and what the query found.
pub(crate) struct FindBar {
    pub(crate) input: Entity<InputState>,
    /// Every match, in manuscript order: the file and the byte range.
    pub(crate) matches: Vec<(String, Range<usize>)>,
    /// Whether [`crate::search::RESULT_CAP`] cut `matches` short.
    pub(crate) capped: bool,
    /// The match selected in its section, if any.
    pub(crate) current: Option<usize>,
    /// Why the query compiled to nothing, if it did not.
    pub(crate) error: Option<String>,
    /// The section showing the current match. It draws its selection while
    /// the bar has focus, so the match is visible as the author types.
    pub(crate) target: Option<Entity<EditorState>>,
    pub(crate) _subscription: Subscription,
}

/// Every match of `pattern` in `files`, in the order given, at most `cap`
/// of them, and whether the cap cut the list short. An empty match (a
/// regex like `a*`) is skipped: there is nothing to select.
pub(crate) fn find_all<'a>(
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
    pattern: &Regex,
    cap: usize,
) -> (Vec<(String, Range<usize>)>, bool) {
    let mut found = Vec::new();
    for (path, source) in files {
        for hit in pattern.find_iter(source) {
            if hit.is_empty() {
                continue;
            }
            if found.len() >= cap {
                return (found, true);
            }
            found.push((path.to_owned(), hit.range()));
        }
    }
    (found, false)
}

/// The match to start on: the first at or after `from` (a file's place in
/// `order` and a byte offset in it), wrapping to the first of all when
/// nothing comes after. `None` when there are no matches.
pub(crate) fn first_from(
    matches: &[(String, Range<usize>)],
    order: &[String],
    from: (usize, usize),
) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    let place = |path: &str| order.iter().position(|p| p == path).unwrap_or(usize::MAX);
    let after = matches
        .iter()
        .position(|(path, range)| (place(path), range.start) >= from);
    Some(after.unwrap_or(0))
}

/// One step from `current` through `len` matches, wrapping: forward with
/// Enter, back with ⇧Enter.
pub(crate) fn step(current: Option<usize>, len: usize, back: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some(match (current, back) {
        (None, false) => 0,
        (None, true) => len - 1,
        (Some(i), false) => (i + 1) % len,
        (Some(i), true) => (i + len - 1) % len,
    })
}

/// What the bar says about its matches: "3 of 120", "No results", or
/// "3 of 1000+" when the cap cut the list short.
pub(crate) fn count_label(current: Option<usize>, len: usize, capped: bool) -> String {
    if len == 0 {
        return "No results".to_owned();
    }
    let total = if capped {
        format!("{len}+")
    } else {
        len.to_string()
    };
    match current {
        Some(i) => format!("{} of {total}", i + 1),
        None => total,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pattern(query: &str) -> Regex {
        crate::search::build_pattern(query, crate::search::SearchOptions::default())
            .expect("a plain query compiles")
    }

    #[test]
    fn matches_come_in_manuscript_order_and_stop_at_the_cap() {
        let files = [("b.ink", "lamp and lamp"), ("a.ink", "a Lamp")];
        let (all, capped) = find_all(files, &pattern("lamp"), 10);
        assert_eq!(
            all,
            [
                ("b.ink".to_owned(), 0..4),
                ("b.ink".to_owned(), 9..13),
                ("a.ink".to_owned(), 2..6),
            ],
            "in the order given, case aside"
        );
        assert!(!capped);
        let (some, capped) = find_all(files, &pattern("lamp"), 2);
        assert_eq!(some.len(), 2);
        assert!(capped);
    }

    #[test]
    fn the_first_match_is_the_one_at_or_after_the_caret() {
        let order = ["a.ink".to_owned(), "b.ink".to_owned()];
        let matches = [
            ("a.ink".to_owned(), 5..9),
            ("b.ink".to_owned(), 0..4),
            ("b.ink".to_owned(), 20..24),
        ];
        assert_eq!(first_from(&matches, &order, (0, 0)), Some(0));
        assert_eq!(
            first_from(&matches, &order, (0, 6)),
            Some(1),
            "past a.ink's"
        );
        assert_eq!(first_from(&matches, &order, (1, 4)), Some(2));
        assert_eq!(first_from(&matches, &order, (1, 21)), Some(0), "wraps");
        assert_eq!(first_from(&[], &order, (0, 0)), None);
    }

    #[test]
    fn stepping_wraps_both_ways() {
        assert_eq!(step(Some(2), 3, false), Some(0));
        assert_eq!(step(Some(0), 3, true), Some(2));
        assert_eq!(step(None, 3, true), Some(2));
        assert_eq!(step(Some(1), 0, false), None);
    }

    #[test]
    fn the_count_says_where_and_how_many() {
        assert_eq!(count_label(Some(2), 120, false), "3 of 120");
        assert_eq!(count_label(Some(0), 1000, true), "1 of 1000+");
        assert_eq!(count_label(None, 0, false), "No results");
    }
}
