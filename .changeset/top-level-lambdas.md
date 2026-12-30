---
"@brink-lang/web": patch
---

A lambda in a top-level `.brink` `var` or `const` is checked like one in a function. `var d: fn(int): int = |x: int|: int { let b = [1]; b.len() }` compiles, where it was refused (`E142`). Under strict types, mistakes inside such a lambda are compile errors, where they used to stop the story or go unnoticed.
