---
"@brink-lang/web": patch
"@brink-lang/editor": patch
---

An `INCLUDE` line completes the file to include: the project's other `.ink` files, relative to the including file, leaving out the ones it already includes and narrowed to what was typed. Accepting one replaces the whole path typed so far. A completion item can now carry `replace_from`, where its replacement starts when that isn't the start of the word at the caret.
