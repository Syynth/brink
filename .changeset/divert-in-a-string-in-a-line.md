---
"@brink-lang/web": patch
---

`Top {"q {x:-> k} r"} z` prints `Top q` before it goes to `k`, as in ink. `Top`
was lost. A line with a divert in a string like this is now several entries for
translators, not one.
