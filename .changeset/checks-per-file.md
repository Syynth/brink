---
"@brink-lang/web": patch
---

In a project with both `.ink` and `.brink` files, each file is now checked by the
rules of its own language. One `.ink` file used to switch some checks to the ink
rules for the whole project.
