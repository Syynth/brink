---
"@brink-lang/web": patch
---

Formatting an `.ink` file keeps wide and non-breaking spaces at the start and
end of a line, such as the one that starts a paragraph in Japanese. Ink prints
those; it only skips spaces and tabs.
