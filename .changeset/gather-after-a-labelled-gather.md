---
"@brink-lang/web": patch
---

In `.ink`, `- (loop)` followed by a plain `-` keeps its label, so `-> loop`
and `{loop}` work.
