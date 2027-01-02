VAR n = 0
* p {n == 0:
  ~ temp z = f()
  q
}
  Body {n}.
-> END
== function f()
~ n = n + 1
~ return n
