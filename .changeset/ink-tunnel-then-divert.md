---
"@brink-lang/web": patch
---

In `.ink` files, `-> a -> b` now runs `a` as a tunnel and then diverts to `b`, as
in ink. The story used to come back to the line after `b`.
