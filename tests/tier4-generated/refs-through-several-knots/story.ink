// refs through several knots and frames
-> start
== start
~ temp gold = 10
~ temp item = "x"
-> spend(gold, 3) ->
gold {gold}
-> trade(gold, item)
- (done) gold {gold} item {item}
~ twice(gold)
gold {gold}
-> END
== spend(ref g, by)
~ g = g - by
-> log(g, by)
== log(ref h, by)
~ h = h * 2
log {h} {by}
->->
== trade(ref g, ref i)
~ temp was = g
~ g = g + 1
~ i = "sword"
-> confirm(g, was)
== confirm(ref g, was)
~ g = g + 1
was {was} now {g}
-> start.done
== function twice(ref x)
~ x = x * 2
