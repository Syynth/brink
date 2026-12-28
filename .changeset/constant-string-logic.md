---
"@brink-lang/web": patch
---

`VAR greeting = "Hi {name}"` is now an error (E030), as it is in ink. The `{…}`
used to be dropped, leaving `"Hi "`. Other values the compiler can't work out,
such as `"a" + 1` or a `LIST`'s own name, are errors too (E083) and no longer
become an empty value.
