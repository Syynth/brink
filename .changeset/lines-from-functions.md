---
"@brink-lang/web": patch
---

A function called inside a line of text that prints several lines now gives
several lines, as in ink. They used to come as one line with line breaks in it.
The same goes for a captured block with several lines in `.brink`.

A saved transcript with such a line in it can't be opened by an older version.
