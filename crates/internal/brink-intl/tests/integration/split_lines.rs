//! A line that a translation tool split into several segments, one for each
//! sentence (#3996).

use brink_intl::{lines_json_to_xliff, regenerate_locale, xliff_to_lines_json};
use xliff2::{State, SubUnit};

const STORY: &str = "Hello there. How are you?\n-> END\n";
const LINE: &str = "<source>Hello there. How are you?</source>";

/// The line as brink reads it from `segments`, and the state of its only
/// segment after `regenerate_locale`.
#[expect(clippy::unwrap_used, reason = "test helper")]
fn read(segments: &str) -> (String, Option<State>) {
    let out = brink_compiler::compile("s.ink", |_| Ok(STORY.to_owned())).unwrap();
    let export = brink_intl::export_lines(&out.data, 1);
    let xml = xliff2::write::to_string(&lines_json_to_xliff(&export, "en", Some("fr"))).unwrap();
    let start = xml.find("<segment").unwrap();
    let end = xml.find("</segment>").unwrap() + "</segment>".len();
    assert!(xml[start..end].contains(LINE), "{xml}");
    let xml = format!("{}{segments}{}", &xml[..start], &xml[end..]);

    let doc = xliff2::read::read_xliff(&xml).unwrap();
    let lines = xliff_to_lines_json(&doc).unwrap();
    let content = serde_json::to_string(&lines.scopes[0].lines[0].content).unwrap();

    let again = regenerate_locale(&out.data, 1, "en", &doc).unwrap();
    let kept = xliff_to_lines_json(&again).unwrap();
    assert_eq!(
        kept.scopes[0].lines[0].content,
        lines.scopes[0].lines[0].content
    );
    let SubUnit::Segment(segment) = &again.files[0].units[0].sub_units[0] else {
        return (content, None);
    };
    (content, segment.state)
}

#[test]
fn every_segment_of_a_line_is_read() {
    let first = r#"<segment state="final"><source>Hello there.</source><target>Bonjour.</target></segment>"#;
    let space = "<ignorable><source> </source></ignorable>";
    let second = r#"<segment state="translated"><source>How are you?</source><target>Comment vas-tu ?</target></segment>"#;
    assert_eq!(
        read(&format!("{first}{space}{second}")),
        (
            r#""Bonjour. Comment vas-tu ?""#.to_owned(),
            Some(State::Translated)
        )
    );

    // What isn't translated yet is shown as it is, as for a whole line.
    let open = "<segment><source>How are you?</source></segment>";
    assert_eq!(
        read(&format!("{first}{space}{open}")),
        (
            r#""Bonjour. How are you?""#.to_owned(),
            Some(State::Initial)
        )
    );

    // One segment is as before.
    let whole = format!(r#"<segment state="final">{LINE}<target>Salut !</target></segment>"#);
    assert_eq!(
        read(&whole),
        (r#""Salut !""#.to_owned(), Some(State::Final))
    );
}

/// Codes stay where they are, in every segment.
#[test]
fn codes_in_every_segment_are_read() {
    let slot = |n| format!(r#"<ph id="s{n}" subType="brink:slot" equiv="{{slot {n}}}"/>"#);
    let segments = format!(
        "<segment><source>a</source><target>a {}</target></segment>\
         <segment><source>b</source><target>b {}</target></segment>",
        slot(0),
        slot(1),
    );
    let doc = xliff2::read::read_xliff(&format!(
        r#"<xliff version="2.0" srcLang="en" xmlns="urn:oasis:names:tc:xliff:document:2.0" xmlns:brink="urn:brink:xliff:extensions:1.0"><file id="f" brink:scope-id="0x01"><unit id="0x01:0" brink:hash="a">{segments}</unit></file></xliff>"#
    ))
    .unwrap();
    let lines = xliff_to_lines_json(&doc).unwrap();
    assert_eq!(
        serde_json::to_string(&lines.scopes[0].lines[0].content).unwrap(),
        r#"{"template":["a ",{"slot":0},"b ",{"slot":1}]}"#
    );
}
