// `->-> x` from deep inside the caller, and x runs on
-> main
== main
~ temp n = 3
* [go]
  Nested {n}.
  { n == 3:
    -> tun(7) ->
    Not here.
  }
  Not here either.
- Gathered {n}.
-> END
- (later) Later {n}.
-> END
== tun(k)
~ temp n2 = k
In tunnel {k}.
->-> onward(k + 1)
== onward(z)
~ temp w = z * 2
Onward {z} {w}.
-> main.later
