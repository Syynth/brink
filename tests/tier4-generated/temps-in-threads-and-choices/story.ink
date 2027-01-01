// threads and choices from several knots
-> hub(1)
== hub(n)
~ temp t = n * 10
Hub {n} {t}.
<- room("a", n)
<- room("b", n + 1)
* [stay] Stay {n} {t}.
- (after) After {n} {t}.
{n < 3: -> hub(n + 1)}
-> END
== room(name, lvl)
~ temp t = "t" + name
* [{name} {lvl}] Picked {name} {lvl} {t}.
  -> deep(lvl, -> hub.after)
== deep(v, -> back)
~ temp inner = v + 100
Deep {v} {inner}.
-> back
