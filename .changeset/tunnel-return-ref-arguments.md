---
"@brink-lang/web": patch
---

`->-> t(y)` now passes `y` by reference when `t` takes it by `ref`. Changes `t`
made to it used to be lost.
