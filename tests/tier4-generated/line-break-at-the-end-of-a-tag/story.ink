VAR x = true
VAR no = false
VAR e = ""
~ temp s = "a{x:
  q
}"
~ temp m = "a {x:
  q 
} "
T # {s}
T # {m} x
T #k {s} {s}
# {m}
T # {s} # {m} # z
* T # {s}
  U
* [T # {m}] V # {s}
  U
-
T # {x:{s}}
-> END
== function f()
~ return ""
== function h()
~ return
