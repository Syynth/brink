---
"@brink-lang/web": patch
---

In an `.ink` file, the space before a divert in a `{…}` branch is kept:
`p {x: {n} -> next}` and `p{x: -> next}` used to lose it.
