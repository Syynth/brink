VAR n = 3
* [Wait]/* a short pause */ 
  You wait.
* [Run]
- {n}/* count */ -> next
== next
coins.
* Look/* around */ -> look
== look
There's {n > 2:{n}/* many */ -> many}
-> END
== many
of them.
-> END
