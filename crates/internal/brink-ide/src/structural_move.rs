//! Move, reorder, sort, promote and demote, for knots and stitches and for flows.
//!
//! What a declaration owns and how its text changes with its level come from the
//! language ([`brink_ir::source_tools::SourceTools`]). The rest is the same for
//! both.

use brink_ir::source_tools::Level;
use brink_ir::{FileId, SymbolKind};
use rowan::{TextRange, TextSize};

use crate::declarations::{Declared, OpenFile, find, knot_at};
use crate::file_edit::FileEdit;
use crate::structural_result::StructuralResult;

/// Errors that can occur during structural move operations.
#[derive(Debug, thiserror::Error)]
pub enum MoveError {
    #[error("source knot not found")]
    SourceNotFound,
    #[error("destination knot not found")]
    DestinationNotFound,
    #[error("stitch '{name}' not found in knot")]
    StitchNotFound { name: String },
    #[error("name collision: '{name}' already exists in {context}")]
    NameCollision { name: String, context: String },
    #[error("illegal nesting: knot has sub-stitches and cannot be demoted")]
    IllegalNesting,
    #[error("'{name}' is a function, which can't go inside something else")]
    NestedFunction { name: String },
    #[error("the story starts at '{name}', so it can't go inside something else")]
    Start { name: String },
    #[error("'{name}' can't go inside itself")]
    IntoItself { name: String },
    #[error("'{name}' can't have anything nested in it")]
    CannotHold { name: String },
    #[error("'{name}' can't be moved from where it is")]
    Unmovable { name: String },
    #[error("invalid reorder: list is not a permutation of the existing names")]
    InvalidReorder,
}

/// Direction for reorder operations.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub enum Direction {
    Up,
    Down,
}

// ── Reorder and sort ────────────────────────────────────────────────

/// Move a stitch one place up or down within its knot. At the end already, it
/// stays where it is.
pub fn reorder_stitch(
    file: OpenFile<'_>,
    knot: &str,
    stitch: &str,
    direction: Direction,
) -> Result<String, MoveError> {
    let knots = file.knots();
    let stitches = &find(&knots, knot)
        .ok_or(MoveError::SourceNotFound)?
        .stitches;
    let at = stitches
        .iter()
        .position(|it| it.name == stitch)
        .ok_or_else(|| MoveError::StitchNotFound {
            name: stitch.to_owned(),
        })?;
    rearrange(
        file.source(),
        stitches,
        &step(stitches.len(), at, direction),
    )
}

/// Move a knot one place up or down in the file. At the end already, it stays
/// where it is.
pub fn reorder_knot(
    file: OpenFile<'_>,
    knot: &str,
    direction: Direction,
) -> Result<String, MoveError> {
    let knots = file.knots();
    let at = knots
        .iter()
        .position(|it| it.name == knot)
        .ok_or(MoveError::SourceNotFound)?;
    rearrange(file.source(), &knots, &step(knots.len(), at, direction))
}

/// Put the stitches of a knot in `order`, which has each of their names once.
pub fn reorder_stitches(
    file: OpenFile<'_>,
    knot: &str,
    order: &[String],
) -> Result<String, MoveError> {
    let knots = file.knots();
    let stitches = &find(&knots, knot)
        .ok_or(MoveError::SourceNotFound)?
        .stitches;
    if stitches.is_empty() {
        return Ok(file.source().to_owned());
    }
    rearrange(file.source(), stitches, &permutation(stitches, order)?)
}

/// Put the knots of the file in `order`, which has each of their names once.
pub fn reorder_knots(file: OpenFile<'_>, order: &[String]) -> Result<String, MoveError> {
    let knots = file.knots();
    if knots.is_empty() {
        return Err(MoveError::SourceNotFound);
    }
    rearrange(file.source(), &knots, &permutation(&knots, order)?)
}

/// Sort the knots of the file by name. What can't be moved stays where it is.
#[must_use]
pub fn sort_knots(file: OpenFile<'_>) -> String {
    sorted(file.source(), &file.knots())
}

/// Sort the stitches of a knot by name.
#[must_use]
pub fn sort_stitches(file: OpenFile<'_>, knot: &str) -> String {
    let knots = file.knots();
    match find(&knots, knot) {
        Some(knot) => sorted(file.source(), &knot.stitches),
        None => file.source().to_owned(),
    }
}

