---
"@brink-lang/web": patch
---

Text on the same line as a multi-line `{…}` is no longer dropped:
`I have {n > 1:` with its branches on the following lines prints `I have`, as
in ink. The line's tags are kept too.
