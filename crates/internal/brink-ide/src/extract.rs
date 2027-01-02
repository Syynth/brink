//! Lift selected lines into a new knot or function (#315 H).
//!
//! - [`extract_to_knot`] makes a knot or flow, and calls it as a tunnel, so the
//!   story comes back to where the lines were. If they end with a divert, it
//!   wouldn't, and the call is a plain divert.
//! - [`extract_to_function`] makes a function, and calls it: as text if the
//!   selection is one line of text, as a statement otherwise.
//!
//! The selection grows to whole lines, and the new declaration goes at the end of
//! the file. What to extract and when to refuse is decided here, for both
//! languages. `brink_ir::source_tools` writes the text.
//!
//! No parameters are passed along. If the lines use a local from outside them, the
//! result says so in [`StructuralResult::introduced`], like anything else the edit
//! would break.

use brink_ir::hir::visit::{ContentContext, HirVisitor, visit};
use brink_ir::source_tools::{Body, CallForm, Cut, Declaration, DeclarationKind, dedent};
use brink_ir::{Choice, Content, Divert, HirFile, Knot, LambdaExpr, Provenance, Return, Stmt};
use rowan::{TextRange, TextSize};

use crate::declarations::OpenFile;
use crate::structural_result::{StructuralResult, gate_with_source};

