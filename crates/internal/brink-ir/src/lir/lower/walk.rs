//! One walk over everything in a [`lir::Container`], for passes that have to
//! see each name or each expression.
//!
//! The matches have no `_ =>` arm, so a new kind of statement or expression
//! doesn't compile until it's here, and then every pass sees what's in it.

use brink_format::NameId;

use super::lir;

/// What a pass does with what the walk finds.
pub(super) trait Visitor {
    fn name(&mut self, _name: &mut NameId) {}

    /// Called before the expressions in `expr` are walked.
    fn expr(&mut self, _expr: &lir::Expr) {}
}

pub(super) fn walk_container<V: Visitor>(c: &mut lir::Container, visitor: &mut V) {
    for p in &mut c.params {
        visitor.name(&mut p.name);
    }
    for name in c.temps.iter_mut().flatten() {
        visitor.name(name);
    }
    walk_stmts(&mut c.body, visitor);
    for child in &mut c.children {
        walk_container(child, visitor);
    }
}

pub(super) fn walk_stmts<V: Visitor>(stmts: &mut [lir::Stmt], visitor: &mut V) {
    for s in stmts {
        walk_stmt(s, visitor);
    }
}

fn walk_stmt<V: Visitor>(stmt: &mut lir::Stmt, visitor: &mut V) {
    use lir::StmtKind;
    match &mut stmt.kind {
        StmtKind::EmitContent(content) => walk_content(content, visitor),
        StmtKind::EmitLine(emission) | StmtKind::EvalLine(emission) => {
            walk_emission(emission, visitor);
        }
        StmtKind::EmitLineVariants(v) => {
            for emission in &mut v.variants {
                walk_emission(emission, visitor);
            }
        }
        StmtKind::ChoiceOutput { content, emission } => {
            walk_content(content, visitor);
            if let Some(e) = emission {
                walk_emission(e, visitor);
            }
        }
        StmtKind::Divert(d) => walk_divert(d, visitor),
        StmtKind::TunnelCall(t) => {
            for target in &mut t.targets {
                walk_divert_target(&mut target.target, visitor);
                walk_call_args(&mut target.args, visitor);
            }
        }
        StmtKind::ThreadStart(t) => {
            walk_divert_target(&mut t.target, visitor);
            walk_call_args(&mut t.args, visitor);
        }
        StmtKind::DeclareTemp {
            slot: _,
            name,
            value,
            synthetic: _,
        } => {
            visitor.name(name);
            if let Some(v) = value {
                walk_expr(v, visitor);
            }
        }
        StmtKind::Assign {
            target,
            op: _,
            value,
        } => {
            walk_assign_target(target, visitor);
            walk_expr(value, visitor);
        }
        StmtKind::Return {
            value,
            is_tunnel: _,
            args,
        } => {
            if let Some(v) = value {
                walk_expr(v, visitor);
            }
            walk_call_args(args, visitor);
        }
        StmtKind::ChoiceSet(cs) => {
            for choice in &mut cs.choices {
                walk_choice(choice, visitor);
            }
        }
        StmtKind::Conditional(cond) => walk_conditional(cond, visitor),
        StmtKind::Sequence(seq) => walk_sequence(seq, visitor),
        StmtKind::ExprStmt(e) | StmtKind::AttachElement(e) => walk_expr(e, visitor),
        StmtKind::LogicWhile(w) => {
            walk_expr(&mut w.condition, visitor);
            walk_stmts(&mut w.body, visitor);
            walk_stmts(&mut w.post, visitor);
        }
        // Nothing in it.
        StmtKind::EnterContainer(_)
        | StmtKind::EndOfLine
        | StmtKind::LogicBreak
        | StmtKind::LogicContinue
        | StmtKind::EndElementRun => {}
    }
}

fn walk_divert<V: Visitor>(d: &mut lir::Divert, visitor: &mut V) {
    walk_divert_target(&mut d.target, visitor);
    walk_call_args(&mut d.args, visitor);
}

