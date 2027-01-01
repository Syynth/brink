//! The fix for a bare `~` (`E014`), as an editor sees it.

use super::*;
use crate::fix::fixes_at;
use crate::session::IdeSession;

fn ink_session(src: &str) -> IdeSession {
    let mut session = IdeSession::new();
    session.set_language_dialect(brink_db::Dialect::Brink);
    session.update_source("test.ink", src.to_string());
    session.update_and_analyze("test.ink", src.to_string());
    session
}

fn applied(src: &str, fix: &Fix) -> String {
    let mut out = src.to_owned();
    let mut edits: Vec<&FileEdit> = fix.edits.iter().collect();
    edits.sort_by_key(|e| std::cmp::Reverse(e.range.start()));
    for e in edits {
        out.replace_range(
            usize::from(e.range.start())..usize::from(e.range.end()),
            &e.new_text,
        );
    }
    out
}

#[test]
fn e014_drops_the_bare_tilde_line() {
    // Mirrors `tests/fix/E014/{before,expected}.ink` exactly.
    let src = "VAR score = 0\nHello.\n~\n~ score = score + 1\nScore is {score}.\n* [Go on]\n  Onward.\n  -> DONE\n";
    let session = ink_session(src);
    let file = session.file_id("test.ink").expect("file id");
    let off = u32::try_from(src.find("~\n").expect("cursor site")).expect("fits");
    let cx = FixCx::new(session.db());
    let fixes = fixes_at(&cx, file, off);
    assert_eq!(
        fixes.len(),
        1,
        "{:?}",
        fixes.iter().map(|f| &f.title).collect::<Vec<_>>()
    );
    assert_eq!(fixes[0].code, DiagnosticCode::E014);
    assert_eq!(fixes[0].applicability, Applicability::Safe);
    assert_eq!(
        applied(src, &fixes[0]),
        "VAR score = 0\nHello.\n~ score = score + 1\nScore is {score}.\n* [Go on]\n  Onward.\n  -> DONE\n"
    );
}

#[test]
fn e014_reanalysis_clears_the_diagnostic() {
    let src = "VAR score = 0\nHello.\n~\n~ score = score + 1\n-> DONE\n";
    let session = ink_session(src);
    let file = session.file_id("test.ink").expect("file id");
    let off = u32::try_from(src.find("~\n").expect("cursor site")).expect("fits");
    let cx = FixCx::new(session.db());
    let fixes = fixes_at(&cx, file, off);
    assert_eq!(fixes.len(), 1);
    let patched = applied(src, &fixes[0]);

    let after = ink_session(&patched);
    let after_file = after.file_id("test.ink").expect("file id");
    let diags = after.db().diagnostics(after_file).expect("diagnostics");
    assert!(
        diags.iter().all(|d| d.code != DiagnosticCode::E014),
        "{diags:?}"
    );
}

#[test]
fn e014_drops_an_indented_bare_tilde_inside_a_choice() {
    // The generalization beyond the flush-left fixture: leading
    // indentation before the `~` must be deleted too, or the two spaces
    // would land in front of `Onward.` instead.
    let src = "=== main ===\n* [Go]\n  ~\n  Onward.\n  -> DONE\n";
    let session = ink_session(src);
    let file = session.file_id("test.ink").expect("file id");
    let off = u32::try_from(src.find("~\n").expect("cursor site")).expect("fits");
    let cx = FixCx::new(session.db());
    let fixes = fixes_at(&cx, file, off);
    assert_eq!(
        fixes.len(),
        1,
        "{:?}",
        fixes.iter().map(|f| &f.title).collect::<Vec<_>>()
    );
    assert_eq!(
        applied(src, &fixes[0]),
        "=== main ===\n* [Go]\n  Onward.\n  -> DONE\n"
    );
}

