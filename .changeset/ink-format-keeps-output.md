---
"@brink-lang/web": patch
---

Formatting an `.ink` file no longer changes what the story prints. It leaves
logic inside a string alone (`"{n > 1:{n}|none}"` used to get a space after the
`:`), and keeps a space after a choice's `]`, an escaped space (`\ `) at the end
of a line, and wide or non-breaking spaces around a line. A line above a
`== knot` written with two equals signs is no longer indented.
