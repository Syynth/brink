---
"@brink-lang/web": patch
---

`\` works in ink tags: `# a \# b` is one tag, `a # b`. It used to end the tag
at the `#`, and `\{`, `\|` and `\]` were compile errors there.
