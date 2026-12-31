//! A variable of a block, a loop or a lambda, used where it isn't visible, by
//! a name that means nothing else there (`E082`, `E158`).
//!
//! LIR lowering refuses such a use too, because the variable has no slot
//! there. But lowering doesn't run once analysis has found an error, and
//! strict types find one: the value has no type (`E065`). So the mistake
//! itself is reported here, and [`crate::strict`] leaves out what follows from
//! it (issue #3877).

use std::collections::{BTreeMap, BTreeSet};

use brink_format::DefinitionId;
use brink_ir::hir::visit::{self, HirVisitor};
use brink_ir::hir::{LambdaExpr, TempDecl};
use brink_ir::{
    Diagnostic, DiagnosticCode, FileId, HirFile, LocalSymbol, RefKind, ResolutionMap, Scope,
    SymbolManifest, UnresolvedRef,
};
use rowan::TextRange;

use crate::manifest::local_definition_id;

/// Every such use in `file`, with the variable's name, in source order.
fn uses<'m>(
    file: FileId,
    manifest: &'m SymbolManifest,
    resolutions: &ResolutionMap,
) -> Vec<(&'m str, &'m UnresolvedRef)> {
    let block_locals: BTreeMap<DefinitionId, &str> = manifest
        .locals
        .iter()
        .filter(|local| local.binding != 0)
        .map(|local| (local_definition_id(local), local.name.as_str()))
        .collect();
    if block_locals.is_empty() {
        return Vec::new();
    }
    let targets: BTreeMap<(u32, u32), DefinitionId> = resolutions
        .iter()
        .filter(|r| r.file == file && block_locals.contains_key(&r.target))
        .map(|r| (key(r.range), r.target))
        .collect();
    manifest
        .unresolved
        .iter()
        .filter(|uref| {
            uref.block_binding.is_none()
                && matches!(
                    uref.kind,
                    RefKind::Variable | RefKind::Function | RefKind::Divert
                )
        })
        .filter_map(|uref| {
            let name = block_locals.get(targets.get(&key(uref.range))?)?;
            Some((*name, uref))
        })
        .collect()
}

fn key(range: TextRange) -> (u32, u32) {
    (range.start().into(), range.end().into())
}

/// Where such uses are.
pub(crate) fn ranges(
    file: FileId,
    manifest: &SymbolManifest,
    resolutions: &ResolutionMap,
) -> Vec<TextRange> {
    uses(file, manifest, resolutions)
        .into_iter()
        .map(|(_, uref)| uref.range)
        .collect()
}

/// The knots and stitches of `file` that have such a use.
pub(crate) fn scopes(
    file: FileId,
    manifest: &SymbolManifest,
    resolutions: &ResolutionMap,
) -> BTreeSet<(Option<String>, Option<String>)> {
    uses(file, manifest, resolutions)
        .into_iter()
        .map(|(_, uref)| {
            let Scope { knot, stitch } = &uref.scope;
            (knot.clone(), stitch.clone())
        })
        .collect()
}

pub(crate) fn check(
    file: FileId,
    hir: &HirFile,
    manifest: &SymbolManifest,
    resolutions: &ResolutionMap,
) -> Vec<Diagnostic> {
    let uses = uses(file, manifest, resolutions);
    if uses.is_empty() {
        return Vec::new();
    }
    let mut places = Places::default();
    visit::visit_with_decl_initializers(hir, &mut places);

    let mut not_captured = BTreeSet::new();
    let mut out = Vec::new();
    for (name, uref) in uses {
        let declarations: Vec<TextRange> = manifest
            .locals
            .iter()
            .filter(|local| is_candidate(local, name, &uref.scope))
            .map(|local| local.range)
            .collect();
        let foreign = places
            .lambdas_around(uref.range)
            .find(|lambda| !declarations.iter().any(|d| lambda.contains_range(*d)));
        let (code, detail) = if let Some(lambda) = foreign {
            // One lambda, one report, however often it uses the name.
            if !not_captured.insert((key(lambda), name)) {
                continue;
            }
            (
                DiagnosticCode::E158,
                format!(
                    "`{name}` is a local the lambda cannot capture here — most likely its own \
                     `let` name, read before the `let` finishes binding (recursion is not \
                     supported)"
                ),
            )
        } else {
            (
                DiagnosticCode::E082,
                misplaced(name, uref.range, &declarations, &places),
            )
        };
        out.push(Diagnostic {
            file,
            range: uref.range,
            message: format!("{}: {detail}", code.title()),
            code,
        });
    }
    out
}

/// Whether `local` can be what a use of `name` in `scope` was meant to be.
fn is_candidate(local: &LocalSymbol, name: &str, scope: &Scope) -> bool {
    local.binding != 0
        && local.name == name
        && local.scope.knot == scope.knot
        && (local.scope.stitch.is_none() || local.scope.stitch == scope.stitch)
}

/// Why none of `declarations` is visible at `use_range`.
fn misplaced(
    name: &str,
    use_range: TextRange,
    declarations: &[TextRange],
    places: &Places,
) -> String {
    let in_other_lambda = |declaration: TextRange| {
        places
            .lambdas_around(declaration)
            .any(|lambda| !lambda.contains_range(use_range))
    };
    let (elsewhere, own): (Vec<TextRange>, Vec<TextRange>) =
        declarations.iter().partition(|d| in_other_lambda(**d));
    if own
        .iter()
        .any(|d| d.start() < use_range.start() && !places.in_initializer(*d, use_range))
    {
        format!(
            "`{name}` was declared in a block that has already closed — it is only visible for \
             the rest of its own block"
        )
    } else if own.is_empty() && !elsewhere.is_empty() {
        format!(
            "`{name}` is declared inside a lambda, so it is only visible in that lambda's own \
             body"
        )
    } else {
        format!(
            "`{name}` is used before its declaration — a block-scoped local is only visible from \
             its declaration to the end of its block"
        )
    }
}

/// Where a file's lambdas and `let`s are, outer ones first.
#[derive(Default)]
struct Places {
    lambdas: Vec<TextRange>,
    /// Each `let` or `temp`, by the range of its name.
    declarations: BTreeMap<(u32, u32), TextRange>,
}

impl Places {
    fn lambdas_around(&self, range: TextRange) -> impl Iterator<Item = TextRange> {
        self.lambdas
            .iter()
            .copied()
            .filter(move |lambda| lambda.contains_range(range))
    }

    /// Whether `range` is in the first value of the variable that `name`
    /// declares.
    fn in_initializer(&self, name: TextRange, range: TextRange) -> bool {
        self.declarations
            .get(&key(name))
            .is_some_and(|declaration| declaration.contains_range(range))
    }
}

impl HirVisitor for Places {
    fn visit_exprs(&self) -> bool {
        true
    }

    fn enter_temp_decl(&mut self, temp: &TempDecl) {
        self.declarations
            .insert(key(temp.name.range), temp.ptr.text_range());
    }

    fn enter_lambda(&mut self, lambda: &LambdaExpr) {
        self.lambdas.push(lambda.ptr.text_range());
    }
}
