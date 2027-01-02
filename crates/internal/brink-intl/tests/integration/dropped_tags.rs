//! Tags that a translation tool put into a line and that brink doesn't know.
//! They are left out of the translation, and `dropped_tags` names them (#2943,
//! #2944).

use brink_intl::{dropped_tags, xliff_to_lines_json};

/// A story with one line for each of `segments`, which are `<segment>`s without
/// their `<source>`.
fn document(segments: &[&str]) -> String {
    let unit = |(i, segment): (usize, &&str)| {
        format!(
            r#"<unit id="0x01:{i}" name="scene:{i}" brink:hash="aaa{i}"><originalData><data id="dspan0">{{"name":"b"}}</data><data id="d1">&lt;i&gt;</data></originalData><segment state="translated"><source>Hi</source>{segment}</segment></unit>"#
        )
    };
    let units: String = segments.iter().enumerate().map(unit).collect();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<xliff version="2.0" srcLang="en" trgLang="fr" xmlns="urn:oasis:names:tc:xliff:document:2.0"
       xmlns:x="urn:x" xmlns:brink="urn:brink:xliff:extensions:1.0">
  <file id="scene" brink:scope-id="0x01">{units}</file>
</xliff>"#
    )
}

/// The dropped tags of one line, and what brink reads for it.
#[expect(clippy::unwrap_used, reason = "test helper")]
fn read(segment: &str) -> (Vec<String>, String) {
    let doc = xliff2::read::read_xliff(&document(&[segment])).unwrap();
    let tags = dropped_tags(&doc).unwrap().into_iter().map(|d| d.tag);
    let lines = xliff_to_lines_json(&doc).unwrap();
    let content = &lines.scopes[0].lines[0].content;
    (tags.collect(), serde_json::to_string(content).unwrap())
}

#[test]
fn a_dropped_tag_is_named() {
    for (target, dropped, line) in [
        (
            r#"a<x:nbsp code="A0"/>b"#,
            &[r#"<x:nbsp code="A0"/>"#][..],
            r#""ab""#,
        ),
        // Written differently, but the same tag.
        ("a<x:nbsp></x:nbsp>b", &["<x:nbsp/>"], r#""ab""#),
        // Codes that the tool added itself.
        (
            r#"<ph id="1" equiv="\u{a0}"/>a<sc id="2" dataRef="d1"/>b<ec startRef="2"/>"#,
            &[
                "<ph id=\"1\" equiv=\"\u{a0}\"/>",
                r#"<sc id="2" dataRef="d1"/>"#,
                r#"<ec startRef="2"/>"#,
            ],
            r#"{"template":["a","b"]}"#,
        ),
        // The text inside is kept, and the tags in it are found.
        (
            r#"<pc id="1" dataRefStart="d1">a<x:br/></pc>b"#,
            &[r#"<pc id="1" dataRefStart="d1"></pc>"#, "<x:br/>"],
            r#"{"template":["a","b"]}"#,
        ),
        (
            r#"<mrk id="m" type="term">a<x:br/></mrk>"#,
            &["<x:br/>"],
            r#"{"template":["a"]}"#,
        ),
        (
            r#"<pc id="1" subType="brink:span" dataRefStart="dspan0">a<x:br/></pc>"#,
            &["<x:br/>"],
            r#"{"template":[{"span":{"name":"b","children":["a"]}}]}"#,
        ),
        // Code in a tag that should be empty.
        (
            r#"a<ph id="1">{0}</ph>"#,
            &[r#"<ph id="1">{0}</ph>"#],
            r#"{"template":["a"]}"#,
        ),
    ] {
        let target = target.replace("\\u{a0}", "\u{a0}");
        let expected = dropped.iter().map(ToString::to_string).collect();
        let found = read(&format!("<target>{target}</target>"));
        assert_eq!(found, (expected, line.to_owned()), "{target}");
    }

    let (tags, _) = read("<target>a</target><x:match><x:by>me</x:by></x:match>");
    assert_eq!(tags, ["<x:match><x:by>me</x:by></x:match>"]);
}

/// What brink reads, or what only says something about the text, isn't named.
#[test]
fn nothing_else_is_named() {
    for target in [
        "a",
        r#"<cp hex="1"></cp>"#,
        r#"a<ph id="s0" subType="brink:slot" equiv="{slot 0}"></ph>"#,
        r#"<ph id="s0" equiv="{slot 0}"/>"#,
        r#"<pc id="1" subType="brink:span" dataRefStart="dspan0">a</pc>"#,
        r#"<mrk id="m" type="comment" value="ok?">a</mrk>"#,
        r#"<sm id="m"/>a<em startRef="m"/>"#,
        "<x:comment>a</x:comment>",
    ] {
        let (tags, _) = read(&format!("<target>{target}</target>"));
        assert!(tags.is_empty(), "{target}: {tags:?}");
    }
    // Nothing is left out of a line that isn't translated.
    assert_eq!(read("").0, [""; 0]);
}

#[test]
fn the_message_names_the_line() {
    let xml = document(&["<target>a</target>", "<target>b<x:br/></target>"]);
    let doc = xliff2::read::read_xliff(&xml).unwrap();
    let messages: Vec<_> = dropped_tags(&doc)
        .unwrap()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        messages,
        ["line scene:1: brink doesn't know <x:br/> and leaves it out of the translation"]
    );
}
