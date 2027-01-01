---
"@brink-lang/web": patch
---

Two `.brink` files can each have a struct with the same name, and brink tells
them apart: a field has the type it has in its own file, `guest.boost()` calls
the function of the file it is written in, and one file's struct can't be used
as the other's. A struct imported under another name
(`use story::inn::{Guest as Other}`) works as a type. In `.ink`, a temp that is
declared again as an empty list keeps the list it belongs to, so `LIST_ALL`
still has its items.
