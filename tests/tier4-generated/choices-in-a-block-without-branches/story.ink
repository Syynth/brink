VAR met = 1
-> start
=== start ===
{met:
Hello again.
* [Talk]
  You talk.
  ** [More]
     Even more.
     -> END
  ** [Less]
     Less.
     -> END
* Leave[] now
  ~ met = 2
  You left. {met}
  -> END
+ [Stay]
  You stay.
  -> start
}
-> END
