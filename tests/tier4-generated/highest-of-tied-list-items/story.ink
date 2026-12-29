LIST Letters = a, b, c
LIST Numbers = one, two, three
VAR mixed = (a, three, c)
VAR other = (c, a, one, three)
{LIST_MAX(mixed)} {LIST_MIN(mixed)}
{LIST_MAX(other)} {LIST_MIN(other)}
{LIST_MAX(LIST_ALL(mixed))} {LIST_MIN(LIST_ALL(mixed))}
{LIST_MAX((c, three))} {LIST_MAX((three, c))}
{LIST_VALUE(mixed)}
-> END
