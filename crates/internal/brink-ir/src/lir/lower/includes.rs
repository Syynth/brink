//! Puts the root content of `INCLUDE`d files where their `INCLUDE` stands
//! (#1564).
//!
//! Every file is lowered, stamped and normalized on its own, and its HIR says
//! where its `INCLUDE`s are ([`IncludeMark::Site`]). ink compiles an
//! included file's root content as a weave of its own, inside the including
//! file's, and three things follow from that:
//!
//! - The text plays in place.
//! - Choices the file ends with don't end the turn. What follows the
//!   `INCLUDE` plays first, and its choices join them.
//! - Such a choice, when it has no gather in its own file, goes on at the
//!   next gather after the `INCLUDE`.
//!
//! [`Block::continue_with`] does the last two, and a label in the file
//! goes on after the `INCLUDE` with it.
//!
//! Under a choice, the file's content belongs to the choice, but what follows
//! the `INCLUDE` doesn't. It plays before the choices are offered
//! ([`Linker::split_choices`]).
//!
//! None of this happens for a file with nothing outside its knots, except
//! that the `INCLUDE` still ends the line before it.

use brink_format::DefinitionId;

use crate::determinism::LookupMap;
use crate::hir::{self, Block, ChoiceSet, IncludeMark, IncludeSite, OpenChoices, Stmt};
use crate::{Diagnostic, DiagnosticCode, FileId};

/// The file each `INCLUDE` names, by the including file and the path as
/// written there.
pub type IncludeTargets = LookupMap<(FileId, String), FileId>;

/// The `INCLUDE`s whose file has text that ink never plays, because they
/// stand inside a knot or a block.
pub(super) fn lost_text(
    files: &[(FileId, &hir::HirFile)],
    targets: &IncludeTargets,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for (file, hir) in files {
        for site in hir.includes.iter().filter(|site| !site.plays_text) {
            let target = targets.get(&(*file, site.file_path.clone()));
            if target.is_some_and(|target| has_text(*target, files, targets, &mut Vec::new())) {
                diagnostics.push(Diagnostic {
                    file: *file,
                    range: site.ptr.text_range(),
                    message: format!(
                        "text of `{}` never plays, because this `INCLUDE` is inside a knot or \
                         block; move it above the first knot",
                        site.file_path
                    ),
                    code: DiagnosticCode::E198,
                });
            }
        }
    }
    diagnostics
}

/// Whether `file` has root content of its own, or includes a file that does.
fn has_text(
    file: FileId,
    files: &[(FileId, &hir::HirFile)],
    targets: &IncludeTargets,
    seen: &mut Vec<FileId>,
) -> bool {
    if seen.contains(&file) {
        return false;
    }
    seen.push(file);
    let Some((_, hir)) = files.iter().find(|(id, _)| *id == file) else {
        return false;
    };
    hir.root_content.stmts.iter().any(|stmt| match stmt {
        Stmt::Include(IncludeMark::Site { site, .. }) => targets
            .get(&(file, site.file_path.clone()))
            .is_some_and(|target| has_text(*target, files, targets, seen)),
        _ => true,
    })
}

/// The root content of `entry` with every included file's in place, and a
/// warning for every `INCLUDE` under a choice.
pub(super) fn link(
    entry: FileId,
    files: &[(FileId, &hir::HirFile)],
    targets: &IncludeTargets,
) -> (Block, Vec<Diagnostic>) {
    let mut linker = Linker {
        files,
        targets,
        open_files: Vec::new(),
        placed: Vec::new(),
        diagnostics: Vec::new(),
    };
    let content = linker.file_content(entry, END);
    (content, linker.diagnostics)
}

struct Linker<'a> {
    files: &'a [(FileId, &'a hir::HirFile)],
    targets: &'a IncludeTargets,
    /// The files being placed right now, outermost first. A file that
    /// includes itself is a compile error long before this; a second look
    /// only keeps this from recursing forever.
    open_files: Vec<FileId>,
    /// Every file placed so far, once for each time.
    placed: Vec<FileId>,
    diagnostics: Vec<Diagnostic>,
}

