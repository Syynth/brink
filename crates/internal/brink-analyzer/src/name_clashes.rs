//! `E206`: one name for two kinds of things, which ink refuses.
//!
//! In ink a name can only mean one thing wherever it can be written without
//! its knot or list, so `VAR foo` and a knot `foo` can't both be there. brink
//! tells them apart by what a line asks for, and plays the story. What ink
//! checks is `Story.CheckForNamingCollisions`. Two things that also share
//! their id are duplicates instead ([`crate::duplicates`]).

use std::collections::BTreeMap;

use brink_ir::{
    DeclaredSymbol, Diagnostic, DiagnosticCode, FileId, LocalSymbol, SymbolKind, SymbolManifest,
};
use rowan::TextRange;

use crate::duplicates::word;
use crate::{Checks, Stories};

type Names<'a> = BTreeMap<(Option<FileId>, &'a str), SymbolKind>;

/// The names that each story has.
#[derive(Default)]
struct Taken<'a> {
    knots: Names<'a>,
    lists: Names<'a>,
    items: Names<'a>,
    variables: Names<'a>,
    /// Stitches and labels, by their whole names, such as `knot.stitch`.
    places: Names<'a>,
    /// Stitches and labels, by their own names, for each knot they are in.
    in_knot: BTreeMap<(Option<FileId>, &'a str, &'a str), SymbolKind>,
}

impl<'a> Taken<'a> {
    fn add(&mut self, story: Option<FileId>, manifest: &'a SymbolManifest) {
        use SymbolKind::{Knot, Label, List, ListItem, Stitch, Variable};
        for (names, kind) in [
            (&mut self.knots, Knot),
            (&mut self.lists, List),
            (&mut self.items, ListItem),
            (&mut self.variables, Variable),
        ] {
            let symbols = manifest.declared(kind).iter();
            names.extend(symbols.map(|symbol| ((story, last(&symbol.name)), kind)));
        }
        for kind in [Label, Stitch] {
            for symbol in manifest.declared(kind) {
                let name = symbol.name.as_str();
                self.places.insert((story, name), kind);
                if let Some((knot, _)) = name.split_once('.') {
                    self.in_knot.insert((story, knot, last(name)), kind);
                }
            }
        }
    }

    /// What has the name of this knot, stitch, label or global.
    fn by(
        &self,
        story: Option<FileId>,
        kind: SymbolKind,
        symbol: &DeclaredSymbol,
    ) -> Option<SymbolKind> {
        use SymbolKind::{Label, List, ListItem, Stitch};
        let name = last(&symbol.name);
        let is_place = matches!(kind, Stitch | Label);
        let global = [
            // At the top level it is a duplicate of the knot.
            (&self.knots, !is_place || symbol.name.contains('.')),
            (&self.lists, kind != List),
            (&self.items, kind != ListItem),
            (&self.variables, is_place),
        ]
        .into_iter()
        .filter(|&(_, counts)| counts)
        .find_map(|(names, _)| names.get(&(story, name)).copied());
        // A label, and what stands directly in what it is in.
        global.or_else(|| {
            let (knot, rest) = symbol.name.split_once('.').filter(|_| kind == Label)?;
            let in_knot = rest.contains('.').then(|| format!("{knot}.{name}"));
            [in_knot.as_deref(), Some(name)]
                .into_iter()
                .flatten()
                .find_map(|place| self.places.get(&(story, place)).copied())
        })
    }

    /// What has the name of this parameter or temp.
    fn by_local(&self, story: Option<FileId>, local: &LocalSymbol) -> Option<SymbolKind> {
        let name = local.name.as_str();
        let global = [&self.knots, &self.lists, &self.items, &self.variables];
        let global = global
            .into_iter()
            .find_map(|names| names.get(&(story, name)));
        // Anything in the knot counts, and at the top of the story.
        let knot = local.scope.knot.as_deref();
        global
            .or_else(|| knot.and_then(|knot| self.in_knot.get(&(story, knot, name))))
            .or_else(|| self.places.get(&(story, name)))
            .copied()
    }
}

pub(crate) fn check(
    files: &[(FileId, &SymbolManifest, Checks)],
    stories: &Stories,
) -> Vec<Diagnostic> {
    use SymbolKind::{Constant, Label, List, ListItem, Param, Stitch, Temp, Variable};

    let files: Vec<_> = files
        .iter()
        .filter(|(_, _, checks)| checks.one_kind_per_name)
        .map(|&(file, manifest, _)| (file, manifest, stories.of(file)))
        .collect();
    let mut taken = Taken::default();
    for (_, manifest, stories) in &files {
        for &story in stories {
            taken.add(story, manifest);
        }
    }

    let mut out = Vec::new();
    let mut declared = BTreeMap::new();
    for (file, manifest, stories) in &files {
        let mut report = |range: TextRange, message: String| {
            out.push(Diagnostic {
                file: *file,
                range,
                message,
                code: DiagnosticCode::E206,
            });
        };
        for kind in [List, ListItem, Variable, Constant, Stitch, Label] {
            for symbol in manifest.declared(kind) {
                let other = stories
                    .iter()
                    .find_map(|&story| taken.by(story, kind, symbol));
                if let Some(other) = other {
                    let (name, a) = (
                        last(&symbol.name),
                        if other == kind { "another" } else { "a" },
                    );
                    let (kind, other) = (word(kind), word(other));
                    report(
                        symbol.range,
                        format!("{kind} `{name}` has the name of {a} {other}"),
                    );
                }
            }
        }
        for local in &manifest.locals {
            // What a block declares for itself is a brink extension.
            if local.binding != 0 || !matches!(local.kind, Param | Temp) {
                continue;
            }
            let (kind, name) = (word(local.kind), &local.name);
            let other = stories
                .iter()
                .find_map(|&story| taken.by_local(story, local));
            // All root content of a story is one container.
            let scope = &local.scope;
            let home = scope.knot.is_some().then_some(*file);
            let this = (*file, local.range);
            let is_second = stories.iter().fold(false, |second, &story| {
                let key = (story, home, &scope.knot, &scope.stitch, name);
                second | (*declared.entry(key).or_insert(this) != this)
            });
            if let Some(other) = other {
                let other = word(other);
                report(
                    local.range,
                    format!("{kind} `{name}` has the name of a {other}"),
                );
            } else if is_second {
                report(
                    local.range,
                    format!("{kind} `{name}` is already declared here"),
                );
            }
        }
    }
    out
}

/// What the author wrote of a symbol's whole name.
fn last(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}
