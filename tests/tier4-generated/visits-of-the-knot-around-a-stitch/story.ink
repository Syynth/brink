// Diverting to a stitch or a label counts a visit to the knot and stitch
// around it, but only when the story wasn't already in them.
VAR round = 0
-> shop.counter
== shop
Never shown.
= counter
~ round++
Counter: shop {shop}, counter {shop.counter}, shelf {shop.shelf}, {TURNS_SINCE(-> shop)} turns since shop.
{round < 2: -> street}
-> shelf.label
= shelf
Never shown.
- (label) Shelf: shop {shop}, counter {shop.counter}, shelf {shop.shelf}, label {shop.shelf.label}.
* Leave
  -> street
* Stay
  Stayed: shop {shop}, {TURNS_SINCE(-> shop)} turns since shop.
  -> END
== street
Street: shop {shop}.
{round < 2: -> shop.counter}
-> shop.shelf.label
