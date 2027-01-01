// Temps outside knots and in a tunnel survive a divert, and each call has its own.
~ temp n = 3
-> k(5)
- (back) back: {n}
-> t(n) ->
after the tunnel: {n}
{f(20)} {n}
-> END
== k(q)
q {q}
-> back
== t(a)
a {a}
-> u(7)
- (again) again {a}
{a < 5:
  ~ a = a + 2
  -> t(a) ->
  inner done, {a}
}
->->
== u(b)
~ temp c = 8
b {b} {c}
-> t.again
== function f(x)
~ temp y = x + 1
{x > 18:
  ~ return f(x - 1) + y
}
~ return y
