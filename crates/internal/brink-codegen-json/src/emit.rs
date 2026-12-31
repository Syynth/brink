//! LIR statement/expression → `brink_json::Element` emission.

use std::collections::HashMap;

use brink_format::DefinitionId;
use brink_ir::lir;
use brink_json::{
    ChoicePoint, ChoicePointFlags, Container, ControlCommand, Divert, Element, InkList, InkValue,
    NativeFunction, ReadCountReference, VariableAssignment, VariableReference,
};

use crate::Lookups;

// ─── Per-container emission context ─────────────────────────────────

pub struct ContainerCtx {
    /// Fully qualified container path.
    pub path: String,
    /// Number of param `temp=` elements prepended before the body.
    /// Internal index references must be offset by this amount.
    pub param_offset: usize,
    /// Extra nesting levels not reflected in `path` (e.g., inside a
    /// conditional branch body `{b: [...]}`). Added to `source_depth`
    /// in `compact_path` calls.
    pub depth_offset: usize,
}

impl ContainerCtx {
    pub fn build_from_tree(container: &lir::Container, _lookups: &Lookups, path: &str) -> Self {
        ContainerCtx {
            path: path.to_string(),
            param_offset: container.params.len(),
            depth_offset: 0,
        }
    }

    pub fn compact_path(&self, base_depth: usize, target: &str) -> String {
        compact_path(&self.path, base_depth + self.depth_offset, target)
    }
}

// ─── Statement emission ─────────────────────────────────────────────

/// Emit a container's body, with access to the container's children for
/// building choice target containers inline.
pub fn emit_body(
    container: &lir::Container,
    lookups: &Lookups,
    cctx: &ContainerCtx,
) -> (Vec<Element>, HashMap<String, Element>) {
    let mut contents = Vec::new();
    let mut named = HashMap::new();

    for stmt in &container.body {
        emit_stmt(
            stmt,
            lookups,
            cctx,
            &mut contents,
            &mut named,
            &container.children,
        );
        if let lir::StmtKind::EnterContainer(id) = &stmt.kind
            && lookups.containers.get(id).is_some_and(|c| {
                c.kind != lir::ContainerKind::Sequence
                    && c.body.last().is_some_and(
                        |l| matches!(&l.kind, lir::StmtKind::ChoiceSet(cs) if !cs.open),
                    )
            })
        {
            break;
        }
    }

    (contents, named)
}

/// Emit a list of statements (for branch bodies in conditionals/sequences
/// that don't have their own children).
fn emit_stmts(
    stmts: &[lir::Stmt],
    lookups: &Lookups,
    cctx: &ContainerCtx,
) -> (Vec<Element>, HashMap<String, Element>) {
    let mut contents = Vec::new();
    let mut named = HashMap::new();

    for stmt in stmts {
        emit_stmt(stmt, lookups, cctx, &mut contents, &mut named, &[]);
    }

    (contents, named)
}

#[expect(clippy::too_many_lines)]
fn emit_stmt(
    stmt: &lir::Stmt,
    lookups: &Lookups,
    cctx: &ContainerCtx,
    out: &mut Vec<Element>,
    named: &mut HashMap<String, Element>,
    siblings: &[lir::Container],
) {
    match &stmt.kind {
        lir::StmtKind::EmitContent(content) => emit_content(content, lookups, cctx, out),

        lir::StmtKind::EmitLine(emission) => {
            if emission.leading_spring {
                out.push(Element::Value(InkValue::String(" ".to_string())));
            }
            match &emission.line {
                lir::RecognizedLine::Plain(text) => {
                    out.push(Element::Value(InkValue::String(text.clone())));
                }
                lir::RecognizedLine::Template { parts, slot_exprs } => {
                    // JSON codegen emits template parts inline — text as strings,
                    // slots as eval'd expressions.
                    for part in parts {
                        match part {
                            brink_format::LinePart::Literal(s) => {
                                out.push(Element::Value(InkValue::String(s.clone())));
                            }
                            brink_format::LinePart::Slot(idx) => {
                                if let Some(expr) = slot_exprs.get(*idx as usize) {
                                    out.push(ev());
                                    emit_expr(expr, lookups, cctx, out);
                                    out.push(Element::ControlCommand(ControlCommand::Output));
                                    out.push(end_ev());
                                }
                            }
                            brink_format::LinePart::Span { .. } => panic!("unsupported span"),
                            brink_format::LinePart::Select { default, .. } => {
                                out.push(Element::Value(InkValue::String(default.clone())));
                            }
                        }
                    }
                }
            }
            for tag in &emission.tags {
                out.push(Element::ControlCommand(ControlCommand::Tag));
                emit_content_tag_parts(tag, lookups, cctx, out);
                out.push(Element::ControlCommand(ControlCommand::EndTag));
            }
        }

        // Choice output content (start+inner) is not emitted in JSON format.
        // Inklecate structures this as child container references in the
        // choice target path, not as inline content. The divert and newline
        // are now separate body stmts and will be emitted by those arms.
        // EvalLine is only used by bytecode codegen for choice display text.
        lir::StmtKind::ChoiceOutput { .. } | lir::StmtKind::EvalLine(_) => {}

        lir::StmtKind::Divert(divert) => emit_divert(divert, lookups, cctx, out),

        lir::StmtKind::TunnelCall(tunnel) => {
            for target in &tunnel.targets {
                if !target.args.is_empty() {
                    out.push(ev());
                    for arg in &target.args {
                        emit_call_arg(arg, lookups, cctx, out);
                    }
                    out.push(end_ev());
                }
                let abs = divert_target_path(&target.target, lookups);
                let path = cctx.compact_path(1, &abs);
                let divert = match &target.target {
                    lir::DivertTarget::Variable(_) | lir::DivertTarget::VariableTemp(..) => {
                        Divert::TunnelVariable {
                            conditional: false,
                            path,
                        }
                    }
                    _ => Divert::Tunnel {
                        conditional: false,
                        path,
                    },
                };
                out.push(Element::Divert(divert));
            }
        }

        lir::StmtKind::ThreadStart(thread) => {
            if !thread.args.is_empty() {
                out.push(ev());
                for arg in &thread.args {
                    emit_call_arg(arg, lookups, cctx, out);
                }
                out.push(end_ev());
            }
            out.push(Element::ControlCommand(ControlCommand::Thread));
            let abs = divert_target_path(&thread.target, lookups);
            let path = cctx.compact_path(1, &abs);
            out.push(Element::Divert(match &thread.target {
                lir::DivertTarget::Variable(_) | lir::DivertTarget::VariableTemp(..) => {
                    Divert::Variable {
                        conditional: false,
                        path,
                    }
                }
                _ => Divert::Target {
                    conditional: false,
                    path,
                },
            }));
        }

        lir::StmtKind::DeclareTemp {
            slot: _,
            name,
            value,
            synthetic: _,
        } => {
            out.push(ev());
            if let Some(e) = value {
                emit_expr(e, lookups, cctx, out);
            } else {
                out.push(Element::Value(InkValue::Integer(0)));
            }
            out.push(end_ev());
            let var_name = lookups.name(*name).to_string();
            out.push(Element::VariableAssignment(
                VariableAssignment::TemporaryAssignment {
                    variable: var_name,
                    reassign: false,
                },
            ));
        }

        lir::StmtKind::Assign { target, op, value } => {
            emit_assign(target, *op, value, lookups, cctx, out);
        }

        lir::StmtKind::Return {
            value,
            is_tunnel,
            args,
        } => {
            out.push(ev());
            for arg in args {
                emit_call_arg(arg, lookups, cctx, out);
            }
            if let Some(e) = value {
                emit_expr(e, lookups, cctx, out);
                out.push(end_ev());
                if *is_tunnel {
                    out.push(Element::ControlCommand(ControlCommand::TunnelReturn));
                } else {
                    out.push(Element::ControlCommand(ControlCommand::FunctionReturn));
                }
            } else {
                out.push(Element::Void);
                out.push(end_ev());
                if *is_tunnel {
                    out.push(Element::ControlCommand(ControlCommand::TunnelReturn));
                } else {
                    out.push(Element::ControlCommand(ControlCommand::FunctionReturn));
                }
            }
        }

        lir::StmtKind::ExprStmt(expr) => {
            out.push(ev());
            emit_expr(expr, lookups, cctx, out);
            out.push(Element::ControlCommand(ControlCommand::Pop));
            out.push(end_ev());
        }

        lir::StmtKind::ChoiceSet(cs) => emit_choice_set(cs, lookups, cctx, out, named, siblings),

        lir::StmtKind::Conditional(cond) => {
            emit_conditional(cond, lookups, cctx, out, named, false)
        }

        lir::StmtKind::Sequence(seq) => emit_sequence(seq, lookups, cctx, out, named),

        lir::StmtKind::EnterContainer(id) => emit_enter(*id, lookups, cctx, out, named),

        lir::StmtKind::EmitLineVariants(_)
        | lir::StmtKind::LogicWhile(_)
        | lir::StmtKind::LogicBreak
        | lir::StmtKind::LogicContinue
        | lir::StmtKind::AttachElement(_)
        | lir::StmtKind::EndElementRun => panic!("unsupported stmt"),

        lir::StmtKind::EndOfLine => {
            out.push(Element::Value(InkValue::String("\n".to_string())));
        }
    }
}

