//! What the path in an `INCLUDE` means.

use brink_source_tree::Language;

/// Resolve an `INCLUDE` path, which starts at the folder of the story's main
/// file, whichever file the `INCLUDE` is in (#3837). `ProjectDb::main_path`
/// gives a file's main file.
///
/// Uses string-based path manipulation (`rfind('/')`) rather than
/// `std::path::Path` to avoid platform-specific separator issues and
/// to work in WASM contexts. The joined path is normalized so `.`/`..`
/// segments collapse to a clean project-relative key (e.g.
/// `a/b/../d.ink` → `a/d.ink`) — consistent across the compiler, runtime,
/// and IDE so upward-relative includes resolve to real files.
#[must_use]
pub fn resolve_include_path(main_file: &str, include_path: &str) -> String {
    let joined = match main_file.rfind('/') {
        Some(i) => format!("{}/{include_path}", &main_file[..i]),
        None => include_path.to_string(),
    };
    normalize_path(&joined)
}

/// Whether a program may read the file at `path`, which starts at the project's
/// folder. Files in that folder always may be. Another story file has to be in
/// one of the `allowed` folders, whose paths start there too (`../shared`). A
/// project only asks for another kind of file if its `brink.toml` names it.
#[must_use]
pub fn is_allowed_include(path: &str, allowed: &[String]) -> bool {
    if Language::from_extension(path) != Some(Language::Ink) {
        return true;
    }
    let is_in = |folder: &String| {
        let rest = path.strip_prefix(folder.trim_end_matches('/'));
        let rest = rest.and_then(|rest| rest.strip_prefix('/'));
        rest.is_some_and(|rest| !goes_up(rest))
    };
    !is_outside_folder(path) || allowed.iter().any(is_in)
}

/// Whether a path leads out of the folder that it starts at.
#[must_use]
pub fn is_outside_folder(path: &str) -> bool {
    goes_up(path) || path.starts_with('/') || path.as_bytes().get(1) == Some(&b':')
}

fn goes_up(path: &str) -> bool {
    path == ".." || path.starts_with("../")
}

/// Collapse `.` and `..` segments in a `/`-separated path. A `..` pops the
/// previous real segment; a `..` with nothing to pop (or above an existing
/// `..`) is kept literally rather than escaping the root. A leading `/`
/// (absolute path) is preserved — the test harness and disk-backed compiles
/// resolve against absolute filesystem paths.
fn normalize_path(path: &str) -> String {
    let absolute = path.starts_with('/');
    let mut out: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." if matches!(out.last(), Some(&s) if s != "..") => {
                out.pop();
            }
            s => out.push(s),
        }
    }
    let joined = out.join("/");
    if absolute {
        format!("/{joined}")
    } else {
        joined
    }
}

