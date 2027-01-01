// Temps go by name: two knots with a temp of the same name share it.
VAR steps = 0
-> start
== start
~ temp n = 3
~ temp k = "k"
n is {n}
-> other(8)
- (back)
n is {n}, k is {k}
-> third
- (again)
n is {n}, k is {k}
-> a(0)
== other(m)
~ temp n = 6
{m} {n}
-> start.back
== third
{false:
  ~ temp n = 1
}
Still {n}.
~ n = n + 1
-> start.again
== a(n)
~ temp seen = "a{n}"
- (top) a {n} {seen}
~ steps = steps + 1
{steps > 3: -> END}
-> b(n + 1)
== b(m)
~ temp seen = "b{m}"
b {m} {seen}
-> a.top
