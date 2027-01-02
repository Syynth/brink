---
"@brink-lang/web": patch
---

A printed string that starts or ends with a line break now breaks the line, as
in ink. `{s} c` gives two lines when `s` ends with one, where it was a single
line with the break in it, and glue after `{s}` removes the break. Inside a tag
the break at the end stays.

A line that printed only `""` is a blank line, also when it has a function call
and a condition in it, like `{f()}{no:a}`.
