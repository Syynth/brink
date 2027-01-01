---
"@brink-lang/web": patch
---

The space between a value and a tag is kept when the next line is glued on:
`{v} #tag` and then `<>x` show `1 x`, as in ink, where brink showed `1x`.
