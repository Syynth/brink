//! Mistakes that used to compile without a message, and then printed the wrong
//! thing, lost a change or stopped the story.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::atomic::{AtomicU32, Ordering};

use brink_compiler::{CompileError, CompileOutput, Dialect, OptionOverrides, TypePolicy};

fn ink(source: &str, types: TypePolicy) -> Result<CompileOutput, CompileError> {
    let options = OptionOverrides {
        dialect: Some(Dialect::Brink),
        types: Some(types),
        ..OptionOverrides::default()
    };
    brink_compiler::compile_with_options("main.ink", |_| Ok(source.to_owned()), options)
}

fn brink(source: &str) -> Result<CompileOutput, CompileError> {
    static NEXT: AtomicU32 = AtomicU32::new(0);

    let options = OptionOverrides {
        types: Some(TypePolicy::Strict),
        ..OptionOverrides::default()
    };
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("brink-silent-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let main = dir.join("main.brink");
    std::fs::write(&main, source).unwrap();
    let result = brink_compiler::compile_path_with_options(&main, options);
    std::fs::remove_dir_all(&dir).ok();
    result
}

/// Each error's code and the source it points at.
fn errors(source: &str, result: Result<CompileOutput, CompileError>) -> Vec<(&str, &str)> {
    match result {
        Ok(_) => Vec::new(),
        Err(CompileError::Diagnostics(diags)) => diags
            .iter()
            .filter(|d| d.severity == brink_ir::Severity::Error)
            .map(|d| (d.code.as_str(), &source[std::ops::Range::from(d.range)]))
            .collect(),
        Err(other) => {
            assert_eq!(other.to_string(), "", "{source}");
            Vec::new()
        }
    }
}

fn play(output: &CompileOutput) -> String {
    let (program, tables) = brink_runtime::link(&output.data).expect("links");
    let mut story =
        brink_runtime::Story::<brink_runtime::DotNetRng>::new(std::sync::Arc::new(program), tables);
    let steps = story.continue_maximally().expect("plays");
    let lines = steps.iter().filter_map(|step| match step {
        brink_runtime::Step::Line(line) => Some(line.text.as_str()),
        _ => None,
    });
    lines.collect()
}

/// #2130, #2024: an argument is compared with its parameter's type wherever it
/// is written, not only in a call.
#[test]
fn an_argument_of_the_wrong_type_is_an_error_in_a_divert_too() {
    let knot = "=== t(x: int) ===\n{x + 1}\n";
    for (divert, end) in [
        ("-> t(ARG)", "-> END"),
        ("{true: -> t(ARG)}\n-> END", "-> END"),
        ("* [go] -> t(ARG)", "-> END"),
        ("-> t(ARG) ->\n-> END", "->->"),
        ("<- t(ARG)\n-> END", "-> DONE"),
        ("~ temp g = #fn(add, ARG)\n{g(2)}\n-> END", "-> END"),
    ] {
        let add = "=== function add(x: int, y: int): int ===\n~ return x + y\n";
        let source = |arg: &str| format!("{}\n{knot}{end}\n{add}", divert.replace("ARG", arg));
        let name = if divert.contains("add") { "add" } else { "t" };

        let wrong = source("\"a\"");
        let found = errors(&wrong, ink(&wrong, TypePolicy::Strict));
        assert_eq!(found, [("E063", name)], "{wrong}");
        assert!(ink(&wrong, TypePolicy::Gradual).is_ok(), "{wrong}");

        let right = source("4");
        assert_eq!(errors(&right, ink(&right, TypePolicy::Strict)), []);
    }

    let native = "flow main() {\n  -> t(\"a\")\n}\nflow t(x: int) {\n  {x + 1}\n}\n";
    assert_eq!(errors(native, brink(native)), [("E063", "t")]);
}

/// A local's type and the parameter's disagreeing is one mistake, and `int`
/// may stand for `float`.
#[test]
fn a_divert_argument_follows_the_rules_of_a_call() {
    let knot = "=== t(x: float) ===\n{x + 1.5}\n-> END\n";
    let local = format!("~ temp s = \"a\"\n-> t(s)\n{knot}");
    let found = errors(&local, ink(&local, TypePolicy::Strict));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "E066");

    let widened = format!("-> t(1)\n{knot}");
    let output = ink(&widened, TypePolicy::Strict).expect("compiles");
    assert_eq!(play(&output), "2.5\n");
}

