---
"@brink-lang/web": patch
---

Spaces work as in ink, in `.ink` and `.brink`:

- A choice and a string keep the spaces on both sides of a `{…}` that prints
  nothing. With an empty `x`, `* Hi {x} b` shows `Hi  b`, and `"a {x} b"` is
  equal to `"a  b"`. They had one space there before, so a comparison could go
  the other way than in ink.
- A printed line has one space where a value has several. `{t}` prints `a b`
  for `"a  b"`. The value itself keeps them.
