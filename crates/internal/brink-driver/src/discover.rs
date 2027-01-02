//! BFS discovery of files reachable via INCLUDEs.

use std::collections::HashSet;
use std::io;

use brink_db::{ProjectDb, compute_relative_path, resolve_include_path};
use tracing::{debug, info};

/// Errors from file discovery.
#[derive(Debug, thiserror::Error)]
pub enum DiscoverError {
    /// File I/O error during discovery.
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    /// Circular INCLUDE dependency detected.
    #[error("circular INCLUDE: {0}")]
    CircularInclude(String),
    /// A native discovery key is not root-relative (contains a `..`
    /// segment). `native_module_path` treats `..` literally, so letting one
    /// through would mint a bogus module (`../x.brink` → `story::..::x`) —
    /// save-key-identity-critical (issue #1288 review note (a)). Every
    /// current `SourceTree` (`RealFs`, `GitRev`, `InMemory`) already
    /// produces root-relative, `..`-free keys; this guards against a future
    /// implementation that doesn't.
    #[error("source key `{0}` is not root-relative (contains `..`)")]
    InvalidKey(String),
    /// A key `discover_native` was handed does not have the `.brink`
    /// extension. `discover_native` must only ever see native source (issue
    /// #1371): `tree` is a `&dyn SourceTree`, and nothing at the type level
    /// stops a caller from handing it an implementation scoped wider than
    /// `.brink` alone — e.g. `brink_source_tree::InMemory`, the tree
    /// `brink-web`'s `compile()` builds (`.ink`-keyed) and hands to
    /// `brink_compiler::project::Project::load`, not to native discovery — which
    /// would let `.ink` text be parsed as brink source. Checked (like
    /// [`InvalidKey`](Self::InvalidKey)) before
    /// any file is loaded, so a violation rejects the whole discovery, not
    /// just the offending key.
    #[error("source key `{0}` is not a native `.brink` file")]
    NonNativeKey(String),
}

/// Discover all files reachable via INCLUDEs from the entry point.
///
/// Performs BFS: reads each file, parses it via `db.set_file()`, then follows
/// its INCLUDEs, whose paths all start at the entry's folder (#3837). After all
/// files are loaded, rebuilds the include graph and checks for cycles. `entry`
/// becomes the database's entry, so that the graph has the same paths.
pub fn discover<F>(db: &mut ProjectDb, entry: &str, read_file: &mut F) -> Result<(), DiscoverError>
where
    F: FnMut(&str) -> Result<String, io::Error>,
{
    // Each file with the `INCLUDE` that named it: the file it is in, its path.
    let mut queue: Vec<(String, Option<(String, String)>)> = vec![(entry.to_string(), None)];
    let mut seen: HashSet<String> = HashSet::new();

    while let Some((path, named_by)) = queue.pop() {
        if !seen.insert(path.clone()) {
            continue;
        }

        let source = match (read_file(&path), named_by) {
            (Err(error), Some((file, include))) => {
                return Err(unread_include(entry, &file, &include, &error, read_file).into());
            }
            (source, _) => source?,
        };
        let file_id = db.set_file(&path, source);

        // Discover INCLUDEs
        if let Some(hir) = db.hir(file_id) {
            for include in &hir.includes {
                // A bare `INCLUDE` (no path) lowers to an `IncludeSite` with
                // an empty `file_path` — the parser already flagged this as
                // E037 ("expected file path"). Reading the empty path here
                // would surface an `Io` error before that diagnostic ever
                // reaches the user, so skip it and let discovery continue.
                if include.file_path.is_empty() {
                    debug!(from = path, "skipping empty INCLUDE path (E037)");
                    continue;
                }
                let resolved = resolve_include_path(entry, &include.file_path);
                if !seen.contains(&resolved) {
                    debug!(from = path, include = resolved, "discovered INCLUDE");
                    queue.push((resolved, Some((path.clone(), include.file_path.clone()))));
                }
            }
        }
    }

    db.set_entry(entry);
    // Rebuild include graph now that all files are loaded
    db.rebuild_include_graph();

    // Detect circular includes
    if let Some(cycle) = db.find_cycle() {
        let names: Vec<_> = cycle.iter().filter_map(|id| db.file_path(*id)).collect();
        return Err(DiscoverError::CircularInclude(names.join(" -> ")));
    }

    info!(files = seen.len(), "discovery complete");
    Ok(())
}

