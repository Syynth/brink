---
"@brink-lang/web": patch
---

Visits are counted as in ink: `-> shop.counter` also counts a visit to `shop`,
and a knot that diverts to itself isn't counted again. `<- x` starts a thread
when `x` is a variable, where it used to play as `-> x`. A loop back to a label
inside a choice or a condition ends, and a game can jump to such a label.
`{not list}` prints `0` or `1`. Compiled `.inkb` stories must be rebuilt.
