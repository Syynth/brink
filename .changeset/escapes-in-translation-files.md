---
"@brink-lang/web": patch
---

A `&`, a quote or a `<` in an attribute of an XLIFF file is read correctly. A
line with `brink:audio="tom &amp; jerry.ogg"` got the sound file
`tom &amp; jerry.ogg`, and each `regenerateXliff` escaped such a value once
more.
