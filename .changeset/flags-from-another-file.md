---
"@brink-lang/web": patch
---

The items of a `pub flags` can be used in other files: after
`use story::inn::{Mood};`, both `Mood.calm` and `calm` work, and after
`use story::inn::{Mood as Other};`, `Other.calm` does. Two files can each have
`flags` with the same name, and one can't be used as the other. A `List<Mood>`
has to name flags that the file can use.

A name now means your own file's definition first, then an imported one. A
private definition in an unrelated file no longer gets in the way. And if one
file's `Mood` is imported as `Mood` and another's as `Other`, `Mood` is always
the first.
