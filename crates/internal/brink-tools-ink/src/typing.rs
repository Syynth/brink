//! What is being typed in an `.ink` file.

use brink_ir::source_tools::Typing;
use rowan::TextSize;

/// Code in ink is marked on its own line, so only an `INCLUDE` is special. There has
/// to be a space after the keyword: until then, it's the keyword that is typed.
pub(crate) fn typing(source: &str, at: TextSize) -> Typing {
    let before = &source[..usize::from(at)];
    let line = before.rsplit('\n').next().unwrap_or(before).trim_start();
    match line.strip_prefix("INCLUDE") {
        Some(rest) if rest.starts_with(char::is_whitespace) => Typing::IncludePath {
            start: at - TextSize::of(rest.trim_start()),
        },
        _ => Typing::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at_end(source: &str) -> Typing {
        typing(source, TextSize::of(source))
    }

    #[test]
    fn an_include_path_starts_after_the_keyword() {
        for (source, path) in [
            ("INCLUDE ", ""),
            ("INCLUDE ../sha", "../sha"),
            ("Hi\n  INCLUDE  f0001.i", "f0001.i"),
        ] {
            let start = TextSize::of(source) - TextSize::of(path);
            assert_eq!(at_end(source), Typing::IncludePath { start }, "{source:?}");
        }
    }

    #[test]
    fn a_keyword_or_a_longer_word_is_not_a_path() {
        for source in ["INCLUDE", "INCLUDES all", "", "INCLUDE a.ink\n"] {
            assert_eq!(at_end(source), Typing::Other, "{source:?}");
        }
    }
}
