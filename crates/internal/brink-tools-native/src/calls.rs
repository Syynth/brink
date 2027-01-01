//! Where a file calls something, and with what.

use brink_ir::source_tools::{Argument, CallSite};
use brink_syntax_native::SyntaxNode;
use brink_syntax_native::ast::{ArgList, AstNode as _, CallExpr, DivertTarget, Path};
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
