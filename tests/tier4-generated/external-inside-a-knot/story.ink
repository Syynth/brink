-> start
=== start ===
one {double(2)}
EXTERNAL double(x)
two
* a
EXTERNAL triple(x)
{triple(3)}
- three
{true:
EXTERNAL half(x)
four {half(8)}
}
-> side
= side
EXTERNAL same(x)
five {same(5)}
-> END
=== function double(x)
~ return x * 2
=== function triple(x)
~ return x * 3
=== function half(x)
~ return x / 2
=== function same(x)
~ return x
