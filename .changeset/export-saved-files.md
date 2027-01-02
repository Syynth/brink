---
"@brink-lang/studio": patch
---

`StudioApi.getConflictedFiles()` lists the files with unsaved edits that also
changed on disk. `file.saveAll` takes `{ leaveConflicts: true }`, which leaves
those files alone, for a save that the author didn't ask for: the desktop app's
autosave used to replace the version on disk before anybody had seen it.

`compile.run` takes in what was just typed, so `getDirtyFiles()` is right about
the text that was compiled.