// ─── Content emission ───────────────────────────────────────────────

fn emit_enter(
    id: brink_format::DefinitionId,
    lookups: &Lookups,
    cctx: &ContainerCtx,
    out: &mut Vec<Element>,
    named: &mut HashMap<String, Element>,
) {
    let Some(child) = lookups.containers.get(&id) else {
        panic!("dropped container")
    };
    if matches!(
        child.kind,
        lir::ContainerKind::ConditionalBranch | lir::ContainerKind::SequenceBranch
    ) {
        lookups.done.borrow_mut().insert(id);
        for st in &child.body {
            emit_stmt(st, lookups, cctx, out, named, &child.children);
        }
        crate::add_rest(child, lookups, named);
    } else {
        let mut node = crate::build_node(child, lookups, Vec::new());
        if child.kind != lir::ContainerKind::Sequence {
            node.name = child.name.clone();
        }
        out.push(Element::Container(node));
    }
}

fn emit_content(
    content: &lir::Content,
    lookups: &Lookups,
    cctx: &ContainerCtx,
    out: &mut Vec<Element>,
) {
    for part in &content.parts {
        match part {
            lir::ContentPart::Text(s) => {
                out.push(Element::Value(InkValue::String(s.clone())));
            }
            lir::ContentPart::Glue => {
                out.push(Element::ControlCommand(ControlCommand::Glue));
            }
            lir::ContentPart::Spring => {
                out.push(Element::Value(InkValue::String(" ".to_string())));
            }
            lir::ContentPart::Interpolation(expr) => {
                out.push(ev());
                emit_expr(expr, lookups, cctx, out);
                out.push(Element::ControlCommand(ControlCommand::Output));
                out.push(end_ev());
            }
            lir::ContentPart::InlineConditional(cond) => {
                emit_conditional(cond, lookups, cctx, out, &mut HashMap::new(), true);
            }
            lir::ContentPart::InlineSequence(seq) => {
                emit_sequence(seq, lookups, cctx, out, &mut HashMap::new());
            }
            lir::ContentPart::EnterSequence(id) => {
                emit_enter(*id, lookups, cctx, out, &mut HashMap::new())
            }
        }
    }

    for tag in &content.tags {
        out.push(Element::ControlCommand(ControlCommand::Tag));
        emit_content_tag_parts(tag, lookups, cctx, out);
        out.push(Element::ControlCommand(ControlCommand::EndTag));
    }
}

