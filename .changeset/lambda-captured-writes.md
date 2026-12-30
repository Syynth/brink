---
"@brink-lang/web": patch
---

In a lambda, `push(a, x)`, `a.push(x)`, `pop`, `insert` and `remove` on a
variable from outside the lambda are a compile error (`E156`), and so is
passing one to a `ref` parameter. The lambda works on its own copy, so the
change was lost without a message. Assigning to one was an error already.
