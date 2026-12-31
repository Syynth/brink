---
"@brink-lang/web": patch
"@brink-lang/studio": patch
---

`.brink` files are now always strictly typed, and always get the effect checks
(`E102`, `E103`, `E105`, `E108`, `E109`, `E119`) and the check for reserved names
(`E113`). Until now that depended on the project's `dialect` and `types`, which
are settings for `.ink` files and no longer affect `.brink` ones. A `.brink` file
that relied on gradual typing may need type annotations to compile. `E137`, the
error for `types = "gradual"` on a `.brink` file, is gone.