fn sorted(source: &str, items: &[Declared<'_>]) -> String {
    rearrange(source, items, &sorted_order(items)).unwrap_or_else(|_| source.to_owned())
}

/// Whether sorting `items` leaves them as they are.
pub(crate) fn is_sorted(items: &[Declared<'_>]) -> bool {
    sorted_order(items).is_sorted()
}

fn sorted_order(items: &[Declared<'_>]) -> Vec<usize> {
    let movable = || (0..items.len()).filter(|&at| items[at].region.is_some());
    let mut by_name: Vec<usize> = movable().collect();
    by_name.sort_by_key(|&at| items[at].name.to_lowercase());
    let mut order: Vec<usize> = (0..items.len()).collect();
    for (slot, at) in movable().zip(by_name) {
        order[slot] = at;
    }
    order
}

fn step(len: usize, at: usize, direction: Direction) -> Vec<usize> {
    let mut order: Vec<usize> = (0..len).collect();
    let other = match direction {
        Direction::Up => at.checked_sub(1),
        Direction::Down => Some(at + 1).filter(|&it| it < len),
    };
    if let Some(other) = other {
        order.swap(at, other);
    }
    order
}

/// Where each name of `order` is in `items`.
fn permutation(items: &[Declared<'_>], order: &[String]) -> Result<Vec<usize>, MoveError> {
    let mut left: Vec<Option<&str>> = items.iter().map(|it| Some(it.name)).collect();
    let mut result = Vec::with_capacity(items.len());
    for name in order {
        let at = left
            .iter()
            .position(|it| *it == Some(name))
            .ok_or(MoveError::InvalidReorder)?;
        left[at] = None;
        result.push(at);
    }
    if result.len() != items.len() {
        return Err(MoveError::InvalidReorder);
    }
    Ok(result)
}

/// Put `items[order[n]]` where `items[n]` is now. What is between them stays.
fn rearrange(source: &str, items: &[Declared<'_>], order: &[usize]) -> Result<String, MoveError> {
    let mut edits = Vec::new();
    for (slot, &from) in order.iter().enumerate() {
        if slot == from {
            continue;
        }
        let place = &source[lines(&items[slot])?];
        let mut text = source[lines(&items[from])?].to_owned();
        if place.ends_with('\n') && !text.ends_with('\n') {
            text.push('\n');
        }
        edits.push((lines(&items[slot])?, text));
    }
    Ok(apply(source, TextRange::up_to(TextSize::of(source)), edits))
}

fn lines(item: &Declared<'_>) -> Result<TextRange, MoveError> {
    Ok(region(item)?.lines)
}

fn region(item: &Declared<'_>) -> Result<brink_ir::source_tools::Region, MoveError> {
    item.region.ok_or_else(|| MoveError::Unmovable {
        name: item.name.to_owned(),
    })
}

/// The text in `window` after those of `edits` that are in it.
fn apply(source: &str, window: TextRange, mut edits: Vec<(TextRange, String)>) -> String {
    edits.retain(|(range, _)| window.contains_range(*range));
    edits.sort_by_key(|(range, _)| (range.start(), range.end()));
    let mut result = String::with_capacity(source.len());
    let mut at = window.start();
    for (range, text) in edits {
        result.push_str(&source[TextRange::new(at, range.start())]);
        result.push_str(&text);
        at = range.end();
    }
    result.push_str(&source[TextRange::new(at, window.end())]);
    result
}

// ── Move, promote and demote ────────────────────────────────────────
//
// These aren't checked for what they break: the result is marked safe until the
// caller has run `structural_result::gate_with_source` on it.

/// Move a stitch to the end of another knot.
pub fn move_stitch(
    file: OpenFile<'_>,
    src_knot: &str,
    stitch: &str,
    dest_knot: &str,
) -> Result<StructuralResult, MoveError> {
    let knots = file.knots();
    let from = find(&knots, src_knot).ok_or(MoveError::SourceNotFound)?;
    let to = find(&knots, dest_knot).ok_or(MoveError::DestinationNotFound)?;
    check_free(&to.stitches, stitch, dest_knot)?;
    let item = find_stitch(from, stitch)?;
    Relocation {
        file,
        item,
        from: Some(from),
        to: Some(to),
    }
    .run()
}

/// Make a stitch a knot, right after the one it is in.
pub fn promote_stitch_to_knot(
    file: OpenFile<'_>,
    knot: &str,
    stitch: &str,
) -> Result<StructuralResult, MoveError> {
    let knots = file.knots();
    check_free(&knots, stitch, "top-level knots")?;
    let from = find(&knots, knot).ok_or(MoveError::SourceNotFound)?;
    let item = find_stitch(from, stitch)?;
    Relocation {
        file,
        item,
        from: Some(from),
        to: None,
    }
    .run()
}

/// Make a knot a stitch, at the end of another knot. It can't have stitches, as
/// those don't nest.
pub fn demote_knot_to_stitch(
    file: OpenFile<'_>,
    knot: &str,
    dest_knot: &str,
) -> Result<StructuralResult, MoveError> {
    let knots = file.knots();
    let item = find(&knots, knot).ok_or(MoveError::SourceNotFound)?;
    let to = find(&knots, dest_knot).ok_or(MoveError::DestinationNotFound)?;
    let name = || knot.to_owned();
    if knot == dest_knot {
        return Err(MoveError::IntoItself { name: name() });
    }
    if item.is_function {
        return Err(MoveError::NestedFunction { name: name() });
    }
    if item.is_start {
        return Err(MoveError::Start { name: name() });
    }
    if !item.stitches.is_empty() {
        return Err(MoveError::IllegalNesting);
    }
    check_free(&to.stitches, knot, dest_knot)?;
    Relocation {
        file,
        item,
        from: None,
        to: Some(to),
    }
    .run()
}

/// The name of the knot before `knot` in the file.
#[must_use]
pub fn preceding_knot(file: OpenFile<'_>, knot: &str) -> Option<String> {
    let knots = file.knots();
    let at = knots.iter().position(|it| it.name == knot)?;
    Some(knots[at.checked_sub(1)?].name.to_owned())
}

pub(crate) fn find_stitch<'d, 'a>(
    knot: &'d Declared<'a>,
    stitch: &str,
) -> Result<&'d Declared<'a>, MoveError> {
    find(&knot.stitches, stitch).ok_or_else(|| MoveError::StitchNotFound {
        name: stitch.to_owned(),
    })
}

fn check_free(items: &[Declared<'_>], name: &str, context: &str) -> Result<(), MoveError> {
    match find(items, name) {
        Some(_) => Err(collision(name, context)),
        None => Ok(()),
    }
}

fn collision(name: &str, context: &str) -> MoveError {
    MoveError::NameCollision {
        name: name.to_owned(),
        context: context.to_owned(),
    }
}

/// `item` going from one knot to another, or from or to the top level.
struct Relocation<'d, 'a> {
    file: OpenFile<'a>,
    item: &'d Declared<'a>,
    from: Option<&'d Declared<'a>>,
    to: Option<&'d Declared<'a>>,
}

/// The knot a reference is in, and the names of its stitches.
struct Home<'a> {
    knot: &'a str,
    stitches: Vec<&'a str>,
}

impl Relocation<'_, '_> {
    fn run(&self) -> Result<StructuralResult, MoveError> {
        let source = self.file.source();
        let moved = region(self.item)?;
        let (at, is_empty) = match (self.to, self.from) {
            (Some(knot), _) => {
                let inside = region(knot)?
                    .inside
                    .filter(|_| !knot.is_function)
                    .ok_or_else(|| MoveError::CannotHold {
                        name: knot.name.to_owned(),
                    })?;
                (inside.at, inside.is_empty)
            }
            (None, Some(knot)) => (lines(knot)?.end(), false),
            (None, None) => return Err(MoveError::SourceNotFound),
        };

        let (here, elsewhere): (Vec<_>, Vec<_>) = self
            .references()?
            .into_iter()
            .partition(|edit| edit.file == self.file.file);
        let here: Vec<(TextRange, String)> = here
            .into_iter()
            .map(|edit| (edit.range, edit.new_text))
            .collect();

        let text = self.file.tools().relevel(
            &apply(source, moved.lines, here.clone()),
            level(self.from),
            level(self.to),
            &self.file.indent_unit(),
        );
        let text = if is_empty {
            text.trim_start_matches('\n')
        } else {
            &text
        };

        // The file in three pieces: around what is taken out, and around where it
        // goes.
        let end = TextSize::of(source);
        let (cut, start) = (moved.cut, TextSize::default());
        let piece = |from, to| apply(source, TextRange::new(from, to), here.clone());
        let (before, after) = if at <= cut.start() {
            let rest = piece(at, cut.start()) + &piece(cut.end(), end);
            (piece(start, at), rest)
        } else {
            let at = at.max(cut.end());
            let rest = piece(start, cut.start()) + &piece(cut.end(), at);
            (rest, piece(at, end))
        };

        let mut new_source = before;
        if !new_source.is_empty() && !new_source.ends_with('\n') {
            new_source.push('\n');
        }
        new_source.push_str(text);
        if !new_source.ends_with('\n') {
            new_source.push('\n');
        }
        new_source.push_str(&after);

        Ok(StructuralResult {
            cross_file_edits: elsewhere,
            ..StructuralResult::safe_source(new_source)
        })
    }

    /// The edits after which every reference still goes where it went.
    fn references(&self) -> Result<Vec<FileEdit>, MoveError> {
        let db = self.file.db;
        let analysis = db.analysis();
        let name = self.item.name;
        let qualify = |knot: Option<&Declared<'_>>| match knot {
            Some(knot) => format!("{}.{name}", knot.name),
            None => name.to_owned(),
        };
        let (old, new) = (qualify(self.from), qualify(self.to));
        let moved = lines(self.item)?;

        let mut edits = Vec::new();
        for reference in &analysis.resolutions {
            let Some(target) = analysis.index.symbols.get(&reference.target) else {
                continue;
            };
            // The name in the declaration counts as a reference to it.
            if (target.file, target.range) == (reference.file, reference.range) {
                continue;
            }
            let Some(source) = db.source(reference.file) else {
                continue;
            };
            let goes_along =
                reference.file == self.file.file && moved.contains_range(reference.range);
            let renamed = (target.file == self.file.file)
                .then(|| target.name.strip_prefix(&old))
                .flatten()
                .filter(|rest| rest.is_empty() || rest.starts_with('.'))
                .map(|rest| format!("{new}{rest}"));
            let text = Written::new(&source[reference.range]);
            let goal = renamed.as_deref().unwrap_or(&target.name);

            let path = match target.kind {
                SymbolKind::Knot | SymbolKind::Stitch => {
                    let (before, after) = self.homes(reference.file, reference.range, goes_along);
                    path_to(
                        text.path,
                        goal,
                        &target.name,
                        before.as_ref(),
                        after.as_ref(),
                    )?
                }
                SymbolKind::Label => {
                    let is_stale = text.path.contains('.') && renamed.is_some();
                    let is_apart = goes_along != renamed.is_some();
                    (is_stale || is_apart).then_some(goal)
                }
                _ => None,
            };
            if let Some(path) = path.filter(|path| *path != text.path) {
                edits.push(FileEdit {
                    file: reference.file,
                    range: reference.range,
                    new_text: format!("{}{path}{}", text.module, text.args),
                });
            }
        }
        Ok(edits)
    }

    /// The knot that a reference is in, before and after.
    fn homes(
        &self,
        file: FileId,
        range: TextRange,
        goes_along: bool,
    ) -> (Option<Home<'_>>, Option<Home<'_>>) {
        let name = self.item.name;
        let home = || {
            let (knot, stitches) = knot_at(self.file.db.hir(file)?, range.start())?;
            Some(Home { knot, stitches })
        };
        let before = home();
        let mut after = match (goes_along, self.to) {
            (false, _) => home(),
            (true, Some(knot)) => Some(Home {
                knot: knot.name,
                stitches: knot.stitches.iter().map(|it| it.name).collect(),
            }),
            (true, None) => Some(Home {
                knot: name,
                stitches: Vec::new(),
            }),
        };
        if let Some(home) = after.as_mut().filter(|_| file == self.file.file) {
            if self.from.is_some_and(|knot| knot.name == home.knot) {
                home.stitches.retain(|it| *it != name);
            }
            if self.to.is_some_and(|knot| knot.name == home.knot) {
                home.stitches.push(name);
            }
        }
        (before, after)
    }
}

fn level(knot: Option<&Declared<'_>>) -> Level {
    match knot {
        Some(_) => Level::Nested,
        None => Level::Top,
    }
}

/// A reference as it is in the text: `module::path(args)`.
struct Written<'a> {
    module: &'a str,
    path: &'a str,
    args: &'a str,
}

impl<'a> Written<'a> {
    fn new(text: &'a str) -> Self {
        let (name, args) = text.split_at(text.find('(').unwrap_or(text.len()));
        let (module, path) = name.split_at(name.rfind("::").map_or(0, |at| at + 2));
        Self { module, path, args }
    }
}

/// The name of what `path` goes to, for a path to a knot or stitch in `home`.
fn meaning(path: &str, home: Option<&Home<'_>>) -> String {
    match home {
        Some(home) if home.stitches.contains(&path) => format!("{}.{path}", home.knot),
        _ => path.to_owned(),
    }
}

/// How to write a path that went to `old` in `before`, to go to `goal` in `after`.
/// `None` if it can stay as it is.
fn path_to<'a>(
    path: &str,
    goal: &'a str,
    old: &str,
    before: Option<&Home<'_>>,
    after: Option<&Home<'_>>,
) -> Result<Option<&'a str>, MoveError> {
    if meaning(path, after) == goal {
        return Ok(None);
    }
    // It went there by some other rule, which the move doesn't touch.
    if goal == old && meaning(path, before) != old {
        return Ok(None);
    }
    let short = after
        .and_then(|home| goal.strip_prefix(home.knot)?.strip_prefix('.'))
        .unwrap_or(goal);
    if meaning(short, after) != goal {
        // A knot and a stitch have the same name here, and the stitch wins.
        return Err(collision(short, after.map_or("", |home| home.knot)));
    }
    Ok(Some(short))
}

// ── Tests ───────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::IdeSession;

    // ── doc-block attachment tests ──────────────────────────────────

    /// A project of one `.ink` file.
    fn ink(source: &str) -> IdeSession {
        project(&[("main.ink", source)])
    }

    fn project(files: &[(&str, &str)]) -> IdeSession {
        let mut session = IdeSession::new();
        for (path, source) in files {
            session.update_and_analyze(path, (*source).to_owned());
        }
        session
    }

    /// The first file of the project.
    fn open(session: &IdeSession) -> OpenFile<'_> {
        ["main.ink", "main.brink"]
            .iter()
            .find_map(|path| session.open_file(path))
            .expect("the file is in the project")
    }

    #[test]
    fn reorder_knot_carries_doc_block() {
        let source = "\
=== alpha ===
Alpha.
/// Beta's doc.
=== beta ===
Beta.
";
        let result = reorder_knot(open(&ink(source)), "beta", Direction::Up).unwrap();
        let doc = result.find("/// Beta's doc.").unwrap();
        let beta = result.find("=== beta ===").unwrap();
        let alpha = result.find("=== alpha ===").unwrap();
        assert!(
            doc < beta && beta < alpha,
            "doc travels with beta: {result}"
        );
        assert!(
            result.starts_with("/// Beta's doc.\n=== beta ==="),
            "doc stays directly attached: {result}"
        );
    }

    #[test]
    fn reorder_knots_keeps_each_doc_attached() {
        let source = "\
/// A doc.
=== a ===
A.
/// B doc.
=== b ===
B.
";
        let result = reorder_knots(open(&ink(source)), &["b", "a"].map(String::from)).unwrap();
        assert!(
            result.contains("/// B doc.\n=== b ==="),
            "b keeps its doc: {result}"
        );
        assert!(
            result.contains("/// A doc.\n=== a ==="),
            "a keeps its doc: {result}"
        );
    }

    #[test]
    fn reorder_stitch_carries_doc_block() {
        let source = "\
=== k ===
= alpha
Alpha.
/// Beta's doc.
= beta
Beta.
";
        let result = reorder_stitch(open(&ink(source)), "k", "beta", Direction::Up).unwrap();
        assert!(
            result.contains("/// Beta's doc.\n= beta"),
            "doc stays attached to beta: {result}"
        );
        assert!(
            result.find("= beta").unwrap() < result.find("= alpha").unwrap(),
            "{result}"
        );
    }

    #[test]
    fn move_stitch_carries_doc_and_leaves_neighbors() {
        let source = "\
=== src ===
/// Mine.
= movable
Content.
/// Stays here.
= keeper
Kept.
=== dst ===
Dest.
";
        let result = move_stitch(open(&ink(source)), "src", "movable", "dst").unwrap();
        let s = result.new_source.as_deref().unwrap();
        assert!(
            s.contains("/// Mine.\n= movable"),
            "doc travels with the moved stitch: {s}"
        );
        assert!(
            s.contains("/// Stays here.\n= keeper"),
            "the neighbor keeps its doc: {s}"
        );
        let dst = s.find("=== dst ===").unwrap();
        assert!(
            s.find("/// Mine.").unwrap() > dst,
            "moved doc lives in the destination knot: {s}"
        );
    }

    #[test]
    fn promote_stitch_keeps_doc_above_new_knot_header() {
        let source = "\
=== parent ===
Intro.
/// Promoted doc.
= riser
Body.
";
        let result = promote_stitch_to_knot(open(&ink(source)), "parent", "riser").unwrap();
        let s = result.new_source.as_deref().unwrap();
        assert!(
            s.contains("/// Promoted doc.\n=== riser ==="),
            "doc precedes the promoted header: {s}"
        );
    }

    #[test]
    fn demote_knot_keeps_doc_and_does_not_steal_neighbors() {
        let source = "\
=== dest ===
Dest.
/// Sinking doc.
=== sinker ===
Body.
/// Neighbor doc.
=== neighbor ===
N.
";
        let result = demote_knot_to_stitch(open(&ink(source)), "sinker", "dest").unwrap();
        let s = result.new_source.as_deref().unwrap();
        assert!(
            s.contains("/// Sinking doc.\n= sinker"),
            "doc precedes the demoted header: {s}"
        );
        assert!(
            s.contains("/// Neighbor doc.\n=== neighbor ==="),
            "the following knot keeps its doc: {s}"
        );
    }

    // ── same-file reference requalification ─────────────────────────

    #[test]
    fn promote_requalifies_same_file_reference() {
        let source = "\
=== intro ===
Intro.
= evidence
The evidence.
-> END
=== other ===
-> intro.evidence
";
        let result = promote_stitch_to_knot(open(&ink(source)), "intro", "evidence").unwrap();
        let s = result.new_source.as_deref().unwrap();
        assert!(
            s.contains("=== evidence ==="),
            "stitch promoted to a top-level knot: {s}"
        );
        assert!(
            s.contains("-> evidence\n"),
            "the same-file reference is rewritten to the bare promoted name: {s}"
        );
        assert!(
            !s.contains("intro.evidence"),
            "no dangling qualified reference to the old stitch remains: {s}"
        );
        // The same-file edit is folded into new_source, not emitted as cross-file.
        assert!(
            result.cross_file_edits.is_empty(),
            "same-file edits do not leak into cross_file_edits (count {})",
            result.cross_file_edits.len()
        );
    }

    #[test]
    fn demote_requalifies_same_file_reference() {
        let source = "\
=== dest ===
Dest.
=== mover ===
Body.
-> END
=== other ===
-> mover
";
        let result = demote_knot_to_stitch(open(&ink(source)), "mover", "dest").unwrap();
        let s = result.new_source.as_deref().unwrap();
        assert!(
            s.contains("= mover"),
            "knot demoted to a stitch of dest: {s}"
        );
        assert!(
            s.contains("-> dest.mover"),
            "the same-file reference is requalified to dest.mover: {s}"
        );
        assert!(
            result.cross_file_edits.is_empty(),
            "same-file edits do not leak into cross_file_edits (count {})",
            result.cross_file_edits.len()
        );
    }

    #[test]
    fn move_stitch_requalifies_same_file_reference() {
        let source = "\
=== src ===
= movable
Body.
-> END
=== dst ===
Dest.
=== other ===
-> src.movable
";
        let result = move_stitch(open(&ink(source)), "src", "movable", "dst").unwrap();
        let s = result.new_source.as_deref().unwrap();
        assert!(
            s.contains("-> dst.movable"),
            "the same-file reference follows the stitch to its new parent: {s}"
        );
        assert!(
            !s.contains("src.movable"),
            "no dangling reference to the old qualification remains: {s}"
        );
        assert!(
            result.cross_file_edits.is_empty(),
            "same-file edits do not leak into cross_file_edits (count {})",
            result.cross_file_edits.len()
        );
    }

    // ── reorder_stitch tests ────────────────────────────────────────

    #[test]
    fn reorder_stitch_down() {
        let source = "\
=== my_knot ===
= alpha
Alpha content.
= beta
Beta content.
= gamma
Gamma content.
";
        let result =
            reorder_stitch(open(&ink(source)), "my_knot", "alpha", Direction::Down).unwrap();
        // beta should now come before alpha
        let beta_pos = result.find("= beta").unwrap();
        let alpha_pos = result.find("= alpha").unwrap();
        assert!(
            beta_pos < alpha_pos,
            "beta should come before alpha after moving alpha down"
        );
    }

    #[test]
    fn reorder_stitch_up() {
        let source = "\
=== my_knot ===
= alpha
Alpha content.
= beta
Beta content.
= gamma
Gamma content.
";
        let result = reorder_stitch(open(&ink(source)), "my_knot", "beta", Direction::Up).unwrap();
        let beta_pos = result.find("= beta").unwrap();
        let alpha_pos = result.find("= alpha").unwrap();
        assert!(
            beta_pos < alpha_pos,
            "beta should come before alpha after moving beta up"
        );
    }

    // ── order-based reorder tests ───────────────────────────────────

    #[test]
    fn reorder_stitches_moves_first_to_last() {
        let source = "\
=== my_knot ===
= alpha
Alpha content.
= beta
Beta content.
= gamma
Gamma content.
";
        // Move alpha to the end in one op (a multi-slot move the ±1 API can't do).
        let order = ["beta", "gamma", "alpha"].map(String::from);
        let result = reorder_stitches(open(&ink(source)), "my_knot", &order).unwrap();
        let a = result.find("= alpha").unwrap();
        let b = result.find("= beta").unwrap();
        let g = result.find("= gamma").unwrap();
        assert!(b < g && g < a, "order should be beta, gamma, alpha");
        // Content travels with each stitch.
        assert!(result.contains("= alpha\nAlpha content."));
    }

    #[test]
    fn reorder_stitches_identity_is_noop() {
        let source = "\
=== k ===
= a
A.
= b
B.
";
        let order = ["a", "b"].map(String::from);
        assert_eq!(
            reorder_stitches(open(&ink(source)), "k", &order).unwrap(),
            source
        );
    }

    #[test]
    fn reorder_stitches_rejects_non_permutation() {
        let source = "=== k ===\n= a\nA.\n= b\nB.\n";
        // Wrong length, unknown name, and duplicate all rejected.
        assert!(reorder_stitches(open(&ink(source)), "k", &["a".to_owned()]).is_err());
        assert!(
            reorder_stitches(open(&ink(source)), "k", &["a", "zzz"].map(String::from)).is_err()
        );
        assert!(reorder_stitches(open(&ink(source)), "k", &["a", "a"].map(String::from)).is_err());
    }

    #[test]
    fn reorder_knots_moves_to_arbitrary_position() {
        let source = "\
=== one ===
One.
=== two ===
Two.
=== three ===
Three.
";
        let order = ["three", "one", "two"].map(String::from);
        let result = reorder_knots(open(&ink(source)), &order).unwrap();
        let o = result.find("=== one ===").unwrap();
        let t = result.find("=== two ===").unwrap();
        let th = result.find("=== three ===").unwrap();
        assert!(th < o && o < t, "order should be three, one, two");
    }

    #[test]
    fn reorder_knots_preserves_preamble() {
        let source = "\
VAR x = 1
// preamble comment
=== a ===
A.
=== b ===
B.
";
        let result = reorder_knots(open(&ink(source)), &["b", "a"].map(String::from)).unwrap();
        assert!(result.starts_with("VAR x = 1\n// preamble comment\n"));
        assert!(result.find("=== b ===").unwrap() < result.find("=== a ===").unwrap());
    }

    #[test]
    fn reorder_stitch_at_boundary_is_noop() {
        let source = "\
=== my_knot ===
= alpha
Alpha content.
= beta
Beta content.
";
        // Moving first stitch up is a no-op.
        let result = reorder_stitch(open(&ink(source)), "my_knot", "alpha", Direction::Up).unwrap();
        assert_eq!(result, source);

        // Moving last stitch down is a no-op.
        let result =
            reorder_stitch(open(&ink(source)), "my_knot", "beta", Direction::Down).unwrap();
        assert_eq!(result, source);
    }

    #[test]
    fn reorder_stitch_not_found() {
        let source = "\
=== my_knot ===
= alpha
Content.
";
        let err = reorder_stitch(open(&ink(source)), "my_knot", "nonexistent", Direction::Up)
            .unwrap_err();
        assert!(matches!(err, MoveError::StitchNotFound { .. }));
    }

    #[test]
    fn reorder_stitch_knot_not_found() {
        let source = "\
=== my_knot ===
= alpha
Content.
";
        let err =
            reorder_stitch(open(&ink(source)), "other_knot", "alpha", Direction::Up).unwrap_err();
        assert!(matches!(err, MoveError::SourceNotFound));
    }

    #[test]
    fn reorder_preserves_surrounding_content() {
        let source = "\
VAR x = 0
=== first_knot ===
= alpha
Alpha.
= beta
Beta.
=== second_knot ===
Second knot content.
";
        let result =
            reorder_stitch(open(&ink(source)), "first_knot", "alpha", Direction::Down).unwrap();
        assert!(result.starts_with("VAR x = 0\n"));
        assert!(result.contains("=== second_knot ==="));
        assert!(result.contains("Second knot content."));
    }

    // ── reorder_knot tests ─────────────────────────────────────────

    #[test]
    fn reorder_knot_down() {
        let source = "\
=== alpha ===
Alpha content.
=== beta ===
Beta content.
=== gamma ===
Gamma content.
";
        let result = reorder_knot(open(&ink(source)), "alpha", Direction::Down).unwrap();
        let beta_pos = result.find("=== beta ===").unwrap();
        let alpha_pos = result.find("=== alpha ===").unwrap();
        assert!(
            beta_pos < alpha_pos,
            "beta should come before alpha after moving alpha down"
        );
    }

    #[test]
    fn reorder_knot_up() {
        let source = "\
=== alpha ===
Alpha content.
=== beta ===
Beta content.
=== gamma ===
Gamma content.
";
        let result = reorder_knot(open(&ink(source)), "beta", Direction::Up).unwrap();
        let beta_pos = result.find("=== beta ===").unwrap();
        let alpha_pos = result.find("=== alpha ===").unwrap();
        assert!(
            beta_pos < alpha_pos,
            "beta should come before alpha after moving beta up"
        );
    }

    #[test]
    fn reorder_knot_at_boundary_is_noop() {
        let source = "\
=== alpha ===
Alpha content.
=== beta ===
Beta content.
";
        let result = reorder_knot(open(&ink(source)), "alpha", Direction::Up).unwrap();
        assert_eq!(result, source);

        let result = reorder_knot(open(&ink(source)), "beta", Direction::Down).unwrap();
        assert_eq!(result, source);
    }

    #[test]
    fn reorder_knot_not_found() {
        let source = "\
=== alpha ===
Content.
";
        let err = reorder_knot(open(&ink(source)), "nonexistent", Direction::Up).unwrap_err();
        assert!(matches!(err, MoveError::SourceNotFound));
    }

    #[test]
    fn reorder_knot_preserves_preamble() {
        let source = "\
VAR x = 0
VAR y = 1
=== alpha ===
Alpha.
=== beta ===
Beta.
";
        let result = reorder_knot(open(&ink(source)), "alpha", Direction::Down).unwrap();
        assert!(result.starts_with("VAR x = 0\nVAR y = 1\n"));
        let beta_pos = result.find("=== beta ===").unwrap();
        let alpha_pos = result.find("=== alpha ===").unwrap();
        assert!(beta_pos < alpha_pos);
    }

    // ── references ──────────────────────────────────────────────────

    fn new_source(result: Result<StructuralResult, MoveError>) -> String {
        result.unwrap().new_source.unwrap()
    }

    #[test]
    fn a_path_is_as_short_as_it_can_be() {
        let home = |knot| {
            Some(Home {
                knot,
                stitches: if knot == "B" { vec!["S"] } else { vec![] },
            })
        };
        let old = Home {
            knot: "A",
            stitches: vec!["S"],
        };
        let path = |path, goal, was, after: Option<Home<'_>>| {
            path_to(path, goal, was, Some(&old), after.as_ref())
                .unwrap()
                .map(str::to_owned)
        };
        // A.S goes to B.
        assert_eq!(path("A.S", "B.S", "A.S", home("B")).unwrap(), "S");
        assert_eq!(path("A.S", "B.S", "A.S", home("C")).unwrap(), "B.S");
        assert_eq!(path("S", "B.S", "A.S", home("A")).unwrap(), "B.S");
        assert_eq!(path("S", "B.S", "A.S", home("B")), None);
        // A.S goes to the top level.
        assert_eq!(path("A.S", "S", "A.S", home("C")).unwrap(), "S");
        // S goes into B.
        assert_eq!(path("S", "B.S", "S", home("C")).unwrap(), "B.S");
        assert_eq!(path("S", "B.S", "S", home("B")), None);
    }

    #[test]
    fn a_reference_keeps_its_module_and_arguments() {
        let written = Written::new("m::tavern.bar(1, m::x)");
        assert_eq!(
            (written.module, written.path, written.args),
            ("m::", "tavern.bar", "(1, m::x)")
        );
        assert_eq!(Written::new("bar").path, "bar");
    }

    #[test]
    fn a_moved_stitch_still_reaches_what_it_left() {
        let source = "\
=== src ===
-> movable
= movable
-> other
= other
-> DONE
=== dst ===
Dest.
-> DONE
";
        let result = new_source(move_stitch(open(&ink(source)), "src", "movable", "dst"));
        assert_eq!(
            result,
            "\
=== src ===
-> dst.movable
= other
-> DONE
=== dst ===
Dest.
-> DONE
= movable
-> src.other
"
        );
    }

    #[test]
    fn labels_in_a_moved_stitch_are_still_found() {
        let source = "\
=== src ===
{movable.top} {src.movable.top}
-> movable
= movable
- (top) Hi.
{top > 2: -> DONE}
-> top
=== dst ===
-> DONE
";
        let result = new_source(move_stitch(open(&ink(source)), "src", "movable", "dst"));
        assert!(
            result.contains("{dst.movable.top} {dst.movable.top}\n-> dst.movable\n"),
            "{result}"
        );
        assert!(result.contains("{top > 2: -> DONE}\n-> top\n"), "{result}");
    }

    #[test]
    fn a_move_does_not_send_a_reference_elsewhere() {
        // `-> bar` in `tavern` goes to the knot. After this it would go to the
        // stitch, and nothing would say so.
        let source = "\
=== tavern ===
-> bar
=== bar ===
-> DONE
=== other ===
-> DONE
= bar
-> DONE
";
        let result = move_stitch(open(&ink(source)), "other", "bar", "tavern");
        assert!(
            matches!(&result, Err(MoveError::NameCollision { context, .. }) if context == "tavern"),
        );
        let source = source.replace("-> bar\n", "-> DONE\n");
        assert!(move_stitch(open(&ink(&source)), "other", "bar", "tavern").is_ok());
    }

    #[test]
    fn what_cannot_be_demoted_is_refused() {
        let source = "\
=== a ===
-> DONE
=== function f ===
~ return 1
=== b ===
-> DONE
= c
-> DONE
";
        let session = ink(source);
        let demote = |knot, dest| demote_knot_to_stitch(open(&session), knot, dest);
        assert!(matches!(
            demote("f", "a"),
            Err(MoveError::NestedFunction { .. })
        ));
        assert!(matches!(
            demote("a", "f"),
            Err(MoveError::CannotHold { .. })
        ));
        assert!(matches!(
            demote("a", "a"),
            Err(MoveError::IntoItself { .. })
        ));
        assert!(matches!(demote("b", "a"), Err(MoveError::IllegalNesting)));
    }

    #[test]
    fn a_stitch_before_the_first_knot_stays_there() {
        let source = "-> foo\n= foo\n-> DONE\n=== b ===\n-> DONE\n=== a ===\n-> DONE\n";
        let session = ink(source);
        assert!(matches!(
            reorder_knot(open(&session), "b", Direction::Up),
            Err(MoveError::Unmovable { .. })
        ));
        assert_eq!(
            sort_knots(open(&session)),
            "-> foo\n= foo\n-> DONE\n=== a ===\n-> DONE\n=== b ===\n-> DONE\n"
        );
    }

    #[test]
    fn an_indent_goes_with_its_header() {
        // Without a line break at the end, this was one line.
        let source = "  === k ===\n  = b\n  B.\n  = a\n  A.";
        let session = ink(source);
        assert_eq!(
            sort_stitches(open(&session), "k"),
            "  === k ===\n  = a\n  A.\n  = b\n  B.\n"
        );
        let source = "  === b ===\nB.\n=== a ===\nA.\n";
        assert_eq!(
            sort_knots(open(&ink(source))),
            "=== a ===\nA.\n  === b ===\nB.\n"
        );
    }

    #[test]
    fn sorting_takes_docs_along() {
        let source = "=== b ===\nB.\n/// About a.\n=== a ===\nA.";
        assert_eq!(
            sort_knots(open(&ink(source))),
            "/// About a.\n=== a ===\nA.\n=== b ===\nB.\n"
        );
    }

    // ── `.brink` ────────────────────────────────────────────────────

    fn native(source: &str) -> IdeSession {
        project(&[("main.brink", source)])
    }

    /// The text after a move, which mustn't break anything.
    fn safe(session: &IdeSession, result: Result<StructuralResult, MoveError>) -> String {
        let result = result.unwrap();
        let source = result.new_source.unwrap();
        let introduced = crate::structural_result::gate_with_source(
            session.db(),
            open(session).path(),
            &source,
            &result.cross_file_edits,
        );
        assert_eq!(introduced.len(), 0, "{introduced:?}\n{source}");
        source
    }

    const TAVERN: &str = "\
flow main() {
  -> tavern.cellar
}

