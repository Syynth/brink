---
"@brink-lang/web": patch
---

Words such as `once`, `cycle`, `and`, `has` and `END` can be names in `.ink`, as
in ink: `VAR cycle = 3` and `{once|twice}` compile now, and `~ cycle(2)` calls
the function instead of printing the line. Anything left over on a `~` line,
such as the `4` in `~ x = 2 4`, is an error, and so is an assignment without a
value. Before, the rest was printed or dropped. A `TODO` with nothing after it
is story text, as in ink, and so isn't in the TODO panel.
