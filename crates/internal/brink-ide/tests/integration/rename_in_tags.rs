//! Renaming a variable when a tag reads one of its fields. This used to
//! replace all of `old.a` in the tag (#3965).

// Integration-test convention across this directory: helpers outside test
// functions are not covered by clippy.toml's test carve-out.
#![allow(clippy::expect_used)]

use brink_db::Dialect;
use brink_ide::rename::rename;
use brink_ide::session::IdeSession;

fn renamed(source: &str, at: &str, to: &str) -> String {
    let mut session = IdeSession::new();
    session.set_language_dialect(Dialect::Brink);
    let id = session.update_and_analyze("story.ink", source.to_owned());
    let analysis = session.analysis().expect("analysis");
    let at = source.find(at).expect("is in the story");
    let at = u32::try_from(at).expect("is a short story").into();
    let result = rename(session.db(), analysis, id, at, to).expect("can be renamed");
    let mut edits = result.edits;
    edits.sort_by_key(|edit| std::cmp::Reverse(edit.range.start()));
    let mut text = source.to_owned();
    for edit in edits {
        text.replace_range(std::ops::Range::<usize>::from(edit.range), &edit.new_text);
    }
    text
}

#[test]
fn only_the_variable_is_replaced() {
    let story = |record: &str, name: &str| {
        format!(
            "STRUCT P = #{{a: int}}\n{record}VAR {name} = P #{{a: 1}}\n\
             Hi {{{name}.a}} # a {{{name}.a}}\n* go # {{{name}.a}}\n- -> END\n"
        )
    };
    let after = renamed(&story("", "old"), "old", "other");
    assert_eq!(after, story("#@was(old)\n", "other"));
}
