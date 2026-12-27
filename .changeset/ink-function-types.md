---
"@brink-lang/web": patch
---

Strict typing now knows what ink's own functions return, such as `RANDOM`,
`FLOOR`, `LIST_COUNT` and `L(1)` for a `LIST L`. `~ temp j = RANDOM(1, 6)` used
to report E065.
