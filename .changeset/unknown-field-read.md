---
"@brink-lang/web": patch
---

Under strict typing, reading a field a struct doesn't declare (`p.bogus`) is now
a compile error (`E185`), as assigning to one already was. It used to compile
and then stop the story when that line was played. A `ref` argument naming a
missing field of an unannotated `VAR` is reported too (`E098`).
