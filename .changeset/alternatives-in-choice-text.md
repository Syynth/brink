---
"@brink-lang/web": patch
---

Alternatives (`{a|b}`) in more than one choice, tag or string of a knot no
longer fail with an internal error (E060). In a game saved with an older build,
alternatives in those places start from their first option again.
