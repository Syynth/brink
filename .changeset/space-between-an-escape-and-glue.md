---
"@brink-lang/web": patch
---

A space between an escaped character and `<>` is kept, as in ink: `a \# <>`
and then `b` give `a # b`, not `a #b`.
