//! Which checks run, for each kind of file and each `dialect` and `types`
//! setting. This is the table in `docs/frontend-split-plan.md`, step 1, as a
//! test: one example per group of checks, in each language that can write it.
//!
//! The story corpus can't stand in for this. No story in it reports `E079`,
//! `E080`, `E081`, `E084`, `E097`, `E102`, `E105`, `E106`, `E108`, `E109` or
//! `E138`, so switching one of those groups off by mistake would go unnoticed.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fmt::Write as _;

use brink_db::ProjectDb;
use brink_db::{AnalysisOptions, Dialect, TypePolicy};
use brink_ir::Diagnostic;

/// The settings, in the order [`row`] prints them.
const SETTINGS: [(Dialect, Option<TypePolicy>); 6] = [
    (Dialect::StrictInk, None),
    (Dialect::StrictInk, Some(TypePolicy::Gradual)),
    (Dialect::StrictInk, Some(TypePolicy::Strict)),
    (Dialect::Brink, None),
    (Dialect::Brink, Some(TypePolicy::Gradual)),
    (Dialect::Brink, Some(TypePolicy::Strict)),
];

fn codes<'a>(diagnostics: impl IntoIterator<Item = &'a Diagnostic>) -> Vec<&'static str> {
    let mut codes: Vec<_> = diagnostics.into_iter().map(|d| d.code.as_str()).collect();
    codes.sort_unstable();
    codes
}

/// Add one table cell: each code once, with how often it was reported.
fn cell(codes: &[&str], out: &mut String) {
    let cell: Vec<String> = codes
        .chunk_by(|a, b| a == b)
        .map(|same| match same.len() {
            1 => same[0].to_owned(),
            n => format!("{}x{n}", same[0]),
        })
        .collect();
    let cell = if cell.is_empty() {
        "-".to_owned()
    } else {
        cell.join(" ")
    };
    write!(out, " {cell} |").expect("writing to a string");
}

/// The codes a project reports under each setting. Whole-project analysis, the
/// per-file road and the member-set road have to agree on them.
fn row(files: &[(&str, &str)]) -> String {
    let mut out = String::new();
    for (dialect, types) in SETTINGS {
        let mut db = ProjectDb::new();
        db.set_analysis_options(AnalysisOptions {
            dialect,
            types,
            ..AnalysisOptions::default()
        });
        for (path, source) in files {
            db.set_file(path, (*source).to_owned());
        }
        db.set_entry(files[0].0);
        let ids: Vec<_> = db.file_ids().collect();

        let whole = codes(&db.analysis().diagnostics);
        let per_file = codes(
            ids.iter()
                .flat_map(|&id| db.diagnostics(id).expect("the file is tracked")),
        );
        let members = codes(&db.analysis_for_members(&ids).diagnostics);
        let setting = format!("dialect = {dialect:?}, types = {types:?}, files = {files:?}");
        assert_eq!(whole, per_file, "per-file road: {setting}");
        assert_eq!(whole, members, "member-set road: {setting}");

        cell(&whole, &mut out);
    }
    out
}

