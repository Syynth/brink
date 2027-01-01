//! HIR (High-level Intermediate Representation) types.
//!
//! The HIR is a rich semantic tree, one per source file, that a frontend makes
//! from the file's syntax. It preserves the full structure of the source — expressions
//! stay as trees, choices and conditionals keep their branch structure, diverts
//! are semantic nodes — with weave nesting resolved and syntactic sugar stripped.

pub mod construct;
mod diagnostic_explanations;
mod diagnostics;
pub mod doc_block;
pub mod frame_shape;
pub mod integer;
mod normalize;
pub mod projection;
pub mod rebase;
pub mod spacing;
mod spans;
mod stamp;
mod types;
pub mod visit;

pub use construct::{ConstructForm, ConstructTarget};
pub use diagnostics::*;
pub use frame_shape::{AwaitFrameShape, ContinuationSite, compute_frame_shapes};
pub(crate) use normalize::extend_with_branch;
pub use normalize::{SYNTHETIC_TEMP_PREFIX, is_synthetic_temp_name, normalize_file};
pub use spans::expr_span;
pub(crate) use stamp::{derive_id, rederive_cloned_block};
pub use stamp::{root_content_scope_path, stamp_container_ids};
pub use types::*;
pub use visit::{ContentContext, HirVisitor, walk_block, walk_expr};
