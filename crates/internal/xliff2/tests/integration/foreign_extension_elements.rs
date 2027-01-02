//! #1824: `read_inline_content`'s catch-alls silently discard translator
//! text carried inside an XML element the reader does not recognize.
//!
//! `read_inline_content` (`crates/internal/xliff2/src/read/inline.rs`)
//! already matches every element in XLIFF 2.0's closed inline-markup
//! vocabulary (Core, §5.4-5.6: `<ph>`, `<pc>`, `<sc>`/`<ec>`, `<mrk>`,
//! `<sm>`/`<em>`; plus `<cp>`, the code-point escape). Anything else
//! encountered inside a `<source>`/`<target>` is by construction a
//! TMS-authored extension element (XLIFF 2.0 §10, Extensions) — brink's own
//! exporter never emits an inline element outside that closed set. Before
//! this fix:
//!
//! - An unrecognized `Event::Start` routed to `skip_element`, which
//!   discards every byte of text nested inside it — the exact "same class
//!   of bug as #1799/#1811/#1812" (silent drop of translator work), just
//!   one crate down from where #1821 closed it in `brink-intl`.
//! - An unrecognized `Event::Empty` hit a bare `_ => {}` no-op — safe by
//!   construction (an empty element is self-closing, so it can never carry
//!   character data), but undocumented as such, which this file also pins.
//!
//! These tests read a raw, hand-written TMS-shaped `.xlf` string through
//! `xliff2::read::read_xliff` — the exact function `brink compile-locale`
//! and `brink regenerate-xliff` call on a translator-returned file
//! (`crates/brink-cli/src/main.rs::run_compile_locale`/`run_regenerate_xliff`)
//! — so this exercises the real XML-reading boundary, not a hand-built
//! `Document`.

use xliff2::{ExtensionElement, ExtensionNode, InlineElement, SubUnit};

/// Parse `xml` and return the `<target>` inline elements of its first
/// segment. Returns `Err` (rather than unwrapping/panicking, per the house
/// rule that a `panic!`/`unwrap_or_else(|| panic!)` in a test *helper* is
/// not exempt from `clippy::panic`) so every caller — a `#[test]` fn, where
/// `.unwrap()` is the house convention — does its own unwrapping.
fn target_elements(xml: &str) -> Result<Vec<InlineElement>, String> {
    let doc = xliff2::read::read_xliff(xml).map_err(|e| e.to_string())?;
    let SubUnit::Segment(seg) = &doc.files[0].units[0].sub_units[0] else {
        return Err("expected a <segment> sub-unit".to_owned());
    };
    let target = seg
        .target
        .as_ref()
        .ok_or_else(|| "expected a <target>".to_owned())?;
    Ok(target.elements.clone())
}

fn unknown(name: &str, attributes: &[(&str, &str)]) -> InlineElement {
    let owned = |(key, value): &(&str, &str)| ((*key).to_owned(), (*value).to_owned());
    InlineElement::Unknown(ExtensionElement {
        namespace: String::new(),
        local_name: name.to_owned(),
        attributes: attributes.iter().map(owned).collect(),
        children: Vec::new(),
    })
}

fn document(segment: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<xliff version="2.0" srcLang="en" trgLang="fr"
       xmlns="urn:oasis:names:tc:xliff:document:2.0" xmlns:x="urn:x">
  <file id="root">
    <unit id="u1">
      {segment}
    </unit>
  </file>
</xliff>"#
    )
}

/// What a tool puts into a file stays in it when brink writes the file again,
/// also where XLIFF has no place for it (#2943, #2944).
#[test]
fn what_xliff_does_not_know_is_written_again() {
    for target in [
        "a<x:nbsp/>b",
        r#"a<x:char code="A0" a="1"/>b"#,
        r#"<pc id="1">a<x:nbsp/></pc>"#,
        r#"a<ph id="1" equiv="x">{0} <x:i>&lt;i&gt;</x:i><![CDATA[<b>]]></ph>b"#,
        r#"a<sc id="1">&lt;b&gt;</sc>b<ec startRef="1">&lt;/b&gt;</ec>"#,
        r#"a<sm id="m1">note</sm>b<em startRef="m1" x:by="me">end</em>"#,
    ] {
        for segment in [
            format!("<segment><source>s</source><target>{target}</target></segment>"),
            format!("<ignorable><source>s</source><target>{target}</target></ignorable>"),
        ] {
            let doc = xliff2::read::read_xliff(&document(&segment)).unwrap();
            let written = xliff2::write::to_string(&doc).unwrap();
            assert!(written.contains(target), "{target}\n{written}");
            assert_eq!(xliff2::read::read_xliff(&written).unwrap(), doc);
        }
    }
    for element in ["segment", "ignorable"] {
        let notes = r#"<x:match quality="80"><x:by>me</x:by></x:match>"#;
        let xml = document(&format!(
            r#"<{element} x:status="ok"><source>s</source><target>t</target>{notes}<x:done/></{element}>"#
        ));
        let doc = xliff2::read::read_xliff(&xml).unwrap();
        let written = xliff2::write::to_string(&doc).unwrap();
        for kept in [notes, "<x:done/>", r#"x:status="ok""#] {
            assert!(written.contains(kept), "{kept}\n{written}");
        }
        assert_eq!(xliff2::read::read_xliff(&written).unwrap(), doc);
    }
}

