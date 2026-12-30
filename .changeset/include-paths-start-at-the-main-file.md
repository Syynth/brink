---
"@brink-lang/web": patch
"@brink-lang/studio": patch
---

An `INCLUDE` path in an included file now starts at the main file's folder, as
in ink. It used to start at the folder of the file it was in, so `INCLUDE b.ink`
in `sub/a.ink` meant `sub/b.ink`; write `INCLUDE sub/b.ink` for that now. The
error for a file that isn't found names the `INCLUDE`, and says what to write if
the file is where brink used to look. Completion, go to definition, adding an
`INCLUDE` and moving files follow the same rule. Moving the main file to another
folder rewrites the paths in the files it includes.

Renaming a `.brink` file that others `use` is no longer reported as safe: they
can't find it under its new name.
