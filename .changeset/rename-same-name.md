---
"@brink-lang/web": patch
---

Variables with the same name in one function are kept apart. Rename, go to
definition, find references and hover no longer mix up a variable of a block, a
loop or a lambda with another one of that name. In `.ink`, renaming a temp that
is declared twice changes both declarations, and leaves files alone that don't
share it. In `.brink`, a renamed variable or struct keeps the space after it.
