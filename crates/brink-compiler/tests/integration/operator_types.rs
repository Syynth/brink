//! With strict types, the compiler knows which types an operator works on
//! (#1931).

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use brink_compiler::{CompileError, CompileOutput, Dialect, OptionOverrides, TypePolicy};
use brink_format::Value;

pub(crate) fn ink(source: &str, types: TypePolicy) -> Result<CompileOutput, CompileError> {
    let options = OptionOverrides {
        dialect: Some(Dialect::Brink),
        types: Some(types),
        ..OptionOverrides::default()
    };
    brink_compiler::compile_with_options("main.ink", |_| Ok(source.to_owned()), options)
}

pub(crate) fn brink(source: &str) -> Result<CompileOutput, CompileError> {
    static NEXT: AtomicU32 = AtomicU32::new(0);

    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("brink-operators-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let main = dir.join("main.brink");
    std::fs::write(&main, source).unwrap();
    let result = brink_compiler::compile_path_with_options(&main, OptionOverrides::default());
    std::fs::remove_dir_all(&dir).ok();
    result
}

/// Each error's code and text, and where it is.
pub(crate) fn errors(
    result: Result<CompileOutput, CompileError>,
) -> Vec<(&'static str, String, usize)> {
    match result {
        Ok(_) => Vec::new(),
        Err(CompileError::Diagnostics(diags)) => diags
            .iter()
            .filter(|d| d.severity == brink_ir::Severity::Error)
            .map(|d| (d.code.as_str(), d.message.clone(), d.range.start().into()))
            .collect(),
        Err(other) => vec![("", other.to_string(), 0)],
    }
}

pub(crate) fn story(output: &CompileOutput) -> brink_runtime::Story<brink_runtime::DotNetRng> {
    let (program, tables) = brink_runtime::link(&output.data).expect("links");
    brink_runtime::Story::new(Arc::new(program), tables)
}

const PRELUDE: &str = "LIST moods = sad, happy, mad\nSTRUCT P = #{n: int}\n-> k\n=== k ===\n-> END\n\
                       === function dbl(x: int): int ===\n~ return x * 2\n";

/// A value of each type that ink source can write, and what to call the type.
const VALUES: [(&str, &str); 20] = [
    ("2", "int"),
    ("1.5", "float"),
    ("true", "bool"),
    ("\"a\"", "string"),
    ("happy", "List<moods>"),
    ("#[1, 2]", "Array<int>"),
    ("#{\"a\": 1}", "Map<string, int>"),
    ("-> k", "divert"),
    ("#fn(dbl)", "fn(int): int"),
    ("some(1)", "Option<int>"),
    ("P#{n: 1}", "P"),
    ("1..3", "range"),
    ("weighted(1, 5)", "Weighted<int>"),
    ("vec2(1, 2)", "vec2"),
    ("vec3(1, 2, 3)", "vec3"),
    ("vec4(1, 2, 3, 4)", "vec4"),
    ("quat(0, 0, 0, 1)", "quat"),
    ("mat2(vec2(1, 2), vec2(3, 4))", "mat2"),
    ("mat3(vec3(1, 2, 3), vec3(1, 2, 3), vec3(1, 2, 3))", "mat3"),
    (
        "mat4(vec4(1, 2, 3, 4), vec4(1, 2, 3, 4), vec4(1, 2, 3, 4), vec4(1, 2, 3, 4))",
        "mat4",
    ),
];

const OPERATORS: [&str; 16] = [
    "+", "-", "*", "/", "mod", "==", "!=", "<", ">", "<=", ">=", "&&", "||", "?", "!?", "^",
];

fn written_type(value: &Value) -> &'static str {
    match value {
        Value::Int(_) => "int",
        Value::Float(_) => "float",
        Value::Bool(_) => "bool",
        Value::String(_) => "string",
        Value::List(_) => "List<moods>",
        Value::Vec2(_) => "vec2",
        Value::Vec3(_) => "vec3",
        Value::Vec4(_) => "vec4",
        Value::Quat(_) => "quat",
        Value::Mat2(_) => "mat2",
        Value::Mat3(_) => "mat3",
        Value::Mat4(_) => "mat4",
        _ => "",
    }
}

