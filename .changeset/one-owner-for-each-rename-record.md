---
"@brink-lang/web": patch
---

In `.ink`, a `#@was(old_name)` at the top of a file counts for one thing only: the
module if it's on the line right below `#@module`, and otherwise the declaration
below it. Before, it could count for both, so old saves got wrong matches.
