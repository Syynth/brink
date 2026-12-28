"She said {true:"yes|no}
{She said "hi|bye"}
{true: "a|b"}
{f("a") == "a": "same|"different}
"x {f("c")} "y {true:"b {true:"c|d} e|f} -> next
=== next ===
"Next.
-> END
=== function f(x) ===
~ return x
