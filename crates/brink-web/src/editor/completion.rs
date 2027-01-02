use std::cell::LazyCell;
use std::collections::{BTreeSet, HashMap};

use brink_ir::{FileId, SymbolInfo, SymbolKind};
use wasm_bindgen::prelude::*;

use super::{EditorSession, ViewContext};
use crate::editor_dto::{
    CompletionItemJs, dedupe_out_of_scope, include_distance, symbol_kind_str, typed_detail,
};

type FilesByName<'a> = HashMap<(SymbolKind, &'a str), Vec<FileId>>;

/// What an `INCLUDE` makes available: everything but parameters and temps.
const IMPORTABLE: [SymbolKind; 9] = [
    SymbolKind::Knot,
    SymbolKind::Stitch,
    SymbolKind::Variable,
    SymbolKind::Constant,
    SymbolKind::List,
    SymbolKind::ListItem,
    SymbolKind::External,
    SymbolKind::Label,
    SymbolKind::Struct,
];

#[wasm_bindgen]
impl EditorSession {
    /// The files an `INCLUDE` path in `path` can name (#3731), as the JSON
    /// [`Self::completions_impl`] returns. Each replaces from where the path
    /// starts (`start`, a session offset; the caret is `offset` in the
    /// editor's coordinates and `abs_offset` in the session's).
    fn include_completions(
        &self,
        path: &str,
        source: &str,
        start: usize,
        offset: u32,
        abs_offset: u32,
    ) -> String {
        let db = self.project.db();
        let files = db
            .file_ids()
            .filter(|&file| !self.project.db().is_library_file(file))
            .filter_map(|file| db.file_path(file));
        let typed = abs_offset.saturating_sub(u32::try_from(start).unwrap_or(u32::MAX));
        let replace_from = Some(offset.saturating_sub(typed));
        let main = db.file_id(path).and_then(|file| db.main_path(file));
        let main = main.unwrap_or(path);
        let end = abs_offset as usize;
        let items: Vec<CompletionItemJs> =
            brink_ide::include_path_completions(path, main, source, start, end, files)
                .into_iter()
                .map(|file| CompletionItemJs {
                    name: file,
                    kind: "file".to_owned(),
                    replace_from,
                    ..Default::default()
                })
                .collect();
        serde_json::to_string(&items).unwrap_or_default()
    }

    /// Compute completions for a document handle at the given offset. Returns JSON array.
    pub fn completions_doc(&self, doc: u32, offset: u32) -> String {
        let Some(d) = self.docs.get(&doc) else {
            return "[]".to_owned();
        };
        crate::perf::time("ide.completions", || {
            self.completions_impl(&d.path, d.view.as_ref(), offset)
        })
    }

    /// Compute completions at the given byte offset. Returns JSON array.
    pub fn completions(&self, offset: u32) -> String {
        crate::perf::time("ide.completions", || {
            self.completions_impl(&self.active_path, self.view.as_ref(), offset)
        })
    }
}

