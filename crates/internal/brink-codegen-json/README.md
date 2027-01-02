# brink-codegen-json

Writes a story as ink JSON, in the same layout that ink's own compiler gives
it. It's here for three reasons:

- ink seeds a shuffle with the path of its container, and the path depends on
  the whole layout before it (#3538). `shuffle_paths` works that path out, for
  each knot that has a shuffle.
- The layout can be checked against ink's. `emit`'s output is a story that
  inkjs can play.
- An engine with an ink runtime can play what brink compiled. `brink compile -o
  story.json` and `compileInkJson` in `@brink-lang/web` write it, for `.ink` in
  the `strict-ink` dialect. That is experimental: it has only been played in
  inkjs.

## How it works

The story is lowered with `brink_ir::Layout::Ink`, through
`ProjectDb::ink_layout`. That keeps what ink gives a place in its layout and
brink normally drops, such as jumps that can't be reached. Everything else is
shared with a normal compile, which only asks for the knots with a shuffle.

`emit.rs` writes each container with a token (`@@…`) wherever a path goes.
`resolve.rs` fills in the paths once the tree is finished.

A `.brink` story that uses something ink doesn't have, such as a loop or a
struct, gets `EmitError::Unsupported`. Its shuffles keep a seed of brink's own.

## Checking it

Small stories are compared with inkjs's JSON in
`brink-test-harness/tests/integration/ink_layout.rs`. For a whole folder of
stories, run `tools/inkjs-oracle/compare-ink-json.mjs`:

| Stories | Play the same | Same structure |
|---|---|---|
| `tests/tier1` to `tier3` | 410 / 414 | 398 / 414 |
| `tests/tier4-generated` | 152 / 154 | 127 / 154 |

Three of the stories that play differently are about inkjs, which writes `3.0`
as `3` in its JSON and then reads it back as a whole number.

## What still differs

- An `INCLUDE`d file that has choices isn't put in a container of its own.
- Some spaces: in text before a divert, around escapes, and in alternatives that
  have nothing else.
- Some gathers that end a nested weave.
- The order of the items in a `VAR`'s starting list. ink uses it to choose
  between two items with the same value.
- The order of object keys.
