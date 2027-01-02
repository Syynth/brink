//! A `{`, `(` or `[` without the token that closes it (#3942).

use super::assert_lossless;
use crate::SyntaxKind::{
    CONST_DECL, FLOW_DECL, FN_DECL, IDENT, SCENE_STITCH, SCENE_TITLE, STRUCT_DECL, VAR_DECL,
};
use crate::SyntaxNode;
use crate::parser::parse;

/// The declarations in `source`, each with a `>` for every one around it.
fn outline(source: &str) -> Vec<String> {
    let is_named = |node: &SyntaxNode| {
        matches!(
            node.kind(),
            FLOW_DECL | FN_DECL | VAR_DECL | CONST_DECL | STRUCT_DECL | SCENE_STITCH
        )
    };
    let root = assert_lossless(source).syntax();
    root.descendants()
        .filter(is_named)
        .map(|node| {
            let depth = node.ancestors().skip(1).filter(is_named).count();
            let name = if node.kind() == SCENE_STITCH {
                let title = node.descendants().find(|node| node.kind() == SCENE_TITLE);
                title.map(|title| title.text().to_string())
            } else {
                let mut tokens = node.children_with_tokens();
                let name = tokens.find(|token| token.kind() == IDENT);
                name.map(|name| name.to_string())
            };
            ">".repeat(depth) + name.unwrap_or_default().trim()
        })
        .collect()
}

/// What someone may have typed so far.
const HALF_TYPED: &[&str] = &[
    "{if x:",
    "{if x: yes",
    "{match x {",
    "{match x { 1 => {",
    "{& a|",
    "{&\n- first",
    "{",
    "{x",
    "{?",
    "{?\n* {if x",
    "{?\n* a [b",
    "{?\n* a {\nyes",
    "~ foo(",
    "~ foo(\"",
    "~ foo(1,",
    "~ y = [",
    "~ y = [1,",
    "~ y = Point { x:",
    "~ let y: Map<",
    "~ if x {",
    "~ if x {\ny = 1;",
    "~ while x {",
    "~ for i in xs {",
    "@[a(",
    "flow g(",
    "flow g(a: Map<",
    "flow g() {",
    "fn g(",
    "fn g() {",
    "fn g() {\nif x {",
    "struct S {",
    "struct S { x: int,",
    "extern fn g(",
    "use a::{b,",
];

/// What's typed in a flow doesn't take in the flow after it, or move it
/// somewhere else.
#[test]
fn a_declaration_ends_what_is_open_above_it() {
    for typed in HALF_TYPED {
        for indent in ["", "  "] {
            let source = format!(
                "var a = 1\nflow b() {{\n  Hi.\n{indent}{typed}\n}}\n\nflow c() {{\n  \
                 flow d() {{\n    Hi.\n  }}\n  flow e() {{\n  }}\n}}\nfn f() {{\n}}\n\
                 struct P {{ x: int }}\n"
            );
            let outline = outline(&source);
            for name in ["a", "b", "c", ">d", ">e", "f", "P"] {
                assert!(
                    outline.iter().any(|it| it == name),
                    "{name}: {outline:?}\n{source}"
                );
            }
        }
    }
}

#[test]
fn so_it_does_at_the_top_of_a_file() {
    for typed in HALF_TYPED {
        let source = format!("{typed}\nflow c() {{\n  flow d() {{\n  }}\n}}\nvar e = 1\n");
        let outline = outline(&source);
        for name in ["c", ">d", "e"] {
            assert!(
                outline.iter().any(|it| it == name),
                "{name}: {outline:?}\n{source}"
            );
        }
    }
}

/// `if x {` takes the `}` of `b`, and `c` has to stay out of `b` still.
#[test]
fn indentation_decides_where_a_declaration_belongs() {
    let source = "flow b() {\n  {if x:\n  flow in_b() {\n  }\n}\nflow c() {\n}\n";
    assert_eq!(outline(source), ["b", ">in_b", "c"]);
}

/// Without an error, the braces are all there is to go by.
#[test]
fn indentation_means_nothing_in_a_file_without_errors() {
    let source = "flow b() {\nHi.\nflow c() {\n}\n  }\n  flow d() {\n }\n";
    assert_eq!(parse(source).errors(), []);
    assert_eq!(outline(source), ["b", ">c", "d"]);
}

#[test]
fn comments_and_annotations_stay_with_their_declaration() {
    let source =
        "flow b() {\n  {if x:\n}\n\n/// About c.\n@[was(d)]\n@[effects(pure)]\nflow c() {\n}\n";
    assert_eq!(outline(source), ["b", "c"]);
    let root = parse(source).syntax();
    let b = root.children().next().expect("has b");
    assert_eq!(b.text().to_string(), "flow b() {\n  {if x:\n}");
}

/// Scenes don't have to be indented in the flow they are in.
#[test]
fn a_scene_ends_what_is_open_in_the_one_above_it() {
    for (a, b) in [("", ""), ("  ", "  "), ("", "  ")] {
        let source = format!(
            "flow main() {{\n{a}INT. KITCHEN\n{b}Hi.\n{b}{{if x:\n{a}INT. HALL\n{b}Hi.\n}}\nflow c() {{\n}}\n"
        );
        assert_eq!(
            outline(&source),
            ["main", ">INT. KITCHEN", ">INT. HALL", "c"],
            "{source}"
        );
    }
}

fn errors(source: &str) -> Vec<(String, usize)> {
    let parsed = parse(source);
    let errors = parsed.errors().iter();
    errors
        .map(|error| (error.message.clone(), usize::from(error.range.start())))
        .collect()
}

#[test]
fn the_error_is_where_the_open_one_starts() {
    for (source, open, start) in [
        ("flow b() {\n  {if x:\n  Hi.\n}\nflow c() {\n}\n", "{", 13),
        ("flow b() {\n  flow c() {\n  {if x:\n  }\n}\n", "{", 22),
        ("flow b() {\n  Hi.\n", "{", 9),
        ("module b {\n  var x = 1\n", "{", 9),
        ("struct S {\n  x: int,\nflow c() {\n}\n", "{", 9),
        ("flow b(\nflow c() {\n}\n", "(", 6),
        ("@[was(a\nflow c() {\n}\n", "(", 5),
    ] {
        let error = (format!("this `{open}` is never closed"), start);
        assert!(
            errors(source).contains(&error),
            "{:?}\n{source}",
            errors(source)
        );
    }
}
