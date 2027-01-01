//! Changing the kind of an `.ink` line, by its markers.

use brink_ir::source_tools::{ConvertTarget, Rewrite};
use rowan::{TextRange, TextSize};

pub(crate) fn convert(line: &str, to: ConvertTarget, depth: u32) -> Option<Rewrite> {
    let marker = match to {
        ConvertTarget::Narrative => "",
        ConvertTarget::Choice { sticky: false } => "* ",
        ConvertTarget::Choice { sticky: true } => "+ ",
        ConvertTarget::Gather => "- ",
        ConvertTarget::ChoiceBody => "  ",
    };
    Some(Rewrite {
        range: TextRange::up_to(TextSize::of(markers(line))),
        text: marker.repeat(usize::try_from(depth).ok()?),
    })
}

/// The indent and the markers that `line` starts with, and the spaces after them.
fn markers(line: &str) -> &str {
    let spaces = |rest: &str| rest.len() - rest.trim_start_matches(' ').len();
    let mut end = spaces(line);
    let is_choice = line[end..].starts_with(['*', '+']);
    loop {
        let rest = &line[end..];
        let is_marker = if is_choice {
            rest.starts_with(['*', '+'])
        } else {
            rest.starts_with('-') && !rest.starts_with("->")
        };
        if !is_marker {
            return &line[..end];
        }
        end += 1 + spaces(&rest[1..]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers_are_the_start_of_a_line() {
        for (line, expected) in [
            ("Hello", ""),
            ("  Hello", "  "),
            ("* * Go", "* * "),
            (" *+Go", " *+"),
            ("- - Go", "- - "),
            ("- * Go", "- "),
            ("-> go", ""),
            ("- -> go", "- "),
            ("-", "-"),
        ] {
            assert_eq!(markers(line), expected, "{line:?}");
        }
    }

    #[test]
    fn there_is_one_marker_for_each_level() {
        let text = |to, depth| convert("Hi", to, depth).map(|rewrite| rewrite.text);
        let choice = ConvertTarget::Choice { sticky: false };
        assert_eq!(text(choice, 2).as_deref(), Some("* * "));
        assert_eq!(text(ConvertTarget::Gather, 3).as_deref(), Some("- - - "));
        assert_eq!(text(ConvertTarget::ChoiceBody, 2).as_deref(), Some("    "));
        assert_eq!(text(ConvertTarget::Narrative, 2).as_deref(), Some(""));
    }
}
