---
"@brink-lang/web": patch
---

Multi-line blocks in the text of an ink choice, or in a string, work as in ink:

- Each branch of a `{stopping:`, `{cycle:`, `{once:` or `{shuffle:` block starts
  on a new line.
- A `{` followed by `- condition:` lines is no longer dropped.
- `{x:` followed by `- 1:` and `- 2:` picks the branch that matches `x`. It
  always picked the first one.
- A string keeps the spaces around a line break in it.

A `{TURNS_SINCE(-> knot):` block with a branch for each number counts the turns
since that knot, even if nothing else in the story asks for them.
