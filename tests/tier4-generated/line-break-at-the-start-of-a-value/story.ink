VAR x = true
VAR no = false
VAR e = ""
~ temp b = "{x:
  {""}
}"
~ temp l = b + "q"
~ temp d = l + b
{b}
1
{l}
2
k {l}
3
k {l} c
4
k {d} c
{d}{d}
5
k {b}{e}
6
k {b + b} m
7
{x:{l}|n} c
-> END
== function f()
~ return ""
== function h()
~ return
