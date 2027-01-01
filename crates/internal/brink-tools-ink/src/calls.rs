//! Where a file calls something, and with what.

use brink_ir::source_tools::{Argument, CallSite};
use brink_syntax::SyntaxNode;
use brink_syntax::ast::{ArgList, AstNode as _, DivertTargetWithArgs, FunctionCall};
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

fn arguments(list: &ArgList) -> Vec<Argument> {
    list.args()
        .map(|arg| Argument {
            text: arg.syntax().text().to_string(),
            range: arg.syntax().text_range(),
        })
        // `( )` can hold an argument with nothing in it.
        .filter(|arg| !arg.text.trim().is_empty())
        .collect()
}
