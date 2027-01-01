// A divert back to a choice in a condition counts as a new visit, so the loop ends.
-> shop
== shop
{true:
  + (pick) Pick
    Picked {pick} times.
    {pick < 3: -> pick}
    -> END
}
-> DONE
