//! Bodies and declarations in `.brink`.

use std::fmt::Write as _;

use brink_ir::source_tools::{Body, Cut, Declaration, DeclarationKind, body_around, touched};
use brink_syntax_native::ast::{AstNode as _, StmtBlock};
use brink_syntax_native::{SyntaxKind, SyntaxNode};
use rowan::{GreenNode, TextRange};

fn blank(kind: SyntaxKind) -> bool {
    kind.is_trivia() || kind == SyntaxKind::NEWLINE
}

fn is_body(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::SOURCE_FILE
            | SyntaxKind::STMT_BLOCK
            | SyntaxKind::BLOCK
            | SyntaxKind::SCENE_BODY
            | SyntaxKind::CHOICE_BODY
            | SyntaxKind::IF_ARM
            | SyntaxKind::ELSE_BRANCH
            | SyntaxKind::MATCH_ARM
            | SyntaxKind::ENTRY
    )
}

pub(crate) fn body_at(tree: &GreenNode, lines: TextRange) -> Result<Body, Cut> {
    let root = SyntaxNode::new_root(tree.clone());
    let node = body_around(&root, lines, blank, is_body).ok_or(Cut::Block)?;
    // What a body holds are nodes. Its own tokens are its brackets and bullet.
    let has_bracket = touched(&node, lines, blank).any(|child| {
        child.as_token().is_some_and(|token| {
            !matches!(
                token.kind(),
                SyntaxKind::DOC_COMMENT_OUTER | SyntaxKind::DOC_COMMENT_INNER
            )
        })
    });
    if has_bracket {
        return Err(Cut::Block);
    }
    match node.kind() {
        SyntaxKind::SOURCE_FILE => Err(Cut::Outside),
        SyntaxKind::STMT_BLOCK => {
            let value = StmtBlock::cast(node).and_then(|block| block.tail());
            if value.is_some_and(|value| lines.contains(value.text_range().start())) {
                return Err(Cut::Value);
            }
            Ok(Body::Code)
        }
        _ => Ok(Body::Prose),
    }
}

pub(crate) fn declaration(new: &Declaration<'_>) -> String {
    let open = match (new.kind, new.body) {
        (DeclarationKind::Function, Body::Prose) => ">{",
        (DeclarationKind::Function, Body::Code) | (_, Body::Prose) => "{",
        (_, Body::Code) => "~{",
    };
    let (keyword, last) = match new.kind {
        DeclarationKind::Knot => ("flow", None),
        DeclarationKind::Tunnel => ("flow", Some("return")),
        DeclarationKind::Function => ("fn", None),
    };
    let end = match new.body {
        Body::Prose => "",
        Body::Code => ";",
    };
    let mut text = format!("{keyword} {}() {open}\n", new.name);
    for line in new.lines.lines() {
        if !line.is_empty() {
            text.push_str(new.indent);
            text.push_str(line);
        }
        text.push('\n');
    }
    if let Some(last) = last {
        let _ = writeln!(text, "{}{last}{end}", new.indent);
    }
    text.push_str("}\n");
    text
}
