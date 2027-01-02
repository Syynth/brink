use crate::lir_lowering::support::*;
use brink_ir::lir;

// ─── Template recognition: slot-only and whitespace-only ─────────────
//
// Templates should only be created when there is non-whitespace source
// text that corresponds to output content. Slot-only lines and lines
// where the only text between slots is whitespace should fall through
// to EmitContent, which uses emit_value (correctly suppresses null).

#[test]
fn slot_only_content_not_recognized_as_template() {
    // `{name}` — single interpolation, no surrounding text.
    // Should be EmitContent, NOT EmitLine(Template).
    let p = lower_ink("VAR name = \"world\"\n{name}\n");
    let r = root(&p);
    let has_template = r.body.iter().any(|s| {
        matches!(&s.kind, lir::StmtKind::EmitLine(e) if matches!(&e.line, lir::RecognizedLine::Template { .. }))
    });
    assert!(
        !has_template,
        "slot-only content `{{name}}` should NOT be recognized as Template; \
         should fall through to EmitContent",
    );
}

#[test]
fn whitespace_only_text_between_slots_not_recognized_as_template() {
    // `{x} {y}` — two interpolations with only whitespace between them.
    // No non-whitespace source text → should NOT be a template.
    let p = lower_ink("VAR x = 1\nVAR y = 2\n{x} {y}\n");
    let r = root(&p);
    let has_template = r.body.iter().any(|s| {
        matches!(&s.kind, lir::StmtKind::EmitLine(e) if matches!(&e.line, lir::RecognizedLine::Template { .. }))
    });
    assert!(
        !has_template,
        "content with only whitespace between slots should NOT be a Template",
    );
}

#[test]
fn text_with_interpolation_recognized_as_template() {
    // `Hello {name}!` — has non-whitespace text around the slot.
    // Should be recognized as a Template.
    let p = lower_ink("VAR name = \"world\"\nHello {name}!\n");
    let r = root(&p);
    let has_template = r.body.iter().any(|s| {
        matches!(&s.kind, lir::StmtKind::EmitLine(e) if matches!(&e.line, lir::RecognizedLine::Template { .. }))
    });
    assert!(
        has_template,
        "content with non-whitespace text + interpolation should be Template",
    );
}

/// Only a divert in the string splits the line (#3958). Any other line stays
/// one entry for translators.
#[test]
fn a_string_with_a_divert_in_it_keeps_a_line_from_being_a_template() {
    for (string, is_template) in [
        ("q {n: a|b}", true),
        ("q {a|b}", true),
        ("q {n:-> k}", false),
        ("q {n:-> k ->}", false),
        ("q {n:<- k}", false),
        ("q {n:->->}", false),
        ("q {\"in {n:-> k}\"}", false),
    ] {
        let source = format!("VAR n = 1\nTop {{\"{string}\"}} z\n-> END\n== k\nk\n-> END\n");
        let p = lower_ink(&source);
        let has_template = root(&p).body.iter().any(|s| {
            matches!(&s.kind, lir::StmtKind::EmitLine(e) if matches!(&e.line, lir::RecognizedLine::Template { .. }))
        });
        assert_eq!(has_template, is_template, "{string}");
    }
}
