//! While someone is typing a block, its `}` isn't there yet. The rest of the
//! file has to stay there for the outline, for completion and for the other
//! files (#3942).

use super::EditorSession;

const HOME_INK: &str = "INCLUDE town.ink\nVAR x = true\nHello.\n-> pier\n";
const TOWN_INK: &str = "=== shop ===\nA shop.\n@\n-> bar\n\n/// A bar.\n=== bar ===\nA bar.\n= back\n\
     -> END\n\n=== pier ===\nA pier.\n-> shop\n";

const HOME_BRINK: &str = "use story::town;\n\npub flow main() {\n  Hello.\n  -> town::pier\n}\n";
const TOWN_BRINK: &str = "var x = true\n\npub flow shop() {\n  A shop.\n  @\n  -> bar\n}\n\n\
     /// A bar.\npub flow bar() {\n  A bar.\n  flow back() {\n    -> END\n  }\n}\n\n\
     pub flow pier() {\n  A pier.\n  -> shop\n}\n";

/// `town` with `typed` where it has an `@`, in a project with `home`.
struct Town {
    session: EditorSession,
    home_path: &'static str,
    path: &'static str,
}

impl Town {
    fn new(extension: &str) -> Self {
        let (home_path, path) = if extension == "ink" {
            ("home.ink", "town.ink")
        } else {
            ("home.brink", "town.brink")
        };
        let mut session = EditorSession::new();
        session.update_file(
            "brink.toml",
            &format!("[project]\nentry = \"{home_path}\"\n"),
        );
        let (home_source, _) = sources(home_path, "");
        session.update_file(home_path, home_source);
        session
            .discover_project_config(home_path)
            .expect("has a project file");
        Self {
            session,
            home_path,
            path,
        }
    }

    fn type_in(&mut self, typed: &str) {
        let (_, source) = sources(self.home_path, typed);
        self.session.update_file(self.path, &source);
    }

    /// The names in the outline of `town`, with those of the flows in them.
    fn outline(&self) -> Vec<String> {
        fn add(symbols: &serde_json::Value, prefix: &str, names: &mut Vec<String>) {
            for symbol in symbols.as_array().into_iter().flatten() {
                let name = format!("{prefix}{}", symbol["name"].as_str().unwrap_or("?"));
                add(&symbol["children"], &format!("{name}."), names);
                names.push(name);
            }
        }
        let mut names = Vec::new();
        add(&json(&self.session.file_symbols(self.path)), "", &mut names);
        names
    }

    /// Each error in `file`, with the text it is at.
    fn errors(&self, file: &str, source: &str) -> Vec<(String, String)> {
        let id = self.session.project.db().file_id(file).expect("is loaded");
        let diagnostics = self.session.project.db().diagnostics(id);
        diagnostics
            .into_iter()
            .flatten()
            .map(|it| {
                let at = &source[std::ops::Range::<usize>::from(it.range)];
                (it.message.clone(), at.to_owned())
            })
            .collect()
    }
}

fn sources(home_path: &str, typed: &str) -> (&'static str, String) {
    if home_path == "home.ink" {
        (HOME_INK, TOWN_INK.replace('@', typed))
    } else {
        (HOME_BRINK, TOWN_BRINK.replace('@', typed))
    }
}

fn json(text: &str) -> serde_json::Value {
    serde_json::from_str(text).expect("is JSON")
}

fn end_of(source: &str, text: &str) -> u32 {
    let start = source.find(text).expect("has the text");
    u32::try_from(start + text.len()).expect("is short")
}

/// Type `block` a character at a time, and look around after each.
fn type_block(extension: &str, block: &str) {
    let mut town = Town::new(extension);
    for end in 0..=block.len() {
        let typed = &block[..end];
        town.type_in(typed);

        let outline = town.outline();
        for name in ["shop", "bar", "bar.back", "pier"] {
            assert!(
                outline.iter().any(|it| it == name),
                "{typed:?}: no {name} in {outline:?}"
            );
        }

        let (home_source, _) = sources(town.home_path, typed);
        assert_eq!(town.errors(town.home_path, home_source), [], "{typed:?}");

        assert!(town.session.set_active_file(town.home_path));
        let offset = end_of(home_source, "pier") - 1;
        let target = json(&town.session.goto_definition(offset));
        assert_eq!(target["file"], town.path, "{typed:?}: {target}");

        let completions = json(&town.session.completions(end_of(home_source, "-> ")));
        let names = completions.as_array().into_iter().flatten();
        let names: Vec<_> = names.filter_map(|it| it["name"].as_str()).collect();
        assert!(names.contains(&"pier"), "{typed:?}: {names:?}");
    }
}

#[test]
fn a_half_typed_block_hides_nothing_in_ink() {
    for block in [
        "{x:\nYou look around.\n- else:\nYou don't.\n}",
        "{\n- x: yes\n- else: no\n}",
        "{stopping:\n- one\n- two\n}",
        "* {x: yes} [no]",
        "~ x = f(1, (2))",
    ] {
        type_block("ink", block);
    }
}

#[test]
fn a_half_typed_block_hides_nothing_in_brink() {
    for block in [
        "{if x:\n  You look around.\n  else:\n  You don't.\n  }",
        "{match x {\n    true => { Yes. }\n  }}",
        "{?\n    * {if x} One {\n      Yes.\n    }\n  }",
        "~ if x {\n    x = f(1, (2));\n  }",
        "flow inner(a: Map<int, int>) {\n    Hi.\n  }",
    ] {
        type_block("brink", block);
    }
}

#[test]
fn the_error_is_at_the_open_block() {
    for (extension, typed) in [("ink", "{x:\nyes"), ("brink", "{if x:\n  yes")] {
        let mut town = Town::new(extension);
        town.type_in(typed);
        let (_, source) = sources(town.home_path, typed);
        let errors = town.errors(town.path, &source);
        assert_eq!(errors, [("this `{` is never closed".into(), "{".into())]);
    }
}
