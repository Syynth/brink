LIST mood = calm, (happy), sad
LIST size = small, medium, large
CONST LOUD = 1.5
VAR m = ()
~ m = (calm, sad)
{m} {LIST_VALUE(happy)} {LOUD}
{LIST_MAX((large, sad))} {LIST_MAX((sad, large))}
{mood(2)} {mood(LIST_COUNT(m))} {mood()}
-> END
