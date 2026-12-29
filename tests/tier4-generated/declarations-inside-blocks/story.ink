VAR n = 1
-> start
=== start ===
{n:
one
VAR in_block = 2
CONST FIXED = 3
two
}
{
- n == 1:
LIST Mood = calm, (cross)
mood {Mood}
- else: VAR in_else = 4
}
{stopping:
- VAR in_sequence = 5
first
- second
}
{in_block} {FIXED} {in_else} {in_sequence}
-> END
