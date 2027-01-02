//! A name that is there twice. ink refuses such a story, and so does brink,
//! but brink can play it. So `E023`, `E026` and `E206` can be turned off
//! (#3983), and each story here is played that way too.

#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use brink_compiler::{AnalysisOptions, CompileError, CompileOutput, DiagnosticCode, LintLevel};
use brink_runtime::{DotNetRng, Step, Story};

use DiagnosticCode::{E023, E026, E206};

const OFF: [DiagnosticCode; 3] = [E023, E026, E206];

/// Compiles the first file, with these codes as warnings.
fn compile(files: &[(&str, &str)], warn: &[DiagnosticCode]) -> Result<CompileOutput, CompileError> {
    let sources: HashMap<&str, &str> = files.iter().copied().collect();
    let warn = warn
        .iter()
        .map(|c| (c.as_str().to_owned(), LintLevel::Warn));
    let warn: BTreeMap<String, LintLevel> = warn.collect();
    let mut options = AnalysisOptions::default();
    assert_eq!(options.apply_lint_overrides(&warn, None), []);
    let read = |path: &str| {
        let source = sources.get(path).map(|s| (*s).to_owned());
        source.ok_or_else(|| std::io::ErrorKind::NotFound.into())
    };
    brink_compiler::compile_with_options(files[0].0, read, options)
}

/// Each error as its code, the text it is at, and its message.
fn errors(files: &[(&str, &str)]) -> Vec<String> {
    let found = match compile(files, &[]) {
        Ok(_) => Vec::new(),
        Err(CompileError::Diagnostics(found)) => found,
        Err(other) => return vec![other.to_string()],
    };
    found
        .iter()
        .filter(|d| d.severity == brink_compiler::Severity::Error)
        .map(|d| format!("{} {}", d.code.as_str(), d.message))
        .collect()
}

fn play(files: &[(&str, &str)], warn: &[DiagnosticCode]) -> String {
    let output = compile(files, warn).unwrap();
    let (program, lines) = brink_runtime::link(&output.data).unwrap();
    let mut story = Story::<DotNetRng>::new(Arc::new(program), lines);
    let mut text = String::new();
    while let Step::Line(line) = story.continue_single().unwrap() {
        text.push_str(&line.text);
    }
    text
}

#[test]
fn two_globals_with_one_name() {
    for (source, error, text) in [
        (
            "VAR x = 1\nVAR x = 2\n{x}\n-> END\n",
            "E023 duplicate variable definition: `x`",
            "2\n",
        ),
        (
            "CONST c = 1\nCONST c = 2\n{c}\n-> END\n",
            "E023 duplicate constant definition: `c`",
            "2\n",
        ),
        (
            "LIST a = b\nLIST a = c\n{LIST_ALL(a)}\n-> END\n",
            "E023 duplicate list definition: `a`",
            "b, c\n",
        ),
        (
            "LIST a = b, c, b\n{LIST_ALL(a)}\n-> END\n",
            "E026 duplicate list item definition: `a.b`",
            "c, b\n",
        ),
        (
            "EXTERNAL f(x)\nEXTERNAL f(x)\n{f(2)}\n-> END\n== function f(x)\n~ return x\n",
            "E023 duplicate external function definition: `f`",
            "2\n",
        ),
    ] {
        assert_eq!(errors(&[("main.ink", source)]), [error], "{source}");
        assert_eq!(play(&[("main.ink", source)], &OFF), text, "{source}");
    }
}

/// ink has the constant too, but it drops the variable without a word.
#[test]
fn a_variable_and_a_constant_with_one_name() {
    for (source, error) in [
        (
            "VAR x = 1\nCONST x = 2\n{x}\n-> END\n",
            "E023 constant `x` has the name of a variable",
        ),
        (
            "CONST x = 2\nVAR x = 1\n{x}\n-> END\n",
            "E023 variable `x` has the name of a constant",
        ),
    ] {
        assert_eq!(errors(&[("main.ink", source)]), [error], "{source}");
        assert_eq!(play(&[("main.ink", source)], &OFF), "2\n", "{source}");
    }
}

/// As in ink, a constant can be there again with the same value.
#[test]
fn constants_with_the_same_value() {
    for (value, text) in [
        ("1", "1\n"),
        ("-1", "-1\n"),
        ("1.5", "1.5\n"),
        ("\"a b\"", "a b\n"),
    ] {
        let included = format!("CONST c = {value}\n");
        let main = format!("INCLUDE b.ink\nCONST c = {value}\nCONST c = {value}\n{{c}}\n-> END\n");
        let files = [("main.ink", main.as_str()), ("b.ink", included.as_str())];
        let output = compile(&files, &[]).unwrap();
        assert!(output.warnings.is_empty(), "{:?}", output.warnings);
        assert_eq!(play(&files, &[]), text);
    }
    for (first, second) in [("1", "1.0"), ("1", "\"1\""), ("1", "-1"), ("1", "d")] {
        let source = format!("CONST d = 1\nCONST c = {first}\nCONST c = {second}\n{{c}}\n");
        let expected = ["E023 duplicate constant definition: `c`"];
        assert_eq!(errors(&[("main.ink", &source)]), expected, "{source}");
    }
}

/// The names of an included file are the story's own.
#[test]
fn a_name_from_an_included_file() {
    let main = "INCLUDE b.ink\nVAR x = 1\n{x}\n-> END\n";
    let found = errors(&[("main.ink", main), ("b.ink", "VAR x = 2\n")]);
    assert_eq!(found, ["E023 duplicate variable definition: `x`"]);
}

