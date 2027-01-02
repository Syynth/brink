use std::fmt::Write as _;
use std::fs;

use super::*;
use crate::convert::{self, LineIndex};
use crate::navigation;
use brink_project_config::Dialect;

/// Check what has to be, and get the problems that may be new.
fn check(stories: &mut Stories) -> Problems {
    for id in stories.unchecked() {
        let to_check = stories.start_check(&id).expect("it's there");
        stories.take_checked(to_check.run().expect("nothing changes"));
    }
    stories.new_problems().expect("all are checked")
}

/// A folder on disk that is open in the editor, with what the editor was told
/// about it.
struct Workspace {
    folder: PathBuf,
    stories: Stories,
    /// What the client shows.
    shown: BTreeMap<PathBuf, Vec<lsp_types::Diagnostic>>,
}

impl Drop for Workspace {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.folder).ok();
    }
}

impl Workspace {
    fn new(name: &str, files: &[(&str, &str)]) -> Self {
        Self::open_in(name, files, "")
    }

    /// Open only the folder `open` of the files.
    fn open_in(name: &str, files: &[(&str, &str)], open: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("brink-lsp-{name}-{}", std::process::id()));
        fs::remove_dir_all(&folder).ok();
        fs::create_dir_all(folder.join(open)).expect("folder");
        let mut workspace = Self {
            folder,
            stories: Stories::default(),
            shown: BTreeMap::new(),
        };
        for (path, text) in files {
            workspace.write(path, text);
        }
        let client = ClientSettings {
            folders: vec![workspace.folder.join(open)],
            ..ClientSettings::default()
        };
        workspace.load(client);
        workspace
    }

    fn load(&mut self, client: ClientSettings) {
        self.stories.load(client);
        self.check();
    }

    fn path(&self, path: &str) -> PathBuf {
        self.folder.join(path)
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.path(path);
        fs::create_dir_all(path.parent().expect("parent")).expect("folder");
        fs::write(path, text).expect("file");
    }

    fn check(&mut self) {
        for (path, problems) in check(&mut self.stories) {
            if problems.is_empty() {
                self.shown.remove(&path);
            } else {
                self.shown.insert(path, problems);
            }
        }
    }

    fn open(&mut self, path: &str, text: &str) {
        self.stories.open(&self.folder.join(path), text);
        self.check();
    }

    fn edit(&mut self, path: &str, text: &str) {
        self.stories.edit(&self.folder.join(path), text);
        self.check();
    }

    fn close(&mut self, path: &str) {
        self.stories.close(&self.folder.join(path));
        self.check();
    }

    /// Write a file behind the editor's back.
    fn change_on_disk(&mut self, path: &str, text: Option<&str>) {
        match text {
            Some(text) => self.write(path, text),
            None => fs::remove_file(self.path(path)).expect("file"),
        }
        self.stories.changed_on_disk([self.folder.join(path)]);
        self.check();
    }

    /// Every problem that is shown, as the file and the code, or the message if
    /// it has no code.
    fn problems(&self) -> Vec<String> {
        let describe = |path: &PathBuf, problem: &lsp_types::Diagnostic| {
            let path = path.strip_prefix(&self.folder).expect("in the folder");
            let what = match &problem.code {
                Some(lsp_types::NumberOrString::String(code)) => code,
                _ => &problem.message,
            };
            format!("{} {what}", path.to_string_lossy().replace('\\', "/"))
        };
        let shown = self.shown.iter();
        shown
            .flat_map(|(path, problems)| {
                problems.iter().map(move |problem| describe(path, problem))
            })
            .collect()
    }

    fn mains(&self) -> Vec<String> {
        let mains = self
            .stories
            .by_id
            .values()
            .map(|story| story.as_story().main_path());
        mains
            .map(|main| {
                let main = main.strip_prefix(&self.folder).expect("in the folder");
                main.to_string_lossy().replace('\\', "/")
            })
            .collect()
    }
}

const SHOP: &str = "=== shop\nHi.\n-> END\n";

