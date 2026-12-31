//! With strict types, the compiler knows what each built-in function takes and
//! what it gives (#1927, #3885).

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fmt::Write as _;

use brink_compiler::TypePolicy;
use brink_format::Value;

use super::operator_types::{brink, errors, ink, story};

const PRELUDE: &str = "LIST moods = sad, happy, mad\nSTRUCT P = #{n: int}\n-> k\n=== k ===\n-> END\n\
                       === function dbl(x: int): int ===\n~ return x * 2\n\
                       === function is_one(x: int): bool ===\n~ return x == 1\n\
                       === function maybe(x: int): Option<int> ===\n~ return some(x)\n\
                       === function minus(x: int, y: int): int ===\n~ return x - y\n\
                       === function less(x: int, y: int): bool ===\n~ return x < y\n";

/// A value of each type, what to call it, and its type.
const VALUES: [(&str, &str, &str); 31] = [
    ("int", "1", "int"),
    ("float", "1.5", "float"),
    ("bool", "true", "bool"),
    ("string", "\"12\"", "string"),
    ("list", "(happy)", "List<moods>"),
    ("ints", "#[1, 2]", "Array<int>"),
    ("floats", "#[1.5, 2.5]", "Array<float>"),
    ("bools", "#[true, false]", "Array<bool>"),
    ("strings", "#[\"a\", \"b\"]", "Array<string>"),
    ("arrays", "#[#[1], #[2]]", "Array<Array<int>>"),
    ("options", "#[some(1), some(2)]", "Array<Option<int>>"),
    ("structs", "#[P#{n: 1}, P#{n: 2}]", "Array<P>"),
    ("lists", "#[(happy), (sad)]", "Array<List<moods>>"),
    ("vectors", "#[vec2(1, 2), vec2(2, 3)]", "Array<vec2>"),
    ("map", "#{\"12\": 1}", "Map<string, int>"),
    ("by_int", "#{1: \"a\"}", "Map<int, string>"),
    ("divert", "-> k", "divert"),
    ("function", "#fn(dbl)", "fn(int): int"),
    ("option", "some(1)", "Option<int>"),
    ("struct", "P#{n: 1}", "P"),
    ("weighted", "weighted(1, 5)", "Weighted<int>"),
    ("range", "1..3", "range"),
    ("vec2", "vec2(1, 2)", "vec2"),
    ("vec3", "vec3(1, 2, 3)", "vec3"),
    ("vec4", "vec4(1, 2, 3, 4)", "vec4"),
    ("quat", "quat(0, 0, 0, 1)", "quat"),
    ("mat2", "mat2(vec2(1, 2), vec2(3, 4))", "mat2"),
    (
        "mat3",
        "mat3(vec3(1, 2, 3), vec3(1, 2, 3), vec3(1, 2, 3))",
        "mat3",
    ),
    (
        "mat4",
        "mat4(vec4(1, 2, 3, 4), vec4(1, 2, 3, 4), vec4(1, 2, 3, 4), vec4(1, 2, 3, 4))",
        "mat4",
    ),
    ("predicate", "#fn(is_one)", "fn(int): bool"),
    ("mapper", "#fn(maybe)", "fn(int): Option<int>"),
];

/// Two more functions, for what calls one with two values.
const PAIRS: [(&str, &str, &str); 2] = [
    ("compare", "#fn(minus)", "fn(int, int): int"),
    ("less", "#fn(less)", "fn(int, int): bool"),
];

