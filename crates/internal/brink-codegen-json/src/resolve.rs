use brink_json::{Container, ContainerFlags, ControlCommand, Divert, Element, InkValue};
use std::collections::HashMap;
const TAG: &str = "@@tag";
pub fn tag(named: &mut HashMap<String, Element>, token: &str) {
    named.insert(TAG.into(), Element::Value(InkValue::String(token.into())));
}
pub fn label(token: &str) -> Element {
    Element::Value(InkValue::VariablePointer(token.into()))
}
pub fn resolve(
    root: &mut Container,
    skipped: &HashMap<String, Option<String>>,
    flows: &HashMap<String, bool>,
) {
    redirect(root, skipped);
    let mut counted = HashMap::new();
    count(root, &mut counted);
    set_counts(root, flows, &counted);
    let mut m = HashMap::new();
    collect(root, "", &mut m);
    rewrite(root, &mut Vec::new(), &m);
}

/// ink counts a knot or gather if its count is read, or its address taken.
fn count(c: &Container, counted: &mut HashMap<String, ContainerFlags>) {
    let mut add = |path: &String, flags| {
        *counted
            .entry(path.clone())
            .or_insert(ContainerFlags::empty()) |= flags
    };
    for (i, e) in c.contents.iter().enumerate() {
        match e {
            Element::ReadCount(r) => add(&r.variable, ContainerFlags::VISITS),
            Element::Value(InkValue::DivertTarget(path)) => {
                match (c.contents.get(i + 1), c.contents.get(i + 2)) {
                    (Some(Element::ControlCommand(ControlCommand::Turns)), _) => {
                        add(path, ContainerFlags::TURNS)
                    }
                    (_, Some(Element::ControlCommand(ControlCommand::TunnelReturn))) => {}
                    _ => add(path, ContainerFlags::VISITS | ContainerFlags::TURNS),
                }
            }
            _ => {}
        }
    }
    for e in c.contents.iter().chain(c.named_content.values()) {
        if let Element::Container(k) = e {
            count(k, counted);
        }
    }
}

fn set_counts(
    c: &mut Container,
    flows: &HashMap<String, bool>,
    counted: &HashMap<String, ContainerFlags>,
) {
    if let Some(Element::Value(InkValue::String(token))) = c.named_content.get(TAG)
        && let Some(gather) = flows.get(token)
    {
        c.flags = counted.get(token).map(|flags| {
            if *gather {
                *flags | ContainerFlags::COUNT_START_ONLY
            } else {
                *flags
            }
        });
    }
    for e in c.contents.iter_mut().chain(c.named_content.values_mut()) {
        if let Element::Container(k) = e {
            set_counts(k, flows, counted);
        }
    }
}

/// Send jumps to a skipped gather on to where it led, or drop them.
fn redirect(c: &mut Container, skipped: &HashMap<String, Option<String>>) {
    c.contents.retain_mut(|e| {
        if let Element::Divert(Divert::Target { path, .. }) = e {
            while let Some(to) = skipped.get(path.as_str()) {
                let Some(to) = to else { return false };
                path.clone_from(to);
            }
        }
        true
    });
    for e in c.contents.iter_mut().chain(c.named_content.values_mut()) {
        if let Element::Container(k) = e {
            redirect(k, skipped);
        }
    }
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
/// The way ink spells a path: relative to `own` if that is shorter.
fn compact(own: &[String], target: &str) -> String {
    let to: Vec<&str> = target.split('.').collect();
    let shared = own.iter().zip(&to).take_while(|(a, b)| a == b).count();
    if shared == 0 {
        return target.into();
    }
    let mut relative = ".^".repeat(own.len() - shared);
    for part in &to[shared..] {
        relative.push('.');
        relative.push_str(part);
    }
    if relative.len() < target.len() {
        relative
    } else {
        target.into()
    }
}

fn lookup<'a>(p: &str, m: &'a HashMap<String, String>) -> Option<&'a String> {
    if !p.starts_with("@@") {
        return None;
    }
    let found = m.get(p);
    assert!(found.is_some(), "unresolved target {p}");
    found
}

fn rewrite(c: &mut Container, own: &mut Vec<String>, m: &HashMap<String, String>) {
    let contents = c
        .contents
        .iter_mut()
        .enumerate()
        .map(|(i, e)| (i.to_string(), e));
    for (key, e) in contents.chain(c.named_content.iter_mut().map(|(k, e)| (k.clone(), e))) {
        own.push(match &e {
            Element::Container(k) => k.name.clone().unwrap_or(key),
            _ => key,
        });
        let jump = match e {
            Element::Container(k) => {
                rewrite(k, own, m);
                None
            }
            Element::Value(InkValue::DivertTarget(path)) => {
                if let Some(to) = lookup(path, m) {
                    path.clone_from(to);
                }
                None
            }
            Element::Divert(
                Divert::Target { path, .. }
                | Divert::Function { path, .. }
                | Divert::Tunnel { path, .. },
            ) => Some(path),
            Element::ReadCount(r) => Some(&mut r.variable),
            Element::ChoicePoint(p) => Some(&mut p.target),
            _ => None,
        };
        if let Some(path) = jump
            && let Some(to) = lookup(path, m)
        {
            *path = compact(own, to);
        }
        own.pop();
    }
}
