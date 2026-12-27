---
"@brink-lang/web": patch
---

An empty or blank value is no longer lost when it comes first. As the first
output of a turn, a line holding only one now prints its blank line, as ink
does. At the start of a built string its space is kept: with
`~ temp t = " {n} left"`, `You have{t}` printed `You have3 left`.
