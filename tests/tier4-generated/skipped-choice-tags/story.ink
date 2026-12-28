// A choice that isn't offered keeps its tags to itself.
VAR open = false
VAR k = 0
-> hall
=== hall
~ k = k + 1
The hall.
{k > 2: -> END}
* {open} The door # locked
* The window # glass
+ The chimney
- Back.
-> hall
