---
"@brink-lang/web": patch
---

Strict typing knows that ink's `(-> x)` parameter is a divert target. It used to
ask for an annotation (E065), and passing such a function something else wasn't
reported.
