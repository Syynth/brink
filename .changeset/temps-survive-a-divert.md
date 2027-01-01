---
"@brink-lang/web": patch
---

A temp or parameter keeps its value while the story is in another knot. Before,
the other knot's temps overwrote it, so a shop could show the price instead of
the player's gold after coming back. In `.ink`, two knots with a temp of the
same name share it, as in ink. In `.brink`, each flow has its own. `ref`
parameters stay valid after a divert, and the debugger shows and edits the right
values. Compiled `.inkb` stories must be rebuilt.
