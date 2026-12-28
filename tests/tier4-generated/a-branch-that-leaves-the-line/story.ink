VAR brave = true
-> start
=== start ===
You wait. {not brave: You run. -> outside} You stay. # still
{brave: You step out. # bold -> outside|You hide.} Nobody sees you. # hidden
-> END
=== outside ===
{&The wind bites. -> gate|Later.} It never stops.
-> END
=== gate ===
The gate is open.
-> END
