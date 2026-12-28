---
"@brink-lang/web": patch
---

Errors inside a struct or map literal in a knot now point to the right place.
They used to be misplaced, and reading a `~ temp` inside one could give a false
E193 warning.
