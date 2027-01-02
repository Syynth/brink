//! The Tauri shell for brink-desktop (docs/desktop-shell-spec.md, D1).
//!
//! Custom commands instead of the fs plugin: the shell owns filesystem
//! policy, and the stay-inside-the-project-root guard lives here, next to
//! the I/O it guards. The frontend passes the project root (obtained from
//! our own `pick_project_folder` dialog) plus project-relative paths; this
//! module rejects anything absolute or `..`-carrying for every project-file
//! path it resolves (`resolve`, used by `read_file`/`write_file`/
//! `rename_file`/`delete_file`/`append_backups`). Absolute paths reach the
//! shell from exactly one place — a native save dialog's chosen output —
//! and those commands (`save_bytes_dialog`) receive the path from the
//! dialog itself rather than from webview input, so they never go through
//! `resolve` at all.

use std::path::{Component, Path, PathBuf};

use brink_source_tree::{OutsideAnswers, OutsideFile};

use tauri_plugin_dialog::DialogExt;

/// The OTA web-bundle store (`docs/desktop-ota-spec.md` Stage 2) — where an
/// over-the-air bundle lives, how it is promoted, and how a bundle that
/// cannot boot is rolled back.
mod bundles;

/// Fetching and verifying an OTA web bundle — the `minShellVersion` gate,
/// the hash and signature checks, and the archive-entry rules.
mod bundle_update;
mod spellcheck;

/// Shell I/O errors. Serialized as their display string across the IPC
/// boundary (Tauri command errors must be `Serialize`).
#[derive(Debug, thiserror::Error)]
enum ShellError {
    #[error("path escapes the project root: {0}")]
    PathEscape(String),
    #[error("io error on {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("cannot create project: {0}")]
    InvalidNewProject(String),
}

impl serde::Serialize for ShellError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

fn io_err(path: &Path, source: std::io::Error) -> ShellError {
    ShellError::Io {
        path: path.display().to_string(),
        source,
    }
}

/// Join a project-relative key onto the root, rejecting absolute paths and
/// any `..` component. The root itself came from our own folder dialog and
/// is trusted; the relative key came from the webview and is not.
fn resolve(root: &str, rel: &str) -> Result<PathBuf, ShellError> {
    let rel_path = Path::new(rel);
    let escapes = rel_path.is_absolute()
        || rel_path
            .components()
            .any(|c| !matches!(c, Component::Normal(_)));
    if escapes {
        return Err(ShellError::PathEscape(rel.to_owned()));
    }
    Ok(Path::new(root).join(rel_path))
}

/// Whether a directory entry participates in the project listing. Keep in
/// sync with `ENTRY_FALLBACKS` / the loadable set in `src/main.tsx`.
fn is_project_file(path: &Path) -> bool {
    if path.file_name().and_then(|n| n.to_str()) == Some("brink.toml") {
        return true;
    }
    matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("brink" | "ink")
    )
}

fn is_skipped_dir(name: &str) -> bool {
    name.starts_with('.') || name == "node_modules" || name == "target" || name == "dist"
}

/// Whether this is a temp file that [`atomic_write`] left behind, because the
/// app was killed before it could rename it (#2957). A young one may be in use
/// by another window, and the author can still look at it.
fn is_leftover(entry: &std::fs::DirEntry, now: std::time::SystemTime) -> bool {
    const DAY: u128 = 24 * 60 * 60 * 1_000_000_000;
    let Some(written) = temp_file_time(&entry.file_name()) else {
        return false;
    };
    let now = now
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    now.saturating_sub(written) >= DAY && entry.file_type().is_ok_and(|t| t.is_file())
}

/// List the project files below `dir`, and delete leftovers on the way.
fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) -> Result<(), ShellError> {
    let entries = std::fs::read_dir(dir).map_err(|e| io_err(dir, e))?;
    for entry in entries {
        let entry = entry.map_err(|e| io_err(dir, e))?;
        let path = entry.path();
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if path.is_dir() {
            if !is_skipped_dir(name) {
                walk(&path, root, out)?;
            }
        } else if is_leftover(&entry, std::time::SystemTime::now()) {
            // The project opens with or without it.
            let _ = std::fs::remove_file(&path);
        } else if is_project_file(&path) {
            if let Ok(rel) = path.strip_prefix(root) {
                // Provider keys are `/`-separated regardless of OS.
                let key = rel
                    .components()
                    .filter_map(|c| c.as_os_str().to_str())
                    .collect::<Vec<_>>()
                    .join("/");
                out.push(key);
            }
        }
    }
    Ok(())
}

/// The machine's font families for Settings › Player › Font (#3439): a
/// browser cannot enumerate installed fonts (fingerprinting; the Local
/// Font Access API is Chromium-only and `WKWebView` has nothing), the shell
/// can. Family names only — the studio resolves a name through CSS.
/// Enumerated once per app run: the system font set does not change under
/// a running app often enough to pay a directory walk per Settings open.
#[tauri::command]
async fn list_system_fonts() -> Vec<String> {
    static FONTS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut db = fontdb::Database::new();
            db.load_system_fonts();
            fold_families(db.faces().flat_map(|face| {
                face.families
                    .iter()
                    .map(|(name, _lang)| name.clone())
                    .collect::<Vec<_>>()
            }))
        })
        .clone()
}

/// Sorted, de-duplicated (case-insensitively; first spelling wins),
/// blank-free family list — a face per weight/style must not list its
/// family five times, and "Arial" vs "arial" is one family.
fn fold_families(names: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = std::collections::BTreeMap::<String, String>::new();
    for name in names {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            continue;
        }
        seen.entry(trimmed.to_lowercase())
            .or_insert_with(|| trimmed.to_owned());
    }
    seen.into_values().collect()
}

#[tauri::command]
async fn list_files(root: String) -> Result<Vec<String>, ShellError> {
    let root_path = Path::new(&root);
    let mut out = Vec::new();
    walk(root_path, root_path, &mut out)?;
    // Deterministic listing regardless of directory iteration order.
    out.sort();
    Ok(out)
}

#[tauri::command]
async fn read_file(root: String, rel: String) -> Result<String, ShellError> {
    let path = resolve(&root, &rel)?;
    std::fs::read_to_string(&path).map_err(|e| io_err(&path, e))
}

#[tauri::command]
async fn write_file(root: String, rel: String, content: String) -> Result<(), ShellError> {
    let path = resolve(&root, &rel)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| io_err(parent, e))?;
    }
    atomic_write(&path, content.as_bytes()).map_err(|e| io_err(&path, e))
}

/// A same-directory temp-file path derived from `path`, unique per call
/// (issue #2445: concurrent writes to the same `path` must not race each
/// other over the same temp file). Leading-`.` hidden by convention, but
/// that dot is NOT what keeps it out of the project listing: `is_skipped_dir`'s
/// dot-rule applies only to directory names, both in `walk` and in
/// `watch_key`. What actually excludes the temp file is that
/// `is_project_file` matches only `brink.toml` or a `.brink`/`.ink`
/// extension, and this file's extension is the trailing disambiguator
/// (`.tmp.<pid>.<nanos>.<counter>`), never one of those — disambiguated by
/// process id, a monotonic in-process counter, and a nanosecond timestamp:
/// the counter alone already guarantees uniqueness within one process, but
/// the pid keeps two independently-launched instances (a dev rebuild racing
/// a still-running app, say) from ever colliding on a leftover temp name.
fn temp_path_for(path: &Path) -> PathBuf {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let counter = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let suffix = format!(".tmp.{pid}.{nanos}.{counter}");
    let mut file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    // A file name can have 255 bytes, and a backup's name has the whole path of
    // its file in it.
    while file_name.len() + suffix.len() + 1 > 255 {
        let Some((last, _)) = file_name.char_indices().next_back() else {
            break;
        };
        file_name = &file_name[..last];
    }
    path.with_file_name(format!(".{file_name}{suffix}"))
}

/// When a file was written, if its name is one that [`temp_path_for`] makes.
/// As nanoseconds since 1970.
fn temp_file_time(name: &std::ffi::OsStr) -> Option<u128> {
    let mut parts = name.to_str()?.strip_prefix('.')?.rsplitn(5, '.');
    let mut number = || {
        let part = parts.next()?;
        let digits = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        digits.then(|| part.parse::<u128>().ok()).flatten()
    };
    let (_counter, nanos, _pid) = (number()?, number()?, number()?);
    let ours = parts.next()? == "tmp" && !parts.next()?.is_empty();
    ours.then_some(nanos)
}

/// Write `content` to `path` so an interruption — most concretely, desktop
/// quit racing an in-flight `requestSave` (#2445: `destroy()` can run while
/// another queued write is still inside what used to be a plain
/// `std::fs::write`) — can never leave `path` holding a half-written file.
///
/// The technique is temp-write-then-rename: `content` lands first at a
/// fresh, uniquely-named temp file in `path`'s OWN directory (see
/// `temp_path_for`), then `path` is atomically replaced by renaming
/// the temp file over it. Same-directory is what makes the rename
/// same-filesystem, which is what makes it atomic on every OS Tauri
/// targets: POSIX `rename(2)` on Linux/macOS, and on Windows the
/// `MoveFileExW` call `std::fs::rename` issues there with
/// `MOVEFILE_REPLACE_EXISTING` — Windows rename-over-existing is handled by
/// that flag, not left to a bare POSIX-only assumption; it overwrites an
/// existing destination rather than erroring on it. At every instant,
/// `path` refers either to its old, complete content or to its new,
/// complete content — an interruption can only ever land before the rename
/// (old content stays; the temp file is orphaned, and [`walk`] deletes it
/// once it is a day old) or after it
/// completes (new content); the rename syscall itself is not interruptible
/// mid-effect by the process being torn down, so there is no window where
/// `path` is partially written.
///
/// This does NOT come for free relative to the plain `std::fs::write` (open
/// existing + truncate + write, preserving the original inode) it replaced.
/// Rename-over swaps the inode instead, which changes three things:
/// - **Permissions**: the temp file is created with the process's default
///   mode (`0666 & ~umask` on POSIX), not `path`'s existing mode, so a
///   read-only target (`0444`) comes back writable after being overwritten.
///   This function closes that gap by copying `path`'s permissions onto the
///   temp file before the rename, when `path` already exists — see below.
/// - **Hard links**: any hard link to `path` still points at the old inode
///   with its old content; it is not updated by the rename, whereas
///   `std::fs::write`'s in-place truncate would have been visible through
///   every link.
/// - **Symlinks-in**: if `path` is itself a symlink (e.g. a shared file
///   symlinked into a project folder, which `walk` lists like any other
///   entry), the rename replaces the symlink itself with the new file
///   rather than writing through it — the real target file is left stale
///   and the symlink no longer points at it.
///
/// One caveat this does NOT paper over: on Windows, `rename` can fail if
/// another process holds `path` open without `FILE_SHARE_DELETE` (e.g. a
/// third-party indexer with an exclusive lock), and separately,
/// `MOVEFILE_REPLACE_EXISTING` itself fails outright against a target with
/// `FILE_ATTRIBUTE_READONLY` set — so Windows and POSIX disagree on a
/// read-only target: POSIX only requires write permission on the
/// *directory* to rename over it, while Windows refuses. Both surface as an
/// ordinary `Err` here, exactly as a plain `std::fs::write` failing outright
/// would have.
///
/// **fsync judgment (deliberately NOT fsync'd before the rename):** the
/// corruption this function exists to prevent — a half-written target left
/// by a killed *process* — is fully closed by the temp+rename swap alone,
/// with no dependency on fsync: until the rename lands, `path` is
/// untouched; the moment it lands, it holds the complete new content. What
/// fsync would add on top is a different property — durability across an
/// OS/power-loss crash between the write and the filesystem journal's next
/// flush — which is not the failure mode #2445 is about (a controlled app
/// quit, not a power cut). No write in this shell calls
/// `sync_all`/`sync_data`, `write_backups`' ring writes included, so a power
/// cut can still lose the last ones. Hardening that is a separate decision,
/// and would have to start with the backup ring. Desktop writes happen on
/// every autosave tick and every `saveAll`/quit dispatch, so paying an
/// fsync's latency on each one is a tradeoff to make deliberately.
fn atomic_write(path: &Path, content: &[u8]) -> std::io::Result<()> {
    let tmp_path = temp_path_for(path);
    std::fs::write(&tmp_path, content)?;
    // Best-effort: carry the existing target's permissions onto the temp
    // file before the rename replaces it, so overwriting a read-only file
    // does not silently make it writable again (see the doc comment above).
    // A fresh target (no existing file) has nothing to carry — the process
    // default mode applies, same as `std::fs::write` creating a new file.
    if let Ok(meta) = std::fs::metadata(path) {
        let _ = std::fs::set_permissions(&tmp_path, meta.permissions());
    }
    let renamed = std::fs::rename(&tmp_path, path);
    if renamed.is_err() {
        // Best-effort: don't leave the temp file behind when the rename
        // itself failed. The rename's error is what the caller needs to
        // see, so this cleanup's own outcome is deliberately ignored.
        let _ = std::fs::remove_file(&tmp_path);
    }
    renamed
}

#[tauri::command]
async fn delete_file(root: String, rel: String) -> Result<(), ShellError> {
    let path = resolve(&root, &rel)?;
    std::fs::remove_file(&path).map_err(|e| io_err(&path, e))
}

#[tauri::command]
async fn rename_file(root: String, from: String, to: String) -> Result<(), ShellError> {
    let from_path = resolve(&root, &from)?;
    let to_path = resolve(&root, &to)?;
    if let Some(parent) = to_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| io_err(parent, e))?;
    }
    std::fs::rename(&from_path, &to_path).map_err(|e| io_err(&from_path, e))
}

// ── Filesystem watcher (docs/desktop-shell-spec.md D2) ──────────────
//
// Watches the open project root and emits `fs:external-change` events to
// the webview: `{ path: <project-relative key>, content: <text|null> }`,
// null meaning deleted. Events are debounced (300 ms of quiet) and
// filtered to project files, mirroring `list_files`' rules. The provider
// forwards them into `ProjectSession`'s #320 machinery — never-clobber
// 3-way against the last canonical save — which this watcher gives its
// first real filesystem.

/// The live watcher for the (single) open project. Dropping the watcher
/// stops event delivery; the debounce thread then exits on channel close.
struct WatchState {
    watcher: std::sync::Mutex<Option<notify::RecommendedWatcher>>,
    /// Files the applied `brink.toml` reads — `[dialogue]`'s file, the host
    /// manifest — as project-relative keys (#3671). Followed besides the
    /// project files, so a host regenerating its manifest is picked up.
    /// Shared with the debounce thread, which reads it per event.
    config_files: std::sync::Arc<std::sync::Mutex<std::collections::BTreeSet<String>>>,
    /// Shared with the debounce thread too.
    outside: std::sync::Arc<std::sync::Mutex<FollowedOutside>>,
}

/// The files outside the project's folder that its story includes and the author
/// allowed, whether they exist or not.
#[derive(Default)]
struct FollowedOutside {
    root: String,
    /// Where each one is, with the project's name for it.
    files: std::collections::BTreeMap<PathBuf, String>,
}

impl FollowedOutside {
    /// The folders to watch besides the project's.
    fn folders(&self) -> std::collections::BTreeSet<&Path> {
        let outside = |file: &&PathBuf| !file.starts_with(&self.root);
        let files = self.files.keys().filter(outside);
        files.filter_map(|file| file.parent()).collect()
    }
}

#[derive(Clone, serde::Serialize)]
struct ExternalChangeOut {
    path: String,
    content: Option<String>,
}

/// Project-relative key for an absolute path inside `root`, applying the
/// same skip rules as `list_files` (dotdirs, `node_modules`, target, dist)
/// and the same file filter — or one of `config_files`, the exact files
/// the config names (#3671), which are followed wherever they sit inside
/// the root: a manifest the host writes into `dist/` is still the
/// config's. None ⇒ neither, ignore. Nothing outside `root` has a key here;
/// see [`FollowedOutside`].
fn watch_key(
    root: &Path,
    abs: &Path,
    config_files: &std::collections::BTreeSet<String>,
) -> Option<String> {
    let rel = abs.strip_prefix(root).ok()?;
    let mut parts: Vec<&str> = Vec::new();
    for c in rel.components() {
        let s = c.as_os_str().to_str()?;
        parts.push(s);
    }
    let key = parts.join("/");
    if config_files.contains(&key) {
        return Some(key);
    }
    let (file, dirs) = parts.split_last()?;
    if dirs.iter().any(|d| is_skipped_dir(d)) {
        return None;
    }
    if !is_project_file(Path::new(file)) {
        return None;
    }
    Some(key)
}

/// The files the applied `brink.toml` reads (#3671), as the webview's
/// `ProjectSession` reports them: the watcher follows these besides the
/// project files, replacing the previous set. A path that would leave the
/// project folder is dropped: the only files that the shell follows outside it
/// are included ones in a folder that the author allowed (decision log
/// 2026-10-09, `docs/desktop-shell-spec.md`).
#[tauri::command]
#[expect(
    clippy::needless_pass_by_value,
    reason = "Tauri implements `CommandArg` for `State` only by value — the \
              by-value parameter is the command ABI, not an avoidable move."
)]
fn watch_config_files(state: tauri::State<'_, WatchState>, paths: Vec<String>) {
    let inside: std::collections::BTreeSet<String> = paths
        .into_iter()
        .filter(|p| resolve("", p).is_ok())
        .collect();
    *state
        .config_files
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = inside;
}

#[tauri::command]
async fn start_watch(
    app: tauri::AppHandle,
    state: tauri::State<'_, WatchState>,
    root: String,
) -> Result<(), ShellError> {
    use notify::Watcher;
    use tauri::Emitter;

    let (tx, rx) = std::sync::mpsc::channel::<notify::Result<notify::Event>>();
    let mut watcher = notify::recommended_watcher(move |res| {
        let _ = tx.send(res);
    })
    .map_err(|e| ShellError::Io {
        path: root.clone(),
        source: std::io::Error::other(e),
    })?;
    watcher
        .watch(Path::new(&root), notify::RecursiveMode::Recursive)
        .map_err(|e| ShellError::Io {
            path: root.clone(),
            source: std::io::Error::other(e),
        })?;
    {
        let mut outside = lock(&state.outside);
        if outside.root != root {
            *outside = FollowedOutside::default();
        }
        for folder in outside.folders() {
            // Without it, a change is only noticed when the project opens again.
            let _ = watcher.watch(folder, notify::RecursiveMode::NonRecursive);
        }
    }

    // Replacing any previous watcher stops its delivery; its debounce
    // thread exits when the dropped watcher's channel disconnects.
    *state
        .watcher
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(watcher);

    let config_files = std::sync::Arc::clone(&state.config_files);
    let outside = std::sync::Arc::clone(&state.outside);
    let root_path = PathBuf::from(root);
    std::thread::spawn(move || {
        let mut pending: std::collections::BTreeSet<PathBuf> = std::collections::BTreeSet::new();
        loop {
            match rx.recv_timeout(std::time::Duration::from_millis(300)) {
                Ok(Ok(event)) => pending.extend(event.paths),
                Ok(Err(_)) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    let named = config_files
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .clone();
                    for abs in std::mem::take(&mut pending) {
                        let inside = watch_key(&root_path, &abs, &named);
                        let outside = lock(&outside).files.get(&abs).cloned();
                        let Some(key) = inside.or(outside) else {
                            continue;
                        };
                        let content = match std::fs::read_to_string(&abs) {
                            Ok(text) => Some(text),
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                            Err(_) => continue, // transient; a later event retries
                        };
                        let _ = app.emit(
                            "fs:external-change",
                            ExternalChangeOut { path: key, content },
                        );
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });
    Ok(())
}

#[tauri::command]
async fn stop_watch(state: tauri::State<'_, WatchState>) -> Result<(), ShellError> {
    *state
        .watcher
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    Ok(())
}

// ── Included files outside the project's folder (`brink_source_tree::OutsideAnswers`) ──

/// Held while the author's answers are changed.
struct OutsideAnswersLock(std::sync::Mutex<()>);

fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn outside_answers_path(app: &tauri::AppHandle) -> Result<PathBuf, ShellError> {
    use tauri::Manager;
    let folder = app.path().app_data_dir().map_err(|e| ShellError::Io {
        path: "app-data dir".to_owned(),
        source: std::io::Error::other(e),
    })?;
    Ok(folder.join("outside-folders.json"))
}

/// The answers in a file. There are none in one that can't be read, so the
/// author is asked again.
fn load_outside_answers(file: &Path) -> OutsideAnswers {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    OutsideAnswers(serde_json::from_str(&text).unwrap_or_default())
}

/// The text of a file outside the project's folder that its story includes, if
/// the author allowed it. From then on, changes to it are reported.
#[tauri::command]
async fn read_outside_file(
    app: tauri::AppHandle,
    state: tauri::State<'_, WatchState>,
    root: String,
    path: String,
) -> Result<serde_json::Value, ShellError> {
    use notify::Watcher;

    let answers = load_outside_answers(&outside_answers_path(&app)?);
    let found = match answers.find(&root, &path) {
        OutsideFile::Text(text) => serde_json::json!({ "kind": "text", "text": text }),
        OutsideFile::Missing => serde_json::json!({ "kind": "missing" }),
        OutsideFile::Ask { folder } => serde_json::json!({ "kind": "ask", "folder": folder }),
        OutsideFile::Refused { folder } => {
            serde_json::json!({ "kind": "refused", "folder": folder })
        }
    };
    if Path::new(&path).extension().is_some_and(|e| e == "ink") && answers.allow(&root, &path) {
        let file = brink_source_tree::full_path(&root, &path);
        let folder = file.parent().map(Path::to_path_buf);
        let is_new = {
            let mut outside = lock(&state.outside);
            if outside.root != root {
                *outside = FollowedOutside {
                    root,
                    ..FollowedOutside::default()
                };
            }
            outside.files.insert(file, path).is_none()
        };
        if let (true, Some(folder), Some(watcher)) = (is_new, folder, lock(&state.watcher).as_mut())
        {
            let _ = watcher.watch(&folder, notify::RecursiveMode::NonRecursive);
        }
    }
    Ok(found)
}

/// The folders that the author was asked about for a project.
#[tauri::command]
async fn outside_folders(
    app: tauri::AppHandle,
    root: String,
) -> Result<Vec<serde_json::Value>, ShellError> {
    let answers = load_outside_answers(&outside_answers_path(&app)?);
    let folders = answers.of(&root);
    let folders = folders
        .map(|(folder, allowed)| serde_json::json!({ "folder": folder, "allowed": allowed }));
    Ok(folders.collect())
}

/// Remember whether a project may include the `.ink` files in a folder.
#[tauri::command]
async fn answer_outside_folder(
    app: tauri::AppHandle,
    state: tauri::State<'_, WatchState>,
    answers_lock: tauri::State<'_, OutsideAnswersLock>,
    root: String,
    folder: String,
    allowed: bool,
) -> Result<(), ShellError> {
    let path = outside_answers_path(&app)?;
    let _held = lock(&answers_lock.0);
    let mut answers = load_outside_answers(&path);
    answers.set(&root, &folder, allowed);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| io_err(parent, e))?;
    }
    let json = serde_json::to_string_pretty(&answers.0).map_err(|e| ShellError::Io {
        path: path.display().to_string(),
        source: std::io::Error::other(e),
    })?;
    atomic_write(&path, json.as_bytes()).map_err(|e| io_err(&path, e))?;

    let mut outside = lock(&state.outside);
    if outside.root == root {
        outside.files.retain(|_, path| answers.allow(&root, path));
    }
    Ok(())
}

// ── Backup ring (docs/desktop-shell-spec.md D2; 2026-08-07 overlay ruling) ──

/// One ring entry from the webview (`TauriBackupSink.append`).
#[derive(serde::Deserialize)]
struct BackupEntryIn {
    path: String,
    content: String,
    /// Milliseconds since epoch, from the frontend's clock.
    at: u64,
}

/// Ring bounds — enforced HERE, next to the storage (the sink owns its
/// bounds per the `OverlayPersistence` contract). Working defaults from the
/// 2026-08-07 ruling; a Settings surface can adjust later.
const RING_MAX_ENTRIES: usize = 25;
const RING_MAX_BYTES: u64 = 10 * 1024 * 1024;

/// A filesystem-safe, deterministic key for one project's ring directory.
/// The full sanitized path (not a hash): stable forever, debuggable by eye.
fn project_ring_key(root: &str) -> String {
    root.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Append crash-protection snapshots to the project's backup ring, then
/// prune oldest-first until the bounds hold. Filenames are
/// `{at:013}_{seq:02}_{sanitized-rel}.txt` — zero-padded millis make
/// lexicographic order chronological, so pruning is a sort + truncate.
#[tauri::command]
async fn append_backups(
    app: tauri::AppHandle,
    root: String,
    entries: Vec<BackupEntryIn>,
) -> Result<(), ShellError> {
    use tauri::Manager;

    let base = app
        .path()
        .app_data_dir()
        .map_err(|e| ShellError::Io {
            path: "app-data dir".to_owned(),
            source: std::io::Error::other(e),
        })?
        .join("backups")
        .join(project_ring_key(&root));
    write_backups(&base, &root, &entries)
}

/// Put `entries` into the ring at `base`, and delete the oldest files until the
/// ring is within its bounds.
fn write_backups(base: &Path, root: &str, entries: &[BackupEntryIn]) -> Result<(), ShellError> {
    std::fs::create_dir_all(base).map_err(|e| io_err(base, e))?;

    for (i, entry) in entries.iter().enumerate() {
        // Guard the rel path exactly like the project commands do; a ring
        // write must never become a path-escape vector either.
        resolve(root, &entry.path)?;
        let name = format!(
            "{:013}_{:02}_{}.txt",
            entry.at,
            i,
            project_ring_key(&entry.path)
        );
        let file = base.join(name);
        // A backup that is cut off in the middle is no use after a crash (#2956).
        atomic_write(&file, entry.content.as_bytes()).map_err(|e| io_err(&file, e))?;
    }

    // Prune: oldest first (lexicographic == chronological by construction).
    // A temp file isn't a backup yet: another window may be writing it.
    let now = std::time::SystemTime::now();
    let mut files: Vec<(PathBuf, u64)> = std::fs::read_dir(base)
        .map_err(|e| io_err(base, e))?
        .filter_map(std::result::Result::ok)
        .filter(|e| {
            if is_leftover(e, now) {
                let _ = std::fs::remove_file(e.path());
            }
            temp_file_time(&e.file_name()).is_none()
        })
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            meta.is_file().then(|| (e.path(), meta.len()))
        })
        .collect();
    files.sort();
    let mut total: u64 = files.iter().map(|(_, len)| len).sum();
    let mut count = files.len();
    for (path, len) in &files {
        if count <= RING_MAX_ENTRIES && total <= RING_MAX_BYTES {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            count -= 1;
            total -= len;
        }
    }
    Ok(())
}

/// Export a compiled story to a user-chosen file (D3 slice 1, #2391): a
/// native save-file dialog defaulting to `default_name`, then a direct
/// `fs::write` of the already-compiled bytes. Returns the chosen path, or
/// `None` if the user cancelled.
///
/// ⚠ This command (like every command here) MUST be `async` — see
/// `pick_project_folder` below for why a blocking dialog call on a sync
/// command deadlocks the main thread.
///
/// ⚠ The picked path is deliberately NOT passed through `resolve()`. That
/// guard exists to keep webview-supplied *project-relative* keys from
/// escaping the trusted project root; here there is no root to stay inside
/// of — the user just chose an arbitrary destination via the native dialog,
/// which is exactly the point of an export. Routing this through `resolve()`
/// would incorrectly reject every destination outside the open project,
/// i.e. every normal use of this command.
#[tauri::command]
async fn save_bytes_dialog(
    app: tauri::AppHandle,
    default_name: String,
    bytes: Vec<u8>,
) -> Result<Option<String>, ShellError> {
    let Some(picked) = app
        .dialog()
        .file()
        .set_file_name(&default_name)
        .blocking_save_file()
    else {
        return Ok(None); // user cancelled
    };
    let path = picked.into_path().map_err(|e| ShellError::Io {
        path: default_name,
        source: std::io::Error::other(e),
    })?;
    std::fs::write(&path, &bytes).map_err(|e| io_err(&path, e))?;
    Ok(Some(path.display().to_string()))
}

// ── OTA bundle serving (docs/desktop-ota-spec.md Stage 2) ──────────────
//
// In production the webview is pointed at `brink://localhost` rather than
// Tauri's built-in app URL, and this protocol answers every request. The
// handler resolves against the ACTIVE bundle under `app_data_dir()` and
// falls back to the embedded asset whenever that misses — no active bundle,
// a file the bundle does not carry, or anything `bundles::resolve_asset`
// refuses. The embedded copy is therefore a real floor: with no bundle
// installed this protocol serves byte-for-byte what `frontendDist` already
// served.
//
// ⚠ The custom scheme changes the webview's ORIGIN (`brink://localhost`
// instead of `tauri://localhost`; `http://brink.localhost` on Windows), so
// the studio's `localStorage` — layout, settings, breakpoints, open tabs and
// the story save stores — does not carry across from a pre-OTA install. That
// one-time loss was RULED acceptable on 2026-09-14 rather than paid for with
// a two-release migration, on the grounds that the install base is the
// maintainer's own. It is not a free choice for a wider install base: see
// `docs/decision-log.md` for the two alternatives that were priced.
//
// Dev is untouched. `tauri::is_dev()` keeps the window on `devUrl`, so the
// vite server, HMR and the dev origin all behave exactly as before.

/// The URI scheme the production webview is pointed at.
const BUNDLE_SCHEME: &str = "brink";

/// What this launch resolved to — computed once in `setup`, before the
/// window exists, and read by the protocol handler on every request.
struct BundleRuntime {
    /// `<app_data>/bundles`.
    root: PathBuf,
    /// What is being served right now.
    ///
    /// Behind a lock because Stage 4 swaps it mid-session: a bundle is web
    /// assets, so activating one is a pointer change plus a reload rather
    /// than a process restart. Stage 2 captured this once in `setup`, which
    /// made a reload inert — the webview re-requested assets and got the
    /// same directory back.
    ///
    /// `RwLock` rather than `Mutex` because `serve_bundle_asset` reads it on
    /// every single asset request and activation is rare.
    active: std::sync::RwLock<ActiveBundle>,
}

/// The served bundle and what the frontend should be told about it.
///
/// One struct under one lock rather than two independently-locked fields:
/// they must agree. A reader that saw a new `dir` with the previous launch's
/// `info` would report a rollback that already happened, or miss one that
/// just did.
struct ActiveBundle {
    /// The active bundle's directory; `None` serves the embedded floor.
    dir: Option<PathBuf>,
    /// Reported to the frontend by `bundle_ready`, for this launch *or* for
    /// the most recent activation — whichever happened last.
    info: BundleLaunchInfo,
}

/// Read the active bundle under the lock, recovering from a poisoned one.
///
/// A panic elsewhere must not take the asset server down with it: the worst
/// a stale-but-consistent `ActiveBundle` can do is serve the previous
/// bundle, while refusing to read would serve nothing at all.
fn with_active<T>(runtime: &BundleRuntime, read: impl FnOnce(&ActiveBundle) -> T) -> T {
    let guard = runtime
        .active
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    read(&guard)
}

/// What the frontend learns when it confirms it booted.
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct BundleLaunchInfo {
    /// Active bundle version; `None` means the embedded floor.
    version: Option<String>,
    /// Set when the previous launch's bundle failed to boot and was removed.
    /// The author is told — a silent rollback leaves them on older code with
    /// no idea why.
    rolled_back_from: Option<String>,
}

