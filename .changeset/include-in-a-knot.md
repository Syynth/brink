---
"@brink-lang/web": patch
---

In a `.ink` file, an `INCLUDE` inside a knot no longer ends the knot, and one
inside a `{…}` block is read as an `INCLUDE`. A comment after the file name is
no longer part of the name.
