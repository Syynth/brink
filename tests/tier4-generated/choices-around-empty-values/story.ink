VAR none = ""
VAR spaced = " a  b "
* Hi {none} b
* [Hi {none} b] c
* Hi {false:x} {false:y} b
* Hi  {none}  b
* Hi {spaced} b
* Hi {true: x } b
* Hi {nothing()} b
* Hi <> {none} <> b
* Hi {"a {none} b"} c
* One {none} {2} # tag {none} b
- Done.
-> END
=== function nothing()
~ return
