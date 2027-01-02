//! Issue #3851: a block, a loop or a lambda can declare a variable with the
//! name of another one. Rename, go to definition and find references keep the
//! two apart.
//!
//! In every source here, `«` stands in front of each place that means the same
//! variable, declaration first unless the case says otherwise.

#![allow(clippy::expect_used)]

use brink_db::Dialect;
use brink_db::ProjectDb;
use rowan::TextSize;

/// The source without its marks, and where they were.
fn marked(source: &str) -> (String, Vec<usize>) {
    let mut marks = Vec::new();
    let mut out = String::new();
    for c in source.chars() {
        if c == '«' {
            marks.push(out.len());
        } else {
            out.push(c);
        }
    }
    (out, marks)
}

fn at(offset: usize) -> TextSize {
    TextSize::from(u32::try_from(offset).expect("a short source"))
}

/// From every marked place, the editor finds exactly the marked places.
fn check(path: &str, source: &str, name: &str) {
    let (source, marks) = marked(source);
    let mut session = ProjectDb::new();
    session.set_analysis_options(brink_db::AnalysisOptions {
        dialect: Dialect::Brink,
        ..brink_db::AnalysisOptions::default()
    });
    let file = session.set_file(path, source.clone());
    let analysis = session.analysis();
    let db = &session;

    let mut renamed = source.clone();
    for &mark in marks.iter().rev() {
        assert_eq!(&source[mark..mark + name.len()], name, "a misplaced mark");
        renamed.replace_range(mark..mark + name.len(), "renamed");
    }

    for &mark in &marks {
        let place = &source[mark..];

        let result = brink_ide::rename::rename_safe(&session, file, at(mark), "renamed")
            .expect("it can be renamed");
        assert_eq!(
            result.new_source.as_deref(),
            Some(&*renamed),
            "from: {place}"
        );
        assert!(result.safe, "{:?}, from: {place}", result.introduced);

        let range = brink_ide::rename::prepare_rename(db, analysis, file, at(mark));
        assert_eq!(
            range.map(|r| usize::from(r.start())..usize::from(r.end())),
            Some(mark..mark + name.len()),
            "from: {place}"
        );

        let mut found: Vec<usize> =
            brink_ide::navigation::find_references(db, analysis, file, at(mark), true)
                .iter()
                .map(|r| r.range.start().into())
                .collect();
        found.sort_unstable();
        assert_eq!(found, marks, "references from: {place}");

        let definition = brink_ide::navigation::goto_definition(db, analysis, file, at(mark))
            .expect("it has a definition");
        assert!(
            marks.contains(&definition.range.start().into()),
            "definition from: {place}"
        );
    }
}

/// A `.brink` story whose function `q` has this body.
fn check_fn(body: &str, name: &str) {
    let source = format!(
        "flow main() {{\n  {{q(5)}}\n  -> END\n}}\nfn dbl(n: int): int {{ return n * 2; }}\nfn q(x: int): int {{\n{body}\n}}\n"
    );
    check("main.brink", &source, name);
}

#[test]
fn a_block_variable_and_the_one_outside() {
    check_fn(
        "let y = 1;\nif x > 2 {\n  let «y = 2;\n  «y=3;\n  return «y;\n}\nreturn y;",
        "y",
    );
    check_fn(
        "let «y = 1;\nif x > 2 {\n  let y = 2;\n  y=3;\n  return y;\n}\nreturn «y;",
        "y",
    );
}

#[test]
fn a_block_variable_that_starts_from_the_one_outside() {
    check_fn(
        "let «y = 1;\nif x > 2 {\n  let y = «y+1;\n  return y;\n}\nreturn «y;",
        "y",
    );
    check_fn(
        "let y = 1;\nif x > 2 {\n  let «y = y+1;\n  return «y;\n}\nreturn y;",
        "y",
    );
}

#[test]
fn two_branches_with_their_own() {
    check_fn(
        "if x > 2 {\n  let «y = 1;\n  return «y;\n} else {\n  let y = 2;\n  return y;\n}",
        "y",
    );
    check_fn(
        "if x > 2 {\n  let y = 1;\n  return y;\n} else {\n  let «y = 2;\n  return «y;\n}",
        "y",
    );
}

#[test]
fn the_same_name_twice_in_a_block() {
    check_fn("let «y = 1;\nlet y = «y+1;\nreturn y;", "y");
    check_fn("let y = 1;\nlet «y = y+1;\nreturn «y;", "y");
}

#[test]
fn a_variable_with_the_name_of_a_parameter() {
    check(
        "main.brink",
        "flow main() {\n  {q(5)}\n  -> END\n}\nfn q(«x: int): int {\n  let w = «x;\n  let x = w+1;\n  return x;\n}\n",
        "x",
    );
    check_fn("let w = x;\nlet «x = w+1;\nreturn «x;", "x");
}

