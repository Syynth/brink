VAR n = 1
-> start
=== start ===
{n:
* a
  text
  ** b
     -> END
  ** c
     *** d
         -> END
     *** e
         -> start
* f
  ** g[] -> END
* i -> END
}