/// Emit tag content parts — same as `emit_content_parts_inline` but for tag `Vec<ContentPart>`.
fn emit_content_tag_parts(
    parts: &[lir::ContentPart],
    lookups: &Lookups,
    cctx: &ContainerCtx,
    out: &mut Vec<Element>,
) {
    for part in parts {
        match part {
            lir::ContentPart::Text(s) => {
                out.push(Element::Value(InkValue::String(s.clone())));
            }
            lir::ContentPart::Glue => {
                out.push(Element::ControlCommand(ControlCommand::Glue));
            }
            lir::ContentPart::Spring => {
                out.push(Element::Value(InkValue::String(" ".to_string())));
            }
            lir::ContentPart::Interpolation(expr) => {
                out.push(ev());
                emit_expr(expr, lookups, cctx, out);
                out.push(Element::ControlCommand(ControlCommand::Output));
                out.push(end_ev());
            }
            lir::ContentPart::InlineConditional(cond) => {
                emit_conditional(cond, lookups, cctx, out, &mut HashMap::new(), true);
            }
            lir::ContentPart::InlineSequence(seq) => {
                emit_sequence(seq, lookups, cctx, out, &mut HashMap::new());
            }
            lir::ContentPart::EnterSequence(id) => {
                emit_enter(*id, lookups, cctx, out, &mut HashMap::new())
            }
        }
    }
}

// ─── Divert emission ────────────────────────────────────────────────

fn emit_divert(
    divert: &lir::Divert,
    lookups: &Lookups,
    cctx: &ContainerCtx,
    out: &mut Vec<Element>,
) {
    match &divert.target {
        lir::DivertTarget::Done => {
            out.push(Element::ControlCommand(ControlCommand::Done));
        }
        lir::DivertTarget::End => {
            out.push(Element::ControlCommand(ControlCommand::End));
        }
        lir::DivertTarget::Address(id) => {
            if divert.args.is_empty() {
                let abs = lookups.container_path(*id);
                let path = cctx.compact_path(1, &abs);
                out.push(Element::Divert(Divert::Target {
                    conditional: false,
                    path,
                }));
            } else {
                out.push(ev());
                for arg in &divert.args {
                    emit_call_arg(arg, lookups, cctx, out);
                }
                out.push(end_ev());
                let abs = lookups.container_path(*id);
                let path = cctx.compact_path(1, &abs);
                // Regular divert with args — NOT a function call (no return address).
                out.push(Element::Divert(Divert::Target {
                    conditional: false,
                    path,
                }));
            }
        }
        lir::DivertTarget::Variable(id) => {
            if !divert.args.is_empty() {
                out.push(ev());
                for arg in &divert.args {
                    emit_call_arg(arg, lookups, cctx, out);
                }
                out.push(end_ev());
            }
            let name = lookups.global_name(*id);
            out.push(Element::Divert(Divert::Variable {
                conditional: false,
                path: name,
            }));
        }
        lir::DivertTarget::VariableTemp(_, name_id) => {
            if !divert.args.is_empty() {
                out.push(ev());
                for arg in &divert.args {
                    emit_call_arg(arg, lookups, cctx, out);
                }
                out.push(end_ev());
            }
            let name = lookups.name(*name_id).to_owned();
            out.push(Element::Divert(Divert::Variable {
                conditional: false,
                path: name,
            }));
        }
    }
}

// ─── Assignment emission ────────────────────────────────────────────

fn emit_assign(
    target: &lir::AssignTarget,
    op: brink_ir::AssignOp,
    value: &lir::Expr,
    lookups: &Lookups,
    cctx: &ContainerCtx,
    out: &mut Vec<Element>,
) {
    match op {
        brink_ir::AssignOp::Set => {
            out.push(ev());
            emit_expr(value, lookups, cctx, out);
            out.push(end_ev());
            match target {
                lir::AssignTarget::Global(id) => {
                    let name = lookups.global_name(*id);
                    out.push(Element::VariableAssignment(
                        VariableAssignment::GlobalAssignment {
                            variable: name,
                            reassign: true,
                        },
                    ));
                }
                lir::AssignTarget::Temp(_slot, name_id) => {
                    let name = lookups.name(*name_id).to_string();
                    out.push(Element::VariableAssignment(
                        VariableAssignment::TemporaryAssignment {
                            variable: name,
                            reassign: true,
                        },
                    ));
                }
            }
        }
        brink_ir::AssignOp::Add | brink_ir::AssignOp::Sub => {
            let op_fn = if op == brink_ir::AssignOp::Add {
                NativeFunction::Add
            } else {
                NativeFunction::Subtract
            };
            out.push(ev());
            match target {
                lir::AssignTarget::Global(id) => {
                    let name = lookups.global_name(*id);
                    out.push(Element::VariableReference(VariableReference {
                        variable: name.clone(),
                    }));
                    emit_expr(value, lookups, cctx, out);
                    out.push(Element::NativeFunction(op_fn));
                    out.push(end_ev());
                    out.push(Element::VariableAssignment(
                        VariableAssignment::GlobalAssignment {
                            variable: name,
                            reassign: true,
                        },
                    ));
                }
                lir::AssignTarget::Temp(_slot, name_id) => {
                    let name = lookups.name(*name_id).to_string();
                    out.push(Element::VariableReference(VariableReference {
                        variable: name.clone(),
                    }));
                    emit_expr(value, lookups, cctx, out);
                    out.push(Element::NativeFunction(op_fn));
                    out.push(end_ev());
                    out.push(Element::VariableAssignment(
                        VariableAssignment::TemporaryAssignment {
                            variable: name,
                            reassign: true,
                        },
                    ));
                }
            }
        }
    }
}

// ─── Conditional emission ───────────────────────────────────────────

fn emit_conditional(
    cond: &lir::Conditional,
    lookups: &Lookups,
    cctx: &ContainerCtx,
    out: &mut Vec<Element>,
    _named: &mut HashMap<String, Element>,
    is_inline: bool,
) {
    match &cond.kind {
        lir::CondKind::Switch(switch_expr) => {
            emit_switch_conditional(switch_expr, &cond.branches, lookups, cctx, out, is_inline);
        }
        lir::CondKind::InitialCondition | lir::CondKind::IfElse => {
            emit_if_conditional(cond, lookups, cctx, out, is_inline);
        }
    }
}