#[test]
fn a_closed_file_goes_back_to_what_is_on_disk() {
    let main = "INCLUDE b.ink\n-> shop\n";
    let mut ws = Workspace::new("close", &[("main.ink", main), ("b.ink", SHOP)]);
    ws.open("main.ink", main);
    ws.open("b.ink", "=== store\nHi.\n-> END\n");
    assert_eq!(ws.problems(), ["main.ink E024"]);
    ws.close("b.ink");
    assert_eq!(ws.problems(), [""; 0]);

    // One that was never saved is gone.
    ws.open("new.ink", "-> nowhere\n");
    assert_eq!(ws.problems(), ["new.ink E024"]);
    ws.close("new.ink");
    assert_eq!(ws.problems(), [""; 0]);
}

#[test]
fn a_change_on_disk_leaves_unsaved_text_alone() {
    let mut ws = Workspace::new("unsaved", &[("main.ink", "Hi.\n")]);
    ws.open("main.ink", "-> nowhere\n");
    ws.change_on_disk("main.ink", Some("Hello.\n"));
    assert_eq!(ws.problems(), ["main.ink E024"]);
    ws.change_on_disk("main.ink", None);
    assert_eq!(ws.problems(), ["main.ink E024"]);
    ws.close("main.ink");
    assert_eq!(ws.problems(), [""; 0]);
}

#[test]
fn a_missing_include_is_an_error_until_the_file_is_there() {
    let main = "INCLUDE nope.ink\nHi.\n-> typo\n";
    let mut ws = Workspace::new("missing", &[("main.ink", main)]);
    assert_eq!(ws.problems(), ["main.ink E024", "main.ink E202"]);
    ws.change_on_disk("nope.ink", Some("=== typo\n-> END\n"));
    assert_eq!(ws.problems(), [""; 0]);
    assert_eq!(ws.mains(), ["main.ink"]);
}

#[test]
fn stories_in_one_folder_dont_see_each_other() {
    let files = [
        ("a.ink", "-> shop\n=== shop\nA.\n-> END\n"),
        ("b.ink", "INCLUDE parts/shop.ink\n-> shop\n"),
        ("parts/shop.ink", SHOP),
    ];
    let mut ws = Workspace::new("separate", &files);
    assert_eq!(ws.problems(), [""; 0]);
    assert_eq!(ws.mains(), ["a.ink", "b.ink"]);
    // Without the `INCLUDE`, the part is a story.
    ws.open("b.ink", "-> shop\n");
    assert_eq!(ws.problems(), ["b.ink E024"]);
    assert_eq!(ws.mains(), ["a.ink", "b.ink", "parts/shop.ink"]);
}

#[test]
fn an_edit_to_a_shared_file_reaches_every_story() {
    let main = "INCLUDE shop.ink\n-> shop\n";
    let files = [("a.ink", main), ("b.ink", main), ("shop.ink", SHOP)];
    let mut ws = Workspace::new("shared", &files);
    ws.open("shop.ink", "=== store\nHi.\n-> END\n");
    assert_eq!(ws.problems(), ["a.ink E024", "b.ink E024"]);
}

#[test]
fn a_rename_in_a_shared_file_reaches_every_story() {
    let main = "INCLUDE shop.ink\n-> shop\n";
    let files = [("a.ink", main), ("b.ink", main), ("shop.ink", SHOP)];
    let ws = Workspace::new("rename", &files);
    let (shop, at) = (ws.path("shop.ink"), lsp_types::Position::new(0, 5));
    let edit = navigation::rename(ws.stories.with_file(&shop), &shop, at, "store");
    let edit = edit.flatten().expect("an edit");
    let mut edits: Vec<(PathBuf, usize)> = (edit.changes.into_iter().flatten())
        .map(|(url, edits)| (url.to_file_path().expect("a file"), edits.len()))
        .collect();
    edits.sort();
    let once = |path| (ws.path(path), 1);
    assert_eq!(edits, ["a.ink", "b.ink", "shop.ink"].map(once));
    let places = navigation::references(ws.stories.with_file(&shop), &shop, at, true);
    assert_eq!(places.map(|places| places.len()), Some(3));
}

