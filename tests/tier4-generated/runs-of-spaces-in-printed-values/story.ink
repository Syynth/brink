VAR gap = "  "
~ temp t = "a  b"
{t}.
a{gap}b
a {gap} b
{t}{gap}{t} # tag {t}{gap}c
{"a	b"} {both(t)}
* x{t}{gap}c
- {gap}{t}
-> END
=== function both(x) ===
~ return x + "  " + x