/// Emit an if/else-if/else conditional (no switch expression).
fn emit_if_conditional(
    cond: &lir::Conditional,
    lookups: &Lookups,
    cctx: &ContainerCtx,
    out: &mut Vec<Element>,
    is_inline: bool,
) {
    let mut branch_merge_indices: Vec<usize> = Vec::new();
    let condition_is_flat = matches!(cond.kind, lir::CondKind::InitialCondition);

    for branch in &cond.branches {
        // Non-inline branches get a "\n" prepended after emission. Account
        // for this shift in param_offset so nested merge paths are correct.
        let newline_offset = usize::from(!is_inline);
        let inner_cctx = ContainerCtx {
            path: cctx.path.clone(),
            param_offset: newline_offset,
            depth_offset: cctx.depth_offset + 2,
        };

        let (mut body_elems, sub_named) = emit_stmts(&branch.body, lookups, &inner_cctx);

        // Placeholder merge divert — patched after we know nop_index
        body_elems.push(Element::Divert(Divert::Target {
            conditional: false,
            path: String::new(),
        }));

        let mut branch_named = HashMap::new();
        branch_named.insert(
            "b".to_string(),
            Element::Container(Container {
                flags: None,
                name: None,
                named_content: sub_named,
                contents: body_elems,
            }),
        );

        let mut wrapper_contents = Vec::new();
        if let Some(ref condition) = branch.condition {
            if condition_is_flat {
                out.push(ev());
                emit_expr(condition, lookups, cctx, out);
                out.push(end_ev());
            } else {
                wrapper_contents.push(ev());
                emit_expr(condition, lookups, cctx, &mut wrapper_contents);
                wrapper_contents.push(end_ev());
            }
            wrapper_contents.push(Element::Divert(Divert::Target {
                conditional: true,
                path: ".^.b".to_string(),
            }));
        } else {
            wrapper_contents.push(Element::Divert(Divert::Target {
                conditional: false,
                path: ".^.b".to_string(),
            }));
        }

        let wrapper_idx = out.len();
        out.push(Element::Container(Container {
            flags: None,
            name: None,
            named_content: branch_named,
            contents: wrapper_contents,
        }));
        branch_merge_indices.push(wrapper_idx);
    }

    let merge_path = lookups.label();
    out.push(crate::resolve::label(&merge_path));

    for &wrapper_idx in &branch_merge_indices {
        if let Element::Container(ref mut wrapper) = out[wrapper_idx]
            && let Some(Element::Container(branch_container)) = wrapper.named_content.get_mut("b")
            && let Some(el) = branch_container.contents.iter_mut().rev().find(
                |e| matches!(e, Element::Divert(Divert::Target { path, .. }) if path.is_empty()),
            )
        {
            *el = Element::Divert(Divert::Target {
                conditional: false,
                path: merge_path.clone(),
            });
        }
    }
}

/// Emit a switch conditional using the "du" (duplicate) pattern.
///
/// Structure: `ev, <switch_expr>, /ev, [du, ev, <case>, ==, /ev, cond_divert, {b: [pop, \n, ...body, merge_divert]}], ...`
fn emit_switch_conditional(
    switch_expr: &lir::Expr,
    branches: &[lir::CondBranch],
    lookups: &Lookups,
    cctx: &ContainerCtx,
    out: &mut Vec<Element>,
    is_inline: bool,
) {
    // Evaluate the switch expression once
    out.push(ev());
    emit_expr(switch_expr, lookups, cctx, out);
    out.push(end_ev());

    let mut branch_merge_indices: Vec<usize> = Vec::new();

    for branch in branches {
        // Switch branches get "pop" (always) and "\n" (non-inline) prepended
        // after emission. Account for this shift in param_offset so nested
        // merge paths are correct.
        let prepend_count = 1 + usize::from(!is_inline);
        let inner_cctx = ContainerCtx {
            path: cctx.path.clone(),
            param_offset: prepend_count,
            depth_offset: cctx.depth_offset + 2,
        };

        let (mut body_elems, sub_named) = emit_stmts(&branch.body, lookups, &inner_cctx);

        // Switch branch bodies start with "pop" (remove duplicated value)
        // followed by "\n" for multiline
        body_elems.insert(0, Element::ControlCommand(ControlCommand::Pop));

        // Placeholder merge divert
        body_elems.push(Element::Divert(Divert::Target {
            conditional: false,
            path: String::new(),
        }));

        let mut branch_named = HashMap::new();
        branch_named.insert(
            "b".to_string(),
            Element::Container(Container {
                flags: None,
                name: None,
                named_content: sub_named,
                contents: body_elems,
            }),
        );

        let mut wrapper_contents = Vec::new();
        if let Some(ref case_value) = branch.condition {
            // "du" — duplicate the switch value on the stack
            wrapper_contents.push(Element::ControlCommand(ControlCommand::Duplicate));
            // ev, <case_value>, ==, /ev
            wrapper_contents.push(ev());
            emit_expr(case_value, lookups, cctx, &mut wrapper_contents);
            wrapper_contents.push(Element::NativeFunction(NativeFunction::Equal));
            wrapper_contents.push(end_ev());
            wrapper_contents.push(Element::Divert(Divert::Target {
                conditional: true,
                path: ".^.b".to_string(),
            }));
        } else {
            // else branch — unconditional divert
            wrapper_contents.push(Element::Divert(Divert::Target {
                conditional: false,
                path: ".^.b".to_string(),
            }));
        }

        let wrapper_idx = out.len();
        out.push(Element::Container(Container {
            flags: None,
            name: None,
            named_content: branch_named,
            contents: wrapper_contents,
        }));
        branch_merge_indices.push(wrapper_idx);
    }

    // Pop the switch value remaining on the stack after all branches
    out.push(Element::ControlCommand(ControlCommand::Pop));

    let merge_path = lookups.label();
    out.push(crate::resolve::label(&merge_path));

    for &wrapper_idx in &branch_merge_indices {
        if let Element::Container(ref mut wrapper) = out[wrapper_idx]
            && let Some(Element::Container(branch_container)) = wrapper.named_content.get_mut("b")
            && let Some(el) = branch_container.contents.iter_mut().rev().find(
                |e| matches!(e, Element::Divert(Divert::Target { path, .. }) if path.is_empty()),
            )
        {
            *el = Element::Divert(Divert::Target {
                conditional: false,
                path: merge_path.clone(),
            });
        }
    }
}

// ─── Sequence emission ──────────────────────────────────────────────

