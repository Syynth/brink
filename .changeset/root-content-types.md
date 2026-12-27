---
"@brink-lang/web": patch
---

Strict typing now checks content before a file's first knot, with the same
errors as in a knot. The most common new one is E063 for `VAR items = 0`
followed by `~ items = #[1, 2]`: declare it as `VAR items: Array<int> = #[]`
instead. Projects with `types = "gradual"` aren't affected.
