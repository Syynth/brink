---
"@brink-lang/web": patch
---

In a `.brink` file, the space beside a `{…}` is kept. `{n} {if x: a}` used to
lose it, as did `{n} -> tunnel ->`.
