use crate::hir;
use crate::hir::visit::{ContentContext, HirVisitor, walk_block, walk_content_part};

use super::context::TempMap;

/// Allocate temp slots for a scope (knot/function).
///
/// Params occupy slots `0..n-1` (knot params first, then each stitch's
/// params in order), then temp declarations are assigned sequentially.
#[expect(
    clippy::cast_possible_truncation,
    reason = "ink functions won't have >u16::MAX params/temps"
)]
pub fn alloc_temps(
    params: &[hir::Param],
    stitches: &[hir::Stitch],
    blocks: &[&hir::Block],
) -> TempMap {
    let mut map = TempMap::new();

    // Knot params first
    for (i, param) in params.iter().enumerate() {
        map.insert(param.name.text.clone(), i as u16);
    }

    let mut next_slot = params.len() as u16;

    // Stitch params get sequential slots after knot params
    for stitch in stitches {
        for param in &stitch.params {
            if map.get(&param.name.text).is_none() {
                map.insert(param.name.text.clone(), next_slot);
                next_slot += 1;
            }
        }
    }

    let mut collect = Collect {
        map: &mut map,
        next_slot,
        lambdas: 0,
    };
    for block in blocks {
        walk_block(block, &mut collect);
    }

    map
}

/// The names a file's root content declares with `~ temp`. A story's files play
/// their root content in one frame, so these are visible in the others' (#3838).
pub fn root_temp_names(root_content: &hir::Block) -> std::collections::BTreeSet<String> {
    alloc_temps(&[], &[], &[root_content]).into_names()
}

/// Finds each `~ temp` of a knot, also in a `{…}` that is in a choice's text, a
/// string or a tag. What a `~ { … }` declares isn't among them: that gets its
/// slot where it's lowered, and so does what a lambda declares.
struct Collect<'a> {
    map: &'a mut TempMap,
    next_slot: u16,
    lambdas: usize,
}

impl HirVisitor for Collect<'_> {
    fn visit_exprs(&self) -> bool {
        true
    }

    fn enter_stmt(&mut self, stmt: &hir::Stmt) {
        if let hir::Stmt::TempDecl(decl) = stmt
            && self.lambdas == 0
            && self.map.get(&decl.name.text).is_none()
        {
            self.map.insert(decl.name.text.clone(), self.next_slot);
            self.next_slot += 1;
        }
    }

    // The walk itself leaves out tags.
    fn enter_content(&mut self, content: &hir::Content, ctx: ContentContext) {
        for part in content.tags.iter().flat_map(|tag| &tag.parts) {
            walk_content_part(part, ctx, self);
        }
    }

    fn enter_choice(&mut self, choice: &hir::Choice) {
        for part in choice.tags.iter().flat_map(|tag| &tag.parts) {
            walk_content_part(part, ContentContext::ChoiceStart, self);
        }
    }

    fn enter_lambda(&mut self, _: &hir::LambdaExpr) {
        self.lambdas += 1;
    }

    fn exit_lambda(&mut self, _: &hir::LambdaExpr) {
        self.lambdas -= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::*;
    use rowan::TextRange;

    fn dummy_name(s: &str) -> Name {
        Name {
            text: s.to_string(),
            range: TextRange::default(),
        }
    }

    #[test]
    fn params_occupy_first_slots() {
        let params = vec![
            Param {
                name: dummy_name("a"),
                is_ref: false,
                is_divert: false,
                annotation: None,
            },
            Param {
                name: dummy_name("b"),
                is_ref: false,
                is_divert: false,
                annotation: None,
            },
        ];
        let empty_block = Block::default();
        let map = alloc_temps(&params, &[], &[&empty_block]);
        assert_eq!(map.get("a"), Some(0));
        assert_eq!(map.get("b"), Some(1));
        assert_eq!(map.total_slots(), 2);
    }
}
