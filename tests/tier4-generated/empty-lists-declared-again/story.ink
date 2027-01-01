LIST L = a, b, c
LIST M = d, e
VAR g = (a)
~ temp start = (d)
-> loop
=== loop
~ temp n = 0
- (top)
~ temp m = ()
Loop {LIST_ALL(m)}.
~ m += a
~ n++
{ n < 3:
  -> top
}
-> other
=== other
~ temp m = ()
~ temp start = ()
Other {LIST_ALL(m)}, {LIST_ALL(start)}.
~ m = (d)
-> param((b))
=== param(x)
Param {x}: {LIST_ALL(x)}.
{ x:
  -> param(())
}
<- thread((), ())
-> tunnel(()) ->
-> reference(g)
=== thread(x, y)
Thread {LIST_ALL(x)}, {LIST_ALL(y)}.
-> DONE
=== tunnel(m)
~ temp n = ()
Tunnel {LIST_ALL(m)}, {LIST_ALL(n)}.
->->
=== reference(ref r)
Function {f(())}.
-> after
=== after
~ temp r = ()
After {LIST_ALL(r)}, {g}.
~ temp m = LIST_ALL(r)
{LIST_ALL(m)}.
-> stitched
=== stitched
-> one
= one
~ temp s = (c)
-> two
= two
~ temp t = ()
Two {LIST_ALL(t)}.
-> three(())
= three(s)
Three {LIST_ALL(s)}.
* [once more] -> again
* -> END
=== again
~ temp s = ()
Again {LIST_ALL(s)}.
-> END
=== function f(m)
~ temp n = ()
~ return LIST_ALL(m) + LIST_ALL(n)
