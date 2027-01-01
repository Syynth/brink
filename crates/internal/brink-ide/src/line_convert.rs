//! Changing a line from one kind to another, such as text to a choice.

pub use brink_ir::source_tools::ConvertTarget;
use brink_ir::source_tools::Rewrite;
use rowan::{TextRange, TextSize};
use serde::Serialize;

use crate::OpenFile;
use crate::line_context::LineElement;

/// A text edit: replace bytes `from..to` with `insert`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TextEdit {
    pub from: u32,
    pub to: u32,
    pub insert: String,
}

/// The edit that makes the line at `byte_offset` a `target`. It keeps the number of
/// choices it is under.
///
/// `None` if the line is something else, such as a header or a divert, or if its
/// language has no marker for it: `.brink` has choices only in a choice point.
#[must_use]
pub fn convert_element(
    file: OpenFile<'_>,
    byte_offset: u32,
    target: ConvertTarget,
) -> Option<TextEdit> {
    let source = file.source();
    let offset = source.floor_char_boundary(usize::try_from(byte_offset).ok()?);
    let before = &source[..offset];
    let start = before.rfind('\n').map_or(0, |at| at + 1);
    let line = source[start..].split('\n').next()?;

    let contexts = file.db.line_contexts(file.file)?;
    let context = contexts.get(before.matches('\n').count())?;
    if !matches!(
        context.element,
        LineElement::Narrative | LineElement::Choice | LineElement::Gather | LineElement::Blank
    ) {
        return None;
    }

    let depth = context.weave.depth.max(1);
    let Rewrite { range, text } = file.tools().convert(line, target, depth)?;
    let range: TextRange = range + TextSize::try_from(start).ok()?;
    Some(TextEdit {
        from: range.start().into(),
        to: range.end().into(),
        insert: text,
    })
}

// ── Tests ───────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::IdeSession;

    fn do_convert(source: &str, offset: u32, target: ConvertTarget) -> Option<TextEdit> {
        convert_in("test.ink", source, offset, target)
    }

    fn convert_in(
        path: &str,
        source: &str,
        offset: u32,
        target: ConvertTarget,
    ) -> Option<TextEdit> {
        let mut session = IdeSession::new();
        session.update_source(path, source.to_owned());
        convert_element(session.open_file(path)?, offset, target)
    }

    #[test]
    fn a_line_of_brink_is_not_converted() {
        let source = "flow main() {\n  Hello\n}\n";
        for target in [
            ConvertTarget::Narrative,
            ConvertTarget::Choice { sticky: false },
            ConvertTarget::Gather,
            ConvertTarget::ChoiceBody,
        ] {
            assert_eq!(convert_in("main.brink", source, 16, target), None);
        }
    }

    fn apply_edit(source: &str, edit: &TextEdit) -> String {
        let mut result = String::new();
        result.push_str(&source[..edit.from as usize]);
        result.push_str(&edit.insert);
        result.push_str(&source[edit.to as usize..]);
        result
    }

    #[test]
    fn narrative_to_gather() {
        let source = "=== start ===\nHello world\n";
        let edit = do_convert(source, 15, ConvertTarget::Gather).unwrap();
        let result = apply_edit(source, &edit);
        assert_eq!(result, "=== start ===\n- Hello world\n");
    }

    #[test]
    fn narrative_to_choice() {
        let source = "=== start ===\nHello world\n";
        let edit = do_convert(source, 15, ConvertTarget::Choice { sticky: false }).unwrap();
        let result = apply_edit(source, &edit);
        assert_eq!(result, "=== start ===\n* Hello world\n");
    }

    #[test]
    fn narrative_to_sticky_choice() {
        let source = "=== start ===\nHello world\n";
        let edit = do_convert(source, 15, ConvertTarget::Choice { sticky: true }).unwrap();
        let result = apply_edit(source, &edit);
        assert_eq!(result, "=== start ===\n+ Hello world\n");
    }

    #[test]
    fn choice_to_gather() {
        let source = "=== start ===\n* Choice one\n";
        let edit = do_convert(source, 15, ConvertTarget::Gather).unwrap();
        let result = apply_edit(source, &edit);
        assert_eq!(result, "=== start ===\n- Choice one\n");
    }

    #[test]
    fn gather_to_choice() {
        let source = "=== start ===\n* Choice one\n- Gather here\n";
        let edit = do_convert(source, 28, ConvertTarget::Choice { sticky: false }).unwrap();
        let result = apply_edit(source, &edit);
        assert_eq!(result, "=== start ===\n* Choice one\n* Gather here\n");
    }

    #[test]
    fn choice_to_narrative() {
        let source = "=== start ===\n* Choice one\n";
        let edit = do_convert(source, 15, ConvertTarget::Narrative).unwrap();
        let result = apply_edit(source, &edit);
        assert_eq!(result, "=== start ===\nChoice one\n");
    }

    #[test]
    fn choice_to_body() {
        let source = "=== start ===\n* Choice one\n";
        let edit = do_convert(source, 15, ConvertTarget::ChoiceBody).unwrap();
        let result = apply_edit(source, &edit);
        assert_eq!(result, "=== start ===\n  Choice one\n");
    }

    #[test]
    fn knot_header_not_convertible() {
        let source = "=== start ===\nHello\n";
        let edit = do_convert(source, 0, ConvertTarget::Gather);
        assert!(edit.is_none());
    }

    #[test]
    fn deep_choice_preserves_depth() {
        let source = "=== start ===\n* Outer\n* * Inner\n";
        // Offset into the "* * Inner" line
        let edit = do_convert(source, 23, ConvertTarget::Gather).unwrap();
        let result = apply_edit(source, &edit);
        assert_eq!(result, "=== start ===\n* Outer\n- - Inner\n");
    }
}
