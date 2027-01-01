//! FS-2 `await`-condition **purity gate** (docs/flow-suspension-spec.md
//! §3/§5, issue #928), built on the effects machinery (#859).
//!
//! An `await <cond>` / `while await <cond>` condition is captured as a
//! compiler-synthesized *pure* function (spec §5): the runtime re-evaluates it
//! to decide whether to wake, so it must be **read-only**. Reads are the wake
//! map's dependency set and are fine; a transitive **write** to a global cell,
//! or an effectful host **call**, makes re-evaluation itself observable, which
//! the wake contract forbids — that is the sole thing this pass rejects
//! (`E105`).
//!
//! The condition's effect is computed from the whole-project effect-row table
//! ([`crate::infer::effects_project`], already transitively closed): every
//! call in the condition is resolved through the same [`ResolutionMap`] every
//! other reference uses, and its callee's row is consulted. A call to a
//! pure knot/stitch contributes an empty row (fine); a call to one that writes
//! a global or performs an effectful call carries that through; a direct
//! `EXTERNAL` call is itself a call-atom (not read-only). An **unresolved**
//! single-segment callee — the stdlib-intrinsic shadow-fallback shape — is
//! judged against the one shared intrinsic effect table
//! ([`crate::infer::intrinsic_effects`], issue #1128): a draw-bearing
//! (`await chance(0.5)`) or fault-bearing (`await pop(a)`) intrinsic
//! directly in the condition is rejected exactly like a callee whose row
//! carries those atoms. A method call (`await xs.pop() == some(1)`) is judged
//! as the free call that `ufcs` says it stands for (#3896). Passing something
//! as a `ref` argument counts as a write, as it does in a row. So does calling
//! a function value, from a variable or a field: nothing says what it does.
//! A bare fn-value *reference* used as a dynamic
//! condition (`await some_fn_value`, no call syntax) contributes no call
//! atom and is read-only by construction — spec §3 lists it as a valid
//! form, so it is never flagged.
//!
//! Brink-only, same posture as the other effect passes: under strict-ink the
//! whole `await` is already rejected (`E051`), so critiquing its condition
//! would be noise.

use std::collections::BTreeMap;

use brink_format::DefinitionId;
use brink_ir::lir::{UfcsLookup, UfcsVerdict};
use brink_ir::{
    Block, BlockStmt, Diagnostic, DiagnosticCode, Expr, FileId, HirFile, Path, ResolutionMap, Stmt,
    SymbolIndex, SymbolKind,
};
use rowan::TextRange;

use crate::infer::EffectRow;

/// Check every `await` condition in `hir` against the whole-project effect
/// rows `rows` (docs/flow-suspension-spec.md §3/§5). Returns an `E105` for
/// each condition that is not effect-free (read-only).
#[must_use]
pub fn check(
    file: FileId,
    hir: &HirFile,
    index: &SymbolIndex,
    resolutions: &ResolutionMap,
    methods: &UfcsLookup,
    rows: &BTreeMap<DefinitionId, EffectRow>,
) -> Vec<Diagnostic> {
    let ctx = Ctx {
        index,
        rows,
        callees: Callees::new(file, resolutions, methods),
    };
    let mut sites: Vec<AwaitSite<'_>> = Vec::new();
    for knot in &hir.knots {
        collect_block(&knot.body, &mut sites);
        for stitch in &knot.stitches {
            collect_block(&stitch.body, &mut sites);
        }
    }

    let mut out = Vec::new();
    for site in sites {
        if ctx.condition_is_effectful(site.condition) {
            out.push(Diagnostic {
                file,
                range: site.range,
                message: format!(
                    "{}: an `await` suspension point re-evaluates its condition to decide when \
                     to wake, so the condition must be read-only (docs/flow-suspension-spec.md \
                     §5)",
                    DiagnosticCode::E105.title(),
                ),
                code: DiagnosticCode::E105,
            });
        }
    }
    out
}

