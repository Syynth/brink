---
"@brink-lang/web": patch
---

Operators and list functions on values of different types work as in ink, where
the story used to stop with a type error: a list with something else in `&&` and
`||` (`{visits && bag}`), a bool with a string (`"on: " + flag`), a number with a
string in `?` (`"route 66" ? 66`), and `-`, `FLOOR` and `CEILING` of a bool.
`LIST_VALUE` of a list with several items gives the highest value instead of 0,
and `LIST_RANGE` takes such a list as a limit. Strict mode accepts
`string + bool`.
