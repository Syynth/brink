---
"@brink-lang/web": patch
---

Tags on a line of their own, with only choices or the end after them, now come
as a line of their own with empty text, as in ink. They used to be put on the
line before. In `.brink`, a line of only tags no longer adds an empty line after
other text: its tags go to the next text, as in ink. In `.ink`, the same goes for
a gather with only tags, `- # tag`.
