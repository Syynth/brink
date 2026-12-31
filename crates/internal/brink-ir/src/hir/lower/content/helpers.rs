use brink_syntax::ast::{self, AstNode};

use crate::provenance::NodeClass;
use crate::{Content, ContentPart, DiagnosticCode, KindToken, Provenance, Stmt, Tag};

use super::super::conditional::{lower_inline_logic_into_parts, lower_multiline_block_from_inline};
use super::super::context::{LowerScope, LowerSink};
use super::super::directive::parse_directive_tag;
use super::super::helpers::content_ends_with_glue;

/// Lower the inline content children of a syntax node (`TEXT`, `GLUE`, `ESCAPE`,
/// `INLINE_LOGIC`) into a `Vec` of `ContentPart`s.
pub fn lower_content_node_children(
    node: &brink_syntax::SyntaxNode,
    scope: &LowerScope,
    sink: &mut impl LowerSink,
) -> Vec<ContentPart> {
    lower_content_elements(node.children_with_tokens(), scope, sink)
}

/// Take off the spaces and tabs at the end of a line whose last statement is
/// `last`. ink does this when it compiles the line, so they are gone even
/// where the line break is too: `one ` and then `<>two` is `onetwo` (#3839).
/// Tags come after the text, so the space before one stays.
pub fn trim_line_end(last: &mut Stmt) {
    let Stmt::Content(content) = last else { return };
    if !content.tags.is_empty() {
        return;
    }
    while let Some(ContentPart::Text(text)) = content.parts.last_mut() {
        text.truncate(text.trim_end_matches([' ', '\t']).len());
        if !text.is_empty() {
            break;
        }
        content.parts.pop();
    }
}

/// Lower a line's content as the statements it makes. Usually that is one
/// `Content`, holding `ptr`. A multi-line `{…}` is a block of its own, so a
/// line with one is split around it (issue #3781):
///
/// ```ink
/// I have {n > 1:
///   many coins
/// }, she said.
/// ```
///
/// `tags` go on the content after the last block, where ink puts them. The
/// result is empty only for a line with no content and no tags.
pub fn lower_line_content(
    node: Option<&brink_syntax::SyntaxNode>,
    tags: Vec<Tag>,
    ptr: Option<Provenance>,
    scope: &LowerScope,
    sink: &mut impl LowerSink,
) -> Vec<Stmt> {
    let mut stmts = Vec::new();
    let mut run: Vec<brink_syntax::SyntaxElement> = Vec::new();
    for child in node
        .into_iter()
        .flat_map(brink_syntax::SyntaxNode::children_with_tokens)
    {
        let block = child
            .as_node()
            .and_then(|n| ast::InlineLogic::cast(n.clone()))
            .and_then(|inline| lower_multiline_block_from_inline(&inline, scope, sink));
        if let Some(block) = block {
            let mut before = lower_run(std::mem::take(&mut run), Vec::new(), scope, sink);
            // `I <> {x:`: as text, the space would end the glue, which has
            // the block's own line break to join.
            if let Some(Stmt::Content(content)) = &mut before
                && let [.., ContentPart::Glue, last @ ContentPart::Text(_)] =
                    content.parts.as_mut_slice()
                && matches!(last, ContentPart::Text(t) if t.trim().is_empty())
            {
                *last = ContentPart::Spring;
            }
            stmts.extend(before);
            stmts.push(block);
        } else {
            run.push(child);
        }
    }
    let whole_line = stmts.is_empty();
    let mut last = lower_run(run, tags, scope, sink);
    if whole_line && let Some(Stmt::Content(content)) = &mut last {
        content.ptr = ptr;
    }
    stmts.extend(last);
    stmts
}

/// The part of a split line between two blocks, or nothing if it is empty.
fn lower_run(
    run: Vec<brink_syntax::SyntaxElement>,
    tags: Vec<Tag>,
    scope: &LowerScope,
    sink: &mut impl LowerSink,
) -> Option<Stmt> {
    let range = run
        .iter()
        .filter_map(|child| child.as_node().map(brink_syntax::SyntaxNode::text_range))
        .reduce(rowan::TextRange::cover);
    let parts = lower_content_elements(run, scope, sink);
    if parts.is_empty() && tags.is_empty() {
        return None;
    }
    Some(Stmt::Content(Content {
        // No node spans just this run: see `ContentAccumulator::flush`.
        ptr: range.map(|range| {
            Provenance::new(
                scope.file_id,
                range,
                KindToken::synthetic(NodeClass::Content),
            )
        }),
        parts,
        tags,
    }))
}

/// Between text and a divert right after it, ink has a space: `a-> k` shows
/// `a K.` (#3812). It's a spring of its own, so the text's entry for
/// translators stays as written. Tags would come between the two.
pub fn spring_before_divert(parts: &[ContentPart], tags: &[Tag]) -> Option<Stmt> {
    let ends_in_text = matches!(
        parts.last(),
        Some(ContentPart::Text(text)) if !text.ends_with(char::is_whitespace)
    );
    (ends_in_text && tags.is_empty()).then(spring)
}

