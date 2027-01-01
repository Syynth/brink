//! The checks under strict types know what a call, a method call and an
//! operator give, so a mistake is caught however it is written (#3895).

#![allow(clippy::expect_used, clippy::unwrap_used)]

use brink_compiler::TypePolicy;
use brink_runtime::Step;

use super::operator_types::{brink, errors, ink, story};

const PRELUDE: &str = "struct P { n: int, f: float }
struct Box { first: fn(): bool, map: fn(fn(int): int): int }
struct Bag { a: Array<int> }
struct Hook { f: fn(int): int }
var g = 0
fn shout(x: string): string { return x; }
fn dbl(x: int): int { return x * 2; }
fn opt(x: int): Option<int> { return some(x); }
fn loud(x: int): int { g = g + 1; return x; }
fn loud_test(x: int): bool { g = g + 1; return x > 0; }
fn loud_order(x: int, y: int): int { g = g + 1; return x - y; }
fn quiet(x: int): int { return x + 1; }
fn yes(): bool { return true; }
fn apply(f: fn(int): int): int { return f(1); }
fn show(x: int) { g = x; }
";

/// A function with `body`, which `main` calls before it prints `g`.
fn program(body: &str) -> String {
    format!(
        "{PRELUDE}fn t(a: Array<int>, b: Array<int>, n: int, s: string, p: P): int {{\n  {body}\n  \
         return 0;\n}}\nflow main() {{\n  \
         {{t([7], [8], 3, \"s\", P {{ n: 1, f: 1 }})}} {{g}}\n  -> END\n}}\n"
    )
}

fn codes(body: &str) -> Vec<&'static str> {
    let found = errors(brink(&program(body)));
    found.iter().map(|(code, ..)| *code).collect()
}