/// The error for `INCLUDE include` in `file`, whose file can't be read. brink
/// used to look in `file`'s folder, so if there is one there, it says what to
/// write instead.
fn unread_include<F>(
    entry: &str,
    file: &str,
    include: &str,
    error: &io::Error,
    read_file: &mut F,
) -> io::Error
where
    F: FnMut(&str) -> Result<String, io::Error>,
{
    let nearby = resolve_include_path(file, include);
    let reason = if nearby != resolve_include_path(entry, include) && read_file(&nearby).is_ok() {
        let path = compute_relative_path(entry, &nearby);
        format!("INCLUDE paths start at the folder of {entry}, so write `INCLUDE {path}`")
    } else {
        error.to_string()
    };
    let message = format!("can't read `INCLUDE {include}` in {file}: {reason}");
    io::Error::new(error.kind(), message)
}

#[cfg(test)]
mod tests {
    use brink_db::resolve_include_path;

    #[test]
    fn resolve_relative_include() {
        assert_eq!(
            resolve_include_path("src/main.ink", "utils.ink"),
            "src/utils.ink"
        );
    }

    #[test]
    fn resolve_no_directory() {
        assert_eq!(resolve_include_path("story.ink", "other.ink"), "other.ink");
    }

    #[test]
    fn resolve_nested_directory() {
        assert_eq!(
            resolve_include_path("story.ink", "lib/helpers.ink"),
            "lib/helpers.ink"
        );
    }

    #[test]
    fn resolve_parent_traversal_normalized() {
        // `..` collapses to a clean key so upward includes resolve to real
        // files (system-wide; see docs/decision-log.md).
        assert_eq!(resolve_include_path("a/b/c.ink", "../d.ink"), "a/d.ink");
    }

    #[test]
    fn resolve_deep_nesting() {
        assert_eq!(resolve_include_path("a/b/c.ink", "d/e.ink"), "a/b/d/e.ink");
    }

    /// Issue #3837: the error names the `INCLUDE`, and the path to write if the
    /// file is where brink used to look, next to the file with the `INCLUDE`.
    #[test]
    fn a_missing_include_says_where_it_is() {
        let error = |files: &[(&str, &str)]| {
            let read = |path: &str| {
                let file = files.iter().find(|(name, _)| *name == path);
                file.map(|(_, source)| (*source).to_owned())
                    .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no file"))
            };
            let result = crate::Driver::new().discover("story/main.ink", read);
            result.err().map(|error| error.to_string())
        };
        let main = ("story/main.ink", "INCLUDE sub/a.ink\n-> END\n");
        let a = ("story/sub/a.ink", "INCLUDE b.ink\n");
        assert_eq!(
            error(&[main]).as_deref(),
            Some("I/O error: can't read `INCLUDE sub/a.ink` in story/main.ink: no file")
        );
        assert_eq!(
            error(&[main, a]).as_deref(),
            Some("I/O error: can't read `INCLUDE b.ink` in story/sub/a.ink: no file")
        );
        assert_eq!(
            error(&[main, a, ("story/sub/b.ink", "")]).as_deref(),
            Some(
                "I/O error: can't read `INCLUDE b.ink` in story/sub/a.ink: INCLUDE paths \
                 start at the folder of story/main.ink, so write `INCLUDE sub/b.ink`"
            )
        );
        assert_eq!(error(&[main, a, ("story/b.ink", "")]), None);
        assert_eq!(error(&[]).as_deref(), Some("I/O error: no file"));
    }

