//! Bodies and declarations in `.ink`.

use brink_ir::source_tools::{Body, Cut, body_around};
use brink_syntax::{SyntaxKind, SyntaxNode};
use rowan::{GreenNode, TextRange};

fn blank(kind: SyntaxKind) -> bool {
    kind.is_trivia() || kind == SyntaxKind::NEWLINE
}

fn is_body(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::SOURCE_FILE
            | SyntaxKind::KNOT_BODY
            | SyntaxKind::STITCH_BODY
            | SyntaxKind::MULTILINE_BRANCH_BODY
    )
}

pub(crate) fn body_at(tree: &GreenNode, lines: TextRange) -> Result<Body, Cut> {
    let root = SyntaxNode::new_root(tree.clone());
    let has_header = root
        .descendants()
        .filter(|node| {
            matches!(
                node.kind(),
                SyntaxKind::KNOT_HEADER | SyntaxKind::STITCH_HEADER
            )
        })
        .filter_map(|header| header.text_range().intersect(lines))
        .any(|both| !both.is_empty());
    if has_header {
        return Err(Cut::Header);
    }
    let node = body_around(&root, lines, blank, is_body).ok_or(Cut::Block)?;
    if separates_choices(&node, lines) {
        return Err(Cut::Choices);
    }
    Ok(Body::Prose)
}

/// A choice or a gather that the lines after it can still belong to.
struct Open {
    depth: usize,
    /// Is in the lines that are taken out.
    inside: bool,
    is_choice: bool,
}

/// Whether `lines` has only some of the choices that are offered together, or a
/// choice without what is under it or the gather that the story goes on to after
/// it, or the other way round.
fn separates_choices(body: &SyntaxNode, lines: TextRange) -> bool {
    let mut open: Vec<Open> = Vec::new();
    for node in body.children() {
        let inside = lines.contains(node.text_range().start());
        let is_choice = node.kind() == SyntaxKind::CHOICE;
        let depth = match node.kind() {
            SyntaxKind::CHOICE => depth(&node, SyntaxKind::CHOICE_BULLETS),
            SyntaxKind::GATHER => depth(&node, SyntaxKind::GATHER_DASHES),
            _ => {
                // Lines under the last choice.
                let last = open.last();
                if !inside && last.is_some_and(|last| last.is_choice && last.inside) {
                    return true;
                }
                continue;
            }
        };
        let splits = |other: &Open| other.inside != inside;
        let beside = open.iter().rposition(|other| other.depth <= depth);
        if is_choice {
            let beside = beside.and_then(|at| open.get(at));
            if beside.is_some_and(|it| it.is_choice && it.depth == depth && splits(it)) {
                return true;
            }
        } else if open
            .iter()
            .any(|it| it.is_choice && it.depth >= depth && splits(it))
        {
            return true;
        }
        // Choices that aren't under another choice don't stop the story: it goes
        // on to here, and offers them together with what comes next.
        let deeper = beside.map_or(0, |at| at + 1);
        let under_choice = deeper > 0 && open.get(deeper - 1).is_some_and(|it| it.is_choice);
        if !under_choice && open.iter().skip(deeper).any(splits) {
            return true;
        }
        if !is_choice {
            open.retain(|it| it.depth < depth);
        }
        open.push(Open {
            depth,
            inside,
            is_choice,
        });
    }
    false
}

/// How many bullets or dashes `node` starts with.
fn depth(node: &SyntaxNode, marks: SyntaxKind) -> usize {
    node.children()
        .find(|child| child.kind() == marks)
        .map_or(0, |marks| {
            marks
                .children_with_tokens()
                .filter(|mark| {
                    matches!(
                        mark.kind(),
                        SyntaxKind::STAR | SyntaxKind::PLUS | SyntaxKind::MINUS
                    )
                })
                .count()
        })
}
