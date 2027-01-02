VAR none = ""
~ temp s = "a {none} b"
{s == "a b": one space|{s == "a  b": two spaces}}
{"a {false:x} b" == "a  b": two spaces}
{"{none} b" == " b": starts with a space}
~ temp v = " q "
{"a {v} b" == "a  q  b": both keep theirs}
{"a  {1}  b" == "a  1  b": as written}
{"a {true: x } b" == "a  x  b": a branch too}
{s}.
-> END