/// Errors that can occur while computing an extract op.
#[derive(Debug, thiserror::Error)]
pub enum ExtractError {
    #[error("file not loaded")]
    FileNotFound,
    #[error("empty selection: nothing to extract")]
    EmptySelection,
    #[error(transparent)]
    Cut(#[from] Cut),
    #[error("name collision: '{0}' already exists as a top-level knot")]
    NameCollision(String),
    #[error("name collision: '{0}' already exists as a variable, const, or list")]
    VarCollision(String),
    #[error("invalid extraction name: '{0}'")]
    InvalidName(String),
    #[error("selection cannot be a function body: it contains a divert, choice, or gather")]
    IllegalFunctionBody,
    #[error("selection returns from the knot or function it is in")]
    Returns,
    #[error("selection leaves or restarts the loop it is in")]
    LeavesLoop,
    #[error("only functions can be called from here: extract to a function instead")]
    OnlyFunctionsHere,
    #[error("selection has tags for the line after it, which a function can't add")]
    TagsInFunction,
}

/// Extract the selected lines into a new knot or flow, and go to it in their place.
/// The story comes back, unless the lines end with a divert.
///
/// `start`/`end` are byte offsets into the source of `file`; `name`
/// is the new knot's name. Returns the rewritten source plus the breakage the
/// extraction introduces (per the #316 gate). Nothing is changed yet.
///
/// # Errors
/// See [`ExtractError`].
pub fn extract_to_knot(
    file: OpenFile<'_>,
    start: usize,
    end: usize,
    name: &str,
) -> Result<StructuralResult, ExtractError> {
    extract(file, (start, end), name, DeclarationKind::Knot)
}

/// Extract the selected lines into a new function, and call it in their place.
/// See [`extract_to_knot`] for the parameters.
///
/// # Errors
/// See [`ExtractError`].
pub fn extract_to_function(
    file: OpenFile<'_>,
    start: usize,
    end: usize,
    name: &str,
) -> Result<StructuralResult, ExtractError> {
    extract(file, (start, end), name, DeclarationKind::Function)
}

fn extract(
    file: OpenFile<'_>,
    (start, end): (usize, usize),
    name: &str,
    kind: DeclarationKind,
) -> Result<StructuralResult, ExtractError> {
    let (db, id) = (file.db, file.file);
    let source = db.source(id).ok_or(ExtractError::FileNotFound)?;
    let tree = db.syntax_tree(id).ok_or(ExtractError::FileNotFound)?;
    let hir = db.hir(id).ok_or(ExtractError::FileNotFound)?;
    let tools = file.tools();

    if !is_valid_name(name) {
        return Err(ExtractError::InvalidName(name.to_owned()));
    }
    let (start, end) = (start.min(end), start.max(end));
    if start == end {
        return Err(ExtractError::EmptySelection);
    }
    let (start, end) = snap_to_lines(source, start, end);
    let selected = &source[start..end];
    if selected.trim().is_empty() {
        return Err(ExtractError::EmptySelection);
    }
    let lines = text_range(start, end).ok_or(ExtractError::EmptySelection)?;
    let body = tools.body_at(tree, lines)?;
    check_name(hir, name)?;

    let end = TextSize::of(source[..end].trim_end());
    let found = Found::in_lines(hir, lines, end);
    if found.returns {
        return Err(ExtractError::Returns);
    }
    if found.exits_loop {
        return Err(ExtractError::LeavesLoop);
    }
    let (kind, form) = match kind {
        DeclarationKind::Knot | DeclarationKind::Tunnel => {
            if body == Body::Code || found.in_function {
                return Err(ExtractError::OnlyFunctionsHere);
            }
            if found.ends_away {
                (DeclarationKind::Knot, CallForm::Divert)
            } else {
                (DeclarationKind::Tunnel, CallForm::Tunnel)
            }
        }
        DeclarationKind::Function if found.leaves => return Err(ExtractError::IllegalFunctionBody),
        DeclarationKind::Function if found.only_tags => return Err(ExtractError::TagsInFunction),
        DeclarationKind::Function if body == Body::Prose && found.text && one_line(selected) => {
            (kind, CallForm::Text)
        }
        DeclarationKind::Function => (kind, CallForm::Statement(body)),
    };

    let mut moved = dedent(selected);
    if !moved.ends_with('\n') {
        moved.push('\n');
    }
    let mut new_source = format!(
        "{}{}{}\n{}",
        &source[..start],
        leading_indent(selected),
        tools.call(name, form),
        &source[usize::from(lines.end())..]
    );
    if !new_source.ends_with('\n') {
        new_source.push('\n');
    }
    if !new_source.ends_with("\n\n") {
        new_source.push('\n');
    }
    new_source.push_str(&tools.declaration(&Declaration {
        kind,
        name,
        lines: &moved,
        body,
        indent: &file.indent_unit(),
    }));

    let introduced = gate_with_source(db, file.path(), &new_source, &[]);
    Ok(StructuralResult {
        new_source: Some(new_source),
        cross_file_edits: Vec::new(),
        safe: introduced.is_empty(),
        introduced,
    })
}

/// The analyzer doesn't report a variable and a knot with the same name, so the
/// breakage check can't.
fn check_name(hir: &HirFile, name: &str) -> Result<(), ExtractError> {
    if hir.knots.iter().any(|knot| knot.name.text == name) {
        return Err(ExtractError::NameCollision(name.to_owned()));
    }
    let taken = (hir.variables.iter().map(|var| &var.name))
        .chain(hir.constants.iter().map(|constant| &constant.name))
        .chain(hir.lists.iter().map(|list| &list.name))
        .any(|other| other.text == name);
    if taken {
        return Err(ExtractError::VarCollision(name.to_owned()));
    }
    Ok(())
}

/// What the story does in some lines.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a separate thing that the lines do"
)]
struct Found {
    lines: TextRange,
    /// Where the last of `lines` ends, without the space after it.
    end: TextSize,
    /// Ends with a divert that the story always gets to.
    ends_away: bool,
    /// Goes somewhere else, or offers a choice. A function can't.
    leaves: bool,
    /// Ends the knot or function that the lines are in.
    returns: bool,
    /// Has a `break` or `continue` for a loop around the lines.
    exits_loop: bool,
    /// Shows text.
    text: bool,
    /// Has a line that is nothing but tags.
    only_tags: bool,
    /// Is in a function.
    in_function: bool,
    /// How many lambdas in `lines` we are in. Their returns are their own.
    lambdas: usize,
    /// How many choices in `lines` we are in.
    choices: usize,
    /// How many loops in `lines` we are in.
    loops: usize,
}

impl Found {
    fn in_lines(hir: &HirFile, lines: TextRange, end: TextSize) -> Self {
        let mut found = Self {
            lines,
            end,
            ends_away: false,
            choices: 0,
            leaves: false,
            returns: false,
            exits_loop: false,
            text: false,
            only_tags: false,
            in_function: false,
            lambdas: 0,
            loops: 0,
        };
        visit(hir, &mut found);
        found
    }

    fn has(&self, ptr: Provenance) -> bool {
        self.lines.contains(ptr.text_range().start())
    }
}

impl HirVisitor for Found {
    fn visit_exprs(&self) -> bool {
        true
    }

    fn enter_knot(&mut self, knot: &Knot) {
        self.in_function |= knot.is_function && knot.ptr.text_range().contains_range(self.lines);
    }

