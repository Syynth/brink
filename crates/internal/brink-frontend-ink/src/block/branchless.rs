//! `LowerBlock` impl for `ast::BranchlessCondBody`.

use brink_syntax::ast::{self, AstNode};
use rowan::TextRange;

use brink_ir::Block;

use super::super::backbone::BranchChild;
use super::super::backbone::classify_branch_child;
use super::super::choice::LowerChoice;
use super::super::content::{ContentAccumulator, HandleResult};
use super::super::context::{LowerScope, LowerSink, Lowered};
use super::LowerBlock;
use super::weave::WeaveBackend;

// ─── BranchlessCondBody ─────────────────────────────────────────────

impl LowerBlock for ast::BranchlessCondBody {
    #[expect(clippy::too_many_lines, reason = "one arm per BranchChild variant")]
    fn lower_block(&self, scope: &LowerScope, sink: &mut impl LowerSink) -> Lowered<Block> {
        let mut acc = ContentAccumulator::new(WeaveBackend::new(scope.layout), scope);
        let mut is_multiline = false;
        // Whitespace trivia after something on the same line: a `Spring`
        // before `<>` (issue #3507, see `content::helpers::push_glue`) and
        // text before a `{…}` or an escape (#3782). Indentation isn't kept.
        let mut ws_before: Option<(String, TextRange)> = None;
        let mut mid_line = false;
        // `text -> tunnel ->`: the line's break comes after the call. ink also
        // has one after a block or a jump, which brink has no use for.
        let mut line_goes_on = false;

        for child in self.syntax().children_with_tokens() {
            let classified = classify_branch_child(&child);
            // A comment is no part of the line: what is before it still counts.
            if matches!(classified, BranchChild::Trivia) {
                continue;
            }
            let ws_before_this = ws_before.take();
            let ws_is_text = match &classified {
                BranchChild::InlineLogic(_)
                | BranchChild::Escape(_)
                | BranchChild::DivertNode(_) => true,
                // Between a value and a divert, also with tags there.
                BranchChild::TagLine(tl) => tl.divert().is_some(),
                _ => false,
            };
            if ws_is_text && let Some((ws, range)) = &ws_before_this {
                acc.push_text(ws.clone(), *range);
            }
            let was_mid_line = std::mem::replace(
                &mut mid_line,
                matches!(
                    classified,
                    BranchChild::InlineLogic(_)
                        | BranchChild::Text(_)
                        | BranchChild::Glue
                        | BranchChild::Escape(_)
                ),
            );
            match classified {
                BranchChild::ContentLine(cl) => {
                    acc.handle(&cl, scope, sink);
                }
                BranchChild::LogicLine(ll) => {
                    acc.handle(&ll, scope, sink);
                }
                BranchChild::TagLine(tl) => {
                    acc.keep_space_before_tags(tl.syntax());
                    acc.handle(&tl, scope, sink);
                }
                BranchChild::AnnotationLine(al) => {
                    // NS-A2: never a recognized placement in branch context.
                    super::super::directive::handle_annotation_line(&al, sink);
                }
                BranchChild::DivertNode(dn) => {
                    let has_text = acc.has_buffered_parts();
                    acc.handle(&dn, scope, sink);
                    line_goes_on =
                        has_text && (scope.layout.is_ink() || acc.last_returns_to_line());
                }
                BranchChild::InlineLogic(il) => {
                    let range = il.syntax().text_range();
                    match acc.handle(&il, scope, sink) {
                        HandleResult::Block => line_goes_on = scope.layout.is_ink(),
                        HandleResult::Inline => acc.note_range(range),
                    }
                }
                BranchChild::Text(t) => {
                    let range = child.text_range();
                    acc.push_text(t, range);
                }
                BranchChild::Glue => {
                    acc.push_glue_after(child.text_range(), ws_before_this.is_some());
                }
                BranchChild::Escape(t) => {
                    let range = child.text_range();
                    acc.push_escape(&t, range);
                }
                BranchChild::Choice(c) => {
                    acc.flush();
                    let depth = c.bullets().map_or(1, |b| b.depth());
                    if let Ok(choice) = c.lower_choice(scope, sink) {
                        acc.backend_mut().push_choice(choice, depth);
                    }
                }
                BranchChild::Whitespace(ws) => {
                    if was_mid_line {
                        ws_before = Some((ws, child.text_range()));
                        mid_line = true;
                    }
                }
                BranchChild::Trivia => {}
                BranchChild::Stop => break,

                BranchChild::Newline => {
                    let goes_on = std::mem::take(&mut line_goes_on);
                    let was_multiline = is_multiline;
                    is_multiline = true;
                    if acc.has_buffered_parts() {
                        let ends_glue = acc.ends_with_glue() && !scope.layout.is_ink();
                        acc.flush();
                        if !ends_glue {
                            acc.push_eol();
                        }
                    } else if acc.last_was_content() || goes_on || !was_multiline {
                        acc.push_eol();
                    }
                }
            }
        }

        acc.flush();
        if is_multiline && (acc.last_was_content() || line_goes_on) {
            acc.push_eol();
        }
        Ok(acc.finish())
    }
}
