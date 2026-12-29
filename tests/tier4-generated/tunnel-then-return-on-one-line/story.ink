VAR n = 0
-> first ->
back {n}
-> second ->
back {n}
-> third ->
back {n}
-> fourth ->
back {n}
-> END
=== first
text -> shop ->->
not here
=== second
* choice -> shop ->->
* [other] -> shop ->->
- not here
=== third
{n: -> shop ->->}
not here
=== fourth
one
- gathered -> shop ->->
not here
=== shop
~ n++
in the shop
->->
