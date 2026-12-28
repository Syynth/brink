// Tags at the start of a choice, a choice with only tags, and an empty one.
VAR n = 1
-> top
=== top
Pick.
* # a [Open] the door. # b
* # quiet
* {n} # c{n} [Wait]
* []
  The default.
  -> END
- Next.
-> top
