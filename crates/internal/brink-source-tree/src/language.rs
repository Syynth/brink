//! Which of the two languages a file is written in.
//!
//! This is the only place that answers the question. Everything else asks here,
//! so that no two parts of brink can disagree about a file.

use std::path::Path;

/// The language of a source file: ink (`.ink`) or brink's own (`.brink`).
///
/// Not to be confused with the `dialect` setting, which says how much of ink's
/// extended syntax an `.ink` file may use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Language {
    /// `.ink`
    Ink,
    /// `.brink`
    Native,
}

impl Language {
    /// The language that `path`'s extension names, or `None` if it names
    /// neither. Upper and lower case mean the same: file systems that ignore
    /// case can list `story.ink` as `STORY.INK`.
    #[must_use]
    pub fn from_extension(path: impl AsRef<Path>) -> Option<Self> {
        let ext = path.as_ref().extension()?;
        [Self::Ink, Self::Native]
            .into_iter()
            .find(|language| ext.eq_ignore_ascii_case(language.extension()))
    }

    /// The language to read `path` as. A path that names neither language,
    /// such as the made-up name of a source in memory, counts as ink.
    #[must_use]
    pub fn of(path: impl AsRef<Path>) -> Self {
        Self::from_extension(path).unwrap_or(Self::Ink)
    }

    /// The extension of this language's files, without the dot.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Ink => "ink",
            Self::Native => "brink",
        }
    }

    /// `path` without this language's extension, or all of `path` if it ends
    /// in something else.
    #[must_use]
    pub fn strip_extension(self, path: &str) -> &str {
        match path.rsplit_once('.') {
            Some((stem, ext)) if ext.eq_ignore_ascii_case(self.extension()) => stem,
            _ => path,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Language::{self, Ink, Native};

    #[test]
    fn the_extension_names_the_language() {
        for (path, language) in [
            ("story.ink", Some(Ink)),
            ("story.INK", Some(Ink)),
            ("main.brink", Some(Native)),
            ("Market/Vendor.Brink", Some(Native)),
            ("brink.toml", None),
            ("notes.brink.txt", None),
            ("brink", None),
        ] {
            assert_eq!(Language::from_extension(path), language, "{path}");
        }
    }

    #[test]
    fn a_path_that_names_neither_language_is_read_as_ink() {
        assert_eq!(Language::of("no_extension"), Ink);
        assert_eq!(Language::of("main.BRINK"), Native);
    }

    #[test]
    fn only_the_languages_own_extension_is_stripped() {
        assert_eq!(Native.strip_extension("npcs/vendor.brink"), "npcs/vendor");
        assert_eq!(Native.strip_extension("npcs/vendor.BRINK"), "npcs/vendor");
        assert_eq!(Native.strip_extension("story.ink"), "story.ink");
        assert_eq!(Ink.strip_extension("a.b/story"), "a.b/story");
    }
}