/// An index that would stop the story whatever the array or map holds.
#[test]
fn an_index_of_the_wrong_type_is_an_error() {
    let array = "~ temp a = #[1, 2]\n";
    let map = "~ temp m = #{\"a\": 1}\n";
    for (setup, line, at) in [
        (array, "{a[\"x\"]}", "a[\"x\"]"),
        (array, "{a[true]}", "a[true]"),
        (array, "{a[0.5]}", "a[0.5]"),
        (array, "~ a[\"x\"] = 3", "a[\"x\"]"),
        (array, "~ a[\"x\"] += 3", "a[\"x\"]"),
        (map, "{m[1.5]}", "m[1.5]"),
        (map, "~ m[1.5] = 2", "m[1.5]"),
        (map, "~ m[#[1]] = 2", "m[#[1]]"),
    ] {
        let source = format!("{setup}{line}\n-> END\n");
        let found = errors(&source, ink(&source, TypePolicy::Strict));
        assert_eq!(found, [("E063", at)], "{source}");
        assert!(ink(&source, TypePolicy::Gradual).is_ok(), "{source}");
    }
}

#[test]
fn an_index_that_can_work_is_allowed() {
    let source = "~ temp a = #[1, 2]\n~ temp i = 1\n~ temp m = #{\"a\": 1}\n\
                  ~ m[3] = 2\n~ m[true] = 5\n{a[i]} {m[\"a\"]} {m[3]} {m[true]}\n-> END\n";
    let output = ink(source, TypePolicy::Strict).expect("compiles");
    assert_eq!(play(&output), "2 1 2 5\n");
}

/// A number that doesn't fit in 32 bits used to become another one:
/// `5000000000` printed `705032704`.
#[test]
fn a_whole_number_that_does_not_fit_is_an_error() {
    let huge = "99999999999999999999999";
    for number in ["2147483648", "5000000000", huge] {
        for source in [
            format!("{{{number}}}\n-> END\n"),
            format!("{{-{number}0}}\n-> END\n"),
            format!("{{3 -{number}}}\n-> END\n"),
            format!("VAR x = {number}\n{{x}}\n-> END\n"),
            format!("~ temp x = 1 + {number}\n{{x}}\n-> END\n"),
            format!("LIST l = a = {number}, b\n{{LIST_VALUE(b)}}\n-> END\n"),
            format!("LIST l = (a = {number}), b\n{{LIST_VALUE(b)}}\n-> END\n"),
        ] {
            let digits = source.split(|c: char| !c.is_ascii_digit());
            let at = digits.max_by_key(|d| d.len()).unwrap();
            let found = errors(&source, ink(&source, TypePolicy::Gradual));
            assert_eq!(found, [("E200", at)], "{source}");
        }
        let native = format!("flow main() {{\n  {{{number}}}\n}}\n");
        assert_eq!(errors(&native, brink(&native)), [("E200", number)]);
    }

    let list = "LIST l = a = -5000000000, b\n{LIST_VALUE(b)}\n-> END\n";
    let found = errors(list, ink(list, TypePolicy::Gradual));
    assert_eq!(found, [("E200", "-5000000000")]);
}

#[test]
fn the_lowest_and_highest_whole_numbers_are_allowed() {
    let source = "LIST l = a = -2147483648, b = 2147483647\nVAR x = -2147483648\n\
                  {x} {-2147483648} {2147483647} {LIST_VALUE(a)} {LIST_VALUE(b)} {2147483647 + 1}\n\
                  -> END\n";
    let numbers = "-2147483648 -2147483648 2147483647 -2147483648 2147483647 -2147483648\n";
    let output = ink(source, TypePolicy::Gradual).expect("compiles");
    assert_eq!(play(&output), numbers);

    let native = "flow main() {\n  {-2147483648} {2147483647}\n}\n";
    let output = brink(native).expect("compiles");
    assert_eq!(play(&output), "-2147483648 2147483647\n");
}