fn walk_divert_target<V: Visitor>(t: &mut lir::DivertTarget, visitor: &mut V) {
    use lir::DivertTarget;
    match t {
        DivertTarget::VariableTemp(_, name) => visitor.name(name),
        DivertTarget::Address(_)
        | DivertTarget::Variable(_)
        | DivertTarget::Done
        | DivertTarget::End => {}
    }
}

fn walk_call_args<V: Visitor>(args: &mut [lir::CallArg], visitor: &mut V) {
    use lir::CallArg;
    for arg in args {
        match arg {
            CallArg::Value(e) => walk_expr(e, visitor),
            CallArg::RefTemp(_, name) => visitor.name(name),
            CallArg::RefGlobal(_) => {}
            // T1e: segment expressions can reference temps (e.g. `ref
            // party[idx]`), same remap need as an ordinary `Value` arg. The
            // root is always a global `DefinitionId`, never remapped (same
            // as `RefGlobal`).
            CallArg::RefProjection { segments, .. } => {
                for seg in segments {
                    walk_expr(seg, visitor);
                }
            }
        }
    }
}

fn walk_assign_target<V: Visitor>(t: &mut lir::AssignTarget, visitor: &mut V) {
    use lir::AssignTarget;
    match t {
        AssignTarget::Temp(_, name) => visitor.name(name),
        AssignTarget::Global(_) => {}
    }
}

fn walk_choice<V: Visitor>(choice: &mut lir::Choice, visitor: &mut V) {
    if let Some(c) = &mut choice.condition {
        walk_expr(c, visitor);
    }
    for content in [
        &mut choice.start_content,
        &mut choice.choice_only_content,
        &mut choice.inner_content,
    ]
    .into_iter()
    .flatten()
    {
        walk_content(content, visitor);
    }
    if let Some(e) = &mut choice.display_emission {
        walk_emission(e, visitor);
    }
    if let Some(e) = &mut choice.output_emission {
        walk_emission(e, visitor);
    }
    walk_tags(&mut choice.tags, visitor);
}

fn walk_conditional<V: Visitor>(cond: &mut lir::Conditional, visitor: &mut V) {
    if let lir::CondKind::Switch(e) = &mut cond.kind {
        walk_expr(e, visitor);
    }
    for branch in &mut cond.branches {
        if let Some(c) = &mut branch.condition {
            walk_expr(c, visitor);
        }
        walk_stmts(&mut branch.body, visitor);
    }
}

fn walk_sequence<V: Visitor>(seq: &mut lir::Sequence, visitor: &mut V) {
    for branch in &mut seq.branches {
        walk_stmts(branch, visitor);
    }
}

fn walk_emission<V: Visitor>(emission: &mut lir::ContentEmission, visitor: &mut V) {
    if let lir::RecognizedLine::Template { slot_exprs, .. } = &mut emission.line {
        for e in slot_exprs {
            walk_expr(e, visitor);
        }
    }
    walk_tags(&mut emission.tags, visitor);
}

fn walk_content<V: Visitor>(content: &mut lir::Content, visitor: &mut V) {
    walk_content_parts(&mut content.parts, visitor);
    walk_tags(&mut content.tags, visitor);
}

fn walk_tags<V: Visitor>(tags: &mut [Vec<lir::ContentPart>], visitor: &mut V) {
    for tag in tags {
        walk_content_parts(tag, visitor);
    }
}