impl From<&bundles::LaunchOutcome> for BundleLaunchInfo {
    fn from(outcome: &bundles::LaunchOutcome) -> Self {
        match outcome {
            bundles::LaunchOutcome::Embedded => Self {
                version: None,
                rolled_back_from: None,
            },
            bundles::LaunchOutcome::Bundle(version) => Self {
                version: Some(version.clone()),
                rolled_back_from: None,
            },
            bundles::LaunchOutcome::RolledBack {
                failed,
                now_serving,
            } => Self {
                version: now_serving.clone(),
                rolled_back_from: Some(failed.clone()),
            },
        }
    }
}

/// Serve one request from the active bundle, falling back to the embedded
/// asset.
///
/// Never fails loudly: an unresolvable request is a 404, because a bundle
/// that is missing one file must still boot from the floor rather than take
/// the app down.
fn serve_bundle_asset(app: &tauri::AppHandle, path: &str) -> tauri::http::Response<Vec<u8>> {
    use tauri::Manager;

    // Read per request, not once at startup: Stage 4 swaps this pointer
    // while the app is running.
    let from_bundle = app
        .try_state::<BundleRuntime>()
        .and_then(|runtime| with_active(&runtime, |active| active.dir.clone()))
        .and_then(|dir| bundles::resolve_asset(&dir, path))
        .and_then(|file| std::fs::read(&file).ok().map(|bytes| (file, bytes)));

    let cache = cache_control_for(path);

    if let Some((file, bytes)) = from_bundle {
        // Tauri's own inference (content sniff, then URI), not a
        // hand-maintained extension table that would drift from what vite
        // actually emits.
        let mime = tauri::utils::mime_type::MimeType::parse(&bytes, &file.to_string_lossy());
        return tauri::http::Response::builder()
            .header(tauri::http::header::CONTENT_TYPE, mime)
            .header(tauri::http::header::CACHE_CONTROL, cache)
            .body(bytes)
            .unwrap_or_else(|_| empty_response(tauri::http::StatusCode::INTERNAL_SERVER_ERROR));
    }

    match app.asset_resolver().get(path.to_owned()) {
        Some(asset) => tauri::http::Response::builder()
            .header(tauri::http::header::CONTENT_TYPE, asset.mime_type)
            .header(tauri::http::header::CACHE_CONTROL, cache)
            .body(asset.bytes)
            .unwrap_or_else(|_| empty_response(tauri::http::StatusCode::INTERNAL_SERVER_ERROR)),
        None => empty_response(tauri::http::StatusCode::NOT_FOUND),
    }
}

/// What to tell the webview about caching this path.
///
/// **`index.html` is the only unhashed URL a bundle serves.** Vite
/// content-hashes every script, chunk, worker and asset, so those cannot go
/// stale — a new bundle simply asks for different filenames. The entry
/// document keeps one fixed URL across every version, so a cached copy would
/// keep pointing at the *previous* bundle's hashed entry and an activation
/// would silently do nothing.
///
/// That is why this matters more in Stage 4 than it did in Stage 2: a
/// process restart tends to re-request the entry document anyway, but an
/// in-session reload is exactly the case a webview cache would satisfy
/// locally.
///
/// Everything else is marked immutable rather than merely cacheable, which
/// is safe for the same reason: the filename changes when the bytes do.
fn cache_control_for(request_path: &str) -> &'static str {
    let trimmed = request_path.trim_start_matches('/');
    // Case-insensitively, because macOS and Windows filesystems are: an
    // `INDEX.HTML` served as cacheable would be the same silent-no-op bug
    // this function exists to prevent, on exactly the platforms that ship.
    let is_html = std::path::Path::new(trimmed)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("html"));
    let is_entry_document = trimmed.is_empty() || is_html;
    if is_entry_document {
        "no-store"
    } else {
        "public, max-age=31536000, immutable"
    }
}

/// A body-less response — the one shape `tauri::http::Response::builder()` cannot
/// fail to produce, so it is safe as the `unwrap_or_else` arm above.
fn empty_response(status: tauri::http::StatusCode) -> tauri::http::Response<Vec<u8>> {
    let mut response = tauri::http::Response::new(Vec::new());
    *response.status_mut() = status;
    response
}

/// Milliseconds since the Unix epoch, or 0 if the clock is before it.
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// The frontend booted: clear the rollback sentinel and report what this
/// launch is actually running.
///
/// Clearing the sentinel is the ONLY thing that distinguishes a bundle that
/// works from one that wedges the webview, so this must be called from a
/// point that proves the shell is up — not from module load.
#[tauri::command]
#[expect(
    clippy::needless_pass_by_value,
    reason = "Tauri implements `CommandArg` for `AppHandle` only by value — the \
              by-value parameter is the command ABI, not an avoidable move."
)]
fn bundle_ready(app: tauri::AppHandle) -> BundleLaunchInfo {
    use tauri::Manager;

    let Some(runtime) = app.try_state::<BundleRuntime>() else {
        return BundleLaunchInfo {
            version: None,
            rolled_back_from: None,
        };
    };
    let _ = bundles::mark_ready(&runtime.root);
    // The ACTIVE bundle, which after an in-session activation is not the one
    // this process launched with. Reporting the launch outcome here would
    // re-announce a rollback that already happened, every time a reloaded
    // bundle confirmed itself.
    with_active(&runtime, |active| active.info.clone())
}

/// What the store holds: the active bundle and the history behind it.
///
/// Most recent first, so a picker renders it in order without re-sorting.
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct BundleInventory {
    /// The active bundle; `None` means the embedded floor.
    active: Option<String>,
    /// Previously-active bundles still on disk, most recent first.
    history: Vec<String>,
    /// This install's update policy, so a picker can show which version is
    /// pinned without a second round trip.
    policy: UpdatePolicy,
}

/// List what the store holds.
#[tauri::command]
#[expect(
    clippy::needless_pass_by_value,
    reason = "Tauri implements `CommandArg` for `AppHandle` only by value — the \
              by-value parameter is the command ABI, not an avoidable move."
)]
fn bundle_list(app: tauri::AppHandle) -> Result<BundleInventory, String> {
    use tauri::Manager;

    let runtime = app
        .try_state::<BundleRuntime>()
        .ok_or("the bundle store is not initialised")?;
    let state = bundles::read_state(&runtime.root);
    let policy = settings_path(&app)
        .ok()
        .map_or_default(|path| load_settings(&path).unwrap_or_default())
        .update_policy;

    Ok(BundleInventory {
        active: state.version,
        history: state.history,
        policy,
    })
}

/// Check text with the platform's own spell checker.
///
/// Shaped to feed the editor's existing `ProseChecker` seam
/// (`packages/ink-editor/src/prose.ts`) rather than a new one, so choosing
/// between this and Harper is a frontend decision that ships over OTA. See
/// `spellcheck`'s module note for why `Unavailable` is an answer and not an
/// error.
#[tauri::command]
#[expect(
    clippy::needless_pass_by_value,
    reason = "Tauri deserialises command arguments from the IPC payload and hands them \
              over owned — the by-value parameters are the command ABI, not an \
              avoidable move."
)]
fn spellcheck_text(
    text: String,
    language: Option<String>,
    dictionary: Vec<String>,
) -> spellcheck::SpellcheckOutcome {
    spellcheck::check(&text, language.as_deref(), &dictionary)
}

/// Step back to the previous web bundle, from the native menu.
///
/// ⚠ **The whole point is that this works when the frontend does not.** It
/// touches no IPC command and asks the webview for nothing: it moves the
/// store's pointer, swaps what the asset protocol serves, and NAVIGATES the
/// window rather than telling the page to reload itself. A `location.reload()`
/// needs live JS, and live JS is exactly what an author reaching for this
/// does not have.
///
/// Consequently it also does NOT wait for a save. Every other path that
/// discards the document goes through `awaitSaveAllBeforeQuit` first, and
/// that is right when the editor is working — but this is the escape hatch,
/// and an unsaved buffer in a frontend that cannot render is not reachable
/// anyway. Losing it is the price of getting the author back to a working
/// editor; hanging on a save that can never complete is not a better trade.
///
/// Silent on failure by design: there is nowhere reliable to report to, and
/// the next launch recovers regardless — the sentinel `bundles::revert`
/// stamps means a bundle that still will not boot is rolled back anyway.
fn revert_bundle(app: &tauri::AppHandle) {
    use tauri::Manager as _;

    let Some(runtime) = app.try_state::<BundleRuntime>() else {
        return;
    };
    let Ok(restored) = bundles::revert(&runtime.root) else {
        return;
    };

    let dir = restored
        .as_deref()
        .and_then(|version| bundles::version_dir(&runtime.root, version));
    {
        let mut guard = runtime
            .active
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = ActiveBundle {
            dir,
            info: BundleLaunchInfo {
                version: restored,
                rolled_back_from: None,
            },
        };
    }

    // Dev serves from the vite server, not the store, so there is nothing to
    // step back to and re-navigating would only drop HMR state.
    if tauri::is_dev() {
        return;
    }
    if let Some(window) = app.get_webview_window("main") {
        if let Ok(url) = format!("{BUNDLE_SCHEME}://localhost/").parse() {
            let _ = window.navigate(url);
        }
    }
}

/// Serve the store's current pointer, without restarting the process.
///
/// The caller reloads the webview afterwards; that reload is what actually
/// swaps the running code. Split that way because the shell cannot know when
/// the frontend is ready to lose its in-memory state — saving first is the
/// frontend's business (`awaitSaveAllBeforeQuit`), exactly as it is before a
/// full relaunch.
///
/// ⚠ **Stamps the rollback sentinel before returning, and that ordering is
/// the safety property.** Stage 2's sentinel was per *process launch*:
/// stamped in `setup`, cleared when the frontend confirmed. A mid-session
/// swap under that scheme is unwitnessed — a bundle that wedges the webview
/// after activation would never be rolled back, which is the one thing the
/// sentinel exists to prevent. Stamping here makes the handshake
/// per-activation instead.
#[tauri::command]
#[expect(
    clippy::needless_pass_by_value,
    reason = "Tauri implements `CommandArg` for `AppHandle` only by value — the \
              by-value parameter is the command ABI, not an avoidable move."
)]
fn bundle_activate(app: tauri::AppHandle) -> Result<BundleLaunchInfo, String> {
    use tauri::Manager;

    let runtime = app
        .try_state::<BundleRuntime>()
        .ok_or("the bundle store is not initialised")?;

    // Takes no version: it activates whatever the STORE points at, so a
    // caller cannot name a directory to serve. Choosing a different version
    // is a separate operation that moves the pointer first.
    let version = bundles::begin_activation(&runtime.root)
        .map_err(|e| format!("could not stamp the rollback sentinel: {e}"))?;

    let dir = version
        .as_deref()
        .and_then(|version| bundles::version_dir(&runtime.root, version));
    let info = BundleLaunchInfo {
        version,
        // An activation the author asked for is not a rollback. A rollback
        // is something the shell did TO them, and is reported by the launch
        // that discovers it.
        rolled_back_from: None,
    };

    let mut guard = runtime
        .active
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *guard = ActiveBundle {
        dir,
        info: info.clone(),
    };
    drop(guard);

    Ok(info)
}

// ── OTA bundle updates (docs/desktop-ota-spec.md Stage 2; split in Stage 4) ──
//
// Two commands, and WHERE the seam falls is the whole design.
//
// `bundle_update_check` fetches the manifest and judges it. `bundle_update_apply`
// acts on a yes. Stage 4 ruled that a bundle asks before installing, matching
// the full-app channel's "nothing installs without consent" (2026-08-22) — two
// channels cannot differ on something the author can feel.
//
// What is NOT split is the safety-ordered part. Download, verify, unpack into
// `staging/` and promote all stay inside ONE command, because the ordering
// between them is a safety property (verify before extract, promote only a
// verified staging) and splitting *that* across IPC calls would put the
// ordering in the webview's hands — precisely where an OTA'd bundle's own JS
// lives. That is Stage 2's reasoning and it is untouched; only the consent
// step moved out from under it.
//
// ⚠ `bundle_update_apply` TAKES NO ARGUMENTS, and that is not an oversight —
// it is what keeps the split safe. It re-fetches and re-judges the manifest
// itself rather than accepting a url, hash, signature or version from the
// caller, so a frontend that has been compromised (or is simply an older
// bundle than the one being offered) can ask for "the update" and never for a
// *particular* payload. The version `check` hands back is display text for a
// toast, not an instruction this command obeys. Re-judging also closes the
// window between the two calls: a manifest that moved, or a bundle installed
// by another window in the meantime, is caught rather than acted on stale.

/// Where the bundle index is served, beside the full-app `latest.json`.
///
/// ONE url for every channel and every version. The channel is a field on
/// each entry rather than a separate file, so switching channels needs no
/// second endpoint and a pinned version resolves from the same fetch that
/// answers "is there anything newer".
const BUNDLE_INDEX_URL: &str =
    "https://github.com/Syynth/brink/releases/download/desktop-latest/bundle-index.json";

/// The outcome of an update attempt, as the frontend renders it.
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
enum BundleUpdateOutcome {
    /// Nothing newer on offer.
    UpToDate,
    /// Installed; takes effect on the next launch (never a hot swap — the
    /// running webview already holds the old JS and instantiated wasm).
    Installed { version: String },
    /// Refused for a reason the author can act on, `minShellVersion` above
    /// all.
    Refused { reason: String },
    /// Something went wrong. Distinct from `Refused`: a refusal is the
    /// system working.
    Failed { reason: String },
}

/// What a check found.
///
/// Deliberately a separate type from [`BundleUpdateOutcome`] rather than a
/// shared enum with an extra variant: a check that finds something has *not*
/// installed it, and `Available` is an offer awaiting an answer. Sharing one
/// type would make it possible to write a frontend that reports "installed"
/// from a check, which is exactly the confusion the consent split exists to
/// remove.
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
enum BundleUpdateCheck {
    /// Nothing newer on offer.
    UpToDate,
    /// There is an update, and nothing has been downloaded yet.
    Available { version: String },
    /// Refused for a reason the author can act on, `minShellVersion` above
    /// all.
    Refused { reason: String },
    /// Something went wrong. Distinct from `Refused`: a refusal is the
    /// system working.
    Failed { reason: String },
}

/// Install rustls' process-wide crypto provider if nothing has yet.
///
/// ⚠ Copied from `tauri-plugin-updater`'s own lazy install, and necessary
/// for the same reason it exists there: with `rustls-no-provider`, reqwest
/// has no crypto until something installs one, and the provider is
/// PROCESS-global. The plugin only installs it when its own check runs, so a
/// bundle check that happens first — a launch check, say — would otherwise
/// fail on every TLS handshake. `install_default` returns `Err` when one is
/// already set, which is the ordinary case and not a problem.
fn install_crypto_provider() {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
}

/// Fetch `url` with a bounded read.
///
/// `reqwest` is already in this crate's graph via `tauri-plugin-updater`.
/// The cap is not a nicety: without it a hostile or broken server can stream
/// forever into memory, and this runs unattended on a launch check.
///
/// `None` when the server says there is no such file (404). The caller
/// decides what that means.
async fn fetch_bounded(url: &str, max_bytes: usize) -> Result<Option<Vec<u8>>, String> {
    install_crypto_provider();
    let response = reqwest::get(url)
        .await
        .map_err(|e| format!("fetch failed: {e}"))?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(format!("server returned {}", response.status()));
    }
    if let Some(len) = response.content_length() {
        if usize::try_from(len).is_ok_and(|len| len > max_bytes) {
            return Err(format!("payload is larger than the {max_bytes}-byte cap"));
        }
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|e| format!("download failed: {e}"))?;
    if bytes.len() > max_bytes {
        return Err(format!("payload is larger than the {max_bytes}-byte cap"));
    }
    Ok(Some(bytes.to_vec()))
}

/// 4 MiB — a manifest is a few hundred bytes; anything near this is wrong.
const MAX_MANIFEST_BYTES: usize = 4 * 1024 * 1024;

/// 128 MiB. The real bundle is ~10 MiB compressed (the spec's measured
/// figure), so this is an order of magnitude of headroom rather than a tight
/// fit — it exists to bound a hostile stream, not to police size.
const MAX_ARCHIVE_BYTES: usize = 128 * 1024 * 1024;

/// Fetch and parse the published index.
///
/// One function rather than three inlined copies, because every caller must
/// apply the same fetch cap and the same per-entry leniency — a second
/// hand-rolled fetch is how one of them ends up without the cap.
///
/// The file first appears when the first web bundle is published, so a
/// missing one is an empty index, not an error (#3686).
async fn fetch_index(url: &str) -> Result<bundle_update::BundleIndex, String> {
    let Some(bytes) = fetch_bounded(url, MAX_MANIFEST_BYTES).await? else {
        return Ok(bundle_update::BundleIndex::default());
    };
    let text = String::from_utf8(bytes).map_err(|_| "the bundle index is not UTF-8".to_owned())?;
    bundle_update::parse_index(&text).map_err(|e| e.to_string())
}

/// The manifest, fetched and judged against this shell and what is installed.
///
/// The single place the decision is made, so `check` and `apply` cannot drift
/// into disagreeing about what is on offer — which would show up as an offer
/// the author accepts and the shell then refuses.
enum Resolution {
    UpToDate,
    Refused(String),
    Install(bundle_update::BundleManifest),
}

/// Fetch the manifest and judge it. Shared by both commands; see the ⚠ note
/// at the top of this section for why `apply` runs this again rather than
/// trusting what `check` returned.
async fn resolve_update(app: &tauri::AppHandle) -> Result<Resolution, String> {
    use tauri::Manager as _;

    // Scoped so the `State` guard is not held across an await point.
    let root = {
        let runtime = app
            .try_state::<BundleRuntime>()
            .ok_or("the bundle store is not initialised")?;
        runtime.root.clone()
    };
    let installed = bundles::read_state(&root).version;

    let policy = settings_path(app)
        .ok()
        .map_or_default(|path| load_settings(&path).unwrap_or_default())
        .update_policy;

    let index = fetch_index(BUNDLE_INDEX_URL).await?;

    // The policy decides both WHAT to look for and whether ordering applies.
    let (target, intent) = match &policy {
        UpdatePolicy::Auto { channel } | UpdatePolicy::Manual { channel } => (
            bundle_update::Target::Latest(channel.into()),
            bundle_update::Intent::Update,
        ),
        UpdatePolicy::Pinned { version } => (
            bundle_update::Target::Version(version.as_str()),
            bundle_update::Intent::Switch,
        ),
    };

    let Some(manifest) = bundle_update::resolve(&index, target) else {
        return Ok(match &policy {
            // A pin naming something the index no longer lists is a thing
            // the author can act on (unpin), not a broken channel.
            UpdatePolicy::Pinned { version } => Resolution::Refused(format!(
                "pinned to {version}, which is no longer published. Switch to Stable or \
                 Beta to receive updates."
            )),
            // A channel with no entries at all is simply nothing to install.
            UpdatePolicy::Auto { .. } | UpdatePolicy::Manual { .. } => Resolution::UpToDate,
        });
    };

    let shell_version = app.package_info().version.to_string();
    Ok(
        match bundle_update::decide(manifest, &shell_version, installed.as_deref(), intent) {
            bundle_update::UpdateDecision::UpToDate => Resolution::UpToDate,
            bundle_update::UpdateDecision::Refuse(reason) => Resolution::Refused(reason),
            bundle_update::UpdateDecision::Install => Resolution::Install(manifest.clone()),
        },
    )
}

impl From<&UpdateChannel> for bundle_update::Channel {
    fn from(channel: &UpdateChannel) -> Self {
        match channel {
            UpdateChannel::Stable => Self::Stable,
            UpdateChannel::Beta => Self::Beta,
        }
    }
}

/// Check for a web-bundle update. Downloads and installs NOTHING.
///
/// Returns rather than throws for every *expected* outcome, so the frontend
/// renders one shape. See [`BundleUpdateCheck`].
#[tauri::command]
async fn bundle_update_check(app: tauri::AppHandle) -> BundleUpdateCheck {
    match resolve_update(&app).await {
        Ok(Resolution::UpToDate) => BundleUpdateCheck::UpToDate,
        Ok(Resolution::Refused(reason)) => BundleUpdateCheck::Refused { reason },
        Ok(Resolution::Install(manifest)) => BundleUpdateCheck::Available {
            version: manifest.version,
        },
        Err(reason) => BundleUpdateCheck::Failed { reason },
    }
}

/// One row of the version picker.
///
/// Everything an author needs to choose between versions, and nothing that
/// would let them choose a broken one silently: `blocked` carries the same
/// refusal `bundle_update_apply` would give, computed by the same
/// [`bundle_update::decide`] call, so a row the picker offers is a row the
/// shell will actually install. A second predicate here would be free to
/// drift from the gate that matters.
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct BundleOffer {
    version: String,
    channel: bundle_update::Channel,
    min_shell_version: String,
    pub_date: Option<String>,
    /// Currently serving. At most one row carries this.
    active: bool,
    /// Already unpacked in the store, so switching to it is cheap.
    ///
    /// Reported rather than acted on: switching still runs the full
    /// download-verify-unpack path, which re-checks the signature. Trusting
    /// bytes already on disk would make the store, rather than the
    /// publisher's key, the thing that decides what runs.
    downloaded: bool,
    /// Why this shell cannot run it, or `None` when it can.
    blocked: Option<String>,
}

/// Every published bundle this shell knows about, newest first.
///
/// Fetches the index; downloads nothing. Ordering is by semver descending
/// with unparseable versions last in index order — a picker must not depend
/// on how a publisher happened to append.
#[tauri::command]
async fn bundle_available(app: tauri::AppHandle) -> Result<Vec<BundleOffer>, String> {
    use tauri::Manager as _;

    // Scoped so the `State` guard is not held across the await below.
    let root = {
        let runtime = app
            .try_state::<BundleRuntime>()
            .ok_or("the bundle store is not initialised")?;
        runtime.root.clone()
    };
    let state = bundles::read_state(&root);
    let installed = state.version.clone();
    let on_disk: std::collections::BTreeSet<String> =
        state.version.into_iter().chain(state.history).collect();
    let shell_version = app.package_info().version.to_string();

    // Everything from here down is pure, and tested. What is left in the
    // command is the part that needs a live `AppHandle` and the network —
    // the R8 discipline: make the untestable part as small as it goes.
    Ok(offers_from_index(
        &fetch_index(BUNDLE_INDEX_URL).await?,
        &shell_version,
        installed.as_deref(),
        &on_disk,
    ))
}

/// Build the picker rows. Pure, so the ordering and gate rules are testable
/// without an app handle or a network.
fn offers_from_index(
    index: &bundle_update::BundleIndex,
    shell_version: &str,
    installed: Option<&str>,
    on_disk: &std::collections::BTreeSet<String>,
) -> Vec<BundleOffer> {
    let mut offers: Vec<(Option<semver::Version>, BundleOffer)> = index
        .entries
        .iter()
        .map(|entry| {
            let blocked = match bundle_update::decide(
                entry,
                shell_version,
                installed,
                bundle_update::Intent::Switch,
            ) {
                bundle_update::UpdateDecision::Refuse(reason) => Some(reason),
                bundle_update::UpdateDecision::Install
                | bundle_update::UpdateDecision::UpToDate => None,
            };
            (
                semver::Version::parse(&entry.version).ok(),
                BundleOffer {
                    version: entry.version.clone(),
                    channel: entry.channel,
                    min_shell_version: entry.min_shell_version.clone(),
                    pub_date: entry.pub_date.clone(),
                    active: installed == Some(entry.version.as_str()),
                    downloaded: on_disk.contains(&entry.version),
                    blocked,
                },
            )
        })
        .collect();

    // `sort_by` is stable, so entries that do not parse keep their index
    // order among themselves rather than landing wherever a comparison
    // happened to put them.
    offers.sort_by(|(a, _), (b, _)| match (a, b) {
        (Some(a), Some(b)) => b.cmp(a),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });

    offers.into_iter().map(|(_, offer)| offer).collect()
}

/// Install the available web-bundle update, if there still is one.
///
/// Takes no arguments by design — see the ⚠ note at the top of this section.
#[tauri::command]
async fn bundle_update_apply(app: tauri::AppHandle) -> BundleUpdateOutcome {
    match bundle_update_run(&app).await {
        Ok(outcome) => outcome,
        Err(reason) => BundleUpdateOutcome::Failed { reason },
    }
}

/// The body of [`bundle_update_apply`], with `?` available.
async fn bundle_update_run(app: &tauri::AppHandle) -> Result<BundleUpdateOutcome, String> {
    // Judged again rather than taken on trust, so the answer reflects the
    // moment of installing rather than the moment of offering.
    let manifest = match resolve_update(app).await? {
        Resolution::UpToDate => return Ok(BundleUpdateOutcome::UpToDate),
        Resolution::Refused(reason) => return Ok(BundleUpdateOutcome::Refused { reason }),
        Resolution::Install(manifest) => manifest,
    };

    // Scoped for the same reason as in `resolve_update`.
    let root = {
        use tauri::Manager as _;
        let runtime = app
            .try_state::<BundleRuntime>()
            .ok_or("the bundle store is not initialised")?;
        runtime.root.clone()
    };

    // The public key the full-app updater already uses — one keypair across
    // both channels (RULED 2026-09-14), read from the same config field
    // rather than duplicated.
    let pubkey = app
        .config()
        .plugins
        .0
        .get("updater")
        .and_then(|updater| updater.get("pubkey"))
        .and_then(serde_json::Value::as_str)
        .ok_or("tauri.conf.json declares no updater pubkey to verify against")?
        .to_owned();

    let archive = fetch_bounded(&manifest.url, MAX_ARCHIVE_BYTES)
        .await?
        .ok_or("server returned 404 Not Found")?;

    // A leftover staging directory from an interrupted attempt would be
    // unpacked INTO, mixing two bundles. Clear it first.
    let staging = bundles::staging_dir(&root);
    let _ = std::fs::remove_dir_all(&staging);

    bundle_update::verify_and_unpack(&archive, &manifest, &pubkey, &staging)
        .map_err(|e| e.to_string())?;
    // The pin is read here, not inside the store: `bundles` stays a pure
    // function of a root path, and the pin lives in the app's settings.
    let pinned = settings_path(app)
        .ok()
        .map_or_default(|path| load_settings(&path).unwrap_or_default());
    bundles::promote(
        &root,
        &manifest.version,
        now_ms(),
        pinned.update_policy.pinned_version(),
    )
    .map_err(|e| e.to_string())?;

    Ok(BundleUpdateOutcome::Installed {
        version: manifest.version,
    })
}

// ── File associations (docs/desktop-shell-spec.md D3; #2393) ───────────
//
// `bundle.fileAssociations` (tauri.conf.json) registers `.ink`/`.brink`
// with the OS — this ONLY bites in the bundled `.app`; a dev run
// (`pnpm tauri dev`) never gets a file-open launch, so this whole path is
// simply unreached there. On macOS, double-clicking (or dragging onto the
// Dock icon) an associated file delivers `RunEvent::Opened` — at COLD
// launch that fires before the webview has loaded `main.tsx` and attached
// its listener, so events would otherwise be silently dropped (Tauri's JS
// event bus has no built-in replay). `PendingOpens` bridges that gap: it
// buffers paths until the frontend's one-time `take_pending_opens` pull at
// boot, after which it switches to live `shell:file-open` emits for any
// later opens delivered to the already-running app (Dock re-open, a second
// double-click) — never both for the same path, and never unbounded, since
// nothing is pushed once the buffer has been taken.
struct PendingOpens(std::sync::Mutex<Option<Vec<String>>>);

/// Drain paths buffered before the frontend was ready to receive them, and
/// flip the state to "ready" (`None`) so any *subsequent* `Opened` event
/// goes out as a live `shell:file-open` emit instead of piling up here.
/// Called exactly once by `src/main.tsx` at startup; safe to call again
/// (returns empty) but nothing else in the app does.
#[tauri::command]
#[expect(
    clippy::needless_pass_by_value,
    reason = "Tauri implements `CommandArg` only for `State<'_, T>` taken by value \
              (tauri::state), so a command cannot declare `&State` — the by-value \
              parameter is the command ABI, not an avoidable move."
)]
fn take_pending_opens(state: tauri::State<'_, PendingOpens>) -> Vec<String> {
    state
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
        .unwrap_or_default()
}

// ⚠ CI BLIND SPOT (#2428). Everything behind this cfg — `opened_url_to_path`,
// `handle_opened`, the `RunEvent::Opened` arm in `run()`, and the three tests
// at the bottom of this file that cover them — is compiled by NO CI lane:
// `.github/workflows/desktop-smoke.yml` runs `ubuntu-latest` only, so
// `cargo check`/`clippy`/`test` there all take the `#[cfg]`-out path. This is
// the file-association surface D3 keeps growing, and it is reviewed by eye
// until a macOS runner is ruled in — a cost question that is NOT settled
// here (docs/desktop-shell-spec.md, "CI coverage blind spots").
//
// The first mobile target additionally owes an `#[expect]` OUTSIDE this
// block: `tauri-macros`' `mobile_entry_point` expansion (2.6.3,
// src/mobile.rs) calls `stop_unwind(run)` in statement position, discarding
// `run()`'s `tauri::Result<()>` (`unused_must_use`, fatal under this lane's
// `-D warnings`), and its panic arm uses `eprintln!` — which #2415's deny
// set turns into `clippy::print_stderr`, since a proc macro's output carries
// call-site spans and so is not treated as an external-macro expansion (the
// same reason `run()` already carries an `#[expect(clippy::exit)]` for
// `generate_context!`). Its `std::process::abort()` is not caught by the
// current deny set. None of this is reachable today: nothing in this repo
// builds a mobile target.

/// Convert one `Opened` URL to an absolute filesystem path. `file://` is
/// the only scheme macOS delivers for a file association or Dock drop;
/// anything else (there shouldn't be anything else here) is dropped rather
/// than guessed at.
#[cfg(any(target_os = "macos", target_os = "ios", target_os = "android"))]
fn opened_url_to_path(url: &tauri::Url) -> Option<String> {
    url.to_file_path().ok().map(|p| p.display().to_string())
}

/// Route one `RunEvent::Opened` batch: buffer it if the frontend hasn't
/// taken over yet, otherwise emit it live. See the `PendingOpens` doc
/// comment for why exactly one of those two happens per path.
#[cfg(any(target_os = "macos", target_os = "ios", target_os = "android"))]
fn handle_opened(app: &tauri::AppHandle, urls: &[tauri::Url]) {
    use tauri::{Emitter, Manager};

    let paths: Vec<String> = urls.iter().filter_map(opened_url_to_path).collect();
    if paths.is_empty() {
        return;
    }
    let pending = app.state::<PendingOpens>();
    let mut guard = pending
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(buffered) = guard.as_mut() {
        buffered.extend(paths);
    } else {
        drop(guard);
        let _ = app.emit("shell:file-open", paths);
    }
}

// ── Recent projects (docs/desktop-shell-spec.md D2; #2394) ─────────────
//
// `recents.json` in app-data: a JSON array of project-root paths,
// most-recent-first, capped at `RECENTS_MAX`, deduplicated by exact path.
// Same app-data-dir precedent as `append_backups`. `push_recent` is called
// by the frontend after every successful project open; `prune_recent` is
// called lazily — only when the frontend actually tried to open a recent
// entry and the open failed (e.g. the folder was deleted or moved) — never
// by a proactive existence sweep, so a normal `read_recents` stays a single
// fast file read with no filesystem stat per entry.

/// Cap on the persisted recents list (#2394's "~10").
const RECENTS_MAX: usize = 10;

/// The menu-id prefix for an Open Recent entry. Shared by `build_menu`
/// (producer, `format!("{OPEN_RECENT_ID_PREFIX}{path}")`) and
/// `on_menu_event` (consumer, `id.strip_prefix(OPEN_RECENT_ID_PREFIX)`) so
/// the two can never drift out of sync — this crate's only cargo coverage
/// is the deliberately NON-required `.github/workflows/desktop-smoke.yml`
/// lane (`docs/desktop-shell-spec.md` "Workspace placement"), so a typo'd
/// duplicate literal at either site would still ship a silently inert menu
/// behind a fully green *required* gate. See `open_recent_id_round_trips_posix_and_windows_paths`
/// for the round-trip this prefix is expected to survive.
const OPEN_RECENT_ID_PREFIX: &str = "open-recent:";

