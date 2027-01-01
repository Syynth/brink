VAR x = 2
{x > 1:
  Big {&a|b}.
- else:
  Small.
}
{x:
- 1: One.
- 2: Two {!once}.
- else: Many.
}
-> END