impl Linker<'_> {
    fn file_content(&mut self, file: FileId, next: Next) -> Block {
        let Some((_, hir)) = self.files.iter().find(|(id, _)| *id == file) else {
            return Block::default();
        };
        if self.open_files.contains(&file) {
            return Block::default();
        }
        let mut content = hir.root_content.clone();
        // ink plays a file twice when it's included twice. The second copy
        // needs container ids of its own.
        let copies = self.placed.iter().filter(|id| **id == file).count();
        hir::rederive_cloned_block(&mut content, copies as u64);
        self.placed.push(file);
        self.open_files.push(file);
        self.link_block(&mut content, file, next, 1);
        self.open_files.pop();
        content
    }

    /// The file that `site` names, if it has anything outside its knots.
    fn joining_file(&self, file: FileId, site: &IncludeSite) -> Option<FileId> {
        let target = *self.targets.get(&(file, site.file_path.clone()))?;
        self.files
            .iter()
            .any(|(id, hir)| *id == target && hir.joins_weave)
            .then_some(target)
    }

    /// Takes what follows an `INCLUDE` out of the choice it's under, as ink
    /// does. The choices up to that one become open ones, so it plays before
    /// they are offered.
    fn split_choices(&mut self, stmts: &mut Vec<Stmt>, file: FileId) {
        let mut at = 0;
        while at < stmts.len() {
            if let Stmt::ChoiceSet(set) = &mut stmts[at]
                && let Some((choice, include, site)) = self.include_in_choice(set, file)
            {
                self.diagnostics.push(under_choice(file, &site));
                let after = split_choice_set(set, choice, include);
                let rest = stmts.split_off(at + 1);
                stmts.extend(after);
                stmts.extend(rest);
            }
            at += 1;
        }
    }

    /// The first choice of `set` with an `INCLUDE` right under it, and where
    /// that is in its body.
    fn include_in_choice(
        &self,
        set: &ChoiceSet,
        file: FileId,
    ) -> Option<(usize, usize, IncludeSite)> {
        for (i, choice) in set.choices.iter().enumerate() {
            for (at, stmt) in choice.body.stmts.iter().enumerate() {
                if let Stmt::Include(IncludeMark::Site {
                    site,
                    under_choice: true,
                }) = stmt
                    && self.joining_file(file, site).is_some()
                {
                    return Some((i, at, site.clone()));
                }
            }
        }
        None
    }

    /// `next` is where loose ends of `block` itself go, and `depth` the depth
    /// of the weave points right in it.
    fn link_block(&mut self, block: &mut Block, file: FileId, next: Next, depth: u32) {
        let mut stmts = std::mem::take(&mut block.stmts);
        self.split_choices(&mut stmts, file);
        for stmt in &mut stmts {
            match stmt {
                Stmt::LabeledBlock(inner) => self.link_block(inner, file, next, depth),
                Stmt::ChoiceSet(set) => {
                    let gather = Next {
                        id: set.gather_id,
                        depth: set.depth,
                    };
                    for choice in &mut set.choices {
                        self.link_block(&mut choice.body, file, gather, set.depth + 1);
                    }
                    let next = match set.open {
                        Some(open) => Next {
                            id: open.loose_end.or(next.id),
                            ..next
                        },
                        None => next,
                    };
                    self.link_block(&mut set.continuation, file, next, set.depth);
                }
                _ => {}
            }
        }
        // From the back, so that what follows an `INCLUDE` is complete by the
        // time it's nested.
        while let Some(pos) = stmts
            .iter()
            .rposition(|s| matches!(s, Stmt::Include(IncludeMark::Site { .. })))
        {
            let rest = stmts.split_off(pos + 1);
            let Some(Stmt::Include(IncludeMark::Site { site, .. })) = stmts.pop() else {
                break;
            };
            let rest_is_empty = rest.is_empty();
            let next_gather = rest
                .iter()
                .find_map(|stmt| Next::of(stmt, depth))
                .unwrap_or(next);
            let Some(target) = self.joining_file(file, &site) else {
                // Only the end of the line is left of it.
                stmts.push(Stmt::EndOfLine);
                stmts.extend(rest);
                continue;
            };
            let mut content = self.file_content(target, next_gather);
            let open = |set: &ChoiceSet| OpenChoices {
                loose_end: next_gather.id,
                gather_goes_on: set.depth != next_gather.depth,
            };
            stmts.push(mark(
                target,
                next_gather.id.filter(|_| next_gather.depth != 1),
            ));
            // ink ends the line after an included file.
            let after = [mark(file, None), Stmt::EndOfLine].into_iter().chain(rest);
            if rest_is_empty {
                // Nothing goes on from a label in the file then.
                content.continue_with(Vec::new(), open);
                stmts.append(&mut content.stmts);
                stmts.extend(after);
            } else {
                content.continue_with(after.collect(), open);
                stmts.append(&mut content.stmts);
            }
        }
        block.stmts = stmts;
        block.recompute_tail();
    }
}

fn under_choice(file: FileId, site: &IncludeSite) -> Diagnostic {
    Diagnostic {
        file,
        range: site.ptr.text_range(),
        message: format!(
            "this `INCLUDE` is under a choice, so `{}` is only part of that choice, and what \
             follows plays before the choices are offered; put a gather (`-`) above it",
            site.file_path
        ),
        code: DiagnosticCode::E199,
    }
}

/// Leaves in `set` the choices up to `choice`, whose body then ends at the
/// statement `include`. The rest is returned: what followed in that body, then
/// the choices and the gather after it.
fn split_choice_set(set: &mut ChoiceSet, choice: usize, include: usize) -> Vec<Stmt> {
    let gather = OpenChoices {
        loose_end: set.gather_id,
        gather_goes_on: true,
    };
    // Tells apart the ids when a set is split more than once.
    let left = set.choices.len() as u64;
    let mut first = ChoiceSet {
        choices: std::mem::take(&mut set.choices),
        continuation: Block::default(),
        context: set.context,
        depth: set.depth,
        gather_id: set.gather_id.map(|id| hir::derive_id(id, "include", left)),
        open: Some(gather),
    };
    first.continuation.container_id = first.gather_id;
    set.choices = first.choices.split_off(choice + 1);
    let mut rest = Block::default();
    if let Some(choice) = first.choices.last_mut() {
        rest.stmts = choice.body.stmts.split_off(include + 1);
        choice.body.recompute_tail();
    }
    let set = std::mem::replace(set, first);
    rest.continue_with(vec![Stmt::ChoiceSet(Box::new(set))], |_| gather);
    rest.stmts
}

fn mark(file: FileId, loose_end: Option<DefinitionId>) -> Stmt {
    Stmt::Include(IncludeMark::File { file, loose_end })
}

/// A gather that loose ends go to. No `id` stands for the end of the story,
/// where ink has a gather too.
#[derive(Clone, Copy)]
struct Next {
    id: Option<DefinitionId>,
    depth: u32,
}

const END: Next = Next { id: None, depth: 1 };

impl Next {
    fn of(stmt: &Stmt, depth: u32) -> Option<Self> {
        let depth = match stmt {
            Stmt::ChoiceSet(set) => set.depth,
            _ => depth,
        };
        stmt.gather_id().map(|id| Self {
            id: Some(id),
            depth,
        })
    }
}
