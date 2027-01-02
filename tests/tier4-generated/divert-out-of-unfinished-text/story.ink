// A divert that leaves a choice's text, or a string, before it is finished.
// The text so far becomes story text, and the choice isn't offered.
VAR n = 0
-> shop
== shop
~ n++
Visit {n}.
* Hi {n == 1:
  -> shop
  - else: there
  } again
* Tea {true:
  -> milk ->
  } please
* {n > 2} Stop {true:
  -> DONE
  } here
* Out[]
  -> note
- {n < 3:-> shop}
-> note
== milk
with milk
->->
== note
~ temp sign = "Sign: {n > 0:-> last} unread"
{sign}
-> END
== last
the end.
* Really
- -> END
