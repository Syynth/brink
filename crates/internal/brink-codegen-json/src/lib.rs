//! JSON backend: LIR → `brink_json::InkJson`.
//!
//! Emits the same ink.json format that inklecate produces, enabling
//! diff-based validation against the reference compiler.

mod emit;
mod resolve;

use std::collections::HashMap;

use brink_format::DefinitionId;
use brink_ir::lir;
use brink_json::{
    Container, ContainerFlags, ControlCommand, Element, InkJson, InkValue, VariableAssignment,
};

/// Emit an `InkJson` from a resolved LIR `Program`.
pub fn emit(program: &lir::Program) -> InkJson {
    let lookups = Lookups::build(program);

    // Build the root container with inklecate's special wrapping:
    //   root = [ inner_container, "done", { knots + global_decl } ]
    let mut root = build_root(&program.root, program, &lookups);
    resolve::resolve(
        &mut root,
        &lookups.skipped.borrow(),
        &lookups.flows.borrow(),
    );

    // Build list definitions
    let list_defs = build_list_defs(program, &lookups);

    InkJson {
        ink_version: 21,
        root,
        list_defs,
    }
}

// ─── Container tree emission ────────────────────────────────────────

/// Build the root container with inklecate's special wrapping.
///
/// In inklecate's format, the root serializes as:
/// ```json
/// [ inner_container, "done", { knots_and_metadata } ]
/// ```
/// - `inner_container`: anonymous container with root body + non-knot children
///   (gathers, choice targets) as inline indexed elements
/// - `"done"`: root-level done
/// - metadata object: knots as named content, plus `"global decl"` if present
fn build_root(root: &lir::Container, program: &lir::Program, lookups: &Lookups) -> Container {
    find_root_end(root, lookups);
    let mut inner = build_flow(root, lookups, true);
    let mut top = HashMap::new();
    for child in &root.children {
        if child.kind == lir::ContainerKind::Knot {
            place(
                &mut top,
                child.name.as_ref(),
                build_node(child, lookups, Vec::new()),
            );
        }
    }
    resolve::tag(&mut inner.named_content, &lookups.container_path(root.id));
    let global_decl = build_global_decl_container(program, lookups);
    if !global_decl.contents.is_empty() {
        top.insert("global decl".into(), Element::Container(global_decl));
    }
    Container {
        flags: None,
        name: None,
        named_content: top,
        contents: vec![
            Element::Container(inner),
            Element::ControlCommand(ControlCommand::Done),
        ],
    }
}

/// Names and gathers of the weave being emitted. ink numbers choices and
/// unlabelled gathers per weave, and keeps every gather at the weave's root.
#[derive(Default)]
pub(crate) struct Weave {
    choices: usize,
    gathers: usize,
    hoisted: Vec<(String, Container)>,
}

pub(crate) fn is_done(s: &lir::Stmt) -> bool {
    matches!(&s.kind, lir::StmtKind::Divert(d) if matches!(d.target, lir::DivertTarget::Done))
}

/// ink ends the root weave with a gather of its own that holds a DONE. This
/// finds the last gather, which gets it, unless brink has one just like it.
fn find_root_end(root: &lir::Container, lookups: &Lookups) {
    let mut at = root;
    loop {
        let next = at.body.iter().rev().find_map(|s| match &s.kind {
            lir::StmtKind::ChoiceSet(cs) => cs.gather_target,
            lir::StmtKind::EnterContainer(id) => Some(*id),
            _ => None,
        });
        let next = next.and_then(|id| lookups.containers.get(&id));
        let Some(gather) = next.filter(|g| g.kind == lir::ContainerKind::Gather) else {
            break;
        };
        at = gather;
    }
    let terminus = root
        .children
        .iter()
        .find(|c| c.name.as_deref() == Some("g-final"));
    if let Some(t) = terminus {
        lookups.done.borrow_mut().insert(t.id);
    }
    let same =
        at.id != root.id && !at.labeled && added(at, at.body.len()) && at.body.iter().all(is_done);
    if same {
        lookups.own_end.set(Some(at.id));
        if let Some(t) = terminus {
            let to = Some(lookups.container_path(at.id));
            lookups
                .skipped
                .borrow_mut()
                .insert(lookups.container_path(t.id), to);
        }
    } else {
        lookups.root_end.set(Some((at.id, terminus.map(|t| t.id))));
    }
}

