//! #3853: a variable of a block, a loop or a lambda hides a global only where
//! it is visible. Before its `let` and after its block, the name is the global.

#![allow(clippy::expect_used)]

use std::sync::atomic::{AtomicU32, Ordering};

use brink_compiler::{Dialect, OptionOverrides};
use brink_runtime::{DotNetRng, Step, Story};

/// Compile `source` and play it to the end. Lines are joined with `|`.
fn play(entry: &str, source: &str) -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "brink-issue-3853-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).expect("create the fixture directory");
    let path = dir.join(entry);
    std::fs::write(&path, source).expect("write the fixture");
    let options = OptionOverrides {
        dialect: Some(Dialect::Brink),
        ..OptionOverrides::default()
    };
    let result = brink_compiler::compile_path_with_options(&path, options);
    std::fs::remove_dir_all(&dir).expect("remove the fixture directory");
    assert!(result.is_ok(), "{:?} for:\n{source}", result.err());
    let data = result.expect("just asserted above").data;
    let (program, line_tables) = brink_runtime::link(&data).expect("links");
    let mut story = Story::<DotNetRng>::new(std::sync::Arc::new(program), line_tables);
    let steps = story.continue_maximally();
    assert!(steps.is_ok(), "{:?} for:\n{source}", steps.err());
    let lines: Vec<String> = steps
        .expect("just asserted above")
        .into_iter()
        .filter_map(|step| match step {
            Step::Line(line) => Some(line.text.trim().to_owned()),
            _ => None,
        })
        .collect();
    lines.join("|")
}

const DECLARATIONS: &str = "\
struct Bag {
  n: int,
  items: Array<int>,
}
var hp = 7
var bag = Bag { n: 3, items: [4] }
fn total(b: Bag): int {
  return b.n;
}
fn bump(ref r: int) {
  r = r + 1;
}
";

/// What `fn q` returns, then the globals after it.
fn after(body: &str) -> String {
    play(
        "main.brink",
        &format!(
            "{DECLARATIONS}fn q(x: int): int {{\n{body}\n}}\nflow main() {{\n  \
             {{q(5)}} {{hp}} {{bag.n}} {{bag.items}}\n  -> END\n}}\n"
        ),
    )
}

#[test]
fn a_global_can_be_used_after_a_block_with_a_variable_of_the_same_name() {
    for (label, body, expected) in [
        ("read", "if x > 2 { let hp = 1; }\nreturn hp;", "7 7 3 [4]"),
        (
            "write",
            "if x > 2 { let hp = 1; hp = 2; }\nhp = hp + 1;\nreturn hp;",
            "8 8 3 [4]",
        ),
        (
            "loop",
            "let sum = 0;\nfor hp in [1, 2] { sum = sum + hp; }\nreturn sum + hp;",
            "10 7 3 [4]",
        ),
        (
            "lambda parameter",
            "let f = |hp: int|: int hp + 1;\nreturn f(1) + hp;",
            "9 7 3 [4]",
        ),
        (
            "inside another lambda",
            "if x > 2 { let hp = 1; }\nlet f = |y: int|: int y + hp;\nreturn f(1);",
            "8 7 3 [4]",
        ),
        (
            "field",
            "if x > 2 { let bag = 1; }\nbag.n = bag.n + 1;\nreturn bag.n;",
            "4 7 4 [4]",
        ),
        (
            "mutator",
            "if x > 2 { let bag = 1; }\npush(bag.items, 5);\nreturn len(bag.items);",
            "2 7 3 [4, 5]",
        ),
        (
            "method",
            "if x > 2 { let bag = 1; }\nreturn bag.total();",
            "3 7 3 [4]",
        ),
        (
            "ref argument",
            "if x > 2 { let hp = 1; }\nbump(hp);\nreturn hp;",
            "8 8 3 [4]",
        ),
        (
            "interpolation",
            "if x > 2 { let hp = 1; }\nlet s = \"{hp}\";\nreturn len(s);",
            "1 7 3 [4]",
        ),
    ] {
        assert_eq!(after(body), expected, "{label}");
    }
}

#[test]
fn a_global_can_be_used_before_the_let_of_the_same_name() {
    for (label, body, expected) in [
        (
            "in a block",
            "if x > 2 { let a = hp; let hp = 2; return a + hp; }\nreturn 0;",
            "9 7 3 [4]",
        ),
        (
            "in its own `let`",
            "if x > 2 { let hp = hp + 1; return hp; }\nreturn 0;",
            "8 7 3 [4]",
        ),
        (
            "at the top of the function",
            "let hp = hp + 1;\nreturn hp;",
            "8 7 3 [4]",
        ),
        (
            "written first",
            "hp = 3;\nlet hp = 2;\nreturn hp;",
            "2 3 3 [4]",
        ),
    ] {
        assert_eq!(after(body), expected, "{label}");
    }
}

/// The same name for a function value, a knot and a built-in function.
#[test]
fn other_names_come_back_after_the_block_too() {
    assert_eq!(
        play(
            "main.brink",
            "fn four(): int { return 4; }\n\
             fn q(x: int): int {\n\
             if x > 2 { let four = 1; let len = 2; }\n\
             let f = four;\n\
             return f() + four() + len([1]);\n\
             }\n\
             flow main() {\n  ~{ let camp = 1; }\n  {q(5)}\n  -> camp\n}\n\
             flow camp() {\n  At camp.\n  -> END\n}\n"
        ),
        "9|At camp."
    );
}

#[test]
fn an_ink_block_temp_hides_a_global_only_in_its_block() {
    assert_eq!(
        play(
            "main.ink",
            "VAR hp = 7\n-> k\n=== k ===\n~ {\n  temp a = hp\n  temp hp = a + 1\n  hp = hp + 1\n}\n\
             {hp}\n~ hp = hp + 1\n{hp}\n-> END\n"
        ),
        "7|8"
    );
}

/// An ink `~ temp` belongs to its knot, not to a block. A nested block doesn't
/// end it.
#[test]
fn an_ink_knot_temp_hides_a_global_in_the_whole_knot() {
    assert_eq!(
        play(
            "main.ink",
            "VAR hp = 7\n-> k\n=== k ===\n~ temp hp = 2\n~ {\n  temp hp = 3\n}\n\
             {hp}\n-> l\n=== l ===\n{hp}\n-> END\n"
        ),
        "2|7"
    );
}