/// Runs and is still an error: a number or a bool compared with text.
fn compares_with_text(l: &str, op: &str, r: &str) -> bool {
    let number = |ty: &str| matches!(ty, "int" | "float" | "bool");
    matches!(op, "==" | "!=") && ((l == "string" && number(r)) || (number(l) && r == "string"))
}

/// Plays every operator with every pair of types under gradual types, and
/// compiles the same operation under strict types, putting the result in a
/// variable with the type of what came out. It is an error exactly where it
/// stops the story.
#[test]
fn operators_match_the_runtime() {
    // One function for each value and each operator.
    let mut source = PRELUDE.to_owned();
    for (i, (value, _)) in VALUES.iter().enumerate() {
        write!(source, "=== function v{i}() ===\n~ return {value}\n").unwrap();
    }
    source.push_str("=== function neg(l) ===\n~ return -l\n");
    for (i, op) in OPERATORS.iter().enumerate() {
        write!(source, "=== function o{i}(l, r) ===\n~ return l {op} r\n").unwrap();
    }
    let output = ink(&source, TypePolicy::Gradual).expect("compiles");
    let call = |name: &str, args: &[Value]| {
        story(&output).call_function(name, args, &brink_runtime::FallbackHandler)
    };
    let values: Vec<_> = VALUES
        .iter()
        .enumerate()
        .map(|(i, (value, ty))| (*value, *ty, call(&format!("v{i}"), &[]).expect("a value")))
        .collect();

    // One function for each pair of types, with a line for each operator.
    let mut strict = PRELUDE.to_owned();
    let mut cases = Vec::new();
    let mut add =
        |strict: &mut String, name: String, allowed, calc: &str, result: Option<Value>| {
            let ty = result.as_ref().map(written_type);
            assert_ne!(ty, Some(""), "{name} gives {result:?}");
            cases.push((name, strict.len(), allowed && result.is_some()));
            let ty = ty.map_or(String::new(), |ty| format!(": {ty}"));
            writeln!(strict, "~ temp t{}{ty} = {calc}", cases.len()).unwrap();
        };
    for (n, (l, l_ty, l_value)) in values.iter().enumerate() {
        writeln!(strict, "=== function n{n}() ===\n~ temp l = {l}").unwrap();
        let result = call("neg", std::slice::from_ref(l_value)).ok();
        add(&mut strict, format!("-{l_ty}"), true, "-l", result);
        for (m, (r, r_ty, r_value)) in values.iter().enumerate() {
            writeln!(
                strict,
                "=== function p{n}_{m}() ===\n~ temp l = {l}\n~ temp r = {r}"
            )
            .unwrap();
            for (i, op) in OPERATORS.iter().enumerate() {
                let result = call(&format!("o{i}"), &[l_value.clone(), r_value.clone()]).ok();
                let allowed = !compares_with_text(l_ty, op, r_ty);
                let name = format!("{l_ty} {op} {r_ty}");
                add(&mut strict, name, allowed, &format!("l {op} r"), result);
            }
        }
    }

    let mut reported = vec![Vec::new(); cases.len()];
    for (code, message, at) in errors(ink(&strict, TypePolicy::Strict)) {
        let case = cases.partition_point(|(_, start, _)| *start <= at) - 1;
        reported[case].push(format!("{code} {message}"));
    }
    let wrong: Vec<_> = cases
        .iter()
        .zip(&reported)
        .filter(|((.., works), reported)| reported.len() != usize::from(!works))
        .map(|((name, _, works), reported)| format!("{name}: works {works}, {reported:?}"))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn native(body: &str) -> String {
    format!(
        "struct P {{\n  n: int,\n  v: vec2,\n}}\nvar g = [1, 2]\nvar gn = 3\n\
         fn t(k: int, s: string, b: bool, a: Array<int>, v: vec2, m: mat2, o: Option<int>): string {{\n  \
         {body}\n}}\n\
         flow main() {{\n  \
         {{t(1, \"q\", true, [1], vec2(1, 2), mat2(vec2(1, 2), vec2(1, 2)), some(1))}}\n  -> END\n}}\n"
    )
}

#[test]
fn a_mistake_is_reported_once_at_the_operator() {
    for (line, message) in [
        (
            "let z = a - a;",
            "`-` can't be used on `Array<int>` and `Array<int>`",
        ),
        ("let z = s - 1;", "`-` can't be used on `string` and `int`"),
        ("let z = -s;", "`-` can't be used on `string`"),
        (
            "let z = b && s;",
            "`&&` can't be used on `bool` and `string`",
        ),
        (
            "let z = k == s;",
            "`==` can't be used on `int` and `string`",
        ),
        (
            "let z = o == 1;",
            "`==` can't be used on `Option<int>` and `int`",
        ),
        ("let z = v + 1;", "`+` can't be used on `vec2` and `int`"),
        ("k += s;", "`+=` would turn `k` from `int` into `string`"),
        ("b += 1;", "`+=` would turn `b` from `bool` into `int`"),
        (
            "gn += \"a\";",
            "`+=` would turn `gn` from `int` into `string`",
        ),
        ("g += 1;", "`+=` can't be used on `Array<int>` and `int`"),
        (
            "let n = 1; n += \"a\"; n += 1;",
            "`+=` would turn `n` from `int` into `string`",
        ),
        (
            "let p = P { n: 1, v: v }; p.n += \"a\";",
            "`+=` would turn `p.n` from `int` into `string`",
        ),
        (
            "let p = P { n: 1, v: v }; p.v += 1;",
            "`+=` can't be used on `vec2` and `int`",
        ),
        (
            "v.x = 2.0;",
            "`v.x` can't be changed on its own: give `v` a new `vec2`",
        ),
        (
            "v.x += 2.0;",
            "`v.x` can't be changed on its own: give `v` a new `vec2`",
        ),
    ] {
        let found = errors(brink(&native(&format!("{line}\n  return s;"))));
        let found: Vec<_> = found.iter().map(|(c, m, _)| (*c, m.as_str())).collect();
        assert_eq!(found, [("E063", message)], "{line}");
    }
}

#[test]
fn a_component_that_does_not_exist_is_an_e185() {
    for (line, has_none) in [
        ("let z = v.z;", "`vec2` has no field `z`"),
        ("let z = m.x;", "`mat2` has no field `x`"),
        ("let z = m.x_axis.z;", "`vec2` has no field `z`"),
        ("v.z = 1.0;", "`vec2` has no field `z`"),
    ] {
        let found = errors(brink(&native(&format!("{line}\n  return s;"))));
        assert_eq!(found.len(), 1, "{line}: {found:?}");
        assert_eq!(found[0].0, "E185", "{line}");
        assert!(found[0].1.ends_with(has_none), "{line}: {}", found[0].1);
    }
}

#[test]
fn what_runs_compiles() {
    for (body, prints) in [
        (
            "let c = true; let n = 2; let z: int = c + n; return string(z);",
            "3",
        ),
        ("let z = (k == 1) + (s == \"q\"); return string(z);", "2"),
        ("let z = k + 1.5 + b; return string(z);", "3.5"),
        ("let z = -b; return string(z);", "-1"),
        ("let z = b == k; return string(z);", "true"),
        (
            "let z = v.x; let y = m.y_axis; let x = y.y; return string(z + x);",
            "3",
        ),
        (
            "let p = P { n: 1, v: v }; let z = p.v.y; return string(z);",
            "2",
        ),
        (
            "let p = P { n: 1, v: v }; p.v += v; let z = p.v.y; return string(z);",
            "4",
        ),
        ("let n = 1; n += 1.5; return string(n);", "2.5"),
        ("s += k; return s;", "q1"),
        (
            "let z: float = k + 1.5; let w: int = k; return string(w);",
            "1",
        ),
        (
            "let n = 1; let z = n + 1.5; let w: int = n; return string(w);",
            "1",
        ),
        ("let z = s + k + b; return z;", "q1true"),
        ("let z = string(k) == s; return string(z);", "false"),
    ] {
        let result = brink(&native(body));
        assert!(result.is_ok(), "{body}: {:?}", errors(result));
        let steps = story(&result.unwrap()).continue_maximally().expect(body);
        let lines = steps.iter().filter_map(|step| match step {
            brink_runtime::Step::Line(line) => Some(line.text.as_str()),
            _ => None,
        });
        assert_eq!(lines.collect::<String>().trim(), prints, "{body}");
    }
}

/// In ink, a list takes part in more.
#[test]
fn ink_operators_with_a_list() {
    let list = "LIST moods = sad, happy, mad\nLIST kinds = big, small\nVAR mood = (sad)\n";
    for line in [
        "~ mood = mood + 1",
        "~ mood += 1",
        "~ mood++",
        "~ mood += happy",
        "{mood == big}",
        "{mood && 1}",
        "{\"a\" ? 1}",
        "~ temp q = 1 + (mood == sad)",
    ] {
        let source = format!("{list}{line}\n-> END\n");
        assert_eq!(errors(ink(&source, TypePolicy::Strict)), [], "{line}");
    }
    for (line, message) in [
        (
            "{mood == 2}",
            "`==` can't be used on `List<moods>` and `int`",
        ),
        ("{mood * 2}", "`*` can't be used on `List<moods>` and `int`"),
        ("{mood ? 2}", "`?` can't be used on `List<moods>` and `int`"),
        (
            "{mood - \"a\"}",
            "`-` can't be used on `List<moods>` and `string`",
        ),
        (
            "~ temp a = \"x\"\n~ a--",
            "`-=` can't be used on `string` and `int`",
        ),
    ] {
        let source = format!("{list}{line}\n-> END\n");
        let found = errors(ink(&source, TypePolicy::Strict));
        let found: Vec<_> = found.iter().map(|(c, m, _)| (*c, m.as_str())).collect();
        assert_eq!(found, [("E063", message)], "{line}");
        assert!(ink(&source, TypePolicy::Gradual).is_ok(), "{line}");
    }
}

/// A variable holds the items of one list, and so does a parameter whose type
/// comes from its uses. Comparing two variables is fine.
#[test]
fn items_of_two_lists() {
    let lists = "LIST moods = (sad), happy\nLIST kinds = (big), small\n";
    let run = |rest: &str| {
        let found = errors(ink(&format!("{lists}{rest}"), TypePolicy::Strict));
        found
            .iter()
            .map(|(c, m, _)| format!("{c} {m}"))
            .collect::<Vec<_>>()
    };
    let compared = run("{moods == kinds: a}\n~ temp t = moods\n{t ^ kinds: b}\n-> END\n");
    assert_eq!(compared, [""; 0]);
    assert_eq!(
        run("VAR mood = (sad)\n~ mood += big\n-> END\n"),
        ["E063 `mood` has type `List<kinds>` but its declared type is `List<moods>`"]
    );
    let found = run("{f(happy)}\n-> END\n=== function f(x) ===\n{x == sad: a}\n{x == big: b}\n");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("E066"), "{found:?}");
}

/// A parameter without a type can be anything that its uses allow.
#[test]
fn an_unknown_type_is_not_a_mistake() {
    for body in [
        "~ return x - 1",
        "~ return -x",
        "~ return x && y",
        "~ return x == y",
    ] {
        let source = format!("{{f(1, 2)}}\n-> END\n=== function f(x, y) ===\n{body}\n");
        let found = errors(ink(&source, TypePolicy::Strict));
        assert!(
            found.iter().all(|(code, ..)| *code == "E065"),
            "{body}: {found:?}"
        );
    }
}
