//! Asset loader for `.ink` source files (dev mode).
//!
//! Compiles ink source at asset-load time, walking the transitive
//! `INCLUDE` graph asynchronously through Bevy's `AssetReader`. Hot-reload
//! "just works" because every INCLUDE'd file is fetched via
//! [`bevy_asset::LoadContext::read_asset_bytes`], which automatically
//! registers the file as a dependency — when any of them change, Bevy
//! re-runs the loader.
//!
//! Available only when the `dev` feature is enabled. Release builds
//! should pre-compile to `.inkb` and avoid carrying the compiler.
//!
//! Bevy reads files asynchronously and the compiler doesn't read any, so the
//! loader asks a [`LiveProject`] which files it still needs and gives it those
//! until there are none left. What they mean is the same as for every other
//! program that opens a project.

use std::fmt::Write as _;

use bevy_app::App;
use bevy_asset::io::{AssetReaderError, Reader};
use bevy_asset::{AssetLoader, Assets, Handle, LoadContext, ReadAssetBytesError};
use bevy_ecs::resource::Resource;
use bevy_reflect::TypePath;
use brink_compiler::CompileError;
use brink_compiler::project::{self, ProjectFiles};
use brink_db::{Change, Found, LiveProject};
use brink_environment::{
    OptionOverrides, compute_relative_path, is_allowed_include, resolve_include_path,
};
use brink_project_config::{CONFIG_FILE_NAME, ProjectConfig};

use crate::asset::{
    BrinkStoryAsset, LineTablesAsset, ProgramAsset, emit_story_assets, fresh_context,
};

/// The `with_config` override [`BrinkAssetsPlugin::build`](crate::BrinkAssetsPlugin)
/// resolved [`InkLoader::override_config`](InkLoader) from, mirrored into a
/// resource so [`compile_story_inline`] — a freestanding function with only
/// `&mut App`, no `AssetLoader` instance to read a field off of — can see the
/// same value (#1380).
///
/// Inserted once, unconditionally, whenever `BrinkAssetsPlugin` builds, from
/// the same `self.config` that `InkLoader` gets. `None`, like an app without
/// the plugin, is an app that gives itself no settings.
#[derive(Resource, Debug, Clone, Default)]
pub(crate) struct BrinkOverrideConfig(pub(crate) Option<ProjectConfig>);

/// The settings that an app gives itself, for both [`InkLoader`] and
/// [`compile_story_inline`]. What isn't set is left to `brink.toml`.
fn overrides_from_config(config: Option<&ProjectConfig>) -> OptionOverrides {
    OptionOverrides {
        dialect: config.and_then(|c| c.dialect),
        types: config.and_then(|c| c.types),
        lints: config.map_or_default(|c| c.lints.clone()),
        deny_warnings: config.and_then(|c| c.deny_warnings),
        // D6 (`docs/debugger-spec.md` §1.2): no engine-runtime path opts a
        // `bevy-brink` compile into debug info today — that's D9's studio
        // wiring, not this loader's.
        debug_info: false,
        // The host manifest is tooling-only, "never the runtime" (decision
        // log, Track B): a game loading its story does not read the file a
        // `[host] manifest` names, and its asset tree need not hold it.
        // bevy-brink reads the same file for its own `effects` through
        // `CapabilityManifest`, which is a different consumer.
        host_manifest: brink_environment::ManifestSource::NotLoaded,
        ..OptionOverrides::default()
    }
}

/// Asset loader for `.ink` (source) files.
///
/// Opens the project that the story belongs to, compiles and links it, and
/// emits labeled subassets (`#program`, `#line_tables`) just like
/// [`InkbLoader`](crate::InkbLoader). Every file it reads becomes a dependency,
/// so changing one loads the story again.
///
/// The project's folder is the one with the nearest `brink.toml`, from the
/// story's folder up to the top of the assets, or the story's folder if there
/// is none. A farther `brink.toml` isn't read, so editing it changes nothing.
///
/// [`override_config`](Self::override_config), set via
/// [`BrinkPlugin::with_config`](crate::BrinkPlugin::with_config) /
/// [`BrinkAssetsPlugin::with_config`](crate::BrinkAssetsPlugin::with_config),
/// is for settings the app gives itself, passed on as [`OptionOverrides`], which
/// says how they relate to `brink.toml`'s.
#[derive(Default, TypePath)]
pub struct InkLoader {
    /// Settings the app gives itself (#1029). A field that isn't set is left to
    /// `brink.toml`. The lint levels win over it. The dialect and the type
    /// policy have to match it, and choose only when there is none.
    pub override_config: Option<ProjectConfig>,
    /// Folders of the assets that a story can `INCLUDE` from although they are
    /// outside its project's folder, by their paths from the top of the assets.
    pub allowed_includes: Vec<String>,
}

