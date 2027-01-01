// A knot keeps its parameters and temps while the story is in another knot.
-> shop(10)
== shop(gold)
~ temp name = "Ada"
- (top)
{name} has {gold}.
* [Buy] -> buy(3)
* [Look] -> look
+ [Leave] -> END
- (paid) Paid. {name} has {gold} left.
-> top
== buy(price)
~ temp tax = 1
Costs {price + tax}.
-> shop.paid
== look
Nice.
{shop.top < 4: -> shop.top}
-> END