#[test]
fn two_loops_with_the_same_variable() {
    check_fn(
        "let s = 0;\nfor «i in [1] { s = «i; }\nfor i in [2] { s = i; }\nreturn s;",
        "i",
    );
    check_fn(
        "let s = 0;\nfor i in [1] { s = i; }\nfor «i in [2] { s = «i; }\nreturn s;",
        "i",
    );
}

#[test]
fn what_a_condition_binds() {
    check_fn(
        "let y = 1;\nif first([1]) as «y { return «y; }\nreturn y;",
        "y",
    );
    check_fn(
        "let «y = 1;\nif first([1]) as y { return y; }\nreturn «y;",
        "y",
    );
}

#[test]
fn a_lambda_parameter_and_the_variable_outside() {
    check_fn(
        "let y = 1;\nlet f = |«y: int|: int «y+5;\nreturn y+f(x);",
        "y",
    );
    check_fn(
        "let «y = 1;\nlet f = |y: int|: int y+5;\nreturn «y+f(x);",
        "y",
    );
}

#[test]
fn two_lambdas_with_the_same_parameter() {
    check_fn(
        "let f = |«y: int|: int «y+5;\nlet g = |y: int|: int y+6;\nreturn g(x)+f(x);",
        "y",
    );
    check_fn(
        "let f = |y: int|: int y+5;\nlet g = |«y: int|: int «y+6;\nreturn g(x)+f(x);",
        "y",
    );
}

#[test]
fn a_variable_in_a_lambda_with_the_name_of_its_parameter() {
    check_fn(
        "let f = |«y: int|: int { let y = «y+1; y };\nreturn f(x);",
        "y",
    );
    check_fn(
        "let f = |y: int|: int { let «y = y+1; «y };\nreturn f(x);",
        "y",
    );
}

#[test]
fn a_captured_variable_stays_the_same_one() {
    check_fn(
        "let «y = 1;\nlet f = |z: int|: int z+«y;\nreturn f(x);",
        "y",
    );
}

#[test]
fn a_method_call_on_a_block_variable() {
    check_fn(
        "let y = 1;\nif x > 2 {\n  let «y = 2;\n  return «y.dbl();\n}\nreturn y;",
        "y",
    );
}

#[test]
fn an_ink_block_variable_and_the_temp_outside() {
    check(
        "main.ink",
        "-> k\n=== k ===\n~ temp y = 1\n~ {\n  temp «y = 2\n  «y = 3\n}\n{y}\n-> END\n",
        "y",
    );
    check(
        "main.ink",
        "-> k\n=== k ===\n~ temp «y = 1\n~ {\n  temp y = 2\n  y = 3\n}\n{«y}\n-> END\n",
        "y",
    );
}

#[test]
fn a_space_after_the_name_stays() {
    check_fn("let «y = 1;\n«y = 3;\nreturn «y + 5;", "y");
    check(
        "main.brink",
        "struct «P { n: int }\nvar p: «P = «P { n: 1 }\nflow main() {\n  {q(p)}\n  -> END\n}\nfn q(x: «P ): int {\n  let a: «P = «P { n: 2 };\n  return x.n + a.n;\n}\n",
        "P",
    );
}

#[test]
fn an_ink_temp_that_is_declared_twice() {
    check(
        "main.ink",
        "-> k\n=== k ===\n~ temp «y = 1\n{«y}\n~ temp «y = 2\n{«y}\n-> END\n",
        "y",
    );
    check(
        "main.ink",
        "-> k(1)\n=== k(«y) ===\n{«y}\n~ temp «y = 2\n{«y}\n-> END\n",
        "y",
    );
}

/// The root content of a story's files shares its temps. That of another
/// file doesn't, and neither does a knot.
#[test]
fn an_ink_root_temp_in_several_files() {
    let files = [
        ("a.ink", "INCLUDE b.ink\n~ temp «x = 1\n{«x}\n"),
        (
            "b.ink",
            "{«x}\n~ temp «x = 2\n{«x}\n=== k ===\n~ temp x = 3\n{x}\n-> DONE\n",
        ),
        ("other.ink", "~ temp x = 4\n{x}\n"),
    ];
    let mut session = ProjectDb::new();
    let mut places = Vec::new();
    for (path, source) in files {
        let (source, marks) = marked(source);
        let file = session.set_file(path, source);
        places.extend(marks.into_iter().map(|mark| (file, mark)));
    }
    let analysis = session.analysis();
    let db = &session;

    for &(file, mark) in &places {
        let mut found: Vec<_> =
            brink_ide::navigation::find_references(db, analysis, file, at(mark), true)
                .iter()
                .map(|r| (r.file, usize::from(r.range.start())))
                .collect();
        found.sort_unstable();
        assert_eq!(found, places, "references from {file:?} {mark}");

        let renamed = brink_ide::rename::rename(db, analysis, file, at(mark), "renamed")
            .expect("a variable can be renamed");
        let mut edits: Vec<_> = renamed
            .edits
            .iter()
            .map(|e| (e.file, usize::from(e.range.start())))
            .collect();
        edits.sort_unstable();
        assert_eq!(edits, places, "edits from {file:?} {mark}");
    }
}