/// `(group, path, source)`.
const EXAMPLES: &[(&str, &str, &str)] = &[
    (
        "extensions",
        "m.ink",
        "=== k ===\n~ temp a = #[1]\n-> END\n",
    ),
    (
        "extensions",
        "m.brink",
        "var a = [1]\n\nflow main() {\n  Hi.\n  -> END\n}\n",
    ),
    (
        "annotations",
        "m.ink",
        "=== function f(x: Int): int ===\n~ return x\n",
    ),
    (
        "annotations",
        "m.brink",
        "fn f(x: Int): int {\n  return x;\n}\n",
    ),
    (
        "literals: field twice",
        "m.ink",
        "STRUCT P = #{x: int}\nVAR p: P = P#{x: 1, x: 2}\n-> END\n",
    ),
    (
        "literals: field twice",
        "m.brink",
        "struct P {\n  x: int,\n}\n\nvar p: P = P { x: 1, x: 2 }\n",
    ),
    (
        "literals: key type",
        "m.ink",
        "VAR m = 0\n=== k ===\n~ temp a = #{1.5: 1}\n-> END\n",
    ),
    ("literals: key type", "m.brink", "var m = Map { 1.5: 1 }\n"),
    (
        "literals: key twice",
        "m.ink",
        "=== k ===\n~ temp a = #{1: 1, 1: 2}\n-> END\n",
    ),
    (
        "literals: key twice",
        "m.brink",
        "var m = Map { 1: 1, 1: 2 }\n",
    ),
    (
        "literals: struct name",
        "m.ink",
        "STRUCT content = #{x: int}\n-> END\n",
    ),
    (
        "literals: struct name",
        "m.brink",
        "struct content {\n  x: int,\n}\n",
    ),
    (
        "function values: target",
        "m.ink",
        "VAR gold = 5\n=== k ===\n~ temp f = #fn(gold)\n-> END\n",
    ),
    (
        "function values: count",
        "m.ink",
        "=== function f(x: int): int ===\n~ return x\n=== k ===\n~ temp g = #fn(f, 1, 2)\n-> END\n",
    ),
    (
        "ref: temp",
        "m.ink",
        "=== function f(ref x: int) ===\n~ x = 1\n=== k ===\n~ temp t = 1\n~ f(ref t)\n-> END\n",
    ),
    (
        "ref: position",
        "m.ink",
        "VAR gold = 5\n=== k ===\n~ temp r = ref gold\n-> END\n",
    ),
    (
        "bare function names",
        "m.brink",
        "fn f(ref x: int) {\n  x = 1;\n}\n\nfn k() {\n  let g = f;\n}\n",
    ),
    ("reserved names", "m.ink", "=== display ===\nHi.\n-> END\n"),
    (
        "reserved names",
        "m.brink",
        "flow display() {\n  Hi.\n  -> END\n}\n",
    ),
    (
        "effects: unknown name",
        "m.ink",
        "=== function f(): int ===\n@[effects(reads(nope))]\n~ return 1\n",
    ),
    (
        "effects: unknown name",
        "m.brink",
        "@[effects(reads(nope))]\nfn f(): int {\n  return 1;\n}\n",
    ),
    (
        "effects: exceeded",
        "m.ink",
        "VAR gold = 0\n=== function f(): int ===\n@[effects(pure)]\n~ return gold\n",
    ),
    (
        "effects: exceeded",
        "m.brink",
        "var gold = 0\n\n@[effects(pure)]\nfn f(): int {\n  return gold;\n}\n",
    ),
    (
        "effects: silent",
        "m.ink",
        "=== k ===\n@[effects(silent)]\nHi.\n-> END\n",
    ),
    (
        "effects: silent",
        "m.brink",
        "@[effects(silent)]\nflow k() {\n  Hi.\n  -> END\n}\n",
    ),
    (
        "effects: total",
        "m.ink",
        "=== function f(a: int, b: int): int ===\n@[effects(total)]\n~ return a / b\n",
    ),
    (
        "effects: total",
        "m.brink",
        "@[effects(total)]\nfn f(a: int, b: int): int {\n  return a / b;\n}\n",
    ),
    (
        "effects: await",
        "m.ink",
        "VAR on = false\n=== function f(): bool ===\n~ on = true\n~ return true\n=== k ===\n~ await f()\n-> END\n",
    ),
    (
        "effects: await",
        "m.brink",
        "var on = false\n\nfn f(): bool {\n  on = true;\n  return true;\n}\n\nflow k() {\n  ~ until f()\n  -> END\n}\n",
    ),
    (
        "effects: callback",
        "m.ink",
        "VAR seen = 0\n=== function spy(n: int): int ===\n~ seen = n\n~ return n\n=== k ===\n~ temp a = map(#[1], #fn(spy))\n-> END\n",
    ),
    (
        "effects: callback",
        "m.brink",
        "var seen = 0\n\nfn spy(n: int): int {\n  seen = n;\n  return n;\n}\n\nfn f(): Array<int> {\n  return map([1], spy);\n}\n",
    ),
    (
        "strict types",
        "m.ink",
        "=== function f(x) ===\n~ return x\n",
    ),
    ("strict types", "m.brink", "fn f(x) {\n  return x;\n}\n"),
];

/// Two files that each declare a function `f`. A `.brink` file is always its
/// own module, and `#@module` makes an `.ink` file one.
const TWO_MODULES: [(&str, [(&str, &str); 2]); 2] = [
    (
        "ink",
        [
            (
                "a.ink",
                "#@module(a)\nINCLUDE b.ink\n=== function f() ===\n~ return\n",
            ),
            ("b.ink", "#@module(b)\n=== function f() ===\n~ return\n"),
        ],
    ),
    (
        "brink",
        [
            ("a.brink", "fn f() {\n  return;\n}\n"),
            ("b.brink", "fn f() {\n  return;\n}\n"),
        ],
    ),
];

/// A `.brink` file that breaks a rule of each whole-project check: types,
/// effects, and (with its neighbour) one name in two modules.
const MIXED_BRINK: [(&str, &str); 2] = [
    (
        "a.brink",
        "var gold = 0\n\nfn f(x) {\n  return x;\n}\n\n@[effects(pure)]\nfn g(): int {\n  return gold;\n}\n",
    ),
    ("b.brink", "fn f(x: int): int {\n  return x;\n}\n"),
];

#[test]
fn each_rule_set_runs_its_own_checks() {
    let mut table = String::new();
    for (group, path, source) in EXAMPLES {
        writeln!(table, "{group} ({path}) |{}", row(&[(path, source)])).unwrap();
    }
    for (language, files) in TWO_MODULES {
        writeln!(
            table,
            "one name in two modules ({language}) |{}",
            row(&files)
        )
        .unwrap();
    }
    assert_eq!(table.trim_end(), ONE_LANGUAGE.trim(), "\n{table}");
}

