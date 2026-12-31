use brink_json::{Container, ControlCommand, Divert, Element, InkValue};
use std::collections::HashMap;
const TAG: &str = "@@tag";
pub fn tag(named: &mut HashMap<String, Element>, token: &str) {
    named.insert(TAG.into(), Element::Value(InkValue::String(token.into())));
}
pub fn label(token: &str) -> Element {
    Element::Value(InkValue::VariablePointer(token.into()))
}
pub fn resolve(root: &mut Container) {
    let mut m = HashMap::new();
    collect(root, "", &mut m);
    rewrite(root, &m);
}
fn join(p: &str, s: &str) -> String {
    if p.is_empty() {
        s.into()
    } else {
        format!("{p}.{s}")
    }
}
fn collect(c: &mut Container, path: &str, m: &mut HashMap<String, String>) {
    if let Some(Element::Value(InkValue::String(t))) = c.named_content.remove(TAG) {
        assert!(
            m.insert(t.clone(), path.into()).is_none(),
            "emitted twice: {t}"
        );
    }
    for (i, e) in c.contents.iter_mut().enumerate() {
        match e {
            Element::Value(InkValue::VariablePointer(t)) if t.starts_with("@@") => {
                m.insert(t.clone(), join(path, &i.to_string()));
                *e = Element::ControlCommand(ControlCommand::NoOperation);
            }
            Element::Container(k) => {
                let seg = k.name.clone().unwrap_or_else(|| i.to_string());
                collect(k, &join(path, &seg), m);
            }
            _ => {}
        }
    }
    for (n, e) in &mut c.named_content {
        if let Element::Container(k) = e {
            collect(k, &join(path, n), m);
        }
    }
}
fn fix(p: &mut String, m: &HashMap<String, String>) {
    if p.starts_with("@@") {
        let Some(r) = m.get(p) else {
            panic!("unresolved target {p}")
        };
        *p = r.clone();
    }
}
fn rewrite(c: &mut Container, m: &HashMap<String, String>) {
    for e in c.contents.iter_mut().chain(c.named_content.values_mut()) {
        match e {
            Element::Container(k) => rewrite(k, m),
            Element::Divert(
                Divert::Target { path, .. }
                | Divert::Function { path, .. }
                | Divert::Tunnel { path, .. },
            )
            | Element::Value(InkValue::DivertTarget(path)) => fix(path, m),
            Element::ReadCount(r) => fix(&mut r.variable, m),
            Element::ChoicePoint(p) => fix(&mut p.target, m),
            _ => {}
        }
    }
}
