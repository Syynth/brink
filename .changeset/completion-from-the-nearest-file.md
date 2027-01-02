---
"@brink-lang/web": patch
---

When several files declare the same name, completion offers the one in a file you
already include, and otherwise in the nearest file. It used to offer whichever file
was loaded first, and could suggest an `INCLUDE` that wasn't needed.
