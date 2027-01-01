---
"@brink-lang/web": patch
---

With strict types, an operator that can't work on its two types is now an error
where it stands, instead of stopping the story: `a - a` on arrays, `s < s` or
`s - 1` on text, and `-s`. Comparing a number with text (`n == "2"`) is an error
too. `n += "a"` on an `int` no longer leaves text in `n`.

`true + 1` and `x + 0.5` with an `int` parameter `x` are no longer refused.

The components of a vector or a matrix have types now, so `let a = v.x;` works.
`v.bogus` and `v.x = 1.0` are errors.
