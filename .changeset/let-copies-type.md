---
"@brink-lang/web": patch
---

A `let` or `~ temp` that copies an annotated parameter or variable now has its
type. `let y = v;` no longer needs `y: int` when `v` is an `int`, and using `y`
as something else is an error.
