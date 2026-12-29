VAR n = 0
-> start
=== start ===
Start
- (loop) loop {loop}
- next
~ n++
{n < 3: -> loop}
- (last) last {start.loop}
-
* a
- (one)
- two {one} {last}
-> END
