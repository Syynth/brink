---
"@brink-lang/web": patch
---

The order in which files are added to a project no longer makes a difference. It
could decide the order of a compiled `.brink` story's contents, which of two
definitions with the same name counts, and which module an included file is in.
