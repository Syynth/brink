//! Trait-based HIR lowering.
//!
//! Uses extension traits on AST nodes, a read-only scope / write-only sink
//! split, and typed output enums with the [`Diagnosed`] proof token to
//! prevent silent drops.

mod backbone;
mod block;
mod choice;
mod conditional;
mod content;
mod context;
mod decl;
mod directive;
mod divert;
mod doc_comment;
mod expr;
mod helpers;
mod structure;
mod types;

#[cfg(test)]
mod tests;

// Re-export core infrastructure.
pub use context::{Diagnosed, EffectSink, LowerScope, LowerSink, Lowered};

// Re-export phase traits.
pub use block::LowerBlock;
pub use choice::LowerChoice;
pub use conditional::{LowerConditional, LowerSequence};
pub use content::{BodyBackend, LowerBody};
pub(in crate::hir) use content::{
    keep_space_before_tags, spring, spring_before_divert, trim_line_end,
};
pub use decl::DeclareSymbols;
pub use divert::LowerDivert;
pub use expr::LowerExpr;
pub(in crate::hir) use helpers::content_ends_with_glue;

// Re-export backbone.
pub use backbone::{
    BodyChild, BranchChild, classify_body_child, classify_branch_child, lower_simple_body,
};

// Re-export accumulator types.
pub use content::{
    ContentAccumulator, ContentLineOutput, DirectBackend, HandleResult, Integrate, LogicLineOutput,
};

// Re-export weave folding.
pub use block::{WeaveItem, fold_weave};

// Re-export public API.
pub use structure::{lower, lower_declarations, lower_single_knot, lower_top_level};