/// Every built-in function with arguments that work, by the names above.
const CALLS: [&str; 83] = [
    "len ints",
    "keys map",
    "values map",
    "contains ints int",
    "contains map string",
    "contains_value map int",
    "push ints int",
    "heap_push ints int",
    "index_of ints int",
    "insert ints int int",
    "insert map string int",
    "remove map string",
    "remove_at ints int",
    "get map string",
    "clear map",
    "first ints",
    "last ints",
    "pop ints",
    "heap_pop ints",
    "heap_peek ints",
    "min ints",
    "max ints",
    "min vec2 vec2",
    "max vec3 vec3",
    "sort ints",
    "sorted ints",
    "shuffle ints",
    "shuffled ints",
    "pick ints",
    "char_at string int",
    "find string string",
    "int int",
    "float int",
    "string int",
    "some int",
    "vec2 int int",
    "vec3 int int int",
    "vec4 int int int int",
    "quat int int int int",
    "mat2 vec2 vec2",
    "mat3 vec3 vec3 vec3",
    "mat4 vec4 vec4 vec4 vec4",
    "cross vec3 vec3",
    "dot vec4 vec4",
    "clamp vec2 vec2 vec2",
    "lerp vec2 vec2 float",
    "lerp quat quat int",
    "weighted int string",
    "weighted int string int string",
    "roll weighted",
    "chance float",
    "non_empty range",
    "seed int",
    "call function int",
    "map ints function",
    "map_each ints function",
    "each ints function",
    "filter ints predicate",
    "filter_map ints mapper",
    "sort_by ints compare",
    "sorted_by ints compare",
    "fold ints int compare",
    "INT int",
    "FLOAT int",
    "FLOOR float",
    "CEILING float",
    "MIN int int",
    "MAX int float",
    "POW int int",
    "RANDOM int int",
    "SEED_RANDOM int",
    "LIST_COUNT list",
    "LIST_VALUE list",
    "LIST_MIN list",
    "LIST_MAX list",
    "LIST_ALL list",
    "LIST_INVERT list",
    "LIST_RANDOM list",
    "LIST_RANGE list int list",
    "LIST_FROM_INT string int",
    "LIST_FROM_INT list int",
    "TURNS_SINCE divert",
    "READ_COUNT divert",
];

/// These give nothing.
fn is_statement(name: &str) -> bool {
    matches!(
        name,
        "push"
            | "heap_push"
            | "insert"
            | "remove"
            | "remove_at"
            | "clear"
            | "sort"
            | "sort_by"
            | "shuffle"
            | "each"
            | "seed"
            | "SEED_RANDOM"
    )
}

/// The type to write on a variable that holds `value`, if it has a name.
fn written_type(value: &Value) -> Option<String> {
    let of_all = |items: &[Value]| items.first().and_then(written_type);
    Some(match value {
        Value::Int(_) => "int".to_owned(),
        Value::Float(_) => "float".to_owned(),
        Value::Bool(_) => "bool".to_owned(),
        Value::String(_) => "string".to_owned(),
        Value::List(_) => "List<moods>".to_owned(),
        Value::Vec2(_) => "vec2".to_owned(),
        Value::Vec3(_) => "vec3".to_owned(),
        Value::Vec4(_) => "vec4".to_owned(),
        Value::Quat(_) => "quat".to_owned(),
        Value::Mat2(_) => "mat2".to_owned(),
        Value::Mat3(_) => "mat3".to_owned(),
        Value::Mat4(_) => "mat4".to_owned(),
        Value::Record { .. } => "P".to_owned(),
        Value::Array(items) => format!("Array<{}>", of_all(items)?),
        Value::OptionVal(Some(value)) => format!("Option<{}>", written_type(value)?),
        _ => return None,
    })
}

/// How many errors a call that runs has all the same, because an argument
/// isn't what the array or the map holds, or what the function takes. `types`
/// are the types of the arguments.
fn out_of_place(name: &str, types: &[&str]) -> usize {
    let inside = |ty: &str, of: &str| {
        let inner = ty.strip_prefix(of)?.strip_prefix('<')?;
        Some(inner.strip_suffix('>')?.to_owned())
    };
    // An empty type is one that isn't known.
    let differs = |wanted: &str, ty: &str| {
        !(wanted.is_empty() || wanted == ty || (wanted == "float" && ty == "int"))
    };
    let elem = inside(types[0], "Array").unwrap_or_default();
    let map = inside(types[0], "Map").unwrap_or_default();
    let (key, value) = map.split_once(", ").unwrap_or_default();
    let arg = |at: usize| types.get(at).copied().unwrap_or_default();
    let wrong = match name {
        // Adds an `int` key to a map with other keys.
        "push" if !map.is_empty() => vec![true],
        // What can't be a key at all is only a warning, `E152`.
        "contains" if !map.is_empty() => {
            vec![matches!(arg(1), "int" | "string" | "bool") && differs(key, arg(1))]
        }
        "push" | "heap_push" | "index_of" | "contains" => vec![differs(&elem, arg(1))],
        "contains_value" => vec![differs(value, arg(1))],
        "get" | "remove" => vec![differs(key, arg(1))],
        "insert" if !map.is_empty() => vec![differs(key, arg(1)), differs(value, arg(2))],
        "insert" => vec![differs(&elem, arg(2))],
        // The values of one table have one type.
        "weighted" => vec![types.len() == 4 && arg(1) != arg(3)],
        // A function that takes an `int`.
        "call" => vec![arg(1) != "int"],
        "map" | "map_each" | "each" | "filter" | "filter_map" | "sort_by" | "sorted_by" => {
            vec![differs("int", &elem)]
        }
        // A bool can't be stored in the `int` that the function takes.
        "fold" => {
            let bool = arg(2).ends_with("bool");
            vec![differs("int", &elem) || arg(1) != "int" || bool]
        }
        _ => Vec::new(),
    };
    wrong.into_iter().filter(|wrong| *wrong).count()
}

