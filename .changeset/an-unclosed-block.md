---
"@brink-lang/web": patch
---

A `{` that isn't closed yet no longer hides the knots and flows after it, so the
outline, completion and other files still find them while you type. In ink, a
missing `}` at the end of a file is now an error, and the error is at the `{`.
