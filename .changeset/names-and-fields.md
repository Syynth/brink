---
"@brink-lang/web": patch
---

A global can be used in a function where a block, a loop or a lambda has a
variable of the same name: before that variable's `let` and after its block, the
name is the global. A local used where it isn't visible (`E082`, `E158`) is
reported while you type, without a second error about a missing type. With strict
types, reading or writing a field of a value that isn't a struct is an error
(`E185`) instead of stopping the story.
