---
"@brink-lang/web": patch
---

Using a block-scoped `temp` or `let` before its declaration, or a lambda's own
parameter or `let` outside that lambda, is now a compile error (`E082`). Both
used to compile clean and then fail at runtime with `unresolved global`, or
silently drop the statement when it wrote a field. A local that a lambda cannot
capture is reported once, and a local the compiler
itself loses track of is an `E060` internal compiler error naming the variable.