/// Compute the path to reach `to_file` from `from_file`'s directory, which is
/// what an `INCLUDE` of `to_file` says in a story whose main file is
/// `from_file`. The inverse of [`resolve_include_path`]:
/// `normalize(resolve_include_path(from_file, compute_relative_path(from_file, to_file))) == to_file`
/// for both forward and `..`-traversing layouts.
#[must_use]
pub fn compute_relative_path(from_file: &str, to_file: &str) -> String {
    let mut from_dirs: Vec<&str> = from_file.split('/').collect();
    from_dirs.pop(); // drop the including file's own name
    let to_all: Vec<&str> = to_file.split('/').collect();
    let Some((to_name, to_dirs)) = to_all.split_last() else {
        return to_file.to_owned();
    };

    // Longest common directory prefix.
    let mut k = 0;
    while k < from_dirs.len() && k < to_dirs.len() && from_dirs[k] == to_dirs[k] {
        k += 1;
    }

    let mut parts: Vec<&str> = Vec::new();
    parts.extend(std::iter::repeat_n("..", from_dirs.len() - k));
    parts.extend_from_slice(&to_dirs[k..]);
    parts.push(to_name);
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::{compute_relative_path, is_allowed_include, resolve_include_path};

    #[test]
    fn a_file_outside_the_folder_needs_permission() {
        let allowed = |path: &str, folders: &[&str]| {
            let folders: Vec<String> = folders.iter().map(|f| (*f).to_owned()).collect();
            is_allowed_include(path, &folders)
        };
        assert!(allowed("rooms/hall.ink", &[]));
        assert!(!allowed("../shared/inn.ink", &[]));
        assert!(!allowed("/etc/inn.ink", &[]));
        assert!(!allowed("C:/inn.ink", &[]));
        assert!(allowed("../shared/inn.ink", &["../shared"]));
        assert!(allowed("../shared/rooms/inn.ink", &["../shared/"]));
        assert!(!allowed("../shared-too/inn.ink", &["../shared"]));
        assert!(!allowed("../inn.ink", &["../shared"]));
        // The folder above, but not the ones above that.
        assert!(allowed("../shared/inn.ink", &[".."]));
        assert!(!allowed("../../inn.ink", &[".."]));
        // `brink.toml` names these.
        assert!(allowed("../host.json", &[]));
    }

    #[test]
    fn resolve_forward_includes() {
        assert_eq!(
            resolve_include_path("src/main.ink", "utils.ink"),
            "src/utils.ink"
        );
        assert_eq!(resolve_include_path("story.ink", "other.ink"), "other.ink");
        assert_eq!(resolve_include_path("a/b/c.ink", "d/e.ink"), "a/b/d/e.ink");
    }

    #[test]
    fn resolve_normalizes_dot_and_dotdot() {
        assert_eq!(resolve_include_path("a/b/c.ink", "../d.ink"), "a/d.ink");
        assert_eq!(resolve_include_path("a/b/c.ink", "./d.ink"), "a/b/d.ink");
        assert_eq!(resolve_include_path("a/b/c.ink", "../../d.ink"), "d.ink");
        assert_eq!(
            resolve_include_path("a/b/c.ink", "../x/../d.ink"),
            "a/d.ink"
        );
    }

    #[test]
    fn compute_relative_is_inverse_of_resolve() {
        // (from including file, target file) round-trips through resolve.
        let cases = [
            ("main.ink", "scenes/intro.ink"), // move into a subdir
            ("a/b/c.ink", "a/d.ink"),         // sibling dir (needs ..)
            ("a/b/c.ink", "a/b/renamed.ink"), // rename in place
            ("scenes/intro.ink", "lib.ink"),  // up to root (needs ..)
            ("a/b/c.ink", "x/y/z.ink"),       // fully divergent
            ("main.ink", "other.ink"),        // both at root
        ];
        for (from, to) in cases {
            let rel = compute_relative_path(from, to);
            assert_eq!(
                resolve_include_path(from, &rel),
                to,
                "round-trip failed for from={from} to={to} rel={rel}",
            );
        }
    }

    #[test]
    fn resolve_preserves_absolute_paths() {
        // The test harness / disk-backed compiles pass absolute paths — the
        // leading slash must survive normalization.
        assert_eq!(
            resolve_include_path("/proj/tier3/main.ink", "included.ink"),
            "/proj/tier3/included.ink",
        );
        assert_eq!(
            resolve_include_path("/proj/a/b/c.ink", "../d.ink"),
            "/proj/a/d.ink"
        );
    }

    #[test]
    fn compute_relative_rename_in_place_is_bare_name() {
        assert_eq!(
            compute_relative_path("a/b/c.ink", "a/b/renamed.ink"),
            "renamed.ink"
        );
        assert_eq!(
            compute_relative_path("main.ink", "renamed.ink"),
            "renamed.ink"
        );
    }

    #[test]
    fn compute_relative_move_shallower_is_bare_name() {
        // Regression (#318): after a shallower move (chapters/main.ink →
        // main.ink), the outbound-INCLUDE rewrite relativizes the resolved
        // target against the NEW path. From the root, a root-level sibling is a
        // bare name — no stale `chapters/` or `../` prefix.
        assert_eq!(compute_relative_path("main.ink", "host.ink"), "host.ink");
        // And from the OLD subdir location, the same root-level target is
        // `../host.ink` — relative to `chapters/`, reaching the root needs `..`.
        // (This is the value resolve→compute round-trips through; the rewrite
        // uses the NEW path above to drop the prefix.)
        assert_eq!(
            compute_relative_path("chapters/main.ink", "host.ink"),
            "../host.ink"
        );
        assert_eq!(
            resolve_include_path("chapters/main.ink", "../host.ink"),
            "host.ink"
        );
    }
}