#[test]
fn e014_drops_a_bare_tilde_at_eof_with_no_trailing_newline() {
    // A bare `~` as the very last byte of the file: the node's own range
    // reaches EOF directly (no newline to delete), and there is nothing
    // to extend into either side. Still a valid, if degenerate, `Safe`
    // deletion.
    let src = "Hello.\n~";
    let session = ink_session(src);
    let file = session.file_id("test.ink").expect("file id");
    let off = u32::try_from(src.find('~').expect("cursor site")).expect("fits");
    let cx = FixCx::new(session.db());
    let fixes = fixes_at(&cx, file, off);
    assert_eq!(fixes.len(), 1);
    assert_eq!(applied(src, &fixes[0]), "Hello.\n");
}

// ── narrowing: the other fourteen `E014` raise sites are refused ─────

#[test]
fn e014_no_fix_when_temp_decl_is_missing_its_identifier() {
    // `~ temp = 5` — `self.temp_decl()` is `Some`, but its identifier
    // failed to parse. A different `E014` raise site
    // (`logic_line.rs`'s first `ok_or_else`) from the same code; the
    // line is not effect-free (`5` may still be worth evaluating, and
    // more importantly this is a malformed construct, not an empty
    // one), so no fix may be offered.
    let src = "=== main ===\n~ temp = 5\n-> DONE\n";
    let session = ink_session(src);
    let file = session.file_id("test.ink").expect("file id");
    let diags = session
        .db()
        .diagnostics(file)
        .expect("diagnostics")
        .to_vec();
    let found = diags.iter().find(|d| d.code == DiagnosticCode::E014);
    assert!(found.is_some(), "expected an E014 diagnostic: {diags:?}");
    let target = found.expect("just asserted above");
    let cx = FixCx::new(session.db());
    let offered = crate::fix::fixes_for(&cx, target);
    assert!(
        offered.is_empty(),
        "{:?}",
        offered.iter().map(|f| &f.title).collect::<Vec<_>>()
    );
}

#[test]
fn e014_no_fix_when_assignment_is_missing_its_value() {
    // `~ score =` — `self.assignment()` is `Some`, `target()` is
    // present, but `value()` is missing. Another of the seven malformed
    // raise sites, not the empty-line shape.
    let src = "VAR score = 0\n=== main ===\n~ score =\n-> DONE\n";
    let session = ink_session(src);
    let file = session.file_id("test.ink").expect("file id");
    let diags = session
        .db()
        .diagnostics(file)
        .expect("diagnostics")
        .to_vec();
    let found = diags.iter().find(|d| d.code == DiagnosticCode::E014);
    assert!(found.is_some(), "expected an E014 diagnostic: {diags:?}");
    let target = found.expect("just asserted above");
    let cx = FixCx::new(session.db());
    let offered = crate::fix::fixes_for(&cx, target);
    assert!(
        offered.is_empty(),
        "{:?}",
        offered.iter().map(|f| &f.title).collect::<Vec<_>>()
    );
}

#[test]
fn no_fix_on_native_even_for_its_own_malformed_e014_shape() {
    // Native's own `E014` sites are all malformed-partial (missing
    // name/place/value on `let`/`assign`/`for`) . A content-ground `~ let`
    // with a missing name is one of them.
    let mut session = IdeSession::new();
    session.set_language_dialect(brink_db::Dialect::Brink);
    let src = "flow main() {\n  ~ let = 5\n}\n";
    session.update_source("test.brink", src.to_string());
    session.update_and_analyze("test.brink", src.to_string());
    let file = session.file_id("test.brink").expect("file id");
    let diags = session
        .db()
        .diagnostics(file)
        .expect("diagnostics")
        .to_vec();
    let found = diags.iter().find(|d| d.code == DiagnosticCode::E014);
    assert!(found.is_some(), "expected an E014 diagnostic: {diags:?}");
    let target = found.expect("just asserted above");
    let cx = FixCx::new(session.db());
    let offered = crate::fix::fixes_for(&cx, target);
    assert!(
        offered.is_empty(),
        "{:?}",
        offered.iter().map(|f| &f.title).collect::<Vec<_>>()
    );
}

