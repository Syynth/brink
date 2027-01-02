---
"@brink-lang/web": patch
---

What is inside a tag in `.ink` is checked now, such as `p.mood` in
`# mood {p.mood}`. Type errors, brink features in a plain ink project and
effects were missed there, and a knot whose parameter is only used in a tag was
refused. Renaming a variable no longer breaks a tag that reads one of its
fields.
