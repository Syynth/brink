// Going back to a knot or stitch from inside it is not a new visit, whether
// by divert, tunnel, thread or function call.
VAR n = 0
-> loop.stitch
== loop
= stitch
~ n++
{n < 3: -> stitch}
Stitch: loop {loop}, stitch {loop.stitch}.
{n < 5: -> loop}
-> tunnels
== tunnels
~ n = 0
-> tunnel ->
Tunnel: {tunnel}.
-> tunnel ->
Again: {tunnel}.
~ n = 0
<- thread
Thread: {thread}.
~ count_down(3)
Function: {count_down}.
-> END
== tunnel
~ n++
{n < 3: -> tunnel ->}
->->
== thread
~ n++
{n < 3:
  <- thread
}
-> DONE
== function count_down(x)
{x > 0:
  ~ count_down(x - 1)
}
