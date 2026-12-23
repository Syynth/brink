---
"@brink-lang/web": patch
---

The first analysis of a large project no longer slows down with the square of
its size. It scanned every symbol in the project again for each knot and
stitch; a 400-file project now compiles in about 1.6 s instead of 10 s (#3735).