/// Whether the compiler added everything from `c`'s first `n` statements' end
/// on: such statements take the place of what they come after.
fn added(c: &lir::Container, n: usize) -> bool {
    match &c.body[..n] {
        [.., before, last] => before.provenance == last.provenance,
        [only] if c.kind == lir::ContainerKind::Root => {
            only.provenance.file == brink_ir::FileId(u32::MAX)
        }
        [only] => only.provenance == c.provenance,
        [] => true,
    }
}

fn end_root(c: &lir::Container, lookups: &Lookups, body: &mut Vec<Element>) {
    let Some((_, terminus)) = lookups.root_end.get().filter(|(id, _)| *id == c.id) else {
        return;
    };
    let token = terminus.map(|t| lookups.container_path(t));
    let implied = match body.last() {
        Some(Element::ControlCommand(ControlCommand::Done)) => added(c, c.body.len()),
        Some(Element::Divert(brink_json::Divert::Target { path, .. })) => {
            Some(path) == token.as_ref()
        }
        _ => false,
    };
    if implied {
        body.pop();
    }
    let mut named_content = HashMap::new();
    if let Some(token) = token {
        resolve::tag(&mut named_content, &token);
    }
    body.push(Element::Container(Container {
        flags: None,
        name: Some(lookups.gather_name(None)),
        named_content,
        contents: vec![Element::ControlCommand(ControlCommand::Done)],
    }));
}

pub(crate) fn is_weave_point(stmt: &lir::Stmt, lookups: &Lookups) -> bool {
    match &stmt.kind {
        lir::StmtKind::ChoiceSet(_) => true,
        lir::StmtKind::EnterContainer(id) => lookups
            .containers
            .get(id)
            .is_some_and(|c| c.kind == lir::ContainerKind::Gather),
        _ => false,
    }
}

/// A flow or choice body as ink lays it out: a weave with choices or gathers
/// gets a container of its own, and any other body stays flat.
fn build_flow(c: &lir::Container, lookups: &Lookups, whole: bool) -> Container {
    let split = if whole {
        0
    } else {
        c.body
            .iter()
            .position(|s| is_weave_point(s, lookups))
            .unwrap_or(c.body.len())
    };
    let (mut contents, mut outer) = emit::emit_body(&c.body[..split], c, lookups);
    lookups.weaves.borrow_mut().push(Weave::default());
    let (mut body, mut named) = emit::emit_body(&c.body[split..], c, lookups);
    end_root(c, lookups, &mut body);
    // Its own DONE is only for after the last gather, which has one now.
    if c.kind == lir::ContainerKind::Root
        && lookups.root_end.get().is_none_or(|(id, _)| id != c.id)
        && matches!(
            body.last(),
            Some(Element::ControlCommand(ControlCommand::Done))
        )
        && added(c, c.body.len())
    {
        body.pop();
    }
    for child in &c.children {
        if lookups.done.borrow().contains(&child.id) || child.kind == lir::ContainerKind::Knot {
            continue;
        }
        if child.kind == lir::ContainerKind::Stitch {
            place(
                &mut outer,
                child.name.as_ref(),
                build_node(child, lookups, Vec::new()),
            );
        } else {
            add_child(child, lookups, &mut named);
        }
    }
    lookups.end_weave(&mut named);
    let has_gather = body
        .iter()
        .any(|e| matches!(e, Element::Container(k) if k.name.is_some()));
    if (named.is_empty() && !has_gather) || c.kind == lir::ContainerKind::Root {
        contents.extend(body);
        outer.extend(named);
    } else {
        contents.push(Element::Container(Container {
            flags: None,
            name: None,
            named_content: named,
            contents: body,
        }));
    }
    Container {
        flags: None,
        name: None,
        named_content: outer,
        contents,
    }
}