fn emit_sequence(
    seq: &lir::Sequence,
    lookups: &Lookups,
    cctx: &ContainerCtx,
    out: &mut Vec<Element>,
    named: &mut HashMap<String, Element>,
) {
    let n = seq.branches.len();

    // Preamble: compute sequence index
    #[expect(clippy::cast_possible_wrap)]
    let n_i64 = n as i64;
    let has = |t| seq.kind.contains(t);
    let (once, stop, cyc, shuf) = (
        has(brink_ir::SequenceType::ONCE),
        has(brink_ir::SequenceType::STOPPING),
        has(brink_ir::SequenceType::CYCLE),
        has(brink_ir::SequenceType::SHUFFLE),
    );
    let int = |v: i64| Element::Value(InkValue::Integer(v));
    let slots = if once { n + 1 } else { n };
    out.push(ev());
    out.push(Element::ControlCommand(ControlCommand::Visit));
    if once || stop || !(cyc || shuf) {
        out.push(int(slots as i64 - 1));
        out.push(Element::NativeFunction(NativeFunction::Min));
    } else if cyc {
        out.push(int(n_i64));
        out.push(Element::NativeFunction(NativeFunction::Modulo));
    }
    if shuf {
        if once || stop {
            out.push(Element::ControlCommand(ControlCommand::Duplicate));
            out.push(int(if stop { n_i64 - 1 } else { n_i64 }));
            out.push(Element::NativeFunction(NativeFunction::Equal));
            let at = out.len();
            out.push(Element::Divert(Divert::Target {
                conditional: true,
                path: format!(".^.{}", at + 3),
            }));
        }
        out.push(int(if stop { n_i64 - 1 } else { n_i64 }));
        out.push(Element::ControlCommand(ControlCommand::Sequence));
        if once || stop {
            out.push(Element::ControlCommand(ControlCommand::NoOperation));
        }
    }
    out.push(end_ev());

    // Branch dispatch: for each branch, compare and conditional divert
    for i in 0..slots {
        let sname = format!("s{i}");
        out.push(ev());
        out.push(Element::ControlCommand(ControlCommand::Duplicate));
        #[expect(clippy::cast_possible_wrap)]
        out.push(Element::Value(InkValue::Integer(i as i64)));
        out.push(Element::NativeFunction(NativeFunction::Equal));
        out.push(end_ev());
        out.push(Element::Divert(Divert::Target {
            conditional: true,
            path: format!(".^.{sname}"),
        }));
    }

    let merge_path = lookups.label();
    out.push(crate::resolve::label(&merge_path));

    // Emit branch containers
    let empty: Vec<lir::Stmt> = Vec::new();
    for (i, branch) in seq
        .branches
        .iter()
        .chain(once.then_some(&empty))
        .enumerate()
    {
        let sname = format!("s{i}");
        let inner_cctx = ContainerCtx {
            path: if cctx.path.is_empty() {
                sname.clone()
            } else {
                format!("{}.{sname}", cctx.path)
            },
            param_offset: 0,
            depth_offset: 0,
        };

        let mut branch_contents = Vec::new();
        // Pop the sequence index off the stack
        branch_contents.push(Element::ControlCommand(ControlCommand::Pop));

        let (body_contents, branch_named) = emit_stmts(branch, lookups, &inner_cctx);
        branch_contents.extend(body_contents);

        // Divert to merge point
        branch_contents.push(Element::Divert(Divert::Target {
            conditional: false,
            path: merge_path.clone(),
        }));

        let container = Container {
            flags: None,
            name: None,
            named_content: branch_named,
            contents: branch_contents,
        };
        named.insert(sname, Element::Container(container));
    }
}

// ─── Choice set emission ────────────────────────────────────────────

fn emit_choice_set(
    cs: &lir::ChoiceSet,
    lookups: &Lookups,
    cctx: &ContainerCtx,
    out: &mut Vec<Element>,
    named: &mut HashMap<String, Element>,
    _siblings: &[lir::Container],
) {
    for choice in &cs.choices {
        emit_choice_outer(choice, lookups, cctx, out, "");
        let Some(child) = lookups.containers.get(&choice.target) else {
            panic!("no choice target")
        };
        let mut pre = Vec::new();
        if has_text(choice.start_content.as_ref()) {
            let r2 = format!("@@r2{:?}", choice.target);
            pre.push(ev());
            pre.push(Element::Value(InkValue::DivertTarget(r2.clone())));
            pre.push(end_ev());
            pre.push(Element::VariableAssignment(
                VariableAssignment::TemporaryAssignment {
                    variable: "$r".into(),
                    reassign: false,
                },
            ));
            pre.push(Element::Divert(Divert::Target {
                conditional: false,
                path: format!("@@s{:?}", choice.target),
            }));
            pre.push(return_label("$r2", &r2));
        }
        if let Some(inner) = &choice.inner_content {
            emit_content(inner, lookups, cctx, &mut pre);
        }
        let node = crate::build_node(child, lookups, pre);
        crate::place(named, child.name.as_ref(), node);
    }
}
fn has_text(c: Option<&lir::Content>) -> bool {
    c.is_some_and(|c| !c.parts.is_empty() || !c.tags.is_empty())
}
fn return_label(name: &str, token: &str) -> Element {
    let mut named_content = HashMap::new();
    crate::resolve::tag(&mut named_content, token);
    Element::Container(Container {
        flags: None,
        name: Some(name.into()),
        named_content,
        contents: Vec::new(),
    })
}
fn emit_tags(
    tags: &[Vec<lir::ContentPart>],
    lookups: &Lookups,
    cctx: &ContainerCtx,
    out: &mut Vec<Element>,
) {
    for tag in tags {
        out.push(Element::ControlCommand(ControlCommand::Tag));
        emit_content_tag_parts(tag, lookups, cctx, out);
        out.push(Element::ControlCommand(ControlCommand::EndTag));
    }
}

