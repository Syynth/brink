//! Issue #3846: the lambdas in a file's `var` and `const` declarations are
//! inferred as one body per file, which follows what the lambdas call and
//! leaves other bodies alone.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use brink_analyzer::{Ty, declared_lambdas_def_id};
use brink_db::ProjectDb;
use brink_db::{AnalysisOptions, Dialect, TypePolicy};
use brink_ir::{DiagnosticCode, FileId};

fn project(source: &str) -> (ProjectDb, FileId) {
    let mut db = ProjectDb::new();
    let file = db.set_file("main.brink", source.to_owned());
    db.set_entry("main.brink");
    db.set_analysis_options(AnalysisOptions {
        dialect: Dialect::Brink,
        types: Some(TypePolicy::Strict),
        ..AnalysisOptions::default()
    });
    (db, file)
}

fn source(parameter: &str) -> String {
    format!(
        "var d = |x: int|: int {{ let b = helper(4); x }}\n\
         fn helper(n: {parameter}): int {{\n  return 1;\n}}\n\
         fn other(): int {{\n  return 2;\n}}\n"
    )
}

/// The Problems panel, the whole project and the language server's part of a
/// project each ask in their own way.
fn mistakes(db: &ProjectDb, file: FileId) -> [usize; 3] {
    let count = |diagnostics: &[brink_ir::Diagnostic]| {
        let mistakes = diagnostics
            .iter()
            .filter(|d| d.code == DiagnosticCode::E063);
        mistakes.count()
    };
    [
        count(db.diagnostics(file).unwrap()),
        count(&db.analysis().diagnostics),
        count(&db.analysis_for_members(&[file]).diagnostics),
    ]
}

#[test]
fn a_mistake_comes_and_goes_with_the_function_that_the_lambda_calls() {
    let (mut db, file) = project(&source("int"));
    assert_eq!(mistakes(&db, file), [0, 0, 0]);

    db.update_file("main.brink", source("string"));
    assert_eq!(mistakes(&db, file), [1, 1, 1]);

    db.update_file("main.brink", source("int"));
    assert_eq!(mistakes(&db, file), [0, 0, 0]);
}

#[test]
fn an_edit_to_another_function_leaves_the_lambdas_alone() {
    let (mut db, file) = project(&source("int"));
    let lambdas = declared_lambdas_def_id(file);
    let before = db.infer_body(lambdas).expect("the file has a lambda");
    assert_eq!(
        before
            .lambda_locals
            .values()
            .map(Ty::display)
            .collect::<Vec<_>>(),
        // `x` and `b`.
        ["int", "int"]
    );

    db.update_file("main.brink", source("int").replace("return 2", "return 3"));
    let after = db.infer_body(lambdas).expect("the file has a lambda");
    assert!(Arc::ptr_eq(&before, &after));
}

/// The body comes and goes with the last lambda.
#[test]
fn a_file_without_such_a_lambda_has_no_such_body() {
    let (mut db, file) = project("var d = 1\n");
    let lambdas = declared_lambdas_def_id(file);
    assert!(db.infer_body(lambdas).is_none());

    db.update_file("main.brink", "var d = |x: int|: int x\n".to_owned());
    assert!(db.infer_body(lambdas).is_some());

    db.update_file("main.brink", "var d = 1\n".to_owned());
    assert!(db.infer_body(lambdas).is_none());
}
