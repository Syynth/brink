//! The story as ink's compiler would lay it out ([`Layout::Ink`]), next to
//! brink's own.
//!
//! Only what depends on the layout is done again. Names, types, declarations
//! and `INCLUDE`s are the same in both, so these queries read the ones the
//! normal compile uses. All it reads from here is [`shuffle_paths`].

use std::sync::Arc;

use brink_codegen_inkb::ShufflePaths;
use brink_codegen_json::EmitError;
use brink_ir::hir::rebase::Rebase as _;
use brink_ir::lir::{ContainerKind, has_shuffle};
use brink_ir::{Block, HirFile, Knot, Layout, Provenance};
use rowan::TextSize;

use crate::determinism::{LookupMap, LookupSet};

use super::segments::{FileSegment, file_segments_query};
use super::{
    KnotChunkKey, Language, LirProduct, LoweredChunk, ProjectInput, SourceFile, assemble, link,
    lir_prelude_decls_query, lower_knot, lowered_query, product_in_closure,
    resolutions_index_query, stamp,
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

/// A file's root content and declarations, without its knots. It isn't
/// normalized, because that is what lifts inline alternatives out of their
/// line.
#[salsa::tracked(returns(ref))]
pub(crate) fn ink_root_query(
    db: &dyn salsa::Database,
    project: ProjectInput,
    file: SourceFile,
) -> Arc<HirFile> {
    let lowered = &lowered_query(db, project, file).hir;
    let mut hir = HirFile {
        knots: Vec::new(),
        ..lowered.clone()
    };
    if Language::of(file.path(db)) == Language::Ink
        && let Some(&first) = file_segments_query(db, file).first()
    {
        let mut root = ink_segment_query(db, file, first).root_content.clone();
        root.rebase(TextSize::from(first.offset(db)), file.file_id(db));
        hir.root_content = root;
    }
    Arc::new(stamp(db, project, file, hir))
}

/// One knot, with ids on its containers.
fn ink_knot(
    db: &dyn salsa::Database,
    project: ProjectInput,
    file: SourceFile,
    index: usize,
) -> Option<Knot> {
    let knot = lowered_query(db, project, file).hir.knots.get(index)?;
    let knot = match Language::of(file.path(db)) {
        Language::Native => knot.clone(),
        Language::Ink => {
            let start = u32::from(knot.ptr.range.start());
            let segments = file_segments_query(db, file);
            let segment = *segments.iter().rfind(|s| s.offset(db) <= start)?;
            let offset = TextSize::from(segment.offset(db));
            let lowered = ink_segment_query(db, file, segment);
            let mut knot = lowered
                .knots
                .iter()
                .chain(&lowered.top_level_knots)
                .find(|k| k.ptr.range + offset == knot.ptr.range)?
                .clone();
            knot.rebase(offset, file.file_id(db));
            knot
        }
    };
    let alone = HirFile {
        knots: vec![knot],
        ..HirFile::default()
    };
    stamp(db, project, file, alone).knots.pop()
}

#[salsa::tracked(returns(clone), no_eq)]
pub(crate) fn ink_knot_chunk_query(
    db: &dyn salsa::Database,
    project: ProjectInput,
    key: KnotChunkKey<'_>,
) -> LoweredChunk {
    let file_id = key.file(db);
    let mut files = project.files(db).iter();
    files
        .find(|f| f.file_id(db) == file_id)
        .and_then(|file| ink_knot(db, project, *file, key.knot_index(db) as usize))
        .map_or_default(|knot| lower_knot(db, project, file_id, &knot, Layout::Ink))
}

/// The whole program in ink's layout. Its errors are those of a normal
/// compile, minus any about how brink itself stores a line.
#[salsa::tracked(returns(ref), no_eq)]
pub(crate) fn ink_layout_query(db: &dyn salsa::Database, project: ProjectInput) -> LirProduct {
    product_in_closure(db, project, |db, project| link(db, project, Layout::Ink))
}

/// Where ink puts each shuffle in `program`, which is the normal compile's.
///
/// ink seeds a shuffle with the path of its container, so brink needs that path
/// to pick what ink picks. Only what has a shuffle in it is laid out again.
pub(crate) fn shuffle_paths(
    db: &dyn salsa::Database,
    project: ProjectInput,
    program: &brink_ir::lir::Program,
) -> ShufflePaths {
    let mut paths = ShufflePaths::new();
    let (knots, root): (Vec<_>, Vec<_>) = program
        .root
        .children
        .iter()
        .partition(|c| c.kind == ContainerKind::Knot);
    if has_shuffle(&program.root.body, &[])
        || root.iter().any(|c| has_shuffle(&c.body, &c.children))
    {
        paths.extend(root_shuffle_paths_query(db, project).iter().cloned());
    }
    let with_shuffle: LookupSet<_> = knots
        .iter()
        .filter(|c| has_shuffle(&c.body, &c.children))
        .map(|c| c.provenance)
        .collect();
    if with_shuffle.is_empty() {
        return paths;
    }
    for file in project.files(db) {
        let knots = &lowered_query(db, project, *file).hir.knots;
        for (index, _) in (0u32..)
            .zip(knots)
            .filter(|(_, knot)| with_shuffle.contains(&knot.ptr))
        {
            let key = KnotChunkKey::new(db, file.file_id(db), index);
            paths.extend(knot_shuffle_paths_query(db, project, key).iter().cloned());
        }
    }
    paths
}

/// [`shuffle_paths`] for one knot.
#[salsa::tracked(returns(ref))]
pub(crate) fn knot_shuffle_paths_query(
    db: &dyn salsa::Database,
    project: ProjectInput,
    key: KnotChunkKey<'_>,
) -> Vec<(Provenance, String)> {
    let chunk = ink_knot_chunk_query(db, project, key).chunk;
    let decls = &lir_prelude_decls_query(db, project).decls;
    let program = brink_ir::lir::assemble_program(
        &brink_ir::lir::assemble_prelude((**decls).clone(), Vec::new()),
        vec![(*chunk).clone()],
        &[],
        &resolutions_index_query(db, project).index,
        &LookupMap::default(),
    );
    found(&program)
}

/// [`shuffle_paths`] for everything outside a knot. The root content of every
/// file is one piece in ink, so it's done together.
#[salsa::tracked(returns(ref))]
pub(crate) fn root_shuffle_paths_query(
    db: &dyn salsa::Database,
    project: ProjectInput,
) -> Vec<(Provenance, String)> {
    found(&assemble(db, project, Layout::Ink, false).0)
}

/// A shuffle without a path still works. It only picks differently from ink, so
/// a problem here never stops a compile.
fn found(program: &brink_ir::lir::Program) -> Vec<(Provenance, String)> {
    brink_codegen_json::shuffle_paths(program).unwrap_or_else(|error| {
        match error {
            EmitError::Unsupported(_) => tracing::debug!("a shuffle has no path in ink: {error}"),
            EmitError::Layout(_) => tracing::warn!("couldn't find a shuffle's path: {error}"),
        }
        Vec::new()
    })
}