/// Emit a choice's outer container (inline in parent contents).
///
/// Contains the $r return variable pattern, start content in "s" sub-container,
/// choice-only content, condition, and `ChoicePoint`.
#[expect(clippy::too_many_lines)]
fn emit_choice_outer(
    choice: &lir::Choice,
    lookups: &Lookups,
    cctx: &ContainerCtx,
    out: &mut Vec<Element>,
    c_name: &str,
) {
    let has_start = has_text(choice.start_content.as_ref());
    let has_choice_only =
        has_text(choice.choice_only_content.as_ref()) || (!has_start && !choice.tags.is_empty());

    let mut outer_contents = Vec::new();
    let mut outer_named: HashMap<String, Element> = HashMap::new();

    // Compute the path for this outer container based on its index in the
    // parent's contents array.
    let outer_index = out.len();
    let outer_path = if cctx.path.is_empty() {
        format!("{outer_index}")
    } else {
        format!("{}.{outer_index}", cctx.path)
    };

    if has_start || has_choice_only || choice.condition.is_some() {
        outer_contents.push(ev());
    }

    if has_start {
        // $r = $r1 (store return address pointing to $r1 label)
        let r1_path = format!("@@r1{:?}", choice.target);
        outer_contents.push(Element::Value(InkValue::DivertTarget(r1_path.clone())));
        outer_contents.push(Element::VariableAssignment(
            VariableAssignment::TemporaryAssignment {
                variable: "$r".to_string(),
                reassign: false,
            },
        ));

        // BeginString, divert to .^.s, return label $r1, EndString
        outer_contents.push(Element::ControlCommand(ControlCommand::BeginStringEval));
        outer_contents.push(Element::Divert(Divert::Target {
            conditional: false,
            path: ".^.s".to_string(),
        }));
        outer_contents.push(return_label("$r1", &r1_path));
        outer_contents.push(Element::ControlCommand(ControlCommand::EndStringEval));

        // Build the "s" container with start content + -> $r variable divert
        let mut s_contents = Vec::new();
        if let Some(ref start) = choice.start_content {
            emit_content_parts_inline(&start.parts, lookups, cctx, &mut s_contents);
            emit_tags(&start.tags, lookups, cctx, &mut s_contents);
        }
        s_contents.push(Element::Divert(Divert::Variable {
            conditional: false,
            path: "$r".to_string(),
        }));
        outer_named.insert(
            "s".to_string(),
            Element::Container(Container {
                flags: None,
                name: None,
                named_content: {
                    let mut n = HashMap::new();
                    crate::resolve::tag(&mut n, &format!("@@s{:?}", choice.target));
                    n
                },
                contents: s_contents,
            }),
        );
    }

    // Choice-only content
    if has_choice_only {
        outer_contents.push(Element::ControlCommand(ControlCommand::BeginStringEval));
        if let Some(ref choice_only) = choice.choice_only_content {
            emit_content_parts_inline(&choice_only.parts, lookups, cctx, &mut outer_contents);
            emit_tags(&choice_only.tags, lookups, cctx, &mut outer_contents);
        }
        emit_tags(&choice.tags, lookups, cctx, &mut outer_contents);
        outer_contents.push(Element::ControlCommand(ControlCommand::EndStringEval));
    }

    // Condition
    if let Some(ref cond) = choice.condition {
        emit_expr(cond, lookups, cctx, &mut outer_contents);
    }

    if has_start || has_choice_only || choice.condition.is_some() {
        outer_contents.push(end_ev());
    }

    // Build flags
    let mut flags = ChoicePointFlags::empty();
    if !choice.is_sticky {
        flags |= ChoicePointFlags::ONCE_ONLY;
    }
    if choice.is_fallback {
        flags |= ChoicePointFlags::IS_INVISIBLE_DEFAULT;
    }
    if choice.condition.is_some() {
        flags |= ChoicePointFlags::HAS_CONDITION;
    }
    if has_start {
        flags |= ChoicePointFlags::HAS_START_CONTENT;
    }
    if has_choice_only {
        flags |= ChoicePointFlags::HAS_CHOICE_ONLY_CONTENT;
    }

    let c_path = lookups.container_path(choice.target);
    outer_contents.push(Element::ChoicePoint(ChoicePoint {
        target: c_path,
        flags,
    }));

    // Choices with start content use an outer container (for the $r/$r1/s pattern).
    // Bracket-only choices (no start content) emit their elements inline.
    if has_start {
        out.push(Element::Container(Container {
            flags: None,
            name: None,
            named_content: outer_named,
            contents: outer_contents,
        }));
    } else {
        out.extend(outer_contents);
    }
}

/// Emit content parts inline (without trailing newline), for use in
/// choice start content and choice-only content.
fn emit_content_parts_inline(
    parts: &[lir::ContentPart],
    lookups: &Lookups,
    cctx: &ContainerCtx,
    out: &mut Vec<Element>,
) {
    for part in parts {
        match part {
            lir::ContentPart::Text(s) => {
                out.push(Element::Value(InkValue::String(s.clone())));
            }
            lir::ContentPart::Glue => {
                out.push(Element::ControlCommand(ControlCommand::Glue));
            }
            lir::ContentPart::Spring => {
                out.push(Element::Value(InkValue::String(" ".to_string())));
            }
            lir::ContentPart::Interpolation(expr) => {
                out.push(ev());
                emit_expr(expr, lookups, cctx, out);
                out.push(Element::ControlCommand(ControlCommand::Output));
                out.push(end_ev());
            }
            lir::ContentPart::InlineConditional(cond) => {
                emit_conditional(cond, lookups, cctx, out, &mut HashMap::new(), true);
            }
            lir::ContentPart::InlineSequence(seq) => {
                emit_sequence(seq, lookups, cctx, out, &mut HashMap::new());
            }
            lir::ContentPart::EnterSequence(id) => {
                emit_enter(*id, lookups, cctx, out, &mut HashMap::new())
            }
        }
    }
}

// ─── Expression emission ────────────────────────────────────────────

