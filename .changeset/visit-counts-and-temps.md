---
"@brink-lang/web": patch
---

A visit count no longer reads 0 when a story only asks for it in the arguments
of `->-> knot(…)`, in a tag on a choice, in a `{…}` in a string, in a struct
field or in a few other places. A `~ temp` in a block in a choice's text, a
string or a tag can be used now. It was an error, or was skipped.
