---
"@brink-lang/web": patch
---

In `.brink`, the space at the start of a branch shows after other text, as in
ink: `p{if x: a} y` shows `p a y` instead of `pa y`. The same goes for a space
after `else:`, an alternation's character or a `|`. Leave the space out to keep
the two together.
