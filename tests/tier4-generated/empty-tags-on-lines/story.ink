VAR b = ""
VAR w = " "
VAR no = false
A # {b}
B #
C # {b} # c
D # {b}# d
E # # e
F # {w}
G # {no:x} # {b} # g # {b}
H # {b} {b}
I # /* x */
# {b}
J
{f()} K
{L # {b}|l}
{not no:
    M # {b}
    # {b} # m
}
N # {b} -> k
== k
O # {nothing()}
-> END
== function f()
f # {b} # f
~ return ""
== function nothing()
~ return
