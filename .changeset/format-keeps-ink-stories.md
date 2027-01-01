---
"@brink-lang/web": patch
---

Formatting an ink file never changes what it prints. It used to remove a space
at the end of a choice, and to add spaces inside strings. Formatting a second
time changes nothing either, text before the first knot is no longer indented in
a file with `==` knots, and a comment after a `STRUCT` stays.

An `INCLUDE` of a `.brink` file in an ink file is an error (`E201`), and the
editor no longer offers names from `.brink` files there.

A condition of `until` or `await` can't change anything through a method call
either, such as `xs.pop()`, through a `ref` argument, or through a function that
a variable or a field holds.
