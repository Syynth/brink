VAR mood = -1
-> top
=== top
{mood:
- 1: glad
- -1: sad
- -2:
  very
  sad
- else: neither
}
{
- -mood > 1: low
- He said: nothing much
}
{He said: no|yes} {it is 8:30|it is 9:30} {-mood: some|none}
~ mood--
+ {mood > -4} [Again]
  -> top
* [Stop]
- -> END
