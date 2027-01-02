---
"@brink-lang/web": patch
"@brink-lang/editor": patch
---

Three differences from ink in `.ink` files are gone:

- `- == foo` and `- = bar` start a knot or a stitch. They used to be printed as
  text. At the start of a branch in a `{…}` block they are an error.
- `= 3` is text. It used to be an error about a stitch without a name. A line
  with only `=` is still that error.
- A line has no tag for a `#` with nothing after it, as in `T #`, or `T # {x}`
  with an empty `x`. A choice still has an empty one. This holds for `.brink`
  as well.

`brink fmt` leaves `- == foo` on its line.
