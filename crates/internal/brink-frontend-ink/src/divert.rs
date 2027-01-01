//! Divert lowering phase.
//!
//! Handles all divert variants: simple diverts, tunnel calls, tunnel
//! returns (onwards), thread starts, and the various path forms
//! (named path, `DONE`, `END`).

use brink_syntax::ast::{self, AstNode};

use brink_ir::provenance::NodeClass;
use brink_ir::{
    DiagnosticCode, Divert, DivertPath, DivertTarget, Expr, Return, ReturnKind, Stmt, ThreadStart,
    TunnelCall,
};

use super::context::{LowerScope, LowerSink, Lowered};
use super::expr::LowerExpr;
use super::helpers::lower_path;

// ─── Trait definition ───────────────────────────────────────────────

/// Extension trait for lowering divert-related AST nodes.
pub trait LowerDivert {
    /// Two statements for `-> a -> b`: a tunnel call, then a divert.
    fn lower_divert(&self, scope: &LowerScope, sink: &mut impl LowerSink) -> Lowered<Vec<Stmt>>;
}

/// The diverts at the end of a line, among its children. There are two in
/// `-> tunnel ->->`: the call, then the return.
pub fn lower_line_diverts(
    line: &brink_syntax::SyntaxNode,
    scope: &LowerScope,
    sink: &mut impl LowerSink,
) -> Vec<Stmt> {
    line.children()
        .filter_map(ast::DivertNode::cast)
        .filter_map(|divert| divert.lower_divert(scope, sink).ok())
        .flatten()
        .collect()
}

// ─── DivertNode ─────────────────────────────────────────────────────

impl LowerDivert for ast::DivertNode {
    fn lower_divert(&self, scope: &LowerScope, sink: &mut impl LowerSink) -> Lowered<Vec<Stmt>> {
        let range = self.syntax().text_range();

        // `-> target`, or `-> a -> b`. Without an arrow at the end, only the
        // targets before the last are tunnels, and the story doesn't come
        // back from the last one (#3889).
        if let Some(simple) = self.simple_divert() {
            let mut tunnels: Vec<DivertTarget> = simple
                .targets()
                .filter_map(|t| lower_divert_target_with_args(&t, scope, sink))
                .collect();
            let Some(target) = tunnels.pop() else {
                return Err(sink.diagnose(range, DiagnosticCode::E012));
            };
            let mut stmts = Vec::new();
            if !tunnels.is_empty() {
                stmts.push(Stmt::TunnelCall(TunnelCall {
                    ptr: scope.prov(NodeClass::TunnelCall, self.syntax()),
                    targets: tunnels,
                }));
            }
            stmts.push(Stmt::Divert(Divert {
                ptr: Some(scope.prov(NodeClass::Divert, self.syntax())),
                target,
            }));
            return Ok(stmts);
        }

        lower_thread_or_tunnel(self, scope, sink).map(|stmt| vec![stmt])
    }
}

