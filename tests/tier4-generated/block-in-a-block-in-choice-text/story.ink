// A block directly inside another block's branch, in the text of a choice and
// in a string. It counts its visits like any other.
VAR n = 0
VAR x = 2
-> shop
== shop
~ n++
~ temp sign = "Sign: {cycle:
  - open
    {stopping:
    - early
    - late
    }
  - shut
  } today"
{sign}.
+ Ask {cycle:
  - about tea
    {x:
    - 1: with milk
    - 2: with lemon
    }
  - again
    {once:
    - politely
    }
  } please
+ Leave[ {true:
  {n > 1:
  for good
  - else:
  for now
  }
  }] quietly
  -> END
- {n < 4:-> shop}
-> END
