Go. # t1 -> one
Never shown.
=== one ===
# only -> two
Never shown.
=== two ===
{true: Branch. # t2 -> three}
Never shown.
=== three ===
{true:
  Block. # t3 -> four
}
Never shown.
=== four ===
Through. # t4 -> tunnel ->
- Gather. # t5 -> five
=== five ===
* Choice. # t6 -> six
* Other.
  -> END
=== six ===
Thread. # t7 <- side
-> END
=== side ===
Side.
-> DONE
=== tunnel ===
In the tunnel.
->->