/// ink counts a space between `<>` and a tag: `x<> # t` and then `a` show
/// `x a` (#3793).
///
/// `tags` is the node of the tag or tags after `parts`, in either language.
/// The space can be inside it or in front of it, so this looks back from the
/// `#`.
pub fn keep_space_before_tags<L: rowan::Language>(
    parts: &mut Vec<ContentPart>,
    tags: Option<&rowan::SyntaxNode<L>>,
) {
    let has_space = match parts.as_slice() {
        [.., ContentPart::Text(text), ContentPart::Glue] => text.ends_with(char::is_whitespace),
        [.., ContentPart::Spring, ContentPart::Glue] => true,
        [.., ContentPart::Glue] => false,
        _ => return,
    };
    let hash = tags
        .into_iter()
        .flat_map(rowan::SyntaxNode::descendants_with_tokens)
        .filter_map(rowan::NodeOrToken::into_token)
        .find(|token| token.text() == "#");
    let is_space = |token: &rowan::SyntaxToken<L>| token.text().trim().is_empty();
    let written = std::iter::successors(hash, rowan::SyntaxToken::prev_token)
        .skip(1)
        .take_while(|token| is_space(token) || token.text().starts_with("/*"))
        .any(|token| is_space(&token));
    if written && !has_space {
        parts.push(ContentPart::Spring);
    }
}

/// A space that shows only between two pieces of text, as its own statement.
pub fn spring() -> Stmt {
    Stmt::Content(Content {
        ptr: None,
        parts: vec![ContentPart::Spring],
        tags: Vec::new(),
    })
}

/// Whether a line needs a line break after its content and the diverts that
/// end it. A line of only tags needs none, as in ink: its tags go to the next
/// text (#3534, #3794). The break is never reached after `-> k`. A tunnel call
/// or a thread comes back to it (#3800), and ink leaves it out only when the
/// line has nothing before the call.
pub fn line_needs_eol(content: &[Stmt], diverts: &[Stmt]) -> bool {
    let only_tags = matches!(content, [Stmt::Content(c)] if c.parts.is_empty());
    if only_tags {
        return false;
    }
    if crate::lir::as_ink_writes_it() {
        return !content.is_empty();
    }
    match diverts.last() {
        None => match content.last() {
            Some(Stmt::Content(c)) => !content_ends_with_glue(&c.parts),
            last => last.is_some(),
        },
        Some(divert) => divert.returns_to_line() && !content.is_empty(),
    }
}

fn lower_content_elements(
    children: impl IntoIterator<Item = brink_syntax::SyntaxElement>,
    scope: &LowerScope,
    sink: &mut impl LowerSink,
) -> Vec<ContentPart> {
    use brink_syntax::SyntaxKind;

    let mut parts = Vec::new();
    let mut ws_before = false;
    // Whether the last node child was TEXT. Two TEXT nodes are adjacent
    // only when trivia between them was elided — a mid-line comment
    // (`Choice /* c */ text.`). That is one run of text to ink, which keeps
    // the whitespace on both sides of the comment verbatim in choice text;
    // as two parts, each part's edge whitespace became a spring and the
    // two collapsed to one space (#2975).
    let mut after_text = false;
    for child in children {
        let rowan::NodeOrToken::Node(child_node) = child else {
            // A comment is no part of the line: a space before it still counts.
            ws_before |= child.kind() == SyntaxKind::WHITESPACE;
            continue;
        };
        let ws_before_this = std::mem::take(&mut ws_before);
        let continues_text =
            std::mem::replace(&mut after_text, child_node.kind() == SyntaxKind::TEXT);
        match child_node.kind() {
            SyntaxKind::TEXT => {
                let text = child_node.text().to_string();
                if continues_text && let Some(ContentPart::Text(prev)) = parts.last_mut() {
                    prev.push_str(&text);
                } else if !text.is_empty() {
                    parts.push(ContentPart::Text(text));
                }
            }
            SyntaxKind::GLUE_NODE => push_glue(&mut parts, ws_before_this),
            SyntaxKind::ESCAPE => {
                let text = child_node.text().to_string();
                if text.len() > 1 {
                    parts.push(ContentPart::Text(text[1..].to_string()));
                }
            }
            SyntaxKind::INLINE_LOGIC => {
                if let Some(inline) = ast::InlineLogic::cast(child_node) {
                    lower_inline_logic_into_parts(&inline, &mut parts, scope, sink);
                }
            }
            // DIVERT_NODE/TAGS are handled elsewhere; ERROR nodes appear on
            // malformed input (already diagnosed by the parser) — skip rather
            // than panic.
            SyntaxKind::DIVERT_NODE | SyntaxKind::TAGS | SyntaxKind::ERROR => {}
            other => {
                debug_assert!(
                    other.is_token(),
                    "unexpected node SyntaxKind in lower_content_node_children: {other:?}"
                );
            }
        }
    }
    parts
}

