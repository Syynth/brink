//! The `.ink` frontend: turns a parsed `.ink` file into HIR, the form the rest
//! of the compiler works on.
//!
//! What this crate has to produce is written down in
//! `docs/hir-admission-contract.md`. Nothing after it may ask whether a file
//! was `.ink`: a question the languages answer differently is recorded in the
//! HIR here.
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
mod provenance;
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
pub use decl::DeclareSymbols;
/// Reading `#@…` directives, for the editor tools that change them.
pub use directive::{
    ParsedDirective, attached_declaration, directives_before, is_file_module_line,
    is_file_was_line, leading_body_directives, parse_effects_clauses, sole_directive,
};
pub use divert::LowerDivert;
pub use expr::LowerExpr;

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
pub use provenance::{InkProvenanceResolver, ink_provenance};
pub use structure::{lower, lower_declarations, lower_single_knot, lower_top_level};
