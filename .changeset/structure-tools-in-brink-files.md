---
"@brink-lang/web": patch
---

Delete, reorder, sort, move, promote and demote work in `.brink` files, from the outline and as code actions.

In both languages:

- Docs (`///`) above a knot or flow always travel with it, also when sorting. In `.brink`, so do annotations. So does its indent: it is no longer left behind for the next header.
- References inside a moved stitch are updated, and a move is refused if a reference would end up somewhere else without an error.
- A function can't be demoted, and nothing can be moved into one. The start flow of a `.brink` file can't be demoted either.
- "Format knot" uses the project's indent setting.
