---
"@brink-lang/web": patch
---

In `.ink`, tags at the start of a choice are kept when no text comes before them,
as in `* # tag [Open the door]`, and a choice with only tags is shown. An empty
choice, `* []`, is no longer shown as a blank one: like in ink, it is the default
that runs when no other choice is left.
