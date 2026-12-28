VAR n = 3
-> k
=== k ===
~ temp mood = "a{n > 1: happy|sad}b"
[{mood}]
~ mood = "a{n > 1:{n}|none}b"
[{mood}]
{shout("I am {&fine|well}")} {shout("{n > 1:many|one}")}
{"{n > 1:yes|no}" == "yes": same|different}
{say()}
{say()}
{say()}
-> END
=== function shout(s) ===
~ return s + "!"
=== function say() ===
~ return "It is {one|two}{n > 1: today}."
