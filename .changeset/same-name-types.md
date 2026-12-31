---
"@brink-lang/web": patch
---

Under strict types, each variable has its own type. A variable of a block, a
loop or a lambda can have the name of another one with a different type, which
was refused (`E066`, `E063`), and hover and type hints show the right one of the
two. If only such another variable said what the type of one is, that one now
needs a written type (`E065`).
