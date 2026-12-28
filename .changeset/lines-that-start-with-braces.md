---
"@brink-lang/web": patch
---

In a `.brink` file, a one-line `{if …}` or `{& …}` at the start of a line is part
of that line. `{if x: a} b` was shown on two lines, and `{& a|b}` on its own ran
into the next line.