/// A project whose function `t` has this body.
fn lambda_story(body: &str) -> String {
    format!(
        "struct P {{\n  n: int,\n  items: Array<int>\n}}\n\
         fn bump(ref r: int) {{\n  r = r + 1;\n}}\n\
         var g = 1\nvar ga = [1]\n\
         flow main() {{\n  {{t(ga)}}\n}}\n\
         fn t(ref given: Array<int>): int {{\n  {body}\n}}\n"
    )
}

/// #3760: a lambda has its own copy of what it uses from outside, so a change
/// to it is lost. Assigning was an error already; these weren't.
#[test]
fn a_lambda_cannot_change_a_captured_variable() {
    let array = "let a = [1];";
    let map = "let m = Map { \"a\": 1 };";
    let number = "let k = 3;";
    let record = "let p = P { n: 1, items: [1] };";
    for (setup, change, at) in [
        (array, "push(a, x);", "a"),
        (array, "a.push(x);", "a.push"),
        (array, "pop(a);", "a"),
        (map, "insert(m, \"b\", x);", "m"),
        (map, "remove(m, \"a\");", "m"),
        (number, "bump(k);", "k"),
        (number, "k.bump();", "k.bump"),
        (record, "push(p.items, x);", "p.items"),
        (record, "p.n.bump();", "p.n.bump"),
        ("", "push(given, x);", "given"),
        (array, "let h = |y: int|: int { push(a, y); y }; h(x);", "a"),
        // An assignment is one error too, not two.
        (number, "k = k + 1;", "k = k + 1;"),
        (record, "p.n = 2;", "p.n = 2;"),
    ] {
        let source = lambda_story(&format!(
            "{setup}\n  let f = |x: int|: int {{ {change} x }};\n  return f(5);"
        ));
        assert_eq!(errors(&source, brink(&source)), [("E156", at)], "{source}");
    }
}

#[test]
fn a_lambda_can_change_globals_and_its_own_variables() {
    for (body, expected) in [
        (
            "let f = |x: int|: int { push(ga, x); bump(g); ga.len() + g };\n  return f(5);",
            "4\n",
        ),
        (
            "let f = |b: Array<int>|: int { push(b, 2); b.len() };\n  return f([1]);",
            "2\n",
        ),
        (
            "let f = |x: int|: int { let k = x; bump(k); k };\n  return f(5);",
            "6\n",
        ),
        (
            "let a = [1];\n  let f = |x: int|: int { let b: Array<int> = a; push(b, x); len(b) };\n  \
             return f(5) * 10 + a.len();",
            "21\n",
        ),
        (
            "let a = [1];\n  let f = |x: int|: int { a.len() + x };\n  push(a, 2);\n  \
             return f(5) * 10 + a.len();",
            "62\n",
        ),
    ] {
        let source = lambda_story(body);
        let output = brink(&source).expect(&source);
        assert_eq!(play(&output), expected, "{source}");
    }
}

