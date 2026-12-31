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
    resolve::resolve(&mut root);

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
    let cctx = emit::ContainerCtx {
        path: String::new(),
        param_offset: 0,
        depth_offset: 0,
    };
    let (contents, mut named) = emit::emit_body(root, lookups, &cctx);
    let mut top = HashMap::new();
    for child in &root.children {
        if lookups.done.borrow().contains(&child.id) {
            continue;
        }
        let into = if child.kind == lir::ContainerKind::Knot {
            &mut top
        } else {
            &mut named
        };
        let node = build_node(child, lookups, Vec::new());
        place(into, child.name.as_ref(), node);
    }
    resolve::tag(&mut named, &lookups.container_path(root.id));
    let inner = Container {
        flags: None,
        name: None,
        named_content: named,
        contents,
    };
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
    let cctx = emit::ContainerCtx {
        path: String::new(),
        param_offset: 0,
        depth_offset: 0,
    };
    let (body, mut named) = emit::emit_body(c, lookups, &cctx);
    contents.extend(body);
    add_rest(c, lookups, &mut named);
    resolve::tag(&mut named, &lookups.container_path(c.id));
    let flags = convert_counting_flags(c.counting_flags);
    Container {
        flags: if flags.is_empty() { None } else { Some(flags) },
        name: None,
        named_content: named,
        contents,
    }
}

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
        if lookups.done.borrow().contains(&child.id) {
            continue;
        }
        let node = build_node(child, lookups, Vec::new());
        place(named, child.name.as_ref(), node);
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
    /// `DefinitionId` → container path string.
    container_paths: HashMap<DefinitionId, String>,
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
}

impl Lookups {
    fn build(program: &lir::Program) -> Self {
        // Walk the container tree to build id→path map
        let mut container_paths = HashMap::new();
        collect_container_paths(&program.root, "", &mut container_paths);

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
            container_paths,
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
        }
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

/// Recursively walk the container tree to build `DefinitionId → path` map.
///
/// Paths must reflect the **JSON** tree structure, not the LIR tree.
/// When a container has choice/gather children, its body gets wrapped
/// in an inner anonymous container at index 0, shifting all child paths.
fn collect_container_paths(
    container: &lir::Container,
    path: &str,
    out: &mut HashMap<DefinitionId, String>,
) {
    out.insert(container.id, path.to_string());
    let is_root = container.kind == lir::ContainerKind::Root;

    // Non-root containers with choice/gather children wrap their body
    // in an inner container at index 0, so named children live under ".0".
    // Exception: chain gather containers don't wrap — their body and
    // named_content coexist in a single flat container.
    let is_chain_gather = container.inline
        || (container.kind == lir::ContainerKind::Gather
            && container
                .children
                .iter()
                .any(|c| c.kind == lir::ContainerKind::ChoiceTarget));
    let will_wrap = !is_root
        && !is_chain_gather
        && container.children.iter().any(|c| {
            matches!(
                c.kind,
                lir::ContainerKind::ChoiceTarget | lir::ContainerKind::Gather
            )
        });

    for child in &container.children {
        let child_name = child.name.as_deref().unwrap_or("_anon");
        let child_path = if is_root && child.kind == lir::ContainerKind::Knot {
            // Knots go in root named_content — path is just the name.
            child_name.to_string()
        } else if is_root {
            // Non-knot root children go in the inner container at index 0.
            format!("0.{child_name}")
        } else if will_wrap {
            // Children go into the inner container at index 0.
            if path.is_empty() {
                format!("0.{child_name}")
            } else {
                format!("{path}.0.{child_name}")
            }
        } else if path.is_empty() {
            child_name.to_string()
        } else {
            format!("{path}.{child_name}")
        };
        collect_container_paths(child, &child_path, out);
    }
}

// ─── Global declarations ────────────────────────────────────────────

fn build_global_decl_container(program: &lir::Program, lookups: &Lookups) -> Container {
    let mut contents = Vec::new();
    let mut has_decls = false;

    // Single ev block wrapping all declarations
    contents.push(Element::ControlCommand(ControlCommand::BeginLogicalEval));

    for global in &program.globals {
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
fn emit_const_value(value: &lir::ConstValue, lookups: &Lookups, out: &mut Vec<Element>) {
    match value {
        lir::ConstValue::Int(n) => out.push(Element::Value(InkValue::Integer(*n as i64))),
        lir::ConstValue::Float(f) => out.push(Element::Value(InkValue::Float(
            f.to_string().parse().unwrap_or(0.0),
        ))),
        lir::ConstValue::Bool(b) => out.push(Element::Value(InkValue::Bool(*b))),
        lir::ConstValue::String(s) => out.push(Element::Value(InkValue::String(s.clone()))),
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
                origins: origin_names,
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
