VAR cycle = 3
VAR and = true
VAR mod = 2
VAR ref = 1
VAR TODO = 7
CONST END = 9
LIST or = INCLUDED, (hasnt)
-> once(5)
== once(shuffle)
~ temp stopping = shuffle + cycle
~ stopping = stopping mod mod
~ ref += 1
~ has(ref)
{cycle} {stopping} {ref} {END} {TODO} {once > 0: seen|new}
{and and and} {not and or and} {or hasnt INCLUDED} {or.hasnt}
{"{cycle}"} {IMPORT(4)}
{
- cycle == 3: three
- else: other
}
* (INCLUDE) [{mod}] chosen {INCLUDE}
- (EXTERNAL) gathered {EXTERNAL}
-> END
== function IMPORT(x)
~ return x
== function has(ref DONE)
~ DONE = DONE * 10