/// One LIR container -> one JSON container. Children the body did not place
/// itself become named content, so nothing can be dropped.
pub(crate) fn build_node(
    c: &lir::Container,
    lookups: &Lookups,
    mut contents: Vec<Element>,
) -> Container {
    lookups.done.borrow_mut().insert(c.id);
    for p in c.params.iter().rev() {
        contents.push(Element::VariableAssignment(
            VariableAssignment::TemporaryAssignment {
                variable: lookups.name(p.name).to_string(),
                reassign: false,
            },
        ));
    }
    let mut node = match c.kind {
        lir::ContainerKind::Knot | lir::ContainerKind::Stitch => build_flow(c, lookups, true),
        lir::ContainerKind::ChoiceTarget => build_flow(c, lookups, false),
        _ if c.name.as_ref().is_some_and(|n| n.starts_with("$weave")) => {
            lookups.weaves.borrow_mut().push(Weave::default());
            let (mut contents, mut named_content) = emit::emit_body(&c.body, c, lookups);
            end_root(c, lookups, &mut contents);
            add_rest(c, lookups, &mut named_content);
            lookups.end_weave(&mut named_content);
            Container {
                flags: None,
                name: None,
                named_content,
                contents,
            }
        }
        _ => {
            let (mut contents, mut named_content) = emit::emit_body(&c.body, c, lookups);
            end_root(c, lookups, &mut contents);
            add_rest(c, lookups, &mut named_content);
            Container {
                flags: None,
                name: None,
                named_content,
                contents,
            }
        }
    };
    contents.append(&mut node.contents);
    node.contents = contents;
    resolve::tag(&mut node.named_content, &lookups.container_path(c.id));
    if matches!(
        c.kind,
        lir::ContainerKind::Knot | lir::ContainerKind::Stitch | lir::ContainerKind::Gather
    ) {
        lookups.flows.borrow_mut().insert(
            lookups.container_path(c.id),
            c.kind == lir::ContainerKind::Gather,
        );
    }
    let flags = convert_counting_flags(c.counting_flags);
    node.flags = (!flags.is_empty()).then_some(flags);
    node
}

/// Insert under `name`, or the first free variation of it.
pub(crate) fn place(named: &mut HashMap<String, Element>, name: Option<&String>, node: Container) {
    let base = name.cloned().unwrap_or_else(|| "_anon".into());
    let (mut key, mut n) = (base.clone(), 1);
    while named.contains_key(&key) {
        key = format!("{base}-{n}");
        n += 1;
    }
    named.insert(key, Element::Container(node));
}

pub(crate) fn add_rest(
    c: &lir::Container,
    lookups: &Lookups,
    named: &mut HashMap<String, Element>,
) {
    for child in &c.children {
        if !lookups.done.borrow().contains(&child.id) {
            add_child(child, lookups, named);
        }
    }
}

fn add_child(child: &lir::Container, lookups: &Lookups, named: &mut HashMap<String, Element>) {
    if child.kind == lir::ContainerKind::Gather {
        if lookups.skip_gather(child) {
            return;
        }
        let name = lookups.gather_name(Some(child));
        let node = build_node(child, lookups, Vec::new());
        if let Some(weave) = lookups.weaves.borrow_mut().last_mut() {
            weave.hoisted.push((name, node));
        }
    } else {
        place(
            named,
            child.name.as_ref(),
            build_node(child, lookups, Vec::new()),
        );
    }
}

pub(crate) fn convert_counting_flags(flags: brink_format::CountingFlags) -> ContainerFlags {
    let mut out = ContainerFlags::empty();
    if flags.contains(brink_format::CountingFlags::VISITS) {
        out |= ContainerFlags::VISITS;
    }
    if flags.contains(brink_format::CountingFlags::TURNS) {
        out |= ContainerFlags::TURNS;
    }
    if flags.contains(brink_format::CountingFlags::COUNT_START_ONLY) {
        out |= ContainerFlags::COUNT_START_ONLY;
    }
    out
}

// ─── Lookup tables ──────────────────────────────────────────────────

/// Precomputed lookup tables for the emission pass.
pub struct Lookups {
    /// `DefinitionId` → global/const/list variable name.
    global_names: HashMap<DefinitionId, String>,
    /// `DefinitionId` → `("ListName.ItemName", ordinal)`.
    list_item_info: HashMap<DefinitionId, (String, i32)>,
    /// `DefinitionId` → list name.
    list_names: HashMap<DefinitionId, String>,
    /// Name table from the program.
    name_table: Vec<String>,
    pub containers: HashMap<DefinitionId, lir::Container>,
    pub done: std::cell::RefCell<std::collections::HashSet<DefinitionId>>,
    pub labels: std::cell::Cell<usize>,
    pub weaves: std::cell::RefCell<Vec<Weave>>,
    /// Gathers ink doesn't have, and where flow goes instead.
    pub skipped: std::cell::RefCell<HashMap<String, Option<String>>>,
    /// The last gather of the root weave, and brink's own end of it.
    pub own_end: std::cell::Cell<Option<DefinitionId>>,
    pub root_end: std::cell::Cell<Option<(DefinitionId, Option<DefinitionId>)>>,
    /// Knots, stitches and gathers (`true`), which ink counts only if asked to.
    pub flows: std::cell::RefCell<HashMap<String, bool>>,
    pub consts: HashMap<DefinitionId, lir::ConstValue>,
}

