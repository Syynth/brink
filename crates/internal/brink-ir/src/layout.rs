//! Whose container layout a story is lowered to.

/// Which compiler's containers lowering builds.
///
/// Two callers can ask for different layouts of the same story, so this is an
/// argument all the way down, and part of the key of any cached result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Layout {
    /// brink's own. Every story that brink runs is built with it.
    #[default]
    Brink,
    /// What ink's compiler would build, for working out the path that ink
    /// gives a container. It keeps what brink has no use for: line breaks and
    /// jumps that can't be reached, and gathers that nothing refers to. Inline
    /// alternatives stay where they were written.
    Ink,
}

impl Layout {
    #[must_use]
    pub fn is_ink(self) -> bool {
        self == Self::Ink
    }
}

/// Starts the name of a weave that [`Layout::Ink`] gives a container of its
/// own. No label in a story can start with `$`.
pub const NESTED_WEAVE: &str = "$weave";
