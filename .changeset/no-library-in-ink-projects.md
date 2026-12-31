---
"@brink-lang/web": patch
---

A project with only `.ink` files no longer has brink's `.brink` library in it.
An ink story can now declare a struct called `Cue` or an external function called
`scene_entered` without an error (E023, E181, E184), and `list_files` and
`project_outline` don't list the library for it.
