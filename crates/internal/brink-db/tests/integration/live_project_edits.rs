//! However a project got to where it is, it gives the same answers as one that
//! was just opened (`docs/live-project-plan.md`, "Edits match a fresh start").
//!
//! Random edits, saves, renames and changes of settings are made to a
//! [`LiveProject`]. After each batch, everything it says is compared with what a
//! new one says about the same files. The only time they may differ is while
//! `brink.toml` is broken, since the live one still has its last valid settings.
//!
//! `PROPTEST_CASES=5000` runs more than CI does.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use brink_db::{Change, Dialect, Found, LiveProject, Problem, TypePolicy};
use brink_environment::{ManifestSource, OptionOverrides, SettingsError};
use brink_ir::{Diagnostic, FileId};
use brink_source_tree::Language;
use proptest::prelude::*;
use proptest::sample::{select, subsequence};
use proptest::test_runner::{RngAlgorithm, TestRng, TestRunner};

const CONFIG: &str = "brink.toml";

/// The files that come and go. The ones in `../shared` are outside the project.
const PATHS: &[&str] = &[
    "brink.toml",
    "brink.toml",
    "main.ink",
    "main.ink",
    "a.ink",
    "chapters/b.ink",
    "../shared/c.ink",
    "../shared/d.ink",
    "notes.txt",
    "host.json",
    "lines.json",
    "main.brink",
    "a.brink",
    "town/shop.brink",
    "rules.brink",
];

const INK: &[&str] = &[
    "#@module(town)",
    "#@module(road)\n#@was(street)",
    "#@module(town)\n#@was(city)",
    "INCLUDE a.ink",
    "INCLUDE chapters/b.ink",
    "INCLUDE b.ink",
    "INCLUDE ../shared/c.ink",
    "INCLUDE ../shared/d.ink",
    "INCLUDE main.ink",
    "INCLUDE notes.txt",
    "INCLUDE a.brink",
    "INCLUDE nowhere.ink",
    "INCLUDE",
    "VAR gold = 1",
    "VAR gold = true",
    "CONST PRICE = 3",
    "LIST mood = happy, (sad)",
    "EXTERNAL ring(times)",
    "~ temp coins = gold",
    "You have {gold} coins. {coins}",
    "{one|two|{~three|four}}",
    "* [Buy] You buy it. -> shop",
    "* \"Hello\"",
    "- (again) Again. {again > 2: -> END}",
    "~ ring(\"x\")",
    "~ gold = pay(PRICE)",
    "=== shop ===",
    "=== market ===",
    "= stall",
    "Welcome. # tag",
    "-> shop",
    "-> market.stall",
    "-> missing",
    "-> END",
    "=== function pay(amount) ===",
    "~ return gold - amount",
    "{ gold > ",
    "~ gold = (",
    "-> shop ->",
    "BEN",
];

const NATIVE: &[&str] = &[
    "use story::a::{price};",
    "use story::town::shop::{haggle};",
    "use story::main::{start};",
    "var gold = 10",
    "pub var gold = true",
    "struct Coin {\n  worth: int\n}",
    "pub fn price(of: int): int {\n  return of * 2;\n}",
    "fn price(of: string): int {\n  return 1;\n}",
    "flow start() {\n  Hello, {gold}.\n  -> haggle\n}",
    "pub flow haggle() {\n  You haggle. {price(3)}\n}",
    "flow haggle() {\n  BEN\n  Hi there.\n}",
    "@[convention(claims = \"^(?<name>[A-Z]+)$\", order = 10)]\nfn cue(name: string) {\n  return name;\n}",
    "flow broken( {",
    "let x = ;",
];

const SETTINGS: &[&str] = &[
    "[project]\nentry = \"main.ink\"\n",
    "[project]\nentry = \"main.ink\"\ndialect = \"brink\"\n",
    "[project]\nentry = \"./chapters/b.ink\"\ntypes = \"strict\"\n",
    "[project]\nentry = \"main.brink\"\nconventions = \"rules.brink\"\n",
    "[project]\nentry = \"main.brink\"\n\n[lints]\nE014 = \"deny\"\ndeny-warnings = true\n",
    "[project]\nentry = \"gone.ink\"\n\n[host]\nmanifest = \"host.json\"\n",
    "[host]\nmanifest = \"host.json\"\n\n[dialogue]\npreset = \"at-cue\"\n",
    "dialogue = \"lines.json\"\n",
    "",
    "[project",
    "[project]\ndialect = \"klingon\"\n",
];