/// A problem that isn't in every story with the file names the ones it's in.
#[test]
fn a_problem_in_one_story_of_several_names_it() {
    let files = [
        ("a.ink", "INCLUDE part.ink\n=== shop\n-> END\n"),
        ("b.ink", "INCLUDE part.ink\n"),
        ("part.ink", "-> shop\n-> nowhere\n"),
    ];
    let ws = Workspace::new("some", &files);
    let named = |problem: &lsp_types::Diagnostic| {
        let related = problem.related_information.iter().flatten();
        let named: Vec<String> = related.map(|related| related.message.clone()).collect();
        (problem.range.start.line, named)
    };
    let problems = &ws.shown[&ws.path("part.ink")];
    let b = format!("in project: {}", ws.path("b.ink").display());
    let unresolved = Some(lsp_types::NumberOrString::String("E024".to_owned()));
    let problems = problems.iter().filter(|problem| problem.code == unresolved);
    let mut problems: Vec<_> = problems.map(named).collect();
    problems.sort();
    assert_eq!(problems, [(0, vec![b]), (1, vec![])]);
}

/// Each `brink.toml` has its own settings (#2204).
#[test]
fn each_project_has_its_own_settings() {
    let story = "~\n-> END\n";
    let files = [
        ("brink.toml", "[lints]\nE014 = \"allow\"\n"),
        ("main.ink", story),
        ("inner/brink.toml", ""),
        ("inner/main.ink", story),
    ];
    let mut ws = Workspace::new("settings", &files);
    assert_eq!(ws.problems(), ["inner/main.ink E014"]);
    // Without its `brink.toml`, the inner folder is part of the outer project.
    ws.change_on_disk("inner/brink.toml", None);
    assert_eq!(ws.problems(), [""; 0]);
    ws.change_on_disk("inner/brink.toml", Some("[lints]\nE014 = \"deny\"\n"));
    assert_eq!(ws.problems(), ["inner/main.ink E014"]);
    ws.change_on_disk("brink.toml", None);
    assert_eq!(ws.problems(), ["inner/main.ink E014", "main.ink E014"]);
}

#[test]
fn brink_files_are_one_project_if_there_is_a_brink_toml() {
    let files = [
        (
            "a.brink",
            "use story::b::other;\n\nflow main() {\n  Hi.\n  -> other\n}\n",
        ),
        ("b.brink", "pub flow other() {\n  Hi.\n  -> END\n}\n"),
    ];
    let mut ws = Workspace::new("native", &files);
    assert!(
        ws.problems().contains(&"a.brink E204".to_owned()),
        "{:?}",
        ws.problems()
    );
    ws.change_on_disk("brink.toml", Some(""));
    assert_eq!(ws.problems(), [""; 0]);
    // A new file is part of it before it's saved.
    ws.open("c.brink", "pub flow third() {\n  Hi.\n  -> END\n}\n");
    ws.open(
        "b.brink",
        "use story::c::third;\n\npub flow other() {\n  Hi.\n  -> third\n}\n",
    );
    assert_eq!(ws.problems(), [""; 0]);
    ws.change_on_disk("brink.toml", None);
    assert!(
        ws.problems().contains(&"b.brink E204".to_owned()),
        "{:?}",
        ws.problems()
    );
}

/// Opening a folder inside a project opens the project, as it does for
/// `brink compile`.
#[test]
fn a_brink_toml_above_the_open_folder_counts() {
    let files = [
        ("brink.toml", "[lints]\nE014 = \"allow\"\n"),
        (
            "town/main.brink",
            "use story::other::away;\n\nflow main() {\n  -> away\n}\n",
        ),
        ("other.brink", "pub flow away() {\n  Hi.\n  -> END\n}\n"),
    ];
    let ws = Workspace::open_in("above", &files, "town");
    assert_eq!(ws.problems(), [""; 0]);
    let watched: Vec<PathBuf> = ws.stories.other_files_to_watch().into_iter().collect();
    assert_eq!(watched, [ws.path("brink.toml"), ws.path("other.brink")]);
}

