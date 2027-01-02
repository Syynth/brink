//! `E022`, `E023` and `E026`: a name that the story already has.

use std::collections::BTreeMap;

use brink_ir::{
    DeclaredSymbol, Diagnostic, DiagnosticCode, Expr, FileId, SymbolKind, SymbolManifest,
};

use crate::manifest::is_cross_declared_module_collision;
use crate::{Checks, ModuleMap, Stories};

struct Declared<'a> {
    module: Option<&'a str>,
    names_per_module: bool,
    kind: SymbolKind,
    /// The value of a constant that ink could find again.
    value: Option<&'a Expr>,
}

const KINDS: [SymbolKind; 9] = [
    SymbolKind::Knot,
    SymbolKind::Stitch,
    SymbolKind::Label,
    SymbolKind::Variable,
    SymbolKind::Constant,
    SymbolKind::List,
    SymbolKind::ListItem,
    SymbolKind::Struct,
    SymbolKind::External,
];

/// Every declaration whose name the same story has already.
pub(crate) fn check(
    files: &[(FileId, &SymbolManifest, Checks)],
    modules: &ModuleMap,
    stories: &Stories,
) -> Vec<Diagnostic> {
    let mut seen: BTreeMap<(Option<FileId>, &str), Vec<Declared<'_>>> = BTreeMap::new();
    let mut out = Vec::new();
    for &(file, manifest, checks) in files {
        let module = modules.get(&file).filter(|m| m.declared);
        let mut symbols: Vec<_> = KINDS
            .into_iter()
            .flat_map(|kind| manifest.declared(kind).iter().map(move |s| (kind, s)))
            .collect();
        symbols.sort_by_key(|(_, symbol)| symbol.range.start());
        for (kind, symbol) in symbols {
            let mut found = None;
            for story in stories.of(file) {
                let this = Declared {
                    module: module.map(|m| m.name.as_str()),
                    names_per_module: checks.names_per_module,
                    kind,
                    value: manifest.constant_values.get(&symbol.range.start()),
                };
                let others = seen.entry((story, symbol.name.as_str())).or_default();
                found =
                    found.or_else(|| others.iter().find(|it| clash(it, &this)).map(|it| it.kind));
                others.push(this);
            }
            if let Some(other) = found {
                out.push(duplicate(file, kind, symbol, other));
            }
        }
    }
    out
}

/// Whether two things with the same whole name can't both be there. Places in
/// the story share their ids, whatever they are, and so do a `VAR` and a
/// `CONST`. Two `CONST`s with the same value are fine, as in ink.
fn clash(a: &Declared<'_>, b: &Declared<'_>) -> bool {
    let apart = a.names_per_module
        && b.names_per_module
        && is_cross_declared_module_collision(a.module, b.module);
    let same_value = a.kind == b.kind && a.value.is_some() && a.value == b.value;
    a.kind.definition_tag() == b.kind.definition_tag() && !apart && !same_value
}

fn duplicate(
    file: FileId,
    kind: SymbolKind,
    symbol: &DeclaredSymbol,
    other: SymbolKind,
) -> Diagnostic {
    let name = &symbol.name;
    Diagnostic {
        file,
        range: symbol.range,
        message: if kind == other {
            format!("duplicate {} definition: `{name}`", word(kind))
        } else {
            format!("{} `{name}` has the name of a {}", word(kind), word(other))
        },
        code: match kind {
            SymbolKind::Knot | SymbolKind::Stitch | SymbolKind::Label => DiagnosticCode::E022,
            SymbolKind::ListItem => DiagnosticCode::E026,
            _ => DiagnosticCode::E023,
        },
    }
}

/// What an author calls it.
pub(crate) fn word(kind: SymbolKind) -> &'static str {
    match kind {
        SymbolKind::Knot => "knot",
        SymbolKind::Stitch => "stitch",
        SymbolKind::Label => "label",
        SymbolKind::Variable => "variable",
        SymbolKind::Constant => "constant",
        SymbolKind::List => "list",
        SymbolKind::ListItem => "list item",
        SymbolKind::Struct => "struct",
        SymbolKind::External => "external function",
        SymbolKind::Param => "parameter",
        SymbolKind::Temp => "temp",
    }
}
