//! The knots and stitches of a file, or its flows, functions and nested flows,
//! and the text that each one owns.

use brink_db::{LiveProject, ProjectDb};
use brink_ir::source_tools::{Region, SourceTools};
use brink_ir::{DivertPath, FileId, HirFile, Provenance, Stmt};
use rowan::{TextRange, TextSize};

/// A file that an editor tool works on.
#[derive(Clone, Copy)]
pub struct OpenFile<'a> {
    pub db: &'a ProjectDb,
    pub file: FileId,
    /// The project's `[project] indent`.
    pub indent: Option<u8>,
}

impl<'a> OpenFile<'a> {
    /// A file of `db`, which has no settings.
    #[cfg(test)]
    pub(crate) fn of(db: &'a ProjectDb, path: &str) -> Option<Self> {
        Some(Self {
            db,
            file: db.file_id(path)?,
            indent: None,
        })
    }

    /// The file at `path` in an open project.
    #[must_use]
    pub fn at(project: &'a LiveProject, path: &str) -> Option<Self> {
        let db = project.db();
        Some(Self {
            db,
            file: db.file_id(path)?,
            indent: project.settings().indent(),
        })
    }

    #[must_use]
    pub fn source(&self) -> &'a str {
        self.db.source(self.file).unwrap_or_default()
    }

    #[must_use]
    pub fn path(&self) -> &'a str {
        self.db.file_path(self.file).unwrap_or_default()
    }

    pub(crate) fn tools(&self) -> &'static dyn SourceTools {
        crate::language::source_tools(self.path())
    }

    pub(crate) fn indent_unit(&self) -> String {
        brink_project_config::indent_unit(self.indent)
    }

    /// The file's knots, in the order they are in.
    pub(crate) fn knots(&self) -> Vec<Declared<'a>> {
        let (Some(hir), Some(tree)) = (self.db.hir(self.file), self.db.syntax_tree(self.file))
        else {
            return Vec::new();
        };
        let region = |ptr: Provenance| self.tools().region(self.source(), tree, ptr.text_range());
        declared(hir, region)
    }
}

/// A knot or a stitch, or a flow or a function.
pub(crate) struct Declared<'a> {
    pub name: &'a str,
    pub is_function: bool,
    /// The story starts here because of the name, as with `flow main()`.
    pub is_start: bool,
    /// Without its docs.
    pub range: TextRange,
    /// `None` if it can't be moved around.
    pub region: Option<Region>,
    pub stitches: Vec<Declared<'a>>,
}

impl Declared<'_> {
    pub(crate) fn contains(&self, offset: TextSize) -> bool {
        self.range.contains(offset)
            || self
                .region
                .is_some_and(|region| region.lines.contains(offset))
    }
}

/// The names of the knot that has `offset` in it and of its stitches.
pub(crate) fn knot_at(hir: &HirFile, offset: TextSize) -> Option<(&str, Vec<&str>)> {
    let knot = hir
        .knots
        .iter()
        .find(|knot| knot.ptr.text_range().contains(offset))?;
    let stitches = knot.stitches.iter().map(|it| it.name.text.as_str());
    Some((&knot.name.text, stitches.collect()))
}

fn declared(hir: &HirFile, region: impl Fn(Provenance) -> Option<Region>) -> Vec<Declared<'_>> {
    // The divert to it isn't in the text, so it has no place of its own.
    let start = hir.root_content.stmts.iter().find_map(|stmt| match stmt {
        Stmt::Divert(divert) if divert.ptr.is_none() => match &divert.target.path {
            DivertPath::Path(path) => Some(path.range),
            _ => None,
        },
        _ => None,
    });
    let mut knots: Vec<Declared<'_>> = hir
        .knots
        .iter()
        .map(|knot| Declared {
            name: &knot.name.text,
            is_function: knot.is_function,
            is_start: start == Some(knot.name.range),
            range: knot.ptr.text_range(),
            region: region(knot.ptr),
            stitches: knot
                .stitches
                .iter()
                .map(|stitch| Declared {
                    name: &stitch.name.text,
                    is_function: false,
                    is_start: false,
                    range: stitch.ptr.text_range(),
                    region: region(stitch.ptr),
                    stitches: Vec::new(),
                })
                .collect(),
        })
        .collect();
    // In ink, a stitch before the first knot is a knot in the HIR, after the rest.
    knots.sort_by_key(|knot| knot.range.start());
    knots
}

pub(crate) fn find<'d, 'a>(list: &'d [Declared<'a>], name: &str) -> Option<&'d Declared<'a>> {
    list.iter().find(|it| it.name == name)
}