    /// #1504(b), reachable form: an editor session that admits an
    /// `INCLUDE` target before the entry file itself (`brink-lsp`'s
    /// `load_file_from_disk`, which can walk-and-load a
    /// sibling ahead of an explicit `did_open` on the entry) mints the
    /// entry a different numeric `FileId` than [`super::discover`] does —
    /// `discover` always seeds its BFS queue with the entry, so a
    /// from-scratch compile always mints the entry `FileId(0)`. The
    /// synthesized root terminus used to be keyed by that numeric id
    /// (`attach_root_final_gather`), not by anything content-derived, so the
    /// container-id set an editor-order load produced diverged from a real
    /// compile of the identical tree — the ink-mode sibling of the
    /// editor-vs-compile identity parity `discover_native.rs` already guards
    /// for native. #1504 re-keyed the terminus on the owning file's *path*
    /// (`hir::root_content_scope_path`), so the two REGISTRATION ORDERS now
    /// agree; this runs as the regression test for that, narrowly.
    ///
    /// Narrowly, because this test holds the path spelling fixed
    /// (`"entry.ink"`/`"sibling.ink"` in both orders) and varies only which
    /// `FileId` gets assigned first. It does **not** cover the wider
    /// spelling-parity gap flagged in review on #1693 and closed by #1696:
    /// this test builds a `Driver` directly, bypassing
    /// `brink-compiler/src/driver.rs`'s `prepare_driver` (which now
    /// registers a root-relative-key qualifier via `ProjectDb::set_ink_root`)
    /// and `brink-lsp`'s `register_native_root` (which now registers the
    /// same session root under `set_ink_root` alongside `set_native_root`),
    /// so a `Driver` used this directly still qualifies by the raw
    /// registered path — see
    /// `crates/brink-compiler/tests/issue_1504_root_content_identity.rs`'s
    /// `root_content_ids_are_stable_across_entry_path_spellings`, which
    /// covers the fixed behavior through `prepare_driver`, and
    /// `docs/root-content-identity-findings.md`'s "Known limitation" section
    /// for the full history.
    #[test]
    fn root_content_ids_agree_between_discover_and_editor_order() {
        use std::collections::BTreeSet;
        use std::collections::HashMap;

        use brink_format::DefinitionId;

        const ENTRY: &str = "INCLUDE sibling.ink\n* one\n* two\n- gathered\n";
        const SIBLING: &str = "=== helper ===\nhelper text\n-> DONE\n";

        fn container_ids(container: &brink_ir::lir::Container, out: &mut BTreeSet<DefinitionId>) {
            out.insert(container.id);
            for child in &container.children {
                container_ids(child, out);
            }
        }

        fn ids_via(db: &brink_db::ProjectDb) -> BTreeSet<DefinitionId> {
            let mut out = BTreeSet::new();
            let program = db
                .lir_product()
                .and_then(|p| p.program.as_ref())
                .expect("lowering succeeds");
            container_ids(&program.root, &mut out);
            out
        }

        // (1) Compile order: `discover` seeds the BFS from the entry, so
        // `entry.ink` mints `FileId(0)`.
        let mut compiled = crate::Driver::new();
        let files: HashMap<&str, &str> = [("entry.ink", ENTRY), ("sibling.ink", SIBLING)].into();
        compiled
            .discover("entry.ink", |path: &str| {
                files
                    .get(path)
                    .map(|s| (*s).to_string())
                    .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, path))
            })
            .expect("discovery succeeds");
        compiled.db_mut().set_entry("entry.ink");

        // (2) Editor order: the sibling is admitted first (e.g. a workspace
        // walk, or an `INCLUDE` chased before the entry itself is opened) —
        // `entry.ink` mints `FileId(1)` instead.
        let mut edited = crate::Driver::new();
        edited.db_mut().set_file("sibling.ink", SIBLING.to_string());
        edited.db_mut().set_file("entry.ink", ENTRY.to_string());
        edited.db_mut().set_entry("entry.ink");

        assert_eq!(
            ids_via(edited.db()),
            ids_via(compiled.db()),
            "editor-order file registration must mint the SAME root-content \
             DefinitionIds a real `discover` compile of the same tree mints"
        );
    }
}
