---
"@brink-lang/web": patch
---

Quick fixes for a call with too many arguments:

- In `.brink` files, the extra arguments of `call(f, …)` and `bind(f, …)` can be removed, like in ink.
- There is no longer a fix for `x += f(1, 2)` when `f` takes one argument. Taking out the extra one changed the result.
- A call in parentheses, as in `~ temp a = (f(1, 2))`, can be fixed.
