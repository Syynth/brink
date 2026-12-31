# brink-codegen-json (prototype)

Emits ink JSON from LIR, so other ink runtimes can play what brink compiles.
The original backend was removed on purpose in #548. This is an experiment to
see what bringing it back would take, and nothing in the product uses it.

## How it works

`emit.rs` writes each LIR container as one JSON container and uses placeholders
(`@@…`) for every jump target. `resolve.rs` fills in the real paths once the
tree is finished. The old backend predicted paths while it was still building.

Compile through `brink_compiler::compile_to_json` (feature `test-util`).

The layout follows ink's compiler: which weaves get a container, how choices
and gathers are numbered, where a choice goes when it ends, and when a path is
relative. Some of that needs text and jumps that brink normally drops because
they can't be reached. `KEEP_ALTERNATIVES` in `brink-ir` keeps them.

## Score

Run `tools/inkjs-oracle/compare-ink-json.sh` on a folder of stories.

- **Plays the same**: same output as inkjs's own JSON, in up to 40
  playthroughs per story, 6 choices deep.
- **Same structure**: the same JSON tree, paths included. Object key order is
  ignored.

| Stories | Plays the same | Same structure |
|---|---|---|
| `tests/tier1` to `tier3` | 410 / 414 | 392 / 414 |
| `tests/tier4-generated` | 87 / 88 | 67 / 88 |
| single-file stories in `tests_github` and `tests_patched` | 413 / 417 | 369 / 417 |

The old backend had 233 and 115 of 414.

## Not done

- **Object key order** doesn't follow ink's, so the files aren't the same byte
  for byte.
- **Layout that still differs**: `INCLUDE`d files with choices, a nested block
  followed by code, spaces around tags and in empty alternatives, some deeper
  gathers, and the `"listDefs"` order of tied items.
- `includes/included-file-trailing-weave` ends too early.
- **`KEEP_ALTERNATIVES`** is a global switch in `brink-ir`. It has to become a
  real compile option.
- **Native-only features** (`.brink` loops, structs, spans and so on) panic.
  They need diagnostics.
- The code hasn't been cleaned up and doesn't pass clippy.