/// Everything but [`ast::SimpleDivert`], each of which is one statement.
fn lower_thread_or_tunnel(
    node: &ast::DivertNode,
    scope: &LowerScope,
    sink: &mut impl LowerSink,
) -> Lowered<Stmt> {
    let range = node.syntax().text_range();

    // Thread start: `<- target`
    if let Some(thread) = node.thread_start() {
        // The parser always creates a PATH node (empty on error + E037),
        // so lower_thread_target always returns Some (lane-A audit, #709:
        // E013 is unreachable).
        match lower_thread_target(&thread, scope, sink) {
            Some(ts) => return Ok(Stmt::ThreadStart(ts)),
            None => unreachable!("parser guarantees PATH node in ThreadStart"),
        }
    }

    // Tunnel call: `-> target ->`
    if let Some(tunnel) = node.tunnel_call() {
        let targets: Vec<DivertTarget> = tunnel
            .targets()
            .filter_map(|t| lower_divert_target_with_args(&t, scope, sink))
            .collect();
        if !targets.is_empty() {
            return Ok(Stmt::TunnelCall(TunnelCall {
                ptr: scope.prov(NodeClass::TunnelCall, node.syntax()),
                targets,
            }));
        }
        return Err(sink.diagnose(range, DiagnosticCode::E012));
    }

    // Tunnel onwards: `->->` (with optional target/chained tunnel)
    if let Some(tunnel_onwards) = node.tunnel_onwards() {
        let onwards_targets: Vec<DivertTarget> = tunnel_onwards
            .targets()
            .filter_map(|t| lower_divert_target_with_args(&t, scope, sink))
            .collect();

        if let Some(tc) = tunnel_onwards.tunnel_call() {
            // `->-> A -> B` — chained tunnel call through onwards target
            let mut targets = onwards_targets;
            targets.extend(
                tc.targets()
                    .filter_map(|t| lower_divert_target_with_args(&t, scope, sink)),
            );
            if !targets.is_empty() {
                return Ok(Stmt::TunnelCall(TunnelCall {
                    ptr: scope.prov(NodeClass::TunnelCall, node.syntax()),
                    targets,
                }));
            }
        } else if let Some(target) = onwards_targets.into_iter().next() {
            // `->-> B` — tunnel return with divert override.
            match &target.path {
                DivertPath::Path(path) => {
                    return Ok(Stmt::Return(Return {
                        ptr: Some(scope.prov(NodeClass::Return, node.syntax())),
                        kind: ReturnKind::TunnelRedirect,
                        value: Some(Expr::DivertTarget(path.clone())),
                        onwards_args: target.args,
                    }));
                }
                DivertPath::Done => {
                    return Ok(Stmt::Divert(Divert {
                        ptr: Some(scope.prov(NodeClass::Divert, node.syntax())),
                        target: DivertTarget {
                            path: DivertPath::Done,
                            args: Vec::new(),
                        },
                    }));
                }
                DivertPath::End => {
                    return Ok(Stmt::Divert(Divert {
                        ptr: Some(scope.prov(NodeClass::Divert, node.syntax())),
                        target: DivertTarget {
                            path: DivertPath::End,
                            args: Vec::new(),
                        },
                    }));
                }
            }
        }

        // Bare `->->` with no targets — tunnel return
        return Ok(Stmt::Return(Return {
            ptr: Some(scope.prov(NodeClass::Return, node.syntax())),
            kind: ReturnKind::TunnelRedirect,
            value: None,
            onwards_args: Vec::new(),
        }));
    }

    Err(sink.diagnose(range, DiagnosticCode::E012))
}

// ─── Helpers ────────────────────────────────────────────────────────

fn lower_thread_target(
    thread: &ast::ThreadStart,
    scope: &LowerScope,
    sink: &mut impl LowerSink,
) -> Option<ThreadStart> {
    let ast_path = thread.target()?;
    let path = lower_path(&ast_path);

    let args: Vec<Expr> = thread.arg_list().map_or_default(|al| {
        al.args()
            .filter_map(|a| a.lower_expr(scope, sink).ok())
            .collect()
    });

    Some(ThreadStart {
        ptr: scope.prov(NodeClass::ThreadStart, thread.syntax()),
        target: DivertTarget {
            path: DivertPath::Path(path),
            args,
        },
    })
}

pub fn lower_divert_target_with_args(
    t: &ast::DivertTargetWithArgs,
    scope: &LowerScope,
    sink: &mut impl LowerSink,
) -> Option<DivertTarget> {
    let path = lower_divert_path(t, scope, sink)?;
    let args: Vec<Expr> = t.arg_list().map_or_default(|al| {
        al.args()
            .filter_map(|a| a.lower_expr(scope, sink).ok())
            .collect()
    });
    Some(DivertTarget { path, args })
}

fn lower_divert_path(
    t: &ast::DivertTargetWithArgs,
    _scope: &LowerScope,
    _sink: &mut impl LowerSink,
) -> Option<DivertPath> {
    if t.done_kw().is_some() {
        return Some(DivertPath::Done);
    }
    if t.end_kw().is_some() {
        return Some(DivertPath::End);
    }
    let ast_path = t.path()?;
    let path = lower_path(&ast_path);
    Some(DivertPath::Path(path))
}
