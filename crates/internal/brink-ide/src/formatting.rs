use brink_db::ProjectDb;
use brink_ir::source_tools::FormatError;
use rowan::TextRange;

use crate::declarations::{Declared, OpenFile, find};

/// The file at `path`, whose text is `source`, laid out the standard way for
/// its language. `indent` is the project's `[project] indent`.
///
/// # Errors
///
/// [`FormatError`] if the file can't be laid out without guessing. Callers leave
/// it alone then.
pub fn format(path: &str, source: &str, indent: Option<u8>) -> Result<String, FormatError> {
    crate::language::source_tools(path).format(source, &brink_project_config::indent_unit(indent))
}

/// Lay out only a knot, or one of its stitches, and leave the rest as it is.
///
/// What isn't there, or can't be laid out, stays as it is too.
#[must_use]
pub fn format_region(file: OpenFile<'_>, knot: &str, stitch: Option<&str>) -> String {
    Formatted::new(file)
        .and_then(|formatted| formatted.region(&file.knots(), knot, stitch))
        .unwrap_or_else(|| file.source().to_owned())
}

/// A file after formatting, to take parts of.
pub(crate) struct Formatted<'a> {
    file: OpenFile<'a>,
    db: ProjectDb,
    id: brink_ir::FileId,
}

impl<'a> Formatted<'a> {
    /// `None` if that changes nothing, or can't be done.
    pub(crate) fn new(file: OpenFile<'a>) -> Option<Self> {
        let text = format(file.path(), file.source(), file.indent).ok()?;
        if text == file.source() {
            return None;
        }
        let mut db = ProjectDb::new();
        let id = db.update_file(file.path(), text);
        Some(Self { file, db, id })
    }

    /// The source with one knot or stitch of it laid out. `knots` are the ones of
    /// the source.
    pub(crate) fn region(
        &self,
        knots: &[Declared<'_>],
        knot: &str,
        stitch: Option<&str>,
    ) -> Option<String> {
        let formatted = OpenFile {
            db: &self.db,
            file: self.id,
            indent: self.file.indent,
        };
        let from = lines(&formatted.knots(), knot, stitch)?;
        let to = lines(knots, knot, stitch)?;
        let mut result = self.file.source().to_owned();
        result.replace_range(
            std::ops::Range::<usize>::from(to),
            &formatted.source()[from],
        );
        Some(result)
    }
}

fn lines(knots: &[Declared<'_>], knot: &str, stitch: Option<&str>) -> Option<TextRange> {
    let knot = find(knots, knot)?;
    let item = match stitch {
        Some(stitch) => find(&knot.stitches, stitch)?,
        None => knot,
    };
    Some(item.region?.lines)
}
