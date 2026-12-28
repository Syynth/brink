---
"@brink-lang/web": patch
---

In a branch of a multi-line block, a `-`, `+`, `*` or `~` after a `{value}` is
text, as in ink. `- x > 9: {x}-year-old` used to print `year-old` whatever `x`
was, and `{x} + 1` lost the `+ 1`.
