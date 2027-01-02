---
"@brink-lang/editor": patch
---

A `FileProvider` can say why an included file isn't there (`whyUnavailable`), and hears
which ones are still missing (`onUnavailableIncludes`). `ProjectSession` looks for the
files that a changed file includes, and calls `onIncludesResolved` when it found
something new. `isOutsideFolder(path)` tells whether a file is from outside the
project's folder.
