//! The `#@was(…)` that a rename leaves behind.

use brink_ir::SymbolKind;
use brink_ir::source_tools::Rewrite;
use rowan::{TextRange, TextSize};

/// That of a knot or stitch is the first line below its header. Others have it above
/// them, and above their docs: a line between the docs and the declaration would
/// separate them.
pub(crate) fn record_name(
    source: &str,
    declaration: TextRange,
    kind: SymbolKind,
    old_name: &str,
) -> Option<Rewrite> {
    let start = usize::from(declaration.start());
    let at = if matches!(kind, SymbolKind::Knot | SymbolKind::Stitch) {
        start + source.get(start..)?.find('\n')? + 1
    } else {
        let line = source.get(..start)?.rfind('\n').map_or(0, |i| i + 1);
        let attached = source[..line]
            .split_inclusive('\n')
            .rev()
            .take_while(|above| {
                let above = above.trim_start();
                above.starts_with("///") || above.starts_with("#@")
            })
            .map(str::len)
            .sum::<usize>();
        line - attached
    };
    Some(Rewrite {
        range: TextRange::empty(TextSize::try_from(at).ok()?),
        text: format!("#@was({old_name})\n"),
    })
}
