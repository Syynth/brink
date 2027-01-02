//! Renaming a variable that a tag reads a field of (#3965).

// Integration-test convention across this directory: helpers outside
// `#[test]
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
