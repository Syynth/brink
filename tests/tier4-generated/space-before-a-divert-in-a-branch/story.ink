VAR n = 1
-> start
=== start ===
You wait {true: {n} -> bell ->} and listen.
You wait{true: -> bell ->} again.
{yes(): -> next}
never
- (next)
{no():
    never
}
Sum: {add(1, 2)}.
-> END

=== bell ===
a bell rings
->->

=== function add(a, b) ===
adding
~ return a + b

=== function yes() ===
~ return true

=== function no() ===
~ return false
