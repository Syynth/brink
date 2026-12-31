---
"@brink-lang/web": patch
---

`compile` and `compileFragment` are faster on files with many warnings. They no
longer read the file from the start for each one.
