//! Compiles and plays a project of several files, and checks on the
//! way that the Problems panel, the whole project and the compiler report the
//! same errors.

use std::collections::BTreeSet;

use brink_db::{AnalysisOptions, Dialect, ProjectDb};
use brink_ir::Severity;

pub struct Played {
    /// The errors, each as its code and message. The Problems panel, the whole
    /// project and the compiler all agree on them.
    pub errors: Vec<String>,
    pub text: String,
}

/// Compile and play a `.brink` project. The first of `sources` is its entry.
pub fn play(sources: &[(&str, &str)]) -> Played {
    play_in(ProjectDb::new(), sources)
}

/// The same for `.ink` with `dialect = "brink"`.
pub fn play_ink(sources: &[(&str, &str)]) -> Played {
    let mut db = ProjectDb::new();
    db.set_analysis_options(AnalysisOptions {
        dialect: Dialect::Brink,
        ..AnalysisOptions::default()
    });
    play_in(db, sources)
}

fn play_in(mut db: ProjectDb, sources: &[(&str, &str)]) -> Played {
    let (entry, main) = sources[0];
    let mut sources = sources.to_vec();
    // As the compiler adds them.
    sources.sort_unstable();
    let files: Vec<_> = sources
        .iter()
        .map(|&(path, source)| db.set_file(path, source.to_owned()))
        .collect();
    db.set_entry(entry);

    let errors = |diagnostics: &[brink_ir::Diagnostic]| {
        let mut errors: Vec<_> = diagnostics
            .iter()
            .filter(|d| d.code.severity() == Severity::Error)
            .map(|d| format!("{} {}", d.code.as_str(), d.message))
            .collect();
        errors.sort();
        errors
    };
    let panel: Vec<_> = files
        .iter()
        .filter_map(|&file| db.diagnostics(file))
        .flatten()
        .cloned()
        .collect();
    let panel = errors(&panel);
    assert_eq!(panel, errors(&db.analysis().diagnostics), "{main}");
    assert_eq!(
        panel,
        errors(&db.analysis_for_members(&files).diagnostics),
        "{main}"
    );
    let product = db.story_data();
    let compiled = product.map_or_default(|p| errors(&p.errors));
    assert_eq!(panel, compiled, "{main}");

    let story = product.and_then(|p| p.story.as_ref());
    Played {
        text: story.map_or_default(|data| run(data)),
        errors: panel,
    }
}

/// Every list value in `data` says that it is from the lists that its items
/// are from, and no others.
fn lists_know_their_origin(data: &brink_format::StoryData) {
    let globals = data
        .variables
        .iter()
        .filter_map(|v| match &v.default_value {
            brink_format::Value::List(list) => Some(&**list),
            _ => None,
        });
    for list in globals.chain(&data.list_literals) {
        let items = data
            .list_items
            .iter()
            .filter(|i| list.items.contains(&i.id));
        let of_items: BTreeSet<_> = items.map(|item| item.origin.to_raw()).collect();
        let origins: BTreeSet<_> = list.origins.iter().map(|id| id.to_raw()).collect();
        // Without any, they are worked out from the items.
        assert!(
            origins.is_empty() || list.items.is_empty() || origins == of_items,
            "{list:?}"
        );
    }
}

fn run(data: &brink_format::StoryData) -> String {
    lists_know_their_origin(data);
    let linked = brink_runtime::link(data);
    assert!(linked.is_ok(), "{:?}", linked.err());
    let Ok((program, lines)) = linked else {
        return String::new();
    };
    let mut story = brink_runtime::Story::<brink_runtime::DotNetRng>::new(program.into(), lines);
    let steps = story.continue_maximally();
    assert!(steps.is_ok(), "{:?}", steps.err());
    steps
        .unwrap_or_default()
        .into_iter()
        .filter_map(|step| match step {
            brink_runtime::Step::Line(line) => Some(line.text),
            _ => None,
        })
        .collect()
}
