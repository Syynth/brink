//! Fixes for problems that only one of the languages can have. The language solves
//! them itself: [`SourceTools::fix`](brink_ir::source_tools::SourceTools::fix).

use brink_ir::{Diagnostic, DiagnosticCode};

use crate::fix::{Applicability, Fix, FixCx, Fixer};
use crate::language::source_tools;
use crate::rename::FileEdit;

#[cfg(test)]
mod effects_tag;
#[cfg(test)]
mod empty_logic_line;
#[cfg(test)]
mod redundant_visibility;
#[cfg(test)]
mod stale_was;

/// The fix for a problem with this code.
pub struct LanguageFixer(pub DiagnosticCode);

impl Fixer for LanguageFixer {
    fn code(&self) -> DiagnosticCode {
        self.0
    }

    fn max_applicability(&self) -> Applicability {
        Applicability::Safe
    }

    fn fixes(&self, cx: &FixCx<'_>, d: &Diagnostic) -> Vec<Fix> {
        let db = cx.db;
        let (Some(path), Some(source), Some(tree)) = (
            db.file_path(d.file),
            db.source(d.file),
            db.syntax_tree(d.file),
        ) else {
            return Vec::new();
        };
        let rewrite = source_tools(path).fix(source, tree, d);
        rewrite
            .into_iter()
            .map(|rewrite| Fix {
                code: d.code,
                title: rewrite.title.to_owned(),
                applicability: Applicability::Safe,
                edits: vec![FileEdit {
                    file: d.file,
                    range: rewrite.range,
                    new_text: rewrite.text,
                }],
                caret: None,
            })
            .collect()
    }
}
