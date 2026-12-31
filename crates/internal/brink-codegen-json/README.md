# brink-codegen-json (prototype)

Emits ink JSON from LIR, so other ink runtimes can play what brink compiles.
The original backend was removed on purpose in #548. This is an experiment to
see what bringing it back would take, and nothing in the product uses it.

## How it works

`emit.rs` writes each LIR container as one JSON container and uses placeholders
(`@@…`) for every jump target. `resolve.rs` fills in the real paths once the
tree is finished. The old backend predicted paths while it was still building.

Compile through `brink_compiler::compile_to_json` (feature `test-util`).

## Score

Stories that play the same as inkjs's own output, up to 40 playthroughs per
story and 6 choices deep. Score a folder with
`tools/inkjs-oracle/compare-ink-json.sh`.

| Stories | Same |
|---|---|
| `tests/tier1` to `tier3` | 408 / 414 |
| `tests/tier4-generated` | 87 / 88 |
| single-file stories in `tests_github` and `tests_patched` | 406 / 417 |

The old backend scored 233 / 414.

## Not done

- **Layout.** No real story has exactly the same JSON structure as inkjs's
  output. Tools that read the structure, not only play it, may not work.
- **Shuffles** pick a different order, because ink seeds them from the path.
  Matching the layout should fix this.
- **`KEEP_ALTERNATIVES`** is a global switch in `brink-ir`. It has to become a
  real compile option.
- **Native-only features** (`.brink` loops, structs, spans and so on) panic.
  They need diagnostics.
- Some real stories still differ and haven't been traced: list order for tied
  items, a leading space in choice text, and a few others.
- The code hasn't been cleaned up and doesn't pass clippy.