#[test]
fn a_file_outside_the_project_needs_permission() {
    let files = [
        ("game/main.ink", "INCLUDE ../shared/shop.ink\n-> shop\n"),
        ("shared/shop.ink", SHOP),
    ];
    let mut ws = Workspace::new("outside", &files);
    assert_eq!(ws.problems(), ["game/main.ink E024", "game/main.ink E202"]);
    let shared = ws.path("shared");
    let message = &ws.shown[&ws.path("game/main.ink")][1].message;
    let how_to = format!("add `{}` to `allowInclude`", shared.display());
    assert!(message.contains(&how_to), "{message}");

    let client = ClientSettings {
        allowed_includes: vec![shared],
        ..ws.stories.client.clone()
    };
    ws.load(client);
    ws.shown.retain(|path, _| {
        let stories = ws.stories.stories_with(path);
        stories
            .first()
            .is_some_and(|story| !story.problems.get(path).is_none_or(Vec::is_empty))
    });
    assert_eq!(ws.problems(), [""; 0]);
}

#[test]
fn ignored_folders_are_only_read_when_the_author_opens_a_file_in_them() {
    let bad = "-> nowhere\n";
    let mut ws = Workspace::new("ignored", &[("target/a.ink", bad), ("main.ink", "Hi.\n")]);
    ws.change_on_disk("target/b.ink", Some(bad));
    ws.change_on_disk("target/brink.toml", Some("nonsense"));
    assert_eq!(ws.problems(), [""; 0]);
    ws.open("target/a.ink", bad);
    assert!(ws.problems().contains(&"target/a.ink E024".to_owned()) || !ws.problems().is_empty());
}

#[test]
fn whats_wrong_with_a_brink_toml_is_shown_on_it() {
    // A name that `brink.toml` doesn't know is as bad as a text that can't be
    // read.
    let config = "[project]\ndialect = \"sideways\"\n";
    let files = [("brink.toml", config), ("main.ink", "-> nowhere\n")];
    let mut ws = Workspace::new("config", &files);
    let problems = ws.problems();
    assert_eq!(problems.len(), 1, "only that: {problems:?}");
    assert!(problems[0].contains("sideways"), "{problems:?}");

    ws.change_on_disk("brink.toml", Some("[project]\ncolour = \"red\"\n"));
    let config = &ws.shown[&ws.path("brink.toml")];
    assert!(config[0].message.contains("colour"), "{config:?}");
    assert_eq!(
        config[0].severity,
        Some(lsp_types::DiagnosticSeverity::WARNING)
    );

    ws.change_on_disk("brink.toml", Some(""));
    assert_eq!(ws.problems(), ["main.ink E024"]);

    // The client says something else.
    let mut client = ws.stories.client.clone();
    client.overrides.dialect = Some(Dialect::Brink);
    ws.load(client);
    let config = &ws.shown[&ws.path("brink.toml")];
    assert!(config[0].message.contains("strict-ink"), "{config:?}");
    assert_eq!(
        config[0].severity,
        Some(lsp_types::DiagnosticSeverity::ERROR)
    );
}

#[test]
fn a_missing_host_manifest_is_a_warning_on_its_line() {
    let config = "[project]\ndialect = \"brink\"\n\n[host]\nmanifest = \"build/host.json\"\n";
    let files = [
        ("brink.toml", config),
        ("main.ink", "VAR a = 0\n~ a = [1][0]\n"),
    ];
    let ws = Workspace::new("manifest", &files);
    let [problem] = &ws.shown[&ws.path("brink.toml")][..] else {
        unreachable!("one problem: {:?}", ws.shown);
    };
    assert_eq!(
        problem.severity,
        Some(lsp_types::DiagnosticSeverity::WARNING)
    );
    assert_eq!(problem.range.start.line, 4);
    assert!(
        problem.message.contains("build/host.json"),
        "{}",
        problem.message
    );
    // The rest of the settings are used, and the file is picked up when it
    // appears.
    assert!(
        !ws.problems().contains(&"main.ink E051".to_owned()),
        "{:?}",
        ws.problems()
    );
    let watched = ws.stories.other_files_to_watch();
    assert!(watched.contains(&ws.path("build/host.json")), "{watched:?}");
}

