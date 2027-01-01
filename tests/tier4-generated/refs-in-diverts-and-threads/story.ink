// A `ref` parameter still points to the temp after a divert or a thread.
-> start
== start
~ temp n = 3
~ temp k = 1
n {n}
-> bump(n, -> back)
- (back) back: {n} {k}
<- opt(n, -> chosen)
main {n}
-> DONE
- (chosen) chosen: {n} {k}
-> END
== bump(ref v, -> ret)
~ v = v + 1
~ temp z = 9
v {v}
~ add(v)
~ add(z)
v {v} z {z}
-> ret
== opt(ref v, -> ret)
~ v = v + 1
* pick {v}
  ~ v = v + 10
  ~ temp w = 2
  -> ret
* other {v}
  -> ret
== function add(ref x)
~ x = x + 100