const HOST: &[&str] = &[
    "{\"functions\": [{\"name\": \"ring\", \"params\": [{\"name\": \"times\", \"type\": \"int\"}]}]}",
    "{\"types\": [{\"name\": \"Mood\", \"base\": \"string\"}]}",
    "{}",
    "{",
];

/// Files that work, more or less whichever of them are there together.
const WORKING: &[(&str, &[&str])] = &[
    (
        "main.ink",
        &[
            "INCLUDE a.ink\nINCLUDE chapters/b.ink\nHello.\n* [Shop] -> shop\n* [Leave] -> END\n",
            "INCLUDE ../shared/c.ink\nINCLUDE a.ink\nVAR gold = 5\n{~Hi|Hey}, {gold}.\n-> shop\n",
            "VAR gold = 5\nVAR name = \"Ann\"\n{name} has {gold}.\n- (top) {top < 3: -> top}\n-> END\n",
            "INCLUDE chapters/b.ink\nBEN\nHi. {price(2)}\n-> market\n",
        ],
    ),
    (
        "a.ink",
        &[
            "=== shop ===\nWelcome.\n+ [Look] You look.\n-> shop\n* [Go] -> END\n",
            "INCLUDE chapters/b.ink\n=== shop ===\nIt costs {price(3)}.\n-> market\n",
            "VAR gold = 1\n=== shop ===\n~ gold = gold + 1\n{gold} coins.\n-> END\n",
        ],
    ),
    (
        "chapters/b.ink",
        &[
            "=== market ===\n= stall\nFish.\n-> END\n=== function price(of) ===\n~ return of * 2\n",
            "INCLUDE ../shared/d.ink\nCONST TAX = 2\n=== market ===\n{price(1)}\n-> END\n",
            "EXTERNAL price(of)\n=== market ===\nClosed.\n-> DONE\n",
        ],
    ),
    (
        "../shared/c.ink",
        &[
            "INCLUDE ../shared/d.ink\n=== inn ===\nBeds.\n-> END\n",
            "LIST mood = happy, sad\n=== inn ===\n{mood}\n-> END\n",
        ],
    ),
    (
        "../shared/d.ink",
        &[
            "=== function price(of) ===\n~ return of * 3\n",
            "=== function price(of) ===\n~ return \"{of}\"\n",
        ],
    ),
    (
        "main.brink",
        &[
            "use story::town::shop::{haggle};\nvar gold = 3\nflow main() {\n  Hi. {gold}\n  -> haggle\n}\n",
            "flow main() {\n  BEN\n  Hi there.\n  -> END\n}\n",
        ],
    ),
    (
        "a.brink",
        &[
            "pub fn price(of: int): int {\n  return of * 2;\n}\n",
            "pub struct Coin {\n  worth: int\n}\n",
        ],
    ),
    (
        "town/shop.brink",
        &[
            "use story::a::{price};\npub flow haggle() {\n  It costs {price(3)}.\n  -> END\n}\n",
            "pub flow haggle() {\n  VENDOR\n  Closed.\n  -> END\n}\n",
        ],
    ),
    (
        "rules.brink",
        &[
            "@[convention(claims = \"^(?<name>[A-Z]+)$\", order = 10)]\nfn cue(name: string) {\n  return name;\n}\n",
        ],
    ),
    (
        "host.json",
        &[
            "{\"functions\": [{\"name\": \"price\", \"params\": [{\"name\": \"of\", \"type\": \"int\"}]}]}",
        ],
    ),
];

/// How many of [`SETTINGS`] work and name a main file. They come first.
const WORKING_SETTINGS: usize = 5;

