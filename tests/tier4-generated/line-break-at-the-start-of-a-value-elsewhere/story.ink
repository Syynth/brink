VAR x = true
VAR no = false
VAR e = ""
~ temp b = "{x:
  {""}
}"
~ temp l = b + "q"
~ temp d = l + b
k <>
{l}
{p(l)}
k {p(l)}
k {t(l)} m
{t(d)}
~ t(d)
* k {d} m
  {l}
* [k {d}] m {l}
  z
-
-> END
== function f()
~ return ""
== function h()
~ return
== function p(a)
{a} c
~ return
== function t(a)
T {a}
