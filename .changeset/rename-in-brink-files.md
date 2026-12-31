---
"@brink-lang/web": patch
---

Rename no longer adds a `#@was(…)` line to a `.brink` file. That is ink syntax,
and the file didn't compile with it.
