---
"@brink-lang/web": patch
---

A key brink doesn't know in the host manifest that `brink.toml` names is now a
warning, with its place in the file, such as `types[2].vaules`. It used to be
ignored, so a typo in one turned off what it was meant to set.
