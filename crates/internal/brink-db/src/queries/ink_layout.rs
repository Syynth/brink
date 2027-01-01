//! The story as ink's compiler would lay it out ([`Layout::Ink`]), next to
//! brink's own.
//!
//! Only what depends on the layout is done again. Names, types, declarations
//! and `INCLUDE`s are the same in both, so these queries read the ones the
//! normal compile uses. Nothing in the normal compile reads anything here.

use std::sync::Arc;

use brink_ir::hir::rebase::Rebase as _;
use brink_ir::{Block, HirFile, Knot, Layout};
use rowan::TextSize;

use super::segments::{FileSegment, file_segments_query};
use super::{
    KnotChunkKey, Language, LirProduct, LoweredChunk, ProjectInput, SourceFile, link, lower_knot,
    lowered_query, product_in_closure, stamp,
};

/// What of one segment depends on the layout. Ranges are from the start of
/// the segment, as in [`super::segments::LoweredSegment`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct InkSegment {
    knots: Vec<Knot>,
    top_level_knots: Vec<Knot>,
    root_content: Block,
}

#[salsa::tracked(returns(ref))]
pub(crate) fn ink_segment_query<'db>(
    db: &'db dyn salsa::Database,
    file: SourceFile,
    segment: FileSegment<'db>,
) -> Arc<InkSegment> {
    let file_id = file.file_id(db);
    let tree = brink_syntax::parse(segment.text(db)).tree();
    // The normal lowering reports the diagnostics.
    let knots = tree
        .knots()
        .filter_map(|knot| brink_frontend_ink::lower_single_knot(file_id, &knot, Layout::Ink).0)
        .collect();
    let (root_content, top_level_knots, _) =
        brink_frontend_ink::lower_top_level(file_id, &tree, Layout::Ink);
    Arc::new(InkSegment {
        knots,
        top_level_knots,
        root_content,
    })
}

/// One file's HIR, with ids on its containers. It isn't normalized, because
/// that is what lifts inline alternatives out of their line.
#[salsa::tracked(returns(ref))]
pub(crate) fn ink_stamped_query(
    db: &dyn salsa::Database,
    project: ProjectInput,
    file: SourceFile,
) -> Arc<HirFile> {
    let mut hir = lowered_query(db, project, file).hir.clone();
    if Language::of(file.path(db)) == Language::Ink {
        let file_id = file.file_id(db);
        let segments: Vec<_> = file_segments_query(db, file)
            .iter()
            .map(|&segment| {
                let mut lowered = (**ink_segment_query(db, file, segment)).clone();
                let offset = TextSize::from(segment.offset(db));
                lowered.root_content.rebase(offset, file_id);
                for knot in lowered.knots.iter_mut().chain(&mut lowered.top_level_knots) {
                    knot.rebase(offset, file_id);
                }
                lowered
            })
            .collect();
        // The order `assemble_lowered_file` puts them in.
        hir.knots.clear();
        let mut top_level_knots = Vec::new();
        for (i, segment) in segments.into_iter().enumerate() {
            if i == 0 {
                hir.root_content = segment.root_content;
            }
            hir.knots.extend(segment.knots);
            top_level_knots.extend(segment.top_level_knots);
        }
        hir.knots.append(&mut top_level_knots);
    }
    Arc::new(stamp(db, project, file, hir))
}

#[salsa::tracked(returns(clone), no_eq)]
pub(crate) fn ink_knot_chunk_query(
    db: &dyn salsa::Database,
    project: ProjectInput,
    key: KnotChunkKey<'_>,
) -> LoweredChunk {
    let file_id = key.file(db);
    let files = project.files(db);
    let Some(file) = files.iter().find(|f| f.file_id(db) == file_id) else {
        return LoweredChunk::default();
    };
    let hir = ink_stamped_query(db, project, *file);
    match hir.knots.get(key.knot_index(db) as usize) {
        Some(knot) => lower_knot(db, project, file_id, knot, Layout::Ink),
        None => LoweredChunk::default(),
    }
}

/// The whole program in ink's layout. Its errors are those of a normal
/// compile, minus any about how brink itself stores a line.
#[salsa::tracked(returns(ref), no_eq)]
pub(crate) fn ink_layout_query(db: &dyn salsa::Database, project: ProjectInput) -> LirProduct {
    product_in_closure(db, project, |db, project| link(db, project, Layout::Ink))
}