/// Checks that each of `cases` gives exactly the errors listed.
fn check(cases: &[(&str, &[&str])]) {
    let wrong: Vec<String> = cases
        .iter()
        .filter(|(body, expected)| codes(body) != *expected)
        .map(|(body, expected)| {
            let found = errors(brink(&program(body)));
            format!("{body}\n    expected {expected:?}, found {found:?}")
        })
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What the story prints.
fn play(body: &str) -> String {
    let output = brink(&program(body)).expect("compiles");
    let mut story = story(&output);
    let mut text = String::new();
    for step in story.continue_maximally().expect("plays") {
        if let Step::Line(line) = step {
            text.push_str(&line.text);
        }
    }
    text.trim().to_owned()
}

#[test]
fn a_condition_that_is_an_option() {
    check(&[
        ("if first(a) { g = 1; }", &["E116"]),
        ("if a.first() { g = 1; }", &["E116"]),
        ("if !a.first() { g = 1; }", &["E116"]),
        ("while a.pop() { g = 1; }", &["E116"]),
        ("if opt(n) { g = 1; }", &["E116"]),
        ("if n.opt() { g = 1; }", &["E116"]),
        ("if p.n.opt() { g = 1; }", &["E116"]),
        ("if a.first() or b.first() { g = 1; }", &["E116"]),
        ("if a.first() == some(1) { g = 1; }", &[]),
        ("if a.first() as x { g = x; }", &[]),
        // These are vectors' own functions, and don't give an option.
        ("if min(n, 2) { g = 1; }", &["E063"]),
        ("if n.dbl() > 1 { g = 1; }", &[]),
    ]);
}

#[test]
fn unwrapping_what_is_not_an_option() {
    check(&[
        ("if len(a) as x { g = x; }", &["E147"]),
        ("if a.len() as x { g = x; }", &["E147"]),
        ("if dbl(n) as x { g = x; }", &["E147"]),
        ("if n.dbl() as x { g = x; }", &["E147"]),
        ("if n + 1 as x { g = x; }", &["E147"]),
    ]);
}

#[test]
fn the_fields_of_a_new_struct() {
    check(&[
        ("let q = P { n: string(n), f: 1 };", &["E071"]),
        ("let q = P { n: n.string(), f: 1 };", &["E071"]),
        ("let q = P { n: first(a), f: 1 };", &["E071"]),
        ("let q = P { n: a.first(), f: 1 };", &["E071"]),
        ("let q = P { n: n + \"x\", f: 1 };", &["E071"]),
        ("let q = P { n: n.dbl() + 1.5, f: 1 };", &["E071"]),
        ("let q = P { n: !true, f: 1 };", &["E071"]),
        ("let q = P { n: a.first() or 2, f: 1 };", &[]),
        ("let q = P { n: -n, f: -n };", &[]),
        ("let q = P { n: n.dbl() + 1, f: a.len() };", &[]),
        ("let q = P { n: \"a{n}\", f: 1 };", &["E071"]),
        ("let q = P { n: [n], f: 1 };", &["E071"]),
        ("let q = P { n: Map { \"a\": n }, f: 1 };", &["E071"]),
        ("let q = P { n: dbl, f: 1 };", &["E071"]),
        ("let q = P { n: |x: int| x, f: 1 };", &["E071"]),
        ("let q = Bag { a: [string(n)] };", &["E071"]),
        ("let q = Bag { a: [n, s] };", &["E071"]),
        ("let q = Bag { a: [n, a.len()] };", &[]),
        ("let q = Bag { a: [] };", &[]),
        ("let q = Bag { a: a.map(dbl) };", &[]),
        ("let q = Hook { f: dbl };", &[]),
        ("let q = Hook { f: shout };", &["E071"]),
        ("let q = Hook { f: |x: int| x + 1 };", &[]),
        ("let q = Hook { f: |x: int| s };", &["E071"]),
        ("let q = Hook { f: |x: string| 1 };", &["E071"]),
    ]);
}

#[test]
fn the_keys_of_a_new_map() {
    check(&[
        ("let m = Map { first(a): 1 };", &["E063"]),
        ("let m = Map { a.first(): 1 };", &["E063"]),
        ("let m = Map { a: 1 };", &["E063"]),
        ("let m = Map { none: 1 };", &["E063"]),
        ("let m = Map { n + 1.5: 1 };", &["E063"]),
        ("let m = Map { n: 1, s: 2, !true: 3 };", &[]),
        ("let m = Map { a.len(): 1, n.dbl(): 2 };", &[]),
        // An `E106` already, which is a warning.
        ("let m = Map { 1.5: 1 };", &[]),
    ]);
}

#[test]
fn a_default_for_an_option() {
    check(&[
        ("show(dbl(n) or 5);", &["E066"]),
        ("show(n.dbl() or 5);", &["E066"]),
        ("show(first(a) or \"x\");", &["E066"]),
        ("show(a.first() or \"x\");", &["E066"]),
        ("let z = first(a) or \"x\";", &["E066"]),
        ("let z = a.first() or \"x\";", &["E066"]),
        ("let z = n.dbl() or 5;", &["E066"]),
        ("show(a.first() or 5);", &[]),
    ]);
}

/// The compiler has to know that the default is an option too. If it doesn't,
/// `or` unwraps the option on its left.
#[test]
fn a_default_that_is_an_option_too() {
    for body in [
        "if first(a) or first(b) as x { g = x; }",
        "if a.first() or b.first() as x { g = x; }",
        "let z = a.first() or b.first(); if z as x { g = x; }",
        "if n.opt() or b.first() or opt(2) as x { g = x + 4; }",
    ] {
        assert_eq!(play(body), "0 7", "{body}");
    }
}

#[test]
fn a_callback_that_is_not_pure() {
    check(&[
        ("let z = map(a, loud);", &["E119"]),
        ("let z = a.map(loud);", &["E119"]),
        ("let z = filter(a, loud_test);", &["E119"]),
        ("let z = a.filter(loud_test);", &["E119"]),
        ("let z = fold(a, 0, loud_order);", &["E119"]),
        ("let z = a.fold(0, loud_order);", &["E119"]),
        ("let z = a.sorted_by(loud_order);", &["E119"]),
        ("let c = a; c.sort_by(loud_order);", &["E119"]),
        ("let q = Bag { a: a }; let z = q.a.map(loud);", &["E119"]),
        ("let z = a.map(quiet);", &[]),
        // These may change things.
        ("let z = a.map_each(loud);", &[]),
    ]);
}

#[test]
fn a_field_or_a_function_of_the_story_wins() {
    check(&[
        (
            "let k = Box { first: yes, map: apply }; if k.first() { g = 1; }",
            &[],
        ),
        (
            "let k = Box { first: yes, map: apply }; let z = k.map(loud);",
            &[],
        ),
    ]);
}

#[test]
fn gradual_types_are_not_checked() {
    let source = "VAR a = 0\n~ a = #[1]\n{first(a): x}\n~ temp z = P#{n: string(1)}\n-> END\n\
                  STRUCT P = #{n: int}\n";
    assert_eq!(errors(ink(source, TypePolicy::Gradual)), []);
}

/// Checks a program with `declarations` whose first line of text is `use_it`.
fn global(declarations: &str, use_it: &str) -> Vec<&'static str> {
    let native = declarations.starts_with("var") || declarations.starts_with("const");
    let found = if native {
        errors(brink(&format!(
            "flags moods = sad, happy\nconst K = 3\nconst S = \"a\"\nstruct P {{ n: int }}\n\
             {declarations}\nflow main() {{\n  {use_it}\n  -> END\n}}\n"
        )))
    } else {
        errors(ink(
            &format!(
                "LIST moods = sad, happy\nLIST other = happy, bored\nCONST K = 3\nCONST S = \"a\"\n\
                 {declarations}\n{use_it}\n-> END\n"
            ),
            TypePolicy::Strict,
        ))
    };
    found.iter().map(|(code, ..)| *code).collect()
}

