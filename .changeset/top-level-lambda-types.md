---
"@brink-lang/web": patch
---

A `.brink` `var` or `const` without a written type has the type of the lambda it starts with: `var d = |x: int|: int x + 1` can be called under strict types. `d(5)` was refused because the type of `d` was unknown (`E065`).
