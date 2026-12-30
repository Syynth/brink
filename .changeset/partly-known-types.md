---
"@brink-lang/web": patch
---

Under strict types, a `var` that starts as an empty array or map can be set to a filled one: `var a = []` and then `a = [1]`. It was refused because `Array<int>` isn't `Array<Unknown>` (`E063`).
