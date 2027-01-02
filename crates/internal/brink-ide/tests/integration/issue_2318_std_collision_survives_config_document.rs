//! Regression test for issue #2318: a native project's own declarations
//! colliding, in the editor only, with the mounted stdlib's same-named
//! declarations.
//!
//! `std/conventions/screenplay.brink` declares `struct Cue`, `fn cue`, and
//! `fn heading`. Under #2245's peer-root ruling `std::` is a peer of
//! `story::`, not a parent, so a project that declares its OWN `Cue`/`cue`/
//! `heading` (an ordinary case — an author writing their own screenplay
//! conventions instead of using the built-in preset) must not collide with
//! it. `brink compile` on such a project exits `0`; only the editor
//! disagreed.
//!
//! A native file's module is always declared by its path, so the same name in two
//! of them is two declarations. That used to be switched on for the whole project
//! at once, and off again when the db held any file that isn't `.brink`, such as
//! an open `brink.toml`.

use brink_db::{Change, Found, LiveProject};

/// The project's own conventions module — the SAME three names
/// (`Cue`/`cue`/`heading`) `std/conventions/screenplay.brink` declares,
/// matching the issue's own repro.
const CONVENTIONS: &str = "\
struct Cue {
  speaker: string,
}

@[convention(claims = \"^(?<name>[A-Z][A-Z '-]*)$\", attach = Cue, order = 10)]
fn cue(name: string): Cue {
  return Cue { speaker: name };
}

@[convention(claims = \"^(?<kind>INT|EXT)\\\\. (?<title>.+)$\", order = 20)]
fn heading(kind: string, title: string) {
  return \"-- {kind}. {title} --\";
}
";

const STORY: &str = "\
pub flow main() {
  INT. MARKET SQUARE - NIGHT
  The square is empty.

  VENDOR
  You shouldn't be here after dark.
}
";

const BRINK_TOML: &str = "\
[project]
entry = \"story.brink\"
conventions = \"conventions.brink\"
";

fn open_project() -> LiveProject {
    let files = [
        ("brink.toml", BRINK_TOML),
        ("conventions.brink", CONVENTIONS),
        ("story.brink", STORY),
    ];
    let mut project = LiveProject::new();
    project.apply(files.map(|(path, text)| Change::OnDisk {
        path: path.to_owned(),
        found: Found::Text(text.to_owned()),
    }));
    project
}

/// The user-visible assertion: no duplicate/undeclared diagnostics fire for
/// the project's own `Cue`/`cue`/`heading` despite the stdlib mount
/// declaring the same three names.
#[test]
fn project_names_matching_the_mounted_stdlib_preset_do_not_collide() {
    let project = open_project();
    let analysis = project.db().analysis();

    let offending: Vec<&brink_ir::Diagnostic> = analysis
        .diagnostics
        .iter()
        .filter(|d| {
            matches!(
                d.code,
                brink_ir::DiagnosticCode::E022 | brink_ir::DiagnosticCode::E023
            ) || d.message.contains("std::")
        })
        .collect();

    assert!(
        offending.is_empty(),
        "the project's own `Cue`/`cue`/`heading` must coexist with the mounted stdlib's \
         same-named declarations, not collide with them: {offending:#?}"
    );
}
