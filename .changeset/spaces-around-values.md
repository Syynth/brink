---
"@brink-lang/web": patch
---

Spaces next to a `{value}` print where ink prints them: at the start of a
branch (`a{x: {n}|b}`), between two values in a multi-line branch, before a
divert (`{n} -> k`), and before an escape (`{n} \] x`, which also printed its
backslash).
