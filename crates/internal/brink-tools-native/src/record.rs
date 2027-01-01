//! The `@[was(…)]` that a rename leaves behind.

use brink_ir::source_tools::{Rewrite, line_start};
use rowan::TextRange;

/// A declaration starts with its `///` lines, so this goes above those and below any
/// other `@[…]`.
pub(crate) fn record_name(source: &str, declaration: TextRange, old_name: &str) -> Rewrite {
    let at = declaration.start();
    let start = line_start(source, at);
    let is_first =
        source[..usize::from(start)].is_empty() || source[..usize::from(start)].ends_with('\n');
    let text = if is_first {
        let indent = &source[TextRange::new(start, at)];
        format!("@[was({old_name})]\n{indent}")
    } else {
        format!("\n@[was({old_name})]\n")
    };
    Rewrite {
        range: TextRange::empty(at),
        text,
    }
}
