// A divert through a value counts its target every time, even from inside it,
// and never the knot around it.
VAR n = 0
VAR target = -> start
-> target
== start
~ n++
{n < 3: -> target}
Start: {start}.
~ target = -> knot.stitch
~ n = 0
-> target
== knot
= stitch
~ n++
{n < 3: -> go(-> stitch)}
Stitch: knot {knot}, stitch {knot.stitch}.
-> back
== go(-> where)
-> where
== back
~ n++
-> tunnel ->
Back: {back}, tunnel {tunnel}.
{n < 6: -> onwards ->}
~ target = -> tunnel
-> target ->
Tunnel: {tunnel}.
-> END
== tunnel
->->
== onwards
->-> back
