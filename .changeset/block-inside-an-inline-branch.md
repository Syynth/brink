---
"@brink-lang/web": patch
---

A multi-line block inside an inline `{…}` of an ink line keeps its line breaks,
as in ink. `Hi {x:a {stopping:` used to print the block's text right after
`Hi a`.

In both languages, text before a `{…}` can no longer end up after something its
branch printed first, like a function's text or a nested block's.