flow tavern() {
  Before.

  flow bar() {
    At the bar.
    -> cellar
  }

  // A note.
  /// The cellar.
  @[effects(pure)]
  flow cellar() {
    Dark.
  }

  After.
  -> bar
}

const GOLD = 3

/// Somewhere else.
flow street() {
  -> DONE
}
";

    #[test]
    fn a_flow_trades_places_and_what_is_between_stays() {
        let session = native(TAVERN);
        let result = reorder_knot(open(&session), "street", Direction::Up).unwrap();
        let (street, gold, tavern) = (
            result.find("/// Somewhere else.\nflow street").unwrap(),
            result.find("const GOLD").unwrap(),
            result.find("flow tavern").unwrap(),
        );
        assert!(street < gold && gold < tavern, "{result}");

        let order = ["cellar", "bar"].map(String::from);
        let result = reorder_stitches(open(&session), "tavern", &order).unwrap();
        assert!(
            result.contains(
                "  Before.

  /// The cellar.
  @[effects(pure)]
  flow cellar() {
    Dark.
  }

  // A note.
  flow bar() {
    At the bar.
    -> cellar
  }

  After.
"
            ),
            "{result}"
        );
    }

    #[test]
    fn a_nested_flow_is_promoted() {
        let session = native(TAVERN);
        let result = safe(
            &session,
            promote_stitch_to_knot(open(&session), "tavern", "cellar"),
        );
        assert_eq!(
            result,
            "\
flow main() {
  -> cellar
}

flow tavern() {
  Before.

  flow bar() {
    At the bar.
    -> cellar
  }

  // A note.

  After.
  -> bar
}

/// The cellar.
@[effects(pure)]
flow cellar() {
  Dark.
}

const GOLD = 3

/// Somewhere else.
flow street() {
  -> DONE
}
"
        );
    }

    #[test]
    fn a_flow_is_demoted_and_comes_back() {
        let source = "\
flow main() {
  -> bar
}

