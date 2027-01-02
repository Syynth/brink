VAR x = true
VAR no = false
VAR e = ""
~ temp w = " "
x
{f()} {no:a}
y
{h()}{no:a}
y
{f()}{h()}{no:a}
y
{h()}{no:a}{e}
y
{h()} {e}
y
{f()}{&|b}
y
{e + f()}{no:a}
y
{no:a}{w}
z
-> END
== function f()
~ return ""
== function h()
~ return
