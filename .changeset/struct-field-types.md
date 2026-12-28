---
"@brink-lang/web": patch
---

Under strict typing, reading a struct field (`p.n`, `p.pt.x`, `items[0].n`) now
has the field's declared type. It used to have the type of the whole struct, so
assigning, returning, passing or adding a field was refused (`E063`, `E066`,
`E071`, `E078`, `E065`). A field of the wrong type is now reported in places
that used to miss it, such as a field of an annotated parameter.