impl EditorSession {
    /// The files that declare each name. The index has one file for a name, even
    /// if several declare it.
    fn files_by_name(&self) -> FilesByName<'_> {
        let db = self.project.db();
        let mut files = FilesByName::new();
        for file in db.file_ids() {
            let Some(manifest) = db.manifest(file) else {
                continue;
            };
            for kind in IMPORTABLE {
                for symbol in manifest.declared(kind) {
                    let name = (kind, symbol.name.as_str());
                    files.entry(name).or_default().push(file);
                }
            }
        }
        files
    }

    /// The file to `INCLUDE` in `path` to use `symbol`: the nearest that
    /// declares it. `None` if `path` reaches one of them already.
    fn file_to_include(
        &self,
        path: &str,
        reachable: &BTreeSet<FileId>,
        files_by_name: &FilesByName<'_>,
        symbol: &SymbolInfo,
    ) -> Option<String> {
        let name = (symbol.kind, symbol.name.as_str());
        let declaring = files_by_name.get(&name).map_or(&[][..], Vec::as_slice);
        if declaring.iter().any(|file| reachable.contains(file)) {
            return None;
        }
        (declaring.iter().chain([&symbol.file]))
            .filter_map(|file| self.project.db().file_path(*file))
            .min_by_key(|file| include_distance(path, file))
            .map(str::to_owned)
    }

    fn completions_impl(&self, path: &str, view: Option<&ViewContext>, offset: u32) -> String {
        let Some(file_id) = self.project.db().file_id(path) else {
            return "[]".to_owned();
        };
        let Some(source) = self.project.db().source(file_id) else {
            return "[]".to_owned();
        };
        let analysis = self.project.db().analysis();

        let abs_offset = self.to_absolute(path, view, offset);
        let db = self.project.db();
        let (Some((ctx, scope)), Some(rules)) = (
            brink_ide::completion_position(db, file_id, abs_offset as usize),
            db.rules(file_id),
        ) else {
            return "[]".to_owned();
        };

        // Cue-name completion (issue #2134, `docs/prose-dialect-spec.md`
        // §5): every `@NAME` cue harvested anywhere in the project — not
        // just this file — completes here, mirroring `brink-lsp`'s
        // `completion` handler. Reads the range-free completion projection
        // (`harvest_completion_names`), not the raw `harvest_index`, for
        // the same Eq-cutoff reason `resolution_index_query` exists for the
        // symbol index.
        //
        // A project without any cue yet offers nothing, rather than falling
        // back to ordinary symbols.
        if matches!(ctx, brink_ide::CompletionContext::CueName) {
            let names = db.harvest_completion_names();
            let items: Vec<CompletionItemJs> = names
                .cues
                .iter()
                .map(|name| CompletionItemJs {
                    name: name.clone(),
                    kind: "cue".to_owned(),
                    ..Default::default()
                })
                .collect();
            return serde_json::to_string(&items).unwrap_or_default();
        }

        // An `INCLUDE` path (#3731) completes the files it can name.
        if let brink_ide::CompletionContext::IncludePath { start } = ctx {
            return self.include_completions(path, source, start, offset, abs_offset);
        }

        // Auto-import (#312 F): symbols declared in files NOT reachable from the
        // current file's INCLUDE graph are still offered, but tagged as
        // out-of-scope so the editor can render a "from <file>" affordance and
        // insert the INCLUDE on accept. Reachability includes the current file
        // itself; locals (params/temps) carry no owning importable file.
        let reachable = self
            .project
            .db()
            .file_id(path)
            .map(|id| self.project.db().reachable_from(id));

        // T1e (docs/t1e-spec.md §2, issue #850): `ref` argument ROOT
        // position — completion right after `ref ` narrows to durable
        // cells only (`VAR`s, the E080 rule every `ref lvalue-path` root
        // must satisfy), instead of the full `FunctionArgs` set (which also
        // offers CONST/param/temp/ListItem — none of them a legal `ref`
        // root, so offering them there would suggest an argument that's
        // guaranteed to fail analysis). Path *continuations* (`ref npc.`,
        // `ref inventory[`) aren't narrowed here — see
        // `ref_arg_root_prefix`'s own doc for why that's out of scope for
        // "where cheap".
        let ref_root = brink_ide::ref_arg_root_prefix(source, abs_offset as usize);

        let native = db.is_native(file_id);
        let files_by_name = LazyCell::new(|| self.files_by_name());
        let symbol_items = brink_ide::visible_symbols(&analysis.index, &ctx, &scope)
            .into_iter()
            // `.ink` and `.brink` files can't use each other (#3864).
            .filter(|info| db.is_native(info.file) == native)
            .filter(|info| ref_root.is_none() || info.kind == brink_ir::SymbolKind::Variable)
            .map(|info| {
                let is_local = matches!(
                    info.kind,
                    brink_ir::SymbolKind::Param | brink_ir::SymbolKind::Temp
                );
                // A symbol is out of scope when no file that declares it is
                // reachable from the current file. Locals are never imported.
                let source_file = (reachable.as_ref())
                    .filter(|set| !is_local && !set.contains(&info.file))
                    .and_then(|set| self.file_to_include(path, set, &files_by_name, info));
                let out_of_scope = source_file.is_some();
                CompletionItemJs {
                    name: info.name.clone(),
                    kind: symbol_kind_str(info.kind).to_owned(),
                    // Callables get a typed signature from /// docs or the host
                    // manifest, if any; otherwise the kind-derived detail.
                    detail: typed_detail(analysis, info).or_else(|| info.detail.clone()),
                    insert: None,
                    out_of_scope,
                    source_file,
                    replace_from: None,
                }
            });

        // Host value picker (#174): in an argument slot whose param has a value
        // source, offer its labelled values first (display the label, insert the
        // literal) — static items from the manifest, or `host` items from the
        // pushed cache.
        let mut items: Vec<CompletionItemJs> = Vec::new();
        // Host value-picker literals aren't legal `ref` roots either (#850) —
        // gate the same way the symbol-kind filter above does.
        if matches!(ctx, brink_ide::CompletionContext::FunctionArgs) && ref_root.is_none() {
            items.extend(
                brink_ide::signature::argument_value_completions(
                    analysis,
                    source,
                    abs_offset as usize,
                    Some(&self.host_values),
                )
                .into_iter()
                .map(|v| CompletionItemJs {
                    name: v.label,
                    kind: "value".to_owned(),
                    detail: v.detail,
                    insert: Some(v.value),
                    ..Default::default()
                }),
            );
        }

        // Multiple definitions of one name (#312 F): when a name is declared in
        // several out-of-scope files, keep only the nearest by relative-path
        // distance so the auto-import targets a single deterministic file. In-
        // scope duplicates (already reachable) are left untouched — they insert
        // no INCLUDE. `dedupe_out_of_scope` sorts, so the result is stable.
        let symbol_items = dedupe_out_of_scope(path, symbol_items.collect());
        items.extend(symbol_items);

        // Stdlib slice 1 completion (docs/t1b-surface-spec.md §5, #589,
        // #600), except in strict ink; an
        // author-defined symbol of the same name is already offered above
        // (shadowing, per §5), mirroring brink-lsp's `completion` handler.
        items.extend(
            brink_ide::stdlib_completions(&ctx, rules)
                .iter()
                .map(|f| CompletionItemJs {
                    name: f.name.to_owned(),
                    kind: "stdlib".to_owned(),
                    detail: Some(f.signature_label()),
                    ..Default::default()
                }),
        );

        serde_json::to_string(&items).unwrap_or_default()
    }
}