/// The menu-id prefix for a View → panel toggle. Producer/consumer pair with
/// the same drift argument as `OPEN_RECENT_ID_PREFIX`.
const VIEW_PANEL_ID_PREFIX: &str = "view-panel:";

/// The editor view modes (decision log 2026-08-26, "The three editor views
/// are named Code, Single File, and Continuous"), as `(menu id, label)`.
///
/// Plain items rather than checkmarks: showing which one is current would
/// mean rebuilding the native menu every time the view changes, and the menu
/// is built in Rust before the webview exists. The Settings picker is where
/// the current view is shown.
const VIEW_MODES: &[(&str, &str)] = &[
    ("view-mode-code", "Code"),
    ("view-mode-single", "Single File"),
    ("view-mode-continuous", "Continuous"),
];

/// The tool windows the View menu can toggle, as `(command suffix, label)`.
///
/// This is a COPY of what `brink-studio` registers in `mount.tsx`: the
/// studio's public API (`StudioApi`) exposes no tool-window registry, so the
/// native menu cannot enumerate them, and a Tauri menu is built in Rust
/// before the webview exists. Drift is inert rather than broken — the
/// frontend turns each id into `view.toggle.<id>` and `dispatch` returns
/// false for a command that is not registered, so a stale entry is a no-op
/// and a new tool window is simply absent until it is added here.
const VIEW_PANELS: &[(&str, &str)] = &[
    ("binder", "Binder"),
    ("search", "Search"),
    ("program", "Program Explorer"),
    ("state", "State View"),
    ("problems", "Problems"),
    ("output", "Output"),
    ("todos", "TODOs"),
];

/// Where Help → Brink Documentation goes: the mdBook the `book.yml` workflow
/// deploys to GitHub Pages.
const HELP_DOCS_URL: &str = "https://syynth.github.io/brink/";

/// Where Help → Report an Issue… goes.
const HELP_ISSUES_URL: &str = "https://github.com/Syynth/brink/issues";

/// The app-data path for `recents.json`.
fn recents_path(app: &tauri::AppHandle) -> Result<PathBuf, ShellError> {
    use tauri::Manager;
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|e| ShellError::Io {
            path: "app-data dir".to_owned(),
            source: std::io::Error::other(e),
        })?
        .join("recents.json"))
}

/// Load the persisted list, most-recent-first. A missing file is a fresh
/// install, not an error. A corrupt file is non-critical cached state (not
/// compiled project data — nothing here is a silent drop of anything the
/// user authored) so it self-heals to an empty list rather than surfacing a
/// parse error that would otherwise block every future project open.
fn load_recents(path: &Path) -> Result<Vec<String>, ShellError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io_err(path, e)),
    };
    Ok(serde_json::from_str(&text).unwrap_or_default())
}

/// Persist the list. Atomic (temp + rename, like every project-file
/// write): a plain truncate-write here tore `recents.json` when two
/// mutations raced — see [`RecentsLock`] for the writer serialization and
/// the #3021-stack bug that found it.
fn save_recents(path: &Path, list: &[String]) -> Result<(), ShellError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| io_err(parent, e))?;
    }
    let json = serde_json::to_string_pretty(list).map_err(|e| ShellError::Io {
        path: path.display().to_string(),
        source: std::io::Error::other(e),
    })?;
    atomic_write(path, json.as_bytes()).map_err(|e| io_err(path, e))
}

/// Serializes every `recents.json` READ-MODIFY-WRITE (found live in the
/// #3021 stack): the conflict banner's "Switch to that project" runs
/// `openProject`'s fire-and-forget `push_recent` (the new toml anchor)
/// concurrently with the switch's `prune_recent` (the old story anchor) —
/// the first time two recents mutations ever overlapped. Un-serialized,
/// the two load/save pairs interleave: at best a lost update, and with
/// the old non-atomic `std::fs::write` a TORN file, which `load_recents`'s
/// deliberate corrupt-file self-heal then turns into an EMPTY recents
/// list. Atomic writes fix the tearing; this lock fixes the lost update
/// (push+prune of different paths commute, so serialized order doesn't
/// matter — it just has to be one at a time). Held across sync fs work
/// only, never an await.
struct RecentsLock(std::sync::Mutex<()>);

/// The one recents mutation path: load, transform, save — under the lock.
/// Menu rebuilds happen after, outside the lock, from the returned list.
fn mutate_recents(
    file: &Path,
    lock: &std::sync::Mutex<()>,
    transform: impl FnOnce(Vec<String>) -> Vec<String>,
) -> Result<Vec<String>, ShellError> {
    let _guard = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let list = transform(load_recents(file)?);
    save_recents(file, &list)?;
    Ok(list)
}

/// Recents policy, pure and unit-testable without an `AppHandle` (mirrors
/// `resolve` / `project_ring_key` above): move `path` to the front,
/// deduplicating any existing entry for the same path, then cap.
fn recents_after_push(mut existing: Vec<String>, path: String, cap: usize) -> Vec<String> {
    existing.retain(|p| p != &path);
    existing.insert(0, path);
    existing.truncate(cap);
    existing
}

/// Drop one path from the list. Only ever called on a failed open — the
/// lazy half of "lazy-prune missing paths".
fn recents_after_prune(mut existing: Vec<String>, path: &str) -> Vec<String> {
    existing.retain(|p| p != path);
    existing
}

/// Rebuild the whole native menu bar with a fresh Open Recent submenu and
/// install it in place of the current one.
///
/// **Decision: rebuild-on-change, not a dynamic submenu.** Tauri v2 (muda)
/// menus have no "insert/remove item from this live submenu, in place"
/// affordance that plays nicely with a scalar list rebuilt from disk on
/// every push/prune — the closest primitives (`append_items` /
/// `remove_item`) would need us to track item identity across calls
/// ourselves for zero benefit at this size (a handful of items). Rebuilding
/// the entire `Menu` from scratch on every recents change and calling
/// `app.set_menu` is simpler, always correct (the new menu is built from
/// the just-persisted list, so it can never drift from `recents.json`), and
/// unmeasurably cheap next to the fs write that already happened in the
/// same command. `on_menu_event` is registered once on the `App` in
/// `run()`, not per-`Menu`, so it keeps firing correctly across rebuilds.
fn rebuild_menu(app: &tauri::AppHandle, recents: &[String]) -> Result<(), ShellError> {
    let to_shell_err = |e: tauri::Error| ShellError::Io {
        path: "menu".to_owned(),
        source: std::io::Error::other(e),
    };
    let menu = build_menu(app, recents).map_err(to_shell_err)?;
    app.set_menu(menu).map_err(to_shell_err)?;
    Ok(())
}

#[tauri::command]
async fn read_recents(app: tauri::AppHandle) -> Result<Vec<String>, ShellError> {
    load_recents(&recents_path(&app)?)
}

#[tauri::command]
async fn push_recent(
    app: tauri::AppHandle,
    state: tauri::State<'_, RecentsLock>,
    path: String,
) -> Result<Vec<String>, ShellError> {
    let file = recents_path(&app)?;
    let list = mutate_recents(&file, &state.0, |l| {
        recents_after_push(l, path, RECENTS_MAX)
    })?;
    rebuild_menu(&app, &list)?;
    Ok(list)
}

#[tauri::command]
async fn prune_recent(
    app: tauri::AppHandle,
    state: tauri::State<'_, RecentsLock>,
    path: String,
) -> Result<Vec<String>, ShellError> {
    let file = recents_path(&app)?;
    let list = mutate_recents(&file, &state.0, |l| recents_after_prune(l, &path))?;
    rebuild_menu(&app, &list)?;
    Ok(list)
}

/// Whether a project ANCHOR still exists — a directory for a legacy
/// folder-door recent, a file for the two file doors (the file-anchored
/// open model, #3021). Used by the frontend to gate lazy recents pruning
/// (#2394 review finding): `openRecent`'s catch handler must only prune an
/// entry when the anchor itself is actually gone, not on every failure
/// `openProject` can raise (a transient `mountStudio` error, a permission
/// error, a file deleted mid-listing) — those must surface to the user,
/// not silently delete a valid project from `recents.json` and the native
/// Open Recent submenu.
#[tauri::command]
async fn project_anchor_exists(path: String) -> bool {
    Path::new(&path).exists()
}

/// Native folder picker. ⚠ This command (like every command here) MUST be
/// `async`: Tauri v2 runs **sync** commands on the **main thread**, and
/// `blocking_pick_folder` on the main thread deadlocks — the dialog needs
/// the main thread free to pump its own events. (Observed live: the first
/// D1 run hung inside the native dialog.) `async` commands run on the
/// runtime's worker pool, where blocking on the dialog is the documented
/// pattern; the plugin dispatches the actual `NSOpenPanel` to the main
/// thread itself.
#[tauri::command]
async fn pick_project_folder(app: tauri::AppHandle) -> Option<String> {
    app.dialog()
        .file()
        .blocking_pick_folder()
        .and_then(|p| p.into_path().ok())
        .map(|p| p.display().to_string())
}

// ── File-anchored project open (epic #3021, ruled 2026-08-23) ────────────
//
// "A project is anchored on a FILE, not a folder. Two doors, both files."
// (`docs/decision-log.md`.) The commands here are the shell half of that
// model: a native FILE picker for the two door kinds, the compiler's own
// walk-up discovery of a governing `brink.toml` (so the conflict banner can
// say how the config was found), and New Project creation
// (`main.ink` + `brink.toml` together — a new project is never born in the
// configless state #3010 diagnosed).

/// Native story-file picker for the Open… door: a `.ink` story (that file
/// becomes the entry point) or a `brink.toml` (its `[project] entry`
/// names it). Same `async`-for-dialog rule as `pick_project_folder` above.
/// The `toml` filter necessarily admits any `.toml`; the frontend rejects
/// a non-`brink.toml` pick with a real message rather than this command
/// guessing at intent.
#[tauri::command]
async fn pick_project_file(app: tauri::AppHandle) -> Option<String> {
    app.dialog()
        .file()
        .add_filter("Ink story or project config", &["ink", "toml"])
        .blocking_pick_file()
        .and_then(|p| p.into_path().ok())
        .map(|p| p.display().to_string())
}

/// The governing `brink.toml` for an explicitly opened story file, found by
/// the compiler's own bounded walk-up (`brink-project-config`,
/// `discover_from_entry_with_warnings` — #1425's git/depth bounds
/// included), plus everything the conflict banner renders: the config's
/// `[project] entry`, whether the opened file IS that entry (the one-click
/// switch is only offered then, per the ruling), and the directories the
/// walk stepped through (the banner's "How the config was found" trace).
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct DiscoveredProjectConfig {
    /// Absolute path of the governing `brink.toml`.
    config_path: String,
    /// Its `[project] entry` as written, if set.
    entry: Option<String>,
    /// Whether the opened file resolves to that entry (canonicalized
    /// comparison, so symlinked paths — e.g. macOS `/var` → `/private/var`
    /// — cannot produce a false "different file").
    opened_is_entry: bool,
    /// Directories the walk stepped through WITHOUT finding a config,
    /// starting at the opened file's own directory, in walk order. Empty
    /// when the config sits beside the opened file.
    walked: Vec<String>,
    /// Discovery + parse warnings, human-readable. A malformed governing
    /// config still reports `Some` — the file governs even when it cannot
    /// be parsed, and the banner should say so rather than silently
    /// pretending no config exists.
    warnings: Vec<String>,
}

/// [`discover_project_config`]'s pure-ish core, separated for unit tests
/// (the command wrapper only adds the `async` IPC shell).
fn discover_project_config_impl(path: &Path) -> Option<DiscoveredProjectConfig> {
    let (found, disc_warnings) = brink_project_config::discover_from_entry_with_warnings(path);
    let config_path = found?;
    let mut warnings: Vec<String> = disc_warnings.iter().map(ToString::to_string).collect();
    let mut entry: Option<String> = None;
    let mut opened_is_entry = false;
    match std::fs::read_to_string(&config_path) {
        Ok(text) => match brink_project_config::parse_str(&text) {
            Ok((config, parse_warnings)) => {
                warnings.extend(parse_warnings.iter().map(ToString::to_string));
                entry.clone_from(&config.entry);
                if let (Some(e), Some(dir)) = (&config.entry, config_path.parent()) {
                    opened_is_entry = same_file(&dir.join(e), path);
                }
            }
            Err(e) => warnings.push(format!("brink.toml: {e}")),
        },
        Err(e) => warnings.push(format!("{}: {e}", config_path.display())),
    }
    Some(DiscoveredProjectConfig {
        walked: walked_dirs(path, &config_path),
        config_path: config_path.display().to_string(),
        entry,
        opened_is_entry,
        warnings,
    })
}

/// Whether two paths name the same existing file, by canonicalized
/// comparison. `false` when either does not exist — a config entry naming
/// a missing file is by definition not the opened file.
fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// The directories `find_config`'s walk stepped through without finding a
/// config: every ancestor of `opened`'s directory strictly below the
/// config's own directory, in walk (bottom-up) order.
fn walked_dirs(opened: &Path, config_path: &Path) -> Vec<String> {
    let config_dir = config_path.parent();
    let mut out = Vec::new();
    let mut cur = opened.parent();
    while let Some(dir) = cur {
        if Some(dir) == config_dir {
            break;
        }
        out.push(dir.display().to_string());
        cur = dir.parent();
    }
    out
}

#[tauri::command]
async fn discover_project_config(path: String) -> Option<DiscoveredProjectConfig> {
    discover_project_config_impl(Path::new(&path))
}

/// `[project] name` from a `brink.toml`'s text (decision log 2026-10-09):
/// what the window title and the landing's recents call the project. `None`
/// when the text does not parse or sets no name — the caller falls back to
/// the folder, and a title is no place to report a broken config (the
/// studio's own Output and Problems already do).
fn config_project_name_impl(text: &str) -> Option<String> {
    let (config, _) = brink_project_config::parse_str(text).ok()?;
    config
        .name
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
}

/// Parsed here rather than in the webview because the config crate is the
/// one `brink.toml` parser; the frontend passes TEXT, not a path, so the
/// title can follow an unsaved edit to the file.
#[tauri::command]
async fn config_project_name(text: String) -> Option<String> {
    config_project_name_impl(&text)
}

/// The starter story New Project writes — small, but genuinely playable on
/// first Run (the "plays immediately" guarantee the dialog's "Will create"
/// panel shows; `docs/design/project-open-flow/NewProject.dc.html`).
const NEW_PROJECT_STORY: &str = "Welcome to your new story.

* [Begin] -> begin

=== begin ===
The story starts here.
-> END
";

/// The `brink.toml` New Project writes: the two lines whose absence caused
/// #3010.
fn new_project_config(entry: &str) -> String {
    format!("[project]\nentry = \"{entry}\"\n")
}

/// Validate a New Project entry-file name: a bare `.ink` filename, no path
/// separators, with a real stem. Pure, unit-tested; the command below is
/// the only production caller.
fn validate_new_project_entry(entry: &str) -> Result<(), ShellError> {
    let bad = |why: &str| ShellError::InvalidNewProject(format!("entry file {why}"));
    if entry.contains('/') || entry.contains('\\') {
        return Err(bad("must be a bare filename, not a path"));
    }
    let Some(stem) = entry.strip_suffix(".ink") else {
        return Err(bad("must end in .ink"));
    };
    if stem.is_empty() {
        return Err(bad("needs a name before .ink"));
    }
    if stem.starts_with('.') {
        return Err(bad("must not be a hidden file"));
    }
    Ok(())
}

/// Create a new project in an EXISTING directory `dir`: the starter story
/// at `entry` plus a `brink.toml` naming it. Refuses to touch a directory
/// that already has a `brink.toml` or the entry file — New Project creates,
/// it never overwrites (the "Will create" panel is a promise, not a hope).
/// Returns the absolute path of the created `brink.toml` (the anchor the
/// frontend opens, on the toml door).
#[tauri::command]
async fn create_project(dir: String, entry: String) -> Result<String, ShellError> {
    validate_new_project_entry(&entry)?;
    let dir_path = Path::new(&dir);
    if !dir_path.is_dir() {
        return Err(ShellError::InvalidNewProject(format!(
            "location is not a directory: {dir}"
        )));
    }
    let toml_path = dir_path.join("brink.toml");
    let entry_path = dir_path.join(&entry);
    if toml_path.exists() {
        return Err(ShellError::InvalidNewProject(format!(
            "{} already has a brink.toml",
            dir_path.display()
        )));
    }
    if entry_path.exists() {
        return Err(ShellError::InvalidNewProject(format!(
            "{} already exists",
            entry_path.display()
        )));
    }
    atomic_write(&entry_path, NEW_PROJECT_STORY.as_bytes()).map_err(|e| io_err(&entry_path, e))?;
    atomic_write(&toml_path, new_project_config(&entry).as_bytes())
        .map_err(|e| io_err(&toml_path, e))?;
    Ok(toml_path.display().to_string())
}

// ── App settings + launch state (#3016: reopen last project) ─────────────

/// User-facing app settings, persisted as `settings.json` in app-data
/// (same precedent as `recents.json`). One knob today; additive later.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct AppSettings {
    /// "Reopen last project on launch" (#3016). Default OFF — reopening
    /// is an opt-in, per the landing checkbox.
    reopen_last_project: bool,
    /// How this install takes updates (`docs/desktop-ota-spec.md` Stage 4).
    update_policy: UpdatePolicy,
}

/// Which stream of bundles an install follows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
enum UpdateChannel {
    #[default]
    Stable,
    Beta,
}

/// How this install takes updates.
///
/// **One enum rather than an `autoUpdate` flag beside a channel** (RULED
/// 2026-09-15). Two fields can express "pinned *and* auto-updating", which
/// must not exist, and making a state unrepresentable beats defending
/// against it everywhere it could be read.
///
/// `Pinned` being a *channel* rather than a flag on one has a second
/// consequence worth stating: "a pin suspends updates" stops being a rule
/// anybody implements. A pinned install has no manifest to consult, so a
/// check finds nothing by construction rather than by suppression.
///
/// ⚠ **`Pinned` stops the full-app updater too, and that is what makes
/// pinning safe.** `minShellVersion` protects a new bundle from an old
/// shell; nothing protects an old pinned bundle from a *new* shell that has
/// since renamed or removed a command it calls. Rather than invent a
/// `maxShellVersion` — or misuse `commandsFingerprint`, which moves on
/// backward-compatible additions and would refuse pins that are perfectly
/// fine — `Pinned` freezes both channels. The shell cannot move out from
/// under a pinned bundle because the shell does not move.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", tag = "mode")]
enum UpdatePolicy {
    /// Check and offer without being asked.
    Auto { channel: UpdateChannel },
    /// Check only when the author asks.
    Manual { channel: UpdateChannel },
    /// Serve exactly this version; nothing moves, in either channel.
    Pinned { version: String },
}

impl Default for UpdatePolicy {
    fn default() -> Self {
        Self::Auto {
            channel: UpdateChannel::Stable,
        }
    }
}

impl UpdatePolicy {
    /// The version this install has pinned, if any.
    ///
    /// The store's retention policy needs this so a pin is never pruned —
    /// see `bundles::prune_history`. Read through a method rather than
    /// matched at each call site so a future variant cannot silently start
    /// reading as "not pinned".
    fn pinned_version(&self) -> Option<&str> {
        match self {
            Self::Pinned { version } => Some(version.as_str()),
            Self::Auto { .. } | Self::Manual { .. } => None,
        }
    }
}

/// The app-data path for `settings.json`.
fn settings_path(app: &tauri::AppHandle) -> Result<PathBuf, ShellError> {
    use tauri::Manager;
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|e| ShellError::Io {
            path: "app-data dir".to_owned(),
            source: std::io::Error::other(e),
        })?
        .join("settings.json"))
}

/// Load settings. Missing file = fresh install = defaults; a corrupt file
/// is non-critical cached state and self-heals to defaults (the
/// `load_recents` rationale, verbatim).
fn load_settings(path: &Path) -> Result<AppSettings, ShellError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(AppSettings::default()),
        Err(e) => return Err(io_err(path, e)),
    };
    Ok(serde_json::from_str(&text).unwrap_or_default())
}

#[tauri::command]
async fn read_app_settings(app: tauri::AppHandle) -> Result<AppSettings, ShellError> {
    load_settings(&settings_path(&app)?)
}

#[tauri::command]
async fn write_app_settings(
    app: tauri::AppHandle,
    settings: AppSettings,
) -> Result<(), ShellError> {
    let path = settings_path(&app)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| io_err(parent, e))?;
    }
    let json = serde_json::to_string_pretty(&settings).map_err(|e| ShellError::Io {
        path: path.display().to_string(),
        source: std::io::Error::other(e),
    })?;
    std::fs::write(&path, json).map_err(|e| io_err(&path, e))
}

/// Whether the PREVIOUS session exited cleanly — the crash guard #3016's
/// open question asked for: auto-reopen must not walk the author straight
/// back into whatever killed the last session (a hang on load, a
/// pathological file), so it only fires after a clean exit.
///
/// Mechanism: `exit-state` in app-data holds `"running"` while a session
/// is up (written at setup) and `"clean"` once `RunEvent::Exit` lands
/// (which fires on every normal teardown — ⌘Q, red-button close, Dock
/// Quit — and never on a crash). At the NEXT boot, finding `"running"`
/// means the previous session died without reaching `Exit`.
struct PreviousExitClean(bool);

fn exit_state_path(app: &tauri::AppHandle) -> Result<PathBuf, ShellError> {
    use tauri::Manager;
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|e| ShellError::Io {
            path: "app-data dir".to_owned(),
            source: std::io::Error::other(e),
        })?
        .join("exit-state"))
}

/// Interpret a prior `exit-state` file's content: only a literal
/// `"running"` marks an unclean exit — `"clean"`, a missing file (fresh
/// install), or unrecognized content (a future value, a partial write)
/// all read as clean, so a corrupt marker can never permanently disable
/// auto-reopen. Pure, unit-tested.
fn previous_exit_was_clean(prior: Option<&str>) -> bool {
    prior.map(str::trim) != Some("running")
}

#[tauri::command]
async fn previous_exit_clean(state: tauri::State<'_, PreviousExitClean>) -> Result<bool, ()> {
    Ok(state.0)
}

/// The View submenu: editor font size, the tool-window toggles, and the
/// platform full-screen item. Split out of `build_menu` because it is the
/// one submenu that is BUILT rather than declared — the panel entries come
/// from a table, so it carries a loop and two vectors that would otherwise
/// break up that function's flat, readable menu-tree declaration.
fn build_view_menu(handle: &tauri::AppHandle) -> tauri::Result<tauri::menu::Submenu<tauri::Wry>> {
    use tauri::menu::{IsMenuItem, MenuItem, PredefinedMenuItem, Submenu};

    // View. The font-size items carry NO accelerators on purpose. The studio
    // owns ⌘+/⌘−/⌘0 in its own keymap and has to — the same build runs in a
    // browser, where there is no native menu — so an accelerator here would
    // be a second owner of those chords. Whether the platform swallows the
    // key before the webview sees it is platform-specific; rather than risk a
    // double-apply (one bump from the menu, one from the keymap) the menu is
    // the discoverable second door and the keyboard stays with the studio.
    let font_increase = MenuItem::with_id(
        handle,
        "view-font-increase",
        "Increase Editor Font Size",
        true,
        None::<&str>,
    )?;
    let font_decrease = MenuItem::with_id(
        handle,
        "view-font-decrease",
        "Decrease Editor Font Size",
        true,
        None::<&str>,
    )?;
    let font_reset = MenuItem::with_id(
        handle,
        "view-font-reset",
        "Reset Editor Font Size",
        true,
        None::<&str>,
    )?;
    let mode_items: Vec<MenuItem<tauri::Wry>> = VIEW_MODES
        .iter()
        .map(|(id, label)| MenuItem::with_id(handle, *id, label, true, None::<&str>))
        .collect::<tauri::Result<Vec<_>>>()?;
    let panel_items: Vec<MenuItem<tauri::Wry>> = VIEW_PANELS
        .iter()
        .map(|(id, title)| {
            MenuItem::with_id(
                handle,
                format!("{VIEW_PANEL_ID_PREFIX}{id}"),
                title,
                true,
                None::<&str>,
            )
        })
        .collect::<tauri::Result<Vec<_>>>()?;
    let view_sep_panels = PredefinedMenuItem::separator(handle)?;
    let view_sep_fullscreen = PredefinedMenuItem::separator(handle)?;
    let fullscreen = PredefinedMenuItem::fullscreen(handle, None)?;
    let view_sep_modes = PredefinedMenuItem::separator(handle)?;
    // View mode first: it is what the View menu is most likely to be opened
    // for, and the rest of the menu adjusts whichever mode is showing.
    let mut view_items: Vec<&dyn IsMenuItem<tauri::Wry>> = Vec::new();
    view_items.extend(
        mode_items
            .iter()
            .map(|item| -> &dyn IsMenuItem<tauri::Wry> { item }),
    );
    view_items.push(&view_sep_modes);
    view_items.push(&font_increase);
    view_items.push(&font_decrease);
    view_items.push(&font_reset);
    view_items.push(&view_sep_panels);
    view_items.extend(
        panel_items
            .iter()
            .map(|item| -> &dyn IsMenuItem<tauri::Wry> { item }),
    );
    view_items.push(&view_sep_fullscreen);
    view_items.push(&fullscreen);
    Submenu::with_items(handle, "View", true, &view_items)
}

/// What activating a menu item means. Splitting the id→action mapping out of
/// `run`'s event closure is what makes it testable at all: this crate's menu
/// cannot be driven from a unit test (no app handle, no window), so without
/// this the whole table — every id literal, every prefix strip — would only
/// ever be exercised by a human clicking the real menu.
#[derive(Debug, PartialEq, Eq)]
enum MenuRoute {
    /// Forward to the webview as `name`; the frontend owns what it means.
    /// `payload` carries the variable part of a prefixed id (a recent path, a
    /// tool-window id) and is `None` for the plain items.
    Emit {
        name: &'static str,
        payload: Option<String>,
    },
    /// Open a link in the platform browser. Shell business, not the
    /// frontend's — routing it through the webview would add a hop and a
    /// plugin permission the frontend does not otherwise need.
    OpenUrl(&'static str),
    /// Step back to the previous web bundle. Handled entirely in the shell.
    ///
    /// ⚠ **Deliberately not `Emit`.** This is the escape hatch for a bundle
    /// that renders nothing, and a control that asks the webview to act is
    /// made of the thing that is broken. Routing it through the frontend
    /// would make it work in exactly the cases where it is not needed.
    RevertBundle,
    /// Not ours: a `PredefinedMenuItem` the platform already handled.
    Ignore,
}

fn route_menu_event(id: &str) -> MenuRoute {
    if let Some(path) = id.strip_prefix(OPEN_RECENT_ID_PREFIX) {
        return MenuRoute::Emit {
            name: "menu:open-recent",
            payload: Some(path.to_owned()),
        };
    }
    if let Some(panel) = id.strip_prefix(VIEW_PANEL_ID_PREFIX) {
        return MenuRoute::Emit {
            name: "menu:view-toggle",
            payload: Some(panel.to_owned()),
        };
    }
    match id {
        "help-docs" => MenuRoute::OpenUrl(HELP_DOCS_URL),
        "help-issues" => MenuRoute::OpenUrl(HELP_ISSUES_URL),
        "new-project" => MenuRoute::emit("menu:new-project"),
        "open-project" => MenuRoute::emit("menu:open-project"),
        "close-project" => MenuRoute::emit("menu:close-project"),
        "export-inkb" => MenuRoute::emit("menu:export-inkb"),
        "export-xliff" => MenuRoute::emit("menu:export-xliff"),
        "check-updates" => MenuRoute::emit("menu:check-updates"),
        "view-mode-code" => MenuRoute::emit("menu:view-mode-code"),
        "view-mode-single" => MenuRoute::emit("menu:view-mode-single"),
        "view-mode-continuous" => MenuRoute::emit("menu:view-mode-continuous"),
        "view-font-increase" => MenuRoute::emit("menu:view-font-increase"),
        "view-font-decrease" => MenuRoute::emit("menu:view-font-decrease"),
        "view-font-reset" => MenuRoute::emit("menu:view-font-reset"),
        "quit" => MenuRoute::emit("menu:quit"),
        "revert-bundle" => MenuRoute::RevertBundle,
        _ => MenuRoute::Ignore,
    }
}

impl MenuRoute {
    fn emit(name: &'static str) -> Self {
        Self::Emit {
            name,
            payload: None,
        }
    }
}

/// Build the native menu bar. Project lifecycle (Open/Close) is
/// SHELL-owned — it sits above `mountStudio`, so hand-wiring it here does
/// not conflict with the D2 ruling that *studio* commands reach menus via
/// the command registry (docs/desktop-shell-spec.md "Menus"); Save/Play
/// items arrive in D2 through that registry. The Edit submenu's predefined
/// roles are load-bearing: without them the webview loses ⌘C/⌘V/⌘X on
/// macOS.
///
/// The app-menu Quit item is a plain `MenuItem`, not
/// `PredefinedMenuItem::quit` (#2370): the predefined item's native
/// teardown does not reliably reach the webview (`on_menu_event` /
/// `WindowEvent::CloseRequested`) on every platform, which would bypass the
/// await-the-final-save quit path entirely. Routing it as `menu:quit`, the
/// same way Open/Close Project already forward, guarantees ⌘Q funnels
/// through the identical guarded path as closing the window.
///
/// `recents` (#2394) drives the File → Open Recent submenu; see
/// `rebuild_menu`'s doc comment for why this whole function is re-run on
/// every recents change rather than mutating a live submenu. Each entry's
/// item id is `open-recent:{path}`; `on_menu_event` in `run()` strips that
/// prefix back off to recover the path (paths may themselves contain `:`
/// on Windows, but `strip_prefix` only ever touches the leading match).
///
/// The `#[expect]` follows the repo's convention for a flat declarative
/// enumeration (CLAUDE.md, "Which gate covers which files"): this is one
/// menu tree written out in order, and splitting it into per-submenu
/// helpers would trade a readable top-to-bottom description of the menu
/// for indirection without removing a single line. Adding the D4
/// `check-updates` item is what pushed it from 99 to 107; View/Window/Help
/// (PR #3132) roughly doubled it again. The one piece that DID move out is
/// `build_view_menu` — View is built from a table rather than declared, and
/// its loop was the only thing here that was not a flat item list.
#[expect(
    clippy::too_many_lines,
    reason = "flat menu-tree declaration; splitting adds indirection, not clarity"
)]
fn build_menu(
    handle: &tauri::AppHandle,
    recents: &[String],
) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};

    let quit = MenuItem::with_id(
        handle,
        "quit",
        "Quit Brink Studio",
        true,
        Some("CmdOrCtrl+Q"),
    )?;
    // D4: the manual update check. Lives in the app menu beside About, the
    // macOS convention, rather than in File — it is about the application,
    // not the open project.
    let check_updates = MenuItem::with_id(
        handle,
        "check-updates",
        "Check for Updates…",
        true,
        None::<&str>,
    )?;
    let app_menu = Submenu::with_items(
        handle,
        "Brink Studio",
        true,
        &[
            &PredefinedMenuItem::about(handle, None, None)?,
            &PredefinedMenuItem::separator(handle)?,
            &check_updates,
            &PredefinedMenuItem::separator(handle)?,
            // The macOS application-menu tail. muda no-ops these on the
            // platforms that have no such concept, so they need no cfg gate.
            &PredefinedMenuItem::services(handle, None)?,
            &PredefinedMenuItem::separator(handle)?,
            &PredefinedMenuItem::hide(handle, None)?,
            &PredefinedMenuItem::hide_others(handle, None)?,
            &PredefinedMenuItem::show_all(handle, None)?,
            &PredefinedMenuItem::separator(handle)?,
            &quit,
        ],
    )?;
    // The New Project door (#3012): ⇧⌘N, leaving plain ⌘N free for a
    // future in-project New File accelerator.
    let new_project = MenuItem::with_id(
        handle,
        "new-project",
        "New Project…",
        true,
        Some("CmdOrCtrl+Shift+N"),
    )?;
    // The Open… door is a FILE picker under the file-anchored open model
    // (#3021, ruled 2026-08-23): a `.ink` story or a `brink.toml`, never a
    // bare folder — opening IS choosing an entry point.
    let open = MenuItem::with_id(
        handle,
        "open-project",
        "Open Project…",
        true,
        Some("CmdOrCtrl+O"),
    )?;
    // Shift-modified so plain ⌘W keeps its native close-window role.
    let close = MenuItem::with_id(
        handle,
        "close-project",
        "Close Project",
        true,
        Some("CmdOrCtrl+Shift+W"),
    )?;
    // D3 slice 1 (#2391): compile the open project and write the bytes
    // through a native save dialog. Unmodified-key-free (no obvious
    // platform-conventional accelerator for "export"); reachable from the
    // menu and the command palette isn't in scope for this shell-owned item.
    let export_inkb = MenuItem::with_id(
        handle,
        "export-inkb",
        "Export Story (.inkb)…",
        true,
        None::<&str>,
    )?;
    // D3, #2392. The compile-then-render road runs entirely in the wasm
    // (`docs/desktop-ota-spec.md` Stage 1); the fuller intl UI (locale
    // picker, progress, batch ops beyond xliff export) is future work —
    // this item exists to exercise one real path, not to be it.
    let export_xliff =
        MenuItem::with_id(handle, "export-xliff", "Export XLIFF…", true, None::<&str>)?;
    let recent_items: Vec<MenuItem<tauri::Wry>> = if recents.is_empty() {
        vec![MenuItem::with_id(
            handle,
            "no-recents",
            "No Recent Projects",
            false,
            None::<&str>,
        )?]
    } else {
        recents
            .iter()
            .map(|path| {
                MenuItem::with_id(
                    handle,
                    format!("{OPEN_RECENT_ID_PREFIX}{path}"),
                    path,
                    true,
                    None::<&str>,
                )
            })
            .collect::<tauri::Result<Vec<_>>>()?
    };
    // Unsized coercion via the closure's return type rather than an `as`
    // cast: `trivial_casts` (deny, repo-wide) rejects the cast spelling.
    let recent_refs: Vec<&dyn IsMenuItem<tauri::Wry>> = recent_items
        .iter()
        .map(|item| -> &dyn IsMenuItem<tauri::Wry> { item })
        .collect();
    let open_recent = Submenu::with_items(handle, "Open Recent", true, &recent_refs)?;
    let file_menu = Submenu::with_items(
        handle,
        "File",
        true,
        &[
            &new_project,
            &open,
            &open_recent,
            &close,
            &PredefinedMenuItem::separator(handle)?,
            &export_inkb,
            &export_xliff,
            &PredefinedMenuItem::separator(handle)?,
            &PredefinedMenuItem::close_window(handle, None)?,
        ],
    )?;
    let edit_menu = Submenu::with_items(
        handle,
        "Edit",
        true,
        &[
            &PredefinedMenuItem::undo(handle, None)?,
            &PredefinedMenuItem::redo(handle, None)?,
            &PredefinedMenuItem::separator(handle)?,
            &PredefinedMenuItem::cut(handle, None)?,
            &PredefinedMenuItem::copy(handle, None)?,
            &PredefinedMenuItem::paste(handle, None)?,
            &PredefinedMenuItem::select_all(handle, None)?,
        ],
    )?;
    let view_menu = build_view_menu(handle)?;
    // Window. Close Window stays in File (the macOS convention, and where it
    // already lived) — this menu is the window-state pair plus whatever the
    // platform appends to a menu named "Window".
    let window_menu = Submenu::with_items(
        handle,
        "Window",
        true,
        &[
            &PredefinedMenuItem::minimize(handle, None)?,
            &PredefinedMenuItem::maximize(handle, Some("Zoom"))?,
        ],
    )?;
    let help_docs = MenuItem::with_id(
        handle,
        "help-docs",
        "Brink Documentation",
        true,
        None::<&str>,
    )?;
    let help_issues = MenuItem::with_id(
        handle,
        "help-issues",
        "Report an Issue…",
        true,
        None::<&str>,
    )?;
    // The escape hatch lives in a native menu because a control rendered by
    // the bundle cannot rescue you from the bundle (docs/desktop-ota-spec.md
    // Stage 4). In Help rather than under updates: this is what an author
    // reaches for when the app is broken, not when it is working.
    let revert_bundle = MenuItem::with_id(
        handle,
        "revert-bundle",
        "Revert to Previous Editor Version",
        true,
        None::<&str>,
    )?;
    let help_menu = Submenu::with_items(
        handle,
        "Help",
        true,
        &[&help_docs, &help_issues, &revert_bundle],
    )?;
    Menu::with_items(
        handle,
        &[
            &app_menu,
            &file_menu,
            &edit_menu,
            &view_menu,
            &window_menu,
            &help_menu,
        ],
    )
}

