---
"@brink-lang/web": patch
---

A declared type such as `Array<int>` on a function's return or parameter is now
used for its element type too. Callers used to get E065 asking for an annotation
that was already there, and some arguments of the wrong type weren't reported.

Reading an element of a param or temp uses its declared type as well: with
`xs: Array<int>`, `xs[0]`, `first(xs)`, `sorted(xs)` and the like are no longer
unknown.
