---
"@brink-lang/web": patch
---

Using a field of a classic `~ temp` before its declaration (`{p.n}`,
`~ p.n = 4`, `push(p.items, 5)`) now fails at runtime with an error. The read
used to give nothing, and the writes were silently dropped.
