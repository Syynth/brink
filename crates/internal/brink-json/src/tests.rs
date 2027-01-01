use std::collections::BTreeMap;

use super::*;

const ONE_LINE: &str = r##"{"inkVersion":21,"root":[["^Line.","\n",["done",{"#n":"g-0"}],null],"done",null],"listDefs":{}}"##;

#[test]
fn load_basic_text() {
    let parsed: InkJson = serde_json::from_str(ONE_LINE).unwrap();

    let actual = InkJson {
        ink_version: 21,
        root: Container {
            flags: None,
            name: None,
            named_content: BTreeMap::new(),
            contents: vec![
                Element::Container(Container {
                    flags: None,
                    name: None,
                    named_content: BTreeMap::new(),
                    contents: vec![
                        Element::Value(InkValue::String("Line.".to_string())),
                        Element::Value(InkValue::String("\n".to_string())),
                        Element::Container(Container {
                            flags: None,
                            name: Some("g-0".to_string()),
                            named_content: BTreeMap::new(),
                            contents: vec![Element::ControlCommand(ControlCommand::Done)],
                        }),
                    ],
                }),
                Element::ControlCommand(ControlCommand::Done),
            ],
        },
        list_defs: BTreeMap::new(),
    };

    assert_eq!(parsed, actual);
}

#[test]
fn round_trip_basic_text() {
    let parsed: InkJson = serde_json::from_str(ONE_LINE).unwrap();
    let serialized = serde_json::to_string(&parsed).unwrap();
    let reparsed: InkJson = serde_json::from_str(&serialized).unwrap();
    assert_eq!(parsed, reparsed);
}
