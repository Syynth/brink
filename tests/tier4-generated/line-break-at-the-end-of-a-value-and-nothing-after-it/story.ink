VAR x = true
VAR no = false
VAR e = ""
~ temp s = "a{x:
  q
}"
{s}{e}
1
k {s}{e}
2
k {s}{f()}
3
k {s}{h()}
4
k {s}{h()}{e}
5
k {s} {h()}
6
k {s}
{h()}{no:a}{f()}
7
-> END
== function f()
~ return ""
== function h()
~ return
