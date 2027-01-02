---
"@brink-lang/web": patch
---

More of what ink refuses is an error in brink too:

- Two knots, stitches or labels with the same name (E022). It was a warning
  together with an internal compiler error.
- Two `VAR`s, `CONST`s, `LIST`s, `STRUCT`s, `EXTERNAL`s or list items with the
  same name (E023, E026), in `.ink` and `.brink`. It was a warning. `[lints]` in
  `brink.toml` can turn it back into one. Two `CONST`s with the same value are
  fine now, as in ink.
- In `.ink`, one name for two kinds of things, such as a `VAR` and a knot, or a
  parameter and a `VAR` (E206). `[lints]` can turn this off. It is only checked
  with `dialect = "strict-ink"`, which is the default.
- Text after the name of a knot or stitch on the same line, as in
  `== foo # tag`. It used to be played.

Two stories in one folder can use the same names. The second one got warnings
before.
