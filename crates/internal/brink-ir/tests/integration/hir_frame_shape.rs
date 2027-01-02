//! `hir::compute_frame_shapes`: what a flow has to keep across an `await`.

use brink_ir::{AwaitFrameShape, FileId, compute_frame_shapes};
use brink_syntax::parse;

fn shapes(src: &str) -> Vec<AwaitFrameShape> {
    let parsed = parse(src);
    let tree = parsed.tree();
    let (hir, _, _) = brink_frontend_ink::lower(FileId(0), &tree);
    compute_frame_shapes(&hir)
}

/// A story with no `await` synthesizes no frame shapes (the common — and,
/// behind the E052 fence, only — case).
#[test]
fn no_await_no_shapes() {
    assert!(
        shapes("Hello.\n=== knot ===\nHi {name}\n-> END\n").is_empty(),
        "{:?}",
        shapes("Hello.\n=== knot ===\nHi {name}\n-> END\n")
    );
}

/// A local read *after* the park (here in trailing narrative) crosses it.
#[test]
fn local_read_after_park_crosses() {
    let s = shapes("=== patrol ===\n~ temp x = 5\n~ await x > 3\nGuard has {x} left.\n-> END\n");
    assert_eq!(s.len(), 1, "one await site");
    assert_eq!(s[0].site.def_path, "patrol");
    assert_eq!(s[0].site.site_index, 0);
    assert_eq!(s[0].crossing_locals, vec!["x".to_owned()]);
}

/// The same when only a tag reads it, on a line or on a choice (#3965).
#[test]
fn local_read_in_a_tag_after_park_crosses() {
    for line in [
        "Guard # {x} left",
        "# {true:{x}}",
        "* go # {x}",
        "* [go # {x}]",
    ] {
        let source = format!("=== patrol ===\n~ temp x = 5\n~ await ready\n{line}\n- -> END\n");
        let found = shapes(&source);
        assert_eq!(found.len(), 1, "{source}");
        assert_eq!(found[0].crossing_locals, ["x"], "{source}");
    }
}

/// A local that is only assigned *before* the park and never read again
/// does not cross — its pre-park value is dead.
#[test]
fn local_dead_after_park_does_not_cross() {
    // `y` is read only before the await; `x` only feeds the condition.
    let s =
        shapes("=== patrol ===\n~ temp y = 1\n~ temp x = y + 1\n~ await x > 0\nDone.\n-> END\n");
    assert_eq!(s.len(), 1);
    // `x` crosses (it feeds the re-evaluated condition); `y` does not
    // (read only before the park, never after).
    assert_eq!(s[0].crossing_locals, vec!["x".to_owned()]);
}

/// The `await` **condition**'s own local reads always cross — the
/// condition is re-evaluated in the flow's context at wake (spec §10.2).
#[test]
fn condition_reads_cross_even_without_later_use() {
    let s = shapes("=== gate ===\n~ temp g = 10\n~ await g > 100\n-> END\n");
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].crossing_locals, vec!["g".to_owned()]);
}

/// A `for` iterator read after an `await` *inside* the loop crosses the
/// park — the back-edge re-reads it (spec §5: iterators included).
#[test]
fn loop_iterator_crosses_park_inside_loop() {
    let s = shapes(
        "=== sweep ===\n~ {\n  for room in rooms {\n    await ready\n    visit(room)\n  }\n}\n-> END\n",
    );
    assert_eq!(s.len(), 1, "one await inside the loop");
    assert!(
        s[0].crossing_locals.contains(&"room".to_owned()),
        "the for-iterator crosses: {:?}",
        s[0].crossing_locals
    );
}

/// `while await` records a park at the loop head.
#[test]
fn while_await_records_a_site() {
    let s = shapes(
        "=== ambient ===\n~ {\n  temp n = 0\n  while await alarm {\n    n = n + 1\n  }\n}\n-> END\n",
    );
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].site.def_path, "ambient");
    // `n` is read+written in the loop body, reachable after the park via
    // the back-edge → it crosses.
    assert!(
        s[0].crossing_locals.contains(&"n".to_owned()),
        "loop-carried local crosses: {:?}",
        s[0].crossing_locals
    );
}

/// Site indices are assigned in source pre-order and are stable per def.
#[test]
fn multiple_sites_numbered_in_order() {
    let s = shapes(
        "=== twostep ===\n~ temp a = 1\n~ await a > 0\n~ temp b = 2\n~ await b > 0\nEnd {a} {b}\n-> END\n",
    );
    assert_eq!(s.len(), 2);
    assert_eq!(s[0].site.site_index, 0);
    assert_eq!(s[1].site.site_index, 1);
    // At the first park `b` is not yet declared, so it cannot cross there.
    assert!(!s[0].crossing_locals.contains(&"b".to_owned()));
    // At the second park both are read in the trailing content.
    assert!(s[1].crossing_locals.contains(&"a".to_owned()));
    assert!(s[1].crossing_locals.contains(&"b".to_owned()));
}

/// Frame shapes are stitch-qualified in their `def_path`.
#[test]
fn stitch_def_path_is_qualified() {
    let s = shapes("=== knot ===\n= inner\n~ temp x = 1\n~ await x > 0\nGot {x}\n-> END\n");
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].site.def_path, "knot.inner");
}

/// A local used *only* as the index of an indexed `Set` after a park
/// still crosses — the assignment target `arr[i]` is not itself a
/// binding position; `arr` and `i` are genuine reads (the base and the
/// index), only the indexed cell is written. Dropping them would lose
/// state on wake (spec's soundness invariant: never omit a genuinely
/// live local).
#[test]
fn index_target_base_and_index_cross_after_park() {
    let s = shapes(
        "=== task ===\n~ temp arr = #[1, 2, 3]\n~ temp i = 0\n~ await ready\n~ arr[i] = 99\n-> END\n",
    );
    assert_eq!(s.len(), 1);
    assert!(
        s[0].crossing_locals.contains(&"arr".to_owned()),
        "index base must cross: {:?}",
        s[0].crossing_locals
    );
    assert!(
        s[0].crossing_locals.contains(&"i".to_owned()),
        "index expression must cross: {:?}",
        s[0].crossing_locals
    );
}

/// Same shape but for a `FieldAccess` target: a bare `ident.ident`
/// assignment target lowers as a (multi-segment, out of scope for local
/// liveness) `Expr::Path`, so a genuine `Expr::FieldAccess` target only
/// arises with a non-`Path` base — `arr[i].field = x` (grammar note in
/// `brink-syntax`'s `indexable_lvalue`). Both `arr` and `i` are reads
/// (the indexed base), not writes, so they must cross a preceding park.
#[test]
fn field_access_target_index_base_crosses_after_park() {
    let s = shapes(
        "=== task ===\n~ temp arr = #[1, 2, 3]\n~ temp i = 0\n~ await ready\n~ arr[i].field = 99\n-> END\n",
    );
    assert_eq!(s.len(), 1);
    assert!(
        s[0].crossing_locals.contains(&"arr".to_owned()),
        "field-access's index base must cross: {:?}",
        s[0].crossing_locals
    );
    assert!(
        s[0].crossing_locals.contains(&"i".to_owned()),
        "field-access's index expression must cross: {:?}",
        s[0].crossing_locals
    );
}
