//! Real paths for the finished tree.
//!
//! A path depends on everything before it, so [`crate::emit`] writes a token
//! (`@@…`) wherever one goes and tags the container or place it stands for.

use std::collections::{BTreeMap, HashMap};

use brink_json::{Container, ContainerFlags, ControlCommand, Divert, Element, InkValue};

use crate::EmitError;

/// Where a container's own token is, until its path is known.
const TAG: &str = "@@tag";

/// Make `token` stand for the container that has `named`.
pub(crate) fn tag(named: &mut BTreeMap<String, Element>, token: &str) {
    named.insert(TAG.into(), Element::Value(InkValue::String(token.into())));
}

/// An element that `token` stands for. It becomes a `nop`.
pub(crate) fn label(token: &str) -> Element {
    Element::Value(InkValue::VariablePointer(token.into()))
}

/// Replace every token in `root` with its path.
///
/// `skipped` are containers that aren't in the tree, and where a jump to one
/// goes instead. `flows` are the knots, stitches and gathers (`true`).
pub(crate) fn resolve(
    root: &mut Container,
    skipped: &HashMap<String, Option<String>>,
    flows: &HashMap<String, bool>,
) -> Result<(), EmitError> {
    redirect(root, skipped);
    let mut counted = HashMap::new();
    count(root, &mut counted);
    set_counts(root, flows, &counted);
    let mut paths = HashMap::new();
    collect(root, "", &mut paths)?;
    rewrite(root, &mut Vec::new(), &paths)
}

/// The path of everything in `root` that has a token.
pub(crate) fn paths(
    root: &mut Container,
    skipped: &HashMap<String, Option<String>>,
) -> Result<HashMap<String, String>, EmitError> {
    redirect(root, skipped);
    let mut paths = HashMap::new();
    collect(root, "", &mut paths)?;
    Ok(paths)
}

/// ink counts a knot or gather if its count is read, or its address taken.
fn count(c: &Container, counted: &mut HashMap<String, ContainerFlags>) {
    let mut add = |path: &String, flags| {
        *counted
            .entry(path.clone())
            .or_insert(ContainerFlags::empty()) |= flags;
    };
    for (i, e) in c.contents.iter().enumerate() {
        match e {
            Element::ReadCount(r) => add(&r.variable, ContainerFlags::VISITS),
            Element::Value(InkValue::DivertTarget(path)) => {
                match (c.contents.get(i + 1), c.contents.get(i + 2)) {
                    (Some(Element::ControlCommand(ControlCommand::Turns)), _) => {
                        add(path, ContainerFlags::TURNS);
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

fn join(path: &str, name: &str) -> String {
    if path.is_empty() {
        name.into()
    } else {
        format!("{path}.{name}")
    }
}

/// Find the path of every token under `c`, and take the tokens out.
fn collect(
    c: &mut Container,
    path: &str,
    paths: &mut HashMap<String, String>,
) -> Result<(), EmitError> {
    if let Some(Element::Value(InkValue::String(token))) = c.named_content.remove(TAG) {
        let before = paths.insert(token.clone(), path.into());
        if before.is_some() {
            return Err(EmitError::Layout(format!("{token} is in the tree twice")));
        }
    }
    for (i, e) in c.contents.iter_mut().enumerate() {
        match e {
            Element::Value(InkValue::VariablePointer(token)) if token.starts_with("@@") => {
                paths.insert(token.clone(), join(path, &i.to_string()));
                *e = Element::ControlCommand(ControlCommand::NoOperation);
            }
            Element::Container(child) => {
                let name = child.name.clone().unwrap_or_else(|| i.to_string());
                collect(child, &join(path, &name), paths)?;
            }
            _ => {}
        }
    }
    for (name, e) in &mut c.named_content {
        if let Element::Container(child) = e {
            collect(child, &join(path, name), paths)?;
        }
    }
    Ok(())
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

/// The path `token` stands for, or `None` if it isn't a token.
fn lookup<'a>(
    token: &str,
    paths: &'a HashMap<String, String>,
) -> Result<Option<&'a String>, EmitError> {
    if !token.starts_with("@@") {
        return Ok(None);
    }
    match paths.get(token) {
        Some(path) => Ok(Some(path)),
        None => Err(EmitError::Layout(format!("nothing is at {token}"))),
    }
}

/// Replace the tokens under `c`, which is at `own`.
fn rewrite(
    c: &mut Container,
    own: &mut Vec<String>,
    paths: &HashMap<String, String>,
) -> Result<(), EmitError> {
    let contents = c
        .contents
        .iter_mut()
        .enumerate()
        .map(|(i, e)| (i.to_string(), e));
    for (key, e) in contents.chain(c.named_content.iter_mut().map(|(k, e)| (k.clone(), e))) {
        own.push(match &e {
            Element::Container(child) => child.name.clone().unwrap_or(key),
            _ => key,
        });
        let jump = match e {
            Element::Container(child) => {
                rewrite(child, own, paths)?;
                None
            }
            // A target that is a value is always spelled out in full.
            Element::Value(InkValue::DivertTarget(path)) => {
                if let Some(to) = lookup(path, paths)? {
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
            && let Some(to) = lookup(path, paths)?
        {
            *path = compact(own, to);
        }
        own.pop();
    }
    Ok(())
}
