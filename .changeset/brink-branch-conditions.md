---
"@brink-lang/web": patch
---

In `.ink`, a case or condition can start with a minus sign: `- -1: text` used to
be read as text, and the block picked the wrong branch. Text with a colon is no
longer taken for a condition, so `- He said: no` and `{He said: no|yes}` compile.