fn walk_content_parts<V: Visitor>(parts: &mut [lir::ContentPart], visitor: &mut V) {
    use lir::ContentPart;
    for part in parts {
        match part {
            ContentPart::Interpolation(e) => walk_expr(e, visitor),
            ContentPart::InlineConditional(cond) => walk_conditional(cond, visitor),
            ContentPart::InlineSequence(seq) => walk_sequence(seq, visitor),
            ContentPart::Text(_)
            | ContentPart::Glue
            | ContentPart::Spring
            | ContentPart::EnterSequence(_) => {}
        }
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "exhaustive per-variant Expr walk — one arm per variant is the point"
)]
pub(super) fn walk_expr<V: Visitor>(expr: &mut lir::Expr, visitor: &mut V) {
    use lir::ExprKind as Expr;
    visitor.expr(expr);
    match &mut expr.kind {
        Expr::GetTemp(_, name) | Expr::TakeTemp(_, name) => visitor.name(name),
        Expr::String(s) => walk_string(s, visitor),
        // Single-subexpression walks (incl. the NS-A1 one-arg Option verbs).
        Expr::Prefix(_, e)
        | Expr::Postfix(e, _)
        | Expr::OptionSome(e)
        | Expr::SeqMin(e)
        | Expr::SeqMax(e)
        | Expr::SeqFirst(e)
        | Expr::SeqLast(e)
        | Expr::MapClear(e)
        | Expr::RandChance(e)
        | Expr::RandPick(e)
        | Expr::RandShuffle(e)
        | Expr::SeqSorted(e)
        | Expr::RangeNonEmpty(e)
        | Expr::RandRoll(e)
        | Expr::HeapPeek(e) => walk_expr(e, visitor),

        // Two-subexpression seq walks: the NS-A4 comparator verb, NS-A7's
        // heap entry, and the fn-value verbs' `(array, callback)` pair
        // (#1679, both the pure quartet and the effectful pair).
        Expr::SeqSortedBy { seq, cmp: second }
        | Expr::HeapPush { seq, value: second }
        | Expr::SeqMap { seq, f: second }
        | Expr::SeqFilter { seq, pred: second }
        | Expr::SeqFilterMap { seq, f: second }
        | Expr::SeqEach { seq, f: second }
        | Expr::SeqMapEach { seq, f: second } => {
            walk_expr(seq, visitor);
            walk_expr(second, visitor);
        }
        Expr::SeqFold { seq, init, f } => {
            walk_expr(seq, visitor);
            walk_expr(init, visitor);
            walk_expr(f, visitor);
        }
        Expr::RangeMake { start, end, .. } => {
            walk_expr(start, visitor);
            walk_expr(end, visitor);
        }
        // B1 `or`-coalescing (#1471) is a dedicated variant, not generic
        // `Infix` — same two-subexpression walk; `shape` carries no
        // `NameId` to remap.
        Expr::Infix(l, _, r)
        | Expr::Coalesce {
            lhs: l,
            rhs: r,
            shape: _,
        } => {
            walk_expr(l, visitor);
            walk_expr(r, visitor);
        }
        Expr::Call { target: _, args }
        | Expr::CallVariable { target: _, args }
        | Expr::CallExternal {
            target: _, args, ..
        } => walk_call_args(args, visitor),
        Expr::CallVariableTemp {
            slot: _,
            name,
            args,
        } => {
            visitor.name(name);
            walk_call_args(args, visitor);
        }
        // The NS-A8 tower family shares CallBuiltin's plain arg-list walk.
        Expr::CallBuiltin { builtin: _, args } | Expr::Tower { op: _, args } => {
            for e in args {
                walk_expr(e, visitor);
            }
        }
        Expr::MakeFnValue { target: _, bound } => walk_call_args(bound, visitor),
        Expr::CallValue { callee, args } | Expr::BindValue { callee, args } => {
            walk_expr(callee, visitor);
            for e in args {
                walk_expr(e, visitor);
            }
        }
        Expr::ArrayNew(elems) => {
            for e in elems {
                walk_expr(e, visitor);
            }
        }
        // NS-A7 `weighted(…)` shares MapNew's pair walk (weights/keys
        // then values).
        Expr::MapNew(pairs) | Expr::WeightedNew { pairs } => {
            for (k, v) in pairs {
                walk_expr(k, visitor);
                walk_expr(v, visitor);
            }
        }
        Expr::Index { base, index } | Expr::SeqRemoveAt { base, index } => {
            walk_expr(base, visitor);
            walk_expr(index, visitor);
        }
        // B1b (issue #1475): the `as` binding's own name is a temp name
        // like any other `GetTemp`/`TakeTemp` name and relocates with them.
        Expr::OptionBind { value, name, .. } => {
            walk_expr(value, visitor);
            visitor.name(name);
        }
        Expr::IndexSet { base, index, value } => {
            walk_expr(base, visitor);
            walk_expr(index, visitor);
            walk_expr(value, visitor);
        }
        Expr::CollectionLen(e)
        | Expr::CollectionKeys(e)
        | Expr::CollectionValues(e)
        | Expr::ConvertInt(e)
        | Expr::ConvertFloat(e)
        | Expr::ConvertString(e) => {
            walk_expr(e, visitor);
        }
        Expr::CollectionContains { container, needle } => {
            walk_expr(container, visitor);
            walk_expr(needle, visitor);
        }
        Expr::CollectionInsert { base, key, value } => {
            walk_expr(base, visitor);
            walk_expr(key, visitor);
            walk_expr(value, visitor);
        }
        Expr::CollectionRemove { base, key } => {
            walk_expr(base, visitor);
            walk_expr(key, visitor);
        }
        Expr::CharAt { s, index } => {
            walk_expr(s, visitor);
            walk_expr(index, visitor);
        }
        // NS-A1 Option verbs (issue #1107); the one-arg forms are merged
        // into the single-subexpression arm above.
        Expr::StrFind { s, sub } => {
            walk_expr(s, visitor);
            walk_expr(sub, visitor);
        }
        Expr::SeqIndexOf { seq, needle } => {
            walk_expr(seq, visitor);
            walk_expr(needle, visitor);
        }
        Expr::MapGetOpt { map: m, key } => {
            walk_expr(m, visitor);
            walk_expr(key, visitor);
        }
        Expr::MapContainsValue { map: m, value } => {
            walk_expr(m, visitor);
            walk_expr(value, visitor);
        }
        // `pop`'s receiver is an `AssignTarget` — its `Temp` leg carries a
        // NameId, remapped exactly like a `Stmt::Assign` target.
        // `heap_pop` shares `pop`'s AssignTarget-receiver shape.
        Expr::SeqPop { root } | Expr::HeapPop { root } => walk_assign_target(root, visitor),
        Expr::RecordNew {
            shape_id: _,
            fields,
            prelude,
        } => {
            for e in fields {
                walk_expr(e, visitor);
            }
            for (_slot, name, e) in prelude {
                visitor.name(name);
                walk_expr(e, visitor);
            }
        }
        Expr::RecordGet {
            base,
            field,
            static_offset: _,
        } => {
            walk_expr(base, visitor);
            visitor.name(field);
        }
        Expr::RecordSet {
            base,
            field,
            static_offset: _,
            value,
        } => {
            walk_expr(base, visitor);
            visitor.name(field);
            walk_expr(value, visitor);
        }
        // Block capture (issue #1839): the captured statements are lowered
        // within this same chunk, so any `GetTemp`/`TakeTemp` they
        // reference needs the identical relocation everything else in the
        // chunk gets.
        Expr::Fragment(stmts) => walk_stmts(stmts, visitor),
        // Nothing in it.
        Expr::Int(_)
        | Expr::Float(_)
        | Expr::Bool(_)
        | Expr::Null
        | Expr::GetGlobal(_)
        | Expr::TakeGlobal(_)
        | Expr::VisitCount(_)
        | Expr::DivertTarget(_)
        | Expr::ListLiteral { .. }
        | Expr::ConstLiteral(_)
        | Expr::OptionNone
        | Expr::RandFloat => {}
    }
}

fn walk_string<V: Visitor>(s: &mut lir::StringExpr, visitor: &mut V) {
    for part in &mut s.parts {
        if let lir::StringPart::Interpolation(e) = part {
            walk_expr(e, visitor);
        }
    }
}
