---
"@brink-lang/web": patch
---

With strict types, giving a built-in function something it can't use is now an
error, instead of stopping the story: `len(3)`, `sorted(m)` on a map, or
`a.filter(f)` where `f` doesn't return a `bool`. `push(a, "x")` on an
`Array<int>` is an error too, as `a.push("x")` already was.

What a method call gives is known, so `let n = m.len();` needs no type. That
includes a call on a field, as in `p.n.dbl()`.

`@[effects(pure)]` no longer accepts a method call that changes or reads a
global, such as `g.push(1)`.
