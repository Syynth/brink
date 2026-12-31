//! Issue #3851: a block, a loop or a lambda can declare a variable with the
//! name of another one. Rename, go to definition and find references keep the
//! two apart.
//!
//! In every source here, `«` stands in front of each place that means the same
//! variable, declaration first unless the case says otherwise.

#![allow(clippy::expect_used)]

use brink_analyzer::Dialect;
use brink_ide::session::IdeSession;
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
    let mut session = IdeSession::new();
    session.set_language_dialect(Dialect::Brink);
    let file = session.update_and_analyze(path, source.clone());
    let analysis = session.analysis().expect("analysis");
    let db = session.db();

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
fn a_space_after_the_name_stays() {
    check_fn("let «y = 1;\n«y = 3;\nreturn «y + 5;", "y");
    check(
        "main.brink",
        "struct «P { n: int }\nvar p: «P = «P { n: 1 }\nflow main() {\n  {q(p)}\n  -> END\n}\nfn q(x: «P ): int {\n  let a: «P = «P { n: 2 };\n  return x.n + a.n;\n}\n",
        "P",
    );
}
