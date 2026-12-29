---
"@brink-lang/web": patch
---

In `.ink`, `-> shop ->->` returns after the tunnel. The `->->` was dropped
without an error, and refused on a choice line.
