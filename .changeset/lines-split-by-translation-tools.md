---
"@brink-lang/web": patch
---

A line that a translation tool split into several segments, one for each
sentence, is translated as a whole. `compileLocale` used only the first segment
and lost the rest of the line, and `regenerateXliff` did the same.
