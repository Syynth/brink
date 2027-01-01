//! Where a file calls something, and with what.

use brink_ir::source_tools::{Argument, Arguments, CallSite};
use brink_syntax_native::ast::{ArgList, AstNode as _, CallExpr, DivertTarget, Path, Splice};
use brink_syntax_native::{SyntaxKind, SyntaxNode};
use rowan::{GreenNode, NodeOrToken, TextRange, TextSize};

pub(crate) fn calls(tree: &GreenNode, range: TextRange) -> Vec<CallSite> {
    SyntaxNode::new_root(tree.clone())
        .descendants()
        .filter(|node| node.text_range().intersect(range).is_some())
        .filter_map(|node| call(&node))
        .collect()
}

fn call(node: &SyntaxNode) -> Option<CallSite> {
    let (path, args) = if let Some(call) = CallExpr::cast(node.clone()) {
        (call.callee()?, call.arg_list())
    } else {
        let target = DivertTarget::cast(node.clone())?;
        (target.path()?, target.call_args())
    };
    Some(CallSite {
        callee: dotted(&path),
        name: path.range(),
        args: args.as_ref().map_or_default(arguments),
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
    let (path, args) = if let Some(call) = CallExpr::cast(node.clone()) {
        (call.callee()?, call.arg_list()?)
    } else if let Some(target) = DivertTarget::cast(node.clone()) {
        (target.path()?, target.call_args()?)
    } else {
        let splice = Splice::cast(node.clone())?;
        (splice.path()?, splice.arg_list()?)
    };
    let parenthesis = |kind| {
        args.syntax()
            .children_with_tokens()
            .filter_map(NodeOrToken::into_token)
            .filter(|token| token.kind() == kind)
            .last()
            .map(|token| token.text_range())
    };
    (path.range() == callee).then_some(Arguments {
        list: arguments(&args),
        range: TextRange::new(
            parenthesis(SyntaxKind::L_PAREN)?.end(),
            parenthesis(SyntaxKind::R_PAREN)?.start(),
        ),
    })
}

fn dotted(path: &Path) -> String {
    path.segments()
        .map(|segment| segment.text().to_owned())
        .collect::<Vec<_>>()
        .join(".")
}

fn arguments(list: &ArgList) -> Vec<Argument> {
    list.syntax()
        .children()
        .map(|arg| Argument {
            text: arg.text().to_string(),
            range: arg.text_range(),
        })
        .filter(|arg| !arg.text.trim().is_empty())
        .collect()
}