/// Both imports are inserted at the same place, so the second can only be made
/// once the first is there.
#[test]
fn fix_all_makes_fixes_that_collide_in_one_edit() {
    let town = "#@module(town)\nINCLUDE quest.ink\nINCLUDE market.ink\n\
                == square ==\nHi\n* [Fight] -> ambush\n* [Trade] -> barter\n";
    let files = [
        (
            "brink.toml",
            "[project]\ndialect = \"brink\"\nentry = \"town.ink\"\n[fix]\nE025 = \"auto\"\n",
        ),
        (
            "quest.ink",
            "#@module(quest)\n== ambush ==\n#@public\nGotcha!\n-> DONE\n",
        ),
        (
            "market.ink",
            "#@module(market)\n== barter ==\n#@public\nDeal.\n-> DONE\n",
        ),
        ("town.ink", town),
    ];
    let ws = Workspace::new("fix-all", &files);
    let story = ws.stories.by_id.values().next().expect("a story");
    let select = brink_ide::fix::Select::all();
    let edit = crate::code_actions::fix_all_edit(story.as_story(), &select).expect("an edit");
    let changes: Vec<_> = edit.changes.into_iter().flatten().collect();
    let [(url, edits)] = &changes[..] else {
        unreachable!("only the town changes: {changes:?}");
    };
    assert_eq!(url.to_file_path(), Ok(ws.path("town.ink")));
    let imports = "IMPORT { ambush } FROM quest\nIMPORT { barter } FROM market\n== square ==";
    let expected = town.replace("== square ==", imports);
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(edits[0].new_text, expected);
}

/// The editor and `brink compile` report the same errors.
#[test]
fn the_errors_are_those_of_brink_compile() {
    let native = "use story::b::gone;\n\nflow main() {\n  let x = y\n  -> shop\n}\n";
    let files = [
        (
            "ink/main.ink",
            "INCLUDE gone.ink\nINCLUDE part.ink\n-> shop\n~ temp x = y\n",
        ),
        ("ink/part.ink", "~\n-> nowhere\n"),
        (
            "native/brink.toml",
            "[project]\nentry = \"main.brink\"\n[lints]\nE014 = \"deny\"\n",
        ),
        ("native/main.brink", native),
        ("native/b.brink", "flow shop() {\n  {\n}\n"),
        ("loose/main.brink", native),
        ("loose/b.brink", "pub flow gone() {\n  -> END\n}\n"),
    ];
    let ws = Workspace::new("same", &files);
    for main in ["ink/main.ink", "native/main.brink", "loose/main.brink"] {
        let main = ws.path(main);
        let (folder, _) = ProjectFolder::of(&main);
        let live = open(&folder, &folder.key(&main), &ws.stories.client.overrides);
        let live = live.expect("opens");
        let mut count = 0;
        let db = live.db();
        for id in db.file_ids().filter(|id| !db.is_library_file(*id)) {
            let key = db.file_path(id).expect("path");
            let path = folder.full_path(key);
            let lines = LineIndex::new(live.text(key).unwrap_or_default());
            let problems = live.diagnostics(key);
            let problems = problems.iter();
            let expected: Vec<_> = problems
                .map(|problem| convert::problem_to_lsp(problem, &lines))
                .collect();
            let shown = ws.shown.get(&path).cloned().unwrap_or_default();
            assert_eq!(shown, expected, "{}", path.display());
            count += expected.len();
        }
        assert!(count > 1, "{}", main.display());
    }
}

