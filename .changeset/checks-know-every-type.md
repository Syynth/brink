---
"@brink-lang/web": patch
---

With strict types, more mistakes are errors instead of stopping the story:
`if a.first()`, a map key that may be `none`, `a.map(f)` where `f` changes a
global, and text from a call or `+` in an `int` field. The other spelling, such
as `if first(a)`, already was an error.

A variable that starts with a list item or a constant, as in `VAR mood = sad`,
has that value's type. Hovering a variable shows its type for every first value,
not only for a plain number or text.

`a.first() or b.first()` no longer stops the story.