flow bar() {
  At the bar.

    Further in.
  -> bar
}

flow tavern() {
  -> DONE
}
";
        let session = native(source);
        let nested = safe(
            &session,
            demote_knot_to_stitch(open(&session), "bar", "tavern"),
        );
        assert_eq!(
            nested,
            "\
flow main() {
  -> tavern.bar
}

flow tavern() {
  -> DONE

    flow bar() {
      At the bar.

        Further in.
      -> bar
    }
}
"
        );
        let session = native(&nested);
        let back = safe(
            &session,
            promote_stitch_to_knot(open(&session), "tavern", "bar"),
        );
        assert!(
            back.ends_with(
                "\
flow tavern() {
  -> DONE
}

flow bar() {
  At the bar.

    Further in.
  -> bar
}
"
            ),
            "{back}"
        );
    }

    #[test]
    fn a_nested_flow_moves_into_an_empty_one() {
        for empty in ["flow empty() {}\n", "flow empty() {\n}\n"] {
            let source = format!("{empty}\n{TAVERN}");
            let session = native(&source);
            let result = safe(
                &session,
                move_stitch(open(&session), "tavern", "bar", "empty"),
            );
            assert!(
                result.starts_with(
                    "\
flow empty() {
    flow bar() {
      At the bar.
      -> tavern.cellar
    }
}
"
                ),
                "{result}"
            );
            assert!(result.contains("  After.\n  -> empty.bar\n}"), "{result}");
        }
    }

    #[test]
    fn what_cannot_hold_a_flow_is_refused() {
        let source = "\
flow a() {
  -> DONE
}

flow code() ~{
  let x = 1;
}

fn f() {
  let x = 1;
}

module m {
  flow inner() {
    -> DONE
  }
}
";
        let session = native(source);
        let demote = |knot, dest| demote_knot_to_stitch(open(&session), knot, dest);
        for dest in ["code", "f"] {
            assert!(matches!(
                demote("a", dest),
                Err(MoveError::CannotHold { .. })
            ));
        }
        assert!(matches!(
            demote("f", "a"),
            Err(MoveError::NestedFunction { .. })
        ));
        assert!(matches!(
            demote("inner", "a"),
            Err(MoveError::Unmovable { .. })
        ));
        let session = native(TAVERN);
        assert!(matches!(
            demote_knot_to_stitch(open(&session), "main", "street"),
            Err(MoveError::Start { .. })
        ));
    }

    #[test]
    fn a_flow_without_its_end_is_left_alone() {
        let session = native("flow b() {\n  -> DONE\n}\n\nflow a() {\n  Hi.\n");
        assert!(matches!(
            reorder_knot(open(&session), "a", Direction::Up),
            Err(MoveError::Unmovable { .. })
        ));
        assert_eq!(sort_knots(open(&session)), open(&session).source());
    }
}
