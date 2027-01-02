---
"@brink-lang/web": patch
---

A string and a choice's text keep the spaces on both sides of a `{…}` that
prints nothing, as in ink: with an empty `e`, `"a {e} b"` is `"a  b"` and
`* Hi {e} you` offers `Hi  you` with two spaces. A printed line still has one
space between words, now also inside a value, so a `"q  r"` prints as `q r`.

`Come{f("")}`, where `f(x)` prints `{x} in`, prints `Come in` instead of `Comein`.
