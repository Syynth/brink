mod batch;
mod debug;
mod fix;
mod ide;
mod lint_overrides;
mod open;
mod tui;

use std::io::{BufRead, IsTerminal, Write as _};
use std::path::PathBuf;
use std::process::ExitCode;

use brink_compiler::project::ProjectFiles as _;
use brink_db::LiveProject;
use brink_environment::OptionOverrides;
use brink_source_tree::Language;
use clap::{Parser, Subcommand};
use tracing_subscriber::{EnvFilter, filter::LevelFilter};

use open::{IncludeArgs, open_project};

/// brink — an Ink compiler and runtime
#[derive(Parser)]
#[command(name = "brink", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

/// CLI-facing mirror of `brink_compiler::Dialect` (docs/t1b-surface-spec.md
/// §1) — a separate type so `brink-analyzer` doesn't need a `clap` dependency
/// just for argument parsing.
#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum DialectArg {
    /// Reject brink-extension syntax with a targeted diagnostic (default).
    StrictInk,
    /// Accept brink-extension syntax: logic blocks (`~ { … }`), collection
    /// literals (`#[…]`/`#{…}`), and indexing (T1b-1 through T1b-3).
    Brink,
}

impl From<DialectArg> for brink_compiler::Dialect {
    fn from(arg: DialectArg) -> Self {
        match arg {
            DialectArg::StrictInk => brink_compiler::Dialect::StrictInk,
            DialectArg::Brink => brink_compiler::Dialect::Brink,
        }
    }
}

/// CLI-facing mirror of `brink_compiler::TypePolicy` (docs/typed-mode-spec.md
/// §1/§9-step-3, TM-3) — same rationale as [`DialectArg`], a plain `clap`
/// surface distinct from the analyzer's own enum.
#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum TypesArg {
    /// `Unknown` unifies with anything; annotations are optional (default).
    Gradual,
    /// `Unknown`/`Conflicted` escapes are compile errors; requires
    /// `dialect = brink`.
    Strict,
}

impl From<TypesArg> for brink_compiler::TypePolicy {
    fn from(arg: TypesArg) -> Self {
        match arg {
            TypesArg::Gradual => brink_compiler::TypePolicy::Gradual,
            TypesArg::Strict => brink_compiler::TypePolicy::Strict,
        }
    }
}