/// A type name that doesn't exist was only reported on variables, parameters
/// and return types in `.ink`, and nowhere in `.brink`.
#[test]
fn an_unknown_type_name_is_an_error_everywhere() {
    for source in [
        "VAR x: Bogus = 1\n{x}\n-> END\n",
        "~ temp x: Bogus = 1\n{x}\n-> END\n",
        "~ temp x: Array<Bogus> = #[1]\n{x[0]}\n-> END\n",
        "~ {\n  temp x: Bogus = 1\n}\n-> END\n",
        "* [go]\n  ~ temp x: Bogus = 1\n  {x}\n  -> END\n",
        "STRUCT P = #{n: Bogus}\n-> END\n",
        "{f(1)}\n-> END\n=== function f(x: int) ===\n~ temp y: Bogus = x\n~ return y\n",
    ] {
        let found = errors(source, ink(source, TypePolicy::Gradual));
        assert_eq!(found, [("E061", "Bogus")], "{source}");
    }
    for source in [
        "var x: Bogus = 1\nflow main() {\n  {x}\n}\n",
        "const X: Bogus = 1\nflow main() {\n  {X}\n}\n",
        "struct P {\n  n: Bogus\n}\nflow main() {\n  Hi.\n}\n",
        "fn f(x: Bogus): int {\n  return 1;\n}\nflow main() {\n  Hi.\n}\n",
        "fn f(x: int): Bogus {\n  return x;\n}\nflow main() {\n  Hi.\n}\n",
        "fn f(x: int): int {\n  let y: Bogus = x;\n  return x;\n}\nflow main() {\n  Hi.\n}\n",
        "flow main() {\n  -> t(1)\n}\nflow t(x: Bogus) {\n  Hi.\n}\n",
        "fn f(): int {\n  let g = |x: Bogus|: int { 1 };\n  return 1;\n}\nflow main() {\n  Hi.\n}\n",
        "fn f(): int {\n  let g = |x: int|: Bogus { x };\n  return 1;\n}\nflow main() {\n  Hi.\n}\n",
    ] {
        let found = errors(source, brink(source));
        let unknown: Vec<_> = found.iter().filter(|(code, _)| *code == "E061").collect();
        assert_eq!(unknown, [&("E061", "Bogus")], "{source}: {found:?}");
    }
}

/// A list's own name isn't a type: the message says what to write.
#[test]
fn a_list_name_as_a_type_gets_a_hint() {
    let source = "LIST L = a, b\n~ temp x: L = a\n{x}\n-> END\n";
    let Err(CompileError::Diagnostics(diags)) = ink(source, TypePolicy::Gradual) else {
        unreachable!("compiles: {source}")
    };
    let message = &diags
        .iter()
        .find(|d| d.code.as_str() == "E061")
        .unwrap()
        .message;
    assert!(message.contains("`List<L>`"), "{message}");
    let fixed = source.replace(": L", ": List<L>");
    assert!(ink(&fixed, TypePolicy::Strict).is_ok());
}

/// #3881: only a struct has fields. Reading or writing one of anything else
/// used to stop the story.
#[test]
fn a_field_of_a_value_without_fields_is_an_error() {
    for (body, at) in [
        ("return k.bogus;", vec!["bogus"]),
        ("k.bogus = 2;\n  return k;", vec!["bogus"]),
        (
            "let a = 1;\n  a.bogus = 2;\n  return a.bogus;",
            vec!["bogus"; 2],
        ),
        ("let a = 1.5;\n  return a.bogus;", vec!["bogus"]),
        ("let a = true;\n  return a.bogus;", vec!["bogus"]),
        ("let a = \"x\";\n  return a.bogus;", vec!["bogus"]),
        ("let a = [k];\n  return a.bogus;", vec!["bogus"]),
        ("let a = first([k]);\n  return a.bogus;", vec!["bogus"]),
        ("let a = |x: int| x;\n  return a.bogus;", vec!["bogus"]),
        ("let a = [Point { n: 1 }];\n  return a.n + 1;", vec!["n"]),
        (
            "let p = Point { n: 1 };\n  return p.n.bogus;",
            vec!["bogus"],
        ),
        (
            "if k.bogus {\n    return 1;\n  }\n  return 2;",
            vec!["bogus"],
        ),
        ("let s = \"{k.bogus}\";\n  return len(s);", vec!["bogus"]),
        ("g.bogus = 2;\n  return g;", vec!["bogus"]),
    ] {
        let source = format!(
            "struct Point {{\n  n: int,\n}}\nvar g = 3\nflow main() {{\n  {{f(1)}}\n  -> END\n}}\n\
             fn f(k: int): int {{\n  {body}\n}}\n"
        );
        let expected: Vec<_> = at.into_iter().map(|at| ("E185", at)).collect();
        assert_eq!(errors(&source, brink(&source)), expected, "{source}");
    }
}

