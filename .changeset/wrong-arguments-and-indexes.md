---
"@brink-lang/web": patch
---

Under strict types, two more mistakes are compile errors (`E063`). An argument
of the wrong type is reported in a divert (`-> t("a")`), a tunnel, a thread and
`#fn(f, "a")`, as it already was in a call; the story used to play with it. So
is an index that can never work, such as `a["x"]` on an array or `m[1.5]` on a
map, which used to stop the story.
