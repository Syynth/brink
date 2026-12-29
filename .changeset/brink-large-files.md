---
"@brink-lang/web": patch
---

Compiling a file with many knots is several times faster, also after each edit:
a 15,900-line story recompiles in about 0.25 s instead of 2.6 s. The time used
to grow with the square of the number of knots.