impl Lookups {
    fn build(program: &lir::Program) -> Self {
        let mut global_names = HashMap::new();
        for g in &program.globals {
            global_names.insert(g.id, program.name_table[g.name.0 as usize].clone());
        }

        let mut list_names = HashMap::new();
        let mut list_item_info = HashMap::new();
        for list in &program.lists {
            let list_name = &program.name_table[list.name.0 as usize];
            list_names.insert(list.id, list_name.clone());
        }
        for item in &program.list_items {
            let full = &program.name_table[item.name.0 as usize];
            // Name table stores qualified "ListName.ItemName"; extract bare name
            let bare = full.rsplit('.').next().unwrap_or(full);
            if let Some(origin_name) = list_names.get(&item.origin) {
                let qualified = format!("{origin_name}.{bare}");
                list_item_info.insert(item.id, (qualified, item.ordinal));
            }
            // List items are also addressable as global variables by bare name
            global_names.insert(item.id, bare.to_string());
        }

        for ext in &program.externals {
            let name = program.name_table[ext.name.0 as usize].clone();
            global_names.insert(ext.id, name);
        }

        Lookups {
            global_names,
            list_item_info,
            list_names,
            name_table: program.name_table.clone(),
            containers: {
                fn w(c: &lir::Container, o: &mut HashMap<DefinitionId, lir::Container>) {
                    for k in &c.children {
                        o.insert(k.id, k.clone());
                        w(k, o);
                    }
                }
                let mut o = HashMap::new();
                w(&program.root, &mut o);
                o
            },
            done: std::cell::RefCell::default(),
            labels: std::cell::Cell::new(0),
            weaves: std::cell::RefCell::default(),
            skipped: std::cell::RefCell::default(),
            own_end: std::cell::Cell::default(),
            root_end: std::cell::Cell::default(),
            flows: std::cell::RefCell::default(),
            consts: program
                .globals
                .iter()
                .filter(|g| !g.mutable)
                .map(|g| (g.id, g.default.clone()))
                .collect(),
        }
    }

    pub fn choice_name(&self) -> String {
        self.weaves
            .borrow_mut()
            .last_mut()
            .map_or_else(String::new, |w| {
                w.choices += 1;
                format!("c-{}", w.choices - 1)
            })
    }

    pub fn gather_name(&self, gather: Option<&lir::Container>) -> String {
        if let Some(label) =
            gather.filter(|g| !g.name.as_ref().is_some_and(|n| n.starts_with("g-")))
        {
            return label.name.clone().unwrap_or_default();
        }
        self.weaves
            .borrow_mut()
            .last_mut()
            .map_or_else(String::new, |w| {
                w.gathers += 1;
                format!("g-{}", w.gathers - 1)
            })
    }

    pub fn end_weave(&self, named: &mut HashMap<String, Element>) {
        let weave = self.weaves.borrow_mut().pop().unwrap_or_default();
        for (name, node) in weave.hoisted {
            place(named, Some(&name), node);
        }
    }

    /// LIR gives every set of choices a gather. Where the author wrote none,
    /// it only passes flow on, and ink sends the choices there directly.
    fn skip_gather(&self, g: &lir::Container) -> bool {
        if g.labeled || !g.children.is_empty() || self.own_end.get() == Some(g.id) {
            return false;
        }
        let to = match g.body.as_slice() {
            [] => None,
            [only] if is_done(only) && only.provenance == g.provenance => None,
            [
                lir::Stmt {
                    kind: lir::StmtKind::Divert(d),
                    provenance,
                },
            ] if d.args.is_empty() && *provenance == g.provenance => match d.target {
                lir::DivertTarget::Address(id) => Some(self.container_path(id)),
                _ => return false,
            },
            _ => return false,
        };
        self.done.borrow_mut().insert(g.id);
        self.skipped
            .borrow_mut()
            .insert(self.container_path(g.id), to);
        true
    }

    /// Symbolic: `resolve` turns it into a real path once the tree is final.
    pub fn container_path(&self, id: DefinitionId) -> String {
        format!("@@c{id:?}")
    }
    pub fn label(&self) -> String {
        let n = self.labels.get();
        self.labels.set(n + 1);
        format!("@@n{n}")
    }

    pub fn global_name(&self, id: DefinitionId) -> String {
        self.global_names
            .get(&id)
            .cloned()
            .unwrap_or_else(|| "_unknown".to_string())
    }

    pub fn name(&self, id: brink_format::NameId) -> &str {
        &self.name_table[id.0 as usize]
    }

