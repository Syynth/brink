// A string and a choice's text keep their spaces. A printed line has one between words.
VAR e = ""
VAR pad = " "
VAR wide = "q  r"
~ temp s = "a {e} b"
~ temp t = "x  {e}  y"
{s == "a  b": two|one}
{s} and {t} and {wide}
* [<{s}> <{t}> <{wide}>]
* Hi  {e}  there {pad} you # a {e} tag {wide}
* One {true: x } two {false:y} {false:z} three
* Say {"{pad}{e}"}it <> now
- -> END
