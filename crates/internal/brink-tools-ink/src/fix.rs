//! Fixes for problems that only `.ink` files can have. Each leaves the story as
//! it was, and offers nothing when that isn't certain.

use brink_frontend_ink::{
    ParsedDirective, attached_declaration, directives_before, is_file_module_line,
    is_file_was_line, leading_body_directives, parse_effects_clauses, sole_directive,
};
use brink_ir::source_tools::{Rewrite, line_start};
use brink_ir::{Diagnostic, DiagnosticCode, EffectsAssertion};
use brink_syntax::ast::{AstNode as _, Identifier, KnotDef, LogicLine, StitchDef, TagLine};
use brink_syntax::{SyntaxKind, SyntaxNode};
use rowan::{GreenNode, NodeOrToken, TextRange, TextSize};

pub(crate) fn fix(
    source: &str,
    tree: &GreenNode,
    problem: &Diagnostic,
) -> Option<(&'static str, Rewrite)> {
    let root = SyntaxNode::new_root(tree.clone());
    let at = problem.range;
    let (title, range, text) = match problem.code {
        DiagnosticCode::E014 => (
            "Remove effect-free `~` line",
            empty_logic_line(source, &root, at)?,
            String::new(),
        ),
        DiagnosticCode::E092 => (
            "Remove the redundant visibility directive",
            redundant_visibility(&root, at)?,
            String::new(),
        ),
        DiagnosticCode::E095 => (
            "Remove stale `#@was` tag — it already names the current name",
            stale_was(&root, at)?,
            String::new(),
        ),
        DiagnosticCode::E110 => {
            let (range, text) = effects_tag(&root, at)?;
            (
                "Rewrite to the `@[effects(…)]` annotation spelling",
                range,
                text,
            )
        }
        _ => return None,
    };
    Some((title, Rewrite { range, text }))
}

/// The line of a `~` with nothing after it.
///
/// Most problems with this code are statements with a part missing, such as
/// `~ x =`. Those say something, and so does a comment.
fn empty_logic_line(source: &str, root: &SyntaxNode, at: TextRange) -> Option<TextRange> {
    let line = root
        .descendants()
        .filter_map(LogicLine::cast)
        .find(|line| line.syntax().text_range() == at)?;
    let is_bare = line.syntax().children_with_tokens().all(|part| {
        matches!(
            part.kind(),
            SyntaxKind::TILDE | SyntaxKind::WHITESPACE | SyntaxKind::NEWLINE
        )
    });
    let start = line_start(source, at.start());
    let before = &source[..usize::from(start)];
    if !is_bare || !(before.is_empty() || before.ends_with('\n')) {
        return None;
    }
    // What the parser couldn't read is left out of the line.
    let (line, after) = source.split_at(at.end().into());
    let rest = if line.ends_with('\n') {
        ""
    } else {
        after.split_inclusive('\n').next().unwrap_or("")
    };
    rest.trim()
        .is_empty()
        .then(|| TextRange::new(start, at.end() + TextSize::of(rest)))
}

/// The line of the `#@public` or `#@private` that makes no difference to the
/// declaration whose name is at `name`. `None` if there are two, as the other one
/// would take effect.
fn redundant_visibility(root: &SyntaxNode, name: TextRange) -> Option<TextRange> {
    let declaration = root
        .covering_element(name)
        .ancestors()
        .find_map(Identifier::cast)?
        .syntax()
        .parent()?;
    let directives = match declaration.kind() {
        SyntaxKind::KNOT_HEADER => {
            let body = KnotDef::cast(declaration.parent()?)?.body()?;
            leading_body_directives(body.syntax())
        }
        SyntaxKind::STITCH_HEADER => {
            let body = StitchDef::cast(declaration.parent()?)?.body()?;
            leading_body_directives(body.syntax())
        }
        _ => directives_before(&declaration),
    };
    let mut visibility = directives
        .iter()
        .filter(|it| it.bare && matches!(it.name.as_str(), "private" | "public"));
    let (only, None) = (visibility.next()?, visibility.next()) else {
        return None;
    };
    // `@[public]` isn't a tag.
    Some(whole_line(&tag_line(root, only.range)?.0))
}

