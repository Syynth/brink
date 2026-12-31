---
"@brink-lang/web": patch
---

A type that doesn't match its annotation (`E063`) is now listed as an error, not
as a warning that settings can change. It was already always reported as an
error. A `[lints]` entry for it, which had no effect, now says that it can't be
overridden, and `@[allow(E063)]` is refused like it is for other errors.