    fn enter_stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Divert(Divert { ptr: Some(ptr), .. }) if self.has(*ptr) => {
                self.leaves = true;
                self.ends_away |= self.choices == 0 && ptr.text_range().end() >= self.end;
            }
            Stmt::TunnelCall(call) => self.leaves |= self.has(call.ptr),
            Stmt::ThreadStart(thread) => self.leaves |= self.has(thread.ptr),
            Stmt::Conditional(conditional) => self.text |= self.has(conditional.ptr),
            Stmt::Sequence(sequence) => self.text |= self.has(sequence.ptr),
            _ => {}
        }
    }

    fn enter_choice(&mut self, choice: &Choice) {
        let has = self.has(choice.ptr);
        self.leaves |= has;
        self.choices += usize::from(has);
    }

    fn exit_choice(&mut self, choice: &Choice) {
        self.choices -= usize::from(self.has(choice.ptr));
    }

    fn enter_content(&mut self, content: &Content, _: ContentContext) {
        if content.parts.is_empty() {
            self.only_tags |= content.tags.iter().any(|tag| self.has(tag.ptr));
        } else {
            self.text |= content.ptr.is_some_and(|ptr| self.has(ptr));
        }
    }

    fn enter_return(&mut self, ret: &Return) {
        self.returns |= self.lambdas == 0 && ret.ptr.is_some_and(|ptr| self.has(ptr));
    }

    fn enter_loop(&mut self, ptr: Provenance) {
        self.loops += usize::from(self.has(ptr));
    }

    fn exit_loop(&mut self, ptr: Provenance) {
        self.loops -= usize::from(self.has(ptr));
    }

    fn visit_loop_exit(&mut self, ptr: Provenance) {
        self.exits_loop |= self.loops == 0 && self.has(ptr);
    }

    fn enter_lambda(&mut self, lambda: &LambdaExpr) {
        self.lambdas += usize::from(self.has(lambda.ptr));
    }

    fn exit_lambda(&mut self, lambda: &LambdaExpr) {
        self.lambdas -= usize::from(self.has(lambda.ptr));
    }
}

/// Snap `[lo, hi)` outward to whole lines: `lo` back to its line start, `hi`
/// forward to the end of its line (including the trailing newline, if any).
fn snap_to_lines(source: &str, lo: usize, hi: usize) -> (usize, usize) {
    let lo = lo.min(source.len());
    let hi = hi.min(source.len());
    let start = source[..lo].rfind('\n').map_or(0, |i| i + 1);
    // Extend `hi` to just past the next newline at or after `hi`; if `hi`
    // already sits at a line start (and hi > lo), keep it there so a selection
    // ending exactly at a boundary doesn't swallow the following line.
    let end = if hi > start && source.as_bytes().get(hi.wrapping_sub(1)) == Some(&b'\n') {
        hi
    } else {
        match source[hi..].find('\n') {
            Some(rel) => hi + rel + 1,
            None => source.len(),
        }
    };
    (start, end)
}

fn text_range(start: usize, end: usize) -> Option<TextRange> {
    Some(TextRange::new(
        TextSize::try_from(start).ok()?,
        TextSize::try_from(end).ok()?,
    ))
}

fn one_line(text: &str) -> bool {
    text.trim().lines().count() == 1
}

/// The spaces and tabs that `text` starts with.
fn leading_indent(text: &str) -> &str {
    &text[..text.len() - text.trim_start_matches([' ', '\t']).len()]
}