#[expect(clippy::cast_lossless, clippy::too_many_lines)]
pub fn emit_expr(expr: &lir::Expr, lookups: &Lookups, cctx: &ContainerCtx, out: &mut Vec<Element>) {
    match &expr.kind {
        lir::ExprKind::Int(n) => out.push(Element::Value(InkValue::Integer(*n as i64))),
        lir::ExprKind::Float(f) => out.push(Element::Value(InkValue::Float(
            f.to_string().parse().unwrap_or(0.0),
        ))),
        lir::ExprKind::Bool(b) => out.push(Element::Value(InkValue::Bool(*b))),
        lir::ExprKind::Null => out.push(Element::Void),

        lir::ExprKind::String(s) => {
            out.push(Element::ControlCommand(ControlCommand::BeginStringEval));
            for part in &s.parts {
                match part {
                    lir::StringPart::Literal(t) => {
                        out.push(Element::Value(InkValue::String(t.clone())));
                    }
                    lir::StringPart::Interpolation(e) => {
                        out.push(ev());
                        emit_expr(e, lookups, cctx, out);
                        out.push(Element::ControlCommand(ControlCommand::Output));
                        out.push(end_ev());
                    }
                }
            }
            out.push(Element::ControlCommand(ControlCommand::EndStringEval));
        }

        lir::ExprKind::GetGlobal(id) => {
            let name = lookups.global_name(*id);
            out.push(Element::VariableReference(VariableReference {
                variable: name,
            }));
        }

        lir::ExprKind::GetTemp(_slot, name_id) => {
            let name = lookups.name(*name_id).to_string();
            out.push(Element::VariableReference(VariableReference {
                variable: name,
            }));
        }

        lir::ExprKind::VisitCount(id) => {
            let abs = lookups.container_path(*id);
            let path = cctx.compact_path(1, &abs);
            out.push(Element::ReadCount(ReadCountReference { variable: path }));
        }

        lir::ExprKind::DivertTarget(id) => {
            let path = lookups.container_path(*id);
            out.push(Element::Value(InkValue::DivertTarget(path)));
        }

        lir::ExprKind::ListLiteral { items, origins } => {
            let mut map = std::collections::HashMap::new();
            for &item_id in items {
                if let Some((qualified_name, ordinal)) = lookups.list_item_info(item_id) {
                    map.insert(qualified_name, ordinal as i64);
                }
            }
            let origin_names: Vec<String> = origins
                .iter()
                .filter_map(|&id| lookups.list_name(id))
                .collect();
            out.push(Element::Value(InkValue::List(InkList {
                items: map,
                origins: origin_names,
            })));
        }

        lir::ExprKind::Prefix(op, inner) => {
            emit_expr(inner, lookups, cctx, out);
            match op {
                brink_ir::PrefixOp::Negate => {
                    out.push(Element::NativeFunction(NativeFunction::Negate));
                }
                brink_ir::PrefixOp::Not => out.push(Element::NativeFunction(NativeFunction::Not)),
            }
        }

        lir::ExprKind::Infix(lhs, op, rhs) => {
            emit_expr(lhs, lookups, cctx, out);
            emit_expr(rhs, lookups, cctx, out);
            out.push(Element::NativeFunction(infix_to_native(*op)));
        }

        lir::ExprKind::Postfix(inner, op) => {
            // Postfix increment/decrement is compiled as a compound assignment pattern.
            // In expression context this is tricky — the reference compiler handles it
            // at the statement level. For now, emit the inner expression.
            emit_expr(inner, lookups, cctx, out);
            match op {
                brink_ir::PostfixOp::Increment => {
                    out.push(Element::Value(InkValue::Integer(1)));
                    out.push(Element::NativeFunction(NativeFunction::Add));
                }
                brink_ir::PostfixOp::Decrement => {
                    out.push(Element::Value(InkValue::Integer(1)));
                    out.push(Element::NativeFunction(NativeFunction::Subtract));
                }
            }
        }

        lir::ExprKind::Call { target, args } => {
            for arg in args {
                emit_call_arg(arg, lookups, cctx, out);
            }
            let abs = lookups.container_path(*target);
            let path = cctx.compact_path(1, &abs);
            out.push(Element::Divert(Divert::Function {
                conditional: false,
                path,
            }));
        }

        lir::ExprKind::CallExternal {
            target,
            args,
            arg_count,
        } => {
            for arg in args {
                emit_call_arg(arg, lookups, cctx, out);
            }
            let name = lookups.global_name(*target);
            out.push(Element::Divert(Divert::ExternalFunction {
                conditional: false,
                name,
                arg_count: u32::from(*arg_count),
            }));
        }

        lir::ExprKind::CallVariable { target, args } => {
            for arg in args {
                emit_call_arg(arg, lookups, cctx, out);
            }
            let name = lookups.global_name(*target);
            out.push(Element::Divert(Divert::FunctionVariable {
                conditional: false,
                path: name,
            }));
        }

        lir::ExprKind::CallVariableTemp { name, args, .. } => {
            for arg in args {
                emit_call_arg(arg, lookups, cctx, out);
            }
            let var_name = lookups.name(*name).to_string();
            out.push(Element::Divert(Divert::FunctionVariable {
                conditional: false,
                path: var_name,
            }));
        }

        lir::ExprKind::CallBuiltin { builtin, args } => {
            emit_builtin(*builtin, args, lookups, cctx, out);
        }
        lir::ExprKind::Fragment(stmts) => {
            out.push(Element::ControlCommand(ControlCommand::BeginStringEval));
            let (body, named) = emit_stmts(stmts, lookups, cctx);
            assert!(named.is_empty(), "fragment with named content");
            out.extend(body);
            out.push(Element::ControlCommand(ControlCommand::EndStringEval));
        }

        _ => panic!("unsupported expr"),
    }
}

fn emit_call_arg(
    arg: &lir::CallArg,
    lookups: &Lookups,
    cctx: &ContainerCtx,
    out: &mut Vec<Element>,
) {
    match arg {
        lir::CallArg::Value(e) => emit_expr(e, lookups, cctx, out),
        lir::CallArg::RefGlobal(id) => {
            let name = lookups.global_name(*id);
            out.push(Element::Value(InkValue::VariablePointer(name)));
        }
        lir::CallArg::RefTemp(_slot, name_id) => {
            let name = lookups.name(*name_id).to_string();
            out.push(Element::Value(InkValue::VariablePointer(name)));
        }
        lir::CallArg::RefProjection { .. } => panic!("unsupported ref projection"),
    }
}

// ─── Helpers ────────────────────────────────────────────────────────

fn ev() -> Element {
    Element::ControlCommand(ControlCommand::BeginLogicalEval)
}

fn end_ev() -> Element {
    Element::ControlCommand(ControlCommand::EndLogicalEval)
}

