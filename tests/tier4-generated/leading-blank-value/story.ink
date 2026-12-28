VAR e = ""
VAR no = false
{e}
* [a]
  {e}{no:x}
  -> t ->
  * * [b]
      {no:x} {no:z}
      y
      -> END
=== t ===
* [c]
  {e}{no:x}
  ->->
