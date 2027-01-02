---
"@brink-lang/web": patch
---

Formatting an `.ink` file lays out a `{…}` over several lines evenly. The `}` and the
branches are level with the line that has the `{`, and the branches are one level
deeper if the `{` stands alone or its line starts with a `-`. This also goes for a
block that starts on the line of a choice, a gather or other text. A `~` line right
below a stitch's header is level with the stitch's text.
