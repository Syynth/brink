---
"@brink-lang/web": patch
---

A type name that doesn't exist, such as `let q: Bogus = 1`, is a compile error
(`E061`) wherever a type can be written, and in every `.brink` file. Before,
`.brink` projects only got it with `dialect = "brink"`, and temps, struct
fields and lambdas never did. For a list's name, the message says to write
`List<L>`.
