LIST Mood = Awful = -2, Bad, Fine
LIST Door = (Open) = 2, Shut
VAR mood = Bad
-> start
=== start
Mood {LIST_VALUE(mood)}, door {LIST_VALUE(Door)}: {mood}, {Door}.
{mood == Mood(-1): As bad as minus one.}
+ {LIST_VALUE(mood) < 0} [Cheer up]
  ~ mood++
  -> start
+ [Close the door]
  ~ Door = Shut
  Now {LIST_VALUE(Door)}, and all moods are {LIST_ALL(mood)}.
- -> END
