---
"@brink-lang/web": patch
---

`compileLocale` and `regenerateXliff` warn in the console about each tag in a
translated line that brink doesn't know and leaves out, such as `<x:nbsp/>` or
a placeholder that a translation tool added. They used to leave it out without
a word.
