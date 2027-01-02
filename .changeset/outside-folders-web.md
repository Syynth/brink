---
"@brink-lang/web": patch
---

`EditorSession.setFileUnavailable(path, howToAllow)` says why there is no text for a
file that an `INCLUDE` names, for the error about it. A file from outside the project's
folder is read-only: it can't be edited, and a rename, a move or "fix all" never
changes it.
