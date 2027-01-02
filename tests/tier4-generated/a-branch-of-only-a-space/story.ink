// A space is text, also when a branch has nothing else.
VAR n = 1
-> start
=== start ===
p{n: }y
p{n: |b}y
p{n == 2:b| }y
p{n == 2:b|}y
p{& |b}y
p{n: # t}y
p{n:# t}y
p{n: }
<>y
{n: }y
* go{n: }there
- p{n: }-> end
=== end ===
K.
-> END
