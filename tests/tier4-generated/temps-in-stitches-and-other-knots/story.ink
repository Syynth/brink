// stitches share their knot's temps, and other knots come between
-> k.one(1)
== k
= one(x)
~ temp a = 10
one {x} {a}
-> j.q(5)
= two(y)
~ temp a = 20
two {y} {a}
-> j.r
= three
~ temp b = 9
three {b}
-> k.four(2)
= four(x)
four {x}
-> END
== j
= q(y)
~ temp c = y + 1
q {y} {c}
-> k.two(6)
= r
~ temp d = 4
r {d}
-> k.three
