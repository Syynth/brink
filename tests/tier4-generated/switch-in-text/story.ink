VAR x = 2
-> start
== start
{TURNS_SINCE(-> start):
  - 0: Just now.
  - else: Never.
}
~ temp s = "a {x:
  - 1: one
  - 2: two
  }"
{s}
* C {x:
  - 1: one
  - 2: two
  }
* D {x:
  - 1: one
  - else: other
  }
- -> END
