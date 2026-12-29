---
"@brink-lang/web": patch
---

In `.ink`, choices in a `{condition:` block without `- else:` style branches
are offered. They were lost, and the lines under them played at once.
