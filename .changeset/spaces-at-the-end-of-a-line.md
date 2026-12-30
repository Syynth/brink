---
"@brink-lang/web": patch
---

A space at the end of a line is no longer part of its text, as in ink. `one ` and
then `<>two` prints `onetwo`, and a function's text no longer ends in a space.
Lines for translators that ended in one count as changed, once.