/// Plays every built-in with every type of value in the place of each of its
/// arguments, under gradual types, and compiles the same call under strict
/// types. It is an error where it stops the story, and what it gives has the
/// type of what came out.
#[test]
#[expect(clippy::too_many_lines, reason = "one comparison, step by step")]
fn built_ins_match_the_runtime() {
    let values: Vec<_> = VALUES.iter().chain(&PAIRS).copied().collect();
    let calls: Vec<Vec<&str>> = CALLS.iter().map(|call| call.split(' ').collect()).collect();
    let params = ["a", "b", "c", "d"];
    let index_of = |name: &str| {
        values
            .iter()
            .position(|(other, ..)| *other == name)
            .unwrap()
    };
    let type_of = |name: &str| values[index_of(name)].2;

    let mut source = PRELUDE.to_owned();
    for (name, value, _) in &values {
        write!(
            source,
            "=== function value_{name}() ===\n~ return {value}\n"
        )
        .unwrap();
    }
    for (i, call) in calls.iter().enumerate() {
        let params = params[..call.len() - 1].join(", ");
        let run = format!("{}({params})", call[0]);
        let run = if is_statement(call[0]) {
            format!("~ {run}")
        } else {
            format!("~ return {run}")
        };
        write!(source, "=== function call_{i}({params}) ===\n{run}\n").unwrap();
    }
    let output = ink(&source, TypePolicy::Gradual).expect("compiles");
    let play = |name: &str, args: &[Value]| {
        story(&output).call_function(name, args, &brink_runtime::FallbackHandler)
    };
    let played: Vec<_> = values
        .iter()
        .map(|(name, ..)| play(&format!("value_{name}"), &[]).expect(name))
        .collect();

    // One function for each value that takes the place of another. `works` has
    // only the calls that work: a mistake hides the errors that follow from it.
    let mut all = PRELUDE.to_owned();
    let mut works = PRELUDE.to_owned();
    let mut cases = Vec::new();
    for (v, (value_name, value, ty)) in values.iter().enumerate() {
        for program in [&mut all, &mut works] {
            write!(
                program,
                "=== function with_{value_name}() ===\n~ temp x = {value}\n"
            )
            .unwrap();
            for (name, value, _) in &values {
                writeln!(program, "~ temp {name}_ = {value}").unwrap();
            }
        }
        for (i, call) in calls.iter().enumerate() {
            for at in 0..call.len() - 1 {
                let mut args: Vec<_> = call[1..].iter().map(|name| format!("{name}_")).collect();
                // Passing a variable of another type to a function is an
                // `E066` about the variable, which hides what comes after.
                let arg = if call[0] == "call" { value } else { "x" };
                arg.clone_into(&mut args[at]);
                let line = format!("{}({})", call[0], args.join(", "));
                let args: Vec<_> = call[1..]
                    .iter()
                    .enumerate()
                    .map(|(n, name)| {
                        let v = if n == at { v } else { index_of(name) };
                        played[v].clone()
                    })
                    .collect();
                let result = play(&format!("call_{i}"), &args);
                let types: Vec<_> = call[1..]
                    .iter()
                    .enumerate()
                    .map(|(n, name)| if n == at { *ty } else { type_of(name) })
                    .collect();
                let mistakes = match &result {
                    Ok(_) => out_of_place(call[0], &types),
                    // A divert to a function would run.
                    Err(_) if call[0] == "call" && at == 0 && *ty == "divert" => 0,
                    // Two mistakes: the index and the value.
                    Err(_) if call[0] == "insert" && at == 0 && ty.starts_with("Array") => {
                        1 + out_of_place(call[0], &types)
                    }
                    Err(_) => 1,
                };
                let ok = result.is_ok() && mistakes == 0;

                let n = cases.len();
                cases.push((format!("{line} with {ty}"), all.len(), mistakes));
                if is_statement(call[0]) {
                    writeln!(all, "~ {line}").unwrap();
                    if ok {
                        writeln!(works, "~ {line}").unwrap();
                    }
                    continue;
                }
                let ty = result.ok().filter(|_| ok).as_ref().and_then(written_type);
                let ty = ty.map_or(String::new(), |ty| format!(": {ty}"));
                writeln!(all, "~ temp t{n}{ty} = {line}").unwrap();
                // The list that `LIST_FROM_INT` gives is named by a string.
                if ok && call[0] != "LIST_FROM_INT" {
                    writeln!(works, "~ temp t{n} = {line}").unwrap();
                }
            }
        }
    }

    let mut reported = vec![Vec::new(); cases.len()];
    for (code, message, at) in errors(ink(&all, TypePolicy::Strict)) {
        let case = cases.partition_point(|(_, start, _)| *start <= at) - 1;
        reported[case].push(format!("{code} {message}"));
    }
    let wrong: Vec<_> = cases
        .iter()
        .zip(&reported)
        .filter(|((.., mistakes), reported)| reported.len() != *mistakes)
        .map(|((name, _, mistakes), reported)| format!("{name}: {mistakes}, not {reported:?}"))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));

    let unknown: Vec<_> = errors(ink(&works, TypePolicy::Strict))
        .into_iter()
        .map(|(code, message, at)| {
            let line = works[at..].lines().next().unwrap_or_default();
            format!("{line}: {code} {message}")
        })
        .collect();
    assert_eq!(unknown, [""; 0]);
}

