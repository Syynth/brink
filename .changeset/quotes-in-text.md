---
"@brink-lang/web": patch
---

A `"` in a line of ink text is now an ordinary character, as in ink. Diverts,
tags, comments and escapes after it work, so `"Go on. -> k` goes to `k`, and
`{She said "hi|bye"}` is a sequence. This also applies inside closed quotes:
`"Item #4"` now has a tag, and `\#` prints the character. Strings in
expressions haven't changed.