/// Cheap structural scan: does any knot/stitch body in `hir` contain an
/// `await` suspension point? The laziness gate for the whole-project purity
/// pass — an await-free project never triggers effect inference for this
/// pass, mirroring the `#@effects` exceedance pass's own laziness gate.
#[must_use]
pub fn hir_has_await(hir: &HirFile) -> bool {
    let mut sites = Vec::new();
    for knot in &hir.knots {
        collect_block(&knot.body, &mut sites);
        for stitch in &knot.stitches {
            collect_block(&stitch.body, &mut sites);
        }
        if !sites.is_empty() {
            return true;
        }
    }
    !sites.is_empty()
}

/// Every [`DefinitionId`] called (directly) from any `await` condition in
/// `hir`, resolved through `resolutions`. The salsa path
/// (`brink-db`'s `await_purity_diagnostics_query`) uses this to fetch exactly
/// those defs' memoized per-def effect rows — the incremental analogue of the
/// monolithic path handing [`check`] the whole-project [`crate::infer::effects_project`]
/// table. A callee that resolves to a non-inferable symbol (an `EXTERNAL`, a
/// VAR fn-value) simply has no per-def row; [`check`] handles it via the same
/// resolution it does here, so the two paths agree.
#[must_use]
pub fn condition_callees(
    file: FileId,
    hir: &HirFile,
    resolutions: &ResolutionMap,
    methods: &UfcsLookup,
) -> std::collections::BTreeSet<DefinitionId> {
    let callees = Callees::new(file, resolutions, methods);
    let mut sites: Vec<AwaitSite<'_>> = Vec::new();
    for knot in &hir.knots {
        collect_block(&knot.body, &mut sites);
        for stitch in &knot.stitches {
            collect_block(&stitch.body, &mut sites);
        }
    }

    let mut out = std::collections::BTreeSet::new();
    for site in sites {
        for_each_call(site.condition, &mut |path, _| {
            if let Some(Callee::Def { def, .. }) = callees.of(path) {
                out.insert(def);
            }
        });
    }
    out
}

/// Call `f` for every call that evaluating `expr` makes, with its arguments.
fn for_each_call(expr: &Expr, f: &mut dyn FnMut(&Path, &[Expr])) {
    match expr {
        Expr::Call(path, args) => {
            f(path, args);
            for a in args {
                for_each_call(a, f);
            }
        }
        Expr::Prefix(_, inner) | Expr::Postfix(inner, _) => for_each_call(inner, f),
        Expr::Infix(ie) => {
            for_each_call(&ie.lhs, f);
            for_each_call(&ie.rhs, f);
        }
        Expr::Index(idx) => {
            for_each_call(&idx.base, f);
            for_each_call(&idx.index, f);
        }
        Expr::FieldAccess(fa) => for_each_call(&fa.base, f),
        Expr::Range(r) => {
            for_each_call(&r.start, f);
            for_each_call(&r.end, f);
        }
        Expr::ArrayLiteral(a) => {
            for e in &a.elements {
                for_each_call(e, f);
            }
        }
        Expr::MapLiteral(m) => {
            for (k, v) in &m.entries {
                for_each_call(k, f);
                for_each_call(v, f);
            }
        }
        // A struct-construction condition (`await Flag#{on: f()}`) evaluates
        // each field initializer, so a call nested in one is a real call atom
        // of the condition and must be recursed into (PR #935 review). The
        // `Name` keys are not expressions.
        Expr::StructLiteral(sl) => {
            for (_, v) in &sl.fields {
                for_each_call(v, f);
            }
        }
        // A bare `Path`, including a fn-value reference used as a dynamic
        // condition, is read-only by construction (spec §3). Neither fn-value
        // shape is recursed: a `FnLiteral`'s target and a lambda's body (issue
        // #1685) are not invoked during condition re-evaluation, only the
        // surrounding expression is. `Fragment` (issue #1839) is never a
        // syntactic part of an `await` condition either — block capture only
        // ever appears inside a `Stmt::Content` a claim/dispatch rewrite
        // produces.
        Expr::Int(_)
        | Expr::Float(_)
        | Expr::Bool(_)
        | Expr::String(_)
        | Expr::Null
        | Expr::Path(_)
        | Expr::DivertTarget(_)
        | Expr::ListLiteral(_)
        | Expr::FnLiteral(_)
        | Expr::Lambda(_)
        | Expr::RefArg(_)
        | Expr::Fragment(_) => {}
    }
}

