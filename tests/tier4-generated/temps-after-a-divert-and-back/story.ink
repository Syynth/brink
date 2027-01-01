// A knot's temps are still there after a divert to another knot and back.
-> start(3)
== start(coins)
~ temp name = "Ada"
{name} has {coins}.
<- offer("apple", -> back)
-> DONE
- (back) {name} has {coins} left.
-> shout("Bye")
- (out) {name}: {coins}.
-> END
== offer(what, -> ret)
* Buy {what}
  ~ temp price = 2
  Price: {price}.
  -> ret
== shout(what)
{what}!
-> start.out