/// Errors that can occur loading an `.ink` source file.
#[derive(Debug, thiserror::Error)]
pub enum InkLoaderError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("source not valid UTF-8: {0}")]
    InvalidUtf8(#[from] std::string::FromUtf8Error),
    #[error("entry path missing or non-UTF-8")]
    BadEntryPath,
    #[error("compile: {}", with_problems(.0))]
    Compile(#[from] CompileError),
    #[error("link error: {0}")]
    Link(#[from] brink_runtime::RuntimeError),
}

/// Errors from [`compile_story_inline`].
#[derive(Debug, thiserror::Error)]
pub enum CompileStoryInlineError {
    #[error("compile: {}", with_problems(.0))]
    Compile(#[from] CompileError),
    #[error("link error: {0}")]
    Link(#[from] brink_runtime::RuntimeError),
}

/// What stopped a compile, with the problems themselves: this is often all that
/// a developer sees of them.
fn with_problems(error: &CompileError) -> String {
    let mut message = error.to_string();
    if let CompileError::Diagnostics(problems) = error {
        for problem in problems {
            let (path, code) = (&problem.path, problem.code.as_str());
            let _ = write!(message, "\n{path}: [{code}] {}", problem.message);
        }
    }
    message
}

/// The only file of a story that [`compile_story_inline`] compiles.
struct Inline<'a> {
    name: &'a str,
    source: &'a str,
}

impl ProjectFiles for Inline<'_> {
    fn native_files(&self) -> std::io::Result<Vec<String>> {
        Ok(Vec::new())
    }

    fn find(&self, path: &str) -> Found {
        if path == self.name {
            Found::Text(self.source.to_owned())
        } else if path == CONFIG_FILE_NAME {
            Found::Missing
        } else {
            let reason = "`compile_story_inline` compiles a single in-memory source; \
                          use `InkLoader`/`AssetServer` for multi-file stories";
            Found::Unreadable(reason.to_owned())
        }
    }
}

/// Log what is wrong with a story's settings that doesn't stop it.
fn log_warnings(project: &LiveProject) {
    for warning in &project.settings().warnings {
        bevy_log::warn!("{warning}");
    }
}

/// Compile an in-memory ink source string straight/// Collapses the four-step dance tests/tools otherwise hand-roll —
/// `brink_compiler::compile` → `brink_runtime::link` →
/// `FlowInstance::new_at_root` (only to obtain the initial context) →
/// hand-inserting `ProgramAsset` + `LineTablesAsset` + `BrinkStoryAsset`
/// into three `Assets<T>` resources — into one call, wrapping the same
/// [`emit_story_assets`]-adjacent logic [`InkLoader`] uses at asset-load
/// time, but synchronously and without the async `AssetServer`.
///
/// It has the settings that the app gives itself with
/// [`BrinkPlugin::with_config`](crate::BrinkPlugin::with_config), like a story
/// that [`InkLoader`] loads (#1380).
///
/// **Call this *after* `app.add_plugins(BrinkPlugin::<M>::with_config(...))`
/// / `BrinkAssetsPlugin::with_config(...)`, not before.** `BrinkOverrideConfig`
/// only exists in `app`'s `World` once `BrinkAssetsPlugin::build` has run,
/// and Bevy runs `Plugin::build` at `add_plugins` time, not at struct
/// construction. Calling `compile_story_inline` *before* that `add_plugins`
/// call finds no `BrinkOverrideConfig` resource yet — the same "absent"
/// case as no plugin at all — and silently compiles under
/// `OptionOverrides::default()` with no diagnostic, even though a
/// `with_config` override is sitting right there waiting to be installed.
/// There is no runtime check for it: a function that only has the app can't tell
/// "no settings" from "settings whose plugin isn't there yet". See
/// `compile_story_inline_before_plugin_add_silently_falls_back_to_default`
/// for the regression pinning this fallback.
///
/// `name` is what the source is called in errors. It is the only file there is,
/// so an `INCLUDE` in it is an error, and there is no `brink.toml`.
///
/// `app` must already have `AssetPlugin` (or equivalent) installed, so
/// `Assets<ProgramAsset>`, `Assets<LineTablesAsset>`, and
/// `Assets<BrinkStoryAsset>` exist as resources — the same precondition
/// `BrinkPlugin` itself has.
pub fn compile_story_inline(
    app: &mut App,
    name: &str,
    source: &str,
) -> Result<Handle<BrinkStoryAsset>, CompileStoryInlineError> {
    let override_config = app
        .world()
        .get_resource::<BrinkOverrideConfig>()
        .and_then(|r| r.0.as_ref());
    let overrides = overrides_from_config(override_config);
    let live = project::open(&Inline { name, source }, name, &overrides)
        .map_err(|error| CompileError::Blocked(error.to_string()))?;
    log_warnings(&live);
    let output = project::compile(&live)?;
    let (program, tables) = brink_runtime::link(&output.data)?;
    let initial_context = fresh_context(&program);

    let world = app.world_mut();
    let program_handle = world
        .resource_mut::<Assets<ProgramAsset>>()
        .add(ProgramAsset {
            program,
            initial_context,
            effect_rows: output.data.effect_rows,
        });
    let line_tables_handle = world
        .resource_mut::<Assets<LineTablesAsset>>()
        .add(LineTablesAsset { tables });
    Ok(world
        .resource_mut::<Assets<BrinkStoryAsset>>()
        .add(BrinkStoryAsset {
            program: program_handle,
            line_tables: line_tables_handle,
        }))
}

/// The folders above a file, nearest first, up to `""`, which is the top of the
/// assets: `["stories/ch1", "stories", ""]` for `"stories/ch1/intro.ink"`.
fn ancestor_dirs(entry_path: &str) -> Vec<String> {
    let mut dirs = Vec::new();
    let mut current = match entry_path.rfind('/') {
        Some(i) => &entry_path[..i],
        None => "",
    };
    loop {
        dirs.push(current.to_string());
        if current.is_empty() {
            break;
        }
        current = match current.rfind('/') {
            Some(i) => &current[..i],
            None => "",
        };
    }
    dirs
}

/// The files of a project in Bevy's assets.
struct AssetFolder<'a, 'b> {
    assets: &'a mut LoadContext<'b>,
    /// The path of the project's `brink.toml`, which doesn't have to be there.
    config: String,
    /// The folders outside the project's that the story can include from, by
    /// their paths from the project's folder.
    allowed_includes: Vec<String>,
}

impl<'a, 'b> AssetFolder<'a, 'b> {
    /// Find the folder of the project that the story at `main` belongs to, and
    /// what its `brink.toml` is.
    async fn of(
        main: &str,
        assets: &'a mut LoadContext<'b>,
        allowed_includes: &[String],
    ) -> (Self, Found) {
        let folders = ancestor_dirs(main);
        let in_folder = |folder: &str| match folder {
            "" => CONFIG_FILE_NAME.to_owned(),
            folder => format!("{folder}/{CONFIG_FILE_NAME}"),
        };
        let mut config = in_folder(&folders[0]);
        let mut found = Found::Missing;
        for folder in &folders {
            let candidate = in_folder(folder);
            let text = read(assets, &candidate).await;
            if text != Found::Missing {
                (config, found) = (candidate, text);
                break;
            }
        }
        let allowed = allowed_includes.iter();
        let allowed_includes = allowed
            .map(|folder| compute_relative_path(&config, folder.trim_end_matches('/')))
            .collect();
        let folder = Self {
            assets,
            config,
            allowed_includes,
        };
        (folder, found)
    }

    /// What there is at a path from the project's folder.
    async fn find(&mut self, path: &str) -> Found {
        let asset = resolve_include_path(&self.config, path);
        if !is_allowed_include(path, &self.allowed_includes) {
            let folder = asset.rsplit_once('/').map_or("", |(folder, _)| folder);
            return Found::NotAllowed(format!(
                "To use it, add `.allow_include(\"{folder}\")` to `BrinkPlugin`"
            ));
        }
        read(self.assets, &asset).await
    }
}

/// Read an asset, which becomes a dependency of the one that is loading.
async fn read(assets: &mut LoadContext<'_>, path: &str) -> Found {
    match assets.read_asset_bytes(path.to_owned()).await {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(text) => Found::Text(text),
            Err(error) => Found::Unreadable(error.to_string()),
        },
        Err(ReadAssetBytesError::AssetReaderError(AssetReaderError::NotFound(_))) => Found::Missing,
        Err(error) => Found::Unreadable(error.to_string()),
    }
}

impl AssetLoader for InkLoader {
    type Asset = BrinkStoryAsset;
    type Settings = ();
    type Error = InkLoaderError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &Self::Settings,
        load_context: &mut LoadContext<'_>,
    ) -> Result<Self::Asset, Self::Error> {
        let entry_path = load_context
            .path()
            .path()
            .to_str()
            .ok_or(InkLoaderError::BadEntryPath)?
            .to_string();

        let mut entry_bytes = Vec::new();
        reader.read_to_end(&mut entry_bytes).await?;
        let entry_source = String::from_utf8(entry_bytes)?;

        let (mut folder, config) =
            AssetFolder::of(&entry_path, load_context, &self.allowed_includes).await;
        let main = compute_relative_path(&folder.config, &entry_path);
        let on_disk = |path: &str, found| Change::OnDisk {
            path: path.to_owned(),
            found,
        };
        let mut live = LiveProject::new();
        live.apply([
            Change::MainFile(Some(main.clone())),
            Change::Overrides(overrides_from_config(self.override_config.as_ref())),
            Change::ConfigShownAs(folder.config.clone()),
            on_disk(CONFIG_FILE_NAME, config),
            on_disk(&main, Found::Text(entry_source)),
        ]);
        // Every answer is the last word on its file, so this ends.
        loop {
            let needed: Vec<String> = live.needed_files().map(str::to_owned).collect();
            if needed.is_empty() {
                break;
            }
            let mut answers = Vec::new();
            for path in needed {
                answers.push(on_disk(&path, folder.find(&path).await));
            }
            live.apply(answers);
        }
        log_warnings(&live);
        let output = project::compile(&live)?;
        let (program, tables) = brink_runtime::link(&output.data)?;
        Ok(emit_story_assets(
            load_context,
            program,
            tables,
            output.data.effect_rows,
        ))
    }

    fn extensions(&self) -> &[&str] {
        &["ink"]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compile_story_inline_inserts_assets_and_returns_handle() {
        let mut app = crate::test_support::make_test_app();

        let handle = compile_story_inline(&mut app, "inline.ink", "VAR mood = 3\n-> END\n")
            .expect("inline source compiles and links");

        let world = app.world();
        let story = world
            .resource::<Assets<BrinkStoryAsset>>()
            .get(&handle)
            .expect("story asset inserted");
        let program_asset = world
            .resource::<Assets<ProgramAsset>>()
            .get(&story.program)
            .expect("program asset inserted");
        assert_eq!(program_asset.program.global_index("mood"), Some(0));
        assert!(
            world
                .resource::<Assets<LineTablesAsset>>()
                .get(&story.line_tables)
                .is_some(),
            "line tables asset inserted"
        );
    }

    #[test]
    fn compile_story_inline_surfaces_compile_error() {
        let mut app = crate::test_support::make_test_app();

        let err = compile_story_inline(&mut app, "broken.ink", "-> nowhere_knot\n")
            .expect_err("a divert to an undeclared knot should not compile");
        assert!(
            matches!(err, CompileStoryInlineError::Compile(_)),
            "got {err:?}"
        );
    }

    /// Without a `brink.toml` a story is strict ink, which doesn't have
    /// `#@private` (#1372).
    #[test]
    fn compile_story_inline_has_no_brink_toml_and_uses_default_dialect() {
        let mut app = crate::test_support::make_test_app();

        let err = compile_story_inline(
            &mut app,
            "inline.ink",
            "#@private\nVAR secret = 0\n-> END\n",
        )
        .expect_err("brink-extension syntax should be rejected under the default dialect");
        assert!(
            matches!(err, CompileStoryInlineError::Compile(_)),
            "got {err:?}"
        );
    }

    /// There is nothing to include, and the error says what to use instead: it
    /// is often all that a developer sees.
    #[test]
    fn compile_story_inline_says_what_to_use_for_a_story_with_an_include() {
        let mut app = crate::test_support::make_test_app();

        let err = compile_story_inline(&mut app, "inline.ink", "INCLUDE missing.ink\n-> END\n")
            .expect_err("there is only one file");
        let message = err.to_string();
        assert!(message.contains("inline.ink: [E202]"), "{message}");
        assert!(
            message.contains("use `InkLoader`/`AssetServer`"),
            "{message}"
        );
    }

    // ── `with_config` reaches `compile_story_inline` too (#1380) ───────
    //
    // `compile_story_inline_has_no_brink_toml_and_uses_default_dialect`
    // above pins the no-override baseline: `#@private` is rejected under
    // the default `StrictInk` dialect. These two tests prove a
    // `BrinkPlugin::with_config` override actually reaches this entry
    // point too (it didn't, pre-#1380 — see the removed "one override
    // channel is still divergent" doc note this PR replaces), each picking
    // a fixture whose outcome only the override — not the default policy
    // — can flip (house rule 19q).

    /// `dialect = Brink`, set via `BrinkPlugin::with_config`, must reach
    /// `compile_story_inline`'s settings the same way it
    /// already reaches `InkLoader::load` — proven by compiling the same
    /// `#@private` brink-extension source the no-override baseline test
    /// rejects.
    #[test]
    fn compile_story_inline_reaches_plugin_with_config_dialect_override() {
        use brink_project_config::Dialect;

        let mut app = bevy_app::App::new();
        app.add_plugins(bevy_asset::AssetPlugin::default());
        app.add_plugins(
            crate::BrinkPlugin::<()>::default().with_config(ProjectConfig {
                dialect: Some(Dialect::Brink),
                ..ProjectConfig::default()
            }),
        );

        compile_story_inline(
            &mut app,
            "inline.ink",
            "#@private\nVAR secret = 0\n-> END\n",
        )
        .expect(
            "dialect = Brink override should reach compile_story_inline and permit \
                 brink-extension syntax the default dialect rejects",
        );
    }

    /// The `[lints] deny-warnings` tier (#1394's addition to the same
    /// `OptionOverrides` seam) reaches `compile_story_inline` too, not just
    /// `dialect`/`types` — a logic line with no effect (`~` alone,
    /// `DiagnosticCode::E014`, `Warning` by default) compiles cleanly with
    /// no override, but a `deny_warnings = true` override relevels it to a
    /// blocking `Error`.
    #[test]
    fn compile_story_inline_reaches_plugin_with_config_deny_warnings_override() {
        let mut app = bevy_app::App::new();
        app.add_plugins(bevy_asset::AssetPlugin::default());
        app.add_plugins(
            crate::BrinkPlugin::<()>::default().with_config(ProjectConfig {
                deny_warnings: Some(true),
                ..ProjectConfig::default()
            }),
        );

        let err = compile_story_inline(&mut app, "inline.ink", "Hello.\n~\n-> END\n")
            .expect_err("deny_warnings override should relevel E014 to a blocking error");
        assert!(
            matches!(err, CompileStoryInlineError::Compile(_)),
            "got {err:?}"
        );
    }

    /// Negative control for the two tests above (house rule 19q): the same
    /// `deny_warnings`-sensitive source compiles cleanly with no
    /// `with_config` override at all, so the override above is what
    /// actually flips the outcome, not something else about the fixture.
    #[test]
    fn compile_story_inline_without_config_leaves_e014_a_warning() {
        let mut app = crate::test_support::make_test_app();

        compile_story_inline(&mut app, "inline.ink", "Hello.\n~\n-> END\n")
            .expect("E014 is a Warning, never blocking, with no deny_warnings override");
    }

    /// An untyped function parameter, called with an argument — same fixture
    /// (and same reasoning) as `config_discovery_tests`'
    /// `UNTYPED_PARAM_SOURCE`: `dialect = Brink`'s own resolved-policy
    /// default is `Strict`, which rejects it with 2 diagnostics; only an
    /// explicit `types = Gradual` override compiles it.
    const UNTYPED_PARAM_SOURCE: &str =
        "=== function f(x) ===\n~ return x\n\n=== start ===\n{f(1)}\n-> END\n";

    /// `types = Gradual`, set via `BrinkPlugin::with_config` alongside
    /// `dialect = Brink`, must reach `compile_story_inline`'s `the project`
    /// call the same way it already reaches `InkLoader::load`
    /// (`plugin_with_config_types_reaches_ink_loader` in
    /// `config_discovery_tests`) — mirrored here since #1380's fix covers
    /// `compile_story_inline` too, not just `InkLoader` (house rule 19q: the
    /// dialect-keyed default alone, `Strict`, still rejects
    /// `UNTYPED_PARAM_SOURCE`, so only the `types` override can flip this
    /// outcome).
    #[test]
    fn compile_story_inline_reaches_plugin_with_config_types_override() {
        use brink_project_config::{Dialect, TypePolicy};

        let mut app = bevy_app::App::new();
        app.add_plugins(bevy_asset::AssetPlugin::default());
        app.add_plugins(
            crate::BrinkPlugin::<()>::default().with_config(ProjectConfig {
                dialect: Some(Dialect::Brink),
                types: Some(TypePolicy::Gradual),
                ..ProjectConfig::default()
            }),
        );

        compile_story_inline(&mut app, "inline.ink", UNTYPED_PARAM_SOURCE).expect(
            "types = Gradual override should reach compile_story_inline and permit the \
             untyped parameter the dialect-keyed Strict default rejects",
        );
    }

    /// A per-code `[lints]` override (not just the blanket `deny_warnings`
    /// knob already covered above) must reach `compile_story_inline` too —
    /// mirrors `plugin_override_lints_wins_over_conflicting_asset` /
    /// `plugin_with_config_dialect_reaches_ink_loader`'s `[lints]` coverage
    /// for `InkLoader`, but through `compile_story_inline`'s
    /// `BrinkOverrideConfig` channel.
    #[test]
    fn compile_story_inline_reaches_plugin_with_config_per_code_lint_override() {
        let mut app = bevy_app::App::new();
        app.add_plugins(bevy_asset::AssetPlugin::default());

        let mut lints = std::collections::BTreeMap::new();
        lints.insert("E014".to_owned(), brink_project_config::LintLevel::Deny);
        app.add_plugins(
            crate::BrinkPlugin::<()>::default().with_config(ProjectConfig {
                lints,
                ..ProjectConfig::default()
            }),
        );

        let err = compile_story_inline(&mut app, "inline.ink", "Hello.\n~\n-> END\n").expect_err(
            "a per-code `[lints] E014 = deny` override should relevel E014 \
                to a blocking error",
        );
        assert!(
            matches!(err, CompileStoryInlineError::Compile(_)),
            "got {err:?}"
        );
    }

    /// #1380 review finding: `compile_story_inline` reads
    /// `BrinkOverrideConfig` out of `app.world()` at call time, but that
    /// resource is only inserted once `BrinkAssetsPlugin::build` actually
    /// runs — which happens at `app.add_plugins(...)` time, not at
    /// `BrinkPlugin::with_config(...)` construction time. Calling
    /// `compile_story_inline` *before* `add_plugins` finds no
    /// `BrinkOverrideConfig` in the world at all — indistinguishable from
    /// "no `BrinkAssetsPlugin` ever added" — and silently falls back to
    /// `OptionOverrides::default()`, dropping the override with no
    /// diagnostic. This pins that fallback so it can't drift into something
    /// else (e.g. a panic) unnoticed; see `compile_story_inline`'s doc
    /// comment for the full hazard.
    #[test]
    fn compile_story_inline_before_plugin_add_silently_falls_back_to_default() {
        use brink_project_config::Dialect;

        let mut app = bevy_app::App::new();
        app.add_plugins(bevy_asset::AssetPlugin::default());

        // Deliberately NOT added yet -- `compile_story_inline` runs first.
        let pending_plugin = crate::BrinkPlugin::<()>::default().with_config(ProjectConfig {
            dialect: Some(Dialect::Brink),
            ..ProjectConfig::default()
        });

        let err = compile_story_inline(
            &mut app,
            "inline.ink",
            "#@private\nVAR secret = 0\n-> END\n",
        )
        .expect_err(
            "with no BrinkOverrideConfig resource yet inserted, the default StrictInk \
             dialect must still reject brink-extension syntax -- the override cannot \
             reach a call made before its plugin builds",
        );
        assert!(
            matches!(err, CompileStoryInlineError::Compile(_)),
            "got {err:?}"
        );

        // Adding the plugin after the fact doesn't retroactively help the
        // already-failed call above -- but confirms the override itself is
        // wired correctly (would reach a *subsequent* call), isolating the
        // failure above to ordering, not a broken override.
        app.add_plugins(pending_plugin);
        compile_story_inline(
            &mut app,
            "inline.ink",
            "#@private\nVAR secret = 0\n-> END\n",
        )
        .expect("once the plugin has built, the same override now reaches the same call");
    }

    // ── ancestor_dirs (#1029 bounded walk-up) ───────────────────────────

    #[test]
    fn ancestor_dirs_nested_entry_climbs_to_root() {
        assert_eq!(
            ancestor_dirs("stories/ch1/intro.ink"),
            vec![
                "stories/ch1".to_string(),
                "stories".to_string(),
                String::new()
            ]
        );
    }

    #[test]
    fn ancestor_dirs_root_entry_is_just_root() {
        assert_eq!(ancestor_dirs("intro.ink"), vec![String::new()]);
    }

    #[test]
    fn ancestor_dirs_single_directory_level() {
        assert_eq!(
            ancestor_dirs("stories/intro.ink"),
            vec!["stories".to_string(), String::new()]
        );
    }
}

/// Integration tests for #1029 (`brink.toml` discovery through the async
/// `AssetReader`): the bounded ancestor walk-up, the plugin-override
/// precedence, and hot-reload — all driven through a real `AssetServer`
/// against an in-memory `AssetSource`
/// ([`bevy_asset::io::memory::Dir`]/`MemoryAssetReader`), mirroring
/// `bevy_asset`'s own `create_app` test pattern. In-memory (not a real
/// temp directory) so these tests are hermetic and can freely rewrite file
/// content for the hot-reload case without touching disk or a file
/// watcher.
#[cfg(test)]
mod config_discovery_tests {
    use std::path::Path;

    use bevy_app::TaskPoolPlugin;
    use bevy_asset::io::memory::{Dir, MemoryAssetReader};
    use bevy_asset::io::{AssetSourceBuilder, AssetSourceId};
    use bevy_asset::{AssetApp, AssetPlugin, AssetServer, LoadState};
    use brink_project_config::{Dialect, TypePolicy};

    use super::{InkLoader, ProjectConfig};
    use crate::asset::{BrinkStoryAsset, LineTablesAsset, ProgramAsset};

    /// A brink-extension form (`#@private`) that the default `StrictInk`
    /// dialect rejects (E051-class dialect-gate diagnostic,
    /// `brink-analyzer`'s `dialect_gate`) but `dialect = brink` compiles —
    /// the reachability proof #1029 calls for: a bevy story with
    /// `dialect = brink` in a sibling `brink.toml` compiles a
    /// brink-extension form that fails under the default.
    const BRINK_ONLY_SOURCE: &str = "#@private\nVAR secret = 0\n-> END\n";

    /// A logic line with no effect (`~` alone) — `DiagnosticCode::E014`,
    /// `Warning` by default (mirrors `brink_environment`'s own `E014_SOURCE`
    /// fixture, `crates/internal/brink-environment/src/lib.rs`). Compiles
    /// cleanly under the default policy; only relevels to a blocking `Error`
    /// (and so a `Failed` load) once `[lints]` denies it or sets
    /// `deny-warnings` (issue #1394).
    const E014_SOURCE: &str = "Hello.\n~\n-> END\n";

    /// An untyped function parameter (`f(x)`, no `: type` annotation) called
    /// with an argument: `dialect = Brink`'s own resolved-policy default is
    /// `Strict` (`AnalysisOptions::type_policy`), which rejects an untyped
    /// param with 2 diagnostics — only an explicit `types = gradual`
    /// override compiles it. Verified against this crate's own `brink`
    /// CLI: `brink compile fnreturn.ink --dialect brink` exits 1 with 2
    /// diagnostics; `--dialect brink --types gradual` exits 0.
    ///
    /// Replaces a prior `STRUCT NPC = ...; VAR npc = NPC#{...}` fixture that
    /// was meant to hit `E075` (struct literals as declaration defaults) but
    /// didn't — it compiled cleanly under `types = strict` too (verified the
    /// same way), so the `types` override test built on it was vacuous
    /// (house rule 19q; #1426 w52 review).
    const UNTYPED_PARAM_SOURCE: &str =
        "=== function f(x) ===\n~ return x\n\n=== start ===\n{f(1)}\n-> END\n";

    /// Build an `App` with an in-memory `AssetSource` and just enough
    /// registered (asset types + the dev-mode `InkLoader`) to drive a real
    /// `AssetServer::load` through [`InkLoader::load`] end to end, without
    /// pulling in all of `BrinkPlugin`'s systems.
    fn make_memory_asset_app() -> (bevy_app::App, Dir) {
        let mut app = bevy_app::App::new();
        let dir = Dir::default();
        let dir_clone = dir.clone();
        app.register_asset_source(
            AssetSourceId::Default,
            AssetSourceBuilder::new(move || {
                Box::new(MemoryAssetReader {
                    root: dir_clone.clone(),
                })
            }),
        )
        .add_plugins((
            TaskPoolPlugin::default(),
            AssetPlugin {
                watch_for_changes_override: Some(false),
                use_asset_processor_override: Some(false),
                ..Default::default()
            },
        ));
        app.init_asset::<BrinkStoryAsset>();
        app.init_asset::<ProgramAsset>();
        app.init_asset::<LineTablesAsset>();
        app.register_asset_loader(InkLoader::default());
        (app, dir)
    }

    /// Same as [`make_memory_asset_app`], except the `.ink` loader is wired
    /// through the *real* [`crate::plugin::BrinkAssetsPlugin::with_config`]
    /// plugin-build path instead of a hand-constructed `InkLoader {
    /// override_config }`. Every other case in `config_discovery_tests`
    /// constructs `InkLoader` directly, which only proves
    /// `InkLoader::override_config`'s own behavior — not that
    /// `BrinkPlugin::with_config` / `BrinkAssetsPlugin::with_config`
    /// actually thread an override into it (`with_config` ->
    /// `with_config_option` -> `BrinkAssetsPlugin::build` ->
    /// `InkLoader { override_config }`). Use this builder for any test
    /// whose claim is specifically about `with_config`'s reachability.
    fn make_memory_asset_app_with_config(config: ProjectConfig) -> (bevy_app::App, Dir) {
        let mut app = bevy_app::App::new();
        let dir = Dir::default();
        let dir_clone = dir.clone();
        app.register_asset_source(
            AssetSourceId::Default,
            AssetSourceBuilder::new(move || {
                Box::new(MemoryAssetReader {
                    root: dir_clone.clone(),
                })
            }),
        )
        .add_plugins((
            TaskPoolPlugin::default(),
            AssetPlugin {
                watch_for_changes_override: Some(false),
                use_asset_processor_override: Some(false),
                ..Default::default()
            },
            crate::plugin::BrinkAssetsPlugin::default().with_config(config),
        ));
        (app, dir)
    }

    /// Same as [`make_memory_asset_app_with_config`], but wired through
    /// [`crate::BrinkPlugin::with_config`] instead of
    /// [`crate::plugin::BrinkAssetsPlugin::with_config`] directly — proves
    /// the two-hop delegation (`BrinkPlugin::build` ->
    /// `BrinkAssetsPlugin::with_config_option` -> `InkLoader {
    /// override_config }`) a host adding the marker-parameterized plugin
    /// actually goes through, not just `BrinkAssetsPlugin` in isolation.
    fn make_memory_asset_app_via_brink_plugin_with_config(
        config: ProjectConfig,
    ) -> (bevy_app::App, Dir) {
        let mut app = bevy_app::App::new();
        let dir = Dir::default();
        let dir_clone = dir.clone();
        app.register_asset_source(
            AssetSourceId::Default,
            AssetSourceBuilder::new(move || {
                Box::new(MemoryAssetReader {
                    root: dir_clone.clone(),
                })
            }),
        )
        .add_plugins((
            TaskPoolPlugin::default(),
            AssetPlugin {
                watch_for_changes_override: Some(false),
                use_asset_processor_override: Some(false),
                ..Default::default()
            },
            crate::BrinkPlugin::<()>::default().with_config(config),
        ));
        (app, dir)
    }

    /// Poll `app.update()` until `predicate` returns `Some`, bounded so a
    /// stuck load fails the test instead of hanging the suite (guard
    /// against unbounded growth).
    fn run_until<T>(
        app: &mut bevy_app::App,
        mut predicate: impl FnMut(&mut bevy_app::App) -> Option<T>,
    ) -> Option<T> {
        for _ in 0..2000 {
            app.update();
            let hit = predicate(app);
            if hit.is_some() {
                return hit;
            }
        }
        None
    }

    /// Poll until the handle reaches `Loaded`. Also stops early on `Failed`
    /// (so a genuine failure reports immediately instead of spinning out
    /// the whole bound) but never treats a *stale* `Loaded` as the answer
    /// to `wait_for_failed` below — each waiter polls for its own specific
    /// target state, which matters for the hot-reload test: right after
    /// `AssetServer::reload`, the handle briefly still reads its *previous*
    /// terminal state before the reload's spawned task lands.
    fn wait_for_loaded(app: &mut bevy_app::App, handle: &bevy_asset::Handle<BrinkStoryAsset>) {
        let state = run_until(app, |app| {
            match app.world().resource::<AssetServer>().load_state(handle) {
                LoadState::NotLoaded | LoadState::Loading => None,
                terminal => Some(terminal),
            }
        })
        .expect("asset load did not reach a terminal state within the bounded poll loop");
        assert!(
            matches!(state, LoadState::Loaded),
            "expected the load to succeed; got {state:?}"
        );
    }

    /// Poll until the handle reaches `Failed`, ignoring any `Loaded` seen
    /// along the way (see [`wait_for_loaded`]'s doc for why that matters
    /// post-reload).
    fn wait_for_failed(app: &mut bevy_app::App, handle: &bevy_asset::Handle<BrinkStoryAsset>) {
        run_until(app, |app| {
            matches!(
                app.world().resource::<AssetServer>().load_state(handle),
                LoadState::Failed(_)
            )
            .then_some(())
        })
        .expect("asset load did not reach Failed within the bounded poll loop");
    }

    #[test]
    fn missing_brink_toml_leaves_default_dialect_unchanged() {
        let (mut app, dir) = make_memory_asset_app();
        dir.insert_asset_text(Path::new("intro.ink"), BRINK_ONLY_SOURCE);
        // No brink.toml anywhere -- current (pre-#1029) behavior: default
        // AnalysisOptions (StrictInk), which rejects `#@private`.

        let handle = app
            .world()
            .resource::<AssetServer>()
            .load::<BrinkStoryAsset>("intro.ink");
        wait_for_failed(&mut app, &handle);
    }

    #[test]
    fn sibling_brink_toml_sets_brink_dialect() {
        let (mut app, dir) = make_memory_asset_app();
        dir.insert_asset_text(Path::new("intro.ink"), BRINK_ONLY_SOURCE);
        dir.insert_asset_text(Path::new("brink.toml"), "[project]\ndialect = \"brink\"\n");

        let handle = app
            .world()
            .resource::<AssetServer>()
            .load::<BrinkStoryAsset>("intro.ink");
        wait_for_loaded(&mut app, &handle);
    }

    #[test]
    fn ancestor_brink_toml_found_via_bounded_walkup() {
        let (mut app, dir) = make_memory_asset_app();
        dir.insert_asset_text(Path::new("stories/ch1/intro.ink"), BRINK_ONLY_SOURCE);
        // brink.toml sits two levels above the entry -- proves the walk-up
        // doesn't stop at the immediate sibling directory.
        dir.insert_asset_text(Path::new("brink.toml"), "[project]\ndialect = \"brink\"\n");

        let handle = app
            .world()
            .resource::<AssetServer>()
            .load::<BrinkStoryAsset>("stories/ch1/intro.ink");
        wait_for_loaded(&mut app, &handle);
    }

    /// #1406/#1439 regression: with a `brink.toml` at *two* ancestor levels
    /// (conflicting settings), the nearest one must still govern.
    /// [`super::AssetFolder::of`] stops at the first (nearest) hit as of
    /// #1439, so the farther, root-level `brink.toml` is never even fetched
    /// — it does not land in the drained tree at all, and `the project`'s
    /// own walk sees only the nearer candidate. The farther file sets
    /// `dialect = "strict-ink"`, which alone would reject `BRINK_ONLY_SOURCE`
    /// (`#@private`) — only the nearer `stories/ch1/brink.toml`'s
    /// `dialect = "brink"` makes it compile, so a `Loaded` outcome here
    /// pins that the nearer candidate is the one actually used, both by the
    /// probe (which never reads the farther file) and by `the project`'s
    /// precedence resolution.
    ///
    /// `single_pass_discovery_finds_nearest_config_for_nested_entry` below
    /// covers a distinct case: here, the nearest config sits *beside* the
    /// entry's own directory (`stories/ch1/`); there, it sits one level
    /// *above* the entry's own directory, pinning that the walk-up still
    /// finds a nearest config that isn't a same-directory sibling.
    #[test]
    fn nearest_ancestor_brink_toml_shadows_a_farther_conflicting_one() {
        let (mut app, dir) = make_memory_asset_app();
        dir.insert_asset_text(Path::new("stories/ch1/intro.ink"), BRINK_ONLY_SOURCE);
        dir.insert_asset_text(
            Path::new("stories/ch1/brink.toml"),
            "[project]\ndialect = \"brink\"\n",
        );
        dir.insert_asset_text(
            Path::new("brink.toml"),
            "[project]\ndialect = \"strict-ink\"\n",
        );

        let handle = app
            .world()
            .resource::<AssetServer>()
            .load::<BrinkStoryAsset>("stories/ch1/intro.ink");
        wait_for_loaded(&mut app, &handle);
    }

    /// #1439 regression: verify the discovered config path for a nested
    /// project is the nearest one, not a farther sibling. The single-pass
    /// optimization (_this_ PR) stops at the first match found, which is
    /// guaranteed to be nearest since [`ancestor_dirs`] returns nearest
    /// first; this test pins that discovered path stays correct after the
    /// optimization.
    #[test]
    fn single_pass_discovery_finds_nearest_config_for_nested_entry() {
        let (mut app, dir) = make_memory_asset_app();
        // Entry deep in a nested tree.
        dir.insert_asset_text(
            Path::new("project/nested/deep/story.ink"),
            BRINK_ONLY_SOURCE,
        );
        // Nearer config (should win).
        dir.insert_asset_text(
            Path::new("project/nested/brink.toml"),
            "[project]\ndialect = \"brink\"\n",
        );
        // Farther config (should be ignored).
        dir.insert_asset_text(
            Path::new("project/brink.toml"),
            "[project]\ndialect = \"strict-ink\"\n",
        );

        let handle = app
            .world()
            .resource::<AssetServer>()
            .load::<BrinkStoryAsset>("project/nested/deep/story.ink");
        wait_for_loaded(&mut app, &handle);
    }

    /// w-review regression, retained post-#1439: an *undecodable* farther
    /// ancestor `brink.toml` must not fail a load whose nearest, decodable
    /// candidate is the one that actually governs. As of #1439,
    /// `AssetFolder::of` stops at the first (nearest) candidate it finds,
    /// so the farther, non-UTF-8 root-level `brink.toml` here is never even
    /// fetched — the load succeeds simply because that file is never read,
    /// not because of a decode-error-skipping branch (that guard was
    /// removed by #1439; see `AssetFolder::of`'s doc). This test is kept
    /// as a regression guard for the outcome — a farther, shadowed,
    /// undecodable candidate must never be able to fail a load — even
    /// though the mechanism that guarantees it changed.
    #[test]
    fn undecodable_farther_ancestor_brink_toml_does_not_fail_the_load() {
        let (mut app, dir) = make_memory_asset_app();
        dir.insert_asset_text(Path::new("stories/ch1/intro.ink"), BRINK_ONLY_SOURCE);
        dir.insert_asset_text(
            Path::new("stories/ch1/brink.toml"),
            "[project]\ndialect = \"brink\"\n",
        );
        // Invalid UTF-8 (a lone continuation byte) -- must never be decoded
        // as config text, since the nearer candidate above already governs.
        dir.insert_asset(Path::new("brink.toml"), vec![0x80_u8]);

        let handle = app
            .world()
            .resource::<AssetServer>()
            .load::<BrinkStoryAsset>("stories/ch1/intro.ink");
        wait_for_loaded(&mut app, &handle);
    }

    /// w-review regression: the mirror of
    /// `undecodable_farther_ancestor_brink_toml_does_not_fail_the_load`
    /// above — an *undecodable nearest* `brink.toml` must fail the load,
    /// since it is the candidate that governs and `AssetFolder::of`
    /// propagates its `String::from_utf8` error rather than silently
    /// treating it as "no config" or falling through to a farther ancestor.
    #[test]
    fn undecodable_nearest_brink_toml_fails_the_load() {
        let (mut app, dir) = make_memory_asset_app();
        dir.insert_asset_text(Path::new("stories/ch1/intro.ink"), BRINK_ONLY_SOURCE);
        // Invalid UTF-8 (a lone continuation byte) at the *nearest* level --
        // this candidate governs, so an undecodable read here must fail the
        // load rather than being skipped.
        dir.insert_asset(Path::new("stories/ch1/brink.toml"), vec![0x80_u8]);

        let handle = app
            .world()
            .resource::<AssetServer>()
            .load::<BrinkStoryAsset>("stories/ch1/intro.ink");
        wait_for_failed(&mut app, &handle);
    }

    /// `with_config` chooses a dialect for a story without a `brink.toml`. One
    /// that contradicts the story's own fails the load.
    #[test]
    fn a_plugin_dialect_that_contradicts_brink_toml_fails_the_load() {
        let (mut app, dir) = make_memory_asset_app();
        dir.insert_asset_text(Path::new("intro.ink"), "Hello.\n");
        dir.insert_asset_text(
            Path::new("brink.toml"),
            "[project]\ndialect = \"strict-ink\"\n",
        );
        app.register_asset_loader(InkLoader {
            override_config: Some(ProjectConfig {
                dialect: Some(Dialect::Brink),
                ..ProjectConfig::default()
            }),
            ..InkLoader::default()
        });

        let handle = app
            .world()
            .resource::<AssetServer>()
            .load::<BrinkStoryAsset>("intro.ink");
        wait_for_failed(&mut app, &handle);
    }

    // ── `[lints]` re-level, observable through the bevy load path (#1394) ──
    //
    // A served `brink.toml`'s `[lints]`/`deny-warnings` table was already
    // reaching `the project` before this issue — `resolve_options` there
    // applies the discovered file's config unconditionally, regardless of
    // `OptionOverrides` (see `sibling_brink_toml_lints_deny_relevels_...`
    // below, both regression guards for that pre-existing file tier, not
    // new coverage). What `InkLoader` actually dropped was narrower: a
    // `BrinkPlugin::with_config` override's `lints`/`deny_warnings` never
    // reached `OptionOverrides`, so it could never win over (or supply, with
    // no `brink.toml` present) the file. `plugin_override_lints_wins_over_conflicting_asset`
    // and `plugin_override_deny_warnings_relevels_warning_to_failed_load`
    // below are the tests that actually exercise the fixed seam. These
    // mirror `brink_environment`'s own `[lints]` tests (`E014_SOURCE`, a
    // Warning by default that only blocks compilation once denied), but
    // drive them through the real `AssetServer`/`InkLoader` seam this crate
    // owns.

    #[test]
    fn e014_source_loads_by_default_with_no_lints_table() {
        // Baseline: E014 is a Warning, never blocking, with no `[lints]`
        // anywhere -- the contrast case for the two `Failed` tests below.
        let (mut app, dir) = make_memory_asset_app();
        dir.insert_asset_text(Path::new("intro.ink"), E014_SOURCE);

        let handle = app
            .world()
            .resource::<AssetServer>()
            .load::<BrinkStoryAsset>("intro.ink");
        wait_for_loaded(&mut app, &handle);
    }

    #[test]
    fn sibling_brink_toml_lints_deny_relevels_warning_to_failed_load() {
        // A served brink.toml's `[lints] E014 = "deny"` re-levels the
        // Warning to a blocking Error -- observable as a `Failed` load
        // through the bevy path, exactly as it already blocks the CLI.
        let (mut app, dir) = make_memory_asset_app();
        dir.insert_asset_text(Path::new("intro.ink"), E014_SOURCE);
        dir.insert_asset_text(Path::new("brink.toml"), "[lints]\nE014 = \"deny\"\n");

        let handle = app
            .world()
            .resource::<AssetServer>()
            .load::<BrinkStoryAsset>("intro.ink");
        wait_for_failed(&mut app, &handle);
    }

    #[test]
    fn sibling_brink_toml_deny_warnings_relevels_warning_to_failed_load() {
        // Same re-level, via the `deny-warnings = true` blanket knob rather
        // than a per-code entry.
        let (mut app, dir) = make_memory_asset_app();
        dir.insert_asset_text(Path::new("intro.ink"), E014_SOURCE);
        dir.insert_asset_text(Path::new("brink.toml"), "[lints]\ndeny-warnings = true\n");

        let handle = app
            .world()
            .resource::<AssetServer>()
            .load::<BrinkStoryAsset>("intro.ink");
        wait_for_failed(&mut app, &handle);
    }

    #[test]
    fn plugin_override_lints_wins_over_conflicting_asset() {
        // The asset explicitly allows E014 (so, alone, the load would
        // succeed); the plugin override denies it -- override must win,
        // same `override > file > default` precedence as dialect/types.
        let (mut app, dir) = make_memory_asset_app();
        dir.insert_asset_text(Path::new("intro.ink"), E014_SOURCE);
        dir.insert_asset_text(Path::new("brink.toml"), "[lints]\nE014 = \"allow\"\n");

        let mut lints = std::collections::BTreeMap::new();
        lints.insert("E014".to_owned(), brink_project_config::LintLevel::Deny);
        app.register_asset_loader(InkLoader {
            override_config: Some(ProjectConfig {
                lints,
                ..ProjectConfig::default()
            }),
            ..InkLoader::default()
        });

        let handle = app
            .world()
            .resource::<AssetServer>()
            .load::<BrinkStoryAsset>("intro.ink");
        wait_for_failed(&mut app, &handle);
    }

    #[test]
    fn plugin_override_deny_warnings_relevels_warning_to_failed_load() {
        // No `brink.toml` at all -- alone, E014 stays a non-blocking
        // Warning (see `e014_source_loads_by_default_with_no_lints_table`).
        // The plugin override's blanket `deny_warnings` knob must still
        // relevel it to a blocking Error on its own, the same way a served
        // `brink.toml`'s `deny-warnings = true` does
        // (`sibling_brink_toml_deny_warnings_relevels_warning_to_failed_load`),
        // proving the `.deny_warnings` field (not just `.lints`) actually
        // reaches `OptionOverrides` through `InkLoader::load`.
        let (mut app, dir) = make_memory_asset_app();
        dir.insert_asset_text(Path::new("intro.ink"), E014_SOURCE);

        app.register_asset_loader(InkLoader {
            override_config: Some(ProjectConfig {
                deny_warnings: Some(true),
                ..ProjectConfig::default()
            }),
            ..InkLoader::default()
        });

        let handle = app
            .world()
            .resource::<AssetServer>()
            .load::<BrinkStoryAsset>("intro.ink");
        wait_for_failed(&mut app, &handle);
    }

    // ── unknown/non-overridable `[lints]` codes warn, not drop (#1416) ──
    //
    // `AnalysisOptions::apply_lint_overrides` (`brink-analyzer`) already
    // rejects a code that isn't a real `DiagnosticCode`, or names one whose
    // *base* severity isn't `Warning`, returning a `ConfigWarning` instead of
    // silently merging it — `resolve_options` (`brink-environment`) loops
    // those through `tracing::warn!` unconditionally, regardless of whether
    // a `brink.toml` was even discovered (see its own doc comment). Since
    // `bevy_log`'s macros are `tracing`'s own, re-exported verbatim, and
    // `LogPlugin` installs a process-wide `tracing` subscriber, that
    // `tracing::warn!` call already reaches a bevy author's console in any
    // real app -- the CLI/`brink.toml` mounts rely on the exact same
    // ambient-dispatch mechanism, just with `tracing_subscriber::fmt`
    // instead of `LogPlugin` as the installed subscriber. What was actually
    // untested (house rule 9) is that `BrinkPlugin::with_config`'s
    // `override_config.lints` -- forwarded into `OptionOverrides` by #1394 --
    // reaches that channel too, and that an invalid entry doesn't take a
    // valid sibling entry down with it. `CapturingSubscriber` below installs
    // itself as the *global* `tracing` default (not a thread-local one,
    // which `InkLoader::load` -- driven off the asset IO task pool thread --
    // would never see) so the warnings loop above is observed no matter
    // which pool thread runs the compile.
    struct CapturingSubscriber {
        messages: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    }

    impl tracing::field::Visit for CapturedMessage {
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
            if field.name() == "message" {
                self.0 = format!("{value:?}");
            }
        }
    }

    struct CapturedMessage(String);

    impl tracing::Subscriber for CapturingSubscriber {
        // Global (process-wide, whole-test-binary-lifetime) subscriber, so
        // this must not accept every `trace!`/`debug!`/`info!` from every
        // crate (bevy_asset, bevy_ecs, brink-*) in every other test running
        // concurrently -- that would tax unrelated tests and let their
        // events contaminate this test's substring assertions. Only the
        // warnings this test actually cares about need capturing.
        fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
            *metadata.level() <= tracing::Level::WARN
        }

        fn max_level_hint(&self) -> Option<tracing::level_filters::LevelFilter> {
            Some(tracing::level_filters::LevelFilter::WARN)
        }

        fn new_span(&self, _span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }

        fn record(&self, _span: &tracing::span::Id, _values: &tracing::span::Record<'_>) {}

        fn record_follows_from(&self, _span: &tracing::span::Id, _follows: &tracing::span::Id) {}

        fn event(&self, event: &tracing::Event<'_>) {
            let mut captured = CapturedMessage(String::new());
            event.record(&mut captured);
            self.messages.lock().unwrap().push(captured.0);
        }

        fn enter(&self, _span: &tracing::span::Id) {}

        fn exit(&self, _span: &tracing::span::Id) {}
    }

    /// Install (once per test binary) a process-wide capturing subscriber
    /// and return the shared buffer every event's formatted message lands
    /// in. A single global install is required -- `tracing` only allows
    /// setting the global default once -- so every test that calls this
    /// shares one growing buffer; that's fine here because each test only
    /// asserts its own uniquely-spelled codes appear somewhere in it, never
    /// that the buffer is otherwise empty.
    fn captured_warnings() -> std::sync::Arc<std::sync::Mutex<Vec<String>>> {
        static MESSAGES: std::sync::OnceLock<std::sync::Arc<std::sync::Mutex<Vec<String>>>> =
            std::sync::OnceLock::new();
        let messages = MESSAGES.get_or_init(|| {
            let messages = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let subscriber = CapturingSubscriber {
                messages: std::sync::Arc::clone(&messages),
            };
            // Ignore a "someone already set it" error: nothing else in this
            // crate's test binary installs a global subscriber, so in
            // practice this always wins on first call.
            let _ = tracing::subscriber::set_global_default(subscriber);
            messages
        });
        std::sync::Arc::clone(messages)
    }

    #[test]
    fn plugin_override_unknown_and_non_overridable_lint_codes_warn_but_valid_entry_still_applies() {
        let warnings = captured_warnings();

        let mut lints = std::collections::BTreeMap::new();
        // Not a real `DiagnosticCode` -- never parses.
        lints.insert(
            "E9999_TYPO".to_owned(),
            brink_project_config::LintLevel::Deny,
        );
        // A real code, but its base severity is `Error`, not `Warning` --
        // never overridable (mirrors `brink-analyzer`'s own
        // `apply_lint_overrides_rejects_non_overridable_code` unit test).
        lints.insert("E001".to_owned(), brink_project_config::LintLevel::Deny);
        // The valid entry: must still apply and relevel E014 to a blocking
        // Error, proving the two invalid siblings above don't take it down
        // with them.
        lints.insert("E014".to_owned(), brink_project_config::LintLevel::Deny);

        // Routed through `BrinkAssetsPlugin::with_config` (not a
        // hand-registered `InkLoader`) so this test actually proves the
        // `BrinkPlugin::with_config` wiring path, not just
        // `InkLoader::override_config` in isolation.
        let (mut app, dir) = make_memory_asset_app_with_config(ProjectConfig {
            lints,
            ..ProjectConfig::default()
        });
        dir.insert_asset_text(Path::new("intro.ink"), E014_SOURCE);

        let handle = app
            .world()
            .resource::<AssetServer>()
            .load::<BrinkStoryAsset>("intro.ink");
        wait_for_failed(&mut app, &handle);

        let joined = warnings.lock().unwrap().join("\n");
        // Assert the exact message text `validate_lint_code`
        // (`brink-analyzer/src/lib.rs`) emits for each rejection class, not
        // just the code substring -- a plain `contains("E001")` can't tell
        // "not a recognized diagnostic code" apart from "not overridable",
        // so it would pass identically even if the two rejection paths were
        // swapped.
        assert!(
            joined.contains("[lints] `E9999_TYPO` is not a recognized diagnostic code"),
            "an unknown lint code must warn with the 'not a recognized diagnostic code' \
             message (not silently drop); captured: {joined}"
        );
        assert!(
            joined.contains("[lints] `E001` is not overridable"),
            "a non-overridable lint code must warn with the 'not overridable' message \
             (not silently drop); captured: {joined}"
        );
    }

    // ── plugin-level `with_config` coverage across all four knobs (#1426) ──
    //
    // The tests above prove `[lints]` reaches through `with_config` at the
    // plugin level. `dialect`/`types`/`deny_warnings` previously only had
    // *loader*-level coverage (`InkLoader { override_config }` constructed
    // by hand, e.g. `plugin_override_wins_over_conflicting_asset` above) —
    // never proven to actually reach `InkLoader` through
    // `BrinkAssetsPlugin::with_config` / `BrinkPlugin::with_config`
    // themselves (`with_config` -> `with_config_option` ->
    // `BrinkAssetsPlugin::build` -> `InkLoader { override_config }`). Each
    // test below picks a fixture whose default-policy outcome the override
    // must actually flip (house rule: a value the default would already
    // produce proves nothing).

    #[test]
    fn plugin_with_config_dialect_reaches_ink_loader() {
        // Default dialect (StrictInk) rejects `#@private`
        // (`missing_brink_toml_leaves_default_dialect_unchanged` above) --
        // only an explicit `dialect = Brink` override flips that.
        let (mut app, dir) = make_memory_asset_app_with_config(ProjectConfig {
            dialect: Some(Dialect::Brink),
            ..ProjectConfig::default()
        });
        dir.insert_asset_text(Path::new("intro.ink"), BRINK_ONLY_SOURCE);

        let handle = app
            .world()
            .resource::<AssetServer>()
            .load::<BrinkStoryAsset>("intro.ink");
        wait_for_loaded(&mut app, &handle);
    }

    #[test]
    fn plugin_with_config_types_reaches_ink_loader() {
        // `dialect = Brink` alone resolves `types` to its dialect-keyed
        // default, `Strict` (`AnalysisOptions::type_policy`), which rejects
        // `UNTYPED_PARAM_SOURCE`'s untyped function parameter -- only an
        // explicit `types = Gradual` override (on top of the same
        // `dialect = Brink`) makes it compile. See
        // `plugin_with_config_types_absent_leaves_strict_default_rejecting`
        // for the negative control proving the default (no `types`
        // override) still fails the same source.
        let (mut app, dir) = make_memory_asset_app_with_config(ProjectConfig {
            dialect: Some(Dialect::Brink),
            types: Some(TypePolicy::Gradual),
            ..ProjectConfig::default()
        });
        dir.insert_asset_text(Path::new("intro.ink"), UNTYPED_PARAM_SOURCE);

        let handle = app
            .world()
            .resource::<AssetServer>()
            .load::<BrinkStoryAsset>("intro.ink");
        wait_for_loaded(&mut app, &handle);
    }

    #[test]
    fn plugin_with_config_types_absent_leaves_strict_default_rejecting() {
        // Negative control for `plugin_with_config_types_reaches_ink_loader`
        // (house rule 19q): same `UNTYPED_PARAM_SOURCE`, same `dialect =
        // Brink`, but no `types` override -- the dialect-keyed default
        // (`Strict`) still rejects it, so the override in the sibling test
        // is what actually flips the outcome, not something else about the
        // fixture or the dialect setting.
        let (mut app, dir) = make_memory_asset_app_with_config(ProjectConfig {
            dialect: Some(Dialect::Brink),
            types: None,
            ..ProjectConfig::default()
        });
        dir.insert_asset_text(Path::new("intro.ink"), UNTYPED_PARAM_SOURCE);

        let handle = app
            .world()
            .resource::<AssetServer>()
            .load::<BrinkStoryAsset>("intro.ink");
        wait_for_failed(&mut app, &handle);
    }

    #[test]
    fn plugin_with_config_deny_warnings_reaches_ink_loader() {
        // `E014_SOURCE` loads cleanly under the default policy
        // (`e014_source_loads_by_default_with_no_lints_table` above) --
        // only an explicit `deny_warnings = true` override relevels its
        // Warning to a blocking Error.
        let (mut app, dir) = make_memory_asset_app_with_config(ProjectConfig {
            deny_warnings: Some(true),
            ..ProjectConfig::default()
        });
        dir.insert_asset_text(Path::new("intro.ink"), E014_SOURCE);

        let handle = app
            .world()
            .resource::<AssetServer>()
            .load::<BrinkStoryAsset>("intro.ink");
        wait_for_failed(&mut app, &handle);
    }

    #[test]
    fn brink_plugin_with_config_delegates_to_ink_loader() {
        // The two-hop path a real app actually uses (`BrinkPlugin<M>`, not
        // `BrinkAssetsPlugin` standalone) -- proves `BrinkPlugin::build`'s
        // `with_config_option` delegation actually carries the override
        // through, using the same dialect fixture as
        // `plugin_with_config_dialect_reaches_ink_loader`.
        let (mut app, dir) = make_memory_asset_app_via_brink_plugin_with_config(ProjectConfig {
            dialect: Some(Dialect::Brink),
            ..ProjectConfig::default()
        });
        dir.insert_asset_text(Path::new("intro.ink"), BRINK_ONLY_SOURCE);

        let handle = app
            .world()
            .resource::<AssetServer>()
            .load::<BrinkStoryAsset>("intro.ink");
        wait_for_loaded(&mut app, &handle);
    }

    /// [`BrinkConfigWarnings`](crate::BrinkConfigWarnings)'s plugin-level
    /// wiring (#1426): `BrinkAssetsPlugin::build` inserts it eagerly, so a
    /// host never needs a real story load (or a `tracing` subscriber) to
    /// read a rejected `with_config` lint code.
    #[test]
    fn plugin_with_config_invalid_lint_code_reaches_brink_config_warnings_resource() {
        let mut lints = std::collections::BTreeMap::new();
        lints.insert(
            "E9999_TYPO".to_owned(),
            brink_project_config::LintLevel::Deny,
        );
        let (app, _dir) = make_memory_asset_app_with_config(ProjectConfig {
            lints,
            ..ProjectConfig::default()
        });

        let warnings = app.world().resource::<crate::BrinkConfigWarnings>();
        assert_eq!(warnings.0.len(), 1);
        assert!(
            warnings.0[0].contains("E9999_TYPO") && warnings.0[0].contains("not a recognized"),
            "unexpected resource contents: {warnings:?}"
        );
    }

    /// Additional coverage found while investigating #1436 — not one of the
    /// two gaps #1430's review thread actually named (a *served*
    /// `brink.toml`'s `[lints]` rejections and unknown-key warnings on the
    /// bevy loader path; see #1625, filed as the follow-up, for those).
    /// This closes a different, narrower gap: the sibling of
    /// [`plugin_with_config_invalid_lint_code_reaches_brink_config_warnings_resource`]
    /// above only ever exercised the *unknown-code* rejection class
    /// (`E9999_TYPO`, "not a recognized diagnostic code") against
    /// [`BrinkConfigWarnings`](crate::BrinkConfigWarnings) — the
    /// *non-overridable-code* class ("not overridable", e.g. `E001`, a
    /// real code whose default severity isn't `Warning`) had this exact
    /// resource-channel reachability covered only by
    /// `config_warnings::tests::non_overridable_code_surfaces_a_message_naming_it`,
    /// which calls `BrinkConfigWarnings::from_config` directly and so
    /// proves nothing about `with_config`'s own plugin-build wiring — the
    /// same gap class `plugin_with_config_invalid_lint_code_reaches_brink_config_warnings_resource`
    /// closed for the unknown-code class. `validate_lint_code`
    /// (`brink-analyzer`) returns a structurally different `ConfigWarning`
    /// per rejection class, so covering one does not prove the other is
    /// wired the same way.
    #[test]
    fn plugin_with_config_non_overridable_lint_code_reaches_brink_config_warnings_resource() {
        let mut lints = std::collections::BTreeMap::new();
        // A real `DiagnosticCode`, but its base severity is `Error`, not
        // `Warning` -- never overridable (mirrors
        // `apply_lint_overrides_rejects_non_overridable_code` in
        // `brink-analyzer`, and this file's own
        // `plugin_override_unknown_and_non_overridable_lint_codes_warn_but_valid_entry_still_applies`,
        // which proves the same code on the `tracing::warn!` channel, not
        // this resource).
        lints.insert("E001".to_owned(), brink_project_config::LintLevel::Deny);
        let (app, _dir) = make_memory_asset_app_with_config(ProjectConfig {
            lints,
            ..ProjectConfig::default()
        });

        let warnings = app.world().resource::<crate::BrinkConfigWarnings>();
        assert_eq!(warnings.0.len(), 1);
        assert!(
            warnings.0[0].contains("E001") && warnings.0[0].contains("not overridable"),
            "unexpected resource contents: {warnings:?}"
        );
    }

    /// Additional coverage found while investigating #1436 — not one of the
    /// two gaps #1430's review thread actually named (see the doc comment
    /// on `plugin_with_config_non_overridable_lint_code_reaches_brink_config_warnings_resource`
    /// above for those, and #1625, filed as the follow-up). This closes a
    /// different gap: `compile_story_inline` shares the exact same
    /// `the project` seam `InkLoader::load` uses (#1380's own doc
    /// comment: "the exact same two-call seam `InkLoader::load` uses") —
    /// so a `with_config` lint-code rejection must warn through
    /// `compile_story_inline`'s call too, not just the asset-loader path
    /// `plugin_override_unknown_and_non_overridable_lint_codes_warn_but_valid_entry_still_applies`
    /// already covers. That test (and the `BrinkConfigWarnings`-resource
    /// tests above) only ever drove the rejection through
    /// `AssetServer::load` -> `InkLoader::load` -> `the project`;
    /// `compile_story_inline`'s own settings
    /// (`source_loader.rs`, `compile_story_inline`) had no coverage proving
    /// it reaches the same `tracing::warn!` channel.
    #[test]
    fn compile_story_inline_invalid_lint_code_warns_via_tracing() {
        let captured = captured_warnings();

        let mut lints = std::collections::BTreeMap::new();
        lints.insert(
            "E9998_INLINE_TYPO".to_owned(),
            brink_project_config::LintLevel::Deny,
        );
        let (mut app, _dir) = make_memory_asset_app_with_config(ProjectConfig {
            lints,
            ..ProjectConfig::default()
        });

        // The rejected code is never applied (it's invalid, not merged),
        // so this trivial, diagnostic-free source still compiles cleanly --
        // the point is to observe the warning, not a failed compile.
        crate::compile_story_inline(&mut app, "intro.ink", "-> END\n")
            .expect("E9998_INLINE_TYPO is rejected, not applied, so nothing blocks the compile");

        let joined = captured.lock().unwrap().join("\n");
        assert!(
            joined.contains("[lints] `E9998_INLINE_TYPO` is not a recognized diagnostic code"),
            "an invalid with_config lint code must warn through \
             compile_story_inline's own the project call too, not just \
             InkLoader's; captured: {joined}"
        );
    }

    /// Issue #1382 sweep finding: a *second* `BrinkPlugin<M>` registration's
    /// `with_config` override used to vanish with no trace at all once
    /// `BrinkAssetsPlugin` already existed (added by an earlier marker's
    /// plugin) — `BrinkPlugin::with_config`'s own doc comment already
    /// documented the precedence rule ("only the plugin that ends up adding
    /// `BrinkAssetsPlugin` applies its config"), but neither the
    /// `tracing::warn!` channel nor [`BrinkConfigWarnings`] ever recorded
    /// that a *later* marker's whole `ProjectConfig` was the one that lost —
    /// exactly the silent-drop pattern this issue swept for, just under a
    /// different name than `resolve_*_options`. Two distinct marker types
    /// reproduce a real multi-story app rather than a synthetic double
    /// registration: `MarkerA`'s plugin (no override) is the one that adds
    /// `BrinkAssetsPlugin`, so `MarkerB`'s `with_config` has nothing left to
    /// land in.
    #[test]
    fn second_marker_with_config_drop_is_diagnosed_not_silent() {
        struct MarkerA;
        struct MarkerB;

        let captured = captured_warnings();

        let mut app = bevy_app::App::new();
        let dir = Dir::default();
        let dir_clone = dir.clone();
        app.register_asset_source(
            AssetSourceId::Default,
            AssetSourceBuilder::new(move || {
                Box::new(MemoryAssetReader {
                    root: dir_clone.clone(),
                })
            }),
        )
        .add_plugins((
            TaskPoolPlugin::default(),
            AssetPlugin {
                watch_for_changes_override: Some(false),
                use_asset_processor_override: Some(false),
                ..Default::default()
            },
            // `MarkerA`'s plugin has no override and is the one that ends up
            // adding `BrinkAssetsPlugin` (first in registration order).
            crate::BrinkPlugin::<MarkerA>::default(),
            // `MarkerB`'s override arrives after `BrinkAssetsPlugin` already
            // exists, so it must be diagnosed rather than silently dropped.
            crate::BrinkPlugin::<MarkerB>::default().with_config(ProjectConfig {
                dialect: Some(Dialect::Brink),
                ..ProjectConfig::default()
            }),
        ));

        let warnings = app.world().resource::<crate::BrinkConfigWarnings>();
        assert!(
            warnings
                .0
                .iter()
                .any(|w| w.contains("MarkerB") && w.contains("ignored")),
            "a second marker's dropped `with_config` override must be recorded \
             in `BrinkConfigWarnings`, not silently discarded; got: {warnings:?}"
        );

        let joined = captured.lock().unwrap().join("\n");
        assert!(
            joined.contains("MarkerB") && joined.contains("ignored"),
            "the same drop must also reach the tracing::warn! channel (the \
             'warn, never silently drop' rule every other mount's config \
             resolution already follows); captured: {joined}"
        );

        // Prove the drop, not just its announcement (house rule 19t): the
        // shared `InkLoader` this app ends up with must still be running
        // under the strict-ink default, not `MarkerB`'s `dialect = brink`
        // override -- if a future change ever let a later marker's config
        // reach `InkLoader` after all, this would start failing (green,
        // while the warning above kept firing as a lie) unless it's pinned
        // down here too.
        dir.insert_asset_text(Path::new("intro.ink"), BRINK_ONLY_SOURCE);
        let handle = app
            .world()
            .resource::<AssetServer>()
            .load::<BrinkStoryAsset>("intro.ink");
        wait_for_failed(&mut app, &handle);
    }

    #[test]
    fn hot_reload_picks_up_edited_brink_toml() {
        let (mut app, dir) = make_memory_asset_app();
        dir.insert_asset_text(Path::new("intro.ink"), BRINK_ONLY_SOURCE);
        dir.insert_asset_text(Path::new("brink.toml"), "[project]\ndialect = \"brink\"\n");

        let handle = app
            .world()
            .resource::<AssetServer>()
            .load::<BrinkStoryAsset>("intro.ink");
        wait_for_loaded(&mut app, &handle);

        // Edit brink.toml back to strict-ink and force a reload -- this is
        // what the dev-mode file watcher does automatically when a
        // registered load dependency changes on disk; `reload` here drives
        // the same path deterministically without a real watcher.
        dir.insert_asset_text(
            Path::new("brink.toml"),
            "[project]\ndialect = \"strict-ink\"\n",
        );
        app.world().resource::<AssetServer>().reload("intro.ink");

        wait_for_failed(&mut app, &handle);
    }

    /// #1360 regression: the migrated loader still walks a multi-file
    /// `INCLUDE` graph correctly through the real `AssetServer` /
    /// `MemoryAssetReader`, including a parent-traversing (`../`) include
    /// that exercises [`resolve_include_path`]'s `..`-segment
    /// normalization, alongside a nested one. Before #1360 this
    /// path went through `brink_compiler::compile_with_options`'s read
    /// closure; it now goes through `brink_source_tree::InMemory` ->
    /// `brink_environment::Driver::discover`, so a producer-side change to
    /// include-graph keying could silently break multi-file loads without
    /// this test catching it.
    #[test]
    fn multi_file_include_graph_loads_through_asset_server() {
        let (mut app, dir) = make_memory_asset_app();
        dir.insert_asset_text(
            Path::new("stories/ch1/intro.ink"),
            "INCLUDE ../shared/util.ink\nINCLUDE sub/local.ink\n-> END\n",
        );
        // Parent traversal: "../shared/util.ink" from "stories/ch1/" must
        // resolve to "stories/shared/util.ink", not "stories/ch1/../shared/util.ink".
        dir.insert_asset_text(Path::new("stories/shared/util.ink"), "VAR shared_var = 1\n");
        // Both folders belong to the project whose `brink.toml` is above them.
        dir.insert_asset_text(Path::new("stories/brink.toml"), "");
        dir.insert_asset_text(
            Path::new("stories/ch1/sub/local.ink"),
            "INCLUDE sub/more.ink\nVAR local_var = 2\n",
        );
        // An included file's own paths start at the entry's folder (#3837).
        dir.insert_asset_text(Path::new("stories/ch1/sub/more.ink"), "VAR more_var = 3\n");

        let handle = app
            .world()
            .resource::<AssetServer>()
            .load::<BrinkStoryAsset>("stories/ch1/intro.ink");
        wait_for_loaded(&mut app, &handle);
    }

    /// A file outside the project's folder takes permission (the decision log,
    /// "`INCLUDE` outside the project").
    #[test]
    fn a_story_includes_from_outside_its_project_only_with_permission() {
        let files = [
            (
                "stories/main.ink",
                "INCLUDE ../shared/rooms/inn.ink\n-> inn\n",
            ),
            ("shared/rooms/inn.ink", "=== inn\nHi.\n-> END\n"),
        ];
        let load = |allow: Option<&str>| {
            let (mut app, dir) = make_memory_asset_app();
            for (path, text) in files {
                dir.insert_asset_text(Path::new(path), text);
            }
            app.register_asset_loader(InkLoader {
                allowed_includes: allow.into_iter().map(str::to_owned).collect(),
                ..InkLoader::default()
            });
            let server = app.world().resource::<AssetServer>();
            let story = server.load::<BrinkStoryAsset>("stories/main.ink");
            (app, story)
        };
        let (mut app, story) = load(None);
        wait_for_failed(&mut app, &story);
        let (mut app, story) = load(Some("elsewhere"));
        wait_for_failed(&mut app, &story);
        for folder in ["shared", "shared/rooms/", ""] {
            let (mut app, story) = load(Some(folder));
            wait_for_loaded(&mut app, &story);
        }
    }

    #[test]
    fn the_error_for_an_include_says_what_is_wrong() {
        let (mut app, dir) = make_memory_asset_app();
        let main = "INCLUDE ../shared/inn.ink\nINCLUDE gone.ink\nHi.\n";
        dir.insert_asset_text(Path::new("stories/main.ink"), main);
        let server = app.world().resource::<AssetServer>().clone();
        let story = server.load::<BrinkStoryAsset>("stories/main.ink");
        wait_for_failed(&mut app, &story);
        let state = server.load_state(&story);
        let message = match &state {
            bevy_asset::LoadState::Failed(error) => error.to_string(),
            _ => String::new(),
        };
        let allow = ".allow_include(\"shared\")";
        assert!(message.contains(allow), "{message}");
        assert!(message.contains("there is no file `gone.ink`"), "{message}");
    }

    // ── served `brink.toml`'s own warnings reach the loader path (#1625) ──
    //
    // #1430's review thread named two gaps neither #1436's tests
    // (`plugin_with_config_non_overridable_lint_code_reaches_brink_config_warnings_resource`,
    // `compile_story_inline_invalid_lint_code_warns_via_tracing`, both above)
    // nor any other existing test actually closed: a *served* `brink.toml`
    // -- one discovered next to the story asset through the real
    // `AssetServer::load` -> `InkLoader::load` -> settings seam, not a `with_config`/`InkLoader::override_config`
    // override -- whose `[lints]` table rejects an entry, or whose top-level
    // keys include an unknown one, must still warn via `tracing::warn!`.
    // `resolve_options` (`brink-environment/src/lib.rs`) already does this
    // unconditionally for a discovered file (`tracing::warn!("[{config_key}]
    // {warning}")`, both for `parse_str_at`'s own unknown-key warnings and
    // for `apply_project_config`'s rejected-`[lints]`-entry warnings) -- the
    // two tests below are the first to actually observe that through the
    // bevy loader path a real host uses, asserting the full `resolve_options`
    // -produced message text (not just a code substring) so the two
    // rejection classes stay distinguishable from each other, per the issue.
    #[test]
    fn served_brink_toml_invalid_lint_code_warns_via_tracing() {
        let captured = captured_warnings();

        let (mut app, dir) = make_memory_asset_app();
        dir.insert_asset_text(Path::new("intro.ink"), E014_SOURCE);
        // Uniquely-spelled code (the capture buffer is process-global across
        // this file's tests) -- a real `DiagnosticCode` whose base severity
        // isn't `Warning`, so it's rejected as "not overridable" rather than
        // "not a recognized diagnostic code". `E001` is deliberately avoided
        // here: it's also used by
        // `plugin_override_unknown_and_non_overridable_lint_codes_warn_but_valid_entry_still_applies`'s
        // `with_config` case, and that test's `joined.contains("[lints]
        // `E001` is not overridable")` assertion would be satisfied by this
        // served-file warning too (the capture buffer is shared process-wide)
        // whenever this test runs first, making that other test's own
        // `with_config` path go unverified without either test failing.
        // `E002` is a real, non-overridable `DiagnosticCode`
        // (`DiagnosticCode::severity`, `brink-ir/src/hir/types.rs`) used
        // nowhere else in this file, so it stays independent of both.
        //
        // A second entry, `E8888_SERVED_TYPO`, covers the sibling rejection
        // class ("not a recognized diagnostic code") on this same served-file
        // path -- the precedent test above deliberately covers both classes
        // because a bare code substring can't distinguish them, so this test
        // does too.
        dir.insert_asset_text(
            Path::new("brink.toml"),
            "[lints]\nE002 = \"deny\"\nE8888_SERVED_TYPO = \"deny\"\n",
        );

        let handle = app
            .world()
            .resource::<AssetServer>()
            .load::<BrinkStoryAsset>("intro.ink");
        // The rejected entries are never applied, so E014 stays a
        // non-blocking Warning and the load still succeeds -- the point is
        // to observe the warnings, not a failed compile.
        wait_for_loaded(&mut app, &handle);

        let joined = captured.lock().unwrap().join("\n");
        assert!(
            joined.contains("[brink.toml] [lints] `E002` is not overridable"),
            "a served brink.toml's rejected [lints] entry must warn with the \
             full resolve_options-produced message (config-key-prefixed, not \
             just the code substring) through the real AssetServer -> \
             InkLoader path; captured: {joined}"
        );
        assert!(
            joined.contains(
                "[brink.toml] [lints] `E8888_SERVED_TYPO` is not a recognized diagnostic code"
            ),
            "a served brink.toml's unrecognized [lints] code must also warn, \
             distinguishable from the not-overridable class above; \
             captured: {joined}"
        );
    }

    #[test]
    fn served_brink_toml_unknown_top_level_key_warns_via_tracing() {
        let captured = captured_warnings();

        let (mut app, dir) = make_memory_asset_app();
        dir.insert_asset_text(Path::new("intro.ink"), BRINK_ONLY_SOURCE);
        // `[project] dialect = "brink"` so the load still succeeds
        // (BRINK_ONLY_SOURCE needs it) -- the unknown top-level key alongside
        // it (not nested under `[project]`, which would instead warn as
        // "unknown key `project.suprise_typo_key`") is what this test is
        // actually about, distinguished from the `[lints]`-rejection class
        // above by asserting the "unknown top-level key" wording
        // specifically. The bare key must precede the `[project]` table
        // header -- TOML requires top-level key/value pairs before the
        // first table.
        dir.insert_asset_text(
            Path::new("brink.toml"),
            "suprise_typo_key = true\n\n[project]\ndialect = \"brink\"\n",
        );

        let handle = app
            .world()
            .resource::<AssetServer>()
            .load::<BrinkStoryAsset>("intro.ink");
        wait_for_loaded(&mut app, &handle);

        let joined = captured.lock().unwrap().join("\n");
        assert!(
            joined.contains(
                "[brink.toml] unknown top-level key `suprise_typo_key` in brink.toml (ignored)"
            ),
            "a served brink.toml's unknown top-level key must warn with the \
             full resolve_options-produced message through the real \
             AssetServer -> InkLoader path, distinguishable \
             from the [lints]-rejection class; captured: {joined}"
        );
    }
}
