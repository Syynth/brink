---
"@brink-lang/web": patch
---

A string can contain a conditional or a sequence, as in ink:
`~ temp x = "a{n > 1: big|small}"`. It used to be dropped from the string
without any error.
