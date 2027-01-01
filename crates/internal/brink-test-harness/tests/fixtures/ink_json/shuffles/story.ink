VAR v = 1
Root {~a|b} and {v:{~c|d}}.
- (top) {~a|b} {not false}{-(-0)}{~c|d}
-> k
=== k
{v:
- 1: {~a|b}
  {~a|b}
- else: {~a|b}
}
{ shuffle once:
- {~{~a|b}|c}
- d
}
~ temp text = "a {~a|b} {v:{~c|d}|}"
{text}
* x{~a|b}[{~c|d}] {~e|f}
  {~a|b}
  ** y -> tunnel ->
  -- (deep) {~a|b} <> {~c|d}
* -> 
  {~a|b}
- {f("{~a|b}")} {~c|d}
-> k.s
= s
{~a|b}
-> END
=== tunnel
{~a|b}
->->
=== function f(x)
~ return "{x}{~a|b}"
