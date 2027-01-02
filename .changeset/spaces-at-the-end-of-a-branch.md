---
"@brink-lang/web": patch
---

A space at the end of a branch shows, as in ink: `p{if x:{n} }y` in `.brink` prints
`p1 y` instead of `p1y`. In `.ink`, a branch with nothing but a space in it prints
that space, as in `p{x: }y`. An `else if` in a line of `.brink` text no longer prints
after the rest of the line.
