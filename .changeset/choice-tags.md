---
"@brink-lang/web": patch
---

In a `.brink` file, a choice keeps its tags. `* Go left # careful` used to drop
them without a warning, and `* [Go left # careful]` was an error.