/// What a call in a condition calls.
enum Callee<'a> {
    /// A definition. `receiver` is 1 for a method call, whose receiver is the
    /// definition's first argument, and 0 otherwise.
    Def { def: DefinitionId, receiver: usize },
    /// A built-in function, with `receiver` as above.
    BuiltIn { name: &'a str, receiver: usize },
    /// The function that a struct's field holds.
    Field,
}

/// What each call in one file calls.
struct Callees<'a> {
    file: FileId,
    by_range: BTreeMap<(u32, u32), DefinitionId>,
    methods: &'a UfcsLookup,
}

impl<'a> Callees<'a> {
    fn new(file: FileId, resolutions: &ResolutionMap, methods: &'a UfcsLookup) -> Self {
        let by_range = resolutions
            .iter()
            .filter(|r| r.file == file)
            .map(|r| ((r.range.start().into(), r.range.end().into()), r.target))
            .collect();
        Self {
            file,
            by_range,
            methods,
        }
    }

    /// `None` for a name that is an error elsewhere.
    fn of<'p>(&self, path: &'p Path) -> Option<Callee<'p>>
    where
        'a: 'p,
    {
        let (start, end) = (path.range.start().into(), path.range.end().into());
        match self.methods.get(self.file, path.range) {
            Some(UfcsVerdict::FieldCall) => Some(Callee::Field),
            Some(UfcsVerdict::FreeFnDesugar { target } | UfcsVerdict::FreeFnAutoRef { target }) => {
                Some(Callee::Def {
                    def: *target,
                    receiver: 1,
                })
            }
            Some(UfcsVerdict::PreludeDesugar { name }) => {
                Some(Callee::BuiltIn { name, receiver: 1 })
            }
            None => match (self.by_range.get(&(start, end)), path.segments.as_slice()) {
                (Some(&def), _) => Some(Callee::Def { def, receiver: 0 }),
                // A definition of the same name always wins, so this is a
                // built-in function (`infer::body::infer_intrinsic` goes by
                // the same rule).
                (None, [name]) => Some(Callee::BuiltIn {
                    name: &name.text,
                    receiver: 0,
                }),
                _ => None,
            },
        }
    }
}

/// One `await`/`while await` site: the statement range (the diagnostic
/// anchor) and its condition expression.
struct AwaitSite<'a> {
    range: TextRange,
    condition: &'a Expr,
}

struct Ctx<'a> {
    index: &'a SymbolIndex,
    rows: &'a BTreeMap<DefinitionId, EffectRow>,
    callees: Callees<'a>,
}

impl Ctx<'_> {
    /// Whether `cond` performs any non-read-only effect: a transitive write,
    /// an effectful/opaque call, or a direct `EXTERNAL` call.
    fn condition_is_effectful(&self, cond: &Expr) -> bool {
        let mut effectful = false;
        for_each_call(cond, &mut |path, args| {
            effectful = effectful || self.call_is_effectful(path, args.len());
        });
        effectful
    }

    /// Whether a call of `path` with `arg_count` written arguments does
    /// something that evaluating the condition again would do again.
    fn call_is_effectful(&self, path: &Path, arg_count: usize) -> bool {
        match self.callees.of(path) {
            None => false,
            Some(Callee::Field) => true,
            // A draw (`await chance(0.5)`, NS-A6's "draws are writes") or a
            // function that can stop the story (`await pop(a)`). See issue
            // #1128.
            Some(Callee::BuiltIn { name, receiver }) => {
                let fx = crate::infer::intrinsic_effects(name, arg_count + receiver);
                fx.rng_write || fx.faults
            }
            Some(Callee::Def { def, receiver }) => self.def_is_effectful(def, arg_count + receiver),
        }
    }

    fn def_is_effectful(&self, def: DefinitionId, arg_count: usize) -> bool {
        let info = self.index.symbols.get(&def);
        // What a function does to its own `ref` parameter isn't in its row: it
        // is a write of whoever passes something there.
        if info.is_some_and(|i| i.params.iter().take(arg_count).any(|p| p.is_ref)) {
            return true;
        }
        if let Some(row) = self.rows.get(&def) {
            // `is_pessimal`, not the intrinsic `opaque` bit: a row still
            // carrying a §6.1 row variable (issue #1680) is unbounded too.
            return row.is_pessimal() || !row.writes.is_empty() || !row.calls.is_empty();
        }
        // Not a knot or a stitch: an `EXTERNAL`, or a variable that holds a
        // function.
        matches!(
            info.map(|s| s.kind),
            Some(
                SymbolKind::External
                    | SymbolKind::Variable
                    | SymbolKind::Constant
                    | SymbolKind::Temp
                    | SymbolKind::Param
            )
        )
    }
}

