---
"@brink-lang/web": patch
---

A whole number that doesn't fit in 32 bits is a compile error (`E200`), in an
expression and as a `LIST` item's value. It used to become another number:
`{5000000000}` printed `705032704`. A number of 20 digits or more says so too,
instead of "expression is missing an operand".
