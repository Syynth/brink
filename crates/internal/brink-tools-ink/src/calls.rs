//! Where a file calls something, and with what.

use brink_ir::source_tools::{Argument, Arguments, CallSite};
use brink_syntax::ast::{
    ArgList, AstNode as _, DivertTargetWithArgs, Expr, FnLiteral, FunctionCall, ThreadStart,
};
use brink_syntax::{SyntaxKind, SyntaxNode};
use rowan::{GreenNode, NodeOrToken, TextRange, TextSize};

pub(crate) fn calls(tree: &GreenNode, range: TextRange) -> Vec<CallSite> {
    SyntaxNode::new_root(tree.clone())
        .descendants()
        .filter(|node| node.text_range().intersect(range).is_some())
        .filter_map(|node| call(&node))
        .collect()
}

fn call(node: &SyntaxNode) -> Option<CallSite> {
    let (callee, name, args) = if let Some(call) = FunctionCall::cast(node.clone()) {
        let name = call.identifier()?.syntax().text_range();
        (call.name()?, name, call.arg_list())
    } else {
        let target = DivertTargetWithArgs::cast(node.clone())?;
        let path = target.path()?;
        (
            path.full_name(),
            path.syntax().text_range(),
            target.arg_list(),
        )
    };
    Some(CallSite {
        callee,
        name,
        args: args.as_ref().map_or_default(arguments),
        // `()` has no list of arguments in the tree.
        inside: node
            .descendants_with_tokens()
            .filter_map(NodeOrToken::into_token)
            .find(|token| token.text() == "(")
            .map(|token| token.text_range().start() + TextSize::from(1)),
    })
}

/// What is written after the name at `callee`.
pub(crate) fn arguments_after(tree: &GreenNode, callee: TextRange) -> Option<Arguments> {
    SyntaxNode::new_root(tree.clone())
        .covering_element(callee)
        .ancestors()
        .find_map(|node| after(&node, callee))
}

fn after(node: &SyntaxNode, callee: TextRange) -> Option<Arguments> {
    let token = |kind| {
        node.children_with_tokens()
            .filter_map(NodeOrToken::into_token)
            .filter(|token| token.kind() == kind)
            .last()
            .map(|token| token.text_range())
    };
    let close = || Some(token(SyntaxKind::R_PAREN)?.start());
    if let Some(literal) = FnLiteral::cast(node.clone()) {
        let is_target = literal.target()?.syntax().text_range() == callee;
        return is_target.then_some(Arguments {
            list: literal.args().map(|arg| argument(&arg)).collect(),
            range: TextRange::new(callee.end(), close()?),
        });
    }
    let (name, args) = if let Some(call) = FunctionCall::cast(node.clone()) {
        let name = call.identifier()?.syntax().text_range();
        (name, call.arg_list())
    } else if let Some(target) = DivertTargetWithArgs::cast(node.clone()) {
        (target.path()?.syntax().text_range(), target.arg_list())
    } else {
        let thread = ThreadStart::cast(node.clone())?;
        (thread.target()?.syntax().text_range(), thread.arg_list())
    };
    (name == callee).then_some(Arguments {
        list: args.as_ref().map_or_default(arguments),
        range: TextRange::new(token(SyntaxKind::L_PAREN)?.end(), close()?),
    })
}

fn arguments(list: &ArgList) -> Vec<Argument> {
    list.args()
        .map(|arg| argument(&arg))
        // `( )` can hold an argument with nothing in it.
        .filter(|arg| !arg.text.trim().is_empty())
        .collect()
}

fn argument(arg: &Expr) -> Argument {
    Argument {
        text: arg.syntax().text().to_string(),
        range: arg.syntax().text_range(),
    }
}
