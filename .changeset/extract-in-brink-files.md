---
"@brink-lang/web": patch
---

`extract_to_knot` and `extract_to_function` work in `.brink` files: they write `flow name() { … }` and `fn name() { … }` instead of ink headers.

In both languages they now refuse a selection that would change the story without a warning: part of a block, a `return`, a `break` or `continue` without its loop, some of a set of choices, or tags for the line after it. Lines that end with a divert are replaced by `-> name` instead of a tunnel call.

The breakage report of extract, rename, move and delete also lists syntax errors. In `.ink`, a line with only `->->` counts as a divert line instead of a blank one.
