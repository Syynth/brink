---
"@brink-lang/web": patch
---

With `dialect = "strict-ink"`, brink's own syntax in the value of a `VAR` or
`CONST`, like `VAR a = #[1]`, is now an error (E051). It was already one
everywhere else.
