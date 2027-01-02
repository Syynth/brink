// The space after a value that prints nothing stays, also inside a word of the line that calls it.
VAR e = ""
Come{after(e)}.
Come{branch(true)}.
* Go{after(e)}[ now] then
- -> END
== function after(x)
{x} in
== function branch(x)
{x: {e} home|away}