/// Each is one that ink refuses too.
#[test]
fn one_name_for_two_kinds_of_things() {
    for (source, error, text) in [
        (
            "VAR foo = 1\n{foo}\n-> foo\n== foo\nx\n-> END\n",
            "variable `foo` has the name of a knot",
            "1\nx\n",
        ),
        (
            "CONST foo = 1\n{foo}\n-> foo\n== foo\nx\n-> END\n",
            "constant `foo` has the name of a knot",
            "1\nx\n",
        ),
        (
            "LIST foo = (a)\n{foo}\n-> foo\n== foo\nx\n-> END\n",
            "list `foo` has the name of a knot",
            "a\nx\n",
        ),
        (
            "LIST l = (foo)\n{l}\n-> foo\n== foo\nx\n-> END\n",
            "list item `foo` has the name of a knot",
            "foo\nx\n",
        ),
        (
            "LIST l = a\nVAR a = 2\n{a}\n-> END\n",
            "variable `a` has the name of a list item",
            "2\n",
        ),
        (
            "VAR l = 1\n-> k\n== k\n- (l) x\n-> END\n",
            "label `l` has the name of a variable",
            "x\n",
        ),
        (
            "-> k\n== k\n-> b\n= b\nx\n-> END\n== b\ny\n-> END\n",
            "stitch `b` has the name of a knot",
            "x\n",
        ),
        (
            "-> k\n== k\n- (k) x\n-> END\n",
            "label `k` has the name of a knot",
            "x\n",
        ),
        (
            "-> k.s\n== k\n- (l) x\n-> END\n= s\n- (l) y\n-> END\n",
            "label `l` has the name of another label",
            "y\n",
        ),
        (
            "-> k.s\n== k\n= s\n- (t) y\n-> END\n= t\nx\n-> END\n",
            "label `t` has the name of a stitch",
            "y\n",
        ),
        (
            "- (l) x\n-> k\n== k\n- (l) y\n-> END\n",
            "label `l` has the name of another label",
            "x\ny\n",
        ),
    ] {
        let error = format!("E206 {error}");
        assert_eq!(errors(&[("main.ink", source)]), [error], "{source}");
        assert_eq!(play(&[("main.ink", source)], &OFF), text, "{source}");
    }
}

#[test]
fn a_parameter_or_temp_with_a_name_that_is_taken() {
    for (source, error, text) in [
        (
            "VAR x = 1\n-> k(2)\n== k(x)\n{x}\n-> END\n",
            "parameter `x` has the name of a variable",
            "2\n",
        ),
        (
            "VAR x = 1\n-> k\n== k\n~ temp x = 2\n{x}\n-> END\n",
            "temp `x` has the name of a variable",
            "2\n",
        ),
        (
            "-> k(1)\n== k(x)\n~ temp x = 2\n{x}\n-> END\n",
            "temp `x` is already declared here",
            "2\n",
        ),
        (
            "~ temp x = 1\n{x}\n~ temp x = 2\n{x}\n-> END\n",
            "temp `x` is already declared here",
            "1\n2\n",
        ),
        (
            "-> k(1)\n== k(t)\n{t}\n-> END\n= s\n- (t) x\n-> END\n",
            "parameter `t` has the name of a label",
            "1\n",
        ),
        (
            "-> k.u\n== k\n= s\n- (t) x\n-> END\n= u\n~ temp t = 2\n{t}\n-> END\n",
            "temp `t` has the name of a label",
            "2\n",
        ),
        (
            "- (t) x\n-> k\n== k\n~ temp t = 2\n{t}\n-> END\n",
            "temp `t` has the name of a label",
            "x\n2\n",
        ),
    ] {
        let error = format!("E206 {error}");
        assert_eq!(errors(&[("main.ink", source)]), [error], "{source}");
        assert_eq!(play(&[("main.ink", source)], &OFF), text, "{source}");
    }
    // The main file and what it includes are one place.
    let main = "~ temp x = 1\nINCLUDE b.ink\n{x}\n-> END\n";
    let found = errors(&[("main.ink", main), ("b.ink", "~ temp x = 2\n")]);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0], "E206 temp `x` is already declared here");
}

/// Each is fine in ink.
#[test]
fn names_that_can_be_the_same() {
    for source in [
        "EXTERNAL v(x)\nVAR v = 1\n{v}\n-> END\n",
        "LIST a = x, y\nLIST b = x, z\n{a.x}{b.x}\n-> END\n",
        "-> k\n== k\n~ temp t = 1\n-> s\n= s\n~ temp t = 2\n{t}\n-> END\n",
        "-> k(1)\n== k(t)\n{t}\n-> s(2)\n= s(t)\n{t}\n-> END\n",
        "-> k\n== k\n-> s\n= s\n- (l) x\n-> u\n= u\n- (l) y\n-> END\n",
        "-> a\n== a\n= s\nx\n-> b\n== b\n= s\ny\n-> END\n",
        "- (t) x\n-> k\n== k\n= t\ny\n-> END\n",
        "CONST c = 1\n-> k\n== k\n- (c) x\n-> END\n",
    ] {
        assert_eq!(errors(&[("main.ink", source)]), [""; 0], "{source}");
    }
}

/// With `dialect = "brink"`, a story isn't for ink's own compiler.
#[test]
fn only_plain_ink_is_checked() {
    let source = "VAR x = 1\n-> k(2)\n== k(x: int)\n{x}\n-> END\n";
    let options = AnalysisOptions {
        dialect: brink_compiler::Dialect::Brink,
        ..AnalysisOptions::default()
    };
    let output =
        brink_compiler::compile_with_options("main.ink", |_| Ok(source.to_owned()), options);
    let warnings = output.unwrap().warnings;
    assert!(warnings.is_empty(), "{warnings:?}");
}
