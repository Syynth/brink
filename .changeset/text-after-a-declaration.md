---
"@brink-lang/web": patch
---

In ink, anything left over on the line after a `VAR`, `CONST`, `LIST` or
`EXTERNAL` is now an error, as in `VAR x = 1 foo`. It used to be printed as
text of the story.