/// A `.brink` file with `body` in a function whose parameters have types.
fn native(body: &str) -> String {
    format!(
        "struct P {{ n: int, v: vec2 }}\nvar g = [1, 2]\n\
         fn dbl(x: int): int {{ return x * 2; }}\n\
         fn addup(x: int, y: int): int {{ return x + y; }}\n\
         fn t(k: int, s: string, a: Array<int>, m: Map<string, int>, o: Option<int>, v: vec2, \
         h: fn(int): int): int {{\n  {body}\n  return 1;\n}}\n\
         flow main() {{\n  -> END\n}}\n"
    )
}

/// `len(k)` and `k.len()` are the same call, and a mistake in it is one error.
#[test]
fn both_spellings_report_the_same_mistake_once() {
    for (direct, method, message) in [
        (
            "let z = len(k);",
            "let z = k.len();",
            "argument 1 of call to `len` has type `int` but has to be an array, a map, a range or text",
        ),
        (
            "push(a, \"x\");",
            "a.push(\"x\");",
            "argument 2 of call to `push` has type `string` but has to be `int`",
        ),
        (
            "let x = \"x\"; push(a, x);",
            "let x = \"x\"; a.push(x);",
            "argument 2 of call to `push` has type `string` but has to be `int`",
        ),
        (
            "let z = sorted(m);",
            "let z = m.sorted();",
            "argument 1 of call to `sorted` has type `Map<string, int>` but has to be an array of values that have an order",
        ),
        (
            "let z = map(a, 3);",
            "let z = a.map(3);",
            "argument 2 of call to `map` has type `int` but has to be a function that takes `int`",
        ),
        (
            "let z = filter(a, dbl);",
            "let z = a.filter(dbl);",
            "argument 2 of call to `filter` has type `fn(int): int` but has to be a function that takes `int` and returns `bool`",
        ),
        (
            "let z = filter_map(a, |x| x * 2);",
            "let z = a.filter_map(|x| x * 2);",
            "argument 2 of call to `filter_map` has type `fn(int): int` but has to be a function that takes `int` and returns an `Option`",
        ),
        (
            "let z = sorted_by(a, |x, y| x < y);",
            "let z = a.sorted_by(|x, y| x < y);",
            "argument 2 of call to `sorted_by` has type `fn(int, int): bool` but has to be a function that takes `int` and `int` and returns `int`",
        ),
        (
            "let z = min(s, 1);",
            "let z = s.min(1);",
            "argument 1 of call to `min` has type `string` but has to be a vector",
        ),
        (
            "let z = dot(v, 1);",
            "let z = v.dot(1);",
            "argument 2 of call to `dot` has type `int` but has to be `vec2`",
        ),
    ] {
        for body in [direct, method] {
            let found = errors(brink(&native(body)));
            let found: Vec<_> = found.iter().map(|(c, m, _)| (*c, m.as_str())).collect();
            assert_eq!(found, [("E063", message)], "{body}");
        }
    }
}

/// So is one that has its own code, or a wrong argument for the author's own
/// function.
#[test]
fn other_mistakes_are_reported_once_too() {
    for (code, body) in [
        ("E063", "let z = addup(k, s);"),
        ("E063", "let z = k.addup(s);"),
        ("E078", "let z = int(o);"),
        ("E078", "let z = o.int();"),
        ("E149", "remove(a, 0);"),
        ("E149", "a.remove(0);"),
    ] {
        let found: Vec<_> = errors(brink(&native(body)))
            .into_iter()
            .map(|(code, ..)| code)
            .collect();
        assert_eq!(found, [code], "{body}");
    }
}

