---
"@brink-lang/web": patch
---

Quoted text can have a `{…}` inside another one, so
`"I have {n > 1: {n} coins|one coin}," she said.` compiles. The same fix applies
to strings in `.brink` files.
