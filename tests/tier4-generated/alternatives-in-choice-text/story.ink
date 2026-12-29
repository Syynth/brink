VAR n = 0
-> start
=== start ===
+ A {a|b|c}[ or {d|e}] and {f|g}
+ B {&h|i} # tag{&j|k}
+ {n > 1} C {{l|m}|{o|p}}
- {q|r} # t{s|u}
{n < 2:x {v|w}|y}
{"{one|two}"}{"{three|four}"}
~ n++
{n < 4: -> start}
-> END