fn collect_block<'a>(block: &'a Block, out: &mut Vec<AwaitSite<'a>>) {
    for stmt in &block.stmts {
        collect_stmt(stmt, out);
    }
}

fn collect_stmt<'a>(stmt: &'a Stmt, out: &mut Vec<AwaitSite<'a>>) {
    match stmt {
        Stmt::Await(a) => {
            if let Some(cond) = &a.condition {
                out.push(AwaitSite {
                    range: a.ptr.text_range(),
                    condition: cond,
                });
            }
        }
        Stmt::LogicBlock(lb) => {
            for bs in &lb.stmts {
                collect_block_stmt(bs, out);
            }
        }
        Stmt::ChoiceSet(cs) => {
            for choice in &cs.choices {
                collect_block(&choice.body, out);
            }
            collect_block(&cs.continuation, out);
        }
        Stmt::LabeledBlock(b) => collect_block(b, out),
        Stmt::Conditional(c) => {
            for branch in &c.branches {
                collect_block(&branch.body, out);
            }
        }
        Stmt::Sequence(s) => {
            for branch in &s.branches {
                collect_block(&branch.body, out);
            }
        }
        Stmt::Content(_)
        | Stmt::Divert(_)
        | Stmt::TunnelCall(_)
        | Stmt::ThreadStart(_)
        | Stmt::TempDecl(_)
        | Stmt::Assignment(_)
        | Stmt::Return(_)
        | Stmt::ExprStmt(_)
        | Stmt::EndOfLine
        // Issue #2108: `AttachElement`'s call expression can't embed an
        // `await` (a statement-level construct, never an expression), and
        // `EndElementRun` carries no expression at all.
        | Stmt::AttachElement(_)
        | Stmt::EndElementRun
        | Stmt::Include(_) => {}
    }
}

fn collect_block_stmt<'a>(bs: &'a BlockStmt, out: &mut Vec<AwaitSite<'a>>) {
    match bs {
        BlockStmt::Await(a) => {
            if let Some(cond) = &a.condition {
                out.push(AwaitSite {
                    range: a.ptr.text_range(),
                    condition: cond,
                });
            }
        }
        BlockStmt::While(w) => {
            if w.is_await {
                out.push(AwaitSite {
                    range: w.ptr.text_range(),
                    condition: &w.condition,
                });
            }
            for s in &w.body {
                collect_block_stmt(s, out);
            }
        }
        BlockStmt::If(i) => collect_if(i, out),
        BlockStmt::For(f) => {
            for s in &f.body {
                collect_block_stmt(s, out);
            }
        }
        BlockStmt::TempDecl(_)
        | BlockStmt::Assignment(_)
        | BlockStmt::Return(_)
        | BlockStmt::ExprStmt(_)
        | BlockStmt::Break(_)
        | BlockStmt::Continue(_) => {}
    }
}

fn collect_if<'a>(i: &'a brink_ir::IfStmt, out: &mut Vec<AwaitSite<'a>>) {
    for s in &i.body {
        collect_block_stmt(s, out);
    }
    match &i.else_branch {
        Some(brink_ir::ElseBranch::ElseIf(inner)) => collect_if(inner, out),
        Some(brink_ir::ElseBranch::Else(stmts)) => {
            for s in stmts {
                collect_block_stmt(s, out);
            }
        }
        None => {}
    }
}
