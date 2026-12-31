//! What an editor shows about source text, line by line and token by token.
//!
//! Nothing in the compiler's own pipeline needs these answers. They are a
//! crate of their own rather than part of `brink-ide` because `brink-db`
//! caches them, and `brink-ide` depends on `brink-db`.
//!
//! - [`semantic_tokens`]: the colour of each token
//! - [`line_context`]: the role of each line, for the editor's layout
//! - [`trivia`]: the comments and blank lines, which HIR doesn't record
//! - [`classify_line`]: which `@[convention]` handler claims a line
//! - [`explain_match`]: why that handler and not another

mod classify;
mod explain;
pub mod line_context;
pub mod semantic_tokens;
pub mod trivia;

pub use classify::{
    ClassifiedCapture, ClassifiedMatch, LineClassification, classify_line,
    nearest_element_candidate,
};
pub use explain::{ExplainMatchCache, LineExplanation, explain_match, explain_match_node};