#[derive(Debug, Clone)]
enum Step {
    /// The author types in a file.
    Type(&'static str, String),
    Save(&'static str),
    Close(&'static str),
    /// Another program writes, deletes or renames a file.
    Write(&'static str, String),
    Delete(&'static str),
    Rename(&'static str, &'static str),
    MainFile(Option<&'static str>),
    Overrides(Box<OptionOverrides>),
}

fn lines(from: &'static [&'static str]) -> impl Strategy<Value = String> {
    subsequence(from, 0..8)
        .prop_shuffle()
        .prop_map(|lines| lines.join("\n") + "\n")
}

fn text_for(path: &'static str) -> BoxedStrategy<String> {
    let owned = |texts| select(texts).prop_map(str::to_owned);
    match path {
        CONFIG => owned(SETTINGS).boxed(),
        "host.json" | "lines.json" => owned(HOST).boxed(),
        _ => {
            let mixed = lines(if Language::of(path) == Language::Native {
                NATIVE
            } else {
                INK
            });
            match WORKING.iter().find(|(working, _)| *working == path) {
                Some((_, texts)) => prop_oneof![owned(texts), mixed].boxed(),
                None => mixed.boxed(),
            }
        }
    }
}

fn step() -> impl Strategy<Value = Step> {
    let path = || select(PATHS);
    let with_text = || path().prop_flat_map(|path| (Just(path), text_for(path)));
    let main = select(&[
        None,
        Some("main.ink"),
        Some("main.brink"),
        Some("chapters/b.ink"),
    ]);
    let overrides = (
        select(&[None, Some(Dialect::Brink), Some(Dialect::StrictInk)]),
        select(&[None, Some(TypePolicy::Strict)]),
        any::<(bool, bool)>(),
    )
        .prop_map(|(dialect, types, (debug_info, manifest))| OptionOverrides {
            dialect,
            types,
            debug_info,
            host_manifest: if manifest {
                ManifestSource::FromConfig
            } else {
                ManifestSource::NotLoaded
            },
            ..OptionOverrides::default()
        });
    prop_oneof![
        8 => with_text().prop_map(|(path, text)| Step::Type(path, text)),
        3 => path().prop_map(Step::Save),
        2 => path().prop_map(Step::Close),
        6 => with_text().prop_map(|(path, text)| Step::Write(path, text)),
        2 => path().prop_map(Step::Delete),
        2 => (path(), path()).prop_map(|(from, to)| Step::Rename(from, to)),
        1 => main.prop_map(Step::MainFile),
        1 => overrides.prop_map(|overrides| Step::Overrides(Box::new(overrides))),
    ]
}

/// The files on disk before any edits.
fn disk() -> impl Strategy<Value = BTreeMap<&'static str, String>> {
    let config = select(&SETTINGS[..WORKING_SETTINGS]).prop_map(|text| (CONFIG, text.to_owned()));
    let files = subsequence(WORKING, 4..=WORKING.len()).prop_flat_map(|files| {
        let files = files.into_iter();
        files
            .map(|(path, texts)| (Just(path), select(texts).prop_map(str::to_owned)))
            .collect::<Vec<_>>()
    });
    (prop::option::weighted(0.9, config), files)
        .prop_map(|(config, files)| files.into_iter().chain(config).collect())
}

/// The disk and the program that has the project open.
#[derive(Default)]
struct World {
    disk: BTreeMap<&'static str, String>,
    unsaved: BTreeMap<&'static str, String>,
    main: Option<&'static str>,
    overrides: OptionOverrides,
}

impl World {
    fn take(&mut self, step: Step) -> Vec<Change> {
        let changes = self.changes_of(step);
        // Text that is the same as on disk has nothing to save.
        let disk = &self.disk;
        self.unsaved
            .retain(|path, text| disk.get(path) != Some(text));
        changes
    }

    fn changes_of(&mut self, step: Step) -> Vec<Change> {
        let path = |path: &str| path.to_owned();
        match step {
            // Files outside the project can't be edited.
            Step::Type(file, _) if file.starts_with("../") => Vec::new(),
            Step::Type(file, text) => {
                self.unsaved.insert(file, text.clone());
                vec![Change::Edited {
                    path: path(file),
                    text,
                }]
            }
            Step::Save(file) => {
                let Some(text) = self.unsaved.remove(file) else {
                    return Vec::new();
                };
                self.disk.insert(file, text.clone());
                vec![Change::Saved {
                    path: path(file),
                    text,
                }]
            }
            Step::Close(file) => {
                self.unsaved.remove(file);
                vec![Change::Closed { path: path(file) }]
            }
            Step::Write(file, text) => {
                self.disk.insert(file, text);
                vec![self.on_disk(file)]
            }
            Step::Delete(file) => {
                self.disk.remove(file);
                vec![self.on_disk(file)]
            }
            Step::Rename(from, to) => {
                let Some(text) = self.disk.remove(from) else {
                    return Vec::new();
                };
                self.disk.insert(to, text);
                vec![self.on_disk(from), self.on_disk(to)]
            }
            Step::MainFile(main) => {
                self.main = main;
                vec![Change::MainFile(main.map(path))]
            }
            Step::Overrides(overrides) => {
                self.overrides = (*overrides).clone();
                vec![Change::Overrides(*overrides)]
            }
        }
    }

    fn on_disk(&self, path: &str) -> Change {
        let found = match self.disk.get(path) {
            Some(text) => Found::Text(text.clone()),
            // The author has allowed `../shared` and nothing else.
            None if path.starts_with("../") && !path.starts_with("../shared/") => {
                Found::NotAllowed("Not allowed.".to_owned())
            }
            None => Found::Missing,
        };
        Change::OnDisk {
            path: path.to_owned(),
            found,
        }
    }

    /// What a program reports: everything in the project's folder, and what it
    /// watches outside.
    fn report(&self, project: &mut LiveProject, changes: Vec<Change>) {
        let watched: Vec<String> = project.referenced_files().map(str::to_owned).collect();
        project.apply(changes.into_iter().filter(|change| match change {
            Change::OnDisk { path, .. } => !path.starts_with("../") || watched.contains(path),
            _ => true,
        }));
        self.answer(project);
    }

    fn answer(&self, project: &mut LiveProject) {
        for _ in 0..20 {
            let needed: Vec<Change> = project
                .needed_files()
                .map(|path| self.on_disk(path))
                .collect();
            if needed.is_empty() {
                return;
            }
            project.apply(needed);
        }
        assert!(
            project.needed_files().next().is_none(),
            "the project keeps asking for files"
        );
    }

    /// Open the project as it is now.
    fn open(&self) -> LiveProject {
        let mut project = LiveProject::new();
        let in_folder = self.disk.keys().filter(|path| !path.starts_with("../"));
        let mut changes: Vec<Change> = in_folder.map(|path| self.on_disk(path)).collect();
        changes.push(Change::MainFile(self.main.map(str::to_owned)));
        changes.push(Change::Overrides(self.overrides.clone()));
        project.apply(changes);
        self.answer(&mut project);
        let edits = self.unsaved.iter().map(|(path, text)| Change::Edited {
            path: (*path).to_owned(),
            text: text.clone(),
        });
        project.apply(edits);
        self.answer(&mut project);
        project
    }
}

fn is_config_broken(project: &LiveProject) -> bool {
    matches!(project.settings().error, Some(SettingsError::Config(_)))
}

/// Everything a project says, with paths in place of file numbers.
fn answers(project: &LiveProject) -> BTreeMap<String, String> {
    let db = project.db();
    let path = |id: FileId| db.file_path(id).unwrap_or("?").to_owned();
    let diagnostics = |found: &[Diagnostic]| {
        let mut lines: Vec<String> = found
            .iter()
            .map(|d| format!("{} {:?} {:?} {}", path(d.file), d.range, d.code, d.message))
            .collect();
        lines.sort();
        lines.join("\n")
    };
    let problems = |found: &[Problem]| {
        let one = |problem: &Problem| {
            let what = diagnostics(std::slice::from_ref(&problem.diagnostic));
            format!("{:?} {what}", problem.severity)
        };
        let lines: Vec<String> = found.iter().map(one).collect();
        lines.join("\n")
    };

    let mut said = BTreeMap::new();
    let mut say = |what: String, answer: String| {
        said.insert(what, answer);
    };
    let settings = project.settings();
    say("settings".to_owned(), format!("{settings:#?}"));
    say("main file".to_owned(), format!("{:?}", project.main_file()));
    let referenced: Vec<&str> = project.referenced_files().collect();
    say("referenced".to_owned(), referenced.join("\n"));

    let mut files: Vec<(String, FileId)> = db.file_ids().map(|id| (path(id), id)).collect();
    files.sort();
    let names: Vec<&str> = files.iter().map(|(path, _)| path.as_str()).collect();
    say("files".to_owned(), names.join("\n"));
    // The library's own files are the same whatever the author does.
    for (path, id) in files.iter().filter(|(_, id)| !db.is_library_file(*id)) {
        say(
            format!("{path}: text"),
            db.source(*id).unwrap_or("?").to_owned(),
        );
        say(
            format!("{path}: errors"),
            problems(&project.diagnostics(path)),
        );
        say(
            format!("{path}: colours"),
            format!("{:?}", db.semantic_tokens(*id)),
        );
        say(
            format!("{path}: lines"),
            format!("{:?}", db.line_contexts(*id)),
        );
    }

    let analysis = db.analysis();
    say("all errors".to_owned(), diagnostics(&analysis.diagnostics));
    let symbols = analysis.index.symbols.values().map(|symbol| {
        let (kind, name) = (symbol.kind, &symbol.name);
        format!(
            "{:?} {kind:?} {name} {} {:?}",
            symbol.id,
            path(symbol.file),
            symbol.range
        )
    });
    let mut symbols: Vec<String> = symbols.collect();
    symbols.sort();
    say("names".to_owned(), symbols.join("\n"));
    let links = analysis.resolutions.iter();
    let links = links.map(|r| format!("{} {:?} -> {:?}", path(r.file), r.range, r.target));
    let mut links: Vec<String> = links.collect();
    links.sort();
    say("references".to_owned(), links.join("\n"));

    let mut compiled = String::new();
    match project.compile() {
        Ok(product) => {
            let _ = writeln!(compiled, "errors:\n{}", diagnostics(&product.errors));
            let _ = writeln!(compiled, "warnings:\n{}", diagnostics(&product.warnings));
            let _ = writeln!(compiled, "{:#?}", product.story);
        }
        Err(blocked) => compiled = blocked.to_string(),
    }
    say("story".to_owned(), compiled);
    said
}

fn assert_same(live: &LiveProject, fresh: &LiveProject) -> Result<(), TestCaseError> {
    let (live, fresh) = (answers(live), answers(fresh));
    for (what, expected) in &fresh {
        let found = live.get(what).map_or("(nothing)", String::as_str);
        if found != expected {
            let at = found
                .lines()
                .zip(expected.lines())
                .position(|(a, b)| a != b);
            let from = at.unwrap_or(0).saturating_sub(3);
            let part = |text: &str| {
                text.lines()
                    .skip(from)
                    .take(8)
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            prop_assert_eq!(part(found), part(expected), "{}, from line {}", what, from);
            prop_assert_eq!(found, expected, "{}", what);
        }
    }
    prop_assert_eq!(live.len(), fresh.len());
    Ok(())
}

/// Make random edits with `runner`, and compare after each batch.
fn run(mut runner: TestRunner) {
    let batches = prop::collection::vec(prop::collection::vec(step(), 1..4), 1..10);
    let result = runner.run(&(disk(), batches), |(disk, batches)| {
        let mut world = World {
            disk,
            ..World::default()
        };
        let mut live = world.open();
        for batch in batches {
            let changes = (batch.into_iter()).flat_map(|step| world.take(step));
            let changes = changes.collect();
            world.report(&mut live, changes);
            let fresh = world.open();
            prop_assert_eq!(is_config_broken(&live), is_config_broken(&fresh));
            if !is_config_broken(&live) {
                assert_same(&live, &fresh)?;
            }
        }
        Ok(())
    });
    if let Err(failure) = result {
        let failure = failure.to_string();
        assert!(failure.is_empty(), "{failure}");
    }
}

#[test]
fn edits_match_a_fresh_start() {
    const THREADS: u8 = 4;
    let config = ProptestConfig {
        failure_persistence: None,
        max_shrink_iters: 2000,
        ..ProptestConfig::default()
    };
    std::thread::scope(|threads| {
        for thread in 0..THREADS {
            let mut config = config.clone();
            threads.spawn(move || {
                // The same cases every time, unless more are asked for.
                run(if std::env::var("PROPTEST_CASES").is_ok() {
                    config.cases = config.cases.div_ceil(THREADS.into());
                    TestRunner::new(config)
                } else {
                    config.cases = 12;
                    let rng = TestRng::from_seed(RngAlgorithm::ChaCha, &[thread; 32]);
                    TestRunner::new_with_rng(config, rng)
                });
            });
        }
    });
}