/// Push a `Glue` part, preceded by a `Spring` when whitespace separated it
/// from an inline construct (issue #3507).
///
/// `{0} <>` then `world` prints `0 world` in ink and printed `0world` in
/// brink. The lexer folds a space that follows TEXT into the TEXT token
/// (`hello <>` always kept its space), but after an inline construct's `}`
/// the space is a WHITESPACE trivia token the parser skips before
/// `GLUE_NODE`, and content lowering only ever looked at node children — so
/// nothing downstream saw it. ink keeps exactly one space there: its runtime
/// collapses the run and trims it at end of output. `ContentPart::Spring` is
/// that conditional space (`OutputBuffer` emits it once, never doubled,
/// never trailing), the same marker `choice::replace_trailing_ws_with_spring`
/// mints for a choice's start text — and not a `Text(" ")`, which would leak
/// whitespace-only text into line recognition and the line tables.
///
/// An escaped character needs it as well: `a \# <>` then `b` is `a # b`
/// (#3835). After TEXT the space is already in the text, and after another
/// `Glue` there is nothing to separate.
pub(super) fn push_glue(parts: &mut Vec<ContentPart>, ws_before_glue: bool) {
    let ends_in_word = matches!(
        parts.last(),
        Some(ContentPart::Text(text)) if !text.ends_with(char::is_whitespace)
    );
    if ws_before_glue && (ends_in_word || is_inline_construct(parts.last())) {
        parts.push(ContentPart::Spring);
    }
    parts.push(ContentPart::Glue);
}

/// An interpolation, inline conditional/sequence, or markup span — a part
/// whose rendered text is not known at lowering time, so the whitespace
/// after it cannot be folded into text and needs a `Spring` (issue #3507).
pub(super) fn is_inline_construct(part: Option<&ContentPart>) -> bool {
    matches!(
        part,
        Some(
            ContentPart::Interpolation(_)
                | ContentPart::InlineConditional(_)
                | ContentPart::InlineSequence(_)
                | ContentPart::Span(_)
        )
    )
}

/// Lower optional tags into a `Vec<Tag>`.
///
/// Directive tags (`#@…`) are never valid in inline/attached tag
/// positions — they diagnose `E045` and are dropped, preserving the
/// erasure guarantee (a directive never reaches runtime tag output).
pub fn lower_tags(
    tags: Option<ast::Tags>,
    scope: &LowerScope,
    sink: &mut impl LowerSink,
) -> Vec<Tag> {
    tags.map_or_else(Vec::new, |t| {
        t.tags()
            .filter_map(|tag| {
                if let Some(d) = parse_directive_tag(&tag) {
                    sink.diagnose(d.range, DiagnosticCode::E045);
                    None
                } else {
                    Some(lower_tag(&tag, scope, sink))
                }
            })
            .collect()
    })
}

pub(super) fn lower_tag(tag: &ast::Tag, scope: &LowerScope, sink: &mut impl LowerSink) -> Tag {
    let mut parts = Vec::new();
    let mut text_buf = String::new();

    for child in tag.contents() {
        match child {
            rowan::NodeOrToken::Token(tok) => text_buf.push_str(tok.text()),
            rowan::NodeOrToken::Node(node) => {
                if node.kind() == brink_syntax::SyntaxKind::ESCAPE {
                    text_buf.push_str(&node.text().to_string()[1..]);
                } else if node.kind() == brink_syntax::SyntaxKind::INLINE_LOGIC {
                    if !text_buf.is_empty() {
                        parts.push(ContentPart::Text(std::mem::take(&mut text_buf)));
                    }
                    if let Some(inline) = ast::InlineLogic::cast(node) {
                        lower_inline_logic_into_parts(&inline, &mut parts, scope, sink);
                    }
                }
            }
        }
    }
    // ink takes the space off a tag only at the end of the line.
    let mid_line = crate::lir::as_ink_writes_it()
        && std::iter::successors(tag.syntax().last_token(), rowan::SyntaxToken::next_token)
            .skip(1)
            .find(|t| !t.text().trim_matches([' ', '\t']).is_empty())
            .is_some_and(|t| !t.text().starts_with(['\n', '\r']));
    let remaining = if mid_line {
        text_buf
    } else {
        text_buf.trim_end().to_string()
    };
    if !remaining.is_empty() {
        parts.push(ContentPart::Text(remaining));
    }
    if let Some(ContentPart::Text(t)) = parts.first_mut() {
        *t = t.trim_start().to_string();
        if t.is_empty() {
            parts.remove(0);
        }
    }

    Tag {
        parts,
        ptr: scope.prov(NodeClass::Tag, tag.syntax()),
    }
}