#[test]
fn e014_no_fix_when_the_bare_tilde_carries_a_trailing_line_comment() {
    // A comment is trivia to the parser and is swallowed into the
    // `LogicLine`'s own token run, so the five accessors and the
    // `Expr`-child scan alone cannot see it. Deleting the line would
    // silently drop the author's `TODO`, which is not `Safe` — review
    // finding on #3423.
    let src = "VAR score = 0\nHello.\n~ // TODO: bump the score here\nScore is {score}.\n-> DONE\n";
    let session = ink_session(src);
    let file = session.file_id("test.ink").expect("file id");
    let diags = session
        .db()
        .diagnostics(file)
        .expect("diagnostics")
        .to_vec();
    let found = diags.iter().find(|d| d.code == DiagnosticCode::E014);
    assert!(found.is_some(), "expected an E014 diagnostic: {diags:?}");
    let target = found.expect("just asserted above");
    let cx = FixCx::new(session.db());
    let offered = crate::fix::fixes_for(&cx, target);
    assert!(
        offered.is_empty(),
        "{:?}",
        offered.iter().map(|f| &f.title).collect::<Vec<_>>()
    );
}

#[test]
fn e014_no_fix_when_the_bare_tilde_carries_a_multiline_block_comment() {
    // A multi-line `/* … */` is one `BLOCK_COMMENT` trivia token, so the
    // `LogicLine` node's own range spans several physical lines. Even
    // setting the comment-token check aside, the multi-physical-line
    // guard must refuse this on its own — deleting the node's whole
    // range here would drop three authored lines, not one. Review
    // finding on #3423.
    let src = "VAR score = 0\nHello.\n~ /* keep\n   this note\n   please */\nScore is {score}.\n-> DONE\n";
    let session = ink_session(src);
    let file = session.file_id("test.ink").expect("file id");
    let diags = session
        .db()
        .diagnostics(file)
        .expect("diagnostics")
        .to_vec();
    let found = diags.iter().find(|d| d.code == DiagnosticCode::E014);
    assert!(found.is_some(), "expected an E014 diagnostic: {diags:?}");
    let target = found.expect("just asserted above");
    let cx = FixCx::new(session.db());
    let offered = crate::fix::fixes_for(&cx, target);
    assert!(
        offered.is_empty(),
        "{:?}",
        offered.iter().map(|f| &f.title).collect::<Vec<_>>()
    );
}

#[test]
fn e014_no_fix_for_a_malformed_block_statement_temp_decl() {
    // `~ { temp = 5 }` — a `~ { … }` block-statement `TempDecl` missing
    // its name. `logic_block.rs`'s `lower_block_temp_decl` raises `E014`
    // at the inner `TempDecl` node's own range, not any `LogicLine`'s,
    // so `empty_logic_line_deletion`'s exact-range `LogicLine` lookup
    // never finds a match here — pinning that this is what excludes the
    // shape, not the five-accessor check (which never runs).
    let src = "VAR score = 0\n=== main ===\n~ {\n  temp = 5\n}\nScore is {score}.\n-> DONE\n";
    let session = ink_session(src);
    let file = session.file_id("test.ink").expect("file id");
    let diags = session
        .db()
        .diagnostics(file)
        .expect("diagnostics")
        .to_vec();
    let found = diags.iter().find(|d| d.code == DiagnosticCode::E014);
    assert!(found.is_some(), "expected an E014 diagnostic: {diags:?}");
    let target = found.expect("just asserted above");
    let cx = FixCx::new(session.db());
    let offered = crate::fix::fixes_for(&cx, target);
    assert!(
        offered.is_empty(),
        "{:?}",
        offered.iter().map(|f| &f.title).collect::<Vec<_>>()
    );
}
