//! Include lowering: `include_site`.

use brink_syntax::SyntaxKind;
use brink_syntax::ast::{self, AstNode};

use brink_ir::IncludeSite;
use brink_ir::provenance::NodeClass;

use super::super::context::LowerScope;

pub fn include_site(scope: &LowerScope, inc: &ast::IncludeStmt) -> IncludeSite {
    // The parser always materializes a FILE_PATH node inside INCLUDE_STMT
    // (possibly empty) and reports E037 if it's missing. So file_path() is
    // guaranteed to return Some (lane-A audit, #709: E011 is unreachable).
    let Some(file_path) = inc.file_path() else {
        // Unreachable: parser always creates FILE_PATH. E011 is retired.
        unreachable!("parser guarantees FILE_PATH node in INCLUDE_STMT")
    };
    let raw = file_path.text();
    let trimmed = raw.trim();
    let cleaned = trimmed
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(trimmed);
    let plays_text = inc
        .syntax()
        .parent()
        .is_some_and(|parent| parent.kind() == SyntaxKind::SOURCE_FILE);
    IncludeSite {
        file_path: cleaned.to_owned(),
        path_range: file_path.syntax().text_range(),
        plays_text,
        ptr: scope.prov(NodeClass::Include, inc.syntax()),
    }
}
