---
"@brink-lang/web": patch
---

In `.brink`, a lambda's parameter without a type takes it from the written type of the variable that the lambda is declared as, so `let f: fn(Array<int>): int = |x| len(x)` compiles under strict types.
