---
"@brink-lang/web": patch
---

In `.brink`, a `flags` item can have a value, as in ink's `LIST`:
`flags Mood = awful = 2, bad, (fine = 7)`. An `.ink` file with such a list
converts to a `.brink` file that compiles.
