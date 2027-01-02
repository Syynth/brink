---
"@brink-lang/web": patch
---

Only spaces and tabs at the edges of a line are dropped, as in ink. Other kinds
of spaces are text: a non-breaking space, or the wide space that starts a
paragraph in Japanese. Formatting keeps them too.

In an ink file, a space after a comment counts: `{n}/* note */ -> next` prints a
space before what comes next, and `* [Go]/* note */ ` has a line break after the
choice.

Formatting an ink file indents a choice with a divert like the other choices,
and a gather without a label like one with a label.
