// A thread whose target is a variable or a parameter starts a thread, and the
// story goes on after it.
VAR place = -> hall
-> main(-> garden)
== main(-> other)
<- place
<- other("green")
After both threads: hall {hall}, garden {garden}.
* Stay
  Stayed.
  -> DONE
== hall
Hall.
* Go to the hall
  In the hall, {hall}.
  -> DONE
== garden(colour)
A {colour} garden.
* Go to the garden
  In the {colour} garden.
  -> DONE
