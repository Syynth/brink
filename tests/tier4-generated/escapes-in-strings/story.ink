VAR n = 1
VAR quote = "she said \"no\""
-> s
=== s ===
{quote}
{"say \"hi\""}
{"a\\b"}
{"a\#b \| \~"}
{"a\nb\tc"}
{"a\{b\}"}
{"a\"{n}\"b"}
{"a\nb" == "anb"}
{shout("\"x\"")}
* {"\"go\""} [\ {"\#1"}] ok
-> END
=== function shout(what) ===
~ return what + "\!"
