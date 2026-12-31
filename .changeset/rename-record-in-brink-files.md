---
"@brink-lang/web": patch
---

`.brink` files can record a renamed declaration with `@[was(old_name)]`, so that
older saves and translations still find it. Rename writes the line, and renaming
back removes it, in `.ink` too. Saves also survive a renamed `LIST`, and two
renames at once, such as a knot and a stitch in it.
