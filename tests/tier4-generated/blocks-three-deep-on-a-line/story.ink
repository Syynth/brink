// Blocks three deep on an ordinary line. The JSON export used to refuse them.
VAR n = 0
VAR x = 2
-> walk
== walk
~ n++
{&You|They} walk {stopping:
  - north
    {cycle:
    - slowly
    - fast
    }
  - south
    {x:
    - 1: alone
    - 2: together
      {
      - n == 2: singing
      - else: in silence
      }
    }
  } and stop.
{n < 4:-> walk}
-> END
