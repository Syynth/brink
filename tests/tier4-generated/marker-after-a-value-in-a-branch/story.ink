VAR n = 5
{
- n > 9: {n}-year-old
- n > 3: {n} - b, {n}+{n}, {n} * 2 ~ c
- else: young
}
{n > 9:
  no
- else:
  <>-{n}\#-d
}
{n:
  {n} + a ~ b
}
{stopping:
- {n}-e
- never
}
-> END
