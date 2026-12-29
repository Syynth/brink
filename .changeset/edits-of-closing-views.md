---
"@brink-lang/editor": patch
"@brink-lang/studio": patch
---

An edit made just before its editor goes away is no longer left behind. Switching tabs or opening Settings or the Story Graph within half a second of typing left the file unmarked as changed, so "Save All" (and quitting the desktop app) skipped it, and left the Story Graph on the old program.
