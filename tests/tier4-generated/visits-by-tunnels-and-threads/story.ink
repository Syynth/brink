// Tunnels and threads into a stitch count the knot around it, and so does a
// choice that a thread offers.
VAR rounds = 0
-> main
== main
~ rounds++
-> side.room ->
After the tunnel: side {side}, room {side.room}.
<- side.door
After the thread: side {side}, door {side.door}.
-> DONE
== side
Never shown.
= room
->->
= door
* Open {side}
  Opened: main {main}, side {side}, door {side.door}.
  {rounds < 2: -> main}
  -> END
+ Knock {side}
  {rounds < 2: -> main}
  -> END
