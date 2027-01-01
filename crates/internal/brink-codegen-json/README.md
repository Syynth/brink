# brink-codegen-json

Writes a story as ink JSON, in the same layout that ink's own compiler gives
it. Nothing an author uses depends on it yet. It's here for two reasons:

- ink seeds a shuffle with the path of its container, and the path depends on
  the whole layout before it (#3538). This is where brink works that path out.
- The layout can be checked against ink's. The output is a story that inkjs can
  play.

## How it works

The story is lowered with `brink_ir::Layout::Ink`, through
`ProjectDb::ink_layout`. That keeps what ink gives a place in its layout and
brink normally drops, such as jumps that can't be reached. Everything else is
shared with a normal compile, and a normal compile never asks for it.

`emit.rs` writes each container with a token (`@@…`) wherever a path goes.
`resolve.rs` fills in the paths once the tree is finished.

A `.brink` story that uses something ink doesn't have, such as a loop or a
struct, gets `EmitError::Unsupported`.

## Checking it

Small stories are compared with inkjs's JSON in
`brink-test-harness/tests/integration/ink_layout.rs`. For a whole folder of
stories, run `tools/inkjs-oracle/compare-ink-json.mjs`:

| Stories | Play the same | Same structure |
|---|---|---|
| `tests/tier1` to `tier3` | 410 / 414 | 394 / 414 |
| `tests/tier4-generated` | 111 / 112 | 90 / 112 |

Three of the stories that play differently are about inkjs, which writes `3.0`
as `3` in its JSON and then reads it back as a whole number.

## What still differs

- An `INCLUDE`d file that has choices isn't put in a container of its own.
- Spaces around tags and diverts, and in empty alternatives.
- Some gathers that end a nested weave.
- The order of the items in a `VAR`'s starting list. ink uses it to choose
  between two items with the same value.
- The order of object keys.