/// What a built-in or a method gives is known, so a variable needs no type.
#[test]
fn what_a_call_gives_is_known() {
    for body in [
        "let z = m.len(); let y: int = z;",
        "let x = m.keys(); let z = x.len(); let y: int = z;",
        "let z = m.keys(); let y: Array<string> = z;",
        "let z = m.values(); let y: Array<int> = z;",
        "let z = m.get(\"a\"); let y: Option<int> = z;",
        "let z = a.first(); let y: Option<int> = z;",
        "let z = a.map(dbl); let y: Array<int> = z;",
        "let z = a.map(|x: int| \"a\"); let y: Array<string> = z;",
        "let z = a.filter(|x| x > 1); let y: Array<int> = z;",
        "let z = a.filter_map(|x: int| some(1.5)); let y: Array<float> = z;",
        "let z = a.fold(0, |all: int, x: int| all + x); let y: int = z;",
        "let z = a.sorted_by(|x: int, y: int| x - y); let y: Array<int> = z;",
        "let x = [1.5, 2.5]; let z = x.filter(|x| x > 1); let y: Array<float> = z;",
        "let x = weighted(1, \"a\", 2, \"b\"); let z = x.roll(); let y: string = z;",
        "let z = h.call(2); let y: int = z;",
        "let z = h.bind(2); let y = z(); let w: int = y;",
        // On a field, or on a struct that has no such field.
        "let p = P { n: 1, v: v }; let z = p.n.dbl(); let y: int = z;",
        "let p = P { n: 1, v: v }; let z = p.n.string(); let y: string = z;",
        "let p = P { n: 1, v: v }; let z = p.string(); let y: string = z;",
    ] {
        assert_eq!(errors(brink(&native(body))), [], "{body}");
    }
    // The field holds a function, so that is what is called.
    let source = "struct Q { dbl: fn(int): string }\n\
                  fn dbl(q: Q, x: int): int { return x; }\n\
                  fn t(q: Q): string {\n  let z = q.dbl(1);\n  return z;\n}\n\
                  flow main() {\n  -> END\n}\n";
    assert_eq!(errors(brink(source)), []);
}

/// Without a type for the parameter, or with gradual types, nothing is
/// reported.
#[test]
fn an_unknown_type_is_not_a_mistake() {
    let source = "-> k\n=== k ===\n-> END\n\
                  === function f(x) ===\n~ return len(x)\n\
                  === function g(x) ===\n~ return FLOOR(x)\n";
    let found = errors(ink(source, TypePolicy::Strict));
    assert!(found.iter().all(|(code, ..)| *code == "E065"), "{found:?}");
    let source = "-> k\n=== k ===\n~ temp x = 3\n~ temp y = len(x)\n-> END\n";
    assert_eq!(errors(ink(source, TypePolicy::Gradual)), []);
}

/// What a method call does counts like what the same direct call does.
#[test]
fn a_method_call_has_the_effects_of_the_direct_call() {
    for (direct, method) in [
        ("push(g, 1);", "g.push(1);"),
        ("let z = len(g);", "let z = g.len();"),
        ("let z = twice(n);", "let z = n.twice();"),
        ("let z = grow(g);", "let z = g.grow();"),
        (
            "let x = [1]; let z = pick(x);",
            "let x = [1]; let z = x.pick();",
        ),
        (
            "let x = [1]; let z = map_each(x, bump);",
            "let x = [1]; let z = x.map_each(bump);",
        ),
    ] {
        let found = [direct, method].map(|body| {
            let source = format!(
                "var g = [1, 2]\nvar n = 1\n\
                 fn grow(ref a: Array<int>): int {{ push(a, 1); return 1; }}\n\
                 fn twice(a: int): int {{ return a * 2; }}\n\
                 fn bump(a: int): int {{ n = n + 1; return a; }}\n\
                 @[effects(pure)]\nfn t(): int {{\n  {body}\n  return 1;\n}}\n\
                 flow main() {{\n  -> END\n}}\n"
            );
            let found = errors(brink(&source)).into_iter();
            found
                .map(|(code, text, _)| (code, text))
                .collect::<Vec<_>>()
        });
        assert_eq!(found[0].len(), 1, "{direct}: {found:?}");
        assert_eq!(found[0][0].0, "E103", "{direct}: {found:?}");
        assert_eq!(found[0], found[1], "{method}");
    }
}