/// `<ph …></ph>` is the same as `<ph …/>` in XML, and so is `<cp …></cp>`.
#[test]
fn an_empty_element_with_an_end_tag_is_the_same() {
    for (short, long) in [
        (r#"<ph id="1"/>"#, r#"<ph id="1"></ph>"#),
        (r#"<ph id="1"/>"#, "<ph id=\"1\">\n  </ph>"),
        (r#"<cp hex="1"/>"#, r#"<cp hex="1"></cp>"#),
        (r#"<x:nbsp a="1"/>"#, r#"<x:nbsp a="1"></x:nbsp>"#),
    ] {
        let read = |tag| {
            target_elements(&document(&format!(
                "<segment><source>s</source><target>a{tag}b</target></segment>"
            )))
        };
        let elements = read(short).unwrap();
        assert_eq!(elements.len(), 3);
        assert_eq!(elements, read(long).unwrap(), "{long}");
    }
    let xml =
        document(r#"<segment><source>s</source><target><ph id="1">{0}</ph></target></segment>"#);
    let elements = target_elements(&xml).unwrap();
    let text = [ExtensionNode::Text("{0}".to_owned())];
    assert!(
        matches!(&elements[..], [InlineElement::Ph(ph)] if ph.extensions.content == text),
        "{elements:?}"
    );
}

/// A single foreign wrapper element (`<mq:comment>`, a memoQ-style QA
/// annotation) directly wraps translator text with no other structure.
/// This is the minimal case: one `Event::Start` catch-all, one run of text.
#[test]
fn text_inside_a_single_unknown_wrapper_survives() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<xliff version="2.0" srcLang="en" trgLang="fr"
       xmlns="urn:oasis:names:tc:xliff:document:2.0"
       xmlns:mq="urn:tms:memoq:extensions:1.0">
  <file id="root">
    <unit id="u1">
      <segment state="translated">
        <source>Hello world</source>
        <target><mq:comment id="c1">le monde</mq:comment></target>
      </segment>
    </unit>
  </file>
</xliff>"#;

    assert_eq!(
        target_elements(xml).unwrap(),
        vec![InlineElement::Text("le monde".to_owned())],
        "text wrapped in a single unrecognized extension element must survive, \
         not vanish into skip_element"
    );
}

/// Nested depth, CDATA, and mixed known/unknown siblings all in one
/// `<target>`: `<mq:comment>` (unknown) wraps `<mq:reason>` (unknown,
/// nested one level deeper) containing a CDATA section, followed by a
/// sibling text run inside the same `<mq:comment>`; the comment is
/// followed by an unrecognized *empty* element (`<mq:flag/>`, the
/// `Event::Empty` catch-all) and then more plain text.
///
/// Every one of translator's text fragments — "Bonjour ", the CDATA
/// reason, "le monde", and "!" — must reach `elements`. Adjacent
/// character data coalesces across a splice boundary exactly as it does
/// elsewhere in this function (#1824) — "Bonjour " stays its own node
/// here only because a `CData` node never merges with a neighboring
/// `Text` node, not because the wrapper boundary itself blocks merging.
#[test]
fn nested_depth_cdata_and_mixed_known_unknown_siblings_all_survive() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<xliff version="2.0" srcLang="en" trgLang="fr"
       xmlns="urn:oasis:names:tc:xliff:document:2.0"
       xmlns:mq="urn:tms:memoq:extensions:1.0">
  <file id="root">
    <unit id="u1">
      <segment state="translated">
        <source>Hello world</source>
        <target>Bonjour <mq:comment id="c1"><mq:reason><![CDATA[QA <flag>]]></mq:reason>le monde</mq:comment><mq:flag id="f1"/>!</target>
      </segment>
    </unit>
  </file>
</xliff>"#;

    assert_eq!(
        target_elements(xml).unwrap(),
        vec![
            InlineElement::Text("Bonjour ".to_owned()),
            InlineElement::CData("QA <flag>".to_owned()),
            InlineElement::Text("le monde".to_owned()),
            unknown("mq:flag", &[("id", "f1")]),
            InlineElement::Text("!".to_owned()),
        ],
        "nested unknown elements, CDATA, an unknown empty-element sibling, \
         and surrounding known text must all survive together"
    );
}

/// A *known* inline element (`<ph>`) nested inside an unknown wrapper must
/// still decode as itself, not get flattened into opaque skipped bytes —
/// proving the fix recurses through `read_inline_content` (which still
/// dispatches on recognized names) rather than just harvesting raw text.
#[test]
fn known_element_nested_inside_unknown_wrapper_still_decodes() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<xliff version="2.0" srcLang="en" trgLang="fr"
       xmlns="urn:oasis:names:tc:xliff:document:2.0"
       xmlns:mq="urn:tms:memoq:extensions:1.0">
  <file id="root">
    <unit id="u1">
      <segment state="translated">
        <source>Hello world</source>
        <target><mq:comment id="c1">before <ph id="ph1" equiv="*"/> after</mq:comment></target>
      </segment>
    </unit>
  </file>
</xliff>"#;

    assert_eq!(
        target_elements(xml).unwrap(),
        vec![
            InlineElement::Text("before ".to_owned()),
            InlineElement::Ph(xliff2::Ph {
                id: "ph1".to_owned(),
                data_ref: None,
                equiv: Some("*".to_owned()),
                disp: None,
                sub_type: None,
                extensions: xliff2::Extensions::default(),
            }),
            InlineElement::Text(" after".to_owned()),
        ],
        "a known <ph> nested inside an unrecognized wrapper must still \
         decode as InlineElement::Ph, not be swallowed as opaque text"
    );
}

/// An unknown element without text is kept, for its attributes can stand for
/// something, and the text around it isn't disturbed (#2943).
#[test]
fn unknown_empty_element_alone_is_kept() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<xliff version="2.0" srcLang="en" trgLang="fr"
       xmlns="urn:oasis:names:tc:xliff:document:2.0"
       xmlns:mq="urn:tms:memoq:extensions:1.0">
  <file id="root">
    <unit id="u1">
      <segment state="translated">
        <source>Hello world</source>
        <target>Bonjour <mq:flag id="f1" severity="low"/>le monde</target>
      </segment>
    </unit>
  </file>
</xliff>"#;

    assert_eq!(
        target_elements(xml).unwrap(),
        vec![
            InlineElement::Text("Bonjour ".to_owned()),
            unknown("mq:flag", &[("id", "f1"), ("severity", "low")]),
            InlineElement::Text("le monde".to_owned()),
        ]
    );
}

/// Text immediately preceding a wrapper must coalesce with the wrapper's
/// own leading text, exactly as if the wrapper were not there at all —
/// pinning the fix that routes recursed `Text` children through
/// `push_text` instead of splicing them in with a bare `extend` (#1824
/// follow-up). Before that fix this produced two adjacent `Text` nodes
/// (`"Bonjour "`, `"le monde"`), which flips
/// `brink_intl::xliff_convert::inline_to_content`'s
/// `ContentJson::Plain`-vs-`ContentJson::Template` decision downstream —
/// see `tms_extension_wrapped_text_survives_the_real_import_path` in
/// `brink-intl`'s `xliff_roundtrip.rs` for the end-to-end assertion.
#[test]
fn leading_text_coalesces_with_wrapper_first_child() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<xliff version="2.0" srcLang="en" trgLang="fr"
       xmlns="urn:oasis:names:tc:xliff:document:2.0"
       xmlns:mq="urn:tms:memoq:extensions:1.0">
  <file id="root">
    <unit id="u1">
      <segment state="translated">
        <source>Hello world</source>
        <target>Bonjour <mq:c id="c1">le monde</mq:c></target>
      </segment>
    </unit>
  </file>
</xliff>"#;

    assert_eq!(
        target_elements(xml).unwrap(),
        vec![InlineElement::Text("Bonjour le monde".to_owned())],
        "text immediately before an unknown wrapper must merge with the \
         wrapper's own leading text into a single Text node"
    );
}

/// Two levels of unknown-wrapper nesting (`<mq:a><mq:b>text</mq:b></mq:a>`)
/// proves the recursion is not hardcoded to a single level.
#[test]
fn two_levels_of_unknown_nesting_survive() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<xliff version="2.0" srcLang="en" trgLang="fr"
       xmlns="urn:oasis:names:tc:xliff:document:2.0"
       xmlns:mq="urn:tms:memoq:extensions:1.0">
  <file id="root">
    <unit id="u1">
      <segment state="translated">
        <source>Hello world</source>
        <target><mq:a id="a1"><mq:b id="b1">deep text</mq:b></mq:a></target>
      </segment>
    </unit>
  </file>
</xliff>"#;

    assert_eq!(
        target_elements(xml).unwrap(),
        vec![InlineElement::Text("deep text".to_owned())],
        "text nested two levels deep inside unknown wrappers must survive"
    );
}