fn divert_target_path(target: &lir::DivertTarget, lookups: &Lookups) -> String {
    match target {
        lir::DivertTarget::Address(id) => lookups.container_path(*id),
        lir::DivertTarget::Variable(id) => lookups.global_name(*id),
        lir::DivertTarget::VariableTemp(_, name_id) => lookups.name(*name_id).to_owned(),
        lir::DivertTarget::Done => "done".to_string(),
        lir::DivertTarget::End => "end".to_string(),
    }
}

/// Compute the compact (shortest) path string, like inklecate's `CompactPathString`.
///
/// `source_container` is the dot-separated path of the container holding the
/// source object. `source_depth` is how many levels deeper the source is
/// (1 for a direct content element, 2 for an element inside a named child, etc.).
/// `target` is the absolute path of the target.
///
/// Returns the shorter of the relative (`.^...`) and absolute representations.
fn compact_path(source_container: &str, source_depth: usize, target: &str) -> String {
    if target.starts_with("@@") {
        return target.to_string();
    }
    let src_comps: Vec<&str> = if source_container.is_empty() {
        vec![]
    } else {
        source_container.split('.').collect()
    };
    let tgt_comps: Vec<&str> = if target.is_empty() {
        return target.to_string();
    } else {
        target.split('.').collect()
    };

    // Find length of shared prefix between source container and target.
    let min_len = src_comps.len().min(tgt_comps.len());
    let mut shared = 0;
    for i in 0..min_len {
        if src_comps[i] == tgt_comps[i] {
            shared = i + 1;
        } else {
            break;
        }
    }

    if shared == 0 {
        return target.to_string();
    }

    // Upward moves: from source object up to the shared ancestor.
    let ups = (src_comps.len() - shared) + source_depth;
    let downs = &tgt_comps[shared..];

    let mut parts = vec!["^"; ups];
    parts.extend_from_slice(downs);

    let relative = format!(".{}", parts.join("."));

    if relative.len() < target.len() {
        relative
    } else {
        target.to_string()
    }
}

fn infix_to_native(op: brink_ir::InfixOp) -> NativeFunction {
    match op {
        brink_ir::InfixOp::Add => NativeFunction::Add,
        brink_ir::InfixOp::Sub => NativeFunction::Subtract,
        brink_ir::InfixOp::Mul => NativeFunction::Multiply,
        brink_ir::InfixOp::Div => NativeFunction::Divide,
        brink_ir::InfixOp::Mod => NativeFunction::Modulo,
        brink_ir::InfixOp::Intersect => NativeFunction::Intersect,
        brink_ir::InfixOp::Eq => NativeFunction::Equal,
        brink_ir::InfixOp::NotEq => NativeFunction::NotEqual,
        brink_ir::InfixOp::Lt => NativeFunction::LessThan,
        brink_ir::InfixOp::Gt => NativeFunction::GreaterThan,
        brink_ir::InfixOp::LtEq => NativeFunction::LessThanEqual,
        brink_ir::InfixOp::GtEq => NativeFunction::GreaterThanEqual,
        brink_ir::InfixOp::And => NativeFunction::And,
        brink_ir::InfixOp::Or => NativeFunction::Or,
        brink_ir::InfixOp::Has => NativeFunction::Has,
        brink_ir::InfixOp::HasNot => NativeFunction::HasNot,
        brink_ir::InfixOp::Coalesce => panic!("unsupported coalesce"),
    }
}

fn emit_builtin(
    builtin: lir::BuiltinFn,
    args: &[lir::Expr],
    lookups: &Lookups,
    cctx: &ContainerCtx,
    out: &mut Vec<Element>,
) {
    match builtin {
        // TURNS_SINCE(-> target) → emit target divert value, then "turns" control command
        lir::BuiltinFn::TurnsSince => {
            for arg in args {
                emit_expr(arg, lookups, cctx, out);
            }
            out.push(Element::ControlCommand(ControlCommand::Turns));
        }
        // CHOICE_COUNT() → "choiceCnt" control command (no args)
        lir::BuiltinFn::ChoiceCount => {
            out.push(Element::ControlCommand(ControlCommand::ChoiceCount));
        }
        // TURNS() → "turn" control command (no args)
        lir::BuiltinFn::Turns => {
            out.push(Element::ControlCommand(ControlCommand::Turn));
        }
        _ => {
            for arg in args {
                emit_expr(arg, lookups, cctx, out);
            }
            out.push(Element::NativeFunction(builtin_to_native(builtin)));
        }
    }
}

fn builtin_to_native(b: lir::BuiltinFn) -> NativeFunction {
    match b {
        // These are handled specially by emit_builtin, but provide a fallback
        lir::BuiltinFn::TurnsSince
        | lir::BuiltinFn::ChoiceCount
        | lir::BuiltinFn::Turns
        | lir::BuiltinFn::Random => NativeFunction::Random,
        lir::BuiltinFn::SeedRandom => NativeFunction::SeedRandom,
        lir::BuiltinFn::CastToInt => NativeFunction::IntCast,
        lir::BuiltinFn::CastToFloat => NativeFunction::FloatCast,
        lir::BuiltinFn::Floor => NativeFunction::Floor,
        lir::BuiltinFn::Ceiling => NativeFunction::Ceiling,
        lir::BuiltinFn::Pow => NativeFunction::Pow,
        lir::BuiltinFn::Min => NativeFunction::Min,
        lir::BuiltinFn::Max => NativeFunction::Max,
        lir::BuiltinFn::ListCount => NativeFunction::ListCount,
        lir::BuiltinFn::ListMin => NativeFunction::ListMin,
        lir::BuiltinFn::ListMax => NativeFunction::ListMax,
        lir::BuiltinFn::ListAll => NativeFunction::ListAll,
        lir::BuiltinFn::ListInvert => NativeFunction::ListInvert,
        lir::BuiltinFn::ListRange => NativeFunction::Range,
        lir::BuiltinFn::ListRandom => NativeFunction::ListRandom2,
        lir::BuiltinFn::ListValue => NativeFunction::ListValue,
        lir::BuiltinFn::ListFromInt => NativeFunction::ListInt,
        lir::BuiltinFn::ReadCount => NativeFunction::ReadCount,
    }
}