/// Build and run the shell. Returns the builder's error rather than
/// panicking on it (#2415): a failure here means the app cannot start at
/// all, and `main` propagating it exits non-zero with the error printed by
/// the standard `Termination` impl — strictly more useful than an
/// `.expect()` abort, and it is the shape the repo-wide `expect_used` deny
/// asks for now that this crate is finally covered by it.
///
/// (Under `mobile` the generated entry point calls this through
/// `stop_unwind`, which is generic over the return type and discards it —
/// an `unused_must_use` this crate's deny set will reject on the first
/// mobile build; see the ⚠ marker above `opened_url_to_path`, #2428.)
#[cfg_attr(mobile, tauri::mobile_entry_point)]
#[expect(
    clippy::too_many_lines,
    reason = "the builder chain is one declaration — plugins, the protocol, the \
              managed state, setup and the command registry read top to bottom \
              as the app's wiring. Splitting it would scatter that across \
              helpers whose only caller is this function, which is the shape \
              `crates/bevy-brink/src/flow.rs` already declined for the same \
              reason."
)]
pub fn run() -> tauri::Result<()> {
    use tauri::Emitter;

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        // D4 (docs/desktop-shell-spec.md): update check/install. `process`
        // supplies the relaunch that applies a staged update — the frontend
        // awaits the canonical save (quit.ts) before calling it.
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        // Help's two outbound links. Rust-side `open_url` only — the frontend
        // never calls the plugin, so its JS permissions stay unclaimed.
        .plugin(tauri_plugin_opener::init())
        // The OTA bundle protocol (docs/desktop-ota-spec.md Stage 2). Reads
        // hit the disk, so they are answered off the main thread — that is
        // the whole reason this is the ASYNCHRONOUS variant.
        .register_asynchronous_uri_scheme_protocol(BUNDLE_SCHEME, |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            let path = request.uri().path().to_owned();
            std::thread::spawn(move || {
                responder.respond(serve_bundle_asset(&app, &path));
            });
        })
        .manage(WatchState {
            watcher: std::sync::Mutex::new(None),
            config_files: std::sync::Arc::default(),
            outside: std::sync::Arc::default(),
        })
        .manage(OutsideAnswersLock(std::sync::Mutex::new(())))
        .manage(RecentsLock(std::sync::Mutex::new(())))
        .manage(PendingOpens(std::sync::Mutex::new(Some(Vec::new()))))
        .setup(|app| {
            use tauri::Manager;

            // Load whatever recents.json already holds so a relaunch shows
            // the File → Open Recent submenu populated immediately, not
            // just after the first push in this session (#2394).
            // Launch state (#3016): capture whether the previous session
            // exited cleanly BEFORE stamping this one as running. Failures
            // here must never block startup — a missing app-data dir just
            // reads as a clean fresh install.
            let prior = exit_state_path(app.handle())
                .ok()
                .and_then(|p| std::fs::read_to_string(p).ok());
            app.manage(PreviousExitClean(previous_exit_was_clean(prior.as_deref())));
            if let Ok(path) = exit_state_path(app.handle()) {
                if let Some(parent) = path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::write(path, "running");
            }

            // OTA (docs/desktop-ota-spec.md Stage 2). Decide what to serve
            // and stamp the rollback sentinel BEFORE the window exists —
            // once the webview is up it can already be requesting assets,
            // and a sentinel written after that proves nothing about the
            // boot it was meant to witness.
            let bundle_root = app.path().app_data_dir().map_or_else(
                |_| PathBuf::from(bundles::BUNDLES_DIR),
                |dir| bundles::root_of(&dir),
            );
            let (outcome, _) = bundles::begin_launch(&bundle_root, now_ms());
            let active_dir = match &outcome {
                bundles::LaunchOutcome::Bundle(version) => {
                    bundles::version_dir(&bundle_root, version)
                }
                bundles::LaunchOutcome::RolledBack { now_serving, .. } => now_serving
                    .as_deref()
                    .and_then(|version| bundles::version_dir(&bundle_root, version)),
                bundles::LaunchOutcome::Embedded => None,
            };
            app.manage(BundleRuntime {
                root: bundle_root,
                active: std::sync::RwLock::new(ActiveBundle {
                    info: BundleLaunchInfo::from(&outcome),
                    dir: active_dir,
                }),
            });

            // The window is built here rather than by `tauri.conf.json`
            // (`"create": false`) for one reason: in production it must load
            // from the OTA protocol, and a config `url` cannot be chosen at
            // runtime. Dev keeps the config's own URL, so `devUrl`, the vite
            // server and HMR are untouched.
            let mut window_config = app
                .config()
                .app
                .windows
                .first()
                .cloned()
                .ok_or("tauri.conf.json should declare the main window")?;
            if !tauri::is_dev() {
                let url = format!("{BUNDLE_SCHEME}://localhost/")
                    .parse()
                    .map_err(|e| format!("bundle protocol URL should parse: {e}"))?;
                window_config.url = tauri::WebviewUrl::CustomProtocol(url);
            }
            tauri::WebviewWindowBuilder::from_config(app.handle(), &window_config)?.build()?;

            let initial_recents = load_recents(&recents_path(app.handle())?)?;
            let menu = build_menu(app.handle(), &initial_recents)?;
            app.set_menu(menu)?;
            // Menu events forward to the webview as plain events; the
            // frontend owns what "open" and "close" mean (it holds the
            // StudioHandle). The shell stays policy-free.
            app.on_menu_event(|app, event| match route_menu_event(event.id().as_ref()) {
                MenuRoute::Emit { name, payload } => match payload {
                    Some(payload) => {
                        let _ = app.emit(name, payload);
                    }
                    None => {
                        let _ = app.emit(name, ());
                    }
                },
                MenuRoute::OpenUrl(url) => {
                    use tauri_plugin_opener::OpenerExt;
                    let _ = app.opener().open_url(url, None::<&str>);
                }
                MenuRoute::RevertBundle => revert_bundle(app),
                MenuRoute::Ignore => {}
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_system_fonts,
            list_files,
            read_file,
            write_file,
            delete_file,
            rename_file,
            append_backups,
            start_watch,
            stop_watch,
            watch_config_files,
            read_outside_file,
            outside_folders,
            answer_outside_folder,
            pick_project_folder,
            pick_project_file,
            discover_project_config,
            config_project_name,
            create_project,
            save_bytes_dialog,
            take_pending_opens,
            read_recents,
            push_recent,
            prune_recent,
            project_anchor_exists,
            read_app_settings,
            write_app_settings,
            previous_exit_clean,
            bundle_ready,
            bundle_activate,
            bundle_list,
            bundle_available,
            spellcheck_text,
            bundle_update_check,
            bundle_update_apply,
        ])
        .build(tauri::generate_context!())?
        .run(move |app_handle, event| {
            // File associations (#2393) only exist on macOS/iOS/Android —
            // `RunEvent::Opened` itself is cfg-gated out of the enum on
            // other platforms, so the arm is compiled out there too rather
            // than matching a variant that doesn't exist.
            #[cfg(any(target_os = "macos", target_os = "ios", target_os = "android"))]
            if let tauri::RunEvent::Opened { urls } = &event {
                handle_opened(app_handle, urls);
            }
            // NOTE (2026-08-21 review, #2927): this arm previously called
            // `api.prevent_exit()` unconditionally on every
            // `RunEvent::ExitRequested`, intending to funnel macOS Dock
            // Quit through the same guarded `menu:quit` webview path as
            // app-menu ⌘Q. It was removed for two independent reasons —
            // either one alone would be enough:
            //
            // 1. It did not actually fix Dock Quit (#2400 stays open).
            //    `tauri-runtime-wry` only emits `ExitRequested{code: None}`
            //    when the LAST WINDOW IS DESTROYED (tao's
            //    `WindowEvent::Destroyed` -> empty window list ->
            //    `callback(RunEvent::ExitRequested{code:None,tx})`); Dock
            //    Quit reaches macOS as `applicationShouldTerminate:` /
            //    `LoopDestroyed` -> `RunEvent::Exit`, a path this arm never
            //    saw. Nothing in this crate's dependency tree implements
            //    `applicationShouldTerminate:` to redirect it.
            //
            // 2. On every path this arm DOES see (⌘Q via `menu:quit`, and
            //    red-button close via the webview's `onCloseRequested`),
            //    `ExitRequested` fires only as a SIDE EFFECT of
            //    `handleQuitRequested`'s own `getCurrentWindow().destroy()`
            //    call — i.e. strictly after the guarded save had already
            //    run. Calling `prevent_exit()` there halted an exit the app
            //    itself had just finished asking for, leaving a windowless
            //    zombie process (Force Quit only) while re-emitting
            //    `menu:quit` to an already-destroyed webview.
            //
            // A correct Dock Quit fix needs a mechanism Dock Quit actually
            // reaches (e.g. overriding `applicationShouldTerminate:` /
            // `NSTerminateLater`) — a maintainer design call, tracked on
            // #2400 — not a guard on this event. Until then, letting
            // `ExitRequested` fall through to its default (`ControlFlow::
            // Exit`) is correct: the two funnels that matter (⌘Q,
            // red-button close) both already await the guarded save via
            // `handleQuitRequested` before they ever destroy the window.
            // Clean-exit stamp (#3016): `RunEvent::Exit` fires on every
            // normal teardown (⌘Q, red-button close, Dock Quit) and never
            // on a crash — exactly the distinction the reopen guard needs.
            if let tauri::RunEvent::Exit = &event {
                if let Ok(path) = exit_state_path(app_handle) {
                    let _ = std::fs::write(path, "clean");
                }
            }
            let _ = (app_handle, &event);
        });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_about_folders_survive_a_restart_but_not_a_broken_file() {
        let file = std::env::temp_dir().join(format!("brink-answers-{}", std::process::id()));
        let mut answers = OutsideAnswers::default();
        answers.set("/p", "/shared", true);
        let json = serde_json::to_string(&answers.0).expect("can be written");
        std::fs::write(&file, json).expect("can write");
        assert_eq!(load_outside_answers(&file), answers);
        std::fs::write(&file, "{").expect("can write");
        assert_eq!(load_outside_answers(&file), OutsideAnswers::default());
    }

    /// The repo root, three levels up from `src-tauri`
    /// (`packages/brink-desktop/src-tauri`).
    fn repo_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    /// The significant (non-comment, non-blank) lines of every table in
    /// `manifest` whose header starts with `prefix`, with the prefix
    /// normalized away so a `[workspace.lints.clippy]` block and a
    /// `[lints.clippy]` block compare equal.
    fn lint_table(manifest: &str, prefix: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut inside = false;
        for line in manifest.lines() {
            let line = line.trim();
            if line.starts_with('[') {
                inside = line.starts_with(prefix);
                if inside {
                    out.push(format!("[{}", &line[prefix.len()..]));
                }
            } else if inside && !line.is_empty() && !line.starts_with('#') {
                out.push(line.to_owned());
            }
        }
        out
    }

    fn significant_lines(text: &str) -> Vec<String> {
        text.lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(str::to_owned)
            .collect()
    }

    /// This crate is its own cargo workspace (docs/desktop-shell-spec.md
    /// "Workspace placement"), so `[lints] workspace = true` is unavailable
    /// and its `[lints]` table is a hand-maintained COPY of root
    /// `Cargo.toml`'s `[workspace.lints]` (#2415). A copy drifts silently —
    /// this test is the only thing that notices when the root policy gains
    /// or loses a lint and this crate's copy does not follow. Before #2415
    /// there was no `[lints]` table here at all, so this test fails on that
    /// state too.
    #[test]
    fn lint_policy_matches_the_root_workspace() {
        let root_manifest = repo_root().join("Cargo.toml");
        assert!(
            root_manifest.is_file(),
            "root manifest should exist at {root_manifest:?}"
        );
        let root = std::fs::read_to_string(&root_manifest)
            .expect("just asserted the root manifest exists");
        let mine =
            std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"))
                .expect("this crate's own manifest is always readable from its own test");

        let root_lints = lint_table(&root, "[workspace.lints");
        let my_lints = lint_table(&mine, "[lints");
        assert!(
            !root_lints.is_empty(),
            "root Cargo.toml should still declare [workspace.lints]"
        );
        assert_eq!(
            my_lints, root_lints,
            "src-tauri's [lints] table has drifted from root's [workspace.lints]"
        );
    }

    /// Same drift class for the lint *configuration*: clippy searches for
    /// `clippy.toml` no further up than the workspace root, and this crate
    /// IS its own workspace root, so the repo root's test carve-outs
    /// (`allow-unwrap-in-tests` and friends) never reach it either.
    #[test]
    fn clippy_config_matches_the_root_workspace() {
        let root_config = repo_root().join("clippy.toml");
        assert!(
            root_config.is_file(),
            "root clippy.toml should exist at {root_config:?}"
        );
        let root =
            std::fs::read_to_string(&root_config).expect("just asserted the root config exists");
        let my_config = Path::new(env!("CARGO_MANIFEST_DIR")).join("clippy.toml");
        assert!(
            my_config.is_file(),
            "src-tauri needs its own clippy.toml at {my_config:?} — the root one does not reach it"
        );
        let mine = std::fs::read_to_string(&my_config).expect("just asserted this config exists");
        assert_eq!(
            significant_lines(&mine),
            significant_lines(&root),
            "src-tauri's clippy.toml has drifted from the root one"
        );
    }

    /// The `name = value` entries of the first table headed exactly
    /// `header`, as `(name, value)` pairs with the raw TOML value text.
    /// Deliberately naive: both manifests this reads are plain one-entry-
    /// per-line dependency tables with no nested sub-tables.
    fn manifest_table(manifest: &str, header: &str) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut inside = false;
        for line in manifest.lines() {
            let line = line.trim();
            if line.starts_with('[') {
                inside = line == header;
            } else if inside && !line.is_empty() && !line.starts_with('#') {
                if let Some((name, value)) = line.split_once('=') {
                    out.push((name.trim().to_owned(), value.trim().to_owned()));
                }
            }
        }
        out
    }

    /// The version requirement out of a dependency table's value, for both
    /// spellings the two manifests use: a bare `"1"` and an inline table
    /// `{ version = "1", features = [...] }`. `None` for anything else
    /// (a path/git dependency, `workspace = true`), which the caller skips.
    fn version_requirement(value: &str) -> Option<&str> {
        let rest = if value.starts_with('"') {
            value
        } else {
            let at = value.find("version")?;
            value[at..].split_once('=')?.1.trim_start()
        };
        rest.strip_prefix('"')?.split('"').next()
    }

    /// A version's numeric `(major, minor, patch)`, ignoring any
    /// pre-release or build metadata (`1.1.4+spec-1.1.0` -> `(1, 1, 4)`).
    /// Missing components read as zero, so a requirement of `"2"` parses.
    fn numeric_version(version: &str) -> Option<(u64, u64, u64)> {
        let core = version.split(['-', '+']).next().unwrap_or(version);
        let mut parts = core.split('.');
        let major: u64 = parts.next()?.parse().ok()?;
        let minor: u64 = parts.next().unwrap_or("0").parse().unwrap_or(0);
        let patch: u64 = parts.next().unwrap_or("0").parse().unwrap_or(0);
        Some((major, minor, patch))
    }

    /// Cargo's semver-compatibility unit: the major for `1.x` and above,
    /// the minor for a `0.x` release. Two versions sharing a unit are
    /// interchangeable to cargo, so they are the ones worth comparing —
    /// `0.39.4` and `0.41.0` are simply different dependencies.
    fn compatibility_unit(version: &str) -> Option<(u64, u64)> {
        let (major, minor, _) = numeric_version(version)?;
        Some(if major > 0 { (major, 0) } else { (0, minor) })
    }

    /// Every `name = version` pair in a `Cargo.lock`. A name can repeat —
    /// both lockfiles carry several crates at two incompatible versions.
    fn lock_versions(lock: &str) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut name = String::new();
        for line in lock.lines() {
            let line = line.trim();
            if let Some(value) = line.strip_prefix("name = ") {
                name = unquote(value).to_owned();
            } else if let Some(value) = line.strip_prefix("version = ") {
                if !name.is_empty() {
                    out.push((std::mem::take(&mut name), unquote(value).to_owned()));
                }
            }
        }
        out
    }

    /// The highest version of `name` in `lock` that is semver-compatible
    /// with `unit`, or `None` when the lock carries no such version.
    fn resolved_in_unit(lock: &[(String, String)], name: &str, unit: (u64, u64)) -> Option<String> {
        lock.iter()
            .filter(|(crate_name, version)| {
                crate_name == name && compatibility_unit(version) == Some(unit)
            })
            .map(|(_, version)| version.clone())
            .max_by_key(|version| numeric_version(version))
    }

    /// The highest version of `name` in `lock` whose compatibility unit is
    /// ABOVE `unit`, or `None` when the lock carries nothing past it.
    ///
    /// `resolved_in_unit` returning `None` for the root's unit is ambiguous
    /// on its own: it means either src-tauri hasn't caught up to a root
    /// bump yet, or src-tauri already bumped past root's current
    /// requirement. This distinguishes the two, so the caller can blame
    /// whichever side actually hasn't moved.
    fn resolved_above_unit(
        lock: &[(String, String)],
        name: &str,
        unit: (u64, u64),
    ) -> Option<String> {
        lock.iter()
            .filter(|(crate_name, _)| crate_name == name)
            .filter_map(|(_, version)| {
                let their_unit = compatibility_unit(version)?;
                (their_unit > unit).then(|| version.clone())
            })
            .max_by_key(|version| numeric_version(version))
    }

    /// One dependency's drift check, pure and synthetic-data driven so it
    /// is unit-testable without mutating real manifests/lockfiles.
    /// `Err(message)` is exactly the panic message
    /// `dependency_versions_track_the_root_workspace` should fail with;
    /// `Ok(())` means `name` is in sync.
    ///
    /// `my_lock` carrying nothing in `unit` is ambiguous by itself: either
    /// src-tauri hasn't caught up to a root bump yet, or src-tauri already
    /// bumped past the version `unit` names and root hasn't caught up. This
    /// checks `resolved_above_unit` first so the remediation blames
    /// whichever side actually hasn't moved (PR #2462 review finding).
    fn dependency_drift(
        name: &str,
        root_requirement: &str,
        root_resolved: &str,
        unit: (u64, u64),
        my_lock: &[(String, String)],
    ) -> Result<(), String> {
        let Some(my_resolved) = resolved_in_unit(my_lock, name, unit) else {
            if let Some(ahead) = resolved_above_unit(my_lock, name, unit) {
                return Err(format!(
                    "src-tauri's Cargo.lock already pins {name} {ahead}, ahead of the root \
                     workspace's {root_requirement:?} requirement (resolved to \
                     {root_resolved}) — src-tauri is ahead here. Bump {name} in the root \
                     workspace's Cargo.toml instead."
                ));
            }
            return Err(format!(
                "the root workspace declares {name} {root_requirement:?} and resolves it to \
                 {root_resolved}, but src-tauri's Cargo.lock carries no compatible version — \
                 the root's major bump never propagated across the workspace fence. Bump \
                 {name} in src-tauri/Cargo.toml as well."
            ));
        };

        if numeric_version(&my_resolved) < numeric_version(root_resolved) {
            return Err(format!(
                "src-tauri's Cargo.lock pins {name} {my_resolved}, behind the root \
                 workspace's {root_resolved}. Its excluded workspace does not follow root \
                 bumps on its own — run `cargo update -p {name}` in src-tauri."
            ));
        }
        Ok(())
    }

    /// Every `[dependencies]`/`[build-dependencies]` entry `my_deps`
    /// declares that root's `[workspace.dependencies]` also declares — the
    /// deliberate overlap, where a root bump is meant to propagate. (Not
    /// first-party crates: #2451's body names `brink-runtime`/
    /// `brink-format`, but `src-tauri` depends on no workspace crate at
    /// all — the compiler reaches this shell only through the wasm the
    /// webview loads. Its lock holds exactly one `brink-*` package,
    /// itself.)
    /// Transitive crates are out of scope because the two graphs
    /// legitimately resolve differently; see the `toml` divergence
    /// recorded on #2451.
    ///
    /// `Ok(names)` on success; `Err(message)` on the first drift found OR
    /// when a root value in the overlap could not be parsed as a version
    /// requirement — the latter used to `continue` past silently, quietly
    /// shrinking the checked set instead of failing (PR #2462 review
    /// finding). Pure and synthetic-data driven so both branches are
    /// unit-testable without mutating real manifests/lockfiles; see
    /// `dependency_versions_track_the_root_workspace`, which drives this
    /// over the real root/src-tauri manifests and locks.
    fn overlap_drift_check(
        root_deps: &[(String, String)],
        my_deps: &[(String, String)],
        root_lock: &[(String, String)],
        my_lock: &[(String, String)],
    ) -> Result<Vec<String>, String> {
        let mut checked = Vec::new();
        let mut unparsed_root_values = Vec::new();

        for (name, my_value) in my_deps {
            let Some((_, root_value)) = root_deps.iter().find(|(dep, _)| dep == name) else {
                continue;
            };
            let Some(root_requirement) = version_requirement(root_value) else {
                unparsed_root_values.push(format!("{name} (root value {root_value:?})"));
                continue;
            };
            // An in-repo PATH dependency with no version requirement cannot
            // drift: it always builds against the same checkout the root
            // workspace does, so there is no registry version to diverge
            // from (and pinning one here would break the desktop build on
            // every release-plz version bump, since this crate is outside
            // release-plz's purview). Introduced for `brink-project-config`
            // (#3021's file-anchored open model).
            if my_value.contains("path =") && version_requirement(my_value).is_none() {
                continue;
            }
            if version_requirement(my_value).is_none() {
                return Err(format!(
                    "{name} is declared in both manifests, so this one should name a \
                     version requirement; it reads {my_value:?}"
                ));
            }
            let Some(unit) = compatibility_unit(root_requirement) else {
                continue;
            };

            let Some(root_resolved) = resolved_in_unit(root_lock, name, unit) else {
                return Err(format!(
                    "root Cargo.lock has no {name} compatible with the {root_requirement:?} \
                     it declares — the root lock is itself stale"
                ));
            };

            dependency_drift(name, root_requirement, &root_resolved, unit, my_lock)?;
            checked.push(name.clone());
        }

        if !unparsed_root_values.is_empty() {
            return Err(format!(
                "these dependencies are declared by both manifests but this test could not \
                 parse their root [workspace.dependencies] version requirement, so they \
                 would have silently skipped the drift check: {unparsed_root_values:?}"
            ));
        }

        Ok(checked)
    }

    /// This crate's own workspace means its own `Cargo.lock` (#2451), and
    /// `cargo test --locked` in the smoke lane only proves that lock is
    /// internally consistent with the `Cargo.toml` NEXT TO IT — never that
    /// it still tracks the root workspace's versions. PR #2446 widened
    /// `desktop-smoke.yml`'s path filter so a root `Cargo.toml`/`Cargo.lock`
    /// bump at least RUNS this lane; this is the assertion inside it that
    /// the widened filter had nothing to trigger.
    #[test]
    fn dependency_versions_track_the_root_workspace() {
        let root_manifest = repo_root().join("Cargo.toml");
        let root_lockfile = repo_root().join("Cargo.lock");
        assert!(
            root_lockfile.is_file(),
            "root Cargo.lock should exist at {root_lockfile:?}"
        );
        let root = std::fs::read_to_string(&root_manifest)
            .expect("the root manifest is read by lint_policy_matches_the_root_workspace too");
        let root_lock = lock_versions(
            &std::fs::read_to_string(&root_lockfile).expect("just asserted the root lock exists"),
        );

        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mine = std::fs::read_to_string(manifest_dir.join("Cargo.toml"))
            .expect("this crate's own manifest is always readable from its own test");
        let my_lock = lock_versions(
            &std::fs::read_to_string(manifest_dir.join("Cargo.lock"))
                .expect("this crate's own lock is always readable from its own test"),
        );

        let root_deps = manifest_table(&root, "[workspace.dependencies]");
        let mut my_deps = manifest_table(&mine, "[dependencies]");
        my_deps.extend(manifest_table(&mine, "[build-dependencies]"));

        let result = overlap_drift_check(&root_deps, &my_deps, &root_lock, &my_lock);
        assert!(
            result.is_ok(),
            "{}",
            result.as_ref().err().cloned().unwrap_or_default()
        );
        let checked = result.expect("just asserted the drift check succeeded");

        assert!(
            !checked.is_empty(),
            "no dependency is declared by both root Cargo.toml's \
             [workspace.dependencies] and src-tauri's — either the overlap really is empty \
             (then this test is dead and should say so) or one of the two tables stopped \
             parsing"
        );
    }

    /// An in-repo path dependency (no version requirement) is exempt from
    /// the drift check by construction — see the comment inside
    /// `overlap_drift_check`. Without the exemption, adding
    /// `brink-project-config = {{ path = ... }}` here failed the check with
    /// "should name a version requirement", and naming one would break the
    /// desktop build on every release-plz bump instead.
    #[test]
    fn overlap_drift_check_exempts_in_repo_path_dependencies() {
        let root_deps = [(
            "brink-project-config".to_owned(),
            "{ path = \"crates/internal/brink-project-config\", version = \"0.0.15\" }".to_owned(),
        )];
        let my_deps = [(
            "brink-project-config".to_owned(),
            "{ path = \"../../../crates/internal/brink-project-config\" }".to_owned(),
        )];
        let result = overlap_drift_check(&root_deps, &my_deps, &[], &[]);
        assert!(result.is_ok(), "path dep should be exempt: {result:?}");
        let checked = result.unwrap_or_default();
        assert!(
            checked.is_empty(),
            "a path dep is skipped, not version-checked: {checked:?}"
        );
    }

    /// Reproduces the PR #2462 review finding directly: with src-tauri at
    /// `thiserror = "3"` / lock 3.0.0 and root still `"2"` / 2.0.18, the
    /// old code asserted `resolved_in_unit(&my_lock, "thiserror", (2, 0))`
    /// was `Some` and always failed with the "root's major bump never
    /// propagated" message — even though no root bump happened and
    /// src-tauri is the side that is ahead.
    #[test]
    fn dependency_drift_blames_root_when_src_tauri_is_already_ahead() {
        let my_lock = [("thiserror".to_owned(), "3.0.0".to_owned())];
        let err = dependency_drift("thiserror", "\"2\"", "2.0.18", (2, 0), &my_lock)
            .expect_err("src-tauri's lock has no 2.x thiserror to compare against root's unit");
        assert!(
            err.contains("src-tauri is ahead here"),
            "expected the root-side remediation, got: {err}"
        );
        assert!(
            err.contains("Bump thiserror in the root workspace's Cargo.toml instead"),
            "expected the root-side remediation, got: {err}"
        );
    }

    /// The companion case: src-tauri really hasn't caught up to a root
    /// bump, so the original "bump src-tauri" remediation is the correct
    /// one and must still fire.
    #[test]
    fn dependency_drift_blames_src_tauri_when_it_has_not_caught_up() {
        let my_lock = [("thiserror".to_owned(), "2.0.18".to_owned())];
        let err = dependency_drift("thiserror", "\"3\"", "3.0.0", (3, 0), &my_lock)
            .expect_err("src-tauri's lock has no 3.x thiserror yet");
        assert!(
            err.contains("Bump thiserror in src-tauri/Cargo.toml as well"),
            "expected the src-tauri-side remediation, got: {err}"
        );
    }

    /// Reproduces the PR #2462 review finding directly: reformatting a
    /// root `[workspace.dependencies]` entry so `version_requirement` can't
    /// parse it (here, a dependency with no `version` key at all) used to
    /// just `continue` past it, shrinking `checked` with no failure.
    #[test]
    fn overlap_drift_check_fails_on_an_unparsed_root_value_instead_of_dropping_it() {
        let root_deps = [
            (
                "serde".to_owned(),
                "{ git = \"https://example.com/serde\" }".to_owned(),
            ),
            ("thiserror".to_owned(), "\"2\"".to_owned()),
        ];
        let my_deps = [
            ("serde".to_owned(), "\"1\"".to_owned()),
            ("thiserror".to_owned(), "\"2\"".to_owned()),
        ];
        let root_lock = [
            ("serde".to_owned(), "1.0.228".to_owned()),
            ("thiserror".to_owned(), "2.0.18".to_owned()),
        ];
        let my_lock = [
            ("serde".to_owned(), "1.0.229".to_owned()),
            ("thiserror".to_owned(), "2.0.19".to_owned()),
        ];

        let err = overlap_drift_check(&root_deps, &my_deps, &root_lock, &my_lock)
            .expect_err("serde's root value has no `version` key for version_requirement to find");
        assert!(
            err.contains("serde"),
            "expected the failure to name the dropped dependency, got: {err}"
        );
    }

    /// Read one workflow out of `.github/workflows`.
    fn workflow(file: &str) -> String {
        let path = repo_root().join(".github/workflows").join(file);
        assert!(path.is_file(), "workflow should exist at {path:?}");
        std::fs::read_to_string(&path).expect("just asserted the workflow exists")
    }

    /// Strip one matching pair of surrounding quotes. Only a pair: a
    /// double-quoted `if:` expression keeps the single quotes inside it
    /// (`steps.x.outcome == 'success'`), which a blanket trim would eat.
    fn unquote(value: &str) -> &str {
        for quote in ['"', '\''] {
            if let Some(inner) = value
                .strip_prefix(quote)
                .and_then(|v| v.strip_suffix(quote))
            {
                return inner;
            }
        }
        value
    }

    /// The entries of a workflow's single `paths:` filter, unquoted.
    /// `desktop-smoke.yml` has exactly one (under `pull_request`).
    fn path_filter(workflow: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut inside = false;
        for line in workflow.lines() {
            let line = line.trim();
            if line == "paths:" {
                inside = true;
            } else if inside {
                if let Some(entry) = line.strip_prefix("- ") {
                    out.push(unquote(entry).to_owned());
                } else if !line.is_empty() && !line.starts_with('#') {
                    break;
                }
            }
        }
        out
    }

    /// Every step of a workflow paired with its `id:` and `if:` (each empty
    /// when the step declares none). A `- uses:` step pushes an unnamed
    /// entry so its own `id:`/`if:` are never misattributed to the step
    /// above it. Carrying `id` alongside `condition` lets a test check a
    /// prerequisite named in a dependant's `if:` actually names a step that
    /// still exists — not just that the `if:` text is well-formed.
    fn steps_with_conditions(workflow: &str) -> Vec<(String, String, String)> {
        let mut out: Vec<(String, String, String)> = Vec::new();
        for line in workflow.lines() {
            let line = line.trim();
            if let Some(name) = line.strip_prefix("- name: ") {
                out.push((name.to_owned(), String::new(), String::new()));
            } else if line.starts_with("- uses: ") {
                out.push((String::new(), String::new(), String::new()));
            } else if let Some(id) = line.strip_prefix("id: ") {
                if let Some(step) = out.last_mut() {
                    step.1 = id.to_owned();
                }
            } else if let Some(condition) = line.strip_prefix("if: ") {
                if let Some(step) = out.last_mut() {
                    step.2 = unquote(condition).to_owned();
                }
            }
        }
        out
    }

    /// The desktop unit suite (`vitest`) has exactly one home: a step in
    /// `ci.yml`'s `frontend` job. The smoke lane deliberately does not
    /// duplicate it (docs/desktop-shell-spec.md "Workspace placement" — it
    /// builds no Tauri graph there, so it never violated the "required
    /// lanes must not grow a Tauri build" fence), which leaves deleting
    /// that one step free to drop the whole suite in silence. This test is
    /// what notices — and it lives on the cargo side deliberately, because
    /// a test inside the vitest suite could not fail for its own removal.
    /// `desktop-smoke.yml`'s path filter now includes `ci.yml`, so the PR
    /// that removes the step is the PR this fails on (#2418 gap 3).
    #[test]
    fn ci_workflow_still_runs_the_desktop_vitest_suite() {
        let ci = workflow("ci.yml");
        assert!(
            ci.lines()
                .any(|line| line.trim() == "run: pnpm --filter @brink/desktop test"),
            "ci.yml no longer runs the desktop vitest suite — restore the step, or \
             give the suite another home and update this test plus \
             docs/desktop-shell-spec.md \"Workspace placement\""
        );
    }

    /// The smoke lane's `pull_request` filter has to list every input that
    /// can break it, not just the trees it checks (#2418 gap 2): otherwise
    /// a lockfile, root-manifest or toolchain change runs this lane only on
    /// the post-merge push to `main`, after the break has landed — and the
    /// two `*_matches_the_root_workspace` tests above, plus
    /// `dependency_versions_track_the_root_workspace` (#2451, which also
    /// compares root's `Cargo.lock`), whose entire purpose is catching
    /// root-policy drift, cannot fail the PR that causes it.
    ///
    /// `crates/brink-cli/**` is deliberately NOT in this list (#2477).
    /// It belonged here only while this lane built the crate as a Tauri
    /// sidecar; that sidecar is gone (`docs/desktop-ota-spec.md` Stage 1),
    /// and `src-tauri` is its own excluded workspace that never depended on
    /// the crate, so nothing in this lane reads `brink-cli` source at all.
    /// Watching that tree here would only trigger the job for a change it
    /// cannot detect.
    #[test]
    fn desktop_smoke_path_filter_covers_its_shared_inputs() {
        let entries = path_filter(&workflow("desktop-smoke.yml"));
        for required in [
            "packages/brink-desktop/**",
            "pnpm-lock.yaml",
            "Cargo.toml",
            "Cargo.lock",
            "clippy.toml",
            "rust-toolchain.toml",
            // #2488/#2522: `deny.toml` is the policy the `cargo-deny
            // (src-tauri)` step resolves AND the file
            // `deny_toml_admits_mpl_for_the_transitive_tauri_dependencies`
            // parses, so a PR editing only it must still trigger this lane.
            "deny.toml",
            ".github/workflows/ci.yml",
            ".github/workflows/desktop-smoke.yml",
            // #2504: the individual entries above are not enough — a
            // reordered npm-release.yml, or a brand-new workflow file
            // adding a `pnpm install --frozen-lockfile` lane, would
            // otherwise trigger this lane only on the post-merge push to
            // `main`. See `every_pnpm_install_lane_builds_wasm_first_in_the_same_job`.
            ".github/workflows/**",
            // The composite action the wasm lanes share, and the script its
            // cache key comes from: `install_order_commands` below reads the
            // first, and a wrong hash from the second serves this lane a
            // stale wasm.
            ".github/actions/**",
            "scripts/wasm-inputs.mjs",
        ] {
            assert!(
                entries.iter().any(|entry| entry == required),
                "desktop-smoke.yml's pull_request path filter should list {required:?}; \
                 it lists {entries:?}"
            );
        }
        assert!(
            !entries.iter().any(|entry| entry == "crates/brink-cli/**"),
            "desktop-smoke.yml's pull_request path filter should NOT list \
             \"crates/brink-cli/**\" (#2477): the sidecar is gone, so nothing left in \
             this lane reads brink-cli source — re-adding the entry without also \
             restoring something that does would just resurrect the dead-weight trigger \
             this test guards against"
        );
    }

    /// The entries of the `paths:` filter nested under `pull_request:`,
    /// specifically. `path_filter` alone returns the FIRST `paths:` block
    /// found in the file — which, in `desktop-bundle-smoke.yml` since
    /// #2716, is `push`'s (declared first in `on:`), not `pull_request`'s.
    /// Slicing the workflow text from the `pull_request:` trigger line
    /// onward makes ITS `paths:` block the first one `path_filter` finds.
    fn pull_request_path_filter(workflow: &str) -> Vec<String> {
        let idx = workflow
            .find("\n  pull_request:")
            .expect("workflow should have a top-level `pull_request:` trigger");
        path_filter(&workflow[idx..])
    }

    /// The entries of the `paths:` filter nested under `push:`, specifically
    /// — bounded to the slice between the `push:` and `pull_request:`
    /// trigger lines. A bare `path_filter(&contents)` reads whichever
    /// `paths:` block happens to appear FIRST in the file, which is only
    /// `push`'s by coincidence of `on:` ordering: delete `push`'s `paths:`
    /// block (the exact regression #2716 fixed) and the first block in the
    /// file becomes `pull_request`'s instead, so an unbounded read would
    /// silently return `pull_request`'s list for BOTH triggers — the
    /// mismatch test below would then compare a list to itself and pass
    /// even though the fix had been reverted. Bounding the read positionally
    /// to the `push:`..`pull_request:` span closes that hole: if `push`
    /// carries no `paths:` filter in that span, this returns empty rather
    /// than borrowing `pull_request`'s.
    fn push_path_filter(workflow: &str) -> Vec<String> {
        let push_idx = workflow
            .find("\n  push:")
            .expect("workflow should have a top-level `push:` trigger");
        let pull_request_idx = workflow
            .find("\n  pull_request:")
            .expect("workflow should have a top-level `pull_request:` trigger");
        assert!(
            push_idx < pull_request_idx,
            "expected `push:` to precede `pull_request:` in the `on:` block"
        );
        path_filter(&workflow[push_idx..pull_request_idx])
    }

    /// #2716: `desktop-bundle-smoke.yml`'s `push` trigger had NO `paths:`
    /// filter at all — every push to `main` re-ran the whole lane (the full
    /// `src-tauri` Tauri build graph plus two wasm builds) and re-saved its
    /// ~784 MB rust-cache entry
    /// (`Cache Size: ~784 MB (822197295 B)`, confirmed against a real run,
    /// job 95324823667), against ci.yml's shared 10 GB repo-wide cache
    /// quota, regardless of whether the push touched anything this lane
    /// exercises. The fix mirrors `pull_request`'s own `paths:` list onto
    /// `push`. This test is what keeps that mirror honest going forward.
    /// Both sides use a positionally-bounded reader (`push_path_filter` /
    /// `pull_request_path_filter`), not bare `path_filter`: a bare
    /// `path_filter(&contents)` reads whichever `paths:` block appears
    /// FIRST in the file, which only happens to be `push`'s today because
    /// `push:` precedes `pull_request:` under `on:`. Delete `push`'s
    /// `paths:` block entirely (the exact regression this test guards
    /// against) or reorder the two triggers, and an unbounded read would
    /// silently fall through to `pull_request`'s block for BOTH sides —
    /// `assert_eq!` would then compare a list to itself and pass, and
    /// `!push_paths.is_empty()` would pass too, even though the fix had
    /// been reverted.
    #[test]
    fn desktop_bundle_smoke_push_and_pull_request_paths_match() {
        let contents = workflow("desktop-bundle-smoke.yml");
        let push_paths = push_path_filter(&contents);
        let pull_request_paths = pull_request_path_filter(&contents);
        assert!(
            !push_paths.is_empty(),
            "desktop-bundle-smoke.yml's push trigger should carry a real paths filter (#2716); \
             an empty filter here would mean path_filter's parsing broke, not that the fix \
             was reverted on purpose"
        );
        assert_eq!(
            push_paths, pull_request_paths,
            "desktop-bundle-smoke.yml's push and pull_request paths filters must stay \
             identical (#2716) — push: {push_paths:?}, pull_request: {pull_request_paths:?}. \
             If one legitimately needs a new entry the other doesn't, that's a deliberate \
             design change this test should be updated to reflect explicitly, not a silent \
             drift"
        );
    }

    /// Negative case for the tautology `desktop_bundle_smoke_push_and_pull_request_paths_match`
    /// guards against: over a synthetic workflow with `push`'s `paths:`
    /// block removed entirely, `push_path_filter` must report empty rather
    /// than silently borrowing `pull_request`'s block. A bare
    /// `path_filter(&contents)` would NOT catch this — with `push`'s block
    /// gone, `pull_request`'s becomes the first (and only) `paths:` block in
    /// the file, so the unbounded reader would return it for both sides and
    /// the drift test above would pass on a reverted fix.
    #[test]
    fn push_path_filter_is_empty_when_push_has_no_paths_block() {
        let synthetic = "\
name: Synthetic
on:
  push:
    branches: [main]
  pull_request:
    paths:
      - \"packages/brink-desktop/**\"
      - \"pnpm-lock.yaml\"
";
        assert!(
            push_path_filter(synthetic).is_empty(),
            "push_path_filter should report empty when push's own paths: block is missing, \
             not fall through to pull_request's block"
        );
    }

    /// Each check in the smoke lane must stay non-blocking for its SIBLINGS
    /// (`!cancelled()`, so a clippy failure cannot hide a failing test)
    /// while still being gated on the SETUP steps it depends on. A bare
    /// `!cancelled()` overrides the implicit `success()` for a failed
    /// prerequisite too, which let a dying `pnpm/action-setup` take four
    /// dependent steps down with it and bury the root cause in cascade
    /// noise (2026-08-13 finding).
    ///
    /// A condition can quote a prerequisite id that no longer names any
    /// step (e.g. a renamed or `id:`-stripped setup step): `steps.<id>`
    /// then resolves to null at runtime, `.outcome` reads as the empty
    /// string, and the guard is simply always false — the step silently
    /// never runs while the lane stays green, the exact "ran nothing but
    /// reported success" class this PR closes for the cascade case. So
    /// beyond checking the `if:` text, this also checks every prerequisite
    /// named above still occurs as some step's real `id:` in the workflow.
    #[test]
    fn desktop_smoke_gates_dependent_steps_on_setup_success() {
        let steps = steps_with_conditions(&workflow("desktop-smoke.yml"));
        let known_ids: std::collections::BTreeSet<&str> = steps
            .iter()
            .map(|(_, id, _)| id.as_str())
            .filter(|id| !id.is_empty())
            .collect();
        let dependants: [(&str, &[&str]); 8] = [
            ("cargo check (src-tauri)", &["linux_deps"]),
            ("Clippy (src-tauri)", &["linux_deps"]),
            ("cargo test (src-tauri)", &["linux_deps"]),
            // The step that makes the comment below's claim ("itself gated
            // on `pnpm_install`") true in the first place — without this
            // entry nothing asserted `check_wasm_pkg`'s own `if:` at all.
            (
                "Verify wasm package link (check-wasm-pkg)",
                &["pnpm_install"],
            ),
            // `check_wasm_pkg`, not `pnpm_install` (#2514): `pnpm install
            // --frozen-lockfile`'s own exit code is the lying signal #2479
            // named, so gating on `steps.pnpm_install.outcome` alone would
            // let these two steps run over a silently-broken `file:` link.
            // `check_wasm_pkg` (`pnpm run check:wasm-pkg`) independently
            // verifies the resolved link and is itself gated on
            // `pnpm_install`, so both prerequisites are still covered
            // transitively.
            (
                "Typecheck (tsc --noEmit)",
                &["wasm_build", "check_wasm_pkg"],
            ),
            ("pnpm build", &["wasm_build", "check_wasm_pkg"]),
            // Format check needs nothing but the runner's toolchain and the
            // checkout: `actions/checkout` has no `id` to gate the other
            // steps on, but Format check's own `working-directory` does not
            // exist without it, so it stays gated on the checkout alone.
            ("Format check (src-tauri)", &["checkout"]),
            // Same shape (#2470): the audit reads manifests and lockfiles
            // out of the working tree and resolves metadata only, so it too
            // needs the checkout and nothing else.
            ("cargo-deny (src-tauri)", &["checkout"]),
        ];
        for (name, prerequisites) in dependants {
            let step = steps.iter().find(|(step_name, _, _)| step_name == name);
            assert!(
                step.is_some(),
                "desktop-smoke.yml should still have a step named {name:?}"
            );
            let (_, _, condition) = step.expect("just asserted the step exists");
            assert!(
                condition.contains("!cancelled()"),
                "{name:?} should stay non-blocking for its sibling checks"
            );
            for prerequisite in prerequisites {
                let guard = format!("steps.{prerequisite}.outcome == 'success'");
                assert!(
                    condition.contains(&guard),
                    "{name:?} depends on the {prerequisite:?} setup step, so its `if` \
                     should contain {guard:?}; it is {condition:?}"
                );
                assert!(
                    known_ids.contains(prerequisite),
                    "{name:?}'s `if` names {prerequisite:?} as a prerequisite, but no step \
                     in desktop-smoke.yml declares `id: {prerequisite}` — the guard would \
                     always read as false at runtime"
                );
            }
        }
    }

    /// The trimmed lines of one named step, from its `- name:` header up to
    /// the next step, so a `with:` value can be checked against the step it
    /// actually belongs to rather than merely "occurs somewhere in the
    /// file".
    fn step_block(workflow: &str, name: &str) -> Vec<String> {
        let header = format!("- name: {name}");
        let mut out = Vec::new();
        let mut inside = false;
        for line in workflow.lines() {
            let trimmed = line.trim();
            if trimmed == header {
                inside = true;
            } else if inside {
                if trimmed.starts_with("- name: ") || trimmed.starts_with("- uses: ") {
                    break;
                }
                out.push(trimmed.to_owned());
            }
        }
        out
    }

    /// Both desktop lanes install the same packages through
    /// `.github/actions/apt-packages`, whose cache key includes the list. If
    /// the lists drift, `desktop-bundle-smoke.yml` loses the entry that
    /// `desktop-smoke.yml` saves on every push to `main`, and goes back to
    /// downloading from a mirror that has taken 41 minutes.
    #[test]
    fn the_desktop_smoke_lanes_share_one_apt_cache() {
        const STEP: &str = "Install Linux dependencies (Tauri)";
        let packages = |file: &str| -> std::collections::BTreeSet<String> {
            let block = step_block(&workflow(file), STEP);
            assert!(
                block.contains(&"uses: ./.github/actions/apt-packages".to_owned()),
                "{file}'s {STEP:?} step should use the cached apt action; it is {block:?}"
            );
            block
                .iter()
                .skip_while(|line| !line.starts_with("packages:"))
                .skip(1)
                .take_while(|line| !line.is_empty() && !line.starts_with('#'))
                .flat_map(|line| line.split_whitespace().map(str::to_owned))
                .collect()
        };
        let smoke = packages("desktop-smoke.yml");
        assert!(
            smoke.contains("libwebkit2gtk-4.1-dev"),
            "the package list should have been read from desktop-smoke.yml; got {smoke:?}"
        );
        assert_eq!(
            smoke,
            packages("desktop-bundle-smoke.yml"),
            "the two desktop lanes should install the same packages, so they share a cache"
        );
    }

    /// The commit SHA an `EmbarkStudios/cargo-deny-action` pin names, from
    /// whichever workflow line pins it.
    fn cargo_deny_action_pin(workflow: &str) -> Option<String> {
        workflow.lines().find_map(|line| {
            line.trim()
                .split_once("EmbarkStudios/cargo-deny-action@")
                .map(|(_, rest)| {
                    rest.split_whitespace()
                        .next()
                        .unwrap_or_default()
                        .to_owned()
                })
        })
    }

    /// #2470: `ci.yml`'s `cargo-deny` job runs `check` exactly ONCE, at the
    /// repo root. This crate is its own cargo workspace with its own
    /// `Cargo.lock` (451 `[[package]]` entries — the Tauri graph, which
    /// shares no resolution with the root lock), so until this step existed
    /// that whole graph received no RUSTSEC advisory check and no licence
    /// check at all. #2451's `dependency_versions_track_the_root_workspace`
    /// above closes a DIFFERENT hole across the same workspace fence
    /// (version drift, not audit coverage) and would stay green throughout.
    ///
    /// The step lives in this deliberately NON-required lane rather than in
    /// `ci.yml`'s required `cargo-deny` job because it cannot be a blocking
    /// gate yet: the first audit surfaced 22 real errors. The 2026-08-15
    /// maintainer ruling cleared the 5 MPL-2.0 `error[rejected]` findings
    /// (see `deny_toml_admits_mpl_for_the_transitive_tauri_dependencies`
    /// below), leaving 17: 16 unmaintained RUSTSEC advisories inherent to
    /// Tauri v2 on Linux, plus `error[unlicensed]` for this crate itself.
    /// NEITHER of those is ruled on. Accepting either class is a maintainer
    /// policy call, so the step still reports rather than blocks — see
    /// docs/desktop-shell-spec.md "Smoke-lane inputs and step gating".
    #[test]
    fn desktop_smoke_audits_the_src_tauri_dependency_graph() {
        let smoke = workflow("desktop-smoke.yml");
        let step = step_block(&smoke, "cargo-deny (src-tauri)");
        assert!(
            !step.is_empty(),
            "desktop-smoke.yml should have a \"cargo-deny (src-tauri)\" step — ci.yml's \
             cargo-deny job runs `check` only at the repo root, so without this step \
             packages/brink-desktop/src-tauri/Cargo.lock gets no advisory or licence \
             audit anywhere in CI (#2470)"
        );

        // Pinned to the exact manifest, not merely "a manifest-path is
        // set": the action defaults this to `./Cargo.toml`, so a step that
        // dropped or mistyped the value would re-audit the ROOT graph that
        // ci.yml already covers and report a cheerful pass while this
        // crate's graph stayed unaudited.
        assert!(
            step.iter()
                .any(|line| line == "manifest-path: ./packages/brink-desktop/src-tauri/Cargo.toml"),
            "the cargo-deny (src-tauri) step should scope itself with \
             `manifest-path: ./packages/brink-desktop/src-tauri/Cargo.toml`; it reads {step:?}"
        );

        // `arguments` overrides the action's own `--all-features` default
        // wholesale, so the value has to carry it back, and `--locked` is
        // this lane's standing convention for every command that reads
        // src-tauri's committed lock. No `--config`: the pinned action's
        // image ships cargo-deny 0.19.8, where `--config` is a `check`
        // SUBCOMMAND flag, not a top-level one, and `action.yml` places
        // `arguments` BEFORE `command` on the assembled command line — so a
        // `--config` here is a clap parse failure (`error: unexpected
        // argument '--config' found`, exit 2) that `continue-on-error`
        // silently swallows, not the "explicit rather than relying on the
        // fallback" hardening it looks like. cargo-deny's own
        // `<cwd>/deny.toml` fallback already resolves to the root policy
        // without the flag, because the entrypoint's only `cd` is
        // subshelled and leaves cwd at the workspace root. Which flags are
        // legal in `arguments` vs `command-arguments` is a function of the
        // cargo-deny version baked into the pinned image (0.19.8 today) —
        // this assertion is the one place a future SHA bumper will read
        // that fact, so re-check it on every pin bump.
        assert!(
            step.iter()
                .any(|line| line == "arguments: --all-features --locked"),
            "the cargo-deny (src-tauri) step should pass \
             `arguments: --all-features --locked`; it reads {step:?}"
        );

        // Reporting, not blocking — see the doc comment. Removing this
        // while the remaining 17 findings stand turns the whole smoke lane
        // permanently red, which trains everyone to ignore the checks
        // beside it that DO pass today. The 2026-08-15 ruling settled the
        // MPL-2.0 licence class only; delete this assertion (and the spec
        // bullet) only together with a ruling on the 16 unmaintained
        // advisories and the `error[unlicensed]` finding.
        assert!(
            step.iter().any(|line| line == "continue-on-error: true"),
            "the cargo-deny (src-tauri) step should stay `continue-on-error: true` until \
             the unmaintained-advisory and error[unlicensed] findings are ruled on too \
             (the 2026-08-15 ruling covered only the MPL-2.0 crates), otherwise this \
             lane is permanently red; it reads {step:?}"
        );

        // One pin for both invocations. `desktop_smoke_path_filter_covers_\
        // its_shared_inputs` already puts ci.yml in this lane's path filter,
        // so the PR that bumps one pin is the PR this fails on.
        let smoke_pin = cargo_deny_action_pin(&smoke);
        let ci_pin = cargo_deny_action_pin(&workflow("ci.yml"));
        assert!(
            ci_pin.is_some(),
            "ci.yml should still pin EmbarkStudios/cargo-deny-action by SHA"
        );
        assert_eq!(
            smoke_pin, ci_pin,
            "both cargo-deny invocations should pin the same SHA-pinned action revision \
             (supply-chain hardening, docs/decision-log.md 2026-06-04), so the two audits \
             cannot drift onto different cargo-deny versions"
        );
    }

    /// The entries of the array assigned to `key` inside `deny.toml`'s
    /// `[licenses]` table — one raw line each (trimmed, blank and comment
    /// lines dropped, trailing comma removed). Hand-rolled rather than
    /// pulled in via a `toml` dev-dependency on purpose: this crate's
    /// `Cargo.lock` is the very artefact the audit under guard reads, so a
    /// test-only dependency added here would enlarge the graph it checks.
    fn licences_array(deny: &str, key: &str) -> Vec<String> {
        let opener = format!("{key} = [");
        let mut out = Vec::new();
        let mut inside_licenses = false;
        let mut inside_array = false;
        for line in deny.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if inside_array {
                if line.starts_with(']') {
                    inside_array = false;
                } else {
                    out.push(line.trim_end_matches(',').trim().to_owned());
                }
            } else if line.starts_with('[') {
                inside_licenses = line == "[licenses]";
            } else if inside_licenses && line == opener {
                inside_array = true;
            }
        }
        out
    }

    /// MAINTAINER RULING, 2026-08-15 — `docs/decision-log.md` "MPL-2.0
    /// admitted for the five transitive Tauri dependencies", and the
    /// `cargo-deny (src-tauri)` bullet of `docs/desktop-shell-spec.md`'s
    /// "Smoke-lane inputs and step gating".
    ///
    /// `deny.toml` is the policy file the `cargo-deny (src-tauri)` step
    /// above resolves (via cargo-deny's `<cwd>/deny.toml` fallback), so
    /// this crate's audit outcome is decided by a file outside this crate
    /// that nothing else here would notice changing. Before the ruling the
    /// audit reported 22 errors, five of them `error[rejected]` for the
    /// MPL-2.0 crates named below; after it, 17 (verified by running the
    /// step's exact invocation against cargo-deny 0.19.8, the version the
    /// pinned action image ships).
    ///
    /// The crate names and the `MPL-2.0` expression are asserted as the
    /// exact strings cargo-deny matches on, not merely as "an `exceptions`
    /// key exists": a typo in either silently restores the five rejections,
    /// and `continue-on-error: true` would keep the lane green while it
    /// happened.
    ///
    /// The second assertion is a PRESERVATION guard and is expected to be
    /// green both before and after the ruling — it is not vacuous, because
    /// it is the one thing pinning the ruling's *mechanism*: adding
    /// "MPL-2.0" to the blanket `allow` list would also silence all five
    /// findings, and would equally admit copyleft for every other crate in
    /// both governed graphs. The ruling covers five crates, not a licence.
    #[test]
    fn deny_toml_admits_mpl_for_the_transitive_tauri_dependencies() {
        const MPL: &str = "MPL-2.0";

        let deny_path = repo_root().join("deny.toml");
        assert!(
            deny_path.is_file(),
            "the repo-root deny.toml is the policy this crate's cargo-deny step resolves, \
             expected at {deny_path:?}"
        );
        let deny = std::fs::read_to_string(&deny_path).expect("just asserted this file exists");

        let allowed_for = format!("allow = [\"{MPL}\"]");
        let mut admitted: Vec<String> = licences_array(&deny, "exceptions")
            .iter()
            .filter(|entry| entry.contains(&allowed_for))
            .filter_map(|entry| {
                entry
                    .split_once("crate = \"")
                    .and_then(|(_, rest)| rest.split_once('"'))
                    .map(|(name, _)| name.to_owned())
            })
            .collect();
        admitted.sort();
        let admitted: Vec<&str> = admitted.iter().map(String::as_str).collect();

        assert_eq!(
            admitted,
            [
                "colored",
                "cssparser",
                "cssparser-macros",
                "dtoa-short",
                "option-ext",
                "selectors"
            ],
            "deny.toml's [licenses] exceptions should admit {MPL} for exactly the six \
             crates the two rulings name. FIVE from 2026-08-15, unavoidable transitively \
             through Tauri (selectors/cssparser/cssparser-macros/dtoa-short via dom_query \
             under tauri-utils and wry; option-ext via dirs-sys -> dirs under tauri, \
             tauri-build and wry). ONE from 2026-08-28 — `colored`, via burn under \
             harper-core, the prose checker's engine (#3207) — ruled separately because \
             it arrives through a dependency this project CHOSE rather than a framework \
             it was already committed to. A SEVENTH MPL crate appearing here is outside \
             both rulings and needs its own."
        );

        // Precondition, or the assertion below fails OPEN: `licences_array`
        // only recognises a MULTI-LINE `allow = [` block, so a legal
        // reformat collapsing that array to one line makes it return an
        // empty vec and the `!any(...)` check vacuously true — while
        // cargo-deny happily accepts the reformatted file with MPL-2.0
        // blanket-allowed and the per-crate exceptions doing nothing. Pin
        // that the parser actually found the list before trusting its
        // contents.
        let blanket = licences_array(&deny, "allow");
        assert!(
            blanket.iter().any(|entry| unquote(entry) == "MIT"),
            "expected to parse deny.toml's multi-line [licenses] allow list (it should \
             still contain \"MIT\"); an inlined or reformatted array would make the \
             check below vacuous. It parsed as {blanket:?}"
        );

        assert!(
            !blanket.iter().any(|entry| unquote(entry) == MPL),
            "{MPL} should stay OUT of deny.toml's blanket [licenses] allow list — the \
             2026-08-15 ruling admits it per-crate via `exceptions`, which is the \
             narrowest mechanism cargo-deny offers. Allowing it graph-wide would admit \
             copyleft for every crate in BOTH workspaces this policy governs, including \
             the root one that is 100% permissive today."
        );
    }

    /// The doc half of #2617. CLAUDE.md's "Key commands" block is where
    /// every contributor and agent learns how to run this crate's gate, and
    /// the point is that the command printed there is TRUE as written — no
    /// unstated prerequisite step, nothing to hand-stub first. #2617 got it
    /// there by staging a stub sidecar from `build.rs`; Stage 1 of
    /// `docs/desktop-ota-spec.md` got it there for good, by removing the
    /// `bundle.externalBin` entry that created the prerequisite.
    ///
    /// Asserted from this side of the fence deliberately: CLAUDE.md is not
    /// in any cargo workspace and nothing else in the repo checks that its
    /// desktop command still matches what this crate does.
    #[test]
    fn claude_md_documents_the_desktop_gate_this_crate_actually_runs() {
        let path = repo_root().join("CLAUDE.md");
        assert!(path.is_file(), "CLAUDE.md should exist at {path:?}");
        let claude_md = std::fs::read_to_string(&path).expect("just asserted CLAUDE.md exists");

        assert!(
            claude_md
                .lines()
                .any(|line| line.trim() == "cd packages/brink-desktop/src-tauri && cargo test"),
            "CLAUDE.md's \"Key commands\" should still document `cd \
             packages/brink-desktop/src-tauri && cargo test` verbatim as the desktop gate. \
             If that command has grown a prerequisite again, the fix is to make the \
             prerequisite unnecessary (#2617 did it for the sidecar by staging a stub \
             from build.rs; Stage 1 of docs/desktop-ota-spec.md removed the sidecar and \
             the stub with it), not to document a caveat — a doc describing a working \
             command is worth more than one describing a workaround"
        );
    }

    /// This crate's own `tauri.conf.json`.
    fn tauri_conf() -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tauri.conf.json");
        assert!(path.is_file(), "tauri.conf.json should exist at {path:?}");
        std::fs::read_to_string(&path).expect("just asserted tauri.conf.json exists")
    }

    /// The app's version must be one number, not three that happen to agree.
    ///
    /// `tauri.conf.json` is what the built binary reports and what the
    /// updater compares against a manifest. `Cargo.toml` and `package.json`
    /// carry their own copies. Once an update channel exists, a disagreement
    /// between the shipped version and the version a release advertises is
    /// not a cosmetic wrong string — it is a permanent update loop: the app
    /// fetches the newer version, relaunches still reporting the old one,
    /// and finds the same update again, on every launch, for every user.
    ///
    /// `desktop-release.yml` checks the git tag against `tauri.conf.json` at
    /// release time. This catches the same class one step earlier — when the
    /// three files drift apart in an ordinary commit, long before anyone
    /// tags — which is when it is still free to fix.
    #[test]
    fn the_three_version_declarations_agree() {
        let conf: serde_json::Value =
            serde_json::from_str(&tauri_conf()).expect("tauri.conf.json should be valid JSON");
        let conf_version = conf["version"]
            .as_str()
            .expect("tauri.conf.json should declare a version");

        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let cargo_toml = std::fs::read_to_string(manifest_dir.join("Cargo.toml"))
            .expect("src-tauri/Cargo.toml should be readable");
        let cargo_version = cargo_toml
            .lines()
            .find_map(|line| line.strip_prefix("version = "))
            .map(|v| v.trim().trim_matches('"'))
            .expect("src-tauri/Cargo.toml should declare a version");

        let pkg_path = manifest_dir.join("../package.json");
        let pkg_raw = std::fs::read_to_string(&pkg_path)
            .expect("packages/brink-desktop/package.json should be readable");
        let pkg: serde_json::Value =
            serde_json::from_str(&pkg_raw).expect("package.json should be valid JSON");
        let pkg_version = pkg["version"]
            .as_str()
            .expect("package.json should declare a version");

        assert_eq!(
            conf_version, cargo_version,
            "tauri.conf.json says {conf_version} but src-tauri/Cargo.toml says {cargo_version}; \
             tauri.conf.json is the one the updater compares, so a release tagged to match \
             Cargo.toml would loop every installed app"
        );
        assert_eq!(
            conf_version, pkg_version,
            "tauri.conf.json says {conf_version} but package.json says {pkg_version}; bump all \
             three together"
        );
    }

    /// The updater endpoint must not ride the repo-wide "latest" release.
    ///
    /// The shipped app polls ONE fixed url forever, so whatever is baked in
    /// here is unfixable in the field — an app already installed keeps asking
    /// the old address. `releases/latest/download/...` looks right and is
    /// wrong: GitHub's "latest" is the newest release across the WHOLE repo,
    /// and this repo runs three independent release trains. npm and crates
    /// publish far more often than desktop does, so the first
    /// `@brink-lang/*` release after a desktop one moves that url to a
    /// release containing no `latest.json`.
    ///
    /// Tauri reads a 404 as "no update available", so the whole update
    /// channel would go quiet with no error surfacing anywhere — every
    /// installed copy stranded, and nothing to notice it by. That is why
    /// this is pinned by a test rather than left to review: the broken form
    /// is indistinguishable from the working one until months later.
    ///
    /// The manifest lives on the permanent `desktop-latest` alias release
    /// instead, re-uploaded by `desktop-release.yml` on every desktop
    /// release.
    #[test]
    fn updater_endpoint_does_not_depend_on_the_repo_wide_latest_release() {
        let conf = tauri_conf();
        let parsed: serde_json::Value =
            serde_json::from_str(&conf).expect("tauri.conf.json should be valid JSON");
        let endpoints = parsed["plugins"]["updater"]["endpoints"]
            .as_array()
            .expect("updater plugin should declare an endpoints array");
        assert!(
            !endpoints.is_empty(),
            "the updater declares no endpoints, so the app would never find an update"
        );
        for endpoint in endpoints {
            let url = endpoint.as_str().expect("each endpoint should be a string");
            assert!(
                !url.contains("/releases/latest/"),
                "updater endpoint {url} resolves through GitHub's repo-wide \"latest\" \
                 release, which this repo's npm and crates trains move out from under \
                 the desktop app; point it at the desktop-latest alias release instead"
            );
            assert!(
                url.starts_with("https://"),
                "updater endpoint {url} must be https — an update payload fetched over \
                 plaintext is one an attacker can swap before signature checking helps"
            );
        }
    }

    /// Every `.github/workflows/*.yml`/`*.yaml` file, sorted by name so the
    /// test's output order is stable. Enumerated from disk, not a
    /// hard-coded file list, so a brand-new workflow file is automatically
    /// in scope for `every_pnpm_install_lane_builds_wasm_first_in_the_same_job`
    /// below (#2504) — the same "don't hard-code the lane list" requirement
    /// its job enumeration meets too. Every workflow file in this repo
    /// uses `.yml` today (confirmed by directory listing), but GitHub
    /// Actions accepts `.yaml` too, so that extension is matched as well —
    /// otherwise a new workflow file saved as `.yaml` would enter this
    /// guard's blind spot by construction, silently, rather than by a
    /// deliberate exemption. Both compared case-insensitively per clippy's
    /// `case_sensitive_file_extension_comparisons`.
    fn workflow_files() -> Vec<String> {
        let dir = repo_root().join(".github/workflows");
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .expect("workflows dir should exist")
            .filter_map(std::result::Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| {
                Path::new(name).extension().is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("yml") || ext.eq_ignore_ascii_case("yaml")
                })
            })
            .collect();
        names.sort();
        assert!(
            !names.is_empty(),
            "expected at least one workflow file in {dir:?}"
        );
        names
    }

    /// Split a workflow's `jobs:` block into `(job_id, body)` pairs, in
    /// declaration order. Manual line-based parsing, not a real YAML parser
    /// — same approach as `path_filter`/`steps_with_conditions` above.
    /// Every workflow in this repo formats a job id at exactly two spaces
    /// of indent directly under the top-level `jobs:` key, with the job's
    /// own body (permissions, steps, …) indented four spaces or deeper —
    /// so "a line with exactly two leading spaces, no third, ending in
    /// `:`" unambiguously marks a new job among CODE lines. It is not
    /// unambiguous against comments, though: a two-space-indented `#`
    /// comment line that happens to end in a colon (ci.yml:122's
    /// "# ... dependency-graph build:", ci.yml:138's "#    two steps below
    /// close it without reversing the ruling:") matches the same shape, so
    /// comment lines are skipped before the header check runs.
    fn jobs(workflow: &str) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        let mut in_jobs = false;
        for line in workflow.lines() {
            if line == "jobs:" {
                in_jobs = true;
                continue;
            }
            if !in_jobs {
                continue;
            }
            if line.trim_start().starts_with('#') {
                continue;
            }
            let is_job_header = line.starts_with("  ")
                && !line.starts_with("   ")
                && line.trim_end().ends_with(':');
            if is_job_header {
                let id = line.trim().trim_end_matches(':').to_owned();
                out.push((id, String::new()));
                continue;
            }
            if let Some((_, body)) = out.last_mut() {
                body.push_str(line);
                body.push('\n');
            }
        }
        out
    }

    /// `jobs()`'s doc comment claims two leading spaces with no third,
    /// ending in `:`, "unambiguously marks a new job" — but two real
    /// comment lines in `ci.yml` match that exact shape today: line 122's
    /// "  # ... dependency-graph build:" and line 138's "  #    two steps
    /// below close it without reversing the ruling:". A GitHub Actions job
    /// id can never contain `#` (`^[a-zA-Z_][a-zA-Z0-9_-]*$`), so any
    /// parsed id containing one is a phantom job born from a
    /// misinterpreted comment, not a symptom the enumeration walk should
    /// tolerate silently — a phantom job sitting between a real wasm build
    /// step and its `pnpm install` would otherwise split that job in two
    /// and hand `every_pnpm_install_lane_builds_wasm_first_in_the_same_job`
    /// a wrong diagnosis instead of the real one.
    #[test]
    fn jobs_skips_comment_lines_that_look_like_headers() {
        let ids: Vec<String> = jobs(&workflow("ci.yml"))
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert!(
            !ids.iter().any(|id| id.contains('#')),
            "jobs() returned a phantom job parsed from a comment line (job ids can never \
             contain '#'); ids seen: {ids:?}"
        );
        assert_eq!(
            ids,
            vec![
                "plan".to_owned(),
                "studio-changeset-guard".to_owned(),
                "check".to_owned(),
                "inkjs-sanction".to_owned(),
                "wasm-test".to_owned(),
                "test".to_owned(),
                "test-bench-counters".to_owned(),
                "test-all-features".to_owned(),
                "static-checks".to_owned(),
                "deny".to_owned(),
                "fuzz".to_owned(),
                "determinism-law".to_owned(),
                "book".to_owned(),
                "gpui".to_owned(),
                "wasm".to_owned(),
                "frontend".to_owned(),
                "e2e".to_owned(),
                "e2e-gate".to_owned(),
            ],
            "expected exactly ci.yml's real job ids, in declaration order, with no \
             comment-derived phantom entries interleaved"
        );
    }

    /// The `run:` command(s) of every step in a job body, in order. Matches
    /// the compact `- run: <cmd>` form (a step with no `name:`/`id:`), the
    /// `run: <cmd>` form on its own line under a preceding `- name:
    /// ...`/`- uses: ...`, and — unlike an earlier version of this
    /// function — a `run: |` block scalar's continuation lines, one
    /// "command" per line, for as long as those lines stay indented deeper
    /// than the `run: |` line itself. Without that, a lane written as a
    /// `run: |` script (several already exist, e.g. the `mdbook test`
    /// step above) would hide every command it contains from both
    /// `every_pnpm_install_lane_builds_wasm_first_in_the_same_job`'s
    /// ordering check and its four-lane pin.
    ///
    /// A line whose trimmed form starts with `#` is always skipped —
    /// inside a block scalar that is a shell comment, not a command, and
    /// at any other point it is a YAML comment; several of this file's own
    /// pointer comments contain the literal string `pnpm install
    /// --frozen-lockfile` in prose (desktop-smoke.yml:32/184), which must
    /// not be mistaken for an executed step. A blank line is skipped too,
    /// without ending an in-progress block scalar, since multi-line
    /// scripts routinely contain blank lines for readability.
    fn run_commands(job_body: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut block_indent: Option<usize> = None;
        for line in job_body.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let indent = line.len() - line.trim_start().len();

            if let Some(run_indent) = block_indent {
                if indent > run_indent {
                    out.push(unquote(trimmed).to_owned());
                    continue;
                }
                block_indent = None;
            }

            if trimmed == "run: |" || trimmed == "- run: |" {
                block_indent = Some(indent);
                continue;
            }

            if let Some(cmd) = trimmed
                .strip_prefix("- run: ")
                .or_else(|| trimmed.strip_prefix("run: "))
            {
                out.push(unquote(cmd.trim()).to_owned());
            }
        }
        out
    }

    /// A `run: |` block scalar is common in this repo's own workflows
    /// (e.g. the `mdbook test (doctests)` step in `ci.yml`'s `book` job),
    /// so `run_commands` has to walk its continuation lines the same way
    /// it walks single-line `run:` steps — including staying inside the
    /// block across a blank line, and not mistaking a shell comment
    /// mentioning `pnpm install --frozen-lockfile` in prose for a real
    /// command.
    #[test]
    fn run_commands_reads_block_scalar_continuation_lines() {
        let job_body = concat!(
            "    - name: multi-line step\n",
            "      run: |\n",
            "        # pnpm install --frozen-lockfile is mentioned here only in prose\n",
            "        wasm-pack build crates/brink-web --target web --out-dir www/pkg\n",
            "\n",
            "        pnpm install --frozen-lockfile\n",
            "    - name: next step\n",
            "      run: echo done\n",
        );

        assert_eq!(
            run_commands(job_body),
            vec![
                "wasm-pack build crates/brink-web --target web --out-dir www/pkg".to_owned(),
                "pnpm install --frozen-lockfile".to_owned(),
                "echo done".to_owned(),
            ],
            "block-scalar continuation lines should be read as commands, in order, with the \
             shell comment line and the blank line both skipped without ending the block early"
        );
    }

    /// Every wasm-pack build command `scripts/check-wasm-pkg.mjs`'s
    /// `WASM_PACKAGES` registry names, composed exactly as the script
    /// composes them.
    ///
    /// Parsed rather than duplicated so the workflow guard and the install
    /// guard cannot disagree about which wasm outputs exist. This used to
    /// scan for the command as a string literal; #3505 made every entry's
    /// `buildCommand` derive from its `crateDir` through `buildCommandFor`,
    /// which left no literal to find and made this parse silently return
    /// nothing — caught only because the call site asserts a minimum count
    /// (the desktop-smoke lane went red on the first PR after it merged).
    /// Reading `crateDir` plus the template is the shape that survives
    /// either spelling: an entry cannot exist without its `crateDir`, and
    /// the template is the one place the command's flags live.
    fn registered_wasm_build_commands() -> Vec<String> {
        const NEEDLE: &str = "crateDir: \"";
        let registry = std::fs::read_to_string(repo_root().join("scripts/check-wasm-pkg.mjs"))
            .expect("scripts/check-wasm-pkg.mjs should be readable from the repo root");

        // Since #3505 every entry's `buildCommand` is DERIVED from its
        // `crateDir` through `buildCommandFor`, so the registry no longer
        // holds the command as a string literal. Read the two halves it does
        // hold — the template `buildCommandFor` returns, and each entry's
        // `crateDir: "…"` — and compose them the way the script does, so a
        // registered crate still cannot be forgotten here, and a change to
        // the template (a new flag, a new out-dir) reaches this guard too.
        let template = registry
            .lines()
            .find_map(|line| line.trim().strip_prefix("return `")?.strip_suffix("`;"))
            .expect(
                "scripts/check-wasm-pkg.mjs's buildCommandFor should return one backtick template",
            );
        assert!(
            template.contains("${crateDir}"),
            "buildCommandFor's template must interpolate `${{crateDir}}`, got {template:?}"
        );

        let mut commands: Vec<String> = Vec::new();
        let mut rest = registry.as_str();
        while let Some(at) = rest.find(NEEDLE) {
            let from = &rest[at + NEEDLE.len()..];
            // The literal ends at its closing quote; a path never contains one.
            if let Some(end) = from.find('"') {
                let command = template.replace("${crateDir}", from[..end].trim());
                if !commands.contains(&command) {
                    commands.push(command);
                }
            }
            rest = from;
        }
        commands
    }

    /// A job's shell commands in order, with each `uses:` of the
    /// `wasm-packages` composite action replaced by the commands that action
    /// itself runs.
    ///
    /// Read from the action file rather than taken on trust: a lane using the
    /// action satisfies the ordering guard below only because the action
    /// really contains every registered build, so dropping one there, or
    /// registering a third crate without adding it, fails every lane that
    /// relies on it.
    fn install_order_commands(job_body: &str) -> Vec<String> {
        const ACTION: &str = "./.github/actions/wasm-packages";
        let action =
            std::fs::read_to_string(repo_root().join(".github/actions/wasm-packages/action.yml"))
                .expect("the wasm-packages composite action should be readable");
        let builds = run_commands(&action);

        let mut expanded = String::new();
        for line in job_body.lines() {
            let trimmed = line.trim();
            let used = trimmed
                .strip_prefix("- uses: ")
                .or_else(|| trimmed.strip_prefix("uses: "));
            if used == Some(ACTION) {
                for command in &builds {
                    expanded.push_str("        run: ");
                    expanded.push_str(command);
                    expanded.push('\n');
                }
            } else {
                expanded.push_str(line);
                expanded.push('\n');
            }
        }
        run_commands(&expanded)
    }

    /// The expansion has to keep the action's position: a lane that installs
    /// first and restores the wasm afterwards is exactly the #2479 ordering
    /// bug, and must not pass because the action appears somewhere in it.
    #[test]
    fn install_order_commands_puts_the_action_where_the_job_uses_it() {
        let position = |commands: &[String], prefix: &str| {
            commands
                .iter()
                .position(|c| c.starts_with(prefix))
                .expect("both commands should be present in either order")
        };
        let action = "      - name: Wasm packages\n        uses: ./.github/actions/wasm-packages\n";
        let install = "      - run: pnpm install --frozen-lockfile\n";

        for build in registered_wasm_build_commands() {
            let good = install_order_commands(&format!("{action}{install}"));
            assert!(position(&good, &build) < position(&good, "pnpm install"));
            let bad = install_order_commands(&format!("{install}{action}"));
            assert!(position(&bad, &build) > position(&bad, "pnpm install"));
        }
    }

    /// What ships is built from source in the job that ships it. The cached
    /// wasm the test lanes share is keyed on its inputs, but a release must
    /// not depend on that key being right.
    #[test]
    fn release_lanes_do_not_ship_cached_wasm() {
        for file in [
            "npm-release.yml",
            "bundle-release.yml",
            "desktop-release.yml",
        ] {
            assert!(
                !workflow(file).contains(".github/actions/wasm-packages"),
                "{file} must run `wasm-pack build` itself rather than use the caching action"
            );
        }
    }

    /// #2504 (follow-up to #2479/#2492): nothing made the
    /// wasm-build-before-install ordering self-enforcing. All four `pnpm
    /// install --frozen-lockfile` lanes (`ci.yml`'s `frontend` and `e2e`
    /// jobs, `desktop-smoke.yml`, `npm-release.yml`) are correctly ordered
    /// today, but `pnpm install --frozen-lockfile`'s exit code is not
    /// trustworthy evidence the install happened when the `file:` link
    /// from `@brink-lang/web` to `crates/brink-web/www/pkg` is missing:
    /// depending on the pnpm 10.x resolved on the machine, it either exits
    /// 0 with the link silently unresolved (#2479's original pnpm) or
    /// exits non-zero while still writing nothing to `node_modules` at all
    /// (#2593, reproduced on pnpm 10.34.5 — confirmed by direct
    /// reproduction, scripts/check-wasm-pkg.mjs's header comment) — so a
    /// future reorder, or a new lane that adds the install step without
    /// the wasm build first, would re-open #2479 with no lane catching it
    /// either way.
    ///
    /// A lane satisfies this either by running the builds itself or by using
    /// the `wasm-packages` composite action, whose own commands
    /// `install_order_commands` substitutes in place.
    ///
    /// Enumerated from the workflow files themselves — every workflow file
    /// under `.github/workflows` via `workflow_files()`, every job in each
    /// via `jobs()` above — not a hard-coded list of the four known lanes,
    /// so a NEW workflow file or job cannot opt out of this guard just by
    /// not being named here. The ordering check below runs against every
    /// job this walk finds, with no per-lane allowlist. Installs are
    /// matched by `starts_with("pnpm install")`, not exact equality
    /// against the full `pnpm install --frozen-lockfile` string: the only
    /// `run:` commands anywhere in this tree that start with that prefix
    /// are today's four lanes (enumerated by grep across every workflow
    /// file), so this stays exact in practice while also catching a future
    /// lane written with extra flags (e.g. `pnpm install --frozen-lockfile
    /// --filter …`) that an exact match would silently miss.
    ///
    /// Two `install`-shaped steps exist outside these four lanes, both out
    /// of scope because neither carries a `file:` dependency on the
    /// wasm-pack output:
    /// - `ci.yml`'s `book` job runs a plain `npm install --no-audit
    ///   --no-fund` against `docs/book/ts-check`'s own lockfile — a
    ///   declared exemption, pinned by
    ///   `book_job_install_is_a_plain_npm_install_not_a_pnpm_lane` below so
    ///   a rename to `pnpm install --frozen-lockfile` cannot silently
    ///   escape this guard.
    /// - `benchmarks-inkjs.yml`'s `inkjs-gate` job runs `npm ci` against
    ///   its own `benchmarks/drivers/inkjs/package-lock.json`. Only the
    ///   `book` job gets a dedicated pin test: it lives in `ci.yml`,
    ///   alongside two of the four guarded lanes, so its exemption is the
    ///   one most easily mistaken for — or accidentally turned into — one
    ///   of them during review. `benchmarks-inkjs.yml`'s `npm ci` needs no
    ///   separate pin to get the same protection: the prefix match above
    ///   would catch a rename to any `pnpm install`-prefixed command there
    ///   too, and the exact four-lane list below rejects it just the same
    ///   as an unpinned fifth lane appearing anywhere else.
    #[test]
    fn every_pnpm_install_lane_builds_wasm_first_in_the_same_job() {
        const PNPM_INSTALL_PREFIX: &str = "pnpm install";

        // READ from scripts/check-wasm-pkg.mjs's WASM_PACKAGES rather than
        // restated here (#3208). There are two `file:`-linked wasm outputs
        // now, and the failure is per-LINK, not per-package: a lane missing
        // any one of them dies with `ENOENT ... scandir` on install, which is
        // exactly how brink-prose broke every frontend and e2e shard the
        // first time it shipped. A hardcoded prefix would have to be updated
        // by whoever adds the third — parsing the registry means they cannot
        // forget, because this test starts requiring the new build step the
        // moment it is registered.
        let wasm_build_prefixes = registered_wasm_build_commands();
        assert!(
            wasm_build_prefixes.len() >= 2,
            "expected to parse at least two build commands out of \
             scripts/check-wasm-pkg.mjs's WASM_PACKAGES; got {wasm_build_prefixes:?} — \
             if that registry moved or changed shape, this guard is silently checking \
             less than it claims"
        );

        let mut checked_jobs: Vec<String> = Vec::new();
        let mut pnpm_install_lanes: Vec<String> = Vec::new();

        for file in workflow_files() {
            let contents = workflow(&file);
            for (job_id, body) in jobs(&contents) {
                let lane = format!("{file}:{job_id}");
                checked_jobs.push(lane.clone());

                let commands = install_order_commands(&body);
                let Some(install_pos) = commands
                    .iter()
                    .position(|c| c.starts_with(PNPM_INSTALL_PREFIX))
                else {
                    continue;
                };
                pnpm_install_lanes.push(lane.clone());

                for prefix in &wasm_build_prefixes {
                    let wasm_pos = commands.iter().position(|c| c.starts_with(prefix));
                    assert!(
                        wasm_pos.is_some_and(|w| w < install_pos),
                        "{lane}'s job runs a `{PNPM_INSTALL_PREFIX}` command without a \
                         preceding `{prefix}` step in the SAME job — this re-opens #2479 \
                         (the install fails, or worse exits 0, when a file: link to a \
                         wasm-pack output silently failed to resolve); commands seen in \
                         order: {commands:?}"
                    );
                }
            }
        }

        // Enumeration transparency (house convention: state exactly which
        // workflow files and jobs were checked, not just the ones known in
        // advance): this must have walked more than just the pnpm-install
        // lanes (proof the walk covers every job in every workflow file,
        // not only the ones that happen to install), and the lanes found
        // must be exactly today's known set — so a new lane, correctly
        // ordered or not, cannot join silently: it has to be added here on
        // purpose.
        assert!(
            checked_jobs.len() > pnpm_install_lanes.len(),
            "expected to see jobs beyond just the pnpm-install lanes, proving this walked \
             every job in every workflow file rather than only the ones with an install \
             step; jobs seen: {checked_jobs:?}"
        );
        assert_eq!(
            pnpm_install_lanes,
            vec![
                // The OTA web-bundle channel (docs/desktop-ota-spec.md
                // Stage 2): builds and signs `dist/` with no cargo, no
                // `tauri build` and no codesign — that absence is the
                // feature. It still installs, and it still links both
                // wasm-pack outputs, so it is in scope here like any other.
                // Sorted first because `workflow_files()` walks the
                // directory alphabetically and `bundle-` precedes `ci`.
                "bundle-release.yml:bundle".to_owned(),
                "ci.yml:frontend".to_owned(),
                "ci.yml:e2e".to_owned(),
                // #2709: desktop-bundle-smoke.yml is the non-required real
                // `tauri build --debug --bundles deb` lane. Sorted between
                // ci.yml and desktop-smoke.yml because `workflow_files()`
                // walks the directory alphabetically.
                "desktop-bundle-smoke.yml:desktop-bundle-smoke".to_owned(),
                // D4 (docs/desktop-shell-spec.md): the tag-triggered official
                // build. Added deliberately, per this assertion's contract.
                "desktop-release.yml:build".to_owned(),
                "desktop-smoke.yml:desktop-smoke".to_owned(),
                "npm-release.yml:release".to_owned(),
            ],
            "expected exactly these seven jobs to run a `{PNPM_INSTALL_PREFIX}` command; a new \
             pnpm-install lane must both pass the ordering assertion above AND be added to \
             this list on purpose — that is what keeps a new lane from opting out of this \
             guard by simply existing"
        );
    }

    /// The exemption `every_pnpm_install_lane_builds_wasm_first_in_the_same_job`'s
    /// doc comment names: `ci.yml`'s `book` job's `npm install --no-audit
    /// --no-fund` is a different command, against a different lockfile
    /// (`docs/book/ts-check`, no `file:` dependency on the wasm-pack
    /// output), so it is correctly out of scope for the pnpm guard above.
    /// That guard already matches installs by `starts_with("pnpm
    /// install")`, so a rename of this step to any `pnpm install`-prefixed
    /// command would be caught there too (as an unpinned fifth lane,
    /// rejected by the exact four-lane list) — this test pins the fact
    /// directly anyway, as declared documentation of the exemption rather
    /// than this guard's only defence against it, matching the same
    /// prefix-matching strictness on its negative assertion below so
    /// neither side of the check is more lenient than the other.
    #[test]
    fn book_job_install_is_a_plain_npm_install_not_a_pnpm_lane() {
        let ci = workflow("ci.yml");
        let (_, body) = jobs(&ci)
            .into_iter()
            .find(|(id, _)| id == "book")
            .expect("ci.yml should still have a `book` job");
        let commands = run_commands(&body);

        assert!(
            commands
                .iter()
                .any(|c| c == "npm install --no-audit --no-fund"),
            "expected ci.yml's book job to run `npm install --no-audit --no-fund`; if this \
             changed to a `pnpm install`-prefixed command it now needs a `wasm-pack build \
             crates/brink-web` step before it and is no longer this guard's declared \
             exemption; commands seen: {commands:?}"
        );
        assert!(
            !commands.iter().any(|c| c.starts_with("pnpm install")),
            "ci.yml's book job now ALSO runs a `pnpm install`-prefixed command — it needs a \
             `wasm-pack build crates/brink-web` step before it like the other four lanes; \
             commands seen: {commands:?}"
        );
    }

    /// #2697 gap 1: GitHub Actions defaults a job's `timeout-minutes` to
    /// 360 when the workflow doesn't set one — a wedged fetch or a hung
    /// test then burns a full runner-hour before Actions itself kills it,
    /// silently: a red step with a six-hour-old timestamp, not the loud,
    /// fast failure a CI gate exists to give. Re-counted directly against
    /// the tree for this fix (not taken from the issue, which called the
    /// count "second-hand" and asked for a fresh one): **31 jobs** across
    /// the repo's 12 `.github/workflows/*.yml` files, of which only 4
    /// already set one before this PR (`ci.yml`'s `fuzz` and
    /// `determinism-law`, `desktop-smoke.yml`'s `desktop-smoke`,
    /// `fresh-environment.yml`'s `fresh-environment`) — the issue's "~4 of
    /// ~65" was in the right ballpark for the "~4 already set" half; the
    /// "~65" half over-counts because it is not this walk's unit (see
    /// below).
    ///
    /// Mirrors `every_pnpm_install_lane_builds_wasm_first_in_the_same_job`
    /// above: enumerated from disk via `workflow_files()`/`jobs()`, not a
    /// hard-coded lane list, so a NEW job is in scope for this guard the
    /// moment it lands. "Job" here means one YAML entry under a workflow's
    /// `jobs:` key — `e2e`'s 4-way `matrix.shard` fan-out and
    /// `determinism-law`'s 1-entry `matrix.seed` fan-out are each ONE job
    /// definition even though GitHub renders them as several runs; a
    /// `timeout-minutes` set on the job definition bounds every one of its
    /// matrix-expanded runs identically, so counting matrix legs
    /// separately would not change what this guard needs to assert.
    ///
    /// ONE narrow allowlist, not a repo-wide one: `release.yml`'s five jobs
    /// (`plan`, `build-local-artifacts`, `build-global-artifacts`, `host`,
    /// `announce`) are `cargo-dist`-AUTOGENERATED — see this file's own
    /// header ("This file was autogenerated by dist") and
    /// release-plz.yml's "release.yml is cargo-dist-generated, house rule
    /// 5" comment. Hand-editing an autogenerated file fights the next
    /// `cargo dist generate` regeneration, which would either silently
    /// drop a hand-added `timeout-minutes` or merge-conflict with it.
    /// Every OTHER job without a preexisting `timeout-minutes` (22 of them)
    /// got a real, judgement-based value directly in the workflow file in
    /// this same PR instead of an allowlist entry: an allowlist that only
    /// grows is a ratchet backwards, and nothing about any of those 22 jobs
    /// is structurally special enough to justify one, the way
    /// cargo-dist-ownership is for these five.
    ///
    /// This allowlist is removable the moment EITHER becomes true: (a)
    /// cargo-dist's own template gains `timeout-minutes` support and a
    /// `cargo dist generate` regeneration picks it up, or (b) a maintainer
    /// decides hand-editing release.yml despite house rule 5 is acceptable
    /// for this one field. Until then it names exactly the five jobs it
    /// covers, pinned by exact-list equality below, so a SIXTH job escaping
    /// this guard by simply existing next to them is impossible — it would
    /// fail the allowlist-contents assertion, not merely go unnoticed.
    ///
    /// #2710 gap 1, checked directly against upstream rather than assumed:
    /// the cargo-dist version this workspace pins (`cargo-dist-version =
    /// "0.32.0"`, root `Cargo.toml`'s `[workspace.metadata.dist]`) ships a
    /// `release.yml.j2` template (`cargo-dist/templates/ci/github/` in the
    /// `axodotdev/cargo-dist` repo, tag `v0.32.0`) with exactly ONE
    /// occurrence of the string "timeout" in the whole file: a conditional
    /// `timeout-minutes: {{{ step.timeout_minutes }}}` nested inside the
    /// `build-local-artifacts` job's per-step "custom build setup steps"
    /// loop, gated on `if step.timeout_minutes is not undefined`. That is
    /// STEP-level timeout support for a dist-config-supplied optional setup
    /// step — not a JOB-level `timeout-minutes:` on any of the five jobs
    /// this allowlist actually covers (`plan`, `build-local-artifacts`,
    /// `build-global-artifacts`, `host`, `announce` all still lack one in
    /// the upstream template itself). So as of this PR neither exit
    /// condition (a) nor (b) above holds: upstream does not yet support
    /// what would make this allowlist entry removable via regeneration.
    /// Re-check this comment (and the pinned version above) whenever
    /// `cargo-dist-version` bumps — this is a point-in-time finding, not a
    /// standing guarantee, and nothing here re-verifies it automatically.
    ///
    /// #2710 gap 2: an explicit ceiling, not just presence. A job could set
    /// `timeout-minutes: 4320` (3 days) and this guard would previously have
    /// passed it — the presence check alone caps nothing. `TIMEOUT_MINUTES_CEILING`
    /// below is 120 (2 hours), re-measured against this repo's real job
    /// durations for this PR (GitHub Actions API, 2026-08-17, `syynth/brink`)
    /// rather than trusted from the issue's own figures: `ci.yml`'s heaviest
    /// job ("Fuzz (smoke)", 30-minute cap) ran 7m32s in the most recent
    /// completed run (run 32002443794) — about 4x headroom under its own cap,
    /// consistent with the issue's "≥3.7x headroom" claim. The highest
    /// `timeout-minutes` actually set anywhere in the tree today is 60
    /// (`desktop-bundle-smoke.yml`, a real Tauri bundle build) — and that
    /// job's last five completed runs
    /// took 5.8/6.1/9.8/7.0/8.2 minutes, i.e. ≥6x headroom under its own cap.
    /// 120 sits at 2x the highest cap this repo has ever needed, leaving room
    /// for a future legitimately-long lane without moving the ceiling, while
    /// still rejecting a multi-day value by more than an order of magnitude.
    ///
    /// SCOPE, read narrowly: this ceiling only rejects a `timeout-minutes`
    /// that is too HIGH. #2710's own motivating case for gap 2 was the
    /// opposite direction — a cap sitting BELOW typical runtime
    /// (release-plz's `release-pr` job capped at 15m while real runs took
    /// 17m04s/17m31s/13m34s, silently killing a job that was still doing
    /// real work) — and the issue's Ask #2 asked for a check that flags
    /// caps sitting below typical duration. That half is NOT implemented
    /// here: nothing in this guard reads any job's actual run history or
    /// compares it against that job's own `timeout-minutes`, so a lane
    /// whose cap sits below what it actually needs still passes this test
    /// silently. Building that would mean querying the Actions API for
    /// per-job run durations, which is a real design/cost call (a token,
    /// a data source, a staleness policy) left to the maintainer rather
    /// than guessed at here.
    #[test]
    fn every_workflow_job_sets_timeout_minutes() {
        const ALLOWLISTED_FILE: &str = "release.yml";
        const TIMEOUT_MINUTES_CEILING: u32 = 120;

        let mut checked_jobs: Vec<String> = Vec::new();
        let mut missing: Vec<String> = Vec::new();
        let mut allowlisted: Vec<String> = Vec::new();
        let mut too_high: Vec<String> = Vec::new();

        for file in workflow_files() {
            let contents = workflow(&file);
            for (job_id, body) in jobs(&contents) {
                let lane = format!("{file}:{job_id}");
                checked_jobs.push(lane.clone());

                // Job-level `timeout-minutes:` is indented exactly 4 spaces
                // in every workflow file in this repo (same convention
                // `is_job_header`/`run_commands` above rely on for
                // `permissions:`/`runs-on:`) — matched at that exact
                // indent so a `run: |` block scalar that happens to
                // contain the substring in prose is not mistaken for the
                // real key, the same discipline `run_commands` applies to
                // comment lines.
                let timeout_line = body.lines().find(|l| l.starts_with("    timeout-minutes:"));

                let Some(timeout_line) = timeout_line else {
                    if file == ALLOWLISTED_FILE {
                        allowlisted.push(lane);
                        continue;
                    }
                    missing.push(lane);
                    continue;
                };

                let value = timeout_line
                    .trim_start_matches("    timeout-minutes:")
                    .trim();
                // A value this guard cannot parse is exactly the kind of
                // thing it exists to catch, not something to skip past —
                // treat it as violating the ceiling rather than silently
                // passing an unrecognised format through. Keep the failure
                // message honest about which case it is: folding a parse
                // failure into `u32::MAX` would report a nonsense
                // "(4294967295m)" for something like `timeout-minutes: 30  #
                // comment` or a `${{ ... }}` expression, blaming the file
                // for a value it never set.
                match value.parse::<u32>() {
                    Ok(minutes) => {
                        if minutes > TIMEOUT_MINUTES_CEILING {
                            too_high.push(format!("{lane} ({minutes}m)"));
                        }
                    }
                    Err(_) => {
                        too_high.push(format!("{lane} (unparseable value {value:?})"));
                    }
                }
            }
        }

        assert!(
            missing.is_empty(),
            "these jobs inherit GitHub Actions' 360-minute default timeout instead of setting an \
             explicit `timeout-minutes` (#2697): {missing:?}. A wedged step there burns a full \
             runner-hour silently instead of failing loud and fast — give the job a real \
             `timeout-minutes` value based on what it actually does, or — ONLY if it is \
             release.yml — add it to this test's narrow cargo-dist allowlist with the same \
             justification as the other five entries."
        );

        assert!(
            too_high.is_empty(),
            "these jobs set a `timeout-minutes` above this guard's {TIMEOUT_MINUTES_CEILING}-minute \
             ceiling (#2710 gap 2): {too_high:?}. The ceiling exists so an absurd value (e.g. \
             4320 for 3 days) cannot pass this guard just by being present — every job's real \
             `timeout-minutes` in this tree today is 60 or less; if a job genuinely needs more \
             than {TIMEOUT_MINUTES_CEILING} minutes, raise the ceiling here with a fresh \
             measurement justifying it, don't just accept the job's own oversized value."
        );

        assert_eq!(
            allowlisted,
            vec![
                "release.yml:plan".to_owned(),
                "release.yml:build-local-artifacts".to_owned(),
                "release.yml:build-global-artifacts".to_owned(),
                "release.yml:host".to_owned(),
                "release.yml:announce".to_owned(),
            ],
            "expected exactly release.yml's five cargo-dist-autogenerated jobs to be the only \
             ones without an explicit timeout-minutes; a NEW unexplained entry here must not \
             slip in silently — either it belongs in this exact list with the same cargo-dist \
             justification, or it needs a real timeout-minutes value like every other job"
        );

        // Enumeration transparency (same house convention as the pnpm-install
        // guard above): this must have walked jobs beyond just the
        // allowlisted five, proving the walk covers every job in every
        // workflow file rather than only release.yml's.
        assert!(
            checked_jobs.len() > allowlisted.len(),
            "expected to see jobs beyond release.yml's allowlisted five, proving this walked \
             every job in every workflow file; jobs seen: {checked_jobs:?}"
        );
    }

    /// #2717: branch protection's required-checks list lives in GitHub
    /// SETTINGS, not in this repository — nothing under `.github/` or
    /// anywhere else in the tree contains it, and this crate's tests run
    /// with no GitHub API token wired in (a repo-admin-scoped token would be
    /// needed to read it, which is itself the open design/cost question the
    /// issue leaves to the maintainer). BE HONEST about what that means:
    /// **this test cannot see, and does not attempt to assert, GitHub's
    /// actual required-checks list stays free of these two lanes.** That
    /// half of the fence — a maintainer (or automation) adding
    /// `desktop-smoke` / `Desktop bundle smoke (tauri build --debug
    /// --bundles deb)` to required checks via the Settings UI — is
    /// UNTESTABLE from in-tree code today, exactly the class of gap #2610
    /// and #2613 warn against papering over with a guard whose docstring
    /// outruns its filter.
    ///
    /// What IS checkable in-tree, and what this test actually guards, is the
    /// documented invariant each lane already carries in its own workflow
    /// file: a comment naming its NON-REQUIRED standing and the ruling that
    /// backs it (#2346/#2402, "no required CI lane may grow a Tauri
    /// build"). #2714 added that comment to `desktop-bundle-smoke.yml`
    /// alongside `desktop-smoke.yml`'s preexisting one; this test is what
    /// stops either comment from being silently deleted or reworded past
    /// the point of naming the ruling, which is the smallest thing this
    /// tree CAN enforce until repo-admin API access lands.
    #[test]
    fn non_required_desktop_lanes_document_their_standing() {
        for file in ["desktop-smoke.yml", "desktop-bundle-smoke.yml"] {
            let contents = workflow(file);

            assert!(
                contents.contains("NON-REQUIRED"),
                "{file} should carry a comment naming its NON-REQUIRED standing (#2346/#2402) — \
                 this is the in-tree half of the fence keeping it out of branch protection's \
                 required-checks list; actual GitHub required-checks state is not readable from \
                 this tree (#2717) and is NOT what this assertion checks"
            );

            // Scoped to the SAME contiguous comment block the "NON-REQUIRED"
            // line lives in, not the whole file: a whole-file `contains`
            // check is satisfied by any unrelated later mention of both
            // issue numbers (e.g. desktop-bundle-smoke.yml's cargo-deny
            // licence-report comment also happens to say "#2402/#2346"), so
            // the header comment could be reworded to drop its citations
            // entirely and this test would still pass — exactly the
            // "docstring outruns its filter" class (#2610/#2613) this test
            // itself invokes.
            let block_opt = non_required_comment_block(&contents);
            assert!(
                block_opt.is_some(),
                "{file}: NON-REQUIRED line found but its comment block could not be extracted"
            );
            let block = block_opt.expect("just asserted above");
            assert!(
                block.contains("#2346") && block.contains("#2402"),
                "{file}'s NON-REQUIRED comment block should cite both rulings it stands on \
                 (#2346 and #2402) so the standing traces back to a real decision, not just an \
                 unattributed claim; block seen: {block:?}"
            );
        }
    }

    /// Returns the contiguous run of `#`-prefixed lines that contains the
    /// first line mentioning "NON-REQUIRED", extended upward and downward
    /// while lines keep starting with `#`. Used to scope the citation check
    /// above to the same comment block as the standing claim, rather than
    /// anywhere in the file.
    fn non_required_comment_block(contents: &str) -> Option<String> {
        let lines: Vec<&str> = contents.lines().collect();
        let anchor = lines.iter().position(|l| l.contains("NON-REQUIRED"))?;

        let mut start = anchor;
        while start > 0 && lines[start - 1].trim_start().starts_with('#') {
            start -= 1;
        }
        let mut end = anchor;
        while end + 1 < lines.len() && lines[end + 1].trim_start().starts_with('#') {
            end += 1;
        }

        Some(lines[start..=end].join("\n"))
    }

    #[test]
    fn resolve_rejects_escapes() {
        assert!(resolve("/tmp/proj", "../outside.ink").is_err());
        assert!(resolve("/tmp/proj", "/etc/passwd").is_err());
        assert!(resolve("/tmp/proj", "a/../../b.ink").is_err());
        assert!(resolve("/tmp/proj", "scenes/intro.brink").is_ok());
    }

    #[test]
    fn project_file_filter() {
        assert!(is_project_file(Path::new("a/story.brink")));
        assert!(is_project_file(Path::new("a/story.ink")));
        assert!(is_project_file(Path::new("brink.toml")));
        assert!(!is_project_file(Path::new("a/story.ink.json")));
        assert!(!is_project_file(Path::new("Cargo.toml")));
    }

    /// #3671: the watcher follows exactly the files the config names —
    /// wherever they sit inside the root, a skipped build folder included —
    /// and still nothing else that is not a project file, and nothing
    /// outside the root.
    #[test]
    fn the_watcher_follows_the_files_the_config_names_and_nothing_else() {
        let root = Path::new("/proj");
        let named: std::collections::BTreeSet<String> =
            ["build/host.json".to_owned(), "dist/host.json".to_owned()]
                .into_iter()
                .collect();
        assert_eq!(
            watch_key(root, Path::new("/proj/build/host.json"), &named).as_deref(),
            Some("build/host.json")
        );
        assert_eq!(
            watch_key(root, Path::new("/proj/dist/host.json"), &named).as_deref(),
            Some("dist/host.json"),
            "named, so followed even in a directory the listing skips"
        );
        assert_eq!(
            watch_key(root, Path::new("/proj/other.json"), &named),
            None,
            "JSON the config does not name stays unwatched"
        );
        assert_eq!(
            watch_key(root, Path::new("/elsewhere/build/host.json"), &named),
            None,
            "nothing outside the root"
        );
        assert_eq!(
            watch_key(root, Path::new("/proj/story.ink"), &named).as_deref(),
            Some("story.ink"),
            "project files as before"
        );
    }

    /// A config path that would leave the folder is never followed: the
    /// shell does not watch outside the opened folder (decision log
    /// 2026-10-09).
    #[test]
    fn a_config_file_outside_the_folder_is_refused() {
        for escaping in ["../build/host.json", "/abs/host.json", "a/../../x.json"] {
            assert!(resolve("", escaping).is_err(), "{escaping}");
        }
        assert!(resolve("", "build/host.json").is_ok());
    }

    /// `BundleLaunchInfo` is what the author is told at boot, and the
    /// rollback arm is the one that matters: a bundle that failed to boot
    /// has been deleted and the app is running OLDER code than the author
    /// installed. Reporting that as an ordinary launch would leave them
    /// debugging a fix that is no longer there.
    #[test]
    fn launch_info_reports_a_rollback_distinctly_from_a_normal_launch() {
        let embedded = BundleLaunchInfo::from(&bundles::LaunchOutcome::Embedded);
        assert_eq!(embedded.version, None);
        assert_eq!(embedded.rolled_back_from, None);

        let normal = BundleLaunchInfo::from(&bundles::LaunchOutcome::Bundle("0.7.1".into()));
        assert_eq!(normal.version.as_deref(), Some("0.7.1"));
        assert_eq!(
            normal.rolled_back_from, None,
            "an ordinary launch must not look like a rollback"
        );

        let reverted = BundleLaunchInfo::from(&bundles::LaunchOutcome::RolledBack {
            failed: "0.7.2".into(),
            now_serving: Some("0.7.1".into()),
        });
        assert_eq!(
            reverted.version.as_deref(),
            Some("0.7.1"),
            "version is what is RUNNING, not what failed"
        );
        assert_eq!(reverted.rolled_back_from.as_deref(), Some("0.7.2"));

        let to_floor = BundleLaunchInfo::from(&bundles::LaunchOutcome::RolledBack {
            failed: "0.7.1".into(),
            now_serving: None,
        });
        assert_eq!(
            to_floor.version, None,
            "the embedded floor reports no version"
        );
        assert_eq!(to_floor.rolled_back_from.as_deref(), Some("0.7.1"));
    }

    /// The main window must be built in `setup`, not by tauri.conf.json.
    ///
    /// `create: true` (the DEFAULT — so this regresses by deletion, not by
    /// an edit) makes Tauri open the config's window at startup on the
    /// built-in app URL, and `setup` then opens a SECOND one on the bundle
    /// protocol. Two windows, and the visible one serving embedded assets
    /// forever: OTA would silently never apply, which is precisely the
    /// quiet-failure class this repo keeps getting bitten by.
    #[test]
    fn the_main_window_is_created_in_setup_not_by_the_config() {
        let conf =
            std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tauri.conf.json"))
                .expect("tauri.conf.json should exist");
        let parsed: serde_json::Value =
            serde_json::from_str(&conf).expect("tauri.conf.json should be valid JSON");

        let window = parsed
            .get("app")
            .and_then(|a| a.get("windows"))
            .and_then(|w| w.get(0))
            .expect("tauri.conf.json should declare app.windows[0]");
        assert_eq!(
            window.get("create").and_then(serde_json::Value::as_bool),
            Some(false),
            "app.windows[0].create must stay false — src/lib.rs's setup builds \
             the window so production can point it at the {BUNDLE_SCHEME} \
             protocol while dev keeps devUrl (docs/desktop-ota-spec.md Stage 2)"
        );
        assert!(
            window.get("url").is_none(),
            "app.windows[0] must not pin a url: setup chooses it per environment"
        );
    }

    /// The desktop's OTA bundle descriptor.
    fn ota_bundle_descriptor() -> serde_json::Value {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("ota-bundle.json");
        assert!(path.is_file(), "ota-bundle.json should exist at {path:?}");
        let text = std::fs::read_to_string(&path).expect("just asserted it exists");
        serde_json::from_str(&text).expect("ota-bundle.json should be valid JSON")
    }

    /// `bundle_update_apply` must take nothing but the app handle.
    ///
    /// This is the property that makes splitting consent out of the install
    /// path safe, and it is one edit away from being lost: the obvious
    /// "improvement" is to pass the version (or url, or hash) that `check`
    /// just returned, so `apply` need not fetch twice. That hands a caller
    /// the ability to name a *particular* payload — and the caller is an
    /// OTA'd bundle's own JS, which is exactly the code an attacker who has
    /// compromised the channel would control.
    ///
    /// Re-fetching is the cost of not trusting the frontend. Pinned here
    /// rather than left to review, because the diff that breaks it looks
    /// like an optimisation.
    #[test]
    fn bundle_update_apply_accepts_no_caller_supplied_payload() {
        let source = include_str!("lib.rs");
        let signature = source
            .split_once("async fn bundle_update_apply(")
            .map(|(_, rest)| rest)
            .and_then(|rest| rest.split_once(')'))
            .map(|(params, _)| params.trim().to_owned())
            .expect("bundle_update_apply should still be declared in this file");

        assert_eq!(
            signature, "app: tauri::AppHandle",
            "bundle_update_apply grew a parameter. If it now takes a version, url, \
             hash or signature from the caller, the frontend can name which payload \
             gets installed — re-read the ⚠ note above bundle_update_check."
        );
    }

    /// The entry document must never be cached; everything else may be
    /// cached forever.
    ///
    /// This is the third of the three things that made Stage 2's activation
    /// a process restart, and the least visible: vite content-hashes every
    /// script, chunk, worker and asset, so those cannot go stale — a new
    /// bundle asks for different filenames. `index.html` keeps ONE fixed URL
    /// across every version, so a cached copy would keep pointing at the
    /// previous bundle's hashed entry and an activation would silently do
    /// nothing at all.
    ///
    /// Silently is the operative word, and it is why this is a test rather
    /// than a comment: the failure is a reload that appears to work.
    #[test]
    fn only_the_entry_document_is_served_uncacheable() {
        for path in ["", "/", "/index.html", "index.html", "/nested/page.html"] {
            assert_eq!(
                cache_control_for(path),
                "no-store",
                "entry document {path:?} must not be cached"
            );
        }

        for path in [
            "/assets/index-a1b2c3.js",
            "/assets/brink_web_bg-d4e5f6.wasm",
            "/assets/session-worker-990011.js",
            "/favicon.ico",
        ] {
            assert_eq!(
                cache_control_for(path),
                "public, max-age=31536000, immutable",
                "content-hashed asset {path:?} should be cacheable"
            );
        }
    }

    /// Every command name in this file's own `generate_handler!` list, sorted.
    ///
    /// Read out of the source as text rather than from a macro expansion:
    /// `generate_handler!` produces a closure, not a list this crate can
    /// introspect, and the alternative — a hand-kept second copy of the
    /// names — is the drift this guard exists to prevent.
    fn ipc_command_surface() -> Vec<String> {
        let source = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("src")
                .join("lib.rs"),
        )
        .expect("this crate's own lib.rs should be readable");

        let (_, after) = source
            .split_once("tauri::generate_handler![")
            .expect("run() should still register commands with tauri::generate_handler![");
        let (list, _) = after
            .split_once(']')
            .expect("the generate_handler! list should be closed");

        let mut names: Vec<String> = list
            .lines()
            .map(|line| line.trim().trim_end_matches(',').trim())
            .filter(|line| {
                !line.is_empty()
                    && !line.starts_with("//")
                    && line.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            })
            .map(str::to_owned)
            .collect();
        names.sort();
        names.dedup();
        assert!(
            names.len() > 10,
            "expected to parse the real command list, got {names:?}"
        );
        names
    }

    /// A stable fingerprint of the IPC surface.
    fn ipc_surface_fingerprint() -> String {
        use sha2::Digest as _;
        let joined = ipc_command_surface().join("\n");
        let digest = sha2::Sha256::digest(joined.as_bytes());
        digest.iter().take(8).fold(String::new(), |mut out, b| {
            use std::fmt::Write as _;
            let _ = write!(out, "{b:02x}");
            out
        })
    }

    /// ⚠ **This failing does not mean the fingerprint is wrong. It means
    /// `minShellVersion` has not been reconsidered.**
    ///
    /// `minShellVersion` is the only thing standing between an OTA'd bundle
    /// and a hard break: bundle JS that calls a `#[tauri::command]` the
    /// installed shell does not have fails with no recovery short of a
    /// rollback, and the manifest is the only place that can catch it
    /// (`docs/desktop-ota-spec.md` Stage 2).
    ///
    /// Deriving it automatically was considered and declined (RULED
    /// 2026-09-14): a fingerprint cannot tell an ADDED command
    /// (backward-compatible — old bundles never call it) from a REMOVED or
    /// RENAMED one (breaking), so an automatic bump would refuse bundles
    /// that are perfectly safe. So the value stays a judgement, and this
    /// guard only ensures the judgement is *made* — the failure is a red
    /// check on the author's machine rather than a broken app on someone
    /// else's.
    ///
    /// When it fires: decide whether the change removed or altered a command
    /// an existing bundle could call. If so, raise `minShellVersion` to the
    /// app version shipping this change. Either way, update
    /// `commandsFingerprint` in the same commit.
    #[test]
    fn min_shell_version_is_reconsidered_when_the_ipc_surface_changes() {
        let descriptor = ota_bundle_descriptor();
        let pinned = descriptor["commandsFingerprint"]
            .as_str()
            .expect("ota-bundle.json should declare commandsFingerprint");
        let actual = ipc_surface_fingerprint();

        assert_eq!(
            pinned,
            actual,
            "the IPC surface changed since minShellVersion was last judged against it.\n\
             Commands now: {:?}\n\
             DECIDE FIRST, then update the pin: did this remove or rename a command an \
             already-published bundle could call? If yes, raise minShellVersion in \
             packages/brink-desktop/ota-bundle.json to the app version shipping this \
             change. Adding a command is NOT breaking — old bundles never call it. \
             Then set commandsFingerprint to {actual:?}.",
            ipc_command_surface()
        );
    }

    /// The descriptor's own shape, so a typo there fails here rather than in
    /// a release job — and so `minShellVersion` cannot quietly exceed the
    /// app it ships with, which would refuse the bundle on every install
    /// including the newest.
    #[test]
    fn the_ota_descriptor_is_well_formed_and_installable() {
        let descriptor = ota_bundle_descriptor();

        let bundle_version = descriptor["version"]
            .as_str()
            .expect("ota-bundle.json should declare a version");
        assert!(
            semver::Version::parse(bundle_version).is_ok(),
            "bundle version {bundle_version:?} should be semver"
        );

        let min_shell = descriptor["minShellVersion"]
            .as_str()
            .expect("ota-bundle.json should declare minShellVersion");
        let min_shell =
            semver::Version::parse(min_shell).expect("minShellVersion should be semver");

        let conf: serde_json::Value =
            serde_json::from_str(&tauri_conf()).expect("tauri.conf.json should be valid JSON");
        let app_version = conf["version"]
            .as_str()
            .expect("tauri.conf.json should declare a version");
        let app_version =
            semver::Version::parse(app_version).expect("the app version should be semver");

        assert!(
            min_shell <= app_version,
            "minShellVersion ({min_shell}) exceeds the app version ({app_version}); this \
             bundle would be refused by every install, including one built from this \
             very commit"
        );
    }

    #[cfg(any(target_os = "macos", target_os = "ios", target_os = "android"))]
    #[test]
    fn opened_url_to_path_decodes_file_urls() {
        let url = tauri::Url::parse("file:///Users/ben/story/scenes/intro.brink")
            .expect("valid file URL");
        assert_eq!(
            opened_url_to_path(&url).expect("file URL should convert"),
            "/Users/ben/story/scenes/intro.brink"
        );
    }

    #[cfg(any(target_os = "macos", target_os = "ios", target_os = "android"))]
    #[test]
    fn opened_url_to_path_rejects_non_file_schemes() {
        let url = tauri::Url::parse("https://example.com/story.brink").expect("valid URL");
        assert!(opened_url_to_path(&url).is_none());
    }

    #[cfg(any(target_os = "macos", target_os = "ios", target_os = "android"))]
    #[test]
    fn take_pending_opens_drains_once_then_switches_to_live() {
        let state = PendingOpens(std::sync::Mutex::new(Some(vec!["/a/b.ink".to_owned()])));
        let taken = {
            state
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
                .unwrap_or_default()
        };
        assert_eq!(taken, vec!["/a/b.ink".to_owned()]);
        // A second take (mirrors `take_pending_opens` being invoked twice)
        // must come back empty, never re-deliver — the buffer is `None`
        // now, which is also the "frontend is ready, emit live" state.
        let second = state
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
            .unwrap_or_default();
        assert!(second.is_empty(), "{second:?}");
    }

    /// A fresh, uniquely-named scratch file path under the OS temp dir —
    /// same precedent as `crates/brink-cli/tests/*_cli.rs`'s `project_dir`.
    fn scratch_recents_file(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "brink-desktop-recents-{}-{tag}.json",
            std::process::id()
        ))
    }

    #[test]
    fn recents_after_push_dedups_by_path_moving_it_to_front() {
        let existing = vec!["/a".to_owned(), "/b".to_owned(), "/c".to_owned()];
        let after = recents_after_push(existing, "/b".to_owned(), 10);
        assert_eq!(
            after,
            vec!["/b".to_owned(), "/a".to_owned(), "/c".to_owned()]
        );
    }

    #[test]
    fn recents_after_push_prepends_new_path() {
        let existing = vec!["/a".to_owned()];
        let after = recents_after_push(existing, "/new".to_owned(), 10);
        assert_eq!(after, vec!["/new".to_owned(), "/a".to_owned()]);
    }

    #[test]
    fn recents_after_push_caps_the_list() {
        let existing: Vec<String> = (0..10).map(|i| format!("/p{i}")).collect();
        let after = recents_after_push(existing, "/new".to_owned(), 10);
        assert_eq!(after.len(), 10);
        assert_eq!(after[0], "/new");
        // The oldest entry ("/p9", pushed last of the original 10 so it
        // sits at the back before the new push) falls off the cap.
        assert!(!after.contains(&"/p9".to_owned()));
    }

    #[test]
    fn recents_after_prune_removes_only_the_named_path() {
        let existing = vec!["/a".to_owned(), "/b".to_owned(), "/c".to_owned()];
        let after = recents_after_prune(existing, "/b");
        assert_eq!(after, vec!["/a".to_owned(), "/c".to_owned()]);
    }

    #[test]
    fn recents_after_prune_is_a_no_op_for_an_absent_path() {
        let existing = vec!["/a".to_owned()];
        let after = recents_after_prune(existing, "/not-there");
        assert_eq!(after, vec!["/a".to_owned()]);
    }

    #[test]
    fn load_recents_missing_file_is_empty_not_an_error() {
        let path = scratch_recents_file("missing");
        let _ = std::fs::remove_file(&path); // ensure absent
        let loaded = load_recents(&path).expect("missing file loads as empty, not Err");
        assert_eq!(loaded, Vec::<String>::new());
    }

    #[test]
    fn save_then_load_recents_roundtrips() {
        let path = scratch_recents_file("roundtrip");
        let list = vec!["/one".to_owned(), "/two".to_owned()];
        save_recents(&path, &list).expect("save_recents should succeed on a temp path");
        let loaded = load_recents(&path).expect("load_recents should succeed right after save");
        let _ = std::fs::remove_file(&path);
        assert_eq!(loaded, list);
    }

    /// The `open-recent:{path}` menu-id contract (#2394 review): the
    /// producer (`build_menu`'s `format!`) and consumer
    /// (`on_menu_event`'s `strip_prefix`) must agree on the exact prefix,
    /// including for a Windows-drive-letter-shaped path whose own `:`
    /// could plausibly confuse a naive strip. This crate's cargo gates run
    /// only in the non-required `desktop-smoke.yml` lane
    /// (`docs/desktop-shell-spec.md` "Workspace placement"), so this test is
    /// the only thing guarding the two literals from drifting apart.
    #[test]
    fn open_recent_id_round_trips_posix_and_windows_paths() {
        for path in ["/Users/x/proj", r"C:\Users\x\proj"] {
            let id = format!("{OPEN_RECENT_ID_PREFIX}{path}");
            assert_eq!(id.strip_prefix(OPEN_RECENT_ID_PREFIX), Some(path));
        }
    }

    /// Every id `build_menu` mints must route somewhere. The menu itself
    /// cannot be built in a unit test (no app handle), so the id literals are
    /// the seam: this walks the ones the shell owns and asserts each lands on
    /// the action it is supposed to, catching the failure mode where a typo
    /// at one of the two sites ships an item that silently does nothing.
    #[test]
    fn every_shell_owned_menu_id_routes() {
        let cases: &[(&str, &str)] = &[
            ("new-project", "menu:new-project"),
            ("open-project", "menu:open-project"),
            ("close-project", "menu:close-project"),
            ("export-inkb", "menu:export-inkb"),
            ("export-xliff", "menu:export-xliff"),
            ("check-updates", "menu:check-updates"),
            ("view-font-increase", "menu:view-font-increase"),
            ("view-font-decrease", "menu:view-font-decrease"),
            ("view-font-reset", "menu:view-font-reset"),
            ("quit", "menu:quit"),
        ];
        for (id, event) in cases {
            assert_eq!(
                route_menu_event(id),
                MenuRoute::Emit {
                    name: event,
                    payload: None
                },
                "menu id {id} should forward as {event}"
            );
        }
    }

    /// The View → panel items are minted from `VIEW_PANELS`, so the table and
    /// the router have to agree on the prefix; the payload is the bare
    /// tool-window id the frontend turns into `view.toggle.<id>`.
    #[test]
    fn view_panel_ids_route_with_the_bare_tool_window_id() {
        for (id, _label) in VIEW_PANELS {
            let menu_id = format!("{VIEW_PANEL_ID_PREFIX}{id}");
            assert_eq!(
                route_menu_event(&menu_id),
                MenuRoute::Emit {
                    name: "menu:view-toggle",
                    payload: Some((*id).to_owned())
                }
            );
        }
    }

    /// The revert item must be handled IN THE SHELL, never forwarded to the
    /// webview.
    ///
    /// This is the one property the escape hatch has. `MenuRoute::Emit`
    /// would make it work only while the frontend is alive — that is, in
    /// exactly the cases where nobody needs it — and fail silently in the
    /// case it exists for. The tempting edit is to route it like every other
    /// menu item, which is why this is pinned rather than commented.
    #[test]
    fn reverting_a_bundle_is_handled_in_the_shell_not_forwarded_to_the_webview() {
        let route = route_menu_event("revert-bundle");
        assert_eq!(route, MenuRoute::RevertBundle);
        assert!(
            !matches!(route, MenuRoute::Emit { .. }),
            "a control that asks the webview to act cannot rescue a broken webview"
        );
    }

    #[test]
    fn help_ids_route_to_urls_and_unknown_ids_are_ignored() {
        assert_eq!(
            route_menu_event("help-docs"),
            MenuRoute::OpenUrl(HELP_DOCS_URL)
        );
        assert_eq!(
            route_menu_event("help-issues"),
            MenuRoute::OpenUrl(HELP_ISSUES_URL)
        );
        // A predefined item (Zoom, Minimize, Copy…) reaches the same closure;
        // it must fall through rather than match a prefix by accident.
        assert_eq!(route_menu_event("nothing-we-mint"), MenuRoute::Ignore);
    }

    #[test]
    fn load_recents_self_heals_on_corrupt_json() {
        let path = scratch_recents_file("corrupt");
        std::fs::write(&path, "not json").expect("writing the fixture file should succeed");
        let loaded = load_recents(&path).expect("corrupt json self-heals rather than erroring");
        let _ = std::fs::remove_file(&path);
        assert_eq!(loaded, Vec::<String>::new());
    }

    // ── atomic_write (#2445) ─────────────────────────────────────────

    /// A fresh, uniquely-named scratch DIRECTORY under the OS temp dir for
    /// `atomic_write` tests — same precedent as `scratch_recents_file`, but
    /// a directory rather than a single file path, since `atomic_write`'s
    /// temp file lives NEXT TO its target and these tests need to inspect
    /// that directory's full contents (to prove no temp file survives).
    fn scratch_atomic_write_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "brink-desktop-atomic-write-{}-{tag}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir should be creatable");
        dir
    }

    /// Every entry directly inside `dir`, as file names (not full paths),
    /// sorted for a stable comparison — used to assert no stray temp file
    /// survives a completed (or failed) `atomic_write`.
    fn dir_entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .expect("scratch dir should be readable")
            .filter_map(std::result::Result::ok)
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        names.sort();
        names
    }

    fn backup(path: &str, content: &str, at: u64) -> BackupEntryIn {
        BackupEntryIn {
            path: path.to_owned(),
            content: content.to_owned(),
            at,
        }
    }

    /// Issue #2956: a backup is swapped in whole, so a crash can't leave half of
    /// one. A link to the old file shows that: writing into the file itself
    /// would change what the link has.
    #[test]
    fn a_backup_is_written_in_one_piece() {
        let dir = scratch_atomic_write_dir("ring-atomic");
        write_backups(&dir, "/p", &[backup("a/story.ink", "old", 7)]).expect("write");
        let name = "0000000000007_00_a_story.ink.txt";
        let (file, link) = (dir.join(name), dir.join("link"));
        std::fs::hard_link(&file, &link).expect("link");
        write_backups(&dir, "/p", &[backup("a/story.ink", "new", 7)]).expect("write");
        let read = |path| std::fs::read_to_string(path).expect("read");
        assert_eq!((read(&file), read(&link)), ("new".into(), "old".into()));
        assert_eq!(dir_entries(&dir), [name, "link"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A backup's name has the whole path of its file in it, so the name can be
    /// close to what a file name can have. The temp name has to fit too.
    #[test]
    fn a_backup_with_a_long_path_fits() {
        let dir = scratch_atomic_write_dir("ring-long");
        let path = format!("{}/story.ink", "chapter/".repeat(27));
        write_backups(&dir, "/p", &[backup(&path, "text", 7)]).expect("write");
        let names = dir_entries(&dir);
        assert_eq!(names.len(), 1);
        assert!(names[0].len() > 240, "{}", names[0].len());

        for name in ["é".repeat(127), "x".repeat(255), "x.ink".to_owned()] {
            let temp = temp_path_for(&dir.join(&name));
            let temp = temp.file_name().expect("name");
            assert!(temp.len() <= 255, "{}", temp.len());
            assert!(temp_file_time(temp).is_some());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_ring_drops_its_oldest_backups_but_no_temp_file() {
        let dir = scratch_atomic_write_dir("ring-prune");
        let in_use = temp_path_for(&dir.join("0000000000001_00_a.ink.txt"));
        std::fs::write(&in_use, "").expect("write");
        let leftover = ".0000000000001_00_a.ink.txt.tmp.4711.1767000000000000000.0";
        std::fs::write(dir.join(leftover), "").expect("write");
        for at in 0..30 {
            write_backups(&dir, "/p", &[backup("a.ink", "text", at)]).expect("write");
        }
        let names = dir_entries(&dir);
        assert_eq!(names.len(), RING_MAX_ENTRIES + 1);
        assert!(in_use.exists() && !dir.join(leftover).exists());
        assert_eq!(names[1], "0000000000005_00_a.ink.txt");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Issue #2957.
    #[test]
    fn listing_a_project_deletes_old_temp_files_only() {
        let dir = scratch_atomic_write_dir("leftovers");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("after 1970")
            .as_nanos();
        let day = 24 * 60 * 60 * 1_000_000_000;
        let old = now - day - 1;
        let gone = [
            format!(".story.ink.tmp.4711.{old}.0"),
            format!("act one/.b.tmp.1.brink.tmp.1.{old}.12"),
        ];
        let stays = [
            "story.ink".to_owned(),
            "act one/b.brink".to_owned(),
            // Young, and from a clock that runs ahead.
            format!(".story.ink.tmp.4711.{}.0", now - day / 2),
            format!(".story.ink.tmp.4711.{}.0", now + day),
            // Close, but not a name of ours.
            format!("story.ink.tmp.4711.{old}.0"),
            format!(".story.ink.tmp.4711.{old}"),
            format!(".story.ink.tmp.4711.{old}.0.ink~"),
            format!(".story.ink.tmp.4711.{old}.a"),
            format!(".story.ink.tmp..{old}.0"),
            format!(".story.ink.temp.4711.{old}.0"),
            format!("..tmp.4711.{old}.0"),
            ".story.ink.swp".to_owned(),
            ".tmp".to_owned(),
            // In a folder that isn't listed.
            format!(".git/.story.ink.tmp.4711.{old}.0"),
            format!("node_modules/.story.ink.tmp.4711.{old}.0"),
        ];
        for file in gone.iter().chain(&stays) {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
            std::fs::write(path, "text").expect("write");
        }
        let folder = format!(".folder.tmp.4711.{old}.0");
        std::fs::create_dir(dir.join(&folder)).expect("dir");
        #[cfg(unix)]
        {
            let link = format!(".link.tmp.4711.{old}.0");
            std::os::unix::fs::symlink(dir.join("story.ink"), dir.join(&link)).expect("link");
        }

        let root = dir.to_str().expect("utf-8").to_owned();
        let listed = tauri::async_runtime::block_on(list_files(root)).expect("list");
        assert_eq!(listed, ["act one/b.brink", "story.ink"]);
        for file in &gone {
            assert!(!dir.join(file).exists(), "{file} is still there");
        }
        for file in &stays {
            assert!(dir.join(file).exists(), "{file} is gone");
        }
        assert!(dir.join(&folder).is_dir());
        #[cfg(unix)]
        assert!(dir.join(format!(".link.tmp.4711.{old}.0")).is_symlink());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn temp_path_for_is_hidden_same_dir_and_unique_per_call() {
        let dir = scratch_atomic_write_dir("temp-path-unique");
        let target = dir.join("story.brink");
        let a = temp_path_for(&target);
        let b = temp_path_for(&target);
        assert_ne!(a, b, "two calls must never collide on the same temp path");
        for tmp in [&a, &b] {
            assert_eq!(
                tmp.parent(),
                Some(dir.as_path()),
                "temp file must live in the target's own directory, or the rename \
                 that follows would cross filesystems and lose atomicity"
            );
            let name = tmp
                .file_name()
                .and_then(|n| n.to_str())
                .expect("temp path should have a file name");
            assert!(
                name.starts_with('.'),
                "temp file {name} should be hidden by convention (leading dot)"
            );
            // The dot is cosmetic, not what excludes the temp file from the
            // project listing or the watcher — `is_project_file` matches only
            // `brink.toml`/`.brink`/`.ink`, and `is_skipped_dir`'s dot-rule
            // applies only to directory names. What actually excludes this
            // path is its extension (the trailing disambiguator), so assert
            // that property directly rather than the incidental leading dot.
            assert!(
                !is_project_file(tmp),
                "temp file {name} must not satisfy is_project_file, or `walk` would list it \
                 as a project file"
            );
            assert!(
                watch_key(&dir, tmp, &std::collections::BTreeSet::new()).is_none(),
                "temp file {name} must not produce a watch_key, or a write to it would fire a \
                 spurious fs:external-change into the #320 never-clobber machinery"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_creates_a_new_file() {
        let dir = scratch_atomic_write_dir("new-file");
        let target = dir.join("story.brink");
        atomic_write(&target, b"=== knot ===\n").expect("atomic_write should create a new file");
        assert_eq!(
            std::fs::read_to_string(&target).expect("target should be readable"),
            "=== knot ===\n"
        );
        // No temp file left behind after a successful write.
        assert_eq!(dir_entries(&dir), vec!["story.brink".to_owned()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_replaces_an_existing_file() {
        let dir = scratch_atomic_write_dir("replace");
        let target = dir.join("story.brink");
        std::fs::write(&target, "OLD").expect("seeding the old file should succeed");
        atomic_write(&target, b"NEW").expect("atomic_write should replace the existing file");
        assert_eq!(
            std::fs::read_to_string(&target).expect("target should be readable"),
            "NEW"
        );
        assert_eq!(dir_entries(&dir), vec!["story.brink".to_owned()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Rename-over swaps the inode, so without deliberately carrying the
    /// old permissions across, overwriting a read-only file would silently
    /// make it writable again (temp files are created with the process's
    /// default mode). POSIX-only: permission bits and rename-over-readonly
    /// semantics are the exact place Windows and POSIX diverge (see
    /// `atomic_write`'s doc comment).
    #[cfg(unix)]
    #[test]
    fn atomic_write_preserves_the_target_permissions_on_overwrite() {
        use std::os::unix::fs::PermissionsExt;

        let dir = scratch_atomic_write_dir("preserve-perms");
        let target = dir.join("story.brink");
        std::fs::write(&target, "OLD").expect("seeding the old file should succeed");
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o444))
            .expect("setting read-only permissions should succeed");

        atomic_write(&target, b"NEW").expect("atomic_write should replace a read-only file");

        let mode = std::fs::metadata(&target)
            .expect("target should be readable")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(
            mode, 0o444,
            "overwriting a read-only file must not silently make it writable"
        );
        assert_eq!(
            std::fs::read_to_string(&target).expect("target should be readable"),
            "NEW"
        );

        // Restore write permission so the scratch dir can be cleaned up.
        let _ = std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The interruption-safety property #2445 asks for, proven directly
    /// rather than by actually killing a process mid-write (not
    /// reproducible in a unit test): replicate `atomic_write`'s own two
    /// steps by hand — write the temp file, THEN rename — and assert the
    /// target holds its old, COMPLETE content right up until the rename,
    /// and its new, COMPLETE content immediately after. There is no step
    /// in between where the target is anything else (partial/mixed), which
    /// is exactly the guarantee an interruption (quit killing the write)
    /// relies on: caught before the rename, the target is untouched;
    /// caught after, the rename (an atomic same-filesystem syscall) has
    /// already fully applied.
    #[test]
    fn atomic_write_protocol_never_exposes_a_partial_target() {
        let dir = scratch_atomic_write_dir("protocol");
        let target = dir.join("story.brink");
        std::fs::write(&target, "OLD-COMPLETE").expect("seeding the old file should succeed");

        let tmp = temp_path_for(&target);
        std::fs::write(&tmp, "NEW-COMPLETE").expect("temp write should succeed");
        // An interruption caught here (before the rename) leaves the
        // target exactly as it was — old, complete content, untouched.
        assert_eq!(
            std::fs::read_to_string(&target).expect("target should still be readable"),
            "OLD-COMPLETE",
            "target must be untouched while the temp write is still in flight"
        );

        std::fs::rename(&tmp, &target).expect("rename should succeed on the same filesystem");
        // An interruption caught here (after the rename) sees the target
        // fully replaced — new, complete content, nothing partial.
        assert_eq!(
            std::fs::read_to_string(&target).expect("target should be readable after rename"),
            "NEW-COMPLETE",
            "target must hold the complete new content once the rename lands"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_cleans_up_its_temp_file_on_a_failed_rename() {
        // Make the RENAME step fail (not the temp write): the target is a
        // pre-existing directory, so a file can never rename over it
        // (EISDIR) — but the temp file, a sibling regular file in the same
        // scratch dir, writes successfully first. Proves the cleanup path
        // removes the orphaned temp file rather than leaking it.
        let dir = scratch_atomic_write_dir("rename-failure");
        let target = dir.join("story.brink");
        std::fs::create_dir(&target).expect("target directory should be creatable");
        let result = atomic_write(&target, b"content");
        assert!(
            result.is_err(),
            "renaming a file over an existing directory should fail"
        );
        assert_eq!(
            dir_entries(&dir),
            vec!["story.brink".to_owned()],
            "a failed rename must not leave its temp file behind"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_concurrent_writes_to_the_same_path_never_interleave() {
        let dir = scratch_atomic_write_dir("concurrent");
        let target = dir.join("story.brink");
        std::fs::write(&target, "SEED").expect("seeding should succeed");

        // Each writer's payload is large and made of one repeated byte, so
        // any byte-level interleaving between two writers (or a torn read)
        // would produce content matching NEITHER candidate exactly.
        let candidates: Vec<Vec<u8>> = (0u8..8).map(|i| vec![b'A' + i; 200_000]).collect();
        let target = std::sync::Arc::new(target);
        let handles: Vec<_> = candidates
            .iter()
            .cloned()
            .map(|payload| {
                let target = std::sync::Arc::clone(&target);
                std::thread::spawn(move || {
                    atomic_write(&target, &payload)
                        .expect("concurrent atomic_write should succeed");
                })
            })
            .collect();
        for h in handles {
            h.join().expect("writer thread should not panic");
        }

        let final_content = std::fs::read(&*target).expect("target should be readable");
        assert!(
            candidates.iter().any(|c| c == &final_content),
            "final content must be exactly one writer's complete payload, never a mix"
        );
        assert_eq!(
            dir_entries(&dir),
            vec!["story.brink".to_owned()],
            "no writer's temp file should survive all the concurrent writes"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod project_open_tests {
    use super::*;

    /// A unique, freshly created scratch directory under the OS temp dir.
    /// std-only (this workspace deliberately avoids a `tempfile` dep for
    /// one test helper); callers clean up best-effort at the end.
    fn scratch_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "brink-desktop-test-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        // A leftover from a crashed prior run is fine to reuse after a
        // clean; assert so a real failure is loud.
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            std::fs::create_dir_all(&dir).is_ok(),
            "scratch dir create failed"
        );
        dir
    }

    #[test]
    fn new_project_entry_names_are_validated() {
        assert!(validate_new_project_entry("main.ink").is_ok());
        assert!(validate_new_project_entry("The Harbour.ink").is_ok());
        for bad in [
            "",
            ".ink",
            "main",
            "main.brink",
            "a/b.ink",
            "a\\b.ink",
            ".hidden.ink",
        ] {
            assert!(
                validate_new_project_entry(bad).is_err(),
                "expected rejection for {bad:?}"
            );
        }
    }

    #[test]
    fn new_project_config_names_the_entry() {
        assert_eq!(
            new_project_config("main.ink"),
            "[project]\nentry = \"main.ink\"\n"
        );
    }

    /// The starter files must themselves survive the config parser — New
    /// Project must never create the broken state it exists to prevent.
    #[test]
    fn new_project_starter_round_trips_through_the_config_parser() {
        let text = new_project_config("main.ink");
        let parsed = brink_project_config::parse_str(&text);
        assert!(parsed.is_ok(), "starter brink.toml failed to parse");
        let Ok((config, warnings)) = parsed else {
            return; // asserted above
        };
        assert!(
            warnings.is_empty(),
            "starter brink.toml warned: {warnings:?}"
        );
        assert_eq!(config.entry.as_deref(), Some("main.ink"));
    }

    #[test]
    fn a_configs_project_name_is_read_trimmed_and_anything_less_is_none() {
        assert_eq!(
            config_project_name_impl("[project]\nname = \"Harbour Lights\"\n").as_deref(),
            Some("Harbour Lights")
        );
        assert_eq!(
            config_project_name_impl("[project]\nname = \" Lanterns \"\n").as_deref(),
            Some("Lanterns")
        );
        for nameless in [
            "[project]\nentry = \"main.ink\"\n",
            "[project]\nname = \"  \"\n",
            "[project]\nname = 3\n",
            "[project\nname = \"Broken\"",
            "",
        ] {
            assert_eq!(config_project_name_impl(nameless), None, "{nameless:?}");
        }
    }

    #[test]
    fn walked_dirs_lists_the_ancestors_below_the_config() {
        let opened = Path::new("/repo/story/act2/chapter3.ink");
        let config = Path::new("/repo/brink.toml");
        assert_eq!(
            walked_dirs(opened, config),
            vec!["/repo/story/act2".to_owned(), "/repo/story".to_owned()]
        );
        // Config beside the opened file: nothing was walked through.
        assert_eq!(
            walked_dirs(opened, Path::new("/repo/story/act2/brink.toml")),
            Vec::<String>::new()
        );
    }

    #[test]
    fn discovery_walks_up_and_recognizes_the_declared_entry() {
        let dir = scratch_dir("discover");
        let nested = dir.join("story/act2");
        assert!(std::fs::create_dir_all(&nested).is_ok());
        let opened = nested.join("chapter3.ink");
        assert!(std::fs::write(&opened, "-> END\n").is_ok());
        assert!(std::fs::write(
            dir.join("brink.toml"),
            "[project]\nentry = \"story/act2/chapter3.ink\"\n"
        )
        .is_ok());

        let found = discover_project_config_impl(&opened);
        assert!(found.is_some(), "expected a governing config to be found");
        let Some(found) = found else {
            return; // asserted above
        };
        assert!(found.config_path.ends_with("brink.toml"));
        assert_eq!(found.entry.as_deref(), Some("story/act2/chapter3.ink"));
        assert!(
            found.opened_is_entry,
            "the opened file IS the declared entry"
        );
        assert_eq!(
            found.walked.len(),
            2,
            "walked story/act2 and story: {:?}",
            found.walked
        );
        assert!(
            found.warnings.is_empty(),
            "unexpected warnings: {:?}",
            found.warnings
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn discovery_reports_a_governing_config_whose_entry_is_another_file() {
        let dir = scratch_dir("discover-other");
        let opened = dir.join("offcuts.ink");
        assert!(std::fs::write(&opened, "-> END\n").is_ok());
        assert!(std::fs::write(dir.join("main.ink"), "-> END\n").is_ok());
        assert!(
            std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"main.ink\"\n").is_ok()
        );

        let found = discover_project_config_impl(&opened);
        assert!(found.is_some());
        let Some(found) = found else {
            return; // asserted above
        };
        assert_eq!(found.entry.as_deref(), Some("main.ink"));
        assert!(
            !found.opened_is_entry,
            "a different declared entry must not offer the one-click switch"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A malformed governing config still reports `Some` — the file governs
    /// even when unparseable, and silence here would reproduce #3010's
    /// shape one level up.
    #[test]
    fn discovery_surfaces_a_malformed_governing_config_instead_of_hiding_it() {
        let dir = scratch_dir("discover-bad");
        let opened = dir.join("story.ink");
        assert!(std::fs::write(&opened, "-> END\n").is_ok());
        assert!(std::fs::write(dir.join("brink.toml"), "[project\nentry=").is_ok());

        let found = discover_project_config_impl(&opened);
        assert!(found.is_some(), "a malformed config still governs");
        let Some(found) = found else {
            return; // asserted above
        };
        assert!(found.entry.is_none());
        assert!(!found.opened_is_entry);
        assert!(
            !found.warnings.is_empty(),
            "the parse failure must surface as a warning"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn create_project_starter_files_are_writable_and_playable_shaped() {
        let dir = scratch_dir("create");

        let toml_path = dir.join("brink.toml");
        let entry_path = dir.join("main.ink");
        assert!(atomic_write(&entry_path, NEW_PROJECT_STORY.as_bytes()).is_ok());
        assert!(atomic_write(&toml_path, new_project_config("main.ink").as_bytes()).is_ok());

        let story = std::fs::read_to_string(&entry_path).unwrap_or_default();
        assert!(story.contains("-> END"), "starter story must terminate");
        let config = std::fs::read_to_string(&toml_path).unwrap_or_default();
        assert!(config.contains("entry = \"main.ink\""));

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod reopen_tests {
    use super::*;

    #[test]
    fn previous_exit_state_reads_only_a_running_marker_as_unclean() {
        assert!(previous_exit_was_clean(None), "fresh install is clean");
        assert!(previous_exit_was_clean(Some("clean")));
        assert!(previous_exit_was_clean(Some("clean\n")));
        assert!(
            previous_exit_was_clean(Some("some-future-value")),
            "unrecognized content must not permanently disable auto-reopen"
        );
        assert!(!previous_exit_was_clean(Some("running")));
        assert!(!previous_exit_was_clean(Some("running\n")));
    }

    #[test]
    fn app_settings_default_off_and_survive_unknown_keys() {
        let defaults = AppSettings::default();
        assert!(!defaults.reopen_last_project, "reopen is opt-in (#3016)");
        // A settings.json from a FUTURE version with extra keys must not
        // reset this version's knobs (serde default + ignore-unknown).
        let parsed: AppSettings =
            serde_json::from_str(r#"{"reopenLastProject":true,"someFutureKnob":3}"#)
                .unwrap_or_default();
        assert!(parsed.reopen_last_project);
        // Round-trip uses the camelCase wire name the frontend reads.
        let json = serde_json::to_string(&parsed).unwrap_or_default();
        assert!(
            json.contains("reopenLastProject"),
            "wire name drifted: {json}"
        );
    }

    /// The forward-compat property a self-updating app actually depends on.
    ///
    /// A bundle newer than the shell it runs on will write `settings.json`,
    /// and an older shell must read it without losing the author's choices.
    /// That is not hypothetical here: it is the ordinary state of an OTA'd
    /// install between the bundle updating and the app updating.
    #[test]
    fn update_policy_survives_a_settings_file_from_a_newer_bundle() {
        // A future variant, and a future field beside it.
        let from_the_future = r#"{
            "reopenLastProject": true,
            "updatePolicy": { "mode": "pinned", "version": "0.0.4" },
            "someFutureKnob": 3
        }"#;
        let parsed: AppSettings = serde_json::from_str(from_the_future).unwrap_or_default();
        assert!(
            parsed.reopen_last_project,
            "an unknown key reset a known one"
        );
        assert_eq!(
            parsed.update_policy.pinned_version(),
            Some("0.0.4"),
            "the pin must survive, or retention would prune the very bundle it names"
        );

        // A settings file written before the policy existed reads as the
        // default rather than failing the whole file.
        let older: AppSettings =
            serde_json::from_str(r#"{"reopenLastProject":true}"#).unwrap_or_default();
        assert_eq!(older.update_policy, UpdatePolicy::default());
        assert_eq!(older.update_policy.pinned_version(), None);
        assert!(
            older.reopen_last_project,
            "a missing updatePolicy must not discard the rest of the file"
        );
    }

    /// The states this enum exists to make unrepresentable.
    ///
    /// Two fields (`autoUpdate` beside a channel) could say "pinned and
    /// auto-updating"; one enum cannot. Asserted rather than asserted-in-
    /// prose because the tempting refactor is to flatten it back into flags.
    #[test]
    fn a_pinned_policy_carries_no_channel_to_update_from() {
        let pinned = UpdatePolicy::Pinned {
            version: "0.0.4".to_owned(),
        };
        assert_eq!(pinned.pinned_version(), Some("0.0.4"));

        for moving in [
            UpdatePolicy::Auto {
                channel: UpdateChannel::Stable,
            },
            UpdatePolicy::Auto {
                channel: UpdateChannel::Beta,
            },
            UpdatePolicy::Manual {
                channel: UpdateChannel::Stable,
            },
        ] {
            assert_eq!(
                moving.pinned_version(),
                None,
                "only Pinned pins: {moving:?}"
            );
        }

        // The default must be a moving one, or a fresh install would never
        // see an update at all.
        assert_eq!(UpdatePolicy::default().pinned_version(), None);
    }
}

#[cfg(test)]
mod recents_race_tests {
    use super::*;

    /// The #3021-stack switch bug, reproduced at the layer it lived in:
    /// a concurrent push (the new toml anchor) and prune (the old story
    /// anchor) must leave `recents.json` parseable and holding exactly the
    /// toml entry — never a torn file that `load_recents`'s corrupt-file
    /// self-heal silently turns into an EMPTY list. Runs the real
    /// load/transform/save path (`mutate_recents`) from two threads, many
    /// rounds, over real files.
    #[test]
    fn concurrent_push_and_prune_never_tear_or_empty_the_recents_file() {
        let dir = std::env::temp_dir().join(format!(
            "brink-desktop-test-recents-race-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(std::fs::create_dir_all(&dir).is_ok());
        let file = dir.join("recents.json");
        let lock = std::sync::Arc::new(std::sync::Mutex::new(()));

        for round in 0..50 {
            // The repro's starting state: the story anchor at the front,
            // the toml anchor behind it.
            assert!(save_recents(
                &file,
                &["/p/story.ink".to_owned(), "/p/brink.toml".to_owned()]
            )
            .is_ok());

            let push = {
                let (file, lock) = (file.clone(), std::sync::Arc::clone(&lock));
                std::thread::spawn(move || {
                    mutate_recents(&file, &lock, |l| {
                        recents_after_push(l, "/p/brink.toml".to_owned(), RECENTS_MAX)
                    })
                })
            };
            let prune = {
                let (file, lock) = (file.clone(), std::sync::Arc::clone(&lock));
                std::thread::spawn(move || {
                    mutate_recents(&file, &lock, |l| recents_after_prune(l, "/p/story.ink"))
                })
            };
            assert!(
                push.join().is_ok_and(|r| r.is_ok()),
                "push failed (round {round})"
            );
            assert!(
                prune.join().is_ok_and(|r| r.is_ok()),
                "prune failed (round {round})"
            );

            // The file must parse (not torn) and hold exactly the toml —
            // push and prune of DIFFERENT paths commute under the lock.
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            let parsed: Result<Vec<String>, _> = serde_json::from_str(&text);
            assert!(
                parsed.is_ok(),
                "torn recents.json (round {round}): {text:?}"
            );
            let list = parsed.unwrap_or_default();
            assert_eq!(
                list,
                vec!["/p/brink.toml".to_owned()],
                "lost update (round {round})"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod system_fonts_tests {
    use super::fold_families;

    #[test]
    fn fold_families_sorts_dedupes_and_drops_blanks() {
        let got = fold_families(
            [
                "Menlo",
                "arial",
                "Arial",
                " ",
                "Baskerville",
                "Menlo",
                "Arial Black",
            ]
            .into_iter()
            .map(str::to_owned),
        );
        assert_eq!(got, vec!["arial", "Arial Black", "Baskerville", "Menlo"]);
    }
}

#[cfg(test)]
mod bundle_offer_tests {
    use super::*;
    use bundle_update::{BundleIndex, BundleManifest, Channel};
    use std::collections::BTreeSet;

    fn entry(version: &str, min_shell: &str, channel: Channel) -> BundleManifest {
        BundleManifest {
            channel,
            version: version.to_owned(),
            min_shell_version: min_shell.to_owned(),
            url: "https://example.invalid/bundle.tar.gz".to_owned(),
            sha256: String::new(),
            signature: String::new(),
            pub_date: None,
        }
    }

    fn versions(offers: &[BundleOffer]) -> Vec<&str> {
        offers.iter().map(|o| o.version.as_str()).collect()
    }

    #[test]
    fn rows_are_newest_first_regardless_of_publish_order() {
        // The publisher appends; the picker must not inherit that order. A
        // list that reads "0.0.1, 0.1.0, 0.0.9" makes the newest version
        // something the author has to hunt for.
        let index = BundleIndex {
            entries: vec![
                entry("0.0.1", "0.8.0", Channel::Stable),
                entry("0.1.0", "0.8.0", Channel::Stable),
                entry("0.0.9", "0.8.0", Channel::Beta),
            ],
        };
        let offers = offers_from_index(&index, "0.8.0", None, &BTreeSet::new());
        assert_eq!(versions(&offers), ["0.1.0", "0.0.9", "0.0.1"]);
    }

    #[test]
    fn an_unparseable_version_sorts_last_in_index_order_rather_than_anywhere() {
        // Deterministic placement for a row that cannot be compared: the
        // repo's standing rule that iteration order never decides output.
        let index = BundleIndex {
            entries: vec![
                entry("not-a-version", "0.8.0", Channel::Stable),
                entry("0.1.0", "0.8.0", Channel::Stable),
                entry("also-not", "0.8.0", Channel::Stable),
                entry("0.2.0", "0.8.0", Channel::Stable),
            ],
        };
        let offers = offers_from_index(&index, "0.8.0", None, &BTreeSet::new());
        assert_eq!(
            versions(&offers),
            ["0.2.0", "0.1.0", "not-a-version", "also-not"]
        );
    }

    #[test]
    fn a_row_needing_a_newer_shell_is_blocked_with_the_reason_apply_would_give() {
        // The picker must not offer a version the shell would then refuse:
        // that is an author choosing something, waiting for a download, and
        // being told no. Same `decide` call, so the two cannot drift.
        let index = BundleIndex {
            entries: vec![
                entry("0.2.0", "0.9.0", Channel::Stable),
                entry("0.1.0", "0.8.0", Channel::Stable),
            ],
        };
        let offers = offers_from_index(&index, "0.8.0", None, &BTreeSet::new());
        let blocked = offers[0].blocked.as_deref();
        assert!(
            blocked.is_some_and(|r| r.contains("0.9.0") && r.contains("0.8.0")),
            "expected a minShellVersion refusal naming both versions, got {blocked:?}"
        );
        assert_eq!(offers[1].blocked, None);
    }

    #[test]
    fn the_active_version_is_marked_and_is_not_blocked() {
        // Switching to what is already running is a no-op, not a refusal —
        // `decide` reports `UpToDate` for it, and a row rendered as blocked
        // would read as "you cannot have the thing you already have".
        let index = BundleIndex {
            entries: vec![
                entry("0.2.0", "0.8.0", Channel::Stable),
                entry("0.1.0", "0.8.0", Channel::Stable),
            ],
        };
        let offers = offers_from_index(&index, "0.8.0", Some("0.1.0"), &BTreeSet::new());
        assert!(!offers[0].active, "0.2.0 is not what is running");
        assert!(offers[1].active, "0.1.0 is");
        assert_eq!(offers[1].blocked, None);
    }

    #[test]
    fn downloaded_covers_the_history_as_well_as_the_active_version() {
        // Retention keeps N=3, so the rows behind the active one are on disk
        // too. Reporting only the active one would tell an author every
        // rollback target needs a fresh download.
        let index = BundleIndex {
            entries: vec![
                entry("0.3.0", "0.8.0", Channel::Stable),
                entry("0.2.0", "0.8.0", Channel::Stable),
                entry("0.1.0", "0.8.0", Channel::Stable),
            ],
        };
        let on_disk: BTreeSet<String> = ["0.2.0".to_owned(), "0.1.0".to_owned()].into();
        let offers = offers_from_index(&index, "0.8.0", Some("0.2.0"), &on_disk);
        assert_eq!(
            offers.iter().map(|o| o.downloaded).collect::<Vec<_>>(),
            [false, true, true]
        );
    }

    /// Fetch the index from a server that gives every request `response`.
    fn index_from(response: &'static str) -> Result<BundleIndex, String> {
        use std::io::{Read as _, Write as _};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("http://{}/i.json", listener.local_addr().expect("addr"));
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut request = [0; 4096];
            assert!(stream.read(&mut request).expect("request") > 0);
            stream.write_all(response.as_bytes()).expect("respond");
        });
        let index = tauri::async_runtime::block_on(fetch_index(&url));
        server.join().expect("server");
        index
    }

    /// Issue #3686: before the first web bundle is published there is no index
    /// file. That means nothing is published, not that something went wrong.
    #[test]
    fn a_missing_index_lists_nothing() {
        let missing =
            "HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nNot Found";
        assert_eq!(index_from(missing), Ok(BundleIndex::default()));
    }

    #[test]
    fn other_index_failures_are_still_errors() {
        for (response, message) in [
            (
                "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                "server returned 503",
            ),
            (
                "HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\noops",
                "",
            ),
        ] {
            let index = index_from(response);
            let error = index.expect_err("an error");
            assert!(error.contains(message), "{error}");
        }
    }

    #[test]
    fn an_empty_index_is_an_empty_list_rather_than_an_error() {
        // A channel with nothing published yet is a normal state on a fresh
        // install, not a broken one.
        let offers = offers_from_index(&BundleIndex::default(), "0.8.0", None, &BTreeSet::new());
        assert!(offers.is_empty());
    }
}