/// A syntactically valid extraction target name.
fn is_valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::{extract_to_function, extract_to_knot, is_valid_name};
    use brink_db::ProjectDb;

    fn session(src: &str) -> ProjectDb {
        let mut s = ProjectDb::new();
        s.set_file("main.ink", src.to_owned());
        s
    }

    /// Byte offset of the start of the line beginning with `needle`.
    fn line_start(src: &str, needle: &str) -> usize {
        src.find(needle).expect("needle present")
    }

    #[test]
    fn extract_to_knot_lifts_content_and_leaves_tunnel_call() {
        let src = "=== start ===\nHello there.\nSecond line.\n-> END\n";
        let s = session(src);
        let start = line_start(src, "Hello there.");
        let end = line_start(src, "-> END");
        let r = extract_to_knot(
            crate::OpenFile::of(&s, "main.ink").expect("there"),
            start,
            end,
            "greeting",
        )
        .expect("extract");
        let out = r.new_source.as_deref().expect("new_source");

        // A new top-level knot holds the extracted content.
        assert!(out.contains("=== greeting ==="), "new knot header: {out}");
        assert!(
            out.contains("Hello there.\nSecond line."),
            "content lifted verbatim: {out}"
        );
        // The selection is replaced by a tunnel call that returns.
        assert!(out.contains("-> greeting ->"), "tunnel call at site: {out}");
        // The extracted lines are gone from the original spot (only in the knot).
        assert_eq!(
            out.matches("Hello there.").count(),
            1,
            "content moved, not duplicated: {out}"
        );
        // The tunnel returns.
        assert!(
            out.trim_end().ends_with("->->"),
            "extracted knot ends with a tunnel return: {out}"
        );
    }

    #[test]
    fn extract_to_knot_runs_identically() {
        // The story: prints A, B, then ends. After extracting the two prints
        // into a tunnel, the visible output must be identical.
        //
        // A top-level `-> start` divert is required so the `start` knot is
        // actually entered and its content runs — without it the runtime emits
        // no output for either side and the identity assertion would pass
        // vacuously (`[] == []`), verifying nothing about the extraction.
        let src = "-> start\n=== start ===\nA\nB\n-> END\n";
        let s = session(src);
        let start = line_start(src, "A\n");
        let end = line_start(src, "-> END");
        let r = extract_to_knot(
            crate::OpenFile::of(&s, "main.ink").expect("there"),
            start,
            end,
            "body",
        )
        .expect("extract");
        let out = r.new_source.as_deref().expect("new_source");

        let before = run_story(src);
        let after = run_story(out);
        // Guard against the vacuous case: the story must actually emit output.
        assert_eq!(before, vec!["A\n", "B\n"], "fixture actually runs");
        assert_eq!(before, after, "extraction preserves runtime output\n{out}");
        assert!(r.safe, "self-contained extraction is safe: {:?}", codes(&r));
    }

    #[test]
    fn extract_to_function_value_expression_uses_inline_call() {
        // A single value line → `{name()}`.
        let src = "=== start ===\n{2 + 3}\n-> END\n";
        let s = session(src);
        let start = line_start(src, "{2 + 3}");
        let end = line_start(src, "-> END");
        let r = extract_to_function(
            crate::OpenFile::of(&s, "main.ink").expect("there"),
            start,
            end,
            "calc",
        )
        .expect("extract");
        let out = r.new_source.as_deref().expect("new_source");
        assert!(
            out.contains("=== function calc() ==="),
            "function decl: {out}"
        );
        assert!(out.contains("{calc()}"), "inline value call: {out}");
    }

    #[test]
    fn extract_to_function_statement_uses_tilde_call() {
        // Multiple lines / a statement → `~ name()`.
        let src = "VAR x = 0\n=== start ===\n~ x = 1\n~ x = 2\n-> END\n";
        let s = session(src);
        let start = line_start(src, "~ x = 1");
        let end = line_start(src, "-> END");
        let r = extract_to_function(
            crate::OpenFile::of(&s, "main.ink").expect("there"),
            start,
            end,
            "mutate",
        )
        .expect("extract");
        let out = r.new_source.as_deref().expect("new_source");
        assert!(
            out.contains("=== function mutate() ==="),
            "function decl: {out}"
        );
        assert!(out.contains("~ mutate()"), "statement call: {out}");
    }

    #[test]
    fn extract_that_breaks_scope_reports_introduced_diagnostics() {
        // A temp declared in `start` is referenced by the extracted line; once
        // lifted into a separate knot, `count` is out of scope there.
        let src = "=== start ===\n~ temp count = 3\n{count}\n-> END\n";
        let s = session(src);
        let start = line_start(src, "{count}");
        let end = line_start(src, "-> END");
        let r = extract_to_knot(
            crate::OpenFile::of(&s, "main.ink").expect("there"),
            start,
            end,
            "shower",
        )
        .expect("extract");
        assert!(
            !r.safe,
            "extracting a line that references an enclosing temp is unsafe: {:?}",
            codes(&r)
        );
        assert!(
            !r.introduced.is_empty(),
            "the out-of-scope reference is reported: {:?}",
            codes(&r)
        );
    }

    #[test]
    fn extract_rejects_header_crossing_selection() {
        let src = "=== a ===\nContent.\n=== b ===\n-> END\n";
        let s = session(src);
        // Selection spanning from a's content through b's header.
        let start = line_start(src, "Content.");
        let end = line_start(src, "-> END");
        let r = extract_to_knot(
            crate::OpenFile::of(&s, "main.ink").expect("there"),
            start,
            end,
            "x",
        );
        assert!(matches!(
            r,
            Err(super::ExtractError::Cut(super::Cut::Header))
        ));
    }

    #[test]
    fn extract_rejects_name_collision() {
        let src = "=== start ===\nContent.\n-> END\n=== taken ===\n-> END\n";
        let s = session(src);
        let start = line_start(src, "Content.");
        let end = line_start(src, "-> END\n=== taken");
        let r = extract_to_knot(
            crate::OpenFile::of(&s, "main.ink").expect("there"),
            start,
            end,
            "taken",
        );
        assert!(matches!(r, Err(super::ExtractError::NameCollision(_))));
    }

    #[test]
    fn extract_rejects_collision_with_var() {
        // A VAR of the same name is a genuine collision the analyzer does not
        // model; the extract op must reject it up front rather than reporting
        // safe=true.
        let src = "VAR foo = 0\n-> start\n=== start ===\nContent.\n-> END\n";
        let s = session(src);
        let start = line_start(src, "Content.");
        let end = line_start(src, "-> END");
        let r = extract_to_knot(
            crate::OpenFile::of(&s, "main.ink").expect("there"),
            start,
            end,
            "foo",
        );
        assert!(matches!(r, Err(super::ExtractError::VarCollision(_))));
    }

    #[test]
    fn extract_to_function_rejects_collision_with_var() {
        // Same clash, function form: `=== function foo() ===` vs `VAR foo`.
        let src = "VAR foo = 0\n=== start ===\n{2 + 3}\n-> END\n";
        let s = session(src);
        let start = line_start(src, "{2 + 3}");
        let end = line_start(src, "-> END");
        let r = extract_to_function(
            crate::OpenFile::of(&s, "main.ink").expect("there"),
            start,
            end,
            "foo",
        );
        assert!(matches!(r, Err(super::ExtractError::VarCollision(_))));
    }

    #[test]
    fn extract_rejects_collision_with_const_and_list() {
        let src_const = "CONST bar = 7\n=== start ===\n{2 + 3}\n-> END\n";
        let s = session(src_const);
        let start = line_start(src_const, "{2 + 3}");
        let end = line_start(src_const, "-> END");
        let r = extract_to_function(
            crate::OpenFile::of(&s, "main.ink").expect("there"),
            start,
            end,
            "bar",
        );
        assert!(
            matches!(r, Err(super::ExtractError::VarCollision(_))),
            "const collision"
        );

        let src_list = "LIST baz = a, b, c\n=== start ===\n{2 + 3}\n-> END\n";
        let s = session(src_list);
        let start = line_start(src_list, "{2 + 3}");
        let end = line_start(src_list, "-> END");
        let r = extract_to_function(
            crate::OpenFile::of(&s, "main.ink").expect("there"),
            start,
            end,
            "baz",
        );
        assert!(
            matches!(r, Err(super::ExtractError::VarCollision(_))),
            "list collision"
        );
    }

    #[test]
    fn extract_to_function_rejects_divert_in_selection() {
        // A function cannot divert; a selection containing `-> other` must be
        // refused, not marked safe.
        let src = "-> start\n=== start ===\nHi.\n-> other\n=== other ===\n-> END\n";
        let s = session(src);
        let start = line_start(src, "Hi.");
        let end = line_start(src, "=== other ===");
        let r = extract_to_function(
            crate::OpenFile::of(&s, "main.ink").expect("there"),
            start,
            end,
            "f",
        );
        assert!(
            matches!(r, Err(super::ExtractError::IllegalFunctionBody)),
            "divert in function body rejected: {:?}",
            r.as_ref().err()
        );
        // extract_to_knot has no such restriction — the same selection is fine.
        let k = extract_to_knot(
            crate::OpenFile::of(&s, "main.ink").expect("there"),
            start,
            end,
            "f",
        );
        assert!(k.is_ok(), "knot extraction allows diverts");
    }

    #[test]
    fn extract_to_function_rejects_choice_in_selection() {
        let src = "-> start\n=== start ===\n* [Go] Went.\n- Done.\n-> END\n";
        let s = session(src);
        let start = line_start(src, "* [Go]");
        let end = line_start(src, "-> END");
        let r = extract_to_function(
            crate::OpenFile::of(&s, "main.ink").expect("there"),
            start,
            end,
            "f",
        );
        assert!(
            matches!(r, Err(super::ExtractError::IllegalFunctionBody)),
            "choice/gather in function body rejected"
        );
    }

    #[test]
    fn extract_rejects_empty_selection() {
        let src = "=== start ===\nContent.\n-> END\n";
        let s = session(src);
        let at = line_start(src, "Content.");
        let r = extract_to_knot(
            crate::OpenFile::of(&s, "main.ink").expect("there"),
            at,
            at,
            "x",
        );
        assert!(matches!(r, Err(super::ExtractError::EmptySelection)));
    }

    #[test]
    fn extract_preserves_indented_choice_content() {
        // A choice with indented content; the selection preserves the markers.
        let src = "=== start ===\n* [Go] You went.\n- End of options.\n-> END\n";
        let s = session(src);
        let start = line_start(src, "* [Go]");
        let end = line_start(src, "-> END");
        let r = extract_to_knot(
            crate::OpenFile::of(&s, "main.ink").expect("there"),
            start,
            end,
            "menu",
        )
        .expect("extract");
        let out = r.new_source.as_deref().expect("new_source");
        assert!(out.contains("* [Go] You went."), "choice preserved: {out}");
        assert!(out.contains("- End of options."), "gather preserved: {out}");
        assert!(out.contains("-> menu ->"), "tunnel call: {out}");
    }

    #[test]
    fn invalid_name_is_rejected() {
        assert!(is_valid_name("good_name"));
        assert!(is_valid_name("_x1"));
        assert!(!is_valid_name("1bad"));
        assert!(!is_valid_name("has space"));
        assert!(!is_valid_name(""));
    }

    // ── helpers ─────────────────────────────────────────────────────

    fn codes(r: &crate::structural_result::StructuralResult) -> Vec<&str> {
        r.introduced.iter().map(|d| d.code.as_str()).collect()
    }

    /// Extract the lines of `src` between two `|` marks. The marks are not part of it.
    fn marked(
        path: &str,
        src: &str,
        kind: super::DeclarationKind,
    ) -> Result<crate::structural_result::StructuralResult, super::ExtractError> {
        let start = src.find('|').expect("a start");
        let end = src.rfind('|').expect("an end") - 1;
        let mut s = ProjectDb::new();
        s.set_file(path, src.replace('|', ""));
        super::extract(
            crate::OpenFile::of(&s, path).expect("there"),
            (start, end),
            "lifted",
            kind,
        )
    }

    /// Extract, and check that the story is safe, tells the same and looks right.
    fn lifts(path: &str, src: &str, kind: super::DeclarationKind, expected: &str) {
        let result = marked(path, src, kind).expect("extracts");
        let new_source = result.new_source.as_deref().expect("a new source");
        assert_eq!(new_source, expected);
        assert!(result.safe, "{:?}", codes(&result));
        let before = run_story_at(path, &src.replace('|', ""));
        assert_ne!(before.len(), 0, "the story says something");
        assert_eq!(run_story_at(path, new_source), before);
    }

    fn refuses(path: &str, src: &str, kind: super::DeclarationKind) -> String {
        marked(path, src, kind).err().expect(src).to_string()
    }

    use super::DeclarationKind::{Function, Tunnel};

    #[test]
    fn native_lines_become_a_flow() {
        lifts(
            "story.brink",
            "flow main() {\n  |One.\n\n  Two.\n|  Three.\n  -> END\n}\n",
            Tunnel,
            "flow main() {\n  -> lifted ->\n  Three.\n  -> END\n}\n\nflow lifted() {\n    One.\n\n    Two.\n    return\n}\n",
        );
    }

    #[test]
    fn native_text_becomes_a_function_with_a_text_body() {
        lifts(
            "story.brink",
            "flow main() {\n  |One.\n|  Three.\n  -> END\n}\n",
            Function,
            "flow main() {\n  {lifted()}\n  Three.\n  -> END\n}\n\nfn lifted() >{\n    One.\n}\n",
        );
    }

    #[test]
    fn native_logic_lines_become_a_call_for_effect() {
        lifts(
            "story.brink",
            "var gold = 1\n\nflow main() {\n  |~ gold += 1\n  ~ gold += 2\n|  Gold {gold}.\n  -> END\n}\n",
            Function,
            "var gold = 1\n\nflow main() {\n  ~ lifted()\n  Gold {gold}.\n  -> END\n}\n\nfn lifted() >{\n    ~ gold += 1\n    ~ gold += 2\n}\n",
        );
    }

    #[test]
    fn native_statements_become_a_function_with_a_code_body() {
        lifts(
            "story.brink",
            "var gold = 1\n\nfn earn() {\n  if gold > 0 {\n    |gold += 1;\n    gold += 2;\n|  }\n}\n\nflow main() {\n  ~ earn()\n  Gold {gold}.\n  -> END\n}\n",
            Function,
            "var gold = 1\n\nfn earn() {\n  if gold > 0 {\n    lifted();\n  }\n}\n\nflow main() {\n  ~ earn()\n  Gold {gold}.\n  -> END\n}\n\nfn lifted() {\n    gold += 1;\n    gold += 2;\n}\n",
        );
    }

    #[test]
    fn native_whole_blocks_can_be_lifted() {
        lifts(
            "story.brink",
            "flow main() {\n  |{if 1 > 0 {\n    Yes.\n  } else {\n    No.\n  }}\n|  Three.\n  -> END\n}\n",
            Tunnel,
            "flow main() {\n  -> lifted ->\n  Three.\n  -> END\n}\n\nflow lifted() {\n    {if 1 > 0 {\n      Yes.\n    } else {\n      No.\n    }}\n    return\n}\n",
        );
    }

    #[test]
    fn native_selections_that_cannot_be_lifted_are_refused() {
        let cuts = "selection cuts through a block";
        let outside = "selection isn't inside a flow or function";
        let returns = "selection returns from the knot or function it is in";
        for (src, kind, why) in [
            (
                "flow main() {\n  {if 1 > 0 {\n    |Yes.\n  }}\n|  -> END\n}\n",
                Tunnel,
                cuts,
            ),
            (
                "flow main() {\n  {if 1 > 0 {\n    Yes.\n  |} else {\n|    No.\n  }}\n}\n",
                Tunnel,
                cuts,
            ),
            (
                "flow main() {\n  {?\n    |* [A] {\n|      B.\n    }\n  }\n}\n",
                Tunnel,
                cuts,
            ),
            (
                "flow main() {\n  {&\n    |- One.\n|    - Two.\n  }\n}\n",
                Tunnel,
                cuts,
            ),
            ("|flow main() {\n|  One.\n}\n", Tunnel, cuts),
            ("flow main() {\n  |One.\n}\n|", Tunnel, cuts),
            ("flow main() {\n  /* a\n  |b */ One.\n|}\n", Tunnel, cuts),
            ("|flow main() {\n  One.\n}\n|", Tunnel, outside),
            ("|var x = 1\n|flow main() {\n  One.\n}\n", Function, outside),
            ("fn f() {\n  |return 2;\n|}\n", Function, returns),
            (
                "fn f() {\n  |2\n|}\n",
                Function,
                "selection has the value of the function it is in",
            ),
            (
                "fn f() {\n  while true {\n    |break;\n|  }\n}\n",
                Function,
                "selection leaves or restarts the loop it is in",
            ),
            ("flow f() {\n  |One.\n  return\n|}\n", Tunnel, returns),
            (
                "fn f() {\n  |let a = 2;\n|}\n",
                Tunnel,
                "only functions can be called from here: extract to a function instead",
            ),
            (
                "flow main() {\n  |One.\n  -> END\n|}\n",
                Function,
                "selection cannot be a function body: it contains a divert, choice, or gather",
            ),
        ] {
            assert_eq!(refuses("story.brink", src, kind), why, "{src}");
        }
    }

    #[test]
    fn a_return_in_a_lambda_is_the_lambdas_own() {
        let src = "fn f() {\n  |let g = |q: int| {\n    return q + 1;\n  };\n|}\n";
        let src = src.replacen("|q: int|", "#", 1);
        let start = src.find('|').expect("a start");
        let end = src.rfind('|').expect("an end") - 1;
        let source = src.replace('|', "").replace('#', "|q: int|");
        let mut s = ProjectDb::new();
        s.set_file("story.brink", source);
        let end = end + "|q: int|".len() - 1;
        assert!(
            extract_to_function(
                crate::OpenFile::of(&s, "story.brink").expect("there"),
                start,
                end,
                "lifted"
            )
            .is_ok()
        );
    }

    #[test]
    fn what_would_break_is_reported() {
        // A local from outside the lines.
        let src = "flow main() {\n  ~ let a = 2\n  |Two is {a}.\n|  -> END\n}\n";
        let result = marked("story.brink", src, Function).expect("extracts");
        assert!(!result.safe, "{:?}", result.new_source);
        // A name that can't be one: the new file has syntax errors.
        let mut s = ProjectDb::new();
        let src = "flow main() {\n  One.\n  -> END\n}\n";
        s.set_file("story.brink", src.to_owned());
        let start = line_start(src, "One.");
        let result = extract_to_knot(
            crate::OpenFile::of(&s, "story.brink").expect("there"),
            start,
            start + 4,
            "while",
        )
        .expect("extracts");
        assert!(!result.safe);
    }

    #[test]
    fn choices_stay_with_their_gather() {
        let why = "selection separates choices that belong together";
        for src in [
            "* A\n* B\n|- Both.\n|After.\n-> END\n",
            "|* A\n* B\n|- Both.\n-> END\n",
            "* A\n|* B\n- Both.\n|-> END\n",
            "|* A\n  Under A.\n|* B\n",
            "- one\n|** A\n** B\n-- deep\n|- two\n-> END\n",
            "- one\n** A\n-- deep\n|- two\n|* C\n-> END\n",
            "|* A\n* B\n|  Under B.\n",
            "* A\n  |** B\n|* C\n- Both.\n-> END\n",
        ] {
            assert_eq!(refuses("main.ink", src, Tunnel), why, "{src}");
        }
        for src in [
            "|* A\n* B\n- Both.\n|After.\n-> END\n",
            "* A\n  |** B\n  -- Inner.\n|* C\n- Both.\n-> END\n",
            "* A\n* B\n- Both.\n|After.\n|-> END\n",
            "* A\n  |Under A.\n|* B\n- Both.\n-> END\n",
        ] {
            let result = marked("main.ink", src, Tunnel);
            assert!(result.is_ok(), "{src}: {:?}", result.err());
        }
    }

    #[test]
    fn an_ink_selection_keeps_blocks_and_returns_whole() {
        assert_eq!(
            refuses(
                "main.ink",
                "{ 1:\n  |- 1: One.\n|  - 2: Two.\n}\n-> END\n",
                Tunnel
            ),
            "selection cuts through a block"
        );
        let returns = "selection returns from the knot or function it is in";
        for (src, kind) in [
            ("-> END\n=== function f() ===\n|~ return 2\n|", Function),
            ("-> k ->\n-> END\n=== k ===\n|Hi.\n->->\n|", Tunnel),
        ] {
            assert_eq!(refuses("main.ink", src, kind), returns, "{src}");
        }
    }

    #[test]
    fn a_function_gets_functions_and_text_gets_tags() {
        assert_eq!(
            refuses(
                "main.ink",
                "-> END\n=== function f() ===\n|Hi.\n|~ return 1\n",
                Tunnel
            ),
            "only functions can be called from here: extract to a function instead"
        );
        assert_eq!(
            refuses("main.ink", "|# mood\n|Hi.\n-> END\n", Function),
            "selection has tags for the line after it, which a function can't add"
        );
    }

    #[test]
    fn lines_that_go_elsewhere_do_not_come_back() {
        lifts(
            "story.brink",
            "flow main() {\n  One.\n  |Two.\n  -> END\n|}\n",
            Tunnel,
            "flow main() {\n  One.\n  -> lifted\n}\n\nflow lifted() {\n    Two.\n    -> END\n}\n",
        );
        lifts(
            "main.ink",
            "One.\n|Two.\n-> end\n|=== end ===\nThree.\n-> END\n",
            Tunnel,
            "One.\n-> lifted\n=== end ===\nThree.\n-> END\n\n=== lifted ===\nTwo.\n-> end\n",
        );
        // These only go elsewhere sometimes.
        for src in ["|* A -> END\n|", "|{ 1 > 2: -> END }\n|Two.\n-> END\n"] {
            let result = marked("main.ink", src, Tunnel).expect("extracts");
            let new_source = result.new_source.expect("a new source");
            assert!(new_source.starts_with("-> lifted ->\n"), "{new_source}");
        }
    }

    #[test]
    fn an_ink_conditional_can_be_a_function() {
        lifts(
            "main.ink",
            "|{ 1 > 0:\n  - One.\n  - else: Two.\n}\n|Three.\n-> END\n"
                .replace("  - One.", "  One.")
                .as_str(),
            Function,
            "~ lifted()\nThree.\n-> END\n\n=== function lifted() ===\n{ 1 > 0:\n  One.\n  - else: Two.\n}\n",
        );
    }

    /// Compile + link + run a single-file story to its terminal, collecting the
    /// visible text of every emitted line.
    fn run_story(src: &str) -> Vec<String> {
        run_story_at("main.ink", src)
    }

    fn run_story_at(path: &str, src: &str) -> Vec<String> {
        let tree = brink_db::InMemory::new([(path.to_owned(), src.to_owned())].into());
        let project = brink_compiler::project::open(
            &tree,
            path,
            &brink_environment::OptionOverrides::default(),
        )
        .expect("load");
        let out = brink_compiler::project::compile(&project).expect("compile");
        let (program, line_tables) = brink_runtime::link(&out.data).expect("link");
        let mut story = brink_runtime::Story::<brink_runtime::FastRng>::new(
            std::sync::Arc::new(program),
            line_tables,
        );
        let mut texts = Vec::new();
        for step in story.continue_maximally().expect("run") {
            // Terminals carry no text of their own (§7) — any trailing
            // content already arrived as its own preceding `Step::Line`.
            let text = match step {
                brink_runtime::Step::Line(line) => line.text,
                brink_runtime::Step::Done
                | brink_runtime::Step::End
                | brink_runtime::Step::Choices(_)
                | brink_runtime::Step::Suspended => String::new(),
            };
            if !text.is_empty() {
                texts.push(text);
            }
        }
        texts
    }
}