/// The line of a `#@was` that gives something the name it already has.
///
/// At the top of a file the same line can also be about something else: the module
/// and the first declaration both read it. `None` if one of them had another name.
fn stale_was(root: &SyntaxNode, at: TextRange) -> Option<TextRange> {
    let (line, was) = tag_line(root, at)?;
    if is_file_was_line(&line) {
        let declaration = attached_declaration(&line)
            .and_then(|it| it.children().find_map(Identifier::cast))
            .and_then(|it| it.name());
        let module = root
            .children()
            .filter_map(TagLine::cast)
            .find(is_file_module_line)
            .and_then(|line| sole_directive(&line)?.arg);
        let has_other_name = |name: &String| was.arg.as_ref() != Some(name);
        if declaration.iter().chain(&module).any(has_other_name) {
            return None;
        }
    }
    Some(whole_line(&line))
}

/// A `#@effects(…)` tag, without a comment after it, and the annotation that says
/// the same.
fn effects_tag(root: &SyntaxNode, at: TextRange) -> Option<(TextRange, String)> {
    let (line, directive) = tag_line(root, at)?;
    if directive.name != "effects" || directive.dynamic {
        return None;
    }
    let effects = parse_effects_clauses(directive.arg.as_deref()?, at).ok()?;
    let tag = line.tags()?.tags().next()?;
    let end = tag
        .contents()
        .filter(|part| part.kind() != SyntaxKind::WHITESPACE)
        .last()?
        .text_range()
        .end();
    let has_comment_inside = tag
        .syntax()
        .children_with_tokens()
        .any(|part| part.kind() == SyntaxKind::BLOCK_COMMENT && part.text_range().start() < end);
    (!has_comment_inside).then(|| (TextRange::new(at.start(), end), annotation(&effects)))
}

fn annotation(effects: &EffectsAssertion) -> String {
    let flags = [
        (effects.pure, "pure"),
        (effects.silent, "silent"),
        (effects.total, "total"),
    ];
    let clauses = [
        ("reads", &effects.reads),
        ("writes", &effects.writes),
        ("calls", &effects.calls),
    ];
    let flags = flags
        .iter()
        .filter(|(is_set, _)| *is_set)
        .map(|(_, name)| (*name).to_owned());
    let clauses = clauses
        .iter()
        .filter(|(_, names)| !names.is_empty())
        .map(|(name, names)| format!("{name}({})", names.join(", ")));
    let args: Vec<_> = flags.chain(clauses).collect();
    format!("@[effects({})]", args.join(", "))
}

/// The line that has only the directive at `at`.
fn tag_line(root: &SyntaxNode, at: TextRange) -> Option<(TagLine, ParsedDirective)> {
    let line = root
        .covering_element(at)
        .ancestors()
        .find_map(TagLine::cast)?;
    let directive = sole_directive(&line).filter(|directive| directive.range == at)?;
    Some((line, directive))
}

/// All of a line, with its indent, which isn't in the node.
fn whole_line(line: &TagLine) -> TextRange {
    let range = line.syntax().text_range();
    match line.syntax().prev_sibling_or_token() {
        Some(NodeOrToken::Token(token)) if token.kind() == SyntaxKind::WHITESPACE => {
            TextRange::new(token.text_range().start(), range.end())
        }
        _ => range,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annotation_has_flags_then_clauses() {
        let effects = EffectsAssertion {
            pure: false,
            silent: true,
            total: true,
            reads: vec!["gold".to_owned()],
            writes: vec!["mood".to_owned()],
            calls: vec!["Alarm".to_owned()],
            range: TextRange::default(),
        };
        assert_eq!(
            annotation(&effects),
            "@[effects(silent, total, reads(gold), writes(mood), calls(Alarm))]"
        );
    }
}
