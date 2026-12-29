VAR seen = 0
-> start
=== start ===
* look
- ~ seen = 5
seen {seen}
* wait
- (later) ~ seen++
- - ~ add(2)
- TODO: more here
- VAR extra = 7
seen {seen}, extra {extra}, later {later}
- ~ temp local = 3
local {local}
{seen < 12: -> later}
-> END
=== function add(n)
~ seen += n
