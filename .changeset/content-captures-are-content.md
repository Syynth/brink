---
"@brink-lang/web": patch
---

When a convention or a `!name` handler captures text into a parameter declared
`content`, the captured text is now a line of its own that translators can see.
It's also no longer a type error (`E063`) in a project with strict types.
