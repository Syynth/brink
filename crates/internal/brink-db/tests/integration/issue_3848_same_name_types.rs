//! Issue #3848: each variable has its own type, also if another one in the
//! same function has its name. The Problems panel, the whole project and the
//! language server's part of a project each ask in their own way.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use brink_analyzer::{AnalysisOptions, Dialect, TypePolicy};
use brink_db::ProjectDb;
use brink_ir::{FileId, Severity};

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

/// What each of the three finds, as codes with the marked text.
fn errors(db: &ProjectDb, file: FileId) -> [Vec<String>; 3] {
    let source = db.source(file).unwrap();
    let codes = |diagnostics: &[brink_ir::Diagnostic]| {
        diagnostics
            .iter()
            .filter(|d| d.code.severity() == Severity::Error)
            .map(|d| {
                let at = &source[std::ops::Range::from(d.range)];
                format!("{} {at}", d.code.as_str())
            })
            .collect()
    };
    [
        codes(db.diagnostics(file).unwrap()),
        codes(&db.analysis().diagnostics),
        codes(&db.analysis_for_members(&[file]).diagnostics),
    ]
}

const PLACES: [(&str, &str); 3] = [
    ("fn d(x: int): int { ", " }\n"),
    (
        "fn t(): int { let d = |x: int|: int { ",
        " }; return d(5); }\n",
    ),
    ("var d = |x: int|: int { ", " }\n"),
];

#[test]
fn a_mistake_with_one_of_two_comes_and_goes() {
    for (before, after) in PLACES {
        let source = |rest: &str| {
            format!("{before}let y = 1; if x > 2 {{ let y = \"s\"; {rest} }} return y;{after}")
        };
        let (mut db, file) = project(&source(""));
        assert_eq!(
            errors(&db, file),
            [const { Vec::<String>::new() }; 3],
            "{before}"
        );

        db.update_file("main.brink", source("y = 2;"));
        assert_eq!(
            errors(&db, file),
            [(); 3].map(|()| vec!["E066 y".to_owned()]),
            "{before}"
        );

        db.update_file("main.brink", source(""));
        assert_eq!(
            errors(&db, file),
            [const { Vec::<String>::new() }; 3],
            "{before}"
        );
    }
}

/// The per-function results the editor asks for agree with the whole
/// project's.
#[test]
fn one_function_and_the_whole_project_agree() {
    let bodies = PLACES.iter().enumerate().map(|(n, (before, after))| {
        let before = before
            .replace("fn d", &format!("fn d{n}"))
            .replace("fn t", &format!("fn t{n}"))
            .replace("var d", &format!("var d{n}"));
        format!("{before}let y = 1; for y in [\"a\"] {{ let x = [y]; }} return y;{after}")
    });
    let source: String = bodies.collect();
    let (db, file) = project(&source);
    let mut bodies = 0;
    for (id, body) in &db.type_inference().bodies {
        assert_eq!(db.infer_body(*id), Some(Arc::new(body.clone())));
        bodies += 1;
    }
    assert_eq!(bodies, 3, "two functions, and the lambda in `var`");
    let hir = db.hir(file).unwrap();
    let analysis = db.analysis();
    let pure = brink_analyzer::infer_project(
        &[(file, hir)],
        &analysis.index,
        &analysis.resolutions,
        None,
        &std::collections::BTreeMap::new(),
    );
    assert_eq!(pure.bodies, db.type_inference().bodies);
}
