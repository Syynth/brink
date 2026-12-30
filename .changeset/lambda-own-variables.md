---
"@brink-lang/web": patch
---

In a `.brink` lambda, a method call on a variable that the lambda declares compiles: `|x: int|: int { let b = [1]; b.len() }`. It was refused because the type of `b` was unknown (`E142`). Mistakes with such a variable are found too.