/// The same, for a project with files in both languages.
#[test]
fn a_mixed_project_checks_each_file_by_its_own_rules() {
    let ink = ("m.ink", "=== k ===\nHi.\n-> END\n");
    let mut table = String::new();
    writeln!(table, "ink alone |{}", row(&[ink])).unwrap();
    writeln!(table, "brink alone |{}", row(&MIXED_BRINK)).unwrap();
    let both = [ink, MIXED_BRINK[0], MIXED_BRINK[1]];
    writeln!(table, "both |{}", row(&both)).unwrap();
    assert_eq!(table.trim_end(), MIXED.trim(), "\n{table}");
}

/// Columns: strict-ink with `types` unset, gradual and strict, then brink with
/// the same three.
const ONE_LANGUAGE: &str = "
extensions (m.ink) | E051 | E051 | E051 E064 | - | - | - |
extensions (m.brink) | - | - | - | - | - | - |
annotations (m.ink) | E051x2 | E051x2 | E051x2 E064 | E061 E065 | E061 | E061 E065 |
annotations (m.brink) | E061 E065 | E061 E065 | E061 E065 | E061 E065 | E061 E065 | E061 E065 |
literals: field twice (m.ink) | E051x3 | E051x3 | E051x3 E064 | E084 | E084 | E084 |
literals: field twice (m.brink) | E084 | E084 | E084 | E084 | E084 | E084 |
literals: key type (m.ink) | E051 | E051 | E051 E064 | E106 | E106 | E106 |
literals: key type (m.brink) | E106 | E106 | E106 | E106 | E106 | E106 |
literals: key twice (m.ink) | E051 | E051 | E051 E064 | E138 | E138 | E138 |
literals: key twice (m.brink) | E138 | E138 | E138 | E138 | E138 | E138 |
literals: struct name (m.ink) | E051 | E051 | E051 E064 | E188 | E188 | E188 |
literals: struct name (m.brink) | E188 | E188 | E188 | E188 | E188 | E188 |
function values: target (m.ink) | E051 | E051 | E051 E064 | E065 E079 | E079 | E065 E079 |
function values: count (m.ink) | E051x3 | E051x3 | E051x3 E064 | E081 | E081 | E081 |
ref: temp (m.ink) | E051x2 | E051x2 | E051x2 E064 | E080 | E080 | E080 |
ref: position (m.ink) | E051 | E051 | E051 E064 | E065 E097 | E097 | E065 E097 |
bare function names (m.brink) | E065 E080 | E065 E080 | E065 E080 | E065 E080 | E065 E080 | E065 E080 |
reserved names (m.ink) | - | - | E064 | E113 | E113 | E113 |
reserved names (m.brink) | E113 | E113 | E113 | E113 | E113 | E113 |
effects: unknown name (m.ink) | E051x2 | E051x2 | E051x2 E064 | E102 | E102 | E102 |
effects: unknown name (m.brink) | E102 | E102 | E102 | E102 | E102 | E102 |
effects: exceeded (m.ink) | E051x2 | E051x2 | E051x2 E064 | E103 | E103 | E103 |
effects: exceeded (m.brink) | E103 | E103 | E103 | E103 | E103 | E103 |
effects: silent (m.ink) | E051 | E051 | E051 E064 | E108 | E108 | E108 |
effects: silent (m.brink) | E108 | E108 | E108 | E108 | E108 | E108 |
effects: total (m.ink) | E051x4 | E051x4 | E051x4 E064 | E109 | E109 | E109 |
effects: total (m.brink) | E109 | E109 | E109 | E109 | E109 | E109 |
effects: await (m.ink) | E051x2 | E051x2 | E051x2 E064 | E105 | E105 | E105 |
effects: await (m.brink) | E105 | E105 | E105 | E105 | E105 | E105 |
effects: callback (m.ink) | E051x5 | E051x5 | E051x5 E064 | E119 | E119 | E119 |
effects: callback (m.brink) | E119 | E119 | E119 | E119 | E119 | E119 |
strict types (m.ink) | - | - | E064 | E065x2 | - | E065x2 |
strict types (m.brink) | E065x2 | E065x2 | E065x2 | E065x2 | E065x2 | E065x2 |
one name in two modules (ink) | E022 E051x2 | E022 E051x2 | E022 E051x2 E064 | - | - | - |
one name in two modules (brink) | - | - | - | - | - | - |
";

/// Same columns as [`ONE_LANGUAGE`].
const MIXED: &str = "
ink alone | - | - | E064 | - | - | - |
brink alone | E065x2 E103 | E065x2 E103 | E065x2 E103 | E065x2 E103 | E065x2 E103 | E065x2 E103 |
both | E065x2 E103 | E065x2 E103 | E064 E065x2 E103 | E065x2 E103 | E065x2 E103 | E065x2 E103 |
";
