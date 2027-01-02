---
"@brink-lang/web": patch
---

`{x:a} {b|c} d # {e|f}` compiles. An alternative in a tag or a string gave an
internal compiler error when a condition and another alternative came before it
on the line.
