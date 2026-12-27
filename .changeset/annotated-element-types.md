---
"@brink-lang/web": patch
---

A declared type such as `Array<int>` on a function's return or parameter is now
used for its element type too. Callers used to get E065 asking for an annotation
that was already there, and some arguments of the wrong type weren't reported.
