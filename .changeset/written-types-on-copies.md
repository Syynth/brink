---
"@brink-lang/web": patch
---

`let y: int = x; y.dbl()` compiles when `x` is a parameter. It was refused with `E142`, which asks for a type annotation, although `y` has one.