// ⚠ `packages/brink-desktop/src-tauri`'s `run_cli` sidecar command hardcodes
// a subset of these subcommand names in its own `ALLOWED_CLI_SUBCOMMANDS`
// allowlist (`src-tauri` cannot depend on this crate — it is deliberately
// excluded from the root cargo workspace, docs/desktop-shell-spec.md
// "Workspace placement"). Renaming or removing a variant here is checked by
// `packages/brink-desktop/src-tauri/src/lib.rs`'s
// `cli_allowlist_subcommands_exist_in_brink_cli_surface` test, which parses
// this enum as text and applies clap's default kebab-case renaming — keep
// every variant on that default (no `#[command(name = ...)]`/`rename_all`
// override) or update that test's parsing to match (#2507).
#[derive(Subcommand)]
enum Commands {
    /// Compile an .ink story (native pipeline)
    Compile {
        /// Entry-point .ink file
        input: PathBuf,
        /// Output file (format inferred from extension, defaults to stdout as
        /// .inkt). `.json` writes ink's own format. That is experimental, and
        /// only for `.ink` in the `strict-ink` dialect
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Compiler dialect (docs/t1b-surface-spec.md §1). `strict-ink`
        /// (default) rejects brink-extension syntax (`~ { … }` blocks,
        /// `#[…]`/`#{…}` sigil literals, indexing) with a targeted
        /// diagnostic; `brink` accepts and compiles the syntax (T1b-2 and
        /// T1b-3 are live). Mount-time only:
        /// never embedded in `.inkb`, never delivered to the runtime.
        /// Has to match the project's `brink.toml`, if there is one.
        #[arg(long, value_enum)]
        dialect: Option<DialectArg>,
        /// Typed-mode policy (docs/typed-mode-spec.md §1, TM-3). `gradual`
        /// (default) is today's behavior, byte-identical forever. `strict`
        /// makes `Unknown`/`Conflicted`-escaping inference a compile error
        /// and requires `--dialect brink` (a config error otherwise).
        /// Mount-time only: never embedded in `.inkb`. Has to match the
        /// project's `brink.toml`, if there is one.
        #[arg(long, value_enum)]
        types: Option<TypesArg>,
        /// Deny a diagnostic code, promoting it to a hard compile error
        /// (issue #1373). Repeatable. A code is overridable when its
        /// *default* severity is not `Error` (#1160) — every
        /// `Warning`/`Info`/`Hint`-default code, plus the **compat-deny**
        /// tier (issue #3373): specific `Error`-default codes, like
        /// `E194`, where inklecate rejects the program but brink can run
        /// it. An unrecognized or non-overridable code is ignored with a
        /// warning through the usual channel, never silently. The special
        /// code `warnings` (`-D warnings`, mirroring rustc) is
        /// `deny-warnings`: promote every diagnostic that would otherwise
        /// resolve to `Warning` up to `Error`, the CLI equivalent of
        /// `[lints] deny-warnings = true`. Always wins over the same code
        /// in a discovered `brink.toml`'s `[lints]` table (#1005 CLI/API >
        /// file > default precedence).
        #[arg(short = 'D', long = "deny", value_name = "CODE")]
        deny: Vec<String>,
        /// Force a diagnostic code to `Warning`, promotable back to `Error`
        /// by `-D warnings`/`deny-warnings` like any unconfigured warning
        /// (issue #1373). Repeatable; same overridability rules and
        /// precedence as `--deny`.
        #[arg(long = "warn", value_name = "CODE")]
        warn: Vec<String>,
        /// Suppress a diagnostic code entirely — it is not reported and
        /// does not affect whether the compile succeeds, even under `-D
        /// warnings`/`deny-warnings` (issue #1373; issue #3173 made `allow`
        /// mean suppression rather than a no-op). Repeatable; same
        /// overridability rules and precedence as `--deny` — this is also
        /// how a project opts a **compat-deny** code (e.g. `E194`) down
        /// from its `Error` default to nothing at all.
        #[arg(long = "allow", value_name = "CODE")]
        allow: Vec<String>,
        /// D6 (`docs/debugger-spec.md` §1.2/§2, issue #3184): emit the
        /// `SectionKind::DebugInfo` bytecode-offset → source-range section
        /// (tag `0x11`) — the dev/studio-compile debug flag the ship-policy
        /// ruling names. Off by default: a release compile omits the
        /// section entirely and the `.inkb` stays byte-identical to a
        /// pre-D6 compile. Mount-time only, no `brink.toml` spelling
        /// (`docs/debugger-spec.md` §1.2).
        #[arg(long = "debug-info")]
        debug_info: bool,
        #[command(flatten)]
        includes: IncludeArgs,
    },
    /// Convert between ink formats (.inkb, .inkt)
    Convert {
        /// Input file (.ink, .brink, .inkb, or .inkt)
        input: PathBuf,
        /// Output file (format inferred from extension, defaults to stdout as .inkt)
        #[arg(short, long)]
        output: Option<PathBuf>,
        #[command(flatten)]
        includes: IncludeArgs,
    },
    /// Export line tables from a compiled story as XLIFF 2.0
    ExportXliff {
        /// Input story file (.inkb, .ink, .brink, or .inkt)
        input: PathBuf,
        /// BCP 47 source language tag (e.g. "en")
        #[arg(long, default_value = "en")]
        src_lang: String,
        /// BCP 47 target language tag (e.g. "es")
        #[arg(long)]
        trg_lang: Option<String>,
        /// Output .xlf file (defaults to stdout)
        #[arg(short, long)]
        output: Option<PathBuf>,
        #[command(flatten)]
        includes: IncludeArgs,
    },
    /// Compile a translated XLIFF file into a .inkl locale overlay
    CompileLocale {
        /// Base .inkb file
        #[arg(long)]
        base: PathBuf,
        /// Translated .xlf file
        #[arg(long)]
        xliff: PathBuf,
        /// BCP 47 locale tag (e.g. "es", "ja")
        #[arg(long)]
        locale: String,
        /// Output .inkl file
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Regenerate XLIFF preserving existing translations after recompilation
    RegenerateXliff {
        /// Recompiled .inkb file
        #[arg(long)]
        base: PathBuf,
        /// Existing translated .xlf file
        #[arg(long)]
        existing: PathBuf,
        /// BCP 47 source language tag (e.g. "en")
        #[arg(long, default_value = "en")]
        src_lang: String,
        /// Output updated .xlf file (defaults to stdout)
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Migrate an existing XLIFF file's unit ids to the canonical
    /// scope-id-based scheme, preserving every translation, state, and hash
    /// in place. Safe to run unconditionally — units already on the new
    /// scheme are left untouched. Not needed after a `#@was` rename:
    /// `compile-locale` and `regenerate-xliff` rebind moved scope ids
    /// themselves.
    MigrateXliff {
        /// Existing .xlf file (any unit-id scheme)
        input: PathBuf,
        /// Output migrated .xlf file (defaults to stdout)
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Format .ink and .brink source files
    Fmt {
        /// .ink and .brink files to format
        files: Vec<PathBuf>,
        /// Check formatting without writing (exit 1 if unformatted)
        #[arg(long)]
        check: bool,
        /// Read ink from stdin, write formatted output to stdout
        #[arg(long)]
        stdin: bool,
    },
    /// Play an ink story interactively
    Play {
        /// Story file (.ink or .brink source, .inkb, or .inkt)
        file: PathBuf,
        /// Read choice inputs from a file (one 1-indexed choice per line)
        #[arg(short, long)]
        input: Option<PathBuf>,
        /// Typewriter speed in characters per second (0 = instant)
        #[arg(short, long, default_value_t = 30)]
        speed: u64,
        /// Locale overlay files (.inkl) — switchable at runtime via [l] key
        #[arg(long)]
        locale: Vec<PathBuf>,
        /// Save the execution transcript to a .brkt file after playing
        #[arg(long)]
        save_transcript: Option<PathBuf>,
        #[command(flatten)]
        includes: IncludeArgs,
    },
    /// Step through a story in a debugger (breakpoints, stepping, locals)
    #[command(long_about = "\
Step through a story from the terminal.

Compiles the story WITH debug info (`--debug-info`'s equivalent) — without it
there is nothing to map a bytecode position back to a line, so breakpoints
could not bind and `step` could not know when it had crossed a line.

Verbs are the same ones the scripted test harness and the studio use:
  break <file>:<line>   arm a breakpoint (1-based lines)
  run, continue         advance to the next breakpoint/choice/terminal
  step into|over|out    advance one SOURCE line   (`next` = `step over`)
  stepi into|over|out   advance one VM INSTRUCTION
  locals, stack, list   inspect

Pass --script to run a .dbg file non-interactively and print the transcript;
that is the same format the harness fixtures use, so a session can move
between the two without translation.")]
    Debug {
        /// Story file (.ink or .brink source, .inkb, or .inkt)
        file: PathBuf,
        /// Run a .dbg script instead of starting a REPL
        #[arg(long)]
        script: Option<PathBuf>,
        #[command(flatten)]
        includes: IncludeArgs,
    },
    /// Re-render a saved transcript against a story (optionally with a locale)
    Replay {
        /// Transcript file (.brkt)
        transcript: PathBuf,
        /// Story file (.ink or .brink source, .inkb, or .inkt)
        #[arg(short, long)]
        story: PathBuf,
        /// Locale overlay file (.inkl) to apply before rendering
        #[arg(long)]
        locale: Option<PathBuf>,
        #[command(flatten)]
        includes: IncludeArgs,
    },
    /// Scriptable IDE queries (definitions, references, …) over an ink project
    #[command(long_about = "\
Scriptable IDE queries over an ink project.

Address a symbol by its qualified name — the same dotted paths ink uses:
  intro            a knot
  intro.evidence   a stitch
  Colors.Red       a list item
Build the project from an entry file with --entry/-e (INCLUDEs are followed).
Use --format json for machine-readable output. Exit codes: 0 ok, 1 query-false,
2 usage error.")]
    Ide {
        #[command(subcommand)]
        command: ide::IdeCommand,
    },
    /// Apply auto-fixes to a project's diagnostics (auto-fix M6,
    /// `docs/autofix-spec.md` §8)
    #[command(long_about = "\
Apply the project's [fix] policy (docs/autofix-spec.md §6.1) to a fixpoint:
Safe fixes always batch, Suggested fixes batch only when the project (or
--suggested) promotes their code, Placeholder fixes never batch.

  brink fix story.ink                       apply to a fixpoint, write the files
  brink fix story.ink --dry-run             print the report, write nothing
  brink fix story.ink --diff                git apply-able patch to stdout
  brink fix story.ink --suggested           promote every Suggested fixer
  brink fix story.ink --suggested E025      promote just E025
  brink fix story.ink --code E025,E080      restrict to these codes

Exit codes: 0 fixpoint reached, 1 round cap hit or a fixer failed to
discharge its own diagnostic, 2 usage/IO error.")]
    Fix {
        /// Entry-point file (.ink or .brink); brink.toml is discovered from
        /// its directory exactly like `brink compile`.
        path: PathBuf,
        /// Print the report; write nothing.
        #[arg(long)]
        dry_run: bool,
        /// Emit a `git apply`-able unified diff instead of writing — to
        /// stdout, or to FILE if given. Implies no disk write. Composes with
        /// --dry-run (the report goes to stderr, stdout stays a clean patch)
        /// and always explains a cap-hit exit-1 on stderr, --dry-run or not.
        #[arg(long, value_name = "FILE", num_args = 0..=1, default_missing_value = "-")]
        diff: Option<String>,
        /// Promote the Suggested tier to batchable for this run. Bare:
        /// every Suggested-max fixer except one the project's brink.toml
        /// [fix] table set to "off" (off stays off). With a
        /// comma-separated code list: just those codes, which DOES win
        /// over an "off" entry for that code (naming a code is the
        /// explicit widening).
        #[arg(long, value_name = "CODE,...", num_args = 0..=1, default_missing_value = "*")]
        suggested: Option<String>,
        /// Also report every Placeholder-tier fix available (never
        /// applied — Placeholder fixes are never batchable).
        #[arg(long)]
        placeholder: bool,
        /// Restrict the run to these diagnostic codes (comma-separated).
        #[arg(long, value_name = "CODE", value_delimiter = ',')]
        code: Vec<String>,
        /// Round cap for the fixpoint loop (docs/autofix-spec.md §5).
        #[arg(long, default_value_t = brink_ide::fix::DEFAULT_MAX_ROUNDS)]
        max_rounds: u8,
        #[command(flatten)]
        includes: IncludeArgs,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    // Without `RUST_LOG`, these also say what they warn about.
    let level = match &cli.command {
        Some(
            Commands::Compile { .. }
            | Commands::CompileLocale { .. }
            | Commands::RegenerateXliff { .. }
            | Commands::MigrateXliff { .. },
        ) => LevelFilter::WARN,
        _ => LevelFilter::ERROR,
    };
    let filter = EnvFilter::builder().with_default_directive(level.into());
    // Not stdout: that is for the story, a patch or a report.
    tracing_subscriber::fmt()
        .with_env_filter(filter.from_env_lossy())
        .with_writer(std::io::stderr)
        .init();

    if let Some(command) = cli.command {
        return run_command(command);
    }

    ExitCode::SUCCESS
}

/// Log an `Err` via `tracing::error!` and collapse a fallible command's
/// result down to the process exit code `main` returns. Pulled out of
/// `run_command` so each match arm is one line — the match was tripping
/// `clippy::too_many_lines` on its own repeated `if let Err(e) = … { … }`
/// boilerplate well before it was doing anything complex per-command.
fn report_result(result: Result<(), Box<dyn std::error::Error>>) -> ExitCode {
    if let Err(e) = result {
        tracing::error!("{e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[expect(
    clippy::too_many_lines,
    reason = "one arm per command, which only passes its arguments on"
)]
fn run_command(command: Commands) -> ExitCode {
    match command {
        Commands::Compile {
            input,
            output,
            dialect,
            types,
            deny,
            warn,
            allow,
            debug_info,
            includes,
        } => {
            let (lints, deny_warnings) =
                lint_overrides::resolve_lint_overrides(&deny, &warn, &allow);
            let overrides = OptionOverrides {
                dialect: dialect.map(Into::into),
                types: types.map(Into::into),
                lints,
                deny_warnings,
                debug_info,
                ..OptionOverrides::default()
            };
            report_result(run_compile(
                &input,
                output.as_deref(),
                &overrides,
                &includes,
            ))
        }
        Commands::Convert {
            input,
            output,
            includes,
        } => run_convert_command(&input, output.as_deref(), &includes),
        Commands::ExportXliff {
            input,
            src_lang,
            trg_lang,
            output,
            includes,
        } => report_result(run_export_xliff(
            &input,
            &src_lang,
            trg_lang.as_deref(),
            output.as_deref(),
            &includes,
        )),
        Commands::CompileLocale {
            base,
            xliff,
            locale,
            output,
        } => report_result(run_compile_locale(&base, &xliff, &locale, &output)),
        Commands::RegenerateXliff {
            base,
            existing,
            src_lang,
            output,
        } => report_result(run_regenerate_xliff(
            &base,
            &existing,
            &src_lang,
            output.as_deref(),
        )),
        Commands::MigrateXliff { input, output } => {
            report_result(run_migrate_xliff(&input, output.as_deref()))
        }
        Commands::Fmt {
            files,
            check,
            stdin,
        } => report_result(run_fmt(&files, check, stdin)),
        Commands::Play {
            file,
            input,
            speed,
            locale,
            save_transcript,
            includes,
        } => {
            let locale_refs: Vec<&std::path::Path> = locale.iter().map(PathBuf::as_path).collect();
            report_result(run_play(
                &file,
                input.as_deref(),
                speed,
                &locale_refs,
                save_transcript.as_deref(),
                &includes,
            ))
        }
        Commands::Replay {
            transcript,
            story,
            locale,
            includes,
        } => report_result(run_replay(
            &transcript,
            &story,
            locale.as_deref(),
            &includes,
        )),
        Commands::Debug {
            file,
            script,
            includes,
        } => report_result(debug::run_debug(&file, script.as_deref(), &includes)),
        Commands::Ide { command } => ide::run(&command),
        Commands::Fix {
            path,
            dry_run,
            diff,
            suggested,
            placeholder,
            code,
            max_rounds,
            includes,
        } => fix::run(&fix::FixOpts {
            path,
            dry_run,
            diff,
            suggested,
            placeholder,
            code,
            max_rounds,
            includes,
        }),
    }
}

/// Log one compile diagnostic at the `tracing` level matching its actual
/// resolved severity (`ResolvedDiagnostic::severity`, issue #1162) — a
/// `[lints]` code down-leveled to `info`/`hint` must render at the matching
/// tier here rather than every `CompileOutput::warnings` entry printing as
/// `warn!` regardless of what it actually resolved to. Used for both the
/// non-fatal `CompileOutput::warnings` set and — since #1957 — the fatal
/// `CompileError::Diagnostics` payload,
/// so `Severity::Error` is a real, common case here now, not the dead arm
/// the match used to carry defensively.
///
/// Renders `path:start..end [CODE] message`. `ResolvedDiagnostic` carries a
/// byte-offset `range` and the file's `path`, but not a resolved line/column
/// or the quoted source line — `range` is deliberately left as raw byte
/// offsets (see its doc comment) because column units are consumer-specific
/// and the consumer already holds the source text to resolve them in the
/// unit it needs. A terminal-friendly line:column + source-quoting
/// presentation is possible (the CLI does still hold the source text) but is a follow-up, not this fix — this is the
/// "at least tell me the code, message, and where" bar, not a rustc-style
/// renderer.
fn log_diagnostic(path: &str, d: &brink_compiler::ResolvedDiagnostic) {
    let start = u32::from(d.range.start());
    let end = u32::from(d.range.end());
    match d.severity {
        brink_ir::Severity::Error => {
            tracing::error!("{path}:{start}..{end} [{}] {}", d.code.as_str(), d.message);
        }
        brink_ir::Severity::Warning => {
            tracing::warn!("{path}:{start}..{end} [{}] {}", d.code.as_str(), d.message);
        }
        brink_ir::Severity::Info => {
            tracing::info!("{path}:{start}..{end} [{}] {}", d.code.as_str(), d.message);
        }
        brink_ir::Severity::Hint => {
            tracing::debug!("{path}:{start}..{end} [{}] {}", d.code.as_str(), d.message);
        }
    }
}

/// Compile the project that `main` belongs to, and print what is wrong with it.
fn compile_source(
    main: &std::path::Path,
    overrides: &OptionOverrides,
    includes: &IncludeArgs,
) -> Result<(LiveProject, brink_format::StoryData), Box<dyn std::error::Error>> {
    compile_with(main, overrides, includes, |project| {
        let output = brink_compiler::project::compile(project)?;
        Ok((output.data, output.warnings))
    })
}

/// A compiled story, and the warnings about it.
type Compiled<T> =
    Result<(T, Vec<brink_compiler::ResolvedDiagnostic>), brink_compiler::CompileError>;

/// Open the project that `main` belongs to, compile it with `compile`, and
/// print what is wrong with it. Every command that takes a story's source goes
/// through here.
fn compile_with<T>(
    main: &std::path::Path,
    overrides: &OptionOverrides,
    includes: &IncludeArgs,
    compile: impl FnOnce(&LiveProject) -> Compiled<T>,
) -> Result<(LiveProject, T), Box<dyn std::error::Error>> {
    let (folder, project) = open_project(main, overrides, includes)?;
    let print = |diagnostics: &[brink_compiler::ResolvedDiagnostic]| {
        for d in diagnostics {
            log_diagnostic(&folder.shown(&d.path), d);
        }
    };
    match compile(&project) {
        Ok((output, warnings)) => {
            print(&warnings);
            Ok((project, output))
        }
        Err(error) => {
            if let brink_compiler::CompileError::Diagnostics(diagnostics) = &error {
                print(diagnostics);
            }
            Err(error.into())
        }
    }
}

fn run_compile(
    input: &std::path::Path,
    output: Option<&std::path::Path>,
    overrides: &OptionOverrides,
    includes: &IncludeArgs,
) -> Result<(), Box<dyn std::error::Error>> {
    let out_ext = output
        .and_then(|p| p.extension())
        .and_then(|e| e.to_str())
        .unwrap_or("inkt");

    if let Some(path) = output.filter(|_| out_ext == "json") {
        let (_, json) = compile_with(input, overrides, includes, |project| {
            let output = brink_compiler::project::compile_ink_json(project)?;
            Ok((output.json, output.warnings))
        })?;
        std::fs::write(path, json)?;
        return Ok(());
    }

    let (project, data) = compile_source(input, overrides, includes)?;

    if out_ext == "inkb" {
        let mut buf = Vec::new();
        brink_format::write_inkb(&data, &mut buf);
        if let Some(path) = output {
            std::fs::write(path, &buf)?;
            // The RESOLVED dialogue dialect beside the story (#3393, RULED
            // 2026-08-30): a derived product like the `.inkb` — never the
            // `brink.toml` source declaration — that an engine reads with
            // `@brink-lang/dialect`. Only when the project declares one.
            if let Some(json) = resolved_dialect_json(&project)? {
                let sidecar = path.with_extension("dialect.json");
                std::fs::write(&sidecar, json)?;
                tracing::info!("wrote {}", sidecar.display());
            }
        } else {
            std::io::stdout().lock().write_all(&buf)?;
        }
    } else {
        let mut buf = String::new();
        brink_format::write_inkt(&data, &mut buf)?;
        if let Some(path) = output {
            std::fs::write(path, &buf)?;
        } else {
            let stdout = std::io::stdout();
            let mut handle = stdout.lock();
            handle.write_all(buf.as_bytes())?;
            handle.write_all(b"\n")?;
        }
    }

    Ok(())
}

/// The project's resolved dialogue dialect as JSON (#3393), if its `brink.toml`
/// has a `[dialogue]`. One that can't be resolved fails the compile, rather
/// than shipping a story without its conventions.
fn resolved_dialect_json(
    project: &LiveProject,
) -> Result<Option<String>, Box<dyn std::error::Error>> {
    let settings = project.settings();
    if let Some(message) = &settings.dialogue_error {
        return Err(format!("brink.toml [dialogue]: {message}").into());
    }
    let json = settings.dialogue.as_ref().map(serde_json::to_string_pretty);
    Ok(json.transpose()?)
}

/// A linked program plus the per-file line tables `link` returns beside it
/// — what the debugger needs in hand to start a session.
type DebuggableProgram = (brink_runtime::Program, Vec<Vec<brink_format::LineEntry>>);

/// Load `input` and link it **with debug info**, for the debugger
/// (#3248). Source entries are recompiled with `debug_info: true`; a
/// prebuilt `.inkb`/`.inkt` is taken as-is, since whether it carries the
/// section was decided when it was built.
///
/// Returns the linked program rather than `StoryData` because every
/// debugger operation needs the `Program`'s resolvers — `resolve_source_line`
/// to bind a breakpoint, `resolve_debug_position`/`line_at` to say where it
/// stopped.
fn load_program_with_debug_info(
    input: &std::path::Path,
    includes: &IncludeArgs,
) -> Result<DebuggableProgram, Box<dyn std::error::Error>> {
    let data = if Language::from_extension(input).is_some() {
        let overrides = OptionOverrides {
            debug_info: true,
            ..OptionOverrides::default()
        };
        compile_source(input, &overrides, includes)?.1
    } else {
        load_story_data(input, includes)?
    };
    let linked = brink_runtime::link(&data)?;
    Ok(linked)
}

fn load_story_data(
    input: &std::path::Path,
    includes: &IncludeArgs,
) -> Result<brink_format::StoryData, Box<dyn std::error::Error>> {
    let ext = input.extension().and_then(|e| e.to_str()).unwrap_or("");
    if Language::from_extension(input).is_some() {
        // Source is compiled exactly as `brink compile` does it, with the
        // settings of its project, and nothing is written to disk.
        Ok(compile_source(input, &OptionOverrides::default(), includes)?.1)
    } else if ext == "inkb" {
        let bytes = std::fs::read(input)?;
        Ok(brink_format::read_inkb(&bytes)?)
    } else if ext == "inkt" {
        let text = std::fs::read_to_string(input)?;
        Ok(brink_format::read_inkt(&text)?)
    } else {
        Err(format!(
            "unsupported story format: {} (expected .ink, .brink, .inkb, or .inkt; \
             .ink.json ingestion was retired — compile the .ink source instead)",
            input.display()
        )
        .into())
    }
}

/// `Commands::Convert`'s dispatch — same one-line-arm rationale as
/// [`run_compile_command`].
fn run_convert_command(
    input: &std::path::Path,
    output: Option<&std::path::Path>,
    includes: &IncludeArgs,
) -> ExitCode {
    if let Err(e) = run_convert(input, output, includes) {
        tracing::error!("{e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn run_convert(
    input: &std::path::Path,
    output: Option<&std::path::Path>,
    includes: &IncludeArgs,
) -> Result<(), Box<dyn std::error::Error>> {
    let out_ext = output
        .and_then(|p| p.extension())
        .and_then(|e| e.to_str())
        .unwrap_or("inkt");
    if out_ext == "json" {
        return Err("only `brink compile` can write ink JSON".into());
    }

    let data = load_story_data(input, includes)?;

    if out_ext == "inkb" {
        let mut buf = Vec::new();
        brink_format::write_inkb(&data, &mut buf);
        if let Some(path) = output {
            std::fs::write(path, &buf)?;
        } else {
            std::io::stdout().lock().write_all(&buf)?;
        }
    } else {
        let mut buf = String::new();
        brink_format::write_inkt(&data, &mut buf)?;
        if let Some(path) = output {
            std::fs::write(path, &buf)?;
        } else {
            let stdout = std::io::stdout();
            let mut handle = stdout.lock();
            handle.write_all(buf.as_bytes())?;
            handle.write_all(b"\n")?;
        }
    }

    Ok(())
}

fn run_export_xliff(
    input: &std::path::Path,
    src_lang: &str,
    trg_lang: Option<&str>,
    output: Option<&std::path::Path>,
    includes: &IncludeArgs,
) -> Result<(), Box<dyn std::error::Error>> {
    // For .inkb files, extract the checksum from the header.
    let (data, checksum) = if input.extension().and_then(|e| e.to_str()) == Some("inkb") {
        let bytes = std::fs::read(input)?;
        let index = brink_format::read_inkb_index(&bytes)?;
        let story = brink_format::read_inkb(&bytes)?;
        (story, index.checksum)
    } else {
        (load_story_data(input, includes)?, 0)
    };

    let doc = brink_intl::generate_locale(&data, checksum, src_lang, trg_lang);
    let xml = xliff2::write::to_string(&doc)?;

    if let Some(path) = output {
        std::fs::write(path, &xml)?;
    } else {
        let stdout = std::io::stdout();
        let mut handle = stdout.lock();
        handle.write_all(xml.as_bytes())?;
        handle.write_all(b"\n")?;
    }

    Ok(())
}

/// A translation tool can put tags into a line that brink doesn't know. They
/// are left out, and only the translator can tell whether that is fine.
fn warn_about_dropped_tags(doc: &xliff2::Document) -> Result<(), brink_intl::IntlError> {
    for tag in brink_intl::dropped_tags(doc)? {
        tracing::warn!("{tag}");
    }
    Ok(())
}

fn run_compile_locale(
    base: &std::path::Path,
    xliff: &std::path::Path,
    locale: &str,
    output: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let base_bytes = std::fs::read(base)?;
    let xliff_text = std::fs::read_to_string(xliff)?;
    let doc = xliff2::read::read_xliff(&xliff_text)?;
    warn_about_dropped_tags(&doc)?;
    let inkl_bytes = brink_intl::compile_locale_xliff(&base_bytes, &doc, locale)?;
    std::fs::write(output, &inkl_bytes)?;
    Ok(())
}

fn run_regenerate_xliff(
    base: &std::path::Path,
    existing: &std::path::Path,
    src_lang: &str,
    output: Option<&std::path::Path>,
) -> Result<(), Box<dyn std::error::Error>> {
    let base_bytes = std::fs::read(base)?;
    let index = brink_format::read_inkb_index(&base_bytes)?;
    let data = brink_format::read_inkb(&base_bytes)?;

    let existing_text = std::fs::read_to_string(existing)?;
    let existing_doc = xliff2::read::read_xliff(&existing_text)?;
    warn_about_dropped_tags(&existing_doc)?;

    let merged_doc = brink_intl::regenerate_locale(&data, index.checksum, src_lang, &existing_doc)?;
    let xml = xliff2::write::to_string(&merged_doc)?;

    if let Some(path) = output {
        std::fs::write(path, &xml)?;
    } else {
        let stdout = std::io::stdout();
        let mut handle = stdout.lock();
        handle.write_all(xml.as_bytes())?;
        handle.write_all(b"\n")?;
    }

    Ok(())
}

fn run_migrate_xliff(
    input: &std::path::Path,
    output: Option<&std::path::Path>,
) -> Result<(), Box<dyn std::error::Error>> {
    let text = std::fs::read_to_string(input)?;
    let mut doc = xliff2::read::read_xliff(&text)?;

    for file in &doc.files {
        let has_scope_id = file
            .extensions
            .attributes
            .iter()
            .any(|a| a.namespace == "brink" && a.local_name == "scope-id");
        if !has_scope_id {
            tracing::warn!(
                "file {:?} has no brink:scope-id extension; migration falls back to \
                 file.id ({:?}) as the scope id, which will not match a freshly \
                 exported .xlf for the same scope",
                file.id,
                file.id
            );
        }
    }

    let changed = brink_intl::migrate_unit_ids(&mut doc)?;
    tracing::info!("migrated {changed} unit id(s)");
    let xml = xliff2::write::to_string(&doc)?;

    if let Some(path) = output {
        std::fs::write(path, &xml)?;
    } else {
        let stdout = std::io::stdout();
        let mut handle = stdout.lock();
        handle.write_all(xml.as_bytes())?;
        handle.write_all(b"\n")?;
    }

    Ok(())
}

/// The `[project] indent` that applies to `path`, from the `brink.toml`
/// discovered by walking up from its directory (#3149).
///
/// Per file rather than once for the whole run: `brink fmt a/x.ink b/y.ink`
/// can legitimately span two projects, and formatting one of them with the
/// other's indent width would be a silent, whole-file diff.
///
/// Every failure here (no config found, unreadable, malformed) counts as unset.
/// A malformed `brink.toml` is reported by `brink check`, and refusing to format
/// over it would make the formatter the messenger for an unrelated problem.
fn project_indent(path: &std::path::Path) -> Option<u8> {
    let dir = path.parent().unwrap_or(std::path::Path::new("."));
    let config_path = brink_project_config::find_config(dir)?;
    let text = std::fs::read_to_string(config_path).ok()?;
    brink_project_config::parse_str(&text).ok()?.0.indent
}

fn run_fmt(files: &[PathBuf], check: bool, stdin: bool) -> Result<(), Box<dyn std::error::Error>> {
    if stdin {
        // Text from stdin has no path, so it is read as ink, with the default
        // indent.
        let mut source = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut source)?;
        let formatted = brink_ide::format("stdin", &source, None)?;
        std::io::Write::write_all(&mut std::io::stdout().lock(), formatted.as_bytes())?;
        return Ok(());
    }

    if files.is_empty() {
        return Err("no files specified; use --stdin to read from stdin".into());
    }

    let mut any_unformatted = false;
    let mut any_left_alone = false;

    for path in files {
        let source = std::fs::read_to_string(path)?;
        let formatted =
            match brink_ide::format(&path.to_string_lossy(), &source, project_indent(path)) {
                Ok(formatted) => formatted,
                Err(why) => {
                    tracing::error!("{}: left as it was, because {why}", path.display());
                    any_left_alone = true;
                    continue;
                }
            };

        if check {
            if formatted != source {
                tracing::error!("{}: not formatted", path.display());
                any_unformatted = true;
            }
        } else if formatted != source {
            std::fs::write(path, &formatted)?;
        }
    }

    if any_left_alone {
        return Err("some files could not be formatted".into());
    }
    if any_unformatted {
        return Err("some files are not formatted".into());
    }

    Ok(())
}

fn run_play(
    file: &std::path::Path,
    input: Option<&std::path::Path>,
    speed: u64,
    locale_paths: &[&std::path::Path],
    save_transcript: Option<&std::path::Path>,
    includes: &IncludeArgs,
) -> Result<(), Box<dyn std::error::Error>> {
    let data = load_story_data(file, includes)?;
    let (program, line_tables) = brink_runtime::link(&data)?;
    let program = std::sync::Arc::new(program);

    if let Some(input_path) = input {
        // Batch mode: read choices from a file
        let mut story = brink_runtime::Story::new(std::sync::Arc::clone(&program), line_tables);
        let file = std::fs::File::open(input_path)?;
        let reader = std::io::BufReader::new(file);
        batch::play_loop(&mut story, reader.lines(), false)?;
        if let Some(path) = save_transcript {
            save_transcript_file(&story, &program, path)?;
        }
    } else if std::io::stdin().is_terminal() {
        // Interactive TUI mode
        let char_delay_ms = 1000_u64.checked_div(speed).unwrap_or(0);

        // Auto-discover .inkl files next to the story if none were specified.
        let discovered: Vec<PathBuf>;
        let effective_locale_paths: Vec<&std::path::Path> = if locale_paths.is_empty() {
            discovered = discover_inkl_files(file);
            discovered.iter().map(PathBuf::as_path).collect()
        } else {
            locale_paths.to_vec()
        };

        let locales = tui::load_locales(&effective_locale_paths)?;
        let base_tables = line_tables;
        tui::run(
            &program,
            &base_tables,
            &locales,
            &tui::TuiConfig { char_delay_ms },
        )?;
    } else {
        // Batch mode: stdin is piped
        let mut story = brink_runtime::Story::new(std::sync::Arc::clone(&program), line_tables);
        let stdin = std::io::stdin();
        batch::play_loop(&mut story, stdin.lock().lines(), false)?;
        if let Some(path) = save_transcript {
            save_transcript_file(&story, &program, path)?;
        }
    }

    Ok(())
}

fn save_transcript_file(
    story: &brink_runtime::Story,
    program: &brink_runtime::Program,
    path: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let bytes = brink_runtime::transcript::write_transcript(
        story.transcript(),
        program.source_checksum(),
        story.fragments(),
    );
    std::fs::write(path, bytes)?;
    Ok(())
}

fn run_replay(
    transcript_path: &std::path::Path,
    story_path: &std::path::Path,
    locale_path: Option<&std::path::Path>,
    includes: &IncludeArgs,
) -> Result<(), Box<dyn std::error::Error>> {
    let data = load_story_data(story_path, includes)?;
    let (program, base_tables) = brink_runtime::link(&data)?;

    // Load and validate transcript
    let transcript_bytes = std::fs::read(transcript_path)?;
    let transcript_data = brink_runtime::transcript::read_transcript(&transcript_bytes)?;

    if transcript_data.source_checksum != program.source_checksum() {
        return Err(
            brink_runtime::transcript::TranscriptError::ChecksumMismatch {
                transcript: transcript_data.source_checksum,
                program: program.source_checksum(),
            }
            .into(),
        );
    }

    // Optionally apply locale
    let line_tables = if let Some(locale_file) = locale_path {
        let locale_bytes = std::fs::read(locale_file)?;
        let locale_data = brink_format::read_inkl(&locale_bytes)?;
        brink_runtime::apply_locale(
            &program,
            &locale_data,
            &base_tables,
            brink_runtime::LocaleMode::Overlay,
        )?
    } else {
        base_tables
    };

    // Re-render transcript
    let lines = brink_runtime::transcript::render_transcript(
        &transcript_data.parts,
        &program,
        &line_tables,
        None,
        &transcript_data.fragments,
    );

    let mut stdout = std::io::stdout().lock();
    for (i, (text, _tags)) in lines.iter().enumerate() {
        if i > 0 {
            writeln!(stdout)?;
        }
        write!(stdout, "{text}")?;
    }
    writeln!(stdout)?;
    stdout.flush()?;

    Ok(())
}

/// Find all `.inkl` files in the same directory as the story file.
fn discover_inkl_files(story_path: &std::path::Path) -> Vec<PathBuf> {
    let Some(dir) = story_path.parent() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("inkl"))
        .collect();
    paths.sort();
    paths
}

#[cfg(test)]
mod dialect_output_tests {
    use super::{OptionOverrides, resolved_dialect_json};

    /// What a project with this `brink.toml` writes beside its story.
    fn sidecar(config: Option<&str>) -> Result<Option<String>, String> {
        let files = [("main.ink", Some("Hello.\n")), ("brink.toml", config)];
        let files = files.into_iter();
        let files = files.filter_map(|(path, text)| Some((path.to_owned(), text?.to_owned())));
        let tree = brink_source_tree::InMemory::new(files.collect());
        let overrides = OptionOverrides::default();
        let project = brink_compiler::project::open(&tree, "main.ink", &overrides).expect("opens");
        resolved_dialect_json(&project).map_err(|error| error.to_string())
    }

    #[test]
    fn no_config_or_no_dialogue_means_no_sidecar() {
        assert_eq!(sidecar(None), Ok(None));
        assert_eq!(sidecar(Some("[project]\nentry = \"main.ink\"\n")), Ok(None));
    }

    #[test]
    fn a_declared_dialogue_resolves_to_the_merged_artifact() {
        let config = "[dialogue]\npreset = \"at-cue\"\n\n[[dialogue.elements]]\nkind = \"action\"\nprefix = \">\"\n";
        let json = sidecar(Some(config)).expect("ok").expect("declared");
        let v: serde_json::Value = serde_json::from_str(&json).expect("json");
        let kinds: Vec<&str> = v["elements"]
            .as_array()
            .expect("elements")
            .iter()
            .filter_map(|e| e["kind"].as_str())
            .collect();
        assert_eq!(kinds, ["character", "parenthetical", "dialogue", "action"]);
        // Sugar is EXPANDED in the derived product — an engine sees patterns.
        assert!(v["elements"][3]["emitted"]["pattern"].is_string(), "{json}");
    }

    #[test]
    fn a_broken_declaration_fails_the_compile_loudly() {
        let err = sidecar(Some("[dialogue]\npreset = \"fountain\"\n")).expect_err("refused");
        assert!(err.contains("unknown dialogue preset"), "{err}");
    }
}
