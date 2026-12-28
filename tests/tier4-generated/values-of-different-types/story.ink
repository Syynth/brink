LIST Bag = (key), (rope), lamp, map
VAR flag = true
VAR name = "route 66"
-> top
=== top
{top && Bag: carrying|empty} {top && LIST_INVERT(LIST_ALL(Bag)): carrying|empty}
{not flag or Bag: yes|no} {Bag and "": yes|no}
{"on: " + flag} {(not flag) + "!"}
{name == flag: same|other} {"true" == flag: same|other}
{name ? 66: has|lacks} {name !? 7: lacks|has} {flag ? "ru": has|lacks}
{0 - -flag} {FLOOR(flag)} {CEILING(not flag)}
{LIST_VALUE(Bag)} {LIST_VALUE(LIST_ALL(Bag))} {LIST_VALUE(())}
{LIST_RANGE(LIST_ALL(Bag), (rope, lamp), ())}
{LIST_RANGE(LIST_ALL(Bag), 0, (key, lamp))}
~ name += flag
{name}
* {top && Bag} use the bag
* {Bag && 0} never
- -> END
