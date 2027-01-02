# brink compile

Compile `.ink` source files to bytecode. The input file is the story's entry point; `INCLUDE` directives are resolved automatically.

As in ink, an `INCLUDE` path starts at the folder of the entry point, whichever file the `INCLUDE` is in. If `story.ink` includes `scenes/one.ink`, that file includes its neighbour with `INCLUDE scenes/two.ink`.

```sh
brink compile <INPUT> [--output <OUTPUT>] [--dialect <strict-ink|brink>] [--types <gradual|strict>] [-D <CODE>]... [--warn <CODE>]... [--allow <CODE>]... [--debug-info] [--allow-include <FOLDER>]...
```

## Options

| Flag | Default | Description |
|------|---------|-------------|
| `--output <FILE>` / `-o` | stdout | Output file path. Format inferred from extension. |
| `--dialect <DIALECT>` | `strict-ink`, or what [`brink.toml`](../project-config.md) says | For `.ink` files. Has to match `brink.toml`. `strict-ink` rejects [brink-dialect extension syntax](../dialect/index.md) (`~ { … }` blocks, `#[…]`/`#{…}` literals, indexing) with a targeted diagnostic; `brink` accepts it. Mount-time only — never embedded in the compiled output. |
| `--types <POLICY>` | `strict` with `--dialect brink`, otherwise `gradual`, or what [`brink.toml`](../project-config.md) says | How `.ink` files are typed. Has to match `brink.toml`. `strict` requires `--dialect brink` and makes `Unknown`/`Conflicted`-escaping inference a compile error. A `.brink` file is always strict, whatever this says. Mount-time only. |
| `--deny <CODE>` / `-D <CODE>` | — (repeatable) | Promote diagnostic `CODE` to a hard compile error. Only codes whose *default* severity is not `Error` are overridable — see [Lint severity](../project-config.md#lint-severity). The special code `warnings` (`-D warnings`, mirroring `rustc`) is `deny-warnings`: promote every otherwise-`Warning` diagnostic to `Error`. |
| `--warn <CODE>` | — (repeatable) | Force `CODE` to `Warning`, still promotable by `-D warnings`/a project's `deny-warnings`. |
| `--allow <CODE>` | — (repeatable) | Force `CODE` to stay `Warning` even under `-D warnings`/`deny-warnings`. |
| `--debug-info` | off | Emit the `DebugInfo` section (`.inkb` tag `0x11`) mapping bytecode offsets to source ranges — a dev/studio-compile debug flag (`docs/debugger-spec.md` §1.2/§2). Off by default: a release compile omits the section entirely and the output stays byte-identical to a pre-D6 compile. Mount-time only — no `brink.toml` spelling. |
| `--allow-include <FOLDER>` | — (repeatable) | Let the story `INCLUDE` the `.ink` files in this folder, which is outside the project's. See [Files outside the project's folder](#files-outside-the-projects-folder). |

`--deny`, `--warn`, `--allow` and `-D warnings` win over the project's `brink.toml`. `--dialect` and `--types` are for a story without one: with a `brink.toml`, they have to match it, or the command stops and says where the value came from. See [Project Settings](../project-config.md#precedence).

## Files outside the project's folder

A story can only include files in its project's folder, so that one you downloaded can't read others. That is the folder with [`brink.toml`](../project-config.md#discovery), or the main file's if there is none. Including any other file is an error, which says what to add:

```sh
brink compile main.ink --allow-include ../shared
```

Every command that reads a story's source has this option.

## Output formats

Output format is determined by the file extension:

| Extension | Format |
|-----------|--------|
| `.inkb` | Binary bytecode (production format) |
| `.inkt` | Human-readable text dump (debugging) |
| `.json` | Ink's own format, for an ink runtime ([experimental](#ink-json)) |

When no `-o` flag is given, `.inkt` is printed to stdout.

### Ink JSON

A `.json` file has the format of ink's own compiler, so that an engine with an
ink runtime can play a story that brink compiled:

```sh
brink compile story.ink -o story.ink.json
```

This is experimental:

- It only works for `.ink` in the `strict-ink` dialect. A `.brink` story, or one
  with `--dialect brink`, is an error.
- The result has been played in [inkjs](https://github.com/y-lohse/inkjs), but
  not in ink's C# runtime or its Unity plugin.
- A few things play differently from a story that ink compiled. The
  [list](https://github.com/Syynth/brink/blob/main/crates/internal/brink-codegen-json/README.md#what-still-differs)
  is in the brink repository.
- `--debug-info` has no effect on it.

## Examples

```sh
# Compile to binary
brink compile story.ink -o story.inkb

# Debug dump to file
brink compile story.ink -o story.inkt

# Debug dump to stdout
brink compile story.ink

# Fail the compile if E014 (an ordinarily-Warning code) fires
brink compile story.ink -D E014

# Fail the compile on ANY diagnostic that would otherwise be a warning
brink compile story.ink -D warnings

# ...but keep E014 as a warning even under -D warnings
brink compile story.ink -D warnings --allow E014
```

## Errors and warnings

Errors and warnings are printed to stderr, so they never mix with a story printed to stdout. To see only errors, set `RUST_LOG=error`. `RUST_LOG=info` also shows messages that are only information.
