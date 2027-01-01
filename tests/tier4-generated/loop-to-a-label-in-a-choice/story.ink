// A divert back to a label inside a choice's body counts as a new visit, so a
// loop that waits for the count ends.
-> shop
== shop
* Ask
  - - (again) Asked {again} times.
  {again < 3: -> again}
  Done asking.
  * * Look closer
      - - - (deep) Looked {deep} times.
      {deep < 2: -> deep}
- (out) Out {out}.
{out < 2: -> out}
-> END
