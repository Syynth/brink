VAR n = 0
-> start
== start
Hi {true:a {stopping:
  - y
  - z #one
  } b|c} d #two
{up()} {&a {up()} {true:
  - {true:q {up()}}
    r
  } {up()}|c} {up()}
* [Again] -> again
== again
Yes {true:{x()}{stopping:
  - ~ f()
  - -> t ->
  } b|c} d
-> start2
== start2
Hi {true:a {once:
  - y
  -> k
  }|c} d
-> END
== t
in t
->->
== k
in k
-> END
== function x
~ return 1
== function f
in f
~ return
== function up
~ n++
~ return n
