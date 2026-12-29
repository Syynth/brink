---
"@brink-lang/web": patch
---

In `.ink`, a list item's value can be negative (`LIST Mood = Awful = -2, Bad`),
and can come after the bracket of an item that starts in the list
(`LIST Door = (Open) = 2, Shut`), as in ink. Neither compiled before.