/// A name in a variable's first value is looked up (#3887).
#[test]
fn a_global_that_starts_with_a_name() {
    let cases: [(&str, &str, &[&str]); 25] = [
        ("VAR m = sad", "{m == 2: x}", &["E063"]),
        ("VAR m = moods.sad", "{m == 2: x}", &["E063"]),
        ("VAR m = sad", "{m == sad: x}", &[]),
        ("VAR m = K", "{m == S: x}", &["E063"]),
        ("VAR m = K + 1", "{m == S: x}", &["E063"]),
        ("VAR m = -K", "{m == S: x}", &["E063"]),
        ("CONST C = K\nVAR m = C", "{m == S: x}", &["E063"]),
        ("VAR m = L\nCONST L = K", "{m == S: x}", &["E063"]),
        ("VAR m = K", "{m == 2: x}", &[]),
        ("VAR m = K", "~ m = 5", &[]),
        ("VAR m = K", "~ m = S", &["E063"]),
        ("VAR m: int = sad", "x", &["E063"]),
        ("VAR m: int = S", "x", &["E063"]),
        ("VAR m: int = K + 0.5", "x", &["E063"]),
        ("VAR m: float = K", "x", &[]),
        ("VAR m: List<moods> = sad", "x", &[]),
        ("CONST m: int = S", "x", &["E063"]),
        // A list item that two lists have.
        ("VAR m = moods.happy", "{m == 2: x}", &["E063"]),
        ("var m = sad", "{if m == 2: x}", &["E063"]),
        ("var m = K", "{if m == S: x}", &["E063"]),
        ("var m: int = S", "x", &["E063"]),
        ("var m = [K]", "{if m == S: x}", &["E063"]),
        ("var m: Array<string> = [K]", "x", &["E063"]),
        ("var m = P { n: S }", "x", &["E071"]),
        ("var m = P { n: K }", "x", &[]),
    ];
    let wrong: Vec<String> = cases
        .iter()
        .filter(|(decl, use_it, expected)| global(decl, use_it) != *expected)
        .map(|(decl, use_it, expected)| {
            let found = global(decl, use_it);
            format!("{decl} / {use_it}: expected {expected:?}, found {found:?}")
        })
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Two constants that start with each other have no type, and the compiler
/// doesn't look for one forever.
#[test]
fn constants_that_start_with_each_other() {
    let source = "CONST A = B\nCONST B = A\nVAR m = A\n{m}\n-> END\n";
    let _ = errors(ink(source, TypePolicy::Strict));
    // Each of these is used twice, which must not take 2^40 steps.
    let constants: Vec<String> = (1..40)
        .map(|n| format!("CONST C{n} = C{0} + C{0}", n - 1))
        .collect();
    let source = format!(
        "CONST C0 = 1\n{}\nVAR m = C39\n{{m == \"a\": x}}\n-> END\n",
        constants.join("\n")
    );
    let found = errors(ink(&source, TypePolicy::Strict));
    assert_eq!(found.len(), 1, "{found:?}");
}
