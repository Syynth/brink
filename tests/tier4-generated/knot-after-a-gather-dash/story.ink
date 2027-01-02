Start. {twice(2)}
-> shop
- == shop ==
In the shop.
* Look around
  Shelves.
* Look up
- -> shop.back
- (shelf) = back
At the back.
{x == 1:
- true: -> street
}
-> END
- - === street ===
The street.
-> END
- /* a function */ == function twice(n)
~ return n * 2
VAR x = 1