    pub fn list_item_info(&self, id: DefinitionId) -> Option<(String, i32)> {
        self.list_item_info.get(&id).cloned()
    }

    pub fn list_name(&self, id: DefinitionId) -> Option<String> {
        self.list_names.get(&id).cloned()
    }
}

// ─── Global declarations ────────────────────────────────────────────

fn build_global_decl_container(program: &lir::Program, lookups: &Lookups) -> Container {
    let mut contents = Vec::new();
    // ink counts the root's own temps as declarations here.
    let mut has_decls = program.root.temp_slot_count > 0;

    // Single ev block wrapping all declarations
    contents.push(Element::ControlCommand(ControlCommand::BeginLogicalEval));

    for global in program.globals.iter().filter(|g| g.mutable) {
        let name = lookups.global_name(global.id);
        emit_const_value(&global.default, lookups, &mut contents);
        contents.push(Element::VariableAssignment(
            VariableAssignment::GlobalAssignment {
                variable: name,
                reassign: false,
            },
        ));
        has_decls = true;
    }

    // Only a list no global already initialises.
    for list in &program.lists {
        let variable = lookups.name(list.name).to_string();
        if program
            .globals
            .iter()
            .any(|g| lookups.global_name(g.id) == variable)
        {
            continue;
        }
        contents.push(Element::Value(InkValue::List(brink_json::InkList {
            items: HashMap::new(),
            origins: vec![variable.clone()],
        })));
        contents.push(Element::VariableAssignment(
            VariableAssignment::GlobalAssignment {
                variable,
                reassign: false,
            },
        ));
        has_decls = true;
    }

    contents.push(Element::ControlCommand(ControlCommand::EndLogicalEval));

    if has_decls {
        contents.push(Element::ControlCommand(ControlCommand::End));
    }

    if !has_decls {
        return Container {
            flags: None,
            name: None,
            named_content: HashMap::new(),
            contents: Vec::new(),
        };
    }

    Container {
        flags: None,
        name: None,
        named_content: HashMap::new(),
        contents,
    }
}

#[expect(clippy::cast_lossless)]
pub(crate) fn emit_const_value(value: &lir::ConstValue, lookups: &Lookups, out: &mut Vec<Element>) {
    match value {
        lir::ConstValue::Int(n) => out.push(Element::Value(InkValue::Integer(*n as i64))),
        lir::ConstValue::Float(f) => out.push(Element::Value(InkValue::Float(
            f.to_string().parse().unwrap_or(0.0),
        ))),
        lir::ConstValue::Bool(b) => out.push(Element::Value(InkValue::Bool(*b))),
        lir::ConstValue::String(s) => {
            out.push(Element::ControlCommand(ControlCommand::BeginStringEval));
            out.push(Element::Value(InkValue::String(s.clone())));
            out.push(Element::ControlCommand(ControlCommand::EndStringEval));
        }
        lir::ConstValue::Null => out.push(Element::Void),
        lir::ConstValue::DivertTarget(id) => {
            let path = lookups.container_path(*id);
            out.push(Element::Value(InkValue::DivertTarget(path)));
        }
        lir::ConstValue::List { items, origins } => {
            let mut map = std::collections::HashMap::new();
            for &item_id in items {
                if let Some((qualified, ordinal)) = lookups.list_item_info(item_id) {
                    map.insert(qualified, ordinal as i64);
                }
            }
            let origin_names: Vec<String> = origins
                .iter()
                .filter_map(|&id| lookups.list_name(id))
                .collect();
            out.push(Element::Value(InkValue::List(brink_json::InkList {
                items: map,
                origins: if items.is_empty() {
                    origin_names
                } else {
                    Vec::new()
                },
            })));
        }
        _ => panic!("unsupported const"),
    }
}

// ─── List definitions ───────────────────────────────────────────────

fn build_list_defs(
    program: &lir::Program,
    lookups: &Lookups,
) -> HashMap<String, brink_json::OrderedItems> {
    let mut defs = HashMap::new();

    for list in &program.lists {
        let list_name = lookups.name(list.name).to_string();
        let mut items = Vec::new();
        for &(item_name_id, ordinal) in &list.items {
            let full = lookups.name(item_name_id);
            // Item names are stored qualified ("ListName.ItemName") in the name
            // table, but inklecate's listDefs uses bare item names.
            let bare = full.rsplit('.').next().unwrap_or(full);
            items.push((bare.to_string(), i64::from(ordinal)));
        }
        defs.insert(list_name, brink_json::OrderedItems(items));
    }

    defs
}
