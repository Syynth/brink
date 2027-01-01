// recursion through tunnels that divert away
-> f(3) ->
Out.
-> END
== f(n)
~ temp mine = n * 2
f {n} {mine}
{n > 0: -> f(n - 1) ->}
-> g(mine, n)
- (back) back {n} {mine}
->->
== g(a, b)
~ temp mine = a + b
g {a} {b} {mine}
-> f.back