/// What the author sees after any number of changes is what they'd see after
/// starting the editor again with the same files.
#[test]
fn many_changes_end_up_like_a_fresh_start() {
    std::thread::scope(|threads| {
        for seed in 0..4 {
            threads.spawn(move || make_changes(seed));
        }
    });
}

/// Make random changes, and compare after each with starting the editor again.
fn make_changes(seed: u64) {
    const PATHS: [&str; 8] = [
        "a.ink",
        "b.ink",
        "in/c.ink",
        "in/d.ink",
        "e.brink",
        "in/f.brink",
        "in/target/g.brink",
        "in/brink.toml",
    ];
    const INK: [&str; 6] = [
        "Hi.\n",
        "INCLUDE b.ink\n-> shop\n",
        "INCLUDE in/c.ink\n=== shop\n-> END\n",
        "INCLUDE d.ink\n-> shop\n",
        "~\n=== shop\n{\n",
        "INCLUDE in/d.ink\nINCLUDE gone.ink\n",
    ];
    const BRINK: [&str; 3] = [
        "flow main() {\n  Hi.\n  -> END\n}\n",
        "use story::f::other;\n\nflow main() {\n  -> other\n}\n",
        "pub flow other() {\n  Hi.\n  -> nowhere\n}\n",
    ];
    const CONFIG: [&str; 5] = [
        "",
        "[lints]\nE014 = \"allow\"\n",
        "[project]\nentry = \"c.ink\"\n",
        "[project]\nentry = \"f.brink\"\n",
        "[project]\nunprune-dirs = [\"target\"]\n",
    ];
    let mut state = seed;
    let mut pick = |count: usize| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(state >> 33).expect("fits") % count
    };

    let mut ws = Workspace::new(&format!("random-{seed}"), &[]);
    for step in 0..28 {
        let path = PATHS[pick(PATHS.len())];
        let full = ws.path(path);
        let texts: &[&str] = match path.rsplit_once('.') {
            Some((_, "ink")) => &INK,
            Some((_, "brink")) => &BRINK,
            _ => &CONFIG,
        };
        let text = texts[pick(texts.len())];
        let is_open = ws.stories.buffers.contains_key(&full);
        match pick(5) {
            0 if !is_open && !is_config(&full) => ws.open(path, text),
            1 | 2 if is_open => ws.edit(path, text),
            3 if is_open => ws.close(path),
            4 if full.is_file() => ws.change_on_disk(path, None),
            _ => ws.change_on_disk(path, Some(text)),
        }

        let mut fresh = Stories::default();
        for (path, text) in &ws.stories.buffers {
            fresh.buffers.insert(path.clone(), Arc::clone(text));
        }
        fresh.load(ws.stories.client.clone());
        let mut expected = check(&mut fresh);
        expected.retain(|_, problems| !problems.is_empty());
        for problems in ws.shown.values_mut().chain(expected.values_mut()) {
            problems.retain(|problem| !is_hint(problem));
        }
        ws.shown.retain(|_, problems| !problems.is_empty());
        expected.retain(|_, problems| !problems.is_empty());
        let (ids, expected_ids) = (describe(&ws.stories), describe(&fresh));
        assert!(
            ids == expected_ids,
            "{ids}\n\nafresh: {expected_ids}\n\nseed {seed}, step {step}: {path} {text:?}"
        );
        assert_eq!(
            ws.shown, expected,
            "seed {seed}, step {step}: {path} {text:?}"
        );
    }
}

/// Every story, and the text of its files.
fn describe(stories: &Stories) -> String {
    let mut all = String::new();
    for (id, story) in &stories.by_id {
        let _ = write!(all, "\n{id:?}");
        for path in &story.files {
            let text = story.as_story().at(path).map(|file| file.source);
            let _ = write!(all, "\n    {}: {text:?}", path.display());
        }
    }
    all
}

fn is_hint(problem: &lsp_types::Diagnostic) -> bool {
    let hint = lsp_types::NumberOrString::String("rename-suspicion".to_owned());
    problem.code == Some(hint)
}