#[test]
fn a_field_of_an_ink_value_without_fields_is_an_error_under_strict_types() {
    for (value, field) in [
        ("3", "bogus"),
        ("(sword)", "sword"),
        ("#{\"a\": 1}", "a"),
        ("-> k", "bogus"),
    ] {
        let source = format!(
            "LIST Items = sword\n~ temp v = {value}\n{{v.{field}}}\n-> k\n=== k ===\n-> END\n"
        );
        let found = errors(&source, ink(&source, TypePolicy::Strict));
        assert_eq!(found, [("E185", field)], "{source}");
        assert!(ink(&source, TypePolicy::Gradual).is_ok(), "{source}");
    }
    for source in [
        // Neither of these reads a field.
        "LIST Items = sword\n=== k ===\n= s\n{Items.sword} {k.s}\n-> END\n",
        // A vector has fields.
        "~ temp v = vec2(3, 4)\n{v.x} {v.y}\n-> END\n",
    ] {
        assert_eq!(errors(source, ink(source, TypePolicy::Strict)), []);
    }
}

/// The type of `v` isn't known, so it may be a struct.
#[test]
fn a_field_of_a_value_of_unknown_type_is_not_an_e185() {
    let source = "=== function f(v) ===\n~ return v.bogus\n=== k ===\n{f(1)}\n-> END\n";
    let found = errors(source, ink(source, TypePolicy::Strict));
    assert!(found.iter().all(|(code, _)| *code == "E065"), "{found:?}");
}

/// The two languages can't include each other (#3864).
#[test]
fn an_ink_file_cannot_include_a_brink_file() {
    for path in ["shop.brink", "shop.BRINK", "\"shop.brink\""] {
        for story in [
            format!("INCLUDE {path}\nHello.\n-> END\n"),
            format!("-> k\n=== k ===\nHello.\nINCLUDE {path}\n-> END\n"),
        ] {
            let result = brink_compiler::compile("main.ink", |file| {
                Ok(match file {
                    "main.ink" => story.clone(),
                    _ => "pub flow shop() {\n  Shop.\n  -> END\n}\n".to_owned(),
                })
            });
            assert_eq!(errors(&story, result), [("E201", path)], "{story}");
        }
    }
}

/// The condition of `until` is evaluated again and again, so a method call in
/// it may not change anything either (#3896).
#[test]
fn until_conditions_cannot_change_anything() {
    let condition = |condition: &str| {
        let source = format!(
            "var xs = [1, 2]\n\
             var n = 0\n\
             fn note(): int {{ n = 2; return 1; }}\n\
             fn add(x: int): int {{ n = x; return x; }}\n\
             fn bump(ref x: int): int {{ x = x + 1; return x; }}\n\
             fn double(x: int): int {{ return x + x; }}\n\
             struct Bell {{ ring: fn(): int }}\n\
             var bell = Bell{{ ring: note }}\n\
             var ring: fn(): int = note\n\
             flow start() {{\n  ~ until {condition}\n  Hi.\n  -> END\n}}\n"
        );
        let result = brink(&source);
        errors(&source, result)
            .iter()
            .map(|(code, _)| (*code).to_owned())
            .collect::<Vec<_>>()
    };
    for changes in [
        "pop(xs) == some(1)",
        "xs.pop() == some(1)",
        "double(add(n)) > 3",
        "n.add() > 3",
        "bump(n) > 3",
        "n.bump() > 3",
        "ring() > 3",
        "bell.ring() > 3",
    ] {
        assert_eq!(condition(changes), ["E105"], "{changes}");
    }
    // Waiting isn't there yet, which is `E052`.
    for reads in ["double(n) > 3", "n.double() > 3", "ring == note"] {
        assert_eq!(condition(reads), ["E052"], "{reads}");
    }
}
